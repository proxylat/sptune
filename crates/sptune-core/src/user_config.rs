use crate::event::Key;
use anyhow::{anyhow, Result};
use ratatui::style::Color;
use serde::{Deserialize, Serialize};
use std::{
  fs,
  path::{Path, PathBuf},
};

const FILE_NAME: &str = "config.yml";
const CONFIG_DIR: &str = ".config";
const APP_CONFIG_DIR: &str = "sptune";

pub const DEFAULT_SPOTIFY_MEMORY_LIMIT_MB: usize = 150;

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct UserTheme {
  pub active: Option<String>,
  pub banner: Option<String>,
  pub error_border: Option<String>,
  pub error_text: Option<String>,
  pub hint: Option<String>,
  pub hovered: Option<String>,
  pub inactive: Option<String>,
  pub load_more: Option<String>,
  pub playbar_background: Option<String>,
  pub playbar_progress: Option<String>,
  pub playbar_progress_text: Option<String>,
  pub playbar_text: Option<String>,
  pub selected: Option<String>,
  pub text: Option<String>,
  pub header: Option<String>,
  pub background: Option<String>,
}

#[derive(Copy, Clone, Debug)]
pub struct Theme {
  pub active: Color,
  pub banner: Color,
  pub error_border: Color,
  pub error_text: Color,
  pub hint: Color,
  pub hovered: Color,
  pub inactive: Color,
  pub load_more: Color,
  pub playbar_background: Color,
  pub playbar_progress: Color,
  pub playbar_progress_text: Color,
  pub playbar_text: Color,
  pub selected: Color,
  pub text: Color,
  pub header: Color,
  pub background: Color,
}

impl Default for Theme {
  fn default() -> Self {
    Theme {
      active: Color::Cyan,
      banner: Color::LightCyan,
      error_border: Color::Red,
      error_text: Color::LightRed,
      hint: Color::Yellow,
      hovered: Color::Magenta,
      inactive: Color::Gray,
      load_more: Color::Yellow,
      playbar_background: Color::Black,
      playbar_progress: Color::LightCyan,
      playbar_progress_text: Color::LightCyan,
      playbar_text: Color::Reset,
      selected: Color::LightCyan,
      text: Color::Reset,
      header: Color::Cyan,
      background: Color::Rgb(0, 0, 0),
    }
  }
}

fn nearest_ansi(r: u8, g: u8, b: u8) -> Color {
  // 16-color ANSI palette approximate RGB values
  const PALETTE: [(Color, u8, u8, u8); 16] = [
    (Color::Black, 0, 0, 0),
    (Color::Red, 128, 0, 0),
    (Color::Green, 0, 128, 0),
    (Color::Yellow, 128, 128, 0),
    (Color::Blue, 0, 0, 128),
    (Color::Magenta, 128, 0, 128),
    (Color::Cyan, 0, 128, 128),
    (Color::Gray, 192, 192, 192),
    (Color::DarkGray, 128, 128, 128),
    (Color::LightRed, 255, 0, 0),
    (Color::LightGreen, 0, 255, 0),
    (Color::LightYellow, 255, 255, 0),
    (Color::LightBlue, 0, 0, 255),
    (Color::LightMagenta, 255, 0, 255),
    (Color::LightCyan, 0, 255, 255),
    (Color::White, 255, 255, 255),
  ];
  let mut best = PALETTE[0].0;
  let mut best_dist = u32::MAX;
  for (c, pr, pg, pb) in PALETTE {
    let dr = r as i32 - pr as i32;
    let dg = g as i32 - pg as i32;
    let db = b as i32 - pb as i32;
    let dist = (dr * dr + dg * dg + db * db) as u32;
    if dist < best_dist {
      best_dist = dist;
      best = c;
    }
  }
  best
}

fn downgrade_color(c: Color) -> Color {
  match c {
    Color::Rgb(r, g, b) => nearest_ansi(r, g, b),
    other => other,
  }
}

impl Theme {
  pub fn downgraded(&self) -> Self {
    Self {
      active: downgrade_color(self.active),
      banner: downgrade_color(self.banner),
      error_border: downgrade_color(self.error_border),
      error_text: downgrade_color(self.error_text),
      hint: downgrade_color(self.hint),
      hovered: downgrade_color(self.hovered),
      inactive: downgrade_color(self.inactive),
      load_more: downgrade_color(self.load_more),
      playbar_background: downgrade_color(self.playbar_background),
      playbar_progress: downgrade_color(self.playbar_progress),
      playbar_progress_text: downgrade_color(self.playbar_progress_text),
      playbar_text: downgrade_color(self.playbar_text),
      selected: downgrade_color(self.selected),
      text: downgrade_color(self.text),
      header: downgrade_color(self.header),
      background: downgrade_color(self.background),
    }
  }
}

