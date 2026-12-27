import fs from 'node:fs';
import path from 'node:path';
import { backup, DatabaseSync } from 'node:sqlite';
import {
  type Actor,
  type ActorKind,
  Actors,
  type Approval,
  type ArtifactManifest,
  type Attempt,
  type BudgetAccount,
  type BudgetDimension,
  type Claim,
  CURRENT_SCHEMA_VERSION,
  DomainError,
  type ExperimentRun,
  type Hypothesis,
  type IsoTimestamp,
  type Lease,
  type Member,
  newId,
  type ObservationQuality,
  type PaperRecord,
  type Project,
  type ProjectConfig,
  type Protocol,
  type R2Event,
  type Reservation,
  type ReviewPacket,
  type SearchLog,
  type Sha256Hex,
  sha256Bytes,
  type SleepPlan,
  type SleepSession,
  type Task,
  transitionTask,
  type WorkerOffer,
} from '@r2/core';

const MIGRATION_001 = `
PRAGMA foreign_keys = ON;
CREATE TABLE IF NOT EXISTS schema_migrations (version INTEGER PRIMARY KEY, applied_at TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS projects (
  id TEXT PRIMARY KEY, name TEXT NOT NULL, repo_id TEXT, local_path TEXT,
  common_branch TEXT NOT NULL, accepted_commit TEXT NOT NULL, policy_hash TEXT NOT NULL,
  coordinator_epoch INTEGER NOT NULL DEFAULT 1, state_revision INTEGER NOT NULL DEFAULT 1,
  dispatch_stopped INTEGER NOT NULL DEFAULT 0, stop_reason TEXT,
  config_json TEXT NOT NULL, created_at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS members (
  id TEXT PRIMARY KEY, project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
  external_identity TEXT NOT NULL, display_name TEXT NOT NULL,
  roles_json TEXT NOT NULL, status TEXT NOT NULL, joined_at TEXT NOT NULL,
  UNIQUE(project_id, external_identity)
);
CREATE TABLE IF NOT EXISTS auth_tokens (
  token_sha256 TEXT PRIMARY KEY, project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
  actor_kind TEXT NOT NULL, actor_id TEXT NOT NULL, scopes_json TEXT NOT NULL,
  revoked INTEGER NOT NULL DEFAULT 0, created_at TEXT NOT NULL, expires_at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS tasks (
  id TEXT PRIMARY KEY, project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
  alias TEXT NOT NULL, state TEXT NOT NULL, revision INTEGER NOT NULL DEFAULT 1,
  owner_member_id TEXT NOT NULL, data_json TEXT NOT NULL, created_at TEXT NOT NULL, updated_at TEXT NOT NULL,
  UNIQUE(project_id, alias)
);
CREATE TABLE IF NOT EXISTS task_dependencies (
  task_id TEXT NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
  depends_on_task_id TEXT NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
  PRIMARY KEY (task_id, depends_on_task_id), CHECK (task_id <> depends_on_task_id)
);
CREATE TABLE IF NOT EXISTS workers (
  worker_id TEXT PRIMARY KEY, project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
  owner_member_id TEXT NOT NULL, state TEXT NOT NULL, active_jobs INTEGER NOT NULL DEFAULT 0,
  max_concurrent_jobs INTEGER NOT NULL, data_json TEXT NOT NULL, last_heartbeat TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS attempts (
  id TEXT PRIMARY KEY, project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
  task_id TEXT NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
  task_revision INTEGER NOT NULL, worker_id TEXT NOT NULL, lease_id TEXT NOT NULL,
  attempt_no INTEGER NOT NULL, fence_token INTEGER NOT NULL, status TEXT NOT NULL, data_json TEXT NOT NULL,
  UNIQUE(task_id, attempt_no)
);
CREATE TABLE IF NOT EXISTS leases (
  id TEXT PRIMARY KEY, project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
  attempt_id TEXT NOT NULL REFERENCES attempts(id) ON DELETE CASCADE,
  worker_id TEXT NOT NULL, coordinator_epoch INTEGER NOT NULL, fence_token INTEGER NOT NULL,
  scope_hash TEXT NOT NULL, issued_at TEXT NOT NULL, deadline_utc TEXT NOT NULL, state TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS budget_accounts (
  id TEXT PRIMARY KEY, project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
  owner_member_id TEXT, scope TEXT NOT NULL, dimension TEXT NOT NULL,
  limit_amount INTEGER, committed_actual INTEGER NOT NULL DEFAULT 0,
  active_reserved INTEGER NOT NULL DEFAULT 0, unreconciled_hold INTEGER NOT NULL DEFAULT 0,
  quality TEXT NOT NULL, frozen_overrun INTEGER NOT NULL DEFAULT 0, updated_at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS reservations (
  id TEXT PRIMARY KEY, project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
  attempt_id TEXT NOT NULL REFERENCES attempts(id) ON DELETE CASCADE,
  account_id TEXT NOT NULL REFERENCES budget_accounts(id) ON DELETE CASCADE,
  dimension TEXT NOT NULL, reserved_amount INTEGER NOT NULL, actual_amount INTEGER,
  status TEXT NOT NULL, created_at TEXT NOT NULL,
  UNIQUE(attempt_id, account_id, dimension)
);
CREATE TABLE IF NOT EXISTS usage_events (
  id TEXT PRIMARY KEY, project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
  attempt_id TEXT NOT NULL, account_id TEXT NOT NULL, idempotency_key TEXT NOT NULL,
  dimension TEXT NOT NULL, amount INTEGER NOT NULL, quality TEXT NOT NULL, recorded_at TEXT NOT NULL,
  UNIQUE(project_id, idempotency_key)
);
CREATE TABLE IF NOT EXISTS approvals (
  id TEXT PRIMARY KEY, project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
  actor_member_id TEXT NOT NULL, action TEXT NOT NULL, target_id TEXT NOT NULL,
  target_revision INTEGER NOT NULL, payload_hash TEXT NOT NULL, status TEXT NOT NULL,
  data_json TEXT NOT NULL, created_at TEXT NOT NULL, expires_at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS review_packets (
  id TEXT PRIMARY KEY, project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
  task_id TEXT NOT NULL, owner_member_id TEXT NOT NULL, impact TEXT NOT NULL,
  state TEXT NOT NULL, revision INTEGER NOT NULL DEFAULT 1, data_json TEXT NOT NULL, created_at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS sleep_plans (
  id TEXT PRIMARY KEY, project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
  owner_member_id TEXT NOT NULL, plan_hash TEXT NOT NULL, data_json TEXT NOT NULL, created_at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS sleep_sessions (
  id TEXT PRIMARY KEY, project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
  plan_id TEXT NOT NULL REFERENCES sleep_plans(id) ON DELETE CASCADE,
  owner_member_id TEXT NOT NULL, state TEXT NOT NULL, data_json TEXT NOT NULL, updated_at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS artifacts (
  id TEXT PRIMARY KEY, project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
  sha256 TEXT NOT NULL, size_bytes INTEGER NOT NULL, owner_member_id TEXT NOT NULL,
  tombstoned INTEGER NOT NULL DEFAULT 0, data_json TEXT NOT NULL, created_at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS artifact_acl (
  artifact_id TEXT NOT NULL REFERENCES artifacts(id) ON DELETE CASCADE,
  grantee_member_id TEXT NOT NULL, permission TEXT NOT NULL,
  granted_by TEXT NOT NULL, granted_at TEXT NOT NULL,
  PRIMARY KEY (artifact_id, grantee_member_id)
);
CREATE TABLE IF NOT EXISTS paper_records (
  id TEXT PRIMARY KEY, project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
  doi TEXT, arxiv_id TEXT, s2_id TEXT, data_json TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS search_logs (
  id TEXT PRIMARY KEY, project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
  source TEXT NOT NULL, executed_at TEXT NOT NULL, data_json TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS hypotheses (
  id TEXT PRIMARY KEY, project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
  revision INTEGER NOT NULL, status TEXT NOT NULL, data_json TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS protocols (
  id TEXT PRIMARY KEY, project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
  hypothesis_id TEXT NOT NULL, revision INTEGER NOT NULL, frozen INTEGER NOT NULL DEFAULT 0,
  canonical_hash TEXT NOT NULL, data_json TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS experiment_runs (
  id TEXT PRIMARY KEY, project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
  attempt_id TEXT NOT NULL, protocol_id TEXT NOT NULL, scientific_validity TEXT NOT NULL, data_json TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS claims (
  id TEXT PRIMARY KEY, project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
  revision INTEGER NOT NULL, status TEXT NOT NULL, data_json TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS events (
  event_id TEXT PRIMARY KEY, project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
  sequence INTEGER NOT NULL, correlation_id TEXT NOT NULL, event_type TEXT NOT NULL,
  occurred_at TEXT NOT NULL, data_json TEXT NOT NULL, UNIQUE(project_id, sequence)
);
CREATE TABLE IF NOT EXISTS command_receipts (
  project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
  actor_id TEXT NOT NULL, idempotency_key TEXT NOT NULL, request_hash TEXT NOT NULL,
  response_json TEXT NOT NULL, created_at TEXT NOT NULL,
  PRIMARY KEY (project_id, actor_id, idempotency_key)
);
CREATE TABLE IF NOT EXISTS outbox (
  id TEXT PRIMARY KEY, project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
  kind TEXT NOT NULL, payload_json TEXT NOT NULL, status TEXT NOT NULL DEFAULT 'pending',
  attempts INTEGER NOT NULL DEFAULT 0, created_at TEXT NOT NULL, updated_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_events_project_seq ON events(project_id, sequence);
CREATE INDEX IF NOT EXISTS idx_tasks_project_state ON tasks(project_id, state);
`;

