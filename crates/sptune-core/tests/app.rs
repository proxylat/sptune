use rspotify::model::{
  context::CurrentPlaybackContext, FullTrack, Page, PlayableItem, SimplifiedPlaylist,
};
use rspotify::prelude::Id;
use sptune_core::app::*;
use sptune_core::backend::IoEvent;
use std::collections::HashSet;
use std::time::{Duration, Instant};

use serde_json::json;

fn mock_track(i: usize) -> FullTrack {
  serde_json::from_value(json!({
    "album": {
      "artists": [{ "external_urls": {}, "href": null, "id": null, "name": "Mock Artist" }],
      "external_urls": {},
      "href": null,
      "id": null,
      "images": [],
      "name": "Mock Album",
    },
    "artists": [{ "external_urls": {}, "href": null, "id": null, "name": "Mock Artist" }],
    "disc_number": 1,
    "duration_ms": 180_000,
    "explicit": false,
    "external_ids": {},
    "external_urls": {},
    "href": null,
    "id": format!("mocktrack{}", i),
    "is_local": false,
    "name": format!("Mock Song {}", i),
    "preview_url": null,
    "track_number": 1,
    "type": "track",
  }))
  .unwrap()
}

fn track_page(count: usize, total: u32) -> Page<FullTrack> {
  Page {
    href: String::new(),
    items: (0..count).map(mock_track).collect(),
    limit: 10,
    next: None,
    offset: 0,
    previous: None,
    total,
  }
}

fn paused_playback() -> CurrentPlaybackContext {
  serde_json::from_value(json!({
    "device": {
      "id": "mock-device",
      "is_active": true,
      "is_private_session": false,
      "is_restricted": false,
      "name": "Mock Device",
      "type": "Computer",
      "volume_percent": 50,
    },
    "repeat_state": "off",
    "shuffle_state": false,
    "context": null,
    "timestamp": 0,
    "progress_ms": 0,
    "is_playing": false,
    "item": null,
    "currently_playing_type": "track",
    "actions": { "disallows": {} },
  }))
  .unwrap()
}

#[test]
fn poll_current_playback_while_paused_uses_slower_interval() {
  use std::time::Duration;

  let mut app = App::default();
  app.current_playback_context = Some(paused_playback());
  app.instant_since_last_current_playback_poll = Instant::now() - Duration::from_millis(6_000);
  app.update_on_tick();
  assert!(!app.is_fetching_current_playback);

  app.instant_since_last_current_playback_poll = Instant::now() - Duration::from_millis(16_000);
  app.update_on_tick();
  assert!(app.is_fetching_current_playback);
}

#[test]
fn poll_current_playback_stops_when_premium_blocked() {
  use std::time::Duration;

  let mut app = App::default();
  app.premium_required_blocked = true;
  app.instant_since_last_current_playback_poll = Instant::now() - Duration::from_millis(60_000);
  app.update_on_tick();
  assert!(!app.is_fetching_current_playback);
}

fn playing_playback_with_progress(progress_ms: u64) -> CurrentPlaybackContext {
  let item = serde_json::to_value(mock_track(0)).unwrap();
  serde_json::from_value(json!({
    "device": {
      "id": "mock-device",
      "is_active": true,
      "is_private_session": false,
      "is_restricted": false,
      "name": "Mock Device",
      "type": "Computer",
      "volume_percent": 50,
    },
    "repeat_state": "off",
    "shuffle_state": false,
    "context": null,
    "timestamp": 0,
    "progress_ms": progress_ms,
    "is_playing": true,
    "item": item,
    "currently_playing_type": "track",
    "actions": { "disallows": {} },
  }))
  .unwrap()
}

#[test]
fn poll_shortens_near_track_end() {
  use std::time::Duration;

  let mut app = App::default();
  app.current_playback_context = Some(playing_playback_with_progress(175_000));
  app.instant_since_last_current_playback_poll = Instant::now() - Duration::from_millis(1_500);
  app.update_on_tick();
  assert!(app.is_fetching_current_playback);

  let mut app = App::default();
  app.current_playback_context = Some(playing_playback_with_progress(10_000));
  app.instant_since_last_current_playback_poll = Instant::now() - Duration::from_millis(1_500);
  app.update_on_tick();
  assert!(!app.is_fetching_current_playback);
}

