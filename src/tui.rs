//! Interactive terminal view for audit results (`parrot --tui`).
//!
//! A read-only browser over a finished report: three tabs (findings,
//! survivors, all mutants), a scrollable detail pane, and a help overlay.
//! Mouse capture stays off so normal text selection keeps working.

use crate::report::{survivor_hint, Report};
use crate::rules::{Finding, Severity};
use crate::runner::{MutantResult, MutantStatus, RunOutcome};
use anyhow::Result;
use ratatui::crossterm::clipboard::CopyToClipboard;
use ratatui::crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use ratatui::crossterm::execute;
use ratatui::layout::{Constraint, Layout, Margin, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Clear, Paragraph, Wrap};
use ratatui::Frame;
use std::time::Duration;

const TAB_ORDER: [Tab; 3] = [Tab::Findings, Tab::Survivors, Tab::Mutants];

const HINTS: &str = "↑↓ move · PgUp/PgDn scroll · Tab/1-3 tabs · y copy · ? help · q quit";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Tab {
    Findings,
    Survivors,
    Mutants,
}

impl Tab {
    fn index(self) -> usize {
        match self {
            Tab::Findings => 0,
            Tab::Survivors => 1,
            Tab::Mutants => 2,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Tab::Findings => "Findings",
            Tab::Survivors => "Survivors",
            Tab::Mutants => "Mutants",
        }
    }
}

struct App<'a> {
    report: &'a Report,
    tab: Tab,
    selection: [usize; 3],
    offset: [usize; 3],
    detail_scroll: usize,
    help: bool,
    quit: bool,
    copy: Option<String>,
    status: Option<String>,
}

fn survivors(report: &Report) -> Vec<(&RunOutcome, &MutantResult)> {
    let mut out: Vec<(&RunOutcome, &MutantResult)> = report
        .mutation
        .iter()
        .flat_map(|run| {
            run.results
                .iter()
                .filter(|r| r.status == MutantStatus::Survived)
                .map(move |r| (run, r))
        })
        .collect();
    // Same review order as text/markdown/HTML reports.
    out.sort_by_key(|(_, r)| r.survivor_group.map_or(2, |g| g.rank()));
    out
}

fn results(report: &Report) -> Vec<(&RunOutcome, &MutantResult)> {
    report
        .mutation
        .iter()
        .flat_map(|run| run.results.iter().map(move |r| (run, r)))
        .collect()
}

impl<'a> App<'a> {
    fn new(report: &'a Report) -> Self {
        // If there are no static findings but there are survivors, open on
        // the survivors tab so the first screen has something to act on.
        let tab = if report.static_findings.is_empty() && !survivors(report).is_empty() {
            Tab::Survivors
        } else {
            Tab::Findings
        };
        App {
            report,
            tab,
            selection: [0; 3],
            offset: [0; 3],
            detail_scroll: 0,
            help: false,
            quit: false,
            copy: None,
            status: None,
        }
    }

    fn visible_tabs(&self) -> Vec<Tab> {
        let mut tabs = vec![Tab::Findings, Tab::Survivors];
        if !results(self.report).is_empty() {
            tabs.push(Tab::Mutants);
        }
        tabs
    }

    fn items_len(&self) -> usize {
        match self.tab {
            Tab::Findings => self.report.static_findings.len(),
            Tab::Survivors => survivors(self.report).len(),
            Tab::Mutants => results(self.report).len(),
        }
    }

    fn selected(&self) -> usize {
        self.selection[self.tab.index()]
    }

    fn set_tab(&mut self, tab: Tab) {
        if self.tab != tab {
            self.tab = tab;
            self.detail_scroll = 0;
            self.status = None;
        }
    }

    fn cycle_tab(&mut self, dir: isize) {
        let tabs = self.visible_tabs();
        if tabs.is_empty() {
            return;
        }
        let pos = tabs.iter().position(|t| *t == self.tab).unwrap_or(0) as isize;
        let next = (pos + dir).rem_euclid(tabs.len() as isize) as usize;
        self.set_tab(tabs[next]);
    }

