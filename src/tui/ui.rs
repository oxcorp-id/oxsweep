//! Ratatui layout: telemetry header, tab bar, size table, status and key hints.

use std::path::Path;
use std::time::Instant;

use ratatui::Frame;
use ratatui::layout::{Alignment, Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{
    Block, BorderType, Cell, Clear, Paragraph, Row as TableRow, Table, Tabs, Wrap,
};

use super::app::{App, Confirm, Job, Mode, Row, Tab};
use super::picker::Picker;
use crate::core::cleaner::DeleteMode;
use crate::core::{age, format_age, format_count, format_size, format_threshold};

const ACCENT: Color = Color::Rgb(247, 76, 0);
const AMBER: Color = Color::Rgb(217, 119, 6);
const ACTIVE: Color = Color::Cyan;
const MUTED: Color = Color::DarkGray;
const DANGER: Color = Color::Red;
const HIGHLIGHT_BG: Color = Color::Rgb(26, 32, 44);
const BAR_WIDTH: usize = 12;

pub fn draw(f: &mut Frame, app: &mut App) {
    let [header, tabs, body, status, keys] = Layout::vertical([
        Constraint::Length(2),
        Constraint::Length(1),
        Constraint::Min(3),
        Constraint::Length(1),
        Constraint::Length(1),
    ])
    .areas(f.area());

    f.render_widget(header_widget(app), header);
    f.render_widget(tabs_widget(app), tabs);
    draw_body(f, app, body);
    f.render_widget(status_widget(app), status);
    f.render_widget(keys_widget(app), keys);
    match &app.mode {
        Mode::Confirm(confirm) => draw_confirm(f, confirm),
        Mode::Open(picker) => draw_picker(f, picker),
        _ => {}
    }
    if let Some(job) = &app.job {
        draw_job(f, job);
    }
}

/// Spinner frame for work that started at `since`.
fn spinner(since: Instant) -> &'static str {
    const FRAMES: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];
    FRAMES[(since.elapsed().as_millis() / 80) as usize % FRAMES.len()]
}

fn label(text: &str) -> Span<'static> {
    Span::styled(format!("{text} "), Style::new().fg(MUTED))
}

fn value(text: String) -> Span<'static> {
    Span::raw(format!("{text}   "))
}

fn header_widget(app: &App) -> Paragraph<'static> {
    let title = Line::from(vec![
        Span::styled(
            "oxsweep",
            Style::new().fg(ACCENT).add_modifier(Modifier::BOLD),
        ),
        Span::raw("  "),
        Span::raw(app.root.display().to_string()),
    ]);
    let p = &app.progress;
    let telemetry = if app.is_scanning() {
        Line::from(vec![
            Span::styled(
                format!("{} scanning  ", spinner(app.scan_started)),
                Style::new().fg(AMBER),
            ),
            label("files"),
            value(format_count(p.files)),
            label("dirs"),
            value(format_count(p.dirs)),
            label("seen"),
            value(format_size(p.bytes)),
            label("errors"),
            value(format_count(p.errors)),
        ])
    } else if let Some(d) = &app.data {
        let (count, size) = app.selection_summary();
        Line::from(vec![
            label("files"),
            value(format_count(p.files)),
            label("disk"),
            value(format_size(d.tree.node(0).disk)),
            label(&format!(
                "stale >{}",
                format_threshold(app.settings.stale_after)
            )),
            Span::styled(
                format!("{}   ", format_size(app.reclaimable())),
                Style::new().fg(AMBER),
            ),
            label("selected"),
            value(format!("{count} / {}", format_size(size))),
            label("scan"),
            value(format!("{:.1}s", d.elapsed.as_secs_f64())),
            label("errors"),
            value(format_count(p.errors)),
        ])
    } else {
        Line::from(label("no scan data"))
    };
    Paragraph::new(vec![title, telemetry])
}

