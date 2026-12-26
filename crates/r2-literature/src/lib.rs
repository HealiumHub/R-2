use async_trait::async_trait;
use chrono::Utc;
use r2_core::*;
use r2_policy::{RightsBoundary, RightsGate};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum SearchError {
    #[error("authentication required for {0}")]
    AuthRequired(String),
    #[error("rate limited by {0}")]
    RateLimited(String),
    #[error("network/source error: {0}")]
    SourceUnavailable(String),
    #[error("parse error: {0}")]
    ParseError(String),
    #[error("rights denied: {0}")]
    RightsDenied(String),
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SearchRequest {
    pub project_id: ProjectId,
    pub research_question: String,
    pub query: String,
    pub max_results: usize,
    pub year_from: Option<u16>,
    pub cursor: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PaperCandidate {
    pub identifiers: PaperIdentifiers,
    pub title: String,
    pub authors: Vec<String>,
    pub year: Option<u16>,
    pub venue: Option<String>,
    pub abstract_text: Option<String>,
    pub version_kind: PaperVersionKind,
    pub landing_page: String,
    pub open_access_pdf_url: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SearchPage {
    pub source_id: SourceId,
    pub candidates: Vec<PaperCandidate>,
    pub total_available: Option<u64>,
    pub next_cursor: Option<String>,
    pub warnings: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RelationKind {
    Citations,
    References,
}

/// Full-text resolution state from ARCHITECTURE.md §14.3.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "resolution", rename_all = "snake_case")]
pub enum FullTextResolution {
    PermittedOpenAccess {
        landing_page: String,
        pdf_url: String,
        rights: RightsDecision,
    },
    NeedsHumanAccess {
        landing_page: String,
        reason: String,
    },
    NeedsRightsReview {
        landing_page: String,
        reason: String,
    },
    PartialText {
        known_sections: Vec<String>,
    },
    AbstractOnly {
        reason: String,
    },
    Unavailable {
        reason: String,
    },
}

#[async_trait]
pub trait LiteratureSource: Send + Sync {
    fn id(&self) -> SourceId;
    async fn search(&self, q: SearchRequest) -> Result<SearchPage, SearchError>;
}

/// arXiv Atom API adapter (§14.2, R2-028).
pub struct ArxivSource {
    base_url: String,
    client: reqwest::Client,
}

impl Default for ArxivSource {
    fn default() -> Self {
        Self::new("https://export.arxiv.org/api/query")
    }
}

impl ArxivSource {
    pub fn new(base_url: impl Into<String>) -> Self {
        Self {
            base_url: base_url.into(),
            client: reqwest::Client::new(),
        }
    }

    pub fn parse_atom_xml(xml: &str) -> Vec<PaperCandidate> {
        let entry_re = Regex::new(r"(?s)<entry>(.*?)</entry>").expect("valid regex");
        let id_re = Regex::new(r"(?s)<id>(.*?)</id>").expect("valid regex");
        let title_re = Regex::new(r"(?s)<title>(.*?)</title>").expect("valid regex");
        let summary_re = Regex::new(r"(?s)<summary>(.*?)</summary>").expect("valid regex");
        let pub_re = Regex::new(r"(?s)<published>(\d{4})").expect("valid regex");
        let author_re =
            Regex::new(r"(?s)<author>\s*<name>(.*?)</name>\s*</author>").expect("valid regex");

        let mut out = Vec::new();
        for cap in entry_re.captures_iter(xml) {
            let block = &cap[1];
            let raw_id = id_re
                .captures(block)
                .map(|c| c[1].trim().to_string())
                .unwrap_or_default();
            let arxiv_id = raw_id
                .rsplit('/')
                .next()
                .map(|s| s.to_string())
                .filter(|s| !s.is_empty());
            let title = title_re
                .captures(block)
                .map(|c| c[1].split_whitespace().collect::<Vec<_>>().join(" "))
                .unwrap_or_else(|| "Untitled arXiv preprint".into());
            let abstract_text = summary_re
                .captures(block)
                .map(|c| c[1].split_whitespace().collect::<Vec<_>>().join(" "));
            let year = pub_re
                .captures(block)
                .and_then(|c| c[1].parse::<u16>().ok());
            let authors: Vec<String> = author_re
                .captures_iter(block)
                .map(|c| c[1].trim().to_string())
                .collect();
            let pdf_url = arxiv_id
                .as_ref()
                .map(|id| format!("https://arxiv.org/pdf/{id}.pdf"));
            out.push(PaperCandidate {
                identifiers: PaperIdentifiers {
                    arxiv: arxiv_id,
                    ..Default::default()
                },
                title,
                authors,
                year,
                venue: Some("arXiv".into()),
                abstract_text,
                version_kind: PaperVersionKind::Preprint,
                landing_page: raw_id,
                open_access_pdf_url: pdf_url,
            });
        }
        out
    }
}

#[async_trait]
impl LiteratureSource for ArxivSource {
    fn id(&self) -> SourceId {
        SourceId::from_raw("arxiv")
    }

    async fn search(&self, q: SearchRequest) -> Result<SearchPage, SearchError> {
        let resp = self
            .client
            .get(&self.base_url)
            .query(&[
                ("search_query", format!("all:{}", q.query)),
                ("start", "0".into()),
                ("max_results", q.max_results.min(50).to_string()),
            ])
            .send()
            .await
            .map_err(|e| SearchError::SourceUnavailable(e.to_string()))?;
        if resp.status().as_u16() == 429 {
            return Err(SearchError::RateLimited("arxiv".into()));
        }
        let xml = resp
            .text()
            .await
            .map_err(|e| SearchError::ParseError(e.to_string()))?;
        let candidates = Self::parse_atom_xml(&xml);
        Ok(SearchPage {
            source_id: self.id(),
            total_available: Some(candidates.len() as u64),
            candidates,
            next_cursor: None,
            warnings: vec!["arXiv preprints are not automatically peer reviewed (§14.2).".into()],
        })
    }
}

/// Semantic Scholar Academic Graph adapter (§14.2, R2-028).
pub struct SemanticScholarSource {
    base_url: String,
    api_key_env: String,
    client: reqwest::Client,
}

impl Default for SemanticScholarSource {
    fn default() -> Self {
        Self::new("https://api.semanticscholar.org/graph/v1/paper/search")
    }
}

impl SemanticScholarSource {
    pub fn new(base_url: impl Into<String>) -> Self {
        Self {
            base_url: base_url.into(),
            api_key_env: "SEMANTIC_SCHOLAR_API_KEY".into(),
            client: reqwest::Client::new(),
        }
    }

    pub fn parse_json_response(val: &serde_json::Value) -> Vec<PaperCandidate> {
        let Some(arr) = val.get("data").and_then(|v| v.as_array()) else {
            return vec![];
        };
        arr.iter()
            .map(|item| {
                let s2_id = item
                    .get("paperId")
                    .and_then(|v| v.as_str())
                    .map(String::from);
                let doi = item
                    .pointer("/externalIds/DOI")
                    .and_then(|v| v.as_str())
                    .map(normalize_doi);
                let arxiv = item
                    .pointer("/externalIds/ArXiv")
                    .and_then(|v| v.as_str())
                    .map(String::from);
                let title = item
                    .get("title")
                    .and_then(|v| v.as_str())
                    .unwrap_or("Untitled")
                    .to_string();
                let authors = item
                    .get("authors")
                    .and_then(|v| v.as_array())
                    .map(|a| {
                        a.iter()
                            .filter_map(|x| {
                                x.get("name").and_then(|n| n.as_str()).map(String::from)
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                let year = item.get("year").and_then(|v| v.as_u64()).map(|y| y as u16);
                let venue = item.get("venue").and_then(|v| v.as_str()).map(String::from);
                let abstract_text = item
                    .get("abstract")
                    .and_then(|v| v.as_str())
                    .map(String::from);
                let oa_pdf = item
                    .pointer("/openAccessPdf/url")
                    .and_then(|v| v.as_str())
                    .map(String::from);
                let url = item
                    .get("url")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                PaperCandidate {
                    identifiers: PaperIdentifiers {
                        doi,
                        arxiv,
                        semantic_scholar: s2_id,
                        openalex: None,
                    },
                    title,
                    authors,
                    year,
                    venue,
                    abstract_text,
                    version_kind: if item.pointer("/externalIds/DOI").is_some() {
                        PaperVersionKind::VersionOfRecord
                    } else {
                        PaperVersionKind::Unknown
                    },
                    landing_page: url,
                    open_access_pdf_url: oa_pdf,
                }
            })
            .collect()
    }
}

#[async_trait]
impl LiteratureSource for SemanticScholarSource {
    fn id(&self) -> SourceId {
        SourceId::from_raw("semantic_scholar")
    }

    async fn search(&self, q: SearchRequest) -> Result<SearchPage, SearchError> {
        let mut req = self.client.get(&self.base_url).query(&[
            ("query", q.query.as_str()),
            ("limit", &q.max_results.min(50).to_string()),
            (
                "fields",
                "title,authors,year,venue,abstract,externalIds,openAccessPdf,url",
            ),
        ]);
        if let Ok(key) = std::env::var(&self.api_key_env) {
            req = req.header("x-api-key", key);
        }
        let resp = req
            .send()
            .await
            .map_err(|e| SearchError::SourceUnavailable(e.to_string()))?;
        if resp.status().as_u16() == 429 {
            return Err(SearchError::RateLimited("semantic_scholar".into()));
        }
        if resp.status().as_u16() == 401 || resp.status().as_u16() == 403 {
            return Err(SearchError::AuthRequired("semantic_scholar".into()));
        }
        let val: serde_json::Value = resp
            .json()
            .await
            .map_err(|e| SearchError::ParseError(e.to_string()))?;
        let total = val.get("total").and_then(|v| v.as_u64());
        let candidates = Self::parse_json_response(&val);
        Ok(SearchPage {
            source_id: self.id(),
            candidates,
            total_available: total,
            next_cursor: None,
            warnings: vec![],
        })
    }
}

pub fn normalize_doi(raw: &str) -> String {
    raw.trim()
        .trim_start_matches("https://doi.org/")
        .trim_start_matches("http://doi.org/")
        .trim_start_matches("doi:")
        .to_ascii_lowercase()
}

pub fn normalize_title(raw: &str) -> String {
    raw.chars()
        .filter(|c| c.is_ascii_alphanumeric() || c.is_whitespace())
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase()
}

/// Deduplication decision preserving version distinctions (§14.4, R2-027):
/// exact identifier matches link/merge metadata; fuzzy title matches emit a review warning
/// rather than destructively merging distinct works.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DedupOutcome {
    NewRecord,
    ExactIdentifierMatch(PaperId),
    VersionLinkCandidate {
        existing_id: PaperId,
        reason: String,
    },
}

pub fn check_deduplication(existing: &[PaperRecord], candidate: &PaperCandidate) -> DedupOutcome {
    for rec in existing {
        if let (Some(a), Some(b)) = (&rec.identifiers.doi, &candidate.identifiers.doi) {
            if normalize_doi(a) == normalize_doi(b) {
                return DedupOutcome::ExactIdentifierMatch(rec.id.clone());
            }
        }
        if let (Some(a), Some(b)) = (&rec.identifiers.arxiv, &candidate.identifiers.arxiv) {
            if a.eq_ignore_ascii_case(b) {
                return DedupOutcome::ExactIdentifierMatch(rec.id.clone());
            }
            // Different version of same arXiv paper -> link versions, do NOT collapse!
            let base_a = a.split('v').next().unwrap_or(a);
            let base_b = b.split('v').next().unwrap_or(b);
            if base_a.eq_ignore_ascii_case(base_b) {
                return DedupOutcome::VersionLinkCandidate {
                    existing_id: rec.id.clone(),
                    reason: format!("same arXiv base ID ({base_a}) with different version"),
                };
            }
        }
        if let (Some(a), Some(b)) = (
            &rec.identifiers.semantic_scholar,
            &candidate.identifiers.semantic_scholar,
        ) {
            if a == b {
                return DedupOutcome::ExactIdentifierMatch(rec.id.clone());
            }
        }
        if normalize_title(&rec.title) == normalize_title(&candidate.title) && !rec.title.is_empty()
        {
            return DedupOutcome::VersionLinkCandidate {
                existing_id: rec.id.clone(),
                reason: "matching normalized title (possibly preprint vs version-of-record); human review required before linking".into(),
            };
        }
    }
    DedupOutcome::NewRecord
}

/// Resolves legal full-text availability without paywall bypass (§14.4, §14.6, §14.7).
pub fn resolve_full_text(
    candidate: &PaperCandidate,
    actor: MemberId,
    now: Timestamp,
) -> FullTextResolution {
    if let Some(pdf_url) = &candidate.open_access_pdf_url {
        if pdf_url.starts_with("https://arxiv.org/pdf/") {
            let mut rights = RightsDecision::open_public(actor, "arxiv-public-preprint", now);
            rights.classification = DataClass::Public;
            return FullTextResolution::PermittedOpenAccess {
                landing_page: candidate.landing_page.clone(),
                pdf_url: pdf_url.clone(),
                rights,
            };
        }
        return FullTextResolution::NeedsRightsReview {
            landing_page: candidate.landing_page.clone(),
            reason: format!(
                "open-access link found ({pdf_url}); confirm license before external AI processing or team sharing (§14.6)"
            ),
        };
    }
    if !candidate.landing_page.is_empty() {
        return FullTextResolution::NeedsHumanAccess {
            landing_page: candidate.landing_page.clone(),
            reason: "No verified open-access full text; use visible browser handoff with your institutional login (§14.7).".into(),
        };
    }
    if candidate.abstract_text.is_some() {
        return FullTextResolution::AbstractOnly {
            reason: "Only abstract metadata available; do not assert full-text methodological certainty.".into(),
        };
    }
    FullTextResolution::Unavailable {
        reason: "No full text or abstract available.".into(),
    }
}

/// Visible Browser Handoff v1 descriptor (§14.7, R2-054):
/// Opens only an explicit approved URL; never captures credentials or exports cookies.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct VisibleBrowserHandoff {
    pub landing_page: String,
    pub rights_warning: String,
    pub allowed_in_sleep_mode: bool,
    pub instructions: String,
}

pub fn prepare_visible_browser_handoff(
    landing_page: &str,
) -> Result<VisibleBrowserHandoff, DomainError> {
    if !(landing_page.starts_with("https://") || landing_page.starts_with("http://")) {
        return Err(DomainError::SecurityViolation(format!(
            "refusing non-HTTP browser handoff URL: {landing_page}"
        )));
    }
    Ok(VisibleBrowserHandoff {
        landing_page: landing_page.into(),
        rights_warning: "Institutional access grants local reading rights, not automatic AI ingestion or team redistribution (§14.6).".into(),
        allowed_in_sleep_mode: false,
        instructions: format!(
            "Open {landing_page} in your visible browser, sign in manually (including MFA), download permitted material locally, and run `r2 literature import <path>` with explicit rights classification."
        ),
    })
}

/// Rights-aware local file import with SHA-256 verification and page/section anchor extraction (R2-029).
pub fn import_local_paper_file(
    path: &Path,
    project_id: ProjectId,
    title: String,
    rights: RightsDecision,
    now: Timestamp,
) -> Result<(PaperRecord, Vec<String>), DomainError> {
    RightsGate::check(&rights, RightsBoundary::LocalRead)?;
    let bytes = fs::read(path)
        .map_err(|e| DomainError::NotFound(format!("read literature file failed: {e}")))?;
    if bytes.is_empty() {
        return Err(DomainError::Validation(
            "imported paper file is empty".into(),
        ));
    }
    let digest = sha256_bytes(&bytes);
    let is_pdf = bytes.starts_with(b"%PDF-");
    let (parse_status, sections) = if is_pdf {
        // Safe deterministic header check without executing untrusted PDF scripts
        (
            "pdf_binary_needs_verified_text_extraction".into(),
            vec!["raw_pdf".into()],
        )
    } else if let Ok(text) = std::str::from_utf8(&bytes) {
        let headings: Vec<String> = text
            .lines()
            .filter(|l| l.starts_with('#'))
            .map(|l| l.trim_start_matches('#').trim().to_string())
            .collect();
        ("parsed_text_sections".into(), headings)
    } else {
        return Err(DomainError::Validation(
            "unsupported binary file format; supply PDF or UTF-8 text/markdown".into(),
        ));
    };

    let record = PaperRecord {
        id: PaperId::new(),
        project_id,
        identifiers: PaperIdentifiers::default(),
        title,
        authors: vec![],
        year: None,
        venue: None,
        abstract_text: None,
        version_kind: PaperVersionKind::Unknown,
        linked_version_ids: vec![],
        bibliographic_status: "user_imported_unverified_bib".into(),
        retraction_or_correction: None,
        retrievals: vec![PaperRetrieval {
            source: "user_upload".into(),
            retrieved_at: now,
            landing_page: path.display().to_string(),
            access_level: AccessLevel::FullText,
            document_sha256: Some(digest),
            parse_status,
        }],
        rights,
        review_completeness: ReviewCompleteness::Unreviewed,
        sections_reviewed: vec![],
        sections_unreviewed: sections.clone(),
        observations: vec![],
    };
    Ok((record, sections))
}

/// Generates a prior-art novelty assessment report enforcing §14.8 honesty rules
/// (explicitly surfaces abstract-only/inaccessible papers and forbids "100% novel").
pub fn generate_novelty_assessment_markdown(logs: &[SearchLog], papers: &[PaperRecord]) -> String {
    let mut lines = vec![
        "# Literature Coverage & Novelty Assessment".to_string(),
        String::new(),
        "## Search Trail".to_string(),
    ];
    for log in logs {
        lines.push(format!(
            "- **{}** (`{}`): query `{}` -> count={:?}, truncated={}",
            log.source,
            log.executed_at.format("%Y-%m-%d %H:%M UTC"),
            log.query,
            log.result_count,
            log.truncated
        ));
    }
    lines.push(String::new());
    lines.push("## Prior-Art Matrix".to_string());
    lines.push("| Paper | Access / Reviewed | Rights | Risk / Next Check |".to_string());
    lines.push("|---|---|---|---|".to_string());

    let mut incomplete_count = 0usize;
    for p in papers {
        let access = p
            .retrievals
            .last()
            .map(|r| format!("{:?}", r.access_level))
            .unwrap_or_else(|| "MetadataOnly".into());
        let risk =
            if access != "FullText" || p.review_completeness == ReviewCompleteness::Unreviewed {
                incomplete_count += 1;
                "Obtain/verify full text before claiming novelty"
            } else {
                "Compare against frozen evaluation protocol"
            };
        lines.push(format!(
            "| {} | {} / {:?} | {:?} | {} |",
            p.title.replace('|', "/"),
            access,
            p.review_completeness,
            p.rights.classification,
            risk
        ));
    }
    lines.push(String::new());
    lines.push("## Novelty Statement Guard".to_string());
    lines.push(format!(
        "We did not identify a directly matching method in the searched sources, subject to search coverage limits ({} paper(s) lack verified full-text review). Absolute novelty is NOT claimed.",
        incomplete_count
    ));
    lines.join("\n")
}

/// Builds a deterministic SearchLog entry for auditability (§14.4).
pub fn make_search_log(
    project_id: ProjectId,
    source: impl Into<String>,
    query: impl Into<String>,
    page: &SearchPage,
) -> SearchLog {
    SearchLog {
        id: SearchLogId::new(),
        project_id,
        source: source.into(),
        query: query.into(),
        filters: BTreeMap::new(),
        executed_at: Utc::now(),
        result_count: page.total_available,
        truncated: page.next_cursor.is_some(),
        warnings: page.warnings.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arxiv_xml_parser_and_version_aware_dedup() {
        let xml = r#"
<feed>
  <entry>
    <id>http://arxiv.org/abs/2601.12345v1</id>
    <published>2026-01-15T00:00:00Z</published>
    <title>Adaptive Feature Reuse for Edge Detection</title>
    <summary>We study selective caching.</summary>
    <author><name>Jane Doe</name></author>
  </entry>
</feed>"#;
        let parsed = ArxivSource::parse_atom_xml(xml);
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].identifiers.arxiv.as_deref(), Some("2601.12345v1"));
        assert_eq!(parsed[0].year, Some(2026));

        let now = Utc::now();
        let rec = PaperRecord {
            id: PaperId::new(),
            project_id: ProjectId::from_raw("prj-1"),
            identifiers: parsed[0].identifiers.clone(),
            title: parsed[0].title.clone(),
            authors: parsed[0].authors.clone(),
            year: parsed[0].year,
            venue: parsed[0].venue.clone(),
            abstract_text: parsed[0].abstract_text.clone(),
            version_kind: PaperVersionKind::Preprint,
            linked_version_ids: vec![],
            bibliographic_status: "verified".into(),
            retraction_or_correction: None,
            retrievals: vec![],
            rights: RightsDecision::open_public(MemberId::from_raw("m1"), "arxiv", now),
            review_completeness: ReviewCompleteness::Unreviewed,
            sections_reviewed: vec![],
            sections_unreviewed: vec![],
            observations: vec![],
        };

        // v2 of same arXiv paper -> VersionLinkCandidate, not destructive collapse!
        let mut v2 = parsed[0].clone();
        v2.identifiers.arxiv = Some("2601.12345v2".into());
        assert!(matches!(
            check_deduplication(&[rec], &v2),
            DedupOutcome::VersionLinkCandidate { .. }
        ));
    }

    #[test]
    fn browser_handoff_blocks_non_http_and_never_allows_sleep() {
        assert!(prepare_visible_browser_handoff("javascript:alert(1)").is_err());
        let h = prepare_visible_browser_handoff("https://dl.acm.org/doi/10.1145/example").unwrap();
        assert!(!h.allowed_in_sleep_mode);
    }
}
