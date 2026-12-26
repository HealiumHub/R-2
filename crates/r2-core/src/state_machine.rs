use crate::error::DomainError;
use crate::id::{TaskId, Timestamp};
use crate::models::{SleepState, Task, TaskState};
use std::collections::{HashMap, HashSet, VecDeque};

/// Pure task state transition validator matching ARCHITECTURE.md §7.4 state diagram.
pub fn validate_task_transition(from: TaskState, to: TaskState) -> Result<(), DomainError> {
    let allowed = matches!(
        (from, to),
        (TaskState::Draft, TaskState::AwaitingApproval)
            | (TaskState::Draft, TaskState::Ready)
            | (TaskState::Draft, TaskState::Cancelled)
            | (TaskState::AwaitingApproval, TaskState::Ready)
            | (TaskState::AwaitingApproval, TaskState::Rejected)
            | (TaskState::AwaitingApproval, TaskState::Cancelled)
            | (TaskState::Ready, TaskState::Reserved)
            | (TaskState::Ready, TaskState::Cancelled)
            | (TaskState::Ready, TaskState::Blocked)
            | (TaskState::Reserved, TaskState::Running)
            | (TaskState::Reserved, TaskState::Ready)
            | (TaskState::Reserved, TaskState::Cancelled)
            | (TaskState::Running, TaskState::AwaitingReview)
            | (TaskState::Running, TaskState::Failed)
            | (TaskState::Running, TaskState::Blocked)
            | (TaskState::Running, TaskState::Cancelling)
            | (TaskState::Cancelling, TaskState::Cancelled)
            | (TaskState::Cancelling, TaskState::TerminationUnknown)
            | (TaskState::AwaitingReview, TaskState::Accepted)
            | (TaskState::AwaitingReview, TaskState::NeedsRevision)
            | (TaskState::NeedsRevision, TaskState::Draft)
            | (TaskState::Failed, TaskState::Ready)
            | (TaskState::Blocked, TaskState::Ready)
            | (TaskState::Blocked, TaskState::Cancelled)
    );
    if allowed {
        Ok(())
    } else {
        Err(DomainError::InvalidTransition {
            from: format!("{from:?}"),
            to: format!("{to:?}"),
            reason: "transition not allowed by R-2 task lifecycle (§7.4)".into(),
        })
    }
}

/// Applies a validated task transition with optimistic revision guard.
pub fn transition_task(
    task: &mut Task,
    expected_revision: u64,
    next_state: TaskState,
    now: Timestamp,
) -> Result<(), DomainError> {
    if task.revision != expected_revision {
        return Err(DomainError::StaleRevision {
            expected: expected_revision,
            actual: task.revision,
        });
    }
    validate_task_transition(task.state, next_state)?;
    if task.state == TaskState::Failed
        && next_state == TaskState::Ready
        && task.attempts_used >= task.retry_policy.max_attempts
    {
        return Err(DomainError::InvalidTransition {
            from: format!("{:?}", task.state),
            to: format!("{next_state:?}"),
            reason: format!(
                "retry ceiling reached ({}/{})",
                task.attempts_used, task.retry_policy.max_attempts
            ),
        });
    }
    task.state = next_state;
    task.revision += 1;
    task.updated_at = now;
    Ok(())
}

/// Pure Sleep Mode state transition validator matching ARCHITECTURE.md §13.3.
pub fn validate_sleep_transition(from: SleepState, to: SleepState) -> Result<(), DomainError> {
    let allowed = matches!(
        (from, to),
        (SleepState::Interactive, SleepState::Proposed)
            | (SleepState::Proposed, SleepState::Armed)
            | (SleepState::Proposed, SleepState::Interactive)
            | (SleepState::Armed, SleepState::Running)
            | (SleepState::Armed, SleepState::Stopping)
            | (SleepState::Running, SleepState::Paused)
            | (SleepState::Running, SleepState::Completed)
            | (SleepState::Running, SleepState::Stopping)
            | (SleepState::Paused, SleepState::Stopping)
            | (SleepState::Paused, SleepState::Running)
            | (SleepState::Stopping, SleepState::Stopped)
            | (SleepState::Stopping, SleepState::TerminationUnknown)
            | (SleepState::Completed, SleepState::Interactive)
            | (SleepState::Stopped, SleepState::Interactive)
            | (SleepState::TerminationUnknown, SleepState::Interactive)
    );
    if allowed {
        Ok(())
    } else {
        Err(DomainError::InvalidTransition {
            from: format!("{from:?}"),
            to: format!("{to:?}"),
            reason: "transition not allowed by Sleep Mode state machine (§13.3)".into(),
        })
    }
}

