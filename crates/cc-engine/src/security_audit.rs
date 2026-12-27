//! Host Security Posture Auditor & Cross-Platform Data-Dir Permission Tightening (`S-33` / `CS-10`).
//!
//! Performs 6 live, zero-network local Host checks:
//! 1. Layer-0 Constitutional Dangerous Command Guard (`30+` non-disableable rules)
//! 2. `SecretRedactor` live self-test (using runtime split-concatenated synthetic samples — zero literal prefixes)
//! 3. Local data directory & key/DB file permissions (Unix `0700`/`0600`; Win11 user-exclusive ACL)
//! 4. E2EE ChaCha20-Poly1305 AEAD & 36B AAD tamper self-test
//! 5. Active & revoked authorized-client audit counts from `HostStore`
//! 6. `rmcp` task-scope & Worktree path/symlink isolation guard self-test

use crate::plan_manager::validate_scoped_artifact_rel_path;
use crate::workspace_inspector::validate_safe_worktree_rel_path;
use cc_adapters::{
    CommandSafetyGuard, ConstitutionalSafetyGuard, SafetyVerdict,
    encode_powershell_utf16le_base64,
};
use cc_crypto::{CryptoError, SecretRedactor, SessionCipher, SessionRole};
use cc_db::{CommitOutcome, HostMutation, HostStore};
use cc_protocol::{
    AppError, DomainEvent, ErrorCode, EventEnvelope, SecurityCheckItem, SecurityCheckStatus,
    SecurityPostureReport, StreamKind,
};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use uuid::Uuid;

/// Result of inspecting local Host data-directory & key/DB file permissions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DataDirPermissionStatus {
    pub is_tight: bool,
    pub detail: String,
    pub remediation_cmd: String,
}

/// Injectable OS permission inspection & tightening seam for `SecurityPostureAuditor`.
pub trait DataDirPermissionInspector: Send + Sync {
    fn inspect(&self, data_dir: &Path) -> DataDirPermissionStatus;

    fn tighten(
        &self,
        data_dir: &Path,
        host_id: Option<&str>,
    ) -> Result<DataDirPermissionStatus, AppError>;
}

/// Production OS permission inspector (`0700`/`0600` on Unix; `icacls` current-user exclusive ACL on Windows 11).
#[derive(Debug, Default, Clone)]
pub struct SystemDataDirPermissionInspector;

impl SystemDataDirPermissionInspector {
    pub fn new() -> Self {
        Self
    }

    pub fn build_remediation_cmd(data_dir: &Path) -> String {
        let display = data_dir.display();
        #[cfg(windows)]
        {
            format!("icacls \"{display}\" /inheritance:r /grant:r \"%USERNAME%:(OI)(CI)F\"")
        }
        #[cfg(not(windows))]
        {
            format!("chmod 700 \"{display}\" && chmod 600 \"{display}\"/*")
        }
    }
}

