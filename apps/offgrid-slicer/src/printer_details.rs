//! The pop-up of one file on the printer or one past print: the biggest
//! picture the printer has of it and every fact the printer reports.
//!
//! Where the facts come from (seen on a Saturn 4 Ultra, firmware V1.5.2):
//! - a past print: its history record, whose `SliceInformation` holds the
//!   file's slicing (layers, layer height, exposures, resin volume, time);
//!   its picture is the record's 400 x 300 BMP;
//! - a file: the file list gives only its name, so the start of a GOO file
//!   is read from the printer's web server: its header (when and with what
//!   it was sliced, the resin profile), its 290 x 290 preview and its print
//!   settings; and the history says when it was printed.
//!
//! The printer's clock may not be set: start and end times before 2020 are
//! not dates, so only how long a print took is shown for them.

use std::collections::HashMap;
use std::net::IpAddr;

use eframe::egui::{self, Color32};
use rs_formats::goo::v3::{BIG_PREVIEW_SIDE, GooV3Head, rgb565_to_rgb};
use rs_printer::{FileEntry, HistoryDetail, TaskStatus};
use serde_json::{Value, json};

use crate::i18n::{tr, trf};
use crate::icons::Icon;
use crate::jobs::Job;
use crate::printer_thumbs::{Fetch, Source};
use crate::theme;
use crate::ui_kit::tokens::color;
use crate::ui_kit::tokens::radius;
use crate::ui_kit::tokens::space;
use crate::ui_kit::tokens::text;
use crate::ui_kit::{Button, Surface, Text};

/// Which list an item is in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum List {
    /// Files on the printer; an item's key is its path as listed.
    Files,
    /// The print history; an item's key is its task id.
    History,
}

impl List {
    pub fn name(self) -> &'static str {
        match self {
            Self::Files => "files",
            Self::History => "history",
        }
    }
}

/// One file or past print.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub list: List,
    pub key: String,
}

impl Item {
    fn cache_key(&self) -> String {
        format!("{} {}", self.list.name(), self.key)
    }
}

/// One fact, in English (drawn in the app's language).
#[derive(Debug, Clone, PartialEq)]
pub struct Fact {
    pub group: &'static str,
    pub label: &'static str,
    pub value: String,
}

/// A past print's outcome: its word and whether it went wrong.
pub fn outcome(h: &HistoryDetail) -> (&'static str, bool) {
    match h.status {
        Some(TaskStatus::Completed) => ("Completed", false),
        Some(TaskStatus::Failed) => ("Failed", true),
        Some(TaskStatus::Stopped) => ("Stopped", false),
        _ => ("Other", false),
    }
}

/// Seconds since 1970 as the user's date and time, `YYYY-MM-DD HH:MM`;
/// none for a printer clock that was not set (before 2020).
pub fn date_time(secs: i64) -> Option<String> {
    const YEAR_2020: i64 = 1_577_836_800;
    (secs >= YEAR_2020).then(|| {
        let iso = rs_engine::iso_utc(secs + local_offset_at(secs), 0);
        format!("{} {}", &iso[..10], &iso[11..16])
    })
}

/// How far the user's clock was ahead of UTC at `secs` (summer time
/// included), from the Mac's time zone file; the offset of now where that
/// cannot be read.
fn local_offset_at(secs: i64) -> i64 {
    static ZONE: std::sync::OnceLock<Option<Vec<u8>>> = std::sync::OnceLock::new();
    ZONE.get_or_init(|| std::fs::read("/etc/localtime").ok())
        .as_deref()
        .and_then(|z| tzif_offset(z, secs))
        .unwrap_or_else(rs_engine::local_offset_s)
}

