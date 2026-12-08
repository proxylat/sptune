use super::*;

impl App {
  /// Clear the persistent search box (header input) when navigating away from
  /// search so the next `/` starts fresh.
  pub fn clear_search_input(&mut self) {
    self.input = vec![];
    self.input_idx = 0;
    self.input_cursor_position = 0;
  }

  pub fn push_navigation_stack(&mut self, next_route_id: RouteId, next_active_block: ActiveBlock) {
    self.playlist_filter = None;
    self.playlist_filter_idx = 0;
    self.playlist_filter_cursor_position = 0;
    if !self
      .navigation_stack
      .last()
      .map(|last_route| last_route.id == next_route_id)
      .unwrap_or(false)
    {
      self.navigation_stack.push(Route {
        id: next_route_id,
        active_block: next_active_block,
        hovered_block: next_active_block,
      });
    }
  }

  pub fn pop_navigation_stack(&mut self) -> Option<Route> {
    self.playlist_filter = None;
    self.playlist_filter_idx = 0;
    self.playlist_filter_cursor_position = 0;
    if self.navigation_stack.len() == 1 {
      None
    } else {
      self.navigation_stack.pop()
    }
  }

  pub fn get_current_route(&self) -> &Route {
    self.navigation_stack.last().unwrap_or(&DEFAULT_ROUTE)
  }

  fn get_current_route_mut(&mut self) -> &mut Route {
    self.navigation_stack.last_mut().unwrap()
  }

  pub fn set_current_route_state(
    &mut self,
    active_block: Option<ActiveBlock>,
    hovered_block: Option<ActiveBlock>,
  ) {
    if let Some(active_block) = active_block {
      if active_block != ActiveBlock::TrackTable {
        self.playlist_filter = None;
        self.playlist_filter_idx = 0;
        self.playlist_filter_cursor_position = 0;
      }
      match active_block {
        ActiveBlock::Library | ActiveBlock::MyPlaylists => {
          self.sidebar_latched_block = Some(active_block);
        }
        _ => {}
      }
      self.get_current_route_mut().active_block = active_block;
    }
    if let Some(hovered_block) = hovered_block {
      self.get_current_route_mut().hovered_block = hovered_block;
    }
  }

  pub fn set_saved_tracks_to_table(&mut self, saved_track_page: &Page<SavedTrack>) {
    self.dispatch(IoEvent::SetTracksToTable(
      saved_track_page
        .items
        .clone()
        .into_iter()
        .map(|item| item.track)
        .collect::<Vec<FullTrack>>(),
    ));
  }

  pub fn set_saved_artists_to_table(&mut self, saved_artists_page: &CursorBasedPage<FullArtist>) {
    self.dispatch(IoEvent::SetArtistsToTable(
      saved_artists_page
        .items
        .clone()
        .into_iter()
        .collect::<Vec<FullArtist>>(),
    ))
  }

  pub fn get_current_user_saved_artists_next(&mut self) {
    match self
      .library
      .saved_artists
      .get_results(Some(self.library.saved_artists.index + 1))
      .cloned()
    {
      Some(saved_artists) => {
        self.set_saved_artists_to_table(&saved_artists);
        self.library.saved_artists.index += 1
      }
      None => {
        let last_id = self
          .library
          .saved_artists
          .get_results(None)
          .and_then(|saved_artists| saved_artists.items.last())
          .map(|last_artist| last_artist.id.to_string());
        if let Some(id) = last_id {
          self.dispatch(IoEvent::GetFollowedArtists(Some(id)));
        }
      }
    }
  }

  pub fn get_current_user_saved_artists_previous(&mut self) {
    if self.library.saved_artists.index > 0 {
      self.library.saved_artists.index -= 1;
    }

    if let Some(saved_artists) = &self.library.saved_artists.get_results(None).cloned() {
      self.set_saved_artists_to_table(saved_artists);
    }
  }

