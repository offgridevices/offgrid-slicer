//! The layer bar of the Preview step: a tall slider on the right edge of
//! the 3-D view. Its top is the last layer
//! and its bottom the first; drag it, click on it, scroll over it or press
//! the arrow and page keys, and the view shows the print up to that layer.
//! Beside the handle, the layer's number and height; under the bar, the
//! layers' playback: Play/Pause, its speed, and Reset (the whole model).
//!
//! The layer shown is `App::layer` (from 0); the bar shows it from 1, as
//! people count layers.

use eframe::egui::accesskit::{Action, ActionData};
use eframe::egui::{self, Rect, pos2, vec2};

use crate::app::{App, Screen};
use crate::i18n::{tr, trf};
use crate::icons::Icon;
use crate::theme;
use crate::ui_kit::tokens::color;
use crate::ui_kit::tokens::radius;
use crate::view_tools::{Face, view_button};

/// What agents and screen readers know the bar by.
pub const NAME: &str = "Layer bar";

/// From the view's right edge to the bar's middle, points.
const INSET: f32 = 26.0;
/// How much of the view's right edge the bar and its buttons take, points:
/// what lies over the view there (the problems card) keeps left of it.
const ROOM: f32 = 48.0;
/// The rail's width, and how far to each side of it a press takes, points.
const RAIL_W: f32 = 6.0;
const GRAB_W: f32 = 30.0;
/// The handle's radius, points.
const HANDLE_R: f32 = 7.0;
/// The playback buttons' side and the gap between them, points.
const BUTTON: f32 = 28.0;
const GAP: f32 = 6.0;
/// Layers a page key, or a scroll by pages, moves.
pub const PAGE: usize = 10;
/// Points of smooth (trackpad) scrolling that move one layer.
const POINTS_PER_LAYER: f32 = 12.0;

/// Time between layers while the layers play at 1×.
const PLAY_STEP_MS: u64 = 40;

/// Playback speeds the speed button steps through, then back to the first.
pub const PLAY_SPEEDS: [u32; 4] = [1, 2, 4, 8];

/// The speed after `speed` on the speed button.
pub fn next_speed(speed: u32) -> u32 {
    let i = PLAY_SPEEDS.iter().position(|&s| s == speed).unwrap_or(0);
    PLAY_SPEEDS[(i + 1) % PLAY_SPEEDS.len()]
}

/// The bar's id; its buttons' ids grow from it.
fn bar_id() -> egui::Id {
    egui::Id::unique("layer bar")
}

/// The last layer (from 0) when there are layers to show: of a slice of
/// the plate as it is now.
fn last_layer(app: &App) -> Option<usize> {
    crate::panels::current_slice(app).and_then(|s| s.layers.len().checked_sub(1))
}

/// Whether the bar shows: on the Preview step, with layers.
pub fn shown(app: &App) -> bool {
    app.screen == Screen::Preview && last_layer(app).is_some()
}

/// How much of the 3-D view's right edge the bar takes now, points.
pub fn room(app: &App) -> f32 {
    if shown(app) { ROOM } else { 0.0 }
}

/// The part of the 3-D view `view` left of the bar, where the cards over
/// the view float (all of it when the bar is hidden).
pub fn beside(app: &App, view: egui::Rect) -> egui::Rect {
    view.with_max_x(view.right() - room(app))
}

/// Show layer `layer` (from 0, kept to the layers there are), as a person
/// moving the bar does: a playback stops there.
pub fn go_to(app: &mut App, layer: usize) {
    let Some(last) = last_layer(app) else { return };
    app.layer = layer.min(last);
    app.playing = None;
    app.play_paused = false;
}

/// Move the shown layer `by` layers up (down when negative).
pub fn step(app: &mut App, by: i64) {
    let to = (app.layer as i64 + by).max(0) as usize;
    go_to(app, to);
}

/// The Preview view is the plain sliced model: on the top layer, not
/// playing or paused, without the print simulator. Reset brings it back.
pub fn full_view(app: &App) -> bool {
    app.layer >= last_layer(app).unwrap_or(0)
        && app.playing.is_none()
        && !app.play_paused
        && !app.simulator
}

/// Back to the whole sliced model from any layer or playback.
pub fn reset_view(app: &mut App) {
    app.playing = None;
    app.play_paused = false;
    app.simulator = false;
    if let Some(last) = last_layer(app) {
        app.layer = last;
    }
}