export interface AuthTokenRecord {
  token_sha256: Sha256Hex;
  project_id: string;
  actor_kind: ActorKind;
  actor_id: string;
  scopes: string[];
  revoked: boolean;
  created_at: IsoTimestamp;
  expires_at: IsoTimestamp;
}

export interface LeaseReservationRequest {
  project_id: string;
  task_id: string;
  expected_task_revision: number;
  worker_id: string;
  adapter_id: string | null;
  scope_hash: Sha256Hex;
  lease_duration_secs: number;
  budget_requests: Array<{ account_id: string; dimension: BudgetDimension; amount: number }>;
  unattended: boolean;
  now: IsoTimestamp;
}

export interface LeaseReservationResult {
  attempt: Attempt;
  lease: Lease;
  reservations: Reservation[];
  event: R2Event;
}

export interface ReconcileUsageRequest {
  project_id: string;
  attempt_id: string;
  fence_token: number;
  idempotency_key: string;
  observed_usage: Array<{
    account_id: string;
    dimension: BudgetDimension;
    amount: number;
    quality: ObservationQuality;
  }>;
  termination_confirmed: boolean;
  now: IsoTimestamp;
}

export class Store {
  private readonly db: DatabaseSync;

  private constructor(db: DatabaseSync) {
    this.db = db;
    this.db.exec('PRAGMA journal_mode = WAL; PRAGMA foreign_keys = ON; PRAGMA synchronous = NORMAL; PRAGMA busy_timeout = 5000;');
    this.db.exec(MIGRATION_001);
    this.db
      .prepare('INSERT OR IGNORE INTO schema_migrations (version, applied_at) VALUES (?, ?)')
      .run(1, new Date().toISOString());
  }

  static open(dbPath: string): Store {
    fs.mkdirSync(path.dirname(dbPath), { recursive: true });
    return new Store(new DatabaseSync(dbPath));
  }

  static openInMemory(): Store {
    return new Store(new DatabaseSync(':memory:'));
  }

  close(): void {
    this.db.close();
  }

  /** Safe online SQLite backup via Node 22 native SQLite Backup API (§18.2). */
  async backupTo(destPath: string): Promise<void> {
    fs.mkdirSync(path.dirname(destPath), { recursive: true });
    await backup(this.db, destPath);
  }

  private withImmediateTx<T>(fn: () => T): T {
    this.db.exec('BEGIN IMMEDIATE');
    try {
      const res = fn();
      this.db.exec('COMMIT');
      return res;
    } catch (err) {
      try {
        this.db.exec('ROLLBACK');
      } catch {
        // ignore rollback error
      }
      throw err;
    }
  }

  // ================= Projects & Members =================

  insertProject(project: Project, config: ProjectConfig): void {
    this.db
      .prepare(
        `INSERT INTO projects (id, name, repo_id, local_path, common_branch, accepted_commit, policy_hash, coordinator_epoch, state_revision, dispatch_stopped, stop_reason, config_json, created_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)`,
      )
      .run(
        project.id,
        project.name,
        project.repo_id,
        project.local_path,
        project.common_branch,
        project.accepted_commit,
        project.policy_hash,
        project.coordinator_epoch,
        project.state_revision,
        project.dispatch_stopped ? 1 : 0,
        project.stop_reason,
        JSON.stringify(config),
        project.created_at,
      );
  }

