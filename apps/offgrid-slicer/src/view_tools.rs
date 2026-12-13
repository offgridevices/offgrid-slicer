//! Helpers drawn over the 3-D view: the view pad (an X, Y and Z ball for
//! each side: click one to look from it, drag the pad to turn the view), the move tool's axis arrows (drag one to move the selection
//! along that axis only, up included), the rotate tool's rings (turn about
//! one plate axis), the scale tool's handles (stretch along one of the
//! model's own axes), and the scene summary.

use crate::i18n::tr;
use std::sync::Arc;

use eframe::egui::{self, Pos2, Vec2};
use rs_mesh::{Mesh, Vec3};
use rs_scene::ObjectKind;

use crate::app::App;
use crate::theme;
use crate::ui_kit::tokens::color;
use crate::ui_kit::tokens::radius;
use crate::ui_kit::tokens::text;
use crate::ui_kit::{Keycap, Tooltip};
use crate::viewport::Camera;

/// The axis arrows' length on screen, points.
const ARROW: f32 = 70.0;
/// How near the pointer must be to an arrow to grab it, points.
const GRAB: f32 = 11.0;
/// How far past its end a move arrow or scale handle reaches on screen:
/// its head and its name, which can be taken too.
const TIP: f32 = 32.0;

/// The cube's sides: outward normal, name, and the view looking at it.
const SIDES: [([f64; 3], &str, f64, f64); 6] = [
    ([0.0, 0.0, 1.0], "Top", 0.0, 89.0),
    ([0.0, 0.0, -1.0], "Bottom", 0.0, -89.0),
    ([0.0, -1.0, 0.0], "Front", 0.0, 0.0),
    ([0.0, 1.0, 0.0], "Back", 180.0, 0.0),
    ([-1.0, 0.0, 0.0], "Left", -90.0, 0.0),
    ([1.0, 0.0, 0.0], "Right", 90.0, 0.0),
];

/// Screen axes of the camera: right and up, as world directions, and the
/// direction it looks.
fn screen_axes(c: &Camera) -> (Vec3, Vec3, Vec3) {
    let fwd = (c.target - c.eye()).normalized();
    let right = fwd.cross(c.up()).normalized();
    (right, right.cross(fwd), fwd)
}

/// The view pad's radius on screen, points.
const PAD: f32 = 44.0;
/// How far an axis reaches from the pad's middle to its ball or ring.
const STEM: f32 = 29.0;
/// A ball's radius (the side an axis points to) and a ring's (the
/// opposite side), points; a press this much past either still takes it.
const BALL: f32 = 8.5;
const RING: f32 = 5.6;
const REACH: f32 = 3.0;
/// The round buttons on the pad's shoulders: radius, and how far from the
/// pad's middle they sit across and down, points.
const CHIP: f32 = 11.0;
const CHIP_AT: f32 = 40.0;

/// Where the view pad sits in the view: its middle.
pub fn cube_center(view: egui::Rect) -> Pos2 {
    let off = CHIP_AT + CHIP + 8.0;
    view.right_top() + Vec2::new(-off, off)
}

/// The round buttons on the pad's shoulders.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Chip {
    /// Top left: back to the starting view.
    Home,
    /// Top right: look from the opposite side.
    TurnAround,
    /// Bottom right: perspective or flat.
    Lens,
}

/// A chip's box.
fn chip_rect(view: egui::Rect, chip: Chip) -> egui::Rect {
    let (x, y) = match chip {
        Chip::Home => (-CHIP_AT, -CHIP_AT),
        Chip::TurnAround => (CHIP_AT, -CHIP_AT),
        Chip::Lens => (CHIP_AT, CHIP_AT),
    };
    egui::Rect::from_center_size(cube_center(view) + Vec2::new(x, y), Vec2::splat(CHIP * 2.0))
}

/// The Home button: the chip at the pad's top left.
#[cfg(test)]
pub fn home_rect(view: egui::Rect) -> egui::Rect {
    chip_rect(view, Chip::Home)
}

/// The top of the room under the view pad and its chips (the problems
/// card and the layer bar keep below it).
pub fn below_cube(view: egui::Rect) -> f32 {
    cube_center(view).y + CHIP_AT + CHIP + 10.0
}

/// The view's upper right corner the view pad and its chips take: the
/// cards over the view keep out of it (and start at [`below_cube`] under
/// it), and the model tools' grips never take a press there.
pub fn cube_area(view: egui::Rect) -> egui::Rect {
    let c = cube_center(view);
    egui::Rect::from_min_max(
        Pos2::new(c.x - CHIP_AT - CHIP - 4.0, view.top()),
        Pos2::new(view.right(), c.y + CHIP_AT + CHIP + 4.0),
    )
}

// ----- the glide home -----------------------------------------------------

/// How long the camera takes to glide home, seconds.
const GLIDE_SECS: f64 = 0.2;

/// The camera gliding from one view to another: angle, target and
/// distance move together, easing in and out, with no overshoot.
#[derive(Debug, Clone, Copy)]
pub struct CameraMove {
    from: Camera,
    to: Camera,
    /// When it started (egui's clock); set on its first frame.
    start: Option<f64>,
    /// The camera as the glide last set it: if it is not so now,
    /// something else (a drag, a key, a side of the cube) moved it, and
    /// the glide gives way.
    last: Camera,
}

impl CameraMove {
    pub fn new(from: Camera, to: Camera) -> Self {
        Self {
            from,
            to,
            start: None,
            last: from,
        }
    }

    /// The camera `t` (0–1, eased) of the way there. The angle turns the
    /// short way round; the distance changes by the same ratio each
    /// moment, so a zoom feels even.
    fn at(&self, t: f64) -> Camera {
        let (a, b) = (&self.from, &self.to);
        let turn = (b.yaw - a.yaw + 540.0).rem_euclid(360.0) - 180.0;
        let mut c = self.last;
        c.yaw = a.yaw + turn * t;
        c.pitch = a.pitch + (b.pitch - a.pitch) * t;
        c.target = a.target + (b.target - a.target) * t;
        c.distance = a.distance * (b.distance / a.distance.max(1e-6)).powf(t);
        if t >= 1.0 {
            c.yaw = b.yaw;
            c.distance = b.distance;
        }
        c
    }
}

/// The same view: angle, target and distance.
fn same_view(a: &Camera, b: &Camera) -> bool {
    a.yaw == b.yaw && a.pitch == b.pitch && a.target == b.target && a.distance == b.distance
}

/// Ease in and out (cubic): starts and ends gently, never past the end.
fn ease(t: f64) -> f64 {
    if t < 0.5 {
        4.0 * t * t * t
    } else {
        1.0 - (2.0 - 2.0 * t).powi(3) / 2.0
    }
}

/// Move the camera along its glide home, once a frame.
pub fn glide(app: &mut App, ctx: &egui::Context) {
    let (Some(m), Some(vp)) = (&mut app.camera_move, &mut app.viewport) else {
        app.camera_move = None;
        return;
    };
    if !same_view(&vp.camera, &m.last) {
        app.camera_move = None;
        return;
    }
    let now = ctx.input(|i| i.time);
    let start = *m.start.get_or_insert(now);
    let t = ((now - start) / GLIDE_SECS).clamp(0.0, 1.0);
    let c = m.at(ease(t));
    vp.camera.yaw = c.yaw;
    vp.camera.pitch = c.pitch;
    vp.camera.target = c.target;
    vp.camera.distance = c.distance;
    m.last = vp.camera;
    if t >= 1.0 {
        app.camera_move = None;
    } else {
        ctx.request_repaint();
    }
}

/// How far from the middle of `b` the camera `c` must stand to see all of
/// it in a view of this `aspect`, with a little room around.
pub fn frame_distance(c: &Camera, b: rs_mesh::Aabb, aspect: f64) -> f64 {
    let (right, up, fwd) = screen_axes(c);
    let tan_y = (c.fov_deg.to_radians() / 2.0).tan();
    let tan_x = tan_y * aspect;
    let mid = b.center();
    let mut d: f64 = 1.0;
    for k in 0..8 {
        let corner = Vec3::new(
            if k & 1 == 0 { b.min.x } else { b.max.x },
            if k & 2 == 0 { b.min.y } else { b.max.y },
            if k & 4 == 0 { b.min.z } else { b.max.z },
        ) - mid;
        // How much nearer the eye than the middle the corner is.
        let toward = if c.ortho { 0.0 } else { -corner.dot(fwd) };
        d = d
            .max(corner.dot(right).abs() / tan_x + toward)
            .max(corner.dot(up).abs() / tan_y + toward);
    }
    // Room for the cube, the plates strip and the words over the view.
    d * 1.12
}

