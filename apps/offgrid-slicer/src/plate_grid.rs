//! The plate grid: the points on the plate where supports stand when
//! automatic supports snap to a grid, and where "Add support grid" puts
//! one under each flat underside. One spacing serves both. The grid shows
//! as lines on the plate in the 3-D view while snapping is on, and while
//! its spacing (or the grid's button) is under the pointer or being
//! edited, so a change to it is seen at once.

use std::sync::Arc;

use rs_mesh::{Mat4, Mesh};

use crate::app::{App, Screen};
use crate::ui_kit::tokens::color;
use crate::viewport::DrawItem;

/// Lifted this far above the plate, so the lines are not lost in it, mm.
const LIFT_MM: f32 = 0.02;

/// The grid's lines, made again only when the spacing or the plate
/// changes.
#[derive(Default)]
pub struct PlateGrid {
    lines: Option<(Key, Arc<Mesh>)>,
    /// The spacing or the grid's button was looked at or edited this
    /// frame (cleared each frame by [`frame_done`]).
    peek: bool,
    /// The same, last frame: what the 3-D view shows this frame.
    shown_peek: bool,
}

#[derive(Clone, Copy, PartialEq)]
struct Key {
    spacing: u64,
    plate: [u64; 2],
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
    let wanted = app.supports.auto.snap_grid || app.supports.plate_grid.shown_peek;
    (app.screen == Screen::Prepare && wanted).then_some(app.supports.auto.grid_mm)
}

/// The grid's lines to draw, if it shows.
pub fn draw_item(app: &mut App) -> Option<DrawItem> {
    let spacing = shown(app)?;
    let plate = [app.printer.size_x_mm, app.printer.size_y_mm];
    let key = Key {
        spacing: spacing.to_bits(),
        plate: plate.map(f64::to_bits),
    };
    let cached = app
        .supports
        .plate_grid
        .lines
        .as_ref()
        .filter(|(k, _)| *k == key)
        .map(|(_, m)| m.clone());
    let mesh = match cached {
        Some(m) => m,
        None => {
            let m = Arc::new(lines(spacing, plate));
            app.supports.plate_grid.lines = Some((key, m.clone()));
            m
        }
    };
    Some(DrawItem {
        mesh,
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

/// Grid lines across a plate `plate` mm (centred on the origin), through
/// every multiple of `spacing` as the snapping counts them: as line
/// pieces, pairs of points.
pub fn lines(spacing: f64, plate: [f64; 2]) -> Mesh {
    let mut positions = Vec::new();
    if spacing > 0.0 && plate.iter().all(|p| p.is_finite() && *p > 0.0) {
        let half = plate.map(|p| p / 2.0);
        for axis in 0..2 {
            let n = (half[axis] / spacing).floor() as i64;
            let other = half[1 - axis] as f32;
            for i in -n..=n {
                let at = (i as f64 * spacing) as f32;
                let (a, b) = if axis == 0 {
                    ([at, -other, LIFT_MM], [at, other, LIFT_MM])
                } else {
                    ([-other, at, LIFT_MM], [other, at, LIFT_MM])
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
    fn lines_fall_on_multiples_of_the_spacing() {
        let m = lines(5.0, [22.0, 12.0]);
        // x = -10..=10 (5 lines) and y = -5..=5 (3 lines), two points each.
        assert_eq!(m.positions.len(), 2 * (5 + 3));
        for p in m.positions.chunks(2) {
            let (a, b) = (p[0], p[1]);
            let along_y = a[0] == b[0];
            let at = if along_y { a[0] } else { a[1] };
            assert!((at / 5.0 - (at / 5.0).round()).abs() < 1e-6, "{at}");
        }
        assert!(lines(0.0, [10.0, 10.0]).positions.is_empty());
    }
}
