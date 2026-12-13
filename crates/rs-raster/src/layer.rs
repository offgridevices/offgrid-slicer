//! One layer image with compensation and image effects.
//!
//! Composition order: model cross-sections,
//! hole objects removed, XY compensation of the result, supports on top
//! (compensated separately when asked), then blur and the grey mapping.

use crate::coverage::{Coverage, coverage_nonzero};
use crate::grey::{GreyImage, GreyMapping, RunBuilder, coverage_runs};
use crate::offset::{inside_nonzero, outline_band};
use crate::{Interior, InteriorFill, LayerShapes, PixelGrid, Spans, fill_nonzero};

/// Closed polygons in millimetres.
type Rings = Vec<Vec<[f64; 2]>>;

/// How one layer is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct LayerOptions {
    /// XY compensation in millimetres (positive grows contours).
    pub compensation_mm: f64,
    /// Grey level (0–1) for the rim removed by a negative compensation.
    pub rim_grey: f32,
    /// Compensate supports too.
    pub compensate_supports: bool,
    /// Anti-aliasing level; 0 or 1 = off (pixel-centre sampling).
    pub aa_levels: u8,
    /// HD anti-aliasing: grey from measured pixel coverage, rounded to
    /// `aa_levels` steps. Otherwise stair-step ramps ([`crate::stairs`]).
    pub hd_aa: bool,
    /// Blur radius in pixels.
    pub blur_px: u32,
    /// After blurring, pixels that were fully lit before it are fully lit
    /// again (the blur only spreads outward).
    pub dilate_blur: bool,
    /// Grey offset, percent (0–100).
    pub grey_offset_pct: u8,
    /// Anti-alias and blur supports; otherwise they are drawn hard-edged
    /// after the blur.
    pub effects_on_supports: bool,
    /// Dim or leave out the inside of the model (see [`crate::interior`]);
    /// with anti-aliasing on, edges then use measured coverage.
    pub interior: Option<Interior>,
}

impl LayerOptions {
    fn aa(&self) -> bool {
        self.aa_levels > 1
    }

    /// The image has grey pixels (otherwise it is drawn as spans).
    pub fn is_grey(&self) -> bool {
        self.aa()
            || self.blur_px > 0
            || (self.compensation_mm < 0.0 && self.rim_grey > 0.0)
            || self.interior.is_some()
    }
}

/// A rendered layer: lit spans, or grey runs.
#[derive(Debug, Clone)]
pub enum LayerImage {
    Binary(Spans),
    Grey(RunBuilder),
}

impl LayerImage {
    /// Row-major `(value, length)` runs covering the whole screen.
    pub fn runs(&self) -> Vec<(u8, u64)> {
        match self {
            Self::Binary(s) => s.runs(),
            Self::Grey(g) => g.runs.clone(),
        }
    }

    pub fn lit_pixels(&self) -> u64 {
        match self {
            Self::Binary(s) => s.lit_pixels(),
            Self::Grey(g) => g.lit,
        }
    }

    pub fn bounds(&self) -> Option<(u32, u32, u32, u32)> {
        match self {
            Self::Binary(s) => s.bounds(),
            Self::Grey(g) => g.bounds,
        }
    }
}

/// Band rings for compensating `rings` by `mm` (holes, if given, limit a
/// growing band to the outline of `rings` minus `holes`).
fn band(
    rings: &[Vec<[f64; 2]>],
    holes: &[Vec<[f64; 2]>],
    mm: f64,
    grid: &PixelGrid,
) -> (Rings, Rings) {
    // A twentieth of the finer pixel pitch keeps the geometry error (arc
    // chords, skipped vertices) below what anti-aliasing can show.
    let px_per_mm = grid.m[0].hypot(grid.m[3]).max(grid.m[1].hypot(grid.m[4]));
    let tol = 0.05 / px_per_mm;
    let r = mm.abs();
    if mm > 0.0 && !holes.is_empty() {
        // Grow the outline of (rings − holes): body edges inside a hole and
        // hole edges outside the body are not part of it. Edges are split
        // where they cross the other outline, so each piece is wholly inside
        // or outside and its midpoint decides.
        let (rings, holes) = (
            split_at_crossings(rings, holes),
            split_at_crossings(holes, rings),
        );
        (
            outline_band(&rings, r, tol, |p| !inside_nonzero(p, &holes)),
            outline_band(&holes, r, tol, |p| inside_nonzero(p, &rings)),
        )
    } else {
        // Shrinking: every point near either outline leaves (rings − holes).
        let mut b = outline_band(rings, r, tol, |_| true);
        b.extend(outline_band(holes, r, tol, |_| true));
        (b, Vec::new())
    }
}

