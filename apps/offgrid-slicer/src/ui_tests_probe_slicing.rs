//! Probe tests (test campaign, angle "slicing"): slicing and print files
//! through the app as a person and an agent use it. Tests exposing a bug
//! are `#[ignore = "bug: SLICING-n"]`; the rest are coverage.

use serde_json::json;

use crate::ui_tests::Harness;
use rs_formats::goo::v3::GooV3File;

/// A fresh, empty folder of its own for one test.
fn folder(name: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("rs-probe-slicing-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn to_export(h: &mut Harness) {
    h.click("2  Preview");
    h.settle();
    let t0 = std::time::Instant::now();
    while h.app.slice_job.is_some() {
        assert!(
            t0.elapsed().as_secs() < crate::ui_tests::HANG_SECS,
            "slicing never ended"
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
        h.step(Vec::new());
    }
    h.settle();
}

fn message(h: &Harness) -> String {
    h.app
        .message
        .as_ref()
        .map(|m| m.0.clone())
        .unwrap_or_default()
}

/// The GOO the app writes holds exactly the slice and the chosen resin's
/// values.
#[test]
fn exported_goo_holds_the_slice_and_the_resin_values() {
    let mut h = Harness::new();
    h.add_block([20.0, 10.0, 4.0]);
    to_export(&mut h);
    let dir = folder("goo");
    let path = dir.join("block.goo");
    h.agent_ok("export_print_file", json!({"path": path}));
    let bytes = std::fs::read(&path).unwrap();
    let s = h.app.sliced.as_ref().unwrap();
    assert!(bytes == *s.goo, "file differs from the slice");
    let f = GooV3File::parse(&bytes).unwrap();
    let r = &h.app.resin;
    assert_eq!(f.params.layer_count as usize, s.layers.len());
    assert!((f64::from(f.params.exposure_s) - r.normal.exposure_s).abs() < 1e-5);
    assert!((f64::from(f.params.bottom_exposure_s) - r.bottom.exposure_s).abs() < 1e-5);
    assert_eq!(f.params.bottom_layers, r.bottom_layer_count);
    assert_eq!(f.params.print_time_s, s.print_time_s);
    assert_eq!(f.header.printer_name.text(), h.app.printer.name);
    assert!((f64::from(f.params.volume_mm3) - s.volume_mm3).abs() < 1.0);
    // 4 mm tall at the resin's layer height.
    let top = f.layers.last().unwrap().def.z_mm;
    assert!((f64::from(top) - 4.0).abs() < 0.06, "{top}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A changed exposure after slicing must not reach the file with the old
/// value: the slice is redone first.
#[test]
fn a_settings_change_after_slicing_reaches_the_file() {
    let mut h = Harness::new();
    h.add_block([10.0, 10.0, 2.0]);
    to_export(&mut h);
    let before = h.app.sliced.as_ref().unwrap().version;
    h.app.resin.normal.exposure_s += 0.5;
    h.app.changed();
    h.step(Vec::new());
    to_export(&mut h);
    let s = h.app.sliced.as_ref().unwrap();
    assert_ne!(s.version, before);
    let f = GooV3File::parse(&s.goo).unwrap();
    assert!((f64::from(f.params.exposure_s) - h.app.resin.normal.exposure_s).abs() < 1e-5);
}

// Folder permissions as numbers are Unix's.
#[cfg(unix)]
#[test]
fn export_into_a_read_only_folder_says_so_and_leaves_no_file() {
    use std::os::unix::fs::PermissionsExt;
    let mut h = Harness::new();
    h.add_block([10.0, 10.0, 2.0]);
    to_export(&mut h);
    let dir = folder("readonly");
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o555)).unwrap();
    for name in ["plate.goo", "plate.ctb", "plate.zip"] {
        let path = dir.join(name);
        let r = h.agent("export_print_file", json!({"path": path}));
        eprintln!("{name}: {r:?}");
        let e = r.expect_err("writing into a read-only folder must fail");
        assert!(e.contains("Could not write"), "{e}");
        assert!(!path.exists());
    }
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn overwriting_an_existing_print_file_needs_overwrite() {
    let mut h = Harness::new();
    h.add_block([10.0, 10.0, 2.0]);
    to_export(&mut h);
    let dir = folder("overwrite");
    let path = dir.join("plate.goo");
    std::fs::write(&path, b"keep me").unwrap();
    let e = h
        .agent("export_print_file", json!({"path": path}))
        .unwrap_err();
    assert!(e.contains("overwrite"), "{e}");
    assert_eq!(std::fs::read(&path).unwrap(), b"keep me");
    h.agent_ok(
        "export_print_file",
        json!({"path": path, "overwrite": true}),
    );
    assert!(GooV3File::parse(&std::fs::read(&path).unwrap()).is_ok());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_empty_plate_has_nothing_to_export() {
    let mut h = Harness::new();
    to_export(&mut h);
    assert!(h.app.sliced.is_none());
    assert!(h.has("Add a model to slice."), "{:?}", h.labels());
    let dir = folder("empty");
    let e = h
        .agent("export_print_file", json!({"path": dir.join("x.goo")}))
        .unwrap_err();
    eprintln!("empty plate export: {e}");
    // P on an empty plate.
    h.key(eframe::egui::Modifiers::NONE, eframe::egui::Key::P);
    h.settle();
    eprintln!("P on an empty plate: {}", message(&h));
    assert!(!message(&h).is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

/// A model taller than the printer (Saturn 4 Ultra: 220 mm) must not
/// become a print file: P refuses ("Not sliced: … do not fit"), but the
/// Export step slices and exports it with layers past the top.
#[test]
fn a_model_taller_than_the_printer_cannot_be_exported() {
    let mut h = Harness::new();
    h.add_block([10.0, 10.0, 230.0]);
    to_export(&mut h);
    let dir = folder("tall");
    let path = dir.join("tall.goo");
    let r = h.agent("export_print_file", json!({"path": path}));
    let msg = message(&h);
    let _ = std::fs::remove_dir_all(&dir);
    if r.is_ok() {
        let s = h.app.sliced.as_ref().unwrap();
        panic!(
            "exported {} layers up to {:.1} mm for a {} mm printer; message: {msg}",
            s.layers.len(),
            s.layers.last().unwrap().top_z_mm,
            h.app.printer.size_z_mm
        );
    }
}

/// A model reaching past the screen edge: the part outside is cut off in
/// the file.
#[test]
fn a_model_reaching_off_the_screen_cannot_be_exported() {
    let mut h = Harness::new();
    let id = h.add_block([20.0, 20.0, 3.0]);
    h.agent_ok(
        "set_model_placement",
        json!({"id": id, "position": [100.0, 0.0, 0.0]}),
    );
    h.settle();
    to_export(&mut h);
    let outside = crate::edit::outside_plate(&h.app);
    let dir = folder("offscreen");
    let r = h.agent("export_print_file", json!({"path": dir.join("off.goo")}));
    let _ = std::fs::remove_dir_all(&dir);
    if r.is_ok() {
        let s = h.app.sliced.as_ref().unwrap();
        panic!(
            "exported with {} model(s) outside; {:.0} mm³ of 1200 mm³ printed",
            outside.len(),
            s.volume_mm3
        );
    }
}

/// A model pushed partly under the plate: what the app does with it.
#[test]
fn a_model_pushed_below_the_plate() {
    let mut h = Harness::new();
    let id = h.add_block([10.0, 10.0, 6.0]);
    let r = h.agent(
        "set_model_placement",
        json!({"id": id, "position": [0.0, 0.0, -3.0]}),
    );
    h.settle();
    let state = h.agent_ok("get_state", json!({}));
    eprintln!(
        "set z = -3: {r:?}; bounds now {}",
        state["models"][0]["bounds_mm"]
    );
    to_export(&mut h);
    let checks = crate::panels::export_checks(&mut h.app);
    let s = h.app.sliced.as_ref().unwrap();
    eprintln!(
        "sliced {} layers, {:.0} mm³ of 600 mm³; warnings {checks:?}",
        s.layers.len(),
        s.volume_mm3,
    );
    let min_z = state["models"][0]["bounds_mm"][0][2].as_f64().unwrap();
    assert!(
        min_z >= -1e-6 || s.volume_mm3 > 590.0,
        "part of the model was cut off silently"
    );
}

/// Start slicing a slow plate, ask for the state while it runs, then cancel.
fn slice_then_cancel(h: &mut Harness) {
    // Slow on purpose: a plate-wide slab with the heaviest image effects.
    h.app.settings.prefs.effects.anti_aliasing = rs_core::AntiAliasing::X16;
    h.app.settings.prefs.effects.blur_px = rs_core::effects::MAX_BLUR_PX;
    h.add_block([200.0, 110.0, 2.0]);
    h.click("2  Preview");
    let t0 = std::time::Instant::now();
    loop {
        h.step(Vec::new());
        if h.app
            .slice_job
            .as_ref()
            .is_some_and(|j| j.progress() > 0.05)
        {
            break;
        }
        // Bounded by the harness's hang limit, not a guess at how fast a
        // busy machine slices.
        assert!(
            t0.elapsed().as_secs() < crate::ui_tests::HANG_SECS,
            "slicing did not start"
        );
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    // An agent asks for the state while slicing: it answers at once.
    let t = std::time::Instant::now();
    let state = h.agent_ok("get_state", json!({}));
    eprintln!(
        "get_state while slicing: {} ms; busy {:?}",
        t.elapsed().as_millis(),
        state.get("busy")
    );
    assert!(t.elapsed().as_millis() < 2000);
    assert!(state["busy"].to_string().contains("Slicing"), "{state}");
    assert!(h.has("Cancel"), "{:?}", h.labels());
    // The status-bar Cancel button sits outside what the harness can scroll
    // to; do what it does.
    h.app.slice_job.as_ref().unwrap().cancel();
    let t0 = std::time::Instant::now();
    while h.app.slice_job.is_some() {
        assert!(
            t0.elapsed().as_secs() < crate::ui_tests::HANG_SECS,
            "cancel did not stop the slice"
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
        h.step(Vec::new());
    }
    h.settle();
    eprintln!(
        "after cancel ({} ms): message {:?}; sliced {}",
        t0.elapsed().as_millis(),
        message(h),
        h.app.sliced.is_some()
    );
}

/// Cancel a slice halfway: it stops quickly, says so and leaves no slice;
/// P slices again.
#[test]
fn cancelling_a_slice_stops_it_and_p_slices_again() {
    let mut h = Harness::new();
    slice_then_cancel(&mut h);
    assert!(h.app.sliced.is_none());
    assert!(message(&h).contains("cancelled"), "{}", message(&h));
    // The heavy effects only slowed the first slice enough to cancel it. P
    // tilts the slab (a smaller area to peel each layer), which makes it
    // many times taller: with them that slice takes minutes.
    h.app.settings.prefs.effects = Default::default();
    h.key(eframe::egui::Modifiers::NONE, eframe::egui::Key::P);
    // Until nothing is left running: P's steps, then the slice it goes on
    // to. However slow the machine, the slice is there when that ends; if
    // P never slices, the busy list empties without one.
    h.settle();
    assert!(
        h.app.sliced.is_some(),
        "P did not slice again: preparing {}, cancelled for {:?}, plate version {}, message {:?}",
        crate::magic::running(&h.app),
        h.app.slice_cancelled,
        h.app.version,
        message(&h)
    );
    eprintln!("after P: {:?}", message(&h));
}

/// After a cancel, coming back to the Export step (or an agent exporting)
/// must be able to slice the unchanged plate again.
#[test]
fn the_export_step_slices_again_after_a_cancel() {
    let mut h = Harness::new();
    slice_then_cancel(&mut h);
    h.click("1  Prepare");
    h.settle();
    to_export(&mut h);
    let path = folder("cancelled").join("after-cancel.goo");
    let r = h.agent("export_print_file", json!({"path": path}));
    eprintln!(
        "back on Export: sliced {}; agent export: {r:?}",
        h.app.sliced.is_some()
    );
    assert!(
        h.app.sliced.is_some() || r.is_ok(),
        "the Export step does not slice again after a cancel, and the agent is told to open it"
    );
}

/// Several plates, one empty: one file per plate with models, each its own.
#[test]
fn every_plate_exports_its_own_file() {
    let mut h = Harness::new();
    h.add_block([10.0, 10.0, 1.0]);
    crate::plates::add(&mut h.app);
    h.settle();
    crate::plates::add(&mut h.app);
    h.add_block([10.0, 10.0, 2.0]);
    crate::plates::add(&mut h.app);
    h.add_block([10.0, 10.0, 3.0]);
    h.settle();
    assert_eq!(h.app.plates.count(), 4);
    let dir = folder("plates");
    crate::plates::export_all(&mut h.app, dir.clone());
    let t0 = std::time::Instant::now();
    while h.app.plate_export.is_some() {
        assert!(
            t0.elapsed().as_secs() < crate::ui_tests::HANG_SECS,
            "plate export never ended"
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
        h.step(Vec::new());
    }
    eprintln!("plates: {}", message(&h));
    let mut files: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    files.sort();
    let mut heights = Vec::new();
    for f in &files {
        let g = GooV3File::parse(&std::fs::read(f).unwrap()).unwrap();
        heights.push((
            f.file_name().unwrap().to_string_lossy().into_owned(),
            g.layers.last().unwrap().def.z_mm,
        ));
    }
    eprintln!("{heights:?}");
    assert_eq!(files.len(), 3);
    let mut z: Vec<f32> = heights.iter().map(|h| h.1).collect();
    z.sort_by(f32::total_cmp);
    assert_eq!(z, vec![1.0, 2.0, 3.0]);
    let _ = std::fs::remove_dir_all(&dir);
}

/// The layer heights a person can type, at their limits, slice and land in
/// the file.
#[test]
fn layer_height_limits_from_print_settings() {
    for um in [10.0, 200.0] {
        let mut h = Harness::new();
        h.app.resin.normal.layer_height_um = um;
        h.app.resin.bottom.layer_height_um = um;
        h.app.changed();
        h.add_block([10.0, 10.0, 2.0]);
        to_export(&mut h);
        let s = h.app.sliced.as_ref().expect("sliced");
        let want = (2.0 / (um / 1000.0)).round() as usize;
        assert_eq!(s.layers.len(), want, "{um} µm");
        let f = GooV3File::parse(&s.goo).unwrap();
        assert!((f64::from(f.params.layer_thickness_mm) - um / 1000.0).abs() < 1e-6);
    }
}
