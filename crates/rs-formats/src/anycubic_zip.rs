//! Anycubic's zip-based print files (`.pwsz` Photon Mono M7 Pro, `.pm7`,
//! `.pm7m`, `.pm4u`, `.pp1`, `.pp1m`), made from a sliced GOO file.
//!
//! The zip holds, every entry deflated, in this order:
//!
//! * `preview_images/preview_0.png` … `_2.png`: 224 × 168, 336 × 252 and
//!   800 × 600.
//! * `anycubic_photon_resins.pwsp` (JSON): the machine (name, screen,
//!   pixel size in µm, anti-aliasing) and one resin, `default_resin`, whose
//!   `user_resins` copy carries the print settings: exposures and waits in
//!   seconds, two lift stages per bottom and normal layers (`bott_0`,
//!   `bott_1`, `normal_0`, `normal_1`: height mm, up and down speed mm/s).
//!   The `factory_resins` copy keeps the stock values.
//! * `layers_controller.conf` (JSON): per layer its exposure, bottom Z,
//!   thickness and first lift stage.
//! * `lcd_function.json`, `print_info.json` (time, volume, weight, cost),
//!   `software_info.conf` (JSON).
//! * `layer_images/layer_{i}.pw0Img`: the PW0 runs of each layer (4-bit
//!   grey, see [`crate::anycubic`]) with no check bytes.
//! * `calc_layer_volumes.data` and `scene.slice` (little-endian): resin
//!   volume in slabs of about 0.2 mm, and per layer its Z, lit area,
//!   bounds (mm from the screen's centre, +Y down), island count and
//!   largest island.
//!
//! The layer image keeps the GOO file's orientation, as the other formats
//! here do. Weight uses 1.2 g/ml, the resin density the file declares.

use rayon::prelude::*;
use std::sync::atomic::{AtomicUsize, Ordering};

use rs_mesh::zip::ZipWriter;

use crate::anycubic::pw0_runs;
use crate::creality::Pieces;
use crate::goo::v3::GooV3File;
use crate::images::{layer_pixels, layer_runs};
use crate::zips::{Json, RESIN_G_PER_ML as DENSITY, dec, preview_png, thicknesses, zip_err};
use crate::{FormatError, Result};

/// Every ending [`photon_zip`] writes, with its printer's model name.
pub const ENDINGS: &[(&str, &str)] = &[
    ("pwsz", "Photon Mono M7 Pro"),
    ("pm7", "Photon Mono M7"),
    ("pm7m", "Photon Mono M7 Max"),
    ("pm4u", "Photon Mono 4 Ultra"),
    ("pp1", "Photon P1"),
    ("pp1m", "Photon P1 Max"),
];

const PREVIEWS: [[usize; 2]; 3] = [[224, 168], [336, 252], [800, 600]];

/// One layer, encoded and measured.
struct Layer {
    runs: Vec<u8>,
    /// Lit pixels, all islands, and the largest island.
    lit: usize,
    islands: u32,
    largest: usize,
    /// Lit pixels' columns and rows: `[min_x, min_y, max_x, max_y]`.
    bounds: Option<[usize; 4]>,
}

