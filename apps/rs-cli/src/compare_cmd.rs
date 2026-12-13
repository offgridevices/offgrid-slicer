//! `rs compare`: how two print files differ, setting by setting and pixel by pixel.

use std::path::{Path, PathBuf};

use rayon::prelude::*;
use rs_formats::goo::rle;
use rs_formats::goo::v3::GooV3File;

use crate::islands_cmd::{Rows, rows};

pub const USAGE: &str = "
  rs compare  OURS.goo REF.goo [N] [--pictures DIR [--layers A,B,...]]
                                          Settings that differ, each layer's own settings, and the
                                          pixel-by-pixel difference per layer (lit = value >= 128)
                                          with how far apart the two are; lists the N worst layers
                                          (default 10). --pictures saves layers side by side
                                          (reference | ours | difference) as PNG";

#[derive(Default, Clone, Copy)]
struct LayerDiff {
    both: u64,
    only_ours: u64,
    only_ref: u64,
    /// How far the furthest pixel lit in one file only lies from anything
    /// lit in the other (pixels, at most the cap); `None` with no difference.
    offset_px: Option<f64>,
}

fn load(path: &Path) -> Result<GooV3File, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    GooV3File::parse(&bytes).map_err(|e| format!("{}: {e}", path.display()))
}

/// Options of `rs compare`.
#[derive(Debug, Clone, PartialEq)]
pub struct CompareArgs {
    /// How many of the worst layers to list.
    pub worst: usize,
    /// Folder for side-by-side pictures of layers (reference | ours |
    /// difference), if wanted.
    pub pictures: Option<PathBuf>,
    /// The layers pictured; empty: the worst ones and three spread out.
    pub layers: Vec<usize>,
}

impl Default for CompareArgs {
    fn default() -> Self {
        Self {
            worst: 10,
            pictures: None,
            layers: Vec::new(),
        }
    }
}

/// `[N] [--pictures DIR] [--layers A,B,...]`.
pub fn parse_args(rest: &[&str]) -> Result<CompareArgs, String> {
    let mut args = CompareArgs::default();
    let mut it = rest.iter();
    while let Some(&a) = it.next() {
        match a {
            "--pictures" => {
                args.pictures = Some(PathBuf::from(it.next().ok_or("--pictures needs a folder")?))
            }
            "--layers" => {
                let list = it.next().ok_or("--layers needs a list")?;
                args.layers = list
                    .split(',')
                    .map(|n| n.trim().parse().map_err(|_| format!("--layers: {n}?")))
                    .collect::<Result<_, _>>()?;
            }
            n => args.worst = n.parse().map_err(|_| format!("compare: {n}?"))?,
        }
    }
    Ok(args)
}

/// Offsets are measured up to this far (pixels); a pixel further than this
/// from anything lit in the other file counts as at least this far.
const OFFSET_CAP_PX: u32 = 64;
/// Offsets are measured tile by tile, each with the cap around it.
const TILE_PX: u32 = 256;

/// `a` less `b`: spans of a row, sorted and apart.
fn subtract(a: &[(u32, u32)], b: &[(u32, u32)]) -> Vec<(u32, u32)> {
    let mut out = Vec::new();
    let mut j = 0;
    for &(s0, e) in a {
        let mut s = s0;
        while j < b.len() && b[j].1 <= s {
            j += 1;
        }
        let mut k = j;
        while k < b.len() && b[k].0 < e {
            if b[k].0 > s {
                out.push((s, b[k].0));
            }
            s = s.max(b[k].1);
            if s >= e {
                break;
            }
            k += 1;
        }
        if s < e {
            out.push((s, e));
        }
    }
    out
}

fn span_px(spans: &[(u32, u32)]) -> u64 {
    spans.iter().map(|&(a, b)| u64::from(b - a)).sum()
}

/// Lit pixels of `rows` in the window `x0..x1`, `y0..y1`, row by row.
fn raster(rows: &Rows, x0: u32, y0: u32, x1: u32, y1: u32) -> Vec<bool> {
    let w = (x1 - x0) as usize;
    let mut px = vec![false; w * (y1 - y0) as usize];
    for y in y0..y1 {
        let Some(row) = rows.get(y as usize) else {
            continue;
        };
        let line = &mut px[(y - y0) as usize * w..][..w];
        for &(a, b) in row {
            let (a, b) = (a.max(x0), b.min(x1));
            if a < b {
                line[(a - x0) as usize..(b - x0) as usize].fill(true);
            }
        }
    }
    px
}