  getProject(projectId: string): { project: Project; config: ProjectConfig } {
    const row = this.db
      .prepare('SELECT * FROM projects WHERE id = ?')
      .get(projectId) as Record<string, unknown> | undefined;
    if (!row) throw new DomainError('not_found', `project ${projectId}`);
    return {
      project: {
        id: String(row.id),
        name: String(row.name),
        repo_id: (row.repo_id as string | null) ?? null,
        local_path: (row.local_path as string | null) ?? null,
        common_branch: String(row.common_branch),
        accepted_commit: String(row.accepted_commit),
        policy_hash: String(row.policy_hash),
        coordinator_epoch: Number(row.coordinator_epoch),
        state_revision: Number(row.state_revision),
        dispatch_stopped: Number(row.dispatch_stopped) !== 0,
        stop_reason: (row.stop_reason as string | null) ?? null,
        created_at: String(row.created_at),
      },
      config: JSON.parse(String(row.config_json)) as ProjectConfig,
    };
  }

  listProjects(): Project[] {
    const rows = this.db
      .prepare('SELECT * FROM projects ORDER BY created_at DESC')
      .all() as Array<Record<string, unknown>>;
    return rows.map((row) => ({
      id: String(row.id),
      name: String(row.name),
      repo_id: (row.repo_id as string | null) ?? null,
      local_path: (row.local_path as string | null) ?? null,
      common_branch: String(row.common_branch),
      accepted_commit: String(row.accepted_commit),
      policy_hash: String(row.policy_hash),
      coordinator_epoch: Number(row.coordinator_epoch),
      state_revision: Number(row.state_revision),
      dispatch_stopped: Number(row.dispatch_stopped) !== 0,
      stop_reason: (row.stop_reason as string | null) ?? null,
      created_at: String(row.created_at),
    }));
  }

  updateProject(project: Project, config: ProjectConfig): void {
    this.db
      .prepare(
        `UPDATE projects SET name=?, repo_id=?, local_path=?, accepted_commit=?, policy_hash=?, coordinator_epoch=?, state_revision=?, dispatch_stopped=?, stop_reason=?, config_json=? WHERE id=?`,
      )
      .run(
        project.name,
        project.repo_id,
        project.local_path,
        project.accepted_commit,
        project.policy_hash,
        project.coordinator_epoch,
        project.state_revision,
        project.dispatch_stopped ? 1 : 0,
        project.stop_reason,
        JSON.stringify(config),
        project.id,
      );
  }

  upsertMember(m: Member): void {
    this.db
      .prepare(
        `INSERT INTO members (id, project_id, external_identity, display_name, roles_json, status, joined_at)
         VALUES (?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT(id) DO UPDATE SET roles_json=excluded.roles_json, status=excluded.status, display_name=excluded.display_name`,
      )
      .run(m.id, m.project_id, m.external_identity, m.display_name, JSON.stringify(m.roles), m.status, m.joined_at);
  }

  getMember(projectId: string, memberId: string): Member | null {
    const row = this.db
      .prepare('SELECT * FROM members WHERE project_id = ? AND id = ?')
      .get(projectId, memberId) as Record<string, unknown> | undefined;
    if (!row) return null;
    return {
      id: String(row.id),
      project_id: String(row.project_id),
      external_identity: String(row.external_identity),
      display_name: String(row.display_name),
      roles: JSON.parse(String(row.roles_json)),
      status: String(row.status) as Member['status'],
      joined_at: String(row.joined_at),
    };
  }

  listMembers(projectId: string): Member[] {
    const rows = this.db
      .prepare('SELECT * FROM members WHERE project_id = ?')
      .all(projectId) as Array<Record<string, unknown>>;
    return rows.map((row) => ({
      id: String(row.id),
      project_id: String(row.project_id),
      external_identity: String(row.external_identity),
      display_name: String(row.display_name),
      roles: JSON.parse(String(row.roles_json)),
      status: String(row.status) as Member['status'],
      joined_at: String(row.joined_at),
    }));
  }

  // ================= Auth Tokens =================

  insertAuthToken(rec: AuthTokenRecord): void {
    this.db
      .prepare(
        `INSERT INTO auth_tokens (token_sha256, project_id, actor_kind, actor_id, scopes_json, revoked, created_at, expires_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?)`,
      )
      .run(
        rec.token_sha256,
        rec.project_id,
        rec.actor_kind,
        rec.actor_id,
        JSON.stringify(rec.scopes),
        rec.revoked ? 1 : 0,
        rec.created_at,
        rec.expires_at,
      );
  }

  verifyBearerToken(rawToken: string, nowIso: IsoTimestamp): AuthTokenRecord {
    const digest = sha256Bytes(rawToken);
    const row = this.db
      .prepare('SELECT * FROM auth_tokens WHERE token_sha256 = ?')
      .get(digest) as Record<string, unknown> | undefined;
    if (!row) throw new DomainError('permission_denied', 'invalid authentication token');
    if (Number(row.revoked) !== 0) {
      throw new DomainError('permission_denied', 'authentication token revoked');
    }
    if (Date.parse(String(row.expires_at)) <= Date.parse(nowIso)) {
      throw new DomainError('permission_denied', 'authentication token expired');
    }
    return {
      token_sha256: String(row.token_sha256),
      project_id: String(row.project_id),
      actor_kind: String(row.actor_kind) as ActorKind,
      actor_id: String(row.actor_id),
      scopes: JSON.parse(String(row.scopes_json)),
      revoked: false,
      created_at: String(row.created_at),
      expires_at: String(row.expires_at),
    };
  }

  revokeTokensForActor(projectId: string, actorId: string): void {
    this.db
      .prepare('UPDATE auth_tokens SET revoked = 1 WHERE project_id = ? AND actor_id = ?')
      .run(projectId, actorId);
  }

  // ================= Tasks, Workers, Approvals =================

