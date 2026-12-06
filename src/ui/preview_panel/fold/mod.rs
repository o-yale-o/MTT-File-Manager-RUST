//! Code folding for the text preview: which line ranges the user has
//! collapsed, and the display-row → document-line mapping used while ranges
//! are hidden.
//!
//! Pure logic (no egui, no view state): fold detection for braces, Python
//! indentation, INI-style sections and XML/HTML tags lives in [`parser`];
//! the editor-facing mutation API (kept for the future editor) lives in
//! [`edit`]. The preview renderer only ever calls `refresh` / `has_candidates`
//! / `toggle` / `active` / `marker` / `display_to_line`.

mod edit;
mod parser;

use std::fmt;

use parser::{detect_folds_with, detect_indent_folds, detect_section_folds, detect_tag_folds};

/// A collapsed range: `header` stays visible, `header + 1 ..= end` is hidden.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct FoldRange {
    pub header: usize,
    pub end: usize,
}

impl FoldRange {
    pub fn new(header: usize, end: usize) -> Self {
        Self { header, end }
    }

    /// Number of hidden lines (always >= 1 for a valid range).
    pub fn hidden_lines(&self) -> usize {
        self.end.saturating_sub(self.header)
    }
}

impl fmt::Display for FoldRange {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}..={}", self.header, self.end)
    }
}

/// How a language marks comments and strings for the brace scanner.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CommentStyle {
    /// `//`, `/* … */`, backslash escapes, C++ raw strings.
    CLike,
    /// `#`, `<# … #>`, backtick escapes and `@"…"@` heredocs.
    PowerShell,
}

/// What kind of folding a syntax supports.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FoldKind {
    Braces(CommentStyle),
    /// Python-style blocks: a line ending in `:` folds the more-indented lines.
    Indent,
    /// INI/TOML-style sections: a `[section]` / `[[section]]` header line folds
    /// the entries below it until the next header.
    Sections,
    /// XML/HTML-style tags: an element whose open tag and matching close tag
    /// sit on different lines folds the lines between them.
    Tags,
}

/// Folding rule for a syntax name, or `None` when the syntax has no folding.
pub fn fold_kind(name: &str) -> Option<FoldKind> {
    match name {
        "Python" => return Some(FoldKind::Indent),
        "PowerShell" => return Some(FoldKind::Braces(CommentStyle::PowerShell)),
        // Shell 腳本（*.sh → Bourne Again Shell (bash)）以 `{ … }` 區塊摺疊；
        // `#` 行註解與 PowerShell 慣例一致，沿用同一掃描樣式。
        "Shell" | "Bourne Again Shell (bash)" => return Some(FoldKind::Braces(CommentStyle::PowerShell)),
        // INI files and ztr 壓縮配置檔（*.ztrtoml，顯示類型 ztr）都是 `[section]` 鍵值結構。
        "INI" | "ztr" => return Some(FoldKind::Sections),
        "C" | "C++" | "C#" | "Java" | "JavaScript" | "TypeScript" | "Go" | "Rust" | "PHP"
        | "Squirrel" | "nut" | "D" | "Groovy" | "Scala" | "Objective-C" | "JSON" | "CSS" => {
            return Some(FoldKind::Braces(CommentStyle::CLike));
        }
        // XML 與 HTML 以標籤配對摺疊（含 .drawio 等 XML 內容檔）
        "XML" | "HTML" => return Some(FoldKind::Tags),
        _ => {}
    }
    None
}

/// Syntaxes whose braces or indentation can be folded.
#[cfg(test)]
pub fn is_foldable_syntax(name: &str) -> bool {
    fold_kind(name).is_some()
}

/// What a detected fold looks like from the gutter's point of view.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FoldMarker {
    /// The fold starts on this line.
    pub folded: bool,
    /// Hidden line count when folded.
    pub hidden: usize,
    /// It can be expanded but is currently not (or not folded at all).
    pub foldable: bool,
}

