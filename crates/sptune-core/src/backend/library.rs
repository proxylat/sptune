use super::*;

impl<'a> Network<'a> {
  pub(super) async fn get_user(&mut self) {
    let cached = self
      .library_cache
      .get_typed::<PrivateUser>("profile")
      .and_then(|(users, _)| users.into_iter().next());
    if cached.is_some() {
      self.app.lock().await.user = cached;
      return;
    }
    let mut res = self.spotify.current_user().await;
    if let Err(ref e) = res {
      let msg = format!("{e:?}");
      if msg.contains("502") || msg.contains("503") || msg.contains("504") {
        tokio::time::sleep(Duration::from_millis(300)).await;
        res = self.spotify.current_user().await;
      }
    }
    match res {
      Ok(user) => {
        self
          .library_cache
          .put("profile", std::slice::from_ref(&user), 1);
        let mut app = self.app.lock().await;
        app.user = Some(user);
      }
      Err(e) => {
        let err = self
          .error_with_probe(e, "https://api.spotify.com/v1/me")
          .await;
        self.handle_error(err).await;
      }
    }
  }

  pub(super) async fn refresh_user(&mut self) {
    self.library_cache.remove("profile");
    self.get_user().await;
  }

  pub(super) async fn current_user_saved_tracks_contains(&mut self, ids: Vec<String>) {
    let now = Instant::now();
    self
      .saved_checked
      .retain(|_, checked_at| now.duration_since(*checked_at) < SAVED_CHECK_TTL);
    let fresh: Vec<String> = ids
      .into_iter()
      .filter(|id| !self.saved_checked.contains_key(id))
      .collect();
    if fresh.is_empty() {
      return;
    }
    let library_ids = fresh
      .iter()
      .map(|id| LibraryId::Track(TrackId::from_id_or_uri(id).unwrap()));
    if let Ok(is_saved_vec) = self.spotify.library_contains(library_ids).await {
      let mut app = self.app.lock().await;
      if apply_saved_flags(&mut app.liked_song_ids_set, &fresh, &is_saved_vec) {
        app.ui_dirty = true;
      }
      for id in &fresh {
        self.saved_checked.insert(id.clone(), now);
      }
    }
  }

  /// Refresh one of the cached library lists. Opening a screen serves the
  /// cache as-is (zero requests); the delta probe runs only here.
  pub(super) async fn refresh_saved_tracks(&mut self) {
    self.library_cache.ensure_loaded();
    if self.library_cache.get("saved_tracks").is_some() {
      self.reconcile_saved_tracks().await;
      self.serve_saved_tracks_cache().await;
    } else {
      self.get_current_user_saved_tracks(None).await;
    }
  }

  pub(super) async fn refresh_saved_albums(&mut self) {
    self.library_cache.ensure_loaded();
    if self.library_cache.get("saved_albums").is_some() {
      self.reconcile_saved_albums().await;
      self.serve_saved_albums_cache().await;
    } else {
      self.get_current_user_saved_albums(None).await;
    }
  }

  pub(super) async fn refresh_saved_shows(&mut self) {
    self.library_cache.ensure_loaded();
    if self.library_cache.get("saved_shows").is_some() {
      self.reconcile_saved_shows().await;
      self.serve_saved_shows_cache().await;
    } else {
      self.get_current_user_saved_shows(None).await;
    }
  }

  pub(super) async fn set_tracks_to_table(
    &mut self,
    tracks: Vec<FullTrack>,
    added_at: Vec<Option<DateTime<Utc>>>,
    raw_index: Vec<usize>,
    append: bool,
  ) {
    let mut app = self.app.lock().await;
    if append {
      app.track_table.tracks.extend(tracks);
      app.track_table_added_at.extend(added_at);
      app.track_table_raw_index.extend(raw_index);
      if app.track_table_sort.is_some() && !app.date_added_pending {
        app.sort_tracks();
      }
    } else {
      app.track_table.tracks = tracks;
      app.track_table_added_at = added_at;
      app.track_table_raw_index = raw_index;
      app.track_table_sort = None;
      app.selection_engaged = false;
      app.playlist_view = None;
    }
    app.mark_dirty();
  }

