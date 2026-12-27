import fs from 'node:fs';
import {
  DomainError,
  type IsoTimestamp,
  newId,
  openPublicRights,
  type PaperIdentifiers,
  type PaperRecord,
  type PaperVersionKind,
  type RightsDecision,
  type SearchLog,
  sha256Bytes,
} from '@r2/core';
import { checkRightsGate } from '@r2/policy';

export interface SearchRequest {
  project_id: string;
  research_question: string;
  query: string;
  max_results: number;
  year_from?: number;
  cursor?: string;
}

export interface PaperCandidate {
  identifiers: PaperIdentifiers;
  title: string;
  authors: string[];
  year: number | null;
  venue: string | null;
  abstract_text: string | null;
  version_kind: PaperVersionKind;
  landing_page: string;
  open_access_pdf_url: string | null;
}

export interface SearchPage {
  source_id: string;
  candidates: PaperCandidate[];
  total_available: number | null;
  next_cursor: string | null;
  warnings: string[];
}

export interface LiteratureSource {
  id(): string;
  search(q: SearchRequest): Promise<SearchPage>;
}

export type FullTextResolution =
  | { resolution: 'permitted_open_access'; landing_page: string; pdf_url: string; rights: RightsDecision }
  | { resolution: 'needs_human_access'; landing_page: string; reason: string }
  | { resolution: 'needs_rights_review'; landing_page: string; reason: string }
  | { resolution: 'abstract_only'; reason: string }
  | { resolution: 'unavailable'; reason: string };

export class ArxivSource implements LiteratureSource {
  constructor(private readonly baseUrl = 'https://export.arxiv.org/api/query') {}
  id(): string {
    return 'arxiv';
  }

  static parseAtomXml(xml: string): PaperCandidate[] {
    const out: PaperCandidate[] = [];
    const entryRe = /<entry>([\s\S]*?)<\/entry>/g;
    let m: RegExpExecArray | null;
    while ((m = entryRe.exec(xml)) !== null) {
      const block = m[1] ?? '';
      const rawId = /<id>([\s\S]*?)<\/id>/.exec(block)?.[1]?.trim() ?? '';
      const arxivId = rawId.split('/').pop() || null;
      const title = (/<title>([\s\S]*?)<\/title>/.exec(block)?.[1] ?? 'Untitled').replace(/\s+/g, ' ').trim();
      const abs = /<summary>([\s\S]*?)<\/summary>/.exec(block)?.[1]?.replace(/\s+/g, ' ').trim() ?? null;
      const yearStr = /<published>(\d{4})/.exec(block)?.[1];
      const authors: string[] = [];
      const aRe = /<author>\s*<name>([\s\S]*?)<\/name>\s*<\/author>/g;
      let am: RegExpExecArray | null;
      while ((am = aRe.exec(block)) !== null) {
        if (am[1]) authors.push(am[1].trim());
      }
      out.push({
        identifiers: { doi: null, arxiv: arxivId, semantic_scholar: null, openalex: null },
        title,
        authors,
        year: yearStr ? Number(yearStr) : null,
        venue: 'arXiv',
        abstract_text: abs,
        version_kind: 'preprint',
        landing_page: rawId,
        open_access_pdf_url: arxivId ? `https://arxiv.org/pdf/${arxivId}.pdf` : null,
      });
    }
    return out;
  }

  async search(q: SearchRequest): Promise<SearchPage> {
    const url = new URL(this.baseUrl);
    url.searchParams.set('search_query', `all:${q.query}`);
    url.searchParams.set('start', '0');
    url.searchParams.set('max_results', String(Math.min(50, q.max_results)));
    const resp = await fetch(url);
    if (!resp.ok) throw new DomainError('retry_later', `arXiv HTTP ${resp.status}`);
    const candidates = ArxivSource.parseAtomXml(await resp.text());
    return {
      source_id: this.id(),
      candidates,
      total_available: candidates.length,
      next_cursor: null,
      warnings: ['arXiv preprints are not automatically peer reviewed (§14.2).'],
    };
  }
}

export class SemanticScholarSource implements LiteratureSource {
  constructor(private readonly baseUrl = 'https://api.semanticscholar.org/graph/v1/paper/search') {}
  id(): string {
    return 'semantic_scholar';
  }

