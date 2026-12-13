//! Words by role: every label's type and ink comes from here, so a role's
//! look changes in one place. Each takes words already translated and
//! gives egui's `RichText`, which a label, a button or a layout job takes.

use eframe::egui::{Color32, RichText};

use crate::i18n::tr;

use super::tokens::{color, text};

/// Words by role.
pub struct Text;

impl Text {
    /// Body words in the widget's own ink.
    pub fn body(words: impl Into<String>) -> RichText {
        RichText::new(words)
    }

    /// Body words in the main ink, whatever the widget's own.
    pub fn ink(words: impl Into<String>) -> RichText {
        RichText::new(words).color(color::text())
    }

    /// Body words a step quieter than the main ink.
    pub fn soft(words: impl Into<String>) -> RichText {
        RichText::new(words).color(color::soft_text())
    }

    /// Labels, keys and notes: the muted ink.
    pub fn muted(words: impl Into<String>) -> RichText {
        RichText::new(words).color(color::muted())
    }

    /// Explainers and notes under a control: the help size, muted.
    pub fn help(words: impl Into<String>) -> RichText {
        RichText::new(words)
            .size(text::HELP_SIZE)
            .color(color::muted())
    }

    /// Words that stand out in a line: egui's strong ink.
    pub fn strong(words: impl Into<String>) -> RichText {
        RichText::new(words).strong()
    }

    /// A card's title: semibold, in the main ink.
    pub fn title(words: impl Into<String>) -> RichText {
        RichText::new(words)
            .family(text::semibold())
            .color(color::text())
    }

    /// A page's title (the file now printing): the page-title size,
    /// semibold, in the main ink.
    pub fn page_title(words: impl Into<String>) -> RichText {
        Self::title(words).size(text::PAGE_TITLE_SIZE)
    }

    /// A headline figure (a print's percent): the figure size, semibold,
    /// in the main ink.
    pub fn figure(words: impl Into<String>) -> RichText {
        Self::title(words).size(text::FIGURE_SIZE)
    }

    /// A value read off a machine (a layer count, a time) in the value
    /// type, in the main ink.
    pub fn value(words: impl Into<String>) -> RichText {
        RichText::new(words)
            .text_style(text::value_style())
            .color(color::text())
    }

    /// A label naming a card's kind ("Tip") or a tour's step, translated
    /// here, in the muted ink.
    pub fn eyebrow(english: &str) -> RichText {
        Self::muted(tr(english))
    }

    /// A key's name as on a key cap.
    pub fn key(words: impl Into<String>) -> RichText {
        RichText::new(words).font(text::key_font())
    }

    /// Something went wrong.
    pub fn error(words: impl Into<String>) -> RichText {
        RichText::new(words).color(color::error())
    }

    /// Something to look at before printing.
    pub fn warn(words: impl Into<String>) -> RichText {
        RichText::new(words).color(color::warn())
    }

    /// Done, fine, ready.
    pub fn ok(words: impl Into<String>) -> RichText {
        RichText::new(words).color(color::ok())
    }

    /// Under way.
    pub fn working(words: impl Into<String>) -> RichText {
        RichText::new(words).color(color::working())
    }

    /// Words in an ink worked out where they are shown (a status's own
    /// colour, a colour swatch's name): pick a role above when one fits.
    pub fn tinted(words: impl Into<String>, ink: Color32) -> RichText {
        RichText::new(words).color(ink)
    }
}
