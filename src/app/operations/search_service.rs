//! Elevated search-service install entry (refactor group G4, item S4/X2):
//! the non-UI logic (repeat-click guard, debug-build guard, worker thread)
//! moved here out of `ui::app::notifications`, which keeps only the UI glue.

use crate::app::ImageViewerApp;
use std::path::Path;

/// Dev-machine guard as a pure predicate: installing a debug build picked
/// straight from a cargo `target\debug` directory would overwrite the
/// release service. The error text is the exact localized toast message.
pub(crate) fn installation_allowed_for_build(service_exe: &Path) -> Result<(), String> {
    if crate::infrastructure::windows::search_service_install::is_debug_service_exe(service_exe) {
        return Err(rust_i18n::t!("notifications.search_service_debug_blocked").to_string());
    }
    Ok(())
}

/// Launches the elevated search-service install on a worker thread so the UI
/// keeps repainting while the UAC prompt and the install run. Shared by the
/// warning-toast button and the settings-page entry.
pub(crate) fn start_search_service_install(app: &mut ImageViewerApp) {
    if app.global_search.service_install_in_flight {
        return;
    }
    let Some(service_exe) =
        crate::infrastructure::windows::search_service_install::service_exe_path()
    else {
        app.notifications
            .error(rust_i18n::t!("notifications.search_service_install_failed").to_string());
        return;
    };
    // Never install a debug build: it would overwrite the release service
    // registered in place and later upgrades/reinstalls would fight over
    // versions.
    if let Err(message) = installation_allowed_for_build(&service_exe) {
        app.notifications.error(message);
        return;
    }
    let (tx, rx) = std::sync::mpsc::channel();
    app.global_search.service_install_in_flight = true;
    app.global_search.service_install_rx = Some(rx);
    std::thread::spawn(move || {
        let result =
            crate::infrastructure::windows::search_service_install::install_search_service_blocking(
                &service_exe,
            );
        let _ = tx.send(result);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_build_paths_are_blocked_with_the_exact_toast_message() {
        let error = installation_allowed_for_build(Path::new(
            r"D:\OpenSource\MTT-File-Manager-RUST\target\debug\mtt-search-service.exe",
        ))
        .expect_err("debug build must be blocked");
        assert_eq!(
            error,
            rust_i18n::t!("notifications.search_service_debug_blocked").to_string()
        );
    }

    #[test]
    fn release_paths_are_allowed() {
        assert!(
            installation_allowed_for_build(Path::new(r"D:\Tools\MTT\mtt-search-service.exe"))
                .is_ok()
        );
        assert!(
            installation_allowed_for_build(Path::new(
                r"C:\Program Files\MTT File Manager\mtt-search-service.exe"
            ))
            .is_ok()
        );
    }
}
