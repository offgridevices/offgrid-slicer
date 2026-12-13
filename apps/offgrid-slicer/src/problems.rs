//! The problems card: every error and plate warning in one place, a card
//! in the 3-D view's lower right corner, below the view cube.
//!
//! Errors come from the status message (`App::message` with its error
//! flag): each new one is noted once, and stays until it is closed, or, for
//! a failed slice, until a later slice succeeds. Plate warnings (models
//! outside the printable area, models that may touch, suction cups) come
//! from [`crate::edit::plate_warnings`] each frame and stay while they
//! hold; a closed one comes back when it changes. Each item copies a
//! detailed report ([`report`]) for an AI assistant to explain.

use std::time::{SystemTime, UNIX_EPOCH};

use eframe::egui;
use rs_scene::ObjectKind;
use serde_json::{Value, json};

use crate::app::App;
use crate::i18n::{tr, trf};
use crate::icons::{self, Icon};
use crate::layout;
use crate::theme;
use crate::ui_kit::tokens::color::Status;
use crate::ui_kit::tokens::motion;
use crate::ui_kit::tokens::size;
use crate::ui_kit::{Button, Look, Text};

/// Items shown before the "N more" row.
const VISIBLE: usize = 3;
/// Errors kept at most (the oldest go first).
const MAX_ERRORS: usize = 20;
/// The least height the card takes, however little room there is: the
/// cards in the lower left corner rise to leave it that much.
pub const MIN_ROOM: f32 = 80.0;
/// The close button's side, points.
const CLOSE: f32 = 22.0;
/// How long "Copied" shows after a copy, seconds.
pub(crate) const COPIED_SECS: f64 = 1.6;
/// Warning and error lines of the log put in a report.
const LOG_LINES: usize = 40;

/// What a problem is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Something failed (the status message's error).
    Error,
    /// A model, supports or a raft reach outside the printable area.
    Outside,
    /// Two models may touch.
    Touching,
    /// Models have suction cups.
    SuctionCups,
}

impl Kind {
    pub fn status(self) -> Status {
        match self {
            Self::Error | Self::Outside => Status::Problem,
            Self::Touching | Self::SuctionCups => Status::Attention,
        }
    }

    /// Its name for agents and reports.
    pub fn name(self) -> &'static str {
        match self {
            Self::Error => "error",
            Self::Outside => "outside",
            Self::Touching => "touching",
            Self::SuctionCups => "suction_cups",
        }
    }
}

/// A plate warning as [`crate::edit::plate_warnings`] finds it.
#[derive(Debug, Clone, PartialEq)]
pub struct Warning {
    pub kind: Kind,
    pub text: String,
}

/// One item on the card.
#[derive(Debug, Clone)]
pub struct Item {
    id: u64,
    pub kind: Kind,
    pub text: String,
    /// When it happened (an error) or first showed (a warning).
    pub when: SystemTime,
    /// egui's clock when it came, for its fade in.
    shown: f64,
    /// An error from a slice, cleared by the next slice that succeeds.
    slicing: bool,
}

/// The card's items and what it remembers between frames.
#[derive(Default)]
pub struct Problems {
    /// Newest first.
    items: Vec<Item>,
    /// The error message as last seen, so each is noted once.
    seen_error: Option<String>,
    /// A slice was running last frame.
    slicing: bool,
    /// Warnings closed while they still hold.
    closed: Vec<String>,
    /// Every item shown, not only the first [`VISIBLE`].
    open: bool,
    /// The item last copied, and when (egui's clock).
    copied: Option<(u64, f64)>,
    next: u64,
    /// Where the card was drawn last frame (none without items).
    pub rect: Option<egui::Rect>,
}

impl Problems {
    /// The items, newest first.
    #[cfg(test)]
    pub fn items(&self) -> &[Item] {
        &self.items
    }

    fn add(&mut self, kind: Kind, text: String, slicing: bool, now: f64) {
        self.items.retain(|i| !(i.kind == kind && i.text == text));
        self.next += 1;
        self.items.insert(
            0,
            Item {
                id: self.next,
                kind,
                text,
                when: SystemTime::now(),
                shown: now,
                slicing,
            },
        );
        let mut errors = 0;
        self.items.retain(|i| {
            errors += usize::from(i.kind == Kind::Error);
            i.kind != Kind::Error || errors <= MAX_ERRORS
        });
    }

