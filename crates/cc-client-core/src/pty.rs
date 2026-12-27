//! Desktop zero-JSON-overhead PTY binary channel bridge & `SR-10` idle RSS probe (`S-15`).
//!
//! Designed to bind `StreamKind::Pty = 3` frames directly to a Tauri v2 `tauri::ipc::Channel`
//! raw-byte sink (`Vec<u8>`) without JSON/base64 stringification of high-frequency terminal output,
//! enforcing a client-side `16 ms` coalescing frame budget (`32 KiB` cap) and verifying idle RSS
//! stays strictly `< 80 MiB` (`SR-10`).

use cc_protocol::{AppError, PtyControlFrame};
use std::collections::VecDeque;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::mpsc;

/// Client-side `60fps` frame coalescing window matching Host pacing (`16 ms`).
pub const DESKTOP_PTY_FRAME_INTERVAL: Duration = Duration::from_millis(16);
/// Hard cap on raw terminal bytes delivered in a single IPC channel flush (`32 KiB`).
pub const DESKTOP_PTY_MAX_BATCH_BYTES: usize = 32 * 1024;
/// `SR-10` idle resident RSS ceiling for the Desktop core (`80 MiB`).
pub const SR10_IDLE_RSS_LIMIT_BYTES: u64 = 80 * 1024 * 1024;

/// Binary-first payload delivered directly across `tauri::ipc::Channel` to the WebView.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DesktopPtyChannelEvent {
    /// Raw UTF-8/VT100 bytes delivered without JSON wrapping of byte arrays.
    Data {
        task_id: String,
        bytes: Vec<u8>,
        dropped_bytes: u64,
        shared_client_count: u32,
        is_replay: bool,
    },
    Exited {
        task_id: String,
        exit_code: Option<i32>,
    },
    SpawnFailed {
        task_id: String,
        error: AppError,
    },
}

/// Sink abstraction mirroring Tauri v2 `tauri::ipc::Channel::send` for raw binary PTY delivery.
pub type DesktopPtyChannelSink = Arc<dyn Fn(DesktopPtyChannelEvent) + Send + Sync>;

/// Coalesces inbound `PtyControlFrame` stream frames onto a strict `16 ms` (`60fps`) IPC cadence.
pub struct DesktopPtyChannelBridge {
    interval: Duration,
    max_batch_bytes: usize,
}

impl Default for DesktopPtyChannelBridge {
    fn default() -> Self {
        Self::new()
    }
}

impl DesktopPtyChannelBridge {
    pub fn new() -> Self {
        Self {
            interval: DESKTOP_PTY_FRAME_INTERVAL,
            max_batch_bytes: DESKTOP_PTY_MAX_BATCH_BYTES,
        }
    }

    pub fn with_interval(mut self, interval: Duration) -> Self {
        self.interval = interval.max(Duration::from_millis(1));
        self
    }

