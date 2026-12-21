use super::*;

impl<'a> Network<'a> {
  pub(super) async fn get_search_results(&mut self, search_term: String) {
    let mut app = self.app.lock().await;
    app.reset_search_results();
    app.is_fetching_next_page = false;
    app.search_results.query = search_term;
    app.load_search_block(&SearchResultBlock::SongSearch);
  }

  pub(super) async fn get_more_search_results(&mut self, block: SearchResultBlock) {
    let search_type = match block {
      SearchResultBlock::SongSearch => SearchType::Track,
      SearchResultBlock::ArtistSearch => SearchType::Artist,
      SearchResultBlock::AlbumSearch => SearchType::Album,
      SearchResultBlock::PlaylistSearch => SearchType::Playlist,
      SearchResultBlock::ShowSearch => SearchType::Show,
      SearchResultBlock::Empty => {
        self.app.lock().await.is_fetching_next_page = false;
        return;
      }
    };

    let (offset, total_override, query) = {
      let app = self.app.lock().await;
      let meta = match block {
        SearchResultBlock::SongSearch => page_meta(app.search_results.tracks.as_ref()),
        SearchResultBlock::ArtistSearch => page_meta(app.search_results.artists.as_ref()),
        SearchResultBlock::AlbumSearch => page_meta(app.search_results.albums.as_ref()),
        SearchResultBlock::PlaylistSearch => page_meta(app.search_results.playlists.as_ref()),
        SearchResultBlock::ShowSearch => page_meta(app.search_results.shows.as_ref()),
        SearchResultBlock::Empty => None,
      };
      match meta {
        Some((items_len, total, page_offset, limit))
          if limit > 0 && items_len >= limit as usize =>
        {
          (
            page_offset + SEARCH_MAX_LIMIT,
            Some(total),
            app.search_results.query.clone(),
          )
        }
        None => (0, None, app.search_results.query.clone()),
        _ => {
          drop(app);
          self.app.lock().await.is_fetching_next_page = false;
          return;
        }
      }
    };

    match self
      .spotify
      .search(
        &query,
        search_type,
        Some(Market::FromToken),
        None,
        Some(SEARCH_MAX_LIMIT),
        Some(offset),
      )
      .await
    {
      Ok(search_result) => {
        let mut app = self.app.lock().await;
        app.is_fetching_next_page = false;
        if app.search_results.query != query {
          return; // a newer search replaced these results mid-fetch
        }
        match block {
          SearchResultBlock::SongSearch => {
            if let SearchResult::Tracks(page) = search_result {
              let was_on_row = matches!(
                (
                  app.search_results.selected_tracks_index,
                  app.search_results.tracks.as_ref(),
                ),
                (Some(sel), Some(t)) if sel == t.items.len()
              );
              let total = total_override.unwrap_or(page.total);
              let merged = merge_page(
                app.search_results.tracks.as_ref(),
                page,
                offset,
                total,
                |track: &FullTrack| {
                  track
                    .id
                    .as_ref()
                    .map(|id| id.to_string())
                    .unwrap_or_default()
                },
              );
              let new_len = merged.items.len();
              app.search_results.tracks = Some(merged);
              let track_ids = app
                .search_results
                .tracks
                .as_ref()
                .map(|p| {
                  p.items
                    .iter()
                    .filter_map(|t| t.id.as_ref().map(|id| id.to_string()))
                    .collect::<Vec<String>>()
                })
                .unwrap_or_default();
              if !track_ids.is_empty() {
                app.dispatch(IoEvent::CurrentUserSavedTracksContains(track_ids));
              }
              if was_on_row {
                app.search_results.selected_tracks_index = Some(new_len);
              }
            }
          }
          SearchResultBlock::ArtistSearch => {
            if let SearchResult::Artists(page) = search_result {
              let was_on_row = matches!(
                (
                  app.search_results.selected_artists_index,
                  app.search_results.artists.as_ref(),
                ),
                (Some(sel), Some(a)) if sel == a.items.len()
              );
              let total = total_override.unwrap_or(page.total);
              let merged = merge_page(
                app.search_results.artists.as_ref(),
                page,
                offset,
                total,
                |artist: &FullArtist| artist.id.to_string(),
              );
              let new_len = merged.items.len();
              let artist_ids = merged
                .items
                .iter()
                .map(|item| item.id.to_string())
                .collect();
              app.search_results.artists = Some(merged);
              if was_on_row {
                app.search_results.selected_artists_index = Some(new_len);
              }
              app.dispatch(IoEvent::UserArtistFollowCheck(artist_ids));
            }
          }
          SearchResultBlock::AlbumSearch => {
            if let SearchResult::Albums(page) = search_result {
              let was_on_row = matches!(
                (
                  app.search_results.selected_album_index,
                  app.search_results.albums.as_ref(),
                ),
                (Some(sel), Some(a)) if sel == a.items.len()
              );
              let total = total_override.unwrap_or(page.total);
              let merged = merge_page(
                app.search_results.albums.as_ref(),
                page,
                offset,
                total,
                |album: &SimplifiedAlbum| {
                  album
                    .id
                    .as_ref()
                    .map(|id| id.to_string())
                    .unwrap_or_default()
                },
              );
              let new_len = merged.items.len();
              let album_ids = merged
                .items
                .iter()
                .filter_map(|album| album.id.as_ref().map(|id| id.to_string()))
                .collect();
              app.search_results.albums = Some(merged);
              if was_on_row {
                app.search_results.selected_album_index = Some(new_len);
              }
              app.dispatch(IoEvent::CurrentUserSavedAlbumsContains(album_ids));
            }
          }
          SearchResultBlock::PlaylistSearch => {
            if let SearchResult::Playlists(page) = search_result {
              let was_on_row = matches!(
                (
                  app.search_results.selected_playlists_index,
                  app.search_results.playlists.as_ref(),
                ),
                (Some(sel), Some(p)) if sel == p.items.len()
              );
              let total = total_override.unwrap_or(page.total);
              let merged = merge_page(
                app.search_results.playlists.as_ref(),
                page,
                offset,
                total,
                |playlist: &SimplifiedPlaylist| playlist.id.to_string(),
              );
              let new_len = merged.items.len();
              app.search_results.playlists = Some(merged);
              if was_on_row {
                app.search_results.selected_playlists_index = Some(new_len);
              }
            }
          }
          SearchResultBlock::ShowSearch => {
            if let SearchResult::Shows(page) = search_result {
              let was_on_row = matches!(
                (
                  app.search_results.selected_shows_index,
                  app.search_results.shows.as_ref(),
                ),
                (Some(sel), Some(s)) if sel == s.items.len()
              );
              let total = total_override.unwrap_or(page.total);
              let merged = merge_page(
                app.search_results.shows.as_ref(),
                page,
                offset,
                total,
                |show: &SimplifiedShow| show.id.to_string(),
              );
              let new_len = merged.items.len();
              let show_ids = merged
                .items
                .iter()
                .map(|show| show.id.to_string())
                .collect();
              app.search_results.shows = Some(merged);
              if was_on_row {
                app.search_results.selected_shows_index = Some(new_len);
              }
              app.dispatch(IoEvent::CurrentUserSavedShowsContains(show_ids));
            }
          }
          SearchResultBlock::Empty => {}
        }
      }
      Err(e) => {
        self.handle_error(anyhow!(e)).await;
        self.app.lock().await.is_fetching_next_page = false;
      }
    }
  }

