//! Recordings: the time-lapse videos the network printer keeps of its
//! prints, listed on the printer screen and downloaded to a folder on this
//! computer (by default ~/Movies/OffGrid Slicer). Reading only: nothing on
//! the printer is deleted, started or changed. Agents get the same list
//! and downloads through `list_recordings` and `download_recording`.
//!
//! The printer keeps about [`rec::KEEPS_ABOUT`] videos and replaces the
//! oldest by itself, so the section says so beside Download all.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use eframe::egui;
use rs_printer::recordings::{self as rec, DownloadOptions, Recording, VideoFacts};
use serde_json::{Value, json};

use crate::i18n::{tr, trf};
use crate::icons::Icon;
use crate::jobs::{Job, take_done};
use crate::printer_details::{Item, List};
use crate::printer_thumbs::Source;
use crate::printer_ui::PrinterUi;
use crate::theme;
use crate::ui_kit::tokens::size;
use crate::ui_kit::tokens::space;
use crate::ui_kit::{Button, Text};

/// What the section says when the time-lapse setting is off.
pub const TIME_LAPSE_OFF: &str =
    "Time-lapse is off on this printer; turn it on in the printer's settings to record prints";
/// What it says for a Phrozen printer, whose videos only its phone app reaches.
pub const PHROZEN_GO: &str = "Phrozen keeps its time-lapse videos in the Phrozen GO app; this app cannot reach them over your network";
/// Beside Download all.
pub const KEEPS: &str = "The printer keeps only about 20 videos and replaces the oldest: download the ones you want to keep";

/// Where recordings go unless the person picked another folder.
pub fn default_folder() -> PathBuf {
    rs_core::profiles::home_dir()
        .map(|h| h.join("Movies").join("OffGrid Slicer"))
        .unwrap_or_else(|| PathBuf::from("OffGrid Slicer"))
}

/// A recording's state, as its row shows it.
#[derive(Debug, Clone, PartialEq)]
pub enum RowState {
    /// On the printer, not downloaded.
    OnPrinter,
    /// Partly downloaded (cancelled, or the app closed meanwhile): this
    /// many bytes are kept in its hidden part file, and Resume carries on.
    Partial(u64),
    /// In a running Download all, its turn still to come.
    Waiting,
    /// Coming in: bytes so far and the whole.
    Downloading { done: u64, total: u64 },
    /// In the folder, as this file.
    Saved(PathBuf),
    /// The last try failed, saying why (Retry carries on).
    Failed(String),
}

impl RowState {
    /// Its name for agents.
    pub fn id(&self) -> &'static str {
        match self {
            Self::OnPrinter => "on_printer",
            Self::Partial(_) => "partly_downloaded",
            Self::Waiting => "waiting",
            Self::Downloading { .. } => "downloading",
            Self::Saved(_) => "downloaded",
            Self::Failed(_) => "failed",
        }
    }
}

/// How one download of a batch ended.
#[derive(Debug, Clone)]
enum Outcome {
    Saved(PathBuf),
    Failed(String),
    Cancelled,
}

/// A running download of one or more recordings, shared with its thread.
#[derive(Debug, Default)]
struct Progress {
    /// The task id coming in now.
    current: Option<String>,
    done: u64,
    total: u64,
    /// Bytes of the recordings finished before the current one.
    before: u64,
    /// Bytes of them all (sizes known before it started).
    all_bytes: u64,
    files_done: usize,
    /// How each ended, taken by [`poll`] as they come.
    ended: Vec<(String, Outcome)>,
}

/// A download of recordings, one at a time.
pub struct Batch {
    job: Job<()>,
    /// Task ids, in the order they come.
    pub ids: Vec<String>,
    progress: Arc<Mutex<Progress>>,
}

fn lock(m: &Mutex<Progress>) -> std::sync::MutexGuard<'_, Progress> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A video's path on the printer and what reading its facts gave.
type Fact = (String, Result<VideoFacts, String>);