#[test]
fn poll_fires_immediately_at_track_end() {
  use std::time::Duration;

  let mut app = App::default();
  app.current_playback_context = Some(playing_playback_with_progress(179_950));
  app.instant_since_last_current_playback_poll = Instant::now() - Duration::from_millis(250);
  app.update_on_tick();
  assert!(app.is_fetching_current_playback);
  assert_eq!(app.track_end_polls, 1);

  app.is_fetching_current_playback = false;
  app.track_end_polls = 4;
  app.instant_since_last_current_playback_poll = Instant::now() - Duration::from_millis(500);
  app.update_on_tick();
  assert!(!app.is_fetching_current_playback);
}

#[test]
fn play_track_optimistic_updates_playbar() {
  let mut app = App::default();
  app.current_playback_context = Some(playing_playback_with_progress(90_000));
  app.song_progress_ms = 90_000;
  app.seek_ms = Some(120_000);
  app.track_end_polls = 2;
  let next = mock_track(7);
  let expected_name = next.name.clone();
  app.play_track_optimistic(next);
  assert_eq!(app.song_progress_ms, 0);
  assert_eq!(app.seek_ms, None);
  assert_eq!(app.track_end_polls, 0);
  assert!(app.ui_dirty);
  let ctx = app.current_playback_context.as_ref().unwrap();
  assert!(ctx.is_playing);
  match ctx.item.as_ref().unwrap() {
    PlayableItem::Track(t) => assert_eq!(t.name, expected_name),
    _ => panic!("expected track"),
  }
}

#[test]
fn refresh_music_view_data_clears_stale_and_fetches() {
  let (tx, rx) = std::sync::mpsc::channel();
  let mut app = App::default();
  app.current_playback_context = Some(playing_playback_with_progress(0));
  app.io_tx = Some(tx);
  app.lyrics = Some(vec![(0, "old".to_string())]);
  app.track_credits = Some(vec!["Producer: Old".to_string()]);
  app.queue_next = Some("Old Next".to_string());
  app.refresh_music_view_data();
  assert!(app.lyrics.is_none());
  assert!(app.track_credits.is_none());
  assert!(app.queue_next.is_none());
  let events: Vec<IoEvent> = rx.try_iter().collect();
  assert!(events.contains(&IoEvent::GetLyrics));
  assert!(events.contains(&IoEvent::GetQueue));
  assert!(events
    .iter()
    .any(|e| matches!(e, IoEvent::GetTrackCredits(_))));
}

#[test]
fn poll_tick_with_pending_seek_fetches_instead_of_reseeking() {
  use std::time::Duration;

  let (tx, rx) = std::sync::mpsc::channel();
  let mut app = App::default();
  app.current_playback_context = Some(playing_playback_with_progress(10_000));
  app.io_tx = Some(tx);
  app.seek_ms = Some(90_000);
  app.instant_since_last_current_playback_poll = Instant::now() - Duration::from_millis(6_000);
  app.update_on_tick();
  let dispatched: Vec<IoEvent> = rx.try_iter().collect();
  assert_eq!(dispatched, vec![IoEvent::GetCurrentPlayback]);
}

#[test]
fn repeat_flips_state_optimistically() {
  use rspotify::model::RepeatState;
  let (tx, rx) = std::sync::mpsc::channel();
  let mut app = App::default();
  app.current_playback_context = Some(paused_playback());
  app.io_tx = Some(tx);

  app.repeat();

  assert_eq!(
    app.current_playback_context.as_ref().unwrap().repeat_state,
    RepeatState::Context
  );
  let dispatched: Vec<IoEvent> = rx.try_iter().collect();
  assert_eq!(dispatched, vec![IoEvent::Repeat(RepeatState::Off)]);
}

