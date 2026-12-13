//! Printing over USB, for printers the computer drives (the Wanhao D7 and
//! other machines whose screen is a second display): the print's G-code
//! goes to the printer one line at a time, each waiting for the printer's
//! `ok`, and the layers are shown on the printer's screen when the G-code
//! says so. Comments carry the timing:
//!
//! - `;<Slice> n` shows layer `n`; `;<Slice> Blank` shows nothing.
//! - `;<Delay> ms` waits (an exposure while a layer is shown).
//! - `;<Takes> ms` waits for a move to finish.
//!
//! A stop blanks the screen first, then sends the printer's stop G-code.
//! A pause waits before the next layer is shown, never during one.

use std::io::{ErrorKind, Read, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use crate::{Error, Result};

/// One step of a USB print.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// A G-code line, without its comment.
    Send(String),
    /// Show this layer on the printer's screen; None blanks it.
    Show(Option<usize>),
    /// Wait this many milliseconds; `moving` when it waits for a move.
    Wait { ms: u64, moving: bool },
}

/// The steps of a print's G-code.
pub fn steps(gcode: &str) -> Vec<Step> {
    gcode.lines().filter_map(step).collect()
}

fn step(line: &str) -> Option<Step> {
    let line = line.trim();
    let (code, comment) = match line.find(';') {
        Some(i) => (line[..i].trim(), Some(&line[i + 1..])),
        None => (line, None),
    };
    if !code.is_empty() {
        return Some(Step::Send(code.to_string()));
    }
    let comment = comment?;
    // `<Tag>` then the value, as NanoDLP-style G-code writes them.
    let open = comment.find('<')?;
    let close = open + comment[open..].find('>')?;
    let tag = comment[open + 1..close].to_ascii_lowercase();
    let value = comment[close + 1..]
        .trim()
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite());
    let ms = || value.map_or(0, |v| v.max(0.0).round() as u64);
    match tag.as_str() {
        "slice" => Some(Step::Show(
            value
                .filter(|v| *v >= 0.0 && v.fract() == 0.0)
                .map(|v| v as usize),
        )),
        "delay" => Some(Step::Wait {
            ms: ms(),
            moving: false,
        }),
        "takes" => Some(Step::Wait {
            ms: ms(),
            moving: true,
        }),
        _ => None,
    }
}

/// The G-code lines of a stop template (comments left out).
pub fn stop_lines(gcode: &str) -> Vec<String> {
    steps(gcode)
        .into_iter()
        .filter_map(|s| match s {
            Step::Send(l) => Some(l),
            _ => None,
        })
        .collect()
}

/// How a print is steered from another thread.
#[derive(Debug, Default)]
pub struct Control {
    stop: AtomicBool,
    pause: AtomicBool,
}

impl Control {
    pub fn stop(&self) {
        self.stop.store(true, Ordering::SeqCst);
    }

    pub fn stopping(&self) -> bool {
        self.stop.load(Ordering::SeqCst)
    }

    pub fn set_paused(&self, paused: bool) {
        self.pause.store(paused, Ordering::SeqCst);
    }

    pub fn paused(&self) -> bool {
        self.pause.load(Ordering::SeqCst)
    }
}

/// What the print is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Doing {
    /// Waiting for the printer to settle after the port opened.
    Starting,
    /// A G-code line is with the printer.
    Sending,
    /// A layer is shown and the print waits: the resin is being cured.
    Exposing,
    Waiting,
    Moving,
    /// Paused before the next layer.
    Paused,
    /// Running the stop G-code.
    Stopping,
}

/// Where the print is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsbStatus {
    pub doing: Doing,
    /// Layers shown so far, of `layers`.
    pub layer: usize,
    pub layers: usize,
    /// The waits still to come, milliseconds (the moves' own time is not
    /// known).
    pub left_ms: u64,
}

/// How a print ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ended {
    Finished,
    Stopped,
}

/// After opening, the longest the printer may keep talking (many boards
/// restart when the port opens and greet first).
const SETTLE_MAX: Duration = Duration::from_secs(4);
/// The quiet that ends the greeting.
const SETTLE_QUIET: Duration = Duration::from_millis(800);
/// How long a stop waits for each answer.
const STOP_ANSWER: Duration = Duration::from_secs(60);
/// How long a stop waits for the line in progress to be answered.
const STOP_GIVE_UP: Duration = Duration::from_secs(15);
/// The pace of waits, so stop and pause take effect quickly.
const TICK: Duration = Duration::from_millis(50);

/// Lines from the printer, put together from what each read gives.
#[derive(Default)]
struct Lines {
    partial: Vec<u8>,
}

