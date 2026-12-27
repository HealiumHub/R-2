import { randomBytes } from 'node:crypto';
import { EventEmitter } from 'node:events';
import {
  type Actor,
  type ActorKind,
  Actors,
  type Approval,
  type BudgetDimension,
  canonicalSha256,
  type Clock,
  DomainError,
  isTerminalTaskState,
  type Member,
  type MorningDigest,
  newId,
  type Project,
  type ProjectConfig,
  type R2Event,
  sha256Bytes,
  type SleepSession,
  SystemClock,
  type Task,
  transitionTask,
  validateProjectConfig,
  validateTaskDag,
} from '@r2/core';
import { GitRepo } from '@r2/git';
import {
  authorizeOperation,
  enforceReviewBackpressure,
  SecretScanner,
  sleepPlanHash,
  taskApprovalPayloadHash,
  validateSleepPlan,
  verifyApproval,
} from '@r2/policy';
import {
  type CommandEnvelope,
  type CommandResponse,
  errResponse,
  okResponse,
  type ProjectSnapshot,
  PROTOCOL_VERSION,
} from '@r2/protocol';
import { freezeProtocol, validateClaimPromotion } from '@r2/science';
import { type ArtifactCas, type Store } from '@r2/store';

export class Coordinator {
  public readonly events = new EventEmitter();
  public readonly scanner = new SecretScanner();

  constructor(
    public readonly store: Store,
    public readonly cas: ArtifactCas,
    public readonly clock: Clock = new SystemClock(),
  ) {}

  private emitEvent(ev: R2Event): void {
    this.events.emit('event', ev);
  }

  /** Startup crash recovery (§13.3, §18.4): revokes stale leases and halts Sleep sessions (never auto-resumes). */
  reconcileOnStartup(): number {
    const now = this.clock.nowIso();
    let reconciled = 0;
    for (const proj of this.store.listProjects()) {
      const { config } = this.store.getProject(proj.id);
      proj.coordinator_epoch += 1;
      proj.state_revision += 1;
      const revoked = this.store.revokeActiveLeases(proj.id);
      reconciled += revoked.length;
      for (const sess of this.store.listSleepSessions(proj.id)) {
        if (sess.state === 'running' || sess.state === 'armed' || sess.state === 'paused') {
          sess.state = revoked.length === 0 ? 'stopped' : 'termination_unknown';
          sess.ended_at = now;
          sess.stop_reason = 'halted on coordinator restart; explicit human reauthorization required';
          this.store.upsertSleepSession(sess, now);
        }
      }
      this.store.updateProject(proj, config);
      const ev = this.store.appendEvent(proj.id, 'startup', Actors.coordinator(), 'coordinator.recovered', now, {
        coordinator_epoch: proj.coordinator_epoch,
        revoked_leases: revoked.length,
      });
      this.emitEvent(ev);
    }
    return reconciled;
  }

  registerProject(project: Project, config: ProjectConfig, leadMember: Member): R2Event {
    validateProjectConfig(config);
    this.store.insertProject(project, config);
    this.store.upsertMember(leadMember);
    const ev = this.store.appendEvent(
      project.id,
      project.id,
      Actors.human(leadMember.id),
      'project.initialized',
      this.clock.nowIso(),
      { name: project.name, accepted_commit: project.accepted_commit },
    );
    this.emitEvent(ev);
    return ev;
  }

  issueAuthToken(
    projectId: string,
    actorKind: ActorKind,
    actorId: string,
    scopes: string[],
    ttlHours = 72,
  ): string {
    const rawToken = `r2tok_${randomBytes(32).toString('hex')}`;
    const now = this.clock.nowUtc();
    this.store.insertAuthToken({
      token_sha256: sha256Bytes(rawToken),
      project_id: projectId,
      actor_kind: actorKind,
      actor_id: actorId,
      scopes,
      revoked: false,
      created_at: now.toISOString(),
      expires_at: new Date(now.getTime() + ttlHours * 3600_000).toISOString(),
    });
    return rawToken;
  }

