mod catalog;
mod embed;
mod library;
mod playback;
mod playlists;
mod saved_state;

pub use saved_state::{sort_column_from_name, SavedState};

use crate::app::{
  ActiveBlock, AlbumTableContext, App, Artist, ArtistBlock, EpisodeTableContext, RouteId,
  ScrollableResultPages, SearchResultBlock, SelectedAlbum, SelectedFullAlbum, SelectedFullShow,
  SelectedShow, TrackSortColumn, TrackTableContext,
};
use crate::client_creds::ClientConfig;
use crate::library_cache::LibraryCache;
use crate::playlist_cache::{playlist_item_uri, PlaylistCache};
use anyhow::anyhow;
use chrono::{DateTime, Duration as ChronoDuration, Utc};
use rspotify::{
  clients::{BaseClient, OAuthClient},
  model::{
    AdditionalType, AlbumId, AlbumType, ArtistId, EpisodeId, FullArtist, FullTrack, Id, LibraryId,
    Market, Offset, Page, PlayContextId, PlayableId, PlayableItem, PlaylistId, PlaylistItem,
    PrivateUser, RepeatState, SavedAlbum, SavedTrack, SearchResult, SearchType, Show, ShowId,
    SimplifiedAlbum, SimplifiedPlaylist, SimplifiedShow, Token, TrackId, UserId,
  },
  AuthCodePkceSpotify, Config, Credentials, OAuth,
};
use serde::{Deserialize, Serialize};
#[cfg(test)]
use serde_json::json;
use std::{
  collections::{HashMap, HashSet},
  fs,
  path::PathBuf,
  sync::Arc,
  sync::OnceLock,
  time::{Duration, Instant, SystemTime},
};
use tokio::sync::Mutex;

/// (items_len, total, offset, limit) of a page, for paging decisions.
fn page_meta<T: serde::de::DeserializeOwned>(
  page: Option<&Page<T>>,
) -> Option<(usize, u32, u32, u32)> {
  page.map(|p| (p.items.len(), p.total, p.offset, p.limit))
}

/// Concatenate a freshly fetched page onto the previously loaded items,
/// skipping items whose key (id) is already present. Offset pagination can
/// overlap pages, and duplicate URIs in a play context are rejected by
/// Spotify, so the dedup keeps loaded rows playable too.
fn merge_page<T: serde::de::DeserializeOwned + Clone>(
  old: Option<&Page<T>>,
  new: Page<T>,
  offset: u32,
  total: u32,
  key: impl Fn(&T) -> String,
) -> Page<T> {
  let mut items = old.map(|p| p.items.clone()).unwrap_or_default();
  let mut seen = items
    .iter()
    .map(&key)
    .collect::<std::collections::HashSet<_>>();
  for item in new.items {
    if seen.insert(key(&item)) {
      items.push(item);
    }
  }
  Page {
    href: new.href,
    limit: new.limit,
    next: new.next,
    offset,
    previous: new.previous,
    total,
    items,
  }
}

#[derive(Debug, PartialEq)]
pub enum IoEvent {
  GetCurrentPlayback,
  RefreshAuthentication,
  GetPlaylists,
  GetDevices,
  GetSearchResults(String),
  GetMoreSearchResults(SearchResultBlock),
  SetTracksToTable(Vec<FullTrack>),
  GetMadeForYouPlaylistItems(String, u32),
  ResolveForYouPlaylistName(String),
  FetchForYouCovers,
  GetPlaylistItems(String, u32),
  LoadAllPlaylistItems(String),
  ReconcilePlaylistTracks(String),
  GetCurrentSavedTracks(Option<u32>),
  StartPlayback(Option<String>, Option<Vec<String>>, Option<usize>),
  StartPlaybackAt(Option<String>, Option<String>),
  UpdateSearchLimits(u32, u32),
  Seek(u32),
  NextTrack,
  PreviousTrack,
  Shuffle(bool),
  Repeat(RepeatState),
  PausePlayback,
  SetPlaybackState(bool, u64),
  ChangeVolume(u8),
  GetArtist(String, String),
  GetAlbumTracks(Box<SimplifiedAlbum>),
  GetAlbumTracksMore(String, u32),
  GetCurrentUserSavedAlbums(Option<u32>),
  CurrentUserSavedAlbumsContains(Vec<String>),
  CurrentUserSavedAlbumDelete(String),
  CurrentUserSavedAlbumAdd(String),
  UserUnfollowArtists(Vec<String>),
  UserFollowArtists(Vec<String>),
  UserFollowPlaylist(String, String, Option<bool>),
  UserUnfollowPlaylist(String, String),
  GetLyrics,
  GetCoverArt(String, String),
  GetTrackCredits(String),
  GetNowPlayingAlbumMeta(String),
  GetQueue,
  ToggleProcessSuspend,
  ResumeLastTrack(String),
  GetArtistAlbumsMore(String, u32),
  GetArtistSinglesMore(String, u32),
  GetArtistAppearsOnMore(String, u32),
  GetArtistTopTracksMore(String, String, u32),
  GetUser,
  RefreshUser,
  ToggleSaveTrack(String),
  GetRecentlyPlayed,
  GetMoreRecentlyPlayed(Option<String>),
  GetFollowedArtists(Option<String>),
  SetArtistsToTable(Vec<FullArtist>),
  UserArtistFollowCheck(Vec<String>),
  GetAlbum(String),
  TransferPlaybackToDevice(String),
  CacheDeviceId(String),
  TransferPlaybackToDeviceName(String),
  SoloistWsWatch {
    data_dir: PathBuf,
    device_name: String,
  },
  GetAlbumForTrack(String),
  CurrentUserSavedTracksContains(Vec<String>),
  GetCurrentUserSavedShows(Option<u32>),
  CurrentUserSavedShowsContains(Vec<String>),
  CurrentUserSavedShowDelete(String),
  CurrentUserSavedShowAdd(String),
  GetShowEpisodes(Box<SimplifiedShow>),
  GetShow(String),
  GetCurrentShowEpisodes(String, Option<u32>),
  AddItemToQueue(String),
  AddTrackToPlaylist(String, String, Option<Box<FullTrack>>),
  /// Create a private playlist, then add the track to it (name, track uri).
  CreatePlaylistThenAdd(String, String),
  RemoveTrackFromPlaylist(String, String),
  CleanCache,
  RefreshPlaylists,
  RefreshSavedTracks,
  RefreshSavedAlbums,
  RefreshSavedShows,
  RefreshPlaylistTracks(String),
  /// Silent background sync: diffs playlists and live-reconciles the open
  /// playlist's tracks to pick up external edits from Spotify Desktop/Web/Phone.
  SyncPlaylists,
  /// Startup-only restore: saved volume/shuffle/repeat apply only when
  /// nothing is already playing; last page/sort always restores.
  AutoRestore(Box<SavedState>),
}

