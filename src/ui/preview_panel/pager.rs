//! Shared pagination bar + page-image viewport for the PDF / DOCX previews.

use std::ffi::OsStr;

use eframe::egui;

/// Which pager control the user activated in one frame.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum PagerClick {
    Prev,
    Next,
    OpenViewer,
    /// PDF preview zoom controls (＋ button).
    ZoomIn,
    /// PDF preview zoom controls (－ button).
    ZoomOut,
    /// The percent label doubles as a reset-to-100% button.
    ZoomReset,
}

/// Pure enable/disable rule for the pager buttons: `busy` (a render job in
/// flight) disables both directions; prev needs a page to go back to and
/// next needs a page beyond the current one.
pub(crate) fn buttons_enabled(page: usize, count: usize, busy: bool) -> (bool, bool) {
    let prev = !busy && page > 0;
    let next = !busy && page + 1 < count.max(1);
    (prev, next)
}

/// Shared `◀ N / M ▶` pager with a right-aligned "open viewer" button.
///
/// `open_label` is the caller's i18n text (PDF and DOCX keep their own keys);
/// the returned [`PagerClick`] tells the caller which action to apply to its
/// own state. `zoom_percent: Some(_)` renders the PDF zoom controls
/// (＋ / percent / －) between the open-viewer button and the page controls.
pub(crate) fn render_pager_bar(
    ui: &mut egui::Ui,
    page: usize,
    count: usize,
    busy: bool,
    open_label: &str,
    zoom_percent: Option<i32>,
) -> Option<PagerClick> {
    let mut clicked = None;
    ui.horizontal(|ui| {
        let (prev_enabled, next_enabled) = buttons_enabled(page, count, busy);

        if ui
            .add_enabled(prev_enabled, egui::Button::new("◀").small())
            .on_hover_text(rust_i18n::t!("preview.pdf_prev_page").to_string())
            .clicked()
        {
            clicked = Some(PagerClick::Prev);
        }

        ui.label(egui::RichText::new(format!("{} / {}", page + 1, count)).size(12.0));

        if ui
            .add_enabled(next_enabled, egui::Button::new("▶").small())
            .on_hover_text(rust_i18n::t!("preview.pdf_next_page").to_string())
            .clicked()
        {
            clicked = Some(PagerClick::Next);
        }

        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui
                .small_button(open_label.to_string())
                .on_hover_text(open_label.to_string())
                .clicked()
            {
                clicked = Some(PagerClick::OpenViewer);
            }
            // Right-to-left layout: the first control added is rightmost, so
            // the zoom group lands to the LEFT of the open-viewer button.
            if zoom_percent.is_some() {
                if ui
                    .small_button("＋")
                    .on_hover_text(rust_i18n::t!("preview.pdf_zoom_in").to_string())
                    .clicked()
                {
                    clicked = Some(PagerClick::ZoomIn);
                }
                let label = rust_i18n::t!(
                    "preview.pdf_zoom_label",
                    n = zoom_percent.unwrap_or(100)
                )
                .to_string();
                if ui
                    .small_button(egui::RichText::new(label).monospace().size(12.0))
                    .on_hover_text(rust_i18n::t!("preview.pdf_zoom_reset").to_string())
                    .clicked()
                {
                    clicked = Some(PagerClick::ZoomReset);
                }
                if ui
                    .small_button("－")
                    .on_hover_text(rust_i18n::t!("preview.pdf_zoom_out").to_string())
                    .clicked()
                {
                    clicked = Some(PagerClick::ZoomOut);
                }
            }
        });
    });
    clicked
}

/// Fixed-height inner scroll holding the (tall) page image: the pager toolbar
/// stays pinned at the top while the image scrolls in its own area.
pub(crate) fn render_page_image(
    ui: &mut egui::Ui,
    id_salt: (&'static str, &OsStr),
    tex: &egui::TextureHandle,
) {
    let [w, h] = tex.size();
    render_page_image_sized(ui, id_salt, tex, egui::vec2(w as f32, h as f32));
}

/// Same as [`render_page_image`] but paints the texture at an explicit size —
/// used by the PDF zoom (GPU-rescaled display while a sharp re-render is
/// debounced in the background). Zoomed pages are wider than the panel, so
/// this scroll area scrolls BOTH ways and never clamps the size; when the
/// content overflows the viewport the page pans by left-dragging (hand
/// cursor: open palm to grab, closed palm while dragging).
pub(crate) fn render_page_image_sized(
    ui: &mut egui::Ui,
    id_salt: (&'static str, &OsStr),
    tex: &egui::TextureHandle,
    size: egui::Vec2,
) {
    let scroll_h = (ui.available_height() - 40.0).max(120.0);
    let viewport = egui::Rect::from_min_size(
        ui.cursor().min,
        egui::vec2(ui.available_width(), scroll_h),
    );
    let overflows = size.x > viewport.width() + 1.0 || size.y > viewport.height() + 1.0;
    let mut area = egui::ScrollArea::both()
        .id_salt((id_salt.0, id_salt.1))
        .auto_shrink([false, false])
        .max_height(scroll_h)
        // Left-drag pans the viewport when the pointer rests on the page:
        // open palm to grab, closed palm while dragging (egui sets both
        // cursors via on_hover_cursor / on_drag_cursor when drag is enabled).
        .scroll_source(egui::scroll_area::ScrollSource {
            drag: egui::scroll_area::DragScroll::Always,
            ..egui::scroll_area::ScrollSource::default()
        })
        .on_drag_cursor(egui::CursorIcon::Grabbing);
    // The open-palm affordance only makes sense when there is something to
    // pan; a fully visible page keeps the normal arrow cursor.
    if overflows {
        area = area.on_hover_cursor(egui::CursorIcon::Grab);
    }
    area.show(ui, |ui| {
        ui.add(
            egui::Image::new(egui::load::SizedTexture::new(tex, size)).corner_radius(2.0),
        );
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_page_disables_prev_only() {
        assert_eq!(buttons_enabled(0, 5, false), (false, true));
    }

    #[test]
    fn last_page_disables_next_only() {
        assert_eq!(buttons_enabled(4, 5, false), (true, false));
    }

    #[test]
    fn middle_page_enables_both() {
        assert_eq!(buttons_enabled(2, 5, false), (true, true));
    }

    #[test]
    fn busy_disables_both() {
        assert_eq!(buttons_enabled(2, 5, true), (false, false));
    }

    #[test]
    fn empty_count_disables_next() {
        assert_eq!(buttons_enabled(0, 0, false), (false, false));
        assert_eq!(buttons_enabled(0, 1, false), (false, false));
    }
}
