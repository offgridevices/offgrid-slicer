//! Mesh analysis and optional repair.
//!
//! Nothing here runs implicitly: importers never modify a mesh beyond the
//! bit-exact weld. [`analyze`] only reports; each repair step is a separate
//! function (or [`repair`] with explicit [`RepairOptions`]) and reports what
//! it changed.

use crate::math::Vec3;
use crate::mesh::Mesh;
use crate::weld::FastMap;

/// Topology and geometry statistics of a mesh.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct MeshReport {
    pub vertices: usize,
    pub triangles: usize,
    /// Triangles with a repeated vertex index or out-of-range index.
    pub degenerate_triangles: usize,
    /// Triangles using the same three vertices as an earlier one (either winding).
    pub duplicate_triangles: usize,
    /// Edges used by exactly one triangle (hole borders).
    pub open_edges: usize,
    /// Edges used by more than two triangles.
    pub non_manifold_edges: usize,
    /// Two-triangle edges walked in the same direction by both (flipped faces).
    pub inconsistent_edges: usize,
    /// Edge-connected components (shells).
    pub components: usize,
    /// Closed boundary loops formed by the open edges.
    pub boundary_loops: usize,
    pub signed_volume: f64,
    pub surface_area: f64,
}

impl MeshReport {
    /// Watertight: every edge has exactly two triangles.
    pub fn is_closed(&self) -> bool {
        self.open_edges == 0 && self.non_manifold_edges == 0
    }
    /// Closed, consistently wound and free of degenerate/duplicate faces.
    pub fn is_clean(&self) -> bool {
        self.is_closed()
            && self.inconsistent_edges == 0
            && self.degenerate_triangles == 0
            && self.duplicate_triangles == 0
    }
}

fn valid_tri(t: &[u32; 3], n: usize) -> bool {
    t.iter().all(|&i| (i as usize) < n) && t[0] != t[1] && t[1] != t[2] && t[0] != t[2]
}

/// One triangle side: undirected key, face, and whether walked low→high.
#[derive(Clone, Copy)]
struct Side {
    key: u64,
    face: u32,
    forward: bool,
}

fn edge_key(a: u32, b: u32) -> (u64, bool) {
    if a < b {
        (((a as u64) << 32) | b as u64, true)
    } else {
        (((b as u64) << 32) | a as u64, false)
    }
}

/// All sides of valid triangles, sorted by undirected edge.
fn sorted_sides(mesh: &Mesh) -> Vec<Side> {
    let n = mesh.positions.len();
    let mut sides = Vec::with_capacity(mesh.triangles.len() * 3);
    for (f, t) in mesh.triangles.iter().enumerate() {
        if !valid_tri(t, n) {
            continue;
        }
        for k in 0..3 {
            let (key, forward) = edge_key(t[k], t[(k + 1) % 3]);
            sides.push(Side {
                key,
                face: f as u32,
                forward,
            });
        }
    }
    sides.sort_unstable_by_key(|s| s.key);
    sides
}

fn groups(sides: &[Side]) -> impl Iterator<Item = &[Side]> {
    sides.chunk_by(|a, b| a.key == b.key)
}

/// Union-find over `0..n` (path halving; smaller index becomes the root).
pub(crate) struct Dsu(Vec<u32>);
impl Dsu {
    pub(crate) fn new(n: usize) -> Self {
        Self((0..n as u32).collect())
    }
    pub(crate) fn find(&mut self, mut x: u32) -> u32 {
        while self.0[x as usize] != x {
            let p = self.0[self.0[x as usize] as usize];
            self.0[x as usize] = p;
            x = p;
        }
        x
    }
    pub(crate) fn union(&mut self, a: u32, b: u32) {
        let (a, b) = (self.find(a), self.find(b));
        if a != b {
            self.0[a.max(b) as usize] = a.min(b);
        }
    }
}

