use r2_core::{DomainError, RightsDecision, RightsPermission};

/// Boundary operations enforced by `RightsGate` (§14.6, INV-11).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RightsBoundary {
    LocalRead,
    ExternalModelProcessing,
    TeamRedistribution,
    NotesSharing,
    GitCommit,
    ReproductionExport,
}

/// Deterministic RightsGate checking access/processing rights at every data boundary (INV-11).
pub struct RightsGate;

impl RightsGate {
    pub fn check(decision: &RightsDecision, boundary: RightsBoundary) -> Result<(), DomainError> {
        let perm = match boundary {
            RightsBoundary::LocalRead => decision.local_read,
            RightsBoundary::ExternalModelProcessing => decision.external_model_processing,
            RightsBoundary::TeamRedistribution | RightsBoundary::ReproductionExport => {
                decision.team_redistribution
            }
            RightsBoundary::NotesSharing => decision.notes_sharing,
            RightsBoundary::GitCommit => decision.git_commit,
        };

        match perm {
            RightsPermission::Allowed => Ok(()),
            RightsPermission::NeedsReview => Err(DomainError::RightsDenied(format!(
                "boundary {boundary:?} requires explicit human rights review (classification={:?}, provenance={})",
                decision.classification, decision.provenance
            ))),
            RightsPermission::Denied => Err(DomainError::RightsDenied(format!(
                "boundary {boundary:?} denied by rights policy (classification={:?}, provenance={})",
                decision.classification, decision.provenance
            ))),
        }
    }
}
