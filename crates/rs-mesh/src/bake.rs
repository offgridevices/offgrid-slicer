//! Normal-map baking for a simplified mesh: the detail of the original
//! surface is kept as a texture, so the light model still looks detailed.
//!
//! Each triangle of the simplified mesh gets its own patch of the texture,
//! unfolded without distortion (longest edge along the bottom) at the same
//! scale for all, packed in rows. `border` pixels around each patch repeat
//! its edge so filtering does not bleed in the background; `spacing`
//! pixels separate the patches. Every pixel looks along the simplified
//! surface's normal for the nearest point of the original surface and
//! stores that face's normal in tangent space (OpenGL convention: red =
//! +U, green = +V, blue = out of the surface).

use crate::bvh::Bvh;
use crate::math::Vec3;
use crate::mesh::Mesh;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BakeOptions {
    /// Texture width and height in pixels.
    pub size: u32,
    pub border_px: u32,
    pub spacing_px: u32,
}

impl Default for BakeOptions {
    fn default() -> Self {
        Self {
            size: 2048,
            border_px: 2,
            spacing_px: 4,
        }
    }
}

pub struct NormalMap {
    pub size: u32,
    /// RGBA, rows top to bottom.
    pub rgba: Vec<u8>,
    /// Texture coordinates of each triangle's corners (V up, as OBJ files
    /// use).
    pub uvs: Vec<[[f32; 2]; 3]>,
}

/// One triangle unfolded flat: corner order rotated so `base` is the
/// longest edge, laid from (0, h) to (len, h) with the third corner at
/// (apex, 0) (pixels, Y down), so V runs towards the apex.
struct Flat {
    /// Original corner index that sits at the left end of the base.
    first: usize,
    len: f64,
    apex: f64,
    height: f64,
    /// Along the base, and from the base towards the apex (unit vectors).
    t: Vec3,
    b: Vec3,
    n: Vec3,
}

fn unfold(tri: [Vec3; 3]) -> Flat {
    let first = (0..3)
        .max_by(|&i, &j| {
            let e = |k: usize| (tri[(k + 1) % 3] - tri[k]).length();
            e(i).total_cmp(&e(j))
        })
        .expect("three edges");
    let (a, b, c) = (tri[first], tri[(first + 1) % 3], tri[(first + 2) % 3]);
    let len = (b - a).length();
    let t = if len > 0.0 {
        (b - a) * (1.0 / len)
    } else {
        Vec3::X
    };
    let ac = c - a;
    let apex = ac.dot(t).clamp(0.0, len);
    let up = ac - t * ac.dot(t);
    let height = up.length();
    let bv = if height > 0.0 {
        up * (1.0 / height)
    } else {
        t.cross(Vec3::Z).normalized()
    };
    Flat {
        first,
        len,
        apex,
        height,
        t,
        b: bv,
        n: t.cross(bv),
    }
}

/// Top-left corners of each patch at `scale` px/mm, or `None` if they do
/// not fit. Rows of patches, tallest first.
fn pack(flats: &[Flat], order: &[usize], scale: f64, o: &BakeOptions) -> Option<Vec<(u32, u32)>> {
    let pad = 2 * o.border_px + o.spacing_px;
    let size = o.size;
    let dims = |f: &Flat| {
        (
            (f.len * scale).ceil() as u32 + 1 + pad,
            (f.height * scale).ceil() as u32 + 1 + pad,
        )
    };
    let mut at = vec![(0, 0); flats.len()];
    let (mut x, mut y, mut row_h) = (0u32, 0u32, 0u32);
    for &i in order {
        let (w, h) = dims(&flats[i]);
        if w > size {
            return None;
        }
        if x + w > size {
            y += row_h;
            x = 0;
            row_h = 0;
        }
        if y + h > size {
            return None;
        }
        at[i] = (x + o.border_px, y + o.border_px);
        x += w;
        row_h = row_h.max(h);
    }
    Some(at)
}

/// Barycentric weights of `p` in the 2-D triangle `q`.
fn barycentric(p: [f64; 2], q: [[f64; 2]; 3]) -> [f64; 3] {
    let d = (q[1][1] - q[2][1]) * (q[0][0] - q[2][0]) + (q[2][0] - q[1][0]) * (q[0][1] - q[2][1]);
    if d.abs() < 1e-12 {
        return [1.0 / 3.0; 3];
    }
    let l0 = ((q[1][1] - q[2][1]) * (p[0] - q[2][0]) + (q[2][0] - q[1][0]) * (p[1] - q[2][1])) / d;
    let l1 = ((q[2][1] - q[0][1]) * (p[0] - q[2][0]) + (q[0][0] - q[2][0]) * (p[1] - q[2][1])) / d;
    [l0, l1, 1.0 - l0 - l1]
}

