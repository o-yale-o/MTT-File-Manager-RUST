use crate::app::folder_size_notice::FolderSizeNoticeEvent;
use crate::app::global_search_state::{GlobalSearchInteractionTarget, GlobalSearchTagFilter};
use crate::app::initial_indexing_notice::InitialIndexingNoticeEvent;
use crate::app::state::ImageViewerApp;
use crate::infrastructure::app_state_db::PreferenceWriteOutcome;
use crate::workers::global_search_worker::GlobalSearchRequest;
use mtt_search_protocol::VolumeStatus;

mod file_operations;

const DEFAULT_GLOBAL_SEARCH_PAGE_LIMIT: u32 = 500;
const INITIAL_INDEXING_NOTIFICATION_KEY: &str = "initial_indexing";
const INITIAL_INDEXING_COMPLETED_GENERATION_KEY: &str = "initial_indexing_completed_generation";
const FOLDER_SIZE_NOTIFICATION_KEY: &str = "folder_sizes_preparing";

impl ImageViewerApp {
    pub(crate) fn request_global_search_refresh(&mut self) {
        if !self.global_search.active || self.global_search.query.is_empty() {
            return;
        }
        self.global_search.pending_query_dispatch_at =
            Some(std::time::Instant::now() + std::time::Duration::from_millis(500));
        self.ui_ctx
            .request_repaint_after(std::time::Duration::from_millis(500));
    }

    pub(crate) fn open_global_search(&mut self) {
        self.context_menu.close();
        self.global_search.active = true;
        self.global_search.opened_at = std::time::Instant::now();
        self.global_search.focus_request = true;
        self.global_search.interaction_target = GlobalSearchInteractionTarget::SearchInput;
        self.global_search.rename_state = None;
        self.global_search.suspended_for_drag = false;
        self.global_search.shell_refresh_request_id = None;
        self.global_search.query.clear();
        self.global_search.clear_transient_results();
        self.global_search.clear_transient_caches();
        self.global_search.loading = false;
        self.global_search.pending_query_dispatch_at = None;
        self.global_search.in_flight_query = None;
        self.global_search.in_flight_started_at = None;
        self.global_search.last_status_received_at = std::time::Instant::now();
        self.global_search.last_progress_advance_at = std::time::Instant::now();
        self.global_search.requested_offset = 0;
        self.global_search.requested_limit = DEFAULT_GLOBAL_SEARCH_PAGE_LIMIT;
        self.global_search.scroll_offset_y = 0.0;
        self.global_search.last_scroll_offset_y = 0.0;
        self.global_search.session_total_indexed = 0;
        self.global_search.category = crate::app::global_search_state::GlobalSearchCategory::All;
        self.global_search.drive_filter = None;
        self.global_search.sort_mode =
            crate::app::global_search_state::GlobalSearchSortMode::Relevance;
        self.global_search.sort_descending = false;
        self.global_search.min_size_mb = None;
        self.global_search.max_size_mb = None;
        self.global_search.created_after = None;
        self.global_search.created_before = None;
        self.global_search.created_after_text.clear();
        self.global_search.created_before_text.clear();
        self.global_search.tag_filter = GlobalSearchTagFilter::All;

        self.sync_global_search_status_tracking();
        self.request_global_search_status_refresh();
    }

    pub(crate) fn close_global_search(&mut self) {
        if self.context_menu.origin
            == crate::application::context_menu::ContextMenuOrigin::GlobalSearch
        {
            self.context_menu.close();
        }
        self.global_search.active = false;
        self.global_search.release_transient_results();
        self.global_search.clear_transient_caches();
        self.global_search.focus_request = false;
        self.global_search.rename_state = None;
        self.global_search.suspended_for_drag = false;
        self.global_search.shell_refresh_request_id = None;
        self.global_search.loading = false;
        self.global_search.pending_query_dispatch_at = None;
        self.global_search.in_flight_query = None;
        self.global_search.in_flight_started_at = None;
        self.global_search.requested_offset = 0;
        self.global_search.requested_limit = DEFAULT_GLOBAL_SEARCH_PAGE_LIMIT;
        self.global_search.scroll_offset_y = 0.0;
        self.global_search.last_scroll_offset_y = 0.0;
        self.global_search.session_total_indexed = 0;
        self.global_search.tag_filter = GlobalSearchTagFilter::All;

        self.sync_global_search_status_tracking();
    }

    pub(crate) fn toggle_global_search(&mut self) {
        if self.global_search.active {
            self.close_global_search();
        } else {
            self.open_global_search();
        }
    }

