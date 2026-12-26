pub mod artifacts;
pub mod db;

pub use artifacts::{ArtifactCas, StageArtifactRequest};
pub use db::{
    AuthTokenRecord, LeaseReservationRequest, LeaseReservationResult, ReconcileUsageRequest, Store,
};

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;
    use r2_core::*;
    use r2_policy::{RightsBoundary, SecretScanner};

    fn ts() -> Timestamp {
        chrono::Utc.with_ymd_and_hms(2026, 12, 8, 7, 0, 0).unwrap()
    }

    fn setup_project(
        store: &Store,
    ) -> (Project, ProjectConfig, Member, WorkerOffer, BudgetAccount) {
        let now = ts();
        let pid = ProjectId::from_raw("prj-store-test");
        let cfg = ProjectConfig::conservative_template(
            pid.clone(),
            "Store Test",
            now + chrono::Duration::hours(48),
        );
        let proj = Project {
            id: pid.clone(),
            name: "Store Test".into(),
            repo_id: None,
            local_path: None,
            common_branch: "main".into(),
            accepted_commit: "0000000".into(),
            policy_hash: canonical_sha256(&cfg.policy).unwrap(),
            coordinator_epoch: 1,
            state_revision: 1,
            dispatch_stopped: false,
            stop_reason: None,
            created_at: now,
        };
        store.insert_project(&proj, &cfg).unwrap();

        let mem = Member {
            id: MemberId::from_raw("mem-lead"),
            project_id: pid.clone(),
            external_identity: "github:1001".into(),
            display_name: "Lead".into(),
            roles: vec![Role::Lead],
            status: MemberStatus::Active,
            joined_at: now,
        };
        store.upsert_member(&mem).unwrap();

        let worker = WorkerOffer {
            worker_id: WorkerId::from_raw("wrk-1"),
            project_id: pid.clone(),
            owner_member_id: mem.id.clone(),
            labels: vec!["linux".into()],
            cpu_cores: 4,
            ram_bytes: 8_000_000_000,
            gpus: 0,
            disk_bytes: 50_000_000_000,
            allowed_task_kinds: vec![TaskKind::Experiment],
            allowed_data_classes: vec![DataClass::Public],
            provider_adapters: vec!["mock".into()],
            max_concurrent_jobs: 2,
            active_jobs: 0,
            sandbox: SandboxKind::RootlessContainer,
            sandbox_verified: true,
            state: WorkerState::Online,
            last_heartbeat: now,
        };
        store.upsert_worker(&worker).unwrap();

        let acc = BudgetAccount {
            id: BudgetAccountId::from_raw("acc-usd"),
            project_id: pid.clone(),
            owner_member_id: None,
            scope: BudgetScope::Project,
            dimension: BudgetDimension::ApiCostUsdMicros,
            limit_amount: Some(5_000_000), // $5.00
            committed_actual: 0,
            active_reserved: 0,
            unreconciled_hold: 0,
            quality: ObservationQuality::Exact,
            frozen_overrun: false,
            updated_at: now,
        };
        store.upsert_budget_account(&acc).unwrap();
        (proj, cfg, mem, worker, acc)
    }

    fn make_ready_task(pid: &ProjectId, owner: &MemberId, alias: &str, now: Timestamp) -> Task {
        Task {
            id: TaskId::new(),
            alias: alias.into(),
            project_id: pid.clone(),
            kind: TaskKind::Experiment,
            owner_member_id: owner.clone(),
            snapshot: TaskSnapshot {
                accepted_commit: "0000000".into(),
                spec_hash: sha256_bytes(b"s"),
                policy_hash: sha256_bytes(b"p"),
                protocol_id: None,
            },
            objective: "Test".into(),
            inputs: vec![],
            outputs_required: vec![],
            depends_on: vec![],
            allowed_tools: vec![],
            allowed_write_paths: vec![],
            allowed_data_classes: vec![DataClass::Public],
            resources: ResourceRequirements::default(),
            budget_ceiling: BudgetCeiling::default(),
            retry_policy: RetryPolicy::default(),
            acceptance: vec![],
            approval_required: true,
            is_discretionary: false,
            state: TaskState::Ready,
            revision: 1,
            attempts_used: 0,
            created_at: now,
            updated_at: now,
        }
    }

    #[test]
    fn atomic_budget_reservation_prevents_overcommit_and_enforces_fencing() {
        let store = Store::open_in_memory().unwrap();
        let now = ts();
        let (proj, _, mem, worker, acc) = setup_project(&store);

        let t1 = make_ready_task(&proj.id, &mem.id, "T-1", now);
        let t2 = make_ready_task(&proj.id, &mem.id, "T-2", now);
        store.upsert_task(&t1).unwrap();
        store.upsert_task(&t2).unwrap();

        // Reserve $3.50 for t1 -> succeeds
        let r1 = store
            .reserve_and_issue_lease(LeaseReservationRequest {
                project_id: proj.id.clone(),
                task_id: t1.id.clone(),
                expected_task_revision: 1,
                worker_id: worker.worker_id.clone(),
                adapter_id: None,
                scope_hash: sha256_bytes(b"scope1"),
                lease_duration_secs: 60,
                budget_requests: vec![(
                    acc.id.clone(),
                    BudgetDimension::ApiCostUsdMicros,
                    3_500_000,
                )],
                unattended: true,
                now,
            })
            .unwrap();

        // Reserve $2.00 for t2 -> exceeds remaining $1.50 -> rejected!
        let err = store
            .reserve_and_issue_lease(LeaseReservationRequest {
                project_id: proj.id.clone(),
                task_id: t2.id.clone(),
                expected_task_revision: 1,
                worker_id: worker.worker_id.clone(),
                adapter_id: None,
                scope_hash: sha256_bytes(b"scope2"),
                lease_duration_secs: 60,
                budget_requests: vec![(
                    acc.id.clone(),
                    BudgetDimension::ApiCostUsdMicros,
                    2_000_000,
                )],
                unattended: true,
                now,
            })
            .unwrap_err();
        assert_eq!(err.code(), ErrorCode::BudgetExceeded);

        // Wrong fence token rejected during reconciliation (INV-13)
        let bad_fence = store
            .reconcile_attempt_usage(ReconcileUsageRequest {
                project_id: proj.id.clone(),
                attempt_id: r1.attempt.id.clone(),
                fence_token: r1.lease.fence_token + 99,
                idempotency_key: "rec-1".into(),
                observed_usage: vec![(
                    acc.id.clone(),
                    BudgetDimension::ApiCostUsdMicros,
                    1_000_000,
                    ObservationQuality::Exact,
                )],
                termination_confirmed: true,
                now,
            })
            .unwrap_err();
        assert_eq!(bad_fence.code(), ErrorCode::LeaseExpired);

        // Correct fence succeeds and releases $2.50 unused reservation!
        store
            .reconcile_attempt_usage(ReconcileUsageRequest {
                project_id: proj.id.clone(),
                attempt_id: r1.attempt.id.clone(),
                fence_token: r1.lease.fence_token,
                idempotency_key: "rec-1".into(),
                observed_usage: vec![(
                    acc.id.clone(),
                    BudgetDimension::ApiCostUsdMicros,
                    1_000_000,
                    ObservationQuality::Exact,
                )],
                termination_confirmed: true,
                now,
            })
            .unwrap();

        let accounts = store.list_budget_accounts(&proj.id).unwrap();
        assert_eq!(accounts[0].committed_actual, 1_000_000);
        assert_eq!(accounts[0].active_reserved, 0);
        assert_eq!(accounts[0].available(), Some(4_000_000));
    }

    #[test]
    fn cas_enforces_hash_secrets_rights_and_backup() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path().join("r2.db")).unwrap();
        let now = ts();
        let (proj, _, mem, _, _) = setup_project(&store);
        let cas = ArtifactCas::new(dir.path().join("cas"), 1024 * 1024, store.clone()).unwrap();
        let scanner = SecretScanner::new(vec!["SECRET_CANARY_XYZ".into()]);

        // Secret rejected
        let secret_err = cas.stage_and_commit(
            StageArtifactRequest {
                project_id: proj.id.clone(),
                owner_member_id: mem.id.clone(),
                producer_attempt_id: None,
                media_type: "text/plain".into(),
                expected_sha256: None,
                input_lineage: vec![],
                rights: RightsDecision::open_public(mem.id.clone(), "test", now),
                bytes: b"contains SECRET_CANARY_XYZ".to_vec(),
                now,
            },
            &scanner,
        );
        assert!(secret_err.is_err());

        // Restricted artifact readable locally by owner, denied to other member & external model
        let restricted = cas
            .stage_and_commit(
                StageArtifactRequest {
                    project_id: proj.id.clone(),
                    owner_member_id: mem.id.clone(),
                    producer_attempt_id: None,
                    media_type: "application/pdf".into(),
                    expected_sha256: None,
                    input_lineage: vec![],
                    rights: RightsDecision::conservative_restricted(
                        mem.id.clone(),
                        "rmit-lib",
                        now,
                    ),
                    bytes: b"licensed text content".to_vec(),
                    now,
                },
                &scanner,
            )
            .unwrap();

        assert!(cas
            .read_authorized(&restricted.id, &mem.id, RightsBoundary::LocalRead)
            .is_ok());
        assert!(cas
            .read_authorized(
                &restricted.id,
                &mem.id,
                RightsBoundary::ExternalModelProcessing
            )
            .is_err());
        assert!(cas
            .read_authorized(
                &restricted.id,
                &MemberId::from_raw("mem-other"),
                RightsBoundary::LocalRead
            )
            .is_err());

        // Online SQLite backup works
        let backup_file = dir.path().join("backup.db");
        store.backup_to(&backup_file).unwrap();
        let restored = Store::open(&backup_file).unwrap();
        assert_eq!(restored.list_projects().unwrap().len(), 1);
    }
}
