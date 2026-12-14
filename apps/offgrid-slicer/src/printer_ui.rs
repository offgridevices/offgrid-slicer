//! Printer screen: find the printer, watch its status, list files and
//! history, send files, and (only after an explicit confirmation) control
//! prints.

use crate::i18n::{tr, trf};
use std::net::IpAddr;
use std::sync::Arc;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use eframe::egui::{self, Color32};
use rs_printer::{
    Attributes, DiscoveredPrinter, FileEntry, HistoryDetail, MachineState, PrintState,
    PrinterStatus, SdcpClient, SdcpOptions, StatusWatcher, TaskStatus, UploadPhase, UploadSource,
    WatchEvent,
};

use crate::camera_view::CameraView;
use crate::icons::Icon;
use crate::jobs::{Job, take_done};
use crate::printer_details::{Action, Details, Item, List, View};
use crate::printer_thumbs::{Source, Thumb, Thumbs};
use crate::ui_kit::tokens::color;
use crate::ui_kit::tokens::radius;
use crate::ui_kit::tokens::size;
use crate::ui_kit::tokens::space;
use crate::ui_kit::{Button, Look, StatusDot, Surface, Text, TextField};
use crate::{rows, theme};

/// What a printer's state means, for its colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    /// No printer, or not heard from yet.
    Unknown,
    /// Idle and ready.
    Ready,
    /// Printing or otherwise at work.
    Busy,
    /// A paused print, or a state this app does not know.
    Attention,
    /// Offline or reporting an error.
    Error,
}

impl Tone {
    pub fn color(self) -> Color32 {
        match self {
            Self::Unknown => color::muted(),
            Self::Ready => color::ok(),
            Self::Busy => color::working(),
            Self::Attention => color::warn(),
            Self::Error => color::error(),
        }
    }
}

/// The tone of a printer's state: offline is an error, a paused print
/// wants attention, a print or other work is busy, idle is ready.
pub fn tone_of(connected: bool, status: Option<&PrinterStatus>) -> Tone {
    if !connected {
        return Tone::Error;
    }
    let Some(s) = status else {
        return Tone::Unknown;
    };
    if s.is_printing() {
        let p = s.print.as_ref();
        return if p.and_then(|p| p.error_number).is_some_and(|e| e != 0) {
            Tone::Error
        } else if p
            .and_then(|p| p.state)
            .is_some_and(|st| matches!(st, PrintState::Paused | PrintState::Pausing))
        {
            Tone::Attention
        } else {
            Tone::Busy
        };
    }
    match s.machine() {
        MachineState::Idle => Tone::Ready,
        MachineState::Unknown(_) => Tone::Attention,
        _ => Tone::Busy,
    }
}

/// Storage as the printer reports it: free space, and the whole when the
/// printer says it (the Saturn 4 Ultra, firmware V1.5.2, reports only what
/// is free).
pub fn storage_text(free: i64, total: Option<i64>) -> String {
    let gb = |b: i64| format!("{:.1}", b as f64 / 1e9);
    match total {
        Some(t) if t > 0 => trf("{} GB free of {} GB", &[&gb(free), &gb(t)]),
        _ => trf("{} GB free", &[&gb(free)]),
    }
}

/// An address typed or pasted by hand: spaces anywhere, a leading
/// `http://` and a trailing `/` (as copied from a browser) are ignored.
pub fn parse_ip(text: &str) -> Option<IpAddr> {
    let plain: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    let plain = plain
        .strip_prefix("http://")
        .or_else(|| plain.strip_prefix("https://"))
        .unwrap_or(&plain);
    plain.trim_end_matches('/').parse().ok()
}

/// Wide enough to show a whole address (`255.255.255.255`) beside its
/// button, never narrower than the panel's usual field: unless the row is
/// narrower still (a narrow panel), where it takes the room there is. With
/// less room than [`IP_FIELD_MIN`] beside its name, it keeps its width, so
/// the row moves under the name (see [`theme::field_row`]).
fn ip_field_width(ui: &egui::Ui, button: &egui::Response) -> f32 {
    let font = egui::TextStyle::Body.resolve(ui.style());
    let longest = ui.fonts_mut(|f| {
        f.layout_no_wrap("255.255.255.255".into(), font, Color32::WHITE)
            .size()
            .x
    });
    let room = longest + 2.0 * ui.spacing().button_padding.x + 8.0;
    let width = rows::beside(ui, button).max(room);
    let free = ui.available_width();
    if free < IP_FIELD_MIN {
        width
    } else {
        width.min(free)
    }
}

/// The address field's narrowest (points): any narrower shows too little
/// of an address to read.
const IP_FIELD_MIN: f32 = 80.0;

/// What a confirmation dialog will do when accepted.
#[derive(Debug, Clone, PartialEq)]
pub enum Control {
    Start(String),
    Pause,
    Resume,
    Stop,
    /// Delete a file (the path exactly as the printer lists it).
    Delete(String),
}

impl Control {
    fn describe(&self) -> String {
        match self {
            Self::Start(f) => crate::i18n::trf("Start printing \"{}\"?", &[&f]),
            Self::Pause => crate::i18n::tr("Pause the current print?").to_string(),
            Self::Resume => crate::i18n::tr("Resume the paused print?").to_string(),
            Self::Stop => crate::i18n::tr("Stop this print? It can't be resumed.").to_string(),
            Self::Delete(f) => crate::i18n::trf(
                "Delete \"{}\" from the printer? This cannot be undone.",
                &[&base_name(f)],
            ),
        }
    }
}

/// Last part of a printer path (`/local/a.goo` -> `a.goo`).
fn base_name(path: &str) -> &str {
    path.trim_end_matches('/')
        .rsplit('/')
        .next()
        .unwrap_or(path)
}

/// Why `file` must not be deleted now, if it must not. The file being
/// printed is protected; so is every file while a print runs and the printer
/// has not said which file it is printing.
pub fn delete_refusal(printing: bool, printing_file: Option<&str>, file: &str) -> Option<String> {
    if !printing {
        return None;
    }
    match printing_file {
        Some(p) if base_name(p) == base_name(file) => Some(crate::i18n::trf(
            "\"{}\" is being printed; it can be deleted after the print ends.",
            &[&base_name(file)],
        )),
        Some(_) => None,
        None => Some(
            "A print is running and the printer has not said which file; try again after it ends."
                .into(),
        ),
    }
}

/// How far a send has got, and how fast it goes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SendProgress {
    pub phase: UploadPhase,
    pub done: u64,
    pub total: u64,
    /// Over the last few seconds, once there is enough to go on.
    pub bytes_per_s: Option<f64>,
    pub left: Option<Duration>,
}

impl SendProgress {
    fn start(total: u64) -> Self {
        Self {
            phase: UploadPhase::Hashing,
            done: 0,
            total,
            bytes_per_s: None,
            left: None,
        }
    }

    /// The words on the progress bar.
    fn text(&self) -> String {
        match self.phase {
            UploadPhase::Hashing => tr("Preparing…").to_string(),
            UploadPhase::Sending => match (self.bytes_per_s, self.left) {
                (Some(rate), Some(left)) => trf(
                    "{} of {} MB · {} MB/s · {} left",
                    &[
                        &format!("{:.1}", self.done as f64 / 1e6),
                        &format!("{:.1}", self.total as f64 / 1e6),
                        &format!("{:.2}", rate / 1e6),
                        &theme::duration(left.as_secs_f64()),
                    ],
                ),
                _ => format!(
                    "{:.1} / {:.1} MB",
                    self.done as f64 / 1e6,
                    self.total as f64 / 1e6
                ),
            },
            UploadPhase::Checking => tr("The printer is checking the file…").to_string(),
        }
    }

