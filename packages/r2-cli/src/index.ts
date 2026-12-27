#!/usr/bin/env node
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { Command } from 'commander';
import { MockAdapter, synthesizeReviewPacket } from '@r2/agents';
import {
  Actors,
  canonicalSha256,
  conservativeRestrictedRights,
  DomainError,
  newId,
  openPublicRights,
  type ReviewState,
  sha256Bytes,
  type StopScope,
  type Task,
  type TaskKind,
} from '@r2/core';
import { GitRepo, probeGhCli } from '@r2/git';
import {
  ArxivSource,
  generateNoveltyAssessmentMarkdown,
  importLocalPaperFile,
  makeSearchLog,
  prepareVisibleBrowserHandoff,
} from '@r2/literature';
import { validateAndCompileSection } from '@r2/manuscript';
import { SecretScanner, taskApprovalPayloadHash } from '@r2/policy';
import { PROTOCOL_VERSION } from '@r2/protocol';
import {
  Coordinator,
  createTeamHttpServer,
  LocalIpcClient,
  LocalIpcServer,
  RootlessContainerSandbox,
  SupervisedLocalSandbox,
} from '@r2/runtime';
import { buildReproductionBundle } from '@r2/science';
import { ArtifactCas, Store } from '@r2/store';
import { runInkTui } from '@r2/tui';

function localStateDir(projectDir: string): string {
  return path.join(projectDir, '.r2', 'local');
}
function localDbPath(projectDir: string): string {
  return path.join(localStateDir(projectDir), 'r2.db');
}
function localSocketPath(projectDir: string): string {
  return path.join(localStateDir(projectDir), 'r2d.sock');
}
function openCoordinator(projectDir: string): Coordinator {
  const store = Store.open(localDbPath(projectDir));
  const cas = new ArtifactCas(path.join(localStateDir(projectDir), 'cas'), 100 * 1024 * 1024, store);
  return new Coordinator(store, cas);
}
function activeProjectId(coord: Coordinator): string {
  const first = coord.store.listProjects()[0];
  if (!first) throw new DomainError('not_found', 'no initialized R-2 project found; run `r2 init`');
  return first.id;
}
function leadActor(coord: Coordinator, pid: string) {
  const lead = coord.store.listMembers(pid).find((m) => m.roles.includes('lead'));
  if (!lead) throw new DomainError('not_found', 'project lead not found');
  return Actors.human(lead.id);
}

const program = new Command();
program
  .name('r2')
  .version('0.1.0')
  .description('R-2 Collaborative Research Operating System (TypeScript / Official Agent SDKs)')
  .option('--project-dir <dir>', 'Research project directory', '.')
  .option('--json', 'Emit JSON output on stdout', false);

const opts = () => program.opts<{ projectDir: string; json: boolean }>();

program
  .command('init')
  .description('Initialize a new local research project repository (§4.2, §5.1)')
  .option('--name <name>', 'Project name', 'My Research Sprint')
  .option('--question <q>', 'Research question', 'Research question TBD')
  .option('--deadline-hours <hours>', 'Sprint duration in hours', '72')
  .action((cmd) => {
    const dir = path.resolve(opts().projectDir);
    const pid = newId('prj');
    const now = new Date();
    const deadline = new Date(now.getTime() + Math.max(1, Number(cmd.deadlineHours)) * 3600_000).toISOString();
    const { config, headCommit } = GitRepo.initResearchProject(dir, pid, cmd.name, deadline, cmd.question);
    const coord = openCoordinator(dir);
    coord.registerProject(
      {
        id: pid,
        name: cmd.name,
        repo_id: null,
        local_path: dir,
        common_branch: config.project.common_branch,
        accepted_commit: headCommit,
        policy_hash: canonicalSha256(config.policy),
        coordinator_epoch: 1,
        state_revision: 1,
        dispatch_stopped: false,
        stop_reason: null,
        created_at: now.toISOString(),
      },
      config,
      {
        id: 'mem-lead',
        project_id: pid,
        external_identity: 'local:lead',
        display_name: 'Project Lead',
        roles: ['lead', 'designated_reviewer', 'safety_officer'],
        status: 'active',
        joined_at: now.toISOString(),
      },
    );
    coord.handleCommand(Actors.human('mem-lead'), {
      schema_version: PROTOCOL_VERSION,
      project_id: pid,
      idempotency_key: 'init-register-local-worker',
      command: {
        type: 'register_worker',
        offer: {
          worker_id: 'wrk-local',
          project_id: pid,
          owner_member_id: 'mem-lead',
          labels: [os.platform(), os.arch()],
          cpu_cores: 4,
          ram_bytes: 4 * 1024 * 1024 * 1024,
          gpus: 0,
          disk_bytes: 20 * 1024 * 1024 * 1024,
          allowed_task_kinds: [
            'literature_search',
            'paper_review',
            'hypothesis_proposal',
            'protocol_design',
            'implementation',
            'experiment',
            'verification',
            'manuscript_section',
            'report',
          ],
          allowed_data_classes: ['public', 'team_shareable'],
          provider_adapters: ['mock', 'manual', 'google-adk', 'acp'],
          max_concurrent_jobs: 2,
          active_jobs: 0,
          sandbox: 'supervised_local',
          sandbox_verified: false,
          state: 'online',
          last_heartbeat: now.toISOString(),
        },
      },
    });
    if (opts().json) {
      console.log(JSON.stringify({ project_id: pid, name: cmd.name, accepted_commit: headCommit, budget_configured: false }, null, 2));
    } else {
      console.log(`Initialized R-2 project '${cmd.name}' (${pid})\n  Accepted commit: ${headCommit}\n  Budgets: UNSET (run \`r2 budget set-usd --usd <N>\`)`);
    }
  });

