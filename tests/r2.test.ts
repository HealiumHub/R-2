import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { describe, expect, it } from 'vitest';
import {
  AcpAdapter,
  createR2McpToolDefinitions,
  GoogleAdkAdapter,
  ManualAdapter,
  MockAdapter,
} from '@r2/agents';
import {
  Actors,
  budgetAvailable,
  canonicalSha256,
  conservativeProjectConfig,
  conservativeRestrictedRights,
  FakeClock,
  newId,
  openPublicRights,
  parseProjectConfigYaml,
  planSprintTasks,
  sha256Bytes,
  type Task,
  transitionTask,
  validateTaskDag,
} from '@r2/core';
import { GitRepo } from '@r2/git';
import {
  ArxivSource,
  checkDeduplication,
  prepareVisibleBrowserHandoff,
} from '@r2/literature';
import { validateAndCompileSection } from '@r2/manuscript';
import {
  authorizeOperation,
  checkAllowedWritePath,
  checkRightsGate,
  SecretScanner,
  sleepPlanHash,
  taskApprovalPayloadHash,
  verifyApproval,
} from '@r2/policy';
import { PROTOCOL_VERSION } from '@r2/protocol';
import {
  Coordinator,
  createTeamHttpServer,
  LocalIpcClient,
  LocalIpcServer,
  SupervisedLocalSandbox,
} from '@r2/runtime';
import {
  freezeProtocol,
  propagateEvidenceInvalidation,
  validateClaimPromotion,
  validateExperimentRun,
  verifyRecomputedMean,
} from '@r2/science';
import { ArtifactCas, Store } from '@r2/store';
import { createInitialUiState, reduceUiState, sanitizeTerminalText } from '@r2/tui';

function makeTempDir(prefix: string): string {
  return fs.mkdtempSync(path.join(os.tmpdir(), prefix));
}

function makeTask(alias: string, deps: string[] = [], discretionary = false): Task {
  const now = '2026-12-08T07:00:00.000Z';
  return {
    id: newId('task'),
    alias,
    project_id: 'prj-test',
    kind: 'experiment',
    owner_member_id: 'mem-lead',
    snapshot: {
      accepted_commit: 'abc1234',
      spec_hash: sha256Bytes('spec'),
      policy_hash: sha256Bytes('policy'),
      protocol_id: null,
    },
    objective: `Objective for ${alias}`,
    inputs: [],
    outputs_required: ['metrics'],
    depends_on: deps,
    allowed_tools: ['read_project'],
    allowed_write_paths: ['experiments/runs'],
    allowed_data_classes: ['public'],
    resources: { wall_seconds: 300, cpu_cores: 1, ram_bytes: 512 * 1024 * 1024, gpu_count: 0 },
    budget_ceiling: { api_cost_usd_micros: 1_000_000 },
    retry_policy: { max_attempts: 2, retry_on: ['transient_provider_error'] },
    acceptance: ['metrics_schema_valid'],
    approval_required: true,
    is_discretionary: discretionary,
    state: 'draft',
    revision: 1,
    attempts_used: 0,
    created_at: now,
    updated_at: now,
  };
}

