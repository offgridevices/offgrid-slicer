//! What Windows needs asked directly, behind safe functions: USB serial
//! ports (which exist and their line settings), removable drives, keeping
//! the computer awake while a USB print runs, and the time zone.
//!
//! The Windows calls live in `win.rs`, the only file allowed `unsafe`. On
//! other systems every function here answers "nothing" (no ports, no
//! drives, no offset) so callers need no `cfg` of their own.

use std::io;
use std::path::PathBuf;

#[cfg(windows)]
mod win;

/// The serial ports Windows knows ("COM3"), sorted by number.
pub fn serial_ports() -> Vec<String> {
    #[cfg(windows)]
    {
        let mut ports = win::serial_ports();
        ports.sort_by_key(|p| (com_number(p), p.clone()));
        ports.dedup();
        ports
    }
    #[cfg(not(windows))]
    Vec::new()
}

/// The number of a port named "COM12" (12), for sorting.
pub fn com_number(name: &str) -> u32 {
    name.strip_prefix("COM")
        .and_then(|n| n.parse().ok())
        .unwrap_or(u32::MAX)
}

/// Set an open serial port to `speed` bits per second, 8 data bits, no
/// parity, one stop bit and hardware (RTS/CTS) flow control; reads give
/// what has arrived or wait at most `read_wait_ms` for a first byte, then
/// return nothing. Whatever the port held from before is dropped.
#[cfg(windows)]
pub fn configure_serial(port: &std::fs::File, speed: u32, read_wait_ms: u32) -> io::Result<()> {
    win::configure_serial(port, speed, read_wait_ms)
}

/// Removable drives (USB sticks, memory cards) with their names as File
/// Explorer shows them ("PRINTS (E:)", or "E:" without a name), by
/// letter.
pub fn removable_drives() -> Vec<(String, PathBuf)> {
    #[cfg(windows)]
    {
        win::removable_drives()
    }
    #[cfg(not(windows))]
    Vec::new()
}

/// How far local time is ahead of UTC now, seconds, if Windows says.
pub fn utc_offset_s() -> Option<i64> {
    #[cfg(windows)]
    {
        win::utc_offset_s()
    }
    #[cfg(not(windows))]
    None
}

/// Keeps the computer and its screens awake while it exists (Windows; does
/// nothing elsewhere). Windows ties the request to a thread, so a small
/// thread holds it until this is dropped.
pub struct Awake {
    #[cfg(windows)]
    _stop: Option<std::sync::mpsc::Sender<()>>,
}

impl Awake {
    pub fn start() -> io::Result<Self> {
        #[cfg(windows)]
        {
            let (tx, rx) = std::sync::mpsc::channel::<()>();
            std::thread::Builder::new()
                .name("keep awake".into())
                .spawn(move || {
                    win::keep_awake(true);
                    // Returns when the sender is dropped.
                    let _ = rx.recv();
                    win::keep_awake(false);
                })?;
            Ok(Self { _stop: Some(tx) })
        }
        #[cfg(not(windows))]
        Ok(Self {})
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ports_sort_by_number() {
        let mut p = vec!["COM10", "COM3", "COM1", "X"];
        p.sort_by_key(|n| com_number(n));
        assert_eq!(p, ["COM1", "COM3", "COM10", "X"]);
    }

    #[test]
    fn other_systems_have_nothing_to_report() {
        if cfg!(windows) {
            return;
        }
        assert!(serial_ports().is_empty());
        assert!(removable_drives().is_empty());
        assert_eq!(utc_offset_s(), None);
        let _awake = Awake::start().unwrap();
    }
}
