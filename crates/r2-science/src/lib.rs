use r2_core::*;
use r2_policy::{RightsBoundary, RightsGate};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// Computes deterministic canonical hash for a Protocol's scientific parameters (INV-06).
pub fn protocol_canonical_hash(proto: &Protocol) -> Result<Sha256Hash, DomainError> {
    #[derive(Serialize)]
    struct ProtoHashInput<'a> {
        hypothesis_id: &'a HypothesisId,
        revision: u64,
        run_class: RunClass,
        dataset_id: &'a str,
        dataset_sha256: &'a Sha256Hash,
        split_sha256: &'a Sha256Hash,
        baseline_ref: &'a str,
        primary_metric: &'a str,
        secondary_metrics: &'a [String],
        seeds: &'a [u64],
        stopping_rule: &'a str,
    }
    canonical_sha256(&ProtoHashInput {
        hypothesis_id: &proto.hypothesis_id,
        revision: proto.revision,
        run_class: proto.run_class,
        dataset_id: &proto.dataset_id,
        dataset_sha256: &proto.dataset_sha256,
        split_sha256: &proto.split_sha256,
        baseline_ref: &proto.baseline_ref,
        primary_metric: &proto.primary_metric,
        secondary_metrics: &proto.secondary_metrics,
        seeds: &proto.seeds,
        stopping_rule: &proto.stopping_rule,
    })
}

/// Freezes a protocol with human approval (§15.2, INV-06).
pub fn freeze_protocol(
    proto: &mut Protocol,
    approver: MemberId,
    now: Timestamp,
) -> Result<Sha256Hash, DomainError> {
    if proto.frozen {
        return Err(DomainError::Conflict(format!(
            "protocol {} rev {} is already frozen; create a new revision instead (INV-06)",
            proto.id, proto.revision
        )));
    }
    if proto.primary_metric.trim().is_empty() || proto.seeds.is_empty() {
        return Err(DomainError::Validation(
            "protocol requires non-empty primary_metric and explicit seeds before freeze".into(),
        ));
    }
    let hash = protocol_canonical_hash(proto)?;
    proto.canonical_hash = hash.clone();
    proto.frozen = true;
    proto.approved_by = Some(approver);
    proto.approved_at = Some(now);
    Ok(hash)
}

/// Creates a new unfrozen protocol revision when scientific parameters change (INV-06).
pub fn create_next_protocol_revision(previous: &Protocol) -> Protocol {
    let mut next = previous.clone();
    next.revision += 1;
    next.frozen = false;
    next.approved_by = None;
    next.approved_at = None;
    next.canonical_hash = protocol_canonical_hash(&next).unwrap_or_else(|_| sha256_bytes(b"draft"));
    next
}

/// Deterministic structural + protocol + metric validation of an ExperimentRun (§15.3–15.4).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunValidationReport {
    pub structurally_valid: bool,
    pub protocol_matched: bool,
    pub issues: Vec<String>,
    pub recommended_validity: ScientificValidity,
}

pub fn validate_experiment_run(run: &ExperimentRun, protocol: &Protocol) -> RunValidationReport {
    let mut issues = Vec::new();
    let mut protocol_matched = true;

    if run.protocol_id != protocol.id || run.protocol_revision != protocol.revision {
        protocol_matched = false;
        issues.push(format!(
            "protocol mismatch: run pinned to {} rev {}, checked against {} rev {}",
            run.protocol_id, run.protocol_revision, protocol.id, protocol.revision
        ));
    }
    if run.protocol_sha256 != protocol.canonical_hash {
        protocol_matched = false;
        issues.push("protocol canonical SHA-256 mismatch".into());
    }
    if run.dataset_manifest_sha256 != protocol.dataset_sha256 {
        protocol_matched = false;
        issues.push("dataset manifest SHA-256 differs from protocol".into());
    }
    if run.split_sha256 != protocol.split_sha256 {
        protocol_matched = false;
        issues.push("evaluation split SHA-256 differs from protocol".into());
    }
    if run.run_class == RunClass::Confirmatory {
        if !protocol.frozen {
            protocol_matched = false;
            issues.push("confirmatory run executed against an unfrozen protocol (INV-14)".into());
        }
        if protocol.test_set_leaked {
            protocol_matched = false;
            issues.push("protocol has recorded held-out test-set leakage (INV-14)".into());
        }
        if run.dirty_tree {
            protocol_matched = false;
            issues.push("confirmatory run executed on a dirty Git worktree".into());
        }
    }

    let mut structurally_valid = true;
    for m in &run.metrics {
        match m.value {
            Some(v) if !v.is_finite() => {
                structurally_valid = false;
                issues.push(format!("metric '{}' has non-finite value {v}", m.name));
            }
            None if m
                .missing_reason
                .as_deref()
                .map(|s| s.trim().is_empty())
                .unwrap_or(true) =>
            {
                structurally_valid = false;
                issues.push(format!(
                    "metric '{}' is missing without explicit missing_reason (INV-07)",
                    m.name
                ));
            }
            _ => {}
        }
    }

    let recommended_validity = if !structurally_valid || !protocol_matched {
        ScientificValidity::InvalidProtocolViolation
    } else if run.execution_status != ExecutionStatus::Completed || run.exit_code != 0 {
        ScientificValidity::Inconclusive
    } else {
        ScientificValidity::NeedsReview
    };

    RunValidationReport {
        structurally_valid,
        protocol_matched,
        issues,
        recommended_validity,
    }
}

