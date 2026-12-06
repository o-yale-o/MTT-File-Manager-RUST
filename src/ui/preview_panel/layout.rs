//! Shared layout constants and helpers for the preview panel (single source
//! for the paddings, colors and image-fit rule used by the file previews).

use std::path::Path;

use eframe::egui;

use super::actions::PREVIEW_MAX_HEIGHT;

/// Standard horizontal padding of the preview panel content.
const HORIZONTAL_PADDING: f32 = 16.0;

/// Error text color shared by the preview panels.
pub(crate) const ERROR_COLOR: egui::Color32 = egui::Color32::from_rgb(232, 17, 35);

/// Show a preview texture fitted to the panel width and the shared preview
/// height cap (same fit rule as the image preview).
pub(crate) fn preview_image(ui: &mut egui::Ui, tex: &egui::TextureHandle) -> egui::Response {
    let max_width = ui.available_width() - HORIZONTAL_PADDING;
    ui.add(
        egui::Image::new(tex)
            .max_size(egui::vec2(max_width, PREVIEW_MAX_HEIGHT))
            .shrink_to_fit(),
    )
}

/// Whether launching the external viewer for `path` is allowed: virtual
/// entries inside an archive have no real file on disk to open.
pub(crate) fn launch_allowed(path: &Path) -> bool {
    !crate::domain::file_entry::is_path_inside_archive(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normal_path_can_launch() {
        assert!(launch_allowed(Path::new(r"C:\Docs\report.pdf")));
    }

    #[test]
    fn archive_entry_path_cannot_launch() {
        assert!(!launch_allowed(Path::new(r"C:\dl\archive.zip\folder\VR.nfo")));
    }
}
