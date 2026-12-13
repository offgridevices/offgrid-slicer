//! Drain-hole meshes.
//!
//! A hole is a cylinder (or cube) with a diameter, a depth, a position and
//! a direction, and the slicer paints hole objects black over the body on
//! every layer (order-based subtraction, no boolean). These helpers build
//! that cylinder as a closed, outward-wound mesh.

use rs_mesh::{Mesh, Vec3};

/// Default hole penetration depth.
pub const DEFAULT_HOLE_DEPTH_MM: f64 = 2.0;
/// Preset diameters: light, medium, heavy.
pub const HOLE_DIAMETER_LIGHT_MM: f64 = 1.5;
pub const HOLE_DIAMETER_MEDIUM_MM: f64 = 4.0;
pub const HOLE_DIAMETER_HEAVY_MM: f64 = 6.0;
/// Diameter limits (minimum 0.5 mm, maximum 100 mm).
pub const MIN_HOLE_DIAMETER_MM: f64 = 0.5;
pub const MAX_HOLE_DIAMETER_MM: f64 = 100.0;
/// Depth limits.
pub const MIN_HOLE_DEPTH_MM: f64 = 0.2;
pub const MAX_HOLE_DEPTH_MM: f64 = 40.0;
/// Automatic holes (defaults; they go at each pocket's lowest points).
pub const AUTO_HOLES_PER_POCKET: u32 = 3;
pub const AUTO_HOLE_DIAMETER_MM: f64 = 2.0;
pub const AUTO_HOLE_SPACING_MM: f64 = 5.0;
/// Default number of sides for the cylinder (our choice).
pub const DEFAULT_HOLE_SEGMENTS: u32 = 32;

/// How far the cylinder starts outside the surface point, so it fully
/// pierces a curved or slightly misplaced surface (our choice).
pub const HOLE_OUTSIDE_MARGIN_MM: f64 = 1.0;

/// Depth a hole needs to open a cavity behind a wall of `wall_mm`:
/// the wall plus `penetration_mm` into the cavity. (With the defaults —
/// wall 2.5 mm, depth 2 mm — a depth measured from the surface would not
/// reach the cavity.)
pub fn drain_depth_through_wall(wall_mm: f64, penetration_mm: f64) -> f64 {
    wall_mm + penetration_mm
}

/// A closed, outward-wound cylinder for a drain hole.
///
/// `position` is the point on the model surface and `direction` points into
/// the model (it need not be unit length). The cylinder runs from
/// [`HOLE_OUTSIDE_MARGIN_MM`] outside `position` to `depth_mm` inside it.
/// `segments` (at least 3) sets the number of sides; 4 gives a square hole.
/// Returns an empty mesh for a non-positive or non-finite diameter or depth,
/// or a zero direction.
pub fn drain_hole(
    position: Vec3,
    direction: Vec3,
    diameter_mm: f64,
    depth_mm: f64,
    segments: u32,
) -> Mesh {
    let w = direction.normalized();
    let valid = |v: f64| v.is_finite() && v > 0.0;
    if !valid(diameter_mm) || !valid(depth_mm) || w == Vec3::ZERO {
        return Mesh::default();
    }
    cylinder(
        position - w * HOLE_OUTSIDE_MARGIN_MM,
        position + w * depth_mm,
        diameter_mm * 0.5,
        segments,
    )
}

/// A closed, outward-wound cylinder from `start` to `end`: `segments` ring
/// vertices at each end, then the two end centres.
fn cylinder(start: Vec3, end: Vec3, r: f64, segments: u32) -> Mesh {
    let w = (end - start).normalized();
    let n = segments.max(3);
    // Right-handed frame (u, v, w).
    let helper = if w.x.abs() < 0.9 { Vec3::X } else { Vec3::Y };
    let u = helper.cross(w).normalized();
    let v = w.cross(u);
    let mut positions = Vec::with_capacity(2 * n as usize + 2);
    for centre in [start, end] {
        for s in 0..n {
            let a = std::f64::consts::TAU * f64::from(s) / f64::from(n);
            positions.push((centre + u * (r * a.cos()) + v * (r * a.sin())).to_f32());
        }
    }
    let (bottom, top) = (2 * n, 2 * n + 1);
    positions.push(start.to_f32());
    positions.push(end.to_f32());
    let mut triangles = Vec::with_capacity(4 * n as usize);
    for s in 0..n {
        let s1 = (s + 1) % n;
        let (b0, b1, t0, t1) = (s, s1, n + s, n + s1);
        triangles.push([b0, b1, t1]);
        triangles.push([b0, t1, t0]);
        triangles.push([top, t0, t1]);
        triangles.push([bottom, b1, b0]);
    }
    Mesh::new(positions, triangles)
}

