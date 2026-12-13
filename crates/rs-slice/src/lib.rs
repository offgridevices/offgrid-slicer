//! Cutting triangle meshes into per-layer contours.
//!
//! A mesh (in plate coordinates, millimetres) is cut by horizontal planes.
//! A vertex counts as *above* a plane only when strictly above it, so vertices
//! lying exactly on the plane need no special case. Each triangle with vertices
//! on both sides yields one segment whose endpoints lie on two mesh edges;
//! segments are chained through those shared edges (no floating-point point
//! matching), which gives closed contours for closed meshes. Outer contours run
//! counter-clockwise seen from above and holes clockwise, so a non-zero winding
//! fill of all contours gives the cross-section, including overlaps between
//! objects.

use rayon::prelude::*;
use rs_mesh::Mesh;

/// A 2-D contour in plate millimetres.
#[derive(Debug, Clone, PartialEq)]
pub struct Contour {
    pub points: Vec<[f64; 2]>,
    /// False when the chain could not be closed through the mesh topology or
    /// by bridging a small gap; it is then filled as if closed by a straight line.
    pub closed: bool,
}

impl Contour {
    /// Signed area (positive = counter-clockwise).
    pub fn signed_area(&self) -> f64 {
        let p = &self.points;
        let n = p.len();
        (0..n)
            .map(|i| {
                let (a, b) = (p[i], p[(i + 1) % n]);
                a[0] * b[1] - b[0] * a[1]
            })
            .sum::<f64>()
            * 0.5
    }
}

/// How cleanly a layer closed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SliceHealth {
    /// Chains closed by bridging a gap of at most [`BRIDGE_GAP_MM`].
    pub bridged_gaps: u32,
    /// Chains that stayed open.
    pub open_chains: u32,
}

impl SliceHealth {
    pub fn is_clean(&self) -> bool {
        self.bridged_gaps == 0 && self.open_chains == 0
    }
}

/// Contours of one mesh at one height.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LayerSlice {
    pub contours: Vec<Contour>,
    pub health: SliceHealth,
}

/// Largest gap (per axis, mm) bridged when chaining open contours.
pub const BRIDGE_GAP_MM: f64 = 0.005;

/// Distance below each layer's top at which the default ("classic")
/// engine samples the layer.
pub const CLASSIC_SAMPLE_OFFSET_MM: f64 = 0.01;

/// Triangles sorted by their lowest Z, with their Z ranges, shared by all layers.
pub struct SliceIndex<'m> {
    mesh: &'m Mesh,
    order: Vec<u32>,
    zmin: Vec<f64>,
    zmax: Vec<f64>,
}

impl<'m> SliceIndex<'m> {
    pub fn new(mesh: &'m Mesh) -> Self {
        let z = |i: u32| f64::from(mesh.positions[i as usize][2]);
        let mut items: Vec<(f64, f64, u32)> = mesh
            .triangles
            .iter()
            .enumerate()
            .map(|(t, tri)| {
                let (a, b, c) = (z(tri[0]), z(tri[1]), z(tri[2]));
                (a.min(b).min(c), a.max(b).max(c), t as u32)
            })
            .collect();
        items.sort_by(|a, b| a.0.total_cmp(&b.0));
        Self {
            mesh,
            order: items.iter().map(|i| i.2).collect(),
            zmin: items.iter().map(|i| i.0).collect(),
            zmax: items.iter().map(|i| i.1).collect(),
        }
    }

    /// Slice at every height in `zs` (any order), in parallel.
    pub fn slice_all(&self, zs: &[f64]) -> Vec<LayerSlice> {
        // Process in ascending order in contiguous chunks so each worker can
        // sweep an active-triangle list; then restore the caller's order.
        let mut idx: Vec<usize> = (0..zs.len()).collect();
        idx.sort_by(|&a, &b| zs[a].total_cmp(&zs[b]));
        let threads = rayon::current_num_threads().max(1);
        let chunk = idx.len().div_ceil(threads * 4).max(1);
        let parts: Vec<Vec<(usize, LayerSlice)>> = idx
            .par_chunks(chunk)
            .map(|part| {
                let mut sweep = Sweep::new(self);
                part.iter().map(|&i| (i, sweep.slice(zs[i]))).collect()
            })
            .collect();
        let mut out = vec![LayerSlice::default(); zs.len()];
        for (i, s) in parts.into_iter().flatten() {
            out[i] = s;
        }
        out
    }

    /// Slice at one height.
    pub fn slice(&self, z: f64) -> LayerSlice {
        Sweep::new(self).slice(z)
    }
}

/// Active-set sweep over increasing heights.
pub struct Sweep<'a, 'm> {
    index: &'a SliceIndex<'m>,
    next: usize,
    active: Vec<u32>,
    last_z: f64,
}

impl<'a, 'm> Sweep<'a, 'm> {
    pub fn new(index: &'a SliceIndex<'m>) -> Self {
        Self {
            index,
            next: 0,
            active: Vec::new(),
            last_z: f64::NEG_INFINITY,
        }
    }

