//! Rows of the layout grammar (`theme.rs`) that the theme does not have
//! yet: a row of choices, choices that share a row's width, wide fields,
//! and notes. They use only the theme's sizes and inks, so they follow it;
//! they belong in `theme.rs` and can move there as they are.

use crate::i18n::tr;
use crate::theme;
use crate::ui_kit::Text;
use crate::ui_kit::segmented;
use crate::ui_kit::tokens::size;
use eframe::egui;

/// The width of a value that is words rather than a number: a text box,
/// a drop-down list, or a text box with its button. Such values end flush
/// right as [`theme::field`]s do, so they line up with each other.
pub const WIDE_W: f32 = 180.0;

/// [`WIDE_W`], or the room `ui` has where that is less (a narrow panel),
/// so a wide value never runs past the panel's edge.
pub fn wide_w(ui: &egui::Ui) -> f32 {
    WIDE_W.min(ui.available_width())
}

/// A row of choices (`segmented::toggle`s or buttons): its name at the left in
/// muted ink, the choices flush right; where they do not fit beside the
/// name, on the line under it, still flush right (wrapping only where
/// the panel is narrower than the choices).
/// In a search, the row shows only if its name matches (`None` when not).
pub fn choices<R>(
    ui: &mut egui::Ui,
    label: &str,
    body: impl FnOnce(&mut egui::Ui) -> R,
) -> Option<R> {
    crate::settings_search::row(ui, label, |ui, hit| choices_row(ui, label, hit, body))
}

fn choices_row<R>(
    ui: &mut egui::Ui,
    label: &str,
    hit: &crate::settings_search::Hit,
    body: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    // What the choices came to last frame places them in this one: their
    // width on one line, or that they wrapped (and so have no such width).
    let id = ui.make_persistent_id(("choices", label));
    let known: Option<Laid> = ui.data(|d| d.get_temp(id));
    let one_line = known.and_then(|k| (!k.wrapped).then_some(k.width));
    let mut body = Some(body);
    let mut out = None;
    let mut laid = None;
    ui.horizontal(|ui| {
        ui.set_min_height(size::ROW_H);
        theme::key_marked(ui, label, hit);
        let room = ui.available_width();
        if let Some(w) = one_line.filter(|w| *w <= room)
            && let Some(body) = body.take()
        {
            ui.add_space(room - w);
            let r = ui.horizontal(body);
            laid = Some(Laid {
                width: r.response.rect.width(),
                wrapped: false,
            });
            out = Some(r.inner);
        }
    });
    if let Some(body) = body.take() {
        // On a line of their own the choices may always wrap: drawn on one
        // line where they do not fit, they would run past the panel's edge
        // and widen it.
        let room = ui.available_width();
        let pad = one_line.filter(|w| *w <= room).map_or(0.0, |w| room - w);
        let r = ui.horizontal(|ui| {
            ui.add_space(pad);
            ui.horizontal_wrapped(body)
        });
        let rect = r.inner.response.rect;
        laid = Some(Laid {
            width: rect.width(),
            wrapped: rect.height() > 1.5 * size::ROW_H,
        });
        out = Some(r.inner.inner);
    }
    if let Some(l) = laid
        && known.is_none_or(|k| k.wrapped != l.wrapped || (k.width - l.width).abs() > 0.5)
    {
        ui.data_mut(|d| d.insert_temp(id, l));
        ui.ctx().request_discard("rows::choices");
    }
    out.expect("the choices were drawn")
}

/// How a row of choices was laid out: its width, and whether it wrapped
/// onto more than one line (its width is then its widest line's).
#[derive(Clone, Copy)]
struct Laid {
    width: f32,
    wrapped: bool,
}

/// `n` choices sharing the row's width equally, as one control: each
/// given its own column (`each(ui, k)` draws choice `k`). Where the row is
/// too narrow for them side by side (as last frame measured), one under
/// another, each the row's width, so they never run past the panel's edge.
pub fn segmented(ui: &mut egui::Ui, n: usize, each: impl FnMut(&mut egui::Ui, usize)) {
    segmented::segments(ui, |ui| segmented_on_track(ui, n, each));
}

fn segmented_on_track(ui: &mut egui::Ui, n: usize, mut each: impl FnMut(&mut egui::Ui, usize)) {
    let full = egui::Layout::top_down_justified(egui::Align::Center);
    let id = ui.next_auto_id().with("segmented");
    // The row's width the choices need side by side, once seen to overflow.
    let need: Option<f32> = ui.data(|d| d.get_temp(id));
    if need.is_some_and(|need| need > ui.available_width() + 0.5) {
        ui.vertical(|ui| {
            for k in 0..n {
                ui.with_layout(full, |ui| each(ui, k));
            }
        });
        return;
    }
    let gap = ui.spacing().item_spacing.x;
    let room = (ui.available_width() - gap * (n as f32 - 1.0)) / n.max(1) as f32;
    let widest = ui.columns(n, |cols| {
        let mut widest = 0f32;
        for (k, col) in cols.iter_mut().enumerate() {
            col.with_layout(full, |ui| each(ui, k));
            widest = widest.max(col.min_rect().width());
        }
        widest
    });
    if widest > room + 0.5 {
        let need = widest * n as f32 + gap * (n as f32 - 1.0);
        ui.data_mut(|d| d.insert_temp(id, need));
        ui.ctx().request_discard("rows::segmented");
    }
}

/// The room left for a text box that shares a [`theme::field_row`] with
/// `button` (drawn first, at the right), so the two fill [`WIDE_W`] (or
/// the room left, in a narrow panel).
pub fn beside(ui: &egui::Ui, button: &egui::Response) -> f32 {
    (WIDE_W - button.rect.width() - ui.spacing().item_spacing.x)
        .min(ui.available_width())
        .max(60.0)
}

/// A short note under a setting, in small muted words.
///
/// A note is not a setting: a search shows it only with its whole box.
pub fn note(ui: &mut egui::Ui, text: &str) {
    crate::settings_search::extra(ui, |ui| {
        ui.label(Text::help(tr(text)));
    });
}