  getSnapshot(projectId: string): ProjectSnapshot {
    const { project, config } = this.store.getProject(projectId);
    return {
      protocol_version: PROTOCOL_VERSION,
      project,
      config,
      members: this.store.listMembers(projectId),
      tasks: this.store.listTasks(projectId),
      workers: this.store.listWorkers(projectId),
      budget_accounts: this.store.listBudgetAccounts(projectId),
      review_packets: this.store.listReviewPackets(projectId),
      sleep_sessions: this.store.listSleepSessions(projectId),
      hypotheses: this.store.listHypotheses(projectId),
      protocols: this.store.listProtocols(projectId),
      experiment_runs: this.store.listExperimentRuns(projectId),
      claims: this.store.listClaims(projectId),
      papers: this.store.listPapers(projectId),
      event_cursor: this.store.latestEventSequence(projectId),
    };
  }

  handleCommand(actor: Actor, env: CommandEnvelope): CommandResponse {
    if (env.schema_version !== PROTOCOL_VERSION) {
      return errResponse(new DomainError('unsupported_schema', `unsupported schema ${env.schema_version}`), 0);
    }
    let currentRev = 0;
    try {
      currentRev = this.store.getProject(env.project_id).project.state_revision;
    } catch {
      // handled below
    }

    const reqHash = canonicalSha256(env);
    if (env.idempotency_key) {
      const receipt = this.store.getCommandReceipt(env.project_id, actor.id, env.idempotency_key);
      if (receipt) {
        if (receipt.request_hash !== reqHash) {
          return errResponse(
            new DomainError('conflict', 'idempotency_key reused with different payload'),
            currentRev,
          );
        }
        return JSON.parse(receipt.response_json) as CommandResponse;
      }
    }

    let resp: CommandResponse;
    try {
      resp = this.executeInner(actor, env);
    } catch (err) {
      resp = errResponse(err, currentRev);
    }

    if (env.idempotency_key) {
      try {
        this.store.saveCommandReceipt(
          env.project_id,
          actor.id,
          env.idempotency_key,
          reqHash,
          JSON.stringify(resp),
          this.clock.nowIso(),
        );
      } catch {
        // ignore if project didn't exist
      }
    }
    return resp;
  }

