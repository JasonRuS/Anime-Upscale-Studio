//! Child processes: hidden console, and a Windows Job Object per run so that
//! cancelling kills exactly the processes this app started (aji_encode and the
//! trtexec it may spawn, or ffmpeg/ffprobe) and nothing else.

use std::ffi::c_void;
use std::io;
use std::os::windows::process::CommandExt;
use std::path::Path;

use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
    SetInformationJobObject, TerminateJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
};

pub const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// A job object with KILL_ON_JOB_CLOSE: dropping it (including when the app
/// exits or crashes) terminates every process assigned to it.
pub struct KillJob(HANDLE);

// The handle is an opaque kernel handle; Windows job APIs are thread-safe.
unsafe impl Send for KillJob {}
unsafe impl Sync for KillJob {}

impl KillJob {
    pub fn new() -> io::Result<Self> {
        unsafe {
            let h = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            if h.is_null() {
                return Err(io::Error::last_os_error());
            }
            let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            let ok = SetInformationJobObject(
                h,
                JobObjectExtendedLimitInformation,
                &info as *const _ as *const c_void,
                std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            );
            if ok == 0 {
                let e = io::Error::last_os_error();
                CloseHandle(h);
                return Err(e);
            }
            Ok(Self(h))
        }
    }

    pub fn assign_raw(&self, process: *mut c_void) -> io::Result<()> {
        unsafe {
            if AssignProcessToJobObject(self.0, process as HANDLE) == 0 {
                return Err(io::Error::last_os_error());
            }
        }
        Ok(())
    }

    pub fn assign(&self, child: &tokio::process::Child) -> io::Result<()> {
        match child.raw_handle() {
            Some(h) => self.assign_raw(h),
            None => Ok(()), // already exited
        }
    }

    pub fn terminate(&self) {
        unsafe {
            TerminateJobObject(self.0, 1);
        }
    }
}

impl Drop for KillJob {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.0);
        }
    }
}

/// A tokio command with no console window, working directory set.
pub fn command(exe: &Path) -> tokio::process::Command {
    let mut c = tokio::process::Command::new(exe);
    c.creation_flags(CREATE_NO_WINDOW);
    if let Some(dir) = exe.parent().filter(|d| !d.as_os_str().is_empty()) {
        c.current_dir(dir);
    }
    c.kill_on_drop(true);
    c
}

/// A blocking std command with no console window.
pub fn std_command(exe: &Path) -> std::process::Command {
    let mut c = std::process::Command::new(exe);
    c.creation_flags(CREATE_NO_WINDOW);
    if let Some(dir) = exe.parent().filter(|d| !d.as_os_str().is_empty()) {
        c.current_dir(dir);
    }
    c
}

/// Free bytes available to the caller on the volume holding `path`.
pub fn free_space(path: &Path) -> Option<u64> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let mut p = path.to_path_buf();
    while !p.exists() {
        p = p.parent()?.to_path_buf();
    }
    let wide: Vec<u16> = p.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
    let mut avail: u64 = 0;
    let ok = unsafe {
        GetDiskFreeSpaceExW(wide.as_ptr(), &mut avail, std::ptr::null_mut(), std::ptr::null_mut())
    };
    if ok == 0 {
        None
    } else {
        Some(avail)
    }
}

