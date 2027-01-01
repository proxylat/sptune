mod cli;
mod redirect_uri;
mod soloist_setup;

use sptune::{
  app, backend, client_creds, cover_art, event, handlers, lcg, library_cache, mock, platform,
  playlist_cache, tui, user_config, visualizer,
};

use crate::app::RouteId;
use crate::event::Key;
use anyhow::{anyhow, Result};
use app::{ActiveBlock, App};
use backend::{get_spotify, IoEvent, Network, SavedState};
use clap::{Arg, Command};
use clap_complete::{generate, Shell};
use client_creds::ClientConfig;
use crossterm::{
  cursor::MoveTo,
  event::{DisableFocusChange, DisableMouseCapture, EnableFocusChange, EnableMouseCapture},
  execute,
  terminal::{
    disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen, SetTitle,
  },
};
use ratatui::{
  backend::{Backend, CrosstermBackend},
  layout::Rect,
  style::{Color, Style},
  widgets::Block,
  Terminal,
};
use redirect_uri::redirect_uri_web_server;
use rspotify::{
  clients::{BaseClient, OAuthClient},
  model::Token,
  AuthCodePkceSpotify, Credentials, OAuth,
};
use std::backtrace::Backtrace;
use std::{
  io::{self, stdout},
  panic::{self, PanicHookInfo},
  path::PathBuf,
  sync::Arc,
  time::{Duration, SystemTime},
};
use tokio::sync::Mutex;
use user_config::{theme_presets, UserConfig, UserConfigPaths};

const SCOPES: [&str; 13] = [
  "playlist-read-collaborative",
  "playlist-read-private",
  "playlist-modify-private",
  "playlist-modify-public",
  "user-follow-read",
  "user-follow-modify",
  "user-library-modify",
  "user-library-read",
  "user-modify-playback-state",
  "user-read-playback-state",
  "user-read-playback-position",
  "user-read-private",
  "user-read-recently-played",
];

/// get token automatically with local webserver (PKCE, no client secret)
pub async fn get_token_auto(
  spotify: &mut AuthCodePkceSpotify,
  port: u16,
  encrypt_secrets: bool,
) -> Option<Token> {
  // A cached token without a refresh token is a poisoned leftover (older builds saved refresh re...
  let usable = |token: Token| {
    token
      .refresh_token
      .as_deref()
      .is_some_and(|s| !s.is_empty())
      .then_some(token)
  };
  if let Ok(Some(token)) = sptune_core::vault::read_token_file(&spotify.get_config().cache_path) {
    if let Some(token) = usable(token) {
      return Some(token);
    }
  }

  let auth_url = spotify.get_authorize_url(None).ok()?;
  println!("\nOpening browser for Spotify authorization...");
  // On Windows cmd.exe splits '&' — tell user to paste into browser address bar, not terminal
  println!(
    "If it doesn't open, copy this URL into your browser:\n{}\n",
    auth_url
  );
  #[cfg(windows)]
  println!("(On Windows, paste into browser — don't run it in cmd)\n");
  println!(
    "Waiting for callback on http://127.0.0.1:{}/callback ...",
    port
  );
  open_url(&auth_url);

  match redirect_uri_web_server(port) {
    Ok(path) => {
      let full_url = format!("http://127.0.0.1:{}{}", port, path);
      get_code_from_url(spotify, full_url, encrypt_secrets).await
    }
    Err(()) => {
      println!("Starting webserver failed. Continuing with manual authentication");
      println!("Enter the URL you were redirected to: ");
      let mut input = String::new();
      match io::stdin().read_line(&mut input) {
        Ok(_) => get_code_from_url(spotify, input, encrypt_secrets).await,
        Err(_) => None,
      }
    }
  }
}

fn open_url(url: &str) {
  #[cfg(target_os = "linux")]
  let _ = std::process::Command::new("xdg-open").arg(url).spawn();
  #[cfg(target_os = "macos")]
  let _ = std::process::Command::new("open").arg(url).spawn();
  #[cfg(target_os = "windows")]
  {
    if std::process::Command::new("rundll32")
      .args(["url.dll,FileProtocolHandler", url])
      .spawn()
      .is_err()
    {
      let _ = std::process::Command::new("explorer").arg(url).spawn();
    }
  }
  #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
  let _ = url;
}

async fn get_code_from_url(
  spotify: &mut AuthCodePkceSpotify,
  url: String,
  encrypt_secrets: bool,
) -> Option<Token> {
  let code = spotify.parse_response_code(url.trim())?;
  if let Err(e) = spotify.request_token(code.as_str()).await {
    eprintln!("Failed to exchange code for token: {}", e);
    return None;
  }
  let token = spotify.get_token().lock().await.unwrap().clone()?;
  if let Err(e) =
    sptune_core::vault::write_token_file(&spotify.get_config().cache_path, &token, encrypt_secrets)
  {
    eprintln!("Failed to save token cache: {}", e);
  }
  Some(token)
}

fn close_application(alt_screen: bool, enable_mouse: bool) -> Result<()> {
  disable_raw_mode()?;
  let mut stdout = io::stdout();
  if alt_screen {
    execute!(stdout, LeaveAlternateScreen)?;
  }
  if enable_mouse {
    execute!(stdout, DisableMouseCapture)?;
  }
  execute!(stdout, DisableFocusChange)?;
  Ok(())
}

