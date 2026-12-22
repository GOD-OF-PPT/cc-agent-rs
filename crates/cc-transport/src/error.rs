use cc_crypto::CryptoError;
use cc_protocol::{AppError, ErrorCode, ProtocolError};

/// Structured transport-layer failure mapped cleanly to canonical `AppError` (`CS-09`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TransportError {
    MajorMismatch {
        client_major: u8,
        client_minor: u8,
        host_major: u8,
        host_minor: u8,
    },
    MailboxQuotaExceeded,
    RelayUnreachable(String),
    OfflineCmdAlreadyConsumed,
    DeviceRevoked,
    HostOffline(String),
    Timeout(String),
    Crypto(CryptoError),
    Protocol(String),
    Io(String),
}

impl std::fmt::Display for TransportError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::MajorMismatch {
                client_major,
                client_minor,
                host_major,
                host_minor,
            } => write!(
                f,
                "protocol major mismatch: client v{client_major}.{client_minor} vs host v{host_major}.{host_minor}"
            ),
            Self::MailboxQuotaExceeded => write!(f, "sealed offline mailbox quota exceeded (8 MiB)"),
            Self::RelayUnreachable(msg) => write!(f, "relay unreachable: {msg}"),
            Self::OfflineCmdAlreadyConsumed => {
                write!(f, "offline command already consumed by host")
            }
            Self::DeviceRevoked => write!(f, "authorized client revoked by host"),
            Self::HostOffline(msg) => write!(f, "host offline: {msg}"),
            Self::Timeout(msg) => write!(f, "transport timeout: {msg}"),
            Self::Crypto(e) => write!(f, "crypto error: {e}"),
            Self::Protocol(msg) => write!(f, "protocol error: {msg}"),
            Self::Io(msg) => write!(f, "transport I/O error: {msg}"),
        }
    }
}

impl std::error::Error for TransportError {}

impl From<CryptoError> for TransportError {
    fn from(value: CryptoError) -> Self {
        Self::Crypto(value)
    }
}

impl From<ProtocolError> for TransportError {
    fn from(value: ProtocolError) -> Self {
        match value {
            ProtocolError::MajorMismatch { expected, actual } => Self::MajorMismatch {
                client_major: expected,
                client_minor: 0,
                host_major: actual,
                host_minor: 0,
            },
            other => Self::Protocol(other.to_string()),
        }
    }
}

impl TransportError {
    pub fn to_app_error(&self, host_id: Option<String>) -> AppError {
        match self {
            Self::MajorMismatch {
                client_major,
                client_minor,
                host_major,
                host_minor,
            } => AppError::protocol_major_mismatch(
                *client_major,
                *client_minor,
                *host_major,
                *host_minor,
                host_id,
            ),
            Self::MailboxQuotaExceeded => {
                AppError::from_code(ErrorCode::MailboxQuotaExceeded, host_id, None)
            }
            Self::RelayUnreachable(_) => {
                AppError::from_code(ErrorCode::RelayUnreachable, host_id, None)
            }
            Self::OfflineCmdAlreadyConsumed => {
                AppError::from_code(ErrorCode::OfflineCmdAlreadyConsumed, host_id, None)
            }
            Self::DeviceRevoked => AppError::from_code(ErrorCode::DeviceRevoked, host_id, None),
            Self::HostOffline(_) | Self::Timeout(_) | Self::Io(_) => {
                AppError::from_code(ErrorCode::PairingHostUnreachable, host_id, None)
            }
            Self::Crypto(e) => e.to_app_error(host_id),
            Self::Protocol(_) => {
                AppError::from_code(ErrorCode::FrameIntegrityFailed, host_id, None)
            }
        }
    }
}
