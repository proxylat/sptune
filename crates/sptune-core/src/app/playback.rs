use super::*;

impl App {
  /// Record a manual playback command so in-flight 5s polls are discarded and
  /// the next automatic poll waits for Spotify's eventual consistency to settle.
  pub fn note_playback_command(&mut self) {
    self.playback_cmd_epoch = self.playback_cmd_epoch.wrapping_add(1);
    self.last_playback_cmd_at = Some(Instant::now());
    self.instant_since_last_current_playback_poll = Instant::now();
  }

  fn apply_seek(&mut self, seek_ms: u32) {
    let duration_ms = match &self.current_playback_context {
      Some(CurrentPlaybackContext {
        item: Some(item), ..
      }) => match item {
        PlayableItem::Track(track) => track.duration.num_milliseconds() as u128,
        PlayableItem::Episode(episode) => episode.duration.num_milliseconds() as u128,
        _ => 0,
      },
      _ => return,
    };

    let event = if (seek_ms as u128) <= duration_ms {
      self.seek_pending = self.seek_pending.saturating_add(1);
      self.song_progress_ms = seek_ms as u128;
      if let Some(ctx) = self.current_playback_context.as_mut() {
        ctx.progress = Some(chrono::TimeDelta::milliseconds(seek_ms as i64));
      }
      self.instant_since_last_current_playback_poll = Instant::now();
      self.track_end_polls = 0;
      IoEvent::Seek(seek_ms)
    } else {
      IoEvent::NextTrack
    };

    self.dispatch(event);
  }

  /// Preview the seek position immediately and dispatch the seek right away;
  /// `seek_ms` is cleared once the final in-flight seek settles.
  pub fn seek_to(&mut self, seek_ms: u32) {
    self.note_playback_command();
    self.seek_ms = Some(seek_ms as u128);
    self.apply_seek(seek_ms);
  }

  /// Preview a scrub position without dispatching (used while dragging);
  /// the draw code renders `seek_ms` live.
  pub fn preview_seek(&mut self, seek_ms: u32) {
    self.seek_ms = Some(seek_ms as u128);
  }

  /// Optimistically show a clicked track in the playbar right away so the UI
  /// doesn't wait for the Spotify start-playback + GET /me/player round-trip.
  pub fn play_track_optimistic(&mut self, track: FullTrack) {
    self.note_playback_command();
    if let Some(ctx) = self.current_playback_context.as_mut() {
      ctx.item = Some(PlayableItem::Track(track));
      ctx.is_playing = true;
      ctx.progress = Some(chrono::TimeDelta::zero());
      self.song_progress_ms = 0;
      self.seek_ms = None;
      self.track_end_polls = 0;
      self.instant_since_last_current_playback_poll = Instant::now();
      self.ui_dirty = true;
      self.ensure_cover_art();
    }
  }

  pub(super) fn poll_current_playback(&mut self) {
    // WS loop owns state while live; terminal 403 Premium block halts all polls.
    if self.soloist_live || self.premium_required_blocked {
      return;
    }
    // Suppress automatic polls while a manual playback command is in flight or settling (2s window...
    if self.play_toggle_pending > 0
      || self.seek_pending > 0
      || self.scrubbing_playbar
      || self
        .last_playback_cmd_at
        .is_some_and(|t| t.elapsed() < std::time::Duration::from_secs(2))
    {
      return;
    }
    // Poll while playing at the user's cadence (settings, default 5s); while paused poll less ofte...
    let mut poll_interval_ms = if self.seek_ms.is_some()
      || !matches!(
        self.current_playback_context,
        Some(CurrentPlaybackContext {
          is_playing: false,
          ..
        })
      ) {
      self.user_config.behavior.playback_poll_secs.clamp(1, 30) as u128 * 1_000
    } else {
      15_000
    };

    let elapsed = self
      .instant_since_last_current_playback_poll
      .elapsed()
      .as_millis();

    let mut at_track_end = false;
    if let Some(overrun_ms) = self.playback_overrun_ms() {
      // Track's calculated end has passed: trigger an immediate refresh right after the boundary (15...
      if self.track_end_polls == 0 && overrun_ms >= 150 {
        poll_interval_ms = 0;
        at_track_end = true;
      } else if self.track_end_polls > 0 && self.track_end_polls <= 3 {
        poll_interval_ms = poll_interval_ms.min(350);
        at_track_end = true;
      }
    } else if let Some(remaining_ms) = self.playback_remaining_ms() {
      if remaining_ms < 10_000 {
        poll_interval_ms = poll_interval_ms.min(1_000);
      }
    }

    if !self.is_fetching_current_playback && elapsed >= poll_interval_ms {
      self.is_fetching_current_playback = true;
      if at_track_end {
        self.track_end_polls = self.track_end_polls.saturating_add(1);
      }
      self.dispatch(IoEvent::GetCurrentPlayback);
    }
  }