  pub(super) async fn set_artists_to_table(&mut self, artists: Vec<FullArtist>) {
    let mut app = self.app.lock().await;
    app.artists = artists;
    app.selection_engaged = false;
  }

  pub(super) async fn get_current_user_saved_shows(&mut self, offset: Option<u32>) {
    if offset.is_none()
      && self.library_cache.get("saved_shows").is_some()
      && self.serve_saved_shows_cache().await
    {
      return;
    }
    match self
      .spotify
      .get_saved_show_manual(Some(API_MAX_LIMIT), offset)
      .await
    {
      Ok(saved_shows) => {
        if !saved_shows.items.is_empty() {
          match offset {
            Some(off) if off > 0 => {
              let shrink = self
                .library_cache
                .get_typed::<Show>("saved_shows")
                .map(|(cached, _)| saved_shows.total < cached.len() as u32)
                .unwrap_or(false);
              if shrink {
                self.refetch_saved_shows().await;
              } else {
                self
                  .library_cache
                  .append("saved_shows", &saved_shows.items, saved_shows.total);
              }
            }
            _ => {
              self
                .library_cache
                .put("saved_shows", &saved_shows.items, saved_shows.total);
            }
          }
        }
        let mut app = self.app.lock().await;
        app.library.saved_shows.add_pages(saved_shows);
        app.mark_dirty();
      }
      Err(e) => {
        if offset.is_none() && self.serve_saved_shows_cache().await {
          return;
        }
        self.handle_error(anyhow!(e)).await;
      }
    }
  }

  /// Serve the cached saved-shows list; see `serve_saved_tracks_cache`.
  pub(super) async fn serve_saved_shows_cache(&mut self) -> bool {
    self.library_cache.ensure_loaded();
    let Some((items, total)) = self.library_cache.get_typed::<Show>("saved_shows") else {
      return false;
    };
    if items.is_empty() {
      return false;
    }
    let page = Page::<Show> {
      href: String::new(),
      limit: 0,
      next: None,
      offset: 0,
      previous: None,
      total,
      items,
    };
    let mut app = self.app.lock().await;
    app.library.saved_shows.add_pages(page);
    true
  }

  /// Delta probe on Pods open; see `reconcile_saved_tracks`.
  pub(super) async fn reconcile_saved_shows(&mut self) {
    let Some((cached, total)) = self.library_cache.get_typed::<Show>("saved_shows") else {
      return;
    };
    if cached.len() as u32 != total {
      return;
    }
    let page = match self
      .spotify
      .get_saved_show_manual(Some(API_MAX_LIMIT), None)
      .await
    {
      Ok(p) => p,
      Err(_) => return,
    };
    if page.total < total {
      self.refetch_saved_shows().await;
      return;
    }
    let cached_ids: std::collections::HashSet<String> =
      cached.iter().map(|s| s.show.id.to_string()).collect();
    let new_head: Vec<Show> = page
      .items
      .into_iter()
      .take_while(|s| !cached_ids.contains(&s.show.id.to_string()))
      .collect();
    if new_head.is_empty() {
      return;
    }
    if page.total == total + new_head.len() as u32 {
      self
        .library_cache
        .prepend("saved_shows", &new_head, page.total);
    } else {
      self.refetch_saved_shows().await;
    }
  }

  /// Full sequential refetch of saved shows; see `refetch_saved_tracks`.
  pub(super) async fn refetch_saved_shows(&mut self) {
    let mut all: Vec<Show> = Vec::new();
    loop {
      let page = match self
        .spotify
        .get_saved_show_manual(Some(API_MAX_LIMIT), Some(all.len() as u32))
        .await
      {
        Ok(p) => p,
        Err(_) => return,
      };
      all.extend(page.items);
      if all.len() as u32 >= page.total {
        self.library_cache.put("saved_shows", &all, page.total);
        return;
      }
    }
  }

