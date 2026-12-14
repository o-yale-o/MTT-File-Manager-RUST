//! Executable version-resource ("详细信息") on-demand loading.
//!
//! Mirrors the file-hash worker pattern: the UI triggers a request and reads
//! a single keyed result; the version-resource parse runs in a dedicated
//! background worker. The result is keyed by (path, mtime, size), so a file
//! replaced on disk is never served from the stale entry — the key mismatch
//! forces a fresh read (same freshness rule as the preview cache).

use std::path::{Path, PathBuf};

use crate::domain::file_entry::FileEntry;
use crate::infrastructure::windows::file_version::VersionRows;

pub type FileVersionRequest = (PathBuf, u64, u64);
/// `(path, mtime, size, rows)`; an empty `rows` means the file carries no
/// version resource at all.
pub type FileVersionResponse = (PathBuf, u64, u64, VersionRows);
pub type SelectedFileVersion = (PathBuf, u64, u64, VersionRows);

/// The details section is only meaningful for real, on-disk files that are
/// not part of any virtual view — the exact same guard as the SHA-256 row.
pub fn can_show_file_version_info(file: &FileEntry) -> bool {
    crate::app::file_hash::can_hash_file(file)
}

/// Key triple of the currently selected file (same values the worker echoes
/// back, so a mismatch means the file changed on disk).
pub fn file_version_status(file: &FileEntry) -> (u64, u64) {
    let status = crate::app::file_hash::file_hash_status(file);
    (status.modified, status.size)
}

/// Returns the cached rows when they were read for exactly this
/// (path, mtime, size). Any other key — including a file replaced in place —
/// yields `None` so the caller re-reads the resource.
pub fn selected_version_rows<'a>(
    selected: &'a Option<SelectedFileVersion>,
    path: &Path,
    status: (u64, u64),
) -> Option<&'a VersionRows> {
    selected.as_ref().and_then(
        |(cached_path, cached_modified, cached_size, rows)| {
            if cached_path == path && *cached_modified == status.0 && *cached_size == status.1 {
                Some(rows)
            } else {
                None
            }
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(path: &str) -> FileEntry {
        FileEntry::from_path(std::path::PathBuf::from(path), false)
    }

    #[test]
    fn keyed_rows_match_only_exact_stamp() {
        let rows = vec![("FileVersion".to_string(), "1.0".to_string())];
        let selected = Some((
            std::path::PathBuf::from("C:\\a.exe"),
            100u64,
            200u64,
            rows,
        ));

        assert!(selected_version_rows(&selected, Path::new("C:\\a.exe"), (100, 200)).is_some());
        // Replaced file (different mtime/size) must NOT be served stale rows.
        assert!(selected_version_rows(&selected, Path::new("C:\\a.exe"), (101, 200)).is_none());
        assert!(selected_version_rows(&selected, Path::new("C:\\b.exe"), (100, 200)).is_none());
    }

    #[test]
    fn guard_follows_hash_guard() {
        assert!(can_show_file_version_info(&entry("C:\\x\\tool.exe")));
        let dir = FileEntry::from_path(std::path::PathBuf::from("C:\\x"), true);
        assert!(!can_show_file_version_info(&dir));
    }
}