    /// For agents.
    fn json(&self) -> serde_json::Value {
        let mut v = serde_json::json!({
            "phase": match self.phase {
                UploadPhase::Hashing => "preparing",
                UploadPhase::Sending => "sending",
                UploadPhase::Checking => "printer_checking",
            },
            "sent_bytes": self.done,
            "total_bytes": self.total,
            "text": self.text(),
        });
        if let Some(r) = self.bytes_per_s {
            v["mb_per_s"] = serde_json::json!((r / 1e4).round() / 100.0);
        }
        if let Some(l) = self.left {
            v["seconds_left"] = serde_json::json!(l.as_secs());
        }
        v
    }
}

pub struct UploadState {
    /// The message to show and the file's name on the printer.
    pub job: Job<Result<(String, String), String>>,
    pub progress: Arc<std::sync::Mutex<SendProgress>>,
    /// The file's own small preview, for its row once it is on the printer.
    preview: Option<Vec<u8>>,
}

#[cfg(test)]
impl UploadState {
    /// A send that is `job`, at `progress`, for tests.
    pub(crate) fn stand_in(
        job: Job<Result<(String, String), String>>,
        progress: SendProgress,
    ) -> Self {
        Self {
            job,
            progress: Arc::new(std::sync::Mutex::new(progress)),
            preview: None,
        }
    }
}

/// Side of a picture in the file and history lists, in points.
pub(crate) const THUMB: f32 = 40.0;

fn file_key(path: &str) -> String {
    format!("file {}", base_name(path))
}

pub(crate) fn task_key(id: &str) -> String {
    format!("task {id}")
}

/// Where a file's picture may be had: its own preview (GOO files), else
/// the picture of its latest print.
fn file_sources(history: &[HistoryDetail], files: &[FileEntry], path: &str) -> Vec<Source> {
    let name = base_name(path);
    let mut out = Vec::new();
    if name.to_ascii_lowercase().ends_with(".goo") {
        let dir = crate::printer_thumbs::local_folder(
            history.iter().map(|h| h.task_name.as_str()),
            |n| files.iter().any(|f| f.file_name() == n),
        );
        out.push(Source::FileStart(format!("{dir}{name}")));
    }
    // The history is newest first.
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

/// A list row's picture, or a plain square while there is none; a click
/// opens the row's pop-up.
pub(crate) fn thumb(ui: &mut egui::Ui, t: Option<&Thumb>, name: &str) -> egui::Response {
    let (rect, r) = ui.allocate_exact_size(egui::vec2(THUMB, THUMB), egui::Sense::click());
    match t {
        Some(Thumb::Ready(tex)) => {
            egui::Image::new((tex.id(), rect.size()))
                .corner_radius(radius::BADGE)
                .paint_at(ui, rect);
        }
        _ => {
            ui.painter().rect_filled(rect, 4.0, color::well());
        }
    }
    let said = trf("Details of {}", &[&name]);
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &said));
    r.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Rows a list shows before "Show all".
pub(crate) const FIRST_ROWS: usize = 6;

/// How many of a list's `n` rows show: the first [`FIRST_ROWS`], or all.
pub(crate) fn shown_rows(n: usize, all: bool) -> usize {
    if all { n } else { n.min(FIRST_ROWS) }
}

/// One row of the file or history list: [`THUMB`] tall whatever is in
/// it, its parts centred on one line.
pub(crate) fn list_row<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let size = egui::vec2(ui.available_width(), THUMB);
    ui.allocate_ui_with_layout(
        size,
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.set_height(THUMB);
            add(ui)
        },
    )
    .inner
}

/// "Show all N …" under a list longer than [`FIRST_ROWS`], "Show fewer"
/// once it is open.
fn more_rows(ui: &mut egui::Ui, n: usize, all: &mut bool, show_all: &str) {
    if n <= FIRST_ROWS {
        return;
    }
    let words = if *all {
        tr("Show fewer").to_string()
    } else {
        trf(show_all, &[&n])
    };
    if Button::words(words).look(Look::Ghost).show(ui).clicked() {
        *all = !*all;
    }
}

/// A list row's name; a click opens the row's pop-up.
pub(crate) fn row_name(ui: &mut egui::Ui, name: &str) -> egui::Response {
    ui.add(
        egui::Label::new(name)
            .truncate()
            .sense(egui::Sense::click()),
    )
    .on_hover_cursor(egui::CursorIcon::PointingHand)
}

#[derive(Default)]
pub struct PrinterUi {
    pub ip_text: String,
    pub selected: Option<IpAddr>,
    pub discovered: Vec<DiscoveredPrinter>,
    discover_job: Option<Job<Vec<DiscoveredPrinter>>>,
    watcher: Option<(StatusWatcher, Receiver<WatchEvent>)>,
    pub status: Option<PrinterStatus>,
    pub attributes: Option<Attributes>,
    pub connected: bool,
    pub last_event: Option<Instant>,
    pub files: Vec<FileEntry>,
    files_job: Option<Job<Result<Vec<FileEntry>, String>>>,
    pub history: Vec<HistoryDetail>,
    history_job: Option<Job<Result<Vec<HistoryDetail>, String>>>,
    /// The chosen printer's history has been asked for and answered (or
    /// failed) at least once: until then an empty list means "not yet".
    pub(crate) history_read: bool,
    pub upload: Option<UploadState>,
    /// A print command on its way, and what it is.
    control_job: Option<(Control, Job<Result<(), String>>)>,
    delete_job: Option<Job<Result<String, String>>>,
    pub camera: CameraView,
    /// Pictures of the files and past prints.
    pub thumbs: Thumbs,
    /// The printer chip's menu is open. Kept here rather than as egui's
    /// one open popup, so the resin list can open inside it.
    pub chip_open: bool,
    pub confirm: Option<Control>,
    pub message: Option<(String, bool)>,
    /// Name of the file sent last, offered for printing until another
    /// action takes its place.
    pub just_sent: Option<String>,
    /// A file just sent, for the print journal (taken by the app).
    pub sent: Option<String>,
    /// What to tell about a print that just ended or a printer error, and
    /// whether it is an error (taken by the app).
    pub ended: Option<(String, bool)>,
    /// The pop-up of one file or past print.
    pub details: Details,
    /// The printer screen was drawn this frame (its pop-up shows only then).
    screen_drawn: bool,
    /// The printer's time-lapse videos and their downloads.
    pub recordings: crate::recordings::Recordings,
    /// Every file shows, not only the first few.
    pub all_files: bool,
    /// Every past print shows, not only the newest few.
    pub all_history: bool,
    /// The Now printing view is in the big area (set by the app each
    /// frame): the side panel leaves the print and the camera to it.
    pub live_shown: bool,
    /// The Now printing view (`print_live`).
    pub live: crate::print_live::Live,
    /// Ports and timeouts of the printer connection (tests point them at
    /// a fake printer).
    pub(crate) sdcp: SdcpOptions,
}

