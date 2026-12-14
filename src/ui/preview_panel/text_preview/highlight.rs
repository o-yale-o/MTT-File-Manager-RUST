// == Syntax highlighting (syntect) ═════════════════════════════════════════════════════════════════════════════════════════════
//!
//! Grammar resolution (extension → alias → content sniffing) plus the
//! progressive per-line highlight pass shared by the virtualized renderer.

use std::path::Path as StdPath;
use std::sync::Arc;

use eframe::egui;

use super::render::PREVIEW_FONT_SIZE;

pub(crate) fn is_text_previewable(ext: &str) -> bool {
    let lower = ext.to_ascii_lowercase();
    if matches!(
        lower.as_str(),
        "txt" | "log" | "md" | "markdown" | "bat" | "cmd" | "ps1" | "psm1" | "vbs" | "ini"
            | "inf" | "cfg" | "conf" | "config" | "toml" | "ztrtoml" | "yaml" | "yml" | "json"
            | "xml" | "csv" | "tsv" | "reg" | "url" | "nfo" | "srt" | "ass" | "lrc" | "hosts"
            | "properties" | "env" | "gitignore" | "gitattributes" | "editorconfig" | "ignore"
            | "nut" | "rs" | "py" | "pyw" | "js" | "mjs" | "ts" | "c" | "h" | "cpp" | "hpp"
            | "cxx" | "cs" | "java" | "kt" | "kts" | "go" | "rb" | "php" | "sh" | "bash"
            | "zsh" | "html" | "htm" | "xhtml" | "css" | "scss" | "less" | "sql" | "lua"
            | "asm" | "s" | "diff" | "patch" | "sln" | "vcxproj" | "csproj" | "gradle"
            | "cmake" | "dockerfile" | "makefile" | "license" | "readme" | "changelog" | "todo"
    ) {
        return true;
    }
    // Fall back to syntect's knowledge (covers ~200 languages' extensions we
    // did not enumerate here).
    syntax_known_for_extension(&lower)
}

/// Shared embedded syntax set (defaults + MadEdit extras). One process-wide
/// singleton: grammar resolution and extension probing both go through here.
pub(crate) fn syntax_set() -> &'static syntect::parsing::SyntaxSet {
    static SYNTAX_SET: std::sync::OnceLock<syntect::parsing::SyntaxSet> = std::sync::OnceLock::new();
    SYNTAX_SET.get_or_init(load_syntax_set)
}

/// Highlighted galley job per line, cached per path. `None` = no matching
/// syntax (plain rendering). One `LayoutJob` per line lets the virtualized
/// renderer paint only the visible lines while keeping syntect coloring.
///
/// Highlighting is PROGRESSIVE (MadEdit-style): only a bounded batch of lines
/// is colored per frame and appended to the cached galley list, so a 100 MB
/// log colors itself while you scroll without ever stalling a frame. Lines
/// beyond the colored prefix render as plain text until the pass reaches them.
#[allow(clippy::type_complexity)]
pub(crate) fn highlighted_jobs(
    ctx: &egui::Context,
    path: &StdPath,
    text: &str,
    dark_mode: bool,
) -> Option<Arc<Vec<Arc<egui::Galley>>>> {
    // Dotfile-aware extension (mod.rs): `.gitignore` → "gitignore", etc.
    let ext = super::super::preview_ext(path);
    // Stamp in the id: a same-named overwritten file restarts highlighting
    // from scratch instead of appending stale galleys (see file_stamp.rs).
    let id = super::super::file_stamp::stamped_id("text_highlight_cache", path)
        .with(ext.as_str())
        .with(dark_mode);

    // syntect's `HighlightLines` is NOT Send/Sync (onig regex raw pointers),
    // so the sequential state lives in a UI-thread-local table (egui only ever
    // renders on one thread); the Send+Sync galley snapshot is handed back to
    // the renderer from that table each frame.
    thread_local! {
        static LAZY_STATES: std::cell::RefCell<
            std::collections::HashMap<egui::Id, LazyHighlight>,
        > = std::cell::RefCell::new(std::collections::HashMap::new());
    }
    LAZY_STATES.with(|states| {
        let mut map = states.borrow_mut();
        // Bound the table: highlighting restarts for all entries when a long
        // session cycles through many previews (a cheap, bounded rebuild).
        if map.len() > 64 {
            map.clear();
        }
        // Resolve the grammar only when the cache has no entry yet: hitting
        // the cache must not re-run the (not free) syntax resolution. When
        // no syntax matches, no entry is inserted and we return None — the
        // next frame resolves again (same per-frame cost as the baseline).
        if map.get_mut(&id).is_none() {
            let syntax = find_preview_syntax(text, &ext, syntax_set())?;
            map.insert(
                id,
                LazyHighlight {
                    galleys: Vec::new(),
                    highlighter: syntect::easy::HighlightLines::new(syntax, preview_theme(dark_mode)),
                    done: false,
                },
            );
        }
        let lazy = map.get_mut(&id).expect("entry just inserted above");
        if !lazy.done {
            let jobs = lazy.advance(text, HIGHLIGHT_BATCH_LINES);
            // Lay out the batch in ONE fonts lock acquisition (per-line
            // acquisitions would churn the lock thousands of times).
            let galleys = ctx.fonts_mut(|fonts| {
                jobs.into_iter()
                    .map(|job| fonts.layout_job(job))
                    .collect::<Vec<_>>()
            });
            lazy.galleys.extend(galleys);
        }
        Some(Arc::new(lazy.galleys.clone()))
    })
}

