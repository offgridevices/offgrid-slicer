//! Automatic drain holes for a hollowed model.
//!
//! Holes are a set diameter wide, at most a set number per pocket and a
//! set spacing apart. The method:
//!
//! 1. Each pocket (a closed shell of the hollow inside) gets a height map
//!    of its floor, from rays cast straight up into it.
//! 2. Spots where the whole hole fits under the floor (every point of the
//!    floor within the hole's radius is no higher than half the hole's
//!    reach past the wall above the spot) and that are within half a
//!    millimetre of the lowest such spot are the candidates: the hole
//!    opens the pocket across its whole width at its lowest.
//! 3. The first hole goes nearest the middle of the candidates, each
//!    next one as far from those before as it can, at least the spacing
//!    apart.
//! 4. Each hole leads out of the model by the shortest straight way that
//!    does not end on the build plate, which would close it: straight down
//!    through the floor when the model is raised, else sideways (or down at
//!    45°) through a wall, just above the pocket's floor. A hole that would
//!    go in within the spacing of another is skipped for the next spot.

use rs_mesh::{Bvh, Mesh, Vec3};

use crate::holes::{MAX_HOLE_DEPTH_MM, depth_to_hollow};
use crate::suction::vent_from;

/// What the automatic drain holes look like.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AutoHoles {
    /// Holes per pocket, at most.
    pub per_pocket: u32,
    /// Least distance between two holes of a pocket, across the plate (mm).
    pub spacing_mm: f64,
    pub diameter_mm: f64,
    /// Sides of the hole's outline (4: square).
    pub sides: u32,
    /// How far each hole reaches past the wall into the pocket (mm).
    pub past_wall_mm: f64,
    /// Height of the build plate: a hole that comes out on it is closed.
    pub plate_z: f64,
}

/// One planned drain hole: it enters the model at `entry`, on its
/// surface, and runs `depth_mm` along `inward`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlannedHole {
    pub entry: Vec3,
    pub inward: Vec3,
    pub depth_mm: f64,
}

/// The automatic drain holes of a hollowed model.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct DrainPlan {
    pub holes: Vec<PlannedHole>,
    /// Pockets that got no hole: every straight way out of them ends on
    /// the plate (the model must be raised first).
    pub sealed_pockets: usize,
}

/// Plan automatic drain holes for the model whose outside surface is
/// `outer` and whose hollow inside is `inner` (wound into the cavity, as
/// [`crate::hollow`] returns it), both on the plate.
pub fn plan_drain_holes(outer: &Mesh, inner: &Mesh, s: &AutoHoles) -> DrainPlan {
    let mut solid = outer.clone();
    let cavity_from = solid.triangles.len() as u32;
    solid.append(inner);
    let bvh = Bvh::build(&solid);
    let r = s.diameter_mm * 0.5;
    let gap = s.spacing_mm.max(2.0 * r);
    // The hole that drains a pocket from `spot` on its floor.
    let vent = |spot: Vec3| -> Option<PlannedHole> {
        // Just above the floor, so the vent starts in the pocket.
        let path = vent_from(&bvh, spot + Vec3::Z * LIFT_MM, s.plate_z, true, None)?;
        let wall = depth_to_hollow(
            &bvh,
            cavity_from,
            path.outside,
            path.inward,
            s.diameter_mm,
            s.sides,
        )?;
        Some(PlannedHole {
            entry: path.outside,
            inward: path.inward,
            depth_mm: (wall + s.past_wall_mm).min(MAX_HOLE_DEPTH_MM),
        })
    };
    let mut plan = DrainPlan::default();
    for pocket in pockets(inner) {
        let low = floor_candidates(&pocket, r, s);
        let mid = low.iter().fold(Vec3::ZERO, |a, p| a + *p) * (1.0 / low.len().max(1) as f64);
        let across = |p: Vec3, q: Vec3| (p.x - q.x).hypot(p.y - q.y);
        // Spots tried, and the holes they gave.
        let mut tried: Vec<Vec3> = Vec::new();
        let mut holes: Vec<PlannedHole> = Vec::new();
        // A few tries per hole: two spots can lead out at the same place.
        for _ in 0..4 * s.per_pocket + 4 {
            if holes.len() as u32 >= s.per_pocket {
                break;
            }
            // Nearest the middle first, then as far as can be from the
            // spots tried.
            let next = if tried.is_empty() {
                low.iter()
                    .min_by(|p, q| across(**p, mid).total_cmp(&across(**q, mid)))
            } else {
                low.iter()
                    .map(|p| {
                        let d = tried
                            .iter()
                            .map(|q| across(*p, *q))
                            .fold(f64::MAX, f64::min);
                        (p, d)
                    })
                    .filter(|(_, d)| *d >= gap)
                    .max_by(|a, b| a.1.total_cmp(&b.1))
                    .map(|(p, _)| p)
            };
            let Some(&spot) = next else {
                break;
            };
            tried.push(spot);
            // Holes stay the spacing apart where they go in, too.
            if let Some(h) =
                vent(spot).filter(|h| holes.iter().all(|o| (o.entry - h.entry).length() >= gap))
            {
                holes.push(h);
            }
        }
        if holes.is_empty() {
            plan.sealed_pockets += 1;
        }
        plan.holes.extend(holes);
    }
    plan
}

