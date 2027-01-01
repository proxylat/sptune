use super::playback::playable_from_uri;
use super::*;

/// Compare old and new playlist pages order-independently (so pinned sidebar
/// order never triggers false diffs). Returns `(list_changed, changed_snapshot_ids)`
/// where `changed_snapshot_ids` holds bare playlist IDs whose `snapshot_id` changed
/// or that were newly added.
pub(super) fn diff_playlist_pages(
  old: &[SimplifiedPlaylist],
  new: &[SimplifiedPlaylist],
) -> (bool, Vec<String>) {
  let old_map: HashMap<&str, (&str, &str, u32)> = old
    .iter()
    .map(|p| {
      (
        p.id.id(),
        (p.name.as_str(), p.snapshot_id.as_str(), p.items.total),
      )
    })
    .collect();
  let mut list_changed = old.len() != new.len();
  let mut changed_snapshots = Vec::new();
  for p in new {
    let pid = p.id.id();
    match old_map.get(pid) {
      Some((old_name, old_snap, old_total)) => {
        if *old_name != p.name || *old_snap != p.snapshot_id || *old_total != p.items.total {
          list_changed = true;
        }
        if *old_snap != p.snapshot_id {
          changed_snapshots.push(pid.to_string());
        }
      }
      None => {
        list_changed = true;
        changed_snapshots.push(pid.to_string());
      }
    }
  }
  (list_changed, changed_snapshots)
}

impl<'a> Network<'a> {
  /// Manual refresh (from a refresh control), never on screen open: probe for
  /// Manual refresh: always do a full refetch bypassing the snapshot/tail
  /// probe. The reconcile path is for background opens, not user-requested
  /// refresh.
  pub(super) async fn refresh_playlist_tracks(&mut self, playlist_id: &str) {
    if let Ok(mut pc) = self.playlist_cache.write() {
      pc.remove(playlist_id);
    }
    self.get_playlist_tracks(playlist_id.to_string(), 0).await;
    let mut app = self.app.lock().await;
    if app.track_table.context == Some(TrackTableContext::MadeForYou) {
      if let Some(page) = app.playlist_tracks.clone() {
        app.made_for_you_tracks = Some(page);
      }
    }
  }

  pub(super) async fn refresh_playlists(&mut self) {
    self.refetch_playlists().await;
    self.library_cache.ensure_loaded();
    if let Some((items, total)) = self
      .library_cache
      .get_typed::<SimplifiedPlaylist>("playlists")
    {
      let page = Page::<SimplifiedPlaylist> {
        href: String::new(),
        limit: 0,
        next: None,
        offset: 0,
        previous: None,
        total,
        items,
      };
      let viewed = {
        let mut app = self.app.lock().await;
        app.playlists = Some(page);
        app.apply_pinned_playlist_order();
        app.playlists_refreshed = true;
        app.last_library_sync_at = Instant::now();
        app.mark_dirty();
        app.track_table_playlist_uri()
      };
      if let Some(viewed_uri) = viewed {
        self.reconcile_viewed_if_stale(&viewed_uri).await;
      }
    }
  }

  pub(super) async fn get_playlist_tracks(&mut self, playlist_id: String, playlist_offset: u32) {
    if playlist_offset == 0 {
      let stale = {
        let app = self.app.lock().await;
        app
          .track_table_playlist_uri()
          .is_some_and(|viewed| viewed != playlist_id)
      };
      if stale {
        return;
      }
      let has_cached = {
        let mut pc = self.playlist_cache.write().unwrap();
        pc.ensure_playlist_loaded(&playlist_id);
        pc.lookup(&playlist_id).is_some()
      };
      if has_cached && self.serve_playlist_cache(&playlist_id).await {
        let mut app = self.app.lock().await;
        let partial = app
          .playlist_tracks
          .as_ref()
          .is_some_and(|p| (p.items.len() as u32) < p.total);
        if partial {
          app.fill_target = Some(playlist_id.clone());
          app.dispatch(IoEvent::LoadAllPlaylistItems(playlist_id.clone()));
        } else {
          app.dispatch(IoEvent::ReconcilePlaylistTracks(playlist_id.clone()));
        }
        return;
      }
    }
    if playlist_offset > 0 {
      let covered = {
        let app = self.app.lock().await;
        app
          .playlist_tracks
          .as_ref()
          .map(|existing| playlist_offset < existing.items.len() as u32)
          .unwrap_or(false)
      };
      if covered {
        self.app.lock().await.is_fetching_next_page = false;
        return;
      }
    }
    match self
      .spotify
      .playlist_items_manual(
        PlaylistId::from_id_or_uri(&playlist_id).unwrap(),
        None,
        Some(Market::FromToken),
        Some(API_MAX_LIMIT),
        Some(playlist_offset),
      )
      .await
    {
      Ok(playlist_tracks) => {
        self
          .apply_playlist_tracks(&playlist_id, playlist_tracks, playlist_offset)
          .await;
        if playlist_offset == 0 {
          let partial = {
            let app = self.app.lock().await;
            app
              .playlist_tracks
              .as_ref()
              .is_some_and(|p| (p.items.len() as u32) < p.total)
          };
          if partial {
            self
              .app
              .lock()
              .await
              .dispatch(IoEvent::LoadAllPlaylistItems(playlist_id.clone()));
          }
        }
      }
      Err(e) => {
        let is_404 = e.to_string().contains("404");
        let is_mfy = {
          let app = self.app.lock().await;
          app.track_table.context == Some(TrackTableContext::MadeForYou)
            || playlist_id.contains("37i9dQZF1")
        };
        if is_404 && is_mfy {
          let bare_id = PlaylistId::from_id_or_uri(&playlist_id)
            .map(|id| id.id().to_string())
            .unwrap_or_else(|_| playlist_id.clone());
          if let Ok((_name, cover_url, mut page)) = Self::fetch_embed_playlist(&bare_id).await {
            if let Some(url) = cover_url {
              self
                .app
                .lock()
                .await
                .for_you_playlist_covers
                .insert(bare_id, url);
            }
            self.hydrate_embed_track_metadata(&mut page).await;
            self.apply_playlist_tracks(&playlist_id, page, 0).await;
            return;
          }
        }
        let hint = if is_404 {
          " — Spotify's public Web API returns 404 for algorithmic playlists (Daily Mixes, Discover Weekly, etc.) even when the link opens in the Spotify web player; sptune uses the public API, which does not expose those track lists"
        } else {
          ""
        };
        self
          .handle_error(anyhow!(
            "failed to load tracks of playlist '{}': {}{}",
            playlist_id,
            e,
            hint
          ))
          .await;
        self.app.lock().await.is_fetching_next_page = false;
      }
    }
  }