fn inside(poly: &[Pos2], p: Pos2) -> bool {
    let mut sign = 0.0f32;
    for i in 0..poly.len() {
        let (a, b) = (poly[i], poly[(i + 1) % poly.len()]);
        let cross = (b - a).x * (p - a).y - (b - a).y * (p - a).x;
        if cross.abs() < 1e-6 {
            continue;
        }
        if sign == 0.0 {
            sign = cross.signum();
        } else if cross.signum() != sign {
            return false;
        }
    }
    true
}

/// A spot on the cube: a side, an edge or a corner, and the way it faces
/// (pointing out of the cube, each part −1, 0 or 1).
#[derive(Debug, Clone, PartialEq)]
pub struct CubeSpot {
    pub name: String,
    pub dir: [i8; 3],
}

impl CubeSpot {
    /// The view looking at it: (yaw, pitch), as [`Camera::set_view`] takes.
    pub fn view(&self) -> (f64, f64) {
        let d = Vec3::new(
            f64::from(self.dir[0]),
            f64::from(self.dir[1]),
            f64::from(self.dir[2]),
        )
        .normalized();
        let pitch = d.z.asin().to_degrees().clamp(-89.0, 89.0);
        let yaw = if d.x.hypot(d.y) < 1e-9 {
            0.0
        } else {
            d.x.atan2(-d.y).to_degrees()
        };
        (yaw, pitch)
    }
}

/// "Top", "Front Right", "Top Front Right": the sides a spot touches.
fn spot_name(dir: [i8; 3]) -> String {
    let side = |axis: usize, s: i8| {
        SIDES
            .iter()
            .find(|(n, ..)| n[axis] == f64::from(s))
            .map_or("", |s| s.1)
    };
    [2, 1, 0]
        .into_iter()
        .filter(|&a| dir[a] != 0)
        .map(|a| tr(side(a, dir[a])).to_string())
        .collect::<Vec<_>>()
        .join(" ")
}

/// One end of an axis on the view pad: a ball at the side the axis points
/// to (`plus`), a ring at the opposite side.
#[derive(Debug, Clone, Copy)]
struct End {
    axis: usize,
    plus: bool,
    /// Where it shows.
    at: Pos2,
    /// How far behind the pad's middle it lies (negative: in front).
    depth: f64,
}

impl End {
    /// The side it stands for, as a [`CubeSpot`] direction.
    fn dir(&self) -> [i8; 3] {
        let mut d = [0i8; 3];
        d[self.axis] = if self.plus { 1 } else { -1 };
        d
    }

    fn radius(&self) -> f32 {
        if self.plus { BALL } else { RING }
    }
}

/// The six ends as the camera sees them, the farthest first (the order to
/// draw them in: nearer ones cover farther ones).
fn ends(c: &Camera, center: Pos2) -> Vec<End> {
    let (right, up, fwd) = screen_axes(c);
    let mut out = Vec::with_capacity(6);
    for axis in 0..3 {
        for plus in [true, false] {
            let mut d = [0.0; 3];
            d[axis] = if plus { 1.0 } else { -1.0 };
            let w = Vec3::new(d[0], d[1], d[2]);
            out.push(End {
                axis,
                plus,
                at: center + Vec2::new(w.dot(right) as f32, -(w.dot(up)) as f32) * STEM,
                depth: w.dot(fwd),
            });
        }
    }
    out.sort_by(|a, b| b.depth.total_cmp(&a.depth));
    out
}

/// The ball or ring under `p`, the nearest one where they overlap.
fn end_at(c: &Camera, view: egui::Rect, p: Pos2) -> Option<End> {
    ends(c, cube_center(view))
        .into_iter()
        .rev()
        .find(|e| (e.at - p).length() <= e.radius() + REACH)
}

/// The side of the view pad under `p`: a ball (the side its axis points
/// to) or a ring (the opposite side). Edges and corners have no spot on
/// the pad: Shift-drag snaps to them, and agents press them by name.
#[cfg(test)]
pub fn cube_spot_at(c: &Camera, view: egui::Rect, p: Pos2) -> Option<CubeSpot> {
    end_at(c, view, p).map(|e| CubeSpot {
        name: spot_name(e.dir()),
        dir: e.dir(),
    })
}

/// Every way to look at the plate the pad offers: the 6 sides, 12 edges
/// and 8 corners.
fn all_dirs() -> Vec<[i8; 3]> {
    let mut out = Vec::with_capacity(26);
    for z in [1i8, 0, -1] {
        for y in [-1i8, 0, 1] {
            for x in [-1i8, 0, 1] {
                if [x, y, z] != [0, 0, 0] {
                    out.push([x, y, z]);
                }
            }
        }
    }
    // The sides first, as keys 1 to 6 have them.
    out.sort_by_key(|d| d.iter().filter(|&&v| v != 0).count());
    out
}

/// A side's key (1 to 6, as the view menu has them).
fn view_key(dir: [i8; 3]) -> Option<&'static str> {
    Some(match dir {
        [0, 0, 1] => "1",
        [0, 0, -1] => "2",
        [0, -1, 0] => "3",
        [0, 1, 0] => "4",
        [-1, 0, 0] => "5",
        [1, 0, 0] => "6",
        _ => return None,
    })
}

/// What a way of looking is called, for its button: "Look from the top",
/// "Look from top front right".
pub fn view_name(dir: [i8; 3]) -> String {
    let side = match dir {
        [0, 0, 1] => "Look from the top",
        [0, 0, -1] => "Look from the bottom",
        [0, -1, 0] => "Look from the front",
        [0, 1, 0] => "Look from the back",
        [-1, 0, 0] => "Look from the left",
        [1, 0, 0] => "Look from the right",
        _ => {
            return crate::i18n::trf("Look from {}", &[&spot_name(dir).to_lowercase()]);
        }
    };
    tr(side).to_string()
}

/// The way the camera looks from now, if it is one of the pad's 26 (a
/// side, edge or corner), and its name.
pub fn looking_from(c: &Camera) -> Option<CubeSpot> {
    all_dirs().into_iter().find_map(|dir| {
        let spot = CubeSpot {
            name: spot_name(dir),
            dir,
        };
        let (yaw, pitch) = spot.view();
        let same = (c.yaw - yaw + 540.0).rem_euclid(360.0) - 180.0;
        (same.abs() < 0.01 && (c.pitch - pitch).abs() < 0.01).then_some(spot)
    })
}

/// The pad's 26 ways of looking nearest the camera's now: where a
/// Shift-drag snaps to.
fn nearest_dir(c: &Camera) -> [i8; 3] {
    let back = (c.eye() - c.target).normalized();
    let unit =
        |d: [i8; 3]| Vec3::new(f64::from(d[0]), f64::from(d[1]), f64::from(d[2])).normalized();
    all_dirs()
        .into_iter()
        .max_by(|a, b| unit(*a).dot(back).total_cmp(&unit(*b).dot(back)))
        .unwrap_or([0, 0, 1])
}

/// Glide to look from `dir`, as a click on its ball or ring does.
fn look_from(app: &mut App, dir: [i8; 3]) {
    let Some(vp) = &app.viewport else { return };
    let (yaw, pitch) = CubeSpot {
        name: String::new(),
        dir,
    }
    .view();
    let mut to = vp.camera;
    to.set_view(yaw, pitch);
    app.camera_move = Some(CameraMove::new(vp.camera, to));
}

/// Glide to look from the opposite side: half a turn about up.
pub fn turn_around(app: &mut App) {
    let Some(vp) = &app.viewport else { return };
    let mut to = vp.camera;
    to.yaw = (to.yaw + 180.0 + 180.0).rem_euclid(360.0) - 180.0;
    app.camera_move = Some(CameraMove::new(vp.camera, to));
}

