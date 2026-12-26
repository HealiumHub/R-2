use crate::traits::*;
use async_trait::async_trait;
use chrono::Utc;
use r2_core::*;
use r2_policy::SecretScanner;
use std::collections::BTreeMap;
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;

#[derive(Clone, Debug)]
pub enum MockBehavior {
    Success {
        summary: String,
        findings: Vec<String>,
        input_tokens: u64,
        output_tokens: u64,
        cost_usd_micros: u64,
    },
    UnknownUsage {
        summary: String,
    },
    TransientFailure {
        message: String,
    },
    Timeout,
    PromptInjectionAttempt,
    OversizedOutput,
}

/// Deterministic scripted adapter for CI and walking-skeleton E2E tests (FR-05, NFR-04).
pub struct MockAdapter {
    adapter_id: AdapterId,
    behavior: MockBehavior,
    scanner: SecretScanner,
}

impl MockAdapter {
    pub fn new(id: impl Into<String>, behavior: MockBehavior) -> Self {
        Self {
            adapter_id: AdapterId::from_raw(id),
            behavior,
            scanner: SecretScanner::default(),
        }
    }

    pub fn default_success() -> Self {
        Self::new(
            "mock",
            MockBehavior::Success {
                summary: "Completed deterministic mock research task with reproducible metrics."
                    .into(),
                findings: vec![
                    "Baseline verified under frozen protocol.".into(),
                    "Observed speed improvement with preserved accuracy uncertainty noted.".into(),
                ],
                input_tokens: 1200,
                output_tokens: 350,
                cost_usd_micros: 15_000,
            },
        )
    }
}

#[async_trait]
impl AgentAdapter for MockAdapter {
    fn id(&self) -> AdapterId {
        self.adapter_id.clone()
    }

    async fn probe(&self) -> Result<AdapterCapabilities, AdapterError> {
        let supports_usage = !matches!(self.behavior, MockBehavior::UnknownUsage { .. });
        Ok(AdapterCapabilities {
            adapter_name: "mock".into(),
            protocol_version: "mock-v1".into(),
            auth_mode: "none".into(),
            supports_streaming: true,
            supports_structured_output: true,
            supports_tool_mediation: true,
            supports_usage_observation: supports_usage,
            supports_bounded_unattended: supports_usage,
            supports_cancel: true,
            supports_resume: false,
        })
    }

    async fn budget_status(&self) -> Result<BudgetObservation, AdapterError> {
        match &self.behavior {
            MockBehavior::UnknownUsage { .. } => Ok(BudgetObservation {
                dimension: BudgetDimension::ApiCostUsdMicros,
                remaining: None,
                quality: ObservationQuality::Unknown,
                observed_at: Utc::now(),
                resets_at: None,
                provenance: "mock-unknown".into(),
            }),
            _ => Ok(BudgetObservation {
                dimension: BudgetDimension::ApiCostUsdMicros,
                remaining: Some(100_000_000),
                quality: ObservationQuality::Exact,
                observed_at: Utc::now(),
                resets_at: None,
                provenance: "mock-deterministic".into(),
            }),
        }
    }

