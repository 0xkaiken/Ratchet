//! Ratatui rendering for the interactive Ratchet terminal UI.

use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{
    Block, BorderType, Borders, Clear, List, ListItem, ListState, Paragraph, Wrap,
};
use ratchet_api::{TaskRow, TaskView};
use ratchet_domain::dump;
use ratchet_domain::json::Json;
use ratchet_domain::records::{Room, RoomStatus, RunStatus};
use ratchet_domain::vocab::ApprovalStatus;
use ratchet_ops::FeedEntry;

use crate::render::{one_line, short_id};
use crate::tui::state::{
    App, AskField, BuildField, DiscussField, FreezeField, Modal, RoomComposeField, Tab, ToastLevel,
};

// Palette: high-contrast obsidian accents over the terminal's native surface.
const AMBER: Color = Color::Rgb(240, 173, 78);
const EMERALD: Color = Color::Rgb(74, 222, 128);
const COBALT: Color = Color::Rgb(96, 165, 250);
const CORAL: Color = Color::Rgb(248, 113, 113);
const MUTED: Color = Color::Rgb(139, 148, 158);
const BORDER: Color = Color::Rgb(68, 76, 86);
const MODAL_BG: Color = Color::Rgb(22, 26, 33);
const MODAL_FG: Color = Color::Rgb(235, 240, 245);
const SELECTION_BG: Color = Color::Rgb(38, 46, 58);

const TASK_RAIL: [(&str, &str); 9] = [
    ("created", "Create"),
    ("context_ready", "Context"),
    ("plan_ready", "Plan"),
    ("implementing", "Impl"),
    ("implemented", "Built"),
    ("verifying", "Verify"),
    ("reviewing", "Review"),
    ("approval_required", "Approve"),
    ("done", "Done"),
];

pub fn render(frame: &mut Frame<'_>, app: &App) {
    let area = frame.area();
    if area.width < 20 || area.height < 8 {
        let msg = Paragraph::new("Resize terminal to at least 80x24 for Ratchet TUI.");
        frame.render_widget(msg, area);
        return;
    }

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(3),
            Constraint::Min(4),
            Constraint::Length(2),
        ])
        .split(area);

    render_masthead(frame, app, chunks[0]);

    if !app.initialized {
        render_uninitialized(frame, app, chunks[1]);
    } else {
        match app.tab {
            Tab::Overview => render_overview(frame, app, chunks[1]),
            Tab::Tasks => render_tasks(frame, app, chunks[1]),
            Tab::Rooms => render_rooms(frame, app, chunks[1]),
            Tab::Discussions => render_discussions(frame, app, chunks[1]),
            Tab::Runs => render_runs(frame, app, chunks[1]),
            Tab::Agents => render_agents(frame, app, chunks[1]),
        }
    }

    render_footer(frame, app, chunks[2]);

    if let Some(modal) = &app.modal {
        render_modal(frame, app, modal, area);
    }
}

fn render_masthead(frame: &mut Frame<'_>, app: &App, area: Rect) {
    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Length(1),
        ])
        .split(area);

    let ws_label = app
        .workspace
        .as_ref()
        .map(|w| w.name.clone())
        .unwrap_or_else(|| {
            app.root
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| app.root.display().to_string())
        });

    let mut top = vec![
        Span::styled(
            " ◆ RATCHET ",
            Style::default()
                .fg(Color::Black)
                .bg(AMBER)
                .add_modifier(Modifier::BOLD),
        ),
        Span::raw(" "),
        Span::styled(ws_label, Style::default().add_modifier(Modifier::BOLD)),
    ];

    if let Some(room) = &app.current_room {
        top.push(Span::styled("  │  Room ", Style::default().fg(MUTED)));
        top.push(Span::styled(
            &room.name,
            Style::default().fg(COBALT).add_modifier(Modifier::BOLD),
        ));
        let status_color = if room.status == "open" {
            EMERALD
        } else {
            MUTED
        };
        top.push(Span::styled(
            format!(" [{}]", room.status),
            Style::default().fg(status_color),
        ));
    }

    top.push(Span::styled("  │  ", Style::default().fg(MUTED)));
    if app.human_identity.is_empty() {
        top.push(Span::styled(
            "identity: unset [u]",
            Style::default().fg(MUTED),
        ));
    } else {
        top.push(Span::styled(
            format!("human:{}", app.human_identity),
            Style::default().fg(EMERALD).add_modifier(Modifier::BOLD),
        ));
    }

    if let Some(job) = &app.busy {
        top.push(Span::styled("  │  ", Style::default().fg(MUTED)));
        top.push(Span::styled(
            format!("{} {}", app.spinner_glyph(), job.label),
            Style::default().fg(AMBER).add_modifier(Modifier::BOLD),
        ));
    }

    frame.render_widget(Paragraph::new(Line::from(top)), rows[0]);

    let mut tabs = Vec::new();
    for tab in Tab::ALL {
        let count = match tab {
            Tab::Overview => None,
            Tab::Tasks => Some(app.tasks.len()),
            Tab::Rooms => Some(app.rooms.len()),
            Tab::Discussions => Some(app.discussions.len()),
            Tab::Runs => Some(app.runs.len()),
            Tab::Agents => Some(app.agents.len()),
        };
        let label = match count {
            Some(n) if app.initialized => format!(" [{}] {} ({n}) ", tab.digit(), tab.title()),
            _ => format!(" [{}] {} ", tab.digit(), tab.title()),
        };
        let style = if app.initialized && app.tab == tab {
            Style::default()
                .fg(Color::Black)
                .bg(AMBER)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(MUTED)
        };
        tabs.push(Span::styled(label, style));
        tabs.push(Span::raw(" "));
    }
    frame.render_widget(Paragraph::new(Line::from(tabs)), rows[1]);

    let divider = "─".repeat(usize::from(area.width));
    frame.render_widget(
        Paragraph::new(Span::styled(divider, Style::default().fg(BORDER))),
        rows[2],
    );
}

fn render_uninitialized(frame: &mut Frame<'_>, app: &App, area: Rect) {
    let box_area = centered_rect(area, 82, 78);
    let block = panel_block("Workspace Not Initialized", true);
    let mut lines = vec![
        Line::from(Span::styled(
            "Ratchet tracks tasks, evidence, reviews, Rooms, and approvals in a local SQLite ledger.",
            Style::default().add_modifier(Modifier::BOLD),
        )),
        Line::from(""),
        Line::from(vec![
            Span::styled("Folder: ", Style::default().fg(MUTED)),
            Span::raw(app.root.display().to_string()),
        ]),
        Line::from(vec![
            Span::styled("Creates: ", Style::default().fg(MUTED)),
            Span::raw("ratchet.yaml, .ratchet/profile.yaml, .ratchet/ratchet.sqlite3"),
        ]),
        Line::from(""),
        Line::from(Span::styled(
            "Detected coding agents on PATH:",
            Style::default().fg(AMBER).add_modifier(Modifier::BOLD),
        )),
    ];

    for runner in &app.detected_runners {
        let badge = if runner.installed {
            Span::styled(
                " [installed] ",
                Style::default().fg(EMERALD).add_modifier(Modifier::BOLD),
            )
        } else {
            Span::styled(" [not found] ", Style::default().fg(MUTED))
        };
        let cap = if runner.can_edit {
            "edit + read-only"
        } else {
            "read-only / planning"
        };
        lines.push(Line::from(vec![
            Span::raw("  "),
            badge,
            Span::styled(
                format!("{:<12}", runner.label),
                Style::default().add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                format!(
                    " cmd: {:<7} adapter: {:<16} ({cap})",
                    runner.command, runner.adapter
                ),
                Style::default().fg(MUTED),
            ),
        ]));
    }

    lines.push(Line::from(""));
    lines.push(Line::from(vec![
        Span::styled(
            " Press [i] or [Enter] ",
            Style::default()
                .fg(Color::Black)
                .bg(AMBER)
                .add_modifier(Modifier::BOLD),
        ),
        Span::raw(" to initialize this folder, or "),
        Span::styled(
            "[q]",
            Style::default().fg(AMBER).add_modifier(Modifier::BOLD),
        ),
        Span::raw(" to exit."),
    ]));

    let paragraph = Paragraph::new(lines)
        .block(block)
        .wrap(Wrap { trim: false });
    frame.render_widget(paragraph, box_area);
}