/// Report topology problems without changing the mesh.
pub fn analyze(mesh: &Mesh) -> MeshReport {
    let n = mesh.positions.len();
    let mut r = MeshReport {
        vertices: n,
        triangles: mesh.triangles.len(),
        signed_volume: 0.0,
        surface_area: 0.0,
        ..Default::default()
    };
    let mut seen: FastMap<u128, ()> = FastMap::default();
    for t in &mesh.triangles {
        if !valid_tri(t, n) {
            r.degenerate_triangles += 1;
            continue;
        }
        let mut s = *t;
        s.sort_unstable();
        if seen
            .insert(
                (u128::from(s[0]) << 64) | (u128::from(s[1]) << 32) | u128::from(s[2]),
                (),
            )
            .is_some()
        {
            r.duplicate_triangles += 1;
        }
        let [a, b, c] = t.map(|i| Vec3::from_f32(mesh.positions[i as usize]));
        r.signed_volume += a.dot(b.cross(c)) / 6.0;
        r.surface_area += (b - a).cross(c - a).length() * 0.5;
    }
    let sides = sorted_sides(mesh);
    let mut dsu = Dsu::new(mesh.triangles.len());
    for g in groups(&sides) {
        match g.len() {
            1 => r.open_edges += 1,
            2 => {
                if g[0].forward == g[1].forward {
                    r.inconsistent_edges += 1;
                }
            }
            _ => r.non_manifold_edges += 1,
        }
        for s in &g[1..] {
            dsu.union(g[0].face, s.face);
        }
    }
    let mut roots: Vec<u32> = mesh
        .triangles
        .iter()
        .enumerate()
        .filter(|(_, t)| valid_tri(t, n))
        .map(|(f, _)| dsu.find(f as u32))
        .collect();
    roots.sort_unstable();
    roots.dedup();
    r.components = roots.len();
    r.boundary_loops = boundary_loops(mesh).len();
    r
}

/// Remove triangles with repeated or out-of-range indices, and (when
/// `min_area > 0`) triangles whose area is at most `min_area` mm².
/// Returns how many were removed.
pub fn remove_degenerate_triangles(mesh: &mut Mesh, min_area: f64) -> usize {
    let n = mesh.positions.len();
    let before = mesh.triangles.len();
    let pos = &mesh.positions;
    mesh.triangles.retain(|t| {
        if !valid_tri(t, n) {
            return false;
        }
        if min_area > 0.0 {
            let [a, b, c] = t.map(|i| Vec3::from_f32(pos[i as usize]));
            return (b - a).cross(c - a).length() * 0.5 > min_area;
        }
        true
    });
    before - mesh.triangles.len()
}

/// Remove triangles that use the same vertex set as an earlier triangle
/// (regardless of winding). Returns how many were removed.
pub fn remove_duplicate_triangles(mesh: &mut Mesh) -> usize {
    let before = mesh.triangles.len();
    let mut seen: FastMap<u128, ()> = FastMap::default();
    mesh.triangles.retain(|t| {
        let mut s = *t;
        s.sort_unstable();
        seen.insert(
            (u128::from(s[0]) << 64) | (u128::from(s[1]) << 32) | u128::from(s[2]),
            (),
        )
        .is_none()
    });
    before - mesh.triangles.len()
}

/// Drop vertices no triangle uses (indices are compacted, order kept).
/// Returns how many were removed.
pub fn remove_unused_vertices(mesh: &mut Mesh) -> usize {
    let n = mesh.positions.len();
    let mut used = vec![false; n];
    for t in &mesh.triangles {
        for &i in t {
            if let Some(u) = used.get_mut(i as usize) {
                *u = true;
            }
        }
    }
    let mut remap = vec![u32::MAX; n];
    let mut next = 0u32;
    let mut positions = Vec::with_capacity(n);
    for (i, &u) in used.iter().enumerate() {
        if u {
            remap[i] = next;
            positions.push(mesh.positions[i]);
            next += 1;
        }
    }
    mesh.triangles
        .retain(|t| t.iter().all(|&i| (i as usize) < n));
    for t in &mut mesh.triangles {
        *t = t.map(|i| remap[i as usize]);
    }
    let removed = n - positions.len();
    mesh.positions = positions;
    removed
}

/// Merge vertices closer than `tolerance` (mm) to an earlier vertex, using a
/// uniform grid. Triangles are re-indexed (some may become degenerate; run
/// [`remove_degenerate_triangles`] afterwards). Unused vertices are dropped.
/// Returns how many vertices were merged away.
pub fn weld_within(mesh: &mut Mesh, tolerance: f32) -> usize {
    if tolerance.is_nan() || tolerance <= 0.0 || mesh.positions.is_empty() {
        return 0;
    }
    let tol = f64::from(tolerance);
    let cell = |p: [f32; 3]| p.map(|v| (f64::from(v) / tol).floor() as i64);
    let mut grid: FastMap<u128, Vec<u32>> = FastMap::default();
    let pack = |c: [i64; 3]| {
        let m = |v: i64| (v as u64 & 0x1F_FFFF_FFFF) as u128; // 37 bits each
        (m(c[0]) << 74) | (m(c[1]) << 37) | m(c[2])
    };
    let mut remap: Vec<u32> = Vec::with_capacity(mesh.positions.len());
    let mut merged = 0;
    for (i, &p) in mesh.positions.iter().enumerate() {
        let c = cell(p);
        let pv = Vec3::from_f32(p);
        let mut found = None;
        'search: for dx in -1..=1 {
            for dy in -1..=1 {
                for dz in -1..=1 {
                    if let Some(list) = grid.get(&pack([c[0] + dx, c[1] + dy, c[2] + dz])) {
                        for &j in list {
                            if (Vec3::from_f32(mesh.positions[j as usize]) - pv).length() <= tol {
                                found = Some(j);
                                break 'search;
                            }
                        }
                    }
                }
            }
        }
        match found {
            Some(j) => {
                remap.push(j);
                merged += 1;
            }
            None => {
                grid.entry(pack(c)).or_default().push(i as u32);
                remap.push(i as u32);
            }
        }
    }
    let n = mesh.positions.len();
    for t in &mut mesh.triangles {
        for i in t.iter_mut() {
            if (*i as usize) < n {
                *i = remap[*i as usize];
            }
        }
    }
    remove_unused_vertices(mesh);
    merged
}