  pub(super) async fn get_artist(&mut self, artist_id: String, input_artist_name: String) {
    let cloneable_artist_id = ArtistId::from_id_or_uri(&artist_id).unwrap();
    let artist_id = cloneable_artist_id.to_string();
    let (full_artist, top_tracks) = if input_artist_name.is_empty() {
      let full_artist = self.spotify.artist(cloneable_artist_id.clone()).await.ok();
      let name = full_artist
        .as_ref()
        .map(|fa| fa.name.clone())
        .unwrap_or_default();
      let query = format!("artist:\"{}\"", name);
      let top_tracks = self
        .spotify
        .search(
          &query,
          SearchType::Track,
          Some(Market::FromToken),
          None,
          Some(10),
          Some(0),
        )
        .await;
      (full_artist, top_tracks)
    } else {
      let query = format!("artist:\"{}\"", input_artist_name);
      let (fa, tt) = futures::future::join(
        self.spotify.artist(cloneable_artist_id.clone()),
        self.spotify.search(
          &query,
          SearchType::Track,
          Some(Market::FromToken),
          None,
          Some(10),
          Some(0),
        ),
      )
      .await;
      (fa.ok(), tt)
    };
    let artist_name = if input_artist_name.is_empty() {
      full_artist
        .as_ref()
        .map(|fa| fa.name.clone())
        .unwrap_or_default()
    } else {
      input_artist_name
    };
    let image_url = full_artist
      .as_ref()
      .and_then(|fa| crate::cover_art::pick_url(&fa.images));
    let followers = None;
    let genres = Vec::new();
    let (top_tracks, top_tracks_total) = match top_tracks {
      Ok(SearchResult::Tracks(page)) => (page.items, page.total as usize),
      _ => (vec![], 0),
    };
    let top_tracks_has_more = true;
    let cached_img = image_url.as_deref().and_then(crate::cover_art::load_cached);
    let (enable_ext, meta_name, lastfm_key, meta_artist_id) = {
      let mut app = self.app.lock().await;
      let is_following = Some(app.followed_artist_ids_set.contains(&artist_id));
      let cover_req = if cached_img.is_none() {
        image_url
          .clone()
          .map(|url| (format!("artist:{artist_id}"), url))
      } else {
        None
      };
      if let Some(img) = cached_img {
        app.artist_cover = Some((format!("artist:{artist_id}"), img));
        app.artist_cover_fetching = None;
      }
      let meta_name = artist_name.clone();
      let meta_artist_id = artist_id.clone();
      let lastfm_key = app.user_config.behavior.lastfm_api_key.clone();
      app.artist = Some(Artist {
        artist_id,
        artist_name,
        albums: Self::empty_page(),
        singles: Self::empty_page(),
        eps: Self::empty_page(),
        appears_on: Self::empty_page(),
        related_artists: Vec::new(),
        top_tracks,
        top_tracks_total,
        top_tracks_has_more,
        selected_album_index: 0,
        selected_singles_index: 0,
        selected_eps_index: 0,
        selected_appears_on_index: 0,
        selected_related_artist_index: 0,
        selected_top_track_index: 0,
        artist_hovered_block: ArtistBlock::TopTracks,
        artist_selected_block: ArtistBlock::TopTracks,
        image_url,
        is_following,
        followers,
        genres,
        meta: None,
      });
      if let Some((cid, url)) = cover_req {
        app.ensure_cover_art_url(cid, url);
      }
      let track_ids = app
        .artist
        .as_ref()
        .map(|a| {
          a.top_tracks
            .iter()
            .filter_map(|t| t.id.as_ref().map(|id| id.to_string()))
            .collect::<Vec<String>>()
        })
        .unwrap_or_default();
      if !track_ids.is_empty() {
        app.dispatch(IoEvent::CurrentUserSavedTracksContains(track_ids));
      }
      let enable_ext = app.user_config.behavior.enable_external_metadata;
      (enable_ext, meta_name, lastfm_key, meta_artist_id)
    };
    if enable_ext {
      Self::spawn_artist_meta(self.app, meta_name, lastfm_key, meta_artist_id);
    }
  }

