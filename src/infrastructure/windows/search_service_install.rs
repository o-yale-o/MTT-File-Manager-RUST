//! On-demand elevated install of the MTT search service (portable mode).
//!
//! Portable users copy `mtt-file-manager.exe` + `mtt-search-service.exe`
//! onto any machine. Installing a Windows service always requires one UAC
//! elevation; the service `install` command additionally refuses insecure
//! install paths (build folders, user profiles), so the elevated step
//! registers the portable folder's service executable **in place** with the
//! SCM (auto-start, LocalSystem) — no Program Files copy is involved.
//!
//! Blocking: call only from a worker thread. UAC may take arbitrarily long.

// Service identity comes from the protocol crate (single source of truth).
use mtt_search_protocol::{SERVICE_EXE_NAME, SERVICE_NAME};
use std::path::{Path, PathBuf};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{ERROR_CANCELLED, WAIT_OBJECT_0};
use windows::Win32::System::Threading::{
    GetExitCodeProcess, WaitForSingleObject, INFINITE,
};
use windows::Win32::UI::Shell::{
    ShellExecuteExW, SEE_MASK_FLAG_NO_UI, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW,
};
use windows::Win32::UI::WindowsAndMessaging::SW_HIDE;

/// The service executable shipped next to the file manager executable.
pub fn service_exe_path() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    let path = dir.join(SERVICE_EXE_NAME);
    path.is_file().then_some(path)
}

/// Dev-machine guard: the exe is a debug build picked straight from a cargo
/// `target\debug` directory. Installing it would overwrite a release service.
/// Portable copies on other machines never live under `target\`.
///
/// R19: `Install-mtt-search-service.ps1` repeats this check
/// (the `Contains('\target\debug\')` guard block, ≈ :127-132 of the script).
pub fn is_debug_service_exe(path: &Path) -> bool {
    let lowered = path.to_string_lossy().replace('/', "\\").to_lowercase();
    lowered.contains("\\target\\debug\\")
}

/// Elevates via UAC and registers the service **in place**: the portable
/// layout is "app exe + service exe (+ dlls) in one folder, copied to any
/// directory on any machine", and the SCM entry points at exactly that
/// folder's service executable. Windows services always store absolute
/// paths, so "portable" is achieved by anchoring the path at the app's own
/// directory, resolved at runtime — not by a relative path. Sibling
/// placement also satisfies the service's client identity check.
///
/// The payload keeps every value in single-quoted PowerShell literals and is
/// later wrapped in escaped double quotes for the Windows command line; the
/// transcript log under %TEMP% records what the elevated run actually did.
///
/// R17: `Install-mtt-search-service.ps1` is the standalone twin of this
/// embedded payload (same flow, two implementations). The embedded copy
/// exists so the app-side elevated run bypasses ExecutionPolicy; keep both
/// in sync when changing the install flow.
fn elevated_command(service_exe: &Path) -> String {
    // Single-quoted PowerShell literals; double any embedded quote.
    let source = quote_ps(&service_exe.display().to_string());
    // PS single-quoted strings do not expand %TEMP%; join via $env:TEMP.
    let log = "$log=Join-Path $env:TEMP 'mtt_search_service_install.log';".to_string();
    // A running service keeps its executable locked: stop it first and wait
    // until the SCM reports Stopped (up to 30s), otherwise the in-place
    // overwrite of a rebuilt executable would fail.
    //
    // MTT_SEARCH_ALLOW_UNSAFE_SERVICE_INSTALL=1 is the upstream escape hatch
    // for registering outside Program Files — required because the portable
    // folder is user-chosen. The tradeoff (a user-writable directory whose
    // service exe runs as LocalSystem) is inherent to the portable model and
    // accepted deliberately; machines that want the hardened layout should
    // use the setup installer instead.
    format!(
        "$ErrorActionPreference='Stop'; \
         {log} \
         try {{ \
             'elevated install started' | Out-File $log; \
             $env:MTT_SEARCH_ALLOW_UNSAFE_SERVICE_INSTALL='1'; \
             $dst={source}; \
             'portable install: registering in place' | Add-Content $log; \
             $s=Get-Service '{SERVICE_NAME}' -ErrorAction SilentlyContinue; \
             if($s -and $s.Status -ne 'Stopped'){{ \
                 'stopping running service' | Add-Content $log; \
                 Stop-Service $s -Force; \
                 $s.WaitForStatus('Stopped','00:00:30'); \
             }}; \
             'service executable located' | Add-Content $log; \
             $ErrorActionPreference='Continue'; \
             $null=sc.exe delete {SERVICE_NAME} 2>&1; \
             & $dst install 2>&1 | Add-Content $log; \
             $null=sc.exe start {SERVICE_NAME} 2>&1; \
             $q=(sc.exe query {SERVICE_NAME} 2>&1 | Out-String); \
             $q | Add-Content $log; \
             if($q -notmatch 'RUNNING'){{ \
                 'service did not reach RUNNING' | Add-Content $log; \
                 exit 1; \
             }}; \
             $ErrorActionPreference='Stop'; \
             'install finished' | Add-Content $log; \
         }} catch {{ \
             ('FAILED: ' + ($_ | Out-String)) | Add-Content $log; \
             exit 1; \
         }}; \
         exit 0",
        log = log,
    )
}