/// The UTC offset at `secs` in a TZif time zone file (its first, 32-bit
/// block, which lists every change through 2037).
fn tzif_offset(z: &[u8], secs: i64) -> Option<i64> {
    let u32_at = |o: usize| Some(u32::from_be_bytes(z.get(o..o + 4)?.try_into().ok()?));
    if z.get(..4)? != b"TZif" {
        return None;
    }
    let count = |i: usize| u32_at(20 + 4 * i).map(|n| n as usize);
    let (times, types) = (count(3)?, count(4)?);
    let at = 44;
    let idx = at + 4 * times;
    let info = idx + times;
    if types == 0 {
        return None;
    }
    // The last change at or before `secs`; before the first, the first
    // standard time.
    let change = (0..times)
        .take_while(|&k| u32_at(at + 4 * k).is_some_and(|t| i64::from(t as i32) <= secs))
        .last();
    let ty = match change {
        Some(k) => usize::from(*z.get(idx + k)?),
        None => (0..types)
            .find(|&t| z.get(info + 6 * t + 4) == Some(&0))
            .unwrap_or(0),
    };
    if ty >= types {
        return None;
    }
    Some(i64::from(u32_at(info + 6 * ty)? as i32))
}

/// A number with no needless zeros: `0.05`, `2.5`, `40`.
fn plain(x: f64, places: usize) -> String {
    let s = format!("{x:.places$}");
    if s.contains('.') {
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    } else {
        s
    }
}

fn mm(x: f64) -> String {
    format!("{} mm", plain(x, 3))
}

fn secs(x: f64) -> String {
    format!("{} s", plain(x, 2))
}

fn ml(x: f64) -> String {
    format!("{} ml", plain(x, 1))
}

fn num(v: &Value, key: &str) -> Option<f64> {
    v.get(key)?.as_f64()
}

fn word(v: &Value, key: &str) -> Option<String> {
    let s = v.get(key)?.as_str()?.trim();
    (!s.is_empty()).then(|| s.to_string())
}

/// Every fact of a past print: how it went, then how it was sliced.
pub fn print_facts(h: &HistoryDetail) -> Vec<Fact> {
    let mut out = Vec::new();
    let mut put = |group, label, value: String| {
        out.push(Fact {
            group,
            label,
            value,
        })
    };
    const THIS: &str = "This print";
    const SLICED: &str = "How it was sliced";
    let si = h.raw.get("SliceInformation").unwrap_or(&Value::Null);
    let total = num(si, "total_layer_numbers").filter(|&n| n > 0.0);
    if let Some(t) = h.begin_time.and_then(date_time) {
        put(THIS, "Started", t);
    }
    if let Some(t) = h.end_time.and_then(date_time) {
        put(THIS, "Ended", t);
    }
    if let (Some(b), Some(e)) = (h.begin_time, h.end_time)
        && e >= b
    {
        put(THIS, "Took", theme::duration((e - b) as f64));
    }
    if let Some(n) = h.layers_printed {
        put(
            THIS,
            "Layers printed",
            match total {
                Some(t) => format!("{n} / {t}"),
                None => n.to_string(),
            },
        );
    }
    if h.status == Some(TaskStatus::Failed)
        && let Some(code) = h.error_reason.filter(|&c| c != 0)
    {
        let why = rs_printer::error_reason_hint(code)
            .map_or_else(|| format!("code {code}"), str::to_string);
        put(THIS, "Reason", why);
    }
    let video = h.raw.get("TimeLapseVideoUrl").and_then(Value::as_str);
    if video.is_some_and(|v| !v.trim().is_empty()) {
        put(THIS, "Time-lapse video", "On the printer".into());
    }
    let lh = num(si, "layer_height").filter(|&x| x > 0.0);
    if let Some(lh) = lh {
        put(SLICED, "Layer height", mm(lh));
    }
    if let (Some(t), Some(lh)) = (total, lh) {
        put(SLICED, "Layers", t.to_string());
        put(SLICED, "Height", format!("{} mm", plain(t * lh, 1)));
    }
    if let Some(t) = num(si, "print_time").filter(|&t| t > 0.0) {
        put(SLICED, "Expected time", theme::duration(t));
    }
    if let Some(v) = num(si, "volume").filter(|&v| v > 0.0) {
        put(SLICED, "Resin", ml(v));
    }
    if let Some(ms) = num(si, "normal_layer_exposure_time").filter(|&x| x > 0.0) {
        put(SLICED, "Exposure", secs(ms / 1000.0));
    }
    if let (Some(n), Some(ms)) = (
        num(si, "bottom_layer_numbers").filter(|&n| n > 0.0),
        num(si, "bottom_layer_exposure_time"),
    ) {
        put(
            SLICED,
            "Bottom layers",
            format!("{n} × {}", secs(ms / 1000.0)),
        );
    }
    if let Some(n) = num(si, "transition_layer_numbers").filter(|&n| n > 0.0) {
        put(SLICED, "Transition layers", n.to_string());
    }
    for (key, label) in [
        ("resin_name", "Resin name"),
        ("resin_type", "Resin type"),
        ("profile_name", "Resin profile"),
    ] {
        if let Some(w) = word(si, key) {
            put(SLICED, label, w);
        }
    }
    if let Some(w) = word(si, "machine_name") {
        put(SLICED, "Printer", w);
    }
    out
}

