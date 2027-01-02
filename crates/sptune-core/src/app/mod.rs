mod navigation;
mod playback;
mod playlists;
mod settings;
mod types;

pub use types::*;

use super::user_config::{theme_presets, Theme, UserConfig};
use crate::backend::IoEvent;
use anyhow::anyhow;
use base64::Engine as _;
use chrono::{DateTime, Utc};
use ratatui::layout::Rect;
use ratatui::style::Color;
use rspotify::model::{
  album::{FullAlbum, SavedAlbum, SimplifiedAlbum},
  artist::FullArtist,
  context::CurrentPlaybackContext,
  device::Device,
  page::{CursorBasedPage, Page},
  playing::PlayHistory,
  playlist::{PlaylistItem, SimplifiedPlaylist},
  show::{FullShow, Show, SimplifiedEpisode, SimplifiedShow},
  track::{FullTrack, SavedTrack, SimplifiedTrack},
  user::PrivateUser,
  Id, PlayableItem, RepeatState,
};
use std::collections::{HashMap, VecDeque};
use std::sync::mpsc::Sender;
use std::{
  cmp::{max, min, Ordering},
  collections::HashSet,
  time::{Duration, Instant, SystemTime},
};

use arboard::Clipboard;
use serde::{Deserialize, Serialize};

