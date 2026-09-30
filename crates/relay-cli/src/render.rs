//! Terminal rendering. Human output must carry the reference's content in
//! the reference's order (oracle Text mode); the table look follows rich's
//! default heavy-head box so the two read alike.

use anstyle::{AnsiColor, Style};
use relay_api::AgentRow;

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
        "Relay agents",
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

/// Console width as rich determines it for non-interactive output:
/// `COLUMNS` when set, else 80.
pub fn console_width() -> usize {
    std::env::var("COLUMNS")
        .ok()
        .and_then(|c| c.trim().parse::<usize>().ok())
        .filter(|w| *w >= 10)
        .unwrap_or(80)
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
