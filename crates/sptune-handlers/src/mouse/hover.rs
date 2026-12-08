use super::*;

pub(super) fn handle_hover(x: u16, y: u16, app: &mut App) {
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
  if x >= left.x && x < left.x + left.width {
    app.hovered_list_index = None;
    if app.show_library && app.show_playlists {
      let (lib_sec, _sep, pl_sec) = layout::sidebar_combined_split(app, left);
      if y == lib_sec.y || y == pl_sec.y {
        app.hovered_library_index = None;
        app.hovered_playlist_index = None;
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
        let step =
          if app.user_config.behavior.experimental_playlist_covers && !app.sidebar_minimized {
            3
          } else {
            1
          };
        let pl_list_sec = Rect::new(
          pl_sec.x,
          pl_sec.y + 1,
          pl_sec.width,
          pl_sec.height.saturating_sub(1),
        );
        if let Some(idx) =
          combined_sidebar_row_index_offset(y, pl_list_sec, count, app.playlist_scroll_offset, step)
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
      let offset = app
        .playlist_scroll_offset
        .min(count.saturating_sub(viewport));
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
  app.hovered_library_index = None;
  app.hovered_playlist_index = None;
  if x < right.x || x >= right.x + right.width || y < right.y || y >= right.y + right.height {
    app.hovered_list_index = None;
    return;
  }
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
      let (header_off, row_step, viewport) = sptune_tui::layout::table_row_metrics(inner_h, covers);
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
