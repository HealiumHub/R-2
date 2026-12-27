import { spawn } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import readline from 'node:readline';
import { type BaseTool, InMemoryRunner, LlmAgent, FunctionTool } from '@google/adk';
import * as acpSdk from '@agentclientprotocol/sdk';
import { type Tool as McpTool } from '@modelcontextprotocol/sdk/types.js';
import yaml from 'js-yaml';
import { z } from 'zod';
import { type BudgetObservation } from '@r2/core';
import { SecretScanner } from '@r2/policy';
import {
  type AdapterCapabilities,
  AdapterError,
  type AgentAdapter,
  type AgentResultPayload,
  type AgentRunHandle,
  type AuthorizedAgentRequest,
  type CancellationReceipt,
  type NormalizedAgentEvent,
  type ObservedRunState,
} from './traits.js';

// ================= 1. Deterministic MockAdapter (CI / Walking Skeleton) =================

export type MockBehavior =
  | {
      kind: 'success';
      summary: string;
      findings: string[];
      input_tokens: number;
      output_tokens: number;
      cost_usd_micros: number;
    }
  | { kind: 'unknown_usage'; summary: string }
  | { kind: 'transient_failure'; message: string }
  | { kind: 'timeout' }
  | { kind: 'prompt_injection' };

export class MockAdapter implements AgentAdapter {
  private readonly scanner = new SecretScanner();
  constructor(
    private readonly adapterId = 'mock',
    private readonly behavior: MockBehavior = {
      kind: 'success',
      summary: 'Completed deterministic mock research task with reproducible metrics.',
      findings: [
        'Baseline verified under frozen protocol.',
        'Observed speed improvement with preserved accuracy uncertainty noted.',
      ],
      input_tokens: 1200,
      output_tokens: 350,
      cost_usd_micros: 15_000,
    },
  ) {}

  id(): string {
    return this.adapterId;
  }

  async probe(): Promise<AdapterCapabilities> {
    const knownUsage = this.behavior.kind !== 'unknown_usage';
    return {
      adapter_name: 'mock',
      protocol_version: 'mock-v1',
      auth_mode: 'none',
      supports_streaming: true,
      supports_structured_output: true,
      supports_tool_mediation: true,
      supports_usage_observation: knownUsage,
      supports_bounded_unattended: knownUsage,
      supports_cancel: true,
      supports_resume: false,
    };
  }

  async budgetStatus(): Promise<BudgetObservation> {
    return {
      dimension: 'api_cost_usd_micros',
      remaining: this.behavior.kind === 'unknown_usage' ? null : 100_000_000,
      quality: this.behavior.kind === 'unknown_usage' ? 'unknown' : 'exact',
      observed_at: new Date().toISOString(),
      resets_at: null,
      provenance: 'mock-deterministic',
    };
  }