/// Suspend or resume every process in `root_pids` and all of their child/descendant
/// processes (`aji_encode.exe`, `trtexec.exe`, `vspipe.exe`, `ffmpeg.exe`) via
/// `NtSuspendProcess` / `NtResumeProcess` so GPU load drops to 0% immediately without
/// losing any encoded progress.
pub fn set_process_tree_suspended(root_pids: &[u32], suspend: bool) -> usize {
    if root_pids.is_empty() {
        return 0;
    }
    use std::collections::HashSet;
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };
    use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
    use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_SUSPEND_RESUME};

    let mut targets: HashSet<u32> = root_pids.iter().copied().filter(|&p| p > 0).collect();
    if targets.is_empty() {
        return 0;
    }

    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap != INVALID_HANDLE_VALUE && !snap.is_null() {
            let mut entries: Vec<(u32, u32)> = Vec::new();
            let mut pe: PROCESSENTRY32W = std::mem::zeroed();
            pe.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
            if Process32FirstW(snap, &mut pe) != 0 {
                loop {
                    entries.push((pe.th32ProcessID, pe.th32ParentProcessID));
                    if Process32NextW(snap, &mut pe) == 0 {
                        break;
                    }
                }
            }
            CloseHandle(snap);

            let mut changed = true;
            while changed {
                changed = false;
                for &(pid, ppid) in &entries {
                    if pid > 0 && targets.contains(&ppid) && targets.insert(pid) {
                        changed = true;
                    }
                }
            }
        }

        let ntdll_wide: Vec<u16> = std::ffi::OsStr::new("ntdll.dll")
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let ntdll = GetModuleHandleW(ntdll_wide.as_ptr());
        if ntdll.is_null() {
            return 0;
        }
        let fn_name: &[u8] = if suspend {
            b"NtSuspendProcess\0"
        } else {
            b"NtResumeProcess\0"
        };
        let Some(proc_addr) = GetProcAddress(ntdll, fn_name.as_ptr()) else {
            return 0;
        };
        let nt_fn: unsafe extern "system" fn(HANDLE) -> i32 = std::mem::transmute(proc_addr);

        let mut count = 0usize;
        for pid in targets {
            let h = OpenProcess(PROCESS_SUSPEND_RESUME, 0, pid);
            if !h.is_null() {
                if nt_fn(h) >= 0 {
                    count += 1;
                }
                CloseHandle(h);
            }
        }
        count
    }
}

/// Put the PC to sleep via `powrprof.dll::SetSuspendState(0, 0, 0)`.
pub fn system_sleep() -> Result<(), String> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
    unsafe {
        let wide: Vec<u16> = std::ffi::OsStr::new("powrprof.dll")
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let h = LoadLibraryW(wide.as_ptr());
        if h.is_null() {
            return Err("powrprof.dll unavailable".into());
        }
        let Some(addr) = GetProcAddress(h, b"SetSuspendState\0".as_ptr()) else {
            return Err("SetSuspendState unavailable".into());
        };
        let set_suspend: unsafe extern "system" fn(u8, u8, u8) -> u8 = std::mem::transmute(addr);
        let _ = set_suspend(0, 0, 0);
    }
    Ok(())
}

/// Initiate clean Windows shutdown in 5 seconds.
pub fn system_shutdown() -> Result<(), String> {
    std_command(Path::new("shutdown.exe"))
        .args(["/s", "/t", "5", "/c", "Anime Upscale Studio: queue finished"])
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("shutdown.exe: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::windows::io::AsRawHandle;

    #[test]
    fn job_object_terminates_only_our_process() {
        let mut ours = std_command(Path::new("ping.exe"))
            .args(["-n", "30", "127.0.0.1"])
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let mut foreign = std_command(Path::new("ping.exe"))
            .args(["-n", "30", "127.0.0.1"])
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();

        let job = KillJob::new().unwrap();
        job.assign_raw(ours.as_raw_handle()).unwrap();
        job.terminate();

        let st_ours = ours.wait().unwrap();
        assert!(!st_ours.success());
        // Unrelated process was NOT assigned to our Job Object and stays alive
        assert!(foreign.try_wait().unwrap().is_none());
        let _ = foreign.kill();
        let _ = foreign.wait();
    }

    #[test]
    fn suspend_and_resume_process_tree() {
        let mut child = std_command(Path::new("ping.exe"))
            .args(["-n", "30", "127.0.0.1"])
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let pid = child.id();
        assert!(set_process_tree_suspended(&[pid], true) >= 1);
        assert!(set_process_tree_suspended(&[pid], false) >= 1);
        let _ = child.kill();
        let _ = child.wait();
    }
}

/// Reap a blocking GPU utility before its caller drops the scratch directory.
pub fn cancellable_status(cmd: &mut std::process::Command, stop: &std::sync::atomic::AtomicBool) -> Result<std::process::ExitStatus, String> {
    use std::sync::atomic::Ordering;
    if stop.load(Ordering::SeqCst) { return Err("cancelled".into()); }
    let mut child = cmd.spawn().map_err(|e| e.to_string())?;
    loop {
        if stop.load(Ordering::SeqCst) {
            let _ = child.kill();
            child.wait().map_err(|e| e.to_string())?;
            return Err("cancelled".into());
        }
        if let Some(status) = child.try_wait().map_err(|e| e.to_string())? { return Ok(status); }
        std::thread::sleep(std::time::Duration::from_millis(75));
    }
}