  /// Share the successful playlist-page handling between the public API path
  /// and the partner-API fallback.
  pub(super) async fn apply_playlist_tracks(
    &mut self,
    playlist_id: &str,
    playlist_tracks: Page<PlaylistItem>,
    playlist_offset: u32,
  ) {
    let paint = {
      let app = self.app.lock().await;
      match app.track_table_playlist_uri() {
        Some(viewed) => viewed == playlist_id,
        None => app.track_table.context.is_none(),
      }
    };
    let filling = {
      let app = self.app.lock().await;
      app.fill_target.as_deref() == Some(playlist_id)
    };
    if paint || (playlist_offset > 0 && filling) {
      self
        .set_playlist_tracks_to_table(&playlist_tracks, playlist_offset > 0)
        .await;
    }
    let mut app = self.app.lock().await;
    if paint && playlist_offset == 0 {
      app.active_playlist_id = Some(playlist_id.to_string());
      app.apply_saved_sort(&format!("playlist:{playlist_id}"), true);
    }
    let sidebar_snap = app.playlists.as_ref().and_then(|pls| {
      pls
        .items
        .iter()
        .find(|p| p.id.to_string() == playlist_id)
        .map(|p| p.snapshot_id.clone())
        .filter(|s| !s.is_empty())
    });
    if let Ok(mut pc) = self.playlist_cache.write() {
      pc.update(
        playlist_id,
        playlist_tracks.items.clone(),
        playlist_tracks.total,
        playlist_offset,
        playlist_offset > 0,
      );
      if let Some(snap) = sidebar_snap {
        pc.set_snapshot(playlist_id, snap);
      }
    }
    self.sync_playlist_uris(&mut app);
    let touch = paint || filling;
    if playlist_offset > 0 {
      if touch {
        if let Some(existing) = app.playlist_tracks.as_mut() {
          existing.items.truncate(playlist_offset as usize);
          existing.items.extend(playlist_tracks.items.clone());
          existing.total = playlist_tracks.total;
        }
      }
    } else if paint {
      app.playlist_tracks = Some(playlist_tracks);
      let partial = app
        .playlist_tracks
        .as_ref()
        .is_some_and(|p| (p.items.len() as u32) < p.total);
      app.fill_target = partial.then(|| playlist_id.to_string());
    }
    app.is_fetching_next_page = false;
    if paint {
      app.push_navigation_stack(RouteId::TrackTable, ActiveBlock::TrackTable);
    }
  }

  /// Complete the open playlist in the background (first-ever open only;
  /// cached opens serve as-is, zero requests). Stops early when another
  /// playlist takes over the table, so switching lists never queues behind
  /// a 500-track fill.
  pub(super) async fn load_all_playlist_items(&mut self, playlist_id: String) {
    let keep = {
      let app = self.app.lock().await;
      app.fill_target.as_deref() == Some(playlist_id.as_str())
        && match app.track_table_playlist_uri() {
          Some(viewed) => viewed == playlist_id,
          None => true,
        }
    };
    if !keep {
      return;
    }
    let (offset, total) = {
      let app = self.app.lock().await;
      match &app.playlist_tracks {
        Some(p) => (p.items.len() as u32, p.total),
        None => (0, 0),
      }
    };
    const MAX_TRACKS: u32 = 10_000;
    if offset >= total || offset >= MAX_TRACKS {
      let mut app = self.app.lock().await;
      app.clear_status();
      if app.date_added_pending
        || matches!(app.track_table_sort, Some((TrackSortColumn::DateAdded, _)))
      {
        app.materialize_date_added();
      }
      return;
    }
    self
      .app
      .lock()
      .await
      .set_status(format!("Loading playlist ({offset}/{total})..."), None);
    let Ok(pl_id) = PlaylistId::from_id_or_uri(&playlist_id) else {
      return;
    };
    let offsets: Vec<u32> = (0..2u32)
      .map(|i| offset + i * API_MAX_LIMIT)
      .take_while(|&o| o < total && o < MAX_TRACKS)
      .collect();
    for _ in 0..offsets.len() {
      self.pace().await;
    }
    let fetch_page = |off: u32| {
      self.spotify.playlist_items_manual(
        pl_id.clone(),
        None,
        Some(Market::FromToken),
        Some(API_MAX_LIMIT),
        Some(off),
      )
    };
    let results: Vec<(u32, Result<Page<PlaylistItem>, _>)> = match offsets.as_slice() {
      [o0, o1] => {
        let (r0, r1) = futures::join!(fetch_page(*o0), fetch_page(*o1));
        vec![(*o0, r0), (*o1, r1)]
      }
      [o0] => vec![(*o0, fetch_page(*o0).await)],
      _ => return,
    };
    let mut any_err = false;
    for (page_off, res) in results {
      let mut final_res = res;
      if final_res.is_err() {
        for (attempt, delay_ms) in [500u64, 1500, 3000].into_iter().enumerate() {
          self.app.lock().await.set_status(
            format!(
              "Retrying playlist ({page_off}/{total}, attempt {}/3)...",
              attempt + 1
            ),
            None,
          );
          let mut waited = 0u64;
          while waited < delay_ms {
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            waited += 100;
            let still_keep = {
              let app = self.app.lock().await;
              app.fill_target.as_deref() == Some(playlist_id.as_str())
                && match app.track_table_playlist_uri() {
                  Some(viewed) => viewed == playlist_id,
                  None => true,
                }
            };
            if !still_keep {
              return;
            }
          }
          self.pace().await;
          final_res = self
            .spotify
            .playlist_items_manual(
              pl_id.clone(),
              None,
              Some(Market::FromToken),
              Some(API_MAX_LIMIT),
              Some(page_off),
            )
            .await;
          if final_res.is_ok() {
            break;
          }
        }
      }
      match final_res {
        Ok(page) => {
          let (paint_table, mirror_mfy) = {
            let app = self.app.lock().await;
            let paint = match app.track_table_playlist_uri() {
              Some(viewed) => viewed == playlist_id,
              None => {
                app.track_table.context != Some(TrackTableContext::MadeForYou)
                  || app
                    .made_for_you_playlist_id(app.made_for_you_index)
                    .as_deref()
                    == Some(playlist_id.as_str())
              }
            };
            let mirror = app.track_table.context == Some(TrackTableContext::MadeForYou)
              && app
                .made_for_you_playlist_id(app.made_for_you_index)
                .as_deref()
                == Some(playlist_id.as_str());
            (paint, mirror)
          };
          if paint_table {
            self.set_playlist_tracks_to_table(&page, true).await;
          }
          let mut app = self.app.lock().await;
          if let Ok(mut pc) = self.playlist_cache.write() {
            pc.update(&playlist_id, page.items.clone(), page.total, page_off, true);
          }
          self.sync_playlist_uris(&mut app);
          if paint_table {
            if let Some(existing) = app.playlist_tracks.as_mut() {
              existing.items.truncate(page_off as usize);
              existing.items.extend(page.items.clone());
              existing.total = page.total;
            }
          }
          if mirror_mfy {
            if let Some(existing) = app.made_for_you_tracks.as_mut() {
              existing.items.truncate(page_off as usize);
              existing.items.extend(page.items);
              existing.total = page.total;
            }
          }
        }
        Err(e) => {
          self
            .handle_error(anyhow!(
              "playlist fill stopped at offset {} of {}: {}",
              page_off,
              total,
              e
            ))
            .await;
          any_err = true;
          break;
        }
      }
    }
    let mut app = self.app.lock().await;
    let more = !any_err
      && app.fill_target.as_deref() == Some(playlist_id.as_str())
      && app
        .playlist_tracks
        .as_ref()
        .is_some_and(|p| (p.items.len() as u32) < p.total && (p.items.len() as u32) < MAX_TRACKS);
    if more {
      app.dispatch(IoEvent::LoadAllPlaylistItems(playlist_id));
    } else {
      if let Ok(pc) = self.playlist_cache.read() {
        pc.flush_playlist(&playlist_id);
      }
      app.clear_status();
      if app.date_added_pending
        || matches!(app.track_table_sort, Some((TrackSortColumn::DateAdded, _)))
      {
        app.materialize_date_added();
      }
    }
  }

