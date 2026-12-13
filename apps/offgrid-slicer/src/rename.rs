//! Renaming models, plates and support tags where their names are shown
//! (a model's at the top of the Prepare panel's Object section):
//! double-click the name, right-click it (or its Rename button) and choose
//! Rename, or press F2 for the selected model. A field takes the place of the name; Enter (or
//! clicking away) keeps the new name and Escape leaves the old one.

use eframe::egui;

use crate::app::App;
use crate::i18n::tr;
use crate::ui_kit::TextField;

/// What is being renamed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    Model(u64),
    /// A plate, by its place in the project.
    Plate(usize),
    /// A support tag, by its name.
    Tag(String),
}

/// A name being typed.
pub struct Renaming {
    pub target: Target,
    pub text: String,
    /// The field still has to take the keyboard.
    focus: bool,
    /// Its field was drawn since the last frame ended (or it just started).
    shown: bool,
}

/// Whether the rename of `target` has just started and its field is yet
/// to take the keyboard (so a list can bring it into view).
pub fn starting(app: &App, target: &Target) -> bool {
    app.renaming
        .as_ref()
        .is_some_and(|r| r.target == *target && r.focus)
}

/// The name `target` has now (a plate's is empty when it has none).
pub fn name(app: &App, target: &Target) -> Option<String> {
    match *target {
        Target::Model(id) => app.scene.object(id).map(|o| o.name.clone()),
        Target::Tag(ref t) => crate::support_tags::all_tags(&app.scene.supports)
            .contains_key(t)
            .then(|| t.clone()),
        Target::Plate(i) if i == app.plates.current => {
            Some(app.scene.name.clone().unwrap_or_default())
        }
        Target::Plate(i) => app
            .plates
            .slots
            .get(i)?
            .as_ref()
            .map(|p| p.scene.name.clone().unwrap_or_default()),
    }
}

/// Start typing a new name for `target`.
pub fn start(app: &mut App, target: Target) {
    let Some(text) = name(app, &target) else {
        return;
    };
    // A model's name is typed where the Prepare panel shows it, with
    // the model selected.
    if let Target::Model(id) = target {
        app.hide_panels = false;
        app.screen = crate::app::Screen::Prepare;
        if app.selected != Some(id) {
            app.selected = Some(id);
            app.extra_selected.clear();
        }
    }
    app.renaming = Some(Renaming {
        target,
        text,
        focus: true,
        shown: true,
    });
}

/// After the frame: a name whose field is no longer shown (its model was
/// deselected, or another step opened) is kept, as clicking away keeps
/// it; Escape leaves the old one.
pub fn end_frame(app: &mut App, ctx: &egui::Context) {
    let Some(r) = app.renaming.as_mut() else {
        return;
    };
    if std::mem::take(&mut r.shown) {
        return;
    }
    let Some(r) = app.renaming.take() else {
        return;
    };
    if !ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        apply(app, &r.target, &r.text);
    }
}

/// Give `target` the name `text` as one undo step. A model needs a name;
/// an empty one leaves a plate without. Says whether anything changed.
pub fn apply(app: &mut App, target: &Target, text: &str) -> bool {
    let text = text.trim();
    if name(app, target).as_deref() == Some(text) {
        return false;
    }
    match *target {
        Target::Tag(ref old) => {
            if text.is_empty() || name(app, target).is_none() {
                return false;
            }
            app.checkpoint();
            crate::support_tags::rename_tag(&mut app.scene.supports, old, text);
            let hidden = &mut app.supports.edit.hidden_tags;
            if hidden.remove(old) {
                hidden.insert(text.to_string());
            }
        }
        Target::Model(id) => {
            if text.is_empty() || app.scene.object(id).is_none() {
                return false;
            }
            app.checkpoint();
            if let Some(o) = app.scene.object_mut(id) {
                o.name = text.to_string();
            }
        }
        Target::Plate(i) => {
            let live = i == app.plates.current;
            if !live && !matches!(app.plates.slots.get(i), Some(Some(_))) {
                return false;
            }
            app.checkpoint();
            let value = (!text.is_empty()).then(|| text.to_string());
            match app.plates.slots.get_mut(i) {
                Some(Some(p)) if !live => p.scene.name = value,
                _ => app.scene.name = value,
            }
        }
    }
    app.changed();
    true
}

/// When `target` is being renamed, its name field in place of the name;
/// says whether it drew one.
pub fn field(ui: &mut egui::Ui, app: &mut App, target: &Target, width: f32) -> bool {
    let Some(r) = app.renaming.as_mut().filter(|r| r.target == *target) else {
        return false;
    };
    r.shown = true;
    let response = TextField::new(&mut r.text)
        .width(width)
        .show(ui)
        .accessible_name(tr("New name"));
    if std::mem::take(&mut r.focus) {
        response.request_focus();
    }
    if response.lost_focus() {
        let escape = ui.input(|i| i.key_pressed(egui::Key::Escape));
        let text = std::mem::take(&mut r.text);
        app.renaming = None;
        if !escape {
            apply(app, target, &text);
        }
    }
    true
}
