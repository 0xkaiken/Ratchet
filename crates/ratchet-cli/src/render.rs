//! Terminal rendering. Human output must carry the reference's content in
//! the reference's order (oracle Text mode); the table look follows rich's
//! default heavy-head box so the two read alike.

use anstyle::{AnsiColor, Style};
use ratchet_api::AgentRow;
use ratchet_domain::dump;
use ratchet_domain::json::Json;
use ratchet_domain::records::Run;

pub const BOLD: Style = Style::new().bold();
pub const GREEN: Style = AnsiColor::Green.on_default();
pub const RED: Style = AnsiColor::Red.on_default();
pub const YELLOW: Style = AnsiColor::Yellow.on_default();
pub const DIM: Style = Style::new().dimmed();
const ITALIC: Style = Style::new().italic();

pub fn styled(style: Style, text: &str) -> String {
    format!("{style}{text}{style:#}")
}

#[derive(Debug)]
pub struct Table {
    title: String,
    headers: Vec<String>,
    rows: Vec<Vec<String>>,
}

impl Table {
    pub fn new(title: &str, headers: &[&str]) -> Table {
        Table {
            title: title.to_owned(),
            headers: headers.iter().map(|h| (*h).to_owned()).collect(),
            rows: Vec::new(),
        }
    }

    pub fn row(&mut self, cells: Vec<String>) {
        self.rows.push(cells);
    }

    pub fn render(&self) -> String {
        let width = |s: &str| s.chars().count();
        let widths: Vec<usize> = (0..self.headers.len())
            .map(|i| {
                self.rows
                    .iter()
                    .filter_map(|r| r.get(i))
                    .map(|c| width(c))
                    .chain(std::iter::once(width(&self.headers[i])))
                    .max()
                    .unwrap_or(0)
            })
            .collect();
        let total: usize = widths.iter().map(|w| w + 3).sum::<usize>() + 1;

        let rule = |left: &str, fill: &str, mid: &str, right: &str| {
            let segments: Vec<String> = widths.iter().map(|w| fill.repeat(w + 2)).collect();
            format!("{left}{}{right}", segments.join(mid))
        };
        let line = |cells: &[String], edge: &str, style: Option<Style>| {
            let parts: Vec<String> = widths
                .iter()
                .enumerate()
                .map(|(i, w)| {
                    let cell = cells.get(i).map(String::as_str).unwrap_or("");
                    let padded = format!("{cell}{}", " ".repeat(w - width(cell)));
                    match style {
                        Some(style) => format!(" {} ", styled(style, &padded)),
                        None => format!(" {padded} "),
                    }
                })
                .collect();
            format!("{edge}{}{edge}", parts.join(edge))
        };

        let mut out = Vec::new();
        let title_width = width(&self.title);
        let pad = total.saturating_sub(title_width) / 2;
        out.push(format!(
            "{}{}",
            " ".repeat(pad),
            styled(ITALIC, &self.title)
        ));
        out.push(rule("┏", "━", "┳", "┓"));
        out.push(line(&self.headers, "┃", Some(BOLD)));
        out.push(rule("┡", "━", "╇", "┩"));
        for row in &self.rows {
            out.push(line(row, "│", None));
        }
        out.push(rule("└", "─", "┴", "┘"));
        out.join("\n")
    }
}

/// Reference `render._agent_table`.
pub fn agent_table(agents: &[AgentRow]) -> String {
    let mut table = Table::new(
        "Ratchet agents",
        &["Agent", "Backend", "Adapter", "Model", "Auth"],
    );
    for agent in agents {
        table.row(vec![
            agent.name.clone(),
            agent.backend.clone(),
            agent.adapter.clone(),
            agent.model_display.clone(),
            agent.auth.clone(),
        ]);
    }
    table.render()
}

/// First 8 characters of an id, as the reference abbreviates them.
pub fn short_id(id: &str) -> &str {
    id.get(..8).unwrap_or(id)
}

