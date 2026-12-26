use crate::traits::*;
use async_trait::async_trait;
use chrono::Utc;
use r2_core::*;
use r2_policy::SecretScanner;
use std::collections::BTreeMap;
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;

/// Official Google Gemini REST API adapter using member-local `GEMINI_API_KEY` (DEC-007).
pub struct GeminiApiAdapter {
    adapter_id: AdapterId,
    model: String,
    api_key_env: String,
    base_url: String,
    client: reqwest::Client,
}

impl GeminiApiAdapter {
    pub fn new(model: impl Into<String>) -> Self {
        Self {
            adapter_id: AdapterId::from_raw("gemini-api"),
            model: model.into(),
            api_key_env: "GEMINI_API_KEY".into(),
            base_url: "https://generativelanguage.googleapis.com".into(),
            client: reqwest::Client::new(),
        }
    }

    pub fn with_base_url(mut self, url: impl Into<String>) -> Self {
        self.base_url = url.into();
        self
    }

    fn read_key(&self) -> Result<String, AdapterError> {
        std::env::var(&self.api_key_env).map_err(|_| {
            AdapterError::AuthRequired(format!(
                "set local env {} to use gemini-api adapter (never commit keys to Git)",
                self.api_key_env
            ))
        })
    }
}

#[async_trait]
impl AgentAdapter for GeminiApiAdapter {
    fn id(&self) -> AdapterId {
        self.adapter_id.clone()
    }

    async fn probe(&self) -> Result<AdapterCapabilities, AdapterError> {
        let _ = self.read_key()?;
        Ok(AdapterCapabilities {
            adapter_name: format!("gemini-api:{}", self.model),
            protocol_version: "gemini-v1beta".into(),
            auth_mode: "member_local_api_key".into(),
            supports_streaming: false,
            supports_structured_output: true,
            supports_tool_mediation: true,
            supports_usage_observation: true,
            supports_bounded_unattended: true,
            supports_cancel: true,
            supports_resume: false,
        })
    }

    async fn budget_status(&self) -> Result<BudgetObservation, AdapterError> {
        // Gemini API reports per-call token usage, not remaining account balance.
        Ok(BudgetObservation {
            dimension: BudgetDimension::ApiCostUsdMicros,
            remaining: None,
            quality: ObservationQuality::Estimated,
            observed_at: Utc::now(),
            resets_at: None,
            provenance: "gemini-api-per-call-usage".into(),
        })
    }

    async fn start(&self, req: AuthorizedAgentRequest) -> Result<AgentRunHandle, AdapterError> {
        let api_key = self.read_key()?;
        let url = format!(
            "{}/v1beta/models/{}:generateContent",
            self.base_url.trim_end_matches('/'),
            self.model
        );
        let client = self.client.clone();
        let adapter_id = self.adapter_id.clone();
        let model = self.model.clone();
        let (ev_tx, ev_rx) = mpsc::channel(16);
        let (done_tx, done_rx) = oneshot::channel();
        let cancel_token = CancellationToken::new();
        let child_cancel = cancel_token.clone();

        let handle_attempt_id = req.attempt_id.clone();
        tokio::spawn(async move {
            let scanner = SecretScanner::default();
            let body = serde_json::json!({
                "systemInstruction": { "parts": [{ "text": req.system_policy_prompt }] },
                "contents": [{
                    "role": "user",
                    "parts": [{ "text": format!("{}\n\n{}", req.project_context, req.task_prompt) }]
                }],
                "generationConfig": {
                    "maxOutputTokens": req.max_output_tokens.unwrap_or(2048)
                }
            });

            let resp = tokio::select! {
                _ = child_cancel.cancelled() => {
                    let _ = done_tx.send(Err(AdapterError::Cancelled("cancelled before HTTP response".into())));
                    return;
                }
                r = client.post(&url).header("x-goog-api-key", api_key).json(&body).send() => r,
            };

            let resp = match resp {
                Ok(r) => r,
                Err(e) => {
                    let _ = done_tx.send(Err(AdapterError::ProviderUnavailable(e.to_string())));
                    return;
                }
            };
            let status = resp.status();
            let val: serde_json::Value = match resp.json().await {
                Ok(v) => v,
                Err(e) => {
                    let _ = done_tx.send(Err(AdapterError::InvalidResponse(e.to_string())));
                    return;
                }
            };
            if status.as_u16() == 401 || status.as_u16() == 403 {
                let _ = done_tx.send(Err(AdapterError::AuthRequired(
                    "Gemini API auth failed".into(),
                )));
                return;
            }
            if status.as_u16() == 429 {
                let _ = done_tx.send(Err(AdapterError::RateLimited(
                    "Gemini API rate limited".into(),
                )));
                return;
            }
            if !status.is_success() {
                let _ = done_tx.send(Err(AdapterError::ProviderUnavailable(format!(
                    "Gemini HTTP {status}"
                ))));
                return;
            }

            let text = val
                .pointer("/candidates/0/content/parts/0/text")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let in_tok = val
                .pointer("/usageMetadata/promptTokenCount")
                .and_then(|v| v.as_u64());
            let out_tok = val
                .pointer("/usageMetadata/candidatesTokenCount")
                .and_then(|v| v.as_u64());

            let safe_text = scanner.redact(&text);
            let _ = ev_tx
                .send(NormalizedAgentEvent::UsageObserved {
                    input_tokens: in_tok,
                    output_tokens: out_tok,
                    cost_usd_micros: None,
                    quality: if in_tok.is_some() {
                        ObservationQuality::Exact
                    } else {
                        ObservationQuality::Unknown
                    },
                })
                .await;

            let _ = done_tx.send(Ok(AgentResultPayload {
                attempt_id: req.attempt_id,
                adapter_id,
                model_id: Some(model),
                summary: safe_text.chars().take(500).collect(),
                structured_findings: vec![],
                uncertainties: vec![],
                proposed_actions: vec![],
                observed_input_tokens: in_tok,
                observed_output_tokens: out_tok,
                observed_cost_usd_micros: None,
                usage_quality: if in_tok.is_some() {
                    ObservationQuality::Exact
                } else {
                    ObservationQuality::Unknown
                },
                raw_output_redacted: safe_text,
                metadata: BTreeMap::new(),
            }));
        });

        Ok(AgentRunHandle {
            provider_run_id: format!("gemini-{}", handle_attempt_id),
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
            confirmed_stopped: false, // Remote HTTP request may still bill in-flight (§10.3)
            note: "local HTTP request dropped; remote provider termination unconfirmed".into(),
        })
    }

