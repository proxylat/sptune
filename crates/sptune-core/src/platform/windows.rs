use super::chromium_flags::is_network_service;

// --- Minimal WinAPI FFI (no extra crates) -------------------------------
// Suspend/resume via ntdll's NtSuspendProcess/NtResumeProcess resolved at
// runtime: the old per-PID PowerShell approach spawned two shells per child
// per sweep, which was slow enough that children kept spawning unsuspended
// and the sweep effectively never caught up ("suspend not working").
#[cfg(windows)]
mod ffi {
  use std::ffi::c_void;
  pub type Handle = *mut c_void;

  pub const PROCESS_SUSPEND_RESUME: u32 = 0x0800;
  pub const PROCESS_TERMINATE: u32 = 0x0001;
  pub const PROCESS_QUERY_INFORMATION: u32 = 0x0400;
  pub const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
  pub const PROCESS_SET_QUOTA: u32 = 0x0100;
  pub const TH32CS_SNAPPROCESS: u32 = 0x0000_0002;
  pub const PROCESS_COMMAND_LINE_INFORMATION: u32 = 60;
  pub const STILL_ACTIVE: u32 = 259;

  #[link(name = "kernel32")]
  extern "system" {
    pub fn OpenProcess(dwDesiredAccess: u32, bInheritHandle: i32, dwProcessId: u32) -> Handle;
    pub fn CloseHandle(hObject: Handle) -> i32;
    pub fn GetExitCodeProcess(hProcess: Handle, lpExitCode: *mut u32) -> i32;
    fn GetModuleHandleA(lpModuleName: *const i8) -> Handle;
    fn GetProcAddress(hModule: Handle, lpProcName: *const i8) -> *mut c_void;
    pub fn GetConsoleMode(hConsoleHandle: Handle, lpMode: *mut u32) -> i32;
    pub fn SetConsoleMode(hConsoleHandle: Handle, dwMode: u32) -> i32;
    pub fn GetStdHandle(nStdHandle: u32) -> Handle;
    pub fn CreateToolhelp32Snapshot(dwFlags: u32, th32ProcessID: u32) -> Handle;
    pub fn TerminateProcess(hProcess: Handle, uExitCode: u32) -> i32;
    pub fn Process32FirstW(hSnapshot: Handle, lppe: *mut ProcessEntry32W) -> i32;
    pub fn Process32NextW(hSnapshot: Handle, lppe: *mut ProcessEntry32W) -> i32;
  }

  /// 5-arg resolver for NtQueryInformationProcess (signature differs from the
  /// 1-arg suspend/resume/trim helpers).
  pub unsafe fn proc5(
    module: &str,
    name: &str,
  ) -> Option<unsafe extern "system" fn(Handle, u32, *mut c_void, u32, *mut u32) -> i32> {
    let module = std::ffi::CString::new(module).ok()?;
    let name = std::ffi::CString::new(name).ok()?;
    let handle = GetModuleHandleA(module.as_ptr());
    if handle.is_null() {
      return None;
    }
    let proc = GetProcAddress(handle, name.as_ptr());
    if proc.is_null() {
      return None;
    }
    Some(std::mem::transmute::<
      *mut std::ffi::c_void,
      unsafe extern "system" fn(
        *mut std::ffi::c_void,
        u32,
        *mut std::ffi::c_void,
        u32,
        *mut u32,
      ) -> i32,
    >(proc))
  }

  /// Minimal Toolhelp process entry (x64 layout: ULONG_PTR member forces
  /// 8-byte alignment, so th32DefaultHeapID starts at offset 16).
  #[repr(C)]
  pub struct ProcessEntry32W {
    pub dw_size: u32,
    pub cnt_usage: u32,
    pub th32_process_id: u32,
    pub th32_default_heap_id: usize,
    pub th32_module_id: u32,
    pub cnt_threads: u32,
    pub th32_parent_process_id: u32,
    pub pc_pri_class_base: i32,
    pub dw_flags: u32,
    pub sz_exe_file: [u16; 260],
  }

  impl ProcessEntry32W {
    pub fn new() -> Self {
      Self {
        dw_size: std::mem::size_of::<Self>() as u32,
        cnt_usage: 0,
        th32_process_id: 0,
        th32_default_heap_id: 0,
        th32_module_id: 0,
        cnt_threads: 0,
        th32_parent_process_id: 0,
        pc_pri_class_base: 0,
        dw_flags: 0,
        sz_exe_file: [0; 260],
      }
    }
  }

