-- ============================================================================
-- Host SSoT Schema v2.0 (bins/cc-daemon ~/.cc-agent-rs/host.db)
-- Connection PRAGMAs set in Rust before migration:
--   PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL;
--   PRAGMA foreign_keys=ON;  PRAGMA busy_timeout=5000;
-- STRICT INVARIANT (CS-10 / SR-04): ZERO synchronous FTS5 triggers on event_log!
-- ============================================================================

CREATE TABLE IF NOT EXISTS host_meta (
    host_id             TEXT PRIMARY KEY,
    alias               TEXT NOT NULL,
    os_kind             TEXT NOT NULL,
    managed_clone_root  TEXT NOT NULL,
    last_event_seq      INTEGER NOT NULL DEFAULT 0,
    updated_at_ms       INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS authorized_clients (
    client_pubkey_hex   TEXT PRIMARY KEY,
    x25519_pubkey_hex   TEXT NOT NULL,
    device_alias        TEXT NOT NULL,
    client_form         TEXT NOT NULL,
    paired_at_ms        INTEGER NOT NULL,
    revoked_at_ms       INTEGER,
    vapid_sub_json      TEXT
);

CREATE TABLE IF NOT EXISTS host_settings (
    key                 TEXT PRIMARY KEY,
    value_json          TEXT NOT NULL,
    updated_at_ms       INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS team_templates (
    template_id         TEXT PRIMARY KEY,
    name                TEXT NOT NULL,
    bindings_json       TEXT NOT NULL,
    is_builtin          INTEGER NOT NULL DEFAULT 0,
    updated_at_ms       INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS projects (
    project_id          TEXT PRIMARY KEY,
    name                TEXT NOT NULL,
    repo_path           TEXT NOT NULL UNIQUE,
    github_repo         TEXT,
    default_branch      TEXT NOT NULL DEFAULT 'main',
    safe_commands_json  TEXT NOT NULL DEFAULT '[]',
    deploy_command      TEXT,
    max_concurrent      INTEGER NOT NULL DEFAULT 3,
    fallback_chain_json TEXT NOT NULL DEFAULT '[]',
    created_at_ms       INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS tasks (
    task_id                  TEXT PRIMARY KEY,
    project_id               TEXT NOT NULL REFERENCES projects(project_id),
    title                    TEXT NOT NULL,
    work_mode                TEXT NOT NULL,
    branch_name              TEXT,
    base_branch              TEXT,
    worktree_path            TEXT,
    status                   TEXT NOT NULL,
    last_turn_seq            INTEGER NOT NULL DEFAULT 0,
    permission_level         TEXT NOT NULL DEFAULT 'supervised',
    session_trust_rules_json TEXT NOT NULL DEFAULT '[]',
    team_template_json       TEXT,
    default_triple_json      TEXT NOT NULL,
    goal_contract_json       TEXT,
    disposal_policy          TEXT NOT NULL DEFAULT 'create_pr',
    muted_until_ms           INTEGER,
    archived_at_ms           INTEGER,
    system_hidden            INTEGER NOT NULL DEFAULT 0,
    created_at_ms            INTEGER NOT NULL,
    updated_at_ms            INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_tasks_project_status ON tasks(project_id, status);
CREATE INDEX IF NOT EXISTS idx_tasks_archived ON tasks(archived_at_ms, updated_at_ms);

CREATE TABLE IF NOT EXISTS sessions (
    session_id          TEXT PRIMARY KEY,
    task_id             TEXT NOT NULL REFERENCES tasks(task_id),
    role_slot           TEXT NOT NULL,
    session_kind        TEXT NOT NULL,
    harness             TEXT NOT NULL,
    model_id            TEXT NOT NULL,
    effort_level        TEXT NOT NULL,
    channel_id          TEXT NOT NULL DEFAULT 'default',
    permission_level    TEXT NOT NULL,
    external_thread_id  TEXT,
    context_usage_pct   REAL NOT NULL DEFAULT 0.0,
    lineage_bridge_json TEXT NOT NULL DEFAULT '{}',
    switched_from_id    TEXT REFERENCES sessions(session_id),
    switched_to_id      TEXT REFERENCES sessions(session_id),
    status              TEXT NOT NULL,
    updated_at_ms       INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_sessions_task_role ON sessions(task_id, role_slot);

CREATE TABLE IF NOT EXISTS approvals (
    approval_id          TEXT PRIMARY KEY,
    task_id              TEXT NOT NULL REFERENCES tasks(task_id),
    session_id           TEXT NOT NULL REFERENCES sessions(session_id),
    risk_level           TEXT NOT NULL,
    tool_name            TEXT NOT NULL,
    input_json           TEXT NOT NULL,
    supports_rewrite     INTEGER NOT NULL DEFAULT 0,
    session_trust_prefix TEXT,
    hibernated           INTEGER NOT NULL DEFAULT 0,
    status               TEXT NOT NULL,
    updated_input_json   TEXT,
    decided_by_client    TEXT,
    created_at_ms        INTEGER NOT NULL,
    resolved_at_ms       INTEGER
);
CREATE INDEX IF NOT EXISTS idx_approvals_pending ON approvals(status, created_at_ms);

CREATE TABLE IF NOT EXISTS turn_checkpoints (
    task_id                  TEXT NOT NULL REFERENCES tasks(task_id),
    turn_seq                 INTEGER NOT NULL,
    pre_tree_oid             TEXT NOT NULL,
    post_tree_oid            TEXT,
    post_files_blake3_json   TEXT NOT NULL DEFAULT '{}',
    oversized_untracked_json TEXT NOT NULL DEFAULT '[]',
    user_prompt              TEXT NOT NULL,
    attachments_json         TEXT NOT NULL DEFAULT '[]',
    created_at_ms            INTEGER NOT NULL,
    PRIMARY KEY (task_id, turn_seq)
);

CREATE TABLE IF NOT EXISTS task_assets (
    task_id             TEXT NOT NULL REFERENCES tasks(task_id),
    blake3_hex          TEXT NOT NULL,
    kind                TEXT NOT NULL,
    mime                TEXT NOT NULL,
    rel_path            TEXT NOT NULL,
    byte_len            INTEGER NOT NULL,
    width               INTEGER,
    height              INTEGER,
    state               TEXT NOT NULL DEFAULT 'ready',
    created_at_ms       INTEGER NOT NULL,
    PRIMARY KEY (task_id, blake3_hex)
);

CREATE TABLE IF NOT EXISTS diff_comments (
    comment_id          TEXT PRIMARY KEY,
    task_id             TEXT NOT NULL REFERENCES tasks(task_id),
    rel_path            TEXT NOT NULL,
    line_no             INTEGER NOT NULL,
    side                TEXT NOT NULL,
    body                TEXT NOT NULL,
    status              TEXT NOT NULL DEFAULT 'draft',
    created_at_ms       INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_diff_comments_task ON diff_comments(task_id, status);

CREATE TABLE IF NOT EXISTS quota_snapshots (
    harness             TEXT NOT NULL,
    channel_id          TEXT NOT NULL,
    usage_pct           REAL NOT NULL,
    health              TEXT NOT NULL,
    resets_at_ms        INTEGER,
    raw_meta_json       TEXT NOT NULL DEFAULT '{}',
    updated_at_ms       INTEGER NOT NULL,
    PRIMARY KEY (harness, channel_id)
);

CREATE TABLE IF NOT EXISTS cron_jobs (
    cron_id             TEXT PRIMARY KEY,
    project_id          TEXT NOT NULL REFERENCES projects(project_id),
    schedule_expr       TEXT,
    run_at_ms           INTEGER,
    missed_policy       TEXT NOT NULL DEFAULT 'queue',
    max_runs            INTEGER,
    run_count           INTEGER NOT NULL DEFAULT 0,
    enabled             INTEGER NOT NULL DEFAULT 1,
    payload_json        TEXT NOT NULL,
    last_fired_at_ms    INTEGER,
    next_fire_at_ms     INTEGER
);

CREATE TABLE IF NOT EXISTS cmd_dedup_log (
    client_cmd_id       TEXT PRIMARY KEY,
    client_pubkey_hex   TEXT NOT NULL,
    result_seq          INTEGER NOT NULL,
    applied_at_ms       INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS event_log (
    event_seq           INTEGER PRIMARY KEY AUTOINCREMENT,
    project_id          TEXT,
    task_id             TEXT,
    session_id          TEXT,
    ts_ms               INTEGER NOT NULL,
    kind                TEXT NOT NULL,
    causality_cmd_id    TEXT,
    payload_rmp         BLOB NOT NULL,
    searchable_text     TEXT
);
CREATE INDEX IF NOT EXISTS idx_event_log_task_seq ON event_log(task_id, event_seq);

CREATE TABLE IF NOT EXISTS fts_index_state (
    id                  INTEGER PRIMARY KEY CHECK (id = 1),
    last_indexed_seq    INTEGER NOT NULL DEFAULT 0
);
INSERT OR IGNORE INTO fts_index_state(id, last_indexed_seq) VALUES (1, 0);

CREATE VIRTUAL TABLE IF NOT EXISTS events_fts USING fts5(
    searchable_text,
    content='event_log',
    content_rowid='event_seq',
    tokenize='trigram'
);

-- ============================================================================
-- System 1: Personal Self-Evolution Memory Foundation (`S-38` / `FD-8`)
-- Zero synchronous FTS5 triggers on event_log (`CS-10`).
-- ============================================================================

CREATE TABLE IF NOT EXISTS learning_items (
    item_id                 TEXT PRIMARY KEY,
    scope                   TEXT NOT NULL,
    project_id              TEXT,
    category                TEXT NOT NULL,
    slug                    TEXT NOT NULL,
    title                   TEXT NOT NULL,
    content                 TEXT NOT NULL,
    trigger_globs_json      TEXT NOT NULL DEFAULT '[]',
    mount_tier              TEXT NOT NULL DEFAULT 'core_turn1',
    positive_count          INTEGER NOT NULL DEFAULT 0,
    negative_count          INTEGER NOT NULL DEFAULT 0,
    bayesian_utility        REAL NOT NULL DEFAULT 0.6,
    current_revision        INTEGER NOT NULL DEFAULT 1,
    source_project_ids_json TEXT NOT NULL DEFAULT '[]',
    updated_at_ms           INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_learning_items_scope_cat
    ON learning_items(scope, project_id, category);
CREATE UNIQUE INDEX IF NOT EXISTS idx_learning_items_scope_slug
    ON learning_items(scope, COALESCE(project_id, ''), slug);

CREATE TABLE IF NOT EXISTS learning_episodes (
    episode_id      TEXT PRIMARY KEY,
    project_id      TEXT,
    task_id         TEXT,
    signal          TEXT NOT NULL,
    weight          INTEGER NOT NULL,
    sanitized_text  TEXT NOT NULL,
    status          TEXT NOT NULL DEFAULT 'pending',
    created_at_ms   INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_learning_episodes_status_task
    ON learning_episodes(status, task_id, created_at_ms);

CREATE TABLE IF NOT EXISTS learning_revisions (
    revision_id     TEXT PRIMARY KEY,
    item_id         TEXT NOT NULL REFERENCES learning_items(item_id) ON DELETE CASCADE,
    revision_no     INTEGER NOT NULL,
    op              TEXT NOT NULL,
    prev_content    TEXT,
    next_content    TEXT NOT NULL,
    reason          TEXT NOT NULL,
    created_at_ms   INTEGER NOT NULL,
    UNIQUE(item_id, revision_no)
);
CREATE INDEX IF NOT EXISTS idx_learning_revisions_item
    ON learning_revisions(item_id, revision_no DESC);

CREATE TABLE IF NOT EXISTS session_learning_attributions (
    session_id      TEXT NOT NULL,
    item_id         TEXT NOT NULL REFERENCES learning_items(item_id) ON DELETE CASCADE,
    task_id         TEXT,
    helpful         INTEGER NOT NULL,
    recorded_at_ms  INTEGER NOT NULL,
    PRIMARY KEY (session_id, item_id)
);

CREATE TABLE IF NOT EXISTS harness_routing_priors (
    domain_key      TEXT NOT NULL,
    harness         TEXT NOT NULL,
    model_id        TEXT NOT NULL,
    rescue_wins     INTEGER NOT NULL DEFAULT 0,
    golden_oneshots INTEGER NOT NULL DEFAULT 0,
    failures        INTEGER NOT NULL DEFAULT 0,
    win_rate        REAL NOT NULL DEFAULT 0.5,
    updated_at_ms   INTEGER NOT NULL,
    PRIMARY KEY (domain_key, harness, model_id)
);

CREATE TABLE IF NOT EXISTS self_evolution_config (
    id              INTEGER PRIMARY KEY CHECK (id = 1),
    config_json     TEXT NOT NULL,
    updated_at_ms   INTEGER NOT NULL
);

-- ============================================================================
-- System 2: Multi-Project 6-Role Self-Optimization Foundation (`S-40`–`S-41` / `FD-9`)
-- Zero synchronous FTS5 triggers on event_log (`CS-10`).
-- ============================================================================

CREATE TABLE IF NOT EXISTS project_feature_nodes (
    project_id                TEXT NOT NULL REFERENCES projects(project_id) ON DELETE CASCADE,
    node_key                  TEXT NOT NULL,
    parent_key                TEXT,
    level                     INTEGER NOT NULL CHECK (level BETWEEN 1 AND 3),
    title                     TEXT NOT NULL,
    summary                   TEXT NOT NULL,
    surface_kind              TEXT NOT NULL,
    allowed_paths_json        TEXT NOT NULL DEFAULT '[]',
    micro_specs_json          TEXT NOT NULL DEFAULT '[]',
    coverage_runs             INTEGER NOT NULL DEFAULT 0,
    consecutive_local_patches INTEGER NOT NULL DEFAULT 0,
    consecutive_gate_failures INTEGER NOT NULL DEFAULT 0,
    failure_blacklist_json    TEXT NOT NULL DEFAULT '[]',
    healthy_cooldown_until_ms INTEGER,
    failure_cooldown_until_ms INTEGER,
    last_run_at_ms            INTEGER,
    updated_at_ms             INTEGER NOT NULL,
    PRIMARY KEY (project_id, node_key)
);
CREATE INDEX IF NOT EXISTS idx_feature_nodes_project_level
    ON project_feature_nodes(project_id, level, parent_key);

CREATE TABLE IF NOT EXISTS project_optimization_configs (
    project_id    TEXT PRIMARY KEY REFERENCES projects(project_id) ON DELETE CASCADE,
    config_json   TEXT NOT NULL,
    updated_at_ms INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS project_optimization_findings (
    finding_id        TEXT PRIMARY KEY,
    project_id        TEXT NOT NULL REFERENCES projects(project_id) ON DELETE CASCADE,
    node_key          TEXT NOT NULL,
    file_path         TEXT NOT NULL,
    fingerprint       TEXT NOT NULL,
    severity          TEXT NOT NULL,
    source            TEXT NOT NULL,
    title             TEXT NOT NULL,
    evidence          TEXT NOT NULL,
    status            TEXT NOT NULL DEFAULT 'open',
    claimed_by_run_id TEXT,
    attempt_count     INTEGER NOT NULL DEFAULT 0,
    created_at_ms     INTEGER NOT NULL,
    updated_at_ms     INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_opt_findings_proj_status
    ON project_optimization_findings(project_id, status, node_key);
CREATE INDEX IF NOT EXISTS idx_opt_findings_proj_file
    ON project_optimization_findings(project_id, file_path);

CREATE TABLE IF NOT EXISTS project_optimization_runs (
    run_id                   TEXT PRIMARY KEY,
    project_id               TEXT NOT NULL REFERENCES projects(project_id) ON DELETE CASCADE,
    node_key                 TEXT NOT NULL,
    parent_l2_key            TEXT,
    parent_l1_key            TEXT,
    surface_kind             TEXT NOT NULL,
    arch_consolidation       INTEGER NOT NULL DEFAULT 0,
    baseline_state           TEXT NOT NULL,
    base_commit_sha          TEXT,
    worktree_branch          TEXT,
    worktree_path            TEXT,
    disposition              TEXT NOT NULL,
    current_role             TEXT,
    rework_round             INTEGER NOT NULL DEFAULT 0,
    claimed_finding_ids_json TEXT NOT NULL DEFAULT '[]',
    touched_paths_json       TEXT NOT NULL DEFAULT '[]',
    role_receipts_json       TEXT NOT NULL DEFAULT '[]',
    gate_eval_json           TEXT,
    diff_snapshot            TEXT,
    merge_commit_sha         TEXT,
    pending_approval_id      TEXT,
    root_cause_excerpt       TEXT,
    last_heartbeat_ms        INTEGER NOT NULL,
    started_at_ms            INTEGER NOT NULL,
    completed_at_ms          INTEGER
);
CREATE INDEX IF NOT EXISTS idx_opt_runs_proj_disp
    ON project_optimization_runs(project_id, disposition, started_at_ms DESC);
