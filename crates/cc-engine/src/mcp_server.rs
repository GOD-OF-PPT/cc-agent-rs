//! Local Zero-Detour `rmcp 3.16.0` Task/Role Scoped MCP Server & `mcp-stdio` Bridge (`S-24` / `SR-09`).
//!
//! Security & performance invariants:
//! - Runs 100% over Host-local IPC (Unix `0600` Domain Socket or Windows loopback), **zero** Relay/public traffic.
//! - Every listener/connection is hard-bound on the Host side to `(bound_task_id, bound_role)`.
//! - Any cross-task `task_id` or unauthorized `RoleSlot` call returns `SCOPE_DENIED` / `ROLE_DENIED`
//!   with **0** database mutations and **0** `event_log` writes.
//! - Exposes the 4 `S-24` foundational tools: `submit_plan`, `get_task_status`, `read_artifact`, `write_artifact`.

use crate::plan_manager::{
    format_role_slot_str, parse_role_slot_str, read_scoped_task_artifact,
    validate_and_sanitize_plan_dag, write_scoped_task_artifact, write_workspace_plan_json,
};
use crate::supervisor_scheduler::{parse_escalation_severity_str, parse_supervisor_trigger_str};
use crate::team_orchestrator::{
    McpAgentsMdProposalRequest, McpDispatchRequest, McpEscalateToUserRequest,
    McpGenerateImageRequest, McpRecordSupervisorNoteRequest, McpRequestChangesRequest,
    TeamMcpRuntimeBridge,
};
use cc_crypto::SecretRedactor;
use cc_db::{HostStore, PlanSubmitCommit};
use cc_protocol::{EventEnvelope, PlanStepNode, PlanStepStatus, RoleSlot};
use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, ListToolsResult,
    PaginatedRequestParams, ServerCapabilities, ServerConfig, Tool,
};
use rmcp::service::{RequestContext, RoleServer};
use rmcp::{ErrorData as McpError, ServerHandler, serve_server};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::sync::{Notify, broadcast};
use uuid::Uuid;

#[derive(Debug, Clone, Default)]
pub struct ScopedMcpMetrics {
    pub valid_calls: Arc<AtomicUsize>,
    pub rejected_scope: Arc<AtomicUsize>,
    pub rejected_role: Arc<AtomicUsize>,
    pub rejected_invalid_dag: Arc<AtomicUsize>,
    pub rejected_path: Arc<AtomicUsize>,
}

/// Host-side `rmcp 3.16.0` `ServerHandler` strictly bound to `(bound_task_id, bound_role)`.
pub struct TaskRoleScopedMcpHandler<S: HostStore> {
    host_id: String,
    bound_task_id: String,
    bound_role: RoleSlot,
    session_id: Option<String>,
    worktree_path: PathBuf,
    store: Arc<S>,
    broadcast_tx: broadcast::Sender<EventEnvelope>,
    redactor: Arc<SecretRedactor>,
    team_bridge: Option<Arc<dyn TeamMcpRuntimeBridge>>,
    metrics: ScopedMcpMetrics,
}

impl<S: HostStore> Clone for TaskRoleScopedMcpHandler<S> {
    fn clone(&self) -> Self {
        Self {
            host_id: self.host_id.clone(),
            bound_task_id: self.bound_task_id.clone(),
            bound_role: self.bound_role.clone(),
            session_id: self.session_id.clone(),
            worktree_path: self.worktree_path.clone(),
            store: Arc::clone(&self.store),
            broadcast_tx: self.broadcast_tx.clone(),
            redactor: Arc::clone(&self.redactor),
            team_bridge: self.team_bridge.clone(),
            metrics: self.metrics.clone(),
        }
    }
}

#[derive(Debug, Deserialize)]
struct TaskIdOnlyArgs {
    task_id: String,
}

#[derive(Debug, Deserialize)]
struct SubmitPlanStepInput {
    step_no: u32,
    title: String,
    role: String,
    goal: String,
    #[serde(default)]
    depends_on: Vec<u32>,
    #[serde(default)]
    design_artifact_id: Option<String>,
}

#[derive(Debug, Deserialize)]
struct SubmitPlanArgs {
    task_id: String,
    #[serde(default)]
    plan_id: Option<String>,
    #[serde(default)]
    summary: Option<String>,
    steps: Vec<SubmitPlanStepInput>,
}

#[derive(Debug, Deserialize)]
struct ReadArtifactArgs {
    task_id: String,
    rel_path: String,
}

#[derive(Debug, Deserialize)]
struct WriteArtifactArgs {
    task_id: String,
    rel_path: String,
    content: String,
}

#[derive(Debug, Deserialize)]
struct DispatchSubtaskArgs {
    task_id: String,
    role: String,
    instruction: String,
    #[serde(default)]
    step_no: Option<u32>,
}

#[derive(Debug, Deserialize)]
struct RequestChangesArgs {
    task_id: String,
    summary: String,
    #[serde(default)]
    issues: Vec<String>,
    #[serde(default)]
    target_subtask_id: Option<String>,
    #[serde(default)]
    step_no: Option<u32>,
}

#[derive(Debug, Deserialize)]
struct ProposeAgentsMdSyncArgs {
    task_id: String,
    rationale: String,
    proposed_content: String,
}

#[derive(Debug, Deserialize)]
struct RecordSupervisorNoteArgs {
    task_id: String,
    summary: String,
    #[serde(default)]
    trigger: Option<String>,
    #[serde(default)]
    details: Option<String>,
}

#[derive(Debug, Deserialize)]
struct EscalateToUserArgs {
    task_id: String,
    summary: String,
    #[serde(default)]
    severity: Option<String>,
    #[serde(default)]
    trigger: Option<String>,
    #[serde(default)]
    suggested_action: Option<String>,
}

#[derive(Debug, Deserialize)]
struct GenerateImageArgs {
    task_id: String,
    prompt: String,
    #[serde(default)]
    reference_blake3: Option<String>,
}

fn current_epoch_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn build_tool_schema(properties: Vec<(&str, Value)>, required: &[&str]) -> Arc<Map<String, Value>> {
    let mut props = Map::new();
    for (k, v) in properties {
        props.insert(k.to_owned(), v);
    }
    let req: Vec<Value> = required.iter().map(|s| json!(s)).collect();
    let mut root = Map::new();
    root.insert("type".to_owned(), json!("object"));
    root.insert("properties".to_owned(), Value::Object(props));
    root.insert("required".to_owned(), Value::Array(req));
    Arc::new(root)
}

