//! FlashForge SVGX print files (`.svgx`), made from a sliced GOO file's
//! layers. Each layer is stored as outlines in millimetres from the
//! screen's centre, not as a picture.
//!
//! * Header, 28 bytes, little-endian: `DLP-II 1.1\n` padded with zeros to
//!   16 bytes, then `u32` offsets of the two previews and of the SVG text.
//! * Two previews, 128 × 128 and 200 × 240: plain 24-bit BMP pictures
//!   (bottom row first, blue-green-red).
//! * The SVG text: `printparams` (machine, material, layer height, volume
//!   in ml, layer count, resolution, screen size and height, then bottom
//!   layers, transition layers and both exposures, a fixed 100 % position
//!   adjustment and the print's extent), an empty `background` group, and
//!   one `layer-N` group per layer holding a white even-odd path. Each
//!   group also carries its largest outline's area and perimeter, in the
//!   units FlashForge's own files use (cube root of pixels per micron, and
//!   pixels per micron).
//!
//! A pixel brighter than 127 is lit; the format has no anti-aliasing. The
//! outlines keep the GOO file's orientation, as the other formats here do.

use rayon::prelude::*;
use std::fmt::Write as _;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::goo::v3::GooV3File;
use crate::images::layer_pixels;
use crate::outline::{area2, loops, perimeter};
use crate::zips::{dec, num, preview_rgb, xml_text};
use crate::{FormatError, Result};

const MAGIC: &[u8] = b"DLP-II 1.1\n";
const HEADER_LEN: usize = 28;
const PREVIEWS: [[usize; 2]; 2] = [[128, 128], [200, 240]];

/// One layer's group: its path and the extent it reaches, in mm.
struct Group {
    path: String,
    area: f64,
    perimeter: f64,
    extent: Option<[f64; 4]>,
}

