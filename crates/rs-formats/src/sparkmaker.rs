//! SparkMaker print files, made from a sliced GOO file's layers: G-code
//! text (LF lines) with each layer's picture between `{{` and `}}` lines.
//!
//! * Start: `G21;`, `G91;` (relative moves), `M17;`, `M106 S0;`,
//!   `G28 Z0;`, then comments `;W:` and `;H:` (resolution), `;Time:`
//!   (seconds), `;Sum:` (layers), `;X:` and `;Y:` (screen, mm),
//!   `;Machine:`, `;BE:` and `;NE:` (bottom and normal exposure, s).
//! * Each layer: `;L:n;` (from 1), `M106 S0;`, a lift `G1 Z… F…;` and the
//!   way back down less one layer `G1 Z-… F…;` (mm, mm/min), for the FHD
//!   `;dataSize:` and the picture's byte length, `{{`, the picture, `}}`,
//!   `M106 S255;` and the exposure `G4 S…;` (seconds).
//! * End: `M106 S0`, a move up to the top of the machine, `M18`.
//!
//! The SparkMaker FHD (`.fhd`) takes each layer as a grey PNG of the
//! whole screen. The original SparkMaker (`.wow`) takes 1 bit a pixel,
//! eight to a byte from the lowest bit, screen column after column (each
//! top to bottom), and has no `;dataSize:`; as it reads each column as
//! one of its rows, its `;W:`/`;H:` and `;X:`/`;Y:` are swapped.
//! Every pixel row is kept, none shifted.

use rayon::prelude::*;
use std::fmt::Write as _;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::goo::v3::GooV3File;
use crate::images::{layer_pixels, layer_pngs};
use crate::zips::{dec, num, thicknesses};
use crate::{FormatError, Result};

/// A SparkMaker FHD `.fhd` file. Layers are encoded on all cores;
/// `progress` hears 0..=1.
pub fn fhd(goo: &GooV3File, progress: &(dyn Fn(f64) + Sync)) -> Result<Vec<u8>> {
    if goo.layers.is_empty() {
        return Err(FormatError::BadValue {
            offset: 0,
            what: "layer count",
            detail: "the file has no layers".into(),
        });
    }
    let pictures = layer_pngs(goo, progress)?;
    Ok(write(goo, Kind::Fhd, &pictures))
}

