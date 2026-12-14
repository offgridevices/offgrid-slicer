//! Printing over USB (3D Printer tab › Print over USB), for printers the
//! computer drives, such as the Wanhao D7: the printer's USB cable carries
//! its G-code, and its screen is plugged in as a second display. The app
//! sends the print's G-code over the USB port, waiting for the printer's
//! answer to each line, and shows each layer full screen on the printer's
//! screen. What is printed is a CWS file: the sliced plate, or one chosen
//! on disk. Nothing starts without a confirmation, and the app keeps
//! itself open, and the computer and its screens awake, until the print
//! has ended.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use eframe::egui;
use rs_printer::usb::{self, Control, Doing, Ended, UsbStatus};
use serde::{Deserialize, Serialize};

use crate::app::App;
use crate::i18n::{tr, trf};
use crate::icons::Icon;
use crate::jobs::Job;
use crate::ui_kit::tokens::color;
use crate::ui_kit::{Button, Select, Surface, Text};
use crate::{rows, theme};

/// How often the USB ports are looked for while the section is shown.
const LOOK_EVERY: Duration = Duration::from_secs(2);
/// Longest a layer change waits for the printer's screen to show it.
const SHOW_WAIT: Duration = Duration::from_secs(2);

/// The USB printer: its port, speed and screen (kept in the preferences).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct UsbLink {
    /// The port's device path; empty for none.
    pub port: String,
    /// Bits per second.
    pub speed: u32,
    /// The printer's screen, by its place in the system's list of
    /// displays.
    pub screen: Option<usize>,
}

impl Default for UsbLink {
    fn default() -> Self {
        Self {
            port: String::new(),
            speed: 115_200,
            screen: None,
        }
    }
}

impl UsbLink {
    /// Port and screen are chosen.
    pub fn ready(&self) -> bool {
        !self.port.is_empty() && self.screen.is_some()
    }
}

/// A display the printer's screen can be.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScreenInfo {
    pub index: usize,
    pub label: String,
}

/// The displays, in the order full-screen windows are placed on them;
/// numbered only when the system does not say (a program without a
/// window-server connection).
fn screens() -> Vec<ScreenInfo> {
    #[cfg(target_os = "macos")]
    {
        use core_graphics::display::CGDisplay;
        let ids = CGDisplay::active_displays().unwrap_or_default();
        if !ids.is_empty() {
            return ids
                .into_iter()
                .enumerate()
                .map(|(index, id)| {
                    let d = CGDisplay::new(id);
                    let mut label = trf(
                        "Screen {}: {} × {}",
                        &[&(index + 1), &d.pixels_wide(), &d.pixels_high()],
                    );
                    if d.is_builtin() {
                        label.push_str(&format!(" ({})", tr("this Mac's")));
                    } else if d.is_main() {
                        label.push_str(&format!(" ({})", tr("main")));
                    }
                    ScreenInfo { index, label }
                })
                .collect();
        }
    }
    (0..4)
        .map(|index| ScreenInfo {
            index,
            label: trf("Screen {}", &[&(index + 1)]),
        })
        .collect()
}

/// The displays' names, as the Printer screen list shows them.
#[cfg(all(test, unix))]
pub fn screen_labels() -> Vec<String> {
    screens().into_iter().map(|s| s.label).collect()
}

/// What the print shares with the printer's screen.
#[derive(Default)]
struct Shared {
    status: Option<UsbStatus>,
    /// Counts layer changes.
    frame: u64,
    /// The layer to show (None: black), until the screen takes it.
    image: Option<egui::ColorImage>,
    /// The last frame the screen has painted.
    painted: u64,
    /// Why the print had to stop, if the app stopped it.
    failed: Option<String>,
}

fn lock(s: &Mutex<Shared>) -> std::sync::MutexGuard<'_, Shared> {
    s.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Part of a layer on the printer's screen: a layer wider or taller than
/// the graphics card takes in one texture is shown in tiles, so every
/// pixel stays as sliced.
struct Tile {
    texture: egui::TextureHandle,
    /// Where it goes, as fractions of the screen.
    place: egui::Rect,
}