  upsertTask(task: Task): void {
    this.withImmediateTx(() => {
      this.db
        .prepare(
          `INSERT INTO tasks (id, project_id, alias, state, revision, owner_member_id, data_json, created_at, updated_at)
           VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)
           ON CONFLICT(id) DO UPDATE SET state=excluded.state, revision=excluded.revision, data_json=excluded.data_json, updated_at=excluded.updated_at`,
        )
        .run(
          task.id,
          task.project_id,
          task.alias,
          task.state,
          task.revision,
          task.owner_member_id,
          JSON.stringify(task),
          task.created_at,
          task.updated_at,
        );
      this.db.prepare('DELETE FROM task_dependencies WHERE task_id = ?').run(task.id);
      const depStmt = this.db.prepare(
        'INSERT INTO task_dependencies (task_id, depends_on_task_id) VALUES (?, ?)',
      );
      for (const dep of task.depends_on) depStmt.run(task.id, dep);
    });
  }

  getTask(taskId: string): Task {
    const row = this.db.prepare('SELECT data_json FROM tasks WHERE id = ?').get(taskId) as
      | { data_json: string }
      | undefined;
    if (!row) throw new DomainError('not_found', `task ${taskId}`);
    return JSON.parse(row.data_json) as Task;
  }

  listTasks(projectId: string): Task[] {
    const rows = this.db
      .prepare('SELECT data_json FROM tasks WHERE project_id = ? ORDER BY created_at ASC')
      .all(projectId) as Array<{ data_json: string }>;
    return rows.map((r) => JSON.parse(r.data_json) as Task);
  }

  upsertWorker(worker: WorkerOffer): void {
    this.db
      .prepare(
        `INSERT INTO workers (worker_id, project_id, owner_member_id, state, active_jobs, max_concurrent_jobs, data_json, last_heartbeat)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT(worker_id) DO UPDATE SET state=excluded.state, active_jobs=excluded.active_jobs, data_json=excluded.data_json, last_heartbeat=excluded.last_heartbeat`,
      )
      .run(
        worker.worker_id,
        worker.project_id,
        worker.owner_member_id,
        worker.state,
        worker.active_jobs,
        worker.max_concurrent_jobs,
        JSON.stringify(worker),
        worker.last_heartbeat,
      );
  }

  listWorkers(projectId: string): WorkerOffer[] {
    const rows = this.db
      .prepare('SELECT data_json FROM workers WHERE project_id = ?')
      .all(projectId) as Array<{ data_json: string }>;
    return rows.map((r) => JSON.parse(r.data_json) as WorkerOffer);
  }

  insertApproval(a: Approval): void {
    this.db
      .prepare(
        `INSERT INTO approvals (id, project_id, actor_member_id, action, target_id, target_revision, payload_hash, status, data_json, created_at, expires_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT(id) DO UPDATE SET status=excluded.status, data_json=excluded.data_json`,
      )
      .run(
        a.id,
        a.project_id,
        a.actor_member_id,
        a.action,
        a.target_id,
        a.target_revision,
        a.payload_hash,
        a.status,
        JSON.stringify(a),
        a.created_at,
        a.expires_at,
      );
  }

  findApprovalsForTarget(projectId: string, targetId: string): Approval[] {
    const rows = this.db
      .prepare('SELECT data_json FROM approvals WHERE project_id = ? AND target_id = ? ORDER BY created_at DESC')
      .all(projectId, targetId) as Array<{ data_json: string }>;
    return rows.map((r) => JSON.parse(r.data_json) as Approval);
  }

  // ================= Budget Accounts & Atomic Reservations (§11.3, INV-13) =================

  upsertBudgetAccount(acc: BudgetAccount): void {
    this.db
      .prepare(
        `INSERT INTO budget_accounts (id, project_id, owner_member_id, scope, dimension, limit_amount, committed_actual, active_reserved, unreconciled_hold, quality, frozen_overrun, updated_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT(id) DO UPDATE SET limit_amount=excluded.limit_amount, quality=excluded.quality, frozen_overrun=excluded.frozen_overrun, updated_at=excluded.updated_at`,
      )
      .run(
        acc.id,
        acc.project_id,
        acc.owner_member_id,
        acc.scope,
        acc.dimension,
        acc.limit_amount,
        acc.committed_actual,
        acc.active_reserved,
        acc.unreconciled_hold,
        acc.quality,
        acc.frozen_overrun ? 1 : 0,
        acc.updated_at,
      );
  }

  listBudgetAccounts(projectId: string): BudgetAccount[] {
    const rows = this.db
      .prepare('SELECT * FROM budget_accounts WHERE project_id = ?')
      .all(projectId) as Array<Record<string, unknown>>;
    return rows.map((r) => ({
      id: String(r.id),
      project_id: String(r.project_id),
      owner_member_id: (r.owner_member_id as string | null) ?? null,
      scope: String(r.scope) as BudgetAccount['scope'],
      dimension: String(r.dimension) as BudgetDimension,
      limit_amount: r.limit_amount === null ? null : Number(r.limit_amount),
      committed_actual: Number(r.committed_actual),
      active_reserved: Number(r.active_reserved),
      unreconciled_hold: Number(r.unreconciled_hold),
      quality: String(r.quality) as ObservationQuality,
      frozen_overrun: Number(r.frozen_overrun) !== 0,
      updated_at: String(r.updated_at),
    }));
  }