  /// Milliseconds past the current item's duration while playing, or None if
  /// not playing / still before track end.
  fn playback_overrun_ms(&self) -> Option<u128> {
    let context = self.current_playback_context.as_ref()?;
    if !context.is_playing {
      return None;
    }
    let item = context.item.as_ref()?;
    let progress = context.progress.as_ref()?;
    let duration_ms: u128 = match item {
      PlayableItem::Track(track) => track.duration.num_milliseconds() as u128,
      PlayableItem::Episode(episode) => episode.duration.num_milliseconds() as u128,
      _ => return None,
    };
    if duration_ms == 0 {
      return None;
    }
    let pos = progress.num_milliseconds().max(0) as u128
      + self
        .instant_since_last_current_playback_poll
        .elapsed()
        .as_millis();
    (pos >= duration_ms).then(|| pos - duration_ms)
  }

  /// Milliseconds left in the current item, or None when unknown (no
  /// context/item/progress/duration). Live progress advances between polls,
  /// so elapsed time since the last poll is added while playing.
  fn playback_remaining_ms(&self) -> Option<u128> {
    let context = self.current_playback_context.as_ref()?;
    let item = context.item.as_ref()?;
    let progress = context.progress.as_ref()?;
    let duration_ms: u128 = match item {
      PlayableItem::Track(track) => track.duration.num_milliseconds() as u128,
      PlayableItem::Episode(episode) => episode.duration.num_milliseconds() as u128,
      _ => return None,
    };
    let elapsed = if context.is_playing {
      self
        .instant_since_last_current_playback_poll
        .elapsed()
        .as_millis()
    } else {
      0
    };
    Some(duration_ms.saturating_sub(progress.num_milliseconds() as u128 + elapsed))
  }

  pub fn ensure_cover_art_url(&mut self, item_id: String, url: String) {
    if let Some((id, u)) = self.prepare_cover_art_url(item_id, url) {
      self.dispatch(IoEvent::GetCoverArt(id, u));
    }
  }

  /// Populate cover art from disk cache synchronously when available, or mark
  /// the item as fetching and return `(item_id, url)` for background download.
  pub fn prepare_cover_art_url(
    &mut self,
    item_id: String,
    url: String,
  ) -> Option<(String, String)> {
    let is_artist = item_id.starts_with("artist:");
    if is_artist {
      if self
        .artist_cover
        .as_ref()
        .is_some_and(|(id, _)| id == &item_id)
        || self.artist_cover_fetching.as_deref() == Some(item_id.as_str())
      {
        return None;
      }
      if let Some(img) = crate::cover_art::load_cached(&url) {
        self.artist_cover = Some((item_id, img));
        self.ui_dirty = true;
        return None;
      }
      self.artist_cover_fetching = Some(item_id.clone());
    } else {
      if self
        .cover_art
        .as_ref()
        .is_some_and(|(id, _)| id == &item_id)
        || self.cover_art_fetching.as_deref() == Some(item_id.as_str())
      {
        return None;
      }
      if let Some(img) = crate::cover_art::load_cached(&url) {
        self.cover_dominant_rgb = Some(crate::cover_art::extract_dominant_rgb(&img));
        self.cover_art = Some((item_id, img));
        self.ui_dirty = true;
        return None;
      }
      self.cover_art_fetching = Some(item_id.clone());
    }
    Some((item_id, url))
  }

  pub fn prepare_cover_art(&mut self) -> Option<(String, String)> {
    let (item_id, url) = crate::cover_art::now_playing(
      self
        .current_playback_context
        .as_ref()
        .and_then(|c| c.item.as_ref()),
    )?;
    self.prepare_cover_art_url(item_id, url)
  }

  pub fn ensure_cover_art(&mut self) {
    if let Some((item_id, url)) = self.prepare_cover_art() {
      self.dispatch(IoEvent::GetCoverArt(item_id, url));
    }
  }

  pub fn seek_forwards(&mut self) {
    if let Some(CurrentPlaybackContext {
      item: Some(item), ..
    }) = &self.current_playback_context
    {
      let duration_ms: u128 = match item {
        PlayableItem::Track(track) => track.duration.num_milliseconds() as u128,
        PlayableItem::Episode(episode) => episode.duration.num_milliseconds() as u128,
        _ => 0,
      };

      let old_progress = match self.seek_ms {
        Some(seek_ms) => seek_ms,
        None => self.song_progress_ms,
      };

      let new_progress = min(
        old_progress + self.user_config.behavior.seek_milliseconds as u128,
        duration_ms,
      );

      self.seek_to(new_progress as u32);
    }
  }

  pub fn seek_backwards(&mut self) {
    let old_progress = match self.seek_ms {
      Some(seek_ms) => seek_ms,
      None => self.song_progress_ms,
    };
    let new_progress =
      (old_progress as u32).saturating_sub(self.user_config.behavior.seek_milliseconds);
    self.seek_to(new_progress);
  }

