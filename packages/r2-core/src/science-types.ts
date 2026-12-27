import type { IsoTimestamp, Sha256Hex } from './id.js';
import type { DataClass, RightsDecision } from './models.js';

export interface PaperIdentifiers {
  doi: string | null;
  arxiv: string | null;
  semantic_scholar: string | null;
  openalex: string | null;
}

export type PaperVersionKind =
  | 'preprint'
  | 'version_of_record'
  | 'workshop'
  | 'technical_report'
  | 'unknown';

export type AccessLevel = 'metadata_only' | 'abstract_only' | 'partial_text' | 'full_text';

export type ReviewCompleteness =
  | 'unreviewed'
  | 'abstract_reviewed'
  | 'partially_reviewed'
  | 'fully_reviewed';

export interface PaperRetrieval {
  source: string;
  retrieved_at: IsoTimestamp;
  landing_page: string;
  access_level: AccessLevel;
  document_sha256: Sha256Hex | null;
  parse_status: string;
}

export interface SourceLocation {
  page: number | null;
  section: string | null;
  table: string | null;
  figure: string | null;
  document_sha256: Sha256Hex | null;
}

export interface PaperObservation {
  id: string;
  summary: string;
  source_location: SourceLocation;
  interpretation: string;
  verification: string;
}

export interface PaperRecord {
  id: string;
  project_id: string;
  identifiers: PaperIdentifiers;
  title: string;
  authors: string[];
  year: number | null;
  venue: string | null;
  abstract_text: string | null;
  version_kind: PaperVersionKind;
  linked_version_ids: string[];
  bibliographic_status: string;
  retraction_or_correction: string | null;
  retrievals: PaperRetrieval[];
  rights: RightsDecision;
  review_completeness: ReviewCompleteness;
  sections_reviewed: string[];
  sections_unreviewed: string[];
  observations: PaperObservation[];
}

export interface SearchLog {
  id: string;
  project_id: string;
  source: string;
  query: string;
  filters: Record<string, string>;
  executed_at: IsoTimestamp;
  result_count: number | null;
  truncated: boolean;
  warnings: string[];
}

export type HypothesisStatus =
  | 'proposed'
  | 'selected'
  | 'rejected'
  | 'tested'
  | 'supported_with_scope'
  | 'refuted'
  | 'inconclusive'
  | 'superseded';

export interface Hypothesis {
  id: string;
  project_id: string;
  revision: number;
  statement: string;
  mechanism: string;
  research_question: string;
  falsifier: string;
  primary_outcomes: string[];
  prior_art_refs: string[];
  assumptions: string[];
  alternatives: string[];
  status: HypothesisStatus;
  created_at: IsoTimestamp;
}

export type RunClass = 'exploratory' | 'confirmatory';

export interface Protocol {
  id: string;
  project_id: string;
  hypothesis_id: string;
  revision: number;
  run_class: RunClass;
  dataset_id: string;
  dataset_sha256: Sha256Hex;
  split_sha256: Sha256Hex;
  baseline_ref: string;
  primary_metric: string;
  secondary_metrics: string[];
  seeds: number[];
  stopping_rule: string;
  frozen: boolean;
  canonical_hash: Sha256Hex;
  approved_by: string | null;
  approved_at: IsoTimestamp | null;
  test_set_leaked: boolean;
}

export type MetricDirection = 'maximize' | 'minimize' | 'informational';

export interface MetricValue {
  name: string;
  value: number | null;
  missing_reason: string | null;
  unit: string;
  split: string;
  direction: MetricDirection;
  aggregation: string;
  source_artifact_id: string;
  source_location: string;
}

export type ExecutionStatus = 'completed' | 'failed' | 'timed_out' | 'cancelled';

export type ScientificValidity =
  | 'needs_review'
  | 'valid_supported'
  | 'valid_negative'
  | 'inconclusive'
  | 'invalid_protocol_violation'
  | 'stale_spec';

export type ReviewStatus = 'pending' | 'reviewed' | 'disputed';

export interface ExperimentRun {
  id: string;
  project_id: string;
  attempt_id: string;
  hypothesis_id: string;
  protocol_id: string;
  protocol_revision: number;
  protocol_sha256: Sha256Hex;
  run_class: RunClass;
  git_commit: string;
  dirty_tree: boolean;
  config_sha256: Sha256Hex;
  dataset_manifest_sha256: Sha256Hex;
  split_sha256: Sha256Hex;
  environment_digest: string;
  seeds: number[];
  worker_id: string;
  entrypoint: string[];
  exit_code: number;
  started_at: IsoTimestamp;
  ended_at: IsoTimestamp;
  metrics: MetricValue[];
  artifacts: string[];
  execution_status: ExecutionStatus;
  scientific_validity: ScientificValidity;
  review_status: ReviewStatus;
  known_limitations: string[];
  supersedes_run_id: string | null;
}

export type ClaimType = 'empirical' | 'literature' | 'interpretation' | 'hypothesis';

export type ClaimStatus =
  | 'candidate'
  | 'supported_with_scope'
  | 'partially_supported'
  | 'refuted'
  | 'inconclusive'
  | 'invalidated'
  | 'superseded';

export type EvidenceRelation = 'supports' | 'refutes' | 'challenges' | 'qualifies' | 'contextualizes';

export interface EvidenceLink {
  evidence_type: string;
  evidence_id: string;
  artifact_id: string;
  artifact_sha256: Sha256Hex;
  location: string;
  relation: EvidenceRelation;
}

export interface Claim {
  id: string;
  project_id: string;
  revision: number;
  text: string;
  claim_type: ClaimType;
  scope_dataset: string | null;
  scope_protocol_id: string | null;
  scope_hardware: string | null;
  status: ClaimStatus;
  evidence_links: EvidenceLink[];
  limitations: string[];
  review_state: ReviewStatus;
  reviewed_by: string | null;
  review_rationale: string | null;
  created_at: IsoTimestamp;
}

export interface SectionContract {
  id: string;
  title: string;
  purpose: string;
  allowed_claim_ids: string[];
  required_claim_ids: string[];
  required_counterevidence_ids: string[];
  required_definitions: string[];
  figure_ids: string[];
  max_words: number | null;
}

export interface ManuscriptNarrative {
  schema_version: number;
  manuscript_revision: string;
  accepted_evidence_commit: string;
  research_question: string;
  main_contribution: string;
  claim_ids: string[];
  sections: SectionContract[];
  glossary: Record<string, string>;
  allowed_data_classes: DataClass[];
}