  /** Atomic BEGIN IMMEDIATE reservation + worker slot + fenced lease (§11.3, INV-13). */
  reserveAndIssueLease(req: LeaseReservationRequest): LeaseReservationResult {
    return this.withImmediateTx(() => {
      const projRow = this.db
        .prepare('SELECT coordinator_epoch, dispatch_stopped FROM projects WHERE id = ?')
        .get(req.project_id) as { coordinator_epoch: number; dispatch_stopped: number } | undefined;
      if (!projRow) throw new DomainError('not_found', `project ${req.project_id}`);
      if (projRow.dispatch_stopped !== 0) {
        throw new DomainError('dispatch_stopped', 'project dispatch stopped (INV-10)');
      }

      const taskRow = this.db
        .prepare('SELECT data_json FROM tasks WHERE id = ? AND project_id = ?')
        .get(req.task_id, req.project_id) as { data_json: string } | undefined;
      if (!taskRow) throw new DomainError('not_found', `task ${req.task_id}`);
      const task = JSON.parse(taskRow.data_json) as Task;
      if (task.revision !== req.expected_task_revision) {
        throw new DomainError('stale_revision', `expected ${req.expected_task_revision}, actual ${task.revision}`);
      }
      if (task.state !== 'ready') {
        throw new DomainError('invalid_transition', `task must be ready, got ${task.state}`);
      }

      const workerRow = this.db
        .prepare('SELECT data_json FROM workers WHERE worker_id = ? AND project_id = ?')
        .get(req.worker_id, req.project_id) as { data_json: string } | undefined;
      if (!workerRow) throw new DomainError('not_found', `worker ${req.worker_id}`);
      const worker = JSON.parse(workerRow.data_json) as WorkerOffer;
      if (worker.state !== 'online') {
        throw new DomainError('conflict', `worker ${worker.worker_id} is ${worker.state}`);
      }
      if (worker.active_jobs >= worker.max_concurrent_jobs) {
        throw new DomainError('conflict', `worker ${worker.worker_id} at max concurrency`);
      }

      for (const b of req.budget_requests) {
        const acc = this.db
          .prepare('SELECT * FROM budget_accounts WHERE id = ? AND project_id = ?')
          .get(b.account_id, req.project_id) as Record<string, unknown> | undefined;
        if (!acc) throw new DomainError('not_found', `budget account ${b.account_id}`);
        if (Number(acc.frozen_overrun) !== 0) {
          throw new DomainError('budget_exceeded', `budget account ${b.account_id} frozen`);
        }
        const quality = String(acc.quality) as ObservationQuality;
        if (req.unattended && (acc.limit_amount === null || quality === 'unknown' || quality === 'stale')) {
          throw new DomainError('budget_unknown', `unknown/stale budget blocks unattended dispatch (INV-07)`);
        }
        if (acc.limit_amount === null) {
          throw new DomainError('budget_unknown', `unset budget limit on ${b.dimension}`);
        }
        const limit = Number(acc.limit_amount);
        const used =
          Number(acc.committed_actual) +
          Number(acc.active_reserved) +
          Number(acc.unreconciled_hold);
        const available = Math.max(0, limit - used);
        if (b.amount > available) {
          throw new DomainError(
            'budget_exceeded',
            `${b.dimension}: requested ${b.amount} > available ${available}`,
          );
        }
        this.db
          .prepare('UPDATE budget_accounts SET active_reserved = ?, updated_at = ? WHERE id = ?')
          .run(Number(acc.active_reserved) + b.amount, req.now, b.account_id);
      }

      const fenceRow = this.db
        .prepare('SELECT COALESCE(MAX(fence_token), 0) AS mx FROM leases WHERE project_id = ?')
        .get(req.project_id) as { mx: number };
      const fenceToken = Number(fenceRow.mx) + 1;
      const attemptNo = task.attempts_used + 1;
      const attemptId = newId('att');
      const leaseId = newId('lse');

      const attempt: Attempt = {
        id: attemptId,
        task_id: task.id,
        task_revision: task.revision,
        worker_id: req.worker_id,
        adapter_id: req.adapter_id,
        lease_id: leaseId,
        attempt_no: attemptNo,
        fence_token: fenceToken,
        status: 'reserved',
        started_at: null,
        ended_at: null,
        terminal_reason: null,
        process_identity: null,
      };
      const lease: Lease = {
        id: leaseId,
        project_id: req.project_id,
        attempt_id: attemptId,
        worker_id: req.worker_id,
        coordinator_epoch: Number(projRow.coordinator_epoch),
        fence_token: fenceToken,
        scope_hash: req.scope_hash,
        issued_at: req.now,
        deadline_utc: new Date(Date.parse(req.now) + req.lease_duration_secs * 1000).toISOString(),
        state: 'active',
      };

      this.db
        .prepare(
          `INSERT INTO attempts (id, project_id, task_id, task_revision, worker_id, lease_id, attempt_no, fence_token, status, data_json)
           VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)`,
        )
        .run(
          attempt.id,
          req.project_id,
          attempt.task_id,
          attempt.task_revision,
          attempt.worker_id,
          attempt.lease_id,
          attempt.attempt_no,
          attempt.fence_token,
          attempt.status,
          JSON.stringify(attempt),
        );

      this.db
        .prepare(
          `INSERT INTO leases (id, project_id, attempt_id, worker_id, coordinator_epoch, fence_token, scope_hash, issued_at, deadline_utc, state)
           VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)`,
        )
        .run(
          lease.id,
          lease.project_id,
          lease.attempt_id,
          lease.worker_id,
          lease.coordinator_epoch,
          lease.fence_token,
          lease.scope_hash,
          lease.issued_at,
          lease.deadline_utc,
          lease.state,
        );

      const reservations: Reservation[] = req.budget_requests.map((b) => {
        const res: Reservation = {
          id: newId('res'),
          project_id: req.project_id,
          attempt_id: attemptId,
          account_id: b.account_id,
          dimension: b.dimension,
          reserved_amount: b.amount,
          actual_amount: null,
          status: 'active',
          created_at: req.now,
        };
        this.db
          .prepare(
            `INSERT INTO reservations (id, project_id, attempt_id, account_id, dimension, reserved_amount, actual_amount, status, created_at)
             VALUES (?, ?, ?, ?, ?, ?, NULL, ?, ?)`,
          )
          .run(res.id, res.project_id, res.attempt_id, res.account_id, res.dimension, res.reserved_amount, res.status, res.created_at);
        return res;
      });

      const updatedTask = transitionTask(
        { ...task, attempts_used: attemptNo },
        req.expected_task_revision,
        'reserved',
        req.now,
      );
      this.db
        .prepare('UPDATE tasks SET state = ?, revision = ?, data_json = ?, updated_at = ? WHERE id = ?')
        .run(updatedTask.state, updatedTask.revision, JSON.stringify(updatedTask), req.now, updatedTask.id);

      const updatedWorker: WorkerOffer = { ...worker, active_jobs: worker.active_jobs + 1 };
      this.db
        .prepare('UPDATE workers SET active_jobs = ?, data_json = ? WHERE worker_id = ?')
        .run(updatedWorker.active_jobs, JSON.stringify(updatedWorker), updatedWorker.worker_id);

      const event = this.appendEventInTx(
        req.project_id,
        task.id,
        Actors.coordinator(),
        'lease.reserved',
        req.now,
        { attempt_id: attempt.id, lease_id: lease.id, fence_token: lease.fence_token },
      );

      this.db
        .prepare(
          `INSERT INTO outbox (id, project_id, kind, payload_json, status, attempts, created_at, updated_at)
           VALUES (?, ?, 'dispatch.attempt', ?, 'pending', 0, ?, ?)`,
        )
        .run(newId('out'), req.project_id, JSON.stringify(attempt), req.now, req.now);

      return { attempt, lease, reservations, event };
    });
  }