impl PrinterUi {
    pub fn select(&mut self, ip: IpAddr) {
        if self.selected == Some(ip) && self.watcher.is_some() {
            return;
        }
        self.stop_watching();
        // A camera of the previous printer stops on the next poll.
        self.selected = Some(ip);
        self.ip_text = ip.to_string();
        self.status = None;
        self.attributes = None;
        self.files.clear();
        self.history.clear();
        // Answers from the previous printer must not land in this one's
        // lists (a Delete there could name a file only it has).
        self.files_job = None;
        self.history_job = None;
        self.history_read = false;
        self.delete_job = None;
        self.thumbs.for_printer(Some(ip));
        self.details.for_printer(Some(ip));
        self.recordings.for_printer();
        self.live.for_printer();
        log::info!("watching printer {ip}");
        match StatusWatcher::spawn(ip, self.sdcp.clone(), Duration::from_secs(2)) {
            Ok(w) => self.watcher = Some(w),
            Err(e) => {
                self.message = Some((
                    crate::i18n::trf("Could not start watching {}: {}", &[&ip, &e]),
                    true,
                ))
            }
        }
    }

    pub fn stop_watching(&mut self) {
        if let Some((w, _)) = self.watcher.take() {
            // Not waited for: an unreachable printer would freeze the window.
            w.stop_in_background();
        }
        self.connected = false;
    }

    pub fn discover(&mut self, ctx: &egui::Context) {
        if self.discover_job.is_none() {
            self.discover_job = Some(Job::spawn("Looking for printers", ctx, |_| {
                rs_printer::discover(Duration::from_secs(3))
            }));
        }
    }

    pub fn is_discovering(&self) -> bool {
        self.discover_job.is_some()
    }

    /// The print history is being read.
    pub fn history_loading(&self) -> bool {
        self.history_job.is_some()
    }

    fn refresh_files(&mut self, ctx: &egui::Context) {
        let Some(ip) = self.selected else { return };
        let opts = self.sdcp.clone();
        self.files_job = Some(Job::spawn("Reading files", ctx, move |_| {
            let c = SdcpClient::connect_with(ip, opts).map_err(|e| e.to_string())?;
            let out = c.file_list("/local/").map_err(|e| e.to_string());
            c.close();
            out
        }));
    }

    fn refresh_history(&mut self, ctx: &egui::Context) {
        let Some(ip) = self.selected else { return };
        let opts = self.sdcp.clone();
        self.history_job = Some(Job::spawn("Reading history", ctx, move |_| {
            let c = SdcpClient::connect_with(ip, opts).map_err(|e| e.to_string())?;
            let ids = c.history().map_err(|e| e.to_string())?;
            let out = c.history_details(&ids).map_err(|e| e.to_string());
            c.close();
            out
        }));
    }

    /// Send the sliced `goo` file as `name` to the selected printer, made
    /// into `format` for `printer` first when that is not GOO V3 (the
    /// Jupiter 2's GOO V5).
    pub fn upload(
        &mut self,
        ctx: &egui::Context,
        name: String,
        goo: Arc<Vec<u8>>,
        format: crate::print_files::Format,
        printer: rs_core::PrinterProfile,
    ) {
        let Some(ip) = self.selected else {
            self.message = Some((tr("Choose a printer first.").into(), true));
            return;
        };
        // Never a file made for another printer.
        if let Some(a) = &self.attributes
            && crate::printer_match::fit(a, &printer) == crate::printer_match::Fit::Other
        {
            self.message = Some((
                crate::i18n::trf(
                    "Not sent: the connected printer is not the {} these print settings are for",
                    &[&printer.name],
                ),
                true,
            ));
            return;
        }
        if self.upload.is_some() {
            return;
        }
        let progress = Arc::new(std::sync::Mutex::new(SendProgress::start(goo.len() as u64)));
        let p2 = progress.clone();
        let preview = crate::printer_thumbs::goo_preview(&goo);
        let job = Job::spawn(crate::i18n::trf("Sending {}", &[&name]), ctx, move |ctl| {
            let made = crate::print_files::bytes_as(
                format,
                std::path::Path::new(&name),
                &goo,
                &printer,
                &|_| {},
            )?;
            let bytes: &[u8] = &made;
            let c = SdcpClient::connect(ip).map_err(|e| e.to_string())?;
            // Never replace a file of the same name on the printer.
            let name = match c.free_name(&name) {
                Ok(n) => n,
                Err(e) => {
                    c.close();
                    return Err(crate::i18n::trf(
                        "Could not read the printer's files to pick a free name: {}",
                        &[&e],
                    ));
                }
            };
            let mut rate = rs_printer::SendRate::new();
            let mut on_progress = |u: rs_printer::UploadProgress| {
                if u.phase == UploadPhase::Sending {
                    rate.push(std::time::Instant::now(), u.done);
                }
                if let Ok(mut p) = p2.lock() {
                    *p = SendProgress {
                        phase: u.phase,
                        done: u.done,
                        total: u.total,
                        bytes_per_s: rate.bytes_per_s(),
                        left: rate.time_left(u.total),
                    };
                }
                if u.total > 0 {
                    ctl.set_progress(u.done as f64 / u.total as f64);
                }
            };
            let r = c.upload(
                UploadSource::Bytes(bytes),
                &name,
                &mut on_progress,
                ctl.cancel_flag(),
            );
            c.close();
            let r = r.map_err(|e| e.to_string())?;
            let text = crate::i18n::trf(
                "Sent {} ({} MB) in {} s{}",
                &[
                    &r.name,
                    &format!("{:.1}", r.size as f64 / 1e6),
                    &format!("{:.0}", (r.send_time + r.check_time).as_secs_f64()),
                    &if r.listed {
                        ""
                    } else {
                        " (not yet listed by the printer)"
                    },
                ],
            );
            Ok((text, r.name))
        });
        self.just_sent = None;
        self.upload = Some(UploadState {
            // A send stopped halfway would leave part of a file on the printer.
            job: job.finish_even_if_dropped(),
            progress,
            preview,
        });
    }

    /// Why `file` must not be deleted right now, judged from the latest status.
    fn delete_blocked(&self, file: &str) -> Option<String> {
        let print = self.status.as_ref().filter(|s| s.is_printing());
        delete_refusal(
            print.is_some(),
            print.and_then(|s| s.print.as_ref()?.filename.as_deref()),
            file,
        )
    }

    fn run_delete(&mut self, ctx: &egui::Context, file: String) {
        let Some(ip) = self.selected else { return };
        // The print may have started since the dialog opened.
        if let Some(why) = self.delete_blocked(&file) {
            self.message = Some((why, true));
            return;
        }
        if self.delete_job.is_some() {
            return;
        }
        let opts = self.sdcp.clone();
        let job = Job::spawn("Deleting file", ctx, move |_| {
            let c = SdcpClient::connect_with(ip, opts).map_err(|e| e.to_string())?;
            let r = c.delete_files(&[file.as_str()], &[]);
            c.close();
            let failed = r.map_err(|e| e.to_string())?;
            if failed.is_empty() {
                Ok(crate::i18n::trf("Deleted \"{}\".", &[&base_name(&file)]))
            } else {
                Err(crate::i18n::trf(
                    "the printer could not delete {}",
                    &[&failed.join(", ")],
                ))
            }
        });
        self.delete_job = Some(job.finish_even_if_dropped());
    }

