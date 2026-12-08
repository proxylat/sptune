use super::*;

pub(super) fn content_block_at(app: &App) -> Option<ActiveBlock> {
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

pub(super) fn scroll_bounds(app: &App) -> Option<(usize, usize)> {
  let block = app.get_current_route().active_block;
  crate::tui::layout::list_scroll(app, block, Rect::default()).map(|s| (s.index, s.count))
}

pub(super) fn main_layout(app: &App) -> Option<(Rect, Rect, Option<Rect>)> {
  let margin = get_main_layout_margin(app);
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

pub(super) fn dev_panel_rect(right: Rect) -> Rect {
  Layout::default()
    .direction(Direction::Horizontal)
    .constraints([Constraint::Percentage(75), Constraint::Percentage(25)])
    .split(right)[1]
}

pub(super) fn set_selected(app: &mut App, block: ActiveBlock, index: usize) {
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

pub(super) fn handle_content_click(x: u16, y: u16, chunk: Rect, app: &mut App) -> bool {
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
      // Clamp scroll_offset against `display_count` (not total `count`), so a 2nd search after scrol...
      let offset = app
        .track_table
        .scroll_offset
        .min(display_count.saturating_sub(eff_viewport));
      let row_start = chunk.y + 1 + header_off + 1;
      if y < row_start {
        return false;
      }
      let row = if covers {
        let body_rows = chunk
          .height
          .saturating_sub(2)
          .saturating_sub(header_off + 1);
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
        return false;
      }
      let index = filtered.as_ref().map_or(raw_index, |f| f[raw_index]);

      if raw_index < matched_len {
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
        // Clicking a track row while the in-playlist search is active must dismiss the filter so the s...
        app.playlist_filter = None;
        app.playlist_filter_idx = 0;
        app.playlist_filter_cursor_position = 0;
        app.set_current_route_state(Some(ActiveBlock::TrackTable), None);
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
      let total_rows = count + usize::from(app.recently_played_has_more());
      if let Some(index) = table_row_index(y, chunk, total_rows, app.recently_played.index) {
        let is_load_more = app.recently_played_has_more() && index == count;
        if is_load_more {
          app.load_more_recently_played();
        }
        app.recently_played.index = index;
        app.set_current_route_state(Some(ActiveBlock::RecentlyPlayed), None);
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
pub(super) fn search_layout_parts(
  app: &App,
  chunk: Rect,
) -> (Vec<(SearchResultBlock, Rect)>, Rect) {
  let expanded = app.search_results.selected_block.clone();
  let has_more = app.search_block_has_more(&expanded);
  let (_, tab_cells, list_rect) = layout::search_layout(chunk, expanded, has_more);
  (tab_cells, list_rect)
}

/// Count of items loaded for a search block and its selected index.
pub(super) fn search_block_state(app: &App, block: SearchResultBlock) -> (usize, usize) {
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

pub(super) fn set_search_selected(app: &mut App, block: SearchResultBlock, index: usize) {
  match block {
    SearchResultBlock::SongSearch => app.search_results.selected_tracks_index = Some(index),
    SearchResultBlock::ArtistSearch => app.search_results.selected_artists_index = Some(index),
    SearchResultBlock::AlbumSearch => app.search_results.selected_album_index = Some(index),
    SearchResultBlock::PlaylistSearch => app.search_results.selected_playlists_index = Some(index),
    SearchResultBlock::ShowSearch => app.search_results.selected_shows_index = Some(index),
    SearchResultBlock::Empty => {}
  }
}

pub(super) fn handle_search_click(x: u16, y: u16, chunk: Rect, app: &mut App) -> bool {
  let (tab_cells, list_rect) = search_layout_parts(app, chunk);

  // Tab click: expand (and lazily load) that block.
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
        set_search_selected(app, block.clone(), count);
        app.load_more_search_block(&block);
        app.search_results.selected_block = block;
        app.set_current_route_state(Some(ActiveBlock::SearchResultBlock), None);
        return false;
      }
      set_search_selected(app, block.clone(), index);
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
pub(super) fn handle_search_wheel(up: bool, app: &mut App) {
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
    let has_more = app.search_block_has_more(&block);
    if selected + 1 >= count + usize::from(has_more) {
      return;
    }
    set_search_selected(app, block.clone(), selected + 1);
  }
  app.search_results.selected_block = block;
  app.set_current_route_state(Some(ActiveBlock::SearchResultBlock), None);
}

pub(super) fn handle_artist_click(x: u16, y: u16, chunk: Rect, app: &mut App) -> bool {
  let (tab_bar, tab_cells, list_rect) = layout::artist_layout(chunk, ArtistBlock::Empty);
  if y == tab_bar.y {
    if let Some((tab, _)) = tab_cells
      .into_iter()
      .find(|(_, rect)| x >= rect.x && x < rect.x + rect.width)
    {
      app.artist_select_tab(tab);
      app.set_current_route_state(Some(ActiveBlock::ArtistBlock), None);
    }
    // Return false: a tab click only switches tabs.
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

pub(super) fn list_row_index(y: u16, chunk: Rect, count: usize, selected: usize) -> Option<usize> {
  if count == 0 || y < chunk.y + 1 || y >= chunk.y + chunk.height {
    return None;
  }
  let viewport = chunk.height.saturating_sub(2) as usize;
  // The drawn window is items[selected - viewport + 1 ..= selected] (ratatui keeps the selection...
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

pub(super) fn table_row_index_covers(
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

pub(super) fn table_row_index(y: u16, chunk: Rect, count: usize, selected: usize) -> Option<usize> {
  if count == 0 || y < chunk.y + 2 || y >= chunk.y + chunk.height {
    return None;
  }
  let visible = chunk.height.saturating_sub(3) as usize;
  // The drawn window is items[selected - visible + 1 ..= selected] (see draw_table), so clicks m...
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

pub(super) fn handle_table_header_click(x: u16, chunk: Rect, app: &mut App) {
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
    // Date Added is a pure local reordering of the loaded slice — a sort click never fetches.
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
    let mut app = search_app(10, 20);
    app.search_results.selected_tracks_index = Some(9);
    handle_search_wheel(false, &mut app);
    assert_eq!(app.search_results.selected_tracks_index, Some(10));
    handle_search_wheel(false, &mut app);
    assert_eq!(app.search_results.selected_tracks_index, Some(10));
  }

  #[test]
  fn search_wheel_down_clamps_at_last_result_without_more() {
    let mut app = search_app(9, 20);
    app.search_results.selected_tracks_index = Some(8);
    handle_search_wheel(false, &mut app);
    assert_eq!(app.search_results.selected_tracks_index, Some(8));
  }
}
