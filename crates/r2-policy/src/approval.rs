use r2_core::{
    canonical_sha256, Approval, ApprovalAction, ApprovalStatus, DomainError, ProjectId, Sha256Hash,
    SleepPlan, Task, Timestamp,
};
use serde::Serialize;

/// Canonical approval payload for executing a concrete task revision (INV-12, §6.4).
#[derive(Serialize)]
struct TaskApprovalPayload<'a> {
    schema_version: u32,
    action: ApprovalAction,
    project_id: &'a ProjectId,
    task_id: &'a str,
    task_revision: u64,
    snapshot: &'a r2_core::TaskSnapshot,
    objective: &'a str,
    allowed_tools: &'a [String],
    allowed_write_paths: &'a [String],
    allowed_data_classes: &'a [r2_core::DataClass],
    resources: &'a r2_core::ResourceRequirements,
    budget_ceiling: &'a r2_core::BudgetCeiling,
}

pub fn task_approval_payload_hash(task: &Task) -> Result<Sha256Hash, DomainError> {
    let payload = TaskApprovalPayload {
        schema_version: 1,
        action: ApprovalAction::ExecuteTask,
        project_id: &task.project_id,
        task_id: task.id.as_str(),
        task_revision: task.revision,
        snapshot: &task.snapshot,
        objective: &task.objective,
        allowed_tools: &task.allowed_tools,
        allowed_write_paths: &task.allowed_write_paths,
        allowed_data_classes: &task.allowed_data_classes,
        resources: &task.resources,
        budget_ceiling: &task.budget_ceiling,
    };
    canonical_sha256(&payload)
}

pub fn sleep_plan_hash(plan: &SleepPlan) -> Result<Sha256Hash, DomainError> {
    canonical_sha256(plan)
}

/// Verifies an approval record binds the exact action, target revision, canonical payload hash,
/// and has neither expired nor been revoked (INV-12).
pub fn verify_approval(
    approval: &Approval,
    expected_action: ApprovalAction,
    expected_target_id: &str,
    expected_target_revision: u64,
    expected_payload_hash: &Sha256Hash,
    now: Timestamp,
) -> Result<(), DomainError> {
    if approval.status != ApprovalStatus::Active {
        return Err(DomainError::ApprovalRequired(format!(
            "approval {} is {:?}, not active",
            approval.id, approval.status
        )));
    }
    if approval.expires_at <= now {
        return Err(DomainError::ApprovalRequired(format!(
            "approval {} expired at {}",
            approval.id, approval.expires_at
        )));
    }
    if approval.action != expected_action {
        return Err(DomainError::ApprovalRequired(format!(
            "approval action mismatch: expected {:?}, got {:?}",
            expected_action, approval.action
        )));
    }
    if approval.target_id != expected_target_id {
        return Err(DomainError::ApprovalRequired(format!(
            "approval target mismatch: expected {expected_target_id}, got {}",
            approval.target_id
        )));
    }
    if approval.target_revision != expected_target_revision {
        return Err(DomainError::StaleRevision {
            expected: expected_target_revision,
            actual: approval.target_revision,
        });
    }
    if &approval.payload_hash != expected_payload_hash {
        return Err(DomainError::ApprovalRequired(
            "material task/plan inputs changed since approval; re-approval required (INV-12)"
                .into(),
        ));
    }
    Ok(())
}
