use crate::{platform::chromium_flags, user_config::SpotifyConfig};
use std::path::PathBuf;
use std::process::Command;

pub fn resolve_binary(cfg: &SpotifyConfig) -> Option<PathBuf> {
  if !cfg.binary_path.trim().is_empty() {
    let p = PathBuf::from(cfg.binary_path.trim());
    if p.is_file() {
      return Some(p);
    }
    return None;
  }
  #[cfg(windows)]
  {
    if let Ok(appdata) = std::env::var("APPDATA") {
      let p = PathBuf::from(appdata).join("Spotify").join("Spotify.exe");
      if p.is_file() {
        return Some(p);
      }
    }
  }
  #[cfg(target_os = "macos")]
  {
    let p = PathBuf::from("/Applications/Spotify.app/Contents/MacOS/Spotify");
    if p.is_file() {
      return Some(p);
    }
  }
  #[cfg(not(any(windows, target_os = "macos")))]
  {
    let p = PathBuf::from("/usr/bin/spotify");
    if p.is_file() {
      return Some(p);
    }
  }
  None
}

// Launcher never hard-codes flags; it delegates to chromium_flags presets
// (lean/safe/audioOnly) via load_flags(). User yml overrides const entirely.
pub fn build_args(cfg: &SpotifyConfig) -> Vec<String> {
  if !cfg.use_chromium_flags {
    return vec![];
  }
  let flags = chromium_flags::load_flags();
  // Validate joined form has no empty entries / double-space (uses flags_to_arg_string).
  let _ = chromium_flags::flags_to_arg_string(&flags);
  flags
}

/// Launch Spotify desktop only if it is not already running.
pub fn launch_if_not_running(cfg: &SpotifyConfig) -> anyhow::Result<Option<std::process::Child>> {
  if find_root_pid().is_some() {
    return Ok(None);
  }
  launch(cfg).map(Some)
}

pub fn launch(cfg: &SpotifyConfig) -> anyhow::Result<std::process::Child> {
  let bin = resolve_binary(cfg).ok_or_else(|| anyhow::anyhow!("spotify binary not found"))?;
  let args = build_args(cfg);
  let bin_dir = bin.parent().map(|p| p.to_path_buf());
  let mut cmd = Command::new(bin);
  cmd.args(&args);
  // Detach from sptune's TTY so Chromium/Spotify stderr (e.g. resource_bundle.cc
  // NOTREACHED "Unable to load bitmap") never corrupts the TUI alternate screen.
  // Also set cwd to the binary's directory so resource pak lookup is stable.
  use std::process::Stdio;
  cmd.stdin(Stdio::null());
  cmd.stdout(Stdio::null());
  cmd.stderr(Stdio::null());
  if let Some(dir) = bin_dir {
    if dir.is_dir() {
      cmd.current_dir(dir);
    }
  }
  #[cfg(windows)]
  {
    use std::os::windows::process::CommandExt;
    const DETACHED_PROCESS: u32 = 0x00000008;
    const CREATE_NEW_PROCESS_GROUP: u32 = 0x00000200;
    const CREATE_NO_WINDOW: u32 = 0x08000000;
    cmd.creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW);
  }
  let child = cmd.spawn()?;
  // The suspend/trim/mem-limit policy is enforced by the periodic sweeper
  // thread started in main (it also covers externally launched Spotify and
  // children that spawn seconds after the browser process).
  #[cfg(not(any(target_os = "linux", windows)))]
  {
    let _ = (
      cfg.memory_limit_mb,
      cfg.suspend_children,
      cfg.trim_working_set,
    );
  }
  Ok(child)
}

// --- Suspend/resume/exit handling (auto sweeper + playbar/settings toggle) ---

// Pids this process has already suspended. Windows NtSuspendProcess is
// reference-counted, so re-suspending an already-suspended pid would make a
// later single resume leave it half-frozen; only suspended pids go here.
fn suspended_registry() -> &'static std::sync::Mutex<std::collections::HashSet<u32>> {
  use std::sync::{Mutex, OnceLock};
  static REGISTRY: OnceLock<Mutex<std::collections::HashSet<u32>>> = OnceLock::new();
  REGISTRY.get_or_init(|| Mutex::new(std::collections::HashSet::new()))
}

struct SweepPlan<'a> {
  kill_renderers: Vec<u32>,
  to_suspend: Vec<u32>,
  to_trim: Vec<(u32, &'a str)>,
}

/// Partition Spotify child processes into explicit sweep passes:
/// - Unreadable (`None`) cmdlines and `NetworkService` utility processes are
///   always excluded (fail-safe: never killed, suspended, or trimmed).
/// - Pass 1 kills `--type=renderer` helpers first.
/// - Pass 2 suspends remaining eligible children; Pass 3 trims working sets.
fn plan_sweep(
  children: &[(u32, Option<String>)],
  do_suspend: bool,
  do_trim: bool,
) -> SweepPlan<'_> {
  let is_network = crate::platform::chromium_flags::is_network_service;
  let mut kill_renderers = Vec::new();
  let mut to_suspend = Vec::new();
  let mut to_trim = Vec::new();
  for (pid, cmd) in children {
    let Some(cmd) = cmd.as_deref() else {
      continue;
    };
    if is_network(cmd) {
      continue;
    }
    if do_suspend && cmd.contains("--type=renderer") {
      kill_renderers.push(*pid);
      continue;
    }
    if do_suspend {
      to_suspend.push(*pid);
    }
    if do_trim {
      to_trim.push((*pid, cmd));
    }
  }
  SweepPlan {
    kill_renderers,
    to_suspend,
    to_trim,
  }
}

