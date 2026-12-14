//! Markdown preview rendered with `egui_commonmark` (same engine family as
//! MadEdit's in-app preview). Relative image paths are rewritten to absolute
//! `file:///` URIs against the .md file's directory before rendering.
//!
//! Submodules:
//! - [`pipeline`]: the text transform chain (image-path rewriting, HTML
//!   `<img>` conversion, paragraph-tag cleanup, image-line merging) and the
//!   egui_commonmark render pass.
//! - [`mermaid`]: splitting ` ```mermaid ` blocks out of the document and
//!   rendering them as diagrams (fermaid → SVG → raster).

mod mermaid;
mod pipeline;

use std::path::Path as StdPath;

use eframe::egui;

use crate::ui::preview_panel::text_preview;

/// Extensions that get the rich Markdown preview.
pub fn is_markdown_previewable(ext: &str) -> bool {
    matches!(ext.to_ascii_lowercase().as_str(), "md" | "markdown" | "mdown" | "mkd")
}

/// Win11-Explorer-style: show the markdown read-only on the paper color.
pub fn render_markdown_preview(ui: &mut egui::Ui, path: &StdPath) {
    // Reuse the text preview loader (encoding detection + cache).
    let raw = text_preview::cached_text(ui.ctx(), path);
    let dark_mode = ui.visuals().dark_mode;
    let avail_width = (ui.available_width() - 16.0).max(200.0);
    let pieces = mermaid::split_mermaid(&raw.text);
    let cache = pipeline::render_markdown(ui, path, &raw.text, &pieces, dark_mode, avail_width);
    // CRITICAL ORDER (MadEdit: "載入器要後裝，egui 會先問後裝的載入器"):
    // egui_commonmark installs the built-in egui_extras loaders INSIDE its
    // render call, so our universal loader must be installed AFTER `show` to
    // become the most recently added — egui asks most-recent loaders first.
    // Installed before, it would never be consulted and every image with a
    // `#fragment` or query string would show as a broken-image warning.
    super::remote_svg_loader::PreviewImageLoader::install(ui.ctx());

    // Stamp in the id: a same-named overwritten file starts a fresh render
    // cache instead of reusing stale layout state (see file_stamp.rs).
    let id = super::file_stamp::stamped_id("md_preview_cache", path);
    ui.ctx().data_mut(|d| d.insert_temp(id, cache));
}

#[cfg(test)]
mod smoke_tests {
    use super::*;
    use eframe::egui::{Context, RawInput, Vec2};

    /// Headless smoke test: a table, an image reference (a data: URI so no
    /// real file is needed) and a mermaid fence render through the full
    /// pipeline for 3 frames without panicking. Background loaders
    /// (DiagramLoader / image loaders) may still be in the "loading" state
    /// after 3 frames — that path is exactly what this covers; the assertion
    /// must not depend on loading having finished.
    #[test]
    fn renders_tables_images_and_mermaid_for_three_frames_without_panicking() {
        let dir = std::env::temp_dir().join(format!(
            "mtt-md-smoke-{}-{}",
            line!(),
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("smoke.md");
        let md = concat!(
            "| a | b |\n|---|---|\n| 1 | 2 |\n\n",
            "![pic](data:image/png;base64,iVBORw0KGgo=)\n\n",
            "```mermaid\ngraph LR\n  A-->B\n```\n",
        );
        std::fs::write(&path, md).unwrap();

        let ctx = Context::default();
        let mut t = 0.0f64;
        for _ in 0..3 {
            t += 0.05;
            let input = RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    Vec2::new(400.0, 800.0),
                )),
                time: Some(t),
                ..Default::default()
            };
            let p = path.clone();
            let _ = ctx.run_ui(input, |ui| {
                super::render_markdown_preview(ui, &p);
            });
        }
        // The context must still be alive and queryable after 3 frames: the
        // render cache must have been stored for this path (baseline order:
        // stored AFTER the loader install). The cache id is STAMPED
        // ((path, mtime, size) — see file_stamp.rs), matching what the
        // pipeline actually persists.
        let cache_id = super::super::file_stamp::stamped_id("md_preview_cache", &path);
        type MdCache = std::sync::Arc<std::sync::Mutex<egui_commonmark::CommonMarkCache>>;
        let cached = ctx.data(|d| d.get_temp::<MdCache>(cache_id));
        assert!(cached.is_some(), "render cache was not persisted after 3 frames");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
