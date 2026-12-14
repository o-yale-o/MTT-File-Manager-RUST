//! Win11-Explorer-style inline PDF preview for the right preview panel.
//!
//! Toolbar shows `page / count` with prev/next buttons; the page body is
//! rendered by Pdfium on a background thread and uploaded as an egui texture
//! on completion. State is cached per file path in egui's temp memory.

use std::path::Path as StdPath;

use eframe::egui;

use super::async_job::{JobPoll, PanelJob};
use super::layout::ERROR_COLOR;
use super::pager::{render_page_image, render_pager_bar, PagerClick};
use crate::pdf_viewer::{render_preview_page, PdfPreviewPage};

/// Fixed render width in pixels — crisp enough for a ~1000px panel and for
/// zoomed viewing while keeping render time low.
const RENDER_WIDTH_PX: u32 = 1240;

/// Render width shown while waiting for the background job.
const LOADING_HINT_MIN_HEIGHT: f32 = 200.0;

pub fn is_pdf_previewable(ext: &str) -> bool {
    ext.eq_ignore_ascii_case("pdf")
}

#[derive(Default, Clone)]
struct PdfPanelState {
    page_count: usize,
    /// Zero-based page currently requested/displayed.
    page: usize,
    tex: Option<egui::TextureHandle>,
    /// Page index the cached texture belongs to.
    tex_page: Option<usize>,
    /// Render job in flight.
    job: PanelJob<PdfPreviewPage>,
    failed: Option<String>,
}

impl PdfPanelState {
    fn request_page(&mut self, path: &StdPath, page: usize) {
        let path_buf = path.to_path_buf();
        self.failed = None;
        self.job.spawn("pdf-preview", "PDF", move || {
            render_preview_page(&path_buf, page, RENDER_WIDTH_PX)
        });
    }
}

pub fn render_pdf_preview(ui: &mut egui::Ui, ctx: &egui::Context, path: &StdPath) {
    // Cache id includes (mtime, size): same-named files overwritten in place
    // must re-render (see file_stamp.rs).
    let id = super::file_stamp::stamped_id("pdf_preview_cache", path);
    let mut state: PdfPanelState = ctx.data_mut(|d| d.get_temp(id).unwrap_or_default());

    // Harvest finished render jobs.
    match state.job.poll(ctx) {
        JobPoll::Ready(result) => {
            let image = egui::ColorImage::from_rgba_unmultiplied(
                [result.width as usize, result.height as usize],
                &result.pixels,
            );
            let tex = ctx.load_texture("pdf_preview_page", image, egui::TextureOptions::LINEAR);
            state.tex = Some(tex);
            state.tex_page = Some(result.page_index);
            state.page_count = result.page_count;
            state.page = result.page_index;
            state.failed = None;
        }
        JobPoll::Failed(err) => {
            state.failed = Some(err);
        }
        JobPoll::Pending => {}
    }

    // Kick off the initial render.
    if state.tex.is_none() && !state.job.is_busy() && state.failed.is_none() {
        state.request_page(path, state.page);
    }

    render_toolbar(ui, &mut state, path);

    ui.add_space(6.0);

    if let Some(err) = &state.failed {
        ui.colored_label(ERROR_COLOR, err);
    } else {
        match (&state.tex, state.tex_page) {
            (Some(tex), Some(tex_page)) if tex_page == state.page => {
                render_page_image(ui, ("pdf_preview_scroll", path.as_os_str()), tex);
            }
            _ => {
                let min = egui::vec2(ui.available_width(), LOADING_HINT_MIN_HEIGHT);
                ui.allocate_exact_size(min, egui::Sense::hover());
                ui.add(egui::Spinner::new().size(28.0));
                ui.label(
                    egui::RichText::new(rust_i18n::t!("preview.pdf_rendering").to_string())
                        .small(),
                );
                ctx.request_repaint_after(std::time::Duration::from_millis(50));
            }
        }
    }

    // Persist back (single exit — never lose the in-flight job or the error).
    ctx.data_mut(|d| d.insert_temp(id, state));
}

fn render_toolbar(ui: &mut egui::Ui, state: &mut PdfPanelState, path: &StdPath) {
    let busy = state.job.is_busy();
    match render_pager_bar(
        ui,
        state.page,
        state.page_count,
        busy,
        &rust_i18n::t!("preview.pdf_open_viewer"),
    ) {
        Some(PagerClick::Prev) => {
            state.page = state.page.saturating_sub(1);
            state.request_page(path, state.page);
        }
        Some(PagerClick::Next) => {
            state.page += 1;
            state.request_page(path, state.page);
        }
        Some(PagerClick::OpenViewer) => {
            crate::pdf_viewer::open_pdf_viewer(path.to_path_buf());
        }
        None => {}
    }
}