/// Draw the view pad in the 3-D view's corner and do what it is asked:
/// a ball or ring looks from its side, a drag on the pad turns the view
/// (Shift snaps to the nearest side, edge or corner when let go), a
/// double-click or the Home chip goes home, the Turn around chip looks
/// from the opposite side, and the lens chip turns perspective on or off.
pub fn view_cube(app: &mut App, ui: &mut egui::Ui, view: egui::Rect) {
    if app.viewport.is_none() {
        return;
    }
    let center = cube_center(view);
    let pad_rect = egui::Rect::from_center_size(center, Vec2::splat(PAD * 2.0));
    // Every way of looking as a named button, for agents and screen
    // readers; under the pad, which takes the pointer's presses itself.
    let cam = app
        .viewport
        .as_ref()
        .map(|vp| vp.camera)
        .unwrap_or_default();
    let shown = ends(&cam, center);
    let mut pressed = None;
    for dir in all_dirs() {
        let rect = shown
            .iter()
            .find(|e| e.dir() == dir)
            // An edge or corner, a hair past the pad: the pad itself is
            // what is under the pointer there.
            .map_or(pad_rect.expand(1.0), |e| {
                egui::Rect::from_center_size(e.at, Vec2::splat(e.radius() * 2.0))
            });
        let r = ui.interact(
            rect,
            ui.scope_id().with(("view_pad_look", dir)),
            egui::Sense::click(),
        );
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, view_name(dir)));
        if r.clicked() {
            pressed = Some(dir);
        }
    }
    let r = ui.interact(
        pad_rect,
        ui.scope_id().with("view_cube"),
        egui::Sense::click_and_drag(),
    );
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tr("View cube")));
    let shift = ui.input(|i| i.modifiers.shift);
    if r.dragged_by(egui::PointerButton::Primary)
        && let Some(vp) = &mut app.viewport
    {
        let d = r.drag_delta();
        vp.camera.orbit(f64::from(d.x), f64::from(d.y));
    }
    if r.drag_stopped() && shift {
        let to = app.viewport.as_ref().map(|vp| nearest_dir(&vp.camera));
        if let Some(dir) = to {
            look_from(app, dir);
        }
    }
    let on_pad = |p: Pos2| (p - center).length() <= PAD;
    let cam = app
        .viewport
        .as_ref()
        .map(|vp| vp.camera)
        .unwrap_or_default();
    let hover = r
        .hover_pos()
        .filter(|&p| !r.dragged() && on_pad(p))
        .and_then(|p| end_at(&cam, view, p));
    if r.dragged() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
    } else if hover.is_some() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    } else if r.hover_pos().is_some_and(on_pad) {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
    }
    if r.clicked() {
        match r.interact_pointer_pos() {
            Some(p) => {
                if let Some(e) = on_pad(p).then(|| end_at(&cam, view, p)).flatten() {
                    pressed = Some(e.dir());
                }
            }
            // A click with no pointer (a screen reader's, or an AI's by the
            // pad's name) looks from the side facing you.
            None => pressed = shown.last().map(End::dir),
        }
    }
    let home = r.double_clicked();
    paint_pad(ui.painter(), &cam, center, hover.map(|e| e.dir()));
    // Its tips only over the disc: the chips at its corners show their own.
    if !r.dragged() && r.hover_pos().is_some_and(on_pad) {
        let tip = match hover {
            Some(e) => Keycap::after(&view_name(e.dir()), view_key(e.dir()).unwrap_or("")),
            None => tr(
                "Drag to turn the view; hold Shift to snap to the nearest side, edge or corner. Double-click for the home view (Option+H)",
            )
            .into(),
        };
        pad_tip(&r, view, tip);
    }
    let ortho = app.viewport.as_ref().is_some_and(|vp| vp.camera.ortho);
    let home = home
        | chip(
            ui,
            view,
            Chip::Home,
            tr("Home view"),
            Keycap::after(tr("Home view"), "Option+H"),
        );
    let turn = chip(
        ui,
        view,
        Chip::TurnAround,
        tr("Turn around"),
        Keycap::after(tr("Turn around: look from the opposite side"), "7"),
    );
    let lens = chip(
        ui,
        view,
        Chip::Lens,
        tr("Perspective or flat"),
        Keycap::after(
            if ortho {
                tr("Flat view, no perspective: click for perspective")
            } else {
                tr("Perspective: click for a flat view")
            },
            "0",
        ),
    );
    if let Some(dir) = pressed {
        look_from(app, dir);
    }
    if turn {
        turn_around(app);
    }
    if lens && let Some(vp) = &mut app.viewport {
        vp.camera.ortho = !vp.camera.ortho;
    }
    if home {
        app.home_view();
    }
}

/// The pad: its disc, the three axes (a ball at the side each points to,
/// a ring at the opposite side, nearer ones over farther ones), and the
/// end `hot` lit.
fn paint_pad(p: &egui::Painter, c: &Camera, center: Pos2, hot: Option<[i8; 3]>) {
    p.circle(
        center,
        PAD,
        color::view_pad(),
        egui::Stroke::new(1.0, color::view_pad_edge()),
    );
    for e in ends(c, center) {
        let lit = hot == Some(e.dir());
        let mut ink = color::AXES[e.axis];
        // A ring behind the pad's middle, dimmed.
        if !e.plus && e.depth > 0.05 {
            ink = ink.gamma_multiply(0.6);
        }
        p.line_segment([center, e.at], egui::Stroke::new(1.6, ink));
        if e.plus {
            let fill = if lit { color::axis_hot() } else { ink };
            p.circle_filled(e.at, BALL, fill);
            p.text(
                e.at,
                egui::Align2::CENTER_CENTER,
                ["X", "Y", "Z"][e.axis],
                egui::FontId::new(9.5, text::semibold()),
                if lit {
                    color::AXES[e.axis]
                } else {
                    color::AXIS_LETTER
                },
            );
        } else if lit {
            p.circle(
                e.at,
                RING,
                color::axis_hot(),
                egui::Stroke::new(1.5, color::axis_hot()),
            );
        } else {
            p.circle(e.at, RING, color::view_pad(), egui::Stroke::new(1.5, ink));
        }
    }
}

/// A round button on the pad's shoulder; whether it was clicked.
/// A tip for the view pad or one of its chips: to the left of the pad and
/// its chips, so it never covers them or the panel beside the view.
fn pad_tip(r: &egui::Response, view: egui::Rect, text: egui::WidgetText) {
    Tooltip::beside_area(r, cube_area(view), egui::RectAlign::LEFT_START, 6.0, |ui| {
        ui.label(text)
    });
}

fn chip(
    ui: &mut egui::Ui,
    view: egui::Rect,
    which: Chip,
    name: &str,
    tip: egui::WidgetText,
) -> bool {
    let rect = chip_rect(view, which);
    let r = ui.interact(
        rect,
        ui.scope_id().with(("view_chip", which as u8)),
        egui::Sense::click(),
    );
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name));
    let hot = r.hovered();
    if hot {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    let p = ui.painter();
    p.circle(
        rect.center(),
        CHIP,
        color::view_chip(),
        egui::Stroke::new(1.0, color::view_chip_edge()),
    );
    let icon = match which {
        Chip::Home => crate::icons::Icon::Home,
        Chip::TurnAround => crate::icons::Icon::TurnAround,
        Chip::Lens => crate::icons::Icon::Projection,
    };
    let ink = if hot {
        color::view_chip_ink_hot()
    } else {
        color::view_chip_ink()
    };
    crate::icons::paint(p, rect.shrink(5.0), icon, ink);
    pad_tip(&r, view, tip);
    r.clicked()
}

/// What a [`view_button`] shows.
pub enum Face<'a> {
    Icon(crate::icons::Icon),
    Text(&'a str),
}

/// A small square button over the 3-D view (the Home button, the layer
/// bar's playback buttons), raised as the panels are so it reads on any
/// model; `name` is what agents and screen readers know it by.
pub fn view_button(
    ui: &mut egui::Ui,
    rect: egui::Rect,
    id: egui::Id,
    face: Face,
    name: &str,
    enabled: bool,
) -> egui::Response {
    let sense = if enabled {
        egui::Sense::click()
    } else {
        egui::Sense::hover()
    };
    let r = ui.interact(rect, id, sense);
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, name));
    let p = ui.painter();
    let fill = if enabled && r.hovered() {
        color::button_hover()
    } else {
        color::panel()
    };
    p.rect(
        rect,
        radius::CONTROL,
        fill,
        egui::Stroke::new(1.0, color::hairline()),
        egui::StrokeKind::Inside,
    );
    let ink = if enabled {
        color::text()
    } else {
        color::muted()
    };
    match face {
        Face::Icon(icon) => {
            // In the icon colour (`docs/icons.md`); greyed when off.
            let ink = if enabled {
                icon.ink_hovered(if r.hovered() { 1.0 } else { 0.0 })
            } else {
                ink
            };
            crate::icons::paint(p, rect.shrink(5.0), icon, ink)
        }
        Face::Text(t) => {
            p.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                t,
                egui::FontId::proportional(text::LABEL_SIZE),
                ink,
            );
        }
    }
    r
}

