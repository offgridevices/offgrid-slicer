//! The support grid: the points where supports stand when automatic
//! supports snap to a grid, and where "Add support grid" puts one under
//! each flat underside. One spacing serves both. Each model has its own
//! grid, through the middle of its footprint, so a model gets the same
//! supports wherever it stands. The grid shows as lines on the plate
//! under each model in the 3-D view while its spacing (or the grid's
//! button) is under the pointer or being edited, so a change to it is
//! seen at once.
use std::sync::Arc;

use rs_mesh::{Mat4, Mesh};

use crate::app::{App, Screen};
use crate::ui_kit::tokens::color;
use crate::viewport::DrawItem;
use rs_scene::ObjectKind;

/// Lifted this far above the plate, so the lines are not lost in it, mm.
const LIFT_MM: f32 = 0.02;

/// Whether the grid shows.
#[derive(Default)]
pub struct PlateGrid {
    /// The spacing or the grid's button was looked at or edited this
    /// frame (cleared each frame by [`frame_done`]).
    peek: bool,
    /// The same, last frame: what the 3-D view shows this frame.
    shown_peek: bool,
}

/// Note that the grid's spacing or button `r` is hovered, focused or
/// dragged: the grid shows meanwhile.
pub fn peek(grid: &mut PlateGrid, r: &eframe::egui::Response) {
    if r.hovered() || r.has_focus() || r.dragged() {
        grid.peek = true;
    }
}

/// End of the panel's frame: what was peeked at shows next frame.
pub fn frame_done(app: &mut App) {
    let g = &mut app.supports.plate_grid;
    g.shown_peek = g.peek;
    g.peek = false;
}

/// The grid's spacing when it shows in the 3-D view, mm.
pub fn shown(app: &App) -> Option<f64> {
    (app.screen == Screen::Prepare && app.supports.plate_grid.shown_peek)
        .then_some(app.supports.auto.grid_mm)
}

/// The grid's lines to draw, if it shows: under each model on the plate.
pub fn draw_item(app: &mut App) -> Option<DrawItem> {
    let spacing = shown(app)?;
    let mut mesh = Mesh::new(Vec::new(), Vec::new());
    for o in &app.scene.objects {
        if !o.visible || o.kind != ObjectKind::Model {
            continue;
        }
        let b = o.mesh.bounds_transformed(&o.transform);
        let c = b.center();
        let lo = [b.min.x - spacing, b.min.y - spacing];
        let hi = [b.max.x + spacing, b.max.y + spacing];
        mesh.positions
            .extend(lines(spacing, [c.x, c.y], lo, hi).positions);
    }
    Some(DrawItem {
        mesh: Arc::new(mesh),
        transform: Mat4::IDENTITY,
        color: color::support_grid(),
        unlit: true,
        ignore_clip: true,
        lines: true,
        tint_overhangs: false,
        casts_shadow: false,
        marks_outside: false,
    })
}

/// Grid lines through `origin` and every `spacing` from it, within the
/// box from `lo` to `hi`: as line pieces, pairs of points.
pub fn lines(spacing: f64, origin: [f64; 2], lo: [f64; 2], hi: [f64; 2]) -> Mesh {
    let mut positions = Vec::new();
    let ok = spacing > 0.0 && origin.iter().chain(&lo).chain(&hi).all(|v| v.is_finite());
    if ok {
        for axis in 0..2 {
            let first = ((lo[axis] - origin[axis]) / spacing).ceil() as i64;
            let last = ((hi[axis] - origin[axis]) / spacing).floor() as i64;
            let (from, to) = (lo[1 - axis] as f32, hi[1 - axis] as f32);
            for i in first..=last {
                let at = (origin[axis] + i as f64 * spacing) as f32;
                let (a, b) = if axis == 0 {
                    ([at, from, LIFT_MM], [at, to, LIFT_MM])
                } else {
                    ([from, at, LIFT_MM], [to, at, LIFT_MM])
                };
                positions.push(a);
                positions.push(b);
            }
        }
    }
    Mesh::new(positions, Vec::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_run_through_the_origin_every_spacing() {
        let m = lines(5.0, [1.5, -2.0], [-9.0, -8.0], [12.0, 4.0]);
        // x = -8.5..=11.5 (5 lines) and y = -7..=3 (3 lines), two points
        // each.
        assert_eq!(m.positions.len(), 2 * (5 + 3));
        for p in m.positions.chunks(2) {
            let (a, b) = (p[0], p[1]);
            let along_y = a[0] == b[0];
            let at = if along_y { a[0] - 1.5 } else { a[1] + 2.0 };
            assert!((at / 5.0 - (at / 5.0).round()).abs() < 1e-5, "{at}");
        }
        assert!(
            lines(0.0, [0.0; 2], [-5.0; 2], [5.0; 2])
                .positions
                .is_empty()
        );
    }
}
