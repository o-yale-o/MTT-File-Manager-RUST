//! Win11-style graphic PLT preview: parse the HPGL text and rasterize the
//! pen strokes into a bitmap (same pipeline shape as the SVG preview).
//! Parsing + rasterization run on a background thread via [`PanelJob`];
//! only `ctx.load_texture` happens on the UI thread.
//!
//! Fallback contract (decided requirement): the graphic path is attempted
//! only when the content sniffs as HPGL. Any graphic failure — parse error,
//! no strokes, file too large, render watchdog timeout — returns
//! [`PltOutcome::Fallback`] with a short notice, and the router falls back
//! to the full pre-feature MaybeText path (what the file did before this
//! feature existed), showing the notice at the top.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use eframe::egui;

use super::async_job::{JobPoll, PanelJob};
use super::text_kind;
use hpgl::{PltError, looks_like_hpgl, parse_hpgl};
use raster::rasterize;

/// Files above this are refused before reading (PLT is ASCII; 50 MB of
/// plotter commands is pathological).
const MAX_FILE_BYTES: u64 = 50 * 1024 * 1024;
/// Watchdog: abandon a render stuck > 20 s (mirrors the DOCX panel).
const RENDER_WATCHDOG: Duration = Duration::from_secs(20);

mod hpgl;
mod raster;

/// Session cache entry type for the `.plt` content sniff.
type SniffCache = Mutex<HashMap<PathBuf, (u64, u64, bool)>>;

/// Result of one `render_plt_preview` frame.
pub(crate) enum PltOutcome {
    /// The graphic preview owns the panel (texture shown or job in flight).
    Rendered,
    /// The graphic path failed; the router must fall back to the full
    /// MaybeText path and show this notice line at the top of the panel.
    Fallback(String),
}

#[derive(Default, Clone)]
struct PltPanelState {
    tex: Option<egui::TextureHandle>,
    job: PanelJob<Arc<egui::ColorImage>>,
    /// Some = graphic path failed permanently for this file (no retry).
    failed: Option<String>,
}

/// Session cache for the `.plt` content sniff: (mtime secs, size, verdict).
fn sniff_cache() -> &'static SniffCache {
    static CACHE: OnceLock<SniffCache> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// True when the `.plt` file content is really HPGL plotter text (not a
/// Tecplot binary or a gnuplot / matplotlib script sharing the extension).
/// Reads at most [`text_kind::SAMPLE_MAX`] bytes, cached per
/// (path, mtime, size) — the UI thread never reads more than one sample.
pub(crate) fn content_looks_like_hpgl(path: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let size = meta.len();
    let key = path.to_path_buf();
    if let Ok(cache) = sniff_cache().lock()
        && let Some((cached_mtime, cached_size, verdict)) = cache.get(&key)
        && *cached_mtime == mtime
        && *cached_size == size
    {
        return *verdict;
    }
    let verdict = match text_kind::read_sample(path) {
        Some(sample) => looks_like_hpgl(&sample),
        None => false,
    };
    if let Ok(mut cache) = sniff_cache().lock() {
        cache.insert(key, (mtime, size, verdict));
    }
    verdict
}

/// Render the `.plt` preview panel (background parse + raster, cached per
/// path in egui temp storage). Errors are never drawn here: they come back
/// as [`PltOutcome::Fallback`] so the router can degrade to the MaybeText
/// path with a notice.
pub(crate) fn render_plt_preview(
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    path: &Path,
) -> PltOutcome {
    // Cache id includes (mtime, size): same-named files overwritten in place
    // must re-render (see file_stamp.rs).
    let id = super::file_stamp::stamped_id("plt_preview_cache", path);
    let mut state: PltPanelState = ctx.data_mut(|d| d.get_temp(id).unwrap_or_default());

    // Harvest finished renders (non-blocking).
    match state.job.poll(ctx) {
        JobPoll::Ready(image) => {
            let tex = ctx.load_texture(
                "plt_preview",
                (*image).clone(),
                egui::TextureOptions::LINEAR,
            );
            state.tex = Some(tex);
            state.failed = None;
        }
        JobPoll::Failed(err) => {
            state.failed = Some(err);
        }
        JobPoll::Pending => {}
    }

    // Watchdog: abandon a job stuck > 20 s; the orphan thread finishes on
    // its own harmlessly and the panel degrades via Fallback.
    if state.job.is_busy()
        && let Some(elapsed) = state.job.elapsed()
        && elapsed > RENDER_WATCHDOG
    {
        log::warn!(
            "[PltPreview] render watchdog timeout for {}",
            path.display()
        );
        state.failed = Some(rust_i18n::t!("preview.plt_timeout").to_string());
        state.job.abandon();
    }

    if state.tex.is_none() && !state.job.is_busy() && state.failed.is_none() {
        request_render(&mut state, ctx, path);
    }

    let outcome = if let Some(notice) = &state.failed {
        PltOutcome::Fallback(notice.clone())
    } else {
        // Texture or in-flight job: the graphic path owns the panel.
        ui.vertical_centered(|ui| {
            if let Some(tex) = &state.tex {
                egui::Frame::NONE
                    .fill(egui::Color32::WHITE)
                    .inner_margin(egui::Margin::same(6))
                    .corner_radius(4.0)
                    .show(ui, |ui| {
                        ui.add(
                            egui::Image::new(tex)
                                .max_width(ui.available_width())
                                .corner_radius(2.0),
                        );
                    });
            } else {
                ui.add_space(30.0);
                ui.spinner();
                ui.ctx().request_repaint_after(Duration::from_millis(50));
            }
        });
        PltOutcome::Rendered
    };

    ctx.data_mut(|d| d.insert_temp(id, state));
    outcome
}

fn request_render(state: &mut PltPanelState, ctx: &egui::Context, path: &Path) {
    // Refuse oversized files without reading them.
    match std::fs::metadata(path) {
        Ok(meta) if meta.len() > MAX_FILE_BYTES => {
            state.failed = Some(rust_i18n::t!("preview.plt_too_large").to_string());
            return;
        }
        Ok(_) => {}
        Err(e) => {
            state.failed = Some(format!("{}: {e}", rust_i18n::t!("preview.plt_invalid")));
            return;
        }
    }
    // Texture-side cap must be read on the UI thread and moved into the job.
    let max_side = ctx.input(|i| i.max_texture_side).min(4096);
    let path_buf = path.to_path_buf();
    state
        .job
        .spawn("plt-preview", "PLT", move || render(&path_buf, max_side));
}

/// Background worker: read → parse → rasterize.
fn render(path: &Path, max_side: usize) -> Result<Arc<egui::ColorImage>, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let invalid = |detail: String| format!("{}: {detail}", rust_i18n::t!("preview.plt_invalid"));
    let text = std::str::from_utf8(&bytes).map_err(|e| invalid(e.to_string()))?;
    let drawing = parse_hpgl(text).map_err(|e| {
        let detail = match e {
            PltError::NotHpgl => "no HPGL commands found".to_string(),
            PltError::TooManyPoints => "too many strokes / points".to_string(),
            PltError::Malformed(detail) => detail,
        };
        invalid(detail)
    })?;
    if drawing.bbox.is_none() || drawing.strokes.is_empty() {
        return Err(rust_i18n::t!("preview.plt_no_strokes").to_string());
    }
    rasterize(&drawing, max_side)
        .map(Arc::new)
        .ok_or_else(|| rust_i18n::t!("preview.plt_no_strokes").to_string())
}
