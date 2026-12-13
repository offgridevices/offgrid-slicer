//! Cut sections: the flat faces a planar cut leaves, one per connected
//! piece of the cross-section, and the point of each that lies farthest
//! from its edge (where a connector peg has the most room).

use crate::cut::Plane;
use crate::math::Vec3;
use crate::mesh::Mesh;

/// Vertices this close to the plane count as on it, mm (the cut's caps
/// are stored in f32).
const ON_PLANE_MM: f64 = 1e-3;

/// One connected piece of a cut face.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SectionRegion {
    /// The point of the piece farthest from its outline (found on a grid of
    /// about 1/100 of the piece's size, at least 0.1 mm).
    pub pole: Vec3,
    /// Its distance to the outline, mm.
    pub clearance_mm: f64,
    pub area_mm2: f64,
}

/// The pieces of `half`'s face lying in `plane` (as [`crate::planar_cut`]
/// leaves them), largest first.
pub fn section_regions(half: &Mesh, plane: &Plane) -> Vec<SectionRegion> {
    let n = plane.normal.normalized();
    let pos = |i: u32| {
        let p = half.positions[i as usize];
        Vec3::new(f64::from(p[0]), f64::from(p[1]), f64::from(p[2]))
    };
    // Triangles in the plane, as 2-D points in an in-plane basis.
    let u = if n.x.abs() < 0.9 { Vec3::X } else { Vec3::Y };
    let u = (u - n * u.dot(n)).normalized();
    let v = n.cross(u);
    let flat = |p: Vec3| {
        let d = p - plane.point;
        [d.dot(u), d.dot(v)]
    };
    let tris: Vec<[[f64; 2]; 3]> = half
        .triangles
        .iter()
        .filter(|t| {
            t.iter()
                .all(|&i| plane.signed_distance(pos(i)).abs() < ON_PLANE_MM)
        })
        .map(|t| t.map(|i| flat(pos(i))))
        .collect();
    if tris.is_empty() {
        return Vec::new();
    }
    // Join triangles sharing an edge (by position, to the micrometre).
    let key = |p: [f64; 2]| [(p[0] * 1e3).round() as i64, (p[1] * 1e3).round() as i64];
    let edge = |a: [f64; 2], b: [f64; 2]| {
        let (a, b) = (key(a), key(b));
        if a <= b { (a, b) } else { (b, a) }
    };
    let mut parent: Vec<usize> = (0..tris.len()).collect();
    fn root(parent: &mut [usize], mut i: usize) -> usize {
        while parent[i] != i {
            parent[i] = parent[parent[i]];
            i = parent[i];
        }
        i
    }
    let mut owners: std::collections::HashMap<_, Vec<usize>> = std::collections::HashMap::new();
    for (k, t) in tris.iter().enumerate() {
        for e in 0..3 {
            owners
                .entry(edge(t[e], t[(e + 1) % 3]))
                .or_default()
                .push(k);
        }
    }
    for list in owners.values() {
        for w in list.windows(2) {
            let (a, b) = (root(&mut parent, w[0]), root(&mut parent, w[1]));
            parent[a] = b;
        }
    }
    let mut groups: std::collections::HashMap<usize, Vec<usize>> = std::collections::HashMap::new();
    for k in 0..tris.len() {
        let r = root(&mut parent, k);
        groups.entry(r).or_default().push(k);
    }
    let mut out: Vec<SectionRegion> = groups
        .into_values()
        .filter_map(|members| {
            region(&tris, &members, &owners, &edge).map(|(p, clearance_mm, area_mm2)| {
                SectionRegion {
                    pole: plane.point + u * p[0] + v * p[1],
                    clearance_mm,
                    area_mm2,
                }
            })
        })
        .collect();
    out.sort_by(|a, b| b.area_mm2.total_cmp(&a.area_mm2));
    out
}

type EdgeKey = ([i64; 2], [i64; 2]);

