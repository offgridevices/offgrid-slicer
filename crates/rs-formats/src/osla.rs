//! Open SLA universal binary files (`.osla`), made from a sliced GOO
//! file's layers. Little-endian; text fields are zero-padded.
//!
//! * File block, 150 bytes: `OSLATiCo`, `u16` version 0, the created
//!   time (20 bytes, `YYYY-MM-DD HH:MM:SSZ`) and program (50), the
//!   modified time and program again.
//! * Header, 199 bytes: its own size; resolution; machine height, screen
//!   width and height (mm); `u8` mirror (1 across, 2 down, 3 both);
//!   preview and layer data types (16 bytes each, `RGB565` and `PNG`);
//!   preview record size (8) and count; layer height; `u16` bottom
//!   layers; layer count, layer record size (73), where the layer records
//!   and the G-code start, print time (s), resin (ml), cost; resin and
//!   machine names (50 bytes each).
//! * An empty custom table (`u32` 0).
//! * Previews, 400 × 400 and 200 × 200: `u16` width and height, `u32`
//!   byte length, then RGB565 pixels.
//! * One 73-byte record per layer: where its picture is, then `f32` Z,
//!   lift and speed, second lift and speed, wait after lift, retract
//!   speed, second retract height and speed, waits before cure, exposure
//!   and wait after cure (mm, mm/min, s), `u8` light power, `u32` lit
//!   pixels and the lit area's left, top, width and height.
//! * Each distinct layer picture once: `u32` length and a grey PNG.
//!   Layers with the same picture share it.
//! * `u32` length and the G-code (absolute moves, mm/min, ms; `M6054 i`
//!   shows layer `i`), then `;OSLATiCo`.

use std::collections::HashMap;
use std::fmt::Write as _;

use crate::goo::v3::GooV3File;
use crate::images::layer_pngs_with;
use crate::zips::{ZMove, dec, lift_plan, ms, num, preview_rgb, when};
use crate::{FormatError, Result};

const MARKER: &[u8; 8] = b"OSLATiCo";
const FILE_BLOCK: usize = 150;
const HEADER: usize = 199;
const LAYER_RECORD: usize = 73;
const PREVIEWS: [usize; 2] = [400, 200];