fn tabs_widget(app: &App) -> Tabs<'static> {
    let counts = app.data.as_ref().map(|d| {
        [
            d.artifacts.len(),
            d.caches.len(),
            d.tree.children(app.cwd).count(),
        ]
    });
    let titles: Vec<Line> = Tab::ALL
        .iter()
        .map(|t| {
            let n = counts
                .map(|c| format!(" {}", c[t.index()]))
                .unwrap_or_default();
            Line::from(format!("[{}: {}{n}]", t.index() + 1, t.title()))
        })
        .collect();
    Tabs::new(titles)
        .select(app.tab.index())
        .style(Style::new().fg(MUTED))
        .highlight_style(Style::new().fg(ACCENT).add_modifier(Modifier::BOLD))
        .divider(" ")
        .padding("", "")
}

/// Proportional bar such as `████░░░░░░░░`.
fn bar(part: u64, whole: u64) -> String {
    let filled = if whole == 0 {
        0
    } else {
        ((part as f64 / whole as f64) * BAR_WIDTH as f64).round() as usize
    }
    .min(BAR_WIDTH);
    format!("{}{}", "█".repeat(filled), "░".repeat(BAR_WIDTH - filled))
}

fn checkbox(app: &App, row: &Row) -> Cell<'static> {
    if row.locked {
        Cell::from(Span::styled("[LOCK]", Style::new().fg(ACTIVE)))
    } else if app.selected[app.tab.index()].contains(&row.path) {
        Cell::from(Span::styled(
            "[x]",
            Style::new().fg(ACCENT).add_modifier(Modifier::BOLD),
        ))
    } else {
        Cell::from(Span::styled("[ ]", Style::new().fg(MUTED)))
    }
}

fn right(text: String) -> Cell<'static> {
    Cell::from(Line::from(text).alignment(Alignment::Right))
}

fn draw_body(f: &mut Frame, app: &mut App, area: Rect) {
    let title = match app.tab {
        Tab::Artifacts => format!(
            " Build artifacts   filter {}   sort {} ",
            app.filter.label(),
            app.sort.label()
        ),
        Tab::Caches => format!(" Global dev and AI caches   sort {} ", app.sort.label()),
        Tab::Explorer => format!(" {}   sort {} ", app.cwd_path().display(), app.sort.label()),
    };
    let block = Block::bordered()
        .border_type(BorderType::Plain)
        .border_style(Style::new().fg(MUTED))
        .title(Span::styled(title, Style::new().fg(Color::Reset)));

    if app.rows.is_empty() {
        let msg = if app.data.is_none() && app.is_scanning() {
            format!(
                "{} Scanning {}\n{} files, {}",
                spinner(app.scan_started),
                app.root.display(),
                format_count(app.progress.files),
                format_size(app.progress.bytes)
            )
        } else if !app.query.is_empty() {
            format!(
                "Nothing matches \"{}\". Press Esc to clear the search.",
                app.query
            )
        } else {
            match app.tab {
                Tab::Artifacts => format!(
                    "No build artifacts found under {}. Press r to rescan.",
                    app.root.display()
                ),
                Tab::Caches => "No known developer or AI caches found on this machine.".into(),
                Tab::Explorer => "This directory is empty. Press Backspace to go up.".into(),
            }
        };
        let inner = block.inner(area);
        f.render_widget(block, area);
        let [mid] = Layout::vertical([Constraint::Length(2)])
            .flex(ratatui::layout::Flex::Center)
            .areas(inner);
        f.render_widget(
            Paragraph::new(msg)
                .alignment(Alignment::Center)
                .style(Style::new().fg(MUTED)),
            mid,
        );
        return;
    }

    let table = build_table(app).block(block);
    f.render_stateful_widget(table, area, &mut app.table);
}