pub struct App {
  pub instant_since_last_current_playback_poll: Instant,
  navigation_stack: Vec<Route>,
  pub lyrics: Option<Vec<(u128, String)>>,
  pub cover_art: Option<(String, image::DynamicImage)>,
  pub cover_dominant_rgb: Option<(u8, u8, u8)>,
  pub thumb_loader: crate::cover_art::ThumbLoader,
  pub cover_art_fetching: Option<String>,
  pub artist_cover: Option<(String, image::DynamicImage)>,
  pub artist_cover_fetching: Option<String>,
  pub cover_caps: crate::cover_art::CoverCaps,
  pub track_credits: Option<Vec<String>>,
  pub now_playing_album_meta: Option<NowPlayingAlbumMeta>,
  pub track_meta: Option<crate::metadata::TrackMeta>,
  pub queue_next: Option<String>,
  pub queue_items: Vec<PlayableItem>,
  pub queue_selected_index: usize,
  pub user_config: UserConfig,
  pub artists: Vec<FullArtist>,
  pub artist: Option<Artist>,
  pub album_table_context: AlbumTableContext,
  pub saved_album_tracks_index: usize,
  pub api_errors: Vec<ApiError>,
  pub error_scroll_offset: u16,
  pub current_playback_context: Option<CurrentPlaybackContext>,
  /// True while the soloist WS loop is feeding playback state; suppresses the Web API poll.
  pub soloist_live: bool,
  pub devices: Option<Vec<Device>>,
  pub input: Vec<char>,
  pub input_idx: usize,
  pub input_cursor_position: u16,
  pub liked_song_ids_set: HashSet<String>,
  // Rows are only highlighted once the user moves the selection or clicks a row, so a freshly op...
  pub selection_engaged: bool,
  pub sidebar_latched_block: Option<ActiveBlock>,
  pub hovered_library_index: Option<usize>,
  pub hovered_playlist_index: Option<usize>,
  pub hovered_list_index: Option<usize>,
  pub followed_artist_ids_set: HashSet<String>,
  pub saved_album_ids_set: HashSet<String>,
  pub saved_show_ids_set: HashSet<String>,
  pub large_search_limit: u32,
  pub library: Library,
  pub playlist_offset: u32,
  pub made_for_you_offset: u32,
  pub playlist_tracks: Option<Page<PlaylistItem>>,
  pub made_for_you_tracks: Option<Page<PlaylistItem>>,
  pub for_you_playlist_covers: std::collections::HashMap<String, String>,
  pub made_for_you_custom: Vec<(String, String)>,
  pub playlist_view: Option<(String, String)>,
  pub playlists: Option<Page<SimplifiedPlaylist>>,
  pub recently_played: SpotifyResultAndSelectedIndex<Option<CursorBasedPage<PlayHistory>>>,
  pub search_results: SearchResult,
  pub selected_album_simplified: Option<SelectedAlbum>,
  pub selected_album_full: Option<SelectedFullAlbum>,
  pub selected_device_index: Option<usize>,
  pub selected_playlist_index: Option<usize>,
  pub active_playlist_index: Option<usize>,
  pub playlist_scroll_offset: usize,
  pub size: Rect,
  pub song_progress_ms: u128,
  pub seek_ms: Option<u128>,
  pub scrubbing_playbar: bool,
  pub seek_pending: usize,
  pub play_toggle_gen: u64,
  pub play_toggle_pending: usize,
  pub repeat_pending: usize,
  pub track_end_polls: u8,
  pub volume_preview: Option<u8>,
  pub track_table: TrackTable,
  pub track_table_sort: Option<(TrackSortColumn, bool)>,
  pub active_playlist_id: Option<String>,
  pub playlist_sorts: std::collections::HashMap<String, (TrackSortColumn, bool)>,
  pub playlist_filter: Option<String>,
  pub playlist_filter_idx: usize,
  pub playlist_filter_cursor_position: u16,
  pub last_remove_time: Option<Instant>,
  pub last_load_more: Option<Instant>,
  pub api_tokens: f64,
  pub api_tokens_updated: Option<Instant>,
  pub api_backoff_until: Option<Instant>,
  pub track_table_added_at: Vec<Option<DateTime<Utc>>>,
  // Date Added was clicked while the playlist was only partially loaded; the sort applies to the...
  pub date_added_pending: bool,
  pub fill_target: Option<String>,
  pub track_table_raw_index: Vec<usize>,
  pub episode_table_context: EpisodeTableContext,
  pub selected_show_simplified: Option<SelectedShow>,
  pub selected_show_full: Option<SelectedFullShow>,
  pub user: Option<PrivateUser>,
  pub album_list_index: usize,
  pub made_for_you_index: usize,
  pub artists_list_index: usize,
  pub clipboard: Option<Clipboard>,
  pub shows_list_index: usize,
  pub episode_list_index: usize,
  pub help_docs_size: u32,
  pub help_menu_page: u32,
  pub help_menu_max_lines: u32,
  pub help_scroll_offset: u32,
  pub help_show_shortcuts: bool,
  pub is_loading: bool,
  pub status_message: Option<(String, Option<Instant>)>,
  pub playlist_cache: std::sync::Arc<std::sync::RwLock<crate::playlist_cache::PlaylistCache>>,
  pub playlist_open_gen: u64,
  pub playback_cmd_epoch: u64,
  pub last_playback_cmd_at: Option<Instant>,
  pub terminal_focused: bool,
  pub last_library_sync_at: Instant,
  pub library_sync_in_flight: bool,
  pub playlists_refreshed: bool,
  pub pinned_playlists: Vec<String>,
  pub ui_dirty: bool,
  pub ui_wake: Option<crate::event::UiWake>,
  pub io_tx: Option<Sender<IoEvent>>,
  pub is_fetching_current_playback: bool,
  /// True once the first live playback response has landed. Gates the
  /// Resume affordance: before that the playbar cannot tell "nothing
  /// playing" from "not asked yet", so it must not offer Resume.
  pub playback_known: bool,
  pub is_fetching_next_page: bool,
  pub spotify_token_expiry: SystemTime,
  /// Set when the stored grant is dead (pre-PKCE refresh token). Refresh
  /// would fail forever, so the 401 path and the expiry tick must stop
  /// re-dispatching RefreshAuthentication; the user must restart to re-login.
  pub auth_reauth_required: bool,
  /// Set when Spotify rejects API requests with 403 "Active premium
  /// subscription required". Stops polling and outgoing API calls so sptune
  /// surfaces the error once instead of hammering Spotify.
  pub premium_required_blocked: bool,
  pub dialog: Option<String>,
  pub confirm: bool,
  /// Cached playlist contents mirrored from the backend cache: playlist id ->
  /// item uris. Drives the "already in playlist" marker without extra requests.
  pub playlist_uri_map: HashMap<String, HashSet<String>>,
  /// Track captured when the add-to-playlist picker opens; the picker
  /// navigation must not change which track gets added.
  pub pending_track_uri: Option<String>,
  pub pending_track: Option<FullTrack>,
  pub playlist_picker_index: usize,
  /// Name-entry mode inside the add-to-playlist picker: Enter on the
  /// "+ New playlist" row flips this on, and typed chars land here.
  pub naming_playlist: bool,
  pub new_playlist_name: String,
  pub pending_remove_track_uri: Option<String>,
  pub pending_remove_playlist_id: Option<String>,
  pub pending_remove_track_name: Option<String>,
  pub pending_remove_playlist_name: Option<String>,
  pub show_library: bool,
  pub show_playlists: bool,
  pub sidebar_minimized: bool,
  pub sidebar_width_override: Option<u16>,
  pub library_height_override: Option<u16>,
  pub music_left_pct: Option<u16>,
  pub music_lyrics_pct: Option<u16>,
  pub music_cover_height: Option<u16>,
  pub music_copied_until: Option<std::time::Instant>,
  pub lyrics_scroll_offset: isize,
  pub for_you_paste_input: Option<String>,
  pub hidden_library_sections: Vec<String>,
  pub config_theme: Theme,
  pub theme_preset_index: Option<usize>,
  pub dev_view: bool,
  pub request_log: VecDeque<RequestLogEntry>,
  pub request_log_gen: u64,
  pub startup_at: Instant,
  pub first_draw_ms: Option<u64>,
  // Manual suspend state for the Spotify client's helper processes (playbar button + "Suspend/Resume").
  pub processes_suspended: bool,
  // Session override: set true when user clicks Resume so the 4s sweeper does not re-suspend.
  pub suspend_paused: bool,
  pub show_process_suspend: bool,
  pub desktop_notifications: bool,
  pub mock_mode: bool,
  pub last_notified_uri: Option<String>,
  pub visualizer: crate::visualizer::VizState,
  pub saved_last_track: Option<String>,
  pub request_log_index: Option<usize>,
}

