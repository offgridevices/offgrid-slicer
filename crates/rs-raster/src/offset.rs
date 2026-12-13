//! Geometry for XY size compensation.
//!
//! Growing a shape by `r` adds every point within `r` of its outline;
//! shrinking removes them. That set (the outline "band") is the union of a
//! rectangle of half-width `r` around every edge and a round wedge at every
//! corner filling the gap between neighbouring rectangles. All band rings
//! are counter-clockwise, so filling them with the non-zero rule gives the
//! exact union (round joins), in millimetres before pixel mapping, which
//! keeps it correct on non-square pixels.

/// Is `p` inside `rings` by the non-zero winding rule?
pub fn inside_nonzero(p: [f64; 2], rings: &[Vec<[f64; 2]>]) -> bool {
    let mut wind = 0i32;
    for ring in rings {
        let n = ring.len();
        for i in 0..n {
            let (a, b) = (ring[i], ring[(i + 1) % n]);
            if (a[1] <= p[1]) != (b[1] <= p[1]) {
                let x = a[0] + (p[1] - a[1]) * (b[0] - a[0]) / (b[1] - a[1]);
                if x > p[0] {
                    wind += if b[1] > a[1] { 1 } else { -1 };
                }
            }
        }
    }
    wind != 0
}

/// Rings whose union is every point within `r` (> 0) of the outline of
/// `rings`. Edges whose midpoint fails `keep_edge` are left out (with their
/// corners when both neighbours are left out). Vertices closer than
/// `tolerance` to the previous one are skipped, and corner arcs deviate from
/// the true circle by at most `tolerance`.
pub fn outline_band(
    rings: &[Vec<[f64; 2]>],
    r: f64,
    tolerance: f64,
    keep_edge: impl Fn([f64; 2]) -> bool,
) -> Vec<Vec<[f64; 2]>> {
    let mut out = Vec::new();
    if !(r > 0.0 && r.is_finite()) {
        return out;
    }
    let tol = tolerance.max(r * 1e-6);
    // Largest arc step keeping the chord within `tol` of the circle.
    let step = if tol >= r {
        std::f64::consts::FRAC_PI_2
    } else {
        (2.0 * (1.0 - tol / r).acos()).clamp(0.01, std::f64::consts::FRAC_PI_4)
    };
    let mut pts: Vec<[f64; 2]> = Vec::new();
    for ring in rings {
        pts.clear();
        for &p in ring {
            if !(p[0].is_finite() && p[1].is_finite()) {
                continue;
            }
            match pts.last() {
                Some(q) if (p[0] - q[0]).hypot(p[1] - q[1]) < tol => {}
                _ => pts.push(p),
            }
        }
        while pts.len() > 1 {
            let (a, b) = (pts[0], pts[pts.len() - 1]);
            if (a[0] - b[0]).hypot(a[1] - b[1]) < tol {
                pts.pop();
            } else {
                break;
            }
        }
        let n = pts.len();
        if n < 2 {
            continue;
        }
        // Unit direction of each edge i → i+1, or None if it is dropped.
        let dirs: Vec<Option<[f64; 2]>> = (0..n)
            .map(|i| {
                let (p, q) = (pts[i], pts[(i + 1) % n]);
                let (dx, dy) = (q[0] - p[0], q[1] - p[1]);
                let len = dx.hypot(dy);
                let mid = [0.5 * (p[0] + q[0]), 0.5 * (p[1] + q[1])];
                (len > 0.0 && keep_edge(mid)).then(|| [dx / len, dy / len])
            })
            .collect();
        for i in 0..n {
            let Some(d) = dirs[i] else { continue };
            let (p, q) = (pts[i], pts[(i + 1) % n]);
            let nrm = [-d[1] * r, d[0] * r]; // left normal × r
            out.push(vec![
                [p[0] - nrm[0], p[1] - nrm[1]],
                [q[0] - nrm[0], q[1] - nrm[1]],
                [q[0] + nrm[0], q[1] + nrm[1]],
                [p[0] + nrm[0], p[1] + nrm[1]],
            ]);
        }
        for i in 0..n {
            // Corner at vertex i, between edge i−1 and edge i.
            let prev = dirs[(i + n - 1) % n];
            let next = dirs[i];
            let (d0, d1) = match (prev, next) {
                (Some(a), Some(b)) => (a, b),
                (Some(a), None) | (None, Some(a)) => (a, a),
                (None, None) => continue,
            };
            let theta = (d0[0] * d1[1] - d0[1] * d1[0]).atan2(d0[0] * d1[0] + d0[1] * d1[1]);
            if theta.abs() < 1e-9 {
                if prev.is_none() || next.is_none() {
                    // Open end of a kept run of edges: round cap.
                    let a = d0[1].atan2(d0[0]);
                    let (start, sweep) = if next.is_none() {
                        (a - std::f64::consts::FRAC_PI_2, std::f64::consts::PI)
                    } else {
                        (a + std::f64::consts::FRAC_PI_2, std::f64::consts::PI)
                    };
                    out.push(wedge(pts[i], r, start, sweep, step));
                }
                continue;
            }
            // Left turn: the gap is on the right (−normal side), sweeping
            // counter-clockwise; right turn: on the left, sweep from the
            // second normal back to the first.
            let n0 = d0[1].atan2(d0[0]) + std::f64::consts::FRAC_PI_2;
            let n1 = d1[1].atan2(d1[0]) + std::f64::consts::FRAC_PI_2;
            if theta > 0.0 {
                out.push(wedge(pts[i], r, n0 + std::f64::consts::PI, theta, step));
            } else {
                out.push(wedge(pts[i], r, n1, -theta, step));
            }
        }
    }
    out
}

