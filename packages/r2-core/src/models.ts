import type { IsoTimestamp, Sha256Hex, UsdMicros } from './id.js';

export type ActorKind =
  | 'human'
  | 'master_agent'
  | 'specialist_agent'
  | 'worker'
  | 'coordinator';

export interface Actor {
  kind: ActorKind;
  id: string;
}

export const Actors = {
  human: (id: string): Actor => ({ kind: 'human', id }),
  master: (id: string): Actor => ({ kind: 'master_agent', id }),
  specialist: (id: string): Actor => ({ kind: 'specialist_agent', id }),
  worker: (id: string): Actor => ({ kind: 'worker', id }),
  coordinator: (): Actor => ({ kind: 'coordinator', id: 'coordinator' }),
};

export type Role =
  | 'lead'
  | 'contributor'
  | 'designated_reviewer'
  | 'safety_officer'
  | 'worker_service';

export type MemberStatus = 'active' | 'revoked';

export interface Member {
  id: string;
  project_id: string;
  external_identity: string;
  display_name: string;
  roles: Role[];
  status: MemberStatus;
  joined_at: IsoTimestamp;
}

export interface Project {
  id: string;
  name: string;
  repo_id: string | null;
  local_path: string | null;
  common_branch: string;
  accepted_commit: string;
  policy_hash: Sha256Hex;
  coordinator_epoch: number;
  state_revision: number;
  dispatch_stopped: boolean;
  stop_reason: string | null;
  created_at: IsoTimestamp;
}

export type TaskKind =
  | 'literature_search'
  | 'paper_review'
  | 'hypothesis_proposal'
  | 'protocol_design'
  | 'implementation'
  | 'experiment'
  | 'verification'
  | 'manuscript_section'
  | 'report';

export type TaskState =
  | 'draft'
  | 'awaiting_approval'
  | 'ready'
  | 'reserved'
  | 'running'
  | 'awaiting_review'
  | 'accepted'
  | 'needs_revision'
  | 'rejected'
  | 'failed'
  | 'blocked'
  | 'cancelling'
  | 'cancelled'
  | 'termination_unknown';

export function isTerminalTaskState(state: TaskState): boolean {
  return (
    state === 'accepted' ||
    state === 'rejected' ||
    state === 'cancelled' ||
    state === 'termination_unknown'
  );
}

export interface TaskSnapshot {
  accepted_commit: string;
  spec_hash: Sha256Hex;
  policy_hash: Sha256Hex;
  protocol_id: string | null;
}

export interface ResourceRequirements {
  wall_seconds: number;
  cpu_cores: number;
  ram_bytes: number;
  gpu_count: number;
}

export interface BudgetCeiling {
  api_cost_usd_micros?: UsdMicros | null;
  input_tokens?: number | null;
  output_tokens?: number | null;
  cpu_seconds?: number | null;
  gpu_seconds?: number | null;
  review_minutes?: number | null;
}

export interface RetryPolicy {
  max_attempts: number;
  retry_on: string[];
}

export type DataClass =
  | 'public'
  | 'team_shareable'
  | 'restricted_private'
  | 'licensed_institutional';

export interface Task {
  id: string;
  alias: string;
  project_id: string;
  kind: TaskKind;
  owner_member_id: string;
  snapshot: TaskSnapshot;
  objective: string;
  inputs: string[];
  outputs_required: string[];
  depends_on: string[];
  allowed_tools: string[];
  allowed_write_paths: string[];
  allowed_data_classes: DataClass[];
  resources: ResourceRequirements;
  budget_ceiling: BudgetCeiling;
  retry_policy: RetryPolicy;
  acceptance: string[];
  approval_required: boolean;
  is_discretionary: boolean;
  state: TaskState;
  revision: number;
  attempts_used: number;
  created_at: IsoTimestamp;
  updated_at: IsoTimestamp;
}

export type AttemptStatus =
  | 'reserved'
  | 'running'
  | 'completed'
  | 'failed'
  | 'cancelled'
  | 'termination_unknown';

export interface Attempt {
  id: string;
  task_id: string;
  task_revision: number;
  worker_id: string;
  adapter_id: string | null;
  lease_id: string;
  attempt_no: number;
  fence_token: number;
  status: AttemptStatus;
  started_at: IsoTimestamp | null;
  ended_at: IsoTimestamp | null;
  terminal_reason: string | null;
  process_identity: string | null;
}

