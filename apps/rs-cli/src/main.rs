//! `rs` — OffGrid Slicer command-line tool.

mod camera_cmd;
mod compare_cmd;
mod islands_cmd;
mod printer_cmd;
mod slice_cmd;

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Instant;

use rs_formats::goo::rle;
use rs_formats::goo::v3::{self, GooV3File};

const USAGE: &str = "\
Usage:
  rs inspect  FILE.goo                    Show the file's settings and layer sizes
  rs verify   FILE.goo                    Decode every layer and check the file re-writes identically
  rs roundtrip IN.goo OUT.goo             Read a file and write it back out
  rs layer    FILE.goo N OUT.pgm [SCALE]  Save layer N (0-based) as a greyscale image,
                                          optionally shrunk SCALE times (default 1)
  rs preview  FILE.goo OUT.ppm [small]    Save the large (or small) preview picture
  rs lowdetail MODEL OUT.obj [TRIANGLES [TEXTURE_PX]]
                                          Simplify a model (default 2000 triangles) and bake
                                          a normal map (default 2048 px): OBJ + MTL + PNG
";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    let result = match refs.as_slice() {
        ["inspect", file] => inspect(Path::new(file)),
        ["verify", file] => verify(Path::new(file)),
        ["roundtrip", input, output] => roundtrip(Path::new(input), Path::new(output)),
        ["layer", file, n, out] => layer(Path::new(file), n, Path::new(out), "1"),
        ["layer", file, n, out, scale] => layer(Path::new(file), n, Path::new(out), scale),
        ["preview", file, out] => preview(Path::new(file), Path::new(out), false),
        ["preview", file, out, "small"] => preview(Path::new(file), Path::new(out), true),
        ["lowdetail", model, out, rest @ ..] => low_detail(Path::new(model), Path::new(out), rest),
        [cmd, ..]
            if matches!(
                *cmd,
                "printers"
                    | "status"
                    | "files"
                    | "history"
                    | "upload"
                    | "start"
                    | "pause"
                    | "resume"
                    | "stop"
            ) =>
        {
            printer_cmd::run(&refs)
        }
        ["camera", rest @ ..] => camera_cmd::run(rest),
        ["islands", file] => islands_cmd::run(Path::new(file), 10),
        ["islands", file, n] => n
            .parse()
            .map_err(|_| USAGE.to_string())
            .and_then(|n| islands_cmd::run(Path::new(file), n)),
        ["compare", a, b, rest @ ..] => compare_cmd::parse_args(rest)
            .and_then(|o| compare_cmd::compare(Path::new(a), Path::new(b), &o)),
        ["check", model] => slice_cmd::check(Path::new(model)),
        ["slice", model, out, rest @ ..] => slice_cmd::SliceArgs::parse(rest)
            .and_then(|a| slice_cmd::run(Path::new(model), Path::new(out), &a)),
        ["profiles"] => slice_cmd::profiles(),
        ["profile-save", kind, n, out] => slice_cmd::profile_save(kind, n, Path::new(out)),
        ["resin-from", file, out] => slice_cmd::resin_from(Path::new(file), Path::new(out)),
        ["resin-proven", file] => slice_cmd::resin_proven(Path::new(file), None),
        ["resin-proven", file, print] => slice_cmd::resin_proven(Path::new(file), Some(print)),
        _ => Err(format!(
            "{USAGE}{}{}{}{}{}\n\n{}\n\n{}",
            slice_cmd::USAGE,
            slice_cmd::CHECK_USAGE,
            slice_cmd::PROFILES_USAGE,
            compare_cmd::USAGE,
            islands_cmd::USAGE,
            printer_cmd::USAGE,
            camera_cmd::USAGE
        )),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