/// Built-in palettes cycled from the gear settings menu. Only the visually
/// dominant slots are set; the rest keep the default theme.
/// Map 24-bit RGB to the nearest xterm-256 palette index (for macOS Terminal.app).
pub fn rgb_to_xterm256(r: u8, g: u8, b: u8) -> Color {
  if r == g && g == b {
    if r < 8 {
      return Color::Indexed(16);
    }
    if r > 248 {
      return Color::Indexed(231);
    }
    return Color::Indexed(232 + ((r as u16 - 8) * 24 / 247) as u8);
  }
  let rc = (r as u16 * 5 / 255) as u8;
  let gc = (g as u16 * 5 / 255) as u8;
  let bc = (b as u16 * 5 / 255) as u8;
  Color::Indexed(16 + 36 * rc + 6 * gc + bc)
}

pub fn theme_presets() -> [(&'static str, Theme); 3] {
  [
    (
      "Green",
      Theme {
        active: Color::Rgb(29, 185, 84),
        banner: Color::Rgb(30, 215, 96),
        hovered: Color::Rgb(30, 215, 96),
        load_more: Color::Rgb(155, 240, 180),
        playbar_progress: Color::Rgb(29, 185, 84),
        playbar_progress_text: Color::Rgb(29, 185, 84),
        selected: Color::White,
        header: Color::Rgb(29, 185, 84),
        hint: Color::Rgb(155, 240, 180),
        background: Color::Rgb(18, 18, 18),
        ..Default::default()
      },
    ),
    (
      "Dracula",
      Theme {
        active: Color::Rgb(189, 147, 249),
        banner: Color::Rgb(189, 147, 249),
        hovered: Color::Rgb(255, 121, 198),
        load_more: Color::Rgb(255, 184, 108),
        playbar_progress: Color::Rgb(80, 250, 123),
        playbar_progress_text: Color::Rgb(80, 250, 123),
        selected: Color::White,
        header: Color::Rgb(139, 233, 253),
        hint: Color::Rgb(255, 184, 108),
        background: Color::Rgb(40, 42, 54),
        ..Default::default()
      },
    ),
    (
      "Terracotta",
      Theme {
        active: Color::Rgb(217, 119, 87),
        banner: Color::Rgb(217, 119, 87),
        error_border: Color::Rgb(196, 77, 68),
        error_text: Color::Rgb(235, 128, 118),
        hint: Color::Rgb(224, 178, 122),
        hovered: Color::Rgb(158, 86, 59),
        inactive: Color::Rgb(145, 135, 125),
        playbar_background: Color::Rgb(62, 56, 50),
        playbar_progress: Color::Rgb(217, 119, 87),
        playbar_progress_text: Color::Rgb(196, 166, 138),
        playbar_text: Color::Rgb(240, 234, 226),
        selected: Color::Rgb(250, 246, 240),
        text: Color::Rgb(240, 234, 226),
        header: Color::Rgb(224, 159, 114),
        load_more: Color::Rgb(224, 178, 122),
        background: Color::Rgb(26, 24, 22),
      },
    ),
  ]
}

fn parse_key(key: String) -> Result<Key> {
  fn get_single_char(string: &str) -> char {
    match string.chars().next() {
      Some(c) => c,
      None => panic!(),
    }
  }

  match key.len() {
    1 => Ok(Key::Char(get_single_char(key.as_str()))),
    _ => {
      let sections: Vec<&str> = key.split('-').collect();

      if sections.len() > 2 {
        return Err(anyhow!(
          "Shortcut can only have 2 keys, \"{}\" has {}",
          key,
          sections.len()
        ));
      }

      match sections[0].to_lowercase().as_str() {
        "ctrl" => Ok(Key::Ctrl(get_single_char(sections[1]))),
        "alt" => Ok(Key::Alt(get_single_char(sections[1]))),
        "left" => Ok(Key::Left),
        "right" => Ok(Key::Right),
        "up" => Ok(Key::Up),
        "down" => Ok(Key::Down),
        "backspace" | "delete" => Ok(Key::Backspace),
        "del" => Ok(Key::Delete),
        "esc" | "escape" => Ok(Key::Esc),
        "pageup" => Ok(Key::PageUp),
        "pagedown" => Ok(Key::PageDown),
        "space" => Ok(Key::Char(' ')),
        "tab" => Ok(Key::Tab),
        _ => Err(anyhow!("The key \"{}\" is unknown.", sections[0])),
      }
    }
  }
}

fn check_reserved_keys(key: Key) -> Result<()> {
  let reserved = [
    Key::Char('h'),
    Key::Char('j'),
    Key::Char('k'),
    Key::Char('l'),
    Key::Char('H'),
    Key::Char('M'),
    Key::Char('L'),
    Key::Up,
    Key::Down,
    Key::Left,
    Key::Right,
    Key::Backspace,
    Key::Enter,
  ];
  for item in reserved.iter() {
    if key == *item {
      // TODO: Add pretty print for key
      return Err(anyhow!(
        "The key {:?} is reserved and cannot be remapped",
        key
      ));
    }
  }
  Ok(())
}

#[derive(Clone)]
pub struct UserConfigPaths {
  pub config_file_path: PathBuf,
}

#[derive(Default, Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct KeyBindingsString {
  back: Option<String>,
  next_page: Option<String>,
  previous_page: Option<String>,
  jump_to_start: Option<String>,
  jump_to_end: Option<String>,
  jump_to_album: Option<String>,
  jump_to_artist_album: Option<String>,
  jump_to_context: Option<String>,
  manage_devices: Option<String>,
  decrease_volume: Option<String>,
  increase_volume: Option<String>,
  toggle_playback: Option<String>,
  seek_backwards: Option<String>,
  seek_forwards: Option<String>,
  next_track: Option<String>,
  previous_track: Option<String>,
  help: Option<String>,
  shuffle: Option<String>,
  repeat: Option<String>,
  search: Option<String>,
  submit: Option<String>,
  copy_song_url: Option<String>,
  copy_album_url: Option<String>,
  copy_error: Option<String>,
  music_view: Option<String>,
  add_item_to_queue: Option<String>,
  add_to_playlist: Option<String>,
  refresh: Option<String>,
  clear_cache: Option<String>,
  search_in_playlist: Option<String>,
  remove_from_playlist: Option<String>,
  toggle_sidebar: Option<String>,
  resume_last_track: Option<String>,
}

