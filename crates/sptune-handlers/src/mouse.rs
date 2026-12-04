use super::handle_app;
use crate::app::{
  visible_library_options, ActiveBlock, AlbumTableContext, App, ArtistBlock, DialogContext,
  RouteId, SearchResultBlock, TrackSortColumn, TrackTableContext,
};
use crate::backend::IoEvent;
use crate::event::Key;
use crate::tui::layout;
use crate::tui::layout::{
  build_playbar_controls, build_playbar_title, gear_click_rect, get_main_layout_margin,
  minimize_click_rect, playbar_artist_row, playbar_controls_x, playbar_progress_rect,
  playbar_song_row, playbar_text_click_range, playbar_volume_rect, search_box_rect,
  song_table_columns, song_table_viewport, sort_column_for, track_table_with_date, PlaybarButton,
  SongColumnFlags, HEADER_HEIGHT, PLAYBAR_HEART_WIDTH, PLAYBAR_HEIGHT, PLAYBAR_TIME_LEN,
  VOLUME_BAR_LEN, VOLUME_LABEL_LEN,
};
use crate::tui::ColumnId;
use crossterm::event::{MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use rspotify::model::PlayableItem;
use rspotify::prelude::Id;
use unicode_width::UnicodeWidthStr;

thread_local! {
  // Active scrollbar thumb drag: where the grab started and the geometry to
  // map the cursor back to a list offset while dragging.
  static SCROLLBAR_DRAG: std::cell::RefCell<Option<ScrollbarDrag>> = const { std::cell::RefCell::new(None) };
  // Active playbar scrub drag: music or volume bar, mapping cursor x back to
  // a value while dragging.
  static PLAYBAR_DRAG: std::cell::RefCell<Option<PlaybarDrag>> = const { std::cell::RefCell::new(None) };
  static SIDEBAR_DRAG: std::cell::RefCell<Option<SidebarDrag>> = const { std::cell::RefCell::new(None) };
  static LIBRARY_DRAG: std::cell::RefCell<Option<SidebarDrag>> = const { std::cell::RefCell::new(None) };
}

// Active scrollbar thumb drag state (thread-local, see SCROLLBAR_DRAG).
#[derive(Clone)]
struct ScrollbarDrag {
  right: Rect,
  block: ActiveBlock,
  count: usize,
  viewport: usize,
  grab_offset: usize,
}

#[derive(Clone, Copy)]
enum MusicResizeAxis {
  Columns,
  Lyrics,
  Cover,
}

#[derive(Clone)]
struct SidebarDrag {
  start_x: u16,
  start_width: u16,
}

// Active music/volume bar scrub (thread-local, see PLAYBAR_DRAG). `dragged`
// becomes true after the first Drag tick, so a plain click commits nothing.
// `pressed` is the value the press already dispatched; release commits only
// when the preview differs, so a 1px jitter Drag can't double the request.
#[derive(Clone)]
struct PlaybarDrag {
  music: bool,
  bar_x: u16,
  bar_w: u16,
  duration_ms: u32,
  dragged: bool,
  pressed: u32,
}

pub fn handle_mouse(mouse: MouseEvent, app: &mut App) {
  // Allow settings panel to re-enable mouse even when disabled
  if !app.user_config.terminal.enable_mouse
    && app.get_current_route().active_block != ActiveBlock::HelpMenu
  {
    return;
  }
  match mouse.kind {
    MouseEventKind::ScrollUp => {
      if handle_add_to_playlist_scroll(true, app) {
        return;
      }
      handle_wheel(true, mouse, app);
    }
    MouseEventKind::ScrollDown => {
      if handle_add_to_playlist_scroll(false, app) {
        return;
      }
      handle_wheel(false, mouse, app);
    }
    MouseEventKind::Down(MouseButton::Left) => {
      let (x, y) = (mouse.column, mouse.row);

      if x >= app.size.width || y >= app.size.height {
        return;
      }
      // The device selector is a fullscreen route drawn over the main
      // layout: sidebar/library/scrollbar geometry underneath is not visible,
      // so those pre-checks must not swallow the click.
      if app.get_current_route().active_block != ActiveBlock::SelectDevice {
        if handle_confirm_remove_dialog_click(x, y, app) {
          return;
        }
        if handle_add_to_playlist_dialog_click(x, y, app) {
          return;
        }
        if handle_library_drag_down(x, y, app) {
          return;
        }
        if handle_sidebar_drag_down(x, y, app) {
          return;
        }
        if handle_music_view_drag_down(x, y, app) {
          return;
        }
        // Press on the scrollbar thumb starts a drag
        if handle_scrollbar_down(x, y, app) {
          return;
        }
      }
      // One click = select + activate (Enter). No double-click needed.
      if handle_left_click(x, y, app) {
        handle_app(Key::Enter, app);
      }
    }
    MouseEventKind::Drag(MouseButton::Left) => {
      if handle_library_drag(mouse.row, app) {
        return;
      }
      if handle_sidebar_drag(mouse.column, app) {
        return;
      }
      if handle_music_view_drag(mouse.column, mouse.row, app) {
        return;
      }
      PLAYBAR_DRAG.with(|d| {
        if let Some(drag) = d.borrow_mut().as_mut() {
          drag.dragged = true;
          let (x, _y) = (mouse.column, mouse.row);
          if drag.music {
            if !app.user_config.terminal.progress_seek {
              return;
            }
            let clamped_x = (x as f32).clamp(
              drag.bar_x as f32,
              (drag.bar_x + drag.bar_w.saturating_sub(1)) as f32,
            );
            // The last cell maps to the full duration (same as click-to-seek),
            // so a drag to the right edge reaches the end of the track.
            let fraction = if clamped_x == (drag.bar_x + drag.bar_w.saturating_sub(1)) as f32 {
              1.0
            } else {
              (clamped_x - drag.bar_x as f32) / drag.bar_w as f32
            };
            let ms = (drag.duration_ms as f32 * fraction) as u32;
            app.preview_seek(ms);
          } else {
            let percent =
              (((x as i32 - drag.bar_x as i32) * 100) / drag.bar_w as i32).clamp(0, 100);
            // Last cell = 100% (mirrors the music-bar end snap): dragging to
            // the right edge reaches full volume instead of 98%.
            let percent = if x >= drag.bar_x + drag.bar_w.saturating_sub(1) {
              100
            } else {
              percent
            };
            app.volume_preview = Some(percent as u8);
          }
        }
      });
      handle_scrollbar_drag(mouse.row, app);
    }
    MouseEventKind::Moved => {
      if handle_confirm_remove_hover(mouse.column, mouse.row, app) {
        return;
      }
      if handle_add_to_playlist_hover(mouse.column, mouse.row, app) {
        return;
      }
      // Moved only fires with no mouse button held: clear any stale drag state
      // left behind if the user released the button outside the terminal window.
      SIDEBAR_DRAG.with(|d| *d.borrow_mut() = None);
      LIBRARY_DRAG.with(|d| *d.borrow_mut() = None);
      SCROLLBAR_DRAG.with(|d| *d.borrow_mut() = None);
      MUSIC_VIEW_DRAG.with(|d| *d.borrow_mut() = None);
      PLAYBAR_DRAG.with(|d| {
        if d.borrow_mut().take().is_some() {
          app.scrubbing_playbar = false;
        }
      });
      handle_hover(mouse.column, mouse.row, app);
    }
    MouseEventKind::Up(MouseButton::Left) => {
      SIDEBAR_DRAG.with(|d| *d.borrow_mut() = None);
      LIBRARY_DRAG.with(|d| *d.borrow_mut() = None);
      SCROLLBAR_DRAG.with(|d| *d.borrow_mut() = None);
      MUSIC_VIEW_DRAG.with(|d| *d.borrow_mut() = None);
      // Commit music seek once on release (press only previews, so dragging
      // never causes a 1ms audio blip at the mouse-down point). Keep
      // volume_preview intact while ChangeVolume is in flight so the bar
      // never snaps back to the old server volume; backend clears it on reply.
      PLAYBAR_DRAG.with(|d| {
        if let Some(drag) = d.borrow_mut().take() {
          if drag.music {
            app.scrubbing_playbar = false;
            if app.user_config.terminal.progress_seek {
              if let Some(ms) = app.seek_ms {
                app.seek_to(ms as u32);
              }
            }
          } else if drag.dragged {
            if let Some(pct) = app.volume_preview {
              if pct as u32 != drag.pressed {
                app.dispatch(IoEvent::ChangeVolume(pct));
              }
            }
          }
        }
      });
    }
    _ => {}
  }
}

thread_local! {
  static MUSIC_VIEW_DRAG: std::cell::RefCell<Option<MusicResizeAxis>> = const { std::cell::RefCell::new(None) };
}

fn handle_music_view_drag_down(x: u16, y: u16, app: &App) -> bool {
  if app.get_current_route().active_block != ActiveBlock::MusicView {
    return false;
  }
  let area = Rect::new(0, 0, app.size.width, app.size.height);
  let rects = crate::tui::music_view::music_view_rects(app, area);
  let on_vertical = x.abs_diff(rects.right.x) <= 1;
  let on_lyrics = x < rects.right.x && y.abs_diff(rects.visualizer.y) <= 1;
  let on_cover = x >= rects.right.x && y.abs_diff(rects.details.y) <= 1;
  let axis = if on_vertical {
    Some(MusicResizeAxis::Columns)
  } else if on_lyrics {
    Some(MusicResizeAxis::Lyrics)
  } else if on_cover {
    Some(MusicResizeAxis::Cover)
  } else {
    None
  };
  if let Some(axis) = axis {
    MUSIC_VIEW_DRAG.with(|d| *d.borrow_mut() = Some(axis));
    return true;
  }
  false
}

fn handle_music_view_drag(x: u16, y: u16, app: &mut App) -> bool {
  let axis = MUSIC_VIEW_DRAG.with(|d| *d.borrow());
  let Some(axis) = axis else {
    return false;
  };
  let area = Rect::new(0, 0, app.size.width, app.size.height);
  if area.width == 0 || area.height == 0 {
    return true;
  }
  let rects = crate::tui::music_view::music_view_rects(app, area);
  match axis {
    MusicResizeAxis::Columns => {
      let pct = ((x as u32 * 100) / area.width as u32).clamp(30, 85) as u16;
      app.music_left_pct = Some(pct);
    }
    MusicResizeAxis::Lyrics => {
      let h = rects.left.height.max(1);
      let pct = ((y.saturating_sub(rects.left.y) as u32 * 100) / h as u32).clamp(20, 85) as u16;
      app.music_lyrics_pct = Some(pct);
    }
    MusicResizeAxis::Cover => {
      let max_h = rects.right.height.saturating_sub(6).max(6);
      let h = y.saturating_sub(rects.right.y).clamp(6, max_h);
      app.music_cover_height = Some(h);
    }
  }
  app.ui_dirty = true;
  true
}

fn handle_confirm_remove_dialog_click(x: u16, y: u16, app: &mut App) -> bool {
  if !matches!(
    app.get_current_route().active_block,
    ActiveBlock::Dialog(DialogContext::ConfirmRemoveFromPlaylist)
  ) {
    return false;
  }
  let bounds = Rect::new(0, 0, app.size.width, app.size.height);
  let width = std::cmp::min(bounds.width.saturating_sub(2), 65);
  let height = 8;
  if width == 0 {
    return true;
  }
  let left = bounds.width.saturating_sub(width) / 2;
  let top = bounds.height / 4;
  let rect = Rect::new(left, top, width, height);
  // Click outside dialog swallows but does not dismiss (avoid accidental close)
  if x < rect.x || x >= rect.x + rect.width || y < rect.y || y >= rect.y + rect.height {
    return true;
  }
  let vchunks = Layout::default()
    .direction(Direction::Vertical)
    .margin(2)
    .constraints([Constraint::Min(3), Constraint::Length(3)])
    .split(rect);
  if vchunks.len() < 2 {
    return true;
  }
  let hchunks = Layout::default()
    .direction(Direction::Horizontal)
    .horizontal_margin(3)
    .constraints([Constraint::Ratio(1, 2), Constraint::Ratio(1, 2)])
    .split(vchunks[1]);
  if hchunks.len() < 2 {
    return true;
  }
  let no_rect = hchunks[0];
  let yes_rect = hchunks[1];
  if x >= no_rect.x
    && x < no_rect.x + no_rect.width
    && y >= no_rect.y
    && y < no_rect.y + no_rect.height
  {
    app.pending_remove_track_uri = None;
    app.pending_remove_playlist_id = None;
    app.pending_remove_track_name = None;
    app.pending_remove_playlist_name = None;
    app.pop_navigation_stack();
    return true;
  }
  if x >= yes_rect.x
    && x < yes_rect.x + yes_rect.width
    && y >= yes_rect.y
    && y < yes_rect.y + yes_rect.height
  {
    app.pop_navigation_stack();
    app.confirm_pending_remove();
    return true;
  }
  true
}

fn handle_confirm_remove_hover(x: u16, y: u16, app: &mut App) -> bool {
  if !matches!(
    app.get_current_route().active_block,
    ActiveBlock::Dialog(DialogContext::ConfirmRemoveFromPlaylist)
  ) {
    return false;
  }
  let bounds = Rect::new(0, 0, app.size.width, app.size.height);
  let width = std::cmp::min(bounds.width.saturating_sub(2), 65);
  let height = 8;
  if width == 0 {
    return true;
  }
  let left = bounds.width.saturating_sub(width) / 2;
  let top = bounds.height / 4;
  let rect = Rect::new(left, top, width, height);
  let vchunks = Layout::default()
    .direction(Direction::Vertical)
    .margin(2)
    .constraints([Constraint::Min(3), Constraint::Length(3)])
    .split(rect);
  if vchunks.len() < 2 {
    return true;
  }
  let hchunks = Layout::default()
    .direction(Direction::Horizontal)
    .horizontal_margin(3)
    .constraints([Constraint::Ratio(1, 2), Constraint::Ratio(1, 2)])
    .split(vchunks[1]);
  if hchunks.len() < 2 {
    return true;
  }
  let no_rect = hchunks[0];
  let yes_rect = hchunks[1];
  if x >= no_rect.x
    && x < no_rect.x + no_rect.width
    && y >= no_rect.y
    && y < no_rect.y + no_rect.height
  {
    app.confirm = false;
  } else if x >= yes_rect.x
    && x < yes_rect.x + yes_rect.width
    && y >= yes_rect.y
    && y < yes_rect.y + yes_rect.height
  {
    app.confirm = true;
  }
  true
}

fn handle_add_to_playlist_dialog_click(x: u16, y: u16, app: &mut App) -> bool {
  if !matches!(
    app.get_current_route().active_block,
    ActiveBlock::Dialog(DialogContext::AddToPlaylist)
  ) {
    return false;
  }
  let bounds = Rect::new(0, 0, app.size.width, app.size.height);
  let width = std::cmp::min(bounds.width.saturating_sub(2), 45);
  let count = app.playlists.as_ref().map_or(0, |p| p.items.len()) as u16;
  let height = std::cmp::min(count as usize + 6, bounds.height as usize - 2) as u16;
  if width == 0 || height == 0 {
    return true;
  }
  let left = bounds.width.saturating_sub(width) / 2;
  let top = bounds.height / 4;
  let rect = Rect::new(left, top, width, height);
  if x < rect.x || x >= rect.x + rect.width || y < rect.y || y >= rect.y + rect.height {
    return true;
  }
  // Inner list rect matches tui.rs draw_add_to_playlist_dialog inner Margin 2,2
  let inner = Rect::new(
    rect.x + 2,
    rect.y + 2,
    rect.width.saturating_sub(4),
    rect.height.saturating_sub(4),
  );
  let viewport = height.saturating_sub(4) as usize;
  let offset = app.playlist_picker_index.saturating_sub(viewport / 2);
  if y < inner.y || y >= inner.y + inner.height {
    return true;
  }
  if x < inner.x || x >= inner.x + inner.width {
    return true;
  }
  let row = (y - inner.y) as usize;
  let idx = offset + row;
  let items = app.playlists.as_ref().map_or(0, |p| p.items.len());
  if idx > items {
    return true;
  }
  if app.naming_playlist {
    // Name entry is keyboard-only; clicks are swallowed so the dialog stays.
    return true;
  }
  if idx == items {
    // "+ New playlist" row: stay open and flip into name-entry mode.
    app.playlist_picker_index = idx;
    app.naming_playlist = true;
    app.new_playlist_name.clear();
    return true;
  }
  // Select the hovered playlist and confirm (same as keyboard Enter)
  app.playlist_picker_index = idx;
  let Some(uri) = app.pending_track_uri.take() else {
    app.pop_navigation_stack();
    return true;
  };
  let playlist_id = app
    .playlists
    .as_ref()
    .and_then(|p| p.items.get(idx))
    .map(|pl| pl.id.to_string());
  app.pop_navigation_stack();
  if let Some(playlist_id) = playlist_id {
    app.dispatch(IoEvent::AddTrackToPlaylist(uri, playlist_id));
  }
  true
}

/// Consumes mouse moves over the add-to-playlist dialog so the background
/// doesn't react. The picker highlight stays static on purpose: selection is
/// click/keyboard-only, never hover.
fn handle_add_to_playlist_hover(_x: u16, _y: u16, app: &mut App) -> bool {
  matches!(
    app.get_current_route().active_block,
    ActiveBlock::Dialog(DialogContext::AddToPlaylist)
  )
}

fn handle_add_to_playlist_scroll(up: bool, app: &mut App) -> bool {
  if !matches!(
    app.get_current_route().active_block,
    ActiveBlock::Dialog(DialogContext::AddToPlaylist)
  ) {
    return false;
  }
  let items = app.playlists.as_ref().map_or(0, |p| p.items.len());
  let count = items + 1; // trailing "+ New playlist" row
  if app.naming_playlist {
    return true;
  }
  if up {
    app.playlist_picker_index = app.playlist_picker_index.saturating_sub(1);
    if app.playlist_picker_index == usize::MAX {
      app.playlist_picker_index = count - 1;
    }
    if app.playlist_picker_index >= count {
      app.playlist_picker_index = count - 1;
    }
  } else {
    app.playlist_picker_index = (app.playlist_picker_index + 1) % count;
  }
  true
}

// Device screen rows (mirrors draw_device_list geometry: full area,
// margin 5, instructions on top 20%, bordered list on bottom 80%).
// Returns true when a device row was hit, so the caller fires Enter.
fn handle_device_list_click(x: u16, y: u16, app: &mut App) -> bool {
  let count = app.devices.as_ref().map(|d| d.len()).unwrap_or(0);
  if count == 0 {
    return false;
  }
  let area = Rect::new(0, 0, app.size.width, app.size.height);
  let chunks = Layout::default()
    .direction(Direction::Vertical)
    .constraints([Constraint::Percentage(20), Constraint::Percentage(80)])
    .margin(5)
    .split(area);
  let list = chunks[1];
  if y < list.y + 1 {
    return false;
  }
  if x < list.x + 1 || x >= list.x + list.width.saturating_sub(1) {
    return false;
  }
  let row = (y - (list.y + 1)) as usize;
  if row < count {
    app.selected_device_index = Some(row);
    return true;
  }
  false
}

// Returns true when the click landed on a row of a list (so a double-click
// can fire Enter on it). Never true for the playbar, header or empty space.
fn handle_left_click(x: u16, y: u16, app: &mut App) -> bool {
  if app.dialog.is_some() {
    return false;
  }

  match app.get_current_route().active_block {
    ActiveBlock::HelpMenu => {
      handle_settings_click(x, y, app);
      return false;
    }
    ActiveBlock::Error => return false,
    // Device screen: one click selects the row and activates it (Enter),
    // so a mouse user can switch devices — or dismiss the screen by
    // clicking the device they are already on.
    ActiveBlock::SelectDevice => return handle_device_list_click(x, y, app),
    _ => {}
  }

  let Some((_, playbar, _)) = main_layout(app) else {
    return false;
  };
  if y >= playbar.y && y < playbar.y + playbar.height {
    handle_playbar_click(x, y, playbar, app);
    return false;
  }

  if app.get_current_route().active_block == ActiveBlock::MusicView {
    let rects = crate::tui::music_view::music_view_rects(
      app,
      Rect::new(0, 0, app.size.width, app.size.height),
    );
    if x >= rects.details.x
      && x < rects.details.x + rects.details.width
      && y >= rects.details.y
      && y < rects.details.y + rects.details.height
    {
      app.copy_song_url();
      app.music_copied_until =
        Some(std::time::Instant::now() + std::time::Duration::from_secs(2));
      app.mark_dirty();
      return false;
    }
    if x >= rects.cover.x
      && x < rects.cover.x + rects.cover.width
      && y >= rects.cover.y
      && y < rects.cover.y + rects.cover.height
    {
      if let Some(PlayableItem::Track(track)) = app
        .current_playback_context
        .as_ref()
        .map(|c| &c.item)
        .unwrap_or(&None)
      {
        if let Some(artist) = track.artists.first() {
          if let Some(id) = &artist.id {
            app.get_artist(id.id().to_string(), artist.name.clone());
            app.push_navigation_stack(RouteId::Artist, ActiveBlock::ArtistBlock);
          }
        }
      }
    }
    return false;
  }

  let Some((routes, _, input_box)) = main_layout(app) else {
    return false;
  };

  if let Some(input_box) = input_box {
    if y >= input_box.y && y < input_box.y + input_box.height {
      // Leaving the sidebar for the search box or settings clears the
      // sidebar highlight latch.
      app.sidebar_latched_block = None;
      let search_box = search_box_rect(app, input_box);
      if x >= search_box.x && x < search_box.x + search_box.width {
        // Clicking the clear button wipes the search input.
        if x >= search_box.x + search_box.width.saturating_sub(4) && !app.input.is_empty() {
          app.input = vec![];
          app.input_idx = 0;
          app.input_cursor_position = 0;
        }
        app.set_current_route_state(Some(ActiveBlock::Input), Some(ActiveBlock::Input));
        return false;
      }
      let min_box = minimize_click_rect(app, input_box);
      if x >= min_box.x && x < min_box.x + min_box.width && y == min_box.y {
        if !crate::platform::window::minimize_to_tray() {
          app.handle_error(anyhow::anyhow!(
            "Run `sptune --window` so minimize-to-tray only hides sptune instead of your whole terminal"
          ));
        }
        return false;
      }
      let gear_box = gear_click_rect(app, input_box);
      if x >= gear_box.x && x < gear_box.x + gear_box.width && y == gear_box.y {
        app.set_current_route_state(Some(ActiveBlock::HelpMenu), None);
        return false;
      }
      app.set_current_route_state(Some(ActiveBlock::Input), Some(ActiveBlock::Input));
      return false;
    }
  }

  // The sidebar is auto-sized to its content by the drawer; clicks must be
  // routed with that same geometry, or a strip of the song table (between
  // the drawn sidebar and the old fixed 20% mark) selects library/playlists
  // instead of the row under the cursor.
  let (left, right) = layout::sidebar_content_split(app, routes);

  if x < left.x + left.width {
    handle_user_block_click(x, y, left, app)
  } else if app.dev_view && x >= dev_panel_rect(right).x {
    // The dev request-log panel overlays the table; only the title row is
    // clickable and it clears the log.
    let panel = dev_panel_rect(right);
    // The title row is below the 4-row throttle info header inside draw_request_log.
    let title_y = panel.y.saturating_add(4);
    if y == title_y {
      app.request_log.clear();
      app.request_log_gen = app.request_log_gen.wrapping_add(1);
      app.request_log_index = None;
    }
    false
  } else {
    handle_content_click(x, y, right, app)
  }
}

// Maps a click in the '?' menu's settings section to its toggle row.
fn handle_settings_click(x: u16, y: u16, app: &mut App) {
  let area = Rect::new(0, 0, app.size.width, app.size.height);
  if app.help_show_shortcuts {
    // Shortcuts page: click does not toggle settings
    return;
  }
  let settings = crate::tui::layout::help_full_rect(area);
  if x < settings.x
    || x >= settings.x + settings.width
    || y <= settings.y
    || y > settings.y + settings.height.saturating_sub(2)
  {
    return;
  }
  let viewport = settings.height.saturating_sub(2) as usize;
  let total = crate::tui::layout::SETTINGS_ROW_COUNT as usize;
  let offset = (app.help_scroll_offset as usize).min(total.saturating_sub(viewport.min(total)));
  let vis_row = (y - settings.y - 1) as usize;
  let row = vis_row + offset;

  // Row -> toggle_setting index map for the categorized layout (44 rows):
  // headers and the Shortcuts link are None.
  const SHORTCUTS_ROW: usize = 40;
  if row == SHORTCUTS_ROW {
    app.help_show_shortcuts = true;
    app.help_scroll_offset = 0;
    app.help_menu_page = 0;
    let vh = app.size.height.saturating_sub(4).saturating_sub(3) as u32;
    app.help_menu_max_lines = vh.max(1);
    app.calculate_help_menu_offset();
    return;
  }
  const ROW_TO_TOGGLE: [Option<usize>; 44] = [
    None,     // 0  ─ Appearance ─
    Some(0),  // 1  Black theme
    Some(5),  // 2  Theme
    Some(16), // 3  Animations
    Some(29), // 4  Experimental: Song covers
    None,     // 5  blank
    None,     // 6  ─ Layout & Columns ─
    Some(1),  // 7  Library block
    Some(2),  // 8  Playlists block
    Some(9),  // 9  Column Album
    Some(10), // 10 Column Artist
    Some(11), // 11 Column Length
    Some(12), // 12 Column Date Added
    Some(15), // 13 Max name length
    None,     // 14 blank
    None,     // 15 ─ Playback & Audio ─
    Some(27), // 16 Volume step
    Some(6),  // 17 Timestamp by typing
    Some(24), // 18 Playback poll
    Some(25), // 19 Desktop notifications
    None,     // 20 blank
    None,     // 21 ─ Soloist ─
    Some(28), // 22 Soloist headless audio
    Some(26), // 23 Keep Soloist running on exit
    None,     // 24 blank
    None,     // 25 ─ Controls & Tools ─
    Some(4),  // 26 Mouse interactions
    Some(13), // 27 Add to playlist
    Some(14), // 28 Remove from playlist
    Some(23), // 29 Suspend/Resume Process
    Some(8),  // 30 Requests View
    None,     // 31 blank
    None,     // 32 ─ Spotify Desktop ─
    Some(18), // 33 Auto launch with sptune
    Some(19), // 34 Enable Chromium flags
    Some(20), // 35 Auto suspend child processes
    Some(21), // 36 Auto trim WorkingSet
    Some(22), // 37 Memory limit per child process
    None,     // 38 blank
    None,     // 39 ─ Navigation ─
    None,     // 40 Shortcuts →
    None,     // 41 blank
    None,     // 42 ─ Danger Zone ─
    Some(17), // 43 Clear cache
  ];
  if let Some(Some(toggle)) = ROW_TO_TOGGLE.get(row).copied() {
    app.toggle_setting(toggle);
  }
}

// View-scroll one row per notch, clamped at the ends; the selection stays
// put, only the visible rows and the scrollbar thumb move. Used by the wheel
// over track lists and the gear menu.
fn scroll_view(up: bool, offset: &mut usize, count: usize, viewport: usize) {
  let max_offset = count.saturating_sub(viewport);
  if up {
    *offset = offset.saturating_sub(1);
  } else if *offset < max_offset {
    *offset += 1;
  }
}

fn handle_wheel(up: bool, mouse: MouseEvent, app: &mut App) {
  let (x, y) = (mouse.column, mouse.row);
  if x >= app.size.width || y >= app.size.height || app.dialog.is_some() {
    return;
  }
  match app.get_current_route().active_block {
    ActiveBlock::HelpMenu => {
      let rect =
        crate::tui::layout::help_full_rect(Rect::new(0, 0, app.size.width, app.size.height));
      if y < rect.y || y >= rect.y + rect.height {
        return;
      }
      if app.help_show_shortcuts {
        let viewport = rect.height.saturating_sub(3) as usize;
        let mut offset = app.help_scroll_offset as usize;
        scroll_view(up, &mut offset, app.help_docs_size as usize, viewport);
        app.help_scroll_offset = offset as u32;
      } else {
        let viewport = rect.height.saturating_sub(2) as usize;
        let mut offset = app.help_scroll_offset as usize;
        scroll_view(
          up,
          &mut offset,
          crate::tui::layout::SETTINGS_ROW_COUNT as usize,
          viewport,
        );
        app.help_scroll_offset = offset as u32;
      }
      return;
    }
    ActiveBlock::MusicView => {
      let delta = if up { -2 } else { 2 };
      app.lyrics_scroll_offset = app.lyrics_scroll_offset.saturating_add(delta);
      return;
    }
    ActiveBlock::Error | ActiveBlock::SelectDevice => return,
    _ => {}
  }

  let Some((routes, playbar, input_box)) = main_layout(app) else {
    return;
  };
  if let Some(input_box) = input_box {
    if y >= input_box.y && y < input_box.y + input_box.height {
      return;
    }
  }
  if y >= playbar.y && y < playbar.y + playbar.height {
    return;
  }

  let (left, right) = layout::sidebar_content_split(app, routes);
  // The expanded search block scrolls as a whole; the library sidebar is left
  // to the generic path below.
  if app.get_current_route().id == RouteId::Search && x >= left.x + left.width {
    handle_search_wheel(up, app);
    return;
  }
  let block = if x < left.x + left.width {
    user_block_at(y, left, app)
  } else if app.dev_view && x >= dev_panel_rect(right).x {
    Some(ActiveBlock::RequestLog)
  } else {
    content_block_at(app)
  };

  if block == Some(ActiveBlock::Input) {
    return;
  }

  if let Some(block) = block {
    app.set_current_route_state(Some(block), None);
  }

  // In the track list the wheel scrolls the VIEW (like a website): the
  // highlighted song stays put, only the visible rows and the scrollbar thumb
  // move. Keyboard/click still move the selection.
  if block == Some(ActiveBlock::TrackTable) {
    let viewport = song_table_viewport(app);
    let has_more = app.track_table_has_more() || app.date_added_pending;
    let count = if app.playlist_search_active() {
      app
        .track_table
        .tracks
        .iter()
        .filter(|t| app.playlist_filter_matches(t))
        .count()
        + usize::from(has_more)
    } else {
      app.track_table.tracks.len() + usize::from(has_more)
    };
    scroll_view(up, &mut app.track_table.scroll_offset, count, viewport);
    return;
  }

  if block == Some(ActiveBlock::MyPlaylists) {
    let pl_rect = if app.show_library && app.show_playlists {
      layout::sidebar_combined_split(app, left).2
    } else {
      layout::library_playlists_split(app, left).1
    };
    if let Some(scroll) = layout::list_scroll(app, ActiveBlock::MyPlaylists, pl_rect) {
      scroll_view(up, &mut app.playlist_scroll_offset, scroll.count, scroll.viewport);
    }
    return;
  }

  // simple scroll: one row per notch, clamped at the list ends (no wrap-around loop)
  if let Some((index, count)) = scroll_bounds(app) {
    let at_top = index == 0;
    let at_bottom = count == 0 || index + 1 >= count;
    if (up && at_top) || (!up && at_bottom) {
      return;
    }
  }
  handle_app(if up { Key::Up } else { Key::Down }, app);
}

fn user_block_at(y: u16, chunk: Rect, app: &App) -> Option<ActiveBlock> {
  match (app.show_library, app.show_playlists) {
    (true, true) => {
      let (library, _sep, playlists) = crate::tui::layout::sidebar_combined_split(app, chunk);
      if y >= library.y && y < library.y + library.height {
        Some(ActiveBlock::Library)
      } else if y >= playlists.y && y < playlists.y + playlists.height {
        Some(ActiveBlock::MyPlaylists)
      } else {
        None
      }
    }
    (true, false) => Some(ActiveBlock::Library),
    (false, true) => Some(ActiveBlock::MyPlaylists),
    (false, false) => None,
  }
}

fn combined_sidebar_row_index_offset(
  y: u16,
  chunk: Rect,
  count: usize,
  view_offset: usize,
  row_step: usize,
) -> Option<usize> {
  if count == 0 || y < chunk.y + 1 || y >= chunk.y + chunk.height {
    return None;
  }
  let list_h = chunk.height.saturating_sub(1) as usize;
  let viewport = if row_step > 1 {
    ((list_h + 1) / row_step).max(1)
  } else {
    list_h
  };
  let offset = view_offset.min(count.saturating_sub(viewport));
  let index = offset + ((y - (chunk.y + 1)) as usize) / row_step.max(1);
  if index < count {
    Some(index)
  } else {
    None
  }
}

fn combined_sidebar_row_index(y: u16, chunk: Rect, count: usize, selected: usize) -> Option<usize> {
  let viewport = chunk.height.saturating_sub(1) as usize;
  let offset = if selected >= viewport {
    selected - viewport + 1
  } else {
    0
  };
  combined_sidebar_row_index_offset(y, chunk, count, offset, 1)
}

fn content_block_at(app: &App) -> Option<ActiveBlock> {
  match app.get_current_route().id {
    RouteId::TrackTable => Some(ActiveBlock::TrackTable),
    RouteId::AlbumTracks => Some(ActiveBlock::AlbumTracks),
    RouteId::RecentlyPlayed => Some(ActiveBlock::RecentlyPlayed),
    RouteId::Queue => Some(ActiveBlock::Queue),
    RouteId::AlbumList => Some(ActiveBlock::AlbumList),
    RouteId::Artists => Some(ActiveBlock::Artists),
    RouteId::Podcasts => Some(ActiveBlock::Podcasts),
    RouteId::PodcastEpisodes => Some(ActiveBlock::EpisodeTable),
    RouteId::MadeForYou => Some(ActiveBlock::MadeForYou),
    RouteId::Search => Some(ActiveBlock::SearchResultBlock),
    RouteId::Artist => Some(ActiveBlock::ArtistBlock),
    _ => None,
  }
}

fn scroll_bounds(app: &App) -> Option<(usize, usize)> {
  let block = app.get_current_route().active_block;
  crate::tui::layout::list_scroll(app, block, Rect::default()).map(|s| (s.index, s.count))
}

fn main_layout(app: &App) -> Option<(Rect, Rect, Option<Rect>)> {
  let margin = get_main_layout_margin(app);
  // Header row is global now: [Search | title | Settings] on top
  let parent = Layout::default()
    .direction(Direction::Vertical)
    .constraints([
      Constraint::Length(HEADER_HEIGHT),
      Constraint::Min(1),
      Constraint::Length(PLAYBAR_HEIGHT),
    ])
    .margin(margin)
    .split(app.size);
  Some((parent[1], parent[2], Some(parent[0])))
}

// Pressing on the scrollbar thumb starts a drag; the thumb then follows the
// cursor until the button is released, like a normal website scrollbar.
// One arm for every scrollable list: gear menu, sidebar (library/playlists),
// the dev request-log panel and the right-hand lists. All geometry comes
// from `layout::list_scroll`, the same source the drawer uses.
fn handle_scrollbar_down(x: u16, y: u16, app: &mut App) -> bool {
  if app.dialog.is_some() {
    return false;
  }
  if app.get_current_route().active_block == ActiveBlock::HelpMenu {
    let rect = crate::tui::layout::help_full_rect(Rect::new(0, 0, app.size.width, app.size.height));
    return arm_scrollbar(x, y, app, ActiveBlock::HelpMenu, rect);
  }
  let Some((routes, playbar, input_box)) = main_layout(app) else {
    return false;
  };
  if let Some(input_box) = input_box {
    if y >= input_box.y && y < input_box.y + input_box.height {
      return false;
    }
  }
  if y >= playbar.y && y < playbar.y + playbar.height {
    return false;
  }
  let (left, right) = layout::sidebar_content_split(app, routes);
  if x < left.x + left.width {
    if app.sidebar_minimized {
      return false;
    }
    if let Some(block) = user_block_at(y, left, app) {
      let rect = if app.show_library && app.show_playlists {
        let (lib, _, pl) = crate::tui::layout::sidebar_combined_split(app, left);
        if block == ActiveBlock::Library {
          lib
        } else {
          pl
        }
      } else {
        let (library, playlists) = crate::tui::layout::library_playlists_split(app, left);
        if block == ActiveBlock::Library {
          library
        } else {
          playlists
        }
      };
      return arm_scrollbar(x, y, app, block, rect);
    }
    return false;
  }
  // The dev request-log panel overlays the right column's right quarter.
  if app.dev_view {
    let dev = dev_panel_rect(right);
    if x >= dev.x && x < dev.x + dev.width {
      return arm_scrollbar(x, y, app, ActiveBlock::RequestLog, dev);
    }
  }
  if x != right.x + right.width - 2 {
    return false;
  }
  let Some(block) = content_block_at(app) else {
    return false;
  };
  // The search songs table sits one row below `right` (the tab bar row), so
  // its scrollbar drag needs the list rect, not the content rect.
  if app.get_current_route().id == RouteId::Search {
    let (_, list_rect) = search_layout_parts(app, right);
    return arm_scrollbar(x, y, app, block, list_rect);
  }
  arm_scrollbar(x, y, app, block, right)
}

// Same 75/25 split draw_routes uses for the dev panel overlay.
fn dev_panel_rect(right: Rect) -> Rect {
  Layout::default()
    .direction(Direction::Horizontal)
    .constraints([Constraint::Percentage(75), Constraint::Percentage(25)])
    .split(right)[1]
}

fn arm_scrollbar(x: u16, y: u16, app: &mut App, block: ActiveBlock, rect: Rect) -> bool {
  let Some(scroll) = crate::tui::layout::list_scroll(app, block, rect) else {
    return false;
  };
  if x != rect.x + rect.width - 2 || scroll.count <= scroll.viewport || rect.height <= 2 {
    return false;
  }
  app.set_current_route_state(Some(block), None);
  // The thumb position the drawer renders, so the grabbable thumb is the
  // drawn thumb.
  let thumb_offset = scroll.thumb_offset();
  let (top, thumb_top, thumb_len) =
    thumb_geometry(rect, scroll.count, scroll.viewport, thumb_offset);
  let thumb_top = top + thumb_top;
  // Pressing anywhere on the scrollbar column starts a drag; the thumb jumps
  // to the cursor. Big lists draw a thumb only a couple of rows tall, so a
  // strict thumb-only hit test would make the scrollbar practically grabbable.
  let grab_offset = if y >= thumb_top && y < thumb_top + thumb_len {
    (y - thumb_top) as usize
  } else {
    (y as i32 - thumb_top as i32).clamp(0, thumb_len as i32 - 1) as usize
  };
  SCROLLBAR_DRAG.with(|d| {
    *d.borrow_mut() = Some(ScrollbarDrag {
      right: rect,
      block,
      count: scroll.count,
      viewport: scroll.viewport,
      grab_offset,
    })
  });
  true
}

fn handle_scrollbar_drag(y: u16, app: &mut App) {
  let drag = SCROLLBAR_DRAG.with(|d| d.borrow().clone());
  let Some(drag) = drag else {
    return;
  };
  let track_h = drag.right.height.saturating_sub(2) as usize;
  let max_offset = drag.count - drag.viewport;
  let (_, thumb_len) =
    crate::tui::layout::scrollbar_geometry(track_h, drag.count, drag.viewport, 0);
  let travel = track_h - thumb_len;
  // Where the thumb's top edge should sit, keeping the grab offset
  let y_thumb_top = y as i32 - drag.grab_offset as i32 - drag.right.y as i32 - 1;
  let y_thumb_top = y_thumb_top.clamp(0, (track_h as i32) - 1) as usize;
  let offset = (y_thumb_top * max_offset / travel.max(1)).min(max_offset);
  if drag.block == ActiveBlock::TrackTable {
    app.track_table.scroll_offset = offset;
  } else if drag.block == ActiveBlock::MyPlaylists {
    app.playlist_scroll_offset = offset;
  } else if drag.block == ActiveBlock::HelpMenu {
    app.help_scroll_offset = offset as u32;
  } else {
    set_selected(
      app,
      drag.block,
      (offset + drag.viewport).min(drag.count - 1),
    );
  }
}

fn handle_sidebar_drag_down(x: u16, y: u16, app: &mut App) -> bool {
  if !app.user_config.behavior.enable_animations {
    return false;
  }
  let Some((routes, _, _)) = main_layout(app) else {
    return false;
  };
  let handle = layout::sidebar_handle_rect(app, routes);
  let (left, _) = layout::sidebar_content_split(app, routes);
  // Don't steal clicks on the minimized sidebar (playlist numbers / ≡ button)
  // or on the expanded Library title row's ≡ collapse glyph.
  if app.sidebar_minimized {
    if x <= handle.x {
      return false;
    }
  } else if app.show_library && (y == left.y || y == left.y + 1) {
    return false;
  }
  // 2-col grab zone (handle + first content col) so the 1-col border is not a pixel hunt;
  // we avoid handle-1 which is the scrollbar column (width-2)
  if (x == handle.x || x == handle.x + 1) && y >= handle.y && y < handle.y + handle.height {
    let w = layout::sidebar_width(app, routes);
    SIDEBAR_DRAG.with(|d| {
      *d.borrow_mut() = Some(SidebarDrag {
        start_x: handle.x,
        start_width: w,
      })
    });
    if app.sidebar_minimized {
      app.sidebar_minimized = false;
    }
    return true;
  }
  false
}

fn handle_sidebar_drag(x: u16, app: &mut App) -> bool {
  if !app.user_config.behavior.enable_animations {
    return false;
  }
  let drag = SIDEBAR_DRAG.with(|d| d.borrow().clone());
  let Some(drag) = drag else {
    return false;
  };
  let Some((routes, _, _)) = main_layout(app) else {
    return false;
  };
  let delta = x as i16 - drag.start_x as i16;
  let mut new_w = (drag.start_width as i16 + delta).clamp(6, (routes.width / 2) as i16) as u16;
  // Snap to minimized when dragged past the minimum interactive width
  if new_w <= 10 {
    if !app.sidebar_minimized {
      app.sidebar_minimized = true;
      // keep the last expanded width for restore on next expand
    }
    return true;
  }
  if app.sidebar_minimized && new_w > 10 {
    app.sidebar_minimized = false;
  }
  new_w = new_w.clamp(layout::SIDEBAR_MIN_WIDTH, routes.width / 2);
  app.sidebar_width_override = Some(new_w);
  true
}

fn handle_library_drag_down(x: u16, y: u16, app: &mut App) -> bool {
  if !app.user_config.behavior.enable_animations {
    return false;
  }
  let Some((routes, _, _)) = main_layout(app) else {
    return false;
  };
  let (left, _) = layout::sidebar_content_split(app, routes);
  if x < left.x || x >= left.x + left.width {
    return false;
  }
  let handle = if app.show_library && app.show_playlists {
    layout::sidebar_combined_separator_rect(app, left)
  } else {
    layout::library_handle_rect(app, left)
  };
  if y == handle.y && x >= handle.x && x < handle.x + handle.width {
    LIBRARY_DRAG.with(|d| {
      *d.borrow_mut() = Some(SidebarDrag {
        start_x: y,
        start_width: handle.y,
      })
    });
    return true;
  }
  false
}

fn handle_library_drag(y: u16, app: &mut App) -> bool {
  if !app.user_config.behavior.enable_animations {
    return false;
  }
  let drag = LIBRARY_DRAG.with(|d| d.borrow().clone());
  let Some(drag) = drag else {
    return false;
  };
  let Some((routes, _, _)) = main_layout(app) else {
    return false;
  };
  let (left, _) = layout::sidebar_content_split(app, routes);
  let delta = y as i16 - drag.start_x as i16;
  let new_h =
    (drag.start_width as i16 + delta).clamp(4, left.height.saturating_sub(4) as i16) as u16;
  app.library_height_override = Some(new_h);
  true
}

fn handle_hover(x: u16, y: u16, app: &mut App) {
  if !app.user_config.behavior.enable_animations {
    app.hovered_library_index = None;
    app.hovered_playlist_index = None;
    app.hovered_list_index = None;
    return;
  }
  let Some((routes, _, _)) = main_layout(app) else {
    app.hovered_library_index = None;
    app.hovered_playlist_index = None;
    app.hovered_list_index = None;
    return;
  };
  let (left, right) = layout::sidebar_content_split(app, routes);
  // Left sidebar: Library / Playlists per-row hover
  if x >= left.x && x < left.x + left.width {
    app.hovered_list_index = None;
    if app.show_library && app.show_playlists {
      let (lib_sec, _sep, pl_sec) = layout::sidebar_combined_split(app, left);
      if y == lib_sec.y || y == pl_sec.y {
        app.hovered_library_index = None;
        app.hovered_playlist_index = None;
        // title row hover should not change selected row or latched state
        return;
      }
      if y > lib_sec.y && y < lib_sec.y + lib_sec.height {
        let count = visible_library_options(&app.hidden_library_sections).len();
        if let Some(idx) = combined_sidebar_row_index(y, lib_sec, count, app.library.selected_index)
        {
          app.hovered_library_index = Some(idx);
          app.hovered_playlist_index = None;
          app.set_current_route_state(None, Some(ActiveBlock::Library));
          return;
        }
      }
      if y > pl_sec.y && y < pl_sec.y + pl_sec.height {
        let count = app.playlists.as_ref().map(|p| p.items.len()).unwrap_or(0);
        let step = if app.user_config.behavior.experimental_playlist_covers && !app.sidebar_minimized
        {
          3
        } else {
          1
        };
        if let Some(idx) =
          combined_sidebar_row_index_offset(y, pl_sec, count, app.playlist_scroll_offset, step)
        {
          app.hovered_playlist_index = Some(idx);
          app.hovered_library_index = None;
          app.set_current_route_state(None, Some(ActiveBlock::MyPlaylists));
          return;
        }
      }
      app.hovered_library_index = None;
      app.hovered_playlist_index = None;
      return;
    }
    let (lib_rect, pl_rect) = layout::library_playlists_split(app, left);
    if y == lib_rect.y {
      app.hovered_library_index = None;
      app.hovered_playlist_index = None;
      app.set_current_route_state(None, Some(ActiveBlock::Library));
      return;
    }
    if y == pl_rect.y {
      app.hovered_library_index = None;
      app.hovered_playlist_index = None;
      app.set_current_route_state(None, Some(ActiveBlock::MyPlaylists));
      return;
    }
    if y > lib_rect.y && y < lib_rect.y + lib_rect.height {
      let count = visible_library_options(&app.hidden_library_sections).len();
      if let Some(idx) = list_row_index(y, lib_rect, count, app.library.selected_index) {
        app.hovered_library_index = Some(idx);
        app.hovered_playlist_index = None;
        app.set_current_route_state(None, Some(ActiveBlock::Library));
        return;
      }
    }
    if y > pl_rect.y && y < pl_rect.y + pl_rect.height {
      let count = app.playlists.as_ref().map(|p| p.items.len()).unwrap_or(0);
      let viewport = pl_rect.height.saturating_sub(2) as usize;
      let offset = app.playlist_scroll_offset.min(count.saturating_sub(viewport));
      let row = (y - (pl_rect.y + 1)) as usize;
      let idx = (offset + row < count).then_some(offset + row);
      if let Some(idx) = idx {
        app.hovered_playlist_index = Some(idx);
        app.hovered_library_index = None;
        app.set_current_route_state(None, Some(ActiveBlock::MyPlaylists));
        return;
      }
    }
    app.hovered_library_index = None;
    app.hovered_playlist_index = None;
    return;
  }
  // Content area: all song tables and lists get full-row hover bg
  app.hovered_library_index = None;
  app.hovered_playlist_index = None;
  if x < right.x || x >= right.x + right.width || y < right.y || y >= right.y + right.height {
    app.hovered_list_index = None;
    return;
  }
  // Route-specific hover mapping
  let hover = match app.get_current_route().id {
    RouteId::TrackTable => {
      let covers = app.user_config.behavior.experimental_playlist_covers;
      let has_more = app.track_table_has_more() || app.date_added_pending;
      let count = if app.playlist_search_active() {
        app
          .track_table
          .tracks
          .iter()
          .filter(|t| app.playlist_filter_matches(t))
          .count()
          + usize::from(has_more)
      } else {
        app.track_table.tracks.len() + usize::from(has_more)
      };
      let inner_h = right.height.saturating_sub(2);
      let (header_off, row_step, viewport) =
        sptune_tui::layout::table_row_metrics(inner_h, covers);
      let offset = app
        .track_table
        .scroll_offset
        .min(count.saturating_sub(viewport));
      let row_start = right.y + 1 + header_off + 1;
      if y < row_start {
        None
      } else if covers {
        let body_rows = inner_h.saturating_sub(header_off + 1);
        let vis = viewport.min(count.saturating_sub(offset));
        sptune_tui::layout::cover_row_at_y(row_start, body_rows, viewport, vis, y)
          .map(|row| offset + row)
          .filter(|idx| *idx < count)
      } else {
        let row = ((y - row_start) / row_step) as usize;
        let idx = offset + row;
        (idx < count).then_some(idx)
      }
    }
    RouteId::AlbumTracks => {
      let (count, sel) = match &app.album_table_context {
        AlbumTableContext::Simplified => app
          .selected_album_simplified
          .as_ref()
          .map(|a| {
            (
              a.tracks.items.len() + usize::from(a.tracks.items.len() < a.tracks.total as usize),
              a.selected_index,
            )
          })
          .unwrap_or((0, 0)),
        AlbumTableContext::Full => (
          app
            .selected_album_full
            .as_ref()
            .map(|a| a.album.tracks.items.len())
            .unwrap_or(0),
          app.saved_album_tracks_index,
        ),
      };
      table_row_index_covers(
        y,
        right,
        count,
        sel,
        app.user_config.behavior.experimental_playlist_covers,
      )
    }
    RouteId::Search => {
      let (_tab_cells, list_rect) = search_layout_parts(app, right);
      if y == list_rect.y {
        None
      } else {
        let block = app.search_results.selected_block.clone();
        let (count, sel) = search_block_state(app, block.clone());
        let total = count + usize::from(app.search_block_has_more(&block));
        if block == SearchResultBlock::SongSearch {
          table_row_index_covers(
            y,
            list_rect,
            total,
            sel,
            app.user_config.behavior.experimental_playlist_covers,
          )
        } else {
          list_row_index(y, list_rect, total, sel)
        }
      }
    }
    RouteId::Artist => {
      let Some(artist) = &app.artist else {
        app.hovered_list_index = None;
        return;
      };
      let shown = if artist.artist_selected_block == ArtistBlock::Empty {
        artist.artist_hovered_block
      } else {
        artist.artist_selected_block
      };
      let (count, sel) = match shown {
        ArtistBlock::TopTracks => (
          artist.top_tracks.len() + usize::from(artist.top_tracks_has_more),
          artist.selected_top_track_index,
        ),
        ArtistBlock::Albums => (
          artist.albums.items.len()
            + usize::from((artist.albums.items.len() as u32) < artist.albums.total),
          artist.selected_album_index,
        ),
        ArtistBlock::Singles => (
          artist.singles.items.len()
            + usize::from((artist.singles.items.len() as u32) < artist.singles.total),
          artist.selected_singles_index,
        ),
        ArtistBlock::EPs => (artist.eps.items.len(), artist.selected_eps_index),
        ArtistBlock::AppearsOn => (
          artist.appears_on.items.len()
            + usize::from((artist.appears_on.items.len() as u32) < artist.appears_on.total),
          artist.selected_appears_on_index,
        ),
        _ => (0, 0),
      };
      let (_, _, list_rect) = layout::artist_layout(right, shown);
      if shown == ArtistBlock::TopTracks {
        table_row_index_covers(
          y,
          list_rect,
          count,
          sel,
          app.user_config.behavior.experimental_playlist_covers,
        )
      } else {
        list_row_index(y, list_rect, count, sel)
      }
    }
    RouteId::Queue => {
      let recent_count = app
        .recently_played
        .result
        .as_ref()
        .map(|r| r.items.len().min(5))
        .unwrap_or(0);
      let total = recent_count + app.queue_items.len();
      table_row_index_covers(
        y,
        right,
        total,
        app.queue_selected_index,
        app.user_config.behavior.experimental_playlist_covers,
      )
    }
    RouteId::MadeForYou => {
      let paste_h = if right.height >= 6 { 3 } else { 0 };
      let list_rect = Rect::new(
        right.x,
        right.y + paste_h,
        right.width,
        right.height.saturating_sub(paste_h),
      );
      if app.user_config.behavior.experimental_playlist_covers {
        let count = app.made_for_you_len();
        let inner_h = list_rect.height.saturating_sub(2) as usize;
        let viewport = ((inner_h + 1) / 3).max(1);
        let offset = if app.selection_engaged && app.made_for_you_index >= viewport {
          app.made_for_you_index - viewport + 1
        } else {
          0
        };
        if y > list_rect.y && y + 1 < list_rect.y + list_rect.height {
          let candidate = offset + ((y - (list_rect.y + 1)) as usize) / 3;
          (candidate < count).then_some(candidate)
        } else {
          None
        }
      } else {
        list_row_index(y, list_rect, app.made_for_you_len(), app.made_for_you_index)
      }
    }
    _ => {
      if y < right.y + 2 || y >= right.y + right.height {
        None
      } else if let Some(scroll) = layout::list_scroll(
        app,
        content_block_at(app).unwrap_or(ActiveBlock::TrackTable),
        right,
      ) {
        let y_rel = (y - (right.y + 2)) as usize;
        let idx = scroll.offset + y_rel;
        if idx < scroll.count {
          Some(idx)
        } else {
          None
        }
      } else {
        None
      }
    }
  };
  app.hovered_list_index = hover;
  if hover.is_some() {
    if let Some(block) = content_block_at(app) {
      app.set_current_route_state(None, Some(block));
    }
  }
}

// Thumb geometry matching the render side (draw_table): the scrollbar track
// spans rows y+1..y+height-2 (track_h = height-2 rows) and the thumb is
// positioned proportionally to the scrolled offset, shared with the renderer.
// `offset` is already in view semantics (0 ..= count-viewport).
fn thumb_geometry(right: Rect, count: usize, viewport: usize, offset: usize) -> (u16, u16, u16) {
  let track_h = right.height.saturating_sub(2) as usize;
  let (thumb_top, thumb_len) =
    crate::tui::layout::scrollbar_geometry(track_h, count, viewport, offset);
  (right.y + 1, thumb_top as u16, thumb_len as u16)
}

fn set_selected(app: &mut App, block: ActiveBlock, index: usize) {
  app.selection_engaged = true;
  match block {
    ActiveBlock::TrackTable => app.track_table.selected_index = index,
    ActiveBlock::AlbumTracks => match app.album_table_context {
      AlbumTableContext::Simplified => {
        if let Some(album) = &mut app.selected_album_simplified {
          album.selected_index = index;
        }
      }
      AlbumTableContext::Full => app.saved_album_tracks_index = index,
    },
    ActiveBlock::RecentlyPlayed => app.recently_played.index = index,
    ActiveBlock::AlbumList => app.album_list_index = index,
    ActiveBlock::Artists => app.artists_list_index = index,
    ActiveBlock::Podcasts => app.shows_list_index = index,
    ActiveBlock::EpisodeTable => app.episode_list_index = index,
    ActiveBlock::MadeForYou => app.made_for_you_index = index,
    ActiveBlock::MyPlaylists => app.selected_playlist_index = Some(index),
    ActiveBlock::Library => app.library.selected_index = index,
    ActiveBlock::RequestLog => app.request_log_index = Some(index),
    _ => {}
  }
}

fn toggle_music_view(app: &mut App) {
  if app.get_current_route().id == RouteId::MusicView {
    // Pop restores the previous route and its active block, so the
    // dashboard is exactly as it was before the overlay opened.
    app.pop_navigation_stack();
  } else {
    app.get_panel_data();
    app.push_navigation_stack(RouteId::MusicView, ActiveBlock::MusicView);
  }
}

fn handle_playbar_click(x: u16, y: u16, playbar: Rect, app: &mut App) {
  // Title row: the trailing [ ] window toggles the music view fullscreen, any
  // other cell opens the device selector.
  if y == playbar.y {
    if let Some(ctx) = &app.current_playback_context {
      let max_title_w = if app.show_process_suspend {
        crate::tui::layout::playbar_title_max_width(playbar.width, app.processes_suspended)
      } else {
        playbar.width.saturating_sub(2) as usize
      };
      let title = build_playbar_title("", &ctx.device.name, max_title_w);
      let glyph_x = playbar.x + 1 + title.width() as u16;
      if x >= glyph_x.saturating_sub(3) && x < glyph_x {
        toggle_music_view(app);
        return;
      }
      if app.show_process_suspend {
        let (px0, px1) = crate::tui::layout::playbar_processes_range(
          playbar,
          &ctx.device.name,
          app.processes_suspended,
        );
        if x >= px0 && x < px1 {
          app.toggle_process_suspend();
          return;
        }
      }
    }
    app.dispatch(IoEvent::GetDevices);
    return;
  }
  // Empty playbar: the single centered Resume button is the only target.
  let has_track = app
    .current_playback_context
    .as_ref()
    .and_then(|c| c.item.as_ref())
    .is_some();
  if !has_track {
    // Mirrors draw_playbar: no Resume target until the live state is known.
    if app.playback_known && app.saved_last_track.is_some() {
      let rect = crate::tui::layout::playbar_resume_rect(playbar);
      if y == rect.y && x >= rect.x && x < rect.x + rect.width {
        app.resume_last_listening();
      }
    }
    return;
  }

  // Geometry is shared with `draw_playbar`: volume box at the top-right, the
  // progress bar centered on the song row.
  let Some(current_playback_context) = &app.current_playback_context else {
    return;
  };
  let Some(track_item) = &current_playback_context.item else {
    return;
  };
  let duration_ms = match track_item {
    PlayableItem::Track(track) => track.duration.num_milliseconds() as u32,
    PlayableItem::Episode(episode) => episode.duration.num_milliseconds() as u32,
    _ => 0,
  };

  let album_click = match track_item {
    PlayableItem::Track(track) => Some(track.album.clone()),
    _ => None,
  };

  if playbar.width > 70 {
    let volume_rect = playbar_volume_rect(playbar);
    if y == volume_rect.y && x >= volume_rect.x && x < volume_rect.x + volume_rect.width {
      // Skip the "♪ 100% " label; map only over the filled bar.
      let bar_x = volume_rect.x + VOLUME_LABEL_LEN;
      let percent = if x >= bar_x + VOLUME_BAR_LEN.saturating_sub(1) {
        100
      } else {
        (((x as i32 - bar_x as i32) * 100) / VOLUME_BAR_LEN as i32).clamp(0, 100)
      };
      // Paint immediately via volume_preview; backend clears it when confirmed.
      app.volume_preview = Some(percent as u8);
      app.dispatch(IoEvent::ChangeVolume(percent as u8));
      // Arm a scrub drag over the 17-cell volume bar so subsequent Drag
      // ticks preview locally and Up commits the final value.
      PLAYBAR_DRAG.with(|d| {
        *d.borrow_mut() = Some(PlaybarDrag {
          music: false,
          bar_x,
          bar_w: VOLUME_BAR_LEN,
          duration_ms: 0,
          dragged: false,
          pressed: percent as u32,
        });
      });
      return;
    }
  }

  // Transport buttons (shuffle, prev, play/pause, next, repeat)
  // dead-centered on the first content row, just above the music bar.
  let controls = build_playbar_controls(current_playback_context.is_playing);
  if y == crate::tui::layout::playbar_controls_row(playbar).y {
    let mut btn_x = playbar_controls_x(playbar, &controls);
    for (kind, text) in &controls {
      let w = text.width() as u16;
      if x >= btn_x && x < btn_x + w {
        match kind {
          PlaybarButton::Shuffle => app.shuffle(),
          PlaybarButton::Prev => app.previous_track(),
          PlaybarButton::PlayPause => app.toggle_playback(),
          PlaybarButton::Next => app.dispatch(IoEvent::NextTrack),
          PlaybarButton::Repeat => app.repeat(),
        }
        return;
      }
      btn_x += w + 1;
    }
    // Repeat label "All"/"One" is clickable too
    if let Some(label) = crate::tui::layout::repeat_label(current_playback_context.repeat_state) {
      let group_w: u16 = controls.iter().map(|(_, t)| t.width() as u16 + 1).sum();
      let label_x = playbar_controls_x(playbar, &controls) + group_w + 1;
      if x >= label_x && x < label_x + label.width() as u16 {
        app.repeat();
        return;
      }
    }
  }

  let cover_off = crate::tui::layout::playbar_cover_offset(playbar, app.cover_art.is_some());
  if cover_off > 0
    && playbar.height >= 4
    && y > playbar.y
    && y < playbar.y + playbar.height.saturating_sub(1)
    && x > playbar.x
    && x < playbar.x + 1 + crate::tui::layout::PLAYBAR_COVER_COLS
  {
    toggle_music_view(app);
    return;
  }

  let mut song_row = playbar_song_row(playbar);
  song_row.x = song_row.x.saturating_add(cover_off);
  song_row.width = song_row.width.saturating_sub(cover_off);

  // Prefix [+ / ✓] on the song row: + opens add-to-playlist picker
  if y == song_row.y {
    if let Some(uri) = app.playing_track_uri() {
      if !app.is_in_any_playlist(&uri) && x == song_row.x {
        app.open_add_to_playlist_for_uri(uri);
        return;
      }
    }
  }
  // Liked heart right after the prefix (tracks only): toggles save on the
  // now-playing track. Runs before the name range so it never opens the album.
  if y == song_row.y {
    let heart_x = song_row.x + 2;
    if x >= heart_x && x < heart_x + PLAYBAR_HEART_WIDTH {
      if let Some(id) = app.now_playing_track_id() {
        app.dispatch(IoEvent::ToggleSaveTrack(id));
        return;
      }
    }
  }
  // Track name opens the album, artist name opens the artist page. Both
  // zones cover only the text as drawn (shared truncation limits), not the
  // whole row.
  if y == song_row.y {
    let (_item_id, name) = match track_item {
      PlayableItem::Track(track) => (
        track
          .id
          .as_ref()
          .map(|id| id.to_string())
          .unwrap_or_default(),
        track.name.clone(),
      ),
      PlayableItem::Episode(episode) => (episode.id.to_string(), episode.name.clone()),
      _ => (String::new(), String::new()),
    };
    let track_name = name;
    let ctrl_row_y = crate::tui::layout::playbar_controls_row(playbar).y;
    let name_limit_x = if song_row.y == ctrl_row_y {
      playbar_controls_x(playbar, &controls)
    } else {
      song_row.x + song_row.width
    };
    let (start, end) = playbar_text_click_range(song_row, name_limit_x, &track_name);
    if x >= start && x < end {
      if let Some(album) = &album_click {
        app.track_table.context = Some(TrackTableContext::AlbumSearch);
        app.dispatch(IoEvent::GetAlbumTracks(Box::new(album.clone())));
        return;
      }
    }
  }
  let mut artist_row = playbar_artist_row(playbar);
  artist_row.x = artist_row.x.saturating_add(cover_off);
  artist_row.width = artist_row.width.saturating_sub(cover_off);
  if y == artist_row.y {
    let ctrl_row_y = crate::tui::layout::playbar_controls_row(playbar).y;
    let artist_right = if artist_row.y == ctrl_row_y {
      Some(playbar_controls_x(playbar, &controls))
    } else {
      playbar_progress_rect(playbar).map(|b| b.x.saturating_sub(PLAYBAR_TIME_LEN))
    };
    if let Some(right_x) = artist_right {
      if let PlayableItem::Track(track) = track_item {
        // Every artist name is its own click zone: a multi-artist track
        // ("Avicii, Nicky Romero") opens whichever name is clicked.
        let row = artist_row;
        let limit = right_x.saturating_sub(row.x + 1) as usize;
        let mut offset = 0usize;
        for artist in &track.artists {
          let seg = artist.name.chars().count();
          if offset < limit {
            let start = row.x + offset as u16;
            if x >= start && x < (start + seg as u16).min(row.x + limit as u16) {
              if let Some(artist_id) = artist.id.as_ref().map(|id| id.id().to_string()) {
                app.get_artist(artist_id, artist.name.clone());
                app.push_navigation_stack(RouteId::Artist, ActiveBlock::ArtistBlock);
              }
              return;
            }
          }
          offset += seg + 2; // ", " separator
        }
      }
    }
  }

  // Click-to-seek on the progress bar (the left time label counts as position 0).
  if app.user_config.terminal.progress_seek {
    if let Some(bar) = playbar_progress_rect(playbar) {
      if y == bar.y && x >= bar.x - PLAYBAR_TIME_LEN && x < bar.x + bar.width && duration_ms > 0 {
        let clamped_x = x.clamp(bar.x, bar.x + bar.width - 1);
        let fraction = (clamped_x - bar.x) as f32 / bar.width as f32;
        // The last cell jumps to the exact end: raw fractions cap out just
        // short of the final second and "0:03 - 0:03.57" style labels confuse.
        // A click anywhere on the final cell lands on the track end.
        let position_ms = if clamped_x == bar.x + bar.width - 1 {
          duration_ms
        } else {
          (duration_ms as f32 * fraction) as u32
        };
        app.scrubbing_playbar = true;
        // Preview immediately on press; commit the single Seek on Up so
        // dragging never triggers a 1ms audio flick at the press point.
        app.preview_seek(position_ms);
        PLAYBAR_DRAG.with(|d| {
          *d.borrow_mut() = Some(PlaybarDrag {
            music: true,
            bar_x: bar.x,
            bar_w: bar.width,
            duration_ms,
            dragged: false,
            pressed: position_ms,
          });
        });
      }
    }
  }
}

fn select_library_index(app: &mut App, index: usize) -> bool {
  app.library.selected_index = index;
  app.sidebar_latched_block = Some(ActiveBlock::Library);
  app.set_current_route_state(Some(ActiveBlock::Library), None);
  true
}

fn handle_user_block_click(x: u16, y: u16, chunk: Rect, app: &mut App) -> bool {
  // The search header is global now, so the sidebar only holds library/playlists
  match (app.show_library, app.show_playlists) {
    (true, true) => {
      let (library, _sep, playlists) = layout::sidebar_combined_split(app, chunk);
      if y == library.y || (app.sidebar_minimized && y == chunk.y) {
        if app.sidebar_minimized {
          app.sidebar_minimized = false;
          return false;
        }
        if x < library.x + 3 {
          // ♻ at left refreshes
          app.dispatch(IoEvent::RefreshUser);
          app.dispatch(IoEvent::RefreshSavedTracks);
          app.dispatch(IoEvent::RefreshSavedAlbums);
          return false;
        }
        // Library text or Library≡ toggles minimize (hitbox = rest of title row)
        app.sidebar_minimized = true;
        return false;
      }
      if y > library.y && y < library.y + library.height {
        if let Some(index) = combined_sidebar_row_index(
          y,
          library,
          visible_library_options(&app.hidden_library_sections).len(),
          app.library.selected_index,
        ) {
          return select_library_index(app, index);
        }
      } else if y == playlists.y {
        if x < playlists.x + 3 {
          app.dispatch(IoEvent::RefreshPlaylists);
          return false;
        }
        return false;
      } else if y >= playlists.y && y < playlists.y + playlists.height {
        let count = app
          .playlists
          .as_ref()
          .map(|playlists| playlists.items.len())
          .unwrap_or(0);
        let step = if app.user_config.behavior.experimental_playlist_covers && !app.sidebar_minimized
        {
          3
        } else {
          1
        };
        if let Some(index) = combined_sidebar_row_index_offset(
          y,
          playlists,
          count,
          app.playlist_scroll_offset,
          step,
        ) {
          app.selected_playlist_index = Some(index);
          app.sidebar_latched_block = Some(ActiveBlock::MyPlaylists);
          app.set_current_route_state(Some(ActiveBlock::MyPlaylists), None);
          return true;
        }
      }
    }
    (true, false) => {
      let count = visible_library_options(&app.hidden_library_sections).len();
      if y == chunk.y || (app.sidebar_minimized && y == chunk.y + 1) {
        if app.sidebar_minimized {
          app.sidebar_minimized = false;
          return false;
        }
        if x < chunk.x + 3 {
          app.dispatch(IoEvent::RefreshUser);
          app.dispatch(IoEvent::RefreshSavedTracks);
          app.dispatch(IoEvent::RefreshSavedAlbums);
          return false;
        }
        app.sidebar_minimized = true;
        return false;
      }
      if y > chunk.y && y < chunk.y + chunk.height {
        if let Some(index) = list_row_index(y, chunk, count, app.library.selected_index) {
          return select_library_index(app, index);
        }
      }
    }
    (false, true) => {
      let count = app
        .playlists
        .as_ref()
        .map(|playlists| playlists.items.len())
        .unwrap_or(0);
      if y == chunk.y {
        if x < chunk.x + 3 {
          app.dispatch(IoEvent::RefreshPlaylists);
          return false;
        }
        return false;
      }
      if y >= chunk.y && y < chunk.y + chunk.height {
        let idx = if app.user_config.behavior.experimental_playlist_covers && !app.sidebar_minimized
        {
          let inner = Rect::new(
            chunk.x,
            chunk.y,
            chunk.width,
            chunk.height.saturating_sub(1),
          );
          combined_sidebar_row_index_offset(y, inner, count, app.playlist_scroll_offset, 3)
        } else if y > chunk.y && y + 1 < chunk.y + chunk.height {
          let viewport = chunk.height.saturating_sub(2) as usize;
          let offset = app.playlist_scroll_offset.min(count.saturating_sub(viewport));
          let candidate = offset + (y - (chunk.y + 1)) as usize;
          (candidate < count).then_some(candidate)
        } else {
          None
        };
        if let Some(index) = idx {
          app.selected_playlist_index = Some(index);
          app.sidebar_latched_block = Some(ActiveBlock::MyPlaylists);
          app.set_current_route_state(Some(ActiveBlock::MyPlaylists), None);
          return true;
        }
      }
    }
    (false, false) => {}
  }
  false
}

fn handle_content_click(x: u16, y: u16, chunk: Rect, app: &mut App) -> bool {
  match app.get_current_route().id {
    RouteId::Search => return handle_search_click(x, y, chunk, app),
    RouteId::Artist => return handle_artist_click(x, y, chunk, app),
    RouteId::TrackTable => {
      let covers = app.user_config.behavior.experimental_playlist_covers;
      let (header_off, row_step, eff_viewport) =
        sptune_tui::layout::table_row_metrics(chunk.height.saturating_sub(2), covers);
      if y == chunk.y + 1 + header_off {
        handle_table_header_click(x, chunk, app);
        return false;
      }
      if y == chunk.y {
        // Title-row click: split into refresh zone (♻ glyph, leftmost) and
        // search zone (rest of the title row). The refresh glyph sits at
        // block position x+1 (2 chars wide), so x < chunk.x+3 = refresh.
        if x < chunk.x + 3 {
          match app.track_table.context {
            Some(TrackTableContext::SavedTracks) => {
              app.dispatch(IoEvent::RefreshSavedTracks);
            }
            Some(TrackTableContext::MyPlaylists) => {
              if let (Some(playlists), Some(index)) = (
                &app.playlists,
                &app.active_playlist_index.or(app.selected_playlist_index),
              ) {
                if let Some(selected_playlist) = playlists.items.get(*index) {
                  app.dispatch(IoEvent::RefreshPlaylistTracks(
                    selected_playlist.id.to_string(),
                  ));
                }
              }
            }
            Some(TrackTableContext::MadeForYou) => {
              if let Some(pid) = app.made_for_you_playlist_id(app.made_for_you_index) {
                app.dispatch(IoEvent::RefreshPlaylistTracks(pid));
              }
            }
            _ => {}
          }
          return false;
        }
        // Search zone: focus the search box on playlist pages.
        if matches!(
          app.track_table.context,
          Some(TrackTableContext::MyPlaylists | TrackTableContext::PlaylistSearch)
        ) {
          app.playlist_filter = Some(String::new());
          app.playlist_filter_idx = 0;
          app.playlist_filter_cursor_position = 0;
          app.track_table.scroll_offset = 0;
          app.set_current_route_state(Some(ActiveBlock::TrackTable), None);
          return false;
        }
        return false;
      }
      let has_more = app.track_table_has_more() || app.date_added_pending;
      let filtered: Option<Vec<usize>> = if app.playlist_search_active() {
        Some(
          app
            .track_table
            .tracks
            .iter()
            .enumerate()
            .filter(|(_, t)| app.playlist_filter_matches(t))
            .map(|(i, _)| i)
            .collect(),
        )
      } else {
        None
      };
      let matched_len = filtered
        .as_ref()
        .map_or(app.track_table.tracks.len(), Vec::len);
      let display_count = matched_len + usize::from(has_more);
      // Clamp scroll_offset against `display_count` (not total `count`), so
      // a 2nd search after scrolling deep into a playlist still maps row 0..
      // to the visible filtered results.
      let offset = app
        .track_table
        .scroll_offset
        .min(display_count.saturating_sub(eff_viewport));
      let row_start = chunk.y + 1 + header_off + 1;
      if y < row_start {
        return false;
      }
      let row = if covers {
        let body_rows = chunk.height.saturating_sub(2).saturating_sub(header_off + 1);
        let vis = eff_viewport.min(display_count.saturating_sub(offset));
        let Some(r) =
          sptune_tui::layout::cover_row_at_y(row_start, body_rows, eff_viewport, vis, y)
        else {
          return false;
        };
        r
      } else {
        ((y - row_start) / row_step) as usize
      };
      let raw_index = offset + row;
      if raw_index >= display_count {
        return false;
      }
      if has_more && raw_index == matched_len {
        app.track_table.selected_index = app.track_table.tracks.len();
        app.playlist_filter = None;
        app.playlist_filter_idx = 0;
        app.playlist_filter_cursor_position = 0;
        app.set_current_route_state(Some(ActiveBlock::TrackTable), None);
        app.load_more_tracks();
        // The load-more click already fetches; swallowing Enter prevents the
        // handler from re-fetching or falling through to playback.
        return false;
      }
      let index = filtered.as_ref().map_or(raw_index, |f| f[raw_index]);

      if raw_index < matched_len {
        // The remove ✕ column (rightmost 2 cells) only exists on playlist
        // pages when the feature flag is on; clicking it removes the track.
        let show_remove = app.user_config.behavior.enable_remove_from_playlist
          && matches!(
            app.track_table.context,
            Some(TrackTableContext::MyPlaylists | TrackTableContext::PlaylistSearch)
          );
        if show_remove
          && index < app.track_table.tracks.len()
          && x >= chunk.x + chunk.width.saturating_sub(6)
        {
          app.track_table.selected_index = index;
          app.set_current_route_state(Some(ActiveBlock::TrackTable), None);
          app.prompt_remove_selected_track_from_playlist();
          return false;
        }
        // The add +/✓ column (same rightmost 6 cells) opens the playlist picker
        // when the track is not already in any playlist.
        let show_add = app.user_config.behavior.enable_add_to_playlist;
        if show_add
          && index < app.track_table.tracks.len()
          && x >= chunk.x + chunk.width.saturating_sub(6)
        {
          if let Some(track) = app.track_table.tracks.get(index) {
            if let Some(id) = track.id.as_ref().map(|id| id.uri()) {
              if !app.is_in_any_playlist(&id) {
                app.track_table.selected_index = index;
                app.set_current_route_state(Some(ActiveBlock::TrackTable), None);
                app.open_add_to_playlist_for_uri(id);
                return false;
              }
            }
          }
        }
        app.track_table.selected_index = index;
        // Clicking a track row while the in-playlist search is active must
        // dismiss the filter so the subsequent Enter can trigger playback.
        // (handle_app captures ALL keys when playlist_search_active.)
        app.playlist_filter = None;
        app.playlist_filter_idx = 0;
        app.playlist_filter_cursor_position = 0;
        app.set_current_route_state(Some(ActiveBlock::TrackTable), None);
        // By default a row click plays the song. Check for Artist/Album
        // columns first: clicking those navigates instead. Everything else
        // (Title, Liked, Length, Date Added, unknown) plays.
        if index < app.track_table.tracks.len() {
          let with_date = track_table_with_date(app.track_table.context.as_ref());
          let b = &app.user_config.behavior;
          let show_remove = b.enable_remove_from_playlist
            && matches!(
              app.track_table.context,
              Some(TrackTableContext::MyPlaylists | TrackTableContext::PlaylistSearch)
            );
          let show_in_playlist = !show_remove && b.enable_add_to_playlist;
          let left_pad: u16 = if covers { 8 } else { 0 };
          let mut col_flags =
            SongColumnFlags::for_view(b, with_date, show_remove, show_in_playlist);
          if covers {
            col_flags.show_artist = false;
          }
          let columns = song_table_columns(chunk.width.saturating_sub(2 + left_pad), col_flags);
          if let Some(x_in) = x.checked_sub(chunk.x + 1 + left_pad) {
            if let Some((column, _, _)) = columns
              .iter()
              .find(|(_, col_x, col_width)| *col_x <= x_in && x_in < col_x + col_width)
            {
              let track = &app.track_table.tracks[index];
              match column {
                ColumnId::Artist => {
                  if let Some(artist) = track.artists.first() {
                    if let Some(artist_id) = artist.id.as_ref() {
                      app.get_artist(artist_id.to_string(), artist.name.clone());
                      app.push_navigation_stack(RouteId::Artist, ActiveBlock::ArtistBlock);
                    }
                  }
                  return false;
                }
                ColumnId::Album => {
                  app.dispatch(IoEvent::GetAlbumTracks(Box::new(track.album.clone())));
                  return false;
                }
                _ => {} // Title, Liked, Length, DateAdded, None → play
              }
            }
          }
        }
        return true;
      }
    }
    RouteId::AlbumTracks => {
      let (count, selected) = match &app.album_table_context {
        AlbumTableContext::Simplified => app
          .selected_album_simplified
          .as_ref()
          .map(|album| {
            let has_more = album.tracks.items.len() < album.tracks.total as usize;
            (
              album.tracks.items.len() + usize::from(has_more),
              album.selected_index,
            )
          })
          .unwrap_or((0, 0)),
        AlbumTableContext::Full => app
          .selected_album_full
          .as_ref()
          .map(|album| (album.album.tracks.items.len(), app.saved_album_tracks_index))
          .unwrap_or((0, 0)),
      };
      if let Some(index) = table_row_index_covers(
        y,
        chunk,
        count,
        selected,
        app.user_config.behavior.experimental_playlist_covers,
      ) {
        let mut is_load_more = false;
        match app.album_table_context {
          AlbumTableContext::Simplified => {
            is_load_more = app
              .selected_album_simplified
              .as_ref()
              .map(|album| index == album.tracks.items.len())
              .unwrap_or(false);
            if is_load_more {
              app.load_more_album_tracks();
            }
            if let Some(album) = &mut app.selected_album_simplified {
              album.selected_index = index;
            }
          }
          AlbumTableContext::Full => app.saved_album_tracks_index = index,
        }
        app.set_current_route_state(Some(ActiveBlock::AlbumTracks), None);
        return !is_load_more;
      }
    }
    RouteId::Queue => {
      let recent_count = app
        .recently_played
        .result
        .as_ref()
        .map(|r| r.items.len().min(5))
        .unwrap_or(0);
      let total = recent_count + app.queue_items.len();
      if let Some(index) = table_row_index_covers(
        y,
        chunk,
        total,
        app.queue_selected_index,
        app.user_config.behavior.experimental_playlist_covers,
      ) {
        app.queue_selected_index = index;
        app.set_current_route_state(Some(ActiveBlock::Queue), None);
        return true;
      }
    }
    RouteId::RecentlyPlayed => {
      let count = app
        .recently_played
        .result
        .as_ref()
        .map(|recently_played| crate::tui::group_consecutive_plays(&recently_played.items).len())
        .unwrap_or(0);
      // The load-more row is drawn after the items, so count it when mapping.
      let total_rows = count + usize::from(app.recently_played_has_more());
      if let Some(index) = table_row_index(y, chunk, total_rows, app.recently_played.index) {
        let is_load_more = app.recently_played_has_more() && index == count;
        if is_load_more {
          app.load_more_recently_played();
        }
        app.recently_played.index = index;
        app.set_current_route_state(Some(ActiveBlock::RecentlyPlayed), None);
        // Load-more clicks swallow Enter so the handler cannot fall through to
        // playback with an out-of-range index.
        return !is_load_more;
      }
    }
    RouteId::AlbumList => {
      if y == chunk.y {
        app.dispatch(IoEvent::RefreshSavedAlbums);
        return false;
      }
      let count = app
        .library
        .saved_albums
        .get_results(None)
        .map(|albums| albums.items.len())
        .unwrap_or(0);
      if let Some(index) = table_row_index(y, chunk, count, app.album_list_index) {
        app.album_list_index = index;
        app.set_current_route_state(Some(ActiveBlock::AlbumList), None);
        return true;
      }
    }
    RouteId::Artists => {
      let count = app.artists.len();
      if let Some(index) = table_row_index(y, chunk, count, app.artists_list_index) {
        app.artists_list_index = index;
        app.set_current_route_state(Some(ActiveBlock::Artists), None);
        return true;
      }
    }
    RouteId::Podcasts => {
      if y == chunk.y {
        app.dispatch(IoEvent::RefreshSavedShows);
        return false;
      }
      let count = app
        .library
        .saved_shows
        .get_results(None)
        .map(|shows| shows.items.len())
        .unwrap_or(0);
      if let Some(index) = table_row_index(y, chunk, count, app.shows_list_index) {
        app.shows_list_index = index;
        app.set_current_route_state(Some(ActiveBlock::Podcasts), None);
        return true;
      }
    }
    RouteId::PodcastEpisodes => {
      let count = app
        .library
        .show_episodes
        .get_results(None)
        .map(|episodes| episodes.items.len())
        .unwrap_or(0);
      if let Some(index) = table_row_index(y, chunk, count, app.episode_list_index) {
        app.episode_list_index = index;
        app.set_current_route_state(Some(ActiveBlock::EpisodeTable), None);
        return true;
      }
    }
    RouteId::MadeForYou => {
      let paste_h = if chunk.height >= 6 { 3 } else { 0 };
      if paste_h > 0 && y < chunk.y + paste_h {
        app.set_current_route_state(Some(ActiveBlock::MadeForYou), None);
        app.paste_clipboard_to_for_you();
        return false;
      }
      let list_chunk = Rect::new(
        chunk.x,
        chunk.y + paste_h,
        chunk.width,
        chunk.height.saturating_sub(paste_h),
      );
      let idx = if app.user_config.behavior.experimental_playlist_covers {
        let count = app.made_for_you_len();
        let inner_h = list_chunk.height.saturating_sub(2) as usize;
        let viewport = ((inner_h + 1) / 3).max(1);
        let offset = if app.selection_engaged && app.made_for_you_index >= viewport {
          app.made_for_you_index - viewport + 1
        } else {
          0
        };
        if y > list_chunk.y && y + 1 < list_chunk.y + list_chunk.height {
          let candidate = offset + ((y - (list_chunk.y + 1)) as usize) / 3;
          (candidate < count).then_some(candidate)
        } else {
          None
        }
      } else {
        list_row_index(
          y,
          list_chunk,
          app.made_for_you_len(),
          app.made_for_you_index,
        )
      };
      if let Some(index) = idx {
        if x >= list_chunk.x + list_chunk.width.saturating_sub(4) {
          app.remove_pasted_playlist_from_for_you(index);
          return false;
        }
        app.made_for_you_index = index;
        app.set_current_route_state(Some(ActiveBlock::MadeForYou), None);
        return true;
      }
    }
    _ => {}
  }
  false
}

/// The search tab cells and the expanded block's list rect, in the same
/// layout the drawer uses (tab bar row on top, list below, load-more row at
/// the bottom of an expandable block).
fn search_layout_parts(app: &App, chunk: Rect) -> (Vec<(SearchResultBlock, Rect)>, Rect) {
  let expanded = app.search_results.selected_block.clone();
  let has_more = app.search_block_has_more(&expanded);
  let (_, tab_cells, list_rect) = layout::search_layout(chunk, expanded, has_more);
  (tab_cells, list_rect)
}

/// Count of items loaded for a search block and its selected index.
fn search_block_state(app: &App, block: SearchResultBlock) -> (usize, usize) {
  match block {
    SearchResultBlock::SongSearch => (
      app
        .search_results
        .tracks
        .as_ref()
        .map(|tracks| tracks.items.len())
        .unwrap_or(0),
      app.search_results.selected_tracks_index.unwrap_or(0),
    ),
    SearchResultBlock::ArtistSearch => (
      app
        .search_results
        .artists
        .as_ref()
        .map(|artists| artists.items.len())
        .unwrap_or(0),
      app.search_results.selected_artists_index.unwrap_or(0),
    ),
    SearchResultBlock::AlbumSearch => (
      app
        .search_results
        .albums
        .as_ref()
        .map(|albums| albums.items.len())
        .unwrap_or(0),
      app.search_results.selected_album_index.unwrap_or(0),
    ),
    SearchResultBlock::PlaylistSearch => (
      app
        .search_results
        .playlists
        .as_ref()
        .map(|playlists| playlists.items.len())
        .unwrap_or(0),
      app.search_results.selected_playlists_index.unwrap_or(0),
    ),
    SearchResultBlock::ShowSearch => (
      app
        .search_results
        .shows
        .as_ref()
        .map(|shows| shows.items.len())
        .unwrap_or(0),
      app.search_results.selected_shows_index.unwrap_or(0),
    ),
    SearchResultBlock::Empty => (0, 0),
  }
}

fn set_search_selected(app: &mut App, block: SearchResultBlock, index: usize) {
  match block {
    SearchResultBlock::SongSearch => app.search_results.selected_tracks_index = Some(index),
    SearchResultBlock::ArtistSearch => app.search_results.selected_artists_index = Some(index),
    SearchResultBlock::AlbumSearch => app.search_results.selected_album_index = Some(index),
    SearchResultBlock::PlaylistSearch => app.search_results.selected_playlists_index = Some(index),
    SearchResultBlock::ShowSearch => app.search_results.selected_shows_index = Some(index),
    SearchResultBlock::Empty => {}
  }
}

fn handle_search_click(x: u16, y: u16, chunk: Rect, app: &mut App) -> bool {
  let (tab_cells, list_rect) = search_layout_parts(app, chunk);

  // Tab click: expand (and lazily load) that block. Returns false so the
  // click-to-Enter chain is skipped: switching tabs must not play the first
  // song of the block (like the artist page tabs).
  if let Some((block, _)) = tab_cells
    .into_iter()
    .find(|(_, rect)| x >= rect.x && x < rect.x + rect.width && y == rect.y)
  {
    app.load_search_block(&block);
    app.search_results.selected_block = block;
    app.set_current_route_state(Some(ActiveBlock::SearchResultBlock), None);
    return false;
  }

  let block = app.search_results.selected_block.clone();
  if block == SearchResultBlock::Empty {
    return false;
  }

  let has_more = app.search_block_has_more(&block);
  let (count, selected) = search_block_state(app, block.clone());
  if count + usize::from(has_more) > 0 {
    // The tracks tab renders as a table (header row above the data rows),
    // the other tabs as plain lists.
    let index = if block == SearchResultBlock::SongSearch {
      table_row_index_covers(
        y,
        list_rect,
        count + usize::from(has_more),
        selected,
        app.user_config.behavior.experimental_playlist_covers,
      )
    } else {
      list_row_index(y, list_rect, count + usize::from(has_more), selected)
    };
    if let Some(index) = index {
      if has_more && index == count {
        // The " Load more " row: fetch the next page and swallow Enter so the
        // handler cannot fall through to playback with an out-of-range index.
        // Anchor the selection on the row so the draw window keeps the button
        // visible for the next click.
        set_search_selected(app, block.clone(), count);
        app.load_more_search_block(&block);
        app.search_results.selected_block = block;
        app.set_current_route_state(Some(ActiveBlock::SearchResultBlock), None);
        return false;
      }
      set_search_selected(app, block.clone(), index);
      // Clicking an artist result opens the profile, like Enter does.
      if block == SearchResultBlock::ArtistSearch {
        if let Some(artist) = app
          .search_results
          .artists
          .as_ref()
          .and_then(|r| r.items.get(index))
        {
          let artist_id = artist.id.to_string();
          let artist_name = artist.name.clone();
          app.search_results.selected_block = block;
          app.get_artist(artist_id, artist_name);
          app.push_navigation_stack(RouteId::Artist, ActiveBlock::ArtistBlock);
          return false;
        }
      }
      app.search_results.selected_block = block;
      app.set_current_route_state(Some(ActiveBlock::SearchResultBlock), None);
      return true;
    }
  }
  false
}

/// Wheel over the expanded search block moves its selection one row per
/// notch. No auto-load: paging is a deliberate button click.
fn handle_search_wheel(up: bool, app: &mut App) {
  let block = app.search_results.selected_block.clone();
  if block == SearchResultBlock::Empty {
    return;
  }
  let (count, selected) = search_block_state(app, block.clone());
  if count == 0 {
    return;
  }
  if up {
    if selected == 0 {
      return;
    }
    set_search_selected(app, block.clone(), selected - 1);
  } else {
    // The load-more row lives one past the last result (index == count), so
    // allow the selection to land on it when another page could arrive.
    let has_more = app.search_block_has_more(&block);
    if selected + 1 >= count + usize::from(has_more) {
      return;
    }
    set_search_selected(app, block.clone(), selected + 1);
  }
  app.search_results.selected_block = block;
  app.set_current_route_state(Some(ActiveBlock::SearchResultBlock), None);
}

fn handle_artist_click(x: u16, y: u16, chunk: Rect, app: &mut App) -> bool {
  let (tab_bar, tab_cells, list_rect) = layout::artist_layout(chunk, ArtistBlock::Empty);
  if y == tab_bar.y {
    if let Some((tab, _)) = tab_cells
      .into_iter()
      .find(|(_, rect)| x >= rect.x && x < rect.x + rect.width)
    {
      app.artist_select_tab(tab);
      app.set_current_route_state(Some(ActiveBlock::ArtistBlock), None);
    }
    // Return false: a tab click only switches tabs. The caller's
    // click-to-Enter chain must not fire here, or the freshly selected
    // top-tracks tab would start playing its first song.
    return false;
  }

  if let Some(header) = layout::artist_header_rect(chunk) {
    let follow = layout::artist_follow_rect(header);
    if y == follow.y && x >= follow.x && x < follow.x + follow.width {
      if let Some(artist) = app.artist.as_mut() {
        let id = artist.artist_id.clone();
        let following = artist.is_following.unwrap_or(false);
        artist.is_following = Some(!following);
        if following {
          app.dispatch(IoEvent::UserUnfollowArtists(vec![id]));
        } else {
          app.dispatch(IoEvent::UserFollowArtists(vec![id]));
        }
      }
      return false;
    }
  }

  let (shown, top_has_more, albums_has_more, singles_has_more, appears_has_more, count, selected) = {
    let Some(artist) = &app.artist else {
      return false;
    };
    let shown = if artist.artist_selected_block == ArtistBlock::Empty {
      artist.artist_hovered_block
    } else {
      artist.artist_selected_block
    };
    let top_has_more = artist.top_tracks_has_more;
    let albums_has_more = artist.albums.items.len() < artist.albums.total as usize;
    let singles_has_more = artist.singles.items.len() < artist.singles.total as usize;
    let appears_has_more = artist.appears_on.items.len() < artist.appears_on.total as usize;
    let (count, selected) = match shown {
      ArtistBlock::TopTracks => (
        artist.top_tracks.len() + usize::from(top_has_more),
        artist.selected_top_track_index,
      ),
      ArtistBlock::Albums => (
        artist.albums.items.len() + usize::from(albums_has_more),
        artist.selected_album_index,
      ),
      ArtistBlock::Singles => (
        artist.singles.items.len() + usize::from(singles_has_more),
        artist.selected_singles_index,
      ),
      ArtistBlock::EPs => (artist.eps.items.len(), artist.selected_eps_index),
      ArtistBlock::AppearsOn => (
        artist.appears_on.items.len() + usize::from(appears_has_more),
        artist.selected_appears_on_index,
      ),
      ArtistBlock::Empty => (0, 0),
    };
    (
      shown,
      top_has_more,
      albums_has_more,
      singles_has_more,
      appears_has_more,
      count,
      selected,
    )
  };
  if shown == ArtistBlock::Empty {
    return false;
  }

  // The top-tracks tab renders a real table (header row at list_rect.y+1,
  // rows from list_rect.y+2); the other tabs keep the plain list.
  let index = if shown == ArtistBlock::TopTracks {
    table_row_index_covers(
      y,
      list_rect,
      count,
      selected,
      app.user_config.behavior.experimental_playlist_covers,
    )
  } else {
    list_row_index(y, list_rect, count, selected)
  };
  let Some(index) = index else {
    return false;
  };

  // Top-tracks rows are a table: clicking a name of an artist other than
  // the page artist, inside the Artist column, opens that artist.
  if shown == ArtistBlock::TopTracks {
    let nav = app.artist.as_ref().and_then(|artist| {
      let track = artist.top_tracks.get(index)?;
      let b = &app.user_config.behavior;
      let columns = song_table_columns(
        list_rect.width.saturating_sub(2),
        SongColumnFlags::for_view(b, true, false, true),
      );
      let (col_x, col_w) = columns
        .iter()
        .find(|(column, _, _)| *column == ColumnId::Artist)
        .map(|(_, x, w)| (list_rect.x + x, *w))?;
      if x < col_x || x >= col_x + col_w {
        return None;
      }
      let mut offset = 0usize;
      for a in &track.artists {
        let seg = a.name.chars().count() as u16;
        let start = col_x + offset as u16;
        if x >= start && x < start + seg.min(col_w) {
          if let (Some(aid), Some(page_id)) = (
            a.id.as_ref().map(|id| id.id().to_string()),
            Some(artist.artist_id.clone()),
          ) {
            if aid != page_id {
              return Some((aid, a.name.clone()));
            }
          }
          return None;
        }
        offset += seg as usize + 2; // ", " separator
      }
      None
    });
    if let Some((artist_id, artist_name)) = nav {
      app.get_artist(artist_id, artist_name);
      app.push_navigation_stack(RouteId::Artist, ActiveBlock::ArtistBlock);
      return true;
    }
  }

  if shown == ArtistBlock::TopTracks && top_has_more && index == count - 1 {
    app.load_more_artist_top_tracks();
    if let Some(artist) = &mut app.artist {
      artist.selected_top_track_index = index;
    }
    app.set_current_route_state(Some(ActiveBlock::ArtistBlock), None);
    return false;
  }

  if shown == ArtistBlock::Albums && albums_has_more && index == count - 1 {
    app.load_more_albums();
    if let Some(artist) = &mut app.artist {
      artist.selected_album_index = index;
    }
    app.set_current_route_state(Some(ActiveBlock::ArtistBlock), None);
    return false;
  }
  if shown == ArtistBlock::Singles && singles_has_more && index == count - 1 {
    app.load_more_singles();
    if let Some(artist) = &mut app.artist {
      artist.selected_singles_index = index;
    }
    app.set_current_route_state(Some(ActiveBlock::ArtistBlock), None);
    return false;
  }
  if shown == ArtistBlock::AppearsOn && appears_has_more && index == count - 1 {
    app.load_more_appears_on();
    if let Some(artist) = &mut app.artist {
      artist.selected_appears_on_index = index;
    }
    app.set_current_route_state(Some(ActiveBlock::ArtistBlock), None);
    return false;
  }

  if let Some(artist) = &mut app.artist {
    match shown {
      ArtistBlock::TopTracks => artist.selected_top_track_index = index,
      ArtistBlock::Albums => artist.selected_album_index = index,
      ArtistBlock::Singles => artist.selected_singles_index = index,
      ArtistBlock::EPs => artist.selected_eps_index = index,
      ArtistBlock::AppearsOn => artist.selected_appears_on_index = index,
      ArtistBlock::Empty => return false,
    }
    app.set_current_route_state(Some(ActiveBlock::ArtistBlock), None);
    return true;
  }
  false
}

fn list_row_index(y: u16, chunk: Rect, count: usize, selected: usize) -> Option<usize> {
  if count == 0 || y < chunk.y + 1 || y >= chunk.y + chunk.height {
    return None;
  }
  let viewport = chunk.height.saturating_sub(2) as usize;
  // The drawn window is items[selected - viewport + 1 ..= selected] (ratatui
  // keeps the selection visible at the bottom row), so clicks must map back
  // through the same +1 offset.
  let offset = if selected >= viewport {
    selected - viewport + 1
  } else {
    0
  };
  let index = offset + (y - (chunk.y + 1)) as usize;
  if index < count {
    Some(index)
  } else {
    None
  }
}

fn table_row_index_covers(
  y: u16,
  chunk: Rect,
  count: usize,
  selected: usize,
  covers: bool,
) -> Option<usize> {
  if !covers {
    return table_row_index(y, chunk, count, selected);
  }
  if count == 0 || chunk.height <= 3 {
    return None;
  }
  let inner_h = chunk.height.saturating_sub(2);
  let (header_off, _, viewport) = sptune_tui::layout::table_row_metrics(inner_h, true);
  let offset = selected
    .checked_sub(viewport)
    .map(|o| o + 1)
    .unwrap_or(0)
    .min(count.saturating_sub(viewport));
  let row_start = chunk.y + 1 + header_off + 1;
  let body_rows = inner_h.saturating_sub(header_off + 1);
  let vis = viewport.min(count.saturating_sub(offset));
  let row = sptune_tui::layout::cover_row_at_y(row_start, body_rows, viewport, vis, y)?;
  let idx = offset + row;
  (idx < count).then_some(idx)
}

fn table_row_index(y: u16, chunk: Rect, count: usize, selected: usize) -> Option<usize> {
  if count == 0 || y < chunk.y + 2 || y >= chunk.y + chunk.height {
    return None;
  }
  let visible = chunk.height.saturating_sub(3) as usize;
  // The drawn window is items[selected - visible + 1 ..= selected] (see
  // draw_table), so clicks must map back through the same +1 offset. With the
  // selection on the load-more row, the last visible row maps to index == count.
  let offset = if selected >= visible {
    selected - visible + 1
  } else {
    0
  };
  let index = offset + (y - (chunk.y + 2)) as usize;
  if index < count {
    Some(index)
  } else {
    None
  }
}

fn handle_table_header_click(x: u16, chunk: Rect, app: &mut App) {
  let with_date = track_table_with_date(app.track_table.context.as_ref());
  let b = &app.user_config.behavior;
  let show_remove = b.enable_remove_from_playlist
    && matches!(
      app.track_table.context,
      Some(TrackTableContext::MyPlaylists | TrackTableContext::PlaylistSearch)
    );
  let show_in_playlist = !show_remove && b.enable_add_to_playlist;
  let left_pad: u16 = if b.experimental_playlist_covers { 8 } else { 0 };
  let mut col_flags = SongColumnFlags::for_view(b, with_date, show_remove, show_in_playlist);
  if b.experimental_playlist_covers {
    col_flags.show_artist = false;
  }
  let columns = song_table_columns(chunk.width.saturating_sub(2 + left_pad), col_flags);
  let Some(x_in) = x.checked_sub(chunk.x + 1 + left_pad) else {
    return;
  };
  let Some((column, _, _)) = columns
    .iter()
    .find(|(_, col_x, col_width)| *col_x <= x_in && x_in < col_x + col_width)
  else {
    return;
  };
  let Some(sort_column) = sort_column_for(*column) else {
    return;
  };
  let desc = match app.track_table_sort {
    Some((column, desc)) if column == sort_column => !desc,
    _ => sort_column == TrackSortColumn::DateAdded,
  };
  app.track_table_sort = Some((sort_column, desc));
  if let Some(key) = app.current_sort_key() {
    app.playlist_sorts.insert(key, (sort_column, desc));
  }

  if sort_column == TrackSortColumn::DateAdded {
    // Date Added is a pure local reordering of the loaded slice — a sort
    // click never fetches. On a partial list it sorts what's loaded and
    // marks the header hint (set after materialize, which clears it);
    // scrolling pages in the rest.
    let fully_loaded = app
      .playlist_tracks
      .as_ref()
      .map(|p| p.items.len() as u32 >= p.total)
      .unwrap_or(true);
    app.materialize_date_added();
    app.date_added_pending = !fully_loaded;
    return;
  }

  app.sort_tracks();
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::app::TrackTableContext;
  use crossterm::event::KeyModifiers;
  use ratatui::layout::Rect;
  use serde_json::json;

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
    // Clear shared mouse state: tests run in parallel and share the thread-local statics.
    SCROLLBAR_DRAG.with(|d| *d.borrow_mut() = None);
    PLAYBAR_DRAG.with(|d| *d.borrow_mut() = None);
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
    SCROLLBAR_DRAG.with(|d| *d.borrow_mut() = None);
    PLAYBAR_DRAG.with(|d| *d.borrow_mut() = None);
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
  fn search_wheel_down_stops_on_load_more_row() {
    // Full page (10 songs): the " Load more " row (index == count) must be
    // reachable by scrolling down so the button can be clicked repeatedly,
    // then clamp on it.
    let mut app = search_app(10, 20);
    app.search_results.selected_tracks_index = Some(9);
    handle_search_wheel(false, &mut app);
    assert_eq!(app.search_results.selected_tracks_index, Some(10));
    handle_search_wheel(false, &mut app);
    assert_eq!(app.search_results.selected_tracks_index, Some(10));
  }

  #[test]
  fn search_wheel_down_clamps_at_last_result_without_more() {
    // Short page (9 < limit): no load-more row, the selection stops at the end.
    let mut app = search_app(9, 20);
    app.search_results.selected_tracks_index = Some(8);
    handle_search_wheel(false, &mut app);
    assert_eq!(app.search_results.selected_tracks_index, Some(8));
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
    // Wheel scrolls the VIEW, not the selection: scroll_offset advances,
    // selected_index stays put.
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
    // viewport = 34 → max offset = 40 - 34 = 6
    app.track_table.scroll_offset = 6;
    wheel_over_track_table(false, &mut app);
    assert_eq!(app.track_table.scroll_offset, 6);
    assert_eq!(app.track_table.selected_index, 0);
  }

  #[test]
  fn wheel_up_scrolls_back_with_selection_at_bottom() {
    // The reported bug: after clicking "Load more songs..." the selection sits
    // on the bottom rows, and wheel-up used to be swallowed by the drawer snap.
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
    // viewport = 34 (200x50, 3-row header, 6-row playbar): selection below
    // the window must push the view so the selection stays on the bottom row.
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
    // help_full_rect = (2,2,196,46); Requests View row 30 sits at y=33.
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
    // The processes button sits on the title row, right of the [ ] window
    // toggle; x derives from the shared playbar_processes_range helper.
    let mut app = playback_app();
    // The pill is hidden by default; this test covers its click behavior.
    app.show_process_suspend = true;
    let ctx = app.current_playback_context.as_ref().unwrap();
    let (_, playbar, _) = main_layout(&app).unwrap();
    let (px0, px1) = crate::tui::layout::playbar_processes_range(
      playbar,
      &ctx.device.name,
      app.processes_suspended,
    );
    assert!(!app.processes_suspended);
    handle_mouse(click_event((px0 + px1) / 2, playbar.y), &mut app);
    assert!(app.processes_suspended);
    // Clicking just left of the button ([ ] window) must not toggle suspend.
    handle_mouse(click_event(px0.saturating_sub(4), playbar.y), &mut app);
    assert!(app.processes_suspended);
  }

  #[test]
  fn click_playbar_resume_button_dispatches_resume() {
    // Empty playbar: the centered Resume button is the only click target.
    let mut app = playback_app();
    app.current_playback_context = None;
    app.playback_known = true;
    app.saved_last_track = Some("spotify:track:mock1".to_string());
    let (_, playbar, _) = main_layout(&app).unwrap();
    let rect = crate::tui::layout::playbar_resume_rect(playbar);
    handle_mouse(click_event(rect.x + rect.width / 2, rect.y), &mut app);
    assert!(app.is_loading);
    // A click that isn't on the button does nothing.
    app.is_loading = false;
    handle_mouse(click_event(rect.x.saturating_sub(2), rect.y), &mut app);
    assert!(!app.is_loading);
  }

  #[test]
  fn click_playbar_before_first_poll_does_not_resume() {
    // Live state unknown (startup): the Resume target must not exist, even
    // with a saved track — the click is swallowed, nothing dispatches.
    let mut app = playback_app();
    app.current_playback_context = None;
    app.playback_known = false;
    app.saved_last_track = Some("spotify:track:mock1".to_string());
    let (tx, rx) = std::sync::mpsc::channel();
    app.io_tx = Some(tx);
    let (_, playbar, _) = main_layout(&app).unwrap();
    let rect = crate::tui::layout::playbar_resume_rect(playbar);
    handle_mouse(click_event(rect.x + rect.width / 2, rect.y), &mut app);
    assert!(!app.is_loading);
    assert!(rx.try_iter().collect::<Vec<_>>().is_empty());
  }

  #[test]
  fn click_on_playbar_does_not_start_playback() {
    let mut app = track_table_app(20);
    // Row 47 is the playbar. A click there must not fire Enter
    // (which would dispatch StartPlayback / restart the song).
    handle_mouse(click_event(100, 47), &mut app);
    assert!(!app.is_loading);
  }

  #[test]
  fn click_on_track_row_plays_track() {
    let mut app = track_table_app(20);
    app.track_table.context = Some(TrackTableContext::MyPlaylists);
    // Row 8 is the first data row of the content area (routes start at y=6,
    // right column x=150). A single click selects AND fires Enter.
    handle_mouse(click_event(150, 8), &mut app);
    assert!(app.is_loading);
  }

  #[test]
  fn click_on_empty_space_does_not_start_playback() {
    let mut app = track_table_app(20);
    // Row 48 is outside the list but still in the content area — no Enter.
    handle_mouse(click_event(150, 48), &mut app);
    assert!(!app.is_loading);
  }

  #[test]
  fn scrollbar_drag_moves_selection() {
    let mut app = track_table_app(40);
    // size 200x50: right=(41,6,158,37), track_h=35, viewport=34, count=40,
    // max offset 6. TrackTable drags move the VIEW offset (website-style):
    // the thumb reaches the end of the track, selection stays put.
    // Press on the thumb (top = right.y+1 = 7), then drag down to the bottom.
    handle_mouse(click_event(197, 7), &mut app);
    handle_mouse(drag_event(197, 41), &mut app);
    assert_eq!(app.track_table.scroll_offset, 6);
    assert_eq!(app.track_table.selected_index, 0);
    // Drag back to the top of the track.
    handle_mouse(drag_event(197, 2), &mut app);
    assert_eq!(app.track_table.scroll_offset, 0);
    // Releasing ends the drag; later clicks are not affected.
    handle_mouse(up_event(197, 2), &mut app);
  }

  #[test]
  fn scrollbar_drag_ignored_without_overflow() {
    let mut app = track_table_app(5);
    // 5 tracks <= viewport 34 → no scrollbar drawn, press must not drag.
    handle_mouse(click_event(197, 41), &mut app);
    handle_mouse(drag_event(197, 2), &mut app);
    assert_eq!(app.track_table.selected_index, 0);
  }

  #[test]
  fn scrollbar_track_press_jumps_thumb_and_drags() {
    let mut app = track_table_app(40);
    // Press on the scrollbar TRACK well below the thumb (thumb is 1-2 rows on
    // big lists): the drag arms anyway and the thumb jumps under the cursor.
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
    // Combined single block: title at pl.y, items from pl.y+1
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
    // Library box height = entries + 2 border rows, so the fit list never
    // overflows and the scrollbar arm refuses to start a drag there.
    let (routes, _, _) = main_layout(&app).unwrap();
    let (left, _) = layout::sidebar_content_split(&app, routes);
    let (library, _) = crate::tui::layout::library_playlists_split(&app, left);
    let visible = visible_library_options(&app.hidden_library_sections).len();
    assert_eq!(library.height as usize, visible + 2);
    handle_mouse(click_event(left.x + left.width - 2, 8), &mut app);
    handle_mouse(drag_event(left.x + left.width - 2, 45), &mut app);
    assert_eq!(app.selected_playlist_index, None);
  }

  #[test]
  fn track_scrollbar_drag_reaches_end_with_load_more() {
    // The load-more row is part of the drawn table, so the scrollbar range
    // includes it (count = tracks + 1). The drag handler must agree with the
    // drawer and the wheel — this was the "scrollbar doesn't go to the end
    // when dragging" bug (drag max offset was one row short).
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
    // right=(41,6,158,37), track rows 7..42, viewport 34, count 59 → max
    // offset 25. Press the thumb at the top, drag to the bottom.
    handle_mouse(click_event(197, 7), &mut app);
    handle_mouse(drag_event(197, 42), &mut app);
    assert_eq!(app.track_table.scroll_offset, 25);
    // And back to the top.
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
      app.request_log.push_back(crate::app::RequestLogEntry {
        text: format!("request {}", i),
        count: 1,
        instant: std::time::Instant::now(),
      });
    }
    // Dev panel = right column's right quarter; derive the rects the exact
    // same way the handlers do (auto-sized sidebar, 75/25 dev split), so the
    // click column lands exactly on the drawn scrollbar.
    let (routes, _, _) = main_layout(&app).unwrap();
    let (_, right) = layout::sidebar_content_split(&app, routes);
    let dev = dev_panel_rect(right);
    let scrollbar_x = dev.x + dev.width - 2;
    // count 80, viewport = 39−2 (panel height 40) → max offset 42: dragging
    // to the bottom lands the selection on the last row (79).
    handle_mouse(click_event(scrollbar_x, 7), &mut app);
    handle_mouse(drag_event(scrollbar_x, 44), &mut app);
    assert_eq!(app.request_log_index, Some(79));
    assert_eq!(
      app.get_current_route().active_block,
      ActiveBlock::RequestLog
    );
    // Wheel over the dev panel: at the bottom the generic list path refuses
    // to scroll past the end, wheel up moves one row.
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
      app.request_log.push_back(crate::app::RequestLogEntry {
        text: format!("request {}", i),
        count: 1,
        instant: std::time::Instant::now(),
      });
    }
    let (routes, _, _) = main_layout(&app).unwrap();
    let (_, right) = layout::sidebar_content_split(&app, routes);
    let dev = dev_panel_rect(right);
    // Title row is 4 rows below dev rect (below throttle info header).
    handle_mouse(click_event(dev.x + 2, dev.y + 4), &mut app);
    assert!(app.request_log.is_empty());
    assert_eq!(app.request_log_index, None);
    // A click on a log row must not clear or select anything.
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
    // right=(41,6,158,39): header row y=7, Date Added column spans the
    // absolute x range 160..184.
    handle_mouse(click_event(170, 7), &mut app);
    assert_eq!(
      app.track_table_sort,
      Some((TrackSortColumn::DateAdded, true))
    );
    // A sort click never fetches: the loaded slice is reordered in place
    // and the partial state is only a header hint.
    let dispatched: Vec<IoEvent> = rx.try_iter().collect();
    assert!(dispatched.is_empty());
    assert!(app.date_added_pending);
    assert_eq!(app.track_table.tracks[0].name, "Mock Song 56");
    // Fully loaded playlists sort in place with no pending hint.
    app.playlist_tracks.as_mut().unwrap().total = 57;
    handle_mouse(click_event(170, 7), &mut app);
    assert!(rx.try_iter().next().is_none());
    assert!(!app.date_added_pending);
  }

  #[test]
  fn sorted_table_enter_plays_raw_playlist_index() {
    // Simulate a Date Added sort: the displayed table is newest-first
    // (reversed) while the raw cumulative playlist stays in original order.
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
    // Row 0 of the sorted table = mocktrack9 (newest); StartPlaybackAt must
    // carry the URI of the displayed track, not a raw offset.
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
    // Unsorted tables display the raw order, so row 0 is mocktrack0.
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
    // A playlist opened from search results (PlaylistSearch context) must
    // resolve the context uri from the search results, not the sidebar, and
    // start playback at the URI of the displayed track after a sort.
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
    // Full user flow: a fully-loaded playlist opened from the sidebar, click
    // the Date Added header (materializes the reversal), then click a song
    // row and press Enter. The played offset must be the raw playlist
    // position of the song DISPLAYED under the cursor.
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

    // 1. Click the Date Added header (chunk.y+1 = 7; column x 160..184).
    handle_mouse(click_event(170, 7), &mut app);
    assert_eq!(
      app.track_table_sort,
      Some((TrackSortColumn::DateAdded, true))
    );
    assert_eq!(app.track_table.tracks[0].name, "Mock Song 516");
    assert_eq!(app.track_table_raw_index[0], 516);
    assert_eq!(app.track_table_raw_index.len(), n);

    // 2. Click song row 8 in the Title column area (x=50 is safely inside
    //    the name column of a 158-wide table) so it triggers playback.
    handle_mouse(click_event(50, 15), &mut app);
    assert_eq!(app.track_table.selected_index, 7);

    // 3. The click must have dispatched StartPlaybackAt for the song displayed
    //    at row 8 = raw index 509 (the 8th newest), resolved by URI.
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
    // Wheel-scroll the view all the way down (viewport 34 → max offset 6).
    for _ in 0..10 {
      wheel_over_track_table(false, &mut app);
    }
    assert_eq!(app.track_table.scroll_offset, 6);
    // size 200x50: right=(41,6,158,37); first data row is chunk.y+2 = 8.
    // Clicking row 10 with offset 6 → index 6 + (10-8) = 8.
    handle_mouse(click_event(150, 10), &mut app);
    assert_eq!(app.track_table.selected_index, 8);
    // Click the row right below the header (row 8) → index == offset.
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
    // Clicking the title row of a playlist page must activate the in-playlist
    // search (set the filter) instead of selecting a song, and every key
    // pressed afterwards must feed the query rather than move/activate.
    let mut app = track_table_app(20);
    app.track_table.context = Some(TrackTableContext::MyPlaylists);
    app.playlists = Some(mock_playlist_page(3));
    app.active_playlist_index = Some(0);
    assert!(app.playlist_filter.is_none());
    // chunk.y=6 is the title row for size 200x50.
    handle_mouse(click_event(150, 6), &mut app);
    assert_eq!(app.playlist_filter, Some(String::new()));
    // Typing must land in the query, not move the selection.
    crate::handle_app(Key::Char('h'), &mut app);
    crate::handle_app(Key::Char('i'), &mut app);
    assert_eq!(app.playlist_filter, Some("hi".to_string()));
    assert_eq!(app.track_table.selected_index, 0);
    // The search_in_playlist toggle key closes the filter.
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
    // Dialog geometry for 200x50: width 45 at x=77, top y=12, inner list y=14.
    let hover = MouseEvent {
      kind: MouseEventKind::Moved,
      column: 90,
      row: 16,
      modifiers: KeyModifiers::NONE,
    };
    handle_mouse(hover, &mut app);
    // Still open, highlight unmoved: selection is click/keyboard-only.
    assert!(matches!(
      app.get_current_route().active_block,
      ActiveBlock::Dialog(DialogContext::AddToPlaylist)
    ));
    assert_eq!(app.playlist_picker_index, 0);
    // Click on the second row selects and confirms (dialog closes).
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
    // Dialog geometry for 200x50 with 3+1 rows: inner list y=14, so the
    // trailing "+ New playlist" row sits at y=17.
    handle_mouse(click_event(90, 17), &mut app);
    assert!(app.naming_playlist);
    assert_eq!(app.playlist_picker_index, 3);
    // Dialog stays open, nothing dispatched, track still pending.
    assert!(matches!(
      app.get_current_route().active_block,
      ActiveBlock::Dialog(DialogContext::AddToPlaylist)
    ));
    assert!(rx.try_iter().collect::<Vec<_>>().is_empty());
    assert!(app.pending_track_uri.is_some());
  }

  #[test]
  fn playbar_heart_click_toggles_save_on_now_playing() {
    // size 200x50: playbar=(1,43,198,6), song row y=45, prefix at x=2, heart at x=4..6.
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
    // No picker, no navigation: the click was consumed by the heart.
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
    // Click the second playlist (pl.y is title, +2 is index 1)
    handle_mouse(click_event(5, pl.y + 2), &mut app);
    assert_eq!(
      app.get_current_route().active_block,
      ActiveBlock::MyPlaylists
    );
    assert!(app.playlist_filter.is_none());

    app.playlist_filter = Some("hello".to_string());
    // Opening another view pushes a route.
    app.push_navigation_stack(RouteId::Search, ActiveBlock::Empty);
    assert!(app.playlist_filter.is_none());
  }

  #[test]
  fn made_for_you_row_click_dispatches_expand() {
    // MadeForYou renders a 3-row paste box at chunk.y..chunk.y+3, then the
    // List widget (items start at chunk.y+4); chunk.y=6 → first playlist is y=10.
    SCROLLBAR_DRAG.with(|d| *d.borrow_mut() = None);
    PLAYBAR_DRAG.with(|d| *d.borrow_mut() = None);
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
    // Clear shared mouse state: tests run in parallel and share the thread-local statics.
    SCROLLBAR_DRAG.with(|d| *d.borrow_mut() = None);
    PLAYBAR_DRAG.with(|d| *d.borrow_mut() = None);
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
    // 40 items fill a full page (limit 40 → has_more), selection sits on the
    // load-more row (index 40). The button is the last visible row: clicking
    // it must fetch the next page, NOT fire Enter and play the song behind it.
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
    // Row 8 is the first data row of the content area (routes start at y=6,
    // right column x=150). A single click selects AND fires Enter.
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
    // After the last page loads, has_more flips false while the selection can
    // still sit on the (now gone) button row. Enter must not dispatch playback.
    let (mut app, rx) = recently_played_app(3, false);
    app.recently_played.index = 3;
    handle_app(Key::Enter, &mut app);
    let dispatched: Vec<IoEvent> = rx.try_iter().collect();
    assert!(dispatched.is_empty(), "dispatched: {:?}", dispatched);
  }

  #[test]
  fn track_table_enter_on_missing_row_never_plays() {
    // Selection on a row past the end of the list (the load-more slot after
    // the last page loaded): Enter must not dispatch playback.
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
    // size 200x50, margin 5: list chunk = (5,13,190,32), so device row 0
    // sits at y=14 and row 1 at y=15 (x=10 is inside the borders).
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
      crate::app::RouteId::SelectedDevice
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
    // size 200x50, margin 1: playbar=(1,43,198,6), bar row y=47;
    // bar_len=70 cells (1 cell ≈ 2.57s of a 180s track), centered:
    // bar_x = 2+(196-82)/2+6 = 65, so the bar spans x 65..134 and the
    // left "0:00" label sits in x 59..64.
    // Clicking the middle (x=100) must seek to ~50% of 180_000 ms.
    let mut app = playback_app();
    handle_mouse(click_event(100, 47), &mut app);
    assert!(app.seek_ms.is_some());
    let seek = app.seek_ms.unwrap();
    assert!((85_000..95_000).contains(&seek), "seek = {}", seek);
    // Clicking the left time label (x=61, right before the bar) seeks to start.
    handle_mouse(click_event(61, 47), &mut app);
    assert_eq!(app.seek_ms, Some(0));
    // The first bar cell (x=65) must seek into the first ~2 seconds,
    // so the 1-second mark is reachable by dragging.
    handle_mouse(click_event(65, 47), &mut app);
    assert!((0..3_000).contains(&app.seek_ms.unwrap()));
  }

  #[test]
  fn click_playlists_row_toggles_show_playlists() {
    // help_full_rect (2,2,196,46); Playlists block row 8 at y=11.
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
    // help_full_rect (2,2,196,46); Mouse interactions row 26 at y=29.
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
    // Theme row 2 at y=5 in help_full_rect (2,2,196,46).
    use crate::user_config::theme_presets;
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
    // help_full_rect (2,2,196,46); Seek by typing row 17 at y=20.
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
    // volume rect = (172, 46, 24, 1) on the artist row; bar_x = 172+2 = 174
    // ("♪ " prefix 2 wide), bar spans 17 chars (174..192); clicking 188 → 82%.
    handle_mouse(click_event(188, 46), &mut app);
    assert!(app.is_loading);
    assert_eq!(app.volume_preview, Some(82));
  }

  #[test]
  fn drag_on_progress_bar_previews_then_seeks() {
    let mut app = playback_app();
    // Press = live preview only (no audio seek until release).
    handle_mouse(click_event(100, 47), &mut app);
    assert!(app.scrubbing_playbar);
    assert!(!app.is_loading);
    assert!((85_000..95_000).contains(&app.seek_ms.unwrap()));
    // Drag right (x=130 → ~93%): live preview only, nothing dispatched yet.
    handle_mouse(drag_event(130, 47), &mut app);
    assert!(!app.is_loading);
    let preview = app.seek_ms.unwrap();
    assert!(
      (165_000..172_000).contains(&preview),
      "preview = {}",
      preview
    );
    // Drag left (x=72 → ~10%): preview follows the cursor.
    handle_mouse(drag_event(72, 47), &mut app);
    assert!(!app.is_loading);
    let preview = app.seek_ms.unwrap();
    assert!((12_000..24_000).contains(&preview), "preview = {}", preview);
    // Release commits the scrubbed position once (is_loading = dispatched).
    handle_mouse(up_event(72, 47), &mut app);
    assert!(!app.scrubbing_playbar);
    assert!(app.is_loading);
    assert!((12_000..24_000).contains(&app.seek_ms.unwrap()));
  }

  #[test]
  fn drag_on_volume_previews_then_commits() {
    let mut app = playback_app();
    // Press on the volume bar applies instantly and sets optimistic preview.
    handle_mouse(click_event(188, 46), &mut app);
    assert!(app.is_loading);
    assert_eq!(app.volume_preview, Some(82));
    app.is_loading = false;
    // Drag over the 17-cell bar (bar_x = 174): preview only, no dispatch.
    handle_mouse(drag_event(178, 46), &mut app);
    assert_eq!(app.volume_preview, Some(23));
    handle_mouse(drag_event(185, 46), &mut app);
    assert_eq!(app.volume_preview, Some(64));
    assert!(!app.is_loading);
    // Release dispatches the final volume once and keeps preview until API replies.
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
    // Plain release after a press: commits the single Seek once.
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
    // Press dispatches the volume once.
    handle_mouse(click_event(188, 46), &mut app);
    assert!(app.is_loading);
    app.is_loading = false;
    // A 1px tremor: Drag tick lands on the same cell, so the preview
    // equals the pressed value — release must not re-dispatch.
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
    // Press + same-cell Drag only preview; release commits exactly one Seek.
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
    let ctrl_y = crate::tui::layout::playbar_controls_row(playbar).y;
    // Under 3s progress: Prev skips to PreviousTrack; Next skips to NextTrack.
    app.song_progress_ms = 1_000;
    handle_mouse(click_event(prev_x.unwrap(), ctrl_y), &mut app);
    handle_mouse(click_event(next_x.unwrap(), ctrl_y), &mut app);
    // At >= 3s progress: Prev restarts the current track (Seek(0)).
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
    // Buttons dead-centered on the playbar's first inner row (y = playbar.y
    // + 1); window x's derive from the same math the drawer uses, so they
    // stay correct no matter the glyph widths. Click the play/pause glyph's
    // midpoint: it dispatches (is_loading turns on).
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
      click_event(play_x, crate::tui::layout::playbar_controls_row(playbar).y),
      &mut app,
    );
    assert!(app.is_loading);
    // The title row is a button: any cell except the [ ] window opens the
    // device selector, the window toggles the music view fullscreen.
    app.is_loading = false;
    handle_mouse(click_event(play_x + 2, playbar.y), &mut app);
    assert!(app.is_loading);
    // The device selector route is pushed by the backend asynchronously.
    app.pop_navigation_stack();
    let ctx = app.current_playback_context.as_ref().unwrap();
    let title = build_playbar_title(
      if ctx.is_playing { "Playing" } else { "Paused" },
      &ctx.device.name,
      crate::tui::layout::playbar_title_max_width(playbar.width, app.processes_suspended),
    );
    // The [ ] button is three cells: any of them toggles the music view.
    let glyph_right = playbar.x + 1 + title.width() as u16;
    for cell in [glyph_right - 1, glyph_right - 2, glyph_right - 3] {
      handle_mouse(click_event(cell, playbar.y), &mut app);
      assert_eq!(app.get_current_route().id, crate::app::RouteId::MusicView);
      handle_mouse(click_event(cell, playbar.y), &mut app);
      assert_ne!(app.get_current_route().id, crate::app::RouteId::MusicView);
    }
    // One cell before the button opens the device selector instead.
    app.is_loading = false;
    handle_mouse(click_event(glyph_right - 4, playbar.y), &mut app);
    assert!(app.is_loading);
  }

  #[test]
  fn playlist_filter_click_maps_to_correct_track() {
    // When the in-playlist search filter is active, clicking a displayed row
    // must set selected_index to the ORIGINAL track index, not the display row.
    let mut app = track_table_app(6);
    app.track_table.context = Some(TrackTableContext::MyPlaylists);
    // Rename tracks so the filter picks a non-contiguous subset.
    // Only tracks 2 and 4 contain "x" → filter "x" shows 2 rows.
    app.track_table.tracks[0].name = "one".to_string();
    app.track_table.tracks[1].name = "two".to_string();
    app.track_table.tracks[2].name = "xenon".to_string();
    app.track_table.tracks[3].name = "three".to_string();
    app.track_table.tracks[4].name = "x-ray".to_string();
    app.track_table.tracks[5].name = "five".to_string();

    // Activate the filter: only tracks 2,4 match "x".
    app.playlist_filter = Some("x".to_string());
    assert!(app.playlist_search_active());
    // Filtered display: row 0 = track 2 (xenon), row 1 = track 4 (x-ray).
    // chunk.y=6, first data row is chunk.y+2=8; display row 0 is y=8.
    handle_mouse(click_event(150, 8), &mut app);
    assert_eq!(app.track_table.selected_index, 2);
    // After click the filter is cleared (to let Enter play the song), so
    // re-activate it for the second click.
    app.playlist_filter = Some("x".to_string());
    // Click display row 1 → should select track 4 (x-ray).
    handle_mouse(click_event(150, 9), &mut app);
    assert_eq!(app.track_table.selected_index, 4);
  }

  #[test]
  fn second_playlist_search_after_scroll_clicks_filtered_track() {
    // Regression: after 1st search scrolls deep into a large playlist, a 2nd
    // search with few matches must clamp scroll_offset to display_count so row 0
    // is still clickable.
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
    let rects = crate::tui::music_view::music_view_rects(&app, Rect::new(0, 0, 200, 50));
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
      crate::app::RouteId::MusicView,
      crate::app::ActiveBlock::MusicView,
    );
    assert_eq!(app.get_current_route().id, crate::app::RouteId::MusicView);
    handle_app(Key::Esc, &mut app);
    // ESC pops the overlay, restoring the exact route (and active block)
    // that was on top before the tab view opened — not a black Empty state.
    assert_eq!(app.get_current_route().id, crate::app::RouteId::TrackTable);
    assert_eq!(app.get_current_route().active_block, before);
    assert_ne!(
      app.get_current_route().active_block,
      crate::app::ActiveBlock::Empty
    );
  }

  #[test]
  fn collapsed_library_toggle_and_playlist_reentry_work() {
    let (tx, rx) = std::sync::mpsc::channel();
    let mut app = playback_app();
    app.io_tx = Some(tx);
    app.playlists = Some(mock_playlist_page(2));
    // Expand → click Library≡ right side (x=10, y=7) collapses sidebar.
    handle_mouse(click_event(10, 7), &mut app);
    assert!(app.sidebar_minimized);
    // Collapsed → click ≡ button (x=1, y=7) expands sidebar.
    handle_mouse(click_event(1, 7), &mut app);
    assert!(!app.sidebar_minimized);

    // Collapse again, open playlist 0, navigate to Artist, then click playlist 0
    // in the collapsed sidebar — must dispatch GetPlaylistItems to go back.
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

    // Hovering inside the top 3-row paste box must NOT highlight list rows.
    handle_mouse(moved_event(right.x + 2, right.y + 1), &mut app);
    assert_eq!(app.hovered_list_index, None);

    // First item in the bottom list starts at right.y + paste_h(3) + border(1).
    handle_mouse(moved_event(right.x + 2, right.y + 4), &mut app);
    assert_eq!(app.hovered_list_index, Some(0));
    handle_mouse(moved_event(right.x + 2, right.y + 5), &mut app);
    assert_eq!(app.hovered_list_index, Some(1));
  }

  #[test]
  fn artist_hover_maps_below_header_and_tabs() {
    let mut app = playback_app();
    app.user_config.behavior.enable_animations = true;
    app.artist = Some(crate::app::Artist {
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

    // Hovering inside the top artist header must NOT highlight tracks.
    handle_mouse(moved_event(right.x + 2, right.y + 2), &mut app);
    assert_eq!(app.hovered_list_index, None);

    // First track row in the bottom table is list_rect.y + 2 (border + header).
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
    // Click the second visible playlist row in cover mode (row_step = 3).
    handle_mouse(click_event(pl_sec.x + 2, pl_sec.y + 1 + 3), &mut app);
    assert_eq!(app.selected_playlist_index, Some(11));
    assert_eq!(app.playlist_scroll_offset, 10);
  }

  #[test]
  fn playlist_search_click_in_cover_mode_with_has_more_maps_matched_track() {
    let mut app = track_table_app(10);
    app.user_config.behavior.experimental_playlist_covers = true;
    app.track_table.context = Some(TrackTableContext::MyPlaylists);
    // Force has_more = true (total > loaded).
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
    let body_rows = right.height.saturating_sub(2).saturating_sub(header_off + 1);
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
    app.size = Rect::new(0, 0, 120, 50);
    app.set_current_route_state(Some(ActiveBlock::HelpMenu), None);
    let settings = crate::tui::layout::help_full_rect(Rect::new(0, 0, 120, 50));
    // Row 4 ("Experimental: Song covers") sits under Appearance.
    assert!(!app.user_config.behavior.experimental_playlist_covers);
    handle_mouse(click_event(settings.x + 4, settings.y + 1 + 4), &mut app);
    assert!(app.user_config.behavior.experimental_playlist_covers);
    // Row 43 ("Clear cache") sits at y = settings.y + 1 + 43 = 46,
    // which is inside the playbar Y range (44..50).
    let y_row43 = settings.y + 1 + 43;
    let (_, playbar, _) = main_layout(&app).unwrap();
    assert!(y_row43 >= playbar.y);
    handle_mouse(click_event(settings.x + 4, y_row43), &mut app);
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
      let body_rows = right.height.saturating_sub(2).saturating_sub(header_off + 1);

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
    // Track 1 fuzzy-matches "wat" ("w_a_t") without being a substring.
    // Track 3 is an exact substring match ("water").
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

    // Display row 0 = track 1 (fuzzy), display row 1 = track 3 ("water").
    handle_mouse(click_event(right.x + 12, row_start + 1), &mut app);
    assert_eq!(app.track_table.selected_index, 3);
  }
}
