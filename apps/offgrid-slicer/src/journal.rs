//! The print journal (File › Print journal…): every print file exported or
//! sent, with the printer and resin settings used, so a good print can be
//! repeated and a bad one remembered. Each entry records the plate as
//! printed (each model's fingerprint, which way up it stood, its supports
//! and their settings, and what the support check said) and takes how the
//! print went, what went wrong, a rating, a comment and the real print
//! time. Kept in `journal.json` in the configuration folder, on this
//! computer only: nothing is sent anywhere.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use eframe::egui;
use rs_core::{PrinterProfile, ResinProfile};
use serde::{Deserialize, Serialize};

use crate::app::App;
use crate::i18n::{tr, trf};
use crate::theme;
use crate::ui_kit::segmented;
use crate::ui_kit::{Button, Checkbox, SearchField, Text, TextField};

/// The journal file in the configuration folder.
const FILE: &str = "journal.json";
/// Entries kept; the oldest go first.
const MAX_ENTRIES: usize = 500;
/// Least time between writes while entries are being edited.
const SAVE_EVERY: Duration = Duration::from_secs(2);

/// One exported or sent print.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Entry {
    /// When, in seconds since 1970 (UTC).
    pub when: i64,
    /// The print file's name.
    pub file: String,
    /// Where it went: the folder it was saved in or the printer it was
    /// sent to.
    pub place: String,
    pub layers: usize,
    pub print_time_s: u32,
    pub volume_mm3: f64,
    pub printer: PrinterProfile,
    pub resin: ResinProfile,
    /// 0 (not rated) to 5.
    pub rating: u8,
    pub comment: String,
    /// The print's real time on the printer, minutes; 0 when not noted.
    pub real_minutes: u32,
    /// The plate as printed.
    pub plate: Plate,
    /// How the print went.
    pub outcome: Outcome,
    /// What went wrong, when it did.
    pub cause: Cause,
}

/// How a print went.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    #[default]
    NotSaid,
    Fine,
    PartlyFailed,
    Failed,
}

impl Outcome {
    const SAID: [Self; 3] = [Self::Fine, Self::PartlyFailed, Self::Failed];

    fn label(self) -> &'static str {
        match self {
            Self::NotSaid => "Not said",
            Self::Fine => "Printed fine",
            Self::PartlyFailed => "Partly failed",
            Self::Failed => "Failed",
        }
    }
}

/// What went wrong in a print that failed, in all or in part.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Cause {
    #[default]
    NotSaid,
    OffThePlate,
    SupportsLetGo,
    StuckToTheFilm,
    ModelSplit,
    Other,
}

impl Cause {
    const SAID: [Self; 5] = [
        Self::OffThePlate,
        Self::SupportsLetGo,
        Self::StuckToTheFilm,
        Self::ModelSplit,
        Self::Other,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::NotSaid => "Not said",
            Self::OffThePlate => "Came off the plate",
            Self::SupportsLetGo => "Supports broke or let go",
            Self::StuckToTheFilm => "Stuck to the film",
            Self::ModelSplit => "The model cracked or split",
            Self::Other => "Something else",
        }
    }
}

/// The plate as printed: enough to tell later which ways up and which
/// supports print well.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Plate {
    /// Of the models, their placing and their supports together.
    pub fingerprint: String,
    pub models: Vec<PlacedModel>,
    /// The support shape and automatic-support settings in use, as a
    /// support preset keeps them ([`crate::support_presets::Values::to_json`]).
    pub supports: Option<serde_json::Value>,
}

/// One model as printed.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PlacedModel {
    pub name: String,
    /// Of the mesh as loaded, before placing: the same file gives the same
    /// fingerprint.
    pub fingerprint: String,
    /// Its placing on the plate (rows of a 4 × 4 matrix, mm).
    pub transform: [[f64; 4]; 4],
    /// The direction, in the model's own frame, that faced the plate.
    pub down: [f64; 3],
    pub supports: usize,
    /// Of those, standing on the model.
    pub on_model: usize,
    /// What the support check said, when it was up to date.
    pub check: Option<CheckNote>,
}

