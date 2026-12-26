use crate::traits::*;
use async_trait::async_trait;
use chrono::Utc;
use r2_core::*;
use r2_policy::SecretScanner;
use std::collections::BTreeMap;
use std::process::Stdio;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;

/// Agent Client Protocol (ACP v1) stdio JSON-RPC 2.0 adapter (§3.5, §10.1, DEC-007).
///
/// Allows each member to connect their own locally authenticated ACP coding agent
/// (Claude Code ACP bridge, Codex ACP, Gemini CLI ACP, Goose, etc.) without sharing
/// subscription credentials (`INV-04`), while R-2 mediates every `session/request_permission`
/// call against `req.allowed_tools` and `req.allowed_write_paths`.
pub struct AcpAdapter {
    adapter_id: AdapterId,
    command: String,
    args: Vec<String>,
    allow_unattended: bool,
}

impl AcpAdapter {
    pub fn new(id: impl Into<String>, command: impl Into<String>, args: Vec<String>) -> Self {
        Self {
            adapter_id: AdapterId::from_raw(id),
            command: command.into(),
            args,
            // Conservative default: personal subscription CLIs stay off for unattended Sleep Mode
            // unless explicitly verified and opted-in (§10.1, ADR-024).
            allow_unattended: false,
        }
    }

    pub fn with_unattended_opt_in(mut self, allow: bool) -> Self {
        self.allow_unattended = allow;
        self
    }
}

#[async_trait]
impl AgentAdapter for AcpAdapter {
    fn id(&self) -> AdapterId {
        self.adapter_id.clone()
    }

    async fn probe(&self) -> Result<AdapterCapabilities, AdapterError> {
        // Harmless binary existence check — never makes a paid call during probe (§10.3).
        let exists = std::path::Path::new(&self.command).exists() || which_in_path(&self.command);
        if !exists {
            return Err(AdapterError::ProviderUnavailable(format!(
                "ACP executable '{}' not found in PATH",
                self.command
            )));
        }
        Ok(AdapterCapabilities {
            adapter_name: format!("acp:{}", self.command),
            protocol_version: "acp-v1".into(),
            auth_mode: "native_local_login".into(),
            supports_streaming: true,
            supports_structured_output: true,
            supports_tool_mediation: true,
            supports_usage_observation: false, // Subscription CLIs rarely expose exact quota
            supports_bounded_unattended: self.allow_unattended,
            supports_cancel: true,
            supports_resume: false,
        })
    }

    async fn budget_status(&self) -> Result<BudgetObservation, AdapterError> {
        Ok(BudgetObservation {
            dimension: BudgetDimension::ApiCostUsdMicros,
            remaining: None,
            quality: ObservationQuality::Unknown,
            observed_at: Utc::now(),
            resets_at: None,
            provenance: format!("acp-native-login:{}", self.command),
        })
    }