fn build_table(app: &App) -> Table<'static> {
    let header_style = Style::new().fg(MUTED);
    let max = app.rows.iter().map(|r| r.size).max().unwrap_or(0);
    let stale_tag = format!("[STALE >{}]", format_threshold(app.settings.stale_after));

    let (header, widths, rows): (Vec<&str>, Vec<Constraint>, Vec<TableRow>) = match app.tab {
        Tab::Artifacts => (
            vec!["", "Ecosystem", "Size", "", "Age", "Status", "Path"],
            vec![
                Constraint::Length(6),
                Constraint::Length(9),
                Constraint::Length(10),
                Constraint::Length(BAR_WIDTH as u16),
                Constraint::Length(9),
                Constraint::Length(13),
                Constraint::Fill(1),
            ],
            app.rows
                .iter()
                .map(|r| {
                    let (status, color) = if r.active {
                        (Span::styled("[ACTIVE]", Style::new().fg(ACTIVE)), ACTIVE)
                    } else if r.stale {
                        (
                            Span::styled(stale_tag.clone(), Style::new().fg(AMBER)),
                            AMBER,
                        )
                    } else {
                        (Span::raw(""), MUTED)
                    };
                    TableRow::new(vec![
                        checkbox(app, r),
                        Cell::from(r.tag.clone()),
                        right(format_size(r.size)),
                        Cell::from(Span::styled(bar(r.size, max), Style::new().fg(color))),
                        right(format_age(age(app.now, r.mtime))),
                        Cell::from(status),
                        Cell::from(r.label.clone()),
                    ])
                    .style(if r.stale || r.active {
                        Style::new()
                    } else {
                        Style::new().fg(MUTED)
                    })
                })
                .collect(),
        ),
        Tab::Caches => (
            vec!["", "Cache", "Size", "", "Modified", "Path"],
            vec![
                Constraint::Length(4),
                Constraint::Length(24),
                Constraint::Length(10),
                Constraint::Length(BAR_WIDTH as u16),
                Constraint::Length(9),
                Constraint::Fill(1),
            ],
            app.rows
                .iter()
                .map(|r| {
                    TableRow::new(vec![
                        checkbox(app, r),
                        Cell::from(r.label.clone()),
                        right(format_size(r.size)),
                        Cell::from(Span::styled(bar(r.size, max), Style::new().fg(AMBER))),
                        right(format_age(age(app.now, r.mtime))),
                        Cell::from(Span::styled(
                            r.path.display().to_string(),
                            Style::new().fg(MUTED),
                        )),
                    ])
                })
                .collect(),
        ),
        Tab::Explorer => {
            let parent = app
                .data
                .as_ref()
                .map(|d| d.tree.node(app.cwd).disk)
                .unwrap_or(0);
            (
                vec!["", "Size", "%", "", "Items", "Modified", "Name"],
                vec![
                    Constraint::Length(4),
                    Constraint::Length(10),
                    Constraint::Length(6),
                    Constraint::Length(BAR_WIDTH as u16),
                    Constraint::Length(9),
                    Constraint::Length(9),
                    Constraint::Fill(1),
                ],
                app.rows
                    .iter()
                    .map(|r| {
                        let pct = if parent == 0 {
                            0.0
                        } else {
                            r.size as f64 * 100.0 / parent as f64
                        };
                        let name_style = if r.is_dir {
                            Style::new().add_modifier(Modifier::BOLD)
                        } else {
                            Style::new()
                        };
                        TableRow::new(vec![
                            checkbox(app, r),
                            right(format_size(r.size)),
                            right(format!("{pct:.1}")),
                            Cell::from(Span::styled(bar(r.size, parent), Style::new().fg(ACCENT))),
                            right(if r.is_dir {
                                format_count(r.items)
                            } else {
                                String::new()
                            }),
                            right(format_age(age(app.now, r.mtime))),
                            Cell::from(Span::styled(r.label.clone(), name_style)),
                        ])
                    })
                    .collect(),
            )
        }
    };

    let header =
        TableRow::new(header.into_iter().map(|h| Cell::from(h.to_string()))).style(header_style);
    Table::new(rows, widths)
        .header(header)
        .column_spacing(2)
        .row_highlight_style(
            Style::new()
                .bg(HIGHLIGHT_BG)
                .fg(Color::Rgb(230, 237, 243))
                .add_modifier(Modifier::BOLD),
        )
        .highlight_symbol("▌")
}

