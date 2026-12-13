//! The one button: every button in the app is drawn here, so its looks,
//! sizes and states change in one place.
//!
//! ```ignore
//! Button::new("Duplicate").icon(Icon::Duplicate).enabled(n > 0).show(ui)
//! ```
//!
//! [`Button::new`] takes the English words and translates them, so the
//! settings search can find the button by them ([`Button::searched`]);
//! [`Button::words`] takes words already put together (a count, a
//! person's own preset name). The words are the button's accessible name.

use eframe::egui::{self, Color32, Stroke, WidgetText};

use super::tokens::color::{self, action_look, attention_look};
use super::tokens::motion::fade;
use super::tokens::size::MAIN_H;
use crate::i18n::tr;
use crate::icons::{self, Icon};

/// How a button looks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Look {
    /// The quiet fill on a faint line: most buttons.
    #[default]
    Quiet,
    /// The quiet fill with no line, for a button among a row's choices
    /// (the plates bar's "+"), in their shape.
    Plain,
    /// Black Box (Hangar White at night): a panel's or a sheet's main
    /// button.
    Primary,
    /// The screen's one orange button, for the step that starts something
    /// in the real world (sending a print) or the way in on an empty
    /// screen. At most one per screen, never beside a pressable
    /// [`Look::Primary`]. While it cannot be pressed it looks like a
    /// disabled [`Look::Primary`]: nothing orange that cannot be pressed.
    Attention,
    /// Words alone, in the muted ink (Skip, Back).
    Ghost,
    /// A row of a list that can be picked (a printer, an undo step): no
    /// frame until the pointer is on it, lit while it is the
    /// [`selected`](Button::selected) one.
    Item,
}

/// How much room a button takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Shape {
    /// As wide as its words, a row tall.
    Row,
    /// As wide as its words, as tall as a main button (a sheet's foot).
    Tall,
    /// As wide as the panel and a main button tall, its icon and words in
    /// the middle.
    Wide,
    /// A main button's height, square: an icon alone.
    Square,
}

/// A button, drawn by [`Button::show`].
#[must_use = "a Button draws nothing until `show`"]
pub struct Button<'a> {
    /// The English words, when the button was made from them.
    english: Option<&'a str>,
    words: WidgetText,
    icon: Option<Icon>,
    look: Look,
    shape: Shape,
    enabled: bool,
    searched: bool,
    selected: bool,
    min_width: f32,
    /// A picture in place of words (a library card's thumbnail).
    picture: Option<egui::Image<'a>>,
}

impl<'a> Button<'a> {
    /// A button saying `english`, translated.
    pub fn new(english: &'a str) -> Self {
        Self {
            english: Some(english),
            ..Self::words(tr(english))
        }
    }

    /// A button saying `words` as they are: already translated and put
    /// together.
    pub fn words(words: impl Into<WidgetText>) -> Self {
        Self {
            english: None,
            words: words.into(),
            icon: None,
            look: Look::Quiet,
            shape: Shape::Row,
            enabled: true,
            searched: false,
            selected: false,
            min_width: 0.0,
            picture: None,
        }
    }

    /// A button that is `picture` on the panel's fill (a library card's
    /// thumbnail); give it an accessible name.
    pub fn picture(picture: egui::Image<'a>) -> Self {
        Self {
            picture: Some(picture),
            ..Self::words("")
        }
    }

    /// A button that is `icon` alone; give it an accessible name and a
    /// tooltip.
    pub fn icon_only(icon: Icon) -> Self {
        Self::words("").icon(icon)
    }

    /// `icon` before the words.
    pub fn icon(mut self, icon: Icon) -> Self {
        self.icon = Some(icon);
        self
    }

    /// Drawn in `look`.
    pub fn look(mut self, look: Look) -> Self {
        self.look = look;
        self
    }

    /// [`Look::Primary`].
    pub fn primary(self) -> Self {
        self.look(Look::Primary)
    }

