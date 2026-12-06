//! Shared pagination bar + page-image viewport for the PDF / DOCX previews.

use std::ffi::OsStr;

use eframe::egui;

/// Which pager control the user activated in one frame.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum PagerClick {
    Prev,
    Next,
    OpenViewer,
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
/// own state.
pub(crate) fn render_pager_bar(
    ui: &mut egui::Ui,
    page: usize,
    count: usize,
    busy: bool,
    open_label: &str,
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
    let scroll_h = (ui.available_height() - 40.0).max(120.0);
    egui::ScrollArea::vertical()
        .id_salt((id_salt.0, id_salt.1))
        .auto_shrink([false, false])
        .max_height(scroll_h)
        .show(ui, |ui| {
            ui.add(
                egui::Image::new(tex)
                    .max_width(ui.available_width())
                    .corner_radius(2.0),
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