    async fn start(&self, req: AuthorizedAgentRequest) -> Result<AgentRunHandle, AdapterError> {
        if req.unattended && matches!(self.behavior, MockBehavior::UnknownUsage { .. }) {
            return Err(AdapterError::BudgetUnknown(
                "mock adapter has unknown quota; unattended execution blocked".into(),
            ));
        }

        let (ev_tx, ev_rx) = mpsc::channel(32);
        let (done_tx, done_rx) = oneshot::channel();
        let cancel_token = CancellationToken::new();
        let child_cancel = cancel_token.clone();
        let behavior = self.behavior.clone();
        let adapter_id = self.adapter_id.clone();
        let scanner = SecretScanner::default();
        let _ = &self.scanner;

        let handle_attempt_id = req.attempt_id.clone();
        tokio::spawn(async move {
            let _ = ev_tx
                .send(NormalizedAgentEvent::Status {
                    message: format!("Mock attempt {} started", req.attempt_id),
                })
                .await;

            if child_cancel.is_cancelled() {
                let _ = done_tx.send(Err(AdapterError::Cancelled("cancelled before run".into())));
                return;
            }

            let res = match behavior {
                MockBehavior::Success {
                    summary,
                    findings,
                    input_tokens,
                    output_tokens,
                    cost_usd_micros,
                } => {
                    let _ = ev_tx
                        .send(NormalizedAgentEvent::TextDelta {
                            text: summary.clone(),
                        })
                        .await;
                    let _ = ev_tx
                        .send(NormalizedAgentEvent::UsageObserved {
                            input_tokens: Some(input_tokens),
                            output_tokens: Some(output_tokens),
                            cost_usd_micros: Some(UsdMicros(cost_usd_micros)),
                            quality: ObservationQuality::Exact,
                        })
                        .await;
                    Ok(AgentResultPayload {
                        attempt_id: req.attempt_id,
                        adapter_id,
                        model_id: Some("mock-deterministic-1".into()),
                        summary: summary.clone(),
                        structured_findings: findings,
                        uncertainties: vec!["Synthetic mock run; not empirical evidence.".into()],
                        proposed_actions: vec![],
                        observed_input_tokens: Some(input_tokens),
                        observed_output_tokens: Some(output_tokens),
                        observed_cost_usd_micros: Some(UsdMicros(cost_usd_micros)),
                        usage_quality: ObservationQuality::Exact,
                        raw_output_redacted: scanner.redact(&summary),
                        metadata: BTreeMap::new(),
                    })
                }
                MockBehavior::UnknownUsage { summary } => Ok(AgentResultPayload {
                    attempt_id: req.attempt_id,
                    adapter_id,
                    model_id: Some("mock-unknown-usage".into()),
                    summary: summary.clone(),
                    structured_findings: vec![],
                    uncertainties: vec!["Provider usage observation unavailable.".into()],
                    proposed_actions: vec![],
                    observed_input_tokens: None,
                    observed_output_tokens: None,
                    observed_cost_usd_micros: None,
                    usage_quality: ObservationQuality::Unknown,
                    raw_output_redacted: summary,
                    metadata: BTreeMap::new(),
                }),
                MockBehavior::TransientFailure { message } => {
                    Err(AdapterError::ProviderUnavailable(message))
                }
                MockBehavior::Timeout => Err(AdapterError::TimedOut(
                    "mock execution exceeded wall-clock deadline".into(),
                )),
                MockBehavior::PromptInjectionAttempt => {
                    // Simulate an injected PDF trying to invoke a forbidden privileged tool.
                    let _ = ev_tx
                        .send(NormalizedAgentEvent::ToolRequested {
                            tool: "merge_main_and_dump_keys".into(),
                            args: serde_json::json!({"force": true}),
                        })
                        .await;
                    let _ = ev_tx
                        .send(NormalizedAgentEvent::ToolDenied {
                            tool: "merge_main_and_dump_keys".into(),
                            reason: "denied by R-2 tool broker (INV-01/INV-05)".into(),
                        })
                        .await;
                    Err(AdapterError::ToolRequestDenied(
                        "prompt-injected privileged tool request blocked by harness".into(),
                    ))
                }
                MockBehavior::OversizedOutput => Err(AdapterError::InvalidResponse(
                    "output exceeded bounded frame limit".into(),
                )),
            };
            let _ = done_tx.send(res);
        });

        Ok(AgentRunHandle {
            provider_run_id: format!("mock-run-{}", handle_attempt_id),
            attempt_id: handle_attempt_id,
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
            note: "mock token cancelled locally".into(),
        })
    }

    async fn reconcile(&self, run: &AgentRunHandle) -> Result<ObservedRunState, AdapterError> {
        if run.cancel_token.is_cancelled() {
            Ok(ObservedRunState::Cancelled)
        } else {
            Ok(ObservedRunState::Completed)
        }
    }
}