/// A FlashForge `.svgx` file. Layers are traced on all cores; `progress`
/// hears 0..=1.
pub fn svgx(goo: &GooV3File, progress: &(dyn Fn(f64) + Sync)) -> Result<Vec<u8>> {
    let p = &goo.params;
    if goo.layers.is_empty() {
        return Err(FormatError::BadValue {
            offset: 0,
            what: "layer count",
            detail: "the file has no layers".into(),
        });
    }
    let (w, h) = (usize::from(p.resolution_x), usize::from(p.resolution_y));
    let ppmm = [
        w as f64 / f64::from(p.platform_x_mm),
        h as f64 / f64::from(p.platform_y_mm),
    ];
    let half = [
        f64::from(p.platform_x_mm) / 2.0,
        f64::from(p.platform_y_mm) / 2.0,
    ];
    let pixel_um = 1000.0 / ppmm[0].min(ppmm[1]);
    let n = goo.layers.len();
    let done = AtomicUsize::new(0);
    let groups: Vec<Group> = (0..n)
        .into_par_iter()
        .map(|i| {
            let px = layer_pixels(goo, i)?;
            let ls = loops(&px, w, h, |v| v > 127);
            let k = done.fetch_add(1, Ordering::Relaxed) + 1;
            progress(k as f64 / n as f64);
            Ok(group(&ls, ppmm, half, pixel_um))
        })
        .collect::<Result<_>>()?;

    // The print's extent starts at the centre, as FlashForge's files do.
    let mut extent = [0.0f64; 4];
    for e in groups.iter().filter_map(|g| g.extent) {
        extent = [
            extent[0].min(e[0]),
            extent[1].min(e[1]),
            extent[2].max(e[2]),
            extent[3].max(e[3]),
        ];
    }
    let top = goo.layers.last().map_or(0.0, |l| dec(l.def.z_mm));
    let text = |s: &str| xml_text(s.trim());
    let mut svg =
        String::with_capacity(1024 + groups.iter().map(|g| g.path.len() + 96).sum::<usize>());
    svg.push_str("<?xml version=\"1.0\" encoding=\"utf-8\"?>\n");
    svg.push_str("<svg version=\"1.1\" xmlns=\"http://www.w3.org/2000/svg\">\n");
    let _ = writeln!(
        svg,
        "<printparams machinename=\"{}\" materialname=\"{}\" layerheight=\"{}\" volume=\"{}\" \
         layercount=\"{n}\" lightintensity=\"1\" resolutionx=\"{w}\" resolutiony=\"{h}\" \
         displaywidth=\"{}\" displayheight=\"{}\" machinez=\"{}\">",
        text(&goo.header.printer_name.text()),
        text(&goo.header.profile_name.text()),
        num(dec(p.layer_thickness_mm)),
        num(f64::from(p.volume_mm3) / 1000.0),
        num(dec(p.platform_x_mm)),
        num(dec(p.platform_y_mm)),
        num(dec(p.platform_z_mm)),
    );
    let _ = writeln!(
        svg,
        "<projectiontime attachlayer=\"{}\" buildinlayer=\"{}\" attachtime=\"{}\" basetime=\"{}\" />",
        p.bottom_layers,
        p.transition_layers,
        num(dec(p.bottom_exposure_s)),
        num(dec(p.exposure_s)),
    );
    svg.push_str("<projectionadjust x=\"100\" y=\"100\" />\n");
    let _ = writeln!(
        svg,
        "<printrange minx=\"{}\" miny=\"{}\" minz=\"0\" maxx=\"{}\" maxy=\"{}\" maxz=\"{}\" />",
        num(extent[0]),
        num(extent[1]),
        num(extent[2]),
        num(extent[3]),
        num(top),
    );
    svg.push_str("</printparams>\n<g id=\"background\">\n</g>\n");
    for (i, g) in groups.iter().enumerate() {
        let _ = write!(
            svg,
            "<g id=\"layer-{i}\" area=\"{}\" perimeter=\"{}\"",
            num(g.area),
            num(g.perimeter)
        );
        if g.path.is_empty() {
            svg.push_str(" />\n");
        } else {
            let _ = write!(
                svg,
                ">\n<path d=\"{}\" style=\"fill:white\" fill-rule=\"evenodd\" />\n</g>\n",
                g.path
            );
        }
    }
    svg.push_str("</svg>\n");

    let previews: Vec<Vec<u8>> = PREVIEWS.iter().map(|&[pw, ph]| bmp(goo, pw, ph)).collect();
    let mut out =
        Vec::with_capacity(HEADER_LEN + previews.iter().map(Vec::len).sum::<usize>() + svg.len());
    let mut name = [0u8; 16];
    name[..MAGIC.len()].copy_from_slice(MAGIC);
    out.extend_from_slice(&name);
    let mut at = HEADER_LEN;
    for v in &previews {
        out.extend_from_slice(&(at as u32).to_le_bytes());
        at += v.len();
    }
    out.extend_from_slice(&(at as u32).to_le_bytes());
    for v in &previews {
        out.extend_from_slice(v);
    }
    out.extend_from_slice(svg.as_bytes());
    if u32::try_from(out.len()).is_err() {
        return Err(FormatError::BadValue {
            offset: 0,
            what: "file size",
            detail: format!("{} bytes; at most 4 GiB", out.len()),
        });
    }
    Ok(out)
}

fn group(ls: &[crate::outline::Loop], ppmm: [f64; 2], half: [f64; 2], pixel_um: f64) -> Group {
    let mut path = String::new();
    let mut extent: Option<[f64; 4]> = None;
    for l in ls {
        for (k, c) in l.iter().enumerate() {
            let x = round3(f64::from(c[0]) / ppmm[0] - half[0]);
            let y = round3(f64::from(c[1]) / ppmm[1] - half[1]);
            let e = extent.get_or_insert([x, y, x, y]);
            *e = [e[0].min(x), e[1].min(y), e[2].max(x), e[3].max(y)];
            if k == 0 {
                if !path.is_empty() {
                    path.push(' ');
                }
                let _ = write!(path, "M {} {} L", num(x), num(y));
            } else {
                let _ = write!(path, " {} {}", num(x), num(y));
            }
        }
        path.push_str(" Z");
    }
    let largest = ls.iter().filter(|l| area2(l) > 0).max_by_key(|l| area2(l));
    let (area, perimeter) = largest.map_or((0.0, 0.0), |l| {
        (
            (area2(l) as f64 / 2.0 / pixel_um).cbrt(),
            perimeter(l) as f64 / pixel_um,
        )
    });
    Group {
        path,
        area: round3(area),
        perimeter: round3(perimeter),
        extent,
    }
}

fn round3(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}

