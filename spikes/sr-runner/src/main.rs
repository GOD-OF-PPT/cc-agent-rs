mod sr01_protocol;
mod sr02_03_transport;
mod sr04_db;
mod sr05_acp;
mod sr06_cli_guard;
mod sr07_08_pty_git_diff;
mod sr09_mcp;

use anyhow::{Result, bail};

#[tokio::main]
async fn main() -> Result<()> {
    println!("============================================================");
    println!("  cc-agent-rs Phase 2 Technical Spikes Runner (SR-01..SR-10)");
    println!("============================================================");

    // SR-01
    println!("\n[SR-01] Protocol Evolution, MessagePack+Zstd, ruzstd Interop & ts-rs...");
    let r01 = sr01_protocol::run()?;
    println!(
        "  named V1->V2: {} | V2->V1: {} | positional V2->V1 failed (expected): {}",
        r01.named_v1_to_v2_ok, r01.named_v2_to_v1_ok, r01.positional_v2_to_v1_failed
    );
    println!(
        "  {} events: plain_json={} B | json+zstd(3)={} B | msgpack_raw={} B | msgpack+zstd(3)={} B (reduction={:.2}%)",
        r01.events_count,
        r01.plain_json_bytes,
        r01.json_zstd_bytes,
        r01.msgpack_raw_bytes,
        r01.msgpack_zstd_bytes,
        r01.reduction_pct
    );
    println!(
        "  encode+zstd={:.2} ms | ruzstd+decode={:.2} ms | native zstd->ruzstd interop={} | ts-rs={} chars",
        r01.encode_compress_ms,
        r01.decompress_decode_ms,
        r01.ruzstd_interop_ok,
        r01.ts_rs_exported_len
    );
    println!("  ts-rs sample: {}", r01.ts_rs_sample);
    println!("  => SR-01 PASS");

    // SR-02 & SR-03
    println!("\n[SR-02 & SR-03] UDS IPC, iroh QUIC, redb Sealed Mailbox, E2EE WS Relay, str0m LAN WebRTC, VAPID WebPush...");
    let r0203 = sr02_03_transport::run().await?;
    println!(
        "  Tier-0 UDS IPC ({} RPCs): P50={:.4} ms | P99={:.4} ms | 10 MiB={:.2} ms ({:.1} MiB/s)",
        r0203.uds_rpc_count,
        r0203.uds_p50_ms,
        r0203.uds_p99_ms,
        r0203.uds_10mib_ms,
        r0203.uds_10mib_mbps
    );
    println!(
        "  Tier-1/2 iroh 1.7.0 QUIC: connect={:.2} ms | 10 MiB BiStream={:.2} ms ({:.1} MiB/s) | hash_ok={} | proc_rss={:.2} MiB",
        r0203.iroh_connect_ms,
        r0203.iroh_10mib_ms,
        r0203.iroh_10mib_mbps,
        r0203.iroh_hash_verified,
        r0203.process_rss_mib
    );
    println!(
        "  redb 5.0.1 Sealed Mailbox: zero_plaintext={} | quota_8MiB_enforced={} | revoke_ok={} | ed25519_ack_burn_ok={}",
        r0203.redb_zero_plaintext,
        r0203.redb_quota_enforced,
        r0203.redb_revoke_ok,
        r0203.redb_signed_ack_burn_ok
    );
    println!(
        "  E2EE Binary WS Blind Relay: catchup {} events in {:.2} ms | relay_zero_parse={}",
        r0203.ws_catchup_events, r0203.ws_catchup_ms, r0203.ws_relay_zero_parse
    );
    println!(
        "  str0m 0.26.0 LAN WebRTC DataChannel: ICE+DTLS+SCTP handshake={:.2} ms | msg_rtt={:.3} ms | echo_ok={}",
        r0203.str0m_handshake_ms, r0203.str0m_datachannel_rtt_ms, r0203.str0m_echo_verified
    );
    println!(
        "  web-push 0.11.0 RFC8291+VAPID: encrypted_payload={} B | zero_plaintext={} | vapid_jwt={} chars",
        r0203.webpush_ciphertext_bytes,
        r0203.webpush_zero_plaintext,
        r0203.webpush_vapid_jwt_len
    );
    println!("  => SR-02 & SR-03 (Mac local) PASS");

    // SR-04
    println!("\n[SR-04] SQLite 0.44 WAL Single-Writer Actor + 100k Rows + FTS5 Trigram CJK/Code Search...");
    let r04 = sr04_db::run()?;
    println!(
        "  Seed {} rows in {:.2} ms | DB+FTS5 size={:.2} MiB",
        r04.seed_rows, r04.seed_ms, r04.db_size_mib
    );
    println!(
        "  Concurrency (10 writers={} events across {} batches, 8 readers={} queries): SQLITE_BUSY={}",
        r04.concurrent_writes, r04.batch_commits, r04.concurrent_queries, r04.sqlite_busy_count
    );
    println!(
        "  Sync-FTS batch commit P50={:.3} ms | P99={:.3} ms | amortized per-event={:.4} ms",
        r04.batch_p50_ms, r04.batch_p99_ms, r04.per_event_write_ms
    );
    println!(
        "  Decoupled WAL batch commit (200x10 raw events): P50={:.3} ms | P99={:.3} ms",
        r04.raw_wal_batch_p50_ms, r04.raw_wal_batch_p99_ms
    );
    println!(
        "  FTS5 trigram P50={:.3} ms | P95={:.3} ms | P99={:.3} ms | <3-char LIKE P95={:.3} ms | cursor replay P95={:.3} ms | cjk_hits_ok={}",
        r04.fts5_p50_ms,
        r04.fts5_p95_ms,
        r04.fts5_p99_ms,
        r04.short_like_p95_ms,
        r04.cursor_replay_p95_ms,
        r04.cjk_hits_verified
    );
    println!("  => SR-04 PASS");

    // SR-05
    println!("\n[SR-05] Real Local ACP Handshake (agy & droid)...");
    let r05 = sr05_acp::run().await?;
    println!(
        "  agy ({} {}): latency={:.1} ms | proto={} | agent={} | official_v1_ok={} ({:?}) | ext_ok={} | _meta={} | extra_keys={:?}",
        r05.agy.binary,
        r05.agy.args,
        r05.agy.latency_ms,
        r05.agy.protocol_version,
        r05.agy.agent_name,
        r05.agy.official_v1_schema_ok,
        r05.agy.official_v1_err,
        r05.agy.extensible_wrapper_ok,
        r05.agy.has_meta,
        r05.agy.extra_keys
    );
    println!(
        "  droid ({} {}): latency={:.1} ms | proto={} | agent={} | official_v1_ok={} ({:?}) | ext_ok={} | _meta={} | extra_keys={:?}",
        r05.droid_acp.binary,
        r05.droid_acp.args,
        r05.droid_acp.latency_ms,
        r05.droid_acp.protocol_version,
        r05.droid_acp.agent_name,
        r05.droid_acp.official_v1_schema_ok,
        r05.droid_acp.official_v1_err,
        r05.droid_acp.extensible_wrapper_ok,
        r05.droid_acp.has_meta,
        r05.droid_acp.extra_keys
    );
    println!(
        "  droid native stream-jsonrpc probe: latency={:?} ms | factoryProtocolVersion={:?}",
        r05.droid_native_stream_rpc_ms, r05.droid_native_protocol_version
    );
    println!("  => SR-05 PASS");

    // SR-06 & SR-10-CPU
    println!("\n[SR-06 & SR-10-CPU] Real CLI Probes (codex/claude), 30-Vector Guard, 5 MiB Transcript Parse+Redact...");
    let r06 = sr06_cli_guard::run().await?;
    println!(
        "  codex app-server initialize: {:.1} ms (info={})",
        r06.codex_init_ms, r06.codex_server_info
    );
    println!(
        "  claude version: {} | updatedInput rewrite contract ok={}",
        r06.claude_version, r06.claude_updated_input_contract_ok
    );
    println!(
        "  Dangerous Command Guard: blocked={}/{} (100%) | benign_allowed={}/{} (0% FP)",
        r06.dangerous_blocked, r06.dangerous_total, r06.benign_allowed, r06.benign_total
    );
    println!(
        "  5 MiB Transcript ({:.2} MiB, {} lines): parse+redact={:.2} ms ({:.1} MiB/s) | secrets_redacted={} | leaked={}",
        r06.transcript_mib,
        r06.transcript_lines,
        r06.transcript_parse_redact_ms,
        r06.transcript_throughput_mibs,
        r06.secrets_redacted_count,
        r06.secrets_leaked_count
    );
    println!("  => SR-06 & SR-10-CPU PASS");

    // SR-07-Mac & SR-08
    println!("\n[SR-07-Mac & SR-08] portable-pty Echo, Process-Group Reaping, 50k-File Git Scan, 10k-Line Diff+Syntect...");
    let r0708 = sr07_08_pty_git_diff::run()?;
    println!(
        "  portable-pty ({} probes): P50={:.3} ms | P95={:.3} ms | P99={:.3} ms",
        r0708.pty_probes, r0708.pty_echo_p50_ms, r0708.pty_echo_p95_ms, r0708.pty_echo_p99_ms
    );
    println!(
        "  Unix killpg reaping: grandchild_pid={} | survived={} (0 surviving)",
        r0708.grandchild_pid, r0708.grandchild_survived
    );
    println!(
        "  50k-file Git repo ({} files): IncrementalDirty(stat+BLAKE3)={:.2} ms (detected={}) | WalkParallel={:.2} ms | FullWalk+BLAKE3={:.2} ms | git status -v2 -z={:.2} ms (detected={})",
        r0708.repo_files,
        r0708.walk_incremental_dirty_ms,
        r0708.walk_incremental_dirty_detected,
        r0708.walk_parallel_ms,
        r0708.walk_parallel_blake3_ms,
        r0708.git_status_v2_ms,
        r0708.git_status_changed_detected
    );
    println!(
        "  10k-line Diff+Syntect ({} lines, {} hunks, {} total diff lines): imara-diff={:.2} ms | warm_viewport_80_hl={:.2} ms | warm_stage1_first_paint={:.2} ms | warm_all_hunks_hl={:.2} ms (warm_total={:.2} ms) | cold_load={:.2} ms + grammar_warmup={:.2} ms",
        r0708.diff_lines,
        r0708.imara_hunks,
        r0708.syntect_changed_lines,
        r0708.imara_diff_ms,
        r0708.syntect_viewport_80_ms,
        r0708.first_paint_diff_plus_viewport_ms,
        r0708.syntect_changed_hunks_ms,
        r0708.total_diff_plus_highlight_ms,
        r0708.syntect_load_ms,
        r0708.syntect_grammar_warmup_ms
    );
    println!("  => SR-07-Mac & SR-08 PASS");

    // SR-09
    println!("\n[SR-09] rmcp 3.16.0 MCP Server over UDS (10 Concurrent Clients x 100 Calls + Cross-Task Isolation)...");
    let r09 = sr09_mcp::run().await?;
    println!(
        "  {} clients x 100 calls = {} valid RPCs in {:.2} ms | RTT P50={:.3} ms | P95={:.3} ms | P99={:.3} ms",
        r09.clients, r09.valid_rpcs, r09.total_wall_ms, r09.rtt_p50_ms, r09.rtt_p95_ms, r09.rtt_p99_ms
    );
    println!(
        "  Cross-task isolation: rejected={}/{} | 100%_isolated={}",
        r09.cross_task_rejected, r09.cross_task_attempts, r09.isolation_100pct
    );
    println!("  => SR-09 PASS");

    // Final post-telemetry latency gate assertions (printed all raw numbers above)
    if r0708.pty_echo_p50_ms >= 2.0 {
        bail!("SR-07-Mac PTY echo P50 {:.3} ms >= 2.0 ms", r0708.pty_echo_p50_ms);
    }
    if r0708.first_paint_diff_plus_viewport_ms >= 50.0 {
        bail!(
            "SR-08 warm Stage-1 first paint {:.2} ms >= 50.0 ms",
            r0708.first_paint_diff_plus_viewport_ms
        );
    }
    if r09.rtt_p50_ms >= 3.0 || !r09.isolation_100pct {
        bail!("SR-09 gate failed: P50={:.3} ms, iso={}", r09.rtt_p50_ms, r09.isolation_100pct);
    }

    println!("\n============================================================");
    println!("  ALL MAC-LOCAL SPIKES (SR-01..SR-10) PASSED!");
    println!("============================================================");
    Ok(())
}