/// Result of [`orient_consistently`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct OrientReport {
    /// Triangles whose winding was reversed.
    pub flipped: usize,
    /// Edge-connected components visited.
    pub components: usize,
    /// Components turned inside-out as a whole (negative signed volume).
    pub components_inverted: usize,
    /// Manifold edges that could not be made consistent (non-orientable
    /// surfaces such as a Möbius strip).
    pub conflicts: usize,
}

/// Make windings consistent across manifold edges (BFS per component), then
/// turn each component outward. A component not inside any other one is
/// turned so its signed volume (about its centroid) is positive. A
/// component inside another keeps its winding relative to the one around
/// it: a sealed cavity, wound against the solid around it, stays a cavity,
/// and is turned only when that solid is turned. Non-manifold edges do not
/// propagate orientation.
pub fn orient_consistently(mesh: &mut Mesh) -> OrientReport {
    let nf = mesh.triangles.len();
    let sides = sorted_sides(mesh);
    // Up to 3 manifold neighbours per face: (neighbour, walked same direction).
    let mut adj = vec![(u32::MAX, false); nf * 3];
    let mut fill = vec![0u8; nf];
    for g in groups(&sides) {
        if g.len() == 2 && g[0].face != g[1].face {
            let same = g[0].forward == g[1].forward;
            for (a, b) in [(g[0].face, g[1].face), (g[1].face, g[0].face)] {
                let k = fill[a as usize] as usize;
                if k < 3 {
                    adj[a as usize * 3 + k] = (b, same);
                    fill[a as usize] += 1;
                }
            }
        }
    }
    let n = mesh.positions.len();
    let mut state = vec![u8::MAX; nf]; // MAX = unvisited, else 0 keep / 1 flip
    let mut rep = OrientReport::default();
    let mut queue = Vec::new();
    let mut comps: Vec<Vec<u32>> = Vec::new();
    for start in 0..nf {
        if state[start] != u8::MAX || !valid_tri(&mesh.triangles[start], n) {
            continue;
        }
        state[start] = 0;
        queue.clear();
        let mut comp = Vec::new();
        queue.push(start as u32);
        while let Some(f) = queue.pop() {
            comp.push(f);
            for k in 0..fill[f as usize] as usize {
                let (g, same) = adj[f as usize * 3 + k];
                let want = state[f as usize] ^ u8::from(same);
                if state[g as usize] == u8::MAX {
                    state[g as usize] = want;
                    queue.push(g);
                } else if state[g as usize] != want {
                    rep.conflicts += 1;
                }
            }
        }
        comps.push(comp);
    }
    rep.components = comps.len();
    // Signed volume of each component about its centroid, with the chosen
    // flips.
    let volume = |comp: &[u32]| {
        let mut centroid = Vec3::ZERO;
        let mut count = 0.0;
        for &f in comp {
            for &i in &mesh.triangles[f as usize] {
                centroid = centroid + Vec3::from_f32(mesh.positions[i as usize]);
                count += 1.0;
            }
        }
        centroid = centroid / count;
        let mut vol = 0.0;
        for &f in comp {
            let [a, b, c] = mesh.triangles[f as usize]
                .map(|i| Vec3::from_f32(mesh.positions[i as usize]) - centroid);
            let v = a.dot(b.cross(c));
            vol += if state[f as usize] == 1 { -v } else { v };
        }
        vol
    };
    let volumes: Vec<f64> = comps.iter().map(|c| volume(c)).collect();
    let (parent, outer_first) = enclosing_components(mesh, &comps);
    // Whether each component is turned as a whole: one at the top level
    // when inside out; one inside another as that one is (a component's
    // encloser comes before it in `outer_first`).
    let mut turn = vec![false; comps.len()];
    for c in outer_first {
        turn[c] = match parent[c] {
            Some(p) => turn[p],
            None => volumes[c] < 0.0,
        };
    }
    for (comp, t) in comps.iter().zip(&turn) {
        if *t {
            rep.components_inverted += 1;
            for &f in comp {
                state[f as usize] ^= 1;
            }
        }
    }
    rep.conflicts /= 2; // each conflicting edge is seen from both faces
    for (t, s) in mesh.triangles.iter_mut().zip(&state) {
        if *s == 1 {
            t.swap(1, 2);
            rep.flipped += 1;
        }
    }
    rep
}

