use super::*;

pub(super) fn handle_confirm_remove_dialog_click(x: u16, y: u16, app: &mut App) -> bool {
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

pub(super) fn handle_confirm_remove_hover(x: u16, y: u16, app: &mut App) -> bool {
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

pub(super) fn handle_add_to_playlist_dialog_click(x: u16, y: u16, app: &mut App) -> bool {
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
    return true;
  }
  if idx == items {
    app.playlist_picker_index = idx;
    app.naming_playlist = true;
    app.new_playlist_name.clear();
    return true;
  }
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
  let track = app.pending_track.take();
  if let Some(playlist_id) = playlist_id {
    app.optimistic_add_track_to_playlist(&playlist_id, &uri, track.as_ref());
    app.dispatch(IoEvent::AddTrackToPlaylist(
      uri,
      playlist_id,
      track.map(Box::new),
    ));
  }
  true
}

/// Consumes mouse moves over the add-to-playlist dialog so the background
/// doesn't react. The picker highlight stays static on purpose: selection is
/// click/keyboard-only, never hover.
pub(super) fn handle_add_to_playlist_hover(_x: u16, _y: u16, app: &mut App) -> bool {
  matches!(
    app.get_current_route().active_block,
    ActiveBlock::Dialog(DialogContext::AddToPlaylist)
  )
}

pub(super) fn handle_add_to_playlist_scroll(up: bool, app: &mut App) -> bool {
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

pub(super) fn handle_device_list_click(x: u16, y: u16, app: &mut App) -> bool {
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