/// Lines colored per frame while the progressive highlight pass catches up.
const HIGHLIGHT_BATCH_LINES: usize = 1000;

/// Per-file progressive highlight state, cached in the UI-thread-local table.
pub(crate) struct LazyHighlight {
    /// One galley per colored line; lines beyond render as plain text.
    pub(crate) galleys: Vec<Arc<egui::Galley>>,
    /// Sequential syntect state (only built with a resolved syntax).
    pub(crate) highlighter: syntect::easy::HighlightLines<'static>,
    done: bool,
}

impl LazyHighlight {
    /// Color up to `max` further lines of `text`, returning their jobs. A
    /// line whose grammar pass FAILS (syntect ParseError, e.g. the PowerShell
    /// grammar choking on C# inside a here-string) falls back to plain theme
    /// foreground for THAT line only — MadEdit does the same: one bad line
    /// never blanks the color of the whole file.
    pub(crate) fn advance(&mut self, text: &str, max: usize) -> Vec<egui::text::LayoutJob> {
        use syntect::util::LinesWithEndings;

        let total = text.lines().count();
        let start = self.galleys.len();
        if start >= total {
            self.done = true;
            return Vec::new();
        }
        let end = (start + max).min(total);
        let font_id = egui::FontId::monospace(PREVIEW_FONT_SIZE);
        let syntax_set = syntax_set();
        let mut jobs = Vec::with_capacity(end - start);
        for line in LinesWithEndings::from(text).skip(start).take(end - start) {
            let job = match self.highlighter.highlight_line(line, syntax_set) {
                Ok(ranges) => ranges_to_job(&ranges, &font_id),
                Err(_) => {
                    // Per-line fallback: plain theme foreground, keep going.
                    let style = syntect::highlighting::Style::default();
                    ranges_to_job(&[(style, line)], &font_id)
                }
            };
            jobs.push(job);
        }
        if end >= total {
            self.done = true;
        }
        jobs
    }
}

/// `&'static` preview theme (dark or light), stored once.
fn preview_theme(dark_mode: bool) -> &'static syntect::highlighting::Theme {
    static THEME_LIGHT: std::sync::OnceLock<syntect::highlighting::Theme> = std::sync::OnceLock::new();
    static THEME_DARK: std::sync::OnceLock<syntect::highlighting::Theme> = std::sync::OnceLock::new();
    if dark_mode {
        THEME_DARK.get_or_init(|| {
            syntect::highlighting::ThemeSet::load_defaults().themes["base16-ocean.dark"].clone()
        })
    } else {
        THEME_LIGHT.get_or_init(|| {
            syntect::highlighting::ThemeSet::load_defaults().themes["base16-ocean.light"].clone()
        })
    }
}

/// Convert one line's syntect style ranges into an egui `LayoutJob`.
fn ranges_to_job(
    ranges: &[(syntect::highlighting::Style, &str)],
    font_id: &egui::FontId,
) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    for (style, chunk) in ranges {
        // Strip trailing newline chunk text to keep the galley tidy.
        let chunk = chunk.trim_end_matches(['\r', '\n']);
        if chunk.is_empty() {
            continue;
        }
        job.append(
            chunk,
            0.0,
            egui::TextFormat {
                font_id: font_id.clone(),
                color: egui::Color32::from_rgb(style.foreground.r, style.foreground.g, style.foreground.b),
                ..Default::default()
            },
        );
    }
    job
}

