use std::fs::{self, File};
use std::io::Write;
use std::path::Path;
use std::process::Command;
use std::time::{Duration, SystemTime};

use crossterm::event::{KeyCode, KeyEvent};
use oxsweep::core::cleaner::{self, DeleteMode};
use oxsweep::core::detector::{self, Ecosystem};
use oxsweep::core::scanner::{self, ScanOptions, ScanResult};
use oxsweep::core::tree::ROOT;
use oxsweep::tui::app::{App, Settings, Tab};
use tempfile::TempDir;

const HOUR: Duration = Duration::from_secs(3600);
const DAY: Duration = Duration::from_secs(86_400);
const STALE: Duration = Duration::from_secs(30 * 86_400);

/// Total apparent bytes written by `fixture`.
const TOTAL: u64 = 100 + 200 + 1_000_000 + 500_000 // old-rust
    + 50 + 300 + 400_000 + 100_000 // web
    + 80 + 10 + 250_000 // py
    + 2_000_000 // media
    + 10; // notes

fn write(root: &Path, rel: &str, bytes: usize, age: Duration) {
    let path = root.join(rel);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mut f = File::create(&path).unwrap();
    f.write_all(&vec![0u8; bytes]).unwrap();
    f.set_modified(SystemTime::now() - age).unwrap();
}

fn fixture() -> TempDir {
    let dir = tempfile::tempdir().unwrap();
    let r = dir.path();
    // Stale Rust project.
    write(r, "old-rust/Cargo.toml", 100, 60 * DAY);
    write(r, "old-rust/src/main.rs", 200, 60 * DAY);
    write(r, "old-rust/target/debug/app", 1_000_000, 60 * DAY);
    write(r, "old-rust/target/debug/deps/lib.rlib", 500_000, 60 * DAY);
    // Active Node project: old node_modules, but sources edited an hour ago.
    write(r, "web/package.json", 50, HOUR);
    write(r, "web/src/index.js", 300, HOUR);
    write(r, "web/node_modules/left-pad/index.js", 400_000, 90 * DAY);
    write(r, "web/.next/cache/chunk", 100_000, HOUR);
    // Stale Python project.
    write(r, "py/pyproject.toml", 80, 45 * DAY);
    write(r, "py/.venv/pyvenv.cfg", 10, 45 * DAY);
    write(r, "py/.venv/lib/site.py", 250_000, 45 * DAY);
    // A large ordinary file and a decoy `target` without Cargo.toml.
    write(r, "media/video.bin", 2_000_000, 10 * DAY);
    write(r, "notes/target/readme.txt", 10, 60 * DAY);
    dir
}

fn scan(dir: &TempDir) -> ScanResult {
    scanner::scan(dir.path(), ScanOptions::default(), |_| {}).unwrap()
}

fn settings() -> Settings {
    Settings {
        stale_after: STALE,
        include_active: false,
    }
}

#[test]
fn tree_sizes_are_exact() {
    let dir = fixture();
    let res = scan(&dir);
    let tree = &res.tree;
    assert_eq!(tree.node(ROOT).apparent, TOTAL);
    assert_eq!(res.progress.files, 13);

    let video = tree.find(&dir.path().join("media/video.bin")).unwrap();
    assert_eq!(tree.node(video).apparent, 2_000_000);
    let rust = tree.find(&dir.path().join("old-rust")).unwrap();
    assert_eq!(tree.node(rust).apparent, 1_500_300);
    // old-rust: Cargo.toml, src, src/main.rs, target, debug, app, deps, lib.rlib
    assert_eq!(tree.node(rust).items, 8);
}

#[test]
fn hard_links_are_counted_once() {
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), "store/a", 10_000, HOUR);
    fs::create_dir(dir.path().join("project")).unwrap();
    fs::hard_link(dir.path().join("store/a"), dir.path().join("project/a")).unwrap();
    write(dir.path(), "b", 10_000, HOUR);
    let res = scan(&dir);
    assert_eq!(res.progress.files, 3);
    assert_eq!(res.tree.node(ROOT).apparent, 20_000);
}

