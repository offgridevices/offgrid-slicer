//! Probe tests (test campaign, angle "import"): files from disk to models
//! on the plate, broken meshes through to sliced layers, repair, batches,
//! the file watcher and odd file names. Tests marked
//! `#[ignore = "bug: IMPORT-n"]` show a problem listed in the campaign
//! report; the rest are coverage.

use std::path::{Path, PathBuf};

use rs_mesh::{Mesh, Vec3, cuboid};
use serde_json::json;

use crate::ui_tests::Harness;

fn v(x: f64, y: f64, z: f64) -> Vec3 {
    Vec3::new(x, y, z)
}

fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("rs-probe-import-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn write_stl(path: &Path, m: &Mesh) {
    std::fs::write(path, rs_mesh::io::stl::stl_binary_bytes(m).unwrap()).unwrap();
}

fn models(h: &Harness) -> Vec<&rs_scene::SceneObject> {
    h.app
        .scene
        .objects
        .iter()
        .filter(|o| o.kind == rs_scene::ObjectKind::Model)
        .collect()
}

/// What slicing the plate gives: resin volume (mm³), layers whose
/// outlines had gaps, and the lit area's width and depth (mm).
struct Slice {
    volume: f64,
    open_layers: usize,
    width: f64,
    depth: f64,
    layers: usize,
}

fn slice(h: &mut Harness) -> Slice {
    let ctx = h.ctx.clone();
    crate::panels::start_slice(&mut h.app, &ctx).expect("slices");
    h.settle();
    let msg = h.app.message.clone();
    let s = h
        .app
        .sliced
        .as_ref()
        .unwrap_or_else(|| panic!("not sliced: {msg:?}"));
    let c = s.crop.unwrap();
    let px = h.app.printer.size_x_mm / f64::from(h.app.printer.resolution_x);
    let py = h.app.printer.size_y_mm / f64::from(h.app.printer.resolution_y);
    Slice {
        volume: s.volume_mm3,
        open_layers: s.open_contour_layers,
        // The crop has a 40-pixel margin each side.
        width: f64::from(c.col1 - c.col0).max(80.0) * px - 80.0 * px,
        depth: f64::from(c.row1 - c.row0).max(80.0) * py - 80.0 * py,
        layers: s.layers.len(),
    }
}

/// Slice `mesh` alone on the plate.
fn slice_mesh(mesh: Mesh) -> Slice {
    let mut h = Harness::new();
    h.add_mesh(mesh);
    slice(&mut h)
}

fn cube10() -> Mesh {
    cuboid(v(0.0, 0.0, 0.0), v(10.0, 10.0, 10.0))
}

fn close(a: f64, b: f64, rel: f64) -> bool {
    (a - b).abs() <= rel * b.abs().max(1e-9)
}

// ----- broken meshes, sliced ---------------------------------------------------

/// A clean 10 mm cube: 1000 mm³, 10 × 10 mm. The baseline for the rest.
#[test]
fn clean_cube_slices_to_its_volume() {
    let s = slice_mesh(cube10());
    eprintln!(
        "clean: {:.1} mm³, {:.2} × {:.2} mm, {} layers, {} open",
        s.volume, s.width, s.depth, s.layers, s.open_layers
    );
    assert!(close(s.volume, 1000.0, 0.03), "{}", s.volume);
    assert_eq!(s.open_layers, 0);
}

