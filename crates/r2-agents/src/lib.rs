pub mod acp;
pub mod http_adapters;
pub mod manual;
pub mod master;
pub mod mock;
pub mod traits;

pub use acp::AcpAdapter;
pub use http_adapters::{AnthropicApiAdapter, GeminiApiAdapter, OpenAiApiAdapter};
pub use manual::ManualAdapter;
pub use master::{
    assemble_layered_context, default_tools_for_role, synthesize_away_recap,
    synthesize_review_packet, LayeredContext,
};
pub use mock::{MockAdapter, MockBehavior};
pub use traits::*;

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Utc;
    use r2_core::*;

    fn sample_req(dir: &std::path::Path, unattended: bool) -> AuthorizedAgentRequest {
        AuthorizedAgentRequest {
            attempt_id: AttemptId::new(),
            task_id: TaskId::new(),
            task_revision: 1,
            lease_id: LeaseId::new(),
            fence_token: 1,
            role: SpecialistRole::Experimenter,
            system_policy_prompt: "Follow R-2 invariants.".into(),
            project_context: "Example project".into(),
            task_prompt: "Evaluate baseline".into(),
            allowed_tools: vec!["read_project".into()],
            allowed_write_paths: vec!["experiments/runs".into()],
            workspace_path: dir.to_path_buf(),
            max_output_tokens: Some(512),
            deadline_utc: Utc::now() + chrono::Duration::minutes(5),
            unattended,
        }
    }

    #[tokio::test]
    async fn mock_adapter_success_unknown_and_prompt_injection() {
        let dir = tempfile::tempdir().unwrap();

        let ok_adapter = MockAdapter::default_success();
        let handle = ok_adapter
            .start(sample_req(dir.path(), true))
            .await
            .unwrap();
        let res = handle.completion.await.unwrap().unwrap();
        assert_eq!(res.usage_quality, ObservationQuality::Exact);

        let unk = MockAdapter::new(
            "mock-unk",
            MockBehavior::UnknownUsage {
                summary: "done".into(),
            },
        );
        // Unattended blocked when quota unknown
        assert!(unk.start(sample_req(dir.path(), true)).await.is_err());

        let inj = MockAdapter::new("mock-inj", MockBehavior::PromptInjectionAttempt);
        let handle = inj.start(sample_req(dir.path(), false)).await.unwrap();
        let err = handle.completion.await.unwrap().unwrap_err();
        assert!(matches!(err, AdapterError::ToolRequestDenied(_)));
    }

    #[tokio::test]
    async fn acp_adapter_mediates_permissions_against_real_fake_agent_subprocess() {
        let dir = tempfile::tempdir().unwrap();
        let script = dir.path().join("fake_acp.py");
        std::fs::write(
            &script,
            r#"
import sys, json
for line in sys.stdin:
    msg = json.loads(line)
    m = msg.get("method")
    if m == "initialize":
        print(json.dumps({"jsonrpc":"2.0","id":msg["id"],"result":{"protocolVersion":1}}), flush=True)
    elif m == "session/new":
        print(json.dumps({"jsonrpc":"2.0","id":msg["id"],"result":{"sessionId":"s-1"}}), flush=True)
    elif m == "session/prompt":
        # Request an unauthorized tool to verify R-2 denies it!
        print(json.dumps({"jsonrpc":"2.0","id":99,"method":"session/request_permission","params":{"tool":"rm_rf_root"}}), flush=True)
        perm = json.loads(sys.stdin.readline())
        outcome = perm["result"]["outcome"]["outcome"]
        print(json.dumps({"jsonrpc":"2.0","method":"session/update","params":{"text":f"perm={outcome}"}}), flush=True)
        print(json.dumps({"jsonrpc":"2.0","id":msg["id"],"result":{"stopReason":"end_turn"}}), flush=True)
        break
"#,
        )
        .unwrap();

        let adapter = AcpAdapter::new("acp-test", "python3", vec![script.to_string_lossy().into()]);
        // Unattended rejected by default for ACP native subscription
        assert!(adapter.start(sample_req(dir.path(), true)).await.is_err());

        let mut handle = adapter.start(sample_req(dir.path(), false)).await.unwrap();
        let mut saw_denied = false;
        while let Some(ev) = handle.events.recv().await {
            if matches!(ev, NormalizedAgentEvent::ToolDenied { ref tool, .. } if tool == "rm_rf_root")
            {
                saw_denied = true;
            }
        }
        let res = handle.completion.await.unwrap().unwrap();
        assert!(saw_denied);
        assert!(res.raw_output_redacted.contains("perm=reject_once"));
        assert_eq!(res.usage_quality, ObservationQuality::Unknown);
    }

    #[test]
    fn manual_adapter_roundtrip_and_rights_filtering_in_context() {
        let dir = tempfile::tempdir().unwrap();
        let manual = ManualAdapter::new(dir.path());
        let req = sample_req(dir.path(), false);
        let prompt_path = manual.export_prompt_bundle(&req).unwrap();
        assert!(prompt_path.exists());

        let result_path = dir.path().join(format!("{}-result.json", req.attempt_id));
        std::fs::write(
            &result_path,
            r#"{"summary":"Manual run done","structured_findings":["Metric 0.85"]}"#,
        )
        .unwrap();
        let imported = manual
            .import_result_file(&result_path, req.attempt_id)
            .unwrap();
        assert_eq!(imported.summary, "Manual run done");
        assert_eq!(imported.usage_quality, ObservationQuality::Unknown);
    }
}
