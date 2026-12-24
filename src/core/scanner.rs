//! Single-pass parallel scanner.
//!
//! `jwalk` reads directories and fetches metadata on the rayon pool; the
//! consuming thread appends each entry to a [`DirectoryTree`] in walk order
//! (parents before children) and reports progress as it goes. Artifacts and
//! cache sizes are derived from that one tree afterwards, so switching views
//! never rescans.

use std::collections::{HashMap, HashSet};
use std::fs::Metadata;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use anyhow::{Context, Result, bail};
use crossbeam_channel::{Receiver, unbounded};
use jwalk::WalkDirGeneric;

use super::caches::{self, CacheEntry};
use super::detector::{self, Artifact};
use super::tree::{DirectoryTree, NodeId, ROOT};

#[derive(Debug, Clone, Copy, Default)]
pub struct ScanOptions {
    /// Do not cross into other mounted filesystems.
    pub one_file_system: bool,
    /// Also measure global developer and AI caches.
    pub include_caches: bool,
}

#[derive(Debug, Clone, Default)]
pub struct Progress {
    pub files: u64,
    pub dirs: u64,
    /// On-disk bytes seen so far.
    pub bytes: u64,
    pub errors: u64,
}

#[derive(Debug)]
pub struct ScanResult {
    pub tree: DirectoryTree,
    pub artifacts: Vec<Artifact>,
    pub caches: Vec<CacheEntry>,
    pub progress: Progress,
    pub elapsed: Duration,
}

#[derive(Debug)]
pub enum ScanEvent {
    Progress(Progress),
    Done(Box<ScanResult>),
    Failed(String),
}

#[derive(Debug, Default)]
struct EntryMeta {
    len: u64,
    disk: u64,
    mtime: Option<SystemTime>,
    /// (device, inode) for files with several hard links, so they count once.
    link_key: Option<(u64, u64)>,
}

#[cfg(unix)]
impl EntryMeta {
    fn new(m: &Metadata, _path: impl FnOnce() -> PathBuf) -> Self {
        use std::os::unix::fs::MetadataExt;
        Self {
            len: m.len(),
            disk: m.blocks() * 512,
            mtime: m.modified().ok(),
            link_key: (m.nlink() > 1 && !m.is_dir()).then(|| (m.dev(), m.ino())),
        }
    }
}

#[cfg(not(unix))]
impl EntryMeta {
    fn new(m: &Metadata, path: impl FnOnce() -> PathBuf) -> Self {
        Self {
            len: m.len(),
            disk: m.len(),
            mtime: m.modified().ok(),
            link_key: (m.is_file() && m.len() > 0)
                .then(|| link_key(&path()))
                .flatten(),
        }
    }
}