fn status_widget(app: &App) -> Paragraph<'static> {
    let line = match &app.mode {
        Mode::Search => Line::from(vec![
            Span::styled("/", Style::new().fg(ACCENT)),
            Span::raw(app.query.clone()),
            Span::styled("▏", Style::new().fg(ACCENT)),
            Span::styled("   Enter keep   Esc clear", Style::new().fg(MUTED)),
        ]),
        _ => match (&app.status, app.query.is_empty()) {
            (Some(msg), _) => Line::from(Span::styled(msg.clone(), Style::new().fg(AMBER))),
            (None, false) => Line::from(vec![
                label("search"),
                Span::raw(format!("\"{}\"", app.query)),
            ]),
            (None, true) => Line::default(),
        },
    };
    Paragraph::new(line)
}

fn keys_widget(app: &App) -> Paragraph<'static> {
    let mut keys: Vec<(&str, &str)> = vec![("tab", "view"), ("↑↓", "move")];
    if app.tab == Tab::Explorer {
        keys.extend([("⏎", "open"), ("⌫", "up")]);
    }
    keys.push(("space", "select"));
    if app.tab == Tab::Artifacts {
        keys.extend([("a", "stale"), ("f", "filter")]);
    }
    keys.extend([
        ("s", "sort"),
        ("/", "search"),
        ("d", "trash"),
        ("D", "delete"),
        ("o", "folder"),
        ("r", "rescan"),
        ("q", "quit"),
    ]);
    let spans: Vec<Span> = keys
        .into_iter()
        .flat_map(|(k, v)| {
            [
                Span::styled(k.to_string(), Style::new().add_modifier(Modifier::BOLD)),
                Span::styled(format!(" {v}  "), Style::new().fg(MUTED)),
            ]
        })
        .collect();
    Paragraph::new(Line::from(spans))
}

fn draw_confirm(f: &mut Frame, confirm: &Confirm) {
    // Each path takes one line, so the y/n row is never pushed out of the box.
    let shown = usize::from(f.area().height.saturating_sub(9)).min(6);
    let path_width = usize::from(modal_width(f.area())).saturating_sub(2 + 12);
    let (title, color, note) = match confirm.mode {
        DeleteMode::Trash => (
            " Move to Trash ",
            AMBER,
            Span::styled(
                "Restorable from the OS Trash. Empty it to free the space.",
                Style::new().fg(MUTED),
            ),
        ),
        DeleteMode::Permanent => (
            " Delete permanently ",
            DANGER,
            Span::styled(
                "This bypasses the Trash and cannot be undone.",
                Style::new().fg(DANGER).add_modifier(Modifier::BOLD),
            ),
        ),
    };
    let mut lines = vec![
        Line::from(format!(
            "{} items, {}",
            format_count(confirm.targets.len() as u64),
            format_size(confirm.total())
        )),
        Line::default(),
    ];
    for (path, size) in confirm.targets.iter().take(shown) {
        lines.push(Line::from(vec![
            Span::styled(
                format!("{:>10}  ", format_size(*size)),
                Style::new().fg(MUTED),
            ),
            Span::raw(tail(path, path_width)),
        ]));
    }
    if confirm.targets.len() > shown {
        lines.push(Line::from(Span::styled(
            format!("and {} more", confirm.targets.len() - shown),
            Style::new().fg(MUTED),
        )));
    }
    lines.extend([
        Line::default(),
        Line::from(note),
        Line::default(),
        Line::from(vec![
            Span::styled("y", Style::new().fg(color).add_modifier(Modifier::BOLD)),
            Span::raw(" confirm    "),
            Span::styled("n", Style::new().add_modifier(Modifier::BOLD)),
            Span::raw(" cancel"),
        ]),
    ]);

    draw_modal(f, title, color, lines);
}