/// The axis of a drain-hole cylinder as [`drain_hole`] builds it (in any
/// position, turned and evenly scaled): its outside end, its inner end and
/// its radius. `None` for any other shape.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HoleAxis {
    pub start: Vec3,
    pub end: Vec3,
    pub radius: f64,
}

pub fn hole_axis(mesh: &Mesh) -> Option<HoleAxis> {
    let len = mesh.positions.len();
    if len < 8 || !len.is_multiple_of(2) || mesh.triangles.len() != 2 * (len - 2) {
        return None;
    }
    let n = (len - 2) / 2;
    let at = |i: usize| {
        let p = mesh.positions[i];
        Vec3::new(f64::from(p[0]), f64::from(p[1]), f64::from(p[2]))
    };
    let (start, end) = (at(2 * n), at(2 * n + 1));
    let axis = end - start;
    let radius = (at(0) - start).length();
    if axis.length() < 1e-6 || radius < 1e-6 {
        return None;
    }
    let w = axis.normalized();
    // Every ring vertex sits square to the axis at the radius of its end.
    let tol = 1e-3 * radius.max(1.0);
    let round = (0..2 * n).all(|i| {
        let d = at(i) - if i < n { start } else { end };
        (d.length() - radius).abs() < tol && d.dot(w).abs() < tol
    });
    round.then_some(HoleAxis { start, end, radius })
}

/// Where a drain hole goes in a hollowed model: what the hole finder
/// reports for each hole.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum HoleReach {
    /// It opens into the hollow inside, so resin drains through it.
    Opens,
    /// It does not touch the model at all.
    Misses,
    /// It stops in the wall, `short_mm` before the hollow inside: deeper by
    /// that much, it would open it.
    Short { short_mm: f64 },
    /// It points away from the hollow inside: going on, it would come out
    /// of the model before meeting it (or never meet it).
    AwayFromHollow,
}

/// Where drain hole `hole` (a [`drain_hole`] cylinder) goes in the solid in
/// `bvh`, whose triangles from index `cavity_from` on are its hollow
/// inside's surface (as a hollowed model's outer and inner shells are put
/// together). Judged across the hole's whole width, not its axis alone: it
/// opens the hollow when any part of it does. `None` when `hole` is not
/// such a cylinder or the solid has no hollow inside.
pub fn hole_reach(bvh: &rs_mesh::Bvh, cavity_from: u32, hole: &Mesh) -> Option<HoleReach> {
    let a = hole_axis(hole)?;
    if bvh.len() <= cavity_from as usize {
        return None;
    }
    let reach = (a.end - a.start).length();
    let sides = ((hole.positions.len() - 2) / 2) as u32;
    let mut hits = Vec::new();
    let mut short: Option<f64> = None;
    let mut all_miss = true;
    for start in across(a.start, a.end - a.start, a.radius, sides) {
        match ray_reach(bvh, cavity_from, start, a.end - a.start, &mut hits) {
            Ray::Cavity(t) if t <= reach => return Some(HoleReach::Opens),
            Ray::Cavity(t) => {
                all_miss = false;
                short = Some(short.map_or(t - reach, |s: f64| s.min(t - reach)));
            }
            Ray::Away { first } => all_miss &= first > reach,
        }
    }
    Some(match short {
        Some(short_mm) => HoleReach::Short { short_mm },
        None if all_miss => HoleReach::Misses,
        None => HoleReach::AwayFromHollow,
    })
}

/// How deep a drain hole of `diameter_mm` with `sides` sides, entering the
/// hollowed solid in `bvh` at `entry` along `inward`, must go to reach the
/// hollow inside (triangles from `cavity_from` on): the shortest way any
/// part of its width meets it, from `entry`. `None` when it never does
/// (it points away from the hollow, or there is none).
pub fn depth_to_hollow(
    bvh: &rs_mesh::Bvh,
    cavity_from: u32,
    entry: Vec3,
    inward: Vec3,
    diameter_mm: f64,
    sides: u32,
) -> Option<f64> {
    if bvh.len() <= cavity_from as usize {
        return None;
    }
    let w = inward.normalized();
    let start = entry - w * HOLE_OUTSIDE_MARGIN_MM;
    let mut hits = Vec::new();
    across(start, w, diameter_mm * 0.5, sides)
        .filter_map(|s| match ray_reach(bvh, cavity_from, s, w, &mut hits) {
            Ray::Cavity(t) => Some(t - HOLE_OUTSIDE_MARGIN_MM),
            Ray::Away { .. } => None,
        })
        .reduce(f64::min)
        .map(|d| d.max(0.0))
}