    fn move_to(&mut self, pos: usize) {
        let len = self.items_len();
        if len == 0 {
            return;
        }
        let next = pos.min(len - 1);
        if next != self.selected() {
            self.selection[self.tab.index()] = next;
            self.detail_scroll = 0;
            self.status = None;
        }
    }

    fn move_by(&mut self, delta: isize) {
        let len = self.items_len();
        if len == 0 {
            return;
        }
        let next = (self.selected() as isize + delta).clamp(0, len as isize - 1) as usize;
        self.move_to(next);
    }

    fn on_key(&mut self, key: KeyEvent) {
        if key.kind == KeyEventKind::Release {
            return;
        }
        if self.help {
            // Any key closes the help overlay first.
            self.help = false;
            return;
        }
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        self.status = None;
        match key.code {
            KeyCode::Char('c') if ctrl => self.quit = true,
            KeyCode::Char('q') | KeyCode::Esc => self.quit = true,
            KeyCode::Char('?') => self.help = true,
            KeyCode::Tab | KeyCode::Right | KeyCode::Char('l') => self.cycle_tab(1),
            KeyCode::BackTab | KeyCode::Left | KeyCode::Char('h') => self.cycle_tab(-1),
            KeyCode::Char(c @ '1'..='3') => {
                let tab = TAB_ORDER[(c as u8 - b'1') as usize];
                if self.visible_tabs().contains(&tab) {
                    self.set_tab(tab);
                }
            }
            KeyCode::Down | KeyCode::Char('j') => self.move_by(1),
            KeyCode::Up | KeyCode::Char('k') => self.move_by(-1),
            KeyCode::Char('g') | KeyCode::Home => self.move_to(0),
            KeyCode::Char('G') | KeyCode::End => self.move_to(usize::MAX),
            KeyCode::PageDown => self.detail_scroll = self.detail_scroll.saturating_add(8),
            KeyCode::PageUp => self.detail_scroll = self.detail_scroll.saturating_sub(8),
            KeyCode::Char('y') => {
                let text = detail_text(self);
                if !text.is_empty() {
                    self.copy = Some(text);
                    self.status = Some("Copied the details".to_string());
                }
            }
            _ => {}
        }
    }

    fn take_copy(&mut self) -> Option<String> {
        self.copy.take()
    }
}

/// Open the interactive view and return when the user quits.
pub fn run(report: &Report) -> Result<()> {
    let mut terminal = ratatui::try_init()?;
    let result = event_loop(&mut terminal, report);
    ratatui::restore();
    result
}

fn event_loop(terminal: &mut ratatui::DefaultTerminal, report: &Report) -> Result<()> {
    let mut app = App::new(report);
    loop {
        terminal.draw(|frame| draw(frame, &mut app))?;
        if event::poll(Duration::from_millis(250))? {
            if let Event::Key(key) = event::read()? {
                app.on_key(key);
            }
        }
        if let Some(text) = app.take_copy() {
            write_clipboard(&text);
        }
        if app.quit {
            break;
        }
    }
    Ok(())
}

/// Copy with OSC 52, which works in most terminals and over SSH without a
/// system clipboard helper.
fn write_clipboard(text: &str) {
    let mut out = std::io::stdout();
    let _ = execute!(out, CopyToClipboard::to_clipboard_from(text));
}

// ---------------------------------------------------------------------------
// Styling helpers
// ---------------------------------------------------------------------------

fn severity_color(severity: Severity) -> Color {
    match severity {
        Severity::Error => Color::Red,
        Severity::Warning => Color::Yellow,
    }
}

fn severity_glyph(severity: Severity) -> &'static str {
    match severity {
        Severity::Error => "✖",
        Severity::Warning => "▲",
    }
}

fn status_color(status: MutantStatus) -> Color {
    match status {
        MutantStatus::Killed => Color::Green,
        MutantStatus::Survived => Color::Yellow,
        MutantStatus::TimedOut => Color::Red,
        MutantStatus::BaselineFailed | MutantStatus::Skipped => Color::DarkGray,
    }
}

