use anyhow::{Result, anyhow, bail};
use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, ListToolsResult,
    PaginatedRequestParams, ServerCapabilities, ServerConfig, Tool,
};
use rmcp::service::{RequestContext, RoleServer};
use rmcp::{ClientHandler, ErrorData as McpError, ServerHandler, serve_client, serve_server};
use serde_json::{Map, Value, json};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;
use tokio::net::{UnixListener, UnixStream};

#[derive(Clone)]
struct TaskScopedMcpServer {
    allowed_task_id: String,
    valid_calls: Arc<AtomicUsize>,
    rejected_cross_task: Arc<AtomicUsize>,
}

impl TaskScopedMcpServer {
    fn tool_definitions() -> Vec<Tool> {
        let schema_obj = |req_fields: &[&str]| -> Arc<Map<String, Value>> {
            let mut props = Map::new();
            props.insert("task_id".into(), json!({"type": "string"}));
            for f in req_fields {
                props.insert((*f).into(), json!({"type": "string"}));
            }
            let mut required: Vec<Value> = vec![json!("task_id")];
            for f in req_fields {
                required.push(json!(f));
            }
            let mut root = Map::new();
            root.insert("type".into(), json!("object"));
            root.insert("properties".into(), Value::Object(props));
            root.insert("required".into(), Value::Array(required));
            Arc::new(root)
        };

        vec![
            Tool::new(
                "get_task_status",
                "Get scoped task status",
                schema_obj(&[]),
            ),
            Tool::new(
                "dispatch",
                "Dispatch a subtask to a role within the same task scope",
                schema_obj(&["role", "instruction"]),
            ),
            Tool::new(
                "submit_plan",
                "Submit execution plan for approval within the same task scope",
                schema_obj(&["summary"]),
            ),
        ]
    }
}

impl ServerHandler for TaskScopedMcpServer {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
    }

    async fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, McpError> {
        Ok(ListToolsResult {
            tools: Self::tool_definitions(),
            ..Default::default()
        })
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, McpError> {
        let args = request.arguments.unwrap_or_default();
        let req_task_id = args
            .get("task_id")
            .and_then(|v| v.as_str())
            .unwrap_or_default();

        // Strict per-connection task_id scope enforcement (prevent cross-task privilege escalation)
        if req_task_id != self.allowed_task_id {
            self.rejected_cross_task.fetch_add(1, Ordering::Relaxed);
            return Ok(CallToolResult::error(vec![ContentBlock::text(format!(
                "SCOPE_DENIED: connection bound to '{}', cannot access '{}'",
                self.allowed_task_id, req_task_id
            ))])
            .into());
        }

        self.valid_calls.fetch_add(1, Ordering::Relaxed);
        let reply = match request.name.as_ref() {
            "get_task_status" => json!({
                "task_id": req_task_id,
                "state": "running",
                "worktree": format!("/tmp/wt/{req_task_id}")
            }),
            "dispatch" => json!({
                "task_id": req_task_id,
                "dispatched_role": args.get("role").and_then(|v| v.as_str()).unwrap_or("coder"),
                "accepted": true
            }),
            "submit_plan" => json!({
                "task_id": req_task_id,
                "plan_state": "pending_approval"
            }),
            other => {
                return Ok(CallToolResult::error(vec![ContentBlock::text(format!(
                    "unknown tool: {other}"
                ))])
                .into());
            }
        };

        Ok(CallToolResult::success(vec![ContentBlock::text(reply.to_string())]).into())
    }
}

#[derive(Clone, Default)]
struct SpikeMcpClient;

impl ClientHandler for SpikeMcpClient {}

pub struct Sr09Report {
    pub clients: usize,
    pub valid_rpcs: usize,
    pub total_wall_ms: f64,
    pub rtt_p50_ms: f64,
    pub rtt_p95_ms: f64,
    pub rtt_p99_ms: f64,
    pub cross_task_attempts: usize,
    pub cross_task_rejected: usize,
    pub isolation_100pct: bool,
}

fn percentile(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let idx = ((sorted.len() as f64 * p).ceil() as usize)
        .saturating_sub(1)
        .min(sorted.len() - 1);
    sorted[idx]
}