/// The recordings part of the printer screen.
#[derive(Default)]
pub struct Recordings {
    /// The folder picked (from the preferences); `None` is the default.
    pub folder: Option<PathBuf>,
    /// The printer's web server and how long to wait (tests point it at
    /// a stand-in).
    pub opts: DownloadOptions,
    /// The printer chosen for slicing is a Phrozen.
    pub phrozen: bool,
    /// Size and length of each video, by its path on the printer.
    facts: HashMap<String, Result<VideoFacts, String>>,
    facts_job: Option<Job<Vec<Fact>>>,
    /// Recordings found in the folder, by task id.
    saved: HashMap<String, PathBuf>,
    /// The folder `saved` was checked in, and for which facts.
    checked: Option<(PathBuf, usize)>,
    failed: HashMap<String, String>,
    /// Bytes kept in the part file of a partly downloaded recording, by
    /// task id.
    kept: HashMap<String, u64>,
    pub batch: Option<Batch>,
    /// Change… was clicked: the app opens the folder window.
    pub pick_folder: bool,
    /// The recording to scroll into sight once (by task id): "See its
    /// time-lapse in Recordings" under an ended print.
    pub reveal: Option<String>,
}

impl Recordings {
    /// The folder downloads go to.
    pub fn folder(&self) -> PathBuf {
        self.folder.clone().unwrap_or_else(default_folder)
    }

    /// Forget the previous printer's videos.
    pub fn for_printer(&mut self) {
        self.facts.clear();
        self.facts_job = None;
        self.saved.clear();
        self.checked = None;
        self.failed.clear();
        self.kept.clear();
    }

    /// The history was read again: videos whose facts could not be read
    /// are tried again, and the folder looked at again.
    pub fn history_changed(&mut self) {
        self.facts.retain(|_, f| f.is_ok());
        self.checked = None;
    }

    /// Sizes and lengths still being read.
    pub fn loading(&self) -> bool {
        self.facts_job.is_some()
    }

    /// A video's size, when known.
    fn size(&self, r: &Recording) -> Option<u64> {
        self.facts.get(&r.video_path)?.as_ref().ok().map(|f| f.size)
    }

    fn length_s(&self, r: &Recording) -> Option<f64> {
        self.facts
            .get(&r.video_path)?
            .as_ref()
            .ok()
            .and_then(|f| f.length_s)
    }

    /// What its row shows.
    pub fn state(&self, task_id: &str) -> RowState {
        if let Some(b) = &self.batch {
            let p = lock(&b.progress);
            if p.current.as_deref() == Some(task_id) {
                return RowState::Downloading {
                    done: p.done,
                    total: p.total,
                };
            }
            let ended = p.ended.iter().any(|(id, _)| id == task_id);
            let index = b.ids.iter().position(|id| id == task_id);
            let current = p
                .current
                .as_ref()
                .and_then(|c| b.ids.iter().position(|id| id == c));
            if !ended && index.is_some_and(|i| current.is_none_or(|c| i > c)) {
                return RowState::Waiting;
            }
        }
        // Still there: a file moved or deleted since is not saved.
        if let Some(p) = self.saved.get(task_id).filter(|p| p.is_file()) {
            return RowState::Saved(p.clone());
        }
        if let Some(e) = self.failed.get(task_id) {
            return RowState::Failed(e.clone());
        }
        if let Some(&kept) = self.kept.get(task_id) {
            return RowState::Partial(kept);
        }
        RowState::OnPrinter
    }

    /// The running download's share done (0 to 1), files done and how
    /// many, and bytes done of all.
    pub fn batch_progress(&self) -> Option<(f32, usize, usize, u64, u64)> {
        let b = self.batch.as_ref()?;
        let p = lock(&b.progress);
        let bytes = p.before + p.done;
        let share = if p.all_bytes > 0 {
            bytes as f32 / p.all_bytes as f32
        } else {
            0.0
        };
        Some((share, p.files_done, b.ids.len(), bytes, p.all_bytes))
    }
}

/// The recordings on the printer, in its history's order (newest first:
/// its clock may not be set, so dates do not order them).
pub fn list(p: &PrinterUi) -> Vec<Recording> {
    Recording::from_history(&p.history)
}

/// When it was filmed, if the printer's clock gave a believable date.
pub fn date(r: &Recording) -> Option<String> {
    crate::printer_details::date_time(r.begin_time?)
}

