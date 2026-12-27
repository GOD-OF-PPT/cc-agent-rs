//! Dual-Platform Zero-Deadlock `portable-pty` Split-Thread Emergency Terminal Engine (`S-15` / `SR-10`).
//!
//! Architecture guarantees (`S-15` §一, §四, §六):
//! - **Zero ConPTY / UNIX PTY deadlocks**: strictly separates a dedicated blocking reader OS thread,
//!   a non-blocking bounded writer channel + OS thread, an independent `resize(cols, rows)` control
//!   thread, and a child exit watcher thread.
//! - **Atomic process-tree custody**: every spawned shell PID is bound to `S-10` `ProcessTreeGuard`
//!   (Unix `killpg` / Win11 `JobObject`); closing, restarting, or cancelling a task leaves `0`
//!   surviving dev servers or grandchild processes.
//! - **60fps backpressure & `64 KiB` ring replay**: output is coalesced on a `16 ms` cadence capped
//!   at `32 KiB` per frame (dropping older middle bytes while preserving the tail under `10 MB/s`
//!   floods) and pushed via non-blocking per-client channels so `StreamKind::Rpc` / `Event` are
//!   never blocked. Every `task_id` retains a `64 KiB` UTF-8-boundary-aligned replay ring buffer
//!   supporting multi-device sharing and iOS `visibilitychange` background pause/resume.

use crate::process_guard::{GuardError, ProcessTreeGuard, create_native_process_tree_guard};
use cc_protocol::{AppError, ErrorCode, PtyControlFrame};
use portable_pty::{Child, ChildKiller, CommandBuilder, MasterPty, PtySize, native_pty_system};
use std::collections::{HashMap, VecDeque};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc as std_mpsc};
use std::time::{Duration, Instant};
use tokio::sync::{Notify, mpsc};

/// Per-`taskId` circular replay buffer capacity (`64 KiB`, `S-15` §4.1 & §4.2).
pub const PTY_REPLAY_RING_BYTES: usize = 64 * 1024;
/// Coalescing window pacing high-throughput output to `60fps` (`16 ms`, `S-15` §一 #2).
pub const PTY_COALESCE_INTERVAL: Duration = Duration::from_millis(16);
/// Maximum coalesced payload bytes per `16 ms` outbound frame (`32 KiB`).
pub const MAX_PTY_COALESCED_CHUNK_BYTES: usize = 32 * 1024;
/// Minimum legal terminal columns enforced before forwarding `resize` (`S-15` §三 row 3).
pub const MIN_PTY_COLS: u16 = 10;
/// Minimum legal terminal rows enforced before forwarding `resize` (`S-15` §三 row 3).
pub const MIN_PTY_ROWS: u16 = 4;
/// Default detached idle keepalive before reaping unused PTY sessions (`10 minutes`, `S-15` §4.1).
pub const DEFAULT_PTY_IDLE_TTL: Duration = Duration::from_secs(600);
/// Maximum single write chunk passed through the bounded writer channel.
pub const MAX_PTY_INPUT_CHUNK_BYTES: usize = 64 * 1024;
/// Bounded non-blocking writer channel depth.
pub const PTY_WRITER_QUEUE_CAPACITY: usize = 128;
/// Per-client outbound frame channel depth (non-blocking `try_send` drops oldest/middle on flood).
pub const PTY_SUBSCRIBER_QUEUE_CAPACITY: usize = 8;

/// Trims leading orphan UTF-8 continuation bytes (`10xxxxxx`, at most 3 bytes) after front eviction
/// so replayed/truncated byte streams never start in the middle of a multi-byte UTF-8 codepoint.
fn strip_leading_utf8_continuations(buf: &mut VecDeque<u8>) -> usize {
    let mut skipped = 0usize;
    while skipped < 3 {
        let Some(&front) = buf.front() else {
            break;
        };
        if (front & 0b1100_0000) == 0b1000_0000 {
            buf.pop_front();
            skipped += 1;
        } else {
            break;
        }
    }
    skipped
}

/// Fixed-capacity circular byte buffer retaining the latest `capacity` bytes (`64 KiB` default).
#[derive(Debug, Clone)]
pub struct PtyRingBuffer {
    buf: VecDeque<u8>,
    capacity: usize,
}

impl PtyRingBuffer {
    pub fn new(capacity: usize) -> Self {
        let cap = capacity.max(1);
        Self {
            buf: VecDeque::with_capacity(cap.min(PTY_REPLAY_RING_BYTES)),
            capacity: cap,
        }
    }

    pub fn push(&mut self, data: &[u8]) {
        if data.is_empty() {
            return;
        }
        if data.len() >= self.capacity {
            self.buf.clear();
            let tail = &data[data.len() - self.capacity..];
            self.buf.extend(tail);
            strip_leading_utf8_continuations(&mut self.buf);
            return;
        }
        let overflow = (self.buf.len() + data.len()).saturating_sub(self.capacity);
        if overflow > 0 {
            self.buf.drain(..overflow);
            strip_leading_utf8_continuations(&mut self.buf);
        }
        self.buf.extend(data);
    }

    pub fn snapshot(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.buf.len());
        let (a, b) = self.buf.as_slices();
        out.extend_from_slice(a);
        out.extend_from_slice(b);
        out
    }

    pub fn len(&self) -> usize {
        self.buf.len()
    }

    pub fn is_empty(&self) -> bool {
        self.buf.is_empty()
    }

    pub fn clear(&mut self) {
        self.buf.clear();
    }
}

/// Coalesces incoming raw PTY bytes within each `16 ms` tick while enforcing a `32 KiB` per-tick
/// high-water ceiling and continuously feeding the `64 KiB` replay ring buffer.
#[derive(Debug)]
struct PtyCoalesceAccumulator {
    pending: VecDeque<u8>,
    dropped_bytes: u64,
    max_chunk_bytes: usize,
    ring: PtyRingBuffer,
}

impl PtyCoalesceAccumulator {
    fn new(ring_capacity: usize, max_chunk_bytes: usize) -> Self {
        Self {
            pending: VecDeque::with_capacity(max_chunk_bytes.min(MAX_PTY_COALESCED_CHUNK_BYTES)),
            dropped_bytes: 0,
            max_chunk_bytes: max_chunk_bytes.max(1024),
            ring: PtyRingBuffer::new(ring_capacity),
        }
    }

    fn push_raw(&mut self, data: &[u8]) {
        if data.is_empty() {
            return;
        }
        self.ring.push(data);
        if data.len() >= self.max_chunk_bytes {
            let dropped_prev = self.pending.len() as u64;
            let dropped_head = (data.len() - self.max_chunk_bytes) as u64;
            self.pending.clear();
            let tail = &data[data.len() - self.max_chunk_bytes..];
            self.pending.extend(tail);
            let cont_dropped = strip_leading_utf8_continuations(&mut self.pending) as u64;
            self.dropped_bytes = self
                .dropped_bytes
                .saturating_add(dropped_prev)
                .saturating_add(dropped_head)
                .saturating_add(cont_dropped);
            return;
        }

        let overflow = (self.pending.len() + data.len()).saturating_sub(self.max_chunk_bytes);
        if overflow > 0 {
            self.pending.drain(..overflow);
            let cont_dropped = strip_leading_utf8_continuations(&mut self.pending) as u64;
            self.dropped_bytes = self
                .dropped_bytes
                .saturating_add(overflow as u64)
                .saturating_add(cont_dropped);
        }
        self.pending.extend(data);
    }

