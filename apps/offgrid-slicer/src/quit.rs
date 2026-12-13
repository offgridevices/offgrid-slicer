//! Closing the window with plate changes not saved in a project asks first:
//! save them, leave them, or keep working.

use crate::i18n::tr;

use eframe::egui;

use crate::app::App;
use crate::ui_kit::Button;

#[derive(Default)]
pub struct Quit {
    /// The question is on screen.
    asking: bool,
    /// Save was chosen: close once the project is saved.
    after_save: bool,
    /// The person chose to close: let the window go.
    confirmed: bool,
}

/// The plate has changes a project file does not hold yet. An empty,
/// unnamed plate has nothing to lose.
pub fn unsaved(app: &App) -> bool {
    unsaved_parts(
        app.version,
        app.saved_version,
        app.scene.objects.is_empty(),
        app.project_path.is_some(),
        app.plates.count(),
    )
}

/// [`unsaved`] from a project's parts, for tabs not open.
pub fn unsaved_parts(
    version: u64,
    saved_version: Option<u64>,
    empty: bool,
    saved_somewhere: bool,
    plates: usize,
) -> bool {
    saved_version != Some(version) && (!empty || saved_somewhere || plates > 1)
}

/// Each frame: hold a close while there are unsaved changes, and ask.
/// While a print over USB runs the window stays open: the app drives it.
pub fn frame(app: &mut App, ctx: &egui::Context) {
    if crate::usb_print::printing(app)
        && (ctx.input(|i| i.viewport().close_requested()) || rs_open_files::quit_asked())
    {
        ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        app.message = Some((
            tr("A print over USB is running: stop it, or wait until it has finished, before closing.")
                .to_string(),
            true,
        ));
        return;
    }
    if app.usb_control.light_on
        && (ctx.input(|i| i.viewport().close_requested()) || rs_open_files::quit_asked())
    {
        ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        app.message = Some((
            tr("The USB printer's light is on: turn it off, or disconnect the printer, before closing.")
                .to_string(),
            true,
        ));
        return;
    }
    if ctx.input(|i| i.viewport().close_requested()) && !app.quit.confirmed && any_unsaved(app) {
        ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        ask(app);
    }
    // Quitting from the app menu, the Dock or AppleScript closes the
    // window the same way.
    if rs_open_files::quit_asked() {
        if any_unsaved(app) && !app.quit.confirmed {
            ask(app);
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        } else {
            close(app, ctx);
        }
    }
    if app.quit.after_save && !crate::file_window::is_open() {
        app.quit.after_save = false;
        if any_unsaved(app) {
            // The save was cancelled or failed (its message says why), or
            // another tab has changes too.
            ask(app);
        } else {
            close(app, ctx);
        }
    }
    if !app.quit.asking {
        return;
    }
    let mut choice = None;
    egui::Window::new(tr("Save changes before closing?"))
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        .show(ctx, |ui| {
            let others = (0..app.tabs.count())
                .filter(|&i| i != app.tabs.current && crate::tabs::unsaved(app, i))
                .count();
            if app.tabs.count() == 1 {
                ui.label(tr("The plate has changes that are not saved in a project."));
            } else {
                ui.label(crate::i18n::trf(
                    "{} has changes that are not saved in a project.",
                    &[&crate::tabs::name(app, app.tabs.current)],
                ));
            }
            if others > 0 {
                ui.label(crate::i18n::trf(
                    "{} other tab(s) have unsaved changes too: Don't save leaves them all.",
                    &[&others],
                ));
            }
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if Button::new("Save project…").show(ui).clicked() {
                    choice = Some(Choice::Save);
                }
                if Button::new("Don't save").show(ui).clicked() {
                    choice = Some(Choice::Leave);
                }
                if Button::new("Cancel").show(ui).clicked() {
                    choice = Some(Choice::Stay);
                }
            });
        });
    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        choice = Some(Choice::Stay);
    }
    match choice {
        Some(Choice::Save) => {
            app.quit.asking = false;
            app.quit.after_save = true;
            app.save_project(false);
        }
        Some(Choice::Leave) => close(app, ctx),
        Some(Choice::Stay) => {
            app.quit.asking = false;
            crate::updates::update_put_off(app);
        }
        None => {}
    }
}

/// Any tab has changes a project file does not hold yet.
pub fn any_unsaved(app: &App) -> bool {
    (0..app.tabs.count()).any(|i| crate::tabs::unsaved(app, i))
}

/// Ask about the open tab, or the first tab with unsaved changes when the
/// open one has none.
fn ask(app: &mut App) {
    if !unsaved(app)
        && let Some(i) = (0..app.tabs.count()).find(|&i| crate::tabs::unsaved(app, i))
    {
        crate::tabs::switch(app, i);
    }
    app.quit.asking = true;
}

enum Choice {
    Save,
    Leave,
    Stay,
}

fn close(app: &mut App, ctx: &egui::Context) {
    app.quit.asking = false;
    app.quit.confirmed = true;
    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
}
