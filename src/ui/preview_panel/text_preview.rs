//! Read-only text preview inside the preview panel.
//!
//! Supports UTF-8 / UTF-16 (BOM) / ANSI (GBK via MultiByteToWideChar) and
//! caps how many bytes are shown so huge logs do not stall the UI. Content
//! is loaded once per path and cached in egui's temp memory.

use std::path::Path as StdPath;
use std::sync::Arc;

use eframe::egui;

/// Bytes we are willing to read & render. Larger files show a truncation note.


/// Extensions that always get a plain-text preview (read-only). On top of
/// this list, any extension syntect knows (via the embedded defaults plus the
/// MadEdit extras in `syntaxes/`) is previewed as text with highlighting.
pub fn is_text_previewable(ext: &str) -> bool {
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

/// Files above this size use the virtualized viewer (render only visible
/// lines); below it the whole text is one styled widget.
const VIRTUAL_THRESHOLD_BYTES: usize = 2 * 1024 * 1024;

struct CachedText {
    text: Arc<String>,
    /// Total file size in bytes when it was read.
    total_size: u64,
    truncated: bool,
    error: Option<String>,
    /// Virtualization data for big files: byte offset of each line start
    /// (line i spans offsets[i]..offsets[i+1]) and the longest line in chars
    /// (drives the horizontal scroll extent).
    virtual_lines: Option<Arc<VirtualLines>>,
}

#[derive(Default)]
struct VirtualLines {
    /// Byte offsets of line starts, plus the end offset appended last.
    offsets: Vec<u32>,
    /// Longest line in characters (monospace approximation for h-scroll).
    max_line_chars: usize,
}

/// Shared loader result used by text and markdown previews.
pub(crate) struct SharedText {
    pub text: Arc<String>,
    pub truncated: bool,
    pub error: Option<String>,
    pub virtual_lines: Option<Arc<VirtualLines>>,
    /// File size in bytes when it was read (gates full-file highlighting).
    pub total_size: u64,
}

/// Load (with per-path cache) the displayable text of `path`.
pub(crate) fn cached_text(ctx: &egui::Context, path: &StdPath) -> SharedText {
    let id = egui::Id::new("text_preview_cache").with(path.as_os_str());
    ctx.data_mut(|d| {
        if let Some(hit) = d.get_temp::<Arc<CachedText>>(id) {
            return SharedText {
                text: hit.text.clone(),
                truncated: hit.truncated,
                error: hit.error.clone(),
                virtual_lines: hit.virtual_lines.clone(),
                total_size: hit.total_size,
            };
        }
        let loaded: Arc<CachedText> = Arc::new(load_text(path));
        let shared = SharedText {
            text: loaded.text.clone(),
            truncated: loaded.truncated,
            error: loaded.error.clone(),
            virtual_lines: loaded.virtual_lines.clone(),
            total_size: loaded.total_size,
        };
        d.insert_temp(id, loaded);
        shared
    })
}

/// Text preview renders with the embedded Fixedsys Excelsior 3.01 face at a
/// fixed 16 px size (see `fonts.rs`: fsex300 is first in the Monospace family).
const PREVIEW_FONT_SIZE: f32 = 16.0;

/// egui cannot shape U+0009 TAB: neither egui's embedded fonts nor the CJK
/// fallbacks carry a tab glyph, so every tab paints as a tofu box (MadEdit
/// implements tab stops itself, which is why it renders the same file fine).
/// Expand each tab to the next TAB_STOP_COLS column before rendering.
const TAB_STOP_COLS: usize = 4;

/// Expand tabs in one line to `TAB_STOP_COLS` column stops.
fn expand_tabs(line: &str) -> String {
    if !line.contains('\t') {
        return line.to_owned();
    }
    let mut out = String::with_capacity(line.len() + 16);
    let mut col = 0usize;
    for ch in line.chars() {
        if ch == '\t' {
            let next = (col / TAB_STOP_COLS + 1) * TAB_STOP_COLS;
            while col < next {
                out.push(' ');
                col += 1;
            }
        } else if ch == '\n' {
            // Tab stops are PER LINE (like MadEdit): the column counter must
            // reset at every newline, or later lines inherit a growing offset
            // and space-aligned code drifts apart.
            out.push(ch);
            col = 0;
        } else {
            out.push(ch);
            col += 1;
        }
    }
    out
}

/// Win11-Explorer-style: show the file content read-only, white-paper look.
pub fn render_text_preview(ui: &mut egui::Ui, path: &StdPath) {
    // Publish the panel's screen rect: any window click outside it returns
    // the focus to the main window.
    *TEXT_PREVIEW_RECT.lock().unwrap() = Some(ui.max_rect());
    *TEXT_PREVIEW_PATH.lock().unwrap() = Some(path.to_path_buf());
    let cached = cached_text(ui.ctx(), path);

    let text = cached.text.clone();
    if let Some(err) = &cached.error {
        ui.colored_label(egui::Color32::from_rgb(232, 17, 35), err);
        return;
    }

    let dark_mode = ui.visuals().dark_mode;
    let mut focus_after = false;
    let mut selection_after = false;
    // Paper-like background regardless of theme, like Explorer's text preview.
    let paper = if dark_mode {
        egui::Color32::from_rgb(24, 24, 24)
    } else {
        egui::Color32::WHITE
    };
    let text_color = if dark_mode {
        egui::Color32::from_rgb(212, 212, 212)
    } else {
        egui::Color32::from_rgb(32, 32, 32)
    };

    egui::Frame::NONE
        .fill(paper)
        .inner_margin(egui::Margin::same(8))
        .corner_radius(4.0)
        .show(ui, |ui| {
            // Fixed viewport with NO soft wrap: every file line stays exactly
            // one visual line; long lines are reached by horizontal scrolling.
            // Every file goes through the per-line virtualized renderer (small
            // files too): the layout cost stays the same, but it enables the
            // line-number gutter (and later code folding) for every size.
            // Line indices MUST be built on the SAME text that gets rendered:
            // tab expansion changes byte lengths, so the raw-text index would
            // slice mid-character (crash on CJK files containing tabs).
            let (text, virt) = cached_expanded_with_lines(ui.ctx(), path, &text);
            let sel_id = egui::Id::new("text_preview_selection").with(path.as_os_str());
            let mut sel: TextSelection = ui
                .ctx()
                .data_mut(|d| d.get_temp(sel_id).unwrap_or_default());
            // Progressive highlighting for EVERY file size (MadEdit-style:
            // only a bounded batch of lines is colored per frame, so huge
            // files never stall a frame; uncolored lines render plain).
            let jobs = highlighted_jobs(ui.ctx(), path, &text, dark_mode);
            let folds = load_fold_state(ui.ctx(), path, &text);
            let toggled = render_virtual_text(
                ui,
                path,
                &text,
                &cached.text,
                &virt,
                jobs.as_deref().map(Vec::as_slice),
                folds.as_ref().map(|f| &f.model),
                text_color,
                paper,
                &mut sel,
            );
            if let Some(header) = toggled {
                if let Some(mut state) = folds.clone() {
                    state.model.toggle(header);
                    ui.ctx()
                        .data_mut(|d| d.insert_temp(fold_state_id(path), state));
                }
            }
            focus_after = sel.focused;
            selection_after = sel.ordered().is_some_and(|(a, c)| a != c);
            ui.ctx().data_mut(|d| d.insert_temp(sel_id, sel));
        });

    // NOTE: the focus ring is NOT drawn here — this ui lives inside the
    // preview panel's outer scroll container, so a ring drawn here would
    // scroll with the content. content.rs strokes the ring around the
    // container's fixed viewport rect when `text_preview_has_focus()`.

    // Mirror focus/selection to the process-wide atomics the global shortcut
    // handler reads (Ctrl+A / Ctrl+C yield to the focused preview area).
    use std::sync::atomic::Ordering::Relaxed;
    TEXT_PREVIEW_FOCUS.store(focus_after, Relaxed);
    TEXT_PREVIEW_HAS_SELECTION.store(selection_after, Relaxed);
}

/// Tab-expanded copy of the cached text plus its line index, cached per path.
/// Both derive from the SAME string: the index offsets are byte positions into
/// the expanded text, so they must never be mixed with the raw text.
fn cached_expanded_with_lines(
    ctx: &egui::Context,
    path: &StdPath,
    text: &str,
) -> (Arc<String>, Arc<VirtualLines>) {
    let id = egui::Id::new("text_preview_expanded_lines").with(path.as_os_str());
    ctx.data_mut(|d| {
        if let Some(hit) = d.get_temp::<Arc<(Arc<String>, Arc<VirtualLines>)>>(id) {
            return (hit.0.clone(), hit.1.clone());
        }
        let expanded: Arc<String> = Arc::new(expand_tabs(text));
        let lines: Arc<VirtualLines> = Arc::new(build_virtual_lines(&expanded));
        let pair: Arc<(Arc<String>, Arc<VirtualLines>)> =
            Arc::new((expanded.clone(), lines.clone()));
        d.insert_temp(id, pair);
        (expanded, lines)
    })
}

use crate::ui::app::panels::sidebar_panel::list::paint_explorer_chevron;

/// Shared embedded syntax set (defaults + MadEdit extras).
fn syntax_set() -> &'static syntect::parsing::SyntaxSet {
    static SYNTAX_SET: std::sync::OnceLock<syntect::parsing::SyntaxSet> = std::sync::OnceLock::new();
    SYNTAX_SET.get_or_init(load_syntax_set)
}