/// Console width as rich determines it for non-interactive output. On
/// Windows, stdout that is not a VT console (every pipe) puts rich in
/// `legacy_windows` mode, which takes one column off — twice when both
/// `COLUMNS` and `LINES` are set (rich `Console.size`).
pub fn console_width() -> usize {
    use std::io::IsTerminal;
    let legacy = usize::from(cfg!(windows) && !std::io::stdout().is_terminal());
    let digits = |name: &str| {
        std::env::var(name)
            .ok()
            .filter(|v| !v.is_empty() && v.chars().all(|ch| ch.is_ascii_digit()))
            .and_then(|v| v.parse::<usize>().ok())
    };
    let width = match (digits("COLUMNS"), digits("LINES")) {
        (Some(columns), Some(_)) => columns.saturating_sub(2 * legacy),
        (Some(columns), None) => columns.saturating_sub(legacy),
        (None, _) => 80 - legacy,
    };
    width.max(10)
}

/// Greedy word wrap; words longer than the width are folded.
fn wrap(text: &str, width: usize) -> Vec<String> {
    let mut lines = Vec::new();
    for raw in text.split('\n') {
        let mut line = String::new();
        let mut len = 0usize;
        for word in raw.split(' ') {
            let mut word: Vec<char> = word.chars().collect();
            while word.len() > width {
                if len > 0 {
                    lines.push(std::mem::take(&mut line));
                    len = 0;
                }
                let rest = word.split_off(width);
                lines.push(word.into_iter().collect());
                word = rest;
            }
            let wlen = word.len();
            if len > 0 && len + 1 + wlen > width {
                lines.push(std::mem::take(&mut line));
                len = 0;
            }
            if len > 0 {
                line.push(' ');
                len += 1;
            }
            line.extend(word);
            len += wlen;
        }
        lines.push(line);
    }
    lines
}

/// A full-width rounded panel with a centered title (rich `Panel`).
pub fn panel(title: &str, body: &str) -> String {
    let width = console_width().max(8);
    let inner = width - 4;
    let title = format!(" {title} ");
    let title_len = title.chars().count().min(width - 2);
    let fill = width - 2 - title_len;
    let left = fill / 2;
    let mut out = vec![format!(
        "╭{}{}{}╮",
        "─".repeat(left),
        title.chars().take(title_len).collect::<String>(),
        "─".repeat(fill - left)
    )];
    for line in wrap(body, inner) {
        let pad = inner.saturating_sub(line.chars().count());
        out.push(format!("│ {line}{} │", " ".repeat(pad)));
    }
    out.push(format!("╰{}╯", "─".repeat(width - 2)));
    out.join("\n")
}

/// Collapse whitespace and clamp (reference `render._one_line`).
pub fn one_line(text: &str, width: usize) -> String {
    let collapsed = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let clamped: String = collapsed.chars().take(width).collect();
    if collapsed.chars().count() > width {
        format!("{clamped}...")
    } else {
        clamped
    }
}

/// A rounded panel sized to its content (rich `Panel(expand=False)`).
pub fn panel_fit(title: &str, body: &str) -> String {
    let lines: Vec<&str> = body.split('\n').collect();
    let content = lines.iter().map(|l| l.chars().count()).max().unwrap_or(0);
    let title = format!(" {title} ");
    let inner = content.max(title.chars().count());
    let fill = inner + 2 - title.chars().count();
    let left = fill / 2;
    let mut out = vec![format!(
        "╭{}{title}{}╮",
        "─".repeat(left),
        "─".repeat(fill - left)
    )];
    for line in lines {
        let pad = inner - line.chars().count();
        out.push(format!("│ {line}{} │", " ".repeat(pad)));
    }
    out.push(format!("╰{}╯", "─".repeat(inner + 2)));
    out.join("\n")
}

/// Reference `render.task_table`.
pub fn task_table(tasks: &[ratchet_api::TaskRow]) -> String {
    let mut table = Table::new(
        "Ratchet tasks (recent)",
        &["Task", "Title", "State", "Created"],
    );
    for task in tasks {
        table.row(vec![
            short_id(&task.id).to_owned(),
            one_line(&task.title, 48),
            task.state.clone(),
            task.created_at.clone(),
        ]);
    }
    table.render()
}

