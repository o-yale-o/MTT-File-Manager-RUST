mod hash_row;
mod header;
mod media_rows;
mod size_rows;
mod version_rows;

use crate::app::folder_size_state::FolderContentSummary;
use crate::domain::file_entry::{FileEntry, is_path_inside_archive};
use crate::domain::special_paths::{COMPUTER_VIEW_ID, RECYCLE_BIN_VIEW_ID};
use crate::infrastructure::windows::MediaMetadata;
use crate::ui::preview_panel::actions::PreviewPanelAction;
use crate::ui::svg_icons::SvgIconManager;
use eframe::egui;
use rust_i18n::t;

/// Width of the fixed label column used by every detail row.
const LABEL_COLUMN_WIDTH: f32 = 110.0;

#[derive(Clone, Copy)]
struct LiveFileStat {
    checked_at: f64,
    size: u64,
}

fn resolve_live_file_size(
    ui: &egui::Ui,
    file: &FileEntry,
    is_metadata_loading: bool,
    live_file_size_cache: &mut crate::app::live_file_size::LiveFileSizeCache,
    live_file_size_loading: &mut crate::app::live_file_size::ActiveLiveFileSizeRequests,
    live_file_size_req_sender: &std::sync::mpsc::Sender<
        crate::app::live_file_size::LiveFileSizeRequest,
    >,
) -> u64 {
    if file.is_dir && !file.is_archive() {
        return file.size;
    }

    if is_metadata_loading && file.is_media() {
        return file.size;
    }

    let now = ui.input(|i| i.time);
    let cache_id = egui::Id::new("preview_live_file_size").with(&file.path);
    let mut resolved = file.size;

    ui.ctx().data_mut(|d| {
        let mut state = d
            .get_temp::<LiveFileStat>(cache_id)
            .unwrap_or(LiveFileStat {
                checked_at: -10.0,
                size: file.size,
            });

        if (now - state.checked_at) >= 1.0 {
            state.size = crate::app::live_file_size::resolve_cached_or_enqueue_live_file_size(
                &file.path,
                file.modified,
                file.size,
                live_file_size_cache,
                live_file_size_loading,
                live_file_size_req_sender,
            );
            state.checked_at = now;
            d.insert_temp(cache_id, state);
        }

        resolved = state.size;
    });

    resolved
}

/// One detail row: fixed-width weak-colored label column, then the value
/// produced by `add_value`, followed by the standard row spacing.
pub(super) fn detail_row<R>(
    ui: &mut egui::Ui,
    label: &str,
    add_value: impl FnOnce(&mut egui::Ui) -> R,
) {
    ui.horizontal_top(|ui| {
        ui.add_sized(
            egui::vec2(LABEL_COLUMN_WIDTH, 0.0),
            egui::Label::new(egui::RichText::new(label).color(ui.visuals().weak_text_color())),
        );
        add_value(ui);
    });
    ui.add_space(4.0);
}

#[allow(clippy::too_many_arguments)]
pub fn render_file_info_table(
    ui: &mut egui::Ui,
    file: &FileEntry,
    metadata: Option<&MediaMetadata>,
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
    svg_manager: &mut SvgIconManager,
    tag_folder_count: Option<usize>,
    tag_file_count: Option<usize>,
    file_hash_status: Option<Result<String, String>>,
    is_file_hash_loading: bool,
    computer_storage: Option<(u64, u64)>,
    // True when the main visual is the no-preview fallback (plain icon) —
    // the "详细信息" version rows are only added in that case.
    show_version_details: bool,
    file_version_rows: Option<&[(String, String)]>,
    is_file_version_loading: bool,
) -> Option<PreviewPanelAction> {
    let mut action = None;

    ui.scope(|ui| {
        ui.set_max_width(ui.available_width());
        ui.with_layout(egui::Layout::top_down(egui::Align::LEFT), |ui| {
            ui.set_max_width(ui.available_width());
            // True when the selected entry lives inside a Tag virtual view.
            // Computed up front because it gates both the breadcrumb and the
            // "Type" row below.
            let is_tag_view =
                crate::domain::special_paths::tag_id_from_view_path(&file.path.to_string_lossy())
                    .is_some();

            // 1. Filename header + breadcrumb trail (and refresh button).
            // Later actions overwrite earlier ones, matching the original
            // single-`action` variable behavior.
            if let Some(a) = header::render_header(ui, file, svg_manager, is_tag_view) {
                action = Some(a);
            }

            ui.add_space(10.0);
            ui.separator();
            ui.add_space(10.0);

            // 2. Type (General) row, including the Computer/About section.
            header::render_type_row(
                ui,
                file,
                is_tag_view,
                tag_folder_count,
                tag_file_count,
                computer_storage,
            );

            // 3. File Metadata (Date/Size)
            if file.drive_info.is_none()
                && file.name != COMPUTER_VIEW_ID
                && file.name != RECYCLE_BIN_VIEW_ID
                && !is_tag_view
                && let Some(a) = size_rows::render_size_rows(
                    ui,
                    file,
                    folder_summary,
                    is_folder_size_loading,
                    is_folder_size_failed,
                    is_folder_size_suspended,
                    is_metadata_loading,
                    live_file_size_cache,
                    live_file_size_loading,
                    live_file_size_req_sender,
                )
            {
                action = Some(a);
            }

            // 4. Media Metadata (Images/Videos)
            media_rows::render_media_rows(ui, file, metadata, is_metadata_loading);

            // 5. Drive Details
            if let Some(drive) = &file.drive_info {
                let add_detail = |ui: &mut egui::Ui, label: &str, value: String| {
                    detail_row(ui, label, |ui| {
                        ui.add(egui::Label::new(value).wrap());
                    });
                };

                let used_space = drive.total_space.saturating_sub(drive.free_space);

                add_detail(
                    ui,
                    &t!("file_info.used_space"),
                    crate::infrastructure::windows::format_size(used_space),
                );
                add_detail(
                    ui,
                    &t!("file_info.free_space"),
                    crate::infrastructure::windows::format_size(drive.free_space),
                );
                add_detail(
                    ui,
                    &t!("file_info.total_space"),
                    crate::infrastructure::windows::format_size(drive.total_space),
                );
                add_detail(
                    ui,
                    &t!("file_info.filesystem"),
                    if drive.file_system.is_empty() {
                        t!("file_info.unknown_date").to_string()
                    } else {
                        drive.file_system.clone()
                    },
                );

                super::drive_details::render_drive_details(ui, file, &add_detail);
            }

            // 6. Version-resource details ("详细信息", non-previewable files).
            if show_version_details
                && let Some(a) = version_rows::render_version_rows(
                    ui,
                    file,
                    file_version_rows,
                    is_file_version_loading,
                )
            {
                action = Some(a);
            }

            // 7. File hash (SHA-256, on-demand).
            if let Some(a) =
                hash_row::render_hash_row(ui, file, file_hash_status, is_file_hash_loading)
            {
                action = Some(a);
            }
        });
    });

    action
}

