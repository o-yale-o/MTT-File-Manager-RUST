//! Single, crate-wide classifier for search-service IPC / named-pipe error
//! texts (refactor group G1, item P1).
//!
//! Historically four call sites each kept their own `contains`-substring
//! list (see `global_search.rs`, `global_search_worker.rs`,
//! `global_search_events.rs`, `filesystem_workers.rs`). This module is the
//! only implementation: [`classify`] maps a message onto
//! [`ErrorKinds`] bit flags (matching **every** pattern, not the first one,
//! so each site's set semantics are preserved exactly), and the predicate
//! functions below reproduce each site's original set.
//!
//! The seven transport patterns are texts produced by this app's pipe client
//! (or OS error texts passed through verbatim); the business patterns are
//! texts the search service sends as `SearchResponse::Error`, kept in sync
//! with the protocol constants.

use mtt_search_protocol::error_codes::{
    INDEX_REFRESH_PENDING as WIRE_REFRESH, INVALID_PATH as WIRE_INVALID_PATH,
    LIVE_PATH_VALIDATION_FAILED as WIRE_LIVE_PATH, PATH_NOT_FOUND_IN_INDEX as WIRE_PATH_NOT_FOUND,
    SERVER_BUSY as WIRE_BUSY, SIZES_NOT_LOADED as WIRE_SIZES,
    VOLUME_NOT_INDEXED as WIRE_NOT_INDEXED, VOLUME_NOT_READY as WIRE_NOT_READY,
};

/// Bit set of error patterns recognized in a single message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ErrorKinds(u32);

impl ErrorKinds {
    pub(crate) const fn union(self, other: ErrorKinds) -> ErrorKinds {
        ErrorKinds(self.0 | other.0)
    }

    pub(crate) const fn intersects(self, kinds: ErrorKinds) -> bool {
        self.0 & kinds.0 != 0
    }
}

// Individual patterns. Order is internal to this module.
const PIPE_BUSY: ErrorKinds = ErrorKinds(1 << 0);
const NO_PROCESS: ErrorKinds = ErrorKinds(1 << 1);
const PIPE_CLOSED_READ: ErrorKinds = ErrorKinds(1 << 2);
const PEEK_FAILED: ErrorKinds = ErrorKinds(1 << 3);
const SERVICE_TIMEOUT: ErrorKinds = ErrorKinds(1 << 4);
const READFILE_FAILED: ErrorKinds = ErrorKinds(1 << 5);
const WRITEFILE_FAILED: ErrorKinds = ErrorKinds(1 << 6);
const SERVICE_UNAVAILABLE: ErrorKinds = ErrorKinds(1 << 7);
const TIMEOUT_BROAD: ErrorKinds = ErrorKinds(1 << 8);
const SERVER_BUSY: ErrorKinds = ErrorKinds(1 << 9);
const SIZES_NOT_LOADED: ErrorKinds = ErrorKinds(1 << 10);
const VOLUME_NOT_READY: ErrorKinds = ErrorKinds(1 << 11);
const VOLUME_NOT_INDEXED: ErrorKinds = ErrorKinds(1 << 12);
const INDEX_REFRESH_PENDING: ErrorKinds = ErrorKinds(1 << 13);
const LIVE_PATH_VALIDATION_FAILED: ErrorKinds = ErrorKinds(1 << 14);
const PATH_NOT_FOUND_IN_INDEX: ErrorKinds = ErrorKinds(1 << 15);
const INVALID_PATH: ErrorKinds = ErrorKinds(1 << 16);

/// The seven client-side transport texts shared by every historic site:
/// `All pipe instances are busy` (OS text), `no process is on the other end
/// of the pipe` (OS text), `pipe closed during read`, `PeekNamedPipe failed`,
/// `Search service timeout waiting response`, `ReadFile failed`,
/// `WriteFile failed` (the last five produced by this client).
const TRANSPORT: ErrorKinds = PIPE_BUSY
    .union(NO_PROCESS)
    .union(PIPE_CLOSED_READ)
    .union(PEEK_FAILED)
    .union(SERVICE_TIMEOUT)
    .union(READFILE_FAILED)
    .union(WRITEFILE_FAILED);

/// The five service-side folder-size texts site D retries on
/// (`filesystem_workers.rs`).
const FOLDER_SIZE_RETRYABLE: ErrorKinds = SIZES_NOT_LOADED
    .union(VOLUME_NOT_READY)
    .union(VOLUME_NOT_INDEXED)
    .union(INDEX_REFRESH_PENDING)
    .union(LIVE_PATH_VALIDATION_FAILED);