impl Default for App {
  fn default() -> Self {
    App {
      lyrics: None,
      cover_art: None,
      cover_dominant_rgb: None,
      thumb_loader: crate::cover_art::ThumbLoader::new(),
      cover_art_fetching: None,
      artist_cover: None,
      artist_cover_fetching: None,
      cover_caps: crate::cover_art::CoverCaps::halfblocks(),
      track_credits: None,
      now_playing_album_meta: None,
      track_meta: None,
      queue_next: None,
      queue_items: vec![],
      queue_selected_index: 0,
      album_table_context: AlbumTableContext::Full,
      album_list_index: 0,
      made_for_you_index: 0,
      artists_list_index: 0,
      shows_list_index: 0,
      episode_list_index: 0,
      artists: vec![],
      artist: None,
      user_config: UserConfig::new(),
      saved_album_tracks_index: 0,
      recently_played: Default::default(),
      size: Rect::default(),
      selected_album_simplified: None,
      selected_album_full: None,
      library: Library {
        saved_tracks: ScrollableResultPages::new(),
        saved_albums: ScrollableResultPages::new(),
        saved_shows: ScrollableResultPages::new(),
        saved_artists: ScrollableResultPages::new(),
        show_episodes: ScrollableResultPages::new(),
        selected_index: 0,
      },
      liked_song_ids_set: HashSet::new(),
      selection_engaged: false,
      sidebar_latched_block: None,
      followed_artist_ids_set: HashSet::new(),
      saved_album_ids_set: HashSet::new(),
      saved_show_ids_set: HashSet::new(),
      navigation_stack: vec![DEFAULT_ROUTE],
      large_search_limit: 50,
      api_errors: Vec::new(),
      error_scroll_offset: 0,
      current_playback_context: None,
      soloist_live: false,
      devices: None,
      input: vec![],
      input_idx: 0,
      input_cursor_position: 0,
      playlist_offset: 0,
      made_for_you_offset: 0,
      playlist_tracks: None,
      made_for_you_tracks: None,
      for_you_playlist_covers: std::collections::HashMap::new(),
      made_for_you_custom: vec![],
      playlist_view: None,
      playlists: None,
      search_results: SearchResult {
        hovered_block: SearchResultBlock::SongSearch,
        selected_block: SearchResultBlock::Empty,
        albums: None,
        artists: None,
        playlists: None,
        shows: None,
        selected_album_index: None,
        selected_artists_index: None,
        selected_playlists_index: None,
        selected_tracks_index: None,
        selected_shows_index: None,
        query: String::new(),
        tracks: None,
      },
      song_progress_ms: 0,
      seek_ms: None,
      scrubbing_playbar: false,
      seek_pending: 0,
      play_toggle_gen: 0,
      play_toggle_pending: 0,
      repeat_pending: 0,
      track_end_polls: 0,
      volume_preview: None,
      selected_device_index: None,
      selected_playlist_index: None,
      active_playlist_index: None,
      playlist_scroll_offset: 0,
      track_table: Default::default(),
      track_table_sort: None,
      active_playlist_id: None,
      playlist_sorts: std::collections::HashMap::new(),
      playlist_filter: None,
      playlist_filter_idx: 0,
      playlist_filter_cursor_position: 0,
      last_remove_time: None,
      last_load_more: None,
      api_tokens: 10.0,
      api_tokens_updated: None,
      api_backoff_until: None,
      track_table_added_at: vec![],
      date_added_pending: false,
      fill_target: None,
      track_table_raw_index: vec![],
      episode_table_context: EpisodeTableContext::Full,
      selected_show_simplified: None,
      selected_show_full: None,
      user: None,
      instant_since_last_current_playback_poll: Instant::now(),
      clipboard: None,
      help_docs_size: 0,
      help_menu_page: 0,
      help_menu_max_lines: 0,
      help_scroll_offset: 0,
      help_show_shortcuts: false,
      is_loading: false,
      status_message: None,
      playlist_cache: std::sync::Arc::new(std::sync::RwLock::new(
        crate::playlist_cache::PlaylistCache::new(),
      )),
      playlist_open_gen: 0,
      playback_cmd_epoch: 0,
      last_playback_cmd_at: None,
      terminal_focused: true,
      last_library_sync_at: Instant::now(),
      library_sync_in_flight: false,
      playlists_refreshed: false,
      pinned_playlists: Vec::new(),
      ui_dirty: false,
      ui_wake: None,
      io_tx: None,
      is_fetching_current_playback: false,
      playback_known: false,
      is_fetching_next_page: false,
      spotify_token_expiry: SystemTime::now(),
      auth_reauth_required: false,
      premium_required_blocked: false,
      dialog: None,
      confirm: false,
      playlist_uri_map: HashMap::new(),
      pending_track_uri: None,
      pending_track: None,
      playlist_picker_index: 0,
      naming_playlist: false,
      new_playlist_name: String::new(),
      pending_remove_track_uri: None,
      pending_remove_playlist_id: None,
      pending_remove_track_name: None,
      pending_remove_playlist_name: None,
      show_library: true,
      show_playlists: true,
      sidebar_minimized: false,
      sidebar_width_override: None,
      library_height_override: None,
      music_left_pct: None,
      music_lyrics_pct: None,
      music_cover_height: None,
      music_copied_until: None,
      lyrics_scroll_offset: 0,
      for_you_paste_input: None,
      hovered_library_index: None,
      hovered_playlist_index: None,
      hovered_list_index: None,
      hidden_library_sections: vec![],
      config_theme: Theme::default(),
      theme_preset_index: None,
      dev_view: false,
      processes_suspended: false,
      suspend_paused: false,
      show_process_suspend: false,
      desktop_notifications: true,
      mock_mode: false,
      last_notified_uri: None,
      visualizer: crate::visualizer::VizState::new(),
      saved_last_track: None,
      request_log: VecDeque::new(),
      request_log_gen: 0,
      startup_at: Instant::now(),
      first_draw_ms: None,
      request_log_index: None,
    }
  }
}

