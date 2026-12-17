use super::*;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct UiState {
  pub show_library: bool,
  pub show_playlists: bool,
  pub sidebar_minimized: bool,
  pub sidebar_width: Option<u16>,
  pub library_height: Option<u16>,
  pub music_left_pct: Option<u16>,
  pub music_lyrics_pct: Option<u16>,
  pub music_cover_height: Option<u16>,
  pub dev_view: bool,
  pub show_process_suspend: bool,
  pub desktop_notifications: bool,
  pub black_background: bool,
  pub theme_preset: Option<String>,
  pub visualizer_mode: Option<String>,
  pub pinned_playlists: Vec<String>,
}

impl Default for UiState {
  fn default() -> Self {
    Self {
      show_library: true,
      show_playlists: true,
      sidebar_minimized: false,
      sidebar_width: None,
      library_height: None,
      music_left_pct: None,
      music_lyrics_pct: None,
      music_cover_height: None,
      dev_view: false,
      show_process_suspend: false,
      desktop_notifications: false,
      black_background: false,
      theme_preset: None,
      visualizer_mode: None,
      pinned_playlists: Vec::new(),
    }
  }
}

impl UiState {
  pub fn from_app(app: &App) -> Self {
    Self {
      show_library: app.show_library,
      show_playlists: app.show_playlists,
      sidebar_minimized: app.sidebar_minimized,
      sidebar_width: app.sidebar_width_override,
      library_height: app.library_height_override,
      music_left_pct: app.music_left_pct,
      music_lyrics_pct: app.music_lyrics_pct,
      music_cover_height: app.music_cover_height,
      dev_view: app.dev_view,
      show_process_suspend: app.show_process_suspend,
      desktop_notifications: app.desktop_notifications,
      black_background: app.user_config.theme.background == Color::Rgb(0, 0, 0),
      theme_preset: app
        .theme_preset_index
        .and_then(|i| theme_presets().get(i).map(|(name, _)| name.to_string())),
      visualizer_mode: Some(app.visualizer.mode.name().to_string()),
      pinned_playlists: app.pinned_playlists.clone(),
    }
  }

  pub fn apply_to_app(&self, app: &mut App) {
    app.show_library = self.show_library;
    app.show_playlists = self.show_playlists;
    app.sidebar_minimized = self.sidebar_minimized;
    app.sidebar_width_override = self.sidebar_width;
    app.library_height_override = self.library_height;
    app.music_left_pct = self.music_left_pct;
    app.music_lyrics_pct = self.music_lyrics_pct;
    app.music_cover_height = self.music_cover_height;
    app.dev_view = self.dev_view;
    app.show_process_suspend = self.show_process_suspend;
    app.desktop_notifications = self.desktop_notifications;
    if let Some(mode) = self.visualizer_mode.as_deref() {
      app.visualizer.mode = crate::visualizer::VizMode::parse(mode);
    }
    app.pinned_playlists = self.pinned_playlists.clone();
  }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct NowPlayingAlbumMeta {
  pub album_id: String,
  pub copyrights: Vec<String>,
}

pub(super) fn artist_key(track: &FullTrack) -> String {
  track
    .artists
    .iter()
    .map(|artist| artist.name.as_str())
    .collect::<Vec<_>>()
    .join(", ")
}

pub const LIBRARY_OPTIONS: [&str; 7] = [
  "For you",
  "Recently Played",
  "Liked Songs",
  "Albums",
  "Artists",
  "Podcasts",
  "Queue",
];

/// Library sections not hidden via the '?' toggles (1-6).
pub fn visible_library_options(hidden: &[String]) -> Vec<&'static str> {
  LIBRARY_OPTIONS
    .iter()
    .copied()
    .filter(|option| !hidden.iter().any(|h| h == option))
    .collect()
}

/// Display width (columns) of a line, so the sidebar sizes itself to what
/// actually renders (♻ is two columns, not one).
fn disp_width(s: &str) -> usize {
  unicode_width::UnicodeWidthStr::width(s)
}

/// Case-insensitive subsequence fuzzy scorer (zero API calls, instant local filter).
/// Returns `Some(score)` if every char of `needle` appears in order in `haystack`.
pub fn fuzzy_match_score(haystack: &str, needle: &str) -> Option<i32> {
  let q = needle.trim();
  if q.is_empty() {
    return Some(0);
  }
  let mut q_chars = q.chars().flat_map(char::to_lowercase).peekable();
  let mut score = 0i32;
  let mut streak = 0i32;
  let mut prev_sep = true;
  for ch in haystack.chars().flat_map(char::to_lowercase) {
    if q_chars.peek() == Some(&ch) {
      q_chars.next();
      streak += 1;
      score += 10 + streak * 4 + if prev_sep { 8 } else { 0 };
      if q_chars.peek().is_none() {
        return Some(score);
      }
    } else {
      streak = 0;
    }
    prev_sep = !ch.is_alphanumeric();
  }
  None
}

/// Refresh glyph shared by sidebar titles and TUI layouts.
pub const REFRESH_GLYPH: &str = "♻ ";

