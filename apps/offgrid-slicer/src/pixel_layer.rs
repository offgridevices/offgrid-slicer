//! Printed pixels in the 3-D view ("Pixel Perfect" clipping): the layer at
//! the cut is drawn at its height as the pixels the printer lights, instead
//! of only cutting the models there. On the Export screen, resting on a
//! layer, they come from the sliced file itself (always: no setting); with
//! the section view cut across Z, the one layer at the cut is sliced in the
//! background whenever the plate, its settings or the cut change.

use std::sync::Arc;

use eframe::egui;
use rs_core::{PrinterProfile, ResinProfile};
use rs_engine::SliceSettings;
use rs_mesh::{Mat4, Mesh};
use rs_raster::PixelGrid;

use crate::app::{App, Screen};
use crate::jobs::{Job, take_done};
use crate::slicing::SliceInput;
use crate::ui_kit::tokens::color;
use crate::viewport::DrawItem;

/// A pixel lit at least this much is drawn (anti-aliased edges at under
/// half strength barely cure).
const LIT: u8 = 128;
/// Drawn this far over the layer's top, so it shows on the cut face.
const LIFT_MM: f64 = 0.01;

/// The lit pixels of an encoded layer (`width` pixels a row) as rectangles
/// `[col0, row0, col1, row1)`: each row's lit spans, with spans that repeat
/// row after row merged into one.
pub fn lit_rects(encoded: &[u8], width: u32) -> Result<Vec<[u32; 4]>, String> {
    let runs = rs_formats::goo::rle::decode_runs(encoded).map_err(|e| e.to_string())?;
    let width = u64::from(width.max(1));
    let mut done = Vec::new();
    // Rectangles still growing: (col0, col1, row0), sorted by column.
    let mut open: Vec<(u32, u32, u32)> = Vec::new();
    let mut row_spans: Vec<(u32, u32)> = Vec::new();
    let mut row = 0u32;
    let mut close_row = |row: u32, spans: &mut Vec<(u32, u32)>, open: &mut Vec<(u32, u32, u32)>| {
        let mut next = Vec::with_capacity(spans.len());
        for &(c0, c1) in spans.iter() {
            match open.iter().position(|o| (o.0, o.1) == (c0, c1)) {
                Some(k) => next.push(open.swap_remove(k)),
                None => next.push((c0, c1, row)),
            }
        }
        done.extend(open.drain(..).map(|(c0, c1, r0)| [c0, r0, c1, row]));
        *open = next;
        spans.clear();
    };
    let mut at = 0u64;
    for run in runs {
        let lit = run.value >= LIT;
        let mut left = u64::from(run.length);
        while left > 0 {
            let r = (at / width) as u32;
            while row < r {
                close_row(row, &mut row_spans, &mut open);
                row += 1;
            }
            let col = at % width;
            let n = left.min(width - col);
            if lit {
                let (c0, c1) = (col as u32, (col + n) as u32);
                match row_spans.last_mut() {
                    Some(last) if last.1 == c0 => last.1 = c1,
                    _ => row_spans.push((c0, c1)),
                }
            }
            at += n;
            left -= n;
        }
    }
    let end = (at.div_ceil(width)) as u32;
    while row <= end {
        close_row(row, &mut row_spans, &mut open);
        row += 1;
    }
    Ok(done)
}

/// The rectangles as flat squares on the plate at height `z_mm`, facing up.
pub fn rect_mesh(rects: &[[u32; 4]], grid: &PixelGrid, z_mm: f64) -> Mesh {
    // Image coordinates back to plate millimetres.
    let m = &grid.m;
    let det = m[0] * m[4] - m[1] * m[3];
    let mm = |u: u32, v: u32| -> [f32; 3] {
        let (u, v) = (f64::from(u) - m[2], f64::from(v) - m[5]);
        let x = (m[4] * u - m[1] * v) / det;
        let y = (m[0] * v - m[3] * u) / det;
        [x as f32, y as f32, z_mm as f32]
    };
    let mut positions = Vec::with_capacity(rects.len() * 4);
    let mut triangles = Vec::with_capacity(rects.len() * 2);
    for &[c0, r0, c1, r1] in rects {
        let k = positions.len() as u32;
        positions.extend([mm(c0, r0), mm(c1, r0), mm(c1, r1), mm(c0, r1)]);
        // Counter-clockwise seen from above, however the grid is mirrored.
        if det > 0.0 {
            triangles.extend([[k, k + 1, k + 2], [k, k + 2, k + 3]]);
        } else {
            triangles.extend([[k, k + 2, k + 1], [k, k + 3, k + 2]]);
        }
    }
    Mesh::new(positions, triangles)
}

