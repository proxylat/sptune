use super::*;

/// Parse a context (spotify:album/artist/playlist/show:...) URI into a [`PlayContextId`].
pub(super) fn play_context_from_uri<'a>(uri: &'a str) -> Option<PlayContextId<'a>> {
  let id = match () {
    _ if uri.starts_with("spotify:album:") => PlayContextId::Album(AlbumId::from_uri(uri).ok()?),
    _ if uri.starts_with("spotify:artist:") => PlayContextId::Artist(ArtistId::from_uri(uri).ok()?),
    _ if uri.starts_with("spotify:playlist:") => {
      PlayContextId::Playlist(PlaylistId::from_uri(uri).ok()?)
    }
    _ if uri.starts_with("spotify:show:") => PlayContextId::Show(ShowId::from_uri(uri).ok()?),
    _ => return None,
  };
  Some(id)
}

/// Parse a track/episode URI into a [`PlayableId`].
pub(super) fn playable_from_uri<'a>(uri: &'a str) -> Option<PlayableId<'a>> {
  if uri.starts_with("spotify:track:") {
    Some(PlayableId::Track(TrackId::from_uri(uri).ok()?))
  } else if uri.starts_with("spotify:episode:") {
    Some(PlayableId::Episode(EpisodeId::from_uri(uri).ok()?))
  } else {
    None
  }
}
pub(super) fn item_uri(item: &rspotify::model::PlayableItem) -> Option<String> {
  match item {
    rspotify::model::PlayableItem::Track(t) => t.id.as_ref().map(|id| id.uri()),
    rspotify::model::PlayableItem::Episode(e) => Some(e.id.uri()),
    _ => None,
  }
}

pub(super) fn context_matches_uri(
  ctx: &rspotify::model::CurrentPlaybackContext,
  expected: &str,
) -> bool {
  ctx
    .item
    .as_ref()
    .and_then(item_uri)
    .is_some_and(|uri| uri == expected)
}

impl<'a> Network<'a> {
  pub(super) async fn get_devices(&mut self) {
    if let Ok(result) = self.spotify.device().await {
      if result.len() == 1 {
        let only_id = result[0].id.clone();
        {
          let mut app = self.app.lock().await;
          app.devices = Some(result);
          app.selected_device_index = Some(0);
        }
        if let Some(id) = only_id {
          let _ = self.spotify.transfer_playback(&id, Some(false)).await;
          self.client_config.device_id = Some(id);
        }
        return;
      }
      let mut app = self.app.lock().await;
      app.push_navigation_stack(RouteId::SelectedDevice, ActiveBlock::SelectDevice);
      if !result.is_empty() {
        app.devices = Some(result);
        app.selected_device_index = Some(0);
      }
    }
  }

