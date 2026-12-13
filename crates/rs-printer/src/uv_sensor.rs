//! The Mango UV sensor, a USB meter for measuring a resin printer's light
//! over its screen. It talks in text lines at 9600 bit/s:
//!
//! - asked `whois`, it answers with a line naming `MangoUVSensor`;
//! - after `begin`, it sends `click` when its button is pressed and then
//!   `level:<value>` with the light it measured;
//! - `end` tells it the measuring is over.

use std::io::{self, ErrorKind, Read, Write};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use crate::serial::SerialPort;

/// The sensor's speed, bits per second.
pub const SPEED: u32 = 9_600;
/// How long a port is given to say it is a sensor.
pub const LOOK_FOR: Duration = Duration::from_secs(5);
/// A line longer than this is not the sensor's: it is dropped.
const LONGEST_LINE: usize = 4096;

/// What the sensor sent.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Reading {
    /// Its button was pressed: a measurement is coming.
    Pressed,
    /// The light it measured.
    Level(f64),
}

/// The meaning of one line from the sensor, if it has one.
pub fn reading(line: &str) -> Option<Reading> {
    let line = line.trim();
    if line.starts_with("click") {
        return Some(Reading::Pressed);
    }
    let value = line.strip_prefix("level")?.trim_start().strip_prefix(':')?;
    value
        .trim()
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite() && *v >= 0.0)
        .map(Reading::Level)
}

/// Text lines from a port, gathered across reads.
#[derive(Debug)]
pub struct Lines<P> {
    port: P,
    buf: Vec<u8>,
}

impl<P: Read + Write> Lines<P> {
    pub fn new(port: P) -> Self {
        Self {
            port,
            buf: Vec::new(),
        }
    }

    fn take(&mut self) -> Option<String> {
        let end = self.buf.iter().position(|&b| b == b'\n')?;
        let line: Vec<u8> = self.buf.drain(..=end).collect();
        Some(String::from_utf8_lossy(&line).trim().to_string())
    }

    /// The next whole line, or None when none came within one read's wait.
    pub fn next_line(&mut self) -> io::Result<Option<String>> {
        if let Some(line) = self.take() {
            return Ok(Some(line));
        }
        let mut b = [0u8; 256];
        match self.port.read(&mut b) {
            Ok(n) => {
                self.buf.extend_from_slice(&b[..n]);
                if self.buf.len() > LONGEST_LINE && !self.buf.contains(&b'\n') {
                    self.buf.clear();
                }
                Ok(self.take())
            }
            Err(e)
                if matches!(
                    e.kind(),
                    ErrorKind::WouldBlock | ErrorKind::Interrupted | ErrorKind::TimedOut
                ) =>
            {
                Ok(None)
            }
            Err(e) => Err(e),
        }
    }

    /// Send one command line.
    pub fn send(&mut self, command: &str) -> io::Result<()> {
        self.port.write_all(command.as_bytes())?;
        self.port.write_all(b"\r\n")?;
        self.port.flush()
    }

    pub fn get_mut(&mut self) -> &mut P {
        &mut self.port
    }
}

/// Whether the device on `lines` is a Mango UV sensor. It is asked again
/// every second, as a board that restarts when its port opens misses the
/// first question.
pub fn is_sensor<P: Read + Write>(lines: &mut Lines<P>, wait: Duration) -> io::Result<bool> {
    let start = Instant::now();
    let mut asked: Option<Instant> = None;
    while start.elapsed() < wait {
        if asked.is_none_or(|t| t.elapsed() >= Duration::from_secs(1)) {
            lines.send("whois")?;
            asked = Some(Instant::now());
        }
        match lines.next_line()? {
            Some(line) if line.contains("MangoUVSensor") => return Ok(true),
            Some(_) => {}
            // A port whose reads return at once with nothing (no device on
            // a stand-in) must not spin.
            None => std::thread::sleep(Duration::from_millis(20)),
        }
    }
    Ok(false)
}

/// Look for a sensor on all `ports` at once, each given `wait`. The first
/// listed that answers is returned, open; the others are closed.
pub fn find(ports: &[PathBuf], wait: Duration) -> Option<(PathBuf, Lines<SerialPort>)> {
    std::thread::scope(|s| {
        let looking: Vec<_> = ports
            .iter()
            .map(|path| {
                s.spawn(move || {
                    // A port that cannot be opened (another program, or a
                    // print, has it) is not the sensor.
                    let mut lines = Lines::new(SerialPort::open(path, SPEED).ok()?);
                    is_sensor(&mut lines, wait)
                        .ok()?
                        .then(|| (path.clone(), lines))
                })
            })
            .collect();
        let mut found = looking.into_iter().filter_map(|t| t.join().ok().flatten());
        found.next()
    })
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::serial::stand_in;
    use std::io::BufRead;

    #[test]
    fn the_sensor_lines_are_read() {
        assert_eq!(reading("click"), Some(Reading::Pressed));
        assert_eq!(reading("level:123.5\r"), Some(Reading::Level(123.5)));
        assert_eq!(reading("level : 40"), Some(Reading::Level(40.0)));
        for not in [
            "level:",
            "level:-3",
            "level:NaN",
            "levels",
            "MangoUVSensor",
            "",
        ] {
            assert_eq!(reading(not), None, "{not}");
        }
    }

    #[test]
    fn a_sensor_is_found_and_other_devices_are_not() {
        let sensor = stand_in();
        let printer = stand_in();
        // The sensor misses the first question, as a board restarting on
        // open does, and answers the next.
        let s = std::thread::spawn(move || {
            let mut r = std::io::BufReader::new(sensor.printer.try_clone().unwrap());
            let mut w = sensor.printer;
            let mut line = String::new();
            r.read_line(&mut line).unwrap();
            assert_eq!(line, "whois\r\n");
            line.clear();
            r.read_line(&mut line).unwrap();
            w.write_all(b"booting\r\nMangoUVSensor v1\r\n").unwrap();
            line.clear();
            r.read_line(&mut line).unwrap();
            assert_eq!(line, "begin\r\n");
            w.write_all(b"click\r\nlevel:87.25\r\n").unwrap();
            // Keep the port open until the readings are read.
            line.clear();
            r.read_line(&mut line).unwrap();
            assert_eq!(line, "end\r\n");
        });
        // The printer answers anything with `ok`.
        let p = std::thread::spawn(move || {
            let mut r = std::io::BufReader::new(printer.printer.try_clone().unwrap());
            let mut w = printer.printer;
            let mut line = String::new();
            while r.read_line(&mut line).is_ok_and(|n| n > 0) {
                if w.write_all(b"ok\r\n").is_err() {
                    break;
                }
                line.clear();
            }
        });
        let ports = [printer.path.clone(), sensor.path.clone()];
        let (path, mut lines) = find(&ports, Duration::from_secs(3)).expect("found");
        assert_eq!(path, sensor.path);
        lines.send("begin").unwrap();
        let mut got = Vec::new();
        let start = Instant::now();
        while got.len() < 2 && start.elapsed() < Duration::from_secs(4) {
            if let Some(r) = lines.next_line().unwrap().as_deref().and_then(reading) {
                got.push(r);
            }
        }
        assert_eq!(got, [Reading::Pressed, Reading::Level(87.25)]);
        lines.send("end").unwrap();
        s.join().unwrap();
        drop(p);
    }
}