/// Everything the section's pixels depend on.
#[derive(Clone, PartialEq)]
struct Key {
    version: u64,
    z_mm: f64,
    printer: PrinterProfile,
    resin: ResinProfile,
    settings: SliceSettings,
}

/// The pixels sliced at a cut (none above the top layer), or why not.
type Sliced = Result<Option<Arc<Mesh>>, String>;

/// The section view's pixels: the last ones made, and the slicing of the
/// next.
#[derive(Default)]
pub struct SectionPixels {
    shown: Option<(Key, Option<Arc<Mesh>>)>,
    job: Option<Job<(Key, Sliced)>>,
}

impl SectionPixels {
    /// The pixels shown, if any, for the cut at `z_mm` (tests).
    #[cfg(test)]
    pub fn mesh_at(&self, z_mm: f64) -> Option<Arc<Mesh>> {
        match &self.shown {
            Some((k, m)) if k.z_mm == z_mm => m.clone(),
            _ => None,
        }
    }
}

/// The section view cuts across Z with its pixels on.
pub fn section_on(app: &App) -> bool {
    app.pixel_perfect && app.clip.on && app.clip.axis == 2 && app.screen != Screen::Preview
}

/// The Preview step rests on a layer below the top: that layer is drawn as
/// the pixels the printer lights (not while the layers play).
pub fn export_on(app: &App) -> bool {
    app.screen == Screen::Preview
        && app.playing.is_none()
        && crate::panels::current_slice(app).is_some_and(|s| app.layer + 1 < s.layers.len())
}

/// Keep the section's pixels up to date (each frame): take finished ones
/// and slice the cut again when anything it depends on changed. While the
/// next are sliced, the last stay shown.
pub fn poll(app: &mut App, ctx: &egui::Context) {
    if let Some((key, out)) = take_done(&mut app.section_pixels.job) {
        match out {
            Ok(mesh) => app.section_pixels.shown = Some((key, mesh)),
            Err(e) => {
                app.section_pixels.shown = Some((key, None));
                app.message = Some((e, true));
            }
        }
    }
    if !section_on(app) {
        return;
    }
    let want = Key {
        version: app.version,
        z_mm: app.clip.at_mm,
        printer: app.printer.clone(),
        resin: app.resin.clone(),
        settings: app.settings.slice_settings(),
    };
    let fresh = matches!(&app.section_pixels.shown, Some((k, _)) if *k == want);
    if !fresh && app.section_pixels.job.is_none() {
        let supports = crate::panels::support_meshes(app);
        let input = SliceInput::from_scene(
            app.version,
            &app.scene,
            &supports,
            &app.printer,
            &app.resin,
            want.settings,
        );
        app.section_pixels.job = Some(Job::spawn("Slicing the cut", ctx, move |_| {
            let out = rs_engine::slice_layer_at(
                &input.printer,
                &input.resin,
                &input.objects,
                &input.settings,
                want.z_mm,
            )
            .map_err(|e| e.to_string())
            .and_then(|layer| {
                let Some(l) = layer else { return Ok(None) };
                let grid = rs_engine::printer_grid(&input.printer, &input.settings);
                let rects = lit_rects(&l.image, grid.width)?;
                Ok(Some(Arc::new(rect_mesh(
                    &rects,
                    &grid,
                    l.planned.top_z_mm + LIFT_MM,
                ))))
            });
            (want, out)
        }));
    }
}

