use super::chromium_flags::is_network_service;

#[cfg(target_os = "linux")]
fn cgroup_base() -> std::path::PathBuf {
  // systemd --user delegation preferred: $XDG_RUNTIME_DIR not writable for cgroup, so try user.slice if it exists
  if let Ok(uid) = std::fs::read_to_string("/proc/self/loginuid") {
    let uid = uid.trim();
    let p = std::path::PathBuf::from(format!(
      "/sys/fs/cgroup/user.slice/user-{uid}.slice/sptune-spotify"
    ));
    if std::path::Path::new("/sys/fs/cgroup/user.slice").exists() {
      return p;
    }
  }
  std::path::PathBuf::from("/sys/fs/cgroup/sptune-spotify")
}

#[cfg(target_os = "linux")]
fn ensure_cgroup(limit_mb: u32) -> Option<std::path::PathBuf> {
  if limit_mb == 0 {
    return None;
  }
  let base = cgroup_base();
  let _ = std::fs::create_dir_all(&base);
  let max = format!("{limit_mb}M");
  let _ = std::fs::write(base.join("memory.max"), &max);
  Some(base)
}

#[cfg(target_os = "linux")]
pub fn apply_memory_limits(pids: &[(u32, Option<String>)], limit_mb: u32) {
  if let Some(base) = ensure_cgroup(limit_mb) {
    for (pid, cmd) in pids {
      let Some(cmd) = cmd.as_deref() else {
        continue;
      };
      if is_network_service(cmd) {
        continue;
      }
      let _ = std::fs::write(base.join("cgroup.procs"), pid.to_string());
    }
  }
}

#[cfg(target_os = "linux")]
pub fn apply_memory_limits_pids(pids: &[u32], limit_mb: u32) {
  if let Some(base) = ensure_cgroup(limit_mb) {
    for pid in pids {
      let _ = std::fs::write(base.join("cgroup.procs"), pid.to_string());
    }
  }
}

#[cfg(target_os = "linux")]
pub fn suspend_process(pid: u32) {
  // No exclusions: every Spotify helper is suspended, NetworkService
  // included — the only policy exception is its working set (see
  // trim_process). The user traded connectivity for memory while suspended.
  let _ = std::process::Command::new("kill")
    .args(["-STOP", &pid.to_string()])
    .output();
}

#[cfg(target_os = "linux")]
pub fn trim_process(pid: u32, cmd: &str) {
  // The ONLY exclusion in the whole policy: never trim the working set of
  // the NetworkService utility process.
  if is_network_service(cmd) {
    return;
  }
  let _ = std::fs::write(format!("/proc/{pid}/clear_refs"), "1");
}

#[cfg(target_os = "linux")]
fn cmdline_of(pid: u32) -> String {
  std::fs::read_to_string(format!("/proc/{pid}/cmdline"))
    .unwrap_or_default()
    .replace('\0', " ")
}

#[cfg(target_os = "linux")]
fn ppid_of(pid: u32) -> Option<u32> {
  let s = std::fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
  for line in s.lines() {
    if line.starts_with("PPid:") {
      return line.split_whitespace().nth(1)?.parse().ok();
    }
  }
  None
}

#[cfg(target_os = "linux")]
pub fn descendants_of(root: u32) -> Vec<(u32, Option<String>)> {
  use std::collections::{HashMap, HashSet};
  let mut ppid_map: HashMap<u32, Vec<u32>> = HashMap::new();
  let mut cmd_map: HashMap<u32, Option<String>> = HashMap::new();
  let Ok(entries) = std::fs::read_dir("/proc") else {
    return Vec::new();
  };
  for entry in entries.flatten() {
    let name = entry.file_name();
    let s = name.to_string_lossy();
    if let Ok(pid) = s.parse::<u32>() {
      if let Some(ppid) = ppid_of(pid) {
        ppid_map.entry(ppid).or_default().push(pid);
        let cmd = cmdline_of(pid);
        cmd_map.insert(pid, (!cmd.trim().is_empty()).then_some(cmd));
      }
    }
  }
  let mut result = Vec::new();
  let mut stack = vec![root];
  let mut visited: HashSet<u32> = HashSet::new();
  visited.insert(root);
  while let Some(cur) = stack.pop() {
    if let Some(children) = ppid_map.get(&cur) {
      for &child in children {
        if visited.insert(child) {
          stack.push(child);
          let cmd = cmd_map.get(&child).cloned().flatten();
          result.push((child, cmd));
        }
      }
    }
  }
  result
}

// CONT is a no-op on running processes, so sweeping every descendant plus
// previously suspended PIDs is safe.
#[cfg(target_os = "linux")]
pub fn resume_children_of(root: u32, extra_pids: &[u32]) {
  let mut pids: std::collections::HashSet<u32> = descendants_of(root)
    .into_iter()
    .map(|(pid, _)| pid)
    .collect();
  pids.extend(extra_pids.iter().copied());
  for pid in pids {
    let _ = std::process::Command::new("kill")
      .args(["-CONT", &pid.to_string()])
      .output();
  }
}

// SIGKILL works on SIGSTOPped processes too.
#[cfg(target_os = "linux")]
pub fn kill_process(pid: u32) {
  let _ = std::process::Command::new("kill")
    .args(["-KILL", &pid.to_string()])
    .output();
}

/// Terminate every running Spotify desktop process (used on exit when `auto_launch` is enabled).
#[cfg(target_os = "linux")]
pub fn kill_all() {
  let self_pid = std::process::id();
  let Ok(entries) = std::fs::read_dir("/proc") else {
    return;
  };
  for entry in entries.flatten() {
    if let Ok(pid) = entry.file_name().to_string_lossy().parse::<u32>() {
      if pid == self_pid {
        continue;
      }
      let cmd = cmdline_of(pid).to_lowercase();
      if cmd.contains("spotify") && !cmd.contains("sptune") {
        kill_process(pid);
      }
    }
  }
}

// Terminate every process whose cmdline mentions spotify: CONT (a stopped
// Topmost process whose cmdline mentions spotify (its parent's does not) —
// the Chromium browser process sptune would have launched.
#[cfg(target_os = "linux")]
pub fn find_root_pid() -> Option<u32> {
  let mut candidates: Vec<u32> = Vec::new();
  let entries = std::fs::read_dir("/proc").ok()?;
  for entry in entries.flatten() {
    if let Ok(pid) = entry.file_name().to_string_lossy().parse::<u32>() {
      if cmdline_of(pid).to_lowercase().contains("spotify") {
        candidates.push(pid);
      }
    }
  }
  candidates.sort_unstable();
  candidates.into_iter().find(|&pid| {
    ppid_of(pid)
      .map(|ppid| !cmdline_of(ppid).to_lowercase().contains("spotify"))
      .unwrap_or(true)
  })
}

#[cfg(not(target_os = "linux"))]
pub fn apply_memory_limits(_pids: &[(u32, Option<String>)], _limit_mb: u32) {}
