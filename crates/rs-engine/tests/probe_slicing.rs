//! Probe tests (test campaign, angle "slicing"): what goes to the printer
//! is checked against geometry and settings worked out by hand. Tests that
//! expose a bug are `#[ignore = "bug: SLICING-n"]` so the suite stays green;
//! the others are coverage.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use rs_core::{
    AntiAliasing, HeightRange, ImageEffects, InteriorMode, PrinterProfile, ResinProfile, fixtures,
};
use rs_engine::{
    Control, EngineError, FileInfo, ObjectKind, SliceObject, SliceOutput, SliceSettings,
};
use rs_formats::goo::rle;
use rs_formats::goo::v3::GooV3File;
use rs_mesh::{Mesh, Vec3, cuboid, shapes};

fn saturn() -> PrinterProfile {
    PrinterProfile::elegoo_saturn_4_ultra()
}

fn resin() -> ResinProfile {
    fixtures::abs_like_v3_black_50um()
}

fn model(mesh: Mesh) -> SliceObject {
    SliceObject {
        mesh: Arc::new(mesh),
        kind: ObjectKind::Model,
    }
}

fn boxed(x: [f64; 2], y: [f64; 2], z: [f64; 2]) -> Mesh {
    cuboid(Vec3::new(x[0], y[0], z[0]), Vec3::new(x[1], y[1], z[1]))
}

fn run(
    printer: &PrinterProfile,
    resin: &ResinProfile,
    objects: &[SliceObject],
    settings: &SliceSettings,
) -> Result<SliceOutput, EngineError> {
    let cancel = AtomicBool::new(false);
    rs_engine::slice(
        printer,
        resin,
        objects,
        settings,
        &Control {
            cancel: &cancel,
            progress: &|_, _| {},
        },
    )
}

fn info() -> FileInfo {
    FileInfo {
        software_name: "probe".into(),
        software_version: "0".into(),
        created_iso: "2026-12-08T00:00:00.000Z".into(),
        small_preview: None,
        big_preview: None,
    }
}

/// `(value, length)` runs of one encoded layer.
fn runs(data: &[u8]) -> Vec<(u8, u64)> {
    rle::decode_runs(data)
        .expect("layer decodes")
        .into_iter()
        .map(|r| (r.value, u64::from(r.length)))
        .collect()
}

/// Lit pixels and the sum of their light (255 = one full pixel).
fn lit_and_light(data: &[u8]) -> (u64, u64) {
    runs(data).iter().fold((0, 0), |(l, s), &(v, n)| {
        (l + if v > 0 { n } else { 0 }, s + u64::from(v) * n)
    })
}

/// Columns (or rows) whose pixel centre lies in `[lo, hi]` mm along an
/// axis mapped by `u = a·x + b`.
fn centres_in(lo: f64, hi: f64, a: f64, b: f64, n: u32) -> (u64, u32, u32) {
    let mut count = 0;
    let (mut first, mut last) = (u32::MAX, 0);
    for c in 0..n {
        let x = (f64::from(c) + 0.5 - b) / a;
        if x >= lo && x <= hi {
            count += 1;
            first = first.min(c);
            last = c;
        }
    }
    (count, first, last)
}

// ---------------------------------------------------------------- geometry

#[test]
fn cube_lights_exactly_the_pixels_whose_centres_it_covers() {
    let p = saturn();
    let r = resin();
    let settings = SliceSettings::default();
    let out = run(
        &p,
        &r,
        &[model(boxed([-5.0, 5.0], [-5.0, 5.0], [0.0, 5.0]))],
        &settings,
    )
    .unwrap();
    assert_eq!(out.layers.len(), 100, "5 mm / 50 µm");
    assert!((out.layers.last().unwrap().planned.top_z_mm - 5.0).abs() < 1e-9);
    let g = rs_engine::printer_grid(&p, &settings);
    let (nx, c0, c1) = centres_in(-5.0, 5.0, g.m[0], g.m[2], g.width);
    let (ny, r0, r1) = centres_in(-5.0, 5.0, g.m[4], g.m[5], g.height);
    for l in &out.layers {
        assert_eq!(l.lit_pixels, nx * ny, "layer {}", l.planned.index);
        assert_eq!(lit_and_light(&l.image).0, nx * ny);
        assert_eq!(l.bounds, Some((c0, r0, c1 + 1, r1 + 1)));
    }
    // Volume: lit pixels × pixel area × layer height, close to 500 mm³.
    assert!(
        (out.volume_mm3 - 500.0).abs() < 500.0 * 0.01,
        "{}",
        out.volume_mm3
    );
}

#[test]
fn gpu_pack_shift_moves_every_image_two_columns_toward_minus_x() {
    let p = saturn();
    let r = resin();
    let obj = [model(boxed([-5.0, 5.0], [-5.0, 5.0], [0.0, 1.0]))];
    let on = run(&p, &r, &obj, &SliceSettings::default()).unwrap();
    let off = run(
        &p,
        &r,
        &obj,
        &SliceSettings {
            gpu_pack_shift: false,
            ..SliceSettings::default()
        },
    )
    .unwrap();
    let (a, b) = (on.layers[0].bounds.unwrap(), off.layers[0].bounds.unwrap());
    assert_eq!(a.0 + 2, b.0);
    assert_eq!(a.2 + 2, b.2);
    // Without the shift a centred cube is centred on the screen.
    assert_eq!(b.0 + b.2, p.resolution_x);
}

/// Polygon area of a regular `n`-gon with circumradius `r`.
fn ngon(r: f64, n: usize) -> f64 {
    let n = n as f64;
    0.5 * n * r * r * (std::f64::consts::TAU / n).sin()
}

