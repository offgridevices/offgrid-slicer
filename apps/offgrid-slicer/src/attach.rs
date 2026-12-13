//! Attach one model onto another (orientation on an object): click a point
//! on the model to move, then a point on another model. The first is turned
//! so the two surfaces face each other and moved so the points meet.

use rs_mesh::{Mat4, Vec3};
use rs_scene::ObjectKind;

use crate::app::{App, Tool, align_to_down, euler_zyx_deg, inv_transpose, rotation_zyx};
use crate::i18n::tr;

/// The first click: the model to move, and where it was clicked and the
/// surface's outward direction there, in the model's own coordinates (so
/// they hold if it is moved before the second click).
#[derive(Debug, Clone, Copy)]
pub struct From {
    pub id: u64,
    point: Vec3,
    normal: Vec3,
}

impl From {
    /// The point and outward direction where the model is now.
    fn world(&self, app: &App) -> Option<(Vec3, Vec3)> {
        let t = app.scene.object(self.id)?.transform;
        let inv = t.inverse_affine()?;
        Some((
            t.transform_point(self.point),
            inv_transpose(&inv, self.normal).normalized(),
        ))
    }
}

/// Start the tool (from the panel, the menu or an agent).
pub fn start(app: &mut App) {
    app.attach_from = None;
    app.tool = Tool::Attach;
}

/// The hint shown while the tool is on.
pub fn hint(app: &App) -> &'static str {
    if app.attach_from.is_some() {
        "Now click where it should go on another model (Esc to cancel)"
    } else {
        "Click the point of the model that should touch another model"
    }
}

/// A click on model `id` at world point `p` with outward normal `n`.
pub fn click(app: &mut App, id: u64, p: Vec3, n: Vec3) {
    let id = app.scene.attached.get(&id).copied().unwrap_or(id);
    let Some(o) = app.scene.object(id).filter(|o| o.kind == ObjectKind::Model) else {
        return;
    };
    let transform: Mat4 = o.transform;
    match app.attach_from {
        Some(f) if f.id == id => {
            app.message = Some((tr("Click a point on another model").into(), true));
        }
        Some(f) if app.scene.object(f.id).is_some() => attach(app, f, p, n),
        _ => {
            let Some(inv) = transform.inverse_affine() else {
                return;
            };
            app.click_select(id, false);
            app.attach_from = Some(From {
                id,
                point: inv.transform_point(p),
                // World to model: the transpose of the placement.
                normal: inv_transpose(&transform, n).normalized(),
            });
        }
    }
}

/// Turn and move `from`'s model so its point meets `to` and the surfaces
/// face each other.
fn attach(app: &mut App, from: From, to: Vec3, to_normal: Vec3) {
    let (Some(mut pl), Some((_, normal))) =
        (app.placements.get(&from.id).copied(), from.world(app))
    else {
        return;
    };
    // The clicked surface straight down, then straight down to against the
    // target surface.
    let Some(down_to_target) = align_to_down(-to_normal.normalized()).inverse_affine() else {
        return;
    };
    let turn = down_to_target * align_to_down(normal);
    app.checkpoint();
    pl.rot = euler_zyx_deg(&(turn * rotation_zyx(pl.rot)));
    app.placements.insert(from.id, pl);
    app.apply_placement(from.id);
    // Where the clicked point is now, and the move that puts it on `to`.
    let Some((moved, _)) = from.world(app) else {
        return;
    };
    let d = to - moved;
    pl.pos = [pl.pos[0] + d.x, pl.pos[1] + d.y, pl.pos[2] + d.z];
    app.placements.insert(from.id, pl);
    app.apply_placement(from.id);
    app.changed();
    app.attach_from = None;
    app.tool = Tool::Select;
    let name = app
        .scene
        .object(from.id)
        .map_or_else(String::new, |o| o.name.clone());
    app.message = Some((crate::i18n::trf("Attached {}", &[&name]), false));
}
