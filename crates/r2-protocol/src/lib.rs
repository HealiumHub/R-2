use r2_core::*;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const PROTOCOL_VERSION: u32 = 1;
pub const MAX_FRAME_BYTES: usize = 4 * 1024 * 1024;

/// Versioned command envelope shared across local Unix-socket IPC and team HTTP API (§18.3).
/// Note: Actor identity is NEVER taken from this envelope in team mode; it is derived from
/// verified transport credentials on the server.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CommandEnvelope {
    pub schema_version: u32,
    pub project_id: ProjectId,
    pub idempotency_key: String,
    pub expected_revision: Option<u64>,
    pub command: Command,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Command {
    // --- Proposals (Human or Master/Specialist Agent) ---
    ProposeTask {
        task: Task,
    },
    ProposeHypothesis {
        hypothesis: Hypothesis,
    },
    ProposeProtocol {
        protocol: Protocol,
    },
    ProposeClaim {
        claim: Claim,
    },

    // --- Human-only governance & approvals (INV-01, INV-05) ---
    ApproveTask {
        task_id: TaskId,
        expected_task_revision: u64,
        expected_payload_hash: Sha256Hash,
        expires_in_secs: i64,
        rationale: Option<String>,
    },
    RejectTask {
        task_id: TaskId,
        expected_task_revision: u64,
        rationale: Option<String>,
    },
    ReviewPacketAction {
        packet_id: ReviewPacketId,
        expected_packet_revision: u64,
        decision: ReviewState,
        rationale: Option<String>,
    },
    ConfigureBudget {
        account: BudgetAccount,
    },
    FreezeProtocol {
        protocol_id: ProtocolId,
    },
    PromoteClaim {
        claim_id: ClaimId,
        new_status: ClaimStatus,
        rationale: String,
    },
    InviteMember {
        member: Member,
    },
    RevokeMember {
        member_id: MemberId,
        reason: String,
    },
    UpdateAcceptedCommit {
        new_commit: String,
        new_spec_hash: Option<Sha256Hash>,
        new_policy_hash: Option<Sha256Hash>,
    },

    // --- Sleep Mode & Deterministic Emergency Stop (§13) ---
    ProposeSleepPlan {
        plan: SleepPlan,
    },
    StartSleep {
        plan_id: SleepPlanId,
        expected_plan_hash: Sha256Hash,
    },
    Stop {
        scope: StopScope,
        reason: String,
    },
    ResumeDispatch {
        rationale: String,
    },

    // --- Worker & Compute Coordination (§12) ---
    RegisterWorker {
        offer: WorkerOffer,
    },
    RevokeWorker {
        worker_id: WorkerId,
    },
    AcquireLease {
        worker_id: WorkerId,
        task_id: Option<TaskId>,
        lease_duration_secs: i64,
    },
    Heartbeat {
        attempt_id: AttemptId,
        lease_id: LeaseId,
        fence_token: u64,
        progress_message: Option<String>,
        extend_secs: Option<i64>,
    },
    CompleteAttempt {
        attempt_id: AttemptId,
        fence_token: u64,
        succeeded: bool,
        termination_confirmed: bool,
        terminal_reason: Option<String>,
        observed_usage: Vec<(BudgetAccountId, BudgetDimension, u64, ObservationQuality)>,
        review_packet_draft: Option<ReviewPacket>,
        artifacts: Vec<ArtifactId>,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CommandResponse {
    pub protocol_version: u32,
    pub ok: bool,
    pub error_code: Option<ErrorCode>,
    pub message: String,
    pub state_revision: u64,
    pub data: BTreeMap<String, serde_json::Value>,
    pub emitted_events: Vec<Event>,
}

impl CommandResponse {
    pub fn success(
        state_revision: u64,
        message: impl Into<String>,
        data: BTreeMap<String, serde_json::Value>,
        emitted_events: Vec<Event>,
    ) -> Self {
        Self {
            protocol_version: PROTOCOL_VERSION,
            ok: true,
            error_code: None,
            message: message.into(),
            state_revision,
            data,
            emitted_events,
        }
    }

    pub fn err(err: &DomainError, state_revision: u64) -> Self {
        Self {
            protocol_version: PROTOCOL_VERSION,
            ok: false,
            error_code: Some(err.code()),
            message: err.to_string(),
            state_revision,
            data: BTreeMap::new(),
            emitted_events: vec![],
        }
    }
}

/// Authoritative read-model snapshot for UI reconnect and CLI status (§17.4, §18.3).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ProjectSnapshot {
    pub protocol_version: u32,
    pub project: Project,
    pub config: ProjectConfig,
    pub members: Vec<Member>,
    pub tasks: Vec<Task>,
    pub workers: Vec<WorkerOffer>,
    pub budget_accounts: Vec<BudgetAccount>,
    pub review_packets: Vec<ReviewPacket>,
    pub sleep_sessions: Vec<SleepSession>,
    pub hypotheses: Vec<Hypothesis>,
    pub protocols: Vec<Protocol>,
    pub experiment_runs: Vec<ExperimentRun>,
    pub claims: Vec<Claim>,
    pub papers: Vec<PaperRecord>,
    pub event_cursor: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum IpcRequest {
    Ping,
    GetSnapshot {
        project_id: ProjectId,
    },
    ListProjects,
    SubmitCommand {
        actor: Actor,
        envelope: Box<CommandEnvelope>,
    },
    PollEvents {
        project_id: ProjectId,
        after_sequence: u64,
        limit: usize,
    },
    Shutdown,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum IpcResponse {
    Pong {
        protocol_version: u32,
    },
    Snapshot(Box<ProjectSnapshot>),
    Projects(Vec<Project>),
    Command(CommandResponse),
    Events {
        events: Vec<Event>,
        latest_cursor: u64,
    },
    Error {
        code: ErrorCode,
        message: String,
    },
    ShuttingDown,
}

/// Encodes a message into a bounded NDJSON frame (`<= 4 MiB`, DEC-005).
pub fn encode_ndjson_frame<T: Serialize>(msg: &T) -> Result<Vec<u8>, DomainError> {
    let mut bytes =
        serde_json::to_vec(msg).map_err(|e| DomainError::Serialization(e.to_string()))?;
    if bytes.len() + 1 > MAX_FRAME_BYTES {
        return Err(DomainError::Validation(format!(
            "IPC frame size {} exceeds max {} bytes",
            bytes.len() + 1,
            MAX_FRAME_BYTES
        )));
    }
    bytes.push(b'\n');
    Ok(bytes)
}

/// Decodes a bounded NDJSON frame.
pub fn decode_ndjson_frame<T: for<'de> Deserialize<'de>>(line: &[u8]) -> Result<T, DomainError> {
    if line.len() > MAX_FRAME_BYTES {
        return Err(DomainError::Validation(format!(
            "IPC frame exceeds max {} bytes",
            MAX_FRAME_BYTES
        )));
    }
    serde_json::from_slice(line).map_err(|e| DomainError::Serialization(e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ndjson_framing_roundtrip_and_size_guard() {
        let req = IpcRequest::Ping;
        let frame = encode_ndjson_frame(&req).unwrap();
        assert!(frame.ends_with(b"\n"));
        let decoded: IpcRequest = decode_ndjson_frame(&frame).unwrap();
        assert!(matches!(decoded, IpcRequest::Ping));

        let huge = vec![b'a'; MAX_FRAME_BYTES + 10];
        assert!(decode_ndjson_frame::<IpcRequest>(&huge).is_err());
    }
}
