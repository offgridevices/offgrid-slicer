//! Emake3D Galaxy 1 print files (`.qdt`), made from a sliced GOO file's
//! layers. The Galaxy draws each layer with a laser in vertical strokes,
//! so a layer is a list of lit runs down the screen's columns.
//!
//! Plain text, one value or `x,y,flag` triple per line (CRLF):
//!
//! * `JieHe,{layer height µm},{resolution Y},{resolution X},2,019,0,FA`.
//! * Each layer: its number (from 1); a small outline for the printer's
//!   screen (the model's area at a tenth of the size); `FB`; the strokes;
//!   `FC`.
//! * A stroke list starts `x,start,0` then `x,length,1` for the first
//!   stroke. A stroke further down the same column follows as
//!   `x,gap from the last stroke's end,0` then `x,length,1`; one in a new
//!   column as the last stroke's `x,start,0`, its own `x,start,0`, then
//!   `x,length,1`. The list ends with the last stroke's `x,end,0`. A
//!   stroke covers rows start to start + length.
//! * Every second layer (2, 4, …) runs the strokes from the other side:
//!   column `x` is written as `width + 1 - x`.
//! * `FD`, then the layer count.
//!
//! A pixel brighter than 127 is lit; the laser has no anti-aliasing. The
//! layers keep the GOO file's orientation, as the other formats here do.

use rayon::prelude::*;
use std::fmt::Write as _;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::goo::v3::GooV3File;
use crate::images::layer_pixels;
use crate::zips::dec;
use crate::{FormatError, Result};

/// A run of lit pixels down column `x`, rows `start..=end`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Stroke {
    x: u32,
    start: u32,
    end: u32,
}

/// An Emake3D `.qdt` file. Layers are read twice (once for the model's
/// extent, once for the strokes), on all cores; `progress` hears 0..=1.
pub fn qdt(goo: &GooV3File, progress: &(dyn Fn(f64) + Sync)) -> Result<Vec<u8>> {
    let p = &goo.params;
    if goo.layers.is_empty() {
        return Err(FormatError::BadValue {
            offset: 0,
            what: "layer count",
            detail: "the file has no layers".into(),
        });
    }
    let (w, h) = (usize::from(p.resolution_x), usize::from(p.resolution_y));
    let n = goo.layers.len();
    let done = AtomicUsize::new(0);
    let step = |progress: &(dyn Fn(f64) + Sync)| {
        let k = done.fetch_add(1, Ordering::Relaxed) + 1;
        progress(k as f64 / (2 * n) as f64);
    };
    // The model's extent over every layer: [x0, y0, x1, y1], inclusive.
    let model = (0..n)
        .into_par_iter()
        .map(|i| {
            let px = layer_pixels(goo, i)?;
            step(progress);
            Ok(bounds(&px, w))
        })
        .collect::<Result<Vec<_>>>()?
        .into_iter()
        .flatten()
        .reduce(|a, b| {
            [
                a[0].min(b[0]),
                a[1].min(b[1]),
                a[2].max(b[2]),
                a[3].max(b[3]),
            ]
        });
    let layers: Vec<String> = (0..n)
        .into_par_iter()
        .map(|i| {
            let px = layer_pixels(goo, i)?;
            let mut text = String::new();
            let _ = write!(text, "{}\r\n", i + 1);
            if let Some(m) = model.filter(|_| px.iter().any(|&v| v != 0)) {
                write_strokes(&mut text, &thumbnail_strokes(&px, w, m));
                text.push_str("FB\r\n");
                let mut s = strokes(&px, w, h);
                if i % 2 == 1 {
                    for k in &mut s {
                        k.x = w as u32 + 1 - k.x;
                    }
                    // Columns now run from the other side; each column's
                    // strokes stay top to bottom.
                    s.sort_by_key(|k| (k.x, k.start));
                }
                write_strokes(&mut text, &s);
            } else {
                text.push_str("FB\r\n");
            }
            text.push_str("FC\r\n");
            step(progress);
            Ok(text)
        })
        .collect::<Result<_>>()?;

    let um = (dec(p.layer_thickness_mm) * 1000.0).round();
    let mut out = format!("JieHe,{um},{h},{w},2,019,0,FA\r\n");
    out.reserve(layers.iter().map(String::len).sum::<usize>() + 32);
    for l in &layers {
        out.push_str(l);
    }
    let _ = write!(out, "FD\r\n{n}\r\n");
    Ok(out.into_bytes())
}

/// Lit pixel extent of a `w`-wide image, inclusive; `None` when dark.
fn bounds(px: &[u8], w: usize) -> Option<[usize; 4]> {
    let mut b: Option<[usize; 4]> = None;
    for (y, row) in px.chunks_exact(w).enumerate() {
        let Some(x0) = row.iter().position(|&v| v != 0) else {
            continue;
        };
        let x1 = row.iter().rposition(|&v| v != 0).unwrap_or(x0);
        b = Some(match b {
            None => [x0, y, x1, y],
            Some([a, c, d, _]) => [a.min(x0), c, d.max(x1), y],
        });
    }
    b
}

/// Every lit run down each column, columns left to right, rows top to
/// bottom; read row by row so the image is walked in memory order.
fn strokes(px: &[u8], w: usize, h: usize) -> Vec<Stroke> {
    let mut open: Vec<Option<u32>> = vec![None; w];
    let mut columns: Vec<Vec<Stroke>> = vec![Vec::new(); w];
    for y in 0..=h {
        for x in 0..w {
            let lit = y < h && px[y * w + x] > 127;
            match (open[x], lit) {
                (None, true) => open[x] = Some(y as u32),
                (Some(start), false) => {
                    columns[x].push(Stroke {
                        x: x as u32,
                        start,
                        end: y as u32 - 1,
                    });
                    open[x] = None;
                }
                _ => {}
            }
        }
    }
    columns.into_iter().flatten().collect()
}

