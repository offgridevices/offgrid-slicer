//! Triangulation of planar polygons with holes, used to cap cut faces.
//!
//! Input is a set of closed loops over 2-D points with the region to fill on
//! the left of every directed edge (outer outlines counter-clockwise, holes
//! clockwise, islands in holes counter-clockwise again). The output uses
//! exactly the loop edges, each once and in the loop direction, so the
//! triangles close the surface the loops were cut from without cracks.
//!
//! Method: holes are bridged into their enclosing outline (a ray to the left
//! from the hole's leftmost vertex finds a visible outline vertex), then ears
//! are clipped. Ear tests look only at vertices near the ear along a Z-order
//! curve, so large outlines stay fast. When no ear is left (degenerate or
//! self-touching input), zero-area corners are consumed, local
//! self-intersections are cut off, and finally the polygon is split along a
//! valid diagonal or fanned. Every fallback still emits each loop edge once,
//! so the result is always watertight; only its geometric quality degrades.

const NIL: u32 = u32::MAX;
/// Above this many vertices ear tests use the Z-order index.
const HASH_THRESHOLD: usize = 80;
/// Ring-walk steps allowed when searching for a splitting diagonal.
const SPLIT_WORK: usize = 20_000_000;
/// Nested splits allowed before fanning (bounds recursion).
const MAX_SPLIT_DEPTH: u32 = 64;

#[derive(Clone, Copy)]
struct Node {
    /// Point index (the caller's local vertex id).
    id: u32,
    x: f64,
    y: f64,
    prev: u32,
    next: u32,
    /// Z-order key and neighbours along the Z-order list.
    z: u32,
    pz: u32,
    nz: u32,
}

/// Triangulate `loops` (indices into `pts`). Returns triangles of point
/// indices wound like the loops (counter-clockwise for outer outlines).
/// Outlines may bend in (concave): each point of the filled region is
/// covered once, by triangles that all wind the same way.
pub fn triangulate_loops(pts: &[[f64; 2]], loops: &[Vec<u32>]) -> Vec<[u32; 3]> {
    let total: usize = loops.iter().map(Vec::len).sum();
    let mut out = Vec::with_capacity(total + 2 * loops.len());
    let loops: Vec<&Vec<u32>> = loops.iter().filter(|l| l.len() >= 3).collect();
    let area: Vec<f64> = loops.iter().map(|l| signed_area(pts, l)).collect();
    let bbox: Vec<[f64; 4]> = loops.iter().map(|l| loop_bbox(pts, l)).collect();
    let mut outers: Vec<usize> = (0..loops.len()).filter(|&i| area[i] >= 0.0).collect();
    // Smallest first, so a hole goes to the innermost outline containing it.
    outers.sort_by(|&a, &b| area[a].total_cmp(&area[b]));
    let mut holes_of: Vec<Vec<usize>> = vec![Vec::new(); loops.len()];
    let mut orphans = Vec::new();
    for h in (0..loops.len()).filter(|&i| area[i] < 0.0) {
        let hb = bbox[h];
        let owner = outers.iter().copied().find(|&o| {
            let ob = bbox[o];
            ob[0] <= hb[0]
                && ob[1] <= hb[1]
                && ob[2] >= hb[2]
                && ob[3] >= hb[3]
                && area[o] >= -area[h]
                && loop_inside(pts, loops[h], loops[o])
        });
        match owner {
            Some(o) => holes_of[o].push(h),
            None => orphans.push(h),
        }
    }
    for &o in &outers {
        let holes: Vec<&[u32]> = holes_of[o].iter().map(|&h| loops[h].as_slice()).collect();
        Tess::new(pts, 1.0, &mut out).polygon(loops[o], &holes);
    }
    // A clockwise loop that no outline contains (inside-out input): fill it
    // in a mirrored frame so it is counter-clockwise there; the triangles
    // keep the loop's own (clockwise) direction.
    for h in orphans {
        Tess::new(pts, -1.0, &mut out).polygon(loops[h], &[]);
    }
    out
}

