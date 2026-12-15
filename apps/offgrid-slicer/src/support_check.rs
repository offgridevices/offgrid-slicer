//! The support check: how well each model's supports hold it, measured by
//! [`rs_supports::assess`] (islands left in mid-air are left to slicing,
//! which finds them on the whole plate). It runs with automatic supports,
//! from their own scan of where the model needs support, and again on
//! demand ("Check supports") after supports are edited by hand. Its
//! findings show under the automatic supports in the Supports panel, in
//! the Preview step's list of what would spoil the print, and in
//! `get_state` for agents, while the plate is as it was checked.

use eframe::egui;
use rs_mesh::Bvh;
use rs_scene::{ObjectKind, ParametricSupport};
use rs_supports::{BuildOptions, Quality, QualityOptions};
use serde_json::{Value, json};

use crate::app::App;
use crate::i18n::{tr, trf};
use crate::jobs::Job;
use crate::panels::WorkResult;
use crate::theme;
use crate::ui_kit::tokens::color::Status;
use crate::ui_kit::{Button, Text};

/// One model's check.
#[derive(Debug, Clone)]
pub struct ModelCheck {
    pub id: u64,
    pub name: String,
    pub quality: Quality,
}

/// The plate's check, true while the plate is at `version`.
#[derive(Debug, Clone, Default)]
pub struct SupportCheck {
    pub version: u64,
    pub models: Vec<ModelCheck>,
}

/// How the app measures: as its automatic supports see the model, islands
/// left to slicing.
pub fn options(app: &App) -> QualityOptions {
    let mut q = QualityOptions::for_auto(crate::supports::auto_options(app));
    q.islands = false;
    q
}

/// The shapes of supports without settings of their own.
pub fn build_options(app: &App) -> BuildOptions {
    BuildOptions {
        fallback: app.supports.settings.clone(),
        ..BuildOptions::default()
    }
}

/// The check, if the plate has not changed since.
pub fn fresh(app: &App) -> Option<&SupportCheck> {
    app.supports
        .check
        .as_ref()
        .filter(|c| c.version == app.version)
}