/// The printed pixels of the layer at the cut, when they are shown.
pub fn item(app: &mut App) -> Option<DrawItem> {
    let mesh = if section_on(app) {
        app.section_pixels.shown.as_ref()?.1.clone()?
    } else if export_on(app) {
        let ctx = app.ctx.clone();
        let s = app.sliced.as_mut()?;
        let i = app.layer.min(s.layers.len().checked_sub(1)?);
        if let Some(done) = take_done(&mut s.pixel_job) {
            s.pixel_mesh = done;
        }
        // The layer's pixels are decoded and laid out away from the
        // window, so dragging through the layers stays smooth; the last
        // ones made stay shown meanwhile.
        let current = s.pixel_mesh.as_ref().is_some_and(|(k, _)| *k == i);
        if !current && s.pixel_job.is_none() {
            let (goo, at) = (s.goo.clone(), s.layer_at.get(i)?.clone());
            let (grid, z) = (s.grid, s.layers[i].top_z_mm + LIFT_MM);
            s.pixel_job = Some(Job::spawn("Drawing the layer", &ctx, move |_| {
                // A layer that cannot be read shows no pixels, and is not
                // tried again every frame.
                let rects = goo
                    .get(at)
                    .and_then(|d| lit_rects(d, grid.width).ok())
                    .unwrap_or_default();
                Some((i, Arc::new(rect_mesh(&rects, &grid, z))))
            }));
        }
        s.pixel_mesh.as_ref()?.1.clone()
    } else {
        return None;
    };
    Some(DrawItem {
        mesh,
        transform: Mat4::IDENTITY,
        color: color::LAYER_PIXELS,
        unlit: true,
        ignore_clip: true,
        lines: false,
        tint_overhangs: false,
        casts_shadow: false,
        marks_outside: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use rs_formats::goo::rle;

    fn encode(px: &[u8]) -> Vec<u8> {
        rle::encode(px, rle::EncodeOptions::default()).data
    }

    #[test]
    fn lit_pixels_become_merged_rectangles() {
        // 6 × 4: a 2 × 3 block at columns 1..3, rows 0..3, a lone pixel at
        // (5, 1) and a dim one at (4, 3).
        let mut px = vec![0u8; 24];
        for r in 0..3 {
            px[r * 6 + 1] = 255;
            px[r * 6 + 2] = 200;
        }
        px[6 + 5] = 255;
        px[3 * 6 + 4] = 60;
        let mut rects = lit_rects(&encode(&px), 6).unwrap();
        rects.sort();
        assert_eq!(rects, vec![[1, 0, 3, 3], [5, 1, 6, 2]]);
        // A run across the row end is split at it.
        let px = vec![255u8; 12];
        assert_eq!(lit_rects(&encode(&px), 6).unwrap(), vec![[0, 0, 6, 2]]);
    }

    #[test]
    fn rectangles_land_where_the_pixels_print() {
        // 10 pixels over 5 mm each way: a pixel is 0.5 mm, the plate
        // centre at pixel (5, 5).
        let grid = PixelGrid::centered(10, 10, 5.0, 5.0, false, false);
        let m = rect_mesh(&[[5, 5, 7, 6]], &grid, 2.0);
        let (lo, hi) = (m.bounds().min, m.bounds().max);
        assert_eq!([lo.x, lo.y, hi.x, hi.y], [0.0, 0.0, 1.0, 0.5]);
        assert_eq!((lo.z, hi.z), (2.0, 2.0));
        // Facing up: the first triangle turns counter-clockwise from above.
        let up = |m: &Mesh| {
            let [a, b, c] = m.triangles[0].map(|k| m.positions[k as usize]);
            (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
        };
        assert!(up(&m) > 0.0);
        let mirrored = PixelGrid::centered(10, 10, 5.0, 5.0, true, false);
        let m = rect_mesh(&[[5, 5, 7, 6]], &mirrored, 2.0);
        assert!(up(&m) > 0.0);
        assert_eq!(m.bounds().min.x, -1.0);
    }
}
