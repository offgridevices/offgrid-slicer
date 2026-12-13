//! On/off and one-of-a-few choices drawn as ticks and dots: [`Checkbox`]
//! for a real on/off setting, [`Radio`] for one of a short list.

use eframe::egui::{self, WidgetText};

use crate::i18n::tr;

/// A check box: a tick when on; a click turns it over.
#[must_use = "a Checkbox draws nothing until `show`"]
pub struct Checkbox<'a> {
    on: &'a mut bool,
    /// The English words, when the box was made from them.
    english: Option<&'a str>,
    words: WidgetText,
    enabled: bool,
    searched: bool,
}

impl<'a> Checkbox<'a> {
    /// A check box for `on`, saying `english`, translated.
    pub fn new(on: &'a mut bool, english: &'a str) -> Self {
        Self {
            english: Some(english),
            ..Self::words(on, tr(english))
        }
    }

    /// A check box for `on`, saying `words` as they are.
    pub fn words(on: &'a mut bool, words: impl Into<WidgetText>) -> Self {
        Self {
            on,
            english: None,
            words: words.into(),
            enabled: true,
            searched: false,
        }
    }

    /// Greyed out and never changed unless `enabled`.
    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    /// One of the settings search's rows (see
    /// [`Button::searched`](super::Button::searched)); only for a box made
    /// with [`Checkbox::new`].
    pub fn searched(mut self) -> Self {
        self.searched = true;
        self
    }

    /// Draws the box; the response is `changed` when a click turned it.
    pub fn show(self, ui: &mut egui::Ui) -> egui::Response {
        let Self {
            on,
            english,
            words,
            enabled,
            searched,
        } = self;
        let r = match english.filter(|_| searched) {
            Some(english) => crate::settings_search::widget(ui, english, |ui, hit| {
                let words = hit.text(ui, tr(english), ui.visuals().text_color());
                let r = ui.add_enabled(enabled, egui::Checkbox::new(on, words));
                hit.control(r.id);
                r
            }),
            None => ui.add_enabled(enabled, egui::Checkbox::new(on, words)),
        };
        super::audit::setting(&r, "check box");
        r
    }
}

/// A round choice, one of a short list; `on` when it is the chosen one.
#[must_use = "a Radio draws nothing until `show`"]
pub struct Radio {
    on: bool,
    words: WidgetText,
}

impl Radio {
    /// A choice saying `words` as they are.
    pub fn words(on: bool, words: impl Into<WidgetText>) -> Self {
        Self {
            on,
            words: words.into(),
        }
    }

    /// Draws the choice; whether it was clicked is the response's.
    pub fn show(self, ui: &mut egui::Ui) -> egui::Response {
        let r = ui.radio(self.on, self.words);
        super::audit::setting(&r, "round choice");
        r
    }
}
