//! Fire-and-forget player event shell hooks (`behavior.player_event_hook`).
//! Passes event metadata via environment variables (`SPTUNE_EVENT`,
//! `SPTUNE_TRACK`, `SPTUNE_ARTIST`, `SPTUNE_ALBUM`) so user scripts can drive
//! Discord RPC, Waybar/Polybar, Last.fm scrobbling, or custom notifications
//! without bloating the core binary.

pub struct HookPayload {
  pub event: &'static str,
  pub track: String,
  pub artist: String,
  pub album: String,
}

/// Spawn `cmd` in the background with `SPTUNE_*` env vars. No-op if `cmd` is empty.
pub fn spawn_player_event_hook(cmd: Option<&str>, payload: HookPayload) {
  let Some(cmd) = cmd.map(str::trim).filter(|s| !s.is_empty()) else {
    return;
  };
  let cmd_owned = cmd.to_string();
  std::thread::spawn(move || {
    #[cfg(unix)]
    let mut proc = {
      let mut c = std::process::Command::new("sh");
      c.args(["-c", &cmd_owned]);
      c
    };
    #[cfg(windows)]
    let mut proc = {
      let mut c = std::process::Command::new("cmd");
      c.args(["/C", &cmd_owned]);
      c
    };
    let _ = proc
      .env("SPTUNE_EVENT", payload.event)
      .env("SPTUNE_TRACK", &payload.track)
      .env("SPTUNE_ARTIST", &payload.artist)
      .env("SPTUNE_ALBUM", &payload.album)
      .stdin(std::process::Stdio::null())
      .stdout(std::process::Stdio::null())
      .stderr(std::process::Stdio::null())
      .status();
  });
}
