//! Text selection model for the preview: the caret/anchor state, tab-aware
//! expansion, pointer-event classification and the clipboard helpers behind
//! Ctrl+A / Ctrl+C / the right-click menu (全选 / 复制).

use std::sync::Arc;

use eframe::egui;

/// egui cannot shape U+0009 TAB: neither egui's embedded fonts nor the CJK
/// fallbacks carry a tab glyph, so every tab paints as a tofu box (MadEdit
/// implements tab stops itself, which is why it renders the same file fine).
/// Expand each tab to the next TAB_STOP_COLS column before rendering.
pub(crate) const TAB_STOP_COLS: usize = 4;

/// Expand one line to `TAB_STOP_COLS` column stops, returning the display
/// text plus, per display char, the index of its ORIGINAL char (a tab's whole
/// expansion maps to the tab). Tab stops are PER LINE (like MadEdit): the
/// column counter resets at every newline, or later lines inherit a growing
/// offset and space-aligned code drifts apart.
pub(crate) fn expand_tabs_mapped(line: &str) -> (String, Vec<usize>) {
    if !line.contains('\t') {
        let map: Vec<usize> = (0..line.chars().count()).collect();
        return (line.to_owned(), map);
    }
    let mut map = Vec::with_capacity(line.len() + 16);
    let out = expand_into(line, Some(&mut map));
    (out, map)
}

/// Expand tabs in one line to `TAB_STOP_COLS` column stops.
pub(crate) fn expand_tabs(line: &str) -> String {
    // Fast path: most files have no tabs at all, and whole-text expansion
    // runs on every load — skip the allocation entirely.
    if !line.contains('\t') {
        return line.to_owned();
    }
    expand_into(line, None)
}

/// Shared expansion core: pushes each display char, and when `map` is given,
/// records the ORIGINAL char index per display char. Tab stops are per line
/// (the column counter resets at every newline).
fn expand_into(line: &str, mut map: Option<&mut Vec<usize>>) -> String {
    let mut out = String::with_capacity(line.len() + 16);
    let mut col = 0usize;
    for (idx, ch) in line.chars().enumerate() {
        if ch == '\t' {
            let next = (col / TAB_STOP_COLS + 1) * TAB_STOP_COLS;
            while col < next {
                out.push(' ');
                if let Some(map) = map.as_deref_mut() {
                    map.push(idx);
                }
                col += 1;
            }
        } else if ch == '\n' {
            out.push(ch);
            if let Some(map) = map.as_deref_mut() {
                map.push(idx);
            }
            col = 0;
        } else {
            out.push(ch);
            if let Some(map) = map.as_deref_mut() {
                map.push(idx);
            }
            col += 1;
        }
    }
    out
}

/// One expandable text position: (line_idx, char_idx in the EXPANDED line).
pub(crate) type TextPos = (usize, usize);

/// The preview's selection/caret state, cached per path in egui temp memory.
#[derive(Clone, Default, Debug)]
pub(crate) struct TextSelection {
    /// (line_idx, char_idx in the EXPANDED line text)
    pub(crate) anchor: Option<TextPos>,
    pub(crate) caret: Option<TextPos>,
    /// The preview text area owns Ctrl+A / Ctrl+C (focus ring drawn).
    pub(crate) focused: bool,
}

impl TextSelection {
    pub(crate) fn ordered(&self) -> Option<(TextPos, TextPos)> {
        let (a, c) = self.anchor.zip(self.caret)?;
        Some(if (a.0, a.1) <= (c.0, c.1) { (a, c) } else { (c, a) })
    }

    pub(crate) fn is_empty(&self) -> bool {
        match self.ordered() {
            None => true,
            Some((a, c)) => a == c,
        }
    }

    /// egui cache id under which the selection is stored per path.
    pub(crate) fn cache_id(path: &std::path::Path) -> egui::Id {
        egui::Id::new("text_preview_selection").with(path.as_os_str())
    }

    /// Clear everything (also used when focus leaves the preview).
    pub(crate) fn clear(&mut self) {
        self.anchor = None;
        self.caret = None;
        self.focused = false;
    }
}