    /// Close an item: an error goes; a warning stays away while it holds.
    fn close(&mut self, id: u64) {
        let Some(k) = self.items.iter().position(|i| i.id == id) else {
            return;
        };
        let item = self.items.remove(k);
        if item.kind != Kind::Error {
            self.closed.push(item.text);
        }
    }

    /// The plate's warnings now (in the order found, the first on top).
    pub fn set_warnings(&mut self, now: &[Warning], time: f64) {
        let holds = |kind: Kind, text: &str| now.iter().any(|w| w.kind == kind && w.text == text);
        self.closed.retain(|c| now.iter().any(|w| w.text == *c));
        self.items
            .retain(|i| i.kind == Kind::Error || holds(i.kind, &i.text));
        for w in now.iter().rev() {
            let there = self
                .items
                .iter()
                .any(|i| i.kind == w.kind && i.text == w.text);
            if !there && !self.closed.contains(&w.text) {
                self.add(w.kind, w.text.clone(), false, time);
            }
        }
    }

    /// Note the status message's error, once; clear slicing errors after
    /// a slice that succeeds.
    fn note_errors(&mut self, app: &AppFacts, now: f64) {
        let ended = self.slicing && !app.slicing;
        self.slicing = app.slicing;
        if ended && app.sliced_ok {
            self.items.retain(|i| !i.slicing);
        }
        if app.error != self.seen_error {
            self.seen_error.clone_from(&app.error);
            if let Some(m) = &app.error {
                self.add(Kind::Error, m.clone(), ended, now);
            }
        }
    }
}

/// Close item `id`. A closed error that is still the status message
/// goes from there too, so the same error happening again shows again.
fn close(app: &mut App, id: u64) {
    let p = &mut app.problems;
    let text = p
        .items
        .iter()
        .find(|i| i.id == id && i.kind == Kind::Error)
        .map(|i| i.text.clone());
    p.close(id);
    if text.is_some() && text == p.seen_error {
        p.seen_error = None;
        if matches!(&app.message, Some((m, true)) if Some(m) == text.as_ref()) {
            app.message = None;
        }
    }
}

/// What [`Problems::note_errors`] reads of the app.
struct AppFacts {
    slicing: bool,
    sliced_ok: bool,
    error: Option<String>,
}

impl AppFacts {
    fn of(app: &App) -> Self {
        Self {
            slicing: app.slice_job.is_some(),
            sliced_ok: app.slice_failed != Some(app.slice_for)
                && app
                    .sliced
                    .as_ref()
                    .is_some_and(|s| s.version == app.slice_for),
            error: match &app.message {
                Some((m, true)) => Some(m.clone()),
                _ => None,
            },
        }
    }
}

/// The accessible name of the `n`th item's copy button (from 0, newest
/// first): "Copy problem report", then "Copy problem report 2" and so on.
pub fn copy_name(n: usize) -> String {
    numbered(tr("Copy problem report"), n)
}

/// The accessible name of the `n`th item's close button.
pub fn close_name(n: usize) -> String {
    numbered(tr("Close problem"), n)
}

fn numbered(name: &str, n: usize) -> String {
    if n == 0 {
        name.to_string()
    } else {
        format!("{name} {}", n + 1)
    }
}

enum Act {
    Copy(u64),
    Close(u64),
    Open(bool),
}

/// Each frame, after everything else is drawn: note a new error and draw
/// the card.
/// Whether what stacks over `span` above `bottom` in the 3-D view (`view`,
/// left of the layer bar) still fits under the view cube: this card when
/// it is over `span` (at its last height, or MIN_ROOM when its list
/// scrolls) and the cards in the lower left corner over `span`. What is
/// drawn low in the view asks before it rises over passive text there.
pub fn fits_under_cube(app: &App, view: egui::Rect, span: egui::Rangef, bottom: f32) -> bool {
    let p = &app.problems;
    let card = match p.rect.filter(|c| c.x_range().intersects(span)) {
        None => 0.0,
        Some(c) if !p.open => c.height().max(MIN_ROOM) + layout::CARD_MARGIN,
        Some(_) => MIN_ROOM + layout::CARD_MARGIN,
    };
    let column = card + app.left_cards.stacked_over(span);
    bottom - column >= crate::view_tools::below_cube(view)
}