/// Shutdown question for the soloist child. True = keep it running as an
/// independent speaker; anything but y/yes (Enter, EOF, Ctrl-C) = kill.
fn panic_hook(info: &PanicHookInfo<'_>) {
  // Best-effort terminal restore so a panic never leaves raw mode or SGR mouse active.
  let _ = disable_raw_mode();
  let _ = execute!(
    stdout(),
    DisableFocusChange,
    DisableMouseCapture,
    LeaveAlternateScreen,
    crossterm::cursor::Show
  );
  let location = info.location().map(|l| l.to_string()).unwrap_or_default();

  let msg = match info.payload().downcast_ref::<&'static str>() {
    Some(s) => *s,
    None => match info.payload().downcast_ref::<String>() {
      Some(s) => &s[..],
      None => "Box<Any>",
    },
  };

  eprintln!("thread '<unnamed>' panicked at '{}' ({})", msg, location);
  eprintln!("{:?}", Backtrace::capture());
  sptune::log_file::error(&format!("panic at {location}: {msg}"));
  // Panic = sptune is going down: resume any suspended Spotify helpers and leave Spotify running.
  if let Some(root) = crate::platform::spotify::find_root_pid() {
    crate::platform::spotify::resume_processes(root);
  }
  crate::platform::soloist::kill_spawned();
}

fn main() -> Result<()> {
  sptune_core::vault::init_tls_provider();
  let rt = tokio::runtime::Builder::new_current_thread()
    .enable_all()
    .build()?;
  rt.block_on(async_main())
}

