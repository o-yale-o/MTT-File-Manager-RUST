//! The Markdown text pipeline: pure transform functions (image-path
//! rewriting, HTML `<img>` conversion, stray paragraph-tag cleanup,
//! image-line merging) plus the egui_commonmark render pass.

use std::path::Path as StdPath;
use std::sync::{Arc, Mutex};

use eframe::egui;
use egui_commonmark::{CommonMarkCache, CommonMarkViewer};

use super::mermaid::{render_mermaid_block, Segment};

/// Rewrite relative image URLs to absolute file:/// URIs so egui's file
/// image loader can find them (same approach as MadEdit's image_uri).
pub(crate) fn rewrite_image_paths(md: &str, base_dir: Option<&StdPath>) -> String {
    // Quick scan: only touch `](url)` image targets that are relative paths.
    let mut out = String::with_capacity(md.len());
    let mut rest = md;
    while let Some(pos) = rest.find("](") {
        let (head, tail) = rest.split_at(pos + 2); // head ends with "]("
        // NOTE: `tail` starts at the URL's first character (head already
        // consumed "](") — do NOT skip further, or `ht` of `https` gets eaten.
        let url_end = tail.find(')').unwrap_or(tail.len());
        let url = &tail[..url_end.min(tail.len())];
        out.push_str(head);

        let abs = if url.is_empty()
            || url.starts_with('#')
            || url.contains("://")
            || url.starts_with("data:")
            || url.starts_with('/')
        {
            None
        } else {
            base_dir.map(|b| b.join(url.replace('/', "\\")))
        };

        if let Some(abs) = abs {
            let s = abs.to_string_lossy().replace('\\', "/");
            let uri = if let Some(stripped) = s.strip_prefix('/') {
                format!("file:///{stripped}")
            } else {
                format!("file:///{}", s)
            };
            out.push_str(&uri);
        } else {
            out.push_str(url);
        }
        rest = &tail[url_end.min(tail.len())..];
    }
    out.push_str(rest);
    out
}