    /// Pumps `StreamKind::Pty` frames from `rx` to `sink`, coalescing high-frequency bursts into
    /// bounded `<= 32 KiB` binary batches at `<= 1` flush per `16 ms` so the WebView main thread
    /// never suffers `> 16 ms` stalls (`SR-10`).
    pub fn spawn_pump(
        &self,
        mut rx: mpsc::Receiver<PtyControlFrame>,
        sink: DesktopPtyChannelSink,
    ) -> tokio::task::JoinHandle<()> {
        let interval = self.interval;
        let max_batch_bytes = self.max_batch_bytes;

        tokio::spawn(async move {
            let mut pending = VecDeque::<u8>::with_capacity(max_batch_bytes);
            let mut pending_task_id = String::new();
            let mut pending_dropped = 0u64;
            let mut pending_shared = 1u32;
            let mut last_flush = Instant::now()
                .checked_sub(interval)
                .unwrap_or_else(Instant::now);

            let flush = |pending: &mut VecDeque<u8>,
                         pending_task_id: &str,
                         pending_dropped: &mut u64,
                         pending_shared: u32,
                         last_flush: &mut Instant| {
                if pending.is_empty() && *pending_dropped == 0 {
                    return;
                }
                let mut out = Vec::with_capacity(pending.len());
                let (a, b) = pending.as_slices();
                out.extend_from_slice(a);
                out.extend_from_slice(b);
                pending.clear();
                let dropped = std::mem::take(pending_dropped);
                *last_flush = Instant::now();
                sink(DesktopPtyChannelEvent::Data {
                    task_id: pending_task_id.to_owned(),
                    bytes: out,
                    dropped_bytes: dropped,
                    shared_client_count: pending_shared,
                    is_replay: false,
                });
            };

            loop {
                if pending.is_empty() {
                    let Some(frame) = rx.recv().await else {
                        break;
                    };
                    match frame {
                        PtyControlFrame::Output {
                            task_id,
                            bytes,
                            dropped_bytes,
                            shared_client_count,
                            is_replay,
                        } => {
                            if is_replay {
                                sink(DesktopPtyChannelEvent::Data {
                                    task_id,
                                    bytes,
                                    dropped_bytes,
                                    shared_client_count,
                                    is_replay: true,
                                });
                                continue;
                            }
                            pending_task_id = task_id;
                            pending_shared = shared_client_count.max(1);
                            pending_dropped = pending_dropped.saturating_add(dropped_bytes);
                            push_bounded_tail(&mut pending, &bytes, max_batch_bytes, &mut pending_dropped);
                            if last_flush.elapsed() >= interval {
                                flush(
                                    &mut pending,
                                    &pending_task_id,
                                    &mut pending_dropped,
                                    pending_shared,
                                    &mut last_flush,
                                );
                            }
                        }
                        PtyControlFrame::Exited { task_id, exit_code } => {
                            sink(DesktopPtyChannelEvent::Exited { task_id, exit_code });
                        }
                        PtyControlFrame::SpawnFailed { task_id, error } => {
                            sink(DesktopPtyChannelEvent::SpawnFailed { task_id, error });
                        }
                        PtyControlFrame::Open { .. }
                        | PtyControlFrame::Input { .. }
                        | PtyControlFrame::Resize { .. }
                        | PtyControlFrame::SetPaused { .. }
                        | PtyControlFrame::Close { .. } => {}
                    }
                } else {
                    let remaining = interval.saturating_sub(last_flush.elapsed());
                    tokio::select! {
                        biased;
                        maybe = rx.recv() => {
                            let Some(frame) = maybe else {
                                flush(
                                    &mut pending,
                                    &pending_task_id,
                                    &mut pending_dropped,
                                    pending_shared,
                                    &mut last_flush,
                                );
                                break;
                            };
                            match frame {
                                PtyControlFrame::Output {
                                    task_id,
                                    bytes,
                                    dropped_bytes,
                                    shared_client_count,
                                    is_replay,
                                } => {
                                    if is_replay {
                                        flush(
                                            &mut pending,
                                            &pending_task_id,
                                            &mut pending_dropped,
                                            pending_shared,
                                            &mut last_flush,
                                        );
                                        sink(DesktopPtyChannelEvent::Data {
                                            task_id,
                                            bytes,
                                            dropped_bytes,
                                            shared_client_count,
                                            is_replay: true,
                                        });
                                        continue;
                                    }
                                    pending_task_id = task_id;
                                    pending_shared = shared_client_count.max(1);
                                    pending_dropped = pending_dropped.saturating_add(dropped_bytes);
                                    push_bounded_tail(&mut pending, &bytes, max_batch_bytes, &mut pending_dropped);
                                }
                                PtyControlFrame::Exited { task_id, exit_code } => {
                                    flush(
                                        &mut pending,
                                        &pending_task_id,
                                        &mut pending_dropped,
                                        pending_shared,
                                        &mut last_flush,
                                    );
                                    sink(DesktopPtyChannelEvent::Exited { task_id, exit_code });
                                }
                                PtyControlFrame::SpawnFailed { task_id, error } => {
                                    flush(
                                        &mut pending,
                                        &pending_task_id,
                                        &mut pending_dropped,
                                        pending_shared,
                                        &mut last_flush,
                                    );
                                    sink(DesktopPtyChannelEvent::SpawnFailed { task_id, error });
                                }
                                PtyControlFrame::Open { .. }
                                | PtyControlFrame::Input { .. }
                                | PtyControlFrame::Resize { .. }
                                | PtyControlFrame::SetPaused { .. }
                                | PtyControlFrame::Close { .. } => {}
                            }
                        }
                        _ = tokio::time::sleep(remaining) => {
                            flush(
                                &mut pending,
                                &pending_task_id,
                                &mut pending_dropped,
                                pending_shared,
                                &mut last_flush,
                            );
                        }
                    }
                }
            }
        })
    }
}