/// The name it is saved under: the print's name and its date, or the
/// printer's number for the video when there is no date.
pub fn file_name(r: &Recording) -> String {
    r.save_name(date(r).map(|d| d.replace(':', ".")).as_deref())
}

/// Bytes in a recording's part file in `dir`, if any came.
fn kept_bytes(dir: &Path, r: &Recording) -> Option<u64> {
    std::fs::metadata(rec::part_path(dir, &file_name(r)))
        .ok()
        .map(|m| m.len())
        .filter(|&n| n > 0)
}

/// Read what arrived and start what is due: the facts of new videos, the
/// files already in the folder, the downloads that ended.
pub fn poll(p: &mut PrinterUi, ctx: &egui::Context) {
    let list = list(p);
    let ip = p.selected;
    let r = &mut p.recordings;
    if let Some(found) = take_done(&mut r.facts_job) {
        r.facts.extend(found);
    }
    let mut finished = false;
    let dir = r.folder();
    if let Some(b) = &mut r.batch {
        // Polled first: once it has ended, every outcome is in.
        let done = b.job.poll().is_some();
        let ended: Vec<(String, Outcome)> = std::mem::take(&mut lock(&b.progress).ended);
        for (id, outcome) in ended {
            // What its part file keeps now (nothing once saved).
            match list
                .iter()
                .find(|x| x.task_id == id)
                .and_then(|x| kept_bytes(&dir, x))
            {
                Some(n) => r.kept.insert(id.clone(), n),
                None => r.kept.remove(&id),
            };
            match outcome {
                Outcome::Saved(path) => {
                    r.failed.remove(&id);
                    r.saved.insert(id, path);
                }
                Outcome::Failed(e) => {
                    r.failed.insert(id, e);
                }
                Outcome::Cancelled => {}
            }
        }
        finished = done;
    }
    if finished && let Some(b) = r.batch.take() {
        let saved = b.ids.iter().filter(|id| r.saved.contains_key(*id)).count();
        let failed = b.ids.iter().filter(|id| r.failed.contains_key(*id)).count();
        let folder = r.folder();
        let to = short_path(&folder);
        p.message = Some(if failed > 0 {
            let said = if saved == 1 {
                trf(
                    "{} recording downloaded, {} failed: Retry carries on where each stopped",
                    &[&saved, &failed],
                )
            } else {
                trf(
                    "{} recordings downloaded, {} failed: Retry carries on where each stopped",
                    &[&saved, &failed],
                )
            };
            (said, true)
        } else if b.job.cancelled() {
            (
                tr("Download cancelled: Resume carries on where it stopped").into(),
                false,
            )
        } else if saved == 1 {
            (trf("{} recording downloaded to {}", &[&saved, &to]), false)
        } else {
            (trf("{} recordings downloaded to {}", &[&saved, &to]), false)
        });
        return;
    }
    if r.facts_job.is_none()
        && let Some(ip) = ip
    {
        let missing: Vec<String> = list
            .iter()
            .filter(|x| !r.facts.contains_key(&x.video_path))
            .map(|x| x.video_path.clone())
            .collect();
        if !missing.is_empty() {
            let opts = r.opts.clone();
            r.facts_job = Some(Job::spawn("Reading recordings", ctx, move |ctl| {
                let n = missing.len();
                missing
                    .into_iter()
                    .enumerate()
                    .map(|(i, path)| {
                        ctl.set_progress(i as f64 / n as f64);
                        let f = rec::video_facts(ip, &path, &opts).map_err(|e| e.to_string());
                        (path, f)
                    })
                    .collect()
            }));
        }
    }
    let key = (r.folder(), r.facts.len());
    if r.checked.as_ref() != Some(&key) {
        let dir = key.0.clone();
        for x in &list {
            if let Some(size) = r.size(x) {
                match rec::already_saved(&dir, &file_name(x), size) {
                    Some(path) => {
                        r.saved.insert(x.task_id.clone(), path);
                    }
                    None => {
                        r.saved.remove(&x.task_id);
                    }
                }
            }
            // A part left by a cancel, or by the app closing meanwhile.
            match kept_bytes(&dir, x).filter(|_| !r.saved.contains_key(&x.task_id)) {
                Some(n) => r.kept.insert(x.task_id.clone(), n),
                None => r.kept.remove(&x.task_id),
            };
        }
        r.checked = Some(key);
    }
}