/// Configuration bundle for spawning a local `(task_id, role)`-scoped `rmcp 3.16.0` server.
pub struct ScopedMcpServerConfig<'a, S: HostStore> {
    pub host_id: String,
    pub task_id: String,
    pub role: RoleSlot,
    pub session_id: Option<String>,
    pub worktree_path: PathBuf,
    pub store: Arc<S>,
    pub broadcast_tx: broadcast::Sender<EventEnvelope>,
    pub redactor: Arc<SecretRedactor>,
    pub team_bridge: Option<Arc<dyn TeamMcpRuntimeBridge>>,
    pub socket_dir: Option<&'a Path>,
}

impl<S: HostStore> TaskRoleScopedMcpHandler<S> {
    pub fn from_config(cfg: ScopedMcpServerConfig<'_, S>, metrics: ScopedMcpMetrics) -> Self {
        Self {
            host_id: cfg.host_id,
            bound_task_id: cfg.task_id,
            bound_role: cfg.role,
            session_id: cfg.session_id,
            worktree_path: cfg.worktree_path,
            store: cfg.store,
            broadcast_tx: cfg.broadcast_tx,
            redactor: cfg.redactor,
            team_bridge: cfg.team_bridge,
            metrics,
        }
    }

    pub fn tool_definitions() -> Vec<Tool> {
        let submit_plan_schema = build_tool_schema(
            vec![
                ("task_id", json!({"type": "string"})),
                ("plan_id", json!({"type": "string"})),
                ("summary", json!({"type": "string"})),
                (
                    "steps",
                    json!({
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "step_no": {"type": "integer", "minimum": 1},
                                "title": {"type": "string"},
                                "role": {"type": "string"},
                                "goal": {"type": "string"},
                                "depends_on": {"type": "array", "items": {"type": "integer"}},
                                "design_artifact_id": {"type": "string"}
                            },
                            "required": ["step_no", "title", "role", "goal"]
                        }
                    }),
                ),
            ],
            &["task_id", "steps"],
        );

        let status_schema = build_tool_schema(
            vec![("task_id", json!({"type": "string"}))],
            &["task_id"],
        );

        let read_artifact_schema = build_tool_schema(
            vec![
                ("task_id", json!({"type": "string"})),
                ("rel_path", json!({"type": "string"})),
            ],
            &["task_id", "rel_path"],
        );

        let write_artifact_schema = build_tool_schema(
            vec![
                ("task_id", json!({"type": "string"})),
                ("rel_path", json!({"type": "string"})),
                ("content", json!({"type": "string"})),
            ],
            &["task_id", "rel_path", "content"],
        );

        let dispatch_schema = build_tool_schema(
            vec![
                ("task_id", json!({"type": "string"})),
                ("role", json!({"type": "string"})),
                ("instruction", json!({"type": "string"})),
                ("step_no", json!({"type": "integer", "minimum": 1})),
            ],
            &["task_id", "role", "instruction"],
        );

        let request_changes_schema = build_tool_schema(
            vec![
                ("task_id", json!({"type": "string"})),
                ("summary", json!({"type": "string"})),
                ("issues", json!({"type": "array", "items": {"type": "string"}})),
                ("target_subtask_id", json!({"type": "string"})),
                ("step_no", json!({"type": "integer", "minimum": 1})),
            ],
            &["task_id", "summary"],
        );

        let propose_agents_md_schema = build_tool_schema(
            vec![
                ("task_id", json!({"type": "string"})),
                ("rationale", json!({"type": "string"})),
                ("proposed_content", json!({"type": "string"})),
            ],
            &["task_id", "rationale", "proposed_content"],
        );

        let record_supervisor_note_schema = build_tool_schema(
            vec![
                ("task_id", json!({"type": "string"})),
                ("summary", json!({"type": "string"})),
                ("trigger", json!({"type": "string"})),
                ("details", json!({"type": "string"})),
            ],
            &["task_id", "summary"],
        );

        let escalate_to_user_schema = build_tool_schema(
            vec![
                ("task_id", json!({"type": "string"})),
                ("summary", json!({"type": "string"})),
                ("severity", json!({"type": "string"})),
                ("trigger", json!({"type": "string"})),
                ("suggested_action", json!({"type": "string"})),
            ],
            &["task_id", "summary"],
        );

        let generate_image_schema = build_tool_schema(
            vec![
                ("task_id", json!({"type": "string"})),
                ("prompt", json!({"type": "string"})),
                ("reference_blake3", json!({"type": "string"})),
            ],
            &["task_id", "prompt"],
        );

        vec![
            Tool::new(
                "submit_plan",
                "Submit a validated topological DAG execution plan for human approval (Orchestrator only)",
                submit_plan_schema,
            ),
            Tool::new(
                "get_task_status",
                "Query compact scoped task status, plan decision state, subtask topology, and Goal 2.0 ratchet progress",
                status_schema,
            ),
            Tool::new(
                "read_artifact",
                "Read a redacted text artifact strictly inside .agents/task/<rel_path>",
                read_artifact_schema,
            ),
            Tool::new(
                "write_artifact",
                "Write a role-authorized artifact strictly inside .agents/task/<rel_path>",
                write_artifact_schema,
            ),
            Tool::new(
                "dispatch",
                "Non-blocking dispatch of an abstract RoleSlot subtask with single-worktree 1W+NR lease scheduling (Orchestrator only)",
                dispatch_schema,
            ),
            Tool::new(
                "request_changes",
                "Submit read-only review findings and automatically route rework to Implementer (Reviewer / Supervisor only)",
                request_changes_schema,
            ),
            Tool::new(
                "propose_agents_md_sync",
                "Propose a Unified Diff update to repository root AGENTS.md awaiting human approval (Orchestrator / Implementer only)",
                propose_agents_md_schema,
            ),
            Tool::new(
                "record_supervisor_note",
                "Append a redacted patrol note to .agents/task/supervisor.md and emit SupervisorNoted (Supervisor only)",
                record_supervisor_note_schema,
            ),
            Tool::new(
                "escalate_to_user",
                "Raise a sticky human escalation alert with 15s-coalesced DND-aware push wakeup (Supervisor / Orchestrator only)",
                escalate_to_user_schema,
            ),
            Tool::new(
                "generate_image",
                "Generate a zero-API-Key UI design mockup via Host Codex subscription and persist BLAKE3 asset (Orchestrator / Designer only)",
                generate_image_schema,
            ),
        ]
    }

    fn err_result(msg: impl Into<String>) -> CallToolResponse {
        CallToolResult::error(vec![ContentBlock::text(msg.into())]).into()
    }

    fn ok_result(payload: String) -> CallToolResponse {
        CallToolResult::success(vec![ContentBlock::text(payload)]).into()
    }

    fn check_scope(&self, req_task_id: &str) -> Result<(), Box<CallToolResponse>> {
        if req_task_id.trim() != self.bound_task_id {
            self.metrics.rejected_scope.fetch_add(1, Ordering::Relaxed);
            return Err(Box::new(Self::err_result(format!(
                "SCOPE_DENIED: connection bound to task `{}`, cannot access `{}`",
                self.bound_task_id, req_task_id
            ))));
        }
        Ok(())
    }
}