/// Resolve the preview grammar for a file: extension → alias → content
/// sniffing. Shared by highlighting and code folding.
pub(crate) fn find_preview_syntax<'a>(
    text: &str,
    ext: &str,
    syntax_set: &'a syntect::parsing::SyntaxSet,
) -> Option<&'a syntect::parsing::SyntaxReference> {
    // Extensions whose syntax lives under a different name (MadEdit does the
    // same: TOML highlighting is provided by the YAML grammar). Makefile
    // variants resolve to the default "Makefile" grammar by name.
    const SYNTAX_ALIASES: &[(&str, &str)] = &[
        ("toml", "YAML"),
        ("ztrtoml", "YAML"),
        ("tml", "YAML"),
        ("makefile", "Makefile"),
        ("gnumakefile", "Makefile"),
        ("omakefile", "Makefile"),
        ("mkfile", "Makefile"),
        ("mk", "Makefile"),
        ("mak", "Makefile"),
        ("mf", "Makefile"),
    ];
    syntax_set
        .find_syntax_by_extension(ext)
        .or_else(|| syntax_set.find_syntax_by_extension(ext.trim_start_matches('.')))
        .or_else(|| {
            SYNTAX_ALIASES
                .iter()
                .find(|(alias, _)| ext.eq_ignore_ascii_case(alias))
                .and_then(|(_, name)| syntax_set.find_syntax_by_name(name))
        })
        // Unknown / no-attribution extension: sniff the content itself
        // (`.drawio`, `.svg`, `.plist`, extensionless dumps … → XML/JSON/…).
        .or_else(|| detect_syntax_by_content(text, syntax_set))
}

/// Content sniffing for files whose extension gave no syntax match: pick a
/// grammar from what the text actually looks like. Conservative on purpose —
/// a wrong guess is worse than plain text — so every rule demands a strong,
/// unambiguous signal. `.drawio`, `.svg`, `.plist`, `.config` dumps and other
/// "no-attribution" files end up with the right highlighting.
pub(crate) fn detect_syntax_by_content<'a>(
    text: &str,
    syntax_set: &'a syntect::parsing::SyntaxSet,
) -> Option<&'a syntect::parsing::SyntaxReference> {
    // Sniff only the head of the file; the decisive markers live there.
    let sample: String = text.chars().take(4096).collect();
    let trimmed = sample.trim_start();

    // Unified/context diffs: `diff --git`, `--- a/…`, `@@ -x +y @@`.
    if trimmed.starts_with("diff --git")
        || trimmed.starts_with("--- a/")
        || trimmed.starts_with("@@ -")
    {
        return first_syntax_by_name(syntax_set, &["Diff", "diff"]);
    }

    // XML / markup: declaration or a real tag with closing markup.
    if trimmed.starts_with("<?xml") {
        return first_syntax_by_name(syntax_set, &["XML", "HTML"]);
    }
    if trimmed.starts_with('<')
        && trimmed[1..]
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic() || c == '!' || c == '?')
        && (sample.contains("</") || sample.contains("/>"))
    {
        // drawio/svg/plist/xaml… are all XML; XHTML/HTML mostly parse fine as
        // HTML grammar, so prefer XML then fall back to HTML.
        return first_syntax_by_name(syntax_set, &["XML", "HTML"]);
    }

    // JSON: brace/bracket open plus `"key":` pairs.
    if trimmed.starts_with('{') || trimmed.starts_with('[') {
        if sample.contains("\":") || sample.contains("\": ") {
            return first_syntax_by_name(syntax_set, &["JSON"]);
        }
    }

    // Shebang scripts.
    if let Some(rest) = trimmed.strip_prefix("#!") {
        let lower = rest.to_ascii_lowercase();
        if lower.contains("python") {
            return first_syntax_by_name(syntax_set, &["Python"]);
        }
        if lower.contains("ruby") {
            return first_syntax_by_name(syntax_set, &["Ruby"]);
        }
        if lower.contains("node") {
            return first_syntax_by_name(syntax_set, &["JavaScript"]);
        }
        if lower.contains("sh") {
            return first_syntax_by_name(syntax_set, &["Bourne Again Shell (bash)", "Shell-Unix-Generic"]);
        }
    }

    // Windows batch: the canonical first line.
    if trimmed.to_ascii_lowercase().starts_with("@echo off") {
        return first_syntax_by_name(syntax_set, &["Batch File", "Batch"]);
    }

    // Markdown: ≥2 `#` heading lines, or a fenced code block.
    let heading_lines = sample
        .lines()
        .filter(|line| line.starts_with('#'))
        .count();
    if heading_lines >= 2 || sample.contains("```") {
        return first_syntax_by_name(syntax_set, &["Markdown"]);
    }

    // INI-style config: at least one `[section]` plus `key=value` pairs.
    let sections = sample
        .lines()
        .filter(|line| {
            let t = line.trim();
            t.starts_with('[') && t.ends_with(']') && t.len() > 2
        })
        .count();
    let key_values = sample
        .lines()
        .filter(|line| {
            let t = line.trim();
            !t.starts_with([';', '#'])
                && matches!(t.split_once('='), Some((k, _)) if !k.is_empty() && k.len() <= 64)
        })
        .count();
    if sections >= 1 && key_values >= 2 {
        return first_syntax_by_name(syntax_set, &["INI"]);
    }

    None
}