/// Reference `render.active_task_panel`.
pub fn active_task_panel(view: &ratchet_api::TaskView) -> String {
    let task = &view.task;
    let mut lines = vec![format!(
        "{} · {}",
        styled(BOLD, short_id(&task.id)),
        one_line(&task.title, 60)
    )];
    lines.push(format!(
        "state: {}{}",
        task.state,
        if view.is_terminal { " (terminal)" } else { "" }
    ));
    if let Some(t) = &view.last_transition {
        let seq = t
            .sequence
            .map(|s| format!(" (event #{s})"))
            .unwrap_or_default();
        lines.push(format!(
            "last transition: {} -> {}{seq}",
            t.from_state, t.to_state
        ));
    }
    for edge in &view.edges {
        if edge.missing.is_empty() {
            lines.push(format!("  -> {}: ready", edge.to_state));
        } else {
            lines.push(format!(
                "  -> {}: missing {}",
                edge.to_state,
                edge.missing.join(", ")
            ));
        }
    }
    if view.pending_approval {
        lines.push(format!("next: ratchet approve {} --by <name>", task.id));
    }
    panel_fit("Active task", &lines.join("\n"))
}

/// Reference `render._final_state_line`.
pub fn final_state_line(view: &ratchet_api::TaskView) -> String {
    let note = format!("state: {}", view.task.state);
    let line = if view.pending_approval {
        format!(
            "{note} | next: ratchet approve {} --by <name>",
            view.task.id
        )
    } else if let Some(gap) = view.edges.iter().find(|e| !e.missing.is_empty()) {
        format!("{note} | blocked: missing {}", gap.missing.join(", "))
    } else {
        note
    };
    styled(DIM, &line)
}

/// Reference `render.build_result`.
pub fn build_result(report: &ratchet_api::BuildReport) -> Vec<String> {
    let mut out = Vec::new();
    let task = &report.view.task;
    if let Some(run) = &report.run {
        if let Some(error) = &run.error {
            out.push(format!(
                "{} {error}",
                styled(RED, &format!("ERROR {} failed:", run.agent))
            ));
            out.push(final_state_line(&report.view));
            return out;
        }
        let output = run
            .output
            .as_deref()
            .filter(|o| !o.is_empty())
            .unwrap_or("(empty response)");
        out.push(panel(
            &task.title.chars().take(60).collect::<String>(),
            output,
        ));
        let diff_note = report
            .diff_artifact_id
            .as_deref()
            .map_or("no workspace changes".to_owned(), |id| {
                format!("diff artifact {}...", short_id(id))
            });
        let mut detail = format!(
            "task {}... | run {}... | {} | {} observed runner events | {diff_note} | evidence recorded",
            short_id(&task.id),
            short_id(&run.run_id),
            run.status,
            report.observed_events
        );
        if report.attempts > 0 {
            detail.push_str(&format!(" | attempts {}", report.attempts));
            if report.prior_attempts > 0 {
                detail.push_str(&format!(" ({} prior)", report.prior_attempts));
            }
        }
        out.push(styled(DIM, &detail));
    }
    if let Some(state) = &report.resumed_from {
        out.push(styled(DIM, &format!("resumed from {state}")));
    }
    if let Some(review) = &report.review {
        let mut detail = format!("review {}", review.disposition);
        if let Some(id) = &review.review_artifact_id {
            detail.push_str(&format!(" | review artifact {}...", short_id(id)));
        }
        if let Some(id) = &review.fix_packet_artifact_id {
            detail.push_str(&format!(" | fix packet {}...", short_id(id)));
        }
        if review.finding_count > 0 {
            detail.push_str(&format!(" | {} finding(s)", review.finding_count));
        }
        if let Some(code) = &review.reason_code {
            detail.push_str(&format!(" | reason {code}"));
        }
        out.push(styled(DIM, &detail));
    }
    if let Some(stop) = &report.stop {
        out.push(styled(DIM, &format!("fix loop stopped: {stop}")));
    }
    if let Some(id) = &report.signal_escalation_id {
        out.push(styled(
            DIM,
            &format!(
                "communication record: artifact {}... — inspect with `ratchet inspect {}...`; resume with `ratchet continue`",
                short_id(id),
                short_id(&task.id)
            ),
        ));
    }
    out.push(final_state_line(&report.view));
    out
}