    fn take_coalesced(&mut self) -> Option<(Vec<u8>, u64)> {
        if self.pending.is_empty() && self.dropped_bytes == 0 {
            return None;
        }
        let mut out = Vec::with_capacity(self.pending.len());
        let (a, b) = self.pending.as_slices();
        out.extend_from_slice(a);
        out.extend_from_slice(b);
        self.pending.clear();
        let dropped = self.dropped_bytes;
        self.dropped_bytes = 0;
        Some((out, dropped))
    }

    fn replay_snapshot(&self) -> Vec<u8> {
        self.ring.snapshot()
    }
}

/// Independent resize control handle decoupled from blocking reader & writer handles.
pub trait PtyResizer: Send {
    fn resize(&self, cols: u16, rows: u16) -> Result<(), String>;
}

/// Dedicated child wait handle returning exit code once process completes.
pub trait PtyChildWaiter: Send {
    fn wait(&mut self) -> Result<Option<i32>, String>;
}

/// Thread-safe termination handle usable concurrently with `wait()`.
pub trait PtyKiller: Send + Sync {
    fn kill(&self) -> Result<(), String>;
}

/// Split handles returned by a `PtySpawner` implementation.
pub struct SpawnedPtyParts {
    pub reader: Box<dyn Read + Send>,
    pub writer: Box<dyn Write + Send>,
    pub resizer: Box<dyn PtyResizer + Send>,
    pub waiter: Box<dyn PtyChildWaiter + Send>,
    pub killer: Arc<dyn PtyKiller>,
    pub child_pid: Option<u32>,
    pub tty_name: Option<String>,
    pub guard: Arc<dyn ProcessTreeGuard>,
}

/// Parameters required to spawn a task-scoped workspace PTY shell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PtySpawnRequest {
    pub task_id: String,
    pub worktree_path: PathBuf,
    pub cols: u16,
    pub rows: u16,
    pub shell_override: Option<String>,
}

/// Deep-module Seam for spawning a PTY process (`CS-08`: production `PortablePtySpawner` +
/// deterministic in-memory `ScriptedPtySpawner`).
pub trait PtySpawner: Send + Sync {
    fn spawn(&self, req: &PtySpawnRequest, host_id: &str) -> Result<SpawnedPtyParts, AppError>;
}

type GuardFactory =
    Arc<dyn Fn() -> Result<Arc<dyn ProcessTreeGuard>, GuardError> + Send + Sync>;

fn default_guard_factory() -> GuardFactory {
    Arc::new(|| {
        let native = create_native_process_tree_guard(None)?;
        Ok(Arc::from(native))
    })
}

fn spawn_failed_error(host_id: &str) -> AppError {
    AppError::from_code(ErrorCode::PtySpawnFailed, Some(host_id.to_owned()), None)
}

/// Resolves the logged-in user's default interactive shell across macOS/Unix and Windows 11.
pub fn resolve_default_user_shell() -> Option<String> {
    #[cfg(unix)]
    {
        if let Ok(shell) = std::env::var("SHELL") {
            let trimmed = shell.trim();
            if !trimmed.is_empty() && Path::new(trimmed).is_file() {
                return Some(trimmed.to_owned());
            }
        }
        for candidate in ["/bin/zsh", "/bin/bash", "/bin/sh"] {
            if Path::new(candidate).is_file() {
                return Some(candidate.to_owned());
            }
        }
        None
    }
    #[cfg(windows)]
    {
        for candidate in ["pwsh.exe", "powershell.exe"] {
            if is_executable_in_path(candidate) {
                return Some(candidate.to_owned());
            }
        }
        if let Ok(comspec) = std::env::var("COMSPEC") {
            let trimmed = comspec.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_owned());
            }
        }
        Some("cmd.exe".to_owned())
    }
}

#[cfg(windows)]
fn is_executable_in_path(bin: &str) -> bool {
    let Some(path_var) = std::env::var_os("PATH") else {
        return false;
    };
    std::env::split_paths(&path_var).any(|dir| dir.join(bin).is_file())
}

struct PortablePtyResizer {
    master: Box<dyn MasterPty + Send>,
}

