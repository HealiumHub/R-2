use crossterm::{
    event::{self, Event as TermEvent, KeyCode, KeyEventKind},
    execute,
    terminal::{disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen},
};
use r2_core::*;
use r2_protocol::ProjectSnapshot;
use ratatui::{
    backend::CrosstermBackend,
    layout::{Constraint, Direction, Layout},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, List, ListItem, Paragraph, Wrap},
    Frame, Terminal,
};
use std::io;
use std::time::Duration;

/// Screens matching ARCHITECTURE.md §17.2.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Screen {
    Home,
    Status,
    Evidence,
    Team,
    Budget,
    Sleep,
    EmergencyStop,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChatMessage {
    pub sender: String,
    pub text: String,
}

/// Pure UI state separated from authoritative domain state (§17.4).
#[derive(Clone, Debug)]
pub struct UiState {
    pub screen: Screen,
    pub snapshot: Option<ProjectSnapshot>,
    pub chat: Vec<ChatMessage>,
    pub input_buffer: String,
    pub selected_packet_idx: usize,
    pub status_banner: String,
    pub should_quit: bool,
}

impl Default for UiState {
    fn default() -> Self {
        Self {
            screen: Screen::Home,
            snapshot: None,
            chat: vec![ChatMessage {
                sender: "Master".into(),
                text: "Connected to R-2 harness. Ask a question, inspect F1-F5 views, or press F12 for deterministic Emergency Stop.".into(),
            }],
            input_buffer: String::new(),
            selected_packet_idx: 0,
            status_banner: "Ready".into(),
            should_quit: false,
        }
    }
}

#[derive(Clone, Debug)]
pub enum UiAction {
    SwitchScreen(Screen),
    SnapshotLoaded(Box<ProjectSnapshot>),
    EventReceived(Event),
    InputChar(char),
    InputBackspace,
    SubmitInput,
    SelectNextPacket,
    SelectPrevPacket,
    ApproveSelectedPacket,
    RejectSelectedPacket,
    TriggerEmergencyStop,
    Quit,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UiEffect {
    None,
    SendUserMessage(String),
    ApprovePacket {
        packet_id: ReviewPacketId,
        revision: u64,
    },
    RejectPacket {
        packet_id: ReviewPacketId,
        revision: u64,
    },
    EmergencyStopProject,
}

/// Strips untrusted ANSI escape sequences and control characters before terminal rendering (§17.1).
pub fn sanitize_terminal_text(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\x1b' {
            // Skip CSI / OSC sequences safely
            if chars.peek() == Some(&'[') {
                chars.next();
                for next in chars.by_ref() {
                    if ('@'..='~').contains(&next) {
                        break;
                    }
                }
            }
            continue;
        }
        if c.is_control() && c != '\n' && c != '\t' {
            continue;
        }
        out.push(c);
    }
    out
}

