use chrono::Utc;
use r2_core::*;
use r2_policy::SecretScanner;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Preview shown to human before initializing a project or remote GitHub repo (§4.2).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct InitPreview {
    pub local_dir: PathBuf,
    pub project_id: ProjectId,
    pub project_name: String,
    pub common_branch: String,
    pub visibility: RepoVisibility,
    pub local_only: bool,
    pub files_to_create: Vec<String>,
}

/// Safe, direct-argv Git wrapper with zero shell interpolation (§3.5, §4.2, §4.3).
/// Enforces no force-push and no bot merge into protected common branch (INV-05).
pub struct GitRepo {
    root: PathBuf,
}

impl GitRepo {
    pub fn open(root: impl AsRef<Path>) -> Self {
        Self {
            root: root.as_ref().to_path_buf(),
        }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    fn run_git(&self, args: &[&str]) -> Result<String, DomainError> {
        let output = Command::new("git")
            .args(args)
            .current_dir(&self.root)
            .output()
            .map_err(|e| DomainError::Internal(format!("failed to invoke git: {e}")))?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            return Err(DomainError::Conflict(format!(
                "git {:?} failed: {}",
                args,
                stderr.trim()
            )));
        }
        Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
    }

    /// Initializes a research project repository matching ARCHITECTURE.md §5.1 template.
    /// Idempotent/safe on repeated runs (R2-009).
    pub fn init_research_project(
        dir: impl AsRef<Path>,
        project_id: ProjectId,
        project_name: &str,
        deadline_utc: Timestamp,
        research_question: &str,
    ) -> Result<(Self, ProjectConfig, String), DomainError> {
        let root = dir.as_ref().to_path_buf();
        fs::create_dir_all(&root)
            .map_err(|e| DomainError::Internal(format!("create project dir failed: {e}")))?;

        let cfg =
            ProjectConfig::conservative_template(project_id.clone(), project_name, deadline_utc);
        cfg.validate()?;

        // Create §5.1 directory layout
        for sub in [
            ".r2/templates",
            "decisions",
            "literature/searches",
            "literature/records",
            "literature/reviews",
            "hypotheses",
            "protocols",
            "experiments/plans",
            "experiments/runs",
            "experiments/comparisons",
            "src",
            "datasets",
            "findings",
            "manuscript/sections",
            "manuscript/figures",
            "manuscript/tables",
            "manuscript/supplement",
            "reports",
            "environment",
            "scripts",
            ".github",
        ] {
            fs::create_dir_all(root.join(sub))
                .map_err(|e| DomainError::Internal(format!("create dir {sub} failed: {e}")))?;
        }

        write_if_missing(
            &root.join(".gitignore"),
            ".r2/local/\n*.db\n*.db-wal\n*.db-shm\n*.env\n.env*\ndatasets/raw/\ncheckpoints/\nlogs/\n",
        )?;
        write_if_missing(&root.join(".r2/schema-version"), "1\n")?;

        let r2_yaml =
            serde_yaml::to_string(&cfg).map_err(|e| DomainError::Serialization(e.to_string()))?;
        write_if_missing(&root.join("r2.yaml"), &r2_yaml)?;

        let spec_yaml = format!(
            "schema_version: 1\nproject_id: {}\nresearch_question: {:?}\ntarget_contribution: \"TBD (requires lead approval)\"\nsuccess_criteria:\n  - \"Defensible, reproducible evaluation (positive or negative result)\"\nnon_goals:\n  - \"Unverified SOTA claims\"\n",
            project_id, research_question
        );
        write_if_missing(&root.join(".r2/spec.yaml"), &spec_yaml)?;

        write_if_missing(
            &root.join("SPEC.md"),
            &format!(
                "# Research Specification — {project_name}\n\n\
                 > Human-readable projection of `.r2/spec.yaml` (authoritative for machine checks).\n\n\
                 ## Research Question\n{research_question}\n\n\
                 ## Scientific Principles\nSee `CONSTITUTION.md`.\n"
            ),
        )?;

        write_if_missing(
            &root.join("CONSTITUTION.md"),
            "# Scientific Constitution\n\n\
             1. Negative, null, and inconclusive runs are preserved (INV-08).\n\
             2. Protocols are versioned and frozen before confirmatory evaluation (INV-06).\n\
             3. Exploratory and confirmatory experiments are strictly separated (INV-14).\n\
             4. Every manuscript number links to verified evidence or cited source locations (NFR-06).\n\
             5. No credentials or restricted licensed PDFs may be committed to Git (NFR-03, INV-11).\n",
        )?;

        write_if_missing(
            &root.join("README.md"),
            &format!(
                "# {project_name}\n\n\
                 Managed by R-2 (`r2.yaml`, schema v1).\n\n\
                 - `SPEC.md` / `.r2/spec.yaml`: Agreed research specification\n\
                 - `CONSTITUTION.md`: Non-negotiable scientific principles\n\
                 - `STATUS.md`: Generated accepted-state digest\n"
            ),
        )?;

        write_if_missing(
            &root.join("STATUS.md"),
            &format!(
                "# Project Status Digest\n\n\
                 _Generated by R-2 on {} (read-only projection of accepted state)._\n\n\
                 - Phase: Kickoff\n\
                 - Budget: Unset (human authorization required before paid/unattended work)\n",
                Utc::now().to_rfc3339()
            ),
        )?;

        write_if_missing(
            &root.join(".github/pull_request_template.md"),
            "## Scientific Intent\n- Task ID:\n- Spec/Protocol Digest:\n\n## Evidence & Review Checklist\n- [ ] Negative/contradictory findings preserved\n- [ ] No secrets or restricted PDFs included\n- [ ] Human review required before merge\n",
        )?;

        let repo = Self::open(&root);
        if !root.join(".git").exists() {
            repo.run_git(&["init", "-b", &cfg.project.common_branch])?;
            let _ = repo.run_git(&["config", "user.name", "R-2 Researcher"]);
            let _ = repo.run_git(&["config", "user.email", "researcher@r2.local"]);
        }

        // Pre-commit secret & size check before initial commit (FR-24, §5.3)
        repo.scan_tree_for_secrets_and_size(&SecretScanner::default(), 10 * 1024 * 1024)?;

        let status = repo.run_git(&["status", "--porcelain"])?;
        if !status.is_empty() {
            repo.run_git(&["add", "-A"])?;
            repo.run_git(&["commit", "-m", "r2: initialize research project template"])?;
        }

        let head = repo.head_commit()?;
        Ok((repo, cfg, head))
    }