    /// [`Look::Attention`].
    pub fn attention(self) -> Self {
        self.look(Look::Attention)
    }

    /// Greyed out and never clicked unless `enabled`.
    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    /// As wide as the panel and a main button tall: a panel's main
    /// button.
    pub fn wide(mut self) -> Self {
        self.shape = Shape::Wide;
        self
    }

    /// A main button tall but as wide as its words: a sheet's buttons.
    pub fn tall(mut self) -> Self {
        self.shape = Shape::Tall;
        self
    }

    /// A main button's height, square: for an icon alone.
    pub fn square(mut self) -> Self {
        self.shape = Shape::Square;
        self
    }

    /// At least `width` wide, so buttons in a column line up.
    pub fn min_width(mut self, width: f32) -> Self {
        self.min_width = width;
        self
    }

    /// Lit as the one that is on (a shortcut being recorded).
    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    /// One of the settings search's rows: shown only when a search finds
    /// its words, the matched letters marked. Only a button made with
    /// [`Button::new`] can be (the search reads the English); one made
    /// with [`Button::words`] draws as it is.
    pub fn searched(mut self) -> Self {
        self.searched = true;
        self
    }

    /// Draws the button where the layout puts it.
    pub fn show(self, ui: &mut egui::Ui) -> egui::Response {
        self.show_in(ui, None)
    }

    /// Draws the button at `rect` (inside another control: a search box's
    /// clear button).
    pub fn show_at(self, ui: &mut egui::Ui, rect: egui::Rect) -> egui::Response {
        self.show_in(ui, Some(rect))
    }

    fn show_in(mut self, ui: &mut egui::Ui, at: Option<egui::Rect>) -> egui::Response {
        let words = std::mem::replace(&mut self.words, WidgetText::from(""));
        match self.english.filter(|_| self.searched) {
            Some(english) => crate::settings_search::widget(ui, english, |ui, hit| {
                let words = hit.text(ui, tr(english), ui.visuals().text_color());
                let r = self.draw(ui, words, at);
                hit.control(r.id);
                r
            }),
            None => self.draw(ui, words, at),
        }
    }

    fn draw(
        &mut self,
        ui: &mut egui::Ui,
        words: WidgetText,
        at: Option<egui::Rect>,
    ) -> egui::Response {
        // Its words stay on one line: in the right panel, the panel is as
        // wide as that needs.
        if !words.is_empty() {
            crate::layout::keep_one_line(ui, &words, self.icon.is_some());
        }
        let words = match self.look {
            Look::Ghost => words.color(color::muted()),
            _ => words,
        };
        let mut button = match (self.picture.take(), self.icon) {
            (Some(picture), _) => egui::Button::image(picture).fill(color::panel()),
            (None, Some(icon)) if words.is_empty() => egui::Button::new(icons::atom(icon)),
            (None, Some(icon)) => egui::Button::new((icons::atom(icon), words)),
            (None, None) => egui::Button::new(words),
        };
        match self.look {
            Look::Ghost => button = button.frame(false),
            Look::Item => button = button.frame(true).frame_when_inactive(self.selected),
            _ => {}
        }
        if self.selected {
            button = button.selected(true);
        }
        match self.shape {
            Shape::Row | Shape::Square if self.min_width > 0.0 => {
                button = button.min_size(egui::vec2(self.min_width, 0.0));
            }
            Shape::Row | Shape::Square => {}
            Shape::Tall => button = button.min_size(egui::vec2(self.min_width, MAIN_H)),
            Shape::Wide => button = button.min_size(egui::vec2(ui.available_width(), MAIN_H)),
        }
        let (enabled, shape) = (self.enabled, self.shape);
        let wide = shape == Shape::Wide;
        let add = move |ui: &mut egui::Ui| match (at, shape) {
            (Some(rect), _) if enabled => ui.put(rect, button),
            (Some(rect), _) => ui.add_enabled_ui(false, |ui| ui.put(rect, button)).inner,
            (None, Shape::Wide) => {
                ui.with_layout(egui::Layout::top_down(egui::Align::Center), |ui| {
                    ui.add_enabled(enabled, button)
                })
                .inner
            }
            (None, Shape::Square) if enabled => ui.add_sized([MAIN_H, MAIN_H], button),
            (None, Shape::Square) => {
                ui.add_enabled_ui(false, |ui| ui.add_sized([MAIN_H, MAIN_H], button))
                    .inner
            }
            (None, _) => ui.add_enabled(enabled, button),
        };
        let (fills, ink) = match self.look {
            Look::Quiet | Look::Ghost | Look::Item => return add(ui),
            Look::Plain => (
                [
                    color::button(),
                    color::button_hover(),
                    color::button_pressed(),
                ],
                color::text(),
            ),
            Look::Attention if enabled => attention_look(),
            Look::Primary | Look::Attention => action_look(),
        };
        filled(ui, fills, ink, |ui| {
            // A wide button's icon takes the words' ink, not its tint (see
            // `icons::atom`).
            if wide {
                ui.visuals_mut().override_text_color = Some(ink);
            }
            add(ui)
        })
    }
}

