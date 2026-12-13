//! Print files other than GOO, made from a sliced GOO file's layers: a zip
//! of PNG layer images with the settings (for any printer or tool that
//! takes images), and the Prusa SL1 / SL1S archive.

use crate::goo::rle;
use crate::goo::v3::{BIG_PREVIEW_SIDE, GooV3File, rgb565_to_rgb};
use crate::{FormatError, Result};
use rayon::prelude::*;

/// zlib level for layer images: fast, they are mostly long runs.
const LAYER_LEVEL: u8 = 1;

fn zip_err(e: impl std::fmt::Display) -> FormatError {
    FormatError::Io(e.to_string())
}

/// Each layer as 8-bit grey, row by row, as the printer's screen shows it.
pub(crate) fn layer_pixels(goo: &GooV3File, i: usize) -> Result<Vec<u8>> {
    let p = &goo.params;
    let n = usize::from(p.resolution_x) * usize::from(p.resolution_y);
    rle::decode(&goo.layers[i].data, n).map_err(|e| FormatError::Layer {
        layer: i,
        detail: e.to_string(),
    })
}

/// One layer as runs of equal pixels, row by row as the screen shows it
/// (the GOO file's own order), without laying the image out in memory.
pub(crate) fn layer_runs(goo: &GooV3File, i: usize) -> Result<Vec<rle::Run>> {
    let p = &goo.params;
    let bad = |detail: String| FormatError::Layer { layer: i, detail };
    let runs = rle::decode_runs(&goo.layers[i].data).map_err(|e| bad(e.to_string()))?;
    let want = u64::from(p.resolution_x) * u64::from(p.resolution_y);
    let found: u64 = runs.iter().map(|r| u64::from(r.length)).sum();
    if found != want {
        return Err(bad(format!("{found} pixels, expected {want}")));
    }
    Ok(runs)
}

/// One layer read column by column, each column top to bottom: the GOO
/// image transposed, as Chitu and Makerbase files hold it. No run reaches
/// from one column into the next. Only the part of the screen with light
/// in it is laid out in memory, so a small model on a large screen costs
/// little.
pub(crate) fn layer_column_runs(goo: &GooV3File, i: usize) -> Result<Vec<rle::Run>> {
    let (w, h) = (
        usize::from(goo.params.resolution_x),
        usize::from(goo.params.resolution_y),
    );
    let runs = layer_runs(goo, i)?;
    // Each lit run as (row, first column, last column) pieces.
    let pieces = |f: &mut dyn FnMut(usize, usize, usize, u8)| {
        let mut at = 0usize;
        for r in &runs {
            let n = r.length as usize;
            if r.value != 0 {
                let (mut p, end) = (at, at + n);
                while p < end {
                    let (y, x) = (p / w, p % w);
                    let last = (x + (end - p)).min(w) - 1;
                    f(y, x, last, r.value);
                    p += last + 1 - x;
                }
            }
            at += n;
        }
    };
    let (mut x0, mut x1, mut y0, mut y1) = (usize::MAX, 0, usize::MAX, 0);
    pieces(&mut |y, a, b, _| {
        (x0, x1, y0, y1) = (x0.min(a), x1.max(b), y0.min(y), y1.max(y));
    });
    let column = |v: u8, n: usize| rle::Run {
        value: v,
        length: n as u32,
    };
    if x0 == usize::MAX {
        return Ok(vec![column(0, h); w]);
    }
    // The lit window, transposed: column x, row y at (x - x0) * bh + y - y0.
    let bh = y1 + 1 - y0;
    let mut window = vec![0u8; (x1 + 1 - x0) * bh];
    pieces(&mut |y, a, b, v| {
        for x in a..=b {
            window[(x - x0) * bh + y - y0] = v;
        }
    });
    let mut out = Vec::with_capacity(w + 2 * (x1 + 1 - x0));
    for x in 0..w {
        if !(x0..=x1).contains(&x) {
            out.push(column(0, h));
            continue;
        }
        let start = out.len();
        let mut push = |v: u8, n: usize| match out[start..].last_mut() {
            Some(last) if last.value == v => last.length += n as u32,
            _ if n > 0 => out.push(column(v, n)),
            _ => {}
        };
        push(0, y0);
        for run in window[(x - x0) * bh..][..bh].chunk_by(|a, b| a == b) {
            push(run[0], run.len());
        }
        push(0, h - 1 - y1);
    }
    Ok(out)
}