fn render_overview(frame: &mut Frame<'_>, app: &App, area: Rect) {
    let cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(58), Constraint::Percentage(42)])
        .split(area);

    let left = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Min(11), Constraint::Length(9)])
        .split(cols[0]);

    render_active_task_card(frame, app.active_task.as_ref(), left[0]);
    render_recent_tasks_card(frame, &app.tasks, left[1]);

    let right = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Min(9), Constraint::Length(9)])
        .split(cols[1]);

    render_workspace_summary_card(frame, app, right[0]);
    render_quick_actions_card(frame, app, right[1]);
}

fn render_active_task_card(frame: &mut Frame<'_>, active: Option<&TaskView>, area: Rect) {
    let block = panel_block("Active Task", active.is_some());
    let Some(view) = active else {
        let empty = Paragraph::new(vec![
            Line::from(""),
            Line::from(Span::styled(
                "No open task in progress.",
                Style::default().fg(MUTED),
            )),
            Line::from(""),
            Line::from(vec![
                Span::raw("Press "),
                Span::styled(
                    "[b]",
                    Style::default().fg(AMBER).add_modifier(Modifier::BOLD),
                ),
                Span::raw(" to start a build with a coding agent, or "),
                Span::styled(
                    "[n]",
                    Style::default().fg(AMBER).add_modifier(Modifier::BOLD),
                ),
                Span::raw(" to open a Room."),
            ]),
        ])
        .block(block)
        .wrap(Wrap { trim: false });
        frame.render_widget(empty, area);
        return;
    };

    let mut lines = vec![
        Line::from(vec![
            Span::styled(
                short_id(&view.task.id),
                Style::default().fg(MUTED).add_modifier(Modifier::BOLD),
            ),
            Span::raw("  "),
            Span::styled(
                one_line(&view.task.title, 70),
                Style::default().add_modifier(Modifier::BOLD),
            ),
        ]),
        Line::from(vec![
            Span::styled("State: ", Style::default().fg(MUTED)),
            state_badge(&view.task.state),
        ]),
        Line::from(""),
        task_rail_line(&view.task.state),
        Line::from(""),
    ];

    if let Some(t) = &view.last_transition {
        let seq = t
            .sequence
            .map(|s| format!(" (event #{s})"))
            .unwrap_or_default();
        lines.push(Line::from(vec![
            Span::styled("Last transition: ", Style::default().fg(MUTED)),
            Span::raw(format!("{} -> {}{seq}", t.from_state, t.to_state)),
        ]));
    }

    for edge in &view.edges {
        if edge.missing.is_empty() {
            lines.push(Line::from(vec![
                Span::styled("  -> ", Style::default().fg(EMERALD)),
                Span::raw(format!("{}: ready", edge.to_state)),
            ]));
        } else {
            lines.push(Line::from(vec![
                Span::styled("  -> ", Style::default().fg(AMBER)),
                Span::raw(format!("{}: missing ", edge.to_state)),
                Span::styled(edge.missing.join(", "), Style::default().fg(AMBER)),
            ]));
        }
    }

    if view.pending_approval || view.task.state == "approval_required" {
        lines.push(Line::from(""));
        lines.push(Line::from(vec![
            Span::styled(
                " APPROVAL GATE ",
                Style::default()
                    .fg(Color::Black)
                    .bg(AMBER)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::raw(" Press "),
            Span::styled(
                "[a]",
                Style::default().fg(AMBER).add_modifier(Modifier::BOLD),
            ),
            Span::raw(" to record deliberate human approval."),
        ]));
    }

    frame.render_widget(
        Paragraph::new(lines)
            .block(block)
            .wrap(Wrap { trim: false }),
        area,
    );
}

fn render_recent_tasks_card(frame: &mut Frame<'_>, tasks: &[TaskRow], area: Rect) {
    let block = panel_block("Recent Tasks", false);
    if tasks.is_empty() {
        let p = Paragraph::new(Span::styled(
            "No tasks recorded yet.",
            Style::default().fg(MUTED),
        ))
        .block(block);
        frame.render_widget(p, area);
        return;
    }
    let lines: Vec<Line<'_>> = tasks
        .iter()
        .take(6)
        .map(|t| {
            Line::from(vec![
                Span::styled(format!("{} ", short_id(&t.id)), Style::default().fg(MUTED)),
                state_badge(&t.state),
                Span::raw(format!("  {}", one_line(&t.title, 44))),
            ])
        })
        .collect();
    frame.render_widget(Paragraph::new(lines).block(block), area);
}

fn render_workspace_summary_card(frame: &mut Frame<'_>, app: &App, area: Rect) {
    let block = panel_block("Workspace", false);
    let mut lines = Vec::new();
    if let Some(ws) = &app.workspace {
        lines.push(Line::from(vec![
            Span::styled("Name: ", Style::default().fg(MUTED)),
            Span::styled(&ws.name, Style::default().add_modifier(Modifier::BOLD)),
            Span::styled(
                format!("  ({})", short_id(&ws.id)),
                Style::default().fg(MUTED),
            ),
        ]));
    }
    lines.push(Line::from(vec![
        Span::styled("Root: ", Style::default().fg(MUTED)),
        Span::raw(one_line(&app.root.display().to_string(), 42)),
    ]));
    let pending = app
        .tasks
        .iter()
        .filter(|t| t.state == "approval_required")
        .count();
    let done = app.tasks.iter().filter(|t| t.state == "done").count();
    lines.push(Line::from(vec![
        Span::styled("Tasks: ", Style::default().fg(MUTED)),
        Span::raw(format!("{} total · {} done", app.tasks.len(), done)),
        if pending > 0 {
            Span::styled(
                format!(" · {pending} awaiting approval"),
                Style::default().fg(AMBER).add_modifier(Modifier::BOLD),
            )
        } else {
            Span::raw("")
        },
    ]));
    lines.push(Line::from(vec![
        Span::styled("Rooms: ", Style::default().fg(MUTED)),
        Span::raw(format!(
            "{} total · {} discussions · {} runs",
            app.rooms.len(),
            app.discussions.len(),
            app.runs.len()
        )),
    ]));
    lines.push(Line::from(""));
    lines.push(Line::from(Span::styled(
        "Configured Runner Agents:",
        Style::default().fg(COBALT).add_modifier(Modifier::BOLD),
    )));
    if app.agents.is_empty() {
        lines.push(Line::from(Span::styled(
            "  None configured in ratchet.yaml (check [6] Agents)",
            Style::default().fg(MUTED),
        )));
    } else {
        for agent in app.agents.iter().take(4) {
            lines.push(Line::from(vec![
                Span::styled(
                    format!("  {:<10}", agent.name),
                    Style::default().add_modifier(Modifier::BOLD),
                ),
                Span::styled(
                    format!(" {} · {}", agent.adapter, agent.model_display),
                    Style::default().fg(MUTED),
                ),
            ]));
        }
    }
    frame.render_widget(
        Paragraph::new(lines)
            .block(block)
            .wrap(Wrap { trim: false }),
        area,
    );
}

fn render_quick_actions_card(frame: &mut Frame<'_>, app: &App, area: Rect) {
    let block = panel_block("Quick Actions", false);
    let mut lines = vec![
        key_line("[b]", "Start a new build task"),
        key_line("[c]", "Continue parked task"),
        key_line("[a]", "Approve task awaiting human gate"),
        key_line("[p]", "Ask a configured coding agent"),
        key_line("[n]", "Create a new persistent Room"),
        key_line("[d]", "Run a bounded multi-agent discussion"),
    ];
    if app.human_identity.is_empty() {
        lines.push(key_line("[u]", "Set human:<name> provenance identity"));
    }
    frame.render_widget(Paragraph::new(lines).block(block), area);
}

fn render_tasks(frame: &mut Frame<'_>, app: &App, area: Rect) {
    let cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(36), Constraint::Percentage(64)])
        .split(area);

    let items: Vec<ListItem<'_>> = app
        .tasks
        .iter()
        .map(|task| {
            let line = Line::from(vec![
                Span::styled(
                    format!("{} ", short_id(&task.id)),
                    Style::default().fg(MUTED),
                ),
                state_badge(&task.state),
                Span::raw(format!(" {}", one_line(&task.title, 28))),
            ]);
            ListItem::new(line)
        })
        .collect();

    let list_block = panel_block(&format!("Tasks ({})", app.tasks.len()), true);
    if items.is_empty() {
        frame.render_widget(
            Paragraph::new(Span::styled(
                "No tasks yet. Press [b] to start a build.",
                Style::default().fg(MUTED),
            ))
            .block(list_block),
            cols[0],
        );
    } else {
        let list = List::new(items)
            .block(list_block)
            .highlight_style(
                Style::default()
                    .bg(SELECTION_BG)
                    .add_modifier(Modifier::BOLD),
            )
            .highlight_symbol("▸ ");
        let mut state = ListState::default();
        state.select(Some(app.task_idx));
        frame.render_stateful_widget(list, cols[0], &mut state);
    }

    let detail_block = panel_block("Task Ledger  [J/K scroll · v artifacts · a approve]", false);
    let Some(ledger) = &app.selected_task_ledger else {
        frame.render_widget(
            Paragraph::new(Span::styled(
                "Select a task to inspect its ledger.",
                Style::default().fg(MUTED),
            ))
            .block(detail_block),
            cols[1],
        );
        return;
    };

    let task = &ledger.task;
    let mut lines = vec![
        Line::from(vec![
            Span::styled(format!("Task {}  ", task.id), Style::default().fg(MUTED)),
            state_badge(task.state.as_str()),
        ]),
        Line::from(Span::styled(
            one_line(&task.title, 120),
            Style::default().add_modifier(Modifier::BOLD),
        )),
        Line::from(Span::styled(
            format!("Created {}", dump::iso_seconds(&task.created_at)),
            Style::default().fg(MUTED),
        )),
        Line::from(""),
        task_rail_line(task.state.as_str()),
        Line::from(""),
    ];

    if !ledger.view.edges.is_empty() {
        lines.push(section_header("Legal Next Transitions"));
        for edge in &ledger.view.edges {
            if edge.missing.is_empty() {
                lines.push(Line::from(vec![
                    Span::styled("  ✓ ", Style::default().fg(EMERALD)),
                    Span::raw(format!("-> {} (ready)", edge.to_state)),
                ]));
            } else {
                lines.push(Line::from(vec![
                    Span::styled("  ○ ", Style::default().fg(AMBER)),
                    Span::raw(format!("-> {}  missing: ", edge.to_state)),
                    Span::styled(edge.missing.join(", "), Style::default().fg(AMBER)),
                ]));
            }
        }
        lines.push(Line::from(""));
    }

    lines.push(section_header(&format!(
        "Transitions ({})",
        ledger.transitions.len()
    )));
    if ledger.transitions.is_empty() {
        lines.push(Line::from(Span::styled(
            "  none recorded",
            Style::default().fg(MUTED),
        )));
    } else {
        for t in &ledger.transitions {
            let seq = t.sequence.map(|s| format!("#{s} ")).unwrap_or_default();
            lines.push(Line::from(vec![
                Span::styled(format!("  {seq}"), Style::default().fg(MUTED)),
                Span::raw(format!("{} -> {}  ", t.from_state, t.to_state)),
                Span::styled(dump::iso_seconds(&t.at), Style::default().fg(MUTED)),
            ]));
        }
    }

    lines.push(Line::from(""));
    lines.push(section_header(&format!(
        "Evidence ({})",
        ledger.evidence.len()
    )));
    if ledger.evidence.is_empty() {
        lines.push(Line::from(Span::styled(
            "  none recorded",
            Style::default().fg(MUTED),
        )));
    } else {
        for ev in &ledger.evidence {
            lines.push(Line::from(vec![
                Span::styled("  ✓ ", Style::default().fg(EMERALD)),
                Span::styled(
                    ev.kind.as_str(),
                    Style::default().add_modifier(Modifier::BOLD),
                ),
                Span::styled(
                    format!(" by {}", ev.produced_by),
                    Style::default().fg(MUTED),
                ),
            ]));
        }
    }

    lines.push(Line::from(""));
    lines.push(section_header(&format!(
        "Approvals ({})",
        ledger.approvals.len()
    )));
    if ledger.approvals.is_empty() {
        lines.push(Line::from(Span::styled(
            "  none recorded",
            Style::default().fg(MUTED),
        )));
    } else {
        for ap in &ledger.approvals {
            let color = match ap.status {
                ApprovalStatus::Approved => EMERALD,
                ApprovalStatus::Pending => AMBER,
                ApprovalStatus::Rejected => CORAL,
            };
            let by = ap
                .decided_by
                .as_deref()
                .map(|d| format!(" by {d}"))
                .unwrap_or_default();
            lines.push(Line::from(vec![
                Span::styled(format!("  [{}] ", ap.status), Style::default().fg(color)),
                Span::raw(format!("{}{by}", ap.action)),
                Span::styled(
                    format!(
                        " — {}",
                        one_line(ap.reason.as_deref().unwrap_or_default(), 64)
                    ),
                    Style::default().fg(MUTED),
                ),
            ]));
        }
    }

    lines.push(Line::from(""));
    lines.push(section_header(&format!(
        "Artifacts ({}) — press [v] for full content",
        ledger.artifacts.len()
    )));
    if ledger.artifacts.is_empty() {
        lines.push(Line::from(Span::styled(
            "  none recorded",
            Style::default().fg(MUTED),
        )));
    } else {
        for art in &ledger.artifacts {
            let preview = one_line(art.content.as_deref().unwrap_or_default(), 72);
            lines.push(Line::from(vec![
                Span::styled(
                    format!("  {} {} ", art.kind, short_id(&art.id)),
                    Style::default().fg(COBALT),
                ),
                Span::styled(preview, Style::default().fg(MUTED)),
            ]));
        }
    }

    let detail = Paragraph::new(lines)
        .block(detail_block)
        .wrap(Wrap { trim: false })
        .scroll((app.detail_scroll, 0));
    frame.render_widget(detail, cols[1]);
}