#[derive(Clone)]
pub struct KeyBindings {
  pub back: Key,
  pub next_page: Key,
  pub previous_page: Key,
  pub jump_to_start: Key,
  pub jump_to_end: Key,
  pub jump_to_album: Key,
  pub jump_to_artist_album: Key,
  pub jump_to_context: Key,
  pub manage_devices: Key,
  pub decrease_volume: Key,
  pub increase_volume: Key,
  pub toggle_playback: Key,
  pub seek_backwards: Key,
  pub seek_forwards: Key,
  pub next_track: Key,
  pub previous_track: Key,
  pub help: Key,
  pub shuffle: Key,
  pub repeat: Key,
  pub search: Key,
  pub submit: Key,
  pub copy_song_url: Key,
  pub copy_album_url: Key,
  pub copy_error: Key,
  pub music_view: Key,
  pub add_item_to_queue: Key,
  pub add_to_playlist: Key,
  pub refresh: Option<Key>,
  pub clear_cache: Option<Key>,
  pub search_in_playlist: Option<Key>,
  pub remove_from_playlist: Option<Key>,
  pub toggle_sidebar: Option<Key>,
  pub resume_last_track: Option<Key>,
}

#[derive(Default, Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BehaviorConfigString {
  pub seek_milliseconds: Option<u32>,
  pub volume_increment: Option<u8>,
  pub tick_rate_milliseconds: Option<u64>,
  pub enable_text_emphasis: Option<bool>,
  pub seek_by_typing: Option<bool>,
  pub enforce_wide_search_bar: Option<bool>,
  pub liked_icon: Option<String>,
  pub shuffle_icon: Option<String>,
  pub repeat_track_icon: Option<String>,
  pub repeat_context_icon: Option<String>,
  pub playing_icon: Option<String>,
  pub paused_icon: Option<String>,
  pub set_window_title: Option<bool>,
  pub enable_mouse: Option<bool>,
  pub show_album_column: Option<bool>,
  pub show_artist_column: Option<bool>,
  pub show_length_column: Option<bool>,
  pub show_date_added_column: Option<bool>,
  pub enable_add_to_playlist: Option<bool>,
  pub in_playlist_icon: Option<String>,
  pub enable_remove_from_playlist: Option<bool>,
  pub max_display_length: Option<u16>,
  pub enable_animations: Option<bool>,
  pub pause_on_unfocus: Option<bool>,
  pub enable_lyrics: Option<bool>,
  pub enable_external_metadata: Option<bool>,
  pub playback_poll_secs: Option<u64>,
  pub lastfm_api_key: Option<String>,
  pub experimental_playlist_covers: Option<bool>,
  pub player_event_hook: Option<String>,
  pub cache_ttl_hours: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BehaviorConfig {
  pub seek_milliseconds: u32,
  pub volume_increment: u8,
  pub tick_rate_milliseconds: u64,
  pub enable_text_emphasis: bool,
  pub seek_by_typing: bool,
  pub enforce_wide_search_bar: bool,
  pub liked_icon: String,
  pub shuffle_icon: String,
  pub repeat_track_icon: String,
  pub repeat_context_icon: String,
  pub playing_icon: String,
  pub paused_icon: String,
  pub set_window_title: bool,
  pub enable_mouse: bool,
  pub show_album_column: bool,
  pub show_artist_column: bool,
  pub show_length_column: bool,
  pub show_date_added_column: bool,
  pub enable_add_to_playlist: bool,
  pub in_playlist_icon: String,
  pub enable_remove_from_playlist: bool,
  /// Maximum characters for name columns (song, artist, album). 0 = no limit.
  pub max_display_length: u16,
  pub enable_animations: bool,
  pub pause_on_unfocus: bool,
  pub enable_lyrics: bool,
  pub enable_external_metadata: bool,
  /// Playback "what's playing?" poll cadence while playing, in seconds.
  /// Cycle: 1 -> 2 -> 5 -> 10 -> 15 -> 30. Floor is 1s: sub-second
  /// polling would eat the token bucket and risk Spotify 429s.
  pub playback_poll_secs: u64,
  pub lastfm_api_key: Option<String>,
  /// Experimental: render the active cover art in a side panel beside playlist tracks.
  pub experimental_playlist_covers: bool,
  /// Optional shell command fired on track/playback changes with SPTUNE_* env vars.
  pub player_event_hook: Option<String>,
  /// Disk cache TTL in hours for library, playlists, and cover art (default: 24, minimum: 1).
  pub cache_ttl_hours: u64,
}

