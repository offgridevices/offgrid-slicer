//! Simple solids to add to a scene: sphere, cylinder, cone, pyramid,
//! torus, and flat outlines extruded upward (3-D text, plates, tags). All
//! are closed and wound outward, standing on z = 0.

use std::f64::consts::{FRAC_PI_4, PI, TAU};

use crate::Mesh;
use crate::triangulate::triangulate_loops;

fn push(positions: &mut Vec<[f32; 3]>, x: f64, y: f64, z: f64) -> u32 {
    positions.push([x as f32, y as f32, z as f32]);
    (positions.len() - 1) as u32
}

/// A UV sphere of radius `r` around `(0, 0, r)`, `segments` around.
pub fn sphere(r: f64, segments: usize) -> Mesh {
    let n = segments.max(3);
    let rows = (n / 2).max(2);
    let mut p = Vec::new();
    let top = push(&mut p, 0.0, 0.0, 2.0 * r);
    for j in 1..rows {
        let t = PI * j as f64 / rows as f64;
        for k in 0..n {
            let f = TAU * k as f64 / n as f64;
            push(
                &mut p,
                r * t.sin() * f.cos(),
                r * t.sin() * f.sin(),
                r + r * t.cos(),
            );
        }
    }
    let bottom = push(&mut p, 0.0, 0.0, 0.0);
    let ring = |j: usize, k: usize| (1 + (j - 1) * n + k % n) as u32;
    let mut t = Vec::new();
    for k in 0..n {
        t.push([top, ring(1, k), ring(1, k + 1)]);
        t.push([bottom, ring(rows - 1, k + 1), ring(rows - 1, k)]);
    }
    for j in 1..rows - 1 {
        for k in 0..n {
            let (a, b, c, d) = (
                ring(j, k),
                ring(j, k + 1),
                ring(j + 1, k),
                ring(j + 1, k + 1),
            );
            t.push([a, c, d]);
            t.push([a, d, b]);
        }
    }
    Mesh::new(p, t)
}

/// A cylinder or cone frustum on the plate: radius `r_bottom` at z = 0,
/// `r_top` at `height` (0 makes a point), `segments` sides, the first
/// vertex turned `turn` radians from +X.
pub fn frustum(r_bottom: f64, r_top: f64, height: f64, segments: usize, turn: f64) -> Mesh {
    let n = segments.max(3);
    let mut p = Vec::new();
    let around = |k: usize| turn + TAU * k as f64 / n as f64;
    for k in 0..n {
        let a = around(k);
        push(&mut p, r_bottom * a.cos(), r_bottom * a.sin(), 0.0);
    }
    let bottom = push(&mut p, 0.0, 0.0, 0.0);
    let mut t = Vec::new();
    let b = |k: usize| (k % n) as u32;
    for k in 0..n {
        t.push([bottom, b(k + 1), b(k)]);
    }
    if r_top <= 0.0 {
        let apex = push(&mut p, 0.0, 0.0, height);
        for k in 0..n {
            t.push([b(k), b(k + 1), apex]);
        }
    } else {
        let first = p.len();
        for k in 0..n {
            let a = around(k);
            push(&mut p, r_top * a.cos(), r_top * a.sin(), height);
        }
        let top = push(&mut p, 0.0, 0.0, height);
        let u = |k: usize| (first + k % n) as u32;
        for k in 0..n {
            t.push([top, u(k), u(k + 1)]);
            t.push([b(k), b(k + 1), u(k + 1)]);
            t.push([b(k), u(k + 1), u(k)]);
        }
    }
    Mesh::new(p, t)
}

