//! String constants and predicate helpers for [`VolumeStatus`], mirroring
//! what the search service actually produces on the wire. Additive only:
//! the struct definition and its binary layout live in `lib.rs` untouched.

use super::VolumeStatus;

/// Volume index is actively being built or refreshed.
pub const STATE_SCANNING: &str = "scanning";
/// Volume index is loaded and serving queries.
pub const STATE_READY: &str = "ready";
/// Volume indexing failed; the volume is not served.
pub const STATE_ERROR: &str = "error";
/// The service has no index for this volume yet.
///
/// Production points: `crates/mtt-search-service/src/ipc_server/handler.rs:930` and `handler.rs:946`.
pub const STATE_NOT_STARTED: &str = "not_started";
/// The volume row is reported to a client that lacks access to it; all
/// identifying fields are withheld.
///
/// Production points: `crates/mtt-search-service/src/ipc_server/handler.rs:891,893,907,909`.
pub const STATE_REDACTED: &str = "redacted";

/// Initial phase right after a volume starts indexing.
///
/// Production point: `crates/mtt-search-service/src/indexing_progress.rs:17`.
pub const PHASE_STARTING: &str = "starting";
/// Loading the persisted SQLite cache back into memory.
///
/// Production points: `crates/mtt-search-service/src/volume_indexers/usn.rs:176,189`.
pub const PHASE_LOADING_CACHE: &str = "loading_cache";
/// Replaying the USN journal to catch the in-memory index up to now.
///
/// Production points: `crates/mtt-search-service/src/volume_indexers/usn.rs:250,306`.
pub const PHASE_CATCHING_UP: &str = "catching_up";
/// Full MFT scan building the index from scratch.
///
/// Production points: `crates/mtt-search-service/src/volume_indexers/usn/full_scan.rs:23,37,48,62`.
pub const PHASE_SCANNING_MFT: &str = "scanning_mft";
/// Persisting the freshly built index to the SQLite cache.
///
/// Production points: `crates/mtt-search-service/src/volume_indexers/usn/full_scan.rs:171,180`.
pub const PHASE_PERSISTING_SQLITE: &str = "persisting_sqlite";
/// Loading file sizes into memory in the background.
///
/// Production point: `crates/mtt-search-service/src/volume_indexers/usn/size_refresh.rs:72`.
pub const PHASE_LOADING_SIZES: &str = "loading_sizes";
/// Full directory walk of a non-USN volume (no USN journal available).
///
/// Production point: `crates/mtt-search-service/src/volume_indexers/non_usn.rs:168`.
pub const PHASE_FILESYSTEM_SCAN: &str = "filesystem_scan";
/// Incremental directory walk refreshing an existing non-USN index.
///
/// Production point: `crates/mtt-search-service/src/volume_indexers/non_usn.rs:166`.
pub const PHASE_FILESYSTEM_REFRESH: &str = "filesystem_refresh";

/// Transient phase right after a failed USN journal query, immediately
/// replaced when the filesystem fallback takes over. Never observable in a
/// steady state.
///
/// Production point: `crates/mtt-search-service/src/volume_indexers/usn.rs:68`.
pub const PHASE_QUERY_JOURNAL: &str = "query_journal";

impl VolumeStatus {
    /// The volume's index is actively being built or refreshed
    /// (`state == "scanning"`).
    pub fn is_scanning(&self) -> bool {
        self.state == STATE_SCANNING
    }

    /// The volume's index is loaded and serving queries
    /// (`state == "ready"`).
    pub fn is_ready(&self) -> bool {
        self.state == STATE_READY
    }

    /// A full scan is in progress: USN volumes walking the MFT, or non-USN
    /// volumes doing a full filesystem walk. Matches the predicate the app
    /// already uses for its indexing notice
    /// (`src/app/folder_size_notice.rs:84-87`,
    /// `src/app/initial_indexing_notice.rs:74-77`).
    pub fn is_full_scan(&self) -> bool {
        self.is_scanning()
            && matches!(
                self.phase.as_str(),
                PHASE_SCANNING_MFT | PHASE_FILESYSTEM_SCAN
            )
    }

