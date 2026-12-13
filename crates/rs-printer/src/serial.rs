//! USB serial ports, the G-code line of printers driven over USB: finding
//! them, and opening one as a raw 8-bit line (no parity, one stop bit,
//! hardware flow control) at a chosen speed. Reads wait at most a fifth of
//! a second and then return nothing, so a caller can look at its stop flag.

use std::fs::File;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

#[cfg(unix)]
use rustix::fs::{Mode, OFlags};
#[cfg(unix)]
use rustix::termios::{self, ControlModes, OptionalActions, QueueSelector, SpecialCodeIndex};

/// Speeds offered for USB printers, bits per second.
pub const SPEEDS: [u32; 7] = [9_600, 19_200, 38_400, 57_600, 115_200, 230_400, 250_000];
/// The usual speed of USB resin printers.
pub const DEFAULT_SPEED: u32 = 115_200;
/// Longest a read waits for a byte, tenths of a second.
#[cfg(unix)]
const READ_WAIT_DECISECONDS: u8 = 2;
/// The same, in milliseconds, as Windows takes it.
#[cfg(windows)]
const READ_WAIT_MS: u32 = 200;

/// A serial port found on this computer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PortInfo {
    pub path: PathBuf,
    /// The device's name, as `ls /dev` shows it.
    pub name: String,
}

/// The serial ports of this computer: on macOS the `cu.` devices (the
/// calling side, which does not wait for a carrier), on Windows the COM
/// ports, elsewhere USB serial adapters (`ttyUSB`, `ttyACM`).
pub fn ports() -> Vec<PortInfo> {
    #[cfg(windows)]
    {
        rs_windows::serial_ports()
            .into_iter()
            .map(|name| PortInfo {
                // The device path works for every port number (COM10 and
                // up need it).
                path: PathBuf::from(format!(r"\\.\{name}")),
                name,
            })
            .collect()
    }
    #[cfg(not(windows))]
    ports_in(Path::new("/dev"))
}

#[cfg(not(windows))]
fn is_port(name: &str) -> bool {
    if cfg!(target_os = "macos") {
        // The Bluetooth and debug consoles are always there and never a
        // printer.
        name.starts_with("cu.") && !name.contains("Bluetooth") && !name.contains("debug-console")
    } else {
        name.starts_with("ttyUSB") || name.starts_with("ttyACM")
    }
}

#[cfg(not(windows))]
/// The serial ports among the device files of `dir`, by name.
pub fn ports_in(dir: &Path) -> Vec<PortInfo> {
    let Ok(read) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out: Vec<PortInfo> = read
        .filter_map(|e| {
            let e = e.ok()?;
            let name = e.file_name().into_string().ok()?;
            is_port(&name).then(|| PortInfo {
                path: e.path(),
                name,
            })
        })
        .collect();
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

/// An open serial port.
#[derive(Debug)]
pub struct SerialPort {
    file: File,
}

impl SerialPort {
    /// Open `path` at `speed` bits per second. No other program can open
    /// the port while it is open here.
    #[cfg(not(any(unix, windows)))]
    pub fn open(_path: &Path, _speed: u32) -> io::Result<Self> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "USB serial ports are opened on macOS, Windows and Linux only",
        ))
    }

    /// Open `path` (`\\.\COM3`) at `speed` bits per second. No other
    /// program can open the port while it is open here.
    #[cfg(windows)]
    pub fn open(path: &Path, speed: u32) -> io::Result<Self> {
        use std::os::windows::fs::OpenOptionsExt;
        // Windows opens serial ports only for one program at a time.
        let file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .share_mode(0)
            .open(path)?;
        rs_windows::configure_serial(&file, speed, READ_WAIT_MS)?;
        Ok(Self { file })
    }

    /// Open `path` at `speed` bits per second. No other program can open
    /// the port while it is open here.
    #[cfg(unix)]
    pub fn open(path: &Path, speed: u32) -> io::Result<Self> {
        // Non-blocking while opening, so a port without a carrier does not
        // hold the open.
        let fd = rustix::fs::open(
            path,
            OFlags::RDWR | OFlags::NOCTTY | OFlags::NONBLOCK | OFlags::CLOEXEC,
            Mode::empty(),
        )?;
        termios::ioctl_tiocexcl(&fd)?;
        let mut t = termios::tcgetattr(&fd)?;
        t.make_raw();
        t.control_modes
            .remove(ControlModes::CSTOPB | ControlModes::PARENB);
        t.control_modes.insert(
            ControlModes::CS8 | ControlModes::CLOCAL | ControlModes::CREAD | ControlModes::CRTSCTS,
        );
        t.special_codes[SpecialCodeIndex::VMIN] = 0;
        t.special_codes[SpecialCodeIndex::VTIME] = READ_WAIT_DECISECONDS;
        t.set_speed(speed)?;
        termios::tcsetattr(&fd, OptionalActions::Now, &t)?;
        let flags = rustix::fs::fcntl_getfl(&fd)?;
        rustix::fs::fcntl_setfl(&fd, flags - OFlags::NONBLOCK)?;
        // Drop whatever the port held from before.
        termios::tcflush(&fd, QueueSelector::IOFlush)?;
        Ok(Self {
            file: File::from(fd),
        })
    }
}

