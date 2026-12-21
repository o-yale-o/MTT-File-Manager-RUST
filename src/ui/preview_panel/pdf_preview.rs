//! Win11-Explorer-style inline PDF preview for the right preview panel.
//!
//! Toolbar shows `page / count` with prev/next buttons plus zoom controls;
//! the page body is rendered by Pdfium on a background thread and uploaded as
//! an egui texture on completion. State is cached per file path in egui's
//! temp memory.
//!
//! Zoom follows a three-layer, performance-first design (ported from
//! MadEdit's pdfpreview.rs): wheel/buttons change the `zoom` state instantly
//! → the cached texture is GPU-rescaled to the zoomed size (zero cost) → a
//! 250 ms debounce later one background re-render at the target width swaps
//! in the sharp image. Zoom never triggers an immediate re-render.

use std::path::Path as StdPath;
use std::time::{Duration, Instant};

use eframe::egui;

use super::async_job::{JobPoll, PanelJob};
use super::layout::ERROR_COLOR;
use super::pager::{render_page_image_sized, render_pager_bar, PagerClick};
use crate::pdf_viewer::{render_preview_page, PdfPreviewPage};

/// Base render width in pixels (zoom 1.0). Crisp enough for a ~1000px panel
/// while keeping render time low.
const RENDER_WIDTH_PX: u32 = 1240;

/// Zoom changes are debounced: the texture is rescaled by the GPU immediately
/// and the sharp re-render at the target width starts once the wheel settles.
const ZOOM_DEBOUNCE: Duration = Duration::from_millis(250);
/// Smallest render width (device px). The upper clamp also guards the texture
/// against exceeding the adapter's `max_texture_side`.
const MIN_RENDER_WIDTH: f32 = 240.0;
/// Wheel zoom step per notch (±25%).
const ZOOM_STEP: f32 = 1.25;
/// egui smooth-scroll points per wheel notch (approximate; only used to
/// convert hover-wheel deltas into zoom steps).
const WHEEL_NOTCH_POINTS: f32 = 40.0;

/// Render width shown while waiting for the background job.
const LOADING_HINT_MIN_HEIGHT: f32 = 200.0;

/// Device-pixel width for a zoom level, clamped into the safe range. The
/// 0.9 factor keeps headroom below the adapter's texture limit; the upper
/// bound never drops below the floor so `clamp` stays valid even for an
/// absurdly small adapter limit (f32::clamp panics when min > max).
pub(crate) fn target_width(zoom: f32, max_texture_side: u32) -> u32 {
    let hi = (max_texture_side.max(1) as f32 * 0.9).max(MIN_RENDER_WIDTH);
    (RENDER_WIDTH_PX as f32 * zoom)
        .clamp(MIN_RENDER_WIDTH, hi)
        .round() as u32
}

/// Zoom percentage shown in the toolbar (100% = the base render width).
pub(crate) fn zoom_percent(zoom: f32) -> i32 {
    (zoom * 100.0).round().max(1.0) as i32
}

pub fn is_pdf_previewable(ext: &str) -> bool {
    ext.eq_ignore_ascii_case("pdf")
}

#[derive(Clone)]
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
    /// Zoom factor relative to the base render width (1.0 = 1240 px).
    zoom: f32,
    /// Device width the cached texture was rendered at (0 = nothing cached).
    /// The actual value may have been clamped, so it is recorded from the
    /// render result instead of the requested target.
    rendered_width: u32,
    /// When the zoom last changed; the debounced re-render waits for it to
    /// settle.
    zoom_changed: Option<Instant>,
    /// Adapter texture limit, refreshed every frame from egui.
    max_texture_side: u32,
    /// Fractional plain-wheel accumulation while the pointer hovers the page
    /// body (a notch ≈ 40 egui points; whole notches drive zoom steps).
    zoom_wheel_accum: f32,
}

