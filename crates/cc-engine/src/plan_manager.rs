//! DAG Execution Plan Validator, Symlink-Safe `.agents/task/` Artifact Access,
//! and Role-Scoped Write Enforcement (`S-24` §一 / `domain-spec.md` §5.2 / `CS-10`).

use cc_crypto::SecretRedactor;
use cc_protocol::{
    AppError, ErrorCode, PlanDagSnapshot, PlanDecisionStatus, PlanStepNode, PlanStepStatus,
    RoleSlot,
};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::{Component, Path, PathBuf};

pub const PLAN_MAX_STEPS: usize = 32;
pub const PLAN_MAX_TITLE_CHARS: usize = 240;
pub const PLAN_MAX_GOAL_CHARS: usize = 2_000;
pub const PLAN_MAX_SUMMARY_CHARS: usize = 1_000;
pub const PLAN_MIN_FEEDBACK_CHARS: usize = 2;
pub const PLAN_MAX_FEEDBACK_CHARS: usize = 4_000;
pub const SCOPED_ARTIFACT_MAX_BYTES: usize = 512 * 1024;

/// Parses a CLI/wire role string into a `RoleSlot` (`S-24` §一 #1).
pub fn parse_role_slot_str(raw: &str) -> Result<RoleSlot, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("role must not be empty".to_owned());
    }
    match trimmed.to_ascii_lowercase().as_str() {
        "orchestrator" => Ok(RoleSlot::Orchestrator),
        "designer" => Ok(RoleSlot::Designer),
        "implementer" | "coder" => Ok(RoleSlot::Implementer),
        "reviewer" => Ok(RoleSlot::Reviewer),
        "supervisor" => Ok(RoleSlot::Supervisor),
        _ => {
            if let Some(rest) = trimmed
                .strip_prefix("custom:")
                .or_else(|| trimmed.strip_prefix("Custom:"))
            {
                let clean = rest.trim();
                if clean.is_empty() || clean.len() > 64 {
                    return Err("custom role name must be 1..=64 chars".to_owned());
                }
                return Ok(RoleSlot::Custom(clean.to_owned()));
            }
            Err(format!(
                "unknown role `{trimmed}` (expected orchestrator, designer, implementer, reviewer, supervisor, or custom:<name>)"
            ))
        }
    }
}

/// Canonical lowercase CLI/wire string representation for `RoleSlot`.
pub fn format_role_slot_str(role: &RoleSlot) -> String {
    match role {
        RoleSlot::Orchestrator => "orchestrator".to_owned(),
        RoleSlot::Designer => "designer".to_owned(),
        RoleSlot::Implementer => "implementer".to_owned(),
        RoleSlot::Reviewer => "reviewer".to_owned(),
        RoleSlot::Supervisor => "supervisor".to_owned(),
        RoleSlot::Custom(name) => format!("custom:{name}"),
    }
}

/// Scrubs all free-form text fields inside a `PlanDagSnapshot` via `SecretRedactor` (`CS-10`).
pub fn redact_plan_dag(plan: &mut PlanDagSnapshot, redactor: &SecretRedactor) {
    if let Some(summary) = &mut plan.summary {
        *summary = redactor.redact_cow(summary).into_owned();
    }
    if let Some(fb) = &mut plan.feedback {
        *fb = redactor.redact_cow(fb).into_owned();
    }
    if let Some(by) = &mut plan.decided_by {
        *by = redactor.redact_cow(by).into_owned();
    }
    for step in &mut plan.steps {
        step.title = redactor.redact_cow(&step.title).into_owned();
        step.goal = redactor.redact_cow(&step.goal).into_owned();
        if let Some(art) = &mut step.design_artifact_id {
            *art = redactor.redact_cow(art).into_owned();
        }
        if let RoleSlot::Custom(custom_role) = &mut step.role {
            *custom_role = redactor.redact_cow(custom_role).into_owned();
        }
    }
}

