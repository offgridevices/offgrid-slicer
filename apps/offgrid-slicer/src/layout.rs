//! Sizes that follow the window, so the app works from a small laptop
//! window to a large monitor: the side panels' widths, how much the top
//! bar shows, and the left strip's buttons.

use crate::ui_kit::Surface;
use crate::ui_kit::tokens::color;
use crate::ui_kit::tokens::size;
use eframe::egui::{self, Rangef};

/// The column of the left sidebar's icons (points): a tool's icon sits
/// in the middle of its first `STRIP_W` points, the name beside it.
pub const STRIP_W: f32 = 56.0;
/// The left sidebar's width when first opened, and the widths it can be
/// dragged between (points); see [`crate::sidebar::range`].
pub const SIDEBAR_W: f32 = 200.0;
pub const SIDEBAR_MIN: f32 = 168.0;
pub const SIDEBAR_MAX: f32 = 280.0;

/// The right panel's narrowest (points): room for its head (the steps'
/// two tabs side by side) and for a row's name above its value.
pub const PANEL_MIN: f32 = 240.0;

/// Smallest window the layout is made for (points): tall enough for the
/// 3-D view's inset panel, its cards and the status bar.
pub const MIN_WINDOW: [f32; 2] = [640.0, 544.0];

/// Where a tool window first opens: below the title bar, beside the left
/// sidebar, clear of the tabs it would otherwise cover.
pub const WINDOW_POS: [f32; 2] = [SIDEBAR_W + 14.0, 90.0];

/// The main right-hand panel for a window `w` points wide: its starting
/// width (a quarter of the window, 240–380) and the range it can be
/// dragged in (never more than 40 % of the window, so the 3-D view keeps
/// room, and never less than [`PANEL_MIN`]).
pub fn side_panel(w: f32) -> (f32, Rangef) {
    let max = (w * 0.4).max(PANEL_MIN);
    let min = PANEL_MIN.min(max);
    (
        (w * 0.25).clamp(240.0, 380.0).min(max),
        Rangef::new(min, max),
    )
}

/// Show a resizable right-hand panel sized by `size` for the window's
/// width. The user may drag it; when the window itself is resized, it keeps
/// the share of the window it had, within `size`'s range. Nothing in it
/// widens it: its rows wrap to its width.
// Its frame is made by `ui_kit::Surface::side_panel`.
#[expect(clippy::disallowed_types)]
pub fn right_panel<R>(
    ui: &mut egui::Ui,
    name: &'static str,
    size: fn(f32) -> (f32, Rangef),
    frame: egui::Frame,
    add: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    let ctx = ui.ctx().clone();
    let w = ctx.content_rect().width();
    let (default, mut range) = size(w);
    let key = egui::Id::unique(name).with("share");
    // Never narrower than its widest one-line control needs (in the font
    // words are set in), whatever the window: the window's own least
    // width grows to match, so the 3-D view keeps its room.
    let rows_least = ctx
        .data(|d| d.get_temp::<(usize, f32)>(one_line_id()))
        .filter(|(language, _)| *language == crate::i18n::current())
        .map(|r| r.1);
    let margins = ctx
        .data(|d| d.get_temp::<f32>(key.with("margins")))
        .unwrap_or(0.0);
    if let Some(least) = rows_least.map(|r| (r + margins).ceil())
        && least > range.min
    {
        range = Rangef::new(least, range.max.max(least));
    }
    let window_least = MIN_WINDOW[0] + (range.min - side_panel(MIN_WINDOW[0]).1.min).max(0.0);
    let window_key = egui::Id::unique("window least width");
    if ctx.data(|d| d.get_temp::<f32>(window_key)) != Some(window_least) {
        ctx.data_mut(|d| d.insert_temp(window_key, window_least));
        ctx.send_viewport_cmd(egui::ViewportCommand::MinInnerSize(egui::vec2(
            window_least,
            MIN_WINDOW[1],
        )));
    }
    let mut panel = egui::Panel::right(name)
        .resizable(true)
        .show_separator_line(false)
        .default_size(default)
        .size_range(range)
        .frame(frame);
    // The share of the window the user left it at, with the window width
    // and panel width of the last frame. The share changes only when the
    // user drags the panel, so a panel squeezed to its minimum by a small
    // window grows back when the window does.
    let last = ctx.data(|d| d.get_temp::<(f32, f32, f32)>(key));
    if let Some((last_w, share, _)) = last
        && (last_w - w).abs() > 0.5
    {
        panel = panel.exact_size((share * w).clamp(range.min, range.max));
    }
    let shown = panel.show(ui, |ui| {
        // Content never widens the panel: wider than the panel, it is
        // clipped at the panel's edge. (egui would widen the panel for it,
        // and keep that width after, on every step; past the panel's
        // widest, it would measure the panel from the overflowing edge and
        // slide the 3-D view in under it.)
        let most = ui.max_rect().width();
        let mut clip = ui.clip_rect();
        clip.max.x = clip.max.x.min(ui.max_rect().left() + most);
        let mut body = ui.new_child(
            egui::UiBuilder::new()
                .id_salt("body")
                .max_rect(ui.max_rect())
                .layout(*ui.layout()),
        );
        body.set_clip_rect(clip);
        let was = IN_RIGHT_PANEL.replace(true);
        let inner = add(&mut body);
        IN_RIGHT_PANEL.set(was);
        let used = body.min_rect();
        ui.advance_cursor_after_rect(egui::Rect::from_min_max(
            used.min,
            egui::pos2(used.right().min(used.left() + most), used.bottom()),
        ));
        (inner, most)
    });
    let width = shown.response.rect.width();
    // Only a drag of its edge (with the pointer held) is the user's
    // choice.
    let held = ctx.input(|i| i.pointer.any_down());
    let share = match last {
        Some((last_w, share, last_width))
            if (last_w - w).abs() > 0.5 || (last_width - width).abs() <= 0.5 || !held =>
        {
            share
        }
        _ => width / w.max(1.0),
    };
    ctx.data_mut(|d| d.insert_temp(key, (w, share, width)));
    // What the panel's frame takes beside its rows, to turn the rows'
    // least width into the panel's.
    let margins = shown.response.rect.width() - shown.inner.1;
    ctx.data_mut(|d| d.insert_temp(key.with("margins"), margins));
    shown.inner.0
}

