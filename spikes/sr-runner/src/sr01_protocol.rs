use anyhow::{Result, bail};
use ruzstd::decoding::StreamingDecoder;
use serde::{Deserialize, Serialize};
use std::io::Read;
use std::time::Instant;
use ts_rs::TS;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct WireEventV1 {
    pub host_id: String,
    pub seq: u64,
    pub task_id: String,
    pub kind: String,
    pub payload: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct WireEventV2 {
    pub host_id: String,
    pub seq: u64,
    pub task_id: String,
    pub kind: String,
    pub payload: String,
    #[serde(default)]
    pub harness: Option<String>,
    #[serde(default)]
    pub cost_usd: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum WireEnvelope {
    StreamEvent {
        event: WireEventV2,
        compressed: bool,
    },
    ApprovalDecision {
        approval_id: String,
        approved: bool,
        updated_input_json: Option<String>,
    },
    OfflineMailboxAck {
        cmd_id: String,
        host_id: String,
        signature_hex: String,
    },
}

pub struct Sr01Report {
    pub named_v1_to_v2_ok: bool,
    pub named_v2_to_v1_ok: bool,
    pub positional_v2_to_v1_failed: bool,
    pub events_count: usize,
    pub plain_json_bytes: usize,
    pub json_zstd_bytes: usize,
    pub msgpack_raw_bytes: usize,
    pub msgpack_zstd_bytes: usize,
    pub reduction_pct: f64,
    pub encode_compress_ms: f64,
    pub decompress_decode_ms: f64,
    pub ruzstd_interop_ok: bool,
    pub ts_rs_exported_len: usize,
    pub ts_rs_sample: String,
}

pub fn run() -> Result<Sr01Report> {
    // 1. Forward & Backward schema evolution check: to_vec_named vs positional to_vec
    let v1 = WireEventV1 {
        host_id: "host-mac-01".into(),
        seq: 42,
        task_id: "task-0194".into(),
        kind: "agent_delta".into(),
        payload: "重构 Worktree 隔离层并补充单测".into(),
    };
    let v2 = WireEventV2 {
        host_id: "host-mac-01".into(),
        seq: 42,
        task_id: "task-0194".into(),
        kind: "agent_delta".into(),
        payload: "重构 Worktree 隔离层并补充单测".into(),
        harness: Some("agy-acp".into()),
        cost_usd: Some(0.0142),
    };

    // Note: WireEventV2 uses camelCase for TS export, so use a dedicated snake_case pair for v1<->v2 evolution proof.
    #[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
    struct EvoV1 {
        host_id: String,
        seq: u64,
        task_id: String,
        payload: String,
    }
    #[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
    struct EvoV2 {
        host_id: String,
        seq: u64,
        task_id: String,
        payload: String,
        #[serde(default)]
        harness: Option<String>,
        #[serde(default)]
        cost_usd: Option<f64>,
    }

    let evo_v1 = EvoV1 {
        host_id: v1.host_id.clone(),
        seq: v1.seq,
        task_id: v1.task_id.clone(),
        payload: v1.payload.clone(),
    };
    let evo_v2 = EvoV2 {
        host_id: v2.host_id.clone(),
        seq: v2.seq,
        task_id: v2.task_id.clone(),
        payload: v2.payload.clone(),
        harness: v2.harness.clone(),
        cost_usd: v2.cost_usd,
    };

    // Named map encoding: forward (V1 -> V2) and backward (V2 -> V1) both succeed
    let v1_named = rmp_serde::to_vec_named(&evo_v1)?;
    let v1_as_v2: EvoV2 = rmp_serde::from_slice(&v1_named)?;
    let named_v1_to_v2_ok = v1_as_v2.host_id == evo_v1.host_id
        && v1_as_v2.seq == evo_v1.seq
        && v1_as_v2.harness.is_none()
        && v1_as_v2.cost_usd.is_none();

    let v2_named = rmp_serde::to_vec_named(&evo_v2)?;
    let v2_as_v1: EvoV1 = rmp_serde::from_slice(&v2_named)?;
    let named_v2_to_v1_ok = v2_as_v1 == evo_v1;

    // Positional array encoding: V2 -> V1 MUST fail because array arity differs (6 vs 4)
    let v2_pos = rmp_serde::to_vec(&evo_v2)?;
    let positional_v2_to_v1_failed = rmp_serde::from_slice::<EvoV1>(&v2_pos).is_err();

    if !named_v1_to_v2_ok || !named_v2_to_v1_ok || !positional_v2_to_v1_failed {
        bail!(
            "SR-01 schema evolution gate failed: v1->v2={named_v1_to_v2_ok}, v2->v1={named_v2_to_v1_ok}, pos_fail={positional_v2_to_v1_failed}"
        );
    }

    // 2. 10,000 realistic streaming agent events benchmark
    let events_count = 10_000usize;
    let mut events = Vec::with_capacity(events_count);
    for i in 0..events_count {
        let kind = match i % 4 {
            0 => "agent_delta",
            1 => "tool_call",
            2 => "tool_result",
            _ => "diff_hunk",
        };
        let payload = match i % 4 {
            0 => format!(
                "正在分析模块 crates/cc-daemon/src/task_{}.rs 的无损热切换状态机与孙进程回收链路 (step #{})",
                i % 32,
                i
            ),
            1 => format!(
                "{{\"tool\":\"run_command\",\"cmd\":\"cargo test -p cc-daemon --test worktree_{}\",\"cwd\":\"/workspace/wt-{}\"}}",
                i % 16,
                i % 8
            ),
            2 => format!(
                "running 12 tests\ntest worktree::test_isolation_{} ... ok\ntest result: ok. 12 passed; 0 failed; finished in 0.04s",
                i % 16
            ),
            _ => format!(
                "@@ -120,6 +120,9 @@ impl TaskActor {{\n-    self.kill_direct_child();\n+    self.kill_process_group(pgid)?;\n+    // seq={}\n",
                i
            ),
        };
        events.push(WireEventV2 {
            host_id: "host-mac-studio-01".into(),
            seq: (i + 1) as u64,
            task_id: format!("task-0194-{:02}", i % 10),
            kind: kind.into(),
            payload,
            harness: Some(match i % 3 {
                0 => "claude-code",
                1 => "codex-app-server",
                _ => "agy-acp",
            }
            .into()),
            cost_usd: if i % 20 == 0 { Some(0.0035) } else { None },
        });
    }

    let plain_json = serde_json::to_vec(&events)?;
    let plain_json_bytes = plain_json.len();
    let json_zstd = zstd::bulk::compress(&plain_json, 3)?;
    let json_zstd_bytes = json_zstd.len();

    let t_enc = Instant::now();
    let msgpack_raw = rmp_serde::to_vec_named(&events)?;
    let msgpack_zstd = zstd::bulk::compress(&msgpack_raw, 3)?;
    let encode_compress_ms = t_enc.elapsed().as_secs_f64() * 1000.0;

    let msgpack_raw_bytes = msgpack_raw.len();
    let msgpack_zstd_bytes = msgpack_zstd.len();
    let reduction_pct = (1.0 - (msgpack_zstd_bytes as f64 / plain_json_bytes as f64)) * 100.0;

    // 3. Native zstd -> pure-Rust ruzstd byte-for-byte interop (exact sr-wasm decode pipeline)
    let t_dec = Instant::now();
    let mut decoder = StreamingDecoder::new(msgpack_zstd.as_slice())?;
    let mut decompressed = Vec::with_capacity(msgpack_raw_bytes);
    decoder.read_to_end(&mut decompressed)?;
    let decoded_events: Vec<WireEventV2> = rmp_serde::from_slice(&decompressed)?;
    let decompress_decode_ms = t_dec.elapsed().as_secs_f64() * 1000.0;

    let ruzstd_interop_ok =
        decompressed == msgpack_raw && decoded_events.len() == events_count && decoded_events[9999] == events[9999];

    if reduction_pct < 60.0 {
        bail!("SR-01 Pass Gate FAILED: compression reduction {reduction_pct:.2}% < 60%");
    }
    if !ruzstd_interop_ok {
        bail!("SR-01 Pass Gate FAILED: native zstd -> ruzstd round-trip mismatch");
    }

    // 4. ts-rs 12.0.1 TypeScript declaration generation (Fallback for specta 2.0.0-rc.29 Rust 1.95 MSRV)
    let ts_cfg = ts_rs::Config::default();
    let ts_event = WireEventV2::export_to_string(&ts_cfg)?;
    let ts_env = WireEnvelope::export_to_string(&ts_cfg)?;
    let combined_ts = format!("{ts_event}\n{ts_env}");
    if !combined_ts.contains("WireEventV2") || !combined_ts.contains("WireEnvelope") {
        bail!("SR-01 ts-rs TypeScript export missing expected symbols");
    }

    Ok(Sr01Report {
        named_v1_to_v2_ok,
        named_v2_to_v1_ok,
        positional_v2_to_v1_failed,
        events_count,
        plain_json_bytes,
        json_zstd_bytes,
        msgpack_raw_bytes,
        msgpack_zstd_bytes,
        reduction_pct,
        encode_compress_ms,
        decompress_decode_ms,
        ruzstd_interop_ok,
        ts_rs_exported_len: combined_ts.len(),
        ts_rs_sample: ts_env.lines().take(6).collect::<Vec<_>>().join(" "),
    })
}
