use super::*;

impl App {
  pub fn current_sort_key(&self) -> Option<String> {
    match self.track_table.context {
      Some(TrackTableContext::MyPlaylists)
      | Some(TrackTableContext::PlaylistSearch)
      | Some(TrackTableContext::MadeForYou) => self
        .active_playlist_id
        .as_ref()
        .map(|id| format!("playlist:{id}"))
        .or_else(|| {
          self
            .active_playlist_index
            .and_then(|idx| self.playlists.as_ref().and_then(|p| p.items.get(idx)))
            .map(|p| format!("playlist:{}", p.id.id()))
        }),
      Some(TrackTableContext::SavedTracks) => Some("saved_tracks".to_string()),
      _ => None,
    }
  }

  pub fn apply_saved_sort(&mut self, key: &str, is_playlist: bool) {
    let Some((column, desc)) = self.playlist_sorts.get(key).copied() else {
      self.track_table_sort = None;
      return;
    };
    self.track_table_sort = Some((column, desc));
    if is_playlist && column == TrackSortColumn::DateAdded {
      self.materialize_date_added();
    } else {
      self.sort_tracks();
    }
  }

  pub fn sort_tracks(&mut self) {
    let Some((column, desc)) = self.track_table_sort else {
      return;
    };
    let selected_id = self.selected_track_id();
    let tracks = std::mem::take(&mut self.track_table.tracks);
    let added_at = std::mem::take(&mut self.track_table_added_at);
    let raw_index = std::mem::take(&mut self.track_table_raw_index);
    let mut order: Vec<usize> = (0..tracks.len()).collect();
    order.sort_by(|&a, &b| {
      let cmp = match column {
        TrackSortColumn::Title => tracks[a].name.cmp(&tracks[b].name),
        TrackSortColumn::Artist => artist_key(&tracks[a]).cmp(&artist_key(&tracks[b])),
        TrackSortColumn::Album => tracks[a].album.name.cmp(&tracks[b].album.name),
        TrackSortColumn::Length => tracks[a]
          .duration
          .num_milliseconds()
          .cmp(&tracks[b].duration.num_milliseconds()),
        TrackSortColumn::DateAdded => match (added_at[a], added_at[b]) {
          (Some(x), Some(y)) => x.cmp(&y),
          (None, Some(_)) => Ordering::Greater,
          (Some(_), None) => Ordering::Less,
          (None, None) => Ordering::Equal,
        },
      };
      let cmp = if desc { cmp.reverse() } else { cmp };
      cmp.then(a.cmp(&b))
    });
    self.track_table.tracks = order.iter().map(|&i| tracks[i].clone()).collect();
    self.track_table_added_at = order.iter().map(|&i| added_at[i]).collect();
    self.track_table_raw_index = if raw_index.len() == tracks.len() {
      order.iter().map(|&i| raw_index[i]).collect()
    } else {
      vec![]
    };
    self.remap_selection_after_reorder(selected_id);
  }

  fn selected_track_id(&self) -> Option<String> {
    self
      .track_table
      .tracks
      .get(self.track_table.selected_index)
      .and_then(|t| t.id.as_ref().map(|id| id.to_string()))
  }

  fn remap_selection_after_reorder(&mut self, selected_id: Option<String>) {
    let Some(selected_id) = selected_id else {
      return;
    };
    if let Some(pos) =
      self.track_table.tracks.iter().position(|t| {
        t.id.as_ref().map(|id| id.to_string()).as_deref() == Some(selected_id.as_str())
      })
    {
      self.track_table.selected_index = pos;
    }
  }

  pub fn materialize_date_added(&mut self) {
    self.date_added_pending = false;
    let Some((column, desc)) = self.track_table_sort else {
      return;
    };
    if column != TrackSortColumn::DateAdded {
      return;
    }
    let selected_id = self.selected_track_id();
    let tracks = std::mem::take(&mut self.track_table.tracks);
    let added_at = std::mem::take(&mut self.track_table_added_at);
    let raw_index = std::mem::take(&mut self.track_table_raw_index);
    let mut order: Vec<usize> = (0..tracks.len()).collect();
    if raw_index.len() == tracks.len() {
      order.sort_by(|&a, &b| raw_index[a].cmp(&raw_index[b]));
      if desc {
        order.reverse();
      }
    }
    self.track_table.tracks = order.iter().map(|&i| tracks[i].clone()).collect();
    self.track_table_added_at = order.iter().map(|&i| added_at[i]).collect();
    self.track_table_raw_index = if raw_index.len() == tracks.len() {
      order.iter().map(|&i| raw_index[i]).collect()
    } else {
      vec![]
    };
    self.remap_selection_after_reorder(selected_id);
  }