pub fn frame(app: &mut App, ctx: &egui::Context) {
    let now = ctx.input(|i| i.time);
    let facts = AppFacts::of(app);
    app.problems.note_errors(&facts, now);
    let (Some(view), false) = (app.view_rect, app.problems.items.is_empty()) else {
        app.problems.rect = None;
        app.problems.open = false;
        return;
    };
    if app.problems.items.len() <= VISIBLE {
        app.problems.open = false;
    }
    let p = &app.problems;
    // Left of the layer bar on the Preview step; above the actual-size
    // ruler when that shows, and above the plate strip when a narrow view
    // leaves the strip no room beside it.
    let view = crate::layer_bar::beside(app, view);
    let span = layout::card_span(view, egui::Align2::RIGHT_BOTTOM);
    let below = [app.ruler_rect, app.strip_rect];
    let low = layout::above(
        view.bottom() - layout::CARD_MARGIN,
        span,
        below.into_iter().flatten(),
    );
    // Above the scene summary too when a narrow view brings it under this
    // card, if everything still fits under the view cube; else, as a last
    // resort, over that passive text.
    let over_summary = layout::above(low, span, app.info_rect);
    let bottom = if fits_under_cube(app, view, span, over_summary) {
        over_summary
    } else {
        low
    };
    // Never up over the view cube and its Home button, nor over the cards
    // in the lower left corner, which a narrow view puts above this card
    // (this card scrolls; they rise to leave it at least MIN_ROOM).
    let top = app
        .left_cards
        .now()
        .filter(|c| c.x_range().intersects(span))
        .map(|c| c.bottom() + layout::CARD_MARGIN)
        .fold(crate::view_tools::below_cube(view), f32::max);
    let room = (bottom - top).max(MIN_ROOM);
    let copied = p
        .copied
        .filter(|&(_, at)| now - at < COPIED_SECS)
        .map(|(id, _)| id);
    let shown = if p.open { p.items.len() } else { VISIBLE };
    let more = p.items.len().saturating_sub(VISIBLE);
    let motion = motion::motion(ctx);
    let mut act = None;
    let r = layout::view_card(
        ctx,
        egui::Id::unique("problems card"),
        None,
        view,
        egui::Align2::RIGHT_BOTTOM,
        bottom,
        |ui| {
            let below = if more > 0 { size::ROW_H + 8.0 } else { 0.0 };
            let list = room - 20.0 - below;
            // Room for the list whatever size the card was last
            // frame (an area's room is its last size); it takes
            // only what its items need.
            ui.allocate_ui(egui::vec2(ui.available_width(), list), |ui| {
                egui::ScrollArea::vertical()
                    .id_salt("problems")
                    .max_height(list)
                    // Only that room, however little a small window
                    // leaves (egui would take at least 64 points).
                    .min_scrolled_height(list)
                    .show(ui, |ui| {
                        for (n, item) in p.items.iter().take(shown).enumerate() {
                            if n > 0 {
                                ui.add_space(4.0);
                                ui.separator();
                                ui.add_space(4.0);
                            }
                            let fade = if motion {
                                ((now - item.shown) as f32 / motion::SWAP).clamp(0.0, 1.0)
                            } else {
                                1.0
                            };
                            if fade < 1.0 {
                                ui.ctx().request_repaint();
                            }
                            ui.scope(|ui| {
                                ui.multiply_opacity(egui::emath::easing::cubic_out(fade));
                                row(ui, n, item, copied == Some(item.id), &mut act);
                            });
                        }
                    });
            });
            if more > 0 {
                ui.add_space(6.0);
                let words = if p.open {
                    tr("Show fewer").to_string()
                } else {
                    trf("{} more", &[&more])
                };
                // Filled as the Copy buttons above it.
                if Button::words(words).look(Look::Plain).show(ui).clicked() {
                    act = Some(Act::Open(!p.open));
                }
            }
        },
    );
    app.problems.rect = Some(r.response.rect);
    if copied.is_some() {
        ctx.request_repaint_after(std::time::Duration::from_secs_f64(COPIED_SECS));
    }
    match act {
        Some(Act::Copy(id)) => {
            if let Some(item) = app.problems.items.iter().find(|i| i.id == id) {
                ctx.copy_text(report(app, item));
                log::info!("problem report copied: {}", item.text);
            }
            app.problems.copied = Some((id, now));
        }
        Some(Act::Close(id)) => close(app, id),
        Some(Act::Open(open)) => app.problems.open = open,
        None => {}
    }
}

