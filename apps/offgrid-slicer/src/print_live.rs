//! The Now printing view. While the network printer prints, the printer
//! screen's big area (where the other screens show the 3-D view) shows the
//! print: a big picture of what is printing, the printer's live camera
//! (started by itself), the stage, layer N of M, how much is done, the
//! time gone and left, and Pause, Resume and Stop. When the print ends it
//! says how ("Finished · 2 h 14 m", "Stopped"), with a way to its
//! time-lapse, then the screen goes back to the 3-D view.
//!
//! Pause and Resume are sent at once; Stop asks first, as it cannot be
//! undone. Each button says while it waits for the printer and what came
//! of it. An agent sees the same through `get_state` and acts through the
//! `print_control` tool (Stop only with `confirm: true`).

use std::time::{Duration, Instant};

use eframe::egui::{self, Color32};
use rs_printer::{HistoryDetail, PrintInfo, PrintState, PrinterStatus};
use serde_json::{Value, json};

use crate::i18n::{tr, trf};
use crate::icons::Icon;
use crate::jobs::Job;
use crate::printer_thumbs::{Fetch, Source};
use crate::printer_ui::{Control, PrinterUi};
use crate::theme;
use crate::ui_kit::tokens::color::{self, Status};
use crate::ui_kit::tokens::{radius, size, space, text};
use crate::ui_kit::{Button, Chip, Look, Text};

/// How long the summary of an ended print stays before the screen goes
/// back to the 3-D view (Done goes back at once).
pub const SUMMARY_FOR: Duration = Duration::from_secs(5 * 60);
/// How long a sent command waits for the printer to report it took.
pub const WAIT_FOR: Duration = Duration::from_secs(45);
/// Below this width the picture and the camera stand one over the other.
const SIDE_BY_SIDE_W: f32 = 560.0;
/// The tallest the picture and the camera are drawn.
const MEDIA_MAX_H: f32 = 420.0;
/// The tiles are never shorter than this.
const MEDIA_MIN_H: f32 = 64.0;
/// The page's height besides the tiles: the heading, the figures and the
/// bar, the buttons, and the gaps between.
const REST_H: f32 = 200.0;
/// Under a tile narrower than this, the camera's buttons are icons.
const CAMERA_WORDS_W: f32 = 260.0;
/// The camera's buttons and line under its tile.
const CAMERA_ROW_H: f32 = 44.0;

/// A print control sent from the view.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    Pause,
    Resume,
    Stop,
}

impl Command {
    pub fn name(self) -> &'static str {
        match self {
            Self::Pause => "pause",
            Self::Resume => "resume",
            Self::Stop => "stop",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "pause" => Some(Self::Pause),
            "resume" => Some(Self::Resume),
            "stop" => Some(Self::Stop),
            _ => None,
        }
    }

    pub fn control(self) -> Control {
        match self {
            Self::Pause => Control::Pause,
            Self::Resume => Control::Resume,
            Self::Stop => Control::Stop,
        }
    }

    pub fn of(control: &Control) -> Option<Self> {
        match control {
            Control::Pause => Some(Self::Pause),
            Control::Resume => Some(Self::Resume),
            Control::Stop => Some(Self::Stop),
            _ => None,
        }
    }

    /// The button's words while it waits for the printer.
    fn waiting_words(self) -> &'static str {
        match self {
            Self::Pause => "Pausing…",
            Self::Resume => "Resuming…",
            Self::Stop => "Stopping…",
        }
    }

    /// Whether `status` shows the command took.
    fn took(self, status: &PrinterStatus) -> bool {
        let state = stage_of(status);
        match self {
            Self::Pause => state == Some(PrintState::Paused),
            Self::Resume => {
                status.is_printing()
                    && !matches!(state, Some(PrintState::Paused | PrintState::Pausing))
            }
            Self::Stop => {
                !status.is_printing()
                    || matches!(state, Some(PrintState::Stopping | PrintState::Stopped))
            }
        }
    }
}

/// Where a sent command is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Sent {
    /// On its way to the printer.
    Sending,
    /// The printer took it; its status has not shown it yet.
    Waiting(Instant),
}

/// How an ended print ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Finished,
    Stopped,
    /// It stopped printing without saying it finished or was stopped.
    Ended,
}

impl Outcome {
    pub fn name(self) -> &'static str {
        match self {
            Self::Finished => "finished",
            Self::Stopped => "stopped",
            Self::Ended => "ended",
        }
    }
}

