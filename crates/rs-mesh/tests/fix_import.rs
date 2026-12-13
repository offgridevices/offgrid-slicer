//! Tests for the import fixes (campaign area `import`) that the probe
//! tests in `probe_import.rs` do not already cover.

use rs_mesh::repair::{self, RepairOptions};
use rs_mesh::{Mesh, Vec3, cuboid};

fn flipped(mut m: Mesh) -> Mesh {
    for t in &mut m.triangles {
        t.swap(1, 2);
    }
    m
}

/// A box with a sealed cavity, the cavity wound inward.
fn hollow() -> Mesh {
    let mut m = cuboid(Vec3::ZERO, Vec3::new(20.0, 20.0, 20.0));
    m.append(&flipped(cuboid(
        Vec3::new(2.0, 2.0, 2.0),
        Vec3::new(18.0, 18.0, 18.0),
    )));
    m
}

const HOLLOW: f64 = 8000.0 - 4096.0;

/// IMPORT-1: a hollow saved wholly inside out is turned outward as a
/// whole: the solid out, its cavity in.
#[test]
fn an_inside_out_hollow_turns_back_with_its_cavity() {
    let mut m = flipped(hollow());
    assert!((m.signed_volume() + HOLLOW).abs() < 1e-6);
    let r = repair::orient_consistently(&mut m);
    assert_eq!(r.components_inverted, 2, "{r:?}");
    assert!((m.signed_volume() - HOLLOW).abs() < 1e-6);
}

/// IMPORT-1: a solid piece inside a cavity (a ball in a hollow box) is a
/// solid again: it stays outward, the cavity stays inward, and repair
/// keeps all three.
#[test]
fn a_piece_inside_a_cavity_stays_solid() {
    let mut m = hollow();
    m.append(&cuboid(
        Vec3::new(8.0, 8.0, 8.0),
        Vec3::new(12.0, 12.0, 12.0),
    ));
    let want = HOLLOW + 64.0;
    let (fixed, rep) = repair::repair(
        &m,
        &RepairOptions {
            orient: true,
            remove_hidden_shells: true,
            ..Default::default()
        },
    );
    assert_eq!(rep.orient.flipped, 0, "{rep:?}");
    assert_eq!(rep.hidden_shells_removed, 0);
    assert!((fixed.signed_volume() - want).abs() < 1e-6);
}

use rs_mesh::io::{obj, stl, threemf};
use rs_mesh::{ImportNote, ModelFormat, read_model_bytes};

fn binary(m: &Mesh) -> Vec<u8> {
    stl::stl_binary_bytes(m).unwrap()
}

/// IMPORT-5, IMPORT-6: what the STL reader read past is noted, for the
/// import message.
#[test]
fn stl_reading_past_problems_is_noted() {
    let cube = cuboid(Vec3::ZERO, Vec3::new(1.0, 1.0, 1.0));
    let mut b = binary(&cube);
    b[84 + 12..84 + 16].copy_from_slice(&f32::NAN.to_le_bytes());
    let f = read_model_bytes(&b, Some("stl"), "x").unwrap();
    assert_eq!(f.notes, [ImportNote::BadTrianglesSkipped { count: 1 }]);
    let b = binary(&cube);
    let f = read_model_bytes(&b[..b.len() - 25], Some("stl"), "x").unwrap();
    assert_eq!(f.objects[0].mesh.triangles.len(), 11);
    assert_eq!(
        f.notes,
        [ImportNote::TriangleCountMismatch {
            claimed: 12,
            read: 11
        }]
    );
    assert!(
        f.notes[0].to_string().contains("11 of 12"),
        "{}",
        f.notes[0]
    );
    // An ASCII facet with a `nan` corner is left out too.
    let text = "solid x\nfacet normal 0 0 1\nouter loop\nvertex 0 0 0\nvertex 1 0 0\nvertex 0 1 0\nendloop\nendfacet\nfacet normal 0 0 1\nouter loop\nvertex 0 0 0\nvertex nan 0 0\nvertex 0 1 0\nendloop\nendfacet\nendsolid x\n";
    let f = read_model_bytes(text.as_bytes(), Some("stl"), "x").unwrap();
    assert_eq!(f.objects[0].mesh.triangles.len(), 1);
    assert_eq!(f.objects[0].mesh.positions.len(), 3, "no stray points");
    assert_eq!(f.notes, [ImportNote::BadTrianglesSkipped { count: 1 }]);
}