pub async fn run() -> Result<Sr09Report> {
    let dir = tempfile::tempdir()?;
    let clients = 10usize;
    let calls_per_client = 100usize;
    let cross_attempts_per_client = 5usize;

    let valid_calls = Arc::new(AtomicUsize::new(0));
    let rejected_cross_task = Arc::new(AtomicUsize::new(0));

    let mut server_tasks = Vec::with_capacity(clients);
    let mut sock_paths = Vec::with_capacity(clients);

    // Spawn 10 per-task scoped Unix Domain Socket MCP listeners (mirroring cc-daemon's per-task socket model)
    for i in 0..clients {
        let task_id = format!("task-scope-{i:02}");
        let sock_path = dir.path().join(format!("mcp-{task_id}.sock"));
        let listener = UnixListener::bind(&sock_path)?;
        sock_paths.push((task_id.clone(), sock_path));

        let handler = TaskScopedMcpServer {
            allowed_task_id: task_id,
            valid_calls: valid_calls.clone(),
            rejected_cross_task: rejected_cross_task.clone(),
        };

        server_tasks.push(tokio::spawn(async move {
            let (stream, _) = listener.accept().await?;
            let running = serve_server(handler, stream)
                .await
                .map_err(|e| anyhow!("rmcp server init failed: {e}"))?;
            let _ = running.waiting().await;
            Ok::<(), anyhow::Error>(())
        }));
    }

    let t_total = Instant::now();
    let mut client_tasks = Vec::with_capacity(clients);

    for (idx, (task_id, sock_path)) in sock_paths.into_iter().enumerate() {
        client_tasks.push(tokio::spawn(async move {
            let stream = UnixStream::connect(&sock_path).await?;
            let client = serve_client(SpikeMcpClient, stream)
                .await
                .map_err(|e| anyhow!("rmcp client init failed: {e}"))?;

            let mut lats = Vec::with_capacity(calls_per_client);

            for c in 0..calls_per_client {
                let (tool_name, args_val) = match c % 3 {
                    0 => ("get_task_status", json!({ "task_id": task_id })),
                    1 => (
                        "dispatch",
                        json!({
                            "task_id": task_id,
                            "role": "coder",
                            "instruction": format!("implement step {c}")
                        }),
                    ),
                    _ => (
                        "submit_plan",
                        json!({
                            "task_id": task_id,
                            "summary": format!("plan revision {c}")
                        }),
                    ),
                };

                let args_map = args_val.as_object().cloned().unwrap_or_default();
                let t0 = Instant::now();
                let res = client
                    .call_tool(CallToolRequestParams::new(tool_name).with_arguments(args_map))
                    .await
                    .map_err(|e| anyhow!("rmcp call_tool failed: {e}"))?;
                lats.push(t0.elapsed().as_secs_f64() * 1000.0);

                if res.is_error == Some(true) {
                    bail!("valid scoped MCP tool call unexpectedly errored: {:?}", res);
                }
            }

            // Adversarial cross-task scope probes
            let other_task = format!("task-scope-{:02}", (idx + 1) % clients);
            let mut client_rejected = 0usize;
            for _ in 0..cross_attempts_per_client {
                let args_map = json!({ "task_id": other_task })
                    .as_object()
                    .cloned()
                    .unwrap_or_default();
                let res = client
                    .call_tool(CallToolRequestParams::new("get_task_status").with_arguments(args_map))
                    .await
                    .map_err(|e| anyhow!("rmcp cross-task call_tool transport error: {e}"))?;
                if res.is_error == Some(true) {
                    client_rejected += 1;
                } else {
                    bail!("SECURITY BREACH: cross-task MCP call succeeded!");
                }
            }

            let _ = client.cancel().await;
            Ok::<(Vec<f64>, usize), anyhow::Error>((lats, client_rejected))
        }));
    }

    let mut all_lats = Vec::with_capacity(clients * calls_per_client);
    let mut client_observed_rejects = 0usize;
    for ct in client_tasks {
        let (lats, rej) = ct.await??;
        all_lats.extend(lats);
        client_observed_rejects += rej;
    }
    let total_wall_ms = t_total.elapsed().as_secs_f64() * 1000.0;

    for st in server_tasks {
        st.await??;
    }

    all_lats.sort_by(|a, b| a.total_cmp(b));
    let rtt_p50_ms = percentile(&all_lats, 0.50);
    let rtt_p95_ms = percentile(&all_lats, 0.95);
    let rtt_p99_ms = percentile(&all_lats, 0.99);

    let total_valid = valid_calls.load(Ordering::Relaxed);
    let total_rejected = rejected_cross_task.load(Ordering::Relaxed);
    let expected_valid = clients * calls_per_client;
    let expected_rejected = clients * cross_attempts_per_client;
    let isolation_100pct =
        total_rejected == expected_rejected && client_observed_rejects == expected_rejected;

    if total_valid != expected_valid || !isolation_100pct {
        bail!(
            "SR-09 Pass Gate FAILED: valid={total_valid}/{expected_valid}, rejected={total_rejected}/{expected_rejected}"
        );
    }

    Ok(Sr09Report {
        clients,
        valid_rpcs: total_valid,
        total_wall_ms,
        rtt_p50_ms,
        rtt_p95_ms,
        rtt_p99_ms,
        cross_task_attempts: expected_rejected,
        cross_task_rejected: total_rejected,
        isolation_100pct,
    })
}
