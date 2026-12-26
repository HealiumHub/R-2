use r2_core::{Actor, ApprovalAction, DomainError, Member, MemberStatus, Role};
use std::path::{Component, Path};

/// Operations checked against the RBAC and human-only policy matrix (§4.1, §19.2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Operation {
    InitProject,
    InviteOrRevokeMember,
    ProposeTask,
    ApproveProjectWide,
    ApproveOwnTask,
    VerifyResult,
    AuthorizeOwnResource,
    StartSleep,
    StopOwnScope,
    StopProjectEmergency,
    MergeCommonBranch,
    PromoteClaim,
    ExecuteScopedWorkerTask,
}

impl Operation {
    /// Human-only actions that models/workers MUST NEVER execute (INV-01, INV-05).
    pub fn is_human_only(self) -> bool {
        !matches!(
            self,
            Self::ProposeTask | Self::ExecuteScopedWorkerTask | Self::StopOwnScope
        )
    }
}

/// Deterministic RBAC authorization check (§4.1).
pub fn authorize_operation(
    actor: &Actor,
    member: Option<&Member>,
    op: Operation,
    is_owner_of_target: bool,
) -> Result<(), DomainError> {
    if op.is_human_only() && !actor.is_human() {
        return Err(DomainError::PermissionDenied(format!(
            "actor {:?} ({}) cannot perform human-only operation {:?} (INV-01/INV-05)",
            actor.kind, actor.id, op
        )));
    }

    if matches!(op, Operation::ExecuteScopedWorkerTask) {
        if matches!(
            actor.kind,
            r2_core::ActorKind::Worker | r2_core::ActorKind::Coordinator
        ) {
            return Ok(());
        }
        return Err(DomainError::PermissionDenied(
            "only authenticated worker or coordinator may execute leased worker tasks".into(),
        ));
    }

    if matches!(op, Operation::ProposeTask) && !actor.is_human() {
        // Master/specialist agents may propose tasks, never approve them.
        if matches!(
            actor.kind,
            r2_core::ActorKind::MasterAgent | r2_core::ActorKind::SpecialistAgent
        ) {
            return Ok(());
        }
    }

    let m = member.ok_or_else(|| {
        DomainError::PermissionDenied(format!(
            "verified active project membership required for actor {}",
            actor.id
        ))
    })?;

    if m.status != MemberStatus::Active {
        return Err(DomainError::PermissionDenied(format!(
            "member {} is revoked and cannot perform {:?}",
            m.id, op
        )));
    }

    let has = |r: Role| m.roles.contains(&r);
    let allowed = match op {
        Operation::InitProject | Operation::InviteOrRevokeMember => has(Role::Lead),
        Operation::ProposeTask => {
            has(Role::Lead) || has(Role::Contributor) || has(Role::DesignatedReviewer)
        }
        Operation::ApproveProjectWide => has(Role::Lead),
        Operation::ApproveOwnTask => {
            has(Role::Lead)
                || (is_owner_of_target && (has(Role::Contributor) || has(Role::DesignatedReviewer)))
        }
        Operation::VerifyResult => {
            has(Role::DesignatedReviewer) || has(Role::Lead) || has(Role::Contributor)
        }
        Operation::AuthorizeOwnResource | Operation::StartSleep | Operation::StopOwnScope => {
            is_owner_of_target
                && (has(Role::Lead) || has(Role::Contributor) || has(Role::DesignatedReviewer))
        }
        Operation::StopProjectEmergency => has(Role::Lead) || has(Role::SafetyOfficer),
        Operation::MergeCommonBranch => has(Role::Lead),
        Operation::PromoteClaim => has(Role::Lead) || has(Role::DesignatedReviewer),
        Operation::ExecuteScopedWorkerTask => false,
    };

    if allowed {
        Ok(())
    } else {
        Err(DomainError::PermissionDenied(format!(
            "member {} with roles {:?} is not authorized for {:?}",
            m.id, m.roles, op
        )))
    }
}

/// Maps an approval action to the required RBAC operation.
pub fn operation_for_approval(action: ApprovalAction) -> Operation {
    match action {
        ApprovalAction::ExecuteTask => Operation::ApproveOwnTask,
        ApprovalAction::ChangeSpec
        | ApprovalAction::SelectHypothesis
        | ApprovalAction::ApproveConfirmatoryProtocol
        | ApprovalAction::ModifyBudget
        | ApprovalAction::ExportRestrictedArtifact => Operation::ApproveProjectWide,
        ApprovalAction::EnableSleep => Operation::StartSleep,
        ApprovalAction::PromoteClaim => Operation::PromoteClaim,
        ApprovalAction::MergeOrSubmit => Operation::MergeCommonBranch,
    }
}

/// Validates a relative write path against allowed prefixes and blocks path traversal (§12.4, §19.2).
pub fn check_allowed_write_path(
    candidate_rel_path: &str,
    allowed_prefixes: &[String],
) -> Result<(), DomainError> {
    let p = Path::new(candidate_rel_path);
    if p.is_absolute() {
        return Err(DomainError::PermissionDenied(format!(
            "absolute write path forbidden: {candidate_rel_path}"
        )));
    }
    let mut normalized = Vec::new();
    for comp in p.components() {
        match comp {
            Component::Normal(seg) => normalized.push(seg.to_string_lossy().to_string()),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(DomainError::PermissionDenied(format!(
                    "path traversal forbidden: {candidate_rel_path}"
                )));
            }
        }
    }
    if normalized.is_empty() {
        return Err(DomainError::PermissionDenied("empty write path".into()));
    }
    let joined = normalized.join("/");
    for prefix in allowed_prefixes {
        let clean_prefix = prefix.trim_matches('/');
        if joined == clean_prefix || joined.starts_with(&format!("{clean_prefix}/")) {
            return Ok(());
        }
    }
    Err(DomainError::PermissionDenied(format!(
        "path '{joined}' outside allowed_write_paths {allowed_prefixes:?}"
    )))
}

/// Validates that a requested capability scope is explicitly granted (default-deny §19.2).
pub fn check_capability_scope(requested: &str, granted: &[String]) -> Result<(), DomainError> {
    if granted.iter().any(|g| g == requested) {
        return Ok(());
    }
    Err(DomainError::PermissionDenied(format!(
        "capability scope '{requested}' denied by default-deny policy"
    )))
}
