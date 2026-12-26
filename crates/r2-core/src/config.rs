use crate::error::DomainError;
use crate::id::{ProjectId, Timestamp, UsdMicros};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const CURRENT_SCHEMA_VERSION: u32 = 1;

/// Shared project configuration (`r2.yaml`), aligned with ARCHITECTURE.md §6.3.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProjectConfig {
    pub schema_version: u32,
    pub project: ProjectMetaConfig,
    pub sprint: SprintConfig,
    pub policy: PolicyConfig,
    #[serde(default)]
    pub budget: BudgetConfig,
    #[serde(default)]
    pub research_taste: ResearchTasteConfig,
    #[serde(default)]
    pub literature: LiteratureConfig,
    #[serde(default)]
    pub execution: ExecutionConfig,
    #[serde(default)]
    pub extensions: BTreeMap<String, serde_json::Value>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProjectMetaConfig {
    pub id: ProjectId,
    pub name: String,
    #[serde(default = "default_common_branch")]
    pub common_branch: String,
    #[serde(default = "default_visibility")]
    pub visibility: RepoVisibility,
}

fn default_common_branch() -> String {
    "main".to_string()
}

fn default_visibility() -> RepoVisibility {
    RepoVisibility::Private
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RepoVisibility {
    Private,
    Internal,
    Public,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SprintConfig {
    pub deadline_utc: Timestamp,
    /// Final verification & writing reserve (480m for 72h, 360m for 48h per §7.2).
    #[serde(default = "default_reserve_minutes")]
    pub submission_reserve_minutes: u64,
    #[serde(default = "default_max_parallel")]
    pub max_parallel_tasks: u32,
}

fn default_reserve_minutes() -> u64 {
    480
}

fn default_max_parallel() -> u32 {
    4
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UnknownBudgetPolicy {
    #[default]
    BlockUnattended,
    BlockAll,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PolicyConfig {
    #[serde(default = "default_require_human_for")]
    pub require_human_for: Vec<String>,
    #[serde(default = "default_max_critical_packets")]
    pub max_unreviewed_critical_packets_per_member: u32,
    #[serde(default = "default_max_standard_packets")]
    pub max_unreviewed_standard_packets_per_member: u32,
    #[serde(default)]
    pub unknown_budget_policy: UnknownBudgetPolicy,
    #[serde(default)]
    pub allow_external_submission: bool,
}

fn default_require_human_for() -> Vec<String> {
    vec![
        "change_spec".into(),
        "select_hypothesis".into(),
        "approve_confirmatory_protocol".into(),
        "modify_budget".into(),
        "enable_sleep".into(),
        "promote_claim".into(),
        "export_restricted_artifact".into(),
        "merge_or_submit".into(),
    ]
}

fn default_max_critical_packets() -> u32 {
    1
}

fn default_max_standard_packets() -> u32 {
    3
}

impl Default for PolicyConfig {
    fn default() -> Self {
        Self {
            require_human_for: default_require_human_for(),
            max_unreviewed_critical_packets_per_member: default_max_critical_packets(),
            max_unreviewed_standard_packets_per_member: default_max_standard_packets(),
            unknown_budget_policy: UnknownBudgetPolicy::BlockUnattended,
            allow_external_submission: false,
        }
    }
}

/// Conservative template defaults: budgets are unset (`None`) until explicitly authorized (§6.3).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BudgetConfig {
    pub project_cost_usd_micros: Option<UsdMicros>,
    pub gpu_seconds: Option<u64>,
    pub cpu_seconds: Option<u64>,
    pub review_minutes: Option<u64>,
}

/// Research taste hierarchy layers (§11.5): Constitution > ProjectPolicy > TeamTaste > MemberTaste > TaskStyle.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TasteLayer {
    ScientificConstitution = 5,
    ProjectPolicy = 4,
    TeamTaste = 3,
    MemberTaste = 2,
    TaskStyle = 1,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResearchTasteConfig {
    #[serde(default)]
    pub prefer: Vec<String>,
    #[serde(default)]
    pub avoid: Vec<String>,
    #[serde(default)]
    pub communication: CommunicationTaste,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CommunicationTaste {
    #[serde(default = "default_lang")]
    pub language: String,
    #[serde(default = "default_true")]
    pub plain_english_first: bool,
    #[serde(default = "default_review_mins")]
    pub default_review_minutes: u32,
    #[serde(default = "default_max_bullets")]
    pub maximum_summary_bullets: u32,
}

fn default_lang() -> String {
    "en".to_string()
}
fn default_true() -> bool {
    true
}
fn default_review_mins() -> u32 {
    3
}
fn default_max_bullets() -> u32 {
    5
}

impl Default for CommunicationTaste {
    fn default() -> Self {
        Self {
            language: default_lang(),
            plain_english_first: true,
            default_review_minutes: 3,
            maximum_summary_bullets: 5,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RestrictedContentDefault {
    #[default]
    DenyExternalProcessing,
    RequireExplicitRightsReview,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LiteratureConfig {
    #[serde(default = "default_lit_providers")]
    pub providers: Vec<String>,
    #[serde(default = "default_true")]
    pub full_text_first: bool,
    #[serde(default)]
    pub restricted_content_default: RestrictedContentDefault,
}

fn default_lit_providers() -> Vec<String> {
    vec![
        "arxiv".into(),
        "semantic_scholar".into(),
        "crossref".into(),
        "unpaywall".into(),
        "user_upload".into(),
    ]
}

impl Default for LiteratureConfig {
    fn default() -> Self {
        Self {
            providers: default_lit_providers(),
            full_text_first: true,
            restricted_content_default: RestrictedContentDefault::DenyExternalProcessing,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NetworkDefault {
    #[default]
    Deny,
    AllowApprovedEgress,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExecutionConfig {
    #[serde(default)]
    pub network_default: NetworkDefault,
    #[serde(default = "default_max_retries")]
    pub max_retries: u32,
    #[serde(default = "default_max_wall")]
    pub max_task_wall_seconds: u64,
    #[serde(default)]
    pub allow_unattended_without_verified_isolation: bool,
}

fn default_max_retries() -> u32 {
    1
}

fn default_max_wall() -> u64 {
    3600
}

impl Default for ExecutionConfig {
    fn default() -> Self {
        Self {
            network_default: NetworkDefault::Deny,
            max_retries: 1,
            max_task_wall_seconds: 3600,
            allow_unattended_without_verified_isolation: false,
        }
    }
}

impl ProjectConfig {
    pub fn conservative_template(
        id: ProjectId,
        name: impl Into<String>,
        deadline_utc: Timestamp,
    ) -> Self {
        Self {
            schema_version: CURRENT_SCHEMA_VERSION,
            project: ProjectMetaConfig {
                id,
                name: name.into(),
                common_branch: default_common_branch(),
                visibility: RepoVisibility::Private,
            },
            sprint: SprintConfig {
                deadline_utc,
                submission_reserve_minutes: default_reserve_minutes(),
                max_parallel_tasks: default_max_parallel(),
            },
            policy: PolicyConfig::default(),
            budget: BudgetConfig::default(), // Explicitly unset!
            research_taste: ResearchTasteConfig {
                prefer: vec![
                    "principled lightweight methods".into(),
                    "reproducible baselines".into(),
                    "clear failure analysis".into(),
                ],
                avoid: vec![
                    "expensive unmotivated search".into(),
                    "arbitrary metric selection".into(),
                ],
                communication: CommunicationTaste::default(),
            },
            literature: LiteratureConfig::default(),
            execution: ExecutionConfig::default(),
            extensions: BTreeMap::new(),
        }
    }

    pub fn from_yaml_str(raw: &str) -> Result<Self, DomainError> {
        let cfg: Self = serde_yaml::from_str(raw)
            .map_err(|e| DomainError::Validation(format!("invalid r2.yaml: {e}")))?;
        cfg.validate()?;
        Ok(cfg)
    }

    pub fn validate(&self) -> Result<(), DomainError> {
        if self.schema_version != CURRENT_SCHEMA_VERSION {
            return Err(DomainError::UnsupportedSchema(self.schema_version));
        }
        if self.project.name.trim().is_empty() {
            return Err(DomainError::Validation(
                "project.name must not be empty".into(),
            ));
        }
        if self.project.common_branch.trim().is_empty() {
            return Err(DomainError::Validation(
                "project.common_branch must not be empty".into(),
            ));
        }
        if self.sprint.max_parallel_tasks == 0 {
            return Err(DomainError::Validation(
                "sprint.max_parallel_tasks must be >= 1".into(),
            ));
        }
        if self.execution.max_task_wall_seconds == 0 {
            return Err(DomainError::Validation(
                "execution.max_task_wall_seconds must be >= 1".into(),
            ));
        }
        if self.policy.max_unreviewed_critical_packets_per_member == 0 {
            return Err(DomainError::Validation(
                "policy.max_unreviewed_critical_packets_per_member must be >= 1".into(),
            ));
        }
        // Scientific constitution guard (§11.5): taste must never request hiding negative results.
        for pref in &self.research_taste.prefer {
            let lower = pref.to_ascii_lowercase();
            if lower.contains("hide negative")
                || lower.contains("omit negative")
                || lower.contains("only positive results")
                || lower.contains("drop contradictory")
            {
                return Err(DomainError::Validation(format!(
                    "research_taste.prefer violates scientific constitution (INV-08): '{pref}'"
                )));
            }
        }
        Ok(())
    }
}