/// For each component (faces of `mesh`), the smallest other component
/// it lies inside, if any; and the components largest box first (each
/// after the one around it). A point on the component is inside another
/// when rays from it cross that one an odd number of times (most of
/// three rays agreeing, so a ray grazing an edge does not decide).
fn enclosing_components(mesh: &Mesh, comps: &[Vec<u32>]) -> (Vec<Option<usize>>, Vec<usize>) {
    let mut parent = vec![None; comps.len()];
    let p = |i: u32| Vec3::from_f32(mesh.positions[i as usize]);
    let bounds: Vec<crate::math::Aabb> = comps
        .iter()
        .map(|c| {
            let mut b = crate::math::Aabb::EMPTY;
            for &f in c {
                for &i in &mesh.triangles[f as usize] {
                    b.include(p(i));
                }
            }
            b
        })
        .collect();
    let size = |b: &crate::math::Aabb| {
        let s = b.size();
        s.x * s.y * s.z
    };
    // Only a component whose box holds another's box can enclose it; the
    // rays are cast only for those.
    let holds = |o: &crate::math::Aabb, i: &crate::math::Aabb| {
        o.min.x <= i.min.x
            && o.min.y <= i.min.y
            && o.min.z <= i.min.z
            && o.max.x >= i.max.x
            && o.max.y >= i.max.y
            && o.max.z >= i.max.z
    };
    let mut order: Vec<usize> = (0..comps.len()).collect();
    order.sort_by(|&a, &b| size(&bounds[a]).total_cmp(&size(&bounds[b])));
    let outer_first: Vec<usize> = order.iter().rev().copied().collect();
    if comps.len() < 2 {
        return (parent, outer_first);
    }
    let encloses = |e: usize, c: usize| {
        e != c && size(&bounds[e]) > size(&bounds[c]) && holds(&bounds[e], &bounds[c])
    };
    // Only a component whose box holds another's box can enclose it; with
    // few components the boxes say which to cast rays for.
    let need: Vec<bool> = if comps.len() <= 4096 {
        (0..comps.len())
            .map(|c| (0..comps.len()).any(|e| encloses(e, c)))
            .collect()
    } else {
        vec![true; comps.len()]
    };
    if !need.contains(&true) {
        return (parent, outer_first);
    }
    let mut comp_of = vec![u32::MAX; mesh.triangles.len()];
    for (k, c) in comps.iter().enumerate() {
        for &f in c {
            comp_of[f as usize] = k as u32;
        }
    }
    let bvh = crate::Bvh::build(mesh);
    let dirs = [
        Vec3::new(0.577_31, 0.577_47, 0.577_19),
        Vec3::new(-0.613_1, 0.352_9, 0.706_3),
        Vec3::new(0.267_26, -0.801_78, -0.534_52),
    ];
    let mut hits = Vec::new();
    let mut crossings: FastMap<u32, u32> = FastMap::default();
    let mut votes: FastMap<u32, u8> = FastMap::default();
    for c in (0..comps.len()).filter(|&c| need[c]) {
        // The centre of the component's largest face.
        let Some(at) = comps[c]
            .iter()
            .map(|&f| {
                let [a, b, cc] = mesh.triangles[f as usize].map(p);
                ((b - a).cross(cc - a).length(), (a + b + cc) / 3.0)
            })
            .max_by(|x, y| x.0.total_cmp(&y.0))
            .filter(|(area, _)| *area > 0.0)
            .map(|(_, at)| at)
        else {
            continue;
        };
        votes.clear();
        for dir in dirs {
            bvh.ray_hits(at, dir, 1e12, &mut hits);
            crossings.clear();
            for h in &hits {
                *crossings.entry(comp_of[h.triangle as usize]).or_default() += 1;
            }
            for (&e, &k) in &crossings {
                if k % 2 == 1 {
                    *votes.entry(e).or_default() += 1;
                }
            }
        }
        // The nearest around it: the smallest enclosing one.
        parent[c] = votes
            .iter()
            .filter(|(e, v)| **v >= 2 && (**e as usize) < comps.len() && encloses(**e as usize, c))
            .map(|(e, _)| *e as usize)
            .min_by(|&a, &b| size(&bounds[a]).total_cmp(&size(&bounds[b])));
    }
    (parent, outer_first)
}