describe('R-2 Core, Policy & Store Invariants', () => {
  it('enforces canonical hashing, Zod config validation, DAG cycles, and sprint reserve', () => {
    const h1 = canonicalSha256({ b: 2, a: { y: 1, x: 0 } });
    const h2 = canonicalSha256({ a: { x: 0, y: 1 }, b: 2 });
    expect(h1).toBe(h2);

    expect(() =>
      parseProjectConfigYaml(`
schema_version: 1
project: { id: p1, name: Test }
sprint: { deadline_utc: '2026-12-11T07:00:00Z' }
budget: { project_cost_usd_micros: -5 }
`),
    ).toThrow();

    const cfg = conservativeProjectConfig('p1', 'Test', '2026-12-11T07:00:00Z');
    expect(cfg.budget.project_cost_usd_micros).toBeUndefined();

    const t1 = makeTask('T1');
    const t2 = makeTask('T2', [t1.id], true);
    expect(validateTaskDag([t2, t1])).toEqual([t1.id, t2.id]);
    t1.depends_on.push(t2.id);
    expect(() => validateTaskDag([t1, t2])).toThrow(/cycle/i);

    let tr = makeTask('TR');
    tr = transitionTask(tr, 1, 'awaiting_approval', '2026-12-08T07:01:00Z');
    expect(tr.revision).toBe(2);
    expect(() => transitionTask(tr, 2, 'accepted', '2026-12-08T07:02:00Z')).toThrow();

    const ctrl = makeTask('CTRL', [], false);
    ctrl.resources.wall_seconds = 1800;
    const huge = makeTask('OPT', [], true);
    huge.resources.wall_seconds = 10_800;
    const plan = planSprintTasks([huge, ctrl], '2026-12-08T07:00:00Z', '2026-12-08T17:00:00Z', 480);
    expect(plan[0]!.task_id).toBe(ctrl.id);
    expect(plan[0]!.fits_before_reserve).toBe(true);
    expect(plan[1]!.fits_before_reserve).toBe(false);
  });

  it('enforces RBAC human-only rules, path traversal guard, RightsGate, SecretScanner, and INV-12 approval binding', () => {
    expect(() => authorizeOperation(Actors.master('m1'), null, 'approve_own_task', true)).toThrow();
    expect(() => authorizeOperation(Actors.worker('w1'), null, 'merge_common_branch', true)).toThrow();
    expect(() => authorizeOperation(Actors.master('m1'), null, 'propose_task', false)).not.toThrow();

    expect(() => checkAllowedWritePath('src/cache/mod.ts', ['src/cache'])).not.toThrow();
    expect(() => checkAllowedWritePath('src/cache/../../.git/config', ['src/cache'])).toThrow();
    expect(() => checkAllowedWritePath('/etc/passwd', ['src/cache'])).toThrow();

    const restricted = conservativeRestrictedRights('mem-a', 'library', '2026-12-08T07:00:00Z');
    expect(() => checkRightsGate(restricted, 'local_read')).not.toThrow();
    expect(() => checkRightsGate(restricted, 'external_model_processing')).toThrow();
    expect(() => checkRightsGate(restricted, 'git_commit')).toThrow();

    const scanner = new SecretScanner(['CANARY_SECRET_999']);
    expect(() => scanner.assertClean('ok metric 0.85', 'log')).not.toThrow();
    expect(() => scanner.assertClean('leaked CANARY_SECRET_999', 'log')).toThrow();
    expect(scanner.redact('key sk-1234567890abcdefghijklmnop')).toContain('[REDACTED_OPENAI_API_KEY]');

    const task = makeTask('APR-1');
    const hash1 = taskApprovalPayloadHash(task);
    const apr = {
      id: newId('apr'),
      project_id: task.project_id,
      actor_member_id: 'mem-lead',
      action: 'execute_task' as const,
      target_id: task.id,
      target_revision: 1,
      payload_hash: hash1,
      scope: [],
      status: 'active' as const,
      rationale: null,
      created_at: '2026-12-08T07:00:00Z',
      expires_at: '2026-12-08T09:00:00Z',
    };
    expect(() => verifyApproval(apr, 'execute_task', task.id, 1, hash1, '2026-12-08T07:30:00Z')).not.toThrow();
    task.budget_ceiling.api_cost_usd_micros = 9_000_000;
    expect(() =>
      verifyApproval(apr, 'execute_task', task.id, 1, taskApprovalPayloadHash(task), '2026-12-08T07:30:00Z'),
    ).toThrow(/INV-12/);
  });

  it('enforces SQLite BEGIN IMMEDIATE reservations, fencing, CAS rights, and native online backup', async () => {
    const dir = makeTempDir('r2-store-');
    const now = '2026-12-08T07:00:00Z';
    const store = Store.open(path.join(dir, 'r2.db'));
    const cfg = conservativeProjectConfig('prj-s', 'Store', '2026-12-10T07:00:00Z');
    store.insertProject(
      {
        id: 'prj-s',
        name: 'Store',
        repo_id: null,
        local_path: dir,
        common_branch: 'main',
        accepted_commit: '0000',
        policy_hash: canonicalSha256(cfg.policy),
        coordinator_epoch: 1,
        state_revision: 1,
        dispatch_stopped: false,
        stop_reason: null,
        created_at: now,
      },
      cfg,
    );
    store.upsertWorker({
      worker_id: 'w1',
      project_id: 'prj-s',
      owner_member_id: 'mem-lead',
      labels: ['linux'],
      cpu_cores: 4,
      ram_bytes: 8_000_000_000,
      gpus: 0,
      disk_bytes: 50_000_000_000,
      allowed_task_kinds: ['experiment'],
      allowed_data_classes: ['public'],
      provider_adapters: ['mock'],
      max_concurrent_jobs: 2,
      active_jobs: 0,
      sandbox: 'rootless_container',
      sandbox_verified: true,
      state: 'online',
      last_heartbeat: now,
    });
    store.upsertBudgetAccount({
      id: 'acc-usd',
      project_id: 'prj-s',
      owner_member_id: null,
      scope: 'project',
      dimension: 'api_cost_usd_micros',
      limit_amount: 5_000_000,
      committed_actual: 0,
      active_reserved: 0,
      unreconciled_hold: 0,
      quality: 'exact',
      frozen_overrun: false,
      updated_at: now,
    });
    const t1 = { ...makeTask('T1'), project_id: 'prj-s', state: 'ready' as const };
    const t2 = { ...makeTask('T2'), project_id: 'prj-s', state: 'ready' as const };
    store.upsertTask(t1);
    store.upsertTask(t2);

    const r1 = store.reserveAndIssueLease({
      project_id: 'prj-s',
      task_id: t1.id,
      expected_task_revision: 1,
      worker_id: 'w1',
      adapter_id: null,
      scope_hash: sha256Bytes('s1'),
      lease_duration_secs: 60,
      budget_requests: [{ account_id: 'acc-usd', dimension: 'api_cost_usd_micros', amount: 3_500_000 }],
      unattended: true,
      now,
    });
    // Overcommit $2.00 on $1.50 remaining fails atomically
    expect(() =>
      store.reserveAndIssueLease({
        project_id: 'prj-s',
        task_id: t2.id,
        expected_task_revision: 1,
        worker_id: 'w1',
        adapter_id: null,
        scope_hash: sha256Bytes('s2'),
        lease_duration_secs: 60,
        budget_requests: [{ account_id: 'acc-usd', dimension: 'api_cost_usd_micros', amount: 2_000_000 }],
        unattended: true,
        now,
      }),
    ).toThrow(/requested 2000000 > available 1500000/);

    // Stale fence rejected
    expect(() =>
      store.reconcileAttemptUsage({
        project_id: 'prj-s',
        attempt_id: r1.attempt.id,
        fence_token: r1.lease.fence_token + 99,
        idempotency_key: 'rec-1',
        observed_usage: [{ account_id: 'acc-usd', dimension: 'api_cost_usd_micros', amount: 1_000_000, quality: 'exact' }],
        termination_confirmed: true,
        now,
      }),
    ).toThrow(/stale fence/i);

    // Valid fence releases unused $2.50
    store.reconcileAttemptUsage({
      project_id: 'prj-s',
      attempt_id: r1.attempt.id,
      fence_token: r1.lease.fence_token,
      idempotency_key: 'rec-1',
      observed_usage: [{ account_id: 'acc-usd', dimension: 'api_cost_usd_micros', amount: 1_000_000, quality: 'exact' }],
      termination_confirmed: true,
      now,
    });
    expect(budgetAvailable(store.listBudgetAccounts('prj-s')[0]!)).toBe(4_000_000);

    // CAS rights + online backup
    const cas = new ArtifactCas(path.join(dir, 'cas'), 1024 * 1024, store);
    const scanner = new SecretScanner(['SECRET_CANARY_XYZ']);
    expect(() =>
      cas.stageAndCommit(
        {
          project_id: 'prj-s',
          owner_member_id: 'mem-lead',
          producer_attempt_id: null,
          media_type: 'text/plain',
          expected_sha256: null,
          input_lineage: [],
          rights: openPublicRights('mem-lead', 'test', now),
          bytes: Buffer.from('SECRET_CANARY_XYZ'),
          now,
        },
        scanner,
      ),
    ).toThrow(/security_violation|secret/i);

    const backupPath = path.join(dir, 'backup.db');
    await store.backupTo(backupPath);
    const restored = Store.open(backupPath);
    expect(restored.listProjects()).toHaveLength(1);
    restored.close();
    store.close();
    fs.rmSync(dir, { recursive: true, force: true });
  });
});