  fn spawn_artist_meta(
    app: &Arc<Mutex<App>>,
    meta_name: String,
    lastfm_key: Option<String>,
    meta_artist_id: String,
  ) {
    let app_arc = Arc::clone(app);
    tokio::spawn(async move {
      let Some(meta) = crate::metadata::fetch_artist_meta(&meta_name, lastfm_key.as_deref()).await
      else {
        return;
      };
      let mut app = app_arc.lock().await;
      let Some(artist) = app.artist.as_mut() else {
        return;
      };
      if artist.artist_id == meta_artist_id {
        artist.meta = Some(meta);
        app.ui_dirty = true;
      }
    });
  }

  pub(super) async fn get_artist_albums_more(&mut self, artist_id: String, offset: u32) {
    self
      .get_artist_albums_by_type(artist_id, vec![AlbumType::Album], offset, |a, p| {
        a.albums.items.append(&mut p.items);
        a.albums.offset = p.offset;
        a.albums.total = p.total;
      })
      .await;
  }

  pub(super) async fn get_artist_singles_more(&mut self, artist_id: String, offset: u32) {
    self
      .get_artist_albums_by_type(artist_id, vec![AlbumType::Single], offset, |a, p| {
        a.singles.items.append(&mut p.items);
        a.singles.offset = p.offset;
        a.singles.total = p.total;
        let eps_new = p
          .items
          .iter()
          .filter(|al| al.name.to_lowercase().contains("ep"))
          .cloned()
          .collect::<Vec<_>>();
        a.eps.items.extend(eps_new);
        a.eps.total = a.eps.items.len() as u32;
      })
      .await;
  }

