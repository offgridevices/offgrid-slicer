//! What floats over the window: tooltips, in their one inverted look, and
//! the settings' hover cards, in the pop-out's look. Where a tip or a card
//! opens is the caller's; how it looks, and egui's tooltip plumbing, are
//! here.

use eframe::egui::{self, Color32};

use super::tokens::color::*;
use super::tokens::radius;

/// Tooltips.
pub struct Tooltip;

impl Tooltip {
    /// Give every tooltip the tip's look (see [`InvertTips`]).
    pub fn install(ctx: &egui::Context) {
        ctx.add_plugin(InvertTips);
    }

    /// A tip on the `side` of `control`, `gap` from it, while the pointer
    /// rests on it (and it is on).
    pub fn beside<R>(
        control: &egui::Response,
        side: egui::RectAlign,
        gap: f32,
        body: impl FnOnce(&mut egui::Ui) -> R,
    ) -> Option<R> {
        let mut tip = egui::Tooltip::for_enabled(control);
        tip.popup = tip.popup.align(side).gap(gap);
        tip.show(body).map(|shown| shown.inner)
    }

    /// [`Self::beside`], placed against `area` rather than the control.
    pub fn beside_area<R>(
        control: &egui::Response,
        area: egui::Rect,
        side: egui::RectAlign,
        gap: f32,
        body: impl FnOnce(&mut egui::Ui) -> R,
    ) -> Option<R> {
        let mut tip = egui::Tooltip::for_enabled(control);
        tip.popup = tip.popup.anchor(area).align(side).gap(gap);
        tip.show(body).map(|shown| shown.inner)
    }

    /// A tip by the pointer this frame, whether or not it rests on
    /// `control` (a note while a value is dragged).
    pub fn now(control: &egui::Response, words: impl Into<egui::WidgetText>) {
        control.show_tooltip_text(words);
    }
}

/// A setting's hover card: the pop-out's look, in a tooltip's layer and
/// timing.
pub struct HoverCard;

impl HoverCard {
    /// The id of the card `control` would open, to keep facts about it
    /// between frames.
    pub fn id(ctx: &egui::Context, control: egui::Id) -> egui::Id {
        egui::Tooltip::next_tooltip_id(ctx, control)
    }

    /// The card on the `side` of `control` (that side only), on or dimmed
    /// alike, while the pointer rests on it.
    pub fn show<R>(
        control: &egui::Response,
        side: egui::RectAlign,
        body: impl FnOnce(&mut egui::Ui) -> R,
    ) -> Option<egui::InnerResponse<R>> {
        let mut tip = egui::Tooltip::for_widget(control);
        tip.popup = tip
            .popup
            .open(egui::Tooltip::should_show_tooltip(control, true))
            .align(side)
            .align_alternatives(&[]);
        tip.show(|ui| {
            keep_popout_look(ui);
            body(ui)
        })
    }
}

/// Keep the pop-out look (not a tip's) for what `ui` shows in a tooltip
/// layer: the setting explainers' cards.
fn keep_popout_look(ui: &egui::Ui) {
    let layer = ui.layer_id();
    ui.ctx().data_mut(|d| {
        let kept = d.get_temp_mut_or_default::<Vec<egui::LayerId>>(kept_id());
        if !kept.contains(&layer) {
            kept.push(layer);
        }
    });
}

fn kept_id() -> egui::Id {
    egui::Id::unique("tooltips that keep the pop-out look")
}

/// Tooltips inverted: egui draws every tip in a pop-out's frame and the
/// words' ink, with no style of their own; at the end of each frame
/// their frame takes the tip's ground ([`tip_back`], radius
/// [`radius::INNER`], no edge) and their words the tip's ink.
struct InvertTips;

impl egui::plugin::Plugin for InvertTips {
    fn debug_name(&self) -> &'static str {
        "invert_tips"
    }

    fn on_end_pass(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let kept: Vec<egui::LayerId> = ctx
            .data_mut(|d| d.remove_temp(kept_id()))
            .unwrap_or_default();
        let tips: Vec<egui::LayerId> = ctx.memory(|m| {
            m.layer_ids()
                .filter(|l| l.order == egui::Order::Tooltip && !kept.contains(l))
                .collect()
        });
        if tips.is_empty() {
            return;
        }
        let (frame, words, quiet) = (popout(), text(), muted());
        ctx.graphics_mut(|g| {
            for layer in tips {
                let Some(list) = g.get_mut(layer) else {
                    continue;
                };
                for i in 0..list.next_idx().0 {
                    list.mutate_shape(egui::layers::ShapeIdx(i), |c| {
                        invert_tip(&mut c.shape, frame, words, quiet);
                    });
                }
            }
        });
    }
}

/// One shape of a tooltip, inverted (see [`InvertTips`]). egui fades a
/// tip in by scaling its colours, so a colour is matched at any fade and
/// takes the tip's colour at the same fade: the tip appears in its own
/// look from its first frame, not as a pop-out that turns into a tip.
fn invert_tip(shape: &mut egui::Shape, frame: Color32, words: Color32, quiet: Color32) {
    match shape {
        egui::Shape::Rect(r) if r.blur_width == 0.0 => {
            if let Some(o) = faded(r.fill, frame) {
                r.fill = tip_back().gamma_multiply(o);
                r.stroke = egui::Stroke::NONE;
                r.corner_radius = egui::CornerRadius::same(radius::INNER);
            }
        }
        egui::Shape::Text(t) => {
            if let Some(o) = faded(t.fallback_color, words).or(faded(t.fallback_color, quiet)) {
                t.fallback_color = tip_text().gamma_multiply(o);
            }
        }
        egui::Shape::Vec(v) => {
            for s in v {
                invert_tip(s, frame, words, quiet);
            }
        }
        _ => {}
    }
}

/// How far `c` is `base` faded, as egui fades what fades in
/// ([`Color32::gamma_multiply`]): the opacity, or `None` when `c` is
/// another colour.
fn faded(c: Color32, base: Color32) -> Option<f32> {
    if base.a() == 0 || c.a() > base.a() {
        return None;
    }
    let o = f32::from(c.a()) / f32::from(base.a());
    let near = |a: u8, b: u8| a.abs_diff(b) <= 2;
    let f = base.gamma_multiply(o);
    (near(c.r(), f.r()) && near(c.g(), f.g()) && near(c.b(), f.b())).then_some(o)
}