/// Key for the detection cache: the same document version, syntax and line count
/// always produce the same candidate list.
#[derive(Clone, PartialEq, Eq)]
struct DetectKey {
    version: u64,
    syntax: String,
    lines: usize,
}

/// Active folds plus the lazily detected candidate ranges.
#[derive(Clone, Default)]
pub struct FoldModel {
    /// Currently collapsed ranges, sorted by header, never overlapping.
    active: Vec<FoldRange>,
    /// Every foldable brace range in the document, sorted by header.
    candidates: Vec<FoldRange>,
    detected: Option<DetectKey>,
}

impl FoldModel {
    // ── Queries ─────────────────────────────────────────────────────────────

    pub fn active(&self) -> &[FoldRange] {
        &self.active
    }

    #[cfg(test)]
    pub fn candidates(&self) -> &[FoldRange] {
        &self.candidates
    }

    /// Whether the document has any foldable block at all (drives whether the
    /// view reserves a fold column in its gutter).
    pub fn has_candidates(&self) -> bool {
        !self.candidates.is_empty()
    }

    /// Active fold that starts exactly at `header`.
    pub fn range_at(&self, header: usize) -> Option<FoldRange> {
        self.active.iter().copied().find(|r| r.header == header)
    }

    /// Marker state for the gutter of `line`.
    pub fn marker(&self, line: usize) -> Option<FoldMarker> {
        if let Some(r) = self.range_at(line) {
            return Some(FoldMarker { folded: true, hidden: r.hidden_lines(), foldable: true });
        }
        self.candidates
            .iter()
            .find(|r| r.header == line)
            .map(|r| FoldMarker { folded: false, hidden: r.hidden_lines(), foldable: true })
    }

    // ── Display mapping ─────────────────────────────────────────────────────

    /// Map a DISPLAY row (the visible rows after collapsing) to its document
    /// line: every active fold above the row shifts the line down by its
    /// hidden-line count. Clamped to the last line of the document.
    pub fn display_to_line(&self, display_row: usize, line_count: usize) -> usize {
        let mut line = display_row;
        let mut hidden_before = 0usize;
        for r in &self.active {
            // The hidden region starts right after the header line; once
            // this display row reaches it, skip the whole hidden block.
            if display_row >= r.header + 1 - hidden_before {
                line += r.hidden_lines();
            }
            hidden_before += r.hidden_lines();
        }
        line.min(line_count.saturating_sub(1))
    }

    // ── Detection ───────────────────────────────────────────────────────────

    /// Recompute the candidate ranges when the document changed.
    ///
    /// Folds whose range no longer exists are dropped; existing folds keep their
    /// state, so editing inside a folded file does not pop everything open.
    pub fn refresh(&mut self, lines: &[String], syntax: &str, version: u64) {
        let key = DetectKey { version, syntax: syntax.to_string(), lines: lines.len() };
        if self.detected.as_ref() == Some(&key) {
            return;
        }
        let candidates = match fold_kind(syntax) {
            Some(FoldKind::Braces(style)) => detect_folds_with(lines, style),
            Some(FoldKind::Indent) => detect_indent_folds(lines),
            Some(FoldKind::Sections) => detect_section_folds(lines),
            Some(FoldKind::Tags) => detect_tag_folds(lines),
            None => Vec::new(),
        };
        // Keep active folds that still correspond to a detected range.
        self.active.retain(|a| candidates.iter().any(|c| *c == *a));
        self.candidates = candidates;
        self.detected = Some(key);
        self.clamp(lines.len());
    }

    // ── Toggling ────────────────────────────────────────────────────────────

    /// Toggle the fold starting at `header`.
    ///
    /// Returns `Some(true)` when it became folded, `Some(false)` when expanded,
    /// and `None` when the line has no foldable range at all.
    pub fn toggle(&mut self, header: usize) -> Option<bool> {
        if let Some(pos) = self.active.iter().position(|r| r.header == header) {
            self.active.remove(pos);
            return Some(false);
        }
        let candidate = *self.candidates.iter().find(|r| r.header == header)?;
        // Collapsing a range absorbs folds nested inside it.
        self.active.retain(|r| !(r.header >= candidate.header && r.end <= candidate.end));
        self.active.push(candidate);
        self.active.sort_by_key(|r| r.header);
        Some(true)
    }