  pub(super) async fn current_user_saved_shows_contains(&mut self, show_ids: Vec<String>) {
    if let Ok(are_followed) = self
      .spotify
      .library_contains(
        show_ids
          .iter()
          .map(|id| LibraryId::Show(ShowId::from_id_or_uri(id).unwrap())),
      )
      .await
    {
      let mut app = self.app.lock().await;
      show_ids.iter().enumerate().for_each(|(i, id)| {
        if are_followed[i] {
          app.saved_show_ids_set.insert(id.to_owned());
        } else {
          app.saved_show_ids_set.remove(id);
        }
      })
    }
  }

  pub(super) async fn get_show_episodes(&mut self, show: Box<SimplifiedShow>) {
    let cloned_show = (*show).clone();
    let show_id = show.id;
    match self
      .spotify
      .get_shows_episodes_manual(show_id, None, Some(API_MAX_LIMIT), Some(0))
      .await
    {
      Ok(episodes) => {
        if !episodes.items.is_empty() {
          let mut app = self.app.lock().await;
          app.library.show_episodes = ScrollableResultPages::new();
          app.library.show_episodes.add_pages(episodes);

          app.selected_show_simplified = Some(SelectedShow { show: cloned_show });

          app.episode_table_context = EpisodeTableContext::Simplified;

          app.push_navigation_stack(RouteId::PodcastEpisodes, ActiveBlock::EpisodeTable);
        }
      }
      Err(e) => {
        self.handle_error(anyhow!(e)).await;
      }
    }
  }

  pub(super) async fn get_show(&mut self, show_id: String) {
    match self
      .spotify
      .get_a_show(ShowId::from_id_or_uri(&show_id).unwrap(), None)
      .await
    {
      Ok(show) => {
        let selected_show = SelectedFullShow { show };

        let mut app = self.app.lock().await;

        app.selected_show_full = Some(selected_show);

        app.episode_table_context = EpisodeTableContext::Full;
        app.push_navigation_stack(RouteId::PodcastEpisodes, ActiveBlock::EpisodeTable);
      }
      Err(e) => {
        self.handle_error(anyhow!(e)).await;
      }
    }
  }

  pub(super) async fn get_current_show_episodes(&mut self, show_id: String, offset: Option<u32>) {
    match self
      .spotify
      .get_shows_episodes_manual(
        ShowId::from_id_or_uri(&show_id).unwrap(),
        None,
        Some(API_MAX_LIMIT),
        offset,
      )
      .await
    {
      Ok(episodes) => {
        if !episodes.items.is_empty() {
          let mut app = self.app.lock().await;
          app.library.show_episodes.add_pages(episodes);
        }
      }
      Err(e) => {
        self.handle_error(anyhow!(e)).await;
      }
    }
  }