/// The pole, its clearance and the area of one piece.
fn region(
    tris: &[[[f64; 2]; 3]],
    members: &[usize],
    owners: &std::collections::HashMap<EdgeKey, Vec<usize>>,
    edge: &dyn Fn([f64; 2], [f64; 2]) -> EdgeKey,
) -> Option<([f64; 2], f64, f64)> {
    let cross = |a: [f64; 2], b: [f64; 2], c: [f64; 2]| {
        (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
    };
    let area: f64 = members
        .iter()
        .map(|&k| cross(tris[k][0], tris[k][1], tris[k][2]).abs() / 2.0)
        .sum();
    // The outline: edges of this piece used by one triangle only.
    let mut outline = Vec::new();
    let (mut lo, mut hi) = ([f64::MAX; 2], [f64::MIN; 2]);
    for &k in members {
        let t = tris[k];
        for e in 0..3 {
            let (a, b) = (t[e], t[(e + 1) % 3]);
            if owners.get(&edge(a, b)).is_some_and(|o| o.len() == 1) {
                outline.push((a, b));
            }
            for d in 0..2 {
                lo[d] = lo[d].min(a[d]);
                hi[d] = hi[d].max(a[d]);
            }
        }
    }
    if outline.is_empty() || area <= 0.0 {
        return None;
    }
    let step = ((hi[0] - lo[0]).max(hi[1] - lo[1]) / 100.0).max(0.1);
    let to_outline = |p: [f64; 2]| {
        outline
            .iter()
            .map(|&(a, b)| {
                let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
                let len2 = dx * dx + dy * dy;
                let t = if len2 > 0.0 {
                    (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / len2).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let (qx, qy) = (a[0] + t * dx - p[0], a[1] + t * dy - p[1]);
                qx * qx + qy * qy
            })
            .fold(f64::MAX, f64::min)
            .sqrt()
    };
    let mut best: Option<([f64; 2], f64)> = None;
    for &k in members {
        let [a, b, c] = tris[k];
        let whole = cross(a, b, c);
        if whole.abs() < 1e-12 {
            continue;
        }
        let i0 = ((a[0].min(b[0]).min(c[0]) - lo[0]) / step).ceil() as i64;
        let i1 = ((a[0].max(b[0]).max(c[0]) - lo[0]) / step).floor() as i64;
        let j0 = ((a[1].min(b[1]).min(c[1]) - lo[1]) / step).ceil() as i64;
        let j1 = ((a[1].max(b[1]).max(c[1]) - lo[1]) / step).floor() as i64;
        for i in i0..=i1 {
            for j in j0..=j1 {
                let p = [lo[0] + i as f64 * step, lo[1] + j as f64 * step];
                let inside = [cross(a, b, p), cross(b, c, p), cross(c, a, p)]
                    .iter()
                    .all(|&w| w * whole.signum() >= 0.0);
                if !inside {
                    continue;
                }
                let d = to_outline(p);
                if best.is_none_or(|(_, bd)| d > bd) {
                    best = Some((p, d));
                }
            }
        }
    }
    // A piece thinner than the grid: its first triangle's centre.
    let (p, d) = best.unwrap_or_else(|| {
        let [a, b, c] = tris[members[0]];
        let p = [(a[0] + b[0] + c[0]) / 3.0, (a[1] + b[1] + c[1]) / 3.0];
        (p, to_outline(p))
    });
    Some((p, d, area))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{CutKeep, cuboid, planar_cut};

    #[test]
    fn a_cut_box_has_one_piece_centred_with_half_its_width_clear() {
        let m = cuboid(Vec3::ZERO, Vec3::new(20.0, 10.0, 10.0));
        let plane = Plane::horizontal(5.0);
        let r = planar_cut(&m, &plane, CutKeep::Both).unwrap();
        for half in [&r.below, &r.above] {
            let s = section_regions(half, &plane);
            assert_eq!(s.len(), 1, "{s:?}");
            assert!((s[0].area_mm2 - 200.0).abs() < 1e-6, "{s:?}");
            assert!((s[0].clearance_mm - 5.0).abs() < 0.25, "{s:?}");
            assert!((s[0].pole.y - 5.0).abs() < 0.25 && (s[0].pole.z - 5.0).abs() < 1e-6);
            assert!((5.0..=15.0).contains(&s[0].pole.x), "{s:?}");
        }
    }

    #[test]
    fn two_legs_give_two_pieces_largest_first() {
        let mut m = cuboid(Vec3::ZERO, Vec3::new(4.0, 4.0, 10.0));
        m.append(&cuboid(
            Vec3::new(10.0, 0.0, 0.0),
            Vec3::new(20.0, 10.0, 10.0),
        ));
        let plane = Plane::new(Vec3::new(0.0, 0.0, 5.0), Vec3::Z);
        let r = planar_cut(&m, &plane, CutKeep::Both).unwrap();
        let s = section_regions(&r.below, &plane);
        assert_eq!(s.len(), 2, "{s:?}");
        assert!((s[0].area_mm2 - 100.0).abs() < 1e-6 && (s[1].area_mm2 - 16.0).abs() < 1e-6);
        assert!((s[1].clearance_mm - 2.0).abs() < 0.1, "{s:?}");
    }
}
