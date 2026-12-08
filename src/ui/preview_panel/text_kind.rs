//! Text / binary content classification for files whose extension gives no
//! answer (unknown extensions, non-standard naming).
//!
//! Decision chain (cheap vetoes first, one 8 KB sample, never the whole file):
//! 1. magic number table → binary
//! 2. BOM (UTF-8 / UTF-16 / UTF-32) → text
//! 3. no NUL: control-char ratio veto → strict UTF-8 → strict GBK (shape gate
//!    + plausible charset ratio) → binary
//!    has NUL: UTF-16 lane pattern → strict UTF-16 + plausibility → binary
//!
//! Deliberately NOT used: latin-1 (decodes anything, zero discrimination),
//! `IsTextUnicode` (unreliable), chardet (slow; the preview decode chain
//! already sniffs content after this verdict says "text").
//!
//! The sample is read on the calling thread on purpose: the preview panel
//! only classifies the single selected item and the read is capped at
//! `SAMPLE_MAX` bytes — the same cost class as a `stat`. Results are cached
//! per (path, mtime, size) for the whole session.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

/// How much of a big file to sample.
pub(crate) const SAMPLE_MAX: usize = 8 * 1024;
/// Below this the sample is too small to trust: default to text.
const SAMPLE_MIN_TRUSTED: usize = 16;
/// Veto threshold for non-printable control bytes (excluding \t \n \r \v \f).
const MAX_CONTROL_RATIO: f32 = 0.30;
/// Required share of printable/plausible characters after decoding.
/// UTF-16 keeps the tighter bar (its decoder almost never fails).
const MIN_PRINTABLE_RATIO: f32 = 0.95;
/// UTF-8 strict decode is itself a strong signal (random bytes almost never
/// form valid UTF-8), so its bar can absorb ANSI-colored logs' ESC sequences.
const MIN_UTF8_PRINTABLE_RATIO: f32 = 0.90;
/// Required share of characters inside the plausible text ranges for the
/// GBK / UTF-16 fallbacks (stricter than printable: garbage decodes to
/// rare/unassigned code points that this set rejects).
const MIN_PLAUSIBLE_RATIO: f32 = 0.98;
/// Share of GBK lead/trail byte pairs that must be valid for the GBK attempt.
const MIN_GBK_PAIR_RATIO: f32 = 0.95;

/// Session cache: path → (mtime secs, size, is_text).
fn verdict_cache() -> &'static Mutex<HashMap<PathBuf, (u64, u64, bool)>> {
    static CACHE: OnceLock<Mutex<HashMap<PathBuf, (u64, u64, bool)>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// True when the file content classifies as text. `false` also on IO errors
/// (let the caller keep its non-text fallback).
pub(crate) fn content_looks_like_text(path: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let size = meta.len();
    let key = path.to_path_buf();
    if let Ok(cache) = verdict_cache().lock() {
        if let Some((cached_mtime, cached_size, verdict)) = cache.get(&key) {
            if *cached_mtime == mtime && *cached_size == size {
                return *verdict;
            }
        }
    }
    let verdict = match read_sample(path) {
        Some(sample) => matches!(classify(&sample), Verdict::Text),
        None => false,
    };
    if let Ok(mut cache) = verdict_cache().lock() {
        cache.insert(key, (mtime, size, verdict));
    }
    verdict
}

