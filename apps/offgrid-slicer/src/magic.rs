//! "Prepare everything" (P): one click starts the plate over with the
//! recommended settings ([`reset_to_recommended`]), then orients and
//! supports every model, one after another in the background, and
//! arranges the plate. When everything fits, it ends on the Preview step,
//! which slices the plate. All of it is one undo step: one Cmd+Z brings
//! back the settings, supports and places it changed.
//!
//! Its last steps, arranging the plate and checking that everything is on
//! it, need each model's raft where the model stands; they wait for the
//! rafts, made in the background, so the window never stands still. They
//! show in the status bar ([`finish_status`]); Cancel or Escape there
//! leaves every model where the supports left it.

use std::collections::HashMap;

use eframe::egui;
use rs_scene::ObjectKind;

use crate::app::{App, Gesture, Placement};
use crate::ui_kit::Button;
use crate::ui_kit::tokens::color;
use crate::ui_kit::tokens::radius;
use crate::ui_kit::tokens::size;

/// The run in progress.
pub struct Magic {
    /// Models still to orient and support, last first.
    todo: Vec<u64>,
    /// Models it has started on (some may have been deleted since).
    started: Vec<u64>,
    /// Stopped before the end: stay where we are.
    stopped: bool,
    /// Its undo step: everything it does undoes at once.
    step: Option<Gesture>,
    /// Its last steps, once every model is done.
    finishing: Option<Finishing>,
}

/// P's last steps, each run once the rafts it needs are made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Finish {
    /// Arranging the plate (it needs the rafts where the models stand).
    Arrange,
    /// Checking that everything, rafts too, is on the plate, then Preview.
    Check,
}

impl Finish {
    /// Its name, in English (an agent's running tasks).
    pub fn name(self) -> &'static str {
        match self {
            Finish::Arrange => "Arranging the plate…",
            Finish::Check => "Checking the plate…",
        }
    }
    /// What the status bar calls it.
    pub fn label(self) -> &'static str {
        crate::i18n::tr(self.name())
    }
}

struct Finishing {
    stage: Finish,
    /// Cancelled: arrange nothing more, and put back what was arranged.
    cancelled: bool,
    /// The plate and status line before arranging, to put back.
    before: Option<Before>,
}

struct Before {
    placements: HashMap<u64, Placement>,
    message: Option<(String, bool)>,
}

/// Whether "Prepare everything" is running.
pub fn running(app: &App) -> bool {
    app.magic.is_some()
}

/// Start on the live plate's visible models.
pub fn start(app: &mut App, ctx: &egui::Context) {
    if running(app) {
        app.message = Some((
            crate::i18n::tr("Already preparing everything").to_string(),
            false,
        ));
        return;
    }
    if app.work_job.is_some() || crate::batch::is_running(app) {
        app.message = Some((
            crate::i18n::tr("Still busy with another task: try again when it has finished")
                .to_string(),
            false,
        ));
        return;
    }
    let models: Vec<u64> = app
        .scene
        .objects
        .iter()
        .filter(|o| o.kind == ObjectKind::Model && o.visible && app.placements.contains_key(&o.id))
        .map(|o| o.id)
        .collect();
    if models.is_empty() {
        app.message = Some((
            crate::i18n::tr("Nothing to prepare: add a model, or show the hidden ones").to_string(),
            false,
        ));
        return;
    }
    // One undo step from here: the settings put back, every model done
    // again, the plate arranged.
    let step = app.begin_gesture();
    reset_to_recommended(app, &models);
    let mut todo = models;
    todo.reverse();
    app.magic = Some(Magic {
        todo,
        started: Vec::new(),
        stopped: false,
        step,
        finishing: None,
    });
    poll(app, ctx);
}

/// Put the Prepare step back to the recommended settings, as P starts
/// over: the support preset in use (its own values; the built-in type's
/// when no preset is in use), the default raft for every model, the
/// default hollowing settings with every model `models` solid again and
/// its drain holes gone, and no supports (P places them all again). The
/// printer and resin profiles are the person's choice, and stay.
fn reset_to_recommended(app: &mut App, models: &[u64]) {
    crate::support_presets::ensure_loaded(app);
    let kind = app.supports.preset;
    let (name, values) = app
        .supports
        .preset_in_use
        .as_deref()
        .and_then(|n| app.support_presets.find(n))
        .unwrap_or_else(|| {
            (
                kind.name().to_string(),
                crate::support_presets::Values::builtin(kind),
            )
        });
    crate::app::PrepareSettings {
        supports: values,
        preset_in_use: Some(name),
        raft: crate::supports::default_raft(),
        hollow: crate::panels::HollowPrefs::default(),
    }
    .put(app);
    app.scene.rafts.clear();
    for &id in models {
        for child in app.children_of(id) {
            if app
                .scene
                .object(child)
                .is_some_and(|o| o.kind == ObjectKind::Hole)
            {
                app.remove_with_children(child);
            }
        }
        if let Some(o) = app.scene.object_mut(id) {
            o.hollow_inner = None;
            o.hollow_recipe = None;
            o.hollow_blockers.clear();
        }
    }
    app.scene.supports.clear();
    app.changed();
}

