use crate::domain::{DriftConflictDetail, HarnessKind};
use serde::{Deserialize, Deserializer, Serialize, Serializer, de};
use ts_rs::TS;

/// Structured cross-layer error code (unique SSoT across Rust & TypeScript, CS-09).
///
/// Uses `#[inline(never)]` manual `Serialize`/`Deserialize` string-table codecs to prevent
/// 4x serde monomorphization bloat in `cc-client-wasm` (`SR-11` `< 400 KiB` gzip budget) while
/// preserving 100% identical `SCREAMING_SNAKE_CASE` wire & `ts-rs` output.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, TS)]
#[ts(export, rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ErrorCode {
    FrameIntegrityFailed,
    ProtocolMajorMismatch,
    AssetTooLarge,
    UnsupportedAssetMime,
    MentionLimitExceeded,
    ClientStorageQuotaExceeded,
    DbWriteFailed,
    DbCorrupted,
    DbMigrationFailed,
    ProjectPathAlreadyExists,
    PairingTokenExpired,
    PairingSasMismatch,
    PairingHostUnreachable,
    DeviceRevoked,
    MailboxQuotaExceeded,
    RelayUnreachable,
    OfflineCmdAlreadyConsumed,
    CommandBlockedByHostGuard,
    WorkspaceMainDirBusy,
    GitWorktreeCreateFailed,
    GitAuthFailed,
    DisposalMergeConflict,
    RollbackExternalDrift,
    HarnessAuthExpired,
    HarnessNotInstalled,
    HarnessBootTimeout,
    RateLimitExhausted,
    ExternalSessionLocked,
    TurnSendTimeout,
    TurnExecutionFailed,
    TaskAlreadyIdle,
    InvalidHostSettings,
    HostDoctorTimeout,
    ProjectPathNotGitRepo,
    ProjectCloneInvalidUrl,
    ProjectCloneFailed,
    InvalidProjectConfig,
    InvalidApprovalInputJson,
    ApprovalAlreadyResolved,
    ExternalIdeNotFound,
    PtySpawnFailed,
    RollbackCheckpointExpired,
    DisposalDeployFailed,
    HandoffArtifactFailed,
    InvalidGoalContract,
    GoalRatchetViolation,
    InvalidPlanDag,
    PlanAlreadyDecided,
    InvalidTeamTemplate,
    BuiltinTemplateImmutable,
    AgentsMdBaselineConflict,
    InvalidCronSchedule,
    CronJobNotFound,
    TaskNotTerminalForArchive,
    WorktreeDirtyProtected,
    WebauthnUnsupported,
    WebauthnVerificationFailed,
    DataDirChmodFailed,
    V1ManifestNotFound,
    V1ManifestInvalid,
    CutoverGatesIncomplete,
    WasmRuntimeUnavailable,
    DaemonIpcUnreachable,
    LearningPathOutsideWhitelist,
    DistillationAllModelsExhausted,
    OptimizerNodeInCooldown,
    OptimizerReadonlyRoleMutated,
    OptimizerGateFailed,
    InternalError,
}