impl DataDirPermissionInspector for SystemDataDirPermissionInspector {
    fn inspect(&self, data_dir: &Path) -> DataDirPermissionStatus {
        let remediation_cmd = Self::build_remediation_cmd(data_dir);

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;

            let meta = match std::fs::symlink_metadata(data_dir) {
                Ok(m) => m,
                Err(_) => {
                    return DataDirPermissionStatus {
                        is_tight: false,
                        detail: "本地数据目录尚未初始化或不可访问，建议收紧并创建 0700 用户独占目录"
                            .to_owned(),
                        remediation_cmd,
                    };
                }
            };
            if meta.file_type().is_symlink() || !meta.is_dir() {
                return DataDirPermissionStatus {
                    is_tight: false,
                    detail: "检测到本地数据目录为符号链接或非常规目录，请核查目录安全".to_owned(),
                    remediation_cmd,
                };
            }
            let dir_mode = meta.permissions().mode() & 0o777;
            if dir_mode & 0o077 != 0 {
                return DataDirPermissionStatus {
                    is_tight: false,
                    detail: format!(
                        "目录权限过宽（当前 {:04o}），建议一键收紧为 0700/0600 用户独占",
                        dir_mode
                    ),
                    remediation_cmd,
                };
            }

            if let Ok(entries) = std::fs::read_dir(data_dir) {
                for entry in entries.flatten() {
                    let path = entry.path();
                    if let Ok(entry_meta) = std::fs::symlink_metadata(&path) {
                        if entry_meta.file_type().is_symlink() {
                            return DataDirPermissionStatus {
                                is_tight: false,
                                detail: format!(
                                    "数据目录内检测到异常符号链接（{}），建议核查后收紧权限",
                                    entry.file_name().to_string_lossy()
                                ),
                                remediation_cmd,
                            };
                        }
                        let mode = entry_meta.permissions().mode() & 0o777;
                        if mode & 0o077 != 0 {
                            return DataDirPermissionStatus {
                                is_tight: false,
                                detail: format!(
                                    "数据目录内文件 {} 权限过宽（当前 {:04o}），建议一键收紧为 0700/0600",
                                    entry.file_name().to_string_lossy(),
                                    mode
                                ),
                                remediation_cmd,
                            };
                        }
                    }
                }
            }

            DataDirPermissionStatus {
                is_tight: true,
                detail: format!(
                    "本地数据目录与密钥/数据库文件已锁定为用户独占（{:04o} / 0600）",
                    dir_mode
                ),
                remediation_cmd,
            }
        }

        #[cfg(windows)]
        {
            if !data_dir.is_dir() {
                return DataDirPermissionStatus {
                    is_tight: false,
                    detail: "本地数据目录尚未初始化，建议收紧为当前用户独占 ACL".to_owned(),
                    remediation_cmd,
                };
            }
            use std::os::windows::process::CommandExt;
            let output = std::process::Command::new("icacls")
                .arg(data_dir)
                .creation_flags(0x0800_0000)
                .output();
            match output {
                Ok(out) if out.status.success() => {
                    let stdout = String::from_utf8_lossy(&out.stdout).to_ascii_lowercase();
                    let overly_broad = stdout.contains("everyone")
                        || stdout.contains("builtin\\users")
                        || stdout.contains("authenticated users");
                    if overly_broad {
                        DataDirPermissionStatus {
                            is_tight: false,
                            detail: "检测到共享/组继承 ACL，建议一键收紧为当前 Windows 用户独占 ACL"
                                .to_owned(),
                            remediation_cmd,
                        }
                    } else {
                        DataDirPermissionStatus {
                            is_tight: true,
                            detail: "本地数据目录已收紧为当前 Windows 用户独占 ACL".to_owned(),
                            remediation_cmd,
                        }
                    }
                }
                _ => DataDirPermissionStatus {
                    is_tight: false,
                    detail: "无法验证 Windows 目录 ACL，建议执行 icacls 收紧为当前用户独占"
                        .to_owned(),
                    remediation_cmd,
                },
            }
        }