/// rich `markup.escape`: backslash-escape anything that reads as a tag.
pub fn rich_escape(markup: &str) -> String {
    let chars: Vec<char> = markup.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        // Leading backslashes run up to a potential tag.
        let start = i;
        while i < chars.len() && chars[i] == '\\' {
            i += 1;
        }
        let backslashes = i - start;
        let is_tag = i + 1 < chars.len()
            && chars[i] == '['
            && (chars[i + 1].is_ascii_lowercase() || matches!(chars[i + 1], '#' | '/' | '@'))
            && chars[i + 1..]
                .iter()
                .position(|c| *c == ']' || *c == '[')
                .is_some_and(|p| chars[i + 1 + p] == ']');
        if is_tag {
            let close = i + 1 + chars[i + 1..].iter().position(|c| *c == ']').unwrap_or(0);
            out.push_str(&"\\".repeat(backslashes * 2));
            out.push('\\');
            out.extend(&chars[i..=close]);
            i = close + 1;
        } else {
            out.extend(&chars[start..i]);
            if i < chars.len() {
                out.push(chars[i]);
                i += 1;
            }
        }
    }
    if out.ends_with('\\') && !out.ends_with("\\\\") {
        out.push('\\');
    }
    out
}

/// Reference `render.history_table`.
pub fn history_table(runs: &[Run]) -> String {
    let mut table = Table::new(
        "Run history",
        &["Run", "Agent", "Role", "Status", "Model", "Started"],
    );
    for run in runs {
        table.row(vec![
            short_id(&run.id).to_owned(),
            run.agent.clone(),
            run.role.as_str().to_owned(),
            run.status.as_str().to_owned(),
            run.model.clone().unwrap_or_else(|| "-".to_owned()),
            dump::iso_seconds(&run.started_at),
        ]);
    }
    table.render()
}

/// Reference `render.run_detail`.
pub fn run_detail(detail: &ratchet_ops::RunDetail) -> Vec<String> {
    let run = &detail.run;
    let mut out = vec![
        panel(run.status.as_str(), &format!("Run {}", run.id)),
        format!(
            "agent: {} | role: {} | model: {}",
            run.agent,
            run.role,
            run.model.as_deref().unwrap_or("-")
        ),
        format!(
            "started: {} | ended: {}",
            run.started_at,
            run.ended_at
                .as_deref()
                .map_or_else(|| "-".to_owned(), dump::str_ts)
        ),
    ];
    if run.input_size.is_some() || run.output_size.is_some() {
        let show = |v: Option<i64>| v.map_or_else(|| "None".to_owned(), |n| n.to_string());
        out.push(format!(
            "usage: in {} | out {}",
            show(run.input_size),
            show(run.output_size)
        ));
    }
    for artifact in &detail.artifacts {
        out.push(panel(
            &format!("{} artifact", artifact.kind),
            artifact.content.as_deref().unwrap_or_default(),
        ));
    }
    for event in &detail.events {
        out.push(styled(
            DIM,
            &format!(
                "event #{}: {} - {}",
                event.sequence.unwrap_or_default(),
                event.kind,
                event.content
            ),
        ));
    }
    out
}