    pub fn head_commit(&self) -> Result<String, DomainError> {
        self.run_git(&["rev-parse", "HEAD"])
    }

    pub fn is_dirty(&self) -> Result<bool, DomainError> {
        let out = self.run_git(&["status", "--porcelain"])?;
        Ok(!out.is_empty())
    }

    /// Creates an isolated member task branch & worktree pinned to `accepted_commit` (§4.3).
    pub fn create_task_worktree(
        &self,
        member_slug: &str,
        task_slug: &str,
        accepted_commit: &str,
        worktree_dir: impl AsRef<Path>,
    ) -> Result<String, DomainError> {
        let safe_member = sanitize_branch_segment(member_slug)?;
        let safe_task = sanitize_branch_segment(task_slug)?;
        let branch = format!("{safe_member}/{safe_task}");
        let wt_str = worktree_dir.as_ref().to_string_lossy().to_string();
        self.run_git(&["worktree", "add", "-b", &branch, &wt_str, accepted_commit])?;
        Ok(branch)
    }

    /// Removes a task worktree cleanly.
    pub fn remove_worktree(&self, worktree_dir: impl AsRef<Path>) -> Result<(), DomainError> {
        let wt_str = worktree_dir.as_ref().to_string_lossy().to_string();
        self.run_git(&["worktree", "remove", "--force", &wt_str])?;
        Ok(())
    }

    /// Pre-commit/pre-push deterministic check for secrets and oversized blobs (§5.3, FR-24).
    pub fn scan_tree_for_secrets_and_size(
        &self,
        scanner: &SecretScanner,
        max_file_bytes: u64,
    ) -> Result<(), DomainError> {
        scan_dir_recursive(&self.root, scanner, max_file_bytes)
    }

    /// Checks whether a spec/policy revision change invalidates active tasks (§4.3).
    pub fn compute_spec_change_impact(
        old_commit: &str,
        new_commit: &str,
        tasks: &[Task],
    ) -> Vec<(TaskId, String)> {
        if old_commit == new_commit {
            return vec![];
        }
        tasks
            .iter()
            .filter(|t| !t.state.is_terminal() && t.snapshot.accepted_commit != new_commit)
            .map(|t| {
                (
                    t.id.clone(),
                    format!(
                        "task {} pinned to {} is stale against accepted commit {}; re-approval required",
                        t.alias, t.snapshot.accepted_commit, new_commit
                    ),
                )
            })
            .collect()
    }
}