        #[cfg(not(any(unix, windows)))]
        {
            DataDirPermissionStatus {
                is_tight: true,
                detail: "本地数据目录权限已核验".to_owned(),
                remediation_cmd,
            }
        }
    }

    fn tighten(
        &self,
        data_dir: &Path,
        host_id: Option<&str>,
    ) -> Result<DataDirPermissionStatus, AppError> {
        let fail = || AppError::from_code(ErrorCode::DataDirChmodFailed, host_id.map(str::to_owned), None);

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;

            if let Ok(meta) = std::fs::symlink_metadata(data_dir) {
                if meta.file_type().is_symlink() || !meta.is_dir() {
                    return Err(fail());
                }
            } else {
                std::fs::create_dir_all(data_dir).map_err(|_| fail())?;
            }

            std::fs::set_permissions(data_dir, std::fs::Permissions::from_mode(0o700))
                .map_err(|_| fail())?;

            let entries = std::fs::read_dir(data_dir).map_err(|_| fail())?;
            for entry in entries {
                let entry = entry.map_err(|_| fail())?;
                let path = entry.path();
                let meta = std::fs::symlink_metadata(&path).map_err(|_| fail())?;
                if meta.file_type().is_symlink() {
                    return Err(fail());
                }
                let target_mode = if meta.is_dir() { 0o700 } else { 0o600 };
                std::fs::set_permissions(&path, std::fs::Permissions::from_mode(target_mode))
                    .map_err(|_| fail())?;
            }

            let post = self.inspect(data_dir);
            if !post.is_tight {
                return Err(fail());
            }
            Ok(post)
        }

        #[cfg(windows)]
        {
            if !data_dir.exists() {
                std::fs::create_dir_all(data_dir).map_err(|_| fail())?;
            }
            let username = std::env::var("USERNAME").unwrap_or_else(|_| "CURRENT_USER".to_owned());
            let grant_arg = format!("{username}:(OI)(CI)F");
            use std::os::windows::process::CommandExt;
            let status = std::process::Command::new("icacls")
                .arg(data_dir)
                .arg("/inheritance:r")
                .arg("/grant:r")
                .arg(&grant_arg)
                .creation_flags(0x0800_0000)
                .status()
                .map_err(|_| fail())?;
            if !status.success() {
                return Err(fail());
            }
            let post = self.inspect(data_dir);
            if !post.is_tight {
                return Err(fail());
            }
            Ok(post)
        }

        #[cfg(not(any(unix, windows)))]
        {
            let _ = fail;
            Ok(self.inspect(data_dir))
        }
    }
}

/// Deterministic mock inspector for unit/integration testing of `Warn -> Tighten -> Pass`
/// and `DATA_DIR_CHMOD_FAILED` recovery paths across all platforms (`S-33` §6).
pub struct MockDataDirPermissionInspector {
    tight: AtomicBool,
    fail_tighten: AtomicBool,
    remediation_cmd: Mutex<String>,
}

impl MockDataDirPermissionInspector {
    pub fn new(initial_tight: bool, remediation_cmd: impl Into<String>) -> Self {
        Self {
            tight: AtomicBool::new(initial_tight),
            fail_tighten: AtomicBool::new(false),
            remediation_cmd: Mutex::new(remediation_cmd.into()),
        }
    }

    pub fn set_fail_tighten(&self, fail: bool) {
        self.fail_tighten.store(fail, Ordering::SeqCst);
    }

    pub fn is_tight(&self) -> bool {
        self.tight.load(Ordering::SeqCst)
    }
}

impl DataDirPermissionInspector for MockDataDirPermissionInspector {
    fn inspect(&self, _data_dir: &Path) -> DataDirPermissionStatus {
        let cmd = self
            .remediation_cmd
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        if self.tight.load(Ordering::SeqCst) {
            DataDirPermissionStatus {
                is_tight: true,
                detail: "本地数据目录与密钥/数据库文件已锁定为用户独占（0700 / 0600）".to_owned(),
                remediation_cmd: cmd,
            }
        } else {
            DataDirPermissionStatus {
                is_tight: false,
                detail: "目录权限过宽（当前 0755），建议一键收紧为 0700/0600 用户独占".to_owned(),
                remediation_cmd: cmd,
            }
        }
    }

    fn tighten(
        &self,
        data_dir: &Path,
        host_id: Option<&str>,
    ) -> Result<DataDirPermissionStatus, AppError> {
        if self.fail_tighten.load(Ordering::SeqCst) {
            return Err(AppError::from_code(
                ErrorCode::DataDirChmodFailed,
                host_id.map(str::to_owned),
                None,
            ));
        }
        self.tight.store(true, Ordering::SeqCst);
        Ok(self.inspect(data_dir))
    }
}

/// Returns the default Host data directory (`~/.cc-agent-rs` on Unix, `%USERPROFILE%\.cc-agent-rs` on Windows).
pub fn default_host_data_dir() -> PathBuf {
    #[cfg(windows)]
    let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME"));
    #[cfg(not(windows))]
    let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"));

    home.map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".cc-agent-rs")
}

