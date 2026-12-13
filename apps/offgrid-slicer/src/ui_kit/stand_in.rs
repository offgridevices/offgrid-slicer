//! Controls standing in for a selection there is not: greyed out, their
//! numbers blank, so a panel keeps the same controls either way.

use eframe::egui;

/// What a number shows while its controls stand in for a selection.
pub const BLANK: &str = "—";

thread_local! {
    static STAND_IN: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Whether the controls being drawn stand in for a selection there is
/// not ([`stand_in`]): their numbers show [`BLANK`].
pub fn standing_in() -> bool {
    STAND_IN.with(std::cell::Cell::get)
}

/// Draw `add` greyed out, every number in it [`BLANK`]: the controls a
/// selection would have, where nothing is selected, so the panel keeps the
/// same sections, order and controls either way. `add` is given a model to
/// lay its controls out by; nothing in it can be used.
pub fn stand_in<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    ui.add_enabled_ui(false, |ui| {
        let was = STAND_IN.with(|s| s.replace(true));
        let r = add(ui);
        STAND_IN.with(|s| s.set(was));
        r
    })
    .inner
}