/// A print that just ended, for its summary.
#[derive(Debug, Clone)]
pub struct Ended {
    pub file: String,
    pub task_id: Option<String>,
    pub outcome: Outcome,
    /// How long it ran, by the printer's own count.
    pub took_s: Option<f64>,
    /// The layer it got to, of how many.
    pub layer: Option<i64>,
    pub total_layers: Option<i64>,
    pub at: Instant,
}

/// Its time-lapse, as the history tells it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TimeLapse {
    /// The video is on the printer, at this path.
    Ready(String),
    /// The printer is still making it.
    Making,
    None,
}

/// A decoded picture: its size and RGBA.
type Rgba = ([usize; 2], Vec<u8>);

/// The big picture of what is printing.
#[derive(Default)]
struct Picture {
    /// The file it is of.
    file: Option<String>,
    texture: Option<egui::TextureHandle>,
    job: Option<Job<Option<Rgba>>>,
    /// Every source has been tried.
    done: bool,
}

/// The view's state, kept by the printer screen.
#[derive(Default)]
pub struct Live {
    pub ended: Option<Ended>,
    sent: Option<(Command, Sent)>,
    /// What came of the last command: its words, and whether it failed.
    pub note: Option<(String, bool)>,
    /// The print the camera was switched on for (once a print: Stop
    /// camera keeps it off).
    camera_for: Option<String>,
    picture: Picture,
    /// The last report of the running print, for its summary.
    last: Option<PrintInfo>,
    /// Where the view was drawn last.
    pub rect: Option<egui::Rect>,
    /// The page's height besides the pictures, as last drawn (0 before
    /// the first): the pictures take what is left of the window.
    rest_h: f32,
}

impl Live {
    /// A new status came: note a print that ended, and the end of a
    /// command waiting for it. True when a print ended.
    pub fn on_status(&mut self, prev: Option<&PrinterStatus>, now: &PrinterStatus) -> bool {
        if now.is_printing() {
            if self.ended.is_some() {
                // Another print started: its own view, no old summary.
                self.ended = None;
                self.note = None;
            }
            self.last = now.print.clone();
        }
        self.check_sent(now);
        let was = prev.is_some_and(PrinterStatus::is_printing);
        if !was || now.is_printing() {
            return false;
        }
        let last = self
            .last
            .take()
            .or_else(|| prev.and_then(|p| p.print.clone()));
        let state = now.print.as_ref().and_then(|p| p.state);
        let outcome = match state {
            Some(PrintState::Complete) => Outcome::Finished,
            Some(PrintState::Stopped) => Outcome::Stopped,
            _ => Outcome::Ended,
        };
        let info = now.print.as_ref().or(last.as_ref());
        let file = info
            .and_then(|p| p.filename.clone())
            .or_else(|| last.as_ref().and_then(|p| p.filename.clone()))
            .unwrap_or_default();
        self.ended = Some(Ended {
            file,
            task_id: info
                .and_then(|p| p.task_id.clone())
                .or_else(|| last.as_ref().and_then(|p| p.task_id.clone())),
            outcome,
            took_s: info
                .and_then(|p| p.current_ticks)
                .or_else(|| last.as_ref().and_then(|p| p.current_ticks))
                .map(|ms| ms as f64 / 1000.0),
            layer: info.and_then(|p| p.current_layer),
            total_layers: info.and_then(|p| p.total_layers),
            at: Instant::now(),
        });
        if matches!(self.sent, Some((Command::Stop, _))) {
            self.sent = None;
        }
        true
    }

    /// A command was handed to the printer.
    pub fn sending(&mut self, cmd: Command) {
        self.sent = Some((cmd, Sent::Sending));
        self.note = None;
    }

    /// The printer answered a command: it took it (then its status says
    /// when it is done) or refused.
    pub fn answered(
        &mut self,
        cmd: Command,
        result: Result<(), String>,
        status: Option<&PrinterStatus>,
    ) {
        match result {
            Ok(()) => {
                self.sent = Some((cmd, Sent::Waiting(Instant::now())));
                if let Some(s) = status {
                    self.check_sent(s);
                }
            }
            Err(e) => {
                self.sent = None;
                let said = match cmd {
                    Command::Pause => trf("The printer did not pause: {}", &[&e]),
                    Command::Resume => trf("The printer did not resume: {}", &[&e]),
                    Command::Stop => trf("The printer did not stop: {}", &[&e]),
                };
                self.note = Some((said, true));
            }
        }
    }