impl Default for PdfPanelState {
    fn default() -> Self {
        Self {
            page_count: 0,
            page: 0,
            tex: None,
            tex_page: None,
            job: Default::default(),
            failed: None,
            zoom: 1.0,
            rendered_width: 0,
            zoom_changed: None,
            // Sane default until egui reports the real adapter limit.
            max_texture_side: 8192,
            zoom_wheel_accum: 0.0,
        }
    }
}

impl PdfPanelState {
    fn request_page(&mut self, path: &StdPath, page: usize) {
        let path_buf = path.to_path_buf();
        self.failed = None;
        self.zoom_changed = None;
        let width = target_width(self.zoom, self.max_texture_side);
        let max_texture_side = self.max_texture_side;
        self.job.spawn("pdf-preview", "PDF", move || {
            render_preview_page(&path_buf, page, width, max_texture_side)
        });
    }

    /// Applies one wheel notch / toolbar step of zoom. Pure state change: the
    /// display rescale and the debounced re-render follow in the next frames.
    fn zoom_step(&mut self, grow: bool) {
        let z = if grow {
            self.zoom * ZOOM_STEP
        } else {
            self.zoom / ZOOM_STEP
        };
        self.set_zoom(z);
    }

    /// Sets the zoom, clamped so the render width stays inside the safe
    /// range (same panic guard as `target_width`).
    fn set_zoom(&mut self, zoom: f32) {
        let min_zoom = MIN_RENDER_WIDTH / RENDER_WIDTH_PX as f32;
        let max_zoom = ((self.max_texture_side.max(1) as f32 * 0.9) / RENDER_WIDTH_PX as f32)
            .max(min_zoom);
        let clamped = zoom.clamp(min_zoom, max_zoom);
        if (clamped - self.zoom).abs() > f32::EPSILON {
            self.zoom = clamped;
            self.zoom_changed = Some(Instant::now());
        }
    }
}