  private executeInner(actor: Actor, env: CommandEnvelope): CommandResponse {
    const now = this.clock.nowIso();
    const { project, config } = this.store.getProject(env.project_id);
    if (env.expected_revision != null && env.expected_revision !== project.state_revision) {
      throw new DomainError(
        'stale_revision',
        `expected revision ${env.expected_revision}, actual ${project.state_revision}`,
      );
    }
    const member = actor.kind === 'human' ? this.store.getMember(project.id, actor.id) : null;
    const data: Record<string, unknown> = {};
    const emitted: R2Event[] = [];
    const cmd = env.command;

    switch (cmd.type) {
      case 'propose_task': {
        authorizeOperation(actor, member, 'propose_task', true);
        const t: Task = {
          ...cmd.task,
          project_id: project.id,
          state: cmd.task.approval_required ? 'awaiting_approval' : 'ready',
          updated_at: now,
        };
        const all = this.store.listTasks(project.id).filter((x) => x.id !== t.id);
        all.push(t);
        validateTaskDag(all);
        this.store.upsertTask(t);
        const payloadHash = taskApprovalPayloadHash(t);
        project.state_revision += 1;
        this.store.updateProject(project, config);
        const ev = this.store.appendEvent(project.id, t.id, actor, 'task.proposed', now, {
          task_id: t.id,
          alias: t.alias,
          approval_hash: payloadHash,
        });
        this.emitEvent(ev);
        emitted.push(ev);
        data.task_id = t.id;
        data.approval_payload_hash = payloadHash;
        break;
      }

      case 'approve_task': {
        let task = this.store.getTask(cmd.task_id);
        authorizeOperation(actor, member, 'approve_own_task', actor.id === task.owner_member_id);
        if (task.revision !== cmd.expected_task_revision) {
          throw new DomainError('stale_revision', `expected task rev ${cmd.expected_task_revision}, got ${task.revision}`);
        }
        const actualHash = taskApprovalPayloadHash(task);
        if (actualHash !== cmd.expected_payload_hash) {
          throw new DomainError('approval_required', 'task payload hash mismatch (INV-12)');
        }
        const expiresAt = new Date(Date.parse(now) + Math.max(60, cmd.expires_in_secs) * 1000).toISOString();
        const approval: Approval = {
          id: newId('apr'),
          project_id: project.id,
          actor_member_id: actor.id,
          action: 'execute_task',
          target_id: task.id,
          target_revision: task.revision,
          payload_hash: actualHash,
          scope: task.allowed_tools,
          status: 'active',
          rationale: cmd.rationale ?? null,
          created_at: now,
          expires_at: expiresAt,
        };
        this.store.insertApproval(approval);

        if (task.state === 'awaiting_approval' || task.state === 'draft') {
          task = transitionTask(task, cmd.expected_task_revision, 'ready', now);
          this.store.insertApproval({
            ...approval,
            id: newId('apr'),
            target_revision: task.revision,
            payload_hash: taskApprovalPayloadHash(task),
          });
          this.store.upsertTask(task);
        }
        project.state_revision += 1;
        this.store.updateProject(project, config);
        const ev = this.store.appendEvent(project.id, task.id, actor, 'task.approved', now, {
          task_id: task.id,
          approval_id: approval.id,
        });
        this.emitEvent(ev);
        emitted.push(ev);
        data.approval_id = approval.id;
        data.task_revision = task.revision;
        break;
      }

      case 'reject_task': {
        let task = this.store.getTask(cmd.task_id);
        authorizeOperation(actor, member, 'approve_own_task', actor.id === task.owner_member_id);
        task = transitionTask(task, cmd.expected_task_revision, 'rejected', now);
        this.store.upsertTask(task);
        project.state_revision += 1;
        this.store.updateProject(project, config);
        const ev = this.store.appendEvent(project.id, task.id, actor, 'task.rejected', now, {
          rationale: cmd.rationale ?? null,
        });
        this.emitEvent(ev);
        emitted.push(ev);
        break;
      }

      case 'review_packet_action': {
        const pkt = this.store.getReviewPacket(cmd.packet_id);
        authorizeOperation(actor, member, 'approve_own_task', actor.id === pkt.owner_member_id);
        if (pkt.revision !== cmd.expected_packet_revision) {
          throw new DomainError('stale_revision', `expected packet rev ${cmd.expected_packet_revision}, got ${pkt.revision}`);
        }
        pkt.state = cmd.decision;
        pkt.revision += 1;
        pkt.reviewed_at = now;
        pkt.reviewed_by = actor.id;
        pkt.review_rationale = cmd.rationale ?? null;
        this.store.upsertReviewPacket(pkt);

        try {
          let task = this.store.getTask(pkt.task_id);
          if (task.state === 'awaiting_review') {
            const next =
              cmd.decision === 'approved' || cmd.decision === 'acknowledged'
                ? 'accepted'
                : cmd.decision === 'rejected' || cmd.decision === 'changes_requested'
                  ? 'needs_revision'
                  : task.state;
            if (next !== task.state) {
              task = transitionTask(task, task.revision, next, now);
              this.store.upsertTask(task);
            }
          }
        } catch {
          // ignore if task missing
        }
        project.state_revision += 1;
        this.store.updateProject(project, config);
        const ev = this.store.appendEvent(project.id, pkt.task_id, actor, 'review.decided', now, {
          packet_id: pkt.id,
          decision: cmd.decision,
        });
        this.emitEvent(ev);
        emitted.push(ev);
        break;
      }

      case 'configure_budget': {
        authorizeOperation(actor, member, 'approve_project_wide', true);
        const acc = { ...cmd.account, project_id: project.id, updated_at: now };
        this.store.upsertBudgetAccount(acc);
        project.state_revision += 1;
        this.store.updateProject(project, config);
        const ev = this.store.appendEvent(project.id, acc.id, actor, 'budget.configured', now, {
          account_id: acc.id,
          limit: acc.limit_amount,
        });
        this.emitEvent(ev);
        emitted.push(ev);
        break;
      }

      case 'propose_hypothesis': {
        authorizeOperation(actor, member, 'propose_task', true);
        this.store.upsertHypothesis({ ...cmd.hypothesis, project_id: project.id });
        project.state_revision += 1;
        this.store.updateProject(project, config);
        const ev = this.store.appendEvent(project.id, cmd.hypothesis.id, actor, 'hypothesis.proposed', now, {});
        this.emitEvent(ev);
        emitted.push(ev);
        break;
      }

      case 'propose_protocol': {
        authorizeOperation(actor, member, 'propose_task', true);
        this.store.upsertProtocol({ ...cmd.protocol, project_id: project.id, frozen: false });
        project.state_revision += 1;
        this.store.updateProject(project, config);
        const ev = this.store.appendEvent(project.id, cmd.protocol.id, actor, 'protocol.proposed', now, {});
        this.emitEvent(ev);
        emitted.push(ev);
        break;
      }

      case 'freeze_protocol': {
        authorizeOperation(actor, member, 'approve_project_wide', true);
        const proto = this.store.listProtocols(project.id).find((p) => p.id === cmd.protocol_id);
        if (!proto) throw new DomainError('not_found', `protocol ${cmd.protocol_id}`);
        const frozen = freezeProtocol(proto, actor.id, now);
        this.store.upsertProtocol(frozen);
        project.state_revision += 1;
        this.store.updateProject(project, config);
        const ev = this.store.appendEvent(project.id, frozen.id, actor, 'protocol.frozen', now, {
          protocol_hash: frozen.canonical_hash,
        });
        this.emitEvent(ev);
        emitted.push(ev);
        break;
      }

      case 'propose_claim': {
        authorizeOperation(actor, member, 'propose_task', true);
        this.store.upsertClaim({ ...cmd.claim, project_id: project.id, status: 'candidate' });
        project.state_revision += 1;
        this.store.updateProject(project, config);
        const ev = this.store.appendEvent(project.id, cmd.claim.id, actor, 'claim.proposed', now, {});
        this.emitEvent(ev);
        emitted.push(ev);
        break;
      }

      case 'promote_claim': {
        authorizeOperation(actor, member, 'promote_claim', true);
        const claim = this.store.listClaims(project.id).find((c) => c.id === cmd.claim_id);
        if (!claim) throw new DomainError('not_found', `claim ${cmd.claim_id}`);
        const hashes = new Map<string, string>();
        for (const l of claim.evidence_links) {
          try {
            hashes.set(l.artifact_id, this.store.getArtifactManifest(l.artifact_id).sha256);
          } catch {
            // missing artifact flagged by validator
          }
        }
        validateClaimPromotion(claim, cmd.new_status, hashes, cmd.rationale);
        claim.status = cmd.new_status;
        claim.revision += 1;
        claim.review_state = 'reviewed';
        claim.reviewed_by = actor.id;
        claim.review_rationale = cmd.rationale;
        this.store.upsertClaim(claim);
        project.state_revision += 1;
        this.store.updateProject(project, config);
        const ev = this.store.appendEvent(project.id, claim.id, actor, 'claim.promoted', now, {});
        this.emitEvent(ev);
        emitted.push(ev);
        break;
      }

      case 'invite_member': {
        authorizeOperation(actor, member, 'invite_or_revoke_member', true);
        this.store.upsertMember({ ...cmd.member, project_id: project.id });
        project.state_revision += 1;
        this.store.updateProject(project, config);
        const ev = this.store.appendEvent(project.id, cmd.member.id, actor, 'member.invited', now, {});
        this.emitEvent(ev);
        emitted.push(ev);
        break;
      }

      case 'revoke_member': {
        authorizeOperation(actor, member, 'invite_or_revoke_member', true);
        const target = this.store.getMember(project.id, cmd.member_id);
        if (!target) throw new DomainError('not_found', `member ${cmd.member_id}`);
        target.status = 'revoked';
        this.store.upsertMember(target);
        this.store.revokeTokensForActor(project.id, cmd.member_id);
        project.state_revision += 1;
        this.store.updateProject(project, config);
        const ev = this.store.appendEvent(project.id, cmd.member_id, actor, 'member.revoked', now, {
          reason: cmd.reason,
        });
        this.emitEvent(ev);
        emitted.push(ev);
        break;
      }

      case 'update_accepted_commit': {
        authorizeOperation(actor, member, 'merge_common_branch', true);
        const oldCommit = project.accepted_commit;
        const impacted = GitRepo.computeSpecChangeImpact(oldCommit, cmd.new_commit, this.store.listTasks(project.id));
        project.accepted_commit = cmd.new_commit;
        if (cmd.new_policy_hash) project.policy_hash = cmd.new_policy_hash;
        project.state_revision += 1;
        this.store.updateProject(project, config);
        const ev = this.store.appendEvent(project.id, cmd.new_commit, actor, 'git.accepted_commit_updated', now, {
          old_commit: oldCommit,
          new_commit: cmd.new_commit,
          impacted_tasks: impacted.length,
        });
        this.emitEvent(ev);
        emitted.push(ev);
        data.impacted_count = impacted.length;
        break;
      }

      case 'propose_sleep_plan': {
        authorizeOperation(actor, member, 'start_sleep', actor.id === cmd.plan.owner_member_id);
        validateSleepPlan(
          cmd.plan,
          project,
          config,
          this.store.listTasks(project.id),
          this.store.listWorkers(project.id),
          this.store.listBudgetAccounts(project.id),
          now,
        );
        const hash = sleepPlanHash(cmd.plan);
        this.store.insertSleepPlan(cmd.plan, hash, now);
        project.state_revision += 1;
        this.store.updateProject(project, config);
        const ev = this.store.appendEvent(project.id, cmd.plan.id, actor, 'sleep.plan_proposed', now, {
          plan_id: cmd.plan.id,
          plan_hash: hash,
        });
        this.emitEvent(ev);
        emitted.push(ev);
        data.plan_id = cmd.plan.id;
        data.plan_hash = hash;
        break;
      }

      case 'start_sleep': {
        const plan = this.store.getSleepPlan(cmd.plan_id);
        authorizeOperation(actor, member, 'start_sleep', actor.id === plan.owner_member_id);
        const actualHash = sleepPlanHash(plan);
        if (actualHash !== cmd.expected_plan_hash) {
          throw new DomainError('approval_required', 'sleep plan hash mismatch (INV-12)');
        }
        validateSleepPlan(
          plan,
          project,
          config,
          this.store.listTasks(project.id),
          this.store.listWorkers(project.id),
          this.store.listBudgetAccounts(project.id),
          now,
        );
        const approval: Approval = {
          id: newId('apr'),
          project_id: project.id,
          actor_member_id: actor.id,
          action: 'enable_sleep',
          target_id: plan.id,
          target_revision: 1,
          payload_hash: actualHash,
          scope: plan.allowed_effects,
          status: 'active',
          rationale: 'Exact human approval for bounded Sleep Mode',
          created_at: now,
          expires_at: plan.expires_at_utc,
        };
        this.store.insertApproval(approval);
        const session: SleepSession = {
          id: newId('sls'),
          project_id: project.id,
          plan_id: plan.id,
          owner_member_id: plan.owner_member_id,
          plan_hash: actualHash,
          approval_id: approval.id,
          state: 'running',
          attempts_dispatched: 0,
          expires_at_utc: plan.expires_at_utc,
          started_at: now,
          ended_at: null,
          stop_reason: null,
        };
        this.store.upsertSleepSession(session, now);
        project.state_revision += 1;
        this.store.updateProject(project, config);
        const ev = this.store.appendEvent(project.id, session.id, actor, 'sleep.started', now, {
          session_id: session.id,
          expires_at: session.expires_at_utc,
        });
        this.emitEvent(ev);
        emitted.push(ev);
        data.session_id = session.id;
        break;
      }

      case 'stop': {
        if (cmd.scope.scope === 'project') {
          authorizeOperation(actor, member, 'stop_project_emergency', true);
          project.dispatch_stopped = true;
          project.stop_reason = cmd.reason;
          project.coordinator_epoch += 1;
          const revoked = this.store.revokeActiveLeases(project.id);
          for (const sess of this.store.listSleepSessions(project.id)) {
            if (sess.state === 'running' || sess.state === 'armed' || sess.state === 'paused') {
              sess.state = 'stopped';
              sess.ended_at = now;
              sess.stop_reason = cmd.reason;
              this.store.upsertSleepSession(sess, now);
            }
          }
          data.revoked_leases = revoked.length;
        } else if (cmd.scope.scope === 'task') {
          let task = this.store.getTask(cmd.scope.task_id);
          authorizeOperation(actor, member, 'stop_own_scope', actor.id === task.owner_member_id);
          const revoked = this.store.revokeActiveLeases(project.id, task.id);
          if (!isTerminalTaskState(task.state)) {
            task = transitionTask(task, task.revision, task.state === 'running' ? 'cancelling' : 'cancelled', now);
            this.store.upsertTask(task);
          }
          data.revoked_leases = revoked.length;
        } else {
          const sessionId = cmd.scope.session_id;
          const sess = this.store.listSleepSessions(project.id).find((s) => s.id === sessionId);
          if (!sess) throw new DomainError('not_found', `sleep session ${sessionId}`);
          authorizeOperation(actor, member, 'stop_own_scope', actor.id === sess.owner_member_id);
          sess.state = 'stopped';
          sess.ended_at = now;
          sess.stop_reason = cmd.reason;
          this.store.upsertSleepSession(sess, now);
          data.revoked_leases = this.store.revokeActiveLeases(project.id).length;
        }
        project.state_revision += 1;
        this.store.updateProject(project, config);
        const ev = this.store.appendEvent(project.id, 'emergency-stop', actor, 'safety.stop_executed', now, {
          scope: cmd.scope,
          reason: cmd.reason,
        });
        this.emitEvent(ev);
        emitted.push(ev);
        break;
      }

      case 'resume_dispatch': {
        authorizeOperation(actor, member, 'stop_project_emergency', true);
        project.dispatch_stopped = false;
        project.stop_reason = null;
        project.state_revision += 1;
        this.store.updateProject(project, config);
        const ev = this.store.appendEvent(project.id, 'resume', actor, 'safety.dispatch_resumed', now, {
          rationale: cmd.rationale,
        });
        this.emitEvent(ev);
        emitted.push(ev);
        break;
      }

      case 'register_worker': {
        authorizeOperation(actor, member, 'authorize_own_resource', actor.id === cmd.offer.owner_member_id);
        this.store.upsertWorker({ ...cmd.offer, project_id: project.id, last_heartbeat: now });
        project.state_revision += 1;
        this.store.updateProject(project, config);
        const ev = this.store.appendEvent(project.id, cmd.offer.worker_id, actor, 'worker.registered', now, {});
        this.emitEvent(ev);
        emitted.push(ev);
        data.worker_id = cmd.offer.worker_id;
        break;
      }

      case 'revoke_worker': {
        const w = this.store.listWorkers(project.id).find((x) => x.worker_id === cmd.worker_id);
        if (!w) throw new DomainError('not_found', `worker ${cmd.worker_id}`);
        authorizeOperation(actor, member, 'authorize_own_resource', actor.id === w.owner_member_id);
        w.state = 'revoked';
        this.store.upsertWorker(w);
        this.store.revokeTokensForActor(project.id, w.worker_id);
        project.state_revision += 1;
        this.store.updateProject(project, config);
        const ev = this.store.appendEvent(project.id, w.worker_id, actor, 'worker.revoked', now, {});
        this.emitEvent(ev);
        emitted.push(ev);
        break;
      }

      case 'acquire_lease': {
        authorizeOperation(actor, member, 'execute_scoped_worker_task', false);
        if (project.dispatch_stopped) {
          throw new DomainError('dispatch_stopped', 'dispatch halted by emergency stop (INV-10)');
        }
        const worker = this.store
          .listWorkers(project.id)
          .find((w) => w.worker_id === cmd.worker_id && w.state === 'online');
        if (!worker) throw new DomainError('not_found', `online worker ${cmd.worker_id}`);

        const tasks = this.store.listTasks(project.id);
        const packets = this.store.listReviewPackets(project.id);
        const taskMap = new Map(tasks.map((t) => [t.id, t]));
        const unattended = this.store.listSleepSessions(project.id).some((s) => s.state === 'running');

        const candidate = tasks.find((t) => {
          if (cmd.task_id && t.id !== cmd.task_id) return false;
          if (t.state !== 'ready') return false;
          const depsOk = t.depends_on.every((d) => taskMap.get(d)?.state === 'accepted');
          if (!depsOk) return false;
          return (
            worker.allowed_task_kinds.includes(t.kind) &&
            t.allowed_data_classes.every((dc) => worker.allowed_data_classes.includes(dc)) &&
            worker.cpu_cores >= t.resources.cpu_cores &&
            worker.ram_bytes >= t.resources.ram_bytes &&
            worker.gpus >= t.resources.gpu_count
          );
        });
        if (!candidate) throw new DomainError('not_found', 'no compatible ready task available');

        enforceReviewBackpressure(candidate, packets, config.policy);
        const expectedHash = taskApprovalPayloadHash(candidate);
        if (candidate.approval_required) {
          const approvals = this.store.findApprovalsForTarget(project.id, candidate.id);
          const valid = approvals.some((a) => {
            try {
              verifyApproval(a, 'execute_task', candidate.id, candidate.revision, expectedHash, now);
              return true;
            } catch {
              return false;
            }
          });
          if (!valid) {
            throw new DomainError(
              'approval_required',
              `task ${candidate.alias} (rev ${candidate.revision}) lacks valid approval (INV-12)`,
            );
          }
        }

        const budgetRequests: Array<{ account_id: string; dimension: BudgetDimension; amount: number }> = [];
        for (const acc of this.store.listBudgetAccounts(project.id)) {
          const amt =
            acc.dimension === 'api_cost_usd_micros'
              ? candidate.budget_ceiling.api_cost_usd_micros
              : acc.dimension === 'cpu_seconds'
                ? candidate.budget_ceiling.cpu_seconds
                : acc.dimension === 'gpu_seconds'
                  ? candidate.budget_ceiling.gpu_seconds
                  : acc.dimension === 'wall_seconds'
                    ? candidate.resources.wall_seconds
                    : null;
          if (amt != null && amt > 0) {
            budgetRequests.push({ account_id: acc.id, dimension: acc.dimension, amount: amt });
          }
        }

        const res = this.store.reserveAndIssueLease({
          project_id: project.id,
          task_id: candidate.id,
          expected_task_revision: candidate.revision,
          worker_id: cmd.worker_id,
          adapter_id: null,
          scope_hash: expectedHash,
          lease_duration_secs: Math.min(3600, Math.max(15, cmd.lease_duration_secs)),
          budget_requests: budgetRequests,
          unattended,
          now,
        });
        this.emitEvent(res.event);
        emitted.push(res.event);
        data.attempt_id = res.attempt.id;
        data.lease_id = res.lease.id;
        data.fence_token = res.lease.fence_token;
        data.task_id = candidate.id;
        break;
      }

      case 'heartbeat': {
        authorizeOperation(actor, member, 'execute_scoped_worker_task', false);
        const lease = this.store.getLease(cmd.lease_id);
        if (lease.state !== 'active' || Date.parse(lease.deadline_utc) <= Date.parse(now)) {
          throw new DomainError('lease_expired', `lease ${cmd.lease_id} no longer active`);
        }
        if (lease.fence_token !== cmd.fence_token) {
          throw new DomainError('lease_expired', 'stale fence token on heartbeat');
        }
        const attempt = this.store.getAttempt(cmd.attempt_id);
        if (attempt.status === 'reserved') {
          attempt.status = 'running';
          attempt.started_at = now;
          this.store.updateAttempt(attempt);
          let task = this.store.getTask(attempt.task_id);
          if (task.state === 'reserved') {
            task = transitionTask(task, task.revision, 'running', now);
            this.store.upsertTask(task);
          }
        }
        if (cmd.extend_secs) {
          const newDl = new Date(
            Date.parse(now) + Math.min(300, Math.max(15, cmd.extend_secs)) * 1000,
          ).toISOString();
          this.store.renewLeaseDeadline(cmd.lease_id, cmd.fence_token, newDl);
        }
        const ev = this.store.appendEvent(project.id, attempt.task_id, actor, 'attempt.progress', now, {
          attempt_id: cmd.attempt_id,
          message: cmd.progress_message ?? null,
        });
        this.emitEvent(ev);
        emitted.push(ev);
        break;
      }

      case 'complete_attempt': {
        authorizeOperation(actor, member, 'execute_scoped_worker_task', false);
        const attempt = this.store.getAttempt(cmd.attempt_id);
        this.store.reconcileAttemptUsage({
          project_id: project.id,
          attempt_id: cmd.attempt_id,
          fence_token: cmd.fence_token,
          idempotency_key: env.idempotency_key,
          observed_usage: cmd.observed_usage,
          termination_confirmed: cmd.termination_confirmed,
          now,
        });
        attempt.status = !cmd.termination_confirmed
          ? 'termination_unknown'
          : cmd.succeeded
            ? 'completed'
            : 'failed';
        attempt.ended_at = now;
        attempt.terminal_reason = cmd.terminal_reason ?? null;
        this.store.updateAttempt(attempt);

        let task = this.store.getTask(attempt.task_id);
        if (task.state === 'reserved') {
          task = transitionTask(task, task.revision, 'running', now);
        }
        const nextState = !cmd.termination_confirmed
          ? 'termination_unknown'
          : cmd.succeeded
            ? 'awaiting_review'
            : 'failed';
        if (!cmd.termination_confirmed && task.state === 'running') {
          task = transitionTask(task, task.revision, 'cancelling', now);
        }
        if (!isTerminalTaskState(task.state) && task.state !== nextState) {
          task = transitionTask(task, task.revision, nextState, now);
          this.store.upsertTask(task);
        }
        if (cmd.review_packet_draft) {
          this.store.upsertReviewPacket(cmd.review_packet_draft);
          data.review_packet_id = cmd.review_packet_draft.id;
        }
        project.state_revision += 1;
        this.store.updateProject(project, config);
        const ev = this.store.appendEvent(project.id, task.id, actor, 'attempt.completed', now, {
          attempt_id: attempt.id,
          succeeded: cmd.succeeded,
          artifacts: cmd.artifacts,
        });
        this.emitEvent(ev);
        emitted.push(ev);
        break;
      }
    }

    return okResponse(project.state_revision, data, emitted);
  }

