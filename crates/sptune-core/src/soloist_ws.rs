//! Level 2 push: Soloist WebSocket playback snapshots.
//!
//! Long-lived `watch` task. Connects to soloist's local WS server
//! (`ws://127.0.0.1:{port}`, port from `<data_dir>/ws.port`), translates
//! `playback_state` snapshots into [`CurrentPlaybackContext`] and stores them
//! on [`App`] exactly like an API poll would. No commands are ever sent
//! except `get_state` queries; control stays on the Web API.

use crate::app::App;
use crate::backend::IoEvent;
use anyhow::anyhow;
use futures::{Sink, SinkExt, Stream, StreamExt};
use rspotify::model::{
  Actions, AlbumId, ArtistId, Context, CurrentPlaybackContext, CurrentlyPlayingType, Device,
  DeviceType, FullTrack, Image, PlayableItem, RepeatState, SimplifiedAlbum, SimplifiedArtist,
  TrackId, Type,
};
use serde::Deserialize;
use std::path::Path;
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, Instant};
use tokio::net::TcpStream;
use tokio::sync::{mpsc, Mutex};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{connect_async, MaybeTlsStream, WebSocketStream};

/// Direct local playback commands sent over Soloist's loopback WebSocket
/// (`ws://127.0.0.1:{port}`), bypassing Spotify Cloud Web API + Connect relay
/// (~1–5ms vs ~400–1500ms).
#[derive(Debug, Clone)]
pub enum SoloistCmd {
  Play(Option<String>),
  Pause,
  Next,
  Prev,
  Seek(u32),
  Volume(u8),
  Shuffle(bool),
  Repeat(RepeatState),
  AddToQueue(String),
  Activate,
}

impl SoloistCmd {
  pub fn to_json_frames(&self) -> Vec<String> {
    match self {
      SoloistCmd::Play(None) => {
        vec![serde_json::json!({"type": "command", "command": "play"}).to_string()]
      }
      SoloistCmd::Play(Some(uri)) => {
        vec![serde_json::json!({"type": "command", "command": "play", "uri": uri}).to_string()]
      }
      SoloistCmd::Pause => {
        vec![serde_json::json!({"type": "command", "command": "pause"}).to_string()]
      }
      SoloistCmd::Next => {
        vec![serde_json::json!({"type": "command", "command": "next"}).to_string()]
      }
      SoloistCmd::Prev => {
        vec![serde_json::json!({"type": "command", "command": "prev"}).to_string()]
      }
      SoloistCmd::Seek(ms) => {
        vec![
          serde_json::json!({"type": "command", "command": "seek", "position_ms": ms}).to_string(),
        ]
      }
      SoloistCmd::Volume(pct) => {
        vec![
          serde_json::json!({"type": "command", "command": "set_volume", "volume": pct})
            .to_string(),
        ]
      }
      SoloistCmd::Shuffle(enabled) => {
        vec![
          serde_json::json!({"type": "command", "command": "set_shuffle", "enabled": enabled})
            .to_string(),
        ]
      }
      SoloistCmd::Repeat(state) => match state {
        RepeatState::Off => vec![
          serde_json::json!({"type": "command", "command": "set_repeat_track", "enabled": false})
            .to_string(),
          serde_json::json!({"type": "command", "command": "set_repeat_context", "enabled": false})
            .to_string(),
        ],
        RepeatState::Context => vec![
          serde_json::json!({"type": "command", "command": "set_repeat_track", "enabled": false})
            .to_string(),
          serde_json::json!({"type": "command", "command": "set_repeat_context", "enabled": true})
            .to_string(),
        ],
        RepeatState::Track => vec![
          serde_json::json!({"type": "command", "command": "set_repeat_track", "enabled": true})
            .to_string(),
        ],
      },
      SoloistCmd::AddToQueue(uri) => {
        vec![
          serde_json::json!({"type": "command", "command": "add_to_queue", "uri": uri}).to_string(),
        ]
      }
      SoloistCmd::Activate => {
        vec![serde_json::json!({"type": "command", "command": "activate"}).to_string()]
      }
    }
  }
}