  /// Serve the cached track list of a playlist, whole or partial, with zero
  /// requests. Legacy doubled entries are served as-is; one manual refresh
  /// rewrites them clean. Nothing here ever refetches — full refetch is the
  /// refresh button's job alone.
  pub(super) async fn serve_playlist_cache(&mut self, playlist_id: &str) -> bool {
    let page = {
      let mut pc = self.playlist_cache.write().unwrap();
      pc.ensure_playlist_loaded(playlist_id);
      let bare = playlist_id
        .strip_prefix("spotify:playlist:")
        .unwrap_or(playlist_id);
      if pc.lookup(playlist_id).is_none() && bare != playlist_id {
        pc.ensure_playlist_loaded(bare);
      }
      let Some(entry) = pc.lookup(playlist_id).or_else(|| pc.lookup(bare)) else {
        return false;
      };
      if entry.items.is_empty() {
        return false;
      }
      Page::<PlaylistItem> {
        href: String::new(),
        items: entry.items.clone(),
        limit: 0,
        next: None,
        offset: 0,
        previous: None,
        total: entry.total,
      }
    };
    self.set_playlist_tracks_to_table(&page, false).await;
    let mut app = self.app.lock().await;
    app.active_playlist_id = Some(playlist_id.to_string());
    app.playlist_tracks = Some(page);
    app.is_fetching_next_page = false;
    app.fill_target = None;
    app.apply_saved_sort(&format!("playlist:{playlist_id}"), true);
    app.push_navigation_stack(RouteId::TrackTable, ActiveBlock::TrackTable);
    true
  }

  /// Background version check for a cached playlist. When `known_snapshot` is
  /// supplied (piggybacked from `GET /v1/me/playlists`), skips the standalone
  /// `GET /v1/playlists/{id}?fields=snapshot_id` request. Handles both tail
  /// appends (fast path) and full-playlist replacements (removals, reorders,
  /// top/middle inserts) so external edits always appear live.
  pub(super) async fn reconcile_playlist_tracks(
    &mut self,
    playlist_id: &str,
    known_snapshot: Option<&str>,
  ) -> bool {
    if !self.probed_playlists.insert(playlist_id.to_string()) {
      return false;
    }
    let bare = playlist_id
      .strip_prefix("spotify:playlist:")
      .unwrap_or(playlist_id);
    let (cache_key, cached_len, cached_total, cached_snapshot, cached_head) = {
      let mut pc = self.playlist_cache.write().unwrap();
      pc.ensure_playlist_loaded(playlist_id);
      if pc.lookup(playlist_id).is_none() && bare != playlist_id {
        pc.ensure_playlist_loaded(bare);
      }
      let found = pc
        .lookup(playlist_id)
        .map(|e| (playlist_id.to_string(), e))
        .or_else(|| pc.lookup(bare).map(|e| (bare.to_string(), e)));
      let Some((key, entry)) = found else {
        return false;
      };
      (
        key,
        entry.items.len() as u32,
        entry.total,
        entry.snapshot.clone(),
        entry
          .items
          .iter()
          .map(playlist_item_uri)
          .collect::<Vec<_>>(),
      )
    };
    if cached_len == 0 || cached_len != cached_total {
      return false;
    }
    let live_snapshot = match known_snapshot.filter(|s| !s.is_empty()) {
      Some(s) => s.to_string(),
      None => match self
        .spotify
        .playlist(
          PlaylistId::from_id_or_uri(playlist_id).unwrap(),
          Some("snapshot_id"),
          Some(Market::FromToken),
        )
        .await
      {
        Ok(p) => p.snapshot_id,
        Err(_) => return false,
      },
    };
    if !cached_snapshot.is_empty() && cached_snapshot == live_snapshot {
      return false;
    }
    let first_page = match self
      .spotify
      .playlist_items_manual(
        PlaylistId::from_id_or_uri(playlist_id).unwrap(),
        None,
        Some(Market::FromToken),
        Some(API_MAX_LIMIT),
        Some(0),
      )
      .await
    {
      Ok(p) => p,
      Err(_) => return false,
    };
    let head_matches = first_page
      .items
      .iter()
      .zip(cached_head.iter())
      .all(|(live, cached)| playlist_item_uri(live) == *cached);
    if cached_snapshot.is_empty() && first_page.total == cached_len && head_matches {
      let mut pc = self.playlist_cache.write().unwrap();
      pc.set_snapshot(&cache_key, live_snapshot);
      pc.flush_playlist(&cache_key);
      return false;
    }
    if head_matches && first_page.total > cached_len {
      let mut offset = cached_len;
      if (cached_len as usize) < first_page.items.len() {
        let tail = first_page.items[cached_len as usize..].to_vec();
        let added = tail.len() as u32;
        {
          let mut pc = self.playlist_cache.write().unwrap();
          pc.update(&cache_key, tail, first_page.total, cached_len, true);
        }
        offset += added;
      }
      while offset < first_page.total && offset < 10_000 {
        let page = match self
          .spotify
          .playlist_items_manual(
            PlaylistId::from_id_or_uri(playlist_id).unwrap(),
            None,
            Some(Market::FromToken),
            Some(API_MAX_LIMIT),
            Some(offset),
          )
          .await
        {
          Ok(p) => p,
          Err(_) => break,
        };
        {
          let mut pc = self.playlist_cache.write().unwrap();
          pc.update(&cache_key, page.items.clone(), page.total, offset, true);
        }
        offset += page.items.len() as u32;
        if offset >= page.total || page.items.is_empty() {
          break;
        }
        self.pace().await;
      }
    } else {
      let total = first_page.total;
      let mut offset = first_page.items.len() as u32;
      {
        let mut pc = self.playlist_cache.write().unwrap();
        pc.update(&cache_key, first_page.items.clone(), total, 0, false);
      }
      while offset < total && offset < 10_000 {
        self.pace().await;
        let page = match self
          .spotify
          .playlist_items_manual(
            PlaylistId::from_id_or_uri(playlist_id).unwrap(),
            None,
            Some(Market::FromToken),
            Some(API_MAX_LIMIT),
            Some(offset),
          )
          .await
        {
          Ok(p) => p,
          Err(_) => break,
        };
        if page.items.is_empty() {
          break;
        }
        {
          let mut pc = self.playlist_cache.write().unwrap();
          pc.update(&cache_key, page.items.clone(), page.total, offset, true);
        }
        offset += page.items.len() as u32;
      }
    }
    {
      let mut pc = self.playlist_cache.write().unwrap();
      pc.set_snapshot(&cache_key, live_snapshot);
      pc.flush_playlist(&cache_key);
    }
    true
  }

  /// Whether a playlist item occupies a slot in the player's context. Spotify's
  /// context offset counts every item in the playlist except explicitly
  /// unavailable tracks (is_playable: false); episodes, unknown items, and
  /// empty entries all keep their position.
  pub(super) fn playlist_item_counts_for_offset(item: &PlaylistItem) -> bool {
    !matches!(
      item.item.as_ref(),
      Some(PlayableItem::Track(t)) if t.is_playable == Some(false)
    )
  }