/// Stop after the model being worked on; in the last steps, leave every
/// model where its supports left it.
pub fn stop(app: &mut App) {
    if let Some(m) = &mut app.magic {
        m.todo.clear();
        m.stopped = true;
        if let Some(f) = &mut m.finishing {
            f.cancelled = true;
        }
    }
}

/// The last step running, if P is in its last steps.
pub fn finishing(app: &App) -> Option<Finish> {
    let f = app.magic.as_ref()?.finishing.as_ref()?;
    (!f.cancelled).then_some(f.stage)
}

/// P's last step in the status bar, as a job shows: a spinner, the step
/// and Cancel. Returns whether Cancel was clicked.
pub fn finish_status(ui: &mut egui::Ui, app: &App) -> bool {
    let Some(stage) = finishing(app) else {
        return false;
    };
    ui.add(egui::Spinner::new().color(color::working()));
    crate::theme::progress(
        ui,
        egui::ProgressBar::new(match stage {
            Finish::Arrange => 0.5,
            Finish::Check => 0.9,
        })
        .fill(color::progress_fill())
        .desired_width(160.0)
        .desired_height(size::ROW_H)
        .corner_radius(radius::CONTROL)
        .text(stage.label()),
    );
    Button::new("Cancel").show(ui).clicked()
}

/// Take the next step once the last one has landed (supports placed again
/// for a model changed meanwhile too). Call every frame.
pub fn poll(app: &mut App, ctx: &egui::Context) {
    if app.magic.is_none()
        || app.work_job.is_some()
        || app.orient.then_support.is_some()
        || crate::supports::settling(app)
    {
        return;
    }
    ctx.request_repaint();
    let Some(m) = app.magic.as_mut() else { return };
    if m.finishing.is_some() {
        finish_step(app);
        return;
    }
    // The next model that is still on the plate.
    while let Some(id) = m.todo.pop() {
        if app.scene.object(id).is_none() {
            continue;
        }
        m.started.push(id);
        app.orient.on_supports = true;
        app.orient.lift_mm = app.orient.lift_mm.max(1.0);
        app.orient.then_support = Some(id);
        crate::panels::start_orient(app, ctx, id);
        return;
    }
    m.finishing = Some(Finishing {
        stage: Finish::Arrange,
        cancelled: false,
        before: None,
    });
    finish_step(app);
}

/// Take P's next last step once the rafts it needs are made; made here
/// instead, they would hold the window still for a moment each.
fn finish_step(app: &mut App) {
    let Some(f) = app.magic.as_ref().and_then(|m| m.finishing.as_ref()) else {
        return;
    };
    let (stage, cancelled) = (f.stage, f.cancelled);
    if !cancelled {
        crate::supports::shown(app);
        if !crate::supports::rafts_ready(app) {
            return;
        }
    }
    let Some(mut m) = app.magic.take() else {
        return;
    };
    let go_on = match (stage, cancelled) {
        (Finish::Arrange, _) => {
            let before = Before {
                placements: app.placements.clone(),
                message: app.message.clone(),
            };
            let checks = finish(app, &m, cancelled);
            if let Some(f) = &mut m.finishing {
                f.before = Some(before);
                f.stage = Finish::Check;
            }
            checks && !cancelled
        }
        (Finish::Check, false) => {
            check(app, &m);
            false
        }
        (Finish::Check, true) => {
            // Put back what was arranged, then say so as if it never was.
            if let Some(b) = m.finishing.as_mut().and_then(|f| f.before.take()) {
                for (id, p) in &b.placements {
                    if app.placements.get(id) != Some(p) && app.scene.object(*id).is_some() {
                        app.placements.insert(*id, *p);
                        app.apply_placement(*id);
                    }
                }
                app.message = b.message;
            }
            finish(app, &m, true);
            false
        }
    };
    if go_on {
        app.magic = Some(m);
        return;
    }
    app.end_gesture(m.step);
}

