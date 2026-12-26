use r2_core::*;
use r2_git::GitRepo;
use r2_policy::*;
use r2_protocol::*;
use r2_science::{freeze_protocol, validate_claim_promotion};
use r2_store::{
    ArtifactCas, AuthTokenRecord, LeaseReservationRequest, ReconcileUsageRequest, Store,
};
use rand::RngCore;
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use tokio::sync::broadcast;

/// Sole authoritative writer for shared R-2 runtime state (ADR-002, ADR-008, §3.4).
#[derive(Clone)]
pub struct Coordinator {
    pub store: Store,
    pub cas: ArtifactCas,
    pub clock: Arc<dyn Clock>,
    pub scanner: Arc<SecretScanner>,
    event_tx: broadcast::Sender<Event>,
}

impl Coordinator {
    pub fn new(store: Store, cas: ArtifactCas, clock: Arc<dyn Clock>) -> Self {
        let (event_tx, _) = broadcast::channel(512);
        Self {
            store,
            cas,
            clock,
            scanner: Arc::new(SecretScanner::default()),
            event_tx,
        }
    }

    pub fn subscribe_events(&self) -> broadcast::Receiver<Event> {
        self.event_tx.subscribe()
    }

    /// Startup crash recovery (§13.3, §18.4): increments coordinator epoch, revokes stale
    /// leases from prior process lifetime, and halts active Sleep sessions (never auto-resumes!).
    pub fn reconcile_on_startup(&self) -> Result<usize, DomainError> {
        let now = self.clock.now_utc();
        let projects = self.store.list_projects()?;
        let mut reconciled = 0usize;
        for mut proj in projects {
            let (_, cfg) = self.store.get_project(&proj.id)?;
            proj.coordinator_epoch += 1;
            proj.state_revision += 1;
            let revoked = self.store.revoke_active_leases(&proj.id, None)?;
            reconciled += revoked.len();

            // Never auto-resume Sleep Mode after daemon/coordinator crash (§13.3).
            let sessions = self.store.list_sleep_sessions(&proj.id)?;
            for mut sess in sessions {
                if matches!(
                    sess.state,
                    SleepState::Running | SleepState::Armed | SleepState::Paused
                ) {
                    sess.state = if revoked.is_empty() {
                        SleepState::Stopped
                    } else {
                        SleepState::TerminationUnknown
                    };
                    sess.ended_at = Some(now);
                    sess.stop_reason = Some(
                        "halted on coordinator restart; explicit human reauthorization required"
                            .into(),
                    );
                    self.store.upsert_sleep_session(&sess, now)?;
                }
            }
            self.store.update_project(&proj, &cfg)?;
            let mut payload = BTreeMap::new();
            payload.insert(
                "coordinator_epoch".into(),
                serde_json::json!(proj.coordinator_epoch),
            );
            payload.insert("revoked_leases".into(), serde_json::json!(revoked.len()));
            let ev = self.store.append_event(
                &proj.id,
                "startup",
                Actor::coordinator(),
                "coordinator.recovered",
                now,
                payload,
            )?;
            let _ = self.event_tx.send(ev);
        }
        Ok(reconciled)
    }

    /// Registers a newly initialized project and its lead member.
    pub fn register_project(
        &self,
        project: Project,
        config: ProjectConfig,
        lead_member: Member,
    ) -> Result<Event, DomainError> {
        config.validate()?;
        self.store.insert_project(&project, &config)?;
        self.store.upsert_member(&lead_member)?;
        let now = self.clock.now_utc();
        let mut payload = BTreeMap::new();
        payload.insert("name".into(), serde_json::json!(project.name));
        payload.insert(
            "accepted_commit".into(),
            serde_json::json!(project.accepted_commit),
        );
        let ev = self.store.append_event(
            &project.id,
            project.id.as_str(),
            Actor::human(lead_member.id.as_str()),
            "project.initialized",
            now,
            payload,
        )?;
        let _ = self.event_tx.send(ev.clone());
        Ok(ev)
    }

    /// Generates a cryptographically random bearer token for a verified member or worker (§4.2).
    pub fn issue_auth_token(
        &self,
        project_id: &ProjectId,
        actor_kind: ActorKind,
        actor_id: impl Into<String>,
        scopes: Vec<String>,
        ttl_hours: i64,
    ) -> Result<String, DomainError> {
        let mut raw_bytes = [0u8; 32];
        rand::thread_rng().fill_bytes(&mut raw_bytes);
        let raw_token = format!("r2tok_{}", hex::encode(raw_bytes));
        let now = self.clock.now_utc();
        let rec = AuthTokenRecord {
            token_sha256: sha256_bytes(raw_token.as_bytes()),
            project_id: project_id.clone(),
            actor_kind,
            actor_id: actor_id.into(),
            scopes,
            revoked: false,
            created_at: now,
            expires_at: now + chrono::Duration::hours(ttl_hours),
        };
        self.store.insert_auth_token(&rec)?;
        Ok(raw_token)
    }

    pub fn get_snapshot(&self, project_id: &ProjectId) -> Result<ProjectSnapshot, DomainError> {
        let (project, config) = self.store.get_project(project_id)?;
        Ok(ProjectSnapshot {
            protocol_version: PROTOCOL_VERSION,
            project,
            config,
            members: self.store.list_members(project_id)?,
            tasks: self.store.list_tasks(project_id)?,
            workers: self.store.list_workers(project_id)?,
            budget_accounts: self.store.list_budget_accounts(project_id)?,
            review_packets: self.store.list_review_packets(project_id)?,
            sleep_sessions: self.store.list_sleep_sessions(project_id)?,
            hypotheses: self.store.list_hypotheses(project_id)?,
            protocols: self.store.list_protocols(project_id)?,
            experiment_runs: self.store.list_experiment_runs(project_id)?,
            claims: self.store.list_claims(project_id)?,
            papers: self.store.list_papers(project_id)?,
            event_cursor: self.store.latest_event_sequence(project_id)?,
        })
    }

