//! Canonical wire error texts sent as `SearchResponse::Error(String)` by the
//! search service, plus the internal sentinel errors the service compares
//! against itself.
//!
//! Centralising them here lets the app and the service match error messages
//! by constant instead of by scattered string literals. The literals are the
//! wire contract: do not change any value. Two of these texts already have
//! constants elsewhere in this crate and are re-exported, not redefined.

/// Sent when the IPC request fails `SearchRequest::validate()` before any
/// handler logic runs.
///
/// Production points: `crates/mtt-search-service/src/ipc_server/handler.rs:289` and `handler.rs:296`.
pub const INVALID_REQUEST: &str = "Invalid request";

/// Sent when a pipe client fails authorization (name-check / identity /
/// access-scope rejections).
///
/// Production points: `crates/mtt-search-service/src/ipc_server/handler.rs:458,481,843`,
/// `crates/mtt-search-service/src/ipc_server/client_access.rs:38,86`, `crates/mtt-search-service/src/ipc_server/mod.rs:137`,
/// `crates/mtt-search-service/src/ipc_server/folder_size_scope.rs:26`.
pub const AUTHORIZATION_FAILED: &str = "Authorization failed";

/// Sent when the requested path cannot be resolved to a usable form.
///
/// Production point: `crates/mtt-search-service/src/ipc_server/handler.rs:538`.
pub const INVALID_PATH: &str = "Invalid path";

/// Sent when the volume holding the requested path has no index.
///
/// Production points: `crates/mtt-search-service/src/ipc_server/handler.rs:567` and `handler.rs:812`.
pub const VOLUME_NOT_INDEXED: &str = "Volume not indexed";

/// Sent when the volume exists but its index is not serving yet.
///
/// Production points: `crates/mtt-search-service/src/ipc_server/handler.rs:64,583,666`,
/// `crates/mtt-search-service/src/disk_analysis.rs:126`, `crates/mtt-search-service/src/access_scope/mod.rs:207`.
pub const VOLUME_NOT_READY: &str = "Volume not ready";

/// Sent when folder sizes are not loaded into memory yet.
///
/// Production points: `crates/mtt-search-service/src/ipc_server/handler.rs:67,594,668`,
/// `crates/mtt-search-service/src/disk_analysis.rs:129`.
pub const SIZES_NOT_LOADED: &str = "Sizes not loaded";

/// Sent when the in-memory index is being refreshed and a consistent
/// snapshot is temporarily unavailable.
///
/// Production points: `crates/mtt-search-service/src/ipc_server/handler.rs:606`,
/// `crates/mtt-search-service/src/ipc_server/folder_size_snapshot.rs:16`.
pub const INDEX_REFRESH_PENDING: &str = "Index refresh pending";

/// Sent when a drive health query fails internally (busy sentinel or
/// timeout, see the sentinels below).
///
/// Production point: `crates/mtt-search-service/src/ipc_server/handler.rs:785`.
pub const DRIVE_HEALTH_UNAVAILABLE: &str = "Drive health unavailable";

/// Sent when the pipe server is at its concurrency limit and rejects the
/// request (rate limiting).
///
/// Production points: `crates/mtt-search-service/src/ipc_server/mod.rs:153` and `mod.rs:175`.
pub const SERVER_BUSY: &str = "Server busy, try again later";

/// Sent when the requested volume is being removed from the service.
///
/// Production point: `crates/mtt-search-service/src/ipc_server/volume_access.rs:18`.
pub const VOLUME_REMOVAL_IN_PROGRESS: &str = "Volume removal in progress";

/// Sent by the live-directory guard when the client lacks access to the
/// directory (transparently forwarded by `handler.rs:751`).
///
/// Production point: `crates/mtt-search-service/src/ipc_server/live_directory.rs:200`.
pub const ACCESS_DENIED: &str = "Access denied";

/// Sent when a live directory's identity (FRN) changed and a refresh is
/// needed before the request can be answered.
///
/// Production point: `crates/mtt-search-service/src/ipc_server/live_directory.rs:224`.
pub const DIRECTORY_IDENTITY_CHANGED: &str = "Directory identity changed; index refresh pending";

/// Sent when live-path validation failed for a reason not covered by the
/// more specific codes below.
///
/// Production point: `crates/mtt-search-service/src/ipc_server/live_directory.rs:242`.
pub const LIVE_PATH_VALIDATION_FAILED: &str = "Live path validation failed";

/// Sent when the live path is not present in the index.
///
/// Production point: `crates/mtt-search-service/src/ipc_server/live_directory.rs:243`.
pub const PATH_NOT_FOUND_IN_INDEX: &str = "Path not found in index";

/// Sent when the path's final component cannot be extracted.
///
/// Production point: `crates/mtt-search-service/src/ipc_server/handler.rs:56`.
pub const PATH_HAS_NO_DIRECTORY_NAME: &str = "Path has no directory name";

/// Sent when the path's parent cannot be decoded as UTF-8.
///
/// Production point: `crates/mtt-search-service/src/ipc_server/handler.rs:60`.
pub const PATH_PARENT_NOT_VALID_UTF8: &str = "Path parent is not valid UTF-8";

/// Sent when the indexed record for the path is not a directory.
///
/// Production points: `crates/mtt-search-service/src/ipc_server/handler.rs:72` and `handler.rs:680`.
pub const PATH_RESOLVED_TO_NON_DIRECTORY: &str = "Path resolved to non-directory record";