/// `img` cut into textures of at most `max` pixels a side.
fn tiles(ctx: &egui::Context, img: &egui::ColorImage, max: usize) -> Vec<Tile> {
    let [w, h] = img.resolution();
    let raw = img.as_raw();
    let max = max.max(1);
    let mut out = Vec::new();
    for y0 in (0..h).step_by(max) {
        for x0 in (0..w).step_by(max) {
            let (x1, y1) = ((x0 + max).min(w), (y0 + max).min(h));
            let mut bytes = Vec::with_capacity((x1 - x0) * (y1 - y0) * 4);
            for y in y0..y1 {
                bytes.extend_from_slice(&raw[(y * w + x0) * 4..(y * w + x1) * 4]);
            }
            let part = egui::ColorImage::from_rgba_premultiplied([x1 - x0, y1 - y0], &bytes);
            out.push(Tile {
                texture: ctx.load_texture(
                    format!("printer screen {x0} {y0}"),
                    part,
                    egui::TextureOptions::NEAREST,
                ),
                place: egui::Rect::from_min_max(
                    egui::pos2(x0 as f32 / w as f32, y0 as f32 / h as f32),
                    egui::pos2(x1 as f32 / w as f32, y1 as f32 / h as f32),
                ),
            });
        }
    }
    out
}

/// A print over USB in progress.
struct Running {
    name: String,
    control: Arc<Control>,
    shared: Arc<Mutex<Shared>>,
    job: Job<Result<Ended, String>>,
    started: Instant,
    /// Keeps the Mac and its screens awake while the print runs.
    _awake: KeepAwake,
}

/// The system's keep-awake tool, by absolute path so nothing on PATH
/// stands in.
#[cfg(not(windows))]
const CAFFEINATE: &str = "/usr/bin/caffeinate";

/// Keeps the computer and its screens awake (the printer's screen is one
/// of them: if it slept, the layers would not cure) until dropped, or
/// until the app ends. macOS and Windows.
struct KeepAwake(
    Option<std::process::Child>,
    // Held only for its drop, which lets the computer sleep again.
    #[cfg(windows)]
    #[allow(dead_code)]
    Option<rs_windows::Awake>,
);

impl KeepAwake {
    #[cfg(windows)]
    fn start() -> Self {
        if cfg!(test) {
            return Self(None, None);
        }
        Self(None, rs_windows::Awake::start().ok())
    }

    #[cfg(not(windows))]
    fn start() -> Self {
        if cfg!(test) || !cfg!(target_os = "macos") {
            return Self(None);
        }
        // -d screens, -i the computer, -u wakes a sleeping screen, -w ends
        // with this app.
        let child = std::process::Command::new(CAFFEINATE)
            .args(["-d", "-i", "-u", "-w", &std::process::id().to_string()])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn();
        Self(child.ok())
    }
}

impl Drop for KeepAwake {
    fn drop(&mut self) {
        if let Some(mut c) = self.0.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

/// What a confirmation will do.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Ask {
    /// Print the sliced plate.
    Plate,
    /// Print this CWS file.
    File(PathBuf),
    /// Stop the print.
    Stop,
}

#[derive(Default)]
pub struct UsbPrintUi {
    pub ports: Vec<rs_printer::serial::PortInfo>,
    looked: Option<Instant>,
    screens: Vec<ScreenInfo>,
    run: Option<Running>,
    ask: Option<Ask>,
    /// What the printer's screen shows while no print runs.
    pub showing: Option<Showing>,
    /// The screen mask's picture, by the readings it was drawn from.
    mask_texture: Option<(u64, egui::TextureHandle)>,
    /// The layer on the printer's screen, by its frame.
    texture: Option<(u64, Vec<Tile>)>,
    /// The last print's end, or why it could not start.
    pub status: Option<(String, bool)>,
    /// Stand-in printers' ports, listed with the real ones.
    #[cfg(test)]
    pub extra_ports: Vec<rs_printer::serial::PortInfo>,
}

/// A picture on the printer's screen while no print runs. The printer's
/// light stays off unless it is turned on at the printer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Showing {
    /// A frame and the screen's name, to check the screen chosen.
    Test,
    /// A spot in the middle of each area of the screen mask's grid, the
    /// area being measured larger, to place a UV meter on.
    Spots,
    /// The screen mask: how much light each part of the screen keeps.
    Mask,
    /// The whole screen clear (dimmed by the screen mask when it is on),
    /// cleaning the vat.
    Clean,
}

