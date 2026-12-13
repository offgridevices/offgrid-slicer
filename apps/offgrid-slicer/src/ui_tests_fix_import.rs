//! Tests for the import fixes (campaign area `import`) beyond the probe
//! tests in `ui_tests_probe_import.rs`: what people and agents are told,
//! files waiting for a running import, and parts found again by Reload.

use std::path::{Path, PathBuf};

use rs_mesh::{Mesh, Vec3, cuboid};
use serde_json::json;

use crate::ui_tests::Harness;

fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("rs-fix-import-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn write_stl(path: &Path, m: &Mesh) {
    std::fs::write(path, rs_mesh::io::stl::stl_binary_bytes(m).unwrap()).unwrap();
}

fn block(x: f64, y: f64, z: f64) -> Mesh {
    cuboid(Vec3::ZERO, Vec3::new(x, y, z))
}

fn model_names(h: &Harness) -> Vec<String> {
    h.app
        .scene
        .objects
        .iter()
        .filter(|o| o.kind == rs_scene::ObjectKind::Model)
        .map(|o| o.name.clone())
        .collect()
}

/// IMPORT-3, IMPORT-8: a file that cannot be opened is named, in plain
/// words and without its folder, on the problems card and in the agent's
/// answer (with the technical detail there too); the others come in.
#[test]
fn a_file_that_fails_is_named_plainly_to_people_and_agents() {
    let d = dir("failed");
    let (a, b) = (d.join("a.stl"), d.join("broken.stl"));
    write_stl(&a, &block(10.0, 10.0, 10.0));
    std::fs::write(&b, b"not a model").unwrap();
    let mut h = Harness::new();
    let r = h.agent_ok("open_files", json!({"paths": [a, b]}));
    h.settle();
    assert_eq!(model_names(&h), ["a"], "{r}");
    let failed = r["failed"].as_array().expect("failed listed");
    assert_eq!(failed.len(), 1, "{r}");
    let reason = failed[0]["reason"].as_str().unwrap();
    assert_eq!(
        reason,
        "broken.stl could not be opened: it is not a 3D model file this app can read"
    );
    assert!(failed[0]["detail"].as_str().unwrap().contains("11 bytes"));
    let (msg, error) = h.app.message.clone().unwrap();
    assert!(error && msg.starts_with("Imported 1 object(s). "), "{msg}");
    assert!(!msg.contains(d.to_str().unwrap()), "folder in {msg}");
    assert!(
        h.app
            .problems
            .items()
            .iter()
            .any(|i| i.text.contains(reason)),
        "not on the problems card"
    );
    std::fs::remove_dir_all(&d).ok();
}

/// IMPORT-6: a cut-off file comes in with what it holds, and people and
/// agents are told it is incomplete.
#[test]
fn a_cut_off_file_comes_in_with_a_note() {
    let d = dir("cut");
    let p = d.join("part.stl");
    let full = rs_mesh::io::stl::stl_binary_bytes(&block(10.0, 10.0, 10.0)).unwrap();
    std::fs::write(&p, &full[..full.len() - 20]).unwrap();
    let mut h = Harness::new();
    let r = h.agent_ok("open_files", json!({"paths": [p]}));
    assert_eq!(model_names(&h), ["part"]);
    let notes = &r["notes"][0]["notes"];
    assert_eq!(
        notes,
        &json!(["the file is incomplete: 11 of 12 triangles were read"]),
        "{r}"
    );
    let (msg, warn) = h.app.message.clone().unwrap();
    assert!(
        warn && msg.contains("part.stl: the file is incomplete"),
        "{msg}"
    );
    std::fs::remove_dir_all(&d).ok();
}

/// IMPORT-12: files opened while an import runs wait for it, and the
/// agent that opened them hears so.
#[test]
fn files_opened_during_an_import_wait_and_the_agent_is_told() {
    let d = dir("queued");
    let p = d.join("second.stl");
    write_stl(&p, &block(10.0, 10.0, 10.0));
    let mut h = Harness::new();
    // An import that is still running.
    let ctx = h.ctx.clone();
    h.app.import_job = Some(crate::jobs::Job::spawn("Importing", &ctx, |_| {
        std::thread::sleep(std::time::Duration::from_millis(300));
        crate::import::Batch::default()
    }));
    let r = h.agent_ok("open_files", json!({"paths": [p]}));
    assert!(r["queued"].is_string(), "{r}");
    assert_eq!(model_names(&h), ["second"], "{r}");
    std::fs::remove_dir_all(&d).ok();
}