  pub(super) async fn apply_playback_context(
    &mut self,
    mut c: rspotify::model::CurrentPlaybackContext,
  ) {
    let mut app = self.app.lock().await;
    if let Some(prev) = app.current_playback_context.as_ref() {
      if app.play_toggle_pending > 0 {
        c.is_playing = prev.is_playing;
      }
      if app.repeat_pending > 0 {
        c.repeat_state = prev.repeat_state;
      }
    }
    let was_playing = app
      .current_playback_context
      .as_ref()
      .is_some_and(|ctx| ctx.is_playing);
    let prev_id = app
      .current_playback_context
      .as_ref()
      .and_then(|ctx| ctx.item.as_ref())
      .and_then(item_uri);
    let next_id = c.item.as_ref().and_then(item_uri);
    let remaining_gt_2s = match (c.item.as_ref(), c.progress.as_ref()) {
      (Some(rspotify::model::PlayableItem::Track(t)), Some(p)) => {
        t.duration.num_milliseconds() - p.num_milliseconds() > 2_000
      }
      (Some(rspotify::model::PlayableItem::Episode(e)), Some(p)) => {
        e.duration.num_milliseconds() - p.num_milliseconds() > 2_000
      }
      _ => false,
    };
    if prev_id != next_id || remaining_gt_2s {
      app.track_end_polls = 0;
    }
    app.current_playback_context = Some(c.clone());
    if let Some(progress) = c.progress {
      app.song_progress_ms = progress.num_milliseconds().max(0) as u128;
    }
    if was_playing != c.is_playing {
      crate::app::emit_program_status(c.is_playing, &crate::app::now_playing_title(Some(&c)));
    }
    app.playback_known = true;
    app.instant_since_last_current_playback_poll = Instant::now();
    app.mark_dirty();
    let now_playing = c.item.as_ref().and_then(|item| match item {
      rspotify::model::PlayableItem::Track(t) => t.id.as_ref().map(|id| id.to_string()),
      _ => None,
    });
    if now_playing.as_deref() != self.last_heart_check.as_deref() {
      self.last_heart_check = now_playing.clone();
      app.ui_dirty = true;
      if let Some(id) = now_playing {
        app.dispatch(IoEvent::CurrentUserSavedTracksContains(vec![id]));
      }
    }
    if prev_id != next_id {
      app.track_meta = None;
      if app.user_config.behavior.enable_external_metadata {
        if let Some(rspotify::model::PlayableItem::Track(t)) = c.item.as_ref() {
          if let Some(key) = app.user_config.behavior.lastfm_api_key.clone() {
            let artist_name = t
              .artists
              .first()
              .map(|a| a.name.clone())
              .unwrap_or_default();
            let track_name = t.name.clone();
            let app_arc = Arc::clone(self.app);
            tokio::spawn(async move {
              if let Some(meta) =
                crate::metadata::fetch_track_meta(&artist_name, &track_name, Some(&key)).await
              {
                let mut app = app_arc.lock().await;
                app.track_meta = Some(meta);
                app.ui_dirty = true;
              }
            });
          }
        }
      }
      if let Some(uri) = next_id.as_ref() {
        let prev = app.last_notified_uri.replace(uri.clone());
        if prev.is_some()
          && prev.as_deref() != Some(uri.as_str())
          && app.desktop_notifications
          && c.is_playing
        {
          let (summary, body, icon) = match c.item.as_ref() {
            Some(rspotify::model::PlayableItem::Track(t)) => {
              let artists = t
                .artists
                .iter()
                .map(|a| a.name.as_str())
                .collect::<Vec<_>>()
                .join(", ");
              let icon = crate::cover_art::pick_url(&t.album.images).map(|u| {
                crate::cover_art::cache_file(&u)
                  .to_string_lossy()
                  .into_owned()
              });
              (
                t.name.clone(),
                format!("{artists} — {}", t.album.name),
                icon,
              )
            }
            Some(rspotify::model::PlayableItem::Episode(e)) => {
              let icon = crate::cover_art::pick_url(&e.images).map(|u| {
                crate::cover_art::cache_file(&u)
                  .to_string_lossy()
                  .into_owned()
              });
              (e.name.clone(), e.show.name.clone(), icon)
            }
            _ => (String::new(), String::new(), None),
          };
          if !summary.is_empty() {
            crate::platform::hooks::spawn_player_event_hook(
              app.user_config.behavior.player_event_hook.as_deref(),
              crate::platform::hooks::HookPayload {
                event: "track_change",
                track: summary.clone(),
                artist: body.clone(),
                album: String::new(),
              },
            );
            crate::platform::notifications::spawn_track_notification(summary, body, icon);
          }
        }
      }
      let pending_cover = if app.get_current_route().active_block == ActiveBlock::MusicView {
        app.refresh_music_view_data();
        None
      } else {
        app.lyrics = None;
        app.track_credits = None;
        app.now_playing_album_meta = None;
        app.queue_next = None;
        if app.get_current_route().id == RouteId::Queue {
          app.dispatch(IoEvent::GetQueue);
        }
        app.prepare_cover_art()
      };
      if let Some((cid, url)) = pending_cover {
        spawn_cover_fetch(Arc::clone(self.app), cid, url);
      }
    } else if let Some((cid, url)) = app.prepare_cover_art() {
      spawn_cover_fetch(Arc::clone(self.app), cid, url);
    }
  }