  pub(super) async fn get_artist_appears_on_more(&mut self, artist_id: String, offset: u32) {
    self
      .get_artist_albums_by_type(artist_id, vec![AlbumType::AppearsOn], offset, |a, p| {
        a.appears_on.items.append(&mut p.items);
        a.appears_on.offset = p.offset;
        a.appears_on.total = p.total;
      })
      .await;
  }

  pub(super) async fn get_artist_albums_by_type<F>(
    &mut self,
    artist_id: String,
    types: Vec<AlbumType>,
    offset: u32,
    apply: F,
  ) where
    F: FnOnce(&mut Artist, &mut Page<SimplifiedAlbum>),
  {
    let cloneable_artist_id = ArtistId::from_id_or_uri(&artist_id).unwrap();
    match self
      .spotify
      .artist_albums_manual(
        cloneable_artist_id,
        types,
        Some(Market::FromToken),
        Some(10),
        Some(offset),
      )
      .await
    {
      Ok(mut page) => {
        let mut app = self.app.lock().await;
        if let Some(artist) = &mut app.artist {
          apply(artist, &mut page);
        }
      }
      Err(e) => {
        self.handle_error(anyhow!(e)).await;
      }
    }
  }

  pub(super) async fn get_artist_top_tracks_more(
    &mut self,
    _artist_id: String,
    artist_name: String,
    offset: u32,
  ) {
    let query = format!("artist:\"{}\"", artist_name);
    match self
      .spotify
      .search(
        &query,
        SearchType::Track,
        Some(Market::FromToken),
        None,
        Some(10),
        Some(offset),
      )
      .await
    {
      Ok(SearchResult::Tracks(page)) => {
        let mut app = self.app.lock().await;
        if let Some(artist) = &mut app.artist {
          artist.top_tracks_has_more = page.items.len() == 10;
          let mut seen: std::collections::HashSet<String> = artist
            .top_tracks
            .iter()
            .filter_map(|track| track.id.as_ref().map(|id| id.to_string()))
            .collect();
          for track in page.items {
            if track
              .id
              .as_ref()
              .is_none_or(|id| seen.insert(id.to_string()))
            {
              artist.top_tracks.push(track);
            }
          }
          artist.top_tracks_total = page.total as usize;
          artist.selected_top_track_index = 0;
        }
        let track_ids = app
          .artist
          .as_ref()
          .map(|a| {
            a.top_tracks
              .iter()
              .filter_map(|t| t.id.as_ref().map(|id| id.to_string()))
              .collect::<Vec<String>>()
          })
          .unwrap_or_default();
        if !track_ids.is_empty() {
          app.dispatch(IoEvent::CurrentUserSavedTracksContains(track_ids));
        }
      }
      Err(e) => {
        self.handle_error(anyhow!(e)).await;
      }
      _ => {}
    }
  }