/// `rings` with a vertex added wherever an edge crosses an edge of `others`.
fn split_at_crossings(rings: &[Vec<[f64; 2]>], others: &[Vec<[f64; 2]>]) -> Vec<Vec<[f64; 2]>> {
    type Bbox = [f64; 4];
    let bbox = |ring: &[[f64; 2]]| -> Bbox {
        ring.iter().fold(
            [
                f64::INFINITY,
                f64::INFINITY,
                f64::NEG_INFINITY,
                f64::NEG_INFINITY,
            ],
            |b, p| {
                [
                    b[0].min(p[0]),
                    b[1].min(p[1]),
                    b[2].max(p[0]),
                    b[3].max(p[1]),
                ]
            },
        )
    };
    let boxes: Vec<Bbox> = others.iter().map(|o| bbox(o)).collect();
    let mut ts: Vec<f64> = Vec::new();
    rings
        .iter()
        .map(|ring| {
            let n = ring.len();
            let mut out = Vec::with_capacity(n);
            for i in 0..n {
                let (p, q) = (ring[i], ring[(i + 1) % n]);
                out.push(p);
                let eb = [
                    p[0].min(q[0]),
                    p[1].min(q[1]),
                    p[0].max(q[0]),
                    p[1].max(q[1]),
                ];
                ts.clear();
                for (o, ob) in others.iter().zip(&boxes) {
                    if ob[0] > eb[2] || ob[2] < eb[0] || ob[1] > eb[3] || ob[3] < eb[1] {
                        continue;
                    }
                    let m = o.len();
                    for j in 0..m {
                        let (a, b) = (o[j], o[(j + 1) % m]);
                        if let Some(t) = crossing(p, q, a, b) {
                            ts.push(t);
                        }
                    }
                }
                ts.sort_by(f64::total_cmp);
                for &t in &ts {
                    out.push([p[0] + (q[0] - p[0]) * t, p[1] + (q[1] - p[1]) * t]);
                }
            }
            out
        })
        .collect()
}

/// Parameter `t ∈ (0, 1)` along `p→q` where it properly crosses `a→b`.
fn crossing(p: [f64; 2], q: [f64; 2], a: [f64; 2], b: [f64; 2]) -> Option<f64> {
    let r = [q[0] - p[0], q[1] - p[1]];
    let s = [b[0] - a[0], b[1] - a[1]];
    let den = r[0] * s[1] - r[1] * s[0];
    if den == 0.0 {
        return None;
    }
    let ap = [a[0] - p[0], a[1] - p[1]];
    let t = (ap[0] * s[1] - ap[1] * s[0]) / den;
    let u = (ap[0] * r[1] - ap[1] * r[0]) / den;
    (t > 0.0 && t < 1.0 && (0.0..=1.0).contains(&u)).then_some(t)
}