fn signed_area(pts: &[[f64; 2]], l: &[u32]) -> f64 {
    let mut a = 0.0;
    let mut j = l.len() - 1;
    for i in 0..l.len() {
        let (p, q) = (pts[l[j] as usize], pts[l[i] as usize]);
        a += (p[0] - q[0]) * (p[1] + q[1]);
        j = i;
    }
    a * 0.5
}

fn loop_bbox(pts: &[[f64; 2]], l: &[u32]) -> [f64; 4] {
    let mut b = [
        f64::INFINITY,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::NEG_INFINITY,
    ];
    for &i in l {
        let p = pts[i as usize];
        b[0] = b[0].min(p[0]);
        b[1] = b[1].min(p[1]);
        b[2] = b[2].max(p[0]);
        b[3] = b[3].max(p[1]);
    }
    b
}

/// Point in polygon: `Some(inside)`, or `None` when `p` is on the boundary.
fn point_in_loop(pts: &[[f64; 2]], l: &[u32], p: [f64; 2]) -> Option<bool> {
    let mut inside = false;
    let mut j = l.len() - 1;
    for i in 0..l.len() {
        let (a, b) = (pts[l[j] as usize], pts[l[i] as usize]);
        j = i;
        let cr = (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0]);
        if cr == 0.0
            && p[0] >= a[0].min(b[0])
            && p[0] <= a[0].max(b[0])
            && p[1] >= a[1].min(b[1])
            && p[1] <= a[1].max(b[1])
        {
            return None;
        }
        if (a[1] > p[1]) != (b[1] > p[1]) {
            let x = a[0] + (p[1] - a[1]) * (b[0] - a[0]) / (b[1] - a[1]);
            if p[0] < x {
                inside = !inside;
            }
        }
    }
    Some(inside)
}

/// Is loop `inner` inside loop `outer`? Decided by the first vertex of
/// `inner` that is not on `outer` (loops may touch at vertices); an inner
/// loop lying entirely on the outer boundary counts as inside.
fn loop_inside(pts: &[[f64; 2]], inner: &[u32], outer: &[u32]) -> bool {
    for &i in inner {
        if let Some(r) = point_in_loop(pts, outer, pts[i as usize]) {
            return r;
        }
    }
    // All vertices on the boundary: test an edge midpoint.
    for w in inner.windows(2) {
        let (a, b) = (pts[w[0] as usize], pts[w[1] as usize]);
        let m = [(a[0] + b[0]) * 0.5, (a[1] + b[1]) * 0.5];
        if let Some(r) = point_in_loop(pts, outer, m) {
            return r;
        }
    }
    true
}

struct Tess<'a> {
    pts: &'a [[f64; 2]],
    flip: f64,
    nodes: Vec<Node>,
    out: &'a mut Vec<[u32; 3]>,
    hashed: bool,
    depth: u32,
    min_x: f64,
    min_y: f64,
    inv_size: f64,
}

impl<'a> Tess<'a> {
    fn new(pts: &'a [[f64; 2]], flip: f64, out: &'a mut Vec<[u32; 3]>) -> Self {
        Self {
            pts,
            flip,
            nodes: Vec::new(),
            out,
            hashed: false,
            depth: 0,
            min_x: 0.0,
            min_y: 0.0,
            inv_size: 0.0,
        }
    }

    fn polygon(&mut self, outer: &[u32], holes: &[&[u32]]) {
        let n: usize = outer.len() + holes.iter().map(|h| h.len()).sum::<usize>();
        self.nodes.reserve(n + 2 * holes.len() + 8);
        let start = self.ring(outer);
        let start = if holes.is_empty() {
            start
        } else {
            self.eliminate_holes(start, holes)
        };
        if n > HASH_THRESHOLD {
            let (mut x0, mut y0, mut x1, mut y1) = (
                f64::INFINITY,
                f64::INFINITY,
                f64::NEG_INFINITY,
                f64::NEG_INFINITY,
            );
            for nd in &self.nodes {
                x0 = x0.min(nd.x);
                y0 = y0.min(nd.y);
                x1 = x1.max(nd.x);
                y1 = y1.max(nd.y);
            }
            let size = (x1 - x0).max(y1 - y0);
            if size > 0.0 && size.is_finite() {
                self.hashed = true;
                self.min_x = x0;
                self.min_y = y0;
                self.inv_size = 32767.0 / size;
            }
        }
        self.clip(start, 0);
    }

