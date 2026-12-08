//! Bounded joins and the exit watchdog: guarantees the shutdown sequence
//! reaches `process::exit(0)` in finite time even when a worker thread
//! never starts or never finishes (e.g. a stuck loader lock).
//!
//! Two independent failsafes coexist here:
//! * the `exit-watchdog` thread (spawned, 10 s delay), and
//! * an exit deadline checked by the long-lived `ui-stall-watchdog`
//!   polling thread, which was proven to keep running at the stuck site
//!   (stall.log kept emitting [STALL] entries every 30 s during the
//!   2026-12-06 hang), so the failsafe does not depend on any newly
//!   created thread.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

/// Upper bound for any single join performed during the exit sequence.
pub(crate) const EXIT_JOIN_TIMEOUT: Duration = Duration::from_secs(1);

/// Failsafe delay before the watchdog force-terminates the process.
/// Worst-case exit path: force_save_preferences <= 0.25 s + save_individual
/// <= 2 s + cover cleanup <= 0.04 s + tag persistence flush join 3 s +
/// worker disconnect (ms) + mpv teardown FFI + player/preview shutdown
/// <= 1.5 s + io-cancel join 1 s + grace sleep 0.03 s + log flush <= 0.25 s
/// ~= 8.1 s worst case, so 10 s leaves headroom. The persistence phase
/// (<= 2.3 s) finishes well inside 10 s, which makes arming up front safe.
pub(crate) const EXIT_WATCHDOG_DELAY: Duration = Duration::from_secs(10);

/// Moment the exit deadline was armed (`None` until armed).
static EXIT_ARMED_AT: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();

/// Deadline relative to [`EXIT_ARMED_AT`], in milliseconds (0 = not armed).
static EXIT_DEADLINE_MS: AtomicU64 = AtomicU64::new(0);

/// Returns `true` once the exit deadline has been armed by
/// [`arm_exit_deadline`], regardless of whether it has already passed.
pub(crate) fn exit_deadline_armed() -> bool {
    EXIT_DEADLINE_MS.load(Ordering::Acquire) != 0
}

/// Arms the exit deadline: after `timeout` has elapsed since this call,
/// [`exit_deadline_exceeded`] returns `true` and the resident stall-watchdog
/// thread will force-terminate the process. Only the first arm wins: a
/// later call cannot override the first deadline, and `timeout == 0` is
/// treated as "do not arm".
pub(crate) fn arm_exit_deadline(timeout: Duration) {
    if timeout.is_zero() {
        return;
    }
    if EXIT_ARMED_AT.set(Instant::now()).is_ok() {
        EXIT_DEADLINE_MS.store(timeout.as_millis() as u64, Ordering::Release);
    }
}

/// Returns `true` once the armed exit deadline has passed. Always `false`
/// while the deadline is not armed.
pub(crate) fn exit_deadline_exceeded(now: Instant) -> bool {
    let deadline_ms = EXIT_DEADLINE_MS.load(Ordering::Acquire);
    if deadline_ms == 0 {
        return false;
    }
    match EXIT_ARMED_AT.get() {
        Some(armed_at) => now.duration_since(*armed_at) >= Duration::from_millis(deadline_ms),
        None => false,
    }
}

