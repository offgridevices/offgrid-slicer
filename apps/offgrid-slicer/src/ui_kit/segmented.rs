//! Choices on a track: a row of [`toggle`]s (a quiet segmented control),
//! the side panel's [`step_tab`]s, and [`segments`], the row that puts its
//! choices on one track.

use eframe::egui::{self, Color32};

use super::tokens::color::{self, button_pressed, chosen, on_chosen, row_hover, track};
use super::tokens::radius;
use super::tokens::size::{ROW_H, STEP_TAB_H, TRACK_PAD};
use crate::i18n::tr;

/// One choice of a row of choices, a quiet segmented control: the row's
/// choices sit on one [`track`] (drawn round the choices next to each
/// other in one `Ui`), the chosen one lit with [`chosen`] and a ring, the
/// others bare until the pointer is on them.
pub fn toggle(ui: &mut egui::Ui, on: bool, text: &str) -> egui::Response {
    let r = toggle_with(ui, on, None, text, 0.0);
    super::audit::setting(&r, "choice");
    r
}

/// [`toggle`] with an icon (`icons::atom`) before its words.
pub fn toggle_icon(
    ui: &mut egui::Ui,
    on: bool,
    icon: egui::Atom<'static>,
    text: &str,
) -> egui::Response {
    let r = toggle_with(ui, on, Some(icon), text, 0.0);
    super::audit::setting(&r, "choice");
    r
}

/// One of the steps at the top of the side panel, `width` wide: a tab on
/// a shared [`track`]. The open step is the [`selected`](super::tokens::color::selected) fill that marks
/// where you are (Hangar White at night, Black Box by day); the other is
/// bare until the pointer is on it.
pub fn step_tab(
    ui: &mut egui::Ui,
    on: bool,
    icon: egui::Atom<'static>,
    text: &str,
    width: f32,
) -> egui::Response {
    let text = tr(text);
    let (fills, ink) = if on {
        ([chosen(); 3], on_chosen())
    } else {
        (
            [Color32::TRANSPARENT, row_hover(), button_pressed()],
            color::text(),
        )
    };
    // On the row's own track (`segments`), the tab is the track's height
    // less its pad.
    let track = (!IN_SEGMENTS.get()).then(|| track_slot(ui));
    let button = egui::Button::new((icon, text))
        .wrap_mode(egui::TextWrapMode::Extend)
        .min_size(egui::vec2(width, STEP_TAB_H - 2.0 * TRACK_PAD));
    let r = super::filled(ui, fills, ink, |ui| {
        let w = &mut ui.visuals_mut().widgets;
        for wv in [&mut w.inactive, &mut w.hovered, &mut w.active] {
            wv.corner_radius = egui::CornerRadius::same(radius::INNER);
        }
        ui.add(button)
    });
    if let Some(track) = track {
        paint_track(ui, track, r.rect);
    }
    let enabled = ui.is_enabled();
    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, enabled, on, text));
    r
}

fn toggle_with(
    ui: &mut egui::Ui,
    on: bool,
    icon: Option<egui::Atom<'static>>,
    text: &str,
    width: f32,
) -> egui::Response {
    let text = tr(text);
    let (fills, ink) = if on {
        ([chosen(); 3], on_chosen())
    } else {
        (
            [Color32::TRANSPARENT, row_hover(), button_pressed()],
            color::text(),
        )
    };
    // In a segmented row the row's own track is under it (`segments`).
    let track = (!IN_SEGMENTS.get()).then(|| track_slot(ui));
    // A choice keeps its words on one line: a row of them wraps whole
    // choices onto the next line instead.
    let button = match icon {
        Some(icon) => egui::Button::new((icon, text)),
        None => egui::Button::new(text),
    }
    .wrap_mode(egui::TextWrapMode::Extend)
    .min_size(egui::vec2(width, 0.0));
    let r = super::filled(ui, fills, ink, |ui| {
        let w = &mut ui.visuals_mut().widgets;
        for wv in [&mut w.inactive, &mut w.hovered, &mut w.active] {
            wv.corner_radius = egui::CornerRadius::same(radius::INNER);
        }
        ui.add(button)
    });
    if let Some(track) = track {
        paint_track(ui, track, r.rect);
    }
    // The chosen one is its fill alone: no ring, no second box.
    // Screen readers and agents hear whether it is the chosen one.
    let enabled = ui.is_enabled();
    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, enabled, on, text));
    r
}

thread_local! {
    /// Whether the choices being drawn are a segmented row's, on its one
    /// track (`segments`).
    static IN_SEGMENTS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// A segmented row: `body` draws its choices ([`toggle`]s) on one
/// [`track`] round them all, [`TRACK_PAD`] from its edge, with nothing
/// between them but that pad.
pub fn segments<R>(ui: &mut egui::Ui, body: impl FnOnce(&mut egui::Ui) -> R) -> R {
    egui::Frame::new()
        .fill(track())
        .corner_radius(radius::CONTROL)
        .inner_margin(TRACK_PAD as i8)
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing = egui::Vec2::splat(TRACK_PAD);
            // A segment is a control less its track's pad round it.
            ui.spacing_mut().interact_size.y = ROW_H - 2.0 * TRACK_PAD;
            let was = IN_SEGMENTS.replace(true);
            let r = body(ui);
            IN_SEGMENTS.set(was);
            r
        })
        .inner
}

/// This frame's track under the choices of one `Ui`: where its shape
/// is, and round which choices so far.
#[derive(Clone, Copy)]
struct Track {
    pass: u64,
    shape: egui::layers::ShapeIdx,
    round: egui::Rect,
}

/// The track a choice about to be drawn in `ui` sits on: the one under
/// the choices just before it, when it follows them (on their line or
/// the next), else a new one, its place kept under the choice.
fn track_slot(ui: &mut egui::Ui) -> (egui::Id, Track) {
    let key = ui.scope_id().with("choices_track");
    let pass = ui.ctx().cumulative_pass_nr();
    let next = ui.next_widget_position();
    let gap = ui.spacing().item_spacing.max_elem() + 2.0;
    let last = ui.data(|d| d.get_temp::<Track>(key));
    let track = match last {
        Some(t) if t.pass == pass && t.round.expand(gap).contains(next) => t,
        _ => Track {
            pass,
            shape: ui.painter().add(egui::Shape::Noop),
            round: egui::Rect::NOTHING,
        },
    };
    (key, track)
}

/// Grow the track `slot` round the choice at `rect`, and draw it.
fn paint_track(ui: &mut egui::Ui, (key, mut t): (egui::Id, Track), rect: egui::Rect) {
    t.round = t.round.union(rect);
    let back = egui::Shape::rect_filled(t.round.expand(TRACK_PAD), radius::CONTROL, track());
    ui.painter().set(t.shape, back);
    ui.data_mut(|d| d.insert_temp(key, t));
}