/// Deterministic, headless-testable state reducer (§17.4).
pub fn reduce(state: &mut UiState, action: UiAction) -> UiEffect {
    match action {
        UiAction::SwitchScreen(s) => {
            state.screen = s;
            UiEffect::None
        }
        UiAction::SnapshotLoaded(snap) => {
            state.status_banner = format!(
                "Synced rev {} (cursor #{})",
                snap.project.state_revision, snap.event_cursor
            );
            state.snapshot = Some(*snap);
            UiEffect::None
        }
        UiAction::EventReceived(ev) => {
            state.chat.push(ChatMessage {
                sender: "Event".into(),
                text: sanitize_terminal_text(&format!(
                    "#{} {} ({})",
                    ev.sequence, ev.event_type, ev.correlation_id
                )),
            });
            if state.chat.len() > 200 {
                state.chat.drain(0..50);
            }
            UiEffect::None
        }
        UiAction::InputChar(c) => {
            if !c.is_control() {
                state.input_buffer.push(c);
            }
            UiEffect::None
        }
        UiAction::InputBackspace => {
            state.input_buffer.pop();
            UiEffect::None
        }
        UiAction::SubmitInput => {
            let msg = state.input_buffer.trim().to_string();
            state.input_buffer.clear();
            if msg.is_empty() {
                return UiEffect::None;
            }
            let safe = sanitize_terminal_text(&msg);
            state.chat.push(ChatMessage {
                sender: "Human".into(),
                text: safe.clone(),
            });
            UiEffect::SendUserMessage(safe)
        }
        UiAction::SelectNextPacket => {
            let count = pending_packets(state).len();
            if count > 0 {
                state.selected_packet_idx = (state.selected_packet_idx + 1) % count;
            }
            UiEffect::None
        }
        UiAction::SelectPrevPacket => {
            let count = pending_packets(state).len();
            if count > 0 {
                state.selected_packet_idx = (state.selected_packet_idx + count - 1) % count;
            }
            UiEffect::None
        }
        UiAction::ApproveSelectedPacket => {
            if let Some(pkt) = pending_packets(state).get(state.selected_packet_idx) {
                let id = pkt.id.clone();
                let rev = pkt.revision;
                state.status_banner = format!("Submitting approval for {} (rev {})", id, rev);
                return UiEffect::ApprovePacket {
                    packet_id: id,
                    revision: rev,
                };
            }
            UiEffect::None
        }
        UiAction::RejectSelectedPacket => {
            if let Some(pkt) = pending_packets(state).get(state.selected_packet_idx) {
                let id = pkt.id.clone();
                let rev = pkt.revision;
                state.status_banner = format!("Submitting rejection for {} (rev {})", id, rev);
                return UiEffect::RejectPacket {
                    packet_id: id,
                    revision: rev,
                };
            }
            UiEffect::None
        }
        UiAction::TriggerEmergencyStop => {
            state.screen = Screen::EmergencyStop;
            state.status_banner = "EMERGENCY STOP REQUESTED (deterministic, no LLM)".into();
            UiEffect::EmergencyStopProject
        }
        UiAction::Quit => {
            state.should_quit = true;
            UiEffect::None
        }
    }
}

fn pending_packets(state: &UiState) -> Vec<&ReviewPacket> {
    state
        .snapshot
        .as_ref()
        .map(|s| {
            s.review_packets
                .iter()
                .filter(|p| p.state == ReviewState::Pending)
                .collect()
        })
        .unwrap_or_default()
}

/// Renders the R-2 TUI screen matching ARCHITECTURE.md §17.2.
pub fn render(frame: &mut Frame, state: &UiState) {
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(3),
            Constraint::Min(10),
            Constraint::Length(3),
            Constraint::Length(2),
        ])
        .split(frame.area());

    // Header bar
    let header_text = if let Some(snap) = &state.snapshot {
        let mode = if snap.project.dispatch_stopped {
            "STOPPED"
        } else if snap
            .sleep_sessions
            .iter()
            .any(|s| s.state == SleepState::Running)
        {
            "SLEEP_RUNNING"
        } else {
            "INTERACTIVE"
        };
        format!(
            " R-2 | project: {} | rev: {} | commit: {} | mode: {} ",
            sanitize_terminal_text(&snap.project.name),
            snap.project.state_revision,
            snap.project
                .accepted_commit
                .chars()
                .take(8)
                .collect::<String>(),
            mode
        )
    } else {
        " R-2 | Disconnected ".into()
    };
    let header_style = if state
        .snapshot
        .as_ref()
        .map(|s| s.project.dispatch_stopped)
        .unwrap_or(false)
    {
        Style::default()
            .fg(Color::White)
            .bg(Color::Red)
            .add_modifier(Modifier::BOLD)
    } else {
        Style::default()
            .fg(Color::Cyan)
            .add_modifier(Modifier::BOLD)
    };
    frame.render_widget(
        Paragraph::new(header_text)
            .style(header_style)
            .block(Block::default().borders(Borders::ALL)),
        chunks[0],
    );

    // Body area per active screen
    match state.screen {
        Screen::Home => render_home(frame, state, chunks[1]),
        Screen::Status => render_status(frame, state, chunks[1]),
        Screen::Evidence => render_evidence(frame, state, chunks[1]),
        Screen::Team => render_team(frame, state, chunks[1]),
        Screen::Budget => render_budget(frame, state, chunks[1]),
        Screen::Sleep => render_sleep(frame, state, chunks[1]),
        Screen::EmergencyStop => render_stop(frame, state, chunks[1]),
    }

    // Input bar
    frame.render_widget(
        Paragraph::new(format!("> {}", sanitize_terminal_text(&state.input_buffer)))
            .block(Block::default().borders(Borders::ALL).title("Master Input")),
        chunks[2],
    );

    // Keybinding footer (accessible labels, never color-only §17.1)
    let footer = Line::from(vec![
        Span::raw("F1 Status  F2 Evidence  F3 Team  F4 Budget  F5 Sleep  "),
        Span::styled(
            "F12 EMERGENCY STOP",
            Style::default().fg(Color::Red).add_modifier(Modifier::BOLD),
        ),
        Span::raw(format!("  |  Esc Home  q Quit  |  {}", state.status_banner)),
    ]);
    frame.render_widget(Paragraph::new(footer), chunks[3]);
}