  async search(q: SearchRequest): Promise<SearchPage> {
    const url = new URL(this.baseUrl);
    url.searchParams.set('query', q.query);
    url.searchParams.set('limit', String(Math.min(50, q.max_results)));
    url.searchParams.set('fields', 'title,authors,year,venue,abstract,externalIds,openAccessPdf,url');
    const headers: Record<string, string> = {};
    if (process.env.SEMANTIC_SCHOLAR_API_KEY) {
      headers['x-api-key'] = process.env.SEMANTIC_SCHOLAR_API_KEY;
    }
    const resp = await fetch(url, { headers });
    if (resp.status === 429) throw new DomainError('retry_later', 'Semantic Scholar rate limited');
    if (!resp.ok) throw new DomainError('internal_error', `Semantic Scholar HTTP ${resp.status}`);
    const body = (await resp.json()) as { total?: number; data?: Array<Record<string, unknown>> };
    const candidates: PaperCandidate[] = (body.data ?? []).map((item) => {
      const ext = (item.externalIds ?? {}) as Record<string, string | undefined>;
      const oa = (item.openAccessPdf ?? {}) as Record<string, string | undefined>;
      return {
        identifiers: {
          doi: ext.DOI ? normalizeDoi(ext.DOI) : null,
          arxiv: ext.ArXiv ?? null,
          semantic_scholar: typeof item.paperId === 'string' ? item.paperId : null,
          openalex: null,
        },
        title: typeof item.title === 'string' ? item.title : 'Untitled',
        authors: Array.isArray(item.authors)
          ? item.authors.map((a: { name?: string }) => a.name ?? '').filter(Boolean)
          : [],
        year: typeof item.year === 'number' ? item.year : null,
        venue: typeof item.venue === 'string' ? item.venue : null,
        abstract_text: typeof item.abstract === 'string' ? item.abstract : null,
        version_kind: ext.DOI ? 'version_of_record' : 'unknown',
        landing_page: typeof item.url === 'string' ? item.url : '',
        open_access_pdf_url: oa.url ?? null,
      };
    });
    return {
      source_id: this.id(),
      candidates,
      total_available: body.total ?? candidates.length,
      next_cursor: null,
      warnings: [],
    };
  }
}