// == Code folding (model ported from MadEdit's core/fold.rs) ==

use super::fold::FoldModel;

/// Per-file folding state, cached next to the text preview.
#[derive(Clone)]
struct PreviewFolds {
    model: FoldModel,
    /// Text length the candidates were detected on (cheap change sentinel).
    version: u64,
}

fn fold_state_id(path: &StdPath) -> egui::Id {
    egui::Id::new("text_preview_folds").with(path.as_os_str())
}

/// Load (or lazily detect) the fold state of `text`. Folding only engages
/// within the highlight size budget — detection scans every line once — and
/// only for grammars that define a folding style.
fn load_fold_state(ctx: &egui::Context, path: &StdPath, text: &str) -> Option<PreviewFolds> {
    if text.len() > VIRTUAL_THRESHOLD_BYTES {
        return None;
    }
    let id = fold_state_id(path);
    let version = text.len() as u64;
    if let Some(hit) = ctx.data_mut(|d| d.get_temp::<PreviewFolds>(id)) {
        if hit.version == version {
            return Some(hit);
        }
    }
    let set = syntax_set();
    let ext = super::preview_ext(path);
    let syntax = find_preview_syntax(text, &ext, set)?;
    // MadEdit's ztr display type: *.ztrtoml / *.ztr are `[section]` /
    // `[[group]]` key-value structures that fold like INI sections. Their
    // highlight grammar resolves to YAML, which has no folding of its own.
    let syntax_name = if matches!(ext.to_ascii_lowercase().as_str(), "ztrtoml" | "ztr") {
        "ztr".to_string()
    } else {
        syntax.name.clone()
    };
    if super::fold::fold_kind(&syntax_name).is_none() {
        return None;
    }
    // Sanitized text carries LF endings only, so `lines()` is exact.
    let lines: Vec<String> = text.lines().map(str::to_owned).collect();
    let mut model = FoldModel::default();
    model.refresh(&lines, &syntax_name, version);
    if !model.has_candidates() {
        return None;
    }
    let state = PreviewFolds { model, version };
    ctx.data_mut(|d| d.insert_temp(id, state.clone()));
    Some(state)
}

/// Per-line virtualized renderer for every file (MadEdit-style): reserves the
/// full scroll extent, then lays out only the lines currently inside the
/// viewport each frame. A fixed line-number gutter stays pinned to the left
/// edge while the text scrolls underneath it.
#[derive(Clone, Default, Debug)]
struct TextSelection {
    /// (line_idx, char_idx in the EXPANDED line text)
    anchor: Option<(usize, usize)>,
    caret: Option<(usize, usize)>,
    /// The preview text area owns Ctrl+A / Ctrl+C (focus ring drawn).
    focused: bool,
}

// Focus state mirrored to process-wide atomics so the file list's global
// shortcuts (Ctrl+A select all / Ctrl+C copy file) can yield to the preview.
static TEXT_PREVIEW_FOCUS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static TEXT_PREVIEW_HAS_SELECTION: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);
/// Screen rect of the whole preview panel (for click-outside focus checks).
static TEXT_PREVIEW_RECT: std::sync::Mutex<Option<egui::Rect>> = std::sync::Mutex::new(None);
/// Path of the file whose selection state is cached (click-outside clearing).
static TEXT_PREVIEW_PATH: std::sync::Mutex<Option<std::path::PathBuf>> =
    std::sync::Mutex::new(None);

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
        let id = egui::Id::new("text_preview_selection").with(path.as_os_str());
        ctx.data_mut(|d| {
            if let Some(mut sel) = d.get_temp::<TextSelection>(id) {
                sel.anchor = None;
                sel.caret = None;
                sel.focused = false;
                d.insert_temp(id, sel);
            }
        });
    }
}

#[cfg(test)]
static LAST_HIGHLIGHT_RECTS: std::sync::Mutex<Vec<egui::Rect>> = std::sync::Mutex::new(Vec::new());

/// True when the preview text area currently owns the select/copy shortcuts.
pub(crate) fn text_preview_has_focus() -> bool {
    TEXT_PREVIEW_FOCUS.load(std::sync::atomic::Ordering::Relaxed)
}

/// True when the focused preview area has a non-empty selection (Ctrl+C
/// should copy the text, not the selected file).
pub(crate) fn text_preview_has_selection() -> bool {
    TEXT_PREVIEW_HAS_SELECTION.load(std::sync::atomic::Ordering::Relaxed)
}

impl TextSelection {
    fn ordered(&self) -> Option<((usize, usize), (usize, usize))> {
        let (a, c) = self.anchor.zip(self.caret)?;
        Some(if (a.0, a.1) <= (c.0, c.1) { (a, c) } else { (c, a) })
    }

    fn is_empty(&self) -> bool {
        match self.ordered() {
            None => true,
            Some((a, c)) => a == c,
        }
    }
}

/// Expand one line, returning the display text plus, per display char, the
/// index of its ORIGINAL char (a tab's whole expansion maps to the tab).
fn expand_with_map(line: &str) -> (String, Vec<usize>) {
    let mut out = String::with_capacity(line.len() + 16);
    let mut map = Vec::with_capacity(line.len() + 16);
    let mut col = 0usize;
    for (idx, ch) in line.chars().enumerate() {
        if ch == '\t' {
            let next = (col / TAB_STOP_COLS + 1) * TAB_STOP_COLS;
            while col < next {
                out.push(' ');
                map.push(idx);
                col += 1;
            }
        } else {
            out.push(ch);
            map.push(idx);
            col += 1;
        }
    }
    (out, map)
}

