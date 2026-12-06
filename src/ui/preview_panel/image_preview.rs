use crate::domain::file_entry::FileEntry;
use crate::ui::preview_panel::actions::{PreviewPanelAction, PREVIEW_MAX_HEIGHT};
use crate::ui::preview_panel::layout::{launch_allowed, preview_image};
use crate::ui::preview_panel::viewer_launch::{
    classify_launch, draw_search_overlay, open_viewer, LaunchKind,
};
use crate::ui::svg_icons::SvgIconManager;
use eframe::egui;

pub fn render_texture_with_overlay(
    ui: &mut egui::Ui,
    file: &FileEntry,
    tex: &egui::TextureHandle,
    svg_manager: &mut SvgIconManager,
) -> Option<PreviewPanelAction> {
    let image_resp = preview_image(ui, tex);

    let extension = file.path.extension().and_then(|e| e.to_str()).unwrap_or("");
    let launch_kind =
        classify_launch(extension).filter(|kind| *kind != LaunchKind::Text);
    let preview_launch_allowed = launch_allowed(&file.path);

    let media_rect = image_resp.rect;
    let is_hovered = ui.rect_contains_pointer(media_rect);

    if preview_launch_allowed && is_hovered && launch_kind.is_some() {
        draw_search_overlay(ui, media_rect, svg_manager, "?");
    }

    // Click area = the whole thumbnail; one `ui.interact` per viewer family,
    // preserving the original id strings. The dispatch order is decided by
    // `classify_launch`; the match arms are just a dispatch.
    if preview_launch_allowed {
        match launch_kind {
            Some(LaunchKind::Pdf)
                if ui
                    .interact(media_rect, egui::Id::new("pdf_thumb_overlay"), egui::Sense::click())
                    .clicked() =>
            {
                open_viewer(LaunchKind::Pdf, &file.path);
            }
            Some(LaunchKind::Image)
                if ui
                    .interact(
                        media_rect,
                        egui::Id::new("image_thumb_overlay"),
                        egui::Sense::click(),
                    )
                    .clicked() =>
            {
                open_viewer(LaunchKind::Image, &file.path);
            }
            Some(LaunchKind::Docx)
                if ui
                    .interact(media_rect, egui::Id::new("docx_thumb_overlay"), egui::Sense::click())
                    .clicked() =>
            {
                open_viewer(LaunchKind::Docx, &file.path);
            }
            Some(LaunchKind::Xlsx)
                if ui
                    .interact(media_rect, egui::Id::new("xlsx_thumb_overlay"), egui::Sense::click())
                    .clicked() =>
            {
                open_viewer(LaunchKind::Xlsx, &file.path);
            }
            _ => {}
        }
    }

    None
}

pub fn render_gif_preview(
    ui: &mut egui::Ui,
    file: &crate::domain::file_entry::FileEntry,
    gif_player: &mut crate::ui::components::media_preview::GifPlayer,
    fallback_texture: Option<&egui::TextureHandle>,
    svg_manager: &mut SvgIconManager,
) {
    gif_player.update(ui.ctx());
    if let Some(texture) = gif_player.texture() {
        let max_preview_width = (ui.available_width() - 16.0).max(0.0);
        let max_preview_height = PREVIEW_MAX_HEIGHT;
        let max_preview_size = egui::vec2(max_preview_width, max_preview_height);

        let image_resp = ui.add(
            egui::Image::new(texture).fit_to_exact_size(gif_player.display_size(max_preview_size)),
        );

        let media_rect = image_resp.rect;
        let is_hovered = ui.rect_contains_pointer(media_rect);
        let preview_launch_allowed = launch_allowed(&file.path);

        if preview_launch_allowed && is_hovered {
            draw_search_overlay(ui, media_rect, svg_manager, "?");
        }

        if preview_launch_allowed
            && ui
                .interact(
                    media_rect,
                    egui::Id::new("gif_thumb_overlay"),
                    egui::Sense::click(),
                )
                .clicked()
        {
            open_viewer(LaunchKind::Image, &file.path);
        }
    } else if let Some(texture) = fallback_texture {
        let _ = render_texture_with_overlay(ui, file, texture, svg_manager);
    } else {
        let reserve = egui::vec2((ui.available_width() - 16.0).max(0.0), PREVIEW_MAX_HEIGHT);
        ui.allocate_response(reserve, egui::Sense::hover());
    }
}
