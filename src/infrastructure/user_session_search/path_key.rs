//! Single implementation of the path-normalization keys used for search
//! deduplication and comparison, plus the shared "append unique items"
//! helper (refactor group G2, items D5/D6).
//!
//! Historic sites and their exact options:
//! 1. `user_session_search/scanner.rs` `normalize_path_key(&Path)` —
//!    ASCII fold, no slash rewrite, strip `\\?\`, keep `\\.\`, trailing-\ trim;
//! 2. `workers/global_search_worker.rs` `normalize_result_path(&str)` — same as 1;
//! 3. `ui/global_search_overlay/actions.rs` `normalize_path_for_compare(&str)` —
//!    Unicode fold, otherwise same as 1;
//! 4. `workers/tagged_results_worker.rs` `normalize_search_path_key(&str)` —
//!    Unicode fold, `/`→`\`, strip `\\?\` and `\\.\`, trailing-\ trim;
//! 5. `app/operations/drag_drop/validation.rs` `normalize_path_for_compare(&Path)` —
//!    ASCII fold, no slash rewrite, `\\?\unc\`→`\\` rewrite, strip `\\?\`,
//!    trim both trailing `\` and `/`.
//!
//! Ordering note: site 4 lowercases *after* stripping prefixes while sites
//! 1–3 lowercase first; prefixes are pure ASCII and folding never touches
//! `\` or `/`, so both orders produce identical output. This implementation
//! strips first, then folds, then trims.

use mtt_search_protocol::SearchResultItem;

/// Character-case folding applied to the key.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum PathKeyFold {
    /// `to_ascii_lowercase` (sites 1, 2, 5).
    Ascii,
    /// Unicode `to_lowercase` (sites 3, 4).
    Unicode,
}

/// Which trailing separators are trimmed (subject to the len>3 gate).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum PathKeyTrim {
    /// Sites 1–4: trim trailing `\` only.
    Backslash,
    /// Site 5: trim trailing `\` and `/`.
    BackslashAndSlash,
}

/// Options selecting one historic normalization behavior.
#[derive(Clone, Copy, Debug)]
pub(crate) struct PathKeyOpts {
    pub fold: PathKeyFold,
    pub slash_to_backslash: bool,
    /// Strip the verbatim prefix `\\?\` (sites 1–5).
    pub strip_verbatim: bool,
    /// Additionally strip the device namespace prefix `\\.\` (site 4).
    pub strip_device_namespace: bool,
    /// Rewrite a leading `\\?\unc\` to `\\` (site 5).
    pub rewrite_verbatim_unc: bool,
    pub trim: PathKeyTrim,
}

/// Options of historic sites 1, 2 and 5 share the ASCII + `\\?\`-only shape
/// except for trimming and UNC rewrite, so the per-site presets live here.
pub(crate) mod presets {
    use super::*;

    /// Sites 1 and 2 (`user_session_search/scanner.rs`,
    /// `workers/global_search_worker.rs`).
    pub(crate) const ASCII_BACKSLASH_TRIM: PathKeyOpts = PathKeyOpts {
        fold: PathKeyFold::Ascii,
        slash_to_backslash: false,
        strip_verbatim: true,
        strip_device_namespace: false,
        rewrite_verbatim_unc: false,
        trim: PathKeyTrim::Backslash,
    };

    /// Site 3 (`ui/global_search_overlay/actions.rs`).
    pub(crate) const UNICODE_BACKSLASH_TRIM: PathKeyOpts = PathKeyOpts {
        fold: PathKeyFold::Unicode,
        slash_to_backslash: false,
        strip_verbatim: true,
        strip_device_namespace: false,
        rewrite_verbatim_unc: false,
        trim: PathKeyTrim::Backslash,
    };

