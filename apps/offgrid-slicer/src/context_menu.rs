//! Right-click menus in the 3-D view: on a model, a drain hole, a support,
//! or empty space. A right-click that drags still pans the view. Every
//! entry is an action the panels and shortcuts also have, gathered where
//! the pointer is.

use crate::i18n::tr;
use eframe::egui;

use crate::app::{App, Screen, Tool};
use crate::support_tools::Reshape;

/// What was right-clicked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    Model(u64),
    Hole(u64),
    /// Index into the scene's supports.
    Support(usize),
    Empty,
}

/// A right-click on `target`: select it (keeping a selection it is in),
/// and remember it for the menu.
pub fn right_clicked(app: &mut App, target: Target) {
    match target {
        Target::Model(id) if !app.is_selected(id) => app.click_select(id, false),
        Target::Support(i) => {
            let picked = app.scene.supports.get(i).map(|s| s.id.clone());
            if picked.is_none_or(|id| !app.supports.edit.selected.contains(&id)) {
                crate::support_tools::click(app, Some(i), false);
            }
        }
        _ => {}
    }
    app.context_target = Some(target);
}

/// The menu for the remembered target.
pub fn menu(app: &mut App, ui: &mut egui::Ui) {
    let Some(target) = app.context_target else {
        ui.close();
        return;
    };
    let ctx = ui.ctx().clone();
    // The shortcuts shown beside the rows that have one.
    let keys = &app.settings.prefs.shortcuts;
    let key_of = |a| crate::keymap::key_text(keys, a);
    use crate::keymap::Action as A;
    let shortcut: std::collections::HashMap<&str, String> = [
        ("Duplicate", key_of(A::Duplicate)),
        ("Hide", key_of(A::Hide)),
        ("Select all", key_of(A::SelectAll)),
        ("Arrange all", key_of(A::Arrange)),
        ("Delete", "Delete".to_owned()),
        ("Delete support", "Delete".to_owned()),
        ("Delete drain hole", "Delete".to_owned()),
        ("Paste", "Cmd+V".to_owned()),
        ("Home view", "Option+H".to_owned()),
        ("Turn around", "7".to_owned()),
        ("Orthographic", "0".to_owned()),
        ("Perspective", "0".to_owned()),
        ("Upside down", "9".to_owned()),
        ("Right side up", "9".to_owned()),
    ]
    .into_iter()
    .collect();
    let item = |ui: &mut egui::Ui, text: &str| {
        let key = shortcut.get(text).cloned().unwrap_or_default();
        let clicked = crate::menus::Item::new(tr(text))
            .key(key)
            .show(ui)
            .clicked();
        if clicked {
            ui.close();
        }
        clicked
    };
    match target {
        Target::Model(id) => {
            let several = app.selection().len() > 1;
            if item(ui, "Auto-orient") {
                crate::panels::start_orient(app, &ctx, id);
            }
            if item(ui, "Auto-support") {
                let ids = app.selection();
                crate::supports::start_auto(app, &ctx, &ids);
            }
            if item(ui, "Lay flat on a face…") {
                app.tool = Tool::LayFlat;
            }
            if item(ui, "Reset model") {
                app.reset_models();
            }
            if item(ui, "Attach onto a model…") {
                crate::attach::start(app);
            }
            if app.watch.sources.contains_key(&id) && item(ui, "Reload from file") {
                app.message = Some(match crate::watch::reload(app, id) {
                    Ok(m) => (m, false),
                    Err(e) => (crate::i18n::trf("Could not reload: {}", &[&e]), true),
                });
            }
            crate::menus::separator(ui);
            let made_here = app.scene.object(id).is_some_and(|o| o.shape.is_some());
            if !several && made_here && item(ui, "Edit shape or text…") {
                crate::add_shape::start_edit(app, id);
            }
            if !several && item(ui, "Rename") {
                crate::rename::start(app, crate::rename::Target::Model(id));
            }
            if item(ui, "Duplicate") {
                app.duplicate_selected();
            }
            crate::menus::sub(ui, "Move to plate", |ui| crate::plates::move_menu(app, ui));
            if item(ui, "Cut out as a hole") {
                crate::model_ops::set_hole(app, true);
            }
            if several && item(ui, "Group") {
                crate::model_ops::group_selected(app);
            }
            if item(ui, "Hide") {
                app.toggle_hidden();
            }
            if item(ui, "Show only this") {
                app.show_only_selected();
            }
            if item(ui, "Delete") {
                app.delete_selected();
            }
        }
        Target::Hole(id) => {
            if item(ui, "Copy hole settings") {
                crate::copy_settings::copy_hole(app, id);
            }
            if app.copied.hole.is_some() {
                if item(ui, "Paste hole settings") {
                    crate::copy_settings::paste_hole(app, id, false);
                }
                if item(ui, "Paste to all this model's holes") {
                    crate::copy_settings::paste_hole(app, id, true);
                }
            }
            if !app.scene.attached.contains_key(&id) && item(ui, "Make a model again") {
                app.click_select(id, false);
                crate::model_ops::set_hole(app, false);
            }
            crate::menus::separator(ui);
            if item(ui, "Delete drain hole") {
                app.checkpoint();
                app.remove_with_children(id);
                app.changed();
            }
        }
        Target::Support(i) => {
            if item(ui, "Copy settings") {
                crate::copy_settings::copy_support(app, i);
            }
            if app.copied.support.is_some() && item(ui, "Paste settings") {
                crate::support_tools::reshape(app, Reshape::Paste);
            }
            crate::menus::separator(ui);
            for (text, how) in [
                (
                    "Make light",
                    Reshape::Restyle(Some(rs_supports::SupportPreset::Light)),
                ),
                (
                    "Make medium",
                    Reshape::Restyle(Some(rs_supports::SupportPreset::Medium)),
                ),
                (
                    "Make heavy",
                    Reshape::Restyle(Some(rs_supports::SupportPreset::Heavy)),
                ),
                ("Vertical", Reshape::Vertical),
                ("Pillar", Reshape::Pillar),
                ("Straight", Reshape::Straight),
                ("Recalculate", Reshape::Recalculate),
            ] {
                if item(ui, text) {
                    crate::support_tools::reshape(app, how);
                }
            }
            if item(ui, "Duplicate") {
                crate::support_tools::duplicate_selected(app);
            }
            let inside = app
                .supports
                .edit
                .selected
                .iter()
                .any(|id| app.supports.edit.inside.contains(id));
            if inside && item(ui, "Accept passing through the model") {
                crate::support_filters::accept_collision(app);
            }
            crate::menus::sub(ui, "Tags", |ui| tags(app, ui));
            crate::menus::separator(ui);
            if item(ui, "Delete support") {
                crate::support_tools::delete_selected(app);
            }
        }
        Target::Empty => {
            if item(ui, "Select all") {
                app.select_all();
            }
            if item(ui, "Paste") {
                app.paste();
            }
            if item(ui, "Arrange all") {
                crate::panels::arrange_plate(app);
            }
            if item(ui, "Show all") {
                app.show_all();
            }
            if item(ui, "Home view") {
                app.home_view();
            }
            if item(ui, "Turn around") {
                crate::view_tools::turn_around(app);
            }
            if let Some(vp) = &mut app.viewport {
                let to = if vp.camera.ortho {
                    "Perspective"
                } else {
                    "Orthographic"
                };
                if item(ui, to) {
                    vp.camera.ortho = !vp.camera.ortho;
                }
            }
            let to = if app.flip_view {
                "Right side up"
            } else {
                "Upside down"
            };
            if item(ui, to) {
                app.flip_view = !app.flip_view;
            }
            if app.screen == Screen::Prepare && item(ui, "Import…") {
                app.import_dialog();
            }
            if app.screen == Screen::Prepare && item(ui, "Add shape or text…") {
                crate::add_shape::start_add(app);
            }
        }
    }
}

