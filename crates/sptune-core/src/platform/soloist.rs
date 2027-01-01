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
// Error reported by a background soloist exit/startup failure, drained by the UI loop.
static LAST_ERROR: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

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

/// Record a soloist failure for the UI error panel.
pub fn record_error(msg: String) {
  *LAST_ERROR.lock().unwrap() = Some(msg);
}

/// Drain the most recent soloist failure, if any.
pub fn take_last_error() -> Option<String> {
  LAST_ERROR.lock().unwrap().take()
}

/// Read the last `max_lines` non-empty lines from `<data_dir>/soloist.log`.
pub fn read_log_tail(data_dir: &Path, max_lines: usize) -> Option<String> {
  let content = std::fs::read_to_string(data_dir.join("soloist.log")).ok()?;
  let lines: Vec<&str> = content.lines().filter(|l| !l.trim().is_empty()).collect();
  if lines.is_empty() {
    return None;
  }
  let start = lines.len().saturating_sub(max_lines);
  Some(lines[start..].join("\n"))
}

/// Return missing shared library names reported by `ldd <bin>` on Linux.
#[cfg(target_os = "linux")]
pub fn missing_shared_libs(bin: &Path) -> Vec<String> {
  let Ok(out) = Command::new("ldd").arg(bin).output() else {
    return Vec::new();
  };
  let text = String::from_utf8_lossy(&out.stdout);
  parse_missing_libs(&text)
}

#[cfg(any(target_os = "linux", test))]
fn parse_missing_libs(ldd_output: &str) -> Vec<String> {
  ldd_output
    .lines()
    .filter(|line| line.contains("=> not found"))
    .filter_map(|line| line.split("=>").next().map(|s| s.trim().to_string()))
    .filter(|name| !name.is_empty())
    .collect()
}

/// Format an install hint when shared libraries (such as `libatomic.so.1`) are missing.
pub fn format_missing_libs_hint(libs: &[String]) -> Option<String> {
  if libs.is_empty() {
    return None;
  }
  let joined = libs.join(", ");
  let mut hint = format!("Missing shared libraries: {joined}");
  if libs.iter().any(|l| l.starts_with("libatomic.so")) {
    hint.push_str(
      "\nInstall libatomic:\n  Debian/Ubuntu: sudo apt install libatomic1\n  Arch Linux:    sudo pacman -S gcc-libs\n  Fedora/RHEL:   sudo dnf install libatomic",
    );
  }
  Some(hint)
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
  let wait_dir = data_dir.to_path_buf();
  let wait_bin = resolve_binary(cfg);
  // Reap on natural exit so no zombie is left; kill_spawned still owns shutdown.
  // Surface non-zero exits (e.g. missing libatomic.so.1 or expired 90-day build)
  // with the soloist.log tail so the UI error panel shows what happened.
  std::thread::spawn(move || {
    if let Ok(status) = child.wait() {
      if status.success() {
        return;
      }
      let mut msg = if status.code() == Some(10) {
        format!(
          "soloist exited ({}) — the build may have expired (90-day lifetime), download a newer one from {}",
          status, DOWNLOADS_URL
        )
      } else {
        format!("soloist exited ({status})")
      };
      #[cfg(target_os = "linux")]
      if let Some(bin_path) = wait_bin.as_deref() {
        if let Some(hint) = format_missing_libs_hint(&missing_shared_libs(bin_path)) {
          msg.push_str(&format!("\n{hint}"));
        }
      }
      #[cfg(not(target_os = "linux"))]
      let _ = wait_bin;
      if let Some(log_tail) = read_log_tail(&wait_dir, 40) {
        msg.push_str(&format!("\n\nsoloist.log:\n{log_tail}"));
      }
      crate::log_file::warn(&msg);
      eprintln!("{msg}");
      record_error(msg);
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

#[cfg(test)]
mod tests {
  use super::{format_missing_libs_hint, parse_missing_libs, read_log_tail};

  #[test]
  fn parses_missing_shared_libs_from_ldd() {
    let sample = "\
\tlinux-vdso.so.1 (0x00007ffd)\n\
\tlibatomic.so.1 => not found\n\
\tlibc.so.6 => /usr/lib/libc.so.6 (0x00007f00)\n";
    let missing = parse_missing_libs(sample);
    assert_eq!(missing, vec!["libatomic.so.1".to_string()]);
    let hint = format_missing_libs_hint(&missing).expect("hint expected");
    assert!(hint.contains("libatomic1"));
    assert!(hint.contains("gcc-libs"));
  }

  #[test]
  fn read_log_tail_limits_lines() {
    let dir = std::env::current_dir()
      .unwrap()
      .join("target")
      .join(format!("test_soloist_log_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let content = (1..=15)
      .map(|i| format!("line {i}"))
      .collect::<Vec<_>>()
      .join("\n");
    std::fs::write(dir.join("soloist.log"), content).unwrap();
    let tail = read_log_tail(&dir, 5).expect("tail expected");
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(tail, "line 11\nline 12\nline 13\nline 14\nline 15");
  }
}