const ERROR_CODE_PAIRS: &[(ErrorCode, &str)] = &[
    (ErrorCode::FrameIntegrityFailed, "FRAME_INTEGRITY_FAILED"),
    (ErrorCode::ProtocolMajorMismatch, "PROTOCOL_MAJOR_MISMATCH"),
    (ErrorCode::AssetTooLarge, "ASSET_TOO_LARGE"),
    (ErrorCode::UnsupportedAssetMime, "UNSUPPORTED_ASSET_MIME"),
    (ErrorCode::MentionLimitExceeded, "MENTION_LIMIT_EXCEEDED"),
    (ErrorCode::ClientStorageQuotaExceeded, "CLIENT_STORAGE_QUOTA_EXCEEDED"),
    (ErrorCode::DbWriteFailed, "DB_WRITE_FAILED"),
    (ErrorCode::DbCorrupted, "DB_CORRUPTED"),
    (ErrorCode::DbMigrationFailed, "DB_MIGRATION_FAILED"),
    (ErrorCode::ProjectPathAlreadyExists, "PROJECT_PATH_ALREADY_EXISTS"),
    (ErrorCode::PairingTokenExpired, "PAIRING_TOKEN_EXPIRED"),
    (ErrorCode::PairingSasMismatch, "PAIRING_SAS_MISMATCH"),
    (ErrorCode::PairingHostUnreachable, "PAIRING_HOST_UNREACHABLE"),
    (ErrorCode::DeviceRevoked, "DEVICE_REVOKED"),
    (ErrorCode::MailboxQuotaExceeded, "MAILBOX_QUOTA_EXCEEDED"),
    (ErrorCode::RelayUnreachable, "RELAY_UNREACHABLE"),
    (ErrorCode::OfflineCmdAlreadyConsumed, "OFFLINE_CMD_ALREADY_CONSUMED"),
    (ErrorCode::CommandBlockedByHostGuard, "COMMAND_BLOCKED_BY_HOST_GUARD"),
    (ErrorCode::WorkspaceMainDirBusy, "WORKSPACE_MAIN_DIR_BUSY"),
    (ErrorCode::GitWorktreeCreateFailed, "GIT_WORKTREE_CREATE_FAILED"),
    (ErrorCode::GitAuthFailed, "GIT_AUTH_FAILED"),
    (ErrorCode::DisposalMergeConflict, "DISPOSAL_MERGE_CONFLICT"),
    (ErrorCode::RollbackExternalDrift, "ROLLBACK_EXTERNAL_DRIFT"),
    (ErrorCode::HarnessAuthExpired, "HARNESS_AUTH_EXPIRED"),
    (ErrorCode::HarnessNotInstalled, "HARNESS_NOT_INSTALLED"),
    (ErrorCode::HarnessBootTimeout, "HARNESS_BOOT_TIMEOUT"),
    (ErrorCode::RateLimitExhausted, "RATE_LIMIT_EXHAUSTED"),
    (ErrorCode::ExternalSessionLocked, "EXTERNAL_SESSION_LOCKED"),
    (ErrorCode::TurnSendTimeout, "TURN_SEND_TIMEOUT"),
    (ErrorCode::TurnExecutionFailed, "TURN_EXECUTION_FAILED"),
    (ErrorCode::TaskAlreadyIdle, "TASK_ALREADY_IDLE"),
    (ErrorCode::InvalidHostSettings, "INVALID_HOST_SETTINGS"),
    (ErrorCode::HostDoctorTimeout, "HOST_DOCTOR_TIMEOUT"),
    (ErrorCode::ProjectPathNotGitRepo, "PROJECT_PATH_NOT_GIT_REPO"),
    (ErrorCode::ProjectCloneInvalidUrl, "PROJECT_CLONE_INVALID_URL"),
    (ErrorCode::ProjectCloneFailed, "PROJECT_CLONE_FAILED"),
    (ErrorCode::InvalidProjectConfig, "INVALID_PROJECT_CONFIG"),
    (ErrorCode::InvalidApprovalInputJson, "INVALID_APPROVAL_INPUT_JSON"),
    (ErrorCode::ApprovalAlreadyResolved, "APPROVAL_ALREADY_RESOLVED"),
    (ErrorCode::ExternalIdeNotFound, "EXTERNAL_IDE_NOT_FOUND"),
    (ErrorCode::PtySpawnFailed, "PTY_SPAWN_FAILED"),
    (ErrorCode::RollbackCheckpointExpired, "ROLLBACK_CHECKPOINT_EXPIRED"),
    (ErrorCode::DisposalDeployFailed, "DISPOSAL_DEPLOY_FAILED"),
    (ErrorCode::HandoffArtifactFailed, "HANDOFF_ARTIFACT_FAILED"),
    (ErrorCode::InvalidGoalContract, "INVALID_GOAL_CONTRACT"),
    (ErrorCode::GoalRatchetViolation, "GOAL_RATCHET_VIOLATION"),
    (ErrorCode::InvalidPlanDag, "INVALID_PLAN_DAG"),
    (ErrorCode::PlanAlreadyDecided, "PLAN_ALREADY_DECIDED"),
    (ErrorCode::InvalidTeamTemplate, "INVALID_TEAM_TEMPLATE"),
    (ErrorCode::BuiltinTemplateImmutable, "BUILTIN_TEMPLATE_IMMUTABLE"),
    (ErrorCode::AgentsMdBaselineConflict, "AGENTS_MD_BASELINE_CONFLICT"),
    (ErrorCode::InvalidCronSchedule, "INVALID_CRON_SCHEDULE"),
    (ErrorCode::CronJobNotFound, "CRON_JOB_NOT_FOUND"),
    (ErrorCode::TaskNotTerminalForArchive, "TASK_NOT_TERMINAL_FOR_ARCHIVE"),
    (ErrorCode::WorktreeDirtyProtected, "WORKTREE_DIRTY_PROTECTED"),
    (ErrorCode::WebauthnUnsupported, "WEBAUTHN_UNSUPPORTED"),
    (ErrorCode::WebauthnVerificationFailed, "WEBAUTHN_VERIFICATION_FAILED"),
    (ErrorCode::DataDirChmodFailed, "DATA_DIR_CHMOD_FAILED"),
    (ErrorCode::V1ManifestNotFound, "V1_MANIFEST_NOT_FOUND"),
    (ErrorCode::V1ManifestInvalid, "V1_MANIFEST_INVALID"),
    (ErrorCode::CutoverGatesIncomplete, "CUTOVER_GATES_INCOMPLETE"),
    (ErrorCode::WasmRuntimeUnavailable, "WASM_RUNTIME_UNAVAILABLE"),
    (ErrorCode::DaemonIpcUnreachable, "DAEMON_IPC_UNREACHABLE"),
    (ErrorCode::LearningPathOutsideWhitelist, "LEARNING_PATH_OUTSIDE_WHITELIST"),
    (ErrorCode::DistillationAllModelsExhausted, "DISTILLATION_ALL_MODELS_EXHAUSTED"),
    (ErrorCode::OptimizerNodeInCooldown, "OPTIMIZER_NODE_IN_COOLDOWN"),
    (ErrorCode::OptimizerReadonlyRoleMutated, "OPTIMIZER_READONLY_ROLE_MUTATED"),
    (ErrorCode::OptimizerGateFailed, "OPTIMIZER_GATE_FAILED"),
    (ErrorCode::InternalError, "INTERNAL_ERROR"),
];