    fn add_node(&mut self, id: u32) -> u32 {
        let p = self.pts[id as usize];
        let k = self.nodes.len() as u32;
        self.nodes.push(Node {
            id,
            x: p[0],
            y: p[1] * self.flip,
            prev: k,
            next: k,
            z: 0,
            pz: NIL,
            nz: NIL,
        });
        k
    }

    /// A circular list in the given order; returns its first node.
    fn ring(&mut self, ids: &[u32]) -> u32 {
        let first = self.add_node(ids[0]);
        let mut last = first;
        for &id in &ids[1..] {
            let k = self.add_node(id);
            self.nodes[k as usize].prev = last;
            self.nodes[last as usize].next = k;
            last = k;
        }
        self.nodes[last as usize].next = first;
        self.nodes[first as usize].prev = last;
        first
    }

    #[inline]
    fn n(&self, i: u32) -> &Node {
        &self.nodes[i as usize]
    }

    /// Twice the signed area of a→b→c (positive: left turn).
    #[inline]
    fn cross(&self, a: u32, b: u32, c: u32) -> f64 {
        let (a, b, c) = (self.n(a), self.n(b), self.n(c));
        (b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x)
    }

    #[inline]
    fn same_point(&self, a: u32, b: u32) -> bool {
        let (a, b) = (self.n(a), self.n(b));
        a.x == b.x && a.y == b.y
    }

    fn emit(&mut self, a: u32, b: u32, c: u32) {
        let t = [self.n(a).id, self.n(b).id, self.n(c).id];
        self.out.push(t);
    }

    fn remove(&mut self, i: u32) {
        let Node {
            prev, next, pz, nz, ..
        } = *self.n(i);
        self.nodes[prev as usize].next = next;
        self.nodes[next as usize].prev = prev;
        if pz != NIL {
            self.nodes[pz as usize].nz = nz;
        }
        if nz != NIL {
            self.nodes[nz as usize].pz = pz;
        }
    }

    fn z_key(&self, x: f64, y: f64) -> u32 {
        let spread = |v: f64| {
            let mut v = (v.clamp(0.0, 32767.0)) as u32;
            v = (v | (v << 8)) & 0x00FF_00FF;
            v = (v | (v << 4)) & 0x0F0F_0F0F;
            v = (v | (v << 2)) & 0x3333_3333;
            (v | (v << 1)) & 0x5555_5555
        };
        spread((x - self.min_x) * self.inv_size) | (spread((y - self.min_y) * self.inv_size) << 1)
    }

    /// Rebuild the Z-order list over the ring containing `start`.
    fn index_curve(&mut self, start: u32) {
        let mut ring = Vec::new();
        let mut p = start;
        loop {
            ring.push(p);
            let (x, y) = (self.n(p).x, self.n(p).y);
            self.nodes[p as usize].z = self.z_key(x, y);
            p = self.n(p).next;
            if p == start {
                break;
            }
        }
        ring.sort_unstable_by_key(|&i| self.n(i).z);
        for (k, &i) in ring.iter().enumerate() {
            let node = &mut self.nodes[i as usize];
            node.pz = if k == 0 { NIL } else { ring[k - 1] };
            node.nz = ring.get(k + 1).copied().unwrap_or(NIL);
        }
    }

    fn ring_len(&self, start: u32) -> usize {
        let mut k = 1;
        let mut p = self.n(start).next;
        while p != start {
            k += 1;
            p = self.n(p).next;
        }
        k
    }

