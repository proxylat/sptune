//! Local NDJSON IPC socket (`<runtime_dir>/sptune.sock`, mode `0600`) so CLI
//! invocations (`sptune pb --json`, `sptune pb -t`) can query/control a running
//! TUI instance in <5ms with zero Web API calls.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum IpcRequest {
  Status,
  Toggle,
  Next,
  Prev,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct IpcStatus {
  pub is_playing: bool,
  pub track: Option<String>,
  pub artist: Option<String>,
  pub album: Option<String>,
  pub progress_ms: u64,
  pub duration_ms: u64,
  pub volume_percent: Option<u8>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "ok", rename_all = "snake_case")]
pub enum IpcResponse {
  Status(IpcStatus),
  Ack,
  Error { message: String },
}

pub fn socket_path() -> PathBuf {
  if let Some(dir) = std::env::var_os("XDG_RUNTIME_DIR") {
    return PathBuf::from(dir).join("sptune.sock");
  }
  dirs::cache_dir()
    .unwrap_or_else(std::env::temp_dir)
    .join("sptune")
    .join("sptune.sock")
}

#[cfg(unix)]
pub fn send_request(req: &IpcRequest) -> Option<IpcResponse> {
  use std::io::{BufRead, BufReader, Write};
  use std::os::unix::net::UnixStream;
  use std::time::Duration;

  let path = socket_path();
  let mut stream = UnixStream::connect(&path).ok()?;
  let _ = stream.set_read_timeout(Some(Duration::from_millis(250)));
  let _ = stream.set_write_timeout(Some(Duration::from_millis(250)));
  let line = serde_json::to_string(req).ok()?;
  writeln!(stream, "{line}").ok()?;
  let _ = stream.flush();
  let mut resp = String::new();
  BufReader::new(stream).read_line(&mut resp).ok()?;
  serde_json::from_str(&resp).ok()
}

#[cfg(not(unix))]
pub fn send_request(_req: &IpcRequest) -> Option<IpcResponse> {
  None
}

#[cfg(unix)]
pub fn spawn_server(app: std::sync::Arc<tokio::sync::Mutex<crate::app::App>>) {
  use rspotify::model::PlayableItem;
  use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
  use tokio::net::UnixListener;

  let path = socket_path();
  if let Some(parent) = path.parent() {
    let _ = std::fs::create_dir_all(parent);
  }
  let _ = std::fs::remove_file(&path);
  let Ok(listener) = UnixListener::bind(&path) else {
    return;
  };
  #[cfg(all(unix, not(miri)))]
  {
    use std::os::unix::fs::PermissionsExt;
    let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
  }

  tokio::spawn(async move {
    while let Ok((stream, _)) = listener.accept().await {
      let app = app.clone();
      tokio::spawn(async move {
        let (rd, mut wr) = stream.into_split();
        let mut line = String::new();
        if BufReader::new(rd).read_line(&mut line).await.is_err() {
          return;
        }
        let resp = match serde_json::from_str::<IpcRequest>(line.trim()) {
          Ok(IpcRequest::Status) => {
            let a = app.lock().await;
            let (is_playing, track, artist, album, duration_ms, vol) =
              match &a.current_playback_context {
                Some(ctx) => {
                  let (t, ar, al, d) = match &ctx.item {
                    Some(PlayableItem::Track(tr)) => (
                      Some(tr.name.clone()),
                      Some(
                        tr.artists
                          .iter()
                          .map(|x| x.name.as_str())
                          .collect::<Vec<_>>()
                          .join(", "),
                      ),
                      Some(tr.album.name.clone()),
                      tr.duration.num_milliseconds().max(0) as u64,
                    ),
                    _ => (None, None, None, 0),
                  };
                  (
                    ctx.is_playing,
                    t,
                    ar,
                    al,
                    d,
                    ctx.device.volume_percent.map(|v| v as u8),
                  )
                }
                None => (false, None, None, None, 0, None),
              };
            IpcResponse::Status(IpcStatus {
              is_playing,
              track,
              artist,
              album,
              progress_ms: a.song_progress_ms as u64,
              duration_ms,
              volume_percent: vol,
            })
          }
          Ok(IpcRequest::Toggle) => {
            app.lock().await.toggle_playback();
            IpcResponse::Ack
          }
          Ok(IpcRequest::Next) => {
            app
              .lock()
              .await
              .dispatch(crate::backend::IoEvent::NextTrack);
            IpcResponse::Ack
          }
          Ok(IpcRequest::Prev) => {
            app
              .lock()
              .await
              .dispatch(crate::backend::IoEvent::PreviousTrack);
            IpcResponse::Ack
          }
          Err(e) => IpcResponse::Error {
            message: e.to_string(),
          },
        };
        if let Ok(json) = serde_json::to_string(&resp) {
          let _ = wr.write_all(format!("{json}\n").as_bytes()).await;
        }
      });
    }
  });
}

#[cfg(not(unix))]
pub fn spawn_server(_app: std::sync::Arc<tokio::sync::Mutex<crate::app::App>>) {}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn ipc_request_response_roundtrip() {
    let req = IpcRequest::Status;
    let json = serde_json::to_string(&req).unwrap();
    assert_eq!(serde_json::from_str::<IpcRequest>(&json).unwrap(), req);

    let resp = IpcResponse::Status(IpcStatus {
      is_playing: true,
      track: Some("Midnight City".into()),
      artist: Some("M83".into()),
      album: Some("Hurry Up, We're Dreaming".into()),
      progress_ms: 42_000,
      duration_ms: 243_000,
      volume_percent: Some(75),
    });
    let rjson = serde_json::to_string(&resp).unwrap();
    assert_eq!(serde_json::from_str::<IpcResponse>(&rjson).unwrap(), resp);
  }
}
