//! Concave hulls, wrapped around a raft's traced outline: the
//! "concaveman" method (Park and Oh's concave hull, as published by
//! Mapbox), called with points, concavity and length threshold 0.
//!
//! Start from the convex hull. Take its edges one at a time, first in,
//! first out; for an edge `a → b` of squared length `L`, find the unused
//! point nearest to it that lies closer to it than to the edges either
//! side, within `L / concavity²` (squared) of it, and whose new edges
//! cross no edge of the hull. If that point is also within `L /
//! concavity²` of `a` or `b`, the edge bends in to it, and both new edges
//! are queued. A large `concavity` keeps the hull nearly convex; long
//! edges still creep into shallow hollows a point at a time.

use std::collections::VecDeque;

type P = (f64, f64);

/// Concave hull of `points` (duplicates allowed), in the convex hull's
/// counter-clockwise order. Fewer than 3 distinct points come back as they
/// are.
pub fn concave_hull(points: &[P], concavity: f64) -> Vec<P> {
    let mut pts = points.to_vec();
    pts.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
    pts.dedup();
    let hull = convex_hull_indices(&pts);
    if hull.len() < 3 {
        return hull.iter().map(|&i| pts[i]).collect();
    }
    let sq_concavity = concavity.max(0.0).powi(2);
    let mut used = vec![false; pts.len()];
    let grid = Grid::new(&pts);
    // The hull as a ring of nodes: (point, previous node, next node).
    let n = hull.len();
    let mut nodes: Vec<(usize, usize, usize)> = hull
        .iter()
        .enumerate()
        .map(|(k, &p)| (p, (k + n - 1) % n, (k + 1) % n))
        .collect();
    for &p in &hull {
        used[p] = true;
    }
    let mut queue: VecDeque<usize> = (0..n).collect();
    while let Some(node) = queue.pop_front() {
        let (ia, prev, next) = nodes[node];
        let ib = nodes[next].0;
        let (a, b) = (pts[ia], pts[ib]);
        let max_sq = sq_dist(a, b) / sq_concavity;
        let (before, after) = (pts[nodes[prev].0], pts[nodes[nodes[next].2].0]);
        let Some(ip) = candidate(
            &pts,
            &used,
            &grid,
            &nodes,
            (before, a, b, after),
            (ia, ib),
            max_sq,
        ) else {
            continue;
        };
        let p = pts[ip];
        if sq_dist(p, a).min(sq_dist(p, b)) > max_sq {
            continue;
        }
        let new = nodes.len();
        nodes.push((ip, node, next));
        nodes[node].2 = new;
        nodes[next].1 = new;
        used[ip] = true;
        queue.push_back(node);
        queue.push_back(new);
    }
    let mut out = Vec::new();
    let mut k = 0;
    loop {
        out.push(pts[nodes[k].0]);
        k = nodes[k].2;
        if k == 0 {
            break;
        }
    }
    out
}

/// The unused point nearest the edge `b → c` (`ends` its point indices)
/// within `max_sq` of it, nearer to it than to `a → b` and `c → d`, whose
/// edges to `b` and `c` cross none of the hull's.
fn candidate(
    pts: &[P],
    used: &[bool],
    grid: &Grid,
    nodes: &[(usize, usize, usize)],
    (a, b, c, d): (P, P, P, P),
    ends: (usize, usize),
    max_sq: f64,
) -> Option<usize> {
    let r = max_sq.sqrt();
    // Nearest first; among points as near (along a straight run of the
    // outline), the one nearest an end, so the edge can take it.
    let mut near: Vec<(f64, f64, usize)> = grid
        .around(
            b.0.min(c.0) - r,
            b.1.min(c.1) - r,
            b.0.max(c.0) + r,
            b.1.max(c.1) + r,
        )
        .filter(|&i| !used[i])
        .map(|i| {
            let p = pts[i];
            (sq_seg_dist(p, b, c), sq_dist(p, b).min(sq_dist(p, c)), i)
        })
        .filter(|&(dist, _, _)| dist <= max_sq)
        .collect();
    near.sort_by(|x, y| {
        x.0.total_cmp(&y.0)
            .then(x.1.total_cmp(&y.1))
            .then(x.2.cmp(&y.2))
    });
    near.into_iter()
        .map(|(dist, _, i)| (dist, i))
        .find(|&(dist, i)| {
            let p = pts[i];
            dist < sq_seg_dist(p, a, b)
                && dist < sq_seg_dist(p, c, d)
                && clear(pts, nodes, ends.0, i)
                && clear(pts, nodes, ends.1, i)
        })
        .map(|(_, i)| i)
}