/// An Anycubic zip print file for the ending `ext` (`"pwsz"`, `".PM7"`,
/// …). Layers are encoded on all cores; `progress` hears 0..=1.
pub fn photon_zip(goo: &GooV3File, ext: &str, progress: &(dyn Fn(f64) + Sync)) -> Result<Vec<u8>> {
    let bad = |what, detail: String| FormatError::BadValue {
        offset: 0,
        what,
        detail,
    };
    let ext = ext.trim().trim_start_matches('.').to_ascii_lowercase();
    let &(ending, model) = ENDINGS.iter().find(|e| e.0 == ext).ok_or_else(|| {
        let all: Vec<&str> = ENDINGS.iter().map(|e| e.0).collect();
        bad(
            "file ending",
            format!(
                "'{ext}' is not an Anycubic zip ending; use one of {}",
                all.join(", ")
            ),
        )
    })?;
    if goo.layers.is_empty() {
        return Err(bad("layer count", "the file has no layers".into()));
    }
    let p = &goo.params;
    let w = usize::from(p.resolution_x);
    let n = goo.layers.len();
    let done = AtomicUsize::new(0);
    let layers: Vec<Layer> = (0..n)
        .into_par_iter()
        .map(|i| {
            let px = layer_pixels(goo, i)?;
            let (lit, islands, largest, bounds) = islands(&px, w);
            let k = done.fetch_add(1, Ordering::Relaxed) + 1;
            progress(k as f64 / n as f64);
            Ok(Layer {
                runs: pw0_runs(&layer_runs(goo, i)?),
                lit,
                islands,
                largest,
                bounds,
            })
        })
        .collect::<Result<_>>()?;

    let name = format!("Anycubic {model}");
    let mut z = ZipWriter::new();
    for (i, [pw, ph]) in PREVIEWS.into_iter().enumerate() {
        z.add(
            &format!("preview_images/preview_{i}.png"),
            &preview_png(goo, pw, ph),
            true,
        )
        .map_err(zip_err)?;
    }
    let ml = f64::from(p.volume_mm3) / 1000.0;
    let json = [
        ("anycubic_photon_resins.pwsp", resins(goo, &name, ending)),
        ("layers_controller.conf", controller(goo)),
        ("lcd_function.json", lcd_function()),
        ("print_info.json", print_info(goo, ml)),
        ("software_info.conf", software_info()),
    ];
    for (entry, value) in json {
        z.add(entry, value.text().as_bytes(), true)
            .map_err(zip_err)?;
    }
    for (i, l) in layers.iter().enumerate() {
        z.add(&format!("layer_images/layer_{i}.pw0Img"), &l.runs, true)
            .map_err(zip_err)?;
    }
    z.add("calc_layer_volumes.data", &volumes(goo, &layers, ml), true)
        .map_err(zip_err)?;
    z.add("scene.slice", &scene(goo, &layers), true)
        .map_err(zip_err)?;
    z.finish().map_err(zip_err)
}

/// `v` rounded to `places` decimals.
fn round(v: f64, places: i32) -> f64 {
    let k = 10f64.powi(places);
    (v * k).round() / k
}

/// A speed in mm/min as the file's mm/s.
fn per_s(mm_min: f32) -> f64 {
    round(dec(mm_min) / 60.0, 2)
}

fn num(v: f64) -> Json {
    Json::Num(v)
}

fn nums(v: &[f64]) -> Json {
    Json::Arr(v.iter().map(|&x| num(x)).collect())
}

/// Screen pixel width and height, mm.
fn pixel_mm(goo: &GooV3File) -> [f64; 2] {
    let p = &goo.params;
    [
        dec(p.platform_x_mm) / f64::from(p.resolution_x.max(1)),
        dec(p.platform_y_mm) / f64::from(p.resolution_y.max(1)),
    ]
}