/// The pieces of each column of [`layer_column_runs`] whose pixels have
/// one `key(pixel)` other than 0, as `(column, first row, last row, key)`,
/// column by column, top to bottom.
pub(crate) fn column_pieces(
    runs: &[rle::Run],
    h: usize,
    key: impl Fn(u8) -> u8,
) -> Vec<(usize, usize, usize, u8)> {
    let mut out: Vec<(usize, usize, usize, u8)> = Vec::new();
    let mut at = 0usize;
    for r in runs {
        let n = r.length as usize;
        let k = key(r.value);
        if n > 0 && k != 0 {
            let (x, y0) = (at / h.max(1), at % h.max(1));
            let y1 = y0 + n - 1;
            match out.last_mut() {
                Some((lx, _, ly1, lk)) if *lx == x && *lk == k && *ly1 + 1 == y0 => *ly1 = y1,
                _ => out.push((x, y0, y1, k)),
            }
        }
        at += n;
    }
    out
}

/// `runs` with each pixel taken as `key(pixel)`, neighbouring runs of one
/// key joined: what a run-length format with fewer greys stores.
pub(crate) fn keyed_runs(runs: &[rle::Run], key: impl Fn(u8) -> u8) -> Vec<(u8, u64)> {
    let mut out: Vec<(u8, u64)> = Vec::new();
    for r in runs.iter().filter(|r| r.length > 0) {
        let k = key(r.value);
        match out.last_mut() {
            Some((last, n)) if *last == k => *n += u64::from(r.length),
            _ => out.push((k, u64::from(r.length))),
        }
    }
    out
}

/// Every layer as a PNG, made on all cores; `progress` hears 0..=1.
pub(crate) fn layer_pngs(goo: &GooV3File, progress: &(dyn Fn(f64) + Sync)) -> Result<Vec<Vec<u8>>> {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let (w, h) = (
        u32::from(goo.params.resolution_x),
        u32::from(goo.params.resolution_y),
    );
    let n = goo.layers.len();
    let done = AtomicUsize::new(0);
    (0..n)
        .into_par_iter()
        .map(|i| {
            let png = crate::png::encode_grey_runs(w, h, &layer_runs(goo, i)?, LAYER_LEVEL);
            let k = done.fetch_add(1, Ordering::Relaxed) + 1;
            progress(k as f64 / n.max(1) as f64);
            Ok(png)
        })
        .collect()
}

/// Every layer as a PNG with what `measure` makes of its pixels.
pub(crate) fn layer_pngs_with<T: Send>(
    goo: &GooV3File,
    progress: &(dyn Fn(f64) + Sync),
    measure: impl Fn(&[u8]) -> T + Sync,
) -> Result<Vec<(Vec<u8>, T)>> {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let (w, h) = (
        u32::from(goo.params.resolution_x),
        u32::from(goo.params.resolution_y),
    );
    let n = goo.layers.len();
    let done = AtomicUsize::new(0);
    (0..n)
        .into_par_iter()
        .map(|i| {
            let pixels = layer_pixels(goo, i)?;
            let png = crate::png::encode_grey(w, h, &pixels, LAYER_LEVEL);
            let k = done.fetch_add(1, Ordering::Relaxed) + 1;
            progress(k as f64 / n.max(1) as f64);
            Ok((png, measure(&pixels)))
        })
        .collect()
}