    /// Processes a versioned `CommandEnvelope` with idempotency, RBAC, and invariant enforcement.
    pub fn handle_command(&self, actor: &Actor, env: CommandEnvelope) -> CommandResponse {
        if env.schema_version != PROTOCOL_VERSION {
            return CommandResponse::err(&DomainError::UnsupportedSchema(env.schema_version), 0);
        }
        let current_rev = self
            .store
            .get_project(&env.project_id)
            .map(|(p, _)| p.state_revision)
            .unwrap_or(0);

        let req_hash = match canonical_sha256(&env) {
            Ok(h) => h,
            Err(e) => return CommandResponse::err(&e, current_rev),
        };

        // Idempotency receipt check (§18.3, FR-20)
        if !env.idempotency_key.is_empty() {
            if let Ok(Some((saved_hash, saved_resp))) =
                self.store
                    .get_command_receipt(&env.project_id, &actor.id, &env.idempotency_key)
            {
                if saved_hash != req_hash.as_str() {
                    return CommandResponse::err(
                        &DomainError::Conflict(
                            "idempotency_key reused with different command payload".into(),
                        ),
                        current_rev,
                    );
                }
                if let Ok(resp) = serde_json::from_str::<CommandResponse>(&saved_resp) {
                    return resp;
                }
            }
        }

        let resp = match self.execute_command_inner(actor, &env) {
            Ok(r) => r,
            Err(e) => CommandResponse::err(&e, current_rev),
        };

        if !env.idempotency_key.is_empty() {
            if let Ok(json) = serde_json::to_string(&resp) {
                let _ = self.store.save_command_receipt(
                    &env.project_id,
                    &actor.id,
                    &env.idempotency_key,
                    req_hash.as_str(),
                    &json,
                    self.clock.now_utc(),
                );
            }
        }
        resp
    }