program
  .command('doctor')
  .description('Inspect runtime, git, gh, sandboxes, and official BYOA SDK adapters (zero paid calls)')
  .action(async () => {
    const gh = probeGhCli();
    const localSb = new SupervisedLocalSandbox();
    const contSb = RootlessContainerSandbox.detect();
    let contMsg: string;
    try {
      contMsg = await contSb.probe();
    } catch (e) {
      contMsg = e instanceof Error ? e.message : String(e);
    }
    console.log(
      JSON.stringify(
        {
          runtime: `node ${process.version}`,
          os: os.platform(),
          arch: os.arch(),
          sqlite: 'node:sqlite (built-in WAL + online backup)',
          gh_cli: gh,
          sandbox_supervised: await localSb.probe(),
          sandbox_container: contMsg,
          sdk_adapters: {
            mock: 'ready (zero credentials)',
            manual: 'ready (personal subscription handoff)',
            'google-adk': Boolean(process.env.GEMINI_API_KEY || process.env.GOOGLE_GENAI_API_KEY),
            acp: 'ready (@agentclientprotocol/sdk v1 for local Claude/Codex/Gemini CLIs)',
            mcp: 'ready (@modelcontextprotocol/sdk safe tool surface)',
            'openai-api': Boolean(process.env.OPENAI_API_KEY),
            'local-model': 'ready (Ollama / vLLM / LM Studio)',
          },
        },
        null,
        2,
      ),
    );
  });

program
  .command('status')
  .description('Show authoritative project snapshot, decisions, budgets, and stop state')
  .action(() => {
    const coord = openCoordinator(path.resolve(opts().projectDir));
    const snap = coord.getSnapshot(activeProjectId(coord));
    if (opts().json) {
      console.log(JSON.stringify(snap, null, 2));
    } else {
      const pending = snap.review_packets.filter((p) => p.state === 'pending').length;
      console.log(`Project: ${snap.project.name} (${snap.project.id}) rev=${snap.project.state_revision} commit=${snap.project.accepted_commit}`);
      console.log(`Dispatch stopped: ${snap.project.dispatch_stopped} | Tasks: ${snap.tasks.length} | Pending Reviews: ${pending} | Budgets: ${snap.budget_accounts.length}`);
    }
  });

