use crate::id::*;
use crate::models::{DataClass, RightsDecision};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

// ================= Literature Models (§14) =================

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PaperIdentifiers {
    pub doi: Option<String>,
    pub arxiv: Option<String>,
    pub semantic_scholar: Option<String>,
    pub openalex: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PaperVersionKind {
    Preprint,
    VersionOfRecord,
    Workshop,
    TechnicalReport,
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AccessLevel {
    MetadataOnly,
    AbstractOnly,
    PartialText,
    FullText,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReviewCompleteness {
    Unreviewed,
    AbstractReviewed,
    PartiallyReviewed,
    FullyReviewed,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PaperRetrieval {
    pub source: String,
    pub retrieved_at: Timestamp,
    pub landing_page: String,
    pub access_level: AccessLevel,
    pub document_sha256: Option<Sha256Hash>,
    pub parse_status: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceLocation {
    pub page: Option<u32>,
    pub section: Option<String>,
    pub table: Option<String>,
    pub figure: Option<String>,
    pub document_sha256: Option<Sha256Hash>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PaperObservation {
    pub id: String,
    pub summary: String,
    pub source_location: SourceLocation,
    pub interpretation: String,
    pub verification: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PaperRecord {
    pub id: PaperId,
    pub project_id: ProjectId,
    pub identifiers: PaperIdentifiers,
    pub title: String,
    pub authors: Vec<String>,
    pub year: Option<u16>,
    pub venue: Option<String>,
    pub abstract_text: Option<String>,
    pub version_kind: PaperVersionKind,
    pub linked_version_ids: Vec<PaperId>,
    pub bibliographic_status: String,
    pub retraction_or_correction: Option<String>,
    pub retrievals: Vec<PaperRetrieval>,
    pub rights: RightsDecision,
    pub review_completeness: ReviewCompleteness,
    pub sections_reviewed: Vec<String>,
    pub sections_unreviewed: Vec<String>,
    pub observations: Vec<PaperObservation>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchLog {
    pub id: SearchLogId,
    pub project_id: ProjectId,
    pub source: String,
    pub query: String,
    pub filters: BTreeMap<String, String>,
    pub executed_at: Timestamp,
    pub result_count: Option<u64>,
    pub truncated: bool,
    pub warnings: Vec<String>,
}

// ================= Scientific Method & Evidence Models (§15) =================

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HypothesisStatus {
    Proposed,
    Selected,
    Rejected,
    Tested,
    SupportedWithScope,
    Refuted,
    Inconclusive,
    Superseded,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hypothesis {
    pub id: HypothesisId,
    pub project_id: ProjectId,
    pub revision: u64,
    pub statement: String,
    pub mechanism: String,
    pub research_question: String,
    pub falsifier: String,
    pub primary_outcomes: Vec<String>,
    pub prior_art_refs: Vec<PaperId>,
    pub assumptions: Vec<String>,
    pub alternatives: Vec<String>,
    pub status: HypothesisStatus,
    pub created_at: Timestamp,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunClass {
    Exploratory,
    Confirmatory,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Protocol {
    pub id: ProtocolId,
    pub project_id: ProjectId,
    pub hypothesis_id: HypothesisId,
    pub revision: u64,
    pub run_class: RunClass,
    pub dataset_id: String,
    pub dataset_sha256: Sha256Hash,
    pub split_sha256: Sha256Hash,
    pub baseline_ref: String,
    pub primary_metric: String,
    pub secondary_metrics: Vec<String>,
    pub seeds: Vec<u64>,
    pub stopping_rule: String,
    pub frozen: bool,
    pub canonical_hash: Sha256Hash,
    pub approved_by: Option<MemberId>,
    pub approved_at: Option<Timestamp>,
    pub test_set_leaked: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MetricDirection {
    Maximize,
    Minimize,
    Informational,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MetricValue {
    pub name: String,
    /// `None` with `missing_reason` prevents encoding missing metrics as zero (INV-07).
    pub value: Option<f64>,
    pub missing_reason: Option<String>,
    pub unit: String,
    pub split: String,
    pub direction: MetricDirection,
    pub aggregation: String,
    pub source_artifact_id: ArtifactId,
    pub source_location: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExecutionStatus {
    Completed,
    Failed,
    TimedOut,
    Cancelled,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScientificValidity {
    NeedsReview,
    ValidSupported,
    ValidNegative,
    Inconclusive,
    InvalidProtocolViolation,
    StaleSpec,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReviewStatus {
    Pending,
    Reviewed,
    Disputed,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ExperimentRun {
    pub id: ExperimentRunId,
    pub project_id: ProjectId,
    pub attempt_id: AttemptId,
    pub hypothesis_id: HypothesisId,
    pub protocol_id: ProtocolId,
    pub protocol_revision: u64,
    pub protocol_sha256: Sha256Hash,
    pub run_class: RunClass,
    pub git_commit: String,
    pub dirty_tree: bool,
    pub config_sha256: Sha256Hash,
    pub dataset_manifest_sha256: Sha256Hash,
    pub split_sha256: Sha256Hash,
    pub environment_digest: String,
    pub seeds: Vec<u64>,
    pub worker_id: WorkerId,
    pub entrypoint: Vec<String>,
    pub exit_code: i32,
    pub started_at: Timestamp,
    pub ended_at: Timestamp,
    pub metrics: Vec<MetricValue>,
    pub artifacts: Vec<ArtifactId>,
    pub execution_status: ExecutionStatus,
    pub scientific_validity: ScientificValidity,
    pub review_status: ReviewStatus,
    pub known_limitations: Vec<String>,
    pub supersedes_run_id: Option<ExperimentRunId>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClaimType {
    Empirical,
    Literature,
    Interpretation,
    Hypothesis,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClaimStatus {
    Candidate,
    SupportedWithScope,
    PartiallySupported,
    Refuted,
    Inconclusive,
    Invalidated,
    Superseded,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EvidenceRelation {
    Supports,
    Refutes,
    Challenges,
    Qualifies,
    Contextualizes,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EvidenceLink {
    pub evidence_type: String,
    pub evidence_id: String,
    pub artifact_id: ArtifactId,
    pub artifact_sha256: Sha256Hash,
    pub location: String,
    pub relation: EvidenceRelation,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Claim {
    pub id: ClaimId,
    pub project_id: ProjectId,
    pub revision: u64,
    pub text: String,
    pub claim_type: ClaimType,
    pub scope_dataset: Option<String>,
    pub scope_protocol_id: Option<ProtocolId>,
    pub scope_hardware: Option<String>,
    pub status: ClaimStatus,
    pub evidence_links: Vec<EvidenceLink>,
    pub limitations: Vec<String>,
    pub review_state: ReviewStatus,
    pub reviewed_by: Option<MemberId>,
    pub review_rationale: Option<String>,
    pub created_at: Timestamp,
}

// ================= Manuscript Models (§16) =================

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SectionContract {
    pub id: String,
    pub title: String,
    pub purpose: String,
    pub allowed_claim_ids: Vec<ClaimId>,
    pub required_claim_ids: Vec<ClaimId>,
    pub required_counterevidence_ids: Vec<String>,
    pub required_definitions: Vec<String>,
    pub figure_ids: Vec<String>,
    pub max_words: Option<usize>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SelectedEvidence {
    pub id: String,
    pub artifact_refs: Vec<ArtifactId>,
    pub inclusion_reason: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExcludedEvidence {
    pub id: String,
    pub reason: String,
    pub destination: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManuscriptNarrative {
    pub schema_version: u32,
    pub manuscript_revision: String,
    pub accepted_evidence_commit: String,
    pub research_question: String,
    pub main_contribution: String,
    pub claim_ids: Vec<ClaimId>,
    pub sections: Vec<SectionContract>,
    pub selected_evidence: Vec<SelectedEvidence>,
    pub excluded_from_main_text: Vec<ExcludedEvidence>,
    pub glossary: BTreeMap<String, String>,
    pub allowed_data_classes: Vec<DataClass>,
}