fn modal_width(screen: Rect) -> u16 {
    screen.width.saturating_sub(4).min(80)
}

/// The end of `path`, cut to `width` characters.
fn tail(path: &Path, width: usize) -> String {
    let text = path.display().to_string();
    let len = text.chars().count();
    if len <= width {
        return text;
    }
    let kept: String = text.chars().skip(len + 1 - width).collect();
    format!("…{kept}")
}

fn draw_picker(f: &mut Frame, picker: &Picker) {
    let width = usize::from(modal_width(f.area())).saturating_sub(2);
    // Hints sit above the list so a short screen never hides them.
    let mut lines = vec![
        Line::from(vec![
            Span::raw(tail(Path::new(&picker.input), width.saturating_sub(1))),
            Span::styled("▏", Style::new().fg(ACCENT)),
        ]),
        Line::from(Span::styled(
            "↑↓ pick  → open  ← up  ⏎ scan  esc cancel",
            Style::new().fg(MUTED),
        )),
    ];
    if let Some(error) = &picker.error {
        lines.push(Line::from(Span::styled(
            error.clone(),
            Style::new().fg(DANGER),
        )));
    }
    let rows = usize::from(f.area().height)
        .saturating_sub(lines.len() + 2)
        .min(12);
    let first = (picker.selected.unwrap_or(0) + 1).saturating_sub(rows);
    for (index, name) in picker.entries.iter().enumerate().skip(first).take(rows) {
        let text = tail(Path::new(name), width.saturating_sub(2));
        lines.push(Line::from(if picker.selected == Some(index) {
            Span::styled(
                format!("▌ {text}"),
                Style::new().bg(HIGHLIGHT_BG).add_modifier(Modifier::BOLD),
            )
        } else {
            Span::raw(format!("  {text}"))
        }));
    }
    if picker.entries.is_empty() {
        lines.push(Line::from(Span::styled(
            "  (no subfolders)",
            Style::new().fg(MUTED),
        )));
    }
    draw_modal(f, " Open folder ", ACCENT, lines);
}

fn draw_job(f: &mut Frame, job: &Job) {
    let (title, color) = match job.mode {
        DeleteMode::Trash => (" Moving to Trash ", AMBER),
        DeleteMode::Permanent => (" Deleting ", DANGER),
    };
    let lines = vec![
        Line::from(vec![
            Span::styled(
                format!("{}  ", spinner(job.started)),
                Style::new().fg(color),
            ),
            Span::raw(format!(
                "item {} of {}, {}s elapsed",
                job.done + 1,
                job.total,
                job.started.elapsed().as_secs()
            )),
        ]),
        Line::from(Span::styled(
            bar(job.done as u64, job.total as u64),
            Style::new().fg(color),
        )),
        Line::from(tail(
            &job.current,
            usize::from(modal_width(f.area())).saturating_sub(2),
        )),
        Line::default(),
        Line::from(Span::styled(
            "Please wait. Large folders can take a while.",
            Style::new().fg(MUTED),
        )),
    ];
    draw_modal(f, title, color, lines);
}

fn draw_modal(f: &mut Frame, title: &'static str, color: Color, lines: Vec<Line>) {
    let screen = f.area();
    let width = modal_width(screen);
    let height = (lines.len() as u16 + 2).min(screen.height);
    let area = Rect {
        x: screen.x + (screen.width - width) / 2,
        y: screen.y + (screen.height - height) / 2,
        width,
        height,
    };
    f.render_widget(Clear, area);
    f.render_widget(
        Paragraph::new(lines).wrap(Wrap { trim: false }).block(
            Block::bordered()
                .border_type(BorderType::Plain)
                .border_style(Style::new().fg(color))
                .title(Span::styled(
                    title,
                    Style::new().fg(color).add_modifier(Modifier::BOLD),
                )),
        ),
        area,
    );
}