    /// Ear clipping with the fallback passes described in the module docs.
    fn clip(&mut self, start: u32, pass: u8) {
        if pass == 0 && self.hashed {
            self.index_curve(start);
        }
        let mut ear = start;
        let mut stop = ear;
        while self.n(ear).prev != self.n(ear).next {
            let prev = self.n(ear).prev;
            let next = self.n(ear).next;
            let is_ear = if self.hashed {
                self.is_ear_hashed(ear)
            } else {
                self.is_ear(ear)
            };
            if is_ear {
                self.emit(prev, ear, next);
                self.remove(ear);
                // Skip the next vertex: gives fewer sliver triangles.
                ear = self.n(next).next;
                stop = ear;
                continue;
            }
            ear = next;
            if ear == stop {
                match pass {
                    0 => {
                        if let Some(s) = self.consume_flat(ear) {
                            self.clip(s, 1);
                        }
                    }
                    1 => {
                        let s = self.cure_local_intersections(ear);
                        if self.n(s).prev != self.n(s).next {
                            self.clip(s, 2);
                        }
                    }
                    _ => self.split(ear),
                }
                return;
            }
        }
    }

    /// Closed point-in-triangle test for a counter-clockwise triangle.
    #[inline]
    fn in_tri(&self, a: u32, b: u32, c: u32, p: u32) -> bool {
        self.cross(a, b, p) >= 0.0 && self.cross(b, c, p) >= 0.0 && self.cross(c, a, p) >= 0.0
    }

    /// `p` blocks the ear a-b-c when it lies in the closed triangle and is
    /// not one of its corners.
    #[inline]
    fn blocks(&self, a: u32, b: u32, c: u32, p: u32) -> bool {
        !self.same_point(p, a)
            && !self.same_point(p, b)
            && !self.same_point(p, c)
            && self.in_tri(a, b, c, p)
    }

    fn is_ear(&self, ear: u32) -> bool {
        let (a, c) = (self.n(ear).prev, self.n(ear).next);
        if self.cross(a, ear, c) <= 0.0 {
            return false;
        }
        let mut p = self.n(c).next;
        while p != a {
            if self.blocks(a, ear, c, p) {
                return false;
            }
            p = self.n(p).next;
        }
        true
    }

    fn is_ear_hashed(&self, ear: u32) -> bool {
        let (a, b, c) = (self.n(ear).prev, ear, self.n(ear).next);
        if self.cross(a, b, c) <= 0.0 {
            return false;
        }
        let (na, nb, nc) = (self.n(a), self.n(b), self.n(c));
        let min_z = self.z_key(na.x.min(nb.x).min(nc.x), na.y.min(nb.y).min(nc.y));
        let max_z = self.z_key(na.x.max(nb.x).max(nc.x), na.y.max(nb.y).max(nc.y));
        let mut p = nb.pz;
        while p != NIL && self.n(p).z >= min_z {
            if p != a && p != c && self.blocks(a, b, c, p) {
                return false;
            }
            p = self.n(p).pz;
        }
        let mut q = nb.nz;
        while q != NIL && self.n(q).z <= max_z {
            if q != a && q != c && self.blocks(a, b, c, q) {
                return false;
            }
            q = self.n(q).nz;
        }
        true
    }

    /// Emit zero-area triangles for flat corners and repeated points (they
    /// can never be ears) and drop those vertices. Returns a remaining node,
    /// or `None` once the ring is used up.
    fn consume_flat(&mut self, start: u32) -> Option<u32> {
        let mut p = start;
        let mut end = start;
        loop {
            if self.n(p).prev == self.n(p).next {
                return None;
            }
            let (a, c) = (self.n(p).prev, self.n(p).next);
            if self.same_point(p, c) || self.cross(a, p, c) == 0.0 {
                self.emit(a, p, c);
                self.remove(p);
                p = a;
                end = a;
                continue;
            }
            p = c;
            if p == end {
                return Some(p);
            }
        }
    }