/// "title – artist, artist" for the OSC 7501 status message. Empty when idle.
pub fn now_playing_title(ctx: Option<&CurrentPlaybackContext>) -> String {
  let Some(item) = ctx.and_then(|c| c.item.clone()) else {
    return String::new();
  };
  match item {
    PlayableItem::Track(track) => {
      let artists = track
        .artists
        .iter()
        .map(|a| a.name.as_str())
        .collect::<Vec<_>>()
        .join(", ");
      format!("{} – {artists}", track.name)
    }
    PlayableItem::Episode(episode) => episode.name,
    PlayableItem::Unknown(_) => String::new(),
  }
}

/// OSC 7501 program status: `working` (+ title) while playing, `idle` otherwise.
/// One escape sequence on stdout; unknown OSCs are ignored, so zero-risk.
pub fn emit_program_status(playing: bool, title: &str) {
  use std::io::Write as _;
  let body = if playing && !title.is_empty() {
    format!(
      "state=working:app=sptune:msg={}",
      base64::engine::general_purpose::STANDARD.encode(title)
    )
  } else if playing {
    "state=working:app=sptune".to_string()
  } else {
    "state=idle:app=sptune".to_string()
  };
  let _ = write!(std::io::stdout(), "\x1b]7501;{body}\x1b\\");
}