fn status_glyph(status: MutantStatus) -> &'static str {
    match status {
        MutantStatus::Killed => "✔",
        MutantStatus::Survived => "✖",
        MutantStatus::TimedOut => "◷",
        MutantStatus::BaselineFailed | MutantStatus::Skipped => "•",
    }
}

// ---------------------------------------------------------------------------
// Detail pane content
// ---------------------------------------------------------------------------

struct DetailRow {
    text: String,
    style: Style,
}

fn plain(text: impl Into<String>) -> DetailRow {
    DetailRow {
        text: text.into(),
        style: Style::new(),
    }
}

fn dim(text: impl Into<String>) -> DetailRow {
    DetailRow {
        text: text.into(),
        style: Style::new().fg(Color::DarkGray),
    }
}

fn heading(text: impl Into<String>) -> DetailRow {
    DetailRow {
        text: text.into(),
        style: Style::new().add_modifier(Modifier::BOLD),
    }
}

fn blank() -> DetailRow {
    plain("")
}

fn finding_rows(f: &Finding) -> Vec<DetailRow> {
    let color = severity_color(f.severity);
    let mut rows = vec![
        DetailRow {
            text: format!("{}  {}", f.rule, f.severity.as_str()),
            style: Style::new().fg(color).add_modifier(Modifier::BOLD),
        },
        plain(format!("{}:{}", f.file, f.line)),
    ];
    if !f.test.is_empty() {
        rows.push(dim(format!("test  {}", f.test)));
    }
    rows.push(blank());
    rows.push(plain(f.message.clone()));
    rows.push(blank());
    rows.push(heading("Hint"));
    rows.push(plain(format!("  {}", f.suggestion)));
    if let Some(snippet) = &f.snippet {
        if !snippet.is_empty() {
            rows.push(blank());
            rows.push(heading("Code"));
            rows.push(dim(format!("  │ {snippet}")));
        }
    }
    rows
}

fn push_tests(rows: &mut Vec<DetailRow>, title: &str, tests: &[String]) {
    const LIMIT: usize = 12;
    if tests.is_empty() {
        rows.push(dim(format!("{title}  none reported")));
        return;
    }
    rows.push(heading(format!("{title} ({})", tests.len())));
    for test in tests.iter().take(LIMIT) {
        rows.push(plain(format!("  {test}")));
    }
    if tests.len() > LIMIT {
        rows.push(dim(format!("  … and {} more", tests.len() - LIMIT)));
    }
}

fn mutant_rows(result: &MutantResult) -> Vec<DetailRow> {
    let m = &result.mutant;
    let color = status_color(result.status);
    let mut rows = vec![
        DetailRow {
            text: format!("{}  ·  {}", result.status.as_str(), m.operator.as_str()),
            style: Style::new().fg(color).add_modifier(Modifier::BOLD),
        },
        plain(format!(
            "{}  ·  {}:{}  ·  in {}()",
            m.id, m.file, m.line, m.function
        )),
        plain(m.description.clone()),
    ];
    if result.cached {
        rows.push(dim("cached result"));
    }
    if result.status == MutantStatus::Survived {
        rows.push(blank());
        if let Some(group) = result.survivor_group {
            rows.push(heading("Group"));
            rows.push(plain(format!("  {}", group.label())));
        }
        rows.push(heading("Hint"));
        rows.push(plain(format!(
            "  {}",
            survivor_hint(m.operator, &result.passing_tests)
        )));
    }
    rows.push(blank());
    rows.push(heading("Diff"));
    for line in m.diff().lines() {
        let style = if line.starts_with("---") || line.starts_with("+++") || line.starts_with("@@")
        {
            Style::new().fg(Color::DarkGray)
        } else if line.starts_with('-') {
            Style::new().fg(Color::Red)
        } else if line.starts_with('+') {
            Style::new().fg(Color::Green)
        } else {
            Style::new()
        };
        rows.push(DetailRow {
            text: format!("  {line}"),
            style,
        });
    }
    rows.push(blank());
    match result.status {
        MutantStatus::Killed => {
            if !result.failing_tests.is_empty() {
                push_tests(&mut rows, "Failing tests", &result.failing_tests);
            }
        }
        _ => push_tests(&mut rows, "Passing tests", &result.passing_tests),
    }
    rows
}