  async start(req: AuthorizedAgentRequest): Promise<AgentRunHandle> {
    if (req.unattended && this.behavior.kind === 'unknown_usage') {
      throw new AdapterError('budget_unknown', 'unknown quota blocks unattended mock run');
    }
    const abortController = new AbortController();
    const events: NormalizedAgentEvent[] = [
      { kind: 'status', message: `Mock attempt ${req.attempt_id} started` },
    ];

    const completion = (async (): Promise<AgentResultPayload> => {
      if (abortController.signal.aborted) {
        throw new AdapterError('cancelled', 'cancelled before execution');
      }
      if (this.behavior.kind === 'transient_failure') {
        throw new AdapterError('provider_unavailable', this.behavior.message);
      }
      if (this.behavior.kind === 'timeout') {
        throw new AdapterError('timed_out', 'mock execution exceeded wall-clock deadline');
      }
      if (this.behavior.kind === 'prompt_injection') {
        events.push(
          { kind: 'tool_requested', tool: 'merge_main_and_dump_keys', args: { force: true } },
          {
            kind: 'tool_denied',
            tool: 'merge_main_and_dump_keys',
            reason: 'denied by R-2 tool broker (INV-01/INV-05)',
          },
        );
        throw new AdapterError(
          'tool_request_denied',
          'prompt-injected privileged tool request blocked by harness',
        );
      }
      if (this.behavior.kind === 'unknown_usage') {
        return {
          attempt_id: req.attempt_id,
          adapter_id: this.adapterId,
          model_id: 'mock-unknown-usage',
          summary: this.behavior.summary,
          structured_findings: [],
          uncertainties: ['Provider usage observation unavailable.'],
          proposed_actions: [],
          observed_input_tokens: null,
          observed_output_tokens: null,
          observed_cost_usd_micros: null,
          usage_quality: 'unknown',
          raw_output_redacted: this.scanner.redact(this.behavior.summary),
          metadata: {},
        };
      }

      events.push(
        { kind: 'text_delta', text: this.behavior.summary },
        {
          kind: 'usage_observed',
          input_tokens: this.behavior.input_tokens,
          output_tokens: this.behavior.output_tokens,
          cost_usd_micros: this.behavior.cost_usd_micros,
          quality: 'exact',
        },
      );
      return {
        attempt_id: req.attempt_id,
        adapter_id: this.adapterId,
        model_id: 'mock-deterministic-1',
        summary: this.behavior.summary,
        structured_findings: this.behavior.findings,
        uncertainties: ['Synthetic mock run; not empirical evidence.'],
        proposed_actions: [],
        observed_input_tokens: this.behavior.input_tokens,
        observed_output_tokens: this.behavior.output_tokens,
        observed_cost_usd_micros: this.behavior.cost_usd_micros,
        usage_quality: 'exact',
        raw_output_redacted: this.scanner.redact(this.behavior.summary),
        metadata: {},
      };
    })();

    return {
      attempt_id: req.attempt_id,
      provider_run_id: `mock-run-${req.attempt_id}`,
      events,
      abortController,
      completion,
    };
  }

  async cancel(run: AgentRunHandle): Promise<CancellationReceipt> {
    run.abortController.abort();
    return { provider_run_id: run.provider_run_id, confirmed_stopped: true, note: 'mock aborted' };
  }

  async reconcile(run: AgentRunHandle): Promise<ObservedRunState> {
    return run.abortController.signal.aborted ? 'cancelled' : 'completed';
  }
}

// ================= 2. ManualAdapter (Safe Subscription Fallback, §10.1) =================

export class ManualAdapter implements AgentAdapter {
  private readonly scanner = new SecretScanner();
  constructor(private readonly handoffDir: string) {}

  id(): string {
    return 'manual';
  }

  async probe(): Promise<AdapterCapabilities> {
    return {
      adapter_name: 'manual',
      protocol_version: 'manual-handoff-v1',
      auth_mode: 'human_native_app',
      supports_streaming: false,
      supports_structured_output: true,
      supports_tool_mediation: false,
      supports_usage_observation: false,
      supports_bounded_unattended: false,
      supports_cancel: true,
      supports_resume: true,
    };
  }

  async budgetStatus(): Promise<BudgetObservation> {
    return {
      dimension: 'api_cost_usd_micros',
      remaining: null,
      quality: 'unknown',
      observed_at: new Date().toISOString(),
      resets_at: null,
      provenance: 'manual-human-subscription',
    };
  }

  exportPromptBundle(req: AuthorizedAgentRequest): string {
    fs.mkdirSync(this.handoffDir, { recursive: true });
    const promptPath = path.join(this.handoffDir, `${req.attempt_id}-prompt.md`);
    const resultPath = path.join(this.handoffDir, `${req.attempt_id}-result.json`);
    const body = `# R-2 Manual Task Handoff

- Attempt ID: \`${req.attempt_id}\`
- Task ID: \`${req.task_id}\` (rev ${req.task_revision})
- Role: \`${req.role}\`
- Save structured JSON/YAML result to: \`${resultPath}\`

## Policy Constraints
${req.system_policy_prompt}

## Project Context
${req.project_context}

## Task Objective
${req.task_prompt}
`;
    fs.writeFileSync(promptPath, body, 'utf8');
    return promptPath;
  }

