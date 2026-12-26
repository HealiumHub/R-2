use async_trait::async_trait;
use r2_core::*;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;
use thiserror::Error;
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;

/// Safe-default false capabilities backed by conformance tests (§10.2).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdapterCapabilities {
    pub adapter_name: String,
    pub protocol_version: String,
    pub auth_mode: String,
    pub supports_streaming: bool,
    pub supports_structured_output: bool,
    pub supports_tool_mediation: bool,
    pub supports_usage_observation: bool,
    pub supports_bounded_unattended: bool,
    pub supports_cancel: bool,
    pub supports_resume: bool,
}

/// Provider error taxonomy from ARCHITECTURE.md §10.4.
#[derive(Debug, Error)]
pub enum AdapterError {
    #[error("authentication required: {0}")]
    AuthRequired(String),
    #[error("access denied: {0}")]
    AccessDenied(String),
    #[error("unsupported capability: {0}")]
    UnsupportedCapability(String),
    #[error("rate limited: {0}")]
    RateLimited(String),
    #[error("quota exhausted: {0}")]
    QuotaExhausted(String),
    #[error("budget unknown: {0}")]
    BudgetUnknown(String),
    #[error("provider unavailable: {0}")]
    ProviderUnavailable(String),
    #[error("invalid response: {0}")]
    InvalidResponse(String),
    #[error("context too large: {0}")]
    ContextTooLarge(String),
    #[error("tool request denied: {0}")]
    ToolRequestDenied(String),
    #[error("timed out: {0}")]
    TimedOut(String),
    #[error("cancelled: {0}")]
    Cancelled(String),
    #[error("termination unknown: {0}")]
    TerminationUnknown(String),
    #[error("protocol mismatch: {0}")]
    ProtocolMismatch(String),
    #[error("internal adapter error: {0}")]
    InternalError(String),
}

impl AdapterError {
    pub fn is_retryable(&self) -> bool {
        matches!(
            self,
            Self::RateLimited(_) | Self::ProviderUnavailable(_) | Self::TimedOut(_)
        )
    }
}

/// Request issued by harness ONLY after approval, reservation, and lease issuance (§10.2).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AuthorizedAgentRequest {
    pub attempt_id: AttemptId,
    pub task_id: TaskId,
    pub task_revision: u64,
    pub lease_id: LeaseId,
    pub fence_token: u64,
    pub role: SpecialistRole,
    pub system_policy_prompt: String,
    pub project_context: String,
    pub task_prompt: String,
    pub allowed_tools: Vec<String>,
    pub allowed_write_paths: Vec<String>,
    pub workspace_path: PathBuf,
    pub max_output_tokens: Option<u64>,
    pub deadline_utc: Timestamp,
    pub unattended: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SpecialistRole {
    Master,
    LiteratureResearcher,
    ScientificIdeator,
    Methodologist,
    Engineer,
    Experimenter,
    Analyst,
    SkepticReviewer,
    ScientificWriter,
    ManuscriptEditor,
    Reproducer,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum NormalizedAgentEvent {
    Status {
        message: String,
    },
    TextDelta {
        text: String,
    },
    ToolRequested {
        tool: String,
        args: serde_json::Value,
    },
    ToolDenied {
        tool: String,
        reason: String,
    },
    UsageObserved {
        input_tokens: Option<u64>,
        output_tokens: Option<u64>,
        cost_usd_micros: Option<UsdMicros>,
        quality: ObservationQuality,
    },
    Warning {
        message: String,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AgentResultPayload {
    pub attempt_id: AttemptId,
    pub adapter_id: AdapterId,
    pub model_id: Option<String>,
    pub summary: String,
    pub structured_findings: Vec<String>,
    pub uncertainties: Vec<String>,
    pub proposed_actions: Vec<String>,
    pub observed_input_tokens: Option<u64>,
    pub observed_output_tokens: Option<u64>,
    pub observed_cost_usd_micros: Option<UsdMicros>,
    pub usage_quality: ObservationQuality,
    pub raw_output_redacted: String,
    pub metadata: BTreeMap<String, serde_json::Value>,
}

pub struct AgentRunHandle {
    pub attempt_id: AttemptId,
    pub provider_run_id: String,
    pub events: mpsc::Receiver<NormalizedAgentEvent>,
    pub cancel_token: CancellationToken,
    pub completion: oneshot::Receiver<Result<AgentResultPayload, AdapterError>>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CancellationReceipt {
    pub provider_run_id: String,
    pub confirmed_stopped: bool,
    pub note: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ObservedRunState {
    Running,
    Completed,
    Cancelled,
    Failed,
    TerminationUnknown,
}

#[async_trait]
pub trait AgentAdapter: Send + Sync {
    fn id(&self) -> AdapterId;
    async fn probe(&self) -> Result<AdapterCapabilities, AdapterError>;
    async fn budget_status(&self) -> Result<BudgetObservation, AdapterError>;
    async fn start(&self, req: AuthorizedAgentRequest) -> Result<AgentRunHandle, AdapterError>;
    async fn cancel(&self, run: &AgentRunHandle) -> Result<CancellationReceipt, AdapterError>;
    async fn reconcile(&self, run: &AgentRunHandle) -> Result<ObservedRunState, AdapterError>;
}