/// Whether the segment between points `u` and `v` crosses no hull edge
/// (edges sharing an end with it do not count).
fn clear(pts: &[P], nodes: &[(usize, usize, usize)], u: usize, v: usize) -> bool {
    let (p, q) = (pts[u], pts[v]);
    let (x0, x1) = (p.0.min(q.0), p.0.max(q.0));
    let (y0, y1) = (p.1.min(q.1), p.1.max(q.1));
    let mut k = 0;
    loop {
        let (s, _, next) = nodes[k];
        let t = nodes[next].0;
        let (e0, e1) = (pts[s], pts[t]);
        let overlaps = e0.0.max(e1.0) >= x0
            && e0.0.min(e1.0) <= x1
            && e0.1.max(e1.1) >= y0
            && e0.1.min(e1.1) <= y1;
        if overlaps && s != v && t != u && s != u && t != v && crosses(e0, e1, p, q) {
            return false;
        }
        k = next;
        if k == 0 {
            return true;
        }
    }
}

fn orient(p: P, r: P, q: P) -> f64 {
    (q.1 - p.1) * (r.0 - q.0) - (q.0 - p.0) * (r.1 - q.1)
}

fn crosses(p1: P, q1: P, p2: P, q2: P) -> bool {
    (orient(p1, q1, p2) > 0.0) != (orient(p1, q1, q2) > 0.0)
        && (orient(p2, q2, p1) > 0.0) != (orient(p2, q2, q1) > 0.0)
}

fn sq_dist(a: P, b: P) -> f64 {
    (a.0 - b.0).powi(2) + (a.1 - b.1).powi(2)
}

/// Squared distance from `p` to the segment `a → b`.
fn sq_seg_dist(p: P, a: P, b: P) -> f64 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let len = dx * dx + dy * dy;
    let t = if len > 0.0 {
        (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / len).clamp(0.0, 1.0)
    } else {
        0.0
    };
    sq_dist(p, (a.0 + t * dx, a.1 + t * dy))
}

/// Indices of the convex hull of sorted, distinct `pts`, counter-clockwise,
/// without points on its edges (monotone chain).
fn convex_hull_indices(pts: &[P]) -> Vec<usize> {
    if pts.len() < 3 {
        return (0..pts.len()).collect();
    }
    let cross = |o: P, a: P, b: P| (a.0 - o.0) * (b.1 - o.1) - (a.1 - o.1) * (b.0 - o.0);
    let mut hull: Vec<usize> = Vec::with_capacity(pts.len() + 1);
    for pass in 0..2 {
        let start = hull.len();
        let order: Box<dyn Iterator<Item = usize>> = if pass == 0 {
            Box::new(0..pts.len())
        } else {
            Box::new((0..pts.len()).rev())
        };
        for q in order {
            while hull.len() >= start + 2
                && cross(pts[hull[hull.len() - 2]], pts[hull[hull.len() - 1]], pts[q]) <= 0.0
            {
                hull.pop();
            }
            hull.push(q);
        }
        hull.pop();
    }
    hull
}

/// Points bucketed on a square grid, for finding those near an edge.
struct Grid {
    origin: P,
    size: f64,
    cols: usize,
    rows: usize,
    cells: Vec<Vec<usize>>,
}

