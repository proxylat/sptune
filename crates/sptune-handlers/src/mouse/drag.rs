use super::*;

pub(super) fn handle_music_view_drag_down(x: u16, y: u16, app: &App) -> bool {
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

pub(super) fn handle_music_view_drag(x: u16, y: u16, app: &mut App) -> bool {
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

pub(super) fn handle_scrollbar_down(x: u16, y: u16, app: &mut App) -> bool {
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
  if app.get_current_route().id == RouteId::Search {
    let (_, list_rect) = search_layout_parts(app, right);
    return arm_scrollbar(x, y, app, block, list_rect);
  }
  arm_scrollbar(x, y, app, block, right)
}

pub(super) fn arm_scrollbar(x: u16, y: u16, app: &mut App, block: ActiveBlock, rect: Rect) -> bool {
  let Some(scroll) = crate::tui::layout::list_scroll(app, block, rect) else {
    return false;
  };
  if x != rect.x + rect.width - 2 || scroll.count <= scroll.viewport || rect.height <= 2 {
    return false;
  }
  app.set_current_route_state(Some(block), None);
  let thumb_offset = scroll.thumb_offset();
  let (top, thumb_top, thumb_len) =
    thumb_geometry(rect, scroll.count, scroll.viewport, thumb_offset);
  let thumb_top = top + thumb_top;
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

pub(super) fn handle_scrollbar_drag(y: u16, app: &mut App) {
  let drag = SCROLLBAR_DRAG.with(|d| d.borrow().clone());
  let Some(drag) = drag else {
    return;
  };
  let track_h = drag.right.height.saturating_sub(2) as usize;
  let max_offset = drag.count - drag.viewport;
  let (_, thumb_len) =
    crate::tui::layout::scrollbar_geometry(track_h, drag.count, drag.viewport, 0);
  let travel = track_h - thumb_len;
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

pub(super) fn handle_sidebar_drag_down(x: u16, y: u16, app: &mut App) -> bool {
  if !app.user_config.behavior.enable_animations {
    return false;
  }
  let Some((routes, _, _)) = main_layout(app) else {
    return false;
  };
  let handle = layout::sidebar_handle_rect(app, routes);
  let (left, _) = layout::sidebar_content_split(app, routes);
  if app.sidebar_minimized {
    if x <= handle.x {
      return false;
    }
  } else if app.show_library && (y == left.y || y == left.y + 1) {
    return false;
  }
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

pub(super) fn handle_sidebar_drag(x: u16, app: &mut App) -> bool {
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
  if new_w <= 10 {
    if !app.sidebar_minimized {
      app.sidebar_minimized = true;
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

pub(super) fn handle_library_drag_down(x: u16, y: u16, app: &mut App) -> bool {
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

pub(super) fn handle_library_drag(y: u16, app: &mut App) -> bool {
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

pub(super) fn thumb_geometry(
  right: Rect,
  count: usize,
  viewport: usize,
  offset: usize,
) -> (u16, u16, u16) {
  let track_h = right.height.saturating_sub(2) as usize;
  let (thumb_top, thumb_len) =
    crate::tui::layout::scrollbar_geometry(track_h, count, viewport, offset);
  (right.y + 1, thumb_top as u16, thumb_len as u16)
}