impl ErrorCode {
    #[inline(never)]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::FrameIntegrityFailed => "FRAME_INTEGRITY_FAILED",
            Self::ProtocolMajorMismatch => "PROTOCOL_MAJOR_MISMATCH",
            Self::AssetTooLarge => "ASSET_TOO_LARGE",
            Self::UnsupportedAssetMime => "UNSUPPORTED_ASSET_MIME",
            Self::MentionLimitExceeded => "MENTION_LIMIT_EXCEEDED",
            Self::ClientStorageQuotaExceeded => "CLIENT_STORAGE_QUOTA_EXCEEDED",
            Self::DbWriteFailed => "DB_WRITE_FAILED",
            Self::DbCorrupted => "DB_CORRUPTED",
            Self::DbMigrationFailed => "DB_MIGRATION_FAILED",
            Self::ProjectPathAlreadyExists => "PROJECT_PATH_ALREADY_EXISTS",
            Self::PairingTokenExpired => "PAIRING_TOKEN_EXPIRED",
            Self::PairingSasMismatch => "PAIRING_SAS_MISMATCH",
            Self::PairingHostUnreachable => "PAIRING_HOST_UNREACHABLE",
            Self::DeviceRevoked => "DEVICE_REVOKED",
            Self::MailboxQuotaExceeded => "MAILBOX_QUOTA_EXCEEDED",
            Self::RelayUnreachable => "RELAY_UNREACHABLE",
            Self::OfflineCmdAlreadyConsumed => "OFFLINE_CMD_ALREADY_CONSUMED",
            Self::CommandBlockedByHostGuard => "COMMAND_BLOCKED_BY_HOST_GUARD",
            Self::WorkspaceMainDirBusy => "WORKSPACE_MAIN_DIR_BUSY",
            Self::GitWorktreeCreateFailed => "GIT_WORKTREE_CREATE_FAILED",
            Self::GitAuthFailed => "GIT_AUTH_FAILED",
            Self::DisposalMergeConflict => "DISPOSAL_MERGE_CONFLICT",
            Self::RollbackExternalDrift => "ROLLBACK_EXTERNAL_DRIFT",
            Self::HarnessAuthExpired => "HARNESS_AUTH_EXPIRED",
            Self::HarnessNotInstalled => "HARNESS_NOT_INSTALLED",
            Self::HarnessBootTimeout => "HARNESS_BOOT_TIMEOUT",
            Self::RateLimitExhausted => "RATE_LIMIT_EXHAUSTED",
            Self::ExternalSessionLocked => "EXTERNAL_SESSION_LOCKED",
            Self::TurnSendTimeout => "TURN_SEND_TIMEOUT",
            Self::TurnExecutionFailed => "TURN_EXECUTION_FAILED",
            Self::TaskAlreadyIdle => "TASK_ALREADY_IDLE",
            Self::InvalidHostSettings => "INVALID_HOST_SETTINGS",
            Self::HostDoctorTimeout => "HOST_DOCTOR_TIMEOUT",
            Self::ProjectPathNotGitRepo => "PROJECT_PATH_NOT_GIT_REPO",
            Self::ProjectCloneInvalidUrl => "PROJECT_CLONE_INVALID_URL",
            Self::ProjectCloneFailed => "PROJECT_CLONE_FAILED",
            Self::InvalidProjectConfig => "INVALID_PROJECT_CONFIG",
            Self::InvalidApprovalInputJson => "INVALID_APPROVAL_INPUT_JSON",
            Self::ApprovalAlreadyResolved => "APPROVAL_ALREADY_RESOLVED",
            Self::ExternalIdeNotFound => "EXTERNAL_IDE_NOT_FOUND",
            Self::PtySpawnFailed => "PTY_SPAWN_FAILED",
            Self::RollbackCheckpointExpired => "ROLLBACK_CHECKPOINT_EXPIRED",
            Self::DisposalDeployFailed => "DISPOSAL_DEPLOY_FAILED",
            Self::HandoffArtifactFailed => "HANDOFF_ARTIFACT_FAILED",
            Self::InvalidGoalContract => "INVALID_GOAL_CONTRACT",
            Self::GoalRatchetViolation => "GOAL_RATCHET_VIOLATION",
            Self::InvalidPlanDag => "INVALID_PLAN_DAG",
            Self::PlanAlreadyDecided => "PLAN_ALREADY_DECIDED",
            Self::InvalidTeamTemplate => "INVALID_TEAM_TEMPLATE",
            Self::BuiltinTemplateImmutable => "BUILTIN_TEMPLATE_IMMUTABLE",
            Self::AgentsMdBaselineConflict => "AGENTS_MD_BASELINE_CONFLICT",
            Self::InvalidCronSchedule => "INVALID_CRON_SCHEDULE",
            Self::CronJobNotFound => "CRON_JOB_NOT_FOUND",
            Self::TaskNotTerminalForArchive => "TASK_NOT_TERMINAL_FOR_ARCHIVE",
            Self::WorktreeDirtyProtected => "WORKTREE_DIRTY_PROTECTED",
            Self::WebauthnUnsupported => "WEBAUTHN_UNSUPPORTED",
            Self::WebauthnVerificationFailed => "WEBAUTHN_VERIFICATION_FAILED",
            Self::DataDirChmodFailed => "DATA_DIR_CHMOD_FAILED",
            Self::V1ManifestNotFound => "V1_MANIFEST_NOT_FOUND",
            Self::V1ManifestInvalid => "V1_MANIFEST_INVALID",
            Self::CutoverGatesIncomplete => "CUTOVER_GATES_INCOMPLETE",
            Self::WasmRuntimeUnavailable => "WASM_RUNTIME_UNAVAILABLE",
            Self::DaemonIpcUnreachable => "DAEMON_IPC_UNREACHABLE",
            Self::LearningPathOutsideWhitelist => "LEARNING_PATH_OUTSIDE_WHITELIST",
            Self::DistillationAllModelsExhausted => "DISTILLATION_ALL_MODELS_EXHAUSTED",
            Self::OptimizerNodeInCooldown => "OPTIMIZER_NODE_IN_COOLDOWN",
            Self::OptimizerReadonlyRoleMutated => "OPTIMIZER_READONLY_ROLE_MUTATED",
            Self::OptimizerGateFailed => "OPTIMIZER_GATE_FAILED",
            Self::InternalError => "INTERNAL_ERROR",
        }
    }

    #[inline(never)]
    pub fn parse_str(s: &str) -> Option<Self> {
        for &(code, name) in ERROR_CODE_PAIRS {
            if name == s {
                return Some(code);
            }
        }
        None
    }

    /// All canonical error code variants in stable wire order (used by round-trip tests).
    pub fn all_variants() -> &'static [(ErrorCode, &'static str)] {
        ERROR_CODE_PAIRS
    }
}

