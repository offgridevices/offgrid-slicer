//! The left sidebar: the tools, Import, Library and Settings with their
//! names, beside the 3-D view. It is open by default and can be dragged
//! wider or narrower by its right edge, within limits. It closes (its
//! edge clicked, the title bar's sidebar button, the sidebar key (Cmd+\\), the
//! View menu, or the edge dragged to the window's side) by sliding away to
//! the left as one piece while the 3-D view grows into the room; opening
//! slides it back. While it is closed, resting the pointer on the window's
//! left edge peeks it in over the view, and it slides out again when the
//! pointer leaves. With Reduce motion on, it appears and goes at once.
//!
//! Whether it is open and its width are kept in the preferences.

use eframe::egui::{self, Rangef};

use crate::app::App;
use crate::i18n::tr;
use crate::icons::{self, Icon};
use crate::keymap::Action;
use crate::layout::{SIDEBAR_MAX, SIDEBAR_MIN};
use crate::ui_kit::tokens::color;
use crate::ui_kit::tokens::motion;
use crate::ui_kit::{Keycap, Tooltip};

/// How long it takes to slide open or closed (seconds).
pub const SLIDE: f32 = 0.25;
/// Its drag edge: this wide, across its right side (points).
pub const EDGE: f32 = 8.0;
/// Let go of the edge this near the window's left side and it closes.
pub const CLOSE_NEAR: f32 = 40.0;
/// While it is closed, the strip of the window's left side that peeks it.
pub const PEEK_EDGE: f32 = 8.0;
/// Windows narrower than this (points) leave it out of the 3-D view's way:
/// it stays slid away, and its button, its key and the window's left edge
/// show it as a card over the view instead.
pub const DOCK_FROM: f32 = 900.0;

fn id() -> egui::Id {
    egui::Id::unique("left sidebar")
}

/// The widths it can be dragged between in a window `window_w` wide:
/// from [`SIDEBAR_MIN`] to [`SIDEBAR_MAX`], but never more than a quarter
/// of the window, so the 3-D view keeps its room.
pub fn range(window_w: f32) -> Rangef {
    Rangef::new(
        SIDEBAR_MIN,
        (window_w * 0.25).clamp(SIDEBAR_MIN, SIDEBAR_MAX),
    )
}

/// Its width when open in a window `window_w` wide: the kept width,
/// within [`range`].
pub fn width(app: &App, window_w: f32) -> f32 {
    let r = range(window_w);
    let w = app.settings.prefs.sidebar_width;
    if w.is_finite() { r.clamp(w) } else { r.min }
}

pub fn is_open(app: &App) -> bool {
    app.settings.prefs.sidebar_open
}

/// Whether the window is wide enough for it to stand beside the 3-D view
/// (see [`DOCK_FROM`]).
pub fn docks(ctx: &egui::Context) -> bool {
    ctx.content_rect().width() >= DOCK_FROM
}

/// Open or close it. Showing it also brings back side panels hidden with
/// the Hide panels key, as that hid it too.
pub fn set_open(app: &mut App, open: bool) {
    if open && app.hide_panels {
        app.hide_panels = false;
    }
    if app.settings.prefs.sidebar_open != open {
        app.settings.prefs.sidebar_open = open;
        app.settings.mark_prefs();
    }
}

/// The sidebar key and button: close it when it shows, else open it. In
/// a narrow window, show it over the 3-D view or put it away again.
pub fn toggle(app: &mut App, ctx: &egui::Context) {
    if docks(ctx) {
        let shown = is_open(app) && !app.hide_panels;
        set_open(app, !shown);
    } else {
        let on = !peeking(ctx);
        if on {
            app.hide_panels = false;
        }
        set_peeking(ctx, on);
        ctx.data_mut(|d| d.insert_temp(id().with("pinned"), on));
    }
}