#[test]
fn shuffle_toggles() {
  let (tx, rx) = std::sync::mpsc::channel();
  let mut app = App::default();
  app.current_playback_context = Some(paused_playback());
  app.io_tx = Some(tx);

  app.shuffle();
  assert!(app.current_playback_context.as_ref().unwrap().shuffle_state);
  let dispatched: Vec<IoEvent> = rx.try_iter().collect();
  assert_eq!(dispatched, vec![IoEvent::Shuffle(false)]);

  app.shuffle();
  assert!(!app.current_playback_context.as_ref().unwrap().shuffle_state);
  let dispatched: Vec<IoEvent> = rx.try_iter().collect();
  assert_eq!(dispatched, vec![IoEvent::Shuffle(true)]);
}

#[test]
fn log_request_coalesces_repeats() {
  let mut app = App::default();
  app.log_request("GetCurrentPlayback".to_string());
  app.log_request("GetCurrentPlayback".to_string());
  app.log_request("GetCurrentPlayback".to_string());
  app.log_request("GetPlaylists".to_string());
  assert_eq!(app.request_log.len(), 2);
  assert_eq!(app.request_log[0].text, "GetPlaylists");
  assert_eq!(app.request_log[0].count, 1);
  assert_eq!(app.request_log[1].text, "GetCurrentPlayback");
  assert_eq!(app.request_log[1].count, 3);
  app.log_request("GetCurrentPlayback".to_string());
  assert_eq!(app.request_log[0].text, "GetCurrentPlayback");
  assert_eq!(app.request_log[0].count, 4);
}

#[test]
fn materialize_date_added_reverses_full_list_once() {
  let mut app = App::default();
  app.track_table.tracks = (0..5).map(mock_track).collect();
  app.track_table_raw_index = vec![4, 3, 2, 1, 0];
  app.track_table_added_at = (0..5).map(|_| None).collect();
  app.track_table_sort = Some((TrackSortColumn::DateAdded, true));
  app.date_added_pending = true;

  app.materialize_date_added();
  assert!(!app.date_added_pending);
  assert_eq!(app.track_table_raw_index, vec![4, 3, 2, 1, 0]);

  app.track_table_sort = Some((TrackSortColumn::DateAdded, false));
  app.materialize_date_added();
  assert_eq!(app.track_table_raw_index, vec![0, 1, 2, 3, 4]);

  app.track_table_sort = Some((TrackSortColumn::Title, true));
  app.materialize_date_added();
  assert_eq!(app.track_table_raw_index, vec![0, 1, 2, 3, 4]);

  app.track_table_sort = None;
  app.materialize_date_added();
  assert_eq!(app.track_table_raw_index, vec![0, 1, 2, 3, 4]);
}

#[test]
fn test_search_block_has_more() {
  let mut app = App::default();
  app.search_results.query = "test".to_string();

  app.search_results.tracks = Some(track_page(10, 20));
  assert!(app.search_block_has_more(&SearchResultBlock::SongSearch));

  app.search_results.tracks = Some(track_page(9, 20));
  assert!(!app.search_block_has_more(&SearchResultBlock::SongSearch));

  app.search_results.tracks = None;
  assert!(!app.search_block_has_more(&SearchResultBlock::SongSearch));

  assert!(!app.search_block_has_more(&SearchResultBlock::AlbumSearch));

  assert!(!app.search_block_has_more(&SearchResultBlock::Empty));
}

