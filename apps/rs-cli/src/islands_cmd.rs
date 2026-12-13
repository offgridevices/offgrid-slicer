//! `rs islands FILE.goo [N]`: find what a printer file starts in mid-air.
//!
//! Works on the layer images alone, so files from any slicer are checked the
//! same way: a patch of lit pixels (value >= 128, pixels touching at edges or
//! corners) with no lit pixel under it in the layer below starts in mid-air.
//! The first layer stands on the plate.

use std::path::Path;

use rayon::prelude::*;
use rs_formats::goo::rle::Run;
use rs_formats::goo::v3::GooV3File;

pub const USAGE: &str = "
  rs islands  FILE.goo [N]                Find patches that start in mid-air (nothing lit under
                                          them in the layer below); lists the N largest
                                          (default 10)";

/// Patches smaller than this are anti-aliasing specks, not parts.
const SPECK_MM2: f64 = 0.01;

/// Lit spans `[start, end)` of each row of a layer.
pub(crate) type Rows = Vec<Vec<(u32, u32)>>;

pub(crate) fn rows(runs: &[Run], width: u32, height: u32) -> Rows {
    let mut rows: Rows = vec![Vec::new(); height as usize];
    let mut p: u64 = 0;
    for r in runs {
        let end = p + u64::from(r.length);
        if r.value >= 128 {
            let mut at = p;
            while at < end {
                let y = (at / u64::from(width)) as usize;
                let x = (at % u64::from(width)) as u32;
                let row_end = (y as u64 + 1) * u64::from(width);
                let stop = end.min(row_end);
                if let Some(row) = rows.get_mut(y) {
                    let x_end = x + (stop - at) as u32;
                    // Runs of different grey levels next to each other join.
                    match row.last_mut() {
                        Some(last) if last.1 == x => last.1 = x_end,
                        _ => row.push((x, x_end)),
                    }
                }
                at = stop;
            }
        }
        p = end;
    }
    rows
}

/// Whether any span of `a` shares a pixel with any span of `b` (both sorted).
fn overlaps(a: &[(u32, u32)], b: &[(u32, u32)]) -> bool {
    let (mut i, mut j) = (0, 0);
    while i < a.len() && j < b.len() {
        if a[i].0 < b[j].1 && b[j].0 < a[i].1 {
            return true;
        }
        if a[i].1 <= b[j].1 { i += 1 } else { j += 1 }
    }
    false
}

fn find(parent: &mut [usize], mut x: usize) -> usize {
    while parent[x] != x {
        parent[x] = parent[parent[x]];
        x = parent[x];
    }
    x
}

/// One patch in mid-air: its size in pixels and its pixel bounds.
#[derive(Debug, Clone, Copy)]
struct Patch {
    pixels: u64,
    min: (u32, u32),
    max: (u32, u32),
}

/// Patches of `layer` with nothing lit under them in `below`.
fn mid_air(layer: &Rows, below: &Rows) -> Vec<Patch> {
    // Every span gets an index; spans touching in the row above join.
    let mut first = Vec::with_capacity(layer.len() + 1);
    let mut n = 0;
    for row in layer {
        first.push(n);
        n += row.len();
    }
    first.push(n);
    let mut parent: Vec<usize> = (0..n).collect();
    for y in 1..layer.len() {
        let (up, row) = (&layer[y - 1], &layer[y]);
        let (mut i, mut j) = (0, 0);
        while i < up.len() && j < row.len() {
            // Corners touch: widen by one pixel each way.
            if up[i].0 <= row[j].1 && row[j].0 <= up[i].1 {
                let (a, b) = (
                    find(&mut parent, first[y - 1] + i),
                    find(&mut parent, first[y] + j),
                );
                parent[a] = b;
            }
            if up[i].1 <= row[j].1 { i += 1 } else { j += 1 }
        }
    }
    let mut held = vec![false; n];
    let mut patch: Vec<Option<Patch>> = vec![None; n];
    for (y, row) in layer.iter().enumerate() {
        let under = below.get(y).map(Vec::as_slice).unwrap_or(&[]);
        for (k, &(x0, x1)) in row.iter().enumerate() {
            let root = find(&mut parent, first[y] + k);
            if !held[root] && overlaps(&[(x0, x1)], under) {
                held[root] = true;
            }
            let p = patch[root].get_or_insert(Patch {
                pixels: 0,
                min: (x0, y as u32),
                max: (x1 - 1, y as u32),
            });
            p.pixels += u64::from(x1 - x0);
            p.min = (p.min.0.min(x0), p.min.1.min(y as u32));
            p.max = (p.max.0.max(x1 - 1), p.max.1.max(y as u32));
        }
    }
    (0..n)
        .filter(|&r| !held[r])
        .filter_map(|r| patch[r])
        .collect()
}

