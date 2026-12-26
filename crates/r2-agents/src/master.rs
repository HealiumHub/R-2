use crate::traits::*;
use r2_core::*;
use r2_policy::{RightsBoundary, RightsGate};

/// Layered context bundle assembled deterministically for Master or Specialist tasks (§8.4).
#[derive(Clone, Debug)]
pub struct LayeredContext {
    pub policy_layer: String,
    pub project_layer: String,
    pub task_layer: String,
    pub recent_state_layer: String,
    pub supplied_artifact_ids: Vec<ArtifactId>,
}

/// Assembles layered, rights-filtered context without dumping raw restricted documents (§8.4, INV-11).
pub fn assemble_layered_context(
    project: &Project,
    config: &ProjectConfig,
    role: SpecialistRole,
    objective: &str,
    recent_events: &[Event],
    candidate_artifacts: &[(ArtifactManifest, String)],
    external_model: bool,
) -> LayeredContext {
    let policy_layer = format!(
        "ROLE: {:?}\n\
         IMMUTABLE INVARIANTS:\n\
         - Model output is a proposal, never an approval or privilege grant (INV-01/INV-05).\n\
         - Never hide negative, null, or contradictory findings (INV-08).\n\
         - Distinguish observed facts, interpretation, recommendation, and uncertainty.\n\
         - Never fabricate numbers, citations, or novelty certainty (INV-07/INV-09).",
        role
    );

    let project_layer = format!(
        "Project: {} ({})\nAccepted Commit: {}\nPolicy Hash: {}\nTaste Prefer: {:?}\nTaste Avoid: {:?}",
        project.name,
        project.id,
        project.accepted_commit,
        project.policy_hash,
        config.research_taste.prefer,
        config.research_taste.avoid
    );

    let mut supplied_artifact_ids = Vec::new();
    let mut task_parts = vec![format!("Objective: {objective}")];
    let boundary = if external_model {
        RightsBoundary::ExternalModelProcessing
    } else {
        RightsBoundary::LocalRead
    };
    for (manifest, snippet) in candidate_artifacts {
        // RightsGate enforced BEFORE context assembly sends bytes to model (INV-11)!
        if RightsGate::check(&manifest.rights, boundary).is_ok() {
            supplied_artifact_ids.push(manifest.id.clone());
            task_parts.push(format!(
                "Artifact {} ({}):\n{}",
                manifest.id,
                manifest.media_type,
                snippet.chars().take(2000).collect::<String>()
            ));
        } else {
            task_parts.push(format!(
                "Artifact {} [OMITTED BY RIGHTSGATE: {:?}]",
                manifest.id, manifest.rights.classification
            ));
        }
    }

    let recent_lines: Vec<String> = recent_events
        .iter()
        .rev()
        .take(10)
        .map(|e| {
            format!(
                "#{} [{}] {} ({})",
                e.sequence, e.event_type, e.correlation_id, e.occurred_at
            )
        })
        .collect();

    LayeredContext {
        policy_layer,
        project_layer,
        task_layer: task_parts.join("\n\n"),
        recent_state_layer: if recent_lines.is_empty() {
            "No recent durable events.".into()
        } else {
            recent_lines.join("\n")
        },
        supplied_artifact_ids,
    }
}

/// Deterministic "what happened while I was away?" recap from durable events (§8.1, §9.3).
pub fn synthesize_away_recap(
    project: &Project,
    events_since_last_seen: &[Event],
    pending_packets: &[ReviewPacket],
    budget_accounts: &[BudgetAccount],
) -> String {
    let mut out = Vec::new();
    out.push(format!(
        "Project '{}' (rev {}, accepted commit {})",
        project.name, project.state_revision, project.accepted_commit
    ));
    if project.dispatch_stopped {
        out.push(format!(
            "ALERT: Emergency stop active ({})",
            project.stop_reason.as_deref().unwrap_or("unspecified")
        ));
    }
    out.push(format!(
        "Durable events since last seen: {}",
        events_since_last_seen.len()
    ));
    for ev in events_since_last_seen.iter().take(8) {
        out.push(format!(
            "  - seq #{}: {} (corr={})",
            ev.sequence, ev.event_type, ev.correlation_id
        ));
    }
    let critical = pending_packets
        .iter()
        .filter(|p| p.state == ReviewState::Pending && p.impact == PacketImpact::Critical)
        .count();
    let standard = pending_packets
        .iter()
        .filter(|p| p.state == ReviewState::Pending && p.impact == PacketImpact::Standard)
        .count();
    out.push(format!(
        "Pending decisions: {critical} critical, {standard} standard"
    ));
    for acc in budget_accounts {
        let rem = acc
            .available()
            .map(|v| v.to_string())
            .unwrap_or_else(|| "UNKNOWN".into());
        out.push(format!(
            "Budget [{}]: remaining={} (quality={:?}, actual={}, reserved={}, hold={})",
            acc.dimension,
            rem,
            acc.quality,
            acc.committed_actual,
            acc.active_reserved,
            acc.unreconciled_hold
        ));
    }
    out.join("\n")
}

