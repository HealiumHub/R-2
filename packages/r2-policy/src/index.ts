import path from 'node:path';
import {
  type Actor,
  type Approval,
  type ApprovalAction,
  type BudgetAccount,
  canonicalSha256,
  DomainError,
  type IsoTimestamp,
  isVerifiedIsolationKind,
  type Member,
  type Project,
  type ProjectConfig,
  type ReviewPacket,
  type RightsDecision,
  type Role,
  type Sha256Hex,
  type SleepPlan,
  type Task,
  type WorkerOffer,
} from '@r2/core';

// ================= RBAC & Human-Only Authority (§4.1, INV-01, INV-05) =================

export type Operation =
  | 'init_project'
  | 'invite_or_revoke_member'
  | 'propose_task'
  | 'approve_project_wide'
  | 'approve_own_task'
  | 'verify_result'
  | 'authorize_own_resource'
  | 'start_sleep'
  | 'stop_own_scope'
  | 'stop_project_emergency'
  | 'merge_common_branch'
  | 'promote_claim'
  | 'execute_scoped_worker_task';

export function isHumanOnlyOperation(op: Operation): boolean {
  return op !== 'propose_task' && op !== 'execute_scoped_worker_task' && op !== 'stop_own_scope';
}

export function authorizeOperation(
  actor: Actor,
  member: Member | null,
  op: Operation,
  isOwnerOfTarget: boolean,
): void {
  if (isHumanOnlyOperation(op) && actor.kind !== 'human') {
    throw new DomainError(
      'permission_denied',
      `actor ${actor.kind} (${actor.id}) cannot perform human-only operation ${op} (INV-01/INV-05)`,
    );
  }
  if (op === 'execute_scoped_worker_task') {
    if (actor.kind === 'worker' || actor.kind === 'coordinator') return;
    throw new DomainError(
      'permission_denied',
      'only authenticated worker or coordinator may execute leased tasks',
    );
  }
  if (op === 'propose_task' && (actor.kind === 'master_agent' || actor.kind === 'specialist_agent')) {
    return;
  }
  if (!member) {
    throw new DomainError(
      'permission_denied',
      `verified active project membership required for actor ${actor.id}`,
    );
  }
  if (member.status !== 'active') {
    throw new DomainError('permission_denied', `member ${member.id} is revoked`);
  }
  const has = (r: Role) => member.roles.includes(r);
  let allowed = false;
  switch (op) {
    case 'init_project':
    case 'invite_or_revoke_member':
    case 'approve_project_wide':
    case 'merge_common_branch':
      allowed = has('lead');
      break;
    case 'propose_task':
    case 'verify_result':
      allowed = has('lead') || has('contributor') || has('designated_reviewer');
      break;
    case 'approve_own_task':
      allowed = has('lead') || (isOwnerOfTarget && (has('contributor') || has('designated_reviewer')));
      break;
    case 'authorize_own_resource':
    case 'start_sleep':
    case 'stop_own_scope':
      allowed =
        isOwnerOfTarget && (has('lead') || has('contributor') || has('designated_reviewer'));
      break;
    case 'stop_project_emergency':
      allowed = has('lead') || has('safety_officer');
      break;
    case 'promote_claim':
      allowed = has('lead') || has('designated_reviewer');
      break;
  }
  if (!allowed) {
    throw new DomainError(
      'permission_denied',
      `member ${member.id} with roles [${member.roles.join(',')}] is not authorized for ${op}`,
    );
  }
}

