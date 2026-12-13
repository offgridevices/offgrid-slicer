//! Measuring the screen's light for the screen mask: the area being
//! measured, readings taken from a Mango UV sensor, and the mask saved as
//! a picture. (The spots and the mask on a USB printer's screen are drawn
//! by `usb_print`.)

use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::time::Duration;

use eframe::egui;
use rs_printer::uv_sensor::{self, Lines, Reading};

use crate::app::App;
use crate::i18n::{tr, trf};

#[derive(Default)]
pub struct MaskMeasure {
    /// The area being measured, by its place in the readings.
    pub cell: usize,
    sensor: Option<Sensor>,
    /// What the sensor last did, or why it could not be used.
    pub status: Option<(String, bool)>,
    /// How long the sensor is looked for.
    #[cfg(test)]
    pub look_for: Option<Duration>,
}

/// The sensor's thread.
struct Sensor {
    stop: Arc<AtomicBool>,
    news: Receiver<News>,
    /// Its port's name, once found.
    port: Option<String>,
}

enum News {
    Found(String),
    NotFound,
    Pressed,
    Level(f64),
    Lost(String),
}

impl Drop for Sensor {
    /// The thread tells the sensor the measuring is over and closes it.
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// The sensor is being looked for or read.
pub fn sensor_on(app: &App) -> bool {
    app.mask_measure.sensor.is_some()
}

/// The measuring, for agents: None unless the sensor is on or the
/// printer's screen shows a picture.
pub fn state(app: &App) -> Option<serde_json::Value> {
    let showing = app.usb_print.showing;
    let sensor = app.mask_measure.sensor.as_ref();
    if sensor.is_none() && showing.is_none() {
        return None;
    }
    let cols = app.printer.lcd_mask.cols.max(1) as usize;
    let cell = app.mask_measure.cell;
    Some(serde_json::json!({
        "printer_screen": showing.map(|s| format!("{s:?}").to_lowercase()),
        "area_measured": {"row": cell / cols + 1, "column": cell % cols + 1},
        "sensor": sensor.map(|s| s.port.as_deref().unwrap_or("looking")),
        "status": app.mask_measure.status.as_ref().map(|s| &s.0),
    }))
}

/// Start looking for the sensor and reading it, or stop.
pub fn toggle_sensor(app: &mut App) {
    if app.mask_measure.sensor.take().is_some() {
        app.mask_measure.status = None;
        return;
    }
    let ports = crate::usb_print::free_ports(app);
    #[cfg(test)]
    let wait = app.mask_measure.look_for.unwrap_or(uv_sensor::LOOK_FOR);
    #[cfg(not(test))]
    let wait = uv_sensor::LOOK_FOR;
    let stop = Arc::new(AtomicBool::new(false));
    let (tx, news) = channel();
    let (flag, ctx) = (Arc::clone(&stop), app.ctx.clone());
    let started = std::thread::Builder::new()
        .name("UV sensor".into())
        .spawn(move || read_sensor(&ports, wait, &flag, &tx, &ctx));
    if let Err(e) = started {
        app.mask_measure.status = Some((e.to_string(), true));
        return;
    }
    app.mask_measure.status = Some((tr("Looking for the Mango UV sensor…").into(), false));
    app.mask_measure.sensor = Some(Sensor {
        stop,
        news,
        port: None,
    });
}

/// The sensor's thread: find it, then pass on what it sends until stopped.
fn read_sensor(
    ports: &[PathBuf],
    wait: Duration,
    stop: &AtomicBool,
    tx: &Sender<News>,
    ctx: &egui::Context,
) {
    let tell = |n: News| {
        let _ = tx.send(n);
        ctx.request_repaint();
    };
    let Some((path, mut lines)) = uv_sensor::find(ports, wait) else {
        tell(News::NotFound);
        return;
    };
    let name = path.file_name().map_or_else(
        || path.display().to_string(),
        |n| n.to_string_lossy().into(),
    );
    tell(News::Found(name));
    match read_until_stopped(&mut lines, stop, &tell) {
        Ok(()) => {
            let _ = lines.send("end");
        }
        Err(e) => tell(News::Lost(e.to_string())),
    }
}

fn read_until_stopped<P: io::Read + io::Write>(
    lines: &mut Lines<P>,
    stop: &AtomicBool,
    tell: &dyn Fn(News),
) -> io::Result<()> {
    lines.send("begin")?;
    while !stop.load(Ordering::Relaxed) {
        let Some(line) = lines.next_line()? else {
            // A read waits a moment for the sensor; one that returns at
            // once must not spin.
            std::thread::sleep(Duration::from_millis(10));
            continue;
        };
        match uv_sensor::reading(&line) {
            Some(Reading::Pressed) => tell(News::Pressed),
            Some(Reading::Level(v)) => tell(News::Level(v)),
            None => {}
        }
    }
    Ok(())
}

/// Each frame: take what the sensor sent. A measurement fills the area
/// being measured, and the next area is measured next.
pub fn poll(app: &mut App) {
    let n = app.printer.lcd_mask.readings.len();
    app.mask_measure.cell = app.mask_measure.cell.min(n.saturating_sub(1));
    loop {
        let Some(s) = &mut app.mask_measure.sensor else {
            return;
        };
        let news = match s.news.try_recv() {
            Ok(n) => n,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => {
                app.mask_measure.sensor = None;
                return;
            }
        };
        if let News::Found(port) = &news {
            s.port = Some(port.clone());
        }
        let m = &mut app.mask_measure;
        match news {
            News::Found(port) => {
                m.status = Some((
                    trf(
                        "Found the Mango UV sensor ({}). Put it on the area being measured and press its button.",
                        &[&port],
                    ),
                    false,
                ));
            }
            News::NotFound => {
                m.sensor = None;
                m.status = Some((
                    tr("No Mango UV sensor answered: plug it in, then try again").into(),
                    true,
                ));
            }
            News::Pressed => m.status = Some((tr("Measuring…").into(), false)),
            News::Level(v) => measured(app, v),
            News::Lost(e) => {
                m.sensor = None;
                m.status = Some((
                    trf("The Mango UV sensor stopped answering: {}", &[&e]),
                    true,
                ));
            }
        }
    }
}

/// A reading for the area being measured; the next area is measured next.
fn measured(app: &mut App, value: f64) {
    let mask = &mut app.printer.lcd_mask;
    let cell = app.mask_measure.cell;
    let Some(slot) = mask.readings.get_mut(cell) else {
        return;
    };
    // A reading of nothing would dim the whole screen to nothing.
    *slot = value.max(0.01);
    let (row, col) = (cell as u32 / mask.cols + 1, cell as u32 % mask.cols + 1);
    let last = cell + 1 >= mask.readings.len();
    app.mask_measure.status = Some((
        if last {
            trf(
                "Row {} column {}: {}. Every area is measured: Save the printer to keep them.",
                &[&row, &col, &value],
            )
        } else {
            trf(
                "Row {} column {}: {}. Now the next area.",
                &[&row, &col, &value],
            )
        },
        false,
    ));
    if !last {
        app.mask_measure.cell += 1;
    }
    app.scene.set_printer(app.printer.name.clone());
    app.changed();
}

/// Save the screen mask as a picture the size of the printer's screen
/// (white = full light), as "Load from a mask image…" reads it.
pub fn save_picture(app: &mut App, path: &Path) {
    let p = &app.printer;
    let saved = p
        .lcd_mask
        .validate()
        .and_then(|()| {
            let (w, h) = (p.resolution_x, p.resolution_y);
            if w == 0 || h == 0 {
                return Err(tr("The printer's screen has no size").into());
            }
            let grey = p.lcd_mask.screen(w, h);
            Ok(rs_formats::png::encode_grey(w, h, &grey, 6))
        })
        .and_then(|png| crate::settings_ui::write_atomic(path, &png));
    app.settings.status = Some(match saved {
        Ok(()) => (trf("Saved the mask image {}", &[&path.display()]), false),
        Err(e) => (
            trf(
                "Could not save the mask image {}: {}",
                &[&path.display(), &e],
            ),
            true,
        ),
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A port that sends the given bytes, then nothing.
    struct Sends(io::Cursor<Vec<u8>>, Vec<u8>);

    impl io::Read for Sends {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            self.0.read(buf)
        }
    }

    impl io::Write for Sends {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.1.extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn readings_are_passed_on_until_stopped() {
        let port = Sends(
            io::Cursor::new(b"noise\r\nclick\r\nlevel:12.5\r\n".to_vec()),
            Vec::new(),
        );
        let mut lines = Lines::new(port);
        let stop = AtomicBool::new(false);
        let got = std::cell::RefCell::new(Vec::new());
        let tell = |n: News| {
            let mut g = got.borrow_mut();
            g.push(match n {
                News::Pressed => "pressed".to_string(),
                News::Level(v) => format!("{v}"),
                _ => "other".into(),
            });
            if g.len() == 2 {
                stop.store(true, Ordering::Relaxed);
            }
        };
        read_until_stopped(&mut lines, &stop, &tell).unwrap();
        assert_eq!(*got.borrow(), ["pressed", "12.5"]);
        assert_eq!(lines.get_mut().1, b"begin\r\n");
    }
}