/// A SparkMaker `.wow` file (the original SparkMaker). Layers are encoded
/// on all cores; `progress` hears 0..=1.
pub fn wow(goo: &GooV3File, progress: &(dyn Fn(f64) + Sync)) -> Result<Vec<u8>> {
    let n = goo.layers.len();
    if n == 0 {
        return Err(FormatError::BadValue {
            offset: 0,
            what: "layer count",
            detail: "the file has no layers".into(),
        });
    }
    let (w, h) = (
        usize::from(goo.params.resolution_x),
        usize::from(goo.params.resolution_y),
    );
    let done = AtomicUsize::new(0);
    let pictures = (0..n)
        .into_par_iter()
        .map(|i| {
            let px = layer_pixels(goo, i)?;
            let k = done.fetch_add(1, Ordering::Relaxed) + 1;
            progress(k as f64 / n as f64);
            Ok(column_bits(&px, w, h))
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(write(goo, Kind::Wow, &pictures))
}

/// Which SparkMaker the file is for.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Fhd,
    Wow,
}

/// A pixel brighter than this is lit in a `.wow` layer.
const WOW_LIT: u8 = 127;

/// The screen's pixels a bit each, column by column, top to bottom, the
/// first in a byte's lowest bit.
fn column_bits(px: &[u8], w: usize, h: usize) -> Vec<u8> {
    let mut out = vec![0u8; (w * h).div_ceil(8)];
    let mut k = 0;
    for x in 0..w {
        for y in 0..h {
            if px[y * w + x] > WOW_LIT {
                out[k / 8] |= 1 << (k % 8);
            }
            k += 1;
        }
    }
    out
}

/// The file around the layers' `pictures`.
fn write(goo: &GooV3File, kind: Kind, pictures: &[Vec<u8>]) -> Vec<u8> {
    let (machine, swap) = match kind {
        Kind::Fhd => ("SparkMaker FHD", false),
        Kind::Wow => ("SparkMaker Original", true),
    };
    let p = &goo.params;
    let mut out: Vec<u8> =
        Vec::with_capacity(4096 + pictures.iter().map(|v| v.len() + 160).sum::<usize>());
    let mut text = String::new();
    let line = |t: &mut String, s: &str| {
        t.push_str(s);
        t.push('\n');
    };
    for s in ["G21;", "G91;", "M17;", "M106 S0;", "G28 Z0;"] {
        line(&mut text, s);
    }
    let (mut res, mut size) = (
        [p.resolution_x, p.resolution_y],
        [p.platform_x_mm, p.platform_y_mm],
    );
    if swap {
        res.reverse();
        size.reverse();
    }
    let _ = writeln!(text, ";W:{};", res[0]);
    let _ = writeln!(text, ";H:{};", res[1]);
    let _ = writeln!(text, ";Time:{}", p.print_time_s);
    let _ = writeln!(text, ";Sum:{}", goo.layers.len());
    let _ = writeln!(text, ";X:{:.3}", dec(size[0]));
    let _ = writeln!(text, ";Y:{:.3}", dec(size[1]));
    let _ = writeln!(text, ";Machine:{machine}");
    let _ = writeln!(text, ";BE:{}", num(dec(p.bottom_exposure_s)));
    let _ = writeln!(text, ";NE:{}", num(dec(p.exposure_s)));
    let thick = thicknesses(goo);
    for (i, (l, picture)) in goo.layers.iter().zip(pictures).enumerate() {
        let d = &l.def;
        let m = d.one_stage();
        let lift = dec(m.lift_mm).max(thick[i]);
        let down_speed = if m.retract_speed_mm_min > 0.0 {
            m.retract_speed_mm_min
        } else {
            m.lift_speed_mm_min
        };
        let _ = writeln!(text, ";L:{};", i + 1);
        line(&mut text, "M106 S0;");
        let _ = writeln!(text, "G1 Z{lift:.2} F{:.0};", dec(m.lift_speed_mm_min));
        let _ = writeln!(text, "G1 Z-{:.2} F{:.0};", lift - thick[i], dec(down_speed));
        if kind == Kind::Fhd {
            let _ = writeln!(text, ";dataSize:{}", picture.len());
        }
        line(&mut text, "{{");
        out.extend_from_slice(text.as_bytes());
        text.clear();
        out.extend_from_slice(picture);
        out.push(b'\n');
        line(&mut text, "}}");
        line(&mut text, "M106 S255;");
        let _ = writeln!(text, "G4 S{:.2};", dec(d.exposure_s));
    }
    let top = goo.layers.last().map_or(0.0, |l| dec(l.def.z_mm));
    line(&mut text, "M106 S0");
    let _ = writeln!(
        text,
        "G1 Z{:.2} F{:.0}",
        (dec(p.platform_z_mm) - top).max(0.0),
        dec(p.lift_speed_mm_min)
    );
    line(&mut text, "M18");
    out.extend_from_slice(text.as_bytes());
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::zips::test_goo;
    use rs_core::PrinterProfile;

    #[test]
    fn fhd_files_hold_gcode_and_a_png_per_layer() {
        let printer = PrinterProfile::custom("FHD", [8, 4], [50.0, 50.0], 30.0, [false; 2]);
        let mut a = vec![0u8; 32];
        a[9..13].fill(255);
        let goo = test_goo(&printer, vec![a, vec![0; 32], vec![255; 32]]);
        let d = fhd(&goo, &|_| ()).unwrap();
        let t = String::from_utf8_lossy(&d);
        assert!(
            t.starts_with("G21;\nG91;\nM17;\nM106 S0;\nG28 Z0;\n;W:8;\n;H:4;\n"),
            "{t}"
        );
        assert!(
            t.contains(";Sum:3\n;X:0.400\n;Y:0.200\n;Machine:SparkMaker FHD\n"),
            "{t}"
        );
        assert!(t.trim_end().ends_with("M18"), "{t}");
        // Each picture is a PNG of the stated size between the braces.
        let find = |from: usize, what: &[u8]| {
            from + d[from..]
                .windows(what.len())
                .position(|w| w == what)
                .unwrap()
        };
        let mut at = 0;
        for k in 1..=3 {
            at = find(at, format!(";L:{k};\n").as_bytes());
            let size_at = find(at, b";dataSize:") + 10;
            let end = find(size_at, b"\n");
            let len: usize = std::str::from_utf8(&d[size_at..end])
                .unwrap()
                .parse()
                .unwrap();
            let start = find(at, b"{{\n") + 3;
            assert_eq!(&d[start + 1..start + 4], b"PNG");
            assert_eq!(&d[start + len..start + len + 4], b"\n}}\n");
            at = start + len;
        }
        // Down again by the lift less one layer.
        let l = &goo.layers[1].def;
        let lift = dec(l.lift_mm) + dec(l.lift2_mm).max(0.0);
        let thick = thicknesses(&goo)[1];
        assert!(t.contains(&format!("G1 Z-{:.2} F", lift - thick)), "{t}");
    }

    #[test]
    fn wow_files_hold_column_bits_and_swap_the_screen() {
        let printer = PrinterProfile::custom("WOW", [8, 4], [50.0, 50.0], 30.0, [false; 2]);
        let mut a = vec![0u8; 32];
        a[1] = 255; // x 1, y 0
        a[8 * 3 + 7] = 200; // x 7, y 3
        a[8 * 2] = 100; // too dim
        let goo = test_goo(&printer, vec![a, vec![0; 32]]);
        let d = wow(&goo, &|_| ()).unwrap();
        let t = String::from_utf8_lossy(&d);
        assert!(t.contains(";W:4;\n;H:8;\n"), "{t}");
        assert!(
            t.contains(";X:0.200\n;Y:0.400\n;Machine:SparkMaker Original\n"),
            "{t}"
        );
        assert!(!t.contains("dataSize"));
        let start = d.windows(3).position(|w| w == b"{{\n").unwrap() + 3;
        // Columns of 4: bit 4 is (1, 0), bit 31 is (7, 3).
        assert_eq!(&d[start..start + 5], &[0x10, 0, 0, 0x80, b'\n']);
        assert_eq!(&d[start + 5..start + 8], b"}}\n");
    }
}
