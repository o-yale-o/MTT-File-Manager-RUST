//! Fold detection / parsing: turn a document's lines into candidate
//! [`FoldRange`]s for braces, Python indentation, INI-style sections and
//! XML/HTML tags. Comments, strings and here-strings are skipped so braces
//! inside them never open a fold.

use super::{CommentStyle, FoldRange};

/// Find brace-based fold ranges (`{` line .. `}` line) for C-like files,
/// ignoring braces inside strings, character literals and comments.
#[cfg(test)]
pub fn detect_braces(lines: &[String]) -> Vec<FoldRange> {
    let mut braces = scan(lines, CommentStyle::CLike).0;
    braces.sort_by_key(|r| r.header);
    braces
}

/// Bracket (`[` … `]`) fold ranges for C-like files.
#[cfg(test)]
pub fn detect_brackets(lines: &[String]) -> Vec<FoldRange> {
    let mut brackets = scan(lines, CommentStyle::CLike).1;
    brackets.sort_by_key(|r| r.header);
    brackets
}

/// Every foldable range for C-like files: braces plus multi-line comments
/// (`/* ... */` and runs of consecutive `//` lines).
#[cfg(test)]
pub fn detect_folds(lines: &[String]) -> Vec<FoldRange> {
    detect_folds_with(lines, CommentStyle::CLike)
}

/// Brace and comment folds for the given comment/string style.
pub fn detect_folds_with(lines: &[String], style: CommentStyle) -> Vec<FoldRange> {
    let (mut ranges, mut brackets, mut comments) = scan(lines, style);
    ranges.append(&mut brackets);
    ranges.append(&mut comments);
    ranges.sort_by_key(|r| r.header);
    ranges
}

/// Python-style folding: a line whose code ends with `:` folds the lines below
/// it that are indented further, plus runs of `#` comment lines, plus multi-line
/// `[ … ]` array literals (a line that leaves a bracket open folds until it closes).
pub fn detect_indent_folds(lines: &[String]) -> Vec<FoldRange> {
    let mut out = Vec::new();
    let indents: Vec<Option<usize>> = lines.iter().map(|line| indent_width(line)).collect();
    for (i, line) in lines.iter().enumerate() {
        let Some(base) = indents[i] else { continue };
        if !python_opens_block(line) {
            continue;
        }
        let mut end = None;
        for (j, indent) in indents.iter().enumerate().skip(i + 1) {
            match indent {
                Some(ind) if *ind > base => end = Some(j),
                Some(_) => break,
                // Blank lines never end a block (they may carry its indentation).
                None => {}
            }
        }
        if let Some(end) = end {
            out.push(FoldRange::new(i, end));
        }
    }
    // Runs of `#` comment lines (two or more) fold like `//` runs.
    let mut run: Option<(usize, usize)> = None;
    for (i, line) in lines.iter().enumerate() {
        let is_comment = line.trim_start().starts_with('#');
        if is_comment {
            let start = run.map_or(i, |(start, _)| start);
            run = Some((start, i));
        } else if let Some((start, last)) = run.take()
            && last > start
        {
            out.push(FoldRange::new(start, last));
        }
    }
    if let Some((start, last)) = run
        && last > start
    {
        out.push(FoldRange::new(start, last));
    }
    // 多行 `[ … ]` 陣列字面值：一行結束時仍有未閉合的 `[`，折到閉合的那一行。
    out.extend(detect_bracket_blocks(lines));
    out.sort_by_key(|r| r.header);
    out
}

/// INI/TOML-style sections: a trimmed line that is exactly a `[section]` or
/// `[[section]]` header folds every entry below it until the line before the
/// next header. Trailing blank lines are excluded from the range, and so is a
/// comment run (`#` / `;` full-line comments) directly above the next header —
/// those comments describe the next section and must stay visible when the
/// previous section collapses. A section with no entries produces no fold.
pub fn detect_section_folds(lines: &[String]) -> Vec<FoldRange> {
    let is_header = |line: &str| {
        let t = line.trim();
        t.starts_with('[') && t.ends_with(']')
    };
    let stays_visible = |line: &str| {
        let t = line.trim();
        t.is_empty() || t.starts_with('#') || t.starts_with(';')
    };
    let headers: Vec<usize> = lines.iter().enumerate().filter(|(_, l)| is_header(l)).map(|(i, _)| i).collect();
    let mut out = Vec::new();
    for (n, &header) in headers.iter().enumerate() {
        let limit = headers.get(n + 1).copied().unwrap_or(lines.len());
        let mut end = limit.saturating_sub(1);
        while end > header && stays_visible(&lines[end]) {
            end -= 1;
        }
        if end > header {
            out.push(FoldRange::new(header, end));
        }
    }
    out
}