  pub fn get_current_user_saved_tracks_next(&mut self) {
    match self
      .library
      .saved_tracks
      .get_results(Some(self.library.saved_tracks.index + 1))
      .cloned()
    {
      Some(saved_tracks) => {
        self.set_saved_tracks_to_table(&saved_tracks);
        self.library.saved_tracks.index += 1;
        self.is_fetching_next_page = false;
      }
      None => {
        if let Some(saved_tracks) = &self.library.saved_tracks.get_results(None) {
          let offset = Some(saved_tracks.offset + saved_tracks.limit);
          self.dispatch(IoEvent::GetCurrentSavedTracks(offset));
        }
      }
    }
  }

  pub fn get_current_user_saved_tracks_previous(&mut self) {
    if self.library.saved_tracks.index > 0 {
      self.library.saved_tracks.index -= 1;
    }

    if let Some(saved_tracks) = &self.library.saved_tracks.get_results(None).cloned() {
      self.set_saved_tracks_to_table(saved_tracks);
    }
  }

  pub fn get_current_user_saved_albums_next(&mut self) {
    if self
      .library
      .saved_albums
      .get_results(Some(self.library.saved_albums.index + 1))
      .is_some()
    {
      self.library.saved_albums.index += 1;
    } else if let Some(offset) = self
      .library
      .saved_albums
      .get_results(None)
      .map(|saved_albums| saved_albums.offset + saved_albums.limit)
    {
      self.dispatch(IoEvent::GetCurrentUserSavedAlbums(Some(offset)));
    }
  }

  pub fn get_current_user_saved_albums_previous(&mut self) {
    if self.library.saved_albums.index > 0 {
      self.library.saved_albums.index -= 1;
    }
  }

  pub fn current_user_saved_album_delete(&mut self, block: ActiveBlock) {
    match block {
      ActiveBlock::SearchResultBlock => {
        if let Some(albums) = &self.search_results.albums {
          if let Some(selected_index) = self.search_results.selected_album_index {
            let selected_album = &albums.items[selected_index];
            if let Some(album_id) = selected_album.id.clone() {
              self.dispatch(IoEvent::CurrentUserSavedAlbumDelete(album_id.to_string()));
            }
          }
        }
      }
      ActiveBlock::AlbumList => {
        if let Some(albums) = self.library.saved_albums.get_results(None) {
          if let Some(selected_album) = albums.items.get(self.album_list_index) {
            let album_id = selected_album.album.id.to_string();
            self.dispatch(IoEvent::CurrentUserSavedAlbumDelete(album_id));
          }
        }
      }
      ActiveBlock::ArtistBlock => {
        if let Some(artist) = &self.artist {
          if let Some(selected_album) = artist.albums.items.get(artist.selected_album_index) {
            if let Some(album_id) = selected_album.id.clone() {
              self.dispatch(IoEvent::CurrentUserSavedAlbumDelete(album_id.to_string()));
            }
          }
        }
      }
      _ => (),
    }
  }

  pub fn current_user_saved_album_add(&mut self, block: ActiveBlock) {
    match block {
      ActiveBlock::SearchResultBlock => {
        if let Some(albums) = &self.search_results.albums {
          if let Some(selected_index) = self.search_results.selected_album_index {
            let selected_album = &albums.items[selected_index];
            if let Some(album_id) = selected_album.id.clone() {
              self.dispatch(IoEvent::CurrentUserSavedAlbumAdd(album_id.to_string()));
            }
          }
        }
      }
      ActiveBlock::ArtistBlock => {
        if let Some(artist) = &self.artist {
          if let Some(selected_album) = artist.albums.items.get(artist.selected_album_index) {
            if let Some(album_id) = selected_album.id.clone() {
              self.dispatch(IoEvent::CurrentUserSavedAlbumAdd(album_id.to_string()));
            }
          }
        }
      }
      _ => (),
    }
  }