#[test]
fn load_more_artist_top_tracks_dispatches_past_the_search_total() {
  let mut app = App::default();
  let empty = Page {
    href: String::new(),
    items: vec![],
    limit: 0,
    next: None,
    offset: 0,
    previous: None,
    total: 0,
  };
  app.artist = Some(Artist {
    artist_id: "mockartist1".to_string(),
    artist_name: "Mock Artist".to_string(),
    albums: empty.clone(),
    singles: empty.clone(),
    eps: empty.clone(),
    appears_on: empty.clone(),
    related_artists: vec![],
    top_tracks: (0..10).map(mock_track).collect(),
    top_tracks_total: 26,
    top_tracks_has_more: true,
    selected_album_index: 0,
    selected_singles_index: 0,
    selected_eps_index: 0,
    selected_appears_on_index: 0,
    selected_related_artist_index: 0,
    selected_top_track_index: 0,
    artist_hovered_block: ArtistBlock::TopTracks,
    artist_selected_block: ArtistBlock::Empty,
    image_url: None,
    is_following: None,
    followers: None,
    genres: vec![],
    meta: None,
  });
  let (tx, rx) = std::sync::mpsc::channel();
  app.io_tx = Some(tx);

  app.load_more_artist_top_tracks();
  let events: Vec<IoEvent> = rx.try_iter().collect();
  assert_eq!(events.len(), 1);
  assert_eq!(
    events[0],
    IoEvent::GetArtistTopTracksMore("mockartist1".to_string(), "Mock Artist".to_string(), 10)
  );

  app.artist.as_mut().unwrap().top_tracks_total = 10;
  app.load_more_artist_top_tracks();
  assert_eq!(rx.try_iter().count(), 0);
  app.last_load_more = None;
  app.load_more_artist_top_tracks();
  let events: Vec<IoEvent> = rx.try_iter().collect();
  assert_eq!(events.len(), 1);
  assert_eq!(
    events[0],
    IoEvent::GetArtistTopTracksMore("mockartist1".to_string(), "Mock Artist".to_string(), 10)
  );
}

#[test]
fn artist_select_tab_fetches_albums_and_related_only_on_first_use() {
  let mut app = App::default();
  let empty2 = Page {
    href: String::new(),
    items: vec![],
    limit: 0,
    next: None,
    offset: 0,
    previous: None,
    total: 0,
  };
  app.artist = Some(Artist {
    artist_id: "mockartist1".to_string(),
    artist_name: "Mock Artist".to_string(),
    albums: empty2.clone(),
    singles: empty2.clone(),
    eps: empty2.clone(),
    appears_on: empty2.clone(),
    related_artists: vec![],
    top_tracks: (0..10).map(mock_track).collect(),
    top_tracks_total: 26,
    top_tracks_has_more: true,
    selected_album_index: 0,
    selected_singles_index: 0,
    selected_eps_index: 0,
    selected_appears_on_index: 0,
    selected_related_artist_index: 0,
    selected_top_track_index: 0,
    artist_hovered_block: ArtistBlock::TopTracks,
    artist_selected_block: ArtistBlock::TopTracks,
    image_url: None,
    is_following: None,
    followers: None,
    genres: vec![],
    meta: None,
  });
  let (tx, rx) = std::sync::mpsc::channel();
  app.io_tx = Some(tx);

  app.artist_select_tab(ArtistBlock::Albums);
  let events: Vec<IoEvent> = rx.try_iter().collect();
  assert_eq!(events.len(), 1);
  assert!(matches!(events[0], IoEvent::GetArtistAlbumsMore(..)));

  app.artist.as_mut().unwrap().albums.items.push(
      serde_json::from_value(json!({
        "album_type": "album",
        "artists": [{ "external_urls": {}, "href": null, "id": "mockartist1", "name": "Mock Artist" }],
        "external_urls": {},
        "href": null,
        "id": "mockalbum0",
        "images": [],
        "name": "Mock Album",
        "release_date": "2020-01-01",
        "release_date_precision": "day",
        "total_tracks": 1,
        "type": "album",
      }))
      .unwrap(),
    );
  app.artist_select_tab(ArtistBlock::Albums);
  assert_eq!(rx.try_iter().count(), 0);
}

#[test]
fn playlist_contains_excludes_the_viewed_playlist() {
  let mut app = App::default();
  app.playlist_uri_map.insert(
    "p1".to_string(),
    HashSet::from(["spotify:track:a".to_string(), "spotify:track:b".to_string()]),
  );
  app.playlist_uri_map.insert(
    "p2".to_string(),
    HashSet::from(["spotify:track:b".to_string()]),
  );
  assert!(app.playlist_contains("spotify:track:a", None));
  assert!(app.playlist_contains("spotify:track:a", Some("p2")));
  assert!(!app.playlist_contains("spotify:track:a", Some("p1")));
  assert!(!app.playlist_contains("spotify:track:z", None));
}