/// Arrange (unless `cancelled`) and say what was done; returns whether
/// to go on to [`check`], with the rafts where the models stand now.
fn finish(app: &mut App, m: &Magic, cancelled: bool) -> bool {
    // Deleted while it ran: nothing is left to arrange or slice.
    let models = app
        .scene
        .objects
        .iter()
        .filter(|o| o.kind == ObjectKind::Model && o.visible)
        .count();
    if models == 0 {
        app.message = Some((
            crate::i18n::tr("Nothing left on the plate to prepare").to_string(),
            false,
        ));
        return false;
    }
    // What became of the models it worked on.
    let left: Vec<u64> = m
        .started
        .iter()
        .copied()
        .filter(|&id| app.scene.object(id).is_some())
        .collect();
    let deleted = m.started.len() - left.len();
    let supported = left
        .iter()
        .filter(|&&id| crate::panels::has_supports(app, id))
        .count();
    let unsupported = left.len() - supported;
    // Notes from the last step (islands left, cups to vent) stay readable
    // after the arrange message.
    let last = app.message.clone().filter(|(_, warn)| *warn);
    // In Prepare everything's own undo step.
    let arranged = if cancelled {
        crate::i18n::tr("Stopped before arranging the plate").to_string()
    } else {
        let held = std::mem::replace(&mut app.hold_checkpoints, true);
        crate::panels::arrange_and_report(app);
        app.hold_checkpoints = held;
        app.message.clone().map(|(t, _)| t).unwrap_or_default()
    };
    let mut text = match supported {
        0 => String::new(),
        1 => crate::i18n::tr("Oriented and supported 1 model").to_string(),
        n => crate::i18n::trf("Oriented and supported {} models", &[&n]),
    };
    // Lifted for supports it did not get: printed, it would hang in the
    // resin.
    match unsupported {
        0 => {}
        1 => text.push_str(crate::i18n::tr(
            "; 1 model got no supports: see Automatic supports for why",
        )),
        n => text.push_str(&crate::i18n::trf(
            "; {} models got no supports: see Automatic supports for why",
            &[&n],
        )),
    }
    match deleted {
        0 => {}
        1 => text.push_str(crate::i18n::tr("; 1 model was deleted before it was done")),
        n => text.push_str(&crate::i18n::trf(
            "; {} models were deleted before they were done",
            &[&n],
        )),
    }
    // "Arranged …" goes on lower case; the rest (names) as it is.
    let mut chars = arranged.chars();
    let arranged: String = chars
        .next()
        .map(|c| c.to_lowercase().chain(chars).collect())
        .unwrap_or_default();
    text.push_str(&crate::i18n::trf("; {}", &[&arranged]));
    // Nothing supported to name first: the next part starts it.
    if let Some(rest) = text.strip_prefix("; ") {
        let mut chars = rest.chars();
        text = chars
            .next()
            .map(|c| c.to_uppercase().chain(chars).collect())
            .unwrap_or_default();
    }
    // First: what P put back, and how to have it again.
    let undo = crate::keymap::key_text(&app.settings.prefs.shortcuts, crate::keymap::Action::Undo);
    let reset = if undo.is_empty() {
        crate::i18n::tr("Reset to recommended settings").to_string()
    } else {
        crate::i18n::trf("Reset to recommended settings · {} to undo", &[&undo])
    };
    text = format!("{reset}. {text}");
    let warn = unsupported > 0 || app.message.as_ref().is_some_and(|(_, w)| *w);
    app.message = Some(match last {
        Some((note, _)) => (format!("{text}. {note}"), true),
        None => (text, warn),
    });
    // Stopped before arranging: the way to finish it, last.
    if cancelled {
        let key = crate::keymap::key_text(
            &app.settings.prefs.shortcuts,
            crate::keymap::Action::Arrange,
        );
        let hint = if key.is_empty() {
            crate::i18n::tr("Arrange the plate to fit everything on it").to_string()
        } else {
            crate::i18n::trf("Press {} to arrange it", &[&key])
        };
        if let Some((text, _)) = &mut app.message {
            text.push_str(". ");
            text.push_str(&hint);
        }
    }
    // Not sliced with a model hanging where its supports should be.
    unsupported == 0
}

/// Everything on the plate, supports and rafts too: slice it, ready to
/// export or send. The rafts are where the models stand now ([`finish_step`]
/// waits for them): the decision is on them too.
fn check(app: &mut App, m: &Magic) {
    crate::supports::built(app);
    let outside = crate::edit::outside_now(app);
    if !m.stopped && outside.is_empty() {
        app.screen = crate::app::Screen::Preview;
        app.prepared_note = app
            .message
            .clone()
            .map(|(text, warn)| (app.version, text, warn));
    } else if let Some((text, warn)) = &mut app.message
        && let Some(why) = outside.refusal()
    {
        text.push_str(". ");
        text.push_str(&why);
        *warn = true;
    }
}