  pub fn get_current_user_saved_shows_next(&mut self) {
    if self
      .library
      .saved_shows
      .get_results(Some(self.library.saved_shows.index + 1))
      .is_some()
    {
      self.library.saved_shows.index += 1;
    } else if let Some(offset) = self
      .library
      .saved_shows
      .get_results(None)
      .map(|saved_shows| saved_shows.offset + saved_shows.limit)
    {
      self.dispatch(IoEvent::GetCurrentUserSavedShows(Some(offset)));
    }
  }

  pub fn get_current_user_saved_shows_previous(&mut self) {
    if self.library.saved_shows.index > 0 {
      self.library.saved_shows.index -= 1;
    }
  }

  pub fn get_episode_table_next(&mut self, show_id: String) {
    if self
      .library
      .show_episodes
      .get_results(Some(self.library.show_episodes.index + 1))
      .is_some()
    {
      self.library.show_episodes.index += 1;
    } else if let Some(offset) = self
      .library
      .show_episodes
      .get_results(None)
      .map(|show_episodes| show_episodes.offset + show_episodes.limit)
    {
      self.dispatch(IoEvent::GetCurrentShowEpisodes(show_id, Some(offset)));
    }
  }

  pub fn get_episode_table_previous(&mut self) {
    if self.library.show_episodes.index > 0 {
      self.library.show_episodes.index -= 1;
    }
  }

  pub fn user_unfollow_artists(&mut self, block: ActiveBlock) {
    match block {
      ActiveBlock::SearchResultBlock => {
        if let Some(artists) = &self.search_results.artists {
          if let Some(selected_index) = self.search_results.selected_artists_index {
            let selected_artist: &FullArtist = &artists.items[selected_index];
            let artist_id = selected_artist.id.to_string();
            self.dispatch(IoEvent::UserUnfollowArtists(vec![artist_id]));
          }
        }
      }
      ActiveBlock::AlbumList => {
        if let Some(artists) = self.library.saved_artists.get_results(None) {
          if let Some(selected_artist) = artists.items.get(self.artists_list_index) {
            let artist_id = selected_artist.id.to_string();
            self.dispatch(IoEvent::UserUnfollowArtists(vec![artist_id]));
          }
        }
      }
      ActiveBlock::ArtistBlock => {
        if let Some(artist) = &self.artist {
          let selected_artis = &artist.related_artists[artist.selected_related_artist_index];
          let artist_id = selected_artis.id.to_string();
          self.dispatch(IoEvent::UserUnfollowArtists(vec![artist_id]));
        }
      }
      _ => (),
    };
  }

  pub fn user_follow_artists(&mut self, block: ActiveBlock) {
    match block {
      ActiveBlock::SearchResultBlock => {
        if let Some(artists) = &self.search_results.artists {
          if let Some(selected_index) = self.search_results.selected_artists_index {
            let selected_artist: &FullArtist = &artists.items[selected_index];
            let artist_id = selected_artist.id.to_string();
            self.dispatch(IoEvent::UserFollowArtists(vec![artist_id]));
          }
        }
      }
      ActiveBlock::ArtistBlock => {
        if let Some(artist) = &self.artist {
          let selected_artis = &artist.related_artists[artist.selected_related_artist_index];
          let artist_id = selected_artis.id.to_string();
          self.dispatch(IoEvent::UserFollowArtists(vec![artist_id]));
        }
      }
      _ => (),
    }
  }

  pub fn user_follow_playlist(&mut self) {
    if let SearchResult {
      playlists: Some(ref playlists),
      selected_playlists_index: Some(selected_index),
      ..
    } = self.search_results
    {
      let selected_playlist: &SimplifiedPlaylist = &playlists.items[selected_index];
      let selected_id = selected_playlist.id.clone();
      let selected_public = selected_playlist.public;
      let selected_owner_id = selected_playlist.owner.id.clone();
      self.dispatch(IoEvent::UserFollowPlaylist(
        selected_owner_id.to_string(),
        selected_id.to_string(),
        selected_public,
      ));
    }
  }

