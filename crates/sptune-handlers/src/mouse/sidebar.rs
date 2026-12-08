use super::*;

pub(super) fn user_block_at(y: u16, chunk: Rect, app: &App) -> Option<ActiveBlock> {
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

pub(super) fn combined_sidebar_row_index_offset(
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

pub(super) fn combined_sidebar_row_index(
  y: u16,
  chunk: Rect,
  count: usize,
  selected: usize,
) -> Option<usize> {
  let viewport = chunk.height.saturating_sub(1) as usize;
  let offset = if selected >= viewport {
    selected - viewport + 1
  } else {
    0
  };
  combined_sidebar_row_index_offset(y, chunk, count, offset, 1)
}

pub(super) fn select_library_index(app: &mut App, index: usize) -> bool {
  app.library.selected_index = index;
  app.sidebar_latched_block = Some(ActiveBlock::Library);
  app.set_current_route_state(Some(ActiveBlock::Library), None);
  true
}

pub(super) fn handle_user_block_click(x: u16, y: u16, chunk: Rect, app: &mut App) -> bool {
  match (app.show_library, app.show_playlists) {
    (true, true) => {
      let (library, _sep, playlists) = layout::sidebar_combined_split(app, chunk);
      if y == library.y || (app.sidebar_minimized && y == chunk.y) {
        if app.sidebar_minimized {
          app.sidebar_minimized = false;
          return false;
        }
        if x < library.x + 3 {
          app.dispatch(IoEvent::RefreshUser);
          app.dispatch(IoEvent::RefreshSavedTracks);
          app.dispatch(IoEvent::RefreshSavedAlbums);
          return false;
        }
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
        let step =
          if app.user_config.behavior.experimental_playlist_covers && !app.sidebar_minimized {
            3
          } else {
            1
          };
        if let Some(index) =
          combined_sidebar_row_index_offset(y, playlists, count, app.playlist_scroll_offset, step)
        {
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
          let offset = app
            .playlist_scroll_offset
            .min(count.saturating_sub(viewport));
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