/// Recognize every known pattern in `message`. Matching is
/// case-insensitive (ASCII) and additive: a message can carry several kinds.
pub(crate) fn classify(message: &str) -> ErrorKinds {
    let m = message.to_ascii_lowercase();
    // Protocol texts arrive in title case; lowercase them once for matching.
    let busy = WIRE_BUSY.to_ascii_lowercase();
    let sizes = WIRE_SIZES.to_ascii_lowercase();
    let not_ready = WIRE_NOT_READY.to_ascii_lowercase();
    let not_indexed = WIRE_NOT_INDEXED.to_ascii_lowercase();
    let refresh = WIRE_REFRESH.to_ascii_lowercase();
    let live_path = WIRE_LIVE_PATH.to_ascii_lowercase();
    let path_not_found = WIRE_PATH_NOT_FOUND.to_ascii_lowercase();
    let invalid_path = WIRE_INVALID_PATH.to_ascii_lowercase();

    let mut kinds = ErrorKinds(0);
    let mut mark = |pattern: &str, bit: ErrorKinds| {
        if m.contains(pattern) {
            kinds = kinds.union(bit);
        }
    };
    mark("all pipe instances are busy", PIPE_BUSY);
    mark("no process is on the other end of the pipe", NO_PROCESS);
    mark("pipe closed during read", PIPE_CLOSED_READ);
    mark("peeknamedpipe failed", PEEK_FAILED);
    mark("search service timeout", SERVICE_TIMEOUT);
    mark("readfile failed", READFILE_FAILED);
    mark("writefile failed", WRITEFILE_FAILED);
    mark("search service not available", SERVICE_UNAVAILABLE);
    mark("timeout", TIMEOUT_BROAD);
    mark(&busy, SERVER_BUSY);
    mark(&sizes, SIZES_NOT_LOADED);
    mark(&not_ready, VOLUME_NOT_READY);
    mark(&not_indexed, VOLUME_NOT_INDEXED);
    mark(&refresh, INDEX_REFRESH_PENDING);
    mark(&live_path, LIVE_PATH_VALIDATION_FAILED);
    mark(&path_not_found, PATH_NOT_FOUND_IN_INDEX);
    mark(&invalid_path, INVALID_PATH);
    kinds
}

/// Historic site A (`global_search.rs`) and site B
/// (`global_search_worker.rs`): transient pipe/IPC failures worth retrying.
/// Approved behavior change: `Server busy, try again later` now counts as
/// transient (it was previously only produced server-side and matched by
/// none of the four sites).
pub(crate) fn is_transient_pipe_error(kinds: ErrorKinds) -> bool {
    kinds.intersects(TRANSPORT.union(SERVER_BUSY))
}

/// Historic site C (`global_search_events.rs`): everything that means the
/// connection/service is gone or stalled, including the broad `timeout`
/// match the site historically used.
pub(crate) fn is_connectivity_error(kinds: ErrorKinds) -> bool {
    kinds.intersects(
        TRANSPORT
            .union(SERVER_BUSY)
            .union(SERVICE_UNAVAILABLE)
            .union(TIMEOUT_BROAD),
    )
}

/// Historic site D (`filesystem_workers.rs`): folder-size failures that a
/// short retry can plausibly fix.
pub(crate) fn is_retryable_folder_size_service_error(kinds: ErrorKinds) -> bool {
    kinds.intersects(TRANSPORT.union(SERVER_BUSY).union(FOLDER_SIZE_RETRYABLE))
}

/// Historic site E (`filesystem_workers.rs`, cloud-sync folder-size lookup):
/// the service could not resolve the requested path.
pub(crate) fn is_path_invalid(kinds: ErrorKinds) -> bool {
    kinds.intersects(PATH_NOT_FOUND_IN_INDEX.union(INVALID_PATH))
}