  pub(super) async fn set_playlist_tracks_to_table(
    &mut self,
    playlist_track_page: &Page<PlaylistItem>,
    append: bool,
  ) {
    let base = if append {
      let app = self.app.lock().await;
      app
        .playlist_tracks
        .as_ref()
        .map(|existing| {
          existing
            .items
            .iter()
            .filter(|item| Self::playlist_item_counts_for_offset(item))
            .count()
        })
        .unwrap_or(0)
    } else {
      0
    };
    let mut added_at: Vec<Option<DateTime<Utc>>> = Vec::new();
    let mut tracks: Vec<FullTrack> = Vec::new();
    let mut raw_index: Vec<usize> = Vec::new();
    let mut pos = base;
    let fallback_cover: Option<String> = {
      let app = self.app.lock().await;
      if app.track_table.context == Some(TrackTableContext::MadeForYou) {
        app
          .made_for_you_playlist_id(app.made_for_you_index)
          .and_then(|pid| app.for_you_playlist_covers.get(&pid).cloned())
      } else {
        None
      }
    };
    for item in playlist_track_page.items.iter() {
      if !Self::playlist_item_counts_for_offset(item) {
        let placeholder: FullTrack = serde_json::from_value(serde_json::json!({
          "album": { "artists": [{ "external_urls": {}, "href": null, "id": null, "name": "" }], "external_urls": {}, "href": null, "id": null, "images": [], "name": "" },
          "artists": [{ "external_urls": {}, "href": null, "id": null, "name": "" }],
          "disc_number": 1, "duration_ms": 0, "explicit": false, "external_ids": {}, "external_urls": {}, "href": null, "id": null, "is_local": false, "name": "— Unavailable —", "preview_url": null, "track_number": 1, "type": "track", "is_playable": false
        }))
        .unwrap();
        added_at.push(item.added_at);
        tracks.push(placeholder);
        raw_index.push(pos);
        continue;
      }
      match item.item.as_ref() {
        Some(PlayableItem::Track(t)) => {
          added_at.push(item.added_at);
          let mut track = t.clone();
          if track.album.images.is_empty() {
            if let Some(ref url) = fallback_cover {
              track.album.images.push(rspotify::model::Image {
                url: url.clone(),
                height: Some(300),
                width: Some(300),
              });
            }
          }
          tracks.push(track);
          raw_index.push(pos);
        }
        Some(PlayableItem::Episode(e)) => {
          let placeholder: FullTrack = serde_json::from_value(serde_json::json!({
            "album": { "artists": [{ "external_urls": {}, "href": null, "id": null, "name": "" }], "external_urls": {}, "href": null, "id": null, "images": [], "name": "" },
            "artists": [{ "external_urls": {}, "href": null, "id": null, "name": "" }],
            "disc_number": 1, "duration_ms": e.duration.num_milliseconds() as u64, "explicit": false, "external_ids": {}, "external_urls": {}, "href": null, "id": null, "is_local": false, "name": format!("Episode: {}", e.name), "preview_url": null, "track_number": 1, "type": "track", "is_playable": false
          }))
          .unwrap_or_else(|_| serde_json::from_value(serde_json::json!({
            "album": { "artists": [], "external_urls": {}, "href": null, "id": null, "images": [], "name": "" },
            "artists": [], "disc_number": 1, "duration_ms": 0, "explicit": false, "external_ids": {}, "external_urls": {}, "href": null, "id": null, "is_local": false, "name": "— Unavailable —", "preview_url": null, "track_number": 1, "type": "track", "is_playable": false
          })).unwrap());
          added_at.push(item.added_at);
          tracks.push(placeholder);
          raw_index.push(pos);
        }
        _ => {
          let placeholder: FullTrack = serde_json::from_value(serde_json::json!({
            "album": { "artists": [{ "external_urls": {}, "href": null, "id": null, "name": "" }], "external_urls": {}, "href": null, "id": null, "images": [], "name": "" },
            "artists": [{ "external_urls": {}, "href": null, "id": null, "name": "" }],
            "disc_number": 1, "duration_ms": 0, "explicit": false, "external_ids": {}, "external_urls": {}, "href": null, "id": null, "is_local": false, "name": "— Unavailable —", "preview_url": null, "track_number": 1, "type": "track", "is_playable": false
          }))
          .unwrap();
          added_at.push(item.added_at);
          tracks.push(placeholder);
          raw_index.push(pos);
        }
      }
      pos += 1;
    }
    self
      .set_tracks_to_table(tracks, added_at, raw_index, append)
      .await;
  }

  pub(super) async fn resolve_playlist_name(&self, playlist_id: &str) -> String {
    let public = self
      .spotify
      .playlist(
        PlaylistId::from_id_or_uri(playlist_id).unwrap(),
        None,
        Some(Market::FromToken),
      )
      .await
      .map(|playlist| playlist.name)
      .unwrap_or_default();
    if !public.is_empty() {
      return public;
    }
    Self::oembed_playlist_name(playlist_id)
      .await
      .unwrap_or_default()
  }

  pub(super) async fn user_follow_playlist(
    &mut self,
    _playlist_owner_id: String,
    playlist_id: String,
    _is_public: Option<bool>,
  ) {
    match self
      .spotify
      .library_add([LibraryId::Playlist(
        PlaylistId::from_id_or_uri(&playlist_id).unwrap(),
      )])
      .await
    {
      Ok(_) => {
        self.get_current_user_playlists().await;
      }
      Err(e) => {
        self.handle_error(anyhow!(e)).await;
      }
    }
  }

  pub(super) async fn user_unfollow_playlist(&mut self, user_id: String, playlist_id: String) {
    let _ = user_id;
    match self
      .spotify
      .library_remove([LibraryId::Playlist(
        PlaylistId::from_id_or_uri(&playlist_id).unwrap(),
      )])
      .await
    {
      Ok(_) => {
        if let Ok(mut pc) = self.playlist_cache.write() {
          pc.remove(&playlist_id);
        }
        let mut app = self.app.lock().await;
        self.sync_playlist_uris(&mut app);
        drop(app);
        self.get_current_user_playlists().await;
      }
      Err(e) => {
        self.handle_error(anyhow!(e)).await;
      }
    }
  }

  pub(super) async fn get_current_user_playlists(&mut self) {
    self.library_cache.ensure_loaded();
    let already_hydrated = self.app.lock().await.playlists.is_some();
    if already_hydrated
      || (self.library_cache.get("playlists").is_some() && self.serve_playlists_cache().await)
    {
      self.refresh_playlists().await;
    } else {
      let playlists = self
        .spotify
        .current_user_playlists_manual(Some(API_MAX_LIMIT), None)
        .await;

      match playlists {
        Ok(p) => {
          self.library_cache.put("playlists", &p.items, p.total);
          let mut app = self.app.lock().await;
          app.playlists = Some(p);
          app.apply_pinned_playlist_order();
        }
        Err(e) => {
          if !self.serve_playlists_cache().await {
            let err = self
              .error_with_probe(e, "https://api.spotify.com/v1/me/playlists?limit=1")
              .await;
            self.handle_error(err).await;
            return;
          }
        }
      };
    }
    if let Ok(mut pc) = self.playlist_cache.write() {
      pc.ensure_loaded();
    }
    let mut app = self.app.lock().await;
    app.last_library_sync_at = Instant::now();
    self.sync_playlist_uris(&mut app);
  }

  /// Serve the cached playlists list; see `serve_saved_tracks_cache`.
  pub(super) async fn serve_playlists_cache(&mut self) -> bool {
    self.library_cache.ensure_loaded();
    let Some((items, total)) = self
      .library_cache
      .get_typed::<SimplifiedPlaylist>("playlists")
    else {
      return false;
    };
    if items.is_empty() {
      return false;
    }
    let page = Page::<SimplifiedPlaylist> {
      href: String::new(),
      limit: 0,
      next: None,
      offset: 0,
      previous: None,
      total,
      items,
    };
    let mut app = self.app.lock().await;
    app.playlists = Some(page);
    app.apply_pinned_playlist_order();
    true
  }

  /// Full sequential refetch of the playlists list; see `refetch_saved_tracks`.
  pub(super) async fn refetch_playlists(&mut self) {
    let first = match self
      .spotify
      .current_user_playlists_manual(Some(API_MAX_LIMIT), Some(0))
      .await
    {
      Ok(p) => p,
      Err(_) => return,
    };
    let total = first.total;
    let mut all = first.items;
    if (all.len() as u32) < total {
      let rest = futures::future::join_all(
        (all.len() as u32..total)
          .step_by(API_MAX_LIMIT as usize)
          .map(|offset| {
            self
              .spotify
              .current_user_playlists_manual(Some(API_MAX_LIMIT), Some(offset))
          }),
      )
      .await;
      for page in rest {
        match page {
          Ok(p) => all.extend(p.items),
          Err(_) => return,
        }
      }
    }
    self.library_cache.put("playlists", &all, total);
  }