  buildMorningDigest(projectId: string, sessionId: string): MorningDigest {
    const session = this.store.listSleepSessions(projectId).find((s) => s.id === sessionId);
    if (!session) throw new DomainError('not_found', `sleep session ${sessionId}`);
    const plan = this.store.getSleepPlan(session.plan_id);
    const tasks = this.store.listTasks(projectId);
    const packets = this.store.listReviewPackets(projectId);
    const accounts = this.store.listBudgetAccounts(projectId);

    const completed: string[] = [];
    const failed: string[] = [];
    const blocked: string[] = [];
    const cancelled: string[] = [];
    const unknown: string[] = [];

    for (const g of plan.tasks) {
      const t = tasks.find((x) => x.id === g.task_id);
      if (!t) continue;
      if (t.state === 'accepted' || t.state === 'awaiting_review') completed.push(t.id);
      else if (t.state === 'failed') failed.push(t.id);
      else if (t.state === 'blocked') blocked.push(t.id);
      else if (t.state === 'cancelled' || t.state === 'cancelling') cancelled.push(t.id);
      else if (t.state === 'termination_unknown') unknown.push(t.id);
    }

    const spent = accounts
      .filter((a) => a.dimension === 'api_cost_usd_micros')
      .reduce((acc, a) => acc + a.committed_actual, 0);
    const hasUnknown = accounts.some((a) => a.unreconciled_hold > 0 || a.quality === 'unknown');
    const notes = [`Sleep session ${session.id} ended in state ${session.state}.`];
    if (session.stop_reason) notes.push(`Stop reason: ${session.stop_reason}`);
    if (unknown.length > 0) notes.push('WARNING: Remote termination unconfirmed; reconcile before resuming.');

    return {
      session_id: session.id,
      plan_id: session.plan_id,
      final_state: session.state,
      completed_tasks: completed,
      failed_tasks: failed,
      blocked_tasks: blocked,
      cancelled_tasks: cancelled,
      unknown_termination_tasks: unknown,
      spent_usd_micros: spent,
      has_unknown_costs: hasUnknown,
      pending_review_packets: packets.filter((p) => p.state === 'pending').map((p) => p.id),
      summary_notes: notes,
      generated_at: this.clock.nowIso(),
    };
  }
}
