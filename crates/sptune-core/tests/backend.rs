use chrono::{TimeZone, Utc};
use rspotify::model::{FullTrack, Page, PlayableItem, SavedTrack};
use rspotify::prelude::Id;
use serde_json::json;
use sptune_core::app::{ActiveBlock, App, RouteId};
use sptune_core::backend::{IoEvent, SavedState};
use sptune_core::soloist_ws::SoloistCmd;
use std::sync::Arc;
use tokio::sync::Mutex;

fn mock_track_json(i: usize) -> serde_json::Value {
  json!({
    "id": format!("mocktrack{}", i),
    "uri": format!("spotify:track:mocktrack{}", i),
    "name": format!("Mock Song {}", i),
    "track_number": i + 1,
    "disc_number": 1,
    "duration_ms": 200_000,
    "explicit": false,
    "is_playable": true,
    "is_local": false,
    "popularity": 0,
    "preview_url": null,
    "type": "track",
    "external_ids": {},
    "external_urls": {},
    "href": null,
    "artists": [],
    "album": {
      "id": "mockalbum0",
      "uri": "spotify:album:mockalbum0",
      "name": "Mock Album",
      "artists": [],
      "available_markets": [],
      "external_urls": {},
      "href": null,
      "images": [],
      "release_date": "2024-01-01",
      "release_date_precision": "day",
      "album_type": "album",
      "type": "album",
    },
  })
}

/// Build a Page<SavedTrack> of 20 items for the given page offset.
fn mock_saved_tracks_page(offset: u32) -> Page<SavedTrack> {
  let total = 20u32;
  let end = std::cmp::min(offset + 20, total);
  let items: Vec<SavedTrack> = (offset..end)
    .map(|i| {
      let track: FullTrack = serde_json::from_value(mock_track_json(i as usize + 130)).unwrap();
      SavedTrack {
        added_at: Utc.with_ymd_and_hms(2024, 1, 1, 0, 0, 0).single().unwrap(),
        track,
      }
    })
    .collect();
  Page {
    href: String::new(),
    items,
    limit: 20,
    next: if end < total {
      Some(format!("?offset={}", end))
    } else {
      None
    },
    offset,
    previous: if offset > 0 {
      Some("?offset=0".to_string())
    } else {
      None
    },
    total,
  }
}

#[test]
fn saved_tracks_page_is_a_partial_subset() {
  let page = mock_saved_tracks_page(0);
  assert_eq!(page.total, 20);
  assert!(page.next.is_none());
  let ids: Vec<&str> = page
    .items
    .iter()
    .map(|t| t.track.id.as_ref().unwrap().id())
    .collect();
  assert_eq!(ids.len(), 20);
  assert_eq!(ids[0], "mocktrack130");
  assert_eq!(ids[1], "mocktrack131");
  assert_eq!(ids[2], "mocktrack132");
  assert_eq!(ids[19], "mocktrack149");
  let page2 = mock_saved_tracks_page(15);
  assert_eq!(page2.items.len(), 5);
  assert_eq!(page2.total, 20);
  assert!(page2.next.is_none());
}

#[test]
fn track_numbers_are_sequential() {
  let v11 = mock_track_json(11);
  let v12 = mock_track_json(12);
  assert_eq!(v11["track_number"], 12);
  assert_eq!(v12["track_number"], 13);
}

#[test]
fn gear_settings_round_trip() {
  let tmp = std::env::temp_dir().join(format!("sptune-test-{}", std::process::id()));
  let _ = std::fs::create_dir_all(&tmp);
  std::env::set_var("HOME", &tmp);
  let app = Arc::new(Mutex::new(App::default()));
  let rt = tokio::runtime::Builder::new_current_thread()
    .build()
    .unwrap();
  rt.block_on(async {
    let mut app_guard = app.lock().await;
    app_guard.show_library = false;
    app_guard.sidebar_minimized = true;
    app_guard.user_config.theme.background = ratatui::style::Color::Rgb(0, 0, 0);
    app_guard.user_config.soloist.enabled = false;
    app_guard.user_config.behavior.volume_increment = 10;
    SavedState::snapshot_from_app(&app_guard).save();
  });
  let saved = SavedState::load().expect("state file should exist");
  let ui = saved.ui.expect("ui state should be saved");
  assert!(!ui.show_library);
  assert!(ui.show_playlists);
  assert!(ui.sidebar_minimized);
  assert!(ui.black_background);
  assert_eq!(saved.soloist.map(|s| s.enabled), Some(false));
  assert_eq!(saved.behavior.map(|b| b.volume_increment), Some(10));
}

#[test]
fn playback_payload_without_external_ids_parses_track() {
  let payload = r#"{
      "device": {
        "id": "dev-1", "is_active": true, "is_private_session": false,
        "is_restricted": false, "name": "sptune", "type": "Speaker",
        "volume_percent": 60
      },
      "repeat_state": "off",
      "shuffle_state": false,
      "context": null,
      "timestamp": 0,
      "progress_ms": 12000,
      "is_playing": true,
      "item": {
        "album": {
          "album_type": "album",
          "artists": [{"external_urls": {}, "href": null, "id": null, "name": "Artist"}],
          "available_markets": [],
          "copyrights": [],
          "external_urls": {},
          "genres": [],
          "href": null,
          "id": null,
          "images": [],
          "name": "Album",
          "release_date": "2024-01-01",
          "release_date_precision": "day",
          "restrictions": null,
          "type": "album",
          "uri": "spotify:album:abc"
        },
        "artists": [{"external_urls": {}, "href": null, "id": null, "name": "Artist"}],
        "available_markets": [],
        "disc_number": 1,
        "duration_ms": 180000,
        "explicit": false,
        "external_urls": {},
        "href": null,
        "id": null,
        "is_local": false,
        "name": "Track",
        "popularity": 0,
        "preview_url": null,
        "track_number": 1,
        "type": "track",
        "uri": "spotify:track:xyz"
      },
      "currently_playing_type": "track",
      "actions": {"disallows": {}}
    }"#;
  let ctx: rspotify::model::CurrentPlaybackContext = serde_json::from_str(payload).unwrap();
  assert!(matches!(ctx.item, Some(PlayableItem::Track(t)) if t.name == "Track"));
}

#[test]
fn soloist_commands_never_emit_play_unless_requested() {
  assert_eq!(
    SoloistCmd::Activate.to_json_frames(),
    vec![r#"{"command":"activate","type":"command"}"#]
  );
  assert_eq!(
    SoloistCmd::Pause.to_json_frames(),
    vec![r#"{"command":"pause","type":"command"}"#]
  );
}

#[test]
fn transfer_to_device_name_is_not_a_play_trigger_and_keeps_nav() {
  let (tx, rx) = std::sync::mpsc::channel();
  let mut app = App::new(
    tx,
    sptune_core::user_config::UserConfig::new(),
    std::time::SystemTime::now(),
  );
  app.push_navigation_stack(RouteId::AlbumTracks, ActiveBlock::AlbumTracks);
  let route_before = app.get_current_route().id.clone();
  app.dispatch(IoEvent::TransferPlaybackToDeviceName("sptune".to_string()));
  assert_eq!(app.get_current_route().id, route_before);
  let dispatched = rx.try_recv().unwrap();
  assert!(matches!(
    dispatched,
    IoEvent::TransferPlaybackToDeviceName(_)
  ));
  assert!(rx.try_recv().is_err());
}