/// First `SAMPLE_MAX` bytes of `path` (None on IO errors). Shared with the
/// PLT content sniff so no preview path reads more than one 8 KB sample.
pub(crate) fn read_sample(path: &Path) -> Option<Vec<u8>> {
    use std::io::Read;
    let mut file = std::fs::File::open(path).ok()?;
    let mut sample = vec![0u8; SAMPLE_MAX];
    let mut read = 0usize;
    loop {
        let n = file.read(&mut sample[read..]).ok()?;
        if n == 0 {
            break;
        }
        read += n;
    }
    sample.truncate(read);
    Some(sample)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Verdict {
    Text,
    Binary,
}

/// Pure classification over one sample block. Empty and tiny samples default
/// to text (too little data to trust a veto).
fn classify(sample: &[u8]) -> Verdict {
    // 0. Magic numbers: the cheapest veto, valid even for tiny files, and it
    //    must run before byte statistics because binary headers can be ASCII
    //    ("MZ", "BM").
    if sample.len() >= 8 && magic_hit(sample) {
        return Verdict::Binary;
    }
    if sample.len() < SAMPLE_MIN_TRUSTED {
        return Verdict::Text;
    }
    // 2. BOMs are authoritative.
    if sample.starts_with(&[0xEF, 0xBB, 0xBF]) {
        return Verdict::Text; // UTF-8 BOM: binary content after it is rare and
                              // the strict decode below still gates the preview.
    }
    if sample.starts_with(&[0xFF, 0xFE, 0x00, 0x00]) || sample.starts_with(&[0x00, 0x00, 0xFE, 0xFF]) {
        return decode_text(sample, sample[0] == 0xFF, true);
    }
    if sample.starts_with(&[0xFF, 0xFE]) || sample.starts_with(&[0xFE, 0xFF]) {
        return decode_text(&sample[2..], sample[0] == 0xFF, false);
    }
    // 3. NUL bytes: BOM-less UTF-16 text contains them, so try a strict
    //    UTF-16 decode (both lanes, 95% printable gate rejects random data);
    //    anything else with a NUL is binary.
    if sample.contains(&0x00) {
        if let Verdict::Text = decode_text(sample, true, false) {
            return Verdict::Text;
        }
        if let Verdict::Text = decode_text(sample, false, false) {
            return Verdict::Text;
        }
        return Verdict::Binary;
    }
    // 4. Control-byte ratio (single pass, early stop).
    if control_ratio(sample) > MAX_CONTROL_RATIO {
        return Verdict::Binary;
    }
    // 5. Strict UTF-8: succeeds only for real UTF-8/ASCII text.
    if let Ok(text) = std::str::from_utf8(sample) {
        return if printable_ratio(text.chars()) >= MIN_UTF8_PRINTABLE_RATIO {
            Verdict::Text
        } else {
            Verdict::Binary
        };
    }
    // 6. GBK: only when the byte shape pairs like GBK, then a strict decode
    //    plus a plausible-charset ratio (GB18030-style "decodes everything"
    //    binaries are rejected here).
    if gbk_shape_ok(sample) {
        use encoding_rs::GBK;
        let (text, _, had_errors) = GBK.decode(sample);
        if !had_errors && printable_ratio(text.chars()) >= MIN_PLAUSIBLE_RATIO {
            return Verdict::Text;
        }
    }
    Verdict::Binary
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MagicKind {
    Prefix,
    /// 4-byte brand name at offset 4 (ISO-BMFF: mp4/mov).
    BrandAt4,
}

/// (magic bytes, kind). Keep the table to formats actually seen on desktops.
const MAGIC: &[(&[u8], MagicKind)] = &[
    (b"%PDF", MagicKind::Prefix),
    (b"\x89PNG\r\n\x1a\n", MagicKind::Prefix),
    (b"GIF87a", MagicKind::Prefix),
    (b"GIF89a", MagicKind::Prefix),
    (b"\xff\xd8\xff", MagicKind::Prefix),                // JPEG
    (b"BM", MagicKind::Prefix),                          // BMP (ASCII "BM" + size, no false positives in practice)
    (b"RIFF", MagicKind::Prefix),                        // WAV/AVI/WEBP container
    (b"ID3", MagicKind::Prefix),                         // MP3
    (b"fLaC", MagicKind::Prefix),
    (b"OggS", MagicKind::Prefix),
    (b"ftyp", MagicKind::BrandAt4),                      // MP4/MOV
    (b"PK\x03\x04", MagicKind::Prefix),                  // zip family (jar/docx/xlsx/apk)
    (b"PK\x05\x06", MagicKind::Prefix),                  // empty zip
    (b"PK\x07\x08", MagicKind::Prefix),                  // spanned zip
    (b"7z\xbc\xaf\x27\x1c", MagicKind::Prefix),
    (b"Rar!\x1a\x07", MagicKind::Prefix),
    (b"\x1f\x8b", MagicKind::Prefix),                    // gzip
    (b"BZh", MagicKind::Prefix),                         // bzip2
    (b"\xfd7zXZ\x00", MagicKind::Prefix),                // xz
    (b"\x28\xb5\x2f\xfd", MagicKind::Prefix),            // zstd
    (b"MSCF", MagicKind::Prefix),                        // cab
    (b"\x7fELF", MagicKind::Prefix),
    (b"MZ", MagicKind::Prefix),                          // exe/dll
    (b"\x00\x61\x73\x6d", MagicKind::Prefix),            // wasm
    (b"\xca\xfe\xba\xbe", MagicKind::Prefix),            // java class
    (b"dex\n", MagicKind::Prefix),
    (b"SQLite format 3\x00", MagicKind::Prefix),
    (b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1", MagicKind::Prefix), // OLE: doc/xls/msi/lnk-container
    (b"\x4c\x00\x00\x00\x01\x14\x02\x00", MagicKind::Prefix), // .lnk
    (b"\x00\x01\x00\x00", MagicKind::Prefix),            // ttf/ico
    (b"OTTO", MagicKind::Prefix),                        // otf
    (b"wOFF", MagicKind::Prefix),
    (b"wOF2", MagicKind::Prefix),
];

fn magic_hit(sample: &[u8]) -> bool {
    MAGIC.iter().any(|(magic, kind)| match kind {
        MagicKind::Prefix => sample.starts_with(magic),
        MagicKind::BrandAt4 => sample.len() >= 8 && &sample[4..8] == *magic,
    })
}

/// Share of control bytes (C0 except the allowed whitespace set, plus DEL),
/// computed in one pass with early stop.
fn control_ratio(sample: &[u8]) -> f32 {
    let checked = sample.len().max(1);
    let mut controls = 0usize;
    for (index, &byte) in sample.iter().enumerate() {
        let is_control = byte < 0x09
            || (0x0E..=0x1F).contains(&byte)
            || byte == 0x7F;
        if is_control {
            controls += 1;
            // Early stop: no way back under the threshold even if the rest is clean.
            if controls as f32 / checked as f32 > MAX_CONTROL_RATIO {
                return 1.0;
            }
        }
    }
    controls as f32 / checked as f32
}

/// Strict UTF-16 decode (or UTF-32 for the BOM case) + plausibility gate.
fn decode_text(sample: &[u8], little_endian: bool, utf32: bool) -> Verdict {
    use encoding_rs::{UTF_16BE, UTF_16LE};
    let text = if utf32 {
        // encoding_rs has no UTF-32; the BOM case is short and manual.
        let bytes = &sample[4..];
        if bytes.len() % 4 != 0 {
            return Verdict::Binary;
        }
        let mut decoded = String::new();
        for chunk in bytes.chunks_exact(4) {
            let value = if little_endian {
                u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]])
            } else {
                u32::from_be_bytes([chunk[0], chunk[1], chunk[2], chunk[3]])
            };
            match char::from_u32(value) {
                Some(ch) => decoded.push(ch),
                None => return Verdict::Binary,
            }
        }
        decoded
    } else {
        let encoding = if little_endian { UTF_16LE } else { UTF_16BE };
        let (text, _, had_errors) = encoding.decode(sample);
        if had_errors {
            return Verdict::Binary;
        }
        text.into_owned()
    };
    if printable_ratio(text.chars()) >= MIN_PRINTABLE_RATIO {
        Verdict::Text
    } else {
        Verdict::Binary
    }
}