  /// Open a playlist directly on the UI thread from the shared cache (<1ms on
  /// RAM hit). Compares the cached snapshot against the sidebar's live
  /// `snapshot_id` so unchanged complete playlists require 0 HTTP requests.
  pub fn open_playlist_instant(&mut self, playlist_id: &str, sidebar_snapshot: Option<&str>) {
    self.playlist_open_gen = self.playlist_open_gen.wrapping_add(1);
    let cached = self.playlist_cache.write().ok().and_then(|mut cache| {
      cache.ensure_playlist_loaded(playlist_id);
      if cache.is_polluted(playlist_id) {
        return None;
      }
      cache
        .lookup(playlist_id)
        .filter(|e| !e.items.is_empty())
        .cloned()
    });

    if let Some(entry) = cached {
      let mut tracks = Vec::with_capacity(entry.items.len());
      let mut added_at = Vec::with_capacity(entry.items.len());
      let mut raw_index = Vec::with_capacity(entry.items.len());
      let mut pos = 0usize;
      for item in &entry.items {
        let counts = match item.item.as_ref() {
          Some(PlayableItem::Track(t)) => t.is_playable != Some(false),
          _ => true,
        };
        if !counts {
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
        if let Some(PlayableItem::Track(t)) = item.item.as_ref() {
          added_at.push(item.added_at);
          tracks.push(t.clone());
          raw_index.push(pos);
        } else {
          let name = match item.item.as_ref() {
            Some(PlayableItem::Episode(e)) => format!("Episode: {}", e.name),
            _ => "— Unavailable —".to_string(),
          };
          let placeholder: FullTrack = serde_json::from_value(serde_json::json!({
            "album": { "artists": [{ "external_urls": {}, "href": null, "id": null, "name": "" }], "external_urls": {}, "href": null, "id": null, "images": [], "name": "" },
            "artists": [{ "external_urls": {}, "href": null, "id": null, "name": "" }],
            "disc_number": 1, "duration_ms": 0, "explicit": false, "external_ids": {}, "external_urls": {}, "href": null, "id": null, "is_local": false, "name": name, "preview_url": null, "track_number": 1, "type": "track", "is_playable": false
          }))
          .unwrap();
          added_at.push(item.added_at);
          tracks.push(placeholder);
          raw_index.push(pos);
        }
        pos += 1;
      }
      let partial = (entry.items.len() as u32) < entry.total;
      let snapshot_matches = self.playlists_refreshed
        && sidebar_snapshot.is_some_and(|s| !s.is_empty() && entry.snapshot == s);
      let page = Page::<PlaylistItem> {
        href: String::new(),
        items: entry.items,
        limit: 0,
        next: None,
        offset: 0,
        previous: None,
        total: entry.total,
      };
      self.track_table.tracks = tracks;
      self.track_table_added_at = added_at;
      self.track_table_raw_index = raw_index;
      self.track_table_sort = None;
      self.selection_engaged = false;
      self.playlist_view = None;
      self.active_playlist_id = Some(playlist_id.to_string());
      self.playlist_tracks = Some(page);
      self.is_fetching_next_page = false;
      self.apply_saved_sort(&format!("playlist:{playlist_id}"), true);
      self.push_navigation_stack(RouteId::TrackTable, ActiveBlock::TrackTable);
      if partial {
        self.fill_target = Some(playlist_id.to_string());
        self.dispatch(IoEvent::LoadAllPlaylistItems(playlist_id.to_string()));
      } else if !snapshot_matches {
        self.fill_target = None;
        self.dispatch(IoEvent::ReconcilePlaylistTracks(playlist_id.to_string()));
      } else {
        self.fill_target = None;
      }
      self.mark_dirty();
    } else {
      // Cache miss: clear stale tracks immediately so the previous playlist's songs never display un...
      self.track_table.tracks.clear();
      self.track_table_added_at.clear();
      self.track_table_raw_index.clear();
      self.track_table.selected_index = 0;
      self.playlist_tracks = None;
      self.active_playlist_id = Some(playlist_id.to_string());
      self.fill_target = None;
      self.push_navigation_stack(RouteId::TrackTable, ActiveBlock::TrackTable);
      self.set_status("Loading playlist...", None);
      self.dispatch(IoEvent::GetPlaylistItems(playlist_id.to_string(), 0));
    }
  }

  pub fn is_playlist_pinned(&self, id: &str) -> bool {
    let bare = id.strip_prefix("spotify:playlist:").unwrap_or(id);
    self.pinned_playlists.iter().any(|p| p == bare)
  }

  pub fn apply_pinned_playlist_order(&mut self) {
    let Some(playlists) = self.playlists.as_mut() else {
      return;
    };
    let pinned = &self.pinned_playlists;
    playlists.items.sort_by_key(|p| {
      pinned
        .iter()
        .position(|id| id == p.id.id())
        .map_or((1usize, 0usize), |pos| (0usize, pos))
    });
    PLAYLIST_ITEMS_CACHE_GEN.fetch_add(1, std::sync::atomic::Ordering::Release);
  }

  pub fn toggle_pin_selected_playlist(&mut self) {
    let Some(selected) = self.selected_playlist_index else {
      return;
    };
    let Some(bare) = self
      .playlists
      .as_ref()
      .and_then(|p| p.items.get(selected))
      .map(|p| p.id.id().to_string())
    else {
      return;
    };
    if let Some(pos) = self.pinned_playlists.iter().position(|id| id == &bare) {
      self.pinned_playlists.remove(pos);
    } else {
      self.pinned_playlists.push(bare.clone());
    }
    self.apply_pinned_playlist_order();
    if let Some(new_idx) = self
      .playlists
      .as_ref()
      .and_then(|p| p.items.iter().position(|it| it.id.id() == bare))
    {
      self.selected_playlist_index = Some(new_idx);
    }
    self.ui_dirty = true;
  }

  pub fn optimistic_add_track_to_playlist(
    &mut self,
    playlist_id: &str,
    uri: &str,
    track: Option<&FullTrack>,
  ) {
    let bare = playlist_id
      .strip_prefix("spotify:playlist:")
      .unwrap_or(playlist_id)
      .to_string();
    let inserted = self
      .playlist_uri_map
      .entry(bare.clone())
      .or_default()
      .insert(uri.to_string());
    if inserted {
      if let Some(page) = self.playlists.as_mut() {
        if let Some(pl) = page.items.iter_mut().find(|p| p.id.id() == bare) {
          pl.items.total = pl.items.total.saturating_add(1);
        }
      }
    }
    let viewed = self.viewed_playlist_id();
    let playlist_uri = format!("spotify:playlist:{bare}");
    let is_viewed =
      viewed.as_deref() == Some(bare.as_str()) || viewed.as_deref() == Some(playlist_uri.as_str());
    if is_viewed {
      if let Some(t) = track {
        let next_idx = self.track_table.tracks.len();
        self.track_table.tracks.push(t.clone());
        self.track_table_added_at.push(Some(Utc::now()));
        self.track_table_raw_index.push(next_idx);
      }
    }
    self.ui_dirty = true;
  }

  pub(super) fn poll_playlist_sync(&mut self) {
    const PLAYLIST_SYNC_SECS: u64 = 15;
    if !self.terminal_focused
      || self.premium_required_blocked
      || self.mock_mode
      || self.library_sync_in_flight
    {
      return;
    }
    if self.last_library_sync_at.elapsed() >= Duration::from_secs(PLAYLIST_SYNC_SECS) {
      self.library_sync_in_flight = true;
      self.last_library_sync_at = Instant::now();
      self.dispatch(IoEvent::SyncPlaylists);
    }
  }

  /// Resolve the playlist uri backing the current track table, honoring the
  /// two entry points: the sidebar (MyPlaylists) and search results
  /// (PlaylistSearch). Returns None when no playlist context is active.
  pub fn track_table_playlist_uri(&self) -> Option<String> {
    if matches!(
      self.track_table.context.as_ref(),
      Some(
        TrackTableContext::MyPlaylists
          | TrackTableContext::PlaylistSearch
          | TrackTableContext::MadeForYou
      )
    ) {
      if let Some(id) = &self.active_playlist_id {
        return Some(if id.starts_with("spotify:") {
          id.clone()
        } else {
          format!("spotify:playlist:{id}")
        });
      }
    }
    let (playlists, index) = match self.track_table.context.as_ref()? {
      TrackTableContext::MyPlaylists => (
        &self.playlists,
        self.active_playlist_index.or(self.selected_playlist_index),
      ),
      TrackTableContext::PlaylistSearch => (
        &self.search_results.playlists,
        self.search_results.selected_playlists_index,
      ),
      _ => return None,
    };
    let playlists = playlists.as_ref()?;
    let index = index
      .unwrap_or(0)
      .min(playlists.items.len().saturating_sub(1));
    playlists.items.get(index).map(|item| item.id.uri())
  }

  /// Bare id of the playlist shown in the track table, if any. Falls back
  /// from the active to the selected sidebar index: keyboard navigation
  /// changes the selection without activating, but the panel is the same.
  pub fn viewed_playlist_id(&self) -> Option<String> {
    if self.track_table.context != Some(TrackTableContext::MyPlaylists) {
      return None;
    }
    let idx = self
      .active_playlist_index
      .or(self.selected_playlist_index)?;
    self
      .playlists
      .as_ref()?
      .items
      .get(idx)
      .map(|pl| pl.id.id().to_string())
  }

  /// Cut one row from the visible track table by full uri (unlike / remove
  /// from playlist). Parallel added_at / raw_index entries go too, so clicks
  /// keep playing the right song; raw indices above the removed raw position
  /// shift down. Returns true when a row was removed.
  pub fn remove_track_from_table(&mut self, uri: &str) -> bool {
    let pre_len = self.track_table.tracks.len();
    let Some(idx) = self
      .track_table
      .tracks
      .iter()
      .position(|t| t.id.as_ref().map(|id| id.uri()).as_deref() == Some(uri))
    else {
      return false;
    };
    let aligned =
      self.track_table_added_at.len() == pre_len && self.track_table_raw_index.len() == pre_len;
    let removed_raw = aligned.then(|| self.track_table_raw_index[idx]);
    self.track_table.tracks.remove(idx);
    if aligned {
      self.track_table_added_at.remove(idx);
      self.track_table_raw_index.remove(idx);
      if let Some(p) = removed_raw {
        for r in self.track_table_raw_index.iter_mut() {
          if *r > p {
            *r -= 1;
          }
        }
      }
    }
    let len = self.track_table.tracks.len();
    self.track_table.selected_index = if len == 0 {
      0
    } else {
      self.track_table.selected_index.min(len - 1)
    };
    true
  }

  /// URI of the track the add-to-playlist picker was opened for: the
  /// currently selected row of the active song list.
  pub fn selected_track_uri(&self) -> Option<String> {
    match self.get_current_route().active_block {
      ActiveBlock::TrackTable => self
        .track_table
        .tracks
        .get(self.track_table.selected_index)
        .and_then(|t| t.id.as_ref().map(|id| id.uri())),
      ActiveBlock::AlbumTracks => {
        if let Some(simplified) = &self.selected_album_simplified {
          simplified
            .tracks
            .items
            .get(simplified.selected_index)
            .and_then(|t| t.id.as_ref().map(|id| id.uri()))
        } else {
          self
            .selected_album_full
            .as_ref()
            .and_then(|full| full.album.tracks.items.get(full.selected_index))
            .and_then(|t| t.id.as_ref().map(|id| id.uri()))
        }
      }
      _ => None,
    }
  }

  /// Open the add-to-playlist picker for the selected track (no-op when no
  /// track is selected or the feature is disabled).
  pub fn open_add_to_playlist(&mut self) {
    if !self.user_config.behavior.enable_add_to_playlist {
      return;
    }
    let Some(uri) = self.selected_track_uri() else {
      return;
    };
    self.pending_track = match self.get_current_route().active_block {
      ActiveBlock::TrackTable => self
        .track_table
        .tracks
        .get(self.track_table.selected_index)
        .cloned(),
      _ => None,
    };
    self.pending_track_uri = Some(uri);
    self.playlist_picker_index = 0;
    self.naming_playlist = false;
    self.new_playlist_name.clear();
    self.push_navigation_stack(
      RouteId::Dialog,
      ActiveBlock::Dialog(DialogContext::AddToPlaylist),
    );
  }

  pub fn prompt_remove_selected_track_from_playlist(&mut self) {
    if !self.user_config.behavior.enable_remove_from_playlist {
      return;
    }
    let Some(track_uri) = self.selected_track_uri() else {
      return;
    };
    let Some(playlist_uri) = self.track_table_playlist_uri() else {
      return;
    };
    let track_name = self
      .track_table
      .tracks
      .get(self.track_table.selected_index)
      .map(|t| t.name.clone())
      .unwrap_or_default();
    let playlist_name = self
      .playlists
      .as_ref()
      .and_then(|p| {
        let idx = self
          .selected_playlist_index
          .or(self.active_playlist_index)?;
        p.items.get(idx).map(|pl| pl.name.clone())
      })
      .unwrap_or_default();
    self.pending_remove_track_uri = Some(track_uri);
    self.pending_remove_playlist_id = Some(playlist_uri);
    self.pending_remove_track_name = Some(track_name);
    self.pending_remove_playlist_name = Some(playlist_name);
    self.confirm = false;
    self.push_navigation_stack(
      RouteId::Dialog,
      ActiveBlock::Dialog(DialogContext::ConfirmRemoveFromPlaylist),
    );
  }

  pub fn confirm_pending_remove(&mut self) {
    if self
      .last_remove_time
      .map(|t| t.elapsed() < Duration::from_secs(5))
      .unwrap_or(false)
    {
      self.pending_remove_track_uri = None;
      self.pending_remove_playlist_id = None;
      self.pending_remove_track_name = None;
      self.pending_remove_playlist_name = None;
      return;
    }
    if let (Some(uri), Some(pid)) = (
      self.pending_remove_track_uri.take(),
      self.pending_remove_playlist_id.take(),
    ) {
      self.pending_remove_track_name = None;
      self.pending_remove_playlist_name = None;
      self.last_remove_time = Some(Instant::now());
      self.dispatch(IoEvent::RemoveTrackFromPlaylist(uri, pid));
    }
  }

  /// True when the uri appears in any cached playlist other than `exclude`
  /// (the playlist currently being viewed).
  pub fn playlist_contains(&self, uri: &str, exclude: Option<&str>) -> bool {
    self
      .playlist_uri_map
      .iter()
      .any(|(id, uris)| uris.contains(uri) && exclude.map(|e| e != id).unwrap_or(true))
  }

  pub fn is_in_any_playlist(&self, uri: &str) -> bool {
    self.playlist_contains(uri, None)
  }

  pub fn playlists_containing(&self, uri: &str) -> Vec<String> {
    let mut names: Vec<String> = self
      .playlist_uri_map
      .iter()
      .filter(|(_, uris)| uris.contains(uri))
      .filter_map(|(id, _)| {
        self
          .playlists
          .as_ref()?
          .items
          .iter()
          .find(|p| p.id.to_string() == *id || p.id.uri() == *id)
          .map(|p| p.name.clone())
      })
      .collect();
    names.sort();
    names.dedup();
    names
  }

  pub fn open_add_to_playlist_for_uri(&mut self, uri: String) {
    if !self.user_config.behavior.enable_add_to_playlist {
      return;
    }
    self.pending_track =
      self
        .current_playback_context
        .as_ref()
        .and_then(|c| match c.item.as_ref() {
          Some(PlayableItem::Track(t))
            if t.id.as_ref().map(|id| id.uri()).as_deref() == Some(uri.as_str()) =>
          {
            Some(t.clone())
          }
          _ => None,
        });
    self.pending_track_uri = Some(uri);
    self.playlist_picker_index = 0;
    self.naming_playlist = false;
    self.new_playlist_name.clear();
    self.push_navigation_stack(
      RouteId::Dialog,
      ActiveBlock::Dialog(DialogContext::AddToPlaylist),
    );
  }

  pub fn expand_made_for_you(&mut self, index: usize) {
    self.track_table.context = Some(TrackTableContext::MadeForYou);
    self.playlist_offset = 0;
    self.made_for_you_offset = 0;
    if let Some(playlist_id) = self.made_for_you_playlist_id(index) {
      self.dispatch(IoEvent::GetMadeForYouPlaylistItems(playlist_id, 0));
    }
  }

  /// Add the playlist the user pasted into the search box to "For you".
  /// If an entry with `id` already exists (e.g. placeholder) and `name` is
  /// non-empty, update its display name in place.
  pub fn add_pasted_playlist_to_for_you(&mut self, name: String, id: String) {
    if let Some(entry) = self
      .made_for_you_custom
      .iter_mut()
      .find(|(_, existing)| existing == &id)
    {
      if !name.is_empty() {
        entry.0 = name;
      }
      return;
    }
    let display = if name.is_empty() { id.clone() } else { name };
    self.made_for_you_custom.push((display, id));
  }

  /// Extract a Spotify playlist ID from a `https://open.spotify.com/playlist/<id>`
  /// URL or `spotify:playlist:<id>` URI.
  pub fn extract_playlist_id(raw: &str) -> Option<String> {
    let s = raw.trim();
    if let Some(rest) = s.strip_prefix("spotify:playlist:") {
      let id = rest.split([':', '?', '#']).next()?.trim();
      return (!id.is_empty()).then(|| id.to_string());
    }
    if let Some(pos) = s.find("open.spotify.com/playlist/") {
      let after = &s[pos + "open.spotify.com/playlist/".len()..];
      let id = after.split(['/', '?', '#']).next()?.trim();
      return (!id.is_empty()).then(|| id.to_string());
    }
    None
  }

  /// Maximum clipboard paste payload size in bytes (64 KiB).
  pub const MAX_PASTE_BYTES: usize = 64 * 1024;
  /// Maximum unique playlist IDs accepted from a single paste.
  pub const MAX_PASTE_PLAYLIST_IDS: usize = 50;
  /// Maximum total custom "For you" playlist entries / pending lookups.
  pub const MAX_FOR_YOU_CUSTOM: usize = 200;

  /// Extract all unique Spotify playlist IDs from whitespace/comma/semicolon-separated text.
  /// Input is capped at [`Self::MAX_PASTE_BYTES`] and results at [`Self::MAX_PASTE_PLAYLIST_IDS`].
  pub fn extract_playlist_ids(raw: &str) -> Vec<String> {
    let capped = if raw.len() > Self::MAX_PASTE_BYTES {
      let mut end = Self::MAX_PASTE_BYTES;
      while end > 0 && !raw.is_char_boundary(end) {
        end -= 1;
      }
      &raw[..end]
    } else {
      raw
    };
    let mut seen = HashSet::new();
    let mut ids = Vec::new();
    for token in capped.split(|c: char| c.is_whitespace() || matches!(c, ',' | ';')) {
      if let Some(id) = Self::extract_playlist_id(token) {
        if seen.insert(id.clone()) {
          ids.push(id);
          if ids.len() >= Self::MAX_PASTE_PLAYLIST_IDS {
            break;
          }
        }
      }
    }
    ids
  }

  /// Parse one or more pasted playlist links/URIs and pin them into "For you".
  /// A single link also opens immediately; multiple links stay in "For you" and
  /// resolve each playlist's display name in the background.
  pub fn paste_playlist_to_for_you(&mut self, raw: &str) -> bool {
    if raw.len() > Self::MAX_PASTE_BYTES {
      return false;
    }
    let ids = Self::extract_playlist_ids(raw);
    if ids.is_empty() {
      return false;
    }
    let mut accepted = Vec::new();
    for id in ids {
      let exists = self
        .made_for_you_custom
        .iter()
        .any(|(_, existing)| existing == &id);
      if !exists && self.made_for_you_custom.len() >= Self::MAX_FOR_YOU_CUSTOM {
        break;
      }
      self.add_pasted_playlist_to_for_you(String::new(), id.clone());
      accepted.push(id);
    }
    if accepted.is_empty() {
      return false;
    }
    if let Some(pos) = self
      .made_for_you_custom
      .iter()
      .position(|(_, existing)| existing == &accepted[0])
    {
      self.made_for_you_index = pos;
    }
    for id in accepted {
      self.dispatch(IoEvent::ResolveForYouPlaylistName(id));
    }
    true
  }

  /// Read the system clipboard and pin any Spotify playlist link into "For you".
  pub fn paste_clipboard_to_for_you(&mut self) {
    if self.clipboard.is_none() {
      self.clipboard = Clipboard::new().ok();
    }
    let text = self
      .clipboard
      .as_mut()
      .and_then(|cb| cb.get_text().ok())
      .unwrap_or_default();
    if text.len() > Self::MAX_PASTE_BYTES {
      self.handle_error(anyhow!(
        "Clipboard paste exceeds maximum size of {} bytes",
        Self::MAX_PASTE_BYTES
      ));
      return;
    }
    if !self.paste_playlist_to_for_you(&text) {
      self.handle_error(anyhow!(
        "Clipboard does not contain a Spotify playlist URL or URI (expected open.spotify.com/playlist/... or spotify:playlist:...)"
      ));
    }
  }

  /// Remove a pasted playlist from "For you".
  pub fn remove_pasted_playlist_from_for_you(&mut self, index: usize) {
    if index < self.made_for_you_custom.len() {
      self.made_for_you_custom.remove(index);
      if self.made_for_you_custom.is_empty() {
        self.made_for_you_index = 0;
      } else {
        self.made_for_you_index = self
          .made_for_you_index
          .min(self.made_for_you_custom.len() - 1);
      }
    }
  }

  /// Total number of rows in the "For you" list.
  pub fn made_for_you_len(&self) -> usize {
    self.made_for_you_custom.len()
  }

  pub fn made_for_you_name(&self, index: usize) -> Option<String> {
    self
      .made_for_you_custom
      .get(index)
      .map(|(name, _)| name.clone())
  }

  pub fn made_for_you_playlist_id(&self, index: usize) -> Option<String> {
    self
      .made_for_you_custom
      .get(index)
      .map(|(_, id)| id.clone())
  }

  /// The in-playlist search bar is only meaningful on a playlist track table.
  pub fn playlist_search_active(&self) -> bool {
    matches!(
      self.track_table.context,
      Some(TrackTableContext::MyPlaylists | TrackTableContext::PlaylistSearch)
    ) && self.playlist_filter.is_some()
  }

  /// Client-side filter predicate for the in-playlist search bar: a track
  /// matches when the (lowercased) query is a substring of title or any artist
  /// name. Empty query matches all.
  pub fn track_matches_needle(track: &FullTrack, needle: &str) -> bool {
    track.name.to_lowercase().contains(needle)
      || track
        .artists
        .iter()
        .any(|a| a.name.to_lowercase().contains(needle))
  }

  pub fn playlist_filter_matches(&self, track: &FullTrack) -> bool {
    let needle = match self.playlist_filter.as_deref() {
      Some(q) if !q.is_empty() => q.to_lowercase(),
      _ => return true,
    };
    Self::track_matches_needle(track, &needle)
      || fuzzy_match_score(&track.name, &needle).is_some()
      || track
        .artists
        .iter()
        .any(|a| fuzzy_match_score(&a.name, &needle).is_some())
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn extract_playlist_ids_deduplicates_and_caps() {
    let dup_input = "spotify:playlist:aaa spotify:playlist:bbb spotify:playlist:aaa \
                     https://open.spotify.com/playlist/bbb?si=1 spotify:playlist:ccc";
    assert_eq!(
      App::extract_playlist_ids(dup_input),
      vec!["aaa", "bbb", "ccc"]
    );

    let many: String = (0..80)
      .map(|i| format!("spotify:playlist:id{i}"))
      .collect::<Vec<_>>()
      .join(" ");
    let extracted = App::extract_playlist_ids(&many);
    assert_eq!(extracted.len(), App::MAX_PASTE_PLAYLIST_IDS);
    assert_eq!(extracted[0], "id0");
    assert_eq!(extracted[App::MAX_PASTE_PLAYLIST_IDS - 1], "id49");
  }

  #[test]
  fn paste_playlist_rejects_oversized_input_and_bounds_queue() {
    let (tx, rx) = std::sync::mpsc::channel();
    let mut app = App::new(tx, UserConfig::new(), SystemTime::now());

    let oversized = format!(
      "{} spotify:playlist:validid",
      "x".repeat(App::MAX_PASTE_BYTES + 1)
    );
    assert!(!app.paste_playlist_to_for_you(&oversized));
    assert!(app.made_for_you_custom.is_empty());
    assert!(rx.try_recv().is_err());

    for batch in 0..6 {
      let links: String = (0..App::MAX_PASTE_PLAYLIST_IDS)
        .map(|i| format!("spotify:playlist:b{batch}_{i}"))
        .collect::<Vec<_>>()
        .join(" ");
      let _ = app.paste_playlist_to_for_you(&links);
    }
    assert_eq!(app.made_for_you_custom.len(), App::MAX_FOR_YOU_CUSTOM);
    let dispatched: Vec<_> = rx.try_iter().collect();
    assert_eq!(dispatched.len(), App::MAX_FOR_YOU_CUSTOM);
  }
}