/// Shown over the 3-D view by its button or key (not by the pointer on
/// the window's edge): it stays until a click outside it.
fn pinned(ctx: &egui::Context) -> bool {
    ctx.data(|d| d.get_temp::<bool>(id().with("pinned")))
        .unwrap_or(false)
}

/// Keep `w` as its width (limited to [`range`] for this window); gives
/// back the width kept.
pub fn set_width(app: &mut App, w: f32, window_w: f32) -> f32 {
    let w = range(window_w).clamp(w).round();
    if app.settings.prefs.sidebar_width != w {
        app.settings.prefs.sidebar_width = w;
        app.settings.mark_prefs();
    }
    w
}

/// How far open it is this frame, eased: 1 open, 0 closed, in between
/// while it slides.
pub fn shown(app: &App, ctx: &egui::Context) -> f32 {
    let time = if motion::motion(ctx) { SLIDE } else { 0.0 };
    ctx.animate_bool_with_time_and_easing(
        id().with("open"),
        is_open(app) && docks(ctx),
        time,
        egui::emath::easing::cubic_out,
    )
}

/// Whether it is peeking in over the 3-D view (closed, pointer on it).
pub fn peeking(ctx: &egui::Context) -> bool {
    ctx.data(|d| d.get_temp::<bool>(id().with("peek")))
        .unwrap_or(false)
}

fn set_peeking(ctx: &egui::Context, on: bool) {
    ctx.data_mut(|d| d.insert_temp(id().with("peek"), on));
}

/// The sidebar's drag edge at `right` (the sidebar's right side), from
/// `top` to `bottom`: drag it to resize, click it to close. Above the
/// 3-D view, so the half of it over the view takes the pointer too.
pub fn edge(app: &mut App, ctx: &egui::Context, right: f32, y: Rangef) {
    let window_w = ctx.content_rect().width();
    let rect = egui::Rect::from_x_y_ranges(Rangef::new(right - EDGE / 2.0, right + EDGE / 2.0), y);
    let key = crate::keymap::key_text(&app.settings.prefs.shortcuts, Action::Sidebar);
    let start_id = id().with("drag_from");
    egui::Area::new(id().with("edge"))
        .order(egui::Order::Middle)
        .fixed_pos(rect.min)
        .fade_in(false)
        .show(ctx, |ui| {
            let resp = ui.interact(rect, id().with("edge_sense"), egui::Sense::click_and_drag());
            let w = width(app, window_w);
            resp.widget_info(|| {
                let mut info =
                    egui::WidgetInfo::labeled(egui::Role::Splitter, true, tr("Sidebar edge"));
                info.value = Some(f64::from(w));
                info
            });
            if resp.hovered() || resp.dragged() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
                // A faint line along the edge, as the cursor changes.
                ui.painter()
                    .vline(right, y, egui::Stroke::new(2.0, color::hairline()));
            }
            if resp.drag_started() {
                ui.ctx().data_mut(|d| d.insert_temp(start_id, w));
            }
            if resp.dragged()
                && let Some(p) = ui.ctx().pointer_interact_pos()
            {
                let left = ui.ctx().content_rect().left();
                set_width(app, p.x - left, window_w);
            }
            if resp.drag_stopped() {
                let left = ui.ctx().content_rect().left();
                let near = ui
                    .ctx()
                    .pointer_latest_pos()
                    .is_some_and(|p| p.x - left < CLOSE_NEAR);
                if near {
                    // Closed by dragging it away: it opens again at the
                    // width it had.
                    let was = ui.ctx().data(|d| d.get_temp::<f32>(start_id));
                    if let Some(was) = was {
                        set_width(app, was, window_w);
                    }
                    set_open(app, false);
                }
            }
            if resp.clicked() {
                set_open(app, false);
            }
            if !resp.dragged() {
                Tooltip::beside(&resp, egui::RectAlign::RIGHT, 6.0, |ui| {
                    ui.label(Keycap::after(tr("Drag to resize, click to close"), &key))
                });
            }
        });
}