/// INI/TOML-style sections (kept for parity with the other `detect_*` helpers).
#[cfg(test)]
pub fn detect_sections(lines: &[String]) -> Vec<FoldRange> {
    detect_section_folds(lines)
}

/// HTML void elements: written without a close tag, so they must never open a fold.
const HTML_VOID_TAGS: [&str; 12] =
    ["area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "source", "wbr"];

/// XML/HTML tag folds: an element whose open tag closes (`>`) and whose matching
/// `</name>` sit on different lines folds the lines between them. Comments,
/// CDATA, processing instructions, self-closing tags and attributes spanning
/// lines are handled; a lone unmatched close tag is ignored. Only spans of 2+
/// lines produce a fold.
pub fn detect_tag_folds(lines: &[String]) -> Vec<FoldRange> {
    fn tag_name(text: &[u8], from: usize) -> (&str, usize) {
        let mut end = from;
        while end < text.len()
            && (text[end].is_ascii_alphanumeric() || text[end] == b'_' || text[end] == b'-' || text[end] == b'.' || text[end] == b':')
        {
            end += 1;
        }
        (std::str::from_utf8(&text[from..end]).unwrap_or(""), end)
    }

    // Open elements: (name, line where the open tag's `>` sits)
    let mut stack: Vec<(&str, usize)> = Vec::new();
    let mut out = Vec::new();
    let mut in_comment = false;
    for (line_no, line) in lines.iter().enumerate() {
        let text = line.as_bytes();
        let mut i = 0usize;
        while i < text.len() {
            if in_comment {
                match text[i..].windows(3).position(|w| w == b"-->") {
                    Some(at) => {
                        in_comment = false;
                        i += at + 3;
                    }
                    None => break,
                }
            } else if text[i] == b'<' {
                let b = text.get(i + 1).copied();
                if b == Some(b'!') {
                    if text[i..].starts_with(b"<![CDATA[") {
                        // Skip to the closing `]]>` (or past the line opener).
                        match text[i..].windows(3).position(|w| w == b"]]>") {
                            Some(at) => i += at + 3,
                            None => break,
                        }
                    } else {
                        in_comment = true;
                        i += 4;
                    }
                } else if b == Some(b'?') {
                    match text[i..].windows(2).position(|w| w == b"?>") {
                        Some(at) => i += at + 2,
                        None => break,
                    }
                } else if b == Some(b'/') {
                    let (name, end) = tag_name(text, i + 2);
                    if end > i + 2 {
                        if let Some(at) = text[end..].iter().position(|&c| c == b'>') {
                            // Close the nearest matching open element; anything
                            // opened inside it ends at the same fold range.
                            if let Some(pos) = stack.iter().rposition(|(n, _)| n.eq_ignore_ascii_case(name)) {
                                let (_, header) = stack.remove(pos);
                                if header < line_no {
                                    out.push(FoldRange::new(header, line_no));
                                }
                                // Lenient recovery: anything left open inside the
                                // closed element folds nowhere, but the stack stays sane.
                                stack.truncate(pos);
                            }
                            i = end + at + 1;
                            continue;
                        }
                        break;
                    }
                    i += 2;
                } else if b.is_some_and(|c| c.is_ascii_alphabetic() || c == b'_') {
                    let (name, end) = tag_name(text, i + 1);
                    // Scan for the tag's `>`, keeping `>` inside quoted attributes inline.
                    let mut j = end;
                    let mut quote = 0u8;
                    let mut self_closing = false;
                    let mut closed = false;
                    while j < text.len() {
                        let c = text[j];
                        if quote != 0 {
                            if c == quote {
                                quote = 0;
                            }
                        } else if c == b'"' || c == b'\'' {
                            quote = c;
                        } else if c == b'>' {
                            closed = true;
                            self_closing = j > 0 && text[j - 1] == b'/';
                            break;
                        }
                        j += 1;
                    }
                    if !closed {
                        // Tag continues on the next line; treat as open once it closes later.
                        stack.push((name, usize::MAX));
                        break;
                    }
                    i = j + 1;
                    if self_closing
                        || name.eq_ignore_ascii_case("!--")
                        || HTML_VOID_TAGS.iter().any(|v| v.eq_ignore_ascii_case(name))
                    {
                        continue;
                    }
                    stack.push((name, line_no));
                } else {
                    i += 1;
                }
            } else {
                i += 1;
            }
        }
    }
    out.sort_by_key(|r| r.header);
    out
}

/// Multi-line `[ … ]` blocks: a line that ends with an unclosed `[` folds until
/// the line whose last `]` brings the depth back to zero. Brackets inside
/// strings and `#` comments are ignored. Only spans of 2+ lines produce a fold.
pub fn detect_bracket_blocks(lines: &[String]) -> Vec<FoldRange> {
    let mut out = Vec::new();
    let mut depth = 0usize;
    let mut header: Option<usize> = None;
    for (line_no, line) in lines.iter().enumerate() {
        let code = strip_python_noise(line);
        let mut quote: Option<char> = None;
        let mut escaped = false;
        for c in code.chars() {
            if escaped {
                escaped = false;
                continue;
            }
            match quote {
                Some(q) => {
                    if c == '\\' {
                        escaped = true;
                    } else if c == q {
                        quote = None;
                    }
                }
                None => match c {
                    '"' | '\'' => quote = Some(c),
                    '[' => depth += 1,
                    ']' if depth > 0 => depth -= 1,
                    _ => {}
                },
            }
        }
        if depth > 0 {
            if header.is_none() {
                header = Some(line_no);
            }
        } else if let Some(start) = header.take()
            && line_no > start
        {
            out.push(FoldRange::new(start, line_no));
        }
    }
    out
}

/// Strip a `#` comment from a Python line (string-aware enough for folding:
/// a `#` inside a quoted string is kept, one outside is treated as a comment).
fn strip_python_noise(line: &str) -> &str {
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for (idx, c) in line.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match quote {
            Some(q) => {
                if c == '\\' {
                    escaped = true;
                } else if c == q {
                    quote = None;
                }
            }
            None => match c {
                '"' | '\'' => quote = Some(c),
                '#' => return &line[..idx],
                _ => {}
            },
        }
    }
    line
}