    async fn reconcile(&self, _run: &AgentRunHandle) -> Result<ObservedRunState, AdapterError> {
        Ok(ObservedRunState::TerminationUnknown)
    }
}

/// Official OpenAI Chat Completions adapter — also works with local Ollama/vLLM/LM Studio
/// endpoints (`http://localhost:11434/v1`) with `require_api_key = false`!
pub struct OpenAiApiAdapter {
    adapter_id: AdapterId,
    model: String,
    base_url: String,
    api_key_env: String,
    require_api_key: bool,
    client: reqwest::Client,
}

impl OpenAiApiAdapter {
    pub fn openai(model: impl Into<String>) -> Self {
        Self {
            adapter_id: AdapterId::from_raw("openai-api"),
            model: model.into(),
            base_url: "https://api.openai.com/v1".into(),
            api_key_env: "OPENAI_API_KEY".into(),
            require_api_key: true,
            client: reqwest::Client::new(),
        }
    }

    pub fn local_ollama(model: impl Into<String>, base_url: impl Into<String>) -> Self {
        Self {
            adapter_id: AdapterId::from_raw("local-model"),
            model: model.into(),
            base_url: base_url.into(),
            api_key_env: "LOCAL_MODEL_API_KEY".into(),
            require_api_key: false,
            client: reqwest::Client::new(),
        }
    }
}

#[async_trait]
impl AgentAdapter for OpenAiApiAdapter {
    fn id(&self) -> AdapterId {
        self.adapter_id.clone()
    }

    async fn probe(&self) -> Result<AdapterCapabilities, AdapterError> {
        if self.require_api_key && std::env::var(&self.api_key_env).is_err() {
            return Err(AdapterError::AuthRequired(format!(
                "set local env {} for openai-api adapter",
                self.api_key_env
            )));
        }
        Ok(AdapterCapabilities {
            adapter_name: format!("{}:{}", self.adapter_id, self.model),
            protocol_version: "openai-chat-v1".into(),
            auth_mode: if self.require_api_key {
                "member_local_api_key".into()
            } else {
                "local_endpoint".into()
            },
            supports_streaming: false,
            supports_structured_output: true,
            supports_tool_mediation: true,
            supports_usage_observation: true,
            supports_bounded_unattended: true,
            supports_cancel: true,
            supports_resume: false,
        })
    }

    async fn budget_status(&self) -> Result<BudgetObservation, AdapterError> {
        Ok(BudgetObservation {
            dimension: BudgetDimension::ApiCostUsdMicros,
            remaining: if self.require_api_key { None } else { Some(0) },
            quality: if self.require_api_key {
                ObservationQuality::Estimated
            } else {
                ObservationQuality::Exact
            },
            observed_at: Utc::now(),
            resets_at: None,
            provenance: self.adapter_id.0.clone(),
        })
    }