/// One item: its status icon, its sentence, Copy under it, and close.
fn row(ui: &mut egui::Ui, n: usize, item: &Item, copied: bool, act: &mut Option<Act>) {
    ui.horizontal_top(|ui| {
        // The icon level with the sentence's first line.
        ui.vertical(|ui| {
            ui.add_space(2.0);
            theme::status_icon(ui, item.kind.status());
        });
        let text_w = ui.available_width() - CLOSE - ui.spacing().item_spacing.x;
        ui.vertical(|ui| {
            ui.set_width(text_w);
            ui.add(egui::Label::new(Text::ink(&item.text)).wrap());
            ui.add_space(2.0);
            let words = if copied { "Copied" } else { "Copy" };
            let r = Button::new(words)
                .icon(Icon::Copy)
                .look(Look::Plain)
                .show(ui)
                .accessible_name(copy_name(n))
                .on_hover_text(tr(
                    "Copy a detailed report to paste into an AI assistant, which can explain it",
                ));
            if copied {
                // Screen readers and agents hear it too.
                ui.ctx()
                    .accesskit_node_builder(r.id, |n| n.set_value(tr("Copied")));
            }
            if r.clicked() {
                *act = Some(Act::Copy(item.id));
            }
        });
        if icons::button(ui, Icon::Close, false, CLOSE, &close_name(n)).clicked() {
            *act = Some(Act::Close(item.id));
        }
    });
}

/// `YYYY-MM-DDTHH:MM:SS.mmmZ` of a time.
fn stamp(t: SystemTime) -> String {
    let d = t.duration_since(UNIX_EPOCH).unwrap_or_default();
    rs_engine::iso_utc(d.as_secs() as i64, d.subsec_millis())
}