async fn async_main() -> Result<()> {
  let startup_at = std::time::Instant::now();
  panic::set_hook(Box::new(|info| {
    panic_hook(info);
  }));

  let mut clap_app = Command::new(env!("CARGO_PKG_NAME"))
    .version(env!("CARGO_PKG_VERSION"))
    .author(env!("CARGO_PKG_AUTHORS"))
    .about(env!("CARGO_PKG_DESCRIPTION"))
    .after_help(
      "Your Spotify Client ID is stored in $HOME/.config/sptune/client.yml\nPowered by Spotify — music data from the Spotify Web API. Spotify is a trademark of Spotify AB.\nHeadless playback (Linux): enable [soloist] in your config and set SOLOIST_API_KEY — get your own key at https://developer.spotify.com/dashboard/soloist (Premium required). First run needs a one-time pair: select the sptune device in the official Spotify desktop or mobile app (web player can't).",
    )
    .arg(
      Arg::new("tick-rate")
        .short('t')
        .long("tick-rate")
        .help("Set the tick rate (milliseconds): the lower the number the higher the FPS.")
        .long_help(
          "Specify the tick rate in milliseconds: the lower the number the \
higher the FPS. It can be nicer to have a lower value when you want to use the audio analysis view \
of the app. Beware that this comes at a CPU cost!",
        )
        .value_parser(clap::value_parser!(u64)),
    )
    .arg(
      Arg::new("config")
        .short('c')
        .long("config")
        .help("Specify configuration file path.")
        .value_parser(clap::value_parser!(PathBuf)),
    )
    .arg(
      Arg::new("completions")
        .long("completions")
        .help("Generates completions for your preferred shell")
        .value_parser(["bash", "zsh", "fish", "power-shell", "elvish"])
        .value_name("SHELL"),
    )
    .arg(
      Arg::new("setup-soloist")
        .long("setup-soloist")
        .help("Run the interactive Soloist headless-playback setup, then continue startup.")
        .action(clap::ArgAction::SetTrue),
    )
    .arg(
      Arg::new("encrypt-secrets")
        .long("encrypt-secrets")
        .conflicts_with("decrypt-secrets")
        .help("Encrypt client.yml and token cache with OS keyring + XChaCha20-Poly1305, then exit.")
        .action(clap::ArgAction::SetTrue),
    )
    .arg(
      Arg::new("decrypt-secrets")
        .long("decrypt-secrets")
        .conflicts_with("encrypt-secrets")
        .help("Decrypt client.yml and token cache back to 0600 plaintext storage, then exit.")
        .action(clap::ArgAction::SetTrue),
    )
    .arg(
      Arg::new("no-cache")
        .long("no-cache")
        .help("Run without reading or writing the on-disk caches")
        .action(clap::ArgAction::SetTrue),
    )
    .arg(
      Arg::new("mock")
        .long("mock")
        .help("Launch offline showcase mode with fake playlists and tracks (for screenshots)")
        .action(clap::ArgAction::SetTrue),
    )
    // Control spotify from the command line
    .subcommand(cli::playback_subcommand())
    .subcommand(cli::play_subcommand())
    .subcommand(cli::list_subcommand())
    .subcommand(cli::search_subcommand())
    .subcommand(cli::clean_cache_subcommand())
    .subcommand(cli::backup_subcommand())
    .arg(
      Arg::new("window")
        .long("window")
        .action(clap::ArgAction::SetTrue)
        .help("Launch sptune in its own dedicated terminal window (enables independent minimize-to-tray)"),
    )
    .arg(
      Arg::new("mini-popup")
        .long("mini-popup")
        .action(clap::ArgAction::SetTrue)
        .help("Open or toggle the floating mini-player popup window"),
    );

  let matches = clap_app.clone().get_matches();

  if matches.get_flag("window") && std::env::var_os("SPTUNE_OWN_WINDOW").is_none_or(|v| v != "1") {
    let exe = std::env::current_exe()?;
    let args: Vec<String> = std::env::args()
      .skip(1)
      .filter(|a| a != "--window")
      .collect();
    for term in [
      "ghostty",
      "kitty",
      "alacritty",
      "xfce4-terminal",
      "x-terminal-emulator",
    ] {
      let mut cmd = std::process::Command::new(term);
      cmd.env("SPTUNE_OWN_WINDOW", "1");
      match term {
        "ghostty" => {
          cmd.args(["--title=sptune", "-e"]);
          cmd.arg(&exe).args(&args);
        }
        "kitty" | "alacritty" => {
          cmd.args(["--title", "sptune", "-e"]);
          cmd.arg(&exe).args(&args);
        }
        _ => {
          cmd.arg("-e");
          cmd.arg(&exe).args(&args);
        }
      }
      if cmd
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .is_ok()
      {
        return Ok(());
      }
    }
    return Err(anyhow!("no supported terminal emulator found for --window"));
  }

  if matches.get_flag("mini-popup") {
    crate::platform::tray::toggle_integrated_popover(None);
    return Ok(());
  }

  if matches.get_flag("no-cache") {
    crate::library_cache::CACHE_ENABLED.store(false, std::sync::atomic::Ordering::Relaxed);
  }

  let is_mock = matches.get_flag("mock");

  // Shell completions don't need any spotify work
  if let Some(s) = matches.get_one::<String>("completions") {
    let shell = match s.as_str() {
      "fish" => Shell::Fish,
      "bash" => Shell::Bash,
      "zsh" => Shell::Zsh,
      "power-shell" => Shell::PowerShell,
      "elvish" => Shell::Elvish,
      _ => return Err(anyhow!("no completions avaible for '{}'", s)),
    };
    generate(shell, &mut clap_app, "sptune", &mut io::stdout());
    return Ok(());
  }

  // Cache cleaning needs no spotify work either
  if matches.subcommand_name() == Some("clean-cache") {
    crate::library_cache::LibraryCache::new().clear();
    crate::playlist_cache::PlaylistCache::new().clear();
    crate::cover_art::clear_cache();
    println!("Cache cleared.");
    return Ok(());
  }

  if matches.get_flag("encrypt-secrets") || matches.get_flag("decrypt-secrets") {
    let enable_vault = matches.get_flag("encrypt-secrets");
    let count = ClientConfig::new().set_vault_mode(enable_vault)?;
    let msg = match (enable_vault, count) {
      (true, 0) => "Vault already enabled for local credential files.",
      (true, 1) => "Encrypted 1 credential file with OS keyring + XChaCha20-Poly1305.",
      (true, _) => "Encrypted 2 credential files with OS keyring + XChaCha20-Poly1305.",
      (false, 0) => "Local credential files are already plaintext.",
      (false, 1) => {
        "Decrypted 1 credential file to plaintext (0600 on Unix). Keyring entry kept for backups."
      }
      (false, _) => {
        "Decrypted 2 credential files to plaintext (0600 on Unix). Keyring entry kept for backups."
      }
    };
    println!("{msg}");
    return Ok(());
  }

  let mut user_config = UserConfig::new();
  if let Some(config_file_path) = matches.get_one::<PathBuf>("config") {
    let path = UserConfigPaths {
      config_file_path: config_file_path.clone(),
    };
    user_config.path_to_config.replace(path);
  }
  user_config.load_config()?;
  let had_config_file = user_config
    .path_to_config
    .as_ref()
    .is_some_and(|p| p.config_file_path.exists());

  if let Some(tick_rate) = matches.get_one::<u64>("tick-rate") {
    if *tick_rate >= 1000 {
      panic!("Tick rate must be below 1000");
    } else {
      user_config.behavior.tick_rate_milliseconds = *tick_rate;
    }
  }

  let mut client_config = ClientConfig::new();
  let (config_paths, spotify, token_expiry) = if is_mock {
    let spotify = AuthCodePkceSpotify::with_config(
      Credentials::new_pkce("mock"),
      OAuth::default(),
      rspotify::Config {
        token_cached: false,
        token_refreshing: false,
        ..Default::default()
      },
    );
    (None, spotify, SystemTime::now() + Duration::from_secs(3600))
  } else {
    client_config.load_config()?;
    let config_paths = client_config.get_or_build_paths()?;

    // Soloist setup: explicit flag on any OS, or first run on Linux (fresh config.yml).
    if matches.get_flag("setup-soloist") || (!had_config_file && cfg!(target_os = "linux")) {
      crate::soloist_setup::run_setup(&mut client_config, &mut user_config).await?;
    }

    // Start authorization with spotify
    let oauth = OAuth {
      redirect_uri: client_config.get_redirect_uri(),
      scopes: SCOPES.iter().map(|s| s.to_string()).collect(),
      ..Default::default()
    };
    // PKCE-only: no client secret (Spotify TOS forbids secrets in native apps).
    let creds = Credentials::new_pkce(&client_config.client_id);
    let config = rspotify::Config {
      cache_path: config_paths.token_cache_path.clone(),
      // Managed by `vault::write_token_file` so encrypted vaults never leak plaintext JSON.
      token_cached: false,
      // rspotify's auto_reauth calls PKCE refetch_token, which drops refresh_token (0.16.1) and poisons the cache.
      token_refreshing: false,
      ..Default::default()
    };
    let mut spotify = AuthCodePkceSpotify::with_config(creds, oauth, config);

    let config_port = client_config.get_port();
    let (spotify, token_expiry) =
      match get_token_auto(&mut spotify, config_port, client_config.encrypt_secrets).await {
        Some(token) => get_spotify(token, &client_config),
        None => {
          println!("\nSpotify auth failed");
          return Ok(());
        }
      };
    (Some(config_paths), spotify, token_expiry)
  };

  let (sync_io_tx, sync_io_rx) = std::sync::mpsc::channel::<IoEvent>();

  let mut restored_theme_index = None;
  let config_cache_ttl_hours = user_config.behavior.cache_ttl_hours.max(1);
  let mut saved_state = if is_mock { None } else { SavedState::load() };
  if let Some(saved) = saved_state.as_ref() {
    if let Some(b) = saved.behavior.clone() {
      user_config.behavior = b;
      user_config.behavior.cache_ttl_hours = config_cache_ttl_hours;
      user_config.behavior.playback_poll_secs =
        user_config.behavior.playback_poll_secs.clamp(1, 30);
      user_config.behavior.volume_increment = user_config.behavior.volume_increment.clamp(1, 25);
    }
    if let Some(s) = saved.spotify.clone() {
      user_config.spotify = s;
    }
    if let Some(s) = saved.soloist.clone() {
      user_config.soloist = s;
    }
    if let Some(ui) = saved.ui.as_ref() {
      if let Some(name) = ui.theme_preset.as_deref() {
        if let Some(index) = theme_presets().iter().position(|(n, _)| *n == name) {
          user_config.theme = theme_presets()[index].1;
          restored_theme_index = Some(index);
        }
      }
      if ui.black_background {
        user_config.theme.background = Color::Rgb(0, 0, 0);
      }
      user_config.apply_truecolor_downgrade();
    }
  }

  sptune_core::library_cache::set_cache_ttl_hours(user_config.behavior.cache_ttl_hours);

  let app = Arc::new(Mutex::new(App::new(
    sync_io_tx.clone(),
    user_config.clone(),
    token_expiry,
  )));
  let mut app_guard = app.lock().await;
  app_guard.startup_at = startup_at;
  app_guard.theme_preset_index = restored_theme_index;
  if let Some(saved) = saved_state.as_mut() {
    if let Some(ui) = saved.ui.as_ref() {
      ui.apply_to_app(&mut app_guard);
    }
    if let Some(sorts) = saved.playlist_sorts.take() {
      for (key, (name, desc)) in sorts {
        if let Some(col) = backend::sort_column_from_name(&name) {
          app_guard.playlist_sorts.insert(key, (col, desc));
        }
      }
    }
    if let Some(custom) = saved.made_for_you_custom.take() {
      app_guard.made_for_you_custom = custom;
    }
    if let Some(uri) = saved.last_played_track.take() {
      app_guard.saved_last_track = Some(uri);
    }
  }
  if !is_mock {
    let mut lib_cache = sptune_core::library_cache::LibraryCache::new();
    lib_cache.ensure_loaded();
    if let Some((items, total)) =
      lib_cache.get_typed::<rspotify::model::SimplifiedPlaylist>("playlists")
    {
      if !items.is_empty() {
        app_guard.playlists = Some(rspotify::model::Page {
          href: String::new(),
          limit: 0,
          next: None,
          offset: 0,
          previous: None,
          total,
          items,
        });
        app_guard.apply_pinned_playlist_order();
      }
    }
    if let Some((users, _)) = lib_cache.get_typed::<rspotify::model::PrivateUser>("profile") {
      if let Some(user) = users.into_iter().next() {
        app_guard.user = Some(user);
      }
    }
    if let Some((maps, _)) =
      lib_cache.get_typed::<std::collections::HashMap<String, String>>("for_you_covers")
    {
      if let Some(cached) = maps.into_iter().next() {
        for (k, v) in cached {
          app_guard.for_you_playlist_covers.entry(k).or_insert(v);
        }
      }
    }
    if let Some((saved_tracks, _)) =
      lib_cache.get_typed::<rspotify::model::SavedTrack>("saved_tracks")
    {
      for st in saved_tracks {
        if let Some(id) = st.track.id {
          app_guard.liked_song_ids_set.insert(id.to_string());
        }
      }
    }
    let uri_map = app_guard.playlist_cache.write().ok().map(|mut pcache| {
      pcache.ensure_loaded();
      pcache.all_track_uris()
    });
    if let Some(uri_map) = uri_map {
      app_guard.playlist_uri_map = uri_map;
    }
    let missing_any = app_guard
      .made_for_you_custom
      .iter()
      .any(|(_, pid)| !app_guard.for_you_playlist_covers.contains_key(pid));
    if missing_any {
      app_guard.dispatch(IoEvent::FetchForYouCovers);
    }
  }
  if is_mock {
    mock::populate_mock_app(&mut app_guard);
  }
  app_guard.clamp_library_selection();
  app_guard.processes_suspended = app_guard.user_config.spotify.suspend_children;
  let should_auto_launch = app_guard.user_config.spotify.auto_launch;
  let spotify_cfg = app_guard.user_config.spotify.clone();
  let soloist_cfg = app_guard.user_config.soloist.clone();
  drop(app_guard);
  if !is_mock {
    std::thread::spawn(crate::cover_art::prune_disk_cache);
  }
  if !is_mock && should_auto_launch {
    let _ = crate::platform::spotify::launch_if_not_running(&spotify_cfg);
  }
  if !is_mock && soloist_cfg.enabled {
    let api_key = std::env::var("SOLOIST_API_KEY")
      .ok()
      .filter(|k| !k.trim().is_empty())
      .or_else(|| client_config.soloist_api_key.clone());
    match api_key {
      Some(key) => {
        let app_dir: PathBuf = config_paths
          .as_ref()
          .and_then(|p| p.config_file_path.parent())
          .map(|p| p.to_path_buf())
          .or_else(|| dirs::config_dir().map(|d| d.join("sptune")))
          .unwrap_or_else(|| PathBuf::from(".").join("sptune"));
        let soloist_data_dir = crate::platform::soloist::data_dir_under(&app_dir);
        match crate::platform::soloist::launch(&soloist_cfg, &key, &soloist_data_dir) {
          Ok(()) => crate::platform::soloist::mark_started(
            soloist_data_dir,
            soloist_cfg.device_name.clone(),
          ),
          Err(e) => {
            let mut msg = format!("soloist: {e}");
            if let Some(tail) = crate::platform::soloist::read_log_tail(&soloist_data_dir, 40) {
              msg.push_str(&format!("\n\nsoloist.log:\n{tail}"));
            }
            eprintln!("{msg}");
            crate::platform::soloist::record_error(msg);
          }
        }
      }
      None => eprintln!(
        "soloist: enabled but no API key — generate your own (Premium required) at https://developer.spotify.com/dashboard/soloist and set SOLOIST_API_KEY or soloist_api_key in client.yml"
      ),
    }
  }

  if let Some(cmd) = matches.subcommand_name() {
    let m = matches.subcommand_matches(cmd).unwrap();
    let network = Network::new(spotify, client_config, &app);
    println!(
      "{}",
      cli::handle_matches(m, cmd.to_string(), network, user_config).await?
    );
  } else {
    let cloned_app = Arc::clone(&app);
    // Periodic sweeper: keeps the suspend/trim/mem-limit policy applied while the UI runs.
    {
      let sweeper_app = Arc::clone(&app);
      std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_secs(4));
        let (auto_suspend, suspend_paused, trim, mem_limit, manual_suspended) = {
          let guard = sweeper_app.blocking_lock();
          (
            guard.user_config.spotify.suspend_children,
            guard.suspend_paused,
            guard.user_config.spotify.trim_working_set,
            guard.user_config.spotify.memory_limit_mb,
            guard.processes_suspended,
          )
        };
        let suspend = (auto_suspend && !suspend_paused) || manual_suspended;
        if !(suspend || trim || mem_limit != 0) {
          continue;
        }
        let Some(root) = crate::platform::spotify::find_root_pid() else {
          continue;
        };
        if mem_limit != 0 {
          #[cfg(target_os = "linux")]
          {
            let kids = crate::platform::linux::descendants_of(root);
            if kids.is_empty() {
              crate::platform::linux::apply_memory_limits_pids(&[root], mem_limit);
            } else {
              crate::platform::linux::apply_memory_limits(&kids, mem_limit);
            }
          }
        }
        crate::platform::spotify::sweep_processes(root, suspend, trim);
      });
    }
    std::thread::spawn(move || {
      let mut network = Network::new(spotify, client_config, &app);
      start_tokio(sync_io_rx, &mut network);
    });
    if !is_mock {
      crate::platform::media_watch::spawn_media_watcher(sync_io_tx.clone());
    }
    crate::platform::tray_ipc::spawn(Arc::clone(&cloned_app));
    crate::platform::tray::spawn_tray(sync_io_tx.clone(), Arc::clone(&cloned_app));
    if !is_mock {
      if SystemTime::now() >= token_expiry {
        let _ = sync_io_tx.send(IoEvent::RefreshAuthentication);
      }
      let _ = sync_io_tx.send(IoEvent::GetCurrentPlayback);
    }
    if let Some(saved) = saved_state {
      if saved.volume.is_some()
        || saved.shuffle.is_some()
        || saved.repeat.is_some()
        || saved.track_sort.is_some()
      {
        let _ = sync_io_tx.send(IoEvent::AutoRestore(Box::new(saved)));
      }
    }
    // The UI must run in the "main" thread
    start_ui(user_config, &cloned_app).await?;
  }

  Ok(())
}

