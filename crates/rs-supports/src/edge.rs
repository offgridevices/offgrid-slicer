//! Supports at the plate's edge: a contact cone leaning out past the edge
//! is turned down just enough that its wide end, where the shaft starts,
//! stays over the plate.

use rs_mesh::{Bvh, Mesh, Vec3};
use rs_scene::ParametricSupport;

use crate::place::{
    DEFAULT_MAX_LEAN_DEG, blend_down, clear_cone, route_to_plate, support_fits, tip_settings,
};
use crate::preset::{support_at, tip_join};

/// How much further down a cone is turned, each try, when the least turn
/// has no room: shares of what is left to straight down.
const FURTHER: [f64; 5] = [0.0, 0.25, 0.5, 0.75, 1.0];

/// `s`, just placed at its tip, with its contact cone turned toward
/// straight down when the cone's wide end (the tip join) lies further out
/// than both the edge of a `plate_mm` plate and its own tip: turned no
/// more than brings the join that far in and gives the support room. (The
/// plate given is the one feet stand on, inside the real one by a raft's
/// margin, so a tip may lie between the two; its shaft then starts no
/// further out than it.) The cone
/// then leans less from straight down than it did; its shaft drops or
/// leans (at most `max_lean_deg`) to the plate as for any other tip. `s`
/// as it is when its join is that far in, the plate's size is not known,
/// it does not stand on the plate, or no such turn has room.
pub(crate) fn keep_join_on_plate(
    s: ParametricSupport,
    model: &Mesh,
    bvh: &Bvh,
    max_lean_deg: Option<f64>,
    plate_mm: Option<[f64; 2]>,
) -> ParametricSupport {
    let (Some([w, h]), Some(settings)) = (plate_mm, s.settings.clone()) else {
        return s;
    };
    if s.mini || s.base_on_model {
        return s;
    }
    let cone = tip_settings(&settings);
    let tip = Vec3::new(s.tip[0], s.tip[1], s.tip[2]);
    let normal = Vec3::new(s.tip_normal[0], s.tip_normal[1], s.tip_normal[2]).normalized();
    let (x, y) = ((w / 2.0).max(tip.x.abs()), (h / 2.0).max(tip.y.abs()));
    let over = |p: Vec3| p.x.abs() <= x && p.y.abs() <= y;
    let turned = |share: f64| (normal + (-Vec3::Z - normal) * share).normalized();
    let on = |share: f64| over(tip_join(tip, turned(share), &cone));
    if on(0.0) {
        return s;
    }
    // The least turn, between the normal and straight down.
    let (mut out, mut least) = (0.0, 1.0);
    for _ in 0..30 {
        let mid = (out + least) / 2.0;
        if on(mid) {
            least = mid;
        } else {
            out = mid;
        }
    }
    let lean = max_lean_deg.unwrap_or(DEFAULT_MAX_LEAN_DEG);
    FURTHER
        .iter()
        .map(|f| turned(least + (1.0 - least) * f))
        .filter(|&n| {
            let dir = blend_down(n, cone.angle);
            clear_cone(bvh, tip, dir, cone.length, cone.diameter / 2.0)
        })
        .find_map(|n| {
            let t = support_at(
                s.tip,
                [n.x, n.y, n.z],
                s.object_id_tip.clone(),
                settings.clone(),
                model,
                bvh,
            );
            if !t.base_on_model && support_fits(&t, bvh, plate_mm) {
                return Some(t);
            }
            route_to_plate(&t, bvh, lean, plate_mm)
        })
        .unwrap_or(s)
}

#[cfg(test)]
mod tests {
    use rs_mesh::cuboid;
    use rs_mesh::shapes::sphere;

    use super::*;
    use crate::layers::Candidate;
    use crate::place::{place_tip, place_tip_freely};
    use crate::{BuildOptions, SupportPreset, support_axis};

    const PLATE: [f64; 2] = [60.0, 60.0];
    const LEAN: Option<f64> = Some(DEFAULT_MAX_LEAN_DEG);

    fn join(s: &ParametricSupport) -> Vec3 {
        support_axis(s, &BuildOptions::default()).tip_join
    }

    fn lean_deg(s: &ParametricSupport) -> f64 {
        let a = support_axis(s, &BuildOptions::default());
        let cone = (a.tip_join - a.tip).normalized();
        (-cone.z).clamp(-1.0, 1.0).acos().to_degrees()
    }

    fn at(point: Vec3, normal: Vec3) -> Candidate {
        Candidate {
            point,
            normal: normal.normalized(),
            down: -normal.normalized().z,
        }
    }

