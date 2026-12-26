pub mod canonical;
pub mod config;
pub mod error;
pub mod id;
pub mod models;
pub mod science_types;
pub mod state_machine;

pub use canonical::{canonical_json_bytes, canonical_sha256, sha256_bytes};
pub use config::*;
pub use error::{DomainError, ErrorCode};
pub use id::*;
pub use models::*;
pub use science_types::*;
pub use state_machine::*;

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn sample_time() -> Timestamp {
        chrono::Utc.with_ymd_and_hms(2026, 12, 8, 7, 0, 0).unwrap()
    }

    fn make_task(alias: &str, deps: Vec<TaskId>, discretionary: bool) -> Task {
        let now = sample_time();
        Task {
            id: TaskId::new(),
            alias: alias.into(),
            project_id: ProjectId::from_raw("prj-test"),
            kind: TaskKind::Experiment,
            owner_member_id: MemberId::from_raw("mem-a"),
            snapshot: TaskSnapshot {
                accepted_commit: "abc1234".into(),
                spec_hash: sha256_bytes(b"spec"),
                policy_hash: sha256_bytes(b"policy"),
                protocol_id: None,
            },
            objective: format!("Objective for {alias}"),
            inputs: vec![],
            outputs_required: vec!["metrics".into()],
            depends_on: deps,
            allowed_tools: vec!["read_project".into()],
            allowed_write_paths: vec!["experiments/runs".into()],
            allowed_data_classes: vec![DataClass::Public],
            resources: ResourceRequirements::default(),
            budget_ceiling: BudgetCeiling {
                api_cost_usd_micros: Some(UsdMicros(1_000_000)),
                ..Default::default()
            },
            retry_policy: RetryPolicy::default(),
            acceptance: vec!["metrics_schema_valid".into()],
            approval_required: true,
            is_discretionary: discretionary,
            state: TaskState::Draft,
            revision: 1,
            attempts_used: 0,
            created_at: now,
            updated_at: now,
        }
    }

    #[test]
    fn canonical_hash_is_order_independent() {
        let a = serde_json::json!({"b": 2, "a": {"y": 1, "x": 0}});
        let b = serde_json::json!({"a": {"x": 0, "y": 1}, "b": 2});
        assert_eq!(canonical_sha256(&a).unwrap(), canonical_sha256(&b).unwrap());
    }

    #[test]
    fn config_rejects_negative_and_constitution_violations() {
        let bad_yaml = r#"
schema_version: 1
project:
  id: prj-1
  name: Test
sprint:
  deadline_utc: '2026-12-11T07:00:00Z'
  max_parallel_tasks: 2
policy: {}
budget:
  project_cost_usd_micros: -10
"#;
        assert!(ProjectConfig::from_yaml_str(bad_yaml).is_err());

        let mut cfg = ProjectConfig::conservative_template(
            ProjectId::from_raw("prj-1"),
            "Test",
            sample_time(),
        );
        assert!(cfg.budget.project_cost_usd_micros.is_none());
        assert!(cfg.validate().is_ok());

        cfg.research_taste
            .prefer
            .push("only positive results".into());
        assert!(cfg.validate().is_err());
    }

    #[test]
    fn task_transition_enforces_revision_and_retry_ceiling() {
        let now = sample_time();
        let mut t = make_task("TASK-1", vec![], false);
        assert!(transition_task(&mut t, 99, TaskState::AwaitingApproval, now).is_err());
        transition_task(&mut t, 1, TaskState::AwaitingApproval, now).unwrap();
        assert_eq!(t.revision, 2);
        // Illegal jump directly to Accepted
        assert!(transition_task(&mut t, 2, TaskState::Accepted, now).is_err());
        transition_task(&mut t, 2, TaskState::Ready, now).unwrap();
        transition_task(&mut t, 3, TaskState::Reserved, now).unwrap();
        transition_task(&mut t, 4, TaskState::Running, now).unwrap();
        t.attempts_used = 2; // matches retry_policy.max_attempts == 2
        transition_task(&mut t, 5, TaskState::Failed, now).unwrap();
        assert!(transition_task(&mut t, 6, TaskState::Ready, now).is_err());
    }

    #[test]
    fn dag_validator_rejects_cycles_and_missing_deps() {
        let mut t1 = make_task("T1", vec![], false);
        let t2 = make_task("T2", vec![t1.id.clone()], true);
        let order = validate_task_dag(&[t2.clone(), t1.clone()]).unwrap();
        assert_eq!(order, vec![t1.id.clone(), t2.id.clone()]);

        // Introduce cycle
        t1.depends_on.push(t2.id.clone());
        assert!(matches!(
            validate_task_dag(&[t1, t2]),
            Err(DomainError::DependencyCycle(_))
        ));
    }

    #[test]
    fn planner_prioritizes_controls_and_respects_verification_reserve() {
        let now = sample_time();
        let deadline = now + chrono::Duration::hours(10);
        let mut control = make_task("CTRL", vec![], false);
        control.resources.wall_seconds = 1800; // fits before 8h reserve (2h left)
        let mut optional_huge = make_task("OPT", vec![], true);
        optional_huge.resources.wall_seconds = 10_800; // 3h -> exceeds 2h window before reserve

        let plan = plan_sprint_tasks(
            &[optional_huge.clone(), control.clone()],
            now,
            deadline,
            480,
            PlannerWeights::default(),
        )
        .unwrap();
        assert_eq!(plan[0].task_id, control.id);
        assert!(plan[0].fits_before_reserve);
        assert!(!plan[1].fits_before_reserve);
    }
}