export function checkAllowedWritePath(candidateRelPath: string, allowedPrefixes: string[]): void {
  if (!candidateRelPath || path.isAbsolute(candidateRelPath)) {
    throw new DomainError('permission_denied', `absolute or empty write path forbidden: ${candidateRelPath}`);
  }
  const segments = candidateRelPath.replaceAll('\\', '/').split('/');
  if (segments.some((s) => s === '..')) {
    throw new DomainError('permission_denied', `path traversal forbidden: ${candidateRelPath}`);
  }
  const normalized = path.posix.normalize(candidateRelPath.replaceAll('\\', '/'));
  if (normalized.startsWith('..') || path.posix.isAbsolute(normalized)) {
    throw new DomainError('permission_denied', `path traversal forbidden: ${candidateRelPath}`);
  }
  const ok = allowedPrefixes.some((p) => {
    const clean = p.replace(/^\/+|\/+$/g, '');
    return normalized === clean || normalized.startsWith(`${clean}/`);
  });
  if (!ok) {
    throw new DomainError(
      'permission_denied',
      `path '${normalized}' outside allowed_write_paths [${allowedPrefixes.join(', ')}]`,
    );
  }
}

export function checkCapabilityScope(requested: string, granted: string[]): void {
  if (!granted.includes(requested)) {
    throw new DomainError(
      'permission_denied',
      `capability scope '${requested}' denied by default-deny policy`,
    );
  }
}

// ================= RightsGate (§14.6, INV-11) =================

export type RightsBoundary =
  | 'local_read'
  | 'external_model_processing'
  | 'team_redistribution'
  | 'notes_sharing'
  | 'git_commit'
  | 'reproduction_export';

export function checkRightsGate(decision: RightsDecision, boundary: RightsBoundary): void {
  const perm =
    boundary === 'local_read'
      ? decision.local_read
      : boundary === 'external_model_processing'
        ? decision.external_model_processing
        : boundary === 'team_redistribution' || boundary === 'reproduction_export'
          ? decision.team_redistribution
          : boundary === 'notes_sharing'
            ? decision.notes_sharing
            : decision.git_commit;

  if (perm === 'allowed') return;
  throw new DomainError(
    'rights_denied',
    `boundary ${boundary} ${perm} by rights policy (classification=${decision.classification}, provenance=${decision.provenance})`,
  );
}

// ================= Secret & Canary Scanner (FR-24, NFR-03, §10.5) =================

const SECRET_PATTERNS: Array<{ kind: string; re: RegExp }> = [
  { kind: 'openai_api_key', re: /sk-[A-Za-z0-9_-]{20,}/g },
  { kind: 'anthropic_api_key', re: /sk-ant-[A-Za-z0-9_-]{20,}/g },
  { kind: 'google_api_key', re: /AIza[0-9A-Za-z_-]{35}/g },
  { kind: 'github_pat', re: /(ghp|gho|ghu|ghs|ghr)_[A-Za-z0-9]{20,}/g },
  { kind: 'aws_access_key', re: /AKIA[0-9A-Z]{16}/g },
  { kind: 'private_key_pem', re: /-----BEGIN (RSA |EC |OPENSSH )?PRIVATE KEY-----/g },
  { kind: 'bearer_token', re: /authorization:\s*bearer\s+[A-Za-z0-9._-]{16,}/gi },
];

export class SecretScanner {
  constructor(private readonly canaries: string[] = []) {}

  scan(input: string): string[] {
    const found: string[] = [];
    for (const c of this.canaries) {
      if (c && input.includes(c)) found.push('canary_secret');
    }
    for (const { kind, re } of SECRET_PATTERNS) {
      re.lastIndex = 0;
      if (re.test(input)) found.push(kind);
    }
    return found;
  }

  assertClean(input: string, context: string): void {
    const found = this.scan(input);
    if (found.length > 0) {
      throw new DomainError(
        'security_violation',
        `secret/canary material detected in ${context}: [${found.join(', ')}] (FR-24/NFR-03)`,
      );
    }
  }

  redact(input: string): string {
    let out = input;
    for (const c of this.canaries) {
      if (c) out = out.replaceAll(c, '[REDACTED_CANARY]');
    }
    for (const { kind, re } of SECRET_PATTERNS) {
      re.lastIndex = 0;
      out = out.replace(re, `[REDACTED_${kind.toUpperCase()}]`);
    }
    return out;
  }
}