  pub(super) async fn get_current_playback(&mut self) {
    let epoch_before = self.app.lock().await.playback_cmd_epoch;
    let context = self
      .spotify
      .current_playback(
        None,
        Some([AdditionalType::Episode, AdditionalType::Track].iter()),
      )
      .await;

    let stale = {
      let app = self.app.lock().await;
      app.playback_cmd_epoch != epoch_before
        || app.play_toggle_pending > 0
        || app.seek_pending > 0
        || app.scrubbing_playbar
    };
    if !stale {
      match context {
        Ok(Some(c)) => {
          self.apply_playback_context(c).await;
        }
        Ok(None) => {
          let mut app = self.app.lock().await;
          app.playback_known = true;
          app.instant_since_last_current_playback_poll = Instant::now();
        }
        Err(e) => {
          self.handle_error(anyhow!(e)).await;
        }
      }
    }

    let mut app = self.app.lock().await;
    if !app.scrubbing_playbar && app.seek_pending == 0 {
      app.seek_ms.take();
    }
    app.is_fetching_current_playback = false;
  }

  /// Resolve an active device id without user interaction.
  /// Order: cached config → current playback context → cached device list → live device list (active or first).
  /// Persists the chosen id so subsequent calls succeed synchronously.
  pub(super) async fn effective_device_id(&mut self) -> Option<String> {
    if let Some(id) = self.client_config.device_id.clone() {
      return Some(id);
    }
    let from_app = {
      let app = self.app.lock().await;
      if let Some(id) = app
        .current_playback_context
        .as_ref()
        .and_then(|c| c.device.id.clone())
      {
        Some(id)
      } else if let Some(devs) = app.devices.as_ref() {
        devs.iter().find_map(|d| d.id.clone())
      } else {
        None
      }
    };
    if let Some(id) = from_app {
      let _ = self.client_config.set_device_id(id.clone());
      return Some(id);
    }
    let soloist_name = self.app.try_lock().ok().and_then(|a| {
      a.user_config
        .soloist
        .enabled
        .then(|| a.user_config.soloist.device_name.clone())
    });
    if let Ok(devs) = self.spotify.device().await {
      let picked = devs
        .iter()
        .find(|d| d.is_active)
        .or_else(|| {
          soloist_name
            .as_deref()
            .and_then(|n| devs.iter().find(|d| d.name.eq_ignore_ascii_case(n)))
        })
        .or(devs.first())
        .and_then(|d| d.id.clone());
      if let Some(ref id) = picked {
        let _ = self.client_config.set_device_id(id.clone());
        if let Ok(mut app) = self.app.try_lock() {
          app.devices = Some(devs);
        }
      } else if let Ok(mut app) = self.app.try_lock() {
        app.devices = Some(devs);
      }
      return picked;
    }
    None
  }

  pub(super) async fn start_playback(
    &mut self,
    context_uri: Option<String>,
    uris: Option<Vec<String>>,
    offset: Option<usize>,
  ) {
    let (uris, context_uri) = if context_uri.is_some() {
      (None, context_uri)
    } else if uris.is_some() {
      (uris, None)
    } else {
      (None, None)
    };

    let expected_uri = uris
      .as_ref()
      .and_then(|list| list.get(offset.unwrap_or(0)).cloned());
    let offset = offset.map(|o| Offset::Position(ChronoDuration::milliseconds(o as i64)));

    let Some(device_id) = self.effective_device_id().await else {
      self
        .handle_error(anyhow!(
          "No device available — open Spotify on a device and retry (press `d` to select)"
        ))
        .await;
      self.get_devices().await;
      return;
    };

    let is_resume = context_uri.is_none() && uris.is_none();
    let result = if let Some(context_uri) = context_uri {
      match play_context_from_uri(&context_uri) {
        Some(cid) => self
          .spotify
          .start_context_playback(cid, Some(&device_id), offset, None)
          .await
          .map_err(|e| anyhow!(e)),
        None => Err(anyhow!("Invalid context uri")),
      }
    } else if let Some(uris) = uris {
      self
        .spotify
        .start_uris_playback(
          uris.iter().filter_map(|u| playable_from_uri(u)),
          Some(&device_id),
          offset,
          None,
        )
        .await
        .map_err(|e| anyhow!(e))
    } else {
      self
        .spotify
        .resume_playback(Some(&device_id), None)
        .await
        .map_err(|e| anyhow!(e))
    };

    match result {
      Ok(()) => {
        if !is_resume {
          {
            let mut app = self.app.lock().await;
            app.song_progress_ms = 0;
          }
          self.reconcile_started_track(expected_uri.as_deref()).await;
        }
      }
      Err(e) => {
        self.handle_error(e).await;
      }
    }
  }

