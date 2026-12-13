//! Scene and project files.

use std::path::PathBuf;
use std::sync::Arc;

use rs_mesh::zip::ZipWriter;
use rs_mesh::{Mat4, Vec3, cuboid};
use rs_scene::{
    ObjectKind, ParametricSupport, Placement, Scene, SceneError, SupportKind, placement_matrix,
};
use serde_json::{Value, json};

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("rs-scene-tests-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir.join(name)
}

fn close(a: Vec3, b: Vec3, tol: f64) -> bool {
    (a - b).length() <= tol
}

#[test]
fn project_round_trip() {
    let mut s = Scene::new();
    s.set_printer("Elegoo Saturn 4 Ultra");
    s.set_resin("Elegoo ABS-Like V3 Black");
    let cube = Arc::new(cuboid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)));
    let a = s.add_object(
        "a",
        ObjectKind::Model,
        cube.clone(),
        Mat4::translation(Vec3::new(5.0, 0.0, 3.0)),
    );
    let b = s.add_object(
        "b (copy)",
        ObjectKind::Model,
        cube.clone(),
        Mat4::from_euler_xyz(Vec3::new(0.1, 0.2, 0.3)),
    );
    let h = s.add_object(
        "hole",
        ObjectKind::Hole,
        Arc::new(cuboid(Vec3::ZERO, Vec3::new(1.0, 1.0, 20.0))),
        Mat4::IDENTITY,
    );
    s.object_mut(a).unwrap().hollow_inner = Some(Arc::new(cuboid(
        Vec3::new(2.0, 2.0, 2.0),
        Vec3::new(8.0, 8.0, 8.0),
    )));
    s.object_mut(h).unwrap().visible = false;
    s.object_mut(b).unwrap().note = "print twice, sand the base".into();
    s.object_mut(b).unwrap().interior = false;
    s.supports.push(ParametricSupport {
        id: "s1".into(),
        kind: SupportKind::Minima,
        tip: [1.0, 2.0, 3.0],
        ..Default::default()
    });
    let path = scratch("p.rsproj");
    s.save_project(&path).unwrap();
    let l = Scene::load_project(&path).unwrap();
    assert_eq!(
        (l.printer.as_deref(), l.resin.as_deref()),
        (s.printer.as_deref(), s.resin.as_deref())
    );
    assert_eq!(l.objects.len(), 3);
    assert_eq!(l.supports, s.supports);
    for (x, y) in s.objects.iter().zip(&l.objects) {
        assert_eq!(
            (x.id, &x.name, x.kind, x.visible, &x.note, x.interior),
            (y.id, &y.name, y.kind, y.visible, &y.note, y.interior)
        );
        assert_eq!(x.transform, y.transform);
        assert_eq!(x.mesh.triangles.len(), y.mesh.triangles.len());
        assert!((x.mesh.signed_volume() - y.mesh.signed_volume()).abs() < 1e-9);
        assert_eq!(x.world_bounds(), y.world_bounds());
    }
    // Shared meshes stay shared, and only two distinct meshes + 1 cavity were stored.
    assert!(Arc::ptr_eq(
        &l.object(a).unwrap().mesh,
        &l.object(b).unwrap().mesh
    ));
    assert!(l.object(a).unwrap().hollow_inner.is_some());
    let mut l2 = l.clone();
    assert_eq!(
        l2.add_object("new", ObjectKind::Model, cube, Mat4::IDENTITY),
        4
    );
    // Saving again is deterministic.
    assert_eq!(s.to_project_bytes().unwrap(), l.to_project_bytes().unwrap());
}