describe('R-2 Official SDK Adapters (@google/adk, @agentclientprotocol/sdk, @modelcontextprotocol/sdk)', () => {
  it('constructs @google/adk LlmAgent, validates MCP safe tools, runs Mock/Manual, and mediates live ACP permissions', async () => {
    const dir = makeTempDir('r2-agents-');
    const baseReq = {
      attempt_id: newId('att'),
      task_id: newId('task'),
      task_revision: 1,
      lease_id: newId('lse'),
      fence_token: 1,
      role: 'experimenter' as const,
      system_policy_prompt: 'Follow R-2 invariants.',
      project_context: 'Demo project',
      task_prompt: 'Evaluate baseline',
      allowed_tools: ['read_project', 'propose_finding'],
      allowed_write_paths: ['experiments/runs'],
      workspace_path: dir,
      deadline_utc: '2026-12-08T08:00:00Z',
      unattended: false,
    };

    // Official @google/adk LlmAgent + FunctionTool construction
    const adk = new GoogleAdkAdapter('gemini-2.5-flash');
    const agent = adk.buildAdkAgent(baseReq);
    expect(agent.name).toBe('r2_experimenter');

    // Official @modelcontextprotocol/sdk tool surface excludes human-only ops
    const mcpTools = createR2McpToolDefinitions();
    expect(mcpTools.some((t) => t.name === 'propose_task')).toBe(true);
    expect(mcpTools.some((t) => t.name.includes('approve') || t.name.includes('merge'))).toBe(false);

    // MockAdapter success & prompt injection denial
    const mock = new MockAdapter();
    const res = await (await mock.start(baseReq)).completion;
    expect(res.usage_quality).toBe('exact');

    const inj = new MockAdapter('mock-inj', { kind: 'prompt_injection' });
    await expect((await inj.start(baseReq)).completion).rejects.toThrow(/blocked/);

    // ManualAdapter roundtrip
    const manual = new ManualAdapter(dir);
    const promptFile = manual.exportPromptBundle(baseReq);
    expect(fs.existsSync(promptFile)).toBe(true);
    const resultFile = path.join(dir, `${baseReq.attempt_id}-result.json`);
    fs.writeFileSync(resultFile, JSON.stringify({ summary: 'Manual done', structured_findings: ['F1'] }));
    expect(manual.importResultFile(resultFile, baseReq.attempt_id).summary).toBe('Manual done');

    // Live ACP v1 JSON-RPC subprocess permission mediation (using official @agentclientprotocol/sdk PROTOCOL_VERSION)
    const script = path.join(dir, 'fake_acp.py');
    fs.writeFileSync(
      script,
      `import sys, json
for line in sys.stdin:
    msg = json.loads(line)
    m = msg.get("method")
    if m == "initialize":
        print(json.dumps({"jsonrpc":"2.0","id":msg["id"],"result":{"protocolVersion":1}}), flush=True)
    elif m == "session/new":
        print(json.dumps({"jsonrpc":"2.0","id":msg["id"],"result":{"sessionId":"s-1"}}), flush=True)
    elif m == "session/prompt":
        print(json.dumps({"jsonrpc":"2.0","id":99,"method":"session/request_permission","params":{"tool":"rm_rf_root"}}), flush=True)
        perm = json.loads(sys.stdin.readline())
        outcome = perm["result"]["outcome"]["outcome"]
        print(json.dumps({"jsonrpc":"2.0","method":"session/update","params":{"text":f"perm={outcome}"}}), flush=True)
        print(json.dumps({"jsonrpc":"2.0","id":msg["id"],"result":{"stopReason":"end_turn"}}), flush=True)
        break
`,
    );
    const acp = new AcpAdapter('acp-test', 'python3', [script]);
    await expect(acp.start({ ...baseReq, unattended: true })).rejects.toThrow(/Sleep Mode/);
    const handle = await acp.start(baseReq);
    const acpRes = await handle.completion;
    expect(acpRes.raw_output_redacted).toContain('perm=reject_once');
    expect(handle.events.some((e) => e.kind === 'tool_denied' && e.tool === 'rm_rf_root')).toBe(true);
    fs.rmSync(dir, { recursive: true, force: true });
  });
});