program
  .command('open')
  .description('Open interactive Ink TUI command center')
  .action(async () => {
    const coord = openCoordinator(path.resolve(opts().projectDir));
    const pid = activeProjectId(coord);
    const actor = leadActor(coord, pid);
    const snap = coord.getSnapshot(pid);
    await runInkTui(snap, (effect) => {
      if (effect.type === 'emergency_stop_project') {
        coord.handleCommand(actor, {
          schema_version: PROTOCOL_VERSION,
          project_id: pid,
          idempotency_key: `tui-stop-${Date.now()}`,
          command: { type: 'stop', scope: { scope: 'project' }, reason: 'TUI emergency stop' },
        });
        return coord.getSnapshot(pid);
      }
      if (effect.type === 'approve_packet' || effect.type === 'reject_packet') {
        coord.handleCommand(actor, {
          schema_version: PROTOCOL_VERSION,
          project_id: pid,
          idempotency_key: `tui-${effect.type}-${effect.packet_id}-${effect.revision}`,
          command: {
            type: 'review_packet_action',
            packet_id: effect.packet_id,
            expected_packet_revision: effect.revision,
            decision: effect.type === 'approve_packet' ? 'approved' : 'rejected',
            rationale: 'Decided in Ink TUI',
          },
        });
        return coord.getSnapshot(pid);
      }
      return null;
    });
  });

const agentCmd = program.command('agent').description('Inspect BYOA agent adapters');
agentCmd.command('list').action(() => {
  console.log(
    JSON.stringify(
      [
        { id: 'mock', sdk: 'built-in', auth: 'none', unattended_safe: true },
        { id: 'manual', sdk: 'built-in', auth: 'human_subscription_handoff', unattended_safe: false },
        { id: 'google-adk', sdk: '@google/adk', auth: 'GEMINI_API_KEY', configured: Boolean(process.env.GEMINI_API_KEY) },
        { id: 'acp', sdk: '@agentclientprotocol/sdk', auth: 'member_native_cli_login', unattended_safe: false },
        { id: 'openai-api', sdk: 'REST/OpenAI', auth: 'OPENAI_API_KEY', configured: Boolean(process.env.OPENAI_API_KEY) },
        { id: 'local-model', sdk: 'Ollama/vLLM', auth: 'local_http_endpoint', unattended_safe: true },
      ],
      null,
      2,
    ),
  );
});

const taskCmd = program.command('task').description('Propose, list, and execute tasks');
taskCmd.command('list').action(() => {
  const coord = openCoordinator(path.resolve(opts().projectDir));
  const tasks = coord.store.listTasks(activeProjectId(coord));
  console.log(JSON.stringify(tasks, null, 2));
});
taskCmd
  .command('propose')
  .requiredOption('--alias <alias>', 'Task alias e.g. EXP-0001')
  .requiredOption('--objective <obj>', 'Task objective')
  .option('--kind <kind>', 'Task kind', 'experiment')
  .action((cmd) => {
    const coord = openCoordinator(path.resolve(opts().projectDir));
    const pid = activeProjectId(coord);
    const actor = leadActor(coord, pid);
    const { project } = coord.store.getProject(pid);
    const now = new Date().toISOString();
    const task: Task = {
      id: newId('task'),
      alias: cmd.alias,
      project_id: pid,
      kind: cmd.kind as TaskKind,
      owner_member_id: actor.id,
      snapshot: {
        accepted_commit: project.accepted_commit,
        spec_hash: sha256Bytes('spec'),
        policy_hash: project.policy_hash,
        protocol_id: null,
      },
      objective: cmd.objective,
      inputs: [],
      outputs_required: ['review_packet'],
      depends_on: [],
      allowed_tools: ['read_project', 'run_approved_experiment'],
      allowed_write_paths: ['experiments/runs', 'reports'],
      allowed_data_classes: ['public'],
      resources: { wall_seconds: 300, cpu_cores: 1, ram_bytes: 512 * 1024 * 1024, gpu_count: 0 },
      budget_ceiling: { api_cost_usd_micros: 500_000 },
      retry_policy: { max_attempts: 2, retry_on: ['transient_provider_error'] },
      acceptance: ['negative_results_preserved'],
      approval_required: true,
      is_discretionary: true,
      state: 'draft',
      revision: 1,
      attempts_used: 0,
      created_at: now,
      updated_at: now,
    };
    const resp = coord.handleCommand(actor, {
      schema_version: PROTOCOL_VERSION,
      project_id: pid,
      idempotency_key: `propose-${task.id}`,
      command: { type: 'propose_task', task },
    });
    console.log(JSON.stringify(resp, null, 2));
  });