#[test]
fn open_add_to_playlist_captures_the_selected_track() {
  let mut app = App::default();
  app.set_current_route_state(Some(ActiveBlock::TrackTable), None);
  app.track_table.tracks = vec![mock_track(3), mock_track(4)];
  app.track_table.selected_index = 1;
  app.open_add_to_playlist();
  assert_eq!(
    app.pending_track_uri.as_deref(),
    Some("spotify:track:mocktrack4")
  );
  assert_eq!(
    app.get_current_route().active_block,
    ActiveBlock::Dialog(DialogContext::AddToPlaylist)
  );

  let mut app = App::default();
  app.set_current_route_state(Some(ActiveBlock::TrackTable), None);
  app.open_add_to_playlist();
  assert!(app.pending_track_uri.is_none());
}

#[test]
fn gear_toggle_13_flips_add_to_playlist() {
  let mut app = App::default();
  assert!(app.user_config.behavior.enable_add_to_playlist);
  app.toggle_setting(13);
  assert!(!app.user_config.behavior.enable_add_to_playlist);
  app.toggle_setting(13);
  assert!(app.user_config.behavior.enable_add_to_playlist);
}

#[test]
fn gear_toggle_16_flips_animations() {
  let mut app = App::default();
  assert!(app.user_config.behavior.enable_animations);
  app.toggle_setting(16);
  assert!(!app.user_config.behavior.enable_animations);
  app.toggle_setting(16);
  assert!(app.user_config.behavior.enable_animations);
}

#[test]
fn gear_toggle_24_cycles_playback_poll_secs() {
  let mut app = App::default();
  assert_eq!(app.user_config.behavior.playback_poll_secs, 5);
  for expected in [10, 15, 30, 1, 2, 5] {
    app.toggle_setting(24);
    assert_eq!(app.user_config.behavior.playback_poll_secs, expected);
  }
}

#[test]
fn gear_toggle_27_cycles_volume_increment() {
  let mut app = App::default();
  app.user_config.behavior.volume_increment = 5;
  for expected in [10, 1, 2, 5] {
    app.toggle_setting(27);
    assert_eq!(app.user_config.behavior.volume_increment, expected);
  }
}

#[test]
fn gear_toggle_28_flips_soloist_enabled() {
  let mut app = App::default();
  assert!(!app.user_config.soloist.enabled);
  app.toggle_setting(28);
  assert!(app.user_config.soloist.enabled);
  app.toggle_setting(28);
  assert!(!app.user_config.soloist.enabled);
}

#[test]
fn sort_keeps_the_selection_on_the_same_track() {
  let mut app = App::default();
  app.track_table.tracks = vec![mock_track(0), mock_track(1), mock_track(2)];
  app.track_table_added_at = vec![None; 3];
  app.track_table.selected_index = 0;
  app.track_table_sort = Some((TrackSortColumn::Title, true));
  app.sort_tracks();
  assert_eq!(app.track_table.selected_index, 2);
  assert_eq!(
    app.track_table.tracks[app.track_table.selected_index].name,
    "Mock Song 0"
  );
}

#[test]
fn add_pasted_playlist_to_for_you_deduplicates() {
  let mut app = App::default();
  app.add_pasted_playlist_to_for_you("My Mix".to_string(), "mix1".to_string());
  assert_eq!(
    app.made_for_you_custom,
    vec![("My Mix".to_string(), "mix1".to_string())]
  );
  app.add_pasted_playlist_to_for_you("My Mix".to_string(), "mix1".to_string());
  assert_eq!(app.made_for_you_custom.len(), 1);
  app.add_pasted_playlist_to_for_you(String::new(), "mix2".to_string());
  assert_eq!(app.made_for_you_custom.len(), 2);
  assert_eq!(app.made_for_you_name(1), Some("mix2".to_string()));
  assert_eq!(app.made_for_you_len(), 2);
  assert_eq!(app.made_for_you_playlist_id(0), Some("mix1".to_string()));
  assert_eq!(app.made_for_you_name(0), Some("My Mix".to_string()));
}

