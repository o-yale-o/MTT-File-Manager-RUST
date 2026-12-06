use super::{breadcrumb_target, detail_row};
use crate::domain::file_entry::FileEntry;
use crate::domain::special_paths::COMPUTER_VIEW_ID;
use crate::ui::preview_panel::actions::PreviewPanelAction;
use crate::ui::svg_icons::SvgIconManager;
use eframe::egui;
use rust_i18n::t;

/// Filename header (matches Explorer style) plus the clickable breadcrumb
/// trail, with a refresh-thumbnail button for media files.
pub(super) fn render_header(
    ui: &mut egui::Ui,
    file: &FileEntry,
    svg_manager: &mut SvgIconManager,
    is_tag_view: bool,
) -> Option<PreviewPanelAction> {
    let mut action = None;

    // 1. Filename Header (matches Explorer style)
    ui.add_space(10.0);
    ui.horizontal(|ui| {
        ui.add_space(5.0);

        // Show refresh button only for image/video files that generate thumbnails.
        // Folders and drives do not get this button.
        let has_button = !file.is_dir && file.drive_info.is_none() && file.is_media();
        // Reserve space for button if needed
        let button_width = if has_button { 22.0 } else { 0.0 };
        // Calculate available width for text
        let available_width = ui.available_width() - button_width - 5.0; // -5.0 for spacing/padding

        // 1. Text Region (Centered)
        ui.allocate_ui_with_layout(
            egui::vec2(available_width, 0.0), // width=available, height=auto
            egui::Layout::top_down(egui::Align::Center),
            |ui| {
                let display_name = if file.name == COMPUTER_VIEW_ID {
                    t!("nav.computer").to_string()
                } else if file.name == crate::domain::special_paths::RECYCLE_BIN_VIEW_ID {
                    t!("nav.recycle_bin").to_string()
                } else {
                    crate::ui::components::item_slot::display_name_for_item(file).to_string()
                };
                ui.add(
                    egui::Label::new(egui::RichText::new(&display_name).strong().size(15.0)).wrap(),
                );
            },
        );

        // 2. Refresh Button (Right aligned) — only for media files
        if has_button {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                ui.add_space(5.0); // Spacing between text and button
                let icon_color = if ui.visuals().dark_mode {
                    [220, 220, 220, 255]
                } else {
                    [60, 60, 60, 255]
                };
                if let Some(tex) = svg_manager.get_icon(ui.ctx(), "refresh", 32, icon_color) {
                    if ui
                        .add(
                            egui::Button::image(egui::Image::new(egui::load::SizedTexture::new(
                                tex.id(),
                                egui::vec2(16.0, 16.0),
                            )))
                            .frame(false),
                        )
                        .on_hover_text(t!("status_bar.reload_thumbnail"))
                        .clicked()
                    {
                        action = Some(PreviewPanelAction::RefreshThumbnail(file.path.clone()));
                    }
                }
            });
        }
    });

    // 1b. Clickable breadcrumb trail showing the parent path of the
    // selected item (the item's own name is already displayed in the
    // title above, so we drop the last segment to avoid duplication).
    // Skipped for virtual views (Computer / Recycle Bin root / Tag view)
    // and for archive-inside virtual paths. For Recycle Bin items we
    // show the parent of the original location.
    if let Some(target_path) = breadcrumb_target(file, is_tag_view) {
        let segments =
            crate::ui::components::breadcrumb::breadcrumb_segments_for_path(&target_path);
        if !segments.is_empty() {
            // Visual gap so the breadcrumb reads as separate from the
            // bold title above.
            ui.add_space(6.0);
            // Center the trail across the panel width. We can't rely
            // on a centered parent layout because the inner
            // `horizontal_wrapped` fills the full available width.
            // Instead, we measure the natural width and add a
            // leading spacer that pushes the trail to the middle.
            let available_width = ui.available_width();
            let natural_width =
                crate::ui::components::breadcrumb::measure_breadcrumb_trail(ui, &segments);
            let x_offset = ((available_width - natural_width) / 2.0).max(0.0);
            ui.horizontal(|ui| {
                ui.add_space(x_offset);
                if let Some(clicked) =
                    crate::ui::components::breadcrumb::render_breadcrumb_trail(ui, &segments)
                {
                    action = Some(PreviewPanelAction::NavigateTo(std::path::PathBuf::from(
                        clicked,
                    )));
                }
            });
        }
    }

    action
}