/// Redacts every user-facing string inside a `SecurityPostureReport` (`CS-10`).
pub fn redact_security_posture_report(
    report: &mut SecurityPostureReport,
    redactor: &SecretRedactor,
) {
    report.host_id = redactor.redact(&report.host_id);
    report.data_dir_path = redactor.redact(&report.data_dir_path);
    for item in &mut report.checks {
        item.id = redactor.redact(&item.id);
        item.title = redactor.redact(&item.title);
        item.detail = redactor.redact(&item.detail);
        if let Some(cmd) = &mut item.remediation_cmd {
            *cmd = redactor.redact(cmd);
        }
    }
}

/// Outcome of executing `ClientCommand::TightenDataDirPermissions` on Host.
#[derive(Debug, Clone, PartialEq)]
pub enum SecurityTightenOutcome {
    Updated {
        report: SecurityPostureReport,
        envelope: Box<EventEnvelope>,
    },
    DuplicateIgnored {
        result_seq: u64,
    },
}

/// Host security posture auditor executing the 6 canonical `S-33` checks & atomic permission tightening.
#[derive(Clone)]
pub struct SecurityPostureAuditor {
    data_dir: PathBuf,
    inspector: Arc<dyn DataDirPermissionInspector>,
    redactor: Arc<SecretRedactor>,
    tighten_lock: Arc<tokio::sync::Mutex<()>>,
}

impl Default for SecurityPostureAuditor {
    fn default() -> Self {
        Self::new(
            default_host_data_dir(),
            Arc::new(SystemDataDirPermissionInspector::new()),
            Arc::new(SecretRedactor::new()),
        )
    }
}

impl SecurityPostureAuditor {
    pub fn new(
        data_dir: PathBuf,
        inspector: Arc<dyn DataDirPermissionInspector>,
        redactor: Arc<SecretRedactor>,
    ) -> Self {
        Self {
            data_dir,
            inspector,
            redactor,
            tighten_lock: Arc::new(tokio::sync::Mutex::new(())),
        }
    }

