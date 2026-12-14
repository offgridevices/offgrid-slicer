//! The key to a colour scale in the 3-D view: the scale itself between
//! its words at either end. Supports coloured by how much the model needs
//! them ("Colour supports by need") show it beside the setting.

use eframe::egui;

use super::Text;
use super::tokens::color::support_need_ink;
use super::tokens::space;

/// The key to supports coloured by need: "Needed little", the colours
/// from the plain support colour to amber, "Needed most".
pub struct NeedScale;

impl NeedScale {
    /// Width of the colour bar, points.
    const WIDTH: f32 = 88.0;

    pub fn show(ui: &mut egui::Ui) -> egui::Response {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = space::XS;
            ui.label(Text::muted(crate::i18n::tr("Needed little")));
            let (rect, _) =
                ui.allocate_exact_size(egui::vec2(Self::WIDTH, 10.0), egui::Sense::hover());
            let steps = 22;
            let w = rect.width() / steps as f32;
            for k in 0..steps {
                let t = (k as f64 + 0.5) / steps as f64;
                let r = egui::Rect::from_min_size(
                    egui::pos2(rect.left() + k as f32 * w, rect.top()),
                    egui::vec2(w + 0.5, rect.height()),
                );
                ui.painter().rect_filled(r, 0.0, support_need_ink(t));
            }
            ui.label(Text::muted(crate::i18n::tr("Needed most")));
        })
        .response
    }
}