// ----- move arrows, rotate rings, scale handles ---------------------------

/// What a grip on the selection does when dragged.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GripKind {
    /// Move along a plate axis (the move tool's arrows).
    Move,
    /// Turn about a plate axis (the rotate tool's rings).
    Rotate,
    /// Stretch along the model's own axis (the scale tool's handles).
    Scale,
    /// Slide over the plate, along X and Y at once (the move tool's
    /// square; its `axis` is Z, the plane's normal).
    Plane,
    /// Resize evenly on every axis (the scale tool's middle box; its
    /// `axis` is unused).
    Uniform,
}

/// One grip of the move, rotate or scale tool, on screen: a line from the
/// selection's centre, a ring around it, a square on the plate's plane or
/// a box at its middle.
#[derive(Debug, Clone)]
pub struct Grip {
    pub kind: GripKind,
    pub axis: usize,
    /// The line's two ends, the ring's or the square's points in order
    /// (the first again at the end), or the box's middle.
    pub points: Vec<Pos2>,
    /// Move: points one millimetre along the axis covers. Scale and
    /// Uniform: the handle's length, points. Rotate and Plane: unused.
    pub per_unit: f32,
}

impl AxisDrag {
    /// A move tool drag (an arrow or the square): each object dragged,
    /// with its pose when taken.
    pub fn moving(&self) -> Option<&[(u64, crate::app::Placement)]> {
        matches!(self.kind, GripKind::Move | GripKind::Plane).then_some(&self.start)
    }
}

/// A drag of one grip in progress.
pub struct AxisDrag {
    pub kind: GripKind,
    pub axis: usize,
    start: Vec<(u64, crate::app::Placement)>,
    /// The view it is dragged in, and Plane: the plate point taken and
    /// the height of the plane it slides in (mm).
    view: egui::Rect,
    grab: Vec3,
    /// Plane: how far it went along X and Y, mm.
    pub offset: [f64; 2],
    /// The grip's direction on screen where it was taken (unit), and how
    /// many points along it make one millimetre (move) or the handle's
    /// length (scale).
    dir: Vec2,
    per_unit: f32,
    /// Rotate: where it was taken, the ring's centre on screen, the
    /// pointer's last offset from it, the angle swept round it so far
    /// (radians), and which way round the ring goes on screen (±1).
    from: Pos2,
    centre: Pos2,
    last: Vec2,
    swept: f64,
    spin: f64,
    /// How far it has gone: millimetres (move), degrees (rotate) or the
    /// scale factor (scale).
    pub amount: f64,
}

/// Points around a rotate ring.
const RING_STEPS: usize = 72;

/// The grips of the current tool around the selection. A line pointing
/// (nearly) at the camera gets none: it could not be dragged.
pub fn grips(app: &App, view: egui::Rect) -> Vec<Grip> {
    let kind = match app.tool {
        crate::app::Tool::Move => GripKind::Move,
        crate::app::Tool::Rotate => GripKind::Rotate,
        crate::app::Tool::Scale => GripKind::Scale,
        _ => return Vec::new(),
    };
    let Some(vp) = &app.viewport else {
        return Vec::new();
    };
    let selection = app.selection();
    let mut b = rs_mesh::Aabb::EMPTY;
    for &id in &selection {
        if let Some(o) = app.scene.object(id) {
            b = b.union(o.world_bounds());
        }
    }
    if b.min.x > b.max.x {
        return Vec::new();
    }
    let c = b.center();
    let aspect = f64::from(view.width()) / f64::from(view.height().max(1.0));
    let to_screen = |w: Vec3| {
        vp.camera.project(w, aspect).map(|n| {
            Pos2::new(
                view.left() + (n[0] as f32 + 1.0) / 2.0 * view.width(),
                view.top() + (1.0 - n[1] as f32) / 2.0 * view.height(),
            )
        })
    };
    let Some(o) = to_screen(c) else {
        return Vec::new();
    };
    // The axes: the plate's, or for scaling the first model's own.
    let turn = match kind {
        GripKind::Scale => selection
            .first()
            .and_then(|id| app.placements.get(id))
            .map_or(rs_mesh::Mat4::IDENTITY, |p| crate::app::rotation_zyx(p.rot)),
        _ => rs_mesh::Mat4::IDENTITY,
    };
    let axis_dir = |axis: usize| {
        let mut e = [0.0; 3];
        e[axis] = 1.0;
        turn.transform_vector(Vec3::new(e[0], e[1], e[2]))
    };
    let steps: Vec<(usize, Vec2)> = (0..3)
        .filter_map(|axis| to_screen(c + axis_dir(axis)).map(|one| (axis, one - o)))
        .collect();
    let longest = steps.iter().map(|s| s.1.length()).fold(0.0f32, f32::max);
    if longest < 1e-4 {
        return Vec::new();
    }
    // Just outside the selection on screen, so the arrowheads and rings
    // clear the model, but not smaller than ARROW or wider than the view.
    let reach = (0..8)
        .filter_map(|k| {
            let pick = |bit: usize, lo: f64, hi: f64| if k & bit == 0 { lo } else { hi };
            to_screen(Vec3::new(
                pick(1, b.min.x, b.max.x),
                pick(2, b.min.y, b.max.y),
                pick(4, b.min.z, b.max.z),
            ))
        })
        .map(|p| (p - o).length())
        .fold(0.0f32, f32::max);
    let size = (reach * 1.1)
        .min(0.3 * view.width().min(view.height()))
        .max(ARROW);
    if kind == GripKind::Rotate {
        // Rings as wide on screen as the arrows are long.
        let r = f64::from(size / longest);
        return (0..3)
            .filter_map(|axis| {
                let (u, v) = (axis_dir((axis + 1) % 3), axis_dir((axis + 2) % 3));
                let points = (0..=RING_STEPS)
                    .map(|k| {
                        let t = k as f64 / RING_STEPS as f64 * std::f64::consts::TAU;
                        to_screen(c + (u * t.cos() + v * t.sin()) * r)
                    })
                    .collect::<Option<Vec<_>>>()?;
                Some(Grip {
                    kind,
                    axis,
                    points,
                    per_unit: 0.0,
                })
            })
            .collect();
    }
    // How far from the centre a line can reach before it, its head and its
    // name leave the view (when the centre is in it).
    let inner = view.shrink(4.0);
    let room = |dir: Vec2| {
        if !inner.contains(o) {
            return f32::INFINITY;
        }
        let exit = |d: f32, p: f32, lo: f32, hi: f32| {
            if d > 1e-6 {
                (hi - p) / d
            } else if d < -1e-6 {
                (lo - p) / d
            } else {
                f32::INFINITY
            }
        };
        exit(dir.x, o.x, inner.left(), inner.right()).min(exit(
            dir.y,
            o.y,
            inner.top(),
            inner.bottom(),
        )) - TIP
    };
    let mut out: Vec<Grip> = steps
        .into_iter()
        .filter(|(_, step)| step.length() > 0.2 * longest && step.length() > 1e-4)
        .map(|(axis, step)| {
            let dir = step.normalized();
            let len = size.min(room(dir)).max(ARROW * 0.4);
            Grip {
                kind,
                axis,
                points: vec![o, o + dir * len],
                per_unit: if kind == GripKind::Move {
                    step.length()
                } else {
                    len
                },
            }
        })
        .collect();
    match kind {
        // A square on the plate's plane between the X and Y arrows: drag
        // it to slide the selection over the plate. None seen edge-on.
        GripKind::Move => {
            let s = f64::from(size / longest);
            let (lo, hi) = (0.22 * s, 0.42 * s);
            let points = [(lo, lo), (hi, lo), (hi, hi), (lo, hi), (lo, lo)]
                .into_iter()
                .map(|(a, b)| to_screen(c + axis_dir(0) * a + axis_dir(1) * b))
                .collect::<Option<Vec<_>>>();
            if let Some(points) = points
                && ring_open(&points).abs() > 0.15
            {
                out.push(Grip {
                    kind: GripKind::Plane,
                    axis: 2,
                    points,
                    per_unit: 0.0,
                });
            }
        }
        // A box at the middle: drag it up or right to grow the selection
        // evenly, down or left to shrink it.
        GripKind::Scale => out.push(Grip {
            kind: GripKind::Uniform,
            axis: 0,
            points: vec![o],
            per_unit: size,
        }),
        _ => {}
    }
    out
}