/// Spawned-thread result of [`install_search_service_blocking`].
pub fn install_search_service_blocking(service_exe: &Path) -> Result<(), String> {
    if !service_exe.is_file() {
        return Err(format!("service executable not found: {}", service_exe.display()));
    }
    // Portable model: the service is always registered IN PLACE, next to the
    // app that launched the install. Copying it to Program Files instead
    // would leave app and service in different directories and permanently
    // fail the sibling-directory authorization check.
    let script = elevated_command(service_exe);
    // Windows argv parsing strips bare double quotes and ignores single
    // quotes entirely, so the payload must be wrapped in double quotes with
    // every inner `"` escaped as `\"` — otherwise the elevated PowerShell
    // receives a mangled script that silently does nothing (and still exits
    // via non-terminating errors, which once faked a success report).
    let command: Vec<u16> = format!(
        "-NoProfile -NonInteractive -WindowStyle Hidden -Command \"{}\"",
        script.replace('"', "\\\"")
    )
    .encode_utf16()
    .chain(Some(0))
    .collect();
    let powershell: Vec<u16> = "powershell.exe"
        .encode_utf16()
        .chain(Some(0))
        .collect();
    let verb: Vec<u16> = "runas".encode_utf16().chain(Some(0)).collect();

    let mut info = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_FLAG_NO_UI,
        lpVerb: PCWSTR(verb.as_ptr()),
        lpFile: PCWSTR(powershell.as_ptr()),
        lpParameters: PCWSTR(command.as_ptr()),
        nShow: SW_HIDE.0,
        ..Default::default()
    };
    unsafe {
        ShellExecuteExW(&mut info).map_err(|error| {
            if error.code() == ERROR_CANCELLED.to_hresult() {
                "UAC elevation was cancelled".to_string()
            } else {
                format!("ShellExecuteExW failed: {}", error)
            }
        })?;
        let handle = info.hProcess;
        if handle.is_invalid() {
            return Err("elevated process handle unavailable".to_string());
        }
        let wait = WaitForSingleObject(handle, INFINITE);
        if wait != WAIT_OBJECT_0 {
            return Err(format!("WaitForSingleObject returned {:?}", wait));
        }
        let mut exit_code = 0u32;
        GetExitCodeProcess(handle, &mut exit_code)
            .map_err(|error| format!("GetExitCodeProcess failed: {}", error))?;
        if exit_code != 0 {
            return Err(format!("elevated installer exited with code {}", exit_code));
        }
    }
    Ok(())
}