impl<S: HostStore> ServerHandler for TaskRoleScopedMcpHandler<S> {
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
        let raw_args = Value::Object(request.arguments.unwrap_or_default());

        match request.name.as_ref() {
            "get_task_status" => {
                let parsed: TaskIdOnlyArgs = match serde_json::from_value(raw_args) {
                    Ok(v) => v,
                    Err(e) => {
                        self.metrics.rejected_scope.fetch_add(1, Ordering::Relaxed);
                        return Ok(Self::err_result(format!(
                            "SCOPE_DENIED: invalid get_task_status args: {e}"
                        )));
                    }
                };
                if let Err(err) = self.check_scope(&parsed.task_id) {
                    return Ok(*err);
                }

                let task = match self.store.get_task_mcp_status(&self.bound_task_id).await {
                    Ok(Some(t)) => t,
                    Ok(None) => {
                        return Ok(Self::err_result(format!(
                            "TASK_NOT_FOUND: `{}`",
                            self.bound_task_id
                        )));
                    }
                    Err(e) => return Ok(Self::err_result(format!("DB_ERROR: {e}"))),
                };

                self.metrics.valid_calls.fetch_add(1, Ordering::Relaxed);
                let goal_locked = task
                    .goal_state
                    .as_ref()
                    .map(|g| {
                        g.contract
                            .acceptance_criteria
                            .iter()
                            .filter(|ac| ac.locked)
                            .count()
                    })
                    .unwrap_or(0);
                let goal_total = task
                    .goal_state
                    .as_ref()
                    .map(|g| g.contract.acceptance_criteria.len())
                    .unwrap_or(0);
                let recent_events: Vec<Value> = task
                    .recent_events
                    .iter()
                    .map(|ev| {
                        json!({
                            "event_seq": ev.event_seq,
                            "kind": ev.kind,
                            "summary": self.redactor.redact_cow(&ev.summary).into_owned(),
                            "ts_ms": ev.ts_ms,
                        })
                    })
                    .collect();
                let reply = json!({
                    "task_id": task.task_id,
                    "status": task.status,
                    "role": format_role_slot_str(&self.bound_role),
                    "last_turn_seq": task.last_turn_seq,
                    "pending_approval_count": task.pending_approval_count,
                    "changed_files_count": task.changed_files_count,
                    "recent_events": recent_events,
                    "active_plan_id": task.active_plan.as_ref().map(|p| p.plan_id.as_str()),
                    "active_plan_status": task.active_plan.as_ref().map(|p| p.status),
                    "active_plan_steps": task.active_plan.as_ref().map(|p| p.steps.len()).unwrap_or(0),
                    "subtasks_total": task.subtasks_total,
                    "subtasks_running": task.subtasks_running,
                    "subtasks_waiting_write_lease": task.subtasks_waiting_write_lease,
                    "subtasks_completed": task.subtasks_completed,
                    "goal_locked_ac": goal_locked,
                    "goal_total_ac": goal_total,
                });
                let redacted = self.redactor.redact_cow(&reply.to_string()).into_owned();
                Ok(Self::ok_result(redacted))
            }
            "submit_plan" => {
                let parsed: SubmitPlanArgs = match serde_json::from_value(raw_args) {
                    Ok(v) => v,
                    Err(e) => {
                        self.metrics
                            .rejected_invalid_dag
                            .fetch_add(1, Ordering::Relaxed);
                        return Ok(Self::err_result(format!(
                            "INVALID_PLAN_DAG: malformed submit_plan arguments: {e}"
                        )));
                    }
                };
                if let Err(err) = self.check_scope(&parsed.task_id) {
                    return Ok(*err);
                }
                if self.bound_role != RoleSlot::Orchestrator {
                    self.metrics.rejected_role.fetch_add(1, Ordering::Relaxed);
                    return Ok(Self::err_result(format!(
                        "ROLE_DENIED: `submit_plan` requires role `orchestrator`, connection is bound to `{}`",
                        format_role_slot_str(&self.bound_role)
                    )));
                }

                let mut raw_nodes = Vec::with_capacity(parsed.steps.len());
                for step in parsed.steps {
                    let role = match parse_role_slot_str(&step.role) {
                        Ok(r) => r,
                        Err(e) => {
                            self.metrics
                                .rejected_invalid_dag
                                .fetch_add(1, Ordering::Relaxed);
                            return Ok(Self::err_result(format!("INVALID_PLAN_DAG: {e}")));
                        }
                    };
                    raw_nodes.push(PlanStepNode {
                        step_no: step.step_no,
                        title: step.title,
                        role,
                        goal: step.goal,
                        depends_on: step.depends_on,
                        design_artifact_id: step.design_artifact_id,
                        status: PlanStepStatus::Pending,
                    });
                }

                let now_ms = current_epoch_ms();
                let plan_id = parsed
                    .plan_id
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
                    .unwrap_or_else(|| format!("plan-{}", Uuid::now_v7()));

                let validated = match validate_and_sanitize_plan_dag(
                    &self.bound_task_id,
                    plan_id,
                    parsed.summary,
                    raw_nodes,
                    now_ms,
                    &self.redactor,
                    Some(&self.host_id),
                ) {
                    Ok(p) => p,
                    Err(app_err) => {
                        self.metrics
                            .rejected_invalid_dag
                            .fetch_add(1, Ordering::Relaxed);
                        return Ok(Self::err_result(format!(
                            "INVALID_PLAN_DAG: {}",
                            app_err.summary
                        )));
                    }
                };

                let steps_json = match serde_json::to_string(&validated.steps) {
                    Ok(s) => s,
                    Err(e) => {
                        return Ok(Self::err_result(format!(
                            "INVALID_PLAN_DAG: failed to serialize steps: {e}"
                        )));
                    }
                };

                if let Err(app_err) = write_workspace_plan_json(
                    &self.worktree_path,
                    &validated,
                    &self.redactor,
                    Some(&self.host_id),
                ) {
                    self.metrics.rejected_path.fetch_add(1, Ordering::Relaxed);
                    return Ok(Self::err_result(format!(
                        "PATH_DENIED: {}",
                        app_err.summary
                    )));
                }

                let plan_id_out = validated.plan_id.clone();
                let step_count = validated.steps.len();
                let envelopes = match self
                    .store
                    .commit_plan_submitted(PlanSubmitCommit {
                        task_id: self.bound_task_id.clone(),
                        session_id: self.session_id.clone(),
                        plan: validated,
                        steps_json,
                        updated_at_ms: now_ms,
                    })
                    .await
                {
                    Ok(envs) => envs,
                    Err(e) => {
                        return Ok(Self::err_result(format!("COMMIT_PLAN_FAILED: {e}")));
                    }
                };

                for env in envelopes {
                    let _ = self.broadcast_tx.send(env);
                }
                self.metrics.valid_calls.fetch_add(1, Ordering::Relaxed);

                let reply = json!({
                    "task_id": self.bound_task_id,
                    "plan_id": plan_id_out,
                    "status": "pending_approval",
                    "step_count": step_count,
                });
                Ok(Self::ok_result(reply.to_string()))
            }
            "read_artifact" => {
                let parsed: ReadArtifactArgs = match serde_json::from_value(raw_args) {
                    Ok(v) => v,
                    Err(e) => {
                        self.metrics.rejected_path.fetch_add(1, Ordering::Relaxed);
                        return Ok(Self::err_result(format!(
                            "PATH_DENIED: invalid read_artifact args: {e}"
                        )));
                    }
                };
                if let Err(err) = self.check_scope(&parsed.task_id) {
                    return Ok(*err);
                }
                match read_scoped_task_artifact(&self.worktree_path, &parsed.rel_path, &self.redactor)
                {
                    Ok(content) => {
                        self.metrics.valid_calls.fetch_add(1, Ordering::Relaxed);
                        Ok(Self::ok_result(content))
                    }
                    Err(msg) => {
                        self.metrics.rejected_path.fetch_add(1, Ordering::Relaxed);
                        Ok(Self::err_result(msg))
                    }
                }
            }
            "write_artifact" => {
                let parsed: WriteArtifactArgs = match serde_json::from_value(raw_args) {
                    Ok(v) => v,
                    Err(e) => {
                        self.metrics.rejected_path.fetch_add(1, Ordering::Relaxed);
                        return Ok(Self::err_result(format!(
                            "PATH_DENIED: invalid write_artifact args: {e}"
                        )));
                    }
                };
                if let Err(err) = self.check_scope(&parsed.task_id) {
                    return Ok(*err);
                }
                match write_scoped_task_artifact(
                    &self.worktree_path,
                    &self.bound_role,
                    &parsed.rel_path,
                    &parsed.content,
                    &self.redactor,
                ) {
                    Ok(bytes_written) => {
                        self.metrics.valid_calls.fetch_add(1, Ordering::Relaxed);
                        let reply = json!({
                            "task_id": self.bound_task_id,
                            "rel_path": parsed.rel_path,
                            "bytes_written": bytes_written,
                        });
                        Ok(Self::ok_result(reply.to_string()))
                    }
                    Err(msg) => {
                        if msg.starts_with("ROLE_DENIED") {
                            self.metrics.rejected_role.fetch_add(1, Ordering::Relaxed);
                        } else {
                            self.metrics.rejected_path.fetch_add(1, Ordering::Relaxed);
                        }
                        Ok(Self::err_result(msg))
                    }
                }
            }
            "dispatch" => {
                let parsed: DispatchSubtaskArgs = match serde_json::from_value(raw_args) {
                    Ok(v) => v,
                    Err(e) => {
                        self.metrics.rejected_scope.fetch_add(1, Ordering::Relaxed);
                        return Ok(Self::err_result(format!(
                            "INVALID_DISPATCH: malformed dispatch arguments: {e}"
                        )));
                    }
                };
                if let Err(err) = self.check_scope(&parsed.task_id) {
                    return Ok(*err);
                }
                if self.bound_role != RoleSlot::Orchestrator {
                    self.metrics.rejected_role.fetch_add(1, Ordering::Relaxed);
                    return Ok(Self::err_result(format!(
                        "ROLE_DENIED: `dispatch` requires role `orchestrator`, connection is bound to `{}`",
                        format_role_slot_str(&self.bound_role)
                    )));
                }
                let target_role = match parse_role_slot_str(&parsed.role) {
                    Ok(r) => r,
                    Err(e) => {
                        self.metrics.rejected_role.fetch_add(1, Ordering::Relaxed);
                        return Ok(Self::err_result(format!("INVALID_DISPATCH: {e}")));
                    }
                };
                if target_role == RoleSlot::Orchestrator {
                    self.metrics.rejected_role.fetch_add(1, Ordering::Relaxed);
                    return Ok(Self::err_result(
                        "INVALID_DISPATCH: orchestrator cannot recursively dispatch itself",
                    ));
                }
                let Some(ref bridge) = self.team_bridge else {
                    return Ok(Self::err_result(
                        "DISPATCH_UNAVAILABLE: team runtime bridge is not attached to this MCP server",
                    ));
                };
                match bridge
                    .dispatch_subtask(McpDispatchRequest {
                        task_id: self.bound_task_id.clone(),
                        caller_session_id: self.session_id.clone(),
                        role: target_role,
                        instruction: parsed.instruction,
                        step_no: parsed.step_no,
                    })
                    .await
                {
                    Ok(reply) => {
                        self.metrics.valid_calls.fetch_add(1, Ordering::Relaxed);
                        let raw = serde_json::to_string(&reply).unwrap_or_else(|_| "{}".to_owned());
                        let redacted = self.redactor.redact_cow(&raw).into_owned();
                        Ok(Self::ok_result(redacted))
                    }
                    Err(msg) => Ok(Self::err_result(msg)),
                }
            }
            "request_changes" => {
                let parsed: RequestChangesArgs = match serde_json::from_value(raw_args) {
                    Ok(v) => v,
                    Err(e) => {
                        self.metrics.rejected_scope.fetch_add(1, Ordering::Relaxed);
                        return Ok(Self::err_result(format!(
                            "INVALID_REQUEST_CHANGES: malformed arguments: {e}"
                        )));
                    }
                };
                if let Err(err) = self.check_scope(&parsed.task_id) {
                    return Ok(*err);
                }
                if !matches!(self.bound_role, RoleSlot::Reviewer | RoleSlot::Supervisor) {
                    self.metrics.rejected_role.fetch_add(1, Ordering::Relaxed);
                    return Ok(Self::err_result(format!(
                        "ROLE_DENIED: `request_changes` requires role `reviewer` or `supervisor`, connection is bound to `{}`",
                        format_role_slot_str(&self.bound_role)
                    )));
                }
                let Some(ref bridge) = self.team_bridge else {
                    return Ok(Self::err_result(
                        "REQUEST_CHANGES_UNAVAILABLE: team runtime bridge is not attached",
                    ));
                };
                match bridge
                    .request_subtask_changes(McpRequestChangesRequest {
                        task_id: self.bound_task_id.clone(),
                        caller_role: self.bound_role.clone(),
                        caller_session_id: self.session_id.clone(),
                        summary: parsed.summary,
                        issues: parsed.issues,
                        target_subtask_id: parsed.target_subtask_id,
                        step_no: parsed.step_no,
                    })
                    .await
                {
                    Ok(reply) => {
                        self.metrics.valid_calls.fetch_add(1, Ordering::Relaxed);
                        let raw = serde_json::to_string(&reply).unwrap_or_else(|_| "{}".to_owned());
                        let redacted = self.redactor.redact_cow(&raw).into_owned();
                        Ok(Self::ok_result(redacted))
                    }
                    Err(msg) => Ok(Self::err_result(msg)),
                }
            }
            "propose_agents_md_sync" => {
                let parsed: ProposeAgentsMdSyncArgs = match serde_json::from_value(raw_args) {
                    Ok(v) => v,
                    Err(e) => {
                        self.metrics.rejected_scope.fetch_add(1, Ordering::Relaxed);
                        return Ok(Self::err_result(format!(
                            "INVALID_PROPOSAL: malformed propose_agents_md_sync arguments: {e}"
                        )));
                    }
                };
                if let Err(err) = self.check_scope(&parsed.task_id) {
                    return Ok(*err);
                }
                if !matches!(self.bound_role, RoleSlot::Orchestrator | RoleSlot::Implementer) {
                    self.metrics.rejected_role.fetch_add(1, Ordering::Relaxed);
                    return Ok(Self::err_result(format!(
                        "ROLE_DENIED: `propose_agents_md_sync` requires role `orchestrator` or `implementer`, connection is bound to `{}`",
                        format_role_slot_str(&self.bound_role)
                    )));
                }
                let Some(ref bridge) = self.team_bridge else {
                    return Ok(Self::err_result(
                        "AGENTS_MD_SYNC_UNAVAILABLE: team runtime bridge is not attached",
                    ));
                };
                match bridge
                    .propose_agents_md_sync(McpAgentsMdProposalRequest {
                        task_id: self.bound_task_id.clone(),
                        caller_role: self.bound_role.clone(),
                        caller_session_id: self.session_id.clone(),
                        rationale: parsed.rationale,
                        proposed_content: parsed.proposed_content,
                    })
                    .await
                {
                    Ok(reply) => {
                        self.metrics.valid_calls.fetch_add(1, Ordering::Relaxed);
                        let raw = serde_json::to_string(&reply).unwrap_or_else(|_| "{}".to_owned());
                        let redacted = self.redactor.redact_cow(&raw).into_owned();
                        Ok(Self::ok_result(redacted))
                    }
                    Err(msg) => Ok(Self::err_result(msg)),
                }
            }
            "record_supervisor_note" => {
                let parsed: RecordSupervisorNoteArgs = match serde_json::from_value(raw_args) {
                    Ok(v) => v,
                    Err(e) => {
                        self.metrics.rejected_scope.fetch_add(1, Ordering::Relaxed);
                        return Ok(Self::err_result(format!(
                            "INVALID_SUPERVISOR_NOTE: malformed record_supervisor_note arguments: {e}"
                        )));
                    }
                };
                if let Err(err) = self.check_scope(&parsed.task_id) {
                    return Ok(*err);
                }
                if self.bound_role != RoleSlot::Supervisor {
                    self.metrics.rejected_role.fetch_add(1, Ordering::Relaxed);
                    return Ok(Self::err_result(format!(
                        "ROLE_DENIED: `record_supervisor_note` requires role `supervisor`, connection is bound to `{}`",
                        format_role_slot_str(&self.bound_role)
                    )));
                }
                let Some(ref bridge) = self.team_bridge else {
                    return Ok(Self::err_result(
                        "SUPERVISOR_UNAVAILABLE: team runtime bridge is not attached",
                    ));
                };
                match bridge
                    .record_supervisor_note(McpRecordSupervisorNoteRequest {
                        task_id: self.bound_task_id.clone(),
                        caller_role: self.bound_role.clone(),
                        caller_session_id: self.session_id.clone(),
                        trigger: parse_supervisor_trigger_str(parsed.trigger.as_deref()),
                        summary: parsed.summary,
                        details: parsed.details,
                    })
                    .await
                {
                    Ok(reply) => {
                        self.metrics.valid_calls.fetch_add(1, Ordering::Relaxed);
                        let raw = serde_json::to_string(&reply).unwrap_or_else(|_| "{}".to_owned());
                        let redacted = self.redactor.redact_cow(&raw).into_owned();
                        Ok(Self::ok_result(redacted))
                    }
                    Err(msg) => Ok(Self::err_result(msg)),
                }
            }
            "escalate_to_user" => {
                let parsed: EscalateToUserArgs = match serde_json::from_value(raw_args) {
                    Ok(v) => v,
                    Err(e) => {
                        self.metrics.rejected_scope.fetch_add(1, Ordering::Relaxed);
                        return Ok(Self::err_result(format!(
                            "INVALID_ESCALATION: malformed escalate_to_user arguments: {e}"
                        )));
                    }
                };
                if let Err(err) = self.check_scope(&parsed.task_id) {
                    return Ok(*err);
                }
                if !matches!(
                    self.bound_role,
                    RoleSlot::Supervisor | RoleSlot::Orchestrator
                ) {
                    self.metrics.rejected_role.fetch_add(1, Ordering::Relaxed);
                    return Ok(Self::err_result(format!(
                        "ROLE_DENIED: `escalate_to_user` requires role `supervisor` or `orchestrator`, connection is bound to `{}`",
                        format_role_slot_str(&self.bound_role)
                    )));
                }
                let Some(ref bridge) = self.team_bridge else {
                    return Ok(Self::err_result(
                        "ESCALATION_UNAVAILABLE: team runtime bridge is not attached",
                    ));
                };
                match bridge
                    .escalate_to_user(McpEscalateToUserRequest {
                        task_id: self.bound_task_id.clone(),
                        caller_role: self.bound_role.clone(),
                        caller_session_id: self.session_id.clone(),
                        trigger: parse_supervisor_trigger_str(parsed.trigger.as_deref()),
                        severity: parse_escalation_severity_str(parsed.severity.as_deref()),
                        summary: parsed.summary,
                        suggested_action: parsed.suggested_action,
                    })
                    .await
                {
                    Ok(reply) => {
                        self.metrics.valid_calls.fetch_add(1, Ordering::Relaxed);
                        let raw = serde_json::to_string(&reply).unwrap_or_else(|_| "{}".to_owned());
                        let redacted = self.redactor.redact_cow(&raw).into_owned();
                        Ok(Self::ok_result(redacted))
                    }
                    Err(msg) => Ok(Self::err_result(msg)),
                }
            }
            "generate_image" => {
                let parsed: GenerateImageArgs = match serde_json::from_value(raw_args) {
                    Ok(v) => v,
                    Err(e) => {
                        self.metrics.rejected_scope.fetch_add(1, Ordering::Relaxed);
                        return Ok(Self::err_result(format!(
                            "INVALID_GENERATE_IMAGE: malformed generate_image arguments: {e}"
                        )));
                    }
                };
                if let Err(err) = self.check_scope(&parsed.task_id) {
                    return Ok(*err);
                }
                if !matches!(
                    self.bound_role,
                    RoleSlot::Orchestrator | RoleSlot::Designer
                ) {
                    self.metrics.rejected_role.fetch_add(1, Ordering::Relaxed);
                    return Ok(Self::err_result(format!(
                        "ROLE_DENIED: `generate_image` requires role `orchestrator` or `designer`, connection is bound to `{}`",
                        format_role_slot_str(&self.bound_role)
                    )));
                }
                let Some(ref bridge) = self.team_bridge else {
                    return Ok(Self::err_result(
                        "DESIGN_PIPELINE_UNAVAILABLE: team runtime bridge is not attached",
                    ));
                };
                match bridge
                    .generate_design_image(McpGenerateImageRequest {
                        task_id: self.bound_task_id.clone(),
                        caller_role: self.bound_role.clone(),
                        caller_session_id: self.session_id.clone(),
                        prompt: parsed.prompt,
                        reference_blake3: parsed.reference_blake3,
                    })
                    .await
                {
                    Ok(reply) => {
                        self.metrics.valid_calls.fetch_add(1, Ordering::Relaxed);
                        let raw = serde_json::to_string(&reply).unwrap_or_else(|_| "{}".to_owned());
                        let redacted = self.redactor.redact_cow(&raw).into_owned();
                        Ok(Self::ok_result(redacted))
                    }
                    Err(msg) => Ok(Self::err_result(msg)),
                }
            }
            other => {
                self.metrics.rejected_role.fetch_add(1, Ordering::Relaxed);
                Ok(Self::err_result(format!(
                    "UNKNOWN_TOOL: `{other}` is not exposed on scoped MCP server"
                )))
            }
        }
    }
}