    fn check_sent(&mut self, status: &PrinterStatus) {
        let Some((cmd, Sent::Waiting(since))) = self.sent else {
            return;
        };
        if cmd.took(status) {
            self.sent = None;
            let layer = status.print.as_ref().and_then(|p| p.current_layer);
            let said = match (cmd, layer) {
                (Command::Pause, Some(n)) => trf("Paused at layer {}.", &[&n]),
                (Command::Pause, None) => tr("Paused.").to_string(),
                (Command::Resume, _) => tr("Resumed.").to_string(),
                (Command::Stop, _) => tr("Stopped.").to_string(),
            };
            self.note = Some((said, false));
        } else if since.elapsed() > WAIT_FOR {
            self.sent = None;
            let said = match cmd {
                Command::Pause => "The printer took Pause but has not paused yet.",
                Command::Resume => "The printer took Resume but is still paused.",
                Command::Stop => "The printer took Stop but has not stopped yet.",
            };
            self.note = Some((tr(said).to_string(), true));
        }
    }

    /// Call every frame: a command's wait runs out, a summary's time.
    pub fn tick(&mut self, status: Option<&PrinterStatus>) {
        if let Some(s) = status {
            self.check_sent(s);
        }
        if self
            .ended
            .as_ref()
            .is_some_and(|e| e.at.elapsed() > SUMMARY_FOR)
        {
            self.done();
        }
    }

    /// Done: the summary closes and the screen goes back to normal.
    pub fn done(&mut self) {
        self.ended = None;
        self.note = None;
    }

    /// The command on its way, and whether the printer has taken it.
    pub fn pending(&self) -> Option<(Command, bool)> {
        self.sent.map(|(c, s)| (c, matches!(s, Sent::Waiting(_))))
    }

    /// The printer changed: nothing of the last one's print stays.
    pub fn for_printer(&mut self) {
        *self = Self::default();
    }
}

/// The running print's stage, while a print runs.
fn stage_of(status: &PrinterStatus) -> Option<PrintState> {
    status.print.as_ref().and_then(|p| p.state)
}

/// The stage in words, as the view shows it.
pub fn stage_words(state: Option<PrintState>) -> String {
    let words = match state {
        None | Some(PrintState::Idle) => "Starting",
        Some(PrintState::Homing) => "Homing",
        Some(PrintState::Dropping) => "Lowering",
        Some(PrintState::Exposing) => "Exposing",
        Some(PrintState::Lifting) => "Lifting",
        Some(PrintState::Pausing) => "Pausing",
        Some(PrintState::Paused) => "Paused",
        Some(PrintState::Stopping) => "Stopping",
        Some(PrintState::Stopped) => "Stopped",
        Some(PrintState::Complete) => "Finishing",
        Some(PrintState::FileChecking) => "Checking the file",
        Some(PrintState::Unknown(n)) => return trf("Stage {}", &[&n]),
    };
    tr(words).to_string()
}

/// The stage's colour: paused in the warning colour, stopping in the
/// fault colour, working otherwise.
fn stage_color(state: Option<PrintState>) -> Color32 {
    match state {
        Some(PrintState::Paused | PrintState::Pausing) => color::warn(),
        Some(PrintState::Stopping | PrintState::Stopped) => color::error(),
        _ => color::working(),
    }
}

/// "2 h 14 m", "14 m", "35 s": how long a print took.
pub fn short_duration(secs: f64) -> String {
    let s = secs.max(0.0).round() as u64;
    if s >= 3600 {
        trf("{} h {} m", &[&(s / 3600), &(s / 60 % 60)])
    } else if s >= 60 {
        trf("{} m", &[&(s / 60)])
    } else {
        trf("{} s", &[&s])
    }
}

/// Whether the view shows: a printer is chosen and prints, or its print
/// just ended and the summary is up.
pub fn showing(p: &PrinterUi) -> bool {
    p.selected.is_some() && (printing(p) || p.live.ended.is_some())
}

/// The printer reports a print running or paused.
pub fn printing(p: &PrinterUi) -> bool {
    p.status.as_ref().is_some_and(PrinterStatus::is_printing)
}