    /// Send `action` to the printer now (after any confirmation).
    pub(crate) fn send_control(&mut self, ctx: &egui::Context, action: Control) {
        self.run_control(ctx, action);
    }

    fn run_control(&mut self, ctx: &egui::Context, action: Control) {
        if let Control::Delete(file) = action {
            self.run_delete(ctx, file);
            return;
        }
        let Some(ip) = self.selected else { return };
        if let Some(cmd) = crate::print_live::Command::of(&action) {
            self.live.sending(cmd);
        }
        let opts = self.sdcp.clone();
        let what = action.clone();
        let job = Job::spawn("Printer command", ctx, move |_| {
            let c = SdcpClient::connect_with(ip, opts).map_err(|e| e.to_string())?;
            let r = match &action {
                Control::Start(f) => c.start_print(f, 0),
                Control::Pause => c.pause(),
                Control::Resume => c.resume(),
                Control::Stop => c.stop(),
                Control::Delete(_) => unreachable!("deletes run in run_delete"),
            };
            c.close();
            r.map_err(|e| e.to_string())
        });
        self.control_job = Some((what, job.finish_even_if_dropped()));
    }

    /// Drain background results; call every frame.
    pub fn poll(&mut self, ctx: &egui::Context) {
        if let Some(found) = take_done(&mut self.discover_job) {
            if found.is_empty() {
                self.message = Some((
                    tr("No printer answered. Check it is on and on the same network, or type its IP address.").into(),
                    true,
                ));
            } else if self.selected.is_none() && found.len() == 1 {
                let ip = found[0].ip;
                self.discovered = found;
                self.select(ip);
            } else {
                self.discovered = found;
            }
        }
        let mut events = Vec::new();
        if let Some((_, rx)) = &self.watcher {
            while let Ok(e) = rx.try_recv() {
                events.push(e);
            }
        }
        for e in events {
            self.last_event = Some(Instant::now());
            match e {
                WatchEvent::Connected(p) => {
                    self.connected = true;
                    if !self.discovered.iter().any(|d| d.ip == p.ip) {
                        self.discovered.push(p);
                    }
                    self.refresh_files(ctx);
                    self.refresh_history(ctx);
                }
                WatchEvent::Status(s) => {
                    if let Some(said) = crate::notify::ended(self.status.as_ref(), &s) {
                        self.ended = Some((said, false));
                    }
                    if self.live.on_status(self.status.as_ref(), &s) {
                        // The print that ended is in the history now.
                        self.refresh_history(ctx);
                    }
                    self.status = Some(s);
                }
                WatchEvent::Attributes(a) => self.attributes = Some(a),
                WatchEvent::PrinterError { code, .. } => {
                    let said =
                        crate::i18n::trf("The printer reported error {}", &[&code.unwrap_or(-1)]);
                    self.message = Some((said.clone(), true));
                    self.ended = Some((said, true));
                }
                WatchEvent::Disconnected(why) => {
                    self.connected = false;
                    self.message = Some((
                        crate::i18n::trf("Lost the printer: {}. Retrying…", &[&why]),
                        true,
                    ));
                }
            }
        }
        if let Some(r) = take_done(&mut self.files_job) {
            match r {
                Ok(f) => self.files = f,
                Err(e) => {
                    self.message = Some((
                        crate::i18n::trf("Could not read the file list: {}", &[&e]),
                        true,
                    ))
                }
            }
        }
        if let Some(r) = take_done(&mut self.history_job) {
            self.history_read = true;
            match r {
                // Kept in the printer's order, newest first: its clock may
                // not be set, so start times do not order the prints.
                Ok(h) => {
                    self.history = h;
                    self.recordings.history_changed();
                }
                Err(e) => {
                    self.message = Some((
                        crate::i18n::trf("Could not read the history: {}", &[&e]),
                        true,
                    ))
                }
            }
        }
        if let Some(u) = &mut self.upload
            && let Some(r) = u.job.poll()
        {
            if let (Ok((_, name)), Some(px)) = (&r, &u.preview) {
                self.thumbs.put(ctx, &file_key(name), px);
            }
            self.message = Some(match r {
                Ok((m, name)) => {
                    self.just_sent = Some(name.clone());
                    self.sent = Some(name);
                    (m, false)
                }
                Err(e) => (crate::i18n::trf("Sending failed: {}", &[&e]), true),
            });
            self.upload = None;
            self.refresh_files(ctx);
        }
        if let Some((action, job)) = &mut self.control_job
            && let Some(r) = job.poll()
        {
            let action = action.clone();
            self.control_job = None;
            match crate::print_live::Command::of(&action) {
                // The Now printing view says what came of it, by its button.
                Some(cmd) => self.live.answered(cmd, r, self.status.as_ref()),
                None => {
                    self.message = Some(match r {
                        Ok(()) => ("The printer accepted the command.".into(), false),
                        Err(e) => (crate::i18n::trf("The printer refused: {}", &[&e]), true),
                    });
                }
            }
        }
        self.live.tick(self.status.as_ref());
        if let Some(r) = take_done(&mut self.delete_job) {
            self.message = Some(match r {
                Ok(m) => (m, false),
                Err(e) => (crate::i18n::trf("Deleting failed: {}", &[&e]), true),
            });
            self.refresh_files(ctx);
        }
        // The camera's video shares the printer's Wi-Fi with the file: it
        // pauses while a file goes, and comes back after.
        self.camera.pause_while(uploading(self));
        self.camera.poll(ctx, self.selected);
        self.thumbs.set_online(self.connected);
        self.thumbs.poll(ctx);
        self.poll_details(ctx);
        crate::recordings::poll(self, ctx);
        if self.watcher.is_some() {
            ctx.request_repaint_after(Duration::from_millis(500));
        }
    }

    /// The printer's model name, or its address before it says.
    pub fn printer_name(&self) -> Option<String> {
        let ip = self.selected?;
        Some(
            self.attributes
                .as_ref()
                .map(|a| a.machine_name.trim())
                .filter(|n| !n.is_empty())
                .map_or_else(|| ip.to_string(), str::to_string),
        )
    }

    /// The tone of the chosen printer's state (see [`tone_of`]).
    pub fn tone(&self) -> Tone {
        match self.selected {
            None => Tone::Unknown,
            // Not heard from yet: neither good nor bad.
            Some(_) if !self.connected && self.last_event.is_none() => Tone::Unknown,
            Some(_) => tone_of(self.connected, self.status.as_ref()),
        }
    }

    /// The chosen printer's state in a word or two.
    pub fn state_text(&self) -> String {
        if self.selected.is_none() {
            return tr("no printer").into();
        }
        if !self.connected {
            return if self.last_event.is_some() {
                tr("offline").into()
            } else {
                tr("connecting…").into()
            };
        }
        let Some(s) = &self.status else {
            return tr("waiting…").into();
        };
        if s.is_printing()
            && let Some(p) = &s.print
        {
            if matches!(p.state, Some(PrintState::Paused | PrintState::Pausing)) {
                return tr("paused").into();
            }
            return trf("printing {}%", &[&p.progress_percent().unwrap_or(0)]);
        }
        tr(&s.machine().label()).into()
    }