  pub(super) async fn start_playback_at(
    &mut self,
    context_uri: Option<String>,
    track_uri: Option<String>,
  ) {
    let (Some(context_uri), Some(track_uri)) = (context_uri, track_uri) else {
      self
        .handle_error(anyhow!("Missing context or track uri"))
        .await;
      return;
    };
    let Some(device_id) = self.effective_device_id().await else {
      self
        .handle_error(anyhow!(
          "No device available — open Spotify on a device and retry (press `d` to select)"
        ))
        .await;
      self.get_devices().await;
      return;
    };
    let expected_uri = track_uri.clone();
    let mut result = match play_context_from_uri(&context_uri) {
      Some(cid) => self
        .spotify
        .start_context_playback(
          cid,
          Some(&device_id),
          Some(Offset::Uri(track_uri.clone())),
          None,
        )
        .await
        .map_err(|e| anyhow!(e)),
      None => Err(anyhow!("Invalid context uri")),
    };

    if let Err(ref e) = result {
      let msg = e.to_string();
      if msg.contains("404") || msg.contains("Not Found") {
        self.client_config.device_id = None;
        self.get_devices().await;
        let retry_device = self.effective_device_id().await;
        if let Some(cid) = play_context_from_uri(&context_uri) {
          result = self
            .spotify
            .start_context_playback(
              cid,
              retry_device.as_deref(),
              Some(Offset::Uri(track_uri.clone())),
              None,
            )
            .await
            .map_err(|err| anyhow!(err));
        }
        if let Err(ref e2) = result {
          let m2 = e2.to_string();
          if m2.contains("404") || m2.contains("Not Found") {
            if let Some(pid) = playable_from_uri(&track_uri) {
              result = self
                .spotify
                .start_uris_playback(vec![pid], retry_device.as_deref(), None, None)
                .await
                .map_err(|err| anyhow!(err));
            }
          }
        }
      }
    }

    match result {
      Ok(()) => {
        {
          let mut app = self.app.lock().await;
          app.song_progress_ms = 0;
        }
        self.reconcile_started_track(Some(&expected_uri)).await;
      }
      Err(e) => {
        self.handle_error(e).await;
      }
    }
  }

  /// Spotify's GET /me/player is eventually consistent right after PUT /play.
  /// Poll briefly until the started track appears instead of overwriting our
  /// optimistic playbar with the old track and waiting 5s for the next poll.
  pub(super) async fn reconcile_started_track(&mut self, expected_uri: Option<&str>) {
    if self.app.lock().await.soloist_live {
      return;
    }
    let delays_ms = [75u64, 150, 250, 350];
    for (idx, delay) in delays_ms.iter().enumerate() {
      tokio::time::sleep(Duration::from_millis(*delay)).await;
      if let Ok(Some(ctx)) = self
        .spotify
        .current_playback(
          None,
          Some([AdditionalType::Episode, AdditionalType::Track].iter()),
        )
        .await
      {
        let matched = match expected_uri {
          Some(uri) => context_matches_uri(&ctx, uri),
          None => ctx.progress.is_some_and(|p| p.num_milliseconds() < 5_000),
        };
        if matched || idx + 1 == delays_ms.len() {
          self.apply_playback_context(ctx).await;
          return;
        }
      }
    }
  }

  /// Poll-until-matches: light progress checks so a fast server seek apply
  /// reconciles in ~250ms instead of a fixed 1000ms floor. Worst case
  /// (3 misses) the caller still lands its full update at ~750ms.
  pub(super) async fn wait_until_position_ms(&self, position_ms: u32) {
    let target_ms = i64::from(position_ms);
    for _ in 0..3 {
      tokio::time::sleep(Duration::from_millis(250)).await;
      if let Ok(Some(ctx)) = self
        .spotify
        .current_playback(
          None,
          Some([AdditionalType::Episode, AdditionalType::Track].iter()),
        )
        .await
      {
        if ctx
          .progress
          .is_some_and(|p| (p.num_milliseconds() - target_ms).abs() < 3000)
        {
          break;
        }
      }
    }
  }

