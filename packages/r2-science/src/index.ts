import {
  type ArtifactManifest,
  canonicalSha256,
  type Claim,
  type ClaimStatus,
  CURRENT_SCHEMA_VERSION,
  type DataClass,
  DomainError,
  type ExperimentRun,
  type IsoTimestamp,
  type Project,
  type Protocol,
  type ScientificValidity,
  type Sha256Hex,
} from '@r2/core';
import { checkRightsGate } from '@r2/policy';

export function protocolCanonicalHash(proto: Protocol): Sha256Hex {
  return canonicalSha256({
    hypothesis_id: proto.hypothesis_id,
    revision: proto.revision,
    run_class: proto.run_class,
    dataset_id: proto.dataset_id,
    dataset_sha256: proto.dataset_sha256,
    split_sha256: proto.split_sha256,
    baseline_ref: proto.baseline_ref,
    primary_metric: proto.primary_metric,
    secondary_metrics: proto.secondary_metrics,
    seeds: proto.seeds,
    stopping_rule: proto.stopping_rule,
  });
}

export function freezeProtocol(proto: Protocol, approver: string, now: IsoTimestamp): Protocol {
  if (proto.frozen) {
    throw new DomainError(
      'conflict',
      `protocol ${proto.id} rev ${proto.revision} is already frozen; create a new revision (INV-06)`,
    );
  }
  if (!proto.primary_metric.trim() || proto.seeds.length === 0) {
    throw new DomainError('validation_failed', 'protocol requires primary_metric and explicit seeds');
  }
  return {
    ...proto,
    canonical_hash: protocolCanonicalHash(proto),
    frozen: true,
    approved_by: approver,
    approved_at: now,
  };
}

export function createNextProtocolRevision(previous: Protocol): Protocol {
  const next: Protocol = {
    ...previous,
    revision: previous.revision + 1,
    frozen: false,
    approved_by: null,
    approved_at: null,
  };
  next.canonical_hash = protocolCanonicalHash(next);
  return next;
}

export interface RunValidationReport {
  structurally_valid: boolean;
  protocol_matched: boolean;
  issues: string[];
  recommended_validity: ScientificValidity;
}

export function validateExperimentRun(run: ExperimentRun, protocol: Protocol): RunValidationReport {
  const issues: string[] = [];
  let protocolMatched = true;
  if (run.protocol_id !== protocol.id || run.protocol_revision !== protocol.revision) {
    protocolMatched = false;
    issues.push('protocol ID/revision mismatch');
  }
  if (run.protocol_sha256 !== protocol.canonical_hash) {
    protocolMatched = false;
    issues.push('protocol canonical SHA-256 mismatch');
  }
  if (run.dataset_manifest_sha256 !== protocol.dataset_sha256 || run.split_sha256 !== protocol.split_sha256) {
    protocolMatched = false;
    issues.push('dataset/split SHA-256 differs from protocol');
  }
  if (run.run_class === 'confirmatory') {
    if (!protocol.frozen) {
      protocolMatched = false;
      issues.push('confirmatory run executed against unfrozen protocol (INV-14)');
    }
    if (protocol.test_set_leaked) {
      protocolMatched = false;
      issues.push('protocol has held-out test-set leakage (INV-14)');
    }
    if (run.dirty_tree) {
      protocolMatched = false;
      issues.push('confirmatory run executed on dirty Git worktree');
    }
  }

  let structurallyValid = true;
  for (const m of run.metrics) {
    if (m.value !== null && !Number.isFinite(m.value)) {
      structurallyValid = false;
      issues.push(`metric '${m.name}' has non-finite value`);
    }
    if (m.value === null && !m.missing_reason?.trim()) {
      structurallyValid = false;
      issues.push(`metric '${m.name}' missing without explicit missing_reason (INV-07)`);
    }
  }

  const recommended: ScientificValidity =
    !structurallyValid || !protocolMatched
      ? 'invalid_protocol_violation'
      : run.execution_status !== 'completed' || run.exit_code !== 0
        ? 'inconclusive'
        : 'needs_review';

  return { structurally_valid: structurallyValid, protocol_matched: protocolMatched, issues, recommended_validity: recommended };
}

export function verifyRecomputedMean(rawSamples: number[], reportedValue: number, tolerance = 1e-6): number {
  if (rawSamples.length === 0) throw new DomainError('validation_failed', 'empty raw samples');
  if (rawSamples.some((v) => !Number.isFinite(v)) || !Number.isFinite(reportedValue)) {
    throw new DomainError('validation_failed', 'non-finite value in recomputation');
  }
  const mean = rawSamples.reduce((a, b) => a + b, 0) / rawSamples.length;
  if (Math.abs(mean - reportedValue) > tolerance) {
    throw new DomainError(
      'validation_failed',
      `metric recomputation mismatch: recomputed ${mean} vs reported ${reportedValue}`,
    );
  }
  return mean;
}

