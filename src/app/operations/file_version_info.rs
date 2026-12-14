//! Version-info ("详细信息") enqueue handling for the selected file.

use crate::app::state::ImageViewerApp;
use std::path::PathBuf;

impl ImageViewerApp {
    /// Requests a background read of the selected file's version resource.
    /// Called from the preview panel whenever the keyed result is missing —
    /// selection change or an on-disk replacement (mtime/size change) both
    /// produce a missing key, so the panel always ends up with fresh data.
    pub fn enqueue_file_version_info(&mut self, path: PathBuf) {
        let Some(file) = self.selected_file.as_ref().filter(|f| {
            f.path == path && crate::app::file_version_info::can_show_file_version_info(f)
        }) else {
            return;
        };

        // Don't open files that are still being written (same policy as the
        // hash worker).
        if crate::infrastructure::windows::file_flags::is_file_unsafe_to_read_fast(&path) {
            return;
        }

        // One in-flight request per path is enough.
        if self.file_version_loading.contains(&path) {
            return;
        }

        let (modified, size) = crate::app::file_version_info::file_version_status(file);
        self.selected_file_version = None;

        if self
            .file_version_req_sender
            .send((path.clone(), modified, size))
            .is_ok()
        {
            self.file_version_loading.insert(path);
        }
    }
}
