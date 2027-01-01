mod content;
mod dialogs;
mod drag;
mod hover;
mod playbar;
mod sidebar;

use content::*;
use dialogs::*;
use drag::*;
use hover::*;
use playbar::*;
use sidebar::*;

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
  pub(super) static SCROLLBAR_DRAG: std::cell::RefCell<Option<ScrollbarDrag>> = const { std::cell::RefCell::new(None) };
  pub(super) static PLAYBAR_DRAG: std::cell::RefCell<Option<PlaybarDrag>> = const { std::cell::RefCell::new(None) };
  pub(super) static SIDEBAR_DRAG: std::cell::RefCell<Option<SidebarDrag>> = const { std::cell::RefCell::new(None) };
  pub(super) static LIBRARY_DRAG: std::cell::RefCell<Option<SidebarDrag>> = const { std::cell::RefCell::new(None) };
}

#[derive(Clone)]
pub(super) struct ScrollbarDrag {
  right: Rect,
  block: ActiveBlock,
  count: usize,
  viewport: usize,
  grab_offset: usize,
}

#[derive(Clone, Copy)]
pub(super) enum MusicResizeAxis {
  Columns,
  Lyrics,
  Cover,
}

#[derive(Clone)]
pub(super) struct SidebarDrag {
  start_x: u16,
  start_width: u16,
}

#[derive(Clone)]
pub(super) struct PlaybarDrag {
  music: bool,
  bar_x: u16,
  bar_w: u16,
  duration_ms: u32,
  dragged: bool,
  pressed: u32,
}

pub fn handle_mouse(mouse: MouseEvent, app: &mut App) {
  if !app.user_config.behavior.enable_mouse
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
      // The device selector is a fullscreen route drawn over the main layout: sidebar/library/scroll...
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
        if handle_scrollbar_down(x, y, app) {
          return;
        }
      }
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
      // Commit music seek once on release (press only previews, so dragging never causes a 1ms audio...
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
  pub(super) static MUSIC_VIEW_DRAG: std::cell::RefCell<Option<MusicResizeAxis>> = const { std::cell::RefCell::new(None) };
}

// Returns true when the click landed on a row of a list (so a double-click can fire Enter on it).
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
      app.music_copied_until = Some(std::time::Instant::now() + std::time::Duration::from_secs(2));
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
      app.sidebar_latched_block = None;
      let search_box = search_box_rect(app, input_box);
      if x >= search_box.x && x < search_box.x + search_box.width {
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

  // The sidebar is auto-sized to its content by the drawer; clicks must be routed with that same...
  let (left, right) = layout::sidebar_content_split(app, routes);

  if x < left.x + left.width {
    handle_user_block_click(x, y, left, app)
  } else if app.dev_view && x >= dev_panel_rect(right).x {
    let panel = dev_panel_rect(right);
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

fn handle_settings_click(x: u16, y: u16, app: &mut App) {
  let area = Rect::new(0, 0, app.size.width, app.size.height);
  if app.help_show_shortcuts {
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

  const SHORTCUTS_ROW: usize = 43;
  if row == SHORTCUTS_ROW {
    app.help_show_shortcuts = true;
    app.help_scroll_offset = 0;
    app.help_menu_page = 0;
    let vh = app.size.height.saturating_sub(4).saturating_sub(3) as u32;
    app.help_menu_max_lines = vh.max(1);
    app.calculate_help_menu_offset();
    return;
  }
  const ROW_TO_TOGGLE: [Option<usize>; 46] = [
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
    Some(30), // 31 Pause when unfocused
    Some(31), // 32 Synced lyrics (LRCLIB)
    Some(32), // 33 External metadata (MB/Last.fm)
    None,     // 34 blank
    None,     // 35 ─ Spotify Desktop ─
    Some(18), // 36 Auto launch with sptune
    Some(19), // 37 Enable Chromium flags
    Some(20), // 38 Auto suspend child processes
    Some(21), // 39 Auto trim WorkingSet
    Some(22), // 40 Memory limit per child process
    None,     // 41 blank
    None,     // 42 ─ Navigation ─
    None,     // 43 Shortcuts →
    None,     // 44 blank
    Some(17), // 45 Clear cache
  ];
  if let Some(Some(toggle)) = ROW_TO_TOGGLE.get(row).copied() {
    app.toggle_setting(toggle);
  }
}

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
    ActiveBlock::Error => {
      if up {
        app.error_scroll_offset = app.error_scroll_offset.saturating_sub(2);
      } else {
        app.error_scroll_offset = app.error_scroll_offset.saturating_add(2);
      }
      return;
    }
    ActiveBlock::SelectDevice => return,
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
      scroll_view(
        up,
        &mut app.playlist_scroll_offset,
        scroll.count,
        scroll.viewport,
      );
    }
    return;
  }

  if let Some((index, count)) = scroll_bounds(app) {
    let at_top = index == 0;
    let at_bottom = count == 0 || index + 1 >= count;
    if (up && at_top) || (!up && at_bottom) {
      return;
    }
  }
  handle_app(if up { Key::Up } else { Key::Down }, app);
}

fn toggle_music_view(app: &mut App) {
  if app.get_current_route().id == RouteId::MusicView {
    app.pop_navigation_stack();
  } else {
    app.get_panel_data();
    app.push_navigation_stack(RouteId::MusicView, ActiveBlock::MusicView);
  }
}
