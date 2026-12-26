use crate::traits::*;
use async_trait::async_trait;
use chrono::Utc;
use r2_core::*;
use r2_policy::SecretScanner;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;

/// Safe manual handoff adapter (§10.1, Q-01): exports a scoped task prompt bundle to disk
/// so a researcher can run it in any personal subscription app, then imports & validates
/// the structured JSON/YAML result without ever touching subscription credentials.
pub struct ManualAdapter {
    adapter_id: AdapterId,
    handoff_dir: PathBuf,
}

impl ManualAdapter {
    pub fn new(handoff_dir: impl AsRef<Path>) -> Self {
        Self {
            adapter_id: AdapterId::from_raw("manual"),
            handoff_dir: handoff_dir.as_ref().to_path_buf(),
        }
    }

    pub fn export_prompt_bundle(
        &self,
        req: &AuthorizedAgentRequest,
    ) -> Result<PathBuf, AdapterError> {
        fs::create_dir_all(&self.handoff_dir)
            .map_err(|e| AdapterError::InternalError(format!("create handoff dir failed: {e}")))?;
        let prompt_file = self
            .handoff_dir
            .join(format!("{}-prompt.md", req.attempt_id));
        let expected_result = self
            .handoff_dir
            .join(format!("{}-result.json", req.attempt_id));
        let content = format!(
            "# R-2 Manual Task Handoff\n\n\
             - Attempt ID: `{}`\n\
             - Task ID: `{}` (rev {})\n\
             - Role: `{:?}`\n\
             - Allowed write paths: `{:?}`\n\
             - Save structured JSON result to: `{}`\n\n\
             ## Policy Constraints\n{}\n\n\
             ## Project Context\n{}\n\n\
             ## Task Objective\n{}\n",
            req.attempt_id,
            req.task_id,
            req.task_revision,
            req.role,
            req.allowed_write_paths,
            expected_result.display(),
            req.system_policy_prompt,
            req.project_context,
            req.task_prompt,
        );
        fs::write(&prompt_file, content)
            .map_err(|e| AdapterError::InternalError(format!("write prompt bundle failed: {e}")))?;
        Ok(prompt_file)
    }

    pub fn import_result_file(
        &self,
        result_path: &Path,
        attempt_id: AttemptId,
    ) -> Result<AgentResultPayload, AdapterError> {
        let raw = fs::read_to_string(result_path).map_err(|e| {
            AdapterError::InvalidResponse(format!("read manual result failed: {e}"))
        })?;
        let scanner = SecretScanner::default();
        scanner
            .assert_clean(&raw, "manual import")
            .map_err(|e| AdapterError::AccessDenied(e.to_string()))?;

        let parsed: serde_json::Value = serde_json::from_str(&raw)
            .or_else(|_| serde_yaml::from_str(&raw))
            .map_err(|e| AdapterError::InvalidResponse(format!("invalid JSON/YAML result: {e}")))?;

        let summary = parsed
            .get("summary")
            .and_then(|v| v.as_str())
            .ok_or_else(|| {
                AdapterError::InvalidResponse("missing required 'summary' string".into())
            })?
            .to_string();

        let extract_vec = |key: &str| -> Vec<String> {
            parsed
                .get(key)
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|x| x.as_str().map(String::from))
                        .collect()
                })
                .unwrap_or_default()
        };

        Ok(AgentResultPayload {
            attempt_id,
            adapter_id: self.adapter_id.clone(),
            model_id: parsed
                .get("model_id")
                .and_then(|v| v.as_str())
                .map(String::from),
            summary,
            structured_findings: extract_vec("structured_findings"),
            uncertainties: extract_vec("uncertainties"),
            proposed_actions: extract_vec("proposed_actions"),
            observed_input_tokens: None,
            observed_output_tokens: None,
            observed_cost_usd_micros: None,
            usage_quality: ObservationQuality::Unknown,
            raw_output_redacted: scanner.redact(&raw),
            metadata: BTreeMap::new(),
        })
    }
}

#[async_trait]
impl AgentAdapter for ManualAdapter {
    fn id(&self) -> AdapterId {
        self.adapter_id.clone()
    }

    async fn probe(&self) -> Result<AdapterCapabilities, AdapterError> {
        Ok(AdapterCapabilities {
            adapter_name: "manual".into(),
            protocol_version: "manual-handoff-v1".into(),
            auth_mode: "human_native_app".into(),
            supports_streaming: false,
            supports_structured_output: true,
            supports_tool_mediation: false,
            supports_usage_observation: false,
            supports_bounded_unattended: false, // Manual never runs unattended!
            supports_cancel: true,
            supports_resume: true,
        })
    }

    async fn budget_status(&self) -> Result<BudgetObservation, AdapterError> {
        Ok(BudgetObservation {
            dimension: BudgetDimension::ApiCostUsdMicros,
            remaining: None,
            quality: ObservationQuality::Unknown,
            observed_at: Utc::now(),
            resets_at: None,
            provenance: "manual-human-subscription".into(),
        })
    }

    async fn start(&self, req: AuthorizedAgentRequest) -> Result<AgentRunHandle, AdapterError> {
        if req.unattended {
            return Err(AdapterError::UnsupportedCapability(
                "manual adapter cannot execute unattended Sleep Mode tasks".into(),
            ));
        }
        let prompt_path = self.export_prompt_bundle(&req)?;
        let expected_result = self
            .handoff_dir
            .join(format!("{}-result.json", req.attempt_id));
        let (ev_tx, ev_rx) = mpsc::channel(8);
        let (done_tx, done_rx) = oneshot::channel();
        let cancel_token = CancellationToken::new();

        let _ = ev_tx
            .send(NormalizedAgentEvent::Status {
                message: format!(
                    "Manual prompt exported to {}. Place structured result at {}.",
                    prompt_path.display(),
                    expected_result.display()
                ),
            })
            .await;

        if expected_result.exists() {
            let res = self.import_result_file(&expected_result, req.attempt_id.clone());
            let _ = done_tx.send(res);
        } else {
            let _ = done_tx.send(Err(AdapterError::AuthRequired(format!(
                "awaiting human manual result at {}",
                expected_result.display()
            ))));
        }

        Ok(AgentRunHandle {
            attempt_id: req.attempt_id.clone(),
            provider_run_id: format!("manual-{}", req.attempt_id),
            events: ev_rx,
            cancel_token,
            completion: done_rx,
        })
    }

    async fn cancel(&self, run: &AgentRunHandle) -> Result<CancellationReceipt, AdapterError> {
        run.cancel_token.cancel();
        Ok(CancellationReceipt {
            provider_run_id: run.provider_run_id.clone(),
            confirmed_stopped: true,
            note: "manual handoff cancelled".into(),
        })
    }

    async fn reconcile(&self, _run: &AgentRunHandle) -> Result<ObservedRunState, AdapterError> {
        Ok(ObservedRunState::Cancelled)
    }
}