fn render_home(frame: &mut Frame, state: &UiState, area: ratatui::layout::Rect) {
    let sub = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Min(5),
            Constraint::Length(6),
            Constraint::Length(3),
        ])
        .split(area);

    let chat_items: Vec<ListItem> = state
        .chat
        .iter()
        .rev()
        .take(20)
        .rev()
        .map(|m| {
            ListItem::new(format!(
                "{}: {}",
                sanitize_terminal_text(&m.sender),
                sanitize_terminal_text(&m.text)
            ))
        })
        .collect();
    frame.render_widget(
        List::new(chat_items).block(
            Block::default()
                .borders(Borders::ALL)
                .title("MASTER CONVERSATION"),
        ),
        sub[0],
    );

    let pending = pending_packets(state);
    let decision_text = if let Some(pkt) = pending.get(state.selected_packet_idx) {
        format!(
            "DECISION REQUIRED ({} pending) [{:?}] {}\n{}\n[Ctrl+A] Approve  [Ctrl+R] Reject  [Tab] Next",
            pending.len(),
            pkt.impact,
            sanitize_terminal_text(&pkt.objective),
            sanitize_terminal_text(&pkt.what_changed)
        )
    } else {
        "No pending decisions. Research workflow clear.".into()
    };
    frame.render_widget(
        Paragraph::new(decision_text)
            .wrap(Wrap { trim: true })
            .block(Block::default().borders(Borders::ALL).title("DECISIONS")),
        sub[1],
    );

    let worker_line = if let Some(snap) = &state.snapshot {
        let summary: Vec<String> = snap
            .tasks
            .iter()
            .take(4)
            .map(|t| format!("{}={:?}", t.alias, t.state))
            .collect();
        if summary.is_empty() {
            "WORKERS: idle (no tasks queued)".into()
        } else {
            format!("TASKS: {}", summary.join(" | "))
        }
    } else {
        "WORKERS: disconnected".into()
    };
    frame.render_widget(
        Paragraph::new(worker_line).block(Block::default().borders(Borders::ALL)),
        sub[2],
    );
}

fn render_status(frame: &mut Frame, state: &UiState, area: ratatui::layout::Rect) {
    let items: Vec<ListItem> = state
        .snapshot
        .as_ref()
        .map(|s| {
            s.tasks
                .iter()
                .map(|t| {
                    ListItem::new(format!(
                        "{} [{:?}] rev={} state={:?} — {}",
                        t.alias,
                        t.kind,
                        t.revision,
                        t.state,
                        sanitize_terminal_text(&t.objective)
                    ))
                })
                .collect()
        })
        .unwrap_or_default();
    frame.render_widget(
        List::new(items).block(
            Block::default()
                .borders(Borders::ALL)
                .title("STATUS & TASK QUEUE (F1)"),
        ),
        area,
    );
}