  /// Resolve `NtSuspendProcess` / `NtResumeProcess` / `K32EmptyWorkingSet`
  /// (function name passed by the caller) from ntdll/kernel32.
  pub unsafe fn system_proc(
    module: &str,
    name: &str,
  ) -> Option<unsafe extern "system" fn(Handle) -> i32> {
    let module = std::ffi::CString::new(module).ok()?;
    let name = std::ffi::CString::new(name).ok()?;
    let handle = GetModuleHandleA(module.as_ptr());
    if handle.is_null() {
      return None;
    }
    let proc = GetProcAddress(handle, name.as_ptr());
    if proc.is_null() {
      return None;
    }
    Some(std::mem::transmute::<
      *mut std::ffi::c_void,
      unsafe extern "system" fn(*mut std::ffi::c_void) -> i32,
    >(proc))
  }

  pub const STD_INPUT_HANDLE: u32 = 0xFFFF_FFF6;

  pub unsafe fn with_process<R>(pid: u32, f: impl FnOnce(Handle) -> R) -> Option<R> {
    with_process_access(pid, PROCESS_SUSPEND_RESUME, f)
  }

  pub unsafe fn with_process_access<R>(
    pid: u32,
    access: u32,
    f: impl FnOnce(Handle) -> R,
  ) -> Option<R> {
    let handle = OpenProcess(access, 0, pid);
    if handle.is_null() {
      return None;
    }
    let out = f(handle);
    CloseHandle(handle);
    Some(out)
  }

  // ENABLE_QUICK_EDIT_MODE / ENABLE_EXTENDED_FLAGS: QuickEdit turns console
  // mouse clicks into text selection, stealing them from the app and making
  // buttons feel offset/unresponsive on conhost.
  pub const ENABLE_QUICK_EDIT_MODE: u32 = 0x0040;
  pub const ENABLE_EXTENDED_FLAGS: u32 = 0x0080;
}

#[cfg(windows)]
static SAVED_CONSOLE_MODE: std::sync::atomic::AtomicU32 =
  std::sync::atomic::AtomicU32::new(u32::MAX);

#[cfg(windows)]
pub fn disable_quick_edit() {
  // SAFETY: Calls Win32 console FFI with a valid STD_INPUT_HANDLE and stack-allocated `mode`.
  unsafe {
    let conin = ffi::GetStdHandle(ffi::STD_INPUT_HANDLE);
    if conin.is_null() {
      return;
    }
    let mut mode: u32 = 0;
    if ffi::GetConsoleMode(conin, &mut mode) != 0 {
      let _ = SAVED_CONSOLE_MODE.compare_exchange(
        u32::MAX,
        mode,
        std::sync::atomic::Ordering::SeqCst,
        std::sync::atomic::Ordering::SeqCst,
      );
      let new_mode = (mode | ffi::ENABLE_EXTENDED_FLAGS) & !ffi::ENABLE_QUICK_EDIT_MODE;
      ffi::SetConsoleMode(conin, new_mode);
    }
  }
}

#[cfg(windows)]
pub fn restore_quick_edit() {
  let prev = SAVED_CONSOLE_MODE.swap(u32::MAX, std::sync::atomic::Ordering::SeqCst);
  if prev == u32::MAX {
    return;
  }
  // SAFETY: Calls Win32 console FFI with a valid STD_INPUT_HANDLE and previously saved `mode`.
  unsafe {
    let conin = ffi::GetStdHandle(ffi::STD_INPUT_HANDLE);
    if !conin.is_null() {
      ffi::SetConsoleMode(conin, prev);
    }
  }
}

