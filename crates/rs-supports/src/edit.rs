//! Editing one support (make vertical ⌥V, straight ⌥S, pillar ⌥P and
//! recalculate ⌥R, and the bend points the skeleton editor moves). Each
//! returns the changed support with its id, kind,
//! object and extra fields kept; braces (supports with both parent ids)
//! come back unchanged.

use rs_mesh::{Bvh, Mesh, Vec3};
use rs_scene::support::TipSettings;
use rs_scene::{ParametricSupport, SupportSettings};

use crate::build::{BuildOptions, support_axis};
use crate::layers::Candidate;
use crate::place::place_tip;
use crate::preset::support_at;

fn is_brace(s: &ParametricSupport) -> bool {
    s.parent_tip_id.is_some() && s.parent_base_id.is_some()
}

fn v(p: [f64; 3]) -> Vec3 {
    Vec3::new(p[0], p[1], p[2])
}

/// `new` with `old`'s identity, own settings (none stays none) and flags
/// cleared.
fn keep(old: &ParametricSupport, mut new: ParametricSupport) -> ParametricSupport {
    new.id = old.id.clone();
    new.kind = old.kind;
    new.object_id_tip = old.object_id_tip.clone();
    new.extra = old.extra.clone();
    new.settings = old.settings.clone();
    // The tip stays where it was: inside a cavity or not.
    new.in_fill = old.in_fill;
    new.straight = false;
    new.vertical = false;
    new
}

fn settings_or<'a>(s: &'a ParametricSupport, options: &'a BuildOptions) -> &'a SupportSettings {
    s.settings.as_ref().unwrap_or(&options.fallback)
}

/// Make vertical: keep the tip and its cone, drop the shaft straight down
/// from the tip join to the plate — or onto the model if the model is in
/// the way. A branch leaves its parent.
pub fn make_vertical(
    s: &ParametricSupport,
    model: &Mesh,
    bvh: &Bvh,
    options: &BuildOptions,
) -> ParametricSupport {
    if is_brace(s) {
        return s.clone();
    }
    let mut out = keep(
        s,
        support_at(
            s.tip,
            s.tip_normal,
            s.object_id_tip.clone(),
            settings_or(s, options).clone(),
            model,
            bvh,
        ),
    );
    out.vertical = true;
    out
}

/// Make a pillar: the contact cone points straight down and the support
/// is one vertical column under the tip, to the plate or onto the model
/// below.
pub fn make_pillar(
    s: &ParametricSupport,
    model: &Mesh,
    bvh: &Bvh,
    options: &BuildOptions,
) -> ParametricSupport {
    if is_brace(s) {
        return s.clone();
    }
    let mut out = keep(
        s,
        support_at(
            s.tip,
            [0.0, 0.0, -1.0],
            s.object_id_tip.clone(),
            settings_or(s, options).clone(),
            model,
            bvh,
        ),
    );
    out.straight = true;
    out
}

/// Make straight: the contact cone turns to point at the base join, so
/// tip and shaft form one straight line; the base stays where it is (and
/// on its parent, for a branch). The support gets its own settings with
/// the tip following that direction (`angle` 100).
pub fn make_straight(s: &ParametricSupport, options: &BuildOptions) -> ParametricSupport {
    if is_brace(s) {
        return s.clone();
    }
    let axis = support_axis(s, options);
    let dir = (axis.base_join - axis.tip).normalized();
    let mut out = s.clone();
    if dir != Vec3::ZERO {
        out.tip_normal = [dir.x, dir.y, dir.z];
    }
    let mut settings = settings_or(s, options).clone();
    if let Some(t) = settings.tip.as_mut() {
        t.angle = 100.0;
    }
    out.settings = Some(settings);
    out.straight = true;
    out.vertical = false;
    out
}

/// The least height between a support's two bend points, mm.
pub const MIN_JOIN_GAP_MM: f64 = 0.2;

/// Bounds of a contact cone's (or foot's) length when its bend point is
/// moved, mm.
pub const BEND_LENGTH_MM: std::ops::RangeInclusive<f64> = 1.0..=30.0;

/// `s`'s settings as its own: missing parts filled from the fallback, so
/// changing one part keeps how the rest is built.
fn own_settings(s: &ParametricSupport, options: &BuildOptions) -> SupportSettings {
    let f = &options.fallback;
    let mut out = settings_or(s, options).clone();
    let fill = |part: &mut Option<TipSettings>, from: &Option<TipSettings>| {
        if part.is_none() {
            *part = Some(from.clone().unwrap_or_default());
        }
    };
    fill(&mut out.tip, &f.tip);
    fill(&mut out.base_tip, &f.base_tip);
    if out.base.is_none() {
        out.base = Some(f.base.clone().unwrap_or_default());
    }
    out
}

