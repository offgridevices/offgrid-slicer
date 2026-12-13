//! Copy one support's or drain hole's settings and paste them onto others
//! (from the right-click menu): the shape of a support (tip, body, base),
//! or a hole's diameter, depth and shape.

use crate::i18n::tr;
use std::sync::Arc;

use rs_scene::{ObjectKind, SupportSettings};

use crate::app::App;

/// What makes a drain hole: as it was cut, from its shape.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HoleSettings {
    pub diameter_mm: f64,
    /// From the model's surface inward.
    pub depth_mm: f64,
    /// Sides of the hole's outline (4: square).
    pub sides: u32,
}

/// The settings of a drain hole's mesh; `None` for other hole shapes
/// (peg sockets, plugs).
pub fn hole_settings(mesh: &rs_mesh::Mesh) -> Option<HoleSettings> {
    let a = rs_hollow::hole_axis(mesh)?;
    Some(HoleSettings {
        diameter_mm: 2.0 * a.radius,
        depth_mm: (a.end - a.start).length() - rs_hollow::HOLE_OUTSIDE_MARGIN_MM,
        sides: ((mesh.positions.len() - 2) / 2) as u32,
    })
}

/// The last copied settings.
#[derive(Default)]
pub struct Copied {
    pub support: Option<SupportSettings>,
    pub hole: Option<HoleSettings>,
}

/// Copy support `i`'s settings.
pub fn copy_support(app: &mut App, i: usize) {
    let Some(s) = app.scene.supports.get(i) else {
        return;
    };
    app.copied.support = Some(
        s.settings
            .clone()
            .unwrap_or_else(|| app.supports.settings.clone()),
    );
    app.message = Some((
        tr("Copied the support's settings: right-click others to paste them").into(),
        false,
    ));
}

/// Copy hole `id`'s settings.
pub fn copy_hole(app: &mut App, id: u64) {
    match app
        .scene
        .object(id)
        .and_then(|o| hole_settings(&o.world_mesh()))
    {
        Some(h) => {
            app.copied.hole = Some(h);
            app.message = Some((
                crate::i18n::trf(
                    "Copied the hole: {} mm wide, {} mm deep",
                    &[
                        &format!("{:.1}", h.diameter_mm),
                        &format!("{:.1}", h.depth_mm),
                    ],
                ),
                false,
            ));
        }
        None => app.message = Some((tr("This hole has no settings to copy").into(), true)),
    }
}

/// Give hole `id` (or every drain hole of its model, with `all`) the
/// copied settings, keeping where each is and which way it points.
pub fn paste_hole(app: &mut App, id: u64, all: bool) {
    let Some(h) = app.copied.hole else {
        return;
    };
    let targets: Vec<u64> = match app.scene.attached.get(&id) {
        Some(&model) if all => app.children_of(model),
        _ => vec![id],
    };
    let fresh: Vec<(u64, rs_mesh::Mesh)> = targets
        .into_iter()
        .filter_map(|t| Some((t, reshaped(app, t, h)?)))
        .collect();
    if fresh.is_empty() {
        app.message = Some((tr("No drain hole to paste onto").into(), true));
        return;
    }
    app.checkpoint();
    let n = fresh.len();
    for (t, mesh) in fresh {
        if let Some(o) = app.scene.object_mut(t) {
            o.mesh = Arc::new(mesh);
        }
    }
    app.changed();
    app.message = Some((crate::i18n::trf("Changed {} drain hole(s)", &[&n]), false));
}

/// Give drain hole `id` the settings `h`, where it is and pointing as it
/// does (no undo step of its own); whether it changed.
pub fn reshape_hole(app: &mut App, id: u64, h: HoleSettings) -> bool {
    let Some(mesh) = reshaped(app, id, h) else {
        return false;
    };
    let Some(o) = app.scene.object_mut(id) else {
        return false;
    };
    o.mesh = Arc::new(mesh);
    app.changed();
    true
}

/// Drain hole `id`'s mesh remade with the settings `h` (in millimetres
/// on the plate, whatever the model's scale).
fn reshaped(app: &App, id: u64, h: HoleSettings) -> Option<rs_mesh::Mesh> {
    let o = app
        .scene
        .object(id)
        .filter(|o| o.kind == ObjectKind::Hole)?;
    let a = rs_hollow::hole_axis(&o.world_mesh())?;
    let w = (a.end - a.start).normalized();
    let at = a.start + w * rs_hollow::HOLE_OUTSIDE_MARGIN_MM;
    drain_hole_at(o, at, w, h)
}

/// A drain hole with the settings `h` entering at `at` (on the plate)
/// along `inward`, in hole object `o`'s own coordinates.
pub fn drain_hole_at(
    o: &rs_scene::SceneObject,
    at: rs_mesh::Vec3,
    inward: rs_mesh::Vec3,
    h: HoleSettings,
) -> Option<rs_mesh::Mesh> {
    let back = o.transform.inverse_affine()?;
    let mesh = rs_hollow::drain_hole(at, inward, h.diameter_mm, h.depth_mm, h.sides);
    (!mesh.triangles.is_empty()).then(|| mesh.transformed(&back))
}

/// Keep hole object `o` a round drain hole after its transform changed
/// (its model was stretched unevenly): if it was one as `was` (on the
/// plate, before) and is no longer, make it round again, as wide as it
/// was, along where its ends now are.
pub fn keep_round(o: &mut rs_scene::SceneObject, was: &rs_mesh::Mesh) {
    if o.kind != ObjectKind::Hole {
        return;
    }
    let Some(before) = rs_hollow::hole_axis(was) else {
        return;
    };
    let now = o.world_mesh();
    if rs_hollow::hole_axis(&now).is_some() {
        return;
    }
    let n = ((was.positions.len() - 2) / 2) as u32;
    let k = was.positions.len() - 2;
    let at = |m: &rs_mesh::Mesh, i: usize| {
        let p = m.positions[i];
        rs_mesh::Vec3::new(f64::from(p[0]), f64::from(p[1]), f64::from(p[2]))
    };
    // Where its ends are now (the end centres are the last two vertices).
    let (start, end) = (at(&now, k), at(&now, k + 1));
    let w = (end - start).normalized();
    if w == rs_mesh::Vec3::ZERO {
        return;
    }
    let h = HoleSettings {
        diameter_mm: 2.0 * before.radius,
        depth_mm: (end - start).length() - rs_hollow::HOLE_OUTSIDE_MARGIN_MM,
        sides: n,
    };
    if let Some(m) = drain_hole_at(o, start + w * rs_hollow::HOLE_OUTSIDE_MARGIN_MM, w, h) {
        o.mesh = Arc::new(m);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rs_mesh::Vec3;

    #[test]
    fn a_drain_hole_gives_back_its_settings() {
        let m = rs_hollow::drain_hole(
            Vec3::new(1.0, 2.0, 3.0),
            Vec3::new(0.0, 0.6, -0.8),
            2.5,
            4.0,
            4,
        );
        let h = hole_settings(&m).unwrap();
        assert!((h.diameter_mm - 2.5).abs() < 1e-5);
        assert!((h.depth_mm - 4.0).abs() < 1e-5);
        assert_eq!(h.sides, 4);
        let cube = rs_mesh::cuboid(Vec3::ZERO, Vec3::new(1.0, 1.0, 1.0));
        assert_eq!(hole_settings(&cube), None);
    }
}
