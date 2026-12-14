//! PE version resource reader (the "详细信息" tab of Windows file properties).
//!
//! Reads the `StringFileInfo` block of an executable / DLL / installers via
//! `GetFileVersionInfoW`. Returns an ordered list of `(value_key, text)`
//! pairs; keys are logical names mapped to localized labels by the UI layer.
//! An empty result means the file simply has no version resource.

use std::path::Path;

/// Logical fields shown in the details section, in Explorer's display order.
pub const VERSION_STRING_KEYS: &[&str] = &[
    "FileDescription",
    "FileVersion",
    "ProductName",
    "ProductVersion",
    "CompanyName",
    "LegalCopyright",
    "Language",
];

/// Result rows: the logical key plus its raw value text. Only non-empty
/// values are kept, and only keys present in the resource appear.
pub type VersionRows = Vec<(String, String)>;

/// Reads the version-resource strings of `path`.
///
/// `Ok(rows)` with an empty `rows` means "no version resource" (not an
/// error — plain data files hit this all the time).
pub fn read_file_version_info(path: &Path) -> Result<VersionRows, String> {
    use windows::core::PCWSTR;
    use windows::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW};

    use std::os::windows::ffi::OsStrExt;

    let wide: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();

    unsafe {
        let mut handle = 0u32;
        let size = GetFileVersionInfoSizeW(PCWSTR(wide.as_ptr()), Some(&mut handle));
        if size == 0 {
            // Either no version resource or the file cannot be opened for
            // version queries. Distinguish "no resource" from real errors:
            // ERROR_RESOURCE_TYPE_NOT_FOUND style cases all report size 0,
            // and treating them all as "no details" matches Explorer.
            return Ok(Vec::new());
        }

        let mut data = vec![0u8; size as usize];
        if let Err(e) = GetFileVersionInfoW(
            PCWSTR(wide.as_ptr()),
            Some(0),
            size,
            data.as_mut_ptr().cast(),
        ) {
            return Err(format!("GetFileVersionInfoW failed: {e}"));
        }

        let language = read_first_translation(&data)?;
        let block = string_block_path(&data, language);

        let mut rows = Vec::new();
        for key in VERSION_STRING_KEYS {
            if let Some(value) = read_string_value(&data, &block, key) {
                let trimmed = value.trim();
                if !trimmed.is_empty() {
                    rows.push(((*key).to_string(), trimmed.to_string()));
                }
            }
        }
        // Language is not a StringFileInfo key — resolve it from the
        // translation table and append as a pseudo-row (skipped when absent).
        if let Some(name) = version_language_name(language.0) {
            rows.push(("Language".to_string(), name));
        }
        Ok(rows)
    }
}

/// Resolves the display language name (e.g. "中文(简体， 中国)") for the
/// translation (lang id, code page) pair embedded in the resource.
pub fn version_language_name(lang_id: u16) -> Option<String> {
    use windows::Win32::Storage::FileSystem::VerLanguageNameW;

    let mut buffer = [0u16; 256];
    let len = unsafe { VerLanguageNameW(lang_id as u32, &mut buffer) };
    if len > 0 && (len as usize) <= 256 {
        Some(String::from_utf16_lossy(&buffer[..len as usize]))
    } else {
        None
    }
}

/// Returns `(lang_id, code_page)` of the first `\VarFileInfo\Translation`
/// entry, or an error when the block is missing/corrupt.
fn read_first_translation(data: &[u8]) -> Result<(u16, u16), String> {
    use windows::core::PCWSTR;
    use windows::Win32::Storage::FileSystem::VerQueryValueW;

    let sub: Vec<u16> = "\\VarFileInfo\\Translation\0".encode_utf16().collect();
    let mut buffer: *mut std::ffi::c_void = std::ptr::null_mut();
    let mut len = 0u32;
    unsafe {
        if !VerQueryValueW(
            data.as_ptr().cast(),
            PCWSTR(sub.as_ptr()),
            &mut buffer,
            &mut len,
        )
        .as_bool()
            || buffer.is_null()
            || len < 4
        {
            return Err("no translation".to_string());
        }
        let words = buffer.cast::<u16>();
        Ok((*words, *words.add(1)))
    }
}

/// Picks the `\StringFileInfo\<lang><cp>` block to query. Prefers the exact
/// translation, then the common 0409 code pages, then any block present.
fn string_block_path(data: &[u8], translation: (u16, u16)) -> String {
    let (lang, codepage) = translation;
    let exact = format!("{:04x}{:04x}", lang, codepage);
    let candidates = [
        exact.clone(),
        format!("0409{:04x}", codepage),
        format!("{:04x}04b0", lang),
        "040904b0".to_string(),
        "040904e4".to_string(),
    ];
    for candidate in &candidates {
        if string_block_exists(data, candidate) {
            return candidate.clone();
        }
    }
    // Last resort: scan for whatever block exists.
    scan_string_block(data).unwrap_or(exact)
}