    fn execute_command_inner(
        &self,
        actor: &Actor,
        env: &CommandEnvelope,
    ) -> Result<CommandResponse, DomainError> {
        let now = self.clock.now_utc();
        let (mut project, config) = self.store.get_project(&env.project_id)?;

        if let Some(expected) = env.expected_revision {
            if expected != project.state_revision {
                return Err(DomainError::StaleRevision {
                    expected,
                    actual: project.state_revision,
                });
            }
        }

        let member = if actor.is_human() {
            self.store
                .get_member(&project.id, &MemberId::from_raw(&actor.id))?
        } else {
            None
        };

        let mut data = BTreeMap::new();
        let mut emitted = Vec::new();

        match &env.command {
            Command::ProposeTask { task } => {
                authorize_operation(actor, member.as_ref(), Operation::ProposeTask, true)?;
                let mut t = task.clone();
                t.project_id = project.id.clone();
                t.state = if t.approval_required {
                    TaskState::AwaitingApproval
                } else {
                    TaskState::Ready
                };
                t.updated_at = now;

                // Validate DAG acyclicity including the new task (§7.1)
                let mut all_tasks = self.store.list_tasks(&project.id)?;
                all_tasks.retain(|x| x.id != t.id);
                all_tasks.push(t.clone());
                validate_task_dag(&all_tasks)?;

                self.store.upsert_task(&t)?;
                let payload_hash = task_approval_payload_hash(&t)?;
                project.state_revision += 1;
                self.store.update_project(&project, &config)?;

                let mut ev_p = BTreeMap::new();
                ev_p.insert("task_id".into(), serde_json::json!(t.id.as_str()));
                ev_p.insert("alias".into(), serde_json::json!(&t.alias));
                ev_p.insert(
                    "approval_hash".into(),
                    serde_json::json!(payload_hash.as_str()),
                );
                let ev = self.store.append_event(
                    &project.id,
                    t.id.as_str(),
                    actor.clone(),
                    "task.proposed",
                    now,
                    ev_p,
                )?;
                let _ = self.event_tx.send(ev.clone());
                emitted.push(ev);
                data.insert("task_id".into(), serde_json::json!(t.id.as_str()));
                data.insert(
                    "approval_payload_hash".into(),
                    serde_json::json!(payload_hash.as_str()),
                );
            }

            Command::ApproveTask {
                task_id,
                expected_task_revision,
                expected_payload_hash,
                expires_in_secs,
                rationale,
            } => {
                let mut task = self.store.get_task(task_id)?;
                let is_owner = actor.id == task.owner_member_id.as_str();
                authorize_operation(actor, member.as_ref(), Operation::ApproveOwnTask, is_owner)?;

                if task.revision != *expected_task_revision {
                    return Err(DomainError::StaleRevision {
                        expected: *expected_task_revision,
                        actual: task.revision,
                    });
                }
                let actual_hash = task_approval_payload_hash(&task)?;
                if &actual_hash != expected_payload_hash {
                    return Err(DomainError::ApprovalRequired(
                        "task payload hash mismatch; preview exact task before approving (INV-12)"
                            .into(),
                    ));
                }

                let approval = Approval {
                    id: ApprovalId::new(),
                    project_id: project.id.clone(),
                    actor_member_id: MemberId::from_raw(&actor.id),
                    action: ApprovalAction::ExecuteTask,
                    target_id: task.id.0.clone(),
                    target_revision: task.revision,
                    payload_hash: actual_hash,
                    scope: task.allowed_tools.clone(),
                    status: ApprovalStatus::Active,
                    rationale: rationale.clone(),
                    created_at: now,
                    expires_at: now + chrono::Duration::seconds((*expires_in_secs).max(60)),
                };
                self.store.insert_approval(&approval)?;

                if task.state == TaskState::AwaitingApproval || task.state == TaskState::Draft {
                    transition_task(&mut task, *expected_task_revision, TaskState::Ready, now)?;
                    // Keep approval bound to the Ready revision too so AcquireLease validates exact revision
                    let mut ready_approval = approval.clone();
                    ready_approval.id = ApprovalId::new();
                    ready_approval.target_revision = task.revision;
                    ready_approval.payload_hash = task_approval_payload_hash(&task)?;
                    self.store.insert_approval(&ready_approval)?;
                    self.store.upsert_task(&task)?;
                }

                project.state_revision += 1;
                self.store.update_project(&project, &config)?;
                let mut ev_p = BTreeMap::new();
                ev_p.insert("task_id".into(), serde_json::json!(task.id.as_str()));
                ev_p.insert(
                    "approval_id".into(),
                    serde_json::json!(approval.id.as_str()),
                );
                let ev = self.store.append_event(
                    &project.id,
                    task.id.as_str(),
                    actor.clone(),
                    "task.approved",
                    now,
                    ev_p,
                )?;
                let _ = self.event_tx.send(ev.clone());
                emitted.push(ev);
                data.insert(
                    "approval_id".into(),
                    serde_json::json!(approval.id.as_str()),
                );
                data.insert("task_revision".into(), serde_json::json!(task.revision));
            }

            Command::RejectTask {
                task_id,
                expected_task_revision,
                rationale,
            } => {
                let mut task = self.store.get_task(task_id)?;
                let is_owner = actor.id == task.owner_member_id.as_str();
                authorize_operation(actor, member.as_ref(), Operation::ApproveOwnTask, is_owner)?;
                transition_task(&mut task, *expected_task_revision, TaskState::Rejected, now)?;
                self.store.upsert_task(&task)?;
                project.state_revision += 1;
                self.store.update_project(&project, &config)?;
                let mut ev_p = BTreeMap::new();
                ev_p.insert("rationale".into(), serde_json::json!(rationale));
                let ev = self.store.append_event(
                    &project.id,
                    task.id.as_str(),
                    actor.clone(),
                    "task.rejected",
                    now,
                    ev_p,
                )?;
                let _ = self.event_tx.send(ev.clone());
                emitted.push(ev);
            }

            Command::ReviewPacketAction {
                packet_id,
                expected_packet_revision,
                decision,
                rationale,
            } => {
                let mut packet = self.store.get_review_packet(packet_id)?;
                let is_owner = actor.id == packet.owner_member_id.as_str();
                authorize_operation(actor, member.as_ref(), Operation::ApproveOwnTask, is_owner)?;
                if packet.revision != *expected_packet_revision {
                    return Err(DomainError::StaleRevision {
                        expected: *expected_packet_revision,
                        actual: packet.revision,
                    });
                }
                packet.state = *decision;
                packet.revision += 1;
                packet.reviewed_at = Some(now);
                packet.reviewed_by = Some(MemberId::from_raw(&actor.id));
                packet.review_rationale = rationale.clone();
                self.store.upsert_review_packet(&packet)?;

                // Update associated task if awaiting review
                if let Ok(mut task) = self.store.get_task(&packet.task_id) {
                    if task.state == TaskState::AwaitingReview {
                        let next = match decision {
                            ReviewState::Approved | ReviewState::Acknowledged => {
                                TaskState::Accepted
                            }
                            ReviewState::ChangesRequested | ReviewState::Rejected => {
                                TaskState::NeedsRevision
                            }
                            _ => task.state,
                        };
                        if next != task.state {
                            let rev = task.revision;
                            transition_task(&mut task, rev, next, now)?;
                            self.store.upsert_task(&task)?;
                        }
                    }
                }

                project.state_revision += 1;
                self.store.update_project(&project, &config)?;
                let mut ev_p = BTreeMap::new();
                ev_p.insert("packet_id".into(), serde_json::json!(packet.id.as_str()));
                ev_p.insert(
                    "decision".into(),
                    serde_json::json!(format!("{decision:?}")),
                );
                let ev = self.store.append_event(
                    &project.id,
                    packet.task_id.as_str(),
                    actor.clone(),
                    "review.decided",
                    now,
                    ev_p,
                )?;
                let _ = self.event_tx.send(ev.clone());
                emitted.push(ev);
            }

            Command::ConfigureBudget { account } => {
                authorize_operation(actor, member.as_ref(), Operation::ApproveProjectWide, true)?;
                let mut acc = account.clone();
                acc.project_id = project.id.clone();
                acc.updated_at = now;
                self.store.upsert_budget_account(&acc)?;
                project.state_revision += 1;
                self.store.update_project(&project, &config)?;
                let mut ev_p = BTreeMap::new();
                ev_p.insert("account_id".into(), serde_json::json!(acc.id.as_str()));
                ev_p.insert("limit".into(), serde_json::json!(acc.limit_amount));
                let ev = self.store.append_event(
                    &project.id,
                    acc.id.as_str(),
                    actor.clone(),
                    "budget.configured",
                    now,
                    ev_p,
                )?;
                let _ = self.event_tx.send(ev.clone());
                emitted.push(ev);
            }

            Command::ProposeHypothesis { hypothesis } => {
                authorize_operation(actor, member.as_ref(), Operation::ProposeTask, true)?;
                let mut h = hypothesis.clone();
                h.project_id = project.id.clone();
                self.store.upsert_hypothesis(&h)?;
                project.state_revision += 1;
                self.store.update_project(&project, &config)?;
                let ev = self.store.append_event(
                    &project.id,
                    h.id.as_str(),
                    actor.clone(),
                    "hypothesis.proposed",
                    now,
                    BTreeMap::new(),
                )?;
                let _ = self.event_tx.send(ev.clone());
                emitted.push(ev);
            }

            Command::ProposeProtocol { protocol } => {
                authorize_operation(actor, member.as_ref(), Operation::ProposeTask, true)?;
                let mut p = protocol.clone();
                p.project_id = project.id.clone();
                p.frozen = false; // Proposal can never self-freeze!
                self.store.upsert_protocol(&p)?;
                project.state_revision += 1;
                self.store.update_project(&project, &config)?;
                let ev = self.store.append_event(
                    &project.id,
                    p.id.as_str(),
                    actor.clone(),
                    "protocol.proposed",
                    now,
                    BTreeMap::new(),
                )?;
                let _ = self.event_tx.send(ev.clone());
                emitted.push(ev);
            }

            Command::FreezeProtocol { protocol_id } => {
                authorize_operation(actor, member.as_ref(), Operation::ApproveProjectWide, true)?;
                let mut protos = self.store.list_protocols(&project.id)?;
                let proto = protos
                    .iter_mut()
                    .find(|p| &p.id == protocol_id)
                    .ok_or_else(|| DomainError::NotFound(format!("protocol {protocol_id}")))?;
                let hash = freeze_protocol(proto, MemberId::from_raw(&actor.id), now)?;
                self.store.upsert_protocol(proto)?;
                project.state_revision += 1;
                self.store.update_project(&project, &config)?;
                let mut ev_p = BTreeMap::new();
                ev_p.insert("protocol_hash".into(), serde_json::json!(hash.as_str()));
                let ev = self.store.append_event(
                    &project.id,
                    protocol_id.as_str(),
                    actor.clone(),
                    "protocol.frozen",
                    now,
                    ev_p,
                )?;
                let _ = self.event_tx.send(ev.clone());
                emitted.push(ev);
            }

            Command::ProposeClaim { claim } => {
                authorize_operation(actor, member.as_ref(), Operation::ProposeTask, true)?;
                let mut c = claim.clone();
                c.project_id = project.id.clone();
                c.status = ClaimStatus::Candidate; // Proposals always start as Candidate (INV-09)
                self.store.upsert_claim(&c)?;
                project.state_revision += 1;
                self.store.update_project(&project, &config)?;
                let ev = self.store.append_event(
                    &project.id,
                    c.id.as_str(),
                    actor.clone(),
                    "claim.proposed",
                    now,
                    BTreeMap::new(),
                )?;
                let _ = self.event_tx.send(ev.clone());
                emitted.push(ev);
            }

            Command::PromoteClaim {
                claim_id,
                new_status,
                rationale,
            } => {
                authorize_operation(actor, member.as_ref(), Operation::PromoteClaim, true)?;
                let mut claims = self.store.list_claims(&project.id)?;
                let claim = claims
                    .iter_mut()
                    .find(|c| &c.id == claim_id)
                    .ok_or_else(|| DomainError::NotFound(format!("claim {claim_id}")))?;

                let mut known_hashes = HashMap::new();
                for link in &claim.evidence_links {
                    if let Ok(art) = self.store.get_artifact_manifest(&link.artifact_id) {
                        known_hashes.insert(art.id, art.sha256);
                    }
                }
                validate_claim_promotion(claim, *new_status, &known_hashes, rationale)?;
                claim.status = *new_status;
                claim.revision += 1;
                claim.review_state = ReviewStatus::Reviewed;
                claim.reviewed_by = Some(MemberId::from_raw(&actor.id));
                claim.review_rationale = Some(rationale.clone());
                self.store.upsert_claim(claim)?;

                project.state_revision += 1;
                self.store.update_project(&project, &config)?;
                let ev = self.store.append_event(
                    &project.id,
                    claim_id.as_str(),
                    actor.clone(),
                    "claim.promoted",
                    now,
                    BTreeMap::new(),
                )?;
                let _ = self.event_tx.send(ev.clone());
                emitted.push(ev);
            }

            Command::InviteMember { member: new_member } => {
                authorize_operation(
                    actor,
                    member.as_ref(),
                    Operation::InviteOrRevokeMember,
                    true,
                )?;
                let mut m = new_member.clone();
                m.project_id = project.id.clone();
                self.store.upsert_member(&m)?;
                project.state_revision += 1;
                self.store.update_project(&project, &config)?;
                let ev = self.store.append_event(
                    &project.id,
                    m.id.as_str(),
                    actor.clone(),
                    "member.invited",
                    now,
                    BTreeMap::new(),
                )?;
                let _ = self.event_tx.send(ev.clone());
                emitted.push(ev);
            }

            Command::RevokeMember { member_id, reason } => {
                authorize_operation(
                    actor,
                    member.as_ref(),
                    Operation::InviteOrRevokeMember,
                    true,
                )?;
                let mut target = self
                    .store
                    .get_member(&project.id, member_id)?
                    .ok_or_else(|| DomainError::NotFound(format!("member {member_id}")))?;
                target.status = MemberStatus::Revoked;
                self.store.upsert_member(&target)?;
                self.store
                    .revoke_tokens_for_actor(&project.id, member_id.as_str())?;
                project.state_revision += 1;
                self.store.update_project(&project, &config)?;
                let mut ev_p = BTreeMap::new();
                ev_p.insert("reason".into(), serde_json::json!(reason));
                let ev = self.store.append_event(
                    &project.id,
                    member_id.as_str(),
                    actor.clone(),
                    "member.revoked",
                    now,
                    ev_p,
                )?;
                let _ = self.event_tx.send(ev.clone());
                emitted.push(ev);
            }

            Command::UpdateAcceptedCommit {
                new_commit,
                new_spec_hash,
                new_policy_hash,
            } => {
                authorize_operation(actor, member.as_ref(), Operation::MergeCommonBranch, true)?;
                let old_commit = project.accepted_commit.clone();
                let tasks = self.store.list_tasks(&project.id)?;
                let impacted = GitRepo::compute_spec_change_impact(&old_commit, new_commit, &tasks);

                project.accepted_commit = new_commit.clone();
                if let Some(ph) = new_policy_hash {
                    project.policy_hash = ph.clone();
                }
                project.state_revision += 1;
                self.store.update_project(&project, &config)?;

                let mut ev_p = BTreeMap::new();
                ev_p.insert("old_commit".into(), serde_json::json!(old_commit));
                ev_p.insert("new_commit".into(), serde_json::json!(new_commit));
                ev_p.insert("new_spec_hash".into(), serde_json::json!(new_spec_hash));
                ev_p.insert("impacted_tasks".into(), serde_json::json!(impacted.len()));
                let ev = self.store.append_event(
                    &project.id,
                    new_commit,
                    actor.clone(),
                    "git.accepted_commit_updated",
                    now,
                    ev_p,
                )?;
                let _ = self.event_tx.send(ev.clone());
                emitted.push(ev);
                data.insert("impacted_count".into(), serde_json::json!(impacted.len()));
            }

            Command::ProposeSleepPlan { plan } => {
                let is_owner = actor.id == plan.owner_member_id.as_str();
                authorize_operation(actor, member.as_ref(), Operation::StartSleep, is_owner)?;
                let tasks = self.store.list_tasks(&project.id)?;
                let workers = self.store.list_workers(&project.id)?;
                let accounts = self.store.list_budget_accounts(&project.id)?;
                validate_sleep_plan(plan, &project, &config, &tasks, &workers, &accounts, now)?;
                let hash = sleep_plan_hash(plan)?;
                self.store.insert_sleep_plan(plan, &hash, now)?;
                project.state_revision += 1;
                self.store.update_project(&project, &config)?;
                let mut ev_p = BTreeMap::new();
                ev_p.insert("plan_id".into(), serde_json::json!(plan.id.as_str()));
                ev_p.insert("plan_hash".into(), serde_json::json!(hash.as_str()));
                let ev = self.store.append_event(
                    &project.id,
                    plan.id.as_str(),
                    actor.clone(),
                    "sleep.plan_proposed",
                    now,
                    ev_p,
                )?;
                let _ = self.event_tx.send(ev.clone());
                emitted.push(ev);
                data.insert("plan_id".into(), serde_json::json!(plan.id.as_str()));
                data.insert("plan_hash".into(), serde_json::json!(hash.as_str()));
            }

            Command::StartSleep {
                plan_id,
                expected_plan_hash,
            } => {
                let plan = self.store.get_sleep_plan(plan_id)?;
                let is_owner = actor.id == plan.owner_member_id.as_str();
                authorize_operation(actor, member.as_ref(), Operation::StartSleep, is_owner)?;

                let actual_hash = sleep_plan_hash(&plan)?;
                if &actual_hash != expected_plan_hash {
                    return Err(DomainError::ApprovalRequired(
                        "sleep plan hash mismatch; preview exact plan before arming (INV-12)"
                            .into(),
                    ));
                }

                let tasks = self.store.list_tasks(&project.id)?;
                let workers = self.store.list_workers(&project.id)?;
                let accounts = self.store.list_budget_accounts(&project.id)?;
                validate_sleep_plan(&plan, &project, &config, &tasks, &workers, &accounts, now)?;

                let approval = Approval {
                    id: ApprovalId::new(),
                    project_id: project.id.clone(),
                    actor_member_id: MemberId::from_raw(&actor.id),
                    action: ApprovalAction::EnableSleep,
                    target_id: plan.id.0.clone(),
                    target_revision: 1,
                    payload_hash: actual_hash.clone(),
                    scope: plan.allowed_effects.clone(),
                    status: ApprovalStatus::Active,
                    rationale: Some("Exact human approval for bounded Sleep Mode".into()),
                    created_at: now,
                    expires_at: plan.expires_at_utc,
                };
                self.store.insert_approval(&approval)?;

                let session = SleepSession {
                    id: SleepSessionId::new(),
                    project_id: project.id.clone(),
                    plan_id: plan.id.clone(),
                    owner_member_id: plan.owner_member_id.clone(),
                    plan_hash: actual_hash,
                    approval_id: Some(approval.id.clone()),
                    state: SleepState::Running,
                    attempts_dispatched: 0,
                    expires_at_utc: plan.expires_at_utc,
                    started_at: Some(now),
                    ended_at: None,
                    stop_reason: None,
                };
                self.store.upsert_sleep_session(&session, now)?;

                project.state_revision += 1;
                self.store.update_project(&project, &config)?;
                let mut ev_p = BTreeMap::new();
                ev_p.insert("session_id".into(), serde_json::json!(session.id.as_str()));
                ev_p.insert(
                    "expires_at".into(),
                    serde_json::json!(session.expires_at_utc),
                );
                let ev = self.store.append_event(
                    &project.id,
                    session.id.as_str(),
                    actor.clone(),
                    "sleep.started",
                    now,
                    ev_p,
                )?;
                let _ = self.event_tx.send(ev.clone());
                emitted.push(ev);
                data.insert("session_id".into(), serde_json::json!(session.id.as_str()));
            }

            Command::Stop { scope, reason } => {
                // Emergency stop works deterministically without any LLM (§13.3, INV-10)!
                match scope {
                    StopScope::Project => {
                        authorize_operation(
                            actor,
                            member.as_ref(),
                            Operation::StopProjectEmergency,
                            true,
                        )?;
                        project.dispatch_stopped = true;
                        project.stop_reason = Some(reason.clone());
                        project.coordinator_epoch += 1;
                        let revoked = self.store.revoke_active_leases(&project.id, None)?;
                        for mut sess in self.store.list_sleep_sessions(&project.id)? {
                            if matches!(
                                sess.state,
                                SleepState::Running | SleepState::Armed | SleepState::Paused
                            ) {
                                sess.state = SleepState::Stopped;
                                sess.ended_at = Some(now);
                                sess.stop_reason = Some(reason.clone());
                                self.store.upsert_sleep_session(&sess, now)?;
                            }
                        }
                        data.insert("revoked_leases".into(), serde_json::json!(revoked.len()));
                    }
                    StopScope::Task(tid) => {
                        let mut task = self.store.get_task(tid)?;
                        let is_owner = actor.id == task.owner_member_id.as_str();
                        authorize_operation(
                            actor,
                            member.as_ref(),
                            Operation::StopOwnScope,
                            is_owner,
                        )?;
                        let revoked = self.store.revoke_active_leases(&project.id, Some(tid))?;
                        if !task.state.is_terminal() {
                            let next = if task.state == TaskState::Running {
                                TaskState::Cancelling
                            } else {
                                TaskState::Cancelled
                            };
                            let rev = task.revision;
                            transition_task(&mut task, rev, next, now)?;
                            self.store.upsert_task(&task)?;
                        }
                        data.insert("revoked_leases".into(), serde_json::json!(revoked.len()));
                    }
                    StopScope::Session(sid) => {
                        let mut sessions = self.store.list_sleep_sessions(&project.id)?;
                        let sess = sessions
                            .iter_mut()
                            .find(|s| &s.id == sid)
                            .ok_or_else(|| DomainError::NotFound(format!("sleep session {sid}")))?;
                        let is_owner = actor.id == sess.owner_member_id.as_str();
                        authorize_operation(
                            actor,
                            member.as_ref(),
                            Operation::StopOwnScope,
                            is_owner,
                        )?;
                        sess.state = SleepState::Stopped;
                        sess.ended_at = Some(now);
                        sess.stop_reason = Some(reason.clone());
                        self.store.upsert_sleep_session(sess, now)?;
                        let revoked = self.store.revoke_active_leases(&project.id, None)?;
                        data.insert("revoked_leases".into(), serde_json::json!(revoked.len()));
                    }
                }
                project.state_revision += 1;
                self.store.update_project(&project, &config)?;
                let mut ev_p = BTreeMap::new();
                ev_p.insert("scope".into(), serde_json::json!(format!("{scope:?}")));
                ev_p.insert("reason".into(), serde_json::json!(reason));
                let ev = self.store.append_event(
                    &project.id,
                    "emergency-stop",
                    actor.clone(),
                    "safety.stop_executed",
                    now,
                    ev_p,
                )?;
                let _ = self.event_tx.send(ev.clone());
                emitted.push(ev);
            }

            Command::ResumeDispatch { rationale } => {
                authorize_operation(
                    actor,
                    member.as_ref(),
                    Operation::StopProjectEmergency,
                    true,
                )?;
                project.dispatch_stopped = false;
                project.stop_reason = None;
                project.state_revision += 1;
                self.store.update_project(&project, &config)?;
                let mut ev_p = BTreeMap::new();
                ev_p.insert("rationale".into(), serde_json::json!(rationale));
                let ev = self.store.append_event(
                    &project.id,
                    "resume",
                    actor.clone(),
                    "safety.dispatch_resumed",
                    now,
                    ev_p,
                )?;
                let _ = self.event_tx.send(ev.clone());
                emitted.push(ev);
            }

            Command::RegisterWorker { offer } => {
                let is_owner = actor.id == offer.owner_member_id.as_str();
                authorize_operation(
                    actor,
                    member.as_ref(),
                    Operation::AuthorizeOwnResource,
                    is_owner,
                )?;
                let mut w = offer.clone();
                w.project_id = project.id.clone();
                w.last_heartbeat = now;
                self.store.upsert_worker(&w)?;
                project.state_revision += 1;
                self.store.update_project(&project, &config)?;
                let ev = self.store.append_event(
                    &project.id,
                    w.worker_id.as_str(),
                    actor.clone(),
                    "worker.registered",
                    now,
                    BTreeMap::new(),
                )?;
                let _ = self.event_tx.send(ev.clone());
                emitted.push(ev);
                data.insert("worker_id".into(), serde_json::json!(w.worker_id.as_str()));
            }

            Command::RevokeWorker { worker_id } => {
                let mut workers = self.store.list_workers(&project.id)?;
                let w = workers
                    .iter_mut()
                    .find(|x| &x.worker_id == worker_id)
                    .ok_or_else(|| DomainError::NotFound(format!("worker {worker_id}")))?;
                let is_owner = actor.id == w.owner_member_id.as_str();
                authorize_operation(
                    actor,
                    member.as_ref(),
                    Operation::AuthorizeOwnResource,
                    is_owner,
                )?;
                w.state = WorkerState::Revoked;
                self.store.upsert_worker(w)?;
                self.store
                    .revoke_tokens_for_actor(&project.id, worker_id.as_str())?;
                project.state_revision += 1;
                self.store.update_project(&project, &config)?;
                let ev = self.store.append_event(
                    &project.id,
                    worker_id.as_str(),
                    actor.clone(),
                    "worker.revoked",
                    now,
                    BTreeMap::new(),
                )?;
                let _ = self.event_tx.send(ev.clone());
                emitted.push(ev);
            }

            Command::AcquireLease {
                worker_id,
                task_id,
                lease_duration_secs,
            } => {
                authorize_operation(
                    actor,
                    member.as_ref(),
                    Operation::ExecuteScopedWorkerTask,
                    false,
                )?;
                if project.dispatch_stopped {
                    return Err(DomainError::DispatchStopped(
                        "dispatch halted by emergency stop (INV-10)".into(),
                    ));
                }

                let workers = self.store.list_workers(&project.id)?;
                let worker = workers
                    .iter()
                    .find(|w| &w.worker_id == worker_id && w.state == WorkerState::Online)
                    .ok_or_else(|| DomainError::NotFound(format!("online worker {worker_id}")))?;

                let tasks = self.store.list_tasks(&project.id)?;
                let packets = self.store.list_review_packets(&project.id)?;
                let task_map: HashMap<&TaskId, &Task> = tasks.iter().map(|t| (&t.id, t)).collect();

                // Check active Sleep session if any
                let active_sleep = self
                    .store
                    .list_sleep_sessions(&project.id)?
                    .into_iter()
                    .find(|s| s.state == SleepState::Running);
                let unattended = active_sleep.is_some();

                let candidate = tasks
                    .iter()
                    .find(|t| {
                        if let Some(wanted) = task_id {
                            if &t.id != wanted {
                                return false;
                            }
                        }
                        if t.state != TaskState::Ready {
                            return false;
                        }
                        // All dependencies must be Accepted!
                        let deps_ok = t.depends_on.iter().all(|dep_id| {
                            task_map
                                .get(dep_id)
                                .map(|d| d.state == TaskState::Accepted)
                                .unwrap_or(false)
                        });
                        if !deps_ok {
                            return false;
                        }
                        // Worker compatibility filter (§12.2)
                        worker.allowed_task_kinds.contains(&t.kind)
                            && t.allowed_data_classes
                                .iter()
                                .all(|dc| worker.allowed_data_classes.contains(dc))
                            && worker.cpu_cores >= t.resources.cpu_cores
                            && worker.ram_bytes >= t.resources.ram_bytes
                            && worker.gpus >= t.resources.gpu_count
                    })
                    .cloned()
                    .ok_or_else(|| {
                        DomainError::NotFound("no compatible ready task available".into())
                    })?;

                // Enforce cognitive debt backpressure (FR-08, §9.1)
                enforce_review_backpressure(&candidate, &packets, &config.policy)?;

                // Enforce exact approval validity if approval_required (INV-12)
                if candidate.approval_required {
                    let expected_hash = task_approval_payload_hash(&candidate)?;
                    let approvals = self
                        .store
                        .find_approvals_for_target(&project.id, candidate.id.as_str())?;
                    let valid = approvals.iter().any(|a| {
                        verify_approval(
                            a,
                            ApprovalAction::ExecuteTask,
                            candidate.id.as_str(),
                            candidate.revision,
                            &expected_hash,
                            now,
                        )
                        .is_ok()
                    });
                    if !valid {
                        return Err(DomainError::ApprovalRequired(format!(
                            "task {} (rev {}) lacks valid non-expired approval matching current payload hash (INV-12)",
                            candidate.alias, candidate.revision
                        )));
                    }
                }

                // Collect budget reservations across configured project accounts
                let accounts = self.store.list_budget_accounts(&project.id)?;
                let mut budget_requests = Vec::new();
                for acc in &accounts {
                    let req_amt = match acc.dimension {
                        BudgetDimension::ApiCostUsdMicros => {
                            candidate.budget_ceiling.api_cost_usd_micros.map(|u| u.0)
                        }
                        BudgetDimension::CpuSeconds => candidate.budget_ceiling.cpu_seconds,
                        BudgetDimension::GpuSeconds => candidate.budget_ceiling.gpu_seconds,
                        BudgetDimension::WallSeconds => Some(candidate.resources.wall_seconds),
                        _ => None,
                    };
                    if let Some(amt) = req_amt {
                        if amt > 0 {
                            budget_requests.push((acc.id.clone(), acc.dimension, amt));
                        }
                    }
                }

                let res = self
                    .store
                    .reserve_and_issue_lease(LeaseReservationRequest {
                        project_id: project.id.clone(),
                        task_id: candidate.id.clone(),
                        expected_task_revision: candidate.revision,
                        worker_id: worker_id.clone(),
                        adapter_id: None,
                        scope_hash: task_approval_payload_hash(&candidate)?,
                        lease_duration_secs: (*lease_duration_secs).clamp(15, 3600),
                        budget_requests,
                        unattended,
                        now,
                    })?;

                let _ = self.event_tx.send(res.event.clone());
                emitted.push(res.event);
                data.insert(
                    "attempt_id".into(),
                    serde_json::json!(res.attempt.id.as_str()),
                );
                data.insert("lease_id".into(), serde_json::json!(res.lease.id.as_str()));
                data.insert(
                    "fence_token".into(),
                    serde_json::json!(res.lease.fence_token),
                );
                data.insert("task_id".into(), serde_json::json!(candidate.id.as_str()));
            }

            Command::Heartbeat {
                attempt_id,
                lease_id,
                fence_token,
                progress_message,
                extend_secs,
            } => {
                authorize_operation(
                    actor,
                    member.as_ref(),
                    Operation::ExecuteScopedWorkerTask,
                    false,
                )?;
                let lease = self.store.get_lease(lease_id)?;
                if lease.state != LeaseState::Active || lease.deadline_utc <= now {
                    return Err(DomainError::LeaseExpired(format!(
                        "lease {} is no longer active",
                        lease_id
                    )));
                }
                if lease.fence_token != *fence_token {
                    return Err(DomainError::LeaseExpired(
                        "stale fence token on heartbeat".into(),
                    ));
                }
                let mut attempt = self.store.get_attempt(attempt_id)?;
                if attempt.status == AttemptStatus::Reserved {
                    attempt.status = AttemptStatus::Running;
                    attempt.started_at = Some(now);
                    self.store.update_attempt(&attempt)?;
                    let mut task = self.store.get_task(&attempt.task_id)?;
                    if task.state == TaskState::Reserved {
                        let rev = task.revision;
                        transition_task(&mut task, rev, TaskState::Running, now)?;
                        self.store.upsert_task(&task)?;
                    }
                }
                if let Some(ext) = extend_secs {
                    let new_dl = now + chrono::Duration::seconds((*ext).clamp(15, 300));
                    self.store
                        .renew_lease_deadline(lease_id, *fence_token, new_dl)?;
                }
                let mut ev_p = BTreeMap::new();
                ev_p.insert("attempt_id".into(), serde_json::json!(attempt_id.as_str()));
                ev_p.insert("message".into(), serde_json::json!(progress_message));
                let ev = self.store.append_event(
                    &project.id,
                    attempt.task_id.as_str(),
                    actor.clone(),
                    "attempt.progress",
                    now,
                    ev_p,
                )?;
                let _ = self.event_tx.send(ev.clone());
                emitted.push(ev);
            }

            Command::CompleteAttempt {
                attempt_id,
                fence_token,
                succeeded,
                termination_confirmed,
                terminal_reason,
                observed_usage,
                review_packet_draft,
                artifacts,
            } => {
                authorize_operation(
                    actor,
                    member.as_ref(),
                    Operation::ExecuteScopedWorkerTask,
                    false,
                )?;
                let mut attempt = self.store.get_attempt(attempt_id)?;
                self.store.reconcile_attempt_usage(ReconcileUsageRequest {
                    project_id: project.id.clone(),
                    attempt_id: attempt_id.clone(),
                    fence_token: *fence_token,
                    idempotency_key: env.idempotency_key.clone(),
                    observed_usage: observed_usage.clone(),
                    termination_confirmed: *termination_confirmed,
                    now,
                })?;

                attempt.status = if !termination_confirmed {
                    AttemptStatus::TerminationUnknown
                } else if *succeeded {
                    AttemptStatus::Completed
                } else {
                    AttemptStatus::Failed
                };
                attempt.ended_at = Some(now);
                attempt.terminal_reason = terminal_reason.clone();
                self.store.update_attempt(&attempt)?;

                let mut task = self.store.get_task(&attempt.task_id)?;
                if task.state == TaskState::Reserved {
                    let r = task.revision;
                    transition_task(&mut task, r, TaskState::Running, now)?;
                }
                let next_task_state = if !termination_confirmed {
                    if task.state == TaskState::Running {
                        let r = task.revision;
                        transition_task(&mut task, r, TaskState::Cancelling, now)?;
                    }
                    TaskState::TerminationUnknown
                } else if *succeeded {
                    TaskState::AwaitingReview
                } else {
                    TaskState::Failed
                };
                if task.state != next_task_state && !task.state.is_terminal() {
                    let r = task.revision;
                    transition_task(&mut task, r, next_task_state, now)?;
                    self.store.upsert_task(&task)?;
                }

                if let Some(pkt) = review_packet_draft {
                    self.store.upsert_review_packet(pkt)?;
                    data.insert(
                        "review_packet_id".into(),
                        serde_json::json!(pkt.id.as_str()),
                    );
                }

                project.state_revision += 1;
                self.store.update_project(&project, &config)?;
                let mut ev_p = BTreeMap::new();
                ev_p.insert("attempt_id".into(), serde_json::json!(attempt.id.as_str()));
                ev_p.insert("succeeded".into(), serde_json::json!(succeeded));
                ev_p.insert("artifacts".into(), serde_json::json!(artifacts));
                let ev = self.store.append_event(
                    &project.id,
                    task.id.as_str(),
                    actor.clone(),
                    "attempt.completed",
                    now,
                    ev_p,
                )?;
                let _ = self.event_tx.send(ev.clone());
                emitted.push(ev);
            }
        }

        Ok(CommandResponse::success(
            project.state_revision,
            "ok",
            data,
            emitted,
        ))
    }

