//! Keeps macOS from slowing the app while it works.
//!
//! When the window is hidden behind others, macOS's App Nap moves every
//! thread to the slow cores at the lowest priority: P then takes minutes
//! instead of one. While anything runs, the app tells macOS a person is
//! waiting for it; when the work is done, it lets go, so an idle app
//! still naps and saves battery.
//!
//! Telling macOS is a call to another process that can be slow, and it
//! leaves objects for an autorelease pool. So the frame loop never makes
//! it: it only notes whether work runs, and a small thread of its own
//! takes and releases the activity inside its own pool. The activity is
//! let go only after the app has been idle for [`LET_GO_AFTER`], so a
//! busy list that flickers cannot switch it on and off every frame.

use std::time::Duration;

/// How long the app must stay idle before macOS may nap it again.
const LET_GO_AFTER: Duration = Duration::from_secs(10);

#[cfg(target_os = "macos")]
mod mac {
    use super::LET_GO_AFTER;
    use super::holder;
    use objc2::rc::autoreleasepool;
    use objc2_foundation::{NSActivityOptions, NSProcessInfo, NSString};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc::{self, Sender};
    use std::sync::{Mutex, OnceLock};

    /// What the frame loop last asked for, so it sends only changes.
    static WANT: AtomicBool = AtomicBool::new(false);
    static TO_HOLDER: OnceLock<Mutex<Sender<bool>>> = OnceLock::new();

    pub fn hold(busy: bool) {
        if WANT.swap(busy, Ordering::Relaxed) == busy {
            return;
        }
        let tx = TO_HOLDER.get_or_init(|| {
            let (tx, rx) = mpsc::channel();
            let spawned = std::thread::Builder::new()
                .name("app-nap".into())
                .spawn(move || run(rx));
            if let Err(e) = spawned {
                log::warn!("could not start the App Nap thread: {e}");
            }
            Mutex::new(tx)
        });
        if let Ok(tx) = tx.lock() {
            // A closed channel means the thread never started: the app
            // still works, only slower while hidden.
            let _ = tx.send(busy);
        }
    }

    fn run(rx: mpsc::Receiver<bool>) {
        holder(
            rx,
            LET_GO_AFTER,
            || {
                let token = autoreleasepool(|_| {
                    NSProcessInfo::processInfo().beginActivityWithOptions_reason(
                        NSActivityOptions::UserInitiated,
                        &NSString::from_str("Preparing or slicing a print"),
                    )
                });
                log::debug!("working: App Nap off");
                token
            },
            |token| {
                autoreleasepool(|_| drop(token));
                log::debug!("idle: App Nap allowed again");
            },
        );
    }
}

/// Takes the activity when work starts and lets it go once the app has been
/// idle for `let_go`. Owns the token from start to end, so it never crosses
/// threads. Returns when the frame loop's end of the channel closes.
#[cfg(any(target_os = "macos", test))]
fn holder<T>(
    rx: std::sync::mpsc::Receiver<bool>,
    let_go: Duration,
    begin: impl Fn() -> T,
    end: impl Fn(T),
) {
    use std::sync::mpsc::RecvTimeoutError;
    let mut token = None;
    let mut busy = false;
    loop {
        let next = if busy || token.is_none() {
            rx.recv().map_err(|_| RecvTimeoutError::Disconnected)
        } else {
            rx.recv_timeout(let_go)
        };
        match next {
            Ok(b) => busy = b,
            Err(RecvTimeoutError::Timeout) => {
                if let Some(t) = token.take() {
                    end(t);
                }
                continue;
            }
            Err(RecvTimeoutError::Disconnected) => {
                if let Some(t) = token.take() {
                    end(t);
                }
                return;
            }
        }
        if busy && token.is_none() {
            token = Some(begin());
        }
    }
}

/// Call once a frame with whether any work is running. Never blocks.
pub fn hold(busy: bool) {
    #[cfg(target_os = "macos")]
    mac::hold(busy);
    #[cfg(not(target_os = "macos"))]
    let _ = (busy, LET_GO_AFTER);
}

#[cfg(test)]
mod tests {
    use super::holder;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    #[test]
    fn a_flickering_busy_list_takes_the_activity_once() {
        let (tx, rx) = mpsc::channel();
        for _ in 0..10_000 {
            tx.send(true).unwrap();
            tx.send(false).unwrap();
        }
        drop(tx);
        let (begun, ended) = (AtomicUsize::new(0), AtomicUsize::new(0));
        holder(
            rx,
            Duration::from_secs(3600),
            || begun.fetch_add(1, Ordering::Relaxed),
            |_| {
                ended.fetch_add(1, Ordering::Relaxed);
            },
        );
        assert_eq!(begun.into_inner(), 1, "one activity for the whole flicker");
        assert_eq!(ended.into_inner(), 1, "and it is let go at the end");
    }

    #[test]
    fn the_activity_is_let_go_once_the_app_stays_idle() {
        static BEGUN: AtomicUsize = AtomicUsize::new(0);
        static ENDED: AtomicUsize = AtomicUsize::new(0);
        let (tx, rx) = mpsc::channel();
        let thread = std::thread::spawn(move || {
            holder(
                rx,
                Duration::from_millis(1),
                || BEGUN.fetch_add(1, Ordering::Relaxed),
                |_| {
                    ENDED.fetch_add(1, Ordering::Relaxed);
                },
            )
        });
        tx.send(true).unwrap();
        tx.send(false).unwrap();
        let deadline = Instant::now() + Duration::from_secs(60);
        while ENDED.load(Ordering::Relaxed) == 0 && Instant::now() < deadline {
            std::thread::yield_now();
        }
        assert_eq!(
            ENDED.load(Ordering::Relaxed),
            1,
            "idle lets the activity go"
        );
        tx.send(true).unwrap();
        drop(tx);
        thread.join().unwrap();
        assert_eq!(BEGUN.load(Ordering::Relaxed), 2, "new work takes it again");
        assert_eq!(ENDED.load(Ordering::Relaxed), 2);
    }
}