/// GBK lead/trail pairing quality. Text in GBK pairs almost perfectly;
/// random high bytes rarely do.
fn gbk_shape_ok(sample: &[u8]) -> bool {
    let mut leads = 0usize;
    let mut valid_pairs = 0usize;
    let mut index = 0usize;
    while index < sample.len() {
        let byte = sample[index];
        if byte < 0x80 {
            index += 1;
            continue;
        }
        if byte < 0x81 {
            return false; // 0x80 is not a valid GBK lead
        }
        leads += 1;
        if index + 1 >= sample.len() {
            break; // sample cut mid-character: fine
        }
        let trail = sample[index + 1];
        if (0x40..=0xFE).contains(&trail) && trail != 0x7F {
            valid_pairs += 1;
            index += 2;
        } else {
            index += 1;
        }
    }
    leads > 0 && valid_pairs as f32 / leads as f32 >= MIN_GBK_PAIR_RATIO
}

fn printable_ratio(chars: impl Iterator<Item = char>) -> f32 {
    let mut total = 0usize;
    let mut printable = 0usize;
    for ch in chars {
        total += 1;
        if plausible_char(ch) {
            printable += 1;
        }
    }
    if total == 0 {
        return 0.0;
    }
    printable as f32 / total as f32
}

/// Characters that can appear in real text this app previews: ASCII,
/// Latin letters, general punctuation, CJK blocks, kana, Hangul, fullwidth
/// forms, box drawing (text UI) and roman numerals. Everything else —
/// controls, surrogates, U+FFFD, unassigned/rare code points — is implausible.
fn plausible_char(ch: char) -> bool {
    if matches!(ch, '\t' | '\n' | '\r' | '\u{b}' | '\u{c}') {
        return true;
    }
    if ch.is_control() || ch == '\u{fffd}' {
        return false;
    }
    let cp = ch as u32;
    matches!(cp,
        0x20..=0x7E
        | 0x00A0..=0x02AF      // latin-1 supplement .. latin extended-B
        | 0x2010..=0x205E      // general punctuation
        | 0x2160..=0x217F      // roman numerals
        | 0x2500..=0x257F      // box drawing
        | 0x3000..=0x30FF      // CJK punctuation + kana
        | 0x3130..=0x318F      // Hangul compatibility
        | 0x4E00..=0x9FFF      // CJK unified ideographs
        | 0xAC00..=0xD7AF      // Hangul syllables
        | 0xF900..=0xFAFF      // CJK compatibility ideographs
        | 0xFF00..=0xFFEF      // fullwidth / halfwidth forms
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn verdict(sample: &[u8]) -> Verdict {
        classify(sample)
    }

    #[test]
    fn empty_and_tiny_default_to_text() {
        assert_eq!(verdict(b""), Verdict::Text);
        assert_eq!(verdict(b"hi"), Verdict::Text);
    }

    #[test]
    fn magic_headers_are_binary_even_when_ascii_prefixed() {
        assert_eq!(verdict(b"\x89PNG\r\n\x1a\n...."), Verdict::Binary);
        assert_eq!(verdict(b"%PDF-1.7 plain text-ish header"), Verdict::Binary);
        assert_eq!(verdict(b"MZ blah blah ascii prefix"), Verdict::Binary);
        assert_eq!(
            verdict(b"SQLite format 3\x00followed by pages"),
            Verdict::Binary
        );
        let mut mp4 = [0u8; 16];
        mp4[4..8].copy_from_slice(b"ftyp");
        assert_eq!(verdict(&mp4), Verdict::Binary);
    }

    #[test]
    fn utf8_and_ascii_text_pass() {
        let text = "hello world\r\n中文 UTF-8 内容 ok\r\n".repeat(4);
        assert_eq!(verdict(text.as_bytes()), Verdict::Text);
    }

    #[test]
    fn utf16_bom_and_bomless_pass() {
        let text = "UTF-16 中文内容 with ascii mix\n".repeat(6);
        // Build real UTF-16LE bytes (encoding_rs' encode() sniffs BOMs and
        // falls back to UTF-8, which would make the fixture meaningless).
        let mut le: Vec<u8> = Vec::new();
        for ch in text.chars() {
            le.extend_from_slice(&(ch as u16).to_le_bytes());
        }
        let mut with_bom = vec![0xFF, 0xFE];
        with_bom.extend_from_slice(&le);
        assert_eq!(verdict(&with_bom), Verdict::Text);
        assert_eq!(verdict(&le), Verdict::Text);
    }

    #[test]
    fn gbk_text_passes_but_random_high_bytes_fail() {
        let (gbk, _, _) = encoding_rs::GBK.encode("D:\\项目路径 简体中文测试 [INFO] ok\r\n");
        assert_eq!(verdict(&gbk), Verdict::Text);
        // Random bytes: high bytes rarely form valid GBK pairs.
        let mut junk = Vec::new();
        let mut state = 0x12345678u32;
        for _ in 0..512 {
            state = state.wrapping_mul(1664525).wrapping_add(1013904223);
            junk.push((state >> 24) as u8 | 0x80); // force high bytes
            state = state.wrapping_mul(1664525).wrapping_add(1013904223);
            junk.push((state >> 24) as u8);
        }
        assert_eq!(verdict(&junk), Verdict::Binary);
    }

    #[test]
    fn nul_without_utf16_lane_is_binary() {
        let mut blob = b"some ascii then binary".to_vec();
        blob.extend_from_slice(&[0x00, 0x01, 0x02, 0x03, 0xE2, 0x96, 0xB6, 0x00, 0x11]);
        blob.extend([0x41; 64]);
        assert_eq!(verdict(&blob), Verdict::Binary);
    }

    #[test]
    fn high_control_ratio_is_binary() {
        let mut blob = b"TEXT".to_vec();
        blob.extend([0x01; 64]);
        blob.extend([0x41; 8]);
        assert_eq!(verdict(&blob), Verdict::Binary);
    }

    #[test]
    fn ansi_colored_log_stays_text() {
        // ESC (0x1B) sequences in colored logs: low share, must not veto.
        let line = "\u{1b}[32mOK\u{1b}[0m build finished\r\n";
        let text = line.repeat(60);
        assert_eq!(verdict(text.as_bytes()), Verdict::Text);
    }
}
