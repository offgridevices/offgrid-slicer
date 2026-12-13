//! A slow network link for tests: a TCP proxy in front of the fake
//! printer that adds a round trip to every new connection, delays bytes by
//! half a round trip each way and caps the client-to-printer rate, as a
//! printer's Wi-Fi does. TCP's own ramp-up is not modelled.

use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy)]
pub struct LinkConfig {
    /// Client-to-printer rate, bytes per second.
    pub rate: f64,
    /// Round-trip time.
    pub rtt: Duration,
}

/// Bytes the link holds in flight before the sender has to wait, besides
/// the sockets' own buffers.
const PIECE: usize = 16 * 1024;

pub struct Link {
    pub port: u16,
    /// Every byte that went towards the printer, all connections together.
    pub carried: Arc<Mutex<u64>>,
    stop: Arc<AtomicBool>,
}

impl Drop for Link {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

impl Link {
    /// Proxy `127.0.0.1:<port>` to `127.0.0.1:<target>` through `config`.
    pub fn start(target: u16, config: LinkConfig) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let port = listener.local_addr().unwrap().port();
        let stop = Arc::new(AtomicBool::new(false));
        let carried = Arc::new(Mutex::new(0u64));
        // One shared "air": all connections together share the rate.
        let air = Arc::new(Mutex::new(Instant::now()));
        {
            let (stop, carried) = (stop.clone(), carried.clone());
            thread::spawn(move || {
                while !stop.load(Ordering::SeqCst) {
                    match listener.accept() {
                        Ok((client, _)) => {
                            client.set_nonblocking(false).unwrap();
                            let (air, carried) = (air.clone(), carried.clone());
                            thread::spawn(move || {
                                connection(client, target, config, &air, &carried)
                            });
                        }
                        Err(_) => thread::sleep(Duration::from_millis(1)),
                    }
                }
            });
        }
        Self {
            port,
            carried,
            stop,
        }
    }
}

fn sleep_until(t: Instant) {
    let now = Instant::now();
    if t > now {
        thread::sleep(t - now);
    }
}

fn connection(
    client: TcpStream,
    target: u16,
    config: LinkConfig,
    air: &Mutex<Instant>,
    carried: &Mutex<u64>,
) {
    client.set_nodelay(true).ok();
    // The handshake: a round trip before the first byte can leave.
    thread::sleep(config.rtt);
    let Ok(printer) = TcpStream::connect(("127.0.0.1", target)) else {
        return;
    };
    printer.set_nodelay(true).ok();
    let half = config.rtt / 2;

    // Upstream: paced by the shared air time, then delayed half a round trip.
    let (up_tx, up_rx) = mpsc::sync_channel::<Option<(Instant, Vec<u8>)>>(4);
    let mut from_client = client.try_clone().unwrap();
    let mut to_printer = printer.try_clone().unwrap();
    let up_writer = thread::spawn(move || {
        while let Ok(Some((at, data))) = up_rx.recv() {
            sleep_until(at);
            if to_printer.write_all(&data).is_err() {
                return;
            }
        }
        let _ = to_printer.shutdown(Shutdown::Write);
    });
    let rate = config.rate;
    let pace = move |len: usize| {
        let mut free = air.lock().unwrap();
        let start = (*free).max(Instant::now());
        *free = start + Duration::from_secs_f64(len as f64 / rate);
        *free
    };
    let mut carried_here = 0u64;
    thread::scope(|scope| {
        let reader = scope.spawn(|| {
            let mut buf = vec![0u8; PIECE];
            loop {
                match from_client.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        let done = pace(n);
                        // Read no faster than the link carries.
                        sleep_until(done);
                        carried_here += n as u64;
                        if up_tx.send(Some((done + half, buf[..n].to_vec()))).is_err() {
                            break;
                        }
                    }
                }
            }
            let _ = up_tx.send(None);
        });

        // Downstream: the printer's replies, delayed half a round trip.
        let mut from_printer = printer;
        let mut to_client = client;
        let mut buf = vec![0u8; PIECE];
        loop {
            match from_printer.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    thread::sleep(half);
                    if to_client.write_all(&buf[..n]).is_err() {
                        break;
                    }
                }
            }
        }
        let _ = to_client.shutdown(Shutdown::Both);
        reader.join().ok();
    });
    *carried.lock().unwrap() += carried_here;
    up_writer.join().ok();
}