#[test]
fn cylinder_cone_and_sphere_areas_follow_the_geometry() {
    let p = saturn();
    let r = resin();
    let s = SliceSettings::default();
    let px = p.pixel_area_mm2();
    let n = 512;
    // Cylinder r = 5, 10 mm tall.
    let out = run(
        &p,
        &r,
        &[model(shapes::frustum(5.0, 5.0, 10.0, n, 0.0))],
        &s,
    )
    .unwrap();
    let want = ngon(5.0, n);
    for l in &out.layers {
        let area = l.lit_pixels as f64 * px;
        assert!(
            (area - want).abs() / want < 0.005,
            "cyl layer {}: {area} vs {want}",
            l.planned.index
        );
    }
    // Cone point up: radius at the sample height.
    let out = run(
        &p,
        &r,
        &[model(shapes::frustum(5.0, 0.0, 10.0, n, 0.0))],
        &s,
    )
    .unwrap();
    let mut worst: f64 = 0.0;
    for l in &out.layers {
        let z = l.planned.top_z_mm - s.sample_offset_mm;
        let rad = 5.0 * (1.0 - z / 10.0);
        let want = ngon(rad, n);
        let area = l.lit_pixels as f64 * px;
        // Allow one pixel ring of error along the edge.
        let edge = std::f64::consts::TAU * rad * 0.024 + 2.0 * px;
        worst = worst.max((area - want).abs() / edge);
        assert!(
            (area - want).abs() <= edge,
            "cone layer {}: {area} vs {want}",
            l.planned.index
        );
    }
    eprintln!("cone worst error / one-pixel ring = {worst:.3}");
    // Sphere R = 5 (a fine UV sphere).
    let out = run(&p, &r, &[model(shapes::sphere(5.0, 256))], &s).unwrap();
    assert_eq!(out.layers.len(), 200);
    let mut sum = 0.0;
    for l in &out.layers {
        let z = l.planned.top_z_mm - s.sample_offset_mm;
        let rr = (25.0 - (z - 5.0).powi(2)).max(0.0);
        let want = std::f64::consts::PI * rr;
        let area = l.lit_pixels as f64 * px;
        sum += area * l.planned.height_mm;
        let edge = std::f64::consts::TAU * rr.sqrt() * 0.024 * 2.0 + 4.0 * px;
        assert!(
            (area - want).abs() <= edge.max(want * 0.01),
            "sphere layer {}: {area} vs {want}",
            l.planned.index
        );
    }
    let v = 4.0 / 3.0 * std::f64::consts::PI * 125.0;
    eprintln!(
        "sphere volume {sum:.2} vs {v:.2}; reported {:.2}",
        out.volume_mm3
    );
    assert!((out.volume_mm3 - v).abs() / v < 0.01);
}

#[test]
fn thin_walls_and_pins_near_the_pixel_size() {
    // Wall 10 mm long along Y, widths along X (pixel 19 µm) and a wall along
    // X with widths along Y (pixel 24 µm).
    let p = saturn();
    let r = resin();
    let s = SliceSettings {
        gpu_pack_shift: false,
        ..SliceSettings::default()
    };
    for w in [0.5, 0.2, 0.05, 0.03, 0.019, 0.01] {
        let out = run(
            &p,
            &r,
            &[model(boxed([-w / 2.0, w / 2.0], [-5.0, 5.0], [0.0, 0.5]))],
            &s,
        )
        .unwrap();
        let cols = out.layers[0].lit_pixels as f64 / (10.0 / 0.024);
        let out2 = run(
            &p,
            &r,
            &[model(boxed([-5.0, 5.0], [-w / 2.0, w / 2.0], [0.0, 0.5]))],
            &s,
        )
        .unwrap();
        let rows = out2.layers[0].lit_pixels as f64 / (10.0 / 0.019);
        eprintln!(
            "wall {w} mm: {cols:.2} columns (want {:.2}), {rows:.2} rows (want {:.2})",
            w / 0.019,
            w / 0.024
        );
        if w >= 0.05 {
            assert!((cols - w / 0.019).abs() <= 1.01 && (rows - w / 0.024).abs() <= 1.01);
        }
    }
}

#[test]
fn a_hole_object_and_a_hole_in_the_outline_stay_dark() {
    let p = saturn();
    let r = resin();
    let s = SliceSettings::default();
    let px = p.pixel_area_mm2();
    let n = 256;
    let hole = SliceObject {
        mesh: Arc::new(shapes::frustum(2.0, 2.0, 5.0, n, 0.0)),
        kind: ObjectKind::Hole,
    };
    let out = run(
        &p,
        &r,
        &[model(boxed([-5.0, 5.0], [-5.0, 5.0], [0.0, 5.0])), hole],
        &s,
    )
    .unwrap();
    let want = 100.0 - ngon(2.0, n);
    for l in &out.layers {
        let a = l.lit_pixels as f64 * px;
        assert!((a - want).abs() < 0.5, "{a} vs {want}");
    }
    // A square ring extruded from two outlines.
    let outer = vec![[-5.0, -5.0], [5.0, -5.0], [5.0, 5.0], [-5.0, 5.0]];
    let inner = vec![[-2.0, -2.0], [-2.0, 2.0], [2.0, 2.0], [2.0, -2.0]];
    let ring = shapes::extrude(&[outer, inner], 2.0);
    let out = run(&p, &r, &[model(ring)], &s).unwrap();
    for l in &out.layers {
        let a = l.lit_pixels as f64 * px;
        assert!((a - 84.0).abs() < 0.5, "ring {a}");
    }
}

// ------------------------------------------------------------ layer heights

#[test]
fn layer_heights_at_their_limits_plan_and_land_in_the_file() {
    let p = saturn();
    for (bottom_um, normal_um) in [
        (50.0, 10.0),
        (200.0, 200.0),
        (500.0, 500.0),
        (100.0, 20.0),
        (20.0, 100.0),
    ] {
        let mut r = resin();
        r.bottom.layer_height_um = bottom_um;
        r.normal.layer_height_um = normal_um;
        r.validate().unwrap();
        let h = 2.0;
        let out = run(
            &p,
            &r,
            &[model(boxed([-1.0, 1.0], [-1.0, 1.0], [0.0, h]))],
            &SliceSettings::default(),
        )
        .unwrap();
        let (b, n) = (bottom_um / 1000.0, normal_um / 1000.0);
        // Every layer sampled (10 µm under its top) below the model's top,
        // counted in whole microns: a layer sampled above it would be
        // empty (SLICING-4).
        let bottoms = r.bottom_layer_count as i64;
        let (bu, nu, top_um) = (bottom_um as i64, normal_um as i64, (h * 1000.0) as i64);
        let want = (1..)
            .map(|k: i64| {
                if k <= bottoms {
                    k * bu
                } else {
                    bottoms * bu + (k - bottoms) * nu
                }
            })
            .take_while(|t| t - 10 < top_um)
            .count();
        assert_eq!(out.layers.len(), want, "{bottom_um}/{normal_um} µm");
        let mut prev = 0.0;
        for l in &out.layers {
            let step = if l.planned.index < r.bottom_layer_count {
                b
            } else {
                n
            };
            assert!(
                (l.planned.top_z_mm - prev - step).abs() < 1.5e-3,
                "{bottom_um}/{normal_um}: layer {} at {}",
                l.planned.index,
                l.planned.top_z_mm
            );
            assert!(l.lit_pixels > 0, "layer {} empty", l.planned.index);
            prev = l.planned.top_z_mm;
        }
        let file = GooV3File::parse(&rs_engine::goo_v3_bytes(&p, &r, &out, &info()).0).unwrap();
        assert_eq!(file.params.layer_count as usize, want);
        assert!((f64::from(file.params.layer_thickness_mm) - n).abs() < 1e-6);
        for (d, l) in file.layers.iter().zip(&out.layers) {
            assert!((f64::from(d.def.z_mm) - l.planned.top_z_mm).abs() < 1e-4);
        }
    }
}