  pub(super) async fn seek(&mut self, position_ms: u32) {
    {
      let mut app = self.app.lock().await;
      if app
        .seek_ms
        .is_some_and(|target| target != position_ms as u128)
      {
        app.seek_pending = app.seek_pending.saturating_sub(1);
        return;
      }
    }

    let Some(device_id) = self.effective_device_id().await else {
      {
        let mut app = self.app.lock().await;
        app.seek_pending = app.seek_pending.saturating_sub(1);
      }
      self
        .handle_error(anyhow!(
          "No device available — open Spotify on a device and retry (press `d` to select)"
        ))
        .await;
      self.get_devices().await;
      return;
    };
    match self
      .spotify
      .seek_track(
        ChronoDuration::milliseconds(position_ms as i64),
        Some(device_id.as_str()),
      )
      .await
    {
      Ok(()) => {
        let superseded = {
          let mut app = self.app.lock().await;
          let stale = app.scrubbing_playbar
            || app
              .seek_ms
              .is_some_and(|target| target != position_ms as u128);
          if stale {
            app.seek_pending = app.seek_pending.saturating_sub(1);
          }
          stale
        };
        if superseded {
          return;
        }
        let soloist_live = self.app.lock().await.soloist_live;
        if soloist_live {
          let mut app = self.app.lock().await;
          app.seek_pending = app.seek_pending.saturating_sub(1);
          if app.seek_pending == 0 {
            app.seek_ms = None;
          }
          app.mark_dirty();
          return;
        }
        self.wait_until_position_ms(position_ms).await;
        let should_fetch = {
          let mut app = self.app.lock().await;
          app.seek_pending = app.seek_pending.saturating_sub(1);
          !app.scrubbing_playbar && app.seek_pending == 0
        };
        if should_fetch {
          self.get_current_playback().await;
        }
      }
      Err(e) => {
        {
          let mut app = self.app.lock().await;
          app.seek_pending = app.seek_pending.saturating_sub(1);
        }
        self.handle_error(anyhow!(e)).await;
        self.get_current_playback().await;
      }
    };
  }

  /// Poll briefly after next/prev until Spotify reports the switched track
  /// (or restarted progress), instead of a 0ms GET that returns the old track.
  pub(super) async fn reconcile_track_change(&mut self, prev_uri: Option<&str>) {
    if self.app.lock().await.soloist_live {
      return;
    }
    let delays_ms = [75u64, 150, 250, 350];
    for (idx, delay) in delays_ms.iter().enumerate() {
      tokio::time::sleep(Duration::from_millis(*delay)).await;
      if let Ok(Some(ctx)) = self
        .spotify
        .current_playback(
          None,
          Some([AdditionalType::Episode, AdditionalType::Track].iter()),
        )
        .await
      {
        let next_uri = ctx.item.as_ref().and_then(item_uri);
        let changed = match prev_uri {
          Some(prev) => next_uri.as_deref() != Some(prev),
          None => true,
        };
        let restarted = ctx.progress.is_some_and(|p| p.num_milliseconds() < 3_000);
        if changed || restarted || idx + 1 == delays_ms.len() {
          self.apply_playback_context(ctx).await;
          return;
        }
      }
    }
  }

  pub(super) async fn next_track(&mut self) {
    let prev_uri = self
      .app
      .lock()
      .await
      .current_playback_context
      .as_ref()
      .and_then(|c| c.item.as_ref())
      .and_then(item_uri);
    let device_id = self.effective_device_id().await;
    match self.spotify.next_track(device_id.as_deref()).await {
      Ok(()) => {
        self.reconcile_track_change(prev_uri.as_deref()).await;
      }
      Err(e) => {
        self.handle_error(anyhow!(e)).await;
      }
    };
  }

  pub(super) async fn previous_track(&mut self) {
    let prev_uri = self
      .app
      .lock()
      .await
      .current_playback_context
      .as_ref()
      .and_then(|c| c.item.as_ref())
      .and_then(item_uri);
    let device_id = self.effective_device_id().await;
    match self.spotify.previous_track(device_id.as_deref()).await {
      Ok(()) => {
        self.reconcile_track_change(prev_uri.as_deref()).await;
      }
      Err(e) => {
        self.handle_error(anyhow!(e)).await;
      }
    };
  }

