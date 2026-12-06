//! Read-only text preview inside the preview panel.
//!
//! Every file is decoded in full (UTF-8 / UTF-16 BOM / BOM-less UTF-16 /
//! ANSI via content sniffing) and rendered through one per-line virtualized
//! renderer: only the visible lines hit the layout pass, so file size never
//! stalls the UI. Text and fold state are cached per path in egui temp
//! memory.
//!
//! Submodules:
//! - [`loader`]: file reading, encoding detection, display sanitizing, the
//!   `SharedText` cache shared with the markdown preview.
//! - [`highlight`]: syntect syntax resolution and progressive highlighting.
//! - [`render`]: the virtualized renderer and per-path cached layout state.
//! - [`selection`]: the text selection model, pointer-click classification
//!   and the clipboard helpers behind Ctrl+A / Ctrl+C / the context menu.

mod highlight;
mod loader;
mod render;
mod selection;

use eframe::egui;

pub use render::render_text_preview;

pub(crate) use loader::cached_text;

// Focus state mirrored to process-wide atomics so the file list's global
// shortcuts (Ctrl+A select all / Ctrl+C copy file) can yield to the preview.
// Submodules publish the per-frame values through these statics.
static TEXT_PREVIEW_FOCUS: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);
static TEXT_PREVIEW_HAS_SELECTION: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);
/// Screen rect of the whole preview panel (for click-outside focus checks).
static TEXT_PREVIEW_RECT: std::sync::Mutex<Option<egui::Rect>> =
    std::sync::Mutex::new(None);
/// Path of the file whose selection state is cached (click-outside clearing).
static TEXT_PREVIEW_PATH: std::sync::Mutex<Option<std::path::PathBuf>> =
    std::sync::Mutex::new(None);

/// True when the preview text area currently owns the select/copy shortcuts.
pub(crate) fn text_preview_has_focus() -> bool {
    TEXT_PREVIEW_FOCUS.load(std::sync::atomic::Ordering::Relaxed)
}

/// True when the focused preview area has a non-empty selection (Ctrl+C
/// should copy the text, not the selected file).
pub(crate) fn text_preview_has_selection() -> bool {
    TEXT_PREVIEW_HAS_SELECTION.load(std::sync::atomic::Ordering::Relaxed)
}

/// True when the pointer is inside the preview panel's on-screen rect.
pub(crate) fn preview_panel_contains_pointer(ctx: &egui::Context) -> bool {
    let rect = *TEXT_PREVIEW_RECT.lock().unwrap();
    ctx.input(|i| i.pointer.latest_pos())
        .zip(rect)
        .is_some_and(|(p, r)| r.contains(p))
}

/// Drop the preview focus + selection (called on clicks outside the panel,
/// which must return the focus to the main window / active file panel).
pub(crate) fn clear_text_preview_focus(ctx: &egui::Context) {
    use std::sync::atomic::Ordering::Relaxed;
    TEXT_PREVIEW_FOCUS.store(false, Relaxed);
    TEXT_PREVIEW_HAS_SELECTION.store(false, Relaxed);
    let path = TEXT_PREVIEW_PATH.lock().unwrap().clone();
    if let Some(path) = path {
        let id = selection::TextSelection::cache_id(&path);
        ctx.data_mut(|d| {
            if let Some(mut sel) = d.get_temp::<selection::TextSelection>(id) {
                sel.clear();
                d.insert_temp(id, sel);
            }
        });
    }
}

/// Extensions that always get a plain-text preview (read-only). On top of
/// this list, any extension syntect knows (via the embedded defaults plus the
/// MadEdit extras in `syntaxes/`) is previewed as text with highlighting.
pub fn is_text_previewable(ext: &str) -> bool {
    highlight::is_text_previewable(ext)
}

pub(crate) use render::paper_color;