impl Default for BehaviorConfig {
  fn default() -> Self {
    Self {
      seek_milliseconds: 10_000,
      volume_increment: 10,
      tick_rate_milliseconds: 250,
      enable_text_emphasis: true,
      seek_by_typing: false,
      enforce_wide_search_bar: false,
      liked_icon: "♥".to_string(),
      shuffle_icon: "🔀".to_string(),
      repeat_track_icon: "🔂".to_string(),
      repeat_context_icon: "🔁".to_string(),
      playing_icon: "▶".to_string(),
      paused_icon: "⏸".to_string(),
      set_window_title: true,
      enable_mouse: true,
      show_album_column: true,
      show_artist_column: false,
      show_length_column: true,
      show_date_added_column: true,
      enable_add_to_playlist: true,
      in_playlist_icon: "✓".to_string(),
      enable_remove_from_playlist: false,
      max_display_length: 0,
      enable_animations: true,
      pause_on_unfocus: true,
      enable_lyrics: false,
      enable_external_metadata: false,
      playback_poll_secs: 5,
      lastfm_api_key: None,
      experimental_playlist_covers: false,
      player_event_hook: None,
      cache_ttl_hours: 24,
    }
  }
}

#[derive(Default, Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SpotifyConfigString {
  pub binary_path: Option<String>,
  pub auto_launch: Option<bool>,
  pub use_chromium_flags: Option<bool>,
  pub suspend_children: Option<bool>,
  pub trim_working_set: Option<bool>,
  pub memory_limit_mb: Option<u32>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SpotifyConfig {
  pub binary_path: String,
  pub auto_launch: bool,
  pub use_chromium_flags: bool,
  pub suspend_children: bool,
  pub trim_working_set: bool,
  pub memory_limit_mb: u32,
}

#[derive(Default, Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SoloistConfigString {
  pub enabled: Option<bool>,
  pub device_name: Option<String>,
  pub binary_path: Option<String>,
  pub keep_running: Option<bool>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SoloistConfig {
  pub enabled: bool,
  pub device_name: String,
  pub binary_path: String,
  pub keep_running: bool,
}

impl Default for SoloistConfig {
  fn default() -> Self {
    Self {
      enabled: false,
      device_name: "sptune".to_string(),
      binary_path: String::new(),
      keep_running: false,
    }
  }
}

#[derive(Default, Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TerminalConfigString {
  pub enable_mouse: Option<bool>,
  pub progress_seek: Option<bool>,
  pub unicode_borders: Option<bool>,
  pub truecolor: Option<bool>,
  pub alt_screen: Option<bool>,
  pub mouse_y_offset: Option<i16>,
}

#[derive(Clone, Debug)]
pub struct TerminalConfig {
  pub enable_mouse: bool,
  pub progress_seek: bool,
  pub unicode_borders: bool,
  pub truecolor: bool,
  pub alt_screen: bool,
  // Windows-only mouse row calibration (see EventConfig::mouse_y_offset).
  pub mouse_y_offset: i16,
}

impl Default for TerminalConfig {
  fn default() -> Self {
    Self {
      enable_mouse: true,
      progress_seek: true,
      unicode_borders: true,
      truecolor: true,
      alt_screen: true,
      mouse_y_offset: 0,
    }
  }
}

#[derive(Default, Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PlatformOverridesString {
  pub windows: Option<TerminalConfigString>,
  pub linux: Option<TerminalConfigString>,
  pub macos: Option<TerminalConfigString>,
}

#[derive(Default, Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UserConfigString {
  keybindings: Option<KeyBindingsString>,
  behavior: Option<BehaviorConfigString>,
  theme: Option<UserTheme>,
  spotify: Option<SpotifyConfigString>,
  soloist: Option<SoloistConfigString>,
  terminal: Option<TerminalConfigString>,
  platform: Option<PlatformOverridesString>,
}

#[derive(Clone)]
pub struct UserConfig {
  pub keys: KeyBindings,
  pub theme: Theme,
  pub behavior: BehaviorConfig,
  pub spotify: SpotifyConfig,
  pub soloist: SoloistConfig,
  pub terminal: TerminalConfig,
  pub path_to_config: Option<UserConfigPaths>,
}

impl Default for UserConfig {
  fn default() -> Self {
    Self::new()
  }
}

