//! TUI state: tabs, drill-down stack, sorting, filtering, search and selection.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use anyhow::Result;
use crossbeam_channel::{Receiver, TryRecvError, unbounded};
use crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use ratatui::DefaultTerminal;
use ratatui::widgets::TableState;

use super::picker::Picker;
use super::ui;
use crate::core::cleaner::{self, CleanReport, DeleteMode};
use crate::core::detector::Ecosystem;
use crate::core::format_size;
use crate::core::scanner::{self, Progress, ScanEvent, ScanOptions, ScanResult};
use crate::core::tree::{NodeId, ROOT};

#[derive(Debug, Clone, Copy)]
pub struct Settings {
    pub stale_after: Duration,
    pub include_active: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Artifacts,
    Caches,
    Explorer,
}

impl Tab {
    pub const ALL: [Tab; 3] = [Tab::Artifacts, Tab::Caches, Tab::Explorer];

    pub fn index(self) -> usize {
        self as usize
    }

    pub fn title(self) -> &'static str {
        match self {
            Tab::Artifacts => "Build Artifacts",
            Tab::Caches => "Global Caches",
            Tab::Explorer => "Disk Explorer",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortMode {
    Size,
    Age,
    Name,
}

impl SortMode {
    fn next(self) -> Self {
        match self {
            SortMode::Size => SortMode::Age,
            SortMode::Age => SortMode::Name,
            SortMode::Name => SortMode::Size,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            SortMode::Size => "Size ↓",
            SortMode::Age => "Age ↓",
            SortMode::Name => "Name ↑",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EcoFilter {
    All,
    Rust,
    Node,
    Python,
    Other,
}

impl EcoFilter {
    fn next(self) -> Self {
        match self {
            EcoFilter::All => EcoFilter::Rust,
            EcoFilter::Rust => EcoFilter::Node,
            EcoFilter::Node => EcoFilter::Python,
            EcoFilter::Python => EcoFilter::Other,
            EcoFilter::Other => EcoFilter::All,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            EcoFilter::All => "All",
            EcoFilter::Rust => "Rust",
            EcoFilter::Node => "Node",
            EcoFilter::Python => "Python",
            EcoFilter::Other => "Other",
        }
    }

    fn matches(self, eco: Ecosystem) -> bool {
        match self {
            EcoFilter::All => true,
            EcoFilter::Rust => eco == Ecosystem::Rust,
            EcoFilter::Node => eco == Ecosystem::Node,
            EcoFilter::Python => eco == Ecosystem::Python,
            EcoFilter::Other => {
                !matches!(eco, Ecosystem::Rust | Ecosystem::Node | Ecosystem::Python)
            }
        }
    }
}

/// One table row, built from whichever view is active.
#[derive(Debug, Clone)]
pub struct Row {
    pub path: PathBuf,
    pub label: String,
    pub tag: String,
    pub size: u64,
    pub items: u64,
    pub mtime: Option<SystemTime>,
    pub is_dir: bool,
    pub active: bool,
    pub stale: bool,
    /// Active project that cannot be selected without `--include-active`.
    pub locked: bool,
    pub node: Option<NodeId>,
}

#[derive(Debug, Clone)]
pub struct Confirm {
    pub mode: DeleteMode,
    pub targets: Vec<(PathBuf, u64)>,
}

impl Confirm {
    pub fn total(&self) -> u64 {
        self.targets.iter().map(|(_, s)| s).sum()
    }
}

#[derive(Debug, Clone, Default)]
pub enum Mode {
    #[default]
    Normal,
    Search,
    Confirm(Confirm),
    Open(Picker),
}

enum CleanEvent {
    Started(usize, PathBuf),
    Done(CleanReport),
}

/// A delete running on a background thread.
pub struct Job {
    pub mode: DeleteMode,
    pub total: usize,
    pub done: usize,
    pub current: PathBuf,
    pub started: Instant,
    rx: Receiver<CleanEvent>,
}

pub struct App {
    pub root: PathBuf,
    pub opts: ScanOptions,
    pub settings: Settings,
    pub tab: Tab,
    pub sort: SortMode,
    pub filter: EcoFilter,
    pub query: String,
    pub mode: Mode,
    pub progress: Progress,
    pub data: Option<ScanResult>,
    /// Directory shown in the Disk Explorer.
    pub cwd: NodeId,
    pub rows: Vec<Row>,
    pub table: TableState,
    pub selected: [HashSet<PathBuf>; 3],
    pub status: Option<String>,
    pub should_quit: bool,
    pub now: SystemTime,
    pub job: Option<Job>,
    pub scan_started: Instant,
    scan_rx: Option<Receiver<ScanEvent>>,
    stack: Vec<(NodeId, usize)>,
    cursors: [usize; 3],
}

impl App {
    fn empty(root: PathBuf, opts: ScanOptions, settings: Settings) -> Self {
        Self {
            root,
            opts,
            settings,
            tab: Tab::Artifacts,
            sort: SortMode::Size,
            filter: EcoFilter::All,
            query: String::new(),
            mode: Mode::Normal,
            progress: Progress::default(),
            data: None,
            cwd: ROOT,
            rows: Vec::new(),
            table: TableState::default(),
            selected: Default::default(),
            status: None,
            should_quit: false,
            now: SystemTime::now(),
            job: None,
            scan_started: Instant::now(),
            scan_rx: None,
            stack: Vec::new(),
            cursors: [0; 3],
        }
    }

    /// Creates the app and starts a background scan.
    pub fn new(root: PathBuf, opts: ScanOptions, settings: Settings) -> Self {
        let mut app = Self::empty(root, opts, settings);
        app.start_scan();
        app
    }

    /// Creates the app from a finished scan (used by tests and headless tooling).
    pub fn with_result(result: ScanResult, settings: Settings) -> Self {
        let root = result.tree.root_path().to_path_buf();
        let mut app = Self::empty(root, ScanOptions::default(), settings);
        app.load(result);
        app
    }

    pub fn is_scanning(&self) -> bool {
        self.scan_rx.is_some()
    }

    pub fn is_deleting(&self) -> bool {
        self.job.is_some()
    }

    pub fn run(mut self, terminal: &mut DefaultTerminal) -> Result<()> {
        while !self.should_quit {
            terminal.draw(|f| ui::draw(f, &mut self))?;
            if event::poll(Duration::from_millis(50))?
                && let Event::Key(key) = event::read()?
            {
                self.handle_key(key);
            }
            self.poll_scan();
            self.poll_clean();
        }
        Ok(())
    }

    pub fn start_scan(&mut self) {
        self.scan_rx = Some(scanner::spawn_scan(self.root.clone(), self.opts));
        self.progress = Progress::default();
        self.scan_started = Instant::now();
        self.data = None;
        self.rows.clear();
        self.table.select(None);
        for set in &mut self.selected {
            set.clear();
        }
    }

    /// Drains scanner events without blocking.
    pub fn poll_scan(&mut self) {
        let Some(rx) = &self.scan_rx else {
            return;
        };
        let outcome = loop {
            match rx.try_recv() {
                Ok(ScanEvent::Progress(p)) => self.progress = p,
                Ok(ScanEvent::Done(result)) => break Some(Ok(result)),
                Ok(ScanEvent::Failed(e)) => break Some(Err(e)),
                Err(TryRecvError::Empty) => break None,
                Err(TryRecvError::Disconnected) => {
                    break Some(Err("scanner stopped unexpectedly".to_string()));
                }
            }
        };
        match outcome {
            None => {}
            Some(Ok(result)) => {
                self.scan_rx = None;
                self.load(*result);
            }
            Some(Err(e)) => {
                self.scan_rx = None;
                self.status = Some(format!("Scan failed: {e}"));
            }
        }
    }

    fn load(&mut self, result: ScanResult) {
        self.progress = result.progress.clone();
        self.data = Some(result);
        self.cwd = ROOT;
        self.stack.clear();
        self.cursors = [0; 3];
        self.now = SystemTime::now();
        self.rebuild();
    }

    /// Path of the directory shown in the Disk Explorer.
    pub fn cwd_path(&self) -> PathBuf {
        match &self.data {
            Some(d) => d.tree.path(self.cwd),
            None => self.root.clone(),
        }
    }

    pub fn cursor(&self) -> usize {
        self.cursors[self.tab.index()]
    }

    pub fn current_row(&self) -> Option<&Row> {
        self.rows.get(self.cursor())
    }

    /// Bytes freed by deleting every stale, unlocked artifact.
    pub fn reclaimable(&self) -> u64 {
        let Some(d) = &self.data else { return 0 };
        d.artifacts
            .iter()
            .filter(|a| {
                a.is_stale(self.now, self.settings.stale_after)
                    && (self.settings.include_active || !a.is_active(self.now))
            })
            .map(|a| a.size)
            .sum()
    }

    /// Selected item count and their total size in the current tab.
    pub fn selection_summary(&self) -> (usize, u64) {
        let set = &self.selected[self.tab.index()];
        (set.len(), set.iter().map(|p| self.size_of(p)).sum())
    }

    fn size_of(&self, path: &Path) -> u64 {
        let Some(d) = &self.data else { return 0 };
        d.tree
            .find(path)
            .map(|id| d.tree.node(id).disk)
            .or_else(|| d.caches.iter().find(|c| c.path == path).map(|c| c.size))
            .unwrap_or(0)
    }

    /// Recomputes the visible rows for the active tab.
    pub fn rebuild(&mut self) {
        let now = self.now;
        let settings = self.settings;
        let mut rows: Vec<Row> = match &self.data {
            None => Vec::new(),
            Some(d) => match self.tab {
                Tab::Artifacts => d
                    .artifacts
                    .iter()
                    .filter(|a| self.filter.matches(a.ecosystem))
                    .map(|a| {
                        let active = a.is_active(now);
                        Row {
                            path: a.path.clone(),
                            label: display_rel(&self.root, &a.path),
                            tag: a.ecosystem.label().to_string(),
                            size: a.size,
                            items: d.tree.node(a.node).items,
                            mtime: a.project_mtime,
                            is_dir: true,
                            active,
                            stale: a.is_stale(now, settings.stale_after),
                            locked: active && !settings.include_active,
                            node: Some(a.node),
                        }
                    })
                    .collect(),
                Tab::Caches => d
                    .caches
                    .iter()
                    .map(|c| Row {
                        path: c.path.clone(),
                        label: c.name.clone(),
                        tag: String::new(),
                        size: c.size,
                        items: c.items,
                        mtime: c.newest,
                        is_dir: true,
                        active: false,
                        stale: false,
                        locked: false,
                        node: None,
                    })
                    .collect(),
                Tab::Explorer => d
                    .tree
                    .children(self.cwd)
                    .map(|id| {
                        let n = d.tree.node(id);
                        Row {
                            path: d.tree.path(id),
                            label: if n.is_dir {
                                format!("{}/", n.name)
                            } else {
                                n.name.clone()
                            },
                            tag: String::new(),
                            size: n.disk,
                            items: n.items,
                            mtime: if n.is_dir { n.newest } else { n.mtime },
                            is_dir: n.is_dir,
                            active: false,
                            stale: false,
                            locked: false,
                            node: Some(id),
                        }
                    })
                    .collect(),
            },
        };

        if !self.query.is_empty() {
            let q = self.query.to_lowercase();
            // Artifact labels are already root-relative paths; caches also match their path.
            let match_path = self.tab == Tab::Caches;
            rows.retain(|r| {
                r.label.to_lowercase().contains(&q)
                    || (match_path && r.path.to_string_lossy().to_lowercase().contains(&q))
            });
        }
        match self.sort {
            SortMode::Size => {
                rows.sort_by(|a, b| b.size.cmp(&a.size).then_with(|| a.label.cmp(&b.label)))
            }
            // Oldest first; unknown timestamps last.
            SortMode::Age => rows.sort_by_key(|r| (r.mtime.is_none(), r.mtime)),
            SortMode::Name => rows.sort_by_cached_key(|r| r.label.to_lowercase()),
        }
        self.rows = rows;
        self.set_cursor(self.cursor());
    }

    fn set_cursor(&mut self, pos: usize) {
        let pos = pos.min(self.rows.len().saturating_sub(1));
        self.cursors[self.tab.index()] = pos;
        self.table.select((!self.rows.is_empty()).then_some(pos));
    }

    fn move_cursor(&mut self, delta: isize) {
        self.set_cursor(self.cursor().saturating_add_signed(delta));
    }

    fn switch_tab(&mut self, tab: Tab) {
        if self.tab != tab {
            self.tab = tab;
            self.query.clear();
            self.rebuild();
        }
    }

    /// Drills into the highlighted directory (Disk Explorer only).
    pub fn enter(&mut self) {
        if self.tab != Tab::Explorer {
            return;
        }
        let Some(Row {
            is_dir: true,
            node: Some(id),
            ..
        }) = self.current_row()
        else {
            return;
        };
        let id = *id;
        self.stack.push((self.cwd, self.cursor()));
        self.cwd = id;
        self.cursors[Tab::Explorer.index()] = 0;
        self.query.clear();
        self.rebuild();
    }

    /// Returns to the parent directory (Disk Explorer only).
    pub fn leave(&mut self) {
        if self.tab != Tab::Explorer {
            return;
        }
        if let Some((id, cursor)) = self.stack.pop() {
            self.cwd = id;
            self.cursors[Tab::Explorer.index()] = cursor;
            self.query.clear();
            self.rebuild();
        }
    }

    fn toggle(&mut self) {
        let Some(row) = self.current_row().cloned() else {
            return;
        };
        if row.locked {
            self.status = Some(format!(
                "{} belongs to a project modified in the last 24h. Restart with --include-active to unlock it.",
                row.label
            ));
            return;
        }
        let set = &mut self.selected[self.tab.index()];
        if !set.remove(&row.path) {
            set.insert(row.path);
        }
        self.move_cursor(1);
    }

    fn select_stale(&mut self) {
        if self.tab != Tab::Artifacts {
            self.status = Some("a selects stale build artifacts; switch to tab 1.".into());
            return;
        }
        let picks: Vec<(PathBuf, u64)> = self
            .rows
            .iter()
            .filter(|r| r.stale && !r.locked)
            .map(|r| (r.path.clone(), r.size))
            .collect();
        let total: u64 = picks.iter().map(|(_, s)| s).sum();
        let count = picks.len();
        self.selected[Tab::Artifacts.index()].extend(picks.into_iter().map(|(p, _)| p));
        self.status = Some(format!(
            "Selected {count} stale artifacts ({}).",
            format_size(total)
        ));
    }

    fn request_delete(&mut self, mode: DeleteMode) {
        if self.data.is_none() {
            return;
        }
        let set = &self.selected[self.tab.index()];
        let mut targets: Vec<(PathBuf, u64)> = if set.is_empty() {
            match self.current_row() {
                None => return,
                Some(r) if r.locked => {
                    self.status = Some(format!(
                        "{} is in an active project. Restart with --include-active to delete it.",
                        r.label
                    ));
                    return;
                }
                Some(r) => vec![(r.path.clone(), r.size)],
            }
        } else {
            set.iter().map(|p| (p.clone(), self.size_of(p))).collect()
        };
        targets.sort_by_key(|t| std::cmp::Reverse(t.1));
        self.mode = Mode::Confirm(Confirm { mode, targets });
    }

    /// Starts deleting on a background thread so the UI keeps drawing.
    fn execute(&mut self, confirm: Confirm) {
        let (tx, rx) = unbounded();
        self.job = Some(Job {
            mode: confirm.mode,
            total: confirm.targets.len(),
            done: 0,
            current: PathBuf::new(),
            started: Instant::now(),
            rx,
        });
        std::thread::spawn(move || {
            let report = cleaner::delete_all(&confirm.targets, confirm.mode, |i, path| {
                let _ = tx.send(CleanEvent::Started(i, path.to_path_buf()));
            });
            let _ = tx.send(CleanEvent::Done(report));
        });
    }

    /// Drains delete events without blocking.
    pub fn poll_clean(&mut self) {
        let Some(job) = &mut self.job else { return };
        let report = loop {
            match job.rx.try_recv() {
                Ok(CleanEvent::Started(done, path)) => {
                    job.done = done;
                    job.current = path;
                }
                Ok(CleanEvent::Done(report)) => break report,
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => {
                    self.job = None;
                    self.status = Some("Delete stopped unexpectedly. Press r to rescan.".into());
                    return;
                }
            }
        };
        let mode = job.mode;
        self.job = None;
        self.finish_delete(mode, report);
    }

    fn finish_delete(&mut self, mode: DeleteMode, mut report: CleanReport) {
        let Some(d) = self.data.as_mut() else { return };
        cleaner::detach(&mut d.tree, &mut report);
        for (path, freed) in &report.removed {
            d.artifacts.retain(|a| !a.path.starts_with(path));
            for a in d.artifacts.iter_mut().filter(|a| path.starts_with(&a.path)) {
                a.size = a.size.saturating_sub(*freed);
            }
            d.caches.retain(|c| !c.path.starts_with(path));
            for c in d.caches.iter_mut().filter(|c| path.starts_with(&c.path)) {
                c.size = c.size.saturating_sub(*freed);
            }
            for set in &mut self.selected {
                set.retain(|p| !p.starts_with(path));
            }
        }
        if !d.tree.is_live(self.cwd) {
            self.cwd = ROOT;
            self.stack.clear();
        }
        let mut msg = report.summary(mode);
        if let Some((path, err)) = report.failed.first() {
            msg.push_str(&format!(
                " {} failed, first: {}: {err}",
                report.failed.len(),
                path.display()
            ));
        }
        self.status = Some(msg);
        self.rebuild();
    }

    pub fn handle_key(&mut self, key: KeyEvent) {
        if key.kind != KeyEventKind::Press {
            return;
        }
        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
            self.should_quit = true;
            return;
        }
        // Quitting or rescanning mid-delete would leave half-removed folders.
        if self.is_deleting() {
            return;
        }
        match std::mem::take(&mut self.mode) {
            Mode::Confirm(confirm) => match key.code {
                KeyCode::Char('y' | 'Y') | KeyCode::Enter => self.execute(confirm),
                KeyCode::Char('n' | 'N' | 'q') | KeyCode::Esc => {
                    self.status = Some("Cancelled.".into());
                }
                _ => self.mode = Mode::Confirm(confirm),
            },
            Mode::Search => {
                match key.code {
                    KeyCode::Esc => self.query.clear(),
                    KeyCode::Enter => {}
                    KeyCode::Backspace => {
                        self.query.pop();
                        self.mode = Mode::Search;
                    }
                    KeyCode::Char(c) => {
                        self.query.push(c);
                        self.mode = Mode::Search;
                    }
                    _ => self.mode = Mode::Search,
                }
                self.rebuild();
            }
            Mode::Open(picker) => self.handle_open(picker, key),
            Mode::Normal => self.handle_normal(key),
        }
    }

    fn handle_open(&mut self, mut picker: Picker, key: KeyEvent) {
        match key.code {
            KeyCode::Esc => return,
            KeyCode::Enter => {
                if let Some(dir) = picker.target() {
                    self.root = dir;
                    self.query.clear();
                    // shortcut: a scan still running for the old folder finishes unread; add cancellation if that hurts.
                    self.start_scan();
                    return;
                }
            }
            KeyCode::Up => picker.move_selection(-1),
            KeyCode::Down => picker.move_selection(1),
            KeyCode::Right => picker.open_highlighted(),
            KeyCode::Left => picker.up(),
            KeyCode::Backspace => picker.pop(),
            KeyCode::Char(c) => picker.push(c),
            _ => {}
        }
        self.mode = Mode::Open(picker);
    }

    fn handle_normal(&mut self, key: KeyEvent) {
        self.status = None;
        match key.code {
            KeyCode::Char('q') => self.should_quit = true,
            KeyCode::Esc if !self.query.is_empty() => {
                self.query.clear();
                self.rebuild();
            }
            KeyCode::Esc => self.should_quit = true,
            KeyCode::Tab => self.switch_tab(Tab::ALL[(self.tab.index() + 1) % 3]),
            KeyCode::BackTab => self.switch_tab(Tab::ALL[(self.tab.index() + 2) % 3]),
            KeyCode::Char('1') => self.switch_tab(Tab::Artifacts),
            KeyCode::Char('2') => self.switch_tab(Tab::Caches),
            KeyCode::Char('3') => self.switch_tab(Tab::Explorer),
            KeyCode::Down | KeyCode::Char('j') => self.move_cursor(1),
            KeyCode::Up | KeyCode::Char('k') => self.move_cursor(-1),
            KeyCode::PageDown => self.move_cursor(15),
            KeyCode::PageUp => self.move_cursor(-15),
            KeyCode::Home | KeyCode::Char('g') => self.set_cursor(0),
            KeyCode::End | KeyCode::Char('G') => self.set_cursor(usize::MAX),
            KeyCode::Enter | KeyCode::Right | KeyCode::Char('l') => self.enter(),
            KeyCode::Backspace | KeyCode::Left | KeyCode::Char('h') => self.leave(),
            KeyCode::Char(' ') => self.toggle(),
            KeyCode::Char('a') => self.select_stale(),
            KeyCode::Char('s') => {
                self.sort = self.sort.next();
                self.rebuild();
            }
            KeyCode::Char('f') if self.tab == Tab::Artifacts => {
                self.filter = self.filter.next();
                self.rebuild();
            }
            KeyCode::Char('/') => self.mode = Mode::Search,
            KeyCode::Char('d') => self.request_delete(DeleteMode::Trash),
            KeyCode::Char('D') => self.request_delete(DeleteMode::Permanent),
            KeyCode::Char('r') => self.start_scan(),
            KeyCode::Char('o') => self.mode = Mode::Open(Picker::new(&self.root)),
            _ => {}
        }
    }
}

/// Path relative to the scan root, or the full path if outside it.
fn display_rel(root: &Path, path: &Path) -> String {
    match path.strip_prefix(root) {
        Ok(rel) if rel.as_os_str().is_empty() => ".".into(),
        Ok(rel) => rel.display().to_string(),
        Err(_) => path.display().to_string(),
    }
}