/// Reference `render.inspect_task`.
pub fn inspect_task(ledger: &ratchet_ops::TaskLedger) -> Vec<String> {
    let task = &ledger.task;
    let none = || styled(DIM, "  none recorded");
    let mut out = vec![
        panel(
            &format!("Task {} — {}", task.id, task.state),
            &one_line(&rich_escape(&task.title), 200),
        ),
        format!("created: {}", task.created_at),
        styled(BOLD, "Transitions"),
    ];
    if ledger.transitions.is_empty() {
        out.push(none());
    }
    for t in &ledger.transitions {
        let seq = t.sequence.map(|s| format!("#{s} ")).unwrap_or_default();
        out.push(styled(
            DIM,
            &format!(
                "  {seq}{} -> {} ({})",
                t.from_state,
                t.to_state,
                dump::iso_seconds(&t.at)
            ),
        ));
    }
    out.push(styled(BOLD, "Evidence"));
    if ledger.evidence.is_empty() {
        out.push(none());
    }
    for record in &ledger.evidence {
        let links: Vec<&str> = [&record.run_id, &record.tool_run_id, &record.artifact_id]
            .into_iter()
            .filter_map(|r| r.as_deref().filter(|r| !r.is_empty()))
            .map(short_id)
            .collect();
        let suffix = if links.is_empty() {
            String::new()
        } else {
            format!(" ({})", links.join(", "))
        };
        out.push(format!(
            "  {} by {}{suffix}",
            record.kind, record.produced_by
        ));
    }
    out.push(styled(BOLD, "Approvals"));
    if ledger.approvals.is_empty() {
        out.push(none());
    }
    for approval in &ledger.approvals {
        let decided = approval
            .decided_by
            .as_deref()
            .filter(|d| !d.is_empty())
            .map(|d| format!(" by {d}"))
            .unwrap_or_default();
        out.push(format!(
            "  {} {}{decided} — {}",
            approval.status,
            approval.action,
            one_line(approval.reason.as_deref().unwrap_or_default(), 80)
        ));
    }
    out.push(styled(BOLD, "Artifacts"));
    if ledger.artifacts.is_empty() {
        out.push(none());
    }
    for artifact in &ledger.artifacts {
        out.push(format!(
            "  {} {} ({})",
            artifact.kind,
            short_id(&artifact.id),
            dump::iso_seconds(&artifact.created_at)
        ));
    }
    for artifact in &ledger.artifacts {
        out.push(panel(
            &format!("{} {}", artifact.kind, short_id(&artifact.id)),
            artifact.content.as_deref().unwrap_or_default(),
        ));
    }
    out
}

/// One discussion (reference `render_discussion`): the JSON envelope, or
/// literal text; `summary` is the `status` form.
/// Python `str()` of a decoded JSON value inside an f-string.
fn py_str(value: Option<&Json>) -> String {
    match value {
        None | Some(Json::Null) => "None".to_owned(),
        Some(Json::Str(text)) => text.clone(),
        Some(Json::Bool(true)) => "True".to_owned(),
        Some(Json::Bool(false)) => "False".to_owned(),
        Some(other) => other.python(),
    }
}

/// Python truthiness of a decoded JSON value.
fn py_truthy(value: Option<&Json>) -> bool {
    match value {
        None | Some(Json::Null | Json::Bool(false)) => false,
        Some(Json::Str(text)) => !text.is_empty(),
        Some(Json::Array(items)) => !items.is_empty(),
        Some(Json::Object(pairs)) => !pairs.is_empty(),
        Some(Json::Int(digits)) => digits != "0",
        Some(Json::Float(f)) => *f != 0.0,
        Some(Json::Bool(true)) => true,
    }
}

/// Reference `render_discussion` over the `ratchet.discussion.v1` document,
/// whether built locally or returned by a server.
pub fn discussion(view: &Json, json: bool, summary: bool) {
    if json {
        println!("{}", view.python());
        return;
    }
    let field = |key: &str| view.get(key);
    if py_truthy(field("error")) {
        let message = field("error").and_then(|e| e.get("message"));
        anstream::println!("ERROR: {}", py_str(message));
    }
    if matches!(field("execution_id"), None | Some(Json::Null)) {
        return;
    }
    let id = py_str(field("execution_id"));
    anstream::println!("Discussion {id} \u{2014} {}", py_str(field("topic")));
    if !summary {
        anstream::println!("Room: {}", py_str(field("room_id")));
        if py_truthy(field("protocol")) {
            let protocol = field("protocol");
            anstream::println!(
                "Protocol: {} v{}",
                py_str(protocol.and_then(|p| p.get("name"))),
                py_str(protocol.and_then(|p| p.get("version")))
            );
        }
    }
    if py_truthy(field("progress")) {
        let progress = field("progress");
        let at = |key: &str| py_str(progress.and_then(|p| p.get(key)));
        anstream::println!(
            "Ledger progress: {} ({}/{} stages)",
            at("status"),
            at("completed_stages"),
            at("total_stages")
        );
    }
    if py_truthy(field("last_observation")) {
        let observation = field("last_observation");
        let at = |key: &str| observation.and_then(|o| o.get(key));
        let prefix = if py_truthy(at("needs_human")) {
            "Human action needed"
        } else {
            "Last outcome"
        };
        let stale = if py_truthy(at("stale")) {
            " (stale observation)"
        } else {
            ""
        };
        anstream::println!("{prefix}: {}{stale}", py_str(at("stop_reason")));
    }
    if !summary && let Some(Json::Array(outputs)) = field("outputs") {
        for output in outputs {
            let at = |key: &str| py_str(output.get(key));
            anstream::println!(
                "{} [{}] / {} / {}",
                at("stage"),
                at("occurrence"),
                at("sender"),
                at("type")
            );
            anstream::println!("{}", at("content"));
        }
    }
    let next = field("next_action")
        .filter(|v| py_truthy(Some(v)))
        .map_or_else(
            || "Inspect the discussion ledger.".to_owned(),
            |v| py_str(Some(v)),
        );
    anstream::println!("{next}");
    anstream::println!("ratchet inspect-discussion {id}");
}

