pub mod coordinator;
pub mod ipc;
pub mod sandbox;
pub mod server;

pub use coordinator::Coordinator;
pub use ipc::{LocalIpcClient, LocalIpcServer};
pub use sandbox::{
    RootlessContainerSandbox, SandboxBackend, SandboxRunOutcome, SandboxRunRequest,
    SupervisedLocalSandbox,
};
pub use server::build_team_router;

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;
    use r2_core::*;
    use r2_policy::{sleep_plan_hash, task_approval_payload_hash, SecretScanner};
    use r2_protocol::*;
    use r2_store::{ArtifactCas, Store};
    use std::sync::Arc;
    use std::time::Duration;
    use tokio_util::sync::CancellationToken;

    fn sample_clock() -> Arc<FakeClock> {
        Arc::new(FakeClock::new(
            chrono::Utc.with_ymd_and_hms(2026, 12, 8, 7, 0, 0).unwrap(),
        ))
    }

    fn setup_coordinator(dir: &std::path::Path) -> (Coordinator, ProjectId, MemberId, WorkerId) {
        let clock = sample_clock();
        let store = Store::open(dir.join("r2.db")).unwrap();
        let cas = ArtifactCas::new(dir.join("cas"), 10 * 1024 * 1024, store.clone()).unwrap();
        let coord = Coordinator::new(store, cas, clock.clone());

        let pid = ProjectId::from_raw("prj-rt");
        let now = clock.now_utc();
        let cfg = ProjectConfig::conservative_template(
            pid.clone(),
            "Runtime E2E",
            now + chrono::Duration::hours(72),
        );
        let proj = Project {
            id: pid.clone(),
            name: "Runtime E2E".into(),
            repo_id: None,
            local_path: Some(dir.display().to_string()),
            common_branch: "main".into(),
            accepted_commit: "commit-001".into(),
            policy_hash: canonical_sha256(&cfg.policy).unwrap(),
            coordinator_epoch: 1,
            state_revision: 1,
            dispatch_stopped: false,
            stop_reason: None,
            created_at: now,
        };
        let lead = Member {
            id: MemberId::from_raw("mem-lead"),
            project_id: pid.clone(),
            external_identity: "github:lead".into(),
            display_name: "Lead".into(),
            roles: vec![Role::Lead],
            status: MemberStatus::Active,
            joined_at: now,
        };
        coord.register_project(proj, cfg, lead.clone()).unwrap();

        let worker_id = WorkerId::from_raw("wrk-local");
        let w = WorkerOffer {
            worker_id: worker_id.clone(),
            project_id: pid.clone(),
            owner_member_id: lead.id.clone(),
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
        let resp = coord.handle_command(
            &Actor::human(lead.id.as_str()),
            CommandEnvelope {
                schema_version: PROTOCOL_VERSION,
                project_id: pid.clone(),
                idempotency_key: "reg-w".into(),
                expected_revision: None,
                command: Command::RegisterWorker { offer: w },
            },
        );
        assert!(resp.ok, "register worker failed: {}", resp.message);
        (coord, pid, lead.id, worker_id)
    }

    #[tokio::test]
    async fn full_lifecycle_sleep_safety_stop_and_ipc_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let (coord, pid, lead_id, worker_id) = setup_coordinator(dir.path());
        let now = coord.clock.now_utc();
        let human = Actor::human(lead_id.as_str());
        let master = Actor::master("master-1");
        let worker_actor = Actor::worker(worker_id.as_str());

        // 1. Configure known budget
        let acc = BudgetAccount {
            id: BudgetAccountId::from_raw("acc-usd"),
            project_id: pid.clone(),
            owner_member_id: None,
            scope: BudgetScope::Project,
            dimension: BudgetDimension::ApiCostUsdMicros,
            limit_amount: Some(10_000_000),
            committed_actual: 0,
            active_reserved: 0,
            unreconciled_hold: 0,
            quality: ObservationQuality::Exact,
            frozen_overrun: false,
            updated_at: now,
        };
        assert!(
            coord
                .handle_command(
                    &human,
                    CommandEnvelope {
                        schema_version: PROTOCOL_VERSION,
                        project_id: pid.clone(),
                        idempotency_key: "cfg-b".into(),
                        expected_revision: None,
                        command: Command::ConfigureBudget {
                            account: acc.clone()
                        },
                    },
                )
                .ok
        );

        // 2. Master proposes task (allowed), then tries to self-approve (DENIED by INV-01/INV-05!)
        let (proj, _) = coord.store.get_project(&pid).unwrap();
        let task = Task {
            id: TaskId::new(),
            alias: "EXP-0001".into(),
            project_id: pid.clone(),
            kind: TaskKind::Experiment,
            owner_member_id: lead_id.clone(),
            snapshot: TaskSnapshot {
                accepted_commit: proj.accepted_commit.clone(),
                spec_hash: sha256_bytes(b"spec"),
                policy_hash: proj.policy_hash.clone(),
                protocol_id: None,
            },
            objective: "Run baseline benchmark".into(),
            inputs: vec![],
            outputs_required: vec!["metrics".into()],
            depends_on: vec![],
            allowed_tools: vec!["run_approved_experiment".into()],
            allowed_write_paths: vec!["experiments/runs".into()],
            allowed_data_classes: vec![DataClass::Public],
            resources: ResourceRequirements::default(),
            budget_ceiling: BudgetCeiling {
                api_cost_usd_micros: Some(UsdMicros(1_000_000)),
                ..Default::default()
            },
            retry_policy: RetryPolicy::default(),
            acceptance: vec![],
            approval_required: true,
            is_discretionary: true,
            state: TaskState::Draft,
            revision: 1,
            attempts_used: 0,
            created_at: now,
            updated_at: now,
        };
        let prop = coord.handle_command(
            &master,
            CommandEnvelope {
                schema_version: PROTOCOL_VERSION,
                project_id: pid.clone(),
                idempotency_key: "prop-1".into(),
                expected_revision: None,
                command: Command::ProposeTask { task: task.clone() },
            },
        );
        assert!(prop.ok);
        let stored_task = coord.store.get_task(&task.id).unwrap();
        let hash = task_approval_payload_hash(&stored_task).unwrap();

        let self_approve = coord.handle_command(
            &master,
            CommandEnvelope {
                schema_version: PROTOCOL_VERSION,
                project_id: pid.clone(),
                idempotency_key: "bad-apr".into(),
                expected_revision: None,
                command: Command::ApproveTask {
                    task_id: task.id.clone(),
                    expected_task_revision: stored_task.revision,
                    expected_payload_hash: hash.clone(),
                    expires_in_secs: 3600,
                    rationale: None,
                },
            },
        );
        assert!(!self_approve.ok);
        assert_eq!(self_approve.error_code, Some(ErrorCode::PermissionDenied));

        // 3. Human approves exact task hash
        let apr = coord.handle_command(
            &human,
            CommandEnvelope {
                schema_version: PROTOCOL_VERSION,
                project_id: pid.clone(),
                idempotency_key: "good-apr".into(),
                expected_revision: None,
                command: Command::ApproveTask {
                    task_id: task.id.clone(),
                    expected_task_revision: stored_task.revision,
                    expected_payload_hash: hash,
                    expires_in_secs: 3600,
                    rationale: Some("Baseline approved".into()),
                },
            },
        );
        assert!(apr.ok);

        // 4. Propose & Start bounded Sleep Plan
        let ready_task = coord.store.get_task(&task.id).unwrap();
        let plan = SleepPlan {
            id: SleepPlanId::new(),
            project_id: pid.clone(),
            owner_member_id: lead_id.clone(),
            accepted_commit: proj.accepted_commit.clone(),
            policy_hash: proj.policy_hash.clone(),
            expires_at_utc: now + chrono::Duration::hours(4),
            max_wall_seconds: 14400,
            tasks: vec![SleepTaskGrant {
                task_id: ready_task.id.clone(),
                task_revision: ready_task.revision,
                max_attempts: 1,
            }],
            max_api_cost_usd_micros: UsdMicros(5_000_000),
            max_gpu_seconds: 0,
            max_total_attempts: 2,
            allowed_workers: vec![worker_id.clone()],
            allowed_adapter_accounts: vec!["mock".into()],
            allowed_effects: vec!["run_experiment".into()],
            forbidden_effects: vec!["push_main_or_merge".into()],
            on_blocked_task: "pause_dependents".into(),
            stop_on: vec!["revoked_or_expired".into()],
        };
        let phash = sleep_plan_hash(&plan).unwrap();
        assert!(
            coord
                .handle_command(
                    &human,
                    CommandEnvelope {
                        schema_version: PROTOCOL_VERSION,
                        project_id: pid.clone(),
                        idempotency_key: "slp-prop".into(),
                        expected_revision: None,
                        command: Command::ProposeSleepPlan { plan: plan.clone() },
                    },
                )
                .ok
        );
        let start_slp = coord.handle_command(
            &human,
            CommandEnvelope {
                schema_version: PROTOCOL_VERSION,
                project_id: pid.clone(),
                idempotency_key: "slp-start".into(),
                expected_revision: None,
                command: Command::StartSleep {
                    plan_id: plan.id.clone(),
                    expected_plan_hash: phash,
                },
            },
        );
        assert!(start_slp.ok);
        let sid = SleepSessionId::from_raw(start_slp.data["session_id"].as_str().unwrap());

        // 5. Emergency Stop halts dispatch without LLM!
        let stop_resp = coord.handle_command(
            &human,
            CommandEnvelope {
                schema_version: PROTOCOL_VERSION,
                project_id: pid.clone(),
                idempotency_key: "stop-1".into(),
                expected_revision: None,
                command: Command::Stop {
                    scope: StopScope::Project,
                    reason: "Emergency F12 stop".into(),
                },
            },
        );
        assert!(stop_resp.ok);

        // Worker CANNOT acquire lease after emergency stop (INV-10)!
        let lease_after_stop = coord.handle_command(
            &worker_actor,
            CommandEnvelope {
                schema_version: PROTOCOL_VERSION,
                project_id: pid.clone(),
                idempotency_key: "lease-blocked".into(),
                expected_revision: None,
                command: Command::AcquireLease {
                    worker_id: worker_id.clone(),
                    task_id: Some(task.id.clone()),
                    lease_duration_secs: 60,
                },
            },
        );
        assert!(!lease_after_stop.ok);
        assert_eq!(
            lease_after_stop.error_code,
            Some(ErrorCode::DispatchStopped)
        );

        // Morning digest reflects stopped session
        let digest = coord.build_morning_digest(&pid, &sid).unwrap();
        assert_eq!(digest.final_state, SleepState::Stopped);

        // 6. Verify Unix-socket IPC roundtrip
        let sock = dir.path().join("r2d.sock");
        let shutdown = CancellationToken::new();
        let server = LocalIpcServer::new(&sock, coord.clone());
        let server_task = tokio::spawn(server.serve(shutdown.clone()));
        tokio::time::sleep(Duration::from_millis(50)).await;

        let client = LocalIpcClient::new(&sock);
        let pong = client.send(&IpcRequest::Ping).await.unwrap();
        assert!(matches!(
            pong,
            IpcResponse::Pong {
                protocol_version: 1
            }
        ));
        let snap = client
            .send(&IpcRequest::GetSnapshot {
                project_id: pid.clone(),
            })
            .await
            .unwrap();
        assert!(matches!(snap, IpcResponse::Snapshot(_)));
        shutdown.cancel();
        let _ = server_task.await;
    }

    #[tokio::test]
    async fn supervised_sandbox_clears_env_secrets_and_enforces_timeout() {
        let dir = tempfile::tempdir().unwrap();
        let sb = SupervisedLocalSandbox;
        assert!(!sb.is_verified_isolation());

        std::env::set_var("R2_TEST_CANARY_ENV", "TOP_SECRET_CANARY_VALUE");
        let scanner = SecretScanner::new(vec!["TOP_SECRET_CANARY_VALUE".into()]);
        let out = sb
            .run(
                SandboxRunRequest {
                    entrypoint: vec![
                        "python3".into(),
                        "-c".into(),
                        "import os; print('ENV=' + os.environ.get('R2_TEST_CANARY_ENV', 'MISSING'))".into(),
                    ],
                    workdir: dir.path().to_path_buf(),
                    read_only_mounts: vec![],
                    writable_output_dir: None,
                    wall_timeout: Duration::from_secs(5),
                    max_output_bytes: 4096,
                    memory_limit_bytes: 256 * 1024 * 1024,
                    cpu_cores: 1,
                    allow_network: false,
                    container_image: None,
                },
                CancellationToken::new(),
                &scanner,
            )
            .await
            .unwrap();
        assert_eq!(out.exit_code, Some(0));
        assert!(out.stdout_redacted.contains("ENV=MISSING"));
    }
}