/// Validates that a task graph is acyclic and all dependencies exist (§7.1).
/// Returns a deterministic topological order of task IDs.
pub fn validate_task_dag(tasks: &[Task]) -> Result<Vec<TaskId>, DomainError> {
    let ids: HashSet<&TaskId> = tasks.iter().map(|t| &t.id).collect();
    let mut indegree: HashMap<&TaskId, usize> = HashMap::with_capacity(tasks.len());
    let mut dependents: HashMap<&TaskId, Vec<&TaskId>> = HashMap::with_capacity(tasks.len());

    for t in tasks {
        indegree.entry(&t.id).or_insert(0);
        for dep in &t.depends_on {
            if !ids.contains(dep) {
                return Err(DomainError::MissingDependency(format!(
                    "task {} depends on missing task {}",
                    t.id, dep
                )));
            }
            if dep == &t.id {
                return Err(DomainError::DependencyCycle(t.id.to_string()));
            }
            *indegree.entry(&t.id).or_insert(0) += 1;
            dependents.entry(dep).or_default().push(&t.id);
        }
    }

    let mut ready: Vec<&TaskId> = indegree
        .iter()
        .filter(|&(_, &deg)| deg == 0)
        .map(|(&id, _)| id)
        .collect();
    ready.sort();
    let mut queue: VecDeque<&TaskId> = ready.into_iter().collect();
    let mut order = Vec::with_capacity(tasks.len());

    while let Some(curr) = queue.pop_front() {
        order.push(curr.clone());
        if let Some(children) = dependents.get(curr) {
            let mut newly_ready = Vec::new();
            for &child in children {
                let deg = indegree.get_mut(child).expect("child indegree exists");
                *deg -= 1;
                if *deg == 0 {
                    newly_ready.push(child);
                }
            }
            newly_ready.sort();
            for child in newly_ready {
                queue.push_back(child);
            }
        }
    }

    if order.len() != tasks.len() {
        let cycle_node = indegree
            .into_iter()
            .find(|&(_, deg)| deg > 0)
            .map(|(id, _)| id.to_string())
            .unwrap_or_else(|| "unknown".into());
        return Err(DomainError::DependencyCycle(cycle_node));
    }

    Ok(order)
}

/// Transparent weighted priority score for deadline-aware sprint planning (§7.2).
#[derive(Clone, Debug, PartialEq)]
pub struct TaskPlanScore {
    pub task_id: TaskId,
    pub score: f64,
    pub fits_before_reserve: bool,
    pub rationale: String,
}

#[derive(Clone, Copy, Debug)]
pub struct PlannerWeights {
    pub information_gain: f64,
    pub critical_path: f64,
    pub methodological_necessity: f64,
    pub research_taste_fit: f64,
    pub normalized_cost: f64,
    pub normalized_wall_time: f64,
    pub uncertainty_risk: f64,
}

impl Default for PlannerWeights {
    fn default() -> Self {
        Self {
            information_gain: 1.0,
            critical_path: 1.5,
            methodological_necessity: 2.5, // Required controls outrank optional novelty (§7.2)
            research_taste_fit: 0.75,
            normalized_cost: 0.8,
            normalized_wall_time: 0.8,
            uncertainty_risk: 0.6,
        }
    }
}

/// Evaluates candidate ready tasks against the sprint deadline minus verification reserve (§7.2).
pub fn plan_sprint_tasks(
    tasks: &[Task],
    now: Timestamp,
    deadline_utc: Timestamp,
    reserve_minutes: u64,
    weights: PlannerWeights,
) -> Result<Vec<TaskPlanScore>, DomainError> {
    let _topo = validate_task_dag(tasks)?;
    let cutoff = deadline_utc - chrono::Duration::minutes(reserve_minutes as i64);
    let remaining_secs = (cutoff - now).num_seconds().max(0) as u64;

    // Count downstream dependents as critical-path unblocking proxy.
    let mut downstream: HashMap<&TaskId, usize> = HashMap::new();
    for t in tasks {
        for dep in &t.depends_on {
            *downstream.entry(dep).or_insert(0) += 1;
        }
    }

    let max_wall = tasks
        .iter()
        .map(|t| t.resources.wall_seconds)
        .max()
        .unwrap_or(1)
        .max(1) as f64;
    let max_cost = tasks
        .iter()
        .filter_map(|t| t.budget_ceiling.api_cost_usd_micros.map(|c| c.0))
        .max()
        .unwrap_or(1)
        .max(1) as f64;

    let mut scores = Vec::with_capacity(tasks.len());
    for t in tasks {
        let fits = t.resources.wall_seconds <= remaining_secs;
        let is_control = !t.is_discretionary;
        let method_need = if is_control { 1.0 } else { 0.25 };
        let crit = (*downstream.get(&t.id).unwrap_or(&0) as f64).min(4.0) / 4.0;
        let norm_wall = (t.resources.wall_seconds as f64) / max_wall;
        let norm_cost = t
            .budget_ceiling
            .api_cost_usd_micros
            .map(|c| (c.0 as f64) / max_cost)
            .unwrap_or(0.5);
        let uncertainty = if t.budget_ceiling.api_cost_usd_micros.is_none() {
            0.8
        } else {
            0.2
        };

        let score = weights.information_gain * 0.7
            + weights.critical_path * crit
            + weights.methodological_necessity * method_need
            + weights.research_taste_fit * 0.5
            - weights.normalized_cost * norm_cost
            - weights.normalized_wall_time * norm_wall
            - weights.uncertainty_risk * uncertainty;

        let rationale = format!(
            "control={}, downstream={}, wall={}s/{}s_rem, score={:.2}",
            is_control,
            downstream.get(&t.id).copied().unwrap_or(0),
            t.resources.wall_seconds,
            remaining_secs,
            score
        );

        scores.push(TaskPlanScore {
            task_id: t.id.clone(),
            score,
            fits_before_reserve: fits,
            rationale,
        });
    }

    scores.sort_by(|a, b| {
        b.fits_before_reserve
            .cmp(&a.fits_before_reserve)
            .then_with(|| b.score.total_cmp(&a.score))
    });
    Ok(scores)
}