/// IMPORT-6: reading by the file's size is only for records that look
/// like an STL's; other files of any size are still refused rather than
/// read as junk triangles.
#[test]
fn junk_is_not_read_as_a_cut_off_stl() {
    let junk: Vec<u8> = (0..2000u32).map(|i| (i * 7 + 13) as u8 | 1).collect();
    assert!(stl::read_stl(&junk).is_err());
    let text = "This is a text file someone named model.stl by mistake. ".repeat(20);
    assert!(read_model_bytes(text.as_bytes(), Some("stl"), "x").is_err());
}

/// IMPORT-7, IMPORT-9: byte-order marks and old line ends in OBJ files.
#[test]
fn obj_with_byte_order_mark_and_crlf_continuations() {
    let src = "\u{FEFF}v 0 0 0\r\nv 1 0 0\r\nv 0 1 0\r\nf 1 \\\r\n2 3\r\n";
    let o = obj::read_obj(src.as_bytes(), "x").unwrap();
    assert_eq!(o[0].mesh.triangles.len(), 1);
}

/// IMPORT-10, IMPORT-11: skipped supports and an unknown unit are noted.
#[test]
fn three_mf_notes_unknown_units_and_skipped_supports() {
    let m = cuboid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0));
    let tmf = threemf::threemf_bytes(&[
        threemf::ThreeMfObject {
            name: "part",
            mesh: &m,
            transform: rs_mesh::Mat4::IDENTITY,
        },
        threemf::ThreeMfObject {
            name: "support",
            mesh: &m,
            transform: rs_mesh::Mat4::translation(Vec3::new(20.0, 0.0, 0.0)),
        },
    ])
    .unwrap();
    // Make the second a support and the unit unknown, in the package.
    let zip = rs_mesh::zip::ZipArchive::parse(&tmf).unwrap();
    let mut w = rs_mesh::zip::ZipWriter::new();
    for e in zip.entries() {
        let mut data = zip.read_entry(e).unwrap();
        if e.name.ends_with(".model") {
            let text = String::from_utf8(data)
                .unwrap()
                .replace("unit=\"millimeter\"", "unit=\"millimeters\"")
                .replace(
                    "type=\"model\" name=\"support\"",
                    "type=\"support\" name=\"support\"",
                );
            assert!(text.contains("type=\"support\""), "{text}");
            data = text.into_bytes();
        }
        w.add(&e.name, &data, true).unwrap();
    }
    let f = read_model_bytes(&w.finish().unwrap(), Some("3mf"), "x").unwrap();
    assert_eq!(f.objects.len(), 1);
    assert!(
        f.notes.contains(&ImportNote::UnknownUnit {
            unit: "millimeters".into()
        }),
        "{:?}",
        f.notes
    );
    assert!(f.notes.contains(&ImportNote::SupportsSkipped { count: 1 }));
}

/// IMPORT-14: a file read by its contents says so, and gives the format
/// it was read as.
#[test]
fn a_file_read_by_its_contents_says_so() {
    let m = cuboid(Vec3::ZERO, Vec3::new(4.0, 4.0, 4.0));
    let f = read_model_bytes(&obj::obj_bytes(&[("c", &m)]).unwrap(), Some("stl"), "x").unwrap();
    assert_eq!(f.format, ModelFormat::Obj);
    assert_eq!(
        f.notes,
        [ImportNote::ReadByContents {
            extension: "stl".into(),
            format: ModelFormat::Obj
        }]
    );
}