/// The GOO preview as a 24-bit BMP of `w` × `h` (rows a multiple of four
/// bytes long for both sizes used here).
fn bmp(goo: &GooV3File, w: usize, h: usize) -> Vec<u8> {
    let rgb = preview_rgb(goo, w, h);
    let data_len = w * h * 3;
    let mut b = Vec::with_capacity(54 + data_len);
    let le32 = |b: &mut Vec<u8>, v: u32| b.extend_from_slice(&v.to_le_bytes());
    b.extend_from_slice(b"BM");
    le32(&mut b, (54 + data_len) as u32);
    le32(&mut b, 0);
    le32(&mut b, 54); // pixel data offset
    le32(&mut b, 40); // info header size
    le32(&mut b, w as u32);
    le32(&mut b, h as u32);
    b.extend_from_slice(&1u16.to_le_bytes()); // planes
    b.extend_from_slice(&24u16.to_le_bytes()); // bits per pixel
    le32(&mut b, 0); // no compression
    le32(&mut b, data_len as u32);
    le32(&mut b, 3780); // 96 dpi across
    le32(&mut b, 3780); // and down
    le32(&mut b, 0);
    le32(&mut b, 0);
    for row in rgb.chunks(w * 3).rev() {
        for c in row.chunks(3) {
            b.extend_from_slice(&[c[2], c[1], c[0]]);
        }
    }
    b
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::zips::test_goo;
    use rs_core::PrinterProfile;

    fn u32_at(b: &[u8], at: usize) -> usize {
        u32::from_le_bytes(b[at..at + 4].try_into().unwrap()) as usize
    }

    #[test]
    fn svgx_files_hold_previews_settings_and_outlines() {
        // 100 µm pixels on a 2 × 1 mm screen.
        let printer = PrinterProfile::custom("FF", [20, 10], [100.0, 100.0], 50.0, [false; 2]);
        let mut a = vec![0u8; 200];
        for y in 2..6 {
            a[y * 20 + 4..y * 20 + 10].fill(255);
        }
        a[3 * 20 + 6] = 0; // a hole
        a[9 * 20 + 19] = 100; // too dim to print
        let goo = test_goo(&printer, vec![a, vec![0; 200]]);
        let d = svgx(&goo, &|_| ()).unwrap();
        assert_eq!(&d[..16], b"DLP-II 1.1\n\0\0\0\0\0");
        let (p1, p2, doc) = (u32_at(&d, 16), u32_at(&d, 20), u32_at(&d, 24));
        assert_eq!(p1, 28);
        assert_eq!(&d[p1..p1 + 2], b"BM");
        assert_eq!([u32_at(&d, p1 + 18), u32_at(&d, p1 + 22)], [128, 128]);
        assert_eq!(p2, p1 + 54 + 128 * 128 * 3);
        assert_eq!([u32_at(&d, p2 + 18), u32_at(&d, p2 + 22)], [200, 240]);
        assert_eq!(doc, p2 + 54 + 200 * 240 * 3);
        let svg = std::str::from_utf8(&d[doc..]).unwrap();
        assert!(svg.contains("layercount=\"2\""), "{svg}");
        assert!(
            svg.contains("resolutionx=\"20\" resolutiony=\"10\""),
            "{svg}"
        );
        assert!(
            svg.contains("displaywidth=\"2\" displayheight=\"1\""),
            "{svg}"
        );
        // The block runs from x 0.4 to 1.0 mm and y 0.2 to 0.6 mm, so -0.6
        // to 0 and -0.3 to 0.1 from the centre; the hole is its own loop.
        assert!(
            svg.contains(
                "<g id=\"layer-0\" area=\"0.621\" perimeter=\"0.2\">\n<path d=\"M 0 -0.3 L 0 0.1 -0.6 0.1 -0.6 -0.3 Z M -0.4 -0.1 L -0.3 -0.1 -0.3 -0.2 -0.4 -0.2 Z\""
            ),
            "{svg}"
        );
        assert!(
            svg.contains("<g id=\"layer-1\" area=\"0\" perimeter=\"0\" />"),
            "{svg}"
        );
        assert!(
            svg.contains("minx=\"-0.6\" miny=\"-0.3\" minz=\"0\" maxx=\"0\" maxy=\"0.1\""),
            "{svg}"
        );
        assert!(svg.ends_with("</svg>\n"));
    }
}
