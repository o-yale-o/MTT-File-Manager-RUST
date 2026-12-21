use super::{detail_row, resolve_live_file_size};
use crate::app::folder_size_state::FolderContentSummary;
use crate::domain::file_entry::{FileEntry, is_path_inside_archive};
use crate::ui::preview_panel::actions::PreviewPanelAction;
use eframe::egui;
use rust_i18n::t;

/// Pure text for the aggregate folder size row: combines the folder summary
/// with the loading / failed / suspended flags exactly as the preview panel
/// did before extraction.
fn folder_size_text(
    folder_summary: Option<FolderContentSummary>,
    is_folder_size_loading: bool,
    is_folder_size_failed: bool,
    is_folder_size_suspended: bool,
) -> String {
    if is_folder_size_suspended {
        t!("file_info.size_suspended_deletion").to_string()
    } else if is_folder_size_failed {
        t!("file_info.unavailable").to_string()
    } else if let Some(summary) = folder_summary {
        let formatted = crate::infrastructure::windows::format_size(summary.total_size);
        if is_folder_size_loading || !summary.has_counts() {
            format!("{formatted} ({})", t!("file_info.calculating"))
        } else {
            formatted
        }
    } else {
        t!("file_info.calculating").to_string()
    }
}

/// Pure text for the subfolder / file count rows: "-" while deletion is
/// suspended, "unavailable" after a failure, the count when known, else the
/// calculating placeholder.
fn count_text(
    count: Option<u64>,
    is_folder_size_failed: bool,
    is_folder_size_suspended: bool,
) -> String {
    if is_folder_size_suspended {
        "-".to_string()
    } else if is_folder_size_failed {
        t!("file_info.unavailable").to_string()
    } else {
        count
            .map(|count| count.to_string())
            .unwrap_or_else(|| t!("file_info.calculating").to_string())
    }
}

/// 3. File Metadata (Date/Size): date rows plus folder size / count rows.
#[allow(clippy::too_many_arguments)]
pub(super) fn render_size_rows(
    ui: &mut egui::Ui,
    file: &FileEntry,
    folder_summary: Option<FolderContentSummary>,
    is_folder_size_loading: bool,
    is_folder_size_failed: bool,
    is_folder_size_suspended: bool,
    is_metadata_loading: bool,
    live_file_size_cache: &mut crate::app::live_file_size::LiveFileSizeCache,
    live_file_size_loading: &mut crate::app::live_file_size::ActiveLiveFileSizeRequests,
    live_file_size_req_sender: &std::sync::mpsc::Sender<
        crate::app::live_file_size::LiveFileSizeRequest,
    >,
) -> Option<PreviewPanelAction> {
    let mut action = None;

    let is_recycle_item = file.is_recycle_item();
    // Virtual folders inside archives are not real filesystem directories,
    // so subtree metrics are not meaningful there. Archive files themselves
    // should still show their own file size like any other file.
    let is_virtual_archive_folder =
        file.is_dir && !file.is_archive() && is_path_inside_archive(file.path());
    let show_folder_aggregate_details =
        file.is_dir && !file.is_archive() && !is_virtual_archive_folder;
    let (date_label, date_value) = if is_recycle_item {
        let value = if file.modified > 0 {
            crate::infrastructure::windows::format_date_with_seconds(file.modified)
        } else {
            file.deletion_date()
                .map(crate::infrastructure::windows::format_metadata_date)
                .unwrap_or_else(|| "-".to_string())
        };
        (t!("file_info.date_deleted").to_string(), value)
    } else {
        (
            t!("file_info.date_modified").to_string(),
            crate::infrastructure::windows::format_date_with_seconds(file.modified),
        )
    };
    detail_row(ui, &date_label, |ui| {
        ui.add(egui::Label::new(date_value).wrap());
    });

    if !is_recycle_item {
        if let Some(created) = file.created {
            detail_row(ui, t!("file_info.date_created").as_ref(), |ui| {
                ui.add(
                    egui::Label::new(
                        crate::infrastructure::windows::format_date_with_seconds(created),
                    )
                    .wrap(),
                );
            });
        }
    }

    if !is_virtual_archive_folder {
        let folder_counts_complete = folder_summary
            .map(|summary| summary.has_counts())
            .unwrap_or(false);
        let size_str = if show_folder_aggregate_details {
            folder_size_text(
                folder_summary,
                is_folder_size_loading,
                is_folder_size_failed,
                is_folder_size_suspended,
            )
        } else if is_folder_size_suspended {
            t!("file_info.size_suspended_deletion").to_string()
        } else {
            let live_size = resolve_live_file_size(
                ui,
                file,
                is_metadata_loading,
                live_file_size_cache,
                live_file_size_loading,
                live_file_size_req_sender,
            );
            crate::infrastructure::windows::format_size(live_size)
        };

        detail_row(ui, &t!("file_info.size"), |ui| {
            ui.add(egui::Label::new(size_str).wrap());
        });

        if show_folder_aggregate_details {
            detail_row(ui, &t!("file_info.subfolders"), |ui| {
                ui.add(
                    egui::Label::new(count_text(
                        folder_summary.and_then(|summary| summary.folder_count),
                        is_folder_size_failed,
                        is_folder_size_suspended,
                    ))
                    .wrap(),
                );
            });

            detail_row(ui, &t!("file_info.files"), |ui| {
                ui.add(
                    egui::Label::new(count_text(
                        folder_summary.and_then(|summary| summary.file_count),
                        is_folder_size_failed,
                        is_folder_size_suspended,
                    ))
                    .wrap(),
                );
            });
        }

        if show_folder_aggregate_details
            && (folder_summary.is_none() || !folder_counts_complete)
            && !is_folder_size_loading
            && !is_folder_size_failed
            && !is_folder_size_suspended
        {
            action = Some(PreviewPanelAction::CalculateFolderSize(file.path.clone()));
        }
    }

    action
}