/// Anti-aliasing levels for formats that store them: 1 for black-and-white
/// layers; with grey pixels, the GOO file's
/// anti-aliasing level when it is 2, 4, 8 or 16, else 8.
pub fn anti_aliasing_levels(goo: &GooV3File) -> Result<u32> {
    let grey = goo
        .layers
        .par_iter()
        .enumerate()
        .map(|(i, l)| {
            let runs = rle::decode_runs(&l.data).map_err(|e| FormatError::Layer {
                layer: i,
                detail: e.to_string(),
            })?;
            Ok(runs.iter().any(|r| r.value != 0 && r.value != 255))
        })
        .collect::<Result<Vec<bool>>>()?
        .contains(&true);
    let level = u32::from(goo.header.anti_aliasing_level);
    Ok(match (grey, level) {
        (false, _) => 1,
        (true, 2 | 4 | 8 | 16) => level,
        (true, _) => 8,
    })
}

pub(crate) fn preview_png(goo: &GooV3File) -> Vec<u8> {
    let side = BIG_PREVIEW_SIDE as u32;
    crate::png::encode_rgb(side, side, &rgb565_to_rgb(&goo.big_preview), 6)
}

/// The settings a GOO file holds, as `key = value` lines.
pub fn settings_text(goo: &GooV3File) -> String {
    let p = &goo.params;
    let h = &goo.header;
    let mut s = String::new();
    let mut line = |k: &str, v: String| {
        s.push_str(k);
        s.push_str(" = ");
        s.push_str(&v);
        s.push('\n');
    };
    line("printer", h.printer_name.text());
    line(
        "resolution",
        format!("{} x {}", p.resolution_x, p.resolution_y),
    );
    line(
        "printable_area_mm",
        format!(
            "{} x {} x {}",
            p.platform_x_mm, p.platform_y_mm, p.platform_z_mm
        ),
    );
    line("layers", p.layer_count.to_string());
    line("layer_height_mm", p.layer_thickness_mm.to_string());
    line("bottom_layers", p.bottom_layers.to_string());
    line("transition_layers", p.transition_layers.to_string());
    line("bottom_exposure_s", p.bottom_exposure_s.to_string());
    line("exposure_s", p.exposure_s.to_string());
    line("light_off_delay_s", p.light_off_delay_s.to_string());
    let (bottom, normal) = (p.bottom_one_stage(), p.one_stage());
    line("bottom_lift_mm", bottom.lift_mm.to_string());
    line(
        "bottom_lift_speed_mm_min",
        bottom.lift_speed_mm_min.to_string(),
    );
    line("lift_mm", normal.lift_mm.to_string());
    line("lift_speed_mm_min", normal.lift_speed_mm_min.to_string());
    line(
        "retract_speed_mm_min",
        p.shared_retract_speed_mm_min().to_string(),
    );
    line("bottom_light_pwm", p.bottom_pwm.to_string());
    line("light_pwm", p.pwm.to_string());
    line("print_time_s", p.print_time_s.to_string());
    line("volume_ml", format!("{:.3}", p.volume_mm3 / 1000.0));
    s
}

/// A zip of `layers/00001.png` …, `preview.png` and `settings.ini`.
pub fn png_zip(goo: &GooV3File, progress: &(dyn Fn(f64) + Sync)) -> Result<Vec<u8>> {
    let mut z = rs_mesh::zip::ZipWriter::new();
    z.add("settings.ini", settings_text(goo).as_bytes(), true)
        .map_err(zip_err)?;
    z.add("preview.png", &preview_png(goo), false)
        .map_err(zip_err)?;
    for (i, png) in layer_pngs(goo, progress)?.iter().enumerate() {
        z.add(&format!("layers/{:05}.png", i + 1), png, false)
            .map_err(zip_err)?;
    }
    z.finish().map_err(zip_err)
}

/// Prusa printers an SL1 archive can be made for, by screen size.
pub const SL1_MODELS: &[(&str, u16, u16)] = &[("SL1", 1440, 2560), ("SL1S", 1620, 2560)];