export function computeReproducibleCacheKey(input: {
  git_commit: string;
  config_sha256: Sha256Hex;
  dataset_sha256: Sha256Hex;
  split_sha256: Sha256Hex;
  protocol_sha256: Sha256Hex;
  environment_digest: string;
  seeds: number[];
  hardware_backend: string;
  data_class: DataClass;
}): Sha256Hex {
  return canonicalSha256(input);
}

export function validateClaimPromotion(
  claim: Claim,
  targetStatus: ClaimStatus,
  knownArtifactHashes: Map<string, Sha256Hex>,
  reviewRationale: string,
): void {
  if (!reviewRationale.trim()) {
    throw new DomainError('validation_failed', 'claim promotion requires human review rationale (INV-09)');
  }
  if (claim.status === 'invalidated') {
    throw new DomainError('invalid_transition', 'invalidated claim must be re-evidenced before promotion');
  }
  const needsEvidence =
    targetStatus === 'supported_with_scope' ||
    targetStatus === 'partially_supported' ||
    targetStatus === 'refuted';
  if (needsEvidence && claim.evidence_links.length === 0) {
    throw new DomainError('validation_failed', 'cannot promote claim without verified evidence_links (INV-09)');
  }
  let hasSupporting = false;
  let hasContrary = false;
  for (const link of claim.evidence_links) {
    const curr = knownArtifactHashes.get(link.artifact_id);
    if (!curr) throw new DomainError('validation_failed', `missing artifact ${link.artifact_id}`);
    if (curr !== link.artifact_sha256) {
      throw new DomainError('stale_revision', `artifact ${link.artifact_id} hash changed`);
    }
    if (link.relation === 'supports') hasSupporting = true;
    if (link.relation === 'refutes' || link.relation === 'challenges') hasContrary = true;
  }
  if ((targetStatus === 'supported_with_scope' || targetStatus === 'partially_supported') && !hasSupporting) {
    throw new DomainError('validation_failed', 'supported claim requires at least one supporting link');
  }
  if (
    hasContrary &&
    targetStatus === 'supported_with_scope' &&
    !/(limit|challeng|refut|contradict)/i.test(reviewRationale)
  ) {
    throw new DomainError(
      'validation_failed',
      'claim has counterevidence; rationale must explicitly address counterevidence or limitations (§15.5)',
    );
  }
}

export function propagateEvidenceInvalidation(
  claims: Claim[],
  changedArtifactId: string,
  newHash: Sha256Hex,
): string[] {
  const invalidated: string[] = [];
  for (const c of claims) {
    const stale = c.evidence_links.some(
      (l) => l.artifact_id === changedArtifactId && l.artifact_sha256 !== newHash,
    );
    if (stale && c.status !== 'invalidated') {
      c.status = 'invalidated';
      c.revision += 1;
      invalidated.push(c.id);
    }
  }
  return invalidated;
}

export interface ReproductionBundle {
  schema_version: number;
  bundle_kind: string;
  project_id: string;
  accepted_commit: string;
  exported_at: IsoTimestamp;
  runs: ExperimentRun[];
  claims: Claim[];
  included_artifacts: Array<{ id: string; sha256: Sha256Hex; media_type: string }>;
  excluded_artifacts: Array<{ id: string; reason: string }>;
  reproduction_commands: string[];
  limitations: string[];
}

export function buildReproductionBundle(
  project: Project,
  bundleKind: string,
  runs: ExperimentRun[],
  claims: Claim[],
  artifacts: ArtifactManifest[],
  now: IsoTimestamp,
): ReproductionBundle {
  const included: ReproductionBundle['included_artifacts'] = [];
  const excluded: ReproductionBundle['excluded_artifacts'] = [];
  for (const art of artifacts) {
    if (art.tombstoned) {
      excluded.push({ id: art.id, reason: 'tombstoned after rights revocation' });
      continue;
    }
    try {
      checkRightsGate(art.rights, 'reproduction_export');
      included.push({ id: art.id, sha256: art.sha256, media_type: art.media_type });
    } catch (e) {
      excluded.push({ id: art.id, reason: e instanceof Error ? e.message : String(e) });
    }
  }
  const commands = runs
    .filter((r) => r.entrypoint.length > 0)
    .map((r) => `# run ${r.id} (${r.run_class}): ${r.entrypoint.join(' ')}`);
  const limitations = [...new Set(runs.flatMap((r) => r.known_limitations))];
  if (excluded.length > 0) {
    limitations.push(`${excluded.length} restricted/tombstoned artifact(s) omitted by RightsGate.`);
  }
  return {
    schema_version: CURRENT_SCHEMA_VERSION,
    bundle_kind: bundleKind,
    project_id: project.id,
    accepted_commit: project.accepted_commit,
    exported_at: now,
    runs,
    claims,
    included_artifacts: included,
    excluded_artifacts: excluded,
    reproduction_commands: commands,
    limitations,
  };
}
