//! TUI state machine, key handling, and background job dispatch.
//!
//! Every workspace read and write goes through `ratchet-ops` (SPEC §27 P12,
//! App. E.3). Long-running runner operations execute on dedicated worker
//! threads so the terminal UI stays responsive and never nests Tokio runtimes.

use std::path::PathBuf;
use std::sync::mpsc::Sender;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratchet_api::{
    AgentRow, AskReport, BuildReport, RoomSummary, StatusReport, TaskRow, TaskView,
    WorkspaceSummary,
};
use ratchet_domain::records::{Decision, Room, RoomStatus, Run};
use ratchet_domain::vocab::AgentRole;
use ratchet_ops::{
    DetectedRunner, DiscussOutcome, DiscussionView, FeedEntry, FreezeArgs, ProcessEnv,
    RoomExchange, RoomGraph, RoomState, RunDetail, TaskLedger,
};

use crate::render::{decision_provenance, one_line, short_id};

/// Top-level workspace views, selectable with `1`-`6` or `Tab`/`Shift+Tab`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Overview,
    Tasks,
    Rooms,
    Discussions,
    Runs,
    Agents,
}

impl Tab {
    pub const ALL: [Tab; 6] = [
        Tab::Overview,
        Tab::Tasks,
        Tab::Rooms,
        Tab::Discussions,
        Tab::Runs,
        Tab::Agents,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Tab::Overview => "Overview",
            Tab::Tasks => "Tasks",
            Tab::Rooms => "Rooms",
            Tab::Discussions => "Discussions",
            Tab::Runs => "Runs",
            Tab::Agents => "Agents",
        }
    }

    pub fn digit(self) -> char {
        match self {
            Tab::Overview => '1',
            Tab::Tasks => '2',
            Tab::Rooms => '3',
            Tab::Discussions => '4',
            Tab::Runs => '5',
            Tab::Agents => '6',
        }
    }

    pub fn from_digit(ch: char) -> Option<Tab> {
        match ch {
            '1' => Some(Tab::Overview),
            '2' => Some(Tab::Tasks),
            '3' => Some(Tab::Rooms),
            '4' => Some(Tab::Discussions),
            '5' => Some(Tab::Runs),
            '6' => Some(Tab::Agents),
            _ => None,
        }
    }

    pub fn next(self) -> Tab {
        match self {
            Tab::Overview => Tab::Tasks,
            Tab::Tasks => Tab::Rooms,
            Tab::Rooms => Tab::Discussions,
            Tab::Discussions => Tab::Runs,
            Tab::Runs => Tab::Agents,
            Tab::Agents => Tab::Overview,
        }
    }

    pub fn prev(self) -> Tab {
        match self {
            Tab::Overview => Tab::Agents,
            Tab::Tasks => Tab::Overview,
            Tab::Rooms => Tab::Tasks,
            Tab::Discussions => Tab::Rooms,
            Tab::Runs => Tab::Discussions,
            Tab::Agents => Tab::Runs,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToastLevel {
    Info,
    Success,
    Error,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Toast {
    pub level: ToastLevel,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BusyJob {
    pub label: String,
}

/// Completed background operation delivered back to the UI thread.
#[derive(Debug)]
pub enum BgEvent {
    Build(Result<Box<BuildReport>, String>),
    Continue(Result<Box<BuildReport>, String>),
    Ask {
        agent: String,
        result: Result<AskReport, String>,
    },
    RoomAsk {
        room_id: String,
        result: Result<Box<RoomExchange>, String>,
    },
    RoomDecide {
        room_id: String,
        result: Result<Box<(RoomExchange, Option<Decision>)>, String>,
    },
    Discuss(Result<Box<DiscussOutcome>, String>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BuildField {
    Prompt,
    Agent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AskField {
    Agent,
    Prompt,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RoomComposeField {
    Mode,
    Seat,
    Prompt,
    Identity,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FreezeField {
    Title,
    Identity,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiscussField {
    Topic,
    Protocol,
}

#[derive(Debug, Clone)]
pub enum Modal {
    Help {
        scroll: u16,
    },
    Identity {
        input: String,
        error: Option<String>,
    },
    Approve {
        task_id: String,
        task_title: String,
        identity: String,
        error: Option<String>,
    },
    Build {
        prompt: String,
        agent_idx: usize,
        focus: BuildField,
        error: Option<String>,
    },
    Ask {
        agent_idx: usize,
        prompt: String,
        focus: AskField,
        error: Option<String>,
    },
    NewRoom {
        name: String,
        error: Option<String>,
    },
    RoomCompose {
        room_id: String,
        room_name: String,
        seats: Vec<String>,
        seat_idx: usize,
        decide_mode: bool,
        prompt: String,
        identity: String,
        focus: RoomComposeField,
        error: Option<String>,
    },
    FreezePlan {
        room_id: String,
        room_name: String,
        message_id: String,
        message_preview: String,
        title: String,
        identity: String,
        focus: FreezeField,
        error: Option<String>,
    },
    Discuss {
        topic: String,
        protocol: String,
        focus: DiscussField,
        error: Option<String>,
    },
    RoomGraph {
        graph: RoomGraph,
        selected_decision: usize,
        scroll: u16,
    },
    TextViewer {
        title: String,
        lines: Vec<String>,
        scroll: u16,
    },
}

/// Complete client state for the interactive Ratchet terminal UI.
#[derive(Debug)]
pub struct App {
    pub root: PathBuf,
    pub initialized: bool,
    pub workspace: Option<WorkspaceSummary>,
    pub current_room: Option<RoomSummary>,
    pub agents: Vec<AgentRow>,
    pub detected_runners: Vec<DetectedRunner>,
    pub tasks: Vec<TaskRow>,
    pub active_task: Option<TaskView>,
    pub task_idx: usize,
    pub selected_task_ledger: Option<TaskLedger>,
    pub rooms: Vec<RoomState>,
    pub room_idx: usize,
    pub selected_room: Option<(Room, Vec<FeedEntry>)>,
    pub discussions: Vec<DiscussionView>,
    pub discussion_idx: usize,
    pub runs: Vec<Run>,
    pub run_idx: usize,
    pub selected_run: Option<RunDetail>,
    pub agent_idx: usize,
    pub tab: Tab,
    pub detail_scroll: u16,
    /// Explicitly entered bare human name for this session (never inferred from OS).
    pub human_identity: String,
    pub modal: Option<Modal>,
    pub busy: Option<BusyJob>,
    pub spinner_tick: usize,
    pub toast: Option<Toast>,
    pub should_quit: bool,
}

impl App {
    pub fn new(root: PathBuf) -> App {
        App {
            root,
            initialized: false,
            workspace: None,
            current_room: None,
            agents: Vec::new(),
            detected_runners: Vec::new(),
            tasks: Vec::new(),
            active_task: None,
            task_idx: 0,
            selected_task_ledger: None,
            rooms: Vec::new(),
            room_idx: 0,
            selected_room: None,
            discussions: Vec::new(),
            discussion_idx: 0,
            runs: Vec::new(),
            run_idx: 0,
            selected_run: None,
            agent_idx: 0,
            tab: Tab::Overview,
            detail_scroll: 0,
            human_identity: String::new(),
            modal: None,
            busy: None,
            spinner_tick: 0,
            toast: None,
            should_quit: false,
        }
    }

    pub fn set_toast(&mut self, level: ToastLevel, message: impl Into<String>) {
        self.toast = Some(Toast {
            level,
            message: message.into(),
        });
    }

    pub fn tick_spinner(&mut self) {
        if self.busy.is_some() {
            self.spinner_tick = self.spinner_tick.wrapping_add(1);
        }
    }

    pub fn spinner_glyph(&self) -> char {
        const FRAMES: [char; 10] = ['⠋', '⠙', '⠹', '⠸', '⠼', '⠴', '⠦', '⠧', '⠇', '⠏'];
        FRAMES[self.spinner_tick % FRAMES.len()]
    }

    /// Reload the full workspace snapshot from `ratchet-ops` (read-only).
    pub fn reload(&mut self) {
        self.detected_runners = ratchet_ops::detect_installed_runners();
        let prev_task_id = self.tasks.get(self.task_idx).map(|t| t.id.clone());
        let prev_room_id = self.rooms.get(self.room_idx).map(|r| r.room.id.clone());
        let prev_disc_id = self
            .discussions
            .get(self.discussion_idx)
            .and_then(|d| d.execution_id.clone());
        let prev_run_id = self.runs.get(self.run_idx).map(|r| r.id.clone());

        match ratchet_ops::status(&self.root, &ProcessEnv) {
            Ok(StatusReport::NotInitialized) => {
                self.initialized = false;
                self.workspace = None;
                self.current_room = None;
                self.agents.clear();
                self.tasks.clear();
                self.active_task = None;
                self.selected_task_ledger = None;
                self.rooms.clear();
                self.selected_room = None;
                self.discussions.clear();
                self.runs.clear();
                self.selected_run = None;
                return;
            }
            Ok(StatusReport::Ready {
                workspace,
                agents,
                current_room,
                tasks,
                active,
            }) => {
                self.initialized = true;
                self.workspace = Some(workspace);
                self.agents = agents;
                self.current_room = current_room;
                self.active_task = active.map(|b| *b);
                self.tasks = ratchet_ops::list_tasks(&self.root, Some(50)).unwrap_or(tasks);
            }
            Err(err) => {
                self.set_toast(ToastLevel::Error, format!("Reload failed: {err}"));
                return;
            }
        }

        self.rooms = ratchet_ops::list_rooms(&self.root).unwrap_or_default();
        self.discussions = ratchet_ops::status_discussions(&self.root).unwrap_or_default();
        self.runs = ratchet_ops::history(&self.root, 50).unwrap_or_default();

        self.task_idx = restore_index(&self.tasks, prev_task_id.as_deref(), |t| {
            Some(t.id.as_str())
        });
        self.room_idx = restore_index(&self.rooms, prev_room_id.as_deref(), |r| {
            Some(r.room.id.as_str())
        });
        self.discussion_idx = restore_index(&self.discussions, prev_disc_id.as_deref(), |d| {
            d.execution_id.as_deref()
        });
        self.run_idx = restore_index(&self.runs, prev_run_id.as_deref(), |r| Some(r.id.as_str()));
        if self.agent_idx >= self.agents.len() {
            self.agent_idx = self.agents.len().saturating_sub(1);
        }

        self.load_selected_task();
        self.load_selected_room();
        self.load_selected_run();
    }

    pub fn load_selected_task(&mut self) {
        self.selected_task_ledger = self
            .tasks
            .get(self.task_idx)
            .and_then(|task| ratchet_ops::inspect(&self.root, &task.id).ok());
    }

    /// Read-only Room inspection via `ratchet_ops::read_room` (never reopens a closed Room).
    pub fn load_selected_room(&mut self) {
        self.selected_room = self
            .rooms
            .get(self.room_idx)
            .and_then(|state| ratchet_ops::read_room(&self.root, &state.room.id).ok());
    }

    pub fn load_selected_run(&mut self) {
        self.selected_run = self
            .runs
            .get(self.run_idx)
            .and_then(|run| ratchet_ops::run_detail(&self.root, &run.id).ok().flatten());
    }

    pub fn handle_bg_event(&mut self, event: BgEvent) {
        self.busy = None;
        match event {
            BgEvent::Build(Ok(report)) => {
                let state = report.view.task.state.clone();
                let tid = short_id(&report.view.task.id).to_owned();
                if let Some(err) = report.run.as_ref().and_then(|r| r.error.as_deref()) {
                    self.set_toast(ToastLevel::Error, format!("Build {tid} failed: {err}"));
                } else {
                    self.set_toast(ToastLevel::Success, format!("Build task {tid} -> {state}"));
                }
                self.reload();
                if let Some(pos) = self.tasks.iter().position(|t| t.id == report.view.task.id) {
                    self.task_idx = pos;
                    self.load_selected_task();
                }
                self.tab = Tab::Tasks;
                self.detail_scroll = 0;
            }
            BgEvent::Build(Err(err)) => {
                self.set_toast(ToastLevel::Error, format!("Build refused: {err}"));
                self.reload();
            }
            BgEvent::Continue(Ok(report)) => {
                let state = report.view.task.state.clone();
                let tid = short_id(&report.view.task.id).to_owned();
                if let Some(err) = report.run.as_ref().and_then(|r| r.error.as_deref()) {
                    self.set_toast(ToastLevel::Error, format!("Continue {tid} failed: {err}"));
                } else {
                    self.set_toast(
                        ToastLevel::Success,
                        format!("Continued task {tid} -> {state}"),
                    );
                }
                self.reload();
            }
            BgEvent::Continue(Err(err)) => {
                self.set_toast(ToastLevel::Error, format!("Continue failed: {err}"));
                self.reload();
            }
            BgEvent::Ask { agent, result } => {
                self.reload();
                match result {
                    Ok(report) => {
                        if let Some(err) = &report.error {
                            self.set_toast(ToastLevel::Error, format!("{agent} failed: {err}"));
                        } else {
                            let output = report
                                .output
                                .as_deref()
                                .filter(|o| !o.is_empty())
                                .unwrap_or("(empty response)");
                            let title = format!(
                                "Ask {} | {} | run {}",
                                report.provider,
                                report.model.as_deref().unwrap_or("default"),
                                short_id(&report.run.id)
                            );
                            self.modal = Some(Modal::TextViewer {
                                title,
                                lines: output.lines().map(str::to_owned).collect(),
                                scroll: 0,
                            });
                            self.set_toast(
                                ToastLevel::Success,
                                format!("Ask {agent} completed (run {})", short_id(&report.run.id)),
                            );
                        }
                    }
                    Err(err) => {
                        self.set_toast(ToastLevel::Error, format!("Ask {agent} error: {err}"));
                    }
                }
            }
            BgEvent::RoomAsk { room_id, result } => {
                self.reload();
                if let Some(pos) = self.rooms.iter().position(|r| r.room.id == room_id) {
                    self.room_idx = pos;
                    self.load_selected_room();
                }
                match result {
                    Ok(exchange) => {
                        self.set_toast(
                            ToastLevel::Success,
                            format!(
                                "@{} ({}) replied in {}",
                                exchange.role, exchange.agent, exchange.room.name
                            ),
                        );
                    }
                    Err(err) => {
                        self.set_toast(ToastLevel::Error, format!("Room ask failed: {err}"));
                    }
                }
            }
            BgEvent::RoomDecide { room_id, result } => {
                self.reload();
                if let Some(pos) = self.rooms.iter().position(|r| r.room.id == room_id) {
                    self.room_idx = pos;
                    self.load_selected_room();
                }
                match result {
                    Ok(boxed) => match *boxed {
                        (exchange, Some(decision)) => {
                            self.set_toast(
                                ToastLevel::Success,
                                format!(
                                    "Decision {} [{}] recorded in {}",
                                    short_id(&decision.id),
                                    decision.status.as_str(),
                                    exchange.room.name
                                ),
                            );
                        }
                        (_, None) => {
                            self.set_toast(
                                ToastLevel::Error,
                                "No canonical decision promoted (reply lacked ratchet.room_decision.v1).",
                            );
                        }
                    },
                    Err(err) => {
                        self.set_toast(ToastLevel::Error, format!("Room decide failed: {err}"));
                    }
                }
            }
            BgEvent::Discuss(result) => {
                self.reload();
                match result {
                    Ok(outcome) => {
                        if let Some((code, msg)) = &outcome.view.error {
                            self.set_toast(ToastLevel::Error, format!("Discuss {code}: {msg}"));
                        } else {
                            let id = outcome
                                .view
                                .execution_id
                                .as_deref()
                                .map(short_id)
                                .unwrap_or("?");
                            self.set_toast(
                                ToastLevel::Success,
                                format!("Discussion {id} updated (exit {})", outcome.exit_code),
                            );
                            if let Some(exec_id) = outcome.view.execution_id.as_deref()
                                && let Some(pos) = self
                                    .discussions
                                    .iter()
                                    .position(|d| d.execution_id.as_deref() == Some(exec_id))
                            {
                                self.discussion_idx = pos;
                            }
                            self.tab = Tab::Discussions;
                            self.detail_scroll = 0;
                        }
                    }
                    Err(err) => {
                        self.set_toast(ToastLevel::Error, format!("Discuss failed: {err}"));
                    }
                }
            }
        }
    }

    pub fn handle_key(&mut self, key: KeyEvent, tx: Option<&Sender<BgEvent>>) {
        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
            self.should_quit = true;
            return;
        }

        if self.modal.is_some() {
            self.handle_modal_key(key, tx);
            return;
        }

        if !self.initialized {
            self.handle_uninitialized_key(key);
            return;
        }

        match key.code {
            KeyCode::Char('q') => self.should_quit = true,
            KeyCode::Char('?') => {
                self.modal = Some(Modal::Help { scroll: 0 });
            }
            KeyCode::Char('r') => {
                self.reload();
                self.set_toast(ToastLevel::Info, "Reloaded workspace ledger.");
            }
            KeyCode::Char('u') => {
                self.modal = Some(Modal::Identity {
                    input: self.human_identity.clone(),
                    error: None,
                });
            }
            KeyCode::Tab => {
                self.tab = self.tab.next();
                self.detail_scroll = 0;
            }
            KeyCode::BackTab => {
                self.tab = self.tab.prev();
                self.detail_scroll = 0;
            }
            KeyCode::Char(ch) if Tab::from_digit(ch).is_some() => {
                if let Some(tab) = Tab::from_digit(ch) {
                    self.tab = tab;
                    self.detail_scroll = 0;
                }
            }
            KeyCode::Down | KeyCode::Char('j') => self.move_selection(1),
            KeyCode::Up | KeyCode::Char('k') => self.move_selection(-1),
            KeyCode::Char('g') => self.jump_selection(false),
            KeyCode::Char('G') => self.jump_selection(true),
            KeyCode::Char('J') | KeyCode::PageDown => {
                self.detail_scroll = self.detail_scroll.saturating_add(4);
            }
            KeyCode::Char('K') | KeyCode::PageUp => {
                self.detail_scroll = self.detail_scroll.saturating_sub(4);
            }
            KeyCode::Char('b') => self.open_build_modal(),
            KeyCode::Char('p') => self.open_ask_modal(),
            KeyCode::Char('a') => self.open_approve_modal(),
            KeyCode::Char('c') => self.trigger_continue_or_resume(false, tx),
            KeyCode::Char('s') if self.tab == Tab::Tasks => {
                self.trigger_continue_or_resume(true, tx);
            }
            KeyCode::Char('n') => {
                self.modal = Some(Modal::NewRoom {
                    name: String::new(),
                    error: None,
                });
            }
            KeyCode::Char('d') => {
                self.modal = Some(Modal::Discuss {
                    topic: String::new(),
                    protocol: String::new(),
                    focus: DiscussField::Topic,
                    error: None,
                });
            }
            KeyCode::Char('m') if self.tab == Tab::Rooms => self.open_room_compose_modal(),
            KeyCode::Char('f') if self.tab == Tab::Rooms => self.open_freeze_modal(),
            KeyCode::Char('w') | KeyCode::Enter if self.tab == Tab::Rooms => {
                self.open_room_graph_modal();
            }
            KeyCode::Char('o') if self.tab == Tab::Rooms => self.reopen_selected_room(),
            KeyCode::Char('x') if self.tab == Tab::Rooms => self.close_selected_room(),
            KeyCode::Char('v') | KeyCode::Enter if self.tab == Tab::Tasks => {
                self.open_task_artifact_viewer();
            }
            KeyCode::Char('v') | KeyCode::Enter if self.tab == Tab::Runs => {
                self.open_run_artifact_viewer();
            }
            _ => {}
        }
    }

    fn handle_uninitialized_key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Char('q') | KeyCode::Esc => self.should_quit = true,
            KeyCode::Char('?') => self.modal = Some(Modal::Help { scroll: 0 }),
            KeyCode::Char('r') => {
                self.reload();
                self.set_toast(ToastLevel::Info, "Checked workspace state.");
            }
            KeyCode::Char('i') | KeyCode::Enter => match ratchet_ops::init(&self.root, &ProcessEnv)
            {
                Ok(report) => {
                    self.reload();
                    self.set_toast(
                        ToastLevel::Success,
                        format!(
                            "Initialized {} ({})",
                            report.workspace.name,
                            short_id(&report.workspace.id)
                        ),
                    );
                }
                Err(err) => {
                    self.set_toast(ToastLevel::Error, format!("Init failed: {err}"));
                }
            },
            _ => {}
        }
    }

    fn move_selection(&mut self, delta: isize) {
        match self.tab {
            Tab::Overview => {
                if delta > 0 {
                    self.detail_scroll = self.detail_scroll.saturating_add(2);
                } else {
                    self.detail_scroll = self.detail_scroll.saturating_sub(2);
                }
            }
            Tab::Tasks => {
                let next = step_index(self.task_idx, self.tasks.len(), delta);
                if next != self.task_idx {
                    self.task_idx = next;
                    self.detail_scroll = 0;
                    self.load_selected_task();
                }
            }
            Tab::Rooms => {
                let next = step_index(self.room_idx, self.rooms.len(), delta);
                if next != self.room_idx {
                    self.room_idx = next;
                    self.detail_scroll = 0;
                    self.load_selected_room();
                }
            }
            Tab::Discussions => {
                let next = step_index(self.discussion_idx, self.discussions.len(), delta);
                if next != self.discussion_idx {
                    self.discussion_idx = next;
                    self.detail_scroll = 0;
                }
            }
            Tab::Runs => {
                let next = step_index(self.run_idx, self.runs.len(), delta);
                if next != self.run_idx {
                    self.run_idx = next;
                    self.detail_scroll = 0;
                    self.load_selected_run();
                }
            }
            Tab::Agents => {
                self.agent_idx = step_index(self.agent_idx, self.agents.len(), delta);
            }
        }
    }

    fn jump_selection(&mut self, to_end: bool) {
        match self.tab {
            Tab::Overview => {
                if !to_end {
                    self.detail_scroll = 0;
                }
            }
            Tab::Tasks => {
                if !self.tasks.is_empty() {
                    self.task_idx = if to_end { self.tasks.len() - 1 } else { 0 };
                    self.detail_scroll = 0;
                    self.load_selected_task();
                }
            }
            Tab::Rooms => {
                if !self.rooms.is_empty() {
                    self.room_idx = if to_end { self.rooms.len() - 1 } else { 0 };
                    self.detail_scroll = 0;
                    self.load_selected_room();
                }
            }
            Tab::Discussions => {
                if !self.discussions.is_empty() {
                    self.discussion_idx = if to_end {
                        self.discussions.len() - 1
                    } else {
                        0
                    };
                    self.detail_scroll = 0;
                }
            }
            Tab::Runs => {
                if !self.runs.is_empty() {
                    self.run_idx = if to_end { self.runs.len() - 1 } else { 0 };
                    self.detail_scroll = 0;
                    self.load_selected_run();
                }
            }
            Tab::Agents => {
                if !self.agents.is_empty() {
                    self.agent_idx = if to_end { self.agents.len() - 1 } else { 0 };
                }
            }
        }
    }

    fn require_idle(&mut self) -> bool {
        if let Some(job) = &self.busy {
            self.set_toast(ToastLevel::Info, format!("Busy: {}", job.label));
            return false;
        }
        true
    }

    fn open_build_modal(&mut self) {
        if !self.require_idle() {
            return;
        }
        if self.agents.is_empty() {
            self.set_toast(
                ToastLevel::Error,
                "No runner agents configured in ratchet.yaml yet (see [6] Agents).",
            );
            return;
        }
        self.modal = Some(Modal::Build {
            prompt: String::new(),
            agent_idx: self.agent_idx.min(self.agents.len().saturating_sub(1)),
            focus: BuildField::Prompt,
            error: None,
        });
    }

    fn open_ask_modal(&mut self) {
        if !self.require_idle() {
            return;
        }
        if self.agents.is_empty() {
            self.set_toast(
                ToastLevel::Error,
                "No runner agents configured in ratchet.yaml yet (see [6] Agents).",
            );
            return;
        }
        self.modal = Some(Modal::Ask {
            agent_idx: self.agent_idx.min(self.agents.len().saturating_sub(1)),
            prompt: String::new(),
            focus: AskField::Prompt,
            error: None,
        });
    }

    fn open_approve_modal(&mut self) {
        let candidate = match self.tab {
            Tab::Tasks => self.tasks.get(self.task_idx).cloned(),
            _ => self
                .active_task
                .as_ref()
                .map(|view| view.task.clone())
                .or_else(|| {
                    self.tasks
                        .iter()
                        .find(|t| t.state == "approval_required")
                        .cloned()
                }),
        };
        let Some(task) = candidate else {
            self.set_toast(ToastLevel::Info, "No task awaiting approval.");
            return;
        };
        if task.state != "approval_required" {
            self.set_toast(
                ToastLevel::Info,
                format!(
                    "Task {} is '{}', not 'approval_required'.",
                    short_id(&task.id),
                    task.state
                ),
            );
            return;
        }
        self.modal = Some(Modal::Approve {
            task_id: task.id,
            task_title: task.title,
            identity: self.human_identity.clone(),
            error: None,
        });
    }

    fn trigger_continue_or_resume(&mut self, settle: bool, tx: Option<&Sender<BgEvent>>) {
        if !self.require_idle() {
            return;
        }
        let Some(tx) = tx.cloned() else {
            return;
        };
        if self.tab == Tab::Discussions {
            let Some(exec_id) = self
                .discussions
                .get(self.discussion_idx)
                .and_then(|d| d.execution_id.clone())
            else {
                self.set_toast(ToastLevel::Info, "No discussion selected to resume.");
                return;
            };
            let root = self.root.clone();
            let short = short_id(&exec_id).to_owned();
            self.busy = Some(BusyJob {
                label: format!("Resuming discussion {short}..."),
            });
            std::thread::spawn(move || {
                let res = run_async(async move {
                    ratchet_ops::discuss(&root, &ProcessEnv, None, None, Some(&exec_id))
                        .await
                        .map(Box::new)
                        .map_err(|e| e.to_string())
                });
                let _ = tx.send(BgEvent::Discuss(res));
            });
            return;
        }

        let task_id = match self.tab {
            Tab::Tasks => self.tasks.get(self.task_idx).map(|t| t.id.clone()),
            _ => self.active_task.as_ref().map(|v| v.task.id.clone()),
        };
        let label = match &task_id {
            Some(id) => format!("Continuing task {}...", short_id(id)),
            None => "Continuing active task...".to_owned(),
        };
        let root = self.root.clone();
        self.busy = Some(BusyJob { label });
        std::thread::spawn(move || {
            let res = ratchet_ops::continue_build(&root, &ProcessEnv, task_id.as_deref(), settle)
                .map(Box::new)
                .map_err(|e| e.to_string());
            let _ = tx.send(BgEvent::Continue(res));
        });
    }

    fn open_room_compose_modal(&mut self) {
        if !self.require_idle() {
            return;
        }
        let Some((room, _)) = &self.selected_room else {
            self.set_toast(ToastLevel::Info, "Create a Room first with [n].");
            return;
        };
        if room.status == RoomStatus::Closed {
            self.set_toast(
                ToastLevel::Error,
                "Room is closed. Reopen it with [o] before sending messages.",
            );
            return;
        }
        let mut seats: Vec<String> = room.members.iter().map(|m| m.role.clone()).collect();
        seats.sort();
        seats.dedup();
        if seats.is_empty() {
            self.set_toast(
                ToastLevel::Error,
                "This Room has no role seats bound (bind one with `ratchet room bind`).",
            );
            return;
        }
        self.modal = Some(Modal::RoomCompose {
            room_id: room.id.clone(),
            room_name: room.name.clone(),
            seats,
            seat_idx: 0,
            decide_mode: false,
            prompt: String::new(),
            identity: self.human_identity.clone(),
            focus: RoomComposeField::Prompt,
            error: None,
        });
    }

    fn open_freeze_modal(&mut self) {
        let Some((room, feed)) = &self.selected_room else {
            self.set_toast(ToastLevel::Info, "Select a Room first.");
            return;
        };
        if room.status == RoomStatus::Closed {
            self.set_toast(ToastLevel::Error, "Cannot freeze a plan in a closed Room.");
            return;
        }
        let planner_agent = room
            .members
            .iter()
            .find(|m| m.role == AgentRole::Planner.as_str())
            .map(|m| m.agent.as_str());
        let candidate = feed
            .iter()
            .rev()
            .find(|entry| {
                entry.origin == "message"
                    && entry.kind == "clarification_response"
                    && planner_agent.is_none_or(|p| entry.sender.as_deref() == Some(p))
            })
            .or_else(|| {
                feed.iter()
                    .rev()
                    .find(|entry| entry.origin == "message" && entry.source == "agent")
            });
        let Some(entry) = candidate else {
            self.set_toast(
                ToastLevel::Error,
                "No planner reply in this Room yet. Ask @planner first with [m].",
            );
            return;
        };
        let message_id = entry
            .entry_id
            .strip_prefix("message:")
            .unwrap_or(&entry.entry_id)
            .to_owned();
        self.modal = Some(Modal::FreezePlan {
            room_id: room.id.clone(),
            room_name: room.name.clone(),
            message_id,
            message_preview: one_line(&entry.text, 90),
            title: String::new(),
            identity: self.human_identity.clone(),
            focus: FreezeField::Identity,
            error: None,
        });
    }

    fn open_room_graph_modal(&mut self) {
        let Some(state) = self.rooms.get(self.room_idx) else {
            self.set_toast(ToastLevel::Info, "No Room selected.");
            return;
        };
        match ratchet_ops::graph_room(&self.root, &state.room.id) {
            Ok(graph) => {
                self.modal = Some(Modal::RoomGraph {
                    graph,
                    selected_decision: 0,
                    scroll: 0,
                });
            }
            Err(err) => {
                self.set_toast(ToastLevel::Error, format!("Room graph error: {err}"));
            }
        }
    }

    fn reopen_selected_room(&mut self) {
        let Some(state) = self.rooms.get(self.room_idx) else {
            return;
        };
        let id = state.room.id.clone();
        match ratchet_ops::resume_room(&self.root, &id) {
            Ok((room, _)) => {
                self.reload();
                self.set_toast(
                    ToastLevel::Success,
                    format!("Room '{}' is now open and current.", room.name),
                );
            }
            Err(err) => self.set_toast(ToastLevel::Error, format!("Resume Room failed: {err}")),
        }
    }

    fn close_selected_room(&mut self) {
        let Some(state) = self.rooms.get(self.room_idx) else {
            return;
        };
        let id = state.room.id.clone();
        match ratchet_ops::close_room(&self.root, &id) {
            Ok(room) => {
                self.reload();
                self.set_toast(ToastLevel::Info, format!("Closed Room '{}'.", room.name));
            }
            Err(err) => self.set_toast(ToastLevel::Error, format!("Close Room failed: {err}")),
        }
    }

    fn open_task_artifact_viewer(&mut self) {
        let Some(ledger) = &self.selected_task_ledger else {
            return;
        };
        if ledger.artifacts.is_empty() {
            self.set_toast(ToastLevel::Info, "No artifacts recorded on this task.");
            return;
        }
        let mut lines = Vec::new();
        for artifact in &ledger.artifacts {
            lines.push(format!(
                "=== {} ({}) ===",
                artifact.kind,
                short_id(&artifact.id)
            ));
            let content = artifact.content.as_deref().unwrap_or("(empty)");
            lines.extend(content.lines().map(str::to_owned));
            lines.push(String::new());
        }
        self.modal = Some(Modal::TextViewer {
            title: format!("Artifacts for task {}", short_id(&ledger.task.id)),
            lines,
            scroll: 0,
        });
    }

    fn open_run_artifact_viewer(&mut self) {
        let Some(detail) = &self.selected_run else {
            return;
        };
        if detail.artifacts.is_empty() {
            self.set_toast(ToastLevel::Info, "No artifacts recorded on this run.");
            return;
        }
        let mut lines = Vec::new();
        for artifact in &detail.artifacts {
            lines.push(format!(
                "=== {} ({}) ===",
                artifact.kind,
                short_id(&artifact.id)
            ));
            let content = artifact.content.as_deref().unwrap_or("(empty)");
            lines.extend(content.lines().map(str::to_owned));
            lines.push(String::new());
        }
        self.modal = Some(Modal::TextViewer {
            title: format!("Artifacts for run {}", short_id(&detail.run.id)),
            lines,
            scroll: 0,
        });
    }

    fn handle_modal_key(&mut self, key: KeyEvent, tx: Option<&Sender<BgEvent>>) {
        let Some(mut modal) = self.modal.take() else {
            return;
        };
        match &mut modal {
            Modal::Help { scroll } => match key.code {
                KeyCode::Esc | KeyCode::Char('q') | KeyCode::Char('?') | KeyCode::Enter => return,
                KeyCode::Down | KeyCode::Char('j') => *scroll = scroll.saturating_add(1),
                KeyCode::Up | KeyCode::Char('k') => *scroll = scroll.saturating_sub(1),
                KeyCode::PageDown => *scroll = scroll.saturating_add(6),
                KeyCode::PageUp => *scroll = scroll.saturating_sub(6),
                _ => {}
            },
            Modal::TextViewer { scroll, .. } => match key.code {
                KeyCode::Esc | KeyCode::Char('q') => return,
                KeyCode::Down | KeyCode::Char('j') => *scroll = scroll.saturating_add(1),
                KeyCode::Up | KeyCode::Char('k') => *scroll = scroll.saturating_sub(1),
                KeyCode::PageDown | KeyCode::Char(' ') => *scroll = scroll.saturating_add(10),
                KeyCode::PageUp => *scroll = scroll.saturating_sub(10),
                KeyCode::Char('g') => *scroll = 0,
                _ => {}
            },
            Modal::RoomGraph {
                graph,
                selected_decision,
                scroll,
            } => match key.code {
                KeyCode::Esc | KeyCode::Char('q') => return,
                KeyCode::Down | KeyCode::Char('j') => {
                    if !graph.decisions.is_empty() {
                        *selected_decision =
                            step_index(*selected_decision, graph.decisions.len(), 1);
                    } else {
                        *scroll = scroll.saturating_add(1);
                    }
                }
                KeyCode::Up | KeyCode::Char('k') => {
                    if !graph.decisions.is_empty() {
                        *selected_decision =
                            step_index(*selected_decision, graph.decisions.len(), -1);
                    } else {
                        *scroll = scroll.saturating_sub(1);
                    }
                }
                KeyCode::Char('J') | KeyCode::PageDown => *scroll = scroll.saturating_add(4),
                KeyCode::Char('K') | KeyCode::PageUp => *scroll = scroll.saturating_sub(4),
                KeyCode::Enter | KeyCode::Char('w') => {
                    if let Some(node) = graph.decisions.get(*selected_decision) {
                        match ratchet_ops::why(&self.root, &node.decision.id) {
                            Ok(view) => {
                                self.modal = Some(Modal::TextViewer {
                                    title: format!(
                                        "Provenance: decision {}",
                                        short_id(&node.decision.id)
                                    ),
                                    lines: decision_provenance(&view),
                                    scroll: 0,
                                });
                                return;
                            }
                            Err(err) => {
                                self.set_toast(ToastLevel::Error, format!("Why failed: {err}"));
                            }
                        }
                    } else {
                        self.set_toast(ToastLevel::Info, "No decisions recorded in this Room yet.");
                    }
                }
                _ => {}
            },
            Modal::Identity { input, error } => match key.code {
                KeyCode::Esc => return,
                KeyCode::Backspace => {
                    input.pop();
                    *error = None;
                }
                KeyCode::Char(ch) if is_plain_char(key) => {
                    input.push(ch);
                    *error = None;
                }
                KeyCode::Enter => match validate_bare_identity(input) {
                    Ok(valid) => {
                        self.human_identity = valid.to_owned();
                        self.set_toast(
                            ToastLevel::Success,
                            format!("Session identity set to human:{valid}"),
                        );
                        return;
                    }
                    Err(msg) => *error = Some(msg.to_owned()),
                },
                _ => {}
            },
            Modal::Approve {
                task_id,
                identity,
                error,
                ..
            } => match key.code {
                KeyCode::Esc => return,
                KeyCode::Backspace => {
                    identity.pop();
                    *error = None;
                }
                KeyCode::Char(ch) if is_plain_char(key) => {
                    identity.push(ch);
                    *error = None;
                }
                KeyCode::Enter => match validate_bare_identity(identity) {
                    Ok(valid) => match ratchet_ops::approve(&self.root, task_id, valid) {
                        Ok(()) => {
                            self.human_identity = valid.to_owned();
                            let short = short_id(task_id).to_owned();
                            self.reload();
                            self.set_toast(
                                ToastLevel::Success,
                                format!("Task {short} approved by human:{valid} -> DONE"),
                            );
                            return;
                        }
                        Err(err) => *error = Some(err.to_string()),
                    },
                    Err(msg) => *error = Some(msg.to_owned()),
                },
                _ => {}
            },
            Modal::NewRoom { name, error } => match key.code {
                KeyCode::Esc => return,
                KeyCode::Backspace => {
                    name.pop();
                    *error = None;
                }
                KeyCode::Char(ch) if is_plain_char(key) => {
                    name.push(ch);
                    *error = None;
                }
                KeyCode::Enter => {
                    let trimmed = name.trim();
                    if trimmed.is_empty() {
                        *error = Some("Enter a Room name.".to_owned());
                    } else {
                        match ratchet_ops::create_room(&self.root, trimmed) {
                            Ok(room) => {
                                let created_id = room.id.clone();
                                let created_name = room.name.clone();
                                self.reload();
                                if let Some(pos) =
                                    self.rooms.iter().position(|r| r.room.id == created_id)
                                {
                                    self.room_idx = pos;
                                    self.load_selected_room();
                                }
                                self.tab = Tab::Rooms;
                                self.detail_scroll = 0;
                                self.set_toast(
                                    ToastLevel::Success,
                                    format!("Created Room '{created_name}'"),
                                );
                                return;
                            }
                            Err(err) => *error = Some(err.to_string()),
                        }
                    }
                }
                _ => {}
            },
            Modal::Build {
                prompt,
                agent_idx,
                focus,
                error,
            } => match key.code {
                KeyCode::Esc => return,
                KeyCode::Tab | KeyCode::BackTab => {
                    *focus = match *focus {
                        BuildField::Prompt => BuildField::Agent,
                        BuildField::Agent => BuildField::Prompt,
                    };
                }
                KeyCode::Left if *focus == BuildField::Agent => {
                    *agent_idx = step_index(*agent_idx, self.agents.len(), -1);
                }
                KeyCode::Right if *focus == BuildField::Agent => {
                    *agent_idx = step_index(*agent_idx, self.agents.len(), 1);
                }
                KeyCode::Backspace if *focus == BuildField::Prompt => {
                    prompt.pop();
                    *error = None;
                }
                KeyCode::Char(ch) if *focus == BuildField::Prompt && is_plain_char(key) => {
                    prompt.push(ch);
                    *error = None;
                }
                KeyCode::Enter => {
                    let text = prompt.trim().to_owned();
                    if text.is_empty() {
                        *error = Some("Enter what you want the coding agent to build.".to_owned());
                    } else if let Some(agent) = self.agents.get(*agent_idx) {
                        let agent_name = agent.name.clone();
                        if let Some(tx) = tx.cloned() {
                            let root = self.root.clone();
                            self.busy = Some(BusyJob {
                                label: format!("Building with {agent_name}..."),
                            });
                            std::thread::spawn(move || {
                                let res = ratchet_ops::build(
                                    &root,
                                    &ProcessEnv,
                                    &text,
                                    Some(&agent_name),
                                    None,
                                )
                                .map(Box::new)
                                .map_err(|e| e.to_string());
                                let _ = tx.send(BgEvent::Build(res));
                            });
                            return;
                        }
                    }
                }
                _ => {}
            },
            Modal::Ask {
                agent_idx,
                prompt,
                focus,
                error,
            } => match key.code {
                KeyCode::Esc => return,
                KeyCode::Tab | KeyCode::BackTab => {
                    *focus = match *focus {
                        AskField::Prompt => AskField::Agent,
                        AskField::Agent => AskField::Prompt,
                    };
                }
                KeyCode::Left if *focus == AskField::Agent => {
                    *agent_idx = step_index(*agent_idx, self.agents.len(), -1);
                }
                KeyCode::Right if *focus == AskField::Agent => {
                    *agent_idx = step_index(*agent_idx, self.agents.len(), 1);
                }
                KeyCode::Backspace if *focus == AskField::Prompt => {
                    prompt.pop();
                    *error = None;
                }
                KeyCode::Char(ch) if *focus == AskField::Prompt && is_plain_char(key) => {
                    prompt.push(ch);
                    *error = None;
                }
                KeyCode::Enter => {
                    let text = prompt.trim().to_owned();
                    if text.is_empty() {
                        *error = Some("Enter a prompt to send.".to_owned());
                    } else if let Some(agent) = self.agents.get(*agent_idx) {
                        let agent_name = agent.name.clone();
                        if let Some(tx) = tx.cloned() {
                            let root = self.root.clone();
                            let agent_for_event = agent_name.clone();
                            self.busy = Some(BusyJob {
                                label: format!("Asking {agent_name}..."),
                            });
                            std::thread::spawn(move || {
                                let res = run_async(async move {
                                    ratchet_ops::ask(
                                        &root,
                                        &ProcessEnv,
                                        &agent_name,
                                        &text,
                                        AgentRole::Researcher,
                                        None,
                                    )
                                    .await
                                    .map_err(|e| e.to_string())
                                });
                                let _ = tx.send(BgEvent::Ask {
                                    agent: agent_for_event,
                                    result: res,
                                });
                            });
                            return;
                        }
                    }
                }
                _ => {}
            },
            Modal::RoomCompose {
                room_id,
                room_name,
                seats,
                seat_idx,
                decide_mode,
                prompt,
                identity,
                focus,
                error,
            } => match key.code {
                KeyCode::Esc => return,
                KeyCode::Tab => {
                    *focus = match *focus {
                        RoomComposeField::Mode => RoomComposeField::Seat,
                        RoomComposeField::Seat => RoomComposeField::Prompt,
                        RoomComposeField::Prompt => RoomComposeField::Identity,
                        RoomComposeField::Identity => RoomComposeField::Mode,
                    };
                }
                KeyCode::BackTab => {
                    *focus = match *focus {
                        RoomComposeField::Mode => RoomComposeField::Identity,
                        RoomComposeField::Seat => RoomComposeField::Mode,
                        RoomComposeField::Prompt => RoomComposeField::Seat,
                        RoomComposeField::Identity => RoomComposeField::Prompt,
                    };
                }
                KeyCode::Left | KeyCode::Right | KeyCode::Char(' ')
                    if *focus == RoomComposeField::Mode =>
                {
                    *decide_mode = !*decide_mode;
                    if *decide_mode && let Some(pos) = seats.iter().position(|s| s == "planner") {
                        *seat_idx = pos;
                    }
                    *error = None;
                }
                KeyCode::Left if *focus == RoomComposeField::Seat => {
                    *seat_idx = step_index(*seat_idx, seats.len(), -1);
                }
                KeyCode::Right if *focus == RoomComposeField::Seat => {
                    *seat_idx = step_index(*seat_idx, seats.len(), 1);
                }
                KeyCode::Backspace if *focus == RoomComposeField::Prompt => {
                    prompt.pop();
                    *error = None;
                }
                KeyCode::Char(ch) if *focus == RoomComposeField::Prompt && is_plain_char(key) => {
                    prompt.push(ch);
                    *error = None;
                }
                KeyCode::Backspace if *focus == RoomComposeField::Identity => {
                    identity.pop();
                    *error = None;
                }
                KeyCode::Char(ch) if *focus == RoomComposeField::Identity && is_plain_char(key) => {
                    identity.push(ch);
                    *error = None;
                }
                KeyCode::Enter => {
                    let text = prompt.trim().to_owned();
                    if text.is_empty() {
                        *error = Some("Enter a question or prompt for the seat.".to_owned());
                    } else {
                        match validate_bare_identity(identity) {
                            Err(msg) => *error = Some(msg.to_owned()),
                            Ok(valid) => {
                                let by = valid.to_owned();
                                self.human_identity = by.clone();
                                let target_role = if *decide_mode {
                                    "planner".to_owned()
                                } else {
                                    seats
                                        .get(*seat_idx)
                                        .cloned()
                                        .unwrap_or_else(|| "planner".to_owned())
                                };
                                let target = format!("@{target_role}");
                                let rid = room_id.clone();
                                let rname = room_name.clone();
                                let decide = *decide_mode;
                                if let Some(tx) = tx.cloned() {
                                    let root = self.root.clone();
                                    self.busy = Some(BusyJob {
                                        label: if decide {
                                            format!(
                                                "Requesting decision from {target} in {rname}..."
                                            )
                                        } else {
                                            format!("Asking {target} in {rname}...")
                                        },
                                    });
                                    std::thread::spawn(move || {
                                        if decide {
                                            let rid_event = rid.clone();
                                            let res = run_async(async move {
                                                ratchet_ops::room_decide(
                                                    &root,
                                                    &ProcessEnv,
                                                    &target,
                                                    &text,
                                                    &by,
                                                    Some(&rid),
                                                    None,
                                                )
                                                .await
                                                .map(Box::new)
                                                .map_err(|e| e.to_string())
                                            });
                                            let _ = tx.send(BgEvent::RoomDecide {
                                                room_id: rid_event,
                                                result: res,
                                            });
                                        } else {
                                            let rid_event = rid.clone();
                                            let res = run_async(async move {
                                                ratchet_ops::room_ask(
                                                    &root,
                                                    &ProcessEnv,
                                                    &target,
                                                    &text,
                                                    &by,
                                                    Some(&rid),
                                                    None,
                                                )
                                                .await
                                                .map(Box::new)
                                                .map_err(|e| e.to_string())
                                            });
                                            let _ = tx.send(BgEvent::RoomAsk {
                                                room_id: rid_event,
                                                result: res,
                                            });
                                        }
                                    });
                                    return;
                                }
                            }
                        }
                    }
                }
                _ => {}
            },
            Modal::FreezePlan {
                room_id,
                message_id,
                title,
                identity,
                focus,
                error,
                ..
            } => match key.code {
                KeyCode::Esc => return,
                KeyCode::Tab | KeyCode::BackTab => {
                    *focus = match *focus {
                        FreezeField::Title => FreezeField::Identity,
                        FreezeField::Identity => FreezeField::Title,
                    };
                }
                KeyCode::Backspace if *focus == FreezeField::Title => {
                    title.pop();
                    *error = None;
                }
                KeyCode::Char(ch) if *focus == FreezeField::Title && is_plain_char(key) => {
                    title.push(ch);
                    *error = None;
                }
                KeyCode::Backspace if *focus == FreezeField::Identity => {
                    identity.pop();
                    *error = None;
                }
                KeyCode::Char(ch) if *focus == FreezeField::Identity && is_plain_char(key) => {
                    identity.push(ch);
                    *error = None;
                }
                KeyCode::Enter => match validate_bare_identity(identity) {
                    Err(msg) => *error = Some(msg.to_owned()),
                    Ok(valid) => {
                        let opt_title = title.trim();
                        let args = FreezeArgs {
                            selector: room_id,
                            by: valid,
                            from_message: message_id,
                            supersedes: None,
                            title: (!opt_title.is_empty()).then_some(opt_title),
                        };
                        match ratchet_ops::freeze_room(&self.root, &ProcessEnv, &args) {
                            Ok(outcome) => {
                                self.human_identity = valid.to_owned();
                                let tid = short_id(&outcome.task.id).to_owned();
                                self.reload();
                                self.set_toast(
                                    ToastLevel::Success,
                                    format!(
                                        "Froze plan -> task {tid} [{}]. Press [2] then [c] to run implementer.",
                                        outcome.task.state
                                    ),
                                );
                                return;
                            }
                            Err(err) => *error = Some(err.to_string()),
                        }
                    }
                },
                _ => {}
            },
            Modal::Discuss {
                topic,
                protocol,
                focus,
                error,
            } => match key.code {
                KeyCode::Esc => return,
                KeyCode::Tab | KeyCode::BackTab => {
                    *focus = match *focus {
                        DiscussField::Topic => DiscussField::Protocol,
                        DiscussField::Protocol => DiscussField::Topic,
                    };
                }
                KeyCode::Backspace if *focus == DiscussField::Topic => {
                    topic.pop();
                    *error = None;
                }
                KeyCode::Char(ch) if *focus == DiscussField::Topic && is_plain_char(key) => {
                    topic.push(ch);
                    *error = None;
                }
                KeyCode::Backspace if *focus == DiscussField::Protocol => {
                    protocol.pop();
                    *error = None;
                }
                KeyCode::Char(ch) if *focus == DiscussField::Protocol && is_plain_char(key) => {
                    protocol.push(ch);
                    *error = None;
                }
                KeyCode::Enter => {
                    let topic_text = topic.trim().to_owned();
                    if topic_text.is_empty() {
                        *error = Some("Enter a discussion topic.".to_owned());
                    } else if let Some(tx) = tx.cloned() {
                        let proto_path = protocol.trim();
                        let proto = (!proto_path.is_empty()).then(|| PathBuf::from(proto_path));
                        let root = self.root.clone();
                        self.busy = Some(BusyJob {
                            label: format!("Running discussion '{}'...", one_line(&topic_text, 28)),
                        });
                        std::thread::spawn(move || {
                            let res = run_async(async move {
                                ratchet_ops::discuss(
                                    &root,
                                    &ProcessEnv,
                                    Some(&topic_text),
                                    proto.as_deref(),
                                    None,
                                )
                                .await
                                .map(Box::new)
                                .map_err(|e| e.to_string())
                            });
                            let _ = tx.send(BgEvent::Discuss(res));
                        });
                        return;
                    }
                }
                _ => {}
            },
        }
        self.modal = Some(modal);
    }
}

/// Validate a bare human identity (non-empty, no whitespace, no `:` prefix).
pub fn validate_bare_identity(raw: &str) -> Result<&str, &'static str> {
    if raw.is_empty() || raw.contains(':') || ratchet_domain::pytext::has_space(raw) {
        return Err("Enter a bare name without spaces or ':' (recorded as human:<name>).");
    }
    Ok(raw)
}

fn is_plain_char(key: KeyEvent) -> bool {
    !key.modifiers.contains(KeyModifiers::CONTROL) && !key.modifiers.contains(KeyModifiers::ALT)
}

fn step_index(current: usize, len: usize, delta: isize) -> usize {
    if len == 0 {
        return 0;
    }
    if delta >= 0 {
        (current.saturating_add(delta as usize)).min(len - 1)
    } else {
        current.saturating_sub(delta.unsigned_abs())
    }
}

fn restore_index<T>(
    items: &[T],
    prev_id: Option<&str>,
    id_of: impl Fn(&T) -> Option<&str>,
) -> usize {
    if items.is_empty() {
        return 0;
    }
    if let Some(prev) = prev_id
        && let Some(pos) = items.iter().position(|item| id_of(item) == Some(prev))
    {
        return pos;
    }
    0
}

fn run_async<F, T>(future: F) -> Result<T, String>
where
    F: std::future::Future<Output = Result<T, String>>,
{
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| format!("cannot start async runtime: {e}"))?;
    rt.block_on(future)
}