impl App {
  /// Log a request; repeats coalesce globally, keeping only latest timestamp (no tracetrail) — grouped display in tui.rs shows HH:MM header with counts.
  pub fn log_request(&mut self, text: String) {
    self.request_log_gen = self.request_log_gen.wrapping_add(1);
    let pos = self.request_log.iter().position(|e| e.text == text);
    if let Some(pos) = pos {
      let mut entry = self.request_log.remove(pos).unwrap();
      entry.count = entry.count.saturating_add(1);
      entry.instant = Instant::now();
      self.request_log.push_front(entry);
    } else {
      self.request_log.push_front(RequestLogEntry {
        text,
        count: 1,
        instant: Instant::now(),
      });
      self.request_log.truncate(100);
    }
  }

  pub fn new(
    io_tx: Sender<IoEvent>,
    user_config: UserConfig,
    spotify_token_expiry: SystemTime,
  ) -> App {
    App {
      io_tx: Some(io_tx),
      config_theme: user_config.theme,
      user_config,
      spotify_token_expiry,
      ..App::default()
    }
  }

  /// True for "next page" continuation fetches (offset > 0 or inherently a
  /// continuation). Initial opens (offset 0) are not throttled. The
  /// first-open background fill is exempt too: it completes the visible
  /// list, and dropping it leaves a partial cache forever.
  fn is_load_more_event(action: &IoEvent) -> bool {
    match action {
      IoEvent::GetMoreSearchResults(_) | IoEvent::GetMoreRecentlyPlayed(_) => true,
      IoEvent::GetPlaylistItems(_, offset)
      | IoEvent::GetMadeForYouPlaylistItems(_, offset)
      | IoEvent::GetAlbumTracksMore(_, offset)
      | IoEvent::GetArtistTopTracksMore(_, _, offset) => *offset > 0,
      _ => false,
    }
  }

  pub fn mark_dirty(&mut self) {
    self.ui_dirty = true;
    if let Some(wake) = &self.ui_wake {
      wake.wake();
    }
  }

  pub fn set_status(&mut self, msg: impl Into<String>, ttl_ms: Option<u64>) {
    let until = ttl_ms.map(|ms| Instant::now() + std::time::Duration::from_millis(ms));
    self.status_message = Some((msg.into(), until));
    self.mark_dirty();
  }

  pub fn clear_status(&mut self) {
    if self.status_message.take().is_some() {
      self.mark_dirty();
    }
  }

