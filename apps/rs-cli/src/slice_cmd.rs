//! `rs slice`: model file → the printer's print file.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Instant;

use rs_core::resin::fixture_abs_like_v3_black_50um;
use rs_core::{AntiAliasing, PrinterProfile, ResinProfile};
use rs_engine::{Control, FileInfo, ObjectKind, SliceObject, SliceSettings};
use rs_mesh::{Mat4, Mesh, Vec3};

pub const USAGE: &str = "  rs slice    MODEL OUT [OPTIONS]         Slice an STL/OBJ/3MF for the printer (default: Saturn 4
                                          Ultra) into the print file OUT's ending names: the
                                          printer's own (.goo for it) or another print file
                                          ending (.ctb, .pwmx, .sl1, ...). The model is centred
                                          on the plate and set down on it. Options:
      --as-is                 keep the file's coordinates (plate centre = origin)
      --printer FILE.json     printer profile (default: Elegoo Saturn 4 Ultra)
      --resin FILE.json       resin profile (default: Elegoo ABS-Like V3 Black 50 um)
      --aa 0|2|4|8|16         anti-aliasing level
      --hd-aa                 anti-alias by measured pixel coverage, not stair-step ramps
      --blur PX               blur radius in pixels (0-30)
      --grey-offset PCT       minimum grey level of lit pixels, percent
      --effects-on-supports   anti-alias and blur supports too
      --dilate-blur           blur outward only: filled pixels stay fully lit
      --inside MODE           solid, dim, grid, diagonal, lattice or gyroid: light inside the model, away from surfaces
      --inside-dim PCT        light inside when dimming, percent (default 70)
      --xy-comp MM            XY compensation of normal layers (negative shrinks)
      --xy-comp-bottom MM     XY compensation of bottom layers (elephant foot)
      --shrink X,Y,Z          shrink compensation scale in percent, e.g. 100.5,100.5,101
      --supports PRESET       add automatic supports: light, medium or heavy
      --lift MM               with --supports, raise the model this far off the plate (default 5)
      --lean DEG              with --supports, lean supports that would stand on the model
                              around it to the plate, at most DEG from vertical (default 35;
                              0 stands them on the model)
      --brace-above MM        with --supports, brace plate supports taller than MM
      --no-raft               with --supports, stand supports on their own base discs instead
                              of the raft the app puts under them (a wall raft)";

/// Options of `rs slice`.
#[derive(Debug, Default)]
pub struct SliceArgs {
    pub as_is: bool,
    pub printer: Option<PrinterProfile>,
    pub resin: Option<ResinProfile>,
    pub settings: SliceSettings,
    pub xy_comp: Option<f64>,
    pub xy_comp_bottom: Option<f64>,
    pub shrink: Option<[f64; 3]>,
    pub supports: Option<rs_supports::SupportPreset>,
    pub lift_mm: Option<f64>,
    pub lean_deg: Option<f64>,
    pub brace_above_mm: Option<f64>,
    pub no_raft: bool,
}