  pub fn user_unfollow_playlist(&mut self) {
    if let (Some(playlists), Some(selected_index), Some(user)) =
      (&self.playlists, self.selected_playlist_index, &self.user)
    {
      let selected_playlist = &playlists.items[selected_index];
      let selected_id = selected_playlist.id.clone();
      let user_id = user.id.clone();
      self.dispatch(IoEvent::UserUnfollowPlaylist(
        user_id.to_string(),
        selected_id.to_string(),
      ))
    }
  }

  pub fn user_unfollow_playlist_search_result(&mut self) {
    if let (Some(playlists), Some(selected_index), Some(user)) = (
      &self.search_results.playlists,
      self.search_results.selected_playlists_index,
      &self.user,
    ) {
      let selected_playlist = &playlists.items[selected_index];
      let selected_id = selected_playlist.id.clone();
      let user_id = user.id.clone();
      self.dispatch(IoEvent::UserUnfollowPlaylist(
        user_id.to_string(),
        selected_id.to_string(),
      ))
    }
  }

  pub fn user_follow_show(&mut self, block: ActiveBlock) {
    match block {
      ActiveBlock::SearchResultBlock => {
        if let Some(shows) = &self.search_results.shows {
          if let Some(selected_index) = self.search_results.selected_shows_index {
            if let Some(show_id) = shows.items.get(selected_index).map(|item| item.id.clone()) {
              self.dispatch(IoEvent::CurrentUserSavedShowAdd(show_id.to_string()));
            }
          }
        }
      }
      ActiveBlock::EpisodeTable => match self.episode_table_context {
        EpisodeTableContext::Full => {
          if let Some(selected_episode) = self.selected_show_full.clone() {
            let show_id = selected_episode.show.id;
            self.dispatch(IoEvent::CurrentUserSavedShowAdd(show_id.to_string()));
          }
        }
        EpisodeTableContext::Simplified => {
          if let Some(selected_episode) = self.selected_show_simplified.clone() {
            let show_id = selected_episode.show.id;
            self.dispatch(IoEvent::CurrentUserSavedShowAdd(show_id.to_string()));
          }
        }
      },
      _ => (),
    }
  }

  pub fn user_unfollow_show(&mut self, block: ActiveBlock) {
    match block {
      ActiveBlock::Podcasts => {
        if let Some(shows) = self.library.saved_shows.get_results(None) {
          if let Some(selected_show) = shows.items.get(self.shows_list_index) {
            let show_id = selected_show.show.id.to_string();
            self.dispatch(IoEvent::CurrentUserSavedShowDelete(show_id));
          }
        }
      }
      ActiveBlock::SearchResultBlock => {
        if let Some(shows) = &self.search_results.shows {
          if let Some(selected_index) = self.search_results.selected_shows_index {
            let show_id = shows.items[selected_index].id.to_string();
            self.dispatch(IoEvent::CurrentUserSavedShowDelete(show_id));
          }
        }
      }
      ActiveBlock::EpisodeTable => match self.episode_table_context {
        EpisodeTableContext::Full => {
          if let Some(selected_episode) = self.selected_show_full.clone() {
            let show_id = selected_episode.show.id;
            self.dispatch(IoEvent::CurrentUserSavedShowDelete(show_id.to_string()));
          }
        }
        EpisodeTableContext::Simplified => {
          if let Some(selected_episode) = self.selected_show_simplified.clone() {
            let show_id = selected_episode.show.id;
            self.dispatch(IoEvent::CurrentUserSavedShowDelete(show_id.to_string()));
          }
        }
      },
      _ => (),
    }
  }

  pub fn get_artist(&mut self, artist_id: String, input_artist_name: String) {
    self.dispatch(IoEvent::GetArtist(artist_id.clone(), input_artist_name));
    // Albums load eagerly so the artist profile never shows an empty Albums tab; the remaining tab...
    self.dispatch(IoEvent::GetArtistAlbumsMore(artist_id, 0));
  }

