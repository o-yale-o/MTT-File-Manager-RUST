//! Content-change sentinel for preview caches.
//!
//! Defect background (排料引擎诊断图): every preview used to key its egui
//! temp cache by file PATH only, so a same-named file that was overwritten
//! in place (same directory, same name, new content — e.g. `page_all_4global.svg`
//! regenerated per engine run) kept showing the STALE render until the app
//! restarted. Copying the file to a fresh name worked, which proved the cache
//! was the culprit.
//!
//! Fix: every content-derived preview cache appends `(mtime, size)` to its
//! egui cache id via [`stamped_id`]. Content change ⇒ different id ⇒ cache
//! miss ⇒ reload; the stale entry is dropped by egui's temp-data GC. In-flight
//! render jobs abandoned this way are harmless: `PanelJob` orphans the worker
//! thread by design (see `async_job.rs::abandon`).
//!
//! Precedent: `text_kind.rs` already validated the same `(path, mtime, size)`
//! invalidation for its text-sniff cache; this module generalizes it.
//! mtime is taken at NANOSECOND precision (NTFS stores 100 ns ticks) so a
//! same-size overwrite within the same second is still detected — a `secs`
//! stamp would miss it.

use std::path::Path as StdPath;

use eframe::egui;

/// `(mtime ns, size bytes)` of `path`; `None` when the file cannot be stat'ed
/// (missing / locked). Callers keep their current cache entry in that case
/// instead of re-rendering every frame.
pub(crate) fn file_stamp(path: &StdPath) -> Option<(u64, u64)> {
    let meta = std::fs::metadata(path).ok()?;
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);
    Some((mtime, meta.len()))
}

/// Cache id for a per-file preview cache that must refresh when the file's
/// content changes: `base + path + (mtime, size)`. When the file cannot be
/// stat'ed the id degrades to `base + path` (the historical behavior).
pub(crate) fn stamped_id(base: &'static str, path: &StdPath) -> egui::Id {
    let mut id = egui::Id::new(base).with(path.as_os_str());
    if let Some((mtime, size)) = file_stamp(path) {
        id = id.with(mtime).with(size);
    }
    id
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Same path, changed content ⇒ different stamp ⇒ different cache id.
    /// Regression for the stale-SVG defect (排料引擎同名覆盖写诊断图).
    #[test]
    fn stamp_changes_when_content_is_overwritten() {
        let dir = std::env::temp_dir().join(format!(
            "mtt-file-stamp-{}-{}.svg",
            line!(),
            std::process::id()
        ));
        std::fs::write(&dir, b"<svg v1/>").unwrap();
        let id1 = stamped_id("test_stamp_cache", &dir);
        // Give the filesystem a distinct mtime tick (NTFS: 100 ns, but the
        // Rust std metadata round-trips through the system clock; sleep a
        // whole millisecond to stay far above any granularity).
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::write(&dir, b"<svg v2 much longer content/>").unwrap();
        let id2 = stamped_id("test_stamp_cache", &dir);
        assert_ne!(id1, id2, "overwritten file must yield a different cache id");
        // A stat failure degrades to the path-only id (no panic, no churn).
        let missing = dir.with_extension("definitely-missing");
        assert_eq!(
            stamped_id("test_stamp_cache", &missing),
            egui::Id::new("test_stamp_cache").with(missing.as_os_str())
        );
        let _ = std::fs::remove_file(&dir);
    }
}