/// Every fact of a file on the printer: from its own start (`head`, for
/// a GOO file once read) and from the history.
pub fn file_facts(
    file: &FileEntry,
    head: Option<&GooV3Head>,
    history: &[HistoryDetail],
) -> Vec<Fact> {
    let mut out = Vec::new();
    let mut put = |group, label, value: String| {
        out.push(Fact {
            group,
            label,
            value,
        })
    };
    const FILE: &str = "The file";
    const PRINTS: &str = "How it prints";
    const BEFORE: &str = "Printed before";
    if let Some(h) = head {
        let hd = &h.header;
        // `YYYY-MM-DDTHH:MM:SS.mmmZ`, in UTC.
        let when = hd.file_time.text();
        if let Some(t) = iso_seconds(&when).and_then(date_time) {
            put(FILE, "Sliced", t);
        }
        let by = format!(
            "{} {}",
            hd.software_name.text().trim(),
            hd.software_version.text().trim()
        );
        if !by.trim().is_empty() {
            put(FILE, "Sliced with", by.trim().to_string());
        }
        let printer = hd.printer_name.text();
        if !printer.trim().is_empty() {
            put(FILE, "Printer", printer.trim().to_string());
        }
    }
    put(
        FILE,
        "Kept in",
        match file.storage_type {
            Some(1) => "USB drive",
            _ => "Printer memory",
        }
        .into(),
    );
    if let Some(n) = file.used_size.filter(|&n| n > 0) {
        put(FILE, "Size", format!("{:.1} MB", n as f64 / 1e6));
    }
    if let Some(h) = head {
        let p = &h.params;
        let lh = f64::from(p.layer_thickness_mm);
        put(PRINTS, "Layers", format!("{} × {}", p.layer_count, mm(lh)));
        put(
            PRINTS,
            "Height",
            format!("{} mm", plain(f64::from(p.layer_count) * lh, 1)),
        );
        if p.print_time_s > 0 {
            put(
                PRINTS,
                "Print time",
                theme::duration(f64::from(p.print_time_s)),
            );
        }
        if p.volume_mm3 > 0.0 {
            put(PRINTS, "Resin", ml(f64::from(p.volume_mm3) / 1000.0));
        }
        put(PRINTS, "Exposure", secs(f64::from(p.exposure_s)));
        put(
            PRINTS,
            "Bottom layers",
            format!(
                "{} × {}",
                p.bottom_layers,
                secs(f64::from(p.bottom_exposure_s))
            ),
        );
        if p.transition_layers > 0 {
            put(PRINTS, "Transition layers", p.transition_layers.to_string());
        }
    }
    let name = file.file_name();
    let prints: Vec<&HistoryDetail> = history.iter().filter(|h| h.file_name() == name).collect();
    put(BEFORE, "Times", prints.len().to_string());
    // The history is newest first.
    if let Some(last) = prints.first() {
        put(BEFORE, "Last outcome", outcome(last).0.into());
        if let Some(t) = last.begin_time.and_then(date_time) {
            put(BEFORE, "Last started", t);
        }
    }
    out
}

