use crossterm::event::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use serde_json::json;
use sptune_core::app::{
  visible_library_options, ActiveBlock, App, ArtistBlock, DialogContext, RouteId,
  SearchResultBlock, TrackSortColumn, TrackTableContext,
};
use sptune_core::backend::IoEvent;
use sptune_core::event::Key;
use sptune_handlers::{handle_app, handle_mouse};
use sptune_tui::layout::{
  self, build_playbar_controls, build_playbar_title, playbar_controls_x, playbar_song_row,
  PlaybarButton,
};
use unicode_width::UnicodeWidthStr;

fn main_layout(app: &App) -> Option<(Rect, Rect, Option<Rect>)> {
  if app.size.width == 0 || app.size.height == 0 {
    return None;
  }
  let margin = layout::get_main_layout_margin(app);
  let chunks = Layout::default()
    .direction(Direction::Vertical)
    .constraints([
      Constraint::Length(layout::HEADER_HEIGHT),
      Constraint::Min(1),
      Constraint::Length(layout::PLAYBAR_HEIGHT),
    ])
    .margin(margin)
    .split(app.size);
  Some((chunks[1], chunks[2], Some(chunks[0])))
}

fn dev_panel_rect(right: Rect) -> Rect {
  Layout::default()
    .direction(Direction::Horizontal)
    .constraints([Constraint::Percentage(75), Constraint::Percentage(25)])
    .split(right)[1]
}