impl IoEvent {
  /// Interactive playback controls that must preempt background browsing/sync.
  pub fn is_priority_control(&self) -> bool {
    matches!(
      self,
      IoEvent::StartPlayback(..)
        | IoEvent::StartPlaybackAt(..)
        | IoEvent::PausePlayback
        | IoEvent::SetPlaybackState(..)
        | IoEvent::NextTrack
        | IoEvent::PreviousTrack
        | IoEvent::Seek(..)
        | IoEvent::ChangeVolume(..)
        | IoEvent::Shuffle(..)
        | IoEvent::Repeat(..)
        | IoEvent::AddItemToQueue(..)
        | IoEvent::TransferPlaybackToDevice(..)
        | IoEvent::CacheDeviceId(..)
        | IoEvent::GetPlaylistItems(_, 0)
        | IoEvent::GetMadeForYouPlaylistItems(_, 0)
    )
  }
}

pub fn get_spotify(
  token: Token,
  client_config: &ClientConfig,
) -> (AuthCodePkceSpotify, SystemTime) {
  let token_expiry = token
    .expires_at
    .map(|t| SystemTime::from(t - chrono::Duration::try_seconds(10).unwrap()))
    .unwrap_or_else(SystemTime::now);

  let creds = Credentials::new_pkce(&client_config.client_id);
  let cache_path = client_config
    .get_or_build_paths()
    .map(|p| p.token_cache_path)
    .unwrap_or_else(|_| PathBuf::from(rspotify::DEFAULT_CACHE_PATH));
  let config = Config {
    cache_path,
    // Managed by `vault::write_token_file` so encrypted vaults never leak plaintext JSON.
    token_cached: false,
    token_refreshing: false,
    ..Default::default()
  };
  let spotify = AuthCodePkceSpotify::from_token_with_config(token, creds, OAuth::default(), config);
  (spotify, token_expiry)
}

#[derive(Clone)]
pub struct Network<'a> {
  pub spotify: AuthCodePkceSpotify,
  large_search_limit: u32,
  pub client_config: ClientConfig,
  pub app: &'a Arc<Mutex<App>>,
  playlist_cache: std::sync::Arc<std::sync::RwLock<PlaylistCache>>,
  library_cache: LibraryCache,
  saved_checked: HashMap<String, Instant>,
  tokens: f64,
  last_refill: Instant,
  api_backoff_until: Option<Instant>,
  last_heart_check: Option<String>,
  probed_playlists: HashSet<String>,
}

pub const API_RATE_PER_SEC: f64 = 6.0;
pub const API_BURST: f64 = 10.0;
const SAVED_CHECK_TTL: Duration = Duration::from_secs(300);
static SHARED_HTTP: OnceLock<reqwest::Client> = OnceLock::new();

pub fn shared_http_client() -> reqwest::Client {
  SHARED_HTTP
    .get_or_init(|| {
      crate::vault::init_tls_provider();
      reqwest::Client::builder()
        .use_rustls_tls()
        .min_tls_version(reqwest::tls::Version::TLS_1_2)
        .timeout(Duration::from_secs(10))
        .build()
        .expect("reqwest client with timeout builds")
    })
    .clone()
}

pub const API_MAX_LIMIT: u32 = 50;
const SEARCH_MAX_LIMIT: u32 = 10;