    /// Site 4 (`workers/tagged_results_worker.rs`).
    pub(crate) const UNICODE_SLASH_AND_DEVICE: PathKeyOpts = PathKeyOpts {
        fold: PathKeyFold::Unicode,
        slash_to_backslash: true,
        strip_verbatim: true,
        strip_device_namespace: true,
        rewrite_verbatim_unc: false,
        trim: PathKeyTrim::Backslash,
    };

    /// Site 5 (`app/operations/drag_drop/validation.rs`).
    pub(crate) const ASCII_UNC_TRIM_BOTH: PathKeyOpts = PathKeyOpts {
        fold: PathKeyFold::Ascii,
        slash_to_backslash: false,
        strip_verbatim: true,
        strip_device_namespace: false,
        rewrite_verbatim_unc: true,
        trim: PathKeyTrim::BackslashAndSlash,
    };
}

/// Normalize `path` into a comparison/dedup key per `opts`.
pub(crate) fn normalize_path_key_with<S: AsRef<str>>(path: S, opts: PathKeyOpts) -> String {
    let mut s = path.as_ref().to_string();
    if opts.slash_to_backslash {
        s = s.replace('/', "\\");
    }

    // Prefix stripping happens before case folding; the branches are
    // mutually exclusive (first match wins), matching the historic
    // `strip_prefix(..).or_else(..)` chains. The `unc` literal is matched
    // ASCII-case-insensitively so the result equals the historic
    // fold-first order (site 5).
    const VERBATIM_UNC: &[u8] = b"\\\\?\\unc\\";
    let unc_rewritten = opts.rewrite_verbatim_unc && {
        let bytes = s.as_bytes();
        bytes.len() >= VERBATIM_UNC.len()
            && bytes[..VERBATIM_UNC.len()].eq_ignore_ascii_case(VERBATIM_UNC)
    };
    // Both strippable prefixes are 4 bytes long (`\\?\` and `\\.\`).
    let stripped_prefix = if unc_rewritten {
        s = format!(r"\\{}", &s[VERBATIM_UNC.len()..]);
        None
    } else if opts.strip_verbatim && s.starts_with(r"\\?\") {
        Some(r"\\?\")
    } else if opts.strip_device_namespace && s.starts_with(r"\\.\") {
        Some(r"\\.\")
    } else {
        None
    };
    if let Some(prefix) = stripped_prefix {
        s = s[prefix.len()..].to_string();
    }

    match opts.fold {
        PathKeyFold::Ascii => s = s.to_ascii_lowercase(),
        PathKeyFold::Unicode => s = s.to_lowercase(),
    }

    // The len>3 gate is evaluated AFTER folding (site 4's historic gate ran
    // before its Unicode lowercase). They differ only for degenerate
    // non-ASCII inputs sitting exactly on the 3-byte boundary and ending in
    // `\`, which real paths cannot reach.
    if s.len() > 3 {
        match opts.trim {
            PathKeyTrim::Backslash => s.trim_end_matches('\\').to_string(),
            PathKeyTrim::BackslashAndSlash => s.trim_end_matches(['\\', '/']).to_string(),
        }
    } else {
        s
    }
}

/// Shared body of the historic `append_unique_items` (worker) and
/// `append_unique_results` (UI event handler): append `extra` items to
/// `target`, skipping any whose `full_path` key is already present.
/// `max_limit` caps the target length (`Some` = worker site, `None` =
/// event-handler site); the key function selects the site's normalization.
pub(crate) fn append_unique_by(
    target: &mut Vec<SearchResultItem>,
    extra: Vec<SearchResultItem>,
    max_limit: Option<usize>,
    key: impl Fn(&str) -> String,
) {
    if extra.is_empty() {
        return;
    }
    if max_limit.is_some_and(|max_limit| target.len() >= max_limit) {
        return;
    }

    let mut seen_paths =
        std::collections::HashSet::with_capacity((target.len() + extra.len()).min(2048));
    for item in target.iter() {
        seen_paths.insert(key(&item.full_path));
    }

    for item in extra {
        if max_limit.is_some_and(|max_limit| target.len() >= max_limit) {
            break;
        }

        let key = key(&item.full_path);
        if seen_paths.insert(key) {
            target.push(item);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Option sets (one per historic site) × 10 inputs: the new shared
    /// implementation must reproduce every historic function's output
    /// exactly. The expected values were produced by the original
    /// implementations before this module existed; the last three inputs
    /// cover site 5's UNC-rewrite and dual-trim semantics.
    #[test]
    fn normalize_matches_every_historic_site() {
        use presets::*;

        #[rustfmt::skip]
        let cases: [(PathKeyOpts, [&str; 10]); 5] = [
            // Sites 1+2 (ASCII, strip \\?\, trim \):
            (
                ASCII_BACKSLASH_TRIM,
                [
                    r"c:\dir\file.txt",          // \\?\C:\Dir\File.txt
                    r"\\.\c:\dir\file.txt",     // \\.\C:\Dir\File.txt (kept)
                    r"c:/dir/file.txt",         // C:/Dir/File.txt (slashes kept)
                    r"c:\dir\Файл.txt",         // C:\DIR\Файл.TXT (ascii fold)
                    r"c:\",                     // C:\
                    r"c:\dir",                  // C:\Dir\ (trailing \ trimmed)
                    r"c:\",                     // \\?\C:\
                    r"unc\srv\share\f",         // \\?\UNC\srv\share\f
                    r"unc\srv\share\f",         // \\?\unc\srv\share\f\
                    r"d:/a/",                   // D:/a/ (slashes kept, \ trim only)
                ],
            ),
            // Site 3 (Unicode fold, otherwise site 1):
            (
                UNICODE_BACKSLASH_TRIM,
                [
                    r"c:\dir\file.txt",
                    r"\\.\c:\dir\file.txt",
                    r"c:/dir/file.txt",
                    r"c:\dir\файл.txt", // C:\DIR\Файл.TXT → Unicode fold
                    r"c:\",
                    r"c:\dir",
                    r"c:\",
                    r"unc\srv\share\f",
                    r"unc\srv\share\f",
                    r"d:/a/",
                ],
            ),
            // Site 4 (Unicode, / → \, strip \\?\ and \\.\, trim \):
            (
                UNICODE_SLASH_AND_DEVICE,
                [
                    r"c:\dir\file.txt",
                    r"c:\dir\file.txt", // \\.\ stripped here
                    r"c:\dir\file.txt", // C:/ → C:\
                    r"c:\dir\файл.txt",
                    r"c:\",
                    r"c:\dir",
                    r"c:\",
                    r"unc\srv\share\f",
                    r"unc\srv\share\f",
                    r"d:\a",
                ],
            ),
            // Site 5 (ASCII, \\?\unc\ → \\, strip \\?\, trim \ and /):
            (
                ASCII_UNC_TRIM_BOTH,
                [
                    r"c:\dir\file.txt",
                    r"\\.\c:\dir\file.txt",
                    r"c:/dir/file.txt",
                    r"c:\dir\Файл.txt",
                    r"c:\",
                    r"c:\dir", // trailing \ and / both trimmed
                    r"c:\",
                    r"\\srv\share\f", // \\?\UNC\… rewritten, verbatim skipped
                    r"\\srv\share\f", // \\?\unc\…\ rewritten, trailing / trimmed
                    r"d:/a",          // trailing / trimmed
                ],
            ),
            // Site 2 shares site 1's exact options (`normalize_result_path`),
            // so the fifth row repeats that preset for the 5×10 matrix shape.
            (
                ASCII_BACKSLASH_TRIM,
                [
                    r"c:\dir\file.txt",
                    r"\\.\c:\dir\file.txt",
                    r"c:/dir/file.txt",
                    r"c:\dir\Файл.txt",
                    r"c:\",
                    r"c:\dir",
                    r"c:\",
                    r"unc\srv\share\f",
                    r"unc\srv\share\f",
                    r"d:/a/",
                ],
            ),
        ];
        let inputs = [
            r"\\?\C:\Dir\File.txt",
            r"\\.\C:\Dir\File.txt",
            r"C:/Dir/File.txt",
            r"C:\DIR\Файл.TXT",
            r"C:\",
            r"C:\Dir\",
            r"\\?\C:\",
            r"\\?\UNC\srv\share\f",
            r"\\?\unc\srv\share\f\",
            r"D:/a/",
        ];

        for (opts, expected) in cases {
            for (input, expected) in inputs.iter().zip(expected.iter()) {
                assert_eq!(
                    normalize_path_key_with(input, opts),
                    *expected,
                    "input {input} with opts {opts:?}"
                );
            }
        }
    }

    /// Live equivalence: the surviving site wrappers (site 1 in `scanner`,
    /// site 4 in `tagged_results_worker`) must stay byte-identical to the
    /// shared implementation.
    #[test]
    fn site_wrappers_stay_equivalent_to_shared_implementation() {
        use presets::*;
        let inputs = [
            r"\\?\C:\Dir\File.txt",
            r"\\.\C:\Dir\File.txt",
            r"C:/Dir/File.txt",
            r"C:\DIR\Файл.TXT",
            r"C:\",
            r"C:\Dir\",
            r"\\?\C:\",
        ];
        for input in inputs {
            let path = std::path::Path::new(input);
            assert_eq!(
                crate::infrastructure::user_session_search::scanner::normalize_path_key(path),
                normalize_path_key_with(input, ASCII_BACKSLASH_TRIM),
                "scanner wrapper diverged for {input}"
            );
            assert_eq!(
                crate::workers::tagged_results_worker::normalize_search_path_key(input),
                normalize_path_key_with(input, UNICODE_SLASH_AND_DEVICE),
                "tagged-results wrapper diverged for {input}"
            );
        }
    }

    /// Degenerate prefix-stacking inputs must keep the historic mutually
    /// exclusive branch semantics (expected values from the old
    /// implementations).
    #[test]
    fn stacked_prefixes_stay_mutually_exclusive() {
        use presets::*;
        // Site 5: the UNC rewrite wins; the verbatim strip is skipped.
        assert_eq!(
            normalize_path_key_with(r"\\?\unc\?\x", ASCII_UNC_TRIM_BOTH),
            r"\\?\x"
        );
        // Site 4: verbatim strip wins; the device-namespace strip is
        // skipped (historic or_else chain only ever stripped the FIRST
        // matching prefix), so `\.\C:\x` stays with its single leading
        // backslash after folding.
        assert_eq!(
            normalize_path_key_with(r"\\?\\.\C:\x", UNICODE_SLASH_AND_DEVICE),
            r"\.\c:\x"
        );
    }

    /// The shared append helper preserves both historic cap behaviors.
    #[test]
    fn append_unique_by_caps_and_dedups() {
        use mtt_search_protocol::SearchResultItem;

        fn item(path: &str) -> SearchResultItem {
            SearchResultItem {
                name: "n".to_string(),
                full_path: path.to_string(),
                is_dir: false,
                size: 0,
            }
        }

        let mut target = vec![item(r"C:\a"), item(r"C:\b")];
        let extra = vec![item(r"C:\B"), item(r"C:\c"), item(r"C:\d")];
        let ascii = presets::ASCII_BACKSLASH_TRIM;
        append_unique_by(&mut target, extra, Some(3), |p| {
            normalize_path_key_with(p, ascii)
        });
        // C:\B deduped against C:\b; cap of 3 keeps C:\d out.
        assert_eq!(target.len(), 3);
        assert_eq!(target[2].full_path, r"C:\c");

        let mut target = vec![item(r"C:\a")];
        append_unique_by(&mut target, Vec::new(), None, |p| {
            normalize_path_key_with(p, ascii)
        });
        assert_eq!(target.len(), 1);
    }
}
