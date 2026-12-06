//! Text loading and decoding for the preview: read the file, detect the
//! encoding, normalize it for display, and cache the result per path.

use std::path::Path as StdPath;
use std::sync::Arc;

use eframe::egui;

use super::render::{build_virtual_lines, VirtualLines};

pub(crate) struct CachedText {
    pub(crate) text: Arc<String>,
    /// Total file size in bytes when it was read.
    pub(crate) total_size: u64,
    pub(crate) error: Option<String>,
    /// Virtualization data for big files: byte offset of each line start
    /// (line i spans offsets[i]..offsets[i+1]) and the longest line in chars
    /// (drives the horizontal scroll extent).
    pub(crate) virtual_lines: Option<Arc<VirtualLines>>,
}

/// Shared loader result used by text and markdown previews.
pub(crate) struct SharedText {
    pub text: Arc<String>,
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
                error: hit.error.clone(),
                virtual_lines: hit.virtual_lines.clone(),
                total_size: hit.total_size,
            };
        }
        let loaded: Arc<CachedText> = Arc::new(load_text(path));
        let shared = SharedText {
            text: loaded.text.clone(),
            error: loaded.error.clone(),
            virtual_lines: loaded.virtual_lines.clone(),
            total_size: loaded.total_size,
        };
        d.insert_temp(id, loaded);
        shared
    })
}

pub(crate) fn load_text(path: &StdPath) -> CachedText {
    match std::fs::read(path) {
        Ok(bytes) => {
            let total_size = bytes.len() as u64;
            // No truncation: big files load in full and are rendered through
            // the virtualized viewer (only visible lines hit the layout pass).
            // Align to a UTF-16 boundary when the file has a BOM.
            let slice = if (bytes.len() % 2 == 1) && has_utf16_bom(&bytes) {
                &bytes[..bytes.len() - 1]
            } else {
                &bytes[..]
            };
            let text = decode(slice);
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
                error: None,
                virtual_lines,
            }
        }
        Err(e) => CachedText {
            text: Arc::new(String::new()),
            total_size: 0,
            error: Some(format!("{}: {}", path.display(), e)),
            virtual_lines: None,
        },
    }
}

pub(crate) fn has_utf16_bom(bytes: &[u8]) -> bool {
    bytes.starts_with(&[0xFF, 0xFE]) || bytes.starts_with(&[0xFE, 0xFF])
}

/// Normalize line endings and hide control characters: CRLF → LF, lone CR →
/// LF, any other C0/C1 control → space. `\t` is kept (the viewer renders it
/// as columns). Runs once at load time so every render path (highlighted,
/// plain, virtualized) shows clean editor-style text.
pub(crate) fn sanitize_for_display(text: &str) -> String {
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
pub(crate) fn decode(slice: &[u8]) -> String {
    use encoding_rs::{BIG5, EUC_JP, EUC_KR, GB18030, SHIFT_JIS, UTF_8};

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

pub(crate) fn guess_utf16(sample: &[u8]) -> Option<&'static encoding_rs::Encoding> {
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
mod encoding_tests {
    #[test]
    fn sanitize_normalizes_line_endings_and_controls() {
        assert_eq!(super::sanitize_for_display("a\r\nb\rc\nd"), "a\nb\nc\nd");
        assert_eq!(super::sanitize_for_display("x\u{1}[31my\u{7}z"), "x [31my z");
        assert_eq!(super::sanitize_for_display("tab\tkept"), "tab\tkept");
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
        let decoded = super::decode(&bytes[..end]);
        assert!(decoded.contains("中文内容测试"));
        assert!(!decoded.contains('\u{FFFD}'), "replacement char found — misdecoded");
    }

    /// GBK content (invalid as UTF-8) must be content-sniffed, not lossy-UTF8.
    #[test]
    fn gbk_content_decodes() {
        let (gbk, _, _) = encoding_rs::GBK.encode("D:项目路径 简体中文测试 [INFO] ok");
        let decoded = super::decode(&gbk);
        assert_eq!(decoded, "D:项目路径 简体中文测试 [INFO] ok");
    }

    /// Regression: a full-file load (larger than any viewport) must not
    /// panic or truncate. Uses a UNIQUE temp path: a fixed file name would
    /// collide with the same-named test running in parallel worktrees or
    /// processes, and the text cache is keyed by path process-wide.
    #[test]
    fn full_load_of_virtual_file_does_not_panic() {
        let dir = std::env::temp_dir().join(format!(
            "mtt-preview-virtual-{}-{}.txt",
            line!(),
            std::process::id()
        ));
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

    /// `guess_utf16`: the zero-lane pattern picks the byte order, prose does
    /// not guess, samples shorter than two units never guess.
    #[test]
    fn guess_utf16_lanes_and_limits() {
        assert_eq!(super::guess_utf16(b"abc"), None);
        // UTF-16LE: zeros on the odd lane ('a' 0 'b' 0 …).
        let le: Vec<u8> = "abcdef".encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
        assert_eq!(super::guess_utf16(&le), Some(encoding_rs::UTF_16LE));
        // UTF-16BE: zeros on the even lane.
        let be: Vec<u8> = "abcdef".encode_utf16().flat_map(|u| u.to_be_bytes()).collect();
        assert_eq!(super::guess_utf16(&be), Some(encoding_rs::UTF_16BE));
        // Plain ASCII has no zero lane to exploit.
        assert_eq!(super::guess_utf16(b"plain ascii text"), None);
    }
}