fn resins(goo: &GooV3File, name: &str, ending: &str) -> Json {
    use Json::Obj;
    let p = &goo.params;
    let s = Json::str;
    let [px, py] = pixel_mm(goo);
    let machine = Obj(vec![
        ("version", s("3")),
        ("name", s(name)),
        ("key_suffix", s(ending)),
        ("key_image_format", s("pwszImg")),
        ("res_x", num(f64::from(p.resolution_x))),
        ("res_y", num(f64::from(p.resolution_y))),
        ("xy_pixel", num(round(px * 1000.0, 3))),
        ("xy_pixel_y", num(round(py * 1000.0, 3))),
        ("rotate_z", num(0.0)),
        ("max_samples", num(16.0)),
        ("property", num(119.0)),
        ("print_xsize", num(round(dec(p.platform_x_mm), 3))),
        ("print_ysize", num(round(dec(p.platform_y_mm), 3))),
        ("print_zsize", num(dec(p.platform_z_mm))),
        ("max_file_version", num(518.0)),
        ("prev_back_color", nums(&[0.0, 0.28, 0.39])),
        ("prev_model_color", nums(&[0.8, 0.8, 0.8])),
        ("prev_supports_color", nums(&[0.07, 0.93, 0.93])),
        ("prev_image_size", nums(&[224.0, 168.0])),
        (
            "child_screen",
            Json::Arr(vec![Obj(vec![
                ("x", num(0.0)),
                ("y", num(0.0)),
                ("width", num(f64::from(p.resolution_x))),
                ("height", num(f64::from(p.resolution_y))),
            ])]),
        ),
        ("prev2_back_color", nums(&[0.08, 0.11, 0.16])),
        ("prev2_image_size", nums(&[336.0, 252.0])),
        ("raster_segments_capacity", num(0.0)),
        (
            "raster_antialiasing",
            num(f64::from(goo.header.anti_aliasing_level.clamp(1, 16))),
        ),
        ("cloudprev_back_color", nums(&[0.0, 0.28, 0.39])),
        ("cloudprev_imag_size", nums(&[800.0, 600.0])),
        ("print_platform_zheights", nums(&[0.0])),
    ]);
    let time_paras = Obj(vec![
        ("version", s("2")),
        (
            "MACHINE_AXIS_STEPS_PER_UNIT",
            nums(&[100.0, 100.0, 3200.0, 94.0]),
        ),
        ("MACHINE_BLOCK_BUFFER_SIZE", num(32.0)),
        ("MACHINE_DEFAULT_ACCELERATION", num(1000.0)),
        ("MACHINE_DEFAULT_MINSEGMENTTIME", num(20000.0)),
        ("MACHINE_DEFAULT_XYJERK", num(20.0)),
        ("MACHINE_DEFAULT_ZJERK", num(0.2)),
        ("MACHINE_GENERATE_FRAME_TIME", num(450.0)),
        (
            "MACHINE_MAX_ACCELERATION",
            nums(&[1000.0, 1000.0, 160.0, 1000.0]),
        ),
        ("MACHINE_MAX_FEEDRATE", nums(&[200.0, 200.0, 20.0, 45.0])),
        ("MACHINE_MAX_STEP_FREQUENCY", num(256000.0)),
        ("MACHINE_MINIMUM_PLANNER_SPEED", num(0.5)),
        ("MACHINE_NOR_LAYER_DOWN_HEIGHT_DIV", num(0.25)),
        ("MACHINE_NOR_LAYER_DOWN_SPEED_DIV", num(0.5)),
        ("MACHINE_NOR_LAYER_UP_HEIGHT_DIV", num(0.25)),
        ("MACHINE_NOR_LAYER_UP_SPEED_DIV", num(0.5)),
        ("MACHINE_STEP_MUL", num(1.0)),
        ("MACHINE_TIME_COMPENSATE", num(0.0)),
        ("MACHINE_TIM_PRES", num(30.0)),
        ("MACHINE_TIM_RCC_CLK", num(60.0)),
        ("FUNCTION", num(1.0)),
        ("MACHINE_MODE_ACCELERATION", nums(&[0.0; 4])),
        ("LAYER_COMPENSATE", nums(&[0.0; 4])),
        ("HEIGHT_COMPENSATE", nums(&[0.0; 4])),
        ("TIMES_COMPENSATE", nums(&[0.0; 4])),
    ]);
    let exp_paras = Obj(vec![
        ("precision_range_branch", nums(&[0.0, 5.0, 25.0])),
        ("precision_per_volume", num(5.0)),
        ("precision_coeff_value", nums(&[0.024, 0.01, -0.2])),
        ("energy_coeff", num(0.0)),
        ("machine_exposure_ton", num(0.4)),
    ]);
    let picture = format!("{}.png", name.replace(' ', ""));
    Obj(vec![
        ("version", s("3")),
        ("machine_type", machine),
        (
            "machine_extern",
            Obj(vec![
                ("version", s("3")),
                ("alias", s(name)),
                ("picture", Json::str(picture)),
                ("cloud_property", num(0.0)),
                ("device_cn_code", s("")),
                ("factory_resins", Json::Arr(vec![resin(goo, false)])),
                ("user_resins", Json::Arr(vec![resin(goo, true)])),
                ("active_resins", Json::Arr(vec![s("default_resin")])),
                ("firmware_calc_print_time", num(1.0)),
                ("firmware_calc_print_time_paras", time_paras),
                ("firmware_calc_exp_time_paras", exp_paras),
            ]),
        ),
    ])
}