    /// Folder sizes are not served yet because the index is still preparing:
    /// the index is starting/loading cache/catching up/loading sizes, sizes
    /// are loading in the background, or client folder access is still being
    /// computed. Deliberately excludes non-USN filesystem walks, whose folder
    /// sizes are computed app-side. Semantics mirror the app-side
    /// `is_preparing` in `src/app/folder_size_notice.rs:92-99`.
    pub fn is_preparing_folder_sizes(&self) -> bool {
        let index_starting = self.is_scanning()
            && matches!(
                self.phase.as_str(),
                PHASE_STARTING | PHASE_LOADING_CACHE | PHASE_CATCHING_UP | PHASE_LOADING_SIZES
            );
        index_starting || self.sizes_loading || self.access_scope_progress.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn volume(state: &str, phase: &str) -> VolumeStatus {
        VolumeStatus {
            drive_letter: 'C',
            state: state.to_string(),
            files_indexed: 10,
            phase: phase.to_string(),
            phase_progress: None,
            phase_total: None,
            sizes_loading: false,
            access_scope_progress: None,
        }
    }

    fn flags(v: &VolumeStatus) -> [bool; 4] {
        [
            v.is_scanning(),
            v.is_ready(),
            v.is_full_scan(),
            v.is_preparing_folder_sizes(),
        ]
    }

    #[test]
    fn constants_match_service_vocabulary() {
        assert_eq!(STATE_SCANNING, "scanning");
        assert_eq!(STATE_READY, "ready");
        assert_eq!(STATE_ERROR, "error");
        assert_eq!(STATE_NOT_STARTED, "not_started");
        assert_eq!(STATE_REDACTED, "redacted");
        assert_eq!(PHASE_STARTING, "starting");
        assert_eq!(PHASE_LOADING_CACHE, "loading_cache");
        assert_eq!(PHASE_CATCHING_UP, "catching_up");
        assert_eq!(PHASE_SCANNING_MFT, "scanning_mft");
        assert_eq!(PHASE_PERSISTING_SQLITE, "persisting_sqlite");
        assert_eq!(PHASE_LOADING_SIZES, "loading_sizes");
        assert_eq!(PHASE_FILESYSTEM_SCAN, "filesystem_scan");
        assert_eq!(PHASE_FILESYSTEM_REFRESH, "filesystem_refresh");
        // Transient value (see constant docs); never a steady state.
        assert_eq!(PHASE_QUERY_JOURNAL, "query_journal");
    }

    /// change-detector, not cross-check: these literals pin the exact wire
    /// vocabulary; the authoritative source of truth is the service code
    /// cited in each constant's docs.
    /// Every state x phase combination, with the exact predicate table the
    /// consumer semantics require ([is_scanning, is_ready, is_full_scan,
    /// is_preparing_folder_sizes]).
    #[test]
    fn predicate_table_covers_all_state_phase_combinations() {
        let states = [
            STATE_SCANNING,
            STATE_READY,
            STATE_ERROR,
            STATE_NOT_STARTED,
            STATE_REDACTED,
        ];
        let phases = [
            PHASE_STARTING,
            PHASE_LOADING_CACHE,
            PHASE_CATCHING_UP,
            PHASE_SCANNING_MFT,
            PHASE_PERSISTING_SQLITE,
            PHASE_LOADING_SIZES,
            PHASE_FILESYSTEM_SCAN,
            PHASE_FILESYSTEM_REFRESH,
        ];

        // (state, phase) -> [is_scanning, is_ready, is_full_scan, is_preparing]
        let expected = |state: &str, phase: &str| -> [bool; 4] {
            let scanning = state == STATE_SCANNING;
            let full = scanning && matches!(phase, PHASE_SCANNING_MFT | PHASE_FILESYSTEM_SCAN);
            let preparing = scanning
                && matches!(
                    phase,
                    PHASE_STARTING | PHASE_LOADING_CACHE | PHASE_CATCHING_UP | PHASE_LOADING_SIZES
                );
            [scanning, state == STATE_READY, full, preparing]
        };

        for state in states {
            for phase in phases {
                let v = volume(state, phase);
                assert_eq!(flags(&v), expected(state, phase), "{state}/{phase}");
            }
            // Phases the service reports outside the canonical phase set.
            for phase in ["", "ready", "redacted"] {
                let v = volume(state, phase);
                assert_eq!(flags(&v), expected(state, phase), "{state}/{phase}");
            }
        }
    }

    #[test]
    fn preparing_includes_sizes_loading_and_access_scope() {
        // sizes_loading flips the predicate even in an unrelated phase.
        let mut v = volume(STATE_READY, "ready");
        assert!(!v.is_preparing_folder_sizes());
        v.sizes_loading = true;
        assert!(v.is_preparing_folder_sizes());

        // Pending folder-access preparation alone counts as preparing.
        let mut v = volume(STATE_READY, "ready");
        v.access_scope_progress = Some((1, 4));
        assert!(v.is_preparing_folder_sizes());

        // Non-USN filesystem walks are excluded from preparing.
        let v = volume(STATE_SCANNING, PHASE_FILESYSTEM_SCAN);
        assert!(v.is_full_scan());
        assert!(!v.is_preparing_folder_sizes());
    }
}