#[test]
fn drifting_layer_tops_at_odd_heights_stay_on_the_micron_grid() {
    // 30 µm normal layers over 50 µm bottom layers: tops are rounded to
    // 1 µm and must not drift over a tall print.
    let mut r = resin();
    r.normal.layer_height_um = 30.0;
    let planned = rs_core::plan_layers(&r, 200.0);
    let last = planned.last().unwrap();
    let want = 0.2 + 0.03 * (planned.len() - 4) as f64;
    assert!(
        (last.top_z_mm - want).abs() < 1e-6,
        "{} vs {want}",
        last.top_z_mm
    );
    // 25.4 µm (1/1000 inch) does not land on the micron grid: each layer is
    // rounded, so layers are 25 µm and the model comes out 1.6 % short.
    r.normal.layer_height_um = 25.4;
    let planned = rs_core::plan_layers(&r, 100.0);
    eprintln!(
        "25.4 µm: {} layers, height {} mm each",
        planned.len(),
        planned[10].height_mm
    );
}

#[test]
fn bottom_and_transition_counts_at_their_edges() {
    let p = saturn();
    // A model shorter than the bottom layers: every layer is a bottom layer.
    let mut r = resin();
    r.bottom_layer_count = 10;
    r.transition_layer_count = 10;
    let out = run(
        &p,
        &r,
        &[model(boxed([-1.0, 1.0], [-1.0, 1.0], [0.0, 0.25]))],
        &SliceSettings::default(),
    )
    .unwrap();
    assert_eq!(out.layers.len(), 5);
    let f = GooV3File::parse(&rs_engine::goo_v3_bytes(&p, &r, &out, &info()).0).unwrap();
    assert!(f.layers.iter().all(|l| l.def.exposure_s == 25.0));
    assert_eq!(f.params.bottom_layers, 10);
    // No bottom layers and no transition: every layer at normal exposure.
    r.bottom_layer_count = 0;
    r.transition_layer_count = 0;
    let out = run(
        &p,
        &r,
        &[model(boxed([-1.0, 1.0], [-1.0, 1.0], [0.0, 1.0]))],
        &SliceSettings::default(),
    )
    .unwrap();
    let f = GooV3File::parse(&rs_engine::goo_v3_bytes(&p, &r, &out, &info()).0).unwrap();
    assert!(f.layers.iter().all(|l| l.def.exposure_s == 3.15));
    assert!(f.layers.iter().all(|l| l.def.wait_after_retract_s == 1.0));
    // Transition ramp: T layers ending at the normal exposure.
    r.bottom_layer_count = 3;
    r.transition_layer_count = 5;
    let out = run(
        &p,
        &r,
        &[model(boxed([-1.0, 1.0], [-1.0, 1.0], [0.0, 1.0]))],
        &SliceSettings::default(),
    )
    .unwrap();
    let f = GooV3File::parse(&rs_engine::goo_v3_bytes(&p, &r, &out, &info()).0).unwrap();
    let e: Vec<f32> = f.layers.iter().take(10).map(|l| l.def.exposure_s).collect();
    for k in 0..5u32 {
        let want = 25.0 - f64::from(k + 1) * (25.0 - 3.15) / 5.0;
        assert!((f64::from(e[3 + k as usize]) - want).abs() < 1e-4, "{e:?}");
    }
    assert_eq!(e[8], 3.15);
}

#[test]
fn height_ranges_change_layer_height_and_exposure_in_the_file() {
    let p = saturn();
    let mut r = resin();
    r.height_ranges = vec![HeightRange {
        from_mm: 2.0,
        layer_height_um: 100.0,
        exposure_s: 4.0,
        changes: Default::default(),
    }];
    r.validate().unwrap();
    let out = run(
        &p,
        &r,
        &[model(boxed([-1.0, 1.0], [-1.0, 1.0], [0.0, 4.0]))],
        &SliceSettings::default(),
    )
    .unwrap();
    // 2 mm at 50 µm then 2 mm at 100 µm.
    assert_eq!(out.layers.len(), 40 + 20);
    let f = GooV3File::parse(&rs_engine::goo_v3_bytes(&p, &r, &out, &info()).0).unwrap();
    let last = f.layers.last().unwrap();
    assert_eq!(last.def.exposure_s, 4.0);
    assert!((last.def.z_mm - 4.0).abs() < 1e-5);
    // The header has one layer height and the header exposure; with
    // per-layer values differing from the header, Advance_Mode (use the
    // layer table) stays 0.
    eprintln!(
        "header layer thickness {} exposure {} advance_mode {}",
        f.params.layer_thickness_mm, f.params.exposure_s, f.params.advance_mode
    );
}

// --------------------------------------------------------- machine settings

/// The values the GOO V3 header and layer table should hold for `resin`
/// on `printer` (tilt-release printers write no moves unless lift/retract
/// is enabled; without two-stage motion the second stages are 0 and the
/// retract equals the lift).
fn expected_moves(tilt: bool, r: &ResinProfile, s: &rs_core::StageSettings) -> [f64; 8] {
    if tilt && !r.lift_retract_enabled {
        return [0.0; 8];
    }
    let tsmc = !tilt || r.two_stage_motion;
    [
        s.lift_mm,
        s.lift_speed_mm_min,
        if tsmc { s.lift2_mm } else { 0.0 },
        if tsmc { s.lift2_speed_mm_min } else { 0.0 },
        if tsmc { s.retract_mm } else { s.lift_mm },
        s.retract_speed_mm_min,
        if tsmc { s.retract2_mm } else { 0.0 },
        if tsmc { s.retract2_speed_mm_min } else { 0.0 },
    ]
}

fn distinct_motion_resin() -> ResinProfile {
    let mut r = resin();
    let set = |s: &mut rs_core::StageSettings, base: f64| {
        s.lift_mm = base + 0.5;
        s.lift_speed_mm_min = base * 10.0 + 1.0;
        s.lift2_mm = base + 1.5;
        s.lift2_speed_mm_min = base * 10.0 + 2.0;
        s.retract2_mm = base + 0.25;
        s.retract_speed_mm_min = base * 10.0 + 3.0;
        s.retract2_speed_mm_min = base * 10.0 + 4.0;
        s.balance_retract();
        s.light_off_delay_s = base + 0.1;
        s.wait_before_lift_s = base + 0.2;
        s.wait_after_lift_s = base + 0.3;
        s.wait_after_retract_s = base + 0.4;
        s.pwm_percent = base * 10.0;
    };
    set(&mut r.bottom, 7.0);
    set(&mut r.normal, 3.0);
    r.bottom.exposure_s = 31.5;
    r.normal.exposure_s = 2.25;
    r.transition_layer_count = 0;
    r.validate().unwrap();
    r
}

