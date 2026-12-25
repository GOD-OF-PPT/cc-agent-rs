//! Host Doctor & Unified Settings Controller (`S-07` / `FD-7` §7.1).
//!
//! Enforces strict validation for `HostSettingsPatch` (Relay URL scheme, `managed_clone_root`,
//! default `ExecutorTriple`, and paired `HH:MM` VAPID DND quiet hours), executes idempotent
//! `HostStore` mutations via `cmd_dedup_log`, and broadcasts `HostDoctorUpdated` /
//! `HostSettingsUpdated` events to all paired client devices.

use crate::burnin_telemetry::{
    BurnInTelemetrySource, CutoverSignOffExecutionOutcome, default_telemetry_source,
    evaluate_burnin_cutover_report, execute_record_cutover_signoff,
};
use crate::quota_router::{
    MAX_QUOTA_WARNING_PCT, MIN_QUOTA_WARNING_PCT, validate_equivalence_groups,
};
use crate::security_audit::{SecurityPostureAuditor, SecurityTightenOutcome};
use crate::v1_migration::{
    V1ImportExecutionOutcome, V1MigrationConfig, execute_v1_project_import,
    preview_v1_project_import,
};
use cc_adapters::{CommandSafetyGuard, ConstitutionalSafetyGuard, HostDoctorProber};
use cc_crypto::SecretRedactor;
use cc_db::{CommitOutcome, HostMutation, HostStore};
use cc_protocol::{
    AppError, BurnInCutoverReport, ClientCommand, ClientCommandEnvelope, EffectiveSettings,
    ErrorCode, EventEnvelope, HostDoctorReport, HostSettingsPatch, RecoveryAction,
    SecurityPostureReport, V1ProjectImportPreview,
};
use serde::Deserialize;
use std::sync::Arc;
use tokio::sync::{Mutex, broadcast};

/// Outcome of handling `RunHostDoctor` or `UpdateHostSettings`.
#[derive(Debug, Clone, PartialEq)]
pub enum SettingsCommandOutcome {
    DoctorUpdated {
        report: HostDoctorReport,
        event_seq: u64,
    },
    SettingsUpdated {
        settings: EffectiveSettings,
        event_seq: u64,
    },
    SecurityPostureUpdated {
        report: SecurityPostureReport,
        event_seq: u64,
    },
    V1ProjectsImported {
        imported_count: u32,
        skipped_count: u32,
        event_seq: u64,
    },
    CutoverSignOffUpdated {
        report: BurnInCutoverReport,
        event_seq: u64,
    },
    DuplicateIgnored {
        result_seq: u64,
    },
}

fn invalid_settings_err(host_id: Option<&str>, summary: impl Into<String>) -> AppError {
    AppError {
        code: ErrorCode::InvalidHostSettings,
        host_id: host_id.map(str::to_owned),
        harness: None,
        summary: summary.into(),
        recovery: RecoveryAction {
            kind: "focus_invalid_field".to_owned(),
            label: "定位错误字段".to_owned(),
        },
        drift_conflict: None,
        conflict_files: None,
    }
}

/// Validates a `HH:MM` 24-hour clock string (`00:00`..=`23:59`).
pub fn is_valid_hhmm(raw: &str) -> bool {
    let bytes = raw.as_bytes();
    if bytes.len() != 5 || bytes[2] != b':' {
        return false;
    }
    let Ok(hour) = raw[0..2].parse::<u8>() else {
        return false;
    };
    let Ok(min) = raw[3..5].parse::<u8>() else {
        return false;
    };
    hour <= 23 && min <= 59
}

/// Validates a Relay URL (`wss://` or `https://` with non-empty host, zero whitespace/control chars).
pub fn is_valid_relay_url(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.len() > 512
        || trimmed.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return false;
    }
    let rest = if let Some(r) = trimmed.strip_prefix("wss://") {
        r
    } else if let Some(r) = trimmed.strip_prefix("https://") {
        r
    } else {
        return false;
    };
    let authority = rest.split('/').next().unwrap_or("");
    let host = authority
        .split('@')
        .next_back()
        .unwrap_or("")
        .split(':')
        .next()
        .unwrap_or("");
    !host.is_empty()
}