/// Resolve the first grammar name the syntax set actually knows.
fn first_syntax_by_name<'a>(
    syntax_set: &'a syntect::parsing::SyntaxSet,
    names: &[&str],
) -> Option<&'a syntect::parsing::SyntaxReference> {
    names
        .iter()
        .find_map(|name| syntax_set.find_syntax_by_name(name))
}

/// Embedded defaults + MadEdit's extra syntax definitions compiled into the
/// binary (no external `syntaxes/` folder needed at runtime).
fn load_syntax_set() -> syntect::parsing::SyntaxSet {
    let mut builder =
        syntect::parsing::SyntaxSet::load_defaults_newlines().into_builder();

    const EXTRA_SYNTAXES: &[(&str, &str)] = &[
        ("INI.sublime-syntax", include_str!("../../../../assets/syntaxes/INI.sublime-syntax")),
        ("GitIgnore.sublime-syntax", include_str!("../../../../assets/syntaxes/GitIgnore.sublime-syntax")),
        ("Squirrel.sublime-syntax", include_str!("../../../../assets/syntaxes/Squirrel.sublime-syntax")),
        ("PowerShell.sublime-syntax", include_str!("../../../../assets/syntaxes/PowerShell.sublime-syntax")),
    ];
    for (name, data) in EXTRA_SYNTAXES {
        match syntect::parsing::SyntaxDefinition::load_from_str(data, true, None) {
            Ok(def) => builder.add(def),
            Err(err) => {
                log::warn!("[TEXT-PREVIEW] failed to parse embedded syntax {name}: {err}");
            }
        }
    }

    builder.build()
}

/// True when syntect's merged syntax set knows the extension. Used to decide
/// whether an unknown-to-us extension still deserves a text preview.
pub(crate) fn syntax_known_for_extension(ext: &str) -> bool {
    syntax_set()
        .find_syntax_by_extension(&ext.to_ascii_lowercase())
        .is_some()
}

#[cfg(test)]
fn advance_all_lines(text: &str, ext: &str, dark: bool) -> Option<Vec<egui::text::LayoutJob>> {
    let set = syntax_set();
    let syntax = find_preview_syntax(text, ext, set)?;
    let mut lazy = LazyHighlight {
        galleys: Vec::new(),
        highlighter: syntect::easy::HighlightLines::new(syntax, preview_theme(dark)),
        done: false,
    };
    Some(lazy.advance(text, HIGHLIGHT_BATCH_LINES))
}

#[cfg(test)]
mod syntax_tests {
    fn detect(text: &str) -> Option<String> {
        let set = super::syntax_set();
        super::detect_syntax_by_content(text, set).map(|s| s.name.clone())
    }

    #[test]
    fn drawio_style_xml_root_sniffs_as_xml() {
        // 内容是 XML 格式即命中 XML 语法（与扩展名无关）：
        // .drawio 的内容以 <mxfile> 根元素开头（没有 XML 声明行）。
        let drawio = "<mxfile host=\"app.diagrams.net\">\n  <diagram id=\"a1\" name=\"Page-1\">\n    <mxGraphModel dx=\"800\" dy=\"600\" grid=\"1\"/>\n  </diagram>\n</mxfile>\n";
        assert_eq!(detect(drawio).as_deref(), Some("XML"));
    }

    #[test]
    fn xml_declaration_sniffs_as_xml() {
        assert_eq!(
            detect("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<root/>").as_deref(),
            Some("XML")
        );
    }