fn render_virtual_text(
    ui: &mut egui::Ui,
    path: &StdPath,
    text: &str,
    original: &str,
    virt: &VirtualLines,
    jobs: Option<&[Arc<egui::Galley>]>,
    folds: Option<&FoldModel>,
    text_color: egui::Color32,
    paper: egui::Color32,
    sel: &mut TextSelection,
) -> Option<usize> {
    // Fixed size: the preview always renders at PREVIEW_FONT_SIZE regardless
    // of the global Monospace text style.
    let font_id = egui::FontId::monospace(PREVIEW_FONT_SIZE);
    let row_h = ui.fonts_mut(|f| f.row_height(&font_id)) + 4.0;

    let line_count = virt.offsets.len().saturating_sub(1);
    let char_w = ui.fonts_mut(|f| f.glyph_width(&font_id, 'W').max(1.0));
    // Fold column: 14 px at the gutter's left edge when the file has folds.
    let foldable = folds.is_some_and(|f| f.has_candidates());
    let fold_col_w = if foldable { 14.0 } else { 0.0 };
    // Gutter width: right-aligned numbers padded to the widest line number.
    let gutter_digits = if line_count == 0 { 1 } else { line_count.to_string().len() };
    let gutter_w = (gutter_digits as f32 * char_w + 14.0).max(30.0) + fold_col_w;
    let content_w = ui.available_width().max(
        (virt.max_line_chars as f32) * char_w,
    );

    // Collapsed blocks: total hidden lines and the display-row -> line map
    // (each visible display row skips the hidden lines above it).
    let total_hidden = folds.map_or(0, |f| {
        f.active().iter().map(|r| r.hidden_lines()).sum()
    });
    let visible_rows = line_count.saturating_sub(total_hidden);
    let map_line = |display_row: usize| -> usize {
        let mut line = display_row;
        let mut hidden_before = 0usize;
        if let Some(f) = folds {
            for r in f.active() {
                // The hidden region starts right after the header line; once
                // this display row reaches it, skip the whole hidden block.
                if display_row >= r.header + 1 - hidden_before {
                    line += r.hidden_lines();
                }
                hidden_before += r.hidden_lines();
            }
        }
        line.min(line_count.saturating_sub(1))
    };
    let line_slice = |line_idx: usize| -> &str {
        let start = virt.offsets[line_idx] as usize;
        let end = virt.offsets[line_idx + 1] as usize;
        let slice = &text[start..end];
        slice
            .strip_suffix('\n')
            .unwrap_or(slice)
            .strip_suffix('\r')
            .unwrap_or(slice)
    };

    let sel_range = sel.ordered();
    let mut return_toggled: Option<usize> = None;
    // Right-click menu requests, handled after the scroll area closes (the
    // scroll area owns the text area's response).
    let mut menu_copy = false;
    let mut menu_select_all = false;
    egui::ScrollArea::both()
        .id_salt(("text_preview_virtual", path.as_os_str()))
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let (content_rect, _) = ui.allocate_exact_size(
                egui::vec2(content_w + gutter_w, row_h * visible_rows as f32),
                egui::Sense::hover(),
            );
            let clip = ui.clip_rect();
            let first = (((clip.top() - content_rect.top()) / row_h).floor().max(0.0)) as usize;
            let last = (((clip.bottom() - content_rect.top()) / row_h).ceil() as usize + 1)
                .min(visible_rows);
            let text_left = content_rect.left() + gutter_w;
            let painter = ui.painter();

            // Per visible row: (display row, line idx, display text, galley).
            let mut sel_rows: Vec<(usize, usize, String, Option<Arc<egui::Galley>>)> =
                Vec::with_capacity((last.saturating_sub(first)).max(1));
            let mut hi_rows = 0usize;
            for di in first..last {
                let line_idx = map_line(di);
                let raw_line = line_slice(line_idx);
                // Expand tabs per visible line (cheap: only what is on screen).
                let expanded;
                let line_text = if raw_line.contains('\t') {
                    expanded = expand_tabs(raw_line);
                    &expanded[..]
                } else {
                    raw_line
                };
                let top = content_rect.top() + di as f32 * row_h;
                let galley = if let Some(job) = jobs.and_then(|jobs| jobs.get(line_idx)) {
                    job.clone()
                } else {
                    painter.layout_no_wrap(
                        line_text.to_owned(),
                        font_id.clone(),
                        text_color,
                    )
                };
                // Selection highlight under the text (ordered (start,end)).
                if let Some(((sl, sc), (el, ec))) = sel_range {
                    if line_idx >= sl && line_idx <= el {
                        let c0 = if line_idx == sl { sc } else { 0 };
                        let c1 = if line_idx == el {
                            ec.min(line_text.chars().count())
                        } else {
                            line_text.chars().count()
                        };
                        if c1 > c0 {
                            hi_rows += 1;
                            // pos_from_cursor breaks for a cursor AT the line
                            // end (index == glyph count → x falls back to 0,
                            // producing a zero-width, culled rect): use the
                            // galley's max x for the end-of-line boundary.
                            let line_len = line_text.chars().count();
                            let x0 = galley.pos_from_cursor(egui::text::CCursor::new(c0)).left();
                            let x1 = if c1 >= line_len {
                                galley.size().x
                            } else {
                                galley.pos_from_cursor(egui::text::CCursor::new(c1)).left()
                            };
                            let sel_rect = egui::Rect::from_min_max(
                                egui::pos2(text_left + x0, top),
                                egui::pos2(text_left + x1, top + row_h),
                            );
                            #[cfg(test)]
                            LAST_HIGHLIGHT_RECTS.lock().unwrap().push(sel_rect);
                            painter.rect_filled(
                                sel_rect,
                                0.0,
                                ui.visuals().selection.bg_fill,
                            );
                        }
                    }
                }
                painter.galley(
                    egui::pos2(text_left, top),
                    galley.clone(),
                    text_color,
                );
                sel_rows.push((di, line_idx, line_text.to_owned(), Some(galley)));
            }

            // Gutter strip pinned to the clip's left edge (does NOT scroll
            // horizontally). Painted AFTER the text so scrolled content slides
            // underneath it, never over the numbers.
            let gutter_bg = egui::Rect::from_min_size(
                egui::pos2(clip.left(), clip.top()),
                egui::vec2(gutter_w, clip.height()),
            )
            .intersect(content_rect);
            if !gutter_bg.is_negative() {
                painter.rect_filled(gutter_bg, 0.0, paper);
                painter.line_segment(
                    [
                        egui::pos2(gutter_bg.right(), gutter_bg.top()),
                        egui::pos2(gutter_bg.right(), gutter_bg.bottom()),
                    ],
                    egui::Stroke::new(1.0, text_color.gamma_multiply(0.2)),
                );
                let mut clicked_header = None;
                for di in first..last {
                    let line_idx = map_line(di);
                    let top = content_rect.top() + di as f32 * row_h;
                    // Numbers sit directly left of the fold column (MadEdit
                    // order: numbers → fold arrows → separator → text).
                    let num_galley = painter.layout_no_wrap(
                        (line_idx + 1).to_string(),
                        font_id.clone(),
                        text_color.gamma_multiply(0.65),
                    );
                    let num_w = num_galley.size().x;
                    painter.galley(
                        egui::pos2(gutter_bg.right() - fold_col_w - 8.0 - num_w, top),
                        num_galley,
                        text_color,
                    );
                    // Fold marker: the same hollow vector chevron as the dock
                    // list's arrows (pointing right when collapsed).
                    if let Some(marker) = folds.and_then(|f| f.marker(line_idx)) {
                        let center = egui::pos2(
                            gutter_bg.right() - fold_col_w * 0.5 - 2.0,
                            top + row_h * 0.5,
                        );
                        let hovered = ui.rect_contains_pointer(egui::Rect::from_center_size(
                            center,
                            egui::vec2(fold_col_w, row_h),
                        ));
                        let color = if marker.folded || hovered {
                            text_color
                        } else {
                            text_color.gamma_multiply(0.65)
                        };
                        paint_explorer_chevron(painter, center, !marker.folded, color);
                        if hovered && ui.input(|i| i.pointer.primary_clicked()) {
                            clicked_header = Some(line_idx);
                        }
                    }
                }
                if let Some(header) = clicked_header {
                    // Defer the toggle to the caller: mutating the cached fold
                    // model requires another (non-nested) data lock.
                    return_toggled = Some(header);
                }
            }

            // The WHOLE preview viewport is interactive (MadEdit behavior):
            // clicking the gutter or the empty area below short content must
            // still focus the preview. Text-position hits stay limited to the
            // text columns of existing rows; the right-click menu still only
            // opens over the text area.
            let interact_rect = egui::Rect::from_min_max(
                egui::pos2(clip.left(), clip.top()),
                egui::pos2(clip.right(), clip.bottom()),
            );
            let response = ui.interact(
                interact_rect,
                ui.id().with(("text_preview_sel", path.as_os_str())),
                egui::Sense::click_and_drag(),
            );
            let pointer = response.interact_pointer_pos();
            let hit = |p: egui::Pos2| -> Option<(usize, usize)> {
                if p.x < text_left || first >= last {
                    return None;
                }
                let di = (((p.y - content_rect.top()) / row_h).floor() as isize)
                    .clamp(first as isize, (last - 1) as isize) as usize;
                let line_idx = map_line(di);
                if let Some((_, _, line_text, galley)) =
                    sel_rows.iter().find(|(d, _, _, _)| *d == di)
                {
                    let col = galley
                        .as_ref()
                        .map(|g| g.cursor_from_pos(egui::vec2(p.x - text_left, 0.0)).index.0)
                        .unwrap_or_else(|| {
                            ((p.x - text_left) / char_w)
                                .round()
                                .max(0.0) as usize
                        })
                        .min(line_text.chars().count());
                    return Some((line_idx, col));
                }
                None
            };
            // Clicking OUTSIDE the preview panel (file list, toolbar, other
            // panels) returns the focus to the main window. Clicks INSIDE the
            // panel always keep/gain the focus now — the gutter and the empty
            // area below short content clear the selection but still focus the
            // preview (handled by the `pressed` branch below). Only PRIMARY
            // clicks do this: a secondary click opens the menu and must keep
            // the selection it is about to copy.
            if sel.focused && ui.input(|i| i.pointer.primary_clicked()) {
                let panel = TEXT_PREVIEW_RECT.lock().unwrap();
                let inside_panel = ui
                    .input(|i| i.pointer.interact_pos())
                    .and_then(|p| panel.map(|r| r.contains(p)))
                    .unwrap_or(false);
                drop(panel);
                if !inside_panel {
                    sel.anchor = None;
                    sel.caret = None;
                    sel.focused = false;
                }
            }
            // Right-click inside the preview viewport: focus the preview and
            // offer the two editing commands it supports. The menu itself is
            // still a TEXT-area feature: a right-click over the gutter / empty
            // area only focuses, it never opens the menu. NOTE: an open popup
            // must keep having `context_menu` called EVERY frame or egui stops
            // rendering it — and `interact_pointer_pos()` is Some ONLY on
            // frames with an actual click/drag — so an open menu bypasses the
            // position gate.
            if response.secondary_clicked() {
                sel.focused = true;
            }
            let menu_open = response.context_menu_opened();
            let menu_over_text = ui
                .input(|i| i.pointer.interact_pos())
                .map_or(false, |p| p.x >= text_left && p.y < content_rect.bottom());
            if menu_open || (response.secondary_clicked() && menu_over_text) {
                response.context_menu(|ui| {
                if ui
                    .button(rust_i18n::t!("preview.text_select_all"))
                    .clicked()
                {
                    menu_select_all = true;
                    ui.close();
                }
                if ui
                    .add_enabled(
                        !sel.is_empty(),
                        egui::Button::new(rust_i18n::t!("preview.text_copy")),
                    )
                    .clicked()
                {
                    menu_copy = true;
                    ui.close();
                }
                });
            }
            let pressed = response.drag_started() || response.clicked();
            let dragging = response.dragged();
            if pressed {
                if let Some(p) = pointer {
                    // Any click inside the preview viewport focuses it.
                    sel.focused = true;
                    // A caret/selection is only placed on the TEXT columns of
                    // existing rows; the gutter and the empty area below short
                    // content just clear the selection (focus stays).
                    if p.x >= text_left && p.y < content_rect.bottom() {
                        if let Some(pos) = hit(p) {
                            sel.anchor = Some(pos);
                            sel.caret = Some(pos);
                        }
                    } else {
                        sel.anchor = None;
                        sel.caret = None;
                    }
                }
            } else if dragging {
                if let Some(p) = pointer {
                    if let Some(pos) = hit(p) {
                        sel.caret = Some(pos);
                    }
                }
            }

            // Escape clears the selection and gives the shortcuts back.
            let escape_pressed = ui.input(|i| i.key_pressed(egui::Key::Escape));
            if escape_pressed && sel.focused {
                sel.anchor = None;
                sel.caret = None;
                sel.focused = false;
            }
        });

    // Ctrl+A selects the whole (expanded) document; Ctrl+C copies with tabs
    // restored from the original text. The right-click menu drives the exact
    // same two commands, so both paths share these helpers.
    let (copy_requested, select_all) = ui.input(|i| {
        let copy = matches!(
            i.events.iter().find(|e| matches!(e, egui::Event::Copy)),
            Some(egui::Event::Copy)
        );
        // Only the focused preview owns Ctrl+A (the file list has its own).
        (copy, i.key_pressed(egui::Key::A) && i.modifiers.ctrl && sel.focused)
    });
    if select_all || menu_select_all {
        let last_len = line_count.checked_sub(1).map_or(0, |last| line_slice(last).chars().count());
        select_all_text(sel, line_count, last_len);
    }
    if copy_requested || menu_copy {
        if let Some(text) = selected_text(sel, original) {
            ui.ctx().copy_text(text);
        }
    }

    return_toggled
}