    /// Total internal storage, when the printer reports it (the SDCP file
    /// list's `totalSize`; the Saturn 4 Ultra, firmware V1.5.2, sends none).
    pub fn storage_total(&self) -> Option<i64> {
        self.files
            .iter()
            .filter(|f| f.storage_type.unwrap_or(0) == 0)
            .filter_map(|f| f.total_size)
            .filter(|&t| t > 0)
            .max()
    }

    /// The chosen printer for the agent's `get_state`: what the printer
    /// chip and the Status section show.
    pub fn state_json(&self) -> Option<serde_json::Value> {
        let ip = self.selected?;
        let mut v = serde_json::json!({
            "address": ip.to_string(),
            "connected": self.connected,
            "state": self.state_text(),
        });
        if let Some(n) = self.printer_name() {
            v["name"] = n.into();
        }
        if let Some(a) = &self.attributes
            && let Some(free) = a.remaining_memory
        {
            v["free_storage_bytes"] = free.into();
            if let Some(t) = self.storage_total() {
                v["total_storage_bytes"] = t.into();
            }
        }
        if let Some(t) = self.status.as_ref().and_then(|s| s.uv_led_temp_c) {
            v["uv_led_c"] = t.into();
        }
        if let Some(d) = self.details_json() {
            v["details_open"] = d;
        }
        if let Some(n) = crate::print_live::json(self) {
            v["now_printing"] = n;
        }
        if let Some(u) = &self.upload
            && let Ok(p) = u.progress.lock()
        {
            v["sending"] = p.json();
        }
        Some(v)
    }