/// Start downloading the recordings with these task ids, one at a time,
/// as their Download (or Download all) does. Those already in the folder
/// (same name and size) are skipped. Answers with how many will come.
pub fn start(p: &mut PrinterUi, ctx: &egui::Context, ids: &[String]) -> Result<usize, String> {
    let Some(ip) = p.selected else {
        return Err(tr("Choose a printer first.").into());
    };
    let list = list(p);
    let r = &mut p.recordings;
    if r.batch.is_some() {
        return Err(tr("A download is already running.").into());
    }
    let dir = r.folder();
    let mut items = Vec::new();
    let mut all_bytes = 0;
    for id in ids {
        let Some(x) = list.iter().find(|x| &x.task_id == id) else {
            continue;
        };
        let name = file_name(x);
        let size = r.size(x);
        if let Some(size) = size
            && let Some(path) = rec::already_saved(&dir, &name, size)
        {
            r.saved.insert(id.clone(), path);
            continue;
        }
        r.failed.remove(id);
        all_bytes += size.unwrap_or(0);
        items.push((id.clone(), x.video_path.clone(), name));
    }
    if items.is_empty() {
        return Ok(0);
    }
    let progress = Arc::new(Mutex::new(Progress {
        all_bytes,
        ..Progress::default()
    }));
    let shared = progress.clone();
    let opts = r.opts.clone();
    let n = items.len();
    let ids: Vec<String> = items.iter().map(|i| i.0.clone()).collect();
    let job = Job::spawn("Downloading recordings", ctx, move |ctl| {
        for (id, path, name) in items {
            if ctl.cancel_flag().load(std::sync::atomic::Ordering::Relaxed) {
                lock(&shared).ended.push((id, Outcome::Cancelled));
                continue;
            }
            {
                let mut p = lock(&shared);
                p.current = Some(id.clone());
                p.done = 0;
                p.total = 0;
            }
            let report = |done: u64, total: u64| {
                let mut p = lock(&shared);
                p.done = done;
                p.total = total;
                let share = if p.all_bytes > 0 {
                    (p.before + done) as f64 / p.all_bytes as f64
                } else {
                    (p.files_done as f64 + done as f64 / total.max(1) as f64) / n as f64
                };
                drop(p);
                ctl.set_progress(share);
            };
            let got = rec::download(ip, &path, &dir, &name, &opts, &report, ctl.cancel_flag());
            let mut p = lock(&shared);
            p.current = None;
            p.before += p.total;
            p.files_done += 1;
            let outcome = match got {
                Ok(file) => {
                    log::info!("recording saved: {}", file.display());
                    Outcome::Saved(file)
                }
                Err(rs_printer::Error::Cancelled) => Outcome::Cancelled,
                Err(e) => {
                    log::warn!("recording download failed: {e}");
                    Outcome::Failed(e.to_string())
                }
            };
            p.ended.push((id, outcome));
        }
    });
    r.batch = Some(Batch { job, ids, progress });
    Ok(n)
}

/// Download every recording not in the folder yet, as Download all does.
pub fn start_all(p: &mut PrinterUi, ctx: &egui::Context) -> Result<usize, String> {
    let ids: Vec<String> = list(p).into_iter().map(|x| x.task_id).collect();
    start(p, ctx, &ids)
}

/// Stop the running download; what came is kept for the next try.
pub fn cancel(p: &mut PrinterUi) -> bool {
    match &p.recordings.batch {
        Some(b) => {
            b.job.cancel();
            true
        }
        None => false,
    }
}

/// Open the folder window for Change…; the folder picked becomes the
/// recordings folder (kept in the preferences).
pub fn pick_folder(app: &mut crate::app::App) {
    let mut start = app.printer_ui.recordings.folder();
    while !start.is_dir() {
        match start.parent() {
            Some(up) => start = up.to_path_buf(),
            None => break,
        }
    }
    crate::file_window::ask(
        &mut app.file_window,
        rfd::AsyncFileDialog::new()
            .set_title(tr("Choose where recordings are saved"))
            .set_directory(&start),
        crate::file_window::Pick::Folder,
        |app, _, paths| {
            if let Some(dir) = paths.into_iter().next() {
                set_folder(app, dir);
            }
        },
    );
}