  pub(super) async fn shuffle(&mut self, shuffle_state: bool) {
    let device_id = self.effective_device_id().await;
    let mut res = self
      .spotify
      .shuffle(!shuffle_state, device_id.as_deref())
      .await;
    if let Err(ref e) = res {
      let msg = e.to_string();
      if msg.contains("502") || msg.contains("503") || msg.contains("504") {
        tokio::time::sleep(std::time::Duration::from_millis(400)).await;
        res = self
          .spotify
          .shuffle(!shuffle_state, device_id.as_deref())
          .await;
      }
    }
    match res {
      Ok(()) => {
        let mut app = self.app.lock().await;
        if let Some(current_playback_context) = &mut app.current_playback_context {
          current_playback_context.shuffle_state = !shuffle_state;
        };
        app.ui_dirty = true;
      }
      Err(e) => {
        self.handle_error(anyhow!(e)).await;
      }
    };
  }

  pub(super) async fn repeat(&mut self, repeat_state: RepeatState) {
    let next_repeat_state = match repeat_state {
      RepeatState::Off => RepeatState::Context,
      RepeatState::Context => RepeatState::Track,
      RepeatState::Track => RepeatState::Off,
    };
    {
      let mut app = self.app.lock().await;
      if app.repeat_pending > 1 {
        app.repeat_pending = app.repeat_pending.saturating_sub(1);
        return;
      }
    }
    let device_id = self.effective_device_id().await;
    match self
      .spotify
      .repeat(next_repeat_state, device_id.as_deref())
      .await
    {
      Ok(()) => {
        let mut app = self.app.lock().await;
        app.repeat_pending = app.repeat_pending.saturating_sub(1);
        if app.repeat_pending == 0 {
          if let Some(current_playback_context) = &mut app.current_playback_context {
            current_playback_context.repeat_state = next_repeat_state;
          }
        }
        app.ui_dirty = true;
      }
      Err(e) => {
        {
          let mut app = self.app.lock().await;
          app.repeat_pending = app.repeat_pending.saturating_sub(1);
        }
        self.handle_error(anyhow!(e)).await;
        self.get_current_playback().await;
      }
    };
  }

  pub(super) async fn set_playback_state(&mut self, playing: bool, gen: u64) {
    {
      let mut app = self.app.lock().await;
      if gen != app.play_toggle_gen {
        app.play_toggle_pending = app.play_toggle_pending.saturating_sub(1);
        return;
      }
    }
    let device_id = self.effective_device_id().await;
    let res = if playing {
      self
        .spotify
        .resume_playback(device_id.as_deref(), None)
        .await
    } else {
      self.spotify.pause_playback(device_id.as_deref()).await
    };
    match res {
      Ok(()) => {
        let mut app = self.app.lock().await;
        app.play_toggle_pending = app.play_toggle_pending.saturating_sub(1);
        app.ui_dirty = true;
      }
      Err(e) => {
        {
          let mut app = self.app.lock().await;
          app.play_toggle_pending = app.play_toggle_pending.saturating_sub(1);
        }
        let msg = e.to_string();
        if !msg.contains("403") && !msg.contains("Restriction violated") {
          self.handle_error(anyhow!(e)).await;
        }
        self.get_current_playback().await;
      }
    }
  }

  pub(super) async fn pause_playback(&mut self) {
    match self
      .spotify
      .pause_playback(self.client_config.device_id.as_deref())
      .await
    {
      Ok(()) => {}
      Err(e) => {
        self.handle_error(anyhow!(e)).await;
        self.get_current_playback().await;
      }
    };
  }