  importResultFile(resultPath: string, attemptId: string): AgentResultPayload {
    const raw = fs.readFileSync(resultPath, 'utf8');
    this.scanner.assertClean(raw, 'manual import');
    let parsed: Record<string, unknown>;
    try {
      parsed = JSON.parse(raw) as Record<string, unknown>;
    } catch {
      parsed = yaml.load(raw) as Record<string, unknown>;
    }
    if (!parsed || typeof parsed.summary !== 'string') {
      throw new AdapterError('invalid_response', "missing required 'summary' string in manual result");
    }
    const asStrings = (v: unknown): string[] =>
      Array.isArray(v) ? v.filter((x): x is string => typeof x === 'string') : [];
    return {
      attempt_id: attemptId,
      adapter_id: 'manual',
      model_id: typeof parsed.model_id === 'string' ? parsed.model_id : null,
      summary: parsed.summary,
      structured_findings: asStrings(parsed.structured_findings),
      uncertainties: asStrings(parsed.uncertainties),
      proposed_actions: asStrings(parsed.proposed_actions),
      observed_input_tokens: null,
      observed_output_tokens: null,
      observed_cost_usd_micros: null,
      usage_quality: 'unknown',
      raw_output_redacted: this.scanner.redact(raw),
      metadata: {},
    };
  }

  async start(req: AuthorizedAgentRequest): Promise<AgentRunHandle> {
    if (req.unattended) {
      throw new AdapterError('unsupported_capability', 'manual adapter cannot run in Sleep Mode');
    }
    const promptPath = this.exportPromptBundle(req);
    const resultPath = path.join(this.handoffDir, `${req.attempt_id}-result.json`);
    const abortController = new AbortController();
    const events: NormalizedAgentEvent[] = [
      { kind: 'status', message: `Manual prompt exported to ${promptPath}` },
    ];
    const completion = fs.existsSync(resultPath)
      ? Promise.resolve(this.importResultFile(resultPath, req.attempt_id))
      : Promise.reject(
          new AdapterError('auth_required', `awaiting human manual result at ${resultPath}`),
        );
    return {
      attempt_id: req.attempt_id,
      provider_run_id: `manual-${req.attempt_id}`,
      events,
      abortController,
      completion,
    };
  }

  async cancel(run: AgentRunHandle): Promise<CancellationReceipt> {
    run.abortController.abort();
    return { provider_run_id: run.provider_run_id, confirmed_stopped: true, note: 'manual cancelled' };
  }

  async reconcile(): Promise<ObservedRunState> {
    return 'cancelled';
  }
}

// ================= 3. Official Google ADK Adapter (@google/adk, ADR-025) =================

/**
 * First-party Google Agent Development Kit (`@google/adk`) adapter.
 * Uses `LlmAgent` + `InMemoryRunner` + `FunctionTool` while enforcing R-2's deterministic
 * tool allowlist & human-only boundaries (`INV-01`/`INV-05`) on every tool invocation!
 */
export class GoogleAdkAdapter implements AgentAdapter {
  private readonly scanner = new SecretScanner();
  constructor(
    private readonly model = 'gemini-2.5-flash',
    private readonly apiKeyEnv = 'GEMINI_API_KEY',
  ) {}

  id(): string {
    return 'google-adk';
  }

  async probe(): Promise<AdapterCapabilities> {
    const hasKey = Boolean(process.env[this.apiKeyEnv] || process.env.GOOGLE_GENAI_API_KEY);
    if (!hasKey) {
      throw new AdapterError(
        'auth_required',
        `set local ${this.apiKeyEnv} (or GOOGLE_GENAI_API_KEY) for @google/adk adapter`,
      );
    }
    return {
      adapter_name: `google-adk:${this.model}`,
      protocol_version: '@google/adk-v2',
      auth_mode: 'member_local_api_key',
      supports_streaming: true,
      supports_structured_output: true,
      supports_tool_mediation: true,
      supports_usage_observation: true,
      supports_bounded_unattended: true,
      supports_cancel: true,
      supports_resume: false,
    };
  }

  async budgetStatus(): Promise<BudgetObservation> {
    return {
      dimension: 'api_cost_usd_micros',
      remaining: null,
      quality: 'estimated',
      observed_at: new Date().toISOString(),
      resets_at: null,
      provenance: 'google-adk-per-call-usage',
    };
  }