/// Play from the current layer (from the first when on the top one).
fn play(app: &mut App, last: usize) {
    if app.layer >= last {
        app.layer = 0;
    }
    app.playing = Some(std::time::Instant::now());
    app.play_paused = false;
}

/// Step the playing layers on (each frame). Playing ends on the top layer,
/// which is the whole model again, and pauses when leaving the Preview step.
pub fn play_tick(app: &mut App, ctx: &egui::Context) {
    let Some(mut due) = app.playing else { return };
    let Some(last) = last_layer(app) else {
        app.playing = None;
        return;
    };
    if app.screen != Screen::Preview {
        app.playing = None;
        app.play_paused = true;
        return;
    }
    let now = std::time::Instant::now();
    let step = std::time::Duration::from_millis(PLAY_STEP_MS) / app.play_speed.max(1);
    // After a stall (a hidden window), go on from now rather than jump.
    if now.saturating_duration_since(due) > std::time::Duration::from_millis(250) {
        due = now;
    }
    while now >= due && app.layer < last {
        app.layer += 1;
        due += step;
    }
    if app.layer >= last {
        app.playing = None;
        app.play_paused = false;
    } else {
        app.playing = Some(due);
        ctx.request_repaint_after(due.saturating_duration_since(now));
    }
}

/// Where the bar's rail runs in the 3-D view `view`: from under the view
/// cube's Home button to above the playback buttons.
fn rail(view: Rect) -> Rect {
    let x = view.right() - INSET;
    let top = crate::view_tools::below_cube(view);
    let bottom = (foot_top(view) - 2.0 * GAP).max(top + 4.0 * HANDLE_R);
    Rect::from_x_y_ranges(x - RAIL_W / 2.0..=x + RAIL_W / 2.0, top..=bottom)
}

/// The top of the playback buttons under the bar.
fn foot_top(view: Rect) -> f32 {
    view.bottom() - 12.0 - 3.0 * BUTTON - 2.0 * GAP
}

/// The height on screen of layer `i` of `last + 1` on `rail`.
fn y_of(rail: Rect, i: usize, last: usize) -> f32 {
    let (lo, hi) = (rail.bottom() - HANDLE_R, rail.top() + HANDLE_R);
    if last == 0 {
        return lo;
    }
    lo + (hi - lo) * i as f32 / last as f32
}

/// The layer nearest the height `y` on `rail`.
fn layer_at(rail: Rect, y: f32, last: usize) -> usize {
    let (lo, hi) = (rail.bottom() - HANDLE_R, rail.top() + HANDLE_R);
    let t = ((lo - y) / (lo - hi).max(1.0)).clamp(0.0, 1.0);
    (t * last as f32).round() as usize
}

/// Layers to move for this frame's scrolling over the bar (up is up),
/// keeping the part of a layer a trackpad has scrolled so far.
fn scrolled(ui: &egui::Ui, id: egui::Id) -> i64 {
    let now: f32 = ui.input(|i| {
        i.events
            .iter()
            .map(|e| match e {
                egui::Event::MouseWheel { unit, delta, .. } => match unit {
                    egui::MouseWheelUnit::Line => delta.y,
                    egui::MouseWheelUnit::Page => delta.y * PAGE as f32,
                    egui::MouseWheelUnit::Point => delta.y / POINTS_PER_LAYER,
                },
                _ => 0.0,
            })
            .sum()
    });
    ui.data_mut(|d| {
        let kept = d.get_temp_mut_or_default::<f32>(id);
        *kept += now;
        let whole = kept.trunc();
        *kept -= whole;
        whole as i64
    })
}