impl UserConfig {
  pub fn new() -> UserConfig {
    let mut cfg = UserConfig {
      theme: Default::default(),
      spotify: SpotifyConfig::default(),
      soloist: SoloistConfig::default(),
      keys: KeyBindings {
        back: Key::Char('q'),
        next_page: Key::Ctrl('d'),
        previous_page: Key::Ctrl('u'),
        jump_to_start: Key::Ctrl('a'),
        jump_to_end: Key::Ctrl('e'),
        jump_to_album: Key::Char('a'),
        jump_to_artist_album: Key::Char('A'),
        jump_to_context: Key::Char('o'),
        manage_devices: Key::Char('d'),
        decrease_volume: Key::Char('-'),
        increase_volume: Key::Char('+'),
        toggle_playback: Key::Char(' '),
        seek_backwards: Key::Char('<'),
        seek_forwards: Key::Char('>'),
        next_track: Key::Char('n'),
        previous_track: Key::Char('p'),
        help: Key::Char('?'),
        shuffle: Key::Ctrl('s'),
        repeat: Key::Ctrl('r'),
        search: Key::Char('/'),
        submit: Key::Enter,
        copy_song_url: Key::Char('c'),
        copy_album_url: Key::Char('C'),
        copy_error: Key::Char('y'),
        music_view: Key::Tab,
        add_item_to_queue: Key::Char('z'),
        add_to_playlist: Key::Char('a'),
        refresh: None,
        clear_cache: None,
        search_in_playlist: Some(Key::Ctrl('f')),
        remove_from_playlist: None,
        toggle_sidebar: Some(Key::Char('\\')),
        resume_last_track: Some(Key::Char('R')),
      },
      behavior: BehaviorConfig::default(),
      terminal: {
        let mut t = TerminalConfig::default();
        let term_prog = std::env::var("TERM_PROGRAM")
          .unwrap_or_default()
          .to_ascii_lowercase();
        if term_prog == "apple_terminal"
          || std::env::var("NO_COLOR")
            .map(|v| !v.is_empty())
            .unwrap_or(false)
        {
          t.truecolor = false;
        }
        // Windows legacy conhost lacks unicode borders; Windows Terminal (WT_SESSION)
        // and modern terminal emulators support full Unicode + truecolor.
        if cfg!(windows) && std::env::var_os("WT_SESSION").is_none() && term_prog.is_empty() {
          t.unicode_borders = false;
        }
        t
      },
      path_to_config: None,
    };
    if !cfg.terminal.truecolor {
      cfg.theme = cfg.theme.downgraded();
    }
    cfg
  }

  pub fn get_or_build_paths(&mut self) -> Result<()> {
    // A --config path set by the caller wins; the fresh-install gate checks
    // that same path, so the decline must land there too.
    if let Some(paths) = self.path_to_config.clone() {
      if let Some(parent) = paths.config_file_path.parent() {
        fs::create_dir_all(parent)?;
      }
      return Ok(());
    }
    match dirs::home_dir() {
      Some(home) => {
        let path = Path::new(&home);
        let home_config_dir = path.join(CONFIG_DIR);
        let app_config_dir = home_config_dir.join(APP_CONFIG_DIR);

        if !home_config_dir.exists() {
          fs::create_dir(&home_config_dir)?;
        }

        if !app_config_dir.exists() {
          fs::create_dir(&app_config_dir)?;
        }

        let config_file_path = &app_config_dir.join(FILE_NAME);

        let paths = UserConfigPaths {
          config_file_path: config_file_path.to_path_buf(),
        };
        self.path_to_config = Some(paths);
        Ok(())
      }
      None => Err(anyhow!("No $HOME directory found for client config")),
    }
  }

  pub fn load_keybindings(&mut self, keybindings: KeyBindingsString) -> Result<()> {
    macro_rules! to_keys {
      ($name: ident) => {
        if let Some(key_string) = keybindings.$name {
          self.keys.$name = parse_key(key_string)?;
          check_reserved_keys(self.keys.$name)?;
        }
      };
    }

    to_keys!(back);
    to_keys!(next_page);
    to_keys!(previous_page);
    to_keys!(jump_to_start);
    to_keys!(jump_to_end);
    to_keys!(jump_to_album);
    to_keys!(jump_to_artist_album);
    to_keys!(jump_to_context);
    to_keys!(manage_devices);
    to_keys!(decrease_volume);
    to_keys!(increase_volume);
    to_keys!(toggle_playback);
    to_keys!(seek_backwards);
    to_keys!(seek_forwards);
    to_keys!(next_track);
    to_keys!(previous_track);
    to_keys!(help);
    to_keys!(shuffle);
    to_keys!(repeat);
    to_keys!(search);
    to_keys!(submit);
    to_keys!(copy_song_url);
    to_keys!(copy_album_url);
    to_keys!(copy_error);
    to_keys!(music_view);
    to_keys!(add_item_to_queue);
    to_keys!(add_to_playlist);

    macro_rules! to_optional_keys {
      ($name: ident) => {
        if let Some(key_string) = keybindings.$name {
          let key = parse_key(key_string)?;
          check_reserved_keys(key)?;
          self.keys.$name = Some(key);
        }
      };
    }

    to_optional_keys!(refresh);
    to_optional_keys!(clear_cache);
    to_optional_keys!(search_in_playlist);
    to_optional_keys!(remove_from_playlist);
    to_optional_keys!(toggle_sidebar);
    to_optional_keys!(resume_last_track);

    Ok(())
  }

  pub fn load_theme(&mut self, theme: UserTheme) -> Result<()> {
    macro_rules! to_theme_item {
      ($name: ident) => {
        if let Some(theme_item) = theme.$name {
          self.theme.$name = parse_theme_item(&theme_item)?;
        }
      };
    }

    to_theme_item!(active);
    to_theme_item!(banner);
    to_theme_item!(error_border);
    to_theme_item!(error_text);
    to_theme_item!(hint);
    to_theme_item!(hovered);
    to_theme_item!(inactive);
    to_theme_item!(load_more);
    to_theme_item!(playbar_background);
    to_theme_item!(playbar_progress);
    to_theme_item!(playbar_progress_text);
    to_theme_item!(playbar_text);
    to_theme_item!(selected);
    to_theme_item!(text);
    to_theme_item!(header);
    to_theme_item!(background);
    Ok(())
  }