impl SliceArgs {
    pub fn parse(args: &[&str]) -> Result<Self, String> {
        let mut a = Self::default();
        let mut it = args.iter();
        let num = |flag: &str, v: Option<&&str>| -> Result<f64, String> {
            let v = v.ok_or_else(|| format!("{flag} needs a value"))?;
            v.parse::<f64>()
                .ok()
                .filter(|x| x.is_finite())
                .ok_or_else(|| format!("{flag}: {v:?} is not a number"))
        };
        while let Some(&flag) = it.next() {
            match flag {
                "--as-is" => a.as_is = true,
                "--effects-on-supports" => a.settings.effects.effects_on_supports = true,
                "--dilate-blur" => a.settings.effects.dilate_blur = true,
                "--hd-aa" => a.settings.effects.hd_anti_aliasing = true,
                "--printer" => {
                    let path = it.next().ok_or("--printer needs a file")?;
                    a.printer =
                        Some(PrinterProfile::load(Path::new(path)).map_err(|e| e.to_string())?);
                }
                "--resin" => {
                    let path = it.next().ok_or("--resin needs a file")?;
                    a.resin = Some(ResinProfile::load(Path::new(path)).map_err(|e| e.to_string())?);
                }
                "--aa" => {
                    let v = num(flag, it.next())?;
                    a.settings.effects.anti_aliasing = AntiAliasing::from_level(v as u32)
                        .filter(|_| v.fract() == 0.0 && v >= 0.0)
                        .ok_or_else(|| format!("--aa: {v} is not 0, 2, 4, 8 or 16"))?;
                }
                "--blur" => {
                    let v = num(flag, it.next())?;
                    if !(0.0..=30.0).contains(&v) || v.fract() != 0.0 {
                        return Err(format!("--blur: {v} is not a whole number from 0 to 30"));
                    }
                    a.settings.effects.blur_px = v as u32;
                }
                "--grey-offset" => {
                    let v = num(flag, it.next())?;
                    if !(0.0..=100.0).contains(&v) || v.fract() != 0.0 {
                        return Err(format!(
                            "--grey-offset: {v} is not a whole number from 0 to 100"
                        ));
                    }
                    a.settings.effects.grey_offset_pct = v as u8;
                }
                "--inside" => {
                    let v = it
                        .next()
                        .ok_or("--inside needs solid, dim, grid, diagonal, lattice or gyroid")?;
                    a.settings.effects.interior = match *v {
                        "solid" => rs_core::InteriorMode::Solid,
                        "dim" => rs_core::InteriorMode::Dim,
                        "grid" => rs_core::InteriorMode::Grid,
                        "diagonal" => rs_core::InteriorMode::Diagonal,
                        "lattice" => rs_core::InteriorMode::Lattice,
                        "gyroid" => rs_core::InteriorMode::Gyroid,
                        _ => {
                            return Err(format!(
                                "--inside: {v:?} is not solid, dim, grid, diagonal, lattice or gyroid"
                            ));
                        }
                    };
                }
                "--inside-dim" => {
                    let v = num(flag, it.next())?;
                    if !(5.0..=100.0).contains(&v) || v.fract() != 0.0 {
                        return Err(format!(
                            "--inside-dim: {v} is not a whole number from 5 to 100"
                        ));
                    }
                    a.settings.effects.interior_dim_pct = v as u8;
                }
                "--xy-comp" => a.xy_comp = Some(num(flag, it.next())?),
                "--xy-comp-bottom" => a.xy_comp_bottom = Some(num(flag, it.next())?),
                "--shrink" => {
                    let v = it.next().ok_or("--shrink needs X,Y,Z")?;
                    let parts: Vec<f64> = v
                        .split(',')
                        .map(|p| p.trim().parse::<f64>())
                        .collect::<Result<_, _>>()
                        .map_err(|_| format!("--shrink: {v:?} is not X,Y,Z"))?;
                    let [x, y, z] = parts[..] else {
                        return Err(format!("--shrink: {v:?} is not X,Y,Z"));
                    };
                    a.shrink = Some([x, y, z]);
                }
                "--supports" => {
                    let v = it.next().ok_or("--supports needs light, medium or heavy")?;
                    a.supports = Some(match *v {
                        "light" => rs_supports::SupportPreset::Light,
                        "medium" => rs_supports::SupportPreset::Medium,
                        "heavy" => rs_supports::SupportPreset::Heavy,
                        _ => {
                            return Err(format!("--supports: {v:?} is not light, medium or heavy"));
                        }
                    });
                }
                "--lift" => {
                    let v = num(flag, it.next())?;
                    if !(0.0..=100.0).contains(&v) {
                        return Err(format!("--lift: {v} is not from 0 to 100 mm"));
                    }
                    a.lift_mm = Some(v);
                }
                "--lean" => {
                    let v = num(flag, it.next())?;
                    if !(0.0..=80.0).contains(&v) {
                        return Err(format!("--lean: {v} is not from 0 to 80 degrees"));
                    }
                    a.lean_deg = Some(v);
                }
                "--brace-above" => {
                    let v = num(flag, it.next())?;
                    if v <= 0.0 {
                        return Err(format!("--brace-above: {v} is not above 0 mm"));
                    }
                    a.brace_above_mm = Some(v);
                }
                "--no-raft" => a.no_raft = true,
                other => return Err(format!("unknown option {other:?}\n\n{USAGE}")),
            }
        }
        let extras = [
            ("--lift", a.lift_mm),
            ("--lean", a.lean_deg),
            ("--brace-above", a.brace_above_mm),
        ];
        if let Some((flag, _)) = extras
            .iter()
            .find(|e| e.1.is_some() && a.supports.is_none())
        {
            return Err(format!("{flag} goes with --supports"));
        }
        if a.no_raft && a.supports.is_none() {
            return Err("--no-raft goes with --supports".to_string());
        }
        Ok(a)
    }