export type ApprovalAction =
  | 'execute_task'
  | 'change_spec'
  | 'select_hypothesis'
  | 'approve_confirmatory_protocol'
  | 'modify_budget'
  | 'enable_sleep'
  | 'promote_claim'
  | 'export_restricted_artifact'
  | 'merge_or_submit';

export type ApprovalStatus = 'active' | 'revoked' | 'expired' | 'superseded';

export interface Approval {
  id: string;
  project_id: string;
  actor_member_id: string;
  action: ApprovalAction;
  target_id: string;
  target_revision: number;
  payload_hash: Sha256Hex;
  scope: string[];
  status: ApprovalStatus;
  rationale: string | null;
  created_at: IsoTimestamp;
  expires_at: IsoTimestamp;
}

export type BudgetDimension =
  | 'api_cost_usd_micros'
  | 'input_tokens'
  | 'output_tokens'
  | 'cpu_seconds'
  | 'gpu_seconds'
  | 'ram_bytes'
  | 'disk_bytes'
  | 'wall_seconds'
  | 'review_minutes';

export type ObservationQuality = 'exact' | 'estimated' | 'unknown' | 'stale';

export interface BudgetObservation {
  dimension: BudgetDimension;
  remaining: number | null;
  quality: ObservationQuality;
  observed_at: IsoTimestamp;
  resets_at: IsoTimestamp | null;
  provenance: string;
}

export type BudgetScope = 'project' | 'member' | 'provider_account' | 'worker' | 'sleep_session';

export interface BudgetAccount {
  id: string;
  project_id: string;
  owner_member_id: string | null;
  scope: BudgetScope;
  dimension: BudgetDimension;
  limit_amount: number | null;
  committed_actual: number;
  active_reserved: number;
  unreconciled_hold: number;
  quality: ObservationQuality;
  frozen_overrun: boolean;
  updated_at: IsoTimestamp;
}

export function budgetAvailable(acc: BudgetAccount): number | null {
  if (acc.limit_amount === null) return null;
  const used = acc.committed_actual + acc.active_reserved + acc.unreconciled_hold;
  return Math.max(0, acc.limit_amount - used);
}

export type ReservationStatus = 'active' | 'reconciled' | 'released' | 'held_unknown';

export interface Reservation {
  id: string;
  project_id: string;
  attempt_id: string;
  account_id: string;
  dimension: BudgetDimension;
  reserved_amount: number;
  actual_amount: number | null;
  status: ReservationStatus;
  created_at: IsoTimestamp;
}

export type SandboxKind = 'rootless_container' | 'vm_isolated' | 'supervised_local';

export function isVerifiedIsolationKind(kind: SandboxKind): boolean {
  return kind === 'rootless_container' || kind === 'vm_isolated';
}

export type WorkerState = 'online' | 'draining' | 'offline' | 'revoked';

export interface WorkerOffer {
  worker_id: string;
  project_id: string;
  owner_member_id: string;
  labels: string[];
  cpu_cores: number;
  ram_bytes: number;
  gpus: number;
  disk_bytes: number;
  allowed_task_kinds: TaskKind[];
  allowed_data_classes: DataClass[];
  provider_adapters: string[];
  max_concurrent_jobs: number;
  active_jobs: number;
  sandbox: SandboxKind;
  sandbox_verified: boolean;
  state: WorkerState;
  last_heartbeat: IsoTimestamp;
}

export type LeaseState = 'active' | 'completed' | 'expired' | 'revoked';

export interface Lease {
  id: string;
  project_id: string;
  attempt_id: string;
  worker_id: string;
  coordinator_epoch: number;
  fence_token: number;
  scope_hash: Sha256Hex;
  issued_at: IsoTimestamp;
  deadline_utc: IsoTimestamp;
  state: LeaseState;
}

export type RightsPermission = 'allowed' | 'needs_review' | 'denied';

export interface RightsDecision {
  classification: DataClass;
  local_read: RightsPermission;
  external_model_processing: RightsPermission;
  team_redistribution: RightsPermission;
  notes_sharing: RightsPermission;
  git_commit: RightsPermission;
  decision_by: string;
  provenance: string;
  decided_at: IsoTimestamp;
}