/// The SL1 model whose screen is the GOO file's, if any.
pub fn sl1_model(goo: &GooV3File) -> Option<&'static str> {
    let p = &goo.params;
    SL1_MODELS
        .iter()
        .find(|m| (m.1, m.2) == (p.resolution_x, p.resolution_y))
        .map(|m| m.0)
}

/// A Prusa SL1 / SL1S archive: `config.ini`, one PNG per layer named after
/// the job (`job00000.png` …) and a thumbnail. The file must have been
/// sliced for an SL1 or SL1S screen. Like PrusaSlicer, it counts the
/// layers lighting more than `tilt.area_fill_pct` of the screen as slow
/// (large) ones and names the tilt speed the resin asks for.
pub fn sl1(
    goo: &GooV3File,
    job: &str,
    tilt: &rs_core::Sl1Tilt,
    progress: &(dyn Fn(f64) + Sync),
) -> Result<Vec<u8>> {
    let p = &goo.params;
    let model = sl1_model(goo).ok_or_else(|| FormatError::BadValue {
        offset: 0,
        what: "screen",
        detail: format!(
            "{} x {} is not an SL1 or SL1S screen; choose that printer and slice again",
            p.resolution_x, p.resolution_y
        ),
    })?;
    let job: String = job
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
        .take(40)
        .collect();
    let job = if job.is_empty() { "print".into() } else { job };
    // Lit share of each layer: grey pixels count by their light.
    let layers = layer_pngs_with(goo, progress, |px| {
        px.iter().map(|&v| u64::from(v)).sum::<u64>() as f64 / (255.0 * px.len().max(1) as f64)
    })?;
    let slow = layers
        .iter()
        .filter(|(_, lit)| *lit * 100.0 > tilt.area_fill_pct)
        .count();
    // The printer lights only the first layer for the first exposure and
    // fades to the normal one over `numFade` layers (PrusaSlicer's
    // "faded layers"): fading over the rest of the bottom and the
    // transition reaches the normal exposure where this slice does.
    let fade = (p.bottom_layers + u32::from(p.transition_layers)).saturating_sub(1);
    let profile = match tilt.speed {
        rs_core::TiltSpeed::Fast => 0,
        rs_core::TiltSpeed::Slow => 1,
        rs_core::TiltSpeed::HighViscosity => 2,
    };
    let config = format!(
        "action = print\n\
         jobDir = {job}\n\
         expTime = {}\n\
         expTimeFirst = {}\n\
         layerHeight = {}\n\
         expUserProfile = {profile}\n\
         numFade = {}\n\
         numFast = {}\n\
         numSlow = {slow}\n\
         materialName = {}\n\
         printTime = {}\n\
         usedMaterial = {:.3}\n\
         printerModel = {model}\n\
         printerProfile = Original Prusa {model}\n\
         printerVariant = default\n\
         prusaSlicerVersion = {} {}\n\
         fileCreationTimestamp = {}\n",
        p.exposure_s,
        p.bottom_exposure_s,
        p.layer_thickness_mm,
        fade,
        layers.len() - slow,
        goo.header.profile_name.text().trim(),
        p.print_time_s,
        p.volume_mm3 / 1000.0,
        goo.header.software_name.text(),
        goo.header.software_version.text(),
        goo.header.file_time.text(),
    );
    let side = BIG_PREVIEW_SIDE;
    let mut z = rs_mesh::zip::ZipWriter::new();
    z.add("config.ini", config.as_bytes(), true)
        .map_err(zip_err)?;
    z.add(
        &format!("thumbnail/thumbnail{side}x{side}.png"),
        &preview_png(goo),
        false,
    )
    .map_err(zip_err)?;
    for (i, (png, _)) in layers.iter().enumerate() {
        z.add(&format!("{job}{i:05}.png"), png, false)
            .map_err(zip_err)?;
    }
    z.finish().map_err(zip_err)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::goo::v3::{
        BIG_PREVIEW_LEN, HeaderV3, LayerDefV3, LayerV3, ParamsV3, PrintTotals, SMALL_PREVIEW_LEN,
    };
    use rs_core::PrinterProfile;

    /// A file of `layers` layers for `printer`, layer k lighting its first
    /// k + 1 pixels.
    fn file(printer: &PrinterProfile, layers: u32) -> GooV3File {
        let resin = rs_core::fixtures::abs_like_v3_black_50um();
        let planned = rs_core::plan_layer_count(&resin, layers);
        let params = rs_core::layer_params(printer, &resin, &planned);
        let n = printer.pixel_count();
        GooV3File {
            header: HeaderV3::from_profiles(
                "OffGrid Slicer",
                "0.1.0",
                "2026-12-05",
                printer,
                &resin,
            ),
            small_preview: vec![0; SMALL_PREVIEW_LEN],
            big_preview: vec![0xFF; BIG_PREVIEW_LEN],
            params: ParamsV3::from_profiles(
                printer,
                &resin,
                PrintTotals {
                    layer_count: layers,
                    print_time_s: 60,
                    volume_mm3: 1000.0,
                },
            ),
            layers: params
                .iter()
                .enumerate()
                .map(|(k, p)| {
                    let mut px = vec![0u8; n];
                    px[..=k].fill(255);
                    LayerV3 {
                        def: LayerDefV3::from_layer(p),
                        data: rle::encode(&px, rle::EncodeOptions::default()).data,
                    }
                })
                .collect(),
        }
    }

    #[test]
    fn layers_read_column_by_column_are_the_transposed_image() {
        // 7 × 5 screens: nothing lit, a grey blob in the middle, lit runs
        // reaching over row ends, and the whole screen lit.
        let printer = PrinterProfile::custom("Tiny", [7, 5], [50.0, 50.0], 10.0, [false; 2]);
        let (w, h) = (7, 5);
        let mut blob = vec![0u8; w * h];
        for (y, x, v) in [
            (1, 2, 90),
            (1, 3, 90),
            (2, 2, 200),
            (2, 3, 255),
            (3, 4, 255),
        ] {
            blob[y * w + x] = v;
        }
        let mut wrap = vec![0u8; w * h];
        wrap[5..16].fill(255);
        wrap[30..].fill(17);
        let layers = vec![vec![0; w * h], blob, wrap, vec![255; w * h]];
        let goo = crate::zips::test_goo(&printer, layers.clone());
        for (i, px) in layers.iter().enumerate() {
            let runs = layer_column_runs(&goo, i).unwrap();
            let mut got = Vec::new();
            for r in &runs {
                got.extend(std::iter::repeat_n(r.value, r.length as usize));
            }
            let want: Vec<u8> = (0..w)
                .flat_map(|x| (0..h).map(move |y| px[y * w + x]))
                .collect();
            assert_eq!(got, want, "layer {i}");
            // No run reaches from one column into the next.
            let mut at = 0;
            for r in &runs {
                let n = r.length as usize;
                assert!(
                    n > 0 && at / h == (at + n - 1) / h,
                    "layer {i}: run at {at}"
                );
                at += n;
            }
            // Row by row, the runs are the image itself.
            let rows = layer_runs(&goo, i).unwrap();
            let mut got = Vec::new();
            for r in &rows {
                got.extend(std::iter::repeat_n(r.value, r.length as usize));
            }
            assert_eq!(&got, px, "layer {i} by rows");
        }
        // Pieces of one key down each column, with their rows.
        let runs = layer_column_runs(&goo, 1).unwrap();
        assert_eq!(
            column_pieces(&runs, h, |p| u8::from(p >= 128)),
            [(2, 2, 2, 1), (3, 2, 2, 1), (4, 3, 3, 1)]
        );
        assert_eq!(
            column_pieces(&runs, h, |p| p),
            [
                (2, 1, 1, 90),
                (2, 2, 2, 200),
                (3, 1, 1, 90),
                (3, 2, 2, 255),
                (4, 3, 3, 255)
            ]
        );
        // Neighbouring runs of one key are joined.
        let joined = keyed_runs(&runs, |p| u8::from(p > 0));
        assert_eq!(joined.iter().map(|r| r.1).sum::<u64>(), (w * h) as u64);
        assert!(joined.windows(2).all(|p| p[0].0 != p[1].0));
    }

    fn grey_of(png: &[u8]) -> Vec<u8> {
        let at = png.windows(4).position(|w| w == b"IDAT").unwrap();
        let len = u32::from_be_bytes(png[at - 4..at].try_into().unwrap()) as usize;
        miniz_oxide::inflate::decompress_to_vec_zlib(&png[at + 4..at + 4 + len]).unwrap()
    }

    #[test]
    fn png_zip_holds_every_layer_and_the_settings() {
        let printer = PrinterProfile::custom("Tiny", [8, 4], [50.0, 50.0], 10.0, [false, false]);
        let goo = file(&printer, 3);
        // Layers finish in any order: the highest fraction heard is 1.
        let done = std::sync::Mutex::new(0.0f64);
        let bytes = png_zip(&goo, &|f| {
            let mut d = done.lock().unwrap();
            *d = d.max(f);
        })
        .unwrap();
        assert_eq!(*done.lock().unwrap(), 1.0);
        let z = rs_mesh::zip::ZipArchive::parse(&bytes).unwrap();
        let settings = String::from_utf8(z.read("settings.ini").unwrap()).unwrap();
        assert!(settings.contains("layers = 3") && settings.contains("resolution = 8 x 4"));
        assert!(z.find("preview.png").is_some());
        let third = grey_of(&z.read("layers/00003.png").unwrap());
        // Row 0: filter byte, then 3 lit pixels of 8.
        assert_eq!(&third[..9], &[0, 255, 255, 255, 0, 0, 0, 0, 0]);
        assert!(z.find("layers/00004.png").is_none());
    }

    #[test]
    fn sl1_archive_for_an_sl1_screen_only() {
        let prusa = PrinterProfile::from_pixel_pitch(
            "Original Prusa SL1",
            "sl1",
            [1440, 2560],
            [68.04, 120.96, 150.0],
            [true, false],
            true,
        );
        let goo = file(&prusa, 2);
        let config_of = |bytes: &[u8]| {
            let z = rs_mesh::zip::ZipArchive::parse(bytes).unwrap();
            String::from_utf8(z.read("config.ini").unwrap()).unwrap()
        };
        let bytes = sl1(&goo, "my part!", &rs_core::Sl1Tilt::default(), &|_| {}).unwrap();
        let z = rs_mesh::zip::ZipArchive::parse(&bytes).unwrap();
        let config = config_of(&bytes);
        assert!(config.contains("printerModel = SL1\n"), "{config}");
        assert!(config.contains("jobDir = mypart\n"), "{config}");
        assert!(config.contains("numFast = 2\nnumSlow = 0\n"), "{config}");
        assert!(config.contains("expUserProfile = 0\n"), "{config}");
        // Layer 1 lights 2 of 1440 × 2560 pixels, layer 0 one: a fill
        // share between them makes layer 1 large, a slow tilt.
        let tilt = rs_core::Sl1Tilt {
            speed: rs_core::TiltSpeed::HighViscosity,
            area_fill_pct: 1.5 * 100.0 / (1440.0 * 2560.0),
        };
        let config = config_of(&sl1(&goo, "p", &tilt, &|_| {}).unwrap());
        assert!(config.contains("numFast = 1\nnumSlow = 1\n"), "{config}");
        assert!(config.contains("expUserProfile = 2\n"), "{config}");
        assert!(z.find("mypart00000.png").is_some() && z.find("mypart00001.png").is_some());
        assert!(z.find("thumbnail/thumbnail290x290.png").is_some());
        let other = file(
            &PrinterProfile::custom("Tiny", [8, 4], [50.0, 50.0], 10.0, [false, false]),
            1,
        );
        assert!(sl1(&other, "x", &rs_core::Sl1Tilt::default(), &|_| {}).is_err());
    }
}
