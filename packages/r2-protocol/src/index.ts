import {
  type Actor,
  type BudgetAccount,
  type BudgetDimension,
  type Claim,
  type ClaimStatus,
  DomainError,
  type ErrorCode,
  type ExperimentRun,
  type Hypothesis,
  type Member,
  type ObservationQuality,
  type PaperRecord,
  type Project,
  type ProjectConfig,
  type Protocol,
  type R2Event,
  type ReviewPacket,
  type ReviewState,
  type Sha256Hex,
  type SleepPlan,
  type SleepSession,
  type StopScope,
  type Task,
  type WorkerOffer,
} from '@r2/core';

export const PROTOCOL_VERSION = 1;
export const MAX_FRAME_BYTES = 4 * 1024 * 1024;

export type Command =
  | { type: 'propose_task'; task: Task }
  | { type: 'propose_hypothesis'; hypothesis: Hypothesis }
  | { type: 'propose_protocol'; protocol: Protocol }
  | { type: 'propose_claim'; claim: Claim }
  | {
      type: 'approve_task';
      task_id: string;
      expected_task_revision: number;
      expected_payload_hash: Sha256Hex;
      expires_in_secs: number;
      rationale?: string | null;
    }
  | {
      type: 'reject_task';
      task_id: string;
      expected_task_revision: number;
      rationale?: string | null;
    }
  | {
      type: 'review_packet_action';
      packet_id: string;
      expected_packet_revision: number;
      decision: ReviewState;
      rationale?: string | null;
    }
  | { type: 'configure_budget'; account: BudgetAccount }
  | { type: 'freeze_protocol'; protocol_id: string }
  | { type: 'promote_claim'; claim_id: string; new_status: ClaimStatus; rationale: string }
  | { type: 'invite_member'; member: Member }
  | { type: 'revoke_member'; member_id: string; reason: string }
  | {
      type: 'update_accepted_commit';
      new_commit: string;
      new_spec_hash?: Sha256Hex | null;
      new_policy_hash?: Sha256Hex | null;
    }
  | { type: 'propose_sleep_plan'; plan: SleepPlan }
  | { type: 'start_sleep'; plan_id: string; expected_plan_hash: Sha256Hex }
  | { type: 'stop'; scope: StopScope; reason: string }
  | { type: 'resume_dispatch'; rationale: string }
  | { type: 'register_worker'; offer: WorkerOffer }
  | { type: 'revoke_worker'; worker_id: string }
  | {
      type: 'acquire_lease';
      worker_id: string;
      task_id?: string | null;
      lease_duration_secs: number;
    }
  | {
      type: 'heartbeat';
      attempt_id: string;
      lease_id: string;
      fence_token: number;
      progress_message?: string | null;
      extend_secs?: number | null;
    }
  | {
      type: 'complete_attempt';
      attempt_id: string;
      fence_token: number;
      succeeded: boolean;
      termination_confirmed: boolean;
      terminal_reason?: string | null;
      observed_usage: Array<{
        account_id: string;
        dimension: BudgetDimension;
        amount: number;
        quality: ObservationQuality;
      }>;
      review_packet_draft?: ReviewPacket | null;
      artifacts: string[];
    };

export interface CommandEnvelope {
  schema_version: number;
  project_id: string;
  idempotency_key: string;
  expected_revision?: number | null;
  command: Command;
}

export interface CommandResponse {
  protocol_version: number;
  ok: boolean;
  error_code: ErrorCode | null;
  message: string;
  state_revision: number;
  data: Record<string, unknown>;
  emitted_events: R2Event[];
}

export function okResponse(
  stateRevision: number,
  data: Record<string, unknown> = {},
  emittedEvents: R2Event[] = [],
  message = 'ok',
): CommandResponse {
  return {
    protocol_version: PROTOCOL_VERSION,
    ok: true,
    error_code: null,
    message,
    state_revision: stateRevision,
    data,
    emitted_events: emittedEvents,
  };
}

export function errResponse(err: unknown, stateRevision: number): CommandResponse {
  const code: ErrorCode = err instanceof DomainError ? err.code : 'internal_error';
  const message = err instanceof Error ? err.message : String(err);
  return {
    protocol_version: PROTOCOL_VERSION,
    ok: false,
    error_code: code,
    message,
    state_revision: stateRevision,
    data: {},
    emitted_events: [],
  };
}

export interface ProjectSnapshot {
  protocol_version: number;
  project: Project;
  config: ProjectConfig;
  members: Member[];
  tasks: Task[];
  workers: WorkerOffer[];
  budget_accounts: BudgetAccount[];
  review_packets: ReviewPacket[];
  sleep_sessions: SleepSession[];
  hypotheses: Hypothesis[];
  protocols: Protocol[];
  experiment_runs: ExperimentRun[];
  claims: Claim[];
  papers: PaperRecord[];
  event_cursor: number;
}

export type IpcRequest =
  | { op: 'ping' }
  | { op: 'list_projects' }
  | { op: 'get_snapshot'; project_id: string }
  | { op: 'submit_command'; actor: Actor; envelope: CommandEnvelope }
  | { op: 'poll_events'; project_id: string; after_sequence: number; limit: number }
  | { op: 'shutdown' };

export type IpcResponse =
  | { kind: 'pong'; protocol_version: number }
  | { kind: 'projects'; projects: Project[] }
  | { kind: 'snapshot'; snapshot: ProjectSnapshot }
  | { kind: 'command'; response: CommandResponse }
  | { kind: 'events'; events: R2Event[]; latest_cursor: number }
  | { kind: 'error'; code: ErrorCode; message: string }
  | { kind: 'shutting_down' };

export function encodeNdjsonFrame(msg: unknown): Buffer {
  const bytes = Buffer.from(`${JSON.stringify(msg)}\n`, 'utf8');
  if (bytes.byteLength > MAX_FRAME_BYTES) {
    throw new DomainError(
      'validation_failed',
      `IPC frame size ${bytes.byteLength} exceeds max ${MAX_FRAME_BYTES} bytes`,
    );
  }
  return bytes;
}

export function decodeNdjsonFrame<T>(raw: Buffer | string): T {
  const buf = typeof raw === 'string' ? Buffer.from(raw, 'utf8') : raw;
  if (buf.byteLength > MAX_FRAME_BYTES) {
    throw new DomainError('validation_failed', `IPC frame exceeds max ${MAX_FRAME_BYTES} bytes`);
  }
  try {
    return JSON.parse(buf.toString('utf8')) as T;
  } catch (e) {
    throw new DomainError('validation_failed', `invalid NDJSON frame: ${String(e)}`);
  }
}
