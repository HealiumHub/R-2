import {
  type ArtifactManifest,
  type BudgetAccount,
  budgetAvailable,
  type IsoTimestamp,
  newId,
  type PacketImpact,
  type Project,
  type ProjectConfig,
  type R2Event,
  type ReviewPacket,
  type Sha256Hex,
  type Task,
} from '@r2/core';
import { checkRightsGate } from '@r2/policy';
import type { AgentResultPayload, SpecialistRole } from './traits.js';

export interface LayeredContext {
  policy_layer: string;
  project_layer: string;
  task_layer: string;
  recent_state_layer: string;
  supplied_artifact_ids: string[];
}

/** Layered, RightsGate-filtered context assembly (§8.4, INV-11). */
export function assembleLayeredContext(
  project: Project,
  config: ProjectConfig,
  role: SpecialistRole,
  objective: string,
  recentEvents: R2Event[],
  candidateArtifacts: Array<{ manifest: ArtifactManifest; snippet: string }>,
  externalModel: boolean,
): LayeredContext {
  const policy_layer = [
    `ROLE: ${role}`,
    'IMMUTABLE INVARIANTS:',
    '- Model output is an untrusted proposal, never an approval or privilege grant (INV-01/INV-05).',
    '- Preserve all negative, null, and contradictory results (INV-08).',
    '- Separate facts, interpretation, recommendation, and uncertainty; never invent numbers or citations (INV-07/INV-09).',
  ].join('\n');

  const project_layer = [
    `Project: ${project.name} (${project.id})`,
    `Accepted Commit: ${project.accepted_commit}`,
    `Policy Hash: ${project.policy_hash}`,
    `Taste Prefer: ${JSON.stringify(config.research_taste.prefer)}`,
    `Taste Avoid: ${JSON.stringify(config.research_taste.avoid)}`,
  ].join('\n');

  const supplied_artifact_ids: string[] = [];
  const taskParts = [`Objective: ${objective}`];
  const boundary = externalModel ? 'external_model_processing' : 'local_read';
  for (const item of candidateArtifacts) {
    try {
      checkRightsGate(item.manifest.rights, boundary);
      supplied_artifact_ids.push(item.manifest.id);
      taskParts.push(
        `Artifact ${item.manifest.id} (${item.manifest.media_type}):\n${item.snippet.slice(0, 2000)}`,
      );
    } catch {
      taskParts.push(
        `Artifact ${item.manifest.id} [OMITTED BY RIGHTSGATE: ${item.manifest.rights.classification}]`,
      );
    }
  }

  const recentLines = recentEvents
    .slice(-10)
    .map((e) => `#${e.sequence} [${e.event_type}] ${e.correlation_id} (${e.occurred_at})`);

  return {
    policy_layer,
    project_layer,
    task_layer: taskParts.join('\n\n'),
    recent_state_layer: recentLines.length ? recentLines.join('\n') : 'No recent durable events.',
    supplied_artifact_ids,
  };
}

/** Deterministic "what happened while I was away?" recap from durable events (§8.1, §9.3). */
export function synthesizeAwayRecap(
  project: Project,
  eventsSinceLastSeen: R2Event[],
  pendingPackets: ReviewPacket[],
  budgetAccounts: BudgetAccount[],
): string {
  const lines = [
    `Project '${project.name}' (rev ${project.state_revision}, commit ${project.accepted_commit})`,
  ];
  if (project.dispatch_stopped) {
    lines.push(`ALERT: Emergency stop active (${project.stop_reason ?? 'unspecified'})`);
  }
  lines.push(`Durable events since last seen: ${eventsSinceLastSeen.length}`);
  for (const ev of eventsSinceLastSeen.slice(0, 8)) {
    lines.push(`  - seq #${ev.sequence}: ${ev.event_type} (corr=${ev.correlation_id})`);
  }
  const critical = pendingPackets.filter((p) => p.state === 'pending' && p.impact === 'critical').length;
  const standard = pendingPackets.filter((p) => p.state === 'pending' && p.impact === 'standard').length;
  lines.push(`Pending decisions: ${critical} critical, ${standard} standard`);
  for (const acc of budgetAccounts) {
    const rem = budgetAvailable(acc);
    lines.push(
      `Budget [${acc.dimension}]: remaining=${rem ?? 'UNKNOWN'} (quality=${acc.quality}, actual=${acc.committed_actual}, reserved=${acc.active_reserved}, hold=${acc.unreconciled_hold})`,
    );
  }
  return lines.join('\n');
}

/** Synthesizes a concise plain-English ReviewPacket from specialist output (§9.2). */
export function synthesizeReviewPacket(
  projectId: string,
  task: Task,
  result: AgentResultPayload,
  impact: PacketImpact,
  approvalPayloadHash: Sha256Hex | null,
  detailsRefs: string[],
  now: IsoTimestamp,
): ReviewPacket {
  const bullets =
    result.structured_findings.length > 0
      ? result.structured_findings.slice(0, 5)
      : [result.summary];
  const uncertainties = [...result.uncertainties];
  if (result.usage_quality === 'unknown') {
    uncertainties.push('Provider usage/cost observation was Unknown.');
  }
  return {
    id: newId('rev'),
    project_id: projectId,
    task_id: task.id,
    owner_member_id: task.owner_member_id,
    impact,
    read_time_minutes_estimate: 3,
    objective: task.objective,
    summary: bullets,
    what_changed: result.summary,
    why_it_matters: `Specialist completed ${task.kind} task ${task.alias} (rev ${task.revision}).`,
    key_evidence: [],
    uncertainties,
    options: [
      { id: 'accept', label: 'Accept result and continue', cost_estimate: null },
      { id: 'revise', label: 'Request revision', cost_estimate: null },
    ],
    recommendation: 'accept',
    required_action:
      impact === 'critical'
        ? 'approve_or_reject'
        : impact === 'standard'
          ? 'acknowledge_or_review'
          : 'none',
    approval_payload_hash: approvalPayloadHash,
    details_refs: detailsRefs,
    state: 'pending',
    revision: 1,
    created_at: now,
    reviewed_at: null,
    reviewed_by: null,
    review_rationale: null,
  };
}
