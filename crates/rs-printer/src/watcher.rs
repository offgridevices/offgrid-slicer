//! Background status feed for the UI: a thread that keeps a connection
//! open, asks for status every interval, forwards pushes over a channel and
//! reconnects after a drop.

use std::net::IpAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::sdcp::{SdcpClient, SdcpEvent, SdcpOptions, cmd};
use crate::types::{Attributes, DiscoveredPrinter, PrinterStatus};

/// Delay before reconnecting after a failure.
const RETRY: Duration = Duration::from_millis(2500);

/// What the watcher reports.
#[derive(Debug, Clone, PartialEq)]
pub enum WatchEvent {
    Connected(DiscoveredPrinter),
    Status(PrinterStatus),
    Attributes(Attributes),
    /// `sdcp/error` push (1 = MD5 check failed, 2 = unknown format).
    PrinterError {
        code: Option<i64>,
        raw: Value,
    },
    /// Connection lost or could not be made; the watcher keeps retrying.
    Disconnected(String),
}

/// Handle to a running watcher; dropping it stops the thread.
pub struct StatusWatcher {
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl StatusWatcher {
    /// Watch the printer at `ip`, polling every `interval` (2 s is typical).
    pub fn spawn(
        ip: IpAddr,
        opts: SdcpOptions,
        interval: Duration,
    ) -> std::io::Result<(Self, Receiver<WatchEvent>)> {
        let (tx, rx) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let handle = {
            let stop = stop.clone();
            std::thread::Builder::new()
                .name("sdcp-watcher".into())
                .spawn(move || run(ip, opts, interval, &tx, &stop))?
        };
        Ok((
            Self {
                stop,
                handle: Some(handle),
            },
            rx,
        ))
    }

    /// Stop and wait for the thread (at most about one poll interval, or a
    /// connection attempt to an unreachable printer: up to ~10 s).
    pub fn stop(mut self) {
        self.halt();
    }

    /// Tell the thread to stop and let it finish on its own, so a caller
    /// that must not wait (a window) is never held up by a printer that is
    /// slow to answer.
    pub fn stop_in_background(self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = std::thread::Builder::new()
            .name("sdcp-watcher-stop".into())
            .spawn(move || self.stop());
    }

    fn halt(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

impl Drop for StatusWatcher {
    fn drop(&mut self) {
        self.halt();
    }
}

fn run(
    ip: IpAddr,
    opts: SdcpOptions,
    interval: Duration,
    tx: &Sender<WatchEvent>,
    stop: &AtomicBool,
) {
    while !stop.load(Ordering::SeqCst) {
        match SdcpClient::connect_with(ip, opts.clone()) {
            Ok(client) => {
                if tx
                    .send(WatchEvent::Connected(client.printer().clone()))
                    .is_err()
                {
                    return;
                }
                let reason = watch(&client, interval, tx, stop);
                match reason {
                    None => return,
                    Some(r) => {
                        if tx.send(WatchEvent::Disconnected(r)).is_err() {
                            return;
                        }
                    }
                }
            }
            Err(e) => {
                if tx.send(WatchEvent::Disconnected(e.to_string())).is_err() {
                    return;
                }
            }
        }
        sleep_unless(stop, RETRY);
    }
}

/// Returns `None` when asked to stop or the receiver is gone, otherwise why
/// the connection ended.
fn watch(
    client: &SdcpClient,
    interval: Duration,
    tx: &Sender<WatchEvent>,
    stop: &AtomicBool,
) -> Option<String> {
    let events = client.subscribe();
    let _ = client.request(cmd::ATTRIBUTES, json!({}));
    let mut next_poll = Instant::now();
    loop {
        if stop.load(Ordering::SeqCst) {
            return None;
        }
        if Instant::now() >= next_poll {
            next_poll = Instant::now() + interval;
            // The status itself arrives as a push below.
            if let Err(e) = client.request(cmd::STATUS, json!({}))
                && !client.is_connected()
            {
                return Some(e.to_string());
            }
        }
        let wait = next_poll
            .saturating_duration_since(Instant::now())
            .min(Duration::from_millis(200));
        let event = match events.recv_timeout(wait) {
            Ok(e) => e,
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                return Some("connection closed".into());
            }
        };
        let out = match event {
            SdcpEvent::Status(s) => WatchEvent::Status(s),
            SdcpEvent::Attributes(a) => WatchEvent::Attributes(a),
            SdcpEvent::Error { code, raw } => WatchEvent::PrinterError { code, raw },
            SdcpEvent::Notice(_) => continue,
            SdcpEvent::Disconnected => return Some("connection closed by printer".into()),
        };
        if tx.send(out).is_err() {
            return None;
        }
    }
}

fn sleep_unless(stop: &AtomicBool, total: Duration) {
    let end = Instant::now() + total;
    while !stop.load(Ordering::SeqCst) && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(50));
    }
}