impl Lines {
    /// The next whole line, reading at most once; None when nothing whole
    /// arrived.
    fn next(&mut self, port: &mut impl Read) -> Result<Option<String>> {
        if let Some(l) = self.take() {
            return Ok(Some(l));
        }
        let mut buf = [0u8; 256];
        match port.read(&mut buf) {
            Ok(0) => {}
            Ok(n) => self.partial.extend_from_slice(&buf[..n]),
            Err(e)
                if matches!(
                    e.kind(),
                    ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted
                ) => {}
            Err(e) => return Err(lost(e)),
        }
        // A read that gave nothing waits a little, so a port that answers
        // at once does not spin.
        if self.partial.is_empty() {
            std::thread::sleep(Duration::from_millis(5));
        }
        Ok(self.take())
    }

    fn take(&mut self) -> Option<String> {
        let end = self.partial.iter().position(|&b| b == b'\n')?;
        let line: Vec<u8> = self.partial.drain(..=end).collect();
        Some(
            String::from_utf8_lossy(&line)
                .trim_matches(|c: char| c.is_whitespace() || c == '\0')
                .to_string(),
        )
    }
}

fn lost(e: std::io::Error) -> Error {
    Error::InvalidInput(format!("the USB connection to the printer was lost ({e})"))
}

/// The printer's answer to a line: Ok on `ok`, an error on `error` or
/// `!!`, None for anything else (busy and echo messages).
fn answer(line: &str) -> Option<Result<()>> {
    let l = line.to_ascii_lowercase();
    if l.starts_with("ok") {
        Some(Ok(()))
    } else if l.starts_with("error") || l.starts_with("!!") {
        Some(Err(Error::Protocol(format!("the printer said: {line}"))))
    } else {
        None
    }
}

/// Let a printer that has just been connected finish greeting (many boards
/// restart when the port opens), passing on what it says; `stop` ends the
/// wait early.
fn settle<P: Read>(
    port: &mut P,
    lines: &mut Lines,
    stop: &dyn Fn() -> bool,
    heard: &mut dyn FnMut(&str),
) -> Result<()> {
    let start = Instant::now();
    let mut said = Instant::now();
    while start.elapsed() < SETTLE_MAX && said.elapsed() < SETTLE_QUIET {
        if stop() {
            return Ok(());
        }
        if let Some(l) = lines.next(port)? {
            heard(&l);
            said = Instant::now();
        }
    }
    Ok(())
}

/// Send one line and wait for the printer's answer to it, passing on every
/// line it says meanwhile; `late` gives up.
fn exchange<P: Read + Write>(
    port: &mut P,
    lines: &mut Lines,
    line: &str,
    late: &mut dyn FnMut() -> bool,
    heard: &mut dyn FnMut(&str),
) -> Result<()> {
    port.write_all(format!("{line}\n").as_bytes())
        .and_then(|()| port.flush())
        .map_err(lost)?;
    loop {
        if let Some(l) = lines.next(port)? {
            heard(&l);
            if let Some(r) = answer(&l) {
                return r;
            }
        }
        if late() {
            return Err(Error::Timeout(format!("the printer did not answer {line}")));
        }
    }
}

/// A printer on a port, for commands sent by hand (moves, its light, a
/// console): each line waits for the printer's answer. The port stays
/// open between commands, as opening it again restarts many boards.
pub struct Link<P> {
    port: P,
    lines: Lines,
}

impl<P: Read + Write> Link<P> {
    /// Take a port that has just been opened, and let the printer greet.
    pub fn new(mut port: P, heard: &mut dyn FnMut(&str)) -> Result<Self> {
        let mut lines = Lines::default();
        settle(&mut port, &mut lines, &|| false, heard)?;
        Ok(Self { port, lines })
    }

    /// Send a line (its comment taken off; nothing is sent for a line that
    /// is only a comment) and wait up to `wait` for the printer's answer,
    /// passing on every line it says.
    pub fn send(&mut self, line: &str, wait: Duration, heard: &mut dyn FnMut(&str)) -> Result<()> {
        let code = line.split(';').next().unwrap_or("").trim();
        if code.is_empty() {
            return Ok(());
        }
        let sent = Instant::now();
        exchange(
            &mut self.port,
            &mut self.lines,
            code,
            &mut || sent.elapsed() >= wait,
            heard,
        )
    }

    /// Pass on what the printer says unasked, reading once.
    pub fn listen(&mut self, heard: &mut dyn FnMut(&str)) -> Result<()> {
        while let Some(l) = self.lines.next(&mut self.port)? {
            heard(&l);
        }
        Ok(())
    }
}