/// Independent deterministic metric recomputation from raw numeric samples (§15.4, R2-033).
pub fn verify_recomputed_mean(
    raw_samples: &[f64],
    reported_value: f64,
    tolerance: f64,
) -> Result<f64, DomainError> {
    if raw_samples.is_empty() {
        return Err(DomainError::Validation(
            "cannot recompute metric from empty raw predictions".into(),
        ));
    }
    if raw_samples.iter().any(|v| !v.is_finite()) || !reported_value.is_finite() {
        return Err(DomainError::Validation(
            "non-finite numeric value in metric recomputation".into(),
        ));
    }
    let mean = raw_samples.iter().sum::<f64>() / (raw_samples.len() as f64);
    if (mean - reported_value).abs() > tolerance {
        return Err(DomainError::Validation(format!(
            "independent metric recomputation mismatch: recomputed {mean:.6} vs reported {reported_value:.6} (tol={tolerance})"
        )));
    }
    Ok(mean)
}

/// Reproducible experiment cache key (§12.5, R2-033).
#[derive(Serialize)]
pub struct CacheKeyInput<'a> {
    pub git_commit: &'a str,
    pub config_sha256: &'a Sha256Hash,
    pub dataset_sha256: &'a Sha256Hash,
    pub split_sha256: &'a Sha256Hash,
    pub protocol_sha256: &'a Sha256Hash,
    pub environment_digest: &'a str,
    pub seeds: &'a [u64],
    pub hardware_backend: &'a str,
    pub data_class: DataClass,
}

pub fn compute_reproducible_cache_key(
    input: &CacheKeyInput<'_>,
) -> Result<Sha256Hash, DomainError> {
    canonical_sha256(input)
}

/// Validates promoting a Claim to a supported/refuted state (§15.5, INV-09, R2-034).
pub fn validate_claim_promotion(
    claim: &Claim,
    target_status: ClaimStatus,
    known_artifact_hashes: &HashMap<ArtifactId, Sha256Hash>,
    review_rationale: &str,
) -> Result<(), DomainError> {
    if review_rationale.trim().is_empty() {
        return Err(DomainError::Validation(
            "claim promotion requires a human review rationale (INV-09)".into(),
        ));
    }
    if claim.status == ClaimStatus::Invalidated {
        return Err(DomainError::InvalidTransition {
            from: "Invalidated".into(),
            to: format!("{target_status:?}"),
            reason: "invalidated claim must be re-evidenced in a new revision before promotion"
                .into(),
        });
    }

    let requires_evidence = matches!(
        target_status,
        ClaimStatus::SupportedWithScope | ClaimStatus::PartiallySupported | ClaimStatus::Refuted
    );
    if requires_evidence && claim.evidence_links.is_empty() {
        return Err(DomainError::Validation(
            "cannot promote claim without verified evidence_links (INV-09)".into(),
        ));
    }

    let mut has_supporting = false;
    let mut has_contrary = false;
    for link in &claim.evidence_links {
        let Some(current_hash) = known_artifact_hashes.get(&link.artifact_id) else {
            return Err(DomainError::Validation(format!(
                "claim references unverified or missing artifact {}",
                link.artifact_id
            )));
        };
        if current_hash != &link.artifact_sha256 {
            return Err(DomainError::StaleRevision {
                expected: claim.revision,
                actual: 0,
            });
        }
        match link.relation {
            EvidenceRelation::Supports => has_supporting = true,
            EvidenceRelation::Refutes | EvidenceRelation::Challenges => has_contrary = true,
            _ => {}
        }
    }

    if matches!(
        target_status,
        ClaimStatus::SupportedWithScope | ClaimStatus::PartiallySupported
    ) && !has_supporting
    {
        return Err(DomainError::Validation(
            "cannot mark claim supported without at least one supporting evidence link (INV-09)"
                .into(),
        ));
    }

    if has_contrary
        && target_status == ClaimStatus::SupportedWithScope
        && !review_rationale.to_ascii_lowercase().contains("limit")
        && !review_rationale.to_ascii_lowercase().contains("challeng")
        && !review_rationale.to_ascii_lowercase().contains("refut")
        && !review_rationale.to_ascii_lowercase().contains("contradict")
    {
        return Err(DomainError::Validation(
            "claim has challenging/refuting evidence; review rationale must explicitly address the counterevidence or limitations (§15.5)".into(),
        ));
    }

    Ok(())
}