/// Why each control cannot be used now, if it cannot (`None`: it can).
pub fn why_not(p: &PrinterUi, cmd: Command) -> Option<&'static str> {
    if !printing(p) {
        return Some("Nothing is printing.");
    }
    if !p.connected {
        return Some("Not connected to the printer.");
    }
    if p.live.pending().is_some() {
        return Some("Waiting for the printer to answer.");
    }
    let state = p.status.as_ref().and_then(stage_of);
    match cmd {
        Command::Pause => match state {
            Some(
                PrintState::Homing
                | PrintState::Dropping
                | PrintState::Exposing
                | PrintState::Lifting,
            ) => None,
            Some(PrintState::Paused | PrintState::Pausing) => Some("The print is paused."),
            _ => Some("The printer cannot pause at this stage."),
        },
        Command::Resume => match state {
            Some(PrintState::Paused) => None,
            Some(PrintState::Pausing) => Some("The printer is still pausing."),
            _ => Some("The print is not paused."),
        },
        Command::Stop => match state {
            Some(PrintState::Stopping | PrintState::Stopped | PrintState::Complete) => {
                Some("The print is already ending.")
            }
            _ => None,
        },
    }
}

/// Pause, Resume or Stop as the buttons do: Pause and Resume go at once;
/// Stop asks first, unless `confirmed` (the agent's `confirm: true`).
pub fn press(
    p: &mut PrinterUi,
    ctx: &egui::Context,
    cmd: Command,
    confirmed: bool,
) -> Result<(), String> {
    if let Some(why) = why_not(p, cmd) {
        return Err(tr(why).to_string());
    }
    if cmd == Command::Stop && !confirmed {
        p.confirm = Some(Control::Stop);
        return Ok(());
    }
    p.send_control(ctx, cmd.control());
    Ok(())
}

/// The ended print's time-lapse, as the history now tells it.
pub fn time_lapse(history: &[HistoryDetail], ended: &Ended) -> TimeLapse {
    let Some(h) = history
        .iter()
        .find(|h| ended.task_id.as_deref().is_some_and(|t| t == h.task_id))
    else {
        return TimeLapse::None;
    };
    let status = h.raw.get("TimeLapseVideoStatus").and_then(Value::as_i64);
    let path = h
        .raw
        .get("TimeLapseVideoUrl")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim();
    match status {
        Some(1) if rs_printer::recordings::is_video_path(path) => TimeLapse::Ready(path.into()),
        Some(3) => TimeLapse::Making,
        _ => TimeLapse::None,
    }
}

/// The printing (or ended) file's name.
fn file_name(p: &PrinterUi) -> Option<String> {
    if printing(p) {
        p.status.as_ref()?.print.as_ref()?.filename.clone()
    } else {
        p.live.ended.as_ref().map(|e| e.file.clone())
    }
    .filter(|f| !f.is_empty())
}

/// Fetch the big picture of `file` when it is new; take a fetch that is
/// done. The printer's own: a GOO file's 290 x 290 preview (ours, for a
/// file this app sliced), else the picture of its last print.
fn poll_picture(p: &mut PrinterUi, ctx: &egui::Context) {
    let file = file_name(p);
    let pic = &mut p.live.picture;
    if pic.file != file {
        *pic = Picture {
            file: file.clone(),
            ..Picture::default()
        };
    }
    if let Some(job) = &mut pic.job
        && let Some(got) = job.poll()
    {
        pic.job = None;
        pic.done = true;
        pic.texture = got.map(|(size, rgba)| {
            let img = egui::ColorImage::from_rgba_unmultiplied(size, &rgba);
            ctx.load_texture("now printing", img, egui::TextureOptions::LINEAR)
        });
    }
    let (Some(file), Some(ip)) = (file, p.selected) else {
        return;
    };
    if pic.done || pic.job.is_some() || !p.connected {
        return;
    }
    let sources = picture_sources(&p.history, &p.files, &file);
    let fetch: Fetch = p.thumbs.fetch();
    pic.job = Some(Job::spawn("Reading the print's picture", ctx, move |_| {
        sources
            .iter()
            .find_map(|s| crate::printer_details::load_picture(&fetch, ip, s))
    }));
}

