use r2_core::{
    BudgetAccount, DomainError, ObservationQuality, Project, ProjectConfig, SleepPlan, Task,
    Timestamp, UnknownBudgetPolicy, WorkerOffer, WorkerState,
};

const ALWAYS_FORBIDDEN_SLEEP_EFFECTS: &[&str] = &[
    "modify_hypothesis_or_protocol",
    "change_limits_or_permissions",
    "push_main_or_merge",
    "purchase_compute",
    "retrieve_new_restricted_content",
    "external_submission",
];

/// Validates a SleepPlan before arming or activation (§13.2, INV-01, INV-07, ADR-011, ADR-017).
pub fn validate_sleep_plan(
    plan: &SleepPlan,
    project: &Project,
    config: &ProjectConfig,
    tasks: &[Task],
    workers: &[WorkerOffer],
    budget_accounts: &[BudgetAccount],
    now: Timestamp,
) -> Result<(), DomainError> {
    if project.dispatch_stopped {
        return Err(DomainError::DispatchStopped(
            "project emergency stop is active; clear and reauthorize first".into(),
        ));
    }
    if plan.tasks.is_empty() {
        return Err(DomainError::Validation(
            "sleep plan MUST enumerate at least one explicit task (§13.2)".into(),
        ));
    }
    if plan.expires_at_utc <= now {
        return Err(DomainError::Validation(
            "sleep plan expires_at_utc must be in the future".into(),
        ));
    }
    if plan.max_wall_seconds == 0 || plan.max_total_attempts == 0 {
        return Err(DomainError::Validation(
            "sleep plan wall time and attempt caps must be > 0".into(),
        ));
    }
    if plan.accepted_commit != project.accepted_commit {
        return Err(DomainError::StaleRevision {
            expected: project.state_revision,
            actual: 0,
        });
    }
    if plan.policy_hash != project.policy_hash {
        return Err(DomainError::ApprovalRequired(
            "sleep plan policy_hash does not match current project policy".into(),
        ));
    }

    // Ensure no always-forbidden effect was sneaked into allowed_effects.
    for effect in &plan.allowed_effects {
        if ALWAYS_FORBIDDEN_SLEEP_EFFECTS.contains(&effect.as_str()) {
            return Err(DomainError::SecurityViolation(format!(
                "forbidden effect '{effect}' cannot be permitted in Sleep Mode"
            )));
        }
    }

    // Verify every listed task exists, belongs to project, and has matching revision.
    for grant in &plan.tasks {
        let task = tasks
            .iter()
            .find(|t| t.id == grant.task_id)
            .ok_or_else(|| {
                DomainError::NotFound(format!(
                    "sleep plan references unknown task {}",
                    grant.task_id
                ))
            })?;
        if task.revision != grant.task_revision {
            return Err(DomainError::StaleRevision {
                expected: task.revision,
                actual: grant.task_revision,
            });
        }
        if grant.max_attempts == 0 {
            return Err(DomainError::Validation(format!(
                "sleep task {} max_attempts must be >= 1",
                grant.task_id
            )));
        }
    }

    // Verify worker availability and isolation guarantees (ADR-017).
    if plan.allowed_workers.is_empty() {
        return Err(DomainError::Validation(
            "sleep plan must specify at least one allowed worker".into(),
        ));
    }
    for wid in &plan.allowed_workers {
        let worker = workers
            .iter()
            .find(|w| &w.worker_id == wid && w.state == WorkerState::Online)
            .ok_or_else(|| {
                DomainError::Validation(format!("allowed worker {wid} is not online"))
            })?;
        let isolated = worker.sandbox.is_verified_isolation() && worker.sandbox_verified;
        if !isolated && !config.execution.allow_unattended_without_verified_isolation {
            return Err(DomainError::IsolationRequired(format!(
                "worker {} uses {:?} (verified={}); unattended Sleep Mode requires verified isolation (ADR-017)",
                worker.worker_id, worker.sandbox, worker.sandbox_verified
            )));
        }
    }

    // Unknown budget blocks unattended Sleep Mode (§11.2, §13.2, INV-07).
    if matches!(
        config.policy.unknown_budget_policy,
        UnknownBudgetPolicy::BlockUnattended | UnknownBudgetPolicy::BlockAll
    ) {
        if budget_accounts.is_empty() {
            return Err(DomainError::BudgetUnknown {
                dimension: "project_budget".into(),
                reason: "no known budget account configured; unattended sleep blocked".into(),
            });
        }
        for acc in budget_accounts {
            if acc.frozen_overrun {
                return Err(DomainError::BudgetExceeded {
                    dimension: acc.dimension.to_string(),
                    requested: 1,
                    available: 0,
                });
            }
            if acc.limit_amount.is_none()
                || matches!(
                    acc.quality,
                    ObservationQuality::Unknown | ObservationQuality::Stale
                )
            {
                return Err(DomainError::BudgetUnknown {
                    dimension: acc.dimension.to_string(),
                    reason: format!(
                        "account {} has quality={:?} and limit={:?}; unattended sleep blocked (INV-07)",
                        acc.id, acc.quality, acc.limit_amount
                    ),
                });
            }
        }
    }

    Ok(())
}
