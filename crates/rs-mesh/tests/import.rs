//! Import/export tests: synthetic STL/OBJ/3MF fixtures and malformed
//! inputs.

use std::path::PathBuf;

use rs_mesh::io::{obj, stl, threemf};
use rs_mesh::repair::analyze;
use rs_mesh::zip::ZipWriter;
use rs_mesh::{Mat4, Mesh, MeshError, Vec3, cuboid, load_model, load_model_bytes};

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("rs-mesh-tests-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir.join(name)
}

#[test]
fn stl_binary_round_trip() {
    let m = cuboid(Vec3::new(-1.0, 2.0, 0.5), Vec3::new(3.0, 4.5, 7.25));
    let bytes = stl::stl_binary_bytes(&m).unwrap();
    assert_eq!(bytes.len(), 84 + 50 * 12);
    let back = stl::read_stl(&bytes).unwrap();
    assert_eq!(back, Mesh::from_soup(&m.to_soup()));
    assert!((back.signed_volume() - m.signed_volume()).abs() < 1e-9);
    // Through a file and the extension dispatcher.
    let path = scratch("cube.stl");
    std::fs::write(&path, &bytes).unwrap();
    assert_eq!(load_model(&path).unwrap()[0].mesh, back);
}

#[test]
fn binary_stl_starting_with_solid() {
    let m = cuboid(Vec3::ZERO, Vec3::new(1.0, 1.0, 1.0));
    let mut bytes = stl::stl_binary_bytes(&m).unwrap();
    bytes[..20].copy_from_slice(b"solid facet endsolid");
    assert_eq!(stl::detect_stl(&bytes), Some(stl::StlKind::Binary));
    assert_eq!(stl::read_stl(&bytes).unwrap().triangles.len(), 12);
}

fn ascii_stl(m: &Mesh) -> String {
    let mut s = String::from("solid test object\n");
    for t in 0..m.triangles.len() {
        let n = m.face_normal(t);
        s += &format!("  facet normal {} {} {}\n    outer loop\n", n.x, n.y, n.z);
        for p in m.triangle(t) {
            s += &format!("      vertex {:e} {} {}\n", p.x, p.y, p.z);
        }
        s += "    endloop\n  endfacet\n";
    }
    s + "endsolid test object\n"
}

#[test]
fn ascii_stl_reads() {
    let m = cuboid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(2.5, 1.0, -0.0 + 3.0));
    let text = ascii_stl(&m);
    assert_eq!(stl::detect_stl(text.as_bytes()), Some(stl::StlKind::Ascii));
    let r = stl::read_stl(text.as_bytes()).unwrap();
    assert_eq!(r.triangles.len(), 12);
    assert_eq!(r.positions.len(), 8);
    assert!(analyze(&r).is_clean());
    assert!((r.signed_volume() - 7.5).abs() < 1e-6);
    // Two solids in one file merge.
    let two = format!("{text}{text}");
    assert_eq!(stl::read_stl(two.as_bytes()).unwrap().triangles.len(), 24);
    // Sniffing without an extension.
    assert_eq!(
        load_model_bytes(text.as_bytes(), None, "x").unwrap()[0].mesh,
        r
    );
}

#[test]
fn obj_reads_ngons_forms_and_objects() {
    let src = "# cube as quads\nmtllib x.mtl\no first\nv 0 0 0\nv 1 0 0\nv 1 1 0\nv 0 1 0\nv 0 0 1\nv 1 0 1\nv 1 1 1\nv 0 1 1\nvt 0 0\nvn 0 0 1\n\
f 1/1 4/1 3/1 2/1\nf 5//1 6//1 7//1 8//1\nf 1/1/1 2/1/1 6/1/1 5/1/1\nf 2 3 7 6\nf -6 -5 -1 -2\nf 4 1 5 8\n\
o second\nv 5 5 5\nv 6 5 5\nv 5 6 5\nf -3 -2 -1\n";
    let objs = obj::read_obj(src.as_bytes(), "file").unwrap();
    assert_eq!(objs.len(), 2);
    assert_eq!(objs[0].name, "first");
    let cube = &objs[0].mesh;
    assert_eq!((cube.positions.len(), cube.triangles.len()), (8, 12));
    let r = analyze(cube);
    assert!(r.is_clean(), "{r:?}");
    assert!((r.signed_volume - 1.0).abs() < 1e-9);
    assert_eq!(objs[1].mesh.triangles, vec![[0, 1, 2]]);
    // Faces before any `o` use the default name.
    let o = obj::read_obj(b"v 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n", "plain").unwrap();
    assert_eq!(o[0].name, "plain");
    assert_eq!(
        load_model_bytes(src.as_bytes(), Some("OBJ"), "f")
            .unwrap()
            .len(),
        2
    );
}