    /// The full printer screen.
    pub fn ui(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        self.screen_drawn = true;
        theme::section(ui, "Printers on this network", |ui| {
            ui.horizontal(|ui| {
                if Button::new("Find printers")
                    .icon(Icon::Search)
                    .enabled(self.discover_job.is_none())
                    .show(ui)
                    .clicked()
                {
                    self.discover(&ctx);
                }
                if self.discover_job.is_some() {
                    ui.spinner();
                }
            });
            let mut pick = None;
            for p in &self.discovered {
                let label = format!("{} ({})  {}", p.name, p.machine_name, p.ip);
                if Button::words(label)
                    .look(Look::Item)
                    .selected(self.selected == Some(p.ip))
                    .show(ui)
                    .clicked()
                {
                    pick = Some(p.ip);
                }
            }
            theme::field_row(ui, "IP address", |ui, name| {
                let connect = Button::new("Connect").icon(Icon::Wifi).show(ui);
                let field = TextField::new(&mut self.ip_text)
                    .size([ip_field_width(ui, &connect), size::ROW_H])
                    .show(ui)
                    .labelled_by(name);
                // The box holds the address already in use: a click selects
                // all of it, so typing replaces it instead of adding to it.
                if field.gained_focus() {
                    crate::ui_kit::select_all(ui.ctx(), field.id, &self.ip_text);
                }
                if field.changed() {
                    self.message = None;
                }
                let entered = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                if connect.clicked() || entered {
                    match parse_ip(&self.ip_text) {
                        Some(ip) => {
                            self.message = None;
                            pick = Some(ip);
                        }
                        None => {
                            self.message = Some((
                                trf(
                                    "\"{}\" is not an IP address. It looks like 192.168.1.20.",
                                    &[&self.ip_text.trim()],
                                ),
                                true,
                            ))
                        }
                    }
                }
            });
            if let Some(ip) = pick {
                self.select(ip);
            }
        });

        if let Some((m, err)) = &self.message {
            let color = if *err { color::error() } else { color::ok() };
            ui.label(Text::tinted(m, color));
        }

        let Some(ip) = self.selected else {
            // A Phrozen printer's note says where its videos are.
            crate::recordings::section(self, ui);
            return;
        };
        let live = self.live_shown;
        theme::section(ui, "Status", |ui| {
            theme::row(
                ui,
                "Printer",
                &self.printer_name().unwrap_or_else(|| ip.to_string()),
            );
            theme::row(ui, "Address", &ip.to_string());
            theme::row_with(
                ui,
                "State",
                Text::tinted(self.state_text(), self.tone().color()),
            );
            if let Some(s) = &self.status {
                // Not coloured: the printer reports no limit for it, and
                // Elegoo publishes none.
                if let Some(t) = s.uv_led_temp_c {
                    theme::row(ui, "UV LED", &format!("{t:.1} °C"));
                }
            }
            if let Some(a) = &self.attributes {
                if let Some(free) = a.remaining_memory {
                    let total = self.storage_total();
                    theme::row(ui, "Storage", &storage_text(free, total));
                    if let Some(t) = total {
                        let used = (t - free).clamp(0, t) as f32 / t as f32;
                        theme::progress(
                            ui,
                            egui::ProgressBar::new(used).desired_height(size::THIN_BAR),
                        );
                    }
                }
                if !a.firmware_version.is_empty() {
                    theme::row(ui, "Firmware", &a.firmware_version);
                }
            }
            // While a print runs, the Now printing view in the big area
            // shows it and has its buttons.
            if let Some(s) = &self.status
                && let Some(p) = &s.print
                && s.is_printing()
                && !live
            {
                theme::row(ui, "File", p.filename.as_deref().unwrap_or("-"));
                theme::row(
                    ui,
                    "Stage",
                    &p.state
                        .map(|x| tr(&x.label()).to_string())
                        .unwrap_or_default(),
                );
                let pct = p.progress_percent().unwrap_or(0);
                theme::progress(
                    ui,
                    egui::ProgressBar::new(f32::from(pct) / 100.0)
                        .fill(color::progress_fill())
                        .text(trf(
                            "{}% · layer {}/{}",
                            &[
                                &pct,
                                &p.current_layer.unwrap_or(0),
                                &p.total_layers.unwrap_or(0),
                            ],
                        )),
                );
                if let Some(ms) = p.remaining_ms() {
                    theme::row(ui, "Time left", &theme::duration(ms as f64 / 1000.0));
                }
                let paused = matches!(p.state, Some(PrintState::Paused | PrintState::Pausing));
                ui.horizontal(|ui| {
                    if Button::new("Pause")
                        .icon(Icon::Pause)
                        .enabled(!paused)
                        .show(ui)
                        .clicked()
                    {
                        self.confirm = Some(Control::Pause);
                    }
                    if Button::new("Resume")
                        .icon(Icon::Play)
                        .enabled(paused)
                        .show(ui)
                        .clicked()
                    {
                        self.confirm = Some(Control::Resume);
                    }
                    if Button::words(Text::error(tr("Stop")))
                        .icon(Icon::Stop)
                        .show(ui)
                        .clicked()
                    {
                        self.confirm = Some(Control::Stop);
                    }
                });
            }
        });

        if live {
            // The camera is in the Now printing view.
            theme::section(ui, "Camera", |ui| {
                ui.label(Text::muted(tr(
                    "The camera shows beside the print, on the left.",
                )));
            });
        } else {
            self.camera.ui(ui, ip);
        }

        if let Some(u) = &self.upload {
            theme::section(ui, "Sending", |ui| {
                let text = u.progress.lock().map(|p| p.text()).unwrap_or_default();
                theme::progress(
                    ui,
                    egui::ProgressBar::new(u.job.progress())
                        .fill(color::progress_fill())
                        .text(text),
                );
                if Button::new("Cancel").show(ui).clicked() {
                    u.job.cancel();
                }
            });
        }

        if let Some(name) = self.just_sent.clone() {
            let on_printer = self
                .files
                .iter()
                .find(|f| !f.is_folder && f.file_name() == name)
                .map(|f| f.name.clone());
            let idle = self.status.as_ref().is_some_and(|s| !s.is_printing());
            ui.horizontal_wrapped(|ui| {
                ui.label(trf("{} is on the printer.", &[&name]));
                let why = if on_printer.is_none() {
                    "Waiting for the printer to list it (Refresh below)"
                } else {
                    "The printer is busy"
                };
                if Button::new("Start printing it…")
                    .icon(Icon::Play)
                    .enabled(on_printer.is_some() && idle)
                    .show(ui)
                    .on_hover_text(tr("Asks before anything starts"))
                    .on_disabled_hover_text(why)
                    .clicked()
                    && let Some(path) = on_printer
                {
                    self.confirm = Some(Control::Start(path));
                    self.just_sent = None;
                }
                if Button::new("Not now").show(ui).clicked() {
                    self.just_sent = None;
                }
            });
        }

        theme::section(ui, "Files on the printer", |ui| {
            ui.horizontal(|ui| {
                if Button::new("Refresh")
                    .icon(Icon::Refresh)
                    .show(ui)
                    .accessible_name(tr("Refresh the file list"))
                    .clicked()
                {
                    self.thumbs.retry_missing();
                    self.refresh_files(&ctx);
                }
                if self.files_job.is_some() || self.delete_job.is_some() {
                    ui.spinner();
                }
            });
            let can_start = self.status.as_ref().is_some_and(|s| !s.is_printing());
            let deleting = self.delete_job.is_some();
            // Files are matched to past prints for their pictures: wait for
            // the history.
            let ask = self.history_job.is_none();
            let files: Vec<String> = self
                .files
                .iter()
                .filter(|f| !f.is_folder)
                .map(|f| f.name.clone())
                .collect();
            let mut confirm = None;
            let mut open = None;
            // In the panel's own scroll: a list box of its own would get
            // only the room left in sight, a row or two.
            let shown = shown_rows(files.len(), self.all_files);
            for path in &files[..shown] {
                let file = base_name(path);
                let key = file_key(path);
                let pic = if ask {
                    let (history, all) = (&self.history, &self.files);
                    self.thumbs
                        .get(&key, || file_sources(history, all, path))
                        .cloned()
                } else {
                    None
                };
                list_row(ui, |ui| {
                    if thumb(ui, pic.as_ref(), file).clicked() {
                        open = Some(Item {
                            list: List::Files,
                            key: path.clone(),
                        });
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let blocked = self.delete_blocked(path);
                        let delete = Button::words(Text::error(tr("Delete")))
                            .enabled(!deleting && blocked.is_none())
                            .show(ui)
                            .on_disabled_hover_text(
                                blocked.as_deref().unwrap_or("Deleting another file."),
                            )
                            .accessible_name(trf("Delete {}", &[&file]));
                        if delete.clicked() {
                            confirm = Some(Control::Delete(path.clone()));
                        }
                        if Button::new("Print…")
                            .icon(Icon::Play)
                            .enabled(can_start)
                            .show(ui)
                            .accessible_name(trf("Print {}…", &[&file]))
                            .clicked()
                        {
                            confirm = Some(Control::Start(path.clone()));
                        }
                        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            if row_name(ui, file).clicked() {
                                open = Some(Item {
                                    list: List::Files,
                                    key: path.clone(),
                                });
                            }
                        });
                    });
                });
            }
            if self.files_job.is_none() && self.files.is_empty() && self.connected {
                ui.label(Text::muted(tr("No files on the printer")));
            }
            more_rows(ui, files.len(), &mut self.all_files, "Show all {} files");
            if confirm.is_some() {
                self.confirm = confirm;
            }
            if open.is_some() {
                self.details.open = open;
            }
        });

        theme::section(ui, "Print history", |ui| {
            ui.horizontal(|ui| {
                if Button::new("Refresh")
                    .icon(Icon::Refresh)
                    .show(ui)
                    .accessible_name(tr("Refresh the print history"))
                    .clicked()
                {
                    self.thumbs.retry_missing();
                    self.refresh_history(&ctx);
                }
                if self.history_job.is_some() {
                    ui.spinner();
                }
            });
            let mut open = None;
            if self.history.is_empty() {
                let words = if !self.history_read || self.history_job.is_some() {
                    "Reading the print history…"
                } else {
                    "No past prints yet"
                };
                ui.label(Text::muted(tr(words)));
            }
            // In the panel's own scroll, as the files are.
            let shown = shown_rows(self.history.len(), self.all_history);
            for h in &self.history[..shown] {
                let item = Item {
                    list: List::History,
                    key: h.task_id.clone(),
                };
                let url = h.thumbnail.clone().filter(|u| !u.is_empty());
                let pic = self.thumbs.get(&task_key(&h.task_id), || {
                    url.into_iter().map(Source::Url).collect()
                });
                list_row(ui, |ui| {
                    if thumb(ui, pic, h.file_name()).clicked() {
                        open = Some(item.clone());
                    }
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = space::XXS;
                        if row_name(ui, h.file_name()).clicked() {
                            open = Some(item.clone());
                        }
                        // A past print's outcome reads by its word,
                        // muted as the details after it; a failure in
                        // the fault colour. One line of words, so the
                        // row keeps its picture's height.
                        let (text, color) = match h.status {
                            Some(TaskStatus::Completed) => (tr("completed"), color::muted()),
                            Some(TaskStatus::Failed) => (tr("failed"), color::error()),
                            Some(TaskStatus::Stopped) => (tr("stopped"), color::muted()),
                            _ => (tr("other"), color::muted()),
                        };
                        let mut more = Vec::new();
                        if let Some(n) = h.layers_printed {
                            more.push(trf("{} layers", &[&n]));
                        }
                        if let (Some(b), Some(e)) = (h.begin_time, h.end_time)
                            && e >= b
                        {
                            more.push(theme::duration((e - b) as f64));
                        }
                        let font = egui::TextStyle::Body.resolve(ui.style());
                        let mut job = egui::text::LayoutJob::default();
                        job.append(text, 0.0, egui::TextFormat::simple(font.clone(), color));
                        if !more.is_empty() {
                            job.append(
                                &more.join(" · "),
                                space::S,
                                egui::TextFormat::simple(font, color::muted()),
                            );
                        }
                        ui.add(egui::Label::new(job).truncate());
                    });
                });
            }
            more_rows(
                ui,
                self.history.len(),
                &mut self.all_history,
                "Show all {} past prints",
            );
            if open.is_some() {
                self.details.open = open;
            }
        });

        crate::recordings::section(self, ui);
    }

    /// The items of `list` in the order shown, by key.
    fn keys(&self, list: List) -> Vec<String> {
        match list {
            List::Files => self
                .files
                .iter()
                .filter(|f| !f.is_folder)
                .map(|f| f.name.clone())
                .collect(),
            List::History => self.history.iter().map(|h| h.task_id.clone()).collect(),
        }
    }

    /// The item of `list` named `name` (a file name, or a past print's file
    /// name: the latest print of it), or the `number`th (from 1).
    pub fn find_item(
        &self,
        list: List,
        name: Option<&str>,
        number: Option<usize>,
    ) -> Result<Item, String> {
        let keys = self.keys(list);
        let key = match (name, number) {
            (Some(n), _) => match list {
                List::Files => keys.into_iter().find(|k| base_name(k) == n),
                List::History => self
                    .history
                    .iter()
                    .find(|h| h.file_name() == n || h.task_id == n)
                    .map(|h| h.task_id.clone()),
            },
            (None, Some(i)) => i.checked_sub(1).and_then(|i| keys.get(i).cloned()),
            (None, None) => None,
        };
        key.map(|key| Item { list, key })
            .ok_or_else(|| format!("no such item in the printer's {}", list.name()))
    }

    /// Where the open item's bigger picture comes from.
    fn details_source(&self, item: &Item) -> Option<Source> {
        match item.list {
            List::History => self
                .history
                .iter()
                .find(|h| h.task_id == item.key)?
                .thumbnail
                .clone()
                .map(Source::Url),
            List::Files => {
                let name = base_name(&item.key);
                name.to_ascii_lowercase().ends_with(".goo").then(|| {
                    let dir = crate::printer_thumbs::local_folder(
                        self.history.iter().map(|h| h.task_name.as_str()),
                        |n| self.files.iter().any(|f| f.file_name() == n),
                    );
                    Source::FileHead(format!("{dir}{name}"))
                })
            }
        }
    }

    /// Fetch the open pop-up's picture; close it when its item is gone (a
    /// file deleted, the lists read again).
    fn poll_details(&mut self, ctx: &egui::Context) {
        if let Some(item) = &self.details.open
            && !self.keys(item.list).contains(&item.key)
        {
            self.details.open = None;
        }
        let source = self
            .details
            .open
            .as_ref()
            .and_then(|i| self.details_source(i));
        let fetch = self.thumbs.fetch();
        // Pictures are asked for only while the printer is connected.
        let source = source.filter(|_| self.connected);
        self.details.poll(ctx, &fetch, source);
    }

    /// What the pop-up shows of the open item.
    pub fn details_view(&self) -> Option<View> {
        let item = self.details.open.as_ref()?;
        let keys = self.keys(item.list);
        let at = keys.iter().position(|k| *k == item.key)?;
        let can_start = self.status.as_ref().is_some_and(|s| !s.is_printing());
        let start = |path: &String| {
            if can_start {
                Ok(path.clone())
            } else {
                Err(tr("The printer is busy").to_string())
            }
        };
        Some(match item.list {
            List::Files => {
                let path = &item.key;
                let file = self.files.iter().find(|f| f.name == *path)?;
                let head = self.details.head(item);
                let under = head
                    .map(|h| h.header.profile_name.text().trim().to_string())
                    .filter(|p| !p.is_empty())
                    .map(|p| ("Resin profile".to_string(), p));
                let delete = match self.delete_blocked(path) {
                    Some(why) => Err(why),
                    None if self.delete_job.is_some() => Err("Deleting another file.".into()),
                    None => Ok(path.clone()),
                };
                View {
                    title: base_name(path).to_string(),
                    place: trf("On the printer · {} of {}", &[&(at + 1), &keys.len()]),
                    outcome: None,
                    under,
                    facts: crate::printer_details::file_facts(file, head, &self.history),
                    print: Some(start(path)),
                    delete: Some(delete),
                    other: self
                        .history
                        .iter()
                        .find(|h| h.file_name() == file.file_name())
                        .map(|h| Item {
                            list: List::History,
                            key: h.task_id.clone(),
                        }),
                }
            }
            List::History => {
                let h = self.history.iter().find(|h| h.task_id == item.key)?;
                let file = self
                    .files
                    .iter()
                    .find(|f| !f.is_folder && f.file_name() == h.file_name());
                View {
                    title: h.file_name().to_string(),
                    place: trf("Past print · {} of {}", &[&(at + 1), &keys.len()]),
                    outcome: Some(crate::printer_details::outcome(h)),
                    under: None,
                    facts: crate::printer_details::print_facts(h),
                    print: file.map(|f| start(&f.name)),
                    delete: None,
                    other: file.map(|f| Item {
                        list: List::Files,
                        key: f.name.clone(),
                    }),
                }
            }
        })
    }

    /// The open pop-up's facts, for agents.
    pub fn details_json(&self) -> Option<serde_json::Value> {
        self.details.json(&self.details_view()?)
    }

    /// The pop-up of one file or past print, over the printer screen.
    fn details_dialog(&mut self, ctx: &egui::Context) {
        let Some(view) = self.details_view() else {
            self.details.open = None;
            return;
        };
        let Some(act) = self.details.show(ctx, &view) else {
            return;
        };
        match act {
            Action::Close => self.details.open = None,
            Action::Step(d) => {
                if let Some(item) = &self.details.open {
                    let keys = self.keys(item.list);
                    if let Some(at) = keys.iter().position(|k| *k == item.key) {
                        let to = (at as i64 + i64::from(d)).clamp(0, keys.len() as i64 - 1);
                        self.details.open = Some(Item {
                            list: item.list,
                            key: keys[to as usize].clone(),
                        });
                    }
                }
            }
            // The pop-up waits behind the question; it closes once the
            // print or the delete is agreed to.
            Action::Print(path) => self.confirm = Some(Control::Start(path)),
            Action::Delete(path) => self.confirm = Some(Control::Delete(path)),
            Action::Show(item) => self.details.open = Some(item),
        }
    }

    /// The pop-up of a file or past print, then the confirmation dialog for
    /// print control; nothing is sent without that confirmation.
    pub fn confirm_dialog(&mut self, ctx: &egui::Context) {
        // Shown only over the printer screen, and never over a question.
        if !std::mem::take(&mut self.screen_drawn) {
            self.details.open = None;
        } else if self.confirm.is_none() {
            self.details_dialog(ctx);
        }
        let Some(action) = self.confirm.clone() else {
            return;
        };
        let mut close = false;
        egui::Window::new(tr("Confirm"))
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.label(action.describe());
                ui.horizontal(|ui| {
                    if Button::new("Cancel").show(ui).clicked() {
                        close = true;
                    }
                    let yes = match action {
                        Control::Stop => Text::error(tr("Stop print")),
                        _ => Text::strong(tr("Yes")),
                    };
                    if Button::words(yes).show(ui).clicked() {
                        self.run_control(ctx, action.clone());
                        self.details.open = None;
                        close = true;
                    }
                });
            });
        if close {
            self.confirm = None;
        }
    }

    pub fn shutdown(&mut self) {
        self.camera.shutdown();
        self.stop_watching();
        if let Some(u) = &self.upload {
            u.job.cancel();
        }
        crate::recordings::cancel(self);
    }
}