/// Reference `rooms._render_room`: the Room line and its seats by role.
pub fn room(room: &ratchet_domain::records::Room, current: bool) {
    let marker = if current { " current" } else { "" };
    println!(
        "Room {} - {} [{}{marker}]",
        room.id,
        room.name,
        room.status.as_str()
    );
    let mut members: Vec<_> = room.members.iter().collect();
    members.sort_by(|a, b| a.role.cmp(&b.role));
    for member in members {
        println!("  {} -> {}", member.role, member.agent);
    }
}

/// Reference `rooms.ask_room`: the Room, the seat, and the canonical pair.
pub fn room_exchange(exchange: &ratchet_ops::RoomExchange) {
    println!("Room {} - {}", exchange.room.id, exchange.room.name);
    println!("Seat @{} -> {}", exchange.role, exchange.agent);
    println!("{}: {}", exchange.request.sender, exchange.request.content);
    println!("{}: {}", exchange.reply.sender, exchange.reply.content);
}

/// Reference `rooms.list_rooms`: the "Ratchet Rooms" table.
pub fn room_table(rooms: &[ratchet_ops::RoomState]) -> String {
    let mut table = Table::new(
        "Ratchet Rooms",
        &["Current", "Room", "Name", "Status", "Seats"],
    );
    for state in rooms {
        table.row(vec![
            if state.current { "*" } else { "" }.to_owned(),
            state.room.id.clone(),
            state.room.name.clone(),
            state.room.status.as_str().to_owned(),
            state.room.members.len().to_string(),
        ]);
    }
    table.render()
}

/// Reference `rooms.graph_room` text view.
pub fn room_graph(graph: &ratchet_ops::RoomGraph) {
    let room = &graph.room;
    println!(
        "Room {} - {} [{}]",
        room.id,
        room.name,
        room.status.as_str()
    );
    for chain in &graph.plans {
        println!("Plan chain (task {}):", chain.task_id);
        let tip = chain.tip().map(|t| t.id.as_str());
        for node in &chain.nodes {
            let marker = if Some(node.plan.id.as_str()) == tip {
                " "
            } else {
                ""
            };
            let edge = if node.edge.as_str() == "frozen" {
                format!("frozen by {}", node.frozen_by.as_deref().unwrap_or("None"))
            } else {
                format!(
                    "revised by decision {}",
                    node.decision_id.as_deref().unwrap_or("None")
                )
            };
            println!("  {}{marker} [{edge}] {}", node.plan.id, node.first_line());
        }
    }
    for node in &graph.decisions {
        let superseded = node
            .superseded_by
            .as_deref()
            .map(|id| format!(" superseded_by={id}"))
            .unwrap_or_default();
        println!(
            "Decision {} [{}]{superseded}: {}",
            node.decision.id,
            node.decision.status.as_str(),
            node.decision.statement
        );
        if !node.decision.references.is_empty() {
            println!("  references: {}", node.decision.references.join(", "));
        }
    }
    for node in &graph.findings {
        println!(
            "Finding {} [{}] {} (review {})",
            node.finding.id, node.finding.severity, node.finding.title, node.review_artifact.id
        );
    }
}