/// Where the big picture of `file` may be had, best first.
pub fn picture_sources(
    history: &[HistoryDetail],
    files: &[rs_printer::FileEntry],
    file: &str,
) -> Vec<Source> {
    let name = file.rsplit('/').next().unwrap_or(file);
    let mut out = Vec::new();
    if name.to_ascii_lowercase().ends_with(".goo") {
        let dir = crate::printer_thumbs::local_folder(
            history.iter().map(|h| h.task_name.as_str()),
            |n| files.iter().any(|f| f.file_name() == n),
        );
        out.push(Source::FileHead(format!("{dir}{name}")));
    }
    if let Some(url) = history
        .iter()
        .find(|h| h.file_name() == name)
        .and_then(|h| h.thumbnail.clone())
        .filter(|u| !u.is_empty())
    {
        out.push(Source::Url(url));
    }
    out
}

/// Draw the view in `ui` (the printer screen's big area).
pub fn view(p: &mut PrinterUi, ui: &mut egui::Ui) {
    let ctx = ui.ctx().clone();
    poll_picture(p, &ctx);
    if printing(p) {
        let key = p
            .status
            .as_ref()
            .and_then(|s| s.print.as_ref())
            .and_then(|i| i.task_id.clone().or_else(|| i.filename.clone()))
            .unwrap_or_default();
        if p.live.camera_for.as_deref() != Some(key.as_str()) {
            // Once a print: Stop camera keeps it off for the rest of it.
            p.live.camera_for = Some(key);
            p.camera.switch_on();
        }
    }
    let rect = ui.available_rect_before_wrap();
    p.live.rect = Some(rect);
    ui.painter()
        .rect_filled(rect, f32::from(radius::CARD), color::panel());
    let inner = rect.shrink(space::XL);
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(inner)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    child.set_clip_rect(rect.intersect(ui.clip_rect()));
    egui::ScrollArea::vertical()
        .id_salt("now printing")
        .auto_shrink([false, false])
        .show(&mut child, |ui| {
            ui.set_width(ui.available_width());
            let top = ui.cursor().top();
            header(p, ui);
            ui.add_space(space::L);
            let tiles = media(p, ui, inner.height());
            ui.add_space(space::L);
            if printing(p) {
                progress(p, ui);
                ui.add_space(space::M);
                controls(p, ui);
            } else {
                summary(p, ui);
            }
            // Measured, for the next frame's pictures.
            let rest = (ui.cursor().top() - top - tiles).max(0.0);
            if (rest - p.live.rest_h).abs() > 0.5 {
                p.live.rest_h = rest;
                ui.ctx().request_repaint();
            }
        });
    ui.allocate_rect(rect, egui::Sense::hover());
    // The time gone and left change by themselves.
    ctx.request_repaint_after(Duration::from_secs(1));
}

/// "Now printing", the time-lapse badge, the file's name and the stage.
fn header(p: &PrinterUi, ui: &mut egui::Ui) {
    let status = p.status.as_ref();
    let state = status.and_then(stage_of);
    ui.horizontal(|ui| {
        let eyebrow = match p.live.ended.as_ref().map(|e| e.outcome) {
            _ if printing(p) => "Now printing",
            Some(Outcome::Finished) => "Print finished",
            Some(Outcome::Stopped) => "Print stopped",
            _ => "Print ended",
        };
        ui.label(Text::eyebrow(eyebrow));
        if printing(p) && status.and_then(|s| s.time_lapse_on) == Some(true) {
            badge(ui, color::error(), "Recording time-lapse");
        }
        if !p.connected {
            badge(ui, color::warn(), "Not connected: the last report");
        }
    });
    ui.horizontal(|ui| {
        let name = file_name(p).unwrap_or_else(|| tr("The print").to_string());
        let stage = if printing(p) {
            Some(stage_words(state))
        } else {
            None
        };
        // The stage at the right, the name truncated before it.
        let right = ui.available_width();
        ui.allocate_ui_with_layout(
            egui::vec2(right, size::ROW_H),
            egui::Layout::right_to_left(egui::Align::Center),
            |ui| {
                if let Some(stage) = &stage {
                    badge(ui, stage_color(state), stage);
                }
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.add(egui::Label::new(Text::page_title(&name)).truncate());
                });
            },
        );
    });
}

/// A status chip with translated words.
fn badge(ui: &mut egui::Ui, color: Color32, words: &str) {
    Chip::show(ui, color, tr(words));
}