/// A lite project leaves linked meshes out of the archive, is version 3,
/// and reads them through the loader once per file and part; read
/// without one it says where the model is.
#[test]
fn lite_projects_link_model_files() {
    use rs_scene::{LinkedMesh, plates_from_linked_project_bytes, plates_to_linked_project_bytes};
    let mut s = Scene::new();
    let cube = Arc::new(cuboid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)));
    let other = Arc::new(cuboid(Vec3::ZERO, Vec3::new(4.0, 5.0, 6.0)));
    s.add_object("a", ObjectKind::Model, cube.clone(), Mat4::IDENTITY);
    let b = s.add_object(
        "b",
        ObjectKind::Model,
        cube.clone(),
        Mat4::translation(Vec3::new(20.0, 0.0, 0.0)),
    );
    s.add_object("c", ObjectKind::Model, other.clone(), Mat4::IDENTITY);
    let link = LinkedMesh {
        path: "/models/cube.stl".into(),
        relative: Some("cube.stl".into()),
        part: "cube".into(),
        nth: 0,
        md5: LinkedMesh::fingerprint(&cube).unwrap(),
    };
    let bytes = plates_to_linked_project_bytes(std::slice::from_ref(&s), &|m| {
        Arc::ptr_eq(m, &cube).then(|| link.clone())
    })
    .unwrap();
    let zip = rs_mesh::zip::ZipArchive::parse(&bytes).unwrap();
    let meshes = zip
        .entries()
        .iter()
        .filter(|e| e.name.starts_with("meshes/"))
        .count();
    assert_eq!(meshes, 1, "only the unlinked mesh is kept");
    let json: Value = serde_json::from_slice(&zip.read("scene.json").unwrap()).unwrap();
    assert_eq!(json["version"], json!(rs_scene::LINKED_VERSION));

    let mut asked = Vec::new();
    let rs_scene::LinkedPlates { plates, from_files } =
        plates_from_linked_project_bytes(&bytes, &mut |l| {
            asked.push(l.clone());
            Ok((*cube).clone())
        })
        .unwrap();
    assert_eq!(asked, vec![link.clone()]);
    let ids: Vec<u64> = from_files.iter().map(|(id, _)| *id).collect();
    assert_eq!(ids, vec![s.objects[0].id, b]);
    let back = &plates[0];
    assert_eq!(back.objects.len(), 3);
    assert!(Arc::ptr_eq(&back.objects[0].mesh, &back.objects[1].mesh));
    assert_eq!(*back.objects[0].mesh, *cube);
    // The kept one, as its STL copy reads back.
    let kept = &back.objects[2].mesh;
    assert_eq!(kept.triangles.len(), other.triangles.len());
    assert_eq!(kept.bounds(), other.bounds());
    assert_eq!(
        back.object(b).unwrap().transform,
        s.object(b).unwrap().transform
    );

    let err = rs_scene::plates_from_project_bytes(&bytes).unwrap_err();
    assert!(err.to_string().contains("cube"), "{err}");
}

#[test]
fn project_rejects_bad_files() {
    let mut z = ZipWriter::new();
    z.add(
        "scene.json",
        br#"{"format":"something-else","version":1}"#,
        false,
    )
    .unwrap();
    assert!(matches!(
        Scene::from_project_bytes(&z.finish().unwrap()),
        Err(SceneError::Unsupported { .. })
    ));
    let mut z = ZipWriter::new();
    z.add(
        "scene.json",
        br#"{"format":"offgrid-slicer-project","version":99}"#,
        false,
    )
    .unwrap();
    assert!(matches!(
        Scene::from_project_bytes(&z.finish().unwrap()),
        Err(SceneError::Unsupported { .. })
    ));
    let mut z = ZipWriter::new();
    z.add(
        "scene.json",
        br#"{"format":"offgrid-slicer-project","version":1,"objects":[{"id":1,"name":"x","kind":"model","transform":[[1,0,0,0],[0,1,0,0],[0,0,1,0],[0,0,0,1]],"mesh":"meshes/missing.stl"}]}"#,
        false,
    )
    .unwrap();
    assert!(Scene::from_project_bytes(&z.finish().unwrap()).is_err());
    assert!(Scene::from_project_bytes(b"not a zip").is_err());
    let good = {
        let mut s = Scene::new();
        s.add_object(
            "c",
            ObjectKind::Model,
            Arc::new(cuboid(Vec3::ZERO, Vec3::new(1.0, 1.0, 1.0))),
            Mat4::IDENTITY,
        );
        s.to_project_bytes().unwrap()
    };
    for n in (0..good.len()).step_by(5) {
        assert!(Scene::from_project_bytes(&good[..n]).is_err());
    }
}