/// Fraction of an area's smaller side a measuring spot covers.
const SPOT: f32 = 0.3;
/// Fraction for the spot of the area being measured.
const SPOT_MEASURED: f32 = 0.6;
/// Widest picture of the mask drawn for the printer's screen: it is
/// smooth, so the screen's scaling loses nothing.
const MASK_PICTURE_WIDTH: u32 = 1024;

/// A spot in the middle of each area of a `cols` × `rows` grid over `r`.
fn draw_spots(p: &egui::Painter, r: egui::Rect, cols: u32, rows: u32, measured: usize) {
    let (w, h) = (r.width() / cols as f32, r.height() / rows as f32);
    for row in 0..rows {
        for col in 0..cols {
            let at = (row * cols + col) as usize;
            let side = w.min(h) * if at == measured { SPOT_MEASURED } else { SPOT };
            let centre = r.min + egui::vec2((col as f32 + 0.5) * w, (row as f32 + 0.5) * h);
            p.rect_filled(
                egui::Rect::from_center_size(centre, egui::vec2(side, side)),
                0.0,
                color::PRINTER_SCREEN_TEST,
            );
        }
    }
}

/// The screen mask's picture, drawn again when its readings change; None
/// when the readings are not valid.
fn mask_texture(
    slot: &mut Option<(u64, egui::TextureHandle)>,
    ctx: &egui::Context,
    mask: &rs_core::mask::LcdMask,
) -> Option<egui::TextureId> {
    if mask.validate().is_err() {
        *slot = None;
        return None;
    }
    let key = {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (mask.cols, mask.rows).hash(&mut h);
        for v in &mask.readings {
            v.to_bits().hash(&mut h);
        }
        h.finish()
    };
    if slot.as_ref().is_none_or(|(k, _)| *k != key) {
        let w = MASK_PICTURE_WIDTH;
        let h = (w * mask.rows / mask.cols).clamp(1, MASK_PICTURE_WIDTH);
        let grey = mask.screen(w, h);
        let img = egui::ColorImage::from_gray([w as usize, h as usize], &grey);
        *slot = Some((
            key,
            ctx.load_texture("screen mask", img, egui::TextureOptions::LINEAR),
        ));
    }
    slot.as_ref().map(|(_, t)| t.id())
}

/// The serial ports, looked for again, but not the one a print uses.
pub fn free_ports(app: &mut App) -> Vec<PathBuf> {
    look(app, true);
    let busy = printing(app).then(|| PathBuf::from(&app.settings.prefs.usb.port));
    // Tests never write to this computer's own devices.
    #[cfg(test)]
    let listed = &app.usb_print.extra_ports;
    #[cfg(not(test))]
    let listed = &app.usb_print.ports;
    listed
        .iter()
        .map(|p| p.path.clone())
        .filter(|p| Some(p) != busy.as_ref())
        .collect()
}

/// A print over USB is running.
pub fn printing(app: &App) -> bool {
    app.usb_print.run.is_some()
}

/// The print's state, for agents: None when none runs.
pub fn state(app: &App) -> Option<serde_json::Value> {
    let r = app.usb_print.run.as_ref()?;
    let s = lock(&r.shared).status.clone();
    let mut v = serde_json::json!({
        "file": r.name,
        "paused": r.control.paused(),
        "stopping": r.control.stopping(),
        "seconds": r.started.elapsed().as_secs(),
    });
    if let Some(s) = s {
        v["doing"] = serde_json::json!(doing(s.doing));
        v["layer"] = serde_json::json!(s.layer);
        v["layers"] = serde_json::json!(s.layers);
        v["waits_left_s"] = serde_json::json!(s.left_ms / 1000);
    }
    Some(v)
}

fn doing(d: Doing) -> &'static str {
    match d {
        Doing::Starting => "Connecting",
        Doing::Sending => "Sending G-code",
        Doing::Exposing => "Exposing",
        Doing::Waiting => "Waiting",
        Doing::Moving => "Moving",
        Doing::Paused => "Paused",
        Doing::Stopping => "Stopping",
    }
}