taskCmd
  .command('run-mock')
  .requiredOption('--task-id <id>', 'Approved task ID')
  .action(async (cmd) => {
    const dir = path.resolve(opts().projectDir);
    const coord = openCoordinator(dir);
    const pid = activeProjectId(coord);
    const workerActor = Actors.worker('wrk-local');
    const leaseResp = coord.handleCommand(workerActor, {
      schema_version: PROTOCOL_VERSION,
      project_id: pid,
      idempotency_key: `lease-${cmd.taskId}-${Date.now()}`,
      command: { type: 'acquire_lease', worker_id: 'wrk-local', task_id: cmd.taskId, lease_duration_secs: 120 },
    });
    if (!leaseResp.ok) throw new DomainError(leaseResp.error_code ?? 'conflict', leaseResp.message);
    const attemptId = String(leaseResp.data.attempt_id);
    const leaseId = String(leaseResp.data.lease_id);
    const fence = Number(leaseResp.data.fence_token);
    const task = coord.store.getTask(cmd.taskId);

    const mock = new MockAdapter();
    const handle = await mock.start({
      attempt_id: attemptId,
      task_id: task.id,
      task_revision: task.revision,
      lease_id: leaseId,
      fence_token: fence,
      role: 'experimenter',
      system_policy_prompt: 'Follow R-2 constitution',
      project_context: 'Local walking skeleton',
      task_prompt: task.objective,
      allowed_tools: task.allowed_tools,
      allowed_write_paths: task.allowed_write_paths,
      workspace_path: dir,
      deadline_utc: new Date(Date.now() + 300_000).toISOString(),
      unattended: false,
    });
    const payload = await handle.completion;
    const now = new Date().toISOString();
    const art = coord.cas.stageAndCommit(
      {
        project_id: pid,
        owner_member_id: task.owner_member_id,
        producer_attempt_id: attemptId,
        media_type: 'application/json',
        expected_sha256: null,
        input_lineage: [],
        rights: openPublicRights(task.owner_member_id, 'mock-run', now),
        bytes: Buffer.from(JSON.stringify(payload, null, 2), 'utf8'),
        now,
      },
      new SecretScanner(),
    );
    const packet = synthesizeReviewPacket(pid, task, payload, 'standard', null, [art.id], now);
    const acc = coord.store.listBudgetAccounts(pid)[0];
    const usage = acc
      ? [{ account_id: acc.id, dimension: acc.dimension, amount: payload.observed_cost_usd_micros ?? 0, quality: payload.usage_quality }]
      : [];
    const completeResp = coord.handleCommand(workerActor, {
      schema_version: PROTOCOL_VERSION,
      project_id: pid,
      idempotency_key: `complete-${attemptId}`,
      command: {
        type: 'complete_attempt',
        attempt_id: attemptId,
        fence_token: fence,
        succeeded: true,
        termination_confirmed: true,
        terminal_reason: 'mock completed',
        observed_usage: usage,
        review_packet_draft: packet,
        artifacts: [art.id],
      },
    });
    console.log(JSON.stringify(completeResp, null, 2));
  });

const reviewCmd = program.command('review').description('Approve or reject tasks and review packets');
reviewCmd.command('list').action(() => {
  const coord = openCoordinator(path.resolve(opts().projectDir));
  console.log(JSON.stringify(coord.store.listReviewPackets(activeProjectId(coord)), null, 2));
});
reviewCmd
  .command('approve-task')
  .requiredOption('--task-id <id>')
  .requiredOption('--revision <rev>')
  .option('--rationale <text>')
  .action((cmd) => {
    const coord = openCoordinator(path.resolve(opts().projectDir));
    const pid = activeProjectId(coord);
    const actor = leadActor(coord, pid);
    const task = coord.store.getTask(cmd.taskId);
    const resp = coord.handleCommand(actor, {
      schema_version: PROTOCOL_VERSION,
      project_id: pid,
      idempotency_key: `approve-${cmd.taskId}-${cmd.revision}`,
      command: {
        type: 'approve_task',
        task_id: cmd.taskId,
        expected_task_revision: Number(cmd.revision),
        expected_payload_hash: taskApprovalPayloadHash(task),
        expires_in_secs: 3600,
        rationale: cmd.rationale ?? null,
      },
    });
    console.log(JSON.stringify(resp, null, 2));
  });