  pub fn dispatch(&mut self, action: IoEvent) {
    if Self::is_load_more_event(&action)
      && self
        .last_load_more
        .map(|t| t.elapsed() < Duration::from_secs(2))
        .unwrap_or(false)
    {
      return;
    }
    if Self::is_load_more_event(&action) {
      self.last_load_more = Some(Instant::now());
    }
    // `is_loading` will be set to false again after the async action has finished in network.rs Th...
    self.is_loading = !matches!(
      action,
      IoEvent::GetCurrentPlayback
        | IoEvent::CurrentUserSavedTracksContains(_)
        | IoEvent::GetCoverArt(_, _)
        | IoEvent::SoloistWsWatch { .. }
    );
    if let Some(io_tx) = &self.io_tx {
      if let Err(e) = io_tx.send(action) {
        self.is_loading = false;
        self.push_api_error(format!("dispatch failed: {}", e));
      };
    }
  }

  pub fn on_focus_gained(&mut self) {
    const FOCUS_SYNC_COOLDOWN_SECS: u64 = 15;
    self.terminal_focused = true;
    if self.mock_mode || self.premium_required_blocked {
      return;
    }
    if !self.library_sync_in_flight
      && self.last_library_sync_at.elapsed() >= Duration::from_secs(FOCUS_SYNC_COOLDOWN_SECS)
    {
      self.library_sync_in_flight = true;
      self.last_library_sync_at = Instant::now();
      self.dispatch(IoEvent::SyncPlaylists);
    }
    if !self.soloist_live && !self.is_fetching_current_playback {
      self.is_fetching_current_playback = true;
      self.dispatch(IoEvent::GetCurrentPlayback);
    }
  }

  pub fn update_on_tick(&mut self) -> bool {
    if let Some((_, Some(until))) = self.status_message {
      if Instant::now() >= until {
        self.status_message = None;
        self.ui_dirty = true;
      }
    }
    if self.get_current_route().active_block == ActiveBlock::MusicView {
      self.ensure_cover_art();
    }
    self.poll_current_playback();
    self.poll_playlist_sync();
    if let Some(CurrentPlaybackContext {
      item: Some(item),
      progress: Some(progress),
      is_playing,
      ..
    }) = &self.current_playback_context
    {
      let progress_ms = progress.num_milliseconds() as u128;
      let elapsed = if *is_playing {
        self
          .instant_since_last_current_playback_poll
          .elapsed()
          .as_millis()
      } else {
        0u128
      } + progress_ms;

      let duration_ms: u128 = match item {
        PlayableItem::Track(track) => track.duration.num_milliseconds() as u128,
        PlayableItem::Episode(episode) => episode.duration.num_milliseconds() as u128,
        _ => 0,
      };

      let new_progress = if elapsed < duration_ms {
        elapsed
      } else {
        duration_ms
      };
      let prev = self.song_progress_ms;
      self.song_progress_ms = new_progress;
      return (new_progress / 1000) != (prev / 1000);
    }
    false
  }

  pub fn handle_error(&mut self, e: anyhow::Error) {
    // Debug keeps the full anyhow chain (rspotify's parsed Spotify message); Display would reduce...
    let msg = format!("{e:?}");
    crate::log_file::error(&msg);
    self.push_api_error(msg);
    if self.get_current_route().id != RouteId::Error {
      self.error_scroll_offset = 0;
      self.push_navigation_stack(RouteId::Error, ActiveBlock::Error);
    }
  }

  pub fn push_api_error(&mut self, msg: String) {
    if let Some(existing) = self.api_errors.iter_mut().find(|e| e.text.contains(&msg)) {
      existing.count += 1;
      return;
    }
    if self.api_errors.len() >= 20 {
      self.api_errors.remove(0);
    }
    self.api_errors.push(ApiError {
      text: msg,
      count: 1,
    });
  }

  pub fn has_api_error(&self, msg: &str) -> bool {
    self.api_errors.iter().any(|e| e.text.contains(msg))
  }