  pub(super) async fn get_current_user_saved_tracks(&mut self, offset: Option<u32>) {
    if offset.is_none()
      && self.library_cache.get("saved_tracks").is_some()
      && self.serve_saved_tracks_cache().await
    {
      return;
    }
    match self
      .spotify
      .current_user_saved_tracks_manual(Some(Market::FromToken), Some(API_MAX_LIMIT), offset)
      .await
    {
      Ok(saved_tracks) => {
        match offset {
          Some(off) if off > 0 => {
            let shrink = self
              .library_cache
              .get_typed::<SavedTrack>("saved_tracks")
              .map(|(cached, _)| saved_tracks.total < cached.len() as u32)
              .unwrap_or(false);
            if shrink {
              self.refetch_saved_tracks().await;
            } else {
              self
                .library_cache
                .append("saved_tracks", &saved_tracks.items, saved_tracks.total);
            }
          }
          _ => {
            self
              .library_cache
              .put("saved_tracks", &saved_tracks.items, saved_tracks.total);
          }
        }
        let mut app = self.app.lock().await;
        let append = offset.unwrap_or(0) > 0;
        if append {
          app
            .track_table
            .tracks
            .extend(saved_tracks.items.iter().map(|item| item.track.clone()));
          app
            .track_table_added_at
            .extend(saved_tracks.items.iter().map(|item| Some(item.added_at)));
          if app.track_table_sort.is_some() {
            app.sort_tracks();
          }
        } else {
          app.track_table.tracks = saved_tracks
            .items
            .clone()
            .into_iter()
            .map(|item| item.track)
            .collect::<Vec<FullTrack>>();
          app.track_table_added_at = saved_tracks
            .items
            .iter()
            .map(|item| Some(item.added_at))
            .collect();
          app.active_playlist_id = None;
          app.apply_saved_sort("saved_tracks", false);
        }

        saved_tracks.items.iter().for_each(|item| {
          if let Some(track_id) = &item.track.id {
            app.liked_song_ids_set.insert(track_id.to_string());
          }
        });

        app.library.saved_tracks.add_pages(saved_tracks);
        app.track_table.context = Some(TrackTableContext::SavedTracks);
        app.is_fetching_next_page = false;
      }
      Err(e) => {
        if offset.is_none() && self.serve_saved_tracks_cache().await {
          return;
        }
        self.handle_error(anyhow!(e)).await;
        self.app.lock().await.is_fetching_next_page = false;
      }
    }
  }

  /// Serve the cached liked-songs page (cache never expires).
  pub(super) async fn serve_saved_tracks_cache(&mut self) -> bool {
    self.library_cache.ensure_loaded();
    let Some((items, total)) = self.library_cache.get_typed::<SavedTrack>("saved_tracks") else {
      return false;
    };
    let page = Page::<SavedTrack> {
      href: String::new(),
      limit: 0,
      next: None,
      offset: 0,
      previous: None,
      total,
      items,
    };
    let mut app = self.app.lock().await;
    app.track_table.tracks = page.items.iter().map(|item| item.track.clone()).collect();
    app.track_table_added_at = page.items.iter().map(|item| Some(item.added_at)).collect();
    app.active_playlist_id = None;
    app.apply_saved_sort("saved_tracks", false);
    page.items.iter().for_each(|item| {
      if let Some(track_id) = &item.track.id {
        app.liked_song_ids_set.insert(track_id.to_string());
      }
    });
    app.library.saved_tracks.add_pages(page);
    app.track_table.context = Some(TrackTableContext::SavedTracks);
    app.is_fetching_next_page = false;
    true
  }

  /// Delta probe on Liked Songs open: fetch the newest page and prepend the
  /// items that are not cached yet. Skipped until the list is fully loaded;
  /// skipped silently when the probe fails (cache already shown).
  pub(super) async fn reconcile_saved_tracks(&mut self) {
    let Some((cached, total)) = self.library_cache.get_typed::<SavedTrack>("saved_tracks") else {
      return;
    };
    if cached.len() as u32 != total {
      return;
    }
    let page = match self
      .spotify
      .current_user_saved_tracks_manual(Some(Market::FromToken), Some(API_MAX_LIMIT), None)
      .await
    {
      Ok(p) => p,
      Err(_) => return,
    };
    if page.total < total {
      self.refetch_saved_tracks().await;
      return;
    }
    let cached_ids: std::collections::HashSet<String> = cached
      .iter()
      .filter_map(|i| i.track.id.as_ref().map(|id| id.to_string()))
      .collect();
    let new_head: Vec<SavedTrack> = page
      .items
      .into_iter()
      .take_while(|i| {
        !cached_ids.contains(
          &i.track
            .id
            .as_ref()
            .map(|id| id.to_string())
            .unwrap_or_default(),
        )
      })
      .collect();
    if new_head.is_empty() {
      return;
    }
    if page.total == total + new_head.len() as u32 {
      self
        .library_cache
        .prepend("saved_tracks", &new_head, page.total);
    } else {
      self.refetch_saved_tracks().await;
    }
  }