  pub fn load_behaviorconfig(&mut self, behavior_config: BehaviorConfigString) -> Result<()> {
    if let Some(behavior_string) = behavior_config.seek_milliseconds {
      self.behavior.seek_milliseconds = behavior_string;
    }

    if let Some(behavior_string) = behavior_config.volume_increment {
      if behavior_string > 100 {
        return Err(anyhow!(
          "Volume increment must be between 0 and 100, is {}",
          behavior_string,
        ));
      }
      self.behavior.volume_increment = behavior_string;
    }

    if let Some(tick_rate) = behavior_config.tick_rate_milliseconds {
      if tick_rate >= 1000 {
        return Err(anyhow!("Tick rate must be below 1000"));
      } else {
        self.behavior.tick_rate_milliseconds = tick_rate;
      }
    }

    if let Some(text_emphasis) = behavior_config.enable_text_emphasis {
      self.behavior.enable_text_emphasis = text_emphasis;
    }

    if let Some(seek_by_typing) = behavior_config.seek_by_typing {
      self.behavior.seek_by_typing = seek_by_typing;
    }

    if let Some(wide_search_bar) = behavior_config.enforce_wide_search_bar {
      self.behavior.enforce_wide_search_bar = wide_search_bar;
    }

    if let Some(liked_icon) = behavior_config.liked_icon {
      self.behavior.liked_icon = liked_icon;
    }

    if let Some(in_playlist_icon) = behavior_config.in_playlist_icon {
      self.behavior.in_playlist_icon = in_playlist_icon;
    }

    if let Some(enable_add_to_playlist) = behavior_config.enable_add_to_playlist {
      self.behavior.enable_add_to_playlist = enable_add_to_playlist;
    }

    if let Some(enable_remove_from_playlist) = behavior_config.enable_remove_from_playlist {
      self.behavior.enable_remove_from_playlist = enable_remove_from_playlist;
    }

    if let Some(max_display_length) = behavior_config.max_display_length {
      self.behavior.max_display_length = max_display_length;
    }

    if let Some(playback_poll_secs) = behavior_config.playback_poll_secs {
      self.behavior.playback_poll_secs = playback_poll_secs.clamp(1, 30);
    }

    if let Some(key) = behavior_config.lastfm_api_key {
      self.behavior.lastfm_api_key = Some(key);
    }
    if let Some(covers) = behavior_config.experimental_playlist_covers {
      self.behavior.experimental_playlist_covers = covers;
    }
    if let Some(hook) = behavior_config.player_event_hook {
      self.behavior.player_event_hook = Some(hook);
    }
    if let Some(hours) = behavior_config.cache_ttl_hours {
      self.behavior.cache_ttl_hours = hours.max(1);
    }

    if let Some(paused_icon) = behavior_config.paused_icon {
      self.behavior.paused_icon = paused_icon;
    }

    if let Some(playing_icon) = behavior_config.playing_icon {
      self.behavior.playing_icon = playing_icon;
    }

    if let Some(shuffle_icon) = behavior_config.shuffle_icon {
      self.behavior.shuffle_icon = shuffle_icon;
    }

    if let Some(repeat_track_icon) = behavior_config.repeat_track_icon {
      self.behavior.repeat_track_icon = repeat_track_icon;
    }

    if let Some(repeat_context_icon) = behavior_config.repeat_context_icon {
      self.behavior.repeat_context_icon = repeat_context_icon;
    }

    if let Some(set_window_title) = behavior_config.set_window_title {
      self.behavior.set_window_title = set_window_title;
    }

    if let Some(enable_mouse) = behavior_config.enable_mouse {
      self.behavior.enable_mouse = enable_mouse;
      self.terminal.enable_mouse = enable_mouse;
    }
    if let Some(show_album) = behavior_config.show_album_column {
      self.behavior.show_album_column = show_album;
    }
    if let Some(show_artist) = behavior_config.show_artist_column {
      self.behavior.show_artist_column = show_artist;
    }
    if let Some(show_length) = behavior_config.show_length_column {
      self.behavior.show_length_column = show_length;
    }
    if let Some(show_date) = behavior_config.show_date_added_column {
      self.behavior.show_date_added_column = show_date;
    }
    if let Some(enable_animations) = behavior_config.enable_animations {
      self.behavior.enable_animations = enable_animations;
    }
    if let Some(pause_on_unfocus) = behavior_config.pause_on_unfocus {
      self.behavior.pause_on_unfocus = pause_on_unfocus;
    }
    if let Some(enable_lyrics) = behavior_config.enable_lyrics {
      self.behavior.enable_lyrics = enable_lyrics;
    }
    if let Some(enable_external_metadata) = behavior_config.enable_external_metadata {
      self.behavior.enable_external_metadata = enable_external_metadata;
    }

    Ok(())
  }