describe('R-2 Git, Literature, Science, Manuscript, Runtime, HTTP+SSE & TUI', () => {
  it('validates git worktrees, literature dedup, science claims, manuscript NFR-06, and TUI sanitizer', () => {
    const dir = makeTempDir('r2-dom-');
    const repoDir = path.join(dir, 'proj');
    const { repo, headCommit } = GitRepo.initResearchProject(
      repoDir,
      'prj-g',
      'Git Sprint',
      '2026-12-11T07:00:00Z',
      'Does caching help?',
    );
    const wt = path.join(dir, 'wt1');
    expect(repo.createTaskWorktree('alice', 'exp-01', headCommit, wt)).toBe('alice/exp-01');
    repo.removeWorktree(wt);

    const parsed = ArxivSource.parseAtomXml(
      `<feed><entry><id>http://arxiv.org/abs/2601.12345v1</id><published>2026-01-01</published><title>Adaptive Caching</title><summary>Test</summary><author><name>Jane</name></author></entry></feed>`,
    );
    expect(parsed[0]!.identifiers.arxiv).toBe('2601.12345v1');
    expect(
      checkDeduplication(
        [
          {
            id: 'pap-1',
            project_id: 'prj-g',
            identifiers: parsed[0]!.identifiers,
            title: parsed[0]!.title,
            authors: ['Jane'],
            year: 2026,
            venue: 'arXiv',
            abstract_text: 'Test',
            version_kind: 'preprint',
            linked_version_ids: [],
            bibliographic_status: 'verified',
            retraction_or_correction: null,
            retrievals: [],
            rights: openPublicRights('m1', 'arxiv', '2026-12-08T07:00:00Z'),
            review_completeness: 'unreviewed',
            sections_reviewed: [],
            sections_unreviewed: [],
            observations: [],
          },
        ],
        { ...parsed[0]!, identifiers: { ...parsed[0]!.identifiers, arxiv: '2601.12345v2' } },
      ).kind,
    ).toBe('version_link_candidate');
    expect(prepareVisibleBrowserHandoff('https://dl.acm.org/doi/1').allowed_in_sleep_mode).toBe(false);

    const now = '2026-12-08T07:00:00Z';
    const proto = freezeProtocol(
      {
        id: 'prt-1',
        project_id: 'prj-g',
        hypothesis_id: 'hyp-1',
        revision: 1,
        run_class: 'confirmatory',
        dataset_id: 'bench',
        dataset_sha256: sha256Bytes('d'),
        split_sha256: sha256Bytes('s'),
        baseline_ref: 'b1',
        primary_metric: 'accuracy',
        secondary_metrics: [],
        seeds: [42],
        stopping_rule: 'fixed',
        frozen: false,
        canonical_hash: sha256Bytes('draft'),
        approved_by: null,
        approved_at: null,
        test_set_leaked: false,
      },
      'mem-lead',
      now,
    );
    const run = {
      id: 'run-001',
      project_id: 'prj-g',
      attempt_id: 'att-1',
      hypothesis_id: 'hyp-1',
      protocol_id: proto.id,
      protocol_revision: 1,
      protocol_sha256: proto.canonical_hash,
      run_class: 'confirmatory' as const,
      git_commit: headCommit,
      dirty_tree: false,
      config_sha256: sha256Bytes('c'),
      dataset_manifest_sha256: proto.dataset_sha256,
      split_sha256: proto.split_sha256,
      environment_digest: 'env',
      seeds: [42],
      worker_id: 'w1',
      entrypoint: ['python3', 'eval.py'],
      exit_code: 0,
      started_at: now,
      ended_at: now,
      metrics: [
        {
          name: 'latency_p95',
          value: 43.2,
          missing_reason: null,
          unit: 'ms',
          split: 'validation',
          direction: 'minimize' as const,
          aggregation: 'p95',
          source_artifact_id: 'art-1',
          source_location: '/latency_p95',
        },
      ],
      artifacts: ['art-1'],
      execution_status: 'completed' as const,
      scientific_validity: 'valid_supported' as const,
      review_status: 'reviewed' as const,
      known_limitations: [],
      supersedes_run_id: null,
    };
    expect(validateExperimentRun(run, proto).protocol_matched).toBe(true);
    expect(verifyRecomputedMean([0.84, 0.86], 0.85)).toBeCloseTo(0.85);

    const claim = {
      id: 'claim-001',
      project_id: 'prj-g',
      revision: 1,
      text: 'Latency reduced under frozen setup.',
      claim_type: 'empirical' as const,
      scope_dataset: 'bench',
      scope_protocol_id: proto.id,
      scope_hardware: null,
      status: 'candidate' as const,
      evidence_links: [
        {
          evidence_type: 'experiment_run',
          evidence_id: run.id,
          artifact_id: 'art-1',
          artifact_sha256: sha256Bytes('m1'),
          location: '/latency_p95',
          relation: 'supports' as const,
        },
      ],
      limitations: [],
      review_state: 'pending' as const,
      reviewed_by: null,
      review_rationale: null,
      created_at: now,
    };
    validateClaimPromotion(claim, 'supported_with_scope', new Map([['art-1', sha256Bytes('m1')]]), 'Checked raw outputs');
    const promoted = { ...claim, status: 'supported_with_scope' as const };

    const sec = {
      id: 'results',
      title: 'Results',
      purpose: 'Report metrics',
      allowed_claim_ids: ['claim-001'],
      required_claim_ids: ['claim-001'],
      required_counterevidence_ids: ['run-002'],
      required_definitions: [],
      figure_ids: [],
      max_words: 200,
    };
    const okRep = validateAndCompileSection(
      sec,
      'Measured [[metric:run-001/latency_p95]] [[claim:claim-001]]. Counterevidence run-002 retained.',
      [promoted],
      [run],
      [],
    );
    expect(okRep.passed).toBe(true);
    expect(okRep.compiled_text).toContain('43.20 ms');

    const badRep = validateAndCompileSection(
      sec,
      'Our SOTA method gets 99.9% [@fake-2026] [[claim:claim-001]].',
      [promoted],
      [run],
      [],
    );
    expect(badRep.passed).toBe(false);
    expect(badRep.errors.length).toBeGreaterThanOrEqual(3);
    expect(badRep.editorial_warnings.length).toBeGreaterThanOrEqual(1);

    expect(propagateEvidenceInvalidation([promoted], 'art-1', sha256Bytes('changed'))).toEqual(['claim-001']);
    expect(sanitizeTerminalText('hi \x1b[31mRED\x1b[0m\x07')).toBe('hi RED');
    const ui = reduceUiState(createInitialUiState(), { type: 'trigger_emergency_stop' });
    expect(ui.effect.type).toBe('emergency_stop_project');
    fs.rmSync(dir, { recursive: true, force: true });
  });

  it('runs Coordinator Sleep Mode, Emergency Stop, Unix 0600 IPC, Authenticated HTTP+SSE, and Sandbox secret clearing', async () => {
    const dir = makeTempDir('r2-rt-');
    const clock = new FakeClock('2026-12-08T07:00:00.000Z');
    const now = clock.nowIso();
    const store = Store.open(path.join(dir, 'r2.db'));
    const cas = new ArtifactCas(path.join(dir, 'cas'), 10 * 1024 * 1024, store);
    const coord = new Coordinator(store, cas, clock);
    const pid = 'prj-rt';
    const cfg = conservativeProjectConfig(pid, 'Runtime E2E', '2026-12-11T07:00:00.000Z');
    coord.registerProject(
      {
        id: pid,
        name: 'Runtime E2E',
        repo_id: null,
        local_path: dir,
        common_branch: 'main',
        accepted_commit: 'c001',
        policy_hash: canonicalSha256(cfg.policy),
        coordinator_epoch: 1,
        state_revision: 1,
        dispatch_stopped: false,
        stop_reason: null,
        created_at: now,
      },
      cfg,
      {
        id: 'mem-lead',
        project_id: pid,
        external_identity: 'gh:lead',
        display_name: 'Lead',
        roles: ['lead'],
        status: 'active',
        joined_at: now,
      },
    );
    const human = Actors.human('mem-lead');
    coord.handleCommand(human, {
      schema_version: PROTOCOL_VERSION,
      project_id: pid,
      idempotency_key: 'w1',
      command: {
        type: 'register_worker',
        offer: {
          worker_id: 'wrk-1',
          project_id: pid,
          owner_member_id: 'mem-lead',
          labels: ['linux'],
          cpu_cores: 4,
          ram_bytes: 8_000_000_000,
          gpus: 0,
          disk_bytes: 50_000_000_000,
          allowed_task_kinds: ['experiment'],
          allowed_data_classes: ['public'],
          provider_adapters: ['mock'],
          max_concurrent_jobs: 2,
          active_jobs: 0,
          sandbox: 'rootless_container',
          sandbox_verified: true,
          state: 'online',
          last_heartbeat: now,
        },
      },
    });
    coord.handleCommand(human, {
      schema_version: PROTOCOL_VERSION,
      project_id: pid,
      idempotency_key: 'b1',
      command: {
        type: 'configure_budget',
        account: {
          id: 'acc-usd',
          project_id: pid,
          owner_member_id: null,
          scope: 'project',
          dimension: 'api_cost_usd_micros',
          limit_amount: 10_000_000,
          committed_actual: 0,
          active_reserved: 0,
          unreconciled_hold: 0,
          quality: 'exact',
          frozen_overrun: false,
          updated_at: now,
        },
      },
    });

    const task = {
      ...makeTask('EXP-1'),
      project_id: pid,
      snapshot: { accepted_commit: 'c001', spec_hash: sha256Bytes('s'), policy_hash: canonicalSha256(cfg.policy), protocol_id: null },
    };
    expect(
      coord.handleCommand(Actors.master('m1'), {
        schema_version: PROTOCOL_VERSION,
        project_id: pid,
        idempotency_key: 'p1',
        command: { type: 'propose_task', task },
      }).ok,
    ).toBe(true);
    const saved = store.getTask(task.id);
    const thash = taskApprovalPayloadHash(saved);
    // Master self-approve denied
    expect(
      coord.handleCommand(Actors.master('m1'), {
        schema_version: PROTOCOL_VERSION,
        project_id: pid,
        idempotency_key: 'bad-a',
        command: { type: 'approve_task', task_id: task.id, expected_task_revision: saved.revision, expected_payload_hash: thash, expires_in_secs: 3600 },
      }).error_code,
    ).toBe('permission_denied');
    // Human approves
    expect(
      coord.handleCommand(human, {
        schema_version: PROTOCOL_VERSION,
        project_id: pid,
        idempotency_key: 'good-a',
        command: { type: 'approve_task', task_id: task.id, expected_task_revision: saved.revision, expected_payload_hash: thash, expires_in_secs: 3600 },
      }).ok,
    ).toBe(true);

    // Bounded Sleep Plan + Emergency Stop
    const readyTask = store.getTask(task.id);
    const plan = {
      id: newId('slp'),
      project_id: pid,
      owner_member_id: 'mem-lead',
      accepted_commit: 'c001',
      policy_hash: canonicalSha256(cfg.policy),
      expires_at_utc: '2026-12-08T11:00:00.000Z',
      max_wall_seconds: 14400,
      tasks: [{ task_id: readyTask.id, task_revision: readyTask.revision, max_attempts: 1 }],
      max_api_cost_usd_micros: 5_000_000,
      max_gpu_seconds: 0,
      max_total_attempts: 2,
      allowed_workers: ['wrk-1'],
      allowed_adapter_accounts: ['mock'],
      allowed_effects: ['run_experiment'],
      forbidden_effects: ['push_main_or_merge'],
      on_blocked_task: 'pause_dependents',
      stop_on: ['revoked_or_expired'],
    };
    const phash = sleepPlanHash(plan);
    expect(
      coord.handleCommand(human, {
        schema_version: PROTOCOL_VERSION,
        project_id: pid,
        idempotency_key: 'slp-p',
        command: { type: 'propose_sleep_plan', plan },
      }).ok,
    ).toBe(true);
    const slpStart = coord.handleCommand(human, {
      schema_version: PROTOCOL_VERSION,
      project_id: pid,
      idempotency_key: 'slp-s',
      command: { type: 'start_sleep', plan_id: plan.id, expected_plan_hash: phash },
    });
    expect(slpStart.ok).toBe(true);

    // Emergency stop halts dispatch
    expect(
      coord.handleCommand(human, {
        schema_version: PROTOCOL_VERSION,
        project_id: pid,
        idempotency_key: 'stop-1',
        command: { type: 'stop', scope: { scope: 'project' }, reason: 'Emergency F12' },
      }).ok,
    ).toBe(true);
    expect(
      coord.handleCommand(Actors.worker('wrk-1'), {
        schema_version: PROTOCOL_VERSION,
        project_id: pid,
        idempotency_key: 'l-blocked',
        command: { type: 'acquire_lease', worker_id: 'wrk-1', task_id: task.id, lease_duration_secs: 60 },
      }).error_code,
    ).toBe('dispatch_stopped');
    expect(coord.buildMorningDigest(pid, String(slpStart.data.session_id)).final_state).toBe('stopped');

    // Unix 0600 IPC roundtrip
    const sock = path.join(dir, 'r2d.sock');
    const ipcSrv = new LocalIpcServer(sock, coord);
    await ipcSrv.start();
    const client = new LocalIpcClient(sock);
    expect(await client.send({ op: 'ping' })).toEqual({ kind: 'pong', protocol_version: 1 });
    await ipcSrv.close();

    // Authenticated Team HTTP + SSE server
    const token = coord.issueAuthToken(pid, 'human', 'mem-lead', ['*'], 24);
    const httpSrv = createTeamHttpServer(coord);
    await new Promise<void>((resolve) => httpSrv.listen(0, '127.0.0.1', () => resolve()));
    const addr = httpSrv.address();
    const port = typeof addr === 'object' && addr ? addr.port : 0;
    const unauth = await fetch(`http://127.0.0.1:${port}/v1/projects/${pid}/snapshot`);
    expect(unauth.status).toBe(401);
    const authed = await fetch(`http://127.0.0.1:${port}/v1/projects/${pid}/snapshot`, {
      headers: { authorization: `Bearer ${token}` },
    });
    expect(authed.status).toBe(200);
    const snapJson = (await authed.json()) as { project: { dispatch_stopped: boolean } };
    expect(snapJson.project.dispatch_stopped).toBe(true);
    await new Promise<void>((resolve) => httpSrv.close(() => resolve()));

    // Sandbox strips ambient secret env vars
    process.env.R2_TS_CANARY = 'TOP_SECRET_CANARY';
    const sb = new SupervisedLocalSandbox();
    expect(sb.isVerifiedIsolation()).toBe(false);
    const out = await sb.run(
      {
        entrypoint: [process.execPath, '-e', "console.log('ENV=' + (process.env.R2_TS_CANARY || 'MISSING'))"],
        workdir: dir,
        wall_timeout_ms: 5000,
        max_output_bytes: 4096,
        memory_limit_bytes: 256 * 1024 * 1024,
        cpu_cores: 1,
        allow_network: false,
      },
      new AbortController().signal,
      new SecretScanner(['TOP_SECRET_CANARY']),
    );
    expect(out.exit_code).toBe(0);
    expect(out.stdout_redacted).toContain('ENV=MISSING');

    store.close();
    fs.rmSync(dir, { recursive: true, force: true });
  });
});