/// Sent when the path's parent record is missing from the index.
///
/// Production point: `crates/mtt-search-service/src/ipc_server/handler.rs:79`.
pub const PATH_PARENT_NOT_FOUND_IN_INDEX: &str = "Path parent not found in index";

/// Sent when the name arena cannot allocate a new directory name entry.
///
/// Production point: `crates/mtt-search-service/src/ipc_server/handler.rs:81`.
pub const NAME_ARENA_FULL: &str = "Name arena full";

/// Internal sentinel: never sent to clients; the authorization layer maps it
/// to `AUTHORIZATION_FAILED` (`crates/mtt-search-service/src/ipc_authorization.rs:154`, compared at
/// `crates/mtt-search-service/src/ipc_server/handler.rs:452`).
pub const CLIENT_DISCONNECTED: &str = "Client disconnected";

/// Internal sentinel: never sent to clients; mapped to
/// `DRIVE_HEALTH_UNAVAILABLE` (`crates/mtt-search-service/src/drive_health/mod.rs:52`, compared at
/// `crates/mtt-search-service/src/ipc_server/handler.rs:780`).
pub const DRIVE_HEALTH_QUERY_ACTIVE: &str = "another drive health query is still active";

/// Internal sentinel: never sent to clients; mapped to
/// `DRIVE_HEALTH_UNAVAILABLE` (`crates/mtt-search-service/src/drive_health/mod.rs:95`, compared at
/// `crates/mtt-search-service/src/ipc_server/handler.rs:780-783`).
pub const DRIVE_HEALTH_QUERY_TIMED_OUT: &str = "drive health query timed out";

/// Sent when estimating the encoded disk-analysis payload overflows `usize`.
///
/// Production point: `crates/mtt-search-service/src/disk_analysis.rs:151`
/// (forwarded verbatim by `crates/mtt-search-service/src/ipc_server/handler.rs:862`).
pub const DISK_ANALYSIS_PAYLOAD_OVERFLOW: &str = "Disk analysis payload size overflow";

// Dynamic template sent when the estimated disk-analysis payload exceeds the
// byte cap; too large for a single constant (registered here so every wire
// error text has a documented home):
//   "Disk analysis payload too large (estimated {} bytes, max {})"
// Production point: `crates/mtt-search-service/src/disk_analysis.rs:153-156`
// (forwarded verbatim by `crates/mtt-search-service/src/ipc_server/handler.rs:862`).

// Existing wire texts that already have constants elsewhere in this crate;
// re-exported here so `error_codes` is the single lookup point. Do not
// redefine them.
pub use crate::disk_analysis::{DISK_ANALYSIS_BUSY_ERROR, DISK_ANALYSIS_REFRESHING_ERROR};
pub use crate::drive_health::DRIVE_HEALTH_RETRY_LATER_ERROR;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn constants_match_wire_literals_exactly() {
        assert_eq!(INVALID_REQUEST, "Invalid request");
        assert_eq!(AUTHORIZATION_FAILED, "Authorization failed");
        assert_eq!(INVALID_PATH, "Invalid path");
        assert_eq!(VOLUME_NOT_INDEXED, "Volume not indexed");
        assert_eq!(VOLUME_NOT_READY, "Volume not ready");
        assert_eq!(SIZES_NOT_LOADED, "Sizes not loaded");
        assert_eq!(INDEX_REFRESH_PENDING, "Index refresh pending");
        assert_eq!(DRIVE_HEALTH_UNAVAILABLE, "Drive health unavailable");
        assert_eq!(SERVER_BUSY, "Server busy, try again later");
        assert_eq!(VOLUME_REMOVAL_IN_PROGRESS, "Volume removal in progress");
        assert_eq!(ACCESS_DENIED, "Access denied");
        assert_eq!(
            DIRECTORY_IDENTITY_CHANGED,
            "Directory identity changed; index refresh pending"
        );
        assert_eq!(LIVE_PATH_VALIDATION_FAILED, "Live path validation failed");
        assert_eq!(PATH_NOT_FOUND_IN_INDEX, "Path not found in index");
        assert_eq!(PATH_HAS_NO_DIRECTORY_NAME, "Path has no directory name");
        assert_eq!(PATH_PARENT_NOT_VALID_UTF8, "Path parent is not valid UTF-8");
        assert_eq!(
            PATH_RESOLVED_TO_NON_DIRECTORY,
            "Path resolved to non-directory record"
        );
        assert_eq!(
            PATH_PARENT_NOT_FOUND_IN_INDEX,
            "Path parent not found in index"
        );
        assert_eq!(NAME_ARENA_FULL, "Name arena full");
        assert_eq!(CLIENT_DISCONNECTED, "Client disconnected");
        assert_eq!(
            DRIVE_HEALTH_QUERY_ACTIVE,
            "another drive health query is still active"
        );
        assert_eq!(DRIVE_HEALTH_QUERY_TIMED_OUT, "drive health query timed out");
        assert_eq!(
            DRIVE_HEALTH_RETRY_LATER_ERROR,
            "Drive health temporarily busy"
        );
        assert_eq!(
            DISK_ANALYSIS_BUSY_ERROR,
            "Another disk analysis is already in progress"
        );
        assert_eq!(
            DISK_ANALYSIS_REFRESHING_ERROR,
            "File sizes are being refreshed; try again later"
        );
        assert_eq!(
            DISK_ANALYSIS_PAYLOAD_OVERFLOW,
            "Disk analysis payload size overflow"
        );
    }
}