    /// Drop ranges that no longer fit the document.
    pub fn clamp(&mut self, line_count: usize) {
        self.active.retain(|r| r.header + 1 < line_count && r.end < line_count && r.end > r.header);
        self.candidates.retain(|r| r.header + 1 < line_count && r.end < line_count && r.end > r.header);
    }
}

#[cfg(test)]
mod tests {
    use super::parser::{
        detect_braces, detect_brackets, detect_bracket_blocks, detect_folds, detect_sections,
    };
    use super::*;

    fn lines(text: &str) -> Vec<String> {
        text.lines().map(|l| l.to_string()).collect()
    }

    #[test]
    fn test_detects_brace_block() {
        let src = lines("void f() {\n    int x = 1;\n}\n\nafter();");
        assert_eq!(detect_braces(&src), vec![FoldRange::new(0, 2)]);
    }

    #[test]
    fn test_ignores_braces_in_strings_and_comments() {
        let src = lines(
            "local s = \"{\";\n// {\n/* {\n still comment }\n*/\nfunction f() {\n    print(\"}\");\n}",
        );
        let ranges = detect_braces(&src);
        assert_eq!(ranges, vec![FoldRange::new(5, 7)], "only the function body folds");
    }

    #[test]
    fn test_ignores_braces_in_char_literals() {
        let src = lines("char c = '{';\nchar d = '}';\nvoid g() {\n}");
        assert_eq!(detect_braces(&src), vec![FoldRange::new(2, 3)]);
    }

    #[test]
    fn test_nested_candidates_and_fold_all_keeps_outermost() {
        let src = lines("a {\n    b {\n        c;\n    }\n}");
        let mut model = FoldModel::default();
        model.refresh(&src, "Squirrel", 1);
        assert_eq!(model.candidates().len(), 2, "nested braces both foldable");
        model.fold_all();
        assert_eq!(model.active(), &[FoldRange::new(0, 4)], "fold all keeps the outer range only");
        assert!(model.header_of(2).is_some());
    }

    #[test]
    fn test_toggle_and_nested_absorption() {
        let src = lines("a {\n    b {\n    }\n}");
        let mut model = FoldModel::default();
        model.refresh(&src, "Squirrel", 1);
        assert_eq!(model.toggle(1), Some(true), "inner block folds");
        assert_eq!(model.active(), &[FoldRange::new(1, 2)]);
        assert_eq!(model.toggle(0), Some(true), "outer block folds and absorbs the inner one");
        assert_eq!(model.active(), &[FoldRange::new(0, 3)]);
        assert_eq!(model.toggle(0), Some(false), "outer block expands");
        assert!(model.active().is_empty());
        assert_eq!(model.toggle(9), None, "no fold starts there");
    }

    #[test]
    fn test_non_foldable_syntax_has_no_candidates() {
        let src = lines("# heading\nsome text");
        let mut model = FoldModel::default();
        model.refresh(&src, "Markdown", 1);
        assert!(model.candidates().is_empty());
        assert_eq!(model.marker(0), None);
    }

    #[test]
    fn test_marker_reports_folded_state() {
        let src = lines("a {\n}\nb {\n}");
        let mut model = FoldModel::default();
        model.refresh(&src, "C", 1);
        assert_eq!(model.marker(0), Some(FoldMarker { folded: false, hidden: 1, foldable: true }));
        model.toggle(0);
        assert_eq!(model.marker(0), Some(FoldMarker { folded: true, hidden: 1, foldable: true }));
        assert_eq!(model.marker(1), None, "the hidden body line has no marker");
    }