/// The resin's name and layer height, short enough for the top bar
/// (its full name, with the printer it is for, is in the chip's tooltip).
fn short_resin(r: &rs_core::ResinProfile) -> String {
    let mut words: Vec<&str> = Vec::new();
    for w in [r.name.trim(), r.color.trim()] {
        if !w.is_empty() && !words.contains(&w) {
            words.push(w);
        }
    }
    if words.is_empty() {
        words.push(r.brand.trim());
    }
    // `{}` writes 50.0 as 50.
    format!("{} {} µm", words.join(" "), r.normal.layer_height_um)
}

/// The printer card at the top of the right panel, always in sight: a
/// drawing of the printer the slices are for, its name, the resin in use,
/// and the connected printer's state. A click opens the details, with the
/// printer and resin pickers.
pub fn chip(app: &mut crate::app::App, ui: &mut egui::Ui) {
    let other = crate::printer_match::mismatch(app);
    let p = &app.printer_ui;
    let tone = if other.is_some() || (p.selected.is_none() && p.is_discovering()) {
        Tone::Attention
    } else {
        p.tone()
    };
    let status = match (&other, p.printer_name()) {
        (Some(m), _) => trf("Connected: {}", &[&m.connected]),
        (None, Some(n)) => format!("{n} · {}", p.state_text()),
        (None, None) if p.is_discovering() => tr("Looking for printers…").into(),
        (None, None) => tr("Not connected").into(),
    };
    let resin = short_resin(&app.resin);
    let mut details = vec![trf("Slicing for: {}", &[&app.printer.name])];
    details.push(trf("Resin: {}", &[&app.resin.identity()]));
    if let Some(ip) = p.selected {
        details.push(format!("{status} · {ip}"));
    }
    if let Some(m) = &other {
        details.push(m.why());
    }
    details.push(tr("Click for details and to change the printer or resin").into());
    let width = ui.available_width();
    // The hover wash goes under the card's words, painted once the card's
    // size is known.
    let wash = ui.painter().add(egui::Shape::Noop);
    let card = Surface::outlined_card()
        .inner_margin(egui::Margin::same(space::S as i8))
        .show(ui, |ui| {
            // Edge to edge with the steps and sections under it: the
            // margin and the 1-point outline on each side.
            ui.set_width(width - 2.0 * (space::S + 1.0));
            // The words sit centred on the drawing beside them (the
            // drawing's height bounds the row, so it does not take the
            // panel's).
            let row = egui::vec2(ui.available_width(), 52.0);
            let centred = egui::Layout::left_to_right(egui::Align::Center);
            ui.allocate_ui_with_layout(row, centred, |ui| {
                let (pic, _) =
                    ui.allocate_exact_size(egui::Vec2::splat(52.0), egui::Sense::hover());
                crate::printer_list::picture(ui, pic, &app.printer.model_code);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = space::XXS;
                    ui.add(egui::Label::new(Text::title(&app.printer.name)).truncate());
                    ui.add(egui::Label::new(Text::muted(&resin)).truncate());
                    ui.horizontal(|ui| {
                        // A line of words, not a row of controls: no
                        // control's height, so the words sit centred on
                        // the drawing.
                        ui.spacing_mut().interact_size.y = 0.0;
                        StatusDot::show(ui, tone.color());
                        ui.add(egui::Label::new(Text::muted(&status)).truncate());
                    });
                });
            });
            // Said in full, under the row: sending waits for a switch back.
            if other.is_some() {
                ui.add(
                    egui::Label::new(Text::warn(tr(
                        "Not the printer chosen: sending to it is blocked",
                    )))
                    .wrap(),
                );
            }
        });
    let resp = ui
        .interact(
            card.response.rect,
            egui::Id::unique("printer card"),
            egui::Sense::click(),
        )
        .on_hover_text(details.join("\n"));
    resp.widget_info(|| {
        egui::WidgetInfo::labeled(egui::Role::Button, true, tr("Printer and resin details"))
    });
    if resp.hovered() || app.printer_ui.chip_open {
        ui.painter().set(
            wash,
            egui::Shape::rect_filled(card.response.rect, radius::CARD, color::button_hover()),
        );
    }
    ui.add_space(4.0);
    if resp.clicked() {
        app.printer_ui.chip_open = !app.printer_ui.chip_open;
    }
    let mut open = app.printer_ui.chip_open;
    // As wide as the card it drops from, edge to edge, with a card's
    // margin inside.
    let margin = space::BOX_MARGIN;
    let inner = card.response.rect.width() - 2.0 * f32::from(margin) - 2.0;
    egui::Popup::from_response(&resp)
        .open_bool(&mut open)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .align(egui::RectAlign::BOTTOM_START)
        .gap(4.0)
        .frame(Surface::popup(ui.style()).inner_margin(margin))
        .show(|ui| {
            ui.set_width(inner);
            chip_menu(app, ui);
        });
    app.printer_ui.chip_open = open;
}