/// Render a layer: binary spans when no effect needs grey levels (identical
/// to [`crate::rasterize_layer`] without compensation), grey runs otherwise.
pub fn render_layer(shapes: &LayerShapes, grid: &PixelGrid, opt: &LayerOptions) -> LayerImage {
    let comp = opt.compensation_mm;
    let comp_on = comp != 0.0 && comp.is_finite();
    if !opt.is_grey() {
        return LayerImage::Binary(binary_layer(shapes, grid, comp_on.then_some(comp), opt));
    }
    let fill = |rings: &[Vec<[f64; 2]>], aa: bool| -> Coverage {
        if rings.is_empty() {
            Coverage::empty(grid.width, grid.height)
        } else if aa {
            coverage_nonzero(rings.iter().map(Vec::as_slice), grid)
        } else {
            Coverage::from_spans(&fill_nonzero(rings.iter().map(Vec::as_slice), grid))
        }
    };
    let aa = opt.aa();
    let rim = comp_on && comp < 0.0 && opt.rim_grey > 0.0;
    if aa && !opt.hd_aa && opt.blur_px == 0 && !rim && opt.interior.is_none() {
        let (main, supports) = binary_parts(shapes, grid, comp_on.then_some(comp), opt);
        return LayerImage::Grey(crate::stairs::stair_layer(
            &main,
            &supports,
            opt.aa_levels,
            opt.grey_offset_pct,
            opt.effects_on_supports,
        ));
    }
    // Models minus holes, compensated.
    let body = fill(&shapes.body, aa);
    let holes = fill(&shapes.holes, aa);
    let mut main = if shapes.holes.is_empty() {
        body
    } else {
        Coverage::merge(&[&body, &holes], |v| v[0] * (1.0 - v[1]))
    };
    if comp_on {
        let (b1, b2) = band(&shapes.body, &shapes.holes, comp, grid);
        let mut band_rings = b1;
        band_rings.extend(b2);
        let bc = fill(&band_rings, aa);
        main = compensate(&main, &bc, comp, opt.rim_grey);
    }
    if let Some(inside) = &opt.interior {
        main = hollow_or_dim(main, shapes, grid, inside);
    }
    // Supports.
    let sup_aa = aa && opt.effects_on_supports;
    let mut supports = fill(&shapes.supports, sup_aa);
    if comp_on && opt.compensate_supports && !shapes.supports.is_empty() {
        let (b, _) = band(&shapes.supports, &[], comp, grid);
        let bc = fill(&b, sup_aa);
        supports = compensate(&supports, &bc, comp, opt.rim_grey);
    }
    let levels = if aa { opt.aa_levels } else { 1 };
    let mapping = GreyMapping {
        levels,
        // With blur, drop the faint tail (≤ 10 %) so the grey offset does not
        // turn it into a halo.
        cutoff: if opt.blur_px > 0 { 25 } else { 0 },
        offset_pct: opt.grey_offset_pct,
    };
    if opt.blur_px == 0 {
        let all = if supports.is_empty() {
            main
        } else {
            Coverage::merge(&[&main, &supports], |v| v[0] + (1.0 - v[0]) * v[1])
        };
        return LayerImage::Grey(coverage_runs(&all, |v| mapping.finish(mapping.quantize(v))));
    }
    // Blur on a window around the content.
    let blurred_supports = opt.effects_on_supports && !supports.is_empty();
    let content = if blurred_supports {
        Coverage::merge(&[&main, &supports], |v| v[0] + (1.0 - v[0]) * v[1])
    } else {
        main
    };
    let bounds = union(content.bounds(), supports.bounds());
    let Some((c0, r0, c1, r1)) = bounds else {
        let mut rb = RunBuilder::new(grid.width);
        rb.finish(u64::from(grid.width) * u64::from(grid.height));
        return LayerImage::Grey(rb);
    };
    let m = opt.blur_px;
    let (x0, y0) = (c0.saturating_sub(m), r0.saturating_sub(m));
    let (x1, y1) = ((c1 + m).min(grid.width), (r1 + m).min(grid.height));
    let mut img = GreyImage::new(x0, y0, x1 - x0, y1 - y0);
    img.draw(&content, |v| mapping.quantize(v));
    let solid: Vec<bool> = if opt.dilate_blur {
        img.data.iter().map(|&v| v == u8::MAX).collect()
    } else {
        Vec::new()
    };
    img.blur(opt.blur_px);
    for (v, _) in img.data.iter_mut().zip(&solid).filter(|(_, s)| **s) {
        *v = u8::MAX;
    }
    if !blurred_supports && !supports.is_empty() {
        img.paint_over(&supports);
    }
    img.map(|v| mapping.finish(v));
    LayerImage::Grey(img.runs(grid.width, grid.height))
}