/// Use `dir` for recordings from now on, as picking it in Change… does.
pub fn set_folder(app: &mut crate::app::App, dir: PathBuf) {
    app.message = Some((
        trf("Recordings will be saved to {}", &[&short_path(&dir)]),
        false,
    ));
    app.printer_ui.recordings.folder = Some(dir.clone());
    app.settings.prefs.recordings_dir = Some(dir);
    app.settings.mark_prefs();
}

/// `path` with the home folder written `~`.
pub fn short_path(path: &Path) -> String {
    if let Some(home) = rs_core::profiles::home_dir()
        && let Ok(rest) = path.strip_prefix(&home)
    {
        return format!("~/{}", rest.display());
    }
    path.display().to_string()
}

fn megabytes(bytes: u64) -> String {
    format!("{:.1} MB", bytes as f64 / 1e6)
}

/// Show a downloaded file in Finder (not from tests).
fn reveal(file: &Path) -> Result<(), String> {
    if cfg!(test) {
        return Ok(());
    }
    crate::external::reveal_file(file)
}

/// Open the folder in Finder, made first if it is not there yet.
fn open_folder(dir: &Path) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    if cfg!(test) {
        return Ok(());
    }
    crate::external::open_folder(dir)
}

/// The note for a Phrozen printer, unless a Phrozen printer on the
/// network answers as an SDCP printer (then its list works as any other).
fn phrozen_note(p: &PrinterUi) -> bool {
    let answering = p.connected
        && p.attributes
            .as_ref()
            .is_some_and(|a| a.brand_name.to_ascii_lowercase().contains("phrozen"));
    p.recordings.phrozen && !answering
}

/// The Recordings section of the printer screen.
pub fn section(p: &mut PrinterUi, ui: &mut egui::Ui) {
    if p.selected.is_none() && !p.recordings.phrozen {
        return;
    }
    let ctx = ui.ctx().clone();
    theme::section(ui, "Recordings", |ui| {
        if phrozen_note(p) {
            ui.label(Text::muted(tr(PHROZEN_GO)));
        }
        if p.selected.is_none() {
            return;
        }
        if p.status.as_ref().and_then(|s| s.time_lapse_on) == Some(false) {
            ui.label(Text::warn(tr(TIME_LAPSE_OFF)));
        }
        let folder = p.recordings.folder();
        theme::field_row(ui, "Save to", |ui, name| {
            if Button::new("Change…")
                .icon(Icon::ChooseFolder)
                .show(ui)
                .accessible_name(tr("Change the recordings folder"))
                .clicked()
            {
                p.recordings.pick_folder = true;
            }
            ui.add(egui::Label::new(short_path(&folder)).truncate())
                .labelled_by(name)
                .on_hover_text(folder.display().to_string());
        });
        let list = list(p);
        let running = p.recordings.batch.is_some();
        // Wrapped: in a narrow panel "Open folder" goes under.
        ui.horizontal_wrapped(|ui| {
            if Button::new("Download all")
                .icon(Icon::SaveFile)
                .enabled(!running && !list.is_empty())
                .show(ui)
                .accessible_name(tr("Download all recordings"))
                .clicked()
            {
                match start_all(p, &ctx) {
                    Ok(0) => {
                        p.message =
                            Some((tr("Every recording is already downloaded.").into(), false));
                    }
                    Ok(_) => {}
                    Err(e) => p.message = Some((e, true)),
                }
            }
            if Button::new("Open folder")
                .icon(Icon::Folder)
                .show(ui)
                .accessible_name(tr("Open the recordings folder"))
                .clicked()
                && let Err(e) = open_folder(&folder)
            {
                p.message = Some((e, true));
            }
            if p.recordings.loading() {
                ui.spinner();
            }
        });
        ui.label(Text::muted(tr(KEEPS)));
        if let Some((share, done, of, bytes, all)) = p.recordings.batch_progress() {
            ui.horizontal(|ui| {
                theme::progress(
                    ui,
                    egui::ProgressBar::new(share).desired_height(size::THIN_BAR),
                );
            });
            ui.horizontal_wrapped(|ui| {
                // The noun follows the whole: "0 of 1 video", "2 of 13 videos".
                let said = match (all > 0, of == 1) {
                    (true, true) => trf(
                        "{} of {} video · {} of {}",
                        &[&done, &of, &megabytes(bytes), &megabytes(all)],
                    ),
                    (true, false) => trf(
                        "{} of {} videos · {} of {}",
                        &[&done, &of, &megabytes(bytes), &megabytes(all)],
                    ),
                    (false, true) => trf("{} of {} video", &[&done, &of]),
                    (false, false) => trf("{} of {} videos", &[&done, &of]),
                };
                ui.label(Text::muted(said));
                if Button::new("Cancel")
                    .show(ui)
                    .accessible_name(tr("Cancel the download"))
                    .clicked()
                {
                    cancel(p);
                }
            });
        }
        let making = Recording::being_made(&p.history);
        if making > 0 {
            ui.label(Text::muted(trf(
                "Videos still being made on the printer: {}",
                &[&making],
            )));
        }
        if list.is_empty() {
            ui.label(Text::muted(tr("No recordings on this printer yet.")));
            return;
        }
        rows(p, ui, &ctx, &list);
    });
}