  pub(super) async fn get_album_tracks(&mut self, album: Box<SimplifiedAlbum>) {
    if let Some(album_id) = &album.id {
      let album_id_str = album_id.to_string();
      match self
        .spotify
        .album_track_manual(
          AlbumId::from_id_or_uri(&album_id_str).unwrap(),
          Some(Market::FromToken),
          Some(API_MAX_LIMIT),
          Some(0),
        )
        .await
      {
        Ok(tracks) => {
          let track_ids = tracks
            .items
            .iter()
            .filter_map(|item| item.id.as_ref().map(|t| t.to_string()))
            .collect::<Vec<String>>();

          let mut app = self.app.lock().await;
          app.selected_album_simplified = Some(SelectedAlbum {
            album: *album,
            tracks,
            selected_index: 0,
          });

          app.album_table_context = AlbumTableContext::Simplified;
          app.selection_engaged = false;
          app.push_navigation_stack(RouteId::AlbumTracks, ActiveBlock::AlbumTracks);
          app.dispatch(IoEvent::CurrentUserSavedTracksContains(track_ids));
        }
        Err(e) => {
          self.handle_error(anyhow!(e)).await;
        }
      }
    }
  }

  pub(super) async fn get_album_tracks_more(&mut self, album_id: String, offset: u32) {
    match self
      .spotify
      .album_track_manual(
        AlbumId::from_id_or_uri(&album_id).unwrap(),
        Some(Market::FromToken),
        Some(API_MAX_LIMIT),
        Some(offset),
      )
      .await
    {
      Ok(mut page) => {
        let track_ids = page
          .items
          .iter()
          .filter_map(|item| item.id.as_ref().map(|t| t.to_string()))
          .collect::<Vec<String>>();
        let mut app = self.app.lock().await;
        if let Some(album) = &mut app.selected_album_simplified {
          album.tracks.items.append(&mut page.items);
          album.tracks.offset = page.offset;
          album.tracks.total = page.total;
        }
        if !track_ids.is_empty() {
          app.dispatch(IoEvent::CurrentUserSavedTracksContains(track_ids));
        }
      }
      Err(e) => {
        self.handle_error(anyhow!(e)).await;
      }
    }
  }

  /// Fetch synced lyrics from LRCLIB (no auth, LRC format). Exact match on
  /// track/artist/duration first; fuzzy search as fallback for near-misses.
  pub(super) async fn get_lyrics(&mut self) {
    let (track_name, artist_name, duration_ms) = {
      let app = self.app.lock().await;
      if !app.user_config.behavior.enable_lyrics {
        return;
      }
      match &app.current_playback_context {
        Some(ctx) => match &ctx.item {
          Some(PlayableItem::Track(track)) => (
            track.name.clone(),
            track
              .artists
              .first()
              .map(|a| a.name.clone())
              .unwrap_or_default(),
            track.duration.num_milliseconds() as u64,
          ),
          _ => (String::new(), String::new(), 0),
        },
        None => (String::new(), String::new(), 0),
      }
    };
    if track_name.is_empty() || artist_name.is_empty() {
      return;
    }

    let base = "https://lrclib.net/api/".to_string();
    let exact = Self::lrclib_get(&base, "get", &track_name, &artist_name, Some(duration_ms));
    let result = match exact.await {
      Ok(Some(lyrics)) => Ok(Some(lyrics)),
      _ => Self::lrclib_get(&base, "search", &track_name, &artist_name, None).await,
    };

    let mut app = self.app.lock().await;
    match result {
      Ok(Some(lyrics)) => app.lyrics = Some(lyrics),
      Ok(None) => app.lyrics = None,
      Err(e) => {
        app.lyrics = None;
        app.log_request(format!("GetLyrics failed: {e}"));
      }
    }
  }