    /// The resin profile with the command-line overrides applied and checked.
    fn resin(&self) -> Result<ResinProfile, String> {
        let mut r = self
            .resin
            .clone()
            .unwrap_or_else(fixture_abs_like_v3_black_50um);
        if let Some(v) = self.xy_comp {
            r.normal.xy_compensation_mm = v;
        }
        if let Some(v) = self.xy_comp_bottom {
            r.bottom.xy_compensation_mm = v;
        }
        if let Some([x, y, z]) = self.shrink {
            (r.shrink_x_pct, r.shrink_y_pct, r.shrink_z_pct) = (x, y, z);
        }
        r.validate().map_err(|e| e.to_string())?;
        Ok(r)
    }
}

/// Place every loaded object in plate space; unless `as_is`, centre the
/// whole set in XY and drop its lowest point onto the plate.
fn place(objects: Vec<rs_mesh::LoadedObject>, as_is: bool) -> Vec<Mesh> {
    let meshes: Vec<Mesh> = objects
        .into_iter()
        .map(|o| o.mesh.transformed(&o.transform))
        .collect();
    if as_is {
        return meshes;
    }
    let mut b = rs_mesh::Aabb::EMPTY;
    for m in &meshes {
        b = b.union(m.bounds());
    }
    let c = b.center();
    let shift = Mat4::translation(Vec3::new(-c.x, -c.y, -b.min.z));
    meshes.iter().map(|m| m.transformed(&shift)).collect()
}