/// Active local IPC `rmcp 3.16.0` server handle; tears down listener & removes socket on drop.
pub struct LocalScopedMcpServerHandle {
    endpoint_path: PathBuf,
    metrics: ScopedMcpMetrics,
    stopped: Arc<AtomicBool>,
    shutdown_notify: Arc<Notify>,
    accept_task: Option<tokio::task::JoinHandle<()>>,
}

impl LocalScopedMcpServerHandle {
    pub fn endpoint_path(&self) -> &Path {
        &self.endpoint_path
    }

    pub fn metrics(&self) -> &ScopedMcpMetrics {
        &self.metrics
    }

    pub async fn shutdown(mut self) {
        self.stopped.store(true, Ordering::SeqCst);
        self.shutdown_notify.notify_waiters();
        if let Some(handle) = self.accept_task.take() {
            let _ = handle.await;
        }
        let _ = std::fs::remove_file(&self.endpoint_path);
    }
}

impl Drop for LocalScopedMcpServerHandle {
    fn drop(&mut self) {
        self.stopped.store(true, Ordering::SeqCst);
        self.shutdown_notify.notify_waiters();
        if let Some(handle) = self.accept_task.take() {
            handle.abort();
        }
        let _ = std::fs::remove_file(&self.endpoint_path);
    }
}