fn render_rooms(frame: &mut Frame<'_>, app: &App, area: Rect) {
    let cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(32), Constraint::Percentage(68)])
        .split(area);

    let items: Vec<ListItem<'_>> = app
        .rooms
        .iter()
        .map(|state| {
            let marker = if state.current { "* " } else { "  " };
            let status_color = if state.room.status == RoomStatus::Open {
                EMERALD
            } else {
                MUTED
            };
            ListItem::new(Line::from(vec![
                Span::styled(
                    marker,
                    Style::default().fg(AMBER).add_modifier(Modifier::BOLD),
                ),
                Span::styled(
                    format!("[{}] ", state.room.status.as_str()),
                    Style::default().fg(status_color),
                ),
                Span::raw(one_line(&state.room.name, 24)),
                Span::styled(
                    format!(" ({})", state.room.members.len()),
                    Style::default().fg(MUTED),
                ),
            ]))
        })
        .collect();

    let list_block = panel_block(&format!("Rooms ({})", app.rooms.len()), true);
    if items.is_empty() {
        frame.render_widget(
            Paragraph::new(Span::styled(
                "No Rooms yet. Press [n] to create one.",
                Style::default().fg(MUTED),
            ))
            .block(list_block),
            cols[0],
        );
    } else {
        let list = List::new(items)
            .block(list_block)
            .highlight_style(
                Style::default()
                    .bg(SELECTION_BG)
                    .add_modifier(Modifier::BOLD),
            )
            .highlight_symbol("▸ ");
        let mut state = ListState::default();
        state.select(Some(app.room_idx));
        frame.render_stateful_widget(list, cols[0], &mut state);
    }

    let right = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(4), Constraint::Min(6)])
        .split(cols[1]);

    let Some((room, feed)) = &app.selected_room else {
        frame.render_widget(
            Paragraph::new(Span::styled(
                "Select a Room to inspect its seats and canonical feed.",
                Style::default().fg(MUTED),
            ))
            .block(panel_block("Room Feed", false)),
            cols[1],
        );
        return;
    };

    render_room_seats(frame, room, right[0]);
    render_room_feed(frame, room, feed, app.detail_scroll, right[1]);
}