impl PtyResizer for PortablePtyResizer {
    fn resize(&self, cols: u16, rows: u16) -> Result<(), String> {
        self.master
            .resize(PtySize {
                rows: rows.max(MIN_PTY_ROWS),
                cols: cols.max(MIN_PTY_COLS),
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(|e| e.to_string())
    }
}

struct PortablePtyWaiter {
    child: Box<dyn Child + Send + Sync>,
}

impl PtyChildWaiter for PortablePtyWaiter {
    fn wait(&mut self) -> Result<Option<i32>, String> {
        let status = self.child.wait().map_err(|e| e.to_string())?;
        Ok(Some(status.exit_code() as i32))
    }
}

struct PortablePtyKiller {
    killer: Mutex<Box<dyn ChildKiller + Send + Sync>>,
}

impl PtyKiller for PortablePtyKiller {
    fn kill(&self) -> Result<(), String> {
        let mut guard = self
            .killer
            .lock()
            .map_err(|_| "poisoned pty killer lock".to_owned())?;
        guard.kill().map_err(|e| e.to_string())
    }
}

/// Production `portable-pty 0.9.0` spawner binding every spawned shell PID to `ProcessTreeGuard`.
pub struct PortablePtySpawner {
    guard_factory: GuardFactory,
}

impl Default for PortablePtySpawner {
    fn default() -> Self {
        Self::new()
    }
}

impl PortablePtySpawner {
    pub fn new() -> Self {
        Self {
            guard_factory: default_guard_factory(),
        }
    }

    pub fn with_guard_factory(guard_factory: GuardFactory) -> Self {
        Self { guard_factory }
    }
}

impl PtySpawner for PortablePtySpawner {
    fn spawn(&self, req: &PtySpawnRequest, host_id: &str) -> Result<SpawnedPtyParts, AppError> {
        if !req.worktree_path.is_dir() {
            return Err(spawn_failed_error(host_id));
        }

        let shell = match &req.shell_override {
            Some(override_bin) if !override_bin.trim().is_empty() => override_bin.trim().to_owned(),
            _ => resolve_default_user_shell().ok_or_else(|| spawn_failed_error(host_id))?,
        };

        let pty_system = native_pty_system();
        let pair = pty_system
            .openpty(PtySize {
                rows: req.rows.max(MIN_PTY_ROWS),
                cols: req.cols.max(MIN_PTY_COLS),
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(|_| spawn_failed_error(host_id))?;

        let mut cmd = CommandBuilder::new(&shell);
        cmd.cwd(&req.worktree_path);
        cmd.env("TERM", "xterm-256color");
        cmd.env("COLORTERM", "truecolor");

        let child = pair
            .slave
            .spawn_command(cmd)
            .map_err(|_| spawn_failed_error(host_id))?;

        // Drop slave immediately in parent so master reader receives EOF cleanly once child exits.
        drop(pair.slave);

        let killer: Arc<dyn PtyKiller> = Arc::new(PortablePtyKiller {
            killer: Mutex::new(child.clone_killer()),
        });

        let guard = (self.guard_factory)().map_err(|_| {
            let _ = killer.kill();
            spawn_failed_error(host_id)
        })?;

        let Some(pid) = child.process_id() else {
            let _ = killer.kill();
            let _ = guard.terminate_tree();
            return Err(spawn_failed_error(host_id));
        };

        if guard.attach(pid).is_err() {
            let _ = killer.kill();
            let _ = guard.terminate_tree();
            return Err(spawn_failed_error(host_id));
        }

        let reader = match pair.master.try_clone_reader() {
            Ok(r) => r,
            Err(_) => {
                let _ = killer.kill();
                let _ = guard.terminate_tree();
                return Err(spawn_failed_error(host_id));
            }
        };

        let writer = match pair.master.take_writer() {
            Ok(w) => w,
            Err(_) => {
                let _ = killer.kill();
                let _ = guard.terminate_tree();
                return Err(spawn_failed_error(host_id));
            }
        };

        #[cfg(unix)]
        let tty_name = pair
            .master
            .tty_name()
            .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()));
        #[cfg(not(unix))]
        let tty_name: Option<String> = None;

        Ok(SpawnedPtyParts {
            reader,
            writer,
            resizer: Box::new(PortablePtyResizer {
                master: pair.master,
            }),
            waiter: Box::new(PortablePtyWaiter { child }),
            killer,
            child_pid: Some(pid),
            tty_name,
            guard,
        })
    }
}

struct ClientSubscriber {
    tx: mpsc::Sender<PtyControlFrame>,
    paused: bool,
    pending_dropped_bytes: u64,
}

struct SessionRuntimeState {
    subscribers: HashMap<String, ClientSubscriber>,
    detached_since: Option<Instant>,
    exited: bool,
    exit_code: Option<i32>,
}

fn short_thread_suffix(task_id: &str) -> String {
    task_id.chars().take(12).collect()
}

/// Active split-thread PTY session bound to a single `task_id`.
struct ManagedPtySession {
    task_id: String,
    child_pid: Option<u32>,
    tty_name: Option<String>,
    guard: Arc<dyn ProcessTreeGuard>,
    killer: Arc<dyn PtyKiller>,
    accumulator: Arc<Mutex<PtyCoalesceAccumulator>>,
    runtime: Arc<Mutex<SessionRuntimeState>>,
    writer_tx: Mutex<Option<std_mpsc::SyncSender<Vec<u8>>>>,
    resize_tx: Mutex<Option<std_mpsc::Sender<(u16, u16)>>>,
    terminated: AtomicBool,
    coalescer_handle: Mutex<Option<tokio::task::JoinHandle<()>>>,
}

impl ManagedPtySession {
    fn spawn(
        task_id: String,
        parts: SpawnedPtyParts,
        coalesce_interval: Duration,
    ) -> Arc<Self> {
        let SpawnedPtyParts {
            mut reader,
            mut writer,
            resizer,
            mut waiter,
            killer,
            child_pid,
            tty_name,
            guard,
        } = parts;

        let accumulator = Arc::new(Mutex::new(PtyCoalesceAccumulator::new(
            PTY_REPLAY_RING_BYTES,
            MAX_PTY_COALESCED_CHUNK_BYTES,
        )));
        let runtime = Arc::new(Mutex::new(SessionRuntimeState {
            subscribers: HashMap::new(),
            detached_since: None,
            exited: false,
            exit_code: None,
        }));

        let coalesce_notify = Arc::new(Notify::new());
        let reader_eof = Arc::new(AtomicBool::new(false));
        let child_exited = Arc::new(AtomicBool::new(false));

        // 1. Dedicated blocking reader thread (never shares locks with writer or resize).
        let thread_suffix = short_thread_suffix(&task_id);
        {
            let acc = Arc::clone(&accumulator);
            let notify = Arc::clone(&coalesce_notify);
            let eof_flag = Arc::clone(&reader_eof);
            let name = format!("cc-pty-r-{thread_suffix}");
            let _ = std::thread::Builder::new().name(name).spawn(move || {
                let mut buf = [0u8; 8192];
                loop {
                    match reader.read(&mut buf) {
                        Ok(0) => break,
                        Ok(n) => {
                            if let Ok(mut guard_acc) = acc.lock() {
                                guard_acc.push_raw(&buf[..n]);
                            }
                            notify.notify_one();
                        }
                        Err(err) => {
                            if err.kind() == std::io::ErrorKind::Interrupted {
                                continue;
                            }
                            // Unix PTY master raises EIO (5) once slave side closes.
                            #[cfg(unix)]
                            if err.raw_os_error() == Some(5) {
                                break;
                            }
                            break;
                        }
                    }
                }
                eof_flag.store(true, Ordering::Release);
                notify.notify_one();
            });
        }

        // 2. Non-blocking bounded writer channel + dedicated writer OS thread.
        let (writer_tx, writer_rx) =
            std_mpsc::sync_channel::<Vec<u8>>(PTY_WRITER_QUEUE_CAPACITY);
        {
            let name = format!("cc-pty-w-{thread_suffix}");
            let _ = std::thread::Builder::new().name(name).spawn(move || {
                while let Ok(chunk) = writer_rx.recv() {
                    if writer.write_all(&chunk).is_err() {
                        break;
                    }
                    let _ = writer.flush();
                }
            });
        }

        // 3. Independent `resize(cols, rows)` control thread (eliminates ConPTY read/write/resize deadlock).
        let (resize_tx, resize_rx) = std_mpsc::channel::<(u16, u16)>();
        {
            let name = format!("cc-pty-z-{thread_suffix}");
            let _ = std::thread::Builder::new().name(name).spawn(move || {
                while let Ok(mut latest) = resize_rx.recv() {
                    // Coalesce burst of resize events to the newest dimensions.
                    while let Ok(newer) = resize_rx.try_recv() {
                        latest = newer;
                    }
                    let _ = resizer.resize(latest.0, latest.1);
                }
            });
        }

        // 4. Child exit watcher thread + atomic ProcessTreeGuard & job-control session reaping.
        {
            let rt_state = Arc::clone(&runtime);
            let exit_flag = Arc::clone(&child_exited);
            let notify = Arc::clone(&coalesce_notify);
            let guard_ref = Arc::clone(&guard);
            let tty_for_exit = tty_name.clone();
            let name = format!("cc-pty-e-{thread_suffix}");
            let _ = std::thread::Builder::new().name(name).spawn(move || {
                let code = waiter.wait().ok().flatten();
                let extra = collect_unix_pty_session_targets(child_pid, tty_for_exit.as_deref());
                let _ = guard_ref.terminate_tree();
                reap_unix_pty_session_targets(&extra);
                if let Ok(mut rt) = rt_state.lock() {
                    rt.exited = true;
                    rt.exit_code = code;
                }
                exit_flag.store(true, Ordering::Release);
                notify.notify_one();
            });
        }

        // 5. Async 16 ms coalescer & non-blocking subscriber broadcaster.
        let coalescer_handle = {
            let tid = task_id.clone();
            let acc = Arc::clone(&accumulator);
            let rt_state = Arc::clone(&runtime);
            let notify = Arc::clone(&coalesce_notify);
            let eof_flag = Arc::clone(&reader_eof);
            let exit_flag = Arc::clone(&child_exited);
            tokio::spawn(async move {
                let mut last_flush = Instant::now()
                    .checked_sub(coalesce_interval)
                    .unwrap_or_else(Instant::now);

                loop {
                    let has_pending = acc
                        .lock()
                        .ok()
                        .is_some_and(|a| !a.pending.is_empty() || a.dropped_bytes > 0);
                    let is_done =
                        eof_flag.load(Ordering::Acquire) && exit_flag.load(Ordering::Acquire);

                    if !has_pending && !is_done {
                        notify.notified().await;
                    }

                    let elapsed = last_flush.elapsed();
                    if elapsed < coalesce_interval && !exit_flag.load(Ordering::Acquire) {
                        tokio::time::sleep(coalesce_interval - elapsed).await;
                    }

                    let batch = acc.lock().ok().and_then(|mut a| a.take_coalesced());
                    if let Some((bytes, dropped_bytes)) = batch {
                        last_flush = Instant::now();
                        broadcast_output_frame(&tid, &rt_state, bytes, dropped_bytes);
                    }

                    if eof_flag.load(Ordering::Acquire) && exit_flag.load(Ordering::Acquire) {
                        // Drain any final bytes pushed right before EOF.
                        if let Some((bytes, dropped_bytes)) =
                            acc.lock().ok().and_then(|mut a| a.take_coalesced())
                        {
                            broadcast_output_frame(&tid, &rt_state, bytes, dropped_bytes);
                        }
                        let exit_code = rt_state.lock().ok().and_then(|rt| rt.exit_code);
                        broadcast_exit_frame(&tid, &rt_state, exit_code);
                        break;
                    }
                }
            })
        };

        Arc::new(Self {
            task_id,
            child_pid,
            tty_name,
            guard,
            killer,
            accumulator,
            runtime,
            writer_tx: Mutex::new(Some(writer_tx)),
            resize_tx: Mutex::new(Some(resize_tx)),
            terminated: AtomicBool::new(false),
            coalescer_handle: Mutex::new(Some(coalescer_handle)),
        })
    }

    fn is_exited(&self) -> bool {
        self.terminated.load(Ordering::Acquire)
            || self.runtime.lock().ok().is_some_and(|rt| rt.exited)
    }

    fn attach_client(&self, client_id: String) -> (mpsc::Receiver<PtyControlFrame>, u32, Vec<u8>) {
        let (tx, rx) = mpsc::channel(PTY_SUBSCRIBER_QUEUE_CAPACITY);
        let shared_count = {
            let mut rt = self.runtime.lock().unwrap_or_else(|e| e.into_inner());
            rt.subscribers.insert(
                client_id,
                ClientSubscriber {
                    tx,
                    paused: false,
                    pending_dropped_bytes: 0,
                },
            );
            rt.detached_since = None;
            rt.subscribers.len() as u32
        };
        let replay = self
            .accumulator
            .lock()
            .ok()
            .map(|a| a.replay_snapshot())
            .unwrap_or_default();
        (rx, shared_count, replay)
    }

    fn set_client_paused(&self, client_id: &str, paused: bool) -> bool {
        let replay = if !paused {
            Some(
                self.accumulator
                    .lock()
                    .ok()
                    .map(|a| a.replay_snapshot())
                    .unwrap_or_default(),
            )
        } else {
            None
        };

        let mut rt = self.runtime.lock().unwrap_or_else(|e| e.into_inner());
        let shared_count = rt.subscribers.len() as u32;
        let Some(sub) = rt.subscribers.get_mut(client_id) else {
            return false;
        };
        sub.paused = paused;
        if let Some(bytes) = replay {
            let frame = PtyControlFrame::Output {
                task_id: self.task_id.clone(),
                bytes,
                dropped_bytes: std::mem::take(&mut sub.pending_dropped_bytes),
                shared_client_count: shared_count,
                is_replay: true,
            };
            let _ = sub.tx.try_send(frame);
        }
        true
    }

    fn detach_client(&self, client_id: &str, now: Instant) -> u32 {
        let mut rt = self.runtime.lock().unwrap_or_else(|e| e.into_inner());
        rt.subscribers.remove(client_id);
        let remaining = rt.subscribers.len() as u32;
        if remaining == 0 {
            rt.detached_since = Some(now);
        }
        remaining
    }

    fn detached_since(&self) -> Option<Instant> {
        self.runtime.lock().ok().and_then(|rt| rt.detached_since)
    }

    fn write_input(&self, data: &[u8]) -> Result<(), String> {
        if self.is_exited() {
            return Err("pty session already exited".to_owned());
        }
        let guard = self
            .writer_tx
            .lock()
            .map_err(|_| "poisoned writer channel lock".to_owned())?;
        let Some(tx) = guard.as_ref() else {
            return Err("pty writer closed".to_owned());
        };
        for chunk in data.chunks(MAX_PTY_INPUT_CHUNK_BYTES) {
            tx.try_send(chunk.to_vec())
                .map_err(|e| format!("pty writer queue backpressure: {e}"))?;
        }
        Ok(())
    }

    fn resize(&self, cols: u16, rows: u16) {
        if cols < MIN_PTY_COLS || rows < MIN_PTY_ROWS || self.is_exited() {
            return;
        }
        if let Ok(guard) = self.resize_tx.lock()
            && let Some(tx) = guard.as_ref()
        {
            let _ = tx.send((cols, rows));
        }
    }

    fn terminate(&self) {
        if self.terminated.swap(true, Ordering::SeqCst) {
            return;
        }
        // Snapshot interactive shell descendants & PTY job-control PGIDs BEFORE killing root shell
        // so background jobs (`pnpm dev &` / `sleep 60 &`) moved into separate PGIDs by zsh/bash
        // job control are atomically reaped alongside `ProcessTreeGuard::terminate_tree()`.
        let extra_targets = collect_unix_pty_session_targets(self.child_pid, self.tty_name.as_deref());
        if let Ok(mut w) = self.writer_tx.lock() {
            w.take();
        }
        if let Ok(mut r) = self.resize_tx.lock() {
            r.take();
        }
        let _ = self.guard.terminate_tree();
        let _ = self.killer.kill();
        reap_unix_pty_session_targets(&extra_targets);
        if let Ok(mut handle) = self.coalescer_handle.lock()
            && let Some(h) = handle.take()
        {
            h.abort();
        }
        if let Ok(mut rt) = self.runtime.lock() {
            rt.exited = true;
            rt.subscribers.clear();
        }
    }
}

impl Drop for ManagedPtySession {
    fn drop(&mut self) {
        self.terminate();
    }
}

fn broadcast_output_frame(
    task_id: &str,
    runtime: &Mutex<SessionRuntimeState>,
    bytes: Vec<u8>,
    dropped_bytes: u64,
) {
    let mut rt = runtime.lock().unwrap_or_else(|e| e.into_inner());
    let shared_count = rt.subscribers.len() as u32;
    let mut closed_clients = Vec::new();
    for (client_id, sub) in &mut rt.subscribers {
        if sub.paused {
            continue;
        }
        let total_dropped = dropped_bytes.saturating_add(sub.pending_dropped_bytes);
        let frame = PtyControlFrame::Output {
            task_id: task_id.to_owned(),
            bytes: bytes.clone(),
            dropped_bytes: total_dropped,
            shared_client_count: shared_count,
            is_replay: false,
        };
        match sub.tx.try_send(frame) {
            Ok(()) => {
                sub.pending_dropped_bytes = 0;
            }
            Err(mpsc::error::TrySendError::Full(_)) => {
                // Non-blocking backpressure: drop intermediate frame for slow subscriber.
                sub.pending_dropped_bytes = total_dropped.saturating_add(bytes.len() as u64);
            }
            Err(mpsc::error::TrySendError::Closed(_)) => {
                closed_clients.push(client_id.clone());
            }
        }
    }
    for cid in closed_clients {
        rt.subscribers.remove(&cid);
    }
    if rt.subscribers.is_empty() && rt.detached_since.is_none() {
        rt.detached_since = Some(Instant::now());
    }
}

fn broadcast_exit_frame(
    task_id: &str,
    runtime: &Mutex<SessionRuntimeState>,
    exit_code: Option<i32>,
) {
    let rt = runtime.lock().unwrap_or_else(|e| e.into_inner());
    for sub in rt.subscribers.values() {
        let _ = sub.tx.try_send(PtyControlFrame::Exited {
            task_id: task_id.to_owned(),
            exit_code,
        });
    }
}

#[cfg_attr(not(unix), allow(dead_code))]
#[derive(Debug, Default)]
struct UnixPtySessionTargets {
    pgids: Vec<u32>,
    pids: Vec<u32>,
}

/// Snapshots interactive shell descendant PIDs and job-control PGIDs tied to the PTY's root shell
/// or unique controlling `tty_name` (excluding init/daemon PIDs/PGIDs) so zsh/bash background jobs
/// spawned in separate PGIDs leave `0` orphans on PTY close (`S-15` §一 #1).
#[cfg(unix)]
fn collect_unix_pty_session_targets(
    root_pid: Option<u32>,
    tty_name: Option<&str>,
) -> UnixPtySessionTargets {
    use rustix::process::getpgrp;
    use std::collections::HashSet;

    let mut targets = UnixPtySessionTargets::default();
    if root_pid.is_none() && tty_name.is_none() {
        return targets;
    }

    let Ok(out) = std::process::Command::new("ps")
        .args(["-axo", "pid=,ppid=,pgid=,tty="])
        .env("LC_ALL", "C")
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
    else {
        return targets;
    };
    if !out.status.success() {
        return targets;
    }

    let daemon_pid = std::process::id();
    let daemon_pgid = getpgrp().as_raw_nonzero().get() as u32;
    let short_tty = tty_name.map(|t| t.trim_start_matches("/dev/"));

    struct ProcRow {
        pid: u32,
        ppid: u32,
        pgid: u32,
        tty: String,
    }
    let mut rows = Vec::new();
    for line in String::from_utf8_lossy(&out.stdout).lines() {
        let mut cols = line.split_whitespace();
        let (Some(p), Some(pp), Some(pg), Some(tty)) =
            (cols.next(), cols.next(), cols.next(), cols.next())
        else {
            continue;
        };
        let (Ok(pid), Ok(ppid), Ok(pgid)) =
            (p.parse::<u32>(), pp.parse::<u32>(), pg.parse::<u32>())
        else {
            continue;
        };
        rows.push(ProcRow {
            pid,
            ppid,
            pgid,
            tty: tty.to_owned(),
        });
    }

    let mut matched_pids: HashSet<u32> = HashSet::new();
    let mut queue: VecDeque<u32> = VecDeque::new();
    if let Some(root) = root_pid
        && root > 1
        && root != daemon_pid
    {
        matched_pids.insert(root);
        queue.push_back(root);
    }
    if let Some(tty) = short_tty
        && !tty.is_empty()
        && tty != "?"
        && tty != "??"
    {
        for row in &rows {
            if row.tty == tty
                && row.pid > 1
                && row.pid != daemon_pid
                && matched_pids.insert(row.pid)
            {
                queue.push_back(row.pid);
            }
        }
    }

    while let Some(parent) = queue.pop_front() {
        for row in &rows {
            if row.ppid == parent
                && row.pid > 1
                && row.pid != daemon_pid
                && matched_pids.insert(row.pid)
            {
                queue.push_back(row.pid);
            }
        }
    }

    let mut pgids: HashSet<u32> = HashSet::new();
    for row in &rows {
        if matched_pids.contains(&row.pid) {
            if row.pgid > 1 && row.pgid != daemon_pgid {
                pgids.insert(row.pgid);
            }
            targets.pids.push(row.pid);
        }
    }
    targets.pgids.extend(pgids);
    targets
}

#[cfg(unix)]
fn reap_unix_pty_session_targets(targets: &UnixPtySessionTargets) {
    use rustix::process::{Pid, Signal, getpgrp, kill_process, kill_process_group};

    if targets.pgids.is_empty() && targets.pids.is_empty() {
        return;
    }
    let daemon_pid = std::process::id();
    let daemon_pgid = getpgrp().as_raw_nonzero().get() as u32;

    for &pg in &targets.pgids {
        if pg > 1
            && pg != daemon_pgid
            && let Ok(raw) = i32::try_from(pg)
            && let Some(pid) = Pid::from_raw(raw)
        {
            let _ = kill_process_group(pid, Signal::TERM);
        }
    }
    for &p in &targets.pids {
        if p > 1
            && p != daemon_pid
            && let Ok(raw) = i32::try_from(p)
            && let Some(pid) = Pid::from_raw(raw)
        {
            let _ = kill_process(pid, Signal::TERM);
        }
    }

    std::thread::sleep(Duration::from_millis(30));

    for &pg in &targets.pgids {
        if pg > 1
            && pg != daemon_pgid
            && let Ok(raw) = i32::try_from(pg)
            && let Some(pid) = Pid::from_raw(raw)
        {
            let _ = kill_process_group(pid, Signal::KILL);
        }
    }
    for &p in &targets.pids {
        if p > 1
            && p != daemon_pid
            && let Ok(raw) = i32::try_from(p)
            && let Some(pid) = Pid::from_raw(raw)
        {
            let _ = kill_process(pid, Signal::KILL);
        }
    }
}

#[cfg(not(unix))]
fn collect_unix_pty_session_targets(
    _root_pid: Option<u32>,
    _tty_name: Option<&str>,
) -> UnixPtySessionTargets {
    UnixPtySessionTargets::default()
}

#[cfg(not(unix))]
fn reap_unix_pty_session_targets(_targets: &UnixPtySessionTargets) {}

/// Live client attachment handle returned by `PtySessionManager::attach_or_open`.
pub struct PtyAttachedClient {
    pub task_id: String,
    pub client_id: String,
    pub child_pid: Option<u32>,
    pub shared_client_count: u32,
    pub initial_replay: Vec<u8>,
    pub rx: mpsc::Receiver<PtyControlFrame>,
}

/// Host-side manager indexing shared workspace PTY sessions by `task_id` (`S-15`).
pub struct PtySessionManager {
    host_id: String,
    spawner: Arc<dyn PtySpawner>,
    idle_ttl: Duration,
    coalesce_interval: Duration,
    sessions: Mutex<HashMap<String, Arc<ManagedPtySession>>>,
}

impl PtySessionManager {
    pub fn new(host_id: impl Into<String>, spawner: Arc<dyn PtySpawner>) -> Self {
        Self {
            host_id: host_id.into(),
            spawner,
            idle_ttl: DEFAULT_PTY_IDLE_TTL,
            coalesce_interval: PTY_COALESCE_INTERVAL,
            sessions: Mutex::new(HashMap::new()),
        }
    }

    pub fn with_native_pty(host_id: impl Into<String>) -> Self {
        Self::new(host_id, Arc::new(PortablePtySpawner::new()))
    }

    pub fn with_idle_ttl(mut self, ttl: Duration) -> Self {
        self.idle_ttl = ttl;
        self
    }

    pub fn with_coalesce_interval(mut self, interval: Duration) -> Self {
        self.coalesce_interval = interval.max(Duration::from_millis(1));
        self
    }

    /// Attaches `client_id` to an existing live PTY for `task_id` (replaying the `64 KiB` ring
    /// buffer) or lazily spawns a fresh isolated-Worktree PTY shell.
    pub fn attach_or_open(
        &self,
        task_id: impl Into<String>,
        worktree_path: &Path,
        client_id: impl Into<String>,
        cols: u16,
        rows: u16,
    ) -> Result<PtyAttachedClient, AppError> {
        let task_id = task_id.into();
        let client_id = client_id.into();

        // Fast path: reuse live session for the same task_id (`S-15` §4.2 row 1).
        let existing = {
            let map = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
            map.get(&task_id).cloned().filter(|s| !s.is_exited())
        };

        let session = if let Some(live) = existing {
            live.resize(cols, rows);
            live
        } else {
            let req = PtySpawnRequest {
                task_id: task_id.clone(),
                worktree_path: worktree_path.to_path_buf(),
                cols: cols.max(MIN_PTY_COLS),
                rows: rows.max(MIN_PTY_ROWS),
                shell_override: None,
            };
            let parts = self.spawner.spawn(&req, &self.host_id)?;
            let created = ManagedPtySession::spawn(task_id.clone(), parts, self.coalesce_interval);
            let mut map = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(prev) = map.insert(task_id.clone(), Arc::clone(&created)) {
                prev.terminate();
            }
            created
        };

        let (rx, shared_client_count, initial_replay) = session.attach_client(client_id.clone());
        Ok(PtyAttachedClient {
            task_id,
            client_id,
            child_pid: session.child_pid,
            shared_client_count,
            initial_replay,
            rx,
        })
    }

    pub fn write_input(&self, task_id: &str, data: &[u8]) -> Result<(), AppError> {
        let session = {
            let map = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
            map.get(task_id).cloned()
        };
        let Some(session) = session else {
            return Err(spawn_failed_error(&self.host_id));
        };
        session
            .write_input(data)
            .map_err(|_| spawn_failed_error(&self.host_id))
    }

    pub fn resize(&self, task_id: &str, cols: u16, rows: u16) {
        if cols < MIN_PTY_COLS || rows < MIN_PTY_ROWS {
            return;
        }
        let session = {
            let map = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
            map.get(task_id).cloned()
        };
        if let Some(session) = session {
            session.resize(cols, rows);
        }
    }

    pub fn set_client_paused(&self, task_id: &str, client_id: &str, paused: bool) -> bool {
        let session = {
            let map = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
            map.get(task_id).cloned()
        };
        session.is_some_and(|s| s.set_client_paused(client_id, paused))
    }

    pub fn detach_client(&self, task_id: &str, client_id: &str) -> u32 {
        let session = {
            let map = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
            map.get(task_id).cloned()
        };
        session
            .map(|s| s.detach_client(client_id, Instant::now()))
            .unwrap_or(0)
    }

    /// Atomically tears down any existing PTY (reaping all grandchildren via `ProcessTreeGuard`)
    /// and spawns a brand-new shell for `task_id`.
    pub fn restart_session(
        &self,
        task_id: impl Into<String>,
        worktree_path: &Path,
        client_id: impl Into<String>,
        cols: u16,
        rows: u16,
    ) -> Result<PtyAttachedClient, AppError> {
        let task_id = task_id.into();
        self.close_session(&task_id);
        self.attach_or_open(task_id, worktree_path, client_id, cols, rows)
    }

    /// Immediately terminates a task's PTY process tree (`0` orphans) and removes it from memory.
    pub fn close_session(&self, task_id: &str) -> bool {
        let removed = {
            let mut map = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
            map.remove(task_id)
        };
        if let Some(session) = removed {
            session.terminate();
            true
        } else {
            false
        }
    }

    /// Reaps any detached PTY sessions whose idle duration has reached `idle_ttl` (`10 min`).
    pub fn reap_expired_idle_sessions_at(&self, now: Instant) -> usize {
        let expired_ids: Vec<String> = {
            let map = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
            map.iter()
                .filter_map(|(tid, sess)| {
                    if sess.is_exited() {
                        return Some(tid.clone());
                    }
                    let since = sess.detached_since()?;
                    if now.saturating_duration_since(since) >= self.idle_ttl {
                        Some(tid.clone())
                    } else {
                        None
                    }
                })
                .collect()
        };
        let mut reaped = 0usize;
        for tid in expired_ids {
            if self.close_session(&tid) {
                reaped += 1;
            }
        }
        reaped
    }

    pub fn active_session_count(&self) -> usize {
        self.sessions
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .len()
    }

    /// Terminates every active PTY session (used during graceful `cc-daemon` shutdown).
    pub fn close_all(&self) {
        let all: Vec<Arc<ManagedPtySession>> = {
            let mut map = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
            map.drain().map(|(_, s)| s).collect()
        };
        for sess in all {
            sess.terminate();
        }
    }
}

impl Drop for PtySessionManager {
    fn drop(&mut self) {
        self.close_all();
    }
}

// ---------------------------------------------------------------------------
// Deterministic In-Memory Fake Adapter (`ScriptedPtySpawner`, CS-08)
// ---------------------------------------------------------------------------

struct ScriptedReader {
    rx: std_mpsc::Receiver<Vec<u8>>,
    buffered: VecDeque<u8>,
}

impl Read for ScriptedReader {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        while self.buffered.is_empty() {
            match self.rx.recv() {
                Ok(chunk) => self.buffered.extend(chunk),
                Err(_) => return Ok(0),
            }
        }
        let n = buf.len().min(self.buffered.len());
        for slot in buf.iter_mut().take(n) {
            *slot = self.buffered.pop_front().unwrap_or(0);
        }
        Ok(n)
    }
}

struct ScriptedWriter {
    recorded: Arc<Mutex<Vec<Vec<u8>>>>,
    echo_tx: Option<std_mpsc::Sender<Vec<u8>>>,
}

impl Write for ScriptedWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if let Ok(mut rec) = self.recorded.lock() {
            rec.push(buf.to_vec());
        }
        if let Some(tx) = &self.echo_tx {
            let _ = tx.send(buf.to_vec());
        }
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

struct ScriptedResizer {
    recorded: Arc<Mutex<Vec<(u16, u16)>>>,
}

impl PtyResizer for ScriptedResizer {
    fn resize(&self, cols: u16, rows: u16) -> Result<(), String> {
        if let Ok(mut rec) = self.recorded.lock() {
            rec.push((cols, rows));
        }
        Ok(())
    }
}

struct ScriptedWaiter {
    exit_rx: std_mpsc::Receiver<Option<i32>>,
}

impl PtyChildWaiter for ScriptedWaiter {
    fn wait(&mut self) -> Result<Option<i32>, String> {
        Ok(self.exit_rx.recv().ok().flatten())
    }
}

struct ScriptedKiller {
    killed: Arc<AtomicBool>,
    exit_tx: Mutex<Option<std_mpsc::Sender<Option<i32>>>>,
}

impl PtyKiller for ScriptedKiller {
    fn kill(&self) -> Result<(), String> {
        self.killed.store(true, Ordering::SeqCst);
        if let Ok(mut tx) = self.exit_tx.lock()
            && let Some(sender) = tx.take()
        {
            let _ = sender.send(Some(137));
        }
        Ok(())
    }
}

/// Control handle for a single session spawned by `ScriptedPtySpawner`.
#[derive(Clone)]
pub struct ScriptedPtyControl {
    output_tx: Arc<Mutex<Option<std_mpsc::Sender<Vec<u8>>>>>,
    exit_tx: Arc<Mutex<Option<std_mpsc::Sender<Option<i32>>>>>,
    pub writes: Arc<Mutex<Vec<Vec<u8>>>>,
    pub resizes: Arc<Mutex<Vec<(u16, u16)>>>,
    pub killed: Arc<AtomicBool>,
    pub guard: Arc<crate::process_guard::FakeProcessTreeGuard>,
}

impl ScriptedPtyControl {
    pub fn push_output(&self, bytes: impl Into<Vec<u8>>) {
        if let Ok(guard) = self.output_tx.lock()
            && let Some(tx) = guard.as_ref()
        {
            let _ = tx.send(bytes.into());
        }
    }