/// Selects the path shown by the breadcrumb trail: the parent of the selected
/// item, except for virtual views (Computer / Recycle Bin root / Tag view),
/// archive-inside paths and drives; recycle items show the parent of their
/// original location.
fn breadcrumb_target(file: &FileEntry, is_tag_view: bool) -> Option<std::path::PathBuf> {
    if is_tag_view
        || file.name == COMPUTER_VIEW_ID
        || file.name == RECYCLE_BIN_VIEW_ID
        || file.drive_info.is_some()
        || is_path_inside_archive(file.path())
    {
        None
    } else if file.is_recycle_item() {
        file.recycle_original_path()
            .and_then(|p| p.parent().map(|parent| parent.to_path_buf()))
            .filter(|p| !p.as_os_str().is_empty())
    } else {
        file.path
            .parent()
            .map(|p| p.to_path_buf())
            .filter(|p| !p.as_os_str().is_empty())
    }
}

#[cfg(test)]
mod tests {
    use super::breadcrumb_target;
    use crate::domain::file_entry::{FileEntry, RecycleBinMeta};

    fn entry(path: &str) -> FileEntry {
        FileEntry::from_path(std::path::PathBuf::from(path), false)
    }

    #[test]
    fn normal_file_targets_parent_directory() {
        let file = entry("C:\\Users\\demo\\report.txt");
        assert_eq!(
            breadcrumb_target(&file, false),
            Some(std::path::PathBuf::from("C:\\Users\\demo"))
        );
    }

    #[test]
    fn directory_targets_parent_directory() {
        let dir = FileEntry::from_path(std::path::PathBuf::from("C:\\Users\\demo"), true);
        assert_eq!(
            breadcrumb_target(&dir, false),
            Some(std::path::PathBuf::from("C:\\Users"))
        );
    }

    #[test]
    fn root_path_has_no_breadcrumb_target() {
        let root = entry("C:\\");
        assert_eq!(breadcrumb_target(&root, false), None);
    }

    #[test]
    fn recycle_item_targets_parent_of_original_location() {
        let mut file = entry("C:\\$Recycle.Bin\\S-1-5\\old-note.txt");
        file.recycle_bin = Some(Box::new(RecycleBinMeta {
            original_path: std::path::PathBuf::from("D:\\work\\old-note.txt"),
            deletion_date: "2024-01-01 00:00:00".to_string(),
        }));
        assert_eq!(
            breadcrumb_target(&file, false),
            Some(std::path::PathBuf::from("D:\\work"))
        );
    }

    #[test]
    fn computer_view_has_no_breadcrumb_target() {
        let mut file = entry("C:\\x\\tmp.txt");
        file.path = std::path::PathBuf::from(crate::domain::special_paths::COMPUTER_VIEW_ID);
        file.name = crate::domain::special_paths::COMPUTER_VIEW_ID.to_string();
        assert_eq!(breadcrumb_target(&file, false), None);
    }

    #[test]
    fn tag_view_has_no_breadcrumb_target() {
        let file = entry("C:\\Users\\demo\\report.txt");
        assert_eq!(breadcrumb_target(&file, true), None);
    }
}
