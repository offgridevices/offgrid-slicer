//! Background work with progress and cancellation, so the UI never blocks.
//!
//! Each window (egui context) keeps the list of its jobs whose results
//! the app has not taken yet: [`running`] reads it, so waiting until the
//! app is idle covers every job without each owner having to say so.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use eframe::egui;

/// Handle given to the work closure.
#[derive(Clone)]
pub struct JobCtl {
    progress: Arc<AtomicU64>,
    cancel: Arc<AtomicBool>,
    ctx: egui::Context,
}

impl JobCtl {
    /// Report progress (0..=1) and wake the UI.
    pub fn set_progress(&self, fraction: f64) {
        self.progress
            .store(fraction.clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);
        self.ctx.request_repaint();
    }

    pub fn cancel_flag(&self) -> &AtomicBool {
        &self.cancel
    }
}

/// A window's jobs whose results have not been taken: id, label and
/// progress.
#[derive(Clone, Default)]
struct Live(Arc<Mutex<Vec<LiveJob>>>);

/// One unfinished job: its id, label and progress.
type LiveJob = (u64, String, Arc<AtomicU64>);

fn live(ctx: &egui::Context) -> Live {
    ctx.data_mut(|d| {
        d.get_temp_mut_or_default::<Live>(egui::Id::unique("offgrid-slicer live jobs"))
            .clone()
    })
}

/// The window's unfinished jobs as "label NN%", oldest first. A job counts
/// until the app has taken its result (or dropped it), so the app is idle
/// only once every result has been applied.
pub fn running(ctx: &egui::Context) -> Vec<String> {
    let live = live(ctx);
    let list = live
        .0
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    list.iter()
        .map(|(_, label, p)| {
            let p = f64::from_bits(p.load(Ordering::Relaxed));
            format!("{label} {:.0}%", p * 100.0)
        })
        .collect()
}

/// A piece of work running on its own thread.
pub struct Job<T> {
    pub label: String,
    rx: Receiver<T>,
    progress: Arc<AtomicU64>,
    cancel: Arc<AtomicBool>,
    finished: bool,
    /// Its place in the window's list of unfinished jobs.
    tracked: Option<(Live, u64)>,
    /// When it started, for the log.
    started: Instant,
    /// Whether dropping it unfinished asks its work to stop (see
    /// [`Job::finish_even_if_dropped`]).
    stop_when_dropped: bool,
}

impl<T: Send + 'static> Job<T> {
    /// Start `work`; the app counts as busy until its result is taken.
    pub fn spawn(
        label: impl Into<String>,
        ctx: &egui::Context,
        work: impl FnOnce(&JobCtl) -> T + Send + 'static,
    ) -> Self {
        Self::start(label, ctx, true, work)
    }

    /// Start `work` that runs alongside the app for a long time (a print
    /// over USB): the app does not count as busy while it runs.
    pub fn spawn_untracked(
        label: impl Into<String>,
        ctx: &egui::Context,
        work: impl FnOnce(&JobCtl) -> T + Send + 'static,
    ) -> Self {
        Self::start(label, ctx, false, work)
    }

    fn start(
        label: impl Into<String>,
        ctx: &egui::Context,
        track: bool,
        work: impl FnOnce(&JobCtl) -> T + Send + 'static,
    ) -> Self {
        static NEXT_ID: AtomicU64 = AtomicU64::new(1);
        let (tx, rx) = channel();
        let ctl = JobCtl {
            progress: Arc::new(AtomicU64::new(0f64.to_bits())),
            cancel: Arc::new(AtomicBool::new(false)),
            ctx: ctx.clone(),
        };
        let label: String = label.into();
        log::info!("started: {label}");
        let label = crate::i18n::tr(&label).to_string();
        let tracked = track.then(|| {
            let live = live(ctx);
            let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
            live.0
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .push((id, label.clone(), ctl.progress.clone()));
            (live, id)
        });
        let job = Self {
            label,
            rx,
            progress: ctl.progress.clone(),
            cancel: ctl.cancel.clone(),
            finished: false,
            tracked,
            started: Instant::now(),
            stop_when_dropped: true,
        };
        let worker_ctl = ctl.clone();
        let language = crate::i18n::current();
        std::thread::Builder::new()
            .name("offgrid-slicer job".into())
            .spawn(move || {
                crate::i18n::use_index(language);
                let out = work(&worker_ctl);
                // The receiver may be gone if the job was abandoned.
                let _ = tx.send(out);
                worker_ctl.ctx.request_repaint();
            })
            .expect("spawn job thread");
        job
    }
}

impl<T> Job<T> {
    /// Let the work run to its end even when the job is dropped unfinished.
    /// For work that talks to a printer (a send, a delete, a print
    /// command): stopping it halfway could leave a half-sent file on the
    /// printer, so a dropped one finishes on its own as before. Only the
    /// user's own Stop (`cancel`) stops it, at the point its work allows.
    #[must_use]
    pub fn finish_even_if_dropped(mut self) -> Self {
        self.stop_when_dropped = false;
        self
    }

    /// The result, once; `None` while running.
    pub fn poll(&mut self) -> Option<T> {
        if self.finished {
            return None;
        }
        match self.rx.try_recv() {
            Ok(v) => {
                log::info!(
                    "finished: {} in {:.2} s",
                    self.label,
                    self.started.elapsed().as_secs_f64()
                );
                self.finish();
                Some(v)
            }
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => {
                log::error!(
                    "{} ended without a result after {:.2} s (it crashed; see above)",
                    self.label,
                    self.started.elapsed().as_secs_f64()
                );
                self.finish();
                None
            }
        }
    }

