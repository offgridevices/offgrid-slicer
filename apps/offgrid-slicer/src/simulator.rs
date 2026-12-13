//! Print simulator: the Export view turned over as
//! on the printer, the part printed so far hanging from the build plate,
//! with the screen, the vat of resin and the printer around it at the
//! current layer, and how long the print has run to that layer.
//!
//! In model coordinates the build plate stays at z = 0 and the screen is at
//! the top of the current layer; the camera turns over so that is down.

use std::sync::Arc;

use rs_mesh::{Mat4, Mesh, Vec3, cuboid};

use crate::app::{App, Screen};
use crate::ui_kit::tokens::color;
use crate::viewport::DrawItem;

/// Build plate thickness, mm.
const PLATE_MM: f64 = 6.0;
/// Screen glass thickness, mm.
const SCREEN_MM: f64 = 2.0;
/// Vat wall height, thickness and its margin around the screen, mm.
const VAT_WALL_MM: f64 = 45.0;
const VAT_THICK_MM: f64 = 3.0;
const VAT_MARGIN_MM: f64 = 10.0;
/// Resin depth in the vat, mm.
const RESIN_MM: f64 = 12.0;
/// Printer base under the screen: height and margin, mm.
const BASE_MM: f64 = 60.0;
const BASE_MARGIN_MM: f64 = 30.0;
/// Z rail behind the vat: width and depth, mm; it rises this far over the
/// highest plate position.
const RAIL_MM: [f64; 2] = [30.0, 20.0];
const RAIL_ABOVE_MM: f64 = 40.0;

/// The printer's parts for one plate size, built once.
pub struct Parts {
    size: [f64; 3],
    /// Fixed to the build plate (z = 0 and up the arm).
    plate: Arc<Mesh>,
    /// Placed relative to the screen: moved to the layer height.
    screen: Arc<Mesh>,
    vat: Arc<Mesh>,
    resin: Arc<Mesh>,
    body: Arc<Mesh>,
}

fn join(parts: &[Mesh]) -> Mesh {
    let mut out = Mesh::default();
    for p in parts {
        out.append(p);
    }
    out
}

fn bx(lo: [f64; 3], hi: [f64; 3]) -> Mesh {
    cuboid(
        Vec3::new(lo[0], lo[1], lo[2]),
        Vec3::new(hi[0], hi[1], hi[2]),
    )
}

impl Parts {
    pub fn new(size: [f64; 3]) -> Self {
        let (hx, hy, z) = (size[0] / 2.0, size[1] / 2.0, size[2]);
        // The plate, and an arm from its back edge to the rail.
        let rail_y = hy + VAT_MARGIN_MM + VAT_THICK_MM + 6.0;
        let plate = join(&[
            bx([-hx, -hy, -PLATE_MM], [hx, hy, 0.0]),
            bx(
                [-RAIL_MM[0] / 2.0, hy - 10.0, -PLATE_MM - 24.0],
                [RAIL_MM[0] / 2.0, rail_y, -PLATE_MM],
            ),
        ]);
        let screen = bx([-hx, -hy, 0.0], [hx, hy, SCREEN_MM]);
        // Vat walls rise from the screen (towards -z here).
        let (vx, vy) = (hx + VAT_MARGIN_MM, hy + VAT_MARGIN_MM);
        let t = VAT_THICK_MM;
        let w = -VAT_WALL_MM;
        let vat = join(&[
            bx([-vx - t, -vy - t, w], [vx + t, -vy, 0.0]),
            bx([-vx - t, vy, w], [vx + t, vy + t, 0.0]),
            bx([-vx - t, -vy, w], [-vx, vy, 0.0]),
            bx([vx, -vy, w], [vx + t, vy, 0.0]),
        ]);
        let resin = bx([-vx, -vy, -RESIN_MM], [vx, vy, 0.0]);
        // Base under the screen, and the rail from it to above the plate's
        // highest position.
        let (bxh, byh) = (hx + BASE_MARGIN_MM, hy + BASE_MARGIN_MM);
        let body = join(&[
            bx([-bxh, -byh, SCREEN_MM], [bxh, byh, SCREEN_MM + BASE_MM]),
            bx(
                [-RAIL_MM[0] / 2.0, rail_y, -z - RAIL_ABOVE_MM],
                [RAIL_MM[0] / 2.0, rail_y + RAIL_MM[1], SCREEN_MM],
            ),
        ]);
        Self {
            size,
            plate: Arc::new(plate),
            screen: Arc::new(screen),
            vat: Arc::new(vat),
            resin: Arc::new(resin),
            body: Arc::new(body),
        }
    }
}