impl Serialize for ErrorCode {
    #[inline(never)]
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for ErrorCode {
    #[inline(never)]
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct ErrorCodeVisitor;
        impl de::Visitor<'_> for ErrorCodeVisitor {
            type Value = ErrorCode;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("a SCREAMING_SNAKE_CASE ErrorCode string")
            }
            fn visit_str<E: de::Error>(self, v: &str) -> Result<Self::Value, E> {
                ErrorCode::parse_str(v)
                    .ok_or_else(|| E::unknown_variant(v, &["SCREAMING_SNAKE_CASE ErrorCode"]))
            }
        }
        deserializer.deserialize_str(ErrorCodeVisitor)
    }
}

/// Deterministic one-click recovery guidance paired with every `AppError`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct RecoveryAction {
    pub kind: String,
    pub label: String,
}

/// Structured error envelope crossing Rust -> ClientBridge (`CODING_STANDARDS.md#CS-09`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct AppError {
    pub code: ErrorCode,
    #[serde(default)]
    pub host_id: Option<String>,
    #[serde(default)]
    pub harness: Option<HarnessKind>,
    pub summary: String,
    pub recovery: RecoveryAction,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub drift_conflict: Option<Box<DriftConflictDetail>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub conflict_files: Option<Box<Vec<String>>>,
}