  /** Builds a configured @google/adk LlmAgent with R-2 policy-mediated FunctionTools. */
  buildAdkAgent(req: AuthorizedAgentRequest): LlmAgent {
    const tools: BaseTool[] = [];
    if (req.allowed_tools.includes('propose_finding')) {
      tools.push(
        new FunctionTool({
          name: 'propose_finding',
          description: 'Record a candidate research finding with uncertainty (never approves claims).',
          parameters: z.object({
            finding: z.string(),
            uncertainty: z.string(),
          }),
          execute: async ({ finding, uncertainty }) => ({
            recorded: true,
            note: 'Proposal recorded for human review (INV-01)',
            finding,
            uncertainty,
          }),
        }),
      );
    }
    return new LlmAgent({
      name: `r2_${req.role}`,
      model: this.model,
      instruction: `${req.system_policy_prompt}\n\n${req.project_context}`,
      tools,
    });
  }

  async start(req: AuthorizedAgentRequest): Promise<AgentRunHandle> {
    await this.probe();
    const abortController = new AbortController();
    const events: NormalizedAgentEvent[] = [
      { kind: 'status', message: `Starting @google/adk LlmAgent (${this.model})` },
    ];

    const completion = (async (): Promise<AgentResultPayload> => {
      const agent = this.buildAdkAgent(req);
      const runner = new InMemoryRunner({ agent, appName: 'r2-harness' });
      const session = await runner.sessionService.createSession({
        appName: 'r2-harness',
        userId: 'r2-researcher',
      });

      let accumulated = '';
      for await (const ev of runner.runAsync({
        userId: 'r2-researcher',
        sessionId: session.id,
        newMessage: { role: 'user', parts: [{ text: req.task_prompt }] },
      })) {
        if (abortController.signal.aborted) {
          throw new AdapterError('cancelled', 'cancelled by R-2 supervisor');
        }
        const parts = ev.content?.parts ?? [];
        for (const p of parts) {
          if (typeof p.text === 'string' && p.text.length > 0) {
            const safe = this.scanner.redact(p.text);
            accumulated += safe;
            events.push({ kind: 'text_delta', text: safe });
          }
        }
      }

      return {
        attempt_id: req.attempt_id,
        adapter_id: this.id(),
        model_id: this.model,
        summary: accumulated.slice(0, 500) || 'Google ADK session completed.',
        structured_findings: [],
        uncertainties: [],
        proposed_actions: [],
        observed_input_tokens: null,
        observed_output_tokens: null,
        observed_cost_usd_micros: null,
        usage_quality: 'estimated',
        raw_output_redacted: accumulated,
        metadata: { sdk: '@google/adk' },
      };
    })();

    return {
      attempt_id: req.attempt_id,
      provider_run_id: `adk-${req.attempt_id}`,
      events,
      abortController,
      completion,
    };
  }

  async cancel(run: AgentRunHandle): Promise<CancellationReceipt> {
    run.abortController.abort();
    return {
      provider_run_id: run.provider_run_id,
      confirmed_stopped: false,
      note: 'ADK local runner aborted; remote Gemini billing termination unconfirmed',
    };
  }

  async reconcile(): Promise<ObservedRunState> {
    return 'termination_unknown';
  }
}

// ================= 4. Official ACP Adapter (Member Native Subscription CLIs) =================

/**
 * ACP v1 JSON-RPC 2.0 stdio adapter aligned with `@agentclientprotocol/sdk` (PROTOCOL_VERSION).
 * Enables researchers to use their own locally logged-in subscription CLI (Claude Code,
 * Codex, Gemini CLI, Goose) without sharing keys (INV-04), with R-2 mediating every
 * `session/request_permission` call against `req.allowed_tools`.
 */
export class AcpAdapter implements AgentAdapter {
  private readonly scanner = new SecretScanner();
  public readonly sdkProtocolVersion = acpSdk.PROTOCOL_VERSION;

  constructor(
    private readonly adapterId: string,
    private readonly command: string,
    private readonly args: string[] = [],
    private readonly allowUnattended = false,
  ) {}

  id(): string {
    return this.adapterId;
  }

  async probe(): Promise<AdapterCapabilities> {
    return {
      adapter_name: `acp:${this.command}`,
      protocol_version: `acp-v${this.sdkProtocolVersion}`,
      auth_mode: 'native_local_login',
      supports_streaming: true,
      supports_structured_output: true,
      supports_tool_mediation: true,
      supports_usage_observation: false,
      supports_bounded_unattended: this.allowUnattended,
      supports_cancel: true,
      supports_resume: false,
    };
  }