  /// Full sequential refetch of liked songs, replacing the cached list.
  pub(super) async fn refetch_saved_tracks(&mut self) {
    let mut all: Vec<SavedTrack> = Vec::new();
    loop {
      let page = match self
        .spotify
        .current_user_saved_tracks_manual(
          Some(Market::FromToken),
          Some(API_MAX_LIMIT),
          Some(all.len() as u32),
        )
        .await
      {
        Ok(p) => p,
        Err(_) => return,
      };
      all.extend(page.items);
      if all.len() as u32 >= page.total {
        self.library_cache.put("saved_tracks", &all, page.total);
        return;
      }
    }
  }

  pub(super) async fn toggle_save_track(&mut self, track_id: String) {
    let library_id = LibraryId::Track(TrackId::from_id_or_uri(&track_id).unwrap());
    self.saved_checked.remove(&track_id);
    match self
      .spotify
      .library_contains(vec![library_id.clone()])
      .await
    {
      Ok(saved) => {
        if saved.first() == Some(&true) {
          match self.spotify.library_remove(vec![library_id]).await {
            Ok(()) => {
              let track_uri = TrackId::from_id_or_uri(&track_id)
                .map(|t| t.uri())
                .unwrap_or_else(|_| track_id.clone());
              self.library_cache.remove("saved_tracks");
              let mut app = self.app.lock().await;
              app.liked_song_ids_set.remove(&track_id);
              app.ui_dirty = true;
              if app.track_table.context == Some(crate::app::TrackTableContext::SavedTracks) {
                app.remove_track_from_table(&track_uri);
              }
            }
            Err(e) => {
              self.handle_error(anyhow!(e)).await;
            }
          }
        } else {
          match self.spotify.library_add(vec![library_id]).await {
            Ok(()) => {
              self.library_cache.remove("saved_tracks");
              let mut app = self.app.lock().await;
              app.liked_song_ids_set.insert(track_id);
              app.ui_dirty = true;
            }
            Err(e) => {
              self.handle_error(anyhow!(e)).await;
            }
          }
        }
      }
      Err(e) => {
        self.handle_error(anyhow!(e)).await;
      }
    };
  }

  pub(super) async fn get_followed_artists(&mut self, after: Option<String>) {
    match self
      .spotify
      .current_user_followed_artists(after.as_deref(), Some(API_MAX_LIMIT))
      .await
    {
      Ok(saved_artists) => {
        let mut app = self.app.lock().await;
        app.artists = saved_artists.items.to_owned();
        app.library.saved_artists.add_pages(saved_artists);
      }
      Err(e) => {
        self.handle_error(anyhow!(e)).await;
      }
    };
  }
  pub(super) async fn user_artist_check_follow(&mut self, artist_ids: Vec<String>) {
    if let Ok(are_followed) = self
      .spotify
      .library_contains(
        artist_ids
          .iter()
          .map(|id| LibraryId::Artist(ArtistId::from_id_or_uri(id).unwrap())),
      )
      .await
    {
      let mut app = self.app.lock().await;
      artist_ids.iter().enumerate().for_each(|(i, id)| {
        if are_followed[i] {
          app.followed_artist_ids_set.insert(id.to_owned());
        } else {
          app.followed_artist_ids_set.remove(id);
        }
      });
    }
  }