    /// Does NOT publish a toast yet: before the first status response we do
    /// not know whether the service is indexing or simply not running, and a
    /// premature "indexing" toast would mislead. The toast appears on the
    /// first real progress event, or as a warning after the offline grace.
    pub(crate) fn start_initial_indexing_notice(&mut self) {
        if !self.initial_indexing_notice.is_tracking() && !self.folder_size_notice.is_tracking() {
            return;
        }

        // Bootstrap the status-poll loop (see the note in
        // update_initial_indexing_notice): frames are what drive the checks.
        self.ui_ctx
            .request_repaint_after(std::time::Duration::from_secs(1));
        self.sync_global_search_status_tracking();
        self.request_global_search_status_refresh();
    }

    pub(crate) fn update_initial_indexing_notice(&mut self) {
        // A toast that claims "indexing" while the service is not running at
        // all is misleading; after a grace period (service start / first
        // status poll) switch to a warning with an install action.
        //
        // Gate on the combined notice state (same as start): on portable
        // machines there is no installer generation, so the initial-indexing
        // notice itself never tracks — the folder-size notice does.
        let notice_active = self.initial_indexing_notice.is_tracking()
            || self.folder_size_notice.is_tracking();
        log::debug!(
            "[INITIAL-INDEXING] update: initial_tracking={} folder_size_tracking={} available={} missing_since={:?} elapsed_since_missing={:?}",
            self.initial_indexing_notice.is_tracking(),
            self.folder_size_notice.is_tracking(),
            self.global_search.available,
            self.global_search.service_missing_since,
            self.global_search
                .service_missing_since
                .map(|since| since.elapsed())
        );
        if notice_active
            && self.global_search.available
            && self.global_search.service_missing_warning_active
        {
            // The service came back (or answered for the first time): drop the
            // stale "not running" warning; real progress will re-notify.
            self.global_search.service_missing_warning_active = false;
            self.notifications
                .dismiss_keyed(INITIAL_INDEXING_NOTIFICATION_KEY);
        }
        if notice_active
            && let Some(missing_since) = self.global_search.service_missing_since
            && missing_since.elapsed() >= SERVICE_MISSING_GRACE
        {
            self.notifications.persistent_warning_with_action(
                INITIAL_INDEXING_NOTIFICATION_KEY,
                rust_i18n::t!("notifications.initial_indexing_service_missing").to_string(),
                crate::application::notification::ToastAction::InstallSearchService,
            );
            self.global_search.service_missing_warning_active = true;
            // Keep polling while the warning is up so recovery is noticed.
            self.ui_ctx
                .request_repaint_after(std::time::Duration::from_secs(2));
            return;
        }

        let event = self.initial_indexing_notice.observe_status(
            self.global_search.available,
            self.global_search.total_indexed,
            &self.global_search.status_volumes,
        );

        match event {
            InitialIndexingNoticeEvent::None => {}
            InitialIndexingNoticeEvent::ProgressChanged => {
                let message = if self.global_search.total_indexed == 0 {
                    rust_i18n::t!("notifications.initial_indexing_preparing").to_string()
                } else {
                    format!(
                        "{}{}",
                        rust_i18n::t!(
                            "notifications.initial_indexing_progress",
                            count = self.global_search.total_indexed
                        ),
                        volume_progress_suffix(&self.global_search.status_volumes)
                    )
                };
                self.notifications
                    .animated_info(INITIAL_INDEXING_NOTIFICATION_KEY, message);
            }
            InitialIndexingNoticeEvent::FolderSizesPreparing(percent) => {
                self.notifications.animated_info(
                    INITIAL_INDEXING_NOTIFICATION_KEY,
                    folder_sizes_preparing_message(percent),
                );
            }
            InitialIndexingNoticeEvent::Completed => {
                self.notifications.success_replacing(
                    INITIAL_INDEXING_NOTIFICATION_KEY,
                    rust_i18n::t!("notifications.initial_indexing_completed").to_string(),
                );
                self.sync_global_search_status_tracking();
            }
            InitialIndexingNoticeEvent::CacheReused => {
                self.sync_global_search_status_tracking();
            }
        }

        self.persist_initial_indexing_completion();

        // While the notice is visible the UI would otherwise go fully idle
        // (the progress dots only move on real updates by design), which
        // would also stall the 5s availability polling that feeds this very
        // notice. Keep a low-frequency repaint running until it completes.
        if self.initial_indexing_notice.is_tracking() || self.folder_size_notice.is_tracking() {
            self.ui_ctx
                .request_repaint_after(std::time::Duration::from_secs(1));
        }
    }

    pub(crate) fn update_folder_size_notice(&mut self) {
        if !self.folder_size_notice.is_tracking() {
            return;
        }
        if self.initial_indexing_notice.owns_folder_size_progress() {
            if self.folder_size_notice.stop() {
                self.notifications
                    .dismiss_keyed(FOLDER_SIZE_NOTIFICATION_KEY);
            }
            self.sync_global_search_status_tracking();
            return;
        }
        let event = self.folder_size_notice.observe_status(
            self.global_search.available,
            &self.global_search.status_volumes,
            std::time::Instant::now(),
        );
        match event {
            FolderSizeNoticeEvent::None => {}
            FolderSizeNoticeEvent::Progress(percent) => {
                self.notifications.persistent_info(
                    FOLDER_SIZE_NOTIFICATION_KEY,
                    folder_sizes_preparing_message(percent),
                );
            }
            FolderSizeNoticeEvent::Ready { shown } => {
                if shown {
                    self.notifications.success_replacing(
                        FOLDER_SIZE_NOTIFICATION_KEY,
                        rust_i18n::t!("notifications.folder_sizes_ready").to_string(),
                    );
                }
                self.sync_global_search_status_tracking();
            }
        }
    }