export function normalizeDoi(raw: string): string {
  return raw.trim().replace(/^https?:\/\/doi\.org\//i, '').replace(/^doi:/i, '').toLowerCase();
}

export function normalizeTitle(raw: string): string {
  return raw.replace(/[^a-zA-Z0-9\s]/g, '').replace(/\s+/g, ' ').trim().toLowerCase();
}

export type DedupOutcome =
  | { kind: 'new_record' }
  | { kind: 'exact_identifier_match'; existing_id: string }
  | { kind: 'version_link_candidate'; existing_id: string; reason: string };

export function checkDeduplication(existing: PaperRecord[], candidate: PaperCandidate): DedupOutcome {
  for (const rec of existing) {
    if (rec.identifiers.doi && candidate.identifiers.doi && normalizeDoi(rec.identifiers.doi) === normalizeDoi(candidate.identifiers.doi)) {
      return { kind: 'exact_identifier_match', existing_id: rec.id };
    }
    if (rec.identifiers.arxiv && candidate.identifiers.arxiv) {
      if (rec.identifiers.arxiv.toLowerCase() === candidate.identifiers.arxiv.toLowerCase()) {
        return { kind: 'exact_identifier_match', existing_id: rec.id };
      }
      const baseA = rec.identifiers.arxiv.split('v')[0]?.toLowerCase();
      const baseB = candidate.identifiers.arxiv.split('v')[0]?.toLowerCase();
      if (baseA && baseA === baseB) {
        return {
          kind: 'version_link_candidate',
          existing_id: rec.id,
          reason: `same arXiv base ID (${baseA}) with distinct version`,
        };
      }
    }
    if (normalizeTitle(rec.title) && normalizeTitle(rec.title) === normalizeTitle(candidate.title)) {
      return {
        kind: 'version_link_candidate',
        existing_id: rec.id,
        reason: 'matching normalized title; human review required before linking preprint vs version-of-record',
      };
    }
  }
  return { kind: 'new_record' };
}

export function resolveFullText(
  candidate: PaperCandidate,
  actor: string,
  now: IsoTimestamp,
): FullTextResolution {
  if (candidate.open_access_pdf_url?.startsWith('https://arxiv.org/pdf/')) {
    return {
      resolution: 'permitted_open_access',
      landing_page: candidate.landing_page,
      pdf_url: candidate.open_access_pdf_url,
      rights: openPublicRights(actor, 'arxiv-public-preprint', now),
    };
  }
  if (candidate.open_access_pdf_url) {
    return {
      resolution: 'needs_rights_review',
      landing_page: candidate.landing_page,
      reason: `open-access URL found (${candidate.open_access_pdf_url}); confirm license before external AI processing`,
    };
  }
  if (candidate.landing_page) {
    return {
      resolution: 'needs_human_access',
      landing_page: candidate.landing_page,
      reason: 'Use visible browser handoff with your institutional login (§14.7).',
    };
  }
  if (candidate.abstract_text) {
    return { resolution: 'abstract_only', reason: 'Only abstract available; do not claim full-text certainty.' };
  }
  return { resolution: 'unavailable', reason: 'No full text or abstract available.' };
}

export interface VisibleBrowserHandoff {
  landing_page: string;
  rights_warning: string;
  allowed_in_sleep_mode: false;
  instructions: string;
}

export function prepareVisibleBrowserHandoff(landingPage: string): VisibleBrowserHandoff {
  if (!/^https?:\/\//i.test(landingPage)) {
    throw new DomainError('security_violation', `refusing non-HTTP browser handoff URL: ${landingPage}`);
  }
  return {
    landing_page: landingPage,
    rights_warning:
      'Institutional access grants local reading rights, not automatic AI ingestion or team redistribution (§14.6).',
    allowed_in_sleep_mode: false,
    instructions: `Open ${landingPage} in your visible browser, sign in manually (including MFA), download permitted material locally, and run \`r2 literature import <path>\` with explicit rights classification.`,
  };
}

export function importLocalPaperFile(
  filePath: string,
  projectId: string,
  title: string,
  rights: RightsDecision,
  now: IsoTimestamp,
): { record: PaperRecord; sections: string[] } {
  checkRightsGate(rights, 'local_read');
  if (!fs.existsSync(filePath)) throw new DomainError('not_found', `file not found: ${filePath}`);
  const bytes = fs.readFileSync(filePath);
  if (bytes.byteLength === 0) throw new DomainError('validation_failed', 'imported paper file is empty');
  const digest = sha256Bytes(bytes);
  const isPdf = bytes.subarray(0, 5).toString('ascii') === '%PDF-';
  const sections = isPdf
    ? ['raw_pdf']
    : bytes
        .toString('utf8')
        .split('\n')
        .filter((l) => l.startsWith('#'))
        .map((l) => l.replace(/^#+\s*/, '').trim());

  const record: PaperRecord = {
    id: newId('pap'),
    project_id: projectId,
    identifiers: { doi: null, arxiv: null, semantic_scholar: null, openalex: null },
    title,
    authors: [],
    year: null,
    venue: null,
    abstract_text: null,
    version_kind: 'unknown',
    linked_version_ids: [],
    bibliographic_status: 'user_imported_unverified_bib',
    retraction_or_correction: null,
    retrievals: [
      {
        source: 'user_upload',
        retrieved_at: now,
        landing_page: filePath,
        access_level: 'full_text',
        document_sha256: digest,
        parse_status: isPdf ? 'pdf_binary_needs_verified_text_extraction' : 'parsed_text_sections',
      },
    ],
    rights,
    review_completeness: 'unreviewed',
    sections_reviewed: [],
    sections_unreviewed: sections,
    observations: [],
  };
  return { record, sections };
}

export function generateNoveltyAssessmentMarkdown(logs: SearchLog[], papers: PaperRecord[]): string {
  const lines = ['# Literature Coverage & Novelty Assessment', '', '## Search Trail'];
  for (const log of logs) {
    lines.push(`- **${log.source}** (\`${log.executed_at}\`): query \`${log.query}\` -> count=${log.result_count}, truncated=${log.truncated}`);
  }
  lines.push('', '## Prior-Art Matrix', '| Paper | Access / Reviewed | Rights | Risk / Next Check |', '|---|---|---|---|');
  let incomplete = 0;
  for (const p of papers) {
    const access = p.retrievals[p.retrievals.length - 1]?.access_level ?? 'metadata_only';
    const risk =
      access !== 'full_text' || p.review_completeness === 'unreviewed'
        ? ((incomplete += 1), 'Obtain/verify full text before claiming novelty')
        : 'Compare against frozen evaluation protocol';
    lines.push(`| ${p.title.replaceAll('|', '/')} | ${access} / ${p.review_completeness} | ${p.rights.classification} | ${risk} |`);
  }
  lines.push(
    '',
    '## Novelty Statement Guard',
    `We did not identify a directly matching method in the searched sources, subject to search coverage limits (${incomplete} paper(s) lack verified full-text review). Absolute novelty is NOT claimed.`,
  );
  return lines.join('\n');
}

export function makeSearchLog(projectId: string, source: string, query: string, page: SearchPage): SearchLog {
  return {
    id: newId('srch'),
    project_id: projectId,
    source,
    query,
    filters: {},
    executed_at: new Date().toISOString(),
    result_count: page.total_available,
    truncated: page.next_cursor !== null,
    warnings: page.warnings,
  };
}