/// A layer image from the CWS file, ready for the screen.
fn layer_image(
    zip: &rs_mesh::zip::ZipArchive<'_>,
    slices: &[String],
    n: usize,
) -> Result<egui::ColorImage, String> {
    let name = slices
        .get(n)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| trf("The print file has no image for layer {}", &[&n]))?;
    let png = zip.read(name).map_err(|e| e.to_string())?;
    let img = image::load_from_memory(&png).map_err(|e| e.to_string())?;
    let size = [img.width() as usize, img.height() as usize];
    Ok(match img {
        image::DynamicImage::ImageLuma8(g) => egui::ColorImage::from_gray(size, g.as_raw()),
        other => egui::ColorImage::from_rgba_unmultiplied(size, other.to_rgba8().as_raw()),
    })
}

/// Hand an image to the screen and wait until it shows (or a while).
fn put_on_screen(shared: &Mutex<Shared>, ctx: &egui::Context, image: Option<egui::ColorImage>) {
    let frame = {
        let mut s = lock(shared);
        s.frame += 1;
        s.image = image;
        s.frame
    };
    ctx.request_repaint();
    let start = Instant::now();
    while start.elapsed() < SHOW_WAIT && lock(shared).painted < frame {
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Where the print's file comes from.
enum Source {
    Plate {
        goo: Vec<u8>,
        format: crate::print_files::Format,
        printer: Box<rs_core::PrinterProfile>,
    },
    File(PathBuf),
}

/// The CWS format for the plate: the printer's own if it prints CWS.
fn cws_format(app: &App) -> crate::print_files::Format {
    let own = crate::print_files::format_of(&app.printer);
    if own.ending == "cws" {
        own
    } else {
        crate::print_files::by_id("cws").unwrap_or(own)
    }
}

/// Start printing `ask` (Plate or File) over USB.
fn start(app: &mut App, ask: &Ask) {
    if printing(app) {
        return;
    }
    if crate::usb_control::connected(app) {
        app.usb_print.status = Some((
            tr("Disconnect the printer controls before printing: they hold the USB port").into(),
            true,
        ));
        return;
    }
    let link = app.settings.prefs.usb.clone();
    let (source, name) = match ask {
        Ask::Plate => {
            let Some(s) = &app.sliced else { return };
            let name = format!("{}.cws", crate::panels::print_stem(app));
            (
                Source::Plate {
                    goo: s.goo.to_vec(),
                    format: cws_format(app),
                    printer: Box::new(app.printer.clone()),
                },
                name,
            )
        }
        Ask::File(path) => (
            Source::File(path.clone()),
            path.file_name()
                .map_or_else(String::new, |n| n.to_string_lossy().into_owned()),
        ),
        Ask::Stop => return,
    };
    let stop_gcode = rs_formats::zips::stop_gcode(&app.printer.gcode);
    let control = Arc::new(Control::default());
    let shared = Arc::new(Mutex::new(Shared::default()));
    let (c, sh, ctx, file) = (
        Arc::clone(&control),
        Arc::clone(&shared),
        app.ctx.clone(),
        name.clone(),
    );
    app.usb_print.status = None;
    app.usb_print.showing = None;
    let job = Job::spawn_untracked("Printing over USB", &app.ctx, move |_| {
        print(source, &file, &link, &stop_gcode, &c, &sh, &ctx)
    })
    // The print has its own Stop; dropping the job never cuts the printer off.
    .finish_even_if_dropped();
    app.usb_print.run = Some(Running {
        name,
        control,
        shared,
        job,
        started: Instant::now(),
        _awake: KeepAwake::start(),
    });
}

/// The whole print, on its own thread.
fn print(
    source: Source,
    name: &str,
    link: &UsbLink,
    stop_gcode: &str,
    control: &Control,
    shared: &Mutex<Shared>,
    ctx: &egui::Context,
) -> Result<Ended, String> {
    let bytes = match source {
        Source::Plate {
            goo,
            format,
            printer,
        } => crate::print_files::bytes_as(format, Path::new(name), &goo, &printer, &|_| {})?
            .into_owned(),
        Source::File(path) => std::fs::read(&path)
            .map_err(|e| trf("Could not read {}: {}", &[&path.display(), &e]))?,
    };
    let cws = rs_formats::zips::read_cws(&bytes)
        .map_err(|e| trf("{} is not a CWS print file: {}", &[&name, &e]))?;
    let zip = rs_mesh::zip::ZipArchive::parse(&bytes).map_err(|e| e.to_string())?;
    let steps = usb::steps(&cws.gcode);
    if !steps.iter().any(|s| matches!(s, usb::Step::Show(Some(_)))) {
        return Err(trf("{} shows no layers", &[&name]));
    }
    let mut port = rs_printer::serial::SerialPort::open(Path::new(&link.port), link.speed)
        .map_err(|e| trf("Could not open the USB port {}: {}", &[&link.port, &e]))?;
    let mut screen = |layer: Option<usize>| {
        let image = match layer.map(|n| layer_image(&zip, &cws.slices, n)) {
            None => None,
            Some(Ok(img)) => Some(img),
            Some(Err(e)) => {
                // Never expose a layer that cannot be shown: stop instead.
                lock(shared).failed = Some(e);
                control.stop();
                None
            }
        };
        put_on_screen(shared, ctx, image);
    };
    let mut status = |s: &UsbStatus| {
        lock(shared).status = Some(s.clone());
        ctx.request_repaint();
    };
    let ended = usb::run(
        &mut port,
        &steps,
        &usb::stop_lines(stop_gcode),
        control,
        &mut screen,
        &mut status,
    );
    put_on_screen(shared, ctx, None);
    let failed = lock(shared).failed.take();
    match (ended, failed) {
        (_, Some(why)) => Err(trf("The print was stopped: {}", &[&why])),
        (Ok(e), None) => Ok(e),
        (Err(e), None) => Err(e.to_string()),
    }
}

/// Each frame: the print's end, the confirmation and the printer's
/// screen.
pub fn frame(app: &mut App, ctx: &egui::Context) {
    let ended = app.usb_print.run.as_mut().and_then(|r| {
        let out = r.job.poll();
        r.job.is_finished().then(|| {
            (
                r.name.clone(),
                out.unwrap_or_else(|| Err(tr("The print stopped unexpectedly").to_string())),
            )
        })
    });
    if let Some((name, result)) = ended {
        app.usb_print.run = None;
        app.usb_print.texture = None;
        finished(app, &name, result);
    }
    confirm(app, ctx);
    printer_screen(app, ctx);
    if printing(app) {
        // Keep the progress and the time current.
        ctx.request_repaint_after(Duration::from_millis(500));
    }
}

/// Say how the print ended, and note it in the journal.
fn finished(app: &mut App, name: &str, result: Result<Ended, String>) {
    let shown = match result {
        Ok(Ended::Finished) => {
            let place = app.settings.prefs.usb.port.clone();
            crate::journal::record(app, name, &place);
            (trf("{} has finished printing", &[&name]), false)
        }
        Ok(Ended::Stopped) => (trf("{} was stopped", &[&name]), false),
        Err(e) => (e, true),
    };
    // Told as a network printer's end is: in the status line and, if
    // allowed, as a notification.
    app.printer_ui.ended = Some(shown.clone());
    app.usb_print.status = Some(shown);
}

/// The confirmation before a print starts or stops.
fn confirm(app: &mut App, ctx: &egui::Context) {
    let Some(ask) = app.usb_print.ask.clone() else {
        return;
    };
    let question = match &ask {
        Ask::Plate | Ask::File(_) => tr(
            "Start printing over USB? The printer will move and its light will turn on. \
             Keep this app open until the print has finished.",
        ),
        Ask::Stop => tr("Stop the print over USB? It cannot be resumed."),
    };
    let mut answer = None;
    egui::Window::new(tr("Confirm"))
        .id(egui::Id::unique("usb print confirm"))
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        .show(ctx, |ui| {
            ui.label(question);
            if let Ask::File(p) = &ask {
                ui.label(Text::help(p.display().to_string()));
            }
            ui.horizontal(|ui| {
                if Button::new("Cancel").show(ui).clicked() {
                    answer = Some(false);
                }
                let yes = if ask == Ask::Stop {
                    "Stop printing"
                } else {
                    "Start printing"
                };
                if Button::words(Text::strong(tr(yes))).show(ui).clicked() {
                    answer = Some(true);
                }
            });
        });
    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        answer = Some(false);
    }
    match answer {
        Some(true) => {
            app.usb_print.ask = None;
            if ask == Ask::Stop {
                if let Some(r) = &app.usb_print.run {
                    r.control.stop();
                }
            } else {
                start(app, &ask);
            }
        }
        Some(false) => app.usb_print.ask = None,
        None => {}
    }
}

/// The printer's screen: a borderless full-screen window on the chosen
/// display, black except for the layer being exposed (or the test image).
fn printer_screen(app: &mut App, ctx: &egui::Context) {
    let u = &mut app.usb_print;
    let Some(index) = app.settings.prefs.usb.screen else {
        u.showing = None;
        return;
    };
    let shared = u.run.as_ref().map(|r| Arc::clone(&r.shared));
    if shared.is_none() && u.showing.is_none() {
        return;
    }
    // Take a new layer from the print.
    if let Some(sh) = &shared {
        let mut s = lock(sh);
        let changed = u.texture.as_ref().is_none_or(|(f, _)| *f != s.frame);
        if changed {
            let max = ctx.input(|i| i.max_texture_side);
            let tex = s
                .image
                .take()
                .map(|img| tiles(ctx, &img, max))
                .unwrap_or_default();
            u.texture = Some((s.frame, tex));
        }
    }
    let frame = u.texture.as_ref().map_or(0, |(f, _)| *f);
    let shown: Vec<(egui::TextureId, egui::Rect)> = u
        .texture
        .as_ref()
        .map(|(_, t)| t.iter().map(|t| (t.texture.id(), t.place)).collect())
        .unwrap_or_default();
    let showing = if shared.is_none() { u.showing } else { None };
    let mask = &app.printer.lcd_mask;
    let spots = (showing == Some(Showing::Spots)).then(|| {
        (
            mask.cols,
            mask.rows,
            app.mask_measure
                .cell
                .min(mask.readings.len().saturating_sub(1)),
        )
    });
    let clean = showing == Some(Showing::Clean);
    let mask_picture = if showing == Some(Showing::Mask) || (clean && mask.enabled) {
        mask_texture(&mut u.mask_texture, ctx, mask)
    } else {
        u.mask_texture = None;
        None
    };
    let label = u
        .screens
        .iter()
        .find(|s| s.index == index)
        .map_or_else(|| trf("Screen {}", &[&(index + 1)]), |s| s.label.clone());
    let mut hide_test = false;
    ctx.show_viewport_immediate(
        egui::ViewportId::from_hash_of("printer screen"),
        egui::ViewportBuilder::default()
            .with_title(tr("Printer screen"))
            .with_decorations(false)
            .with_monitor(index),
        |ui, _| {
            egui::CentralPanel::default()
                .frame(Surface::plain().fill(color::PRINTER_SCREEN_DARK))
                .show(ui, |ui| {
                    let r = ui.max_rect();
                    let p = ui.painter();
                    let uv = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
                    for (id, place) in &shown {
                        let to = egui::Rect::from_min_max(
                            r.lerp_inside(place.min.to_vec2()),
                            r.lerp_inside(place.max.to_vec2()),
                        );
                        p.image(*id, to, uv, color::PRINTER_SCREEN_LAYER_TINT);
                    }
                    if let Some(id) = mask_picture {
                        p.image(id, r, uv, color::PRINTER_SCREEN_LAYER_TINT);
                    } else if clean {
                        p.rect_filled(r, 0.0, color::PRINTER_SCREEN_CLEAR);
                    }
                    if let Some((cols, rows, cell)) = spots {
                        draw_spots(p, r, cols, rows, cell);
                    }
                    if shown.is_empty() && showing == Some(Showing::Test) {
                        p.rect_stroke(
                            r.shrink(8.0),
                            0.0,
                            egui::Stroke::new(4.0, color::PRINTER_SCREEN_TEST),
                            egui::StrokeKind::Inside,
                        );
                        p.text(
                            r.center(),
                            egui::Align2::CENTER_CENTER,
                            format!("OffGrid Slicer\n{label}"),
                            egui::FontId::proportional(48.0),
                            color::PRINTER_SCREEN_TEST,
                        );
                    }
                });
            // Escape takes the picture away; a print's screen stays.
            if showing.is_some() && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                hide_test = true;
            }
        },
    );
    if let Some(sh) = &shared {
        lock(sh).painted = frame;
    }
    if hide_test {
        app.usb_print.showing = None;
    }
}

