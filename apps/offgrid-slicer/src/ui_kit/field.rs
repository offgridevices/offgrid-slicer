//! Text boxes: [`TextField`] for words typed in, [`SearchField`] for a
//! search (a magnifier inside, a × to clear it). Number boxes are
//! [`NumberField`](super::NumberField).

use eframe::egui::{self, Id, Margin, Response, TextEdit, Ui, Vec2};

use crate::i18n::tr;
use crate::icons::{self, Icon};

use super::tokens::{color, size};
use super::{Button, Look};

/// A box to type words in: one line, or several with [`TextField::lines`].
#[must_use = "a field draws only when shown"]
pub struct TextField<'a> {
    edit: TextEdit<'a>,
    size: Option<Vec2>,
}

impl<'a> TextField<'a> {
    /// A one-line box for `text`.
    pub fn new(text: &'a mut String) -> Self {
        Self {
            edit: TextEdit::singleline(text),
            size: None,
        }
    }

    /// A box `rows` lines tall for `text`, which wraps and takes Enter as a
    /// new line.
    pub fn lines(text: &'a mut String, rows: usize) -> Self {
        Self {
            edit: TextEdit::multiline(text).desired_rows(rows),
            size: None,
        }
    }

    /// Words shown in the empty box, translated.
    pub fn hint(mut self, english: &str) -> Self {
        self.edit = self.edit.hint_text(tr(english));
        self
    }

    /// Dots instead of the letters typed.
    pub fn password(mut self) -> Self {
        self.edit = self.edit.password(true);
        self
    }

    /// The box's width (the box keeps its own height).
    pub fn width(mut self, width: f32) -> Self {
        self.edit = self.edit.desired_width(width);
        self
    }

    /// As wide as there is room for.
    pub fn fill(self) -> Self {
        self.width(f32::INFINITY)
    }

    /// Exactly this size, the words centred up and down in it.
    pub fn size(mut self, size: impl Into<Vec2>) -> Self {
        self.size = Some(size.into());
        self
    }

    /// Tab types a tab, not move to the next control (a G-code box).
    pub fn lock_focus(mut self) -> Self {
        self.edit = self.edit.lock_focus(true);
        self
    }

    pub fn show(self, ui: &mut Ui) -> Response {
        match self.size {
            Some(s) => ui.add_sized(s, self.edit),
            None => ui.add(self.edit),
        }
    }
}

/// A search box: the magnifier inside at the left, the hint (also its name
/// for agents and screen readers) until something is typed, then a × that
/// clears it and keeps the keyboard in the box.
#[must_use = "a field draws only when shown"]
pub struct SearchField<'a> {
    text: &'a mut String,
    english: &'a str,
    id: Option<Id>,
    width: Option<f32>,
    clear_help: &'a str,
    owns_keys: bool,
}

/// What a [`SearchField`] did.
pub struct Searched {
    /// The box itself (`changed` also when the × cleared it).
    pub response: Response,
    /// The × was clicked: the text is now empty.
    pub cleared: bool,
}

impl<'a> SearchField<'a> {
    /// A search box for `text`, its hint and name `english`, translated.
    pub fn new(text: &'a mut String, english: &'a str) -> Self {
        Self {
            text,
            english,
            id: None,
            width: None,
            clear_help: "Clear search",
            owns_keys: false,
        }
    }

    /// The id other code focuses or reads the box by.
    pub fn id(mut self, id: Id) -> Self {
        self.id = Some(id);
        self
    }

    /// The box's width; as wide as there is room for when not given.
    pub fn width(mut self, width: f32) -> Self {
        self.width = Some(width);
        self
    }

    /// The ×'s tooltip, translated (to name its key, say).
    pub fn clear_help(mut self, english: &'a str) -> Self {
        self.clear_help = english;
        self
    }

    /// Up, Down and Esc stay in the box for the caller to answer (to step
    /// through what was found), rather than move or drop the keyboard.
    pub fn owns_keys(mut self) -> Self {
        self.owns_keys = true;
        self
    }

    pub fn show(self, ui: &mut Ui) -> Searched {
        let Self {
            text,
            english,
            id,
            width,
            clear_help,
            owns_keys,
        } = self;
        let clear_w = size::ROW_H;
        let w = width.unwrap_or_else(|| ui.available_width());
        let had_text = !text.is_empty();
        let mut edit = TextEdit::singleline(&mut *text)
            .hint_text(tr(english))
            .desired_width(w - clear_w)
            .margin(Margin {
                // Room for the magnifier.
                left: 6 + icons::ATOM_SIZE as i8 + 4,
                right: clear_w as i8,
                top: 4,
                bottom: 4,
            });
        if let Some(id) = id {
            edit = edit.id(id);
        }
        if owns_keys {
            edit = edit.event_filter(egui::EventFilter {
                tab: false,
                horizontal_arrows: true,
                vertical_arrows: true,
                escape: true,
            });
        }
        let mut response = ui.add_sized([w, size::ROW_H], edit);
        let glass = egui::Rect::from_center_size(
            egui::pos2(
                response.rect.left() + 6.0 + icons::ATOM_SIZE / 2.0,
                response.rect.center().y,
            ),
            Vec2::splat(icons::ATOM_SIZE),
        );
        icons::paint(ui.painter(), glass, Icon::Search, color::muted());
        // Its name for agents and screen readers: it has no label beside it,
        // only the hint inside.
        ui.ctx()
            .accesskit_node_builder(response.id, |n| n.set_label(tr(english)));
        let mut cleared = false;
        if had_text {
            let rect = egui::Rect::from_min_size(
                egui::pos2(response.rect.right() - clear_w, response.rect.top()),
                egui::vec2(clear_w, response.rect.height()),
            );
            let b = Button::words("×")
                .look(Look::Ghost)
                .show_at(ui, rect)
                .on_hover_text(tr(clear_help));
            b.widget_info(|| {
                egui::WidgetInfo::labeled(egui::Role::Button, true, tr("Clear search"))
            });
            if b.clicked() {
                text.clear();
                cleared = true;
            }
        }
        if cleared {
            response.mark_changed();
            response.request_focus();
        }
        Searched { response, cleared }
    }
}

/// Put a text box's cursor after its words, so the next key typed goes on
/// them.
pub fn cursor_at_end(ctx: &egui::Context, id: Id, text: &str) {
    let mut state = TextEdit::load_state(ctx, id).unwrap_or_default();
    let end = egui::text::CCursor::new(text.chars().count());
    state
        .cursor
        .set_char_range(Some(egui::text::CCursorRange::one(end)));
    state.store(ctx, id);
}

/// Select all of a text box's words, so the next key typed replaces them.
pub fn select_all(ctx: &egui::Context, id: Id, text: &str) {
    if let Some(mut state) = TextEdit::load_state(ctx, id) {
        state
            .cursor
            .set_char_range(Some(egui::text::CCursorRange::two(
                egui::text::CCursor::new(0),
                egui::text::CCursor::new(text.chars().count()),
            )));
        state.store(ctx, id);
    }
}