/// A support's Tags submenu: the selected supports' tags to take off, every
/// tag to add them to, and a new one (the Tags section, as Cmd+T opens it).
fn tags(app: &mut App, ui: &mut egui::Ui) {
    use crate::support_tags::{all_tags, tag, tags_of, untag};
    let ids = app.supports.edit.selected.clone();
    let mut on: Vec<String> = app
        .scene
        .supports
        .iter()
        .filter(|s| ids.contains(&s.id))
        .flat_map(tags_of)
        .collect();
    on.sort();
    on.dedup();
    let all = all_tags(&app.scene.supports);
    let mut change: Option<(String, bool)> = None;
    for t in &on {
        let r = crate::menus::Item::new(crate::i18n::trf("Take off \"{}\"", &[t])).show(ui);
        if r.clicked() {
            change = Some((t.clone(), false));
        }
    }
    if !on.is_empty() {
        crate::menus::separator(ui);
    }
    for t in all.keys().filter(|t| !on.contains(t)) {
        if crate::menus::Item::new(crate::i18n::trf("Add to \"{}\"", &[t]))
            .show(ui)
            .clicked()
        {
            change = Some((t.clone(), true));
        }
    }
    let key = crate::keymap::key_text(&app.settings.prefs.shortcuts, crate::keymap::Action::Tag);
    if crate::menus::Item::new(tr("New tag…"))
        .key(key)
        .show(ui)
        .clicked()
    {
        app.screen = Screen::Prepare;
        app.supports.edit.focus_tag_name = true;
        ui.close();
    }
    if let Some((t, add)) = change {
        app.checkpoint();
        if add {
            tag(&mut app.scene.supports, &ids, &t);
        } else {
            untag(&mut app.scene.supports, &ids, &t);
        }
        app.changed();
        ui.close();
    }
}