fn detail_rows(app: &App) -> Vec<DetailRow> {
    let report = app.report;
    match app.tab {
        Tab::Findings => match report.static_findings.get(app.selected()) {
            Some(f) => finding_rows(f),
            None => vec![dim("No static findings in this diff.")],
        },
        Tab::Survivors => match survivors(report).get(app.selected()) {
            Some((_, result)) => mutant_rows(result),
            None => vec![dim("No surviving mutants.")],
        },
        Tab::Mutants => match results(report).get(app.selected()) {
            Some((run, result)) => {
                let mut rows = vec![plain(format!("Run  {}", run.runner.as_str())), blank()];
                rows.extend(mutant_rows(result));
                rows
            }
            None => vec![dim("No mutants were run.")],
        },
    }
}

fn detail_text(app: &App) -> String {
    detail_rows(app)
        .iter()
        .map(|row| row.text.as_str())
        .collect::<Vec<_>>()
        .join("\n")
}

// ---------------------------------------------------------------------------
// Rendering
// ---------------------------------------------------------------------------

fn draw(frame: &mut Frame, app: &mut App) {
    let area = frame.area();
    if area.width < 50 || area.height < 12 {
        let message = Paragraph::new(vec![
            Line::from(Span::styled(
                " Terminal is too small for the interactive view.",
                Style::new().fg(Color::Yellow),
            )),
            Line::from(" Widen the window, or press q to quit and use plain text output."),
        ]);
        frame.render_widget(message, area);
        if app.help {
            draw_help(frame, area);
        }
        return;
    }

    let area = area.inner(Margin {
        vertical: 0,
        horizontal: 1,
    });
    let outer = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Min(0),
        Constraint::Length(1),
    ])
    .split(area);

    draw_header(frame, app, outer[0]);
    draw_tabs(frame, app, outer[1]);
    draw_summary(frame, app, outer[2]);

    let main = outer[3];
    let (list_area, detail_area) = if main.width >= 96 {
        let panes = Layout::horizontal([
            Constraint::Percentage(38),
            Constraint::Length(1),
            Constraint::Percentage(62),
        ])
        .split(main);
        (panes[0], panes[2])
    } else {
        let panes =
            Layout::vertical([Constraint::Percentage(50), Constraint::Percentage(50)]).split(main);
        (panes[0], panes[1])
    };
    draw_list(frame, app, list_area);
    draw_detail(frame, app, detail_area);

    let footer = match &app.status {
        Some(status) => Line::from(Span::styled(
            status.clone(),
            Style::new().fg(Color::Green).add_modifier(Modifier::BOLD),
        )),
        None => Line::from(Span::styled(HINTS, Style::new().fg(Color::DarkGray))),
    };
    frame.render_widget(Paragraph::new(footer), outer[4]);

    if app.help {
        draw_help(frame, area);
    }
}

fn draw_header(frame: &mut Frame, app: &App, area: Rect) {
    let report = app.report;
    let line = Line::from(vec![
        Span::styled(
            "Parrot ",
            Style::new().fg(Color::Green).add_modifier(Modifier::BOLD),
        ),
        Span::raw(" "),
        Span::styled(
            report.version.clone(),
            Style::new().add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            format!("  ·  diff-scoped test audit  ·  {}", report.mode),
            Style::new().fg(Color::DarkGray),
        ),
    ]);
    frame.render_widget(Paragraph::new(line), area);
}