  /// Stateless staleness check for the currently viewed playlist: compares the
  /// sidebar's live `snapshot_id` directly against `PlaylistCache.snapshot`
  /// (never against previous sidebar state), so startup races can never hide
  /// external additions or removals.
  pub(super) async fn reconcile_viewed_if_stale(&mut self, viewed_uri: &str) {
    let bare = viewed_uri
      .strip_prefix("spotify:playlist:")
      .unwrap_or(viewed_uri);
    let live_snap = {
      let app = self.app.lock().await;
      app.playlists.as_ref().and_then(|p| {
        p.items
          .iter()
          .find(|pl| pl.id.id() == bare)
          .map(|pl| pl.snapshot_id.clone())
          .filter(|s| !s.is_empty())
      })
    };
    let cached_snap = self.playlist_cache.write().ok().and_then(|mut pc| {
      pc.ensure_playlist_loaded(viewed_uri);
      pc.lookup(viewed_uri).map(|e| e.snapshot.clone())
    });
    let stale = match (cached_snap.as_deref(), live_snap.as_deref()) {
      (Some(c), Some(l)) => c.is_empty() || c != l,
      (Some(_), None) => true,
      (None, _) => false,
    };
    if stale {
      self.probed_playlists.remove(viewed_uri);
      self.probed_playlists.remove(bare);
      if self
        .reconcile_playlist_tracks(viewed_uri, live_snap.as_deref())
        .await
      {
        self.sync_viewed_playlist_table(viewed_uri).await;
      }
    }
  }

  /// Silent background sync: diffs playlists and live-reconciles the open
  /// playlist's tracks whenever its cached `snapshot_id` differs from live.
  pub(super) async fn sync_playlists(&mut self) {
    self.sync_playlists_inner().await;
    self.app.lock().await.library_sync_in_flight = false;
  }

  pub(super) async fn sync_playlists_inner(&mut self) {
    let first = match self
      .spotify
      .current_user_playlists_manual(Some(API_MAX_LIMIT), Some(0))
      .await
    {
      Ok(p) => p,
      Err(_) => return,
    };
    let old_items: Vec<SimplifiedPlaylist> = {
      let app = self.app.lock().await;
      app
        .playlists
        .as_ref()
        .map(|p| p.items.clone())
        .unwrap_or_default()
    };
    let old_head = &old_items[..old_items.len().min(first.items.len())];
    let (head_changed, mut changed_snapshots) = diff_playlist_pages(old_head, &first.items);
    let total_changed = first.total as usize != old_items.len();

    if head_changed || total_changed {
      let total = first.total;
      let mut all = first.items;
      if (all.len() as u32) < total {
        let rest = futures::future::join_all(
          (all.len() as u32..total)
            .step_by(API_MAX_LIMIT as usize)
            .map(|offset| {
              self
                .spotify
                .current_user_playlists_manual(Some(API_MAX_LIMIT), Some(offset))
            }),
        )
        .await;
        for page in rest {
          match page {
            Ok(p) => all.extend(p.items),
            Err(_) => return,
          }
        }
      }
      let (_, full_changed) = diff_playlist_pages(&old_items, &all);
      changed_snapshots = full_changed;
      self.library_cache.put("playlists", &all, total);
      let mut app = self.app.lock().await;
      app.playlists = Some(Page {
        href: String::new(),
        limit: API_MAX_LIMIT,
        next: None,
        offset: 0,
        previous: None,
        total,
        items: all,
      });
      app.apply_pinned_playlist_order();
      app.playlists_refreshed = true;
      app.mark_dirty();
    }

    for pid in &changed_snapshots {
      self.probed_playlists.remove(pid);
      self
        .probed_playlists
        .remove(&format!("spotify:playlist:{pid}"));
    }

    let viewed = {
      let app = self.app.lock().await;
      app.track_table_playlist_uri()
    };
    if let Some(viewed_uri) = viewed {
      self.reconcile_viewed_if_stale(&viewed_uri).await;
    }
  }

  /// Silently update the currently viewed playlist table from the shared cache
  /// without pushing routes, clearing scroll/selection, or flashing the screen.
  pub(super) async fn sync_viewed_playlist_table(&mut self, playlist_id: &str) {
    let page = {
      let mut pc = self.playlist_cache.write().unwrap();
      pc.ensure_playlist_loaded(playlist_id);
      let Some(entry) = pc.lookup(playlist_id) else {
        return;
      };
      if entry.items.is_empty() {
        return;
      }
      Page::<PlaylistItem> {
        href: String::new(),
        items: entry.items.clone(),
        limit: 0,
        next: None,
        offset: 0,
        previous: None,
        total: entry.total,
      }
    };
    let (saved_sort, saved_scroll, saved_sel_id, saved_sel_idx) = {
      let app = self.app.lock().await;
      let sel_id = app
        .track_table
        .tracks
        .get(app.track_table.selected_index)
        .and_then(|t| t.id.as_ref().map(|id| id.to_string()));
      (
        app.track_table_sort,
        app.track_table.scroll_offset,
        sel_id,
        app.track_table.selected_index,
      )
    };
    self.set_playlist_tracks_to_table(&page, false).await;
    let mut app = self.app.lock().await;
    app.playlist_tracks = Some(page.clone());
    if app.track_table.context == Some(TrackTableContext::MadeForYou) {
      app.made_for_you_tracks = Some(page);
    }
    if let Some((sort_column, desc)) = saved_sort {
      app.track_table_sort = Some((sort_column, desc));
      if sort_column == TrackSortColumn::DateAdded {
        app.materialize_date_added();
      } else {
        app.sort_tracks();
      }
    }
    let len = app.track_table.tracks.len();
    if len > 0 {
      if let Some(id) = saved_sel_id {
        if let Some(pos) = app
          .track_table
          .tracks
          .iter()
          .position(|t| t.id.as_ref().map(|i| i.to_string()).as_deref() == Some(id.as_str()))
        {
          app.track_table.selected_index = pos;
        } else {
          app.track_table.selected_index = saved_sel_idx.min(len - 1);
        }
      } else {
        app.track_table.selected_index = saved_sel_idx.min(len - 1);
      }
      app.track_table.scroll_offset = saved_scroll.min(len - 1);
    }
    self.sync_playlist_uris(&mut app);
    app.mark_dirty();
  }