#[test]
fn detects_artifacts_by_ecosystem() {
    let dir = fixture();
    let res = scan(&dir);
    let mut found: Vec<(String, Ecosystem)> = res
        .artifacts
        .iter()
        .map(|a| (a.kind.clone(), a.ecosystem))
        .collect();
    found.sort_by(|a, b| a.0.cmp(&b.0));
    assert_eq!(
        found,
        vec![
            (".next".to_string(), Ecosystem::Node),
            (".venv".to_string(), Ecosystem::Python),
            ("node_modules".to_string(), Ecosystem::Node),
            ("target".to_string(), Ecosystem::Rust),
        ]
    );
    assert!(
        res.artifacts
            .iter()
            .all(|a| !a.path.starts_with(dir.path().join("notes")))
    );
    // Largest first.
    assert_eq!(res.artifacts[0].kind, "target");
    assert_eq!(res.artifacts[0].apparent, 1_500_000);
}

#[test]
fn active_projects_are_locked_and_stale_ones_selected() {
    let dir = fixture();
    let res = scan(&dir);
    let now = SystemTime::now();

    let modules = res
        .artifacts
        .iter()
        .find(|a| a.kind == "node_modules")
        .unwrap();
    // node_modules files are 90 days old, but the project's sources are fresh.
    assert!(modules.is_active(now));
    assert!(!modules.is_stale(now, STALE));

    let stale = detector::stale_artifacts(&res.artifacts, now, STALE, false);
    let mut kinds: Vec<&str> = stale.iter().map(|a| a.kind.as_str()).collect();
    kinds.sort();
    assert_eq!(kinds, vec![".venv", "target"]);

    // With a zero threshold everything is stale, but active projects stay locked...
    assert_eq!(
        detector::stale_artifacts(&res.artifacts, now, Duration::ZERO, false).len(),
        2
    );
    // ...until --include-active.
    assert_eq!(
        detector::stale_artifacts(&res.artifacts, now, Duration::ZERO, true).len(),
        4
    );

    // In the TUI, Space on a locked row does not select it and `a` skips it.
    let mut app = App::with_result(res, settings());
    let locked = app.rows.iter().position(|r| r.locked).unwrap();
    for _ in 0..locked {
        app.handle_key(KeyEvent::from(KeyCode::Char('j')));
    }
    app.handle_key(KeyEvent::from(KeyCode::Char(' ')));
    assert!(app.selected[Tab::Artifacts.index()].is_empty());
    app.handle_key(KeyEvent::from(KeyCode::Char('a')));
    assert_eq!(app.selected[Tab::Artifacts.index()].len(), 2);
}

#[test]
fn explorer_drills_down_and_back() {
    let dir = fixture();
    let mut app = App::with_result(scan(&dir), settings());
    app.handle_key(KeyEvent::from(KeyCode::Char('3')));
    assert_eq!(app.tab, Tab::Explorer);
    // Sorted by size: media (2 MB) first, then old-rust (1.5 MB).
    assert_eq!(app.rows[0].label, "media/");
    assert_eq!(app.rows[1].label, "old-rust/");

    app.handle_key(KeyEvent::from(KeyCode::Char('j')));
    app.handle_key(KeyEvent::from(KeyCode::Enter));
    assert_eq!(app.cwd_path(), dir.path().join("old-rust"));
    assert_eq!(app.rows[0].label, "target/");

    app.handle_key(KeyEvent::from(KeyCode::Backspace));
    assert_eq!(app.cwd_path(), dir.path());
    assert_eq!(app.current_row().unwrap().label, "old-rust/");

    // Search narrows the current view.
    app.handle_key(KeyEvent::from(KeyCode::Char('/')));
    for c in "py".chars() {
        app.handle_key(KeyEvent::from(KeyCode::Char(c)));
    }
    app.handle_key(KeyEvent::from(KeyCode::Enter));
    assert_eq!(app.rows.len(), 1);
    assert_eq!(app.rows[0].label, "py/");
}

