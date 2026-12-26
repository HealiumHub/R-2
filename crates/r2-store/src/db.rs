use chrono::Utc;
use r2_core::*;
use rusqlite::{backup::Backup, params, Connection, OptionalExtension, TransactionBehavior};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

const MIGRATION_001: &str = include_str!("../migrations/001_initial.sql");

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthTokenRecord {
    pub token_sha256: Sha256Hash,
    pub project_id: ProjectId,
    pub actor_kind: ActorKind,
    pub actor_id: String,
    pub scopes: Vec<String>,
    pub revoked: bool,
    pub created_at: Timestamp,
    pub expires_at: Timestamp,
}

#[derive(Clone, Debug)]
pub struct LeaseReservationRequest {
    pub project_id: ProjectId,
    pub task_id: TaskId,
    pub expected_task_revision: u64,
    pub worker_id: WorkerId,
    pub adapter_id: Option<AdapterId>,
    pub scope_hash: Sha256Hash,
    pub lease_duration_secs: i64,
    pub budget_requests: Vec<(BudgetAccountId, BudgetDimension, u64)>,
    pub unattended: bool,
    pub now: Timestamp,
}

#[derive(Clone, Debug)]
pub struct LeaseReservationResult {
    pub attempt: Attempt,
    pub lease: Lease,
    pub reservations: Vec<Reservation>,
    pub event: Event,
}

#[derive(Clone, Debug)]
pub struct ReconcileUsageRequest {
    pub project_id: ProjectId,
    pub attempt_id: AttemptId,
    pub fence_token: u64,
    pub idempotency_key: String,
    pub observed_usage: Vec<(BudgetAccountId, BudgetDimension, u64, ObservationQuality)>,
    pub termination_confirmed: bool,
    pub now: Timestamp,
}

#[derive(Clone)]
pub struct Store {
    conn: Arc<Mutex<Connection>>,
}