/// Spawns a local-only, permission-hardened (`0600` UDS on Unix) `rmcp 3.16.0` server strictly
/// bound to `(task_id, role)` (`S-24` / `SR-09`).
#[cfg(unix)]
pub async fn spawn_local_scoped_mcp_server<S: HostStore>(
    cfg: ScopedMcpServerConfig<'_, S>,
) -> Result<LocalScopedMcpServerHandle, String> {
    use std::os::unix::fs::PermissionsExt;
    use tokio::net::UnixListener;

    // Keep UDS path safely below macOS `SUN_LEN` (~104 bytes).
    let base_dir = match cfg.socket_dir {
        Some(dir) => dir.to_path_buf(),
        None => PathBuf::from("/tmp").join(format!("cc-mcp-{}", std::process::id())),
    };
    std::fs::create_dir_all(&base_dir)
        .map_err(|e| format!("create MCP socket directory `{}`: {e}", base_dir.display()))?;
    let _ = std::fs::set_permissions(&base_dir, std::fs::Permissions::from_mode(0o700));

    static NEXT_SOCK_SEQ: AtomicU64 = AtomicU64::new(1);
    let seq = NEXT_SOCK_SEQ.fetch_add(1, Ordering::Relaxed);
    let full_uuid = Uuid::now_v7().simple().to_string();
    let rand_tail = &full_uuid[full_uuid.len().saturating_sub(8)..];
    let sock_path = base_dir.join(format!("m-{seq}-{rand_tail}.sock"));
    if sock_path.exists() {
        let _ = std::fs::remove_file(&sock_path);
    }

    let listener = UnixListener::bind(&sock_path)
        .map_err(|e| format!("bind local MCP UDS `{}`: {e}", sock_path.display()))?;
    let _ = std::fs::set_permissions(&sock_path, std::fs::Permissions::from_mode(0o600));

    let metrics = ScopedMcpMetrics::default();
    let handler = TaskRoleScopedMcpHandler::from_config(cfg, metrics.clone());

    let stopped = Arc::new(AtomicBool::new(false));
    let shutdown_notify = Arc::new(Notify::new());
    let stopped_bg = Arc::clone(&stopped);
    let notify_bg = Arc::clone(&shutdown_notify);

    let accept_task = tokio::spawn(async move {
        loop {
            if stopped_bg.load(Ordering::SeqCst) {
                break;
            }
            let accepted = tokio::select! {
                _ = notify_bg.notified() => break,
                res = listener.accept() => res,
            };
            let Ok((stream, _)) = accepted else {
                if stopped_bg.load(Ordering::SeqCst) {
                    break;
                }
                continue;
            };
            let conn_handler = handler.clone();
            tokio::spawn(async move {
                if let Ok(running) = serve_server(conn_handler, stream).await {
                    let _ = running.waiting().await;
                }
            });
        }
    });

    Ok(LocalScopedMcpServerHandle {
        endpoint_path: sock_path,
        metrics,
        stopped,
        shutdown_notify,
        accept_task: Some(accept_task),
    })
}