/// The resin, with this print's settings when `print`, else stock.
fn resin(goo: &GooV3File, print: bool) -> Json {
    use Json::Obj;
    let p = &goo.params;
    let s = Json::str;
    let r2 = |v: f32| num(round(dec(v), 2));
    let stage = |h: f64, up: f64, down: f64| {
        Obj(vec![
            ("height", num(h)),
            ("up_speed", num(up)),
            ("down_speed", num(down)),
        ])
    };
    let curve = [
        (10.0, 184.27, 1675.8),
        (25.0, 197.78, 1803.2),
        (35.0, 161.19, 1417.3),
        (45.0, 167.31, 1480.9),
        (55.0, 166.76, 1474.1),
    ];
    let property = Obj(vec![
        ("version", s("3")),
        ("code", s("10")),
        ("currency", s("€")),
        ("price", num(25.0)),
        ("type", s("Standard resin")),
        ("volume", num(1000.0)),
        ("subfunc_code", num(0.0)),
        ("density", num(DENSITY)),
        ("target_temperature", num(25.0)),
        ("film_name", s("NFEP")),
        ("name", s("default_resin")),
    ]);
    let depth = Obj(vec![
        ("zthick_min", num(0.01)),
        ("zthick_max", num(0.2)),
        ("light_intensity", num(9000.0)),
        ("safety_coefficient", num(1.6)),
        ("current_tempcurve_selector", num(0.0)),
        (
            "temperature_coefficients",
            Json::Arr(
                curve
                    .iter()
                    .map(|&(t, x, y)| {
                        Obj(vec![
                            ("temperature", num(t)),
                            ("x_coefficient", num(x)),
                            ("y_compensation", num(y)),
                        ])
                    })
                    .collect(),
            ),
        ),
    ]);
    let mm = |v: f32| round(dec(v), 2);
    // Stages: (bottom 1, bottom 2, normal 1, normal 2); each goes back
    // down as far as it went up.
    let stages = if print {
        let [b1, b2] = p.bottom_paired();
        let [n1, n2] = p.paired();
        [b1, b2, n1, n2].map(|st| (mm(st.mm), per_s(st.up_mm_min), per_s(st.down_mm_min)))
    } else {
        [
            (5.0, 2.0, 3.0),
            (4.0, 3.0, 3.0),
            (3.0, 2.0, 2.0),
            (5.0, 6.0, 6.0),
        ]
    };
    let two_stage = stages[1].0 > 0.0 || stages[3].0 > 0.0;
    let ext = Obj(vec![
        ("version", s("3")),
        ("multi_state_used", num(f64::from(u8::from(two_stage)))),
        (
            "transition_layercount",
            num(if print {
                f64::from(p.transition_layers)
            } else {
                0.0
            }),
        ),
        ("transition_type", num(0.0)),
        (
            "multi_state_paras",
            Obj(vec![
                ("bott_0", stage(stages[0].0, stages[0].1, stages[0].2)),
                ("bott_1", stage(stages[1].0, stages[1].1, stages[1].2)),
                ("normal_0", stage(stages[2].0, stages[2].1, stages[2].2)),
                ("normal_1", stage(stages[3].0, stages[3].1, stages[3].2)),
            ]),
        ),
        ("exposure_compensate", num(0.0)),
        ("intelli_mode", num(0.0)),
        ("max_acceleration", num(2.0)),
        ("separate_support_exposure_delayed", num(0.0)),
        ("material_scale_coeffs", Json::Arr(Vec::new())),
        ("material_scale_coeffs_mode", num(0.0)),
        (
            "material_scale_xyz",
            Obj(vec![("x", num(1.0)), ("y", num(1.0)), ("z", num(1.0))]),
        ),
    ]);
    let slice = if print {
        Obj(vec![
            ("anti_count", num(1.0)),
            ("blur_level", num(0.0)),
            ("bott_layers", num(f64::from(p.bottom_layers))),
            ("bott_off_time", r2(p.bottom_wait_after_retract_s)),
            ("bott_time", r2(p.bottom_exposure_s)),
            ("bott_wait_before_lift", r2(p.bottom_wait_before_lift_s)),
            ("bott_time_dual", r2(p.bottom_exposure_s)),
            ("exposure_time", r2(p.exposure_s)),
            ("wait_before_lift", r2(p.wait_before_lift_s)),
            ("gray_level", num(0.0)),
            ("off_time", r2(p.wait_after_retract_s)),
            (
                "use_indivi_layerpara",
                num(f64::from(u8::from(own_layer_settings(goo)))),
            ),
            ("use_random_erode", num(0.0)),
            ("zthick", num(round(dec(p.layer_thickness_mm), 3))),
            ("zup_height", num(round(stages[2].0 + stages[3].0, 3))),
            ("zup_speed", num(stages[2].1)),
            ("zdown_speed", num(stages[2].2)),
            ("bott_wait_after_lift", r2(p.bottom_wait_after_lift_s)),
            ("wait_after_lift", r2(p.wait_after_lift_s)),
        ])
    } else {
        Obj(vec![
            ("anti_count", num(1.0)),
            ("blur_level", num(0.0)),
            ("bott_layers", num(4.0)),
            ("bott_off_time", num(0.0)),
            ("bott_time", num(30.0)),
            ("bott_wait_before_lift", num(0.0)),
            ("bott_time_dual", num(30.0)),
            ("exposure_time", num(3.0)),
            ("wait_before_lift", num(0.0)),
            ("gray_level", num(0.0)),
            ("off_time", num(0.5)),
            ("use_indivi_layerpara", num(0.0)),
            ("use_random_erode", num(0.0)),
            ("zthick", num(0.05)),
            ("zup_height", num(8.0)),
            ("zup_speed", num(2.0)),
            ("zdown_speed", num(2.0)),
            ("bott_wait_after_lift", num(0.0)),
            ("wait_after_lift", num(0.0)),
        ])
    };
    Obj(vec![
        ("version", s("2")),
        ("property", property),
        ("depth_penetration_curve", depth),
        ("slice_extpara", ext),
        ("slicepara", slice),
    ])
}