/// Merge a `library_contains` answer into the heart set. Returns true when
/// the set changed (insert or removal) so the caller can repaint.
fn apply_saved_flags(set: &mut HashSet<String>, ids: &[String], is_saved: &[bool]) -> bool {
  let mut changed = false;
  for (i, id) in ids.iter().enumerate() {
    match is_saved.get(i) {
      Some(true) => {
        changed |= set.insert(id.clone());
      }
      Some(false) => {
        changed |= set.remove(id);
      }
      None => {}
    }
  }
  changed
}

/// Download cover art off the sequential `Network` loop so the playbar
/// thumbnail never stalls behind Web API calls.
pub fn spawn_cover_fetch(app_arc: Arc<Mutex<App>>, item_id: String, url: String) {
  tokio::spawn(async move {
    let img = match crate::cover_art::load_cached(&url) {
      Some(cached) => Ok(cached),
      None => crate::cover_art::fetch(&url).await,
    };
    let is_artist = item_id.starts_with("artist:");
    let mut app = app_arc.lock().await;
    if let Ok(img) = img {
      if is_artist {
        app.artist_cover = Some((item_id, img));
      } else {
        app.cover_dominant_rgb = Some(crate::cover_art::extract_dominant_rgb(&img));
        app.cover_art = Some((item_id, img));
      }
      app.ui_dirty = true;
    }
    if is_artist {
      app.artist_cover_fetching = None;
    } else {
      app.cover_art_fetching = None;
    }
  });
}

impl<'a> Network<'a> {
  pub fn new(
    spotify: AuthCodePkceSpotify,
    client_config: ClientConfig,
    app: &'a Arc<Mutex<App>>,
  ) -> Self {
    let playlist_cache = app
      .try_lock()
      .map(|g| std::sync::Arc::clone(&g.playlist_cache))
      .unwrap_or_else(|_| std::sync::Arc::new(std::sync::RwLock::new(PlaylistCache::new())));
    Network {
      spotify,
      large_search_limit: API_MAX_LIMIT,
      client_config,
      app,
      playlist_cache,
      library_cache: LibraryCache::new(),
      saved_checked: HashMap::new(),
      tokens: API_BURST,
      last_refill: Instant::now(),
      api_backoff_until: None,
      last_heart_check: None,
      probed_playlists: HashSet::new(),
    }
  }

  /// Throttle outbound API calls so bursts (opening playlists, search tab
  /// expands) stay under Spotify's rate limit instead of tripping 429s.
  async fn pace(&mut self) {
    if let Some(until) = self.api_backoff_until {
      if let Some(remaining) = until.checked_duration_since(Instant::now()) {
        tokio::time::sleep(remaining).await;
      }
      self.api_backoff_until = None;
    }
    let now = Instant::now();
    self.tokens = (self.tokens
      + now.duration_since(self.last_refill).as_secs_f64() * API_RATE_PER_SEC)
      .clamp(0.0, API_BURST);
    self.last_refill = now;
    if self.tokens < 1.0 {
      let wait = Duration::from_secs_f64((1.0 - self.tokens) / API_RATE_PER_SEC);
      tokio::time::sleep(wait).await;
      self.tokens = 0.0;
      self.last_refill = Instant::now();
    } else {
      self.tokens -= 1.0;
    }
  }

  async fn send_soloist_or_fallback(&self, cmd: crate::soloist_ws::SoloistCmd) -> bool {
    if !self.app.lock().await.soloist_live {
      return false;
    }
    let Some(rx) = crate::soloist_ws::try_send_ack(cmd) else {
      return false;
    };
    matches!(
      tokio::time::timeout(Duration::from_millis(1500), rx).await,
      Ok(Ok(true))
    )
  }

