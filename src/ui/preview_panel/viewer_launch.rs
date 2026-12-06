//! Shared "open in external viewer" plumbing for thumbnail overlays: the
//! magnifier hover overlay and the extension → viewer dispatch.

use std::path::Path;

use eframe::egui;

use crate::ui::svg_icons::SvgIconManager;

/// Which external viewer a file extension launches.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub(crate) enum LaunchKind {
    Pdf,
    Docx,
    Xlsx,
    Image,
    Text,
}

/// Pure extension → viewer mapping (no I/O). `ext` may be any case.
pub(crate) fn classify_launch(ext: &str) -> Option<LaunchKind> {
    let ext = ext.to_ascii_lowercase();
    if ext == "pdf" {
        Some(LaunchKind::Pdf)
    } else if crate::docx_viewer::is_docx_extension(&ext) {
        Some(LaunchKind::Docx)
    } else if crate::xlsx_viewer::is_xlsx_extension(&ext) {
        Some(LaunchKind::Xlsx)
    } else if crate::infrastructure::windows::is_image_extension(&ext) {
        Some(LaunchKind::Image)
    } else if crate::text_viewer::is_text_extension(&ext) {
        Some(LaunchKind::Text)
    } else {
        None
    }
}

/// Open the external viewer matching `kind` for `path`.
pub(crate) fn open_viewer(kind: LaunchKind, path: &Path) {
    let path = path.to_path_buf();
    match kind {
        LaunchKind::Pdf => crate::pdf_viewer::open_pdf_viewer(path),
        LaunchKind::Docx => crate::docx_viewer::open_docx_viewer(path),
        LaunchKind::Xlsx => crate::xlsx_viewer::open_xlsx_viewer(path),
        LaunchKind::Image => crate::image_viewer::open_image_viewer(path),
        LaunchKind::Text => crate::text_viewer::open_text_viewer(path),
    }
}

/// Paint the magnifier hover overlay centered on `rect` (48px dark circle
/// with a "search" icon, or a plain glyph when the icon is not loaded).
pub(crate) fn draw_search_overlay(
    ui: &mut egui::Ui,
    rect: egui::Rect,
    svg_manager: &mut SvgIconManager,
    fallback_glyph: &str,
) {
    let center_size = 48.0;
    let center_rect =
        egui::Rect::from_center_size(rect.center(), egui::vec2(center_size, center_size));

    ui.painter().rect_filled(
        center_rect,
        center_size / 2.0,
        egui::Color32::from_black_alpha(100),
    );

    if let Some(tex_lupa) = svg_manager.get_icon(ui.ctx(), "search", 96, [255, 255, 255, 255]) {
        ui.painter().image(
            tex_lupa.id(),
            center_rect.shrink(10.0),
            egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
            egui::Color32::WHITE,
        );
    } else {
        ui.painter().text(
            center_rect.center(),
            egui::Align2::CENTER_CENTER,
            fallback_glyph,
            egui::FontId::proportional(24.0),
            egui::Color32::WHITE,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classify_launch_maps_each_viewer_family() {
        assert_eq!(classify_launch("pdf"), Some(LaunchKind::Pdf));
        assert_eq!(classify_launch("PDF"), Some(LaunchKind::Pdf));
        assert_eq!(classify_launch("docx"), Some(LaunchKind::Docx));
        assert_eq!(classify_launch("doc"), None, "only .docx maps to the DOCX viewer");
        assert_eq!(classify_launch("xlsx"), Some(LaunchKind::Xlsx));
        assert_eq!(classify_launch("png"), Some(LaunchKind::Image));
        assert_eq!(classify_launch("JPG"), Some(LaunchKind::Image));
        assert_eq!(classify_launch("txt"), Some(LaunchKind::Text));
    }

    #[test]
    fn classify_launch_rejects_unknown_extensions() {
        assert_eq!(classify_launch("bin"), None);
        assert_eq!(classify_launch(""), None);
        assert_eq!(classify_launch("mp4"), None);
    }
}