/// Select the whole document (Ctrl+A / context menu 全选). `line_count` and
/// `last_line_len` describe the EXPANDED text, which is what the selection
/// indices address.
fn select_all_text(sel: &mut TextSelection, line_count: usize, last_line_len: usize) {
    if line_count == 0 {
        return;
    }
    sel.anchor = Some((0, 0));
    sel.caret = Some((line_count - 1, last_line_len));
    sel.focused = true;
}

/// Clipboard text of the current selection. The renderer works on tab-expanded
/// lines, but the clipboard must get the file's REAL characters: every used
/// display column maps back to its original char (a tab's expansion maps to
/// the tab), so the copied block keeps tab-indented code intact.
fn selected_text(sel: &TextSelection, original: &str) -> Option<String> {
    let ((sl, sc), (el, ec)) = sel.ordered()?;
    if sel.is_empty() {
        return None;
    }
    let original_lines: Vec<&str> = original.split('\n').collect();
    let mut parts: Vec<String> = Vec::new();
    for line_idx in sl..=el {
        let orig = original_lines.get(line_idx).copied().unwrap_or("");
        let (expanded, map) = expand_with_map(orig);
        let char_count = expanded.chars().count();
        let c0 = if line_idx == sl {
            sc.min(char_count)
        } else {
            0
        };
        let c1 = if line_idx == el {
            ec.min(char_count)
        } else {
            char_count
        };
        let mut used: Vec<usize> = (c0..c1).map(|i| map.get(i).copied().unwrap_or(0)).collect();
        used.sort_unstable();
        used.dedup();
        let chars: Vec<char> = orig.chars().collect();
        parts.push(
            used.iter()
                .map(|&i| chars.get(i).copied().unwrap_or('\0'))
                .filter(|c| *c != '\0')
                .collect(),
        );
    }
    Some(parts.join("\n"))
}

// == Syntax highlighting (syntect) 閳光偓閳光偓閳光偓閳光偓閳光偓閳光偓閳光偓閳光偓閳光偓閳光偓閳光偓閳光偓閳光偓閳光偓閳光偓閳光偓閳光偓閳光偓閳光偓閳光偓閳光偓閳光偓閳光偓閳光偓閳光偓閳光偓閳光偓閳光偓閳光偓閳光偓閳光偓閳光偓閳光偓閳光偓閳光偓閳光偓閳光偓閳光偓閳光偓閳光偓閳光偓閳光偓閳光偓

