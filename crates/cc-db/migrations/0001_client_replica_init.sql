-- ============================================================================
-- Desktop Client Multi-Host Replica Schema v2.0 (~/.cc-agent-rs/client-replica.db)
-- All entity tables use composite (host_id, entity_id) primary keys to prevent
-- collisions across multiple paired Hosts (e.g. Mac + Win11).
-- STRICT INVARIANT (CS-10): ZERO synchronous FTS5 triggers!
-- ============================================================================

CREATE TABLE IF NOT EXISTS replica_hosts (
    host_id                 TEXT PRIMARY KEY,
    alias                   TEXT NOT NULL,
    os_kind                 TEXT NOT NULL,
    online                  INTEGER NOT NULL DEFAULT 0,
    rtt_ms                  INTEGER,
    route_tier              TEXT,
    last_event_seq          INTEGER NOT NULL DEFAULT 0,
    authorized_device_count INTEGER NOT NULL DEFAULT 0,
    updated_at_ms           INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS replica_authorized_clients (
    host_id             TEXT NOT NULL,
    client_pubkey_hex   TEXT NOT NULL,
    x25519_pubkey_hex   TEXT NOT NULL,
    device_alias        TEXT NOT NULL,
    client_form         TEXT NOT NULL,
    paired_at_ms        INTEGER NOT NULL,
    revoked_at_ms       INTEGER,
    is_current_device   INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (host_id, client_pubkey_hex)
);

CREATE TABLE IF NOT EXISTS replica_projects (
    host_id             TEXT NOT NULL,
    project_id          TEXT NOT NULL,
    name                TEXT NOT NULL,
    repo_path           TEXT NOT NULL,
    default_branch      TEXT NOT NULL DEFAULT 'main',
    updated_at_ms       INTEGER NOT NULL,
    PRIMARY KEY (host_id, project_id)
);

CREATE TABLE IF NOT EXISTS replica_tasks (
    host_id             TEXT NOT NULL,
    task_id             TEXT NOT NULL,
    project_id          TEXT NOT NULL,
    title               TEXT NOT NULL,
    work_mode           TEXT NOT NULL,
    status              TEXT NOT NULL,
    last_turn_seq       INTEGER NOT NULL DEFAULT 0,
    permission_level    TEXT NOT NULL DEFAULT 'supervised',
    default_triple_json TEXT NOT NULL,
    disposal_policy     TEXT NOT NULL DEFAULT 'create_pr',
    updated_at_ms       INTEGER NOT NULL,
    PRIMARY KEY (host_id, task_id)
);
CREATE INDEX IF NOT EXISTS idx_replica_tasks_host_status ON replica_tasks(host_id, status);

CREATE TABLE IF NOT EXISTS replica_approvals (
    host_id             TEXT NOT NULL,
    approval_id         TEXT NOT NULL,
    task_id             TEXT NOT NULL,
    risk_level          TEXT NOT NULL,
    tool_name           TEXT NOT NULL,
    input_json          TEXT NOT NULL,
    status              TEXT NOT NULL,
    created_at_ms       INTEGER NOT NULL,
    PRIMARY KEY (host_id, approval_id)
);

CREATE TABLE IF NOT EXISTS replica_quotas (
    host_id             TEXT NOT NULL,
    harness             TEXT NOT NULL,
    channel_id          TEXT NOT NULL,
    usage_pct           REAL NOT NULL,
    health              TEXT NOT NULL,
    resets_at_ms        INTEGER,
    updated_at_ms       INTEGER NOT NULL,
    PRIMARY KEY (host_id, harness, channel_id)
);

CREATE TABLE IF NOT EXISTS replica_assets (
    host_id             TEXT NOT NULL,
    task_id             TEXT NOT NULL,
    blake3_hex          TEXT NOT NULL,
    mime                TEXT NOT NULL,
    width               INTEGER,
    height              INTEGER,
    state               TEXT NOT NULL,
    created_at_ms       INTEGER NOT NULL,
    PRIMARY KEY (host_id, task_id, blake3_hex)
);

CREATE TABLE IF NOT EXISTS replica_events (
    rowid               INTEGER PRIMARY KEY AUTOINCREMENT,
    host_id             TEXT NOT NULL,
    event_seq           INTEGER NOT NULL,
    project_id          TEXT,
    task_id             TEXT,
    session_id          TEXT,
    ts_ms               INTEGER NOT NULL,
    kind                TEXT NOT NULL,
    causality_cmd_id    TEXT,
    payload_rmp         BLOB NOT NULL,
    searchable_text     TEXT,
    UNIQUE (host_id, event_seq)
);
CREATE INDEX IF NOT EXISTS idx_replica_events_host_task_seq
    ON replica_events(host_id, task_id, event_seq);

CREATE TABLE IF NOT EXISTS sync_cursors (
    host_id             TEXT PRIMARY KEY,
    last_event_seq      INTEGER NOT NULL DEFAULT 0,
    last_synced_at_ms   INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS replica_fts_index_state (
    id                  INTEGER PRIMARY KEY CHECK (id = 1),
    last_indexed_rowid  INTEGER NOT NULL DEFAULT 0
);
INSERT OR IGNORE INTO replica_fts_index_state(id, last_indexed_rowid) VALUES (1, 0);

CREATE VIRTUAL TABLE IF NOT EXISTS replica_events_fts USING fts5(
    searchable_text,
    content='replica_events',
    content_rowid='rowid',
    tokenize='trigram'
);
