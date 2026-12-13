//! Controlling a USB printer by hand, between prints: moving the
//! platform, its light, cleaning the vat, stirring the resin, a levelling
//! guide and a G-code console. The port stays open while connected (many
//! boards restart when it opens), on a thread that sends one line at a
//! time and waits for the printer's answer.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use eframe::egui;
use rs_printer::usb::Link;

use crate::app::App;
use crate::i18n::{tr, trf};
use crate::theme;
use crate::ui_kit::tokens::color;
use crate::ui_kit::tokens::space;
use crate::ui_kit::{Button, Surface, Text, TextField};
use crate::usb_print::Showing;

/// The light's G-code, as the built-in print G-code turns it on and off.
const LIGHT_ON: &str = "M106 S255";
const LIGHT_OFF: &str = "M106 S0";
const HOME: &str = "G28 Z";
/// Speed of moves by hand, mm/min.
const MOVE_FEED: u32 = 600;
/// Longest wait for the printer's answer to a line (homing from the top
/// of a slow printer takes a while).
const ANSWER_WAIT: Duration = Duration::from_secs(180);
/// Lines of the console kept.
const LOG_LINES: usize = 300;
/// Times offered for cleaning the vat, seconds.
pub const CLEAN_SECONDS: [u32; 3] = [15, 30, 45];
/// Moves by hand, millimetres.
const STEPS_MM: [f64; 3] = [10.0, 1.0, 0.1];

#[derive(Default)]
pub struct UsbControl {
    conn: Option<Conn>,
    /// The console's line being typed.
    pub input: String,
    /// The light was turned on from here and not turned off since.
    pub light_on: bool,
    /// The vat is being cleaned until then, for so many seconds.
    pub(crate) cleaning: Option<(Instant, u32)>,
    /// The levelling guide's step, 1 or 2.
    pub level_step: Option<u8>,
    /// The last connection's end, or why it could not be made.
    pub status: Option<(String, bool)>,
}

struct Conn {
    port: String,
    tx: Sender<Vec<String>>,
    shared: Arc<Mutex<Shared>>,
}

#[derive(Default)]
struct Shared {
    log: VecDeque<String>,
    /// Commands sent here and not yet finished.
    waiting: usize,
    /// The printer has greeted.
    ready: bool,
    /// The thread has ended: the port is closed.
    closed: Option<Result<(), String>>,
}

fn lock(s: &Mutex<Shared>) -> std::sync::MutexGuard<'_, Shared> {
    s.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Shared {
    fn note(&mut self, line: String) {
        if self.log.len() >= LOG_LINES {
            self.log.pop_front();
        }
        self.log.push_back(line);
    }
}

/// Connected (or connecting) to the printer.
pub fn connected(app: &App) -> bool {
    app.usb_control.conn.is_some()
}

/// The vat is being cleaned.
pub fn cleaning(app: &App) -> bool {
    app.usb_control.cleaning.is_some()
}

/// The controls, for agents: None when not connected.
pub fn state(app: &App) -> Option<serde_json::Value> {
    let u = &app.usb_control;
    let c = u.conn.as_ref()?;
    let s = lock(&c.shared);
    let tail: Vec<&String> = s.log.iter().rev().take(20).rev().collect();
    Some(serde_json::json!({
        "port": c.port,
        "ready": s.ready,
        "busy": s.waiting > 0,
        "light_on": u.light_on,
        "cleaning_s_left": u.cleaning.map(|(end, _)| end.saturating_duration_since(Instant::now()).as_secs_f64().ceil()),
        "level_step": u.level_step,
        "console": tail,
    }))
}