/// A cone from `from` toward `to` as a direction and a length within
/// [`BEND_LENGTH_MM`], or None when they meet.
fn cone(from: Vec3, to: Vec3) -> Option<([f64; 3], f64)> {
    let d = to - from;
    let len = d.length();
    if len < 1e-6 {
        return None;
    }
    let n = d * (1.0 / len);
    Some((
        [n.x, n.y, n.z],
        len.clamp(*BEND_LENGTH_MM.start(), *BEND_LENGTH_MM.end()),
    ))
}

/// Bend the support at its tip join, the point where the contact cone
/// meets the shaft: the cone runs from the tip toward `join` (as long as
/// that, within [`BEND_LENGTH_MM`]), no higher than the tip and at least
/// [`MIN_JOIN_GAP_MM`] over the base's bend. None for braces and minis,
/// whose cones aim at their other end.
pub fn move_tip_join(
    s: &ParametricSupport,
    join: Vec3,
    options: &BuildOptions,
) -> Option<ParametricSupport> {
    if is_brace(s) || s.mini {
        return None;
    }
    let axis = support_axis(s, options);
    let tip = v(s.tip);
    let floor = axis.base_join.z + MIN_JOIN_GAP_MM;
    let mut join = join;
    join.z = join.z.min(tip.z).max(floor.min(tip.z));
    let (normal, length) = cone(tip, join)?;
    let mut settings = own_settings(s, options);
    if let Some(t) = settings.tip.as_mut() {
        t.length = length;
        t.angle = 100.0;
    }
    let mut out = s.clone();
    out.tip_normal = normal;
    out.settings = Some(settings);
    out.straight = false;
    out.vertical = false;
    out.auto = false;
    Some(out)
}

/// Move the support's base join, where the shaft meets its base: on the
/// plate only up or down (the join cone's height; move the base itself to
/// go sideways), on a model the foot runs from the base toward `join`.
/// Kept at least [`MIN_JOIN_GAP_MM`] under the tip join. None for braces,
/// minis and branches, whose base sits where its parent puts it.
pub fn move_base_join(
    s: &ParametricSupport,
    join: Vec3,
    options: &BuildOptions,
) -> Option<ParametricSupport> {
    if is_brace(s) || s.mini || s.parent_base_id.is_some() {
        return None;
    }
    let axis = support_axis(s, options);
    let top = axis.tip_join.z - MIN_JOIN_GAP_MM;
    let mut settings = own_settings(s, options);
    let mut out = s.clone();
    if s.base_on_model {
        let base = v(s.base);
        let mut join = join;
        join.z = join.z.max(base.z).min(top.max(base.z));
        let (normal, length) = cone(base, join)?;
        if let Some(t) = settings.base_tip.as_mut() {
            t.length = length;
            t.angle = 100.0;
        }
        out.base_normal = normal;
    } else if let Some(b) = settings.base.as_mut() {
        let low = b.join_diameter / 2.0;
        b.join_length = join.z.min(top).max(low);
    }
    out.settings = Some(settings);
    out.vertical = false;
    out.auto = false;
    Some(out)
}

