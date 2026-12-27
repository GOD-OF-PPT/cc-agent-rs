//! Cross-Platform Atomic Process Tree Guard & Crash-Recovery Orphan Reaper (`S-10` / `SR-07`).
//!
//! - **Unix (macOS / Linux)**: zero-`unsafe` process-group isolation (`process_group(0)` +
//!   `rustix::process::kill_process_group`), graceful `SIGTERM` -> `250 ms` -> `SIGKILL` reaping,
//!   `AtomicBool` concurrent idempotency, fail-closed kill on attach failure, and startup orphan
//!   PGID reaping under `~/.cc-agent-rs/pids/` with process start-timestamp verification.
//! - **Windows 11**: `windows-sys` Win32 Job Object (`CreateJobObjectW` +
//!   `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` + `AssignProcessToJobObject` + `TerminateJobObject` +
//!   `QueryInformationJobObject` zero-active-process drain so NTFS Worktree file locks are
//!   released before returning).

use serde::{Deserialize, Serialize};
#[cfg(unix)]
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

/// Default `SIGTERM` grace period before escalating to `SIGKILL` (`S-10` §一 #2, §三).
pub const DEFAULT_SIGTERM_GRACE: Duration = Duration::from_millis(250);

/// Structured error returned by `ProcessTreeGuard` operations (`S-10` §五).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GuardError {
    InvalidPid {
        pid: u32,
        detail: String,
    },
    NotIsolatedProcessGroup {
        pid: u32,
        child_pgid: u32,
        daemon_pgid: u32,
    },
    AlreadyAttached {
        existing_pid: u32,
        attempted_pid: u32,
    },
    AlreadyTerminated,
    OsError {
        op: &'static str,
        detail: String,
    },
}

impl std::fmt::Display for GuardError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidPid { pid, detail } => write!(f, "invalid process pid {pid}: {detail}"),
            Self::NotIsolatedProcessGroup {
                pid,
                child_pgid,
                daemon_pgid,
            } => write!(
                f,
                "child pid {pid} shares daemon process group {daemon_pgid} (pgid={child_pgid}); killed fail-closed"
            ),
            Self::AlreadyAttached {
                existing_pid,
                attempted_pid,
            } => write!(
                f,
                "guard already attached to pid {existing_pid}, refused pid {attempted_pid}"
            ),
            Self::AlreadyTerminated => {
                write!(f, "process tree guard was already terminated")
            }
            Self::OsError { op, detail } => write!(f, "OS process guard `{op}` failed: {detail}"),
        }
    }
}

impl std::error::Error for GuardError {}

/// Deep-module Seam for OS-level atomic process-tree custody (`docs/roadmap-rs.md` §2.3).
pub trait ProcessTreeGuard: Send + Sync {
    /// Binds a freshly spawned child PID to the atomic OS custody domain.
    /// If binding fails, implementations MUST immediately terminate the child (`S-10` §三).
    fn attach(&self, pid: u32) -> Result<(), GuardError>;

    /// Atomically terminates the entire child + grandchild process tree (`<= 300 ms`),
    /// idempotent across concurrent/repeated calls and treating already-exited trees as `Ok(())`.
    fn terminate_tree(&self) -> Result<(), GuardError>;
}

/// Configures a `std::process::Command` so its child launches in an isolated OS process group.
pub fn configure_std_command_process_group(cmd: &mut std::process::Command) {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        cmd.creation_flags(CREATE_NEW_PROCESS_GROUP);
    }
}

/// Configures a `tokio::process::Command` so its child launches in an isolated OS process group.
pub fn configure_tokio_command_process_group(cmd: &mut tokio::process::Command) {
    #[cfg(unix)]
    {
        cmd.process_group(0);
    }
    #[cfg(windows)]
    {
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        cmd.creation_flags(CREATE_NEW_PROCESS_GROUP);
    }
}

/// Persisted crash-recovery PGID record written under `~/.cc-agent-rs/pids/` (`S-10` §4.2).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrphanPgidRecord {
    pub pgid: u32,
    pub root_pid: u32,
    #[serde(default)]
    pub leader_start_sig: Option<String>,
    pub daemon_pid: u32,
    pub recorded_at_ms: i64,
}

/// Summary returned by `reap_orphan_process_groups` on daemon startup (`S-10` §4.2).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OrphanReapReport {
    pub reaped_pgids: Vec<u32>,
    pub stale_cleaned: usize,
    pub skipped_pid_reused: usize,
    pub corrupt_removed: usize,
}