  /// Create a private playlist, show it in the sidebar, then add the track
  /// through the verified add path (same read-after-write guarantees).
  pub(super) async fn create_playlist_then_add(&mut self, name: String, uri: String) {
    let user_id = {
      let app = self.app.lock().await;
      app.user.as_ref().map(|u| u.id.to_string())
    };
    let Some(user_id) = user_id else {
      self
        .handle_error(anyhow::anyhow!("Cannot create playlist: user unknown"))
        .await;
      return;
    };
    let Ok(user_id) = UserId::from_id(user_id) else {
      self
        .handle_error(anyhow::anyhow!("Cannot create playlist: bad user id"))
        .await;
      return;
    };
    match self
      .spotify
      .user_playlist_create(user_id, &name, Some(false), Some(false), None)
      .await
    {
      Ok(playlist) => {
        let new_id = playlist.id.to_string();
        let simplified: SimplifiedPlaylist = serde_json::from_value(serde_json::json!({
          "collaborative": playlist.collaborative,
          "external_urls": playlist.external_urls,
          "href": playlist.href,
          "id": playlist.id.id(),
          "images": playlist.images,
          "name": playlist.name,
          "owner": playlist.owner,
          "public": playlist.public,
          "snapshot_id": playlist.snapshot_id,
          "tracks": { "href": "", "total": 1 },
          "type": "playlist",
          "uri": format!("spotify:playlist:{}", playlist.id.id())
        }))
        .expect("valid SimplifiedPlaylist from FullPlaylist");
        {
          let mut app = self.app.lock().await;
          if let Some(page) = app.playlists.as_mut() {
            page.items.insert(0, simplified);
            page.total = page.total.saturating_add(1);
          }
          app.apply_pinned_playlist_order();
          if let Some(page) = app.playlists.as_ref() {
            self.library_cache.put("playlists", &page.items, page.total);
          }
          if let Some(page) = app.playlists.as_ref() {
            if let Some(idx) = page
              .items
              .iter()
              .position(|p| p.id.id() == playlist.id.id())
            {
              app.selected_playlist_index = Some(idx);
              app.active_playlist_index = Some(idx);
            }
          }
          app.track_table.context = Some(TrackTableContext::MyPlaylists);
          app.playlist_offset = 0;
          app.push_navigation_stack(RouteId::TrackTable, ActiveBlock::TrackTable);
          app.mark_dirty();
        }
        let pending_track = self.app.lock().await.pending_track.take().map(Box::new);
        self
          .add_track_to_playlist(uri, new_id.clone(), pending_track)
          .await;
        self.get_playlist_tracks(new_id, 0).await;
      }
      Err(e) => self.handle_error(anyhow!(e)).await,
    }
  }

  pub(super) async fn add_track_to_playlist(
    &mut self,
    uri: String,
    playlist_id: String,
    track: Option<Box<FullTrack>>,
  ) {
    let Some(item) = playable_from_uri(&uri) else {
      return;
    };
    let Ok(playlist_id) = PlaylistId::from_id_or_uri(&playlist_id) else {
      return;
    };
    let playlist_id_str = playlist_id.id().to_string();
    match self
      .spotify
      .playlist_add_items(playlist_id.clone(), vec![item], None)
      .await
    {
      Ok(result) => {
        let snapshot = result.snapshot_id;
        let mut app = self.app.lock().await;
        let inserted = app
          .playlist_uri_map
          .entry(playlist_id_str.clone())
          .or_default()
          .insert(uri.clone());
        if let Some(page) = app.playlists.as_mut() {
          if let Some(pl) = page.items.iter_mut().find(|p| p.id.id() == playlist_id_str) {
            if inserted {
              pl.items.total = pl.items.total.saturating_add(1);
            }
            pl.snapshot_id = snapshot.clone();
          }
        }
        let viewed = app.viewed_playlist_id();
        let playlist_uri = format!("spotify:playlist:{playlist_id_str}");
        let current_view_is_target = viewed.as_deref() == Some(playlist_id_str.as_str())
          || viewed.as_deref() == Some(playlist_uri.as_str());
        if let Some(t) = track {
          let mut pl_item: PlaylistItem = serde_json::from_value(serde_json::json!({
            "added_at": null,
            "added_by": null,
            "is_local": false,
            "item": null
          }))
          .expect("empty PlaylistItem");
          pl_item.added_at = Some(chrono::Utc::now());
          pl_item.item = Some(PlayableItem::Track(*t));
          if current_view_is_target {
            if let Some(page) = app.playlist_tracks.as_mut() {
              if !page
                .items
                .iter()
                .any(|it| playlist_item_uri(it).as_deref() == Some(uri.as_str()))
              {
                page.items.push(pl_item.clone());
                page.total = page.total.saturating_add(1);
              }
            }
          }
          if let Ok(mut pc) = self.playlist_cache.write() {
            pc.append_item(&playlist_id_str, pl_item, snapshot);
          }
          self.sync_playlist_uris(&mut app);
          app.mark_dirty();
        } else {
          let cached_total = self
            .playlist_cache
            .read()
            .ok()
            .and_then(|pc| pc.lookup(&playlist_id_str).map(|e| e.total));
          drop(app);
          if let Some(old_total) = cached_total {
            self.pace().await;
            if let Ok(tail) = self
              .spotify
              .playlist_items_manual(
                playlist_id,
                None,
                Some(Market::FromToken),
                Some(1),
                Some(old_total),
              )
              .await
            {
              if let Some(pl_item) = tail.items.into_iter().next() {
                if let Ok(mut pc) = self.playlist_cache.write() {
                  pc.append_item(&playlist_id_str, pl_item, snapshot);
                }
              }
            }
          }
          let mut app = self.app.lock().await;
          self.sync_playlist_uris(&mut app);
          app.mark_dirty();
        }
      }
      Err(e) => {
        self.handle_error(anyhow!(e)).await;
      }
    }
  }

  pub(super) async fn remove_track_from_playlist(&mut self, uri: String, playlist_id: String) {
    let Some(item) = playable_from_uri(&uri) else {
      return;
    };
    let Ok(playlist_id) = PlaylistId::from_id_or_uri(&playlist_id) else {
      return;
    };
    let playlist_id_str = playlist_id.id().to_string();
    match self
      .spotify
      .playlist_remove_all_occurrences_of_items(playlist_id, vec![item], None)
      .await
    {
      Ok(result) => {
        let snapshot = result.snapshot_id;
        let mut app = self.app.lock().await;
        if let Ok(mut pc) = self.playlist_cache.write() {
          pc.remove_item(&playlist_id_str, &uri, snapshot.clone());
        }
        if let Some(page) = app.playlists.as_mut() {
          if let Some(pl) = page.items.iter_mut().find(|p| p.id.id() == playlist_id_str) {
            pl.items.total = pl.items.total.saturating_sub(1);
            pl.snapshot_id = snapshot;
          }
        }
        self.sync_playlist_uris(&mut app);
        if app.track_table.context == Some(crate::app::TrackTableContext::MyPlaylists) {
          app.remove_track_from_table(&uri);
          if let Some(page) = app.playlist_tracks.as_mut() {
            let before = page.items.len();
            page
              .items
              .retain(|item| playlist_item_uri(item).as_deref() != Some(uri.as_str()));
            let cut = before - page.items.len();
            page.total = page.total.saturating_sub(cut as u32);
          }
        }
        app.mark_dirty();
      }
      Err(e) => {
        self.handle_error(anyhow!(e)).await;
      }
    }
  }