/// How far above a pocket's floor a sideways hole's axis runs (mm): low,
/// so the pocket drains to its floor.
const LIFT_MM: f64 = 0.3;

/// The pockets of a hollow inside: its closed shells that enclose a
/// cavity (not those around solid left inside one).
fn pockets(inner: &Mesh) -> Vec<Mesh> {
    let n = inner.positions.len();
    let mut parent: Vec<u32> = (0..n as u32).collect();
    fn find(parent: &mut [u32], mut v: u32) -> u32 {
        while parent[v as usize] != v {
            let g = parent[parent[v as usize] as usize];
            parent[v as usize] = g;
            v = g;
        }
        v
    }
    for t in &inner.triangles {
        let a = find(&mut parent, t[0]);
        for &v in &t[1..] {
            let b = find(&mut parent, v);
            if a != b {
                parent[b as usize] = a;
            }
        }
    }
    let mut by_root: std::collections::BTreeMap<u32, Vec<[u32; 3]>> = Default::default();
    for t in &inner.triangles {
        let r = find(&mut parent, t[0]);
        by_root.entry(r).or_default().push(*t);
    }
    by_root
        .into_values()
        .map(|tris| Mesh::new(inner.positions.clone(), tris))
        // Wound into the cavity: a pocket has negative signed volume.
        .filter(|m| m.signed_volume() < 0.0)
        .collect()
}