    pub fn finish_with_exit(&self, exit_code: Option<i32>) {
        if let Ok(mut out) = self.output_tx.lock() {
            out.take();
        }
        if let Ok(mut ex) = self.exit_tx.lock()
            && let Some(tx) = ex.take()
        {
            let _ = tx.send(exit_code);
        }
    }
}

/// Deterministic in-memory `PtySpawner` fake for hermetic unit/flood/race testing (`CS-08`).
pub struct ScriptedPtySpawner {
    echo_writes: bool,
    fail_next_spawn: AtomicBool,
    controls: Mutex<HashMap<String, Vec<ScriptedPtyControl>>>,
}

impl ScriptedPtySpawner {
    pub fn new(echo_writes: bool) -> Self {
        Self {
            echo_writes,
            fail_next_spawn: AtomicBool::new(false),
            controls: Mutex::new(HashMap::new()),
        }
    }

    pub fn set_fail_next_spawn(&self, fail: bool) {
        self.fail_next_spawn.store(fail, Ordering::SeqCst);
    }

    pub fn latest_control(&self, task_id: &str) -> Option<ScriptedPtyControl> {
        self.controls
            .lock()
            .ok()
            .and_then(|m| m.get(task_id)?.last().cloned())
    }
}

impl PtySpawner for ScriptedPtySpawner {
    fn spawn(&self, req: &PtySpawnRequest, host_id: &str) -> Result<SpawnedPtyParts, AppError> {
        if self.fail_next_spawn.swap(false, Ordering::SeqCst) {
            return Err(spawn_failed_error(host_id));
        }
        let (out_tx, out_rx) = std_mpsc::channel::<Vec<u8>>();
        let (exit_tx, exit_rx) = std_mpsc::channel::<Option<i32>>();
        let writes = Arc::new(Mutex::new(Vec::new()));
        let resizes = Arc::new(Mutex::new(vec![(req.cols, req.rows)]));
        let killed = Arc::new(AtomicBool::new(false));
        let fake_guard = Arc::new(crate::process_guard::FakeProcessTreeGuard::new());
        let _ = fake_guard.attach(42_000);

        let echo_tx = if self.echo_writes {
            Some(out_tx.clone())
        } else {
            None
        };

        let control = ScriptedPtyControl {
            output_tx: Arc::new(Mutex::new(Some(out_tx))),
            exit_tx: Arc::new(Mutex::new(Some(exit_tx.clone()))),
            writes: Arc::clone(&writes),
            resizes: Arc::clone(&resizes),
            killed: Arc::clone(&killed),
            guard: Arc::clone(&fake_guard),
        };
        self.controls
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entry(req.task_id.clone())
            .or_default()
            .push(control);

        Ok(SpawnedPtyParts {
            reader: Box::new(ScriptedReader {
                rx: out_rx,
                buffered: VecDeque::new(),
            }),
            writer: Box::new(ScriptedWriter {
                recorded: writes,
                echo_tx,
            }),
            resizer: Box::new(ScriptedResizer { recorded: resizes }),
            waiter: Box::new(ScriptedWaiter { exit_rx }),
            killer: Arc::new(ScriptedKiller {
                killed,
                exit_tx: Mutex::new(Some(exit_tx)),
            }),
            child_pid: Some(42_000),
            tty_name: None,
            guard: fake_guard,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn ring_buffer_retains_latest_64kib_and_aligns_utf8_boundaries() {
        let mut ring = PtyRingBuffer::new(16);
        ring.push("你好世界abc".as_bytes()); // 4*3 + 3 = 15 bytes
        assert_eq!(String::from_utf8(ring.snapshot()).unwrap(), "你好世界abc");

        // Overflowing into a 3-byte Chinese character must strip orphan continuation bytes.
        ring.push(b"12345");
        let snap = ring.snapshot();
        assert!(snap.len() <= 16);
        let decoded = String::from_utf8(snap).expect("valid utf-8 boundary after eviction");
        assert!(decoded.ends_with("abc12345"));
    }

    #[tokio::test]
    async fn scripted_pty_16ms_coalescer_handles_10mb_flood_with_tail_preservation() {
        let spawner = Arc::new(ScriptedPtySpawner::new(false));
        let mgr = PtySessionManager::new("MacBook-Pro", Arc::clone(&spawner) as Arc<dyn PtySpawner>)
            .with_coalesce_interval(Duration::from_millis(16));

        let temp = std::env::temp_dir();
        let mut attached = mgr
            .attach_or_open("task-flood", &temp, "desktop-1", 100, 30)
            .expect("open scripted pty");
        let ctrl = spawner.latest_control("task-flood").expect("ctrl");

        // Pump 10 MiB of continuous flood followed by a distinct tail marker.
        let chunk = vec![b'y'; 64 * 1024];
        for _ in 0..160 {
            ctrl.push_output(chunk.clone());
        }
        ctrl.push_output(b"\r\nFLOOD_TAIL_MARKER_OK\r\n".to_vec());
        ctrl.finish_with_exit(Some(0));

        let mut total_dropped = 0u64;
        let mut saw_tail = false;
        let mut saw_exit = false;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
        while tokio::time::Instant::now() < deadline {
            match tokio::time::timeout(Duration::from_millis(200), attached.rx.recv()).await {
                Ok(Some(PtyControlFrame::Output {
                    bytes,
                    dropped_bytes,
                    ..
                })) => {
                    total_dropped = total_dropped.saturating_add(dropped_bytes);
                    if String::from_utf8_lossy(&bytes).contains("FLOOD_TAIL_MARKER_OK") {
                        saw_tail = true;
                    }
                }
                Ok(Some(PtyControlFrame::Exited { exit_code, .. })) => {
                    assert_eq!(exit_code, Some(0));
                    saw_exit = true;
                    break;
                }
                Ok(None) => break,
                _ => {}
            }
        }

        assert!(total_dropped > 0, "expected backpressure drop on 10 MiB flood");
        assert!(saw_tail, "tail marker must survive backpressure drop");
        assert!(saw_exit, "exit frame must arrive after flood drains");
    }

    #[tokio::test]
    async fn scripted_pty_multi_client_replay_and_ios_background_pause_resume() {
        let spawner = Arc::new(ScriptedPtySpawner::new(false));
        let mgr = PtySessionManager::new("MacBook-Pro", Arc::clone(&spawner) as Arc<dyn PtySpawner>)
            .with_coalesce_interval(Duration::from_millis(8));
        let temp = std::env::temp_dir();

        let mut desktop = mgr
            .attach_or_open("task-shared", &temp, "desktop-mac", 120, 32)
            .expect("attach desktop");
        assert_eq!(desktop.shared_client_count, 1);

        let ctrl = spawner.latest_control("task-shared").expect("ctrl");
        ctrl.push_output(b"Local: http://localhost:5173/\r\n".to_vec());

        // Wait for desktop to receive first output so ring buffer is populated.
        let first = tokio::time::timeout(Duration::from_secs(1), desktop.rx.recv())
            .await
            .expect("desktop recv timeout")
            .expect("desktop frame");
        assert!(matches!(first, PtyControlFrame::Output { .. }));

        // Mobile attaches to the SAME task_id -> immediate 64 KiB replay & shared_client_count == 2.
        let mut mobile = mgr
            .attach_or_open("task-shared", &temp, "iphone-pwa", 50, 24)
            .expect("attach mobile");
        assert_eq!(mobile.shared_client_count, 2);
        assert!(
            String::from_utf8_lossy(&mobile.initial_replay)
                .contains("http://localhost:5173/"),
            "second client must receive ring replay"
        );

        // Mobile goes to background (`visibilitychange` -> hidden): output suspended.
        assert!(mgr.set_client_paused("task-shared", "iphone-pwa", true));
        ctrl.push_output(b"BACKGROUND_LOG_LINE\r\n".to_vec());

        // Desktop still gets live frame; mobile does NOT while paused.
        let desktop_live = tokio::time::timeout(Duration::from_secs(1), desktop.rx.recv())
            .await
            .expect("desktop live")
            .expect("frame");
        assert!(matches!(
            desktop_live,
            PtyControlFrame::Output {
                shared_client_count: 2,
                ..
            }
        ));
        let mobile_while_paused =
            tokio::time::timeout(Duration::from_millis(60), mobile.rx.recv()).await;
        assert!(
            mobile_while_paused.is_err(),
            "paused mobile client must not receive live pushes"
        );

        // Mobile resumes foreground -> receives ring replay containing missed background output.
        assert!(mgr.set_client_paused("task-shared", "iphone-pwa", false));
        let resumed = tokio::time::timeout(Duration::from_secs(1), mobile.rx.recv())
            .await
            .expect("mobile resume")
            .expect("replay frame");
        match resumed {
            PtyControlFrame::Output {
                bytes, is_replay, ..
            } => {
                assert!(is_replay);
                assert!(String::from_utf8_lossy(&bytes).contains("BACKGROUND_LOG_LINE"));
            }
            other => panic!("expected replay output, got {other:?}"),
        }

        // Detach both clients and verify idle TTL reaping terminates the process tree.
        assert_eq!(mgr.detach_client("task-shared", "desktop-mac"), 1);
        assert_eq!(mgr.detach_client("task-shared", "iphone-pwa"), 0);
        let reaped = mgr.reap_expired_idle_sessions_at(Instant::now() + DEFAULT_PTY_IDLE_TTL);
        assert_eq!(reaped, 1);
        assert_eq!(mgr.active_session_count(), 0);
        assert!(ctrl.guard.is_terminated());
    }

    #[tokio::test]
    async fn portable_pty_rejects_missing_worktree_with_pty_spawn_failed() {
        let mgr = PtySessionManager::with_native_pty("MacBook-Pro");
        let missing = PathBuf::from("/nonexistent-cc-agent-rs-worktree-path-s15");
        let err = mgr
            .attach_or_open("task-missing", &missing, "desktop-1", 80, 24)
            .err()
            .expect("must fail when worktree path does not exist");
        assert_eq!(err.code, ErrorCode::PtySpawnFailed);
        assert_eq!(err.recovery.kind, "restart_pty");
        assert_eq!(err.recovery.label, "重启终端");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn portable_pty_100x_concurrent_read_write_resize_no_deadlock_and_zero_orphan_grandchildren()
    {
        use crate::process_guard::is_pid_alive;

        let temp_dir = std::env::temp_dir().join(format!(
            "cc-s15-pty-test-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&temp_dir).expect("create temp worktree");
        let pid_file = temp_dir.join("grandchild.pid");

        let mgr = Arc::new(PtySessionManager::with_native_pty("MacBook-Pro"));
        let mut attached = mgr
            .attach_or_open("task-real-pty", &temp_dir, "desktop-1", 90, 28)
            .expect("spawn native portable-pty shell");

        // Exercise 100 concurrent read + write + resize operations (`S-15` §6.2) with zero deadlocks.
        let mgr_resize = Arc::clone(&mgr);
        let resize_task = tokio::spawn(async move {
            for i in 0u16..100 {
                let cols = 60 + (i % 60);
                let rows = 18 + (i % 20);
                mgr_resize.resize("task-real-pty", cols, rows);
                if i % 10 == 0 {
                    tokio::task::yield_now().await;
                }
            }
        });

        // Spawn a background grandchild (`sleep 60 &`) and print both its PID and a localhost URL.
        let cmd = format!(
            "sleep 60 </dev/null >/dev/null 2>&1 & echo $! > \"{}\"; echo \"Local: http://localhost:5173/\"\n",
            pid_file.display()
        );
        mgr.write_input("task-real-pty", cmd.as_bytes())
            .expect("write shell command");

        // Concurrent small writes interleaved with resizes.
        for i in 0..20 {
            let line = format!("echo PTY_BURST_{i}\n");
            mgr.write_input("task-real-pty", line.as_bytes())
                .expect("write burst line");
        }

        resize_task.await.expect("100 resizes must not deadlock");

        let mut collected = String::new();
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        while tokio::time::Instant::now() < deadline {
            if let Ok(Some(PtyControlFrame::Output { bytes, .. })) =
                tokio::time::timeout(Duration::from_millis(150), attached.rx.recv()).await
            {
                collected.push_str(&String::from_utf8_lossy(&bytes));
                if collected.contains("http://localhost:5173/")
                    && collected.contains("PTY_BURST_19")
                    && pid_file.exists()
                {
                    break;
                }
            }
        }

        assert!(
            collected.contains("http://localhost:5173/"),
            "expected localhost dev URL in PTY output, got: {collected}"
        );
        assert!(
            collected.contains("PTY_BURST_19"),
            "expected burst output after 100 concurrent resizes"
        );

        let grandchild_pid: u32 = std::fs::read_to_string(&pid_file)
            .expect("read grandchild pid")
            .trim()
            .parse()
            .expect("parse grandchild pid");
        assert!(
            is_pid_alive(grandchild_pid),
            "grandchild sleep process {grandchild_pid} should be alive before PTY close"
        );

        // Close PTY -> ProcessTreeGuard must atomically reap both shell and background grandchild!
        assert!(mgr.close_session("task-real-pty"));
        tokio::time::sleep(Duration::from_millis(80)).await;
        assert!(
            !is_pid_alive(grandchild_pid),
            "grandchild process {grandchild_pid} leaked after PTY close!"
        );

        let _ = std::fs::remove_dir_all(&temp_dir);
    }
}