/// `YYYY-MM-DDTHH:MM:SS…Z` as seconds since 1970.
fn iso_seconds(iso: &str) -> Option<i64> {
    let n = |r: std::ops::Range<usize>| iso.get(r)?.parse::<i64>().ok();
    let (y, m, d) = (n(0..4)?, n(5..7)?, n(8..10)?);
    let (hh, mi, ss) = (n(11..13)?, n(14..16)?, n(17..19)?);
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    // Days from civil, after Howard Hinnant's algorithm.
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some(days * 86_400 + hh * 3600 + mi * 60 + ss)
}

/// What one fetch gave: the picture, and a GOO file's head.
struct Loaded {
    picture: Option<([usize; 2], Vec<u8>)>,
    head: Option<GooV3Head>,
}

/// An item's picture and head, once fetched.
struct Got {
    picture: Option<egui::TextureHandle>,
    head: Option<GooV3Head>,
}

/// What the pop-up shows of one item, made by the printer screen.
pub struct View {
    pub title: String,
    /// "Past print · 3 of 28".
    pub place: String,
    /// The outcome of a past print: its word and whether it failed.
    pub outcome: Option<(&'static str, bool)>,
    /// A line under the picture (a file's resin profile).
    pub under: Option<(String, String)>,
    pub facts: Vec<Fact>,
    /// Print… with why it is off, if it is.
    pub print: Option<Result<String, String>>,
    /// Delete… with why it is off, if it is.
    pub delete: Option<Result<String, String>>,
    /// The other list's matching item: the file of a past print, or the
    /// latest print of a file.
    pub other: Option<Item>,
}

/// What the person did in the pop-up.
#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    Close,
    Step(i32),
    Print(String),
    Delete(String),
    Show(Item),
}

/// The open pop-up and the pictures fetched for it.
#[derive(Default)]
pub struct Details {
    pub open: Option<Item>,
    got: HashMap<String, Got>,
    job: Option<(String, Job<Loaded>)>,
    printer: Option<IpAddr>,
    /// The pop-up was drawn on an earlier frame: a click that opened it is
    /// not a click outside it.
    was_shown: bool,
}

/// Side of the picture's place, in points.
const PICTURE_W: f32 = 320.0;
const POPUP_W: f32 = 720.0;

impl Details {
    /// Forget every picture when the printer changes.
    pub fn for_printer(&mut self, ip: Option<IpAddr>) {
        if self.printer != ip {
            self.got.clear();
            self.job = None;
            self.open = None;
            self.printer = ip;
        }
    }

    /// The open item's GOO head, once read.
    pub fn head(&self, item: &Item) -> Option<&GooV3Head> {
        self.got.get(&item.cache_key())?.head.as_ref()
    }

    /// Whether the open item's picture is still being fetched.
    pub fn loading(&self) -> bool {
        let Some(item) = &self.open else { return false };
        !self.got.contains_key(&item.cache_key())
    }

    /// The open item's picture size, once it has one.
    pub fn picture_size(&self) -> Option<[usize; 2]> {
        let t = self
            .got
            .get(&self.open.as_ref()?.cache_key())?
            .picture
            .as_ref()?;
        Some(t.resolution())
    }