/// Type (General) row: tag-view counts, Windows "System > About" style
/// device/OS information for the Computer view, or a plain type text.
pub(super) fn render_type_row(
    ui: &mut egui::Ui,
    file: &FileEntry,
    is_tag_view: bool,
    tag_folder_count: Option<usize>,
    tag_file_count: Option<usize>,
    computer_storage: Option<(u64, u64)>,
) {
    // `is_tag_view` is computed once at the top of the layout closure.
    if is_tag_view {
        detail_row(ui, &t!("file_info.type"), |ui| {
            ui.add(egui::Label::new(t!("file_info.tag_view_type").to_string()).wrap());
        });
        if let (Some(folders), Some(files)) = (tag_folder_count, tag_file_count) {
            detail_row(ui, &t!("file_info.subfolders"), |ui| {
                ui.add(egui::Label::new(folders.to_string()).wrap());
            });
            detail_row(ui, &t!("file_info.files"), |ui| {
                ui.add(egui::Label::new(files.to_string()).wrap());
            });
        }
    } else if file.name == COMPUTER_VIEW_ID {
        render_computer_details(ui, computer_storage);
    } else {
        detail_row(ui, &t!("file_info.type"), |ui| {
            ui.add(egui::Label::new(file_type_text(file)).wrap());
        });
    }
}

/// Pure classification of the selected entry into the "Type" row text.
/// Only called when the entry is neither a tag view nor the Computer view.
fn file_type_text(file: &FileEntry) -> String {
    if let Some(drive) = &file.drive_info {
        format!("{:?}", drive.drive_type)
    } else if file.is_dir {
        if let Some(label) = crate::domain::file_entry::archive_type_label(&file.name) {
            label
        } else {
            t!("file_info.folder").to_string()
        }
    } else {
        let ext = file
            .path
            .extension()
            .map(|e| e.to_string_lossy().to_string().to_uppercase())
            .unwrap_or_else(|| t!("file_info.file_unknown").to_string());
        t!("file_info.file_generic", ext = ext).to_string()
    }
}