  /// Saved shuffle/repeat → live device. Shared by the gated startup
  /// AutoRestore and the manual resume path.
  pub(super) async fn restore_saved_playback_settings(&mut self, saved: &SavedState) {
    if let Some(shuffle) = saved.shuffle {
      match self
        .spotify
        .shuffle(shuffle, self.client_config.device_id.as_deref())
        .await
      {
        Ok(_) => {
          let mut app = self.app.lock().await;
          if let Some(context) = &mut app.current_playback_context {
            context.shuffle_state = shuffle;
          }
        }
        Err(e) => self.handle_error(anyhow!(e)).await,
      }
    }
    if let Some(repeat) = &saved.repeat {
      let state = match repeat.as_str() {
        "track" => RepeatState::Track,
        "context" => RepeatState::Context,
        _ => RepeatState::Off,
      };
      match self
        .spotify
        .repeat(state, self.client_config.device_id.as_deref())
        .await
      {
        Ok(_) => {
          let mut app = self.app.lock().await;
          if let Some(context) = &mut app.current_playback_context {
            context.repeat_state = state;
          }
        }
        Err(e) => self.handle_error(anyhow!(e)).await,
      }
    }
  }

  /// Always start in "For you" instead of reopening a previous playlist.
  pub(super) async fn restore_saved_local_view(&mut self, _saved: &SavedState) {}

  /// Resume Last Listening: restore saved volume/repeat/shuffle and show the
  /// previous track + saved timestamp in the playbar in PAUSED state. Never
  /// auto-starts playback.
  pub(super) async fn resume_last_track(&mut self, track_uri: String) {
    let saved = SavedState::load();
    let mut restored_vol: Option<u32> = None;
    let mut restored_shuffle = false;
    let mut restored_repeat = RepeatState::Off;
    let mut saved_progress_ms: u64 = 0;
    if let Some(saved) = saved {
      if let Some(volume) = saved.volume {
        restored_vol = Some(volume as u32);
        self.change_volume(volume).await;
      }
      if let Some(shuffle) = saved.shuffle {
        restored_shuffle = shuffle;
        let _ = self
          .spotify
          .shuffle(shuffle, self.client_config.device_id.as_deref())
          .await;
      }
      if let Some(repeat) = &saved.repeat {
        let state = match repeat.as_str() {
          "track" => RepeatState::Track,
          "context" => RepeatState::Context,
          _ => RepeatState::Off,
        };
        restored_repeat = state;
        let _ = self
          .spotify
          .repeat(state, self.client_config.device_id.as_deref())
          .await;
      }
      saved_progress_ms = saved.last_played_progress_ms.unwrap_or(0);
    }
    let Ok(tid) = TrackId::from_id_or_uri(&track_uri) else {
      return;
    };
    if let Ok(track) = self.spotify.track(tid, Some(Market::FromToken)).await {
      let dur_ms = track.duration.num_milliseconds().max(0) as u64;
      let clamped_ms = saved_progress_ms.min(dur_ms);
      let ctx = rspotify::model::CurrentPlaybackContext {
        device: rspotify::model::Device {
          id: self.client_config.device_id.clone(),
          is_active: false,
          is_private_session: false,
          is_restricted: false,
          name: String::new(),
          _type: rspotify::model::DeviceType::Computer,
          volume_percent: restored_vol,
        },
        repeat_state: restored_repeat,
        shuffle_state: restored_shuffle,
        smart_shuffle: false,
        context: None,
        timestamp: chrono::Utc::now(),
        progress: Some(chrono::Duration::milliseconds(clamped_ms as i64)),
        is_playing: false,
        item: Some(PlayableItem::Track(track)),
        currently_playing_type: rspotify::model::CurrentlyPlayingType::Track,
        actions: rspotify::model::Actions::default(),
      };
      let mut app = self.app.lock().await;
      app.current_playback_context = Some(ctx);
      app.song_progress_ms = clamped_ms as u128;
      app.playback_known = true;
      app.ensure_cover_art();
      app.mark_dirty();
    }
  }

  pub(super) async fn change_volume(&mut self, volume_percent: u8) {
    match self
      .spotify
      .volume(volume_percent, self.client_config.device_id.as_deref())
      .await
    {
      Ok(()) => {
        let mut app = self.app.lock().await;
        if let Some(current_playback_context) = &mut app.current_playback_context {
          current_playback_context.device.volume_percent = Some(volume_percent as u32);
        };
        if app.volume_preview == Some(volume_percent) {
          app.volume_preview.take();
        }
        app.ui_dirty = true;
      }
      Err(e) => {
        self.handle_error(anyhow!(e)).await;
        let mut app = self.app.lock().await;
        if app.volume_preview == Some(volume_percent) {
          app.volume_preview.take();
        }
        drop(app);
        self.get_current_playback().await;
      }
    };
  }