/// The support check's verdict on a model at export.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CheckNote {
    /// Every place in reach of a tip, no island short of tips, no layer
    /// pulling harder than its tips hold.
    pub sound: bool,
    /// The worst peel pull over what the tips under it hold.
    pub worst_tip_load: f64,
    /// The film's largest pull on parts held by tips, N.
    pub peak_held_peel_n: f64,
}

/// A fingerprint of bytes (64-bit FNV-1a, as hex): stable across runs and
/// builds, for telling the same mesh again, not for security.
fn fingerprint(words: impl Iterator<Item = u64>) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for w in words {
        for b in w.to_le_bytes() {
            h ^= u64::from(b);
            h = h.wrapping_mul(0x0100_0000_01b3);
        }
    }
    format!("{h:016x}")
}

/// Of a mesh: its corners and triangles.
fn mesh_fingerprint(m: &rs_mesh::Mesh) -> String {
    let corners = m
        .positions
        .iter()
        .flat_map(|p| p.iter().map(|c| u64::from(c.to_bits())));
    let triangles = m
        .triangles
        .iter()
        .flat_map(|t| t.iter().map(|&i| u64::from(i)));
    fingerprint(
        [m.positions.len() as u64, m.triangles.len() as u64]
            .into_iter()
            .chain(corners)
            .chain(triangles),
    )
}

/// The visible models on the plate, as they stand, with their supports.
fn plate(app: &App) -> Plate {
    let check = crate::support_check::fresh(app);
    let mut words: Vec<u64> = Vec::new();
    let models: Vec<PlacedModel> = app
        .scene
        .objects
        .iter()
        .filter(|o| o.visible && o.kind == rs_scene::ObjectKind::Model)
        .map(|o| {
            let key = crate::supports::obj_key(o.id);
            let held: Vec<&rs_scene::ParametricSupport> = app
                .scene
                .supports
                .iter()
                .filter(|s| s.object_id_tip.as_deref() == Some(key.as_str()))
                .collect();
            let down = rs_orient::rotation::down_for_rotation(&o.transform);
            let fingerprint = mesh_fingerprint(&o.mesh);
            words.extend(u64::from_str_radix(&fingerprint, 16));
            words.extend(o.transform.0.iter().flatten().map(|v| v.to_bits()));
            for s in &held {
                words.extend(s.tip.iter().chain(&s.base).map(|v| v.to_bits()));
            }
            PlacedModel {
                name: o.name.clone(),
                fingerprint,
                transform: o.transform.0,
                down: [down.x, down.y, down.z],
                supports: held.len(),
                on_model: held.iter().filter(|s| s.stands_on_model()).count(),
                check: check
                    .and_then(|c| c.models.iter().find(|m| m.id == o.id))
                    .map(|m| CheckNote {
                        sound: m.quality.sound(),
                        worst_tip_load: m.quality.worst_tip_load.ratio,
                        peak_held_peel_n: m.quality.peak_held_peel_n,
                    }),
            }
        })
        .collect();
    Plate {
        fingerprint: fingerprint(words.into_iter()),
        supports: models
            .iter()
            .any(|m| m.supports > 0)
            .then(|| crate::support_presets::Values::of(&app.supports).to_json()),
        models,
    }
}

impl Entry {
    /// When, as people read it.
    pub(crate) fn date(&self) -> String {
        let iso = rs_engine::iso_utc(self.when, 0);
        // "YYYY-MM-DDTHH:MM:SS.sssZ" → "YYYY-MM-DD HH:MM UTC"
        format!("{} {} UTC", &iso[..10], &iso[11..16])
    }

    /// The row's name for agents and screen readers.
    fn row(&self) -> String {
        format!("{} {}", self.file, self.date())
    }

    fn matches(&self, find: &str) -> bool {
        let find = find.trim().to_lowercase();
        find.is_empty()
            || [
                self.file.as_str(),
                self.printer.name.as_str(),
                &self.resin.header_name(),
                self.comment.as_str(),
                self.place.as_str(),
            ]
            .iter()
            .any(|s| s.to_lowercase().contains(&find))
    }
}

/// The journal and its window.
#[derive(Default)]
pub struct Journal {
    pub open: bool,
    pub entries: Vec<Entry>,
    /// The search field.
    pub find: String,
    /// The folder `entries` came from (None before loading, or with no
    /// configuration folder).
    loaded: Option<Option<PathBuf>>,
    dirty: bool,
    saved_at: Option<Instant>,
}