fn draw_tabs(frame: &mut Frame, app: &App, area: Rect) {
    let report = app.report;
    let visible = app.visible_tabs();
    let mut spans: Vec<Span> = Vec::new();
    for (i, tab) in TAB_ORDER.iter().enumerate() {
        if !visible.contains(tab) {
            continue;
        }
        let count = match tab {
            Tab::Findings => report.static_findings.len(),
            Tab::Survivors => survivors(report).len(),
            Tab::Mutants => results(report).len(),
        };
        let style = if *tab == app.tab {
            Style::new()
                .fg(Color::Green)
                .add_modifier(Modifier::BOLD | Modifier::UNDERLINED)
        } else {
            Style::new().fg(Color::DarkGray)
        };
        if i > 0 {
            spans.push(Span::raw(" "));
        }
        spans.push(Span::styled(
            format!("{} {} ({}) ", i + 1, tab.label(), count),
            style,
        ));
    }
    frame.render_widget(Paragraph::new(Line::from(spans)), area);
}

fn draw_summary(frame: &mut Frame, app: &App, area: Rect) {
    let report = app.report;
    let summary = &report.summary;
    let errors = report
        .static_findings
        .iter()
        .filter(|f| f.severity == Severity::Error)
        .count();
    let warnings = report.static_findings.len() - errors;

    let count = |n: usize, singular: &str, plural: &str, color: Option<Color>| -> Span<'static> {
        let label = if n == 1 {
            format!("{n} {singular}")
        } else {
            format!("{n} {plural}")
        };
        match color {
            Some(c) if n > 0 => {
                Span::styled(label, Style::new().fg(c).add_modifier(Modifier::BOLD))
            }
            _ => Span::styled(label, Style::new().fg(Color::DarkGray)),
        }
    };
    let sep = || Span::styled(" · ", Style::new().fg(Color::DarkGray));

    let mut spans = Vec::new();
    spans.push(count(errors, "error", "errors", Some(Color::Red)));
    spans.push(sep());
    spans.push(count(warnings, "warning", "warnings", Some(Color::Yellow)));
    if !summary.baseline_failed && (summary.mutants > 0 || !report.mutation.is_empty()) {
        spans.push(sep());
        spans.push(count(
            summary.killed,
            "killed",
            "killed",
            Some(Color::Green),
        ));
        spans.push(sep());
        spans.push(count(
            summary.survived,
            "survived",
            "survived",
            Some(Color::Yellow),
        ));
        if summary.timed_out > 0 {
            spans.push(sep());
            spans.push(count(
                summary.timed_out,
                "timed out",
                "timed out",
                Some(Color::Yellow),
            ));
        }
        if summary.skipped > 0 {
            spans.push(sep());
            spans.push(count(summary.skipped, "skipped", "skipped", None));
        }
    }
    if report.static_only {
        spans.push(sep());
        spans.push(Span::styled(
            "static only",
            Style::new().fg(Color::DarkGray),
        ));
    }
    if report.dry_run {
        spans.push(sep());
        spans.push(Span::styled("dry run", Style::new().fg(Color::DarkGray)));
    }
    if summary.baseline_failed {
        spans.push(sep());
        spans.push(Span::styled(
            "baseline failed",
            Style::new().fg(Color::Red).add_modifier(Modifier::BOLD),
        ));
    }
    frame.render_widget(Paragraph::new(Line::from(spans)), area);
}