  /// One LRCLIB query: `get` returns a single object (404 = no match), `search`
  /// returns a list. The first non-instrumental hit with synced lyrics wins.
  pub(super) async fn lrclib_get(
    base: &str,
    path: &str,
    track_name: &str,
    artist_name: &str,
    duration_ms: Option<u64>,
  ) -> anyhow::Result<Option<Vec<(u128, String)>>> {
    let mut url = reqwest::Url::parse_with_params(
      &format!("{base}{path}"),
      &[("track_name", track_name), ("artist_name", artist_name)],
    )?;
    if let Some(ms) = duration_ms {
      url
        .query_pairs_mut()
        .append_pair("duration", &format!("{}", ms / 1000));
    }
    let res = shared_http_client().get(url).send().await?;
    if res.status() == reqwest::StatusCode::NOT_FOUND {
      return Ok(None);
    }
    if !res.status().is_success() {
      return Err(anyhow::anyhow!("HTTP {}", res.status()));
    }
    let json: serde_json::Value = res.json().await?;
    let candidates: Vec<&serde_json::Value> = match path {
      "search" => json
        .as_array()
        .map(|a| a.iter().collect())
        .unwrap_or_default(),
      _ => vec![&json],
    };
    let hit = candidates
      .into_iter()
      .find(|c| c.pointer("/instrumental").and_then(|v| v.as_bool()) != Some(true));
    let Some(hit) = hit else { return Ok(None) };
    if let Some(lrc) = hit.pointer("/syncedLyrics").and_then(|l| l.as_str()) {
      let lines = parse_lrc(lrc);
      if !lines.is_empty() {
        return Ok(Some(lines));
      }
    }
    if let Some(plain) = hit.pointer("/plainLyrics").and_then(|l| l.as_str()) {
      return Ok(Some(
        plain
          .lines()
          .map(|line| (0u128, line.to_string()))
          .collect(),
      ));
    }
    Ok(None)
  }

  pub(super) async fn get_track_credits(&mut self, track_id: String) {
    let Some(token) = self.bearer_token().await else {
      return;
    };
    let url = format!("https://spclient.wg.spotify.com/track-credits/v1/track/{track_id}");
    let response = shared_http_client()
      .get(&url)
      .header("Authorization", format!("Bearer {token}"))
      .send()
      .await;
    let credits = match response {
      Ok(res) => match res.json::<serde_json::Value>().await {
        Ok(json) => json
          .pointer("/roleCredits")
          .and_then(|r| r.as_array())
          .map(|roles| {
            roles
              .iter()
              .filter_map(|role| {
                let title = role.pointer("/roleTitle")?.as_str()?;
                let names = role
                  .pointer("/artists")?
                  .as_array()?
                  .iter()
                  .filter_map(|a| a.pointer("/name").and_then(|n| n.as_str()))
                  .collect::<Vec<_>>()
                  .join(", ");
                Some(format!("{title}: {names}"))
              })
              .collect()
          }),
        Err(_) => None,
      },
      Err(_) => None,
    };
    let mut app = self.app.lock().await;
    app.track_credits = credits;
    app.mark_dirty();
  }

  pub(super) async fn get_now_playing_album_meta(&mut self, album_id: String) {
    {
      let app = self.app.lock().await;
      if app
        .now_playing_album_meta
        .as_ref()
        .is_some_and(|m| m.album_id == album_id)
      {
        return;
      }
    }
    let Ok(parsed) = AlbumId::from_id_or_uri(&album_id) else {
      return;
    };
    let Ok(album) = self.spotify.album(parsed, Some(Market::FromToken)).await else {
      return;
    };
    let copyrights = album
      .copyrights
      .into_iter()
      .filter_map(|c| {
        let text = c.text.trim();
        if text.is_empty() {
          return None;
        }
        let has_prefix = text.starts_with('℗')
          || text.starts_with('©')
          || text.starts_with("(P)")
          || text.starts_with("(C)")
          || text.starts_with("(p)")
          || text.starts_with("(c)");
        if has_prefix {
          Some(text.to_string())
        } else {
          let sym = match c._type {
            rspotify::model::CopyrightType::Performance => "℗",
            rspotify::model::CopyrightType::Copyright => "©",
          };
          Some(format!("{sym} {text}"))
        }
      })
      .collect();
    let mut app = self.app.lock().await;
    app.now_playing_album_meta = Some(crate::app::NowPlayingAlbumMeta {
      album_id,
      copyrights,
    });
    app.mark_dirty();
  }