pub(super) static PLAYLIST_ITEMS_CACHE_GEN: std::sync::atomic::AtomicU64 =
  std::sync::atomic::AtomicU64::new(0);

/// Invalidate the render thread's sidebar playlist-name cache across threads.
pub fn bust_playlist_items_cache() {
  PLAYLIST_ITEMS_CACHE_GEN.fetch_add(1, std::sync::atomic::Ordering::Release);
}

pub fn playlist_items_cache_gen() -> u64 {
  PLAYLIST_ITEMS_CACHE_GEN.load(std::sync::atomic::Ordering::Acquire)
}

/// Sidebar block titles, shared by the drawer (tui.rs) and the width
/// computation (layout.rs) so the two can never drift apart.
pub fn library_block_title(app: &App) -> String {
  app
    .user
    .as_ref()
    .and_then(|u| u.display_name.as_deref())
    .map(|name| format!("{}({}) Library", REFRESH_GLYPH, name))
    .unwrap_or_else(|| format!("{}{}", REFRESH_GLYPH, "Library"))
}

pub fn playlists_block_title() -> String {
  format!("{}{}", REFRESH_GLYPH, "Playlists")
}

/// Longest line the sidebar renders right now: both block titles plus every
/// visible library option and playlist name. Used to size the panel to its
/// content so nothing clips and no columns are wasted.
pub fn sidebar_max_content_len(app: &App) -> usize {
  let titles = [
    disp_width(&library_block_title(app)),
    disp_width(&playlists_block_title()),
  ];
  let library = visible_library_options(&app.hidden_library_sections)
    .iter()
    .map(|s| disp_width(s))
    .max()
    .unwrap_or(0);
  let playlists = cached_playlist_max_width(app);
  titles
    .into_iter()
    .chain([library, playlists])
    .max()
    .unwrap_or(0)
}

thread_local! {
  static PLAYLIST_MAX_WIDTH: std::cell::RefCell<(usize, usize, usize)> =
    const { std::cell::RefCell::new((0, 0, 0)) }; // (page_ptr, len, cached_width)
}

fn cached_playlist_max_width(app: &App) -> usize {
  let key = app
    .playlists
    .as_ref()
    .map(|p| (p as *const _ as usize, p.items.len()))
    .unwrap_or((0, 0));
  PLAYLIST_MAX_WIDTH.with(|cell| {
    let mut slot = cell.borrow_mut();
    if slot.0 == key.0 && slot.1 == key.1 {
      return slot.2;
    }
    let w = app
      .playlists
      .as_ref()
      .map(|p| {
        p.items
          .iter()
          .map(|i| disp_width(&i.name))
          .max()
          .unwrap_or(0)
      })
      .unwrap_or(0);
    *slot = (key.0, key.1, w);
    w
  })
}

pub(super) const DEFAULT_ROUTE: Route = Route {
  id: RouteId::MadeForYou,
  active_block: ActiveBlock::Empty,
  hovered_block: ActiveBlock::Empty,
};

#[derive(Clone, Debug)]
pub struct RequestLogEntry {
  pub text: String,
  pub count: u32,
  pub instant: std::time::Instant,
}

#[derive(Clone)]
pub struct ScrollableResultPages<T> {
  pub(super) index: usize,
  pub pages: Vec<T>,
}

impl<T> ScrollableResultPages<T> {
  pub fn new() -> ScrollableResultPages<T> {
    ScrollableResultPages {
      index: 0,
      pages: vec![],
    }
  }

  pub fn get_results(&self, at_index: Option<usize>) -> Option<&T> {
    self.pages.get(at_index.unwrap_or(self.index))
  }

  pub fn get_mut_results(&mut self, at_index: Option<usize>) -> Option<&mut T> {
    self.pages.get_mut(at_index.unwrap_or(self.index))
  }

  pub fn reverse_pages(&mut self) {
    self.pages.reverse();
    let len = self.pages.len();
    if len > 0 {
      self.index = len - 1 - self.index;
    }
  }

  pub fn add_pages(&mut self, new_pages: T) {
    self.pages.push(new_pages);
    self.index = self.pages.len() - 1;
  }
}

impl<T> Default for ScrollableResultPages<T> {
  fn default() -> Self {
    Self::new()
  }
}

#[derive(Default)]
pub struct SpotifyResultAndSelectedIndex<T> {
  pub index: usize,
  pub result: T,
}

#[derive(Clone)]
pub struct Library {
  pub selected_index: usize,
  pub saved_tracks: ScrollableResultPages<Page<SavedTrack>>,
  pub saved_albums: ScrollableResultPages<Page<SavedAlbum>>,
  pub saved_shows: ScrollableResultPages<Page<Show>>,
  pub saved_artists: ScrollableResultPages<CursorBasedPage<FullArtist>>,
  pub show_episodes: ScrollableResultPages<Page<SimplifiedEpisode>>,
}

#[derive(PartialEq, Debug, Clone)]
pub enum SearchResultBlock {
  AlbumSearch,
  SongSearch,
  ArtistSearch,
  PlaylistSearch,
  ShowSearch,
  Empty,
}

