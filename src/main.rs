use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, SystemTime};

use anyhow::{Result, bail};
use clap::Parser;
use serde::Serialize;

use oxsweep::core::caches::CacheEntry;
use oxsweep::core::cleaner::{self, CleanReport, DeleteMode};
use oxsweep::core::detector::{self, Artifact};
use oxsweep::core::scanner::{self, ScanOptions};
use oxsweep::core::{format_age, format_count, format_size, format_threshold, parse_duration};
use oxsweep::tui::{self, app::Settings};

/// Parallel TUI disk explorer, build artifact sweeper, and dev cache cleaner.
///
/// Without flags, opens the interactive TUI. --dry-run, --json or --clean run
/// headless for scripts and cron.
#[derive(Debug, Parser)]
#[command(
    name = "oxsweep",
    version,
    after_help = "Examples:\n  oxsweep ~/code\n  oxsweep --dry-run --older-than 30d ~/code\n  oxsweep --dry-run --json --caches ~ > report.json\n  oxsweep --clean --older-than 60d ~/code"
)]
struct Cli {
    /// Directory to scan [default: current directory]
    path: Option<PathBuf>,

    /// List what would be removed and exit without deleting anything
    #[arg(long)]
    dry_run: bool,

    /// Print a JSON report (headless)
    #[arg(long)]
    json: bool,

    /// Remove stale artifacts without the TUI (moves to OS Trash unless --permanent)
    #[arg(long)]
    clean: bool,

    /// With --clean: delete permanently instead of moving to the Trash
    #[arg(long, requires = "clean")]
    permanent: bool,

    /// Age after which an artifact is stale (e.g. 30d, 12h, 2w)
    #[arg(long, value_name = "AGE", default_value = "30d", value_parser = parse_duration)]
    older_than: Duration,

    /// Allow selecting artifacts of projects modified in the last 24 hours
    #[arg(long)]
    include_active: bool,

    /// Do not cross into other mounted filesystems
    #[arg(short = 'x', long)]
    one_file_system: bool,

    /// Headless: also report global dev and AI caches (and remove them with --clean)
    #[arg(long)]
    caches: bool,
}

fn main() -> ExitCode {
    match run(Cli::parse()) {
        Ok(code) => code,
        Err(e) => {
            eprintln!("oxsweep: {e:#}");
            ExitCode::FAILURE
        }
    }
}

fn run(cli: Cli) -> Result<ExitCode> {
    let root = match &cli.path {
        Some(p) => p.clone(),
        None => std::env::current_dir()?,
    };
    if !root.is_dir() {
        bail!("{} is not a directory", root.display());
    }
    let root = std::path::absolute(&root)?;
    let settings = Settings {
        stale_after: cli.older_than,
        include_active: cli.include_active,
    };
    if cli.dry_run || cli.json || cli.clean {
        return headless(&cli, &root, settings);
    }
    let opts = ScanOptions {
        one_file_system: cli.one_file_system,
        include_caches: true,
    };
    tui::run(root, opts, settings)?;
    Ok(ExitCode::SUCCESS)
}

#[derive(Serialize)]
struct ArtifactJson<'a> {
    #[serde(flatten)]
    artifact: &'a Artifact,
    age_secs: Option<u64>,
    active: bool,
    stale: bool,
    selected: bool,
}

#[derive(Serialize)]
struct Report<'a> {
    root: &'a Path,
    files: u64,
    dirs: u64,
    errors: u64,
    disk_bytes: u64,
    scan_ms: u128,
    older_than_secs: u64,
    include_active: bool,
    dry_run: bool,
    artifacts: Vec<ArtifactJson<'a>>,
    caches: &'a [CacheEntry],
    reclaimable_bytes: u64,
    clean: Option<&'a CleanReport>,
}

fn headless(cli: &Cli, root: &Path, settings: Settings) -> Result<ExitCode> {
    let opts = ScanOptions {
        one_file_system: cli.one_file_system,
        include_caches: cli.caches,
    };
    let mut result = scanner::scan(root, opts, |_| {})?;
    let now = SystemTime::now();

    let stale = detector::stale_artifacts(
        &result.artifacts,
        now,
        settings.stale_after,
        settings.include_active,
    );
    let mut targets: Vec<(PathBuf, u64)> = stale.iter().map(|a| (a.path.clone(), a.size)).collect();
    targets.extend(result.caches.iter().map(|c| (c.path.clone(), c.size)));
    let reclaimable: u64 = targets.iter().map(|(_, s)| s).sum();

    let mode = if cli.permanent {
        DeleteMode::Permanent
    } else {
        DeleteMode::Trash
    };
    let report =
        (cli.clean && !cli.dry_run).then(|| cleaner::clean(&mut result.tree, &targets, mode));

    if cli.json {
        let artifacts = result
            .artifacts
            .iter()
            .map(|a| ArtifactJson {
                artifact: a,
                age_secs: a.age(now).map(|d| d.as_secs()),
                active: a.is_active(now),
                stale: a.is_stale(now, settings.stale_after),
                selected: targets.iter().any(|(p, _)| *p == a.path),
            })
            .collect();
        let json = Report {
            root,
            files: result.progress.files,
            dirs: result.progress.dirs,
            errors: result.progress.errors,
            disk_bytes: result.tree.node(0).disk,
            scan_ms: result.elapsed.as_millis(),
            older_than_secs: settings.stale_after.as_secs(),
            include_active: settings.include_active,
            dry_run: report.is_none(),
            artifacts,
            caches: &result.caches,
            reclaimable_bytes: reclaimable,
            clean: report.as_ref(),
        };
        println!("{}", serde_json::to_string_pretty(&json)?);
    } else {
        println!("oxsweep  {}", root.display());
        println!(
            "scanned {} files, {} dirs, {} in {:.2}s",
            format_count(result.progress.files),
            format_count(result.progress.dirs),
            format_size(result.tree.node(0).disk),
            result.elapsed.as_secs_f64()
        );
        println!();
        if targets.is_empty() {
            println!(
                "No artifacts older than {} found.",
                format_threshold(settings.stale_after)
            );
        } else {
            println!("{:>10}  {:>9}  {:<9}  PATH", "SIZE", "AGE", "KIND");
            for a in &stale {
                println!(
                    "{:>10}  {:>9}  {:<9}  {}",
                    format_size(a.size),
                    format_age(a.age(now)),
                    a.ecosystem.label(),
                    a.path.display()
                );
            }
            for c in &result.caches {
                println!(
                    "{:>10}  {:>9}  {:<9}  {}",
                    format_size(c.size),
                    "-",
                    "cache",
                    c.path.display()
                );
            }
            println!();
            println!(
                "{} items, {} reclaimable (older than {}{})",
                targets.len(),
                format_size(reclaimable),
                format_threshold(settings.stale_after),
                if settings.include_active {
                    ", including active projects"
                } else {
                    ""
                }
            );
        }
        match &report {
            Some(r) => {
                println!("{}", r.summary(mode));
                for (path, err) in &r.failed {
                    eprintln!("failed: {}: {err}", path.display());
                }
            }
            None if !targets.is_empty() => {
                println!(
                    "Dry run: nothing deleted. Re-run with --clean to move these to the Trash."
                );
            }
            None => {}
        }
    }

    let failed = report.as_ref().is_some_and(|r| !r.failed.is_empty());
    Ok(if failed {
        ExitCode::from(2)
    } else {
        ExitCode::SUCCESS
    })
}