/// The model's area at a tenth of the size, as strokes from its corner.
/// Each small pixel is the mean of the 2 × 2 pixels at the middle of its
/// 10 × 10 block, as a bilinear shrink gives.
fn thumbnail_strokes(px: &[u8], w: usize, m: [usize; 4]) -> Vec<Stroke> {
    let (mw, mh) = (m[2] - m[0] + 1, m[3] - m[1] + 1);
    let (tw, th) = (
        ((mw as f64 * 0.1).round() as usize).max(1),
        ((mh as f64 * 0.1).round() as usize).max(1),
    );
    let at = |x: usize, y: usize| u32::from(px[(m[1] + y.min(mh - 1)) * w + m[0] + x.min(mw - 1)]);
    let mut small = vec![0u8; tw * th];
    for ty in 0..th {
        for tx in 0..tw {
            let (x, y) = (tx * 10 + 4, ty * 10 + 4);
            let sum = at(x, y) + at(x + 1, y) + at(x, y + 1) + at(x + 1, y + 1);
            small[ty * tw + tx] = ((sum + 2) / 4) as u8;
        }
    }
    strokes(&small, tw, th)
}

fn write_strokes(out: &mut String, s: &[Stroke]) {
    let Some(first) = s.first() else {
        return;
    };
    let mut line = |x: u32, v: u32, flag: u8| {
        let _ = write!(out, "{x},{v},{flag}\r\n");
    };
    line(first.x, first.start, 0);
    line(first.x, first.end - first.start, 1);
    for pair in s.windows(2) {
        let (prev, cur) = (pair[0], pair[1]);
        if cur.x == prev.x {
            line(cur.x, cur.start - prev.end, 0);
        } else {
            line(prev.x, prev.start, 0);
            line(cur.x, cur.start, 0);
        }
        line(cur.x, cur.end - cur.start, 1);
    }
    let last = s[s.len() - 1];
    line(last.x, last.end, 0);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::zips::test_goo;
    use rs_core::PrinterProfile;

    /// Strokes back to pixels, as the printer draws them.
    fn draw(lines: &[[u32; 3]], w: usize, h: usize, mirror: bool) -> Vec<u8> {
        let mut out = vec![0u8; w * h];
        let mut zeros = 1;
        let mut end_y = 0;
        for i in 1..lines.len() {
            let [x, v, on] = lines[i];
            if on == 0 {
                zeros += 1;
                continue;
            }
            let last = lines[i - 1];
            let start = if zeros == 1 && i > 1 {
                end_y + last[1]
            } else {
                last[1]
            };
            end_y = start + v;
            let x = if mirror { w as u32 + 1 - x } else { x };
            assert!((x as usize) < w, "column {x}");
            for y in start..=end_y {
                out[y as usize * w + x as usize] = 255;
            }
            zeros = 0;
        }
        out
    }

    #[test]
    fn qdt_files_list_column_strokes_and_mirror_every_second_layer() {
        let printer = PrinterProfile::custom("Galaxy", [30, 24], [50.0, 50.0], 100.0, [false; 2]);
        let (w, h) = (30, 24);
        let mut a = vec![0u8; w * h];
        for y in 3..20 {
            a[y * w + 5..y * w + 25].fill(255);
        }
        for y in 8..12 {
            a[y * w + 10..y * w + 12].fill(0); // a gap in two columns
        }
        a[22 * w + 7] = 100; // too dim
        let goo = test_goo(&printer, vec![a.clone(), a.clone(), vec![0; w * h]]);
        let text = String::from_utf8(qdt(&goo, &|_| ()).unwrap()).unwrap();
        let um = (dec(goo.params.layer_thickness_mm) * 1000.0).round();
        assert!(
            text.starts_with(&format!("JieHe,{um},24,30,2,019,0,FA\r\n")),
            "{text}"
        );
        assert!(text.ends_with("FD\r\n3\r\n"));
        let lines: Vec<&str> = text.split("\r\n").collect();
        let want: Vec<u8> = a.iter().map(|&v| if v > 127 { 255 } else { 0 }).collect();
        for (layer, mirror) in [(1, false), (2, true)] {
            let start = lines.iter().position(|l| *l == layer.to_string()).unwrap();
            let fb = start + lines[start..].iter().position(|l| *l == "FB").unwrap();
            let fc = fb + lines[fb..].iter().position(|l| *l == "FC").unwrap();
            // A 2 × 2 outline from the 20 × 17 model.
            assert!(fb - start > 1, "outline lines");
            let strokes: Vec<[u32; 3]> = lines[fb + 1..fc]
                .iter()
                .map(|l| {
                    let v: Vec<u32> = l.split(',').map(|t| t.parse().unwrap()).collect();
                    [v[0], v[1], v[2]]
                })
                .collect();
            assert!(draw(&strokes, w, h, mirror) == want, "layer {layer}");
        }
        assert!(text.contains("3\r\nFB\r\nFC\r\nFD"), "an empty layer");
        assert_eq!(
            thumbnail_strokes(&want, w, [5, 3, 24, 19]),
            vec![
                Stroke {
                    x: 0,
                    start: 0,
                    end: 1
                },
                Stroke {
                    x: 1,
                    start: 0,
                    end: 1
                }
            ]
        );
    }
}