fn three_mf(model: &str, extra: &[(&str, &str)]) -> Vec<u8> {
    let mut z = ZipWriter::new();
    z.add(
        "[Content_Types].xml",
        b"<?xml version=\"1.0\"?><Types/>",
        true,
    )
    .unwrap();
    z.add(
        "_rels/.rels",
        br#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Target="/3D/3dmodel.model" Id="rel0" Type="http://schemas.microsoft.com/3dmanufacturing/2013/01/3dmodel"/></Relationships>"#,
        false,
    )
    .unwrap();
    z.add("3D/3dmodel.model", model.as_bytes(), true).unwrap();
    for (n, d) in extra {
        z.add(n, d.as_bytes(), true).unwrap();
    }
    z.finish().unwrap()
}

fn cube_object_xml(id: u32, name: &str) -> String {
    let m = cuboid(Vec3::ZERO, Vec3::new(1.0, 1.0, 1.0));
    let mut s = format!("<object id=\"{id}\" name=\"{name}\" type=\"model\"><mesh><vertices>");
    for p in &m.positions {
        s += &format!("<vertex x=\"{}\" y=\"{}\" z=\"{}\"/>", p[0], p[1], p[2]);
    }
    s += "</vertices><triangles>";
    for t in &m.triangles {
        s += &format!(
            "<triangle v1=\"{}\" v2=\"{}\" v3=\"{}\"/>\n",
            t[0], t[1], t[2]
        );
    }
    s + "</triangles></mesh></object>"
}

#[test]
fn three_mf_objects_components_and_transforms() {
    let model = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<model unit="millimeter" xml:lang="en-US" xmlns="http://schemas.microsoft.com/3dmanufacturing/core/2015/02">
 <metadata name="Title">t &amp; u</metadata>
 <resources>{}
  <object id="2" name="pair"><components>
   <component objectid="1"/>
   <component objectid="1" transform="1 0 0 0 1 0 0 0 1 3 0 0"/>
  </components></object>
 </resources>
 <build>
  <item objectid="1" transform="0 1 0 -1 0 0 0 0 1 10 20 30"/>
  <item objectid="2"/>
 </build>
</model>"#,
        cube_object_xml(1, "cube")
    );
    let objs = threemf::read_3mf(&three_mf(&model, &[])).unwrap();
    assert_eq!(objs.len(), 2);
    assert_eq!(objs[0].name, "cube");
    // Row-vector transform: x' = m00 x + m10 y + m20 z + m30 → (1,0,0) maps to (10, 21, 30).
    let p = objs[0].transform.transform_point(Vec3::new(1.0, 0.0, 0.0));
    assert!((p - Vec3::new(10.0, 21.0, 30.0)).length() < 1e-12, "{p:?}");
    assert!(analyze(&objs[0].mesh).is_clean());
    assert_eq!(objs[1].name, "pair");
    assert_eq!(objs[1].mesh.triangles.len(), 24);
    let b = objs[1].mesh.bounds();
    assert_eq!((b.min.x, b.max.x), (0.0, 4.0));
    assert!((objs[1].mesh.signed_volume() - 2.0).abs() < 1e-9);
    assert_eq!(objs[1].transform, Mat4::IDENTITY);
}

#[test]
fn three_mf_units_and_external_parts() {
    let model = r#"<model unit="centimeter" xmlns:p="http://schemas.microsoft.com/3dmanufacturing/production/2015/06"><resources>
        <object id="5"><components><component p:path="/3D/other.model" objectid="1"/></components></object></resources>
        <build><item objectid="5" transform="1 0 0 0 1 0 0 0 1 1 2 3"/></build></model>"#;
    let other = format!(
        "<model unit=\"centimeter\"><resources>{}</resources><build/></model>",
        cube_object_xml(1, "inner")
    );
    let objs = threemf::read_3mf(&three_mf(model, &[("3D/other.model", &other)])).unwrap();
    assert_eq!(objs.len(), 1);
    assert!((objs[0].mesh.signed_volume() - 1000.0).abs() < 1e-6);
    let t = objs[0].transform.transform_point(Vec3::ZERO);
    assert!((t - Vec3::new(10.0, 20.0, 30.0)).length() < 1e-12);
    // Through the dispatcher by sniffing (no extension).
    let path = scratch("model.3mf");
    std::fs::write(&path, three_mf(model, &[("3D/other.model", &other)])).unwrap();
    assert_eq!(load_model(&path).unwrap().len(), 1);
}