#[cfg(any(not(unix), test))]
const LOOPBACK_AUTH_PREFIX: &str = "CC-MCP-AUTH ";
#[cfg(any(not(unix), test))]
const LOOPBACK_AUTH_MAX_LINE_BYTES: usize = 256;

/// Generates a 256-bit random hex session token for Windows loopback IPC authentication (`S-24` §一 #1).
#[cfg(any(not(unix), test))]
pub(crate) fn generate_loopback_auth_token() -> String {
    let mut seed = [0u8; 32];
    let a = Uuid::now_v7();
    let b = Uuid::now_v7();
    seed[..16].copy_from_slice(a.as_bytes());
    seed[16..].copy_from_slice(b.as_bytes());
    blake3::hash(&seed).to_hex().to_string()
}

#[cfg(any(not(unix), test))]
fn constant_time_eq_bytes(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

/// Writes the per-session loopback authentication line before handing the stream to `rmcp`.
#[cfg(any(not(unix), test))]
pub(crate) async fn write_loopback_auth_handshake<W: AsyncWrite + Unpin>(
    writer: &mut W,
    token: &str,
) -> Result<(), String> {
    use tokio::io::AsyncWriteExt;
    let line = format!("{LOOPBACK_AUTH_PREFIX}{token}\n");
    writer
        .write_all(line.as_bytes())
        .await
        .map_err(|e| format!("write loopback auth handshake: {e}"))?;
    writer
        .flush()
        .await
        .map_err(|e| format!("flush loopback auth handshake: {e}"))
}

/// Verifies the per-session loopback authentication line in constant time (`S-24` §一 #1).
#[cfg(any(not(unix), test))]
pub(crate) async fn verify_loopback_auth_handshake<R: AsyncRead + Unpin>(
    reader: &mut R,
    expected_token: &str,
) -> Result<(), String> {
    use tokio::io::AsyncReadExt;
    let mut buf = Vec::with_capacity(LOOPBACK_AUTH_PREFIX.len() + expected_token.len() + 2);
    let mut byte = [0u8; 1];
    loop {
        let n = reader
            .read(&mut byte)
            .await
            .map_err(|e| format!("read loopback auth handshake: {e}"))?;
        if n == 0 {
            return Err("AUTH_DENIED: unexpected EOF before loopback token".to_owned());
        }
        if byte[0] == b'\n' {
            break;
        }
        buf.push(byte[0]);
        if buf.len() > LOOPBACK_AUTH_MAX_LINE_BYTES {
            return Err("AUTH_DENIED: loopback handshake header exceeded limit".to_owned());
        }
    }
    let line = std::str::from_utf8(&buf)
        .map_err(|_| "AUTH_DENIED: non-UTF-8 loopback auth header".to_owned())?
        .trim_end_matches('\r');
    let provided = line
        .strip_prefix(LOOPBACK_AUTH_PREFIX)
        .ok_or_else(|| "AUTH_DENIED: missing CC-MCP-AUTH prefix".to_owned())?;
    if !constant_time_eq_bytes(provided.as_bytes(), expected_token.as_bytes()) {
        return Err("AUTH_DENIED: invalid loopback session token".to_owned());
    }
    Ok(())
}

/// Windows loopback local-only MCP listener with per-session 256-bit token authentication (`S-24` §一 #1).
#[cfg(not(unix))]
pub async fn spawn_local_scoped_mcp_server<S: HostStore>(
    cfg: ScopedMcpServerConfig<'_, S>,
) -> Result<LocalScopedMcpServerHandle, String> {
    use tokio::net::TcpListener;

    let base_dir = match cfg.socket_dir {
        Some(dir) => dir.to_path_buf(),
        None => std::env::temp_dir().join(format!("cc-mcp-{}", std::process::id())),
    };
    std::fs::create_dir_all(&base_dir)
        .map_err(|e| format!("create MCP endpoint dir `{}`: {e}", base_dir.display()))?;

    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .map_err(|e| format!("bind local loopback MCP listener: {e}"))?;
    let addr = listener
        .local_addr()
        .map_err(|e| format!("read MCP listener addr: {e}"))?;

    let session_token = generate_loopback_auth_token();
    static NEXT_ADDR_SEQ: AtomicU64 = AtomicU64::new(1);
    let seq = NEXT_ADDR_SEQ.fetch_add(1, Ordering::Relaxed);
    let full_uuid = Uuid::now_v7().simple().to_string();
    let rand_tail = &full_uuid[full_uuid.len().saturating_sub(8)..];
    let endpoint_file = base_dir.join(format!("m-{seq}-{rand_tail}.addr"));
    std::fs::write(&endpoint_file, format!("{addr}\n{session_token}\n"))
        .map_err(|e| format!("write loopback endpoint descriptor: {e}"))?;

    let metrics = ScopedMcpMetrics::default();
    let handler = TaskRoleScopedMcpHandler::from_config(cfg, metrics.clone());

    let stopped = Arc::new(AtomicBool::new(false));
    let shutdown_notify = Arc::new(Notify::new());
    let stopped_bg = Arc::clone(&stopped);
    let notify_bg = Arc::clone(&shutdown_notify);
    let token_arc = Arc::new(session_token);

    let accept_task = tokio::spawn(async move {
        loop {
            if stopped_bg.load(Ordering::SeqCst) {
                break;
            }
            let accepted = tokio::select! {
                _ = notify_bg.notified() => break,
                res = listener.accept() => res,
            };
            let Ok((mut stream, _)) = accepted else {
                if stopped_bg.load(Ordering::SeqCst) {
                    break;
                }
                continue;
            };
            let conn_handler = handler.clone();
            let expected_tok = Arc::clone(&token_arc);
            tokio::spawn(async move {
                let auth_res = tokio::time::timeout(
                    std::time::Duration::from_secs(2),
                    verify_loopback_auth_handshake(&mut stream, &expected_tok),
                )
                .await;
                if !matches!(auth_res, Ok(Ok(()))) {
                    return;
                }
                if let Ok(running) = serve_server(conn_handler, stream).await {
                    let _ = running.waiting().await;
                }
            });
        }
    });

    Ok(LocalScopedMcpServerHandle {
        endpoint_path: endpoint_file,
        metrics,
        stopped,
        shutdown_notify,
        accept_task: Some(accept_task),
    })
}

/// Bridges an arbitrary bidirectional async byte stream (`stdin`/`stdout` or test pipe) directly
/// to the Host's scoped local MCP IPC endpoint (`cc-daemon mcp-stdio`, `S-24` §一 #1).
pub async fn bridge_io_to_local_mcp_endpoint<R, W>(
    mut reader: R,
    mut writer: W,
    endpoint: &Path,
) -> Result<(), String>
where
    R: AsyncRead + Unpin,
    W: AsyncWrite + Unpin,
{
    #[cfg(unix)]
    {
        let mut stream = tokio::net::UnixStream::connect(endpoint)
            .await
            .map_err(|e| format!("connect local MCP UDS `{}`: {e}", endpoint.display()))?;
        let (mut sock_read, mut sock_write) = stream.split();
        let to_sock = tokio::io::copy(&mut reader, &mut sock_write);
        let from_sock = tokio::io::copy(&mut sock_read, &mut writer);
        tokio::select! {
            res = to_sock => { res.map(|_| ()).map_err(|e| format!("mcp-stdio write error: {e}")) }
            res = from_sock => { res.map(|_| ()).map_err(|e| format!("mcp-stdio read error: {e}")) }
        }
    }
    #[cfg(not(unix))]
    {
        let raw = std::fs::read_to_string(endpoint)
            .map_err(|e| format!("read MCP endpoint `{}`: {e}", endpoint.display()))?;
        let mut lines = raw.lines();
        let addr_str = lines
            .next()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| format!("malformed MCP endpoint `{}`: missing address", endpoint.display()))?;
        let token = lines
            .next()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| format!("malformed MCP endpoint `{}`: missing session token", endpoint.display()))?;
        let mut stream = tokio::net::TcpStream::connect(addr_str)
            .await
            .map_err(|e| format!("connect local MCP loopback `{addr_str}`: {e}"))?;
        write_loopback_auth_handshake(&mut stream, token).await?;
        let (mut sock_read, mut sock_write) = stream.split();
        let to_sock = tokio::io::copy(&mut reader, &mut sock_write);
        let from_sock = tokio::io::copy(&mut sock_read, &mut writer);
        tokio::select! {
            res = to_sock => { res.map(|_| ()).map_err(|e| format!("mcp-stdio write error: {e}")) }
            res = from_sock => { res.map(|_| ()).map_err(|e| format!("mcp-stdio read error: {e}")) }
        }
    }
}