thread_local! {
    /// Whether the right panel's rows are being drawn (see
    /// [`keep_one_line`]).
    static IN_RIGHT_PANEL: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn one_line_id() -> egui::Id {
    egui::Id::unique("panel one-line least")
}

/// Keep `words` (in the buttons' type, after an icon when `icon`) on one
/// line: the right panel never gets narrower than such a control needs,
/// measured in the font words are set in, so a button's words never wrap.
/// Every [`crate::ui_kit::Button`] calls it; only one in the right
/// panel's rows counts (not one in a menu or window the panel opens, nor
/// one elsewhere in the window). The least width only grows (in one language):
/// a panel widened for a step's button stays that wide on the other
/// steps, rather than changing width as the user moves between them.
pub fn keep_one_line(ui: &egui::Ui, words: &egui::WidgetText, icon: bool) {
    if !IN_RIGHT_PANEL.get() || ui.layer_id().order != egui::Order::Background {
        return;
    }
    let words = words
        .clone()
        .into_galley(
            ui,
            Some(egui::TextWrapMode::Extend),
            f32::INFINITY,
            egui::TextStyle::Button,
        )
        .size()
        .x;
    let s = ui.spacing();
    let mark = if icon {
        crate::icons::ATOM_SIZE + s.icon_spacing
    } else {
        0.0
    };
    let need = words + mark + 2.0 * s.button_padding.x;
    let language = crate::i18n::current();
    let most = ui.ctx().data(|d| {
        d.get_temp::<(usize, f32)>(one_line_id())
            .filter(|(seen, _)| *seen == language)
            .map_or(0.0, |(_, w)| w)
    });
    if need > most {
        ui.ctx()
            .data_mut(|d| d.insert_temp(one_line_id(), (language, need)));
    }
    // Wider than the panel's rows now: drawn again at the panel's new
    // width before anything is shown. (Beside other buttons it may only
    // need to go to the next line, as egui moves it.)
    if need > ui.max_rect().width() + 0.5 {
        ui.ctx().request_discard("layout::keep_one_line");
    }
}

/// A panel's scrolling body whose rows end at the same right edge as the
/// rows above it, with or without a scroll bar: see [`scroll_in_margin`].
pub fn panel_scroll<R>(
    ui: &mut egui::Ui,
    salt: impl std::hash::Hash + std::fmt::Debug,
    add: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    let id = egui::Id::unique("panel scroll").with(salt);
    // Never by dragging its rows: once a pen or touch has been seen, egui
    // would drag-scroll every area, and a drag meant for a number field
    // or a slider must not move the panel.
    let wheel_and_bar =
        egui::scroll_area::ScrollSource::SCROLL_BAR | egui::scroll_area::ScrollSource::MOUSE_WHEEL;
    let area = egui::ScrollArea::vertical()
        .id_salt(id)
        .scroll_source(wheel_and_bar);
    scroll_in_margin(ui, id, area, add).inner
}

/// Show `area` so that its scroll bar, when the rows are too tall to fit,
/// sits in the margin to the right of the rows instead of taking room from
/// them: rows keep one width whether they scroll or not, and end where the
/// rows around them do. The margin must be at least the bar's width.
/// `key` names the area from frame to frame.
pub fn scroll_in_margin<R>(
    ui: &mut egui::Ui,
    key: egui::Id,
    area: egui::ScrollArea,
    add: impl FnOnce(&mut egui::Ui) -> R,
) -> egui::scroll_area::ScrollAreaOutput<R> {
    // egui shows the bar when last frame's rows overflowed, and slides it
    // in over the same animation; following both keeps the rows still.
    let overflowed = ui.ctx().data(|d| d.get_temp::<bool>(key)).unwrap_or(false);
    let shown = ui.ctx().animate_bool_responsive(key, overflowed);
    let own = ui.available_rect_before_wrap();
    let mut room = own;
    room.max.x += ui.spacing().scroll.allocated_width() * shown;
    // A child the parent does not grow around: the bar's lane in the
    // margin must not widen the panel.
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(room));
    // egui clips the rows at its parent's clip less the bar's lane, and
    // draws the bar inside that clip: with the parent's clip at the rows'
    // edge, the rows would lose the lane's width and the bar sit over
    // them. Clipped at the lane's outer edge, the rows keep their whole
    // width and the bar sits in the margin.
    let mut clip = child.clip_rect();
    clip.max.x = room.max.x;
    child.set_clip_rect(clip);
    // The gap after the rows' last block parts it from nothing: left
    // out, so scrolled to the bottom the last row ends on the area's
    // bottom edge (beside the 3-D view's), not a gap above it.
    let ending = ui
        .ctx()
        .data(|d| d.get_temp::<egui::Id>(key.with("ending_gap")));
    let out = area.show(&mut child, |ui| {
        let last = TRAILING.replace(Trailing {
            skip: ending,
            last: None,
        });
        let inner = add(ui);
        let seen = TRAILING.replace(last).last;
        let now = seen
            .filter(|(_, y)| (ui.min_rect().bottom() - y).abs() < 0.5)
            .map(|g| g.0);
        if now != ending {
            ui.ctx().data_mut(|d| {
                if let Some(id) = now {
                    d.insert_temp(key.with("ending_gap"), id);
                } else {
                    d.remove::<egui::Id>(key.with("ending_gap"));
                }
            });
            ui.ctx().request_discard("layout::scroll_in_margin");
        }
        inner
    });
    // The parent grows around the rows as before (a panel widens for
    // rows wider than it), only not around the bar's lane.
    let mut used = child.min_rect();
    used.max.x -= room.max.x - own.max.x;
    ui.advance_cursor_after_rect(used);
    let over = out.content_size.y > out.inner_rect.height() + 0.5;
    ui.ctx().data_mut(|d| d.insert_temp(key, over));
    if over {
        // Rows cut by the edge fade out into the panel, so the cut reads
        // as more to scroll to rather than as a row drawn half.
        let y = out.state.clamped_offset().y;
        let hidden_below = out.content_size.y - out.inner_rect.height() - y;
        let mut rows = out.inner_rect;
        rows.max.x = rows.max.x.min(own.max.x);
        let painter = ui.painter().with_clip_rect(rows);
        if y > 0.5 {
            fade_edge(&painter, rows, true);
        }
        if hidden_below > 0.5 {
            fade_edge(&painter, rows, false);
        }
    }
    out
}