/// Validates and sanitizes an incoming DAG plan submitted by `Orchestrator` via `submit_plan`.
///
/// Hard invariants (`S-24` §一 #2 / §五):
/// - `1..=32` steps, unique `step_no >= 1`, non-empty bounded `title` and `goal`.
/// - Every `depends_on` target must exist in `steps` and must not self-loop (`dep != step_no`).
/// - Kahn's topological sort must visit 100% of nodes (zero directed cycles).
/// - All text fields are scrubbed via `SecretRedactor`.
pub fn validate_and_sanitize_plan_dag(
    task_id: &str,
    plan_id: String,
    summary: Option<String>,
    raw_steps: Vec<PlanStepNode>,
    now_ms: i64,
    redactor: &SecretRedactor,
    host_id: Option<&str>,
) -> Result<PlanDagSnapshot, AppError> {
    let invalid = |msg: String| {
        AppError::from_code(ErrorCode::InvalidPlanDag, host_id.map(str::to_owned), None)
            .with_summary(msg)
    };

    if raw_steps.is_empty() {
        return Err(invalid(
            "执行计划至少需要包含 1 个步骤，已退回编排者补充".to_owned(),
        ));
    }
    if raw_steps.len() > PLAN_MAX_STEPS {
        return Err(invalid(format!(
            "执行计划步骤数超出上限（最多 {PLAN_MAX_STEPS} 步），请精简后重新提交"
        )));
    }

    let mut seen_step_nos = BTreeSet::new();
    let mut sanitized_steps = Vec::with_capacity(raw_steps.len());

    for raw in raw_steps {
        if raw.step_no == 0 {
            return Err(invalid(
                "步骤编号 step_no 必须从 1 开始，已拒绝非法步骤编号 0".to_owned(),
            ));
        }
        if !seen_step_nos.insert(raw.step_no) {
            return Err(invalid(format!(
                "执行计划存在重复步骤编号 #{}，请修正后重新提交",
                raw.step_no
            )));
        }

        let title = raw.title.trim();
        if title.is_empty() || title.chars().count() > PLAN_MAX_TITLE_CHARS {
            return Err(invalid(format!(
                "步骤 #{} 标题不能为空且需控制在 {PLAN_MAX_TITLE_CHARS} 字以内",
                raw.step_no
            )));
        }
        let goal = raw.goal.trim();
        if goal.is_empty() || goal.chars().count() > PLAN_MAX_GOAL_CHARS {
            return Err(invalid(format!(
                "步骤 #{} 目标说明不能为空且需控制在 {PLAN_MAX_GOAL_CHARS} 字以内",
                raw.step_no
            )));
        }

        let mut dedup_deps = Vec::with_capacity(raw.depends_on.len());
        for dep in raw.depends_on {
            if dep == raw.step_no {
                return Err(invalid(format!(
                    "步骤 #{} 存在自循环依赖（depends_on 包含自身），已拒绝含环 DAG",
                    raw.step_no
                )));
            }
            if !dedup_deps.contains(&dep) {
                dedup_deps.push(dep);
            }
        }

        let design_artifact_id = raw
            .design_artifact_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| redactor.redact_cow(s).into_owned());

        let clean_role = match raw.role {
            RoleSlot::Custom(name) => {
                let t = name.trim();
                if t.is_empty() {
                    return Err(invalid(format!(
                        "步骤 #{} 自定义角色名称不能为空",
                        raw.step_no
                    )));
                }
                RoleSlot::Custom(redactor.redact_cow(t).into_owned())
            }
            other => other,
        };

        sanitized_steps.push(PlanStepNode {
            step_no: raw.step_no,
            title: redactor.redact_cow(title).into_owned(),
            role: clean_role,
            goal: redactor.redact_cow(goal).into_owned(),
            depends_on: dedup_deps,
            design_artifact_id,
            status: PlanStepStatus::Pending,
        });
    }

    // Validate all dependency references exist & run Kahn's topological sort to forbid cycles.
    let mut in_degree: BTreeMap<u32, usize> = BTreeMap::new();
    let mut dependents: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
    for step in &sanitized_steps {
        in_degree.insert(step.step_no, step.depends_on.len());
        dependents.entry(step.step_no).or_default();
    }
    for step in &sanitized_steps {
        for &dep in &step.depends_on {
            if !seen_step_nos.contains(&dep) {
                return Err(invalid(format!(
                    "步骤 #{} 引用了不存在的前置依赖步骤 #{}，已拒绝无效 DAG",
                    step.step_no, dep
                )));
            }
            dependents.entry(dep).or_default().push(step.step_no);
        }
    }

    let mut queue: VecDeque<u32> = in_degree
        .iter()
        .filter_map(|(&node, &deg)| (deg == 0).then_some(node))
        .collect();
    let mut visited = 0usize;
    while let Some(curr) = queue.pop_front() {
        visited += 1;
        if let Some(children) = dependents.get(&curr) {
            for &child in children {
                if let Some(deg) = in_degree.get_mut(&child) {
                    *deg = deg.saturating_sub(1);
                    if *deg == 0 {
                        queue.push_back(child);
                    }
                }
            }
        }
    }

    if visited != sanitized_steps.len() {
        let cycle_nodes: Vec<String> = in_degree
            .into_iter()
            .filter_map(|(node, deg)| (deg > 0).then_some(format!("#{node}")))
            .collect();
        return Err(invalid(format!(
            "检测到执行计划存在有向循环依赖（涉及步骤 {}），已要求编排者重新整理",
            cycle_nodes.join(" → ")
        )));
    }

    sanitized_steps.sort_by_key(|s| s.step_no);

    let clean_summary = summary
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| {
            let truncated: String = s.chars().take(PLAN_MAX_SUMMARY_CHARS).collect();
            redactor.redact_cow(&truncated).into_owned()
        });

    let mut snap = PlanDagSnapshot {
        plan_id,
        task_id: task_id.to_owned(),
        summary: clean_summary,
        steps: sanitized_steps,
        status: PlanDecisionStatus::PendingApproval,
        feedback: None,
        decided_by: None,
        created_at_ms: now_ms,
        decided_at_ms: None,
    };
    redact_plan_dag(&mut snap, redactor);
    Ok(snap)
}