fn render_room_seats(frame: &mut Frame<'_>, room: &Room, area: Rect) {
    let status_color = if room.status == RoomStatus::Open {
        EMERALD
    } else {
        MUTED
    };
    let mut members: Vec<_> = room.members.iter().collect();
    members.sort_by(|a, b| a.role.cmp(&b.role));

    let mut seat_spans = Vec::new();
    if members.is_empty() {
        seat_spans.push(Span::styled(
            "No seats bound yet.",
            Style::default().fg(MUTED),
        ));
    } else {
        for (i, m) in members.iter().enumerate() {
            if i > 0 {
                seat_spans.push(Span::styled("  ·  ", Style::default().fg(MUTED)));
            }
            seat_spans.push(Span::styled(
                format!("@{}", m.role),
                Style::default().fg(COBALT).add_modifier(Modifier::BOLD),
            ));
            seat_spans.push(Span::styled(" -> ", Style::default().fg(MUTED)));
            seat_spans.push(Span::raw(&m.agent));
        }
    }

    let lines = vec![
        Line::from(vec![
            Span::styled(&room.name, Style::default().add_modifier(Modifier::BOLD)),
            Span::styled(
                format!("  {}  ", short_id(&room.id)),
                Style::default().fg(MUTED),
            ),
            Span::styled(
                format!("[{}]", room.status.as_str()),
                Style::default()
                    .fg(status_color)
                    .add_modifier(Modifier::BOLD),
            ),
        ]),
        Line::from(seat_spans),
    ];

    frame.render_widget(
        Paragraph::new(lines)
            .block(panel_block("Seats", false))
            .wrap(Wrap { trim: false }),
        area,
    );
}

fn render_room_feed(
    frame: &mut Frame<'_>,
    room: &Room,
    feed: &[FeedEntry],
    scroll: u16,
    area: Rect,
) {
    let title = format!(
        "Canonical Feed ({}) — [m] message · [f] freeze · [w] graph/why",
        feed.len()
    );
    let block = panel_block(&title, false);
    if feed.is_empty() {
        let hint = if room.status == RoomStatus::Open {
            "Feed is empty. Press [m] to ask a bound seat or request a decision from @planner."
        } else {
            "Feed is empty (Room closed)."
        };
        frame.render_widget(
            Paragraph::new(Span::styled(hint, Style::default().fg(MUTED)))
                .block(block)
                .wrap(Wrap { trim: false }),
            area,
        );
        return;
    }

    let mut lines = Vec::new();
    for entry in feed {
        let source_color = match entry.source {
            "human" => COBALT,
            "agent" => EMERALD,
            "ratchet" => AMBER,
            _ => MUTED,
        };
        let sender = entry.sender.as_deref().unwrap_or(entry.source);
        let recipient = entry
            .recipient
            .as_deref()
            .map(|r| format!(" -> {r}"))
            .unwrap_or_default();
        lines.push(Line::from(vec![
            Span::styled(format!("#{} ", entry.sequence), Style::default().fg(MUTED)),
            Span::styled(
                format!("{sender}{recipient}"),
                Style::default()
                    .fg(source_color)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                format!("  [{}]  {}", entry.kind, dump::iso_seconds(&entry.at)),
                Style::default().fg(MUTED),
            ),
        ]));
        for body_line in entry.text.lines() {
            lines.push(Line::from(format!("    {body_line}")));
        }
        lines.push(Line::from(""));
    }

    frame.render_widget(
        Paragraph::new(lines)
            .block(block)
            .wrap(Wrap { trim: false })
            .scroll((scroll, 0)),
        area,
    );
}

fn render_discussions(frame: &mut Frame<'_>, app: &App, area: Rect) {
    let cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(34), Constraint::Percentage(66)])
        .split(area);

    let items: Vec<ListItem<'_>> = app
        .discussions
        .iter()
        .map(|d| {
            let id = d.execution_id.as_deref().map(short_id).unwrap_or("?");
            let topic = d.topic.as_deref().unwrap_or("(untitled)");
            let status = d
                .progress
                .as_ref()
                .and_then(|p| p.get("status"))
                .and_then(Json::as_str)
                .unwrap_or("unknown");
            let color = match status {
                "completed" => EMERALD,
                "escalated" => CORAL,
                _ => AMBER,
            };
            ListItem::new(Line::from(vec![
                Span::styled(format!("{id} "), Style::default().fg(MUTED)),
                Span::styled(format!("[{status}] "), Style::default().fg(color)),
                Span::raw(one_line(topic, 26)),
            ]))
        })
        .collect();

    let list_block = panel_block(&format!("Discussions ({})", app.discussions.len()), true);
    if items.is_empty() {
        frame.render_widget(
            Paragraph::new(Span::styled(
                "No discussions yet. Press [d] to start a bounded debate.",
                Style::default().fg(MUTED),
            ))
            .block(list_block),
            cols[0],
        );
    } else {
        let list = List::new(items)
            .block(list_block)
            .highlight_style(
                Style::default()
                    .bg(SELECTION_BG)
                    .add_modifier(Modifier::BOLD),
            )
            .highlight_symbol("▸ ");
        let mut state = ListState::default();
        state.select(Some(app.discussion_idx));
        frame.render_stateful_widget(list, cols[0], &mut state);
    }

    let detail_block = panel_block("Discussion Ledger  [d new · c resume · J/K scroll]", false);
    let Some(disc) = app.discussions.get(app.discussion_idx) else {
        frame.render_widget(
            Paragraph::new(Span::styled(
                "Select a discussion to inspect protocol progress and outputs.",
                Style::default().fg(MUTED),
            ))
            .block(detail_block),
            cols[1],
        );
        return;
    };

    let mut lines = vec![
        Line::from(Span::styled(
            disc.topic.as_deref().unwrap_or("(no topic)"),
            Style::default().add_modifier(Modifier::BOLD),
        )),
        Line::from(vec![
            Span::styled("Execution: ", Style::default().fg(MUTED)),
            Span::raw(disc.execution_id.as_deref().unwrap_or("-")),
            Span::styled("  Room: ", Style::default().fg(MUTED)),
            Span::raw(disc.room_id.as_deref().map(short_id).unwrap_or("-")),
        ]),
    ];

    if let Some((name, version)) = &disc.protocol {
        lines.push(Line::from(vec![
            Span::styled("Protocol: ", Style::default().fg(MUTED)),
            Span::raw(format!("{name} v{version}")),
        ]));
    }
    if let Some(progress) = &disc.progress {
        let status = json_str(progress.get("status"));
        let completed = json_str(progress.get("completed_stages"));
        let total = json_str(progress.get("total_stages"));
        lines.push(Line::from(vec![
            Span::styled("Progress: ", Style::default().fg(MUTED)),
            Span::styled(
                format!("{status} ({completed}/{total} stages)"),
                Style::default().fg(AMBER).add_modifier(Modifier::BOLD),
            ),
        ]));
    }
    if let Some(next) = &disc.next_action {
        lines.push(Line::from(vec![
            Span::styled("Next: ", Style::default().fg(COBALT)),
            Span::raw(next),
        ]));
    }
    if let Some((code, msg)) = &disc.error {
        lines.push(Line::from(Span::styled(
            format!("Error ({code}): {msg}"),
            Style::default().fg(CORAL),
        )));
    }

    lines.push(Line::from(""));
    lines.push(section_header(&format!("Outputs ({})", disc.outputs.len())));
    if disc.outputs.is_empty() {
        lines.push(Line::from(Span::styled(
            "  No stage outputs recorded yet.",
            Style::default().fg(MUTED),
        )));
    } else {
        for output in &disc.outputs {
            let stage = json_str(output.get("stage"));
            let occ = json_str(output.get("occurrence"));
            let sender = json_str(output.get("sender"));
            let kind = json_str(output.get("type"));
            let content = json_str(output.get("content"));
            lines.push(Line::from(vec![
                Span::styled(
                    format!("{stage} [{occ}] "),
                    Style::default().fg(AMBER).add_modifier(Modifier::BOLD),
                ),
                Span::styled(
                    format!("{sender} "),
                    Style::default().fg(EMERALD).add_modifier(Modifier::BOLD),
                ),
                Span::styled(format!("/{kind}"), Style::default().fg(MUTED)),
            ]));
            for body_line in content.lines() {
                lines.push(Line::from(format!("  {body_line}")));
            }
            lines.push(Line::from(""));
        }
    }

    frame.render_widget(
        Paragraph::new(lines)
            .block(detail_block)
            .wrap(Wrap { trim: false })
            .scroll((app.detail_scroll, 0)),
        cols[1],
    );
}