/// Some layer's exposure or first lift differs from its group's (bottom
/// or normal) print setting.
fn own_layer_settings(goo: &GooV3File) -> bool {
    let p = &goo.params;
    goo.layers.iter().enumerate().any(|(i, l)| {
        let bottom = (i as u32) < p.bottom_layers;
        let (exp, lift, speed) = if bottom {
            (
                p.bottom_exposure_s,
                p.bottom_lift_mm,
                p.bottom_lift_speed_mm_min,
            )
        } else {
            (p.exposure_s, p.lift_mm, p.lift_speed_mm_min)
        };
        (l.def.exposure_s - exp).abs() > 1e-3
            || (l.def.lift_mm - lift).abs() > 1e-3
            || (l.def.lift_speed_mm_min - speed).abs() > 1e-2
    })
}

fn controller(goo: &GooV3File) -> Json {
    use Json::Obj;
    let mut bottom = 0.0;
    let paras = goo
        .layers
        .iter()
        .zip(thicknesses(goo))
        .enumerate()
        .map(|(i, (l, t))| {
            let o = Obj(vec![
                ("exposure_time", num(round(dec(l.def.exposure_s), 2))),
                ("layer_index", num(i as f64)),
                ("layer_minheight", num(round(bottom, 3))),
                ("layer_thickness", num(round(t, 3))),
                ("zup_height", num(round(dec(l.def.lift_mm), 2))),
                ("zup_speed", num(per_s(l.def.lift_speed_mm_min))),
            ]);
            bottom += t;
            o
        })
        .collect::<Vec<_>>();
    Obj(vec![
        ("count", num(paras.len() as f64)),
        ("paras", Json::Arr(paras)),
    ])
}

fn lcd_function() -> Json {
    use Json::Obj;
    let s = Json::str;
    Obj(vec![
        (
            "models_processed_info",
            Obj(vec![
                (
                    "models",
                    Json::Arr(vec![Obj(vec![
                        ("auto_support", num(0.0)),
                        ("hollow", num(0.0)),
                        ("makeronline_sourceid", num(-1.0)),
                        ("manual_support", num(0.0)),
                        ("name", s("")),
                        ("punch", num(0.0)),
                        ("source_from", num(0.0)),
                    ])]),
                ),
                ("scene_models_from", num(0.0)),
                ("slice_paras_process", num(0.0)),
                ("software_version", Json::str(software())),
            ]),
        ),
        (
            "rerf_function",
            Obj(vec![
                ("enable", Json::Bool(false)),
                ("model_name", s("")),
                ("model_type", num(1.0)),
                ("partition_exposure_array", Json::Arr(Vec::new())),
                ("partition_num", num(0.0)),
            ]),
        ),
    ])
}

fn print_info(goo: &GooV3File, ml: f64) -> Json {
    use Json::Obj;
    let p = &goo.params;
    let layers = num(goo.layers.len() as f64);
    let cost = round(dec(p.price), 3);
    let time = f64::from(p.print_time_s);
    let (volume, weight) = (round(ml, 3), round(ml * DENSITY, 3));
    let money = crate::zips::currency_sign(goo);
    Obj(vec![
        ("model_layers_count", num(goo.layers.len() as f64)),
        ("cost", num(cost)),
        ("currency", Json::str(money.clone())),
        ("print_time", num(time)),
        ("volume", num(volume)),
        ("weight", num(weight)),
        (
            "sub_estimated_infos",
            Json::Arr(vec![Obj(vec![
                ("model_layers_count", layers),
                ("estimated_cost", num(cost)),
                ("estimated_cost_currency", Json::str(money)),
                ("estimated_time", num(time)),
                ("estimated_volume", num(volume)),
                ("estimated_weight", num(weight)),
            ])]),
        ),
    ])
}

fn software() -> String {
    format!("OffGrid Slicer v{}", env!("CARGO_PKG_VERSION"))
}

fn software_info() -> Json {
    let os = match std::env::consts::OS {
        "macos" => "osx",
        "windows" => "win",
        other => other,
    };
    let arch = match std::env::consts::ARCH {
        "aarch64" => "arm64",
        "x86_64" => "x64",
        other => other,
    };
    Json::Obj(vec![
        ("mark", Json::str("OffGrid Slicer")),
        ("opengl", Json::str("3.3-CoreProfile")),
        ("os", Json::str(format!("{os}-{arch}"))),
        ("version", Json::str(env!("CARGO_PKG_VERSION"))),
    ])
}