    /// A tip just inside the plate's front edge whose cone leans out past
    /// it: turned down so the shaft starts right at the edge, no further.
    #[test]
    fn a_cone_leaning_off_the_plate_is_turned_onto_it() {
        let m = cuboid(Vec3::new(-10.0, -29.8, 20.0), Vec3::new(10.0, 0.0, 22.0));
        let bvh = Bvh::build(&m);
        let s = SupportPreset::Medium.settings();
        let c = at(Vec3::new(0.0, -29.5, 20.0), Vec3::new(0.0, -0.6, -0.8));
        let free = place_tip(c, None, &s, &m, &bvh, LEAN, None).unwrap();
        assert!(join(&free).y < -30.5, "{:?}", join(&free));
        let kept = place_tip(c, None, &s, &m, &bvh, LEAN, Some(PLATE)).unwrap();
        let y = join(&kept).y;
        assert!(
            (-30.0..-29.99).contains(&y),
            "turned too little or too far: {y}"
        );
        assert_eq!(kept.tip, free.tip);
        assert!(lean_deg(&kept) < lean_deg(&free));
        assert!(!kept.base_on_model && support_fits(&kept, &bvh, Some(PLATE)));
        // Feet kept further in (for a raft) than the tip: the shaft starts
        // right under the tip's edge.
        let feet = Some([60.0, 58.0]);
        let kept = place_tip(c, None, &s, &m, &bvh, LEAN, feet).unwrap();
        let y = join(&kept).y;
        assert!((-29.5..-29.49).contains(&y), "{y}");
        assert!(support_fits(&kept, &bvh, feet));
    }

    /// All over the underside of a ball standing at the plate's edge: a
    /// support whose shaft starts over the plate is exactly the one placed
    /// before, and every one changed starts over the plate, clear of the
    /// model, leaning less.
    #[test]
    fn only_supports_leaning_off_the_plate_change() {
        let mut m = sphere(15.0, 48);
        for p in &mut m.positions {
            // Made standing on the ground: its centre 20 mm up.
            p[1] -= 14.9;
            p[2] += 5.0;
        }
        let centre = Vec3::new(0.0, -14.9, 20.0);
        let bvh = Bvh::build(&m);
        let s = SupportPreset::Medium.settings();
        let over = |p: Vec3| p.x.abs() <= 30.0 && p.y.abs() <= 30.0;
        let (mut same, mut turned) = (0, 0);
        for down in [5.0f64, 20.0, 35.0, 50.0, 65.0, 80.0] {
            for k in 0..24 {
                let (t, a) = (down.to_radians(), f64::from(k) * 15f64.to_radians());
                let n = Vec3::new(t.sin() * a.cos(), t.sin() * a.sin(), -t.cos());
                let Some(h) = bvh.ray_cast(centre + n * 20.0, -n, 20.0) else {
                    continue;
                };
                let c = at(h.point, n);
                let was = place_tip_freely(c, None, &s, &m, &bvh, LEAN, Some(PLATE));
                let now = place_tip(c, None, &s, &m, &bvh, LEAN, Some(PLATE));
                let (Some(was), Some(now)) = (&was, &now) else {
                    assert_eq!(was, now);
                    continue;
                };
                if over(join(was)) {
                    assert_eq!(was, now);
                    same += 1;
                } else if was != now {
                    assert!(over(join(now)), "{:?}", join(now));
                    assert!(lean_deg(now) < lean_deg(was));
                    assert!(support_fits(now, &bvh, Some(PLATE)));
                    turned += 1;
                }
                // Without a plate, nothing is turned.
                assert_eq!(
                    place_tip_freely(c, None, &s, &m, &bvh, LEAN, None),
                    place_tip(c, None, &s, &m, &bvh, LEAN, None)
                );
            }
        }
        assert!(same > 50 && turned > 2, "{same} kept, {turned} turned");
    }

    /// A tip on an upright wall right at the edge: turned down far enough
    /// for its shaft to start over the plate, its cone would run into the
    /// wall. It stays as it was (and is refused at the edge as before).
    #[test]
    fn a_cone_with_no_room_to_turn_stays() {
        let m = cuboid(Vec3::new(-10.0, -29.9, 5.0), Vec3::new(10.0, 0.0, 40.0));
        let bvh = Bvh::build(&m);
        let s = SupportPreset::Medium.settings();
        let c = at(Vec3::new(0.0, -29.9, 30.0), -Vec3::Y);
        let was = place_tip_freely(c, None, &s, &m, &bvh, LEAN, None).unwrap();
        assert!(join(&was).y < -30.0, "{:?}", join(&was));
        let now = keep_join_on_plate(was.clone(), &m, &bvh, LEAN, Some(PLATE));
        assert_eq!(was, now);
    }
}