/// The versioned `ratchet.room.graph.v1` JSON envelope.
pub fn room_graph_json(graph: &ratchet_ops::RoomGraph) -> String {
    let s = |v: &str| Json::str(v);
    let o = |v: Option<&str>| Json::opt_str(v);
    let plans = graph
        .plans
        .iter()
        .map(|chain| {
            let nodes = chain
                .nodes
                .iter()
                .map(|node| {
                    Json::object(vec![
                        ("plan_artifact_id", s(&node.plan.id)),
                        ("edge", s(node.edge.as_str())),
                        (
                            "supersedes_plan_artifact_id",
                            o(node.supersedes_plan_artifact_id.as_deref()),
                        ),
                        ("frozen_by", o(node.frozen_by.as_deref())),
                        ("freeze_record_id", o(node.freeze_record_id.as_deref())),
                        ("source_message_id", o(node.source_message_id.as_deref())),
                        ("source_run_id", o(node.source_run_id.as_deref())),
                        ("decision_id", o(node.decision_id.as_deref())),
                        ("signal_message_id", o(node.signal_message_id.as_deref())),
                        ("reply_message_id", o(node.reply_message_id.as_deref())),
                        ("first_line", s(&node.first_line())),
                    ])
                })
                .collect();
            Json::object(vec![
                ("task_id", s(&chain.task_id)),
                ("tip", o(chain.tip().map(|t| t.id.as_str()))),
                ("nodes", Json::Array(nodes)),
            ])
        })
        .collect();
    let decisions = graph
        .decisions
        .iter()
        .map(|node| {
            let d = &node.decision;
            Json::object(vec![
                ("id", s(&d.id)),
                ("status", s(d.status.as_str())),
                ("statement", s(&d.statement)),
                ("rationale", o(d.rationale.as_deref())),
                ("proposed_by", o(d.proposed_by.as_deref())),
                ("accepted_by", o(d.accepted_by.as_deref())),
                (
                    "references",
                    Json::Array(d.references.iter().map(|r| s(r)).collect()),
                ),
                ("source_reply_id", o(d.source_reply_id.as_deref())),
                (
                    "supersedes_decision_id",
                    o(d.supersedes_decision_id.as_deref()),
                ),
                ("superseded_by", o(node.superseded_by.as_deref())),
                ("task_id", o(d.task_id.as_deref())),
            ])
        })
        .collect();
    let findings = graph
        .findings
        .iter()
        .map(|node| {
            let f = &node.finding;
            Json::object(vec![
                ("id", s(&f.id)),
                ("severity", s(&f.severity)),
                ("title", s(&f.title)),
                ("description", s(&f.description)),
                ("requested_change", s(&f.requested_change)),
                ("validation_expectation", s(&f.validation_expectation)),
                ("task_id", s(&f.task_id)),
                ("review_artifact_id", s(&f.review_artifact_id)),
                ("review_run_id", s(&f.review_run_id)),
                ("source_finding_id", s(&f.source_finding_id)),
            ])
        })
        .collect();
    let room = &graph.room;
    Json::object(vec![
        ("version", s("ratchet.room.graph.v1")),
        (
            "room",
            Json::object(vec![
                ("id", s(&room.id)),
                ("name", s(&room.name)),
                ("status", s(room.status.as_str())),
            ]),
        ),
        ("plans", Json::Array(plans)),
        ("decisions", Json::Array(decisions)),
        ("findings", Json::Array(findings)),
    ])
    .python()
}

/// Python truthiness of a provenance field: non-empty string or list.
fn truthy(value: Option<&Json>) -> bool {
    match value {
        Some(Json::Str(text)) => !text.is_empty(),
        Some(Json::Array(items)) => !items.is_empty(),
        _ => false,
    }
}

fn text<'a>(value: &'a Json, key: &str) -> Option<&'a str> {
    value
        .get(key)
        .and_then(Json::as_str)
        .filter(|t| !t.is_empty())
}

fn joined(value: Option<&Json>, key: Option<&str>) -> String {
    match value {
        Some(Json::Array(items)) => items
            .iter()
            .filter_map(|item| match key {
                Some(key) => item.get(key).and_then(Json::as_str),
                None => item.as_str(),
            })
            .collect::<Vec<_>>()
            .join(", "),
        _ => String::new(),
    }
}