/// IMPORT-2: an OBJ of several objects is one model, named after the
/// file.
#[test]
fn an_obj_of_several_objects_is_one_model() {
    let d = dir("obj");
    let p = d.join("figure.obj");
    let base = block(20.0, 20.0, 4.0);
    let body = cuboid(Vec3::new(5.0, 5.0, 4.0), Vec3::new(15.0, 15.0, 30.0));
    std::fs::write(
        &p,
        rs_mesh::io::obj::obj_bytes(&[("base", &base), ("body", &body)]).unwrap(),
    )
    .unwrap();
    let mut h = Harness::new();
    h.agent_ok("open_files", json!({"paths": [p]}));
    assert_eq!(model_names(&h), ["figure"]);
    let b = h.app.scene.objects[0].world_bounds();
    assert!(
        (b.size().z - 30.0).abs() < 1e-6 && b.min.z.abs() < 1e-6,
        "{b:?}"
    );
    std::fs::remove_dir_all(&d).ok();
}

/// IMPORT-2: a 3MF assembly opened beside a model on the plate goes
/// beside it as a whole, its parts still where the file puts them.
#[test]
fn a_3mf_assembly_goes_beside_other_models_as_a_whole() {
    use rs_mesh::io::threemf::{ThreeMfObject, threemf_bytes};
    let d = dir("assembly");
    let p = d.join("assembly.3mf");
    let base = block(20.0, 20.0, 4.0);
    let body = block(10.0, 10.0, 26.0);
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
                transform: rs_mesh::Mat4::translation(Vec3::new(5.0, 5.0, 4.0)),
            },
        ])
        .unwrap(),
    )
    .unwrap();
    let mut h = Harness::new();
    let there = h.add_block([30.0, 30.0, 10.0]);
    h.agent_ok("open_files", json!({"paths": [p]}));
    let bounds = |name: &str| {
        h.app
            .scene
            .objects
            .iter()
            .find(|o| o.name == name)
            .unwrap()
            .world_bounds()
    };
    let (base_b, body_b) = (bounds("base"), bounds("body"));
    assert!((body_b.min.z - 4.0).abs() < 1e-6, "{body_b:?}");
    assert!((body_b.min.x - base_b.min.x - 5.0).abs() < 1e-6);
    assert!((body_b.min.y - base_b.min.y - 5.0).abs() < 1e-6);
    let other = h.app.scene.object(there).unwrap().world_bounds();
    let apart = base_b.min.x >= other.max.x
        || base_b.max.x <= other.min.x
        || base_b.min.y >= other.max.y
        || base_b.max.y <= other.min.y;
    assert!(apart, "on top of the model there: {base_b:?} {other:?}");
    // Both parts are selected, to move together.
    assert_eq!(h.app.extra_selected.len(), 1);
    std::fs::remove_dir_all(&d).ok();
}

/// IMPORT-13: Reload finds a part by its name and its place among parts
/// of that name (a 3MF may name several parts alike).
#[test]
fn reload_finds_the_right_one_of_same_named_3mf_parts() {
    use rs_mesh::io::threemf::{ThreeMfObject, threemf_bytes};
    let d = dir("samename");
    let p = d.join("pair.3mf");
    let write = |tall: f64| {
        let (a, b) = (block(10.0, 10.0, 10.0), block(5.0, 5.0, tall));
        std::fs::write(
            &p,
            threemf_bytes(&[
                ThreeMfObject {
                    name: "part",
                    mesh: &a,
                    transform: rs_mesh::Mat4::IDENTITY,
                },
                ThreeMfObject {
                    name: "part",
                    mesh: &b,
                    transform: rs_mesh::Mat4::translation(Vec3::new(20.0, 0.0, 0.0)),
                },
            ])
            .unwrap(),
        )
        .unwrap();
    };
    write(40.0);
    let mut h = Harness::new();
    h.agent_ok("open_files", json!({"paths": [p]}));
    let tall = h
        .app
        .scene
        .objects
        .iter()
        .find(|o| o.world_bounds().size().z > 30.0)
        .map(|o| o.id)
        .unwrap();
    write(45.0);
    crate::watch::reload(&mut h.app, tall).unwrap();
    let z = h.app.scene.object(tall).unwrap().world_bounds().size().z;
    assert!((z - 45.0).abs() < 1e-6, "reloaded as {z} mm tall");
    std::fs::remove_dir_all(&d).ok();
}

/// IMPORT-8, IMPORT-15: a project that cannot be opened is named plainly,
/// without its folder, and the plates stay as they were.
#[test]
fn a_broken_project_is_named_plainly_and_changes_nothing() {
    let d = dir("project");
    let bad = d.join("broken.rsproj");
    std::fs::write(&bad, b"PK\x03\x04 not really a zip").unwrap();
    let mut h = Harness::new();
    h.add_block([10.0, 10.0, 10.0]);
    let r = h.agent("open_files", json!({"paths": [bad], "projects": "replace"}));
    eprintln!("{r:?}");
    let (msg, error) = h.app.message.clone().unwrap();
    assert!(error);
    assert_eq!(
        msg,
        "broken.rsproj could not be opened: the project file is damaged or incomplete"
    );
    assert_eq!(h.app.scene.objects.len(), 1);
    std::fs::remove_dir_all(&d).ok();
}
