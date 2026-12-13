//! Plate preview pictures for printer files and the app: a small CPU
//! rasteriser (z-buffer, Gouraud shading, supersampled).
//!
//! The look: a perspective camera (35° vertical field of view) aimed at the
//! centre of the models' bounding box from above and to one side,
//! d = 0.8 · (half diagonal) / sin(fov/2) away, no plate drawn, light grey
//! models and supports on black.
//!
//! Orientation: the camera sits at (d/2, +d, d/2) in plate coordinates.
//! [`PreviewStyle::goo`] is an unmirrored view of plate coordinates from
//! that camera, as stored in GOO files; [`PreviewStyle::app`] mirrors it
//! left-right.

use rayon::prelude::*;
use rs_core::PrinterProfile;
use rs_formats::goo::v3::{BIG_PREVIEW_SIDE, SMALL_PREVIEW_SIDE, rgb_to_rgb565};
use rs_mesh::{Aabb, Vec3};

use crate::{ObjectKind, SliceObject};

/// Colours and orientation of a preview.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PreviewStyle {
    pub background: [u8; 3],
    pub model: [u8; 3],
    pub support: [u8; 3],
    /// Mirror left-right.
    pub mirror: bool,
    /// Samples per pixel along each axis (anti-aliasing).
    pub supersample: u32,
}

impl PreviewStyle {
    /// As written into GOO files.
    pub fn goo() -> Self {
        Self {
            background: [0, 0, 0],
            model: [204, 204, 210],
            support: [230, 230, 236],
            mirror: false,
            supersample: 3,
        }
    }

    /// The same preview mirrored left-right (relative to [`Self::goo`]).
    pub fn app() -> Self {
        Self {
            mirror: true,
            ..Self::goo()
        }
    }
}

/// A GOO preview (RGB565 big-endian, rows top-down) of `size` = (width,
/// height) pixels, in the [`PreviewStyle::goo`] style.
pub fn render_preview(
    objects: &[SliceObject],
    printer: &PrinterProfile,
    size: (u32, u32),
) -> Vec<u8> {
    rgb_to_rgb565(&preview_rgb(objects, printer, size, &PreviewStyle::goo()))
}

/// Both GOO previews: (116 × 116, 290 × 290), RGB565 big-endian.
pub fn goo_previews(objects: &[SliceObject], printer: &PrinterProfile) -> (Vec<u8>, Vec<u8>) {
    let small = SMALL_PREVIEW_SIDE as u32;
    let big = BIG_PREVIEW_SIDE as u32;
    (
        render_preview(objects, printer, (small, small)),
        render_preview(objects, printer, (big, big)),
    )
}

/// An 8-bit RGB preview, rows top-down. The camera frames the model
/// objects (the supports when there are none); hole objects are not drawn.
/// With nothing to draw, the picture is plain background.
pub fn preview_rgb(
    objects: &[SliceObject],
    printer: &PrinterProfile,
    size: (u32, u32),
    style: &PreviewStyle,
) -> Vec<u8> {
    let (w, h) = (size.0.max(1), size.1.max(1));
    let ss = style.supersample.clamp(1, 4);
    let (sw, sh) = (w * ss, h * ss);
    let drawn: Vec<&SliceObject> = objects
        .iter()
        .filter(|o| o.kind != ObjectKind::Hole)
        .collect();
    // Frame the models; supports only when there is nothing else.
    let frame = |models: bool| {
        drawn
            .iter()
            .filter(|o| o.kind.is_model() == models)
            .fold(Aabb::EMPTY, |b, o| b.union(o.mesh.bounds()))
    };
    let mut bounds = frame(true);
    if bounds.is_empty() {
        bounds = frame(false);
    }
    if bounds.is_empty() {
        let (x, y) = (printer.size_x_mm * 0.5, printer.size_y_mm * 0.5);
        bounds = Aabb {
            min: Vec3::new(-x, -y, 0.0),
            max: Vec3::new(x, y, 1.0),
        };
    }
    let cam = Camera::framing(&bounds, sw, sh);
    let tris: Vec<ScreenTri> = drawn
        .par_iter()
        .flat_map_iter(|o| {
            let colour = if o.kind == ObjectKind::Support {
                style.support
            } else {
                style.model
            };
            project_object(o, &cam, colour.map(f32::from))
        })
        .collect();
    // Rasterise in horizontal bands, one task each.
    let band = 16u32;
    let bands: Vec<Vec<[f32; 3]>> = (0..sh.div_ceil(band))
        .into_par_iter()
        .map(|b| {
            let y0 = b * band;
            let y1 = (y0 + band).min(sh);
            raster_band(&tris, sw, y0, y1, style.background.map(f32::from))
        })
        .collect();
    let colour: Vec<[f32; 3]> = bands.into_iter().flatten().collect();
    // Box-filter down to the output size.
    let n = (ss * ss) as f32;
    let mut out = Vec::with_capacity((w * h * 3) as usize);
    for y in 0..h {
        for x in 0..w {
            let sx = if style.mirror { w - 1 - x } else { x };
            let mut acc = [0f32; 3];
            for dy in 0..ss {
                let row = ((y * ss + dy) * sw) as usize;
                for dx in 0..ss {
                    let c = colour[row + (sx * ss + dx) as usize];
                    for k in 0..3 {
                        acc[k] += c[k];
                    }
                }
            }
            out.extend(acc.map(|v| (v / n).round().clamp(0.0, 255.0) as u8));
        }
    }
    out
}