  reconcileAttemptUsage(req: ReconcileUsageRequest): boolean {
    return this.withImmediateTx(() => {
      const seen = this.db
        .prepare('SELECT id FROM usage_events WHERE project_id = ? AND idempotency_key = ?')
        .get(req.project_id, req.idempotency_key);
      if (seen) return false;

      const leaseRow = this.db
        .prepare('SELECT fence_token, state, worker_id FROM leases WHERE attempt_id = ? AND project_id = ?')
        .get(req.attempt_id, req.project_id) as
        | { fence_token: number; state: string; worker_id: string }
        | undefined;
      if (!leaseRow) throw new DomainError('not_found', `lease for attempt ${req.attempt_id}`);
      if (Number(leaseRow.fence_token) !== req.fence_token) {
        throw new DomainError(
          'lease_expired',
          `stale fence token ${req.fence_token} != ${leaseRow.fence_token} (INV-13)`,
        );
      }
      if (leaseRow.state === 'revoked' || leaseRow.state === 'expired') {
        throw new DomainError('lease_expired', `lease is ${leaseRow.state}; stale completion rejected`);
      }

      for (const u of req.observed_usage) {
        const resRow = this.db
          .prepare('SELECT id, reserved_amount FROM reservations WHERE attempt_id = ? AND account_id = ? AND dimension = ?')
          .get(req.attempt_id, u.account_id, u.dimension) as
          | { id: string; reserved_amount: number }
          | undefined;
        const reserved = resRow ? Number(resRow.reserved_amount) : 0;
        const acc = this.db
          .prepare('SELECT limit_amount, committed_actual, active_reserved, unreconciled_hold FROM budget_accounts WHERE id = ?')
          .get(u.account_id) as Record<string, unknown>;
        const newActive = Math.max(0, Number(acc.active_reserved) - reserved);
        const newCommitted = Number(acc.committed_actual) + u.amount;
        const extraHold =
          !req.termination_confirmed || u.quality === 'unknown'
            ? Math.max(0, reserved - u.amount)
            : 0;
        const newHold = Number(acc.unreconciled_hold) + extraHold;
        const overrun =
          (acc.limit_amount !== null && newCommitted + newHold > Number(acc.limit_amount)) ||
          (reserved > 0 && u.amount > reserved);

        this.db
          .prepare(
            `UPDATE budget_accounts SET committed_actual=?, active_reserved=?, unreconciled_hold=?, frozen_overrun = CASE WHEN ?=1 THEN 1 ELSE frozen_overrun END, updated_at=? WHERE id=?`,
          )
          .run(newCommitted, newActive, newHold, overrun ? 1 : 0, req.now, u.account_id);

        if (resRow) {
          this.db
            .prepare('UPDATE reservations SET actual_amount = ?, status = ? WHERE id = ?')
            .run(u.amount, extraHold > 0 ? 'held_unknown' : 'reconciled', resRow.id);
        }

        this.db
          .prepare(
            `INSERT INTO usage_events (id, project_id, attempt_id, account_id, idempotency_key, dimension, amount, quality, recorded_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)`,
          )
          .run(
            newId('use'),
            req.project_id,
            req.attempt_id,
            u.account_id,
            `${req.idempotency_key}:${u.account_id}:${u.dimension}`,
            u.dimension,
            u.amount,
            u.quality,
            req.now,
          );
      }

      this.db
        .prepare('UPDATE leases SET state = ? WHERE attempt_id = ?')
        .run(req.termination_confirmed ? 'completed' : 'revoked', req.attempt_id);

      const wRow = this.db
        .prepare('SELECT data_json FROM workers WHERE worker_id = ?')
        .get(leaseRow.worker_id) as { data_json: string } | undefined;
      if (wRow) {
        const w = JSON.parse(wRow.data_json) as WorkerOffer;
        w.active_jobs = Math.max(0, w.active_jobs - 1);
        this.db
          .prepare('UPDATE workers SET active_jobs = ?, data_json = ? WHERE worker_id = ?')
          .run(w.active_jobs, JSON.stringify(w), w.worker_id);
      }
      return true;
    });
  }

  revokeActiveLeases(projectId: string, taskId?: string): Lease[] {
    return this.withImmediateTx(() => {
      const rows = taskId
        ? (this.db
            .prepare(
              `SELECT l.* FROM leases l JOIN attempts a ON l.attempt_id = a.id
               WHERE l.project_id = ? AND l.state = 'active' AND a.task_id = ?`,
            )
            .all(projectId, taskId) as Array<Record<string, unknown>>)
        : (this.db
            .prepare(`SELECT * FROM leases WHERE project_id = ? AND state = 'active'`)
            .all(projectId) as Array<Record<string, unknown>>);
      const out: Lease[] = rows.map((r) => ({
        id: String(r.id),
        project_id: String(r.project_id),
        attempt_id: String(r.attempt_id),
        worker_id: String(r.worker_id),
        coordinator_epoch: Number(r.coordinator_epoch),
        fence_token: Number(r.fence_token),
        scope_hash: String(r.scope_hash),
        issued_at: String(r.issued_at),
        deadline_utc: String(r.deadline_utc),
        state: 'revoked',
      }));
      const stmt = this.db.prepare(`UPDATE leases SET state = 'revoked' WHERE id = ?`);
      for (const l of out) stmt.run(l.id);
      return out;
    });
  }

  getAttempt(attemptId: string): Attempt {
    const row = this.db.prepare('SELECT data_json FROM attempts WHERE id = ?').get(attemptId) as
      | { data_json: string }
      | undefined;
    if (!row) throw new DomainError('not_found', `attempt ${attemptId}`);
    return JSON.parse(row.data_json) as Attempt;
  }

  updateAttempt(attempt: Attempt): void {
    this.db
      .prepare('UPDATE attempts SET status = ?, data_json = ? WHERE id = ?')
      .run(attempt.status, JSON.stringify(attempt), attempt.id);
  }