/// Entrypoint invoked by `cc-daemon mcp-stdio --task <id> --role <role> --socket <path>` (`S-24`).
pub async fn run_mcp_stdio_bridge(
    task_id: &str,
    role: RoleSlot,
    endpoint: &Path,
) -> Result<(), String> {
    if task_id.trim().is_empty() {
        return Err("`--task` must not be empty".to_owned());
    }
    let _ = format_role_slot_str(&role);
    let stdin = tokio::io::stdin();
    let stdout = tokio::io::stdout();
    bridge_io_to_local_mcp_endpoint(stdin, stdout, endpoint).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn loopback_token_handshake_accepts_valid_and_rejects_wrong_token() {
        let token = generate_loopback_auth_token();
        assert_eq!(token.len(), 64);

        let (mut client, mut server) = tokio::io::duplex(256);
        let tok_c = token.clone();
        let writer = tokio::spawn(async move { write_loopback_auth_handshake(&mut client, &tok_c).await });
        let verified = verify_loopback_auth_handshake(&mut server, &token).await;
        writer.await.expect("join writer").expect("write ok");
        assert!(verified.is_ok());

        let (mut bad_client, mut bad_server) = tokio::io::duplex(256);
        let bad_writer = tokio::spawn(async move {
            write_loopback_auth_handshake(&mut bad_client, "0000000000000000").await
        });
        let rejected = verify_loopback_auth_handshake(&mut bad_server, &token).await;
        bad_writer.await.expect("join bad writer").expect("write ok");
        assert!(rejected.is_err());
    }
}