    /// Fetch the open item's picture (from `source`) when not had yet;
    /// apply a fetch that is done. Call every frame.
    pub fn poll(&mut self, ctx: &egui::Context, fetch: &Fetch, source: Option<Source>) {
        if self.open.is_none() {
            self.was_shown = false;
        }
        if let Some((key, job)) = &mut self.job
            && let Some(loaded) = job.poll()
        {
            let picture = loaded.picture.map(|([w, h], rgba)| {
                let img = egui::ColorImage::from_rgba_unmultiplied([w, h], &rgba);
                ctx.load_texture(
                    format!("printer details {key}"),
                    img,
                    egui::TextureOptions::LINEAR,
                )
            });
            self.got.insert(
                key.clone(),
                Got {
                    picture,
                    head: loaded.head,
                },
            );
            self.job = None;
        }
        let Some(item) = &self.open else { return };
        let key = item.cache_key();
        if self.got.contains_key(&key) || self.job.as_ref().is_some_and(|(k, _)| *k == key) {
            return;
        }
        let (Some(ip), Some(source)) = (self.printer, source) else {
            // Nothing to fetch: the pop-up shows a plain place.
            self.got.insert(
                key,
                Got {
                    picture: None,
                    head: None,
                },
            );
            return;
        };
        let fetch = fetch.clone();
        let job = Job::spawn("Reading the printer's picture", ctx, move |_| {
            load(&fetch, ip, &source)
        });
        // A fetch for another item is dropped: its answer is not waited for.
        self.job = Some((key, job));
    }

    /// Draw the pop-up of the open item as `view` says; what was done in it.
    pub fn show(&mut self, ctx: &egui::Context, view: &View) -> Option<Action> {
        let fresh = !std::mem::replace(&mut self.was_shown, true);
        let item = self.open.as_ref()?;
        let got = self.got.get(&item.cache_key());
        let mut act = None;
        let frame = Surface::popup(&ctx.global_style())
            .corner_radius(radius::CARD)
            .inner_margin(0);
        let shown = egui::Modal::new(egui::Id::unique("printer details"))
            .frame(frame)
            .backdrop_color(Color32::from_black_alpha(140))
            .show(ctx, |ui| {
                ui.set_width(POPUP_W);
                ui.spacing_mut().item_spacing = egui::vec2(8.0, 8.0);
                header(ui, view, &mut act);
                Surface::plain()
                    .inner_margin(egui::Margin {
                        left: 24,
                        right: 24,
                        top: 0,
                        bottom: 20,
                    })
                    .show(ui, |ui| {
                        ui.horizontal_top(|ui| {
                            ui.spacing_mut().item_spacing.x = 24.0;
                            ui.vertical(|ui| {
                                ui.set_width(PICTURE_W);
                                picture(ui, got, view);
                                below_picture(ui, view);
                            });
                            ui.vertical(|ui| facts(ui, &view.facts));
                        });
                    });
                footer(ui, item, view, &mut act);
                ui.min_rect()
            });
        // A click outside the pop-up closes it. Read from the pointer: the
        // window's own areas can take the backdrop's click.
        let card = shown.inner;
        let outside = ctx.input(|i| {
            !fresh
                && i.pointer.primary_clicked()
                && i.pointer.interact_pos().is_some_and(|p| !card.contains(p))
        });
        if shown.should_close() || outside {
            act = Some(Action::Close);
        }
        // Arrows move through the list; the window's own shortcuts are
        // held back while the pop-up is open.
        let step = ctx.input_mut(|i| {
            let mut k = |key| i.consume_key(egui::Modifiers::NONE, key);
            if k(egui::Key::ArrowLeft) || k(egui::Key::ArrowUp) {
                -1
            } else if k(egui::Key::ArrowRight) || k(egui::Key::ArrowDown) {
                1
            } else {
                0
            }
        });
        if act.is_none() && step != 0 {
            act = Some(Action::Step(step));
        }
        act
    }