/// The gaps between blocks of a [`scroll_in_margin`] area being drawn:
/// which one to leave out (the one that ended its rows last frame) and
/// the last one drawn, with where it ended.
#[derive(Clone, Copy, Default)]
struct Trailing {
    skip: Option<egui::Id>,
    last: Option<(egui::Id, f32)>,
}

thread_local! {
    static TRAILING: std::cell::Cell<Trailing> = const {
        std::cell::Cell::new(Trailing { skip: None, last: None })
    };
}

/// `gap` after a block (a section), parting it from the next: left out
/// when the block ends a [`scroll_in_margin`] area's rows, where it would
/// part the last row from the area's bottom edge.
pub fn gap_after(ui: &mut egui::Ui, gap: f32) {
    let id = ui.next_auto_id().with("gap_after");
    let mut t = TRAILING.get();
    if t.skip != Some(id) {
        ui.add_space(gap);
    }
    t.last = Some((id, ui.min_rect().bottom()));
    TRAILING.set(t);
}

/// A strip at the top (or bottom) of `rows` that fades from the side
/// panel's ground at the edge to nothing.
fn fade_edge(painter: &egui::Painter, rows: egui::Rect, top: bool) {
    const FADE: f32 = 24.0;
    let solid = color::bar();
    let clear = egui::Color32::TRANSPARENT;
    let (edge, inner) = if top {
        (rows.top(), rows.top() + FADE)
    } else {
        (rows.bottom(), rows.bottom() - FADE)
    };
    let mut mesh = egui::Mesh::default();
    for (y, c) in [(edge, solid), (inner, clear)] {
        mesh.colored_vertex(egui::pos2(rows.left(), y), c);
        mesh.colored_vertex(egui::pos2(rows.right(), y), c);
    }
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(1, 2, 3);
    painter.add(mesh);
}