    #[test]
    fn test_edit_shifts_folds_after_the_change() {
        let src = lines("a {\n}\nb {\n}");
        let mut model = FoldModel::default();
        model.refresh(&src, "C", 1);
        model.toggle(2);
        model.on_line_delta(2, 3); // three lines inserted before the second block
        model.refresh(&lines("a {\n}\nx\ny\nz\nb {\n}"), "C", 2);
        assert_eq!(model.active(), &[FoldRange::new(5, 6)], "fold moved with the text");
    }

    #[test]
    fn test_edit_inside_a_fold_drops_it() {
        let src = lines("a {\n    body;\n}");
        let mut model = FoldModel::default();
        model.refresh(&src, "C", 1);
        model.toggle(0);
        model.on_line_delta(1, 1); // new line inserted inside the body
        model.refresh(&lines("a {\n    body;\n    more;\n}"), "C", 2);
        assert!(model.active().is_empty(), "the range no longer describes the block");
        assert!(!model.candidates().is_empty());
    }

    #[test]
    fn test_clamp_drops_ranges_past_the_end() {
        let src = lines("a {\n}");
        let mut model = FoldModel::default();
        model.refresh(&src, "C", 1);
        model.toggle(0);
        model.clamp(1);
        assert!(model.active().is_empty());
    }

    #[test]
    fn test_ignores_braces_in_raw_strings() {
        // C++ raw strings may span lines and contain unbalanced braces.
        let src = lines("auto s = R\"(\n{ not code\n})\";\nvoid f() {\n}");
        assert_eq!(detect_braces(&src), vec![FoldRange::new(3, 4)]);
        // Custom delimiters end the literal only at `)tag"`.
        let src = lines("auto s = R\"xx( }) )x )xx\";\nvoid g() {\n}");
        assert_eq!(detect_braces(&src), vec![FoldRange::new(1, 2)]);
    }

    #[test]
    fn test_lone_brace_line_is_foldable() {
        // Regression shape: blank line, signature, `{` on its own line (a.cpp).
        let mut src = vec![String::new(), "\t\tvoid simplify_polygon(Polygon_2& p)".into(), "\t\t{".into()];
        for i in 0..16 {
            src.push(format!("\t\t\tauto x{i} = {i};"));
        }
        src.push("\t\t}".into());
        let ranges = detect_braces(&src);
        assert_eq!(ranges, vec![FoldRange::new(2, 19)], "the lone brace on line 3 folds");
    }

    #[test]
    fn test_block_comments_fold_across_lines() {
        let src = lines("a;\n/*\n comment\n*/\nb;\n/** doc\n * more\n */");
        assert_eq!(
            detect_folds(&src),
            vec![FoldRange::new(1, 3), FoldRange::new(5, 7)],
            "multi-line block comments fold, single-line ones do not"
        );
        // A one-line block comment has nothing to hide.
        let src = lines("a; /* x */ b;");
        assert!(detect_folds(&src).is_empty());
    }

    #[test]
    fn test_line_comment_runs_fold() {
        let src = lines("// one\n// two\n// three\ncode();\n// tail");
        assert_eq!(detect_folds(&src), vec![FoldRange::new(0, 2)], "a run of three // lines folds");
        // Blank lines split the run; a single comment line on its own does not fold.
        let src = lines("// a\n// b\n\n// c\nx;\n// d");
        assert_eq!(detect_folds(&src), vec![FoldRange::new(0, 1)]);
    }

    #[test]
    fn test_trailing_comments_and_strings_do_not_start_runs() {
        let src = lines("x = 1; // trailing\ny = 2; // trailing\nz = \"http://example\";\n// alone");
        assert!(detect_folds(&src).is_empty(), "trailing comments and URL strings are not runs");
        // A code line between two comment lines splits the run.
        let src = lines("// a\ncode();\n// b\n// c");
        assert_eq!(detect_folds(&src), vec![FoldRange::new(2, 3)]);
    }