    /// Where edges a→p and p.next→b cross, cut off the two triangles
    /// a-p-p.next and a-p.next-b.
    fn cure_local_intersections(&mut self, start: u32) -> u32 {
        let mut start = start;
        let mut p = start;
        let mut len = self.ring_len(start);
        loop {
            let a = self.n(p).prev;
            let pn = self.n(p).next;
            let b = self.n(pn).next;
            if len < 4 {
                return p;
            }
            if !self.same_point(a, b)
                && self.segments_cross(a, p, pn, b)
                && self.locally_inside(a, b)
                && self.locally_inside(b, a)
            {
                self.emit(a, p, pn);
                self.emit(a, pn, b);
                self.remove(p);
                self.remove(pn);
                len -= 2;
                p = b;
                start = b;
            }
            p = self.n(p).next;
            if p == start {
                return p;
            }
        }
    }

    /// Split along a valid diagonal and clip both halves; fan if none is
    /// found within a work budget (each diagonal test walks the ring).
    fn split(&mut self, start: u32) {
        let len = self.ring_len(start);
        let mut budget = if self.depth >= MAX_SPLIT_DEPTH {
            0
        } else {
            (SPLIT_WORK / len.max(1)).max(64)
        };
        let mut a = start;
        'search: loop {
            let mut b = self.n(self.n(a).next).next;
            while b != self.n(a).prev {
                if budget == 0 {
                    break 'search;
                }
                budget -= 1;
                if self.valid_diagonal(a, b) {
                    let c = self.split_polygon(a, b);
                    self.depth += 1;
                    self.clip(a, 0);
                    self.clip(c, 0);
                    self.depth -= 1;
                    return;
                }
                b = self.n(b).next;
            }
            a = self.n(a).next;
            if a == start {
                break;
            }
        }
        // Last resort: a fan keeps every edge used exactly once.
        let mut p = self.n(start).next;
        while self.n(p).next != start {
            let q = self.n(p).next;
            self.emit(start, p, q);
            p = q;
        }
    }

    fn valid_diagonal(&self, a: u32, b: u32) -> bool {
        self.n(a).next != b
            && self.n(a).prev != b
            && !self.same_point(a, b)
            && !self.diagonal_hits_ring(a, b)
            && self.locally_inside(a, b)
            && self.locally_inside(b, a)
            && self.middle_inside(a, b)
    }

    fn orient(&self, a: u32, b: u32, c: u32) -> i8 {
        let v = self.cross(a, b, c);
        if v > 0.0 {
            1
        } else if v < 0.0 {
            -1
        } else {
            0
        }
    }

    fn on_segment(&self, p: u32, q: u32, r: u32) -> bool {
        let (p, q, r) = (self.n(p), self.n(q), self.n(r));
        q.x <= p.x.max(r.x) && q.x >= p.x.min(r.x) && q.y <= p.y.max(r.y) && q.y >= p.y.min(r.y)
    }

    /// Do segments p1-q1 and p2-q2 intersect (touching counts)?
    fn segments_cross(&self, p1: u32, q1: u32, p2: u32, q2: u32) -> bool {
        let o1 = self.orient(p1, q1, p2);
        let o2 = self.orient(p1, q1, q2);
        let o3 = self.orient(p2, q2, p1);
        let o4 = self.orient(p2, q2, q1);
        (o1 != o2 && o3 != o4)
            || (o1 == 0 && self.on_segment(p1, p2, q1))
            || (o2 == 0 && self.on_segment(p1, q2, q1))
            || (o3 == 0 && self.on_segment(p2, p1, q2))
            || (o4 == 0 && self.on_segment(p2, q1, q2))
    }

    fn diagonal_hits_ring(&self, a: u32, b: u32) -> bool {
        let mut p = a;
        loop {
            let q = self.n(p).next;
            let touches = |x: u32| self.same_point(x, a) || self.same_point(x, b);
            if !touches(p) && !touches(q) && self.segments_cross(p, q, a, b) {
                return true;
            }
            p = q;
            if p == a {
                return false;
            }
        }
    }

    /// Does the diagonal a→b leave `a` into the polygon's interior?
    fn locally_inside(&self, a: u32, b: u32) -> bool {
        let (prev, next) = (self.n(a).prev, self.n(a).next);
        if self.cross(prev, a, next) >= 0.0 {
            self.cross(a, next, b) >= 0.0 && self.cross(a, b, prev) >= 0.0
        } else {
            self.cross(a, b, prev) > 0.0 || self.cross(a, next, b) > 0.0
        }
    }

    fn middle_inside(&self, a: u32, b: u32) -> bool {
        let (na, nb) = (self.n(a), self.n(b));
        let (mx, my) = ((na.x + nb.x) * 0.5, (na.y + nb.y) * 0.5);
        let mut inside = false;
        let mut p = a;
        loop {
            let q = self.n(p).next;
            let (np, nq) = (self.n(p), self.n(q));
            if (np.y > my) != (nq.y > my)
                && nq.y != np.y
                && mx < (nq.x - np.x) * (my - np.y) / (nq.y - np.y) + np.x
            {
                inside = !inside;
            }
            p = q;
            if p == a {
                return inside;
            }
        }
    }

    /// Link `a` and `b` (in one ring or two) with a doubled diagonal.
    /// Afterwards `a` → `b` continues `b`'s ring, and the returned copy of
    /// `b` leads into the copy of `a`, which continues `a`'s old successors.
    fn split_polygon(&mut self, a: u32, b: u32) -> u32 {
        let a2 = self.add_node(self.n(a).id);
        let b2 = self.add_node(self.n(b).id);
        // Copies keep the original (possibly flipped) coordinates.
        let (ax, ay, bx, by) = (self.n(a).x, self.n(a).y, self.n(b).x, self.n(b).y);
        self.nodes[a2 as usize].x = ax;
        self.nodes[a2 as usize].y = ay;
        self.nodes[b2 as usize].x = bx;
        self.nodes[b2 as usize].y = by;
        let an = self.n(a).next;
        let bp = self.n(b).prev;
        self.nodes[a as usize].next = b;
        self.nodes[b as usize].prev = a;
        self.nodes[a2 as usize].next = an;
        self.nodes[an as usize].prev = a2;
        self.nodes[b2 as usize].next = a2;
        self.nodes[a2 as usize].prev = b2;
        self.nodes[bp as usize].next = b2;
        self.nodes[b2 as usize].prev = bp;
        b2
    }

    fn eliminate_holes(&mut self, outer: u32, holes: &[&[u32]]) -> u32 {
        let mut lefts: Vec<u32> = holes
            .iter()
            .map(|h| {
                let s = self.ring(h);
                let mut best = s;
                let mut p = self.n(s).next;
                while p != s {
                    let (np, nb) = (self.n(p), self.n(best));
                    if np.x < nb.x || (np.x == nb.x && np.y < nb.y) {
                        best = p;
                    }
                    p = self.n(p).next;
                }
                best
            })
            .collect();
        lefts.sort_by(|&a, &b| {
            let (na, nb) = (self.n(a), self.n(b));
            na.x.total_cmp(&nb.x).then(na.y.total_cmp(&nb.y))
        });
        let mut outer = outer;
        for h in lefts {
            match self.find_bridge(h, outer) {
                Some(m) => {
                    self.split_polygon(m, h);
                    outer = m;
                }
                None => {
                    // Not reachable from the outline (bad nesting): fill the
                    // hole on its own in a mirrored frame (it is clockwise),
                    // which keeps its edges matched.
                    let mut ids = Vec::new();
                    let mut p = h;
                    loop {
                        ids.push(self.n(p).id);
                        p = self.n(p).next;
                        if p == h {
                            break;
                        }
                    }
                    let mut extra = Vec::new();
                    Tess::new(self.pts, -self.flip, &mut extra).polygon(&ids, &[]);
                    self.out.extend(extra);
                }
            }
        }
        outer
    }

    /// An outline vertex visible from hole vertex `h` (to its left).
    fn find_bridge(&self, h: u32, outer: u32) -> Option<u32> {
        let (hx, hy) = (self.n(h).x, self.n(h).y);
        let mut qx = f64::NEG_INFINITY;
        let mut m = NIL;
        let mut p = outer;
        loop {
            let nx = self.n(p).next;
            let (np, nn) = (self.n(p), self.n(nx));
            if hy <= np.y && hy >= nn.y && nn.y != np.y {
                let x = np.x + (hy - np.y) * (nn.x - np.x) / (nn.y - np.y);
                if x <= hx && x > qx {
                    qx = x;
                    m = if np.x < nn.x { p } else { nx };
                    if x == hx {
                        // The hole touches this edge.
                        return Some(if hy == np.y {
                            p
                        } else if hy == nn.y {
                            nx
                        } else {
                            m
                        });
                    }
                }
            }
            p = nx;
            if p == outer {
                break;
            }
        }
        if m == NIL {
            return None;
        }
        // Vertices inside the triangle (h, ray hit, m) may hide m; take the
        // one with the smallest angle to the ray instead.
        let stop = m;
        let (mx, my) = (self.n(m).x, self.n(m).y);
        let mut tan_min = f64::INFINITY;
        let tri = if hy < my {
            [(hx, hy), (mx, my), (qx, hy)]
        } else {
            [(qx, hy), (mx, my), (hx, hy)]
        };
        let mut p = m;
        loop {
            let (px, py) = (self.n(p).x, self.n(p).y);
            if hx >= px && px >= mx && hx != px && in_tri_any(tri, (px, py)) {
                let tan = (hy - py).abs() / (hx - px);
                let better = tan < tan_min
                    || (tan == tan_min
                        && (px > self.n(m).x
                            || (px == self.n(m).x && self.sector_contains_sector(m, p))));
                if self.locally_inside(p, h) && better {
                    m = p;
                    tan_min = tan;
                }
            }
            p = self.n(p).next;
            if p == stop {
                break;
            }
        }
        Some(m)
    }

    fn sector_contains_sector(&self, m: u32, p: u32) -> bool {
        self.cross(self.n(m).prev, m, self.n(p).prev) > 0.0
            && self.cross(self.n(p).next, m, self.n(m).next) > 0.0
    }
}