/// Chamfer (3-4) distance of every pixel to the nearest set one, in thirds
/// of a pixel, saturating.
fn chamfer(set: &[bool], w: usize, h: usize) -> Vec<u16> {
    let mut d: Vec<u16> = set.iter().map(|&s| if s { 0 } else { u16::MAX }).collect();
    let at = |d: &[u16], i: usize, add: u16| d[i].saturating_add(add);
    for y in 0..h {
        for x in 0..w {
            let i = y * w + x;
            let mut v = d[i];
            if x > 0 {
                v = v.min(at(&d, i - 1, 3));
            }
            if y > 0 {
                v = v.min(at(&d, i - w, 3));
                if x > 0 {
                    v = v.min(at(&d, i - w - 1, 4));
                }
                if x + 1 < w {
                    v = v.min(at(&d, i - w + 1, 4));
                }
            }
            d[i] = v;
        }
    }
    for y in (0..h).rev() {
        for x in (0..w).rev() {
            let i = y * w + x;
            let mut v = d[i];
            if x + 1 < w {
                v = v.min(at(&d, i + 1, 3));
            }
            if y + 1 < h {
                v = v.min(at(&d, i + w, 3));
                if x + 1 < w {
                    v = v.min(at(&d, i + w + 1, 4));
                }
                if x > 0 {
                    v = v.min(at(&d, i + w - 1, 4));
                }
            }
            d[i] = v;
        }
    }
    d
}

/// One layer of both files: pixels lit in both or one, and how far the
/// furthest pixel lit in only one lies from anything lit in the other
/// (pixels; `None` with no difference, the cap when that far or more).
fn layer_diff(a: &Rows, b: &Rows, width: u32, height: u32) -> LayerDiff {
    let mut d = LayerDiff::default();
    let mut tiles = std::collections::BTreeSet::new();
    for y in 0..height as usize {
        let (ra, rb) = (
            a.get(y).map(Vec::as_slice).unwrap_or(&[]),
            b.get(y).map(Vec::as_slice).unwrap_or(&[]),
        );
        if ra.is_empty() && rb.is_empty() {
            continue;
        }
        let (oa, ob) = (subtract(ra, rb), subtract(rb, ra));
        d.only_ours += span_px(&oa);
        d.only_ref += span_px(&ob);
        d.both += span_px(ra) - span_px(&oa);
        for &(x0, x1) in oa.iter().chain(&ob) {
            for t in x0 / TILE_PX..=(x1 - 1) / TILE_PX {
                tiles.insert((y as u32 / TILE_PX, t));
            }
        }
    }
    let mut far = 0u32;
    for (ty, tx) in tiles {
        let (x0, y0) = (tx * TILE_PX, ty * TILE_PX);
        let (x1, y1) = ((x0 + TILE_PX).min(width), (y0 + TILE_PX).min(height));
        let wx0 = x0.saturating_sub(OFFSET_CAP_PX);
        let wy0 = y0.saturating_sub(OFFSET_CAP_PX);
        let wx1 = (x1 + OFFSET_CAP_PX).min(width);
        let wy1 = (y1 + OFFSET_CAP_PX).min(height);
        let (w, h) = ((wx1 - wx0) as usize, (wy1 - wy0) as usize);
        let (pa, pb) = (raster(a, wx0, wy0, wx1, wy1), raster(b, wx0, wy0, wx1, wy1));
        let (da, db) = (chamfer(&pa, w, h), chamfer(&pb, w, h));
        for y in y0..y1 {
            for x in x0..x1 {
                let i = (y - wy0) as usize * w + (x - wx0) as usize;
                let v = match (pa[i], pb[i]) {
                    (true, false) => db[i],
                    (false, true) => da[i],
                    _ => continue,
                };
                far = far.max(u32::from(v));
            }
        }
    }
    if d.only_ours + d.only_ref > 0 {
        d.offset_px = Some((far as f64 / 3.0).min(f64::from(OFFSET_CAP_PX)));
    }
    d
}

fn layer_rows(f: &GooV3File, k: usize, which: &str) -> Result<Rows, String> {
    let (w, h) = (
        u32::from(f.params.resolution_x),
        u32::from(f.params.resolution_y),
    );
    match f.layers.get(k) {
        None => Ok(Vec::new()),
        Some(l) => rle::decode_runs(&l.data)
            .map(|r| rows(&r, w, h))
            .map_err(|e| format!("{which} layer {k}: {e:?}")),
    }
}

