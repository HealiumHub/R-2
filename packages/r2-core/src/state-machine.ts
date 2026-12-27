import { DomainError } from './error.js';
import type { IsoTimestamp } from './id.js';
import type { SleepState, Task, TaskState } from './models.js';

const LEGAL_TASK_TRANSITIONS: Record<TaskState, TaskState[]> = {
  draft: ['awaiting_approval', 'ready', 'cancelled'],
  awaiting_approval: ['ready', 'rejected', 'cancelled'],
  ready: ['reserved', 'cancelled', 'blocked'],
  reserved: ['running', 'ready', 'cancelled'],
  running: ['awaiting_review', 'failed', 'blocked', 'cancelling'],
  cancelling: ['cancelled', 'termination_unknown'],
  awaiting_review: ['accepted', 'needs_revision'],
  needs_revision: ['draft'],
  failed: ['ready'],
  blocked: ['ready', 'cancelled'],
  accepted: [],
  rejected: [],
  cancelled: [],
  termination_unknown: [],
};

export function validateTaskTransition(from: TaskState, to: TaskState): void {
  if (!LEGAL_TASK_TRANSITIONS[from].includes(to)) {
    throw new DomainError(
      'invalid_transition',
      `transition ${from} -> ${to} is not allowed by R-2 task lifecycle (§7.4)`,
    );
  }
}

export function transitionTask(
  task: Task,
  expectedRevision: number,
  nextState: TaskState,
  now: IsoTimestamp,
): Task {
  if (task.revision !== expectedRevision) {
    throw new DomainError(
      'stale_revision',
      `expected task revision ${expectedRevision}, actual ${task.revision}`,
    );
  }
  validateTaskTransition(task.state, nextState);
  if (
    task.state === 'failed' &&
    nextState === 'ready' &&
    task.attempts_used >= task.retry_policy.max_attempts
  ) {
    throw new DomainError(
      'invalid_transition',
      `retry ceiling reached (${task.attempts_used}/${task.retry_policy.max_attempts})`,
    );
  }
  return {
    ...task,
    state: nextState,
    revision: task.revision + 1,
    updated_at: now,
  };
}

const LEGAL_SLEEP_TRANSITIONS: Record<SleepState, SleepState[]> = {
  interactive: ['proposed'],
  proposed: ['armed', 'interactive'],
  armed: ['running', 'stopping'],
  running: ['paused', 'completed', 'stopping'],
  paused: ['stopping', 'running'],
  stopping: ['stopped', 'termination_unknown'],
  completed: ['interactive'],
  stopped: ['interactive'],
  termination_unknown: ['interactive'],
};

export function validateSleepTransition(from: SleepState, to: SleepState): void {
  if (!LEGAL_SLEEP_TRANSITIONS[from].includes(to)) {
    throw new DomainError(
      'invalid_transition',
      `sleep transition ${from} -> ${to} not allowed (§13.3)`,
    );
  }
}

/** Validates task graph is acyclic and all dependencies exist (§7.1). Returns deterministic topo order. */
export function validateTaskDag(tasks: Task[]): string[] {
  const ids = new Set(tasks.map((t) => t.id));
  const indegree = new Map<string, number>();
  const dependents = new Map<string, string[]>();

  for (const t of tasks) {
    indegree.set(t.id, indegree.get(t.id) ?? 0);
    for (const dep of t.depends_on) {
      if (!ids.has(dep)) {
        throw new DomainError('validation_failed', `task ${t.id} depends on missing task ${dep}`);
      }
      if (dep === t.id) {
        throw new DomainError('validation_failed', `dependency cycle detected involving ${t.id}`);
      }
      indegree.set(t.id, (indegree.get(t.id) ?? 0) + 1);
      const list = dependents.get(dep) ?? [];
      list.push(t.id);
      dependents.set(dep, list);
    }
  }

  const queue = [...indegree.entries()]
    .filter(([, deg]) => deg === 0)
    .map(([id]) => id)
    .sort();
  const order: string[] = [];

  while (queue.length > 0) {
    const curr = queue.shift()!;
    order.push(curr);
    const children = dependents.get(curr) ?? [];
    const newlyReady: string[] = [];
    for (const child of children) {
      const deg = (indegree.get(child) ?? 1) - 1;
      indegree.set(child, deg);
      if (deg === 0) newlyReady.push(child);
    }
    newlyReady.sort();
    queue.push(...newlyReady);
  }

  if (order.length !== tasks.length) {
    const cycleId = [...indegree.entries()].find(([, deg]) => deg > 0)?.[0] ?? 'unknown';
    throw new DomainError('validation_failed', `dependency cycle detected involving ${cycleId}`);
  }
  return order;
}

export interface TaskPlanScore {
  task_id: string;
  score: number;
  fits_before_reserve: boolean;
  rationale: string;
}

/** Transparent weighted sprint planner respecting verification reserve (§7.2). */
export function planSprintTasks(
  tasks: Task[],
  nowIso: IsoTimestamp,
  deadlineIso: IsoTimestamp,
  reserveMinutes = 480,
): TaskPlanScore[] {
  validateTaskDag(tasks);
  const cutoffMs = Date.parse(deadlineIso) - reserveMinutes * 60_000;
  const remainingSecs = Math.max(0, Math.floor((cutoffMs - Date.parse(nowIso)) / 1000));

  const downstream = new Map<string, number>();
  for (const t of tasks) {
    for (const dep of t.depends_on) {
      downstream.set(dep, (downstream.get(dep) ?? 0) + 1);
    }
  }

  const maxWall = Math.max(1, ...tasks.map((t) => t.resources.wall_seconds));
  const maxCost = Math.max(
    1,
    ...tasks.map((t) => t.budget_ceiling.api_cost_usd_micros ?? 0),
  );

  return tasks
    .map((t) => {
      const fits = t.resources.wall_seconds <= remainingSecs;
      const isControl = !t.is_discretionary;
      const methodNeed = isControl ? 1.0 : 0.25;
      const crit = Math.min(4, downstream.get(t.id) ?? 0) / 4;
      const normWall = t.resources.wall_seconds / maxWall;
      const normCost =
        t.budget_ceiling.api_cost_usd_micros != null
          ? t.budget_ceiling.api_cost_usd_micros / maxCost
          : 0.5;
      const uncertainty = t.budget_ceiling.api_cost_usd_micros == null ? 0.8 : 0.2;
      const score =
        1.0 * 0.7 +
        1.5 * crit +
        2.5 * methodNeed +
        0.75 * 0.5 -
        0.8 * normCost -
        0.8 * normWall -
        0.6 * uncertainty;
      return {
        task_id: t.id,
        score,
        fits_before_reserve: fits,
        rationale: `control=${isControl}, downstream=${downstream.get(t.id) ?? 0}, wall=${t.resources.wall_seconds}s/${remainingSecs}s_rem`,
      };
    })
    .sort((a, b) => {
      if (a.fits_before_reserve !== b.fits_before_reserve) {
        return a.fits_before_reserve ? -1 : 1;
      }
      return b.score - a.score;
    });
}