/// Look for USB ports and screens again, at most every few seconds.
fn look(app: &mut App, now: bool) {
    let u = &mut app.usb_print;
    if now || u.looked.is_none_or(|t| t.elapsed() >= LOOK_EVERY) {
        u.ports = rs_printer::serial::ports();
        #[cfg(test)]
        u.ports.extend(u.extra_ports.iter().cloned());
        u.screens = screens();
        u.looked = Some(Instant::now());
    }
}

/// Choose a CWS file to print over USB.
fn choose_file(app: &mut App) {
    crate::file_window::ask(
        &mut app.file_window,
        rfd::AsyncFileDialog::new()
            .set_title(tr("CWS file to print over USB"))
            .add_filter("CWS", &["cws"]),
        crate::file_window::Pick::File,
        |app, _, mut d| app.usb_print.ask = Some(Ask::File(d.remove(0))),
    );
}

/// The print's progress, Pause and Stop; in the section and on the Export
/// panel.
fn progress(app: &mut App, ui: &mut egui::Ui) {
    let Some(r) = &app.usb_print.run else {
        return;
    };
    let s = lock(&r.shared).status.clone();
    let paused = r.control.paused();
    let stopping = r.control.stopping();
    ui.label(Text::strong(trf("Printing {} over USB", &[&r.name])));
    if let Some(s) = &s {
        let fraction = if s.layers == 0 {
            0.0
        } else {
            s.layer as f32 / s.layers as f32
        };
        let mut text = trf("Layer {} of {}", &[&s.layer, &s.layers]);
        text.push_str(" · ");
        text.push_str(tr(doing(s.doing)));
        if s.left_ms > 0 {
            text.push_str(" · ");
            text.push_str(&trf(
                "about {} left",
                &[&theme::duration(s.left_ms as f64 / 1000.0)],
            ));
        }
        theme::progress(
            ui,
            egui::ProgressBar::new(fraction)
                .fill(color::progress_fill())
                .text(text),
        );
    } else {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label(tr("Preparing the print"));
        });
    }
    ui.horizontal(|ui| {
        let pause = if paused { "Resume" } else { "Pause" };
        if Button::new(pause)
            .enabled(!stopping)
            .show(ui)
            .on_hover_text(tr("A pause waits before the next layer, never during one"))
            .clicked()
            && let Some(r) = &app.usb_print.run
        {
            r.control.set_paused(!paused);
        }
        if Button::new("Stop…")
            .icon(Icon::Stop)
            .enabled(!stopping)
            .show(ui)
            .clicked()
        {
            app.usb_print.ask = Some(Ask::Stop);
        }
    });
}