/// Propagates evidence invalidation to every claim linked to a changed artifact (§15.5, R2-034).
pub fn propagate_evidence_invalidation(
    claims: &mut [Claim],
    changed_artifact_id: &ArtifactId,
    new_hash: &Sha256Hash,
) -> Vec<ClaimId> {
    let mut invalidated = Vec::new();
    for claim in claims.iter_mut() {
        let stale = claim
            .evidence_links
            .iter()
            .any(|l| &l.artifact_id == changed_artifact_id && &l.artifact_sha256 != new_hash);
        if stale && claim.status != ClaimStatus::Invalidated {
            claim.status = ClaimStatus::Invalidated;
            claim.revision += 1;
            invalidated.push(claim.id.clone());
        }
    }
    invalidated
}

/// Rights-filtered Reproducibility Bundle export (§15.6, FR-22, R2-038).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ReproductionBundle {
    pub schema_version: u32,
    pub bundle_kind: String,
    pub project_id: ProjectId,
    pub accepted_commit: String,
    pub exported_at: Timestamp,
    pub runs: Vec<ExperimentRun>,
    pub claims: Vec<Claim>,
    pub included_artifacts: Vec<(ArtifactId, Sha256Hash, String)>,
    pub excluded_artifacts: Vec<(ArtifactId, String)>,
    pub reproduction_commands: Vec<String>,
    pub limitations: Vec<String>,
}

