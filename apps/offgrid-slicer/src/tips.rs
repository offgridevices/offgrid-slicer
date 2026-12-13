//! Short tips on the Start panel, one per launch. They can be stepped through, hidden, and
//! brought back from the Help menu.

use crate::i18n::tr;
use eframe::egui;

use crate::app::App;
use crate::theme;
use crate::ui_kit::{Button, Text};

/// Each one names a real shortcut or menu item of this app.
pub const TIPS: &[&str] = &[
    "Option+Shift+S adds supports to every model on the plate.",
    "Option+Shift+O turns the selected model to the best printing angle.",
    "Cmd+1, Cmd+2 and Cmd+3 make the selected supports light, medium or heavy.",
    "Press A to arrange every model on the plate.",
    "Ctrl+Cmd+S hides the side panels for a bigger view; press it again to bring them back.",
    "Option+H brings the camera back to the starting view.",
    "Cmd+Option+1 to 4 saves a camera view; Option+1 to 4 goes back to it.",
    "After slicing, Cmd+L jumps to a layer by its number.",
    "Settings › Back up settings… keeps your profiles and presets in one file.",
    "Settings › Users… gives each person on this Mac their own settings.",
    "Cmd+N starts a new project; Cmd+Z brings the old one back.",
    "View › Shadows and Ambient occlusion make shapes easier to read.",
];

/// The tip to show now.
pub fn current(app: &App) -> &'static str {
    tr(TIPS[app.settings.prefs.next_tip % TIPS.len()])
}

/// At launch: move on to the next tip, so each launch shows a new one.
pub fn at_launch(app: &mut App) {
    step(app);
}

fn step(app: &mut App) {
    let p = &mut app.settings.prefs;
    p.next_tip = (p.next_tip + 1) % TIPS.len();
    app.settings.mark_prefs();
}

/// The tip card, if tips are on.
pub fn card(app: &mut App, ui: &mut egui::Ui) {
    if !app.settings.prefs.show_tips {
        return;
    }
    ui.add_space(6.0);
    let mut next = false;
    let mut hide = false;
    theme::card(ui, |ui| {
        ui.label(Text::eyebrow("Tip"));
        ui.label(current(app));
        ui.horizontal(|ui| {
            next = Button::new("Next tip").show(ui).clicked();
            hide = Button::new("Hide tips")
                .show(ui)
                .on_hover_text(tr("Help › Show tips brings them back"))
                .clicked();
        });
    });
    if next {
        step(app);
    }
    if hide {
        app.settings.prefs.show_tips = false;
        app.settings.mark_prefs();
    }
}

/// "Show tips" in the Help menu.
pub fn menu_item(app: &mut App, ui: &mut egui::Ui) {
    if crate::menus::check(ui, &mut app.settings.prefs.show_tips, "Show tips").changed() {
        app.settings.mark_prefs();
    }
}
