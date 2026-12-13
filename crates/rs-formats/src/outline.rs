//! Outlines of a layer's lit pixels, traced along pixel edges, for formats
//! that store layers as vector paths.
//!
//! Every loop follows the edges between lit and dark pixels exactly, so
//! filling the loops with the even-odd rule gives back the lit pixels.
//! Outer edges run clockwise on screen (lit on the right, y down) and
//! holes run the other way. Pixels touching only at a corner are joined,
//! as a printer's light joins them.

/// A closed loop of pixel-grid corners (`x` across, `y` down); the last
/// corner joins back to the first. Only corners where the outline turns
/// are kept.
pub(crate) type Loop = Vec<[u32; 2]>;

/// The loops around the lit pixels (`lit(value)`) of a `w` × `h` image.
pub(crate) fn loops(px: &[u8], w: usize, h: usize, lit: impl Fn(u8) -> bool) -> Vec<Loop> {
    let at = |x: usize, y: usize| lit(px[y * w + x]);
    let id = |x: usize, y: usize| (y * (w + 1) + x) as u64;
    // Directed edges (start corner, end corner), lit on the right.
    let mut edges: Vec<(u64, u64)> = Vec::new();
    for y in 0..h {
        for x in 0..w {
            if !at(x, y) {
                continue;
            }
            if y == 0 || !at(x, y - 1) {
                edges.push((id(x, y), id(x + 1, y)));
            }
            if x + 1 == w || !at(x + 1, y) {
                edges.push((id(x + 1, y), id(x + 1, y + 1)));
            }
            if y + 1 == h || !at(x, y + 1) {
                edges.push((id(x + 1, y + 1), id(x, y + 1)));
            }
            if x == 0 || !at(x - 1, y) {
                edges.push((id(x, y + 1), id(x, y)));
            }
        }
    }
    edges.sort_unstable();
    let corner = |v: u64| {
        let v = v as usize;
        [(v % (w + 1)) as i64, (v / (w + 1)) as i64]
    };
    let dir = |e: (u64, u64)| {
        let (a, b) = (corner(e.0), corner(e.1));
        [b[0] - a[0], b[1] - a[1]]
    };
    let mut used = vec![false; edges.len()];
    let mut out = Vec::new();
    for first in 0..edges.len() {
        if used[first] {
            continue;
        }
        let mut points: Loop = Vec::new();
        let mut cur = first;
        loop {
            used[cur] = true;
            let from = edges[cur].1;
            let lo = edges.partition_point(|e| e.0 < from);
            let hi = edges.partition_point(|e| e.0 <= from);
            // Where two edges leave a corner (pixels meeting diagonally),
            // turn so the diagonal pixels stay one shape.
            let d = dir(edges[cur]);
            let next = (lo..hi)
                .find(|&k| {
                    let o = dir(edges[k]);
                    hi - lo == 1 || d[0] * o[1] - d[1] * o[0] < 0
                })
                .expect("every corner an outline reaches has an edge leaving it");
            if dir(edges[next]) != d {
                let c = corner(from);
                points.push([c[0] as u32, c[1] as u32]);
            }
            if used[next] {
                break;
            }
            cur = next;
        }
        out.push(points);
    }
    out
}

/// Twice the loop's signed area in pixels; positive for outer outlines.
pub(crate) fn area2(l: &Loop) -> i64 {
    let n = l.len();
    (0..n)
        .map(|i| {
            let (a, b) = (l[i], l[(i + 1) % n]);
            i64::from(a[0]) * i64::from(b[1]) - i64::from(b[0]) * i64::from(a[1])
        })
        .sum()
}

/// The loop's length in pixels.
pub(crate) fn perimeter(l: &Loop) -> u64 {
    let n = l.len();
    (0..n)
        .map(|i| {
            let (a, b) = (l[i], l[(i + 1) % n]);
            u64::from(a[0].abs_diff(b[0]) + a[1].abs_diff(b[1]))
        })
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Even-odd fill of the loops, sampling pixel centres.
    fn fill(loops: &[Loop], w: usize, h: usize) -> Vec<u8> {
        let mut out = vec![0u8; w * h];
        for y in 0..h {
            let cy = y as f64 + 0.5;
            for x in 0..w {
                let cx = x as f64 + 0.5;
                let mut inside = false;
                for l in loops {
                    let n = l.len();
                    for i in 0..n {
                        let (a, b) = (l[i], l[(i + 1) % n]);
                        let (ay, by) = (f64::from(a[1]), f64::from(b[1]));
                        if (ay > cy) != (by > cy) {
                            let t = (cy - ay) / (by - ay);
                            let xi = f64::from(a[0]) + t * (f64::from(b[0]) - f64::from(a[0]));
                            if xi > cx {
                                inside = !inside;
                            }
                        }
                    }
                }
                out[y * w + x] = if inside { 255 } else { 0 };
            }
        }
        out
    }

    #[test]
    fn outlines_fill_back_to_the_lit_pixels() {
        let (w, h) = (12, 9);
        let mut px = vec![0u8; w * h];
        // A ring with a hole, a dot inside the hole, two diagonal pixels
        // and a lit edge row.
        for y in 1..6 {
            for x in 1..6 {
                px[y * w + x] = 255;
            }
        }
        for y in 2..5 {
            for x in 2..5 {
                px[y * w + x] = 0;
            }
        }
        px[3 * w + 3] = 255;
        px[w + 8] = 255;
        px[2 * w + 9] = 255;
        for x in 0..w {
            px[8 * w + x] = 200;
        }
        let ls = loops(&px, w, h, |v| v > 127);
        let want: Vec<u8> = px.iter().map(|&v| if v > 127 { 255 } else { 0 }).collect();
        assert_eq!(fill(&ls, w, h), want);
        // Ring outside and inside, the dot, the diagonal pair as one, the row.
        assert_eq!(ls.len(), 5);
        let outer: Vec<i64> = ls.iter().map(area2).filter(|&a| a > 0).collect();
        assert_eq!(outer.iter().sum::<i64>(), 2 * (25 + 1 + 2 + 12));
        assert_eq!(ls.iter().map(area2).sum::<i64>(), 2 * (16 + 1 + 2 + 12));
        let square = loops(&[255; 4], 2, 2, |v| v > 127);
        assert_eq!(square, vec![vec![[2, 0], [2, 2], [0, 2], [0, 0]]]);
        assert_eq!(perimeter(&square[0]), 8);
    }
}
