//! The print settings cards that change the layer pictures the printer
//! shows: each frame is drawn by the slicer's own layer renderer
//! (`rs_raster::render_layer`, with `rs_engine::layer_options`), and each
//! pixel stands as a column as tall as it is lit. Pixels lit part-way are
//! marked.

use std::sync::Arc;

use rs_core::{AntiAliasing, ImageEffects, InteriorMode, ResinProfile};
use rs_mesh::{Mesh, Vec3};
use rs_raster::{LayerShapes, PixelGrid};

use super::{Look, Scene, look, slab};

/// Which setting a card sweeps.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Part {
    AntiAliasing,
    Blur,
    XyCompensation,
    GreyCompensation,
    RimGrey,
    Hd,
    Dilate,
    GreyOffset,
    Inside,
    InsideOutline,
    InsideLight,
    InsideSpacing,
    InsideWall,
}

/// The inside patterns in the window's order.
pub(super) const INSIDE: [InteriorMode; 6] = [
    InteriorMode::Solid,
    InteriorMode::Dim,
    InteriorMode::Grid,
    InteriorMode::Diagonal,
    InteriorMode::Lattice,
    InteriorMode::Gyroid,
];

/// Frame `k` (value `v`) of `part`'s card.
pub(super) fn scene(part: Part, k: usize, v: f64) -> Scene {
    let on = k > 0;
    let mut e = ImageEffects::default();
    let mut resin = ResinProfile::default();
    // Edge cards sharpen nothing but what they are about; grey ones start
    // from 4× anti-aliasing so there is grey to change.
    let grey = AntiAliasing::X4;
    let comp = -0.1;
    match part {
        Part::AntiAliasing => {
            e.anti_aliasing = AntiAliasing::from_level(v as u32).unwrap_or_default()
        }
        Part::Blur => e.blur_px = v as u32,
        Part::XyCompensation => resin.normal.xy_compensation_mm = v,
        Part::GreyCompensation => {
            resin.normal.xy_compensation_mm = comp;
            resin.normal.compensation_grey_pct = 50.0;
            resin.compensation_use_grey = on;
        }
        Part::RimGrey => {
            resin.normal.xy_compensation_mm = comp;
            resin.compensation_use_grey = true;
            resin.normal.compensation_grey_pct = v;
        }
        Part::Hd => {
            e.anti_aliasing = grey;
            e.hd_anti_aliasing = on;
        }
        Part::Dilate => {
            e.blur_px = 2;
            e.dilate_blur = on;
        }
        Part::GreyOffset => {
            e.anti_aliasing = grey;
            e.grey_offset_pct = v as u8;
        }
        Part::Inside => e.interior = INSIDE[k % INSIDE.len()],
        Part::InsideOutline => {
            e.interior = InteriorMode::Grid;
            e.interior_wall_um = v as u32;
        }
        Part::InsideLight => {
            e.interior = InteriorMode::Dim;
            e.interior_dim_pct = v as u8;
        }
        Part::InsideSpacing => {
            e.interior = InteriorMode::Grid;
            e.infill_pitch_um = v as u32;
        }
        Part::InsideWall => {
            e.interior = InteriorMode::Grid;
            e.infill_line_um = v as u32;
        }
    }
    let inside = matches!(
        part,
        Part::Inside
            | Part::InsideOutline
            | Part::InsideLight
            | Part::InsideSpacing
            | Part::InsideWall
    );
    // A layer well past the bottom and transition layers.
    let options = rs_engine::layer_options(&e, &resin, 1000);
    if inside {
        // A square 16 mm across, the same above and below.
        let n = 64;
        let ring = square(7.5);
        let shapes = LayerShapes {
            body: vec![ring.clone()],
            body_near: vec![vec![ring]; 4],
            z_mm: 5.0,
            ..LayerShapes::default()
        };
        picture(&shapes, n, 16.0, &options, 1.2, 0.0)
    } else {
        // A disc 0.7 mm across, at 50 µm pixels.
        let n = 20;
        let shapes = LayerShapes {
            body: vec![disc([0.0, 0.0], 0.35)],
            ..LayerShapes::default()
        };
        picture(&shapes, n, 1.0, &options, 2.5, 0.2)
    }
}

/// A square ring `half` mm from the middle, wound anticlockwise.
fn square(half: f64) -> Vec<[f64; 2]> {
    vec![[-half, -half], [half, -half], [half, half], [-half, half]]
}

/// A disc ring, wound anticlockwise.
fn disc(c: [f64; 2], r: f64) -> Vec<[f64; 2]> {
    (0..96)
        .map(|i| {
            let a = std::f64::consts::TAU * f64::from(i) / 96.0;
            [c[0] + r * a.cos(), c[1] + r * a.sin()]
        })
        .collect()
}

/// The layer `shapes` drawn on an `n`×`n` screen `mm` across: each lit run
/// of a row a block as tall as it is lit (`tall` at full light) on a sheet
/// `base` thick, 20 units across in all.
fn picture(
    shapes: &LayerShapes,
    n: u32,
    mm: f64,
    options: &rs_raster::LayerOptions,
    tall: f64,
    base: f64,
) -> Scene {
    let grid = PixelGrid::centered(n, n, mm, mm, false, false);
    let image = rs_raster::render_layer(shapes, &grid, options);
    let w = 20.0 / f64::from(n);
    let half = 10.0;
    let mut full = if base > 0.0 {
        slab([-half, -half, 0.0], [half, half, base])
    } else {
        Mesh::default()
    };
    let mut part = Mesh::default();
    let mut at = 0u64;
    let width = u64::from(n);
    for (value, len) in image.runs() {
        let mut left = len;
        while left > 0 {
            let (row, col) = (at / width, at % width);
            let take = left.min(width - col);
            if value > 0 {
                let h = base + tall * f64::from(value) / 255.0;
                let (x0, y0) = (col as f64 * w - half, row as f64 * w - half);
                let block = slab([x0, y0, base], [x0 + take as f64 * w, y0 + w, h]);
                if value == 255 { &mut full } else { &mut part }.append(&block);
            }
            at += take;
            left -= take;
        }
    }
    Scene {
        parts: vec![(Arc::new(full), Look::Model), (Arc::new(part), Look::Mark)],
        camera: if tall > 2.0 {
            look(Vec3::new(0.0, 0.0, 1.0), 31.0, 215.0, 40.0)
        } else {
            look(Vec3::new(0.0, 0.0, 0.0), 37.0, 200.0, 58.0)
        },
        overhangs: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lit(part: Part, k: usize, v: f64) -> usize {
        let s = scene(part, k, v);
        s.parts[0].0.triangles.len() + s.parts[1].0.triangles.len()
    }

    #[test]
    fn layer_picture_scenes_follow_their_setting() {
        let grey = |part, k, v| scene(part, k, v).parts[1].0.triangles.len();
        assert_eq!(
            grey(Part::AntiAliasing, 0, 1.0),
            0,
            "no grey without anti-aliasing"
        );
        assert!(grey(Part::AntiAliasing, 3, 8.0) > 0, "grey edge pixels");
        assert_ne!(
            lit(Part::XyCompensation, 0, -0.1),
            lit(Part::XyCompensation, 4, 0.1)
        );
        assert_ne!(
            lit(Part::Inside, 0, 0.0),
            lit(Part::Inside, 2, 0.0),
            "grid walls"
        );
        assert_ne!(
            lit(Part::InsideSpacing, 0, 3000.0),
            lit(Part::InsideSpacing, 1, 9000.0)
        );
    }
}