fn load(path: &Path) -> Result<(Vec<u8>, GooV3File), String> {
    let bytes = std::fs::read(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    let file = GooV3File::parse(&bytes)
        .map_err(|e| format!("{}: not a valid GOO V3 file: {e}", path.display()))?;
    Ok((bytes, file))
}

fn threads() -> usize {
    std::thread::available_parallelism().map_or(1, usize::from)
}

fn inspect(path: &Path) -> Result<(), String> {
    let (bytes, f) = load(path)?;
    let h = &f.header;
    let p = &f.params;
    println!("file           {} ({} bytes)", path.display(), bytes.len());
    println!(
        "written by     {} {} at {}",
        h.software_name.text(),
        h.software_version.text(),
        h.file_time.text()
    );
    println!("printer        {}", h.printer_name.text());
    println!("profile        {}", h.profile_name.text().trim_end());
    println!(
        "resolution     {} x {}  mirror x={} y={}",
        p.resolution_x, p.resolution_y, p.mirror_x, p.mirror_y
    );
    println!(
        "platform       {} x {} x {} mm",
        p.platform_x_mm, p.platform_y_mm, p.platform_z_mm
    );
    println!(
        "layers         {} at {} mm ({} bottom, {} transition)",
        p.layer_count, p.layer_thickness_mm, p.bottom_layers, p.transition_layers
    );
    println!(
        "exposure       bottom {} s, normal {} s, light-off {} s",
        p.bottom_exposure_s, p.exposure_s, p.light_off_delay_s
    );
    println!(
        "waits          bottom {}/{}/{} s, normal {}/{}/{} s (before lift / after lift / after retract)",
        p.bottom_wait_before_lift_s,
        p.bottom_wait_after_lift_s,
        p.bottom_wait_after_retract_s,
        p.wait_before_lift_s,
        p.wait_after_lift_s,
        p.wait_after_retract_s
    );
    println!(
        "lift/retract   bottom {}@{} / {}@{}, normal {}@{} / {}@{} (mm@mm/min)",
        p.bottom_lift_mm,
        p.bottom_lift_speed_mm_min,
        p.bottom_retract_mm,
        p.bottom_retract_speed_mm_min,
        p.lift_mm,
        p.lift_speed_mm_min,
        p.retract_mm,
        p.retract_speed_mm_min
    );
    println!(
        "light          bottom PWM {}, normal PWM {}",
        p.bottom_pwm, p.pwm
    );
    let t = p.print_time_s;
    println!(
        "print time     {}h {:02}m {:02}s",
        t / 3600,
        t / 60 % 60,
        t % 60
    );
    println!(
        "volume         {:.2} ml  price {} {}",
        p.volume_mm3 / 1000.0,
        p.price,
        p.currency.text()
    );
    if let (Some(first), Some(last)) = (f.layers.first(), f.layers.last()) {
        let sizes: Vec<usize> = f.layers.iter().map(|l| l.data.len()).collect();
        let largest = sizes
            .iter()
            .enumerate()
            .max_by_key(|(_, s)| **s)
            .map(|(i, s)| (i, *s))
            .unwrap_or_default();
        println!("z range        {} .. {} mm", first.def.z_mm, last.def.z_mm);
        println!(
            "layer data     {} bytes total, largest layer {} ({} bytes)",
            sizes.iter().sum::<usize>(),
            largest.0,
            largest.1
        );
    }
    Ok(())
}

fn verify(path: &Path) -> Result<(), String> {
    let t0 = Instant::now();
    let (bytes, f) = load(path)?;
    let t_parse = t0.elapsed();

    let t1 = Instant::now();
    let lit = f
        .check_layers(threads())
        .map_err(|e| format!("{}: {e}", path.display()))?;
    let t_layers = t1.elapsed();

    let t2 = Instant::now();
    let rewritten = f.to_bytes();
    let t_write = t2.elapsed();

    let mut problems = Vec::new();
    if rewritten != bytes {
        let at = rewritten
            .iter()
            .zip(&bytes)
            .position(|(a, b)| a != b)
            .unwrap_or(rewritten.len().min(bytes.len()));
        problems.push(format!(
            "re-written file differs from the original at byte {at}"
        ));
    }
    let printer_area = f64::from(f.params.platform_x_mm) / f64::from(f.params.resolution_x)
        * (f64::from(f.params.platform_y_mm) / f64::from(f.params.resolution_y));
    let volume = f.volume_mm3(&lit, printer_area);
    let stored = f64::from(f.params.volume_mm3);
    let volume_note = if (volume - stored).abs() <= stored.abs() * 1e-4 + 0.01 {
        "matches"
    } else {
        "DIFFERS"
    };

    println!(
        "layers decoded  {} (each {} pixels), all re-encode to identical bytes",
        lit.len(),
        f.pixel_count()
    );
    println!(
        "lit pixels      {} total, busiest layer {}",
        lit.iter().sum::<u64>(),
        lit.iter().max().copied().unwrap_or(0)
    );
    println!(
        "volume          {volume:.2} mm3 from pixels, file says {stored:.2} mm3 ({volume_note})"
    );
    println!(
        "round trip      {}",
        if rewritten == bytes {
            "re-written file is byte-identical"
        } else {
            "re-written file differs"
        }
    );
    println!(
        "timing          parse {:.1} ms, layers {:.1} ms on {} threads, write {:.1} ms",
        t_parse.as_secs_f64() * 1e3,
        t_layers.as_secs_f64() * 1e3,
        threads(),
        t_write.as_secs_f64() * 1e3
    );
    if volume_note == "DIFFERS" {
        problems.push("volume from pixels does not match the stored volume".into());
    }
    if problems.is_empty() {
        Ok(())
    } else {
        Err(problems.join("\n"))
    }
}

fn roundtrip(input: &Path, output: &Path) -> Result<(), String> {
    let (bytes, f) = load(input)?;
    let out = f.to_bytes();
    write_new(output, &out)?;
    println!(
        "wrote {} ({} bytes, {})",
        output.display(),
        out.len(),
        if out == bytes {
            "identical to the input"
        } else {
            "differs from the input"
        }
    );
    Ok(())
}

fn layer(path: &Path, n: &str, out: &Path, scale: &str) -> Result<(), String> {
    let (_, f) = load(path)?;
    let n: usize = n
        .parse()
        .map_err(|_| format!("layer number must be a whole number, got {n:?}"))?;
    let scale: usize = scale
        .parse()
        .ok()
        .filter(|s| *s >= 1)
        .ok_or_else(|| format!("scale must be 1 or more, got {scale:?}"))?;
    let l = f.layers.get(n).ok_or_else(|| {
        format!(
            "layer {n} does not exist; the file has {} layers",
            f.layers.len()
        )
    })?;
    let raster = rle::decode(&l.data, f.pixel_count()).map_err(|e| format!("layer {n}: {e}"))?;
    let (w, h) = (
        usize::from(f.params.resolution_x),
        usize::from(f.params.resolution_y),
    );
    let (sw, sh) = (w.div_ceil(scale), h.div_ceil(scale));
    let mut img = vec![0u8; sw * sh];
    // Keep the brightest pixel of each block so thin features stay visible.
    for y in 0..h {
        let row = &raster[y * w..(y + 1) * w];
        let dst = &mut img[(y / scale) * sw..(y / scale + 1) * sw];
        for (x, &v) in row.iter().enumerate() {
            let d = &mut dst[x / scale];
            *d = (*d).max(v);
        }
    }
    let mut pgm = format!("P5\n{sw} {sh}\n255\n").into_bytes();
    pgm.extend_from_slice(&img);
    write_new(out, &pgm)?;
    println!(
        "wrote {} ({sw} x {sh}, layer {n} at z = {} mm)",
        out.display(),
        l.def.z_mm
    );
    Ok(())
}

fn preview(path: &Path, out: &Path, small: bool) -> Result<(), String> {
    let (_, f) = load(path)?;
    let (side, px) = if small {
        (v3::SMALL_PREVIEW_SIDE, &f.small_preview)
    } else {
        (v3::BIG_PREVIEW_SIDE, &f.big_preview)
    };
    let mut ppm = format!("P6\n{side} {side}\n255\n").into_bytes();
    ppm.extend_from_slice(&v3::rgb565_to_rgb(px));
    write_new(out, &ppm)?;
    println!("wrote {} ({side} x {side})", out.display());
    Ok(())
}

/// Write a file, refusing to overwrite an existing one.
fn write_new(path: &Path, data: &[u8]) -> Result<(), String> {
    use std::io::Write;
    let p = PathBuf::from(path);
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&p)
        .map_err(|e| format!("cannot create {}: {e}", p.display()))?;
    file.write_all(data)
        .map_err(|e| format!("cannot write {}: {e}", p.display()))
}