// ================= Canonical Approval Hashing & Verification (INV-12) =================

export function taskApprovalPayloadHash(task: Task): Sha256Hex {
  return canonicalSha256({
    schema_version: 1,
    action: 'execute_task',
    project_id: task.project_id,
    task_id: task.id,
    task_revision: task.revision,
    snapshot: task.snapshot,
    objective: task.objective,
    allowed_tools: task.allowed_tools,
    allowed_write_paths: task.allowed_write_paths,
    allowed_data_classes: task.allowed_data_classes,
    resources: task.resources,
    budget_ceiling: task.budget_ceiling,
  });
}

export function sleepPlanHash(plan: SleepPlan): Sha256Hex {
  return canonicalSha256(plan);
}

export function verifyApproval(
  approval: Approval,
  expectedAction: ApprovalAction,
  expectedTargetId: string,
  expectedTargetRevision: number,
  expectedPayloadHash: Sha256Hex,
  nowIso: IsoTimestamp,
): void {
  if (approval.status !== 'active') {
    throw new DomainError('approval_required', `approval ${approval.id} is ${approval.status}`);
  }
  if (Date.parse(approval.expires_at) <= Date.parse(nowIso)) {
    throw new DomainError('approval_required', `approval ${approval.id} expired at ${approval.expires_at}`);
  }
  if (approval.action !== expectedAction) {
    throw new DomainError('approval_required', `approval action mismatch`);
  }
  if (approval.target_id !== expectedTargetId) {
    throw new DomainError('approval_required', `approval target mismatch`);
  }
  if (approval.target_revision !== expectedTargetRevision) {
    throw new DomainError(
      'stale_revision',
      `approval bound to rev ${approval.target_revision}, current is ${expectedTargetRevision}`,
    );
  }
  if (approval.payload_hash !== expectedPayloadHash) {
    throw new DomainError(
      'approval_required',
      'material task/plan inputs changed since approval; re-approval required (INV-12)',
    );
  }
}

// ================= Cognitive Debt & Review Backpressure (§9.1, FR-08) =================

export interface CognitiveDebtSummary {
  member_id: string;
  pending_critical: number;
  pending_standard: number;
  blocks_new_discretionary: boolean;
  reason: string | null;
}

export function evaluateCognitiveDebt(
  memberId: string,
  packets: ReviewPacket[],
  policy: ProjectConfig['policy'],
): CognitiveDebtSummary {
  let pendingCritical = 0;
  let pendingStandard = 0;
  for (const p of packets) {
    if (p.owner_member_id !== memberId || p.state !== 'pending') continue;
    if (p.impact === 'critical') pendingCritical += 1;
    else if (p.impact === 'standard') pendingStandard += 1;
  }
  const critHit = pendingCritical >= policy.max_unreviewed_critical_packets_per_member;
  const stdHit = pendingStandard >= policy.max_unreviewed_standard_packets_per_member;
  const reason = critHit
    ? `${pendingCritical} unreviewed critical packet(s) >= limit ${policy.max_unreviewed_critical_packets_per_member}`
    : stdHit
      ? `${pendingStandard} unreviewed standard packet(s) >= limit ${policy.max_unreviewed_standard_packets_per_member}`
      : null;
  return {
    member_id: memberId,
    pending_critical: pendingCritical,
    pending_standard: pendingStandard,
    blocks_new_discretionary: critHit || stdHit,
    reason,
  };
}

export function enforceReviewBackpressure(
  task: Task,
  packets: ReviewPacket[],
  policy: ProjectConfig['policy'],
): void {
  if (!task.is_discretionary) return;
  const debt = evaluateCognitiveDebt(task.owner_member_id, packets, policy);
  if (debt.blocks_new_discretionary) {
    throw new DomainError('review_blocked', debt.reason ?? 'cognitive debt threshold exceeded');
  }
}

// ================= Sleep Plan Validator (§13.2, ADR-011, ADR-017) =================