/// A full last page means more results exist: the search `total`
/// under-reports for many queries, so gating on it kills the load-more
/// row early (same disease as the artist top tracks).
pub(super) fn page_has_more<T: serde::de::DeserializeOwned>(page: &Page<T>) -> bool {
  page.limit > 0 && page.items.len() >= page.limit as usize
}

#[derive(PartialEq, Debug, Clone, Copy)]
pub enum ArtistBlock {
  TopTracks,
  Albums,
  Singles,
  EPs,
  AppearsOn,
  Empty,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum DialogContext {
  PlaylistWindow,
  PlaylistSearch,
  SeekTime,
  AddToPlaylist,
  ConfirmRemoveFromPlaylist,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum ActiveBlock {
  PlayBar,
  AlbumTracks,
  AlbumList,
  ArtistBlock,
  Empty,
  Error,
  HelpMenu,
  Input,
  Library,
  MyPlaylists,
  Podcasts,
  EpisodeTable,
  Queue,
  RecentlyPlayed,
  SearchResultBlock,
  SelectDevice,
  TrackTable,
  MadeForYou,
  Artists,
  MusicView,
  RequestLog,
  Dialog(DialogContext),
}

#[derive(Clone, PartialEq, Debug)]
pub enum RouteId {
  AlbumTracks,
  AlbumList,
  Artist,
  MusicView,
  Error,
  Queue,
  RecentlyPlayed,
  Search,
  SelectedDevice,
  TrackTable,
  MadeForYou,
  Artists,
  Podcasts,
  PodcastEpisodes,
  Dialog,
}

#[derive(Debug)]
pub struct Route {
  pub id: RouteId,
  pub active_block: ActiveBlock,
  pub hovered_block: ActiveBlock,
}

#[derive(Debug)]
pub struct ApiError {
  pub text: String,
  pub count: usize,
}

#[derive(PartialEq, Copy, Clone, Debug)]
pub enum TrackTableContext {
  MyPlaylists,
  AlbumSearch,
  PlaylistSearch,
  SavedTracks,
  MadeForYou,
}

#[derive(PartialEq, Eq, Copy, Clone, Debug)]
pub enum TrackSortColumn {
  Title,
  Artist,
  Album,
  Length,
  DateAdded,
}

#[derive(Clone, PartialEq, Debug, Copy)]
pub enum AlbumTableContext {
  Simplified,
  Full,
}

#[derive(Clone, PartialEq, Debug, Copy)]
pub enum EpisodeTableContext {
  Simplified,
  Full,
}

pub struct SearchResult {
  pub albums: Option<Page<SimplifiedAlbum>>,
  pub artists: Option<Page<FullArtist>>,
  pub playlists: Option<Page<SimplifiedPlaylist>>,
  pub tracks: Option<Page<FullTrack>>,
  pub shows: Option<Page<SimplifiedShow>>,
  pub selected_album_index: Option<usize>,
  pub selected_artists_index: Option<usize>,
  pub selected_playlists_index: Option<usize>,
  pub selected_tracks_index: Option<usize>,
  pub selected_shows_index: Option<usize>,
  /// Term the current results were fetched with; needed to fetch more pages.
  pub query: String,
  pub hovered_block: SearchResultBlock,
  pub selected_block: SearchResultBlock,
}

#[derive(Default)]
pub struct TrackTable {
  pub tracks: Vec<FullTrack>,
  pub selected_index: usize,
  pub scroll_offset: usize,
  pub context: Option<TrackTableContext>,
}

#[derive(Clone)]
pub struct SelectedShow {
  pub show: SimplifiedShow,
}

#[derive(Clone)]
pub struct SelectedFullShow {
  pub show: FullShow,
}

#[derive(Clone)]
pub struct SelectedAlbum {
  pub album: SimplifiedAlbum,
  pub tracks: Page<SimplifiedTrack>,
  pub selected_index: usize,
}

#[derive(Clone)]
pub struct SelectedFullAlbum {
  pub album: FullAlbum,
  pub selected_index: usize,
}

#[derive(Clone)]
pub struct Artist {
  pub artist_id: String,
  pub artist_name: String,
  pub albums: Page<SimplifiedAlbum>,
  pub singles: Page<SimplifiedAlbum>,
  pub eps: Page<SimplifiedAlbum>,
  pub appears_on: Page<SimplifiedAlbum>,
  pub related_artists: Vec<FullArtist>,
  pub top_tracks: Vec<FullTrack>,
  pub top_tracks_total: usize,
  pub top_tracks_has_more: bool,
  pub selected_album_index: usize,
  pub selected_singles_index: usize,
  pub selected_eps_index: usize,
  pub selected_appears_on_index: usize,
  pub selected_related_artist_index: usize,
  pub selected_top_track_index: usize,
  pub artist_hovered_block: ArtistBlock,
  pub artist_selected_block: ArtistBlock,
  pub image_url: Option<String>,
  pub is_following: Option<bool>,
  pub followers: Option<u32>,
  pub genres: Vec<String>,
  pub meta: Option<crate::metadata::ArtistMeta>,
}