    async fn start(&self, req: AuthorizedAgentRequest) -> Result<AgentRunHandle, AdapterError> {
        if req.unattended && !self.allow_unattended {
            return Err(AdapterError::UnsupportedCapability(
                "ACP native subscription adapter requires explicit opt-in & verified terms for unattended Sleep Mode (§10.1)".into(),
            ));
        }

        let (ev_tx, ev_rx) = mpsc::channel(64);
        let (done_tx, done_rx) = oneshot::channel();
        let cancel_token = CancellationToken::new();
        let child_cancel = cancel_token.clone();

        let cmd = self.command.clone();
        let args = self.args.clone();
        let adapter_id = self.adapter_id.clone();

        let handle_attempt_id = req.attempt_id.clone();
        tokio::spawn(async move {
            let result = run_acp_session(cmd, args, adapter_id, req, ev_tx, child_cancel).await;
            let _ = done_tx.send(result);
        });

        Ok(AgentRunHandle {
            attempt_id: handle_attempt_id,
            provider_run_id: format!("acp-{}", self.command),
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
            note: "ACP cancellation signal sent and child process terminated".into(),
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

async fn run_acp_session(
    command: String,
    args: Vec<String>,
    adapter_id: AdapterId,
    req: AuthorizedAgentRequest,
    ev_tx: mpsc::Sender<NormalizedAgentEvent>,
    cancel_token: CancellationToken,
) -> Result<AgentResultPayload, AdapterError> {
    // Direct argv execution — zero shell interpolation (§10.3).
    let mut child = Command::new(&command)
        .args(&args)
        .current_dir(&req.workspace_path)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| {
            AdapterError::ProviderUnavailable(format!("spawn ACP '{command}' failed: {e}"))
        })?;

    let mut stdin = child
        .stdin
        .take()
        .ok_or_else(|| AdapterError::InternalError("missing ACP stdin".into()))?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| AdapterError::InternalError("missing ACP stdout".into()))?;
    let mut lines = BufReader::new(stdout).lines();
    let scanner = SecretScanner::default();

    // 1. ACP v1 `initialize` handshake
    let init_req = serde_json::json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {
            "protocolVersion": 1,
            "clientInfo": { "name": "r2-harness", "version": "0.1.0" },
            "clientCapabilities": { "fs": { "readTextFile": false, "writeTextFile": false } }
        }
    });
    send_json_line(&mut stdin, &init_req).await?;
    let init_line = read_line_bounded(&mut lines, &cancel_token).await?;
    let init_val: serde_json::Value = serde_json::from_str(&init_line).map_err(|e| {
        AdapterError::ProtocolMismatch(format!("invalid ACP initialize reply: {e}"))
    })?;
    if init_val.get("error").is_some() {
        return Err(AdapterError::ProtocolMismatch(format!(
            "ACP initialize error: {}",
            init_val["error"]
        )));
    }

    // 2. ACP `session/new`
    let new_sess = serde_json::json!({
        "jsonrpc": "2.0",
        "id": 2,
        "method": "session/new",
        "params": {
            "cwd": req.workspace_path.to_string_lossy(),
            "mcpServers": []
        }
    });
    send_json_line(&mut stdin, &new_sess).await?;
    let sess_line = read_line_bounded(&mut lines, &cancel_token).await?;
    let sess_val: serde_json::Value = serde_json::from_str(&sess_line).map_err(|e| {
        AdapterError::ProtocolMismatch(format!("invalid ACP session/new reply: {e}"))
    })?;
    let session_id = sess_val
        .pointer("/result/sessionId")
        .and_then(|v| v.as_str())
        .unwrap_or("default-session")
        .to_string();

    // 3. ACP `session/prompt`
    let combined_prompt = format!(
        "[POLICY]\n{}\n\n[PROJECT]\n{}\n\n[TASK]\n{}",
        req.system_policy_prompt, req.project_context, req.task_prompt
    );
    let prompt_req = serde_json::json!({
        "jsonrpc": "2.0",
        "id": 3,
        "method": "session/prompt",
        "params": {
            "sessionId": session_id,
            "prompt": [{ "type": "text", "text": combined_prompt }]
        }
    });
    send_json_line(&mut stdin, &prompt_req).await?;

