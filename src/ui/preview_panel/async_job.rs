//! Shared background-job plumbing for preview panels: one named worker
//! thread per request plus a `try_recv` harvest loop driven from the UI
//! thread (see docs/卡死排查.md — background thread + `try_recv`, never a
//! blocking wait on the UI thread).

use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use eframe::egui;

/// In-flight slot: the receiver is parked here while the UI thread is not
/// polling it (the Mutex makes it `Sync` for egui storage).
type JobSlot<T> = Arc<Mutex<Option<Receiver<Result<T, String>>>>>;

/// Outcome of one `PanelJob::poll` frame.
pub(crate) enum JobPoll<T> {
    /// The job is still running (receiver put back + repaint scheduled), or
    /// there is no job at all right now; the panel shows its loading
    /// placeholder (or nothing) either way.
    Pending,
    /// The worker finished successfully.
    Ready(T),
    /// The worker returned an error or its thread died.
    Failed(String),
}

/// One render/load job in flight for a preview panel.
///
/// The `Mutex<Option<Receiver<..>>>` shape makes the receiver `Sync` so the
/// whole job can live in egui's temp storage (per-file panel state).
pub(crate) struct PanelJob<T> {
    in_flight: Option<JobSlot<T>>,
    /// When the current job started (drives the DOCX watchdog / timing logs).
    started_at: Option<Instant>,
    /// Label used in the "… render worker died" message. Kept separately
    /// from the thread name so the exact historical wording is preserved.
    label: String,
}

impl<T> Default for PanelJob<T> {
    fn default() -> Self {
        Self {
            in_flight: None,
            started_at: None,
            label: String::new(),
        }
    }
}

impl<T> Clone for PanelJob<T> {
    fn clone(&self) -> Self {
        Self {
            in_flight: self.in_flight.clone(),
            started_at: self.started_at,
            label: self.label.clone(),
        }
    }
}