    fn finish(&mut self) {
        self.finished = true;
        if let Some((live, id)) = self.tracked.take() {
            live.0
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .retain(|e| e.0 != id);
        }
    }

    pub fn progress(&self) -> f32 {
        f64::from_bits(self.progress.load(Ordering::Relaxed)) as f32
    }

    pub fn cancel(&self) {
        log::info!("cancel asked: {}", self.label);
        self.cancel.store(true, Ordering::Relaxed);
    }

    /// Whether cancelling it was asked.
    pub fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }

    pub fn is_finished(&self) -> bool {
        self.finished
    }
}

impl<T> Drop for Job<T> {
    /// A job dropped unfinished (abandoned or replaced) no longer counts,
    /// and its work is asked to stop, so an abandoned slice does not keep
    /// the computer busy. It is not waited for: the work sees the flag at
    /// its next check and ends on its own thread. Work marked
    /// [`Job::finish_even_if_dropped`] is left to finish instead.
    fn drop(&mut self) {
        if !self.finished {
            if self.stop_when_dropped {
                log::debug!("left unfinished, asked to stop: {}", self.label);
                self.cancel.store(true, Ordering::Relaxed);
            } else {
                log::debug!("left unfinished, left to finish: {}", self.label);
            }
        }
        self.finish();
    }
}

/// Poll an optional job slot: returns the result and clears the slot when done.
pub fn take_done<T>(slot: &mut Option<Job<T>>) -> Option<T> {
    let job = slot.as_mut()?;
    let out = job.poll();
    if job.is_finished() {
        *slot = None;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn job_reports_result_once() {
        let ctx = egui::Context::default();
        let mut slot = Some(Job::spawn("add", &ctx, |c| {
            c.set_progress(0.5);
            std::thread::sleep(std::time::Duration::from_millis(20));
            2 + 2
        }));
        // Busy until the result is taken, even after the work is done.
        assert_eq!(running(&ctx).len(), 1);
        let watcher = Job::spawn_untracked("watch", &ctx, |_| ());
        assert_eq!(running(&ctx).len(), 1);
        drop(watcher);
        let mut got = None;
        for _ in 0..500 {
            if let Some(v) = take_done(&mut slot) {
                got = Some(v);
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        assert_eq!(got, Some(4));
        assert!(slot.is_none());
        assert!(running(&ctx).is_empty());
        // An abandoned job stops counting too.
        drop(Job::spawn("left", &ctx, |_| ()));
        assert!(running(&ctx).is_empty());
    }

    /// Wait up to `limit` for `flag`; how long it took.
    fn wait_for(flag: &AtomicBool, limit: std::time::Duration) -> Option<std::time::Duration> {
        let t = Instant::now();
        while t.elapsed() < limit {
            if flag.load(Ordering::Relaxed) {
                return Some(t.elapsed());
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        None
    }

    #[test]
    fn a_dropped_job_is_asked_to_stop() {
        let ctx = egui::Context::default();
        let stopped = Arc::new(AtomicBool::new(false));
        let s = stopped.clone();
        let job = Job::spawn("busy", &ctx, move |c| {
            while !c.cancel_flag().load(Ordering::Relaxed) {
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            s.store(true, Ordering::Relaxed);
        });
        std::thread::sleep(std::time::Duration::from_millis(20));
        assert!(!stopped.load(Ordering::Relaxed));
        drop(job);
        let took = wait_for(&stopped, std::time::Duration::from_secs(5));
        assert!(
            took.is_some_and(|t| t < std::time::Duration::from_secs(1)),
            "{took:?}"
        );
        assert!(running(&ctx).is_empty());
    }

    #[test]
    fn a_finished_job_is_not_touched_by_its_drop() {
        let ctx = egui::Context::default();
        let kept: Arc<Mutex<Option<JobCtl>>> = Arc::default();
        let k = kept.clone();
        let mut slot = Some(Job::spawn("sum", &ctx, move |c| {
            *k.lock().unwrap() = Some(c.clone());
            40 + 2
        }));
        let mut got = None;
        for _ in 0..2000 {
            if let Some(v) = take_done(&mut slot) {
                got = Some(v);
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        // Taking the result dropped the job: it was finished, so it is not
        // marked cancelled and its result stands.
        assert_eq!(got, Some(42));
        assert!(slot.is_none());
        let ctl = kept.lock().unwrap().clone().expect("work ran");
        assert!(!ctl.cancel_flag().load(Ordering::Relaxed));
    }

    #[test]
    fn a_printer_job_finishes_even_if_dropped() {
        let ctx = egui::Context::default();
        // (finished, saw a cancel)
        let ended = Arc::new((AtomicBool::new(false), AtomicBool::new(false)));
        let e = ended.clone();
        let job = Job::spawn("send", &ctx, move |c| {
            for _ in 0..50 {
                if c.cancel_flag().load(Ordering::Relaxed) {
                    e.1.store(true, Ordering::Relaxed);
                }
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
            e.0.store(true, Ordering::Relaxed);
        })
        .finish_even_if_dropped();
        drop(job);
        assert!(running(&ctx).is_empty());
        assert!(wait_for(&ended.0, std::time::Duration::from_secs(5)).is_some());
        assert!(
            !ended.1.load(Ordering::Relaxed),
            "the send was told to stop"
        );
    }

    #[test]
    fn cancel_is_visible_to_the_worker() {
        let ctx = egui::Context::default();
        let mut job = Job::spawn("wait", &ctx, |c| {
            while !c.cancel_flag().load(Ordering::Relaxed) {
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            "stopped"
        });
        job.cancel();
        let mut got = None;
        for _ in 0..1000 {
            if let Some(v) = job.poll() {
                got = Some(v);
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        assert_eq!(got, Some("stopped"));
    }
}