#[cfg(windows)]
pub fn trim_process(pid: u32, cmd: &str) {
  // The ONLY exclusion in the whole policy: never trim the working set of
  // the NetworkService utility process.
  if is_network_service(cmd) {
    return;
  }
  // EmptyWorkingSet requires PROCESS_QUERY_INFORMATION | PROCESS_SET_QUOTA
  // on the handle — the suspend handle (PROCESS_SUSPEND_RESUME) gets
  // rejected, which is why the working-set cleanup silently never ran.
  // SAFETY: Dynamically resolves EmptyWorkingSet and invokes it on an owned handle opened with required rights.
  unsafe {
    let func = ffi::system_proc("psapi.dll", "EmptyWorkingSet")
      .or_else(|| ffi::system_proc("kernel32.dll", "EmptyWorkingSet"));
    let ok = match func {
      Some(empty_working_set) => {
        ffi::with_process_access(
          pid,
          ffi::PROCESS_QUERY_INFORMATION | ffi::PROCESS_SET_QUOTA,
          |h| empty_working_set(h),
        )
        .unwrap_or(0)
          != 0
      }
      None => false,
    };
    if !ok {
      // Fallback: PowerShell with a full-access handle.
      let _ = std::process::Command::new("powershell")
        .args([
          "-NoProfile",
          "-Command",
          &format!(
            "$p=Get-Process -Id {pid} -ErrorAction SilentlyContinue; if($p){{ Add-Type -MemberDefinition '[DllImport(\"psapi.dll\")] public static extern bool EmptyWorkingSet(IntPtr h);' -Name EWS -Namespace EWS -ErrorAction SilentlyContinue | Out-Null; [EWS.EWS]::EmptyWorkingSet($p.Handle) | Out-Null }}"
          ),
        ])
        .output();
    }
  }
}

/// All processes as (pid, ppid, exe name) from a single Toolhelp snapshot —
/// in-process, no shells, no WMI, no encoding pitfalls.
#[cfg(windows)]
fn process_snapshot() -> Vec<(u32, u32, String)> {
  // SAFETY: Creates a Toolhelp32 snapshot, iterates with an initialized ProcessEntry32W, and closes the handle.
  unsafe {
    let snapshot = ffi::CreateToolhelp32Snapshot(ffi::TH32CS_SNAPPROCESS, 0);
    if snapshot.is_null() || snapshot as isize == -1 {
      return Vec::new();
    }
    let mut out = Vec::new();
    let mut entry = ffi::ProcessEntry32W::new();
    if ffi::Process32FirstW(snapshot, &mut entry) != 0 {
      loop {
        let len = entry
          .sz_exe_file
          .iter()
          .position(|&c| c == 0)
          .unwrap_or(260);
        let exe = String::from_utf16_lossy(&entry.sz_exe_file[..len]);
        out.push((entry.th32_process_id, entry.th32_parent_process_id, exe));
        if ffi::Process32NextW(snapshot, &mut entry) == 0 {
          break;
        }
      }
    }
    ffi::CloseHandle(snapshot);
    out
  }
}

/// Read a process's command line via `NtQueryInformationProcess(ProcessCommandLineInformation)`
/// using `PROCESS_QUERY_LIMITED_INFORMATION`. Works for both 32-bit WoW64 and 64-bit processes
/// without `PROCESS_VM_READ` or hardcoded PEB offsets.
#[cfg(windows)]
fn cmdline_of_pid(pid: u32) -> Option<String> {
  use std::ffi::c_void;
  // SAFETY: Opens the target process with limited query rights, queries ProcessCommandLineInformation
  // into an owned aligned buffer, validates bounds before slicing, and closes the handle.
  unsafe {
    let handle = ffi::OpenProcess(ffi::PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
    if handle.is_null() {
      return None;
    }
    let out = (|| {
      let nt_query = ffi::proc5("ntdll.dll", "NtQueryInformationProcess")?;
      let mut buf = vec![0u8; 4096];
      let mut ret_len: u32 = 0;
      let mut status = nt_query(
        handle,
        ffi::PROCESS_COMMAND_LINE_INFORMATION,
        buf.as_mut_ptr() as *mut c_void,
        buf.len() as u32,
        &mut ret_len,
      );
      if status != 0 && ret_len as usize > buf.len() && (ret_len as usize) <= 65536 {
        buf.resize(ret_len as usize, 0);
        status = nt_query(
          handle,
          ffi::PROCESS_COMMAND_LINE_INFORMATION,
          buf.as_mut_ptr() as *mut c_void,
          buf.len() as u32,
          &mut ret_len,
        );
      }
      if status != 0 || buf.len() < 16 {
        return None;
      }
      let len = u16::from_le_bytes([buf[0], buf[1]]) as usize;
      if len == 0 {
        return Some(String::new());
      }
      let ptr_off = std::mem::size_of::<usize>();
      let buf_ptr = if ptr_off == 8 {
        usize::from_le_bytes(buf[8..16].try_into().ok()?)
      } else {
        u32::from_le_bytes(buf[4..8].try_into().ok()?) as usize
      };
      let base = buf.as_ptr() as usize;
      let start = buf_ptr.checked_sub(base)?;
      let end = start.checked_add(len)?;
      if end > buf.len() {
        return None;
      }
      let wide: Vec<u16> = buf[start..end]
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&pair| u16::from_le_bytes(pair))
        .collect();
      Some(String::from_utf16_lossy(&wide))
    })();
    ffi::CloseHandle(handle);
    out
  }
}