fn list_line(app: &App, idx: usize, width: usize) -> Line<'static> {
    let selected = idx == app.selected();
    let (glyph, color, mut text) = match app.tab {
        Tab::Findings => {
            let f = &app.report.static_findings[idx];
            let tail = if f.test.is_empty() {
                f.message.clone()
            } else {
                f.test.clone()
            };
            (
                severity_glyph(f.severity),
                severity_color(f.severity),
                format!("{}  {}:{}  {}", f.rule, f.file, f.line, tail),
            )
        }
        Tab::Survivors => {
            let result = survivors(app.report)[idx].1;
            let m = &result.mutant;
            (
                "✖",
                Color::Yellow,
                format!(
                    "{}  {}:{}  in {}()",
                    m.operator.as_str(),
                    m.file,
                    m.line,
                    m.function
                ),
            )
        }
        Tab::Mutants => {
            let result = results(app.report)[idx].1;
            let m = &result.mutant;
            (
                status_glyph(result.status),
                status_color(result.status),
                format!(
                    "{:<8} {}  {}:{}  in {}()",
                    result.status.as_str(),
                    m.operator.as_str(),
                    m.file,
                    m.line,
                    m.function
                ),
            )
        }
    };
    let base = Style::new();
    let row_style = if selected {
        base.add_modifier(Modifier::REVERSED | Modifier::BOLD)
    } else {
        base
    };
    let glyph_style = Style::new().fg(color).add_modifier(
        Modifier::BOLD
            | if selected {
                Modifier::REVERSED
            } else {
                Modifier::empty()
            },
    );
    // Trim long rows with an ellipsis, then pad the highlighted row so the
    // selection bar spans the whole pane.
    let available = width.saturating_sub(4);
    if available > 1 && text.chars().count() > available {
        text = text.chars().take(available - 1).collect::<String>() + "…";
    }
    let visible = 4 + text.chars().count();
    if selected && visible < width {
        text.push_str(&" ".repeat(width - visible));
    }
    Line::from(vec![
        Span::styled(format!(" {glyph} "), glyph_style),
        Span::styled(format!(" {text}"), row_style),
    ])
}

fn draw_list(frame: &mut Frame, app: &mut App, area: Rect) {
    let title = match app.tab {
        Tab::Findings => " Findings ",
        Tab::Survivors => " Survivors ",
        Tab::Mutants => " Mutants ",
    };
    let block = Block::bordered()
        .title(Span::styled(
            title,
            Style::new().add_modifier(Modifier::BOLD),
        ))
        .border_style(Style::new().fg(Color::DarkGray));
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let len = app.items_len();
    if len == 0 || inner.height == 0 {
        let empty = match app.tab {
            Tab::Findings => "No static findings",
            Tab::Survivors => "No surviving mutants",
            Tab::Mutants => "No mutants were run",
        };
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(
                format!(" {empty}"),
                Style::new().fg(Color::DarkGray),
            ))),
            inner,
        );
        return;
    }

    let height = inner.height as usize;
    let sel = app.selected().min(len - 1);
    let idx = app.tab.index();
    let mut offset = app.offset[idx];
    if sel < offset {
        offset = sel;
    }
    if sel >= offset + height {
        offset = sel + 1 - height;
    }
    offset = offset.min(len.saturating_sub(height));
    app.offset[idx] = offset;

    let lines: Vec<Line> = (offset..(offset + height).min(len))
        .map(|i| list_line(app, i, inner.width as usize))
        .collect();
    frame.render_widget(Paragraph::new(lines), inner);
}

fn draw_detail(frame: &mut Frame, app: &mut App, area: Rect) {
    let block = Block::bordered()
        .title(Span::styled(
            " Details ",
            Style::new().add_modifier(Modifier::BOLD),
        ))
        .border_style(Style::new().fg(Color::DarkGray));
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let rows = detail_rows(app);
    let max_scroll = rows.len().saturating_sub(1);
    app.detail_scroll = app.detail_scroll.min(max_scroll);
    let lines: Vec<Line> = rows
        .into_iter()
        .map(|row| Line::from(Span::styled(row.text, row.style)))
        .collect();
    let paragraph = Paragraph::new(lines)
        .wrap(Wrap { trim: false })
        .scroll((app.detail_scroll.min(u16::MAX as usize) as u16, 0));
    frame.render_widget(paragraph, inner);
}