/// Recalculate: place the support again from its tip and surface normal,
/// as automatic supports do (cone along the normal, else straight down,
/// else tipped 30°, else a mini support to the model below). If none of
/// those fits it is made vertical. A branch leaves its parent.
pub fn recalculate(
    s: &ParametricSupport,
    model: &Mesh,
    bvh: &Bvh,
    options: &BuildOptions,
) -> ParametricSupport {
    if is_brace(s) {
        return s.clone();
    }
    let n = v(s.tip_normal).normalized();
    let c = Candidate {
        point: v(s.tip),
        normal: if n == Vec3::ZERO { -Vec3::Z } else { n },
        down: (-n.z).clamp(0.0, 1.0),
    };
    match place_tip(
        c,
        s.object_id_tip.clone(),
        settings_or(s, options),
        model,
        bvh,
        None,
        None,
    ) {
        Some(new) => keep(s, new),
        None => make_vertical(s, model, bvh, options),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::SupportPreset;
    use rs_mesh::cuboid;

    #[test]
    fn edits() {
        // A slab 10 mm up, and a block under part of it.
        let mut m = cuboid(Vec3::new(-10.0, -10.0, 10.0), Vec3::new(10.0, 10.0, 12.0));
        m.append(&cuboid(
            Vec3::new(4.0, -10.0, 0.0),
            Vec3::new(10.0, 10.0, 3.0),
        ));
        let bvh = Bvh::build(&m);
        let o = BuildOptions::default();
        let n = [0.6, 0.0, -0.8];
        let mut s = support_at(
            [0.0, 0.0, 10.0],
            n,
            Some("o".into()),
            SupportPreset::Medium.settings(),
            &m,
            &bvh,
        );
        s.id = "s1".into();
        // Leaning tip: tip join 3 mm along the normal, at x = 1.8.
        let axis = support_axis(&s, &o);
        assert!((axis.tip_join.x - 1.8).abs() < 1e-9);
        // Moved by hand somewhere else, then made vertical: under the join.
        s.base = [-4.0, 2.0, 0.0];
        let vert = make_vertical(&s, &m, &bvh, &o);
        assert_eq!(vert.id, "s1");
        assert!(vert.vertical && !vert.base_on_model);
        assert!((vert.base[0] - 1.8).abs() < 1e-9 && vert.base[1].abs() < 1e-9);
        assert_eq!(vert.tip_normal, s.tip_normal);
        // Pillar: straight under the tip, cone pointing down.
        let pil = make_pillar(&s, &m, &bvh, &o);
        assert!(pil.straight && pil.base[0].abs() < 1e-9 && pil.tip_normal == [0.0, 0.0, -1.0]);
        // Straight: the cone points at the (unchanged) base join.
        let st = make_straight(&s, &o);
        assert_eq!(st.base, s.base);
        let ax = support_axis(&st, &o);
        let a = (ax.tip_join - ax.tip).normalized();
        let b = (ax.base_join - ax.tip).normalized();
        assert!((a - b).length() < 1e-9, "{a:?} {b:?}");
        assert_eq!(
            st.settings.as_ref().unwrap().tip.as_ref().unwrap().angle,
            100.0
        );
        // Recalculate: where support_at put it (x = 1.8) its base disc
        // would run into the block, so it leans clear of it.
        let re = recalculate(&s, &m, &bvh, &o);
        let r = s.settings.as_ref().unwrap().base.as_ref().unwrap().diameter / 2.0;
        assert!(!re.base_on_model && re.base[0] + r < 4.0, "{re:?}");
        // Over the block the drop lands on it.
        let mut over = s.clone();
        over.tip = [6.0, 0.0, 10.0];
        let re = recalculate(&over, &m, &bvh, &o);
        assert!(
            re.base_on_model && (re.base[2] - 3.0).abs() < 1e-9,
            "{re:?}"
        );
        // Braces are left alone.
        let mut brace = s.clone();
        brace.parent_tip_id = Some("a".into());
        brace.parent_base_id = Some("b".into());
        assert_eq!(make_vertical(&brace, &m, &bvh, &o), brace);
        assert_eq!(make_straight(&brace, &o), brace);
        assert!(move_tip_join(&brace, Vec3::ZERO, &o).is_none());
    }

    #[test]
    fn bend_points_move() {
        let m = cuboid(Vec3::new(-10.0, -10.0, 10.0), Vec3::new(10.0, 10.0, 12.0));
        let bvh = Bvh::build(&m);
        let o = BuildOptions::default();
        let s = support_at(
            [0.0, 0.0, 10.0],
            [0.0, 0.0, -1.0],
            Some("o".into()),
            SupportPreset::Medium.settings(),
            &m,
            &bvh,
        );
        // The tip join goes where it is dragged: the cone leans to it.
        let want = Vec3::new(2.0, 1.0, 7.0);
        let bent = move_tip_join(&s, want, &o).unwrap();
        let ax = support_axis(&bent, &o);
        assert!((ax.tip_join - want).length() < 1e-9, "{:?}", ax.tip_join);
        assert!(!bent.auto && bent.tip == s.tip && bent.base == s.base);
        // Not above the tip, and not longer than the longest cone.
        let ax = support_axis(
            &move_tip_join(&s, Vec3::new(0.0, 50.0, 30.0), &o).unwrap(),
            &o,
        );
        assert!(ax.tip_join.z <= 10.0 + 1e-9);
        assert!(((ax.tip_join - v(s.tip)).length() - 30.0).abs() < 1e-9);

        // The base join of a plate support goes up and down only, under
        // the tip join.
        let raised = move_base_join(&bent, Vec3::new(9.0, 9.0, 4.0), &o).unwrap();
        let ax = support_axis(&raised, &o);
        assert!((ax.base_join.z - 4.0).abs() < 1e-9, "{:?}", ax.base_join);
        assert_eq!(raised.base, bent.base);
        let ax = support_axis(
            &move_base_join(&bent, Vec3::new(0.0, 0.0, 50.0), &o).unwrap(),
            &o,
        );
        assert!(
            (ax.base_join.z - (7.0 - MIN_JOIN_GAP_MM)).abs() < 1e-9,
            "{ax:?}"
        );
        // Then the tip join cannot drop below it.
        let ax = support_axis(
            &move_tip_join(&raised, Vec3::new(0.0, 0.0, 1.0), &o).unwrap(),
            &o,
        );
        assert!(
            (ax.tip_join.z - (4.0 + MIN_JOIN_GAP_MM)).abs() < 1e-9,
            "{ax:?}"
        );
        // A branch's base is its parent's to place.
        let mut branch = s.clone();
        branch.parent_base_id = Some("p".into());
        assert!(move_base_join(&branch, want, &o).is_none());
    }
}