impl AppError {
    /// Constructs an `AppError` with canonical user-facing Chinese summary & recovery action.
    pub fn from_code(
        code: ErrorCode,
        host_id: Option<String>,
        harness: Option<HarnessKind>,
    ) -> Self {
        let (summary, action_kind, action_label) = match code {
            ErrorCode::FrameIntegrityFailed => (
                "检测到加密数据包校验异常，已丢弃损坏帧",
                "reconnect_channel",
                "重新建立安全通道",
            ),
            ErrorCode::ProtocolMajorMismatch => (
                "客户端与宿主机主版本不兼容，请先升级两端",
                "open_upgrade_guide",
                "查看升级指引",
            ),
            ErrorCode::AssetTooLarge => (
                "单个附件超过 10 MiB 体积上限",
                "replace_asset",
                "压缩或更换图片",
            ),
            ErrorCode::UnsupportedAssetMime => (
                "当前仅支持 PNG、JPEG 与 WebP 格式图片附件",
                "reselect_asset",
                "重新选择图片",
            ),
            ErrorCode::MentionLimitExceeded => (
                "单条消息最多附加 10 个文件引用与 4 张图片",
                "trim_attachments",
                "精简已选附件",
            ),
            ErrorCode::ClientStorageQuotaExceeded => (
                "设备本地缓存空间不足，请清理旧缓存后重试",
                "clear_asset_cache",
                "清理离线图片缓存",
            ),
            ErrorCode::DbWriteFailed => (
                "本地数据库写入失败，请检查磁盘剩余空间",
                "retry_operation",
                "重试操作",
            ),
            ErrorCode::DbCorrupted => (
                "本地数据库完整性校验失败，请检查数据目录状态",
                "inspect_data_dir",
                "查看数据目录指引",
            ),
            ErrorCode::DbMigrationFailed => (
                "本地数据库版本较新，请升级 cc-daemon / 客户端",
                "open_upgrade_guide",
                "查看升级指引",
            ),
            ErrorCode::ProjectPathAlreadyExists => (
                "该 Git 仓库已在当前宿主机注册",
                "open_existing_project",
                "跳转至已有项目",
            ),
            ErrorCode::PairingTokenExpired => (
                "配对码已失效（超 5 分钟或输错达上限），请在宿主机重新运行 cc-daemon pair",
                "reenter_pairing_code",
                "重新输入配对码",
            ),
            ErrorCode::PairingSasMismatch => (
                "安全指纹不匹配，已终止配对以防中间人拦截",
                "restart_pairing",
                "重新扫码配对",
            ),
            ErrorCode::PairingHostUnreachable => (
                "无法联系目标宿主机，请确认 cc-daemon 正在运行且网络畅通",
                "retry_pairing_connect",
                "重试连接",
            ),
            ErrorCode::DeviceRevoked => (
                "此设备授权已被宿主机吊销，连接已断开",
                "repair_host",
                "重新配对宿主机",
            ),
            ErrorCode::MailboxQuotaExceeded => (
                "离线密文信箱已满（8 MiB），请撤回部分待发指令或等待宿主机上线",
                "manage_offline_queue",
                "管理离线队列",
            ),
            ErrorCode::RelayUnreachable => (
                "无法连接零知识中继节点，离线信箱暂不可达，同机与局域网直连不受影响",
                "reconnect_now",
                "立即重连",
            ),
            ErrorCode::OfflineCmdAlreadyConsumed => (
                "宿主机已上线接收执行该指令，无需撤回",
                "sync_latest_events",
                "同步最新状态",
            ),
            ErrorCode::CommandBlockedByHostGuard => (
                "系统安全护栏已硬拦截高危系统命令（即使在 full_auto 模式下亦不可执行）",
                "view_guard_detail",
                "查看拦截详情",
            ),
            ErrorCode::WorkspaceMainDirBusy => (
                "当前主目录已有活跃写任务，为防文件踩踏已阻断启动",
                "switch_to_worktree",
                "改为隔离 Worktree 启动",
            ),
            ErrorCode::GitWorktreeCreateFailed => (
                "无法为任务创建隔离 Worktree，请检查基线分支或磁盘空间",
                "change_base_branch",
                "更换基线分支重试",
            ),
            ErrorCode::GitAuthFailed => (
                "宿主机 Git / gh 凭据鉴权失败，请检查本机 SSH 或 gh auth status",
                "open_host_doctor",
                "打开环境体检",
            ),
            ErrorCode::DisposalMergeConflict => (
                "合并至目标分支存在冲突，已安全中止合并保持工作区干净",
                "resolve_merge_conflict",
                "派执行器自动解冲突",
            ),
            ErrorCode::RollbackExternalDrift => (
                "检测到你在外部编辑器修改了部分文件，已暂停自动覆盖",
                "choose_rollback_strategy",
                "仅回滚其余文件",
            ),
            ErrorCode::HarnessAuthExpired => (
                "当前执行器订阅登录已过期，任务已安全挂起",
                "open_host_doctor",
                "打开环境体检",
            ),
            ErrorCode::HarnessNotInstalled => (
                "宿主机未检测到目标执行器 CLI，请先完成安装",
                "open_host_doctor",
                "打开环境体检",
            ),
            ErrorCode::HarnessBootTimeout => (
                "执行器启动超时，本地工作区未受影响",
                "retry_harness_boot",
                "重试启动",
            ),
            ErrorCode::RateLimitExhausted => (
                "当前执行器订阅配额已耗尽，任务已安全挂起",
                "open_host_doctor",
                "打开环境体检",
            ),
            ErrorCode::ExternalSessionLocked => (
                "原终端仍在使用该会话，已切换为只读预览以防冲突",
                "refresh_lock_state",
                "刷新锁状态",
            ),
            ErrorCode::TurnSendTimeout => (
                "等待宿主机确认指令超时，原草稿已完整保留",
                "restore_draft",
                "恢复草稿",
            ),
            ErrorCode::TurnExecutionFailed => (
                "本轮执行异常中断，请检查网络或执行器状态后重试",
                "retry_turn",
                "重试本轮",
            ),
            ErrorCode::TaskAlreadyIdle => (
                "当前任务已处于空闲就绪态，无需重复中断",
                "sync_latest_events",
                "同步最新状态",
            ),
            ErrorCode::InvalidHostSettings => (
                "宿主机设置参数校验未通过，请检查标注字段后重试",
                "focus_invalid_field",
                "定位错误字段",
            ),
            ErrorCode::HostDoctorTimeout => (
                "宿主机环境体检超时，未影响正在运行的任务",
                "retry_host_doctor",
                "重试体检",
            ),
            ErrorCode::ProjectPathNotGitRepo => (
                "该目录尚未初始化 Git 仓库，可直接初始化后注册",
                "init_git_and_register",
                "初始化 Git 并注册",
            ),
            ErrorCode::ProjectCloneInvalidUrl => (
                "仓库地址格式无效，仅支持 https://、ssh:// 或 git@ 地址",
                "edit_clone_url",
                "修改仓库地址",
            ),
            ErrorCode::ProjectCloneFailed => (
                "克隆远程仓库失败，半成品目录已自动清理",
                "retry_clone_project",
                "重试克隆",
            ),
            ErrorCode::InvalidProjectConfig => (
                "项目路径或配置参数校验未通过，请检查标注字段后重试",
                "edit_project_config",
                "检查项目配置",
            ),
            ErrorCode::InvalidApprovalInputJson => (
                "修改后的参数格式无效，请检查语法后重试",
                "restore_approval_input",
                "还原原参数",
            ),
            ErrorCode::ApprovalAlreadyResolved => (
                "该操作已由其他设备完成裁决，已同步最新状态",
                "sync_latest_events",
                "同步最新状态",
            ),
            ErrorCode::ExternalIdeNotFound => (
                "未在本机找到已配置的外部编辑器，请检查安装状态或更换偏好",
                "open_ide_settings",
                "前往设置更换 IDE",
            ),
            ErrorCode::PtySpawnFailed => (
                "工作区终端启动失败，请确认任务目录存在或重试",
                "restart_pty",
                "重启终端",
            ),
            ErrorCode::RollbackCheckpointExpired => (
                "仅保留最近 10 轮文件快照，该轮检查点已过期",
                "view_available_checkpoints",
                "查看可用检查点",
            ),
            ErrorCode::DisposalDeployFailed => (
                "代码已合并并推送，但部署命令执行失败，请查看输出日志",
                "retry_deploy_command",
                "重试部署命令",
            ),
            ErrorCode::HandoffArtifactFailed => (
                "跨执行器交接包生成失败，已安全保持原执行器会话不变",
                "retry_handoff_switch",
                "重试切换",
            ),
            ErrorCode::InvalidGoalContract => (
                "Goal 2.0 契约参数无效或验证命令未通过安全校验，请检查标注字段",
                "focus_invalid_field",
                "定位错误字段",
            ),
            ErrorCode::GoalRatchetViolation => (
                "检测到已锁定验收项被尝试篡改，棘轮保护已拦截并维持原锁定标准",
                "view_locked_ratchet",
                "查看锁定清单",
            ),
            ErrorCode::InvalidPlanDag => (
                "提交的执行计划存在循环依赖或步骤结构无效，已要求编排者重新整理",
                "sync_latest_state",
                "同步最新状态",
            ),
            ErrorCode::PlanAlreadyDecided => (
                "该计划已由其他设备完成裁决，已同步最新状态",
                "sync_latest_state",
                "同步最新状态",
            ),
            ErrorCode::InvalidTeamTemplate => (
                "团队模板配置无效：审查者与监督者槽位必须保持只读",
                "focus_invalid_field",
                "定位错误字段",
            ),
            ErrorCode::BuiltinTemplateImmutable => (
                "内置旗舰 5 角色模板不可删除，可基于其新建自定义模板",
                "duplicate_as_new_template",
                "复制为新模板",
            ),
            ErrorCode::AgentsMdBaselineConflict => (
                "仓库根 AGENTS.md 在审批期间已被修改，已中止覆写以防丢失改动",
                "sync_latest_state",
                "同步最新状态",
            ),
            ErrorCode::InvalidCronSchedule => (
                "定时规则无效，请检查 5 段 Cron 表达式或目标执行时间",
                "focus_invalid_field",
                "定位错误字段",
            ),
            ErrorCode::CronJobNotFound => (
                "目标定时任务已不存在或已被其他设备删除",
                "refresh_cron_jobs",
                "刷新定时列表",
            ),
            ErrorCode::TaskNotTerminalForArchive => (
                "任务尚未完结，请先完成或取消后再归档与清理",
                "jump_to_task",
                "跳转任务会话",
            ),
            ErrorCode::WorktreeDirtyProtected => (
                "该 Worktree 含未合并或未推送改动，已默认保护防止代码丢失",
                "rescan_worktree_gc",
                "重新扫描",
            ),
            ErrorCode::WebauthnUnsupported => (
                "当前浏览器环境不支持本机 Face ID / 生物识别锁屏",
                "dismiss_notice",
                "关闭此提示",
            ),
            ErrorCode::WebauthnVerificationFailed => (
                "生物识别验证未通过，请重新验证以解锁工作台",
                "retry_biometric_unlock",
                "重试生物识别解锁",
            ),
            ErrorCode::DataDirChmodFailed => (
                "无法自动收紧本地数据目录权限，请在宿主机手动调整",
                "copy_remediation_command",
                "复制修正命令",
            ),
            ErrorCode::V1ManifestNotFound => (
                "未找到指定的只读 v1 清单文件，请核对路径后重试",
                "edit_manifest_path",
                "修改路径",
            ),
            ErrorCode::V1ManifestInvalid => (
                "v1 项目清单 JSON 格式无效，请检查文件内容后重试",
                "edit_manifest_path",
                "修改路径",
            ),
            ErrorCode::CutoverGatesIncomplete => (
                "尚有必选验收门禁未通过，暂不可签署正式切流",
                "view_failed_gates",
                "查看未通过项",
            ),
            ErrorCode::WasmRuntimeUnavailable => (
                "浏览器加密运行时加载失败，请刷新页面或检查静态资源完整性",
                "reload_wasm_runtime",
                "重新加载运行时",
            ),
            ErrorCode::DaemonIpcUnreachable => (
                "未连接到本机 cc-daemon 守护服务，请启动服务后重试",
                "copy_daemon_start_cmd",
                "复制启动命令",
            ),
            ErrorCode::LearningPathOutsideWhitelist => (
                "目标路径越出受控学习目录白名单，已安全拦截写入",
                "inspect_allowed_learning_paths",
                "查看允许路径",
            ),
            ErrorCode::DistillationAllModelsExhausted => (
                "自进化洗炼主备模型额度均已耗尽，待处理物料已无损保留",
                "configure_distiller_chain",
                "配置轮转备选链",
            ),
            ErrorCode::OptimizerNodeInCooldown => (
                "该功能切片当前处于退避冷却期，避免重复空转消耗额度",
                "switch_cold_optimization_node",
                "切换冷区切片",
            ),
            ErrorCode::OptimizerReadonlyRoleMutated => (
                "只读角色违反不可变契约修改了工作区，已中止本轮并回收沙箱",
                "view_gate_report",
                "查看门禁报告",
            ),
            ErrorCode::OptimizerGateFailed => (
                "沙箱补丁未通过四重验收门禁，已自动丢弃沙箱保护主分支干净",
                "view_gate_report_and_diff",
                "查看根因摘要与 Diff",
            ),
            ErrorCode::InternalError => (
                "发生内部异常，请稍后重试",
                "retry_operation",
                "重试操作",
            ),
        };

        Self {
            code,
            host_id,
            harness,
            summary: summary.to_owned(),
            recovery: RecoveryAction {
                kind: action_kind.to_owned(),
                label: action_label.to_owned(),
            },
            drift_conflict: None,
            conflict_files: None,
        }
    }