type AckTx = tokio::sync::oneshot::Sender<bool>;
type AckRx = tokio::sync::oneshot::Receiver<bool>;
type QueuedCmd = (SoloistCmd, Option<AckTx>);

static SOLOIST_CMD_TX: StdMutex<Option<mpsc::UnboundedSender<QueuedCmd>>> = StdMutex::new(None);

/// Send a local WS command to the active Soloist connection and return an ack
/// receiver (`true` on `command_result`, `false` on `error`/disconnect).
/// Returns `None` if not connected so callers fall back to Spotify Web API.
pub fn try_send_ack(cmd: SoloistCmd) -> Option<AckRx> {
  let (ack_tx, ack_rx) = tokio::sync::oneshot::channel();
  if let Ok(guard) = SOLOIST_CMD_TX.lock() {
    if let Some(tx) = guard.as_ref() {
      if tx.send((cmd, Some(ack_tx))).is_ok() {
        return Some(ack_rx);
      }
    }
  }
  None
}

// --- Soloist protocol structs (liberal: every struct defaulted) ---

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Entity {
  uri: String,
  entity_type: String,
  decorations: Decorations,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Decorations {
  identity: Identity,
  visual_identity: VisualIdentity,
  parent: Option<Box<Entity>>,
  creators: Vec<Creator>,
  playback: PlaybackDecorations,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Identity {
  name: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct VisualIdentity {
  cover: Vec<Cover>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Cover {
  url: String,
  size: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Creator {
  entity: Entity,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct PlaybackDecorations {
  duration_ms: i64,
  content_ratings: Vec<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Position {
  position_ms: i64,
  timestamp_ms: i64,
  speed: f64,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct PlaybackOptions {
  shuffle: bool,
  repeat: String,
  playback_speed: f64,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct PlaybackState {
  status: String,
  item: Entity,
  context: Entity,
  position: Position,
  volume: u32,
  is_active: bool,
  options: PlaybackOptions,
  available_actions: Vec<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct PositionSync {
  position: Position,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct AuthState {
  logged_in: bool,
  is_active: bool,
  device_name: String,
}

// --- Entry point ---

pub async fn watch(
  app: std::sync::Arc<Mutex<App>>,
  data_dir: std::path::PathBuf,
  device_name: String,
) {
  let Some(port) = wait_for_port(&data_dir).await else {
    return;
  };
  let url = format!("ws://127.0.0.1:{port}");
  let mut backoff = Duration::from_secs(1);
  loop {
    if let Ok((ws, _)) = connect_async(url.clone()).await {
      backoff = Duration::from_secs(1);
      run_connection(&app, ws, &device_name).await;
    }
    // Stream ended or connect failed: mark dead, quit when soloist is gone,
    // otherwise back off (1s x2, capped at 30s) and retry.
    app.lock().await.soloist_live = false;
    if !data_dir.join("ws.port").exists() {
      return;
    }
    tokio::time::sleep(backoff).await;
    backoff = (backoff * 2).min(Duration::from_secs(30));
  }
}

/// Poll `<data_dir>/ws.port` every 25ms up to 10s; parse trimmed content as u16.
async fn wait_for_port(data_dir: &Path) -> Option<u16> {
  for _ in 0..400 {
    if let Ok(content) = std::fs::read_to_string(data_dir.join("ws.port")) {
      if let Ok(port) = content.trim().parse::<u16>() {
        return Some(port);
      }
    }
    tokio::time::sleep(Duration::from_millis(25)).await;
  }
  None
}

async fn run_connection(
  app: &Arc<Mutex<App>>,
  ws: WebSocketStream<MaybeTlsStream<TcpStream>>,
  device_name: &str,
) {
  let (mut sink, mut stream) = ws.split();
  let (cmd_tx, mut cmd_rx) = mpsc::unbounded_channel::<QueuedCmd>();
  if let Ok(mut g) = SOLOIST_CMD_TX.lock() {
    *g = Some(cmd_tx);
  }
  // Open with a full snapshot; every later delta just re-asks.
  send_get_state(&mut sink).await;
  let mut live = false;
  let mut last_heart: Option<String> = None;
  let mut pending_acks: std::collections::VecDeque<AckTx> = std::collections::VecDeque::new();
  // One-shot: a fresh soloist sits logged out until the user claims it
  // once from the official Spotify app, so nudge for that instead of
  // polling for a device that can't appear yet. Resets once logged in.
  let mut login_warned = false;
  let mut was_logged_in = false;
  enum WsEvent {
    Incoming(Option<Result<Message, tokio_tungstenite::tungstenite::Error>>),
    Cmd(QueuedCmd),
  }
  loop {
    let ev = std::future::poll_fn(|cx| {
      if let std::task::Poll::Ready(Some(cmd)) = cmd_rx.poll_recv(cx) {
        return std::task::Poll::Ready(WsEvent::Cmd(cmd));
      }
      match std::pin::Pin::new(&mut stream).poll_next(cx) {
        std::task::Poll::Ready(msg) => std::task::Poll::Ready(WsEvent::Incoming(msg)),
        std::task::Poll::Pending => std::task::Poll::Pending,
      }
    })
    .await;
    let msg = match ev {
      WsEvent::Cmd((cmd, ack)) => {
        let frames = cmd.to_json_frames();
        let mut send_ok = true;
        for frame in &frames {
          if sink
            .send(Message::Text(frame.clone().into()))
            .await
            .is_err()
          {
            send_ok = false;
            break;
          }
        }
        if !send_ok {
          if let Some(tx) = ack {
            let _ = tx.send(false);
          }
          break;
        }
        if let Some(tx) = ack {
          // Track one ack per command (the final frame settles it).
          pending_acks.push_back(tx);
        }
        continue;
      }
      WsEvent::Incoming(Some(Ok(msg))) => msg,
      WsEvent::Incoming(Some(Err(_))) | WsEvent::Incoming(None) => break,
    };
    let Message::Text(text) = msg else { continue };
    let text: &str = &text;
    let value: serde_json::Value = match serde_json::from_str(text) {
      Ok(value) => value,
      Err(_) => continue,
    };
    match value.get("type").and_then(|t| t.as_str()) {
      Some("playback_state") => {
        let Ok(state) = serde_json::from_value::<PlaybackState>(value) else {
          continue;
        };
        handle_playback_state(app, state, device_name, &mut live, &mut last_heart).await;
      }
      Some("position_sync") => {
        if !live {
          continue;
        }
        let Ok(sync) = serde_json::from_value::<PositionSync>(value) else {
          continue;
        };
        let mut guard = app.lock().await;
        if let Some(ctx) = guard.current_playback_context.as_mut() {
          ctx.progress = Some(chrono::Duration::milliseconds(sync.position.position_ms));
          guard.instant_since_last_current_playback_poll = Instant::now();
          guard.mark_dirty();
        }
      }
      Some("auth_state") => {
        let Ok(auth) = serde_json::from_value::<AuthState>(value) else {
          continue;
        };
        if !auth.logged_in {
          was_logged_in = false;
          set_live(app, &mut live, false).await;
          if !login_warned {
            login_warned = true;
            #[cfg(target_os = "linux")]
            let missing_avahi = !Path::new("/run/avahi-daemon/socket").exists();
            #[cfg(not(target_os = "linux"))]
            let missing_avahi = false;
            let msg = if missing_avahi {
              format!(
                "soloist '{}' cannot be discovered for pairing because avahi-daemon (mDNS) is not running — run `sudo systemctl enable --now avahi-daemon`, then select '{}' once in the official Spotify app",
                device_name, device_name
              )
            } else {
              format!(
                "soloist '{}' is waiting to be paired — open the official Spotify app on the same machine and select the '{}' device once; it stays paired after that. If it never appears there, the Soloist API key may be wrong or expired — re-enter it with `sptune --setup-soloist` (get the key at https://developer.spotify.com/dashboard/soloist)",
                device_name, device_name
              )
            };
            app.lock().await.handle_error(anyhow!(msg));
          }
        } else {
          login_warned = false;
          if !was_logged_in {
            was_logged_in = true;
            app
              .lock()
              .await
              .dispatch(IoEvent::TransferPlaybackToDeviceName(
                device_name.to_string(),
              ));
            send_get_state(&mut sink).await;
          }
        }
      }
      Some("command_result") => {
        if let Some(tx) = pending_acks.pop_front() {
          let ok = value
            .get("success")
            .and_then(|v| v.as_bool())
            .unwrap_or(true);
          let _ = tx.send(ok);
        }
      }
      Some("error") => {
        if let Some(tx) = pending_acks.pop_front() {
          let _ = tx.send(false);
        }
      }
      // Nothing to merge: queue changes carry no playback state.
      Some("queue_changed") => {}
      // Deltas we deliberately don't merge (track/volume/device/context/
      // options changes, unknown): re-query the snapshot instead.
      _ => {
        send_get_state(&mut sink).await;
      }
    }
  }
  if let Ok(mut g) = SOLOIST_CMD_TX.lock() {
    *g = None;
  }
}

async fn handle_playback_state(
  app: &Arc<Mutex<App>>,
  state: PlaybackState,
  device_name: &str,
  live: &mut bool,
  last_heart: &mut Option<String>,
) {
  if !state.is_active {
    // Another device took over; leave the context for the API poll.
    set_live(app, live, false).await;
    return;
  }
  if state.item.entity_type != "track" {
    // Episodes/ads/unknown stay API-driven.
    set_live(app, live, false).await;
    return;
  }
  let ctx = build_context(&state, device_name);
  // Bare track id for the heart prime (spotify:track:XXX -> XXX).
  let heart = state
    .item
    .uri
    .strip_prefix("spotify:track:")
    .map(str::to_owned);
  let mut guard = app.lock().await;
  guard.current_playback_context = Some(ctx);
  guard.playback_known = true;
  guard.instant_since_last_current_playback_poll = Instant::now();
  guard.mark_dirty();
  if !*live {
    *live = true;
    guard.soloist_live = true;
  }
  let pending_cover = if heart.as_ref() != last_heart.as_ref() {
    *last_heart = heart.clone();
    if let Some(id) = heart {
      guard.dispatch(IoEvent::CurrentUserSavedTracksContains(vec![id]));
    }
    if guard.get_current_route().active_block == crate::app::ActiveBlock::MusicView {
      guard.refresh_music_view_data();
      None
    } else {
      guard.lyrics = None;
      guard.track_credits = None;
      guard.now_playing_album_meta = None;
      guard.queue_next = None;
      guard.prepare_cover_art()
    }
  } else {
    guard.prepare_cover_art()
  };
  drop(guard);
  if let Some((cid, url)) = pending_cover {
    crate::backend::spawn_cover_fetch(Arc::clone(app), cid, url);
  }
}

/// Mirror a loop-local liveness change onto the app (guard dropped at once).
async fn set_live(app: &Arc<Mutex<App>>, live: &mut bool, value: bool) {
  if *live != value {
    *live = value;
    app.lock().await.soloist_live = value;
  }
}

async fn send_get_state<S>(sink: &mut S)
where
  S: Sink<Message> + Unpin,
{
  let query = serde_json::json!({"type": "command", "command": "get_state"}).to_string();
  let _ = sink.send(Message::Text(query.into())).await;
}

/// Map a `playback_state` snapshot onto [`CurrentPlaybackContext`].
#[expect(
  deprecated,
  reason = "rspotify-model deprecates removed Spotify fields on public struct literals"
)]
fn build_context(state: &PlaybackState, device_name: &str) -> CurrentPlaybackContext {
  let item = &state.item;
  let decorations = &item.decorations;
  let parent = decorations.parent.as_deref();

  let album_id = parent.and_then(|e| {
    AlbumId::from_id_or_uri(&e.uri)
      .ok()
      .map(|id| id.into_static())
  });
  let album_name = parent
    .map(|e| e.decorations.identity.name.clone())
    .unwrap_or_default();
  let images = parent
    .map(|e| {
      e.decorations
        .visual_identity
        .cover
        .iter()
        .map(|c| Image {
          height: None,
          width: None,
          url: c.url.clone(),
        })
        .collect()
    })
    .unwrap_or_default();

  let artists = decorations
    .creators
    .iter()
    .map(|c| &c.entity)
    .filter(|e| e.entity_type == "artist")
    .map(|e| SimplifiedArtist {
      external_urls: Default::default(),
      href: None,
      id: ArtistId::from_id_or_uri(&e.uri)
        .ok()
        .map(|id| id.into_static()),
      name: e.decorations.identity.name.clone(),
    })
    .collect();

  let track = FullTrack {
    album: SimplifiedAlbum {
      album_group: None,
      album_type: None,
      artists: vec![],
      available_markets: vec![],
      external_urls: Default::default(),
      href: None,
      id: album_id,
      images,
      name: album_name,
      release_date: None,
      release_date_precision: None,
      restrictions: None,
    },
    artists,
    available_markets: vec![],
    disc_number: 0,
    duration: chrono::TimeDelta::milliseconds(decorations.playback.duration_ms),
    explicit: decorations
      .playback
      .content_ratings
      .iter()
      .any(|r| r == "explicit"),
    external_ids: Default::default(),
    external_urls: Default::default(),
    href: None,
    id: TrackId::from_id_or_uri(&item.uri)
      .ok()
      .map(|id| id.into_static()),
    is_local: false,
    is_playable: None,
    linked_from: None,
    restrictions: None,
    name: decorations.identity.name.clone(),
    popularity: 0,
    preview_url: None,
    track_number: 0,
    r#type: Type::Track,
  };

  let context = if state.context.uri.is_empty() {
    None
  } else {
    let kind = match state.context.entity_type.as_str() {
      "playlist" => Some(Type::Playlist),
      "album" => Some(Type::Album),
      "artist" => Some(Type::Artist),
      "show" => Some(Type::Show),
      "episode" => Some(Type::Episode),
      _ => None,
    };
    kind.map(|_type| Context {
      uri: state.context.uri.clone(),
      href: String::new(),
      external_urls: Default::default(),
      _type,
    })
  };

  CurrentPlaybackContext {
    device: Device {
      id: None,
      is_active: state.is_active,
      is_private_session: false,
      is_restricted: false,
      name: device_name.to_owned(),
      _type: DeviceType::Speaker,
      volume_percent: Some(state.volume),
    },
    repeat_state: match state.options.repeat.as_str() {
      "track" => RepeatState::Track,
      "context" => RepeatState::Context,
      _ => RepeatState::Off,
    },
    shuffle_state: state.options.shuffle,
    smart_shuffle: false,
    context,
    timestamp: chrono::Utc::now(),
    progress: Some(chrono::Duration::milliseconds(state.position.position_ms)),
    is_playing: state.status == "playing" || state.status == "buffering",
    item: Some(PlayableItem::Track(track)),
    currently_playing_type: CurrentlyPlayingType::Track,
    actions: Actions { disallows: vec![] },
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn soloist_cmd_serializes_expected_frames() {
    assert_eq!(
      SoloistCmd::Play(None).to_json_frames(),
      vec![r#"{"command":"play","type":"command"}"#]
    );
    assert_eq!(
      SoloistCmd::Pause.to_json_frames(),
      vec![r#"{"command":"pause","type":"command"}"#]
    );
    assert_eq!(
      SoloistCmd::Seek(42_000).to_json_frames(),
      vec![r#"{"command":"seek","position_ms":42000,"type":"command"}"#]
    );
    assert_eq!(
      SoloistCmd::Volume(75).to_json_frames(),
      vec![r#"{"command":"set_volume","type":"command","volume":75}"#]
    );
    assert_eq!(
      SoloistCmd::Shuffle(true).to_json_frames(),
      vec![r#"{"command":"set_shuffle","enabled":true,"type":"command"}"#]
    );
    assert_eq!(
      SoloistCmd::Repeat(RepeatState::Off).to_json_frames().len(),
      2
    );
    assert_eq!(
      SoloistCmd::Repeat(RepeatState::Track)
        .to_json_frames()
        .len(),
      1
    );
  }
}