fn render_evidence(frame: &mut Frame, state: &UiState, area: ratatui::layout::Rect) {
    let mut lines = Vec::new();
    if let Some(s) = &state.snapshot {
        lines.push(format!(
            "Hypotheses: {} | Protocols: {} | Runs: {} | Claims: {} | Papers: {}",
            s.hypotheses.len(),
            s.protocols.len(),
            s.experiment_runs.len(),
            s.claims.len(),
            s.papers.len()
        ));
        for c in &s.claims {
            lines.push(format!(
                "Claim {} [{:?}] (links={}): {}",
                c.id,
                c.status,
                c.evidence_links.len(),
                sanitize_terminal_text(&c.text)
            ));
        }
    }
    frame.render_widget(
        Paragraph::new(lines.join("\n"))
            .wrap(Wrap { trim: true })
            .block(
                Block::default()
                    .borders(Borders::ALL)
                    .title("EVIDENCE (F2)"),
            ),
        area,
    );
}

fn render_team(frame: &mut Frame, state: &UiState, area: ratatui::layout::Rect) {
    let mut lines = Vec::new();
    if let Some(s) = &state.snapshot {
        for m in &s.members {
            lines.push(format!(
                "Member {} ({}) roles={:?} status={:?}",
                m.id,
                sanitize_terminal_text(&m.display_name),
                m.roles,
                m.status
            ));
        }
        for w in &s.workers {
            lines.push(format!(
                "Worker {} owner={} state={:?} jobs={}/{} sandbox={:?}(verified={})",
                w.worker_id,
                w.owner_member_id,
                w.state,
                w.active_jobs,
                w.max_concurrent_jobs,
                w.sandbox,
                w.sandbox_verified
            ));
        }
    }
    frame.render_widget(
        Paragraph::new(lines.join("\n"))
            .wrap(Wrap { trim: true })
            .block(
                Block::default()
                    .borders(Borders::ALL)
                    .title("TEAM & WORKERS (F3)"),
            ),
        area,
    );
}

fn render_budget(frame: &mut Frame, state: &UiState, area: ratatui::layout::Rect) {
    let mut lines = Vec::new();
    if let Some(s) = &state.snapshot {
        if s.budget_accounts.is_empty() {
            lines.push("No budget accounts configured (paid/unattended work blocked until explicitly authorized).".into());
        }
        for a in &s.budget_accounts {
            lines.push(format!(
                "{} [{:?}] dim={} limit={:?} actual={} reserved={} hold={} quality={:?} overrun={}",
                a.id,
                a.scope,
                a.dimension,
                a.limit_amount,
                a.committed_actual,
                a.active_reserved,
                a.unreconciled_hold,
                a.quality,
                a.frozen_overrun
            ));
        }
    }
    frame.render_widget(
        Paragraph::new(lines.join("\n"))
            .wrap(Wrap { trim: true })
            .block(
                Block::default()
                    .borders(Borders::ALL)
                    .title("BUDGET LEDGER (F4)"),
            ),
        area,
    );
}

fn render_sleep(frame: &mut Frame, state: &UiState, area: ratatui::layout::Rect) {
    let mut lines =
        vec!["Sleep Mode = preauthorized finite plan + revocable lease (default OFF).".to_string()];
    if let Some(s) = &state.snapshot {
        for sess in &s.sleep_sessions {
            lines.push(format!(
                "Session {} plan={} state={:?} expires={} stop={:?}",
                sess.id, sess.plan_id, sess.state, sess.expires_at_utc, sess.stop_reason
            ));
        }
    }
    frame.render_widget(
        Paragraph::new(lines.join("\n"))
            .wrap(Wrap { trim: true })
            .block(
                Block::default()
                    .borders(Borders::ALL)
                    .title("SLEEP MODE (F5)"),
            ),
        area,
    );
}