  getLease(leaseId: string): Lease {
    const r = this.db.prepare('SELECT * FROM leases WHERE id = ?').get(leaseId) as
      | Record<string, unknown>
      | undefined;
    if (!r) throw new DomainError('not_found', `lease ${leaseId}`);
    return {
      id: String(r.id),
      project_id: String(r.project_id),
      attempt_id: String(r.attempt_id),
      worker_id: String(r.worker_id),
      coordinator_epoch: Number(r.coordinator_epoch),
      fence_token: Number(r.fence_token),
      scope_hash: String(r.scope_hash),
      issued_at: String(r.issued_at),
      deadline_utc: String(r.deadline_utc),
      state: String(r.state) as Lease['state'],
    };
  }

  renewLeaseDeadline(leaseId: string, expectedFence: number, newDeadline: IsoTimestamp): Lease {
    const lease = this.getLease(leaseId);
    if (lease.state !== 'active') throw new DomainError('lease_expired', `lease ${leaseId} is ${lease.state}`);
    if (lease.fence_token !== expectedFence) throw new DomainError('lease_expired', 'stale fence on heartbeat');
    lease.deadline_utc = newDeadline;
    this.db.prepare('UPDATE leases SET deadline_utc = ? WHERE id = ?').run(newDeadline, leaseId);
    return lease;
  }

  // ================= Reviews, Sleep, Artifacts, Literature, Science =================

  upsertReviewPacket(p: ReviewPacket): void {
    this.db
      .prepare(
        `INSERT INTO review_packets (id, project_id, task_id, owner_member_id, impact, state, revision, data_json, created_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT(id) DO UPDATE SET state=excluded.state, revision=excluded.revision, data_json=excluded.data_json`,
      )
      .run(p.id, p.project_id, p.task_id, p.owner_member_id, p.impact, p.state, p.revision, JSON.stringify(p), p.created_at);
  }

  getReviewPacket(id: string): ReviewPacket {
    const r = this.db.prepare('SELECT data_json FROM review_packets WHERE id = ?').get(id) as
      | { data_json: string }
      | undefined;
    if (!r) throw new DomainError('not_found', `review packet ${id}`);
    return JSON.parse(r.data_json) as ReviewPacket;
  }

  listReviewPackets(projectId: string): ReviewPacket[] {
    const rows = this.db
      .prepare('SELECT data_json FROM review_packets WHERE project_id = ? ORDER BY created_at DESC')
      .all(projectId) as Array<{ data_json: string }>;
    return rows.map((r) => JSON.parse(r.data_json) as ReviewPacket);
  }

  insertSleepPlan(plan: SleepPlan, planHash: Sha256Hex, now: IsoTimestamp): void {
    this.db
      .prepare('INSERT INTO sleep_plans (id, project_id, owner_member_id, plan_hash, data_json, created_at) VALUES (?, ?, ?, ?, ?, ?)')
      .run(plan.id, plan.project_id, plan.owner_member_id, planHash, JSON.stringify(plan), now);
  }

  getSleepPlan(id: string): SleepPlan {
    const r = this.db.prepare('SELECT data_json FROM sleep_plans WHERE id = ?').get(id) as
      | { data_json: string }
      | undefined;
    if (!r) throw new DomainError('not_found', `sleep plan ${id}`);
    return JSON.parse(r.data_json) as SleepPlan;
  }

  upsertSleepSession(sess: SleepSession, now: IsoTimestamp): void {
    this.db
      .prepare(
        `INSERT INTO sleep_sessions (id, project_id, plan_id, owner_member_id, state, data_json, updated_at)
         VALUES (?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT(id) DO UPDATE SET state=excluded.state, data_json=excluded.data_json, updated_at=excluded.updated_at`,
      )
      .run(sess.id, sess.project_id, sess.plan_id, sess.owner_member_id, sess.state, JSON.stringify(sess), now);
  }

  listSleepSessions(projectId: string): SleepSession[] {
    const rows = this.db
      .prepare('SELECT data_json FROM sleep_sessions WHERE project_id = ? ORDER BY updated_at DESC')
      .all(projectId) as Array<{ data_json: string }>;
    return rows.map((r) => JSON.parse(r.data_json) as SleepSession);
  }

  insertArtifactManifest(m: ArtifactManifest): void {
    this.db
      .prepare(
        `INSERT INTO artifacts (id, project_id, sha256, size_bytes, owner_member_id, tombstoned, data_json, created_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT(id) DO UPDATE SET tombstoned=excluded.tombstoned, data_json=excluded.data_json`,
      )
      .run(m.id, m.project_id, m.sha256, m.size_bytes, m.owner_member_id, m.tombstoned ? 1 : 0, JSON.stringify(m), m.created_at);
  }

  getArtifactManifest(id: string): ArtifactManifest {
    const r = this.db.prepare('SELECT data_json FROM artifacts WHERE id = ?').get(id) as
      | { data_json: string }
      | undefined;
    if (!r) throw new DomainError('not_found', `artifact ${id}`);
    return JSON.parse(r.data_json) as ArtifactManifest;
  }

  grantArtifactAcl(artifactId: string, grantee: string, permission: string, grantedBy: string, now: IsoTimestamp): void {
    this.db
      .prepare('INSERT OR REPLACE INTO artifact_acl (artifact_id, grantee_member_id, permission, granted_by, granted_at) VALUES (?, ?, ?, ?, ?)')
      .run(artifactId, grantee, permission, grantedBy, now);
  }

  hasArtifactAcl(artifactId: string, memberId: string): boolean {
    const r = this.db
      .prepare('SELECT permission FROM artifact_acl WHERE artifact_id = ? AND grantee_member_id = ?')
      .get(artifactId, memberId);
    return r !== undefined;
  }

  upsertPaper(p: PaperRecord): void {
    this.db
      .prepare(
        `INSERT INTO paper_records (id, project_id, doi, arxiv_id, s2_id, data_json)
         VALUES (?, ?, ?, ?, ?, ?)
         ON CONFLICT(id) DO UPDATE SET data_json=excluded.data_json, doi=excluded.doi, arxiv_id=excluded.arxiv_id, s2_id=excluded.s2_id`,
      )
      .run(p.id, p.project_id, p.identifiers.doi, p.identifiers.arxiv, p.identifiers.semantic_scholar, JSON.stringify(p));
  }

  listPapers(projectId: string): PaperRecord[] {
    const rows = this.db.prepare('SELECT data_json FROM paper_records WHERE project_id = ?').all(projectId) as Array<{ data_json: string }>;
    return rows.map((r) => JSON.parse(r.data_json) as PaperRecord);
  }