struct Camera {
    eye: Vec3,
    right: Vec3,
    up: Vec3,
    forward: Vec3,
    focal: f64,
    cx: f64,
    cy: f64,
}

impl Camera {
    const FOV_DEG: f64 = 35.0;

    fn framing(b: &Aabb, w: u32, h: u32) -> Self {
        let centre = b.center();
        let radius = (b.max - centre).length().max(1e-3);
        let half_fov = (Self::FOV_DEG * 0.5).to_radians();
        let d = 0.8 * radius / half_fov.sin();
        let eye = centre + Vec3::new(d * 0.5, d, d * 0.5);
        let forward = (centre - eye).normalized();
        let right = forward.cross(Vec3::Z).normalized();
        let up = right.cross(forward);
        Self {
            eye,
            right,
            up,
            forward,
            focal: f64::from(h) * 0.5 / half_fov.tan(),
            cx: f64::from(w) * 0.5,
            cy: f64::from(h) * 0.5,
        }
    }

    /// Screen x, y (pixels, y down) and 1/depth; `None` behind the camera.
    fn project(&self, p: Vec3) -> Option<[f32; 3]> {
        let v = p - self.eye;
        let z = v.dot(self.forward);
        if z <= 1e-6 {
            return None;
        }
        Some([
            (self.cx + v.dot(self.right) * self.focal / z) as f32,
            (self.cy - v.dot(self.up) * self.focal / z) as f32,
            (1.0 / z) as f32,
        ])
    }
}

/// A triangle in screen space with a colour per corner.
struct ScreenTri {
    p: [[f32; 3]; 3],
    c: [[f32; 3]; 3],
    y_min: f32,
    y_max: f32,
}

/// Brightness of a surface with unit normal `n` (facing the viewer).
fn shade(n: Vec3, cam: &Camera) -> f64 {
    // Key light over the viewer's left shoulder, a fill from straight above,
    // and ambient.
    let key = (-cam.forward + cam.up * 0.7 - cam.right * 0.4).normalized();
    let ambient = 0.32;
    let k = n.dot(key).max(0.0);
    let fill = n.dot(Vec3::Z).max(0.0);
    (ambient + 0.62 * k + 0.18 * fill).min(1.05)
}

fn project_object(o: &SliceObject, cam: &Camera, colour: [f32; 3]) -> Vec<ScreenTri> {
    let mesh = &o.mesh;
    let nv = mesh.positions.len();
    let valid = |t: &[u32; 3]| t.iter().all(|&i| (i as usize) < nv);
    // Area-weighted vertex normals for smooth shading.
    let mut vn = vec![Vec3::ZERO; nv];
    for t in mesh.triangles.iter().filter(|t| valid(t)) {
        let [a, b, c] = t.map(|i| mesh.vertex(i));
        let n = (b - a).cross(c - a);
        for &i in t {
            vn[i as usize] = vn[i as usize] + n;
        }
    }
    let vn: Vec<Vec3> = vn.into_iter().map(Vec3::normalized).collect();
    let screen: Vec<Option<[f32; 3]>> = mesh
        .positions
        .iter()
        .map(|&p| cam.project(Vec3::from_f32(p)))
        .collect();
    let mut out = Vec::with_capacity(mesh.triangles.len());
    for t in mesh.triangles.iter().filter(|t| valid(t)) {
        let Some(p) = t
            .iter()
            .map(|&i| screen[i as usize])
            .collect::<Option<Vec<_>>>()
        else {
            continue;
        };
        let [a, b, c] = t.map(|i| mesh.vertex(i));
        let fnorm = (b - a).cross(c - a).normalized();
        if fnorm == Vec3::ZERO {
            continue;
        }
        // Light whichever side faces the camera (open meshes, supports).
        let flip = if fnorm.dot(cam.eye - a) < 0.0 {
            -1.0
        } else {
            1.0
        };
        let corner = |k: usize| {
            let n = vn[t[k] as usize];
            // Keep hard edges hard.
            let n = if n.dot(fnorm) > 0.6 { n } else { fnorm };
            let s = shade(n * flip, cam) as f32;
            colour.map(|v| (v * s).min(255.0))
        };
        let p = [p[0], p[1], p[2]];
        out.push(ScreenTri {
            p,
            c: [corner(0), corner(1), corner(2)],
            y_min: p[0][1].min(p[1][1]).min(p[2][1]),
            y_max: p[0][1].max(p[1][1]).max(p[2][1]),
        });
    }
    out
}

