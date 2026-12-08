use super::*;

pub(super) fn handle_playbar_click(x: u16, y: u16, playbar: Rect, app: &mut App) {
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
  let has_track = app
    .current_playback_context
    .as_ref()
    .and_then(|c| c.item.as_ref())
    .is_some();
  if !has_track {
    if app.playback_known && app.saved_last_track.is_some() {
      let rect = crate::tui::layout::playbar_resume_rect(playbar);
      if y == rect.y && x >= rect.x && x < rect.x + rect.width {
        app.resume_last_listening();
      }
    }
    return;
  }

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
      let bar_x = volume_rect.x + VOLUME_LABEL_LEN;
      let percent = if x >= bar_x + VOLUME_BAR_LEN.saturating_sub(1) {
        100
      } else {
        (((x as i32 - bar_x as i32) * 100) / VOLUME_BAR_LEN as i32).clamp(0, 100)
      };
      app.volume_preview = Some(percent as u8);
      app.dispatch(IoEvent::ChangeVolume(percent as u8));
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

  if y == song_row.y {
    if let Some(uri) = app.playing_track_uri() {
      if !app.is_in_any_playlist(&uri) && x == song_row.x {
        app.open_add_to_playlist_for_uri(uri);
        return;
      }
    }
  }
  // Liked heart right after the prefix (tracks only): toggles save on the now-playing track.
  if y == song_row.y {
    let heart_x = song_row.x + 2;
    if x >= heart_x && x < heart_x + PLAYBAR_HEART_WIDTH {
      if let Some(id) = app.now_playing_track_id() {
        app.dispatch(IoEvent::ToggleSaveTrack(id));
        return;
      }
    }
  }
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

  if app.user_config.terminal.progress_seek {
    if let Some(bar) = playbar_progress_rect(playbar) {
      if y == bar.y && x >= bar.x - PLAYBAR_TIME_LEN && x < bar.x + bar.width && duration_ms > 0 {
        let clamped_x = x.clamp(bar.x, bar.x + bar.width - 1);
        let fraction = (clamped_x - bar.x) as f32 / bar.width as f32;
        let position_ms = if clamped_x == bar.x + bar.width - 1 {
          duration_ms
        } else {
          (duration_ms as f32 * fraction) as u32
        };
        app.scrubbing_playbar = true;
        // Preview immediately on press; commit the single Seek on Up so dragging never triggers a 1ms...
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