  /// Activate an artist tab, lazily fetching its data on first use.
  pub fn artist_select_tab(&mut self, tab: ArtistBlock) {
    let (needs_albums, needs_singles, needs_appears_on) = match &self.artist {
      Some(artist) => (
        tab == ArtistBlock::Albums && artist.albums.items.is_empty(),
        tab == ArtistBlock::Singles && artist.singles.items.is_empty(),
        tab == ArtistBlock::AppearsOn && artist.appears_on.items.is_empty(),
      ),
      None => return,
    };
    let artist_id = self.artist.as_ref().map(|artist| artist.artist_id.clone());
    if let Some(artist) = &mut self.artist {
      artist.artist_selected_block = tab;
      artist.artist_hovered_block = tab;
    }
    if needs_albums {
      if let Some(artist_id) = artist_id.clone() {
        self.dispatch(IoEvent::GetArtistAlbumsMore(artist_id, 0));
      }
    }
    if needs_singles {
      if let Some(artist_id) = artist_id.clone() {
        self.dispatch(IoEvent::GetArtistSinglesMore(artist_id, 0));
      }
    }
    if needs_appears_on {
      if let Some(artist_id) = artist_id.clone() {
        self.dispatch(IoEvent::GetArtistAppearsOnMore(artist_id, 0));
      }
    }
    if tab == ArtistBlock::EPs {
      let singles_loaded = self
        .artist
        .as_ref()
        .map(|artist| !artist.singles.items.is_empty())
        .unwrap_or(false);
      if !singles_loaded {
        if let Some(artist_id) = artist_id {
          self.dispatch(IoEvent::GetArtistSinglesMore(artist_id, 0));
        }
      }
      if let Some(artist) = &mut self.artist {
        if artist.eps.items.is_empty() && !artist.singles.items.is_empty() {
          self.derive_eps_from_singles();
        }
      }
    }
  }

  fn derive_eps_from_singles(&mut self) {
    if let Some(artist) = &mut self.artist {
      let eps_items = artist
        .singles
        .items
        .iter()
        .filter(|a| a.name.to_lowercase().contains("ep"))
        .cloned()
        .collect::<Vec<_>>();
      let total = eps_items.len() as u32;
      artist.eps.items = eps_items;
      artist.eps.total = total;
      artist.eps.offset = 0;
      artist.eps.limit = artist.singles.limit;
      artist.eps.next = None;
      artist.eps.previous = None;
      artist.eps.href = artist.singles.href.clone();
    }
  }

  /// Continuation paging for lists: dispatch `event` (already carrying the
  /// next offset) only when more items exist past what we hold.
  fn load_more_page(&mut self, loaded: usize, total: usize, event: IoEvent) {
    if loaded < total {
      self.dispatch(event);
    }
  }

  pub fn load_more_albums(&mut self) {
    if let Some(artist) = &self.artist {
      let loaded = artist.albums.items.len() as u32;
      self.load_more_page(
        artist.albums.items.len(),
        artist.albums.total as usize,
        IoEvent::GetArtistAlbumsMore(artist.artist_id.clone(), loaded),
      );
    }
  }

  pub fn load_more_singles(&mut self) {
    if let Some(artist) = &self.artist {
      self.load_more_page(
        artist.singles.items.len(),
        artist.singles.total as usize,
        IoEvent::GetArtistSinglesMore(artist.artist_id.clone(), artist.singles.items.len() as u32),
      );
    }
  }

  pub fn load_more_appears_on(&mut self) {
    if let Some(artist) = &self.artist {
      self.load_more_page(
        artist.appears_on.items.len(),
        artist.appears_on.total as usize,
        IoEvent::GetArtistAppearsOnMore(
          artist.artist_id.clone(),
          artist.appears_on.items.len() as u32,
        ),
      );
    }
  }