fn raster_band(tris: &[ScreenTri], w: u32, y0: u32, y1: u32, bg: [f32; 3]) -> Vec<[f32; 3]> {
    let rows = (y1 - y0) as usize;
    let mut colour = vec![bg; rows * w as usize];
    let mut depth = vec![0f32; rows * w as usize];
    let (fy0, fy1) = (y0 as f32, y1 as f32);
    for t in tris {
        if t.y_max < fy0 || t.y_min >= fy1 {
            continue;
        }
        let [a, b, c] = t.p;
        let area = (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
        if area.abs() < 1e-12 {
            continue;
        }
        let inv = 1.0 / area;
        let xmin = a[0].min(b[0]).min(c[0]).floor().max(0.0) as u32;
        let xmax = (a[0].max(b[0]).max(c[0]).ceil() as i64).clamp(0, i64::from(w)) as u32;
        let ymin = (t.y_min.floor().max(fy0)) as u32;
        let ymax = (t.y_max.ceil() as i64).clamp(i64::from(y0), i64::from(y1)) as u32;
        for y in ymin..ymax {
            let py = y as f32 + 0.5;
            let row = (y - y0) as usize * w as usize;
            for x in xmin..xmax {
                let px = x as f32 + 0.5;
                // Barycentric weights; inside when all have the area's sign.
                let w0 = ((b[0] - px) * (c[1] - py) - (b[1] - py) * (c[0] - px)) * inv;
                let w1 = ((c[0] - px) * (a[1] - py) - (c[1] - py) * (a[0] - px)) * inv;
                let w2 = 1.0 - w0 - w1;
                if w0 < 0.0 || w1 < 0.0 || w2 < 0.0 {
                    continue;
                }
                let z = w0 * a[2] + w1 * b[2] + w2 * c[2];
                let i = row + x as usize;
                if z <= depth[i] {
                    continue;
                }
                depth[i] = z;
                colour[i] =
                    std::array::from_fn(|k| w0 * t.c[0][k] + w1 * t.c[1][k] + w2 * t.c[2][k]);
            }
        }
    }
    colour
}

#[cfg(test)]
mod tests {
    use super::*;
    use rs_formats::goo::v3::{BIG_PREVIEW_LEN, SMALL_PREVIEW_LEN};
    use rs_mesh::cuboid;
    use std::sync::Arc;

    fn scene() -> Vec<SliceObject> {
        vec![
            SliceObject {
                mesh: Arc::new(cuboid(
                    Vec3::new(-10.0, -10.0, 5.0),
                    Vec3::new(10.0, 10.0, 25.0),
                )),
                kind: ObjectKind::Model,
            },
            SliceObject {
                mesh: Arc::new(cuboid(Vec3::new(-1.0, -1.0, 0.0), Vec3::new(1.0, 1.0, 5.0))),
                kind: ObjectKind::Support,
            },
        ]
    }

    #[test]
    fn goo_previews_have_the_right_size_and_content() {
        let printer = PrinterProfile::elegoo_saturn_4_ultra();
        let (small, big) = goo_previews(&scene(), &printer);
        assert_eq!(small.len(), SMALL_PREVIEW_LEN);
        assert_eq!(big.len(), BIG_PREVIEW_LEN);
        for img in [&small, &big] {
            let lit = img
                .as_chunks::<2>()
                .0
                .iter()
                .filter(|p| **p != [0, 0])
                .count();
            let total = img.len() / 2;
            // The box fills a good part of the frame, but not all of it.
            assert!(lit > total / 10 && lit < total * 9 / 10, "{lit} of {total}");
        }
    }

    #[test]
    fn mirror_flips_columns_and_empty_plate_is_background() {
        let printer = PrinterProfile::elegoo_saturn_4_ultra();
        // An off-centre pair so the picture is not symmetric.
        let mut objs = scene();
        objs.push(SliceObject {
            mesh: Arc::new(cuboid(
                Vec3::new(10.0, -10.0, 0.0),
                Vec3::new(30.0, -5.0, 8.0),
            )),
            kind: ObjectKind::Model,
        });
        let a = preview_rgb(&objs, &printer, (40, 30), &PreviewStyle::app());
        let b = preview_rgb(&objs, &printer, (40, 30), &PreviewStyle::goo());
        assert_eq!(a.len(), 40 * 30 * 3);
        assert_ne!(a, b);
        for y in 0..30 {
            for x in 0..40 {
                let i = (y * 40 + x) * 3;
                let j = (y * 40 + 39 - x) * 3;
                assert_eq!(a[i..i + 3], b[j..j + 3]);
            }
        }
        let empty = preview_rgb(&[], &printer, (8, 8), &PreviewStyle::app());
        assert!(empty.iter().all(|&v| v == 0));
    }
}