fn push_bounded_tail(
    pending: &mut VecDeque<u8>,
    bytes: &[u8],
    cap: usize,
    dropped_bytes: &mut u64,
) {
    if bytes.is_empty() {
        return;
    }
    let mut truncated_front = false;
    if bytes.len() >= cap {
        let prev = pending.len() as u64;
        let head = (bytes.len() - cap) as u64;
        pending.clear();
        pending.extend(&bytes[bytes.len() - cap..]);
        *dropped_bytes = dropped_bytes.saturating_add(prev).saturating_add(head);
        truncated_front = prev > 0 || head > 0;
    } else {
        let overflow = (pending.len() + bytes.len()).saturating_sub(cap);
        if overflow > 0 {
            pending.drain(..overflow);
            *dropped_bytes = dropped_bytes.saturating_add(overflow as u64);
            truncated_front = true;
        }
        pending.extend(bytes);
    }

    if truncated_front {
        // Align front to a UTF-8 codepoint boundary (drop up to 3 leading continuation bytes 10xxxxxx).
        for _ in 0..3 {
            let Some(&first) = pending.front() else {
                break;
            };
            if (first & 0b1100_0000) == 0b1000_0000 {
                pending.pop_front();
                *dropped_bytes = dropped_bytes.saturating_add(1);
            } else {
                break;
            }
        }
    }
}

#[cfg(any(windows, test))]
pub(crate) fn parse_tasklist_csv_rss_bytes(csv: &str) -> Option<u64> {
    for line in csv.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || !trimmed.contains("\",\"") {
            continue;
        }
        let (_, last_col) = trimmed.rsplit_once("\",\"")?;
        let cleaned = last_col.trim().trim_matches('"').trim();
        let digits: String = cleaned.chars().filter(|c| c.is_ascii_digit()).collect();
        if digits.is_empty() {
            continue;
        }
        let kb: u64 = digits.parse().ok()?;
        if kb > 0 {
            return kb.checked_mul(1024);
        }
    }
    None
}