/// Validates a relative path intended to live strictly inside `.agents/task/` (`S-24` §一 #2 / `CS-10`).
pub fn validate_scoped_artifact_rel_path(rel_path: &str) -> Result<PathBuf, String> {
    let trimmed = rel_path.trim();
    if trimmed.is_empty() {
        return Err("PATH_DENIED: rel_path must not be empty".to_owned());
    }
    if trimmed.len() > 256 {
        return Err("PATH_DENIED: rel_path exceeds 256 bytes".to_owned());
    }
    if trimmed.starts_with('/')
        || trimmed.starts_with('\\')
        || trimmed.contains('\\')
        || trimmed.contains(':')
        || trimmed.chars().any(|c| c == '\0' || c.is_control())
    {
        return Err(format!(
            "PATH_DENIED: `{trimmed}` must be a safe POSIX relative path inside .agents/task/"
        ));
    }

    let mut clean = PathBuf::new();
    for comp in Path::new(trimmed).components() {
        match comp {
            Component::Normal(seg) => {
                let s = seg.to_string_lossy();
                if s == "." || s == ".." {
                    return Err(format!(
                        "PATH_DENIED: path traversal component in `{trimmed}` is forbidden"
                    ));
                }
                clean.push(seg);
            }
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(format!(
                    "PATH_DENIED: path traversal or absolute component in `{trimmed}` is forbidden"
                ));
            }
        }
    }
    if clean.as_os_str().is_empty() {
        return Err("PATH_DENIED: rel_path resolved to empty path".to_owned());
    }
    Ok(clean)
}