  insertSearchLog(log: SearchLog): void {
    this.db
      .prepare('INSERT INTO search_logs (id, project_id, source, executed_at, data_json) VALUES (?, ?, ?, ?, ?)')
      .run(log.id, log.project_id, log.source, log.executed_at, JSON.stringify(log));
  }

  upsertHypothesis(h: Hypothesis): void {
    this.db
      .prepare('INSERT INTO hypotheses (id, project_id, revision, status, data_json) VALUES (?, ?, ?, ?, ?) ON CONFLICT(id) DO UPDATE SET revision=excluded.revision, status=excluded.status, data_json=excluded.data_json')
      .run(h.id, h.project_id, h.revision, h.status, JSON.stringify(h));
  }

  listHypotheses(projectId: string): Hypothesis[] {
    return (this.db.prepare('SELECT data_json FROM hypotheses WHERE project_id = ?').all(projectId) as Array<{ data_json: string }>).map((r) => JSON.parse(r.data_json));
  }

  upsertProtocol(p: Protocol): void {
    this.db
      .prepare('INSERT INTO protocols (id, project_id, hypothesis_id, revision, frozen, canonical_hash, data_json) VALUES (?, ?, ?, ?, ?, ?, ?) ON CONFLICT(id) DO UPDATE SET revision=excluded.revision, frozen=excluded.frozen, canonical_hash=excluded.canonical_hash, data_json=excluded.data_json')
      .run(p.id, p.project_id, p.hypothesis_id, p.revision, p.frozen ? 1 : 0, p.canonical_hash, JSON.stringify(p));
  }

  listProtocols(projectId: string): Protocol[] {
    return (this.db.prepare('SELECT data_json FROM protocols WHERE project_id = ?').all(projectId) as Array<{ data_json: string }>).map((r) => JSON.parse(r.data_json));
  }

  insertExperimentRun(run: ExperimentRun): void {
    this.db
      .prepare('INSERT INTO experiment_runs (id, project_id, attempt_id, protocol_id, scientific_validity, data_json) VALUES (?, ?, ?, ?, ?, ?) ON CONFLICT(id) DO UPDATE SET scientific_validity=excluded.scientific_validity, data_json=excluded.data_json')
      .run(run.id, run.project_id, run.attempt_id, run.protocol_id, run.scientific_validity, JSON.stringify(run));
  }

  listExperimentRuns(projectId: string): ExperimentRun[] {
    return (this.db.prepare('SELECT data_json FROM experiment_runs WHERE project_id = ?').all(projectId) as Array<{ data_json: string }>).map((r) => JSON.parse(r.data_json));
  }

  upsertClaim(c: Claim): void {
    this.db
      .prepare('INSERT INTO claims (id, project_id, revision, status, data_json) VALUES (?, ?, ?, ?, ?) ON CONFLICT(id) DO UPDATE SET revision=excluded.revision, status=excluded.status, data_json=excluded.data_json')
      .run(c.id, c.project_id, c.revision, c.status, JSON.stringify(c));
  }

  listClaims(projectId: string): Claim[] {
    return (this.db.prepare('SELECT data_json FROM claims WHERE project_id = ?').all(projectId) as Array<{ data_json: string }>).map((r) => JSON.parse(r.data_json));
  }

  // ================= Events & Idempotency Receipts =================

  private appendEventInTx(
    projectId: string,
    correlationId: string,
    actor: Actor,
    eventType: string,
    occurredAt: IsoTimestamp,
    payload: Record<string, unknown>,
  ): R2Event {
    const seqRow = this.db
      .prepare('SELECT COALESCE(MAX(sequence), 0) AS mx FROM events WHERE project_id = ?')
      .get(projectId) as { mx: number };
    const event: R2Event = {
      schema_version: CURRENT_SCHEMA_VERSION,
      event_id: newId('evt'),
      sequence: Number(seqRow.mx) + 1,
      project_id: projectId,
      correlation_id: correlationId,
      actor,
      event_type: eventType,
      occurred_at: occurredAt,
      payload,
    };
    this.db
      .prepare('INSERT INTO events (event_id, project_id, sequence, correlation_id, event_type, occurred_at, data_json) VALUES (?, ?, ?, ?, ?, ?, ?)')
      .run(event.event_id, event.project_id, event.sequence, event.correlation_id, event.event_type, event.occurred_at, JSON.stringify(event));
    return event;
  }

  appendEvent(
    projectId: string,
    correlationId: string,
    actor: Actor,
    eventType: string,
    occurredAt: IsoTimestamp,
    payload: Record<string, unknown>,
  ): R2Event {
    return this.withImmediateTx(() =>
      this.appendEventInTx(projectId, correlationId, actor, eventType, occurredAt, payload),
    );
  }

  listEventsAfter(projectId: string, afterSeq: number, limit = 200): R2Event[] {
    const rows = this.db
      .prepare('SELECT data_json FROM events WHERE project_id = ? AND sequence > ? ORDER BY sequence ASC LIMIT ?')
      .all(projectId, afterSeq, limit) as Array<{ data_json: string }>;
    return rows.map((r) => JSON.parse(r.data_json) as R2Event);
  }

  latestEventSequence(projectId: string): number {
    const r = this.db
      .prepare('SELECT COALESCE(MAX(sequence), 0) AS mx FROM events WHERE project_id = ?')
      .get(projectId) as { mx: number };
    return Number(r.mx);
  }

  getCommandReceipt(
    projectId: string,
    actorId: string,
    idempotencyKey: string,
  ): { request_hash: string; response_json: string } | null {
    const r = this.db
      .prepare('SELECT request_hash, response_json FROM command_receipts WHERE project_id = ? AND actor_id = ? AND idempotency_key = ?')
      .get(projectId, actorId, idempotencyKey) as
      | { request_hash: string; response_json: string }
      | undefined;
    return r ?? null;
  }

  saveCommandReceipt(
    projectId: string,
    actorId: string,
    idempotencyKey: string,
    requestHash: string,
    responseJson: string,
    now: IsoTimestamp,
  ): void {
    this.db
      .prepare('INSERT OR IGNORE INTO command_receipts (project_id, actor_id, idempotency_key, request_hash, response_json, created_at) VALUES (?, ?, ?, ?, ?, ?)')
      .run(projectId, actorId, idempotencyKey, requestHash, responseJson, now);
  }
}
