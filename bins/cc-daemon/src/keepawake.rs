//! Edge-Triggered Host Idle-Sleep Inhibition (`KeepAwakeLease` · `S-10` / `GAS-04`).
//!
//! Maintains an atomic `0 <-> N` active-running-task reference count:
//! - On the `0 -> 1` edge: acquires a platform idle-sleep inhibition assertion via `keepawake`
//!   (macOS `IOPMAssertionCreateWithName`, Windows 11 `SetThreadExecutionState` on a thread-affine
//!   holder, Linux D-Bus `Inhibit`).
//! - On `1 -> N` edges: reuses the existing OS sleep-inhibition handle with zero redundant OS calls.
//! - On `1 -> 0` edge or process/coordinator drop: immediately releases the OS sleep lock.
//! - On headless / containerized hosts without power management interfaces: logs a warning and
//!   degrades gracefully without failing or blocking task execution (`S-10` §三 row 5).

#[cfg(test)]
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc};

/// Opaque OS sleep-inhibition assertion handle released on `Drop`.
pub trait KeepAwakeHandle: Send + Sync {}

/// Deep-module Seam abstracting OS sleep inhibition for deterministic tests (`CS-08`).
pub trait KeepAwakeDriver: Send + Sync {
    fn acquire_idle_inhibition(&self) -> Result<Box<dyn KeepAwakeHandle>, String>;
}

struct ThreadAffineKeepAwakeHandle {
    release_tx: Mutex<Option<mpsc::Sender<()>>>,
    worker: Mutex<Option<std::thread::JoinHandle<()>>>,
}

impl KeepAwakeHandle for ThreadAffineKeepAwakeHandle {}

impl Drop for ThreadAffineKeepAwakeHandle {
    fn drop(&mut self) {
        if let Ok(mut tx_slot) = self.release_tx.lock()
            && let Some(tx) = tx_slot.take()
        {
            let _ = tx.send(());
        }
        if let Ok(mut join_slot) = self.worker.lock()
            && let Some(handle) = join_slot.take()
        {
            let _ = handle.join();
        }
    }
}

/// Production driver backed by the pure-Rust `keepawake` crate.
///
/// Runs creation and `Drop` on the same dedicated helper thread so Win32 `SetThreadExecutionState`
/// always clears the exact thread that acquired `ES_SYSTEM_REQUIRED`.
pub struct SystemKeepAwakeDriver;

impl KeepAwakeDriver for SystemKeepAwakeDriver {
    fn acquire_idle_inhibition(&self) -> Result<Box<dyn KeepAwakeHandle>, String> {
        let (ready_tx, ready_rx) = mpsc::sync_channel::<Result<(), String>>(1);
        let (release_tx, release_rx) = mpsc::channel::<()>();

        let worker = std::thread::Builder::new()
            .name("cc-keepawake".to_owned())
            .spawn(move || {
                let guard = keepawake::Builder::default()
                    .idle(true)
                    .display(false)
                    .sleep(false)
                    .reason("CC-AGENT-RS active task running")
                    .app_name("cc-daemon")
                    .app_reverse_domain("com.ccagent.rs.daemon")
                    .create();

                match guard {
                    Ok(awake_handle) => {
                        let _ = ready_tx.send(Ok(()));
                        let _ = release_rx.recv();
                        drop(awake_handle);
                    }
                    Err(err) => {
                        let _ = ready_tx.send(Err(err.to_string()));
                    }
                }
            })
            .map_err(|e| format!("spawn keepawake holder thread: {e}"))?;

        match ready_rx.recv() {
            Ok(Ok(())) => Ok(Box::new(ThreadAffineKeepAwakeHandle {
                release_tx: Mutex::new(Some(release_tx)),
                worker: Mutex::new(Some(worker)),
            })),
            Ok(Err(err)) => {
                let _ = worker.join();
                Err(err)
            }
            Err(_) => {
                let _ = worker.join();
                Err("keepawake holder thread exited unexpectedly".to_owned())
            }
        }
    }
}