/// The big picture and the live camera, side by side when there is room.
fn media(p: &mut PrinterUi, ui: &mut egui::Ui, room: f32) -> f32 {
    let w = ui.available_width();
    let gap = space::L;
    // The tiles take what the page has left once the words, the bar and
    // the buttons have theirs (as drawn last frame), so those stay in
    // sight in a short window.
    let rest = if p.live.rest_h > 0.0 {
        p.live.rest_h
    } else {
        REST_H + CAMERA_ROW_H
    };
    let left = (room - rest - space::S).max(MEDIA_MIN_H);
    let side_w = (w - gap) / 2.0;
    let side_h = (side_w * 3.0 / 4.0).min(MEDIA_MAX_H).min(left);
    let stacked_h = (w * 3.0 / 4.0).min(MEDIA_MAX_H).min(left / 2.0);
    // Stacked only where that gives the bigger pictures.
    let beside = w >= SIDE_BY_SIDE_W || side_h >= stacked_h;
    let (tile_w, tile_h) = if beside {
        (side_w, side_h.max(MEDIA_MIN_H).floor())
    } else {
        (w, stacked_h.max(MEDIA_MIN_H).floor())
    };
    let draw_picture = |p: &mut PrinterUi, ui: &mut egui::Ui| {
        ui.vertical(|ui| {
            ui.set_width(tile_w);
            picture_tile(p, ui, egui::vec2(tile_w, tile_h));
        });
    };
    if beside {
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            draw_picture(p, ui);
            ui.vertical(|ui| {
                ui.set_width(tile_w);
                camera_tile(p, ui, egui::vec2(tile_w, tile_h));
            });
        });
        tile_h
    } else {
        draw_picture(p, ui);
        ui.add_space(space::M);
        camera_tile(p, ui, egui::vec2(tile_w, tile_h));
        2.0 * tile_h
    }
}

/// A tile's place: the well colour, rounded.
fn tile(ui: &mut egui::Ui, size: egui::Vec2) -> egui::Rect {
    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    ui.painter()
        .rect_filled(rect, f32::from(radius::CARD), color::well());
    rect
}

/// Words in the middle of a tile.
fn tile_words(ui: &egui::Ui, rect: egui::Rect, words: &str, color: Color32) {
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        tr(words),
        egui::FontId::proportional(text::BODY_SIZE),
        color,
    );
}

/// The picture fitted into `rect`, its shape kept.
fn fit(ui: &egui::Ui, rect: egui::Rect, tex: egui::TextureId, w: f32, h: f32, alt: &str) {
    let size = crate::camera_view::fit_size(w as u32, h as u32, rect.width(), rect.height());
    let at = egui::Rect::from_center_size(rect.center(), size);
    egui::Image::new((tex, size))
        .corner_radius(radius::CARD)
        .alt_text(alt)
        .paint_at(ui, at);
}

fn picture_tile(p: &mut PrinterUi, ui: &mut egui::Ui, size: egui::Vec2) {
    let rect = tile(ui, size);
    let name = file_name(p).unwrap_or_default();
    let alt = trf("Picture of {}", &[&name]);
    if let Some(t) = &p.live.picture.texture {
        let [w, h] = t.resolution();
        fit(ui, rect, t.id(), w as f32, h as f32, &alt);
        return;
    }
    // The small picture the file list has (the preview a file sent from
    // here was sent with), while the big one is read or when there is
    // none.
    let key = format!("file {name}");
    if let Some(crate::printer_thumbs::Thumb::Ready(t)) = p.thumbs.get(&key, Vec::new) {
        let side = rect.height().min(rect.width());
        fit(ui, rect, t.id(), side, side, &alt);
        return;
    }
    let words = if p.live.picture.done || !p.connected {
        "No picture of this print"
    } else {
        "Reading the picture…"
    };
    tile_words(ui, rect, words, color::muted());
}

fn camera_tile(p: &mut PrinterUi, ui: &mut egui::Ui, size: egui::Vec2) {
    let Some(ip) = p.selected else { return };
    p.camera.update(ui.ctx(), ip);
    let rect = tile(ui, size);
    match p.camera.frame() {
        Some((tex, (w, h))) => {
            fit(
                ui,
                rect,
                tex,
                w as f32,
                h as f32,
                tr("The printer's camera"),
            );
        }
        None if p.camera.paused_for_send() => {
            tile_words(ui, rect, "Camera paused while sending", color::muted());
        }
        None if p.camera.is_on() => {
            tile_words(ui, rect, "Starting the camera…", color::muted());
        }
        None => match p.camera.failure() {
            Some(why) => tile_words(ui, rect, why, color::error()),
            None => tile_words(ui, rect, "The camera is off", color::muted()),
        },
    }
    ui.add_space(space::S);
    // Under a narrow tile the buttons are icons, on one line.
    let small = size.x < CAMERA_WORDS_W;
    ui.horizontal_wrapped(|ui| {
        if small {
            p.camera.small_buttons(ui);
        } else {
            p.camera.buttons(ui);
        }
        if let Some(line) = p.camera.status_line() {
            // Beside the buttons when it fits, else on a line of its own,
            // shortened only if even that is too narrow.
            let line = Text::help(line);
            if text_width(ui, line.clone().into()) > ui.available_width() {
                ui.end_row();
            }
            ui.add(egui::Label::new(line).truncate());
        }
    });
    p.camera.after_drawing();
}

