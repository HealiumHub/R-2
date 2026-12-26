use chrono::Utc;
use clap::{Parser, Subcommand};
use r2_agents::*;
use r2_core::*;
use r2_git::{probe_gh_cli, GitRepo};
use r2_literature::{
    generate_novelty_assessment_markdown, import_local_paper_file, prepare_visible_browser_handoff,
    ArxivSource, LiteratureSource, SearchRequest,
};
use r2_policy::{task_approval_payload_hash, SecretScanner};
use r2_protocol::*;
use r2_runtime::{
    build_team_router, Coordinator, LocalIpcClient, LocalIpcServer, RootlessContainerSandbox,
    SandboxBackend, SupervisedLocalSandbox,
};
use r2_science::build_reproduction_bundle;
use r2_store::{ArtifactCas, StageArtifactRequest, Store};
use r2_tui::{run_interactive_tui, UiEffect, UiState};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

#[derive(Parser)]
#[command(
    name = "r2",
    version,
    about = "R-2 Collaborative Research Operating System"
)]
struct Cli {
    /// Path to the research project directory (defaults to current directory)
    #[arg(long, global = true, default_value = ".")]
    project_dir: PathBuf,

    /// Emit machine-readable JSON on stdout (diagnostics stay on stderr, §17.3)
    #[arg(long, global = true)]
    json: bool,

    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Initialize a new local research project repository (§4.2, §5.1)
    Init {
        #[arg(long, default_value = "My Research Sprint")]
        name: String,
        #[arg(long, default_value = "Research question TBD")]
        question: String,
        #[arg(long, default_value_t = 72)]
        deadline_hours: i64,
        #[arg(long, default_value_t = true)]
        local_only: bool,
    },
    /// Inspect platform, git, gh, sandbox backends, and configured adapters (zero paid calls)
    Doctor,
    /// Show authoritative project snapshot, pending decisions, budgets, and deadline
    Status,
    /// Open interactive Ratatui TUI command center
    Open,
    /// Discover and inspect configured BYOA agent adapters
    Agent {
        #[command(subcommand)]
        action: AgentAction,
    },
    /// Propose, list, or run a deterministic walking-skeleton mock task
    Task {
        #[command(subcommand)]
        action: TaskAction,
    },
    /// Inspect, approve, or reject review packets and pending task approvals
    Review {
        #[command(subcommand)]
        action: ReviewAction,
    },
    /// Inspect or configure explicit budget ceilings
    Budget {
        #[command(subcommand)]
        action: BudgetAction,
    },
    /// Deterministic emergency stop (works offline without any LLM, INV-10)
    Stop {
        #[arg(long, default_value = "project")]
        scope: String,
        #[arg(long, default_value = "Human emergency stop via CLI")]
        reason: String,
    },
    /// Literature discovery, rights-aware local import, and visible browser handoff
    Literature {
        #[command(subcommand)]
        action: LiteratureAction,
    },
    /// Validate manuscript draft markers, citations, and counterevidence (NFR-06)
    Manuscript {
        /// Path to draft markdown/LaTeX section file
        #[arg(long)]
        draft: PathBuf,
        #[arg(long, default_value = "results")]
        section_id: String,
    },
    /// Export rights-filtered reproducibility bundle (FR-22)
    Export {
        #[arg(long, default_value = "reproduction")]
        kind: String,
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// Manage local Unix-socket daemon (`r2d`)
    Daemon {
        #[command(subcommand)]
        action: DaemonAction,
    },
    /// Launch Profile B Team Coordinator HTTP + SSE server
    Coordinator {
        #[command(subcommand)]
        action: CoordinatorAction,
    },
}

#[derive(Subcommand)]
enum AgentAction {
    List,
}

#[derive(Subcommand)]
enum TaskAction {
    List,
    Propose {
        #[arg(long)]
        alias: String,
        #[arg(long)]
        objective: String,
        #[arg(long, default_value = "experiment")]
        kind: String,
    },
    /// Runs an approved task through the deterministic MockAdapter and stages a review packet
    RunMock {
        #[arg(long)]
        task_id: String,
    },
}

#[derive(Subcommand)]
enum ReviewAction {
    List,
    ApproveTask {
        #[arg(long)]
        task_id: String,
        #[arg(long)]
        revision: u64,
        #[arg(long)]
        rationale: Option<String>,
    },
    DecidePacket {
        #[arg(long)]
        packet_id: String,
        #[arg(long)]
        revision: u64,
        #[arg(long, default_value = "approved")]
        decision: String,
        #[arg(long)]
        rationale: Option<String>,
    },
}

#[derive(Subcommand)]
enum BudgetAction {
    Show,
    SetUsd {
        /// Budget limit in whole USD (converted to exact integer micro-USD)
        #[arg(long)]
        usd: u64,
    },
}

#[derive(Subcommand)]
enum LiteratureAction {
    Search {
        query: String,
        #[arg(long, default_value_t = 5)]
        max_results: usize,
    },
    Import {
        path: PathBuf,
        #[arg(long)]
        title: String,
        #[arg(long, default_value = "restricted")]
        rights: String,
    },
    Handoff {
        url: String,
    },
    NoveltyReport,
}

#[derive(Subcommand)]
enum DaemonAction {
    Start,
    Status,
    Stop,
}

#[derive(Subcommand)]
enum CoordinatorAction {
    Serve {
        #[arg(long, default_value = "127.0.0.1:8787")]
        bind: String,
    },
}

fn local_state_dir(project_dir: &Path) -> PathBuf {
    project_dir.join(".r2").join("local")
}

fn local_db_path(project_dir: &Path) -> PathBuf {
    local_state_dir(project_dir).join("r2.db")
}

fn local_socket_path(project_dir: &Path) -> PathBuf {
    local_state_dir(project_dir).join("r2d.sock")
}

fn open_coordinator(project_dir: &Path) -> Result<Coordinator, DomainError> {
    let state_dir = local_state_dir(project_dir);
    let store = Store::open(local_db_path(project_dir))?;
    let cas = ArtifactCas::new(state_dir.join("cas"), 100 * 1024 * 1024, store.clone())?;
    Ok(Coordinator::new(store, cas, Arc::new(SystemClock)))
}

fn active_project_id(coord: &Coordinator) -> Result<ProjectId, DomainError> {
    let projects = coord.store.list_projects()?;
    projects.first().map(|p| p.id.clone()).ok_or_else(|| {
        DomainError::NotFound("no initialized R-2 project found; run `r2 init`".into())
    })
}

fn lead_actor(coord: &Coordinator, pid: &ProjectId) -> Result<Actor, DomainError> {
    let members = coord.store.list_members(pid)?;
    let lead = members
        .into_iter()
        .find(|m| m.roles.contains(&Role::Lead))
        .ok_or_else(|| DomainError::NotFound("project lead member not found".into()))?;
    Ok(Actor::human(lead.id.as_str()))
}

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("warn")),
        )
        .init();

    let cli = Cli::parse();
    if let Err(e) = dispatch(cli).await {
        eprintln!(
            "error [{}]: {}",
            serde_json::to_string(&e.code()).unwrap_or_default(),
            e
        );
        std::process::exit(1);
    }
}