/// One row per recording: its picture, name, date, length and size, and
/// its button.
fn rows(p: &mut PrinterUi, ui: &mut egui::Ui, ctx: &egui::Context, list: &[Recording]) {
    let running = p.recordings.batch.is_some();
    let mut open = None;
    let mut download = None;
    let mut cancel_now = false;
    let mut said = None;
    // A plain list, in the panel's own scrolling: the printer keeps
    // about 20, and a row's height follows its words.
    for x in list {
        let item = Item {
            list: List::History,
            key: x.task_id.clone(),
        };
        let url = x.thumbnail.clone().filter(|u| !u.is_empty());
        let pic = p.thumbs.get(&crate::printer_ui::task_key(&x.task_id), || {
            url.into_iter().map(Source::Url).collect()
        });
        let name = file_name(x);
        let state = p.recordings.state(&x.task_id);
        let top = ui.cursor().top();
        // The facts beside the picture, the button flush right: beside
        // them where both fit, else on its own line under them, so the
        // facts never wrap.
        crate::layout::beside_or_under(
            ui,
            ("recording_row", &x.task_id),
            |ui| {
                if crate::printer_ui::thumb(ui, pic, &x.print_file).clicked() {
                    open = Some(item.clone());
                }
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = space::XXS;
                    if crate::printer_ui::row_name(ui, &x.print_file).clicked() {
                        open = Some(item.clone());
                    }
                    // The date on its own line under the name, then size
                    // and length, each on one line (a whole date is as long
                    // as "date unknown").
                    let when = date(x).unwrap_or_else(|| tr("date unknown").into());
                    ui.add(egui::Label::new(Text::muted(when)).truncate());
                    let mut facts = Vec::new();
                    if let Some(b) = p.recordings.size(x) {
                        facts.push(megabytes(b));
                    }
                    if let Some(s) = p.recordings.length_s(x) {
                        facts.push(theme::duration(s));
                    }
                    if !facts.is_empty() {
                        ui.add(egui::Label::new(Text::muted(facts.join(" · "))).truncate());
                    }
                    if let RowState::Failed(e) = &state {
                        ui.add(egui::Label::new(Text::error(e)).truncate())
                            .on_hover_text(e);
                    }
                });
            },
            |ui, _| {
                match &state {
                    RowState::OnPrinter | RowState::Partial(_) | RowState::Failed(_) => {
                        let (text, named, hover) = match &state {
                            RowState::Failed(_) => (
                                tr("Retry"),
                                trf("Retry {}", &[&name]),
                                trf("Saves it as {}", &[&name]),
                            ),
                            // After a cancel: it carries on from the part kept.
                            RowState::Partial(kept) => (
                                tr("Resume"),
                                trf("Resume {}", &[&name]),
                                trf(
                                    "{} already downloaded; saves it as {}",
                                    &[&megabytes(*kept), &name],
                                ),
                            ),
                            _ => (
                                tr("Download"),
                                trf("Download {}", &[&name]),
                                trf("Saves it as {}", &[&name]),
                            ),
                        };
                        if Button::words(text)
                            .enabled(!running)
                            .show(ui)
                            .on_disabled_hover_text(tr("Another download is running."))
                            .on_hover_text(hover)
                            .accessible_name(named)
                            .clicked()
                        {
                            download = Some(x.task_id.clone());
                        }
                    }
                    RowState::Waiting => {
                        ui.label(Text::muted(tr("Waiting")));
                    }
                    RowState::Downloading { done, total } => {
                        if Button::new("Cancel")
                            .show(ui)
                            .accessible_name(trf("Cancel downloading {}", &[&name]))
                            .clicked()
                        {
                            cancel_now = true;
                        }
                        let pct = if *total > 0 { done * 100 / total } else { 0 };
                        ui.label(Text::working(format!("{pct}%")));
                    }
                    RowState::Saved(file) => {
                        if Button::new(crate::external::reveal_label())
                            .show(ui)
                            .on_hover_text(trf("Downloaded to {}", &[&file.display()]))
                            .accessible_name(trf("Show {} in Finder", &[&file_label(file)]))
                            .clicked()
                            && let Err(e) = reveal(file)
                        {
                            said = Some(e);
                        }
                    }
                }
            },
        );
        if p.recordings.reveal.as_deref() == Some(x.task_id.as_str()) {
            p.recordings.reveal = None;
            let row = egui::Rect::from_x_y_ranges(ui.max_rect().x_range(), top..=ui.cursor().top());
            ui.scroll_to_rect(row, Some(egui::Align::Center));
        }
    }
    if open.is_some() {
        p.details.open = open;
    }
    if cancel_now {
        cancel(p);
    }
    if let Some(id) = download
        && let Err(e) = start(p, ctx, &[id])
    {
        p.message = Some((e, true));
    }
    if let Some(e) = said {
        p.message = Some((e, true));
    }
}