/// Enforces `RoleSlot` write permissions for `write_artifact` inside `.agents/task/` (`S-24` §一 #2).
pub fn enforce_artifact_write_role(role: &RoleSlot, clean_rel: &Path) -> Result<(), String> {
    let normalized = clean_rel.to_string_lossy().replace('\\', "/");
    // Managed system files (`goal.json`, `plan.json`) cannot be arbitrarily clobbered by read-only
    // roles or raw `write_artifact` bypassing ratchet / DAG validation.
    if normalized == "goal.json" || normalized == "plan.json" {
        return Err(format!(
            "ROLE_DENIED: `{normalized}` is host-managed and cannot be overwritten via write_artifact"
        ));
    }
    match role {
        RoleSlot::Orchestrator | RoleSlot::Implementer | RoleSlot::Designer => Ok(()),
        RoleSlot::Reviewer => {
            if normalized == "review.md"
                || (normalized.starts_with("reviews/") && normalized.ends_with(".md"))
            {
                Ok(())
            } else {
                Err(format!(
                    "ROLE_DENIED: reviewer is read-only and may only write review.md or reviews/*.md (attempted `{normalized}`)"
                ))
            }
        }
        RoleSlot::Supervisor => {
            if normalized == "supervisor.md"
                || (normalized.starts_with("supervisor/") && normalized.ends_with(".md"))
            {
                Ok(())
            } else {
                Err(format!(
                    "ROLE_DENIED: supervisor is read-only and may only write supervisor.md or supervisor/*.md (attempted `{normalized}`)"
                ))
            }
        }
        RoleSlot::Custom(name) => Err(format!(
            "ROLE_DENIED: custom role `{name}` does not have write_artifact permission"
        )),
    }
}

fn ensure_no_symlink_segment(path: &Path, expect_dir: bool) -> Result<(), String> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) => {
            if meta.file_type().is_symlink() {
                return Err(format!(
                    "PATH_DENIED: symlink escape detected at `{}`",
                    path.display()
                ));
            }
            if expect_dir && !meta.is_dir() {
                return Err(format!(
                    "PATH_DENIED: expected directory at `{}`",
                    path.display()
                ));
            }
            if !expect_dir && !meta.is_file() {
                return Err(format!(
                    "PATH_DENIED: expected regular file at `{}`",
                    path.display()
                ));
            }
            Ok(())
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(format!("PATH_DENIED: stat failed: {err}")),
    }
}

fn validate_agents_task_chain(
    worktree: &Path,
    clean_rel: &Path,
    create_dirs: bool,
    check_leaf: bool,
) -> Result<PathBuf, String> {
    let agents_dir = worktree.join(".agents");
    ensure_no_symlink_segment(&agents_dir, true)?;
    let task_dir = agents_dir.join("task");
    ensure_no_symlink_segment(&task_dir, true)?;

    if create_dirs {
        std::fs::create_dir_all(&task_dir)
            .map_err(|e| format!("failed to prepare .agents/task directory: {e}"))?;
        ensure_no_symlink_segment(&agents_dir, true)?;
        ensure_no_symlink_segment(&task_dir, true)?;
    }

    let mut cur = task_dir;
    let components: Vec<_> = clean_rel.components().collect();
    for (idx, comp) in components.iter().enumerate() {
        let is_last = idx + 1 == components.len();
        cur.push(comp);
        if is_last {
            if check_leaf {
                ensure_no_symlink_segment(&cur, false)?;
            }
        } else {
            ensure_no_symlink_segment(&cur, true)?;
            if create_dirs {
                std::fs::create_dir_all(&cur)
                    .map_err(|e| format!("failed to create artifact subdir: {e}"))?;
                ensure_no_symlink_segment(&cur, true)?;
            }
        }
    }
    Ok(cur)
}