#[test]
fn dry_run_json_reports_without_deleting() {
    let dir = fixture();
    let out = Command::new(env!("CARGO_BIN_EXE_oxsweep"))
        .args(["--dry-run", "--json", "--older-than", "30d"])
        .arg(dir.path())
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let json: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(json["dry_run"], true);
    assert_eq!(json["artifacts"].as_array().unwrap().len(), 4);
    let selected: Vec<&str> = json["artifacts"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|a| a["selected"] == true)
        .map(|a| a["kind"].as_str().unwrap())
        .collect();
    assert_eq!(selected.len(), 2);
    assert!(selected.contains(&"target") && selected.contains(&".venv"));
    assert!(dir.path().join("old-rust/target").exists());
    assert!(dir.path().join("py/.venv").exists());
}

#[test]
fn permanent_delete_updates_tree_and_disk() {
    let dir = fixture();
    let mut res = scan(&dir);
    let target = dir.path().join("old-rust/target");
    let size = res.tree.node(res.tree.find(&target).unwrap()).disk;

    let report = cleaner::clean(
        &mut res.tree,
        &[(target.clone(), size)],
        DeleteMode::Permanent,
    );
    assert!(report.failed.is_empty(), "{:?}", report.failed);
    assert_eq!(report.removed.len(), 1);
    assert_eq!(report.freed, size);
    assert!(!target.exists());
    assert!(dir.path().join("old-rust/Cargo.toml").exists());
    assert_eq!(res.tree.find(&target), None);
    assert_eq!(res.tree.node(ROOT).apparent, TOTAL - 1_500_000);
}

#[test]
fn headless_clean_removes_only_stale_artifacts() {
    let dir = fixture();
    let out = Command::new(env!("CARGO_BIN_EXE_oxsweep"))
        .args(["--clean", "--permanent", "--older-than", "30d"])
        .arg(dir.path())
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(!dir.path().join("old-rust/target").exists());
    assert!(!dir.path().join("py/.venv").exists());
    // Active project untouched.
    assert!(dir.path().join("web/node_modules").exists());
    assert!(dir.path().join("web/.next").exists());
    assert!(dir.path().join("media/video.bin").exists());
}

#[test]
fn ui_renders_every_tab_and_modal() {
    use ratatui::{Terminal, backend::TestBackend};
    let dir = fixture();
    let mut app = App::with_result(scan(&dir), settings());
    let mut term = Terminal::new(TestBackend::new(120, 30)).unwrap();
    for key in ['1', '2', '3'] {
        app.handle_key(KeyEvent::from(KeyCode::Char(key)));
        term.draw(|f| oxsweep::tui::ui::draw(f, &mut app)).unwrap();
    }
    app.handle_key(KeyEvent::from(KeyCode::Char('D')));
    term.draw(|f| oxsweep::tui::ui::draw(f, &mut app)).unwrap();
    let screen: String = term
        .backend()
        .buffer()
        .content()
        .iter()
        .map(|c| c.symbol())
        .collect();
    assert!(screen.contains("Delete permanently"));
    assert!(screen.contains("[3: Disk Explorer"));
    app.handle_key(KeyEvent::from(KeyCode::Char('n')));
    assert!(dir.path().join("media").exists());
}

#[test]
fn delete_runs_in_background_with_a_loading_modal() {
    use ratatui::{Terminal, backend::TestBackend};
    let dir = fixture();
    let target = dir.path().join("old-rust/target");
    let mut app = App::with_result(scan(&dir), settings());
    app.handle_key(KeyEvent::from(KeyCode::Char('D')));
    app.handle_key(KeyEvent::from(KeyCode::Char('y')));
    assert!(app.is_deleting());

    let mut term = Terminal::new(TestBackend::new(120, 30)).unwrap();
    term.draw(|f| oxsweep::tui::ui::draw(f, &mut app)).unwrap();
    let screen: String = term
        .backend()
        .buffer()
        .content()
        .iter()
        .map(|c| c.symbol())
        .collect();
    assert!(screen.contains("Deleting"));

    // Keys that would quit or rescan are ignored until the delete finishes.
    app.handle_key(KeyEvent::from(KeyCode::Char('q')));
    app.handle_key(KeyEvent::from(KeyCode::Char('r')));
    assert!(!app.should_quit && !app.is_scanning());

    let deadline = SystemTime::now() + Duration::from_secs(30);
    while app.is_deleting() {
        assert!(SystemTime::now() < deadline, "delete never finished");
        std::thread::sleep(Duration::from_millis(5));
        app.poll_clean();
    }
    assert!(!target.exists());
    assert_eq!(app.rows.len(), 3);
    assert!(
        app.status
            .as_deref()
            .unwrap()
            .starts_with("Deleted permanently: 1 ")
    );
}