reviewCmd
  .command('decide-packet')
  .requiredOption('--packet-id <id>')
  .requiredOption('--revision <rev>')
  .option('--decision <d>', 'approved|acknowledged|rejected|changes_requested', 'approved')
  .option('--rationale <text>')
  .action((cmd) => {
    const coord = openCoordinator(path.resolve(opts().projectDir));
    const pid = activeProjectId(coord);
    const actor = leadActor(coord, pid);
    const resp = coord.handleCommand(actor, {
      schema_version: PROTOCOL_VERSION,
      project_id: pid,
      idempotency_key: `pkt-${cmd.packetId}-${cmd.revision}`,
      command: {
        type: 'review_packet_action',
        packet_id: cmd.packetId,
        expected_packet_revision: Number(cmd.revision),
        decision: cmd.decision as ReviewState,
        rationale: cmd.rationale ?? null,
      },
    });
    console.log(JSON.stringify(resp, null, 2));
  });

const budgetCmd = program.command('budget').description('Inspect or configure budgets');
budgetCmd.command('show').action(() => {
  const coord = openCoordinator(path.resolve(opts().projectDir));
  console.log(JSON.stringify(coord.store.listBudgetAccounts(activeProjectId(coord)), null, 2));
});
budgetCmd
  .command('set-usd')
  .requiredOption('--usd <amount>', 'Whole USD budget limit')
  .action((cmd) => {
    const coord = openCoordinator(path.resolve(opts().projectDir));
    const pid = activeProjectId(coord);
    const actor = leadActor(coord, pid);
    const usd = Number(cmd.usd);
    const resp = coord.handleCommand(actor, {
      schema_version: PROTOCOL_VERSION,
      project_id: pid,
      idempotency_key: `budget-usd-${usd}`,
      command: {
        type: 'configure_budget',
        account: {
          id: 'acc-project-usd',
          project_id: pid,
          owner_member_id: null,
          scope: 'project',
          dimension: 'api_cost_usd_micros',
          limit_amount: usd * 1_000_000,
          committed_actual: 0,
          active_reserved: 0,
          unreconciled_hold: 0,
          quality: 'exact',
          frozen_overrun: false,
          updated_at: new Date().toISOString(),
        },
      },
    });
    console.log(JSON.stringify(resp, null, 2));
  });

program
  .command('stop')
  .description('Deterministic offline emergency stop (INV-10)')
  .option('--scope <scope>', 'project | task:<id> | session:<id>', 'project')
  .option('--reason <reason>', 'Stop rationale', 'Human emergency stop via CLI')
  .action((cmd) => {
    const coord = openCoordinator(path.resolve(opts().projectDir));
    const pid = activeProjectId(coord);
    const actor = leadActor(coord, pid);
    const scope: StopScope = cmd.scope.startsWith('task:')
      ? { scope: 'task', task_id: cmd.scope.slice(5) }
      : cmd.scope.startsWith('session:')
        ? { scope: 'session', session_id: cmd.scope.slice(8) }
        : { scope: 'project' };
    const resp = coord.handleCommand(actor, {
      schema_version: PROTOCOL_VERSION,
      project_id: pid,
      idempotency_key: `stop-${Date.now()}`,
      command: { type: 'stop', scope, reason: cmd.reason },
    });
    console.log(JSON.stringify(resp, null, 2));
  });

const litCmd = program.command('literature').description('Literature discovery, import, and handoff');
litCmd
  .command('search <query>')
  .option('--max-results <n>', 'Max results', '5')
  .action(async (query, cmd) => {
    const coord = openCoordinator(path.resolve(opts().projectDir));
    const pid = activeProjectId(coord);
    const page = await new ArxivSource().search({
      project_id: pid,
      research_question: query,
      query,
      max_results: Number(cmd.maxResults),
    });
    coord.store.insertSearchLog(makeSearchLog(pid, 'arxiv', query, page));
    console.log(JSON.stringify(page, null, 2));
  });
litCmd
  .command('import <file>')
  .requiredOption('--title <title>')
  .option('--rights <rights>', 'restricted | public', 'restricted')
  .action((file, cmd) => {
    const coord = openCoordinator(path.resolve(opts().projectDir));
    const pid = activeProjectId(coord);
    const actor = leadActor(coord, pid);
    const now = new Date().toISOString();
    const rights =
      cmd.rights === 'public'
        ? openPublicRights(actor.id, 'user-declared-public', now)
        : conservativeRestrictedRights(actor.id, 'user-declared-restricted', now);
    const { record, sections } = importLocalPaperFile(file, pid, cmd.title, rights, now);
    coord.store.upsertPaper(record);
    console.log(JSON.stringify({ paper_id: record.id, sections, rights: record.rights }, null, 2));
  });
