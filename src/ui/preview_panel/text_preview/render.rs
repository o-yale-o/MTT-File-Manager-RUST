//! The virtualized text renderer: one per-line pass that lays out only the
//! lines inside the viewport, with a pinned line-number gutter, optional
//! code folding and the selection/pointer interaction.

use std::path::Path as StdPath;
use std::sync::Arc;

use eframe::egui;

use super::highlight::{find_preview_syntax, highlighted_jobs, syntax_set};
use super::loader::cached_text;
use super::selection::{
    classify_pointer_events, expand_tabs, hit_text_position, select_all_text, selected_text,
    PointerFlags, SelectionEvent, TextHitContext, TextSelection, TAB_STOP_COLS,
};
use crate::ui::app::panels::sidebar_panel::list::paint_explorer_chevron;
use crate::ui::preview_panel::fold::{self as fold_model, FoldModel};

/// Text preview renders with the embedded Fixedsys Excelsior 3.01 face at a
/// fixed 16 px size (see `fonts.rs`: fsex300 is first in the Monospace family).
pub(crate) const PREVIEW_FONT_SIZE: f32 = 16.0;

/// Size budget for the one-time fold-candidate detection (it scans every
/// line once); every file renders virtualized regardless of size.
const VIRTUAL_THRESHOLD_BYTES: usize = 2 * 1024 * 1024;

/// The shared preview paper color: dark gray in dark mode, white in light.
/// Text preview and markdown preview render on the same paper.
pub(crate) fn paper_color(dark: bool) -> egui::Color32 {
    if dark {
        egui::Color32::from_rgb(24, 24, 24)
    } else {
        egui::Color32::WHITE
    }
}

#[derive(Default)]
pub(crate) struct VirtualLines {
    /// Byte offsets of line starts, plus the end offset appended last.
    pub(crate) offsets: Vec<u32>,
    /// Longest line in characters (monospace approximation for h-scroll).
    pub(crate) max_line_chars: usize,
}