#[test]
fn projects_from_before_the_rename_still_open() {
    // Saved by Resin Slicer, the app's name before OffGrid Slicer.
    let mut z = ZipWriter::new();
    z.add(
        "scene.json",
        br#"{"format":"resin-slicer-project","version":1,"objects":[]}"#,
        false,
    )
    .unwrap();
    let s = Scene::from_project_bytes(&z.finish().unwrap()).unwrap();
    assert!(s.objects.is_empty());
}

#[test]
fn placement_matrix_hand_computed() {
    // Cube 0..2 (centre 1,1,1), rotated 90° about Z, lifted to z = 5 at (10, 0).
    let m = cuboid(Vec3::ZERO, Vec3::new(2.0, 2.0, 2.0));
    let t = placement_matrix(
        &m,
        [1.0, 1.0, 1.0],
        [0.0, 0.0, 90.0],
        [1.0; 3],
        [10.0, 0.0, 5.0],
    );
    assert!(close(
        t.transform_point(Vec3::new(2.0, 0.0, 0.0)),
        Vec3::new(11.0, 1.0, 5.0),
        1e-12
    ));
    let b = m.bounds_transformed(&t);
    assert!((b.min.z - 5.0).abs() < 1e-12 && (b.max.z - 7.0).abs() < 1e-12);
    // Euler order ZYX: X is applied first.
    let p = Placement::new(&m, [1.0; 3], [90.0, 0.0, 90.0], [1.0, 1.0, 2.0], [0.0; 3]);
    let v = p.object_matrix().transform_vector(Vec3::new(0.0, 1.0, 0.0));
    // Rx(90)·(0,1,0) = (0,0,1); then Rz(90) leaves it → (0,0,1).
    assert!(close(v, Vec3::new(0.0, 0.0, 1.0), 1e-12));
}