#[derive(Default)]
struct LeaseCoordinatorState {
    active_tasks: usize,
    active_handle: Option<Box<dyn KeepAwakeHandle>>,
    last_warning: Option<String>,
}

/// Reference-counted edge-triggered sleep-inhibition coordinator owned by `cc-daemon`.
pub struct KeepAwakeCoordinator {
    driver: Arc<dyn KeepAwakeDriver>,
    state: Mutex<LeaseCoordinatorState>,
}

impl KeepAwakeCoordinator {
    pub fn system_default() -> Arc<Self> {
        Self::with_driver(Arc::new(SystemKeepAwakeDriver))
    }

    pub fn with_driver(driver: Arc<dyn KeepAwakeDriver>) -> Arc<Self> {
        Arc::new(Self {
            driver,
            state: Mutex::new(LeaseCoordinatorState::default()),
        })
    }

    /// Acquires an RAII `KeepAwakeLease` for one active `Running` task (`0 -> 1` acquires OS lock).
    #[allow(dead_code)] // Consumed by live TaskSupervisorActor turns starting in S-11
    pub fn acquire_lease(self: &Arc<Self>) -> KeepAwakeLease {
        if let Ok(mut guard) = self.state.lock() {
            let prev = guard.active_tasks;
            guard.active_tasks = prev.saturating_add(1);
            if prev == 0 && guard.active_handle.is_none() {
                match self.driver.acquire_idle_inhibition() {
                    Ok(handle) => {
                        guard.active_handle = Some(handle);
                        guard.last_warning = None;
                    }
                    Err(err) => {
                        // Headless / container hosts degrade gracefully (`S-10` §三 row 5)
                        let msg = format!(
                            "cc-daemon warn: keepawake unavailable on this host ({err}); continuing without idle-sleep inhibition"
                        );
                        eprintln!("{msg}");
                        guard.last_warning = Some(msg);
                    }
                }
            }
        }

        KeepAwakeLease {
            coordinator: Arc::clone(self),
            released: false,
        }
    }

    fn release_one(&self) {
        if let Ok(mut guard) = self.state.lock() {
            if guard.active_tasks == 0 {
                return;
            }
            guard.active_tasks -= 1;
            if guard.active_tasks == 0 {
                // Drop OS sleep-inhibition handle immediately on `1 -> 0` edge
                guard.active_handle = None;
            }
        }
    }

    pub fn active_task_count(&self) -> usize {
        self.state.lock().map(|g| g.active_tasks).unwrap_or(0)
    }

    #[allow(dead_code)] // Consumed by daemon telemetry & unit tests
    pub fn is_holding_os_assertion(&self) -> bool {
        self.state
            .lock()
            .map(|g| g.active_handle.is_some())
            .unwrap_or(false)
    }

    #[allow(dead_code)] // Consumed by daemon diagnostics & unit tests
    pub fn last_warning(&self) -> Option<String> {
        self.state.lock().ok().and_then(|g| g.last_warning.clone())
    }
}

/// RAII lease bound to a single `Running` task; releasing the final lease frees the OS sleep lock.
#[allow(dead_code)] // Consumed by live TaskSupervisorActor turns starting in S-11
pub struct KeepAwakeLease {
    coordinator: Arc<KeepAwakeCoordinator>,
    released: bool,
}

impl KeepAwakeLease {
    /// Explicitly releases this task's lease before `Drop` (idempotent).
    #[allow(dead_code)]
    pub fn release(mut self) {
        if !self.released {
            self.released = true;
            self.coordinator.release_one();
        }
    }
}

impl Drop for KeepAwakeLease {
    fn drop(&mut self) {
        if !self.released {
            self.released = true;
            self.coordinator.release_one();
        }
    }
}

/// Deterministic in-memory fake driver for testing `0 <-> N` edge behavior and headless fallback.
#[cfg(test)]
pub(crate) struct FakeKeepAwakeDriver {
    acquires: Arc<AtomicUsize>,
    releases: Arc<AtomicUsize>,
    fail_with: Option<String>,
}