/// One sweep pass over the Spotify tree under `root`:
/// 1. Kill `--type=renderer` helpers first and drop them from the suspend registry.
/// 2. Suspend remaining children (except `NetworkService` and unreadable cmdlines).
/// 3. Trim working sets independently without polluting the suspend registry.
pub fn sweep_processes(root: u32, do_suspend: bool, do_trim: bool) -> usize {
  let children = descendants(root);
  let plan = plan_sweep(&children, do_suspend, do_trim);
  let mut registry = suspended_registry().lock().unwrap();
  let mut touched = 0;

  for pid in plan.kill_renderers {
    kill_process(pid);
    registry.remove(&pid);
    touched += 1;
  }

  for pid in plan.to_suspend {
    if registry.insert(pid) {
      touched += 1;
      #[cfg(target_os = "linux")]
      crate::platform::linux::suspend_process(pid);
      #[cfg(windows)]
      crate::platform::windows::suspend_only(pid);
    }
  }

  for (pid, cmd) in plan.to_trim {
    touched += 1;
    #[cfg(target_os = "linux")]
    crate::platform::linux::trim_process(pid, cmd);
    #[cfg(windows)]
    crate::platform::windows::trim_process(pid, cmd);
    #[cfg(not(any(target_os = "linux", windows)))]
    let _ = (pid, cmd);
  }

  touched
}

/// Terminate one process outright (renderer cleanup).
fn kill_process(pid: u32) {
  #[cfg(target_os = "linux")]
  {
    crate::platform::linux::kill_process(pid);
  }
  #[cfg(windows)]
  {
    crate::platform::windows::kill_process(pid);
  }
  #[cfg(not(any(target_os = "linux", windows)))]
  {
    let _ = pid;
  }
}

fn descendants(root: u32) -> Vec<(u32, Option<String>)> {
  #[cfg(target_os = "linux")]
  {
    crate::platform::linux::descendants_of(root)
  }
  #[cfg(windows)]
  {
    crate::platform::windows::descendants_of(root)
  }
  #[cfg(not(any(target_os = "linux", windows)))]
  {
    let _ = root;
    Vec::new()
  }
}

/// Find the running Spotify browser (root) process, whether or not sptune
/// launched it.
pub fn find_root_pid() -> Option<u32> {
  #[cfg(target_os = "linux")]
  {
    crate::platform::linux::find_root_pid()
  }
  #[cfg(windows)]
  {
    crate::platform::windows::find_root_pid()
  }
  #[cfg(not(any(target_os = "linux", windows)))]
  {
    None
  }
}

/// Manual suspend: kill renderers and freeze non-NetworkService Spotify helpers.
pub fn suspend_processes(root: u32) {
  sweep_processes(root, true, false);
}

/// Resume everything sptune suspended this session, then clear the registry
/// so a later manual suspend starts fresh.
pub fn resume_processes(root: u32) {
  let extra_pids: Vec<u32> = {
    let mut reg = suspended_registry().lock().unwrap();
    reg.drain().collect()
  };
  #[cfg(not(any(target_os = "linux", windows)))]
  let _ = (root, extra_pids);
  #[cfg(target_os = "linux")]
  {
    crate::platform::linux::resume_children_of(root, &extra_pids);
  }
  #[cfg(windows)]
  {
    crate::platform::windows::resume_children_of(root, &extra_pids);
  }
}

/// Terminate all Spotify desktop processes (used on exit when `auto_launch` is enabled).
pub fn kill_all() {
  #[cfg(target_os = "linux")]
  crate::platform::linux::kill_all();
  #[cfg(windows)]
  crate::platform::windows::kill_all();
  suspended_registry().lock().unwrap().clear();
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn sweep_kills_renderers_first_and_protects_network_and_unknown() {
    let children = vec![
      (
        10,
        Some("Spotify.exe --type=utility --utility-sub-type=network.mojom.NetworkService".into()),
      ),
      (20, Some("Spotify.exe --type=gpu-process".into())),
      (30, Some("Spotify.exe --type=renderer --lang=en-US".into())),
      (40, None),
    ];

    let plan = plan_sweep(&children, true, true);
    assert_eq!(plan.kill_renderers, vec![30]);
    assert_eq!(plan.to_suspend, vec![20]);
    assert_eq!(plan.to_trim, vec![(20, "Spotify.exe --type=gpu-process")]);

    let trim_only = plan_sweep(&children, false, true);
    assert!(trim_only.kill_renderers.is_empty());
    assert!(trim_only.to_suspend.is_empty());
    assert_eq!(trim_only.to_trim.len(), 2);
  }
}