/// A solid turned about the z axis through rings of `(z, radius)`, from
/// the lowest up (z rising, every radius above zero), `segments` around
/// starting at angle `turn` (4 segments at 45° make a square prism).
pub fn lathe(rings: &[(f64, f64)], segments: usize, turn: f64) -> Mesh {
    let n = segments.max(3);
    let mut p = Vec::new();
    for &(z, r) in rings {
        for k in 0..n {
            let a = turn + TAU * k as f64 / n as f64;
            push(&mut p, r * a.cos(), r * a.sin(), z);
        }
    }
    let at = |ring: usize, k: usize| (ring * n + k % n) as u32;
    let mut t = Vec::new();
    let (Some(&(z0, _)), Some(&(z1, _))) = (rings.first(), rings.last()) else {
        return Mesh::new(p, t);
    };
    let bottom = push(&mut p, 0.0, 0.0, z0);
    let top = push(&mut p, 0.0, 0.0, z1);
    let last = rings.len() - 1;
    for k in 0..n {
        t.push([bottom, at(0, k + 1), at(0, k)]);
        t.push([top, at(last, k), at(last, k + 1)]);
        for ring in 0..last {
            t.push([at(ring, k), at(ring, k + 1), at(ring + 1, k + 1)]);
            t.push([at(ring, k), at(ring + 1, k + 1), at(ring + 1, k)]);
        }
    }
    Mesh::new(p, t)
}

/// A square pyramid `side` wide and `height` tall.
pub fn pyramid(side: f64, height: f64) -> Mesh {
    frustum(
        side / 2.0 * std::f64::consts::SQRT_2,
        0.0,
        height,
        4,
        FRAC_PI_4,
    )
}

/// A torus lying on the plate: ring radius `major` (to the tube's
/// centre), tube radius `minor`.
pub fn torus(major: f64, minor: f64, segments: usize) -> Mesh {
    let n = segments.max(3);
    let m = (n / 2).max(3);
    let mut p = Vec::new();
    for i in 0..n {
        let a = TAU * i as f64 / n as f64;
        for j in 0..m {
            let b = TAU * j as f64 / m as f64;
            let r = major + minor * b.cos();
            push(&mut p, r * a.cos(), r * a.sin(), minor + minor * b.sin());
        }
    }
    let at = |i: usize, j: usize| ((i % n) * m + j % m) as u32;
    let mut t = Vec::new();
    for i in 0..n {
        for j in 0..m {
            let (a, b, c, d) = (at(i, j), at(i + 1, j), at(i, j + 1), at(i + 1, j + 1));
            t.push([a, b, d]);
            t.push([a, d, c]);
        }
    }
    Mesh::new(p, t)
}

/// Twice the signed area of a closed outline (positive counter-clockwise).
fn area2(l: &[[f64; 2]]) -> f64 {
    let n = l.len();
    (0..n)
        .map(|i| {
            let (a, b) = (l[i], l[(i + 1) % n]);
            a[0] * b[1] - b[0] * a[1]
        })
        .sum()
}

fn contains(l: &[[f64; 2]], p: [f64; 2]) -> bool {
    let mut inside = false;
    let mut j = l.len() - 1;
    for i in 0..l.len() {
        let (a, b) = (l[i], l[j]);
        if (a[1] > p[1]) != (b[1] > p[1])
            && p[0] < (b[0] - a[0]) * (p[1] - a[1]) / (b[1] - a[1]) + a[0]
        {
            inside = !inside;
        }
        j = i;
    }
    inside
}