/// Open the printer's port and keep it open.
fn connect(app: &mut App) {
    let link = app.settings.prefs.usb.clone();
    let shared = Arc::new(Mutex::new(Shared::default()));
    let (tx, rx) = channel();
    let (sh, ctx) = (Arc::clone(&shared), app.ctx.clone());
    let path = PathBuf::from(&link.port);
    let started = std::thread::Builder::new()
        .name("USB printer controls".into())
        .spawn(move || {
            let end = talk(&path, link.speed, &rx, &sh, &ctx);
            lock(&sh).closed = Some(end);
            ctx.request_repaint();
        });
    if let Err(e) = started {
        app.usb_control.status = Some((e.to_string(), true));
        return;
    }
    app.usb_control.status = None;
    app.usb_control.conn = Some(Conn {
        port: app.settings.prefs.usb.port.clone(),
        tx,
        shared,
    });
}

/// The connection's thread: open, let the printer greet, then send each
/// command's lines in turn until the app lets go.
fn talk(
    path: &std::path::Path,
    speed: u32,
    rx: &Receiver<Vec<String>>,
    shared: &Mutex<Shared>,
    ctx: &egui::Context,
) -> Result<(), String> {
    let heard = |l: &str| {
        lock(shared).note(format!("< {l}"));
        ctx.request_repaint();
    };
    let port = rs_printer::serial::SerialPort::open(path, speed)
        .map_err(|e| trf("Could not open {}: {}", &[&path.display(), &e]))?;
    let mut link = Link::new(port, &mut |l| heard(l)).map_err(|e| e.to_string())?;
    lock(shared).ready = true;
    ctx.request_repaint();
    loop {
        match rx.recv_timeout(Duration::from_millis(200)) {
            Ok(lines) => {
                for line in &lines {
                    lock(shared).note(format!("> {line}"));
                    ctx.request_repaint();
                    if let Err(e) = link.send(line, ANSWER_WAIT, &mut |l| heard(l)) {
                        lock(shared).note(format!("! {e}"));
                        break;
                    }
                }
                lock(shared).waiting -= 1;
                ctx.request_repaint();
            }
            Err(RecvTimeoutError::Timeout) => {
                link.listen(&mut |l| heard(l)).map_err(|e| e.to_string())?;
            }
            // Let go of: the lines already sent here have been sent.
            Err(RecvTimeoutError::Disconnected) => return Ok(()),
        }
    }
}

/// Send G-code lines to the connected printer, in order.
fn send(app: &mut App, lines: &[&str]) {
    let Some(c) = &app.usb_control.conn else {
        return;
    };
    lock(&c.shared).waiting += 1;
    if c.tx
        .send(lines.iter().map(|l| l.to_string()).collect())
        .is_err()
    {
        lock(&c.shared).waiting -= 1;
    }
    for l in lines {
        match *l {
            LIGHT_ON => app.usb_control.light_on = true,
            LIGHT_OFF => app.usb_control.light_on = false,
            _ => {}
        }
    }
}

/// Close the port, turning the light off first if it is on.
pub fn disconnect(app: &mut App) {
    stop_cleaning(app);
    if app.usb_control.light_on {
        send(app, &[LIGHT_OFF]);
    }
    app.usb_control.level_step = None;
    app.usb_control.conn = None;
}

fn clean(app: &mut App, seconds: u32) {
    app.usb_print.showing = Some(Showing::Clean);
    send(app, &[LIGHT_ON]);
    app.usb_control.cleaning = Some((
        Instant::now() + Duration::from_secs(u64::from(seconds)),
        seconds,
    ));
}

fn stop_cleaning(app: &mut App) {
    if app.usb_control.cleaning.take().is_some() {
        send(app, &[LIGHT_OFF]);
        if app.usb_print.showing == Some(Showing::Clean) {
            app.usb_print.showing = None;
        }
    }
}