fn mm(v: f64) -> String {
    let s = format!("{v:.2}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" { "0".into() } else { s.into() }
}

/// The report Copy puts on the clipboard: plain text for an AI assistant,
/// in English, with what it needs to explain the problem. Names only of
/// the printer and resin profiles: never a printer's address, key or
/// password.
pub fn report(app: &App, item: &Item) -> String {
    let mut out = Vec::<String>::new();
    out.push(r"OffGrid Slicer problem report: please explain this and how to fix it.".into());
    out.push(String::new());
    out.push(format!("Problem: {}", item.text));
    out.push(format!(
        "Kind: {} ({})",
        item.kind.name(),
        match item.kind.status() {
            Status::Problem => r"problem",
            _ => r"needs attention",
        }
    ));
    out.push(format!("When: {} (UTC)", stamp(item.when)));
    out.push(format!("Report made: {} (UTC)", stamp(SystemTime::now())));
    let others: Vec<&Item> = app
        .problems
        .items
        .iter()
        .filter(|i| i.id != item.id)
        .collect();
    if !others.is_empty() {
        out.push(format!("Other problems shown ({}):", others.len()));
        out.extend(
            others
                .iter()
                .map(|i| format!("- {} ({})", i.text, i.kind.name())),
        );
    }
    out.push(String::new());
    out.push(format!(
        "App: OffGrid Slicer {} (commit {})",
        env!("CARGO_PKG_VERSION"),
        crate::updates::BUILD_COMMIT
    ));
    out.push(format!("System: {}", crate::logs::system_version()));
    out.push(format!("Screen: {:?}", app.screen));
    out.push(format!("Tool: {:?}", app.tool));
    out.push(format!("Printer profile: {}", app.printer.name));
    out.push(format!(
        "Resin profile: {}",
        format!("{} {}", app.resin.brand, app.resin.name).trim()
    ));
    if app.plates.count() > 1 {
        out.push(format!(
            "Plates: {} (this is plate {})",
            app.plates.count(),
            app.plates.current + 1
        ));
    }
    out.push(String::new());
    let outside = crate::edit::outside_plate(app);
    let models: Vec<_> = app
        .scene
        .objects
        .iter()
        .filter(|o| o.kind == ObjectKind::Model)
        .collect();
    out.push(format!("Models on the plate: {}", models.len()));
    for o in models {
        let bb = o.world_bounds();
        let size = bb.max - bb.min;
        let key = crate::supports::obj_key(o.id);
        let supports = app
            .scene
            .supports
            .iter()
            .filter(|s| s.object_id_tip.as_deref() == Some(key.as_str()))
            .count();
        let mut line = format!(
            "- {}: size {} x {} x {} mm",
            o.name,
            mm(size.x),
            mm(size.y),
            mm(size.z)
        );
        if let Some(pl) = app.placements.get(&o.id) {
            let [px, py, pz] = pl.pos.map(mm);
            let [rx, ry, rz] = pl.rot.map(mm);
            let [sx, sy, sz] = pl.scale.map(mm);
            line.push_str(&format!(
                ", position X {px} Y {py} Z {pz} mm, rotation X {rx} Y {ry} Z {rz} degrees, \
                 scale X {sx} Y {sy} Z {sz}"
            ));
        }
        line.push_str(&format!(", {supports} supports"));
        line.push_str(if outside.contains(&o.id) {
            r", OUTSIDE the build area"
        } else {
            r", inside the build area"
        });
        if !o.visible {
            line.push_str(r", hidden");
        }
        out.push(line);
    }
    out.push(String::new());
    out.push(match &app.sliced {
        _ if app.slice_job.is_some() => r"Slicing: running now".into(),
        _ if app.slice_failed == Some(app.version) => {
            r"Slicing: failed for the plate as it is now".into()
        }
        Some(s) => format!(
            "Slicing: {} layers, {}",
            s.layers.len(),
            if s.version == app.version {
                r"up to date"
            } else {
                r"out of date (the plate changed since)"
            }
        ),
        None => r"Slicing: not sliced yet".into(),
    });
    out.push(String::new());
    let (path, lines) = crate::logs::recent_problems(LOG_LINES);
    match path {
        Some(p) => out.push(format!("App log: {}", p.display())),
        None => out.push(r"App log: this Mac has no folder for log files".into()),
    }
    out.push(format!(
        "Last {} warning and error lines in today's app log:",
        lines.len()
    ));
    if lines.is_empty() {
        out.push(r"(none)".into());
    }
    out.extend(lines);
    let mut s = out.join("\n");
    s.push('\n');
    s
}

/// The card's items for `get_state`.
pub fn state(app: &App) -> Option<Value> {
    let items = &app.problems.items;
    (!items.is_empty()).then(|| {
        json!(
            items
                .iter()
                .enumerate()
                .map(|(n, i)| json!({
                    "kind": i.kind.name(),
                    "status": match i.kind.status() {
                        Status::Problem => "problem",
                        _ => "attention",
                    },
                    "text": i.text,
                    "when": stamp(i.when),
                    "copy_button": copy_name(n),
                    "close_button": close_name(n),
                    "on_screen": n < VISIBLE || app.problems.open,
                }))
                .collect::<Vec<_>>()
        )
    })
}

/// The report of the `n`th item (from 0, newest first), for agents.
pub fn report_of(app: &App, n: usize) -> Result<String, String> {
    let items = &app.problems.items;
    items.get(n).map(|i| report(app, i)).ok_or_else(|| {
        if items.is_empty() {
            r"no problems are shown".into()
        } else {
            format!("only {} problem(s); item counts from 0", items.len())
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn facts(slicing: bool, sliced_ok: bool, error: Option<&str>) -> AppFacts {
        AppFacts {
            slicing,
            sliced_ok,
            error: error.map(str::to_string),
        }
    }

    #[test]
    fn a_slice_that_succeeds_clears_the_slicing_error_only() {
        let mut p = Problems::default();
        p.note_errors(&facts(false, false, Some("Could not save")), 0.0);
        p.note_errors(&facts(true, false, Some("Could not save")), 1.0);
        // The slice ends with an error: it is the slice's.
        p.note_errors(&facts(false, false, Some("Slicing failed")), 2.0);
        let texts = |p: &Problems| p.items.iter().map(|i| i.text.clone()).collect::<Vec<_>>();
        assert_eq!(texts(&p), ["Slicing failed", "Could not save"]);
        // The next slice succeeds: its error goes, the other stays.
        p.note_errors(&facts(true, false, Some("Slicing failed")), 3.0);
        p.note_errors(&facts(false, true, None), 4.0);
        assert_eq!(texts(&p), ["Could not save"]);
    }
}