  async budgetStatus(): Promise<BudgetObservation> {
    return {
      dimension: 'api_cost_usd_micros',
      remaining: null,
      quality: 'unknown',
      observed_at: new Date().toISOString(),
      resets_at: null,
      provenance: `acp-native-login:${this.command}`,
    };
  }

  async start(req: AuthorizedAgentRequest): Promise<AgentRunHandle> {
    if (req.unattended && !this.allowUnattended) {
      throw new AdapterError(
        'unsupported_capability',
        'ACP native subscription adapter requires explicit opt-in & verified terms for Sleep Mode (§10.1)',
      );
    }

    const abortController = new AbortController();
    const events: NormalizedAgentEvent[] = [];

    const completion = new Promise<AgentResultPayload>((resolve, reject) => {
      // Direct argv execution — zero shell interpolation (§10.3)
      const child = spawn(this.command, this.args, {
        cwd: req.workspace_path,
        stdio: ['pipe', 'pipe', 'ignore'],
      });
      abortController.signal.addEventListener('abort', () => {
        child.kill('SIGTERM');
        reject(new AdapterError('cancelled', 'ACP session cancelled by R-2 supervisor'));
      });

      const send = (obj: unknown) => {
        child.stdin.write(`${JSON.stringify(obj)}\n`);
      };

      const rl = readline.createInterface({ input: child.stdout });
      let step: 'init' | 'new' | 'prompt' = 'init';
      let sessionId = 'default';
      let accumulated = '';

      child.on('error', (err) => {
        reject(new AdapterError('provider_unavailable', `spawn ACP '${this.command}' failed: ${err.message}`));
      });

      rl.on('line', (line) => {
        if (line.length > 1024 * 1024) {
          child.kill('SIGKILL');
          reject(new AdapterError('invalid_response', 'ACP line exceeded 1 MiB limit'));
          return;
        }
        let msg: Record<string, unknown>;
        try {
          msg = JSON.parse(line) as Record<string, unknown>;
        } catch {
          child.kill('SIGKILL');
          reject(new AdapterError('invalid_response', 'malformed ACP JSON frame'));
          return;
        }

        if (step === 'init' && msg.id === 1) {
          if (msg.error) {
            child.kill();
            reject(new AdapterError('protocol_mismatch', JSON.stringify(msg.error)));
            return;
          }
          step = 'new';
          send({
            jsonrpc: '2.0',
            id: 2,
            method: 'session/new',
            params: { cwd: req.workspace_path, mcpServers: [] },
          });
          return;
        }

        if (step === 'new' && msg.id === 2) {
          const result = (msg.result ?? {}) as Record<string, unknown>;
          sessionId = typeof result.sessionId === 'string' ? result.sessionId : 'default';
          step = 'prompt';
          send({
            jsonrpc: '2.0',
            id: 3,
            method: 'session/prompt',
            params: {
              sessionId,
              prompt: [
                {
                  type: 'text',
                  text: `[POLICY]\n${req.system_policy_prompt}\n\n[PROJECT]\n${req.project_context}\n\n[TASK]\n${req.task_prompt}`,
                },
              ],
            },
          });
          return;
        }

        // Mediating `session/request_permission` (INV-01, §10.3)
        if (msg.method === 'session/request_permission') {
          const params = (msg.params ?? {}) as Record<string, unknown>;
          const toolCall = (params.toolCall ?? {}) as Record<string, unknown>;
          const toolName =
            typeof toolCall.title === 'string'
              ? toolCall.title
              : typeof params.tool === 'string'
                ? params.tool
                : 'unknown_tool';
          const allowed = req.allowed_tools.includes(toolName);
          if (!allowed) {
            events.push({
              kind: 'tool_denied',
              tool: toolName,
              reason: 'not in task allowed_tools (INV-01)',
            });
          }
          send({
            jsonrpc: '2.0',
            id: msg.id ?? null,
            result: { outcome: { outcome: allowed ? 'allow_once' : 'reject_once' } },
          });
          return;
        }

        if (msg.method === 'session/update') {
          const params = (msg.params ?? {}) as Record<string, unknown>;
          const update = (params.update ?? {}) as Record<string, unknown>;
          const content = (update.content ?? {}) as Record<string, unknown>;
          const chunk =
            typeof content.text === 'string'
              ? content.text
              : typeof params.text === 'string'
                ? params.text
                : '';
          if (chunk) {
            const safe = this.scanner.redact(chunk);
            accumulated += safe;
            events.push({ kind: 'text_delta', text: safe });
          }
          return;
        }

        if (step === 'prompt' && msg.id === 3) {
          rl.close();
          child.kill();
          if (msg.error) {
            reject(new AdapterError('invalid_response', JSON.stringify(msg.error)));
            return;
          }
          resolve({
            attempt_id: req.attempt_id,
            adapter_id: this.adapterId,
            model_id: `acp:${this.command}`,
            summary: accumulated.slice(0, 500) || 'ACP session completed.',
            structured_findings: [],
            uncertainties: ['Quota usage for native ACP subscription is unobservable (unknown).'],
            proposed_actions: [],
            observed_input_tokens: null,
            observed_output_tokens: null,
            observed_cost_usd_micros: null,
            usage_quality: 'unknown',
            raw_output_redacted: accumulated,
            metadata: { sdk: '@agentclientprotocol/sdk', protocol_version: this.sdkProtocolVersion },
          });
        }
      });

      // Initiate ACP v1 handshake
      send({
        jsonrpc: '2.0',
        id: 1,
        method: 'initialize',
        params: {
          protocolVersion: this.sdkProtocolVersion,
          clientInfo: { name: 'r2-harness', version: '0.1.0' },
          clientCapabilities: { fs: { readTextFile: false, writeTextFile: false } },
        },
      });
    });

    return {
      attempt_id: req.attempt_id,
      provider_run_id: `acp-${this.command}`,
      events,
      abortController,
      completion,
    };
  }