fn render_runs(frame: &mut Frame<'_>, app: &App, area: Rect) {
    let cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(42), Constraint::Percentage(58)])
        .split(area);

    let items: Vec<ListItem<'_>> = app
        .runs
        .iter()
        .map(|run| {
            let color = match run.status {
                RunStatus::Succeeded => EMERALD,
                RunStatus::Running => COBALT,
                RunStatus::Failed => CORAL,
                RunStatus::Cancelled => AMBER,
            };
            ListItem::new(Line::from(vec![
                Span::styled(
                    format!("{} ", short_id(&run.id)),
                    Style::default().fg(MUTED),
                ),
                Span::styled(
                    format!("{:<9} ", run.status.as_str()),
                    Style::default().fg(color).add_modifier(Modifier::BOLD),
                ),
                Span::raw(format!("{} ({})", run.agent, run.role.as_str())),
            ]))
        })
        .collect();

    let list_block = panel_block(&format!("Runs ({})", app.runs.len()), true);
    if items.is_empty() {
        frame.render_widget(
            Paragraph::new(Span::styled(
                "No runs recorded yet.",
                Style::default().fg(MUTED),
            ))
            .block(list_block),
            cols[0],
        );
    } else {
        let list = List::new(items)
            .block(list_block)
            .highlight_style(
                Style::default()
                    .bg(SELECTION_BG)
                    .add_modifier(Modifier::BOLD),
            )
            .highlight_symbol("▸ ");
        let mut state = ListState::default();
        state.select(Some(app.run_idx));
        frame.render_stateful_widget(list, cols[0], &mut state);
    }

    let detail_block = panel_block("Run Detail  [v full artifacts · J/K scroll]", false);
    let Some(detail) = &app.selected_run else {
        frame.render_widget(
            Paragraph::new(Span::styled(
                "Select a run to inspect its artifacts and events.",
                Style::default().fg(MUTED),
            ))
            .block(detail_block),
            cols[1],
        );
        return;
    };

    let run = &detail.run;
    let mut lines = vec![
        Line::from(vec![
            Span::styled("Run: ", Style::default().fg(MUTED)),
            Span::styled(&run.id, Style::default().add_modifier(Modifier::BOLD)),
        ]),
        Line::from(vec![
            Span::styled("Agent: ", Style::default().fg(MUTED)),
            Span::raw(&run.agent),
            Span::styled("  Role: ", Style::default().fg(MUTED)),
            Span::raw(run.role.as_str()),
            Span::styled("  Status: ", Style::default().fg(MUTED)),
            Span::raw(run.status.as_str()),
        ]),
        Line::from(vec![
            Span::styled("Model: ", Style::default().fg(MUTED)),
            Span::raw(
                run.resolved_model
                    .as_deref()
                    .or(run.model.as_deref())
                    .unwrap_or("runner default"),
            ),
            Span::styled("  Backend: ", Style::default().fg(MUTED)),
            Span::raw(run.backend.as_deref().unwrap_or("runner")),
        ]),
        Line::from(vec![
            Span::styled("Started: ", Style::default().fg(MUTED)),
            Span::raw(dump::iso_seconds(&run.started_at)),
            Span::styled("  Ended: ", Style::default().fg(MUTED)),
            Span::raw(
                run.ended_at
                    .as_deref()
                    .map(dump::iso_seconds)
                    .unwrap_or_else(|| "-".to_owned()),
            ),
        ]),
    ];

    if run.input_size.is_some() || run.output_size.is_some() {
        let fmt = |v: Option<i64>| v.map_or_else(|| "-".to_owned(), |n| n.to_string());
        lines.push(Line::from(vec![
            Span::styled("Usage: ", Style::default().fg(MUTED)),
            Span::raw(format!(
                "in {} | out {}",
                fmt(run.input_size),
                fmt(run.output_size)
            )),
        ]));
    }

    lines.push(Line::from(""));
    lines.push(section_header(&format!(
        "Artifacts ({})",
        detail.artifacts.len()
    )));
    if detail.artifacts.is_empty() {
        lines.push(Line::from(Span::styled(
            "  none",
            Style::default().fg(MUTED),
        )));
    } else {
        for art in &detail.artifacts {
            lines.push(Line::from(vec![
                Span::styled(
                    format!("  {} {}  ", art.kind, short_id(&art.id)),
                    Style::default().fg(COBALT),
                ),
                Span::raw(one_line(art.content.as_deref().unwrap_or_default(), 68)),
            ]));
        }
    }

    lines.push(Line::from(""));
    lines.push(section_header(&format!("Events ({})", detail.events.len())));
    if detail.events.is_empty() {
        lines.push(Line::from(Span::styled(
            "  none",
            Style::default().fg(MUTED),
        )));
    } else {
        for ev in &detail.events {
            lines.push(Line::from(vec![
                Span::styled(
                    format!("  #{} ", ev.sequence.unwrap_or_default()),
                    Style::default().fg(MUTED),
                ),
                Span::styled(ev.kind.as_str(), Style::default().fg(AMBER)),
                Span::raw(format!(" — {}", one_line(&ev.content, 68))),
            ]));
        }
    }

    frame.render_widget(
        Paragraph::new(lines)
            .block(detail_block)
            .wrap(Wrap { trim: false })
            .scroll((app.detail_scroll, 0)),
        cols[1],
    );
}

fn render_agents(frame: &mut Frame<'_>, app: &App, area: Rect) {
    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Percentage(55), Constraint::Percentage(45)])
        .split(area);

    let cfg_block = panel_block(
        &format!(
            "Configured Runner Agents in ratchet.yaml ({}) — [p] ask selected",
            app.agents.len()
        ),
        true,
    );
    if app.agents.is_empty() {
        let hint = Paragraph::new(vec![
            Line::from(Span::styled(
                "No agents configured in ratchet.yaml yet.",
                Style::default().fg(AMBER),
            )),
            Line::from(""),
            Line::from("Add an installed coding-agent runner to ratchet.yaml:"),
            Line::from(Span::styled(
                "  agents:",
                Style::default().fg(COBALT),
            )),
            Line::from(Span::styled(
                "    codex: { backend: runner, adapter: codex_cli, runner: { grant: workspace_write } }",
                Style::default().fg(COBALT),
            )),
            Line::from(Span::styled(
                "    claude: { backend: runner, adapter: claude_code }",
                Style::default().fg(COBALT),
            )),
        ])
        .block(cfg_block)
        .wrap(Wrap { trim: false });
        frame.render_widget(hint, rows[0]);
    } else {
        let items: Vec<ListItem<'_>> = app
            .agents
            .iter()
            .map(|a| {
                ListItem::new(Line::from(vec![
                    Span::styled(
                        format!("{:<12} ", a.name),
                        Style::default().add_modifier(Modifier::BOLD),
                    ),
                    Span::styled(format!("{:<16} ", a.adapter), Style::default().fg(COBALT)),
                    Span::raw(format!("{:<26} ", a.model_display)),
                    Span::styled(&a.auth, Style::default().fg(EMERALD)),
                ]))
            })
            .collect();
        let list = List::new(items)
            .block(cfg_block)
            .highlight_style(
                Style::default()
                    .bg(SELECTION_BG)
                    .add_modifier(Modifier::BOLD),
            )
            .highlight_symbol("▸ ");
        let mut state = ListState::default();
        state.select(Some(app.agent_idx));
        frame.render_stateful_widget(list, rows[0], &mut state);
    }

    let detected_block = panel_block("Coding Agents Detected on This Machine (PATH)", false);
    let mut lines = Vec::new();
    for runner in &app.detected_runners {
        let status = if runner.installed {
            Span::styled(" installed ", Style::default().fg(Color::Black).bg(EMERALD))
        } else {
            Span::styled(" missing   ", Style::default().fg(MUTED))
        };
        let cap = if runner.can_edit {
            "can edit files (implementer / planner / reviewer)"
        } else {
            "read-only (planner / reviewer / researcher)"
        };
        lines.push(Line::from(vec![
            status,
            Span::raw("  "),
            Span::styled(
                format!("{:<13}", runner.label),
                Style::default().add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                format!(
                    "cli: {:<7} adapter: {:<16} ",
                    runner.command, runner.adapter
                ),
                Style::default().fg(COBALT),
            ),
            Span::styled(cap, Style::default().fg(MUTED)),
        ]));
    }
    lines.push(Line::from(""));
    lines.push(Line::from(Span::styled(
        "Authentication is owned by each runner CLI (sign in with `claude`, `codex`, or `agy`).",
        Style::default().fg(MUTED),
    )));
    frame.render_widget(
        Paragraph::new(lines)
            .block(detected_block)
            .wrap(Wrap { trim: false }),
        rows[1],
    );
}

