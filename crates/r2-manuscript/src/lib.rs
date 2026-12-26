use r2_core::*;
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};

/// Scoped context given to a section writer (§16.2, §16.3, R2-036).
/// Excludes unapproved claims and unrelated raw diagnostic logs by construction.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SectionWriterContext {
    pub section_id: String,
    pub title: String,
    pub purpose: String,
    pub research_question: String,
    pub main_contribution: String,
    pub allowed_claims: Vec<Claim>,
    pub required_counterevidence_ids: Vec<String>,
    pub definitions: BTreeMap<String, String>,
    pub max_words: Option<usize>,
}

pub fn build_section_context(
    narrative: &ManuscriptNarrative,
    section_id: &str,
    all_claims: &[Claim],
) -> Result<SectionWriterContext, DomainError> {
    let section = narrative
        .sections
        .iter()
        .find(|s| s.id == section_id)
        .ok_or_else(|| DomainError::NotFound(format!("manuscript section '{section_id}'")))?;

    let mut allowed_ids: HashSet<&ClaimId> = section.allowed_claim_ids.iter().collect();
    for req in &section.required_claim_ids {
        allowed_ids.insert(req);
    }

    let allowed_claims: Vec<Claim> = all_claims
        .iter()
        .filter(|c| {
            allowed_ids.contains(&c.id)
                && matches!(
                    c.status,
                    ClaimStatus::SupportedWithScope
                        | ClaimStatus::PartiallySupported
                        | ClaimStatus::Refuted
                        | ClaimStatus::Inconclusive
                )
        })
        .cloned()
        .collect();

    let mut definitions = BTreeMap::new();
    for def_key in &section.required_definitions {
        if let Some(val) = narrative.glossary.get(def_key) {
            definitions.insert(def_key.clone(), val.clone());
        }
    }

    Ok(SectionWriterContext {
        section_id: section.id.clone(),
        title: section.title.clone(),
        purpose: section.purpose.clone(),
        research_question: narrative.research_question.clone(),
        main_contribution: narrative.main_contribution.clone(),
        allowed_claims,
        required_counterevidence_ids: section.required_counterevidence_ids.clone(),
        definitions,
        max_words: section.max_words,
    })
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ProvenanceMappingEntry {
    pub marker: String,
    pub resolved_value: String,
    pub source_id: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ManuscriptValidationReport {
    pub passed: bool,
    pub errors: Vec<String>,
    pub editorial_warnings: Vec<String>,
    pub compiled_text: String,
    pub provenance_map: Vec<ProvenanceMappingEntry>,
}

/// Validates and compiles a manuscript section containing `[[claim:<id>]]`,
/// `[[metric:<run_id>/<metric_name>]]`, and `[@cite_key]` / `\cite{cite_key}` markers (§16.5, NFR-06, R2-037).
pub fn validate_and_compile_section(
    section: &SectionContract,
    draft_text: &str,
    claims: &[Claim],
    runs: &[ExperimentRun],
    papers: &[PaperRecord],
) -> ManuscriptValidationReport {
    let mut errors = Vec::new();
    let mut warnings = Vec::new();
    let mut provenance_map = Vec::new();
    let mut compiled = draft_text.to_string();

    let claim_by_id: HashMap<&str, &Claim> = claims.iter().map(|c| (c.id.as_str(), c)).collect();
    let run_by_id: HashMap<&str, &ExperimentRun> =
        runs.iter().map(|r| (r.id.as_str(), r)).collect();
    let valid_paper_keys: HashSet<String> = papers
        .iter()
        .flat_map(|p| {
            let mut keys = vec![p.id.0.clone()];
            if let Some(d) = &p.identifiers.doi {
                keys.push(d.clone());
            }
            if let Some(a) = &p.identifiers.arxiv {
                keys.push(a.clone());
            }
            keys
        })
        .collect();

    // 1. Validate & strip [[claim:<id>]] markers
    let claim_re = Regex::new(r"\[\[claim:([^\]]+)\]\]").expect("valid claim regex");
    let mut referenced_claims = HashSet::new();
    for cap in claim_re.captures_iter(draft_text) {
        let full = &cap[0];
        let cid = cap[1].trim();
        referenced_claims.insert(cid.to_string());
        match claim_by_id.get(cid) {
            None => errors.push(format!("unresolved claim marker '{cid}'")),
            Some(c) => {
                if matches!(
                    c.status,
                    ClaimStatus::Candidate | ClaimStatus::Invalidated | ClaimStatus::Superseded
                ) {
                    errors.push(format!(
                        "claim '{cid}' has status {:?} and cannot appear as verified manuscript claim (INV-09)",
                        c.status
                    ));
                } else {
                    provenance_map.push(ProvenanceMappingEntry {
                        marker: full.into(),
                        resolved_value: c.text.clone(),
                        source_id: c.id.0.clone(),
                    });
                    compiled = compiled.replace(full, "");
                }
            }
        }
    }

    for req_claim in &section.required_claim_ids {
        if !referenced_claims.contains(req_claim.as_str()) {
            errors.push(format!(
                "section '{}' omitted required claim '{}'",
                section.id, req_claim
            ));
        }
    }

    // 2. Validate & compile [[metric:<run_id>/<metric_name>]] markers into exact verified values (NFR-06)
    let metric_re = Regex::new(r"\[\[metric:([^/\]]+)/([^\]]+)\]\]").expect("valid metric regex");
    let mut referenced_runs = HashSet::new();
    for cap in metric_re.captures_iter(draft_text) {
        let full = &cap[0];
        let run_id = cap[1].trim();
        let metric_name = cap[2].trim();
        referenced_runs.insert(run_id.to_string());
        match run_by_id.get(run_id) {
            None => errors.push(format!("unresolved experiment run '{run_id}' in {full}")),
            Some(run) => {
                if run.scientific_validity == ScientificValidity::InvalidProtocolViolation
                    || run.scientific_validity == ScientificValidity::StaleSpec
                {
                    errors.push(format!(
                        "run '{run_id}' has validity {:?}; cannot cite metric in main text",
                        run.scientific_validity
                    ));
                    continue;
                }
                match run.metrics.iter().find(|m| m.name == metric_name) {
                    None => errors.push(format!(
                        "metric '{metric_name}' not found in run '{run_id}'"
                    )),
                    Some(m) => match m.value {
                        Some(v) => {
                            let rendered = if m.unit.is_empty() || m.unit == "fraction" {
                                format!("{v:.4}")
                            } else {
                                format!("{v:.2} {}", m.unit)
                            };
                            provenance_map.push(ProvenanceMappingEntry {
                                marker: full.into(),
                                resolved_value: rendered.clone(),
                                source_id: format!("{run_id}/{}", m.source_artifact_id),
                            });
                            compiled = compiled.replace(full, &rendered);
                        }
                        None => errors.push(format!(
                            "metric '{metric_name}' in run '{run_id}' is missing ({})",
                            m.missing_reason.as_deref().unwrap_or("unspecified")
                        )),
                    },
                }
            }
        }
    }

    // 3. Enforce required counterevidence visibility (§16.4, INV-08)
    for counter_id in &section.required_counterevidence_ids {
        if !referenced_runs.contains(counter_id) && !draft_text.contains(counter_id) {
            errors.push(format!(
                "section '{}' omitted required counterevidence/negative run '{}' (§16.4, INV-08)",
                section.id, counter_id
            ));
        }
    }

    // 4. Verify citation keys ([@key] or \cite{key}) against verified PaperRecords (§16.5)
    let cite_re =
        Regex::new(r"(?:\[@([A-Za-z0-9_.:/-]+)\]|\\cite\{([^}]+)\})").expect("valid cite regex");
    for cap in cite_re.captures_iter(draft_text) {
        let raw_keys = cap
            .get(1)
            .or_else(|| cap.get(2))
            .map(|m| m.as_str())
            .unwrap_or("");
        for key in raw_keys
            .split(',')
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
        {
            if !valid_paper_keys.contains(key) {
                errors.push(format!(
                    "unverified or fabricated citation key '{key}' not found in literature registry (§16.5)"
                ));
            }
        }
    }

    // 5. Flag unlinked quantitative percentages/latencies in draft outside [[metric:...]] markers (NFR-06)
    let stripped_markers = metric_re.replace_all(draft_text, "");
    let bare_num_re =
        Regex::new(r"\b\d+(?:\.\d+)?\s*(?:%|(?:ms|FPS|GB|MB)\b)").expect("valid num regex");
    for m in bare_num_re.find_iter(&stripped_markers) {
        errors.push(format!(
            "unlinked quantitative value '{}' must reference [[metric:<run_id>/<name>]] or verified source (NFR-06)",
            m.as_str()
        ));
    }

    // 6. Editorial heuristics (warnings, not brittle blanket rejections per §16.5)
    let lower = compiled.to_ascii_lowercase();
    for term in [
        "sota",
        "state-of-the-art",
        "100% novel",
        "proves beyond doubt",
    ] {
        if lower.contains(term) {
            warnings.push(format!(
                "editorial warning: unsupported superlative/novelty phrasing '{term}' detected (§16.5)"
            ));
        }
    }
    if let Some(max_w) = section.max_words {
        let count = compiled.split_whitespace().count();
        if count > max_w {
            warnings.push(format!(
                "section '{}' has {count} words, exceeding guideline max_words={max_w}",
                section.id
            ));
        }
    }

    let cleaned = compiled
        .split("  ")
        .collect::<Vec<_>>()
        .join(" ")
        .trim()
        .to_string();
    ManuscriptValidationReport {
        passed: errors.is_empty(),
        errors,
        editorial_warnings: warnings,
        compiled_text: cleaned,
        provenance_map,
    }
}

/// Generates a deterministic Markdown comparison table directly from immutable ExperimentRuns (§16.2).
pub fn render_verified_markdown_table(runs: &[ExperimentRun], metric_names: &[&str]) -> String {
    let mut header = vec![
        "Run ID".to_string(),
        "Class".to_string(),
        "Validity".to_string(),
    ];
    for m in metric_names {
        header.push((*m).to_string());
    }
    let mut lines = vec![
        format!("| {} |", header.join(" | ")),
        format!("| {} |", vec!["---"; header.len()].join(" | ")),
    ];
    for run in runs {
        let mut row = vec![
            run.id.0.clone(),
            format!("{:?}", run.run_class),
            format!("{:?}", run.scientific_validity),
        ];
        for name in metric_names {
            let cell = run
                .metrics
                .iter()
                .find(|m| m.name == *name)
                .map(|m| match m.value {
                    Some(v) => format!("{v:.4} {}", m.unit).trim().to_string(),
                    None => format!("N/A ({})", m.missing_reason.as_deref().unwrap_or("missing")),
                })
                .unwrap_or_else(|| "—".into());
            row.push(cell);
        }
        lines.push(format!("| {} |", row.join(" | ")));
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Utc;

    #[test]
    fn manuscript_validator_compiles_verified_markers_and_rejects_invented_numbers_or_missing_counterevidence(
    ) {
        let now = Utc::now();
        let pid = ProjectId::from_raw("prj-ms");
        let run_id = ExperimentRunId::from_raw("run-001");
        let counter_run_id = "run-002";
        let claim_id = ClaimId::from_raw("claim-001");
        let art_id = ArtifactId::new();

        let run = ExperimentRun {
            id: run_id.clone(),
            project_id: pid.clone(),
            attempt_id: AttemptId::new(),
            hypothesis_id: HypothesisId::new(),
            protocol_id: ProtocolId::new(),
            protocol_revision: 1,
            protocol_sha256: sha256_bytes(b"p"),
            run_class: RunClass::Confirmatory,
            git_commit: "abc".into(),
            dirty_tree: false,
            config_sha256: sha256_bytes(b"c"),
            dataset_manifest_sha256: sha256_bytes(b"d"),
            split_sha256: sha256_bytes(b"s"),
            environment_digest: "env".into(),
            seeds: vec![42],
            worker_id: WorkerId::from_raw("w1"),
            entrypoint: vec![],
            exit_code: 0,
            started_at: now,
            ended_at: now,
            metrics: vec![MetricValue {
                name: "latency_p95".into(),
                value: Some(43.2),
                missing_reason: None,
                unit: "ms".into(),
                split: "validation".into(),
                direction: MetricDirection::Minimize,
                aggregation: "p95".into(),
                source_artifact_id: art_id.clone(),
                source_location: "/latency_p95".into(),
            }],
            artifacts: vec![art_id],
            execution_status: ExecutionStatus::Completed,
            scientific_validity: ScientificValidity::ValidSupported,
            review_status: ReviewStatus::Reviewed,
            known_limitations: vec![],
            supersedes_run_id: None,
        };

        let claim = Claim {
            id: claim_id.clone(),
            project_id: pid,
            revision: 1,
            text: "Latency dropped under frozen setup.".into(),
            claim_type: ClaimType::Empirical,
            scope_dataset: None,
            scope_protocol_id: None,
            scope_hardware: None,
            status: ClaimStatus::SupportedWithScope,
            evidence_links: vec![],
            limitations: vec![],
            review_state: ReviewStatus::Reviewed,
            reviewed_by: Some(MemberId::from_raw("m1")),
            review_rationale: Some("ok".into()),
            created_at: now,
        };

        let section = SectionContract {
            id: "results".into(),
            title: "Results".into(),
            purpose: "Report measured outcomes".into(),
            allowed_claim_ids: vec![claim_id.clone()],
            required_claim_ids: vec![claim_id],
            required_counterevidence_ids: vec![counter_run_id.into()],
            required_definitions: vec![],
            figure_ids: vec![],
            max_words: Some(200),
        };

        // Good draft compiles cleanly
        let ok_draft = "Our evaluation measured [[metric:run-001/latency_p95]] [[claim:claim-001]]. Negative variance in run-002 is retained.";
        let rep = validate_and_compile_section(
            &section,
            ok_draft,
            std::slice::from_ref(&claim),
            std::slice::from_ref(&run),
            &[],
        );
        assert!(rep.passed, "errors: {:?}", rep.errors);
        assert!(rep.compiled_text.contains("43.20 ms"));
        assert!(!rep.compiled_text.contains("[["));

        // Bad draft: bare invented number + missing counterevidence + fabricated citation + SOTA warning
        let bad_draft =
            "Our SOTA method reaches 99.9% accuracy [@fake-paper-2026] [[claim:claim-001]].";
        let bad_rep = validate_and_compile_section(&section, bad_draft, &[claim], &[run], &[]);
        assert!(!bad_rep.passed);
        assert!(bad_rep.errors.len() >= 3);
        assert!(!bad_rep.editorial_warnings.is_empty());
    }
}