  /// Mirror the playlist cache into the app so the drawing layer can mark
  /// "already in playlist" rows without touching the filesystem or the API.
  /// For-you playlists (Spotify-made mixes) are excluded: the ✓ means "in one
  /// of MY playlists", and a mix's own tracks would otherwise all match.
  pub(super) fn sync_playlist_uris(&self, app: &mut App) {
    let for_you_ids: Vec<String> = app
      .made_for_you_custom
      .iter()
      .flat_map(|(_, id)| {
        let bare = id
          .strip_prefix("spotify:playlist:")
          .unwrap_or(id)
          .to_string();
        [id.clone(), bare]
      })
      .collect();
    if let Ok(pc) = self.playlist_cache.read() {
      app.playlist_uri_map = pc
        .map
        .iter()
        .filter(|(id, _)| !for_you_ids.contains(id))
        .map(|(id, entry)| {
          (
            id.clone(),
            entry.items.iter().filter_map(playlist_item_uri).collect(),
          )
        })
        .collect();
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  fn test_network(app: &Arc<Mutex<App>>) -> Network<'_> {
    let spotify = AuthCodePkceSpotify::with_config(
      Credentials::default(),
      OAuth {
        redirect_uri: "http://localhost:8888".to_string(),
        scopes: std::collections::HashSet::new(),
        ..Default::default()
      },
      Config {
        token_cached: false,
        ..Default::default()
      },
    );
    Network::new(spotify, ClientConfig::default(), app)
  }

  fn mock_track_json(i: usize) -> serde_json::Value {
    json!({
      "id": format!("mocktrack{}", i),
      "uri": format!("spotify:track:mocktrack{}", i),
      "name": format!("Mock Song {}", i),
      "track_number": i + 1,
      "disc_number": 1,
      "duration_ms": 200_000,
      "explicit": false,
      "is_playable": true,
      "is_local": false,
      "popularity": 0,
      "preview_url": null,
      "type": "track",
      "external_ids": {},
      "external_urls": {},
      "href": null,
      "artists": [],
      "album": {
        "id": "mockalbum0",
        "uri": "spotify:album:mockalbum0",
        "name": "Mock Album",
        "artists": [],
        "available_markets": [],
        "external_urls": {},
        "href": null,
        "images": [],
        "release_date": "2024-01-01",
        "release_date_precision": "day",
        "album_type": "album",
        "type": "album",
      },
    })
  }

  /// Build a Page<SavedTrack> of 20 items for the given page offset.
  fn mock_sidebar_playlist(id: &str) -> rspotify::model::SimplifiedPlaylist {
    serde_json::from_value(json!({
      "collaborative": false,
      "external_urls": {},
      "href": format!("spotify:playlist:{id}"),
      "id": id,
      "images": [],
      "name": format!("Mock {id}"),
      "owner": {
        "display_name": "Mock User",
        "external_urls": {},
        "followers": null,
        "href": "spotify:user:mockuser",
        "id": "mockuser",
        "images": [],
      },
      "public": null,
      "snapshot_id": "snap",
      "tracks": { "href": "", "total": 1 },
      "type": "playlist",
    }))
    .unwrap()
  }

  fn mock_playlist_items(range: std::ops::Range<usize>) -> Vec<PlaylistItem> {
    range
      .map(|i| {
        serde_json::from_value(json!({
          "added_at": null,
          "added_by": null,
          "is_local": false,
          "track": mock_track_json(i),
        }))
        .unwrap()
      })
      .collect()
  }

  fn mock_items_page(items: Vec<PlaylistItem>, total: u32) -> Page<PlaylistItem> {
    Page {
      href: String::new(),
      items,
      limit: 50,
      next: None,
      offset: 0,
      previous: None,
      total,
    }
  }

  #[test]
  fn unavailable_tracks_do_not_count_toward_playback_offsets() {
    let app = Arc::new(Mutex::new(App::default()));
    let mut network = test_network(&app);

    let mut blocked = mock_track_json(1);
    blocked["is_playable"] = serde_json::Value::Bool(false);
    let item = |track: serde_json::Value| -> PlaylistItem {
      serde_json::from_value(json!({
        "added_at": null,
        "added_by": null,
        "is_local": false,
        "track": track,
      }))
      .unwrap()
    };
    let page = Page {
      href: String::new(),
      items: vec![
        item(mock_track_json(0)),
        item(blocked),
        item(mock_track_json(2)),
      ],
      limit: 3,
      next: None,
      offset: 0,
      previous: None,
      total: 3,
    };

    let rt = tokio::runtime::Builder::new_current_thread()
      .enable_all()
      .build()
      .unwrap();
    rt.block_on(async {
      network.set_playlist_tracks_to_table(&page, false).await;
    });
    let app = app.try_lock().unwrap();
    assert_eq!(app.track_table.tracks.len(), 3);
    assert_eq!(app.track_table_raw_index, vec![0, 1, 1]);
    assert_eq!(app.track_table.tracks[0].name, "Mock Song 0");
    assert_eq!(app.track_table.tracks[1].name, "— Unavailable —");
    assert_eq!(app.track_table.tracks[2].name, "Mock Song 2");
  }

  #[test]
  fn non_track_items_keep_their_playback_slot() {
    let app = Arc::new(Mutex::new(App::default()));
    let mut network = test_network(&app);

    let item = |track: serde_json::Value| -> PlaylistItem {
      serde_json::from_value(json!({
        "added_at": null,
        "added_by": null,
        "is_local": false,
        "track": track,
      }))
      .unwrap()
    };
    let not_a_track: PlaylistItem = serde_json::from_value(json!({
      "added_at": null,
      "added_by": null,
      "is_local": false,
      "track": null,
    }))
    .unwrap();
    let page = Page {
      href: String::new(),
      items: vec![
        item(mock_track_json(0)),
        not_a_track,
        item(mock_track_json(2)),
      ],
      limit: 3,
      next: None,
      offset: 0,
      previous: None,
      total: 3,
    };

    let rt = tokio::runtime::Builder::new_current_thread()
      .enable_all()
      .build()
      .unwrap();
    rt.block_on(async {
      network.set_playlist_tracks_to_table(&page, false).await;
    });
    let app = app.try_lock().unwrap();
    assert_eq!(app.track_table.tracks.len(), 3);
    assert_eq!(app.track_table_raw_index, vec![0, 1, 2]);
    assert_eq!(app.track_table.tracks[0].name, "Mock Song 0");
    assert_eq!(app.track_table.tracks[1].name, "— Unavailable —");
    assert_eq!(app.track_table.tracks[2].name, "Mock Song 2");
  }

  #[test]
  fn opening_cached_playlist_dispatches_background_reconcile() {
    let app = Arc::new(Mutex::new(App::default()));
    let mut network = test_network(&app);
    let dir = std::env::temp_dir().join(format!(
      "sptune_bk_{}_{:?}",
      std::process::id(),
      std::thread::current().id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    network
      .playlist_cache
      .write()
      .unwrap()
      .set_path(dir.join("playlist_cache.json"));

    let item: PlaylistItem = serde_json::from_value(json!({
      "added_at": "2026-01-01T00:00:00Z",
      "added_by": null,
      "is_local": false,
      "track": mock_track_json(0),
    }))
    .unwrap();
    network.playlist_cache.write().unwrap().update(
      "spotify:playlist:test",
      vec![item],
      1,
      0,
      false,
    );

    let (tx, rx) = std::sync::mpsc::channel();
    app.try_lock().unwrap().io_tx = Some(tx);

    let rt = tokio::runtime::Builder::new_current_thread()
      .enable_all()
      .build()
      .unwrap();
    rt.block_on(async {
      network
        .get_playlist_tracks("spotify:playlist:test".to_string(), 0)
        .await;
    });

    let dispatched: Vec<IoEvent> = rx.try_iter().collect();
    assert!(
      dispatched.iter().any(
        |e| matches!(e, IoEvent::ReconcilePlaylistTracks(id) if id == "spotify:playlist:test")
      ),
      "opening a cached playlist must dispatch a background reconcile"
    );
    let _ = std::fs::remove_dir_all(&dir);
  }

  #[test]
  fn partial_cached_playlist_dispatches_load_all_on_open() {
    let dir = std::env::temp_dir().join(format!(
      "sptune-partial-cache-{}",
      std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos()
    ));
    let _ = std::fs::create_dir_all(&dir);
    let app = Arc::new(Mutex::new(App::default()));
    let mut network = test_network(&app);
    network
      .playlist_cache
      .write()
      .unwrap()
      .set_path(dir.join("playlist_cache.json"));

    let item: PlaylistItem = serde_json::from_value(json!({
      "added_at": null,
      "added_by": null,
      "is_local": false,
      "item": null
    }))
    .unwrap();
    network.playlist_cache.write().unwrap().update(
      "spotify:playlist:partial",
      vec![item],
      351,
      0,
      false,
    );

    let (tx, rx) = std::sync::mpsc::channel();
    app.try_lock().unwrap().io_tx = Some(tx);

    let rt = tokio::runtime::Builder::new_current_thread()
      .enable_all()
      .build()
      .unwrap();
    rt.block_on(async {
      network
        .get_playlist_tracks("spotify:playlist:partial".to_string(), 0)
        .await;
    });

    let dispatched: Vec<IoEvent> = rx.try_iter().collect();
    assert!(
      dispatched.iter().any(
        |e| matches!(e, IoEvent::LoadAllPlaylistItems(id) if id == "spotify:playlist:partial")
      ),
      "opening a partial cached playlist must resume LoadAllPlaylistItems"
    );
    let _ = std::fs::remove_dir_all(&dir);
  }

  /// One sidebar playlist for view-guard tests (bare id; uri() -> full URI).
  #[test]
  fn stale_first_page_updates_cache_only() {
    let app = Arc::new(Mutex::new(App::default()));
    let mut network = test_network(&app);
    let dir = std::env::temp_dir().join(format!(
      "sptune_bk_{}_{:?}",
      std::process::id(),
      std::thread::current().id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    network
      .playlist_cache
      .write()
      .unwrap()
      .set_path(dir.join("playlist_cache.json"));
    {
      let mut guard = app.try_lock().unwrap();
      guard.track_table.context = Some(TrackTableContext::MyPlaylists);
      guard.playlists = Some(Page {
        href: String::new(),
        items: vec![mock_sidebar_playlist("B")],
        limit: 50,
        next: None,
        offset: 0,
        previous: None,
        total: 1,
      });
      guard.active_playlist_index = Some(0);
      guard.playlist_tracks = Some(mock_items_page(mock_playlist_items(0..3), 3));
    }

    let rt = tokio::runtime::Builder::new_current_thread()
      .enable_all()
      .build()
      .unwrap();
    rt.block_on(async {
      network
        .apply_playlist_tracks(
          "spotify:playlist:A",
          mock_items_page(mock_playlist_items(100..103), 3),
          0,
        )
        .await;
    });
    let guard = app.try_lock().unwrap();
    let shown = guard.playlist_tracks.as_ref().unwrap();
    assert_eq!(shown.items.len(), 3);
    assert_eq!(
      playlist_item_uri(&shown.items[0]).as_deref(),
      Some("spotify:track:mocktrack0")
    );
    assert_eq!(
      network
        .playlist_cache
        .write()
        .unwrap()
        .lookup("spotify:playlist:A")
        .unwrap()
        .items
        .len(),
      3
    );
    assert!(guard.fill_target.is_none());
    drop(guard);
    let _ = std::fs::remove_dir_all(&dir);
  }

  #[test]
  #[cfg_attr(miri, ignore = "3x 100-track JSON writes exceed Miri timeout")]
  fn overlapping_pages_converge_without_dupes() {
    let app = Arc::new(Mutex::new(App::default()));
    let mut network = test_network(&app);
    let dir = std::env::temp_dir().join(format!(
      "sptune_bk_{}_{:?}",
      std::process::id(),
      std::thread::current().id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    network
      .playlist_cache
      .write()
      .unwrap()
      .set_path(dir.join("playlist_cache.json"));
    {
      let mut guard = app.try_lock().unwrap();
      guard.track_table.context = Some(TrackTableContext::MyPlaylists);
      guard.playlists = Some(Page {
        href: String::new(),
        items: vec![mock_sidebar_playlist("A")],
        limit: 50,
        next: None,
        offset: 0,
        previous: None,
        total: 1,
      });
      guard.active_playlist_index = Some(0);
    }

    let rt = tokio::runtime::Builder::new_current_thread()
      .enable_all()
      .build()
      .unwrap();
    rt.block_on(async {
      network
        .apply_playlist_tracks(
          "spotify:playlist:A",
          mock_items_page(mock_playlist_items(0..50), 120),
          0,
        )
        .await;
      let page50 = mock_items_page(mock_playlist_items(50..100), 120);
      network
        .apply_playlist_tracks("spotify:playlist:A", page50.clone(), 50)
        .await;
      network
        .apply_playlist_tracks("spotify:playlist:A", page50, 50)
        .await;
    });
    let guard = app.try_lock().unwrap();
    assert_eq!(guard.playlist_tracks.as_ref().unwrap().items.len(), 100);
    assert_eq!(
      network
        .playlist_cache
        .read()
        .unwrap()
        .lookup("spotify:playlist:A")
        .unwrap()
        .items
        .len(),
      100
    );
    drop(guard);
    let _ = std::fs::remove_dir_all(&dir);
  }

  #[test]
  fn reconcile_probes_each_playlist_once_per_launch() {
    let app = Arc::new(Mutex::new(App::default()));
    let mut network = test_network(&app);
    let dir = std::env::temp_dir().join(format!(
      "sptune_bk_{}_{:?}",
      std::process::id(),
      std::thread::current().id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    {
      let mut pc = network.playlist_cache.write().unwrap();
      pc.set_path(dir.join("playlist_cache.json"));
      pc.update(
        "spotify:playlist:test",
        mock_playlist_items(0..1),
        1,
        0,
        false,
      );
      pc.set_snapshot("spotify:playlist:test", "snap-old".to_string());
    }
    network
      .probed_playlists
      .insert("spotify:playlist:test".to_string());

    let rt = tokio::runtime::Builder::new_current_thread()
      .enable_all()
      .build()
      .unwrap();
    let changed = rt.block_on(async {
      network
        .reconcile_playlist_tracks("spotify:playlist:test", None)
        .await
    });
    assert!(!changed);
    let mut fresh = test_network(&app);
    let missing = rt.block_on(async {
      fresh
        .reconcile_playlist_tracks("spotify:playlist:nope", None)
        .await
    });
    assert!(!missing);
    assert!(fresh.probed_playlists.contains("spotify:playlist:nope"));
    let _ = std::fs::remove_dir_all(&dir);
  }

  #[test]
  fn diff_playlist_pages_detects_new_removed_and_snapshot_changes() {
    let mk = |id: &str, name: &str, snap: &str, total: u32| -> SimplifiedPlaylist {
      serde_json::from_value(serde_json::json!({
        "collaborative": false,
        "external_urls": {},
        "href": "",
        "id": id,
        "images": [],
        "name": name,
        "owner": { "external_urls": {}, "href": "", "id": "u1", "type": "user", "uri": "spotify:user:u1" },
        "public": false,
        "snapshot_id": snap,
        "tracks": { "href": "", "total": total },
        "type": "playlist",
        "uri": format!("spotify:playlist:{id}")
      }))
      .expect("valid SimplifiedPlaylist")
    };
    let a1 = mk("37i9dQZF1DXcBWIGoYBM5M", "A", "snap1", 10);
    let b1 = mk("37i9dQZF1DX0XUsuxWHRQd", "B", "snap2", 20);
    assert_eq!(
      diff_playlist_pages(&[a1.clone(), b1.clone()], &[a1.clone(), b1.clone()]),
      (false, vec![])
    );
    assert_eq!(
      diff_playlist_pages(&[b1.clone(), a1.clone()], &[a1.clone(), b1.clone()]),
      (false, vec![])
    );

    let b2 = mk("37i9dQZF1DX0XUsuxWHRQd", "B", "snap3", 21);
    assert_eq!(
      diff_playlist_pages(&[a1.clone(), b1.clone()], &[a1.clone(), b2.clone()]),
      (true, vec!["37i9dQZF1DX0XUsuxWHRQd".to_string()])
    );

    let a_renamed = mk("37i9dQZF1DXcBWIGoYBM5M", "A-renamed", "snap1", 10);
    assert_eq!(
      diff_playlist_pages(std::slice::from_ref(&a1), &[a_renamed]),
      (true, vec![])
    );

    assert_eq!(
      diff_playlist_pages(&[a1.clone(), b1], &[a1]),
      (true, vec![])
    );
  }
}