#[cfg(test)]
struct FakeHandle {
    releases: Arc<AtomicUsize>,
}

#[cfg(test)]
impl KeepAwakeHandle for FakeHandle {}

#[cfg(test)]
impl Drop for FakeHandle {
    fn drop(&mut self) {
        self.releases.fetch_add(1, Ordering::SeqCst);
    }
}

#[cfg(test)]
impl FakeKeepAwakeDriver {
    pub fn succeeding() -> Arc<Self> {
        Arc::new(Self {
            acquires: Arc::new(AtomicUsize::new(0)),
            releases: Arc::new(AtomicUsize::new(0)),
            fail_with: None,
        })
    }

    pub fn failing(reason: impl Into<String>) -> Arc<Self> {
        Arc::new(Self {
            acquires: Arc::new(AtomicUsize::new(0)),
            releases: Arc::new(AtomicUsize::new(0)),
            fail_with: Some(reason.into()),
        })
    }

    pub fn acquire_count(&self) -> usize {
        self.acquires.load(Ordering::SeqCst)
    }

    pub fn release_count(&self) -> usize {
        self.releases.load(Ordering::SeqCst)
    }
}

#[cfg(test)]
impl KeepAwakeDriver for FakeKeepAwakeDriver {
    fn acquire_idle_inhibition(&self) -> Result<Box<dyn KeepAwakeHandle>, String> {
        self.acquires.fetch_add(1, Ordering::SeqCst);
        if let Some(ref msg) = self.fail_with {
            return Err(msg.clone());
        }
        Ok(Box::new(FakeHandle {
            releases: Arc::clone(&self.releases),
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keepawake_edge_triggered_0_to_n_and_back_to_0() {
        let driver = FakeKeepAwakeDriver::succeeding();
        let coord = KeepAwakeCoordinator::with_driver(Arc::clone(&driver) as Arc<dyn KeepAwakeDriver>);

        assert_eq!(coord.active_task_count(), 0);
        assert!(!coord.is_holding_os_assertion());

        // 0 -> 1 acquires OS handle once
        let lease1 = coord.acquire_lease();
        assert_eq!(coord.active_task_count(), 1);
        assert!(coord.is_holding_os_assertion());
        assert_eq!(driver.acquire_count(), 1);
        assert_eq!(driver.release_count(), 0);

        // 1 -> 2 reuses existing handle (no redundant acquire)
        let lease2 = coord.acquire_lease();
        assert_eq!(coord.active_task_count(), 2);
        assert_eq!(driver.acquire_count(), 1);
        assert_eq!(driver.release_count(), 0);

        // 2 -> 1 keeps handle active
        lease1.release();
        assert_eq!(coord.active_task_count(), 1);
        assert!(coord.is_holding_os_assertion());
        assert_eq!(driver.release_count(), 0);

        // 1 -> 0 drops OS handle immediately
        drop(lease2);
        assert_eq!(coord.active_task_count(), 0);
        assert!(!coord.is_holding_os_assertion());
        assert_eq!(driver.release_count(), 1);

        // Re-entering 0 -> 1 acquires a fresh handle cleanly
        let lease3 = coord.acquire_lease();
        assert_eq!(driver.acquire_count(), 2);
        drop(lease3);
        assert_eq!(driver.release_count(), 2);
    }

    #[test]
    fn keepawake_degrades_gracefully_with_warning_on_headless_hosts() {
        let driver = FakeKeepAwakeDriver::failing("no display or D-Bus power interface");
        let coord = KeepAwakeCoordinator::with_driver(Arc::clone(&driver) as Arc<dyn KeepAwakeDriver>);

        let lease = coord.acquire_lease();
        assert_eq!(coord.active_task_count(), 1);
        assert!(!coord.is_holding_os_assertion());
        let warn = coord.last_warning().expect("expected degraded warning");
        assert!(warn.contains("no display or D-Bus power interface"));
        drop(lease);
        assert_eq!(coord.active_task_count(), 0);
    }
}
