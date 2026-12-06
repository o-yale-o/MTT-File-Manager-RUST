use super::detail_row;
use crate::domain::file_entry::FileEntry;
use crate::ui::preview_panel::actions::PreviewPanelAction;
use eframe::egui;
use rust_i18n::t;

/// File hash row (SHA-256, on-demand). Shown only for real on-disk files
/// that are not part of any virtual view, archive-inside path, or
/// recycle bin entry.
pub(super) fn render_hash_row(
    ui: &mut egui::Ui,
    file: &FileEntry,
    file_hash_status: Option<Result<String, String>>,
    is_file_hash_loading: bool,
) -> Option<PreviewPanelAction> {
    let mut action = None;

    let show_file_hash = crate::app::file_hash::can_hash_file(file);

    if show_file_hash {
        ui.add_space(6.0);
        ui.separator();
        ui.add_space(6.0);
        detail_row(ui, &t!("file_info.sha256"), |ui| match file_hash_status {
            Some(Ok(hash)) => {
                let mut job = egui::text::LayoutJob::default();
                job.append(
                    hash.as_str(),
                    0.0,
                    egui::TextFormat {
                        font_id: egui::FontId::monospace(11.0),
                        color: ui.visuals().text_color(),
                        ..Default::default()
                    },
                );
                ui.vertical(|ui| {
                    let response = ui
                        .add(egui::Label::new(job).wrap().sense(egui::Sense::click()))
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_text(t!("file_info.sha256_copy").to_string());
                    if response.clicked() {
                        ui.ctx().copy_text(hash.clone());
                    }

                    if hash_link_button(ui, &t!("file_info.sha256_recalculate")) {
                        action = Some(PreviewPanelAction::CalculateFileHash(file.path.clone()));
                    }
                });
            }
            Some(Err(_)) => {
                ui.vertical(|ui| {
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(t!("file_info.unavailable").to_string())
                                .color(ui.visuals().weak_text_color()),
                        )
                        .wrap(),
                    );

                    if hash_link_button(ui, &t!("file_info.sha256_retry")) {
                        action = Some(PreviewPanelAction::CalculateFileHash(file.path.clone()));
                    }
                });
            }
            None => {
                if is_file_hash_loading {
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(t!("file_info.calculating").to_string())
                                .color(ui.visuals().weak_text_color()),
                        )
                        .wrap(),
                    );
                } else if hash_link_button(ui, &t!("file_info.sha256_calculate")) {
                    action = Some(PreviewPanelAction::CalculateFileHash(file.path.clone()));
                }
            }
        });
    }

    action
}

/// Hyperlink-styled flat button used to (re)start the SHA-256 calculation.
fn hash_link_button(ui: &mut egui::Ui, text: &str) -> bool {
    let btn = egui::Button::new(egui::RichText::new(text).color(ui.visuals().hyperlink_color))
        .frame(false)
        .sense(egui::Sense::click());
    ui.add(btn)
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
}