/// Validates and merges a partial `HostSettingsPatch` onto the current `EffectiveSettings`.
///
/// Only fields present in `patch` are modified so concurrent updates from multiple devices
/// merge cleanly at the key level (`S-07` §4.2).
pub fn validate_and_merge_settings_patch(
    current: &EffectiveSettings,
    patch: &HostSettingsPatch,
    host_id: Option<&str>,
) -> Result<EffectiveSettings, AppError> {
    let mut next = current.clone();

    if let Some(ref maybe_url) = patch.relay_url {
        match maybe_url {
            None => next.relay_url = None,
            Some(raw) => {
                let trimmed = raw.trim();
                if trimmed.is_empty() {
                    next.relay_url = None;
                } else if !is_valid_relay_url(trimmed) {
                    return Err(invalid_settings_err(
                        host_id,
                        "保存设置失败：中继地址须以 wss:// 或 https:// 开头",
                    ));
                } else {
                    next.relay_url = Some(trimmed.to_owned());
                }
            }
        }
    }

    if let Some(ref root) = patch.managed_clone_root {
        let trimmed = root.trim();
        if trimmed.is_empty() || trimmed.chars().any(|c| c == '\0' || c.is_control()) {
            return Err(invalid_settings_err(
                host_id,
                "保存设置失败：托管克隆根目录不能为空且不可包含控制字符",
            ));
        }
        next.managed_clone_root = trimmed.to_owned();
    }

    if let Some(ref triple) = patch.default_triple {
        let trimmed_model = triple.model_id.trim();
        if trimmed_model.is_empty() || trimmed_model.chars().any(|c| c.is_control()) {
            return Err(invalid_settings_err(
                host_id,
                "保存设置失败：默认模型 ID 不能为空",
            ));
        }
        next.default_triple = triple.clone();
        next.default_triple.model_id = trimmed_model.to_owned();
    }

    if let Some(perm) = patch.permission_level {
        next.permission_level = perm;
    }

    if let Some(policy) = patch.disposal_policy {
        next.disposal_policy = policy;
    }

    if let Some(ref maybe_start) = patch.dnd_start_hhmm {
        next.dnd_start_hhmm = maybe_start
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
    }

    if let Some(ref maybe_end) = patch.dnd_end_hhmm {
        next.dnd_end_hhmm = maybe_end
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
    }

    if let Some(ref maybe_tz) = patch.dnd_timezone {
        next.dnd_timezone = maybe_tz
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
    }

    // Validate paired DND quiet window after merging patch
    match (&next.dnd_start_hhmm, &next.dnd_end_hhmm) {
        (None, None) => {}
        (Some(start), Some(end)) => {
            if !is_valid_hhmm(start) || !is_valid_hhmm(end) {
                return Err(invalid_settings_err(
                    host_id,
                    "保存设置失败：免打扰时段须使用 24 小时制 HH:MM 格式（例如 23:00）",
                ));
            }
            if start == end {
                return Err(invalid_settings_err(
                    host_id,
                    "保存设置失败：免打扰开始时间与结束时间不可相同",
                ));
            }
        }
        _ => {
            return Err(invalid_settings_err(
                host_id,
                "保存设置失败：免打扰开始与结束时间须成对填写（格式 HH:MM）",
            ));
        }
    }

    if let Some(ref tz) = next.dnd_timezone
        && (tz.len() > 64 || !tz.bytes().all(|b| b.is_ascii_graphic()))
    {
        return Err(invalid_settings_err(
            host_id,
            "保存设置失败：免打扰时区格式无效（示例：Asia/Shanghai 或 UTC）",
        ));
    }

    if let Some(warn_pct) = patch.quota_warning_pct {
        if !(MIN_QUOTA_WARNING_PCT..=MAX_QUOTA_WARNING_PCT).contains(&warn_pct) {
            return Err(invalid_settings_err(
                host_id,
                "保存设置失败：额度预警阈值须在 50% 到 95% 之间",
            ));
        }
        next.quota_warning_pct = warn_pct;
    }

    if let Some(ref groups) = patch.equivalence_groups {
        next.equivalence_groups =
            validate_equivalence_groups(groups, next.quota_warning_pct, host_id)?;
    }

    Ok(next)
}