#[cfg(test)]
mod tests {
    use super::{count_text, folder_size_text};
    use crate::app::folder_size_state::FolderContentSummary;
    use rust_i18n::t;

    fn summary(
        total_size: u64,
        folder_count: Option<u64>,
        file_count: Option<u64>,
    ) -> Option<FolderContentSummary> {
        Some(FolderContentSummary {
            total_size,
            folder_count,
            file_count,
        })
    }

    #[test]
    fn aggregate_size_reports_total_and_appends_calculating_until_counts_complete() {
        assert_eq!(
            folder_size_text(summary(4096, Some(2), Some(5)), false, false, false),
            crate::infrastructure::windows::format_size(4096)
        );
        assert_eq!(
            folder_size_text(summary(4096, None, None), false, false, false),
            format!(
                "{} ({})",
                crate::infrastructure::windows::format_size(4096),
                t!("file_info.calculating")
            )
        );
    }

    #[test]
    fn aggregate_size_shows_calculating_without_summary() {
        assert_eq!(
            folder_size_text(None, false, false, false),
            t!("file_info.calculating").to_string()
        );
    }

    #[test]
    fn aggregate_size_prefers_suspended_and_failed_flags() {
        let complete = summary(4096, Some(2), Some(5));
        assert_eq!(
            folder_size_text(complete, false, false, true),
            t!("file_info.size_suspended_deletion").to_string()
        );
        assert_eq!(
            folder_size_text(complete, false, true, false),
            t!("file_info.unavailable").to_string()
        );
    }

    #[test]
    fn count_text_renders_known_count() {
        assert_eq!(count_text(Some(0), false, false), "0");
        assert_eq!(count_text(Some(3), false, false), "3");
        assert_eq!(count_text(Some(12), false, false), "12");
    }

    #[test]
    fn count_text_pending_and_error_states() {
        assert_eq!(
            count_text(None, false, false),
            t!("file_info.calculating").to_string()
        );
        assert_eq!(
            count_text(None, true, false),
            t!("file_info.unavailable").to_string()
        );
        assert_eq!(count_text(Some(4), false, true), "-");
    }
}