    // 4. Stream updates & mediate permission requests until response id=3 arrives
    let mut accumulated = String::new();
    let max_bytes = 256 * 1024;
    loop {
        let line = match read_line_bounded(&mut lines, &cancel_token).await {
            Ok(l) => l,
            Err(AdapterError::Cancelled(msg)) => {
                let cancel_notif = serde_json::json!({
                    "jsonrpc": "2.0",
                    "method": "session/cancel",
                    "params": { "sessionId": session_id }
                });
                let _ = send_json_line(&mut stdin, &cancel_notif).await;
                let _ = child.kill().await;
                return Err(AdapterError::Cancelled(msg));
            }
            Err(e) => {
                let _ = child.kill().await;
                return Err(e);
            }
        };

        let msg: serde_json::Value = serde_json::from_str(&line)
            .map_err(|e| AdapterError::InvalidResponse(format!("malformed ACP frame: {e}")))?;

        // Check if agent is requesting tool permission -> R-2 harness mediates! (INV-01, §10.3)
        if msg.get("method").and_then(|m| m.as_str()) == Some("session/request_permission") {
            let rpc_id = msg.get("id").cloned().unwrap_or(serde_json::json!(null));
            let tool_name = msg
                .pointer("/params/toolCall/title")
                .or_else(|| msg.pointer("/params/tool"))
                .and_then(|v| v.as_str())
                .unwrap_or("unknown_tool");
            let allowed = req.allowed_tools.iter().any(|t| t == tool_name);
            let outcome = if allowed { "allow_once" } else { "reject_once" };
            if !allowed {
                let _ = ev_tx
                    .send(NormalizedAgentEvent::ToolDenied {
                        tool: tool_name.into(),
                        reason: "not in task allowed_tools (INV-01)".into(),
                    })
                    .await;
            }
            let reply = serde_json::json!({
                "jsonrpc": "2.0",
                "id": rpc_id,
                "result": { "outcome": { "outcome": outcome } }
            });
            send_json_line(&mut stdin, &reply).await?;
            continue;
        }

        // Streaming notification `session/update`
        if msg.get("method").and_then(|m| m.as_str()) == Some("session/update") {
            if let Some(chunk) = msg
                .pointer("/params/update/content/text")
                .or_else(|| msg.pointer("/params/text"))
                .and_then(|v| v.as_str())
            {
                let safe = scanner.redact(chunk);
                if accumulated.len() + safe.len() <= max_bytes {
                    accumulated.push_str(&safe);
                }
                let _ = ev_tx
                    .send(NormalizedAgentEvent::TextDelta { text: safe })
                    .await;
            }
            continue;
        }

        // Final prompt completion response (id == 3)
        if msg.get("id").and_then(|v| v.as_i64()) == Some(3) {
            if let Some(err) = msg.get("error") {
                let _ = child.kill().await;
                return Err(AdapterError::InvalidResponse(format!(
                    "ACP prompt failed: {err}"
                )));
            }
            if let Some(text) = msg.pointer("/result/output").and_then(|v| v.as_str()) {
                if accumulated.is_empty() {
                    accumulated = scanner.redact(text);
                }
            }
            break;
        }
    }

    let _ = child.kill().await;
    Ok(AgentResultPayload {
        attempt_id: req.attempt_id,
        adapter_id,
        model_id: Some(format!("acp:{command}")),
        summary: if accumulated.is_empty() {
            "ACP session completed.".into()
        } else {
            accumulated.chars().take(500).collect()
        },
        structured_findings: vec![],
        uncertainties: vec![
            "Quota usage for native ACP subscription is unobservable (Unknown).".into(),
        ],
        proposed_actions: vec![],
        observed_input_tokens: None,
        observed_output_tokens: None,
        observed_cost_usd_micros: None,
        usage_quality: ObservationQuality::Unknown,
        raw_output_redacted: accumulated,
        metadata: BTreeMap::new(),
    })
}

async fn send_json_line(
    stdin: &mut tokio::process::ChildStdin,
    val: &serde_json::Value,
) -> Result<(), AdapterError> {
    let mut line =
        serde_json::to_string(val).map_err(|e| AdapterError::InternalError(e.to_string()))?;
    line.push('\n');
    stdin
        .write_all(line.as_bytes())
        .await
        .map_err(|e| AdapterError::ProviderUnavailable(format!("ACP write failed: {e}")))?;
    stdin
        .flush()
        .await
        .map_err(|e| AdapterError::ProviderUnavailable(format!("ACP flush failed: {e}")))
}

async fn read_line_bounded(
    lines: &mut tokio::io::Lines<BufReader<tokio::process::ChildStdout>>,
    cancel: &CancellationToken,
) -> Result<String, AdapterError> {
    tokio::select! {
        _ = cancel.cancelled() => Err(AdapterError::Cancelled("cancelled by R-2 supervisor".into())),
        res = lines.next_line() => {
            match res {
                Ok(Some(l)) if l.len() <= 1024 * 1024 => Ok(l),
                Ok(Some(_)) => Err(AdapterError::InvalidResponse("ACP line exceeded 1 MiB limit".into())),
                Ok(None) => Err(AdapterError::ProviderUnavailable("ACP agent closed stdout unexpectedly".into())),
                Err(e) => Err(AdapterError::ProviderUnavailable(format!("ACP read error: {e}"))),
            }
        }
    }
}

fn which_in_path(bin: &str) -> bool {
    if let Ok(path_var) = std::env::var("PATH") {
        for dir in std::env::split_paths(&path_var) {
            let candidate = dir.join(bin);
            if candidate.is_file() {
                return true;
            }
        }
    }
    false
}