/// Highlighted galley job per line, cached per path. `None` = no matching
/// syntax (plain rendering). One `LayoutJob` per line lets the virtualized
/// renderer paint only the visible lines while keeping syntect coloring.
///
/// Highlighting is PROGRESSIVE (MadEdit-style): only a bounded batch of lines
/// is colored per frame and appended to the cached galley list, so a 100 MB
/// log colors itself while you scroll without ever stalling a frame. Lines
/// beyond the colored prefix render as plain text until the pass reaches them.
#[allow(clippy::type_complexity)]
fn highlighted_jobs(
    ctx: &egui::Context,
    path: &StdPath,
    text: &str,
    dark_mode: bool,
) -> Option<Arc<Vec<Arc<egui::Galley>>>> {
    // Dotfile-aware extension (mod.rs): `.gitignore` → "gitignore", etc.
    let ext = super::preview_ext(path);
    let id = egui::Id::new("text_highlight_cache")
        .with(path.as_os_str())
        .with(ext.as_str())
        .with(dark_mode);

    // syntect's `HighlightLines` is NOT Send/Sync (onig regex raw pointers),
    // so the sequential state lives in a UI-thread-local table (egui only ever
    // renders on one thread); egui's temp map keeps the Send+Sync galley
    // snapshot.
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
        let lazy = map.entry(id).or_insert(LazyHighlight {
            galleys: Vec::new(),
            highlighter: None,
            done: false,
        });
        if lazy.highlighter.is_none() && lazy.galleys.is_empty() {
            let syntax = find_preview_syntax(text, &ext, syntax_set())?;
            lazy.highlighter = Some(syntect::easy::HighlightLines::new(
                syntax,
                preview_theme(dark_mode),
            ));
        }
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

/// Per-file progressive highlight state, cached in the egui temp map.
struct LazyHighlight {
    /// One galley per colored line; lines beyond render as plain text.
    galleys: Vec<Arc<egui::Galley>>,
    /// Sequential syntect state; `None` is never used (cache only built with
    /// a resolved syntax).
    highlighter: Option<syntect::easy::HighlightLines<'static>>,
    done: bool,
}

impl LazyHighlight {
    /// Color up to `max` further lines of `text`, returning their jobs. A
    /// line whose grammar pass FAILS (syntect ParseError, e.g. the PowerShell
    /// grammar choking on C# inside a here-string) falls back to plain theme
    /// foreground for THAT line only — MadEdit does the same: one bad line
    /// never blanks the color of the whole file.
    fn advance(&mut self, text: &str, max: usize) -> Vec<egui::text::LayoutJob> {
        use syntect::util::LinesWithEndings;

        let total = text.lines().count();
        let start = self.galleys.len();
        if start >= total {
            self.done = true;
            return Vec::new();
        }
        let end = (start + max).min(total);
        let font_id = egui::FontId::monospace(PREVIEW_FONT_SIZE);
        let highlighter = match self.highlighter.as_mut() {
            Some(h) => h,
            None => return Vec::new(),
        };
        let syntax_set = syntax_set();
        let mut jobs = Vec::with_capacity(end - start);
        for line in LinesWithEndings::from(text).skip(start).take(end - start) {
            let job = match highlighter.highlight_line(line, syntax_set) {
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

/// Build one colored `LayoutJob` per line using syntect's default theme sets.
/// Returns `None` when no syntax definition matches (extension or content).
/// A per-line grammar failure falls back to plain text for that line only.
fn build_highlight_jobs(
    text: &str,
    ext: &str,
    dark_mode: bool,
) -> Option<Vec<Arc<egui::text::LayoutJob>>> {
    let theme = preview_theme(dark_mode);
    let syntax_set = syntax_set();
    let syntax = find_preview_syntax(text, ext, syntax_set)?;

    let mut highlighter = syntect::easy::HighlightLines::new(syntax, theme);
    let mut jobs = Vec::new();
    let font_id = egui::FontId::monospace(PREVIEW_FONT_SIZE);

    for line in syntect::util::LinesWithEndings::from(text) {
        let job = match highlighter.highlight_line(line, syntax_set) {
            Ok(ranges) => ranges_to_job(&ranges, &font_id),
            Err(_) => {
                let style = syntect::highlighting::Style::default();
                ranges_to_job(&[(style, line)], &font_id)
            }
        };
        jobs.push(Arc::new(job));
    }
    Some(jobs)
}

/// Resolve the preview grammar for a file: extension → alias → content
/// sniffing. Shared by highlighting and code folding.
fn find_preview_syntax<'a>(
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
fn detect_syntax_by_content<'a>(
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
        ("INI.sublime-syntax", include_str!("../../../assets/syntaxes/INI.sublime-syntax")),
        ("GitIgnore.sublime-syntax", include_str!("../../../assets/syntaxes/GitIgnore.sublime-syntax")),
        ("Squirrel.sublime-syntax", include_str!("../../../assets/syntaxes/Squirrel.sublime-syntax")),
        ("PowerShell.sublime-syntax", include_str!("../../../assets/syntaxes/PowerShell.sublime-syntax")),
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
    use std::sync::OnceLock;
    static SYNTAX_SET: OnceLock<syntect::parsing::SyntaxSet> = OnceLock::new();
    let set = SYNTAX_SET.get_or_init(load_syntax_set);
    set.find_syntax_by_extension(&ext.to_ascii_lowercase())
        .is_some()
}

fn load_text(path: &StdPath) -> CachedText {
    match std::fs::read(path) {
        Ok(bytes) => {
            let total_size = bytes.len() as u64;
            // No truncation: big files load in full and are rendered through
            // the virtualized viewer (only visible lines hit the layout pass).
            let take = bytes.len();
            // Back the cut off to the nearest multi-byte char boundary so the
            // strict UTF-8 check does not fail on a half character (a 600 KB
            // UTF-8 file cut at 256 KB would otherwise be misdetected).
            let mut end = take;
            while end > 0
                && end < bytes.len()
                && (bytes[end] & 0xC0) == 0x80
            {
                end -= 1;
            }
            let slice = &bytes[..end];
            // Align the cut to a UTF-16 boundary when the file has a BOM.
            let slice = if (slice.len() % 2 == 1) && has_utf16_bom(&bytes) {
                &slice[..slice.len() - 1]
            } else {
                slice
            };
            let text = decode(slice, &bytes);
            // Render like a plain text editor: normalize CRLF → LF, lone CR →
            // LF, and replace any other control characters with a space so no
            // raw control glyphs ever reach the screen.
            let text = sanitize_for_display(&text);
            // Every file renders through the per-line path (line-number
            // gutter), so build the line index regardless of size. The O(n)
            // scan is cheap — a 2 MB file indexes in well under a millisecond.
            let virtual_lines = Some(Arc::new(build_virtual_lines(&text)));
            CachedText {
                text: Arc::new(text),
                total_size,
                truncated: false,
                error: None,
                virtual_lines,
            }
        }
        Err(e) => CachedText {
            text: Arc::new(String::new()),
            total_size: 0,
            truncated: false,
            error: Some(format!("{}: {}", path.display(), e)),
            virtual_lines: None,
        },
    }
}

/// Split `text` into line-start byte offsets (1 per line, plus the end).
fn build_virtual_lines(text: &str) -> VirtualLines {
    let mut offsets = vec![0u32];
    let mut max_line_chars = 0usize;
    let mut line_start = 0usize;
    let mut line_tabs = 0usize;
    for (idx, ch) in text.char_indices() {
        if ch == '\n' {
            let len = idx - line_start;
            // Tabs expand to TAB_STOP_COLS columns at render time; account for
            // the extra width in the horizontal scroll extent.
            max_line_chars = max_line_chars.max(len + line_tabs * (TAB_STOP_COLS - 1));
            offsets.push((idx + 1) as u32);
            line_start = idx + 1;
            line_tabs = 0;
        } else if ch == '\t' {
            line_tabs += 1;
        }
    }
    // Final line without trailing newline. When the text ends with '\n' the
    // last offset already equals text.len() — pushing again would create a
    // phantom empty last line (broke selection limits and fold math).
    if line_start < text.len() {
        let len = text.len() - line_start;
        max_line_chars = max_line_chars.max(len + line_tabs * (TAB_STOP_COLS - 1));
        offsets.push(text.len() as u32);
    }
    VirtualLines {
        offsets,
        // Rough cap: multibyte chars overcount slightly; harmless for scroll extent.
        max_line_chars: max_line_chars.min(u32::MAX as usize),
    }
}

fn has_utf16_bom(bytes: &[u8]) -> bool {
    bytes.starts_with(&[0xFF, 0xFE]) || bytes.starts_with(&[0xFE, 0xFF])
}

/// Normalize line endings and hide control characters: CRLF → LF, lone CR →
/// LF, any other C0/C1 control → space. `\t` is kept (the viewer renders it
/// as columns). Runs once at load time so every render path (highlighted,
/// plain, virtualized) shows clean editor-style text.
fn sanitize_for_display(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '\r' => {
                if chars.peek() != Some(&'\n') {
                    out.push('\n');
                }
            }
            '\n' | '\t' => out.push(ch),
            c if c.is_control() => out.push(' '),
            c => out.push(c),
        }
    }
    out
}

/// Auto-detect encoding and decode, following the same chain as MadEdit
/// (`encoding_rs` + `chardetng`):
/// BOM → BOM-less UTF-16 guess → strict UTF-8 → content sniffing
/// (GBK/Big5/Shift_JIS/…) → East-Asian candidate encodings → lossy GBK.
fn decode(slice: &[u8], _all: &[u8]) -> String {
    use encoding_rs::{GB18030, BIG5, EUC_JP, EUC_KR, SHIFT_JIS, UTF_8};

    // 1. BOM: handle the three BOMs explicitly.
    if slice.starts_with(&[0xEF, 0xBB, 0xBF]) {
        let (text, _, _) = UTF_8.decode(&slice[3..]);
        return text.into_owned();
    }
    if slice.starts_with(&[0xFF, 0xFE]) || slice.starts_with(&[0xFE, 0xFF]) {
        let enc = if slice[0] == 0xFF { encoding_rs::UTF_16LE } else { encoding_rs::UTF_16BE };
        let (text, _, _) = enc.decode(&slice[2..]);
        return text.into_owned();
    }

    // 2. BOM-less UTF-16 guess (many zeros on the odd/even lanes).
    if let Some(enc) = guess_utf16(slice) {
        let (text, _, had_errors) = enc.decode(slice);
        if !had_errors {
            return text.into_owned();
        }
    }

    // 3. Strict UTF-8 (no replacement chars).
    if let Ok(text) = std::str::from_utf8(slice) {
        return text.to_owned();
    }

    // 4. Content sniffing — avoids the classic GBK-decoded-as-Big5 mojibake.
    let mut detector = chardetng::EncodingDetector::new();
    detector.feed(slice, true);
    let guessed = detector.guess(None, false);
    if guessed != UTF_8
        && guessed != encoding_rs::UTF_16LE
        && guessed != encoding_rs::UTF_16BE
    {
        let (text, _, had_errors) = guessed.decode(slice);
        if !had_errors {
            return text.into_owned();
        }
    }

    // 5. Candidate encodings: first one that decodes without errors wins.
    for enc in [GB18030, BIG5, SHIFT_JIS, EUC_KR, EUC_JP] {
        let (text, _, had_errors) = enc.decode(slice);
        if !had_errors {
            return text.into_owned();
        }
    }

    // 6. Last resort: ANSI code page (GBK on zh-CN systems), lossy.
    ansi_to_string(slice)
}

fn guess_utf16(sample: &[u8]) -> Option<&'static encoding_rs::Encoding> {
    if sample.len() < 4 {
        return None;
    }
    let pairs = sample.len() / 2;
    let even_zero = sample.iter().step_by(2).filter(|&&b| b == 0).count();
    let odd_zero = sample.iter().skip(1).step_by(2).filter(|&&b| b == 0).count();
    if odd_zero * 10 > pairs * 4 && even_zero * 50 < pairs {
        Some(encoding_rs::UTF_16LE)
    } else if even_zero * 10 > pairs * 4 && odd_zero * 50 < pairs {
        Some(encoding_rs::UTF_16BE)
    } else {
        None
    }
}

#[cfg(windows)]
fn ansi_to_string(bytes: &[u8]) -> String {
    use windows::Win32::Globalization::{
        MultiByteToWideChar, MULTI_BYTE_TO_WIDE_CHAR_FLAGS,
    };
    const CP_ACP: u32 = 0;
    let flags = MULTI_BYTE_TO_WIDE_CHAR_FLAGS(0);
    let len = unsafe { MultiByteToWideChar(CP_ACP, flags, bytes, None) };
    if len <= 0 {
        return String::from_utf8_lossy(bytes).into_owned();
    }
    let mut buf = vec![0u16; len as usize];
    let written = unsafe { MultiByteToWideChar(CP_ACP, flags, bytes, Some(&mut buf)) };
    if written <= 0 {
        String::from_utf8_lossy(bytes).into_owned()
    } else {
        String::from_utf16_lossy(&buf[..written as usize])
    }
}

#[cfg(not(windows))]
fn ansi_to_string(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

#[cfg(test)]
mod selection_tests {
    use super::*;
    use eframe::egui::{Context, Event, PointerButton, RawInput, Vec2};

    /// Render the preview for `content` under the given file name and simulate
    /// a press-drag-release inside the text area. Returns the selection state
    /// that render_text_preview persisted for the path.
    fn drag_select(file_name: &str, content: &str, from: egui::Pos2, to: egui::Pos2) -> TextSelection {
        let dir = std::env::temp_dir().join(format!("mtt_sel_test_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(file_name);
        std::fs::write(&path, content).unwrap();

        let ctx = Context::default();
        let mut t = 0.0f64;
        let mut run = |events: Vec<Event>| {
            t += 0.05;
            let input = RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    Vec2::new(800.0, 600.0),
                )),
                time: Some(t),
                events,
                ..Default::default()
            };
            ctx.run_ui(input, |ui| {
                render_text_preview(ui, &path);
            });
        };
        run(vec![]);
        // Frame 1: press at `from`.
        run(vec![
            Event::PointerButton { pos: from, button: PointerButton::Primary, pressed: true, modifiers: Default::default() },
            Event::PointerMoved(from),
        ]);
        // Frames 2-4: drag towards `to`.
        for step in 1..=3 {
            let pos = egui::pos2(
                from.x + (to.x - from.x) * (step as f32 / 3.0),
                from.y + (to.y - from.y) * (step as f32 / 3.0),
            );
            run(vec![Event::PointerMoved(pos)]);
        }
        run(vec![
            Event::PointerButton { pos: to, button: PointerButton::Primary, pressed: false, modifiers: Default::default() },
        ]);
        run(vec![]);
        let id = egui::Id::new("text_preview_selection").with(path.as_os_str());
        let sel = ctx.data(|d| d.get_temp::<TextSelection>(id).unwrap_or_default());
        let _ = std::fs::remove_file(&path);
        sel
    }

    /// Regression: files whose extension has no syntax definition (e.g.
    /// `*.ztrtoml.result`) use the plain rendering path and must be selectable
    /// exactly like highlighted ones.
    #[test]
    fn plain_extension_files_are_drag_selectable() {
        let content = "组 [sparrow]: 来源目录 D:/OpenSource/sparrow\n组 [sparrow]: 采集到 90 个文件\n输出文件: out.zip\n第四行内容\n第五行内容";
        let from = egui::pos2(150.0, 30.0);
        let to = egui::pos2(150.0, 60.0);
        let sel = drag_select("probe.ztrtoml.result", content, from, to);
        assert!(!sel.is_empty(), "plain file drag produced no selection: {sel:?}");
        let sel2 = drag_select("probe.ztrtoml", "a\t= 1\nb\t= 2\nc\t= 3", from, to);
        println!("plain sel = {sel:?}");
        println!("highlighted sel = {sel2:?}");
        assert!(!sel2.is_empty(), "highlighted file drag produced no selection: {sel2:?}");
    }

    /// The selection highlight must be PAINTED for both rendering paths.
    /// Pre-set a selection, render one frame, tessellate, and count the
    /// triangles painted with the selection background color.
    #[test]
    fn selection_highlight_is_painted_for_plain_and_highlighted_paths() {
        let cases: [(&str, &str); 2] = [
            ("probe.ztrtoml.result", "plain line one\nplain line two\nplain line three\n"),
            ("probe.ztrtoml", "one\t= 1\ntwo\t= 2\nthree\t= 3\n"),
        ];
        for (file_name, content) in cases {
            let dir = std::env::temp_dir().join(format!("mtt_sel_paint_{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            let path = dir.join(file_name);
            std::fs::write(&path, content).unwrap();
            let ctx = Context::default();
            // Pre-set a selection: lines 0..=1, full width.
            let sel_id = egui::Id::new("text_preview_selection").with(path.as_os_str());
            ctx.data_mut(|d| {
                d.insert_temp(
                    sel_id,
                    TextSelection {
                        anchor: Some((0, 0)),
                        caret: Some((1, 10)),
                        focused: true,
                    },
                )
            });
            let mut t = 0.0f64;
            let mut sel_color: Option<egui::Color32> = None;
            let mut full_output: Option<egui::FullOutput> = None;
            for _ in 0..2 {
                t += 0.05;
                let input = RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        Vec2::new(800.0, 600.0),
                    )),
                    time: Some(t),
                    ..Default::default()
                };
                let out = ctx.run_ui(input, |ui| {
                    render_text_preview(ui, &path);
                    sel_color = Some(ui.visuals().selection.bg_fill);
                });
                full_output = Some(out);
            }
            // Tessellate the whole output and look for the selection color.
            let sel_color = sel_color.expect("run_ui never executed");
            let shapes = ctx.tessellate(full_output.expect("run").shapes, 1.0);
            let rects_drawn = LAST_HIGHLIGHT_RECTS.lock().unwrap().clone();
            println!("rects drawn = {rects_drawn:?}");
            let sel_vertices: Vec<_> = shapes
                .iter()
                .filter_map(|cs| match &cs.primitive {
                    egui::epaint::Primitive::Mesh(mesh) => Some(mesh),
                    _ => None,
                })
                .flat_map(|m| m.vertices.iter())
                .filter(|v| v.color == sel_color)
                .collect();
            let state_sel = ctx.data(|d| d.get_temp::<TextSelection>(sel_id));
            assert!(
                !sel_vertices.is_empty(),
                "{file_name}: selection highlight color {sel_color:?} never painted"
            );
            // Multi-row selection (lines 0..=1) must paint highlight vertices
            // on BOTH rows: distinct y positions beyond one row height.
            let min_y = sel_vertices.iter().map(|v| v.pos.y).fold(f32::INFINITY, f32::min);
            let max_y = sel_vertices.iter().map(|v| v.pos.y).fold(f32::NEG_INFINITY, f32::max);
            // Colors present in the FIRST selected row's band (diagnostics).
            let row0_y0 = min_y - 24.0;
            let row0_band: std::collections::BTreeMap<String, usize> = shapes
                .iter()
                .filter_map(|cs| match &cs.primitive {
                    egui::epaint::Primitive::Mesh(mesh) => Some(mesh),
                    _ => None,
                })
                .flat_map(|m| m.vertices.iter())
                .filter(|v| v.pos.y >= row0_y0 && v.pos.y <= min_y)
                .map(|v| format!("{:?}", v.color))
                .fold(std::collections::BTreeMap::new(), |mut acc, c| {
                    *acc.entry(c).or_insert(0) += 1;
                    acc
                });
            assert!(
                max_y - min_y > 24.0,
                "{file_name}: highlight spans only {min_y}..{max_y}px — other rows not painted | sel_color={sel_color:?} | renderer: {state_sel:?} | row0band: {row0_band:?}"
            );
            let _ = std::fs::remove_file(&path);
        }
    }

    // == Right-click menu (全选 / 复制) ==

    fn temp_preview(name: &str, content: &str) -> (std::path::PathBuf, Context) {
        let dir = std::env::temp_dir().join(format!("mtt_menu_test_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(name);
        std::fs::write(&path, content).unwrap();
        (path, Context::default())
    }

    fn run_preview(ctx: &Context, path: &std::path::Path, t: &mut f64, events: Vec<Event>) {
        *t += 0.05;
        let input = RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                Vec2::new(800.0, 600.0),
            )),
            time: Some(*t),
            events,
            ..Default::default()
        };
        ctx.run_ui(input, |ui| {
            render_text_preview(ui, path);
        });
    }

    fn click_button(
        pos: egui::Pos2,
        button: PointerButton,
        pressed: bool,
    ) -> Event {
        Event::PointerButton {
            pos,
            button,
            pressed,
            modifiers: Default::default(),
        }
    }

    /// The clipboard text of a selection keeps the file's REAL tabs: the
    /// renderer works on tab-expanded lines, copying must not leak spaces.
    #[test]
    fn copied_text_restores_tabs_from_the_original_lines() {
        let original = "a\tb\n\tkey = 1\nlast line";
        let sel = TextSelection {
            anchor: Some((0, 0)),
            caret: Some((2, 2)),
            focused: true,
        };
        assert_eq!(
            selected_text(&sel, original).as_deref(),
            Some("a\tb\n\tkey = 1\nla")
        );
        let empty = TextSelection {
            anchor: Some((1, 1)),
            caret: Some((1, 1)),
            focused: true,
        };
        assert!(selected_text(&empty, original).is_none());
    }

    /// 全选 covers the whole expanded document and takes the focus with it.
    #[test]
    fn select_all_covers_every_line_and_takes_focus() {
        let mut sel = TextSelection::default();
        select_all_text(&mut sel, 3, 5);
        assert_eq!(sel.anchor, Some((0, 0)));
        assert_eq!(sel.caret, Some((2, 5)));
        assert!(sel.focused);
        // An empty document has nothing to select.
        let mut empty = TextSelection::default();
        select_all_text(&mut empty, 0, 0);
        assert!(empty.ordered().is_none());
    }

    /// Right-click on the TEXT keeps the selection (that is the copy target)
    /// and opens the two-command menu.
    #[test]
    fn right_click_in_the_text_area_keeps_selection_and_opens_menu() {
        let content = "第一行内容 abc\n第二行内容 def\n第三行内容 ghi\n";
        // Distinct file names: tests run in parallel in ONE process sharing one
        // temp dir — a same-named file deleted by the gutter test's cleanup
        // used to yank the file out from under this test's render frame.
        let (path, ctx) = temp_preview("probe_menu.txt", content);
        let sel_id = egui::Id::new("text_preview_selection").with(path.as_os_str());
        ctx.data_mut(|d| {
            d.insert_temp(
                sel_id,
                TextSelection {
                    anchor: Some((0, 0)),
                    caret: Some((1, 4)),
                    focused: true,
                },
            )
        });
        let mut t = 0.0f64;
        run_preview(&ctx, &path, &mut t, vec![]);
        // Frame 1: press the secondary button over the second line.
        let pos = egui::pos2(150.0, 45.0);
        run_preview(
            &ctx,
            &path,
            &mut t,
            vec![Event::PointerMoved(pos), click_button(pos, PointerButton::Secondary, true)],
        );
        // Frame 2: release → the click (and the menu) registers.
        run_preview(
            &ctx,
            &path,
            &mut t,
            vec![click_button(pos, PointerButton::Secondary, false)],
        );
        let sel = ctx
            .data(|d| d.get_temp::<TextSelection>(sel_id))
            .unwrap_or_default();
        assert!(sel.focused, "right-click must focus the preview: {sel:?}");
        assert!(
            !sel.is_empty(),
            "right-click must keep the selection it offers to copy: {sel:?}"
        );
        assert!(
            egui::Popup::is_any_open(&ctx),
            "right-clicking the text area must open the menu"
        );
        let _ = std::fs::remove_file(&path);
    }

    /// The menu belongs to the text area only: the line-number gutter neither
    /// opens it nor throws the selection away.
    #[test]
    fn right_click_on_the_gutter_does_not_open_the_menu() {
        let content = "第一行内容 abc\n第二行内容 def\n第三行内容 ghi\n";
        let (path, ctx) = temp_preview("probe.txt", content);
        let sel_id = egui::Id::new("text_preview_selection").with(path.as_os_str());
        ctx.data_mut(|d| {
            d.insert_temp(
                sel_id,
                TextSelection {
                    anchor: Some((0, 0)),
                    caret: Some((1, 4)),
                    focused: true,
                },
            )
        });
        let mut t = 0.0f64;
        run_preview(&ctx, &path, &mut t, vec![]);
        // x = 5 sits inside the line-number gutter.
        let pos = egui::pos2(5.0, 45.0);
        run_preview(
            &ctx,
            &path,
            &mut t,
            vec![Event::PointerMoved(pos), click_button(pos, PointerButton::Secondary, true)],
        );
        run_preview(
            &ctx,
            &path,
            &mut t,
            vec![click_button(pos, PointerButton::Secondary, false)],
        );
        assert!(
            !egui::Popup::is_any_open(&ctx),
            "the gutter must not open the preview menu"
        );
        let sel = ctx
            .data(|d| d.get_temp::<TextSelection>(sel_id))
            .unwrap_or_default();
        assert!(
            !sel.is_empty(),
            "a right-click on the gutter must not clear the selection: {sel:?}"
        );
        assert!(
            sel.focused,
            "a right-click anywhere in the preview viewport must focus it: {sel:?}"
        );
        let _ = std::fs::remove_file(&path);
    }

    /// Any PRIMARY click inside the preview viewport focuses it — including
    /// the line-number gutter and the empty area below short content (both
    /// used to steal the focus back to the main window).
    #[test]
    fn clicks_on_the_gutter_and_empty_area_focus_the_preview() {
        let content = "one line only\n";
        let (path, ctx) = temp_preview("short.txt", content);
        let sel_id = egui::Id::new("text_preview_selection").with(path.as_os_str());
        // Start UNfocused: the old behavior could never gain focus from these
        // clicks at all.
        let mut t = 0.0f64;
        run_preview(&ctx, &path, &mut t, vec![]);
        // (3, 300) — inside the viewport but far below the single text row.
        let empty = egui::pos2(400.0, 300.0);
        run_preview(
            &ctx,
            &path,
            &mut t,
            vec![Event::PointerMoved(empty), click_button(empty, PointerButton::Primary, true)],
        );
        run_preview(&ctx, &path, &mut t, vec![click_button(empty, PointerButton::Primary, false)]);
        let sel = ctx
            .data(|d| d.get_temp::<TextSelection>(sel_id))
            .unwrap_or_default();
        assert!(sel.focused, "a click on the empty area below the text must focus the preview: {sel:?}");
        assert!(sel.is_empty(), "the empty-area click must not place a caret: {sel:?}");

        // Gutter click: gains focus, still no selection.
        let gutter = egui::pos2(5.0, 12.0);
        run_preview(
            &ctx,
            &path,
            &mut t,
            vec![Event::PointerMoved(gutter), click_button(gutter, PointerButton::Primary, true)],
        );
        run_preview(&ctx, &path, &mut t, vec![click_button(gutter, PointerButton::Primary, false)]);
        let sel = ctx
            .data(|d| d.get_temp::<TextSelection>(sel_id))
            .unwrap_or_default();
        assert!(sel.focused, "a primary click on the gutter must focus the preview: {sel:?}");
        assert!(sel.is_empty());
        let _ = std::fs::remove_file(&path);
    }

    /// A PRIMARY click on the TEXT rows still places the caret (and focuses).
    #[test]
    fn text_click_still_places_the_caret() {
        let content = "hello world\nsecond line\n";
        let (path, ctx) = temp_preview("caret.txt", content);
        let sel_id = egui::Id::new("text_preview_selection").with(path.as_os_str());
        let mut t = 0.0f64;
        run_preview(&ctx, &path, &mut t, vec![]);
        let pos = egui::pos2(80.0, 12.0);
        run_preview(
            &ctx,
            &path,
            &mut t,
            vec![Event::PointerMoved(pos), click_button(pos, PointerButton::Primary, true)],
        );
        run_preview(&ctx, &path, &mut t, vec![click_button(pos, PointerButton::Primary, false)]);
        let sel = ctx
            .data(|d| d.get_temp::<TextSelection>(sel_id))
            .unwrap_or_default();
        assert!(sel.focused);
        assert!(
            matches!(sel.caret, Some((0, c)) if c > 0),
            "click at x=80 must land on the first row's text, got {sel:?}"
        );
        let _ = std::fs::remove_file(&path);
    }
}