/// Windows 11 "System > About" style device + OS information.
fn render_computer_details(ui: &mut egui::Ui, computer_storage: Option<(u64, u64)>) {
    let spec = crate::infrastructure::windows::get_system_spec();

    if !spec.device_name.is_empty() {
        detail_row(ui, &t!("file_info.device_name"), |ui| {
            ui.add(egui::Label::new(spec.device_name.clone()).wrap());
        });
    }
    let cpu = spec.cpu_display();
    if !cpu.is_empty() {
        detail_row(ui, &t!("file_info.processor"), |ui| {
            ui.add(egui::Label::new(cpu).wrap());
        });
    }
    if spec.total_ram_bytes > 0 {
        detail_row(ui, &t!("file_info.installed_ram"), |ui| {
            ui.add(
                egui::Label::new(crate::infrastructure::windows::format_size(
                    spec.total_ram_bytes,
                ))
                .wrap(),
            );
        });
    }
    if let Some(gpu) = spec.gpu_display() {
        detail_row(ui, &t!("file_info.graphics_card"), |ui| {
            ui.add(egui::Label::new(gpu).wrap());
        });
    }
    let storage_text = match computer_storage {
        Some((used, total)) => t!(
            "file_info.storage_used_of_total",
            used = crate::infrastructure::windows::format_size(used),
            total = crate::infrastructure::windows::format_size(total)
        )
        .to_string(),
        None => t!("file_info.calculating").to_string(),
    };
    detail_row(ui, &t!("file_info.storage_label"), |ui| {
        ui.add(egui::Label::new(storage_text).wrap());
    });

    // Motherboard + BIOS (SMBIOS data), CPU-Z style.
    let has_board = !spec.board_manufacturer.is_empty() || !spec.board_product.is_empty();
    let has_bios = !spec.bios_vendor.is_empty()
        || !spec.bios_version.is_empty()
        || !spec.bios_release_date.is_empty()
        || spec.firmware_is_uefi.is_some();
    let has_os =
        !spec.os_edition.is_empty() || !spec.os_version.is_empty() || !spec.os_build.is_empty();

    if has_board || has_bios {
        ui.add_space(12.0);
    }
    if has_board {
        if !spec.board_product.is_empty() {
            detail_row(ui, &t!("file_info.board_model"), |ui| {
                ui.add(egui::Label::new(spec.board_product.clone()).wrap());
            });
        }
        if !spec.board_manufacturer.is_empty() {
            detail_row(ui, &t!("file_info.board_manufacturer"), |ui| {
                ui.add(egui::Label::new(spec.board_manufacturer.clone()).wrap());
            });
        }
    }
    if has_bios {
        if has_board {
            ui.add_space(6.0);
        }
        if !spec.bios_vendor.is_empty() {
            detail_row(ui, &t!("file_info.bios_brand"), |ui| {
                ui.add(egui::Label::new(spec.bios_vendor.clone()).wrap());
            });
        }
        if !spec.bios_version.is_empty() {
            detail_row(ui, &t!("file_info.bios_version"), |ui| {
                ui.add(egui::Label::new(spec.bios_version.clone()).wrap());
            });
        }
        if !spec.bios_release_date.is_empty() {
            detail_row(ui, &t!("file_info.bios_date"), |ui| {
                ui.add(
                    egui::Label::new(crate::infrastructure::windows::format_bios_date(
                        &spec.bios_release_date,
                    ))
                    .wrap(),
                );
            });
        }
        if let Some(uefi) = spec.firmware_is_uefi {
            detail_row(ui, &t!("file_info.bios_mode"), |ui| {
                ui.add(
                    egui::Label::new(if uefi {
                        t!("file_info.bios_mode_uefi").to_string()
                    } else {
                        t!("file_info.bios_mode_legacy").to_string()
                    })
                    .wrap(),
                );
            });
        }
    }

    // Windows info always last.
    if has_os {
        ui.add_space(12.0);

        if !spec.os_edition.is_empty() {
            detail_row(ui, &t!("file_info.os_edition"), |ui| {
                ui.add(egui::Label::new(spec.os_edition.clone()).wrap());
            });
        }
        if !spec.os_version.is_empty() {
            detail_row(ui, &t!("file_info.os_version"), |ui| {
                ui.add(egui::Label::new(spec.os_version.clone()).wrap());
            });
        }
        if !spec.os_build.is_empty() {
            detail_row(ui, &t!("file_info.os_build"), |ui| {
                ui.add(egui::Label::new(spec.os_build.clone()).wrap());
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::file_type_text;
    use crate::domain::file_entry::{DriveInfo, FileEntry};
    use crate::infrastructure::windows::system_info::DriveType;
    use rust_i18n::t;

    fn entry(path: &str, is_dir: bool) -> FileEntry {
        FileEntry::from_path(std::path::PathBuf::from(path), is_dir)
    }

    #[test]
    fn plain_file_reports_uppercased_extension() {
        let file = entry("C:\\x\\photo.JPG", false);
        assert_eq!(
            file_type_text(&file),
            t!("file_info.file_generic", ext = "JPG").to_string()
        );
    }

    #[test]
    fn file_without_extension_reports_unknown() {
        let file = entry("C:\\x\\README", false);
        assert_eq!(
            file_type_text(&file),
            t!("file_info.file_generic", ext = t!("file_info.file_unknown")).to_string()
        );
    }

    #[test]
    fn plain_directory_reports_folder() {
        let dir = entry("C:\\x\\docs", true);
        assert_eq!(file_type_text(&dir), t!("file_info.folder").to_string());
    }

    #[test]
    fn drive_reports_drive_type_debug_text() {
        let mut drive = entry("C:\\", true);
        drive.drive_info = Some(DriveInfo {
            file_system: "NTFS".to_string(),
            total_space: 1,
            free_space: 1,
            drive_type: DriveType::Fixed,
            model: None,
            serial_number: None,
            firmware_revision: None,
            bus_type: None,
            health: None,
        });
        assert_eq!(file_type_text(&drive), format!("{:?}", DriveType::Fixed));
    }
}