pub fn run(model: &Path, out: &Path, args: &SliceArgs) -> Result<(), String> {
    let t0 = Instant::now();
    let printer = args
        .printer
        .clone()
        .unwrap_or_else(PrinterProfile::elegoo_saturn_4_ultra);
    let resin = args.resin()?;
    let format = rs_formats::print_file::format_for(&printer, out).ok_or_else(|| {
        format!(
            "{}: print files for the {} end in .{} or another print file ending",
            out.display(),
            printer.name,
            rs_formats::print_file::ending(&printer)
        )
    })?;
    let loaded = rs_mesh::load_model(model).map_err(|e| format!("{}: {e}", model.display()))?;
    let mut meshes = place(loaded, args.as_is);
    let tris: usize = meshes.iter().map(|m| m.triangles.len()).sum();
    let t_load = t0.elapsed();

    let supports = match args.supports {
        None => None,
        Some(preset) => {
            let up = Mat4::translation(Vec3::new(0.0, 0.0, args.lift_mm.unwrap_or(5.0)));
            for m in &mut meshes {
                m.transform(&up);
            }
            let layer_mm = resin.normal.layer_height_um / 1000.0;
            Some(auto_supports(
                &meshes,
                preset,
                layer_mm,
                [printer.size_x_mm, printer.size_y_mm],
                args,
            )?)
        }
    };
    let mut objects: Vec<SliceObject> = meshes
        .into_iter()
        .map(|m| SliceObject {
            mesh: Arc::new(m),
            kind: ObjectKind::Model,
        })
        .collect();
    if let Some((mesh, _)) = &supports {
        objects.push(SliceObject {
            mesh: Arc::new(mesh.clone()),
            kind: ObjectKind::Support,
        });
    }
    let cancel = AtomicBool::new(false);
    let progress = |_: usize, _: usize| {};
    let t1 = Instant::now();
    let sliced = rs_engine::slice(
        &printer,
        &resin,
        &objects,
        &args.settings,
        &Control {
            cancel: &cancel,
            progress: &progress,
        },
    )
    .map_err(|e| e.to_string())?;
    let t_slice = t1.elapsed();

    let (small, big) = rs_engine::preview::goo_previews(&objects, &printer);
    let info = FileInfo {
        software_name: "OffGrid Slicer".into(),
        software_version: env!("CARGO_PKG_VERSION").into(),
        created_iso: rs_engine::now_iso_utc(),
        small_preview: Some(small),
        big_preview: Some(big),
    };
    let t2 = Instant::now();
    let cannot = |e: std::io::Error| format!("cannot write {}: {e}", out.display());
    let size = if format.id == "goo" {
        // Written as it is made: the whole file is never in memory.
        let mut w = std::io::BufWriter::new(std::fs::File::create(out).map_err(cannot)?);
        rs_engine::write_goo_v3(&printer, &resin, &sliced, &info, &mut w).map_err(cannot)?;
        let file = w.into_inner().map_err(|e| cannot(e.into_error()))?;
        file.metadata().map_err(cannot)?.len()
    } else {
        // Other formats are made from the GOO file, as the app makes them.
        let mut goo = Vec::new();
        rs_engine::write_goo_v3(&printer, &resin, &sliced, &info, &mut goo).map_err(cannot)?;
        let data = rs_formats::print_file::bytes_as(format, out, &goo, &printer, &|_| {})
            .map_err(|e| format!("cannot make the {} file: {e}", format.name))?;
        std::fs::write(out, &data).map_err(cannot)?;
        data.len() as u64
    };
    let t_write = t2.elapsed();

    let unhealthy = sliced.unhealthy_layers().count();
    println!("model          {} ({tris} triangles)", model.display());
    println!("printer        {}", printer.name);
    println!("resin          {}", resin.identity());
    if let Some(other) = resin.other_printer(&printer.name) {
        println!(
            "warning        the resin profile is set up for the {other}, not the {}: \
             its exposure may be wrong for this printer",
            printer.name.trim()
        );
    }
    let layers = match rs_core::stuck_layers(&printer, &resin) {
        [true, true] => Some("its bottom and normal layers"),
        [true, false] => Some("its bottom layers"),
        [false, true] => Some("its normal layers"),
        [false, false] => None,
    };
    if let Some(layers) = layers {
        println!(
            "warning        the {} lifts instead of tilting its vat, but the resin profile \
             gives {layers} no lift: they would stay stuck to the vat film",
            printer.name.trim()
        );
    }
    let e = &args.settings.effects;
    println!(
        "image          anti-aliasing {}, blur {} px, grey offset {} %{}",
        if e.anti_aliasing.is_on() {
            format!("x{}", e.anti_aliasing.level())
        } else {
            "off".into()
        },
        e.blur_px,
        e.grey_offset_pct,
        if e.effects_on_supports {
            ", on supports"
        } else {
            ""
        }
    );
    println!(
        "compensation   xy {} mm (bottom {} mm), shrink {}/{}/{} %",
        resin.normal.xy_compensation_mm,
        resin.bottom.xy_compensation_mm,
        resin.shrink_x_pct,
        resin.shrink_y_pct,
        resin.shrink_z_pct
    );
    if let Some((_, line)) = &supports {
        println!("supports       {line}");
    }
    println!("layers         {}", sliced.layers.len());
    println!("volume         {:.2} ml", sliced.volume_mm3 / 1000.0);
    if resin.price > 0.0 {
        println!("resin cost     {:.2} {}", sliced.resin_cost, resin.currency);
    }
    let s = sliced.print_time_s;
    println!(
        "print time     {}h {:02}m {:02}s ({s} s)",
        s / 3600,
        s / 60 % 60,
        s % 60
    );
    let t = sliced.printer_time;
    println!(
        "per layer data {:.0} s: exposure {:.0} s, waits {:.0} s, moves {:.0} s{}",
        t.total_s(),
        t.exposure_s,
        t.waits_s,
        t.moves_s,
        if printer.tilt_release {
            " (vat tilt not included)"
        } else {
            ""
        }
    );
    println!("open contours  {unhealthy} layer(s)");
    println!(
        "output         {} ({size} bytes, {})",
        out.display(),
        format.name
    );
    println!(
        "timing         load {:.0} ms, slice+encode {:.0} ms, write {:.0} ms",
        t_load.as_secs_f64() * 1e3,
        t_slice.as_secs_f64() * 1e3,
        t_write.as_secs_f64() * 1e3
    );
    Ok(())
}