/// Spacing between strip buttons and between groups (points).
pub const STRIP_GAP: f32 = 4.0;
pub const STRIP_GROUP_GAP: f32 = 10.0;

/// Strip button size that fits `buttons` buttons in `groups` groups into
/// `height` points: 40 when there is room, down to 24.
pub fn strip_button(height: f32, buttons: usize, groups: usize) -> f32 {
    if buttons == 0 {
        return 40.0;
    }
    let gaps = STRIP_GAP * buttons.saturating_sub(1) as f32
        + STRIP_GROUP_GAP * groups.saturating_sub(1) as f32;
    ((height - gaps) / buttons as f32).clamp(24.0, 40.0)
}

/// Space between the 3-D view's edges and the cards over it (points).
pub const CARD_MARGIN: f32 = 12.0;
/// A card's width over a wide enough 3-D view (points).
pub const CARD_W: f32 = 360.0;

/// The width of a card over the 3-D view `view`: [`CARD_W`], less in a
/// narrow view.
pub fn card_width(view: egui::Rect) -> f32 {
    CARD_W.min(view.width() - 2.0 * CARD_MARGIN).max(180.0)
}

/// Where across the 3-D view `view` a card in its `corner` (left or right)
/// sits: [`card_width`] wide, [`CARD_MARGIN`] in from that side.
pub fn card_span(view: egui::Rect, corner: egui::Align2) -> Rangef {
    let width = card_width(view);
    match corner.x() {
        egui::Align::Max => Rangef::new(
            view.right() - CARD_MARGIN - width,
            view.right() - CARD_MARGIN,
        ),
        _ => Rangef::new(view.left() + CARD_MARGIN, view.left() + CARD_MARGIN + width),
    }
}

/// A card floating in a lower corner of the 3-D view `view`, as the
/// problems card (lower right) and the save reminder (lower left): framed
/// as a window, [`card_width`] wide, [`CARD_MARGIN`] in from the view's
/// side, with its bottom edge at `bottom`. `corner` is
/// [`egui::Align2::LEFT_BOTTOM`] or [`egui::Align2::RIGHT_BOTTOM`]. With a
/// `window` title, screen readers and agents find its controls in a window
/// of that name, as in a window with a title bar; without, in the main one.
pub fn view_card<R>(
    ctx: &egui::Context,
    id: egui::Id,
    window: Option<&str>,
    view: egui::Rect,
    corner: egui::Align2,
    bottom: f32,
    add: impl FnOnce(&mut egui::Ui) -> R,
) -> egui::InnerResponse<R> {
    const PAD: i8 = 10;
    let span = card_span(view, corner);
    let x = match corner.x() {
        egui::Align::Max => span.max,
        _ => span.min,
    };
    let mut area = egui::Area::new(id)
        // Over the 3-D view, under menus and pop-ups.
        .order(egui::Order::Middle)
        .pivot(corner)
        .fixed_pos(egui::pos2(x, bottom));
    if let Some(title) = window {
        area = area
            .accessible_name(title)
            .role(egui::accesskit::Role::Window);
    }
    area.show(ctx, |ui| {
        Surface::window(ui.style())
            .inner_margin(egui::Margin::same(PAD))
            .show(ui, |ui| {
                ui.set_width(span.span() - 2.0 * f32::from(PAD));
                add(ui)
            })
            .inner
    })
}