/// Split `text` into line-start byte offsets (1 per line, plus the end).
pub(crate) fn build_virtual_lines(text: &str) -> VirtualLines {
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

/// Tab-expanded copy of the cached text plus its line index, cached per path.
/// Both derive from the SAME string: the index offsets are byte positions into
/// the expanded text, so they must never be mixed with the raw text.
fn cached_expanded_with_lines(
    ctx: &egui::Context,
    path: &StdPath,
    text: &str,
) -> (Arc<String>, Arc<VirtualLines>) {
    let id = super::super::file_stamp::stamped_id("text_preview_expanded_lines", path);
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

// == Code folding (model ported from MadEdit's core/fold.rs) ==

/// Per-file folding state, cached next to the text preview.
#[derive(Clone)]
struct PreviewFolds {
    model: FoldModel,
    /// Text length the candidates were detected on (cheap change sentinel).
    version: u64,
}

fn fold_state_id(path: &StdPath) -> egui::Id {
    super::super::file_stamp::stamped_id("text_preview_folds", path)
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
    let ext = super::super::preview_ext(path);
    let syntax = find_preview_syntax(text, &ext, set)?;
    // MadEdit's ztr display type: *.ztrtoml / *.ztr are `[section]` /
    // `[[group]]` key-value structures that fold like INI sections. Their
    // highlight grammar resolves to YAML, which has no folding of its own.
    let syntax_name = if matches!(ext.to_ascii_lowercase().as_str(), "ztrtoml" | "ztr") {
        "ztr".to_string()
    } else {
        syntax.name.clone()
    };
    if fold_model::fold_kind(&syntax_name).is_none() {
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

/// Win11-Explorer-style: show the file content read-only, white-paper look.
pub fn render_text_preview(ui: &mut egui::Ui, path: &StdPath) {
    // Publish the panel's screen rect: any window click outside it returns
    // the focus to the main window.
    *super::TEXT_PREVIEW_RECT.lock().unwrap() = Some(ui.max_rect());
    *super::TEXT_PREVIEW_PATH.lock().unwrap() = Some(path.to_path_buf());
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
    let paper = paper_color(dark_mode);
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
            let sel_id = TextSelection::cache_id(path);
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
            if let Some(header) = toggled
                && let Some(mut state) = folds.clone()
            {
                state.model.toggle(header);
                ui.ctx()
                    .data_mut(|d| d.insert_temp(fold_state_id(path), state));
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
    super::TEXT_PREVIEW_FOCUS.store(focus_after, Relaxed);
    super::TEXT_PREVIEW_HAS_SELECTION.store(selection_after, Relaxed);
}

/// Per-line virtualized renderer for every file (MadEdit-style): reserves the
/// full scroll extent, then lays out only the lines currently inside the
/// viewport each frame. A fixed line-number gutter stays pinned to the left
/// edge while the text scrolls underneath it.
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
        folds.map_or(
            display_row.min(line_count.saturating_sub(1)),
            |f| f.display_to_line(display_row, line_count),
        )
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
            // text columns of existing rows; the right-click menu opens over
            // the whole viewport.
            let interact_rect = egui::Rect::from_min_max(
                egui::pos2(clip.left(), clip.top()),
                egui::pos2(clip.right(), clip.bottom()),
            );
            let response = ui.interact(
                interact_rect,
                ui.id().with(("text_preview_sel", path.as_os_str())),
                egui::Sense::click_and_drag(),
            );
            let (primary_clicked, secondary_clicked, interact_pos, escape_pressed) = ui.input(|i| {
                (
                    i.pointer.primary_clicked(),
                    i.pointer.secondary_clicked(),
                    i.pointer.interact_pos(),
                    i.key_pressed(egui::Key::Escape),
                )
            });
            let flags = PointerFlags {
                primary_clicked,
                secondary_clicked,
                context_menu_opened: response.context_menu_opened(),
                drag_started: response.drag_started(),
                clicked: response.clicked(),
                dragged: response.dragged(),
                pointer_pos: response.interact_pointer_pos(),
                interact_pos,
                escape_pressed,
                focused: sel.focused,
                panel_rect: *super::TEXT_PREVIEW_RECT.lock().unwrap(),
            };
            let hit_ctx = TextHitContext {
                rows: &sel_rows,
                content_top: content_rect.top(),
                row_h,
                text_left,
                char_w,
                first_row: first,
                last_row: last,
                map_line: &map_line,
            };
            for event in classify_pointer_events(&flags) {
                match event {
                    SelectionEvent::Press(p) => {
                        // Any click inside the preview viewport focuses it.
                        sel.focused = true;
                        // A caret/selection is only placed on the TEXT columns
                        // of existing rows; the gutter and the empty area below
                        // short content just clear the selection (focus stays).
                        if p.x >= text_left && p.y < content_rect.bottom() {
                            if let Some(pos) = hit_text_position(&hit_ctx, p) {
                                sel.anchor = Some(pos);
                                sel.caret = Some(pos);
                            }
                        } else {
                            sel.anchor = None;
                            sel.caret = None;
                        }
                    }
                    SelectionEvent::Drag(p) => {
                        if let Some(pos) = hit_text_position(&hit_ctx, p) {
                            sel.caret = Some(pos);
                        }
                    }
                    SelectionEvent::ReleaseFocusFromOutsideClick => sel.clear(),
                    SelectionEvent::FocusBySecondaryClick => sel.focused = true,
                    SelectionEvent::OpenContextMenu => {
                        // Right-click anywhere inside the preview viewport:
                        // offer the two editing commands it supports (全选 / 复制).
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
                    SelectionEvent::ClearByEscape => {
                        // Escape clears only while still focused (the events
                        // above may have changed the focus this same frame).
                        if sel.focused {
                            sel.clear();
                        }
                    }
                }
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

#[cfg(test)]
mod virtual_lines_tests {
    use super::*;

    #[test]
    fn empty_text_has_no_lines() {
        let v = build_virtual_lines("");
        assert_eq!(v.offsets, vec![0u32]);
        assert_eq!(v.offsets.len().saturating_sub(1), 0);
        assert_eq!(v.max_line_chars, 0);
    }

    #[test]
    fn trailing_newline_does_not_create_a_phantom_line() {
        let v = build_virtual_lines("a\nb\n");
        assert_eq!(v.offsets, vec![0u32, 2, 4]);
        assert_eq!(v.offsets.len().saturating_sub(1), 2);

        let v = build_virtual_lines("only\n");
        assert_eq!(v.offsets, vec![0u32, 5]);
    }

    #[test]
    fn last_line_without_newline_gets_an_end_offset() {
        let v = build_virtual_lines("a\nbc");
        assert_eq!(v.offsets, vec![0u32, 2, 4]);
    }

    /// Tabs widen the horizontal scroll extent by TAB_STOP_COLS - 1 columns.
    #[test]
    fn tabs_extend_the_max_line_width() {
        let plain = build_virtual_lines("abcd\n");
        let tabbed = build_virtual_lines("a\td\n");
        assert!(tabbed.max_line_chars > plain.max_line_chars);
        // Two tabs on one line add one extra byte plus TAB_STOP_COLS - 1
        // extra columns compared to a single tab.
        let two = build_virtual_lines("a\t\tz\n");
        let one = build_virtual_lines("a\tz\n");
        assert_eq!(two.max_line_chars, one.max_line_chars + TAB_STOP_COLS);
    }
}

#[cfg(test)]
mod selection_tests {
    use super::*;
    use eframe::egui::{Context, Event, PointerButton, RawInput, Vec2};

    /// `render_text_preview` writes the panel rect / focus / selection into
    /// PROCESS-level statics every frame, so every test that drives the
    /// renderer must hold this lock for its whole body — otherwise parallel
    /// tests overwrite each other's state mid-frame.
    static SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn render_lock() -> std::sync::MutexGuard<'static, ()> {
        SERIAL.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Reset the shared focus/selection so a test's preconditions never
    /// depend on what an earlier test left behind.
    fn reset_shared_preview_state(ctx: &Context) {
        super::super::clear_text_preview_focus(ctx);
    }

    /// Minimal headless harness: renders the preview for `content` frame by
    /// frame (every RawInput carries a screen_rect; a press is always
    /// preceded by a hover-only PointerMoved frame) and reads back the
    /// selection state persisted for the path.
    struct PreviewHarness {
        ctx: Context,
        path: std::path::PathBuf,
        t: f64,
        /// When set, the preview renders inside a fixed sub-rect (simulating
        /// the preview panel inside the larger window).
        panel_size: Option<egui::Vec2>,
    }

    impl PreviewHarness {
        fn new(name: &str, content: &str) -> Self {
            Self::with_panel_size(name, content, None)
        }

        fn with_panel_size(name: &str, content: &str, panel_size: Option<egui::Vec2>) -> Self {
            let dir = std::env::temp_dir().join(format!("mtt_sel_test_{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            let path = dir.join(name);
            std::fs::write(&path, content).unwrap();
            Self { ctx: Context::default(), path, t: 0.0, panel_size }
        }

        fn run(&mut self, events: Vec<Event>) {
            self.t += 0.05;
            let input = RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    Vec2::new(800.0, 600.0),
                )),
                time: Some(self.t),
                events,
                ..Default::default()
            };
            let path = self.path.clone();
            let panel_size = self.panel_size;
            let _ = self.ctx.run_ui(input, |ui| {
                if let Some(s) = panel_size {
                    ui.allocate_ui(s, |ui| {
                        render_text_preview(ui, &path);
                    });
                } else {
                    render_text_preview(ui, &path);
                }
            });
        }

        fn hover_then(&mut self, pos: egui::Pos2, events: Vec<Event>) {
            // egui hard rule: simulate a press only after a hover-only frame.
            self.run(vec![Event::PointerMoved(pos)]);
            let mut all = vec![Event::PointerMoved(pos)];
            all.extend(events);
            self.run(all);
        }

        fn click(&mut self, pos: egui::Pos2, button: PointerButton) {
            self.hover_then(
                pos,
                vec![
                    Event::PointerButton { pos, button, pressed: true, modifiers: Default::default() },
                    Event::PointerButton { pos, button, pressed: false, modifiers: Default::default() },
                ],
            );
        }

        fn selection(&self) -> TextSelection {
            let id = TextSelection::cache_id(&self.path);
            self.ctx.data(|d| d.get_temp::<TextSelection>(id).unwrap_or_default())
        }
    }

    impl Drop for PreviewHarness {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.path);
        }
    }

    /// Render the preview and simulate a press-drag-release inside the text
    /// area. Returns the selection state persisted for the path.
    /// NOTE: helper functions must NOT take `render_lock` — the caller holds
    /// it for the whole test body (a second lock on the same thread would
    /// deadlock the non-reentrant std Mutex).
    fn drag_select(file_name: &str, content: &str, from: egui::Pos2, to: egui::Pos2) -> TextSelection {
        let mut h = PreviewHarness::new(file_name, content);
        reset_shared_preview_state(&h.ctx);
        h.hover_then(
            from,
            vec![Event::PointerButton {
                pos: from,
                button: PointerButton::Primary,
                pressed: true,
                modifiers: Default::default(),
            }],
        );
        for step in 1..=3 {
            let pos = egui::pos2(
                from.x + (to.x - from.x) * (step as f32 / 3.0),
                from.y + (to.y - from.y) * (step as f32 / 3.0),
            );
            h.run(vec![Event::PointerMoved(pos)]);
        }
        h.run(vec![Event::PointerButton {
            pos: to,
            button: PointerButton::Primary,
            pressed: false,
            modifiers: Default::default(),
        }]);
        h.run(vec![]);
        h.selection()
    }

    /// Regression: files whose extension has no syntax definition (e.g.
    /// `*.ztrtoml.result`) use the plain rendering path and must be selectable
    /// exactly like highlighted ones.
    #[test]
    fn plain_extension_files_are_drag_selectable() {
        let _guard = render_lock();
        let content = "组 [sparrow]: 来源目录 D:/OpenSource/sparrow\n组 [sparrow]: 采集到 90 个文件\n输出文件: out.zip\n第四行内容\n第五行内容";
        let from = egui::pos2(150.0, 30.0);
        let to = egui::pos2(150.0, 60.0);
        let sel = drag_select("probe.ztrtoml.result", content, from, to);
        assert!(!sel.is_empty(), "plain file drag produced no selection: {sel:?}");
        let sel2 = drag_select("probe.ztrtoml", "a\t= 1\nb\t= 2\nc\t= 3", from, to);
        assert!(!sel2.is_empty(), "highlighted file drag produced no selection: {sel2:?}");
    }

    /// The selection highlight must be PAINTED for both rendering paths.
    /// Pre-set a selection, render one frame, tessellate, and count the
    /// triangles painted with the selection background color.
    #[test]
    fn selection_highlight_is_painted_for_plain_and_highlighted_paths() {
        let _guard = render_lock();
        let cases: [(&str, &str); 2] = [
            ("probe.ztrtoml.result", "plain line one\nplain line two\nplain line three\n"),
            ("probe.ztrtoml", "one\t= 1\ntwo\t= 2\nthree\t= 3\n"),
        ];
        for (file_name, content) in cases {
            let mut h = PreviewHarness::new(file_name, content);
            reset_shared_preview_state(&h.ctx);
            // Pre-set a selection: lines 0..=1, full width.
            let sel_id = TextSelection::cache_id(&h.path);
            h.ctx.data_mut(|d| {
                d.insert_temp(
                    sel_id,
                    TextSelection {
                        anchor: Some((0, 0)),
                        caret: Some((1, 10)),
                        focused: true,
                    },
                )
            });
            let mut sel_color: Option<egui::Color32> = None;
            let mut full_output: Option<egui::FullOutput> = None;
            for _ in 0..2 {
                let out = {
                    h.t += 0.05;
                    let input = RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            Vec2::new(800.0, 600.0),
                        )),
                        time: Some(h.t),
                        ..Default::default()
                    };
                    let path = h.path.clone();
                    h.ctx.run_ui(input, |ui| {
                        render_text_preview(ui, &path);
                        sel_color = Some(ui.visuals().selection.bg_fill);
                    })
                };
                full_output = Some(out);
            }
            // Tessellate the whole output and look for the selection color.
            let sel_color = sel_color.expect("run_ui never executed");
            let shapes = h.ctx.tessellate(full_output.expect("run").shapes, 1.0);
            let sel_vertices: Vec<_> = shapes
                .iter()
                .filter_map(|cs| match &cs.primitive {
                    egui::epaint::Primitive::Mesh(mesh) => Some(mesh),
                    _ => None,
                })
                .flat_map(|m| m.vertices.iter())
                .filter(|v| v.color == sel_color)
                .collect();
            let state_sel = h.ctx.data(|d| d.get_temp::<TextSelection>(sel_id));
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
        }
    }

    // == Right-click menu (全选 / 复制) ==

    /// Right-click on the TEXT keeps the selection (that is the copy target)
    /// and opens the two-command menu.
    #[test]
    fn right_click_in_the_text_area_keeps_selection_and_opens_menu() {
        let _guard = render_lock();
        let content = "第一行内容 abc\n第二行内容 def\n第三行内容 ghi\n";
        // Distinct file names: tests run in parallel in ONE process sharing one
        // temp dir — a same-named file deleted by the gutter test's cleanup
        // used to yank the file out from under this test's render frame.
        let mut h = PreviewHarness::new("probe_menu.txt", content);
        reset_shared_preview_state(&h.ctx);
        let sel_id = TextSelection::cache_id(&h.path);
        h.ctx.data_mut(|d| {
            d.insert_temp(
                sel_id,
                TextSelection {
                    anchor: Some((0, 0)),
                    caret: Some((1, 4)),
                    focused: true,
                },
            )
        });
        h.run(vec![]);
        // Press + release the secondary button over the second line.
        let pos = egui::pos2(150.0, 45.0);
        h.hover_then(
            pos,
            vec![Event::PointerButton { pos, button: PointerButton::Secondary, pressed: true, modifiers: Default::default() }],
        );
        h.run(vec![Event::PointerButton { pos, button: PointerButton::Secondary, pressed: false, modifiers: Default::default() }]);
        let sel = h.ctx.data(|d| d.get_temp::<TextSelection>(sel_id)).unwrap_or_default();
        assert!(sel.focused, "right-click must focus the preview: {sel:?}");
        assert!(
            !sel.is_empty(),
            "right-click must keep the selection it offers to copy: {sel:?}"
        );
        assert!(
            egui::Popup::is_any_open(&h.ctx),
            "right-clicking the text area must open the menu"
        );
    }

    /// The whole viewport is one interactive area now: a right-click on the
    /// gutter opens the menu too and keeps the selection it offers to copy.
    #[test]
    fn right_click_on_the_gutter_opens_the_menu_and_keeps_the_selection() {
        let _guard = render_lock();
        let content = "第一行内容 abc\n第二行内容 def\n第三行内容 ghi\n";
        let mut h = PreviewHarness::new("probe.txt", content);
        reset_shared_preview_state(&h.ctx);
        let sel_id = TextSelection::cache_id(&h.path);
        h.ctx.data_mut(|d| {
            d.insert_temp(
                sel_id,
                TextSelection {
                    anchor: Some((0, 0)),
                    caret: Some((1, 4)),
                    focused: true,
                },
            )
        });
        h.run(vec![]);
        // x = 5 sits inside the line-number gutter.
        let pos = egui::pos2(5.0, 45.0);
        h.hover_then(
            pos,
            vec![Event::PointerButton { pos, button: PointerButton::Secondary, pressed: true, modifiers: Default::default() }],
        );
        h.run(vec![Event::PointerButton { pos, button: PointerButton::Secondary, pressed: false, modifiers: Default::default() }]);
        assert!(
            egui::Popup::is_any_open(&h.ctx),
            "the gutter right-click must open the preview menu"
        );
        let sel = h.ctx.data(|d| d.get_temp::<TextSelection>(sel_id)).unwrap_or_default();
        assert!(
            !sel.is_empty(),
            "a right-click on the gutter must not clear the selection: {sel:?}"
        );
        assert!(
            sel.focused,
            "a right-click anywhere in the preview viewport must focus it: {sel:?}"
        );
    }

    /// Any PRIMARY click inside the preview viewport focuses it — including
    /// the line-number gutter and the empty area below short content (both
    /// used to steal the focus back to the main window).
    #[test]
    fn clicks_on_the_gutter_and_empty_area_focus_the_preview() {
        let _guard = render_lock();
        let content = "one line only\n";
        let mut h = PreviewHarness::new("short.txt", content);
        reset_shared_preview_state(&h.ctx);
        let sel_id = TextSelection::cache_id(&h.path);
        // Start UNfocused: the old behavior could never gain focus from these
        // clicks at all.
        h.run(vec![]);
        // (400, 300) — inside the viewport but far below the single text row.
        let empty = egui::pos2(400.0, 300.0);
        h.click(empty, PointerButton::Primary);
        let sel = h.ctx.data(|d| d.get_temp::<TextSelection>(sel_id)).unwrap_or_default();
        assert!(sel.focused, "a click on the empty area below the text must focus the preview: {sel:?}");
        assert!(sel.is_empty(), "the empty-area click must not place a caret: {sel:?}");

        // Gutter click: gains focus, still no selection.
        let gutter = egui::pos2(5.0, 12.0);
        h.click(gutter, PointerButton::Primary);
        let sel = h.ctx.data(|d| d.get_temp::<TextSelection>(sel_id)).unwrap_or_default();
        assert!(sel.focused, "a primary click on the gutter must focus the preview: {sel:?}");
        assert!(sel.is_empty());
    }

    /// A PRIMARY click on the TEXT rows still places the caret (and focuses).
    #[test]
    fn text_click_still_places_the_caret() {
        let _guard = render_lock();
        let content = "hello world\nsecond line\n";
        let mut h = PreviewHarness::new("caret.txt", content);
        reset_shared_preview_state(&h.ctx);
        let sel_id = TextSelection::cache_id(&h.path);
        h.run(vec![]);
        let pos = egui::pos2(80.0, 12.0);
        h.click(pos, PointerButton::Primary);
        let sel = h.ctx.data(|d| d.get_temp::<TextSelection>(sel_id)).unwrap_or_default();
        assert!(sel.focused);
        assert!(
            matches!(sel.caret, Some((0, c)) if c > 0),
            "click at x=80 must land on the first row's text, got {sel:?}"
        );
    }

    // == Click-outside focus release ==

    /// A primary click INSIDE the text area gains the focus (P2 baseline ①).
    #[test]
    fn clicking_the_text_area_gains_focus() {
        let _guard = render_lock();
        let mut h = PreviewHarness::new("focus_in.txt", "alpha\nbeta\n");
        reset_shared_preview_state(&h.ctx);
        h.run(vec![]);
        assert!(
            !super::super::text_preview_has_focus(),
            "precondition: the fresh harness must start unfocused"
        );
        let pos = egui::pos2(80.0, 12.0);
        h.click(pos, PointerButton::Primary);
        assert!(
            super::super::text_preview_has_focus(),
            "a primary click on the text must focus the preview"
        );
    }

    /// With the preview focused, a primary click OUTSIDE the published panel
    /// rect releases the focus and clears the selection (P2 baseline ②).
    #[test]
    fn clicking_outside_the_panel_releases_focus() {
        let _guard = render_lock();
        // The preview renders inside a ≈300x200 panel rect (the sub-rect's
        // max_rect is 308x208 with the 8 px frame margin, as it is inside the
        // real preview panel), so clicks beyond it land outside.
        let mut h = PreviewHarness::with_panel_size(
            "focus_out.txt",
            "alpha\nbeta\ngamma\n",
            Some(egui::vec2(300.0, 200.0)),
        );
        reset_shared_preview_state(&h.ctx);
        // Select something first so the clear path is observable.
        let sel_id = TextSelection::cache_id(&h.path);
        h.ctx.data_mut(|d| {
            d.insert_temp(
                sel_id,
                TextSelection {
                    anchor: Some((0, 0)),
                    caret: Some((2, 3)),
                    focused: true,
                },
            )
        });
        h.run(vec![]);
        assert!(super::super::text_preview_has_focus());
        let outside = egui::pos2(600.0, 450.0);
        h.hover_then(
            outside,
            vec![Event::PointerButton {
                pos: outside,
                button: PointerButton::Primary,
                pressed: true,
                modifiers: Default::default(),
            }],
        );
        h.run(vec![Event::PointerButton {
            pos: outside,
            button: PointerButton::Primary,
            pressed: false,
            modifiers: Default::default(),
        }]);
        assert!(
            !super::super::text_preview_has_focus(),
            "a primary click outside the panel must release the preview focus"
        );
        let sel = h.selection();
        assert!(sel.is_empty() && !sel.focused, "selection must be cleared: {sel:?}");
    }

    /// A right-click opens the menu and focuses the preview (P2 baseline ③).
    #[test]
    fn right_click_opens_the_menu_and_focuses() {
        let _guard = render_lock();
        let mut h = PreviewHarness::new("focus_menu.txt", "alpha\nbeta\n");
        reset_shared_preview_state(&h.ctx);
        h.run(vec![]);
        assert!(
            !super::super::text_preview_has_focus(),
            "precondition: the fresh harness must start unfocused"
        );
        let pos = egui::pos2(80.0, 12.0);
        h.hover_then(
            pos,
            vec![Event::PointerButton { pos, button: PointerButton::Secondary, pressed: true, modifiers: Default::default() }],
        );
        h.run(vec![Event::PointerButton { pos, button: PointerButton::Secondary, pressed: false, modifiers: Default::default() }]);
        assert!(
            super::super::text_preview_has_focus(),
            "a right-click must focus the preview"
        );
        assert!(egui::Popup::is_any_open(&h.ctx), "a right-click must open the menu");
    }
}