/// `field: value` lines of a value's pretty Debug form, top level only.
fn fields(v: &impl std::fmt::Debug) -> Vec<(String, String)> {
    format!("{v:#?}")
        .lines()
        .filter(|l| l.starts_with("    ") && !l.starts_with("     "))
        .filter_map(|l| {
            let (k, v) = l.trim().split_once(": ")?;
            Some((k.to_string(), v.trim_end_matches(',').to_string()))
        })
        .collect()
}

/// The fields of `a` and `b` whose values differ.
fn differing(a: &impl std::fmt::Debug, b: &impl std::fmt::Debug) -> Vec<(String, String, String)> {
    let fb = fields(b);
    fields(a)
        .into_iter()
        .filter_map(|(k, va)| {
            let vb = fb.iter().find(|(kb, _)| *kb == k).map(|(_, v)| v.clone())?;
            (va != vb).then_some((k, va, vb))
        })
        .collect()
}

pub fn compare(ours: &Path, reference: &Path, args: &CompareArgs) -> Result<(), String> {
    let (a, b) = (load(ours)?, load(reference)?);
    println!(
        "files           ours {} {}, reference {} {}",
        a.header.software_name.text(),
        a.header.software_version.text(),
        b.header.software_name.text(),
        b.header.software_version.text()
    );
    // Settings: every header and print-setting field that differs (the
    // writer's name, version and time are expected to).
    let skip = [
        "software_name",
        "software_version",
        "file_time",
        "layer_content_offset",
    ];
    let mut settings = differing(&a.header, &b.header);
    settings.extend(differing(&a.params, &b.params));
    settings.retain(|(k, _, _)| !skip.contains(&k.as_str()));
    if settings.is_empty() {
        println!("settings        all the same");
    } else {
        println!("settings        differ: (field: ours / reference)");
        for (k, va, vb) in &settings {
            println!("  {k}: {va} / {vb}");
        }
    }
    // Each layer's own settings (exposure, waits, moves, Z).
    let common = a.layers.len().min(b.layers.len());
    let mut def_fields: Vec<(String, usize, usize)> = Vec::new();
    for k in 0..common {
        for (f, _, _) in differing(&a.layers[k].def, &b.layers[k].def) {
            match def_fields.iter_mut().find(|(n, _, _)| *n == f) {
                Some(e) => e.1 += 1,
                None => def_fields.push((f, 1, k)),
            }
        }
    }
    if def_fields.is_empty() {
        println!("layer settings  the same in all {common} layers both have");
    } else {
        println!("layer settings  differ: (field: layers, first)");
        for (f, n, first) in &def_fields {
            let fa = fields(&a.layers[*first].def);
            let fb = fields(&b.layers[*first].def);
            let val = |v: &[(String, String)]| {
                v.iter()
                    .find(|(k, _)| k == f)
                    .map(|(_, v)| v.clone())
                    .unwrap_or_default()
            };
            println!(
                "  {f}: {n} layers, first {first} ({} / {})",
                val(&fa),
                val(&fb)
            );
        }
    }

    let (w, h) = (
        u32::from(a.params.resolution_x),
        u32::from(a.params.resolution_y),
    );
    if (w, h)
        != (
            u32::from(b.params.resolution_x),
            u32::from(b.params.resolution_y),
        )
    {
        return Err("the files' resolutions differ: layers not compared".into());
    }
    let pixel_mm = f64::from(a.params.platform_x_mm) / f64::from(w);
    let pixel_mm2 = pixel_mm * f64::from(a.params.platform_y_mm) / f64::from(h);
    let n = a.layers.len().max(b.layers.len());
    let diffs: Vec<Result<LayerDiff, String>> = (0..n)
        .into_par_iter()
        .map(|k| {
            Ok(layer_diff(
                &layer_rows(&a, k, "ours")?,
                &layer_rows(&b, k, "reference")?,
                w,
                h,
            ))
        })
        .collect();
    let diffs: Vec<LayerDiff> = diffs.into_iter().collect::<Result<_, _>>()?;
    let total = diffs.iter().fold(LayerDiff::default(), |t, d| LayerDiff {
        both: t.both + d.both,
        only_ours: t.only_ours + d.only_ours,
        only_ref: t.only_ref + d.only_ref,
        offset_px: None,
    });
    let identical = diffs
        .iter()
        .filter(|d| d.only_ours == 0 && d.only_ref == 0)
        .count();
    println!(
        "layers          ours {}, reference {}",
        a.layers.len(),
        b.layers.len()
    );
    println!("identical       {identical} of {n} layers");
    println!(
        "pixels          both {}, only ours {} ({:.3} mm²), only reference {} ({:.3} mm²)",
        total.both,
        total.only_ours,
        total.only_ours as f64 * pixel_mm2,
        total.only_ref,
        total.only_ref as f64 * pixel_mm2
    );
    let union = total.both + total.only_ours + total.only_ref;
    if union > 0 {
        println!("overlap (IoU)   {:.6}", total.both as f64 / union as f64);
    }
    let offset = |d: &LayerDiff| d.offset_px.unwrap_or(0.0);
    let far_k = (0..n).max_by(|&i, &j| offset(&diffs[i]).total_cmp(&offset(&diffs[j])));
    if let Some(k) = far_k.filter(|&k| diffs[k].offset_px.is_some()) {
        let px = offset(&diffs[k]);
        println!(
            "biggest offset  {px:.1} px ({:.3} mm{}) in layer {k}",
            px * pixel_mm,
            if px >= f64::from(OFFSET_CAP_PX) {
                " or more"
            } else {
                ""
            }
        );
        for lim in [1.5, 3.0, 10.0] {
            let c = diffs.iter().filter(|d| offset(d) > lim).count();
            println!("  layers with an offset over {lim} px: {c}");
        }
    }
    let mut order: Vec<usize> = (0..n).collect();
    order.sort_by_key(|&k| std::cmp::Reverse(diffs[k].only_ours + diffs[k].only_ref));
    println!("worst layers    (layer: both / only ours / only reference, offset px)");
    for &k in order.iter().take(args.worst) {
        let d = diffs[k];
        if d.only_ours + d.only_ref == 0 {
            break;
        }
        println!(
            "  {k:5}: {} / {} / {}, {:.1}",
            d.both,
            d.only_ours,
            d.only_ref,
            offset(&d)
        );
    }
    let mut far: Vec<usize> = (0..n).filter(|&k| diffs[k].offset_px.is_some()).collect();
    far.sort_by(|&i, &j| offset(&diffs[j]).total_cmp(&offset(&diffs[i])));
    println!("furthest layers (layer: offset px, only ours / only reference)");
    for &k in far.iter().take(args.worst) {
        let d = diffs[k];
        println!(
            "  {k:5}: {:.1}, {} / {}",
            offset(&d),
            d.only_ours,
            d.only_ref
        );
    }

    if let Some(dir) = &args.pictures {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let mut pick = args.layers.clone();
        if pick.is_empty() {
            pick.extend(far.iter().take(2));
            pick.extend(
                order
                    .iter()
                    .take(2)
                    .filter(|&&k| diffs[k].only_ours + diffs[k].only_ref > 0),
            );
            pick.extend([n / 4, n / 2, 3 * n / 4]);
        }
        pick.sort_unstable();
        pick.dedup();
        for k in pick.into_iter().filter(|&k| k < n) {
            let path = dir.join(format!("layer-{k:05}.png"));
            picture(
                &layer_rows(&b, k, "reference")?,
                &layer_rows(&a, k, "ours")?,
                w,
                h,
                &path,
            )?;
            println!("picture         {} (layer {k})", path.display());
        }
    }
    Ok(())
}