/// Children of `root` as `(pid, Option<command line>)` from Toolhelp snapshot.
/// Returns `None` when a child's command line cannot be queried so callers fail safe.
#[cfg(windows)]
pub fn descendants_of(root: u32) -> Vec<(u32, Option<String>)> {
  let snapshot = process_snapshot();
  let mut children: std::collections::HashMap<u32, Vec<u32>> = std::collections::HashMap::new();
  for (pid, ppid, _) in &snapshot {
    children.entry(*ppid).or_default().push(*pid);
  }
  let mut result = Vec::new();
  let mut visited: std::collections::HashSet<u32> = std::collections::HashSet::new();
  visited.insert(root);
  let mut stack = vec![root];
  while let Some(cur) = stack.pop() {
    if let Some(kids) = children.get(&cur) {
      for &child in kids {
        if visited.insert(child) {
          stack.push(child);
          result.push((child, cmdline_of_pid(child)));
        }
      }
    }
  }
  result
}

// Manual suspend (no trim): NtSuspendProcess only, so Resume restores the prior state.
#[cfg(windows)]
pub fn suspend_only(pid: u32) {
  // SAFETY: Resolves NtSuspendProcess from ntdll.dll and invokes it on an owned process handle.
  unsafe {
    if let Some(nt_suspend) = ffi::system_proc("ntdll.dll", "NtSuspendProcess") {
      // NTSTATUS 0 = success; OpenProcess failure surfaces as None here and
      // must fall through to the PowerShell fallback, not count as success.
      if let Some(0) = ffi::with_process(pid, |h| nt_suspend(h)) {
        return;
      }
    }
  }
  // Fallback: the old PowerShell NtSuspendProcess (slow, ~1 shell spawn, but
  // works even if the ntdll resolution path ever fails).
  let _ = std::process::Command::new("powershell")
    .args([
      "-NoProfile",
      "-Command",
      &format!(
        "$p=Get-Process -Id {pid} -ErrorAction SilentlyContinue; if($p){{ Add-Type -MemberDefinition '[DllImport(\"ntdll.dll\")] public static extern int NtSuspendProcess(IntPtr h);' -Name NSS -Namespace NSS -ErrorAction SilentlyContinue | Out-Null; [NSS.NSS]::NtSuspendProcess($p.Handle) | Out-Null }}"
      ),
    ])
    .output();
}

#[cfg(windows)]
pub fn resume_children_of(root: u32, extra_pids: &[u32]) {
  let mut pids: std::collections::HashSet<u32> = descendants_of(root)
    .into_iter()
    .map(|(pid, _)| pid)
    .collect();
  pids.extend(extra_pids.iter().copied());
  let mut ffi_ok = true;
  // SAFETY: Resolves NtResumeProcess from ntdll.dll and invokes it on owned descendant process handles.
  unsafe {
    if let Some(nt_resume) = ffi::system_proc("ntdll.dll", "NtResumeProcess") {
      for pid in pids {
        if ffi::with_process(pid, |h| nt_resume(h)).unwrap_or(-1) != 0 {
          ffi_ok = false;
        }
      }
    } else {
      ffi_ok = false;
    }
  }
  if !ffi_ok {
    let _ = std::process::Command::new("powershell")
      .args([
        "-NoProfile",
        "-Command",
        "Get-CimInstance Win32_Process | Where-Object { $_.CommandLine -match 'Spotify' } | ForEach-Object { $p=Get-Process -Id $($_.ProcessId) -ErrorAction SilentlyContinue; if($p){ Add-Type -MemberDefinition '[DllImport(\"ntdll.dll\")] public static extern int NtResumeProcess(IntPtr h);' -Name NRP -Namespace NRP -ErrorAction SilentlyContinue | Out-Null; [NRP.NRP]::NtResumeProcess($p.Handle) | Out-Null }}",
      ])
      .output();
  }
}

// TerminateProcess works on suspended processes — no resume needed.
#[cfg(windows)]
pub fn kill_process(pid: u32) {
  // SAFETY: Opens the process with PROCESS_TERMINATE and terminates it via Win32 TerminateProcess.
  unsafe {
    ffi::with_process_access(pid, ffi::PROCESS_TERMINATE, |h| {
      ffi::TerminateProcess(h, 1);
    });
  }
}