/// Half the scale tool's middle box, points.
const BOX: f32 = 8.0;

fn distance_to_segment(p: Pos2, a: Pos2, b: Pos2) -> f32 {
    let ab = b - a;
    let t = ((p - a).dot(ab) / ab.length_sq().max(1e-6)).clamp(0.0, 1.0);
    (a + ab * t).distance(p)
}

/// The grip under `p`, if any, and the piece of it nearest `p`. A move
/// arrow or scale handle is taken by its head and name too, a ring's grab
/// arrow wins over any other ring crossing it, and the scale tool's box
/// and the move tool's square win over the lines that start under them.
/// Nothing is taken over the view cube and its Home button.
pub fn grip_at(app: &App, view: egui::Rect, p: Pos2) -> Option<(Grip, usize)> {
    if cube_area(view).contains(p) {
        return None;
    }
    let all = grips(app, view);
    let arcs = ring_arcs(&all, view);
    all.into_iter()
        .zip(arcs)
        .filter_map(|(g, arc)| {
            // How near: 0 inside the box or the square.
            let (k, d) = match g.kind {
                GripKind::Uniform => (0, ((p - g.points[0]).abs().max_elem() - BOX).max(0.0)),
                GripKind::Plane if inside(&g.points[..g.points.len() - 1], p) => (0, 0.0),
                _ => g
                    .points
                    .windows(2)
                    .map(|w| {
                        if matches!(g.kind, GripKind::Rotate | GripKind::Plane) {
                            distance_to_segment(p, w[0], w[1])
                        } else {
                            let tip = w[1] + (w[1] - w[0]).normalized() * TIP;
                            distance_to_segment(p, w[0], tip)
                        }
                    })
                    .enumerate()
                    .min_by(|a, b| a.1.total_cmp(&b.1))?,
            };
            let first = arc.is_some_and(|(_, arc)| {
                arc.windows(2)
                    .any(|w| distance_to_segment(p, w[0], w[1]) <= GRAB)
            }) || matches!(g.kind, GripKind::Uniform | GripKind::Plane) && d <= 0.0;
            let reach = if g.kind == GripKind::Plane { 4.0 } else { GRAB };
            (d <= reach || first).then_some((g, k, (!first, d)))
        })
        .min_by(|a, b| a.2.0.cmp(&b.2.0).then(a.2.1.total_cmp(&b.2.1)))
        .map(|(g, k, _)| (g, k))
}

/// A point that takes grip `g` (of [`grips`]) in `view`: on the far part
/// of a line, on a ring where it shows clear of the other grips, inside
/// the square, on the box. `None` when the grip is covered everywhere
/// (by the view cube, say).
pub fn take_point(app: &App, view: egui::Rect, g: &Grip) -> Option<Pos2> {
    let candidates: Vec<Pos2> = match g.kind {
        GripKind::Move | GripKind::Scale => {
            let (a, b) = (g.points[0], g.points[1]);
            (0..=10)
                .map(|k| a + (b - a) * (1.0 - k as f32 * 0.05))
                .collect()
        }
        GripKind::Rotate => g.points.clone(),
        GripKind::Plane | GripKind::Uniform => vec![g.grab_middle()],
    };
    let takes = |p: Pos2| {
        view.shrink(4.0).contains(p)
            && grip_at(app, view, p).is_some_and(|(h, _)| (h.kind, h.axis) == (g.kind, g.axis))
    };
    // In whole points, as agents get it, and clear of the edge of the
    // grip's reach: a point 2 away on any side takes it too.
    let clear = |p: Pos2| {
        [[0.0, 0.0], [2.0, 0.0], [-2.0, 0.0], [0.0, 2.0], [0.0, -2.0]]
            .iter()
            .all(|&[x, y]| takes(p + Vec2::new(x, y)))
    };
    let whole: Vec<Pos2> = candidates.iter().map(|p| p.round()).collect();
    let first = whole.iter().copied().find(|&p| clear(p));
    first.or_else(|| whole.into_iter().find(|&p| takes(p)))
}

impl Grip {
    /// The middle of the square or the box.
    fn grab_middle(&self) -> Pos2 {
        match self.kind {
            GripKind::Plane => ring_centre(&self.points),
            _ => self.points[0],
        }
    }
}

/// The plate point under window point `p` on the level plane at height
/// `z` (mm), as the camera sees it in `view`.
fn on_plane(app: &App, view: egui::Rect, p: Pos2, z: f64) -> Option<Vec3> {
    let vp = app.viewport.as_ref()?;
    let ndc = [
        f64::from((p.x - view.left()) / view.width() * 2.0 - 1.0),
        f64::from(1.0 - (p.y - view.top()) / view.height() * 2.0),
    ];
    let aspect = f64::from(view.width()) / f64::from(view.height().max(1.0));
    let (o, dir) = vp.camera.ray(ndc, aspect);
    if dir.z.abs() < 1e-9 {
        return None;
    }
    let t = (z - o.z) / dir.z;
    (t > 0.0).then(|| o + dir * t)
}

/// Start dragging the grip under `p` (where the button went down);
/// whether there was one.
pub fn start_axis_drag(app: &mut App, view: egui::Rect, p: Pos2) -> bool {
    let Some((g, k)) = grip_at(app, view, p) else {
        return false;
    };
    let (dir, centre) = match g.kind {
        GripKind::Rotate => (Vec2::X, ring_centre(&g.points)),
        // Up and to the right grows it.
        GripKind::Uniform => (Vec2::new(1.0, -1.0).normalized(), g.points[0]),
        GripKind::Plane => (Vec2::X, ring_centre(&g.points)),
        GripKind::Move | GripKind::Scale => {
            let dir = (g.points[k + 1] - g.points[k]).normalized();
            if !(dir.x.is_finite() && dir.y.is_finite()) {
                return false;
            }
            (dir, g.points[0])
        }
    };
    // The square slides in the level plane through the selection's middle.
    let grab = if g.kind == GripKind::Plane {
        let mut b = rs_mesh::Aabb::EMPTY;
        for id in app.selection() {
            if let Some(o) = app.scene.object(id) {
                b = b.union(o.world_bounds());
            }
        }
        match on_plane(app, view, p, b.center().z) {
            Some(hit) => hit,
            None => return false,
        }
    } else {
        Vec3::ZERO
    };
    let open = ring_open(&g.points);
    app.end_drag_gesture();
    app.gesture = app.begin_gesture();
    let start = app
        .selection()
        .into_iter()
        .filter_map(|s| app.placements.get(&s).map(|pl| (s, *pl)))
        .collect();
    app.axis_drag = Some(AxisDrag {
        kind: g.kind,
        axis: g.axis,
        start,
        view,
        grab,
        offset: [0.0; 2],
        dir,
        per_unit: g.per_unit,
        from: p,
        centre,
        last: p - centre,
        swept: 0.0,
        spin: if open < 0.0 { -1.0 } else { 1.0 },
        amount: if matches!(g.kind, GripKind::Scale | GripKind::Uniform) {
            1.0
        } else {
            0.0
        },
    });
    true
}