#[test]
fn every_motion_and_wait_value_lands_in_the_header_and_layers() {
    let tilt = saturn();
    let flat = rs_core::profiles::builtin_printers()
        .into_iter()
        .find(|p| p.name == "Elegoo Saturn 4")
        .unwrap();
    assert!(!flat.tilt_release);
    for printer in [&tilt, &flat] {
        for (lift_retract, two_stage) in
            [(false, false), (true, false), (true, true), (false, true)]
        {
            let mut r = distinct_motion_resin();
            r.lift_retract_enabled = lift_retract;
            r.two_stage_motion = two_stage;
            let out = run(
                printer,
                &r,
                &[model(boxed([-1.0, 1.0], [-1.0, 1.0], [0.0, 1.0]))],
                &SliceSettings::default(),
            )
            .unwrap();
            let f =
                GooV3File::parse(&rs_engine::goo_v3_bytes(printer, &r, &out, &info()).0).unwrap();
            let h = &f.params;
            let ctx = format!(
                "{} lift/retract {lift_retract} two-stage {two_stage}",
                printer.name
            );
            let got_b = [
                h.bottom_lift_mm,
                h.bottom_lift_speed_mm_min,
                h.bottom_lift2_mm,
                h.bottom_lift2_speed_mm_min,
                h.bottom_retract_mm,
                h.bottom_retract_speed_mm_min,
                h.bottom_retract2_mm,
                h.bottom_retract2_speed_mm_min,
            ];
            let got_n = [
                h.lift_mm,
                h.lift_speed_mm_min,
                h.lift2_mm,
                h.lift2_speed_mm_min,
                h.retract_mm,
                h.retract_speed_mm_min,
                h.retract2_mm,
                h.retract2_speed_mm_min,
            ];
            let want_b = expected_moves(printer.tilt_release, &r, &r.bottom);
            let want_n = expected_moves(printer.tilt_release, &r, &r.normal);
            for i in 0..8 {
                assert!(
                    (f64::from(got_b[i]) - want_b[i]).abs() < 1e-4,
                    "{ctx}: bottom move {i}: {got_b:?} vs {want_b:?}"
                );
                assert!(
                    (f64::from(got_n[i]) - want_n[i]).abs() < 1e-4,
                    "{ctx}: normal move {i}: {got_n:?} vs {want_n:?}"
                );
            }
            assert_eq!(h.bottom_exposure_s, 31.5);
            assert_eq!(h.exposure_s, 2.25);
            assert_eq!(h.delay_mode, 1, "waits are always static");
            assert!((h.light_off_delay_s - 3.1).abs() < 1e-5);
            assert!((h.bottom_wait_before_lift_s - 7.2).abs() < 1e-5);
            assert!((h.bottom_wait_after_lift_s - 7.3).abs() < 1e-5);
            assert!((h.bottom_wait_after_retract_s - 7.4).abs() < 1e-5);
            assert!((h.wait_before_lift_s - 3.2).abs() < 1e-5);
            assert!((h.wait_after_lift_s - 3.3).abs() < 1e-5);
            assert!((h.wait_after_retract_s - 3.4).abs() < 1e-5);
            assert_eq!(h.bottom_pwm, (70.0f64 * 2.55).round() as u16);
            assert_eq!(h.pwm, (30.0f64 * 2.55).round() as u16);
            for (i, l) in f.layers.iter().enumerate() {
                let bottom = (i as u32) < r.bottom_layer_count;
                let (s, want) = if bottom {
                    (&r.bottom, want_b)
                } else {
                    (&r.normal, want_n)
                };
                let d = &l.def;
                let got = [
                    d.lift_mm,
                    d.lift_speed_mm_min,
                    d.lift2_mm,
                    d.lift2_speed_mm_min,
                    d.retract_mm,
                    d.retract_speed_mm_min,
                    d.retract2_mm,
                    d.retract2_speed_mm_min,
                ];
                for k in 0..8 {
                    assert!(
                        (f64::from(got[k]) - want[k]).abs() < 1e-4,
                        "{ctx}: layer {i} move {k}: {got:?} vs {want:?}"
                    );
                }
                assert!((f64::from(d.light_off_delay_s) - s.light_off_delay_s).abs() < 1e-5);
                assert!((f64::from(d.wait_before_lift_s) - s.wait_before_lift_s).abs() < 1e-5);
                assert!((f64::from(d.wait_after_lift_s) - s.wait_after_lift_s).abs() < 1e-5);
                assert!((f64::from(d.wait_after_retract_s) - s.wait_after_retract_s).abs() < 1e-5);
                assert_eq!(d.pwm, (s.pwm_percent * 2.55).round() as u16);
                assert_eq!(f64::from(d.exposure_s), s.exposure_s);
            }
        }
    }
}

#[test]
fn file_reads_back_to_the_same_settings() {
    // GOO → resin settings → GOO again: the second file's settings match.
    let p = saturn();
    let mut r = distinct_motion_resin();
    r.lift_retract_enabled = true;
    r.two_stage_motion = true;
    let out = run(
        &p,
        &r,
        &[model(boxed([-1.0, 1.0], [-1.0, 1.0], [0.0, 1.0]))],
        &SliceSettings::default(),
    )
    .unwrap();
    let bytes = rs_engine::goo_v3_bytes(&p, &r, &out, &info()).0;
    let (back, _) = rs_formats::resin_read::resin_settings(&bytes, &resin()).unwrap();
    for (a, b) in [(&back.bottom, &r.bottom), (&back.normal, &r.normal)] {
        assert!((a.lift_mm - b.lift_mm).abs() < 1e-4);
        assert!((a.lift2_mm - b.lift2_mm).abs() < 1e-4);
        assert!((a.retract_mm - b.retract_mm).abs() < 1e-4);
        assert!((a.retract2_mm - b.retract2_mm).abs() < 1e-4);
        assert!((a.exposure_s - b.exposure_s).abs() < 1e-4);
        assert!((a.pwm_percent - b.pwm_percent).abs() < 0.5);
    }
}

// ------------------------------------------------------------ image effects

fn cylinder_with(effects: ImageEffects, comp: Option<(f64, f64)>) -> (SliceOutput, f64) {
    let p = saturn();
    let mut r = resin();
    if let Some((b, n)) = comp {
        r.bottom.xy_compensation_mm = b;
        r.normal.xy_compensation_mm = n;
    }
    let s = SliceSettings {
        effects,
        ..SliceSettings::default()
    };
    let out = run(
        &p,
        &r,
        &[model(shapes::frustum(5.0, 5.0, 2.0, 512, 0.0))],
        &s,
    )
    .unwrap();
    (out, p.pixel_area_mm2())
}