/// Draw the layer bar over the right edge of the 3-D view `view`, with its
/// playback buttons, and move the shown layer as it is used.
pub fn show(app: &mut App, ui: &mut egui::Ui, view: Rect) {
    if !shown(app) {
        return;
    }
    let Some(last) = last_layer(app) else { return };
    app.layer = app.layer.min(last);
    let rail = rail(view);
    let id = bar_id();
    let grab = Rect::from_x_y_ranges(
        rail.center().x - GRAB_W / 2.0..=rail.center().x + GRAB_W / 2.0,
        rail.y_range(),
    );
    let mut r = ui.interact(grab, id, egui::Sense::click_and_drag());
    let mut to = None;
    // Only the main button moves it.
    let primary = (r.is_pointer_button_down_on() && ui.input(|i| i.pointer.primary_down()))
        || r.clicked_by(egui::PointerButton::Primary);
    if primary && let Some(p) = r.interact_pointer_pos() {
        to = Some(layer_at(rail, p.y, last));
    }
    if r.has_focus() {
        // The arrow keys step the layers (`App` handles them), not the
        // keyboard focus off the bar.
        ui.memory_mut(|m| {
            m.set_focus_lock_filter(
                id,
                egui::EventFilter {
                    vertical_arrows: true,
                    ..Default::default()
                },
            );
        });
    }
    if r.hovered() {
        let by = scrolled(ui, id);
        if by != 0 {
            to = Some((app.layer as i64 + by).clamp(0, last as i64) as usize);
        }
    }
    // Agents and screen readers set it from 1, or step it.
    let (set, up, down) = ui.input(|i| {
        let set = i
            .accesskit_action_requests(id, Action::SetValue)
            .filter_map(|a| match a.data {
                Some(ActionData::NumericValue(v)) => Some(v),
                _ => None,
            })
            .last();
        (
            set,
            i.num_accesskit_action_requests(id, Action::Increment),
            i.num_accesskit_action_requests(id, Action::Decrement),
        )
    });
    if let Some(v) = set {
        to = Some((v.round().max(1.0) as usize - 1).min(last));
    }
    if up + down > 0 {
        let at = to.unwrap_or(app.layer) as i64 + up as i64 - down as i64;
        to = Some(at.clamp(0, last as i64) as usize);
    }
    if let Some(n) = to
        && (n != app.layer || app.playing.is_some() || app.play_paused)
    {
        go_to(app, n);
        r.mark_changed();
    }
    let value = (app.layer + 1) as f64;
    let name = tr(NAME);
    r.widget_info(|| egui::WidgetInfo::slider(true, value, name));
    ui.ctx().accesskit_node_builder(id, |n| {
        n.set_min_numeric_value(1.0);
        n.set_max_numeric_value((last + 1) as f64);
        n.set_numeric_value_step(1.0);
        n.add_action(Action::SetValue);
        if app.layer < last {
            n.add_action(Action::Increment);
        }
        if app.layer > 0 {
            n.add_action(Action::Decrement);
        }
    });
    let active = r.hovered() || r.dragged();
    r.on_hover_text(tr(
        "Drag to see the print up to a layer, or scroll over it. Up and down \
         arrow keys: one layer (Shift: 5); Page Up and Page Down: 10",
    ));
    paint(app, ui, view, rail, last, active);
    buttons(app, ui, view, last);
}

/// The rail, its printed part, the bands of layer heights, the handle and
/// the shown layer's number and height beside it.
fn paint(app: &App, ui: &egui::Ui, view: Rect, rail: Rect, last: usize, active: bool) {
    let Some(s) = app.sliced.as_ref() else { return };
    let p = ui.painter().with_clip_rect(view);
    let round = (RAIL_W / 2.0) as u8;
    p.rect(
        rail,
        round,
        color::layer_rail(),
        egui::Stroke::new(1.0, color::layer_rail_edge()),
        egui::StrokeKind::Outside,
    );
    let y = y_of(rail, app.layer, last);
    let printed = Rect::from_x_y_ranges(rail.x_range(), y..=rail.bottom());
    p.rect_filled(printed, round, color::layer_printed());
    zone_bands(&p, rail, last, &app.resin, &s.layers);
    let handle = pos2(rail.center().x, y);
    let radius = if active { HANDLE_R + 1.0 } else { HANDLE_R };
    p.circle(
        handle,
        radius,
        color::HANDLE,
        egui::Stroke::new(1.5, color::HANDLE_RING),
    );
    // The layer and its height, to the handle's left, in the values' type.
    let number = theme::painted_figures(
        &p,
        &format!("{}", app.layer + 1),
        Some(14.0),
        color::overlay_text(),
    );
    let height = theme::painted_figures(
        &p,
        &crate::units::len(s.layers[app.layer].top_z_mm, 3),
        Some(11.0),
        color::muted(),
    );
    let pad = vec2(7.0, 4.0);
    let inner = vec2(
        number.size().x.max(height.size().x),
        number.size().y + height.size().y,
    );
    let size = inner + 2.0 * pad;
    let right = rail.left() - 12.0;
    let top = (y - size.y / 2.0).clamp(view.top() + 2.0, view.bottom() - size.y - 2.0);
    let card = Rect::from_min_size(pos2(right - size.x, top), size);
    p.rect(
        card,
        radius::INNER,
        color::overlay_back(),
        egui::Stroke::new(1.0, color::hairline()),
        egui::StrokeKind::Inside,
    );
    let at = |g: &std::sync::Arc<egui::Galley>, y: f32| pos2(card.right() - pad.x - g.size().x, y);
    let number_at = at(&number, card.top() + pad.y);
    let height_at = at(&height, card.top() + pad.y + number.size().y);
    p.galley(number_at, number, color::overlay_text());
    p.galley(height_at, height, color::muted());
}