/// Lit pixels (the printer lights a pixel from grey 16 up), the islands
/// they make (touching sideways or corner to corner), the largest
/// island's pixels and the lit bounds.
fn islands(px: &[u8], w: usize) -> (usize, u32, usize, Option<[usize; 4]>) {
    let lit = |p: u8| p >> 4 != 0;
    let mut pieces = Pieces::default();
    let mut total = 0;
    let mut bounds: Option<[usize; 4]> = None;
    // Lit runs of the row before and this one: (start, end inclusive, piece).
    let mut before: Vec<(usize, usize, usize)> = Vec::new();
    let mut now: Vec<(usize, usize, usize)> = Vec::new();
    for (y, row) in px.chunks(w.max(1)).enumerate() {
        now.clear();
        let mut x = 0;
        while x < row.len() {
            if !lit(row[x]) {
                x += 1;
                continue;
            }
            let start = x;
            while x < row.len() && lit(row[x]) {
                x += 1;
            }
            now.push((start, x - 1, usize::MAX));
        }
        if let (Some(first), Some(last)) = (now.first(), now.last()) {
            let (x0, x1) = (first.0, last.1);
            bounds = Some(match bounds {
                None => [x0, y, x1, y],
                Some([a, b, c, _]) => [a.min(x0), b, c.max(x1), y],
            });
        }
        let mut j = 0;
        for r in &mut now {
            // Corner neighbours count: a run before touches when it
            // reaches one pixel past either end.
            while j < before.len() && before[j].1 + 1 < r.0 {
                j += 1;
            }
            let mut id = None;
            let mut k = j;
            while k < before.len() && before[k].0 <= r.1 + 1 {
                let b = before[k].2;
                id = Some(match id {
                    None => pieces.find(b),
                    Some(a) => pieces.join(a, b),
                });
                k += 1;
            }
            let id = id.unwrap_or_else(|| pieces.add());
            let len = r.1 + 1 - r.0;
            pieces.size[id] += len;
            total += len;
            r.2 = id;
        }
        std::mem::swap(&mut before, &mut now);
    }
    let roots = (0..pieces.size.len()).filter(|&i| pieces.parent[i] == i);
    let (count, largest) = roots.fold((0u32, 0usize), |(c, m), i| (c + 1, m.max(pieces.size[i])));
    (total, count, largest, bounds)
}

/// `calc_layer_volumes.data`: the print in slabs of about 0.2 mm (the top
/// 0.1 mm left out, as the printer expects), each slab's volume scaled so
/// the slabs add up to the print's volume in the printer's own units
/// (0.0011 ml each).
fn volumes(goo: &GooV3File, layers: &[Layer], ml: f64) -> Vec<u8> {
    let p = &goo.params;
    let [px, py] = pixel_mm(goo);
    let pixel_area = px * py;
    let thick = thicknesses(goo);
    let n = layers.len();
    let t0 = [thick[0], dec(p.layer_thickness_mm), 0.1]
        .into_iter()
        .find(|t| *t > 0.0)
        .unwrap_or(0.1);
    let per_entry = ((0.2 / t0).round() as usize).max(1);
    let left_out = ((0.1 / t0).round() as usize).max(1);
    let used = n.saturating_sub(left_out).max(1);
    let mut entries: Vec<(u32, f64, f64, f64)> = Vec::new();
    let mut z = 0.0;
    for start in (0..used).step_by(per_entry) {
        let end = (start + per_entry).min(used);
        let t: f64 = thick[start..end].iter().sum();
        let v: f64 = (start..end)
            .map(|i| layers[i].lit as f64 * pixel_area * thick[i])
            .sum();
        let at = if start == 0 { 0 } else { start - 1 };
        entries.push((at as u32, round(z, 3), round(t, 3), v));
        z += t;
    }
    let sum: f64 = entries.iter().map(|e| e.3).sum();
    let target = if ml > 0.0 { ml / 0.0011 } else { sum };
    let scale = Some(target / sum)
        .filter(|s| s.is_finite() && *s > 0.0)
        .unwrap_or(1.0);
    let mut out = Vec::with_capacity(16 + 48 * entries.len());
    out.extend_from_slice(&0x2025_1024u32.to_le_bytes());
    out.extend_from_slice(&0.2f32.to_le_bytes());
    out.extend_from_slice(&1u32.to_le_bytes());
    out.extend_from_slice(&(entries.len() as u32).to_le_bytes());
    for (at, z, t, v) in entries {
        out.extend_from_slice(&at.to_le_bytes());
        out.extend_from_slice(&(z as f32).to_le_bytes());
        out.extend_from_slice(&(t as f32).to_le_bytes());
        out.extend_from_slice(&[0; 32]);
        out.extend_from_slice(&(round(v * scale, 4) as f32).to_le_bytes());
    }
    out
}