/// `ratchet why` human output (reference `ratchet/cli/main.py::why`), one line
/// per entry.
pub fn decision_provenance(view: &Json) -> Vec<String> {
    let empty = Json::Null;
    let item = view.get("decision").unwrap_or(&empty);
    let mut lines = vec![
        format!(
            "Decision {} [{}]: {}",
            text(item, "id").unwrap_or_default(),
            text(item, "status").unwrap_or_default(),
            text(item, "statement").unwrap_or_default(),
        ),
        format!(
            "Reason: {}",
            text(item, "rationale").unwrap_or("not recorded")
        ),
        format!(
            "Proposed by: {}",
            text(item, "proposed_by").unwrap_or("not recorded")
        ),
        format!(
            "Accepted by: {}",
            text(item, "accepted_by").unwrap_or("not applicable")
        ),
    ];
    let canonical = view.get("canonical_fields").unwrap_or(&empty);
    let fields = [
        ("supported_by", "Supported by"),
        ("challenged_by", "Challenged by"),
        ("verified_by", "Repository verification"),
        ("alternatives_considered", "Rejected alternative"),
        ("primary_objection", "Primary objection"),
    ];
    if fields.iter().any(|(key, _)| truthy(canonical.get(key))) {
        lines.push("Recorded on Decision:".to_owned());
        for (key, label) in fields {
            let value = canonical.get(key);
            if truthy(value) {
                let shown = match value {
                    Some(Json::Str(text)) => text.clone(),
                    other => joined(other, None),
                };
                lines.push(format!("{label}: {shown}"));
            }
        }
    }
    let exchange = view.get("exchange").unwrap_or(&empty);
    lines.push(format!(
        "Exchange: {} -> {}",
        text(exchange, "proposal_message_id").unwrap_or("?"),
        text(exchange, "reply_message_id").unwrap_or("?"),
    ));
    if let Some(proposal) = text(exchange, "proposal_text") {
        lines.push(format!("Proposal: {proposal}"));
    }
    if let Some(reply) = text(exchange, "reply_text") {
        lines.push(format!("Reply: {reply}"));
    }
    if let Some(Json::Array(nodes)) = view.get("citation_nodes") {
        for node in nodes {
            lines.push(format!(
                "Cited {} [{}] by {}: {}",
                node.get("reference")
                    .and_then(Json::as_str)
                    .unwrap_or_default(),
                node.get("kind").and_then(Json::as_str).unwrap_or_default(),
                node.get("by").and_then(Json::as_str).unwrap_or_default(),
                node.get("summary")
                    .and_then(Json::as_str)
                    .unwrap_or_default(),
            ));
        }
    }
    lines.push("Decision graph:".to_owned());
    if let Some(Json::Object(classes)) = view.get("graph").and_then(|g| g.get("nodes")) {
        for (kind, nodes) in classes {
            let refs = joined(Some(nodes), Some("provenance_ref"));
            let refs = if refs.is_empty() {
                "(unrecorded)".to_owned()
            } else {
                refs
            };
            lines.push(format!("  {kind}: {refs}"));
        }
    }
    for (key, label) in [
        ("support", "Support"),
        ("objections", "Objections"),
        ("evidence", "Evidence"),
        ("alternatives", "Alternatives"),
        ("references", "References"),
    ] {
        if truthy(view.get(key)) {
            lines.push(format!("{label}: {}", joined(view.get(key), None)));
        }
    }
    if let Some(successor) = view
        .get("supersession")
        .and_then(|s| text(s, "successor_id"))
    {
        lines.push(format!("Superseded by: {successor}"));
    }
    if truthy(view.get("gaps")) {
        lines.push(format!(
            "Provenance gaps: {}",
            joined(view.get("gaps"), None)
        ));
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rich_escape_matches_rich() {
        assert_eq!(rich_escape("plain"), "plain");
        assert_eq!(rich_escape("[bold]x"), "\\[bold]x");
        assert_eq!(rich_escape("[1] and [] and [B]"), "[1] and [] and [B]");
        assert_eq!(rich_escape("\\[x]"), "\\\\\\[x]");
        assert_eq!(rich_escape("end\\"), "end\\\\");
    }
}