/// A picture of one layer: REF's, ours and their difference side by
/// side, cropped to what is lit. Lit is white; in the difference, lit in
/// both is grey, only in ours orange, only in REF blue.
fn picture(reference: &Rows, ours: &Rows, w: u32, h: u32, path: &Path) -> Result<(), String> {
    let lit_box = |r: &Rows| {
        let mut bb: Option<(u32, u32, u32, u32)> = None;
        for (y, row) in r.iter().enumerate() {
            if let (Some(f), Some(l)) = (row.first(), row.last()) {
                let y = y as u32;
                bb = Some(match bb {
                    None => (f.0, y, l.1, y + 1),
                    Some((x0, y0, x1, y1)) => (x0.min(f.0), y0.min(y), x1.max(l.1), y1.max(y + 1)),
                });
            }
        }
        bb
    };
    let bb = match (lit_box(reference), lit_box(ours)) {
        (Some(a), Some(b)) => (a.0.min(b.0), a.1.min(b.1), a.2.max(b.2), a.3.max(b.3)),
        (Some(a), None) | (None, Some(a)) => a,
        (None, None) => (0, 0, w.min(64), h.min(64)),
    };
    let m = 16;
    let (x0, y0) = (bb.0.saturating_sub(m), bb.1.saturating_sub(m));
    let (x1, y1) = ((bb.2 + m).min(w), (bb.3 + m).min(h));
    let (cw, ch) = (x1 - x0, y1 - y0);
    let s = cw.max(ch).div_ceil(600).max(1);
    let (pw, ph) = (cw.div_ceil(s) as usize, ch.div_ceil(s) as usize);
    let (pr, po) = (
        raster(reference, x0, y0, x1, y1),
        raster(ours, x0, y0, x1, y1),
    );
    let gap = 8usize;
    let total_w = pw * 3 + gap * 2;
    let mut img = vec![60u8; total_w * ph * 3];
    for py in 0..ph {
        for px in 0..pw {
            let (mut r_any, mut o_any, mut only_o, mut only_r) = (false, false, false, false);
            for y in (py * s as usize)..((py + 1) * s as usize).min(ch as usize) {
                for x in (px * s as usize)..((px + 1) * s as usize).min(cw as usize) {
                    let i = y * cw as usize + x;
                    r_any |= pr[i];
                    o_any |= po[i];
                    only_o |= po[i] && !pr[i];
                    only_r |= pr[i] && !po[i];
                }
            }
            let lit = |on: bool| if on { [235, 235, 235] } else { [18, 18, 18] };
            let diff = if only_o {
                [255, 140, 0]
            } else if only_r {
                [0, 160, 255]
            } else if r_any || o_any {
                [110, 110, 110]
            } else {
                [18, 18, 18]
            };
            for (panel, c) in [lit(r_any), lit(o_any), diff].into_iter().enumerate() {
                let x = panel * (pw + gap) + px;
                let i = (py * total_w + x) * 3;
                img[i..i + 3].copy_from_slice(&c);
            }
        }
    }
    let png = rs_formats::png::encode_rgb(total_w as u32, ph as u32, &img, 6);
    std::fs::write(path, png).map_err(|e| format!("{}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subtract_leaves_only_the_spans_of_a_outside_b() {
        assert_eq!(
            subtract(&[(0, 10)], &[(2, 4), (6, 7)]),
            vec![(0, 2), (4, 6), (7, 10)]
        );
        assert_eq!(
            subtract(&[(0, 5), (8, 12)], &[(3, 9)]),
            vec![(0, 3), (9, 12)]
        );
        assert_eq!(subtract(&[(2, 4)], &[(0, 10)]), vec![]);
        assert_eq!(subtract(&[(2, 4)], &[]), vec![(2, 4)]);
    }

    /// A square of `size` at (`x`, `y`) on a 300×300 layer.
    fn square(x: u32, y: u32, size: u32) -> Rows {
        let mut r: Rows = vec![Vec::new(); 300];
        for row in &mut r[y as usize..(y + size) as usize] {
            row.push((x, x + size));
        }
        r
    }

    #[test]
    fn layer_diff_counts_pixels_and_how_far_apart_they_are() {
        let same = layer_diff(&square(10, 10, 20), &square(10, 10, 20), 300, 300);
        assert_eq!((same.both, same.only_ours, same.only_ref), (400, 0, 0));
        assert_eq!(same.offset_px, None);

        // Moved 5 px right: 100 pixels each side, the furthest 5 px away.
        let moved = layer_diff(&square(15, 10, 20), &square(10, 10, 20), 300, 300);
        assert_eq!(
            (moved.both, moved.only_ours, moved.only_ref),
            (300, 100, 100)
        );
        assert_eq!(moved.offset_px, Some(5.0));

        // Far apart, across tiles: capped.
        let far = layer_diff(&square(250, 250, 10), &square(10, 10, 10), 300, 300);
        assert_eq!(far.offset_px, Some(f64::from(OFFSET_CAP_PX)));
    }

    #[test]
    fn args_read_count_pictures_and_layers() {
        let a = parse_args(&["5", "--pictures", "out", "--layers", "1, 7"]).unwrap();
        assert_eq!(a.worst, 5);
        assert_eq!(a.pictures, Some(PathBuf::from("out")));
        assert_eq!(a.layers, vec![1, 7]);
        assert_eq!(parse_args(&[]).unwrap(), CompareArgs::default());
        assert!(parse_args(&["--layers"]).is_err());
    }
}