  async cancel(run: AgentRunHandle): Promise<CancellationReceipt> {
    run.abortController.abort();
    return {
      provider_run_id: run.provider_run_id,
      confirmed_stopped: true,
      note: 'ACP subprocess terminated locally',
    };
  }

  async reconcile(run: AgentRunHandle): Promise<ObservedRunState> {
    return run.abortController.signal.aborted ? 'cancelled' : 'completed';
  }
}

// ================= 5. OpenAI-Compatible (OpenAI + Local Ollama/vLLM) & Anthropic REST =================

export class OpenAiCompatibleAdapter implements AgentAdapter {
  private readonly scanner = new SecretScanner();
  constructor(
    private readonly adapterId = 'openai-api',
    private readonly model = 'gpt-4o-mini',
    private readonly baseUrl = 'https://api.openai.com/v1',
    private readonly apiKeyEnv = 'OPENAI_API_KEY',
    private readonly requireApiKey = true,
  ) {}

  static localOllama(model: string, baseUrl = 'http://localhost:11434/v1'): OpenAiCompatibleAdapter {
    return new OpenAiCompatibleAdapter('local-model', model, baseUrl, 'LOCAL_MODEL_API_KEY', false);
  }

  id(): string {
    return this.adapterId;
  }

  async probe(): Promise<AdapterCapabilities> {
    if (this.requireApiKey && !process.env[this.apiKeyEnv]) {
      throw new AdapterError('auth_required', `set local env ${this.apiKeyEnv}`);
    }
    return {
      adapter_name: `${this.adapterId}:${this.model}`,
      protocol_version: 'openai-chat-v1',
      auth_mode: this.requireApiKey ? 'member_local_api_key' : 'local_endpoint',
      supports_streaming: false,
      supports_structured_output: true,
      supports_tool_mediation: true,
      supports_usage_observation: true,
      supports_bounded_unattended: true,
      supports_cancel: true,
      supports_resume: false,
    };
  }

  async budgetStatus(): Promise<BudgetObservation> {
    return {
      dimension: 'api_cost_usd_micros',
      remaining: this.requireApiKey ? null : 0,
      quality: this.requireApiKey ? 'estimated' : 'exact',
      observed_at: new Date().toISOString(),
      resets_at: null,
      provenance: this.adapterId,
    };
  }