fn start_tokio(io_rx: std::sync::mpsc::Receiver<IoEvent>, network: &mut Network) {
  let rt = tokio::runtime::Builder::new_current_thread()
    .enable_all()
    .build()
    .expect("failed to build network runtime");
  rt.block_on(async {
    network
      .app
      .lock()
      .await
      .thumb_loader
      .set_runtime(rt.handle().clone());
    sptune::ipc::spawn_server(network.app.clone());
  });
  let (ctrl_tx, mut ctrl_rx) = tokio::sync::mpsc::unbounded_channel::<IoEvent>();
  let (bg_tx, mut bg_rx) = tokio::sync::mpsc::unbounded_channel::<IoEvent>();
  // Pump std::sync::mpsc into two Tokio priority channels so the Tokio current_thread runtime NE...
  std::thread::Builder::new()
    .name("sptune-io-pump".into())
    .spawn(move || {
      while let Ok(ev) = io_rx.recv() {
        let tx = if ev.is_priority_control() {
          &ctrl_tx
        } else {
          &bg_tx
        };
        if tx.send(ev).is_err() {
          break;
        }
      }
    })
    .expect("failed to spawn io pump");

  rt.block_on(async move {
    loop {
      let ev = std::future::poll_fn(|cx| {
        if let std::task::Poll::Ready(Some(ev)) = ctrl_rx.poll_recv(cx) {
          return std::task::Poll::Ready(Some(ev));
        }
        match bg_rx.poll_recv(cx) {
          std::task::Poll::Ready(Some(ev)) => std::task::Poll::Ready(Some(ev)),
          std::task::Poll::Ready(None) => match ctrl_rx.poll_recv(cx) {
            std::task::Poll::Ready(ev) => std::task::Poll::Ready(ev),
            std::task::Poll::Pending => std::task::Poll::Pending,
          },
          std::task::Poll::Pending => std::task::Poll::Pending,
        }
      })
      .await;
      let Some(io_event) = ev else { break };
      use futures::FutureExt as _;
      let _ = std::panic::AssertUnwindSafe(network.handle_network_event(io_event))
        .catch_unwind()
        .await;
    }
  });
}