#[cfg(test)]
mod encoding_tests {
    #[test]
    fn sanitize_normalizes_line_endings_and_controls() {
        assert_eq!(super::sanitize_for_display("a\r\nb\rc\nd"), "a\nb\nc\nd");
        assert_eq!(super::sanitize_for_display("x\u{1}[31my\u{7}z"), "x [31my z");
        assert_eq!(super::sanitize_for_display("tab\tkept"), "tab\tkept");
    }

    /// Tab stops restart at every line start (MadEdit parity): whole-text
    /// expansion must not inherit the running column from previous lines.
    #[test]
    fn expand_tabs_resets_the_column_counter_at_newlines() {
        assert_eq!(super::expand_tabs("a\tb"), "a   b");
        assert_eq!(super::expand_tabs("a\tb\ncc\td"), "a   b\ncc  d");
        // The alignment case from the wild: two lines whose values line up
        // only when each line's tab expands from its own column 0.
        let expanded = super::expand_tabs("\tkey_a      = 1\n\tlonger_key = 2\n");
        for line in expanded.lines() {
            assert_eq!(line.find('='), Some(15), "line {line:?}");
        }
    }

    /// A >256KB UTF-8 file cut mid-character must still decode as UTF-8
    /// (regression: the raw 256KB cut broke a char → misdetected as GBK).
    #[test]
    fn large_utf8_cut_mid_char_decodes_cleanly() {
        let text = "中文内容测试 English words too.\n".repeat(12000);
        let bytes = text.into_bytes();
        assert!(bytes.len() > 256 * 1024);
        let take = 256 * 1024;
        let mut end = take;
        while (bytes[end] & 0xC0) == 0x80 {
            end -= 1;
        }
        let decoded = super::decode(&bytes[..end], &bytes);
        assert!(decoded.contains("中文内容测试"));
        assert!(!decoded.contains('\u{FFFD}'), "replacement char found — misdecoded");
    }