    #[test]
    fn test_line_comments_inside_block_comments_are_not_runs() {
        let src = lines("/*\n// not a run\n// still inside\n*/\n// a\n// b");
        let ranges = detect_folds(&src);
        assert!(ranges.contains(&FoldRange::new(0, 3)), "{ranges:?}");
        assert!(ranges.contains(&FoldRange::new(4, 5)), "{ranges:?}");
        assert_eq!(ranges.len(), 2, "no extra runs from inside the block comment");
    }

    #[test]
    fn test_commented_out_braces_do_not_fold_as_code() {
        let src = lines("// function {\n/* {\n} */\nvoid f() {\n}");
        assert_eq!(detect_braces(&src), vec![FoldRange::new(3, 4)]);
    }

    #[test]
    fn test_python_indent_folds() {
        let src = lines(
            "import os\n\ndef outer(a):\n    if a:\n        step()\n    return a\n\nclass C:\n    def m(self):\n        pass\n",
        );
        let ranges = detect_indent_folds(&src);
        assert_eq!(ranges, vec![FoldRange::new(2, 5), FoldRange::new(3, 4), FoldRange::new(7, 9), FoldRange::new(8, 9)]);
        // A colon inside a dict (not at the end of the code) does not open a block.
        let src = lines("d = {'a': 1}\nif x:  # trailing comment\n    y()\n");
        assert_eq!(detect_indent_folds(&src), vec![FoldRange::new(1, 2)]);
        // Blank lines inside a block do not end it; a dedent does.
        let src = lines("def f():\n    a()\n\n    b()\nc()\n");
        assert_eq!(detect_indent_folds(&src), vec![FoldRange::new(0, 3)]);
    }

    #[test]
    fn test_python_comment_runs_fold() {
        let src = lines("# a\n# b\n\n# single\nx = 1\n# c\n# d\n# e");
        assert_eq!(detect_indent_folds(&src), vec![FoldRange::new(0, 1), FoldRange::new(5, 7)]);
    }

    #[test]
    fn test_json_arrays_fold_across_lines() {
        // 頂層陣列可折疊；同一行內閉合的 [] 不折疊
        let src = lines("[\n  1,\n  [2, 3],\n  4\n]\nx");
        assert_eq!(detect_folds(&src), vec![FoldRange::new(0, 4)]);
        let src = lines("let v = [\n    1,\n    2,\n];\nuse_it(v);");
        assert_eq!(detect_brackets(&src), vec![FoldRange::new(0, 3)], "only multi-line brackets fold");
        // 字串與註解裡的 ] 不參與配對
        let src = lines("let s = \"]\";\n// ]\nlet v = [\n    1,\n];");
        assert_eq!(detect_brackets(&src), vec![FoldRange::new(2, 4)]);
    }

    #[test]
    fn test_python_bracket_blocks_fold() {
        // 多行陣列字面值折疊；字串與 # 註解裡的 [] 被忽略
        let src = lines(
            "a = [\n    1,\n    \"[not folded]\",\n    2,  # ] inside comment\n]\nb = [1, 2]\nrun()",
        );
        let ranges = detect_indent_folds(&src);
        assert!(ranges.contains(&FoldRange::new(0, 4)), "{ranges:?}");
    }

    #[test]
    fn test_python_bracket_nested_and_unterminated() {
        let src = lines("m = [\n    [1,\n    2],\n]\nend()");
        assert_eq!(detect_bracket_blocks(&src), vec![FoldRange::new(0, 3)]);
        // 未閉合的 [ 不產生摺疊
        let src = lines("a = [1,\n2\n");
        assert!(detect_bracket_blocks(&src).is_empty());
    }