impl<T: Send + 'static> PanelJob<T> {
    /// Spawn `f` on a named worker thread unless a job is already in flight.
    ///
    /// `thread_name` must stay stable (it shows up in diagnostics);
    /// `died_label` reproduces the panel's historical
    /// `"{label} render worker died"` wording verbatim.
    pub(crate) fn spawn(
        &mut self,
        thread_name: &str,
        died_label: &str,
        f: impl FnOnce() -> Result<T, String> + Send + 'static,
    ) {
        if self.in_flight.is_some() {
            return;
        }
        let (tx, rx) = channel();
        self.in_flight = Some(Arc::new(Mutex::new(Some(rx))));
        self.started_at = Some(Instant::now());
        self.label = died_label.to_string();
        let _ = std::thread::Builder::new()
            .name(thread_name.to_string())
            .spawn(move || {
                let _ = tx.send(f());
            });
    }

    /// Non-blocking harvest: `Ok(Err(..))` and a dropped sender both clear
    /// the job so the caller can spawn again; `Empty` keeps it in flight.
    pub(crate) fn poll(&mut self, ctx: &egui::Context) -> JobPoll<T> {
        let Some(slot) = self.in_flight.clone() else {
            return JobPoll::Pending;
        };
        let rx = slot.lock().ok().and_then(|mut guard| guard.take());
        let Some(rx) = rx else {
            return JobPoll::Pending;
        };
        match rx.try_recv() {
            Ok(result) => {
                self.in_flight = None;
                self.started_at = None;
                match result {
                    Ok(value) => JobPoll::Ready(value),
                    Err(err) => JobPoll::Failed(err),
                }
            }
            Err(TryRecvError::Empty) => {
                if let Ok(mut guard) = slot.lock() {
                    *guard = Some(rx);
                }
                ctx.request_repaint_after(Duration::from_millis(50));
                JobPoll::Pending
            }
            Err(TryRecvError::Disconnected) => {
                let msg = format!("{} render worker died", self.label);
                self.in_flight = None;
                self.started_at = None;
                JobPoll::Failed(msg)
            }
        }
    }

    /// `true` while a job is in flight (drives the spawn gate and the
    /// pager's busy state).
    pub(crate) fn is_busy(&self) -> bool {
        self.in_flight.is_some()
    }

    /// Time since the current job was spawned (None = idle).
    pub(crate) fn elapsed(&self) -> Option<Duration> {
        self.started_at.map(|s| s.elapsed())
    }

    /// Drop any in-flight job without waiting for it (DOCX watchdog).
    /// The orphan thread finishes on its own harmlessly.
    pub(crate) fn abandon(&mut self) {
        self.in_flight = None;
        self.started_at = None;
    }

    /// Test-only constructor: inject a receiver whose sender is already
    /// gone (or alive, via a kept `Sender`) to drive `poll` deterministically.
    #[cfg(test)]
    fn with_receiver(rx: Receiver<Result<T, String>>) -> Self {
        Self {
            in_flight: Some(Arc::new(Mutex::new(Some(rx)))),
            started_at: Some(Instant::now()),
            label: "test".to_string(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    fn ctx() -> egui::Context {
        egui::Context::default()
    }

    #[test]
    fn pending_then_ready() {
        let (tx, rx) = channel::<Result<u32, String>>();
        let keep = tx;
        let mut job = PanelJob::with_receiver(rx);
        let ctx = ctx();
        assert!(matches!(job.poll(&ctx), JobPoll::Pending));
        keep.send(Ok(7)).unwrap();
        match job.poll(&ctx) {
            JobPoll::Ready(v) => assert_eq!(v, 7),
            JobPoll::Pending => panic!("expected Ready, got Pending"),
            JobPoll::Failed(msg) => panic!("expected Ready, got Failed: {msg}"),
        }
        assert!(!job.is_busy());
    }

    #[test]
    fn pending_then_failed() {
        let (tx, rx) = channel::<Result<u32, String>>();
        let mut job = PanelJob::with_receiver(rx);
        tx.send(Err("boom".into())).unwrap();
        match job.poll(&ctx()) {
            JobPoll::Failed(msg) => assert_eq!(msg, "boom"),
            _ => panic!("expected Failed"),
        }
        assert!(!job.is_busy(), "failure must clear in_flight (B1)");
    }

    #[test]
    fn disconnected_becomes_failed_with_worker_name() {
        let (tx, rx) = channel::<Result<u32, String>>();
        drop(tx);
        let mut job = PanelJob::with_receiver(rx);
        match job.poll(&ctx()) {
            JobPoll::Failed(msg) => {
                assert!(
                    msg.contains("test"),
                    "message should name the worker: {msg}"
                );
                assert!(msg.ends_with("render worker died"));
            }
            _ => panic!("expected Failed"),
        }
    }

    #[test]
    fn spawn_is_ignored_while_busy() {
        let calls = Arc::new(AtomicUsize::new(0));
        let ignored = Arc::new(AtomicBool::new(false));
        let mut job: PanelJob<u32> = PanelJob::default();
        let c = Arc::clone(&calls);
        job.spawn("test-worker", "Test", move || {
            c.fetch_add(1, Ordering::SeqCst);
            Ok(1)
        });
        let flag = Arc::clone(&ignored);
        job.spawn("test-worker", "Test", move || {
            flag.store(true, Ordering::SeqCst);
            Ok(2)
        });
        // Drain the first job.
        let ctx = ctx();
        for _ in 0..50 {
            if matches!(job.poll(&ctx), JobPoll::Ready(_)) {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(
            calls.load(Ordering::SeqCst),
            1,
            "first spawn must run exactly once"
        );
        assert!(
            !ignored.load(Ordering::SeqCst),
            "second spawn while busy must be ignored"
        );
    }

    #[test]
    fn elapsed_is_monotonic() {
        let mut job: PanelJob<u32> = PanelJob::default();
        assert!(job.elapsed().is_none());
        job.spawn("test-worker", "Test", || Ok(1));
        let first = job.elapsed().expect("running job has a start time");
        let second = job.elapsed().expect("still running");
        assert!(second >= first);
        assert!(second - first < Duration::from_secs(1));
    }

    /// B1 regression: after a failure the job stays cleared, so repeated
    /// polls never flip it back to a live in-flight state (which used to
    /// permanently block re-spawning).
    #[test]
    fn failed_job_stays_cleared_on_later_polls() {
        let (tx, rx) = channel::<Result<u32, String>>();
        let mut job = PanelJob::with_receiver(rx);
        tx.send(Err("dead".into())).unwrap();
        let ctx = ctx();
        assert!(matches!(job.poll(&ctx), JobPoll::Failed(_)));
        for _ in 0..2 {
            assert!(matches!(job.poll(&ctx), JobPoll::Pending));
            assert!(
                !job.is_busy(),
                "must not re-enter Pending-with-receiver state"
            );
        }
    }
}