/// Closed loops of open edges, each as vertex indices ordered so that a
/// fan/ear triangulation in that order matches the surrounding winding.
pub fn boundary_loops(mesh: &Mesh) -> Vec<Vec<u32>> {
    let n = mesh.positions.len();
    let sides = sorted_sides(mesh);
    // Hole edges run opposite to the border triangle's edge: b→a.
    let mut next: FastMap<u32, Vec<u32>> = FastMap::default();
    let mut edges = 0usize;
    for g in groups(&sides) {
        if g.len() == 1 {
            let lo = (g[0].key >> 32) as u32;
            let hi = g[0].key as u32;
            let (a, b) = if g[0].forward { (lo, hi) } else { (hi, lo) };
            next.entry(b).or_default().push(a);
            edges += 1;
        }
    }
    let _ = n;
    let mut loops = Vec::new();
    let mut starts: Vec<u32> = next.keys().copied().collect();
    starts.sort_unstable();
    for s in starts {
        while let Some(first) = next.get_mut(&s).and_then(|v| v.pop()) {
            let mut lp = vec![s];
            let mut cur = first;
            let mut closed = false;
            for _ in 0..=edges {
                if cur == s {
                    closed = true;
                    break;
                }
                lp.push(cur);
                match next.get_mut(&cur).and_then(|v| v.pop()) {
                    Some(nx) => cur = nx,
                    None => break,
                }
            }
            if closed && lp.len() >= 3 {
                loops.push(lp);
            }
        }
    }
    loops
}

/// Result of [`fill_holes`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct FillReport {
    pub loops_found: usize,
    pub loops_filled: usize,
    pub triangles_added: usize,
}

/// Close boundary loops of at most `max_edges` edges by ear clipping in the
/// loop's best-fit plane (fan triangulation if ear clipping gets stuck).
/// No vertices are added.
pub fn fill_holes(mesh: &mut Mesh, max_edges: usize) -> FillReport {
    let loops = boundary_loops(mesh);
    let mut rep = FillReport {
        loops_found: loops.len(),
        ..Default::default()
    };
    for lp in loops {
        if lp.len() > max_edges {
            continue;
        }
        let tris = triangulate_loop(mesh, &lp);
        rep.triangles_added += tris.len();
        rep.loops_filled += 1;
        mesh.triangles.extend(tris);
    }
    rep
}

fn triangulate_loop(mesh: &Mesh, lp: &[u32]) -> Vec<[u32; 3]> {
    let pts: Vec<Vec3> = lp
        .iter()
        .map(|&i| Vec3::from_f32(mesh.positions[i as usize]))
        .collect();
    // Newell normal: points along the right-hand normal of the loop order.
    let mut nrm = Vec3::ZERO;
    for i in 0..pts.len() {
        let (a, b) = (pts[i], pts[(i + 1) % pts.len()]);
        nrm = nrm
            + Vec3::new(
                (a.y - b.y) * (a.z + b.z),
                (a.z - b.z) * (a.x + b.x),
                (a.x - b.x) * (a.y + b.y),
            );
    }
    let nrm = nrm.normalized();
    let fan = || {
        (1..lp.len() - 1)
            .map(|i| [lp[0], lp[i], lp[i + 1]])
            .collect::<Vec<_>>()
    };
    if nrm == Vec3::ZERO {
        return fan();
    }
    let helper = if nrm.x.abs() < 0.9 { Vec3::X } else { Vec3::Y };
    let u = helper.cross(nrm).normalized();
    let v = nrm.cross(u);
    let p2: Vec<(f64, f64)> = pts.iter().map(|p| (p.dot(u), p.dot(v))).collect();
    let cross = |a: usize, b: usize, c: usize| {
        let (ax, ay) = p2[a];
        let (bx, by) = p2[b];
        let (cx, cy) = p2[c];
        (bx - ax) * (cy - ay) - (by - ay) * (cx - ax)
    };
    let mut idx: Vec<usize> = (0..lp.len()).collect();
    let mut out = Vec::with_capacity(lp.len() - 2);
    let mut guard = 0;
    while idx.len() > 3 && guard < lp.len() * lp.len() {
        guard += 1;
        let m = idx.len();
        let mut clipped = false;
        for k in 0..m {
            let (a, b, c) = (idx[(k + m - 1) % m], idx[k], idx[(k + 1) % m]);
            if cross(a, b, c) <= 0.0 {
                continue; // reflex or flat corner
            }
            let inside = idx.iter().any(|&q| {
                q != a
                    && q != b
                    && q != c
                    && cross(a, b, q) >= 0.0
                    && cross(b, c, q) >= 0.0
                    && cross(c, a, q) >= 0.0
            });
            if inside {
                continue;
            }
            out.push([lp[a], lp[b], lp[c]]);
            idx.remove(k);
            clipped = true;
            break;
        }
        if !clipped {
            return fan();
        }
    }
    if idx.len() == 3 {
        out.push([lp[idx[0]], lp[idx[1]], lp[idx[2]]]);
    }
    out
}