/// What one ray down a hole meets first.
enum Ray {
    /// The hollow inside, this far along.
    Cavity(f64),
    /// It leaves the model (or never meets it) before the hollow; `first`
    /// is how far along it first meets the model (infinite if never).
    Away { first: f64 },
}

fn ray_reach(
    bvh: &rs_mesh::Bvh,
    cavity_from: u32,
    start: Vec3,
    along: Vec3,
    hits: &mut Vec<rs_mesh::RayHit>,
) -> Ray {
    bvh.ray_hits(start, along.normalized(), f64::INFINITY, hits);
    let first = hits.first().map_or(f64::INFINITY, |h| h.t);
    for h in hits.iter() {
        if h.triangle >= cavity_from {
            return Ray::Cavity(h.t);
        }
        // Leaving the model's outside surface before meeting the hollow.
        if !h.front_face {
            break;
        }
    }
    Ray::Away { first }
}

/// Starting points of rays down a hole of radius `r` and `sides` sides
/// from `start` along `axis`: the axis, and two rings inside its outline
/// (the outline's inscribed circle, so square holes are sampled inside).
fn across(start: Vec3, axis: Vec3, r: f64, sides: u32) -> impl Iterator<Item = Vec3> {
    let w = axis.normalized();
    let helper = if w.x.abs() < 0.9 { Vec3::X } else { Vec3::Y };
    let u = helper.cross(w).normalized();
    let v = w.cross(u);
    let inscribed = r * (std::f64::consts::PI / f64::from(sides.max(3))).cos();
    const AROUND: u32 = 12;
    std::iter::once(start).chain([0.5, 0.97].into_iter().flat_map(move |f| {
        (0..AROUND).map(move |k| {
            let a = std::f64::consts::TAU * f64::from(k) / f64::from(AROUND);
            start + (u * a.cos() + v * a.sin()) * (f * inscribed)
        })
    }))
}

/// Room left around a plug in its hole, per side, mm, unless chosen
/// otherwise (our choice: a light push fit, to be glued with resin).
pub const PLUG_GAP_MM: f64 = 0.1;