  pub(super) async fn get_current_user_saved_albums(&mut self, offset: Option<u32>) {
    if offset.is_none()
      && self.library_cache.get("saved_albums").is_some()
      && self.serve_saved_albums_cache().await
    {
      return;
    }
    match self
      .spotify
      .current_user_saved_albums_manual(Some(Market::FromToken), Some(API_MAX_LIMIT), offset)
      .await
    {
      Ok(saved_albums) => {
        if !saved_albums.items.is_empty() {
          match offset {
            Some(off) if off > 0 => {
              let shrink = self
                .library_cache
                .get_typed::<SavedAlbum>("saved_albums")
                .map(|(cached, _)| saved_albums.total < cached.len() as u32)
                .unwrap_or(false);
              if shrink {
                self.refetch_saved_albums().await;
              } else {
                self
                  .library_cache
                  .append("saved_albums", &saved_albums.items, saved_albums.total);
              }
            }
            _ => {
              self
                .library_cache
                .put("saved_albums", &saved_albums.items, saved_albums.total);
            }
          }
          let mut app = self.app.lock().await;
          app.library.saved_albums.add_pages(saved_albums);
        }
      }
      Err(e) => {
        if offset.is_none() && self.serve_saved_albums_cache().await {
          return;
        }
        self.handle_error(anyhow!(e)).await;
      }
    };
  }

  /// Serve the cached saved-albums list; see `serve_saved_tracks_cache`.
  pub(super) async fn serve_saved_albums_cache(&mut self) -> bool {
    self.library_cache.ensure_loaded();
    let Some((items, total)) = self.library_cache.get_typed::<SavedAlbum>("saved_albums") else {
      return false;
    };
    if items.is_empty() {
      return false;
    }
    let page = Page::<SavedAlbum> {
      href: String::new(),
      limit: 0,
      next: None,
      offset: 0,
      previous: None,
      total,
      items,
    };
    let mut app = self.app.lock().await;
    app.library.saved_albums.add_pages(page);
    true
  }

  /// Delta probe on Albums open; see `reconcile_saved_tracks`.
  pub(super) async fn reconcile_saved_albums(&mut self) {
    let Some((cached, total)) = self.library_cache.get_typed::<SavedAlbum>("saved_albums") else {
      return;
    };
    if cached.len() as u32 != total {
      return;
    }
    let page = match self
      .spotify
      .current_user_saved_albums_manual(Some(Market::FromToken), Some(API_MAX_LIMIT), None)
      .await
    {
      Ok(p) => p,
      Err(_) => return,
    };
    if page.total < total {
      self.refetch_saved_albums().await;
      return;
    }
    let cached_ids: std::collections::HashSet<String> =
      cached.iter().map(|a| a.album.id.to_string()).collect();
    let new_head: Vec<SavedAlbum> = page
      .items
      .into_iter()
      .take_while(|a| !cached_ids.contains(&a.album.id.to_string()))
      .collect();
    if new_head.is_empty() {
      return;
    }
    if page.total == total + new_head.len() as u32 {
      self
        .library_cache
        .prepend("saved_albums", &new_head, page.total);
    } else {
      self.refetch_saved_albums().await;
    }
  }

  /// Full sequential refetch of saved albums; see `refetch_saved_tracks`.
  pub(super) async fn refetch_saved_albums(&mut self) {
    let mut all: Vec<SavedAlbum> = Vec::new();
    loop {
      let page = match self
        .spotify
        .current_user_saved_albums_manual(
          Some(Market::FromToken),
          Some(API_MAX_LIMIT),
          Some(all.len() as u32),
        )
        .await
      {
        Ok(p) => p,
        Err(_) => return,
      };
      all.extend(page.items);
      if all.len() as u32 >= page.total {
        self.library_cache.put("saved_albums", &all, page.total);
        return;
      }
    }
  }

  pub(super) async fn current_user_saved_albums_contains(&mut self, album_ids: Vec<String>) {
    if let Ok(are_followed) = self
      .spotify
      .library_contains(
        album_ids
          .iter()
          .map(|id| LibraryId::Album(AlbumId::from_id_or_uri(id).unwrap())),
      )
      .await
    {
      let mut app = self.app.lock().await;
      album_ids.iter().enumerate().for_each(|(i, id)| {
        if are_followed[i] {
          app.saved_album_ids_set.insert(id.to_owned());
        } else {
          app.saved_album_ids_set.remove(id);
        }
      });
    }
  }