async fn start_ui(user_config: UserConfig, app: &Arc<Mutex<App>>) -> Result<()> {
  let mut stdout = stdout();
  crate::platform::window::init();
  if user_config.terminal.alt_screen {
    execute!(stdout, EnterAlternateScreen)?;
  }
  if user_config.behavior.enable_mouse {
    execute!(stdout, EnableMouseCapture)?;
  }
  execute!(stdout, EnableFocusChange)?;
  enable_raw_mode()?;
  {
    app.lock().await.cover_caps = cover_art::CoverCaps::detect();
  }

  let mut backend = CrosstermBackend::new(stdout);

  if user_config.behavior.set_window_title {
    execute!(&mut backend, SetTitle("sptune"))?;
  }

  let mut terminal = Terminal::new(backend)?;
  terminal.clear()?;
  terminal.hide_cursor()?;

  #[cfg(windows)]
  crate::platform::windows::disable_quick_edit();

  let events = event::Events::new(
    user_config.behavior.tick_rate_milliseconds,
    user_config.terminal.mouse_y_offset,
  );
  app.lock().await.ui_wake = Some(events.wake_handle());

  let mut is_first_render = true;
  let mut last_refresh_attempt = SystemTime::UNIX_EPOCH;
  let mut last_active_block: Option<ActiveBlock> = None;
  let mut terminal_focused = true;
  let mut kitty_placed: Option<(String, Rect)> = None;
  let mut kitty_thumbs = cover_art::KittyThumbCache::new();
  let mut last_window_title = if user_config.behavior.set_window_title {
    "sptune".to_string()
  } else {
    String::new()
  };
  let is_tmux = std::env::var_os("TMUX").is_some_and(|v| !v.is_empty());

  loop {
    let event = events.next()?;

    let mut batch = vec![event];
    while let Ok(tail) = events.try_next() {
      batch.push(tail);
    }
    events.clear_wake();

    let mut app = app.lock().await;
    let mut needs_redraw = is_first_render;
    if app.ui_dirty {
      app.ui_dirty = false;
      needs_redraw = true;
    }
    if let Ok(size) = terminal.backend().size() {
      let size = Rect::from(size);
      if is_first_render || app.size != size {
        app.help_menu_max_lines = 0;
        app.help_scroll_offset = 0;
        app.help_menu_page = 0;

        app.size = size;
        let thumb_clear = kitty_thumbs.invalidate(is_tmux);
        if !thumb_clear.is_empty() {
          use std::io::Write as _;
          let _ = write!(terminal.backend_mut(), "{thumb_clear}");
        }
        needs_redraw = true;

        if app.large_search_limit != backend::API_MAX_LIMIT {
          app.dispatch(IoEvent::UpdateSearchLimits(
            backend::API_MAX_LIMIT,
            backend::API_MAX_LIMIT,
          ));
        }

        if app.size.height > 7 {
          app.help_menu_max_lines = (app.size.height as u32).saturating_sub(7);
        } else {
          app.help_menu_max_lines = 0;
        }
      }
    };

    let mut quit = false;
    for event in batch {
      let now = SystemTime::now();
      if !app.auth_reauth_required
        && now > app.spotify_token_expiry
        && now
          .duration_since(last_refresh_attempt)
          .unwrap_or(Duration::ZERO)
          > Duration::from_secs(60)
      {
        last_refresh_attempt = now;
        app.dispatch(IoEvent::RefreshAuthentication);
      }

      match event {
        event::Event::Input(input) => {
          needs_redraw = true;
          match input {
            event::InputEvent::Key(key) => {
              if key == Key::Ctrl('c') {
                quit = true;
                break;
              }

              let current_active_block = app.get_current_route().active_block;

              if current_active_block == ActiveBlock::Input {
                handlers::input_handler(key, &mut app);
              } else if key == app.user_config.keys.back {
                if app.get_current_route().active_block != ActiveBlock::Input {
                  let pop_result = match app.pop_navigation_stack() {
                    Some(ref x) if x.id == RouteId::Search => app.pop_navigation_stack(),
                    Some(x) => Some(x),
                    None => None,
                  };
                  if pop_result.is_none() {
                    quit = true;
                    break;
                  }
                }
              } else {
                handlers::handle_app(key, &mut app);
              }
            }
            event::InputEvent::Mouse(mouse) => {
              handlers::handle_mouse(mouse, &mut app);
            }
          }
        }
        event::Event::Redraw => {
          needs_redraw = true;
        }
        event::Event::Focus(focused) => {
          let pause = app.user_config.behavior.pause_on_unfocus;
          terminal_focused = focused || !pause;
          events.set_unfocused(!terminal_focused);
          if focused {
            app.on_focus_gained();
            needs_redraw = true;
          } else if pause {
            app.terminal_focused = false;
            events.set_fast_tick(false);
            app.visualizer.stop();
          } else {
            app.terminal_focused = true;
          }
        }
        event::Event::Tick => {
          if app.update_on_tick() {
            needs_redraw = true;
          }
          if terminal_focused
            && app.get_current_route().active_block == ActiveBlock::MusicView
            && app.visualizer.mode != visualizer::VizMode::Off
          {
            app.visualizer.poll();
            app.visualizer.tick();
            needs_redraw = true;
          }
        }
      }
    }
    if quit {
      break;
    }
    if let Some(err) = crate::platform::soloist::take_last_error() {
      app.handle_error(anyhow!("{}", err));
      needs_redraw = true;
    }
    if !needs_redraw || !terminal_focused {
      drop(app);
      continue;
    }

    let active_block = app.get_current_route().active_block;
    events.set_fast_tick(
      active_block == ActiveBlock::MusicView && app.visualizer.mode != visualizer::VizMode::Off,
    );
    if active_block == ActiveBlock::MusicView && last_active_block != Some(ActiveBlock::MusicView) {
      app.visualizer.poll();
    }
    let is_fullscreen = |b: ActiveBlock| {
      matches!(
        b,
        ActiveBlock::HelpMenu
          | ActiveBlock::Error
          | ActiveBlock::SelectDevice
          | ActiveBlock::MusicView
      )
    };
    if last_active_block.is_some_and(|prev| {
      prev != active_block && (is_fullscreen(prev) || is_fullscreen(active_block))
    }) {
      if last_active_block == Some(ActiveBlock::MusicView) {
        app.visualizer.stop();
      }
      let pb_was_placed = PLAYBAR_KITTY
        .lock()
        .ok()
        .and_then(|mut g| g.take())
        .is_some();
      let thumb_clear = kitty_thumbs.invalidate(is_tmux);
      if kitty_placed.take().is_some() || pb_was_placed || !thumb_clear.is_empty() {
        use std::io::Write as _;
        let _ = write!(
          terminal.backend_mut(),
          "{}{}{}",
          cover_art::kitty_delete_seq(is_tmux),
          cover_art::kitty_delete_id_seq(cover_art::KITTY_PLAYBAR_COVER_ID, is_tmux),
          thumb_clear,
        );
      }
      terminal.clear()?;
    }
    last_active_block = Some(active_block);

    if app.user_config.behavior.set_window_title {
      let title = desired_window_title(&app);
      if title != last_window_title {
        execute!(terminal.backend_mut(), SetTitle(&title))?;
        last_window_title = title;
      }
    } else if !last_window_title.is_empty() {
      execute!(terminal.backend_mut(), SetTitle("sptune"))?;
      last_window_title.clear();
    }

    let sync_out = app.user_config.terminal.truecolor;
    if sync_out {
      let _ = execute!(
        terminal.backend_mut(),
        crossterm::terminal::BeginSynchronizedUpdate
      );
    }
    app.thumb_loader.placements.borrow_mut().clear();
    terminal.draw(|f| {
      f.render_widget(
        Block::default().style(Style::default().bg(app.user_config.theme.background)),
        f.area(),
      );
      match active_block {
        ActiveBlock::HelpMenu => {
          tui::draw_help_menu(f, &app);
        }
        ActiveBlock::Error => {
          tui::draw_error_screen(f, &app);
        }
        ActiveBlock::SelectDevice => {
          tui::draw_device_list(f, &app);
        }
        ActiveBlock::MusicView => {
          tui::draw_music_view(f, &app);
        }
        _ => {
          tui::draw_main_layout(f, &app);
        }
      }
    })?;

    sync_kitty_cover(
      terminal.backend_mut(),
      &app,
      active_block,
      is_tmux,
      &mut kitty_placed,
    )?;

    if app.cover_caps.kitty {
      let placements = app.thumb_loader.placements.borrow();
      if let Some(seq) =
        kitty_thumbs.diff_sequence(&placements, app.cover_caps, &app.thumb_loader, is_tmux)
      {
        use std::io::Write as _;
        let _ = write!(terminal.backend_mut(), "{seq}");
        let _ = std::io::Write::flush(terminal.backend_mut());
      }
    }
    if sync_out {
      let _ = execute!(
        terminal.backend_mut(),
        crossterm::terminal::EndSynchronizedUpdate
      );
    }

    if active_block == ActiveBlock::Input {
      terminal.show_cursor()?;
      let margin = tui::layout::get_main_layout_margin(&app);
      let input_box = ratatui::layout::Rect::new(
        margin,
        margin,
        app.size.width.saturating_sub(margin * 2),
        tui::layout::HEADER_HEIGHT,
      );
      let search_box = tui::layout::search_box_rect(&app, input_box);
      let w = terminal.backend_mut();
      let input_string: String = app.input.iter().collect();
      let inner_w = search_box.width.saturating_sub(2) as usize;
      let reserve = if app.input.is_empty() { 0 } else { 3 };
      let viewport_w = inner_w.saturating_sub(reserve);
      let (_, vis_cursor) = tui::layout::search_input_visible(
        &input_string,
        app.input_cursor_position as usize,
        viewport_w,
      );
      let cursor_col = search_box.x + 1 + vis_cursor as u16;
      execute!(w, MoveTo(cursor_col, search_box.y + 1))?;
    } else {
      terminal.hide_cursor()?;
    }

    // Delay spotify request until first render, will have the effect of improving startup speed
    if is_first_render {
      app.first_draw_ms = Some(app.startup_at.elapsed().as_millis() as u64);
      app.dispatch(IoEvent::GetPlaylists);
      if app.user.is_none() {
        app.dispatch(IoEvent::GetUser);
      }
      let soloist_transfer = app
        .user_config
        .soloist
        .enabled
        .then(|| app.user_config.soloist.device_name.clone());
      if let Some(name) = soloist_transfer {
        app.dispatch(IoEvent::TransferPlaybackToDeviceName(name));
      }
      if let Some((data_dir, device_name)) = crate::platform::soloist::take_runtime() {
        app.dispatch(IoEvent::SoloistWsWatch {
          data_dir,
          device_name,
        });
      }
      app.help_docs_size = tui::help::get_help_docs(&app.user_config.keys).len() as u32;

      is_first_render = false;
    }
  }

  crate::platform::tray::shutdown_popover();
  crate::platform::tray_ipc::cleanup();
  if crate::platform::window::was_hidden() {
    crate::platform::window::restore_from_tray();
  }
  let (auto_launch, keep_soloist, mock_mode) = {
    let guard = app.lock().await;
    (
      guard.user_config.spotify.auto_launch,
      guard.user_config.soloist.keep_running,
      guard.mock_mode,
    )
  };
  if !mock_mode {
    if auto_launch {
      crate::platform::spotify::kill_all();
    } else if let Some(root) = crate::platform::spotify::find_root_pid() {
      crate::platform::spotify::resume_processes(root);
    }
    if !keep_soloist {
      crate::platform::soloist::kill_spawned();
    }
  }

  {
    use std::io::Write as _;
    let _ = write!(
      terminal.backend_mut(),
      "{}{}",
      cover_art::kitty_delete_seq(is_tmux),
      cover_art::kitty_delete_id_seq(cover_art::KITTY_PLAYBAR_COVER_ID, is_tmux),
    );
    let _ = Backend::flush(terminal.backend_mut());
  }
  let _ = kitty_placed.take();
  terminal.show_cursor()?;

  {
    let guard = app.lock().await;
    if !guard.mock_mode {
      SavedState::snapshot_from_app(&guard).save();
    }
  }

  close_application(
    user_config.terminal.alt_screen,
    user_config.behavior.enable_mouse,
  )?;

  Ok(())
}