/// Remove loose pieces (shells sharing no vertex with the rest) enclosing
/// less than `min_volume` mm³; the largest piece always stays. Returns how
/// many pieces went.
pub fn remove_small_shells(mesh: &mut Mesh, min_volume: f64) -> usize {
    let nv = mesh.positions.len();
    let valid = |t: &[u32; 3]| t.iter().all(|&i| (i as usize) < nv);
    let mut dsu = Dsu::new(nv);
    for t in mesh.triangles.iter().filter(|t| valid(t)) {
        dsu.union(t[0], t[1]);
        dsu.union(t[0], t[2]);
    }
    let p = |i: u32| Vec3::from_f32(mesh.positions[i as usize]);
    let mut volume: FastMap<u32, f64> = FastMap::default();
    for t in mesh.triangles.iter().filter(|t| valid(t)) {
        let v = p(t[0]).dot(p(t[1]).cross(p(t[2]))) / 6.0;
        *volume.entry(dsu.find(t[0])).or_default() += v;
    }
    let largest = volume
        .iter()
        .max_by(|a, b| a.1.abs().total_cmp(&b.1.abs()))
        .map(|(r, _)| *r);
    let small: std::collections::HashSet<u32> = volume
        .iter()
        .filter(|(r, v)| Some(**r) != largest && v.abs() < min_volume)
        .map(|(r, _)| *r)
        .collect();
    if small.is_empty() {
        return 0;
    }
    mesh.triangles
        .retain(|t| !valid(t) || !small.contains(&dsu.find(t[0])));
    remove_unused_vertices(mesh);
    small.len()
}

/// Sample faces of a piece tested by [`remove_hidden_shells`].
const HIDDEN_SAMPLES: usize = 24;

/// Remove pieces that lie wholly inside another piece of the model, where
/// nothing of them can be seen or printed ("delete invisible surfaces").
/// A piece counts as hidden when sample points just
/// inside each of its faces are all enclosed by the rest of the mesh.
/// Inside-out pieces (a hollow's cavity) are never removed, and a piece in
/// a cavity is not enclosed, so it stays. Returns how many pieces went.
pub fn remove_hidden_shells(mesh: &mut Mesh) -> usize {
    let nv = mesh.positions.len();
    if mesh
        .triangles
        .iter()
        .any(|t| t.iter().any(|&i| i as usize >= nv))
    {
        return 0;
    }
    let mut dsu = Dsu::new(nv);
    for t in &mesh.triangles {
        dsu.union(t[0], t[1]);
        dsu.union(t[0], t[2]);
    }
    let root: Vec<u32> = mesh.triangles.iter().map(|t| dsu.find(t[0])).collect();
    let mut faces: FastMap<u32, Vec<usize>> = FastMap::default();
    for (k, r) in root.iter().enumerate() {
        faces.entry(*r).or_default().push(k);
    }
    if faces.len() < 2 {
        return 0;
    }
    let p = |i: u32| Vec3::from_f32(mesh.positions[i as usize]);
    let bvh = crate::Bvh::build(mesh);
    let size = mesh.bounds().size();
    let inset = 1e-4 * size.x.max(size.y).max(size.z).max(1.0);
    // Odd direction, so rays do not run along edges of axis-aligned faces.
    let dir = Vec3::new(0.577_31, 0.577_47, 0.577_19);
    let mut hits = Vec::new();
    let mut hidden = std::collections::HashSet::new();
    for (r, tris) in &faces {
        let volume: f64 = tris
            .iter()
            .map(|&k| {
                let [a, b, c] = mesh.triangles[k];
                p(a).dot(p(b).cross(p(c))) / 6.0
            })
            .sum();
        if volume <= 0.0 {
            continue;
        }
        let step = (tris.len() / HIDDEN_SAMPLES).max(1);
        let enclosed = tris.iter().step_by(step).all(|&k| {
            let [a, b, c] = mesh.triangles[k].map(p);
            let n = (b - a).cross(c - a);
            if n.length() <= 1e-12 {
                return true;
            }
            let at = (a + b + c) / 3.0 - n.normalized() * inset;
            bvh.ray_hits(at, dir, 1e9, &mut hits);
            // Winding of the other pieces around the point.
            let w: i32 = hits
                .iter()
                .filter(|h| root[h.triangle as usize] != *r)
                .map(|h| if h.front_face { -1 } else { 1 })
                .sum();
            w > 0
        });
        if enclosed {
            hidden.insert(*r);
        }
    }
    if hidden.is_empty() {
        return 0;
    }
    let mut k = 0;
    mesh.triangles.retain(|_| {
        k += 1;
        !hidden.contains(&root[k - 1])
    });
    remove_unused_vertices(mesh);
    hidden.len()
}