/// `scene.slice`: the whole print's bounds, then per layer its Z, lit
/// area, bounds, island count and largest island (mm, mm²).
fn scene(goo: &GooV3File, layers: &[Layer]) -> Vec<u8> {
    let p = &goo.params;
    let [px, py] = pixel_mm(goo);
    let half = [dec(p.platform_x_mm) / 2.0, dec(p.platform_y_mm) / 2.0];
    // Pixel bounds to mm from the centre: [x0, y0, x1, y1].
    let mm_box = |b: Option<[usize; 4]>, places: i32| -> [f32; 4] {
        let [x, y, w, h] = match b {
            Some([x0, y0, x1, y1]) => [x0, y0, x1 + 1 - x0, y1 + 1 - y0].map(|v| v as f64),
            None => [0.0; 4],
        };
        let (x, y) = (round(x * px, 2) - half[0], round(y * py, 2) - half[1]);
        let (w, h) = (round(w * px, 2), round(h * py, 2));
        [x, y, x + w, y + h].map(|v| round(v, places) as f32)
    };
    let all = layers.iter().filter_map(|l| l.bounds).reduce(|a, b| {
        [
            a[0].min(b[0]),
            a[1].min(b[1]),
            a[2].max(b[2]),
            a[3].max(b[3]),
        ]
    });
    let mut out = Vec::with_capacity(400 + 64 * layers.len());
    let fixed = |out: &mut Vec<u8>, s: &str, len: usize| {
        let mut b = s.as_bytes()[..s.len().min(len - 1)].to_vec();
        b.resize(len, 0);
        out.extend_from_slice(&b);
    };
    let u32le = |out: &mut Vec<u8>, v: u32| out.extend_from_slice(&v.to_le_bytes());
    let f32le = |out: &mut Vec<u8>, v: f32| out.extend_from_slice(&v.to_le_bytes());
    fixed(&mut out, "ANYCUBIC-PWSZ", 16);
    fixed(&mut out, &software(), 64);
    for v in [3, 1, 0, 0] {
        u32le(&mut out, v);
    }
    f32le(&mut out, 1.0);
    u32le(&mut out, layers.len() as u32);
    let b = mm_box(all, 3);
    let top = goo.layers.last().map_or(0.0, |l| l.def.z_mm);
    for v in [b[0], b[1], 0.0, b[2], b[3], top] {
        f32le(&mut out, v);
    }
    u32le(&mut out, 0);
    out.extend_from_slice(&[0; 256]);
    out.extend_from_slice(b"<---");
    u32le(&mut out, layers.len() as u32);
    let area = px * py;
    for (l, g) in layers.iter().zip(&goo.layers) {
        f32le(&mut out, g.def.z_mm);
        f32le(&mut out, round(l.lit as f64 * area, 4) as f32);
        for v in mm_box(l.bounds, 4) {
            f32le(&mut out, v);
        }
        u32le(&mut out, l.islands);
        f32le(&mut out, round(l.largest as f64 * area, 4) as f32);
        out.extend_from_slice(&[0; 32]);
    }
    out.extend_from_slice(b"--->");
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::zips::test_goo;
    use rs_core::PrinterProfile;
    use rs_mesh::zip::ZipArchive;

    /// PW0 runs back to 4-bit greys, as the printer reads them.
    fn decode(data: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut i = 0;
        while i < data.len() {
            let c = data[i] >> 4;
            let n = if c == 0 || c == 15 {
                i += 1;
                usize::from(data[i - 1] & 0xF) << 8 | usize::from(data[i])
            } else {
                usize::from(data[i] & 0xF)
            };
            out.extend(std::iter::repeat_n(c * 17, n));
            i += 1;
        }
        out
    }

    fn f32_at(b: &[u8], at: usize) -> f32 {
        f32::from_le_bytes(b[at..at + 4].try_into().unwrap())
    }
    fn u32_at(b: &[u8], at: usize) -> u32 {
        u32::from_le_bytes(b[at..at + 4].try_into().unwrap())
    }

    #[test]
    fn anycubic_zips_hold_settings_layers_and_scene() {
        // 20 × 10 pixels of 1 mm.
        let printer = PrinterProfile::custom("Mono", [20, 10], [1000.0, 1000.0], 100.0, [false; 2]);
        let mut a = vec![0u8; 200];
        // Two islands: 3 × 2 and a lone pixel touching nothing; a grey
        // pixel too dim to light.
        for y in 2..4 {
            a[y * 20 + 4..y * 20 + 7].fill(255);
        }
        a[8 * 20 + 15] = 0x88;
        a[20] = 0x0F;
        let layers: Vec<Vec<u8>> = (0..10).map(|_| a.clone()).collect();
        let mut goo = test_goo(&printer, layers);
        goo.params.volume_mm3 = 1100.0;
        let d = photon_zip(&goo, ".PM7", &|_| ()).unwrap();
        let z = ZipArchive::parse(&d).unwrap();
        let text = |name: &str| String::from_utf8(z.read(name).unwrap()).unwrap();

        let pwsp = text("anycubic_photon_resins.pwsp");
        for want in [
            "\"name\": \"Anycubic Photon Mono M7\"",
            "\"key_suffix\": \"pm7\"",
            "\"picture\": \"AnycubicPhotonMonoM7.png\"",
            "\"xy_pixel\": 1000",
            "\"res_x\": 20",
            "\"currency\": \"€\"",
        ] {
            assert!(pwsp.contains(want), "{want} in {pwsp}");
        }
        // The print's settings go to the user resin only.
        let user = &pwsp[pwsp.find("\"user_resins\"").unwrap()..];
        let exposure = format!(
            "\"exposure_time\": {}",
            round(dec(goo.params.exposure_s), 2)
        );
        assert!(user.contains(&exposure), "{user}");
        assert!(pwsp.contains("\"exposure_time\": 3,"), "stock resin");

        let conf = text("layers_controller.conf");
        assert!(conf.contains("\"count\": 10"));
        assert_eq!(conf.matches("\"layer_index\"").count(), 10);
        assert!(text("print_info.json").contains("\"volume\": 1.1"));
        assert!(text("software_info.conf").contains("OffGrid Slicer"));
        assert!(text("lcd_function.json").contains("rerf_function"));
        for i in 0..3 {
            assert!(z.find(&format!("preview_images/preview_{i}.png")).is_some());
        }

        let mut want = a.clone();
        for v in &mut want {
            *v = (*v >> 4) * 17;
        }
        for i in 0..10 {
            let img = z.read(&format!("layer_images/layer_{i}.pw0Img")).unwrap();
            assert_eq!(decode(&img), want, "layer {i}");
        }

        let s = z.read("scene.slice").unwrap();
        assert_eq!(s.len(), 400 + 64 * 10);
        assert_eq!(&s[..14], b"ANYCUBIC-PWSZ\0");
        assert_eq!(u32_at(&s, 100), 10);
        // Lit box x 4..15, y 2..8 of a 20 × 10 mm screen.
        assert_eq!(
            [
                f32_at(&s, 104),
                f32_at(&s, 108),
                f32_at(&s, 116),
                f32_at(&s, 120)
            ],
            [-6.0, -3.0, 6.0, 4.0]
        );
        assert_eq!(&s[388..392], b"<---");
        let l0 = 396;
        assert_eq!(f32_at(&s, l0 + 4), 7.0, "area");
        assert_eq!(u32_at(&s, l0 + 24), 2, "islands");
        assert_eq!(f32_at(&s, l0 + 28), 6.0, "largest");
        assert_eq!(&s[s.len() - 4..], b"--->");

        let v = z.read("calc_layer_volumes.data").unwrap();
        assert_eq!(u32_at(&v, 0), 0x2025_1024);
        let entries = u32_at(&v, 12) as usize;
        assert_eq!(v.len(), 16 + 48 * entries);
        let sum: f32 = (0..entries).map(|e| f32_at(&v, 16 + 48 * e + 44)).sum();
        assert!((sum * 0.0011 - 1.1).abs() < 1e-3, "{sum}");

        let err = photon_zip(&goo, "pwmx", &|_| ()).unwrap_err().to_string();
        assert!(err.contains("not an Anycubic zip ending"), "{err}");
    }

    #[test]
    fn islands_join_at_corners() {
        // Diagonal pixels make one island; a gap makes two.
        let px = [255, 0, 0, 0, 0, 255, 0, 0, 0, 0, 0, 255];
        let (lit, count, largest, bounds) = islands(&px, 4);
        assert_eq!((lit, count, largest), (3, 2, 2));
        assert_eq!(bounds, Some([0, 0, 3, 2]));
    }
}