/// An `.osla` file. Layers are encoded on all cores; `progress` hears
/// 0..=1.
pub fn osla(goo: &GooV3File, progress: &(dyn Fn(f64) + Sync)) -> Result<Vec<u8>> {
    let p = &goo.params;
    if goo.layers.is_empty() {
        return Err(FormatError::BadValue {
            offset: 0,
            what: "layer count",
            detail: "the file has no layers".into(),
        });
    }
    let w = usize::from(p.resolution_x);
    let layers = layer_pngs_with(goo, progress, |px| stats(px, w))?;
    let n = layers.len();

    let mut out = Vec::with_capacity(
        FILE_BLOCK + HEADER + 2 * 1024 * 1024 + layers.iter().map(|l| l.0.len() + 4).sum::<usize>(),
    );
    let program = format!("OffGrid Slicer {}", env!("CARGO_PKG_VERSION"));
    let time = when(goo);
    out.extend_from_slice(MARKER);
    out.extend_from_slice(&0u16.to_le_bytes());
    for _ in 0..2 {
        text(&mut out, &time, 20);
        text(&mut out, &program, 50);
    }
    debug_assert_eq!(out.len(), FILE_BLOCK);
    let header_at = out.len();
    out.resize(header_at + HEADER, 0); // filled in below
    out.extend_from_slice(&0u32.to_le_bytes()); // custom table
    for side in PREVIEWS {
        let rgb = preview_rgb(goo, side, side);
        out.extend_from_slice(&(side as u16).to_le_bytes());
        out.extend_from_slice(&(side as u16).to_le_bytes());
        out.extend_from_slice(&((side * side * 2) as u32).to_le_bytes());
        for c in rgb.chunks(3) {
            let v =
                (u16::from(c[0] >> 3) << 11) | (u16::from(c[1] >> 2) << 5) | u16::from(c[2] >> 3);
            out.extend_from_slice(&v.to_le_bytes());
        }
    }
    let records_at = out.len();
    out.resize(records_at + n * LAYER_RECORD, 0);
    let mut seen: HashMap<&[u8], u32> = HashMap::new();
    let mut picture_at = Vec::with_capacity(n);
    for (png, _) in &layers {
        let at = *seen.entry(png.as_slice()).or_insert_with(|| {
            let at = out.len() as u32;
            out.extend_from_slice(&(png.len() as u32).to_le_bytes());
            out.extend_from_slice(png);
            at
        });
        picture_at.push(at);
    }
    let gcode_at = out.len();
    let g = gcode(goo);
    out.extend_from_slice(&(g.len() as u32).to_le_bytes());
    out.extend_from_slice(g.as_bytes());
    out.extend_from_slice(b";");
    out.extend_from_slice(MARKER);

    let mut r = Vec::with_capacity(n * LAYER_RECORD);
    for ((l, (_, s)), at) in goo.layers.iter().zip(&layers).zip(&picture_at) {
        let d = &l.def;
        r.extend_from_slice(&at.to_le_bytes());
        for v in [
            d.z_mm,
            d.lift_mm,
            d.lift_speed_mm_min,
            d.lift2_mm,
            d.lift2_speed_mm_min,
            d.wait_after_lift_s,
            d.retract_speed_mm_min,
            d.retract2_mm,
            d.retract2_speed_mm_min,
            d.wait_after_retract_s,
            d.exposure_s,
            d.wait_before_lift_s,
        ] {
            r.extend_from_slice(&v.to_le_bytes());
        }
        r.push(d.pwm.min(255) as u8);
        for v in [s.lit, s.rect[0], s.rect[1], s.rect[2], s.rect[3]] {
            r.extend_from_slice(&v.to_le_bytes());
        }
    }
    out[records_at..records_at + r.len()].copy_from_slice(&r);

    let mut hd = Vec::with_capacity(HEADER);
    let u32 = |b: &mut Vec<u8>, v: u32| b.extend_from_slice(&v.to_le_bytes());
    let f32 = |b: &mut Vec<u8>, v: f32| b.extend_from_slice(&v.to_le_bytes());
    u32(&mut hd, HEADER as u32);
    u32(&mut hd, u32::from(p.resolution_x));
    u32(&mut hd, u32::from(p.resolution_y));
    f32(&mut hd, p.platform_z_mm);
    f32(&mut hd, p.platform_x_mm);
    f32(&mut hd, p.platform_y_mm);
    hd.push(u8::from(p.mirror_x != 0) | (u8::from(p.mirror_y != 0) << 1));
    text(&mut hd, "RGB565", 16);
    text(&mut hd, "PNG", 16);
    u32(&mut hd, 8);
    u32(&mut hd, PREVIEWS.len() as u32);
    f32(&mut hd, p.layer_thickness_mm);
    hd.extend_from_slice(&(p.bottom_layers.min(u32::from(u16::MAX)) as u16).to_le_bytes());
    u32(&mut hd, n as u32);
    u32(&mut hd, LAYER_RECORD as u32);
    u32(&mut hd, records_at as u32);
    u32(&mut hd, gcode_at as u32);
    u32(&mut hd, p.print_time_s);
    f32(&mut hd, p.volume_mm3 / 1000.0);
    f32(&mut hd, p.price);
    text(&mut hd, goo.header.profile_name.text().trim(), 50);
    text(&mut hd, goo.header.printer_name.text().trim(), 50);
    debug_assert_eq!(hd.len(), HEADER);
    out[header_at..header_at + HEADER].copy_from_slice(&hd);
    if u32::try_from(out.len()).is_err() {
        return Err(FormatError::BadValue {
            offset: 0,
            what: "file size",
            detail: format!("{} bytes; at most 4 GiB", out.len()),
        });
    }
    Ok(out)
}