fn path_in(dir: &Path) -> PathBuf {
    dir.join(FILE)
}

/// Read the journal in `dir`; a missing file is an empty journal.
fn load(dir: &Path) -> Result<Vec<Entry>, String> {
    match std::fs::read(path_in(dir)) {
        Ok(b) => serde_json::from_slice(&b).map_err(|e| e.to_string()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(e.to_string()),
    }
}

/// Load the journal of the current configuration folder (another user's
/// after switching), writing the previous one first if it changed.
fn ensure(app: &mut App) {
    let dir = app.settings.dir().map(Path::to_path_buf);
    if app.journal.loaded.as_ref() == Some(&dir) {
        return;
    }
    save(app, true);
    app.journal.entries = match dir.as_deref().map(load) {
        Some(Ok(e)) => e,
        Some(Err(e)) => {
            app.message = Some((trf("Could not read the print journal: {}", &[&e]), true));
            Vec::new()
        }
        None => Vec::new(),
    };
    app.journal.loaded = Some(dir);
    app.journal.dirty = false;
}

/// Write the journal if it changed: now, or at most every few seconds.
fn save(app: &mut App, now: bool) {
    let j = &mut app.journal;
    if !j.dirty || (!now && j.saved_at.is_some_and(|t| t.elapsed() < SAVE_EVERY)) {
        return;
    }
    let Some(Some(dir)) = &j.loaded else {
        j.dirty = false;
        return;
    };
    let result = serde_json::to_vec_pretty(&j.entries)
        .map_err(|e| e.to_string())
        .and_then(|b| crate::settings_ui::write_atomic(&path_in(dir), &b));
    j.dirty = false;
    j.saved_at = Some(Instant::now());
    if let Err(e) = result {
        app.message = Some((trf("Could not save the print journal: {}", &[&e]), true));
    }
}

/// Note a print file just exported or sent as `file` to `place`, from the
/// current slice, printer and resin.
pub fn record(app: &mut App, file: &str, place: &str) {
    if !app.settings.prefs.journal {
        return;
    }
    let Some(s) = &app.sliced else { return };
    let entry = Entry {
        when: i64::try_from(crate::settings_ui::unix_now()).unwrap_or(0),
        file: file.into(),
        place: place.into(),
        layers: s.layers.len(),
        print_time_s: s.print_time_s,
        volume_mm3: s.volume_mm3,
        printer: app.printer.clone(),
        resin: app.resin.clone(),
        plate: plate(app),
        ..Default::default()
    };
    ensure(app);
    let j = &mut app.journal;
    j.entries.insert(0, entry);
    j.entries.truncate(MAX_ENTRIES);
    j.dirty = true;
}

/// Entries `get_state` lists, newest first.
const STATE_ENTRIES: usize = 10;

/// For `get_state`: whether the journal window is open and its newest
/// entries (once it was opened or a print exported), each with `row`, the
/// start of its controls' names.
pub fn state(app: &App) -> serde_json::Value {
    let j = &app.journal;
    let entries: Vec<serde_json::Value> = j
        .entries
        .iter()
        .take(STATE_ENTRIES)
        .map(|e| {
            serde_json::json!({
                "row": e.row(),
                "file": e.file,
                "when": e.date(),
                "printer": e.printer.name,
                "resin": e.resin.header_name(),
                "outcome": e.outcome,
                "cause": e.cause,
                "rating": e.rating,
                "comment": e.comment,
                "plate_fingerprint": e.plate.fingerprint,
                "models": e.plate.models.iter().map(|m| serde_json::json!({
                    "name": m.name,
                    "fingerprint": m.fingerprint,
                    "down": m.down,
                    "supports": m.supports,
                    "on_model": m.on_model,
                    "check": m.check,
                })).collect::<Vec<_>>(),
            })
        })
        .collect();
    serde_json::json!({
        "open": j.open,
        "keeping": app.settings.prefs.journal,
        "entries": entries,
        "more": j.entries.len().saturating_sub(STATE_ENTRIES),
    })
}

/// Take an entry's printer and resin settings into use.
fn use_settings(app: &mut App, i: usize) {
    let Some(e) = app.journal.entries.get(i).cloned() else {
        return;
    };
    crate::settings_ui::use_profiles(app, e.printer, e.resin);
    app.message = Some((
        trf(
            "Took the printer and resin settings of {}: check them, then Save or Save as",
            &[&e.file],
        ),
        false,
    ));
}

/// What an entry's row asks for.
enum Do {
    Use(usize),
    Delete(usize),
}

/// The window, and writing changes; each frame.
pub fn window(app: &mut App, ctx: &egui::Context) {
    if app.journal.open {
        ensure(app);
        show(app, ctx);
    }
    save(app, false);
    if app.journal.dirty {
        ctx.request_repaint_after(SAVE_EVERY);
    }
}

/// Write any change before the app closes.
pub fn on_exit(app: &mut App) {
    save(app, true);
}

fn show(app: &mut App, ctx: &egui::Context) {
    let search_box = egui::Id::unique("journal_find");
    if crate::app::search_window_escape(ctx, &mut app.journal.find, search_box) {
        app.journal.open = false;
        return;
    }
    let mut open = true;
    let mut action = None;
    let mut changed = false;
    let mut prefs_changed = false;
    egui::Window::new(tr("Print journal"))
        .default_pos(crate::layout::WINDOW_POS)
        .open(&mut open)
        .default_width(460.0)
        .resizable(true)
        .collapsible(false)
        .show(ctx, |ui| {
            prefs_changed = Checkbox::new(
                &mut app.settings.prefs.journal,
                "Keep a journal of exported prints",
            )
            .show(ui)
            .changed();
            let j = &mut app.journal;
            SearchField::new(&mut j.find, "Find in the journal")
                .id(search_box)
                .show(ui);
            if j.entries.is_empty() {
                ui.label(Text::muted(tr("Exported and sent prints are listed here.")));
                return;
            }
            egui::ScrollArea::vertical()
                .max_height(420.0)
                .show(ui, |ui| {
                    let find = j.find.clone();
                    for (i, e) in j.entries.iter_mut().enumerate() {
                        if !e.matches(&find) {
                            continue;
                        }
                        if entry_ui(ui, i, e, &mut action) {
                            changed = true;
                        }
                        ui.separator();
                    }
                });
        });
    app.journal.open = open;
    if changed {
        app.journal.dirty = true;
    }
    if prefs_changed {
        app.settings.mark_prefs();
    }
    match action {
        Some(Do::Use(i)) => use_settings(app, i),
        Some(Do::Delete(i)) if i < app.journal.entries.len() => {
            app.journal.entries.remove(i);
            app.journal.dirty = true;
        }
        _ => {}
    }
}

/// One entry; true when it was edited.
fn entry_ui(ui: &mut egui::Ui, i: usize, e: &mut Entry, action: &mut Option<Do>) -> bool {
    let row = e.row();
    let mut changed = false;
    ui.push_id(i, |ui| {
        ui.horizontal(|ui| {
            ui.label(Text::strong(&e.file));
            ui.label(Text::help(e.date()));
        });
        ui.label(Text::help(trf(
            "{} · {} · {} layers · {} · {} ml",
            &[
                &e.printer.name,
                &e.resin.header_name(),
                &e.layers,
                &theme::duration(f64::from(e.print_time_s)),
                &format!("{:.2}", e.volume_mm3 / 1000.0),
            ],
        )));
        if !e.place.is_empty() {
            ui.label(Text::help(&e.place));
        }
        ui.horizontal(|ui| {
            ui.label(tr("Rating"));
            for n in 1..=5u8 {
                let r = segmented::toggle(ui, e.rating >= n, &n.to_string())
                    .accessible_name(format!("{row} {}", trf("{} of 5 stars", &[&n])))
                    .on_hover_text(tr("Click the current rating again to clear it"));
                if r.clicked() {
                    e.rating = if e.rating == n { 0 } else { n };
                    changed = true;
                }
            }
        });
        ui.horizontal_wrapped(|ui| {
            ui.label(tr("How did the print go?"));
            for o in Outcome::SAID {
                let r = segmented::toggle(ui, e.outcome == o, tr(o.label()))
                    .accessible_name(format!("{row} {}", tr(o.label())))
                    .on_hover_text(tr("Click it again to clear it"));
                if r.clicked() {
                    e.outcome = if e.outcome == o { Outcome::NotSaid } else { o };
                    if e.outcome == Outcome::Fine || e.outcome == Outcome::NotSaid {
                        e.cause = Cause::NotSaid;
                    }
                    changed = true;
                }
            }
        });
        if matches!(e.outcome, Outcome::PartlyFailed | Outcome::Failed) {
            ui.horizontal_wrapped(|ui| {
                ui.label(tr("What went wrong?"));
                for c in Cause::SAID {
                    let r = segmented::toggle(ui, e.cause == c, tr(c.label()))
                        .accessible_name(format!("{row} {}", tr(c.label())))
                        .on_hover_text(tr("Click it again to clear it"));
                    if r.clicked() {
                        e.cause = if e.cause == c { Cause::NotSaid } else { c };
                        changed = true;
                    }
                }
            });
        }
        if !e.plate.models.is_empty() {
            let supports: usize = e.plate.models.iter().map(|m| m.supports).sum();
            let on_model: usize = e.plate.models.iter().map(|m| m.on_model).sum();
            ui.label(Text::help(trf(
                "{} model(s), {} supports ({} on the model)",
                &[&e.plate.models.len(), &supports, &on_model],
            )));
        }
        ui.horizontal(|ui| {
            ui.label(tr("Real print time"));
            changed |= ui
                .add(
                    crate::limits::Field::count(&mut e.real_minutes, crate::limits::PRINT_MINUTES)
                        .suffix(" min"),
                )
                .accessible_name(format!("{row} {}", tr("Real print time")))
                .on_hover_text(tr(
                    "How long the print took on the printer; 0 when not noted",
                ))
                .changed();
        });
        changed |= TextField::lines(&mut e.comment, 1)
            .fill()
            .hint("How did it print?")
            .show(ui)
            .accessible_name(format!("{row} {}", tr("Comment")))
            .changed();
        ui.horizontal(|ui| {
            if theme::in_row(
                Button::new("Use this printer and resin").show(ui),
                &row,
                "Use this printer and resin",
            )
            .on_hover_text(tr(
                "Load the printer and resin settings this print was made with",
            ))
            .clicked()
            {
                *action = Some(Do::Use(i));
            }
            if theme::in_row(Button::new("Delete entry").show(ui), &row, "Delete entry").clicked() {
                *action = Some(Do::Delete(i));
            }
        });
    });
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entries_read_back_and_find_matches_any_field() {
        let e = Entry {
            when: 1_764_892_800, // 2025-12-05 00:00 UTC
            file: "Part.goo".into(),
            comment: "Clean, no lines".into(),
            rating: 4,
            ..Default::default()
        };
        assert_eq!(e.date(), "2025-12-05 00:00 UTC");
        assert!(e.matches("part") && e.matches("LINES") && e.matches(" "));
        assert!(!e.matches("bracket"));
        let text = serde_json::to_vec(&vec![e.clone()]).unwrap();
        let back: Vec<Entry> = serde_json::from_slice(&text).unwrap();
        assert_eq!(back, vec![e]);
        // Fields added later read as their defaults.
        let old: Vec<Entry> = serde_json::from_str(r#"[{"file":"a.goo"}]"#).unwrap();
        assert_eq!(old[0].rating, 0);
        assert_eq!(
            (old[0].outcome, old[0].cause),
            (Outcome::NotSaid, Cause::NotSaid)
        );
        assert!(old[0].plate.models.is_empty());
    }

    #[test]
    fn a_mesh_has_the_same_fingerprint_until_it_changes() {
        let m = rs_mesh::cuboid(rs_mesh::Vec3::ZERO, rs_mesh::Vec3::new(10.0, 10.0, 5.0));
        let a = mesh_fingerprint(&m);
        assert_eq!(a, mesh_fingerprint(&m.clone()));
        // Fixed across builds: a stored fingerprint keeps naming the mesh.
        assert_eq!(fingerprint([1u64].into_iter()), "89cd31291d2aefa4");
        let mut moved = m.clone();
        moved.positions[0][2] += 0.01;
        assert_ne!(a, mesh_fingerprint(&moved));
    }
}