    /// Slice at `z`; fastest when called with non-decreasing heights.
    pub fn slice(&mut self, z: f64) -> LayerSlice {
        let ix = self.index;
        if z < self.last_z {
            self.next = 0;
            self.active.clear();
        }
        self.last_z = z;
        // A triangle crosses the plane iff its lowest vertex is not above
        // (zmin <= z) and its highest is strictly above (zmax > z).
        while self.next < ix.order.len() && ix.zmin[self.next] <= z {
            if ix.zmax[self.next] > z {
                self.active.push(self.next as u32);
            }
            self.next += 1;
        }
        self.active.retain(|&k| ix.zmax[k as usize] > z);
        let segments: Vec<Segment> = self
            .active
            .iter()
            .filter_map(|&k| segment(ix.mesh, ix.order[k as usize] as usize, z))
            .collect();
        chain(segments)
    }
}

/// Segment from the triangle edge where the winding leaves the region above
/// the plane to the edge where it enters it; this makes outer contours of an
/// outward-wound mesh counter-clockwise seen from +Z.
#[derive(Clone, Copy)]
struct Segment {
    from_edge: (u32, u32),
    to_edge: (u32, u32),
    from: [f64; 2],
    to: [f64; 2],
}

fn edge_key(a: u32, b: u32) -> (u32, u32) {
    if a < b { (a, b) } else { (b, a) }
}

/// Point where the edge crosses the plane, computed from the sorted vertex
/// pair so both triangles sharing the edge get bit-identical points.
fn edge_point(mesh: &Mesh, key: (u32, u32), z: f64) -> [f64; 2] {
    let p = mesh.positions[key.0 as usize].map(f64::from);
    let q = mesh.positions[key.1 as usize].map(f64::from);
    let t = (z - p[2]) / (q[2] - p[2]);
    [p[0] + (q[0] - p[0]) * t, p[1] + (q[1] - p[1]) * t]
}

fn segment(mesh: &Mesh, t: usize, z: f64) -> Option<Segment> {
    let tri = mesh.triangles[t];
    let above = tri.map(|i| f64::from(mesh.positions[i as usize][2]) > z);
    let mut leave = None;
    let mut enter = None;
    for k in 0..3 {
        let (a, b) = (tri[k], tri[(k + 1) % 3]);
        match (above[k], above[(k + 1) % 3]) {
            (true, false) => leave = Some(edge_key(a, b)),
            (false, true) => enter = Some(edge_key(a, b)),
            _ => {}
        }
    }
    let (from_edge, to_edge) = (leave?, enter?);
    if from_edge == to_edge {
        return None; // degenerate triangle (repeated vertex)
    }
    Some(Segment {
        from_edge,
        to_edge,
        from: edge_point(mesh, from_edge, z),
        to: edge_point(mesh, to_edge, z),
    })
}

