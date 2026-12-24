//! Deletion engine: OS Trash by default, permanent removal on request.

use std::fs;
use std::path::{Path, PathBuf};

use serde::Serialize;
use thiserror::Error;

use super::tree::DirectoryTree;
use super::{format_count, format_size};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum DeleteMode {
    /// Move to the OS Trash / Recycle Bin (reversible).
    Trash,
    /// `remove_dir_all` / `remove_file` (irreversible).
    Permanent,
}

#[derive(Debug, Error)]
pub enum CleanError {
    #[error("refusing to delete protected path {0}")]
    Protected(PathBuf),
    #[error("move to trash failed: {0}")]
    Trash(#[from] trash::Error),
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

#[derive(Debug, Default, Serialize)]
pub struct CleanReport {
    /// Removed paths with the on-disk bytes each freed.
    pub removed: Vec<(PathBuf, u64)>,
    pub freed: u64,
    pub failed: Vec<(PathBuf, String)>,
}

impl CleanReport {
    /// One-line result for the TUI status bar and the CLI.
    pub fn summary(&self, mode: DeleteMode) -> String {
        let count = format_count(self.removed.len() as u64);
        let size = format_size(self.freed);
        match mode {
            DeleteMode::Trash => {
                format!("Moved to Trash: {count} items, {size}. Empty the Trash to free the space.")
            }
            DeleteMode::Permanent => format!("Deleted permanently: {count} items, {size} freed."),
        }
    }
}

/// True for the home directory and every folder that contains it.
fn contains_home(path: &Path, home: &Path) -> bool {
    // Resolved paths catch other spellings, such as `c:\users` on Windows. A
    // link is only compared by name, because deleting it keeps its target.
    let real = |p: &Path| fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    home.starts_with(path) || (!path.is_symlink() && real(home).starts_with(real(path)))
}

/// Deletes one path. Filesystem roots, the home directory and the folders that
/// contain it are refused.
pub fn delete_path(path: &Path, mode: DeleteMode) -> Result<(), CleanError> {
    if path.parent().is_none() || dirs::home_dir().is_some_and(|h| contains_home(path, &h)) {
        return Err(CleanError::Protected(path.to_path_buf()));
    }
    match mode {
        DeleteMode::Trash => trash::delete(path)?,
        DeleteMode::Permanent => {
            if fs::symlink_metadata(path)?.is_dir() {
                fs::remove_dir_all(path)?;
            } else {
                fs::remove_file(path)?;
            }
        }
    }
    Ok(())
}

/// Deletes `targets` (path, expected size) and detaches them from `tree`, so
/// all totals are correct immediately.
pub fn clean(
    tree: &mut DirectoryTree,
    targets: &[(PathBuf, u64)],
    mode: DeleteMode,
) -> CleanReport {
    let mut report = delete_all(targets, mode, |_, _| {});
    detach(tree, &mut report);
    report
}

/// Deletes `targets` on disk, reporting each path and its index before it
/// starts. Paths nested inside another target are skipped because their parent
/// already covers them. Needs no tree, so it can run on a background thread;
/// follow it with [`detach`].
pub fn delete_all(
    targets: &[(PathBuf, u64)],
    mode: DeleteMode,
    mut on_start: impl FnMut(usize, &Path),
) -> CleanReport {
    let mut sorted: Vec<&(PathBuf, u64)> = targets.iter().collect();
    sorted.sort_by(|a, b| a.0.cmp(&b.0));
    let mut report = CleanReport::default();
    let mut last: Option<&Path> = None;
    for (index, (path, size)) in sorted.into_iter().enumerate() {
        if last.is_some_and(|l| path.starts_with(l)) {
            continue;
        }
        on_start(index, path);
        match delete_path(path, mode) {
            Ok(()) => {
                report.freed += size;
                report.removed.push((path.clone(), *size));
                last = Some(path);
            }
            Err(e) => report.failed.push((path.clone(), e.to_string())),
        }
    }
    report
}

/// Removes the deleted paths from `tree` and replaces the expected sizes in
/// `report` with the ones the tree measured.
pub fn detach(tree: &mut DirectoryTree, report: &mut CleanReport) {
    report.freed = 0;
    for (path, freed) in &mut report.removed {
        if let Some(measured) = tree.find(path).and_then(|id| tree.remove(id)) {
            *freed = measured;
        }
        report.freed += *freed;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn home_and_its_parents_are_protected() {
        let dir = tempfile::tempdir().unwrap();
        let users = dir.path().join("Users");
        let home = users.join("me");
        fs::create_dir_all(home.join("code")).unwrap();
        fs::create_dir_all(users.join("me2")).unwrap();

        assert!(contains_home(&home, &home));
        assert!(contains_home(&users, &home));
        assert!(contains_home(&home.join("code").join(".."), &home));
        #[cfg(windows)]
        assert!(contains_home(&dir.path().join("USERS"), &home));

        assert!(!contains_home(&home.join("code"), &home));
        assert!(!contains_home(&users.join("me2"), &home));
    }

    #[test]
    fn summary_only_claims_freed_space_for_permanent_deletes() {
        let report = CleanReport {
            removed: vec![(PathBuf::from("a"), 1024)],
            freed: 1024,
            failed: Vec::new(),
        };
        let trash = report.summary(DeleteMode::Trash);
        assert!(trash.contains("Empty the Trash") && !trash.contains("freed"));
        assert!(report.summary(DeleteMode::Permanent).ends_with("freed."));
    }
}