/// Polls `handle` until it finishes or `timeout` elapses.
///
/// Returns `true` when the thread finished (the handle is left intact so the
/// caller may still `join` it, e.g. to observe a panic); returns `false` on
/// timeout — the caller should give up waiting and let the handle drop
/// (detaching the thread) because the process is about to exit.
pub(crate) fn wait_bounded<T>(
    handle: &std::thread::JoinHandle<T>,
    timeout: Duration,
    what: &'static str,
) -> bool {
    let deadline = Instant::now() + timeout;
    while !handle.is_finished() {
        if Instant::now() >= deadline {
            log::warn!("[EXIT] {what} did not finish within {timeout:?}; continuing shutdown");
            return false;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    true
}

/// Upper-bound wait for a worker thread to finish; on timeout logs and gives
/// up (the handle is dropped, detaching the thread, as the process exits).
///
/// Returns `true` if the thread finished, `false` if it was abandoned.
pub(crate) fn join_bounded<T>(
    handle: std::thread::JoinHandle<T>,
    timeout: Duration,
    what: &'static str,
) -> bool {
    if !wait_bounded(&handle, timeout, what) {
        return false;
    }
    let _ = handle.join();
    true
}

/// Spawns the failsafe watchdog thread that force-terminates the process if
/// the shutdown sequence stalls. Must be armed before any potentially
/// blocking teardown step; returns `false` when the thread could not be
/// created and shutdown must rely on the bounded joins alone.
pub(crate) fn spawn_exit_watchdog() -> bool {
    match std::thread::Builder::new()
        .name("exit-watchdog".into())
        .spawn(|| {
            std::thread::sleep(EXIT_WATCHDOG_DELAY);
            crate::infrastructure::windows::terminate_current_process(0);
        }) {
        Ok(_) => true,
        Err(e) => {
            log::error!("[EXIT] watchdog spawn failed: {e}; relying on bounded joins");
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        EXIT_JOIN_TIMEOUT, EXIT_WATCHDOG_DELAY, arm_exit_deadline, exit_deadline_armed,
        exit_deadline_exceeded, join_bounded, wait_bounded,
    };
    use std::time::{Duration, Instant};

    #[test]
    fn finished_thread_joins_immediately() {
        let handle = std::thread::spawn(|| 42);
        let started = Instant::now();
        assert!(join_bounded(
            handle,
            Duration::from_secs(1),
            "test/finished"
        ));
        assert!(started.elapsed() < Duration::from_millis(500));
    }

    #[test]
    fn stuck_thread_times_out_within_bound() {
        let timeout = Duration::from_millis(100);
        let handle = std::thread::spawn(|| std::thread::sleep(Duration::from_secs(10)));
        let started = Instant::now();
        assert!(!join_bounded(handle, timeout, "test/stuck"));
        let elapsed = started.elapsed();
        assert!(elapsed >= timeout);
        assert!(elapsed < timeout + Duration::from_millis(500));
    }

    #[test]
    fn wait_bounded_reports_timeout_and_process_continues() {
        let timeout = Duration::from_millis(100);
        let handle = std::thread::spawn(|| std::thread::sleep(Duration::from_secs(10)));
        assert!(!wait_bounded(&handle, timeout, "test/wait"));
        // The timed-out handle is still joinable from here; the process can
        // simply move on (the thread is detached once the handle drops).
        drop(handle);
    }

    #[test]
    fn panicked_thread_still_counts_as_finished() {
        let handle = std::thread::spawn(|| panic!("test thread panic"));
        assert!(join_bounded(
            handle,
            Duration::from_secs(1),
            "test/panicked"
        ));
    }

    #[test]
    fn exit_deadline_arm_deadline_exceeded_and_first_arm_wins() {
        // This test arms process-global deadline state; that is harmless
        // here because the test binary never starts the stall-watchdog
        // thread and deadline assertions are sequenced inside this one
        // test (parallel tests would race on the shared statics).
        // Not armed: always false, and "armed" is false too.
        assert!(!exit_deadline_exceeded(Instant::now()));
        assert!(!exit_deadline_armed());
        // First arm: 200 ms. A later 50 ms arm must NOT override it.
        arm_exit_deadline(Duration::from_millis(200));
        assert!(exit_deadline_armed());
        assert!(!exit_deadline_exceeded(Instant::now()));
        arm_exit_deadline(Duration::from_millis(50));
        std::thread::sleep(Duration::from_millis(100));
        // 50 ms after the rejected re-arm, but only 100 ms into the first
        // 200 ms deadline: the re-arm must not have taken effect.
        assert!(!exit_deadline_exceeded(Instant::now()));
        // Once the first deadline passes, exceeded flips to true.
        std::thread::sleep(Duration::from_millis(150));
        assert!(exit_deadline_exceeded(Instant::now()));
        // The 10 s watchdog delay stays in budget with the bounded joins.
        assert!(EXIT_WATCHDOG_DELAY > EXIT_JOIN_TIMEOUT);
    }
}