    async fn start(&self, req: AuthorizedAgentRequest) -> Result<AgentRunHandle, AdapterError> {
        let key = std::env::var(&self.api_key_env).ok();
        if self.require_api_key && key.is_none() {
            return Err(AdapterError::AuthRequired(format!(
                "missing local {}",
                self.api_key_env
            )));
        }
        let url = format!("{}/chat/completions", self.base_url.trim_end_matches('/'));
        let client = self.client.clone();
        let adapter_id = self.adapter_id.clone();
        let model = self.model.clone();
        let (ev_tx, ev_rx) = mpsc::channel(16);
        let (done_tx, done_rx) = oneshot::channel();
        let cancel_token = CancellationToken::new();
        let child_cancel = cancel_token.clone();

        let handle_attempt_id = req.attempt_id.clone();
        tokio::spawn(async move {
            let scanner = SecretScanner::default();
            let body = serde_json::json!({
                "model": model,
                "max_tokens": req.max_output_tokens.unwrap_or(2048),
                "messages": [
                    { "role": "system", "content": req.system_policy_prompt },
                    { "role": "user", "content": format!("{}\n\n{}", req.project_context, req.task_prompt) }
                ]
            });
            let mut http_req = client.post(&url).json(&body);
            if let Some(k) = key {
                http_req = http_req.bearer_auth(k);
            }
            let resp = tokio::select! {
                _ = child_cancel.cancelled() => {
                    let _ = done_tx.send(Err(AdapterError::Cancelled("cancelled".into())));
                    return;
                }
                r = http_req.send() => r,
            };
            let resp = match resp {
                Ok(r) => r,
                Err(e) => {
                    let _ = done_tx.send(Err(AdapterError::ProviderUnavailable(e.to_string())));
                    return;
                }
            };
            let status = resp.status();
            let val: serde_json::Value = match resp.json().await {
                Ok(v) => v,
                Err(e) => {
                    let _ = done_tx.send(Err(AdapterError::InvalidResponse(e.to_string())));
                    return;
                }
            };
            if !status.is_success() {
                let err = match status.as_u16() {
                    401 | 403 => AdapterError::AuthRequired("OpenAI API auth failed".into()),
                    429 => AdapterError::RateLimited("OpenAI API rate limited".into()),
                    _ => AdapterError::ProviderUnavailable(format!("OpenAI HTTP {status}")),
                };
                let _ = done_tx.send(Err(err));
                return;
            }
            let text = val
                .pointer("/choices/0/message/content")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let in_tok = val.pointer("/usage/prompt_tokens").and_then(|v| v.as_u64());
            let out_tok = val
                .pointer("/usage/completion_tokens")
                .and_then(|v| v.as_u64());
            let safe_text = scanner.redact(&text);
            let _ = ev_tx
                .send(NormalizedAgentEvent::TextDelta {
                    text: safe_text.clone(),
                })
                .await;

            let _ = done_tx.send(Ok(AgentResultPayload {
                attempt_id: req.attempt_id,
                adapter_id,
                model_id: Some(model),
                summary: safe_text.chars().take(500).collect(),
                structured_findings: vec![],
                uncertainties: vec![],
                proposed_actions: vec![],
                observed_input_tokens: in_tok,
                observed_output_tokens: out_tok,
                observed_cost_usd_micros: None,
                usage_quality: if in_tok.is_some() {
                    ObservationQuality::Exact
                } else {
                    ObservationQuality::Unknown
                },
                raw_output_redacted: safe_text,
                metadata: BTreeMap::new(),
            }));
        });

        Ok(AgentRunHandle {
            provider_run_id: format!("openai-{}", handle_attempt_id),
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
            confirmed_stopped: !self.require_api_key,
            note: "request cancelled locally".into(),
        })
    }

    async fn reconcile(&self, _run: &AgentRunHandle) -> Result<ObservedRunState, AdapterError> {
        Ok(ObservedRunState::TerminationUnknown)
    }
}

/// Official Anthropic Messages API adapter using member-local `ANTHROPIC_API_KEY`.
pub struct AnthropicApiAdapter {
    adapter_id: AdapterId,
    model: String,
    base_url: String,
    api_key_env: String,
    client: reqwest::Client,
}

impl AnthropicApiAdapter {
    pub fn new(model: impl Into<String>) -> Self {
        Self {
            adapter_id: AdapterId::from_raw("anthropic-api"),
            model: model.into(),
            base_url: "https://api.anthropic.com".into(),
            api_key_env: "ANTHROPIC_API_KEY".into(),
            client: reqwest::Client::new(),
        }
    }
}

#[async_trait]
impl AgentAdapter for AnthropicApiAdapter {
    fn id(&self) -> AdapterId {
        self.adapter_id.clone()
    }