  pub fn load_terminal_config(&mut self, t: TerminalConfigString) {
    if let Some(v) = t.enable_mouse {
      self.terminal.enable_mouse = v;
      self.behavior.enable_mouse = v;
    }
    if let Some(v) = t.progress_seek {
      self.terminal.progress_seek = v;
    }
    if let Some(v) = t.unicode_borders {
      self.terminal.unicode_borders = v;
    }
    if let Some(v) = t.truecolor {
      self.terminal.truecolor = v;
    }
    if let Some(v) = t.alt_screen {
      self.terminal.alt_screen = v;
    }
    if let Some(v) = t.mouse_y_offset {
      self.terminal.mouse_y_offset = v;
    }
  }

  fn apply_terminal_override(&mut self, t: &TerminalConfigString) {
    if let Some(v) = t.enable_mouse {
      self.terminal.enable_mouse = v;
      self.behavior.enable_mouse = v;
    }
    if let Some(v) = t.progress_seek {
      self.terminal.progress_seek = v;
    }
    if let Some(v) = t.unicode_borders {
      self.terminal.unicode_borders = v;
    }
    if let Some(v) = t.truecolor {
      self.terminal.truecolor = v;
    }
    if let Some(v) = t.alt_screen {
      self.terminal.alt_screen = v;
    }
    if let Some(v) = t.mouse_y_offset {
      self.terminal.mouse_y_offset = v;
    }
  }

  pub fn load_config(&mut self) -> Result<()> {
    let paths = match &self.path_to_config {
      Some(path) => path,
      None => {
        self.get_or_build_paths()?;
        self.path_to_config.as_ref().unwrap()
      }
    };
    if paths.config_file_path.exists() {
      let config_string = fs::read_to_string(&paths.config_file_path)?;
      // serde fails if file is empty
      if config_string.trim().is_empty() {
        return Ok(());
      }

      let config_yml: UserConfigString = serde_saphyr::from_str(&config_string)?;

      if let Some(keybindings) = config_yml.keybindings.clone() {
        self.load_keybindings(keybindings)?;
      }

      if let Some(behavior) = config_yml.behavior {
        self.load_behaviorconfig(behavior)?;
      }
      if let Some(theme) = config_yml.theme {
        self.load_theme(theme)?;
      }
      if let Some(spotify) = config_yml.spotify {
        self.load_spotify_config(spotify);
      }
      if let Some(soloist) = config_yml.soloist {
        self.load_soloist_config(soloist);
      }
      if let Some(terminal) = config_yml.terminal {
        self.load_terminal_config(terminal);
      }
      if let Some(platform) = config_yml.platform {
        let os = std::env::consts::OS;
        let override_cfg = match os {
          "windows" => platform.windows,
          "macos" => platform.macos,
          _ => platform.linux,
        };
        if let Some(o) = override_cfg {
          self.apply_terminal_override(&o);
        }
      }

      self.apply_truecolor_downgrade();

      Ok(())
    } else {
      // No config file – still downgrade defaults per platform (Windows)
      self.apply_truecolor_downgrade();
      Ok(())
    }
  }

  pub fn padded_liked_icon(&self) -> String {
    format!("{} ", self.behavior.liked_icon)
  }

  pub fn padded_in_playlist_icon(&self) -> String {
    format!(" {} ", self.behavior.in_playlist_icon)
  }

  pub fn load_spotify_config(&mut self, s: SpotifyConfigString) {
    if let Some(v) = s.binary_path {
      self.spotify.binary_path = v;
    }
    if let Some(v) = s.auto_launch {
      self.spotify.auto_launch = v;
    }
    if let Some(v) = s.use_chromium_flags {
      self.spotify.use_chromium_flags = v;
    }
    if let Some(v) = s.suspend_children {
      self.spotify.suspend_children = v;
    }
    if let Some(v) = s.trim_working_set {
      self.spotify.trim_working_set = v;
    }
    if let Some(v) = s.memory_limit_mb {
      self.spotify.memory_limit_mb = v;
    }
  }

  pub fn load_soloist_config(&mut self, s: SoloistConfigString) {
    if let Some(v) = s.enabled {
      self.soloist.enabled = v;
    }
    if let Some(v) = s.device_name {
      self.soloist.device_name = v;
    }
    if let Some(v) = s.binary_path {
      self.soloist.binary_path = v;
    }
    if let Some(v) = s.keep_running {
      self.soloist.keep_running = v;
    }
  }

  /// Patch only the `soloist` section of config.yml, preserving every other
  /// section's values (comments are not preserved by serde). Also updates self.
  pub fn save_soloist_config(
    &mut self,
    enabled: bool,
    device_name: &str,
    binary_path: &str,
  ) -> Result<()> {
    let paths = match &self.path_to_config {
      Some(p) => p.clone(),
      None => {
        self.get_or_build_paths()?;
        self.path_to_config.as_ref().unwrap().clone()
      }
    };
    let mut doc: UserConfigString = if paths.config_file_path.exists() {
      let s = fs::read_to_string(&paths.config_file_path)?;
      if s.trim().is_empty() {
        UserConfigString::default()
      } else {
        serde_saphyr::from_str(&s)?
      }
    } else {
      UserConfigString::default()
    };
    doc.soloist = Some(SoloistConfigString {
      enabled: Some(enabled),
      device_name: Some(device_name.to_string()),
      binary_path: Some(binary_path.to_string()),
      keep_running: Some(self.soloist.keep_running),
    });
    fs::write(&paths.config_file_path, serde_saphyr::to_string(&doc)?)?;
    self.soloist.enabled = enabled;
    self.soloist.device_name = device_name.to_string();
    self.soloist.binary_path = binary_path.to_string();
    Ok(())
  }