/// The points on the floor of `pocket` that a hole `r` in radius drains
/// it from: where the whole hole fits, within half a millimetre of the
/// lowest such point.
fn floor_candidates(pocket: &Mesh, r: f64, s: &AutoHoles) -> Vec<Vec3> {
    let b = pocket.bounds();
    let size = b.size();
    // Half the hole's radius, coarser on a big pocket (at most 512 a side).
    let step = (0.5 * r).max(size.x.max(size.y) / 512.0).max(0.05);
    let (nx, ny) = (
        (size.x / step).ceil() as usize + 1,
        (size.y / step).ceil() as usize + 1,
    );
    let at = |i: usize, j: usize| (b.min.x + step * i as f64, b.min.y + step * j as f64);
    let bvh = Bvh::build(pocket);
    let below = b.min.z - 1.0;
    let floor: Vec<Option<f64>> = (0..nx * ny)
        .map(|c| {
            let (x, y) = at(c % nx, c / nx);
            bvh.ray_cast(Vec3::new(x, y, below), Vec3::Z, f64::INFINITY)
                .map(|h| h.point.z)
        })
        .collect();
    // Spots where the whole hole opens into the pocket.
    let reach = (r / step).ceil() as isize + 1;
    let rise = 0.5 * s.past_wall_mm.max(0.2);
    let fits = |c: usize| -> Option<f64> {
        let z = floor[c]?;
        let (i, j) = ((c % nx) as isize, (c / nx) as isize);
        for dj in -reach..=reach {
            for di in -reach..=reach {
                if ((di * di + dj * dj) as f64).sqrt() * step > r + step {
                    continue;
                }
                let (a, b) = (i + di, j + dj);
                if a < 0 || b < 0 || a >= nx as isize || b >= ny as isize {
                    return None;
                }
                if floor[b as usize * nx + a as usize].is_none_or(|f| f > z + rise) {
                    return None;
                }
            }
        }
        Some(z)
    };
    let mut fit: Vec<(usize, f64)> = (0..nx * ny)
        .filter_map(|c| fits(c).map(|z| (c, z)))
        .collect();
    if fit.is_empty() {
        // Too small for the hole to fit anywhere: its lowest point.
        fit = (0..nx * ny)
            .filter_map(|c| floor[c].map(|z| (c, z)))
            .collect();
    }
    let Some(lowest) = fit.iter().map(|f| f.1).reduce(f64::min) else {
        return Vec::new();
    };
    let low: Vec<Vec3> = fit
        .into_iter()
        .filter(|f| f.1 <= lowest + 0.5)
        .map(|(c, z)| {
            let (x, y) = at(c % nx, c / nx);
            Vec3::new(x, y, z)
        })
        .collect();
    low
}

#[cfg(test)]
mod tests {
    use super::*;
    use rs_mesh::cuboid;

    fn settings(plate_z: f64) -> AutoHoles {
        AutoHoles {
            per_pocket: 3,
            spacing_mm: 5.0,
            diameter_mm: 2.0,
            sides: 32,
            past_wall_mm: 1.0,
            plate_z,
        }
    }

    fn hollow_box(z: f64) -> (Mesh, Mesh) {
        let outer = cuboid(Vec3::new(0.0, 0.0, z), Vec3::new(24.0, 24.0, z + 24.0));
        let r = crate::hollow(&outer, &crate::HollowSettings::default()).unwrap();
        (outer, r.inner)
    }

    #[test]
    fn a_raised_box_drains_through_its_floor_spread_apart() {
        let (outer, inner) = hollow_box(5.0);
        let plan = plan_drain_holes(&outer, &inner, &settings(0.0));
        assert_eq!(plan.holes.len(), 3, "{plan:?}");
        assert_eq!(plan.sealed_pockets, 0);
        for h in &plan.holes {
            assert!(h.inward.z > 0.99, "{h:?}");
            assert!((h.entry.z - 5.0).abs() < 1e-6, "{h:?}");
            // Clear of the side walls (the cavity spans 2.5..21.5).
            assert!(h.entry.x > 3.4 && h.entry.x < 20.6, "{h:?}");
            assert!(h.entry.y > 3.4 && h.entry.y < 20.6, "{h:?}");
        }
        for (k, a) in plan.holes.iter().enumerate() {
            for b in &plan.holes[k + 1..] {
                assert!((a.entry.x - b.entry.x).hypot(a.entry.y - b.entry.y) >= 5.0);
            }
        }
    }

    #[test]
    fn a_box_on_the_plate_drains_through_its_sides() {
        let (outer, inner) = hollow_box(0.0);
        let plan = plan_drain_holes(&outer, &inner, &settings(0.0));
        assert!(!plan.holes.is_empty(), "{plan:?}");
        for h in &plan.holes {
            assert!(h.inward.z.abs() < 1e-9, "sideways: {h:?}");
            // Just above the cavity's floor (2.5 mm).
            assert!(h.entry.z > 2.5 && h.entry.z < 3.5, "{h:?}");
        }
    }
}
