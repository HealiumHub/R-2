import React, { useState } from 'react';
import { Box, render, Text, useApp, useInput } from 'ink';
import type { R2Event } from '@r2/core';
import type { ProjectSnapshot } from '@r2/protocol';

export type Screen = 'home' | 'status' | 'evidence' | 'team' | 'budget' | 'sleep' | 'emergency_stop';

export interface ChatMessage {
  sender: string;
  text: string;
}

export interface UiState {
  screen: Screen;
  snapshot: ProjectSnapshot | null;
  chat: ChatMessage[];
  input_buffer: string;
  selected_packet_idx: number;
  status_banner: string;
}

export function createInitialUiState(snapshot: ProjectSnapshot | null = null): UiState {
  return {
    screen: 'home',
    snapshot,
    chat: [
      {
        sender: 'Master',
        text: 'Connected to R-2 harness. Use [1]-[5] views, [!] Emergency Stop, or [q] Quit.',
      },
    ],
    input_buffer: '',
    selected_packet_idx: 0,
    status_banner: snapshot
      ? `Synced rev ${snapshot.project.state_revision} (cursor #${snapshot.event_cursor})`
      : 'Disconnected',
  };
}

export type UiAction =
  | { type: 'switch_screen'; screen: Screen }
  | { type: 'snapshot_loaded'; snapshot: ProjectSnapshot }
  | { type: 'event_received'; event: R2Event }
  | { type: 'approve_selected_packet' }
  | { type: 'reject_selected_packet' }
  | { type: 'trigger_emergency_stop' };

export type UiEffect =
  | { type: 'none' }
  | { type: 'approve_packet'; packet_id: string; revision: number }
  | { type: 'reject_packet'; packet_id: string; revision: number }
  | { type: 'emergency_stop_project' };

/** Strips untrusted ANSI escape sequences and control characters before terminal rendering (§17.1). */
export function sanitizeTerminalText(input: string): string {
  // Remove CSI/OSC ANSI escapes and non-printable control chars (except \n, \t)
  // eslint-disable-next-line no-control-regex
  return input
    .replace(/\x1b\[[0-?]*[ -/]*[@-~]/g, '')
    .replace(/\x1b\][^\x07]*\x07/g, '')
    .replace(/[\x00-\x08\x0b\x0c\x0e-\x1f\x7f]/g, '');
}

/** Pure deterministic MVU reducer (§17.4). */
export function reduceUiState(state: UiState, action: UiAction): { state: UiState; effect: UiEffect } {
  const pending = (state.snapshot?.review_packets ?? []).filter((p) => p.state === 'pending');

  switch (action.type) {
    case 'switch_screen':
      return { state: { ...state, screen: action.screen }, effect: { type: 'none' } };
    case 'snapshot_loaded':
      return {
        state: {
          ...state,
          snapshot: action.snapshot,
          status_banner: `Synced rev ${action.snapshot.project.state_revision} (cursor #${action.snapshot.event_cursor})`,
        },
        effect: { type: 'none' },
      };
    case 'event_received': {
      const nextChat = [
        ...state.chat,
        {
          sender: 'Event',
          text: sanitizeTerminalText(
            `#${action.event.sequence} ${action.event.event_type} (${action.event.correlation_id})`,
          ),
        },
      ].slice(-150);
      return { state: { ...state, chat: nextChat }, effect: { type: 'none' } };
    }
    case 'approve_selected_packet': {
      const pkt = pending[state.selected_packet_idx];
      if (!pkt) return { state, effect: { type: 'none' } };
      return {
        state: { ...state, status_banner: `Approving ${pkt.id} (rev ${pkt.revision})` },
        effect: { type: 'approve_packet', packet_id: pkt.id, revision: pkt.revision },
      };
    }
    case 'reject_selected_packet': {
      const pkt = pending[state.selected_packet_idx];
      if (!pkt) return { state, effect: { type: 'none' } };
      return {
        state: { ...state, status_banner: `Rejecting ${pkt.id} (rev ${pkt.revision})` },
        effect: { type: 'reject_packet', packet_id: pkt.id, revision: pkt.revision },
      };
    }
    case 'trigger_emergency_stop':
      return {
        state: {
          ...state,
          screen: 'emergency_stop',
          status_banner: 'EMERGENCY STOP REQUESTED (deterministic, no LLM)',
        },
        effect: { type: 'emergency_stop_project' },
      };
  }
}

interface AppProps {
  initialSnapshot: ProjectSnapshot;
  onEffect: (effect: UiEffect) => ProjectSnapshot | null;
}