fn draw_help(frame: &mut Frame, area: Rect) {
    const KEYS: [(&str, &str); 11] = [
        ("↑ / ↓ or k / j", "Move through the list"),
        ("g / G", "Jump to the first or last item"),
        ("PgUp / PgDn", "Scroll the details pane"),
        ("Tab / ← / →", "Next or previous tab"),
        ("1 / 2 / 3", "Findings, survivors, all mutants"),
        ("y", "Copy the details to the clipboard"),
        ("?", "Show or close this help"),
        ("q / Esc", "Quit the interactive view"),
        ("Ctrl-C", "Quit the interactive view"),
        ("", ""),
        (
            "",
            "SURVIVED means tests passed while the code was mutated.",
        ),
    ];
    let width = area.width.saturating_sub(4).min(78);
    let height = (KEYS.len() as u16 + 2).min(area.height.saturating_sub(2));
    let rect = Rect::new(
        area.x + area.width.saturating_sub(width) / 2,
        area.y + area.height.saturating_sub(height) / 2,
        width,
        height,
    );
    frame.render_widget(Clear, rect);
    let lines: Vec<Line> = KEYS
        .iter()
        .map(|(key, what)| {
            Line::from(vec![
                Span::styled(
                    format!(" {key:<17} "),
                    Style::new().fg(Color::Cyan).add_modifier(Modifier::BOLD),
                ),
                Span::raw(*what),
            ])
        })
        .collect();
    let block = Block::bordered()
        .title(Span::styled(
            " Keys ",
            Style::new().add_modifier(Modifier::BOLD),
        ))
        .border_style(Style::new().fg(Color::Green));
    frame.render_widget(Paragraph::new(lines).block(block), rect);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mutator::{Mutant, Operator};
    use crate::report::{FailOn, Summary};
    use crate::runner::{BaselineReport, RunnerKind};
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;
    use std::collections::BTreeMap;
    use std::path::PathBuf;

    fn demo_report() -> Report {
        let finding = Finding {
            rule: "PAR004".into(),
            severity: Severity::Warning,
            file: "tests/pricing.test.ts".into(),
            line: 18,
            test: "applies a discount".into(),
            message: "oracle mirrors the implementation of 'applyDiscount'".into(),
            suggestion: "compare against an independent expected value".into(),
            snippet: Some("expect(applyDiscount(100, 10)).toBe(90);".into()),
        };
        let mutant = Mutant {
            id: "M001".into(),
            file: "src/pricing.ts".into(),
            path: PathBuf::from("src/pricing.ts"),
            line: 22,
            operator: Operator::Arith,
            function: "applyDiscount".into(),
            description: "arithmetic: * becomes /".into(),
            original: "*".into(),
            replacement: "/".into(),
            start_byte: 0,
            end_byte: 0,
            line_text: "  return price * discount;".into(),
        };
        let result = MutantResult {
            mutant,
            status: MutantStatus::Survived,
            duration_ms: 40,
            passing_tests: vec!["tests/pricing.test.ts > keeps the discount bounded".into()],
            failing_tests: vec![],
            output_tail: String::new(),
            cached: false,
            survivor_group: None,
            seq: 0,
        };
        let run = RunOutcome {
            runner: RunnerKind::Vitest,
            scope: vec!["tests/pricing.test.ts".into()],
            command: "npx vitest run".into(),
            baseline: BaselineReport {
                ok: true,
                duration_ms: 640,
                passed: 12,
                failing: 0,
                command: "npx vitest run".into(),
                output_tail: String::new(),
            },
            results: vec![result],
        };
        Report {
            version: "1.0.0".into(),
            mode: "working tree".into(),
            repo: "/tmp/demo".into(),
            duration_ms: 700,
            files_scanned: 2,
            static_findings: vec![finding],
            mutation: vec![run],
            mutants_generated: 1,
            dry_run: false,
            static_only: false,
            planned_mutants: vec![],
            fail_on: FailOn::Findings,
            summary: Summary {
                findings: 1,
                by_rule: BTreeMap::new(),
                mutants: 1,
                killed: 0,
                survived: 1,
                timed_out: 0,
                skipped: 0,
                baseline_failed: false,
                suppressed_findings: 0,
                suppressed_survivors: 0,
                cached: 0,
            },
        }
    }

    fn render(app: &mut App, width: u16, height: u16) -> String {
        let backend = TestBackend::new(width, height);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal.draw(|frame| draw(frame, app)).unwrap();
        let buffer = terminal.backend().buffer();
        let width = buffer.area.width as usize;
        let mut out = String::new();
        for row in buffer.content.chunks(width) {
            let line: String = row.iter().map(|cell| cell.symbol()).collect();
            out.push_str(line.trim_end());
            out.push('\n');
        }
        out
    }

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    #[test]
    fn draws_findings_and_details() {
        let report = demo_report();
        let mut app = App::new(&report);
        let screen = render(&mut app, 120, 30);
        assert!(screen.contains("Findings (1)"), "{screen}");
        assert!(screen.contains("Survivors (1)"), "{screen}");
        assert!(screen.contains("Mutants (1)"), "{screen}");
        assert!(screen.contains("PAR004"), "{screen}");
        assert!(screen.contains("independent expected value"), "{screen}");
        assert!(screen.contains("1 survived"), "{screen}");
    }

    #[test]
    fn keys_switch_tabs_and_copy_details() {
        let report = demo_report();
        let mut app = App::new(&report);
        app.on_key(key(KeyCode::Char('2')));
        assert_eq!(app.tab, Tab::Survivors);
        let screen = render(&mut app, 120, 30);
        assert!(screen.contains("SURVIVED"), "{screen}");
        assert!(screen.contains("arithmetic: * becomes /"), "{screen}");
        assert!(screen.contains("keeps the discount bounded"), "{screen}");

        app.on_key(key(KeyCode::Char('y')));
        let copied = app.take_copy().unwrap();
        assert!(copied.contains("SURVIVED"), "{copied}");
        assert!(app.take_copy().is_none());
        assert!(app.status.as_deref().unwrap().contains("Copied"));
    }

    #[test]
    fn help_overlay_closes_on_first_key() {
        let report = demo_report();
        let mut app = App::new(&report);
        app.on_key(key(KeyCode::Char('?')));
        let screen = render(&mut app, 120, 30);
        assert!(screen.contains("Keys"), "{screen}");
        assert!(screen.contains("Copy the details"), "{screen}");

        app.on_key(key(KeyCode::Char('q')));
        assert!(!app.help);
        assert!(!app.quit);
        app.on_key(key(KeyCode::Char('q')));
        assert!(app.quit);
    }

    #[test]
    fn cycles_tabs_and_clamps_selection() {
        let report = demo_report();
        let mut app = App::new(&report);
        app.on_key(key(KeyCode::Tab));
        assert_eq!(app.tab, Tab::Survivors);
        app.on_key(key(KeyCode::Tab));
        assert_eq!(app.tab, Tab::Mutants);
        app.on_key(key(KeyCode::Tab));
        assert_eq!(app.tab, Tab::Findings);
        app.on_key(key(KeyCode::Down));
        assert_eq!(app.selected(), 0);
        app.on_key(key(KeyCode::Char('j')));
        assert_eq!(app.selected(), 0);
    }

    #[test]
    fn empty_report_renders_guidance() {
        let mut report = demo_report();
        report.static_findings.clear();
        report.mutation.clear();
        report.summary.findings = 0;
        report.summary.survived = 0;
        report.summary.mutants = 0;
        let mut app = App::new(&report);
        let screen = render(&mut app, 120, 30);
        assert!(screen.contains("No static findings"), "{screen}");
        app.on_key(key(KeyCode::Tab));
        let screen = render(&mut app, 120, 30);
        assert!(screen.contains("No surviving mutants"), "{screen}");
    }

    #[test]
    fn narrow_terminal_renders_stacked_layout() {
        let report = demo_report();
        let mut app = App::new(&report);
        let screen = render(&mut app, 80, 24);
        assert!(screen.contains("PAR004"), "{screen}");
        assert!(screen.contains("Details"), "{screen}");
        let tiny = render(&mut app, 30, 8);
        assert!(tiny.contains("too small"), "{tiny}");
    }
}