fn quote_ps(text: &str) -> String {
    format!("'{}'", text.replace('\'', "''"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn elevated_command_registers_in_place_anywhere() {
        let command = elevated_command(Path::new(r"D:\MyTools\mtt-search-service.exe"));
        if std::env::var("MTT_DUMP_ELEVATED_COMMAND").is_ok() {
            eprintln!("ELEVATED_COMMAND_DUMP: {}", command);
        }
        // Portable layout: register the sibling exe at its own path, no
        // Program Files copy involved.
        assert!(command.contains("$dst='D:\\MyTools\\mtt-search-service.exe'"));
        assert!(!command.contains("Copy-Item"));
        assert!(!command.contains("ProgramFiles\\MTT"));
        assert!(command.contains("MTT_SEARCH_ALLOW_UNSAFE_SERVICE_INSTALL='1'"));
        assert!(command.contains("& $dst install"));
        assert!(command.contains("sc.exe start MTTFileManagerSearch"));
        // The success report must be truthful: a service that never reached
        // RUNNING must exit non-zero instead of faking success.
        assert!(command.contains("if($q -notmatch 'RUNNING')"));
        assert!(command.contains("exit 1"));
    }

    #[test]
    fn elevated_command_stops_a_running_service_before_in_place_overwrite() {
        let command = elevated_command(Path::new(r"D:\MyTools\mtt-search-service.exe"));
        // The service exe is locked while running; the in-place overwrite
        // must only happen after the SCM confirms the service stopped.
        assert!(command.contains("Get-Service 'MTTFileManagerSearch'"));
        assert!(command.contains("Stop-Service"));
        assert!(command.contains("WaitForStatus('Stopped','00:00:30')"));
        assert!(
            command.find("WaitForStatus").unwrap() < command.find("& $dst install").unwrap(),
            "service must be stopped before the in-place overwrite"
        );
    }

    #[test]
    fn elevated_command_is_argv_safe_and_logs_to_temp() {
        let command = elevated_command(Path::new(r"D:\My Tools\mtt-search-service.exe"));
        // No double quotes: the payload is wrapped in escaped double quotes
        // for the Windows command line, so inner quotes would be eaten by
        // argv parsing and silently mangle the script.
        assert!(!command.contains('"'), "payload must be quote-free");
        assert!(command.contains("Join-Path $env:TEMP 'mtt_search_service_install.log'"));
        assert!(command.contains("'D:\\My Tools\\mtt-search-service.exe'"));
        assert!(command.contains("FAILED:"));
        assert!(command.contains("exit 1"));
        // PS 5.1 turns native stderr lines (2>&1) into terminating errors
        // while EAP=Stop; native install/start calls must run under 'Continue'
        // and 'Stop' must be restored only after they finished.
        let located_pos = command.find("service executable located").unwrap();
        let continue_pos = command.find("$ErrorActionPreference='Continue'").unwrap();
        let stop_pos = command.rfind("$ErrorActionPreference='Stop'; ").unwrap();
        let finished_pos = command.find("'install finished'").unwrap();
        assert!(located_pos < continue_pos && continue_pos < stop_pos && stop_pos < finished_pos);
    }

    #[test]
    fn service_exe_is_looked_up_next_to_the_app() {
        // Relative to the test binary's directory the service exe normally
        // does not exist; the function must simply return None, not panic.
        let _ = service_exe_path();
    }

    #[test]
    fn debug_builds_in_target_dirs_are_detected_but_portable_copies_are_not() {
        assert!(is_debug_service_exe(Path::new(
            r"D:\OpenSource\MTT-File-Manager-RUST\target\debug\mtt-search-service.exe"
        )));
        assert!(!is_debug_service_exe(Path::new(
            r"D:\Tools\MTT\mtt-search-service.exe"
        )));
        assert!(!is_debug_service_exe(Path::new(
            r"C:\Program Files\MTT File Manager\mtt-search-service.exe"
        )));
    }
}