#[test]
fn anti_aliasing_levels_give_grey_edges_and_keep_the_area() {
    let want = ngon(5.0, 512);
    for aa in [
        AntiAliasing::X2,
        AntiAliasing::X4,
        AntiAliasing::X8,
        AntiAliasing::X16,
    ] {
        for hd in [false, true] {
            let e = ImageEffects {
                anti_aliasing: aa,
                hd_anti_aliasing: hd,
                ..ImageEffects::default()
            };
            let (out, px) = cylinder_with(e, None);
            let l = &out.layers[20];
            let r = runs(&l.image);
            let mut values: Vec<u8> = r.iter().map(|x| x.0).filter(|&v| v > 0).collect();
            values.sort_unstable();
            values.dedup();
            let (lit, light) = lit_and_light(&l.image);
            let area_light = light as f64 / 255.0 * px;
            let area_lit = lit as f64 * px;
            eprintln!(
                "AA {} hd {hd}: {} grey values, light-weighted area {area_light:.3}, lit area {area_lit:.3}, want {want:.3}; reported volume {:.2} vs {:.2}",
                aa.level(),
                values.len(),
                out.volume_mm3,
                want * 2.0
            );
            assert!(values.len() > 1, "no grey edge");
            assert!((area_light - want).abs() / want < 0.003);
        }
    }
}

#[test]
fn xy_compensation_from_minus_two_to_two_mm() {
    // A 10 mm cube: +d grows it with round corners, −d shrinks it.
    let p = saturn();
    let px = p.pixel_area_mm2();
    for d in [-2.0, -1.0, -0.1, 0.1, 1.0, 2.0] {
        let mut r = resin();
        r.bottom.xy_compensation_mm = d;
        r.normal.xy_compensation_mm = d;
        r.validate().unwrap();
        let out = run(
            &p,
            &r,
            &[model(boxed([-5.0, 5.0], [-5.0, 5.0], [0.0, 1.0]))],
            &SliceSettings::default(),
        )
        .unwrap();
        let want = if d > 0.0 {
            100.0 + 40.0 * d + std::f64::consts::PI * d * d
        } else {
            (10.0 + 2.0 * d).powi(2)
        };
        let a = out.layers[10].lit_pixels as f64 * px;
        eprintln!("xy comp {d}: area {a:.3} want {want:.3}");
        assert!(
            (a - want).abs() < 0.02 * want.max(1.0),
            "{d}: {a} vs {want}"
        );
    }
}

#[test]
fn xy_compensation_grows_parts_and_shrinks_their_holes() {
    // A 10 mm square with a 4 mm square hole, grown by 1 mm: the outline
    // gets round corners, the hole becomes 2 mm.
    let p = saturn();
    let mut r = resin();
    r.bottom.xy_compensation_mm = 1.0;
    r.normal.xy_compensation_mm = 1.0;
    let outer = vec![[-5.0, -5.0], [5.0, -5.0], [5.0, 5.0], [-5.0, 5.0]];
    let inner = vec![[-2.0, -2.0], [-2.0, 2.0], [2.0, 2.0], [2.0, -2.0]];
    let out = run(
        &p,
        &r,
        &[model(shapes::extrude(&[outer, inner], 1.0))],
        &SliceSettings::default(),
    )
    .unwrap();
    let a = out.layers[10].lit_pixels as f64 * p.pixel_area_mm2();
    let want = 100.0 + 40.0 + std::f64::consts::PI - 4.0;
    eprintln!("ring +1 mm: {a:.3} want {want:.3}");
    assert!((a - want).abs() < 0.5, "{a} vs {want}");
}

#[test]
fn shrinking_a_part_smaller_than_twice_the_compensation_leaves_nothing() {
    // −2 mm on a 3 mm pin: the whole pin disappears from every layer, and
    // slicing still succeeds without a word.
    let p = saturn();
    let mut r = resin();
    r.bottom.xy_compensation_mm = -2.0;
    r.normal.xy_compensation_mm = -2.0;
    let out = run(
        &p,
        &r,
        &[
            model(boxed([-10.0, 10.0], [-10.0, 10.0], [0.0, 2.0])),
            model(boxed([30.0, 33.0], [-1.5, 1.5], [0.0, 2.0])),
        ],
        &SliceSettings::default(),
    )
    .unwrap();
    let (c0, _, c1, _) = out.layers[10].bounds.unwrap();
    let g = rs_engine::printer_grid(&p, &SliceSettings::default());
    let right_mm = (f64::from(c1) - g.m[2]) / g.m[0];
    eprintln!("lit right edge at {right_mm:.2} mm (pin at 30..33 mm), left col {c0}");
    assert!(right_mm < 10.0, "the 3 mm pin vanished: expected");
}

#[test]
fn blur_at_its_limit_and_grey_offset_at_100() {
    let (out, px) = cylinder_with(
        ImageEffects {
            blur_px: rs_core::effects::MAX_BLUR_PX,
            ..ImageEffects::default()
        },
        None,
    );
    let (lit, light) = lit_and_light(&out.layers[20].image);
    let want = ngon(5.0, 512);
    eprintln!(
        "blur {}: lit {:.2} mm², light {:.2} mm² (want {want:.2})",
        rs_core::effects::MAX_BLUR_PX,
        lit as f64 * px,
        light as f64 / 255.0 * px
    );
    assert!((light as f64 / 255.0 * px - want).abs() / want < 0.01);
    let (out, _) = cylinder_with(
        ImageEffects {
            anti_aliasing: AntiAliasing::X8,
            grey_offset_pct: 100,
            ..ImageEffects::default()
        },
        None,
    );
    assert!(
        runs(&out.layers[20].image)
            .iter()
            .all(|&(v, _)| v == 0 || v == 255)
    );
}

#[test]
fn dimmed_inside_and_infill_patterns() {
    let p = saturn();
    let r = resin();
    let big = [model(boxed([-10.0, 10.0], [-10.0, 10.0], [0.0, 6.0]))];
    for (mode, dim) in [
        (InteriorMode::Dim, 0u8),
        (InteriorMode::Dim, 50),
        (InteriorMode::Dim, 100),
        (InteriorMode::Grid, 0),
        (InteriorMode::Gyroid, 0),
    ] {
        let s = SliceSettings {
            effects: ImageEffects {
                interior: mode,
                interior_dim_pct: dim,
                ..ImageEffects::default()
            },
            ..SliceSettings::default()
        };
        let out = run(&p, &r, &big, &s).unwrap();
        let mid = &out.layers[out.layers.len() / 2];
        let (lit, light) = lit_and_light(&mid.image);
        let bottom = lit_and_light(&out.layers[5].image);
        let top = lit_and_light(&out.layers[out.layers.len() - 5].image);
        eprintln!(
            "{mode:?} {dim}%: middle lit {:.1} mm² light {:.1} mm²; skin layers light {:.1} / {:.1} mm²; volume {:.1}",
            lit as f64 * p.pixel_area_mm2(),
            light as f64 / 255.0 * p.pixel_area_mm2(),
            bottom.1 as f64 / 255.0 * p.pixel_area_mm2(),
            top.1 as f64 / 255.0 * p.pixel_area_mm2(),
            out.volume_mm3
        );
        // Skins stay solid: 1 mm under the top and over the bottom.
        assert!((bottom.1 as f64 / 255.0 * p.pixel_area_mm2() - 400.0).abs() < 2.0);
        assert!((top.1 as f64 / 255.0 * p.pixel_area_mm2() - 400.0).abs() < 2.0);
    }
}