/// Closed outlines (any direction; an outline inside another is a hole,
/// one inside a hole solid again) extruded from z = 0 to `height`.
/// Outlines with fewer than three points or no area are skipped.
pub fn extrude(outlines: &[Vec<[f64; 2]>], height: f64) -> Mesh {
    let mut loops: Vec<Vec<[f64; 2]>> = outlines
        .iter()
        .map(|l| {
            let mut l = l.clone();
            l.dedup();
            while l.len() > 1 && l.first() == l.last() {
                l.pop();
            }
            l
        })
        .filter(|l| l.len() >= 3 && area2(l).abs() > 1e-12)
        .collect();
    // Solid at even nesting depth: counter-clockwise; holes clockwise.
    let depth: Vec<usize> = (0..loops.len())
        .map(|i| {
            let p = loops[i][0];
            (0..loops.len())
                .filter(|&j| j != i && contains(&loops[j], p))
                .count()
        })
        .collect();
    for (l, d) in loops.iter_mut().zip(&depth) {
        if (area2(l) > 0.0) != (d % 2 == 0) {
            l.reverse();
        }
    }
    let flat: Vec<[f64; 2]> = loops.iter().flatten().copied().collect();
    let mut index = Vec::with_capacity(loops.len());
    let mut next = 0u32;
    for l in &loops {
        index.push((next..next + l.len() as u32).collect::<Vec<u32>>());
        next += l.len() as u32;
    }
    let n = flat.len() as u32;
    let mut p = Vec::with_capacity(2 * flat.len());
    for &[x, y] in &flat {
        push(&mut p, x, y, 0.0);
    }
    for &[x, y] in &flat {
        push(&mut p, x, y, height);
    }
    let caps = triangulate_loops(&flat, &index);
    let mut t = Vec::with_capacity(2 * caps.len() + 2 * flat.len());
    for c in &caps {
        t.push([c[0] + n, c[1] + n, c[2] + n]);
        t.push([c[0], c[2], c[1]]);
    }
    for l in &index {
        for k in 0..l.len() {
            let (a, b) = (l[k], l[(k + 1) % l.len()]);
            t.push([a, b, b + n]);
            t.push([a, b + n, a + n]);
        }
    }
    Mesh::new(p, t)
}

