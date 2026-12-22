use agent_client_protocol_schema::v1::InitializeResponse as AcpV1InitResponse;
use anyhow::{Result, anyhow, bail};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::process::Stdio;
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;

#[derive(Debug, Deserialize)]
struct ExtensibleAcpInit {
    #[serde(rename = "protocolVersion")]
    protocol_version: Value,
    #[serde(rename = "agentInfo", default)]
    agent_info: Option<Value>,
    #[serde(rename = "agentCapabilities", default)]
    agent_capabilities: Option<Value>,
    #[serde(rename = "_meta", default)]
    meta: Option<Value>,
    #[serde(flatten)]
    extra: BTreeMap<String, Value>,
}

pub struct AcpProbeOutcome {
    pub name: String,
    pub binary: String,
    pub args: String,
    pub latency_ms: f64,
    pub official_v1_schema_ok: bool,
    pub official_v1_err: Option<String>,
    pub extensible_wrapper_ok: bool,
    pub protocol_version: String,
    pub agent_name: String,
    pub has_meta: bool,
    pub extra_keys: Vec<String>,
}

pub struct Sr05Report {
    pub agy: AcpProbeOutcome,
    pub droid_acp: AcpProbeOutcome,
    pub droid_native_stream_rpc_ms: Option<f64>,
    pub droid_native_protocol_version: Option<String>,
}

async fn probe_acp_binary(name: &str, binary: &str, args: &[&str], timeout_secs: u64) -> Result<AcpProbeOutcome> {
    let t0 = Instant::now();
    let mut child = Command::new(binary)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| anyhow!("failed to spawn {binary}: {e}"))?;

    let mut stdin = child.stdin.take().ok_or_else(|| anyhow!("no stdin"))?;
    let stdout = child.stdout.take().ok_or_else(|| anyhow!("no stdout"))?;
    let mut reader = BufReader::new(stdout);

    let init_req = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {
            "protocolVersion": 1,
            "clientCapabilities": {},
            "clientInfo": {
                "name": "cc-agent-rs-spike",
                "version": "0.1.0"
            }
        }
    });
    let mut line = serde_json::to_string(&init_req)?;
    line.push('\n');
    stdin.write_all(line.as_bytes()).await?;
    stdin.flush().await?;

    let response_json: Value = tokio::time::timeout(Duration::from_secs(timeout_secs), async {
        let mut buf = String::new();
        loop {
            buf.clear();
            let n = reader.read_line(&mut buf).await?;
            if n == 0 {
                bail!("{name} stdout EOF before initialize response");
            }
            let trimmed = buf.trim();
            if trimmed.is_empty() || !trimmed.starts_with('{') {
                continue;
            }
            if let Ok(v) = serde_json::from_str::<Value>(trimmed)
                && v.get("id") == Some(&json!(1))
            {
                return Ok(v);
            }
        }
    })
    .await
    .map_err(|_| anyhow!("{name} ACP initialize timed out after {timeout_secs}s"))??;

    let latency_ms = t0.elapsed().as_secs_f64() * 1000.0;
    let _ = child.kill().await;
    let _ = child.wait().await;

    let result_val = response_json
        .get("result")
        .ok_or_else(|| anyhow!("{name} response missing result: {response_json}"))?;

    let (official_v1_schema_ok, official_v1_err) =
        match serde_json::from_value::<AcpV1InitResponse>(result_val.clone()) {
            Ok(_) => (true, None),
            Err(e) => (false, Some(e.to_string())),
        };

    let ext: ExtensibleAcpInit = serde_json::from_value(result_val.clone())?;
    let agent_name = ext
        .agent_info
        .as_ref()
        .and_then(|ai| ai.get("name"))
        .and_then(|n| n.as_str())
        .unwrap_or("unknown")
        .to_string();
    let has_meta = ext.meta.is_some()
        || ext
            .agent_capabilities
            .as_ref()
            .and_then(|c| c.get("_meta"))
            .is_some();

    Ok(AcpProbeOutcome {
        name: name.into(),
        binary: binary.into(),
        args: args.join(" "),
        latency_ms,
        official_v1_schema_ok,
        official_v1_err,
        extensible_wrapper_ok: true,
        protocol_version: ext.protocol_version.to_string(),
        agent_name,
        has_meta,
        extra_keys: ext.extra.keys().cloned().collect(),
    })
}

async fn probe_droid_native_rpc() -> Result<(Option<f64>, Option<String>)> {
    let t0 = Instant::now();
    let mut child = Command::new("/Users/gordon/.local/bin/droid")
        .args([
            "exec",
            "--input-format",
            "stream-jsonrpc",
            "--output-format",
            "stream-jsonrpc",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()?;

    let mut stdin = child.stdin.take().ok_or_else(|| anyhow!("no stdin"))?;
    let stdout = child.stdout.take().ok_or_else(|| anyhow!("no stdout"))?;
    let mut reader = BufReader::new(stdout);

    let req = json!({
        "jsonrpc": "2.0",
        "id": "init-1",
        "type": "request",
        "method": "initialize",
        "params": {}
    });
    let mut s = serde_json::to_string(&req)?;
    s.push('\n');
    stdin.write_all(s.as_bytes()).await?;
    stdin.flush().await?;

    let resp = tokio::time::timeout(Duration::from_secs(15), async {
        let mut buf = String::new();
        loop {
            buf.clear();
            let n = reader.read_line(&mut buf).await?;
            if n == 0 {
                return Ok::<Option<Value>, anyhow::Error>(None);
            }
            let trimmed = buf.trim();
            if trimmed.starts_with('{')
                && let Ok(v) = serde_json::from_str::<Value>(trimmed)
                && (v.get("id").is_some() || v.get("factoryProtocolVersion").is_some() || v.get("result").is_some())
            {
                return Ok(Some(v));
            }
        }
    })
    .await
    .ok()
    .and_then(|r| r.ok())
    .flatten();

    let elapsed = t0.elapsed().as_secs_f64() * 1000.0;
    let _ = child.kill().await;
    let _ = child.wait().await;

    if let Some(v) = resp {
        let ver = v
            .get("result")
            .and_then(|r| r.get("factoryProtocolVersion"))
            .or_else(|| v.get("factoryProtocolVersion"))
            .and_then(|x| x.as_str())
            .map(|x| x.to_string())
            .or_else(|| Some("responded".into()));
        Ok((Some(elapsed), ver))
    } else {
        Ok((None, None))
    }
}

pub async fn run() -> Result<Sr05Report> {
    let agy = probe_acp_binary("agy", "/Users/gordon/.local/bin/agy", &["acp", "--stdio"], 15).await?;
    let droid_acp = probe_acp_binary(
        "droid",
        "/Users/gordon/.local/bin/droid",
        &["exec", "--output-format", "acp"],
        15,
    )
    .await?;
    let (droid_native_stream_rpc_ms, droid_native_protocol_version) =
        probe_droid_native_rpc().await.unwrap_or((None, None));

    if !agy.extensible_wrapper_ok || !droid_acp.extensible_wrapper_ok {
        bail!("SR-05 Pass Gate FAILED: ACP initialize failed");
    }

    println!(
        "  [probe] verified {} ({})",
        agy.name, droid_acp.name
    );
    Ok(Sr05Report {
        agy,
        droid_acp,
        droid_native_stream_rpc_ms,
        droid_native_protocol_version,
    })
}