  pub(super) async fn get_queue(&mut self) {
    let result = self.spotify.current_user_queue().await;
    let mut app = self.app.lock().await;
    match result {
      Ok(queue) => {
        app.queue_next = queue.queue.first().map(|item| match item {
          PlayableItem::Track(track) => {
            let artists = track
              .artists
              .iter()
              .map(|a| a.name.as_str())
              .collect::<Vec<_>>()
              .join(", ");
            if artists.is_empty() {
              track.name.clone()
            } else {
              format!("{} - {}", track.name, artists)
            }
          }
          PlayableItem::Episode(episode) => episode.name.clone(),
          _ => String::new(),
        });
        app.queue_items = queue.queue;
        app.queue_selected_index = app
          .queue_selected_index
          .min(app.queue_items.len().saturating_sub(1));
      }
      Err(_) => {
        app.queue_next = None;
        app.queue_items.clear();
        app.queue_selected_index = 0;
      }
    }
  }

  pub(super) async fn get_recently_played(&mut self) {
    match self
      .spotify
      .current_user_recently_played(Some(API_MAX_LIMIT), None)
      .await
    {
      Ok(result) => {
        let track_ids = result
          .items
          .iter()
          .filter_map(|item| item.track.id.clone().map(|id| id.to_string()))
          .collect::<Vec<String>>();

        self.current_user_saved_tracks_contains(track_ids).await;

        let mut app = self.app.lock().await;

        app.recently_played.result = Some(result.clone());
        app.selection_engaged = false;
      }
      Err(e) => {
        self.handle_error(anyhow!(e)).await;
      }
    }
  }

  pub(super) async fn get_more_recently_played(&mut self, before: Option<String>) {
    let time_limits = before
      .as_deref()
      .and_then(|s| s.parse::<i64>().ok())
      .and_then(chrono::DateTime::from_timestamp_millis)
      .map(rspotify::model::TimeLimits::Before);
    match self
      .spotify
      .current_user_recently_played(Some(API_MAX_LIMIT), time_limits)
      .await
    {
      Ok(result) => {
        let track_ids = result
          .items
          .iter()
          .filter_map(|item| item.track.id.clone().map(|id| id.to_string()))
          .collect::<Vec<String>>();
        self.current_user_saved_tracks_contains(track_ids).await;
        let mut app = self.app.lock().await;
        if let Some(existing) = &mut app.recently_played.result {
          let mut seen = std::collections::HashSet::new();
          for item in &existing.items {
            if let Some(id) = &item.track.id {
              seen.insert(id.to_string());
            }
          }
          for item in result.items {
            let dup = item
              .track
              .id
              .as_ref()
              .is_some_and(|id| !seen.insert(id.to_string()));
            if !dup {
              existing.items.push(item);
            }
          }
          existing.limit = result.limit;
          existing.total = result.total;
          existing.cursors = result.cursors;
        }
        app.selection_engaged = false;
      }
      Err(e) => {
        self.handle_error(anyhow!(e)).await;
      }
    }
  }

  pub(super) async fn transfer_playback_to_device(&mut self, device_id: String) {
    match self
      .spotify
      .transfer_playback(&device_id, Some(false))
      .await
    {
      Ok(()) => {
        self.get_current_playback().await;
      }
      Err(e) => {
        self
          .handle_error(anyhow!("failed to transfer playback: {}", e))
          .await;
        return;
      }
    };

    match self.client_config.set_device_id(device_id) {
      Ok(()) => {
        let mut app = self.app.lock().await;
        app.pop_navigation_stack();
      }
      Err(e) => {
        self.handle_error(e).await;
      }
    };
  }

  pub(super) async fn add_item_to_queue(&mut self, item: String) {
    let Some(item) = playable_from_uri(&item) else {
      return;
    };

    match self
      .spotify
      .add_item_to_queue(item, self.client_config.device_id.as_deref())
      .await
    {
      Ok(()) => (),
      Err(e) => {
        self.handle_error(anyhow!(e)).await;
      }
    }
  }
}