export function conservativeRestrictedRights(
  actor: string,
  provenance: string,
  now: IsoTimestamp,
): RightsDecision {
  return {
    classification: 'restricted_private',
    local_read: 'allowed',
    external_model_processing: 'denied',
    team_redistribution: 'denied',
    notes_sharing: 'needs_review',
    git_commit: 'denied',
    decision_by: actor,
    provenance,
    decided_at: now,
  };
}

export function openPublicRights(
  actor: string,
  provenance: string,
  now: IsoTimestamp,
): RightsDecision {
  return {
    classification: 'public',
    local_read: 'allowed',
    external_model_processing: 'allowed',
    team_redistribution: 'allowed',
    notes_sharing: 'allowed',
    git_commit: 'allowed',
    decision_by: actor,
    provenance,
    decided_at: now,
  };
}

export interface ArtifactManifest {
  id: string;
  project_id: string;
  sha256: Sha256Hex;
  size_bytes: number;
  media_type: string;
  producer_attempt_id: string | null;
  owner_member_id: string;
  input_lineage: string[];
  rights: RightsDecision;
  storage_path: string;
  created_at: IsoTimestamp;
  tombstoned: boolean;
}

export type PacketImpact = 'critical' | 'standard' | 'informational';

export type ReviewState =
  | 'pending'
  | 'acknowledged'
  | 'approved'
  | 'rejected'
  | 'changes_requested'
  | 'escalated';

export interface ReviewOption {
  id: string;
  label: string;
  cost_estimate: string | null;
}

export interface ReviewEvidenceRef {
  run_id: string | null;
  artifact_id: string;
  location: string;
  relation: string;
}

export interface ReviewPacket {
  id: string;
  project_id: string;
  task_id: string;
  owner_member_id: string;
  impact: PacketImpact;
  read_time_minutes_estimate: number;
  objective: string;
  summary: string[];
  what_changed: string;
  why_it_matters: string;
  key_evidence: ReviewEvidenceRef[];
  uncertainties: string[];
  options: ReviewOption[];
  recommendation: string | null;
  required_action: string;
  approval_payload_hash: Sha256Hex | null;
  details_refs: string[];
  state: ReviewState;
  revision: number;
  created_at: IsoTimestamp;
  reviewed_at: IsoTimestamp | null;
  reviewed_by: string | null;
  review_rationale: string | null;
}

export interface SleepTaskGrant {
  task_id: string;
  task_revision: number;
  max_attempts: number;
}

export interface SleepPlan {
  id: string;
  project_id: string;
  owner_member_id: string;
  accepted_commit: string;
  policy_hash: Sha256Hex;
  expires_at_utc: IsoTimestamp;
  max_wall_seconds: number;
  tasks: SleepTaskGrant[];
  max_api_cost_usd_micros: UsdMicros;
  max_gpu_seconds: number;
  max_total_attempts: number;
  allowed_workers: string[];
  allowed_adapter_accounts: string[];
  allowed_effects: string[];
  forbidden_effects: string[];
  on_blocked_task: string;
  stop_on: string[];
}

export type SleepState =
  | 'interactive'
  | 'proposed'
  | 'armed'
  | 'running'
  | 'paused'
  | 'completed'
  | 'stopping'
  | 'stopped'
  | 'termination_unknown';

export interface SleepSession {
  id: string;
  project_id: string;
  plan_id: string;
  owner_member_id: string;
  plan_hash: Sha256Hex;
  approval_id: string | null;
  state: SleepState;
  attempts_dispatched: number;
  expires_at_utc: IsoTimestamp;
  started_at: IsoTimestamp | null;
  ended_at: IsoTimestamp | null;
  stop_reason: string | null;
}

export type StopScope =
  | { scope: 'project' }
  | { scope: 'task'; task_id: string }
  | { scope: 'session'; session_id: string };

export interface MorningDigest {
  session_id: string;
  plan_id: string;
  final_state: SleepState;
  completed_tasks: string[];
  failed_tasks: string[];
  blocked_tasks: string[];
  cancelled_tasks: string[];
  unknown_termination_tasks: string[];
  spent_usd_micros: UsdMicros;
  has_unknown_costs: boolean;
  pending_review_packets: string[];
  summary_notes: string[];
  generated_at: IsoTimestamp;
}

export interface R2Event {
  schema_version: number;
  event_id: string;
  sequence: number;
  project_id: string;
  correlation_id: string;
  actor: Actor;
  event_type: string;
  occurred_at: IsoTimestamp;
  payload: Record<string, unknown>;
}