/// Closest point to `p` on segment `a`–`b`.
fn on_segment(p: [f64; 2], a: [f64; 2], b: [f64; 2]) -> [f64; 2] {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let l2 = dx * dx + dy * dy;
    let t = if l2 > 0.0 {
        (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / l2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    [a[0] + dx * t, a[1] + dy * t]
}

/// Bake the normal map of `high` (the original) onto `low` (its
/// simplified version, in the same coordinates).
pub fn bake_normal_map(low: &Mesh, high: &Mesh, o: &BakeOptions) -> Result<NormalMap, String> {
    if o.size < 16 || o.size > 16384 {
        return Err(format!("texture size {} is outside 16–16384", o.size));
    }
    let flats: Vec<Flat> = (0..low.triangles.len())
        .map(|t| unfold(low.triangle(t)))
        .collect();
    let mut order: Vec<usize> = (0..flats.len()).collect();
    order.sort_by(|&a, &b| flats[b].height.total_cmp(&flats[a].height));
    // Largest scale that still fits.
    let longest = flats.iter().map(|f| f.len).fold(0.0, f64::max).max(1e-9);
    let (mut lo, mut hi) = (0.0, f64::from(o.size) / longest);
    let mut best = pack(&flats, &order, lo, o).ok_or_else(|| {
        format!(
            "{} triangles do not fit in a {} px texture with these borders; use a bigger texture or fewer triangles",
            flats.len(),
            o.size
        )
    })?;
    for _ in 0..30 {
        let mid = (lo + hi) / 2.0;
        match pack(&flats, &order, mid, o) {
            Some(at) => {
                lo = mid;
                best = at;
            }
            None => hi = mid,
        }
    }
    let scale = lo;

    let size = o.size as usize;
    let mut rgba = [128u8, 128, 255, 255].repeat(size * size);
    let bvh = Bvh::build(high);
    let diag = high.bounds().size().length().max(1e-6);
    let reach = diag * 0.05;
    let border = f64::from(o.border_px);
    let mut hits = Vec::new();
    let mut uvs = vec![[[0.0f32; 2]; 3]; flats.len()];
    for (ti, f) in flats.iter().enumerate() {
        let tri = low.triangle(ti);
        let corner = |k: usize| tri[(f.first + k) % 3];
        let (ox, oy) = (f64::from(best[ti].0), f64::from(best[ti].1));
        let h = f.height * scale;
        // Base left, base right, apex (pixels, Y down).
        let q = [
            [ox, oy + h],
            [ox + f.len * scale, oy + h],
            [ox + f.apex * scale, oy],
        ];
        for (k, qk) in q.iter().enumerate() {
            uvs[ti][(f.first + k) % 3] = [
                (qk[0] / size as f64) as f32,
                (1.0 - qk[1] / size as f64) as f32,
            ];
        }
        let x0 = (ox - border).floor().max(0.0) as usize;
        let y0 = (oy - border).floor().max(0.0) as usize;
        let x1 = ((ox + f.len * scale + border).ceil() as usize + 1).min(size);
        let y1 = ((oy + h + border).ceil() as usize + 1).min(size);
        for py in y0..y1 {
            for px in x0..x1 {
                let c = [px as f64 + 0.5, py as f64 + 0.5];
                let mut w = barycentric(c, q);
                if w.iter().any(|&v| v < 0.0) {
                    // Outside: use the nearest edge point, within the border.
                    let near = [(0, 1), (1, 2), (2, 0)]
                        .map(|(a, b)| on_segment(c, q[a], q[b]))
                        .into_iter()
                        .min_by(|a, b| {
                            let d = |p: &[f64; 2]| (p[0] - c[0]).powi(2) + (p[1] - c[1]).powi(2);
                            d(a).total_cmp(&d(b))
                        })
                        .expect("three edges");
                    if (near[0] - c[0]).hypot(near[1] - c[1]) > border + 0.5 {
                        continue;
                    }
                    w = barycentric(near, q).map(|v| v.clamp(0.0, 1.0));
                }
                let p = corner(0) * w[0] + corner(1) * w[1] + corner(2) * w[2];
                let from = p + f.n * reach;
                bvh.ray_hits(from, -f.n, 2.0 * reach, &mut hits);
                let normal = hits
                    .iter()
                    .min_by(|a, b| (a.t - reach).abs().total_cmp(&(b.t - reach).abs()))
                    .map(|hit| {
                        let [a, b, c] = high.triangle(hit.triangle as usize);
                        (b - a).cross(c - a).normalized()
                    })
                    .filter(|n| n.length() > 0.5)
                    .unwrap_or(f.n);
                let enc = |v: f64| ((v.clamp(-1.0, 1.0) * 0.5 + 0.5) * 255.0).round() as u8;
                let i = (py * size + px) * 4;
                rgba[i] = enc(normal.dot(f.t));
                rgba[i + 1] = enc(normal.dot(f.b));
                rgba[i + 2] = enc(normal.dot(f.n));
            }
        }
    }
    Ok(NormalMap {
        size: o.size,
        rgba,
        uvs,
    })
}

/// Wavefront OBJ text for `mesh` with the baked texture coordinates and
/// flat face normals, using material `material` from `mtl_file`.
pub fn textured_obj(mesh: &Mesh, uvs: &[[[f32; 2]; 3]], mtl_file: &str, material: &str) -> String {
    use std::fmt::Write;
    let mut s = String::with_capacity(mesh.positions.len() * 40 + mesh.triangles.len() * 120);
    let _ = writeln!(s, "# OffGrid Slicer low-detail model with normal map");
    let _ = writeln!(s, "mtllib {mtl_file}");
    let _ = writeln!(s, "o {material}");
    for p in &mesh.positions {
        let _ = writeln!(s, "v {} {} {}", p[0], p[1], p[2]);
    }
    for t in uvs {
        for uv in t {
            let _ = writeln!(s, "vt {:.6} {:.6}", uv[0], uv[1]);
        }
    }
    for t in 0..mesh.triangles.len() {
        let [a, b, c] = mesh.triangle(t);
        let n = (b - a).cross(c - a).normalized();
        let _ = writeln!(s, "vn {:.6} {:.6} {:.6}", n.x, n.y, n.z);
    }
    let _ = writeln!(s, "usemtl {material}");
    for (t, tri) in mesh.triangles.iter().enumerate() {
        let _ = write!(s, "f");
        for (k, &v) in tri.iter().enumerate() {
            let _ = write!(s, " {}/{}/{}", v + 1, t * 3 + k + 1, t + 1);
        }
        s.push('\n');
    }
    s
}

/// The matching material file.
pub fn textured_mtl(material: &str, normal_map_png: &str) -> String {
    format!(
        "newmtl {material}\nKd 0.80 0.80 0.80\nKs 0.10 0.10 0.10\nNs 30\nnorm {normal_map_png}\nmap_Bump {normal_map_png}\n"
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mesh::cuboid;

    fn pixel(m: &NormalMap, uv: [f32; 2]) -> [u8; 3] {
        let x = ((uv[0] * m.size as f32) as usize).min(m.size as usize - 1);
        let y = (((1.0 - uv[1]) * m.size as f32) as usize).min(m.size as usize - 1);
        let i = (y * m.size as usize + x) * 4;
        [m.rgba[i], m.rgba[i + 1], m.rgba[i + 2]]
    }

    #[test]
    fn flat_surface_bakes_straight_up() {
        let b = cuboid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0));
        let m = bake_normal_map(
            &b,
            &b,
            &BakeOptions {
                size: 256,
                ..Default::default()
            },
        )
        .unwrap();
        // Each triangle's centre reads "straight out": (128, 128, 255).
        for uv in &m.uvs {
            let c = [
                (uv[0][0] + uv[1][0] + uv[2][0]) / 3.0,
                (uv[0][1] + uv[1][1] + uv[2][1]) / 3.0,
            ];
            let p = pixel(&m, c);
            assert!(
                p[0].abs_diff(128) <= 1 && p[1].abs_diff(128) <= 1 && p[2] >= 254,
                "{p:?}"
            );
        }
        // Patches don't overlap: every UV inside the texture, areas sum ≤ 1.
        let area: f32 = m
            .uvs
            .iter()
            .map(|t| {
                ((t[1][0] - t[0][0]) * (t[2][1] - t[0][1])
                    - (t[2][0] - t[0][0]) * (t[1][1] - t[0][1]))
                    / 2.0
            })
            .sum();
        assert!(area > 0.1 && area < 1.0, "{area}");
        assert!(
            m.uvs
                .iter()
                .flatten()
                .all(|uv| (0.0..=1.0).contains(&uv[0]) && (0.0..=1.0).contains(&uv[1]))
        );
    }

    #[test]
    fn a_ridge_shows_in_the_map() {
        // High: a flat square with a roof-shaped ridge along X; low: flat.
        let high = Mesh {
            positions: vec![
                [0.0, 0.0, 0.0],
                [10.0, 0.0, 0.0],
                [10.0, 5.0, 1.0],
                [0.0, 5.0, 1.0],
                [10.0, 10.0, 0.0],
                [0.0, 10.0, 0.0],
            ],
            triangles: vec![[0, 1, 2], [0, 2, 3], [3, 2, 4], [3, 4, 5]],
        };
        let low = Mesh {
            positions: vec![
                [0.0, 0.0, 0.5],
                [10.0, 0.0, 0.5],
                [10.0, 10.0, 0.5],
                [0.0, 10.0, 0.5],
            ],
            triangles: vec![[0, 1, 2], [0, 2, 3]],
        };
        let m = bake_normal_map(
            &low,
            &high,
            &BakeOptions {
                size: 256,
                ..Default::default()
            },
        )
        .unwrap();
        // Read back as world normals: the y component is negative on the
        // near slope and positive on the far one.
        let mut seen = [false; 2];
        for (ti, uv) in m.uvs.iter().enumerate() {
            let f = unfold(low.triangle(ti));
            for w in [
                [0.6, 0.3, 0.1],
                [0.1, 0.3, 0.6],
                [0.3, 0.1, 0.6],
                [0.2, 0.6, 0.2],
            ] {
                let c = [
                    uv[0][0] * w[0] + uv[1][0] * w[1] + uv[2][0] * w[2],
                    uv[0][1] * w[0] + uv[1][1] * w[1] + uv[2][1] * w[2],
                ];
                let p = pixel(&m, c);
                let d = |v: u8| f64::from(v) / 255.0 * 2.0 - 1.0;
                let n = f.t * d(p[0]) + f.b * d(p[1]) + f.n * d(p[2]);
                let tri = low.triangle(ti);
                let pos =
                    tri[0] * f64::from(w[0]) + tri[1] * f64::from(w[1]) + tri[2] * f64::from(w[2]);
                if pos.y < 4.0 {
                    assert!(n.y < -0.1, "{pos:?} {n:?}");
                    seen[0] = true;
                } else if pos.y > 6.0 {
                    assert!(n.y > 0.1, "{pos:?} {n:?}");
                    seen[1] = true;
                }
            }
        }
        assert_eq!(seen, [true, true]);
    }

    #[test]
    fn too_many_triangles_for_the_texture() {
        let mut m = cuboid(Vec3::ZERO, Vec3::new(1.0, 1.0, 1.0));
        let base = m.triangles.clone();
        for _ in 0..300 {
            m.triangles.extend(&base);
        }
        let e = bake_normal_map(
            &m,
            &m,
            &BakeOptions {
                size: 32,
                ..Default::default()
            },
        );
        assert!(e.is_err());
    }

    #[test]
    fn obj_lists_uvs_per_corner() {
        let b = cuboid(Vec3::ZERO, Vec3::new(1.0, 1.0, 1.0));
        let m = bake_normal_map(
            &b,
            &b,
            &BakeOptions {
                size: 64,
                ..Default::default()
            },
        )
        .unwrap();
        let obj = textured_obj(&b, &m.uvs, "x.mtl", "lowdetail");
        assert_eq!(obj.lines().filter(|l| l.starts_with("vt ")).count(), 36);
        assert_eq!(obj.lines().filter(|l| l.starts_with("f ")).count(), 12);
        assert!(obj.contains("mtllib x.mtl") && obj.contains("f 1/1/1"));
        let back = crate::io::obj::read_obj(obj.as_bytes(), "x").unwrap();
        assert_eq!(back[0].mesh.triangles.len(), 12);
        assert!(textured_mtl("lowdetail", "x.png").contains("norm x.png"));
    }
}