static PLAYBAR_KITTY: std::sync::Mutex<Option<(String, Rect)>> = std::sync::Mutex::new(None);

/// Emit direct Kitty graphics placement (`a=T,f=100,t=d,i=1,c=cols,r=rows,C=1`)
/// outside ratatui's cell buffer so Ghostty/Kitty render the cover cleanly on
/// the first frame without Unicode-placeholder alignment or cursor glitches.
fn sync_kitty_cover<W: io::Write>(
  w: &mut W,
  app: &App,
  active_block: ActiveBlock,
  is_tmux: bool,
  placed: &mut Option<(String, Rect)>,
) -> Result<()> {
  let caps = app.cover_caps;
  if !caps.kitty {
    return Ok(());
  }
  let route = app.get_current_route();
  let (want_id, target_inner, src_cover) = if active_block == ActiveBlock::MusicView {
    let id = cover_art::now_playing(
      app
        .current_playback_context
        .as_ref()
        .and_then(|c| c.item.as_ref()),
    )
    .map(|(id, _)| id);
    (
      id,
      Some(tui::music_view::cover_inner_rect_for(app, app.size)),
      app.cover_art.as_ref(),
    )
  } else if route.id == RouteId::Artist
    && !matches!(
      active_block,
      ActiveBlock::HelpMenu | ActiveBlock::Error | ActiveBlock::SelectDevice
    )
  {
    let id = app
      .artist
      .as_ref()
      .filter(|a| a.image_url.is_some())
      .map(|a| format!("artist:{}", a.artist_id));
    let inner = tui::layout::main_body_content_rect(app)
      .and_then(tui::layout::artist_header_rect)
      .map(tui::layout::artist_cover_rect);
    (id, inner, app.artist_cover.as_ref())
  } else {
    (None, None, None)
  };
  let next = match (want_id, target_inner, src_cover) {
    (Some(want), Some(inner), Some((have, img))) if &want == have => {
      let target =
        tui::music_view::fit_cover_rect(inner, (img.width(), img.height()), caps.font_size);
      (target.width > 0 && target.height > 0).then_some((want, img, target))
    }
    _ => None,
  };
  match next {
    Some((id, img, target)) => {
      if placed.as_ref() != Some(&(id.clone(), target)) {
        let seq =
          cover_art::kitty_place_seq(img, target.width, target.height, caps.font_size, is_tmux)?;
        write!(w, "{}", cover_art::kitty_delete_seq(is_tmux))?;
        execute!(w, MoveTo(target.x, target.y))?;
        w.write_all(seq.as_bytes())?;
        w.flush()?;
        *placed = Some((id, target));
      }
    }
    None if placed.is_some() => {
      write!(w, "{}", cover_art::kitty_delete_seq(is_tmux))?;
      w.flush()?;
      *placed = None;
    }
    None => {}
  }

  let pb_next = if !matches!(
    active_block,
    ActiveBlock::MusicView | ActiveBlock::HelpMenu | ActiveBlock::Error | ActiveBlock::SelectDevice
  ) && app.dialog.is_none()
  {
    let want_id = cover_art::now_playing(
      app
        .current_playback_context
        .as_ref()
        .and_then(|c| c.item.as_ref()),
    )
    .map(|(id, _)| id);
    match (
      want_id,
      tui::layout::playbar_cover_rect(app),
      &app.cover_art,
    ) {
      (Some(want), Some(inner), Some((have, img))) if &want == have => {
        let rows = inner.height;
        let fw = caps.font_size.0.max(1) as f64;
        let fh = caps.font_size.1.max(1) as f64;
        let cols = ((rows as f64 * fh / fw).round() as u16).clamp(1, inner.width);
        let target = ratatui::layout::Rect::new(inner.x, inner.y, cols, rows);
        (target.width > 0 && target.height > 0).then_some((want, img, target))
      }
      _ => None,
    }
  } else {
    None
  };
  if let Ok(mut pb_placed) = PLAYBAR_KITTY.lock() {
    match pb_next {
      Some((id, img, target)) => {
        if pb_placed.as_ref() != Some(&(id.clone(), target)) {
          let seq = cover_art::kitty_place_id_seq(
            cover_art::KITTY_PLAYBAR_COVER_ID,
            img,
            target.width,
            target.height,
            caps.font_size,
            is_tmux,
          )?;
          write!(
            w,
            "{}",
            cover_art::kitty_delete_id_seq(cover_art::KITTY_PLAYBAR_COVER_ID, is_tmux)
          )?;
          execute!(w, MoveTo(target.x, target.y))?;
          w.write_all(seq.as_bytes())?;
          w.flush()?;
          *pb_placed = Some((id, target));
        }
      }
      None if pb_placed.is_some() => {
        write!(
          w,
          "{}",
          cover_art::kitty_delete_id_seq(cover_art::KITTY_PLAYBAR_COVER_ID, is_tmux)
        )?;
        w.flush()?;
        *pb_placed = None;
      }
      None => {}
    }
  }
  Ok(())
}

fn desired_window_title(app: &App) -> String {
  match app
    .current_playback_context
    .as_ref()
    .and_then(|c| c.item.as_ref())
  {
    Some(rspotify::model::PlayableItem::Track(t)) => {
      let artists = t
        .artists
        .iter()
        .map(|a| a.name.as_str())
        .collect::<Vec<_>>()
        .join(", ");
      if artists.is_empty() {
        format!("{} • sptune", t.name)
      } else {
        format!("{} — {} • sptune", t.name, artists)
      }
    }
    Some(rspotify::model::PlayableItem::Episode(e)) => {
      if e.show.name.is_empty() {
        format!("{} • sptune", e.name)
      } else {
        format!("{} — {} • sptune", e.name, e.show.name)
      }
    }
    _ => "sptune".to_string(),
  }
}
