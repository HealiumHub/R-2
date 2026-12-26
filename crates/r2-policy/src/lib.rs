pub mod approval;
pub mod rbac;
pub mod review;
pub mod rights;
pub mod secrets;
pub mod sleep;

pub use approval::{sleep_plan_hash, task_approval_payload_hash, verify_approval};
pub use rbac::{
    authorize_operation, check_allowed_write_path, check_capability_scope, operation_for_approval,
    Operation,
};
pub use review::{enforce_review_backpressure, evaluate_cognitive_debt, CognitiveDebtSummary};
pub use rights::{RightsBoundary, RightsGate};
pub use secrets::{SecretFinding, SecretScanner};
pub use sleep::validate_sleep_plan;

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;
    use r2_core::*;

    fn ts() -> Timestamp {
        chrono::Utc.with_ymd_and_hms(2026, 12, 8, 7, 0, 0).unwrap()
    }

    #[test]
    fn model_actor_cannot_approve_or_merge() {
        let master = Actor::master("master-1");
        let worker = Actor::worker("worker-1");
        assert!(authorize_operation(&master, None, Operation::ApproveOwnTask, true).is_err());
        assert!(authorize_operation(&master, None, Operation::MergeCommonBranch, true).is_err());
        assert!(authorize_operation(&worker, None, Operation::PromoteClaim, true).is_err());
        // Master can propose tasks
        assert!(authorize_operation(&master, None, Operation::ProposeTask, false).is_ok());
    }

    #[test]
    fn path_guard_blocks_traversal_and_absolute_paths() {
        let allowed = vec!["src/cache".into(), "experiments/runs".into()];
        assert!(check_allowed_write_path("src/cache/mod.rs", &allowed).is_ok());
        assert!(check_allowed_write_path("src/cache/../../.git/config", &allowed).is_err());
        assert!(check_allowed_write_path("/etc/passwd", &allowed).is_err());
        assert!(check_allowed_write_path("manuscript/intro.md", &allowed).is_err());
    }

    #[test]
    fn rights_gate_denies_restricted_external_model_and_git() {
        let restricted = RightsDecision::conservative_restricted(
            MemberId::from_raw("mem-a"),
            "library-portal",
            ts(),
        );
        assert!(RightsGate::check(&restricted, RightsBoundary::LocalRead).is_ok());
        assert!(RightsGate::check(&restricted, RightsBoundary::ExternalModelProcessing).is_err());
        assert!(RightsGate::check(&restricted, RightsBoundary::TeamRedistribution).is_err());
        assert!(RightsGate::check(&restricted, RightsBoundary::GitCommit).is_err());
    }

    #[test]
    fn secret_scanner_catches_api_keys_and_canaries() {
        let scanner = SecretScanner::new(vec!["CANARY_SECRET_999".into()]);
        assert!(scanner
            .assert_clean("normal experiment metric 0.81", "logs")
            .is_ok());
        assert!(scanner
            .assert_clean("leaked sk-1234567890abcdefghijklmno", "logs")
            .is_err());
        assert!(scanner
            .assert_clean("oops CANARY_SECRET_999 here", "artifact")
            .is_err());
        let redacted = scanner.redact("token CANARY_SECRET_999 end");
        assert!(!redacted.contains("CANARY_SECRET_999"));
        assert!(redacted.contains("[REDACTED_CANARY]"));
    }

    #[test]
    fn material_task_edit_invalidates_approval() {
        let now = ts();
        let mut task = Task {
            id: TaskId::from_raw("task-1"),
            alias: "T-1".into(),
            project_id: ProjectId::from_raw("prj-1"),
            kind: TaskKind::Experiment,
            owner_member_id: MemberId::from_raw("mem-a"),
            snapshot: TaskSnapshot {
                accepted_commit: "deadbeef".into(),
                spec_hash: sha256_bytes(b"s1"),
                policy_hash: sha256_bytes(b"p1"),
                protocol_id: None,
            },
            objective: "Run baseline".into(),
            inputs: vec![],
            outputs_required: vec![],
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
            state: TaskState::AwaitingApproval,
            revision: 1,
            attempts_used: 0,
            created_at: now,
            updated_at: now,
        };
        let h1 = task_approval_payload_hash(&task).unwrap();
        let apr = Approval {
            id: ApprovalId::new(),
            project_id: task.project_id.clone(),
            actor_member_id: MemberId::from_raw("mem-a"),
            action: ApprovalAction::ExecuteTask,
            target_id: task.id.0.clone(),
            target_revision: 1,
            payload_hash: h1.clone(),
            scope: vec![],
            status: ApprovalStatus::Active,
            rationale: None,
            created_at: now,
            expires_at: now + chrono::Duration::hours(2),
        };
        assert!(verify_approval(
            &apr,
            ApprovalAction::ExecuteTask,
            task.id.as_str(),
            1,
            &h1,
            now
        )
        .is_ok());

        // Mutate budget ceiling -> hash changes -> INV-12 invalidates approval!
        task.budget_ceiling.api_cost_usd_micros = Some(UsdMicros(5_000_000));
        let h2 = task_approval_payload_hash(&task).unwrap();
        assert_ne!(h1, h2);
        assert!(verify_approval(
            &apr,
            ApprovalAction::ExecuteTask,
            task.id.as_str(),
            1,
            &h2,
            now
        )
        .is_err());
    }
}