/// `main` with its inside dimmed or left out but for the grid walls.
fn hollow_or_dim(
    main: Coverage,
    shapes: &LayerShapes,
    grid: &PixelGrid,
    opt: &Interior,
) -> Coverage {
    let solid = |rings: &Rings| fill_nonzero(rings.iter().map(Vec::as_slice), grid);
    let mut body = solid(&shapes.body);
    if !shapes.holes.is_empty() {
        body = body.combine(&solid(&shapes.holes), |a, b| a && !b);
    }
    let near: Vec<Spans> = shapes.body_near.iter().map(solid).collect();
    let mut inside = crate::interior::interior(&body, &near, grid, opt.wall_mm);
    if !shapes.solid.is_empty() {
        inside = inside.combine(&solid(&shapes.solid), |a, b| a && !b);
    }
    if inside.spans.is_empty() {
        return main;
    }
    match opt.fill {
        InteriorFill::Dim(level) => {
            let level = level.clamp(0.0, 1.0);
            Coverage::merge(&[&main, &Coverage::from_spans(&inside)], |v| {
                if v[1] > 0.0 { v[0].min(level) } else { v[0] }
            })
        }
        InteriorFill::Walls {
            pattern,
            pitch_mm,
            line_mm,
        } => {
            let open =
                crate::interior::wall_holes(&inside, grid, pattern, pitch_mm, line_mm, shapes.z_mm);
            Coverage::merge(&[&main, &Coverage::from_spans(&open)], |v| {
                v[0] * (1.0 - v[1])
            })
        }
    }
}

fn union(
    a: Option<(u32, u32, u32, u32)>,
    b: Option<(u32, u32, u32, u32)>,
) -> Option<(u32, u32, u32, u32)> {
    match (a, b) {
        (Some(a), Some(b)) => Some((a.0.min(b.0), a.1.min(b.1), a.2.max(b.2), a.3.max(b.3))),
        (a, None) => a,
        (None, b) => b,
    }
}

/// Apply a band: growing paints it white; shrinking removes it, or dims the
/// lit part of it to `rim_grey`.
fn compensate(shape: &Coverage, band: &Coverage, mm: f64, rim_grey: f32) -> Coverage {
    if mm > 0.0 {
        Coverage::merge(&[shape, band], |v| v[0] + (1.0 - v[0]) * v[1])
    } else {
        Coverage::merge(&[shape, band], |v| {
            v[0] * (1.0 - v[1]) + v[1] * v[0].min(rim_grey)
        })
    }
}

/// Binary layer: centre-sampled spans, compensation by span arithmetic.
fn binary_layer(
    shapes: &LayerShapes,
    grid: &PixelGrid,
    comp: Option<f64>,
    opt: &LayerOptions,
) -> Spans {
    let (main, supports) = binary_parts(shapes, grid, comp, opt);
    if supports.spans.is_empty() {
        main
    } else {
        main.combine(&supports, |a, b| a || b)
    }
}