fn render_footer(frame: &mut Frame<'_>, app: &App, area: Rect) {
    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(1), Constraint::Length(1)])
        .split(area);

    let status_line = if let Some(job) = &app.busy {
        Line::from(vec![
            Span::styled(
                format!(" {} RUNNING ", app.spinner_glyph()),
                Style::default()
                    .fg(Color::Black)
                    .bg(AMBER)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::raw(" "),
            Span::styled(&job.label, Style::default().fg(AMBER)),
        ])
    } else if let Some(toast) = &app.toast {
        let (badge, color) = match toast.level {
            ToastLevel::Success => (" OK ", EMERALD),
            ToastLevel::Error => (" ERR ", CORAL),
            ToastLevel::Info => (" INFO ", COBALT),
        };
        Line::from(vec![
            Span::styled(
                badge,
                Style::default()
                    .fg(Color::Black)
                    .bg(color)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::raw(" "),
            Span::styled(&toast.message, Style::default().fg(color)),
        ])
    } else {
        Line::from(Span::styled(
            " Ratchet — local-first coding-agent orchestration",
            Style::default().fg(MUTED),
        ))
    };
    frame.render_widget(Paragraph::new(status_line), rows[0]);

    let hints = if !app.initialized {
        "[i/Enter] Init workspace  [r] Refresh  [?] Help  [q] Quit"
    } else {
        match app.tab {
            Tab::Overview => {
                "[1-6] Tabs  [b] Build  [c] Continue  [a] Approve  [p] Ask  [n] Room  [d] Discuss  [u] Identity  [?] Help  [q] Quit"
            }
            Tab::Tasks => {
                "[j/k] Select  [J/K] Scroll  [v] Artifacts  [b] Build  [c] Continue  [s] Settle  [a] Approve  [r] Refresh  [?] Help  [q] Quit"
            }
            Tab::Rooms => {
                "[j/k] Select  [J/K] Scroll  [n] New  [m] Message  [f] Freeze  [w] Graph/Why  [o] Open  [x] Close  [?] Help  [q] Quit"
            }
            Tab::Discussions => {
                "[j/k] Select  [J/K] Scroll  [d] New discussion  [c] Resume  [r] Refresh  [?] Help  [q] Quit"
            }
            Tab::Runs => {
                "[j/k] Select  [J/K] Scroll  [v] Full artifacts  [r] Refresh  [?] Help  [q] Quit"
            }
            Tab::Agents => {
                "[j/k] Select  [p] Ask agent  [b] Build  [r] Refresh  [?] Help  [q] Quit"
            }
        }
    };
    frame.render_widget(
        Paragraph::new(Span::styled(
            format!(" {hints}"),
            Style::default().fg(MUTED),
        )),
        rows[1],
    );
}

fn render_modal(frame: &mut Frame<'_>, app: &App, modal: &Modal, area: Rect) {
    match modal {
        Modal::Help { scroll } => {
            let popup = centered_rect(area, 78, 80);
            frame.render_widget(Clear, popup);
            let lines = vec![
                section_header("Navigation"),
                key_line(
                    "1..6 / Tab / Shift+Tab",
                    "Switch between Overview, Tasks, Rooms, Discussions, Runs, Agents",
                ),
                key_line("j/k or Down/Up", "Move list selection"),
                key_line("J/K or PgDn/PgUp", "Scroll detail pane"),
                key_line("g / G", "Jump to first / last item"),
                key_line("r", "Reload SQLite ledger and config from disk"),
                key_line(
                    "u",
                    "Set explicit human:<name> provenance identity for this session",
                ),
                key_line("q / Ctrl+C", "Close modal or quit Ratchet TUI"),
                Line::from(""),
                section_header("Tasks & Builds"),
                key_line("b", "Start a new runner build (ratchet build)"),
                key_line("c", "Continue parked task or resume selected discussion"),
                key_line("s (on Tasks)", "Continue task with --settle-interrupted"),
                key_line(
                    "a",
                    "Approve a task at approval_required (deliberate human gate)",
                ),
                key_line(
                    "v / Enter (Tasks/Runs)",
                    "View full recorded artifacts / diffs",
                ),
                Line::from(""),
                section_header("Rooms & Provenance"),
                key_line("n", "Create a new persistent Room"),
                key_line(
                    "m (on Rooms)",
                    "Message a bound seat (@role ask or @planner decide)",
                ),
                key_line(
                    "f (on Rooms)",
                    "Freeze the latest planner reply into a canonical plan + task",
                ),
                key_line(
                    "w / Enter (on Rooms)",
                    "Inspect Room plan/decision/finding graph & run `why`",
                ),
                key_line(
                    "o / x (on Rooms)",
                    "Reopen (make current) or close the selected Room",
                ),
                Line::from(""),
                section_header("Discussions & Agents"),
                key_line("d", "Start a bounded multi-agent discussion"),
                key_line("p", "Send a one-shot prompt to a configured runner agent"),
            ];
            let block = modal_block("Ratchet Keybindings  [Esc/q/? to close]");
            frame.render_widget(
                Paragraph::new(lines)
                    .style(modal_style())
                    .block(block)
                    .wrap(Wrap { trim: false })
                    .scroll((*scroll, 0)),
                popup,
            );
        }
        Modal::Identity { input, error } => {
            let popup = centered_rect(area, 64, 34);
            frame.render_widget(Clear, popup);
            let mut lines = vec![
                Line::from("Enter a bare human identity recorded as human:<name>."),
                Line::from(Span::styled(
                    "Ratchet never infers provenance from your OS username.",
                    Style::default().fg(MUTED),
                )),
                Line::from(""),
                input_field("Identity", input, true),
                Line::from(""),
                Line::from(Span::styled(
                    "[Enter] Save   [Esc] Cancel",
                    Style::default().fg(MUTED),
                )),
            ];
            if let Some(err) = error {
                lines.push(Line::from(Span::styled(err, Style::default().fg(CORAL))));
            }
            frame.render_widget(
                Paragraph::new(lines)
                    .style(modal_style())
                    .block(modal_block("Human Provenance Identity"))
                    .wrap(Wrap { trim: false }),
                popup,
            );
        }
        Modal::Approve {
            task_id,
            task_title,
            identity,
            error,
        } => {
            let popup = centered_rect(area, 70, 42);
            frame.render_widget(Clear, popup);
            let mut lines = vec![
                Line::from(vec![
                    Span::styled("Task: ", Style::default().fg(MUTED)),
                    Span::styled(
                        short_id(task_id),
                        Style::default().fg(AMBER).add_modifier(Modifier::BOLD),
                    ),
                    Span::raw(format!("  {}", one_line(task_title, 54))),
                ]),
                Line::from(""),
                Line::from("Approving transitions this task to DONE with human:<name> provenance."),
                Line::from(""),
                input_field("Approve as (bare name)", identity, true),
                Line::from(""),
                Line::from(Span::styled(
                    "[Enter] Record approval   [Esc] Cancel",
                    Style::default().fg(MUTED),
                )),
            ];
            if let Some(err) = error {
                lines.push(Line::from(Span::styled(err, Style::default().fg(CORAL))));
            }
            frame.render_widget(
                Paragraph::new(lines)
                    .style(modal_style())
                    .block(modal_block("Deliberate Human Approval"))
                    .wrap(Wrap { trim: false }),
                popup,
            );
        }
        Modal::NewRoom { name, error } => {
            let popup = centered_rect(area, 64, 34);
            frame.render_widget(Clear, popup);
            let mut lines = vec![
                Line::from(
                    "Create a workspace-local Room seated from your configured role bindings.",
                ),
                Line::from(""),
                input_field("Room name", name, true),
                Line::from(""),
                Line::from(Span::styled(
                    "[Enter] Create Room   [Esc] Cancel",
                    Style::default().fg(MUTED),
                )),
            ];
            if let Some(err) = error {
                lines.push(Line::from(Span::styled(err, Style::default().fg(CORAL))));
            }
            frame.render_widget(
                Paragraph::new(lines)
                    .style(modal_style())
                    .block(modal_block("New Room"))
                    .wrap(Wrap { trim: false }),
                popup,
            );
        }
        Modal::Build {
            prompt,
            agent_idx,
            focus,
            error,
        } => {
            let popup = centered_rect(area, 76, 46);
            frame.render_widget(Clear, popup);
            let agent_label = app
                .agents
                .get(*agent_idx)
                .map(|a| format!("{} ({})", a.name, a.adapter))
                .unwrap_or_else(|| "(none)".to_owned());
            let mut lines = vec![
                Line::from(
                    "Run a coding-agent build through plan, implement, verify, review, and approval.",
                ),
                Line::from(""),
                input_field("Prompt", prompt, *focus == BuildField::Prompt),
                Line::from(""),
                selector_field(
                    "Implementer agent (Left/Right)",
                    &agent_label,
                    *focus == BuildField::Agent,
                ),
                Line::from(""),
                Line::from(Span::styled(
                    "[Tab] Switch field   [Enter] Start build   [Esc] Cancel",
                    Style::default().fg(MUTED),
                )),
            ];
            if let Some(err) = error {
                lines.push(Line::from(Span::styled(err, Style::default().fg(CORAL))));
            }
            frame.render_widget(
                Paragraph::new(lines)
                    .style(modal_style())
                    .block(modal_block("Start Build"))
                    .wrap(Wrap { trim: false }),
                popup,
            );
        }
        Modal::Ask {
            agent_idx,
            prompt,
            focus,
            error,
        } => {
            let popup = centered_rect(area, 76, 44);
            frame.render_widget(Clear, popup);
            let agent_label = app
                .agents
                .get(*agent_idx)
                .map(|a| format!("{} ({})", a.name, a.adapter))
                .unwrap_or_else(|| "(none)".to_owned());
            let mut lines = vec![
                Line::from(
                    "Send one read-only prompt to a configured coding agent and record the run.",
                ),
                Line::from(""),
                selector_field(
                    "Agent (Left/Right)",
                    &agent_label,
                    *focus == AskField::Agent,
                ),
                Line::from(""),
                input_field("Prompt", prompt, *focus == AskField::Prompt),
                Line::from(""),
                Line::from(Span::styled(
                    "[Tab] Switch field   [Enter] Send   [Esc] Cancel",
                    Style::default().fg(MUTED),
                )),
            ];
            if let Some(err) = error {
                lines.push(Line::from(Span::styled(err, Style::default().fg(CORAL))));
            }
            frame.render_widget(
                Paragraph::new(lines)
                    .style(modal_style())
                    .block(modal_block("Ask Agent"))
                    .wrap(Wrap { trim: false }),
                popup,
            );
        }
        Modal::RoomCompose {
            room_name,
            seats,
            seat_idx,
            decide_mode,
            prompt,
            identity,
            focus,
            error,
            ..
        } => {
            let popup = centered_rect(area, 78, 56);
            frame.render_widget(Clear, popup);
            let mode_label = if *decide_mode {
                "Decide (@planner -> canonical Decision)"
            } else {
                "Ask (@role -> canonical exchange)"
            };
            let seat_label = if *decide_mode {
                "@planner".to_owned()
            } else {
                format!(
                    "@{}",
                    seats
                        .get(*seat_idx)
                        .map(String::as_str)
                        .unwrap_or("planner")
                )
            };
            let mut lines = vec![
                Line::from(vec![
                    Span::styled("Room: ", Style::default().fg(MUTED)),
                    Span::styled(
                        room_name,
                        Style::default().fg(COBALT).add_modifier(Modifier::BOLD),
                    ),
                ]),
                Line::from(""),
                selector_field(
                    "Mode (Left/Right/Space)",
                    mode_label,
                    *focus == RoomComposeField::Mode,
                ),
                selector_field(
                    "Seat (Left/Right)",
                    &seat_label,
                    *focus == RoomComposeField::Seat,
                ),
                Line::from(""),
                input_field(
                    "Prompt / Question",
                    prompt,
                    *focus == RoomComposeField::Prompt,
                ),
                Line::from(""),
                input_field(
                    "Sender (bare name)",
                    identity,
                    *focus == RoomComposeField::Identity,
                ),
                Line::from(""),
                Line::from(Span::styled(
                    "[Tab] Next field   [Enter] Send to Room   [Esc] Cancel",
                    Style::default().fg(MUTED),
                )),
            ];
            if let Some(err) = error {
                lines.push(Line::from(Span::styled(err, Style::default().fg(CORAL))));
            }
            frame.render_widget(
                Paragraph::new(lines)
                    .style(modal_style())
                    .block(modal_block("Message Room Seat"))
                    .wrap(Wrap { trim: false }),
                popup,
            );
        }
        Modal::FreezePlan {
            room_name,
            message_id,
            message_preview,
            title,
            identity,
            focus,
            error,
            ..
        } => {
            let popup = centered_rect(area, 78, 52);
            frame.render_widget(Clear, popup);
            let mut lines = vec![
                Line::from(vec![
                    Span::styled("Room: ", Style::default().fg(MUTED)),
                    Span::styled(
                        room_name,
                        Style::default().fg(COBALT).add_modifier(Modifier::BOLD),
                    ),
                    Span::styled(
                        format!("  source message {}", short_id(message_id)),
                        Style::default().fg(MUTED),
                    ),
                ]),
                Line::from(Span::styled(
                    format!("Preview: {message_preview}"),
                    Style::default().fg(MUTED),
                )),
                Line::from(""),
                input_field("Task title (optional)", title, *focus == FreezeField::Title),
                Line::from(""),
                input_field(
                    "Frozen by (bare name)",
                    identity,
                    *focus == FreezeField::Identity,
                ),
                Line::from(""),
                Line::from(Span::styled(
                    "[Tab] Switch field   [Enter] Freeze plan   [Esc] Cancel",
                    Style::default().fg(MUTED),
                )),
            ];
            if let Some(err) = error {
                lines.push(Line::from(Span::styled(err, Style::default().fg(CORAL))));
            }
            frame.render_widget(
                Paragraph::new(lines)
                    .style(modal_style())
                    .block(modal_block("Freeze Planner Reply"))
                    .wrap(Wrap { trim: false }),
                popup,
            );
        }
        Modal::Discuss {
            topic,
            protocol,
            focus,
            error,
        } => {
            let popup = centered_rect(area, 76, 46);
            frame.render_widget(Clear, popup);
            let mut lines = vec![
                Line::from(
                    "Run a bounded multi-agent discussion protocol (defaults to bundled debate).",
                ),
                Line::from(""),
                input_field("Topic", topic, *focus == DiscussField::Topic),
                Line::from(""),
                input_field(
                    "Protocol YAML path (blank = bundled debate)",
                    protocol,
                    *focus == DiscussField::Protocol,
                ),
                Line::from(""),
                Line::from(Span::styled(
                    "[Tab] Switch field   [Enter] Start discussion   [Esc] Cancel",
                    Style::default().fg(MUTED),
                )),
            ];
            if let Some(err) = error {
                lines.push(Line::from(Span::styled(err, Style::default().fg(CORAL))));
            }
            frame.render_widget(
                Paragraph::new(lines)
                    .style(modal_style())
                    .block(modal_block("Start Discussion"))
                    .wrap(Wrap { trim: false }),
                popup,
            );
        }
        Modal::RoomGraph {
            graph,
            selected_decision,
            scroll,
        } => {
            let popup = centered_rect(area, 86, 82);
            frame.render_widget(Clear, popup);
            let mut lines = vec![
                Line::from(vec![
                    Span::styled("Room: ", Style::default().fg(MUTED)),
                    Span::styled(
                        &graph.room.name,
                        Style::default().fg(COBALT).add_modifier(Modifier::BOLD),
                    ),
                    Span::styled(
                        format!("  [{}]", graph.room.status.as_str()),
                        Style::default().fg(MUTED),
                    ),
                ]),
                Line::from(""),
                section_header(&format!("Frozen Plan Chains ({})", graph.plans.len())),
            ];
            if graph.plans.is_empty() {
                lines.push(Line::from(Span::styled(
                    "  No frozen plans in this Room.",
                    Style::default().fg(MUTED),
                )));
            } else {
                for chain in &graph.plans {
                    lines.push(Line::from(Span::styled(
                        format!("  Task {}:", short_id(&chain.task_id)),
                        Style::default().fg(AMBER),
                    )));
                    for node in &chain.nodes {
                        lines.push(Line::from(format!(
                            "    {} [{}] {}",
                            short_id(&node.plan.id),
                            node.edge.as_str(),
                            one_line(&node.first_line(), 64)
                        )));
                    }
                }
            }

            lines.push(Line::from(""));
            lines.push(section_header(&format!(
                "Decisions ({}) — [j/k] select · [Enter/w] inspect why",
                graph.decisions.len()
            )));
            if graph.decisions.is_empty() {
                lines.push(Line::from(Span::styled(
                    "  No canonical decisions recorded.",
                    Style::default().fg(MUTED),
                )));
            } else {
                for (i, node) in graph.decisions.iter().enumerate() {
                    let selected = i == *selected_decision;
                    let prefix = if selected { "▸ " } else { "  " };
                    let style = if selected {
                        Style::default()
                            .fg(Color::Black)
                            .bg(AMBER)
                            .add_modifier(Modifier::BOLD)
                    } else {
                        Style::default().fg(MODAL_FG)
                    };
                    lines.push(Line::from(Span::styled(
                        format!(
                            "{prefix}{} [{}] {}",
                            short_id(&node.decision.id),
                            node.decision.status.as_str(),
                            one_line(&node.decision.statement, 64)
                        ),
                        style,
                    )));
                }
            }

            lines.push(Line::from(""));
            lines.push(section_header(&format!(
                "Review Findings ({})",
                graph.findings.len()
            )));
            if graph.findings.is_empty() {
                lines.push(Line::from(Span::styled(
                    "  No Room-scoped findings.",
                    Style::default().fg(MUTED),
                )));
            } else {
                for node in &graph.findings {
                    lines.push(Line::from(format!(
                        "  {} [{}] {}",
                        short_id(&node.finding.id),
                        node.finding.severity,
                        one_line(&node.finding.title, 60)
                    )));
                }
            }

            frame.render_widget(
                Paragraph::new(lines)
                    .style(modal_style())
                    .block(modal_block("Room Graph  [Enter/w why · Esc close]"))
                    .wrap(Wrap { trim: false })
                    .scroll((*scroll, 0)),
                popup,
            );
        }
        Modal::TextViewer {
            title,
            lines,
            scroll,
        } => {
            let popup = centered_rect(area, 88, 84);
            frame.render_widget(Clear, popup);
            let rendered: Vec<Line<'_>> = lines.iter().map(|l| Line::from(l.as_str())).collect();
            let block = modal_block(&format!("{title}  [j/k scroll · Esc close]"));
            frame.render_widget(
                Paragraph::new(rendered)
                    .style(modal_style())
                    .block(block)
                    .wrap(Wrap { trim: false })
                    .scroll((*scroll, 0)),
                popup,
            );
        }
    }
}

fn task_rail_line(current: &str) -> Line<'static> {
    let active_idx = TASK_RAIL.iter().position(|(key, _)| *key == current);
    let mut spans = Vec::new();
    for (idx, (_, label)) in TASK_RAIL.iter().enumerate() {
        if idx > 0 {
            spans.push(Span::styled("─", Style::default().fg(BORDER)));
        }
        let style = match active_idx {
            Some(pos) if idx < pos => Style::default().fg(EMERALD),
            Some(pos) if idx == pos => Style::default()
                .fg(Color::Black)
                .bg(state_color(current))
                .add_modifier(Modifier::BOLD),
            _ => Style::default().fg(MUTED),
        };
        let text = if active_idx == Some(idx) {
            format!(" {label} ")
        } else {
            (*label).to_owned()
        };
        spans.push(Span::styled(text, style));
    }
    Line::from(spans)
}