    /// The open item's facts for agents: what the pop-up shows.
    pub fn json(&self, view: &View) -> Option<Value> {
        let item = self.open.as_ref()?;
        let facts: Vec<Value> = view
            .facts
            .iter()
            .map(|f| json!({"group": f.group, "label": f.label, "value": f.value}))
            .collect();
        let mut v = json!({
            "list": item.list.name(),
            "name": view.title,
            "place": view.place,
            "facts": facts,
            "picture_loading": self.loading(),
        });
        if let Some(path) = (item.list == List::Files).then_some(&item.key) {
            v["path"] = path.as_str().into();
        } else {
            v["task_id"] = item.key.as_str().into();
        }
        if let Some([w, h]) = self.picture_size() {
            v["picture"] = json!({"width": w, "height": h});
        }
        if let Some((word, _)) = view.outcome {
            v["outcome"] = word.into();
        }
        if let Some((label, value)) = &view.under {
            v["facts"]
                .as_array_mut()
                .expect("facts")
                .insert(0, json!({"group": "", "label": label, "value": value}));
        }
        // `button` names the pop-up's button, as `click` takes it.
        let buttons = [
            ("print", &view.print, print_label(item.list)),
            ("delete", &view.delete, "Delete…"),
        ];
        for (key, b, button) in buttons {
            if let Some(b) = b {
                v[key] = match b {
                    Ok(_) => json!({"enabled": true, "button": button}),
                    Err(why) => json!({"enabled": false, "why": why}),
                };
            }
        }
        Some(v)
    }
}

/// The pop-up's print button: a past print is printed again.
fn print_label(list: List) -> &'static str {
    match list {
        List::Files => "Print…",
        List::History => "Print again…",
    }
}

/// Fetch and decode one picture: its size and RGBA (the Now printing
/// view's big picture).
pub(crate) fn load_picture(
    fetch: &Fetch,
    ip: IpAddr,
    source: &Source,
) -> Option<([usize; 2], Vec<u8>)> {
    load(fetch, ip, source).picture
}

/// Fetch and decode one item's picture (and a GOO file's head).
fn load(fetch: &Fetch, ip: IpAddr, source: &Source) -> Loaded {
    let none = Loaded {
        picture: None,
        head: None,
    };
    let Some(bytes) = fetch(ip, source) else {
        return none;
    };
    match source {
        Source::FileHead(_) => match GooV3Head::parse(&bytes) {
            Ok(head) => {
                let side = BIG_PREVIEW_SIDE;
                let rgba: Vec<u8> = rgb565_to_rgb(&head.big_preview)
                    .as_chunks::<3>()
                    .0
                    .iter()
                    .flat_map(|p| [p[0], p[1], p[2], 255])
                    .collect();
                Loaded {
                    picture: Some(([side, side], rgba)),
                    head: Some(head),
                }
            }
            Err(e) => {
                log::warn!("a printer file's start could not be read: {e}");
                none
            }
        },
        Source::Url(_) => Loaded {
            picture: crate::printer_thumbs::bmp_rgba(&bytes).map(|(w, h, px)| ([w, h], px)),
            head: None,
        },
        Source::FileStart(_) => none,
    }
}

fn icon_button(ui: &mut egui::Ui, icon: Icon, name: &str) -> egui::Response {
    Button::icon_only(icon)
        .square()
        .show(ui)
        .on_hover_text(tr(name))
        .accessible_name(tr(name))
}

/// A square button with a chevron pointing `dir` (-1 left, 1 right).
fn step_button(ui: &mut egui::Ui, dir: f32, name: &str) -> egui::Response {
    let r = Button::words("")
        .square()
        .show(ui)
        .on_hover_text(tr(name))
        .accessible_name(tr(name));
    let c = r.rect.center();
    let (w, h) = (3.0 * dir, 5.0);
    let stroke = egui::Stroke::new(1.6, color::text());
    ui.painter()
        .line_segment([c + egui::vec2(-w, -h), c + egui::vec2(w, 0.0)], stroke);
    ui.painter()
        .line_segment([c + egui::vec2(w, 0.0), c + egui::vec2(-w, h)], stroke);
    r
}