/// Automatic supports for the placed models, as one mesh, with a line
/// saying how many and how long they took.
fn auto_supports(
    meshes: &[Mesh],
    preset: rs_supports::SupportPreset,
    layer_mm: f64,
    plate_mm: [f64; 2],
    args: &SliceArgs,
) -> Result<(Mesh, String), String> {
    let t = Instant::now();
    let mut all = Mesh::default();
    for m in meshes {
        all.append(m);
    }
    let bvh = rs_mesh::Bvh::build(&all);
    let opts = rs_supports::AutoSupportOptions {
        layer_mm,
        plate_mm: Some(plate_mm),
        ..rs_supports::AutoSupportOptions::for_preset(preset)
    };
    let opts = rs_supports::AutoSupportOptions {
        brace_above_mm: args.brace_above_mm.or(opts.brace_above_mm),
        ..opts
    };
    let opts = rs_supports::AutoSupportOptions {
        max_lean_deg: match args.lean_deg {
            Some(d) if d <= 0.0 => None,
            Some(d) => Some(d),
            None => opts.max_lean_deg,
        },
        ..opts
    };
    let cancel = AtomicBool::new(false);
    let auto = rs_supports::auto_supports(&all, &bvh, None, &opts, &|_| {}, &cancel)
        .map_err(|e| e.to_string())?;
    // The app's default raft: a web of thin bars between the feet.
    let raft = (!args.no_raft).then(|| rs_supports::RaftShape::Web.defaults());
    let build = rs_supports::BuildOptions {
        fallback: opts.settings.clone(),
        raft: raft
            .as_ref()
            .and_then(rs_supports::RaftBase::from_foundation),
        ..rs_supports::BuildOptions::default()
    };
    let builder = rs_supports::SupportBuilder::new(&auto.supports, &build);
    let mut mesh = builder.combined_mesh();
    let feet = builder.plate_footprints();
    let raft_note = match &raft {
        Some(settings) if !feet.is_empty() => {
            let input = rs_supports::RaftInput {
                settings,
                model: &all,
                frame: Mat4::IDENTITY,
                plate_size: plate_mm,
                feet: &feet,
            };
            let raft =
                rs_supports::build_raft(&input).map_err(|e| format!("raft not built: {e:?}"))?;
            mesh.append(&raft);
            ", on a raft"
        }
        _ => "",
    };
    let on_model = auto.supports.iter().filter(|s| s.stands_on_model()).count();
    let line = format!(
        "{} for {} islands ({on_model} standing on the model){raft_note}, {preset:?} preset ({:.0} ms)",
        auto.supports.len(),
        auto.islands,
        t.elapsed().as_secs_f64() * 1e3
    );
    Ok((mesh, line))
}

pub const CHECK_USAGE: &str = "
  rs check    MODEL                       Report mesh health: open edges, flipped faces, shells";

pub fn check(model: &Path) -> Result<(), String> {
    let loaded = rs_mesh::load_model(model).map_err(|e| format!("{}: {e}", model.display()))?;
    for o in &loaded {
        let r = rs_mesh::analyze(&o.mesh);
        let b = o.mesh.bounds();
        println!("object         {}", o.name);
        println!(
            "size           {:.3} x {:.3} x {:.3} mm",
            b.size().x,
            b.size().y,
            b.size().z
        );
        println!("z range        {:.4} .. {:.4} mm", b.min.z, b.max.z);
        println!(
            "triangles      {} ({} vertices, {} shells)",
            r.triangles, r.vertices, r.components
        );
        println!(
            "defects        {} open edges ({} loops), {} non-manifold, {} flipped, {} degenerate, {} duplicate",
            r.open_edges,
            r.boundary_loops,
            r.non_manifold_edges,
            r.inconsistent_edges,
            r.degenerate_triangles,
            r.duplicate_triangles
        );
        println!(
            "volume         {:.3} mm3 (signed), area {:.2} mm2",
            r.signed_volume, r.surface_area
        );
        println!(
            "watertight     {}",
            if r.is_closed() { "yes" } else { "no" }
        );
    }
    Ok(())
}

pub const PROFILES_USAGE: &str = "
  rs profiles                             List built-in printers (with the print file each reads)
                                          and resin profiles and the user's profile folder (with
                                          any problems in saved profiles)
  rs profile-save printer|resin N OUT.json
                                          Save built-in profile number N as JSON (to edit and use
                                          with rs slice --printer / --resin)
  rs resin-from PRINTFILE OUT.json        Save the resin settings a print file (any format the app
                                          reads) was sliced with as a resin profile
  rs resin-proven FILE.json [PRINT]       Mark a saved resin profile as proven by a good print
                                          (named PRINT), so the app keeps its settings as they are";

