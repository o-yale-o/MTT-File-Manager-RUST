//! DOCX inline preview for the right preview panel: renders pages with the
//! BetterOffice raster pipeline (same engine as the standalone docx viewer)
//! on a background thread, with a Win11-style `page/total ◀▶` pager.
//!
//! The renderer (parse + fonts + layout) is expensive to build, so exactly
//! one open document is kept in a process-wide slot and reused across page
//! turns; switching files replaces it.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use eframe::egui;

use super::async_job::{JobPoll, PanelJob};
use super::layout::ERROR_COLOR;
use super::pager::{render_page_image, render_pager_bar, PagerClick};
use crate::docx_viewer::{DocxPagePixels, DocxRenderer};

/// Process-wide cache of the most recently opened renderer (single slot).
/// The entry also carries the file's (mtime ns, size) stamp: a same-named
/// file overwritten in place must reopen, not reuse the stale document
/// model (see file_stamp.rs).
static DOCX_RENDERER: Mutex<Option<(PathBuf, (u64, u64), Arc<Mutex<DocxRenderer>>)>> =
    Mutex::new(None);

/// Returns a shared renderer for `path`, (re)opening when the slot holds a
/// different document OR a stale copy of the same-named file. The returned
/// guard serializes page renders.
fn shared_renderer(path: &Path) -> Result<Arc<Mutex<DocxRenderer>>, String> {
    let mut slot = DOCX_RENDERER.lock().unwrap();
    let stamp = super::file_stamp::file_stamp(path);
    if let Some((cached_path, cached_stamp, renderer)) = slot.as_ref() {
        if cached_path == path && Some(*cached_stamp) == stamp {
            return Ok(Arc::clone(renderer));
        }
    }
    let renderer = Arc::new(Mutex::new(
        DocxRenderer::open(path).map_err(|e| format!("open failed: {e}"))?,
    ));
    // `stamp` is Some here (open succeeded ⇒ the file is stat'able); fall
    // back to the zero stamp so the slot stays usable for stat-less cases.
    let stored = stamp.unwrap_or((0, 0));
    *slot = Some((path.to_path_buf(), stored, Arc::clone(&renderer)));
    Ok(renderer)
}

struct PageResult {
    image: Arc<egui::ColorImage>,
    page_count: usize,
    page_index: usize,
}

fn render_page(
    path: &Path,
    page_index: usize,
) -> Result<PageResult, String> {
    let renderer = shared_renderer(path)?;
    let mut guard = renderer.lock().unwrap();
    let page_count = guard.page_sizes().len();
    let page: DocxPagePixels = guard.render_page(page_index)?;
    drop(guard);
    let image = egui::ColorImage::from_rgba_unmultiplied(
        [page.width, page.height],
        &page.rgba,
    );
    Ok(PageResult {
        image: Arc::new(image),
        page_count,
        page_index: page.page_index,
    })
}

#[derive(Default, Clone)]
struct DocxPanelState {
    page_count: usize,
    page: usize,
    tex: Option<egui::TextureHandle>,
    tex_page: Option<usize>,
    job: PanelJob<PageResult>,
    failed: Option<String>,
}

impl DocxPanelState {
    fn request_page(&mut self, path: &Path, page: usize) {
        let path_buf = path.to_path_buf();
        self.failed = None;
        self.job.spawn("docx-preview", "docx", move || {
            render_page(&path_buf, page)
        });
        log::info!("[DocxPreview] fetch started for {}", path.display());
    }
}

pub fn is_docx_previewable(ext: &str) -> bool {
    ext.eq_ignore_ascii_case("docx")
}

pub fn render_docx_preview(ui: &mut egui::Ui, ctx: &egui::Context, path: &Path) {
    // Cache id includes (mtime, size): same-named files overwritten in place
    // must re-render (see file_stamp.rs).
    let id = super::file_stamp::stamped_id("docx_preview_cache", path);
    let mut state: DocxPanelState = ctx.data_mut(|d| d.get_temp(id).unwrap_or_default());

    // Capture the fetch start time before poll clears it on completion.
    let fetch_elapsed = state.job.elapsed();

    // Poll the in-flight render.
    match state.job.poll(ctx) {
        JobPoll::Ready(result) => {
            let tex = ctx.load_texture("docx_preview_page", (*result.image).clone(), egui::TextureOptions::LINEAR);
            state.tex = Some(tex);
            state.tex_page = Some(result.page_index);
            state.page_count = result.page_count;
            state.page = result.page_index;
            state.failed = None;
            log::info!(
                "[DocxPreview] page {} ready in {:?}",
                result.page_index + 1,
                fetch_elapsed.unwrap_or_default()
            );
        }
        JobPoll::Failed(err) => {
            state.failed = Some(err);
        }
        JobPoll::Pending => {}
    }

    // Watchdog: abandon a fetch stuck >20 s (pathological documents can hang
    // the BetterOffice layout indefinitely); the orphan thread finishes on
    // its own harmlessly and the panel recovers.
    const DOCX_RENDER_WATCHDOG: std::time::Duration = std::time::Duration::from_secs(20);
    if state.job.is_busy() {
        if let Some(elapsed) = state.job.elapsed() {
            if elapsed > DOCX_RENDER_WATCHDOG {
                log::warn!("[DocxPreview] render watchdog timeout for {}", path.display());
                state.failed = Some(
                    rust_i18n::t!("preview.docx_render_timeout").to_string(),
                );
                state.job.abandon();
            }
        }
    }

    if state.tex.is_none() && !state.job.is_busy() && state.failed.is_none() {
        state.request_page(path, state.page);
    }

    // Pager toolbar.
    match render_pager_bar(
        ui,
        state.page,
        state.page_count,
        state.job.is_busy(),
        &rust_i18n::t!("preview.docx_open_viewer"),
        None,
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
            crate::docx_viewer::open_docx_viewer(path.to_path_buf());
        }
        // DOCX has no zoom controls (None passed) — zoom clicks unreachable.
        Some(_) => {}
        None => {}
    }

    ui.add_space(6.0);

    if let Some(err) = &state.failed {
        ui.colored_label(ERROR_COLOR, err);
    } else {
        match (&state.tex, state.tex_page) {
            (Some(tex), Some(tex_page)) if tex_page == state.page => {
                render_page_image(ui, ("docx_preview_scroll", path.as_os_str()), tex);
            }
            _ => {
                ui.add_space(30.0);
                ui.add(egui::Spinner::new().size(28.0));
                ui.label(
                    egui::RichText::new(rust_i18n::t!("preview.pdf_rendering").to_string())
                        .small(),
                );
                ctx.request_repaint_after(std::time::Duration::from_millis(50));
            }
        }
    }

    // Persist the panel state (single exit). Losing this would drop the
    // in-flight job and the error flag, leaving the panel stuck on its
    // spinner forever.
    ctx.data_mut(|d| d.insert_temp(id, state));
}