/// A closed solid standing on z = 0 whose top is a height field:
/// `heights` (mm, row after row, `nx` across, the first row at y = 0) on
/// a grid `step` mm apart, starting at the origin. Heights below 0.01 mm
/// are raised to it, so the solid never folds through its bottom. Empty
/// when the grid has fewer than 2 × 2 points or `heights` does not fill it.
pub fn height_field(heights: &[f64], nx: usize, step: f64) -> Mesh {
    if nx < 2 || heights.len() < 2 * nx || !heights.len().is_multiple_of(nx) || step <= 0.0 {
        return Mesh::default();
    }
    let ny = heights.len() / nx;
    let at = |i: usize, j: usize| (j * nx + i) as u32;
    let mut p = Vec::with_capacity(nx * ny + 2 * (nx + ny) + 1);
    for j in 0..ny {
        for i in 0..nx {
            push(
                &mut p,
                i as f64 * step,
                j as f64 * step,
                heights[j * nx + i].max(0.01),
            );
        }
    }
    let mut t = Vec::with_capacity(2 * (nx - 1) * (ny - 1) + 6 * (nx + ny));
    for j in 0..ny - 1 {
        for i in 0..nx - 1 {
            let (a, b, c, d) = (at(i, j), at(i + 1, j), at(i + 1, j + 1), at(i, j + 1));
            t.push([a, b, c]);
            t.push([a, c, d]);
        }
    }
    // The rim, counter-clockwise seen from above.
    let mut rim: Vec<(usize, usize)> = Vec::with_capacity(2 * (nx + ny));
    rim.extend((0..nx - 1).map(|i| (i, 0)));
    rim.extend((0..ny - 1).map(|j| (nx - 1, j)));
    rim.extend((1..nx).rev().map(|i| (i, ny - 1)));
    rim.extend((1..ny).rev().map(|j| (0, j)));
    let floor = p.len() as u32;
    for &(i, j) in &rim {
        push(&mut p, i as f64 * step, j as f64 * step, 0.0);
    }
    let centre = p.len() as u32;
    push(
        &mut p,
        (nx - 1) as f64 * step / 2.0,
        (ny - 1) as f64 * step / 2.0,
        0.0,
    );
    let n = rim.len();
    for k in 0..n {
        let (pt, qt) = (
            at(rim[k].0, rim[k].1),
            at(rim[(k + 1) % n].0, rim[(k + 1) % n].1),
        );
        let (pb, qb) = (floor + k as u32, floor + ((k + 1) % n) as u32);
        t.push([pb, qb, qt]);
        t.push([pb, qt, pt]);
        t.push([centre, qb, pb]);
    }
    Mesh::new(p, t)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn closed(m: &Mesh, volume: f64, within: f64) {
        let r = crate::analyze(m);
        assert_eq!(
            (r.open_edges, r.non_manifold_edges, r.inconsistent_edges),
            (0, 0, 0),
            "{r:?}"
        );
        let v = m.signed_volume();
        assert!((v - volume).abs() <= volume * within, "{v} vs {volume}");
        assert!(m.bounds().min.z.abs() < 1e-6);
    }

    #[test]
    fn solids_are_closed_with_their_volume() {
        closed(&sphere(5.0, 64), 4.0 / 3.0 * PI * 125.0, 0.01);
        closed(&frustum(5.0, 5.0, 10.0, 96, 0.0), PI * 25.0 * 10.0, 0.01);
        closed(&frustum(5.0, 0.0, 9.0, 96, 0.0), PI * 25.0 * 3.0, 0.01);
        closed(&pyramid(10.0, 6.0), 100.0 * 2.0, 1e-6);
        // A square peg with a chamfered tip: 2 × 2 × 3, less the tip's
        // rim (a 2 → 1 mm square frustum 0.5 high).
        let r = std::f64::consts::SQRT_2;
        let peg = lathe(&[(0.0, r), (2.5, r), (3.0, r / 2.0)], 4, FRAC_PI_4);
        let tip = 0.5 / 3.0 * (4.0 + 2.0 + 1.0);
        closed(&peg, 4.0 * 2.5 + tip, 1e-6);
        assert!((peg.bounds().max.x - 1.0).abs() < 1e-6);
        let b = pyramid(10.0, 6.0).bounds();
        assert!((b.max.x - 5.0).abs() < 1e-5 && (b.max.y - 5.0).abs() < 1e-5);
        closed(&torus(10.0, 2.0, 96), 2.0 * PI * PI * 10.0 * 4.0, 0.01);
    }

    #[test]
    fn extruded_outlines_keep_their_holes() {
        let square = |lo: f64, hi: f64| vec![[lo, lo], [hi, lo], [hi, hi], [lo, hi]];
        // A 10 mm frame (hole 6 mm) with a 2 mm island in the hole, every
        // outline the same direction: nesting decides what is solid.
        let m = extrude(
            &[square(0.0, 10.0), square(2.0, 8.0), square(4.0, 6.0)],
            3.0,
        );
        closed(&m, (100.0 - 36.0 + 4.0) * 3.0, 1e-9);
        // Degenerate outlines are skipped.
        let m = extrude(&[square(0.0, 1.0), vec![[0.0, 0.0], [1.0, 1.0]]], 1.0);
        closed(&m, 1.0, 1e-9);
    }

    #[test]
    fn height_fields_are_closed_solids() {
        // 3 × 2 points 2 mm apart: 1 mm, 2 mm, 3 mm along each row.
        let m = height_field(&[1.0, 2.0, 3.0, 1.0, 2.0, 3.0], 3, 2.0);
        let r = crate::analyze(&m);
        assert!(r.is_clean(), "{r:?}");
        // A ramp from 1 to 3 mm over 4 mm, 2 mm deep.
        assert!((m.signed_volume() - 2.0 * 4.0 * 2.0).abs() < 1e-4);
        let b = m.bounds();
        assert_eq!((b.min.z, b.max.z, b.max.x, b.max.y), (0.0, 3.0, 4.0, 2.0));
        assert!(height_field(&[1.0; 3], 3, 1.0).triangles.is_empty());
    }
}