/// A saved file's name, for its button's name.
fn file_label(file: &Path) -> String {
    file.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// The recordings for agents, as the section shows them.
pub fn json(p: &PrinterUi) -> Value {
    let r = &p.recordings;
    let rows: Vec<Value> = list(p)
        .iter()
        .enumerate()
        .map(|(i, x)| {
            let state = r.state(&x.task_id);
            let mut v = json!({
                "item": i + 1,
                "print_file": x.print_file,
                "task_id": x.task_id,
                "saves_as": file_name(x),
                "date": date(x),
                "length_s": r.length_s(x),
                "size_bytes": r.size(x),
                "state": state.id(),
                "on_printer_at": x.video_path,
            });
            match &state {
                RowState::Downloading { done, total } => {
                    v["done_bytes"] = json!(done);
                    v["total_bytes"] = json!(total);
                }
                RowState::Partial(kept) => v["kept_bytes"] = json!(kept),
                RowState::Saved(f) => v["saved_as"] = json!(f.display().to_string()),
                RowState::Failed(e) => v["error"] = json!(e),
                _ => {}
            }
            v
        })
        .collect();
    let mut out = json!({
        "printer": p.selected.map(|ip| ip.to_string()),
        "folder": r.folder().display().to_string(),
        "time_lapse_on": p.status.as_ref().and_then(|s| s.time_lapse_on),
        "printer_keeps_about": rec::KEEPS_ABOUT,
        "still_being_made": Recording::being_made(&p.history),
        "loading": r.loading(),
        "recordings": rows,
    });
    if let Some((share, done, of, bytes, all)) = r.batch_progress() {
        out["download"] = json!({
            "share_done": share,
            "files_done": done,
            "files": of,
            "done_bytes": bytes,
            "total_bytes": all,
        });
    }
    if phrozen_note(p) {
        out["note"] = json!(PHROZEN_GO);
    }
    if p.status.as_ref().and_then(|s| s.time_lapse_on) == Some(false) {
        out["time_lapse_note"] = json!(TIME_LAPSE_OFF);
    }
    out
}