/// True when the pid names a still-running process (`GetExitCodeProcess == STILL_ACTIVE`).
/// Checking `OpenProcess` alone is insufficient on Windows because terminated processes
/// stay in the handle table until the last handle closes.
#[cfg(windows)]
pub fn process_alive(pid: u32) -> bool {
  // SAFETY: Opens the process with limited query rights, queries its exit code, and closes the handle.
  unsafe {
    let handle = ffi::OpenProcess(ffi::PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
    if handle.is_null() {
      return false;
    }
    let mut exit_code: u32 = 0;
    let ok = ffi::GetExitCodeProcess(handle, &mut exit_code) != 0;
    ffi::CloseHandle(handle);
    ok && exit_code == ffi::STILL_ACTIVE
  }
}

// Terminate every Spotify.exe in the snapshot — matches by exe name, so no
// parent-link can be missed and suspended processes die all the same.
#[cfg(windows)]
pub fn kill_all() {
  for (pid, _, exe) in process_snapshot() {
    if exe.to_lowercase().contains("spotify.exe") {
      kill_process(pid);
    }
  }
}

// Topmost process whose exe is Spotify.exe and whose parent's is not — the
// Chromium browser process, whether sptune launched it or the user did.
#[cfg(windows)]
pub fn find_root_pid() -> Option<u32> {
  let snapshot = process_snapshot();
  let is_spotify_pid = |pid: u32| {
    snapshot
      .iter()
      .find(|(p, _, _)| *p == pid)
      .map(|(_, _, exe)| exe.to_lowercase().contains("spotify.exe"))
      .unwrap_or(false)
  };
  let mut candidates: Vec<u32> = snapshot
    .iter()
    .filter(|(_, ppid, exe)| exe.to_lowercase().contains("spotify.exe") && !is_spotify_pid(*ppid))
    .map(|(pid, _, _)| *pid)
    .collect();
  candidates.sort_unstable();
  candidates.into_iter().next()
}

#[cfg(all(test, windows))]
mod tests {
  use super::*;
  use std::process::Command;

  fn spawn_tagged_sleeper(tag: &str) -> std::process::Child {
    Command::new("cmd.exe")
      .args(["/C", "ping -n 30 127.0.0.1 >nul & rem", tag])
      .spawn()
      .expect("spawn cmd.exe sleeper")
  }

  #[test]
  fn win32_cmdline_suspend_resume_and_kill_live() {
    let mut renderer = spawn_tagged_sleeper("--type=renderer");
    let mut net =
      spawn_tagged_sleeper("--type=utility --utility-sub-type=network.mojom.NetworkService");
    let mut gpu = spawn_tagged_sleeper("--type=gpu-process");

    // Let child processes finish PEB initialization.
    std::thread::sleep(std::time::Duration::from_millis(250));

    let r_pid = renderer.id();
    let n_pid = net.id();
    let g_pid = gpu.id();

    let kids = descendants_of(std::process::id());
    let find_cmd = |pid: u32| -> Option<String> {
      kids
        .iter()
        .find(|(p, _)| *p == pid)
        .and_then(|(_, c)| c.clone())
    };

    let r_cmd = find_cmd(r_pid).expect("NtQueryInformationProcess must read renderer cmdline");
    let n_cmd = find_cmd(n_pid).expect("NtQueryInformationProcess must read net cmdline");
    let g_cmd = find_cmd(g_pid).expect("NtQueryInformationProcess must read gpu cmdline");

    assert!(r_cmd.contains("--type=renderer"), "got: {r_cmd}");
    assert!(
      is_network_service(&n_cmd),
      "NetworkService must match: {n_cmd}"
    );
    assert!(
      !is_network_service(&g_cmd),
      "gpu-process must not match NetworkService: {g_cmd}"
    );

    // Trim, suspend, resume GPU helper; verify alive throughout.
    trim_process(g_pid, &g_cmd);
    suspend_only(g_pid);
    assert!(process_alive(g_pid));
    resume_children_of(std::process::id(), &[g_pid]);
    assert!(process_alive(g_pid));

    // Kill renderer first (matches sweep policy); verify dead while NetworkService stays alive.
    kill_process(r_pid);
    let _ = renderer.wait();
    assert!(!process_alive(r_pid), "renderer must be terminated");
    assert!(process_alive(n_pid), "NetworkService must remain alive");

    // Clean up remaining test children.
    kill_process(n_pid);
    kill_process(g_pid);
    let _ = net.wait();
    let _ = gpu.wait();
  }
}