/// The title bar's sidebar button: closes the sidebar when it shows,
/// opens it when not.
pub fn title_button(app: &mut App, ui: &mut egui::Ui) {
    let shown = if docks(ui.ctx()) {
        is_open(app) && !app.hide_panels
    } else {
        peeking(ui.ctx())
    };
    let key = crate::keymap::key_text(&app.settings.prefs.shortcuts, Action::Sidebar);
    let name = if shown {
        "Close sidebar"
    } else {
        "Open sidebar"
    };
    let size = crate::tabs::pill_height(ui);
    let resp = icons::button_tip(
        ui,
        Icon::Sidebar,
        false,
        size,
        name,
        Keycap::after(tr(name), &key),
    );
    if resp.clicked() {
        toggle(app, ui.ctx());
    }
}

/// Whether it should peek this frame: closed, and the pointer resting on
/// the window's left edge within `rows` (no button held, so a drag in the
/// 3-D view passing by does not open it), or already peeking and the
/// pointer still on the card at `card` or one of its pop-outs open. Shown
/// by its button in a narrow window, it stays until a click outside it
/// below the title bar.
pub fn want_peek(app: &App, ctx: &egui::Context, rows: egui::Rect, card: egui::Rect) -> bool {
    if (is_open(app) && docks(ctx)) || app.hide_panels {
        set_peeking(ctx, false);
        ctx.data_mut(|d| d.insert_temp(id().with("pinned"), false));
        return false;
    }
    let left = ctx.content_rect().left();
    let pointer = ctx.pointer_hover_pos();
    let was = peeking(ctx);
    let popup = egui::Popup::is_any_open(ctx);
    let on = if was && pinned(ctx) {
        let away = ctx.input(|i| {
            i.pointer.any_pressed()
                && i.pointer
                    .press_origin()
                    .is_some_and(|p| !card.contains(p) && p.y >= rows.top())
        });
        popup || !away
    } else if was {
        pointer.is_some_and(|p| card.contains(p)) || popup
    } else {
        !ctx.input(|i| i.pointer.any_down())
            && pointer.is_some_and(|p| p.x - left < PEEK_EDGE && rows.y_range().contains(p.y))
    };
    if on != was {
        set_peeking(ctx, on);
    }
    if !on {
        ctx.data_mut(|d| d.insert_temp(id().with("pinned"), false));
    }
    on
}

/// How far the peek card is in, eased (0 out, 1 in).
pub fn peek_amount(ctx: &egui::Context, on: bool) -> f32 {
    let time = if motion::motion(ctx) { SLIDE } else { 0.0 };
    ctx.animate_bool_with_time_and_easing(
        id().with("peek_in"),
        on,
        time,
        egui::emath::easing::cubic_out,
    )
}

/// The sidebar for agents: open, its width, the widths it can take in
/// this window, whether the window is wide enough for it to stand beside
/// the 3-D view (`fits`) and whether it is peeking.
pub fn state(app: &App, ctx: &egui::Context) -> serde_json::Value {
    let window_w = ctx.content_rect().width();
    let r = range(window_w);
    serde_json::json!({
        "open": is_open(app) && !app.hide_panels,
        "width": width(app, window_w),
        "min_width": r.min,
        "max_width": r.max,
        "fits": docks(ctx),
        "peeking": peeking(ctx),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn widths_stay_in_their_range() {
        for w in [640.0, 900.0, 1280.0, 2560.0] {
            let r = range(w);
            assert_eq!(r.min, SIDEBAR_MIN);
            assert!(r.max >= r.min && r.max <= SIDEBAR_MAX, "{w}: {r:?}");
            assert!(r.max <= (w * 0.25).max(SIDEBAR_MIN), "{w}: {r:?}");
        }
        assert_eq!(range(2560.0).max, SIDEBAR_MAX);
        assert_eq!(range(640.0).max, SIDEBAR_MIN);
    }
}