pub fn build_reproduction_bundle(
    project: &Project,
    bundle_kind: &str,
    runs: &[ExperimentRun],
    claims: &[Claim],
    artifacts: &[ArtifactManifest],
    now: Timestamp,
) -> ReproductionBundle {
    let mut included_artifacts = Vec::new();
    let mut excluded_artifacts = Vec::new();
    for art in artifacts {
        if art.tombstoned {
            excluded_artifacts.push((art.id.clone(), "tombstoned after rights revocation".into()));
            continue;
        }
        match RightsGate::check(&art.rights, RightsBoundary::ReproductionExport) {
            Ok(()) => included_artifacts.push((
                art.id.clone(),
                art.sha256.clone(),
                art.media_type.clone(),
            )),
            Err(e) => excluded_artifacts.push((art.id.clone(), e.to_string())),
        }
    }

    let mut reproduction_commands = Vec::new();
    let mut limitations = Vec::new();
    for run in runs {
        if !run.entrypoint.is_empty() {
            reproduction_commands.push(format!(
                "# run {} ({:?}): {}",
                run.id,
                run.run_class,
                run.entrypoint.join(" ")
            ));
        }
        for lim in &run.known_limitations {
            if !limitations.contains(lim) {
                limitations.push(lim.clone());
            }
        }
    }
    if !excluded_artifacts.is_empty() {
        limitations.push(format!(
            "{} restricted/tombstoned artifact(s) omitted by RightsGate; independent access required.",
            excluded_artifacts.len()
        ));
    }

    ReproductionBundle {
        schema_version: CURRENT_SCHEMA_VERSION,
        bundle_kind: bundle_kind.into(),
        project_id: project.id.clone(),
        accepted_commit: project.accepted_commit.clone(),
        exported_at: now,
        runs: runs.to_vec(),
        claims: claims.to_vec(),
        included_artifacts,
        excluded_artifacts,
        reproduction_commands,
        limitations,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Utc;

    #[test]
    fn protocol_freeze_run_validation_and_claim_invalidation() {
        let now = Utc::now();
        let pid = ProjectId::from_raw("prj-sci");
        let hid = HypothesisId::new();
        let mut proto = Protocol {
            id: ProtocolId::new(),
            project_id: pid.clone(),
            hypothesis_id: hid.clone(),
            revision: 1,
            run_class: RunClass::Confirmatory,
            dataset_id: "public-bench-v1".into(),
            dataset_sha256: sha256_bytes(b"dataset"),
            split_sha256: sha256_bytes(b"split"),
            baseline_ref: "baseline-v1".into(),
            primary_metric: "accuracy".into(),
            secondary_metrics: vec!["latency_p95".into()],
            seeds: vec![42, 43],
            stopping_rule: "2 seeds fixed".into(),
            frozen: false,
            canonical_hash: sha256_bytes(b"draft"),
            approved_by: None,
            approved_at: None,
            test_set_leaked: false,
        };
        let hash = freeze_protocol(&mut proto, MemberId::from_raw("mem-lead"), now).unwrap();

        let art_id = ArtifactId::new();
        let art_hash = sha256_bytes(b"metrics-v1");
        let run = ExperimentRun {
            id: ExperimentRunId::new(),
            project_id: pid.clone(),
            attempt_id: AttemptId::new(),
            hypothesis_id: hid,
            protocol_id: proto.id.clone(),
            protocol_revision: 1,
            protocol_sha256: hash,
            run_class: RunClass::Confirmatory,
            git_commit: "abc123".into(),
            dirty_tree: false,
            config_sha256: sha256_bytes(b"cfg"),
            dataset_manifest_sha256: proto.dataset_sha256.clone(),
            split_sha256: proto.split_sha256.clone(),
            environment_digest: "env-1".into(),
            seeds: vec![42, 43],
            worker_id: WorkerId::from_raw("wrk-1"),
            entrypoint: vec!["python3".into(), "scripts/eval.py".into()],
            exit_code: 0,
            started_at: now,
            ended_at: now,
            metrics: vec![MetricValue {
                name: "accuracy".into(),
                value: Some(0.85),
                missing_reason: None,
                unit: "fraction".into(),
                split: "validation".into(),
                direction: MetricDirection::Maximize,
                aggregation: "mean".into(),
                source_artifact_id: art_id.clone(),
                source_location: "/accuracy".into(),
            }],
            artifacts: vec![art_id.clone()],
            execution_status: ExecutionStatus::Completed,
            scientific_validity: ScientificValidity::NeedsReview,
            review_status: ReviewStatus::Pending,
            known_limitations: vec![],
            supersedes_run_id: None,
        };
        let report = validate_experiment_run(&run, &proto);
        assert!(report.structurally_valid && report.protocol_matched);
        assert!(verify_recomputed_mean(&[0.84, 0.86], 0.85, 1e-6).is_ok());

        // Claim promotion & invalidation on hash change
        let mut claim = Claim {
            id: ClaimId::new(),
            project_id: pid,
            revision: 1,
            text: "Accuracy reached 0.85 on validation split.".into(),
            claim_type: ClaimType::Empirical,
            scope_dataset: Some("public-bench-v1".into()),
            scope_protocol_id: Some(proto.id.clone()),
            scope_hardware: None,
            status: ClaimStatus::Candidate,
            evidence_links: vec![EvidenceLink {
                evidence_type: "experiment_run".into(),
                evidence_id: run.id.0.clone(),
                artifact_id: art_id.clone(),
                artifact_sha256: art_hash.clone(),
                location: "/accuracy".into(),
                relation: EvidenceRelation::Supports,
            }],
            limitations: vec!["Validation split only".into()],
            review_state: ReviewStatus::Pending,
            reviewed_by: None,
            review_rationale: None,
            created_at: now,
        };

        let mut hashes = HashMap::new();
        hashes.insert(art_id.clone(), art_hash);
        assert!(validate_claim_promotion(
            &claim,
            ClaimStatus::SupportedWithScope,
            &hashes,
            "Verified against raw predictions"
        )
        .is_ok());
        claim.status = ClaimStatus::SupportedWithScope;

        let mut claims = vec![claim];
        let inv = propagate_evidence_invalidation(&mut claims, &art_id, &sha256_bytes(b"changed"));
        assert_eq!(inv.len(), 1);
        assert_eq!(claims[0].status, ClaimStatus::Invalidated);
    }
}