impl Store {
    pub fn open(path: impl AsRef<Path>) -> Result<Self, DomainError> {
        if let Some(parent) = path.as_ref().parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| DomainError::Internal(format!("create db dir failed: {e}")))?;
        }
        let conn = Connection::open(path)
            .map_err(|e| DomainError::Internal(format!("sqlite open failed: {e}")))?;
        Self::init_connection(conn)
    }

    pub fn open_in_memory() -> Result<Self, DomainError> {
        let conn = Connection::open_in_memory()
            .map_err(|e| DomainError::Internal(format!("sqlite memory open failed: {e}")))?;
        Self::init_connection(conn)
    }

    fn init_connection(conn: Connection) -> Result<Self, DomainError> {
        conn.pragma_update(None, "journal_mode", "WAL")
            .map_err(|e| DomainError::Internal(format!("pragma wal failed: {e}")))?;
        conn.pragma_update(None, "foreign_keys", "ON")
            .map_err(|e| DomainError::Internal(format!("pragma foreign_keys failed: {e}")))?;
        conn.pragma_update(None, "synchronous", "NORMAL")
            .map_err(|e| DomainError::Internal(format!("pragma synchronous failed: {e}")))?;
        conn.busy_timeout(Duration::from_secs(5))
            .map_err(|e| DomainError::Internal(format!("busy_timeout failed: {e}")))?;

        conn.execute_batch(MIGRATION_001)
            .map_err(|e| DomainError::Internal(format!("migration 001 failed: {e}")))?;
        conn.execute(
            "INSERT OR IGNORE INTO schema_migrations (version, applied_at) VALUES (?1, ?2)",
            params![1, Utc::now().to_rfc3339()],
        )
        .map_err(|e| DomainError::Internal(format!("record migration failed: {e}")))?;

        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
        })
    }

    /// Safe online SQLite backup using SQLite's native Backup API (§18.2).
    pub fn backup_to(&self, dest_path: impl AsRef<Path>) -> Result<(), DomainError> {
        let guard = self
            .conn
            .lock()
            .map_err(|_| DomainError::Internal("db lock poisoned".into()))?;
        let mut dst = Connection::open(dest_path)
            .map_err(|e| DomainError::Internal(format!("open backup target failed: {e}")))?;
        let backup = Backup::new(&guard, &mut dst)
            .map_err(|e| DomainError::Internal(format!("init sqlite backup failed: {e}")))?;
        backup
            .run_to_completion(64, Duration::from_millis(5), None)
            .map_err(|e| DomainError::Internal(format!("sqlite backup failed: {e}")))?;
        Ok(())
    }

    fn map_err(e: rusqlite::Error) -> DomainError {
        DomainError::Internal(format!("sqlite error: {e}"))
    }

    // ================= Projects & Members =================

    pub fn insert_project(
        &self,
        project: &Project,
        config: &ProjectConfig,
    ) -> Result<(), DomainError> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| DomainError::Internal("lock".into()))?;
        let config_json =
            serde_json::to_string(config).map_err(|e| DomainError::Serialization(e.to_string()))?;
        conn.execute(
            "INSERT INTO projects (id, name, repo_id, local_path, common_branch, accepted_commit, policy_hash, coordinator_epoch, state_revision, dispatch_stopped, stop_reason, config_json, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
            params![
                project.id.as_str(),
                &project.name,
                &project.repo_id,
                &project.local_path,
                &project.common_branch,
                &project.accepted_commit,
                project.policy_hash.as_str(),
                project.coordinator_epoch as i64,
                project.state_revision as i64,
                if project.dispatch_stopped { 1 } else { 0 },
                &project.stop_reason,
                config_json,
                project.created_at.to_rfc3339(),
            ],
        )
        .map_err(Self::map_err)?;
        Ok(())
    }

    pub fn get_project(
        &self,
        project_id: &ProjectId,
    ) -> Result<(Project, ProjectConfig), DomainError> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| DomainError::Internal("lock".into()))?;
        let row = conn
            .query_row(
                "SELECT id, name, repo_id, local_path, common_branch, accepted_commit, policy_hash, coordinator_epoch, state_revision, dispatch_stopped, stop_reason, config_json, created_at
                 FROM projects WHERE id = ?1",
                params![project_id.as_str()],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, Option<String>>(2)?,
                        r.get::<_, Option<String>>(3)?,
                        r.get::<_, String>(4)?,
                        r.get::<_, String>(5)?,
                        r.get::<_, String>(6)?,
                        r.get::<_, i64>(7)?,
                        r.get::<_, i64>(8)?,
                        r.get::<_, i64>(9)?,
                        r.get::<_, Option<String>>(10)?,
                        r.get::<_, String>(11)?,
                        r.get::<_, String>(12)?,
                    ))
                },
            )
            .optional()
            .map_err(Self::map_err)?
            .ok_or_else(|| DomainError::NotFound(format!("project {project_id}")))?;

        let cfg: ProjectConfig =
            serde_json::from_str(&row.11).map_err(|e| DomainError::Serialization(e.to_string()))?;
        let created_at = chrono::DateTime::parse_from_rfc3339(&row.12)
            .map_err(|e| DomainError::Serialization(e.to_string()))?
            .with_timezone(&Utc);
        let project = Project {
            id: ProjectId::from_raw(row.0),
            name: row.1,
            repo_id: row.2,
            local_path: row.3,
            common_branch: row.4,
            accepted_commit: row.5,
            policy_hash: Sha256Hash(row.6),
            coordinator_epoch: row.7 as u64,
            state_revision: row.8 as u64,
            dispatch_stopped: row.9 != 0,
            stop_reason: row.10,
            created_at,
        };
        Ok((project, cfg))
    }

    pub fn list_projects(&self) -> Result<Vec<Project>, DomainError> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| DomainError::Internal("lock".into()))?;
        let mut stmt = conn
            .prepare("SELECT id, name, repo_id, local_path, common_branch, accepted_commit, policy_hash, coordinator_epoch, state_revision, dispatch_stopped, stop_reason, created_at FROM projects ORDER BY created_at DESC")
            .map_err(Self::map_err)?;
        let rows = stmt
            .query_map([], |r| {
                let created_str: String = r.get(11)?;
                let created_at = chrono::DateTime::parse_from_rfc3339(&created_str)
                    .map(|dt| dt.with_timezone(&Utc))
                    .unwrap_or_else(|_| Utc::now());
                Ok(Project {
                    id: ProjectId::from_raw(r.get::<_, String>(0)?),
                    name: r.get(1)?,
                    repo_id: r.get(2)?,
                    local_path: r.get(3)?,
                    common_branch: r.get(4)?,
                    accepted_commit: r.get(5)?,
                    policy_hash: Sha256Hash(r.get(6)?),
                    coordinator_epoch: r.get::<_, i64>(7)? as u64,
                    state_revision: r.get::<_, i64>(8)? as u64,
                    dispatch_stopped: r.get::<_, i64>(9)? != 0,
                    stop_reason: r.get(10)?,
                    created_at,
                })
            })
            .map_err(Self::map_err)?;
        let mut out = Vec::new();
        for item in rows {
            out.push(item.map_err(Self::map_err)?);
        }
        Ok(out)
    }

    pub fn update_project(
        &self,
        project: &Project,
        config: &ProjectConfig,
    ) -> Result<(), DomainError> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| DomainError::Internal("lock".into()))?;
        let config_json =
            serde_json::to_string(config).map_err(|e| DomainError::Serialization(e.to_string()))?;
        conn.execute(
            "UPDATE projects SET name=?2, repo_id=?3, local_path=?4, accepted_commit=?5, policy_hash=?6, coordinator_epoch=?7, state_revision=?8, dispatch_stopped=?9, stop_reason=?10, config_json=?11 WHERE id=?1",
            params![
                project.id.as_str(),
                &project.name,
                &project.repo_id,
                &project.local_path,
                &project.accepted_commit,
                project.policy_hash.as_str(),
                project.coordinator_epoch as i64,
                project.state_revision as i64,
                if project.dispatch_stopped { 1 } else { 0 },
                &project.stop_reason,
                config_json,
            ],
        )
        .map_err(Self::map_err)?;
        Ok(())
    }

    pub fn upsert_member(&self, member: &Member) -> Result<(), DomainError> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| DomainError::Internal("lock".into()))?;
        let roles_json = serde_json::to_string(&member.roles)
            .map_err(|e| DomainError::Serialization(e.to_string()))?;
        let status = serde_json::to_string(&member.status)
            .map_err(|e| DomainError::Serialization(e.to_string()))?;
        conn.execute(
            "INSERT INTO members (id, project_id, external_identity, display_name, roles_json, status, joined_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT(id) DO UPDATE SET roles_json=excluded.roles_json, status=excluded.status, display_name=excluded.display_name",
            params![
                member.id.as_str(),
                member.project_id.as_str(),
                &member.external_identity,
                &member.display_name,
                roles_json,
                status,
                member.joined_at.to_rfc3339(),
            ],
        )
        .map_err(Self::map_err)?;
        Ok(())
    }

    pub fn get_member(
        &self,
        project_id: &ProjectId,
        member_id: &MemberId,
    ) -> Result<Option<Member>, DomainError> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| DomainError::Internal("lock".into()))?;
        let row = conn
            .query_row(
                "SELECT id, project_id, external_identity, display_name, roles_json, status, joined_at
                 FROM members WHERE project_id = ?1 AND id = ?2",
                params![project_id.as_str(), member_id.as_str()],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                        r.get::<_, String>(4)?,
                        r.get::<_, String>(5)?,
                        r.get::<_, String>(6)?,
                    ))
                },
            )
            .optional()
            .map_err(Self::map_err)?;
        match row {
            None => Ok(None),
            Some(r) => {
                let roles: Vec<Role> = serde_json::from_str(&r.4)
                    .map_err(|e| DomainError::Serialization(e.to_string()))?;
                let status: MemberStatus = serde_json::from_str(&r.5)
                    .map_err(|e| DomainError::Serialization(e.to_string()))?;
                let joined_at = chrono::DateTime::parse_from_rfc3339(&r.6)
                    .map_err(|e| DomainError::Serialization(e.to_string()))?
                    .with_timezone(&Utc);
                Ok(Some(Member {
                    id: MemberId::from_raw(r.0),
                    project_id: ProjectId::from_raw(r.1),
                    external_identity: r.2,
                    display_name: r.3,
                    roles,
                    status,
                    joined_at,
                }))
            }
        }
    }

    pub fn list_members(&self, project_id: &ProjectId) -> Result<Vec<Member>, DomainError> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| DomainError::Internal("lock".into()))?;
        let mut stmt = conn
            .prepare("SELECT id, project_id, external_identity, display_name, roles_json, status, joined_at FROM members WHERE project_id = ?1")
            .map_err(Self::map_err)?;
        let rows = stmt
            .query_map(params![project_id.as_str()], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, String>(5)?,
                    r.get::<_, String>(6)?,
                ))
            })
            .map_err(Self::map_err)?;
        let mut out = Vec::new();
        for row in rows {
            let r = row.map_err(Self::map_err)?;
            let roles: Vec<Role> = serde_json::from_str(&r.4)
                .map_err(|e| DomainError::Serialization(e.to_string()))?;
            let status: MemberStatus = serde_json::from_str(&r.5)
                .map_err(|e| DomainError::Serialization(e.to_string()))?;
            let joined_at = chrono::DateTime::parse_from_rfc3339(&r.6)
                .map_err(|e| DomainError::Serialization(e.to_string()))?
                .with_timezone(&Utc);
            out.push(Member {
                id: MemberId::from_raw(r.0),
                project_id: ProjectId::from_raw(r.1),
                external_identity: r.2,
                display_name: r.3,
                roles,
                status,
                joined_at,
            });
        }
        Ok(out)
    }

    // ================= Auth Tokens (Team Mode) =================

    pub fn insert_auth_token(&self, rec: &AuthTokenRecord) -> Result<(), DomainError> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| DomainError::Internal("lock".into()))?;
        let kind_str = serde_json::to_string(&rec.actor_kind)
            .map_err(|e| DomainError::Serialization(e.to_string()))?;
        let scopes_json = serde_json::to_string(&rec.scopes)
            .map_err(|e| DomainError::Serialization(e.to_string()))?;
        conn.execute(
            "INSERT INTO auth_tokens (token_sha256, project_id, actor_kind, actor_id, scopes_json, revoked, created_at, expires_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                rec.token_sha256.as_str(),
                rec.project_id.as_str(),
                kind_str,
                &rec.actor_id,
                scopes_json,
                if rec.revoked { 1 } else { 0 },
                rec.created_at.to_rfc3339(),
                rec.expires_at.to_rfc3339(),
            ],
        )
        .map_err(Self::map_err)?;
        Ok(())
    }

    pub fn verify_bearer_token(
        &self,
        raw_token: &str,
        now: Timestamp,
    ) -> Result<AuthTokenRecord, DomainError> {
        let digest = sha256_bytes(raw_token.as_bytes());
        let conn = self
            .conn
            .lock()
            .map_err(|_| DomainError::Internal("lock".into()))?;
        let row = conn
            .query_row(
                "SELECT token_sha256, project_id, actor_kind, actor_id, scopes_json, revoked, created_at, expires_at
                 FROM auth_tokens WHERE token_sha256 = ?1",
                params![digest.as_str()],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                        r.get::<_, String>(4)?,
                        r.get::<_, i64>(5)?,
                        r.get::<_, String>(6)?,
                        r.get::<_, String>(7)?,
                    ))
                },
            )
            .optional()
            .map_err(Self::map_err)?
            .ok_or_else(|| DomainError::PermissionDenied("invalid authentication token".into()))?;

        let revoked = row.5 != 0;
        let expires_at = chrono::DateTime::parse_from_rfc3339(&row.7)
            .map_err(|e| DomainError::Serialization(e.to_string()))?
            .with_timezone(&Utc);
        if revoked {
            return Err(DomainError::PermissionDenied(
                "authentication token revoked".into(),
            ));
        }
        if expires_at <= now {
            return Err(DomainError::PermissionDenied(
                "authentication token expired".into(),
            ));
        }
        let actor_kind: ActorKind =
            serde_json::from_str(&row.2).map_err(|e| DomainError::Serialization(e.to_string()))?;
        let scopes: Vec<String> =
            serde_json::from_str(&row.4).map_err(|e| DomainError::Serialization(e.to_string()))?;
        let created_at = chrono::DateTime::parse_from_rfc3339(&row.6)
            .map_err(|e| DomainError::Serialization(e.to_string()))?
            .with_timezone(&Utc);
        Ok(AuthTokenRecord {
            token_sha256: Sha256Hash(row.0),
            project_id: ProjectId::from_raw(row.1),
            actor_kind,
            actor_id: row.3,
            scopes,
            revoked,
            created_at,
            expires_at,
        })
    }

    pub fn revoke_tokens_for_actor(
        &self,
        project_id: &ProjectId,
        actor_id: &str,
    ) -> Result<usize, DomainError> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| DomainError::Internal("lock".into()))?;
        conn.execute(
            "UPDATE auth_tokens SET revoked = 1 WHERE project_id = ?1 AND actor_id = ?2",
            params![project_id.as_str(), actor_id],
        )
        .map_err(Self::map_err)
    }

    // ================= Tasks, Approvals, Workers =================

    pub fn upsert_task(&self, task: &Task) -> Result<(), DomainError> {
        let mut conn = self
            .conn
            .lock()
            .map_err(|_| DomainError::Internal("lock".into()))?;
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(Self::map_err)?;
        let data_json =
            serde_json::to_string(task).map_err(|e| DomainError::Serialization(e.to_string()))?;
        let state_str = format!("{:?}", task.state);
        tx.execute(
            "INSERT INTO tasks (id, project_id, alias, state, revision, owner_member_id, data_json, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
             ON CONFLICT(id) DO UPDATE SET state=excluded.state, revision=excluded.revision, data_json=excluded.data_json, updated_at=excluded.updated_at",
            params![
                task.id.as_str(),
                task.project_id.as_str(),
                &task.alias,
                state_str,
                task.revision as i64,
                task.owner_member_id.as_str(),
                data_json,
                task.created_at.to_rfc3339(),
                task.updated_at.to_rfc3339(),
            ],
        )
        .map_err(Self::map_err)?;

        tx.execute(
            "DELETE FROM task_dependencies WHERE task_id = ?1",
            params![task.id.as_str()],
        )
        .map_err(Self::map_err)?;
        for dep in &task.depends_on {
            tx.execute(
                "INSERT INTO task_dependencies (task_id, depends_on_task_id) VALUES (?1, ?2)",
                params![task.id.as_str(), dep.as_str()],
            )
            .map_err(Self::map_err)?;
        }
        tx.commit().map_err(Self::map_err)?;
        Ok(())
    }

    pub fn get_task(&self, task_id: &TaskId) -> Result<Task, DomainError> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| DomainError::Internal("lock".into()))?;
        let data_json: String = conn
            .query_row(
                "SELECT data_json FROM tasks WHERE id = ?1",
                params![task_id.as_str()],
                |r| r.get(0),
            )
            .optional()
            .map_err(Self::map_err)?
            .ok_or_else(|| DomainError::NotFound(format!("task {task_id}")))?;
        serde_json::from_str(&data_json).map_err(|e| DomainError::Serialization(e.to_string()))
    }

    pub fn list_tasks(&self, project_id: &ProjectId) -> Result<Vec<Task>, DomainError> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| DomainError::Internal("lock".into()))?;
        let mut stmt = conn
            .prepare("SELECT data_json FROM tasks WHERE project_id = ?1 ORDER BY created_at ASC")
            .map_err(Self::map_err)?;
        let rows = stmt
            .query_map(params![project_id.as_str()], |r| r.get::<_, String>(0))
            .map_err(Self::map_err)?;
        let mut out = Vec::new();
        for r in rows {
            let s = r.map_err(Self::map_err)?;
            out.push(
                serde_json::from_str(&s).map_err(|e| DomainError::Serialization(e.to_string()))?,
            );
        }
        Ok(out)
    }

    pub fn upsert_worker(&self, worker: &WorkerOffer) -> Result<(), DomainError> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| DomainError::Internal("lock".into()))?;
        let data_json =
            serde_json::to_string(worker).map_err(|e| DomainError::Serialization(e.to_string()))?;
        let state_str = format!("{:?}", worker.state);
        conn.execute(
            "INSERT INTO workers (worker_id, project_id, owner_member_id, state, active_jobs, max_concurrent_jobs, data_json, last_heartbeat)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
             ON CONFLICT(worker_id) DO UPDATE SET state=excluded.state, active_jobs=excluded.active_jobs, data_json=excluded.data_json, last_heartbeat=excluded.last_heartbeat",
            params![
                worker.worker_id.as_str(),
                worker.project_id.as_str(),
                worker.owner_member_id.as_str(),
                state_str,
                worker.active_jobs as i64,
                worker.max_concurrent_jobs as i64,
                data_json,
                worker.last_heartbeat.to_rfc3339(),
            ],
        )
        .map_err(Self::map_err)?;
        Ok(())
    }

    pub fn list_workers(&self, project_id: &ProjectId) -> Result<Vec<WorkerOffer>, DomainError> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| DomainError::Internal("lock".into()))?;
        let mut stmt = conn
            .prepare("SELECT data_json FROM workers WHERE project_id = ?1")
            .map_err(Self::map_err)?;
        let rows = stmt
            .query_map(params![project_id.as_str()], |r| r.get::<_, String>(0))
            .map_err(Self::map_err)?;
        let mut out = Vec::new();
        for r in rows {
            let s = r.map_err(Self::map_err)?;
            out.push(
                serde_json::from_str(&s).map_err(|e| DomainError::Serialization(e.to_string()))?,
            );
        }
        Ok(out)
    }

    pub fn insert_approval(&self, approval: &Approval) -> Result<(), DomainError> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| DomainError::Internal("lock".into()))?;
        let data_json = serde_json::to_string(approval)
            .map_err(|e| DomainError::Serialization(e.to_string()))?;
        conn.execute(
            "INSERT INTO approvals (id, project_id, actor_member_id, action, target_id, target_revision, payload_hash, status, data_json, created_at, expires_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
             ON CONFLICT(id) DO UPDATE SET status=excluded.status, data_json=excluded.data_json",
            params![
                approval.id.as_str(),
                approval.project_id.as_str(),
                approval.actor_member_id.as_str(),
                format!("{:?}", approval.action),
                &approval.target_id,
                approval.target_revision as i64,
                approval.payload_hash.as_str(),
                format!("{:?}", approval.status),
                data_json,
                approval.created_at.to_rfc3339(),
                approval.expires_at.to_rfc3339(),
            ],
        )
        .map_err(Self::map_err)?;
        Ok(())
    }

    pub fn find_approvals_for_target(
        &self,
        project_id: &ProjectId,
        target_id: &str,
    ) -> Result<Vec<Approval>, DomainError> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| DomainError::Internal("lock".into()))?;
        let mut stmt = conn
            .prepare("SELECT data_json FROM approvals WHERE project_id = ?1 AND target_id = ?2 ORDER BY created_at DESC")
            .map_err(Self::map_err)?;
        let rows = stmt
            .query_map(params![project_id.as_str(), target_id], |r| {
                r.get::<_, String>(0)
            })
            .map_err(Self::map_err)?;
        let mut out = Vec::new();
        for r in rows {
            let s = r.map_err(Self::map_err)?;
            out.push(
                serde_json::from_str(&s).map_err(|e| DomainError::Serialization(e.to_string()))?,
            );
        }
        Ok(out)
    }

    // ================= Budget Accounts & Atomic Reservations (§11.3, INV-13) =================

    pub fn upsert_budget_account(&self, acc: &BudgetAccount) -> Result<(), DomainError> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| DomainError::Internal("lock".into()))?;
        let scope_str = serde_json::to_string(&acc.scope)
            .map_err(|e| DomainError::Serialization(e.to_string()))?;
        let dim_str = acc.dimension.to_string();
        let qual_str = serde_json::to_string(&acc.quality)
            .map_err(|e| DomainError::Serialization(e.to_string()))?;
        conn.execute(
            "INSERT INTO budget_accounts (id, project_id, owner_member_id, scope, dimension, limit_amount, committed_actual, active_reserved, unreconciled_hold, quality, frozen_overrun, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)
             ON CONFLICT(id) DO UPDATE SET limit_amount=excluded.limit_amount, quality=excluded.quality, frozen_overrun=excluded.frozen_overrun, updated_at=excluded.updated_at",
            params![
                acc.id.as_str(),
                acc.project_id.as_str(),
                acc.owner_member_id.as_ref().map(|m| m.as_str()),
                scope_str,
                dim_str,
                acc.limit_amount.map(|v| v as i64),
                acc.committed_actual as i64,
                acc.active_reserved as i64,
                acc.unreconciled_hold as i64,
                qual_str,
                if acc.frozen_overrun { 1 } else { 0 },
                acc.updated_at.to_rfc3339(),
            ],
        )
        .map_err(Self::map_err)?;
        Ok(())
    }

    pub fn list_budget_accounts(
        &self,
        project_id: &ProjectId,
    ) -> Result<Vec<BudgetAccount>, DomainError> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| DomainError::Internal("lock".into()))?;
        let mut stmt = conn
            .prepare("SELECT id, project_id, owner_member_id, scope, dimension, limit_amount, committed_actual, active_reserved, unreconciled_hold, quality, frozen_overrun, updated_at FROM budget_accounts WHERE project_id = ?1")
            .map_err(Self::map_err)?;
        let rows = stmt
            .query_map(params![project_id.as_str()], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, Option<String>>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, Option<i64>>(5)?,
                    r.get::<_, i64>(6)?,
                    r.get::<_, i64>(7)?,
                    r.get::<_, i64>(8)?,
                    r.get::<_, String>(9)?,
                    r.get::<_, i64>(10)?,
                    r.get::<_, String>(11)?,
                ))
            })
            .map_err(Self::map_err)?;
        let mut out = Vec::new();
        for row in rows {
            let r = row.map_err(Self::map_err)?;
            let scope: BudgetScope = serde_json::from_str(&r.3)
                .map_err(|e| DomainError::Serialization(e.to_string()))?;
            let dim: BudgetDimension = serde_json::from_str(&format!("\"{}\"", r.4))
                .map_err(|e| DomainError::Serialization(e.to_string()))?;
            let quality: ObservationQuality = serde_json::from_str(&r.9)
                .map_err(|e| DomainError::Serialization(e.to_string()))?;
            let updated_at = chrono::DateTime::parse_from_rfc3339(&r.11)
                .map_err(|e| DomainError::Serialization(e.to_string()))?
                .with_timezone(&Utc);
            out.push(BudgetAccount {
                id: BudgetAccountId::from_raw(r.0),
                project_id: ProjectId::from_raw(r.1),
                owner_member_id: r.2.map(MemberId::from_raw),
                scope,
                dimension: dim,
                limit_amount: r.5.map(|v| v as u64),
                committed_actual: r.6 as u64,
                active_reserved: r.7 as u64,
                unreconciled_hold: r.8 as u64,
                quality,
                frozen_overrun: r.10 != 0,
                updated_at,
            });
        }
        Ok(out)
    }

    /// Atomic `BEGIN IMMEDIATE` reservation + worker slot acquisition + fenced lease issuance (§11.3, INV-13).
    pub fn reserve_and_issue_lease(
        &self,
        req: LeaseReservationRequest,
    ) -> Result<LeaseReservationResult, DomainError> {
        let mut conn = self
            .conn
            .lock()
            .map_err(|_| DomainError::Internal("lock".into()))?;
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(Self::map_err)?;

        // 1. Check project dispatch stop and fetch coordinator epoch
        let (epoch, dispatch_stopped): (i64, i64) = tx
            .query_row(
                "SELECT coordinator_epoch, dispatch_stopped FROM projects WHERE id = ?1",
                params![req.project_id.as_str()],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .map_err(Self::map_err)?
            .ok_or_else(|| DomainError::NotFound(format!("project {}", req.project_id)))?;

        if dispatch_stopped != 0 {
            return Err(DomainError::DispatchStopped(
                "cannot reserve lease while project dispatch is stopped (INV-10)".into(),
            ));
        }

        // 2. Load and validate task revision + Ready state
        let task_json: String = tx
            .query_row(
                "SELECT data_json FROM tasks WHERE id = ?1 AND project_id = ?2",
                params![req.task_id.as_str(), req.project_id.as_str()],
                |r| r.get(0),
            )
            .optional()
            .map_err(Self::map_err)?
            .ok_or_else(|| DomainError::NotFound(format!("task {}", req.task_id)))?;
        let mut task: Task = serde_json::from_str(&task_json)
            .map_err(|e| DomainError::Serialization(e.to_string()))?;
        if task.revision != req.expected_task_revision {
            return Err(DomainError::StaleRevision {
                expected: req.expected_task_revision,
                actual: task.revision,
            });
        }
        if task.state != TaskState::Ready {
            return Err(DomainError::InvalidTransition {
                from: format!("{:?}", task.state),
                to: "Reserved".into(),
                reason: "task must be Ready before reserving a lease".into(),
            });
        }

        // 3. Check worker capacity atomically
        let worker_json: String = tx
            .query_row(
                "SELECT data_json FROM workers WHERE worker_id = ?1 AND project_id = ?2",
                params![req.worker_id.as_str(), req.project_id.as_str()],
                |r| r.get(0),
            )
            .optional()
            .map_err(Self::map_err)?
            .ok_or_else(|| DomainError::NotFound(format!("worker {}", req.worker_id)))?;
        let mut worker: WorkerOffer = serde_json::from_str(&worker_json)
            .map_err(|e| DomainError::Serialization(e.to_string()))?;
        if worker.state != WorkerState::Online {
            return Err(DomainError::Conflict(format!(
                "worker {} is {:?}, not Online",
                worker.worker_id, worker.state
            )));
        }
        if worker.active_jobs >= worker.max_concurrent_jobs {
            return Err(DomainError::Conflict(format!(
                "worker {} at max concurrency ({}/{})",
                worker.worker_id, worker.active_jobs, worker.max_concurrent_jobs
            )));
        }

        // 4. Validate and reserve each requested budget account/dimension
        for (acc_id, dim, requested) in &req.budget_requests {
            let row = tx
                .query_row(
                    "SELECT limit_amount, committed_actual, active_reserved, unreconciled_hold, quality, frozen_overrun
                     FROM budget_accounts WHERE id = ?1 AND project_id = ?2",
                    params![acc_id.as_str(), req.project_id.as_str()],
                    |r| {
                        Ok((
                            r.get::<_, Option<i64>>(0)?,
                            r.get::<_, i64>(1)?,
                            r.get::<_, i64>(2)?,
                            r.get::<_, i64>(3)?,
                            r.get::<_, String>(4)?,
                            r.get::<_, i64>(5)?,
                        ))
                    },
                )
                .optional()
                .map_err(Self::map_err)?
                .ok_or_else(|| DomainError::NotFound(format!("budget account {acc_id}")))?;

            let quality: ObservationQuality = serde_json::from_str(&row.4)
                .map_err(|e| DomainError::Serialization(e.to_string()))?;
            if row.5 != 0 {
                return Err(DomainError::BudgetExceeded {
                    dimension: dim.to_string(),
                    requested: *requested,
                    available: 0,
                });
            }
            if req.unattended
                && (row.0.is_none()
                    || matches!(
                        quality,
                        ObservationQuality::Unknown | ObservationQuality::Stale
                    ))
            {
                return Err(DomainError::BudgetUnknown {
                    dimension: dim.to_string(),
                    reason: "unknown/stale budget blocks unattended dispatch (INV-07)".into(),
                });
            }
            let limit = match row.0 {
                Some(l) => l as u64,
                None => {
                    return Err(DomainError::BudgetUnknown {
                        dimension: dim.to_string(),
                        reason: "unset budget limit requires explicit authorization".into(),
                    });
                }
            };
            let committed = row.1 as u64;
            let active = row.2 as u64;
            let hold = row.3 as u64;
            let used = committed
                .checked_add(active)
                .and_then(|v| v.checked_add(hold))
                .ok_or_else(|| DomainError::Validation("budget integer overflow".into()))?;
            let available = limit.saturating_sub(used);
            if *requested > available {
                return Err(DomainError::BudgetExceeded {
                    dimension: dim.to_string(),
                    requested: *requested,
                    available,
                });
            }
            let new_active = active
                .checked_add(*requested)
                .ok_or_else(|| DomainError::Validation("reservation overflow".into()))?;
            tx.execute(
                "UPDATE budget_accounts SET active_reserved = ?1, updated_at = ?2 WHERE id = ?3",
                params![new_active as i64, req.now.to_rfc3339(), acc_id.as_str()],
            )
            .map_err(Self::map_err)?;
        }

        // 5. Issue monotonic fence token, attempt, and lease
        let max_fence: i64 = tx
            .query_row(
                "SELECT COALESCE(MAX(fence_token), 0) FROM leases WHERE project_id = ?1",
                params![req.project_id.as_str()],
                |r| r.get(0),
            )
            .map_err(Self::map_err)?;
        let fence_token = (max_fence + 1) as u64;
        let attempt_no = task.attempts_used + 1;
        let attempt_id = AttemptId::new();
        let lease_id = LeaseId::new();

        let attempt = Attempt {
            id: attempt_id.clone(),
            task_id: task.id.clone(),
            task_revision: task.revision,
            worker_id: req.worker_id.clone(),
            adapter_id: req.adapter_id.clone(),
            lease_id: lease_id.clone(),
            attempt_no,
            fence_token,
            status: AttemptStatus::Reserved,
            started_at: None,
            ended_at: None,
            terminal_reason: None,
            process_identity: None,
        };
        let lease = Lease {
            id: lease_id.clone(),
            project_id: req.project_id.clone(),
            attempt_id: attempt_id.clone(),
            worker_id: req.worker_id.clone(),
            coordinator_epoch: epoch as u64,
            fence_token,
            scope_hash: req.scope_hash,
            issued_at: req.now,
            deadline_utc: req.now + chrono::Duration::seconds(req.lease_duration_secs),
            state: LeaseState::Active,
        };

        tx.execute(
            "INSERT INTO attempts (id, project_id, task_id, task_revision, worker_id, lease_id, attempt_no, fence_token, status, data_json)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![
                attempt.id.as_str(),
                req.project_id.as_str(),
                attempt.task_id.as_str(),
                attempt.task_revision as i64,
                attempt.worker_id.as_str(),
                attempt.lease_id.as_str(),
                attempt.attempt_no as i64,
                attempt.fence_token as i64,
                format!("{:?}", attempt.status),
                serde_json::to_string(&attempt).map_err(|e| DomainError::Serialization(e.to_string()))?,
            ],
        )
        .map_err(Self::map_err)?;

        tx.execute(
            "INSERT INTO leases (id, project_id, attempt_id, worker_id, coordinator_epoch, fence_token, scope_hash, issued_at, deadline_utc, state)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![
                lease.id.as_str(),
                lease.project_id.as_str(),
                lease.attempt_id.as_str(),
                lease.worker_id.as_str(),
                lease.coordinator_epoch as i64,
                lease.fence_token as i64,
                lease.scope_hash.as_str(),
                lease.issued_at.to_rfc3339(),
                lease.deadline_utc.to_rfc3339(),
                format!("{:?}", lease.state),
            ],
        )
        .map_err(Self::map_err)?;

        let mut reservations = Vec::with_capacity(req.budget_requests.len());
        for (acc_id, dim, requested) in req.budget_requests {
            let res = Reservation {
                id: ReservationId::new(),
                project_id: req.project_id.clone(),
                attempt_id: attempt_id.clone(),
                account_id: acc_id,
                dimension: dim,
                reserved_amount: requested,
                actual_amount: None,
                status: ReservationStatus::Active,
                created_at: req.now,
            };
            tx.execute(
                "INSERT INTO reservations (id, project_id, attempt_id, account_id, dimension, reserved_amount, actual_amount, status, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, NULL, ?7, ?8)",
                params![
                    res.id.as_str(),
                    res.project_id.as_str(),
                    res.attempt_id.as_str(),
                    res.account_id.as_str(),
                    res.dimension.to_string(),
                    res.reserved_amount as i64,
                    format!("{:?}", res.status),
                    res.created_at.to_rfc3339(),
                ],
            )
            .map_err(Self::map_err)?;
            reservations.push(res);
        }

        // 6. Update task state -> Reserved and worker active_jobs += 1
        task.attempts_used = attempt_no;
        transition_task(
            &mut task,
            req.expected_task_revision,
            TaskState::Reserved,
            req.now,
        )?;
        tx.execute(
            "UPDATE tasks SET state = ?1, revision = ?2, data_json = ?3, updated_at = ?4 WHERE id = ?5",
            params![
                format!("{:?}", task.state),
                task.revision as i64,
                serde_json::to_string(&task).map_err(|e| DomainError::Serialization(e.to_string()))?,
                req.now.to_rfc3339(),
                task.id.as_str(),
            ],
        )
        .map_err(Self::map_err)?;

        worker.active_jobs += 1;
        tx.execute(
            "UPDATE workers SET active_jobs = ?1, data_json = ?2 WHERE worker_id = ?3",
            params![
                worker.active_jobs as i64,
                serde_json::to_string(&worker)
                    .map_err(|e| DomainError::Serialization(e.to_string()))?,
                worker.worker_id.as_str(),
            ],
        )
        .map_err(Self::map_err)?;

        // 7. Append durable event + outbox in same transaction (§18.4)
        let mut payload = BTreeMap::new();
        payload.insert("attempt_id".into(), serde_json::json!(attempt.id.as_str()));
        payload.insert("lease_id".into(), serde_json::json!(lease.id.as_str()));
        payload.insert("fence_token".into(), serde_json::json!(lease.fence_token));
        let event = Self::append_event_tx(
            &tx,
            &req.project_id,
            task.id.as_str(),
            Actor::coordinator(),
            "lease.reserved",
            req.now,
            payload,
        )?;
        tx.execute(
            "INSERT INTO outbox (id, project_id, kind, payload_json, status, attempts, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, 'pending', 0, ?5, ?5)",
            params![
                EventId::new().as_str(),
                req.project_id.as_str(),
                "dispatch.attempt",
                serde_json::to_string(&attempt).map_err(|e| DomainError::Serialization(e.to_string()))?,
                req.now.to_rfc3339(),
            ],
        )
        .map_err(Self::map_err)?;

        tx.commit().map_err(Self::map_err)?;
        Ok(LeaseReservationResult {
            attempt,
            lease,
            reservations,
            event,
        })
    }

    /// Reconciles actual usage for an attempt with fencing & idempotency (§11.3, INV-13).
    pub fn reconcile_attempt_usage(&self, req: ReconcileUsageRequest) -> Result<bool, DomainError> {
        let mut conn = self
            .conn
            .lock()
            .map_err(|_| DomainError::Internal("lock".into()))?;
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(Self::map_err)?;

        // Idempotency check
        let already: Option<String> = tx
            .query_row(
                "SELECT id FROM usage_events WHERE project_id = ?1 AND idempotency_key = ?2",
                params![req.project_id.as_str(), &req.idempotency_key],
                |r| r.get(0),
            )
            .optional()
            .map_err(Self::map_err)?;
        if already.is_some() {
            return Ok(false);
        }

        // Verify fence token against lease
        let (lease_fence, lease_state, worker_id): (i64, String, String) = tx
            .query_row(
                "SELECT fence_token, state, worker_id FROM leases WHERE attempt_id = ?1 AND project_id = ?2",
                params![req.attempt_id.as_str(), req.project_id.as_str()],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()
            .map_err(Self::map_err)?
            .ok_or_else(|| DomainError::NotFound(format!("lease for attempt {}", req.attempt_id)))?;

        if lease_fence as u64 != req.fence_token {
            return Err(DomainError::LeaseExpired(format!(
                "stale fence token {} != current {} (INV-13)",
                req.fence_token, lease_fence
            )));
        }
        if lease_state == "Revoked" || lease_state == "Expired" {
            return Err(DomainError::LeaseExpired(format!(
                "lease for attempt {} is {lease_state}; stale completion rejected",
                req.attempt_id
            )));
        }

        for (acc_id, dim, actual, quality) in &req.observed_usage {
            let res_row: Option<(String, i64)> = tx
                .query_row(
                    "SELECT id, reserved_amount FROM reservations WHERE attempt_id = ?1 AND account_id = ?2 AND dimension = ?3",
                    params![req.attempt_id.as_str(), acc_id.as_str(), dim.to_string()],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()
                .map_err(Self::map_err)?;

            let reserved = res_row.as_ref().map(|(_, amt)| *amt as u64).unwrap_or(0);
            let (limit_opt, committed, active, hold): (Option<i64>, i64, i64, i64) = tx
                .query_row(
                    "SELECT limit_amount, committed_actual, active_reserved, unreconciled_hold FROM budget_accounts WHERE id = ?1",
                    params![acc_id.as_str()],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
                )
                .map_err(Self::map_err)?;

            let new_active = (active as u64).saturating_sub(reserved);
            let new_committed = (committed as u64).saturating_add(*actual);
            // If termination is NOT confirmed or quality is Unknown, retain uncertainty hold!
            let extra_hold =
                if !req.termination_confirmed || *quality == ObservationQuality::Unknown {
                    reserved.saturating_sub(*actual)
                } else {
                    0
                };
            let new_hold = (hold as u64).saturating_add(extra_hold);
            let overrun = limit_opt
                .map(|lim| new_committed.saturating_add(new_hold) > lim as u64)
                .unwrap_or(false)
                || (*actual > reserved && reserved > 0);

            tx.execute(
                "UPDATE budget_accounts SET committed_actual = ?1, active_reserved = ?2, unreconciled_hold = ?3, frozen_overrun = CASE WHEN ?4 = 1 THEN 1 ELSE frozen_overrun END, updated_at = ?5 WHERE id = ?6",
                params![
                    new_committed as i64,
                    new_active as i64,
                    new_hold as i64,
                    if overrun { 1 } else { 0 },
                    req.now.to_rfc3339(),
                    acc_id.as_str(),
                ],
            )
            .map_err(Self::map_err)?;

            if let Some((res_id, _)) = res_row {
                let next_status = if extra_hold > 0 {
                    "HeldUnknown"
                } else {
                    "Reconciled"
                };
                tx.execute(
                    "UPDATE reservations SET actual_amount = ?1, status = ?2 WHERE id = ?3",
                    params![*actual as i64, next_status, res_id],
                )
                .map_err(Self::map_err)?;
            }

            tx.execute(
                "INSERT INTO usage_events (id, project_id, attempt_id, account_id, idempotency_key, dimension, amount, quality, recorded_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                params![
                    EventId::new().as_str(),
                    req.project_id.as_str(),
                    req.attempt_id.as_str(),
                    acc_id.as_str(),
                    format!("{}:{}:{}", req.idempotency_key, acc_id, dim),
                    dim.to_string(),
                    *actual as i64,
                    serde_json::to_string(quality).map_err(|e| DomainError::Serialization(e.to_string()))?,
                    req.now.to_rfc3339(),
                ],
            )
            .map_err(Self::map_err)?;
        }

        // Release worker slot and close lease
        let next_lease = if req.termination_confirmed {
            "Completed"
        } else {
            "Revoked"
        };
        tx.execute(
            "UPDATE leases SET state = ?1 WHERE attempt_id = ?2",
            params![next_lease, req.attempt_id.as_str()],
        )
        .map_err(Self::map_err)?;

        if let Some(worker_json) = tx
            .query_row(
                "SELECT data_json FROM workers WHERE worker_id = ?1",
                params![&worker_id],
                |r| r.get::<_, String>(0),
            )
            .optional()
            .map_err(Self::map_err)?
        {
            if let Ok(mut w) = serde_json::from_str::<WorkerOffer>(&worker_json) {
                w.active_jobs = w.active_jobs.saturating_sub(1);
                tx.execute(
                    "UPDATE workers SET active_jobs = ?1, data_json = ?2 WHERE worker_id = ?3",
                    params![
                        w.active_jobs as i64,
                        serde_json::to_string(&w)
                            .map_err(|e| DomainError::Serialization(e.to_string()))?,
                        &worker_id,
                    ],
                )
                .map_err(Self::map_err)?;
            }
        }

        tx.commit().map_err(Self::map_err)?;
        Ok(true)
    }

    pub fn revoke_active_leases(
        &self,
        project_id: &ProjectId,
        task_filter: Option<&TaskId>,
    ) -> Result<Vec<Lease>, DomainError> {
        let mut conn = self
            .conn
            .lock()
            .map_err(|_| DomainError::Internal("lock".into()))?;
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(Self::map_err)?;

        let sql = if task_filter.is_some() {
            "SELECT l.id, l.project_id, l.attempt_id, l.worker_id, l.coordinator_epoch, l.fence_token, l.scope_hash, l.issued_at, l.deadline_utc
             FROM leases l JOIN attempts a ON l.attempt_id = a.id
             WHERE l.project_id = ?1 AND l.state = 'Active' AND a.task_id = ?2"
        } else {
            "SELECT id, project_id, attempt_id, worker_id, coordinator_epoch, fence_token, scope_hash, issued_at, deadline_utc
             FROM leases WHERE project_id = ?1 AND state = 'Active'"
        };

        let mut revoked = Vec::new();
        {
            let mut stmt = tx.prepare(sql).map_err(Self::map_err)?;
            let mut rows = if let Some(tid) = task_filter {
                stmt.query(params![project_id.as_str(), tid.as_str()])
            } else {
                stmt.query(params![project_id.as_str()])
            }
            .map_err(Self::map_err)?;

            while let Some(r) = rows.next().map_err(Self::map_err)? {
                let issued = chrono::DateTime::parse_from_rfc3339(
                    &r.get::<_, String>(7).map_err(Self::map_err)?,
                )
                .map_err(|e| DomainError::Serialization(e.to_string()))?
                .with_timezone(&Utc);
                let deadline = chrono::DateTime::parse_from_rfc3339(
                    &r.get::<_, String>(8).map_err(Self::map_err)?,
                )
                .map_err(|e| DomainError::Serialization(e.to_string()))?
                .with_timezone(&Utc);
                revoked.push(Lease {
                    id: LeaseId::from_raw(r.get::<_, String>(0).map_err(Self::map_err)?),
                    project_id: ProjectId::from_raw(r.get::<_, String>(1).map_err(Self::map_err)?),
                    attempt_id: AttemptId::from_raw(r.get::<_, String>(2).map_err(Self::map_err)?),
                    worker_id: WorkerId::from_raw(r.get::<_, String>(3).map_err(Self::map_err)?),
                    coordinator_epoch: r.get::<_, i64>(4).map_err(Self::map_err)? as u64,
                    fence_token: r.get::<_, i64>(5).map_err(Self::map_err)? as u64,
                    scope_hash: Sha256Hash(r.get::<_, String>(6).map_err(Self::map_err)?),
                    issued_at: issued,
                    deadline_utc: deadline,
                    state: LeaseState::Revoked,
                });
            }
        }

        for lease in &revoked {
            tx.execute(
                "UPDATE leases SET state = 'Revoked' WHERE id = ?1",
                params![lease.id.as_str()],
            )
            .map_err(Self::map_err)?;
        }
        tx.commit().map_err(Self::map_err)?;
        Ok(revoked)
    }

    pub fn get_attempt(&self, attempt_id: &AttemptId) -> Result<Attempt, DomainError> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| DomainError::Internal("lock".into()))?;
        let s: String = conn
            .query_row(
                "SELECT data_json FROM attempts WHERE id = ?1",
                params![attempt_id.as_str()],
                |r| r.get(0),
            )
            .optional()
            .map_err(Self::map_err)?
            .ok_or_else(|| DomainError::NotFound(format!("attempt {attempt_id}")))?;
        serde_json::from_str(&s).map_err(|e| DomainError::Serialization(e.to_string()))
    }

    pub fn update_attempt(&self, attempt: &Attempt) -> Result<(), DomainError> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| DomainError::Internal("lock".into()))?;
        let s = serde_json::to_string(attempt)
            .map_err(|e| DomainError::Serialization(e.to_string()))?;
        conn.execute(
            "UPDATE attempts SET status = ?1, data_json = ?2 WHERE id = ?3",
            params![format!("{:?}", attempt.status), s, attempt.id.as_str()],
        )
        .map_err(Self::map_err)?;
        Ok(())
    }

    pub fn get_lease(&self, lease_id: &LeaseId) -> Result<Lease, DomainError> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| DomainError::Internal("lock".into()))?;
        let row = conn
            .query_row(
                "SELECT id, project_id, attempt_id, worker_id, coordinator_epoch, fence_token, scope_hash, issued_at, deadline_utc, state FROM leases WHERE id = ?1",
                params![lease_id.as_str()],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                        r.get::<_, i64>(4)?,
                        r.get::<_, i64>(5)?,
                        r.get::<_, String>(6)?,
                        r.get::<_, String>(7)?,
                        r.get::<_, String>(8)?,
                        r.get::<_, String>(9)?,
                    ))
                },
            )
            .optional()
            .map_err(Self::map_err)?
            .ok_or_else(|| DomainError::NotFound(format!("lease {lease_id}")))?;

        let state = match row.9.as_str() {
            "Active" => LeaseState::Active,
            "Completed" => LeaseState::Completed,
            "Expired" => LeaseState::Expired,
            _ => LeaseState::Revoked,
        };
        Ok(Lease {
            id: LeaseId::from_raw(row.0),
            project_id: ProjectId::from_raw(row.1),
            attempt_id: AttemptId::from_raw(row.2),
            worker_id: WorkerId::from_raw(row.3),
            coordinator_epoch: row.4 as u64,
            fence_token: row.5 as u64,
            scope_hash: Sha256Hash(row.6),
            issued_at: chrono::DateTime::parse_from_rfc3339(&row.7)
                .map_err(|e| DomainError::Serialization(e.to_string()))?
                .with_timezone(&Utc),
            deadline_utc: chrono::DateTime::parse_from_rfc3339(&row.8)
                .map_err(|e| DomainError::Serialization(e.to_string()))?
                .with_timezone(&Utc),
            state,
        })
    }

    pub fn renew_lease_deadline(
        &self,
        lease_id: &LeaseId,
        expected_fence: u64,
        new_deadline: Timestamp,
    ) -> Result<Lease, DomainError> {
        let mut lease = self.get_lease(lease_id)?;
        if lease.state != LeaseState::Active {
            return Err(DomainError::LeaseExpired(format!(
                "lease {} is {:?}",
                lease.id, lease.state
            )));
        }
        if lease.fence_token != expected_fence {
            return Err(DomainError::LeaseExpired("stale fence on heartbeat".into()));
        }
        lease.deadline_utc = new_deadline;
        let conn = self
            .conn
            .lock()
            .map_err(|_| DomainError::Internal("lock".into()))?;
        conn.execute(
            "UPDATE leases SET deadline_utc = ?1 WHERE id = ?2",
            params![new_deadline.to_rfc3339(), lease.id.as_str()],
        )
        .map_err(Self::map_err)?;
        Ok(lease)
    }

    // ================= Review Packets, Sleep Plans & Sessions =================

    pub fn upsert_review_packet(&self, packet: &ReviewPacket) -> Result<(), DomainError> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| DomainError::Internal("lock".into()))?;
        let data_json =
            serde_json::to_string(packet).map_err(|e| DomainError::Serialization(e.to_string()))?;
        conn.execute(
            "INSERT INTO review_packets (id, project_id, task_id, owner_member_id, impact, state, revision, data_json, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
             ON CONFLICT(id) DO UPDATE SET state=excluded.state, revision=excluded.revision, data_json=excluded.data_json",
            params![
                packet.id.as_str(),
                packet.project_id.as_str(),
                packet.task_id.as_str(),
                packet.owner_member_id.as_str(),
                format!("{:?}", packet.impact),
                format!("{:?}", packet.state),
                packet.revision as i64,
                data_json,
                packet.created_at.to_rfc3339(),
            ],
        )
        .map_err(Self::map_err)?;
        Ok(())
    }

    pub fn list_review_packets(
        &self,
        project_id: &ProjectId,
    ) -> Result<Vec<ReviewPacket>, DomainError> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| DomainError::Internal("lock".into()))?;
        let mut stmt = conn
            .prepare("SELECT data_json FROM review_packets WHERE project_id = ?1 ORDER BY created_at DESC")
            .map_err(Self::map_err)?;
        let rows = stmt
            .query_map(params![project_id.as_str()], |r| r.get::<_, String>(0))
            .map_err(Self::map_err)?;
        let mut out = Vec::new();
        for r in rows {
            let s = r.map_err(Self::map_err)?;
            out.push(
                serde_json::from_str(&s).map_err(|e| DomainError::Serialization(e.to_string()))?,
            );
        }
        Ok(out)
    }

    pub fn get_review_packet(
        &self,
        packet_id: &ReviewPacketId,
    ) -> Result<ReviewPacket, DomainError> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| DomainError::Internal("lock".into()))?;
        let s: String = conn
            .query_row(
                "SELECT data_json FROM review_packets WHERE id = ?1",
                params![packet_id.as_str()],
                |r| r.get(0),
            )
            .optional()
            .map_err(Self::map_err)?
            .ok_or_else(|| DomainError::NotFound(format!("review packet {packet_id}")))?;
        serde_json::from_str(&s).map_err(|e| DomainError::Serialization(e.to_string()))
    }

    pub fn insert_sleep_plan(
        &self,
        plan: &SleepPlan,
        plan_hash: &Sha256Hash,
        now: Timestamp,
    ) -> Result<(), DomainError> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| DomainError::Internal("lock".into()))?;
        conn.execute(
            "INSERT INTO sleep_plans (id, project_id, owner_member_id, plan_hash, data_json, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                plan.id.as_str(),
                plan.project_id.as_str(),
                plan.owner_member_id.as_str(),
                plan_hash.as_str(),
                serde_json::to_string(plan).map_err(|e| DomainError::Serialization(e.to_string()))?,
                now.to_rfc3339(),
            ],
        )
        .map_err(Self::map_err)?;
        Ok(())
    }

    pub fn get_sleep_plan(&self, plan_id: &SleepPlanId) -> Result<SleepPlan, DomainError> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| DomainError::Internal("lock".into()))?;
        let s: String = conn
            .query_row(
                "SELECT data_json FROM sleep_plans WHERE id = ?1",
                params![plan_id.as_str()],
                |r| r.get(0),
            )
            .optional()
            .map_err(Self::map_err)?
            .ok_or_else(|| DomainError::NotFound(format!("sleep plan {plan_id}")))?;
        serde_json::from_str(&s).map_err(|e| DomainError::Serialization(e.to_string()))
    }

    pub fn upsert_sleep_session(
        &self,
        session: &SleepSession,
        now: Timestamp,
    ) -> Result<(), DomainError> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| DomainError::Internal("lock".into()))?;
        conn.execute(
            "INSERT INTO sleep_sessions (id, project_id, plan_id, owner_member_id, state, data_json, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT(id) DO UPDATE SET state=excluded.state, data_json=excluded.data_json, updated_at=excluded.updated_at",
            params![
                session.id.as_str(),
                session.project_id.as_str(),
                session.plan_id.as_str(),
                session.owner_member_id.as_str(),
                format!("{:?}", session.state),
                serde_json::to_string(session).map_err(|e| DomainError::Serialization(e.to_string()))?,
                now.to_rfc3339(),
            ],
        )
        .map_err(Self::map_err)?;
        Ok(())
    }

    pub fn list_sleep_sessions(
        &self,
        project_id: &ProjectId,
    ) -> Result<Vec<SleepSession>, DomainError> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| DomainError::Internal("lock".into()))?;
        let mut stmt = conn
            .prepare("SELECT data_json FROM sleep_sessions WHERE project_id = ?1 ORDER BY updated_at DESC")
            .map_err(Self::map_err)?;
        let rows = stmt
            .query_map(params![project_id.as_str()], |r| r.get::<_, String>(0))
            .map_err(Self::map_err)?;
        let mut out = Vec::new();
        for r in rows {
            let s = r.map_err(Self::map_err)?;
            out.push(
                serde_json::from_str(&s).map_err(|e| DomainError::Serialization(e.to_string()))?,
            );
        }
        Ok(out)
    }

    // ================= Science, Literature & Artifact Metadata =================

    pub fn insert_artifact_manifest(&self, manifest: &ArtifactManifest) -> Result<(), DomainError> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| DomainError::Internal("lock".into()))?;
        conn.execute(
            "INSERT INTO artifacts (id, project_id, sha256, size_bytes, owner_member_id, tombstoned, data_json, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
             ON CONFLICT(id) DO UPDATE SET tombstoned=excluded.tombstoned, data_json=excluded.data_json",
            params![
                manifest.id.as_str(),
                manifest.project_id.as_str(),
                manifest.sha256.as_str(),
                manifest.size_bytes as i64,
                manifest.owner_member_id.as_str(),
                if manifest.tombstoned { 1 } else { 0 },
                serde_json::to_string(manifest).map_err(|e| DomainError::Serialization(e.to_string()))?,
                manifest.created_at.to_rfc3339(),
            ],
        )
        .map_err(Self::map_err)?;
        Ok(())
    }

    pub fn get_artifact_manifest(&self, id: &ArtifactId) -> Result<ArtifactManifest, DomainError> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| DomainError::Internal("lock".into()))?;
        let s: String = conn
            .query_row(
                "SELECT data_json FROM artifacts WHERE id = ?1",
                params![id.as_str()],
                |r| r.get(0),
            )
            .optional()
            .map_err(Self::map_err)?
            .ok_or_else(|| DomainError::NotFound(format!("artifact {id}")))?;
        serde_json::from_str(&s).map_err(|e| DomainError::Serialization(e.to_string()))
    }

    pub fn grant_artifact_acl(
        &self,
        artifact_id: &ArtifactId,
        grantee: &MemberId,
        permission: &str,
        granted_by: &MemberId,
        now: Timestamp,
    ) -> Result<(), DomainError> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| DomainError::Internal("lock".into()))?;
        conn.execute(
            "INSERT OR REPLACE INTO artifact_acl (artifact_id, grantee_member_id, permission, granted_by, granted_at)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                artifact_id.as_str(),
                grantee.as_str(),
                permission,
                granted_by.as_str(),
                now.to_rfc3339(),
            ],
        )
        .map_err(Self::map_err)?;
        Ok(())
    }

    pub fn has_artifact_acl(
        &self,
        artifact_id: &ArtifactId,
        member_id: &MemberId,
    ) -> Result<bool, DomainError> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| DomainError::Internal("lock".into()))?;
        let found: Option<String> = conn
            .query_row(
                "SELECT permission FROM artifact_acl WHERE artifact_id = ?1 AND grantee_member_id = ?2",
                params![artifact_id.as_str(), member_id.as_str()],
                |r| r.get(0),
            )
            .optional()
            .map_err(Self::map_err)?;
        Ok(found.is_some())
    }

    pub fn upsert_paper(&self, paper: &PaperRecord) -> Result<(), DomainError> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| DomainError::Internal("lock".into()))?;
        conn.execute(
            "INSERT INTO paper_records (id, project_id, doi, arxiv_id, s2_id, data_json)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(id) DO UPDATE SET data_json=excluded.data_json, doi=excluded.doi, arxiv_id=excluded.arxiv_id, s2_id=excluded.s2_id",
            params![
                paper.id.as_str(),
                paper.project_id.as_str(),
                &paper.identifiers.doi,
                &paper.identifiers.arxiv,
                &paper.identifiers.semantic_scholar,
                serde_json::to_string(paper).map_err(|e| DomainError::Serialization(e.to_string()))?,
            ],
        )
        .map_err(Self::map_err)?;
        Ok(())
    }

    pub fn list_papers(&self, project_id: &ProjectId) -> Result<Vec<PaperRecord>, DomainError> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| DomainError::Internal("lock".into()))?;
        let mut stmt = conn
            .prepare("SELECT data_json FROM paper_records WHERE project_id = ?1")
            .map_err(Self::map_err)?;
        let rows = stmt
            .query_map(params![project_id.as_str()], |r| r.get::<_, String>(0))
            .map_err(Self::map_err)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(
                serde_json::from_str(&r.map_err(Self::map_err)?)
                    .map_err(|e| DomainError::Serialization(e.to_string()))?,
            );
        }
        Ok(out)
    }

    pub fn insert_search_log(&self, log: &SearchLog) -> Result<(), DomainError> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| DomainError::Internal("lock".into()))?;
        conn.execute(
            "INSERT INTO search_logs (id, project_id, source, executed_at, data_json) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                log.id.as_str(),
                log.project_id.as_str(),
                &log.source,
                log.executed_at.to_rfc3339(),
                serde_json::to_string(log).map_err(|e| DomainError::Serialization(e.to_string()))?,
            ],
        )
        .map_err(Self::map_err)?;
        Ok(())
    }

    pub fn upsert_hypothesis(&self, hyp: &Hypothesis) -> Result<(), DomainError> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| DomainError::Internal("lock".into()))?;
        conn.execute(
            "INSERT INTO hypotheses (id, project_id, revision, status, data_json)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(id) DO UPDATE SET revision=excluded.revision, status=excluded.status, data_json=excluded.data_json",
            params![
                hyp.id.as_str(),
                hyp.project_id.as_str(),
                hyp.revision as i64,
                format!("{:?}", hyp.status),
                serde_json::to_string(hyp).map_err(|e| DomainError::Serialization(e.to_string()))?,
            ],
        )
        .map_err(Self::map_err)?;
        Ok(())
    }

    pub fn list_hypotheses(&self, project_id: &ProjectId) -> Result<Vec<Hypothesis>, DomainError> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| DomainError::Internal("lock".into()))?;
        let mut stmt = conn
            .prepare("SELECT data_json FROM hypotheses WHERE project_id = ?1")
            .map_err(Self::map_err)?;
        let rows = stmt
            .query_map(params![project_id.as_str()], |r| r.get::<_, String>(0))
            .map_err(Self::map_err)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(
                serde_json::from_str(&r.map_err(Self::map_err)?)
                    .map_err(|e| DomainError::Serialization(e.to_string()))?,
            );
        }
        Ok(out)
    }

    pub fn upsert_protocol(&self, proto: &Protocol) -> Result<(), DomainError> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| DomainError::Internal("lock".into()))?;
        conn.execute(
            "INSERT INTO protocols (id, project_id, hypothesis_id, revision, frozen, canonical_hash, data_json)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT(id) DO UPDATE SET revision=excluded.revision, frozen=excluded.frozen, canonical_hash=excluded.canonical_hash, data_json=excluded.data_json",
            params![
                proto.id.as_str(),
                proto.project_id.as_str(),
                proto.hypothesis_id.as_str(),
                proto.revision as i64,
                if proto.frozen { 1 } else { 0 },
                proto.canonical_hash.as_str(),
                serde_json::to_string(proto).map_err(|e| DomainError::Serialization(e.to_string()))?,
            ],
        )
        .map_err(Self::map_err)?;
        Ok(())
    }

    pub fn list_protocols(&self, project_id: &ProjectId) -> Result<Vec<Protocol>, DomainError> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| DomainError::Internal("lock".into()))?;
        let mut stmt = conn
            .prepare("SELECT data_json FROM protocols WHERE project_id = ?1")
            .map_err(Self::map_err)?;
        let rows = stmt
            .query_map(params![project_id.as_str()], |r| r.get::<_, String>(0))
            .map_err(Self::map_err)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(
                serde_json::from_str(&r.map_err(Self::map_err)?)
                    .map_err(|e| DomainError::Serialization(e.to_string()))?,
            );
        }
        Ok(out)
    }

    pub fn insert_experiment_run(&self, run: &ExperimentRun) -> Result<(), DomainError> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| DomainError::Internal("lock".into()))?;
        conn.execute(
            "INSERT INTO experiment_runs (id, project_id, attempt_id, protocol_id, scientific_validity, data_json)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(id) DO UPDATE SET scientific_validity=excluded.scientific_validity, data_json=excluded.data_json",
            params![
                run.id.as_str(),
                run.project_id.as_str(),
                run.attempt_id.as_str(),
                run.protocol_id.as_str(),
                format!("{:?}", run.scientific_validity),
                serde_json::to_string(run).map_err(|e| DomainError::Serialization(e.to_string()))?,
            ],
        )
        .map_err(Self::map_err)?;
        Ok(())
    }

    pub fn list_experiment_runs(
        &self,
        project_id: &ProjectId,
    ) -> Result<Vec<ExperimentRun>, DomainError> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| DomainError::Internal("lock".into()))?;
        let mut stmt = conn
            .prepare("SELECT data_json FROM experiment_runs WHERE project_id = ?1")
            .map_err(Self::map_err)?;
        let rows = stmt
            .query_map(params![project_id.as_str()], |r| r.get::<_, String>(0))
            .map_err(Self::map_err)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(
                serde_json::from_str(&r.map_err(Self::map_err)?)
                    .map_err(|e| DomainError::Serialization(e.to_string()))?,
            );
        }
        Ok(out)
    }

    pub fn upsert_claim(&self, claim: &Claim) -> Result<(), DomainError> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| DomainError::Internal("lock".into()))?;
        conn.execute(
            "INSERT INTO claims (id, project_id, revision, status, data_json)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(id) DO UPDATE SET revision=excluded.revision, status=excluded.status, data_json=excluded.data_json",
            params![
                claim.id.as_str(),
                claim.project_id.as_str(),
                claim.revision as i64,
                format!("{:?}", claim.status),
                serde_json::to_string(claim).map_err(|e| DomainError::Serialization(e.to_string()))?,
            ],
        )
        .map_err(Self::map_err)?;
        Ok(())
    }

    pub fn list_claims(&self, project_id: &ProjectId) -> Result<Vec<Claim>, DomainError> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| DomainError::Internal("lock".into()))?;
        let mut stmt = conn
            .prepare("SELECT data_json FROM claims WHERE project_id = ?1")
            .map_err(Self::map_err)?;
        let rows = stmt
            .query_map(params![project_id.as_str()], |r| r.get::<_, String>(0))
            .map_err(Self::map_err)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(
                serde_json::from_str(&r.map_err(Self::map_err)?)
                    .map_err(|e| DomainError::Serialization(e.to_string()))?,
            );
        }
        Ok(out)
    }

    // ================= Append-Only Events & Command Idempotency Receipts =================

    fn append_event_tx(
        tx: &rusqlite::Transaction<'_>,
        project_id: &ProjectId,
        correlation_id: &str,
        actor: Actor,
        event_type: &str,
        occurred_at: Timestamp,
        payload: BTreeMap<String, serde_json::Value>,
    ) -> Result<Event, DomainError> {
        let max_seq: i64 = tx
            .query_row(
                "SELECT COALESCE(MAX(sequence), 0) FROM events WHERE project_id = ?1",
                params![project_id.as_str()],
                |r| r.get(0),
            )
            .map_err(Self::map_err)?;
        let sequence = (max_seq + 1) as u64;
        let event = Event {
            schema_version: CURRENT_SCHEMA_VERSION,
            event_id: EventId::new(),
            sequence,
            project_id: project_id.clone(),
            correlation_id: correlation_id.into(),
            actor,
            event_type: event_type.into(),
            occurred_at,
            payload,
        };
        let data_json =
            serde_json::to_string(&event).map_err(|e| DomainError::Serialization(e.to_string()))?;
        tx.execute(
            "INSERT INTO events (event_id, project_id, sequence, correlation_id, event_type, occurred_at, data_json)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                event.event_id.as_str(),
                event.project_id.as_str(),
                event.sequence as i64,
                &event.correlation_id,
                &event.event_type,
                event.occurred_at.to_rfc3339(),
                data_json,
            ],
        )
        .map_err(Self::map_err)?;
        Ok(event)
    }

    pub fn append_event(
        &self,
        project_id: &ProjectId,
        correlation_id: &str,
        actor: Actor,
        event_type: &str,
        occurred_at: Timestamp,
        payload: BTreeMap<String, serde_json::Value>,
    ) -> Result<Event, DomainError> {
        let mut conn = self
            .conn
            .lock()
            .map_err(|_| DomainError::Internal("lock".into()))?;
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(Self::map_err)?;
        let event = Self::append_event_tx(
            &tx,
            project_id,
            correlation_id,
            actor,
            event_type,
            occurred_at,
            payload,
        )?;
        tx.commit().map_err(Self::map_err)?;
        Ok(event)
    }

    pub fn list_events_after(
        &self,
        project_id: &ProjectId,
        after_sequence: u64,
        limit: usize,
    ) -> Result<Vec<Event>, DomainError> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| DomainError::Internal("lock".into()))?;
        let mut stmt = conn
            .prepare("SELECT data_json FROM events WHERE project_id = ?1 AND sequence > ?2 ORDER BY sequence ASC LIMIT ?3")
            .map_err(Self::map_err)?;
        let rows = stmt
            .query_map(
                params![project_id.as_str(), after_sequence as i64, limit as i64],
                |r| r.get::<_, String>(0),
            )
            .map_err(Self::map_err)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(
                serde_json::from_str(&r.map_err(Self::map_err)?)
                    .map_err(|e| DomainError::Serialization(e.to_string()))?,
            );
        }
        Ok(out)
    }

    pub fn latest_event_sequence(&self, project_id: &ProjectId) -> Result<u64, DomainError> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| DomainError::Internal("lock".into()))?;
        let seq: i64 = conn
            .query_row(
                "SELECT COALESCE(MAX(sequence), 0) FROM events WHERE project_id = ?1",
                params![project_id.as_str()],
                |r| r.get(0),
            )
            .map_err(Self::map_err)?;
        Ok(seq as u64)
    }

    pub fn get_command_receipt(
        &self,
        project_id: &ProjectId,
        actor_id: &str,
        idempotency_key: &str,
    ) -> Result<Option<(String, String)>, DomainError> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| DomainError::Internal("lock".into()))?;
        conn.query_row(
            "SELECT request_hash, response_json FROM command_receipts WHERE project_id = ?1 AND actor_id = ?2 AND idempotency_key = ?3",
            params![project_id.as_str(), actor_id, idempotency_key],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
        .map_err(Self::map_err)
    }

    pub fn save_command_receipt(
        &self,
        project_id: &ProjectId,
        actor_id: &str,
        idempotency_key: &str,
        request_hash: &str,
        response_json: &str,
        now: Timestamp,
    ) -> Result<(), DomainError> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| DomainError::Internal("lock".into()))?;
        conn.execute(
            "INSERT OR IGNORE INTO command_receipts (project_id, actor_id, idempotency_key, request_hash, response_json, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                project_id.as_str(),
                actor_id,
                idempotency_key,
                request_hash,
                response_json,
                now.to_rfc3339(),
            ],
        )
        .map_err(Self::map_err)?;
        Ok(())
    }
}