litCmd.command('handoff <url>').action((url) => {
  console.log(JSON.stringify(prepareVisibleBrowserHandoff(url), null, 2));
});
litCmd.command('novelty-report').action(() => {
  const coord = openCoordinator(path.resolve(opts().projectDir));
  const papers = coord.store.listPapers(activeProjectId(coord));
  console.log(generateNoveltyAssessmentMarkdown([], papers));
});

program
  .command('manuscript')
  .description('Validate manuscript section draft against NFR-06 provenance rules')
  .requiredOption('--draft <path>')
  .option('--section-id <id>', 'Section ID', 'results')
  .action((cmd) => {
    const coord = openCoordinator(path.resolve(opts().projectDir));
    const snap = coord.getSnapshot(activeProjectId(coord));
    const text = fs.readFileSync(cmd.draft, 'utf8');
    const report = validateAndCompileSection(
      {
        id: cmd.sectionId,
        title: cmd.sectionId,
        purpose: 'Validated section',
        allowed_claim_ids: snap.claims.map((c) => c.id),
        required_claim_ids: [],
        required_counterevidence_ids: [],
        required_definitions: [],
        figure_ids: [],
        max_words: null,
      },
      text,
      snap.claims,
      snap.experiment_runs,
      snap.papers,
    );
    console.log(JSON.stringify(report, null, 2));
    if (!report.passed) {
      throw new DomainError('validation_failed', `manuscript validation failed (${report.errors.length} error(s))`);
    }
  });

program
  .command('export')
  .description('Export rights-filtered reproducibility bundle (FR-22)')
  .option('--kind <kind>', 'Export kind', 'reproduction')
  .option('--out <file>', 'Destination path')
  .action((cmd) => {
    const coord = openCoordinator(path.resolve(opts().projectDir));
    const snap = coord.getSnapshot(activeProjectId(coord));
    const bundle = buildReproductionBundle(
      snap.project,
      cmd.kind,
      snap.experiment_runs,
      snap.claims,
      [],
      new Date().toISOString(),
    );
    const json = JSON.stringify(bundle, null, 2);
    if (cmd.out) {
      fs.writeFileSync(cmd.out, json, 'utf8');
      console.log(`Exported reproduction bundle to ${cmd.out}`);
    } else {
      console.log(json);
    }
  });

const daemonCmd = program.command('daemon').description('Manage local 0600 Unix-socket daemon (r2d)');
daemonCmd.command('start').action(async () => {
  const dir = path.resolve(opts().projectDir);
  const coord = openCoordinator(dir);
  const recovered = coord.reconcileOnStartup();
  const sock = localSocketPath(dir);
  const srv = new LocalIpcServer(sock, coord);
  await srv.start();
  console.error(`r2d listening on ${sock} (reconciled ${recovered} stale leases)`);
  process.on('SIGINT', () => void srv.close().then(() => process.exit(0)));
  process.on('SIGTERM', () => void srv.close().then(() => process.exit(0)));
});
daemonCmd.command('status').action(async () => {
  const client = new LocalIpcClient(localSocketPath(path.resolve(opts().projectDir)));
  console.log(JSON.stringify(await client.send({ op: 'ping' }), null, 2));
});
daemonCmd.command('stop').action(async () => {
  const client = new LocalIpcClient(localSocketPath(path.resolve(opts().projectDir)));
  console.log(JSON.stringify(await client.send({ op: 'shutdown' }), null, 2));
});

const coordCmd = program.command('coordinator').description('Profile B Team Coordinator HTTP+SSE server');
coordCmd
  .command('serve')
  .option('--bind <host:port>', 'Bind address', '127.0.0.1:8787')
  .action((cmd) => {
    const coord = openCoordinator(path.resolve(opts().projectDir));
    coord.reconcileOnStartup();
    const [host, portStr] = String(cmd.bind).split(':');
    const port = Number(portStr ?? '8787');
    const srv = createTeamHttpServer(coord);
    srv.listen(port, host ?? '127.0.0.1', () => {
      console.error(`R-2 Team Coordinator listening on http://${host}:${port}`);
    });
  });

program.parseAsync(process.argv).catch((err: unknown) => {
  const code = err instanceof DomainError ? err.code : 'internal_error';
  console.error(`error [${code}]: ${err instanceof Error ? err.message : String(err)}`);
  process.exit(1);
});