/// Keep `models`' checks for the plate as it is now, with those of other
/// models still true (`was_fresh`: the check was true just before this
/// change).
pub fn record(app: &mut App, models: Vec<ModelCheck>, was_fresh: bool) {
    let mut all = if was_fresh {
        app.supports
            .check
            .take()
            .map(|c| c.models)
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    all.retain(|m| !models.iter().any(|n| n.id == m.id) && app.scene.object(m.id).is_some());
    all.extend(models);
    all.sort_by_key(|m| m.id);
    app.supports.check = Some(SupportCheck {
        version: app.version,
        models: all,
    });
}

/// What is wrong with one model's supports, in words; empty when nothing.
pub fn problems(m: &ModelCheck) -> Vec<String> {
    let q = &m.quality;
    let mut out = Vec::new();
    if let Some(first) = q.uncovered.iter().map(|u| u.point[2]).reduce(f64::min) {
        out.push(trf(
            "{}: {} place(s) needing support have no tip in reach (the lowest at {} mm)",
            &[&m.name, &q.uncovered.len(), &format!("{first:.1}")],
        ));
    }
    if !q.short_of_tips.is_empty() {
        out.push(trf(
            "{}: {} island(s) are longer than the tips under them hold",
            &[&m.name, &q.short_of_tips.len()],
        ));
    }
    if let Some(low) = q.unheld.first() {
        out.push(trf(
            "{}: nothing holds up {} part(s) of it (the lowest at {} mm), so they will come off the supports",
            &[&m.name, &q.unheld.len(), &format!("{:.1}", low.at[2])],
        ));
    }
    if q.overloaded_layers > 0 {
        let w = q.worst_tip_load;
        out.push(trf(
            "{}: a part at {} mm may tear off its supports, as the peel pulls up to {}× what its tips hold: turn the model, or add supports under it by hand",
            &[
                &m.name,
                &format!("{:.1}", w.at[2]),
                &format!("{:.1}", w.ratio),
            ],
        ));
    }
    out
}

/// Every model's problems, while the check is true.
pub fn plate_problems(app: &App) -> Vec<String> {
    fresh(app).map_or_else(Vec::new, |c| c.models.iter().flat_map(problems).collect())
}

/// The check in the Supports panel: each problem, or that every place is
/// held; and the button that checks again.
/// A sentence after its status's icon: the icon in the status colour, the
/// words in ink, wrapping under themselves.
fn note(ui: &mut egui::Ui, status: Status, text: &str) {
    ui.horizontal_top(|ui| {
        theme::status_icon(ui, status);
        ui.add(egui::Label::new(Text::ink(text)).wrap());
    });
}

pub fn rows(app: &mut App, ui: &mut egui::Ui, ctx: &egui::Context) {
    // A search shows the check's results with its button.
    crate::settings_search::along(ui, "Check supports", |ui| results(app, ui));
    if Button::new("Check supports").enabled(!app.scene.supports.is_empty() && app.work_job.is_none()).searched().show(ui)
    .on_hover_text(tr(
        "Measure how well the supports hold each model: places needing support with no tip in reach, islands longer than their tips hold, and the peel's pull on the tips",
    ))
    .clicked()
    {
        start(app, ctx);
    }
}

/// What the last check found, while it still holds.
fn results(app: &mut App, ui: &mut egui::Ui) {
    if let Some(c) = fresh(app).filter(|c| !c.models.is_empty()) {
        let lines: Vec<String> = c.models.iter().flat_map(problems).collect();
        if lines.is_empty() {
            let worst = c
                .models
                .iter()
                .map(|m| m.quality.worst_tip_load.ratio)
                .fold(0.0, f64::max);
            note(
                ui,
                Status::Ok,
                &trf(
                    "Support check: every place in reach of a tip; the peel pulls at most {}× what the tips hold",
                    &[&format!("{worst:.2}")],
                ),
            );
        } else {
            for l in &lines {
                note(ui, Status::Attention, l);
            }
        }
    }
}

/// Check every visible model's supports in the background.
pub fn start(app: &mut App, ctx: &egui::Context) {
    if app.work_job.is_some() {
        return;
    }
    let opts = options(app);
    let build = build_options(app);
    let version = app.version;
    let work: Vec<(u64, String, rs_mesh::Mesh, Vec<ParametricSupport>)> = app
        .scene
        .objects
        .iter()
        .filter(|o| o.visible && o.kind == ObjectKind::Model)
        .map(|o| {
            let key = crate::supports::obj_key(o.id);
            let supports: Vec<ParametricSupport> = app
                .scene
                .supports
                .iter()
                .filter(|s| s.object_id_tip.as_deref() == Some(key.as_str()))
                .cloned()
                .collect();
            (o.id, o.name.clone(), o.world_mesh(), supports)
        })
        .filter(|w| !w.3.is_empty())
        .collect();
    let n = work.len().max(1) as f64;
    app.work_job = Some(Job::spawn("Checking supports", ctx, move |ctl| {
        let mut models = Vec::new();
        for (k, (id, name, mesh, supports)) in work.into_iter().enumerate() {
            if ctl.cancel_flag().load(std::sync::atomic::Ordering::Relaxed) {
                return WorkResult::Failed(tr("Support check cancelled").to_string());
            }
            let bvh = Bvh::build(&mesh);
            let quality = rs_supports::assess(&mesh, &bvh, &supports, &build, &opts);
            models.push(ModelCheck { id, name, quality });
            ctl.set_progress((k + 1) as f64 / n);
        }
        WorkResult::Checked { version, models }
    }));
}

/// A check finished: kept if the plate has not changed meanwhile.
pub fn finished(app: &mut App, version: u64, models: Vec<ModelCheck>) {
    if version != app.version {
        app.message = Some((
            tr("The plate changed while its supports were checked: check again").to_string(),
            true,
        ));
        return;
    }
    let count = models.len();
    let problems: usize = models.iter().map(|m| problems(m).len()).sum();
    record(app, models, false);
    app.message = Some((
        if problems == 0 {
            trf(
                "Checked supports on {} model(s): every place held",
                &[&count],
            )
        } else {
            trf(
                "Checked supports on {} model(s): {} problem(s), see Supports",
                &[&count, &problems],
            )
        },
        false,
    ));
}

/// The check for agents: each model's measurements, and whether the plate
/// is still as it was checked.
pub fn state(app: &App) -> Option<Value> {
    let c = app.supports.check.as_ref()?;
    let round = |v: f64| (v * 100.0).round() / 100.0;
    Some(json!({
        "fresh": c.version == app.version,
        "check_button": tr("Check supports"),
        "models": c.models.iter().map(|m| {
            let q = &m.quality;
            let w = q.worst_tip_load;
            json!({
                "model": m.name,
                "id": m.id,
                "sound": q.sound(),
                "supports": q.supports,
                "on_model": q.on_model,
                "contact_mm2": round(q.contact_mm2),
                "places_needing_support": q.places,
                "out_of_reach": q.uncovered.iter().take(20).map(|u| json!({
                    "at_mm": u.point.map(round),
                    "island": u.island,
                    "nearest_tip_mm": if u.nearest_mm.is_finite() { json!(round(u.nearest_mm)) } else { Value::Null },
                })).collect::<Vec<_>>(),
                "out_of_reach_count": q.uncovered.len(),
                "islands_short_of_tips": q.short_of_tips.iter().map(|s| json!({
                    "at_mm": s.point.map(round),
                    "length_mm": round(s.length_mm),
                    "tips": s.tips,
                })).collect::<Vec<_>>(),
                "peak_peel_n": round(q.peak_peel_n),
                "peak_held_peel_n": round(q.peak_held_peel_n),
                "worst_tip_load": {
                    "ratio": round(w.ratio),
                    "force_n": round(w.force_n),
                    "tips": w.tips,
                    "at_mm": w.at.map(round),
                },
                "overloaded_layers": q.overloaded_layers,
                "unheld_parts": q.unheld.iter().take(20).map(|u| json!({
                    "at_mm": u.at.map(round),
                    "area_mm2": round(u.area_mm2),
                    "pull_n": round(u.force_n),
                })).collect::<Vec<_>>(),
                "problems": problems(m),
            })
        }).collect::<Vec<_>>(),
    }))
}