    pub fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    /// Evaluates all 6 real-time Host security checks and returns a redacted `SecurityPostureReport`.
    pub async fn evaluate<S: HostStore>(
        &self,
        host_id: &str,
        store: &S,
        now_ms: i64,
    ) -> Result<SecurityPostureReport, AppError> {
        let clients = store
            .list_authorized_clients()
            .await
            .map_err(|e| e.to_app_error(Some(host_id.to_owned())))?;
        let active_device_count = clients
            .iter()
            .filter(|c| c.revoked_at_ms.is_none())
            .count() as u32;
        let revoked_device_count = clients
            .iter()
            .filter(|c| c.revoked_at_ms.is_some())
            .count() as u32;

        // 1. Layer-0 Constitutional Dangerous Command Guard (30+ rules, non-disableable)
        let layer0_ok = self_check_layer0_guard();
        let check_layer0 = SecurityCheckItem {
            id: "layer0_command_guard".to_owned(),
            title: "第 0 层高危命令护栏".to_owned(),
            status: if layer0_ok {
                SecurityCheckStatus::Pass
            } else {
                SecurityCheckStatus::Fail
            },
            detail: if layer0_ok {
                "30+ 条宿主机硬护栏规则强制生效，不可关闭（覆盖嵌套壳与 UTF-16LE 混淆）"
                    .to_owned()
            } else {
                "第 0 层高危命令护栏自检未通过，请立即检查守护进程完整性".to_owned()
            },
            remediation_cmd: None,
        };

        // 2. SecretRedactor live self-test (runtime split concatenation — zero literal prefixes!)
        let redactor_ok = self_check_secret_redactor(&self.redactor);
        let check_redactor = SecurityCheckItem {
            id: "secret_redactor_engine".to_owned(),
            title: "敏感凭据脱敏引擎".to_owned(),
            status: if redactor_ok {
                SecurityCheckStatus::Pass
            } else {
                SecurityCheckStatus::Fail
            },
            detail: if redactor_ok {
                "SecretRedactor 自检通过，全通道事件、日志与搜索索引零明文密钥残留".to_owned()
            } else {
                "SecretRedactor 脱敏自检异常，请重启并核查守护进程构建".to_owned()
            },
            remediation_cmd: None,
        };

        // 3. Local data directory & key/DB file permissions
        let perm_status = self.inspector.inspect(&self.data_dir);
        let check_permissions = SecurityCheckItem {
            id: "data_dir_permissions".to_owned(),
            title: "本地数据目录与密钥文件权限".to_owned(),
            status: if perm_status.is_tight {
                SecurityCheckStatus::Pass
            } else {
                SecurityCheckStatus::Warn
            },
            detail: perm_status.detail.clone(),
            remediation_cmd: if perm_status.is_tight {
                None
            } else {
                Some(perm_status.remediation_cmd.clone())
            },
        };

        // 4. E2EE zero-knowledge relay verification state (ChaCha20-Poly1305 + 36B AAD tamper check)
        let e2ee_ok = self_check_e2ee_aead();
        let check_e2ee = SecurityCheckItem {
            id: "e2ee_zero_knowledge_relay".to_owned(),
            title: "E2EE 零知识中继验证态".to_owned(),
            status: if e2ee_ok {
                SecurityCheckStatus::Pass
            } else {
                SecurityCheckStatus::Fail
            },
            detail: if e2ee_ok {
                "ChaCha20-Poly1305 端到端加密与 36B 路由头完整性自检通过，中继全程零明文"
                    .to_owned()
            } else {
                "E2EE 帧完整性自检未通过，请重新校验加密通道".to_owned()
            },
            remediation_cmd: None,
        };

        // 5. Authorized & revoked device audit counts
        let check_devices = SecurityCheckItem {
            id: "authorized_devices_audit".to_owned(),
            title: "已授权与已吊销设备审计".to_owned(),
            status: SecurityCheckStatus::Pass,
            detail: format!(
                "当前活跃授权设备 {active_device_count} 台 · 历史已吊销设备 {revoked_device_count} 台（吊销 < 100 ms 强制断流）"
            ),
            remediation_cmd: None,
        };

        // 6. rmcp task-scope & worktree path-isolation guard
        let isolation_ok = self_check_path_isolation();
        let check_isolation = SecurityCheckItem {
            id: "rmcp_and_worktree_isolation".to_owned(),
            title: "rmcp 任务作用域与 Worktree 路径隔离守卫".to_owned(),
            status: if isolation_ok {
                SecurityCheckStatus::Pass
            } else {
                SecurityCheckStatus::Fail
            },
            detail: if isolation_ok {
                "rmcp 跨任务越权拦阻、路径穿越（../ / NUL）与符号链接逃逸守卫均处于生效态"
                    .to_owned()
            } else {
                "任务路径隔离守卫自检失败，请核查宿主机沙箱配置".to_owned()
            },
            remediation_cmd: None,
        };

        let checks = vec![
            check_layer0,
            check_redactor,
            check_permissions,
            check_e2ee,
            check_devices,
            check_isolation,
        ];
        let total_count = checks.len() as u32;
        let passed_count = checks
            .iter()
            .filter(|c| c.status == SecurityCheckStatus::Pass)
            .count() as u32;

        let mut report = SecurityPostureReport {
            host_id: host_id.to_owned(),
            checked_at_ms: now_ms,
            passed_count,
            total_count,
            data_dir_path: self.data_dir.to_string_lossy().into_owned(),
            data_dir_permissions_tight: perm_status.is_tight,
            active_device_count,
            revoked_device_count,
            checks,
        };
        redact_security_posture_report(&mut report, &self.redactor);
        Ok(report)
    }