/// The printer chip's menu: the chosen printer, then the printer and resin
/// pickers.
fn chip_menu(app: &mut crate::app::App, ui: &mut egui::Ui) {
    theme::section(ui, "Connected printer", |ui| chip_printer(app, ui));
    theme::section(ui, "Printer and resin", |ui| {
        let (editing, listing) = (app.settings.open, app.printer_list.open);
        crate::settings_ui::pickers(app, ui);
        // A window opened from here takes over: the menu goes.
        if (app.settings.open && !editing) || (app.printer_list.open && !listing) {
            ui.close();
        }
    });
}

/// The chosen printer in the chip's menu, and the way to its screen;
/// when it is not the printer chosen, why sending is blocked and the way
/// back.
fn chip_printer(app: &mut crate::app::App, ui: &mut egui::Ui) {
    if let Some(m) = crate::printer_match::mismatch(app) {
        ui.add(egui::Label::new(Text::warn(m.why())).wrap());
        if crate::printer_match::switch_back_button(app, ui, &m) {
            ui.close();
        }
    }
    let p = &app.printer_ui;
    match p.selected {
        Some(ip) => {
            theme::row(ui, "Name", &p.printer_name().unwrap_or_default());
            theme::row_with(ui, "State", Text::tinted(p.state_text(), p.tone().color()));
            theme::row(ui, "Address", &ip.to_string());
            if let Some(free) = p.attributes.as_ref().and_then(|a| a.remaining_memory) {
                theme::row(ui, "Storage", &storage_text(free, p.storage_total()));
            }
        }
        None => {
            ui.label(Text::muted(tr("No printer connected")));
        }
    }
    if Button::new("Open printer screen")
        .icon(Icon::Printer)
        .show(ui)
        .clicked()
    {
        app.screen = crate::app::Screen::Printer;
        ui.close();
    }
}

/// Is an upload running (for disabling the send button).
pub fn uploading(p: &PrinterUi) -> bool {
    p.upload.as_ref().is_some_and(|u| !u.job.is_finished())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delete_confirmation_names_the_file() {
        assert_eq!(
            Control::Delete("/local/cube.goo".into()).describe(),
            "Delete \"cube.goo\" from the printer? This cannot be undone."
        );
    }

    #[test]
    fn deleting_the_printing_file_is_refused() {
        // Not printing: anything may go.
        assert_eq!(
            delete_refusal(false, Some("cube.goo"), "/local/cube.goo"),
            None
        );
        // The status may name the file with or without its folder.
        assert!(delete_refusal(true, Some("cube.goo"), "/local/cube.goo").is_some());
        assert!(delete_refusal(true, Some("/local/cube.goo"), "/local/cube.goo").is_some());
        // Other files may be deleted during a print.
        assert_eq!(
            delete_refusal(true, Some("cube.goo"), "/local/other.goo"),
            None
        );
        // Printing an unknown file protects them all.
        assert!(delete_refusal(true, None, "/local/other.goo").is_some());
    }
}