#[test]
fn extract_playlist_id_and_paste_adds_to_for_you() {
  assert_eq!(
    App::extract_playlist_id("https://open.spotify.com/playlist/37i9dQZF1DXcBWIGoYBM5M?si=abc123"),
    Some("37i9dQZF1DXcBWIGoYBM5M".to_string())
  );
  assert_eq!(
    App::extract_playlist_id("spotify:playlist:1234567890"),
    Some("1234567890".to_string())
  );
  assert_eq!(App::extract_playlist_id("not a playlist"), None);

  let mut app = App::default();
  let (tx, rx) = std::sync::mpsc::channel();
  app.io_tx = Some(tx);
  assert!(app.paste_playlist_to_for_you("https://open.spotify.com/playlist/abc123?si=1"));
  assert_eq!(
    rx.try_iter().collect::<Vec<_>>(),
    vec![IoEvent::ResolveForYouPlaylistName("abc123".into())]
  );

  assert!(app.paste_playlist_to_for_you(
      "https://open.spotify.com/playlist/p1?si=1\nspotify:playlist:p2, https://open.spotify.com/playlist/p1"
    ));
  assert_eq!(app.made_for_you_len(), 3);
  assert_eq!(
    rx.try_iter().collect::<Vec<_>>(),
    vec![
      IoEvent::ResolveForYouPlaylistName("p1".into()),
      IoEvent::ResolveForYouPlaylistName("p2".into()),
    ]
  );
}

#[test]
fn expand_made_for_you_opens_the_pasted_playlist() {
  let mut app = App::default();
  app
    .made_for_you_custom
    .push(("My Mix".to_string(), "mix1".to_string()));
  app.expand_made_for_you(0);
  assert_eq!(app.track_table.context, Some(TrackTableContext::MadeForYou));
  assert_eq!(app.made_for_you_playlist_id(0), Some("mix1".to_string()));
}

fn mock_playlist(i: usize) -> SimplifiedPlaylist {
  serde_json::from_value(json!({
    "collaborative": false,
    "external_urls": {},
    "href": format!("spotify:playlist:mockplaylist{}", i),
    "id": format!("mockplaylist{}", i),
    "images": [],
    "name": format!("Mock Playlist {}", i),
    "owner": {
      "display_name": "Mock User",
      "external_urls": {},
      "followers": null,
      "href": "spotify:user:mockuser",
      "id": "mockuser",
      "images": [],
    },
    "public": null,
    "snapshot_id": format!("snap{}", i),
    "items": { "href": "", "total": 150 },
  }))
  .unwrap()
}

#[test]
fn remove_track_from_table_cuts_row_and_parallel_vecs() {
  let mut app = App::default();
  app.track_table.tracks = (0..5).map(mock_track).collect();
  app.track_table_added_at = (0..5).map(|_| None).collect();
  app.track_table_raw_index = vec![4, 3, 2, 1, 0];
  app.track_table.selected_index = 4;
  assert!(app.remove_track_from_table("spotify:track:mocktrack0"));
  assert_eq!(app.track_table.tracks.len(), 4);
  assert_eq!(app.track_table_added_at.len(), 4);
  assert_eq!(app.track_table_raw_index, vec![3, 2, 1, 0]);
  assert_eq!(app.track_table.selected_index, 3);
  assert!(!app.remove_track_from_table("spotify:track:nope"));
  assert_eq!(app.track_table.tracks.len(), 4);
}

#[test]
fn remove_track_from_table_shifts_raw_indices_above_cut() {
  let mut app = App::default();
  app.track_table.tracks = (0..5).map(mock_track).collect();
  app.track_table_added_at = (0..5).map(|_| None).collect();
  app.track_table_raw_index = vec![0, 1, 2, 3, 4];
  assert!(app.remove_track_from_table("spotify:track:mocktrack1"));
  assert_eq!(app.track_table_raw_index, vec![0, 1, 2, 3]);
  assert_eq!(
    app.track_table.tracks[1].id.as_ref().unwrap().id(),
    "mocktrack2"
  );
}