const R2App: React.FC<AppProps> = ({ initialSnapshot, onEffect }) => {
  const { exit } = useApp();
  const [state, setState] = useState<UiState>(() => createInitialUiState(initialSnapshot));

  const dispatch = (action: UiAction) => {
    setState((prev) => {
      const { state: next, effect } = reduceUiState(prev, action);
      if (effect.type !== 'none') {
        const refreshed = onEffect(effect);
        if (refreshed) {
          return {
            ...next,
            snapshot: refreshed,
            status_banner: `Synced rev ${refreshed.project.state_revision} (stopped=${refreshed.project.dispatch_stopped})`,
          };
        }
      }
      return next;
    });
  };

  useInput((input, key) => {
    if (input === 'q' || (key.ctrl && input === 'c')) {
      exit();
      return;
    }
    if (key.escape || input === '0') dispatch({ type: 'switch_screen', screen: 'home' });
    else if (input === '1') dispatch({ type: 'switch_screen', screen: 'status' });
    else if (input === '2') dispatch({ type: 'switch_screen', screen: 'evidence' });
    else if (input === '3') dispatch({ type: 'switch_screen', screen: 'team' });
    else if (input === '4') dispatch({ type: 'switch_screen', screen: 'budget' });
    else if (input === '5') dispatch({ type: 'switch_screen', screen: 'sleep' });
    else if (input === '!' || input === 'S') dispatch({ type: 'trigger_emergency_stop' });
    else if (input === 'a') dispatch({ type: 'approve_selected_packet' });
    else if (input === 'r') dispatch({ type: 'reject_selected_packet' });
  });

  const snap = state.snapshot;
  const mode = snap?.project.dispatch_stopped
    ? 'STOPPED'
    : snap?.sleep_sessions.some((s) => s.state === 'running')
      ? 'SLEEP_RUNNING'
      : 'INTERACTIVE';

  const pending = (snap?.review_packets ?? []).filter((p) => p.state === 'pending');

  return (
    <Box flexDirection="column" padding={1}>
      <Box borderStyle="round" borderColor={mode === 'STOPPED' ? 'red' : 'cyan'} paddingX={1}>
        <Text bold color={mode === 'STOPPED' ? 'red' : 'cyan'}>
          {snap
            ? `R-2 | project: ${sanitizeTerminalText(snap.project.name)} | rev: ${snap.project.state_revision} | commit: ${snap.project.accepted_commit.slice(0, 8)} | mode: ${mode}`
            : 'R-2 | Disconnected'}
        </Text>
      </Box>

      <Box borderStyle="single" flexDirection="column" paddingX={1} marginY={1}>
        {state.screen === 'home' && (
          <>
            <Text bold>MASTER CONVERSATION</Text>
            {state.chat.slice(-8).map((m, i) => (
              <Text key={i}>{`${m.sender}: ${sanitizeTerminalText(m.text)}`}</Text>
            ))}
            <Box marginTop={1} flexDirection="column">
              <Text bold color="yellow">
                {pending.length > 0
                  ? `DECISION REQUIRED (${pending.length} pending) — [a] Approve [r] Reject`
                  : 'No pending decisions.'}
              </Text>
              {pending[0] && (
                <Text>{`[${pending[0].impact}] ${sanitizeTerminalText(pending[0].objective)}`}</Text>
              )}
            </Box>
          </>
        )}

        {state.screen === 'status' && (
          <>
            <Text bold>STATUS & TASK QUEUE [1]</Text>
            {(snap?.tasks ?? []).map((t) => (
              <Text key={t.id}>{`${t.alias} [${t.kind}] rev=${t.revision} state=${t.state} — ${sanitizeTerminalText(t.objective)}`}</Text>
            ))}
          </>
        )}

        {state.screen === 'evidence' && (
          <>
            <Text bold>EVIDENCE [2]</Text>
            <Text>{`Hypotheses: ${snap?.hypotheses.length ?? 0} | Protocols: ${snap?.protocols.length ?? 0} | Runs: ${snap?.experiment_runs.length ?? 0} | Claims: ${snap?.claims.length ?? 0} | Papers: ${snap?.papers.length ?? 0}`}</Text>
          </>
        )}

        {state.screen === 'team' && (
          <>
            <Text bold>TEAM & WORKERS [3]</Text>
            {(snap?.members ?? []).map((m) => (
              <Text key={m.id}>{`Member ${m.id} (${m.display_name}) roles=[${m.roles.join(',')}] status=${m.status}`}</Text>
            ))}
            {(snap?.workers ?? []).map((w) => (
              <Text key={w.worker_id}>{`Worker ${w.worker_id} state=${w.state} sandbox=${w.sandbox}(verified=${w.sandbox_verified})`}</Text>
            ))}
          </>
        )}

        {state.screen === 'budget' && (
          <>
            <Text bold>BUDGET LEDGER [4]</Text>
            {(snap?.budget_accounts ?? []).length === 0 ? (
              <Text>No budgets configured (unset until human approval).</Text>
            ) : (
              snap!.budget_accounts.map((a) => (
                <Text key={a.id}>{`${a.id} [${a.dimension}] limit=${a.limit_amount} actual=${a.committed_actual} reserved=${a.active_reserved} hold=${a.unreconciled_hold} quality=${a.quality}`}</Text>
              ))
            )}
          </>
        )}

        {state.screen === 'sleep' && (
          <>
            <Text bold>SLEEP MODE [5]</Text>
            <Text>Bounded preauthorized execution (default OFF).</Text>
            {(snap?.sleep_sessions ?? []).map((s) => (
              <Text key={s.id}>{`Session ${s.id} state=${s.state} expires=${s.expires_at_utc}`}</Text>
            ))}
          </>
        )}

        {state.screen === 'emergency_stop' && (
          <>
            <Text bold color="red">EMERGENCY STOP [!]</Text>
            <Text>{`Dispatch Stopped: ${snap?.project.dispatch_stopped} | Reason: ${snap?.project.stop_reason ?? 'none'} | Epoch: ${snap?.project.coordinator_epoch}`}</Text>
          </>
        )}
      </Box>

      <Box>
        <Text>
          [0] Home [1] Status [2] Evidence [3] Team [4] Budget [5] Sleep{' '}
        </Text>
        <Text bold color="red">[!] EMERGENCY STOP</Text>
        <Text>{` | [q] Quit | ${state.status_banner}`}</Text>
      </Box>
    </Box>
  );
};

export async function runInkTui(
  initialSnapshot: ProjectSnapshot,
  onEffect: (effect: UiEffect) => ProjectSnapshot | null,
): Promise<void> {
  const inst = render(React.createElement(R2App, { initialSnapshot, onEffect }));
  await inst.waitUntilExit();
}
