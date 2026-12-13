//! The type scale: sizes in points and the families the words are set
//! in. The typeface behind the families is loaded by [`super::fonts`].

use eframe::egui;

/// The words' typeface ([`Typeface`](crate::theme::Typeface)) at the weight of buttons and
/// section headings (600).
pub fn semibold() -> egui::FontFamily {
    egui::FontFamily::Name("semibold".into())
}

/// The words' typeface at the weight of values and numbers (500); typed
/// text and the
/// rest of the words are 400.
pub fn value_family() -> egui::FontFamily {
    egui::FontFamily::Name("value".into())
}

/// The type of values and numbers, number fields included: weight 500 at
/// the body's size.
pub fn value_style() -> egui::TextStyle {
    egui::TextStyle::Name("value".into())
}

/// Archivo wide (width 125) and heavy (800): the app's name in the bar.
pub fn display_family() -> egui::FontFamily {
    egui::FontFamily::Name("display".into())
}

/// The font of a shortcut's key (11 points).
pub fn key_font() -> egui::FontId {
    egui::FontId::new(LABEL_SIZE, egui::FontFamily::Proportional)
}

/// A view's own title: the file a printer is printing, over its
/// picture and camera (600).
pub const PAGE_TITLE_SIZE: f32 = 18.0;
/// A big figure read from across the room: how much of a print is done.
pub const FIGURE_SIZE: f32 = 28.0;
/// A box's or section's title, in points (`TextStyle::Heading`).
pub const HEADING_SIZE: f32 = 14.0;

/// A group's title inside a section ("Support preset"), in points.
pub const GROUP_SIZE: f32 = 11.0;

/// Words, labels, values and buttons, in points.
pub const BODY_SIZE: f32 = 13.0;

/// A pop-out card's title (the setting explainers'): 14 points, 600.
pub const CARD_TITLE_SIZE: f32 = 14.0;

/// The app's name in the bar, in points.
pub const APP_NAME_SIZE: f32 = 14.0;

/// The size of the small type: a shortcut's key cap, the view cube's
/// sides.
pub const LABEL_SIZE: f32 = 11.0;

/// Help words under or beside a control, and the status bar, in points.
pub const HELP_SIZE: f32 = 12.0;