/// The Print over USB button on the Export panel.
pub fn print_button(app: &mut App, ui: &mut egui::Ui, fresh: bool) {
    if !app.settings.prefs.usb.ready() {
        return;
    }
    if printing(app) {
        progress(app, ui);
        return;
    }
    let controls = crate::usb_control::connected(app);
    if Button::new("Print over USB…")
        .icon(Icon::Usb)
        .primary()
        .wide()
        .enabled(fresh && !controls)
        .show(ui)
        .on_hover_text(tr(
            "Prints the plate on the USB printer set up in the 3D Printer tab",
        ))
        .on_disabled_hover_text(tr(
            "Disconnect the printer controls in the 3D Printer tab first",
        ))
        .clicked()
    {
        app.usb_print.ask = Some(Ask::Plate);
    }
}

/// The Print over USB section of the 3D Printer tab.
pub fn section(app: &mut App, ui: &mut egui::Ui) {
    look(app, false);
    let mut changed = false;
    theme::section(ui, "Print over USB", |ui| {
        ui.label(Text::muted(tr(
            "For printers the computer drives, such as the Wanhao D7: the USB cable \
                 carries the printer's G-code and its screen is plugged in as a second \
                 display. Keep this app open while it prints.",
        )));
        let busy = printing(app);
        let ports = app.usb_print.ports.clone();
        let screens = app.usb_print.screens.clone();
        let link = &mut app.settings.prefs.usb;
        ui.add_enabled_ui(!busy, |ui| {
            theme::field_row(ui, "USB port", |ui, name| {
                let shown = if link.port.is_empty() {
                    tr("None").to_string()
                } else {
                    Path::new(&link.port)
                        .file_name()
                        .map_or_else(|| link.port.clone(), |n| n.to_string_lossy().into_owned())
                };
                Select::new("usb print port")
                    .width(rows::wide_w(ui))
                    .selected_text(shown)
                    .show(ui, |ui| {
                        changed |= crate::menus::option_value(
                            ui,
                            &mut link.port,
                            String::new(),
                            tr("None"),
                        )
                        .changed();
                        for p in &ports {
                            let path = p.path.to_string_lossy().into_owned();
                            changed |=
                                crate::menus::option_value(ui, &mut link.port, path, &p.name)
                                    .changed();
                        }
                    })
                    .response
                    .labelled_by(name);
            });
            if ports.is_empty() {
                rows::note(
                    ui,
                    "No USB printer port found: plug the printer in and turn it on.",
                );
            }
            theme::field_row(ui, "Speed", |ui, name| {
                Select::new("usb print speed")
                    .width(rows::wide_w(ui))
                    .selected_text(trf("{} baud", &[&link.speed]))
                    .show(ui, |ui| {
                        for s in rs_printer::serial::SPEEDS {
                            changed |= crate::menus::option_value(
                                ui,
                                &mut link.speed,
                                s,
                                trf("{} baud", &[&s]),
                            )
                            .changed();
                        }
                    })
                    .response
                    .labelled_by(name);
            });
            theme::field_row(ui, "Printer screen", |ui, name| {
                let shown = link.screen.map_or_else(
                    || tr("None").to_string(),
                    |i| {
                        screens
                            .iter()
                            .find(|s| s.index == i)
                            .map_or_else(|| trf("Screen {}", &[&(i + 1)]), |s| s.label.clone())
                    },
                );
                Select::new("usb print screen")
                    .width(rows::wide_w(ui))
                    .selected_text(shown)
                    .show(ui, |ui| {
                        changed |=
                            crate::menus::option_value(ui, &mut link.screen, None, tr("None"))
                                .changed();
                        for s in &screens {
                            changed |= crate::menus::option_value(
                                ui,
                                &mut link.screen,
                                Some(s.index),
                                &s.label,
                            )
                            .changed();
                        }
                    })
                    .response
                    .labelled_by(name);
            });
        });
        let has_screen = app.settings.prefs.usb.screen.is_some();
        ui.horizontal_wrapped(|ui| {
            let test = app.usb_print.showing == Some(Showing::Test);
            let text = if test {
                "Hide the test image"
            } else {
                "Show a test image on it"
            };
            if Button::new(text)
                .enabled(has_screen && !busy)
                .show(ui)
                .on_hover_text(tr(
                    "Shows a frame and the screen's name on the printer's screen, to check \
                     the choice. The printer's light stays off.",
                ))
                .clicked()
            {
                app.usb_print.showing = (!test).then_some(Showing::Test);
            }
            if Button::new("Print a CWS file over USB…")
                .icon(Icon::Usb)
                .enabled(
                    app.settings.prefs.usb.ready() && !busy && !crate::usb_control::connected(app),
                )
                .show(ui)
                .clicked()
            {
                choose_file(app);
            }
            if Button::new("Look again")
                .icon(Icon::Refresh)
                .show(ui)
                .on_hover_text(tr("Look for USB ports and screens again"))
                .clicked()
            {
                look(app, true);
            }
        });
        progress(app, ui);
        if let Some((text, failed)) = &app.usb_print.status {
            let colour = if *failed { color::error() } else { color::ok() };
            ui.label(Text::tinted(text, colour));
        }
        crate::usb_control::section(app, ui);
    });
    if changed {
        app.settings.mark_prefs();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn large_layers_are_shown_in_tiles_pixel_for_pixel() {
        let ctx = egui::Context::default();
        let grey: Vec<u8> = (0..15).collect();
        let img = egui::ColorImage::from_gray([5, 3], &grey);
        let t = tiles(&ctx, &img, 2);
        assert_eq!(t.len(), 6, "3 across, 2 down");
        let sizes: Vec<[usize; 2]> = t.iter().map(|t| t.texture.resolution()).collect();
        assert_eq!(sizes, [[2, 2], [2, 2], [1, 2], [2, 1], [2, 1], [1, 1]]);
        let last = t.last().unwrap().place;
        assert_eq!(
            (last.min.x, last.min.y, last.max.x, last.max.y),
            (0.8, 2.0 / 3.0, 1.0, 1.0)
        );
        assert_eq!(tiles(&ctx, &img, 4096).len(), 1);
    }
}