/// A print in progress over one port.
struct Run<'a, P> {
    port: &'a mut P,
    lines: Lines,
    control: &'a Control,
    screen: &'a mut dyn FnMut(Option<usize>),
    status: &'a mut dyn FnMut(&UsbStatus),
    now: UsbStatus,
    shown: bool,
}

impl<P: Read + Write> Run<'_, P> {
    fn tell(&mut self, doing: Doing) {
        if self.now.doing != doing {
            self.now.doing = doing;
            (self.status)(&self.now);
        }
    }

    fn show(&mut self, layer: Option<usize>) {
        (self.screen)(layer);
        self.shown = layer.is_some();
        if layer.is_some() {
            self.now.layer += 1;
            (self.status)(&self.now);
        }
    }

    /// Let the printer finish greeting.
    fn settle(&mut self) -> Result<()> {
        let control = self.control;
        settle(
            self.port,
            &mut self.lines,
            &|| control.stopping(),
            &mut |_| {},
        )
    }

    /// Send a line and wait for its `ok`. While stopping, give up after
    /// `give_up`.
    fn send(&mut self, line: &str, give_up: Option<Duration>) -> Result<()> {
        let sent = Instant::now();
        let mut stop_seen: Option<Instant> = None;
        let control = self.control;
        let mut late = || match give_up {
            Some(limit) => sent.elapsed() >= limit,
            None if control.stopping() => {
                stop_seen.get_or_insert_with(Instant::now).elapsed() >= STOP_GIVE_UP
            }
            None => false,
        };
        exchange(self.port, &mut self.lines, line, &mut late, &mut |_| {})
    }

    /// Wait `ms`, or less if stopped.
    fn wait(&mut self, ms: u64) {
        let end = Instant::now() + Duration::from_millis(ms);
        while !self.control.stopping() {
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            std::thread::sleep(left.min(TICK));
        }
    }

    fn stop(&mut self, stop_gcode: &[String]) -> Result<Ended> {
        if self.shown {
            self.show(None);
        }
        self.tell(Doing::Stopping);
        for line in stop_gcode {
            self.send(line, Some(STOP_ANSWER))?;
        }
        Ok(Ended::Stopped)
    }
}

