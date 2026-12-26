use r2_core::{DomainError, MemberId, PacketImpact, PolicyConfig, ReviewPacket, ReviewState, Task};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CognitiveDebtSummary {
    pub member_id: MemberId,
    pub pending_critical: u32,
    pub pending_standard: u32,
    pub blocks_new_discretionary: bool,
    pub reason: Option<String>,
}

/// Evaluates unreviewed review-packet backpressure for a member (§9.1, FR-08, ADR-010).
pub fn evaluate_cognitive_debt(
    member_id: &MemberId,
    packets: &[ReviewPacket],
    policy: &PolicyConfig,
) -> CognitiveDebtSummary {
    let mut pending_critical = 0u32;
    let mut pending_standard = 0u32;

    for p in packets {
        if &p.owner_member_id != member_id || p.state != ReviewState::Pending {
            continue;
        }
        match p.impact {
            PacketImpact::Critical => pending_critical += 1,
            PacketImpact::Standard => pending_standard += 1,
            PacketImpact::Informational => {}
        }
    }

    let critical_hit = pending_critical >= policy.max_unreviewed_critical_packets_per_member;
    let standard_hit = pending_standard >= policy.max_unreviewed_standard_packets_per_member;
    let blocks = critical_hit || standard_hit;
    let reason = if critical_hit {
        Some(format!(
            "{pending_critical} unreviewed critical packet(s) >= limit {}",
            policy.max_unreviewed_critical_packets_per_member
        ))
    } else if standard_hit {
        Some(format!(
            "{pending_standard} unreviewed standard packet(s) >= limit {}",
            policy.max_unreviewed_standard_packets_per_member
        ))
    } else {
        None
    };

    CognitiveDebtSummary {
        member_id: member_id.clone(),
        pending_critical,
        pending_standard,
        blocks_new_discretionary: blocks,
        reason,
    }
}

/// Blocks dispatch of new dependent discretionary work when cognitive debt threshold is reached.
/// Already-approved non-discretionary safety/control work is never silently dropped (§9.1).
pub fn enforce_review_backpressure(
    task: &Task,
    packets: &[ReviewPacket],
    policy: &PolicyConfig,
) -> Result<(), DomainError> {
    if !task.is_discretionary {
        return Ok(());
    }
    let debt = evaluate_cognitive_debt(&task.owner_member_id, packets, policy);
    if debt.blocks_new_discretionary {
        return Err(DomainError::ReviewBlocked(debt.reason.unwrap_or_else(
            || "cognitive debt review threshold exceeded".into(),
        )));
    }
    Ok(())
}
