import type {
  BudgetObservation,
  IsoTimestamp,
  ObservationQuality,
  UsdMicros,
} from '@r2/core';

export interface AdapterCapabilities {
  adapter_name: string;
  protocol_version: string;
  auth_mode: string;
  supports_streaming: boolean;
  supports_structured_output: boolean;
  supports_tool_mediation: boolean;
  supports_usage_observation: boolean;
  supports_bounded_unattended: boolean;
  supports_cancel: boolean;
  supports_resume: boolean;
}

export type AdapterErrorKind =
  | 'auth_required'
  | 'access_denied'
  | 'unsupported_capability'
  | 'rate_limited'
  | 'quota_exhausted'
  | 'budget_unknown'
  | 'provider_unavailable'
  | 'invalid_response'
  | 'context_too_large'
  | 'tool_request_denied'
  | 'timed_out'
  | 'cancelled'
  | 'termination_unknown'
  | 'protocol_mismatch'
  | 'internal_error';

export class AdapterError extends Error {
  public readonly kind: AdapterErrorKind;
  constructor(kind: AdapterErrorKind, message: string) {
    super(message);
    this.name = 'AdapterError';
    this.kind = kind;
  }
  isRetryable(): boolean {
    return (
      this.kind === 'rate_limited' ||
      this.kind === 'provider_unavailable' ||
      this.kind === 'timed_out'
    );
  }
}

export type SpecialistRole =
  | 'master'
  | 'literature_researcher'
  | 'scientific_ideator'
  | 'methodologist'
  | 'engineer'
  | 'experimenter'
  | 'analyst'
  | 'skeptic_reviewer'
  | 'scientific_writer'
  | 'manuscript_editor'
  | 'reproducer';

export interface AuthorizedAgentRequest {
  attempt_id: string;
  task_id: string;
  task_revision: number;
  lease_id: string;
  fence_token: number;
  role: SpecialistRole;
  system_policy_prompt: string;
  project_context: string;
  task_prompt: string;
  allowed_tools: string[];
  allowed_write_paths: string[];
  workspace_path: string;
  max_output_tokens?: number;
  deadline_utc: IsoTimestamp;
  unattended: boolean;
}

export type NormalizedAgentEvent =
  | { kind: 'status'; message: string }
  | { kind: 'text_delta'; text: string }
  | { kind: 'tool_requested'; tool: string; args: Record<string, unknown> }
  | { kind: 'tool_denied'; tool: string; reason: string }
  | {
      kind: 'usage_observed';
      input_tokens: number | null;
      output_tokens: number | null;
      cost_usd_micros: UsdMicros | null;
      quality: ObservationQuality;
    }
  | { kind: 'warning'; message: string };

export interface AgentResultPayload {
  attempt_id: string;
  adapter_id: string;
  model_id: string | null;
  summary: string;
  structured_findings: string[];
  uncertainties: string[];
  proposed_actions: string[];
  observed_input_tokens: number | null;
  observed_output_tokens: number | null;
  observed_cost_usd_micros: UsdMicros | null;
  usage_quality: ObservationQuality;
  raw_output_redacted: string;
  metadata: Record<string, unknown>;
}

export interface AgentRunHandle {
  attempt_id: string;
  provider_run_id: string;
  events: NormalizedAgentEvent[];
  abortController: AbortController;
  completion: Promise<AgentResultPayload>;
}

export interface CancellationReceipt {
  provider_run_id: string;
  confirmed_stopped: boolean;
  note: string;
}

export type ObservedRunState =
  | 'running'
  | 'completed'
  | 'cancelled'
  | 'failed'
  | 'termination_unknown';

export interface AgentAdapter {
  id(): string;
  probe(): Promise<AdapterCapabilities>;
  budgetStatus(): Promise<BudgetObservation>;
  start(req: AuthorizedAgentRequest): Promise<AgentRunHandle>;
  cancel(run: AgentRunHandle): Promise<CancellationReceipt>;
  reconcile(run: AgentRunHandle): Promise<ObservedRunState>;
}