/// Convert raw HTML `<img src="...">` tags into Markdown `![](src)` images
/// (egui_commonmark never executes HTML; MadEdit does the same conversion).
pub(crate) fn convert_html_images(md: &str) -> String {
    if !md.contains("<img") {
        return md.to_string();
    }
    let mut out = String::with_capacity(md.len());
    let mut rest = md;
    while let Some(start) = rest.find("<img") {
        // Only treat it as a tag if a tag end exists.
        let Some(tag_end_rel) = rest[start..].find('>') else {
            break;
        };
        let tag = &rest[start..start + tag_end_rel + 1];
        // Extract src="..." or src='...'.
        let src = (|| {
            for quote in ['"', '\''] {
                if let Some(p) = tag.find(&format!("src={quote}")) {
                    let after = &tag[p + 5..];
                    if let Some(end) = after.find(quote) {
                        return Some(after[..end].to_string());
                    }
                }
            }
            None
        })();
        // Height attr (坑 8): `height=80`, `height="80"`, `height=80px/` —
        // leading digits only, tolerant of dirty tails.
        let height = (|| {
            let lower = tag.to_ascii_lowercase();
            let p = lower.find("height")?;
            let digits: String = lower[p + 6..]
                .chars()
                .skip_while(|c| !c.is_ascii_digit())
                .take_while(|c| c.is_ascii_digit())
                .collect();
            digits.parse::<u32>().ok().filter(|h| *h > 0)
        })();
        match src {
            Some(src) => {
                out.push_str(&rest[..start]);
                // Height travels to the image loader via a URI fragment
                // (方案 B has no height attr in markdown syntax).
                match height {
                    Some(h) => out.push_str(&format!("\n![]({src}#h={h})\n")),
                    None => out.push_str(&format!("\n![]({src})\n")),
                }
                rest = &rest[start + tag_end_rel + 1..];
            }
            None => {
                // Not an image tag after all; keep scanning from past "<img".
                out.push_str(&rest[..start + 4]);
                rest = &rest[start + 4..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// Remove leftover `<p ...>` / `</p>` wrapper tags (only as standalone lines
/// or whole-line tags) that egui_commonmark would render as literal text.
pub(crate) fn strip_stray_html_paragraph_tags(md: &str) -> String {
    let mut out = String::with_capacity(md.len());
    for line in md.split_inclusive('\n') {
        let trimmed = line.trim();
        if (trimmed.starts_with("<p") || trimmed.starts_with("</p"))
            && trimmed.ends_with('>')
            && !trimmed[1..].contains('<')
        {
            continue; // whole-line paragraph tag (open or close) — drop
        }
        out.push_str(line);
    }
    out
}

/// Collapse runs of image-only lines (`![alt](uri)` possibly with a `#h=NN`
/// fragment) into a single line joined by spaces so egui lays them out
/// side-by-side, matching the original inline HTML flow.
pub(crate) fn merge_consecutive_image_lines(md: &str) -> String {
    fn is_pure_image_line(line: &str) -> bool {
        let t = line.trim();
        t.starts_with("![") && t.ends_with(')') && t.contains("](")
    }

    let mut out = String::with_capacity(md.len());
    let mut run: Vec<String> = Vec::new();
    for line in md.split_inclusive('\n') {
        if is_pure_image_line(line) {
            run.push(line.trim().to_string());
            continue;
        }
        // Blank/whitespace-only lines INSIDE a run must not break it — the
        // original `<img>` indentation leaves such lines between images.
        if !run.is_empty() && line.trim().is_empty() {
            continue;
        }
        if !run.is_empty() {
            out.push_str(&run.join(" "));
            out.push('\n');
            run.clear();
        }
        out.push_str(line);
    }
    if !run.is_empty() {
        out.push_str(&run.join(" "));
        if !out.ends_with('\n') {
            out.push('\n');
        }
    }
    out
}

/// The per-piece Markdown transform chain (was applied to the whole document
/// before mermaid splitting; per-piece keeps each segment's line-local
/// transforms identical).
fn markdown_pipeline(md: &str, base_dir: Option<&StdPath>) -> String {
    let md = rewrite_image_paths(&convert_html_images(md), base_dir);
    let md = strip_stray_html_paragraph_tags(&md);
    merge_consecutive_image_lines(&md)
}

/// Render the split document: Markdown pieces through egui_commonmark,
/// Mermaid pieces as diagrams. Returns the render cache; the CALLER must
/// `insert_temp` it AFTER installing the image loader (baseline order).
pub(crate) fn render_markdown(
    ui: &mut egui::Ui,
    path: &StdPath,
    full_text: &str,
    pieces: &[Segment],
    dark_mode: bool,
    avail_width: f32,
) -> Arc<Mutex<CommonMarkCache>> {
    let id = super::super::file_stamp::stamped_id("md_preview_cache", path);
    let cache: Arc<Mutex<CommonMarkCache>> = ui
        .ctx()
        .data_mut(|d| d.get_temp::<Arc<Mutex<CommonMarkCache>>>(id))
        .unwrap_or_else(|| Arc::new(Mutex::new(CommonMarkCache::default())));
    // IMPORTANT: `ScrollArea::both()` — a fixed viewport. Markdown tables are
    // rendered as untruncated egui Grids whose minimum width can far exceed
    // the panel; without the horizontal clip that minimum propagates out and
    // pushes the whole preview panel off the window.
    egui::ScrollArea::both()
        .id_salt(("md_preview_scroll", path.as_os_str()))
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let mut guard = cache.lock().unwrap();
            // `show` consumes the viewer, so build one per segment.
            if pieces.len() == 1 && matches!(&pieces[0], Segment::Markdown(_)) {
                // Fast path: no mermaid blocks — the exact single-shot
                // pipeline as before (byte-identical output).
                let md = markdown_pipeline(full_text, path.parent());
                CommonMarkViewer::new()
                    .max_image_width(Some(ui.available_width() as usize))
                    .show(ui, &mut guard, &md);
            } else {
                for (piece_index, piece) in pieces.iter().enumerate() {
                    match piece {
                        Segment::Markdown(md) => {
                            let md = markdown_pipeline(md, path.parent());
                            // MadEdit mdpreview.rs: every markdown block needs its
                            // OWN ui id — egui_commonmark numbers tables (`_table`
                            // + counter) from 0 inside each `show`, so two blocks
                            // sharing one id give their tables the SAME Grid id and
                            // egui shares the cached column widths → cell text from
                            // different tables paints on top of each other.
                            ui.push_id(piece_index, |ui| {
                                CommonMarkViewer::new()
                                    .max_image_width(Some(ui.available_width() as usize))
                                    .show(ui, &mut guard, &md);
                            });
                        }
                        Segment::Mermaid(src) => {
                            render_mermaid_block(ui, src, dark_mode, avail_width);
                        }
                    }
                }
            }
        });
    cache
}

#[cfg(test)]
mod pipeline_tests {
    use super::*;

    /// Rewrite relative image targets to file:/// URIs against the base
    /// directory; every absolute/anchored/data form passes through.
    /// (Windows-only path semantics: base-joining uses `\` separators and
    /// backslash→slash normalization, asserted with `C:/`-style bases.)
    #[test]
    fn rewrite_image_paths_by_target_kind() {
        let base = StdPath::new("C:/docs");
        // Relative: joined onto the base dir, backslashes normalized.
        assert_eq!(
            rewrite_image_paths("![a](pics/a.png)", Some(base)),
            "![a](file:///C:/docs/pics/a.png)"
        );
        // Scheme URLs, anchors, data URIs and absolute paths pass unchanged.
        let md = "![x](https://example.com/b.png) ![y](#sec) ![z](data:image/png;base64,AA)";
        assert_eq!(rewrite_image_paths(md, Some(base)), md);
        assert_eq!(
            rewrite_image_paths("![w](/root/c.png)", Some(base)),
            "![w](/root/c.png)"
        );
        // UNC-style target without a base dir passes unchanged.
        assert_eq!(
            rewrite_image_paths("![u](\\\\server\\share\\d.png)", None),
            "![u](\\\\server\\share\\d.png)"
        );
        // A UNC target is a ROOTED path: `Path::join` replaces the base dir
        // entirely (documented behavior of the original join).
        assert_eq!(
            rewrite_image_paths("![u](\\\\srv\\e.png)", Some(base)),
            "![u](file:////srv/e.png)"
        );
    }

    /// `<img src>` tags become `![](...)` lines; all three height spellings
    /// travel as a `#h=` fragment; non-img tags and src-less tags are kept.
    #[test]
    fn convert_html_images_height_variants_and_non_img() {
        assert_eq!(
            convert_html_images("<img src=\"a.png\" height=80>"),
            "\n![](a.png#h=80)\n"
        );
        assert_eq!(
            convert_html_images("<img src='b.png' height=\"90\">"),
            "\n![](b.png#h=90)\n"
        );
        assert_eq!(
            convert_html_images("<img src=\"c.png\" height=70px/>"),
            "\n![](c.png#h=70)\n"
        );
        // No height attribute → plain image line.
        assert_eq!(convert_html_images("<img src=\"d.png\">"), "\n![](d.png)\n");
        // QUOTELESS src (`src=c.png`) is not recognized: the tag is kept
        // verbatim (the src extractor only reads quoted values).
        let srcless = "<img src=c.png height=70px/>";
        assert_eq!(convert_html_images(srcless), srcless);
        // Other tags and src-less <img> tags are untouched.
        assert_eq!(convert_html_images("<div class=\"x\">t</div>"), "<div class=\"x\">t</div>");
        assert_eq!(convert_html_images("<img alt=\"no src\">"), "<img alt=\"no src\">");
    }

    /// Whole-line paragraph tags are dropped; anything inline stays.
    #[test]
    fn strip_stray_html_paragraph_tags_only_whole_lines() {
        assert_eq!(
            strip_stray_html_paragraph_tags("<p>\nhello\n</p>\n"),
            "hello\n"
        );
        // A `<p ...>` with attributes also drops when it is a whole line.
        assert_eq!(
            strip_stray_html_paragraph_tags("<p class=\"lead\">\ntext\n"),
            "text\n"
        );
        // Inline occurrences stay untouched.
        assert_eq!(
            strip_stray_html_paragraph_tags("a <p> b\n"),
            "a <p> b\n"
        );
    }

    /// Image-only runs merge into one line; blank lines inside a run do not
    /// break it, other lines do.
    #[test]
    fn merge_consecutive_image_lines_and_blank_lines() {
        let md = "![a](a.png)\n\n![b](b.png)\ntext\n![c](c.png)\n";
        assert_eq!(
            merge_consecutive_image_lines(md),
            "![a](a.png) ![b](b.png)\ntext\n![c](c.png)\n"
        );
    }

    /// The full chain: HTML conversion feeds the rewrite and the merge.
    #[test]
    fn markdown_pipeline_end_to_end() {
        let md = "<img src=\"pics/a.png\" height=80>\n<img src=\"pics/b.png\">\n";
        let out = merge_consecutive_image_lines(&strip_stray_html_paragraph_tags(
            &rewrite_image_paths(&convert_html_images(md), Some(StdPath::new("C:/docs"))),
        ));
        assert_eq!(
            out,
            "\n![](file:///C:/docs/pics/a.png#h=80) ![](file:///C:/docs/pics/b.png)\n"
        );
    }

    /// Keep the absolute-URL isolation property the old rewrite_isolate test
    /// pinned: rewriting must never mangle absolute URLs.
    #[test]
    fn rewrite_never_modifies_absolute_urls() {
        let md = "[![CI](https://github.com/x/badge.svg?branch=main)](https://github.com/x/ci)";
        assert_eq!(rewrite_image_paths(md, None), md);
    }
}