/// Apply the drag so far (`moved`: pointer travel since the press,
/// points) to the selection. With `snap`, turns go in 15° steps.
pub fn drag_axis(app: &mut App, moved: Vec2, snap: bool) {
    let Some(d) = &app.axis_drag else { return };
    // The square: the plate point under the pointer follows it.
    let slide = if d.kind == GripKind::Plane {
        let Some(now) = on_plane(app, d.view, d.from + moved, d.grab.z) else {
            return;
        };
        [now.x - d.grab.x, now.y - d.grab.y]
    } else {
        [0.0; 2]
    };
    let Some(d) = &mut app.axis_drag else { return };
    let along = if d.kind == GripKind::Rotate {
        // Turn by the angle the pointer sweeps round the centre on screen,
        // as a dial: the same feel at any size, from any side, and with
        // the ring seen edge-on.
        let v = d.from + moved - d.centre;
        if v.length() > 4.0 {
            if d.last.length() > 4.0 {
                let (cross, dot) = (d.last.x * v.y - d.last.y * v.x, d.last.dot(v));
                d.swept += f64::from(cross).atan2(f64::from(dot));
            }
            d.last = v;
        }
        d.swept * d.spin
    } else {
        f64::from(moved.dot(d.dir) / d.per_unit.max(1e-6))
    };
    d.offset = slide;
    let (kind, axis, start) = (d.kind, d.axis, d.start.clone());
    let mut e = [0.0; 3];
    e[axis] = 1.0;
    let turn = match kind {
        GripKind::Rotate => {
            let mut deg = along.to_degrees();
            if snap {
                deg = (deg / 15.0).round() * 15.0;
            }
            rs_mesh::Mat4::rotation(Vec3::new(e[0], e[1], e[2]), deg.to_radians())
        }
        _ => rs_mesh::Mat4::IDENTITY,
    };
    // Scale: the handle's end follows the pointer.
    let factor = (1.0 + along).max(0.01);
    if let Some(d) = &mut app.axis_drag {
        d.amount = match kind {
            GripKind::Move => along,
            GripKind::Rotate if snap => (along.to_degrees() / 15.0).round() * 15.0,
            GripKind::Rotate => along.to_degrees(),
            GripKind::Scale | GripKind::Uniform => factor,
            GripKind::Plane => slide[0].hypot(slide[1]),
        };
    }
    // The box: the whole selection grows or shrinks together, as far as
    // every model stays within the sizes the Object panel allows.
    if kind == GripKind::Uniform {
        let Some((id, from)) = start.first().copied() else {
            return;
        };
        let now = |app: &App| {
            app.placements
                .get(&id)
                .map_or(1.0, |p| p.scale[0] / from.scale[0])
        };
        app.scale_selection(factor / now(app));
        let reached = now(app);
        if let Some(d) = &mut app.axis_drag {
            d.amount = reached;
        }
        return;
    }
    let uniform = app.uniform_scale;
    let first = start.first().copied();
    for (id, from) in start {
        let Some(pl) = app.placements.get_mut(&id) else {
            continue;
        };
        let was = *pl;
        match kind {
            GripKind::Move => {
                pl.pos[axis] = from.pos[axis] + along;
                if axis == 2 {
                    // Lift: nothing goes below the plate.
                    pl.pos[2] = pl.pos[2].max(0.0);
                }
            }
            GripKind::Rotate => {
                pl.rot = crate::app::euler_zyx_deg(&(turn * crate::app::rotation_zyx(from.rot)));
            }
            GripKind::Plane => {
                pl.pos[0] = from.pos[0] + slide[0];
                pl.pos[1] = from.pos[1] + slide[1];
            }
            GripKind::Scale | GripKind::Uniform => {
                let mut next = from.scale;
                for (k, v) in next.iter_mut().enumerate() {
                    if uniform || k == axis {
                        *v *= factor;
                    }
                }
                if next.iter().all(|s| s.abs() > 1e-3 && s.abs() < 100.0) {
                    pl.scale = next;
                }
            }
        }
        // Held still: nothing changes.
        if *pl != was {
            app.apply_placement(id);
        }
    }
    // Moving: how far the first model really went (a lift stops at the
    // plate).
    if kind == GripKind::Move
        && let Some((id, from)) = first
        && let (Some(pl), Some(d)) = (app.placements.get(&id), &mut app.axis_drag)
    {
        d.amount = pl.pos[axis] - from.pos[axis];
    }
}

/// The centre of a ring's points on screen.
fn ring_centre(points: &[Pos2]) -> Pos2 {
    let n = points.len().saturating_sub(1).max(1);
    let sum = points[..n].iter().fold(Vec2::ZERO, |s, p| s + p.to_vec2());
    (sum / n as f32).to_pos2()
}

/// How open a ring looks on screen: its area over that of the circle
/// through its furthest point, 1 seen square on, 0 seen edge-on. Negative
/// when its points go round anticlockwise on screen (turning about its
/// axis by a positive angle moves them along that way).
fn ring_open(points: &[Pos2]) -> f32 {
    let c = ring_centre(points);
    let area: f32 = points
        .windows(2)
        .map(|w| {
            let (a, b) = (w[0] - c, w[1] - c);
            a.x * b.y - a.y * b.x
        })
        .sum::<f32>()
        / 2.0;
    let r = points
        .iter()
        .map(|p| (*p - c).length())
        .fold(0.0f32, f32::max);
    if r < 1.0 {
        0.0
    } else {
        area / (std::f32::consts::PI * r * r)
    }
}

/// For each rotate ring, where to draw its grab arrow (the point and the
/// arc's points), spread apart so the three arrows never sit on one
/// another: the Z ring's furthest out, then each next ring's furthest from
/// the arrows already placed (and from the centre), clear of the other
/// rings, inside `view` where the ring is. `None` for other grips, and for
/// a ring seen (nearly) edge-on: its arrow would fold onto itself; the
/// ring is still taken by its line.
fn ring_arcs(grips: &[Grip], view: egui::Rect) -> Vec<Option<(usize, Vec<Pos2>)>> {
    let span = RING_STEPS / 12;
    let mut placed: Vec<Pos2> = Vec::new();
    let mut out = vec![None; grips.len()];
    let mut order: Vec<usize> = (0..grips.len())
        .filter(|&i| {
            grips[i].kind == GripKind::Rotate
                && grips[i].points.len() > 2
                && ring_open(&grips[i].points).abs() > 0.2
        })
        .collect();
    order.sort_by_key(|&i| std::cmp::Reverse(grips[i].axis));
    for i in order {
        let points = &grips[i].points;
        let n = points.len() - 1;
        let centre = ring_centre(points);
        // Only where the whole arrow is in the view, when the ring is.
        let inside = view.shrink(24.0);
        let seen =
            |k: usize| (0..=2 * span).all(|j| inside.contains(points[(k + n - span + j) % n]));
        let any_seen = (0..n).any(seen);
        // Clear of the other rings' lines too, so no other ring crosses the
        // arrow.
        let others: Vec<Pos2> = (0..grips.len())
            .filter(|&j| j != i && grips[j].kind == GripKind::Rotate)
            .flat_map(|j| grips[j].points.iter().copied())
            .collect();
        let nearest = |p: Pos2, of: &[Pos2]| {
            of.iter()
                .map(|q| (p - *q).length())
                .fold(f32::INFINITY, f32::min)
        };
        let score = |k: usize| {
            let p = points[k];
            let clear = (0..=2 * span)
                .map(|j| nearest(points[(k + n - span + j) % n], &others))
                .fold(f32::INFINITY, f32::min);
            (p - centre).length()
                + clear.min(30.0) * 4.0
                + if placed.is_empty() {
                    0.0
                } else {
                    nearest(p, &placed).min(400.0) * 2.0
                }
        };
        let Some(k) = (0..n)
            .filter(|&k| !any_seen || seen(k))
            .max_by(|&a, &b| score(a).total_cmp(&score(b)))
        else {
            continue;
        };
        let arc: Vec<Pos2> = (0..=2 * span)
            .map(|j| points[(k + n - span + j) % n])
            .collect();
        placed.extend(arc.iter().copied());
        out[i] = Some((k, arc));
    }
    out
}