/// The `ping` fast-path check in `global_search.rs`: the OS pipe-busy text
/// (historically a case-sensitive match; OS text starts uppercase and still
/// matches after ASCII lowercasing).
pub(crate) fn is_pipe_busy(kinds: ErrorKinds) -> bool {
    kinds.intersects(PIPE_BUSY)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds_of(message: &str) -> ErrorKinds {
        classify(message)
    }

    /// Truth table: message x {transient, connectivity, retryable-folder-size,
    /// pipe-busy, path-invalid}. `transient` column documents the approved
    /// behavior change for `Server busy, try again later` (true here, false
    /// in the historic set); all other columns reproduce the historic sets
    /// exactly.
    #[test]
    fn predicate_truth_table_matches_historic_sets() {
        #[rustfmt::skip]
        let cases: [(&str, [bool; 5]); 23] = [
            // (message, [transient, connectivity, retryable_folder_size, pipe_busy, path_invalid])
            ("All pipe instances are busy", [true, true, true, true, false]),
            ("all pipe instances are busy", [true, true, true, true, false]),
            ("ALL PIPE INSTANCES ARE BUSY", [true, true, true, true, false]),
            ("no process is on the other end of the pipe", [true, true, true, false, false]),
            ("Pipe closed during read", [true, true, true, false, false]),
            ("PeekNamedPipe failed: {}", [true, true, true, false, false]),
            ("Search service timeout waiting response (5000ms)", [true, true, true, false, false]),
            ("Search service timeout: request dropped", [true, true, true, false, false]),
            ("Request timeout after 3s", [false, true, false, false, false]),
            ("ReadFile failed: {}", [true, true, true, false, false]),
            ("WriteFile failed: {}", [true, true, true, false, false]),
            ("Search service not available", [false, true, false, false, false]),
            // Broad "timeout" matching is substring-based: "timed out"
            // (with a space) does NOT hit it, same as the historic sites.
            ("Request timed out after 3s", [false, false, false, false, false]),
            // Approved behavior change: previously false in all four sets.
            ("Server busy, try again later", [true, true, true, false, false]),
            ("Sizes not loaded", [false, false, true, false, false]),
            ("Volume not ready", [false, false, true, false, false]),
            ("Volume not indexed", [false, false, true, false, false]),
            ("Index refresh pending", [false, false, true, false, false]),
            ("Live path validation failed", [false, false, true, false, false]),
            ("Path not found in index", [false, false, false, false, true]),
            ("Invalid path", [false, false, false, false, true]),
            // Substring semantics preserved: "...indexx" contains the
            // historic pattern text, so site E still matches it.
            ("Path not found in indexx", [false, false, false, false, true]),
            ("Path resolution failed", [false, false, false, false, false]),
        ];
        for (message, expected) in cases {
            let k = kinds_of(message);
            let actual = [
                is_transient_pipe_error(k),
                is_connectivity_error(k),
                is_retryable_folder_size_service_error(k),
                is_pipe_busy(k),
                is_path_invalid(k),
            ];
            assert_eq!(actual, expected, "message: {message}");
        }
    }

    #[test]
    fn legacy_transient_set_only_needed_pipe_busy_helper_for_ping() {
        // ping's fast path only accepted the OS pipe-busy text.
        assert!(is_pipe_busy(kinds_of("All pipe instances are busy")));
        assert!(!is_pipe_busy(kinds_of("ReadFile failed: {}",)));
    }

    #[test]
    fn stacked_messages_match_every_pattern() {
        let k = kinds_of("PeekNamedPipe failed: Search service timeout");
        assert!(is_transient_pipe_error(k));
        assert!(k.intersects(PEEK_FAILED) && k.intersects(SERVICE_TIMEOUT));
        // Broad timeout is implied by "timeout" text inside the message.
        assert!(k.intersects(TIMEOUT_BROAD));

        let k = kinds_of("WriteFile failed: Sizes not loaded");
        assert!(is_transient_pipe_error(k));
        assert!(is_retryable_folder_size_service_error(k));
        assert!(!is_pipe_busy(k));
    }

    #[test]
    fn unrelated_messages_match_nothing() {
        for message in [
            "Authorization failed",
            "Invalid request",
            "Invalid path",
            "",
        ] {
            let k = kinds_of(message);
            assert!(!is_transient_pipe_error(k), "{message}");
            assert!(!is_connectivity_error(k), "{message}");
            assert!(!is_retryable_folder_size_service_error(k), "{message}");
            assert!(!is_pipe_busy(k), "{message}");
        }
        // Sites E (`path not found in index` / `invalid path`) keep their own
        // kinds; only the four retried predicates are unified here.
        assert!(kinds_of("Invalid path").intersects(INVALID_PATH));
        assert!(kinds_of("Path not found in index").intersects(PATH_NOT_FOUND_IN_INDEX));
    }
}