/// Broken meshes as files come: each should slice to about the cube it
/// means, with nothing lit outside it.
#[test]
fn broken_cubes_slice_sensibly() {
    let mut report = Vec::new();
    let mut bad = Vec::new();
    let cases: Vec<(&str, Mesh, f64)> = vec![
        (
            "top face missing",
            {
                let mut m = cube10();
                m.triangles.drain(2..4);
                m
            },
            1000.0,
        ),
        (
            "one side face missing",
            {
                let mut m = cube10();
                m.triangles.drain(4..6);
                m
            },
            1000.0,
        ),
        (
            "one side triangle flipped",
            {
                let mut m = cube10();
                m.triangles[4].swap(1, 2);
                m
            },
            1000.0,
        ),
        (
            "whole cube inside out",
            {
                let mut m = cube10();
                for t in &mut m.triangles {
                    t.swap(1, 2);
                }
                m
            },
            1000.0,
        ),
        (
            "every triangle twice",
            {
                let mut m = cube10();
                let t = m.triangles.clone();
                m.triangles.extend(t);
                m
            },
            1000.0,
        ),
        (
            "two cubes overlapping (not merged)",
            {
                let mut m = cube10();
                m.append(&cuboid(v(5.0, 0.0, 0.0), v(15.0, 10.0, 10.0)));
                m
            },
            1500.0,
        ),
        (
            "small cube inside a big one, both outward",
            {
                let mut m = cube10();
                m.append(&cuboid(v(3.0, 3.0, 3.0), v(7.0, 7.0, 7.0)));
                m
            },
            1000.0,
        ),
        (
            "two cubes sharing an edge (non-manifold)",
            {
                let mut m = cube10();
                m.append(&cuboid(v(10.0, 10.0, 0.0), v(20.0, 20.0, 10.0)));
                m
            },
            2000.0,
        ),
    ];
    for (name, mesh, want) in cases {
        let r = rs_mesh::analyze(&mesh);
        let s = slice_mesh(mesh);
        let line = format!(
            "{name}: {:.0} mm³ (want {want:.0}), lit {:.1} × {:.1} mm, open layers {}/{}, mesh open edges {} flipped {} non-manifold {}",
            s.volume,
            s.width,
            s.depth,
            s.open_layers,
            s.layers,
            r.open_edges,
            r.inconsistent_edges,
            r.non_manifold_edges
        );
        eprintln!("{line}");
        let wide = if want > 1600.0 {
            20.0
        } else if want > 1100.0 {
            15.0
        } else {
            10.0
        };
        if !close(s.volume, want, 0.05) || s.width > wide + 0.5 {
            bad.push(line.clone());
        }
        report.push(line);
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

/// A properly hollowed model (outer shell out, sealed cavity wound in)
/// slices hollow.
#[test]
fn sealed_hollow_slices_hollow() {
    let mut m = cuboid(v(0.0, 0.0, 0.0), v(20.0, 20.0, 20.0));
    let mut cavity = cuboid(v(2.0, 2.0, 2.0), v(18.0, 18.0, 18.0));
    for t in &mut cavity.triangles {
        t.swap(1, 2);
    }
    m.append(&cavity);
    let s = slice_mesh(m);
    eprintln!("hollow: {:.0} mm³ (want 3904)", s.volume);
    assert!(close(s.volume, 3904.0, 0.05), "{}", s.volume);
}

/// Repairing that hollow with the default repair settings makes it
/// solid: 3904 mm³ of resin becomes 8000 (and the print a solid block).
#[test]
fn repair_keeps_a_hollow_hollow() {
    let mut m = cuboid(v(0.0, 0.0, 0.0), v(20.0, 20.0, 20.0));
    let mut cavity = cuboid(v(2.0, 2.0, 2.0), v(18.0, 18.0, 18.0));
    for t in &mut cavity.triangles {
        t.swap(1, 2);
    }
    m.append(&cavity);
    let mut h = Harness::new();
    let id = h.add_mesh(m);
    h.agent_ok("click", json!({"name": "Repair"}));
    h.agent_ok("click", json!({"name": "Check and repair"}));
    h.settle();
    let note = h.app.message.clone();
    let after = rs_mesh::analyze(&h.app.scene.object(id).unwrap().mesh);
    let s = slice(&mut h);
    eprintln!(
        "after repair: mesh volume {:.0}, sliced {:.0} mm³; {note:?}",
        after.signed_volume, s.volume
    );
    assert!(close(s.volume, 3904.0, 0.05), "{}", s.volume);
}

/// A flat sheet with no thickness (a single plane of triangles) and a
/// line of degenerate triangles slice to nothing and say so, not crash.
#[test]
fn zero_thickness_meshes_do_not_crash() {
    let sheet = Mesh::new(
        vec![
            [0.0, 0.0, 5.0],
            [10.0, 0.0, 5.0],
            [10.0, 10.0, 5.0],
            [0.0, 10.0, 5.0],
        ],
        vec![[0, 1, 2], [0, 2, 3]],
    );
    let mut h = Harness::new();
    h.add_mesh(sheet);
    let ctx = h.ctx.clone();
    crate::panels::start_slice(&mut h.app, &ctx).expect("slices");
    h.settle();
    eprintln!(
        "sheet: sliced {:?}, message {:?}",
        h.app
            .sliced
            .as_ref()
            .map(|s| (s.layers.len(), s.volume_mm3)),
        h.app.message
    );
    let mut h = Harness::new();
    h.add_mesh(Mesh::new(
        vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [2.0, 0.0, 0.0]],
        vec![[0, 1, 2]],
    ));
    crate::panels::start_slice(&mut h.app, &ctx).expect("slices");
    h.settle();
    eprintln!("line: message {:?}", h.app.message);
}

// ----- importing files ---------------------------------------------------------

/// Opening three files where the middle one is broken: the two good ones
/// should come in and the broken one be named. Today the whole batch is
/// dropped.
#[test]
fn one_broken_file_does_not_sink_the_batch() {
    let d = dir("batch");
    let (a, b, c) = (d.join("a.stl"), d.join("broken.stl"), d.join("c.stl"));
    write_stl(&a, &cube10());
    std::fs::write(&b, b"not a model").unwrap();
    write_stl(&c, &cuboid(v(0.0, 0.0, 0.0), v(5.0, 5.0, 5.0)));
    let mut h = Harness::new();
    let r = h.agent_ok("open_files", json!({"paths": [a, b, c]}));
    eprintln!("{r}");
    let names: Vec<String> = models(&h).iter().map(|o| o.name.clone()).collect();
    assert_eq!(names.len(), 2, "{names:?}; {r}");
    std::fs::remove_dir_all(&d).ok();
}

/// Dropping a second file while the first is still importing: it is
/// silently ignored today.
#[test]
fn a_second_drop_during_an_import_is_not_lost() {
    let d = dir("second");
    let (a, b) = (d.join("first.stl"), d.join("second.stl"));
    write_stl(&a, &cube10());
    write_stl(&b, &cube10());
    let mut h = Harness::new();
    let ctx = h.ctx.clone();
    h.app.open_paths(&ctx, vec![a]);
    h.app.open_paths(&ctx, vec![b]);
    h.settle();
    let names: Vec<String> = models(&h).iter().map(|o| o.name.clone()).collect();
    assert_eq!(names.len(), 2, "{names:?}");
    std::fs::remove_dir_all(&d).ok();
}

/// The same file twice: two models, distinct names, side by side.
#[test]
fn the_same_file_twice() {
    let d = dir("twice");
    let a = d.join("part.stl");
    write_stl(&a, &cube10());
    let mut h = Harness::new();
    h.agent_ok("open_files", json!({"paths": [a, a]}));
    h.agent_ok("open_files", json!({"paths": [a]}));
    let m = models(&h);
    let names: Vec<&str> = m.iter().map(|o| o.name.as_str()).collect();
    eprintln!("{names:?}");
    assert_eq!(m.len(), 3);
    let mut uniq = names.clone();
    uniq.sort_unstable();
    uniq.dedup();
    assert_eq!(uniq.len(), 3, "{names:?}");
    assert!(crate::edit::overlapping(&mut h.app).is_empty());
    std::fs::remove_dir_all(&d).ok();
}

/// File names with spaces, accents, CJK and emoji: imported, named after
/// the file, and watched.
#[test]
fn unicode_and_spaces_in_file_names() {
    let d = dir("unicode");
    let names = [
        "Drache grün – v2 (final).stl",
        "龍 dragon.obj",
        "🐉 test.3mf",
        "  leading space.stl",
    ];
    let mesh = cube10();
    for n in names {
        let p = d.join(n);
        let bytes = if n.ends_with(".obj") {
            rs_mesh::io::obj::obj_bytes(&[("dragon", &mesh)]).unwrap()
        } else if n.ends_with(".3mf") {
            rs_mesh::io::threemf::threemf_bytes(&[rs_mesh::io::threemf::ThreeMfObject {
                name: "Ünïcode",
                mesh: &mesh,
                transform: rs_mesh::Mat4::IDENTITY,
            }])
            .unwrap()
        } else {
            rs_mesh::io::stl::stl_binary_bytes(&mesh).unwrap()
        };
        std::fs::write(&p, bytes).unwrap();
    }
    let mut h = Harness::new();
    let paths: Vec<PathBuf> = names.iter().map(|n| d.join(n)).collect();
    let r = h.agent_ok("open_files", json!({"paths": paths}));
    let got: Vec<String> = models(&h).iter().map(|o| o.name.clone()).collect();
    eprintln!("{got:?} {r}");
    assert_eq!(got.len(), 4, "{r}");
    assert!(
        got.iter().any(|n| n == "Drache grün – v2 (final)"),
        "{got:?}"
    );
    assert_eq!(h.app.watch.sources.len(), 4);
    std::fs::remove_dir_all(&d).ok();
}

/// An OBJ made of several objects that form one model (a figure's body
/// on its base, as Blender exports it): the parts should stay where the
/// file puts them relative to each other, as one model. Today each
/// part becomes its own model, dropped to the plate and set beside the
/// others.
#[test]
fn multi_object_obj_stays_assembled() {
    let d = dir("objparts");
    let base = cuboid(v(0.0, 0.0, 0.0), v(20.0, 20.0, 4.0));
    let body = cuboid(v(5.0, 5.0, 4.0), v(15.0, 15.0, 30.0));
    let p = d.join("figure.obj");
    std::fs::write(
        &p,
        rs_mesh::io::obj::obj_bytes(&[("base", &base), ("body", &body)]).unwrap(),
    )
    .unwrap();
    let mut h = Harness::new();
    h.agent_ok("open_files", json!({"paths": [p]}));
    let m = models(&h);
    let parts: Vec<(String, rs_mesh::Aabb)> = m
        .iter()
        .map(|o| (o.name.clone(), o.world_bounds()))
        .collect();
    for (n, b) in &parts {
        eprintln!("{n}: {:?} .. {:?}", b.min, b.max);
    }
    // One model, or two whose body still stands on the base.
    let body_bottom = parts
        .iter()
        .find(|(n, _)| n == "body")
        .map_or(4.0, |(_, b)| b.min.z);
    assert!(
        (body_bottom - 4.0).abs() < 1e-3,
        "body dropped to {body_bottom}"
    );
    std::fs::remove_dir_all(&d).ok();
}

/// A 3MF of two build items stacked (a two-part model from CAD) keeps
/// the parts' layout: each item's transform is applied as placed.
#[test]
fn multi_item_3mf_keeps_its_layout() {
    let d = dir("3mfparts");
    let base = cuboid(v(0.0, 0.0, 0.0), v(20.0, 20.0, 4.0));
    let body = cuboid(v(0.0, 0.0, 0.0), v(10.0, 10.0, 26.0));
    let p = d.join("assembly.3mf");
    use rs_mesh::io::threemf::{ThreeMfObject, threemf_bytes};
    std::fs::write(
        &p,
        threemf_bytes(&[
            ThreeMfObject {
                name: "base",
                mesh: &base,
                transform: rs_mesh::Mat4::IDENTITY,
            },
            ThreeMfObject {
                name: "body",
                mesh: &body,
                transform: rs_mesh::Mat4::translation(v(5.0, 5.0, 4.0)),
            },
        ])
        .unwrap(),
    )
    .unwrap();
    let mut h = Harness::new();
    h.agent_ok("open_files", json!({"paths": [p]}));
    let m = models(&h);
    let b: Vec<(String, rs_mesh::Aabb)> = m
        .iter()
        .map(|o| (o.name.clone(), o.world_bounds()))
        .collect();
    for (n, x) in &b {
        eprintln!("{n}: {:?} .. {:?}", x.min, x.max);
    }
    let base_b = b.iter().find(|(n, _)| n == "base").unwrap().1;
    let body_b = b.iter().find(|(n, _)| n == "body").unwrap().1;
    assert!(
        (body_b.min.z - base_b.max.z).abs() < 1e-3,
        "body not on the base"
    );
    assert!(
        (body_b.min.x - base_b.min.x - 5.0).abs() < 1e-3,
        "body moved sideways"
    );
    std::fs::remove_dir_all(&d).ok();
}

/// A model saved far from the origin (CAD coordinates) lands on the
/// plate: centred, standing on z = 0.
#[test]
fn far_off_model_lands_on_the_plate() {
    let d = dir("far");
    let p = d.join("far.stl");
    write_stl(
        &p,
        &cuboid(v(5000.0, -3000.0, 250.0), v(5010.0, -2990.0, 270.0)),
    );
    let mut h = Harness::new();
    h.agent_ok("open_files", json!({"paths": [p]}));
    let b = models(&h)[0].world_bounds();
    eprintln!("far model now {:?} .. {:?}", b.min, b.max);
    assert!(b.min.z.abs() < 1e-6, "{b:?}");
    assert!(
        b.center().x.abs() < 1.0 && b.center().y.abs() < 1.0,
        "{b:?}"
    );
    let size = b.size();
    assert!((size - v(10.0, 10.0, 20.0)).length() < 1e-3, "{size:?}");
    std::fs::remove_dir_all(&d).ok();
}

/// A model bigger than the Saturn 4 Ultra (218.88 × 122.88 × 220 mm):
/// importing it should say so at once.
#[test]
fn oversize_model_is_flagged_on_import() {
    let d = dir("huge");
    let p = d.join("huge.stl");
    write_stl(&p, &cuboid(v(0.0, 0.0, 0.0), v(300.0, 50.0, 250.0)));
    let mut h = Harness::new();
    let r = h.agent_ok("open_files", json!({"paths": [p]}));
    h.settle();
    let labels = h.labels().join(" | ");
    eprintln!("reply {r}\nmessage {:?}", h.app.message);
    let said = labels.to_lowercase();
    let flagged = said.contains("too big")
        || said.contains("outside")
        || said.contains("does not fit")
        || said.contains("sticks out");
    assert!(flagged, "nothing says it is too big: {labels}");
    std::fs::remove_dir_all(&d).ok();
}

/// A 1-inch cube exported in inches reads as a 1 mm cube, without
/// asking; recorded for the report.
#[test]
fn tiny_model_imports_at_file_size() {
    let d = dir("tiny");
    let p = d.join("inch.stl");
    write_stl(&p, &cuboid(v(0.0, 0.0, 0.0), v(1.0, 1.0, 1.0)));
    let mut h = Harness::new();
    let r = h.agent_ok("open_files", json!({"paths": [p]}));
    let b = models(&h)[0].world_bounds();
    eprintln!("tiny: {:?}; {r}", b.size());
    assert!((b.size().x - 1.0).abs() < 1e-6);
    std::fs::remove_dir_all(&d).ok();
}

// ----- the file watcher ---------------------------------------------------------

fn wait_for_change(h: &mut Harness, id: u64) -> bool {
    for _ in 0..300 {
        let scene = &h.app.scene;
        h.app.watch.look(|i| scene.object(i).is_some(), true);
        if h.app.watch.changed.contains(&id) {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    false
}

/// A file saved again (bigger) is noticed; Reload keeps where the model
/// sits on the plate, on z = 0.
#[test]
fn reload_a_changed_file_keeps_its_place() {
    let d = dir("reload");
    let p = d.join("part.stl");
    write_stl(&p, &cube10());
    let mut h = Harness::new();
    h.agent_ok("open_files", json!({"paths": [p]}));
    let id = models(&h)[0].id;
    let mut pl = h.app.placements[&id];
    pl.pos[0] = 40.0;
    pl.pos[1] = -20.0;
    h.app.placements.insert(id, pl);
    h.app.apply_placement(id);
    // Save it again as a taller part (different size, so the stamp moves).
    write_stl(&p, &cuboid(v(0.0, 0.0, 0.0), v(10.0, 10.0, 30.0)));
    assert!(wait_for_change(&mut h, id), "change not noticed");
    let note = crate::watch::reload(&mut h.app, id).unwrap();
    let b = h.app.scene.object(id).unwrap().world_bounds();
    eprintln!("{note}: {:?} .. {:?}", b.min, b.max);
    assert!((b.size().z - 30.0).abs() < 1e-6);
    assert!(b.min.z.abs() < 1e-6, "{b:?}");
    assert!(
        (b.center().x - 40.0).abs() < 1e-3 && (b.center().y + 20.0).abs() < 1e-3,
        "{b:?}"
    );
    // Undo goes back to the old shape.
    h.app.undo();
    let b = h.app.scene.object(id).unwrap().world_bounds();
    assert!((b.size().z - 10.0).abs() < 1e-6, "undo: {b:?}");
    std::fs::remove_dir_all(&d).ok();
}

/// A file caught half-written (or broken) is noticed as changed; Reload
/// then fails with a message and leaves the model as it was.
#[test]
fn reload_of_a_half_written_file_leaves_the_model() {
    let d = dir("halfway");
    let p = d.join("part.stl");
    write_stl(&p, &cube10());
    let mut h = Harness::new();
    h.agent_ok("open_files", json!({"paths": [p]}));
    let id = models(&h)[0].id;
    let full =
        rs_mesh::io::stl::stl_binary_bytes(&cuboid(v(0.0, 0.0, 0.0), v(9.0, 9.0, 9.0))).unwrap();
    std::fs::write(&p, &full[..300]).unwrap();
    assert!(wait_for_change(&mut h, id));
    let r = crate::watch::reload(&mut h.app, id);
    eprintln!("half-written reload: {r:?}");
    assert!(r.is_err());
    let b = h.app.scene.object(id).unwrap().world_bounds();
    assert!((b.size().x - 10.0).abs() < 1e-6);
    std::fs::remove_dir_all(&d).ok();
}

/// A file deleted and saved back (many CAD tools save that way) is still
/// watched and noticed.
#[test]
fn a_file_replaced_by_delete_and_save_is_noticed() {
    let d = dir("replace");
    let p = d.join("part.stl");
    write_stl(&p, &cube10());
    let mut h = Harness::new();
    h.agent_ok("open_files", json!({"paths": [p]}));
    let id = models(&h)[0].id;
    std::fs::remove_file(&p).unwrap();
    let scene = &h.app.scene;
    h.app.watch.look(|i| scene.object(i).is_some(), true);
    write_stl(&p, &cuboid(v(0.0, 0.0, 0.0), v(12.0, 12.0, 12.0)));
    assert!(wait_for_change(&mut h, id));
    std::fs::remove_dir_all(&d).ok();
}

/// Two OBJ objects with the same name: Reload of the second reloads the
/// first's shape.
#[test]
fn reload_picks_the_right_one_of_two_same_named_parts() {
    let d = dir("samename");
    let p = d.join("pair.obj");
    let a = cuboid(v(0.0, 0.0, 0.0), v(10.0, 10.0, 10.0));
    let b = cuboid(v(20.0, 0.0, 0.0), v(25.0, 5.0, 40.0));
    std::fs::write(
        &p,
        rs_mesh::io::obj::obj_bytes(&[("part", &a), ("part", &b)]).unwrap(),
    )
    .unwrap();
    let mut h = Harness::new();
    h.agent_ok("open_files", json!({"paths": [p]}));
    let tall = models(&h)
        .iter()
        .find(|o| o.world_bounds().size().z > 30.0)
        .map(|o| o.id)
        .unwrap();
    // Save again with the second part a little taller.
    let b2 = cuboid(v(20.0, 0.0, 0.0), v(25.0, 5.0, 45.0));
    std::fs::write(
        &p,
        rs_mesh::io::obj::obj_bytes(&[("part", &a), ("part", &b2)]).unwrap(),
    )
    .unwrap();
    assert!(wait_for_change(&mut h, tall));
    crate::watch::reload(&mut h.app, tall).unwrap();
    let z = h.app.scene.object(tall).unwrap().world_bounds().size().z;
    assert!((z - 45.0).abs() < 1e-6, "reloaded as {z} mm tall");
    std::fs::remove_dir_all(&d).ok();
}

// ----- size and speed --------------------------------------------------------------

/// A 2-million-triangle STL through the whole import (agent open_files):
/// time to come onto the plate and to slice.
#[test]
fn big_model_import_and_slice_time() {
    let d = dir("bigmodel");
    let p = d.join("big.stl");
    let n = 1000;
    let heights: Vec<f64> = (0..(n + 1) * (n + 1))
        .map(|i| {
            let (x, y) = ((i % (n + 1)) as f64, (i / (n + 1)) as f64);
            5.0 + (x * 0.05).sin() + (y * 0.07).cos()
        })
        .collect();
    let m = rs_mesh::shapes::height_field(&heights, n + 1, 0.08);
    let tris = m.triangles.len();
    write_stl(&p, &m);
    let mut h = Harness::new();
    let t0 = std::time::Instant::now();
    h.agent_ok("open_files", json!({"paths": [p]}));
    h.settle();
    let import = t0.elapsed().as_secs_f64();
    let t1 = std::time::Instant::now();
    let s = slice(&mut h);
    let sl = t1.elapsed().as_secs_f64();
    eprintln!(
        "{tris} triangles: import {import:.1} s, slice {sl:.1} s ({} layers, {:.0} mm³)",
        s.layers, s.volume
    );
    std::fs::remove_dir_all(&d).ok();
}

// ----- projects ------------------------------------------------------------------

/// Opening a broken project to replace the plates: the error is shown
/// and the other plates stay. Today they are emptied (Undo brings them
/// back, but nothing says so).
#[test]
fn a_broken_project_does_not_wipe_the_plates() {
    let d = dir("badproj");
    let bad = d.join("broken.rsproj");
    std::fs::write(&bad, b"PK\x03\x04 not really a zip").unwrap();
    let empty = d.join("empty.rsproj");
    std::fs::write(&empty, b"").unwrap();
    for path in [bad, empty] {
        let mut h = Harness::new();
        h.add_block([10.0, 10.0, 10.0]);
        crate::plates::add(&mut h.app);
        h.add_block([12.0, 12.0, 12.0]);
        assert_eq!(h.app.plates.count(), 2);
        let r = h.agent(
            "open_files",
            json!({"paths": [path], "projects": "replace"}),
        );
        eprintln!("{r:?}");
        assert_eq!(h.app.plates.count(), 2, "plates emptied by a failed open");
    }
    std::fs::remove_dir_all(&d).ok();
}

/// After a failed project open, every plate is still there without an
/// Undo, and Undo undoes the step before it (the failed open takes no
/// undo step). (Fixer: this probe asserted that one Undo brings the
/// plates back, which held only while the failed open emptied them
/// (IMPORT-15).)
#[test]
fn undo_after_a_broken_project_brings_the_plates_back() {
    let d = dir("badproj-undo");
    let bad = d.join("broken.rsproj");
    std::fs::write(&bad, b"PK\x03\x04 not really a zip").unwrap();
    let mut h = Harness::new();
    h.add_block([10.0, 10.0, 10.0]);
    crate::plates::add(&mut h.app);
    h.add_block([12.0, 12.0, 12.0]);
    let r = h.agent("open_files", json!({"paths": [bad], "projects": "replace"}));
    assert!(r.unwrap()["error"] == json!(true));
    assert_eq!(h.app.plates.count(), 2);
    assert_eq!(h.app.scene.objects.len(), 1);
    h.app.undo();
    assert_eq!(h.app.plates.count(), 1, "Undo undid the plate added before");
    std::fs::remove_dir_all(&d).ok();
}