fn low_detail(model: &Path, out: &Path, rest: &[&str]) -> Result<(), String> {
    let num = |i: usize, default: u32| -> Result<u32, String> {
        rest.get(i)
            .map(|s| {
                s.parse::<u32>()
                    .map_err(|_| format!("not a whole number: {s}"))
            })
            .unwrap_or(Ok(default))
    };
    let target = num(0, 2000)? as usize;
    let size = num(1, 2048)?;
    let t0 = std::time::Instant::now();
    let objs = rs_mesh::load_model(model).map_err(|e| format!("{}: {e}", model.display()))?;
    let mut high = rs_mesh::Mesh::new(Vec::new(), Vec::new());
    for o in objs {
        let m = o.mesh.transformed(&o.transform);
        let base = high.positions.len() as u32;
        high.positions.extend(m.positions);
        high.triangles
            .extend(m.triangles.iter().map(|t| t.map(|i| i + base)));
    }
    let low = rs_mesh::simplify(
        &high,
        &rs_mesh::SimplifyOptions {
            target_triangles: target,
            aggressiveness: 7.0,
        },
    );
    let t1 = t0.elapsed();
    let map = rs_mesh::bake_normal_map(
        &low,
        &high,
        &rs_mesh::BakeOptions {
            size,
            ..Default::default()
        },
    )?;
    let stem = out
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "lowdetail".into());
    let dir = out.parent().unwrap_or(Path::new("."));
    let (mtl, png) = (format!("{stem}.mtl"), format!("{stem}_normal.png"));
    let obj = format!("{stem}.obj");
    for name in [&obj, &mtl, &png] {
        if dir.join(name).exists() {
            return Err(format!("{} already exists", dir.join(name).display()));
        }
    }
    let write = |name: &str, bytes: &[u8]| write_new(&dir.join(name), bytes);
    write(
        &obj,
        rs_mesh::bake::textured_obj(&low, &map.uvs, &mtl, "lowdetail").as_bytes(),
    )?;
    write(
        &mtl,
        rs_mesh::bake::textured_mtl("lowdetail", &png).as_bytes(),
    )?;
    write(
        &png,
        &rs_camera::png::encode_rgba(map.size, map.size, &map.rgba),
    )?;
    println!(
        "{} → {} triangles in {:.2} s, normal map {} px in {:.2} s",
        high.triangles.len(),
        low.triangles.len(),
        t1.as_secs_f64(),
        size,
        (t0.elapsed() - t1).as_secs_f64()
    );
    println!("wrote {stem}.obj, {mtl}, {png} in {}", dir.display());
    Ok(())
}
