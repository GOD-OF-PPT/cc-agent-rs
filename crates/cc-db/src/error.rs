use cc_protocol::{AppError, ErrorCode};

/// Structured L2 database error categories (`S-03` §2 & §5).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DbError {
    WriteFailed(String),
    Corrupted(String),
    MigrationFailed { current: i32, supported: i32 },
    ProjectPathAlreadyExists(String),
    ProjectNotFound(String),
    TaskNotFound(String),
    ApprovalNotFound(String),
    ApprovalAlreadyResolved {
        approval_id: String,
        decided_by: Option<String>,
    },
    InvalidTaskTransition(String),
    WorkspaceMainDirBusy(String),
    InvalidArgument(String),
    ActorClosed,
}

impl std::fmt::Display for DbError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::WriteFailed(msg) => write!(f, "database write failed: {msg}"),
            Self::Corrupted(msg) => write!(f, "database integrity error: {msg}"),
            Self::MigrationFailed { current, supported } => write!(
                f,
                "database schema user_version {current} is newer than supported v{supported}"
            ),
            Self::ProjectPathAlreadyExists(path) => {
                write!(f, "project repo_path already registered: {path}")
            }
            Self::ProjectNotFound(project_id) => {
                write!(f, "project not found: {project_id}")
            }
            Self::TaskNotFound(task_id) => {
                write!(f, "task not found: {task_id}")
            }
            Self::ApprovalNotFound(approval_id) => {
                write!(f, "approval not found: {approval_id}")
            }
            Self::ApprovalAlreadyResolved {
                approval_id,
                decided_by,
            } => match decided_by {
                Some(who) => write!(f, "approval {approval_id} already resolved by {who}"),
                None => write!(f, "approval {approval_id} already resolved"),
            },
            Self::InvalidTaskTransition(msg) => {
                write!(f, "invalid task transition: {msg}")
            }
            Self::WorkspaceMainDirBusy(path) => {
                write!(f, "main_dir already has an active write task: {path}")
            }
            Self::InvalidArgument(msg) => write!(f, "invalid database argument: {msg}"),
            Self::ActorClosed => write!(f, "database writer actor shut down"),
        }
    }
}

impl std::error::Error for DbError {}

impl DbError {
    /// Maps a `DbError` into the canonical structured `AppError` (`CS-09`).
    pub fn to_app_error(&self, host_id: Option<String>) -> AppError {
        let code = match self {
            Self::WriteFailed(_) | Self::ActorClosed => ErrorCode::DbWriteFailed,
            Self::Corrupted(_) => ErrorCode::DbCorrupted,
            Self::MigrationFailed { .. } => ErrorCode::DbMigrationFailed,
            Self::ProjectPathAlreadyExists(_) => ErrorCode::ProjectPathAlreadyExists,
            Self::ProjectNotFound(_) | Self::TaskNotFound(_) => ErrorCode::InvalidProjectConfig,
            Self::ApprovalNotFound(_) => ErrorCode::InternalError,
            Self::ApprovalAlreadyResolved { .. } => ErrorCode::ApprovalAlreadyResolved,
            Self::InvalidTaskTransition(_) => ErrorCode::TaskAlreadyIdle,
            Self::WorkspaceMainDirBusy(_) => ErrorCode::WorkspaceMainDirBusy,
            Self::InvalidArgument(_) => ErrorCode::InternalError,
        };
        AppError::from_code(code, host_id, None)
    }
}

pub(crate) fn map_rusqlite_error(err: rusqlite::Error) -> DbError {
    if matches!(err, rusqlite::Error::FromSqlConversionFailure(..)) {
        return DbError::Corrupted(err.to_string());
    }
    if let rusqlite::Error::SqliteFailure(code, ref detail) = err {
        if code.code == rusqlite::ErrorCode::DatabaseCorrupt
            || code.code == rusqlite::ErrorCode::NotADatabase
        {
            return DbError::Corrupted(err.to_string());
        }
        if code.code == rusqlite::ErrorCode::ConstraintViolation
            && let Some(msg) = detail
            && msg.contains("projects.repo_path")
        {
            return DbError::ProjectPathAlreadyExists(msg.clone());
        }
    }
    DbError::WriteFailed(err.to_string())
}
