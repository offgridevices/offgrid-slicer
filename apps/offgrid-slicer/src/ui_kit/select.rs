//! Lists that open: [`Select`], a drop-down that shows its choice, and
//! [`MoreMenu`], the "More…" button that holds a panel's rarer actions.
//! Their rows are `crate::menus::option` and kit buttons.

use eframe::egui::{self, WidgetText};

use crate::i18n::tr;
use crate::icons::{self, Icon};

/// A drop-down: shows the chosen value; a click opens the choices.
#[must_use = "a Select draws nothing until `show`"]
pub struct Select<'a> {
    combo: egui::ComboBox<'a>,
}

impl<'a> Select<'a> {
    /// A drop-down known by `id_salt` (unique among its neighbours).
    pub fn new(id_salt: impl egui::AsIdSalt) -> Self {
        Self {
            combo: egui::ComboBox::from_id_salt(id_salt),
        }
    }

    /// The chosen value's words, shown on the closed drop-down.
    pub fn selected_text(mut self, text: impl Into<WidgetText>) -> Self {
        self.combo = self.combo.selected_text(text);
        self
    }

    /// The closed drop-down's width.
    pub fn width(mut self, width: f32) -> Self {
        self.combo = self.combo.width(width);
        self
    }

    /// The open list's greatest height (it scrolls past it).
    pub fn height(mut self, height: f32) -> Self {
        self.combo = self.combo.height(height);
        self
    }

    /// Long words on the closed drop-down end in "…" instead of
    /// widening it.
    pub fn truncate(mut self) -> Self {
        self.combo = self.combo.truncate();
        self
    }

    /// Draws it; `choices` draws the open list's rows.
    pub fn show<R>(
        self,
        ui: &mut egui::Ui,
        choices: impl FnOnce(&mut egui::Ui) -> R,
    ) -> egui::InnerResponse<Option<R>> {
        let r = self.combo.show_ui(ui, choices);
        super::audit::setting(&r.response, "drop-down list");
        r
    }
}

/// The button that opens a panel's rarer actions, its icon before its
/// words.
#[must_use = "a MoreMenu draws nothing until `show`"]
pub struct MoreMenu<'a> {
    english: &'a str,
}

impl<'a> MoreMenu<'a> {
    /// A menu button saying `english` ("More…"), translated.
    pub fn new(english: &'a str) -> Self {
        Self { english }
    }

    /// Draws the button; `items` draws the open menu.
    pub fn show<R>(
        self,
        ui: &mut egui::Ui,
        items: impl FnOnce(&mut egui::Ui) -> R,
    ) -> egui::InnerResponse<Option<R>> {
        ui.menu_button((icons::atom(Icon::MoreTools), tr(self.english)), items)
    }
}