fn chain(mut segs: Vec<Segment>) -> LayerSlice {
    let mut health = SliceHealth::default();
    if segs.is_empty() {
        return LayerSlice {
            contours: Vec::new(),
            health,
        };
    }
    // The segments starting at the edge each one ends at: a range of the
    // segments in edge order. A non-manifold edge (shells touching along an
    // edge) starts several. Found by walking the ends in edge order beside
    // the starts, rather than searching for each.
    segs.sort_unstable_by_key(|s| s.from_edge);
    let n = segs.len();
    let mut ends: Vec<((u32, u32), u32)> = segs
        .iter()
        .enumerate()
        .map(|(i, s)| (s.to_edge, i as u32))
        .collect();
    ends.sort_unstable();
    let mut next_of = vec![0..0; n];
    let mut p = 0;
    for &(key, i) in &ends {
        while p < n && segs[p].from_edge < key {
            p += 1;
        }
        let mut q = p;
        while q < n && segs[q].from_edge == key {
            q += 1;
        }
        next_of[i as usize] = p..q;
    }
    drop(ends);
    let mut used = vec![false; n];
    // Chains that start at a segment nobody leads into are open: walk those
    // first from their real start.
    let mut has_pred = vec![false; n];
    for r in &next_of {
        for j in r.clone() {
            has_pred[j] = true;
        }
    }
    let mut closed = Vec::new();
    let mut open: Vec<Vec<[f64; 2]>> = Vec::new();
    let starts: Vec<usize> = (0..segs.len())
        .filter(|&i| !has_pred[i])
        .chain(0..segs.len())
        .collect();
    for start in starts {
        if used[start] {
            continue;
        }
        let mut pts = vec![segs[start].from];
        let mut cur = start;
        let mut is_closed = false;
        loop {
            used[cur] = true;
            // Close the loop when possible, otherwise continue with any
            // unused segment from the shared edge.
            let next = next_of[cur].clone();
            let pick = if next.contains(&start) {
                Some(start)
            } else {
                next.clone().find(|&n| !used[n])
            };
            match pick {
                Some(n) if n == start => {
                    is_closed = true; // end point equals the start point
                    break;
                }
                Some(n) => {
                    pts.push(segs[cur].to);
                    cur = n;
                }
                _ => {
                    pts.push(segs[cur].to);
                    break;
                }
            }
        }
        if is_closed {
            if pts.len() >= 3 {
                closed.push(Contour {
                    points: pts,
                    closed: true,
                });
            }
        } else {
            open.push(pts);
        }
    }
    // Bridge open chains whose end lies within BRIDGE_GAP_MM of another open
    // chain's start (or its own start).
    let near = |a: [f64; 2], b: [f64; 2]| {
        (a[0] - b[0]).abs() < BRIDGE_GAP_MM && (a[1] - b[1]).abs() < BRIDGE_GAP_MM
    };
    while let Some(mut pts) = open.pop() {
        loop {
            let end = *pts.last().expect("chains have points");
            if pts.len() > 2 && near(end, pts[0]) {
                health.bridged_gaps += 1;
                pts.pop();
                closed.push(Contour {
                    points: pts,
                    closed: true,
                });
                break;
            }
            if let Some(j) = open.iter().position(|o| near(end, o[0])) {
                health.bridged_gaps += 1;
                let next = open.swap_remove(j);
                pts.extend_from_slice(&next[1..]);
                continue;
            }
            health.open_chains += 1;
            if pts.len() >= 3 {
                closed.push(Contour {
                    points: pts,
                    closed: false,
                });
            }
            break;
        }
    }
    LayerSlice {
        contours: closed,
        health,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rs_mesh::{Vec3, cuboid};

    #[test]
    fn cube_section_is_one_ccw_rectangle() {
        let m = cuboid(Vec3::new(-1.0, -2.0, 0.0), Vec3::new(1.0, 2.0, 3.0));
        let s = SliceIndex::new(&m).slice(1.5);
        assert!(s.health.is_clean());
        assert_eq!(s.contours.len(), 1);
        let c = &s.contours[0];
        assert!(c.closed);
        assert!(
            (c.signed_area() - 8.0).abs() < 1e-9,
            "area {}",
            c.signed_area()
        );
    }

    #[test]
    fn shells_touching_along_an_edge_close_cleanly() {
        // Two cubes sharing only the vertical edge x = 1, y = 1: every
        // section passes that edge twice.
        let mut soup = cuboid(Vec3::ZERO, Vec3::new(1.0, 1.0, 1.0)).to_soup();
        soup.extend(cuboid(Vec3::new(1.0, 1.0, 0.0), Vec3::new(2.0, 2.0, 1.0)).to_soup());
        let m = Mesh::from_soup(&soup);
        let s = SliceIndex::new(&m).slice(0.5);
        assert!(s.health.is_clean(), "{:?}", s.health);
        let area: f64 = s.contours.iter().map(Contour::signed_area).sum();
        assert!((area - 2.0).abs() < 1e-9, "area {area}");
    }

    #[test]
    fn vertex_on_plane_counts_as_below() {
        let m = cuboid(Vec3::ZERO, Vec3::new(1.0, 1.0, 1.0));
        let idx = SliceIndex::new(&m);
        assert_eq!(
            idx.slice(0.0).contours.len(),
            1,
            "bottom plane: walls start above"
        );
        assert!(
            idx.slice(1.0).contours.is_empty(),
            "top plane: nothing strictly above"
        );
        assert!(idx.slice(-0.1).contours.is_empty());
    }

    #[test]
    fn hollow_box_gives_outer_ccw_and_inner_cw() {
        let mut m = cuboid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0));
        let mut inner = cuboid(Vec3::new(2.0, 2.0, 2.0), Vec3::new(8.0, 8.0, 8.0));
        for t in &mut inner.triangles {
            t.swap(1, 2); // inward-facing cavity
        }
        m.append(&inner);
        let s = SliceIndex::new(&m).slice(5.0);
        let mut areas: Vec<f64> = s.contours.iter().map(Contour::signed_area).collect();
        areas.sort_by(f64::total_cmp);
        assert_eq!(areas.len(), 2);
        assert!((areas[0] + 36.0).abs() < 1e-9 && (areas[1] - 100.0).abs() < 1e-9);
    }

    #[test]
    fn open_mesh_reports_open_chain() {
        let mut m = cuboid(Vec3::ZERO, Vec3::new(1.0, 1.0, 1.0));
        m.triangles.remove(6); // one triangle of the y = 0 side
        let s = SliceIndex::new(&m).slice(0.5);
        assert_eq!(s.health.open_chains, 1);
        assert!(!s.contours[0].closed);
    }

    #[test]
    fn parallel_matches_single_and_keeps_order() {
        let m = cuboid(Vec3::ZERO, Vec3::new(4.0, 3.0, 2.0));
        let idx = SliceIndex::new(&m);
        let zs = [1.9, 0.1, 1.0, 0.5, 3.0];
        let all = idx.slice_all(&zs);
        for (z, s) in zs.iter().zip(&all) {
            assert_eq!(&idx.slice(*z), s);
        }
    }
}