/// Default Host PID tracking directory (`~/.cc-agent-rs/pids`).
pub fn default_daemon_pids_dir() -> PathBuf {
    #[cfg(windows)]
    let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME"));
    #[cfg(not(windows))]
    let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"));

    home.map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join(".cc-agent-rs")
        .join("pids")
}

// ---------------------------------------------------------------------------
// Unix Implementation (`macOS` / `Linux`, 100% safe Rust via `rustix`)
// ---------------------------------------------------------------------------

#[cfg(unix)]
mod unix_guard {
    use super::*;
    use rustix::io::Errno;
    use rustix::process::{
        Pid, Signal, getpgid, getpgrp, kill_process, kill_process_group, setpgid,
        test_kill_process, test_kill_process_group,
    };
    use std::time::{SystemTime, UNIX_EPOCH};

    fn now_epoch_ms() -> i64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0)
    }

    #[derive(Debug, Default)]
    struct AttachedUnixGroup {
        root_pid: u32,
        pgid: Option<Pid>,
        lease_file: Option<PathBuf>,
    }

    /// Unix `process_group(0)` + `killpg(SIGTERM -> 250 ms -> SIGKILL)` process-tree guard (`S-10`).
    pub struct UnixProcessGroupGuard {
        state: Mutex<AttachedUnixGroup>,
        terminated: AtomicBool,
        grace_period: Duration,
        pid_dir: Option<PathBuf>,
    }

    impl Default for UnixProcessGroupGuard {
        fn default() -> Self {
            Self::new()
        }
    }

    impl UnixProcessGroupGuard {
        pub fn new() -> Self {
            Self {
                state: Mutex::new(AttachedUnixGroup::default()),
                terminated: AtomicBool::new(false),
                grace_period: DEFAULT_SIGTERM_GRACE,
                pid_dir: None,
            }
        }

        pub fn with_pid_dir(pid_dir: PathBuf) -> Self {
            Self {
                state: Mutex::new(AttachedUnixGroup::default()),
                terminated: AtomicBool::new(false),
                grace_period: DEFAULT_SIGTERM_GRACE,
                pid_dir: Some(pid_dir),
            }
        }

        pub fn with_grace_period(mut self, grace: Duration) -> Self {
            self.grace_period = grace;
            self
        }

        pub fn attached_pgid(&self) -> Option<u32> {
            self.state
                .lock()
                .ok()
                .and_then(|s| s.pgid.map(|p| p.as_raw_nonzero().get() as u32))
        }

        pub fn is_terminated(&self) -> bool {
            self.terminated.load(Ordering::SeqCst)
        }
    }

    impl ProcessTreeGuard for UnixProcessGroupGuard {
        fn attach(&self, pid: u32) -> Result<(), GuardError> {
            if pid == std::process::id() {
                return Err(GuardError::InvalidPid {
                    pid,
                    detail: "refusing to attach guard to current daemon process".to_owned(),
                });
            }
            let target_pid = parse_safe_unix_pid(pid)?;

            // If a concurrent cancel already fired before attach completed, kill the child fail-closed.
            if self.terminated.load(Ordering::SeqCst) {
                kill_pid_fail_closed(target_pid);
                return Err(GuardError::AlreadyTerminated);
            }

            let mut state = self.state.lock().map_err(|_| GuardError::OsError {
                op: "mutex_lock",
                detail: "poisoned guard state lock".to_owned(),
            })?;

            if state.pgid.is_some() {
                let existing_pid = state.root_pid;
                kill_pid_fail_closed(target_pid);
                return Err(GuardError::AlreadyAttached {
                    existing_pid,
                    attempted_pid: pid,
                });
            }

            let daemon_pgid = getpgrp();
            let mut actual_pgid = match getpgid(Some(target_pid)) {
                Ok(pg) => pg,
                Err(err) => {
                    return Err(GuardError::InvalidPid {
                        pid,
                        detail: format!("getpgid failed: {err}"),
                    });
                }
            };

            // Never allow attaching a process still sharing the daemon's own process group
            // (which would risk signalling the daemon itself on `terminate_tree`).
            if actual_pgid == daemon_pgid {
                if setpgid(Some(target_pid), Some(target_pid)).is_ok() {
                    actual_pgid = target_pid;
                } else {
                    // Fail-closed (`S-10` §三 row 2): kill the un-isolated child immediately.
                    let _ = kill_process(target_pid, Signal::KILL);
                    return Err(GuardError::NotIsolatedProcessGroup {
                        pid,
                        child_pgid: actual_pgid.as_raw_nonzero().get() as u32,
                        daemon_pgid: daemon_pgid.as_raw_nonzero().get() as u32,
                    });
                }
            }

            if actual_pgid == Pid::INIT || actual_pgid == daemon_pgid {
                let _ = kill_process(target_pid, Signal::KILL);
                return Err(GuardError::NotIsolatedProcessGroup {
                    pid,
                    child_pgid: actual_pgid.as_raw_nonzero().get() as u32,
                    daemon_pgid: daemon_pgid.as_raw_nonzero().get() as u32,
                });
            }

            // Re-check `terminated` while holding state lock in case `terminate_tree` raced.
            if self.terminated.load(Ordering::SeqCst) {
                let _ = reap_unix_process_group(actual_pgid, self.grace_period);
                return Err(GuardError::AlreadyTerminated);
            }

            let pgid_u32 = actual_pgid.as_raw_nonzero().get() as u32;
            let lease_file = if let Some(ref dir) = self.pid_dir {
                write_pgid_lease_file(dir, pgid_u32, pid).ok()
            } else {
                None
            };

            state.root_pid = pid;
            state.pgid = Some(actual_pgid);
            state.lease_file = lease_file;
            Ok(())
        }

        fn terminate_tree(&self) -> Result<(), GuardError> {
            // Single-execution atomic idempotency across Desktop + iOS concurrent interrupts (`S-10` §4.2).
            if self.terminated.swap(true, Ordering::SeqCst) {
                return Ok(());
            }

            let (pgid, lease_file) = {
                let mut state = self.state.lock().map_err(|_| GuardError::OsError {
                    op: "mutex_lock",
                    detail: "poisoned guard state lock".to_owned(),
                })?;
                (state.pgid.take(), state.lease_file.take())
            };

            let result = if let Some(pg) = pgid {
                reap_unix_process_group(pg, self.grace_period)
            } else {
                Ok(())
            };

            if let Some(path) = lease_file {
                let _ = std::fs::remove_file(path);
            }
            result
        }
    }

    impl Drop for UnixProcessGroupGuard {
        fn drop(&mut self) {
            if !self.terminated.load(Ordering::SeqCst) {
                let _ = self.terminate_tree();
            }
        }
    }

    fn parse_safe_unix_pid(pid: u32) -> Result<Pid, GuardError> {
        if pid <= 1 {
            return Err(GuardError::InvalidPid {
                pid,
                detail: "refusing PID 0 or 1 (init/launchd protection)".to_owned(),
            });
        }
        let raw = i32::try_from(pid).map_err(|_| GuardError::InvalidPid {
            pid,
            detail: "PID overflows signed 32-bit pid_t".to_owned(),
        })?;
        Pid::from_raw(raw).ok_or_else(|| GuardError::InvalidPid {
            pid,
            detail: "invalid non-positive pid_t".to_owned(),
        })
    }

    fn kill_pid_fail_closed(target_pid: Pid) {
        let daemon_pgid = getpgrp();
        if let Ok(pg) = getpgid(Some(target_pid))
            && pg != daemon_pgid
            && pg != Pid::INIT
        {
            let _ = kill_process_group(pg, Signal::KILL);
        }
        let _ = kill_process(target_pid, Signal::KILL);
    }

    pub(super) fn reap_unix_process_group(
        pgid: Pid,
        grace_period: Duration,
    ) -> Result<(), GuardError> {
        let daemon_pgid = getpgrp();
        if pgid == Pid::INIT || pgid == daemon_pgid {
            return Err(GuardError::NotIsolatedProcessGroup {
                pid: pgid.as_raw_nonzero().get() as u32,
                child_pgid: pgid.as_raw_nonzero().get() as u32,
                daemon_pgid: daemon_pgid.as_raw_nonzero().get() as u32,
            });
        }

        // Step 1: Graceful SIGTERM to entire process group `-pgid`
        match kill_process_group(pgid, Signal::TERM) {
            Ok(()) => {}
            Err(Errno::SRCH) => return Ok(()),
            Err(err) => {
                // Best-effort SIGKILL escalation before surfacing error
                let _ = kill_process_group(pgid, Signal::KILL);
                return Err(GuardError::OsError {
                    op: "killpg(SIGTERM)",
                    detail: err.to_string(),
                });
            }
        }

        // Step 2: Poll for exit up to `grace_period` (`250 ms` default).
        let pgid_u32 = pgid.as_raw_nonzero().get() as u32;
        let deadline = Instant::now() + grace_period;
        while Instant::now() < deadline {
            if matches!(test_kill_process_group(pgid), Err(Errno::SRCH)) {
                return Ok(());
            }
            if !has_live_non_zombie_in_pgid(pgid_u32) {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(10));
        }

        // Step 3: Escalate to unconditional SIGKILL for stubborn grandchildren
        match kill_process_group(pgid, Signal::KILL) {
            Ok(()) | Err(Errno::SRCH) => {}
            Err(err) => {
                return Err(GuardError::OsError {
                    op: "killpg(SIGKILL)",
                    detail: err.to_string(),
                });
            }
        }

        // Step 4: Brief settle wait (`<= 40 ms`) so kernel closes all grandchild FDs before returning.
        let settle_deadline = Instant::now() + Duration::from_millis(40);
        while Instant::now() < settle_deadline {
            if matches!(test_kill_process_group(pgid), Err(Errno::SRCH)) {
                return Ok(());
            }
            if !has_live_non_zombie_in_pgid(pgid_u32) {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(5));
        }

        Ok(())
    }

    /// Queries the kernel process start signature (`LC_ALL=C ps -ww -o lstart= -p <pid>`) to
    /// protect crash-recovery reaping against post-reboot PID reuse (`S-10` §4.2).
    pub fn query_process_start_signature(pid: u32) -> Option<String> {
        let out = std::process::Command::new("ps")
            .args(["-ww", "-o", "lstart=", "-p", &pid.to_string()])
            .env("LC_ALL", "C")
            .stdin(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .output()
            .ok()?;
        if !out.status.success() {
            return None;
        }
        let sig = String::from_utf8_lossy(&out.stdout).trim().to_owned();
        if sig.is_empty() { None } else { Some(sig) }
    }

    fn has_live_non_zombie_in_pgid(pgid: u32) -> bool {
        let kernel_fallback = || {
            Pid::from_raw(pgid as i32).is_some_and(|p| test_kill_process_group(p).is_ok())
        };
        let Ok(out) = std::process::Command::new("ps")
            .args(["-axo", "pgid=,stat="])
            .env("LC_ALL", "C")
            .stdin(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .output()
        else {
            return kernel_fallback();
        };
        if !out.status.success() {
            return kernel_fallback();
        }
        let stdout = String::from_utf8_lossy(&out.stdout);
        for line in stdout.lines() {
            let mut cols = line.split_whitespace();
            let Some(row_pgid) = cols.next().and_then(|s| s.parse::<u32>().ok()) else {
                continue;
            };
            let Some(stat) = cols.next() else {
                continue;
            };
            if row_pgid == pgid && !stat.starts_with('Z') {
                return true;
            }
        }
        false
    }

    fn has_reparented_orphans_in_pgid(pgid: u32) -> bool {
        let Ok(out) = std::process::Command::new("ps")
            .args(["-axo", "pid=,pgid=,ppid=,stat="])
            .env("LC_ALL", "C")
            .stdin(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .output()
        else {
            return false;
        };
        if !out.status.success() {
            return false;
        }
        let stdout = String::from_utf8_lossy(&out.stdout);
        let mut members: Vec<(u32, u32)> = Vec::new();
        for line in stdout.lines() {
            let mut cols = line.split_whitespace();
            let Some(row_pid) = cols.next().and_then(|s| s.parse::<u32>().ok()) else {
                continue;
            };
            let Some(row_pgid) = cols.next().and_then(|s| s.parse::<u32>().ok()) else {
                continue;
            };
            let Some(row_ppid) = cols.next().and_then(|s| s.parse::<u32>().ok()) else {
                continue;
            };
            let Some(stat) = cols.next() else {
                continue;
            };
            if row_pgid == pgid && !stat.starts_with('Z') {
                members.push((row_pid, row_ppid));
            }
        }
        if members.is_empty() {
            return false;
        }
        // In a multi-level orphan subtree where leader P1 exited leaving P2(ppid=1) -> P3(ppid=P2),
        // every surviving member is either reparented to init (ppid == 1) or parented by another
        // member inside the same orphaned process group.
        let member_pids: HashSet<u32> = members.iter().map(|(pid, _)| *pid).collect();
        members
            .iter()
            .all(|(_, ppid)| *ppid == 1 || member_pids.contains(ppid))
    }

    fn write_pgid_lease_file(
        pid_dir: &Path,
        pgid: u32,
        root_pid: u32,
    ) -> std::io::Result<PathBuf> {
        std::fs::create_dir_all(pid_dir)?;
        let record = OrphanPgidRecord {
            pgid,
            root_pid,
            leader_start_sig: query_process_start_signature(pgid),
            daemon_pid: std::process::id(),
            recorded_at_ms: now_epoch_ms(),
        };
        let path = pid_dir.join(format!("pgid-{pgid}.json"));
        let json = serde_json::to_vec_pretty(&record)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        std::fs::write(&path, json)?;
        Ok(path)
    }

    /// Returns whether a single Unix PID is currently alive (non-zombie).
    pub fn is_pid_alive(pid: u32) -> bool {
        let Ok(target) = parse_safe_unix_pid(pid) else {
            return false;
        };
        if test_kill_process(target).is_err() {
            return false;
        }
        // Distinguish live process from un-waited zombie
        if let Ok(out) = std::process::Command::new("ps")
            .args(["-o", "stat=", "-p", &pid.to_string()])
            .stdin(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .output()
            && out.status.success()
        {
            let stat = String::from_utf8_lossy(&out.stdout).trim().to_owned();
            return !stat.is_empty() && !stat.starts_with('Z');
        }
        true
    }

    /// Scans `pid_dir` on `cc-daemon` startup and reaps genuine orphan process groups whose
    /// kernel start timestamp matches the persisted lease record (`S-10` §4.2 row 2).
    pub fn reap_orphan_process_groups(pid_dir: &Path) -> Result<OrphanReapReport, GuardError> {
        let mut report = OrphanReapReport::default();
        if !pid_dir.exists() {
            return Ok(report);
        }

        let entries = std::fs::read_dir(pid_dir).map_err(|e| GuardError::OsError {
            op: "read_dir(pids)",
            detail: e.to_string(),
        })?;
        let daemon_pgid = getpgrp().as_raw_nonzero().get() as u32;

        for entry in entries.flatten() {
            let path = entry.path();
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if !name.starts_with("pgid-") || !name.ends_with(".json") {
                continue;
            }

            let Ok(bytes) = std::fs::read(&path) else {
                let _ = std::fs::remove_file(&path);
                report.corrupt_removed += 1;
                continue;
            };
            let Ok(record) = serde_json::from_slice::<OrphanPgidRecord>(&bytes) else {
                let _ = std::fs::remove_file(&path);
                report.corrupt_removed += 1;
                continue;
            };

            if record.pgid <= 1 || record.pgid == daemon_pgid {
                let _ = std::fs::remove_file(&path);
                report.stale_cleaned += 1;
                continue;
            }

            let Ok(pgid) = parse_safe_unix_pid(record.pgid) else {
                let _ = std::fs::remove_file(&path);
                report.stale_cleaned += 1;
                continue;
            };

            if matches!(test_kill_process_group(pgid), Err(Errno::SRCH))
                || !has_live_non_zombie_in_pgid(record.pgid)
            {
                let _ = std::fs::remove_file(&path);
                report.stale_cleaned += 1;
                continue;
            }

            // Verify start timestamp to avoid killing unrelated recycled PIDs after reboot
            match (
                record.leader_start_sig.as_deref(),
                query_process_start_signature(record.pgid).as_deref(),
            ) {
                (Some(expected), Some(actual)) if expected == actual => {
                    let _ = reap_unix_process_group(pgid, DEFAULT_SIGTERM_GRACE);
                    let _ = std::fs::remove_file(&path);
                    report.reaped_pgids.push(record.pgid);
                }
                (Some(_expected), Some(_different)) => {
                    // Leader PID was recycled by OS — do NOT touch it!
                    let _ = std::fs::remove_file(&path);
                    report.skipped_pid_reused += 1;
                }
                (_, None) => {
                    // Leader exited while grandchildren stayed alive in `-pgid`; reap only if reparented to init (ppid=1)
                    if has_reparented_orphans_in_pgid(record.pgid) {
                        let _ = reap_unix_process_group(pgid, DEFAULT_SIGTERM_GRACE);
                        report.reaped_pgids.push(record.pgid);
                    } else {
                        report.skipped_pid_reused += 1;
                    }
                    let _ = std::fs::remove_file(&path);
                }
                (None, Some(_)) => {
                    // No start signature was recorded — conservatively avoid blind kill on recycled PID
                    let _ = std::fs::remove_file(&path);
                    report.skipped_pid_reused += 1;
                }
            }
        }

        Ok(report)
    }
}

#[cfg(unix)]
pub use unix_guard::{
    UnixProcessGroupGuard, is_pid_alive, query_process_start_signature, reap_orphan_process_groups,
};

// ---------------------------------------------------------------------------
// Windows 11 Implementation (`windows-sys` Job Object with KILL_ON_JOB_CLOSE)
// ---------------------------------------------------------------------------

#[cfg(windows)]
#[allow(unsafe_code)]
mod win32_job {
    use super::*;
    use std::ffi::c_void;
    use std::mem::size_of;
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::Storage::FileSystem::SYNCHRONIZE;
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        JOBOBJECT_BASIC_ACCOUNTING_INFORMATION, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
        JobObjectBasicAccountingInformation, JobObjectExtendedLimitInformation,
        QueryInformationJobObject, SetInformationJobObject, TerminateJobObject,
    };
    use windows_sys::Win32::System::Threading::{
        GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SET_QUOTA,
        PROCESS_TERMINATE, TerminateProcess, WaitForSingleObject,
    };

    const STILL_ACTIVE_CODE: u32 = 259;

    struct OwnedJobHandle(HANDLE);

    // SAFETY: Win32 Job Object handles are kernel-synchronized and safe to access/close from any thread.
    unsafe impl Send for OwnedJobHandle {}
    // SAFETY: Access to `OwnedJobHandle` is serialized through `Win32JobObjectGuard`'s internal synchronization.
    unsafe impl Sync for OwnedJobHandle {}

    impl Drop for OwnedJobHandle {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: `self.0` is an exclusively owned valid Job Object handle created by `CreateJobObjectW`.
                unsafe {
                    let _ = CloseHandle(self.0);
                }
                self.0 = null_mut();
            }
        }
    }

    /// Windows 11 Win32 Job Object process-tree guard (`S-10` / `SR-07`).
    ///
    /// Configures `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` so even a hard daemon crash (`SIGKILL` /
    /// power loss) atomically kills every assigned child and grandchild process.
    pub struct Win32JobObjectGuard {
        job: Mutex<Option<OwnedJobHandle>>,
        terminated: AtomicBool,
    }

    impl Win32JobObjectGuard {
        pub fn new() -> Result<Self, GuardError> {
            // SAFETY: Passing null security attributes and null name creates an anonymous Job Object.
            let handle = unsafe { CreateJobObjectW(null(), null()) };
            if handle.is_null() {
                return Err(GuardError::OsError {
                    op: "CreateJobObjectW",
                    detail: std::io::Error::last_os_error().to_string(),
                });
            }
            let owned = OwnedJobHandle(handle);

            // SAFETY: Zero-initialized POD Win32 `JOBOBJECT_EXTENDED_LIMIT_INFORMATION` struct is valid.
            let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { std::mem::zeroed() };
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;

            // SAFETY: `owned.0` is a live Job Object handle and `info` is a properly sized stack struct.
            let ok = unsafe {
                SetInformationJobObject(
                    owned.0,
                    JobObjectExtendedLimitInformation,
                    (&info as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast::<c_void>(),
                    size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
                )
            };
            if ok == 0 {
                return Err(GuardError::OsError {
                    op: "SetInformationJobObject(KILL_ON_JOB_CLOSE)",
                    detail: std::io::Error::last_os_error().to_string(),
                });
            }

            Ok(Self {
                job: Mutex::new(Some(owned)),
                terminated: AtomicBool::new(false),
            })
        }

        pub fn is_terminated(&self) -> bool {
            self.terminated.load(Ordering::SeqCst)
        }
    }

    impl ProcessTreeGuard for Win32JobObjectGuard {
        fn attach(&self, pid: u32) -> Result<(), GuardError> {
            if pid == std::process::id() {
                return Err(GuardError::InvalidPid {
                    pid,
                    detail: "refusing to attach guard to current daemon process".to_owned(),
                });
            }
            if pid <= 4 {
                return Err(GuardError::InvalidPid {
                    pid,
                    detail: "refusing Windows System/Idle PID <= 4".to_owned(),
                });
            }

            let access = PROCESS_SET_QUOTA
                | PROCESS_TERMINATE
                | PROCESS_QUERY_LIMITED_INFORMATION
                | SYNCHRONIZE;
            // SAFETY: `OpenProcess` takes integer rights/flags/PID and returns a new owned handle or null.
            let proc_handle = unsafe { OpenProcess(access, 0, pid) };
            if proc_handle.is_null() {
                return Err(GuardError::InvalidPid {
                    pid,
                    detail: format!("OpenProcess failed: {}", std::io::Error::last_os_error()),
                });
            }

            if self.terminated.load(Ordering::SeqCst) {
                terminate_and_close_process(proc_handle);
                return Err(GuardError::AlreadyTerminated);
            }

            let job_guard = self.job.lock().map_err(|_| {
                terminate_and_close_process(proc_handle);
                GuardError::OsError {
                    op: "mutex_lock",
                    detail: "poisoned job mutex".to_owned(),
                }
            })?;

            let Some(ref job) = *job_guard else {
                terminate_and_close_process(proc_handle);
                return Err(GuardError::AlreadyTerminated);
            };

            // SAFETY: Both `job.0` and `proc_handle` are valid live Win32 handles.
            let assigned = unsafe { AssignProcessToJobObject(job.0, proc_handle) };
            if assigned == 0 {
                let err = std::io::Error::last_os_error().to_string();
                // Fail-closed (`S-10` §三 row 2): never leave an unattached child running.
                terminate_and_close_process(proc_handle);
                return Err(GuardError::OsError {
                    op: "AssignProcessToJobObject",
                    detail: err,
                });
            }

            // SAFETY: `proc_handle` is no longer needed once assigned to the Job Object.
            unsafe {
                let _ = CloseHandle(proc_handle);
            }
            Ok(())
        }

        fn terminate_tree(&self) -> Result<(), GuardError> {
            if self.terminated.swap(true, Ordering::SeqCst) {
                return Ok(());
            }

            let mut job_guard = self.job.lock().map_err(|_| GuardError::OsError {
                op: "mutex_lock",
                detail: "poisoned job mutex".to_owned(),
            })?;
            let Some(job) = job_guard.take() else {
                return Ok(());
            };

            // SAFETY: `job.0` is an exclusively owned valid Job Object handle.
            let terminated = unsafe { TerminateJobObject(job.0, 1) };
            if terminated == 0 {
                let err = std::io::Error::last_os_error().to_string();
                drop(job);
                return Err(GuardError::OsError {
                    op: "TerminateJobObject",
                    detail: err,
                });
            }

            // Drain until kernel reports `ActiveProcesses == 0` so NTFS Worktree file handles
            // are guaranteed closed before `terminate_tree` returns (`S-10` §一 #2, `SR-07`).
            let deadline = Instant::now() + DEFAULT_SIGTERM_GRACE;
            while Instant::now() < deadline {
                // SAFETY: Zero-initialized POD Win32 `JOBOBJECT_BASIC_ACCOUNTING_INFORMATION` struct is valid.
                let mut acct: JOBOBJECT_BASIC_ACCOUNTING_INFORMATION =
                    unsafe { std::mem::zeroed() };
                // SAFETY: `job.0` is live and `acct` matches `JobObjectBasicAccountingInformation`.
                let ok = unsafe {
                    QueryInformationJobObject(
                        job.0,
                        JobObjectBasicAccountingInformation,
                        (&mut acct as *mut JOBOBJECT_BASIC_ACCOUNTING_INFORMATION)
                            .cast::<c_void>(),
                        size_of::<JOBOBJECT_BASIC_ACCOUNTING_INFORMATION>() as u32,
                        null_mut(),
                    )
                };
                if ok == 0 || acct.ActiveProcesses == 0 {
                    break;
                }
                std::thread::sleep(Duration::from_millis(5));
            }

            drop(job);
            Ok(())
        }
    }

    fn terminate_and_close_process(proc_handle: HANDLE) {
        // SAFETY: `proc_handle` was opened with `PROCESS_TERMINATE | SYNCHRONIZE` and is exclusively owned here.
        unsafe {
            let _ = TerminateProcess(proc_handle, 1);
            let _ = WaitForSingleObject(proc_handle, 250);
            let _ = CloseHandle(proc_handle);
        }
    }

    /// Returns whether a Windows PID is currently alive (`STILL_ACTIVE`).
    pub fn is_pid_alive(pid: u32) -> bool {
        if pid <= 4 {
            return false;
        }
        // SAFETY: Opens read-only query handle to inspect exit code, then immediately closes it.
        let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
        if handle.is_null() {
            return false;
        }
        let mut code: u32 = 0;
        // SAFETY: `handle` is live and `code` is a valid out pointer.
        let ok = unsafe { GetExitCodeProcess(handle, &mut code) };
        // SAFETY: `handle` is owned here and closed exactly once.
        unsafe {
            let _ = CloseHandle(handle);
        }
        ok != 0 && code == STILL_ACTIVE_CODE
    }

    /// No-op on Windows because kernel `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` automatically
    /// terminates all assigned descendants when the daemon process exits or crashes.
    pub fn reap_orphan_process_groups(_pid_dir: &Path) -> Result<OrphanReapReport, GuardError> {
        Ok(OrphanReapReport::default())
    }
}

#[cfg(windows)]
pub use win32_job::{Win32JobObjectGuard, is_pid_alive, reap_orphan_process_groups};

// ---------------------------------------------------------------------------
// Cross-platform Factory Alias & Deterministic Fake (`CS-08`)
// ---------------------------------------------------------------------------

#[cfg(unix)]
pub type NativeProcessTreeGuard = UnixProcessGroupGuard;

#[cfg(windows)]
pub type NativeProcessTreeGuard = Win32JobObjectGuard;

/// Creates the platform-native `ProcessTreeGuard` (`UnixProcessGroupGuard` or `Win32JobObjectGuard`).
pub fn create_native_process_tree_guard(
    pid_dir: Option<PathBuf>,
) -> Result<Box<dyn ProcessTreeGuard>, GuardError> {
    #[cfg(unix)]
    {
        Ok(Box::new(match pid_dir {
            Some(dir) => UnixProcessGroupGuard::with_pid_dir(dir),
            None => UnixProcessGroupGuard::new(),
        }))
    }
    #[cfg(windows)]
    {
        let _ = pid_dir;
        Ok(Box::new(Win32JobObjectGuard::new()?))
    }
}

/// Deterministic in-memory fake `ProcessTreeGuard` for seam unit testing (`CS-08`).
pub struct FakeProcessTreeGuard {
    attached_pids: Mutex<Vec<u32>>,
    terminated: AtomicBool,
    terminate_calls: AtomicUsize,
    effective_reaps: AtomicUsize,
    fail_attach: Option<GuardError>,
}

impl Default for FakeProcessTreeGuard {
    fn default() -> Self {
        Self::new()
    }
}

impl FakeProcessTreeGuard {
    pub fn new() -> Self {
        Self {
            attached_pids: Mutex::new(Vec::new()),
            terminated: AtomicBool::new(false),
            terminate_calls: AtomicUsize::new(0),
            effective_reaps: AtomicUsize::new(0),
            fail_attach: None,
        }
    }

    pub fn failing_attach(err: GuardError) -> Self {
        Self {
            fail_attach: Some(err),
            ..Self::new()
        }
    }

    pub fn attached_pids(&self) -> Vec<u32> {
        self.attached_pids
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default()
    }

    pub fn terminate_call_count(&self) -> usize {
        self.terminate_calls.load(Ordering::SeqCst)
    }

    pub fn effective_reap_count(&self) -> usize {
        self.effective_reaps.load(Ordering::SeqCst)
    }

    pub fn is_terminated(&self) -> bool {
        self.terminated.load(Ordering::SeqCst)
    }
}

impl ProcessTreeGuard for FakeProcessTreeGuard {
    fn attach(&self, pid: u32) -> Result<(), GuardError> {
        if let Some(ref err) = self.fail_attach {
            return Err(err.clone());
        }
        if self.terminated.load(Ordering::SeqCst) {
            return Err(GuardError::AlreadyTerminated);
        }
        if let Ok(mut g) = self.attached_pids.lock() {
            g.push(pid);
        }
        Ok(())
    }

    fn terminate_tree(&self) -> Result<(), GuardError> {
        self.terminate_calls.fetch_add(1, Ordering::SeqCst);
        if !self.terminated.swap(true, Ordering::SeqCst) {
            self.effective_reaps.fetch_add(1, Ordering::SeqCst);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fake_process_tree_guard_enforces_atomic_idempotent_termination() {
        let fake = FakeProcessTreeGuard::new();
        fake.attach(4242).expect("attach fake pid");
        assert_eq!(fake.attached_pids(), vec![4242]);

        fake.terminate_tree().expect("first terminate");
        fake.terminate_tree().expect("second idempotent terminate");

        assert!(fake.is_terminated());
        assert_eq!(fake.terminate_call_count(), 2);
        assert_eq!(fake.effective_reap_count(), 1);
        assert_eq!(fake.attach(9999), Err(GuardError::AlreadyTerminated));
    }
}