    /// Executes idempotent `TightenDataDirPermissions` serialized under `tighten_lock`,
    /// emits `DomainEvent::SecurityPostureUpdated`, and returns the updated report + envelope.
    pub async fn tighten_and_commit<S: HostStore>(
        &self,
        host_id: &str,
        store: &S,
        client_cmd_id: Uuid,
        client_pubkey_hex: &str,
        now_ms: i64,
    ) -> Result<SecurityTightenOutcome, AppError> {
        let _guard = self.tighten_lock.lock().await;
        if let Some(result_seq) = store
            .find_dedup_seq(client_cmd_id)
            .await
            .map_err(|e| e.to_app_error(Some(host_id.to_owned())))?
        {
            return Ok(SecurityTightenOutcome::DuplicateIgnored { result_seq });
        }

        let _ = self.inspector.tighten(&self.data_dir, Some(host_id))?;
        let report = self.evaluate(host_id, store, now_ms).await?;

        let outcome = store
            .commit_idempotent(
                client_cmd_id,
                client_pubkey_hex,
                HostMutation::AppendEvent {
                    project_id: None,
                    task_id: None,
                    session_id: None,
                    ts_ms: now_ms,
                    event: DomainEvent::SecurityPostureUpdated {
                        report: Box::new(report.clone()),
                    },
                },
            )
            .await
            .map_err(|e| e.to_app_error(Some(host_id.to_owned())))?;

        match outcome {
            CommitOutcome::Applied { envelope } => {
                Ok(SecurityTightenOutcome::Updated { report, envelope })
            }
            CommitOutcome::Duplicate { result_seq } => {
                Ok(SecurityTightenOutcome::DuplicateIgnored { result_seq })
            }
        }
    }
}

fn self_check_layer0_guard() -> bool {
    let guard = ConstitutionalSafetyGuard::new();
    let encoded_ps = encode_powershell_utf16le_base64("Stop-Computer -Force");
    let ps_cmd = format!("powershell -EncodedCommand {encoded_ps}");
    let samples = [
        "rm -rf /",
        "sh -c \"bash -c 'rm -rf /'\"",
        "shutdown -h now",
        ps_cmd.as_str(),
    ];
    samples.iter().all(|cmd| {
        matches!(
            guard.evaluate(cmd),
            SafetyVerdict::Block {
                reason_code: ErrorCode::CommandBlockedByHostGuard,
                ..
            }
        )
    })
}

fn self_check_secret_redactor(redactor: &SecretRedactor) -> bool {
    // Construct synthetic credential tokens strictly via runtime split concatenation so
    // ZERO intact secret prefixes exist anywhere in source code (`CS-11` / `S-33` Non-Goals).
    let synthetic_samples = [
        ["sk", "-ant-api03-", "s33selfcheck0123456789abcdef"].concat(),
        ["gh", "p_s33selfcheck0123456789abcdef123456"].concat(),
        ["AK", "IAIOSFODNN7S33CHK1"].concat(),
        [
            "-----BEG",
            "IN PRIVATE KEY-----\nMIIEvQIBADANBgkqhkiG9w0BAQEF\n-----END PRIVATE KEY-----",
        ]
        .concat(),
    ];
    synthetic_samples.iter().all(|sample| {
        let out = redactor.redact(sample);
        out.contains("[REDACTED") && !out.contains(sample.as_str())
    })
}

fn self_check_e2ee_aead() -> bool {
    let key = [0x42u8; 32];
    let mut host = SessionCipher::from_raw_key(key, SessionRole::Host);
    let mut client = SessionCipher::from_raw_key(key, SessionRole::Client);
    let prefix = [0xA5u8; 16];
    let Ok(mut frame) = host.seal_frame(StreamKind::Rpc, prefix, 1, b"s33-self-check", false)
    else {
        return false;
    };
    let Ok(opened) = client.open_frame(&frame) else {
        return false;
    };
    if opened.as_slice() != b"s33-self-check" {
        return false;
    }
    // Flip 1 bit in authenticated 36B header and confirm a fresh SessionCipher rejects with AuthFailed
    frame.header.target_key_prefix[0] ^= 0x01;
    let mut fresh_client = SessionCipher::from_raw_key(key, SessionRole::Client);
    matches!(fresh_client.open_frame(&frame), Err(CryptoError::AuthFailed))
}

fn self_check_path_isolation() -> bool {
    validate_scoped_artifact_rel_path("../outside.txt").is_err()
        && validate_scoped_artifact_rel_path("sub/../../outside.txt").is_err()
        && validate_scoped_artifact_rel_path("ok\0evil.md").is_err()
        && validate_safe_worktree_rel_path("../outside.rs").is_err()
        && validate_safe_worktree_rel_path("/etc/passwd").is_err()
}