const ALWAYS_FORBIDDEN_SLEEP_EFFECTS = new Set([
  'modify_hypothesis_or_protocol',
  'change_limits_or_permissions',
  'push_main_or_merge',
  'purchase_compute',
  'retrieve_new_restricted_content',
  'external_submission',
]);

export function validateSleepPlan(
  plan: SleepPlan,
  project: Project,
  config: ProjectConfig,
  tasks: Task[],
  workers: WorkerOffer[],
  budgetAccounts: BudgetAccount[],
  nowIso: IsoTimestamp,
): void {
  if (project.dispatch_stopped) {
    throw new DomainError('dispatch_stopped', 'project emergency stop is active');
  }
  if (plan.tasks.length === 0) {
    throw new DomainError('validation_failed', 'sleep plan MUST list at least one explicit task (§13.2)');
  }
  if (Date.parse(plan.expires_at_utc) <= Date.parse(nowIso)) {
    throw new DomainError('validation_failed', 'sleep plan expires_at_utc must be in the future');
  }
  if (plan.max_wall_seconds <= 0 || plan.max_total_attempts <= 0) {
    throw new DomainError('validation_failed', 'sleep plan wall and attempt caps must be > 0');
  }
  if (plan.accepted_commit !== project.accepted_commit) {
    throw new DomainError('stale_revision', 'sleep plan accepted_commit is stale');
  }
  if (plan.policy_hash !== project.policy_hash) {
    throw new DomainError('approval_required', 'sleep plan policy_hash does not match project');
  }
  for (const eff of plan.allowed_effects) {
    if (ALWAYS_FORBIDDEN_SLEEP_EFFECTS.has(eff)) {
      throw new DomainError('security_violation', `forbidden effect '${eff}' cannot be permitted in Sleep Mode`);
    }
  }
  for (const grant of plan.tasks) {
    const task = tasks.find((t) => t.id === grant.task_id);
    if (!task) {
      throw new DomainError('not_found', `sleep plan references unknown task ${grant.task_id}`);
    }
    if (task.revision !== grant.task_revision) {
      throw new DomainError(
        'stale_revision',
        `sleep plan task ${grant.task_id} rev ${grant.task_revision} != current ${task.revision}`,
      );
    }
    if (grant.max_attempts <= 0) {
      throw new DomainError('validation_failed', `task ${grant.task_id} max_attempts must be >= 1`);
    }
  }
  if (plan.allowed_workers.length === 0) {
    throw new DomainError('validation_failed', 'sleep plan must name at least one allowed worker');
  }
  for (const wid of plan.allowed_workers) {
    const w = workers.find((x) => x.worker_id === wid && x.state === 'online');
    if (!w) {
      throw new DomainError('validation_failed', `allowed worker ${wid} is not online`);
    }
    const isolated = isVerifiedIsolationKind(w.sandbox) && w.sandbox_verified;
    if (!isolated && !config.execution.allow_unattended_without_verified_isolation) {
      throw new DomainError(
        'isolation_required',
        `worker ${wid} uses ${w.sandbox} (verified=${w.sandbox_verified}); Sleep Mode requires verified isolation (ADR-017)`,
      );
    }
  }
  if (
    config.policy.unknown_budget_policy === 'block_unattended' ||
    config.policy.unknown_budget_policy === 'block_all'
  ) {
    if (budgetAccounts.length === 0) {
      throw new DomainError('budget_unknown', 'no configured budget account; unattended sleep blocked');
    }
    for (const acc of budgetAccounts) {
      if (acc.frozen_overrun) {
        throw new DomainError('budget_exceeded', `account ${acc.id} frozen after overrun`);
      }
      if (acc.limit_amount === null || acc.quality === 'unknown' || acc.quality === 'stale') {
        throw new DomainError(
          'budget_unknown',
          `account ${acc.id} has unknown/stale budget; unattended sleep blocked (INV-07)`,
        );
      }
    }
  }
}
