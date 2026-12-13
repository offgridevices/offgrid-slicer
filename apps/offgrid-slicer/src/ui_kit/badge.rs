//! Small marks: a key cap (on its own, after a tip's words, or painted in
//! a control that teaches its key), a status's dot, and a status chip.

use eframe::egui::{self, Color32, Stroke};

use super::tokens::color::*;
use super::tokens::text::key_font;
use super::tokens::{radius, space};
use super::{Surface, Text};

/// A key cap.
pub struct Keycap;

impl Keycap {
    /// Keys to press, as a key cap: `Cmd+Z`.
    pub fn show(ui: &mut egui::Ui, keys: &str) -> egui::Response {
        Surface::keycap()
            .inner_margin(egui::Margin::symmetric(6, 1))
            .show(ui, |ui| ui.label(Text::key(keys).color(text())))
            .inner
    }

    /// `text`, then the shortcut `key` in an 11-point key cap, as a
    /// tooltip shows it (no cap when `key` is empty). Its words stay
    /// "text (key)", which agents and screen readers read: the brackets are
    /// the cap's room, drawn in the cap's colour.
    pub fn after(text: &str, key: &str) -> egui::WidgetText {
        if key.is_empty() {
            return text.into();
        }
        let mut job = egui::text::LayoutJob::default();
        job.append(
            text,
            0.0,
            egui::TextFormat {
                font_id: egui::FontId::new(14.0, egui::FontFamily::Proportional),
                color: Color32::PLACEHOLDER,
                ..Default::default()
            },
        );
        let cap = |color: Color32| egui::TextFormat {
            font_id: key_font(),
            color,
            background: tip_key_back(),
            valign: egui::Align::Center,
            ..Default::default()
        };
        job.append(
            " ",
            0.0,
            egui::TextFormat {
                font_id: egui::FontId::new(14.0, egui::FontFamily::Proportional),
                ..Default::default()
            },
        );
        job.append("(", 0.0, cap(tip_key_back()));
        job.append(key, 0.0, cap(tip_text()));
        job.append(")", 0.0, cap(tip_key_back()));
        job.into()
    }

    /// A key cap painted at the right of `rect` (vertically centred, as far
    /// in from its right edge as from its top), for a control that teaches
    /// its key: the quiet fill, a hairline, radius [`radius::BADGE`], the key
    /// in the small type and the quiet ink. Left out where it would come
    /// within [`space::XS`] of the control's words (`words` wide, centred in
    /// `rect`).
    pub fn paint(ui: &egui::Ui, rect: egui::Rect, words: f32, key: &str) {
        // The key's name as written on it ("Tab"), which reads plainer than
        // its symbol at this size.
        let galley = ui
            .painter()
            .layout_no_wrap(key.to_owned(), key_font(), muted());
        let size = galley.size() + egui::vec2(8.0, 4.0);
        let inset = (rect.height() - size.y) / 2.0;
        let free = (rect.width() - words) / 2.0;
        if free < size.x + inset + space::XS {
            return;
        }
        let cap = egui::Rect::from_min_size(
            egui::pos2(
                rect.right() - inset - size.x,
                rect.center().y - size.y / 2.0,
            ),
            size,
        );
        let p = ui.painter();
        p.rect(
            cap,
            radius::BADGE,
            button(),
            Stroke::new(1.0, hairline()),
            egui::StrokeKind::Inside,
        );
        p.galley(cap.center() - galley.size() / 2.0, galley, muted());
    }

    /// A shortcut's key, as menus and tips show it: 11 points, in the Mac's
    /// symbols where the fonts have them ([`crate::keymap::symbols`]), else
    /// in words.
    pub fn label(ui: &egui::Ui, text: &str) -> String {
        let symbols = crate::keymap::symbols(text);
        let font = key_font();
        if symbols != text && ui.ctx().fonts_mut(|f| f.has_glyphs(&font, &symbols)) {
            symbols
        } else {
            text.to_owned()
        }
    }
}

/// A status's dot.
pub struct StatusDot;

impl StatusDot {
    /// A small round dot in a status's colour, as the printer chip shows its
    /// printer's state (always beside the state's word).
    pub fn show(ui: &mut egui::Ui, color: Color32) -> egui::Response {
        let (r, resp) = ui.allocate_exact_size(egui::vec2(10.0, 10.0), egui::Sense::hover());
        ui.painter().circle_filled(r.center(), 4.0, color);
        resp
    }
}

/// A status chip: a dot in a status's colour and its words, on a faint
/// rounded ground ("Recording time-lapse", a print's stage).
pub struct Chip;

impl Chip {
    /// Draws the chip; `words` are already translated.
    pub fn show(ui: &mut egui::Ui, color: Color32, words: &str) -> egui::Response {
        egui::Frame::new()
            .fill(faint())
            .corner_radius(radius::BADGE)
            .inner_margin(egui::Margin::symmetric(space::S as i8, space::XXS as i8))
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.x = space::XS;
                StatusDot::show(ui, color);
                ui.label(Text::ink(words).size(super::tokens::text::HELP_SIZE));
            })
            .response
    }
}