  pub fn load_more_artist_top_tracks(&mut self) {
    if let Some(artist) = &self.artist {
      let loaded = artist.top_tracks.len() as u32;
      self.dispatch(IoEvent::GetArtistTopTracksMore(
        artist.artist_id.clone(),
        artist.artist_name.clone(),
        loaded,
      ));
    }
  }

  pub fn load_more_album_tracks(&mut self) {
    if let Some(album) = &self.selected_album_simplified {
      if let Some(album_id) = &album.album.id {
        let loaded = album.tracks.items.len() as u32;
        self.load_more_page(
          album.tracks.items.len(),
          album.tracks.total as usize,
          IoEvent::GetAlbumTracksMore(album_id.to_string(), loaded),
        );
      }
    }
  }

  /// Load the next page of recently-played history (before-cursor paging).
  pub fn load_more_recently_played(&mut self) {
    if self.is_fetching_next_page {
      return;
    }
    let before = self
      .recently_played
      .result
      .as_ref()
      .and_then(|p| p.cursors.as_ref().and_then(|c| c.after.clone()));
    self.dispatch(IoEvent::GetMoreRecentlyPlayed(before));
  }

  /// Whether the recently-played list has more pages (full-page rule: the
  /// endpoint under-reports totals, so a full page means more exist).
  pub fn recently_played_has_more(&self) -> bool {
    self
      .recently_played
      .result
      .as_ref()
      .is_some_and(|p| p.limit > 0 && p.items.len() >= p.limit as usize)
  }

  /// Whether the current track-table context has more pages to load
  /// (playlist / saved tracks / made-for-you page past the loaded items).
  pub fn track_table_has_more(&self) -> bool {
    match self.track_table.context {
      Some(TrackTableContext::MyPlaylists) | Some(TrackTableContext::PlaylistSearch) => self
        .playlist_tracks
        .as_ref()
        .map(|p| p.items.len() < p.total as usize)
        .unwrap_or(false),
      Some(TrackTableContext::SavedTracks) => self
        .library
        .saved_tracks
        .get_results(None)
        .map(|p| self.track_table.tracks.len() < p.total as usize)
        .unwrap_or(false),
      Some(TrackTableContext::MadeForYou) => self
        .made_for_you_tracks
        .as_ref()
        .map(|p| p.items.len() < p.total as usize)
        .unwrap_or(false),
      _ => false,
    }
  }

  /// Remaining items past the loaded page for the current track-table context.
  pub fn track_table_remaining(&self) -> Option<usize> {
    match self.track_table.context {
      Some(TrackTableContext::MyPlaylists) | Some(TrackTableContext::PlaylistSearch) => self
        .playlist_tracks
        .as_ref()
        .map(|p| p.total as usize - p.items.len()),
      Some(TrackTableContext::SavedTracks) => self
        .library
        .saved_tracks
        .get_results(None)
        .map(|p| p.total as usize - self.track_table.tracks.len()),
      Some(TrackTableContext::MadeForYou) => self
        .made_for_you_tracks
        .as_ref()
        .map(|p| p.total as usize - p.items.len()),
      _ => None,
    }
  }

  /// Whether the given search block has more pages past what is loaded.
  /// A full last page means more can be fetched: the search `total`
  /// under-reports for many queries, so gating on it kills the load-more
  /// row early (same disease as the artist top tracks).
  pub fn search_block_has_more(&self, block: &SearchResultBlock) -> bool {
    match block {
      SearchResultBlock::AlbumSearch => self
        .search_results
        .albums
        .as_ref()
        .is_some_and(page_has_more),
      SearchResultBlock::SongSearch => self
        .search_results
        .tracks
        .as_ref()
        .is_some_and(page_has_more),
      SearchResultBlock::ArtistSearch => self
        .search_results
        .artists
        .as_ref()
        .is_some_and(page_has_more),
      SearchResultBlock::PlaylistSearch => self
        .search_results
        .playlists
        .as_ref()
        .is_some_and(page_has_more),
      SearchResultBlock::ShowSearch => self
        .search_results
        .shows
        .as_ref()
        .is_some_and(page_has_more),
      SearchResultBlock::Empty => false,
    }
  }