  pub(super) async fn get_album(&mut self, album_id: String) {
    match self
      .spotify
      .album(
        AlbumId::from_id_or_uri(&album_id).unwrap(),
        Some(Market::FromToken),
      )
      .await
    {
      Ok(album) => {
        let selected_album = SelectedFullAlbum {
          album,
          selected_index: 0,
        };

        let mut app = self.app.lock().await;

        app.selected_album_full = Some(selected_album);
        app.album_table_context = AlbumTableContext::Full;
        app.selection_engaged = false;
        app.push_navigation_stack(RouteId::AlbumTracks, ActiveBlock::AlbumTracks);
      }
      Err(e) => {
        self.handle_error(anyhow!(e)).await;
      }
    }
  }

  pub(super) async fn get_album_for_track(&mut self, track_id: String) {
    match self
      .spotify
      .track(
        TrackId::from_id_or_uri(&track_id).unwrap(),
        Some(Market::FromToken),
      )
      .await
    {
      Ok(track) => {
        let album_id = match track.album.id {
          Some(id) => id,
          None => return,
        };

        if let Ok(album) = self.spotify.album(album_id, Some(Market::FromToken)).await {
          let zero_indexed_track_number = track.track_number - 1;
          let selected_album = SelectedFullAlbum {
            album,
            selected_index: zero_indexed_track_number as usize,
          };

          let mut app = self.app.lock().await;

          app.selected_album_full = Some(selected_album.clone());
          app.saved_album_tracks_index = selected_album.selected_index;
          app.album_table_context = AlbumTableContext::Full;
          app.selection_engaged = false;
          app.push_navigation_stack(RouteId::AlbumTracks, ActiveBlock::AlbumTracks);
        }
      }
      Err(e) => {
        self.handle_error(anyhow!(e)).await;
      }
    }
  }
}

/// Parse LRC lyrics (`[mm:ss.xx] words`, metadata lines like `[ti:...]` skipped)
/// into (start_ms, words) pairs in time order.
fn parse_lrc(lrc: &str) -> Vec<(u128, String)> {
  let mut out = Vec::new();
  for line in lrc.lines() {
    let mut rest = line;
    let mut first_time: Option<u128> = None;
    while let Some(open) = rest.find('[') {
      let Some(close) = rest[open + 1..].find(']') else {
        break;
      };
      let tag = &rest[open + 1..open + 1 + close];
      rest = &rest[open + 1 + close + 1..];
      let Some(colon) = tag.find(':') else { continue };
      let (Ok(min), Ok(sec)) = (
        tag[..colon].parse::<u128>(),
        tag[colon + 1..].parse::<f64>(),
      ) else {
        continue;
      };
      let ms = min * 60_000 + (sec * 1000.0) as u128;
      if first_time.is_none() {
        first_time = Some(ms);
      }
    }
    if let Some(ms) = first_time {
      if !rest.is_empty() {
        out.push((ms, rest.trim().to_string()));
      }
    }
  }
  out.sort_by_key(|(ms, _)| *ms);
  out
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn parse_lrc_handles_common_timestamps_and_metadata() {
    let lrc = "[ti:Bohemian Rhapsody]\n\
      [ar:Queen]\n\
      [00:00.15]Is this the real life?\n\
      [00:07.13]Caught in a landslide\n\
      [01:02]Minute marker\n\
      [01:02.500]Same minute, more precision\n\
      no tag line";
    let parsed = parse_lrc(lrc);
    assert_eq!(
      parsed,
      vec![
        (150, "Is this the real life?".to_string()),
        (7_130, "Caught in a landslide".to_string()),
        (62_000, "Minute marker".to_string()),
        (62_500, "Same minute, more precision".to_string()),
      ]
    );
    assert!(!parsed.iter().any(|(_, w)| w == "no tag line"));
  }
}