    /// GBK content (invalid as UTF-8) must be content-sniffed, not lossy-UTF8.
    #[test]
    fn gbk_content_decodes() {
        let (gbk, _, _) = encoding_rs::GBK.encode("D:项目路径 简体中文测试 [INFO] ok");
        let decoded = super::decode(&gbk, &gbk);
        assert_eq!(decoded, "D:项目路径 简体中文测试 [INFO] ok");
    }

    /// Regression: full-file load where `end == len` must not index out of
    /// bounds in the char-boundary backoff (crashed the app on click).
    #[test]
    fn full_load_of_virtual_file_does_not_panic() {
        let dir = std::env::temp_dir().join("text_preview_virtual_probe.txt");
        // >2MB, ends with a multi-byte char and no trailing newline.
        let content = "中文内容测试 English.\n".repeat(140000);
        std::fs::write(&dir, &content).unwrap();
        let loaded = super::load_text(&dir);
        assert!(loaded.error.is_none());
        let lines = loaded.virtual_lines.expect("virtual path engaged");
        assert!(lines.offsets.len() > 100000);
        assert_eq!(*loaded.text, content);
        let _ = std::fs::remove_file(&dir);
    }
}

#[cfg(test)]
mod toml_probe {
    #[test]
    fn probe_toml_syntax() {
        let set = super::load_syntax_set();
        for ext in ["toml", "ztrtoml", "nut", "ini", "ignore"] {
            let found = set
                .find_syntax_by_extension(ext)
                .map(|s| s.name.clone())
                .unwrap_or_else(|| "<none>".into());
            println!("ext {ext} -> {found}");
        }
        let toml_like: Vec<String> = set
            .syntaxes()
            .iter()
            .filter(|s| s.file_extensions.iter().any(|e| e.contains("toml")))
            .map(|s| format!("{} {:?}", s.name, s.file_extensions))
            .collect();
        println!("toml-like syntaxes: {toml_like:#?}");
    }
}