/// Leading indentation width; `None` for blank lines. Tabs count as four columns.
fn indent_width(line: &str) -> Option<usize> {
    let mut width = 0usize;
    for c in line.chars() {
        match c {
            ' ' => width += 1,
            '\t' => width += 4,
            _ => break,
        }
    }
    (!line.trim().is_empty()).then_some(width)
}

/// Does this Python line open a block? Code ending in `:` (a trailing `#` comment
/// is ignored, string contents are not parsed).
fn python_opens_block(line: &str) -> bool {
    let code = line.split('#').next().unwrap_or("");
    code.trim_end().ends_with(':')
}

/// One pass over the text: brace pairs, block comments and line-comment runs.
///
/// This is a deliberately small scanner: it understands what C-like and
/// PowerShell files use for folding, not the full grammar. Unbalanced braces
/// and unterminated comments simply produce no fold.
fn scan(lines: &[String], style: CommentStyle) -> (Vec<FoldRange>, Vec<FoldRange>, Vec<FoldRange>) {
    let mut braces = Vec::new();
    let mut brackets = Vec::new();
    let mut comments = Vec::new();
    let mut open: Vec<usize> = Vec::new();
    let mut open_brk: Vec<usize> = Vec::new();
    let mut in_block_comment = false;
    let mut block_open: Option<usize> = None;
    // C++ raw string: `R"delim( ... )delim"` may span lines and contains raw braces.
    let mut raw: Option<String> = None;
    let mut raw_matched = 0usize;
    // PowerShell here-string terminator quote (`@"`/`@'`); `None` when not inside one.
    let mut here: Option<char> = None;
    // Run of consecutive line comments (a blank line or code line ends it).
    let mut run_start: Option<usize> = None;
    let mut run_last: Option<usize> = None;
    for (line_no, line) in lines.iter().enumerate() {
        if let Some(quote) = here {
            if line.trim_start().starts_with(&format!("{quote}@")) {
                here = None;
            }
            if let (Some(start), Some(last)) = (run_start.take(), run_last.take())
                && last > start
            {
                comments.push(FoldRange::new(start, last));
            }
            continue;
        }
        let mut chars = line.chars().peekable();
        let mut quote: Option<char> = None;
        let mut first_nonspace = true;
        let mut starts_line_comment = false;
        while let Some(c) = chars.next() {
            if let Some(pattern) = &raw {
                first_nonspace = false;
                // Match `)delim"` one character at a time; braces inside are ignored.
                let expected = pattern.chars().nth(raw_matched);
                if expected == Some(c) {
                    raw_matched += 1;
                    if raw_matched == pattern.chars().count() {
                        raw = None;
                        raw_matched = 0;
                    }
                } else {
                    raw_matched = usize::from(c == ')');
                }
                continue;
            }
            if in_block_comment {
                first_nonspace = false;
                let closes = match style {
                    CommentStyle::CLike => c == '*' && chars.peek() == Some(&'/'),
                    CommentStyle::PowerShell => c == '#' && chars.peek() == Some(&'>'),
                };
                if closes {
                    chars.next();
                    in_block_comment = false;
                    if let Some(header) = block_open.take()
                        && line_no > header
                    {
                        comments.push(FoldRange::new(header, line_no));
                    }
                }
                continue;
            }
            if let Some(q) = quote {
                first_nonspace = false;
                match style {
                    CommentStyle::CLike => {
                        if c == '\\' {
                            chars.next();
                        } else if c == q {
                            quote = None;
                        }
                    }
                    CommentStyle::PowerShell => {
                        if q == '"' && c == '`' {
                            chars.next(); // `"` escapes the next character
                        } else if q == '\'' && c == '\'' && chars.peek() == Some(&'\'') {
                            chars.next(); // '' is an escaped quote
                        } else if c == q {
                            quote = None;
                        }
                    }
                }
                continue;
            }
            // Line comment marker: `//` for C-like, `#` for PowerShell.
            let line_marker = match style {
                CommentStyle::CLike => c == '/' && chars.peek() == Some(&'/'),
                CommentStyle::PowerShell => c == '#',
            };
            if line_marker {
                if first_nonspace {
                    starts_line_comment = true;
                }
                break;
            }
            // Block comment opener: `/*` or `<#`.
            let block_marker = match style {
                CommentStyle::CLike => c == '/' && chars.peek() == Some(&'*'),
                CommentStyle::PowerShell => c == '<' && chars.peek() == Some(&'#'),
            };
            if block_marker {
                first_nonspace = false;
                chars.next();
                in_block_comment = true;
                block_open = Some(line_no);
                continue;
            }
            // C++11 raw string literal: R"delim( ... )delim"
            if style == CommentStyle::CLike && c == 'R' && chars.peek() == Some(&'"') {
                first_nonspace = false;
                chars.next();
                let mut delim = String::new();
                let mut ok = false;
                while let Some(&next) = chars.peek() {
                    if next == '(' {
                        chars.next();
                        ok = true;
                        break;
                    }
                    if delim.len() >= 16 || next.is_whitespace() || next == '\\' || next == ')' {
                        break;
                    }
                    delim.push(next);
                    chars.next();
                }
                if ok {
                    raw = Some(format!("){delim}\""));
                    raw_matched = 0;
                }
                continue;
            }
            // PowerShell here-string opener: `@"` or `@'` must end the line.
            if style == CommentStyle::PowerShell && c == '@' {
                let Some(&q) = chars.peek() else { first_nonspace = false; continue };
                if q == '"' || q == '\'' {
                    chars.next();
                    if chars.clone().all(|ch| ch.is_whitespace()) {
                        here = Some(q);
                        break;
                    }
                }
                first_nonspace = false;
                continue;
            }
            match c {
                '"' | '\'' => {
                    first_nonspace = false;
                    quote = Some(c);
                }
                '{' => {
                    first_nonspace = false;
                    open.push(line_no);
                }
                '}' => {
                    first_nonspace = false;
                    if let Some(header) = open.pop()
                        && line_no > header
                    {
                        braces.push(FoldRange::new(header, line_no));
                    }
                }
                '[' => {
                    first_nonspace = false;
                    open_brk.push(line_no);
                }
                ']' => {
                    first_nonspace = false;
                    if let Some(header) = open_brk.pop()
                        && line_no > header
                    {
                        brackets.push(FoldRange::new(header, line_no));
                    }
                }
                c if c.is_whitespace() => {}
                _ => first_nonspace = false,
            }
        }
        // Close/extend the line-comment run. Blank lines break it, as do code
        // lines with a trailing comment (the comment is not the first token there).
        if starts_line_comment {
            run_start.get_or_insert(line_no);
            run_last = Some(line_no);
        } else if let (Some(start), Some(last)) = (run_start.take(), run_last.take())
            && last > start
        {
            comments.push(FoldRange::new(start, last));
        }
    }
    if let (Some(start), Some(last)) = (run_start, run_last)
        && last > start
    {
        comments.push(FoldRange::new(start, last));
    }
    (braces, brackets, comments)
}
