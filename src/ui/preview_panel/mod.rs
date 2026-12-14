pub mod actions;
mod async_job;
mod drive_details;
mod kind;
mod layout;
mod pager;
mod plt_preview;
pub mod fallback_renderer;
pub mod file_info_table;
pub mod image_preview;
pub mod markdown_preview;
pub mod docx_preview;
pub mod pdf_preview;
pub mod remote_svg_loader;
pub mod svg_preview;
mod viewer_launch;
pub mod xlsx_preview;
pub mod text_preview;
mod fold;
mod file_stamp;
mod text_kind;
pub mod utils;
pub mod video_preview;

use crate::domain::file_entry::FileEntry;
use crate::infrastructure::windows::MediaMetadata;
use crate::ui::components::MediaPreview;
use crate::ui::icon_loader::IconLoader;
use crate::ui::svg_icons::SvgIconManager;
use eframe::egui;

pub use actions::{PreviewPanelAction, PREVIEW_MAX_HEIGHT};
use fallback_renderer::render_fallback;
use file_info_table::render_file_info_table;
use image_preview::{render_gif_preview, render_texture_with_overlay};
use kind::{classify_preview, PreviewKind};
use video_preview::{render_media_launcher, render_video_preview};

#[allow(clippy::too_many_arguments)]
pub fn render_preview_panel(
    ui: &mut egui::Ui,
    file: &FileEntry,
    multi_selection_count: usize,
    multi_selection_size: crate::app::folder_size_state::SelectionSizeSummary,
    selected_thumbnail: Option<&egui::TextureHandle>,
    selected_gif: Option<&mut crate::ui::components::media_preview::GifPlayer>,
    media_preview: Option<&mut MediaPreview>,
    metadata: Option<&MediaMetadata>,
    texture_cache_peek: Option<egui::TextureHandle>, // Output of cache.peek
    folder_preview_peek: Option<egui::TextureHandle>, // Output of folder preview cache
    is_folder_preview_loading: bool,
    is_metadata_loading: bool,
    folder_summary: Option<crate::app::folder_size_state::FolderContentSummary>,
    is_folder_size_loading: bool,
    is_folder_size_failed: bool,
    is_folder_size_suspended: bool,
    live_file_size_cache: &mut crate::app::live_file_size::LiveFileSizeCache,
    live_file_size_loading: &mut crate::app::live_file_size::ActiveLiveFileSizeRequests,
    live_file_size_req_sender: &std::sync::mpsc::Sender<
        crate::app::live_file_size::LiveFileSizeRequest,
    >,
    file_hash_status: Option<Result<String, String>>,
    is_file_hash_loading: bool,
    is_recycle_bin_view: bool,
    item_icon_loader: &mut IconLoader,
    svg_manager: &mut SvgIconManager,
    frame: Option<&eframe::Frame>,
    is_owner: bool,
    is_failed: bool,
    tag_color: Option<egui::Color32>,
    tag_folder_count: Option<usize>,
    tag_file_count: Option<usize>,
    computer_storage: Option<(u64, u64)>,
    file_version_rows: Option<&[(String, String)]>,
    is_file_version_loading: bool,
) -> Option<PreviewPanelAction> {
    // Metadata is processed asynchronously; when it arrives, metadata will be Some(...)
    let mut action = None;

    // Check if this is a playable media file for MPV
    let extension = file
        .path
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or("");
    let is_video = crate::infrastructure::windows::is_video_extension(extension);
    let is_audio = crate::infrastructure::windows::is_audio_extension(extension);
    let is_playable_media = is_video || is_audio;

    // === MULTI-SELECTION VIEW ===
    if multi_selection_count > 1 {
        ui.vertical_centered(|ui| {
            ui.add_space(40.0);

            // Multiple Items Icon (Stack)
            if let Some(tex) = svg_manager.get_icon(ui.ctx(), "copy", 128, [180, 180, 180, 255]) {
                ui.add(egui::Image::new(&tex).max_size(egui::vec2(128.0, 128.0)));
            } else {
                ui.label(egui::RichText::new("📄").size(64.0));
            }

            ui.add_space(20.0);
            ui.label(
                egui::RichText::new(
                    rust_i18n::t!("preview.items_selected", count = multi_selection_count)
                        .to_string(),
                )
                .strong()
                .size(18.0),
            );
            ui.add_space(6.0);
            let mut total_size_text =
                crate::infrastructure::windows::format_size(multi_selection_size.total_size);
            if multi_selection_size.pending_folders > 0 {
                total_size_text = selection_size_text(
                    &total_size_text,
                    rust_i18n::t!("file_info.calculating"),
                );
                ui.spinner();
            }
            if multi_selection_size.unavailable_items > 0 {
                total_size_text = selection_size_text(
                    &total_size_text,
                    rust_i18n::t!("file_info.unavailable"),
                );
            }
            if multi_selection_size.suspended_folders > 0 {
                total_size_text = selection_size_text(
                    &total_size_text,
                    rust_i18n::t!("file_info.size_suspended_deletion"),
                );
            }
            ui.label(
                egui::RichText::new(
                    rust_i18n::t!("preview.total_size", size = total_size_text).to_string(),
                )
                .size(14.0),
            );
            ui.add_space(10.0);
            ui.label(
                egui::RichText::new(rust_i18n::t!("preview.select_item").to_string())
                    .color(egui::Color32::GRAY),
            );
        });
        return None;
    }

    // Extension used by the preview branches below. Dotfiles like
    // `.gitignore` have no `extension()` in Rust — use the whole name after
    // the leading dot so they still route to the right preview.
    let text_ext = preview_ext(&file.path);
    let kind = classify_preview(file, &text_ext);
    // `.plt` graphic attempt (decided requirement): only when the extension
    // routed to MaybePlt AND the content sniffs as HPGL plotter text. Any
    // graphic failure (parse / no strokes / too large / watchdog timeout)
    // returns a notice and falls through to the FULL pre-feature MaybeText
    // path below — exactly what the file did before this feature existed.
    // A sniff miss degrades silently with no notice at all.
    let mut plt_notice: Option<String> = None;
    if matches!(kind, PreviewKind::MaybePlt) && plt_preview::content_looks_like_hpgl(&file.path) {
        let ctx = ui.ctx().clone();
        match plt_preview::render_plt_preview(ui, &ctx, &file.path) {
            plt_preview::PltOutcome::Rendered => return action,
            plt_preview::PltOutcome::Fallback(notice) => plt_notice = Some(notice),
        }
    }
    if let Some(notice) = plt_notice {
        // Fallback succeeded — this is an FYI, not an error: weak color,
        // wrapped, at the top of the degraded panel.
        ui.add(
            egui::Label::new(egui::RichText::new(notice).weak())
                .wrap_mode(egui::TextWrapMode::Wrap),
        );
    }
    // Route with a single match. The historical first-match order is
    // preserved: pdf → docx → xlsx → markdown → svg → plt → text → content
    // sniff. The MaybePlt arm shares both MaybeText arms below via the
    // or-pattern, so the guard is actually evaluated.
    match kind {
        PreviewKind::Pdf => {
            let ctx = ui.ctx().clone();
            pdf_preview::render_pdf_preview(ui, &ctx, &file.path);
            return action;
        }
        PreviewKind::Docx => {
            let ctx = ui.ctx().clone();
            docx_preview::render_docx_preview(ui, &ctx, &file.path);
            return action;
        }
        // XLSX: calamine reads the cells, a native egui table renders them.
        PreviewKind::Xlsx => {
            let ctx = ui.ctx().clone();
            xlsx_preview::render_xlsx_preview(ui, &ctx, &file.path);
            return action;
        }
        PreviewKind::Markdown => {
            markdown_preview::render_markdown_preview(ui, &file.path);
            return action;
        }
        PreviewKind::Svg => {
            let ctx = ui.ctx().clone();
            svg_preview::render_svg_preview(ui, &ctx, &file.path);
            return action;
        }
        // `.plt` is handled before the match (graphic attempt + fallback
        // notice); here it shares the text-sniff arms below.
        PreviewKind::Text => {
            text_preview::render_text_preview(ui, &file.path);
            return action;
        }
        // Unknown extension / non-HPGL `.plt`: classify by CONTENT (8 KB
        // sample, cached per path+mtime+size). The sniff stays lazy — it
        // only runs when every extension-based branch above missed.
        // Text-capable files with non-standard names still get their text
        // preview; real binaries keep the info fallback.
        PreviewKind::MaybePlt | PreviewKind::MaybeText
            if text_kind::content_looks_like_text(&file.path) =>
        {
            text_preview::render_text_preview(ui, &file.path);
            return action;
        }
        PreviewKind::MaybePlt | PreviewKind::MaybeText | PreviewKind::Fallback => {}
    }

    // Set inside the visual decision below; read after the closure when
    // rendering the info table.
    let mut preview_is_fallback = false;
    ui.vertical_centered(|ui| {
        ui.add_space(20.0);

        // PERFORMANCE: Use is_media() method to avoid registry lookups
        let is_media = file.is_media();

        let texture = if is_failed || !is_media {
            None
        } else if let Some(tex) = selected_thumbnail {
            Some(tex.clone())
        } else {
            texture_cache_peek
        };

        // Decide the main visual first (same precedence as before), then
        // render it — `render_fallback` and `render_texture_with_overlay`
        // each have exactly one call site below.
        enum Visual<'a> {
            Gif,
            Video,
            Overlay(&'a egui::TextureHandle),
            Launcher,
            Fallback,
        }
        let visual = if selected_gif.is_some() {
            // === NATIVE GIF AUTOPLAY (PRIORITY 1) ===
            Visual::Gif
        } else if media_preview.is_some() && is_playable_media {
            // VIDEO PLAYER LOGIC (MPV)
            Visual::Video
        } else if media_preview.is_some() {
            // === CURRENT FILE IS NOT A VIDEO (but media_preview exists for another file) ===
            // Show the image thumbnail, NOT the video player
            match texture.as_ref() {
                Some(tex) => Visual::Overlay(tex),
                // Fallback for non-video items when video is present elsewhere
                None => Visual::Fallback,
            }
        } else if is_playable_media {
            // === NO ACTIVE MEDIA PREVIEW YET (Non-owner tab or first selection) ===
            Visual::Launcher
        } else {
            // Fallback: Static Thumbnail (No MediaPreview state)
            match texture.as_ref() {
                Some(tex) => Visual::Overlay(tex),
                None => Visual::Fallback,
            }
        };

        match visual {            Visual::Gif => {
                if let Some(gif_player) = selected_gif {
                    render_gif_preview(ui, file, gif_player, texture.as_ref(), svg_manager);
                }
            }
            Visual::Video => {
                if let Some(preview) = media_preview {
                    if let Some(act) = render_video_preview(
                        ui,
                        file,
                        preview,
                        svg_manager,
                        frame,
                        is_owner,
                        texture.as_ref(),
                    ) {
                        action = Some(act);
                    }
                }
            }
            Visual::Overlay(tex) => {
                if let Some(act) = render_texture_with_overlay(ui, file, tex, svg_manager) {
                    action = Some(act);
                }
            }
            Visual::Launcher => {
                if let Some(act) = render_media_launcher(ui, file, svg_manager, texture.as_ref()) {
                    action = Some(act);
                }
            }
            Visual::Fallback => {
                preview_is_fallback = true;
                if let Some(act) = render_fallback(
                    ui,
                    file,
                    is_recycle_bin_view,
                    item_icon_loader,
                    svg_manager,
                    folder_preview_peek,
                    is_folder_preview_loading,
                    tag_color,
                ) {
                    action = Some(act);
                }
            }
        }
        ui.add_space(20.0);
    });

    // Detail Table
    if let Some(act) = render_file_info_table(
        ui,
        file,
        metadata,
        folder_summary,
        is_folder_size_loading,
        is_folder_size_failed,
        is_folder_size_suspended,
        is_metadata_loading,
        live_file_size_cache,
        live_file_size_loading,
        live_file_size_req_sender,
        svg_manager,
        tag_folder_count,
        tag_file_count,
        file_hash_status,
        is_file_hash_loading,
        computer_storage,
        preview_is_fallback,
        file_version_rows,
        is_file_version_loading,
    ) {
        action = Some(act);
    }

    action
}