/// Windows directory listings carry no link count, so each file is opened for
/// its attributes only. That reads no data and downloads no cloud files.
#[cfg(windows)]
fn link_key(path: &Path) -> Option<(u64, u64)> {
    use std::os::windows::fs::OpenOptionsExt;
    const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    let file = std::fs::OpenOptions::new()
        .access_mode(0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
        .ok()?;
    let info = winapi_util::file::information(&file).ok()?;
    (info.number_of_links() > 1).then(|| (info.volume_serial_number(), info.file_index()))
}

#[cfg(not(any(unix, windows)))]
fn link_key(_: &Path) -> Option<(u64, u64)> {
    None
}

#[cfg(unix)]
fn device(m: &Metadata) -> u64 {
    std::os::unix::fs::MetadataExt::dev(m)
}

#[cfg(not(unix))]
fn device(_: &Metadata) -> u64 {
    0
}

/// Kernel pseudo-filesystems that are never worth walking.
#[cfg(unix)]
const VIRTUAL_FS: &[&str] = &["/proc", "/sys", "/dev", "/run"];
#[cfg(not(unix))]
const VIRTUAL_FS: &[&str] = &[];

fn skip_descent(path: &Path, m: &Metadata, root_dev: u64, one_fs: bool) -> bool {
    (one_fs && device(m) != root_dev) || VIRTUAL_FS.iter().any(|v| path == Path::new(v))
}

/// Walks `root` into a tree, calling `on_progress` periodically.
pub fn build_tree(
    root: &Path,
    opts: &ScanOptions,
    mut on_progress: impl FnMut(&Progress),
) -> Result<(DirectoryTree, Progress)> {
    let root =
        std::path::absolute(root).with_context(|| format!("cannot resolve {}", root.display()))?;
    let meta =
        std::fs::metadata(&root).with_context(|| format!("cannot read {}", root.display()))?;
    if !meta.is_dir() {
        bail!("{} is not a directory", root.display());
    }
    let root_dev = device(&meta);
    let one_fs = opts.one_file_system;

    let walker = WalkDirGeneric::<((), Option<EntryMeta>)>::new(&root)
        .skip_hidden(false)
        .follow_links(false)
        .sort(false)
        .process_read_dir(move |_depth, _dir, _state, children| {
            for child in children.iter_mut().flatten() {
                if let Ok(m) = child.metadata() {
                    if child.file_type.is_dir() && skip_descent(&child.path(), &m, root_dev, one_fs)
                    {
                        child.read_children_path = None;
                    }
                    child.client_state = Some(EntryMeta::new(&m, || child.path()));
                }
            }
        });

    let mut tree = DirectoryTree::new(&root);
    let mut dirs: HashMap<PathBuf, NodeId> = HashMap::from([(root.clone(), ROOT)]);
    let mut links = HashSet::new();
    let mut progress = Progress::default();
    let mut last_report = Instant::now();

    for entry in walker {
        let Ok(entry) = entry else {
            progress.errors += 1;
            continue;
        };
        if entry.depth == 0 {
            continue;
        }
        if entry.read_children_error.is_some() {
            progress.errors += 1;
        }
        let Some(&parent) = dirs.get(entry.parent_path.as_ref()) else {
            continue;
        };
        let Some(meta) = entry.client_state.as_ref() else {
            progress.errors += 1;
            continue;
        };
        let is_dir = entry.file_type.is_dir();
        let counted = !is_dir && meta.link_key.is_none_or(|k| links.insert(k));
        let (len, disk) = if counted {
            (meta.len, meta.disk)
        } else {
            (0, 0)
        };
        let name = entry.file_name.to_string_lossy().into_owned();
        let id = tree.add(parent, name, is_dir, len, disk, meta.mtime);
        if is_dir {
            progress.dirs += 1;
            dirs.insert(entry.path(), id);
        } else {
            progress.files += 1;
            progress.bytes += disk;
        }
        if last_report.elapsed() >= Duration::from_millis(80) {
            on_progress(&progress);
            last_report = Instant::now();
        }
    }
    on_progress(&progress);
    Ok((tree, progress))
}

/// Measures every known cache that exists, reusing `tree` for caches inside it.
pub fn measure_caches(tree: &DirectoryTree, opts: &ScanOptions) -> Vec<CacheEntry> {
    let mut out: Vec<CacheEntry> = caches::candidates()
        .into_iter()
        .filter_map(|(name, path)| {
            let entry = |t: &DirectoryTree, id: NodeId| {
                let n = t.node(id);
                CacheEntry {
                    name: name.to_string(),
                    path: path.clone(),
                    size: n.disk,
                    apparent: n.apparent,
                    items: n.items,
                    newest: n.newest,
                }
            };
            match tree.find(&path) {
                Some(id) => Some(entry(tree, id)),
                // Sequential on purpose: each walk already saturates the rayon pool.
                None => build_tree(&path, opts, |_| {})
                    .ok()
                    .map(|(t, _)| entry(&t, ROOT)),
            }
        })
        .filter(|c| c.items > 0)
        .collect();
    out.sort_by_key(|c| std::cmp::Reverse(c.size));
    out
}

/// Blocking scan: tree, artifacts and (optionally) caches.
pub fn scan(
    root: &Path,
    opts: ScanOptions,
    on_progress: impl FnMut(&Progress),
) -> Result<ScanResult> {
    let started = Instant::now();
    let (tree, progress) = build_tree(root, &opts, on_progress)?;
    let artifacts = detector::detect(&tree);
    let caches = if opts.include_caches {
        measure_caches(&tree, &opts)
    } else {
        Vec::new()
    };
    Ok(ScanResult {
        tree,
        artifacts,
        caches,
        progress,
        elapsed: started.elapsed(),
    })
}

/// Runs [`scan`] on a background thread, streaming events over a channel.
pub fn spawn_scan(root: PathBuf, opts: ScanOptions) -> Receiver<ScanEvent> {
    let (tx, rx) = unbounded();
    std::thread::spawn(move || {
        let progress_tx = tx.clone();
        let event = match scan(&root, opts, |p| {
            let _ = progress_tx.send(ScanEvent::Progress(p.clone()));
        }) {
            Ok(result) => ScanEvent::Done(Box::new(result)),
            Err(e) => ScanEvent::Failed(format!("{e:#}")),
        };
        let _ = tx.send(event);
    });
    rx
}