#[test]
fn remove_track_from_table_ignores_misaligned_parallel_vecs() {
  let mut app = App::default();
  app.track_table.tracks = (0..3).map(mock_track).collect();
  assert!(app.remove_track_from_table("spotify:track:mocktrack0"));
  assert_eq!(app.track_table.tracks.len(), 2);
  assert!(app.track_table_added_at.is_empty());
  assert!(app.track_table_raw_index.is_empty());
}

#[test]
fn viewed_playlist_id_prefers_active_falls_back_to_selected() {
  let mut app = App::default();
  app.playlists = Some(rspotify::model::Page {
    href: String::new(),
    items: vec![mock_playlist(0), mock_playlist(1)],
    limit: 2,
    next: None,
    offset: 0,
    previous: None,
    total: 2,
  });
  app.selected_playlist_index = Some(1);
  app.track_table.context = Some(TrackTableContext::MyPlaylists);
  assert_eq!(app.viewed_playlist_id(), Some("mockplaylist1".to_string()));
  app.active_playlist_index = Some(0);
  assert_eq!(app.viewed_playlist_id(), Some("mockplaylist0".to_string()));
  app.track_table.context = Some(TrackTableContext::SavedTracks);
  assert_eq!(app.viewed_playlist_id(), None);
}
#[test]
fn now_playing_title_formats_track_and_empty() {
  assert_eq!(
    now_playing_title(Some(&playing_playback_with_progress(0))),
    "Mock Song 0 – Mock Artist"
  );
  assert_eq!(now_playing_title(None), "");
}
#[test]
fn toggle_playback_flips_state_optimistically() {
  let (io_tx, io_rx) = std::sync::mpsc::channel();
  let mut app = App::default();
  app.current_playback_context = Some(playing_playback_with_progress(0));
  app.io_tx = Some(io_tx);

  app.toggle_playback();
  assert!(matches!(
    app.current_playback_context,
    Some(CurrentPlaybackContext {
      is_playing: false,
      ..
    })
  ));
  assert_eq!(app.play_toggle_gen, 1);
  assert_eq!(app.play_toggle_pending, 1);
  assert_eq!(
    io_rx.try_recv().ok(),
    Some(IoEvent::SetPlaybackState(false, 1))
  );

  app.toggle_playback();
  assert!(matches!(
    app.current_playback_context,
    Some(CurrentPlaybackContext {
      is_playing: true,
      ..
    })
  ));
  assert_eq!(app.play_toggle_gen, 2);
  assert_eq!(app.play_toggle_pending, 2);
  assert_eq!(
    io_rx.try_recv().ok(),
    Some(IoEvent::SetPlaybackState(true, 2))
  );
}

#[test]
fn rapid_repeat_cycles_and_tracks_pending() {
  use rspotify::model::RepeatState;
  let (io_tx, io_rx) = std::sync::mpsc::channel();
  let mut app = App::default();
  app.current_playback_context = Some(playing_playback_with_progress(0));
  app.io_tx = Some(io_tx);
  app.repeat();
  app.repeat();
  app.repeat();
  assert_eq!(app.repeat_pending, 3);
  assert_eq!(
    app.current_playback_context.as_ref().unwrap().repeat_state,
    RepeatState::Off
  );
  let events: Vec<IoEvent> = io_rx.try_iter().collect();
  assert_eq!(
    events,
    vec![
      IoEvent::Repeat(RepeatState::Off),
      IoEvent::Repeat(RepeatState::Context),
      IoEvent::Repeat(RepeatState::Track),
    ]
  );
}

#[test]
fn volume_keys_preview_optimistically_and_chain() {
  let (io_tx, io_rx) = std::sync::mpsc::channel();
  let mut app = App::default();
  app.current_playback_context = Some(playing_playback_with_progress(0));
  app.io_tx = Some(io_tx);
  let step = app.user_config.behavior.volume_increment;

  app.increase_volume();
  assert_eq!(app.volume_preview, Some(50 + step));
  assert!(matches!(
    io_rx.try_recv(),
    Ok(IoEvent::ChangeVolume(v)) if v == 50 + step
  ));

  app.increase_volume();
  assert_eq!(app.volume_preview, Some(50 + step + step));
  assert!(matches!(
    io_rx.try_recv(),
    Ok(IoEvent::ChangeVolume(v)) if v == 50 + step + step
  ));
}