fn header(ui: &mut egui::Ui, view: &View, act: &mut Option<Action>) {
    Surface::plain()
        .inner_margin(egui::Margin {
            left: 24,
            right: 16,
            top: 18,
            bottom: 14,
        })
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = space::XXS;
                    ui.add(
                        egui::Label::new(
                            Text::ink(&view.title).font(egui::FontId::new(20.0, text::semibold())),
                        )
                        .truncate(),
                    );
                    ui.label(Text::muted(&view.place));
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    if icon_button(ui, Icon::Close, "Close").clicked() {
                        *act = Some(Action::Close);
                    }
                    ui.add_space(4.0);
                    if step_button(ui, 1.0, "Next").clicked() {
                        *act = Some(Action::Step(1));
                    }
                    if step_button(ui, -1.0, "Previous").clicked() {
                        *act = Some(Action::Step(-1));
                    }
                });
            });
        });
}

/// The picture at the width of its place, or a plain place while there is
/// none.
fn picture(ui: &mut egui::Ui, got: Option<&Got>, view: &View) {
    let tex = got.and_then(|g| g.picture.as_ref());
    let [w, h] = tex.map_or([4, 3], |t| t.resolution());
    let height = (PICTURE_W * h as f32 / w as f32).min(PICTURE_W);
    let (rect, _) = ui.allocate_exact_size(egui::vec2(PICTURE_W, height), egui::Sense::hover());
    ui.painter()
        .rect_filled(rect, f32::from(radius::INNER), color::well());
    match tex {
        Some(t) => {
            egui::Image::new((t.id(), rect.size()))
                .corner_radius(radius::INNER)
                .alt_text(trf("Picture of {}", &[&view.title]))
                .paint_at(ui, rect);
        }
        None => {
            let words = if got.is_none() {
                "Reading the picture…"
            } else {
                "No picture"
            };
            ui.painter().text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                tr(words),
                egui::FontId::proportional(13.0),
                color::muted(),
            );
        }
    }
}

fn below_picture(ui: &mut egui::Ui, view: &View) {
    if let Some((word, failed)) = view.outcome {
        let color = if failed {
            color::error()
        } else if word == "Completed" {
            color::ok()
        } else {
            color::muted()
        };
        Surface::wash(color.gamma_multiply(0.14))
            .inner_margin(egui::Margin::symmetric(10, 5))
            .show(ui, |ui| {
                ui.label(
                    Text::tinted(tr(word), color)
                        .font(egui::FontId::new(14.0, text::value_family())),
                );
            });
    }
    if let Some((label, value)) = &view.under {
        ui.spacing_mut().item_spacing.y = space::XXS;
        ui.label(Text::muted(tr(label)));
        ui.add(egui::Label::new(Text::ink(value)).wrap());
    }
}

fn facts(ui: &mut egui::Ui, facts: &[Fact]) {
    let mut group = "";
    for f in facts {
        if f.group != group {
            if !group.is_empty() {
                ui.add_space(6.0);
            }
            group = f.group;
            ui.label(Text::ink(tr(group)).font(egui::FontId::new(13.0, text::semibold())));
        }
        let (rect, row) =
            ui.allocate_exact_size(egui::vec2(ui.available_width(), 24.0), egui::Sense::hover());
        let p = ui.painter();
        p.text(
            rect.left_center(),
            egui::Align2::LEFT_CENTER,
            tr(f.label),
            egui::FontId::proportional(13.0),
            color::muted(),
        );
        p.text(
            rect.right_center(),
            egui::Align2::RIGHT_CENTER,
            tr(&f.value),
            egui::FontId::new(13.0, text::value_family()),
            color::text(),
        );
        p.hline(
            rect.x_range(),
            rect.bottom(),
            egui::Stroke::new(1.0, color::hairline()),
        );
        // Read as one line by screen readers and agents.
        let said = format!("{}: {}", tr(f.label), tr(&f.value));
        row.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, &said));
    }
}