/// Lowercase extension for preview routing. Falls back to the whole file name
/// (minus the leading dot) for dotfiles like `.gitignore` / `.zshrc`, and to
/// the whole lowercase name for extensionless files like `Makefile` /
/// `GNUmakefile` (MadEdit matches those by their full name too).
pub(crate) fn preview_ext(path: &std::path::Path) -> String {
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        return ext.to_ascii_lowercase();
    }
    if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
        // Dotfiles: Rust's `extension()` returns None for names like `.gitignore`.
        if let Some(rest) = name.strip_prefix('.') {
            if !rest.is_empty() {
                return match rest.to_ascii_lowercase().as_str() {
                    "zshrc" | "bashrc" | "profile" => "sh".to_string(),
                    other => other.to_string(),
                };
            }
        }
        // Extensionless well-known files: the whole name acts as the key
        // ("makefile", "gnumakefile", "license", "readme", …).
        if !name.is_empty() {
            return name.to_ascii_lowercase();
        }
    }
    String::new()
}

/// Append a parenthesised status suffix to the formatted total size
/// (`"12 MB"` + `"calculating"` → `"12 MB (calculating)"`).
fn selection_size_text(total: &str, suffix: impl std::fmt::Display) -> String {
    format!("{total} ({suffix})")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selection_size_text_appends_parenthesised_suffix() {
        assert_eq!(selection_size_text("12 MB", "calculating"), "12 MB (calculating)");
        assert_eq!(
            selection_size_text("12 MB (calculating)", "unavailable"),
            "12 MB (calculating) (unavailable)"
        );
        assert_eq!(selection_size_text("", "x"), " (x)");
    }
}