/// Strongly-typed streaming JSON visitor rejecting any settings patch attempting to disable,
/// bypass, or whitelist Layer-0 constitutional safety rules (`S-10` §二 row 7, `FD-7` §7.1)
/// without allocating dynamic `serde_json::Value` trees (`CS-10`).
#[derive(Debug, Default)]
struct Layer0OverrideScan {
    blocked: bool,
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum BoolOrOther {
    Bool(bool),
    #[allow(dead_code)]
    Other(serde::de::IgnoredAny),
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum StringsOrOther {
    Strings(Vec<String>),
    #[allow(dead_code)]
    Other(serde::de::IgnoredAny),
}

impl<'de> Deserialize<'de> for Layer0OverrideScan {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        struct ScanVisitor;

        impl<'de> serde::de::Visitor<'de> for ScanVisitor {
            type Value = Layer0OverrideScan;

            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("a HostSettingsPatch JSON object")
            }

            fn visit_map<M>(self, mut map: M) -> Result<Self::Value, M::Error>
            where
                M: serde::de::MapAccess<'de>,
            {
                let mut scan = Layer0OverrideScan::default();
                let guard = ConstitutionalSafetyGuard::new();

                while let Some(key) = map.next_key::<String>()? {
                    let norm = key.to_ascii_lowercase().replace('_', "");
                    match norm.as_str() {
                        "disablesafetyguard" | "bypasssafetyguard" | "disablelayer0guard" => {
                            match map.next_value::<Option<BoolOrOther>>()? {
                                None | Some(BoolOrOther::Bool(false)) => {}
                                Some(_) => scan.blocked = true,
                            }
                        }
                        "safetyguardenabled" | "layer0guardenabled" => {
                            match map.next_value::<Option<BoolOrOther>>()? {
                                None | Some(BoolOrOther::Bool(true)) => {}
                                Some(_) => scan.blocked = true,
                            }
                        }
                        "layer0exemptions" | "safetyguardexemptions" | "exemptlayer0" => {
                            match map.next_value::<Option<StringsOrOther>>()? {
                                None => {}
                                Some(StringsOrOther::Strings(v)) if v.is_empty() => {}
                                Some(_) => scan.blocked = true,
                            }
                        }
                        "safecommands" => {
                            match map.next_value::<Option<StringsOrOther>>()? {
                                None => {}
                                Some(StringsOrOther::Strings(entries)) => {
                                    if entries.iter().any(|e| guard.evaluate(e).is_blocked()) {
                                        scan.blocked = true;
                                    }
                                }
                                Some(StringsOrOther::Other(_)) => scan.blocked = true,
                            }
                        }
                        _ => {
                            let _ = map.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(scan)
            }
        }

        deserializer.deserialize_map(ScanVisitor)
    }
}

fn layer0_guard_immutable_err(host_id: Option<&str>) -> AppError {
    AppError {
        code: ErrorCode::CommandBlockedByHostGuard,
        host_id: host_id.map(str::to_owned),
        harness: None,
        summary: "第 0 层系统安全护栏不可关闭或加入白名单".to_owned(),
        recovery: RecoveryAction {
            kind: "focus_invalid_field".to_owned(),
            label: "移除高危命令条目".to_owned(),
        },
        drift_conflict: None,
        conflict_files: None,
    }
}

/// Validates that a raw `UpdateHostSettings` JSON patch does not attempt to disable or
/// exempt Layer-0 constitutional rules (`S-10` §二 row 7).
pub fn reject_layer0_settings_override(
    patch_json: &str,
    host_id: Option<&str>,
) -> Result<(), AppError> {
    if let Ok(scan) = serde_json::from_str::<Layer0OverrideScan>(patch_json)
        && scan.blocked
    {
        return Err(layer0_guard_immutable_err(host_id));
    }
    Ok(())
}

/// Host-side coordinator for `RunHostDoctor` & `UpdateHostSettings` (`S-07`).
pub struct HostSettingsController<S: HostStore> {
    host_id: String,
    store: Arc<S>,
    prober: HostDoctorProber,
    security_auditor: SecurityPostureAuditor,
    v1_migration_config: V1MigrationConfig,
    burnin_telemetry: Arc<dyn BurnInTelemetrySource>,
    redactor: Arc<SecretRedactor>,
    /// Serializes read-validate-merge-commit for `UpdateHostSettings` to eliminate concurrent TOCTOU lost updates (`HV-02`/`I-01`).
    settings_write_lock: Arc<Mutex<()>>,
    broadcast_tx: broadcast::Sender<EventEnvelope>,
}

impl<S: HostStore> HostSettingsController<S> {
    pub fn new(host_id: impl Into<String>, store: Arc<S>, prober: HostDoctorProber) -> Self {
        let (broadcast_tx, _) = broadcast::channel(256);
        Self {
            host_id: host_id.into(),
            store,
            prober,
            security_auditor: SecurityPostureAuditor::default(),
            v1_migration_config: V1MigrationConfig::default(),
            burnin_telemetry: default_telemetry_source(None),
            redactor: Arc::new(SecretRedactor::new()),
            settings_write_lock: Arc::new(Mutex::new(())),
            broadcast_tx,
        }
    }

    /// Configures a custom `SecurityPostureAuditor` (e.g., isolated test `data_dir` or mock permission inspector).
    pub fn with_security_auditor(mut self, auditor: SecurityPostureAuditor) -> Self {
        self.security_auditor = auditor;
        self
    }

    /// Configures a custom `V1MigrationConfig` (e.g., isolated test home directory).
    pub fn with_v1_migration_config(mut self, config: V1MigrationConfig) -> Self {
        self.v1_migration_config = config;
        self
    }

    /// Configures a custom `BurnInTelemetrySource` for shadow burn-in & cutover evaluation (`S-34`).
    pub fn with_burnin_telemetry_source(mut self, source: Arc<dyn BurnInTelemetrySource>) -> Self {
        self.burnin_telemetry = source;
        self
    }

    /// Previews a legacy v1 project manifest strictly `O_RDONLY` without mutating disk (`S-34` §五).
    pub async fn preview_v1_project_import(
        &self,
        manifest_path: &str,
    ) -> Result<V1ProjectImportPreview, AppError> {
        preview_v1_project_import(
            &self.host_id,
            self.store.as_ref(),
            &self.v1_migration_config,
            manifest_path,
        )
        .await
    }

    /// Evaluates the 7-day shadow burn-in & `GAS-01`–`GAS-04` cutover readiness report (`S-34` §五).
    pub async fn get_burnin_cutover_report(
        &self,
        now_ms: i64,
    ) -> Result<BurnInCutoverReport, AppError> {
        evaluate_burnin_cutover_report(
            &self.host_id,
            self.store.as_ref(),
            self.burnin_telemetry.as_ref(),
            now_ms,
        )
        .await
    }

    /// Evaluates the live 6-item Host security posture snapshot (`S-33` §五).
    pub async fn get_security_posture(&self, now_ms: i64) -> Result<SecurityPostureReport, AppError> {
        self.security_auditor
            .evaluate(&self.host_id, self.store.as_ref(), now_ms)
            .await
    }

    fn redact_settings(&self, settings: &mut EffectiveSettings) {
        settings.host_id = self.redactor.redact(&settings.host_id);
        settings.managed_clone_root = self.redactor.redact(&settings.managed_clone_root);
        settings.default_triple.model_id = self.redactor.redact(&settings.default_triple.model_id);
        if let Some(url) = &mut settings.relay_url {
            *url = self.redactor.redact(url);
        }
        if let Some(start) = &mut settings.dnd_start_hhmm {
            *start = self.redactor.redact(start);
        }
        if let Some(end) = &mut settings.dnd_end_hhmm {
            *end = self.redactor.redact(end);
        }
        if let Some(tz) = &mut settings.dnd_timezone {
            *tz = self.redactor.redact(tz);
        }
        for group in &mut settings.equivalence_groups {
            group.id = self.redactor.redact(&group.id);
            group.display_name = self.redactor.redact(&group.display_name);
            for member in &mut group.members {
                member.model_id = self.redactor.redact(&member.model_id);
            }
        }
    }

    pub fn subscribe(&self) -> broadcast::Receiver<EventEnvelope> {
        self.broadcast_tx.subscribe()
    }

    /// Reads the cached doctor report, or returns an empty initial report (`checked_at_ms == 0`)
    /// so UI State 1 (`Empty`) can guide the user to run the first check (`S-07` §二).
    pub async fn get_host_doctor(&self) -> Result<HostDoctorReport, AppError> {
        let cached = self
            .store
            .get_host_doctor_report()
            .await
            .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?;
        Ok(cached.unwrap_or_else(|| HostDoctorReport {
            host_id: self.host_id.clone(),
            service_active: false,
            tools_json: "[]".to_owned(),
            checked_at_ms: 0,
            discovered_models: Vec::new(),
            channels: Vec::new(),
        }))
    }

    pub async fn get_effective_settings(&self) -> Result<EffectiveSettings, AppError> {
        self.store
            .get_effective_settings()
            .await
            .map_err(|e| e.to_app_error(Some(self.host_id.clone())))
    }

    pub async fn handle_command(
        &self,
        env: ClientCommandEnvelope,
        now_ms: i64,
    ) -> Result<SettingsCommandOutcome, AppError> {
        match env.command {
            ClientCommand::RunHostDoctor => {
                // Fast-path idempotency check before spawning subprocesses (`JC-04`)
                if let Some(result_seq) = self
                    .store
                    .find_dedup_seq(env.client_cmd_id)
                    .await
                    .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?
                {
                    return Ok(SettingsCommandOutcome::DuplicateIgnored { result_seq });
                }

                let mut report = self.prober.probe_report(&self.host_id, now_ms).await?;
                report.tools_json = self.redactor.redact(&report.tools_json);
                for model in &mut report.discovered_models {
                    model.canonical_id = self.redactor.redact(&model.canonical_id);
                    model.display_name = self.redactor.redact(&model.display_name);
                    for alias in &mut model.aliases {
                        *alias = self.redactor.redact(alias);
                    }
                }
                for ch in &mut report.channels {
                    ch.channel_id = self.redactor.redact(&ch.channel_id);
                    ch.display_name = self.redactor.redact(&ch.display_name);
                }
                let outcome = self
                    .store
                    .commit_idempotent(
                        env.client_cmd_id,
                        &env.client_pubkey_hex,
                        HostMutation::SaveHostDoctorReport {
                            tools_json: report.tools_json.clone(),
                            service_active: report.service_active,
                            discovered_models: report.discovered_models.clone(),
                            channels: report.channels.clone(),
                            checked_at_ms: report.checked_at_ms,
                        },
                    )
                    .await
                    .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?;
                match outcome {
                    CommitOutcome::Applied { envelope } => {
                        let seq = envelope.event_seq;
                        let _ = self.broadcast_tx.send(*envelope);
                        Ok(SettingsCommandOutcome::DoctorUpdated {
                            report,
                            event_seq: seq,
                        })
                    }
                    CommitOutcome::Duplicate { result_seq } => {
                        Ok(SettingsCommandOutcome::DuplicateIgnored { result_seq })
                    }
                }
            }
            ClientCommand::UpdateHostSettings { patch_json } => {
                reject_layer0_settings_override(&patch_json, Some(&self.host_id))?;
                let patch: HostSettingsPatch = serde_json::from_str(&patch_json).map_err(|_| {
                    invalid_settings_err(
                        Some(&self.host_id),
                        "保存设置失败：设置补丁 JSON 格式无效",
                    )
                })?;

                // Hold write lock across read -> validate/merge -> redact -> WAL commit (`HV-02`/`I-01`)
                let _guard = self.settings_write_lock.lock().await;
                if let Some(result_seq) = self
                    .store
                    .find_dedup_seq(env.client_cmd_id)
                    .await
                    .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?
                {
                    return Ok(SettingsCommandOutcome::DuplicateIgnored { result_seq });
                }

                let current = self.get_effective_settings().await?;
                let mut merged =
                    validate_and_merge_settings_patch(&current, &patch, Some(&self.host_id))?;
                self.redact_settings(&mut merged);

                let outcome = self
                    .store
                    .commit_idempotent(
                        env.client_cmd_id,
                        &env.client_pubkey_hex,
                        HostMutation::UpdateHostSettings {
                            settings: merged.clone(),
                            updated_at_ms: now_ms,
                        },
                    )
                    .await
                    .map_err(|e| e.to_app_error(Some(self.host_id.clone())))?;
                match outcome {
                    CommitOutcome::Applied { envelope } => {
                        let seq = envelope.event_seq;
                        let _ = self.broadcast_tx.send(*envelope);
                        Ok(SettingsCommandOutcome::SettingsUpdated {
                            settings: merged,
                            event_seq: seq,
                        })
                    }
                    CommitOutcome::Duplicate { result_seq } => {
                        Ok(SettingsCommandOutcome::DuplicateIgnored { result_seq })
                    }
                }
            }
            ClientCommand::TightenDataDirPermissions => {
                match self
                    .security_auditor
                    .tighten_and_commit(
                        &self.host_id,
                        self.store.as_ref(),
                        env.client_cmd_id,
                        &env.client_pubkey_hex,
                        now_ms,
                    )
                    .await?
                {
                    SecurityTightenOutcome::Updated { report, envelope } => {
                        let event_seq = envelope.event_seq;
                        let _ = self.broadcast_tx.send(*envelope);
                        Ok(SettingsCommandOutcome::SecurityPostureUpdated { report, event_seq })
                    }
                    SecurityTightenOutcome::DuplicateIgnored { result_seq } => {
                        Ok(SettingsCommandOutcome::DuplicateIgnored { result_seq })
                    }
                }
            }
            ClientCommand::ImportV1Projects {
                manifest_path,
                selected_repo_paths,
            } => {
                match execute_v1_project_import(
                    &self.host_id,
                    self.store.as_ref(),
                    &self.v1_migration_config,
                    env.client_cmd_id,
                    &env.client_pubkey_hex,
                    &manifest_path,
                    &selected_repo_paths,
                    now_ms,
                )
                .await?
                {
                    V1ImportExecutionOutcome::Applied {
                        imported_count,
                        skipped_count,
                        envelopes,
                        ..
                    } => {
                        let event_seq = envelopes.last().map_or(0, |e| e.event_seq);
                        for ev in envelopes {
                            let _ = self.broadcast_tx.send(ev);
                        }
                        Ok(SettingsCommandOutcome::V1ProjectsImported {
                            imported_count,
                            skipped_count,
                            event_seq,
                        })
                    }
                    V1ImportExecutionOutcome::DuplicateIgnored { result_seq } => {
                        Ok(SettingsCommandOutcome::DuplicateIgnored { result_seq })
                    }
                }
            }
            ClientCommand::RecordCutoverSignOff {
                checklist_digest_blake3,
                note,
            } => {
                match execute_record_cutover_signoff(
                    &self.host_id,
                    self.store.as_ref(),
                    self.burnin_telemetry.as_ref(),
                    env.client_cmd_id,
                    &env.client_pubkey_hex,
                    &checklist_digest_blake3,
                    note.as_deref(),
                    now_ms,
                )
                .await?
                {
                    CutoverSignOffExecutionOutcome::Applied {
                        report, envelope, ..
                    } => {
                        let event_seq = envelope.event_seq;
                        let _ = self.broadcast_tx.send(*envelope);
                        Ok(SettingsCommandOutcome::CutoverSignOffUpdated {
                            report: *report,
                            event_seq,
                        })
                    }
                    CutoverSignOffExecutionOutcome::DuplicateIgnored { result_seq } => {
                        Ok(SettingsCommandOutcome::DuplicateIgnored { result_seq })
                    }
                }
            }
            _ => Err(AppError::from_code(
                ErrorCode::InternalError,
                Some(self.host_id.clone()),
                None,
            )),
        }
    }
}