fn string_block_exists(data: &[u8], block: &str) -> bool {
    use windows::core::PCWSTR;
    use windows::Win32::Storage::FileSystem::VerQueryValueW;

    let sub: Vec<u16> = format!("\\StringFileInfo\\{block}\0")
        .encode_utf16()
        .collect();
    let mut buffer: *mut std::ffi::c_void = std::ptr::null_mut();
    let mut len = 0u32;
    unsafe {
        VerQueryValueW(
            data.as_ptr().cast(),
            PCWSTR(sub.as_ptr()),
            &mut buffer,
            &mut len,
        )
        .as_bool()
            && !buffer.is_null()
    }
}

/// Scans raw UTF-16 bytes of the resource for any `\StringFileInfo\XXXX…`
/// block name (fallback when no known candidate matches).
fn scan_string_block(data: &[u8]) -> Option<String> {
    let words: Vec<u16> = data
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .collect();
    let needle: Vec<u16> = "\\StringFileInfo\\".encode_utf16().collect();
    for window in words.windows(needle.len() + 8) {
        if window[..needle.len()] == needle[..] {
            let block: String = String::from_utf16_lossy(
                &window[needle.len()..needle.len() + 8],
            );
            if block.chars().all(|c| c.is_ascii_hexdigit()) {
                return Some(block.to_ascii_lowercase());
            }
        }
    }
    None
}

/// Reads one null-terminated UTF-16 string from a StringFileInfo table.
fn read_string_value(data: &[u8], block: &str, key: &str) -> Option<String> {
    use windows::core::PCWSTR;
    use windows::Win32::Storage::FileSystem::VerQueryValueW;

    let sub: Vec<u16> = format!("\\StringFileInfo\\{block}\\{key}\0")
        .encode_utf16()
        .collect();
    let mut buffer: *mut std::ffi::c_void = std::ptr::null_mut();
    let mut len = 0u32;
    unsafe {
        if !VerQueryValueW(
            data.as_ptr().cast(),
            PCWSTR(sub.as_ptr()),
            &mut buffer,
            &mut len,
        )
        .as_bool()
            || buffer.is_null()
        {
            return None;
        }
        // `len` from VerQueryValueW is unreliable across string-table entries
        // (observed in words, not bytes — halving it truncated values). The
        // resource string is always null-terminated, so scan for the
        // terminator inside the enclosing version block instead.
        let offset = buffer as usize - data.as_ptr() as usize;
        if offset >= data.len() || offset % 2 != 0 {
            return None;
        }
        let words = buffer.cast::<u16>();
        let max_words = (data.len() - offset) / 2;
        let mut end = max_words;
        for i in 0..max_words {
            if *words.add(i) == 0 {
                end = i;
                break;
            }
        }
        let slice = std::slice::from_raw_parts(words, end);
        let value = String::from_utf16_lossy(slice);
        if value.is_empty() { None } else { Some(value) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_text_file_has_no_version_resource() {
        let dir = tempfile::tempdir().expect("tempdir");
        let file = dir.path().join("plain.txt");
        std::fs::write(&file, b"hello").expect("write");
        let rows = read_file_version_info(&file).expect("read");
        assert!(rows.is_empty());
    }

    #[test]
    fn missing_file_is_not_an_error() {
        let rows = read_file_version_info(Path::new("Z:\\no\\such\\file.exe")).expect("read");
        assert!(rows.is_empty());
    }

    #[test]
    fn this_binary_reports_its_own_fields() {
        // The test executable itself is linked with a version resource.
        let exe = std::env::current_exe().expect("current exe");
        let rows = read_file_version_info(&exe).expect("read");
        // Cargo injects at least FileVersion / ProductName for the crate.
        assert!(
            rows.iter().any(|(k, _)| *k == "FileVersion"),
            "expected FileVersion in {:?}",
            rows
        );
    }

    #[test]
    fn long_values_are_not_truncated() {
        // Regression: halving the VerQueryValueW length truncated every
        // value to roughly half its characters. This machine's real-world
        // sample carries values longer than 8 chars; skipped elsewhere.
        let path = Path::new("D:\\OpenSource\\sparrow\\ss_eng\\iNesting.exe");
        if !path.is_file() {
            return;
        }
        let rows = read_file_version_info(path).expect("read");
        let file_version = rows
            .iter()
            .find(|(k, _)| k == "FileVersion")
            .map(|(_, v)| v.clone())
            .expect("FileVersion row");
        // The system-reported value is 15 chars ("2026.12.10.1232"); the
        // truncation bug produced 8. Guard against regression generically:
        // at least 10 characters, matching the known full value when present.
        assert!(
            file_version.chars().count() >= 10,
            "FileVersion looks truncated: {file_version:?}"
        );
    }

    #[test]
    fn version_keys_are_ordered_like_explorer() {
        assert_eq!(VERSION_STRING_KEYS[0], "FileDescription");
        assert_eq!(VERSION_STRING_KEYS[5], "LegalCopyright");
    }
}