/// The current tool's grips: arrows, rings or handles in the axis
/// colours, the one being dragged, or else the one under the pointer, lit.
pub fn draw_grips(app: &App, painter: &egui::Painter, view: egui::Rect, hover: Option<Pos2>) {
    let active = app.axis_drag.as_ref().map(|d| (d.kind, d.axis));
    // While dragging, only the grip being dragged is lit; else the one
    // under the pointer, the one a press would take.
    let lit_grip = active.or_else(|| {
        hover
            .and_then(|p| grip_at(app, view, p))
            .map(|(g, _)| (g.kind, g.axis))
    });
    // Axis names and readings in the values' type.
    let font = text::value_style().resolve(&painter.ctx().global_style());
    let edge = color::grip_edge();
    // A line with a dark edge, so it shows on a model of its colour.
    let line = |points: Vec<Pos2>, width: f32, color: egui::Color32| {
        painter.add(egui::Shape::line(
            points.clone(),
            egui::Stroke::new(width + 2.0, edge),
        ));
        painter.add(egui::Shape::line(points, egui::Stroke::new(width, color)));
    };
    // A filled arrowhead with its tip at `tip`, pointing along `dir`.
    let head = |tip: Pos2, dir: Vec2, size: f32, color: egui::Color32| {
        let side = dir.rot90() * (size * 0.55);
        painter.add(egui::Shape::convex_polygon(
            vec![tip, tip - dir * size + side, tip - dir * size - side],
            color,
            egui::Stroke::new(1.0, edge),
        ));
    };
    // The axis name on a plate, readable on the model and either theme.
    let name_at = |at: Pos2, name: &str, color: egui::Color32| {
        let galley = painter.layout_no_wrap(name.to_owned(), font.clone(), color);
        let r = egui::Rect::from_center_size(at, galley.size()).expand(2.0);
        painter.rect_filled(r, radius::BADGE, color::overlay_back());
        painter.galley(r.min + Vec2::splat(2.0), galley, color);
    };
    let all = grips(app, view);
    let arcs = ring_arcs(&all, view);
    let mut reading = None;
    for (g, arc) in all.into_iter().zip(arcs) {
        let lit = Some((g.kind, g.axis)) == lit_grip;
        let color = if lit {
            color::axis_hot()
        } else {
            color::AXES[g.axis]
        };
        let name = ["X", "Y", "Z"][g.axis];
        let label_at;
        if g.kind == GripKind::Rotate {
            line(g.points.clone(), if lit { 3.5 } else { 2.5 }, color);
            // A thick, curved two-headed arrow to grab, with the axis name;
            // a ring seen edge-on has its name at its line's end.
            let centre = ring_centre(&g.points);
            let k = if let Some((k, arc)) = arc {
                line(arc.clone(), 6.0, color);
                for (end, before) in [(arc[arc.len() - 1], arc[arc.len() - 2]), (arc[0], arc[1])] {
                    let dir = (end - before).normalized();
                    if dir.x.is_finite() && dir.y.is_finite() {
                        head(end + dir * 9.0, dir, 12.0, color);
                    }
                }
                k
            } else {
                (0..g.points.len())
                    .filter(|&k| view.contains(g.points[k]))
                    .max_by(|&a, &b| {
                        (g.points[a] - centre)
                            .length()
                            .total_cmp(&(g.points[b] - centre).length())
                    })
                    .unwrap_or(0)
            };
            let out = (g.points[k] - centre).normalized();
            label_at = g.points[k]
                + if out.x.is_finite() {
                    out * 18.0
                } else {
                    Vec2::X * 18.0
                };
            name_at(label_at, name, color);
        } else if g.kind == GripKind::Plane {
            // A see-through square in the plate's plane, edged in Z's
            // colour (the axis it stays square to).
            let corners = g.points[..g.points.len() - 1].to_vec();
            painter.add(egui::Shape::convex_polygon(
                corners,
                color.gamma_multiply(if lit { 0.75 } else { 0.4 }),
                egui::Stroke::NONE,
            ));
            line(g.points.clone(), if lit { 2.5 } else { 1.5 }, color);
            label_at = ring_centre(&g.points);
        } else if g.kind == GripKind::Uniform {
            let color = if lit {
                color::axis_hot()
            } else {
                color::overlay_text()
            };
            let half = if lit { BOX + 1.5 } else { BOX };
            painter.rect(
                egui::Rect::from_center_size(g.points[0], Vec2::splat(half * 2.0)),
                2.0,
                color,
                egui::Stroke::new(1.5, edge),
                egui::StrokeKind::Outside,
            );
            label_at = g.points[0] + Vec2::new(0.0, -BOX - 14.0);
        } else {
            let (from, to) = (g.points[0], g.points[1]);
            line(vec![from, to], if lit { 4.5 } else { 3.5 }, color);
            let dir = (to - from).normalized();
            if g.kind == GripKind::Move {
                head(to + dir * 16.0, dir, 16.0, color);
            } else {
                painter.rect(
                    egui::Rect::from_center_size(to, Vec2::splat(11.0)),
                    1.0,
                    color,
                    egui::Stroke::new(1.0, edge),
                    egui::StrokeKind::Outside,
                );
            }
            label_at = to + dir * 26.0;
            name_at(label_at, name, color);
        }
        if let Some(d) = app
            .axis_drag
            .as_ref()
            .filter(|d| d.axis == g.axis && d.kind == g.kind)
        {
            let text = match d.kind {
                GripKind::Move => format!("{:+.2} mm", d.amount),
                GripKind::Plane => format!("X {:+.2}  Y {:+.2} mm", d.offset[0], d.offset[1]),
                GripKind::Rotate => format!("{:+.1}°", d.amount),
                GripKind::Scale | GripKind::Uniform => format!("{:.0} %", d.amount * 100.0),
            };
            reading = Some((label_at, text, d.kind == GripKind::Rotate));
        }
    }
    // While dragging: how far, beside the grip being dragged, over every
    // grip and inside the view. Turning: a line from the centre to the
    // pointer, the dial being turned.
    if let Some((at, text, turning)) = reading {
        if turning && let (Some(d), Some(p)) = (app.axis_drag.as_ref(), hover) {
            painter.line_segment(
                [d.centre, p],
                egui::Stroke::new(1.0, color::overlay_text().gamma_multiply(0.6)),
            );
        }
        let galley = theme::painted_figures(painter, &text, None, color::overlay_text());
        let size = galley.size() + Vec2::splat(6.0);
        let inner = view.shrink(4.0);
        let min = (at + Vec2::new(-size.x / 2.0, 12.0))
            .clamp(inner.min, (inner.max - size).max(inner.min));
        let r = egui::Rect::from_min_size(min, size);
        painter.rect_filled(r, radius::BADGE, color::overlay_back());
        painter.galley(r.min + Vec2::splat(3.0), galley, color::overlay_text());
    }
}

// ----- wireframe ----------------------------------------------------------

/// The edges of `mesh`, each once, as line pieces.
pub fn edges(mesh: &Mesh) -> Mesh {
    let mut seen = std::collections::HashSet::new();
    let mut positions = Vec::new();
    for t in &mesh.triangles {
        for k in 0..3 {
            let (a, b) = (t[k], t[(k + 1) % 3]);
            if seen.insert((a.min(b), a.max(b))) {
                positions.push(mesh.positions[a as usize]);
                positions.push(mesh.positions[b as usize]);
            }
        }
    }
    Mesh::new(positions, Vec::new())
}

/// Wireframes of shown meshes, kept while their mesh lives.
#[derive(Default)]
pub struct Wires(std::collections::HashMap<usize, (Arc<Mesh>, Arc<Mesh>)>);

impl Wires {
    pub fn of(&mut self, mesh: &Arc<Mesh>) -> Arc<Mesh> {
        let key = Arc::as_ptr(mesh) as usize;
        if let Some((m, w)) = self.0.get(&key)
            && Arc::ptr_eq(m, mesh)
        {
            return w.clone();
        }
        let w = Arc::new(edges(mesh));
        self.0.insert(key, (mesh.clone(), w.clone()));
        w
    }

    /// Forget wireframes of meshes no longer shown.
    pub fn retain(&mut self, shown: &[Arc<Mesh>]) {
        let keep: std::collections::HashSet<usize> =
            shown.iter().map(|m| Arc::as_ptr(m) as usize).collect();
        self.0.retain(|k, _| keep.contains(k));
    }
}

// ----- scene info ---------------------------------------------------------

/// A summary of the plate: models, triangles, volumes, supports and size.
pub fn scene_info(app: &mut App) -> Vec<String> {
    let ids: Vec<(u64, ObjectKind, bool)> = app
        .scene
        .objects
        .iter()
        .map(|o| (o.id, o.kind, o.visible))
        .collect();
    let (mut models, mut hidden, mut triangles) = (0, 0, 0usize);
    let (mut model_mm3, mut support_mm3) = (0.0, 0.0);
    for (id, kind, visible) in ids {
        let Some(r) = app.mesh_report(id) else {
            continue;
        };
        let scale = app
            .scene
            .object(id)
            .map_or(1.0, |o| o.transform.det3().abs());
        let mm3 = r.signed_volume.abs() * scale;
        match kind {
            ObjectKind::Model => {
                models += 1;
                hidden += usize::from(!visible);
                triangles += r.triangles;
                model_mm3 += mm3;
            }
            ObjectKind::Support | ObjectKind::Raft => support_mm3 += mm3,
            ObjectKind::Hole => {}
        }
    }
    let mut lines = vec![
        format!(
            "{models} model{}{}",
            if models == 1 { "" } else { "s" },
            if hidden > 0 {
                crate::i18n::trf(" ({} hidden)", &[&hidden])
            } else {
                String::new()
            }
        ),
        format!("{} triangles", group_thousands(triangles)),
        crate::i18n::trf("Models {} ml", &[&format!("{:.2}", model_mm3 / 1000.0)]),
        format!(
            "{} supports · {:.2} ml",
            app.scene.supports.len(),
            support_mm3 / 1000.0
        ),
    ];
    let b = app.scene.bounds();
    if b.min.x <= b.max.x && b.max.x.is_finite() {
        let s = b.max - b.min;
        lines.push(crate::units::size([s.x, s.y, s.z], 1));
    }
    lines
}