fn mock_track(i: usize) -> rspotify::model::FullTrack {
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

fn track_table_app(n: usize) -> App {
  handle_mouse(
    MouseEvent {
      kind: MouseEventKind::Up(MouseButton::Left),
      column: 0,
      row: 0,
      modifiers: KeyModifiers::NONE,
    },
    &mut App::default(),
  );
  let mut app = App::default();
  app.size = Rect::new(0, 0, 200, 50);
  app.push_navigation_stack(RouteId::TrackTable, ActiveBlock::TrackTable);
  app.track_table.tracks = (0..n).map(mock_track).collect();
  app
}

fn wheel_event(up: bool, column: u16, row: u16) -> MouseEvent {
  MouseEvent {
    kind: if up {
      MouseEventKind::ScrollUp
    } else {
      MouseEventKind::ScrollDown
    },
    column,
    row,
    modifiers: KeyModifiers::NONE,
  }
}

fn wheel_over_track_table(up: bool, app: &mut App) {
  handle_mouse(wheel_event(up, 150, 10), app);
}

fn search_app(n_items: usize, total: u32) -> App {
  handle_mouse(
    MouseEvent {
      kind: MouseEventKind::Up(MouseButton::Left),
      column: 0,
      row: 0,
      modifiers: KeyModifiers::NONE,
    },
    &mut App::default(),
  );
  let mut app = App::default();
  app.size = Rect::new(0, 0, 200, 50);
  app.push_navigation_stack(RouteId::Search, ActiveBlock::SearchResultBlock);
  app.search_results.selected_block = SearchResultBlock::SongSearch;
  app.search_results.tracks = Some(rspotify::model::Page {
    href: String::new(),
    items: (0..n_items).map(mock_track).collect(),
    limit: 10,
    next: None,
    offset: 0,
    previous: None,
    total,
  });
  app
}

#[test]
fn search_keyboard_down_moves_onto_load_more_row() {
  let mut app = search_app(10, 20);
  app.search_results.selected_tracks_index = Some(9);
  handle_app(Key::Down, &mut app);
  assert_eq!(app.search_results.selected_tracks_index, Some(10));
}

#[test]
fn search_keyboard_down_wraps_to_top_without_more() {
  let mut app = search_app(9, 20);
  app.search_results.selected_tracks_index = Some(8);
  handle_app(Key::Down, &mut app);
  assert_eq!(app.search_results.selected_tracks_index, Some(0));
}

#[test]
fn wheel_scrolls_one_row() {
  let mut app = track_table_app(40);
  wheel_over_track_table(false, &mut app);
  assert_eq!(app.track_table.scroll_offset, 1);
  assert_eq!(app.track_table.selected_index, 0);
}

#[test]
fn wheel_clamps_at_top() {
  let mut app = track_table_app(40);
  wheel_over_track_table(true, &mut app);
  assert_eq!(app.track_table.scroll_offset, 0);
}

#[test]
fn wheel_clamps_at_bottom() {
  let mut app = track_table_app(40);
  app.track_table.scroll_offset = 6;
  wheel_over_track_table(false, &mut app);
  assert_eq!(app.track_table.scroll_offset, 6);
  assert_eq!(app.track_table.selected_index, 0);
}

#[test]
fn wheel_up_scrolls_back_with_selection_at_bottom() {
  let mut app = track_table_app(40);
  app.track_table.selected_index = 39;
  app.track_table.scroll_offset = 6;
  wheel_over_track_table(true, &mut app);
  assert_eq!(app.track_table.scroll_offset, 5);
  assert_eq!(
    app.track_table.selected_index, 39,
    "wheel keeps selection put"
  );
}

#[test]
fn keyboard_down_keeps_selection_visible() {
  let mut app = track_table_app(40);
  app.track_table.selected_index = 35;
  app.track_table.scroll_offset = 0;
  handle_app(Key::Down, &mut app);
  assert_eq!(app.track_table.selected_index, 36);
  assert_eq!(app.track_table.scroll_offset, 3);
}

#[test]
fn keyboard_up_keeps_selection_visible() {
  let mut app = track_table_app(40);
  app.track_table.selected_index = 4;
  app.track_table.scroll_offset = 30;
  handle_app(Key::Up, &mut app);
  assert_eq!(app.track_table.selected_index, 3);
  assert_eq!(app.track_table.scroll_offset, 3);
}

#[test]
fn wheel_over_playbar_does_not_scroll() {
  let mut app = track_table_app(20);
  handle_mouse(wheel_event(false, 150, 47), &mut app);
  assert_eq!(app.track_table.selected_index, 0);
}

#[test]
fn wheel_over_left_panel_scrolls_library() {
  let mut app = track_table_app(20);
  app.size = Rect::new(0, 0, 200, 50);
  app.set_current_route_state(Some(ActiveBlock::Library), None);
  app.library.selected_index = 0;
  handle_mouse(wheel_event(false, 5, 10), &mut app);
  assert_eq!(app.library.selected_index, 1);
}

fn click_event(column: u16, row: u16) -> MouseEvent {
  MouseEvent {
    kind: MouseEventKind::Down(MouseButton::Left),
    column,
    row,
    modifiers: KeyModifiers::NONE,
  }
}

#[test]
fn click_dev_view_row_toggles_request_log() {
  let mut app = playback_app();
  app.set_current_route_state(Some(ActiveBlock::HelpMenu), None);
  assert!(!app.dev_view);
  handle_mouse(click_event(10, 33), &mut app);
  assert!(app.dev_view);
  handle_mouse(click_event(10, 33), &mut app);
  assert!(!app.dev_view);
}

#[test]
fn click_playbar_processes_button_toggles_suspend() {
  let mut app = playback_app();
  app.show_process_suspend = true;
  let ctx = app.current_playback_context.as_ref().unwrap();
  let (_, playbar, _) = main_layout(&app).unwrap();
  let (px0, px1) =
    sptune_tui::layout::playbar_processes_range(playbar, &ctx.device.name, app.processes_suspended);
  assert!(!app.processes_suspended);
  handle_mouse(click_event((px0 + px1) / 2, playbar.y), &mut app);
  assert!(app.processes_suspended);
  handle_mouse(click_event(px0.saturating_sub(4), playbar.y), &mut app);
  assert!(app.processes_suspended);
}

#[test]
fn click_playbar_resume_button_dispatches_resume() {
  let mut app = playback_app();
  app.current_playback_context = None;
  app.playback_known = true;
  app.saved_last_track = Some("spotify:track:mock1".to_string());
  let (_, playbar, _) = main_layout(&app).unwrap();
  let rect = sptune_tui::layout::playbar_resume_rect(playbar);
  handle_mouse(click_event(rect.x + rect.width / 2, rect.y), &mut app);
  assert!(app.is_loading);
  app.is_loading = false;
  handle_mouse(click_event(rect.x.saturating_sub(2), rect.y), &mut app);
  assert!(!app.is_loading);
}

#[test]
fn click_playbar_before_first_poll_does_not_resume() {
  let mut app = playback_app();
  app.current_playback_context = None;
  app.playback_known = false;
  app.saved_last_track = Some("spotify:track:mock1".to_string());
  let (tx, rx) = std::sync::mpsc::channel();
  app.io_tx = Some(tx);
  let (_, playbar, _) = main_layout(&app).unwrap();
  let rect = sptune_tui::layout::playbar_resume_rect(playbar);
  handle_mouse(click_event(rect.x + rect.width / 2, rect.y), &mut app);
  assert!(!app.is_loading);
  assert!(rx.try_iter().collect::<Vec<_>>().is_empty());
}

#[test]
fn click_on_playbar_does_not_start_playback() {
  let mut app = track_table_app(20);
  handle_mouse(click_event(100, 47), &mut app);
  assert!(!app.is_loading);
}

#[test]
fn click_on_track_row_plays_track() {
  let mut app = track_table_app(20);
  app.track_table.context = Some(TrackTableContext::MyPlaylists);
  handle_mouse(click_event(150, 8), &mut app);
  assert!(app.is_loading);
}

#[test]
fn click_on_empty_space_does_not_start_playback() {
  let mut app = track_table_app(20);
  handle_mouse(click_event(150, 48), &mut app);
  assert!(!app.is_loading);
}

#[test]
fn scrollbar_drag_moves_selection() {
  let mut app = track_table_app(40);
  handle_mouse(click_event(197, 7), &mut app);
  handle_mouse(drag_event(197, 41), &mut app);
  assert_eq!(app.track_table.scroll_offset, 6);
  assert_eq!(app.track_table.selected_index, 0);
  handle_mouse(drag_event(197, 2), &mut app);
  assert_eq!(app.track_table.scroll_offset, 0);
  handle_mouse(up_event(197, 2), &mut app);
}

#[test]
fn scrollbar_drag_ignored_without_overflow() {
  let mut app = track_table_app(5);
  handle_mouse(click_event(197, 41), &mut app);
  handle_mouse(drag_event(197, 2), &mut app);
  assert_eq!(app.track_table.selected_index, 0);
}

#[test]
fn scrollbar_track_press_jumps_thumb_and_drags() {
  let mut app = track_table_app(40);
  handle_mouse(click_event(197, 41), &mut app);
  handle_mouse(drag_event(197, 41), &mut app);
  assert_eq!(app.track_table.scroll_offset, 6);
  handle_mouse(up_event(197, 41), &mut app);
}

#[test]
fn sidebar_playlist_click_uses_autosize_geometry() {
  let mut app = track_table_app(20);
  app.playlists = Some(mock_playlist_page(40));
  let (routes, _, _) = main_layout(&app).unwrap();
  let (left, _) = layout::sidebar_content_split(&app, routes);
  let (_lib, _sep, pl) = layout::sidebar_combined_split(&app, left);
  handle_mouse(click_event(5, pl.y + 6), &mut app);
  assert_eq!(app.selected_playlist_index, Some(5));
  assert_eq!(
    app.get_current_route().active_block,
    ActiveBlock::MyPlaylists
  );
  handle_mouse(click_event(5, pl.y + 5), &mut app);
  assert_eq!(app.selected_playlist_index, Some(4));
  handle_mouse(click_event(5, 46), &mut app);
  assert_eq!(app.selected_playlist_index, Some(4));
}

fn mock_playlist_page(n: usize) -> rspotify::model::Page<rspotify::model::SimplifiedPlaylist> {
  let items = (0..n)
    .map(|i| {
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
    })
    .collect();
  rspotify::model::Page {
    href: String::new(),
    items,
    limit: n as u32,
    next: None,
    offset: 0,
    previous: None,
    total: n as u32,
  }
}

#[test]
fn sidebar_scrollbar_drag_scrolls_playlist_selection() {
  let mut app = track_table_app(20);
  app.playlists = Some(mock_playlist_page(40));
  let (routes, _, _) = main_layout(&app).unwrap();
  let (left, _) = layout::sidebar_content_split(&app, routes);
  let (_lib, _sep, pl) = layout::sidebar_combined_split(&app, left);
  let scrollbar_x = left.x + left.width - 2;
  let mid_y = pl.y + pl.height / 2;
  handle_mouse(click_event(scrollbar_x, mid_y), &mut app);
  handle_mouse(drag_event(scrollbar_x, mid_y), &mut app);
  assert!(app.selected_playlist_index.is_some());
  handle_mouse(up_event(scrollbar_x, mid_y), &mut app);
  assert_eq!(
    app.get_current_route().active_block,
    ActiveBlock::MyPlaylists
  );
}

#[test]
fn sidebar_library_box_fits_items_no_scrollbar() {
  let mut app = track_table_app(20);
  let (routes, _, _) = main_layout(&app).unwrap();
  let (left, _) = layout::sidebar_content_split(&app, routes);
  let (library, _) = sptune_tui::layout::library_playlists_split(&app, left);
  let visible = visible_library_options(&app.hidden_library_sections).len();
  assert_eq!(library.height as usize, visible + 2);
  handle_mouse(click_event(left.x + left.width - 2, 8), &mut app);
  handle_mouse(drag_event(left.x + left.width - 2, 45), &mut app);
  assert_eq!(app.selected_playlist_index, None);
}

#[test]
fn track_scrollbar_drag_reaches_end_with_load_more() {
  let mut app = track_table_app(58);
  app.track_table.context = Some(TrackTableContext::MyPlaylists);
  app.playlist_tracks = Some(rspotify::model::Page {
    href: String::new(),
    items: vec![],
    limit: 0,
    next: None,
    offset: 0,
    previous: None,
    total: 505,
  });
  handle_mouse(click_event(197, 7), &mut app);
  handle_mouse(drag_event(197, 42), &mut app);
  assert_eq!(app.track_table.scroll_offset, 25);
  handle_mouse(drag_event(197, 7), &mut app);
  assert_eq!(app.track_table.scroll_offset, 0);
  handle_mouse(up_event(197, 7), &mut app);
}

#[test]
fn request_log_scrollbar_drag_and_wheel() {
  let mut app = track_table_app(20);
  app.dev_view = true;
  app.request_log.clear();
  for i in 0..80 {
    app
      .request_log
      .push_back(sptune_core::app::RequestLogEntry {
        text: format!("request {}", i),
        count: 1,
        instant: std::time::Instant::now(),
      });
  }
  let (routes, _, _) = main_layout(&app).unwrap();
  let (_, right) = layout::sidebar_content_split(&app, routes);
  let dev = dev_panel_rect(right);
  let scrollbar_x = dev.x + dev.width - 2;
  handle_mouse(click_event(scrollbar_x, 7), &mut app);
  handle_mouse(drag_event(scrollbar_x, 44), &mut app);
  assert_eq!(app.request_log_index, Some(79));
  assert_eq!(
    app.get_current_route().active_block,
    ActiveBlock::RequestLog
  );
  handle_mouse(wheel_event(false, dev.x + 2, 10), &mut app);
  assert_eq!(app.request_log_index, Some(79));
  handle_mouse(wheel_event(true, dev.x + 2, 10), &mut app);
  assert_eq!(app.request_log_index, Some(78));
  handle_mouse(up_event(scrollbar_x, 44), &mut app);
}

#[test]
fn request_log_title_click_clears_log() {
  let mut app = track_table_app(20);
  app.dev_view = true;
  app.request_log_index = Some(3);
  for i in 0..5 {
    app
      .request_log
      .push_back(sptune_core::app::RequestLogEntry {
        text: format!("request {}", i),
        count: 1,
        instant: std::time::Instant::now(),
      });
  }
  let (routes, _, _) = main_layout(&app).unwrap();
  let (_, right) = layout::sidebar_content_split(&app, routes);
  let dev = dev_panel_rect(right);
  handle_mouse(click_event(dev.x + 2, dev.y + 4), &mut app);
  assert!(app.request_log.is_empty());
  assert_eq!(app.request_log_index, None);
  handle_mouse(click_event(dev.x + 2, dev.y + 3), &mut app);
  assert!(app.request_log.is_empty());
}

fn mock_playlist_item(i: usize) -> rspotify::model::PlaylistItem {
  serde_json::from_value(json!({
    "added_at": null,
    "added_by": null,
    "is_local": false,
    "track": json!(mock_track(i)),
  }))
  .unwrap()
}

#[test]
fn date_added_header_click_sorts_locally_without_fetching() {
  let mut app = track_table_app(20);
  app.track_table.context = Some(TrackTableContext::MyPlaylists);
  app.playlists = Some(mock_playlist_page(3));
  app.active_playlist_index = Some(0);
  app.track_table.tracks = (0..57).map(mock_track).collect();
  app.track_table_added_at = (0..57).map(|_| None).collect();
  app.track_table_raw_index = (0..57).collect();
  app.playlist_tracks = Some(rspotify::model::Page {
    href: String::new(),
    items: (0..57).map(mock_playlist_item).collect(),
    limit: 50,
    next: None,
    offset: 57,
    previous: None,
    total: 505,
  });
  let (tx, rx) = std::sync::mpsc::channel();
  app.io_tx = Some(tx);
  handle_mouse(click_event(170, 7), &mut app);
  assert_eq!(
    app.track_table_sort,
    Some((TrackSortColumn::DateAdded, true))
  );
  let dispatched: Vec<IoEvent> = rx.try_iter().collect();
  assert!(dispatched.is_empty());
  assert!(app.date_added_pending);
  assert_eq!(app.track_table.tracks[0].name, "Mock Song 56");
  app.playlist_tracks.as_mut().unwrap().total = 57;
  handle_mouse(click_event(170, 7), &mut app);
  assert!(rx.try_iter().next().is_none());
  assert!(!app.date_added_pending);
}

#[test]
fn sorted_table_enter_plays_raw_playlist_index() {
  let mut app = track_table_app(20);
  app.track_table.context = Some(TrackTableContext::MyPlaylists);
  app.playlists = Some(mock_playlist_page(3));
  app.active_playlist_index = Some(0);
  let raw: Vec<rspotify::model::FullTrack> = (0..10).map(mock_track).collect();
  app.track_table.tracks = raw.iter().rev().cloned().collect();
  app.track_table_added_at = (0..10).map(|_| None).collect();
  app.track_table_raw_index = (0..10).rev().collect();
  app.track_table_sort = Some((TrackSortColumn::DateAdded, true));
  app.playlist_tracks = Some(rspotify::model::Page {
    href: String::new(),
    items: (0..10).map(mock_playlist_item).collect(),
    limit: 50,
    next: None,
    offset: 0,
    previous: None,
    total: 10,
  });
  let (tx, rx) = std::sync::mpsc::channel();
  app.io_tx = Some(tx);
  app.track_table.selected_index = 0;
  crate::handle_app(Key::Enter, &mut app);
  let dispatched: Vec<IoEvent> = rx.try_iter().collect();
  assert_eq!(
    dispatched,
    vec![IoEvent::StartPlaybackAt(
      Some("spotify:playlist:mockplaylist0".to_string()),
      Some("spotify:track:mocktrack9".to_string())
    )]
  );
  app.track_table_sort = None;
  app.track_table.tracks = raw.clone();
  app.track_table_raw_index = (0..10).collect();
  let (tx2, rx2) = std::sync::mpsc::channel();
  app.io_tx = Some(tx2);
  crate::handle_app(Key::Enter, &mut app);
  let dispatched: Vec<IoEvent> = rx2.try_iter().collect();
  assert_eq!(
    dispatched,
    vec![IoEvent::StartPlaybackAt(
      Some("spotify:playlist:mockplaylist0".to_string()),
      Some("spotify:track:mocktrack0".to_string())
    )]
  );
}

fn drag_event(column: u16, row: u16) -> MouseEvent {
  MouseEvent {
    kind: MouseEventKind::Drag(MouseButton::Left),
    column,
    row,
    modifiers: KeyModifiers::NONE,
  }
}

fn up_event(column: u16, row: u16) -> MouseEvent {
  MouseEvent {
    kind: MouseEventKind::Up(MouseButton::Left),
    column,
    row,
    modifiers: KeyModifiers::NONE,
  }
}

#[test]
fn search_opened_playlist_enter_uses_displayed_track() {
  let mut app = track_table_app(20);
  app.track_table.context = Some(TrackTableContext::PlaylistSearch);
  app.search_results.selected_playlists_index = Some(1);
  app.search_results.playlists = Some(mock_playlist_page(3));
  let raw: Vec<rspotify::model::FullTrack> = (0..10).map(mock_track).collect();
  app.track_table.tracks = raw.iter().rev().cloned().collect();
  app.track_table_added_at = (0..10).map(|_| None).collect();
  app.track_table_raw_index = (0..10).rev().collect();
  app.track_table_sort = Some((TrackSortColumn::DateAdded, true));
  app.playlist_tracks = Some(rspotify::model::Page {
    href: String::new(),
    items: (0..10).map(mock_playlist_item).collect(),
    limit: 50,
    next: None,
    offset: 0,
    previous: None,
    total: 10,
  });
  let (tx, rx) = std::sync::mpsc::channel();
  app.io_tx = Some(tx);
  app.track_table.selected_index = 0;
  crate::handle_app(Key::Enter, &mut app);
  let dispatched: Vec<IoEvent> = rx.try_iter().collect();
  assert_eq!(
    dispatched,
    vec![IoEvent::StartPlaybackAt(
      Some("spotify:playlist:mockplaylist1".to_string()),
      Some("spotify:track:mocktrack9".to_string())
    )]
  );
}

#[test]
fn date_added_header_click_then_row_click_plays_displayed_song() {
  let mut app = track_table_app(20);
  app.track_table.context = Some(TrackTableContext::MyPlaylists);
  app.playlists = Some(mock_playlist_page(3));
  app.active_playlist_index = Some(0);
  let n = 517;
  let raw: Vec<rspotify::model::FullTrack> = (0..n).map(mock_track).collect();
  app.track_table.tracks = raw.clone();
  app.track_table_added_at = (0..n).map(|_| None).collect();
  app.track_table_raw_index = (0..n).collect();
  app.playlist_tracks = Some(rspotify::model::Page {
    href: String::new(),
    items: (0..n).map(mock_playlist_item).collect(),
    limit: 50,
    next: None,
    offset: 0,
    previous: None,
    total: n as u32,
  });
  let (tx, rx) = std::sync::mpsc::channel();
  app.io_tx = Some(tx);

  handle_mouse(click_event(170, 7), &mut app);
  assert_eq!(
    app.track_table_sort,
    Some((TrackSortColumn::DateAdded, true))
  );
  assert_eq!(app.track_table.tracks[0].name, "Mock Song 516");
  assert_eq!(app.track_table_raw_index[0], 516);
  assert_eq!(app.track_table_raw_index.len(), n);

  handle_mouse(click_event(50, 15), &mut app);
  assert_eq!(app.track_table.selected_index, 7);

  let dispatched: Vec<IoEvent> = rx.try_iter().collect();
  assert_eq!(
    dispatched,
    vec![IoEvent::StartPlaybackAt(
      Some("spotify:playlist:mockplaylist0".to_string()),
      Some("spotify:track:mocktrack509".to_string())
    )]
  );
}

#[test]
fn click_selects_row_under_cursor_with_scrolled_view() {
  let mut app = track_table_app(40);
  for _ in 0..10 {
    wheel_over_track_table(false, &mut app);
  }
  assert_eq!(app.track_table.scroll_offset, 6);
  handle_mouse(click_event(150, 10), &mut app);
  assert_eq!(app.track_table.selected_index, 8);
  handle_mouse(click_event(150, 8), &mut app);
  assert_eq!(app.track_table.selected_index, 6);
}

#[test]
fn click_selects_first_row_when_not_scrolled() {
  let mut app = track_table_app(40);
  handle_mouse(click_event(150, 8), &mut app);
  assert_eq!(app.track_table.selected_index, 0);
  handle_mouse(click_event(150, 13), &mut app);
  assert_eq!(app.track_table.selected_index, 5);
}

#[test]
fn playlist_title_row_click_activates_search_and_captures_typing() {
  let mut app = track_table_app(20);
  app.track_table.context = Some(TrackTableContext::MyPlaylists);
  app.playlists = Some(mock_playlist_page(3));
  app.active_playlist_index = Some(0);
  assert!(app.playlist_filter.is_none());
  handle_mouse(click_event(150, 6), &mut app);
  assert_eq!(app.playlist_filter, Some(String::new()));
  crate::handle_app(Key::Char('h'), &mut app);
  crate::handle_app(Key::Char('i'), &mut app);
  assert_eq!(app.playlist_filter, Some("hi".to_string()));
  assert_eq!(app.track_table.selected_index, 0);
  let toggle = app.user_config.keys.search_in_playlist.unwrap();
  crate::handle_app(toggle, &mut app);
  assert!(app.playlist_filter.is_none());
}

#[test]
fn playlist_picker_hover_does_not_move_selection_click_confirms() {
  let mut app = track_table_app(20);
  app.playlists = Some(mock_playlist_page(3));
  app.active_playlist_index = Some(0);
  app.open_add_to_playlist();
  assert!(matches!(
    app.get_current_route().active_block,
    ActiveBlock::Dialog(DialogContext::AddToPlaylist)
  ));
  assert_eq!(app.playlist_picker_index, 0);
  let hover = MouseEvent {
    kind: MouseEventKind::Moved,
    column: 90,
    row: 16,
    modifiers: KeyModifiers::NONE,
  };
  handle_mouse(hover, &mut app);
  assert!(matches!(
    app.get_current_route().active_block,
    ActiveBlock::Dialog(DialogContext::AddToPlaylist)
  ));
  assert_eq!(app.playlist_picker_index, 0);
  handle_mouse(click_event(90, 15), &mut app);
  assert_eq!(app.playlist_picker_index, 1);
  assert!(!matches!(
    app.get_current_route().active_block,
    ActiveBlock::Dialog(DialogContext::AddToPlaylist)
  ));
}

#[test]
fn playlist_picker_new_row_click_starts_naming() {
  let mut app = track_table_app(20);
  app.playlists = Some(mock_playlist_page(3));
  app.active_playlist_index = Some(0);
  app.open_add_to_playlist();
  let (tx, rx) = std::sync::mpsc::channel();
  app.io_tx = Some(tx);
  handle_mouse(click_event(90, 17), &mut app);
  assert!(app.naming_playlist);
  assert_eq!(app.playlist_picker_index, 3);
  assert!(matches!(
    app.get_current_route().active_block,
    ActiveBlock::Dialog(DialogContext::AddToPlaylist)
  ));
  assert!(rx.try_iter().collect::<Vec<_>>().is_empty());
  assert!(app.pending_track_uri.is_some());
}

#[test]
fn playbar_heart_click_toggles_save_on_now_playing() {
  let mut app = playback_app();
  let (tx, rx) = std::sync::mpsc::channel();
  app.io_tx = Some(tx);
  let (_, playbar, _) = main_layout(&app).unwrap();
  handle_mouse(click_event(4, playbar_song_row(playbar).y), &mut app);
  let dispatched: Vec<IoEvent> = rx.try_iter().collect();
  assert!(
    dispatched.iter().any(
      |e| matches!(e, IoEvent::ToggleSaveTrack(id) if id.as_str() == "spotify:track:mocktrack0")
    ),
    "heart click must toggle save, got: {:?}",
    dispatched
  );
  assert!(app.pending_track_uri.is_none());
  assert_eq!(
    app.get_current_route().active_block,
    ActiveBlock::TrackTable
  );
}

#[test]
fn playlist_search_loses_focus_when_navigating_away() {
  let mut app = track_table_app(20);
  app.track_table.context = Some(TrackTableContext::MyPlaylists);
  app.playlists = Some(mock_playlist_page(3));
  app.active_playlist_index = Some(0);
  app.playlist_filter = Some("hello".to_string());
  let (routes, _, _) = main_layout(&app).unwrap();
  let (left, _) = layout::sidebar_content_split(&app, routes);
  let (_lib, _sep, pl) = layout::sidebar_combined_split(&app, left);
  handle_mouse(click_event(5, pl.y + 2), &mut app);
  assert_eq!(
    app.get_current_route().active_block,
    ActiveBlock::MyPlaylists
  );
  assert!(app.playlist_filter.is_none());

  app.playlist_filter = Some("hello".to_string());
  app.push_navigation_stack(RouteId::Search, ActiveBlock::Empty);
  assert!(app.playlist_filter.is_none());
}

#[test]
fn made_for_you_row_click_dispatches_expand() {
  handle_mouse(
    MouseEvent {
      kind: MouseEventKind::Up(MouseButton::Left),
      column: 0,
      row: 0,
      modifiers: KeyModifiers::NONE,
    },
    &mut App::default(),
  );
  let mut app = App::default();
  app
    .made_for_you_custom
    .push(("My Mix".to_string(), "mix1".to_string()));
  app.size = Rect::new(0, 0, 200, 50);
  app.push_navigation_stack(RouteId::MadeForYou, ActiveBlock::MadeForYou);
  let (tx, rx) = std::sync::mpsc::channel();
  app.io_tx = Some(tx);

  handle_mouse(click_event(150, 10), &mut app);
  assert_eq!(app.made_for_you_index, 0);
  let dispatched: Vec<IoEvent> = rx.try_iter().collect();
  assert_eq!(
    dispatched,
    vec![IoEvent::GetMadeForYouPlaylistItems("mix1".into(), 0)]
  );
}

fn recently_played_app(n: usize, has_more: bool) -> (App, std::sync::mpsc::Receiver<IoEvent>) {
  handle_mouse(
    MouseEvent {
      kind: MouseEventKind::Up(MouseButton::Left),
      column: 0,
      row: 0,
      modifiers: KeyModifiers::NONE,
    },
    &mut App::default(),
  );
  let mut app = App::default();
  app.size = Rect::new(0, 0, 200, 50);
  app.push_navigation_stack(RouteId::RecentlyPlayed, ActiveBlock::RecentlyPlayed);
  let items: Vec<rspotify::model::PlayHistory> = (0..n)
    .map(|i| {
      serde_json::from_value(json!({
        "track": {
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
        },
        "played_at": "2024-01-01T00:00:00Z",
        "context": null,
      }))
      .unwrap()
    })
    .collect();
  app.recently_played.result = Some(rspotify::model::CursorBasedPage {
    href: String::new(),
    items,
    limit: if has_more { n as u32 } else { 0 },
    next: if has_more {
      Some("mock-cursor".to_string())
    } else {
      None
    },
    cursors: None,
    total: Some(n as u32),
  });
  let (tx, rx) = std::sync::mpsc::channel();
  app.io_tx = Some(tx);
  (app, rx)
}

#[test]
fn recently_played_load_more_click_loads_more_and_does_not_play() {
  let (mut app, rx) = recently_played_app(40, true);
  app.recently_played.index = 40;
  handle_mouse(click_event(150, 41), &mut app);
  assert_eq!(app.recently_played.index, 40);
  let dispatched: Vec<IoEvent> = rx.try_iter().collect();
  assert_eq!(dispatched, vec![IoEvent::GetMoreRecentlyPlayed(None)]);
}

#[test]
fn recently_played_row_click_plays_that_song() {
  let (mut app, rx) = recently_played_app(3, false);
  handle_mouse(click_event(150, 8), &mut app);
  assert_eq!(app.recently_played.index, 0);
  let dispatched: Vec<IoEvent> = rx.try_iter().collect();
  assert_eq!(
    dispatched,
    vec![IoEvent::StartPlayback(
      None,
      Some(vec![
        "spotify:track:mocktrack0".to_string(),
        "spotify:track:mocktrack1".to_string(),
        "spotify:track:mocktrack2".to_string(),
      ]),
      Some(0)
    )]
  );
}

#[test]
fn recently_played_enter_on_load_more_row_never_plays_when_list_exhausted() {
  let (mut app, rx) = recently_played_app(3, false);
  app.recently_played.index = 3;
  handle_app(Key::Enter, &mut app);
  let dispatched: Vec<IoEvent> = rx.try_iter().collect();
  assert!(dispatched.is_empty(), "dispatched: {:?}", dispatched);
}

#[test]
fn track_table_enter_on_missing_row_never_plays() {
  let mut app = track_table_app(20);
  app.track_table.context = Some(TrackTableContext::SavedTracks);
  let page = rspotify::model::Page {
    href: String::new(),
    items: (0..20)
      .map(|i| {
        serde_json::from_value(json!({
          "added_at": "2024-01-01T00:00:00Z",
          "track": {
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
          },
        }))
        .unwrap()
      })
      .collect(),
    limit: 50,
    next: None,
    offset: 0,
    previous: None,
    total: 20,
  };
  app.library.saved_tracks.add_pages(page);
  app.track_table.selected_index = 20;
  let (tx, rx) = std::sync::mpsc::channel();
  app.io_tx = Some(tx);
  handle_app(Key::Enter, &mut app);
  let dispatched: Vec<IoEvent> = rx.try_iter().collect();
  assert!(dispatched.is_empty(), "dispatched: {:?}", dispatched);
}

fn device_app() -> App {
  fn mock_device(id: &str) -> rspotify::model::Device {
    serde_json::from_value(json!({
      "id": id,
      "is_active": false,
      "is_private_session": false,
      "is_restricted": false,
      "name": id,
      "type": "Computer",
      "volume_percent": 50,
    }))
    .unwrap()
  }
  let mut app = track_table_app(0);
  app.devices = Some(vec![mock_device("d-active"), mock_device("d-other")]);
  let playback: rspotify::model::CurrentPlaybackContext = serde_json::from_value(json!({
    "device": {
      "id": "d-active",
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
    "is_playing": true,
    "item": null,
    "currently_playing_type": "track",
    "actions": { "disallows": {} },
  }))
  .unwrap();
  app.current_playback_context = Some(playback);
  app.selected_device_index = Some(0);
  app.push_navigation_stack(RouteId::SelectedDevice, ActiveBlock::SelectDevice);
  app
}

#[test]
fn click_other_device_row_dispatches_transfer() {
  let mut app = device_app();
  let (tx, rx) = std::sync::mpsc::channel();
  app.io_tx = Some(tx);
  handle_mouse(click_event(10, 15), &mut app);
  assert_eq!(app.selected_device_index, Some(1));
  let dispatched: Vec<IoEvent> = rx.try_iter().collect();
  assert_eq!(
    dispatched,
    vec![IoEvent::TransferPlaybackToDevice("d-other".to_string())]
  );
}

#[test]
fn click_current_device_row_closes_screen_without_request() {
  let mut app = device_app();
  let (tx, rx) = std::sync::mpsc::channel();
  app.io_tx = Some(tx);
  handle_mouse(click_event(10, 14), &mut app);
  assert!(rx.try_iter().collect::<Vec<_>>().is_empty());
  assert_ne!(
    app.get_current_route().id,
    sptune_core::app::RouteId::SelectedDevice
  );
}

fn playback_app() -> App {
  let mut app = track_table_app(20);
  let playback: rspotify::model::CurrentPlaybackContext = serde_json::from_value(json!({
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
    "is_playing": true,
    "item": mock_track(0),
    "currently_playing_type": "track",
    "actions": { "disallows": {} },
  }))
  .unwrap();
  app.current_playback_context = Some(playback);
  app
}

#[test]
fn click_on_progress_bar_seeks() {
  let mut app = playback_app();
  handle_mouse(click_event(100, 47), &mut app);
  assert!(app.seek_ms.is_some());
  let seek = app.seek_ms.unwrap();
  assert!((85_000..95_000).contains(&seek), "seek = {}", seek);
  handle_mouse(click_event(61, 47), &mut app);
  assert_eq!(app.seek_ms, Some(0));
  handle_mouse(click_event(65, 47), &mut app);
  assert!((0..3_000).contains(&app.seek_ms.unwrap()));
}

#[test]
fn click_playlists_row_toggles_show_playlists() {
  let mut app = playback_app();
  app.set_current_route_state(Some(ActiveBlock::HelpMenu), None);
  assert!(app.show_playlists);
  handle_mouse(click_event(10, 11), &mut app);
  assert!(!app.show_playlists);
  handle_mouse(click_event(10, 11), &mut app);
  assert!(app.show_playlists);
}

#[test]
fn click_mouse_settings_row_toggles_enable_mouse() {
  let mut app = playback_app();
  app.set_current_route_state(Some(ActiveBlock::HelpMenu), None);
  assert!(app.user_config.behavior.enable_mouse);
  handle_mouse(click_event(100, 29), &mut app);
  assert!(!app.user_config.behavior.enable_mouse);
  handle_mouse(click_event(100, 29), &mut app);
  assert!(app.user_config.behavior.enable_mouse);
}

#[test]
fn click_theme_row_cycles_presets_then_back_to_custom() {
  use sptune_core::user_config::theme_presets;
  let mut app = playback_app();
  app.set_current_route_state(Some(ActiveBlock::HelpMenu), None);
  let presets = theme_presets();
  assert_eq!(app.theme_preset_index, None);
  handle_mouse(click_event(10, 5), &mut app);
  assert_eq!(app.theme_preset_index, Some(0));
  assert_eq!(app.user_config.theme.background, presets[0].1.background);
  handle_mouse(click_event(10, 5), &mut app);
  assert_eq!(app.theme_preset_index, Some(1));
  assert_eq!(app.user_config.theme.background, presets[1].1.background);
  handle_mouse(click_event(10, 5), &mut app);
  assert_eq!(app.theme_preset_index, Some(2));
  assert_eq!(app.user_config.theme.background, presets[2].1.background);
  handle_mouse(click_event(10, 5), &mut app);
  assert_eq!(app.theme_preset_index, None);
  assert_eq!(
    app.user_config.theme.background,
    app.config_theme.background
  );
}

#[test]
fn click_seek_by_typing_row_toggles_setting() {
  let mut app = playback_app();
  app.set_current_route_state(Some(ActiveBlock::HelpMenu), None);
  assert!(!app.user_config.behavior.seek_by_typing);
  handle_mouse(click_event(10, 20), &mut app);
  assert!(app.user_config.behavior.seek_by_typing);
  handle_mouse(click_event(10, 20), &mut app);
  assert!(!app.user_config.behavior.seek_by_typing);
}

#[test]
fn click_volume_box_changes_volume() {
  let mut app = playback_app();
  handle_mouse(click_event(188, 46), &mut app);
  assert!(app.is_loading);
  assert_eq!(app.volume_preview, Some(82));
}

#[test]
fn drag_on_progress_bar_previews_then_seeks() {
  let mut app = playback_app();
  handle_mouse(click_event(100, 47), &mut app);
  assert!(app.scrubbing_playbar);
  assert!(!app.is_loading);
  assert!((85_000..95_000).contains(&app.seek_ms.unwrap()));
  handle_mouse(drag_event(130, 47), &mut app);
  assert!(!app.is_loading);
  let preview = app.seek_ms.unwrap();
  assert!(
    (165_000..172_000).contains(&preview),
    "preview = {}",
    preview
  );
  handle_mouse(drag_event(72, 47), &mut app);
  assert!(!app.is_loading);
  let preview = app.seek_ms.unwrap();
  assert!((12_000..24_000).contains(&preview), "preview = {}", preview);
  handle_mouse(up_event(72, 47), &mut app);
  assert!(!app.scrubbing_playbar);
  assert!(app.is_loading);
  assert!((12_000..24_000).contains(&app.seek_ms.unwrap()));
}

#[test]
fn drag_on_volume_previews_then_commits() {
  let mut app = playback_app();
  handle_mouse(click_event(188, 46), &mut app);
  assert!(app.is_loading);
  assert_eq!(app.volume_preview, Some(82));
  app.is_loading = false;
  handle_mouse(drag_event(178, 46), &mut app);
  assert_eq!(app.volume_preview, Some(23));
  handle_mouse(drag_event(185, 46), &mut app);
  assert_eq!(app.volume_preview, Some(64));
  assert!(!app.is_loading);
  handle_mouse(up_event(185, 46), &mut app);
  assert!(app.is_loading);
  assert_eq!(app.volume_preview, Some(64));
}

#[test]
fn click_without_drag_seeks_once_on_release() {
  let (tx, rx) = std::sync::mpsc::channel();
  let mut app = playback_app();
  app.io_tx = Some(tx);
  handle_mouse(click_event(100, 47), &mut app);
  let seek = app.seek_ms.unwrap();
  assert!(!app.is_loading);
  assert!(rx.try_recv().is_err());
  handle_mouse(up_event(100, 47), &mut app);
  assert!(!app.scrubbing_playbar);
  assert_eq!(app.seek_ms, Some(seek));
  assert!(app.is_loading);
  assert_eq!(app.volume_preview, None);
  let events: Vec<IoEvent> = rx.try_iter().collect();
  assert_eq!(events, vec![IoEvent::Seek(seek as u32)]);
}

#[test]
fn jitter_drag_to_same_volume_commits_nothing() {
  let mut app = playback_app();
  handle_mouse(click_event(188, 46), &mut app);
  assert!(app.is_loading);
  app.is_loading = false;
  handle_mouse(drag_event(188, 46), &mut app);
  handle_mouse(up_event(188, 46), &mut app);
  assert!(!app.is_loading);
  assert_eq!(app.volume_preview, Some(82));
}

#[test]
fn jitter_drag_to_same_position_seeks_once() {
  let (tx, rx) = std::sync::mpsc::channel();
  let mut app = playback_app();
  app.io_tx = Some(tx);
  handle_mouse(click_event(100, 47), &mut app);
  handle_mouse(drag_event(100, 47), &mut app);
  assert!(!app.is_loading);
  handle_mouse(up_event(100, 47), &mut app);
  assert!(app.is_loading);
  let events: Vec<IoEvent> = rx.try_iter().collect();
  assert_eq!(events.len(), 1);
  assert!(matches!(events[0], IoEvent::Seek(_)));
}

#[test]
fn click_prev_and_next_buttons_dispatch() {
  let (tx, rx) = std::sync::mpsc::channel();
  let mut app = playback_app();
  app.io_tx = Some(tx);
  let ctx = app.current_playback_context.as_ref().unwrap();
  let controls = build_playbar_controls(ctx.is_playing);
  let (_, playbar, _) = main_layout(&app).unwrap();
  let mut btn_x = playbar_controls_x(playbar, &controls);
  let mut prev_x = None;
  let mut next_x = None;
  for (kind, text) in &controls {
    let w = text.width() as u16;
    if matches!(kind, PlaybarButton::Prev) {
      prev_x = Some(btn_x + w / 2);
    }
    if matches!(kind, PlaybarButton::Next) {
      next_x = Some(btn_x + w / 2);
    }
    btn_x += w + 1;
  }
  let ctrl_y = sptune_tui::layout::playbar_controls_row(playbar).y;
  app.song_progress_ms = 1_000;
  handle_mouse(click_event(prev_x.unwrap(), ctrl_y), &mut app);
  handle_mouse(click_event(next_x.unwrap(), ctrl_y), &mut app);
  app.song_progress_ms = 10_000;
  handle_mouse(click_event(prev_x.unwrap(), ctrl_y), &mut app);
  let events: Vec<IoEvent> = rx.try_iter().collect();
  assert_eq!(
    events,
    vec![IoEvent::PreviousTrack, IoEvent::NextTrack, IoEvent::Seek(0)]
  );
}

#[test]
fn click_play_pause_button_dispatches() {
  let mut app = playback_app();
  let ctx = app.current_playback_context.as_ref().unwrap();
  let controls = build_playbar_controls(ctx.is_playing);
  let (_, playbar, _) = main_layout(&app).unwrap();
  let mut btn_x = playbar_controls_x(playbar, &controls);
  let mut play_x = None;
  for (kind, text) in controls {
    let w = text.width() as u16;
    if matches!(kind, PlaybarButton::PlayPause) {
      play_x = Some(btn_x + w / 2);
    }
    btn_x += w + 1;
  }
  let play_x = play_x.unwrap();
  handle_mouse(
    click_event(play_x, sptune_tui::layout::playbar_controls_row(playbar).y),
    &mut app,
  );
  assert!(app.is_loading);
  app.is_loading = false;
  handle_mouse(click_event(play_x + 2, playbar.y), &mut app);
  assert!(app.is_loading);
  app.pop_navigation_stack();
  let ctx = app.current_playback_context.as_ref().unwrap();
  let title = build_playbar_title(
    if ctx.is_playing { "Playing" } else { "Paused" },
    &ctx.device.name,
    sptune_tui::layout::playbar_title_max_width(playbar.width, app.processes_suspended),
  );
  let glyph_right = playbar.x + 1 + title.width() as u16;
  for cell in [glyph_right - 1, glyph_right - 2, glyph_right - 3] {
    handle_mouse(click_event(cell, playbar.y), &mut app);
    assert_eq!(
      app.get_current_route().id,
      sptune_core::app::RouteId::MusicView
    );
    handle_mouse(click_event(cell, playbar.y), &mut app);
    assert_ne!(
      app.get_current_route().id,
      sptune_core::app::RouteId::MusicView
    );
  }
  app.is_loading = false;
  handle_mouse(click_event(glyph_right - 4, playbar.y), &mut app);
  assert!(app.is_loading);
}

#[test]
fn playlist_filter_click_maps_to_correct_track() {
  let mut app = track_table_app(6);
  app.track_table.context = Some(TrackTableContext::MyPlaylists);
  app.track_table.tracks[0].name = "one".to_string();
  app.track_table.tracks[1].name = "two".to_string();
  app.track_table.tracks[2].name = "xenon".to_string();
  app.track_table.tracks[3].name = "three".to_string();
  app.track_table.tracks[4].name = "x-ray".to_string();
  app.track_table.tracks[5].name = "five".to_string();

  app.playlist_filter = Some("x".to_string());
  assert!(app.playlist_search_active());
  handle_mouse(click_event(150, 8), &mut app);
  assert_eq!(app.track_table.selected_index, 2);
  app.playlist_filter = Some("x".to_string());
  handle_mouse(click_event(150, 9), &mut app);
  assert_eq!(app.track_table.selected_index, 4);
}

#[test]
fn second_playlist_search_after_scroll_clicks_filtered_track() {
  let mut app = track_table_app(120);
  app.track_table.context = Some(TrackTableContext::MyPlaylists);
  app.track_table.tracks[110].name = "target-one".to_string();
  app.track_table.tracks[5].name = "second-match".to_string();
  app.track_table.scroll_offset = 100;
  app.playlist_filter = Some("second-match".to_string());

  handle_mouse(click_event(150, 8), &mut app);
  assert_eq!(app.track_table.selected_index, 5);
  assert!(app.playlist_filter.is_none());
}

#[test]
fn music_view_details_click_sets_copied_banner() {
  let mut app = playback_app();
  app.push_navigation_stack(RouteId::MusicView, ActiveBlock::MusicView);
  let rects = sptune_tui::music_view::music_view_rects(&app, Rect::new(0, 0, 200, 50));
  handle_mouse(
    click_event(rects.details.x + 2, rects.details.y + 2),
    &mut app,
  );
  assert!(app
    .music_copied_until
    .is_some_and(|t| t > std::time::Instant::now()));
}

#[test]
fn escape_from_music_view_restores_the_previous_route() {
  let mut app = track_table_app(5);
  let before = app.get_current_route().active_block;
  app.push_navigation_stack(
    sptune_core::app::RouteId::MusicView,
    sptune_core::app::ActiveBlock::MusicView,
  );
  assert_eq!(
    app.get_current_route().id,
    sptune_core::app::RouteId::MusicView
  );
  handle_app(Key::Esc, &mut app);
  assert_eq!(
    app.get_current_route().id,
    sptune_core::app::RouteId::TrackTable
  );
  assert_eq!(app.get_current_route().active_block, before);
  assert_ne!(
    app.get_current_route().active_block,
    sptune_core::app::ActiveBlock::Empty
  );
}

#[test]
fn collapsed_library_toggle_and_playlist_reentry_work() {
  let (tx, rx) = std::sync::mpsc::channel();
  let mut app = playback_app();
  app.io_tx = Some(tx);
  app.playlists = Some(mock_playlist_page(2));
  handle_mouse(click_event(10, 7), &mut app);
  assert!(app.sidebar_minimized);
  handle_mouse(click_event(1, 7), &mut app);
  assert!(!app.sidebar_minimized);

  app.sidebar_minimized = true;
  app.active_playlist_index = Some(0);
  app.track_table.context = Some(TrackTableContext::MyPlaylists);
  app.push_navigation_stack(RouteId::Artist, ActiveBlock::ArtistBlock);
  let (routes, _, _) = main_layout(&app).unwrap();
  let (left, _) = layout::sidebar_content_split(&app, routes);
  let (_, _, playlists) = layout::sidebar_combined_split(&app, left);
  handle_mouse(click_event(playlists.x, playlists.y + 1), &mut app);
  let dispatched: Vec<IoEvent> = rx.try_iter().collect();
  assert_eq!(
    dispatched,
    vec![IoEvent::GetPlaylistItems(
      "spotify:playlist:mockplaylist0".to_string(),
      0
    )]
  );
}

fn moved_event(column: u16, row: u16) -> MouseEvent {
  MouseEvent {
    kind: MouseEventKind::Moved,
    column,
    row,
    modifiers: KeyModifiers::NONE,
  }
}

#[test]
fn made_for_you_hover_maps_below_paste_box() {
  let mut app = playback_app();
  app.user_config.behavior.enable_animations = true;
  app.made_for_you_custom = vec![
    ("Daily Mix 1".into(), "mix1".into()),
    ("Daily Mix 2".into(), "mix2".into()),
  ];
  app.push_navigation_stack(RouteId::MadeForYou, ActiveBlock::MadeForYou);
  let (routes, _, _) = main_layout(&app).unwrap();
  let (_, right) = layout::sidebar_content_split(&app, routes);

  handle_mouse(moved_event(right.x + 2, right.y + 1), &mut app);
  assert_eq!(app.hovered_list_index, None);

  handle_mouse(moved_event(right.x + 2, right.y + 4), &mut app);
  assert_eq!(app.hovered_list_index, Some(0));
  handle_mouse(moved_event(right.x + 2, right.y + 5), &mut app);
  assert_eq!(app.hovered_list_index, Some(1));
}

#[test]
fn artist_hover_maps_below_header_and_tabs() {
  let mut app = playback_app();
  app.user_config.behavior.enable_animations = true;
  app.artist = Some(sptune_core::app::Artist {
      artist_id: "art1".into(),
      artist_name: "Test Artist".into(),
      albums: rspotify::model::Page {
        href: String::new(),
        items: vec![],
        limit: 0,
        next: None,
        offset: 0,
        previous: None,
        total: 0,
      },
      singles: rspotify::model::Page {
        href: String::new(),
        items: vec![],
        limit: 0,
        next: None,
        offset: 0,
        previous: None,
        total: 0,
      },
      eps: rspotify::model::Page {
        href: String::new(),
        items: vec![],
        limit: 0,
        next: None,
        offset: 0,
        previous: None,
        total: 0,
      },
      appears_on: rspotify::model::Page {
        href: String::new(),
        items: vec![],
        limit: 0,
        next: None,
        offset: 0,
        previous: None,
        total: 0,
      },
      related_artists: vec![],
      top_tracks: vec![
        serde_json::from_value(serde_json::json!({
          "album": { "album_type": null, "artists": [], "available_markets": [], "external_urls": {}, "href": null, "id": null, "images": [], "name": "A", "release_date": null, "release_date_precision": null },
          "artists": [], "available_markets": [], "disc_number": 1, "duration_ms": 1000,
          "explicit": false, "external_ids": {}, "external_urls": {}, "href": null,
          "id": "track1", "is_local": false, "is_playable": true, "name": "Song 1",
          "popularity": 0, "preview_url": null, "track_number": 1, "type": "track",
          "uri": "spotify:track:track1"
        }))
        .unwrap(),
      ],
      top_tracks_has_more: false,
      top_tracks_total: 1,
      selected_album_index: 0,
      selected_singles_index: 0,
      selected_eps_index: 0,
      selected_appears_on_index: 0,
      selected_related_artist_index: 0,
      selected_top_track_index: 0,
      artist_hovered_block: ArtistBlock::TopTracks,
      artist_selected_block: ArtistBlock::TopTracks,
      followers: None,
      genres: vec![],
      image_url: None,
      is_following: None,
      meta: None,
    });
  app.push_navigation_stack(RouteId::Artist, ActiveBlock::ArtistBlock);
  let (routes, _, _) = main_layout(&app).unwrap();
  let (_, right) = layout::sidebar_content_split(&app, routes);
  let (_, _, list_rect) = layout::artist_layout(right, ArtistBlock::TopTracks);

  handle_mouse(moved_event(right.x + 2, right.y + 2), &mut app);
  assert_eq!(app.hovered_list_index, None);

  handle_mouse(moved_event(list_rect.x + 2, list_rect.y + 2), &mut app);
  assert_eq!(app.hovered_list_index, Some(0));
}

#[test]
fn sidebar_playlist_click_preserves_scroll_offset() {
  let mut app = App::default();
  app.size = Rect::new(0, 0, 140, 40);
  app.show_library = true;
  app.show_playlists = true;
  app.user_config.behavior.experimental_playlist_covers = true;
  app.playlists = Some(rspotify::model::Page {
    href: String::new(),
    items: (0..30)
      .map(|i| {
        serde_json::from_value(serde_json::json!({
          "collaborative": false,
          "external_urls": {},
          "href": format!("spotify:playlist:pl{}", i),
          "id": format!("pl{}", i),
          "images": [],
          "name": format!("Playlist {}", i),
          "owner": {
            "display_name": "U",
            "external_urls": {},
            "followers": null,
            "href": "spotify:user:u",
            "id": "u",
            "images": [],
          },
          "public": null,
          "snapshot_id": format!("s{}", i),
          "tracks": { "href": "", "total": 1 },
          "type": "playlist",
        }))
        .unwrap()
      })
      .collect(),
    limit: 50,
    next: None,
    offset: 0,
    previous: None,
    total: 30,
  });
  app.playlist_scroll_offset = 10;
  let (routes, _, _) = main_layout(&app).unwrap();
  let (left, _) = layout::sidebar_content_split(&app, routes);
  let (_, _, pl_sec) = layout::sidebar_combined_split(&app, left);
  handle_mouse(click_event(pl_sec.x + 2, pl_sec.y + 1 + 3), &mut app);
  assert_eq!(app.selected_playlist_index, Some(11));
  assert_eq!(app.playlist_scroll_offset, 10);
}

#[test]
fn playlist_search_click_in_cover_mode_with_has_more_maps_matched_track() {
  let mut app = track_table_app(10);
  app.user_config.behavior.experimental_playlist_covers = true;
  app.track_table.context = Some(TrackTableContext::MyPlaylists);
  app.playlist_tracks = Some(rspotify::model::Page {
    href: String::new(),
    items: vec![],
    limit: 50,
    next: Some("next".to_string()),
    offset: 0,
    previous: None,
    total: 100,
  });
  app.track_table.tracks[3].name = "wat-first".to_string();
  app.track_table.tracks[7].name = "wat-second".to_string();
  app.playlist_filter = Some("wat".to_string());

  let (routes, _, _) = main_layout(&app).unwrap();
  let (_, right) = layout::sidebar_content_split(&app, routes);
  let (header_off, _, viewport) =
    sptune_tui::layout::table_row_metrics(right.height.saturating_sub(2), true);
  let row_start = right.y + 1 + header_off + 1;
  let body_rows = right
    .height
    .saturating_sub(2)
    .saturating_sub(header_off + 1);
  let y1 = sptune_tui::layout::cover_row_y(row_start, body_rows, viewport, 1);

  handle_mouse(click_event(right.x + 12, y1 + 1), &mut app);
  assert_eq!(app.track_table.selected_index, 7);
  assert!(app.playlist_filter.is_none());
}

#[test]
fn help_menu_bottom_rows_toggle_even_when_overlapping_playbar() {
  let mut app = App::default();
  let (tx, rx) = std::sync::mpsc::channel();
  app.io_tx = Some(tx);
  app.size = Rect::new(0, 0, 120, 52);
  app.set_current_route_state(Some(ActiveBlock::HelpMenu), None);
  let settings = sptune_tui::layout::help_full_rect(Rect::new(0, 0, 120, 52));
  assert!(!app.user_config.behavior.experimental_playlist_covers);
  handle_mouse(click_event(settings.x + 4, settings.y + 1 + 4), &mut app);
  assert!(app.user_config.behavior.experimental_playlist_covers);
  let y_clear = settings.y + 1 + (sptune_tui::layout::SETTINGS_ROW_COUNT - 1);
  let (_, playbar, _) = main_layout(&app).unwrap();
  assert!(y_clear >= playbar.y);
  handle_mouse(click_event(settings.x + 4, y_clear), &mut app);
  assert!(rx.try_iter().any(|e| matches!(e, IoEvent::CleanCache)));
}

#[test]
fn multi_result_playlist_search_clicks_select_exact_tracks() {
  for cover_mode in [false, true] {
    let mut app = track_table_app(10);
    app.user_config.behavior.experimental_playlist_covers = cover_mode;
    app.track_table.context = Some(TrackTableContext::MyPlaylists);
    app.track_table.tracks[1].name = "wat-a".to_string();
    app.track_table.tracks[4].name = "wat-b".to_string();
    app.track_table.tracks[8].name = "wat-c".to_string();

    let (routes, _, _) = main_layout(&app).unwrap();
    let (_, right) = layout::sidebar_content_split(&app, routes);
    let (header_off, _, viewport) =
      sptune_tui::layout::table_row_metrics(right.height.saturating_sub(2), cover_mode);
    let row_start = right.y + 1 + header_off + 1;
    let body_rows = right
      .height
      .saturating_sub(2)
      .saturating_sub(header_off + 1);

    for (match_i, expected_idx) in [(0usize, 1usize), (1, 4), (2, 8)] {
      app.playlist_filter = Some("wat".to_string());
      let y = if cover_mode {
        sptune_tui::layout::cover_row_y(row_start, body_rows, viewport, match_i) + 1
      } else {
        row_start + match_i as u16
      };
      handle_mouse(click_event(right.x + 12, y), &mut app);
      assert_eq!(app.track_table.selected_index, expected_idx);
      assert!(app.playlist_filter.is_none());
    }
  }
}

#[test]
fn fuzzy_match_earlier_track_keeps_click_alignment() {
  let mut app = track_table_app(5);
  app.track_table.context = Some(TrackTableContext::MyPlaylists);
  app.track_table.tracks[1].name = "w-a-t-fuzzy".to_string();
  app.track_table.tracks[3].name = "water".to_string();
  app.playlist_filter = Some("wat".to_string());
  assert!(app.playlist_filter_matches(&app.track_table.tracks[1]));
  assert!(app.playlist_filter_matches(&app.track_table.tracks[3]));

  let (routes, _, _) = main_layout(&app).unwrap();
  let (_, right) = layout::sidebar_content_split(&app, routes);
  let (header_off, _, _) =
    sptune_tui::layout::table_row_metrics(right.height.saturating_sub(2), false);
  let row_start = right.y + 1 + header_off + 1;

  handle_mouse(click_event(right.x + 12, row_start + 1), &mut app);
  assert_eq!(app.track_table.selected_index, 3);
}