    #[test]
    fn test_powershell_braces_comments_and_here_strings() {
        let src = lines(
            "function Test {\n    # { comment\n    Write-Host \"{\"\n}\n$s = @\"\n{ not a brace\n\"@\nfunction B {\n}\n",
        );
        assert_eq!(
            detect_folds_with(&src, CommentStyle::PowerShell),
            vec![FoldRange::new(0, 3), FoldRange::new(7, 8)],
            "braces inside comments, strings and here-strings are ignored"
        );
        let src = lines("<#\n{ ignored\n#>\nfunction C {\n}\n");
        assert_eq!(
            detect_folds_with(&src, CommentStyle::PowerShell),
            vec![FoldRange::new(0, 2), FoldRange::new(3, 4)]
        );
        let src = lines("# one\n# two\nGet-Date\n");
        assert_eq!(detect_folds_with(&src, CommentStyle::PowerShell), vec![FoldRange::new(0, 1)]);
    }

    #[test]
    fn test_ini_and_ztr_sections_fold() {
        // INI 與 ztr（*.ztrtoml）共用 [section] / [[section]] 分節折疊。
        let src = lines(
            "; top comment\n[alpha]\na = 1\nb = 2\n\n[[group]]\nx = [1, 2]\ny = 3\n\n\n[beta]\nc = 4\n",
        );
        let expected = vec![FoldRange::new(1, 3), FoldRange::new(5, 7), FoldRange::new(10, 11)];
        assert_eq!(detect_sections(&src), expected, "sections fold to the line before the next header, trailing blanks excluded");
        for syntax in ["INI", "ztr"] {
            let mut model = FoldModel::default();
            model.refresh(&src, syntax, 1);
            assert_eq!(model.candidates(), expected.as_slice(), "{syntax} sections fold");
            model.toggle(5);
            assert_eq!(model.active(), &[FoldRange::new(5, 7)]);
            assert!(model.header_of(6).is_some(), "entries below the folded header hide");
        }
        // 值行不會被誤當節頭：`x = [1, 2]` 不開新節。
        let src = lines("[a]\nx = [1,\n2]\n[b]\ny = 1\n");
        assert_eq!(detect_sections(&src), vec![FoldRange::new(0, 2), FoldRange::new(3, 4)]);
        // 空節（沒有條目）不產生折疊。
        let src = lines("[only]\n");
        assert!(detect_sections(&src).is_empty());
        // 緊鄰下一節頭的註釋行屬於下一節的說明，收起上一節時保持可見。
        let src = lines(
            "[a]\nx = 1\n\n# next section comment\n[b]\ny = 2\n\n; ini style comment\n[c]\nz = 3\n",
        );
        assert_eq!(
            detect_sections(&src),
            vec![FoldRange::new(0, 1), FoldRange::new(4, 5), FoldRange::new(8, 9)],
            "comment runs above a header stay outside the previous fold"
        );
    }

    #[test]
    fn test_xml_and_html_tag_folds() {
        // .drawio 式巢狀：外層與內層各自可摺疊
        let src = lines(
            "<mxfile host=\"x\">\n  <diagram name=\"a\">\n    <root>\n      <cell/>\n    </root>\n  </diagram>\n</mxfile>\n",
        );
        assert_eq!(
            detect_tag_folds(&src),
            vec![FoldRange::new(0, 6), FoldRange::new(1, 5), FoldRange::new(2, 4)],
            "nested elements fold; self-closing <cell/> does not"
        );
        // 註解、CDATA、處理指令不參與配對
        let src = lines("<a>\n<!-- <b>\nstill comment -->\n<![CDATA[ <c> raw ]]>\n<?pi x=\"<d>\"?>\n</a>\n");
        assert_eq!(detect_tag_folds(&src), vec![FoldRange::new(0, 5)]);
        // 同一行開闔的元素不摺疊；屬性中的 `>` 不會提前結束標籤
        let src = lines("<a><b>x</b></a>\n<e attr=\"x>y\">\n<e/>\n</e>\n");
        assert_eq!(detect_tag_folds(&src), vec![FoldRange::new(1, 3)]);
        // HTML void 元素不開摺疊
        let src = lines("<div>\n<img src=\"x\">\n<br/>\n</div>\n");
        assert_eq!(detect_tag_folds(&src), vec![FoldRange::new(0, 3)]);
        // 不配對的關閉標籤被忽略
        let src = lines("</oops>\n<a>\nx\n</a>\n");
        assert_eq!(detect_tag_folds(&src), vec![FoldRange::new(1, 3)]);
        // XML 與 HTML 語法都走標籤摺疊
        for syntax in ["XML", "HTML"] {
            let mut model = FoldModel::default();
            model.refresh(&src, syntax, 1);
            assert_eq!(model.candidates(), &[FoldRange::new(1, 3)], "{syntax} folds by tags");
        }
    }

