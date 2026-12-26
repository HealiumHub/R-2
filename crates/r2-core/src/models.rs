use crate::id::*;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Actor kind enforcing strict separation between human authority and service/agent identities (INV-01, INV-05).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActorKind {
    Human,
    MasterAgent,
    SpecialistAgent,
    Worker,
    Coordinator,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Actor {
    pub kind: ActorKind,
    pub id: String,
}

impl Actor {
    pub fn human(id: impl Into<String>) -> Self {
        Self {
            kind: ActorKind::Human,
            id: id.into(),
        }
    }

    pub fn master(id: impl Into<String>) -> Self {
        Self {
            kind: ActorKind::MasterAgent,
            id: id.into(),
        }
    }

    pub fn worker(id: impl Into<String>) -> Self {
        Self {
            kind: ActorKind::Worker,
            id: id.into(),
        }
    }

    pub fn coordinator() -> Self {
        Self {
            kind: ActorKind::Coordinator,
            id: "coordinator".into(),
        }
    }

    pub fn is_human(&self) -> bool {
        self.kind == ActorKind::Human
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    Lead,
    Contributor,
    DesignatedReviewer,
    SafetyOfficer,
    WorkerService,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MemberStatus {
    Active,
    Revoked,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Member {
    pub id: MemberId,
    pub project_id: ProjectId,
    pub external_identity: String,
    pub display_name: String,
    pub roles: Vec<Role>,
    pub status: MemberStatus,
    pub joined_at: Timestamp,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Project {
    pub id: ProjectId,
    pub name: String,
    pub repo_id: Option<String>,
    pub local_path: Option<String>,
    pub common_branch: String,
    pub accepted_commit: String,
    pub policy_hash: Sha256Hash,
    pub coordinator_epoch: u64,
    pub state_revision: u64,
    pub dispatch_stopped: bool,
    pub stop_reason: Option<String>,
    pub created_at: Timestamp,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpecRevision {
    pub id: SpecRevisionId,
    pub project_id: ProjectId,
    pub git_commit: String,
    pub canonical_hash: Sha256Hash,
    pub research_question: String,
    pub target_contribution: String,
    pub scope: String,
    pub success_criteria: Vec<String>,
    pub non_goals: Vec<String>,
    pub accepted_by: MemberId,
    pub accepted_at: Timestamp,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SprintPhase {
    Kickoff,
    Discovery,
    Pilot,
    MainExecution,
    Verification,
    Writing,
    FinalChecks,
    Completed,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sprint {
    pub id: SprintId,
    pub project_id: ProjectId,
    pub deadline_utc: Timestamp,
    pub submission_reserve_minutes: u64,
    pub phase: SprintPhase,
    pub revision: u64,
}

/// Task kinds from ARCHITECTURE.md §7.5.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskKind {
    LiteratureSearch,
    PaperReview,
    HypothesisProposal,
    ProtocolDesign,
    Implementation,
    Experiment,
    Verification,
    ManuscriptSection,
    Report,
}

/// Task lifecycle states from ARCHITECTURE.md §7.4.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskState {
    Draft,
    AwaitingApproval,
    Ready,
    Reserved,
    Running,
    AwaitingReview,
    Accepted,
    NeedsRevision,
    Rejected,
    Failed,
    Blocked,
    Cancelling,
    Cancelled,
    TerminationUnknown,
}

impl TaskState {
    pub fn is_terminal(self) -> bool {
        matches!(
            self,
            Self::Accepted | Self::Rejected | Self::Cancelled | Self::TerminationUnknown
        )
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskSnapshot {
    pub accepted_commit: String,
    pub spec_hash: Sha256Hash,
    pub policy_hash: Sha256Hash,
    pub protocol_id: Option<ProtocolId>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResourceRequirements {
    pub wall_seconds: u64,
    pub cpu_cores: u32,
    pub ram_bytes: u64,
    pub gpu_count: u32,
}

impl Default for ResourceRequirements {
    fn default() -> Self {
        Self {
            wall_seconds: 300,
            cpu_cores: 1,
            ram_bytes: 512 * 1024 * 1024,
            gpu_count: 0,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BudgetCeiling {
    pub api_cost_usd_micros: Option<UsdMicros>,
    pub input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
    pub cpu_seconds: Option<u64>,
    pub gpu_seconds: Option<u64>,
    pub review_minutes: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RetryPolicy {
    pub max_attempts: u32,
    pub retry_on: Vec<String>,
}

impl Default for RetryPolicy {
    fn default() -> Self {
        Self {
            max_attempts: 2,
            retry_on: vec![
                "transient_provider_error".into(),
                "transient_worker_error".into(),
            ],
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Task {
    pub id: TaskId,
    pub alias: String,
    pub project_id: ProjectId,
    pub kind: TaskKind,
    pub owner_member_id: MemberId,
    pub snapshot: TaskSnapshot,
    pub objective: String,
    pub inputs: Vec<ArtifactId>,
    pub outputs_required: Vec<String>,
    pub depends_on: Vec<TaskId>,
    pub allowed_tools: Vec<String>,
    pub allowed_write_paths: Vec<String>,
    pub allowed_data_classes: Vec<DataClass>,
    pub resources: ResourceRequirements,
    pub budget_ceiling: BudgetCeiling,
    pub retry_policy: RetryPolicy,
    pub acceptance: Vec<String>,
    pub approval_required: bool,
    pub is_discretionary: bool,
    pub state: TaskState,
    pub revision: u64,
    pub attempts_used: u32,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AttemptStatus {
    Reserved,
    Running,
    Completed,
    Failed,
    Cancelled,
    TerminationUnknown,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Attempt {
    pub id: AttemptId,
    pub task_id: TaskId,
    pub task_revision: u64,
    pub worker_id: WorkerId,
    pub adapter_id: Option<AdapterId>,
    pub lease_id: LeaseId,
    pub attempt_no: u32,
    pub fence_token: u64,
    pub status: AttemptStatus,
    pub started_at: Option<Timestamp>,
    pub ended_at: Option<Timestamp>,
    pub terminal_reason: Option<String>,
    pub process_identity: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalAction {
    ExecuteTask,
    ChangeSpec,
    SelectHypothesis,
    ApproveConfirmatoryProtocol,
    ModifyBudget,
    EnableSleep,
    PromoteClaim,
    ExportRestrictedArtifact,
    MergeOrSubmit,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalStatus {
    Active,
    Revoked,
    Expired,
    Superseded,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Approval {
    pub id: ApprovalId,
    pub project_id: ProjectId,
    pub actor_member_id: MemberId,
    pub action: ApprovalAction,
    pub target_id: String,
    pub target_revision: u64,
    pub payload_hash: Sha256Hash,
    pub scope: Vec<String>,
    pub status: ApprovalStatus,
    pub rationale: Option<String>,
    pub created_at: Timestamp,
    pub expires_at: Timestamp,
}

/// Resource dimensions from ARCHITECTURE.md §11.1.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BudgetDimension {
    ApiCostUsdMicros,
    InputTokens,
    OutputTokens,
    CpuSeconds,
    GpuSeconds,
    RamBytes,
    DiskBytes,
    WallSeconds,
    ReviewMinutes,
}

impl std::fmt::Display for BudgetDimension {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let s = match self {
            Self::ApiCostUsdMicros => "api_cost_usd_micros",
            Self::InputTokens => "input_tokens",
            Self::OutputTokens => "output_tokens",
            Self::CpuSeconds => "cpu_seconds",
            Self::GpuSeconds => "gpu_seconds",
            Self::RamBytes => "ram_bytes",
            Self::DiskBytes => "disk_bytes",
            Self::WallSeconds => "wall_seconds",
            Self::ReviewMinutes => "review_minutes",
        };
        f.write_str(s)
    }
}

/// Explicit observation quality (INV-07, §11.2): Unknown has no fabricated numeric value.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ObservationQuality {
    Exact,
    Estimated,
    Unknown,
    Stale,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BudgetObservation {
    pub dimension: BudgetDimension,
    pub remaining: Option<u64>,
    pub quality: ObservationQuality,
    pub observed_at: Timestamp,
    pub resets_at: Option<Timestamp>,
    pub provenance: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BudgetScope {
    Project,
    Member,
    ProviderAccount,
    Worker,
    SleepSession,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BudgetAccount {
    pub id: BudgetAccountId,
    pub project_id: ProjectId,
    pub owner_member_id: Option<MemberId>,
    pub scope: BudgetScope,
    pub dimension: BudgetDimension,
    /// `None` means unknown/unset limit (blocks unattended spend!).
    pub limit_amount: Option<u64>,
    pub committed_actual: u64,
    pub active_reserved: u64,
    pub unreconciled_hold: u64,
    pub quality: ObservationQuality,
    pub frozen_overrun: bool,
    pub updated_at: Timestamp,
}

impl BudgetAccount {
    pub fn available(&self) -> Option<u64> {
        let limit = self.limit_amount?;
        let used = self
            .committed_actual
            .saturating_add(self.active_reserved)
            .saturating_add(self.unreconciled_hold);
        Some(limit.saturating_sub(used))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReservationStatus {
    Active,
    Reconciled,
    Released,
    HeldUnknown,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reservation {
    pub id: ReservationId,
    pub project_id: ProjectId,
    pub attempt_id: AttemptId,
    pub account_id: BudgetAccountId,
    pub dimension: BudgetDimension,
    pub reserved_amount: u64,
    pub actual_amount: Option<u64>,
    pub status: ReservationStatus,
    pub created_at: Timestamp,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SandboxKind {
    RootlessContainer,
    VmIsolated,
    SupervisedLocal,
}

impl SandboxKind {
    pub fn is_verified_isolation(self) -> bool {
        matches!(self, Self::RootlessContainer | Self::VmIsolated)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkerState {
    Online,
    Draining,
    Offline,
    Revoked,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkerOffer {
    pub worker_id: WorkerId,
    pub project_id: ProjectId,
    pub owner_member_id: MemberId,
    pub labels: Vec<String>,
    pub cpu_cores: u32,
    pub ram_bytes: u64,
    pub gpus: u32,
    pub disk_bytes: u64,
    pub allowed_task_kinds: Vec<TaskKind>,
    pub allowed_data_classes: Vec<DataClass>,
    pub provider_adapters: Vec<String>,
    pub max_concurrent_jobs: u32,
    pub active_jobs: u32,
    pub sandbox: SandboxKind,
    pub sandbox_verified: bool,
    pub state: WorkerState,
    pub last_heartbeat: Timestamp,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LeaseState {
    Active,
    Completed,
    Expired,
    Revoked,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Lease {
    pub id: LeaseId,
    pub project_id: ProjectId,
    pub attempt_id: AttemptId,
    pub worker_id: WorkerId,
    pub coordinator_epoch: u64,
    pub fence_token: u64,
    pub scope_hash: Sha256Hash,
    pub issued_at: Timestamp,
    pub deadline_utc: Timestamp,
    pub state: LeaseState,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DataClass {
    Public,
    TeamShareable,
    RestrictedPrivate,
    LicensedInstitutional,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RightsPermission {
    Allowed,
    NeedsReview,
    Denied,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RightsDecision {
    pub classification: DataClass,
    pub local_read: RightsPermission,
    pub external_model_processing: RightsPermission,
    pub team_redistribution: RightsPermission,
    pub notes_sharing: RightsPermission,
    pub git_commit: RightsPermission,
    pub decision_by: MemberId,
    pub provenance: String,
    pub decided_at: Timestamp,
}

impl RightsDecision {
    /// Conservative default for unknown/restricted content (§14.6, INV-11).
    pub fn conservative_restricted(
        actor: MemberId,
        provenance: impl Into<String>,
        now: Timestamp,
    ) -> Self {
        Self {
            classification: DataClass::RestrictedPrivate,
            local_read: RightsPermission::Allowed,
            external_model_processing: RightsPermission::Denied,
            team_redistribution: RightsPermission::Denied,
            notes_sharing: RightsPermission::NeedsReview,
            git_commit: RightsPermission::Denied,
            decision_by: actor,
            provenance: provenance.into(),
            decided_at: now,
        }
    }

    pub fn open_public(actor: MemberId, provenance: impl Into<String>, now: Timestamp) -> Self {
        Self {
            classification: DataClass::Public,
            local_read: RightsPermission::Allowed,
            external_model_processing: RightsPermission::Allowed,
            team_redistribution: RightsPermission::Allowed,
            notes_sharing: RightsPermission::Allowed,
            git_commit: RightsPermission::Allowed,
            decision_by: actor,
            provenance: provenance.into(),
            decided_at: now,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArtifactManifest {
    pub id: ArtifactId,
    pub project_id: ProjectId,
    pub sha256: Sha256Hash,
    pub size_bytes: u64,
    pub media_type: String,
    pub producer_attempt_id: Option<AttemptId>,
    pub owner_member_id: MemberId,
    pub input_lineage: Vec<ArtifactId>,
    pub rights: RightsDecision,
    pub storage_path: String,
    pub created_at: Timestamp,
    pub tombstoned: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PacketImpact {
    Critical,
    Standard,
    Informational,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReviewState {
    Pending,
    Acknowledged,
    Approved,
    Rejected,
    ChangesRequested,
    Escalated,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewOption {
    pub id: String,
    pub label: String,
    pub cost_estimate: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewEvidenceRef {
    pub run_id: Option<String>,
    pub artifact_id: ArtifactId,
    pub location: String,
    pub relation: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewPacket {
    pub id: ReviewPacketId,
    pub project_id: ProjectId,
    pub task_id: TaskId,
    pub owner_member_id: MemberId,
    pub impact: PacketImpact,
    pub read_time_minutes_estimate: u32,
    pub objective: String,
    pub summary: Vec<String>,
    pub what_changed: String,
    pub why_it_matters: String,
    pub key_evidence: Vec<ReviewEvidenceRef>,
    pub uncertainties: Vec<String>,
    pub options: Vec<ReviewOption>,
    pub recommendation: Option<String>,
    pub required_action: String,
    pub approval_payload_hash: Option<Sha256Hash>,
    pub details_refs: Vec<ArtifactId>,
    pub state: ReviewState,
    pub revision: u64,
    pub created_at: Timestamp,
    pub reviewed_at: Option<Timestamp>,
    pub reviewed_by: Option<MemberId>,
    pub review_rationale: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SleepTaskGrant {
    pub task_id: TaskId,
    pub task_revision: u64,
    pub max_attempts: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SleepPlan {
    pub id: SleepPlanId,
    pub project_id: ProjectId,
    pub owner_member_id: MemberId,
    pub accepted_commit: String,
    pub policy_hash: Sha256Hash,
    pub expires_at_utc: Timestamp,
    pub max_wall_seconds: u64,
    pub tasks: Vec<SleepTaskGrant>,
    pub max_api_cost_usd_micros: UsdMicros,
    pub max_gpu_seconds: u64,
    pub max_total_attempts: u32,
    pub allowed_workers: Vec<WorkerId>,
    pub allowed_adapter_accounts: Vec<String>,
    pub allowed_effects: Vec<String>,
    pub forbidden_effects: Vec<String>,
    pub on_blocked_task: String,
    pub stop_on: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SleepState {
    Interactive,
    Proposed,
    Armed,
    Running,
    Paused,
    Completed,
    Stopping,
    Stopped,
    TerminationUnknown,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SleepSession {
    pub id: SleepSessionId,
    pub project_id: ProjectId,
    pub plan_id: SleepPlanId,
    pub owner_member_id: MemberId,
    pub plan_hash: Sha256Hash,
    pub approval_id: Option<ApprovalId>,
    pub state: SleepState,
    pub attempts_dispatched: u32,
    pub expires_at_utc: Timestamp,
    pub started_at: Option<Timestamp>,
    pub ended_at: Option<Timestamp>,
    pub stop_reason: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StopScope {
    Task(TaskId),
    Session(SleepSessionId),
    Project,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MorningDigest {
    pub session_id: SleepSessionId,
    pub plan_id: SleepPlanId,
    pub final_state: SleepState,
    pub completed_tasks: Vec<TaskId>,
    pub failed_tasks: Vec<TaskId>,
    pub blocked_tasks: Vec<TaskId>,
    pub cancelled_tasks: Vec<TaskId>,
    pub unknown_termination_tasks: Vec<TaskId>,
    pub spent_usd_micros: UsdMicros,
    pub has_unknown_costs: bool,
    pub pending_review_packets: Vec<ReviewPacketId>,
    pub summary_notes: Vec<String>,
    pub generated_at: Timestamp,
}

/// Durable project event envelope (§6.5).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Event {
    pub schema_version: u32,
    pub event_id: EventId,
    pub sequence: u64,
    pub project_id: ProjectId,
    pub correlation_id: String,
    pub actor: Actor,
    pub event_type: String,
    pub occurred_at: Timestamp,
    pub payload: BTreeMap<String, serde_json::Value>,
}