#[cfg(test)]
mod gitignore_probe {
    #[test]
    fn probe_gitignore_syntax() {
        let set = super::load_syntax_set();
        println!("by ext 'gitignore': {:?}", set.find_syntax_by_extension("gitignore").map(|s| s.name.clone()));
        println!("by name 'Git Ignore': {:?}", set.find_syntax_by_name("Git Ignore").map(|s| s.name.clone()));
    }
}

#[cfg(test)]
mod makefile_tests {
    #[test]
    fn makefile_syntax_resolves_for_extensionless_names_and_make_extensions() {
        let set = super::load_syntax_set();
        assert!(set.find_syntax_by_name("Makefile").is_some(), "syntect defaults must ship the Makefile grammar");
        for ext in ["makefile", "gnumakefile", "mk", "mak"] {
            let syntax = set
                .find_syntax_by_extension(ext)
                .map(|s| s.name.clone())
                .unwrap_or_else(|| format!("<none:{ext}>"));
            assert_eq!(syntax, "Makefile", "ext {ext}");
        }
        // Full extensionless highlight job set builds without error.
        let jobs = super::build_highlight_jobs(
            "CC = gcc\n\nall: app\n\n# comment\napp: main.o\n\t$(CC) -o $@ $<\n",
            "makefile",
            true,
        );
        assert!(jobs.is_some(), "makefile highlight jobs must build");
        assert_eq!(jobs.as_ref().unwrap().len(), 7, "one job per line");
    }
}

#[cfg(test)]
mod ps1_probe {
    /// Regression: the PowerShell grammar throws a syntect ParseError on
    /// `using System…;` (C# inside a here-string — real case: runTest.ps1).
    /// One bad line must fall back to plain text for THAT line only and the
    /// file must still get full per-line color jobs.
    #[test]
    fn powershell_grammar_error_on_one_line_does_not_blank_the_file() {
        let script = "# head\nparam([int[]]$Indexes = @())\n@'\nusing System.Runtime.InteropServices;\n'@\nGet-ChildItem\n";
        let jobs = super::build_highlight_jobs(script, "ps1", true);
        let jobs = jobs.expect("ps1 highlight jobs must build despite a grammar ParseError");
        assert_eq!(jobs.len(), script.lines().count(), "one job per line");
        let colors: std::collections::BTreeSet<String> = jobs
            .iter()
            .flat_map(|job| job.sections.iter().map(|s| format!("{:?}", s.format.color)))
            .collect();
        assert!(colors.len() > 1, "file must still be colored: {colors:?}");
    }
}

#[cfg(test)]
mod content_syntax_detection_tests {
    fn detect(text: &str) -> Option<String> {
        let set = super::load_syntax_set();
        super::detect_syntax_by_content(text, &set).map(|s| s.name.clone())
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
        assert_eq!(detect("hello world, this is just text.\nsecond line\n").is_some(), false);
        assert_eq!(detect("{not json at all just braces and words}\n").is_some(), false);
    }

    #[test]
    fn full_highlight_jobs_use_sniffed_syntax() {
        // End-to-end: an extension no grammar knows still gets highlight jobs.
        let jobs = super::build_highlight_jobs(
            "<mxfile host=\"app.diagrams.net\"><diagram/></mxfile>",
            "drawio",
            true,
        );
        assert!(jobs.is_some(), ".drawio must highlight as XML via content sniffing");
        assert_eq!(jobs.as_ref().unwrap().len(), 1);
    }
}