/// A plug that fills `hole` (a [`drain_hole`] cylinder) through the wall
/// of the solid in `bvh`: as long as the wall is thick along the hole (or
/// as the hole is deep, if it ends in solid), `gap_mm` narrower on each
/// side (see [`PLUG_GAP_MM`]). It stands on the plate (z from 0), centred on the Z axis.
/// `None` when `hole` is not such a cylinder, is too narrow for the gap or
/// does not meet the solid.
pub fn hole_plug(bvh: &rs_mesh::Bvh, hole: &Mesh, gap_mm: f64) -> Option<Mesh> {
    let a = hole_axis(hole)?;
    let r = a.radius - gap_mm.max(0.0);
    if r <= 0.0 {
        return None;
    }
    let reach = (a.end - a.start).length();
    let w = (a.end - a.start).normalized();
    let mut hits = Vec::new();
    bvh.ray_hits(a.start, w, reach, &mut hits);
    // The wall: from where the hole enters the solid to where it leaves it
    // (into the cavity), or to the hole's end.
    let enter = hits.iter().position(|h| h.front_face)?;
    let t0 = hits[enter].t;
    let t1 = hits[enter + 1..]
        .iter()
        .find(|h| !h.front_face)
        .map_or(reach, |h| h.t);
    let length = t1 - t0;
    (length > 0.0).then(|| {
        cylinder(
            Vec3::ZERO,
            Vec3::new(0.0, 0.0, length),
            r,
            (hole.positions.len() as u32 - 2) / 2,
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use rs_mesh::{Bvh, Mat4, cuboid};

    #[test]
    fn a_hole_reads_back_its_axis_after_moving() {
        let h = drain_hole(Vec3::new(5.0, 2.0, 1.0), Vec3::X, 3.0, 4.0, 24);
        let moved = h.transformed(&Mat4::translation(Vec3::new(10.0, 0.0, 0.0)));
        let a = hole_axis(&moved).expect("a drain hole");
        assert!((a.radius - 1.5).abs() < 1e-5);
        assert!(
            (a.start - Vec3::new(14.0, 2.0, 1.0)).length() < 1e-5,
            "{a:?}"
        );
        assert!((a.end - Vec3::new(19.0, 2.0, 1.0)).length() < 1e-5, "{a:?}");
        assert!(hole_axis(&cuboid(Vec3::ZERO, Vec3::new(1.0, 1.0, 1.0))).is_none());
    }

    #[test]
    fn a_plug_fills_the_wall_of_a_hollow_box() {
        // A 20 mm box with a 2 mm wall: the inner shell faces inwards.
        let mut solid = cuboid(Vec3::ZERO, Vec3::new(20.0, 20.0, 20.0));
        let mut inner = cuboid(Vec3::new(2.0, 2.0, 2.0), Vec3::new(18.0, 18.0, 18.0));
        for t in &mut inner.triangles {
            t.swap(1, 2);
        }
        solid.append(&inner);
        let bvh = Bvh::build(&solid);
        // A 4 mm hole through the floor, 3 mm deep (wall + 1).
        let hole = drain_hole(Vec3::new(10.0, 10.0, 0.0), Vec3::Z, 4.0, 3.0, 32);
        let plug = hole_plug(&bvh, &hole, PLUG_GAP_MM).expect("a plug");
        let b = plug.bounds();
        assert!(
            (b.max.z - 2.0).abs() < 1e-4 && b.min.z.abs() < 1e-9,
            "{b:?}"
        );
        assert!((b.max.x - (2.0 - PLUG_GAP_MM)).abs() < 1e-4, "{b:?}");
        assert!((plug.signed_volume() - std::f64::consts::PI * 1.9 * 1.9 * 2.0).abs() < 0.2);
        // In a solid block the plug fills the whole hole depth.
        let block = cuboid(Vec3::ZERO, Vec3::new(20.0, 20.0, 20.0));
        let plug = hole_plug(&Bvh::build(&block), &hole, PLUG_GAP_MM).expect("a plug");
        assert!((plug.bounds().max.z - 3.0).abs() < 1e-4);
        // A looser fit: a wider gap, a narrower plug; none if it eats it.
        let loose = hole_plug(&Bvh::build(&block), &hole, 0.5).expect("a plug");
        assert!((loose.bounds().max.x - 1.5).abs() < 1e-4);
        assert!(hole_plug(&Bvh::build(&block), &hole, 2.0).is_none());
    }

    /// A 20 mm box with a 2 mm wall, outer shell first, and where its
    /// hollow inside's triangles start.
    fn hollow_box() -> (Mesh, u32) {
        let mut solid = cuboid(Vec3::ZERO, Vec3::new(20.0, 20.0, 20.0));
        let from = solid.triangles.len() as u32;
        let mut inner = cuboid(Vec3::new(2.0, 2.0, 2.0), Vec3::new(18.0, 18.0, 18.0));
        for t in &mut inner.triangles {
            t.swap(1, 2);
        }
        solid.append(&inner);
        (solid, from)
    }

    #[test]
    fn the_hole_finder_tells_where_each_hole_goes() {
        let (solid, from) = hollow_box();
        let bvh = Bvh::build(&solid);
        let floor = |depth| drain_hole(Vec3::new(10.0, 10.0, 0.0), Vec3::Z, 3.0, depth, 32);
        // Wall 2 mm: 3 mm deep opens it, 1.5 mm stops 0.5 mm short.
        assert_eq!(hole_reach(&bvh, from, &floor(3.0)), Some(HoleReach::Opens));
        match hole_reach(&bvh, from, &floor(1.5)) {
            Some(HoleReach::Short { short_mm }) => assert!((short_mm - 0.5).abs() < 1e-6),
            other => panic!("{other:?}"),
        }
        // Beside the box, it touches nothing.
        let beside = drain_hole(Vec3::new(30.0, 10.0, 0.0), Vec3::Z, 3.0, 3.0, 32);
        assert_eq!(hole_reach(&bvh, from, &beside), Some(HoleReach::Misses));
        // Through a corner post the hollow is not behind: it comes out the side.
        let corner = drain_hole(Vec3::new(1.0, 1.0, 0.0), Vec3::Z, 1.0, 3.0, 32);
        assert_eq!(
            hole_reach(&bvh, from, &corner),
            Some(HoleReach::AwayFromHollow)
        );
        // A solid block has no hollow inside to reach.
        let block = cuboid(Vec3::ZERO, Vec3::new(20.0, 20.0, 20.0));
        let n = block.triangles.len() as u32;
        assert_eq!(hole_reach(&Bvh::build(&block), n, &floor(3.0)), None);
    }
}