pub fn profiles() -> Result<(), String> {
    println!("built-in printers:");
    for (i, p) in rs_core::profiles::builtin_printers().iter().enumerate() {
        println!(
            "  {i:2}  {:28} .{:5} {} x {} px, {:.1} x {:.1} um, {} x {} x {} mm{}",
            p.name,
            rs_formats::print_file::ending(p),
            p.resolution_x,
            p.resolution_y,
            p.pixel_size_x_mm() * 1000.0,
            p.pixel_size_y_mm() * 1000.0,
            p.size_x_mm,
            p.size_y_mm,
            p.size_z_mm,
            if p.tilt_release { ", tilt release" } else { "" }
        );
    }
    println!("built-in resins:");
    for (i, r) in rs_core::profiles::builtin_resins().iter().enumerate() {
        println!("  {i:2}  {}", r.identity());
    }
    let Some(dir) = rs_core::profiles::config_dir() else {
        println!("user profiles: home folder unknown");
        return Ok(());
    };
    println!("user profiles: {}", dir.display());
    for (sub, items) in [
        (
            "printers",
            rs_core::profiles::load_all(&dir.join("printers"), PrinterProfile::load)
                .into_iter()
                .map(|(p, r)| (p, r.map(|x| x.name)))
                .collect::<Vec<_>>(),
        ),
        (
            "resins",
            rs_core::profiles::load_all(&dir.join("resins"), ResinProfile::load)
                .into_iter()
                .map(|(p, r)| (p, r.map(|x| x.identity())))
                .collect(),
        ),
    ] {
        for (path, r) in items {
            match r {
                Ok(name) => println!("  {sub}/{}  {}", file_name(&path), name.trim_end()),
                Err(e) => println!("  {sub}/{}  NOT USABLE: {e}", file_name(&path)),
            }
        }
    }
    Ok(())
}

fn file_name(p: &Path) -> String {
    p.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

pub fn profile_save(kind: &str, n: &str, out: &Path) -> Result<(), String> {
    let i: usize = n.parse().map_err(|_| format!("{n:?} is not a number"))?;
    let missing = || format!("there is no built-in {kind} number {i} (see rs profiles)");
    match kind {
        "printer" => rs_core::profiles::builtin_printers()
            .get(i)
            .ok_or_else(missing)?
            .save(out),
        "resin" => rs_core::profiles::builtin_resins()
            .get(i)
            .ok_or_else(missing)?
            .save(out),
        _ => return Err(format!("{kind:?} is not printer or resin")),
    }
    .map_err(|e| e.to_string())?;
    println!("saved {}", out.display());
    Ok(())
}

/// Mark the resin profile in `file` as proven by a good print today.
pub fn resin_proven(file: &Path, print: Option<&str>) -> Result<(), String> {
    let r = ResinProfile::load(file).map_err(|e| e.to_string())?;
    if let Some(p) = &r.proven {
        return Err(format!(
            "{} is already proven (by a good print on {})",
            r.identity(),
            p.on
        ));
    }
    let on = rs_engine::today_local();
    let r = ResinProfile {
        proven: Some(rs_core::Proven {
            on,
            print: print.unwrap_or_default().to_string(),
        }),
        ..r
    };
    r.save(file).map_err(|e| e.to_string())?;
    println!(
        "{} is now proven: the app keeps its settings as they are",
        r.identity()
    );
    Ok(())
}

/// Save the resin settings `file` was sliced with as a profile at `out`.
pub fn resin_from(file: &Path, out: &Path) -> Result<(), String> {
    if out.exists() {
        return Err(format!(
            "{} already exists: pick another name",
            out.display()
        ));
    }
    let data = std::fs::read(file).map_err(|e| format!("cannot read {}: {e}", file.display()))?;
    let (r, kind) =
        rs_formats::resin_read::resin_settings(&data, &fixture_abs_like_v3_black_50um()).map_err(
            |e| {
                format!(
                    "{} is not a print file this tool reads: {e}",
                    file.display()
                )
            },
        )?;
    r.save(out).map_err(|e| e.to_string())?;
    println!("file kind      {kind:?}");
    println!(
        "layers         {} µm; {} bottom, {} transition",
        r.normal.layer_height_um, r.bottom_layer_count, r.transition_layer_count
    );
    println!(
        "exposure       bottom {} s, normal {} s",
        r.bottom.exposure_s, r.normal.exposure_s
    );
    println!(
        "lift           bottom {} mm at {} mm/min, normal {} mm at {} mm/min",
        r.bottom.lift_mm, r.bottom.lift_speed_mm_min, r.normal.lift_mm, r.normal.lift_speed_mm_min
    );
    println!("saved          {}", out.display());
    Ok(())
}