async fn dispatch(cli: Cli) -> Result<(), DomainError> {
    match cli.command {
        Commands::Init {
            name,
            question,
            deadline_hours,
            local_only: _,
        } => {
            let pid = ProjectId::new();
            let now = Utc::now();
            let deadline = now + chrono::Duration::hours(deadline_hours.max(1));
            let (_repo, cfg, head) = GitRepo::init_research_project(
                &cli.project_dir,
                pid.clone(),
                &name,
                deadline,
                &question,
            )?;
            let coord = open_coordinator(&cli.project_dir)?;
            let proj = Project {
                id: pid.clone(),
                name: name.clone(),
                repo_id: None,
                local_path: Some(cli.project_dir.display().to_string()),
                common_branch: cfg.project.common_branch.clone(),
                accepted_commit: head.clone(),
                policy_hash: canonical_sha256(&cfg.policy)?,
                coordinator_epoch: 1,
                state_revision: 1,
                dispatch_stopped: false,
                stop_reason: None,
                created_at: now,
            };
            let lead = Member {
                id: MemberId::from_raw("mem-lead"),
                project_id: pid.clone(),
                external_identity: "local:lead".into(),
                display_name: "Project Lead".into(),
                roles: vec![Role::Lead, Role::DesignatedReviewer, Role::SafetyOfficer],
                status: MemberStatus::Active,
                joined_at: now,
            };
            coord.register_project(proj.clone(), cfg, lead.clone())?;

            // Register default local supervised compute worker
            let worker = WorkerOffer {
                worker_id: WorkerId::from_raw("wrk-local"),
                project_id: pid.clone(),
                owner_member_id: lead.id.clone(),
                labels: vec![std::env::consts::OS.into(), std::env::consts::ARCH.into()],
                cpu_cores: 4,
                ram_bytes: 4 * 1024 * 1024 * 1024,
                gpus: 0,
                disk_bytes: 20 * 1024 * 1024 * 1024,
                allowed_task_kinds: vec![
                    TaskKind::LiteratureSearch,
                    TaskKind::PaperReview,
                    TaskKind::HypothesisProposal,
                    TaskKind::ProtocolDesign,
                    TaskKind::Implementation,
                    TaskKind::Experiment,
                    TaskKind::Verification,
                    TaskKind::ManuscriptSection,
                    TaskKind::Report,
                ],
                allowed_data_classes: vec![DataClass::Public, DataClass::TeamShareable],
                provider_adapters: vec!["mock".into(), "manual".into()],
                max_concurrent_jobs: 2,
                active_jobs: 0,
                sandbox: SandboxKind::SupervisedLocal,
                sandbox_verified: false,
                state: WorkerState::Online,
                last_heartbeat: now,
            };
            coord.handle_command(
                &Actor::human(lead.id.as_str()),
                CommandEnvelope {
                    schema_version: PROTOCOL_VERSION,
                    project_id: pid.clone(),
                    idempotency_key: "init-register-local-worker".into(),
                    expected_revision: None,
                    command: Command::RegisterWorker { offer: worker },
                },
            );

            if cli.json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&serde_json::json!({
                        "project_id": pid,
                        "name": name,
                        "accepted_commit": head,
                        "budget_configured": false
                    }))
                    .unwrap()
                );
            } else {
                println!("Initialized R-2 project '{}' ({})", name, pid);
                println!("  Accepted commit: {}", head);
                println!("  Budgets: UNSET (run `r2 budget set-usd --usd <N>` before paid/unattended spend)");
            }
        }

        Commands::Doctor => {
            let (gh_ok, gh_msg) = probe_gh_cli();
            let local_sb = SupervisedLocalSandbox;
            let cont_sb = RootlessContainerSandbox::detect();
            let checks = serde_json::json!({
                "os": std::env::consts::OS,
                "arch": std::env::consts::ARCH,
                "gh_cli": { "ok": gh_ok, "detail": gh_msg },
                "sandbox_supervised": local_sb.probe().await.ok(),
                "sandbox_container": cont_sb.probe().await.unwrap_or_else(|e| e.to_string()),
                "adapters_env": {
                    "mock": "ready (no credentials)",
                    "manual": "ready (personal subscription handoff)",
                    "acp": "ready when local ACP CLI installed",
                    "gemini_api": std::env::var("GEMINI_API_KEY").is_ok(),
                    "openai_api": std::env::var("OPENAI_API_KEY").is_ok(),
                    "anthropic_api": std::env::var("ANTHROPIC_API_KEY").is_ok()
                }
            });
            println!("{}", serde_json::to_string_pretty(&checks).unwrap());
        }

        Commands::Status => {
            let coord = open_coordinator(&cli.project_dir)?;
            let pid = active_project_id(&coord)?;
            let snap = coord.get_snapshot(&pid)?;
            if cli.json {
                println!("{}", serde_json::to_string_pretty(&snap).unwrap());
            } else {
                println!(
                    "Project: {} ({}) rev={} commit={}",
                    snap.project.name,
                    snap.project.id,
                    snap.project.state_revision,
                    snap.project.accepted_commit
                );
                println!(
                    "Dispatch stopped: {} | Tasks: {} | Pending Reviews: {} | Budget Accounts: {}",
                    snap.project.dispatch_stopped,
                    snap.tasks.len(),
                    snap.review_packets
                        .iter()
                        .filter(|p| p.state == ReviewState::Pending)
                        .count(),
                    snap.budget_accounts.len()
                );
            }
        }

        Commands::Open => {
            let coord = open_coordinator(&cli.project_dir)?;
            let pid = active_project_id(&coord)?;
            let actor = lead_actor(&coord, &pid)?;
            let snap = coord.get_snapshot(&pid)?;
            let ui = UiState {
                snapshot: Some(snap),
                ..UiState::default()
            };
            run_interactive_tui(ui, |state, effect| match effect {
                UiEffect::EmergencyStopProject => {
                    let _ = coord.handle_command(
                        &actor,
                        CommandEnvelope {
                            schema_version: PROTOCOL_VERSION,
                            project_id: pid.clone(),
                            idempotency_key: format!("tui-stop-{}", Utc::now().timestamp_millis()),
                            expected_revision: None,
                            command: Command::Stop {
                                scope: StopScope::Project,
                                reason: "TUI F12 emergency stop".into(),
                            },
                        },
                    );
                    if let Ok(s) = coord.get_snapshot(&pid) {
                        state.snapshot = Some(s);
                    }
                }
                UiEffect::ApprovePacket { packet_id, revision } => {
                    let _ = coord.handle_command(
                        &actor,
                        CommandEnvelope {
                            schema_version: PROTOCOL_VERSION,
                            project_id: pid.clone(),
                            idempotency_key: format!("tui-apr-{packet_id}-{revision}"),
                            expected_revision: None,
                            command: Command::ReviewPacketAction {
                                packet_id,
                                expected_packet_revision: revision,
                                decision: ReviewState::Approved,
                                rationale: Some("Approved via TUI".into()),
                            },
                        },
                    );
                    if let Ok(s) = coord.get_snapshot(&pid) {
                        state.snapshot = Some(s);
                    }
                }
                UiEffect::RejectPacket { packet_id, revision } => {
                    let _ = coord.handle_command(
                        &actor,
                        CommandEnvelope {
                            schema_version: PROTOCOL_VERSION,
                            project_id: pid.clone(),
                            idempotency_key: format!("tui-rej-{packet_id}-{revision}"),
                            expected_revision: None,
                            command: Command::ReviewPacketAction {
                                packet_id,
                                expected_packet_revision: revision,
                                decision: ReviewState::Rejected,
                                rationale: Some("Rejected via TUI".into()),
                            },
                        },
                    );
                    if let Ok(s) = coord.get_snapshot(&pid) {
                        state.snapshot = Some(s);
                    }
                }
                UiEffect::SendUserMessage(msg) => {
                    if msg.to_ascii_lowercase().contains("away") {
                        if let Ok(s) = coord.get_snapshot(&pid) {
                            let events = coord.store.list_events_after(&pid, 0, 20).unwrap_or_default();
                            let recap = synthesize_away_recap(
                                &s.project,
                                &events,
                                &s.review_packets,
                                &s.budget_accounts,
                            );
                            state.chat.push(r2_tui::ChatMessage {
                                sender: "Master".into(),
                                text: recap,
                            });
                        }
                    } else {
                        state.chat.push(r2_tui::ChatMessage {
                            sender: "Master".into(),
                            text: format!(
                                "Noted: '{msg}'. Use `r2 task propose` or review pending decisions to proceed."
                            ),
                        });
                    }
                }
                UiEffect::None => {}
            })
            .map_err(|e| DomainError::Internal(format!("TUI error: {e}")))?;
        }

        Commands::Agent {
            action: AgentAction::List,
        } => {
            let adapters = serde_json::json!([
                {"id": "mock", "auth": "none", "unattended_safe": true},
                {"id": "manual", "auth": "human_subscription_handoff", "unattended_safe": false},
                {"id": "acp", "auth": "member_native_cli_login", "unattended_safe": false},
                {"id": "gemini-api", "auth": "GEMINI_API_KEY", "configured": std::env::var("GEMINI_API_KEY").is_ok()},
                {"id": "openai-api", "auth": "OPENAI_API_KEY", "configured": std::env::var("OPENAI_API_KEY").is_ok()},
                {"id": "anthropic-api", "auth": "ANTHROPIC_API_KEY", "configured": std::env::var("ANTHROPIC_API_KEY").is_ok()},
                {"id": "local-model", "auth": "local_http_endpoint (e.g. Ollama)", "unattended_safe": true}
            ]);
            println!("{}", serde_json::to_string_pretty(&adapters).unwrap());
        }

        Commands::Task { action } => {
            let coord = open_coordinator(&cli.project_dir)?;
            let pid = active_project_id(&coord)?;
            let actor = lead_actor(&coord, &pid)?;
            match action {
                TaskAction::List => {
                    let tasks = coord.store.list_tasks(&pid)?;
                    if cli.json {
                        println!("{}", serde_json::to_string_pretty(&tasks).unwrap());
                    } else {
                        for t in tasks {
                            println!(
                                "{} ({}) rev={} state={:?} — {}",
                                t.alias, t.id, t.revision, t.state, t.objective
                            );
                        }
                    }
                }
                TaskAction::Propose {
                    alias,
                    objective,
                    kind,
                } => {
                    let (proj, _) = coord.store.get_project(&pid)?;
                    let now = Utc::now();
                    let parsed_kind = match kind.as_str() {
                        "literature_search" => TaskKind::LiteratureSearch,
                        "hypothesis_proposal" => TaskKind::HypothesisProposal,
                        "protocol_design" => TaskKind::ProtocolDesign,
                        "implementation" => TaskKind::Implementation,
                        "verification" => TaskKind::Verification,
                        "manuscript_section" => TaskKind::ManuscriptSection,
                        _ => TaskKind::Experiment,
                    };
                    let task = Task {
                        id: TaskId::new(),
                        alias,
                        project_id: pid.clone(),
                        kind: parsed_kind,
                        owner_member_id: MemberId::from_raw(&actor.id),
                        snapshot: TaskSnapshot {
                            accepted_commit: proj.accepted_commit,
                            spec_hash: sha256_bytes(b"spec"),
                            policy_hash: proj.policy_hash,
                            protocol_id: None,
                        },
                        objective,
                        inputs: vec![],
                        outputs_required: vec!["review_packet".into()],
                        depends_on: vec![],
                        allowed_tools: vec![
                            "read_project".into(),
                            "run_approved_experiment".into(),
                        ],
                        allowed_write_paths: vec!["experiments/runs".into(), "reports".into()],
                        allowed_data_classes: vec![DataClass::Public],
                        resources: ResourceRequirements::default(),
                        budget_ceiling: BudgetCeiling {
                            api_cost_usd_micros: Some(UsdMicros(500_000)),
                            ..Default::default()
                        },
                        retry_policy: RetryPolicy::default(),
                        acceptance: vec!["negative_results_preserved".into()],
                        approval_required: true,
                        is_discretionary: true,
                        state: TaskState::Draft,
                        revision: 1,
                        attempts_used: 0,
                        created_at: now,
                        updated_at: now,
                    };
                    let resp = coord.handle_command(
                        &actor,
                        CommandEnvelope {
                            schema_version: PROTOCOL_VERSION,
                            project_id: pid,
                            idempotency_key: format!("propose-{}", task.id),
                            expected_revision: None,
                            command: Command::ProposeTask { task },
                        },
                    );
                    println!("{}", serde_json::to_string_pretty(&resp).unwrap());
                }
                TaskAction::RunMock { task_id } => {
                    let tid = TaskId::from_raw(task_id);
                    let worker_actor = Actor::worker("wrk-local");
                    let lease_resp = coord.handle_command(
                        &worker_actor,
                        CommandEnvelope {
                            schema_version: PROTOCOL_VERSION,
                            project_id: pid.clone(),
                            idempotency_key: format!(
                                "lease-{}-{}",
                                tid,
                                Utc::now().timestamp_millis()
                            ),
                            expected_revision: None,
                            command: Command::AcquireLease {
                                worker_id: WorkerId::from_raw("wrk-local"),
                                task_id: Some(tid.clone()),
                                lease_duration_secs: 120,
                            },
                        },
                    );
                    if !lease_resp.ok {
                        return Err(DomainError::Conflict(lease_resp.message));
                    }
                    let attempt_id =
                        AttemptId::from_raw(lease_resp.data["attempt_id"].as_str().unwrap());
                    let lease_id = LeaseId::from_raw(lease_resp.data["lease_id"].as_str().unwrap());
                    let fence = lease_resp.data["fence_token"].as_u64().unwrap();
                    let task = coord.store.get_task(&tid)?;

                    let mock = MockAdapter::default_success();
                    let handle = mock
                        .start(AuthorizedAgentRequest {
                            attempt_id: attempt_id.clone(),
                            task_id: tid.clone(),
                            task_revision: task.revision,
                            lease_id,
                            fence_token: fence,
                            role: SpecialistRole::Experimenter,
                            system_policy_prompt: "Follow R-2 constitution".into(),
                            project_context: "Local walking skeleton".into(),
                            task_prompt: task.objective.clone(),
                            allowed_tools: task.allowed_tools.clone(),
                            allowed_write_paths: task.allowed_write_paths.clone(),
                            workspace_path: cli.project_dir.clone(),
                            max_output_tokens: Some(1024),
                            deadline_utc: Utc::now() + chrono::Duration::minutes(5),
                            unattended: false,
                        })
                        .await
                        .map_err(|e| DomainError::Internal(e.to_string()))?;
                    let payload = handle
                        .completion
                        .await
                        .map_err(|e| DomainError::Internal(e.to_string()))?
                        .map_err(|e| DomainError::Internal(e.to_string()))?;

                    let art = coord.cas.stage_and_commit(
                        StageArtifactRequest {
                            project_id: pid.clone(),
                            owner_member_id: task.owner_member_id.clone(),
                            producer_attempt_id: Some(attempt_id.clone()),
                            media_type: "application/json".into(),
                            expected_sha256: None,
                            input_lineage: vec![],
                            rights: RightsDecision::open_public(
                                task.owner_member_id.clone(),
                                "mock-run",
                                Utc::now(),
                            ),
                            bytes: serde_json::to_vec_pretty(&payload).unwrap(),
                            now: Utc::now(),
                        },
                        &SecretScanner::default(),
                    )?;

                    let packet = synthesize_review_packet(
                        pid.clone(),
                        &task,
                        &payload,
                        PacketImpact::Standard,
                        None,
                        vec![art.id.clone()],
                        Utc::now(),
                    );
                    let accounts = coord.store.list_budget_accounts(&pid)?;
                    let usage = accounts
                        .first()
                        .map(|a| {
                            vec![(
                                a.id.clone(),
                                a.dimension,
                                payload.observed_cost_usd_micros.map(|u| u.0).unwrap_or(0),
                                payload.usage_quality,
                            )]
                        })
                        .unwrap_or_default();

                    let complete_resp = coord.handle_command(
                        &worker_actor,
                        CommandEnvelope {
                            schema_version: PROTOCOL_VERSION,
                            project_id: pid,
                            idempotency_key: format!("complete-{attempt_id}"),
                            expected_revision: None,
                            command: Command::CompleteAttempt {
                                attempt_id,
                                fence_token: fence,
                                succeeded: true,
                                termination_confirmed: true,
                                terminal_reason: Some("mock completed".into()),
                                observed_usage: usage,
                                review_packet_draft: Some(packet),
                                artifacts: vec![art.id],
                            },
                        },
                    );
                    println!("{}", serde_json::to_string_pretty(&complete_resp).unwrap());
                }
            }
        }

        Commands::Review { action } => {
            let coord = open_coordinator(&cli.project_dir)?;
            let pid = active_project_id(&coord)?;
            let actor = lead_actor(&coord, &pid)?;
            match action {
                ReviewAction::List => {
                    let packets = coord.store.list_review_packets(&pid)?;
                    println!("{}", serde_json::to_string_pretty(&packets).unwrap());
                }
                ReviewAction::ApproveTask {
                    task_id,
                    revision,
                    rationale,
                } => {
                    let tid = TaskId::from_raw(task_id);
                    let task = coord.store.get_task(&tid)?;
                    let hash = task_approval_payload_hash(&task)?;
                    let resp = coord.handle_command(
                        &actor,
                        CommandEnvelope {
                            schema_version: PROTOCOL_VERSION,
                            project_id: pid,
                            idempotency_key: format!("approve-{tid}-{revision}"),
                            expected_revision: None,
                            command: Command::ApproveTask {
                                task_id: tid,
                                expected_task_revision: revision,
                                expected_payload_hash: hash,
                                expires_in_secs: 3600,
                                rationale,
                            },
                        },
                    );
                    println!("{}", serde_json::to_string_pretty(&resp).unwrap());
                }
                ReviewAction::DecidePacket {
                    packet_id,
                    revision,
                    decision,
                    rationale,
                } => {
                    let state = match decision.as_str() {
                        "approved" => ReviewState::Approved,
                        "acknowledged" => ReviewState::Acknowledged,
                        "rejected" => ReviewState::Rejected,
                        _ => ReviewState::ChangesRequested,
                    };
                    let resp = coord.handle_command(
                        &actor,
                        CommandEnvelope {
                            schema_version: PROTOCOL_VERSION,
                            project_id: pid,
                            idempotency_key: format!("pkt-{packet_id}-{revision}"),
                            expected_revision: None,
                            command: Command::ReviewPacketAction {
                                packet_id: ReviewPacketId::from_raw(packet_id),
                                expected_packet_revision: revision,
                                decision: state,
                                rationale,
                            },
                        },
                    );
                    println!("{}", serde_json::to_string_pretty(&resp).unwrap());
                }
            }
        }

        Commands::Budget { action } => {
            let coord = open_coordinator(&cli.project_dir)?;
            let pid = active_project_id(&coord)?;
            let actor = lead_actor(&coord, &pid)?;
            match action {
                BudgetAction::Show => {
                    let accounts = coord.store.list_budget_accounts(&pid)?;
                    println!("{}", serde_json::to_string_pretty(&accounts).unwrap());
                }
                BudgetAction::SetUsd { usd } => {
                    let acc = BudgetAccount {
                        id: BudgetAccountId::from_raw("acc-project-usd"),
                        project_id: pid.clone(),
                        owner_member_id: None,
                        scope: BudgetScope::Project,
                        dimension: BudgetDimension::ApiCostUsdMicros,
                        limit_amount: Some(usd.saturating_mul(1_000_000)),
                        committed_actual: 0,
                        active_reserved: 0,
                        unreconciled_hold: 0,
                        quality: ObservationQuality::Exact,
                        frozen_overrun: false,
                        updated_at: Utc::now(),
                    };
                    let resp = coord.handle_command(
                        &actor,
                        CommandEnvelope {
                            schema_version: PROTOCOL_VERSION,
                            project_id: pid,
                            idempotency_key: format!("budget-usd-{usd}"),
                            expected_revision: None,
                            command: Command::ConfigureBudget { account: acc },
                        },
                    );
                    println!("{}", serde_json::to_string_pretty(&resp).unwrap());
                }
            }
        }

        Commands::Stop { scope, reason } => {
            let coord = open_coordinator(&cli.project_dir)?;
            let pid = active_project_id(&coord)?;
            let actor = lead_actor(&coord, &pid)?;
            let stop_scope = if let Some(tid) = scope.strip_prefix("task:") {
                StopScope::Task(TaskId::from_raw(tid))
            } else if let Some(sid) = scope.strip_prefix("session:") {
                StopScope::Session(SleepSessionId::from_raw(sid))
            } else {
                StopScope::Project
            };
            let resp = coord.handle_command(
                &actor,
                CommandEnvelope {
                    schema_version: PROTOCOL_VERSION,
                    project_id: pid,
                    idempotency_key: format!("stop-{}", Utc::now().timestamp_millis()),
                    expected_revision: None,
                    command: Command::Stop {
                        scope: stop_scope,
                        reason,
                    },
                },
            );
            println!("{}", serde_json::to_string_pretty(&resp).unwrap());
        }

        Commands::Literature { action } => {
            let coord = open_coordinator(&cli.project_dir)?;
            let pid = active_project_id(&coord)?;
            match action {
                LiteratureAction::Search { query, max_results } => {
                    let src = ArxivSource::default();
                    let page = src
                        .search(SearchRequest {
                            project_id: pid.clone(),
                            research_question: query.clone(),
                            query: query.clone(),
                            max_results,
                            year_from: None,
                            cursor: None,
                        })
                        .await
                        .map_err(|e| DomainError::Internal(e.to_string()))?;
                    let log = r2_literature::make_search_log(pid, "arxiv", query, &page);
                    coord.store.insert_search_log(&log)?;
                    println!("{}", serde_json::to_string_pretty(&page).unwrap());
                }
                LiteratureAction::Import {
                    path,
                    title,
                    rights,
                } => {
                    let actor = lead_actor(&coord, &pid)?;
                    let now = Utc::now();
                    let decision = if rights == "public" {
                        RightsDecision::open_public(
                            MemberId::from_raw(&actor.id),
                            "user-declared-public",
                            now,
                        )
                    } else {
                        RightsDecision::conservative_restricted(
                            MemberId::from_raw(&actor.id),
                            "user-declared-restricted",
                            now,
                        )
                    };
                    let (rec, sections) =
                        import_local_paper_file(&path, pid, title, decision, now)?;
                    coord.store.upsert_paper(&rec)?;
                    println!(
                        "{}",
                        serde_json::to_string_pretty(&serde_json::json!({
                            "paper_id": rec.id,
                            "sections": sections,
                            "rights": rec.rights
                        }))
                        .unwrap()
                    );
                }
                LiteratureAction::Handoff { url } => {
                    let handoff = prepare_visible_browser_handoff(&url)?;
                    println!("{}", serde_json::to_string_pretty(&handoff).unwrap());
                }
                LiteratureAction::NoveltyReport => {
                    let papers = coord.store.list_papers(&pid)?;
                    let md = generate_novelty_assessment_markdown(&[], &papers);
                    println!("{md}");
                }
            }
        }

        Commands::Manuscript { draft, section_id } => {
            let coord = open_coordinator(&cli.project_dir)?;
            let pid = active_project_id(&coord)?;
            let snap = coord.get_snapshot(&pid)?;
            let text = std::fs::read_to_string(&draft)
                .map_err(|e| DomainError::NotFound(format!("read draft failed: {e}")))?;
            let section = SectionContract {
                id: section_id.clone(),
                title: section_id,
                purpose: "Validated manuscript section".into(),
                allowed_claim_ids: snap.claims.iter().map(|c| c.id.clone()).collect(),
                required_claim_ids: vec![],
                required_counterevidence_ids: vec![],
                required_definitions: vec![],
                figure_ids: vec![],
                max_words: None,
            };
            let report = r2_manuscript::validate_and_compile_section(
                &section,
                &text,
                &snap.claims,
                &snap.experiment_runs,
                &snap.papers,
            );
            println!("{}", serde_json::to_string_pretty(&report).unwrap());
            if !report.passed {
                return Err(DomainError::Validation(format!(
                    "manuscript validation failed with {} error(s)",
                    report.errors.len()
                )));
            }
        }

        Commands::Export { kind, out } => {
            let coord = open_coordinator(&cli.project_dir)?;
            let pid = active_project_id(&coord)?;
            let snap = coord.get_snapshot(&pid)?;
            let bundle = build_reproduction_bundle(
                &snap.project,
                &kind,
                &snap.experiment_runs,
                &snap.claims,
                &[],
                Utc::now(),
            );
            let json = serde_json::to_string_pretty(&bundle).unwrap();
            if let Some(out_path) = out {
                std::fs::write(&out_path, &json)
                    .map_err(|e| DomainError::Internal(format!("write export failed: {e}")))?;
                println!("Exported reproduction bundle to {}", out_path.display());
            } else {
                println!("{json}");
            }
        }

        Commands::Daemon { action } => {
            let sock = local_socket_path(&cli.project_dir);
            match action {
                DaemonAction::Start => {
                    let coord = open_coordinator(&cli.project_dir)?;
                    let recovered = coord.reconcile_on_startup()?;
                    eprintln!(
                        "r2d starting on {} (reconciled {} stale leases)",
                        sock.display(),
                        recovered
                    );
                    let shutdown = CancellationToken::new();
                    LocalIpcServer::new(&sock, coord).serve(shutdown).await?;
                }
                DaemonAction::Status => {
                    let client = LocalIpcClient::new(&sock);
                    let resp = client.send(&IpcRequest::Ping).await?;
                    println!("{}", serde_json::to_string_pretty(&resp).unwrap());
                }
                DaemonAction::Stop => {
                    let client = LocalIpcClient::new(&sock);
                    let resp = client.send(&IpcRequest::Shutdown).await?;
                    println!("{}", serde_json::to_string_pretty(&resp).unwrap());
                }
            }
        }

        Commands::Coordinator {
            action: CoordinatorAction::Serve { bind },
        } => {
            let coord = open_coordinator(&cli.project_dir)?;
            let _ = coord.reconcile_on_startup()?;
            let router = build_team_router(coord);
            let listener = tokio::net::TcpListener::bind(&bind)
                .await
                .map_err(|e| DomainError::Internal(format!("bind {bind} failed: {e}")))?;
            eprintln!("R-2 Team Coordinator listening on http://{bind} (put behind TLS reverse proxy in production)");
            axum::serve(listener, router)
                .await
                .map_err(|e| DomainError::Internal(format!("server error: {e}")))?;
        }
    }
    Ok(())
}