/// Centre-sampled models (holes removed, compensated) and supports.
fn binary_parts(
    shapes: &LayerShapes,
    grid: &PixelGrid,
    comp: Option<f64>,
    opt: &LayerOptions,
) -> (Spans, Spans) {
    let fill = |rings: &[Vec<[f64; 2]>]| fill_nonzero(rings.iter().map(Vec::as_slice), grid);
    let mut s = fill(&shapes.body);
    if !shapes.holes.is_empty() {
        s = s.combine(&fill(&shapes.holes), |a, b| a && !b);
    }
    let apply = |s: Spans, rings: &[Vec<[f64; 2]>], holes: &[Vec<[f64; 2]>], mm: f64| {
        let (b1, b2) = band(rings, holes, mm, grid);
        let mut b = b1;
        b.extend(b2);
        let bs = fill(&b);
        if mm > 0.0 {
            s.combine(&bs, |a, b| a || b)
        } else {
            s.combine(&bs, |a, b| a && !b)
        }
    };
    if let Some(mm) = comp {
        s = apply(s, &shapes.body, &shapes.holes, mm);
    }
    let mut sup = Spans::empty(grid.width, grid.height);
    if !shapes.supports.is_empty() {
        sup = fill(&shapes.supports);
        if let Some(mm) = comp.filter(|_| opt.compensate_supports) {
            sup = apply(sup, &shapes.supports, &[], mm);
        }
    }
    (s, sup)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grid() -> PixelGrid {
        // 100 × 100 pixels of 0.1 mm.
        PixelGrid::centered(100, 100, 10.0, 10.0, false, false)
    }

    fn square(x0: f64, y0: f64, x1: f64, y1: f64) -> Vec<[f64; 2]> {
        vec![[x0, y0], [x1, y0], [x1, y1], [x0, y1]]
    }

    fn circle(c: [f64; 2], r: f64, n: usize) -> Vec<[f64; 2]> {
        (0..n)
            .map(|i| {
                let a = std::f64::consts::TAU * i as f64 / n as f64;
                [c[0] + r * a.cos(), c[1] + r * a.sin()]
            })
            .collect()
    }

    fn shapes(body: Vec<Vec<[f64; 2]>>) -> LayerShapes {
        LayerShapes {
            body,
            ..LayerShapes::default()
        }
    }

    /// Sum of pixel values / 255.
    fn grey_area(img: &LayerImage) -> f64 {
        img.runs()
            .iter()
            .map(|&(v, n)| f64::from(v) / 255.0 * n as f64)
            .sum()
    }

    #[test]
    fn interior_dims_or_hollows_inside_the_wall() {
        // 100 × 100 pixels of 0.1 mm; an 8 mm square, a support inside it.
        let g = PixelGrid::centered(100, 100, 10.0, 10.0, false, false);
        let s = LayerShapes {
            body: vec![square(-4.0, -4.0, 4.0, 4.0)],
            supports: vec![square(-0.5, -0.5, 0.5, 0.5)],
            ..LayerShapes::default()
        };
        let count = |img: &LayerImage, v: u8| -> u64 {
            img.runs().iter().filter(|r| r.0 == v).map(|r| r.1).sum()
        };
        let dim = LayerOptions {
            interior: Some(Interior {
                wall_mm: 1.0,
                skin_mm: 1.0,
                fill: InteriorFill::Dim(0.5),
            }),
            ..LayerOptions::default()
        };
        let img = render_layer(&s, &g, &dim);
        // 60 × 60 inside at half light, but the support stays full.
        assert_eq!(count(&img, 128), 60 * 60 - 100);
        assert_eq!(count(&img, 255), 80 * 80 - 60 * 60 + 100);
        // No room above: the layer is a skin, all full light.
        let top = LayerShapes {
            body_near: vec![Vec::new()],
            ..s.clone()
        };
        assert_eq!(count(&render_layer(&top, &g, &dim), 255), 80 * 80);
        // A model kept solid inside stays full light; beside it, another
        // model is still dimmed.
        let kept = LayerShapes {
            solid: vec![square(-4.0, -4.0, 4.0, 4.0)],
            ..s.clone()
        };
        assert_eq!(count(&render_layer(&kept, &g, &dim), 255), 80 * 80);
        let half = LayerShapes {
            solid: vec![square(-4.0, -4.0, 0.0, 4.0)],
            ..s.clone()
        };
        assert_eq!(count(&render_layer(&half, &g, &dim), 128), 30 * 60 - 50);
        let hollow = LayerOptions {
            interior: Some(Interior {
                wall_mm: 1.0,
                skin_mm: 1.0,
                fill: InteriorFill::Walls {
                    pattern: crate::WallPattern::Grid,
                    pitch_mm: 2.0,
                    line_mm: 0.4,
                },
            }),
            ..LayerOptions::default()
        };
        let img = render_layer(&s, &g, &hollow);
        let lit = count(&img, 255);
        assert!(lit > 80 * 80 - 60 * 60 && lit < 80 * 80 - 2000, "{lit}");
        assert_eq!(count(&img, 255) + count(&img, 0), 100 * 100);
    }

    #[test]
    fn default_options_match_the_plain_rasteriser() {
        let s = LayerShapes {
            body: vec![circle([0.3, -0.2], 3.0, 97)],
            holes: vec![square(-1.0, -1.0, 1.0, 1.0)],
            supports: vec![square(-0.2, -0.2, 0.2, 0.2)],
            ..LayerShapes::default()
        };
        let LayerImage::Binary(spans) = render_layer(&s, &grid(), &LayerOptions::default()) else {
            panic!("binary expected")
        };
        assert_eq!(spans, crate::rasterize_layer(&s, &grid()));
    }

    #[test]
    fn anti_aliasing_measures_area() {
        let s = shapes(vec![circle([0.03, 0.01], 3.0, 720)]);
        let exact = std::f64::consts::PI * 9.0 * 100.0; // px
        for levels in [2u8, 4, 8, 16] {
            let img = render_layer(
                &s,
                &grid(),
                &LayerOptions {
                    aa_levels: levels,
                    hd_aa: true,
                    ..LayerOptions::default()
                },
            );
            let a = grey_area(&img);
            assert!(
                (a - exact).abs() < 0.002 * exact,
                "levels {levels}: {a} vs {exact}"
            );
            // Only multiples of 255/levels occur.
            let allowed: Vec<u8> = (0..=levels)
                .map(|k| (f64::from(k) * 255.0 / f64::from(levels)).round() as u8)
                .collect();
            for &(v, _) in &img.runs() {
                assert!(allowed.contains(&v), "{v} at levels {levels}");
            }
        }
    }

    #[test]
    fn grey_offset_lifts_edges_only() {
        let s = shapes(vec![circle([0.0, 0.0], 2.0, 360)]);
        let img = render_layer(
            &s,
            &grid(),
            &LayerOptions {
                aa_levels: 8,
                grey_offset_pct: 20,
                ..LayerOptions::default()
            },
        );
        let vals: Vec<u8> = img.runs().iter().map(|r| r.0).filter(|&v| v != 0).collect();
        // Stair-step: only values above 0.1 survive, lifted to ≥ 0.28.
        assert!(vals.iter().all(|&v| v >= 72), "{vals:?}");
        assert!(vals.contains(&255));
    }

    #[test]
    fn compensation_grows_and_shrinks_by_the_offset() {
        let s = shapes(vec![square(-2.0, -2.0, 2.0, 2.0)]);
        let lit = |mm: f64, aa: u8| {
            let img = render_layer(
                &s,
                &grid(),
                &LayerOptions {
                    compensation_mm: mm,
                    aa_levels: aa,
                    hd_aa: true,
                    ..LayerOptions::default()
                },
            );
            (img.lit_pixels(), grey_area(&img))
        };
        // 4 mm square = 40 × 40 px; ±0.3 mm = 3 px each side.
        assert_eq!(lit(0.0, 0).0, 1600);
        assert_eq!(lit(-0.3, 0).0, 34 * 34);
        // Growing rounds the corners: 46² minus the corner arcs' outside part.
        let grown = 4.6f64 * 4.6 - (4.0 - std::f64::consts::PI) * 0.09;
        let (n, _) = lit(0.3, 0);
        assert!((n as f64 - grown * 100.0).abs() < 8.0, "{n}");
        let (_, a) = lit(0.3, 16);
        assert!((a - grown * 100.0).abs() < 1.0, "{a}");
        // Sub-pixel compensation shows up with anti-aliasing.
        let (_, a) = lit(-0.05, 16);
        assert!((a - 39.0 * 39.0).abs() < 1.0, "{a}");
    }

    #[test]
    fn grow_keeps_holes_open_where_they_cut_the_outline() {
        // A slot cut into the side of a square: growing must narrow the slot,
        // not bridge it along the square's original outline.
        let s = LayerShapes {
            body: vec![square(-2.0, -2.0, 2.0, 2.0)],
            holes: vec![square(-0.5, 1.0, 0.5, 3.0)],
            ..LayerShapes::default()
        };
        let img = render_layer(
            &s,
            &grid(),
            &LayerOptions {
                compensation_mm: 0.2,
                ..LayerOptions::default()
            },
        );
        let LayerImage::Binary(sp) = img else {
            panic!()
        };
        // Row through the slot near the old top edge (y = 1.95 mm): the slot,
        // narrowed by 0.2 mm per side, is still open in the middle.
        let row = (1.95f64 * 10.0 + 50.0) as u32;
        let open = sp.row(row).windows(2).any(|w| w[1][0] - w[0][1] == 6);
        assert!(open, "{:?}", sp.row(row));
    }

    #[test]
    fn grey_rim_when_shrinking() {
        let s = shapes(vec![square(-2.0, -2.0, 2.0, 2.0)]);
        let img = render_layer(
            &s,
            &grid(),
            &LayerOptions {
                compensation_mm: -0.2,
                rim_grey: 0.5,
                ..LayerOptions::default()
            },
        );
        assert!(matches!(img, LayerImage::Grey(_)));
        let mut counts = std::collections::BTreeMap::new();
        for (v, n) in img.runs() {
            *counts.entry(v).or_insert(0u64) += n;
        }
        assert_eq!(counts[&255], 36 * 36);
        assert_eq!(counts[&128], 1600 - 36 * 36);
    }

    #[test]
    fn blur_spreads_and_supports_stay_sharp() {
        let s = LayerShapes {
            body: vec![square(-2.0, -2.0, 0.0, 2.0)],
            supports: vec![square(1.0, -1.0, 2.0, 1.0)],
            ..LayerShapes::default()
        };
        let img = render_layer(
            &s,
            &grid(),
            &LayerOptions {
                blur_px: 3,
                ..LayerOptions::default()
            },
        );
        let LayerImage::Grey(rb) = &img else { panic!() };
        let mut dense = vec![0u8; 100 * 100];
        let mut pos = 0usize;
        for &(v, n) in &rb.runs {
            dense[pos..pos + n as usize].fill(v);
            pos += n as usize;
        }
        let row = &dense[50 * 100..51 * 100];
        // Body edge at column 50 is ramped; support (cols 60..70) is not.
        assert!(row[48] > 128 && row[48] < 255 && row[51] > 25 && row[51] < 128);
        assert_eq!(row[59], 0);
        assert_eq!(&row[60..70], &[255; 10]);
        assert_eq!(row[70], 0);
        // Mass is preserved by the blur (ignoring the dropped faint tail).
        let body: f64 = (0..100)
            .flat_map(|y| (0..55).map(move |x| (x, y)))
            .map(|(x, y)| f64::from(dense[y * 100 + x]))
            .sum::<f64>()
            / 255.0;
        assert!((body - 800.0).abs() < 20.0, "{body}");
    }

    /// Dilate blur keeps every pixel the body fills at full light and only
    /// spreads grey outward; the plain blur dims the inside of the edge.
    #[test]
    fn dilate_blur_only_spreads_outward() {
        let s = LayerShapes {
            body: vec![square(-2.0, -2.0, 0.0, 2.0)],
            ..LayerShapes::default()
        };
        let row = |dilate: bool| {
            let img = render_layer(
                &s,
                &grid(),
                &LayerOptions {
                    blur_px: 3,
                    dilate_blur: dilate,
                    ..LayerOptions::default()
                },
            );
            let LayerImage::Grey(rb) = &img else { panic!() };
            let mut dense = vec![0u8; 100 * 100];
            let mut pos = 0usize;
            for &(v, n) in &rb.runs {
                dense[pos..pos + n as usize].fill(v);
                pos += n as usize;
            }
            dense[50 * 100..51 * 100].to_vec()
        };
        let (plain, dilated) = (row(false), row(true));
        assert!(
            plain[49] < 255,
            "the plain blur dims the edge: {}",
            plain[49]
        );
        assert_eq!(&dilated[30..50], &[255; 20], "inside stays fully lit");
        assert_eq!(dilated[50..55], plain[50..55], "outside spreads the same");
        assert!(dilated[50] > 0);
    }
}