/// Queries the current process Resident Set Size (RSS) in bytes (`SR-10` `< 80 MiB` gate).
pub fn current_process_rss_bytes() -> Option<u64> {
    #[cfg(unix)]
    {
        let pid = std::process::id().to_string();
        let out = std::process::Command::new("ps")
            .args(["-o", "rss=", "-p", &pid])
            .env("LC_ALL", "C")
            .output()
            .ok()?;
        if !out.status.success() {
            return None;
        }
        let kb: u64 = String::from_utf8_lossy(&out.stdout).trim().parse().ok()?;
        Some(kb.saturating_mul(1024))
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let filter = format!("PID eq {}", std::process::id());
        let out = std::process::Command::new("tasklist.exe")
            .args(["/FI", &filter, "/FO", "CSV", "/NH"])
            .stdin(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .creation_flags(0x0800_0000)
            .output()
            .ok()?;
        if !out.status.success() {
            return None;
        }
        parse_tasklist_csv_rss_bytes(&String::from_utf8_lossy(&out.stdout))
    }
    #[cfg(not(any(unix, windows)))]
    {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::WarmedSyntaxHighlighter;
    use std::sync::Mutex;

    #[tokio::test]
    async fn desktop_pty_channel_bridge_coalesces_bursts_at_16ms_with_tail_preserved() {
        let (tx, rx) = mpsc::channel(64);
        let received = Arc::new(Mutex::new(Vec::<DesktopPtyChannelEvent>::new()));
        let rec_clone = Arc::clone(&received);
        let bridge = DesktopPtyChannelBridge::new().with_interval(Duration::from_millis(16));
        let handle = bridge.spawn_pump(
            rx,
            Arc::new(move |ev| {
                rec_clone.lock().unwrap().push(ev);
            }),
        );

        // Push 10 rapid 8 KiB bursts containing multi-byte UTF-8 (80 KiB > 32 KiB cap) + tail marker.
        let utf8_unit = "终端洪流🚀";
        let utf8_burst: Vec<u8> = utf8_unit.as_bytes().iter().copied().cycle().take(8 * 1024).collect();
        for _ in 0..10 {
            tx.send(PtyControlFrame::Output {
                task_id: "task-15".into(),
                bytes: utf8_burst.clone(),
                dropped_bytes: 0,
                shared_client_count: 1,
                is_replay: false,
            })
            .await
            .unwrap();
        }
        tx.send(PtyControlFrame::Output {
            task_id: "task-15".into(),
            bytes: b"END_TAIL_OK".to_vec(),
            dropped_bytes: 0,
            shared_client_count: 1,
            is_replay: false,
        })
        .await
        .unwrap();
        tx.send(PtyControlFrame::Exited {
            task_id: "task-15".into(),
            exit_code: Some(0),
        })
        .await
        .unwrap();
        drop(tx);
        handle.await.unwrap();

        let events = received.lock().unwrap();
        assert!(
            events.len() <= 4,
            "expected coalesced frames, got {} events",
            events.len()
        );
        for ev in events.iter() {
            if let DesktopPtyChannelEvent::Data { bytes, .. } = ev
                && let Some(&first) = bytes.first()
            {
                assert_ne!(
                    first & 0b1100_0000,
                    0b1000_0000,
                    "coalesced truncated batch must never start on a UTF-8 continuation byte"
                );
            }
        }
        let has_tail = events.iter().any(|ev| match ev {
            DesktopPtyChannelEvent::Data { bytes, .. } => {
                String::from_utf8_lossy(bytes).contains("END_TAIL_OK")
            }
            _ => false,
        });
        assert!(has_tail, "coalesced batch must preserve tail marker");
        assert!(matches!(
            events.last(),
            Some(DesktopPtyChannelEvent::Exited {
                exit_code: Some(0),
                ..
            })
        ));
    }

    #[test]
    fn s15_sr10_idle_resident_rss_under_80mb() {
        // Warm syntax highlighter + instantiate DesktopPtyChannelBridge (lazy PTY idle).
        let _highlighter = WarmedSyntaxHighlighter::spawn_background_warmup();
        let _pty_bridge = DesktopPtyChannelBridge::new();

        if let Some(rss_bytes) = current_process_rss_bytes() {
            assert!(
                rss_bytes < SR10_IDLE_RSS_LIMIT_BYTES,
                "SR-10 violation: idle RSS {} MiB exceeded 80 MiB limit",
                rss_bytes as f64 / (1024.0 * 1024.0)
            );
        }
    }

    #[test]
    fn parse_tasklist_csv_rss_bytes_handles_en_and_localized_windows_output() {
        assert_eq!(
            parse_tasklist_csv_rss_bytes(
                "\"cc-desktop.exe\",\"4321\",\"Console\",\"1\",\"29,412 K\"\r\n"
            ),
            Some(29_412 * 1024)
        );
        assert_eq!(
            parse_tasklist_csv_rss_bytes(
                "\"cc-desktop.exe\",\"4321\",\"Services\",\"0\",\"31 200 Ko\"\n"
            ),
            Some(31_200 * 1024)
        );
        assert_eq!(
            parse_tasklist_csv_rss_bytes(
                "INFO: No tasks are running which match the specified criteria.\r\n"
            ),
            None
        );
    }
}