  pub async fn handle_network_event(&mut self, io_event: IoEvent) {
    if self.app.lock().await.premium_required_blocked {
      return;
    }
    let debug = format!("{:?}", io_event);
    let text = match debug.find('(') {
      Some(pos) => debug[..pos].to_string(),
      None => debug,
    };
    let skip_pace = match &io_event {
      IoEvent::GetPlaylistItems(pid, 0) => {
        let mut pc = self.playlist_cache.write().unwrap();
        pc.ensure_playlist_loaded(pid);
        pc.lookup(pid)
          .map(|e| !e.items.is_empty() && !pc.is_polluted(pid))
          .unwrap_or(false)
      }
      IoEvent::GetMadeForYouPlaylistItems(pid, 0) => {
        let mut pc = self.playlist_cache.write().unwrap();
        pc.ensure_playlist_loaded(pid);
        pc.lookup(pid)
          .map(|e| !e.items.is_empty() && !pc.is_polluted(pid))
          .unwrap_or(false)
      }
      IoEvent::GetCurrentSavedTracks(None)
      | IoEvent::GetCurrentUserSavedAlbums(None)
      | IoEvent::GetCurrentUserSavedShows(None) => {
        self.library_cache.ensure_loaded();
        match &io_event {
          IoEvent::GetCurrentSavedTracks(None) => self.library_cache.get("saved_tracks").is_some(),
          IoEvent::GetCurrentUserSavedAlbums(None) => {
            self.library_cache.get("saved_albums").is_some()
          }
          IoEvent::GetCurrentUserSavedShows(None) => {
            self.library_cache.get("saved_shows").is_some()
          }
          _ => false,
        }
      }
      IoEvent::GetPlaylists => {
        self.library_cache.ensure_loaded();
        self.library_cache.get("playlists").is_some()
      }
      IoEvent::GetUser => {
        self.library_cache.ensure_loaded();
        self
          .library_cache
          .get_typed::<PrivateUser>("profile")
          .is_some()
      }
      IoEvent::SetTracksToTable(_)
      | IoEvent::SetArtistsToTable(_)
      | IoEvent::UpdateSearchLimits(_, _)
      | IoEvent::CleanCache
      | IoEvent::FetchForYouCovers
      | IoEvent::GetCoverArt(_, _)
      | IoEvent::GetLyrics
      | IoEvent::GetTrackCredits(_)
      | IoEvent::GetNowPlayingAlbumMeta(_)
      | IoEvent::SoloistWsWatch { .. }
      | IoEvent::ToggleProcessSuspend
      | IoEvent::TransferPlaybackToDeviceName(_) => true,
      ev if ev.is_priority_control() => true,
      _ => false,
    };
    if !skip_pace {
      self.app.lock().await.log_request(text.clone());
    } else if matches!(
      &io_event,
      IoEvent::GetPlaylistItems(_, 0)
        | IoEvent::GetMadeForYouPlaylistItems(_, 0)
        | IoEvent::GetCurrentSavedTracks(None)
        | IoEvent::GetCurrentUserSavedAlbums(None)
        | IoEvent::GetCurrentUserSavedShows(None)
        | IoEvent::GetPlaylists
        | IoEvent::GetUser
    ) {
      self
        .app
        .lock()
        .await
        .log_request(format!("{text} (cached)"));
    }
    if skip_pace {
      let now = Instant::now();
      self.tokens = (self.tokens
        + now.duration_since(self.last_refill).as_secs_f64() * API_RATE_PER_SEC)
        .clamp(0.0, API_BURST);
      self.last_refill = now;
    } else {
      self.pace().await;
    }
    let is_mock = {
      let mut app = self.app.lock().await;
      app.api_tokens = self.tokens;
      app.api_tokens_updated = Some(Instant::now());
      app.api_backoff_until = self.api_backoff_until;
      app.mock_mode
    };
    if is_mock
      && matches!(
        io_event,
        IoEvent::GetUser
          | IoEvent::RefreshUser
          | IoEvent::GetPlaylists
          | IoEvent::GetCurrentSavedTracks(_)
          | IoEvent::GetCurrentUserSavedAlbums(_)
          | IoEvent::GetCurrentUserSavedShows(_)
          | IoEvent::GetFollowedArtists(_)
          | IoEvent::GetRecentlyPlayed
          | IoEvent::ReconcilePlaylistTracks(_)
      )
    {
      return;
    }
    match io_event {
      IoEvent::RefreshAuthentication => {
        self.refresh_authentication().await;
      }
      IoEvent::GetPlaylists => {
        self.get_current_user_playlists().await;
      }
      IoEvent::GetUser => {
        self.get_user().await;
      }
      IoEvent::RefreshUser => {
        self.refresh_user().await;
      }
      IoEvent::GetDevices => {
        self.get_devices().await;
      }
      IoEvent::GetCurrentPlayback => {
        self.get_current_playback().await;
      }
      IoEvent::SetTracksToTable(full_tracks) => {
        let count = full_tracks.len();
        self
          .set_tracks_to_table(full_tracks, vec![None; count], (0..count).collect(), false)
          .await;
      }
      IoEvent::GetSearchResults(search_term) => {
        self.get_search_results(search_term).await;
      }
      IoEvent::GetMoreSearchResults(block) => {
        self.get_more_search_results(block).await;
      }
      IoEvent::GetMadeForYouPlaylistItems(playlist_id, made_for_you_offset) => {
        self
          .get_made_for_you_playlist_tracks(playlist_id, made_for_you_offset)
          .await;
      }
      IoEvent::ResolveForYouPlaylistName(playlist_id) => {
        let (name, thumb) = match Self::oembed_playlist_info(&playlist_id).await {
          Ok(res) => res,
          Err(_) => (self.resolve_playlist_name(&playlist_id).await, None),
        };
        let mut app = self.app.lock().await;
        if let Some(url) = thumb {
          app.for_you_playlist_covers.insert(playlist_id.clone(), url);
        }
        app.add_pasted_playlist_to_for_you(name, playlist_id);
        app.ui_dirty = true;
      }
      IoEvent::FetchForYouCovers => {
        self.fetch_for_you_covers().await;
      }
      IoEvent::GetPlaylistItems(playlist_id, playlist_offset) => {
        if is_mock {
          if let Some(tracks) = crate::mock::tracks_for_playlist(&playlist_id) {
            let count = tracks.len();
            self
              .set_tracks_to_table(tracks, vec![None; count], (0..count).collect(), false)
              .await;
            return;
          }
        }
        self.get_playlist_tracks(playlist_id, playlist_offset).await;
      }
      IoEvent::LoadAllPlaylistItems(playlist_id) => {
        self.load_all_playlist_items(playlist_id).await;
      }
      IoEvent::ReconcilePlaylistTracks(playlist_id) => {
        let known_snap = {
          let app = self.app.lock().await;
          let bare = playlist_id
            .strip_prefix("spotify:playlist:")
            .unwrap_or(&playlist_id);
          app.playlists.as_ref().and_then(|p| {
            p.items
              .iter()
              .find(|pl| pl.id.id() == bare)
              .map(|pl| pl.snapshot_id.clone())
              .filter(|s| !s.is_empty())
          })
        };
        if self
          .reconcile_playlist_tracks(&playlist_id, known_snap.as_deref())
          .await
        {
          let still_viewed = {
            let app = self.app.lock().await;
            app.track_table_playlist_uri().as_deref() == Some(playlist_id.as_str())
              || (app.track_table.context == Some(TrackTableContext::MadeForYou)
                && app
                  .made_for_you_playlist_id(app.made_for_you_index)
                  .as_deref()
                  == Some(playlist_id.as_str()))
          };
          if !still_viewed {
            return;
          }
          self.sync_viewed_playlist_table(&playlist_id).await;
        }
      }
      IoEvent::AutoRestore(saved) => {
        let known = {
          let app = self.app.lock().await;
          app.playback_known
        };
        if !known {
          self.get_current_playback().await;
        }
        let (has_device, no_item) = {
          let app = self.app.lock().await;
          (
            app.current_playback_context.is_some(),
            app
              .current_playback_context
              .as_ref()
              .and_then(|c| c.item.as_ref())
              .is_none(),
          )
        };
        if has_device && no_item {
          if let Some(volume) = saved.volume {
            self.change_volume(volume).await;
          }
          self.restore_saved_playback_settings(&saved).await;
        }
        self.restore_saved_local_view(&saved).await;
      }
      IoEvent::GetCurrentSavedTracks(offset) => {
        self.get_current_user_saved_tracks(offset).await;
      }
      IoEvent::StartPlayback(context_uri, uris, offset) => {
        self.start_playback(context_uri, uris, offset).await;
      }
      IoEvent::StartPlaybackAt(context_uri, track_uri) => {
        self.start_playback_at(context_uri, track_uri).await;
      }
      IoEvent::UpdateSearchLimits(large_search_limit, _) => {
        self.large_search_limit = large_search_limit.min(API_MAX_LIMIT);
        let mut app = self.app.lock().await;
        app.large_search_limit = self.large_search_limit;
      }
      IoEvent::Seek(position_ms) => {
        if self
          .send_soloist_or_fallback(crate::soloist_ws::SoloistCmd::Seek(position_ms))
          .await
        {
          let mut app = self.app.lock().await;
          app.seek_pending = app.seek_pending.saturating_sub(1);
          if app.seek_pending == 0 {
            app.seek_ms = None;
          }
          app.mark_dirty();
        } else {
          self.seek(position_ms).await;
        }
      }
      IoEvent::NextTrack => {
        if !self
          .send_soloist_or_fallback(crate::soloist_ws::SoloistCmd::Next)
          .await
        {
          self.next_track().await;
        }
      }
      IoEvent::PreviousTrack => {
        if !self
          .send_soloist_or_fallback(crate::soloist_ws::SoloistCmd::Prev)
          .await
        {
          self.previous_track().await;
        }
      }
      IoEvent::Repeat(repeat_state) => {
        let next = match repeat_state {
          RepeatState::Off => RepeatState::Context,
          RepeatState::Context => RepeatState::Track,
          RepeatState::Track => RepeatState::Off,
        };
        if self
          .send_soloist_or_fallback(crate::soloist_ws::SoloistCmd::Repeat(next))
          .await
        {
          let mut app = self.app.lock().await;
          app.repeat_pending = app.repeat_pending.saturating_sub(1);
          app.mark_dirty();
        } else {
          self.repeat(repeat_state).await;
        }
      }
      IoEvent::PausePlayback => {
        if !self
          .send_soloist_or_fallback(crate::soloist_ws::SoloistCmd::Pause)
          .await
        {
          self.pause_playback().await;
        }
      }
      IoEvent::SetPlaybackState(playing, gen) => {
        let cmd = if playing {
          crate::soloist_ws::SoloistCmd::Play(None)
        } else {
          crate::soloist_ws::SoloistCmd::Pause
        };
        if self.send_soloist_or_fallback(cmd).await {
          let mut app = self.app.lock().await;
          if app.play_toggle_gen == gen {
            app.mark_dirty();
          }
        } else {
          self.set_playback_state(playing, gen).await;
        }
      }
      IoEvent::ChangeVolume(volume) => {
        if self
          .send_soloist_or_fallback(crate::soloist_ws::SoloistCmd::Volume(volume))
          .await
        {
          let mut app = self.app.lock().await;
          if app.volume_preview == Some(volume) {
            app.volume_preview = None;
          }
          app.mark_dirty();
        } else {
          self.change_volume(volume).await;
        }
      }
      IoEvent::GetArtist(artist_id, input_artist_name) => {
        self.get_artist(artist_id, input_artist_name).await;
      }
      IoEvent::GetAlbumTracks(album) => {
        self.get_album_tracks(album).await;
      }
      IoEvent::GetAlbumTracksMore(album_id, offset) => {
        self.get_album_tracks_more(album_id, offset).await;
      }
      IoEvent::GetCurrentUserSavedAlbums(offset) => {
        self.get_current_user_saved_albums(offset).await;
      }
      IoEvent::CurrentUserSavedAlbumsContains(album_ids) => {
        self.current_user_saved_albums_contains(album_ids).await;
      }
      IoEvent::CurrentUserSavedAlbumDelete(album_id) => {
        self.current_user_saved_album_delete(album_id).await;
      }
      IoEvent::CurrentUserSavedAlbumAdd(album_id) => {
        self.current_user_saved_album_add(album_id).await;
      }
      IoEvent::UserUnfollowArtists(artist_ids) => {
        self.user_unfollow_artists(artist_ids).await;
      }
      IoEvent::UserFollowArtists(artist_ids) => {
        self.user_follow_artists(artist_ids).await;
      }
      IoEvent::UserFollowPlaylist(playlist_owner_id, playlist_id, is_public) => {
        self
          .user_follow_playlist(playlist_owner_id, playlist_id, is_public)
          .await;
      }
      IoEvent::UserUnfollowPlaylist(user_id, playlist_id) => {
        self.user_unfollow_playlist(user_id, playlist_id).await;
      }
      IoEvent::GetLyrics => {
        self.get_lyrics().await;
      }
      IoEvent::GetCoverArt(item_id, url) => {
        spawn_cover_fetch(Arc::clone(self.app), item_id, url);
      }
      IoEvent::GetTrackCredits(track_id) => {
        self.get_track_credits(track_id).await;
      }
      IoEvent::GetNowPlayingAlbumMeta(album_id) => {
        self.get_now_playing_album_meta(album_id).await;
      }
      IoEvent::GetQueue => {
        self.get_queue().await;
      }
      IoEvent::ResumeLastTrack(uri) => {
        self.resume_last_track(uri).await;
      }
      IoEvent::ToggleProcessSuspend => {
        let suspended = { self.app.lock().await.processes_suspended };
        match crate::platform::spotify::find_root_pid() {
          Some(root) => {
            if suspended {
              crate::platform::spotify::suspend_processes(root);
            } else {
              crate::platform::spotify::resume_processes(root);
            }
          }
          None => {
            let mut app = self.app.lock().await;
            app.processes_suspended = false;
            app.push_api_error("Spotify process not found".to_string());
          }
        }
      }
      IoEvent::GetArtistAlbumsMore(artist_id, offset) => {
        self.get_artist_albums_more(artist_id, offset).await;
      }
      IoEvent::GetArtistSinglesMore(artist_id, offset) => {
        self.get_artist_singles_more(artist_id, offset).await;
      }
      IoEvent::GetArtistAppearsOnMore(artist_id, offset) => {
        self.get_artist_appears_on_more(artist_id, offset).await;
      }
      IoEvent::GetArtistTopTracksMore(artist_id, artist_name, offset) => {
        self
          .get_artist_top_tracks_more(artist_id, artist_name, offset)
          .await;
      }
      IoEvent::ToggleSaveTrack(track_id) => {
        self.toggle_save_track(track_id).await;
      }
      IoEvent::GetRecentlyPlayed => {
        self.get_recently_played().await;
      }
      IoEvent::GetMoreRecentlyPlayed(before) => {
        self.get_more_recently_played(before).await;
      }
      IoEvent::GetFollowedArtists(after) => {
        self.get_followed_artists(after).await;
      }
      IoEvent::SetArtistsToTable(full_artists) => {
        self.set_artists_to_table(full_artists).await;
      }
      IoEvent::UserArtistFollowCheck(artist_ids) => {
        self.user_artist_check_follow(artist_ids).await;
      }
      IoEvent::GetAlbum(album_id) => {
        self.get_album(album_id).await;
      }
      IoEvent::TransferPlaybackToDevice(device_id) => {
        self.transfer_playback_to_device(device_id).await;
      }
      IoEvent::CacheDeviceId(device_id) => {
        let _ = self.client_config.set_device_id(device_id);
        self.get_current_playback().await;
      }
      IoEvent::TransferPlaybackToDeviceName(name) => {
        let spotify = self.spotify.clone();
        let app = std::sync::Arc::clone(self.app);
        tokio::spawn(async move {
          for attempt in 0..15 {
            if let Ok(devices) = spotify.device().await {
              if let Some(d) = devices.iter().find(|d| d.name.eq_ignore_ascii_case(&name)) {
                if let Some(id) = d.id.clone() {
                  if !d.is_active {
                    let _ = spotify.transfer_playback(&id, Some(false)).await;
                  }
                  app.lock().await.dispatch(IoEvent::CacheDeviceId(id));
                }
                return;
              }
            }
            let wait_secs = if attempt < 5 { 1 } else { 2 };
            tokio::time::sleep(std::time::Duration::from_secs(wait_secs)).await;
          }
          app.lock().await.handle_error(anyhow!(
            "device '{}' not found — on first soloist run, pair it once from the Spotify desktop or mobile app (after that it persists)",
            name
          ));
        });
      }
      IoEvent::SoloistWsWatch {
        data_dir,
        device_name,
      } => {
        let app = std::sync::Arc::clone(self.app);
        tokio::spawn(async move {
          crate::soloist_ws::watch(app, data_dir, device_name).await;
        });
      }
      IoEvent::GetAlbumForTrack(track_id) => {
        self.get_album_for_track(track_id).await;
      }
      IoEvent::Shuffle(shuffle_state) => {
        if self
          .send_soloist_or_fallback(crate::soloist_ws::SoloistCmd::Shuffle(!shuffle_state))
          .await
        {
          self.app.lock().await.mark_dirty();
        } else {
          self.shuffle(shuffle_state).await;
        }
      }
      IoEvent::CurrentUserSavedTracksContains(track_ids) => {
        self.current_user_saved_tracks_contains(track_ids).await;
      }
      IoEvent::GetCurrentUserSavedShows(offset) => {
        self.get_current_user_saved_shows(offset).await;
      }
      IoEvent::CurrentUserSavedShowsContains(show_ids) => {
        self.current_user_saved_shows_contains(show_ids).await;
      }
      IoEvent::CurrentUserSavedShowDelete(show_id) => {
        self.current_user_saved_shows_delete(show_id).await;
      }
      IoEvent::CurrentUserSavedShowAdd(show_id) => {
        self.current_user_saved_shows_add(show_id).await;
      }
      IoEvent::GetShowEpisodes(show) => {
        self.get_show_episodes(show).await;
      }
      IoEvent::GetShow(show_id) => {
        self.get_show(show_id).await;
      }
      IoEvent::GetCurrentShowEpisodes(show_id, offset) => {
        self.get_current_show_episodes(show_id, offset).await;
      }
      IoEvent::AddItemToQueue(item) => {
        if !self
          .send_soloist_or_fallback(crate::soloist_ws::SoloistCmd::AddToQueue(item.clone()))
          .await
        {
          self.add_item_to_queue(item).await;
        }
      }
      IoEvent::AddTrackToPlaylist(uri, playlist_id, track) => {
        self.add_track_to_playlist(uri, playlist_id, track).await;
      }
      IoEvent::CreatePlaylistThenAdd(name, uri) => {
        self.create_playlist_then_add(name, uri).await;
      }
      IoEvent::RemoveTrackFromPlaylist(uri, playlist_id) => {
        self.remove_track_from_playlist(uri, playlist_id).await;
      }
      IoEvent::CleanCache => {
        self.library_cache.clear();
        if let Ok(mut pc) = self.playlist_cache.write() {
          pc.clear();
        }
        crate::cover_art::clear_cache();
        let mut app = self.app.lock().await;
        app.playlist_uri_map.clear();
        app.set_status("Cache cleared", Some(2500));
      }
      IoEvent::RefreshPlaylists => {
        self
          .app
          .lock()
          .await
          .set_status("Refreshing playlists...", None);
        self.refresh_playlists().await;
        self
          .app
          .lock()
          .await
          .set_status("Playlists refreshed", Some(2000));
      }
      IoEvent::RefreshSavedTracks => {
        self
          .app
          .lock()
          .await
          .set_status("Refreshing liked songs...", None);
        self.refresh_saved_tracks().await;
        self
          .app
          .lock()
          .await
          .set_status("Liked songs refreshed", Some(2000));
      }
      IoEvent::RefreshSavedAlbums => {
        self
          .app
          .lock()
          .await
          .set_status("Refreshing albums...", None);
        self.refresh_saved_albums().await;
        self
          .app
          .lock()
          .await
          .set_status("Albums refreshed", Some(2000));
      }
      IoEvent::RefreshSavedShows => {
        self
          .app
          .lock()
          .await
          .set_status("Refreshing shows...", None);
        self.refresh_saved_shows().await;
        self
          .app
          .lock()
          .await
          .set_status("Shows refreshed", Some(2000));
      }
      IoEvent::RefreshPlaylistTracks(playlist_id) => {
        self
          .app
          .lock()
          .await
          .set_status("Refreshing playlist...", None);
        self.refresh_playlist_tracks(&playlist_id).await;
        self
          .app
          .lock()
          .await
          .set_status("Playlist refreshed", Some(2000));
      }
      IoEvent::SyncPlaylists => {
        self.sync_playlists().await;
      }
    };

    let mut app = self.app.lock().await;
    app.is_loading = false;
  }