pub fn render_pdf_preview(ui: &mut egui::Ui, ctx: &egui::Context, path: &StdPath) {
    // Cache id includes (mtime, size): same-named files overwritten in place
    // must re-render (see file_stamp.rs).
    let id = super::file_stamp::stamped_id("pdf_preview_cache", path);
    let max_texture_side = ctx.input(|i| i.max_texture_side) as u32;
    let mut state: PdfPanelState = ctx.data_mut(|d| d.get_temp(id).unwrap_or_default());
    state.max_texture_side = max_texture_side;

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
            // Record the ACTUAL rasterized width — it may have been clamped.
            state.rendered_width = result.width;
        }
        JobPoll::Failed(err) => {
            state.failed = Some(err);
        }
        JobPoll::Pending => {}
    }

    // ① Page navigation / first show: render right away (request_page already
    //    uses the zoomed target width).
    // ② Zoomed but the sharp image is not there yet: wait for the wheel to
    //    settle (debounce), then re-render at the target width — the GPU keeps
    //    showing the rescaled texture meanwhile.
    // ③ Otherwise: leave the state alone.
    let width_stale = state.rendered_width != target_width(state.zoom, max_texture_side);
    if state.tex_page != Some(state.page) && !state.job.is_busy() && state.failed.is_none() {
        state.request_page(path, state.page);
    } else if width_stale
        && state.tex_page == Some(state.page)
        && !state.job.is_busy()
        && state.failed.is_none()
    {
        let settled = state
            .zoom_changed
            .is_none_or(|t| t.elapsed() >= ZOOM_DEBOUNCE);
        if settled {
            state.request_page(path, state.page);
        } else {
            ctx.request_repaint();
        }
    }

    render_toolbar(ui, &mut state, path);

    ui.add_space(6.0);

    // Wheel focus: while the pointer rests over the page body, the wheel
    // belongs to the preview — plain wheel zooms (one step per ~40-point
    // notch), the scroll is suppressed so the page does NOT scroll under the
    // wheel. Clicking is not required. `over` and the scroll take are computed
    // BEFORE any `ctx.input*` closure body calls ui methods — re-entering the
    // internal egui lock panics and can poison it for background threads.
    let body_rect = egui::Rect::from_min_max(ui.cursor().left_top(), ui.max_rect().right_bottom());
    let over = ui.rect_contains_pointer(body_rect);
    if over {
        let delta_y = ctx.input_mut(|i| {
            let delta = i.smooth_scroll_delta.y;
            i.smooth_scroll_delta = egui::Vec2::ZERO;
            delta
        });
        state.zoom_wheel_accum += delta_y;
        while state.zoom_wheel_accum.abs() >= WHEEL_NOTCH_POINTS {
            let grow = state.zoom_wheel_accum > 0.0;
            state.zoom_wheel_accum -=
                (state.zoom_wheel_accum.signum()) * WHEEL_NOTCH_POINTS;
            state.zoom_step(grow);
        }
    } else {
        state.zoom_wheel_accum = 0.0;
    }
    // Ctrl+wheel / trackpad pinch arrive as egui's `zoom_delta` and zoom the
    // same way while hovering (they never scroll the page anyway).
    let zoom_delta = ctx.input(|i| if over { i.zoom_delta() } else { 1.0 });
    if zoom_delta != 1.0 {
        state.zoom_step(zoom_delta > 1.0);
    }
    // Register wheel focus for next frame: the view-mode shortcut handler
    // (which runs BEFORE the panels each frame) takes and clears this flag,
    // so Ctrl+wheel here zooms instead of cycling the view mode.
    if over {
        ctx.data_mut(|d| {
            d.insert_temp(egui::Id::new("pdf_preview_wheel_capture"), true);
        });
    }

    if let Some(err) = &state.failed {
        ui.colored_label(ERROR_COLOR, err);
    } else {
        match (&state.tex, state.tex_page) {
            (Some(tex), Some(tex_page)) if tex_page == state.page => {
                // Display at the zoomed size immediately: the cached texture
                // is GPU-rescaled until the debounced sharp re-render
                // replaces it. Zoom anchors at the 100% FITTED width — the
                // base render (1240 px) is wider than the panel, so at 100%
                // the page displays panel-fitted; without this anchor the
                // old `max_width` clamp swallowed every zoom-in step.
                let panel_width = ui.available_width();
                let [tex_w, tex_h] = tex.size();
                let rendered = state.rendered_width.max(1) as f32;
                // Uniform display factor: fit-to-panel at 100% × zoom, where
                // zoom = target width / actually rendered width.
                let fit_ratio = panel_width.min(rendered) / rendered;
                let zoom_ratio =
                    target_width(state.zoom, state.max_texture_side) as f32 / rendered;
                let factor = fit_ratio * zoom_ratio;
                let size = egui::vec2(tex_w as f32 * factor, tex_h as f32 * factor);
                render_page_image_sized(ui, ("pdf_preview_scroll", path.as_os_str()), tex, size);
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
    let zoom_percent_label = zoom_percent(state.zoom);
    let action = render_pager_bar(
        ui,
        state.page,
        state.page_count,
        busy,
        &rust_i18n::t!("preview.pdf_open_viewer"),
        Some(zoom_percent_label),
    );
    match action {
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
        Some(PagerClick::ZoomIn) => state.zoom_step(true),
        Some(PagerClick::ZoomOut) => state.zoom_step(false),
        Some(PagerClick::ZoomReset) => state.set_zoom(1.0),
        None => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn target_width_clamps_zoom_into_safe_range() {
        // 1.0 keeps the base render width; small zooms floor out at 240 px;
        // huge zooms stay below the adapter texture limit.
        assert_eq!(target_width(1.0, 8192), RENDER_WIDTH_PX);
        assert_eq!(target_width(0.01, 8192), 240);
        assert_eq!(target_width(100.0, 8192), 7373);
        // A tiny adapter limit still yields a usable width (no clamp panic).
        assert_eq!(target_width(1.0, 256), 240);
    }

    #[test]
    fn zoom_percent_rounds_to_positive_ints() {
        assert_eq!(zoom_percent(1.0), 100);
        assert_eq!(zoom_percent(1.25), 125);
        assert_eq!(zoom_percent(0.25), 25);
        assert_eq!(zoom_percent(0.001), 1);
    }
}