/// Atomically writes `.agents/task/plan.json` with symlink anti-escape checks (`S-24` §一 #2).
pub fn write_workspace_plan_json(
    worktree: &Path,
    plan: &PlanDagSnapshot,
    redactor: &SecretRedactor,
    host_id: Option<&str>,
) -> Result<PathBuf, AppError> {
    let mut safe_plan = plan.clone();
    redact_plan_dag(&mut safe_plan, redactor);
    let target =
        validate_agents_task_chain(worktree, Path::new("plan.json"), true, true).map_err(|e| {
            AppError::from_code(ErrorCode::InvalidPlanDag, host_id.map(str::to_owned), None)
                .with_summary(e)
        })?;
    let tmp = target.with_file_name(".plan.json.tmp");
    ensure_no_symlink_segment(&tmp, false).map_err(|e| {
        AppError::from_code(ErrorCode::InvalidPlanDag, host_id.map(str::to_owned), None)
            .with_summary(e)
    })?;
    let bytes = serde_json::to_vec_pretty(&safe_plan).map_err(|e| {
        AppError::from_code(ErrorCode::InvalidPlanDag, host_id.map(str::to_owned), None)
            .with_summary(format!("序列化 .agents/task/plan.json 失败：{e}"))
    })?;
    std::fs::write(&tmp, bytes).map_err(|e| {
        AppError::from_code(ErrorCode::InvalidPlanDag, host_id.map(str::to_owned), None)
            .with_summary(format!("写入临时计划文件失败：{e}"))
    })?;
    std::fs::rename(&tmp, &target).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        AppError::from_code(ErrorCode::InvalidPlanDag, host_id.map(str::to_owned), None)
            .with_summary(format!("原子落盘 .agents/task/plan.json 失败：{e}"))
    })?;
    Ok(target)
}

/// Reads an artifact strictly inside `.agents/task/<rel_path>` with symlink defense, size cap,
/// and outbound `SecretRedactor` scrubbing (`S-24` §一 #2 / `CS-10`).
pub fn read_scoped_task_artifact(
    worktree: &Path,
    rel_path: &str,
    redactor: &SecretRedactor,
) -> Result<String, String> {
    let clean_rel = validate_scoped_artifact_rel_path(rel_path)?;
    let target = validate_agents_task_chain(worktree, &clean_rel, false, false)?;
    let meta = std::fs::symlink_metadata(&target)
        .map_err(|e| format!("ARTIFACT_NOT_FOUND: `{rel_path}` ({e})"))?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Err(format!("PATH_DENIED: `{rel_path}` is not a regular file"));
    }
    if meta.len() as usize > SCOPED_ARTIFACT_MAX_BYTES {
        return Err(format!(
            "ARTIFACT_TOO_LARGE: `{rel_path}` exceeds {} KiB cap",
            SCOPED_ARTIFACT_MAX_BYTES / 1024
        ));
    }
    let raw = std::fs::read_to_string(&target)
        .map_err(|e| format!("ARTIFACT_READ_FAILED: `{rel_path}` ({e})"))?;
    Ok(redactor.redact_cow(&raw).into_owned())
}

