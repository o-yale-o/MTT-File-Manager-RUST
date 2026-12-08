//! Pure preview-kind classification for the preview panel router.
//!
//! No I/O here: content-sniffing cases are returned as
//! [`PreviewKind::MaybeText`] / [`PreviewKind::MaybePlt`] and the caller runs
//! the corresponding sniff lazily (only when the extension-based branch is
//! reached).

use super::{docx_preview, markdown_preview, pdf_preview, svg_preview, text_preview, xlsx_preview};
use crate::domain::file_entry::FileEntry;

/// Which renderer should own the preview panel for the current file.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub(crate) enum PreviewKind {
    Pdf,
    Docx,
    Xlsx,
    Markdown,
    Svg,
    /// `.plt` extension: content sniffing (`looks_like_hpgl`) decides
    /// between the HPGL graphic preview and the text/fallback path, because
    /// Tecplot binaries and gnuplot scripts share this extension.
    MaybePlt,
    Text,
    /// Known/unknown extension that no dedicated preview claims — the caller
    /// must sniff the content once (`text_kind::content_looks_like_text`)
    /// to decide between Text and Fallback.
    MaybeText,
    /// Directory: info fallback, never sniffed.
    Fallback,
}

/// Classify `file` by its preview extension (see `preview_ext`), preserving
/// the historical first-match order: pdf → docx → xlsx → markdown → svg →
/// plt → text → content sniff.
pub(crate) fn classify_preview(file: &FileEntry, text_ext: &str) -> PreviewKind {
    if file.is_dir {
        return PreviewKind::Fallback;
    }
    if pdf_preview::is_pdf_previewable(text_ext) {
        PreviewKind::Pdf
    } else if docx_preview::is_docx_previewable(text_ext) {
        PreviewKind::Docx
    } else if xlsx_preview::is_xlsx_previewable(text_ext) {
        PreviewKind::Xlsx
    } else if markdown_preview::is_markdown_previewable(text_ext) {
        PreviewKind::Markdown
    } else if svg_preview::is_svg_previewable(text_ext) {
        PreviewKind::Svg
    } else if text_ext == "plt" {
        // Pure string comparison, no I/O; the HPGL content sniff happens
        // lazily in the router only when a `.plt` actually lands here.
        PreviewKind::MaybePlt
    } else if text_preview::is_text_previewable(text_ext) {
        PreviewKind::Text
    } else {
        PreviewKind::MaybeText
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::file_entry::SyncStatus;
    use std::path::{Path, PathBuf};

    fn entry(path: &str, is_dir: bool) -> FileEntry {
        FileEntry {
            path: PathBuf::from(path),
            name: String::new(),
            is_dir,
            size: 0,
            modified: 0,
            created: None,
            folder_cover: None,
            drive_info: None,
            sync_status: SyncStatus::None,
            is_hidden: false,
            recycle_bin: None,
        }
    }

    #[test]
    fn directories_fall_back() {
        assert_eq!(
            classify_preview(&entry(r"C:\Docs", true), "pdf"),
            PreviewKind::Fallback
        );
        assert_eq!(
            classify_preview(&entry(r"C:\Docs", true), ""),
            PreviewKind::Fallback
        );
    }

    #[test]
    fn document_extensions_route_first_match() {
        let f = entry(r"C:\a.pdf", false);
        assert_eq!(classify_preview(&f, "pdf"), PreviewKind::Pdf);
        assert_eq!(
            classify_preview(&entry(r"C:\a.docx", false), "docx"),
            PreviewKind::Docx
        );
        assert_eq!(
            classify_preview(&entry(r"C:\a.xlsx", false), "xlsx"),
            PreviewKind::Xlsx
        );
        assert_eq!(
            classify_preview(&entry(r"C:\a.md", false), "md"),
            PreviewKind::Markdown
        );
        assert_eq!(
            classify_preview(&entry(r"C:\a.svg", false), "svg"),
            PreviewKind::Svg
        );
        // .plt routes to the HPGL-preview candidate (content sniffed later).
        assert_eq!(
            classify_preview(&entry(r"C:\a.plt", false), "plt"),
            PreviewKind::MaybePlt
        );
        let upper_plt = entry(r"C:\cuts\NEST.PLT", false);
        let ext = super::super::preview_ext(Path::new(r"C:\cuts\NEST.PLT"));
        assert_eq!(ext, "plt");
        assert_eq!(classify_preview(&upper_plt, &ext), PreviewKind::MaybePlt);
        assert_eq!(
            classify_preview(&entry(r"C:\a.txt", false), "txt"),
            PreviewKind::Text
        );
    }

    #[test]
    fn classifies_by_extension_not_file_name() {
        // A path named like `a.pdf.txt` routes by the *passed* extension,
        // not the file name: pdf and text are both real extensions here.
        let f = entry(r"C:\a.pdf.txt", false);
        assert_eq!(classify_preview(&f, "pdf"), PreviewKind::Pdf);
        assert_eq!(classify_preview(&f, "txt"), PreviewKind::Text);
    }

    #[test]
    fn unknown_extension_needs_content_sniff() {
        assert_eq!(
            classify_preview(&entry(r"C:\a.bin", false), "bin"),
            PreviewKind::MaybeText
        );
        assert_eq!(
            classify_preview(&entry(r"C:\a", false), ""),
            PreviewKind::MaybeText
        );
    }

    #[test]
    fn dotfiles_and_extensionless_names_route_via_preview_ext() {
        // preview_ext turns `.gitignore` into "gitignore", which IS a text
        // extension → text preview (matches the old router exactly).
        let gitignore = entry(r"C:\repo\.gitignore", false);
        let ext = super::super::preview_ext(Path::new(r"C:\repo\.gitignore"));
        assert_eq!(ext, "gitignore");
        assert_eq!(classify_preview(&gitignore, &ext), PreviewKind::Text);

        // `.zshrc` maps to "sh" which is a text extension.
        let zshrc = entry(r"C:\home\.zshrc", false);
        let ext = super::super::preview_ext(Path::new(r"C:\home\.zshrc"));
        assert_eq!(ext, "sh");
        assert_eq!(classify_preview(&zshrc, &ext), PreviewKind::Text);

        // `Makefile` (extensionless) → whole lowercase name as key; the text
        // rules know "makefile" → text preview.
        let makefile = entry(r"C:\src\Makefile", false);
        let ext = super::super::preview_ext(Path::new(r"C:\src\Makefile"));
        assert_eq!(ext, "makefile");
        assert_eq!(classify_preview(&makefile, &ext), PreviewKind::Text);
    }

    #[test]
    fn uppercase_extensions_still_route() {
        // preview_ext lowercases, so `A.PNG` keys as "png"; png is not one of
        // the routed preview kinds (images go through the thumbnail path).
        let png = entry(r"C:\pics\A.PNG", false);
        let ext = super::super::preview_ext(Path::new(r"C:\pics\A.PNG"));
        assert_eq!(ext, "png");
        assert_eq!(classify_preview(&png, &ext), PreviewKind::MaybeText);

        // But an uppercase document extension does route.
        let pdf = entry(r"C:\docs\REPORT.PDF", false);
        let ext = super::super::preview_ext(Path::new(r"C:\docs\REPORT.PDF"));
        assert_eq!(ext, "pdf");
        assert_eq!(classify_preview(&pdf, &ext), PreviewKind::Pdf);
    }
}