    pub(crate) fn persist_initial_indexing_completion(&mut self) {
        let Some(generation) = self
            .initial_indexing_notice
            .completion_generation()
            .map(str::to_owned)
        else {
            return;
        };

        match self
            .app_state_db
            .try_set_preference(INITIAL_INDEXING_COMPLETED_GENERATION_KEY, &generation)
        {
            PreferenceWriteOutcome::Persisted => self
                .initial_indexing_notice
                .mark_completion_persistence_finished(),
            PreferenceWriteOutcome::Busy => {
                self.ui_ctx
                    .request_repaint_after(std::time::Duration::from_millis(100));
            }
            PreferenceWriteOutcome::Failed(error) => {
                log::warn!("[INITIAL-INDEXING] Failed to persist completion: {error}");
                self.initial_indexing_notice
                    .mark_completion_persistence_finished();
            }
        }
    }

    fn sync_global_search_status_tracking(&self) {
        let active = self.global_search.active
            || self.initial_indexing_notice.is_tracking()
            || self.folder_size_notice.is_tracking();
        if let Err(error) = self
            .global_search
            .sender
            .send(GlobalSearchRequest::SetStatusTracking { active })
        {
            log::error!("[GLOBAL-SEARCH] Failed to update status tracking: {error}");
        }
    }

    fn request_global_search_status_refresh(&self) {
        if let Err(error) = self
            .global_search
            .sender
            .send(GlobalSearchRequest::CheckStatus)
        {
            log::error!("[GLOBAL-SEARCH] Failed to queue status check: {error}");
        }
    }
}

fn folder_sizes_preparing_message(percent: Option<u8>) -> String {
    match percent {
        Some(percent) => rust_i18n::t!(
            "notifications.folder_sizes_preparing_progress",
            percent = percent
        )
        .to_string(),
        None => rust_i18n::t!("notifications.folder_sizes_preparing").to_string(),
    }
}

/// Grace period before an unavailable service is reported as "not running"
/// instead of "indexing": a freshly launched service may take a moment to
/// open its named pipe, and a brand-new install always starts unavailable.
const SERVICE_MISSING_GRACE: std::time::Duration = std::time::Duration::from_secs(10);

/// Live per-volume scan progress for the indexing toast, e.g. `（C 45%，E 12%）`.
/// Volumes without phase numbers are skipped; an empty summary keeps the
/// message unchanged. The dots advance only when this toast is re-published
/// with new numbers, so a stalled job shows static dots.
fn volume_progress_suffix(volumes: &[VolumeStatus]) -> String {
    let parts: Vec<String> = volumes
        .iter()
        .filter(|volume| volume.state == "scanning")
        .filter_map(|volume| {
            let progress = volume.phase_progress?;
            let total = volume.phase_total?;
            (total > 0).then(|| {
                format!(
                    "{}盘 {}%",
                    volume.drive_letter,
                    (progress * 100 / total).min(100)
                )
            })
        })
        .collect();
    (!parts.is_empty())
        .then(|| format!("（{}）", parts.join("，")))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::volume_progress_suffix;
    use mtt_search_protocol::VolumeStatus;

    fn scanning_volume(letter: char, progress: Option<u64>, total: Option<u64>) -> VolumeStatus {
        VolumeStatus {
            drive_letter: letter,
            state: "scanning".to_string(),
            files_indexed: 1,
            phase: "scanning_mft".to_string(),
            phase_progress: progress,
            phase_total: total,
            sizes_loading: false,
            access_scope_progress: None,
        }
    }

    #[test]
    fn suffix_lists_scanning_volumes_with_percent() {
        let volumes = [
            scanning_volume('C', Some(45), Some(100)),
            scanning_volume('E', Some(7), Some(10)),
        ];
        assert_eq!(volume_progress_suffix(&volumes), "（C盘 45%，E盘 70%）");
    }

    #[test]
    fn suffix_is_empty_without_phase_numbers_or_ready_volumes() {
        assert_eq!(volume_progress_suffix(&[]), "");
        assert_eq!(
            volume_progress_suffix(&[scanning_volume('C', None, None)]),
            ""
        );
        let mut ready = scanning_volume('C', Some(1), Some(2));
        ready.state = "ready".to_string();
        assert_eq!(volume_progress_suffix(&[ready]), "");
    }
}