/// Beside the rail, a band for each stretch of layers printed with the
/// same layer height, shaded by it, when settings change by height, and
/// a tick where each
/// change starts.
fn zone_bands(
    p: &egui::Painter,
    rail: Rect,
    last: usize,
    resin: &rs_core::ResinProfile,
    layers: &[crate::slicing::LayerInfo],
) {
    let n = layers.len();
    if resin.height_ranges.is_empty() || n < 2 {
        return;
    }
    let first = resin.first_ranged_layer() as usize;
    // The layer height each layer is printed at.
    let height_of = |i: usize| {
        let bottom = i.checked_sub(1).map_or(0.0, |b| layers[b].top_z_mm);
        match resin.range_at(bottom).filter(|_| i >= first) {
            Some(z) => z.layer_height_um,
            None if i < resin.bottom_layer_count as usize => resin.bottom.layer_height_um,
            None => resin.normal.layer_height_um,
        }
    };
    // A band runs from half a layer below its first layer's place to half
    // a layer above its last one's, so the bands meet.
    let half = (y_of(rail, 0, last) - y_of(rail, 1.min(last), last)) / 2.0;
    let x = rail.left() - 3.0;
    let mut start = 0;
    for i in 1..=n {
        if i == n || height_of(i) != height_of(start) {
            let (lo, hi) = (
                y_of(rail, start, last) + half,
                y_of(rail, i - 1, last) - half,
            );
            let band = Rect::from_x_y_ranges(x - 4.0..=x, hi..=lo);
            p.rect_filled(band, 1.0, color::layer_zone(height_of(start)));
            start = i;
        }
    }
    for z in &resin.height_ranges {
        let at = (first..n).find(|&i| {
            let bottom = i.checked_sub(1).map_or(0.0, |b| layers[b].top_z_mm);
            bottom + 1e-9 >= z.from_mm
        });
        if let Some(i) = at {
            let y = y_of(rail, i, last) + half;
            let tick = Rect::from_x_y_ranges(x - 7.0..=rail.right(), y - 1.0..=y + 1.0);
            p.rect_filled(tick, 0.0, color::text());
        }
    }
}

/// Under the bar: Play or Pause, the speed, and Reset.
fn buttons(app: &mut App, ui: &mut egui::Ui, view: Rect, last: usize) {
    let x = view.right() - INSET;
    let at = |k: usize| {
        let top = foot_top(view) + k as f32 * (BUTTON + GAP);
        Rect::from_min_size(pos2(x - BUTTON / 2.0, top), vec2(BUTTON, BUTTON))
    };
    let id = bar_id();
    let playing = app.playing.is_some();
    let (icon, name) = if playing {
        (Icon::Pause, tr("Pause"))
    } else {
        (Icon::Play, tr("Play"))
    };
    if view_button(ui, at(0), id.with("play"), Face::Icon(icon), name, true)
        .on_hover_text(tr("Play the layers in the order they print"))
        .clicked()
    {
        if playing {
            app.playing = None;
            app.play_paused = true;
        } else {
            play(app, last);
        }
    }
    let speed = format!("{}×", app.play_speed);
    let name = trf("Speed {}×", &[&app.play_speed]);
    if view_button(ui, at(1), id.with("speed"), Face::Text(&speed), &name, true)
        .on_hover_text(tr(
            "How fast the layers play: each click goes faster, then back to 1×",
        ))
        .clicked()
    {
        app.play_speed = next_speed(app.play_speed);
    }
    let changed = !full_view(app);
    let name = tr("Reset");
    if view_button(
        ui,
        at(2),
        id.with("reset"),
        Face::Icon(Icon::ResetView),
        name,
        changed,
    )
    .on_hover_text(tr("Back to the whole sliced model"))
    .clicked()
    {
        reset_view(app);
    }
}