impl Read for SerialPort {
    /// Ok(0) when nothing arrived within a fifth of a second.
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.file.read(buf)
    }
}

impl Write for SerialPort {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.file.write(buf)
    }

    /// Bytes written are already with the port's driver. (No drain: it
    /// could wait for ever on a port whose flow control holds it.)
    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}

/// A pseudo-terminal standing in for a USB printer in tests: its device
/// path opens like a serial port, and `printer` is the printer's end.
#[cfg(all(test, unix))]
pub(crate) struct StandIn {
    pub path: PathBuf,
    pub printer: File,
}

#[cfg(all(test, unix))]
pub(crate) fn stand_in() -> StandIn {
    use rustix::pty::{OpenptFlags, grantpt, openpt, ptsname, unlockpt};
    let master = openpt(OpenptFlags::RDWR | OpenptFlags::NOCTTY).unwrap();
    grantpt(&master).unwrap();
    unlockpt(&master).unwrap();
    let name = ptsname(&master, Vec::new()).unwrap();
    StandIn {
        path: PathBuf::from(name.to_str().unwrap()),
        printer: File::from(master),
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn a_port_opens_raw_and_carries_lines_both_ways() {
        let s = stand_in();
        let mut port = SerialPort::open(&s.path, DEFAULT_SPEED).unwrap();
        let t = termios::tcgetattr(&port.file).unwrap();
        assert!(
            t.control_modes
                .contains(ControlModes::CS8 | ControlModes::CREAD)
        );
        assert!(!t.control_modes.contains(ControlModes::PARENB));
        let mut printer = s.printer;
        port.write_all(b"G28 Z\n").unwrap();
        let mut got = [0u8; 6];
        printer.read_exact(&mut got).unwrap();
        assert_eq!(
            &got, b"G28 Z\n",
            "sent unchanged (no line ending rewriting)"
        );
        // Nothing to read: the read gives up quickly rather than hanging.
        let start = std::time::Instant::now();
        let mut buf = [0u8; 8];
        assert_eq!(port.read(&mut buf).unwrap(), 0);
        assert!(start.elapsed() < std::time::Duration::from_secs(2));
        printer.write_all(b"ok\r\n").unwrap();
        let mut answer = Vec::new();
        while answer.len() < 4 {
            let n = port.read(&mut buf).unwrap();
            answer.extend_from_slice(&buf[..n]);
        }
        assert_eq!(answer, b"ok\r\n");
    }

    #[test]
    fn only_serial_devices_are_listed() {
        let dir = std::env::temp_dir().join(format!("rs-serial-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let names: &[&str] = if cfg!(target_os = "macos") {
            &[
                "cu.usbserial-1420",
                "cu.Bluetooth-Incoming-Port",
                "cu.debug-console",
                "tty.usbserial-1420",
                "cu.usbmodem1",
            ]
        } else {
            &["ttyUSB0", "ttyS0", "ttyACM0", "null"]
        };
        for n in names {
            std::fs::write(dir.join(n), b"").unwrap();
        }
        let found: Vec<String> = ports_in(&dir).into_iter().map(|p| p.name).collect();
        let want: &[&str] = if cfg!(target_os = "macos") {
            &["cu.usbmodem1", "cu.usbserial-1420"]
        } else {
            &["ttyACM0", "ttyUSB0"]
        };
        assert_eq!(found, want);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