  pub fn api_errors_text(&self) -> String {
    self
      .api_errors
      .iter()
      .enumerate()
      .map(|(i, e)| {
        if e.count > 1 {
          format!("{}: {} (×{})", i + 1, e.text, e.count)
        } else {
          format!("{}: {}", i + 1, e.text)
        }
      })
      .collect::<Vec<_>>()
      .join("\n\n")
  }

  fn copy_text(&mut self, text: String) {
    if self.clipboard.is_none() {
      self.clipboard = Clipboard::new().ok();
    }
    if let Some(clipboard) = self.clipboard.as_mut() {
      if let Err(e) = clipboard.set_text(text) {
        self.handle_error(anyhow!("failed to set clipboard content: {}", e));
      }
    }
  }

  pub fn copy_song_url(&mut self) {
    let url = match &self.current_playback_context {
      Some(CurrentPlaybackContext {
        item: Some(PlayableItem::Track(track)),
        ..
      }) => track
        .id
        .as_ref()
        .map(|id| format!("https://open.spotify.com/track/{}", id.id())),
      Some(CurrentPlaybackContext {
        item: Some(PlayableItem::Episode(episode)),
        ..
      }) => Some(format!(
        "https://open.spotify.com/episode/{}",
        episode.id.id()
      )),
      _ => None,
    };
    if let Some(url) = url {
      self.copy_text(url);
    }
  }

  pub fn copy_error(&mut self) {
    if self.api_errors.is_empty() {
      return;
    }
    let text = self.api_errors_text();
    self.copy_text(text);
  }

  pub fn copy_request_log(&mut self) {
    if self.request_log.is_empty() {
      return;
    }
    let text = self
      .request_log
      .iter()
      .map(|entry| {
        if entry.count > 1 {
          format!("{} x{}", entry.text, entry.count)
        } else {
          entry.text.clone()
        }
      })
      .collect::<Vec<String>>()
      .join("\n");
    self.copy_text(text);
  }

  pub fn copy_album_url(&mut self) {
    let url = match &self.current_playback_context {
      Some(CurrentPlaybackContext {
        item: Some(PlayableItem::Track(track)),
        ..
      }) => track
        .album
        .id
        .as_ref()
        .map(|id| format!("https://open.spotify.com/album/{}", id.id())),
      Some(CurrentPlaybackContext {
        item: Some(PlayableItem::Episode(episode)),
        ..
      }) => Some(format!(
        "https://open.spotify.com/show/{}",
        episode.show.id.id()
      )),
      _ => None,
    };
    if let Some(url) = url {
      self.copy_text(url);
    }
  }

  pub fn calculate_help_menu_offset(&mut self) {
    let old_offset = self.help_scroll_offset;

    if self.help_menu_max_lines < self.help_docs_size {
      self.help_scroll_offset = self.help_menu_page * self.help_menu_max_lines;
    }
    if self.help_scroll_offset > self.help_docs_size {
      self.help_scroll_offset = old_offset;
      self.help_menu_page = self.help_menu_page.saturating_sub(1);
    }
  }

  /// Manual suspend/resume of the Spotify client's helper processes. The
  /// state flips optimistically so the button label is instant; the backend
  /// reverts it when no Spotify process can be found (the Windows process
  /// scan alone can take a second).
  pub fn toggle_process_suspend(&mut self) {
    self.processes_suspended = !self.processes_suspended;
    self.suspend_paused = !self.processes_suspended;
    self.dispatch(IoEvent::ToggleProcessSuspend);
  }

  /// Resume Last Listening: start the previous session's last track. Only
  /// meaningful when nothing is playing; the backend applies the saved
  /// volume/repeat/shuffle on top.
  pub fn resume_last_listening(&mut self) {
    if let Some(uri) = self.saved_last_track.clone() {
      self.dispatch(IoEvent::ResumeLastTrack(uri));
    }
  }

  pub fn clamp_library_selection(&mut self) {
    let visible = visible_library_options(&self.hidden_library_sections);
    self.library.selected_index = self
      .library
      .selected_index
      .min(visible.len().saturating_sub(1));
  }
}