#[test]
fn malformed_inputs_error_without_panicking() {
    // Binary header claiming 10^9 triangles in a tiny file.
    let mut huge = vec![0u8; 1024];
    huge[80..84].copy_from_slice(&1_000_000_000u32.to_le_bytes());
    assert!(matches!(
        stl::read_stl(&huge),
        Err(MeshError::TooLarge { .. })
    ));
    // Empty / tiny / garbage.
    assert!(stl::read_stl(b"").is_err());
    assert!(load_model_bytes(b"hello", None, "x").is_err());
    let mut zero = vec![0u8; 84];
    zero[0] = b'x';
    assert!(matches!(stl::read_stl(&zero), Err(MeshError::Empty { .. })));
    // NaN vertex: that triangle is left out; when every one has one,
    // nothing is left and the file is refused.
    let mut nan = stl::stl_binary_bytes(&cuboid(Vec3::ZERO, Vec3::new(1.0, 1.0, 1.0))).unwrap();
    nan[84 + 12..84 + 16].copy_from_slice(&f32::NAN.to_le_bytes());
    assert_eq!(stl::read_stl(&nan).unwrap().triangles.len(), 11);
    for t in 0..12 {
        let o = 84 + t * 50 + 12;
        nan[o..o + 4].copy_from_slice(&f32::NAN.to_le_bytes());
    }
    assert!(matches!(
        stl::read_stl(&nan),
        Err(MeshError::Malformed { .. })
    ));
    // ASCII errors.
    for bad in [
        "solid x\nfacet normal 0 0 1\nouter loop\nvertex 0 0 0\nvertex 1 0 0\nendloop\nendfacet\nendsolid\n",
        "solid x\nfacet normal 0 0 1\nouter loop\nvertex 0 0 zz\n",
        "solid x\nfacet normal 0 0 1\nouter loop\nvertex 0 0 0\n",
        "solid x\nendsolid x\n",
    ] {
        assert!(stl::read_stl(bad.as_bytes()).is_err(), "{bad}");
    }
    // OBJ errors.
    for bad in [
        "v 0 0 0\nf 1 2 3\n",
        "v 0 0\n",
        "v 0 0 0\nv 1 0 0\nf 1 2\n",
        "v 0 0 0\nf 0 1 1\n",
        "# nothing\n",
    ] {
        assert!(obj::read_obj(bad.as_bytes(), "x").is_err(), "{bad}");
    }
    // 3MF errors.
    let bad_index = "<model><resources><object id=\"1\"><mesh><vertices><vertex x=\"0\" y=\"0\" z=\"0\"/></vertices><triangles><triangle v1=\"0\" v2=\"1\" v3=\"2\"/></triangles></mesh></object></resources><build><item objectid=\"1\"/></build></model>";
    assert!(threemf::read_3mf(&three_mf(bad_index, &[])).is_err());
    let cycle = "<model><resources><object id=\"1\"><components><component objectid=\"1\"/></components></object></resources><build><item objectid=\"1\"/></build></model>";
    assert!(threemf::read_3mf(&three_mf(cycle, &[])).is_err());
    let missing = "<model><resources></resources><build><item objectid=\"9\"/></build></model>";
    assert!(threemf::read_3mf(&three_mf(missing, &[])).is_err());
    assert!(threemf::read_3mf(&three_mf("<model><resources><object id=\"1\"", &[])).is_err());
    // Every truncation of a valid 3MF and STL fails cleanly (or parses).
    let good = three_mf(
        &format!(
            "<model><resources>{}</resources><build><item objectid=\"1\"/></build></model>",
            cube_object_xml(1, "c")
        ),
        &[],
    );
    for len in (0..good.len()).step_by(7) {
        let _ = threemf::read_3mf(&good[..len]);
    }
    let ascii = ascii_stl(&cuboid(Vec3::ZERO, Vec3::new(1.0, 1.0, 1.0)));
    for len in 0..ascii.len() {
        let _ = stl::read_stl(&ascii.as_bytes()[..len]);
    }
    // Missing file.
    assert!(matches!(
        load_model("/nonexistent/x.stl"),
        Err(MeshError::Io { .. })
    ));
}

/// A ZIP of models: each model file comes in, named after its file;
/// other files and the macOS resource folder are skipped; the archive is
/// told apart from a 3MF by its contents.
#[test]
fn zip_of_models() {
    let cube = cuboid(Vec3::ZERO, Vec3::new(2.0, 2.0, 2.0));
    let mut stl_bytes = Vec::new();
    stl::write_stl_binary(&cube, &mut stl_bytes).unwrap();
    let glb = rs_mesh::io::gltf::glb_bytes(&[("g", &cube)]).unwrap();
    let mut z = ZipWriter::new();
    z.add("parts/arm.stl", &stl_bytes, true).unwrap();
    z.add("base.glb", &glb, false).unwrap();
    z.add("readme.txt", b"print me", true).unwrap();
    z.add("__MACOSX/parts/._arm.stl", b"junk", true).unwrap();
    let bytes = z.finish().unwrap();
    assert_eq!(
        rs_mesh::io::sniff_format(&bytes),
        Some(rs_mesh::ModelFormat::Zip)
    );
    let objs = rs_mesh::load_model_bytes(&bytes, None, "pack").unwrap();
    let names: Vec<&str> = objs.iter().map(|o| o.name.as_str()).collect();
    assert_eq!(names, ["arm", "g"]);
    for o in &objs {
        let m = o.mesh.transformed(&o.transform);
        assert!((m.signed_volume() - 8.0).abs() < 1e-3, "{}", o.name);
    }
    // Nothing to load: a clear error.
    let mut z = ZipWriter::new();
    z.add("readme.txt", b"no models", true).unwrap();
    assert!(rs_mesh::load_model_bytes(&z.finish().unwrap(), Some("zip"), "x").is_err());
}