fn footer(ui: &mut egui::Ui, item: &Item, view: &View, act: &mut Option<Action>) {
    let r = ui.max_rect();
    ui.painter().hline(
        r.x_range(),
        ui.cursor().top(),
        egui::Stroke::new(1.0, color::hairline()),
    );
    Surface::plain()
        .inner_margin(egui::Margin {
            left: 24,
            right: 16,
            top: 12,
            bottom: 12,
        })
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                let hint = match item.list {
                    List::Files => {
                        "Arrow keys: other files · Esc closes · Print and Delete ask first"
                    }
                    List::History => "Arrow keys: other prints · Esc closes",
                };
                ui.label(Text::muted(tr(hint)).size(12.0));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if let Some(b) = &view.print {
                        let label = print_label(item.list);
                        let mut r = Button::new(label)
                            .icon(Icon::Play)
                            .enabled(b.is_ok())
                            .show(ui);
                        if let Err(why) = b {
                            r = r.on_disabled_hover_text(tr(why));
                        }
                        if r.clicked()
                            && let Ok(path) = b
                        {
                            *act = Some(Action::Print(path.clone()));
                        }
                    }
                    if let Some(b) = &view.delete {
                        let mut r = Button::words(Text::error(tr("Delete…")))
                            .enabled(b.is_ok())
                            .show(ui);
                        if let Err(why) = b {
                            r = r.on_disabled_hover_text(tr(why));
                        }
                        if r.clicked()
                            && let Ok(path) = b
                        {
                            *act = Some(Action::Delete(path.clone()));
                        }
                    }
                    if let Some(other) = &view.other {
                        let label = match other.list {
                            List::Files => "Show the file",
                            List::History => "Show its last print",
                        };
                        if Button::new(label).show(ui).clicked() {
                            *act = Some(Action::Show(other.clone()));
                        }
                    }
                });
            });
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn printer_clock_times_before_2020_are_not_dates() {
        assert_eq!(date_time(590_207), None);
        assert!(date_time(1_790_801_989).is_some_and(|t| t.starts_with("2026-09-")));
        assert_eq!(iso_seconds("2026-09-30T20:59:07.699Z"), Some(1_790_801_947));
        assert_eq!(iso_seconds("1970-01-01T00:00:00.000Z"), Some(0));
        assert_eq!(iso_seconds("not a time"), None);
    }

    /// Summer and winter offsets come from the zone file's changes.
    #[test]
    fn local_times_follow_summer_time() {
        // A zone of two kinds, -5 h and -4 h, changing at 1000 and 2000.
        let mut z = b"TZif2".to_vec();
        z.resize(20, 0);
        for n in [0u32, 0, 0, 2, 2, 0] {
            z.extend_from_slice(&n.to_be_bytes());
        }
        for t in [1000i32, 2000] {
            z.extend_from_slice(&t.to_be_bytes());
        }
        z.extend_from_slice(&[1, 0]);
        for (off, dst) in [(-18_000i32, 0u8), (-14_400, 1)] {
            z.extend_from_slice(&off.to_be_bytes());
            z.extend_from_slice(&[dst, 0]);
        }
        assert_eq!(tzif_offset(&z, 500), Some(-18_000));
        assert_eq!(tzif_offset(&z, 1500), Some(-14_400));
        assert_eq!(tzif_offset(&z, 2500), Some(-18_000));
        assert_eq!(tzif_offset(b"nope", 0), None);
    }

    #[test]
    fn numbers_drop_needless_zeros() {
        assert_eq!(plain(0.050_000_000_745, 3), "0.05");
        assert_eq!(plain(40.0, 2), "40");
        assert_eq!(plain(3.15, 2), "3.15");
        assert_eq!(plain(55.7, 1), "55.7");
    }
}