/// The bottom edge for a card spanning `span` across the view, as low as
/// `bottom` but [`CARD_MARGIN`] above each of `below` it would cover.
pub fn above(bottom: f32, span: Rangef, below: impl IntoIterator<Item = egui::Rect>) -> f32 {
    below
        .into_iter()
        .filter(|r| r.x_range().intersects(span))
        .fold(bottom, |b, r| b.min(r.top() - CARD_MARGIN))
}

/// The cards stacked in the 3-D view's lower left corner, bottom first
/// (the model-file notice, then the save reminder above it), as drawn this
/// frame and the last.
#[derive(Default)]
pub struct LeftCards {
    now: Vec<(egui::Id, egui::Rect)>,
    last: Vec<(egui::Id, egui::Rect)>,
}

impl LeftCards {
    /// At the start of each frame, before anything is drawn over the view.
    pub fn begin_frame(&mut self) {
        self.last = std::mem::take(&mut self.now);
    }

    /// Where card `id` was drawn this frame.
    #[cfg(test)]
    pub fn rect(&self, id: egui::Id) -> Option<egui::Rect> {
        self.now.iter().find(|(i, _)| *i == id).map(|(_, r)| *r)
    }

    /// The cards drawn this frame.
    pub fn now(&self) -> impl Iterator<Item = egui::Rect> + '_ {
        self.now.iter().map(|(_, r)| *r)
    }

    /// How tall the stack was last frame, gaps included.
    pub fn height_last(&self) -> f32 {
        let h: f32 = self
            .last
            .iter()
            .map(|(_, r)| r.height() + CARD_MARGIN)
            .sum();
        (h - CARD_MARGIN).max(0.0)
    }

    /// How tall the cards were last frame that are over `span`, each with
    /// its gap.
    pub fn stacked_over(&self, span: Rangef) -> f32 {
        self.last
            .iter()
            .filter(|(_, r)| r.x_range().intersects(span))
            .map(|(_, r)| r.height() + CARD_MARGIN)
            .sum()
    }

    /// The right edge of the cards drawn last frame, for what is drawn
    /// before them (the plate strip).
    pub fn right_last(&self) -> Option<f32> {
        self.last.iter().map(|(_, r)| r.right()).reduce(f32::max)
    }

    /// The bottom edge for card `id` in the lower left corner of `view`: as
    /// low as it goes clear of `below` and of the cards already drawn this
    /// frame, but leaving room under `top` for itself and the cards that
    /// were above it last frame.
    pub fn bottom(
        &self,
        ctx: &egui::Context,
        id: egui::Id,
        view: egui::Rect,
        top: f32,
        below: impl IntoIterator<Item = egui::Rect>,
    ) -> f32 {
        let span = card_span(view, egui::Align2::LEFT_BOTTOM);
        let low = above(
            view.bottom() - CARD_MARGIN,
            span,
            below.into_iter().chain(self.now()),
        );
        let own = ctx.memory(|m| m.area_rect(id)).map_or(0.0, |r| r.height());
        let higher: f32 = self
            .last
            .iter()
            .skip_while(|(i, _)| *i != id)
            .skip(1)
            .map(|(_, r)| r.height() + CARD_MARGIN)
            .sum();
        low.max(top + own + higher)
    }

    /// Card `id` was drawn at `rect` this frame.
    pub fn drawn(&mut self, id: egui::Id, rect: egui::Rect) {
        self.now.push((id, rect));
    }
}