/// How much is done: the percent, layer N of M, time gone and left, and
/// the bar.
fn progress(p: &PrinterUi, ui: &mut egui::Ui) {
    let info = p
        .status
        .as_ref()
        .and_then(|s| s.print.clone())
        .unwrap_or_else(|| PrintInfo::parse(&Value::Null));
    let pct = info.progress_percent().unwrap_or(0);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = space::XL;
        ui.label(Text::figure(format!("{pct}%")));
        let layers = match (info.current_layer, info.total_layers) {
            (Some(n), Some(m)) => trf("{} of {}", &[&n, &m]),
            _ => "–".into(),
        };
        stat(ui, "Layer", &layers);
        let gone = info
            .current_ticks
            .map_or_else(|| "–".into(), |ms| theme::duration(ms as f64 / 1000.0));
        stat(ui, "Time gone", &gone);
        let left = info
            .remaining_ms()
            .map_or_else(|| "–".into(), |ms| theme::duration(ms as f64 / 1000.0));
        stat(ui, "Time left", &left);
    });
    ui.add_space(space::S);
    let paused = matches!(info.state, Some(PrintState::Paused | PrintState::Pausing));
    let fill = if paused {
        color::warn()
    } else {
        color::progress_fill()
    };
    theme::progress(
        ui,
        egui::ProgressBar::new(f32::from(pct) / 100.0)
            .fill(fill)
            .desired_height(size::THIN_BAR + 2.0),
    );
}

/// A small fact: its name over its value.
fn stat(ui: &mut egui::Ui, name: &str, value: &str) {
    let name = Text::eyebrow(name).size(text::HELP_SIZE);
    let value = Text::value(value);
    // Its own width, so a row short of room moves it whole to the next
    // line rather than squeezing it.
    let w = text_width(ui, name.clone().into())
        .max(text_width(ui, value.clone().into()))
        .ceil();
    ui.allocate_ui(egui::vec2(w, 0.0), |ui| {
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = space::XXS;
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
            ui.label(name);
            ui.label(value);
        });
    });
}

/// How wide `text` is on one line.
fn text_width(ui: &egui::Ui, text: egui::WidgetText) -> f32 {
    text.into_galley(
        ui,
        Some(egui::TextWrapMode::Extend),
        f32::INFINITY,
        egui::TextStyle::Body,
    )
    .size()
    .x
}

/// Pause, Resume and Stop, and what came of the last one.
fn controls(p: &mut PrinterUi, ui: &mut egui::Ui) {
    let ctx = ui.ctx().clone();
    let pending = p.live.pending();
    let mut pressed = None;
    ui.horizontal_wrapped(|ui| {
        for (cmd, words, icon) in [
            (Command::Pause, "Pause", Icon::Pause),
            (Command::Resume, "Resume", Icon::Play),
            (Command::Stop, "Stop", Icon::Stop),
        ] {
            let waiting = pending.is_some_and(|(c, _)| c == cmd);
            let why = why_not(p, cmd);
            let label = if waiting { cmd.waiting_words() } else { words };
            let words = if cmd == Command::Stop {
                Text::error(tr(label))
            } else {
                Text::body(tr(label))
            };
            let r = Button::words(words)
                .icon(icon)
                .enabled(why.is_none())
                .show(ui)
                .on_disabled_hover_text(tr(why.unwrap_or_default()));
            if r.clicked() {
                pressed = Some(cmd);
            }
            if waiting {
                ui.spinner();
            }
        }
        if let Some((cmd, taken)) = pending {
            let words = match (cmd, taken) {
                (_, false) => "Sending to the printer…",
                (Command::Pause, true) => "The printer is pausing (it finishes the layer first)…",
                (Command::Resume, true) => "The printer is resuming…",
                (Command::Stop, true) => "The printer is stopping…",
            };
            ui.label(Text::muted(tr(words)));
        } else if let Some((said, failed)) = &p.live.note {
            ui.label(if *failed {
                Text::error(said)
            } else {
                Text::ok(said)
            });
        }
    });
    if let Some(cmd) = pressed
        && let Err(e) = press(p, &ctx, cmd, false)
    {
        p.live.note = Some((e, true));
    }
}