/// Several plates go in one project and come back with their objects,
/// supports and shared meshes; ids stay unique across plates and new ones
/// start past all of them. A one-plate project keeps version 1, so older
/// builds still read it; several plates are version 2.
#[test]
fn plates_round_trip_in_one_project() {
    let cube = Arc::new(cuboid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)));
    let mut one = Scene::new();
    one.set_printer("Elegoo Saturn 4 Ultra");
    let a = one.add_object("a", ObjectKind::Model, cube.clone(), Mat4::IDENTITY);
    let mut two = Scene::new();
    two.name = Some("Minis".into());
    two.reserve_ids_from(one.next_id());
    let b = two.add_object("b", ObjectKind::Model, cube.clone(), Mat4::IDENTITY);
    two.supports.push(ParametricSupport {
        id: "s2".into(),
        tip: [1.0, 2.0, 3.0],
        ..Default::default()
    });
    assert_ne!(a, b);

    let single = rs_scene::plates_to_project_bytes(std::slice::from_ref(&one)).unwrap();
    let both = rs_scene::plates_to_project_bytes(&[one.clone(), two.clone()]).unwrap();
    let version = |bytes: &[u8]| {
        let z = rs_mesh::zip::ZipArchive::parse(bytes).unwrap();
        let v: Value = serde_json::from_slice(&z.read("scene.json").unwrap()).unwrap();
        v["version"].as_u64().unwrap()
    };
    assert_eq!((version(&single), version(&both)), (1, 2));
    // One mesh member for the cube shared across plates.
    let z = rs_mesh::zip::ZipArchive::parse(&both).unwrap();
    let v: Value = serde_json::from_slice(&z.read("scene.json").unwrap()).unwrap();
    assert_eq!(
        v["objects"][0]["mesh"],
        v["plates"][0]["objects"][0]["mesh"]
    );
    // Projects saved while the app printed with filament still open: their
    // stops between layers, extruders and filament settings are left out.
    let mut old = v.clone();
    old["layer_stops"] = json!([{ "z_mm": 2.4, "kind": "colour_change" }]);
    old["objects"][0]["extruder"] = json!(2);
    old["objects"][0]["fdm"] = json!({ "walls": 5 });
    old["plates"][0]["layer_stops"] = json!([{ "z_mm": 5.0, "kind": "pause" }]);
    let mut w = ZipWriter::new();
    for e in z.entries() {
        let data = if e.name == "scene.json" {
            serde_json::to_vec(&old).unwrap()
        } else {
            z.read_entry(e).unwrap()
        };
        w.add(&e.name, &data, false).unwrap();
    }
    let opened = rs_scene::plates_from_project_bytes(&w.finish().unwrap()).unwrap();
    assert_eq!(opened.len(), 2);
    assert_eq!(opened[0].objects[0].id, a);

    let path = scratch("plates.rsproj");
    rs_scene::save_plates(&[one, two], &path).unwrap();
    let back = rs_scene::load_plates(&path).unwrap();
    assert_eq!(back.len(), 2);
    assert_eq!(back[0].printer.as_deref(), Some("Elegoo Saturn 4 Ultra"));
    assert_eq!(back[0].objects[0].id, a);
    assert_eq!(back[1].objects[0].id, b);
    assert_eq!(back[1].supports[0].id, "s2");
    assert_eq!(
        (back[0].name.as_deref(), back[1].name.as_deref()),
        (None, Some("Minis"))
    );
    assert!(Arc::ptr_eq(
        &back[0].objects[0].mesh,
        &back[1].objects[0].mesh
    ));
    assert!(back.iter().all(|p| p.next_id() > a.max(b)));
    // The one-plate reader refuses rather than drop the second plate.
    let err = Scene::load_project(&path).unwrap_err();
    assert!(err.to_string().contains("2 plates"), "{err}");
    // A link to a model on another plate is refused, not dropped.
    let mut bad = back.clone();
    bad[1].attached.insert(b, a);
    rs_scene::save_plates(&bad, &path).unwrap();
    let err = rs_scene::load_plates(&path).unwrap_err();
    assert!(err.to_string().contains("not on its plate"), "{err}");
    bad[1].attached.clear();
    bad[1].rafts.insert(a, Default::default());
    rs_scene::save_plates(&bad, &path).unwrap();
    assert!(rs_scene::load_plates(&path).is_err());
}

/// Each plate keeps its models' placements; one naming an object not on
/// its plate places nothing and is dropped.
#[test]
fn placements_round_trip_with_their_plates() {
    let cube = Arc::new(cuboid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)));
    let placed = |z: f64| rs_scene::Placed {
        center: [5.0, 5.0, 5.0],
        pos: [1.25, -3.5, z],
        rot: [
            54.555_020_039_511_96,
            -31.828_117_694_509_725,
            50.422_454_034_357_28,
        ],
        scale: [1.0, 1.1, 0.9],
    };
    let mut one = Scene::new();
    let a = one.add_object("a", ObjectKind::Model, cube.clone(), Mat4::IDENTITY);
    one.placements.insert(a, placed(5.0));
    let mut two = Scene::new();
    two.reserve_ids_from(one.next_id());
    let b = two.add_object("b", ObjectKind::Model, cube.clone(), Mat4::IDENTITY);
    two.placements.insert(b, placed(0.0));
    two.placements.insert(a, placed(9.0));

    let bytes = rs_scene::plates_to_project_bytes(&[one, two]).unwrap();
    let opened = rs_scene::plates_from_project_bytes(&bytes).unwrap();
    assert_eq!(opened[0].placements.get(&a), Some(&placed(5.0)));
    assert_eq!(opened[1].placements.get(&b), Some(&placed(0.0)));
    assert!(!opened[1].placements.contains_key(&a), "not on plate two");
}