    /// Generates a deterministic Morning Digest for a Sleep Mode session (§13.4, R2-051).
    pub fn build_morning_digest(
        &self,
        project_id: &ProjectId,
        session_id: &SleepSessionId,
    ) -> Result<MorningDigest, DomainError> {
        let sessions = self.store.list_sleep_sessions(project_id)?;
        let session = sessions
            .into_iter()
            .find(|s| &s.id == session_id)
            .ok_or_else(|| DomainError::NotFound(format!("sleep session {session_id}")))?;
        let plan = self.store.get_sleep_plan(&session.plan_id)?;
        let tasks = self.store.list_tasks(project_id)?;
        let packets = self.store.list_review_packets(project_id)?;
        let accounts = self.store.list_budget_accounts(project_id)?;

        let mut completed = Vec::new();
        let mut failed = Vec::new();
        let mut blocked = Vec::new();
        let mut cancelled = Vec::new();
        let mut unknown = Vec::new();

        for grant in &plan.tasks {
            if let Some(t) = tasks.iter().find(|x| x.id == grant.task_id) {
                match t.state {
                    TaskState::Accepted | TaskState::AwaitingReview => completed.push(t.id.clone()),
                    TaskState::Failed => failed.push(t.id.clone()),
                    TaskState::Blocked => blocked.push(t.id.clone()),
                    TaskState::Cancelled | TaskState::Cancelling => cancelled.push(t.id.clone()),
                    TaskState::TerminationUnknown => unknown.push(t.id.clone()),
                    _ => {}
                }
            }
        }

        let spent = accounts
            .iter()
            .filter(|a| a.dimension == BudgetDimension::ApiCostUsdMicros)
            .map(|a| a.committed_actual)
            .sum::<u64>();
        let has_unknown_costs = accounts
            .iter()
            .any(|a| a.unreconciled_hold > 0 || a.quality == ObservationQuality::Unknown);
        let pending_reviews = packets
            .into_iter()
            .filter(|p| p.state == ReviewState::Pending)
            .map(|p| p.id)
            .collect();

        let mut notes = vec![format!(
            "Sleep session {} ended in state {:?}.",
            session.id, session.state
        )];
        if let Some(reason) = &session.stop_reason {
            notes.push(format!("Stop reason: {reason}"));
        }
        if !unknown.is_empty() {
            notes.push("WARNING: One or more remote tasks have unconfirmed termination; reconcile before resuming.".into());
        }

        Ok(MorningDigest {
            session_id: session.id,
            plan_id: session.plan_id,
            final_state: session.state,
            completed_tasks: completed,
            failed_tasks: failed,
            blocked_tasks: blocked,
            cancelled_tasks: cancelled,
            unknown_termination_tasks: unknown,
            spent_usd_micros: UsdMicros(spent),
            has_unknown_costs,
            pending_review_packets: pending_reviews,
            summary_notes: notes,
            generated_at: self.clock.now_utc(),
        })
    }
}