impl Grid {
    fn new(pts: &[P]) -> Self {
        let (mut x0, mut y0, mut x1, mut y1) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
        for p in pts {
            (x0, y0, x1, y1) = (x0.min(p.0), y0.min(p.1), x1.max(p.0), y1.max(p.1));
        }
        // About four points a bucket.
        let area = ((x1 - x0) * (y1 - y0)).max(1e-9);
        let size = (area / pts.len().max(1) as f64 * 4.0).sqrt().max(1e-6);
        let cols = ((x1 - x0) / size) as usize + 1;
        let rows = ((y1 - y0) / size) as usize + 1;
        let mut cells = vec![Vec::new(); cols * rows];
        let mut g = Self {
            origin: (x0, y0),
            size,
            cols,
            rows,
            cells: Vec::new(),
        };
        for (i, &p) in pts.iter().enumerate() {
            let (c, r) = g.cell(p.0, p.1);
            cells[r * cols + c].push(i);
        }
        g.cells = cells;
        g
    }

    fn cell(&self, x: f64, y: f64) -> (usize, usize) {
        let c = ((x - self.origin.0) / self.size)
            .floor()
            .clamp(0.0, (self.cols - 1) as f64);
        let r = ((y - self.origin.1) / self.size)
            .floor()
            .clamp(0.0, (self.rows - 1) as f64);
        (c as usize, r as usize)
    }

    /// Every point in the buckets the box touches.
    fn around(&self, x0: f64, y0: f64, x1: f64, y1: f64) -> impl Iterator<Item = usize> + '_ {
        let (c0, r0) = self.cell(x0, y0);
        let (c1, r1) = self.cell(x1, y1);
        (r0..=r1).flat_map(move |r| {
            (c0..=c1).flat_map(move |c| self.cells[r * self.cols + c].iter().copied())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Points along the outline of a 40 × 40 square with a hollow 2 deep
    /// in the middle of its right side, one unit apart.
    fn notched() -> Vec<P> {
        let mut pts = Vec::new();
        for i in 0..=40 {
            let t = f64::from(i);
            pts.push((t, 0.0));
            pts.push((t, 40.0));
            pts.push((0.0, t));
            // The right side dips in by up to 2 around y = 20.
            let dip = (2.0 - (t - 20.0).abs() / 5.0).max(0.0);
            pts.push((40.0 - dip, t));
        }
        pts
    }

    fn area(p: &[P]) -> f64 {
        let n = p.len();
        (0..n)
            .map(|i| p[i].0 * p[(i + 1) % n].1 - p[(i + 1) % n].0 * p[i].1)
            .sum::<f64>()
            / 2.0
    }

    #[test]
    fn convex_when_concavity_is_large() {
        let h = concave_hull(&notched(), 1e9);
        assert_eq!(h.len(), 4);
        assert!((area(&h) - 1600.0).abs() < 1e-9);
    }

    #[test]
    fn long_edges_creep_into_hollows() {
        // At 2 the right edge bends right into the hollow.
        let tight = concave_hull(&notched(), 2.0);
        // (The last step, to the very bottom at (38, 20), is longer than
        // the edge allows.)
        assert!(tight.contains(&(38.2, 19.0)), "{tight:?}");
        assert!(area(&tight) > 0.0, "counter-clockwise");
        // 1600 less the hollow's 2 × 10 / 2 · 2 = 20.
        assert!((area(&tight) - 1580.0).abs() < 1.0, "{}", area(&tight));
        // A looser hull steps along the straight sides but leaves a hollow
        // this short alone.
        let loose = concave_hull(&notched(), 20.0);
        assert!((area(&loose) - 1600.0).abs() < 1e-9, "{}", area(&loose));
        assert!(loose.len() > 4);
    }

    #[test]
    fn few_points_come_back_as_they_are() {
        assert_eq!(
            concave_hull(&[(0.0, 0.0), (1.0, 1.0), (0.0, 0.0)], 2.0).len(),
            2
        );
    }
}