/// Run a print over `port`: `screen` is told which layer to show (None to
/// blank it) and `status` where the print is. Returns once the print has
/// finished or, after [`Control::stop`], once the stop G-code has run.
pub fn run<P: Read + Write>(
    port: &mut P,
    steps: &[Step],
    stop_gcode: &[String],
    control: &Control,
    screen: &mut dyn FnMut(Option<usize>),
    status: &mut dyn FnMut(&UsbStatus),
) -> Result<Ended> {
    // The waits still to come after each step.
    let mut left = vec![0u64; steps.len() + 1];
    for (i, s) in steps.iter().enumerate().rev() {
        left[i] = left[i + 1]
            + match s {
                Step::Wait { ms, .. } => *ms,
                _ => 0,
            };
    }
    let layers = steps
        .iter()
        .filter(|s| matches!(s, Step::Show(Some(_))))
        .count();
    let mut r = Run {
        port,
        lines: Lines::default(),
        control,
        screen,
        status,
        now: UsbStatus {
            doing: Doing::Starting,
            layer: 0,
            layers,
            left_ms: left[0],
        },
        shown: false,
    };
    (r.status)(&r.now);
    r.settle()?;
    for (i, s) in steps.iter().enumerate() {
        if control.stopping() {
            return r.stop(stop_gcode);
        }
        r.now.left_ms = left[i];
        match s {
            Step::Send(line) => {
                r.tell(Doing::Sending);
                if let Err(e) = r.send(line, None) {
                    // Never leave a layer on the screen.
                    if r.shown {
                        r.show(None);
                    }
                    return Err(e);
                }
            }
            Step::Show(Some(n)) => {
                while control.paused() && !control.stopping() {
                    r.tell(Doing::Paused);
                    std::thread::sleep(TICK);
                }
                if control.stopping() {
                    return r.stop(stop_gcode);
                }
                r.show(Some(*n));
            }
            Step::Show(None) => r.show(None),
            Step::Wait { ms, moving } => {
                r.tell(if *moving {
                    Doing::Moving
                } else if r.shown {
                    Doing::Exposing
                } else {
                    Doing::Waiting
                });
                r.wait(*ms);
            }
        }
    }
    if control.stopping() {
        return r.stop(stop_gcode);
    }
    if r.shown {
        r.show(None);
    }
    r.now.left_ms = 0;
    Ok(Ended::Finished)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;
    use std::sync::Arc;

    /// A printer answering each line as `reply` says.
    struct Printer {
        got: Vec<String>,
        partial: Vec<u8>,
        out: VecDeque<u8>,
        reply: fn(&str) -> &'static str,
        /// Said once when the port opens.
        greeting: &'static str,
    }

    impl Printer {
        fn new(reply: fn(&str) -> &'static str) -> Self {
            Self {
                got: Vec::new(),
                partial: Vec::new(),
                out: VecDeque::new(),
                reply,
                greeting: "start\necho: Marlin\n",
            }
        }
    }

    impl Read for Printer {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            if !self.greeting.is_empty() {
                self.out.extend(self.greeting.bytes());
                self.greeting = "";
            }
            let n = buf.len().min(self.out.len());
            for b in buf.iter_mut().take(n) {
                *b = self.out.pop_front().unwrap();
            }
            Ok(n)
        }
    }

    impl Write for Printer {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.partial.extend_from_slice(buf);
            while let Some(end) = self.partial.iter().position(|&b| b == b'\n') {
                let line: Vec<u8> = self.partial.drain(..=end).collect();
                let line = String::from_utf8(line).unwrap().trim_end().to_string();
                self.out.extend((self.reply)(&line).bytes());
                self.got.push(line);
            }
            Ok(buf.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    const GCODE: &str = ";********** Start ******
G21 ; mm
G28 Z
;<Delay> 5
;<Slice> 0
M106 S255 ; UV on
;<Delay> 20
M106 S0
;<Slice> Blank
G1 Z2 F60
;<Takes> 10
;<Slice> 1
M106 S255
;<Delay> 20
M106 S0
;<Slice> Blank
;<Completed>";

    #[test]
    fn the_gcode_becomes_steps() {
        let s = steps(GCODE);
        assert_eq!(s[0], Step::Send("G21".into()), "comments are dropped");
        assert_eq!(
            s[2],
            Step::Wait {
                ms: 5,
                moving: false
            }
        );
        assert_eq!(s[3], Step::Show(Some(0)));
        assert!(s.contains(&Step::Show(None)));
        assert!(s.contains(&Step::Wait {
            ms: 10,
            moving: true
        }));
        assert_eq!(s.len(), 15, "<Completed> and plain comments are not steps");
        assert_eq!(
            step("; <delay> nonsense"),
            Some(Step::Wait {
                ms: 0,
                moving: false
            })
        );
        assert_eq!(step(";<Slice> -1"), Some(Step::Show(None)));
        assert_eq!(stop_lines("M106 S0 ; off\n;x\nM18"), ["M106 S0", "M18"]);
    }

    #[test]
    fn a_link_sends_commands_by_hand_and_passes_on_what_the_printer_says() {
        let mut p = Printer::new(|l| match l {
            "G28 Z" => "echo:homing\nok\n",
            "M999" => "Error: unknown command\n",
            _ => "ok\n",
        });
        p.greeting = "start\nMarlin 2.0\n";
        let mut heard = Vec::new();
        let mut link = Link::new(&mut p, &mut |l| heard.push(l.to_string())).unwrap();
        assert_eq!(heard, ["start", "Marlin 2.0"]);
        let wait = Duration::from_secs(2);
        link.send("G28 Z ; home", wait, &mut |l| heard.push(l.to_string()))
            .unwrap();
        link.send("; only a comment", wait, &mut |_| {}).unwrap();
        let e = link.send("M999", wait, &mut |_| {}).unwrap_err();
        assert!(e.to_string().contains("unknown command"), "{e}");
        drop(link);
        assert_eq!(p.got, ["G28 Z", "M999"]);
        assert_eq!(heard[2..], ["echo:homing", "ok"]);

        // A printer that never answers.
        let mut quiet = Printer::new(|_| "");
        let mut link = Link::new(&mut quiet, &mut |_| {}).unwrap();
        let start = Instant::now();
        let e = link
            .send("G1 Z1", Duration::from_millis(200), &mut |_| {})
            .unwrap_err();
        assert!(e.to_string().contains("did not answer G1 Z1"), "{e}");
        assert!(start.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn each_line_waits_for_ok_and_layers_show_in_order() {
        let mut p = Printer::new(|l| {
            if l.starts_with("G28") {
                "echo:busy\nok\n"
            } else {
                "ok 0\n"
            }
        });
        let mut shown = Vec::new();
        let mut seen = Vec::new();
        let end = run(
            &mut p,
            &steps(GCODE),
            &[],
            &Control::default(),
            &mut |l| shown.push(l),
            &mut |s| seen.push(s.clone()),
        )
        .unwrap();
        assert_eq!(end, Ended::Finished);
        assert_eq!(
            p.got,
            [
                "G21",
                "G28 Z",
                "M106 S255",
                "M106 S0",
                "G1 Z2 F60",
                "M106 S255",
                "M106 S0"
            ]
        );
        assert_eq!(shown, [Some(0), None, Some(1), None]);
        assert!(seen.iter().any(|s| s.doing == Doing::Exposing));
        assert!(seen.iter().any(|s| s.doing == Doing::Moving));
        let last = seen.last().unwrap();
        assert_eq!((last.layer, last.layers), (2, 2));
        assert_eq!(seen[0].left_ms, 55, "all waits ahead at the start");
    }

    #[test]
    fn a_printer_error_ends_the_print_with_the_screen_blank() {
        let mut p = Printer::new(|l| {
            if l == "M106 S0" {
                "Error: thermal\n"
            } else {
                "ok\n"
            }
        });
        let mut shown = Vec::new();
        let e = run(
            &mut p,
            &steps(GCODE),
            &[],
            &Control::default(),
            &mut |l| shown.push(l),
            &mut |_| {},
        )
        .unwrap_err();
        assert!(e.to_string().contains("Error: thermal"), "{e}");
        assert_eq!(shown, [Some(0), None]);
    }

    #[test]
    fn stop_blanks_the_screen_then_runs_the_stop_gcode() {
        let control = Arc::new(Control::default());
        let mut p = Printer::new(|_| "ok\n");
        let mut shown = Vec::new();
        let c = Arc::clone(&control);
        let end = run(
            &mut p,
            &steps(GCODE),
            &stop_lines("M106 S0\nG1 Z40 F150\nM18"),
            &control,
            &mut |l| {
                shown.push(l);
                // Stopped while the first layer is up.
                c.stop();
            },
            &mut |_| {},
        )
        .unwrap();
        assert_eq!(end, Ended::Stopped);
        assert_eq!(shown, [Some(0), None]);
        assert_eq!(p.got, ["G21", "G28 Z", "M106 S0", "G1 Z40 F150", "M18"]);
    }

    #[test]
    fn pause_holds_before_the_next_layer() {
        let control = Arc::new(Control::default());
        control.set_paused(true);
        let held = Arc::new(AtomicBool::new(false));
        let (c, h) = (Arc::clone(&control), Arc::clone(&held));
        let resume = std::thread::spawn(move || {
            while !h.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(10));
            }
            // Still held a while later.
            std::thread::sleep(Duration::from_millis(200));
            c.set_paused(false);
        });
        let mut p = Printer::new(|_| "ok\n");
        let mut paused_at = None;
        let mut shown = Vec::new();
        run(
            &mut p,
            &steps(GCODE),
            &[],
            &control,
            &mut |l| shown.push((l, held.load(Ordering::SeqCst), control.paused())),
            &mut |s| {
                if s.doing == Doing::Paused && paused_at.is_none() {
                    paused_at = Some(s.layer);
                    held.store(true, Ordering::SeqCst);
                }
            },
        )
        .unwrap();
        resume.join().unwrap();
        assert_eq!(paused_at, Some(0), "held before the first layer showed");
        assert_eq!(shown[0], (Some(0), true, false), "shown only once resumed");
        assert_eq!(p.got.len(), 7, "then the print went on");
    }

    #[cfg(unix)]
    #[test]
    fn a_print_runs_through_a_real_serial_port() {
        let s = crate::serial::stand_in();
        let mut printer = s.printer;
        let mut port = crate::serial::SerialPort::open(&s.path, 115_200).unwrap();
        let answering = std::thread::spawn(move || {
            let mut got = Vec::new();
            let mut lines = Lines::default();
            while got.len() < 3 {
                if let Some(l) = lines.next(&mut printer).unwrap() {
                    printer.write_all(b"ok\r\n").unwrap();
                    got.push(l);
                }
            }
            // Kept open until the print has read the last answer: closing
            // a pseudo-terminal drops what is still unread.
            (got, printer)
        });
        let end = run(
            &mut port,
            &steps("G21\n;<Slice> 0\nM106 S255\n;<Delay> 10\n;<Slice> Blank\nM106 S0"),
            &[],
            &Control::default(),
            &mut |_| {},
            &mut |_| {},
        )
        .unwrap();
        assert_eq!(end, Ended::Finished);
        assert_eq!(answering.join().unwrap().0, ["G21", "M106 S255", "M106 S0"]);
    }
}