/// A row: `start` at its left, then `end` (given what `start` returned,
/// such as a name's id to label it by) flush right: beside `start` where
/// both fit and on the line under it where they do not, still flush right,
/// so a narrow panel never has a row run past its edge (egui would widen
/// everything after it to match). `end` starts beside, moves under once
/// seen not to fit and back once the room grows to its width; it is one
/// place in the tree either way, so a field in it keeps its focus and text
/// as it moves. An `end` that fills the room it is given (as
/// [`filling_slider`] does) always fits, down to its least width. `salt`
/// tells apart rows drawn by one piece of code.
pub fn beside_or_under<A, B>(
    ui: &mut egui::Ui,
    salt: impl std::hash::Hash + std::fmt::Debug,
    start: impl FnOnce(&mut egui::Ui) -> A,
    end: impl FnOnce(&mut egui::Ui, &A) -> B,
) -> (A, B) {
    // Its place in the panel, with the salt: two rows may share a name
    // (Arrange's Spacing and the supports').
    let id = ui.next_auto_id().with(("beside_or_under", salt));
    // How wide `end` was when last beside `start`: unknown, it goes beside
    // (where most rows fit), and under only once seen not to fit.
    let wide: Option<f32> = ui.data(|d| d.get_temp(id));
    let place = egui::UiBuilder::new()
        .scope_id(id.with("end"))
        .layout(egui::Layout::right_to_left(egui::Align::Center));
    let mut end = Some(end);
    let mut ended = None;
    let mut overflow = false;
    let started = ui
        .horizontal(|ui| {
            ui.set_min_height(size::ROW_H);
            let started = start(ui);
            let room = ui.available_width();
            if wide.is_none_or(|w| w <= room + 0.5)
                && let Some(end) = end.take()
            {
                let r = ui.scope_builder(place.clone(), |ui| end(ui, &started));
                let width = r.response.rect.width();
                ui.data_mut(|d| d.insert_temp(id, width));
                overflow = width > room + 0.5;
                ended = Some(r.inner);
            }
            started
        })
        .inner;
    if let Some(end) = end.take() {
        let r = ui.horizontal(|ui| {
            ui.set_min_height(size::ROW_H);
            ui.scope_builder(place, |ui| end(ui, &started)).inner
        });
        ended = Some(r.inner);
    }
    // Drawn again only to move under: a row moves once when `end` stops
    // fitting (or, as the room grows, back), never frame after frame.
    if overflow {
        ui.ctx().request_discard("layout::beside_or_under");
    }
    (started, ended.expect("the end was drawn"))
}

/// A slider with its number box, filling the room it is given, for the
/// end of a [`beside_or_under`] row: the bar left of the box, the box in
/// the panel's value column. Where the bar would be shorter than 60
/// points (too short to drag along) the row is too narrow for it, and
/// [`beside_or_under`] moves it under its name.
pub fn filling_slider(ui: &mut egui::Ui, slider: egui::Slider<'_>) -> egui::Response {
    const LEAST: f32 = 60.0;
    let r = ui
        .with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
            let gap = ui.spacing().item_spacing.x;
            ui.spacing_mut().slider_width = (ui.available_width() - size::VALUE_W - gap).max(LEAST);
            ui.add(slider)
        })
        .inner;
    crate::ui_kit::audit::setting(&r, "slider");
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_card_rises_above_only_what_it_would_cover() {
        let r = |x0: f32, x1: f32, top: f32| {
            egui::Rect::from_x_y_ranges(Rangef::new(x0, x1), Rangef::new(top, 500.0))
        };
        let span = Rangef::new(100.0, 400.0);
        assert_eq!(above(488.0, span, []), 488.0);
        // Beside it: no change.
        assert_eq!(above(488.0, span, [r(420.0, 700.0, 300.0)]), 488.0);
        // Under it: the highest one wins.
        let under = [r(300.0, 500.0, 450.0), r(0.0, 120.0, 380.0)];
        assert_eq!(above(488.0, span, under), 380.0 - CARD_MARGIN);
    }

    #[test]
    fn panels_leave_room_for_the_view() {
        for w in [640.0, 900.0, 1280.0, 1920.0, 3840.0] {
            let (d, r) = side_panel(w);
            assert!(r.contains(d), "{w}");
            // The panel and the sidebar as they first open leave half
            // a laptop's window or more for the 3-D view, and at their
            // widest a third of any window.
            let side = crate::sidebar::range(w);
            if w >= 900.0 {
                assert!(side.clamp(SIDEBAR_W) + d <= w * 0.5 + 1.0, "{w}");
            }
            assert!(side.max + r.max <= w * (2.0 / 3.0) + 1.0, "{w}");
            assert!(d <= 380.0 && d >= PANEL_MIN.min(w * 0.4));
        }
    }

    #[test]
    fn strip_shrinks_in_steps() {
        assert_eq!(strip_button(900.0, 13, 3), 40.0);
        let s = strip_button(380.0, 13, 3);
        assert!((24.0..40.0).contains(&s));
        assert!(13.0 * s + 12.0 * STRIP_GAP + 2.0 * STRIP_GROUP_GAP <= 380.0 + 1e-3);
    }
}