/// Closed point-in-triangle test for either winding.
fn in_tri_any(t: [(f64, f64); 3], p: (f64, f64)) -> bool {
    let c = |a: (f64, f64), b: (f64, f64)| (b.0 - a.0) * (p.1 - a.1) - (b.1 - a.1) * (p.0 - a.0);
    let (d0, d1, d2) = (c(t[0], t[1]), c(t[1], t[2]), c(t[2], t[0]));
    (d0 >= 0.0 && d1 >= 0.0 && d2 >= 0.0) || (d0 <= 0.0 && d1 <= 0.0 && d2 <= 0.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    /// Every loop edge is used once in its direction and every other
    /// triangle edge is matched by its reverse; returns the total area.
    fn check(pts: &[[f64; 2]], loops: &[Vec<u32>], tris: &[[u32; 3]]) -> f64 {
        let mut edges: HashMap<(u32, u32), i32> = HashMap::new();
        for t in tris {
            for k in 0..3 {
                *edges.entry((t[k], t[(k + 1) % 3])).or_default() += 1;
            }
        }
        for l in loops {
            for k in 0..l.len() {
                *edges.entry((l[(k + 1) % l.len()], l[k])).or_default() += 1;
            }
        }
        // Now every directed edge must be balanced by its reverse.
        for (&(a, b), &c) in &edges {
            let r = edges.get(&(b, a)).copied().unwrap_or(0);
            assert_eq!(c, r, "edge {a}->{b} used {c} times, reverse {r}");
        }
        tris.iter()
            .map(|t| {
                let [a, b, c] = t.map(|i| pts[i as usize]);
                0.5 * ((b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]))
            })
            .sum()
    }

    fn square(pts: &mut Vec<[f64; 2]>, x0: f64, y0: f64, s: f64, ccw: bool) -> Vec<u32> {
        let b = pts.len() as u32;
        pts.extend([[x0, y0], [x0 + s, y0], [x0 + s, y0 + s], [x0, y0 + s]]);
        if ccw {
            vec![b, b + 1, b + 2, b + 3]
        } else {
            vec![b, b + 3, b + 2, b + 1]
        }
    }

    #[test]
    fn nested_holes_and_islands() {
        let mut pts = Vec::new();
        let loops = vec![
            square(&mut pts, 0.0, 0.0, 10.0, true),
            square(&mut pts, 1.0, 1.0, 8.0, false),
            square(&mut pts, 3.0, 3.0, 4.0, true),
            square(&mut pts, 4.0, 4.0, 2.0, false),
            square(&mut pts, 20.0, 0.0, 1.0, true),
        ];
        let tris = triangulate_loops(&pts, &loops);
        let area = check(&pts, &loops, &tris);
        assert!(
            (area - (100.0 - 64.0 + 16.0 - 4.0 + 1.0)).abs() < 1e-9,
            "{area}"
        );
        assert!(tris.iter().all(|t| {
            let [a, b, c] = t.map(|i| pts[i as usize]);
            (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]) > 0.0
        }));
    }

    #[test]
    fn large_circle_with_many_holes_and_collinear_points() {
        let mut pts = Vec::new();
        let n = 4000;
        let outer: Vec<u32> = (0..n)
            .map(|i| {
                let a = i as f64 / n as f64 * std::f64::consts::TAU;
                pts.push([100.0 * a.cos(), 100.0 * a.sin()]);
                i as u32
            })
            .collect();
        let mut loops = vec![outer];
        // Holes with extra collinear points on their edges.
        for gx in -5..5 {
            for gy in -5..5 {
                let (x, y) = (gx as f64 * 12.0 + 2.0, gy as f64 * 12.0 + 2.0);
                let b = pts.len() as u32;
                pts.extend([
                    [x, y],
                    [x, y + 4.0],
                    [x, y + 8.0],
                    [x + 8.0, y + 8.0],
                    [x + 8.0, y],
                ]);
                loops.push(vec![b, b + 1, b + 2, b + 3, b + 4]);
            }
        }
        let t0 = std::time::Instant::now();
        let tris = triangulate_loops(&pts, &loops);
        let dt = t0.elapsed();
        let area = check(&pts, &loops, &tris);
        let circle = 0.5 * n as f64 * 100.0f64.powi(2) * (std::f64::consts::TAU / n as f64).sin();
        assert!((area - (circle - 100.0 * 64.0)).abs() < 1e-6, "{area}");
        assert!(dt.as_millis() < 2000, "{dt:?}");
    }

    #[test]
    fn touching_and_degenerate_loops_stay_watertight() {
        // Two squares sharing a corner, a hole touching the outline at a
        // vertex, repeated points and a clockwise orphan.
        let mut pts = vec![
            [0.0, 0.0],
            [4.0, 0.0],
            [4.0, 4.0],
            [0.0, 4.0],
            [4.0, 4.0], // duplicate of 2
            [8.0, 4.0],
            [8.0, 8.0],
            [4.0, 8.0],
        ];
        let mut loops = vec![vec![0, 1, 2, 3], vec![4, 5, 6, 7]];
        // Hole in the first square touching its left edge at (0, 2).
        let b = pts.len() as u32;
        pts.extend([[0.0, 2.0], [2.0, 3.0], [2.0, 1.0]]);
        loops[0] = vec![0, 1, 2, 3, b];
        loops.push(vec![b, b + 1, b + 2]);
        // Orphan clockwise square far away.
        loops.push(square(&mut pts, 50.0, 50.0, 1.0, false));
        let tris = triangulate_loops(&pts, &loops);
        let area = check(&pts, &loops, &tris);
        assert!((area - (16.0 - 2.0 + 16.0 - 1.0)).abs() < 1e-9, "{area}");
    }
}