  pub fn apply_truecolor_downgrade(&mut self) {
    if !self.terminal.truecolor {
      self.theme = self.theme.downgraded();
    }
  }
}

fn parse_theme_item(theme_item: &str) -> Result<Color> {
  let color = match theme_item {
    "Reset" => Color::Reset,
    "Black" => Color::Black,
    "Red" => Color::Red,
    "Green" => Color::Green,
    "Yellow" => Color::Yellow,
    "Blue" => Color::Blue,
    "Magenta" => Color::Magenta,
    "Cyan" => Color::Cyan,
    "Gray" => Color::Gray,
    "DarkGray" => Color::DarkGray,
    "LightRed" => Color::LightRed,
    "LightGreen" => Color::LightGreen,
    "LightYellow" => Color::LightYellow,
    "LightBlue" => Color::LightBlue,
    "LightMagenta" => Color::LightMagenta,
    "LightCyan" => Color::LightCyan,
    "White" => Color::White,
    _ => {
      let colors = theme_item.split(',').collect::<Vec<&str>>();
      if let (Some(r), Some(g), Some(b)) = (colors.first(), colors.get(1), colors.get(2)) {
        Color::Rgb(
          r.trim().parse::<u8>()?,
          g.trim().parse::<u8>()?,
          b.trim().parse::<u8>()?,
        )
      } else {
        println!("Unexpected color {}", theme_item);
        Color::Black
      }
    }
  };

  Ok(color)
}

#[cfg(test)]
mod tests {
  use super::theme_presets;

  #[test]
  fn preset_selected_differs_from_active() {
    // The selected row is rendered with theme.selected + BOLD and the playing
    // row with theme.active + BOLD; equal colors would make row 0 look like it
    // is playing even when nothing is.
    for (_, theme) in theme_presets() {
      assert_ne!(theme.selected, theme.active);
    }
  }

  #[test]
  fn test_parse_key() {
    use super::parse_key;
    use crate::event::Key;
    assert_eq!(parse_key(String::from("j")).unwrap(), Key::Char('j'));
    assert_eq!(parse_key(String::from("J")).unwrap(), Key::Char('J'));
    assert_eq!(parse_key(String::from("ctrl-j")).unwrap(), Key::Ctrl('j'));
    assert_eq!(parse_key(String::from("ctrl-J")).unwrap(), Key::Ctrl('J'));
    assert_eq!(parse_key(String::from("-")).unwrap(), Key::Char('-'));
    assert_eq!(parse_key(String::from("esc")).unwrap(), Key::Esc);
    assert_eq!(parse_key(String::from("del")).unwrap(), Key::Delete);
  }

  #[test]
  fn parse_theme_item_test() {
    use super::parse_theme_item;
    use ratatui::style::Color;
    assert_eq!(parse_theme_item("Reset").unwrap(), Color::Reset);
    assert_eq!(parse_theme_item("Black").unwrap(), Color::Black);
    assert_eq!(parse_theme_item("Red").unwrap(), Color::Red);
    assert_eq!(parse_theme_item("Green").unwrap(), Color::Green);
    assert_eq!(parse_theme_item("Yellow").unwrap(), Color::Yellow);
    assert_eq!(parse_theme_item("Blue").unwrap(), Color::Blue);
    assert_eq!(parse_theme_item("Magenta").unwrap(), Color::Magenta);
    assert_eq!(parse_theme_item("Cyan").unwrap(), Color::Cyan);
    assert_eq!(parse_theme_item("Gray").unwrap(), Color::Gray);
    assert_eq!(parse_theme_item("DarkGray").unwrap(), Color::DarkGray);
    assert_eq!(parse_theme_item("LightRed").unwrap(), Color::LightRed);
    assert_eq!(parse_theme_item("LightGreen").unwrap(), Color::LightGreen);
    assert_eq!(parse_theme_item("LightYellow").unwrap(), Color::LightYellow);
    assert_eq!(parse_theme_item("LightBlue").unwrap(), Color::LightBlue);
    assert_eq!(
      parse_theme_item("LightMagenta").unwrap(),
      Color::LightMagenta
    );
    assert_eq!(parse_theme_item("LightCyan").unwrap(), Color::LightCyan);
    assert_eq!(parse_theme_item("White").unwrap(), Color::White);
    assert_eq!(
      parse_theme_item("23, 43, 45").unwrap(),
      Color::Rgb(23, 43, 45)
    );
  }

  #[test]
  fn test_reserved_key() {
    use super::check_reserved_keys;
    use crate::event::Key;

    assert!(
      check_reserved_keys(Key::Enter).is_err(),
      "Enter key should be reserved"
    );
  }
}