pub fn run(path: &Path, list: usize) -> Result<(), String> {
    let bytes = std::fs::read(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    let file = GooV3File::parse(&bytes).map_err(|e| format!("{}: {e}", path.display()))?;
    let p = &file.params;
    let (w, h) = (u32::from(p.resolution_x), u32::from(p.resolution_y));
    let px = (
        f64::from(p.platform_x_mm) / f64::from(w),
        f64::from(p.platform_y_mm) / f64::from(h),
    );
    let layer = |k: usize| -> Result<Rows, String> {
        let runs = file.layer_runs(k).map_err(|e| format!("layer {k}: {e}"))?;
        Ok(rows(&runs, w, h))
    };
    let t = std::time::Instant::now();
    let found: Vec<Vec<(usize, Patch)>> = (1..file.layers.len())
        .into_par_iter()
        .map(|k| {
            let (below, here) = (layer(k - 1)?, layer(k)?);
            Ok(mid_air(&here, &below)
                .into_iter()
                .map(|patch| (k, patch))
                .collect())
        })
        .collect::<Result<_, String>>()?;
    let mut all: Vec<(usize, Patch)> = found.into_iter().flatten().collect();
    let area = |p: &Patch| p.pixels as f64 * px.0 * px.1;
    let specks = all.iter().filter(|(_, p)| area(p) < SPECK_MM2).count();
    all.retain(|(_, p)| area(p) >= SPECK_MM2);
    all.sort_by(|a, b| area(&b.1).total_cmp(&area(&a.1)));
    let total = all.iter().fold(0.0, |t, (_, p)| t + area(p));
    println!("file            {}", path.display());
    println!(
        "layers          {} at {} mm",
        file.layers.len(),
        p.layer_thickness_mm
    );
    println!(
        "in mid-air      {} patch(es), {total:.2} mm² in all ({specks} speck(s) under {SPECK_MM2} mm² left out)",
        all.len()
    );
    // Plate centre = (0, 0), as the slicer places models.
    let mm = |x: u32, y: u32| {
        (
            (f64::from(x) + 0.5) * px.0 - f64::from(p.platform_x_mm) / 2.0,
            (f64::from(y) + 0.5) * px.1 - f64::from(p.platform_y_mm) / 2.0,
        )
    };
    for (k, patch) in all.iter().take(list) {
        let (x0, y0) = mm(patch.min.0, patch.min.1);
        let (x1, y1) = mm(patch.max.0, patch.max.1);
        println!(
            "  layer {k:5} (z {:.2} mm): {:.3} mm² at x {:.1}..{:.1}, y {:.1}..{:.1} (image rows)",
            (*k as f64 + 1.0) * f64::from(p.layer_thickness_mm),
            area(patch),
            x0,
            x1,
            y0,
            y1
        );
    }
    println!("checked in      {:.0} ms", t.elapsed().as_secs_f64() * 1e3);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layer(rows: &[&[(u32, u32)]]) -> Rows {
        rows.iter().map(|r| r.to_vec()).collect()
    }

    #[test]
    fn runs_split_into_rows_and_grey_runs_join() {
        let runs = [
            Run {
                value: 0,
                length: 3,
            },
            Run {
                value: 200,
                length: 4,
            },
            Run {
                value: 255,
                length: 2,
            },
            Run {
                value: 0,
                length: 1,
            },
        ];
        // Width 5: lit pixels 3..9 → row 0 [3,5), row 1 [0,4).
        assert_eq!(rows(&runs, 5, 2), vec![vec![(3, 5)], vec![(0, 4)]]);
    }

    #[test]
    fn a_patch_with_anything_under_it_is_held() {
        let below = layer(&[&[(0, 2)], &[], &[]]);
        // One patch touching only at a corner, and one apart from it.
        let here = layer(&[&[(1, 3)], &[(3, 4)], &[(8, 9)]]);
        let air = mid_air(&here, &below);
        assert_eq!(air.len(), 1);
        assert_eq!((air[0].pixels, air[0].min, air[0].max), (1, (8, 2), (8, 2)));
    }
}