  fn parse_retry_after(msg: &str) -> Option<u64> {
    msg.find("Retry-After").and_then(|i| {
      msg[i..]
        .split(|c: char| !c.is_ascii_digit())
        .find(|s| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit()))
        .and_then(|s| s.parse().ok())
    })
  }

  fn is_premium_blocked_error(message: &str) -> bool {
    let lower = message.to_ascii_lowercase();
    (lower.contains("403") || lower.contains("forbidden"))
      && (lower.contains("active premium subscription required")
        || lower.contains("premium required"))
  }

  async fn handle_error(&mut self, e: anyhow::Error) {
    let message = e.to_string();
    if Self::is_premium_blocked_error(&message) {
      let mut app = self.app.lock().await;
      if !app.premium_required_blocked {
        app.premium_required_blocked = true;
        app.handle_error(e);
      }
      return;
    }
    if message.contains("401") || message.contains("Unauthorized") {
      let mut app = self.app.lock().await;
      if !app.auth_reauth_required {
        app.dispatch(crate::backend::IoEvent::RefreshAuthentication);
      } else {
        app.handle_error(e);
      }
      return;
    }
    if (message.contains("404") || message.contains("Not Found"))
      && self.client_config.device_id.take().is_some()
    {
      let mut app = self.app.lock().await;
      app.dispatch(IoEvent::GetDevices);
    }
    if message.contains("429") || message.contains("Too Many Requests") {
      let secs = Self::parse_retry_after(&message).unwrap_or(30);
      self.api_backoff_until =
        Some(Instant::now() + Duration::from_secs(secs) + Duration::from_millis(200));
    }
    let mut app = self.app.lock().await;
    app.handle_error(e);
  }

  fn empty_page<T: serde::de::DeserializeOwned>() -> Page<T> {
    Page {
      href: String::new(),
      items: vec![],
      limit: 0,
      next: None,
      offset: 0,
      previous: None,
      total: 0,
    }
  }

  async fn bearer_token(&self) -> Option<String> {
    match self.spotify.token.lock().await {
      Ok(guard) => (*guard).as_ref().map(|t| t.access_token.clone()),
      Err(_) => None,
    }
  }

  async fn error_with_probe(&self, e: impl std::fmt::Debug, url: &str) -> anyhow::Error {
    let mut msg = format!("{e:?}");
    if self.app.lock().await.has_api_error(&msg) {
      return anyhow!(msg);
    }
    if let Some(token) = self.bearer_token().await {
      match shared_http_client()
        .get(url)
        .bearer_auth(token)
        .send()
        .await
      {
        Ok(res) => {
          let status = res.status();
          if status.is_success() {
            msg.push_str(&format!(
              "\nraw probe: {status} (transient error; retry succeeded)"
            ));
          } else {
            let body: String = res
              .text()
              .await
              .unwrap_or_default()
              .chars()
              .take(300)
              .collect();
            msg.push_str(&format!("\nraw probe: {status} {body}"));
          }
        }
        Err(pe) => msg.push_str(&format!("\nraw probe failed: {pe}")),
      }
    }
    anyhow!(msg)
  }

  async fn refresh_authentication(&mut self) {
    match self.spotify.refetch_token().await {
      Ok(Some(mut new_token_info)) => {
        if new_token_info.refresh_token.is_none() {
          if let Some(old) = self.spotify.get_token().lock().await.unwrap().as_ref() {
            new_token_info.refresh_token = old.refresh_token.clone();
          }
        }
        let token_to_save = new_token_info.clone();
        let (new_spotify, new_token_expiry) = get_spotify(new_token_info, &self.client_config);
        self.spotify = new_spotify;
        let _ = crate::vault::write_token_file(
          &self.spotify.get_config().cache_path,
          &token_to_save,
          self.client_config.encrypt_secrets,
        );
        let mut app = self.app.lock().await;
        app.spotify_token_expiry = new_token_expiry;
      }
      Ok(None) => {
        let mut app = self.app.lock().await;
        app.auth_reauth_required = true;
        app.handle_error(anyhow!(
          "Spotify session can't be refreshed — restart sptune to log in again in the browser."
        ));
      }
      Err(e) => {
        let msg = e.to_string();
        if msg.contains("invalid_grant") || msg.contains("invalid_client") {
          let _ = std::fs::remove_file(self.spotify.get_config().cache_path.clone());
          let mut app = self.app.lock().await;
          app.auth_reauth_required = true;
          app.handle_error(anyhow!(
            "Spotify login expired (old pre-PKCE grant). Token cache deleted — restart sptune to log in again in the browser."
          ));
        }
      }
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn apply_saved_flags_reports_change_only_on_mutation() {
    let mut set = HashSet::new();
    let ids = vec!["a".to_string(), "b".to_string()];
    assert!(apply_saved_flags(&mut set, &ids, &[true, false]));
    assert!(set.contains("a"));
    assert!(!apply_saved_flags(&mut set, &ids, &[true, false]));
    assert!(apply_saved_flags(&mut set, &ids, &[false, false]));
    assert!(!set.contains("a"));
    assert!(!apply_saved_flags(&mut set, &ids, &[false]));
  }
}
