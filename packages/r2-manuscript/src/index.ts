import {
  type Claim,
  DomainError,
  type ExperimentRun,
  type ManuscriptNarrative,
  type PaperRecord,
  type SectionContract,
} from '@r2/core';

export interface SectionWriterContext {
  section_id: string;
  title: string;
  purpose: string;
  research_question: string;
  main_contribution: string;
  allowed_claims: Claim[];
  required_counterevidence_ids: string[];
  definitions: Record<string, string>;
  max_words: number | null;
}

export function buildSectionContext(
  narrative: ManuscriptNarrative,
  sectionId: string,
  allClaims: Claim[],
): SectionWriterContext {
  const section = narrative.sections.find((s) => s.id === sectionId);
  if (!section) throw new DomainError('not_found', `manuscript section '${sectionId}'`);
  const allowedIds = new Set([...section.allowed_claim_ids, ...section.required_claim_ids]);
  const allowedClaims = allClaims.filter(
    (c) =>
      allowedIds.has(c.id) &&
      (c.status === 'supported_with_scope' ||
        c.status === 'partially_supported' ||
        c.status === 'refuted' ||
        c.status === 'inconclusive'),
  );
  const definitions: Record<string, string> = {};
  for (const k of section.required_definitions) {
    if (narrative.glossary[k]) definitions[k] = narrative.glossary[k]!;
  }
  return {
    section_id: section.id,
    title: section.title,
    purpose: section.purpose,
    research_question: narrative.research_question,
    main_contribution: narrative.main_contribution,
    allowed_claims: allowedClaims,
    required_counterevidence_ids: section.required_counterevidence_ids,
    definitions,
    max_words: section.max_words,
  };
}

export interface ManuscriptValidationReport {
  passed: boolean;
  errors: string[];
  editorial_warnings: string[];
  compiled_text: string;
  provenance_map: Array<{ marker: string; resolved_value: string; source_id: string }>;
}

/** Deterministic [[claim:...]], [[metric:...]], citation, and counterevidence validator (§16.5, NFR-06). */
export function validateAndCompileSection(
  section: SectionContract,
  draftText: string,
  claims: Claim[],
  runs: ExperimentRun[],
  papers: PaperRecord[],
): ManuscriptValidationReport {
  const errors: string[] = [];
  const warnings: string[] = [];
  const provenanceMap: ManuscriptValidationReport['provenance_map'] = [];
  let compiled = draftText;

  const claimMap = new Map(claims.map((c) => [c.id, c]));
  const runMap = new Map(runs.map((r) => [r.id, r]));
  const validPaperKeys = new Set<string>();
  for (const p of papers) {
    validPaperKeys.add(p.id);
    if (p.identifiers.doi) validPaperKeys.add(p.identifiers.doi);
    if (p.identifiers.arxiv) validPaperKeys.add(p.identifiers.arxiv);
  }

  const referencedClaims = new Set<string>();
  for (const m of draftText.matchAll(/\[\[claim:([^\]]+)\]\]/g)) {
    const full = m[0];
    const cid = (m[1] ?? '').trim();
    referencedClaims.add(cid);
    const c = claimMap.get(cid);
    if (!c) {
      errors.push(`unresolved claim marker '${cid}'`);
    } else if (c.status === 'candidate' || c.status === 'invalidated' || c.status === 'superseded') {
      errors.push(`claim '${cid}' has status ${c.status} and cannot appear as verified claim (INV-09)`);
    } else {
      provenanceMap.push({ marker: full, resolved_value: c.text, source_id: c.id });
      compiled = compiled.replaceAll(full, '');
    }
  }
  for (const req of section.required_claim_ids) {
    if (!referencedClaims.has(req)) errors.push(`section '${section.id}' omitted required claim '${req}'`);
  }

  const referencedRuns = new Set<string>();
  for (const m of draftText.matchAll(/\[\[metric:([^/\]]+)\/([^\]]+)\]\]/g)) {
    const full = m[0];
    const runId = (m[1] ?? '').trim();
    const metricName = (m[2] ?? '').trim();
    referencedRuns.add(runId);
    const run = runMap.get(runId);
    if (!run) {
      errors.push(`unresolved experiment run '${runId}' in ${full}`);
      continue;
    }
    if (run.scientific_validity === 'invalid_protocol_violation' || run.scientific_validity === 'stale_spec') {
      errors.push(`run '${runId}' has validity ${run.scientific_validity}; cannot cite in main text`);
      continue;
    }
    const metric = run.metrics.find((x) => x.name === metricName);
    if (!metric) {
      errors.push(`metric '${metricName}' not found in run '${runId}'`);
    } else if (metric.value === null) {
      errors.push(`metric '${metricName}' in run '${runId}' is missing (${metric.missing_reason ?? 'unspecified'})`);
    } else {
      const rendered =
        !metric.unit || metric.unit === 'fraction'
          ? metric.value.toFixed(4)
          : `${metric.value.toFixed(2)} ${metric.unit}`;
      provenanceMap.push({ marker: full, resolved_value: rendered, source_id: `${runId}/${metric.source_artifact_id}` });
      compiled = compiled.replaceAll(full, rendered);
    }
  }

  for (const counterId of section.required_counterevidence_ids) {
    if (!referencedRuns.has(counterId) && !draftText.includes(counterId)) {
      errors.push(`section '${section.id}' omitted required counterevidence '${counterId}' (§16.4, INV-08)`);
    }
  }

  for (const m of draftText.matchAll(/(?:\[@([A-Za-z0-9_.:/-]+)\]|\\cite\{([^}]+)\})/g)) {
    const keys = (m[1] ?? m[2] ?? '').split(',').map((s) => s.trim()).filter(Boolean);
    for (const k of keys) {
      if (!validPaperKeys.has(k)) {
        errors.push(`unverified citation key '${k}' not found in literature registry (§16.5)`);
      }
    }
  }

  const stripped = draftText.replace(/\[\[metric:[^/\]]+\/[^\]]+\]\]/g, '');
  for (const m of stripped.matchAll(/\b\d+(?:\.\d+)?\s*(?:%|(?:ms|FPS|GB|MB)\b)/g)) {
    errors.push(`unlinked quantitative value '${m[0]}' must reference [[metric:<run_id>/<name>]] (NFR-06)`);
  }

  const lower = compiled.toLowerCase();
  for (const term of ['sota', 'state-of-the-art', '100% novel', 'proves beyond doubt']) {
    if (lower.includes(term)) {
      warnings.push(`editorial warning: unsupported superlative '${term}' detected (§16.5)`);
    }
  }

  return {
    passed: errors.length === 0,
    errors,
    editorial_warnings: warnings,
    compiled_text: compiled.replace(/  +/g, ' ').trim(),
    provenance_map: provenanceMap,
  };
}

export function renderVerifiedMarkdownTable(runs: ExperimentRun[], metricNames: string[]): string {
  const header = ['Run ID', 'Class', 'Validity', ...metricNames];
  const lines = [`| ${header.join(' | ')} |`, `| ${header.map(() => '---').join(' | ')} |`];
  for (const run of runs) {
    const cells = metricNames.map((name) => {
      const m = run.metrics.find((x) => x.name === name);
      if (!m) return '—';
      if (m.value === null) return `N/A (${m.missing_reason ?? 'missing'})`;
      return `${m.value.toFixed(4)} ${m.unit}`.trim();
    });
    lines.push(`| ${[run.id, run.run_class, run.scientific_validity, ...cells].join(' | ')} |`);
  }
  return lines.join('\n');
}
