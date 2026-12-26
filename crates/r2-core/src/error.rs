use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Canonical error codes aligned with ARCHITECTURE.md §18.3.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    StaleRevision,
    PermissionDenied,
    ApprovalRequired,
    BudgetExceeded,
    BudgetUnknown,
    InvalidTransition,
    LeaseExpired,
    NotFound,
    Conflict,
    UnsupportedSchema,
    RetryLater,
    ValidationFailed,
    RightsDenied,
    SecurityViolation,
    IsolationRequired,
    ReviewBlocked,
    DispatchStopped,
    InternalError,
}

#[derive(Debug, Error)]
pub enum DomainError {
    #[error("validation failed: {0}")]
    Validation(String),

    #[error("invalid transition from {from} to {to}: {reason}")]
    InvalidTransition {
        from: String,
        to: String,
        reason: String,
    },

    #[error("stale revision: expected {expected}, actual {actual}")]
    StaleRevision { expected: u64, actual: u64 },

    #[error("dependency cycle detected involving task {0}")]
    DependencyCycle(String),

    #[error("missing dependency: {0}")]
    MissingDependency(String),

    #[error("permission denied: {0}")]
    PermissionDenied(String),

    #[error("approval required: {0}")]
    ApprovalRequired(String),

    #[error("budget exceeded on {dimension}: requested {requested}, available {available}")]
    BudgetExceeded {
        dimension: String,
        requested: u64,
        available: u64,
    },

    #[error("budget unknown on {dimension}: {reason}")]
    BudgetUnknown { dimension: String, reason: String },

    #[error("lease expired or fenced: {0}")]
    LeaseExpired(String),

    #[error("rights denied: {0}")]
    RightsDenied(String),

    #[error("security violation: {0}")]
    SecurityViolation(String),

    #[error("verified isolation required: {0}")]
    IsolationRequired(String),

    #[error("blocked by unreviewed cognitive debt: {0}")]
    ReviewBlocked(String),

    #[error("dispatch stopped: {0}")]
    DispatchStopped(String),

    #[error("unsupported schema version {0}")]
    UnsupportedSchema(u32),

    #[error("not found: {0}")]
    NotFound(String),

    #[error("conflict: {0}")]
    Conflict(String),

    #[error("serialization error: {0}")]
    Serialization(String),

    #[error("internal error: {0}")]
    Internal(String),
}

impl DomainError {
    pub fn code(&self) -> ErrorCode {
        match self {
            Self::Validation(_) | Self::DependencyCycle(_) | Self::MissingDependency(_) => {
                ErrorCode::ValidationFailed
            }
            Self::InvalidTransition { .. } => ErrorCode::InvalidTransition,
            Self::StaleRevision { .. } => ErrorCode::StaleRevision,
            Self::PermissionDenied(_) => ErrorCode::PermissionDenied,
            Self::ApprovalRequired(_) => ErrorCode::ApprovalRequired,
            Self::BudgetExceeded { .. } => ErrorCode::BudgetExceeded,
            Self::BudgetUnknown { .. } => ErrorCode::BudgetUnknown,
            Self::LeaseExpired(_) => ErrorCode::LeaseExpired,
            Self::RightsDenied(_) => ErrorCode::RightsDenied,
            Self::SecurityViolation(_) => ErrorCode::SecurityViolation,
            Self::IsolationRequired(_) => ErrorCode::IsolationRequired,
            Self::ReviewBlocked(_) => ErrorCode::ReviewBlocked,
            Self::DispatchStopped(_) => ErrorCode::DispatchStopped,
            Self::UnsupportedSchema(_) => ErrorCode::UnsupportedSchema,
            Self::NotFound(_) => ErrorCode::NotFound,
            Self::Conflict(_) => ErrorCode::Conflict,
            Self::Serialization(_) | Self::Internal(_) => ErrorCode::InternalError,
        }
    }
}