    #[test]
    fn test_shell_brace_folds() {
        // 函式與 `{ }` 區塊摺疊；`${var}}` 展開與 `#` 註解中的 `{` 不開摺疊
        let src = lines(
            "deploy() {\n  cp a b\n  if [ -f x ]; then\n    rm x\n  fi\n}\nfoo=${bar}\n# stray { comment\n",
        );
        let expected = [FoldRange::new(0, 5)];
        for syntax in ["Shell", "Bourne Again Shell (bash)"] {
            let mut model = FoldModel::default();
            model.refresh(&src, syntax, 1);
            assert_eq!(model.candidates(), expected.as_slice(), "{syntax} folds braces");
        }
        // 單引號/雙引號字串中的括號被忽略（如 awk '…{…}…'）
        let src = lines("awk '{ print $1 }' f\nrun() {\ntrue\n}\n");
        assert_eq!(detect_folds_with(&src, CommentStyle::PowerShell), vec![FoldRange::new(1, 3)]);
    }

    #[test]
    fn test_foldable_syntax_list() {
        for name in ["C", "C++", "C#", "Java", "JavaScript", "Go", "Rust", "PHP", "Squirrel", "JSON", "Python", "PowerShell", "INI", "ztr", "XML", "HTML", "Shell", "Bourne Again Shell (bash)"] {
            assert!(is_foldable_syntax(name), "{name}");
        }
        for name in ["Markdown", "Plain Text", "YAML"] {
            assert!(!is_foldable_syntax(name), "{name}");
        }
    }

    // == Display mapping (display_to_line) ==

    /// Without active folds every display row IS the document line (clamped
    /// to the last line).
    #[test]
    fn display_to_line_without_folds_is_identity_clamped() {
        let model = FoldModel::default();
        assert_eq!(model.display_to_line(0, 5), 0);
        assert_eq!(model.display_to_line(4, 5), 4);
        // Out-of-range rows clamp to the last line.
        assert_eq!(model.display_to_line(9, 5), 4);
        // A single-line document always maps to line 0.
        assert_eq!(model.display_to_line(0, 1), 0);
        assert_eq!(model.display_to_line(3, 0), 0);
    }

    /// One collapsed range: display rows after the header skip the hidden
    /// lines.
    #[test]
    fn display_to_line_with_a_single_fold() {
        // Lines 0..=4 in the document; collapsing lines 1..=3 hides two.
        let mut model = FoldModel::default();
        model.active.push(FoldRange::new(0, 3));
        assert_eq!(model.display_to_line(0, 10), 0, "the header row stays on its line");
        assert_eq!(model.display_to_line(1, 10), 4, "the first row after the header skips the block");
        assert_eq!(model.display_to_line(2, 10), 5);
    }

    /// Nested/multiple collapsed ranges stack their hidden-line shifts.
    #[test]
    fn display_to_line_with_nested_folds() {
        let mut model = FoldModel::default();
        model.active.push(FoldRange::new(0, 2)); // hides lines 1..=2
        model.active.push(FoldRange::new(4, 6)); // hides lines 5..=6
        assert_eq!(model.display_to_line(0, 10), 0);
        assert_eq!(model.display_to_line(1, 10), 3, "past the first block: +2 hidden");
        assert_eq!(
            model.display_to_line(2, 10),
            4,
            "the second block's header is a visible row: only the first shift applies"
        );
        assert_eq!(model.display_to_line(3, 10), 7, "past both blocks: +2 +2");
        assert_eq!(model.display_to_line(9, 10), 9);
    }
}