/// A pointer event the renderer must react to, distilled from the raw egui
/// response/input flags by [`classify_pointer_events`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum SelectionEvent {
    /// Primary press or drag-start inside the viewport: focus the preview and
    /// place a caret when the point lands on the text columns of an existing
    /// row (the gutter and the empty area below short content only clear the
    /// selection — focus stays).
    Press(egui::Pos2),
    /// Ongoing primary drag: move the caret to the text position under it.
    Drag(egui::Pos2),
    /// The preview had focus and a PRIMARY click landed OUTSIDE the panel
    /// rect: hand the focus back to the main window.
    ///
    /// NOTE: this is the renderer-side half of the click-outside rule; the
    /// global handler in `ui/app/input.rs` implements the same intent with a
    /// DIFFERENT criterion — it reacts to any button's click (`any_click`)
    /// using `pointer.latest_pos()`, while this check uses the primary
    /// button and `pointer.interact_pos()`. Both paths stay in place: the
    /// global one covers clicks that never reach this widget's frame, this
    /// one covers primary clicks observed while the preview is being built.
    ReleaseFocusFromOutsideClick,
    /// Secondary click anywhere in the viewport: focus the preview while
    /// KEEPING the selection (it is the copy target the menu offers).
    FocusBySecondaryClick,
    /// Open (or keep open) the right-click menu. An already-open popup must
    /// have `context_menu` called EVERY frame or egui stops rendering it —
    /// and `interact_pointer_pos()` is Some only on frames with an actual
    /// click/drag — so an open menu is re-shown unconditionally.
    OpenContextMenu,
    /// Escape while focused: clear the selection and give the shortcuts back.
    ClearByEscape,
}

/// Raw pointer/input flags the renderer observes for one frame.
pub(crate) struct PointerFlags {
    pub primary_clicked: bool,
    pub secondary_clicked: bool,
    pub context_menu_opened: bool,
    pub drag_started: bool,
    pub clicked: bool,
    pub dragged: bool,
    pub pointer_pos: Option<egui::Pos2>,
    pub interact_pos: Option<egui::Pos2>,
    pub escape_pressed: bool,
    pub focused: bool,
    pub panel_rect: Option<egui::Rect>,
}

/// Classify one frame's pointer state into the events to execute. The branch
/// order matters and mirrors the renderer's original behavior: release-
/// from-outside is judged with the focus state as of the START of the frame,
/// before a secondary click may focus the preview; Escape is reported
/// unconditionally — the renderer gates it on the focus state at the time the
/// event executes (after the earlier events may have changed it), matching the
/// original in-render `if escape_pressed && sel.focused` check.
pub(crate) fn classify_pointer_events(f: &PointerFlags) -> Vec<SelectionEvent> {
    let mut events = Vec::new();
    if f.focused && f.primary_clicked {
        let inside_panel = f
            .interact_pos
            .and_then(|p| f.panel_rect.map(|r| r.contains(p)))
            .unwrap_or(false);
        if !inside_panel {
            events.push(SelectionEvent::ReleaseFocusFromOutsideClick);
        }
    }
    if f.secondary_clicked {
        events.push(SelectionEvent::FocusBySecondaryClick);
    }
    if f.context_menu_opened || f.secondary_clicked {
        events.push(SelectionEvent::OpenContextMenu);
    }
    if f.drag_started || f.clicked {
        if let Some(p) = f.pointer_pos {
            events.push(SelectionEvent::Press(p));
        }
    } else if f.dragged {
        if let Some(p) = f.pointer_pos {
            events.push(SelectionEvent::Drag(p));
        }
    }
    // Escape is gated by the renderer on `sel.focused` AT EXECUTION TIME
    // (the earlier events may have focused or unfocused the preview this
    // same frame) — same as the original in-render check.
    if f.escape_pressed {
        events.push(SelectionEvent::ClearByEscape);
    }
    events
}

/// Everything the text-position hit test needs from the renderer's frame.
pub(crate) struct TextHitContext<'a> {
    /// Per visible row: (display row, line idx, display text, galley).
    pub rows: &'a [(usize, usize, String, Option<Arc<egui::Galley>>)],
    pub content_top: f32,
    pub row_h: f32,
    pub text_left: f32,
    pub char_w: f32,
    pub first_row: usize,
    pub last_row: usize,
    /// Display row → document line (fold-aware).
    pub map_line: &'a dyn Fn(usize) -> usize,
}