fn state_color(state: &str) -> Color {
    match state {
        "done" => EMERALD,
        "approval_required" => AMBER,
        "implementing" | "verifying" | "reviewing" => COBALT,
        _ => MUTED,
    }
}

fn state_badge(state: &str) -> Span<'static> {
    let color = state_color(state);
    Span::styled(
        format!("[{state}]"),
        Style::default().fg(color).add_modifier(Modifier::BOLD),
    )
}

fn panel_block(title: &str, focused: bool) -> Block<'static> {
    let border_color = if focused { AMBER } else { BORDER };
    Block::default()
        .title(Span::styled(
            format!(" {title} "),
            Style::default()
                .fg(if focused { AMBER } else { MUTED })
                .add_modifier(Modifier::BOLD),
        ))
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(border_color))
}

fn modal_block(title: &str) -> Block<'static> {
    Block::default()
        .title(Span::styled(
            format!(" {title} "),
            Style::default().fg(AMBER).add_modifier(Modifier::BOLD),
        ))
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(AMBER))
        .style(modal_style())
}

fn modal_style() -> Style {
    Style::default().fg(MODAL_FG).bg(MODAL_BG)
}

fn section_header(title: &str) -> Line<'static> {
    Line::from(Span::styled(
        title.to_owned(),
        Style::default().fg(AMBER).add_modifier(Modifier::BOLD),
    ))
}