#[test]
fn on_focus_gained_respects_cooldown_and_dispatches_sync() {
  let (io_tx, io_rx) = std::sync::mpsc::channel();
  let mut app = App::default();
  app.io_tx = Some(io_tx);
  app.terminal_focused = false;
  app.last_library_sync_at = Instant::now();
  app.on_focus_gained();
  assert!(app.terminal_focused);
  let events: Vec<IoEvent> = io_rx.try_iter().collect();
  assert!(!events.iter().any(|e| matches!(e, IoEvent::SyncPlaylists)));
  assert!(events
    .iter()
    .any(|e| matches!(e, IoEvent::GetCurrentPlayback)));

  app.is_fetching_current_playback = false;
  app.last_library_sync_at = Instant::now() - Duration::from_secs(20);
  app.on_focus_gained();
  let events: Vec<IoEvent> = io_rx.try_iter().collect();
  assert!(events.iter().any(|e| matches!(e, IoEvent::SyncPlaylists)));
  assert!(app.library_sync_in_flight);
}

#[test]
fn toggle_pin_and_order_playlists_keeps_pinned_first_in_order() {
  let mk = |id: &str, name: &str| -> SimplifiedPlaylist {
    serde_json::from_value(serde_json::json!({
        "collaborative": false,
        "external_urls": {},
        "href": "",
        "id": id,
        "images": [],
        "name": name,
        "owner": { "external_urls": {}, "href": "", "id": "u1", "type": "user", "uri": "spotify:user:u1" },
        "public": false,
        "snapshot_id": "s1",
        "tracks": { "href": "", "total": 5 },
        "type": "playlist",
        "uri": format!("spotify:playlist:{id}")
      }))
      .expect("valid SimplifiedPlaylist")
  };
  let mut app = App::default();
  app.playlists = Some(Page {
    href: String::new(),
    limit: 50,
    next: None,
    offset: 0,
    previous: None,
    total: 3,
    items: vec![
      mk("37i9dQZF1DXcBWIGoYBM5M", "First"),
      mk("37i9dQZF1DX0XUsuxWHRQd", "Second"),
      mk("37i9dQZF1DX4JAvHpjipBk", "Third"),
    ],
  });
  app.selected_playlist_index = Some(2);
  app.toggle_pin_selected_playlist();
  assert_eq!(app.selected_playlist_index, Some(0));
  let names: Vec<&str> = app
    .playlists
    .as_ref()
    .unwrap()
    .items
    .iter()
    .map(|p| p.name.as_str())
    .collect();
  assert_eq!(names, vec!["Third", "First", "Second"]);
  assert!(app.is_playlist_pinned("37i9dQZF1DX4JAvHpjipBk"));

  app.toggle_pin_selected_playlist();
  assert!(!app.is_playlist_pinned("37i9dQZF1DX4JAvHpjipBk"));
}

#[test]
fn gear_toggle_30_flips_pause_on_unfocus_and_restores_focus() {
  let mut app = App::default();
  assert!(app.user_config.behavior.pause_on_unfocus);
  app.terminal_focused = false;
  app.toggle_setting(30);
  assert!(!app.user_config.behavior.pause_on_unfocus);
  assert!(app.terminal_focused);
  app.toggle_setting(30);
  assert!(app.user_config.behavior.pause_on_unfocus);
}

#[test]
fn gear_toggles_31_and_32_opt_in_lyrics_and_external_metadata() {
  let mut app = App::default();
  assert!(!app.user_config.behavior.enable_lyrics);
  assert!(!app.user_config.behavior.enable_external_metadata);
  app.toggle_setting(31);
  app.toggle_setting(32);
  assert!(app.user_config.behavior.enable_lyrics);
  assert!(app.user_config.behavior.enable_external_metadata);
  app.lyrics = Some(vec![(0, "line".to_string())]);
  app.toggle_setting(31);
  app.toggle_setting(32);
  assert!(!app.user_config.behavior.enable_lyrics);
  assert!(!app.user_config.behavior.enable_external_metadata);
  assert!(app.lyrics.is_none());
}