/// `s` in `len` bytes, cut to leave a closing zero, zero-padded.
fn text(out: &mut Vec<u8>, s: &str, len: usize) {
    let mut b: Vec<u8> = s.bytes().take(len - 1).collect();
    b.resize(len, 0);
    out.extend_from_slice(&b);
}

/// A layer's lit pixel count and lit area (left, top, width, height).
struct Stats {
    lit: u32,
    rect: [u32; 4],
}

fn stats(px: &[u8], w: usize) -> Stats {
    let mut lit = 0u32;
    let mut b: Option<[usize; 4]> = None;
    for (y, row) in px.chunks_exact(w).enumerate() {
        let Some(x0) = row.iter().position(|&v| v != 0) else {
            continue;
        };
        let x1 = row.iter().rposition(|&v| v != 0).unwrap_or(x0);
        lit += row.iter().filter(|&&v| v != 0).count() as u32;
        b = Some(match b {
            None => [x0, y, x1, y],
            Some([a, c, d, _]) => [a.min(x0), c, d.max(x1), y],
        });
    }
    let rect = b.map_or([0; 4], |[x0, y0, x1, y1]| {
        [
            x0 as u32,
            y0 as u32,
            (x1 - x0 + 1) as u32,
            (y1 - y0 + 1) as u32,
        ]
    });
    Stats { lit, rect }
}