  /// Whether the given search block has a page loaded already.
  pub fn search_block_loaded(&self, block: &SearchResultBlock) -> bool {
    match block {
      SearchResultBlock::AlbumSearch => self.search_results.albums.is_some(),
      SearchResultBlock::SongSearch => self.search_results.tracks.is_some(),
      SearchResultBlock::ArtistSearch => self.search_results.artists.is_some(),
      SearchResultBlock::PlaylistSearch => self.search_results.playlists.is_some(),
      SearchResultBlock::ShowSearch => self.search_results.shows.is_some(),
      SearchResultBlock::Empty => false,
    }
  }

  /// Expand the given search tab: mark it selected and fetch its first page
  /// if it has not been loaded yet.
  pub fn load_search_block(&mut self, block: &SearchResultBlock) {
    self.search_results.selected_block = block.clone();
    if self.search_results.query.is_empty() || self.search_block_loaded(block) {
      return;
    }
    self.is_fetching_next_page = true;
    self.dispatch(IoEvent::GetMoreSearchResults(block.clone()));
  }

  /// Dispatch a fetch of the next page for the given search block. The next
  /// offset is derived backend-side from the block's current Page.offset.
  pub fn load_more_search_block(&mut self, block: &SearchResultBlock) {
    if self.is_fetching_next_page || self.search_results.query.is_empty() {
      return;
    }
    if !self.search_block_has_more(block) {
      return;
    }
    self.is_fetching_next_page = true;
    self.dispatch(IoEvent::GetMoreSearchResults(block.clone()));
  }

  /// Reset search state for a new search term.
  pub fn reset_search_results(&mut self) {
    self.search_results.albums = None;
    self.search_results.artists = None;
    self.search_results.playlists = None;
    self.search_results.tracks = None;
    self.search_results.shows = None;
    self.search_results.selected_album_index = None;
    self.search_results.selected_artists_index = None;
    self.search_results.selected_playlists_index = None;
    self.search_results.selected_tracks_index = None;
    self.search_results.selected_shows_index = None;
    self.search_results.selected_block = SearchResultBlock::Empty;
  }

  /// Fetch the next page of the current track-table context, mirroring the
  /// per-context paging in handlers/track_table.rs.
  pub fn load_more_tracks(&mut self) {
    match self.track_table.context {
      Some(TrackTableContext::MyPlaylists) => {
        if let (Some(playlists), Some(selected_playlist_index)) =
          (&self.playlists, &self.selected_playlist_index)
        {
          if let (Some(selected_playlist), Some(playlist_tracks)) = (
            playlists.items.get(selected_playlist_index.to_owned()),
            &self.playlist_tracks,
          ) {
            let offset = playlist_tracks.items.len() as u32;
            let playlist_id = selected_playlist.id.to_string();
            self.load_more_page(
              playlist_tracks.items.len(),
              playlist_tracks.total as usize,
              IoEvent::GetPlaylistItems(playlist_id, offset),
            );
          }
        }
      }
      Some(TrackTableContext::SavedTracks) => {
        self.get_current_user_saved_tracks_next();
      }
      Some(TrackTableContext::MadeForYou) => {
        if let (Some(selected_playlist_id), Some(playlist_tracks)) = (
          self.made_for_you_playlist_id(self.made_for_you_index),
          &self.made_for_you_tracks,
        ) {
          let offset = playlist_tracks.items.len() as u32;
          let playlist_id = selected_playlist_id;
          self.load_more_page(
            playlist_tracks.items.len(),
            playlist_tracks.total as usize,
            IoEvent::GetMadeForYouPlaylistItems(playlist_id, offset),
          );
        }
      }
      _ => {}
    }
  }
}