/// Which repair steps to run. All default to off: repair is opt-in.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct RepairOptions {
    /// Merge vertices within this distance (mm).
    pub weld_tolerance: Option<f32>,
    /// Remove degenerate triangles; the value is the minimum area (0 = only
    /// repeated-index triangles).
    pub remove_degenerate: Option<f64>,
    pub remove_duplicates: bool,
    pub orient: bool,
    /// Fill boundary loops with at most this many edges.
    pub fill_holes_max_edges: Option<usize>,
    /// Remove loose pieces smaller than this (mm³).
    pub remove_small_shells: Option<f64>,
    /// Remove pieces wholly inside other pieces.
    pub remove_hidden_shells: bool,
}

/// What [`repair`] changed, plus before/after analysis.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct RepairReport {
    pub before: MeshReport,
    pub after: MeshReport,
    pub vertices_merged: usize,
    pub degenerate_removed: usize,
    pub duplicates_removed: usize,
    pub orient: OrientReport,
    pub fill: FillReport,
    pub small_shells_removed: usize,
    pub hidden_shells_removed: usize,
}

/// Run the selected repair steps on a copy of `mesh`.
pub fn repair(mesh: &Mesh, opts: &RepairOptions) -> (Mesh, RepairReport) {
    let mut m = mesh.clone();
    let mut r = RepairReport {
        before: analyze(mesh),
        ..Default::default()
    };
    if let Some(tol) = opts.weld_tolerance {
        r.vertices_merged = weld_within(&mut m, tol);
    }
    if let Some(min_area) = opts.remove_degenerate {
        r.degenerate_removed = remove_degenerate_triangles(&mut m, min_area);
    }
    if opts.remove_duplicates {
        r.duplicates_removed = remove_duplicate_triangles(&mut m);
    }
    if opts.orient {
        r.orient = orient_consistently(&mut m);
    }
    if let Some(max) = opts.fill_holes_max_edges {
        r.fill = fill_holes(&mut m, max);
    }
    if opts.remove_hidden_shells {
        r.hidden_shells_removed = remove_hidden_shells(&mut m);
    }
    if let Some(min) = opts.remove_small_shells {
        r.small_shells_removed = remove_small_shells(&mut m, min);
    }
    r.after = analyze(&m);
    (m, r)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mesh::cuboid;

    fn cube() -> Mesh {
        cuboid(Vec3::ZERO, Vec3::new(1.0, 2.0, 3.0))
    }

    #[test]
    fn small_loose_pieces_go_the_largest_stays() {
        let mut m = cube();
        let speck = cuboid(Vec3::new(5.0, 0.0, 0.0), Vec3::new(5.1, 0.1, 0.1));
        let n = m.positions.len() as u32;
        m.positions.extend(speck.positions);
        m.triangles
            .extend(speck.triangles.iter().map(|t| t.map(|i| i + n)));
        let mut both = m.clone();
        assert_eq!(remove_small_shells(&mut both, 0.01), 1);
        assert_eq!(both.triangles.len(), 12);
        assert!((both.signed_volume() - 6.0).abs() < 1e-6);
        // Nothing is small enough: all stays; the largest stays always.
        assert_eq!(remove_small_shells(&mut m.clone(), 1e-6), 0);
        assert_eq!(remove_small_shells(&mut m, 100.0), 1);
        assert_eq!(m.triangles.len(), 12);
    }

    fn with(mut m: Mesh, other: &Mesh) -> Mesh {
        let n = m.positions.len() as u32;
        m.positions.extend(&other.positions);
        m.triangles
            .extend(other.triangles.iter().map(|t| t.map(|i| i + n)));
        m
    }

    #[test]
    fn pieces_inside_others_go_cavities_and_overlaps_stay() {
        let outer = cuboid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0));
        let inner = cuboid(Vec3::new(3.0, 3.0, 3.0), Vec3::new(5.0, 5.0, 5.0));
        let mut m = with(outer.clone(), &inner);
        assert_eq!(remove_hidden_shells(&mut m), 1);
        assert_eq!(m.triangles.len(), 12);
        assert!((m.signed_volume() - 1000.0).abs() < 1e-6);
        // Half sticking out: stays.
        let mut m = with(
            outer.clone(),
            &cuboid(Vec3::new(8.0, 8.0, 8.0), Vec3::new(12.0, 12.0, 12.0)),
        );
        assert_eq!(remove_hidden_shells(&mut m), 0);
        // A hollow: the cavity (inside out) stays, and so does a piece
        // floating in it, which a print would show.
        let mut cavity = cuboid(Vec3::new(1.0, 1.0, 1.0), Vec3::new(9.0, 9.0, 9.0));
        for t in &mut cavity.triangles {
            t.swap(1, 2);
        }
        let hollow = with(outer.clone(), &cavity);
        let mut m = with(hollow.clone(), &inner);
        assert_eq!(remove_hidden_shells(&mut m), 0);
        let mut m = hollow;
        assert_eq!(remove_hidden_shells(&mut m), 0);
        // Apart: stays.
        let mut m = with(
            outer,
            &cuboid(Vec3::new(20.0, 20.0, 20.0), Vec3::new(21.0, 21.0, 21.0)),
        );
        assert_eq!(remove_hidden_shells(&mut m), 0);
    }

    #[test]
    fn cube_is_clean() {
        let r = analyze(&cube());
        assert!(r.is_clean(), "{r:?}");
        assert_eq!((r.components, r.boundary_loops), (1, 0));
        assert!((r.signed_volume - 6.0).abs() < 1e-9);
    }

    #[test]
    fn detects_and_fixes_flipped_faces() {
        let mut m = cube();
        m.triangles[3].swap(1, 2);
        m.triangles[7].swap(0, 1);
        assert_eq!(analyze(&m).inconsistent_edges, 6);
        let o = orient_consistently(&mut m);
        assert_eq!(o.flipped, 2);
        assert!(analyze(&m).is_clean());
        // Whole mesh inside out → inverted as a component.
        let mut inv = cube();
        for t in &mut inv.triangles {
            t.swap(1, 2);
        }
        let o = orient_consistently(&mut inv);
        assert_eq!((o.flipped, o.components_inverted), (12, 1));
        assert!(inv.signed_volume() > 0.0);
    }

    #[test]
    fn fills_holes_and_removes_junk() {
        let mut m = cube();
        m.triangles.remove(2);
        m.triangles.remove(2); // top face gone
        let r = analyze(&m);
        assert_eq!((r.open_edges, r.boundary_loops), (4, 1));
        let f = fill_holes(&mut m, 100);
        assert_eq!((f.loops_filled, f.triangles_added), (1, 2));
        let r = analyze(&m);
        assert!(r.is_clean(), "{r:?}");
        assert!((r.signed_volume - 6.0).abs() < 1e-9);

        let mut d = cube();
        d.triangles.push(d.triangles[0]);
        d.triangles.push([0, 0, 1]);
        let r = analyze(&d);
        assert_eq!((r.duplicate_triangles, r.degenerate_triangles), (1, 1));
        assert_eq!(remove_degenerate_triangles(&mut d, 0.0), 1);
        assert_eq!(remove_duplicate_triangles(&mut d), 1);
        assert!(analyze(&d).is_clean());
    }

    #[test]
    fn concave_hole_is_ear_clipped() {
        // An L-shaped hole in the z=0 plane, bordered by a ring of triangles.
        let pts = [[0., 0.], [2., 0.], [2., 1.], [1., 1.], [1., 2.], [0., 2.]];
        let mut m = Mesh::default();
        for p in pts {
            m.positions.push([p[0], p[1], 0.0]);
        }
        // Extrude the outline up and wall it, leaving the bottom open.
        for p in pts {
            m.positions.push([p[0], p[1], 1.0]);
        }
        for i in 0..6u32 {
            let j = (i + 1) % 6;
            m.triangles.push([i, j, j + 6]);
            m.triangles.push([i, j + 6, i + 6]);
        }
        // Close the top with a hand triangulation (CCW from above).
        for t in [[6, 7, 8], [6, 8, 9], [6, 9, 10], [6, 10, 11]] {
            m.triangles.push(t);
        }
        assert_eq!(analyze(&m).boundary_loops, 1);
        fill_holes(&mut m, 10);
        let r = analyze(&m);
        assert!(r.is_clean(), "{r:?}");
        assert!((r.signed_volume - 3.0).abs() < 1e-6, "{}", r.signed_volume);
    }

    #[test]
    fn weld_with_tolerance() {
        let mut m = cube();
        let n = m.positions.len() as u32;
        // Duplicate vertex 0 slightly offset and use it in one triangle.
        let p = m.positions[0];
        m.positions.push([p[0] + 1e-5, p[1], p[2]]);
        for t in &mut m.triangles {
            if t[0] == 0 {
                t[0] = n;
                break;
            }
        }
        assert!(!analyze(&m).is_closed());
        assert_eq!(weld_within(&mut m, 1e-4), 1);
        assert!(analyze(&m).is_clean());
        assert_eq!(m.positions.len(), 8);
    }
}