    #[test]
    fn json_object_sniffs_as_json() {
        assert_eq!(
            detect("{\n  \"name\": \"app\",\n  \"version\": 1\n}\n").as_deref(),
            Some("JSON")
        );
    }

    #[test]
    fn markdown_headings_sniff_as_markdown() {
        let md = "# Title\n\nsome text\n\n## Section\n\nmore text\n";
        assert_eq!(detect(md).as_deref(), Some("Markdown"));
    }

    #[test]
    fn diff_header_sniffs_as_diff() {
        assert_eq!(
            detect("diff --git a/src/main.rs b/src/main.rs\n--- a/src/main.rs\n").as_deref(),
            Some("Diff")
        );
    }

    #[test]
    fn shebang_sniffs_as_bash() {
        assert!(detect("#!/bin/bash\necho hi\n").is_some());
    }

    #[test]
    fn ini_sections_sniff_as_ini() {
        let ini = "[Settings]\nalpha=1\nbeta=two\n\n[Other]\ngamma=3\n";
        assert_eq!(detect(ini).as_deref(), Some("INI"));
    }

    #[test]
    fn plain_prose_sniffs_as_none() {
        // A random letter, prose, or a brace-less text must NOT trigger XML/JSON.
        assert!(!detect("hello world, this is just text.\nsecond line\n").is_some());
        assert!(!detect("{not json at all just braces and words}\n").is_some());
    }

    #[test]
    fn extension_and_alias_resolution() {
        let set = super::syntax_set();
        // TOML highlighting rides on the YAML grammar (MadEdit parity);
        // ztrtoml resolves the same way, INI/ignore come from the embedded
        // MadEdit extras, and unknown extensions fall through to None.
        let resolve = |ext: &str| {
            super::find_preview_syntax("", ext, set)
                .map(|s| s.name.clone())
                .unwrap_or_else(|| "<none>".into())
        };
        assert_eq!(resolve("toml"), "YAML");
        assert_eq!(resolve("ztrtoml"), "YAML");
        assert_eq!(resolve("ini"), "INI");
        assert_eq!(resolve("ignore"), "Git Ignore");
        assert_eq!(resolve("gitignore"), "Git Ignore");
        assert_eq!(resolve("makefile"), "Makefile");
        // The whole Makefile family resolves by EXTENSION in syntect's
        // defaults (baseline makefile_tests asserted these directly).
        for ext in ["makefile", "gnumakefile", "mk", "mak"] {
            let syntax = set
                .find_syntax_by_extension(ext)
                .map(|s| s.name.clone())
                .unwrap_or_else(|| format!("<none:{ext}>"));
            assert_eq!(syntax, "Makefile", "ext {ext}");
        }
        // End-to-end: an extension no grammar knows still gets highlight jobs
        // via content sniffing.
        let jobs = super::advance_all_lines(
            "<mxfile host=\"app.diagrams.net\"><diagram/></mxfile>",
            "drawio",
            true,
        );
        let jobs = jobs.expect(".drawio must highlight as XML via content sniffing");
        assert_eq!(jobs.len(), 1);
    }

    #[test]
    fn makefile_grammar_builds_one_job_per_line() {
        let jobs = super::advance_all_lines(
            "CC = gcc\n\nall: app\n\n# comment\napp: main.o\n\t$(CC) -o $@ $<\n",
            "makefile",
            true,
        )
        .expect("makefile highlight jobs must build");
        assert_eq!(jobs.len(), 7, "one job per line");
    }

    /// Regression: the PowerShell grammar throws a syntect ParseError on
    /// `using System…;` (C# inside a here-string — real case: runTest.ps1).
    /// One bad line must fall back to plain text for THAT line only and the
    /// file must still get full per-line color jobs.
    #[test]
    fn powershell_grammar_error_on_one_line_does_not_blank_the_file() {
        let script = "# head\nparam([int[]]$Indexes = @())\n@'\nusing System.Runtime.InteropServices;\n'@\nGet-ChildItem\n";
        let jobs = super::advance_all_lines(script, "ps1", true)
            .expect("ps1 highlight jobs must build despite a grammar ParseError");
        assert_eq!(jobs.len(), script.lines().count(), "one job per line");
        let colors: std::collections::BTreeSet<String> = jobs
            .iter()
            .flat_map(|job| job.sections.iter().map(|s| format!("{:?}", s.format.color)))
            .collect();
        assert!(colors.len() > 1, "file must still be colored: {colors:?}");
    }
}