/// How the print ended, its time-lapse, and Done.
fn summary(p: &mut PrinterUi, ui: &mut egui::Ui) {
    let Some(ended) = p.live.ended.clone() else {
        return;
    };
    let (status, mut words) = match ended.outcome {
        Outcome::Finished => (Status::Ok, tr("Finished").to_string()),
        Outcome::Stopped => (Status::Attention, tr("Stopped").to_string()),
        Outcome::Ended => (Status::Problem, tr("No longer printing").to_string()),
    };
    if let Some(s) = ended.took_s.filter(|s| *s > 0.0) {
        words = format!("{words} · {}", short_duration(s));
    }
    ui.horizontal(|ui| {
        theme::status_icon(ui, status);
        ui.label(Text::page_title(words));
    });
    if ended.outcome != Outcome::Finished
        && let (Some(n), Some(m)) = (ended.layer, ended.total_layers)
    {
        ui.label(Text::muted(trf("At layer {} of {}.", &[&n, &m])));
    }
    ui.add_space(space::M);
    let lapse = time_lapse(&p.history, &ended);
    ui.horizontal_wrapped(|ui| {
        if let TimeLapse::Ready(_) = lapse
            && Button::new("See its time-lapse in Recordings")
                .icon(Icon::Camera)
                .show(ui)
                .clicked()
        {
            p.recordings.reveal = ended.task_id.clone();
        }
        if Button::new("Done").look(Look::Primary).show(ui).clicked() {
            p.live.done();
        }
        if lapse == TimeLapse::Making {
            ui.label(Text::muted(tr("The printer is making its time-lapse…")));
        }
    });
}

/// The view for agents (`get_state.network_printer.now_printing`): what
/// it shows, and what each button would do.
pub fn json(p: &PrinterUi) -> Option<Value> {
    if !showing(p) {
        return None;
    }
    let mut v = json!({ "file": file_name(p) });
    if printing(p) {
        let s = p.status.as_ref()?;
        let info = s
            .print
            .clone()
            .unwrap_or_else(|| PrintInfo::parse(&Value::Null));
        v["stage"] = json!(stage_words(info.state));
        v["layer"] = json!(info.current_layer);
        v["total_layers"] = json!(info.total_layers);
        v["percent"] = json!(info.progress_percent());
        v["elapsed_s"] = json!(info.current_ticks.map(|ms| ms / 1000));
        v["left_s"] = json!(info.remaining_ms().map(|ms| ms / 1000));
        v["recording_time_lapse"] = json!(s.time_lapse_on == Some(true));
        let mut controls = serde_json::Map::new();
        for cmd in [Command::Pause, Command::Resume, Command::Stop] {
            controls.insert(
                cmd.name().into(),
                match why_not(p, cmd) {
                    None => json!({ "enabled": true }),
                    Some(why) => json!({ "enabled": false, "why": tr(why) }),
                },
            );
        }
        v["controls"] = Value::Object(controls);
        if let Some((cmd, taken)) = p.live.pending() {
            v["waiting_for"] = json!({
                "command": cmd.name(),
                "printer_took_it": taken,
            });
        }
    } else if let Some(e) = &p.live.ended {
        v["ended"] = json!({
            "outcome": e.outcome.name(),
            "took_s": e.took_s.map(f64::round),
            "layer": e.layer,
            "total_layers": e.total_layers,
            "time_lapse": match time_lapse(&p.history, e) {
                TimeLapse::Ready(path) => json!({ "ready": path }),
                TimeLapse::Making => json!("being_made"),
                TimeLapse::None => Value::Null,
            },
        });
    }
    if let Some((said, failed)) = &p.live.note {
        v["last_command"] = json!({ "said": said, "failed": failed });
    }
    v["camera_on"] = json!(p.camera.is_on());
    v["picture"] = json!(if p.live.picture.texture.is_some() {
        "shown"
    } else if p.live.picture.done {
        "none"
    } else {
        "reading"
    });
    v["connected"] = json!(p.connected);
    Some(v)
}