/// Each frame: end the cleaning on time, and notice a connection that
/// ended.
pub fn frame(app: &mut App, ctx: &egui::Context) {
    if let Some((end, _)) = app.usb_control.cleaning {
        // The picture was taken away (Escape on the printer's screen).
        if Instant::now() >= end || app.usb_print.showing != Some(Showing::Clean) {
            stop_cleaning(app);
        } else {
            ctx.request_repaint_after(Duration::from_millis(200));
        }
    }
    let closed = app
        .usb_control
        .conn
        .as_ref()
        .and_then(|c| lock(&c.shared).closed.clone());
    if let Some(end) = closed {
        let u = &mut app.usb_control;
        u.conn = None;
        u.cleaning = None;
        u.light_on = false;
        u.level_step = None;
        u.status = Some(match end {
            Ok(()) => (tr("Disconnected").into(), false),
            Err(e) => (
                trf("The USB connection to the printer ended: {}", &[&e]),
                true,
            ),
        });
    }
}

/// "Control the printer", in the Print over USB section.
pub fn section(app: &mut App, ui: &mut egui::Ui) {
    let printing = crate::usb_print::printing(app);
    let port_chosen = !app.settings.prefs.usb.port.is_empty();
    ui.add_space(space::SECTION_GAP);
    theme::section_title(
        ui,
        tr("Control the printer"),
        Some(crate::icons::Icon::Printer),
    );
    let (ready, busy, log) = match &app.usb_control.conn {
        Some(c) => {
            let s = lock(&c.shared);
            (s.ready, s.waiting > 0, Some(s.log.clone()))
        }
        None => (false, false, None),
    };
    ui.horizontal_wrapped(|ui| {
        if log.is_none() {
            if Button::new("Connect to the USB printer")
                .enabled(port_chosen && !printing)
                .show(ui)
                .on_hover_text(tr(
                    "Opens the printer's USB port to move the platform, turn the light on \
                     and off, clean the vat or send G-code",
                ))
                .on_disabled_hover_text(tr(
                    "Choose the USB port first; the controls are not used while printing",
                ))
                .clicked()
            {
                connect(app);
            }
        } else {
            if Button::new("Disconnect the USB printer").show(ui).clicked() {
                disconnect(app);
            }
            if ready {
                ui.label(Text::ok(tr("Connected")));
            } else {
                ui.spinner();
                ui.label(tr("Connecting…"));
            }
            if busy {
                ui.spinner();
            }
        }
        if let Some((text, failed)) = &app.usb_control.status {
            let colour = if *failed {
                color::error()
            } else {
                color::muted()
            };
            ui.label(Text::tinted(text, colour));
        }
    });
    let Some(log) = log else {
        return;
    };
    ui.add_enabled_ui(ready, |ui| {
        moves(app, ui);
        light_and_vat(app, ui);
        level_guide(app, ui);
        console(app, ui, &log);
    });
}

fn moves(app: &mut App, ui: &mut egui::Ui) {
    ui.horizontal_wrapped(|ui| {
        ui.label(tr("Platform"));
        if Button::new("Home")
            .show(ui)
            .on_hover_text(tr("Moves the platform down to its home at the bottom"))
            .clicked()
        {
            send(app, &[HOME]);
        }
        let ups = STEPS_MM.iter().copied();
        let downs = STEPS_MM.iter().rev().map(|d| -*d);
        for d in ups.chain(downs) {
            let name = if d > 0.0 {
                trf("Up {} mm", &[&d])
            } else {
                trf("Down {} mm", &[&-d])
            };
            if Button::words(name).show(ui).clicked() {
                let g = format!("G1 Z{d} F{MOVE_FEED}");
                send(app, &["G91", &g, "G90"]);
            }
        }
        if Button::new("Stir the resin")
            .show(ui)
            .on_hover_text(tr(
                "Moves the platform up 5 mm and back down four times, from where it is",
            ))
            .clicked()
        {
            let up = format!("G1 Z5 F{MOVE_FEED}");
            let down = format!("G1 Z-5 F{MOVE_FEED}");
            let mut lines = vec!["G91"];
            for _ in 0..4 {
                lines.push(&up);
                lines.push(&down);
            }
            lines.push("G90");
            send(app, &lines);
        }
    });
}