/// Pie slice at `c` of radius `r` from angle `start` sweeping `sweep` (> 0)
/// counter-clockwise.
fn wedge(c: [f64; 2], r: f64, start: f64, sweep: f64, step: f64) -> Vec<[f64; 2]> {
    let k = (sweep / step).ceil().max(1.0) as usize;
    let mut ring = Vec::with_capacity(k + 2);
    ring.push(c);
    for j in 0..=k {
        let a = start + sweep * j as f64 / k as f64;
        ring.push([c[0] + r * a.cos(), c[1] + r * a.sin()]);
    }
    ring
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{PixelGrid, coverage::coverage_nonzero};

    fn area(c: &crate::Coverage) -> f64 {
        c.segs
            .iter()
            .map(|s| f64::from(s.value) * f64::from(s.end - s.start))
            .sum()
    }

    #[test]
    fn band_of_a_square_is_exact() {
        // 10 × 10 mm square, band of 1 mm: outer = square grown with round
        // corners, inner = square shrunk by 1 mm.
        let sq = vec![vec![[-5.0, -5.0], [5.0, -5.0], [5.0, 5.0], [-5.0, 5.0]]];
        let band = outline_band(&sq, 1.0, 0.001, |_| true);
        assert!(band.iter().all(|ring| signed_area(ring) > 0.0));
        // Fine grid: 0.05 mm pixels.
        let g = PixelGrid::centered(400, 400, 20.0, 20.0, false, false);
        let c = coverage_nonzero(band.iter().map(Vec::as_slice), &g);
        let grown = 100.0 + 4.0 * 10.0 + std::f64::consts::PI;
        let shrunk = 64.0;
        let expect = (grown - shrunk) / 0.0025;
        // Overlap of neighbouring rectangles inside the corners is counted once
        // except in partially covered pixels.
        assert!(
            (area(&c) - expect).abs() / expect < 2e-3,
            "{} vs {expect}",
            area(&c)
        );
    }

    #[test]
    fn point_in_polygon() {
        let sq = vec![vec![[0.0, 0.0], [2.0, 0.0], [2.0, 2.0], [0.0, 2.0]]];
        assert!(inside_nonzero([1.0, 1.0], &sq));
        assert!(!inside_nonzero([3.0, 1.0], &sq));
    }

    fn signed_area(r: &[[f64; 2]]) -> f64 {
        (0..r.len())
            .map(|i| {
                let (a, b) = (r[i], r[(i + 1) % r.len()]);
                a[0] * b[1] - b[0] * a[1]
            })
            .sum::<f64>()
            / 2.0
    }
}