/// A button painted in `fills` (rest, under the pointer, pressed) with
/// `ink` words and no outline: `add` adds it. The row of choices
/// ([`toggle`](super::segmented::toggle)) paints its choices with it too.
pub(crate) fn filled(
    ui: &mut egui::Ui,
    fills: [Color32; 3],
    ink: Color32,
    add: impl FnOnce(&mut egui::Ui) -> egui::Response,
) -> egui::Response {
    // Added in `ui` itself, not in a scope: a scope asks for all the room
    // left, so a row that wraps (a row of choices) could not move the
    // button to its next line, and the button would run past the panel's
    // edge and widen it. The look is put back after.
    let saved = ui.visuals().clone();
    // The hover fill fades in and out: from whether the pointer was over
    // the button last frame.
    let hover_id = ui.next_auto_id().with("hover");
    let was = ui.data(|d| d.get_temp::<bool>(hover_id)).unwrap_or(false);
    let t = fade(ui.ctx(), hover_id, was);
    let resting = fills[0].lerp_to_gamma(fills[1], t);
    let w = &mut ui.visuals_mut().widgets;
    for (wv, fill) in [
        (&mut w.inactive, resting),
        (&mut w.hovered, resting),
        (&mut w.active, fills[2]),
    ] {
        wv.weak_bg_fill = fill;
        wv.bg_stroke = Stroke::NONE;
        wv.fg_stroke = Stroke::new(1.0, ink);
    }
    let r = add(ui);
    *ui.visuals_mut() = saved;
    let now = r.hovered() && r.enabled();
    ui.data_mut(|d| d.insert_temp(hover_id, now));
    r
}

/// egui's look for buttons, with their words in the buttons' type
/// (weight 600; egui 0.38 draws them in the body's) and a combo box's
/// chosen value in the values' weight (500). egui's widget themes are
/// behind eframe's `experimental` feature.
pub struct ButtonType;

impl egui::theme::StyleProvider<egui::widget_style::ButtonStyle> for ButtonType {
    fn style(
        &mut self,
        args: &egui::widget_style::StyleArgs<'_>,
    ) -> egui::widget_style::ButtonStyle {
        let mut look: egui::widget_style::ButtonStyle = egui::theme::DefaultStyle.style(args);
        let font = if args.has_class(&egui::ComboBox::CLASS) {
            let body = egui::TextStyle::Body.resolve(args.style);
            egui::FontId::new(body.size, super::tokens::text::value_family())
        } else {
            egui::TextStyle::Button.resolve(args.style)
        };
        let words = &mut look.atom_layout.text_style;
        *words = egui::widget_style::TextVisuals::new(args.style, font, words.color);
        look
    }
}