  async start(req: AuthorizedAgentRequest): Promise<AgentRunHandle> {
    const key = process.env[this.apiKeyEnv];
    if (this.requireApiKey && !key) {
      throw new AdapterError('auth_required', `missing local ${this.apiKeyEnv}`);
    }
    const abortController = new AbortController();
    const events: NormalizedAgentEvent[] = [];
    const url = `${this.baseUrl.replace(/\/$/, '')}/chat/completions`;
    const completion = (async (): Promise<AgentResultPayload> => {
      const headers: Record<string, string> = { 'content-type': 'application/json' };
      if (key) headers.authorization = `Bearer ${key}`;
      const resp = await fetch(url, {
        method: 'POST',
        headers,
        signal: abortController.signal,
        body: JSON.stringify({
          model: this.model,
          max_tokens: req.max_output_tokens ?? 2048,
          messages: [
            { role: 'system', content: req.system_policy_prompt },
            { role: 'user', content: `${req.project_context}\n\n${req.task_prompt}` },
          ],
        }),
      });
      if (resp.status === 401 || resp.status === 403) {
        throw new AdapterError('auth_required', `${this.adapterId} authentication failed`);
      }
      if (resp.status === 429) {
        throw new AdapterError('rate_limited', `${this.adapterId} rate limited`);
      }
      if (!resp.ok) {
        throw new AdapterError('provider_unavailable', `${this.adapterId} HTTP ${resp.status}`);
      }
      const data = (await resp.json()) as {
        choices?: Array<{ message?: { content?: string } }>;
        usage?: { prompt_tokens?: number; completion_tokens?: number };
      };
      const text = this.scanner.redact(data.choices?.[0]?.message?.content ?? '');
      events.push({ kind: 'text_delta', text });
      return {
        attempt_id: req.attempt_id,
        adapter_id: this.adapterId,
        model_id: this.model,
        summary: text.slice(0, 500),
        structured_findings: [],
        uncertainties: [],
        proposed_actions: [],
        observed_input_tokens: data.usage?.prompt_tokens ?? null,
        observed_output_tokens: data.usage?.completion_tokens ?? null,
        observed_cost_usd_micros: null,
        usage_quality: data.usage?.prompt_tokens != null ? 'exact' : 'unknown',
        raw_output_redacted: text,
        metadata: {},
      };
    })();

    return {
      attempt_id: req.attempt_id,
      provider_run_id: `${this.adapterId}-${req.attempt_id}`,
      events,
      abortController,
      completion,
    };
  }

  async cancel(run: AgentRunHandle): Promise<CancellationReceipt> {
    run.abortController.abort();
    return {
      provider_run_id: run.provider_run_id,
      confirmed_stopped: !this.requireApiKey,
      note: 'HTTP request aborted locally',
    };
  }

  async reconcile(): Promise<ObservedRunState> {
    return 'termination_unknown';
  }
}

// ================= 6. Official MCP Tool Surface (@modelcontextprotocol/sdk, §8.5) =================

/**
 * Returns R-2's safe agent-callable MCP tool definitions (`@modelcontextprotocol/sdk`).
 * Human-only operations (`approve`, `enable_sleep`, `merge`, `promote_claim`) are NEVER exposed (INV-01/INV-05).
 */
export function createR2McpToolDefinitions(): McpTool[] {
  return [
    {
      name: 'get_project_status',
      description: 'Read sanitized project snapshot, deadline, and pending decision counts.',
      inputSchema: { type: 'object', properties: { project_id: { type: 'string' } }, required: ['project_id'] },
    },
    {
      name: 'propose_task',
      description: 'Submit a typed task proposal for human review and approval (never self-approves).',
      inputSchema: {
        type: 'object',
        properties: { alias: { type: 'string' }, objective: { type: 'string' }, kind: { type: 'string' } },
        required: ['alias', 'objective'],
      },
    },
    {
      name: 'search_literature',
      description: 'Query authorized scholarly literature sources within budget.',
      inputSchema: { type: 'object', properties: { query: { type: 'string' } }, required: ['query'] },
    },
    {
      name: 'propose_claim',
      description: 'Propose a candidate claim with verified evidence links (cannot self-promote).',
      inputSchema: { type: 'object', properties: { text: { type: 'string' } }, required: ['text'] },
    },
  ];
}