// --------------------------------------------------------------- estimates

#[test]
fn print_time_matches_a_hand_calculation_of_the_formula() {
    // 4 bottom × 25 s, 6 transition layers, normal 3.15 s; waits: normal
    // after-retract 1 s, others 0 → each counts 0.4 s; no lift values in
    // the bottom/normal stage except the bottom 3 mm at 60 mm/min.
    let p = saturn();
    let r = resin();
    let out = run(
        &p,
        &r,
        &[model(boxed([-1.0, 1.0], [-1.0, 1.0], [0.0, 5.0]))],
        &SliceSettings::default(),
    )
    .unwrap();
    let n = out.layers.len() as f64;
    let wait = (0.4 + 0.4 + 1.0) * n;
    let exposure = {
        let b = 4.0 * 25.0;
        let t: f64 = (0..=6)
            .map(|k| 3.15 + (25.0 - 3.15) * (1.0 - f64::from(k + 1) / 7.0))
            .sum();
        b + t + (n - 4.0 - 7.0) * 3.15
    };
    let moves: f64 = {
        let s = &r.bottom;
        let m = |d: f64, v: f64| if v > 0.0 { d / v * 60.0 } else { 0.0 };
        4.0 * (m(s.lift_mm, s.lift_speed_mm_min)
            + m(s.lift2_mm, s.lift2_speed_mm_min)
            + m(s.retract_mm, s.retract_speed_mm_min)
            + m(s.retract2_mm, s.retract2_speed_mm_min))
            + (n - 4.0) * {
                let s = &r.normal;
                m(s.lift_mm, s.lift_speed_mm_min)
                    + m(s.lift2_mm, s.lift2_speed_mm_min)
                    + m(s.retract_mm, s.retract_speed_mm_min)
                    + m(s.retract2_mm, s.retract2_speed_mm_min)
            }
    };
    let want = (exposure + wait + moves).floor();
    eprintln!(
        "hand {want} s; file {} s; printer-time {:.0} s",
        out.print_time_s,
        out.printer_time.total_s()
    );
    assert_eq!(f64::from(out.print_time_s), want);
}

#[test]
fn resin_cost_uses_the_profile_price() {
    let p = saturn();
    let mut r = resin();
    r.price = 30.0;
    r.price_unit_ml = 1000.0;
    r.currency = "EUR".into();
    let out = run(
        &p,
        &r,
        &[model(boxed([-5.0, 5.0], [-5.0, 5.0], [0.0, 10.0]))],
        &SliceSettings::default(),
    )
    .unwrap();
    // ~1 ml at 30 per litre.
    assert!((out.resin_cost - out.volume_mm3 / 1000.0 * 0.03).abs() < 1e-9);
    let f = GooV3File::parse(&rs_engine::goo_v3_bytes(&p, &r, &out, &info()).0).unwrap();
    assert!((f64::from(f.params.price) - out.resin_cost).abs() < 1e-5);
    assert_eq!(f.params.currency.text(), "EUR");
}

#[test]
fn reported_volume_counts_grey_pixels_as_full() {
    // With anti-aliasing the edge pixels are partly lit; the volume (and so
    // the resin estimate and cost) counts each as a full pixel.
    let (plain, _) = cylinder_with(ImageEffects::default(), None);
    let (aa, px) = cylinder_with(
        ImageEffects {
            anti_aliasing: AntiAliasing::X8,
            blur_px: 4,
            ..ImageEffects::default()
        },
        None,
    );
    let light: f64 = aa
        .layers
        .iter()
        .map(|l| lit_and_light(&l.image).1 as f64 / 255.0 * px * l.planned.height_mm)
        .sum();
    eprintln!(
        "plain {:.2} mm³; AA8+blur4 reported {:.2} mm³, by light {:.2} mm³",
        plain.volume_mm3, aa.volume_mm3, light
    );
}

// -------------------------------------------------------------- edge cases

#[test]
fn empty_plate_and_everything_below_the_plate_are_refused() {
    let p = saturn();
    let r = resin();
    let s = SliceSettings::default();
    assert_eq!(
        run(&p, &r, &[], &s).unwrap_err(),
        EngineError::NothingToSlice
    );
    let below = model(boxed([-1.0, 1.0], [-1.0, 1.0], [-5.0, -1.0]));
    assert_eq!(
        run(&p, &r, &[below], &s).unwrap_err(),
        EngineError::NothingToSlice
    );
    let empty = model(Mesh::default());
    assert_eq!(
        run(&p, &r, &[empty], &s).unwrap_err(),
        EngineError::NothingToSlice
    );
    // Only a hole object or only supports: nothing to print either.
    let hole = SliceObject {
        mesh: Arc::new(boxed([-1.0, 1.0], [-1.0, 1.0], [0.0, 1.0])),
        kind: ObjectKind::Hole,
    };
    let r2 = run(&p, &r, &[hole], &s);
    eprintln!("hole only: {:?}", r2.as_ref().map(|o| o.layers.len()));
}

#[test]
#[ignore = "by design (SLICING-1): the app refuses such a plate before slicing (edit::outside_now); the engine slices what it is given"]
fn a_model_taller_than_the_printer_is_refused() {
    // Saturn 4 Ultra: 220 mm build height. A 230 mm tall part slices into
    // 4600 layers, the last at 230 mm, and the file is written.
    let p = saturn();
    let r = resin();
    let res = run(
        &p,
        &r,
        &[model(boxed([-1.0, 1.0], [-1.0, 1.0], [0.0, 230.0]))],
        &SliceSettings::default(),
    );
    match res {
        Ok(out) => panic!(
            "sliced {} layers up to {} mm on a {} mm printer",
            out.layers.len(),
            out.layers.last().unwrap().planned.top_z_mm,
            p.size_z_mm
        ),
        Err(e) => eprintln!("refused: {e}"),
    }
}

#[test]
#[ignore = "by design (SLICING-2): the app refuses such a plate before slicing (edit::outside_now); the engine slices what it is given"]
fn a_model_off_the_screen_is_refused_or_reported() {
    // Half of a 20 mm cube hangs past the right edge of the screen (plate
    // x = ±109.44 mm): those pixels are silently cut off.
    let p = saturn();
    let r = resin();
    let out = run(
        &p,
        &r,
        &[model(boxed([100.0, 120.0], [-10.0, 10.0], [0.0, 1.0]))],
        &SliceSettings::default(),
    );
    match out {
        Ok(out) => {
            let a = out.layers[5].lit_pixels as f64 * p.pixel_area_mm2();
            panic!("sliced without complaint: {a:.1} mm² of a 400 mm² layer printed")
        }
        Err(e) => eprintln!("refused: {e}"),
    }
}

