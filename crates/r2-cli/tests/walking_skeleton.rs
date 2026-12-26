use std::process::Command;

#[test]
fn walking_skeleton_cli_end_to_end() {
    let dir = tempfile::tempdir().unwrap();
    let proj_dir = dir.path().join("sprint-demo");
    let bin = env!("CARGO_BIN_EXE_r2");

    // 1. Doctor & Agent list (zero paid calls)
    let doc = Command::new(bin).args(["doctor"]).output().unwrap();
    assert!(doc.status.success(), "doctor failed: {:?}", doc);
    let agents = Command::new(bin).args(["agent", "list"]).output().unwrap();
    assert!(agents.status.success());
    let agents_out = String::from_utf8_lossy(&agents.stdout);
    assert!(agents_out.contains("gemini-api"));
    assert!(agents_out.contains("acp"));
    assert!(agents_out.contains("manual"));

    // 2. Init local research project
    let init = Command::new(bin)
        .args([
            "--project-dir",
            proj_dir.to_str().unwrap(),
            "--json",
            "init",
            "--name",
            "Walking Skeleton Sprint",
            "--question",
            "Does adaptive caching reduce latency?",
        ])
        .output()
        .unwrap();
    assert!(
        init.status.success(),
        "init stderr: {}",
        String::from_utf8_lossy(&init.stderr)
    );
    assert!(proj_dir.join("CONSTITUTION.md").exists());
    assert!(proj_dir.join("r2.yaml").exists());

    // 3. Configure explicit budget ($10)
    let budget = Command::new(bin)
        .args([
            "--project-dir",
            proj_dir.to_str().unwrap(),
            "budget",
            "set-usd",
            "--usd",
            "10",
        ])
        .output()
        .unwrap();
    assert!(budget.status.success());

    // 4. Propose a task
    let prop = Command::new(bin)
        .args([
            "--project-dir",
            proj_dir.to_str().unwrap(),
            "task",
            "propose",
            "--alias",
            "EXP-0001",
            "--objective",
            "Run frozen baseline pilot",
        ])
        .output()
        .unwrap();
    assert!(prop.status.success());
    let prop_json: serde_json::Value = serde_json::from_slice(&prop.stdout).unwrap();
    assert_eq!(prop_json["ok"], true);
    let task_id = prop_json["data"]["task_id"].as_str().unwrap().to_string();

    // 5. Approve exact task revision
    let apr = Command::new(bin)
        .args([
            "--project-dir",
            proj_dir.to_str().unwrap(),
            "review",
            "approve-task",
            "--task-id",
            &task_id,
            "--revision",
            "1",
            "--rationale",
            "Approved for walking skeleton",
        ])
        .output()
        .unwrap();
    assert!(apr.status.success());
    let apr_json: serde_json::Value = serde_json::from_slice(&apr.stdout).unwrap();
    assert_eq!(apr_json["ok"], true);

    // 6. Execute approved task through deterministic MockAdapter
    let run = Command::new(bin)
        .args([
            "--project-dir",
            proj_dir.to_str().unwrap(),
            "task",
            "run-mock",
            "--task-id",
            &task_id,
        ])
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "run-mock stderr: {}",
        String::from_utf8_lossy(&run.stderr)
    );
    let run_json: serde_json::Value = serde_json::from_slice(&run.stdout).unwrap();
    assert_eq!(run_json["ok"], true);
    let packet_id = run_json["data"]["review_packet_id"]
        .as_str()
        .unwrap()
        .to_string();

    // 7. Human approves the ReviewPacket -> task transitions AwaitingReview -> Accepted
    let dec = Command::new(bin)
        .args([
            "--project-dir",
            proj_dir.to_str().unwrap(),
            "review",
            "decide-packet",
            "--packet-id",
            &packet_id,
            "--revision",
            "1",
            "--decision",
            "approved",
        ])
        .output()
        .unwrap();
    assert!(dec.status.success());

    // 8. Export reproduction bundle
    let export_path = dir.path().join("repro.json");
    let exp = Command::new(bin)
        .args([
            "--project-dir",
            proj_dir.to_str().unwrap(),
            "export",
            "--kind",
            "reproduction",
            "--out",
            export_path.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(exp.status.success());
    assert!(export_path.exists());

    // 9. Deterministic offline Emergency Stop
    let stop = Command::new(bin)
        .args([
            "--project-dir",
            proj_dir.to_str().unwrap(),
            "stop",
            "--scope",
            "project",
            "--reason",
            "E2E safety check",
        ])
        .output()
        .unwrap();
    assert!(stop.status.success());

    // 10. Status --json confirms accepted task + stopped dispatch
    let st = Command::new(bin)
        .args([
            "--project-dir",
            proj_dir.to_str().unwrap(),
            "--json",
            "status",
        ])
        .output()
        .unwrap();
    assert!(st.status.success());
    let snap: serde_json::Value = serde_json::from_slice(&st.stdout).unwrap();
    assert_eq!(snap["project"]["dispatch_stopped"], true);
    assert_eq!(snap["tasks"][0]["state"], "accepted");
}