/// The simulator is showing: switched on, on the Preview step, with slices.
pub fn active(app: &App) -> bool {
    app.simulator
        && app.screen == Screen::Preview
        && crate::panels::current_slice(app).is_some_and(|s| !s.layers.is_empty())
}

/// Top of the current layer, mm.
pub fn height_mm(app: &App) -> f64 {
    app.sliced
        .as_ref()
        .and_then(|s| {
            s.layers
                .get(app.layer.min(s.layers.len().saturating_sub(1)))
        })
        .map_or(0.0, |l| l.top_z_mm)
}

/// The printer parts to draw at the current layer (none when inactive).
pub fn items(app: &mut App) -> Vec<DrawItem> {
    if !active(app) {
        return Vec::new();
    }
    let size = [
        app.printer.size_x_mm,
        app.printer.size_y_mm,
        app.printer.size_z_mm,
    ];
    if app.sim_parts.as_ref().is_none_or(|p| p.size != size) {
        app.sim_parts = Some(Parts::new(size));
    }
    let h = height_mm(app);
    let Some(p) = &app.sim_parts else {
        return Vec::new();
    };
    let at = Mat4::translation(Vec3::new(0.0, 0.0, h));
    let item = |mesh: &Arc<Mesh>, transform: Mat4, color: [f32; 4]| DrawItem {
        mesh: mesh.clone(),
        transform,
        color,
        unlit: false,
        ignore_clip: true,
        lines: false,
        tint_overhangs: false,
        casts_shadow: false,
        marks_outside: false,
    };
    // Opaque parts first, see-through ones last.
    vec![
        item(&p.screen, at, color::SIM_SCREEN),
        item(&p.body, at, color::SIM_BODY),
        item(&p.plate, Mat4::IDENTITY, color::SIM_PLATE),
        item(&p.resin, at, color::SIM_RESIN),
        item(&p.vat, at, color::SIM_VAT),
    ]
}

/// Point the camera between the build plate and the screen, turned over
/// and seen a little from above.
pub fn frame(app: &mut App) {
    let h = height_mm(app);
    let size = app.printer.size_x_mm.max(app.printer.size_y_mm);
    if let Some(vp) = &mut app.viewport {
        vp.camera.target = Vec3::new(0.0, 0.0, h / 2.0);
        vp.camera.yaw = -30.0;
        vp.camera.pitch = 22.0;
        vp.camera.distance = (size * 1.5).clamp(150.0, 900.0);
    }
}

/// Seconds the print has run when the current layer is done, from the
/// resin's per-layer times scaled to the sliced total.
pub fn elapsed_s(app: &App) -> Option<f64> {
    let s = app.sliced.as_ref()?;
    let n = s.layers.len();
    if n == 0 {
        return None;
    }
    let upto = app.layer.min(n - 1);
    let times: Vec<f64> = (0..n)
        .map(|i| rs_core::time::layer_time_ms(&app.resin, i as u32))
        .collect();
    let total: f64 = times.iter().sum();
    if total <= 0.0 {
        return None;
    }
    let done: f64 = times[..=upto].iter().sum();
    Some(f64::from(s.print_time_s) * done / total)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The screen meets the layer, the vat rises from it towards the plate,
    /// and the rail reaches past the plate's highest position.
    #[test]
    fn parts_sit_where_the_printer_has_them() {
        let p = Parts::new([218.88, 122.88, 220.0]);
        let s = p.screen.bounds();
        assert!(s.min.z.abs() < 1e-9 && (s.max.z - SCREEN_MM).abs() < 1e-9);
        assert!((s.max.x - 109.44).abs() < 1e-3);
        let v = p.vat.bounds();
        assert!((v.min.z + VAT_WALL_MM).abs() < 1e-3 && v.max.z.abs() < 1e-9);
        assert!(v.max.x > s.max.x + VAT_MARGIN_MM);
        let plate = p.plate.bounds();
        assert!(plate.max.z.abs() < 1e-9 && plate.min.z < -PLATE_MM);
        let b = p.body.bounds();
        assert!(b.min.z <= -220.0 - RAIL_ABOVE_MM + 1e-3);
        assert!((b.max.z - SCREEN_MM - BASE_MM).abs() < 1e-3);
    }
}