fn light_and_vat(app: &mut App, ui: &mut egui::Ui) {
    ui.horizontal_wrapped(|ui| {
        ui.label(tr("Light"));
        let on = app.usb_control.light_on;
        if Button::new(if on { "Light off" } else { "Light on" })
            .enabled(!cleaning(app))
            .show(ui)
            .on_hover_text(tr(
                "The light cures only where the printer's screen is clear: it shows \
                 nothing unless a picture is on it",
            ))
            .clicked()
        {
            send(app, &[if on { LIGHT_OFF } else { LIGHT_ON }]);
        }
    });
    ui.horizontal_wrapped(|ui| {
        ui.label(tr("Clean the vat"));
        let has_screen = app.settings.prefs.usb.screen.is_some();
        if let Some((end, seconds)) = app.usb_control.cleaning {
            let left = end.saturating_duration_since(Instant::now()).as_secs_f32();
            theme::progress(
                ui,
                egui::ProgressBar::new(1.0 - left / seconds as f32)
                    .fill(color::progress_fill())
                    .desired_width(160.0)
                    .text(trf("{} s left", &[&left.ceil()])),
            );
            if Button::new("Stop cleaning").show(ui).clicked() {
                stop_cleaning(app);
            }
        } else {
            for s in CLEAN_SECONDS {
                if Button::words(trf("{} s", &[&s]))
                    .enabled(has_screen)
                    .show(ui)
                    .on_hover_text(tr(
                        "Cures a thin film over the whole screen that catches the bits left \
                         in the vat: lift it out afterwards. The screen mask is used if it is on.",
                    ))
                    .on_disabled_hover_text(tr("Choose the printer's screen first"))
                    .clicked()
                {
                    clean(app, s);
                }
            }
        }
    });
}

fn level_guide(app: &mut App, ui: &mut egui::Ui) {
    match app.usb_control.level_step {
        None => {
            if Button::new("Level the platform…").show(ui).clicked() {
                app.usb_control.level_step = Some(1);
            }
        }
        Some(1) => {
            ui.label(tr(
                "1. Loosen the platform's screws so it can tilt freely, and take the vat \
                 out. Then click Next: the platform moves down to its home.",
            ));
            ui.horizontal(|ui| {
                if Button::new("Cancel").show(ui).clicked() {
                    app.usb_control.level_step = None;
                }
                if Button::new("Next").show(ui).clicked() {
                    send(app, &[HOME]);
                    app.usb_control.level_step = Some(2);
                }
            });
        }
        Some(_) => {
            ui.label(tr(
                "2. Once it has stopped, press the platform flat on the screen with one hand \
                 and tighten its screws with the other.",
            ));
            if Button::new("Done").show(ui).clicked() {
                app.usb_control.level_step = None;
            }
        }
    }
}

fn console(app: &mut App, ui: &mut egui::Ui, log: &VecDeque<String>) {
    ui.label(tr("G-code console"));
    Surface::plain()
        .fill(ui.visuals().extreme_bg_color)
        .inner_margin(4.0)
        .show(ui, |ui| {
            egui::ScrollArea::vertical()
                .id_salt("usb console")
                .max_height(140.0)
                .stick_to_bottom(true)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    for l in log {
                        ui.label(Text::body(l).small());
                    }
                });
        });
    ui.horizontal(|ui| {
        let field = TextField::new(&mut app.usb_control.input)
            .hint("G-code to send")
            .width(220.0)
            .show(ui);
        let field = field.accessible_name(tr("G-code to send"));
        let entered = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        if Button::new("Send").show(ui).clicked() || entered {
            let line = std::mem::take(&mut app.usb_control.input);
            let line = line.trim();
            if !line.is_empty() {
                send(app, &[line]);
            }
            if entered {
                field.request_focus();
            }
        }
    });
}