  pub fn increase_volume(&mut self) {
    if let Some(volume_percent) = self
      .current_playback_context
      .as_ref()
      .map(|c| c.device.volume_percent.unwrap_or(0) as u8)
    {
      let current_volume = self.volume_preview.unwrap_or(volume_percent);
      let next_volume = min(
        current_volume + self.user_config.behavior.volume_increment,
        100,
      );

      if next_volume != current_volume {
        self.volume_preview = Some(next_volume);
        self.dispatch(IoEvent::ChangeVolume(next_volume));
      }
    }
  }

  pub fn decrease_volume(&mut self) {
    if let Some(volume_percent) = self
      .current_playback_context
      .as_ref()
      .map(|c| c.device.volume_percent.unwrap_or(0) as i8)
    {
      let current_volume = self
        .volume_preview
        .map(|v| v as i8)
        .unwrap_or(volume_percent);
      let next_volume = max(
        current_volume - self.user_config.behavior.volume_increment as i8,
        0,
      );

      if next_volume != current_volume {
        self.volume_preview = Some(next_volume as u8);
        self.dispatch(IoEvent::ChangeVolume(next_volume as u8));
      }
    }
  }

  pub fn toggle_playback(&mut self) {
    let is_playing = matches!(
      self.current_playback_context,
      Some(CurrentPlaybackContext {
        is_playing: true,
        ..
      })
    );
    let target_playing = !is_playing;
    self.note_playback_command();
    // Freeze displayed progress into ctx.progress before flipping is_playing so pausing never jump...
    if let Some(context) = self.current_playback_context.as_mut() {
      context.progress = Some(chrono::TimeDelta::milliseconds(
        self.song_progress_ms as i64,
      ));
      context.is_playing = target_playing;
    }
    self.play_toggle_gen = self.play_toggle_gen.wrapping_add(1);
    self.play_toggle_pending = self.play_toggle_pending.saturating_add(1);
    emit_program_status(
      target_playing,
      &now_playing_title(self.current_playback_context.as_ref()),
    );
    self.dispatch(IoEvent::SetPlaybackState(
      target_playing,
      self.play_toggle_gen,
    ));
  }

  pub fn previous_track(&mut self) {
    self.note_playback_command();
    if self.song_progress_ms >= 3_000 {
      self.seek_to(0);
    } else {
      self.dispatch(IoEvent::PreviousTrack);
    }
  }

  pub fn shuffle(&mut self) {
    if let Some(live) = &mut self.current_playback_context {
      let was_shuffle = live.shuffle_state;
      live.shuffle_state = !was_shuffle;
      self.dispatch(IoEvent::Shuffle(was_shuffle));
    }
  }

  pub fn playing_track_uri(&self) -> Option<String> {
    match &self.current_playback_context.as_ref()?.item {
      Some(PlayableItem::Track(t)) => t.id.as_ref().map(|id| id.uri()),
      _ => None,
    }
  }

  /// Full uri of the now-playing track, if a track (not an episode) is playing.
  pub fn now_playing_track_id(&self) -> Option<String> {
    match self.current_playback_context.as_ref()?.item.as_ref()? {
      PlayableItem::Track(t) => t.id.as_ref().map(|id| id.to_string()),
      _ => None,
    }
  }

  /// Refresh all Music View data (cover art, lyrics, credits, queue) on view
  /// open or when the playing track changes while Music View is open.
  pub fn refresh_music_view_data(&mut self) {
    self.lyrics = None;
    self.lyrics_scroll_offset = 0;
    self.track_credits = None;
    self.now_playing_album_meta = None;
    self.queue_next = None;
    self.get_panel_data();
  }

  pub fn get_panel_data(&mut self) {
    // Dispatch cover art first so it never queues behind lyrics/credits/queue.
    self.ensure_cover_art();
    let (track_id, album_id) = match &self.current_playback_context {
      Some(CurrentPlaybackContext {
        item: Some(PlayableItem::Track(track)),
        ..
      }) => (
        track.id.as_ref().map(|id| id.id().to_string()),
        track.album.id.as_ref().map(|id| id.id().to_string()),
      ),
      _ => (None, None),
    };
    if let Some(id) = track_id {
      self.dispatch(IoEvent::GetLyrics);
      self.dispatch(IoEvent::GetTrackCredits(id));
    }
    if let Some(aid) = album_id {
      if self
        .now_playing_album_meta
        .as_ref()
        .is_none_or(|m| m.album_id != aid)
      {
        self.dispatch(IoEvent::GetNowPlayingAlbumMeta(aid));
      }
    }
    self.dispatch(IoEvent::GetQueue);
  }

  pub fn repeat(&mut self) {
    if let Some(live) = &mut self.current_playback_context {
      let prev = live.repeat_state;
      live.repeat_state = match prev {
        RepeatState::Off => RepeatState::Context,
        RepeatState::Context => RepeatState::Track,
        RepeatState::Track => RepeatState::Off,
      };
      self.repeat_pending = self.repeat_pending.saturating_add(1);
      // Optimistic flip so the icon paints on the next tick; backend skips superseded clicks so rapi...
      self.dispatch(IoEvent::Repeat(prev));
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn playback_remaining_ms_is_none_when_paused() {
    let app = App::default();
    assert_eq!(app.playback_remaining_ms(), None);
  }
}