    async fn probe(&self) -> Result<AdapterCapabilities, AdapterError> {
        if std::env::var(&self.api_key_env).is_err() {
            return Err(AdapterError::AuthRequired(format!(
                "set local env {} for anthropic-api adapter",
                self.api_key_env
            )));
        }
        Ok(AdapterCapabilities {
            adapter_name: format!("anthropic-api:{}", self.model),
            protocol_version: "anthropic-2023-06-01".into(),
            auth_mode: "member_local_api_key".into(),
            supports_streaming: false,
            supports_structured_output: true,
            supports_tool_mediation: true,
            supports_usage_observation: true,
            supports_bounded_unattended: true,
            supports_cancel: true,
            supports_resume: false,
        })
    }

    async fn budget_status(&self) -> Result<BudgetObservation, AdapterError> {
        Ok(BudgetObservation {
            dimension: BudgetDimension::ApiCostUsdMicros,
            remaining: None,
            quality: ObservationQuality::Estimated,
            observed_at: Utc::now(),
            resets_at: None,
            provenance: "anthropic-api-per-call-usage".into(),
        })
    }

    async fn start(&self, req: AuthorizedAgentRequest) -> Result<AgentRunHandle, AdapterError> {
        let key = std::env::var(&self.api_key_env).map_err(|_| {
            AdapterError::AuthRequired(format!("missing local {}", self.api_key_env))
        })?;
        let url = format!("{}/v1/messages", self.base_url.trim_end_matches('/'));
        let client = self.client.clone();
        let adapter_id = self.adapter_id.clone();
        let model = self.model.clone();
        let (ev_tx, ev_rx) = mpsc::channel(16);
        let (done_tx, done_rx) = oneshot::channel();
        let cancel_token = CancellationToken::new();
        let child_cancel = cancel_token.clone();

        let handle_attempt_id = req.attempt_id.clone();
        tokio::spawn(async move {
            let scanner = SecretScanner::default();
            let body = serde_json::json!({
                "model": model,
                "max_tokens": req.max_output_tokens.unwrap_or(2048),
                "system": req.system_policy_prompt,
                "messages": [{
                    "role": "user",
                    "content": format!("{}\n\n{}", req.project_context, req.task_prompt)
                }]
            });
            let resp = tokio::select! {
                _ = child_cancel.cancelled() => {
                    let _ = done_tx.send(Err(AdapterError::Cancelled("cancelled".into())));
                    return;
                }
                r = client
                    .post(&url)
                    .header("x-api-key", key)
                    .header("anthropic-version", "2023-06-01")
                    .json(&body)
                    .send() => r,
            };
            let resp = match resp {
                Ok(r) => r,
                Err(e) => {
                    let _ = done_tx.send(Err(AdapterError::ProviderUnavailable(e.to_string())));
                    return;
                }
            };
            let status = resp.status();
            let val: serde_json::Value = match resp.json().await {
                Ok(v) => v,
                Err(e) => {
                    let _ = done_tx.send(Err(AdapterError::InvalidResponse(e.to_string())));
                    return;
                }
            };
            if !status.is_success() {
                let err = match status.as_u16() {
                    401 | 403 => AdapterError::AuthRequired("Anthropic API auth failed".into()),
                    429 => AdapterError::RateLimited("Anthropic API rate limited".into()),
                    _ => AdapterError::ProviderUnavailable(format!("Anthropic HTTP {status}")),
                };
                let _ = done_tx.send(Err(err));
                return;
            }
            let text = val
                .pointer("/content/0/text")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let in_tok = val.pointer("/usage/input_tokens").and_then(|v| v.as_u64());
            let out_tok = val.pointer("/usage/output_tokens").and_then(|v| v.as_u64());
            let safe_text = scanner.redact(&text);
            let _ = ev_tx
                .send(NormalizedAgentEvent::TextDelta {
                    text: safe_text.clone(),
                })
                .await;
            let _ = done_tx.send(Ok(AgentResultPayload {
                attempt_id: req.attempt_id,
                adapter_id,
                model_id: Some(model),
                summary: safe_text.chars().take(500).collect(),
                structured_findings: vec![],
                uncertainties: vec![],
                proposed_actions: vec![],
                observed_input_tokens: in_tok,
                observed_output_tokens: out_tok,
                observed_cost_usd_micros: None,
                usage_quality: if in_tok.is_some() {
                    ObservationQuality::Exact
                } else {
                    ObservationQuality::Unknown
                },
                raw_output_redacted: safe_text,
                metadata: BTreeMap::new(),
            }));
        });

        Ok(AgentRunHandle {
            provider_run_id: format!("anthropic-{}", handle_attempt_id),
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
            confirmed_stopped: false,
            note: "local HTTP request dropped".into(),
        })
    }

    async fn reconcile(&self, _run: &AgentRunHandle) -> Result<ObservedRunState, AdapterError> {
        Ok(ObservedRunState::TerminationUnknown)
    }
}