/// Checks whether `gh` CLI is installed and authenticated (used by `r2 doctor` and §4.2).
pub fn probe_gh_cli() -> (bool, String) {
    match Command::new("gh").args(["auth", "status"]).output() {
        Ok(out) if out.status.success() => (true, "gh CLI authenticated".into()),
        Ok(out) => (
            false,
            format!(
                "gh CLI present but unauthenticated: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            ),
        ),
        Err(_) => (false, "gh CLI not installed".into()),
    }
}

fn sanitize_branch_segment(raw: &str) -> Result<String, DomainError> {
    let cleaned: String = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    let trimmed = cleaned.trim_matches('-').to_string();
    if trimmed.is_empty() || trimmed.contains("..") {
        return Err(DomainError::Validation(format!(
            "invalid git branch segment: '{raw}'"
        )));
    }
    Ok(trimmed)
}

fn write_if_missing(path: &Path, content: &str) -> Result<(), DomainError> {
    if !path.exists() {
        fs::write(path, content)
            .map_err(|e| DomainError::Internal(format!("write {} failed: {e}", path.display())))?;
    }
    Ok(())
}

fn scan_dir_recursive(
    dir: &Path,
    scanner: &SecretScanner,
    max_file_bytes: u64,
) -> Result<(), DomainError> {
    for entry in fs::read_dir(dir)
        .map_err(|e| DomainError::Internal(format!("read_dir {} failed: {e}", dir.display())))?
    {
        let entry = entry.map_err(|e| DomainError::Internal(e.to_string()))?;
        let path = entry.path();
        let name = entry.file_name();
        if name == ".git" || name == "target" || name == "local" {
            continue;
        }
        let meta = fs::symlink_metadata(&path).map_err(|e| DomainError::Internal(e.to_string()))?;
        if meta.file_type().is_symlink() {
            continue;
        }
        if meta.is_dir() {
            scan_dir_recursive(&path, scanner, max_file_bytes)?;
        } else if meta.is_file() {
            if meta.len() > max_file_bytes {
                return Err(DomainError::Validation(format!(
                    "file {} ({} bytes) exceeds max Git file size {} bytes (§5.3)",
                    path.display(),
                    meta.len(),
                    max_file_bytes
                )));
            }
            if let Ok(text) = fs::read_to_string(&path) {
                scanner.assert_clean(&text, &path.display().to_string())?;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn init_and_isolated_task_worktree_succeed_and_secret_scan_blocks_keys() {
        let dir = tempfile::tempdir().unwrap();
        let repo_dir = dir.path().join("my-research");
        let (repo, cfg, head) = GitRepo::init_research_project(
            &repo_dir,
            ProjectId::from_raw("prj-git-test"),
            "Git Test Sprint",
            Utc::now() + chrono::Duration::hours(72),
            "Does feature caching reduce latency?",
        )
        .unwrap();
        assert!(!head.is_empty());
        assert!(cfg.budget.project_cost_usd_micros.is_none());
        assert!(repo_dir.join("CONSTITUTION.md").exists());
        assert!(repo_dir.join(".r2/spec.yaml").exists());

        // Repeated init is safe/idempotent
        let (_, _, head2) = GitRepo::init_research_project(
            &repo_dir,
            ProjectId::from_raw("prj-git-test"),
            "Git Test Sprint",
            Utc::now() + chrono::Duration::hours(72),
            "Does feature caching reduce latency?",
        )
        .unwrap();
        assert_eq!(head, head2);

        // Create isolated member task worktree pinned to accepted commit
        let wt = dir.path().join("wt-exp1");
        let branch = repo
            .create_task_worktree("alice", "exp-0001-baseline", &head, &wt)
            .unwrap();
        assert_eq!(branch, "alice/exp-0001-baseline");
        assert!(wt.join("r2.yaml").exists());
        repo.remove_worktree(&wt).unwrap();

        // Secret scanner blocks committing a leaked key
        fs::write(
            repo_dir.join("src/leak.py"),
            "API_KEY = 'sk-1234567890abcdefghijklmnop'",
        )
        .unwrap();
        assert!(repo
            .scan_tree_for_secrets_and_size(&SecretScanner::default(), 1_000_000)
            .is_err());
    }
}