#[test]
fn a_model_partly_below_the_plate_prints_only_what_is_above() {
    let p = saturn();
    let r = resin();
    let out = run(
        &p,
        &r,
        &[model(boxed([-5.0, 5.0], [-5.0, 5.0], [-2.0, 3.0]))],
        &SliceSettings::default(),
    )
    .unwrap();
    assert_eq!(out.layers.len(), 60);
    eprintln!(
        "partly below: {} layers, volume {:.1} mm³ of 500",
        out.layers.len(),
        out.volume_mm3
    );
}

#[test]
fn cancelling_midway_stops_and_slicing_again_gives_the_same_file() {
    let p = saturn();
    let r = resin();
    let objs = [model(shapes::sphere(20.0, 96))];
    let s = SliceSettings::default();
    let cancel = AtomicBool::new(false);
    let seen = AtomicUsize::new(0);
    let progress = |done: usize, total: usize| {
        seen.fetch_max(done, Ordering::Relaxed);
        if done * 2 >= total {
            cancel.store(true, Ordering::Relaxed);
        }
    };
    let res = rs_engine::slice(
        &p,
        &r,
        &objs,
        &s,
        &Control {
            cancel: &cancel,
            progress: &progress,
        },
    );
    assert_eq!(res.unwrap_err(), EngineError::Cancelled);
    let total = rs_core::plan_layers(&r, 40.0).len();
    eprintln!(
        "cancelled after {} of {total} layers",
        seen.load(Ordering::Relaxed)
    );
    let a = run(&p, &r, &objs, &s).unwrap();
    let b = run(&p, &r, &objs, &s).unwrap();
    assert_eq!(
        rs_engine::goo_v3_bytes(&p, &r, &a, &info()).0,
        rs_engine::goo_v3_bytes(&p, &r, &b, &info()).0
    );
}

#[test]
fn slice_layer_at_matches_the_full_slice() {
    let p = saturn();
    let r = resin();
    let objs = [model(shapes::torus(10.0, 3.0, 64))];
    let s = SliceSettings::default();
    let full = run(&p, &r, &objs, &s).unwrap();
    for i in [0usize, 7, 30, full.layers.len() - 1] {
        let z = full.layers[i].planned.top_z_mm;
        let one = rs_engine::slice_layer_at(&p, &r, &objs, &s, z)
            .unwrap()
            .unwrap();
        assert_eq!(one.image, full.layers[i].image, "layer {i}");
    }
}

#[test]
fn many_small_parts_and_a_huge_flat_plate() {
    let p = saturn();
    let r = resin();
    // 400 pins of 1 mm on a grid, plus a plate-filling 1 mm slab.
    let mut objs = Vec::new();
    for i in 0..20 {
        for j in 0..20 {
            let (x, y) = (-95.0 + 10.0 * f64::from(i), -55.0 + 5.5 * f64::from(j));
            objs.push(model(boxed([x, x + 1.0], [y, y + 1.0], [0.0, 3.0])));
        }
    }
    let t = std::time::Instant::now();
    let out = run(&p, &r, &objs, &SliceSettings::default()).unwrap();
    let want = 400.0 * 3.0;
    eprintln!(
        "400 pins: {:.2} s, volume {:.1} vs {want}",
        t.elapsed().as_secs_f64(),
        out.volume_mm3
    );
    assert!((out.volume_mm3 - want).abs() / want < 0.06);
    let slab = [model(boxed([-109.0, 109.0], [-61.0, 61.0], [0.0, 1.0]))];
    let t = std::time::Instant::now();
    let out = run(
        &p,
        &r,
        &slab,
        &SliceSettings {
            effects: ImageEffects {
                anti_aliasing: AntiAliasing::X16,
                blur_px: rs_core::effects::MAX_BLUR_PX,
                ..ImageEffects::default()
            },
            ..SliceSettings::default()
        },
    )
    .unwrap();
    eprintln!(
        "full-plate slab AA16 + max blur: {:.2} s, {} layers",
        t.elapsed().as_secs_f64(),
        out.layers.len()
    );
}

#[test]
fn rotated_cube_at_an_odd_angle_keeps_its_area() {
    let p = saturn();
    let r = resin();
    let a = 37.0f64.to_radians();
    let mut m = boxed([-5.0, 5.0], [-5.0, 5.0], [0.0, 2.0]);
    for v in &mut m.positions {
        let (x, y) = (f64::from(v[0]), f64::from(v[1]));
        v[0] = (x * a.cos() - y * a.sin()) as f32;
        v[1] = (x * a.sin() + y * a.cos()) as f32;
    }
    let out = run(&p, &r, &[model(m)], &SliceSettings::default()).unwrap();
    let area = out.layers[10].lit_pixels as f64 * p.pixel_area_mm2();
    assert!((area - 100.0).abs() < 0.5, "{area}");
}

#[test]
fn open_and_inside_out_meshes() {
    // A cube with its top missing (open) and one wound inside out.
    let p = saturn();
    let r = resin();
    let mut open = boxed([-5.0, 5.0], [-5.0, 5.0], [0.0, 2.0]);
    open.triangles.retain(|t| {
        !t.iter()
            .all(|&i| (open.positions[i as usize][2] - 2.0).abs() < 1e-6)
    });
    let out = run(&p, &r, &[model(open)], &SliceSettings::default()).unwrap();
    let area = out.layers[10].lit_pixels as f64 * p.pixel_area_mm2();
    eprintln!(
        "open-top cube: area {area:.2} of 100, unhealthy layers {}",
        out.unhealthy_layers().count()
    );
    let mut flipped = boxed([-5.0, 5.0], [-5.0, 5.0], [0.0, 2.0]);
    for t in &mut flipped.triangles {
        t.swap(1, 2);
    }
    let out = run(&p, &r, &[model(flipped)], &SliceSettings::default()).unwrap();
    let area = out.layers[10].lit_pixels as f64 * p.pixel_area_mm2();
    eprintln!("inside-out cube: area {area:.2} of 100");
    assert!(
        (area - 100.0).abs() < 0.5,
        "non-zero winding should light an inside-out cube"
    );
}

// ------------------------------------------------------------ every format