    /// Replaces the user-facing summary while keeping canonical code and recovery metadata.
    pub fn with_summary(mut self, summary: impl Into<String>) -> Self {
        self.summary = summary.into();
        self
    }

    /// Attaches structured external-drift file details for `ROLLBACK_EXTERNAL_DRIFT` (`S-16` §五).
    pub fn with_drift_conflict(mut self, detail: DriftConflictDetail) -> Self {
        self.drift_conflict = Some(Box::new(detail));
        self
    }

    /// Attaches conflicting relative file paths for `DISPOSAL_MERGE_CONFLICT` (`S-16` §五).
    pub fn with_conflict_files(mut self, files: Vec<String>) -> Self {
        self.conflict_files = if files.is_empty() {
            None
        } else {
            Some(Box::new(files))
        };
        self
    }

    /// Builds a `PROTOCOL_MAJOR_MISMATCH` error embedding concrete client & host version numbers (`S-05` §2).
    pub fn protocol_major_mismatch(
        client_major: u8,
        client_minor: u8,
        host_major: u8,
        host_minor: u8,
        host_id: Option<String>,
    ) -> Self {
        Self {
            code: ErrorCode::ProtocolMajorMismatch,
            host_id,
            harness: None,
            summary: format!(
                "客户端 (v{client_major}.{client_minor}) 与宿主机 (v{host_major}.{host_minor}) 主版本不兼容"
            ),
            recovery: RecoveryAction {
                kind: "open_upgrade_guide".to_owned(),
                label: "查看升级指引".to_owned(),
            },
            drift_conflict: None,
            conflict_files: None,
        }
    }
}

impl std::fmt::Display for AppError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "[{:?}] {}", self.code, self.summary)
    }
}

impl std::error::Error for AppError {}