/// Writes an artifact strictly inside `.agents/task/<rel_path>` enforcing role permissions,
/// symlink anti-escape checks, size cap, and `SecretRedactor` scrubbing (`S-24` §一 #2 / `CS-10`).
pub fn write_scoped_task_artifact(
    worktree: &Path,
    role: &RoleSlot,
    rel_path: &str,
    content: &str,
    redactor: &SecretRedactor,
) -> Result<usize, String> {
    let clean_rel = validate_scoped_artifact_rel_path(rel_path)?;
    enforce_artifact_write_role(role, &clean_rel)?;
    if content.len() > SCOPED_ARTIFACT_MAX_BYTES {
        return Err(format!(
            "ARTIFACT_TOO_LARGE: content exceeds {} KiB cap",
            SCOPED_ARTIFACT_MAX_BYTES / 1024
        ));
    }
    let target = validate_agents_task_chain(worktree, &clean_rel, true, true)?;
    let tmp_name = format!(
        ".{}.tmp",
        target
            .file_name()
            .map(|n| n.to_string_lossy())
            .unwrap_or_else(|| "artifact".into())
    );
    let tmp = target.with_file_name(tmp_name);
    ensure_no_symlink_segment(&tmp, false)?;

    let redacted = redactor.redact_cow(content);
    std::fs::write(&tmp, redacted.as_bytes())
        .map_err(|e| format!("ARTIFACT_WRITE_FAILED: {e}"))?;
    std::fs::rename(&tmp, &target).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("ARTIFACT_WRITE_FAILED: {e}")
    })?;
    Ok(redacted.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_step(step_no: u32, depends_on: Vec<u32>) -> PlanStepNode {
        PlanStepNode {
            step_no,
            title: format!("步骤 {step_no}"),
            role: RoleSlot::Implementer,
            goal: format!("完成步骤 {step_no}"),
            depends_on,
            design_artifact_id: None,
            status: PlanStepStatus::Pending,
        }
    }

    #[test]
    fn dag_validator_accepts_4step_dag_and_rejects_cycles_and_missing_deps() {
        let redactor = SecretRedactor::default();
        let valid = validate_and_sanitize_plan_dag(
            "task-1",
            "plan-1".into(),
            Some("4 步执行计划".into()),
            vec![
                mk_step(1, vec![]),
                mk_step(2, vec![1]),
                mk_step(3, vec![1, 2]),
                mk_step(4, vec![3]),
            ],
            1_760_000_000_000,
            &redactor,
            Some("host-1"),
        )
        .expect("valid 4-step DAG");
        assert_eq!(valid.steps.len(), 4);
        assert_eq!(valid.status, PlanDecisionStatus::PendingApproval);

        // Cycle 1 -> 2 -> 1
        let cycle_err = validate_and_sanitize_plan_dag(
            "task-1",
            "plan-cycle".into(),
            None,
            vec![mk_step(1, vec![2]), mk_step(2, vec![1])],
            1_760_000_000_000,
            &redactor,
            Some("host-1"),
        )
        .expect_err("cycle must fail");
        assert_eq!(cycle_err.code, ErrorCode::InvalidPlanDag);
        assert!(cycle_err.summary.contains("循环依赖"));

        // Missing dependency 99
        let missing_err = validate_and_sanitize_plan_dag(
            "task-1",
            "plan-missing".into(),
            None,
            vec![mk_step(1, vec![99])],
            1_760_000_000_000,
            &redactor,
            Some("host-1"),
        )
        .expect_err("missing dep must fail");
        assert_eq!(missing_err.code, ErrorCode::InvalidPlanDag);
    }

    #[test]
    fn scoped_artifact_blocks_traversal_symlinks_and_readonly_roles() {
        let dir = std::env::temp_dir().join(format!("cc-s24-art-{}", uuid::Uuid::now_v7()));
        std::fs::create_dir_all(&dir).expect("mkdir");
        let redactor = SecretRedactor::default();

        assert!(validate_scoped_artifact_rel_path("../secret.txt").is_err());
        assert!(validate_scoped_artifact_rel_path("/etc/passwd").is_err());
        assert!(validate_scoped_artifact_rel_path("a/../../b").is_err());

        // Reviewer can write review.md but NOT notes.md
        let n = write_scoped_task_artifact(
            &dir,
            &RoleSlot::Reviewer,
            "review.md",
            "LGTM with 1 minor comment",
            &redactor,
        )
        .expect("reviewer review.md ok");
        assert!(n > 0);
        assert!(
            write_scoped_task_artifact(&dir, &RoleSlot::Reviewer, "notes.md", "nope", &redactor)
                .is_err()
        );
        assert!(
            write_scoped_task_artifact(
                &dir,
                &RoleSlot::Supervisor,
                "review.md",
                "nope",
                &redactor
            )
            .is_err()
        );
        assert!(
            write_scoped_task_artifact(
                &dir,
                &RoleSlot::Supervisor,
                "supervisor.md",
                "all healthy",
                &redactor
            )
            .is_ok()
        );

        #[cfg(unix)]
        {
            let outside = dir.join("outside.txt");
            std::fs::write(&outside, "secret outside").expect("write outside");
            let sym = dir.join(".agents/task/escape.md");
            std::os::unix::fs::symlink(&outside, &sym).expect("symlink");
            let err = read_scoped_task_artifact(&dir, "escape.md", &redactor)
                .expect_err("symlink read must be blocked");
            assert!(err.contains("PATH_DENIED"));
        }

        let _ = std::fs::remove_dir_all(&dir);
    }
}