/// Convert a viewport position into an expanded-text position. Hits stay
/// limited to the text columns of existing rows: the gutter (`x < text_left`)
/// and anything else return None.
pub(crate) fn hit_text_position(hit: &TextHitContext<'_>, p: egui::Pos2) -> Option<TextPos> {
    if p.x < hit.text_left || hit.first_row >= hit.last_row {
        return None;
    }
    let di = (((p.y - hit.content_top) / hit.row_h).floor() as isize)
        .clamp(hit.first_row as isize, (hit.last_row - 1) as isize)
        as usize;
    let line_idx = (hit.map_line)(di);
    if let Some((_, _, line_text, galley)) = hit.rows.iter().find(|(d, _, _, _)| *d == di) {
        let col = galley
            .as_ref()
            .map(|g| g.cursor_from_pos(egui::vec2(p.x - hit.text_left, 0.0)).index.0)
            .unwrap_or_else(|| {
                ((p.x - hit.text_left) / hit.char_w).round().max(0.0) as usize
            })
            .min(line_text.chars().count());
        return Some((line_idx, col));
    }
    None
}

/// Select the whole document (Ctrl+A / context menu 全选). `line_count` and
/// `last_line_len` describe the EXPANDED text, which is what the selection
/// indices address.
pub(crate) fn select_all_text(sel: &mut TextSelection, line_count: usize, last_line_len: usize) {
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
pub(crate) fn selected_text(sel: &TextSelection, original: &str) -> Option<String> {
    let ((sl, sc), (el, ec)) = sel.ordered()?;
    if sel.is_empty() {
        return None;
    }
    let original_lines: Vec<&str> = original.split('\n').collect();
    let mut parts: Vec<String> = Vec::new();
    for line_idx in sl..=el {
        let orig = original_lines.get(line_idx).copied().unwrap_or("");
        let (expanded, map) = expand_tabs_mapped(orig);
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

#[cfg(test)]
mod selection_tests {
    use super::*;

    /// Tab stops restart at every line start (MadEdit parity): whole-text
    /// expansion must not inherit the running column from previous lines.
    #[test]
    fn expand_tabs_resets_the_column_counter_at_newlines() {
        assert_eq!(expand_tabs("a\tb"), "a   b");
        assert_eq!(expand_tabs("a\tb\ncc\td"), "a   b\ncc  d");
        // The alignment case from the wild: two lines whose values line up
        // only when each line's tab expands from its own column 0.
        let expanded = expand_tabs("\tkey_a      = 1\n\tlonger_key = 2\n");
        for line in expanded.lines() {
            assert_eq!(line.find('='), Some(15), "line {line:?}");
        }
    }

    /// `expand_tabs` must stay exactly the text half of `expand_tabs_mapped`,
    /// with and without tabs and across newlines.
    #[test]
    fn expand_tabs_matches_expand_tabs_mapped() {
        for line in [
            "",
            "no tabs here",
            "\tstart",
            "a\tb\tc",
            "\tkey = 1\n\tlonger = 22\n",
            "tab\t mid \t dle\t",
            "中文\t缩进\t对齐",
        ] {
            assert_eq!(expand_tabs(line), expand_tabs_mapped(line).0, "line {line:?}");
        }
        // The map points back at the original char indices: a tab's whole
        // expansion maps to the tab, other chars map 1:1.
        let (text, map) = expand_tabs_mapped("a\tb");
        assert_eq!(text, "a   b");
        assert_eq!(map, vec![0, 1, 1, 1, 2]);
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

    fn flags() -> PointerFlags {
        PointerFlags {
            primary_clicked: false,
            secondary_clicked: false,
            context_menu_opened: false,
            drag_started: false,
            clicked: false,
            dragged: false,
            pointer_pos: None,
            interact_pos: None,
            escape_pressed: false,
            focused: false,
            panel_rect: None,
        }
    }

    /// The classifier reproduces the renderer's original branch order and
    /// criteria branch by branch.
    #[test]
    fn click_classification_branches() {
        let panel = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400.0, 300.0));

        // Unfocused primary click inside: no release, just the press.
        let mut f = flags();
        f.clicked = true;
        f.pointer_pos = Some(egui::pos2(100.0, 50.0));
        f.interact_pos = f.pointer_pos;
        f.panel_rect = Some(panel);
        assert_eq!(classify_pointer_events(&f), vec![SelectionEvent::Press(egui::pos2(100.0, 50.0))]);

        // Focused + primary click outside the panel rect → release focus.
        let mut f = flags();
        f.focused = true;
        f.primary_clicked = true;
        f.interact_pos = Some(egui::pos2(500.0, 400.0));
        f.panel_rect = Some(panel);
        assert_eq!(
            classify_pointer_events(&f),
            vec![SelectionEvent::ReleaseFocusFromOutsideClick]
        );

        // Same click but the pointer reports no interact position: the
        // original code treats "unknown" as outside → release.
        let mut f = flags();
        f.focused = true;
        f.primary_clicked = true;
        f.panel_rect = Some(panel);
        assert_eq!(
            classify_pointer_events(&f),
            vec![SelectionEvent::ReleaseFocusFromOutsideClick]
        );

        // No panel rect published yet → also treated as outside.
        let mut f = flags();
        f.focused = true;
        f.primary_clicked = true;
        f.interact_pos = Some(egui::pos2(100.0, 50.0));
        assert_eq!(
            classify_pointer_events(&f),
            vec![SelectionEvent::ReleaseFocusFromOutsideClick]
        );

        // Secondary click focuses and opens the menu; the release check runs
        // FIRST with the frame's starting focus state (original branch order).
        let mut f = flags();
        f.focused = true;
        f.primary_clicked = true;
        f.secondary_clicked = true;
        f.interact_pos = Some(egui::pos2(500.0, 400.0));
        f.panel_rect = Some(panel);
        assert_eq!(
            classify_pointer_events(&f),
            vec![
                SelectionEvent::ReleaseFocusFromOutsideClick,
                SelectionEvent::FocusBySecondaryClick,
                SelectionEvent::OpenContextMenu
            ]
        );

        // An already-open menu keeps being re-shown every frame.
        let mut f = flags();
        f.context_menu_opened = true;
        assert_eq!(classify_pointer_events(&f), vec![SelectionEvent::OpenContextMenu]);

        // Drag start presses; an ongoing drag moves the caret only.
        let mut f = flags();
        f.drag_started = true;
        f.pointer_pos = Some(egui::pos2(10.0, 10.0));
        assert_eq!(classify_pointer_events(&f), vec![SelectionEvent::Press(egui::pos2(10.0, 10.0))]);
        let mut f = flags();
        f.dragged = true;
        f.pointer_pos = Some(egui::pos2(20.0, 10.0));
        assert_eq!(classify_pointer_events(&f), vec![SelectionEvent::Drag(egui::pos2(20.0, 10.0))]);

        // Escape is reported unconditionally; the renderer gates the clear on
        // `sel.focused` at execution time.
        let mut f = flags();
        f.escape_pressed = true;
        assert_eq!(classify_pointer_events(&f), vec![SelectionEvent::ClearByEscape]);
    }

    /// Hit conversion: gutter / empty-area points miss, text points map to
    /// the (fold-mapped) line and column.
    #[test]
    fn hit_text_position_maps_columns_and_gutter_misses() {
        // Fonts only exist after the first Context::run — build the galleys
        // inside one throwaway frame.
        let ctx = egui::Context::default();
        let make = |text: &str, target: &mut Option<Arc<egui::Galley>>| {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0))),
                ..Default::default()
            };
            let _ = ctx.run_ui(input, |ui| {
                ui.ctx().fonts_mut(|f| {
                    let mut job = egui::text::LayoutJob::default();
                    job.append(
                        text,
                        0.0,
                        egui::TextFormat::simple(egui::FontId::monospace(16.0), egui::Color32::WHITE),
                    );
                    *target = Some(f.layout_job(job));
                });
            });
        };
        let mut g0 = None;
        let mut g1 = None;
        make("hello world", &mut g0);
        make("second", &mut g1);
        let rows = vec![
            (0usize, 0usize, "hello world".to_owned(), g0),
            (1, 1, "second".to_owned(), g1),
        ];
        let map_line = |d: usize| d; // no folds
        let hit = TextHitContext {
            rows: &rows,
            content_top: 0.0,
            row_h: 20.0,
            text_left: 40.0,
            char_w: 8.0,
            first_row: 0,
            last_row: 2,
            map_line: &map_line,
        };
        // Left of the text columns → miss.
        assert_eq!(hit_text_position(&hit, egui::pos2(10.0, 10.0)), None);
        // On the text → line 0, column ≈ (60-40)/8 = 2 (galley measures it).
        let (line, col) = hit_text_position(&hit, egui::pos2(60.0, 10.0)).unwrap();
        assert_eq!(line, 0);
        assert!(col > 0, "column must land inside the word, got {col}");
        // Below the last row clamps to it.
        let (line, _) = hit_text_position(&hit, egui::pos2(60.0, 500.0)).unwrap();
        assert_eq!(line, 1);
        // Degenerate empty row range never hits.
        let hit = TextHitContext {
            first_row: 1,
            last_row: 1,
            rows: &rows,
            content_top: 0.0,
            row_h: 20.0,
            text_left: 40.0,
            char_w: 8.0,
            map_line: &map_line,
        };
        assert_eq!(hit_text_position(&hit, egui::pos2(60.0, 10.0)), None);
    }
}