#[test]
fn confirm_keys_stay_visible_with_long_paths_and_short_screens() {
    use ratatui::{Terminal, backend::TestBackend};
    let dir = tempfile::tempdir().unwrap();
    for i in 0..8 {
        let project =
            format!("a-rather-long-project-directory-name-number-{i}/frontend-application");
        write(dir.path(), &format!("{project}/package.json"), 10, 60 * DAY);
        write(
            dir.path(),
            &format!("{project}/node_modules/x.js"),
            100,
            60 * DAY,
        );
    }
    let mut app = App::with_result(scan(&dir), settings());
    app.handle_key(KeyEvent::from(KeyCode::Char('a')));
    app.handle_key(KeyEvent::from(KeyCode::Char('d')));
    for (width, height) in [(120, 30), (80, 14)] {
        let mut term = Terminal::new(TestBackend::new(width, height)).unwrap();
        term.draw(|f| oxsweep::tui::ui::draw(f, &mut app)).unwrap();
        let screen: String = term
            .backend()
            .buffer()
            .content()
            .iter()
            .map(|c| c.symbol())
            .collect();
        assert!(screen.contains("y confirm    n cancel"), "{width}x{height}");
        assert!(screen.contains("node_modules"), "{width}x{height}");
    }
}

#[test]
fn open_folder_picker_navigates_and_rescans() {
    let dir = fixture();
    let start = dir.path().join("old-rust");
    let res = scanner::scan(&start, ScanOptions::default(), |_| {}).unwrap();
    let mut app = App::with_result(res, settings());
    let press = |app: &mut App, code| app.handle_key(KeyEvent::from(code));
    let wait = |app: &mut App| {
        let deadline = SystemTime::now() + Duration::from_secs(30);
        while app.is_scanning() {
            assert!(SystemTime::now() < deadline, "scan never finished");
            std::thread::sleep(Duration::from_millis(5));
            app.poll_scan();
        }
    };

    // Up to the parent, highlight "py" (after media, notes, old-rust) and scan it.
    press(&mut app, KeyCode::Char('o'));
    press(&mut app, KeyCode::Left);
    for _ in 0..4 {
        press(&mut app, KeyCode::Down);
    }
    press(&mut app, KeyCode::Enter);
    assert_eq!(app.root, dir.path().join("py"));
    wait(&mut app);
    assert_eq!(app.rows.len(), 1);
    assert_eq!(app.rows[0].label, ".venv");

    // Typing filters the list; Right enters the match; Enter scans it.
    press(&mut app, KeyCode::Char('o'));
    press(&mut app, KeyCode::Left);
    for c in "WE".chars() {
        press(&mut app, KeyCode::Char(c));
    }
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Right);
    press(&mut app, KeyCode::Enter);
    assert_eq!(app.root, dir.path().join("web"));
    wait(&mut app);

    // A path that is not a folder keeps the picker open and changes nothing.
    press(&mut app, KeyCode::Char('o'));
    for c in "nope".chars() {
        press(&mut app, KeyCode::Char(c));
    }
    press(&mut app, KeyCode::Enter);
    assert!(!app.is_scanning());
    assert_eq!(app.root, dir.path().join("web"));
    {
        use ratatui::{Terminal, backend::TestBackend};
        let mut term = Terminal::new(TestBackend::new(80, 14)).unwrap();
        term.draw(|f| oxsweep::tui::ui::draw(f, &mut app)).unwrap();
        let screen: String = term
            .backend()
            .buffer()
            .content()
            .iter()
            .map(|c| c.symbol())
            .collect();
        assert!(screen.contains("Open folder"));
        assert!(screen.contains("Not a folder"));
        assert!(screen.contains("esc cancel"));
    }
    // Esc closes it; "q" then quits as usual.
    press(&mut app, KeyCode::Esc);
    press(&mut app, KeyCode::Char('q'));
    assert!(app.should_quit);
}