/// Builds a concise plain-English ReviewPacket from a specialist worker result (§9.2).
pub fn synthesize_review_packet(
    project_id: ProjectId,
    task: &Task,
    result: &AgentResultPayload,
    impact: PacketImpact,
    approval_payload_hash: Option<Sha256Hash>,
    details_refs: Vec<ArtifactId>,
    now: Timestamp,
) -> ReviewPacket {
    let mut bullets: Vec<String> = result.structured_findings.iter().take(5).cloned().collect();
    if bullets.is_empty() {
        bullets.push(result.summary.clone());
    }
    let mut uncertainties = result.uncertainties.clone();
    if result.usage_quality == ObservationQuality::Unknown {
        uncertainties.push("Provider usage/cost observation was Unknown.".into());
    }
    ReviewPacket {
        id: ReviewPacketId::new(),
        project_id,
        task_id: task.id.clone(),
        owner_member_id: task.owner_member_id.clone(),
        impact,
        read_time_minutes_estimate: 3,
        objective: task.objective.clone(),
        summary: bullets,
        what_changed: result.summary.clone(),
        why_it_matters: format!(
            "Specialist {:?} completed task {} (rev {}).",
            task.kind, task.alias, task.revision
        ),
        key_evidence: vec![],
        uncertainties,
        options: vec![
            ReviewOption {
                id: "accept".into(),
                label: "Accept result and continue".into(),
                cost_estimate: None,
            },
            ReviewOption {
                id: "revise".into(),
                label: "Request revision".into(),
                cost_estimate: None,
            },
        ],
        recommendation: Some("accept".into()),
        required_action: match impact {
            PacketImpact::Critical => "approve_or_reject".into(),
            PacketImpact::Standard => "acknowledge_or_review".into(),
            PacketImpact::Informational => "none".into(),
        },
        approval_payload_hash,
        details_refs,
        state: ReviewState::Pending,
        revision: 1,
        created_at: now,
        reviewed_at: None,
        reviewed_by: None,
        review_rationale: None,
    }
}

/// Default specialist tool grants matching ARCHITECTURE.md §8.2.
pub fn default_tools_for_role(role: SpecialistRole) -> Vec<String> {
    match role {
        SpecialistRole::Master => vec![
            "get_project_status".into(),
            "read_spec".into(),
            "list_tasks".into(),
            "propose_task".into(),
            "get_budget".into(),
            "read_evidence".into(),
            "propose_claim".into(),
        ],
        SpecialistRole::LiteratureResearcher => {
            vec!["search_literature".into(), "read_permitted_paper".into()]
        }
        SpecialistRole::ScientificIdeator | SpecialistRole::Methodologist => {
            vec!["read_evidence".into(), "draft_proposal".into()]
        }
        SpecialistRole::Engineer => vec!["read_project".into(), "write_worktree".into()],
        SpecialistRole::Experimenter | SpecialistRole::Reproducer => {
            vec!["read_project".into(), "run_approved_experiment".into()]
        }
        SpecialistRole::Analyst | SpecialistRole::SkepticReviewer => {
            vec!["read_evidence".into(), "run_analysis".into()]
        }
        SpecialistRole::ScientificWriter | SpecialistRole::ManuscriptEditor => {
            vec![
                "read_approved_claims".into(),
                "write_manuscript_section".into(),
            ]
        }
    }
}