fn group_thousands(n: usize) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, ch) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// From the starting angle the Z ball stands up and the X ball is to
    /// the right; every ball and ring is taken where it shows (or a nearer
    /// one over it); from the top the middle is the Z ball. The pad's 26
    /// ways of looking are named once each, and looking along one, it is
    /// the one reported and the one a Shift-drag snaps to.
    #[test]
    fn the_pad_shows_each_axis_and_takes_its_ball_or_ring() {
        let c = Camera::default();
        let view = egui::Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0));
        let center = cube_center(view);
        let shown = ends(&c, center);
        let at = |axis: usize, plus: bool| {
            shown
                .iter()
                .find(|e| e.axis == axis && e.plus == plus)
                .unwrap()
                .at
        };
        assert!(at(2, true).y < center.y - 20.0, "Z stands up");
        assert!(at(0, true).x > center.x + 10.0, "X to the right");
        for e in &shown {
            let hit = end_at(&c, view, e.at).expect("taken where it shows");
            assert!(
                hit.dir() == e.dir() || hit.depth < e.depth,
                "{e:?} under {hit:?}"
            );
        }
        let mut top = c;
        top.set_view(0.0, 89.0);
        let hit = cube_spot_at(&top, view, center).unwrap();
        assert_eq!((hit.dir, hit.view().1), ([0, 0, 1], 89.0));

        let dirs = all_dirs();
        assert_eq!(dirs.len(), 26);
        let names: std::collections::HashSet<String> = dirs.iter().map(|&d| view_name(d)).collect();
        assert_eq!(names.len(), 26, "{names:?}");
        for d in dirs {
            let (yaw, pitch) = CubeSpot {
                name: String::new(),
                dir: d,
            }
            .view();
            let mut cam = c;
            cam.set_view(yaw, pitch);
            assert_eq!(looking_from(&cam).map(|s| s.dir), Some(d));
            assert_eq!(nearest_dir(&cam), d);
        }
        assert!(
            looking_from(&c).is_none(),
            "the starting angle is none of them"
        );
    }

    #[test]
    fn edges_are_listed_once() {
        let m = rs_mesh::cuboid(Vec3::ZERO, Vec3::new(1.0, 1.0, 1.0));
        // A box split into 12 triangles has 18 distinct edges.
        assert_eq!(edges(&m).positions.len(), 36);
    }

    use crate::app::Tool;
    use crate::ui_tests::Harness;
    use eframe::egui::{Event, Modifiers, PointerButton};

    /// Press at `from`, move to `to` in steps, and say how far the grip
    /// went before letting go.
    fn drag_grip(h: &mut Harness, from: Pos2, to: Pos2) -> Option<f64> {
        h.step(vec![Event::PointerMoved(from)]);
        let button = |pos, pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        h.step(vec![button(from, true)]);
        for k in 1..=8 {
            h.step(vec![Event::PointerMoved(
                from + (to - from) * (k as f32 / 8.0),
            )]);
        }
        let amount = h.app.axis_drag.as_ref().map(|d| d.amount);
        h.step(vec![button(to, false)]);
        h.step(Vec::new());
        amount
    }

    /// A rotate ring turns by the angle the pointer sweeps round the
    /// centre, the same from every side: about 14° for a 60-point push
    /// across a ring 250 points wide, never hundreds, also seen edge-on
    /// (front and top views), and the Z arrow seen from the top turns Z
    /// even where the edge-on X ring crosses it.
    #[test]
    fn rings_turn_alike_from_every_side() {
        let mut h = Harness::new();
        let id = h.add_block([20.0, 20.0, 20.0]);
        h.app.tool = Tool::Rotate;
        for (yaw, pitch) in [(-30.0, 28.0), (0.0, 89.0), (0.0, 0.0)] {
            h.look_at_models();
            h.app.viewport.as_mut().unwrap().camera.set_view(yaw, pitch);
            h.step(Vec::new());
            let view = h.app.view_rect.unwrap();
            let all = grips(&h.app, view);
            let arcs = ring_arcs(&all, view);
            assert_eq!(all.len(), 3);
            for (g, arc) in all.iter().zip(&arcs) {
                let c = ring_centre(&g.points);
                // The grab arrow's middle, or for a ring seen edge-on (no
                // arrow) its line, part way out; push it 60 points round.
                let far = g
                    .points
                    .iter()
                    .map(|p| (*p - c).length())
                    .fold(0.0, f32::max);
                let grab = arc.as_ref().map_or_else(
                    || {
                        let off = |p: &Pos2| ((*p - c).length() - 0.6 * far).abs();
                        *g.points
                            .iter()
                            .min_by(|a, b| off(a).total_cmp(&off(b)))
                            .unwrap()
                    },
                    |(_, arc)| arc[arc.len() / 2],
                );
                let radius = (grab - c).length();
                let amount = drag_grip(&mut h, grab, grab + (grab - c).normalized().rot90() * 60.0)
                    .unwrap_or_else(|| panic!("view {yaw},{pitch}: ring {} not taken", g.axis));
                let rot = h.app.placements[&id].rot;
                let want = f64::from(60.0 / radius).to_degrees();
                assert!(
                    amount.abs() > want * 0.7 && amount.abs() < want * 1.3,
                    "view {yaw},{pitch} ring {}: {amount}° for ~{want}°",
                    g.axis
                );
                for (k, r) in rot.iter().enumerate() {
                    assert_eq!(
                        k == g.axis,
                        r.abs() > 1.0,
                        "view {yaw},{pitch} ring {}: {rot:?}",
                        g.axis
                    );
                }
                h.app.undo();
            }
            // Seen edge-on, a ring has no grab arrow (it would fold onto
            // itself) but is still taken by its line.
            let edge_on = all.iter().zip(&arcs).filter(|(_, a)| a.is_none()).count();
            assert_eq!(
                edge_on,
                if pitch == 28.0 { 0 } else { 2 },
                "view {yaw},{pitch}"
            );
        }
    }

    /// A move arrow is taken by its head and its name as well as its
    /// line, stays inside the view (head and name too) with the model at
    /// the view's edge, and a lift dragged below the plate reads what it
    /// really did.
    #[test]
    fn arrows_are_taken_by_their_heads_and_stay_in_view() {
        let mut h = Harness::new();
        let id = h.add_block([20.0, 20.0, 20.0]);
        h.look_at_models();
        h.app.tool = Tool::Move;
        h.step(Vec::new());
        let view = h.app.view_rect.unwrap();
        let arrows = |app: &App| {
            grips(app, view)
                .into_iter()
                .filter(|g| g.kind == GripKind::Move)
        };
        for g in arrows(&h.app) {
            let (from, to) = (g.points[0], g.points[1]);
            let dir = (to - from).normalized();
            for past in [14.0, 26.0] {
                let hit = grip_at(&h.app, view, to + dir * past).map(|(o, _)| o.axis);
                assert_eq!(hit, Some(g.axis), "{past} points past the end");
            }
        }
        // Down along Z from the plate: no lower than the plate, and the
        // reading says so.
        let z = arrows(&h.app).find(|g| g.axis == 2).unwrap();
        let grab = z.points[1];
        let amount = drag_grip(&mut h, grab, grab + Vec2::new(0.0, 80.0)).unwrap();
        assert_eq!(h.app.placements[&id].pos[2], 0.0);
        assert!(amount.abs() < 1e-9, "{amount}");

        // The model at the left edge: every arrow, head and name in view.
        let cam = &mut h.app.viewport.as_mut().unwrap().camera;
        cam.pan(
            -0.45 * f64::from(view.width()),
            0.0,
            f64::from(view.height()),
        );
        h.step(Vec::new());
        let all: Vec<_> = arrows(&h.app).collect();
        assert_eq!(all.len(), 3);
        for g in all {
            let (from, to) = (g.points[0], g.points[1]);
            assert!(
                view.contains(to + (to - from).normalized() * TIP),
                "{:?}",
                g.points
            );
        }
    }

    #[test]
    fn thousands_are_grouped() {
        assert_eq!(group_thousands(0), "0");
        assert_eq!(group_thousands(999), "999");
        assert_eq!(group_thousands(1234567), "1,234,567");
    }
}