fn key_line(key: &str, desc: &str) -> Line<'static> {
    Line::from(vec![
        Span::styled(
            format!("  {key:<24}"),
            Style::default().fg(AMBER).add_modifier(Modifier::BOLD),
        ),
        Span::raw(desc.to_owned()),
    ])
}

fn input_field<'a>(label: &'a str, value: &'a str, focused: bool) -> Line<'a> {
    let marker = if focused { "▸ " } else { "  " };
    let cursor = if focused { "█" } else { "" };
    let label_style = if focused {
        Style::default().fg(AMBER).add_modifier(Modifier::BOLD)
    } else {
        Style::default().fg(MUTED)
    };
    Line::from(vec![
        Span::styled(format!("{marker}{label}: "), label_style),
        Span::styled(
            value,
            Style::default().fg(MODAL_FG).add_modifier(Modifier::BOLD),
        ),
        Span::styled(cursor, Style::default().fg(AMBER)),
    ])
}

fn selector_field<'a>(label: &'a str, value: &'a str, focused: bool) -> Line<'a> {
    let marker = if focused { "▸ " } else { "  " };
    let style = if focused {
        Style::default()
            .fg(Color::Black)
            .bg(AMBER)
            .add_modifier(Modifier::BOLD)
    } else {
        Style::default().fg(COBALT)
    };
    Line::from(vec![
        Span::styled(
            format!("{marker}{label}: "),
            if focused {
                Style::default().fg(AMBER).add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(MUTED)
            },
        ),
        Span::styled(format!(" < {value} > "), style),
    ])
}

fn json_str(value: Option<&Json>) -> String {
    match value {
        None | Some(Json::Null) => "-".to_owned(),
        Some(Json::Str(s)) => s.clone(),
        Some(Json::Int(digits)) => digits.clone(),
        Some(Json::Bool(b)) => b.to_string(),
        Some(other) => other.python(),
    }
}

fn centered_rect(area: Rect, percent_x: u16, percent_y: u16) -> Rect {
    let vertical = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Percentage((100 - percent_y) / 2),
            Constraint::Percentage(percent_y),
            Constraint::Percentage((100 - percent_y) / 2),
        ])
        .split(area);
    let horizontal = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Percentage((100 - percent_x) / 2),
            Constraint::Percentage(percent_x),
            Constraint::Percentage((100 - percent_x) / 2),
        ])
        .split(vertical[1]);
    horizontal[1]
}