fn render_stop(frame: &mut Frame, state: &UiState, area: ratatui::layout::Rect) {
    let msg = if let Some(s) = &state.snapshot {
        format!(
            "Dispatch Stopped: {}\nReason: {}\nCoordinator Epoch: {}\n\nEmergency Stop operates deterministically without any LLM or provider quota.",
            s.project.dispatch_stopped,
            s.project.stop_reason.as_deref().unwrap_or("none"),
            s.project.coordinator_epoch
        )
    } else {
        "Disconnected — use `r2 stop --scope project` CLI fallback.".into()
    };
    frame.render_widget(
        Paragraph::new(msg).wrap(Wrap { trim: true }).block(
            Block::default()
                .borders(Borders::ALL)
                .title("EMERGENCY STOP (F12)"),
        ),
        area,
    );
}

/// Interactive terminal runner with panic-safe terminal restoration (§17.4).
pub fn run_interactive_tui<F>(mut state: UiState, mut on_effect: F) -> io::Result<()>
where
    F: FnMut(&mut UiState, UiEffect),
{
    let orig_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let _ = disable_raw_mode();
        let _ = execute!(io::stdout(), LeaveAlternateScreen);
        orig_hook(info);
    }));

    enable_raw_mode()?;
    let mut stdout = io::stdout();
    execute!(stdout, EnterAlternateScreen)?;
    let backend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(backend)?;

    while !state.should_quit {
        terminal.draw(|f| render(f, &state))?;
        if event::poll(Duration::from_millis(100))? {
            if let TermEvent::Key(key) = event::read()? {
                if key.kind != KeyEventKind::Press {
                    continue;
                }
                let action = match key.code {
                    KeyCode::F(1) => Some(UiAction::SwitchScreen(Screen::Status)),
                    KeyCode::F(2) => Some(UiAction::SwitchScreen(Screen::Evidence)),
                    KeyCode::F(3) => Some(UiAction::SwitchScreen(Screen::Team)),
                    KeyCode::F(4) => Some(UiAction::SwitchScreen(Screen::Budget)),
                    KeyCode::F(5) => Some(UiAction::SwitchScreen(Screen::Sleep)),
                    KeyCode::F(12) => Some(UiAction::TriggerEmergencyStop),
                    KeyCode::Esc => Some(UiAction::SwitchScreen(Screen::Home)),
                    KeyCode::Tab => Some(UiAction::SelectNextPacket),
                    KeyCode::BackTab => Some(UiAction::SelectPrevPacket),
                    KeyCode::Enter => Some(UiAction::SubmitInput),
                    KeyCode::Backspace => Some(UiAction::InputBackspace),
                    KeyCode::Char('q') if state.input_buffer.is_empty() => Some(UiAction::Quit),
                    KeyCode::Char('a')
                        if key
                            .modifiers
                            .contains(crossterm::event::KeyModifiers::CONTROL) =>
                    {
                        Some(UiAction::ApproveSelectedPacket)
                    }
                    KeyCode::Char('r')
                        if key
                            .modifiers
                            .contains(crossterm::event::KeyModifiers::CONTROL) =>
                    {
                        Some(UiAction::RejectSelectedPacket)
                    }
                    KeyCode::Char(c) => Some(UiAction::InputChar(c)),
                    _ => None,
                };
                if let Some(act) = action {
                    let eff = reduce(&mut state, act);
                    if eff != UiEffect::None {
                        on_effect(&mut state, eff);
                    }
                }
            }
        }
    }

    disable_raw_mode()?;
    execute!(terminal.backend_mut(), LeaveAlternateScreen)?;
    terminal.show_cursor()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::backend::TestBackend;

    #[test]
    fn sanitizer_strips_ansi_escapes_and_headless_render_works() {
        let dirty = "hello \x1b[31mRED\x1b[0m \x07world";
        assert_eq!(sanitize_terminal_text(dirty), "hello RED world");

        let mut state = UiState::default();
        assert_eq!(
            reduce(&mut state, UiAction::TriggerEmergencyStop),
            UiEffect::EmergencyStopProject
        );
        assert_eq!(state.screen, Screen::EmergencyStop);

        let backend = TestBackend::new(80, 24);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal.draw(|f| render(f, &state)).unwrap();
    }
}