/// The print as G-code: absolute Z moves (mm/min), waits in ms, and
/// `M6054 i` to show layer `i`, lifting before each layer is cured.
fn gcode(goo: &GooV3File) -> String {
    let p = &goo.params;
    let mut g = String::new();
    let _ = writeln!(
        g,
        ";Generated by OffGrid Slicer {}",
        env!("CARGO_PKG_VERSION")
    );
    g.push_str("G21 ;Units in mm\nG90 ;Absolute positions\nM106 S0 ;Light off\nM17 ;Motors on\nG28 Z0 ;Home Z\n\n");
    let mut last_z = 0.0;
    for (i, l) in goo.layers.iter().enumerate() {
        let d = &l.def;
        let z = dec(d.z_mm);
        let _ = writeln!(g, ";LAYER_START:{i}\n;PositionZ:{}mm", num(z));
        let _ = writeln!(g, "M6054 {i} ;Show image");
        let m = lift_plan(d, last_z);
        let line = |g: &mut String, v: &ZMove| {
            let _ = write!(g, "G0 Z{} F{}", num(v.z), num(v.speed));
            if !v.what.is_empty() {
                let _ = write!(g, " ;{}", v.what);
            }
            g.push('\n');
        };
        for v in &m.up {
            line(&mut g, v);
        }
        if m.lifted && d.wait_after_lift_s > 0.0 {
            let _ = writeln!(g, "G4 P{} ;Wait after lift", ms(d.wait_after_lift_s));
        }
        for v in &m.down {
            line(&mut g, v);
        }
        if d.wait_after_retract_s > 0.0 {
            let _ = writeln!(g, "G4 P{} ;Wait before cure", ms(d.wait_after_retract_s));
        }
        if d.exposure_s > 0.0 && d.pwm > 0 {
            let _ = writeln!(g, "M106 S{} ;Light on", d.pwm.min(255));
            let _ = writeln!(g, "G4 P{} ;Cure time", ms(d.exposure_s));
            g.push_str("M106 S0 ;Light off\n");
        }
        if d.wait_before_lift_s > 0.0 {
            let _ = writeln!(g, "G4 P{} ;Wait after cure", ms(d.wait_before_lift_s));
        }
        g.push_str(";LAYER_END\n\n");
        last_z = z;
    }
    let machine = dec(p.platform_z_mm);
    let clear = goo
        .layers
        .last()
        .map_or(0.0, |l| dec(l.def.lift_mm))
        .max(4.0);
    let top = (last_z + clear).min(machine);
    let up = num(dec(p.lift_speed_mm_min));
    g.push_str("M106 S0 ;Light off\n");
    if top > last_z {
        let _ = writeln!(g, "G0 Z{} F{up} ;Lift clear", num(top));
    }
    if machine > top {
        let _ = writeln!(g, "G0 Z{} F{up} ;To the top", num(machine));
    }
    g.push_str("M18 ;Motors off\n");
    g
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::zips::test_goo;
    use rs_core::PrinterProfile;

    fn u32_at(b: &[u8], at: usize) -> usize {
        u32::from_le_bytes(b[at..at + 4].try_into().unwrap()) as usize
    }
    fn f32_at(b: &[u8], at: usize) -> f32 {
        f32::from_le_bytes(b[at..at + 4].try_into().unwrap())
    }

    #[test]
    fn osla_files_hold_header_previews_layer_records_and_gcode() {
        let printer = PrinterProfile::custom("Open", [20, 10], [50.0, 50.0], 80.0, [true, false]);
        let mut a = vec![0u8; 200];
        for y in 2..5 {
            a[y * 20 + 3..y * 20 + 8].fill(255);
        }
        a[9 * 20 + 19] = 40;
        let goo = test_goo(&printer, vec![a.clone(), a.clone(), vec![0; 200]]);
        let p = &goo.params;
        let d = osla(&goo, &|_| ()).unwrap();
        assert_eq!(&d[..8], b"OSLATiCo");
        assert!(d[30..80].starts_with(b"OffGrid Slicer "));
        let h = FILE_BLOCK;
        assert_eq!(u32_at(&d, h), HEADER);
        assert_eq!([u32_at(&d, h + 4), u32_at(&d, h + 8)], [20, 10]);
        assert_eq!(f32_at(&d, h + 16), 1.0, "screen width");
        assert_eq!(d[h + 24], 1, "mirrored across");
        assert!(d[h + 25..].starts_with(b"RGB565\0") && d[h + 41..].starts_with(b"PNG\0"));
        assert_eq!([u32_at(&d, h + 57), u32_at(&d, h + 61)], [8, 2]);
        assert_eq!(u32_at(&d, h + 71), 3, "layers");
        assert_eq!(u32_at(&d, h + 75), LAYER_RECORD);
        let (records, gcode_at) = (u32_at(&d, h + 79), u32_at(&d, h + 83));
        assert_eq!(u32_at(&d, h + 87), p.print_time_s as usize);
        let previews = h + HEADER + 4;
        assert_eq!(
            &d[previews..previews + 8],
            &[144, 1, 144, 1, 0x00, 0xE2, 0x04, 0]
        );
        assert_eq!(records, previews + 8 + 400 * 400 * 2 + 8 + 200 * 200 * 2);
        let rec = |i: usize| records + i * LAYER_RECORD;
        // Layers 0 and 1 share one picture; layer 2 has its own.
        assert_eq!(u32_at(&d, rec(0)), u32_at(&d, rec(1)));
        assert_ne!(u32_at(&d, rec(0)), u32_at(&d, rec(2)));
        let pic = u32_at(&d, rec(0));
        assert_eq!(&d[pic + 5..pic + 8], b"PNG");
        assert_eq!(f32_at(&d, rec(1) + 4), goo.layers[1].def.z_mm);
        assert_eq!(f32_at(&d, rec(0) + 44), goo.layers[0].def.exposure_s);
        assert_eq!(u32_at(&d, rec(0) + 53), 15 + 1, "lit pixels");
        assert_eq!(
            [57, 61, 65, 69].map(|k| u32_at(&d, rec(0) + k)),
            [3, 2, 17, 8],
            "lit area"
        );
        assert_eq!([57, 61, 65, 69].map(|k| u32_at(&d, rec(2) + k)), [0; 4]);
        let len = u32_at(&d, gcode_at);
        let g = std::str::from_utf8(&d[gcode_at + 4..gcode_at + 4 + len]).unwrap();
        assert!(
            g.contains("G90") && g.contains("M6054 2 ;Show image"),
            "{g}"
        );
        assert_eq!(g.matches(";LAYER_START").count(), 3);
        assert!(
            g.contains(&format!("G0 Z{} F", num(dec(p.platform_z_mm)))),
            "{g}"
        );
        assert_eq!(&d[gcode_at + 4 + len..], b";OSLATiCo");
    }
}