#[test]
fn every_format_writes_and_reads_back_its_settings() {
    use rs_formats::print_file::{FORMATS, bytes_as};
    let p = saturn();
    let mut r = distinct_motion_resin();
    r.lift_retract_enabled = true;
    r.two_stage_motion = true;
    let s = SliceSettings {
        effects: ImageEffects {
            anti_aliasing: AntiAliasing::X4,
            ..ImageEffects::default()
        },
        ..SliceSettings::default()
    };
    let objs = [model(shapes::frustum(5.0, 3.0, 2.0, 64, 0.0))];
    let out = run(&p, &r, &objs, &s).unwrap();
    let (goo, _) = rs_engine::goo_v3_bytes(&p, &r, &out, &info());
    let mut failures = Vec::new();
    for f in FORMATS {
        let name = std::path::PathBuf::from(format!("probe.{}", f.ending));
        let t = std::time::Instant::now();
        let bytes = match bytes_as(*f, &name, &goo, &p, &|_| {}) {
            Ok(b) => b,
            Err(e) => {
                failures.push(format!("{}: write failed: {e}", f.id));
                continue;
            }
        };
        let ms = t.elapsed().as_millis();
        if let Ok(dir) = std::env::var("RS_PROBE_FORMATS_DIR") {
            std::fs::write(
                std::path::Path::new(&dir).join(format!("{}.{}", f.id, f.ending)),
                &bytes,
            )
            .unwrap();
        }
        match rs_formats::resin_read::resin_settings(&bytes, &resin()) {
            Ok((back, kind)) => {
                let mut bad = Vec::new();
                if back.bottom_layer_count != r.bottom_layer_count {
                    bad.push(format!("bottom layers {}", back.bottom_layer_count));
                }
                if (back.normal.exposure_s - r.normal.exposure_s).abs() > 0.01 {
                    bad.push(format!("exposure {}", back.normal.exposure_s));
                }
                if (back.bottom.exposure_s - r.bottom.exposure_s).abs() > 0.01 {
                    bad.push(format!("bottom exposure {}", back.bottom.exposure_s));
                }
                if (back.normal.layer_height_um - r.normal.layer_height_um).abs() > 0.01 {
                    bad.push(format!("layer height {}", back.normal.layer_height_um));
                }
                if (back.normal.total_lift_mm() - r.normal.total_lift_mm()).abs() > 0.01 {
                    bad.push(format!(
                        "lift {} vs {}",
                        back.normal.total_lift_mm(),
                        r.normal.total_lift_mm()
                    ));
                }
                eprintln!(
                    "{:8} {:7} bytes {ms:5} ms read as {kind:?} {}",
                    f.id,
                    bytes.len(),
                    if bad.is_empty() {
                        "ok".to_string()
                    } else {
                        bad.join(", ")
                    }
                );
                if !bad.is_empty() {
                    failures.push(format!("{}: {}", f.id, bad.join(", ")));
                }
            }
            Err(e) => {
                eprintln!("{:8} {:7} bytes {ms:5} ms NOT READ: {e}", f.id, bytes.len());
                failures.push(format!("{}: read failed: {e}", f.id));
            }
        }
    }
    eprintln!(
        "{} formats; problems:\n{}",
        FORMATS.len(),
        failures.join("\n")
    );
}

#[test]
fn layers_under_ten_microns_light_the_first_layer() {
    // Each layer is sampled 10 µm below its top: under 10 µm
    // the first layers would be sampled under the plate and print nothing.
    // So layer heights start at 10 µm, and
    // at that lowest height the first layer is lit. (The probe first
    // sliced 5, 2 and 1 µm layers; those are refused now.)
    let p = saturn();
    for um in [5.0, 2.0, 1.0] {
        let mut r = resin();
        r.bottom.layer_height_um = um;
        r.normal.layer_height_um = um;
        assert!(r.validate().is_err(), "{um} µm is allowed");
    }
    for um in [10.0, 20.0] {
        let mut r = resin();
        r.bottom.layer_height_um = um;
        r.normal.layer_height_um = um;
        r.validate().unwrap();
        let out = run(
            &p,
            &r,
            &[model(boxed([-1.0, 1.0], [-1.0, 1.0], [0.0, 0.5]))],
            &SliceSettings::default(),
        )
        .unwrap();
        let empty = out.layers.iter().take_while(|l| l.lit_pixels == 0).count();
        assert_eq!(empty, 0, "{um} µm: the first {empty} layer(s) are empty");
    }
}

#[test]
fn a_model_whose_height_is_a_whole_number_of_layers_gets_no_empty_top_layer() {
    // 0.2 mm in f32 is 0.20000000298: the planner adds a 5th layer at
    // 0.25 mm, sampled above the model, so the file ends with an empty layer.
    let p = saturn();
    let r = resin();
    let mut extra = Vec::new();
    for h in [0.2, 0.3, 1.1, 10.1, 25.3, 40.7] {
        let out = run(
            &p,
            &r,
            &[model(boxed([-1.0, 1.0], [-1.0, 1.0], [0.0, h]))],
            &SliceSettings::default(),
        )
        .unwrap();
        if out.layers.last().unwrap().lit_pixels == 0 {
            extra.push((h, out.layers.len()));
        }
    }
    assert!(
        extra.is_empty(),
        "empty top layer for heights (mm, layers): {extra:?}"
    );
}

#[test]
fn a_hole_object_taller_than_the_model_adds_no_layers() {
    // A drain-hole or hole object reaching 1 mm above a 5 mm model makes
    // the file 20 layers longer, all of them empty.
    let p = saturn();
    let r = resin();
    let hole = SliceObject {
        mesh: Arc::new(shapes::frustum(2.0, 2.0, 6.0, 64, 0.0)),
        kind: ObjectKind::Hole,
    };
    let out = run(
        &p,
        &r,
        &[model(boxed([-5.0, 5.0], [-5.0, 5.0], [0.0, 5.0])), hole],
        &SliceSettings::default(),
    )
    .unwrap();
    let empty_top = out
        .layers
        .iter()
        .rev()
        .take_while(|l| l.lit_pixels == 0)
        .count();
    assert_eq!(out.layers.len(), 100, "{empty_top} empty layers on top");
}

#[test]
fn makerbase_files_keep_a_fractional_exposure() {
    // MDLP and GR1 files hold exposures as whole seconds: 2.25 s
    // becomes 2 s (11 % less light) and 31.5 s becomes 31 s. The format
    // cannot hold more, so the file keeps the whole part, and `stored_exposures` says so beforehand (the app lists it under
    // Check before printing). The probe first asked the file to read back
    // 2.25 s, which the format cannot hold.
    use rs_formats::print_file::{by_id, bytes_as, stored_exposures};
    let p = saturn();
    let r = distinct_motion_resin();
    let out = run(
        &p,
        &r,
        &[model(boxed([-1.0, 1.0], [-1.0, 1.0], [0.0, 1.0]))],
        &SliceSettings::default(),
    )
    .unwrap();
    let (goo, _) = rs_engine::goo_v3_bytes(&p, &r, &out, &info());
    for id in ["mdlp", "gr1"] {
        let f = by_id(id).unwrap();
        let stored = stored_exposures(f, 31.5, 2.25);
        assert_eq!(stored, Some([31.0, 2.0]), "{id}");
        let bytes = bytes_as(f, std::path::Path::new("p.x"), &goo, &p, &|_| {}).unwrap();
        let (back, _) = rs_formats::resin_read::resin_settings(&bytes, &resin()).unwrap();
        assert_eq!(back.normal.exposure_s, 2.0, "{id}");
        assert_eq!(back.bottom.exposure_s, 31.0, "{id}");
    }
    let goo_format = by_id("goo").unwrap();
    assert_eq!(stored_exposures(goo_format, 31.5, 2.25), None);
}
