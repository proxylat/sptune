use crate::user_config::SoloistConfig;
use anyhow::Context;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};

// Soloist downloads are per-user and may not be redistributed; builds expire
// after 90 days. Both hints point here.
pub const DOWNLOADS_URL: &str =
  "https://developer.spotify.com/documentation/soloist/reference/downloads-and-updates";

// Pid of the soloist child sptune spawned (0 = none). Only ever our own child
// is killed — never pids matched by name.
static CHILD_PID: AtomicU32 = AtomicU32::new(0);

// Remembered successful launch for the first-render WS watch (see
// mark_started/take_runtime); avoids threading the data dir through start_ui.
static RUNTIME: std::sync::Mutex<Option<(PathBuf, String)>> = std::sync::Mutex::new(None);

/// Directory holding this launch's soloist session + runtime files (ws.addr/ws.port).
pub fn data_dir_under(app_dir: &Path) -> PathBuf {
  app_dir.join("soloist")
}

/// Remember a successful launch for the first-render WS watch. Called by main.
pub fn mark_started(data_dir: PathBuf, device_name: String) {
  *RUNTIME.lock().unwrap() = Some((data_dir, device_name));
}

/// Take the remembered launch exactly once; None if soloist was not started.
pub fn take_runtime() -> Option<(PathBuf, String)> {
  RUNTIME.lock().unwrap().take()
}

/// Liveness probe for our own child pid (never matched by name): prompt and
/// kill paths both use it so a stale pid is never signalled after PID reuse.
fn child_alive(pid: u32) -> bool {
  #[cfg(target_os = "linux")]
  {
    // /proc presence instead of a signal crate for one check.
    Path::new(&format!("/proc/{pid}")).exists()
  }
  #[cfg(windows)]
  {
    crate::platform::windows::process_alive(pid)
  }
  #[cfg(target_os = "macos")]
  {
    std::process::Command::new("kill")
      .args(["-0", &pid.to_string()])
      .stdin(Stdio::null())
      .stdout(Stdio::null())
      .stderr(Stdio::null())
      .status()
      .map(|s| s.success())
      .unwrap_or(false)
  }
  #[cfg(not(any(target_os = "linux", windows, target_os = "macos")))]
  {
    let _ = pid;
    true
  }
}

fn resolve_binary(cfg: &SoloistConfig) -> Option<PathBuf> {
  if !cfg.binary_path.trim().is_empty() {
    let p = PathBuf::from(cfg.binary_path.trim());
    return p.is_file().then_some(p);
  }
  let bin_name = if cfg!(windows) {
    "soloist.exe"
  } else {
    "soloist"
  };
  if let Some(found) = std::env::var_os("PATH").and_then(|paths| {
    std::env::split_paths(&paths)
      .map(|dir| dir.join(bin_name))
      .find(|p| p.is_file())
  }) {
    return Some(found);
  }
  #[cfg(target_os = "macos")]
  for dir in ["/opt/homebrew/bin", "/usr/local/bin"] {
    let p = PathBuf::from(dir).join(bin_name);
    if p.is_file() {
      return Some(p);
    }
  }
  None
}

/// Auto-restart soloist if its recorded PID is no longer alive.
pub fn restart_if_dead(cfg: &SoloistConfig, api_key: &str, data_dir: &Path) -> anyhow::Result<()> {
  if let Ok(pid_txt) = std::fs::read_to_string(data_dir.join("soloist.pid")) {
    if let Ok(pid) = pid_txt.trim().parse::<u32>() {
      if pid != 0 && child_alive(pid) {
        return Ok(());
      }
    }
  }
  launch(cfg, api_key, data_dir)
}

/// True when a soloist binary is usable (explicit path or PATH lookup).
pub fn binary_found(cfg: &SoloistConfig) -> bool {
  resolve_binary(cfg).is_some()
}
/// Spawn soloist as a headless Spotify Connect device. Blocking ~1s: an
/// instant exit almost always means an expired build, and this runs before
/// the TUI opens so the hint reaches the terminal.
pub fn launch(cfg: &SoloistConfig, api_key: &str, data_dir: &Path) -> anyhow::Result<()> {
  // Reuse an already-running soloist instance for this data_dir instead of
  // spawning a duplicate that contends on `.lock` and `ws.port`.
  if let Ok(pid_txt) = std::fs::read_to_string(data_dir.join("soloist.pid")) {
    if let Ok(pid) = pid_txt.trim().parse::<u32>() {
      if pid != 0 && child_alive(pid) {
        return Ok(());
      }
    }
  }
  let bin = resolve_binary(cfg).ok_or_else(|| {
    anyhow::anyhow!(
      "soloist binary not found — download it (per-user, do not redistribute) from {} and set soloist.binary_path or put it on PATH",
      DOWNLOADS_URL
    )
  })?;
  std::fs::create_dir_all(data_dir)
    .with_context(|| format!("failed to create soloist data dir {}", data_dir.display()))?;
  let data_dir_str = data_dir.to_string_lossy().into_owned();
  let mut cmd = Command::new(bin);
  cmd.args([
    "--device-name",
    cfg.device_name.as_str(),
    "--api-key",
    api_key,
    "-D",
    data_dir_str.as_str(),
    "-w",
    "127.0.0.1:0",
  ]);
  cmd.stdin(Stdio::null());
  cmd.stdout(Stdio::null());
  if let Ok(log_file) = std::fs::File::create(data_dir.join("soloist.log")) {
    cmd.stderr(Stdio::from(log_file));
  } else {
    cmd.stderr(Stdio::null());
  }
  let mut child = cmd.spawn()?;
  CHILD_PID.store(child.id(), Ordering::SeqCst);
  // Reap on natural exit so no zombie is left; kill_spawned still owns shutdown.
  // Also surface an immediate exit (e.g. expired 90-day build, exit code 10)
  // without blocking TUI startup for 1 second.
  std::thread::spawn(move || {
    if let Ok(status) = child.wait() {
      if status.code() == Some(10) {
        let msg = format!(
          "soloist exited ({}) — the build may have expired (90-day lifetime), download a newer one from {}",
          status, DOWNLOADS_URL
        );
        crate::log_file::warn(&msg);
        eprintln!("{msg}");
      }
    }
  });
  Ok(())
}

/// Kill the soloist child sptune spawned (panic hook + clean exit). No-op when
/// sptune never launched soloist or the child is already gone.
pub fn kill_spawned() {
  let pid = CHILD_PID.swap(0, Ordering::SeqCst);
  if pid == 0 || !child_alive(pid) {
    return;
  }
  #[cfg(target_os = "linux")]
  crate::platform::linux::kill_process(pid);
  #[cfg(windows)]
  crate::platform::windows::kill_process(pid);
  #[cfg(not(any(target_os = "linux", windows)))]
  let _ = pid;
}