  pub async fn current_user_saved_album_delete(&mut self, album_id: String) {
    match self
      .spotify
      .library_remove(vec![LibraryId::Album(
        AlbumId::from_id_or_uri(&album_id).unwrap(),
      )])
      .await
    {
      Ok(_) => {
        self.library_cache.remove("saved_albums");
        self.get_current_user_saved_albums(None).await;
        let mut app = self.app.lock().await;
        app.saved_album_ids_set.remove(&album_id.to_owned());
      }
      Err(e) => {
        self.handle_error(anyhow!(e)).await;
      }
    };
  }

  pub(super) async fn current_user_saved_album_add(&mut self, album_id: String) {
    match self
      .spotify
      .library_add(vec![LibraryId::Album(
        AlbumId::from_id_or_uri(&album_id).unwrap(),
      )])
      .await
    {
      Ok(_) => {
        self.library_cache.remove("saved_albums");
        let mut app = self.app.lock().await;
        app.saved_album_ids_set.insert(album_id.to_owned());
      }
      Err(e) => self.handle_error(anyhow!(e)).await,
    }
  }

  pub(super) async fn current_user_saved_shows_delete(&mut self, show_id: String) {
    match self
      .spotify
      .library_remove(vec![LibraryId::Show(
        ShowId::from_id_or_uri(&show_id).unwrap(),
      )])
      .await
    {
      Ok(_) => {
        self.library_cache.remove("saved_shows");
        self.get_current_user_saved_shows(None).await;
        let mut app = self.app.lock().await;
        app.saved_show_ids_set.remove(&show_id.to_owned());
      }
      Err(e) => {
        self.handle_error(anyhow!(e)).await;
      }
    }
  }

  pub(super) async fn current_user_saved_shows_add(&mut self, show_id: String) {
    match self
      .spotify
      .library_add(vec![LibraryId::Show(
        ShowId::from_id_or_uri(&show_id).unwrap(),
      )])
      .await
    {
      Ok(_) => {
        self.library_cache.remove("saved_shows");
        self.get_current_user_saved_shows(None).await;
        let mut app = self.app.lock().await;
        app.saved_show_ids_set.insert(show_id.to_owned());
      }
      Err(e) => {
        self.handle_error(anyhow!(e)).await;
      }
    }
  }
  pub(super) async fn user_unfollow_artists(&mut self, artist_ids: Vec<String>) {
    match self
      .spotify
      .library_remove(
        artist_ids
          .iter()
          .map(|id| LibraryId::Artist(ArtistId::from_id_or_uri(id).unwrap())),
      )
      .await
    {
      Ok(_) => {
        self.get_followed_artists(None).await;
        let mut app = self.app.lock().await;
        artist_ids.iter().for_each(|id| {
          app.followed_artist_ids_set.remove(&id.to_owned());
          if let Some(a) = app.artist.as_mut() {
            if a.artist_id == *id {
              a.is_following = Some(false);
            }
          }
        });
      }
      Err(e) => {
        self.handle_error(anyhow!(e)).await;
      }
    }
  }
  pub(super) async fn user_follow_artists(&mut self, artist_ids: Vec<String>) {
    match self
      .spotify
      .library_add(
        artist_ids
          .iter()
          .map(|id| LibraryId::Artist(ArtistId::from_id_or_uri(id).unwrap())),
      )
      .await
    {
      Ok(_) => {
        self.get_followed_artists(None).await;
        let mut app = self.app.lock().await;
        artist_ids.iter().for_each(|id| {
          app.followed_artist_ids_set.insert(id.to_owned());
          if let Some(a) = app.artist.as_mut() {
            if a.artist_id == *id {
              a.is_following = Some(true);
            }
          }
        });
      }
      Err(e) => {
        self.handle_error(anyhow!(e)).await;
      }
    }
  }
}
