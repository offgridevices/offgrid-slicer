//! Probe tests (test campaign, angle "import"): odd and broken model files
//! and meshes, from bytes on disk to a mesh, and the repair steps. Tests
//! marked `#[ignore = "bug: IMPORT-n"]` show a problem listed in the
//! campaign report; the rest are coverage.

use std::time::Instant;

use rs_mesh::io::{obj, stl, threemf};
use rs_mesh::repair::{self, RepairOptions, analyze};
use rs_mesh::zip::ZipWriter;
use rs_mesh::{Mesh, MeshError, Vec3, cuboid, load_model_bytes};

fn cube(size: f64) -> Mesh {
    cuboid(Vec3::ZERO, Vec3::new(size, size, size))
}

fn ascii_stl(m: &Mesh, eol: &str) -> String {
    let mut s = format!("solid test{eol}");
    for t in 0..m.triangles.len() {
        let n = m.face_normal(t);
        s += &format!(
            "  facet normal {} {} {}{eol}    outer loop{eol}",
            n.x, n.y, n.z
        );
        for p in m.triangle(t) {
            s += &format!("      vertex {:e} {} {}{eol}", p.x, p.y, p.z);
        }
        s += &format!("    endloop{eol}  endfacet{eol}");
    }
    s + &format!("endsolid test{eol}")
}

fn binary(m: &Mesh) -> Vec<u8> {
    stl::stl_binary_bytes(m).unwrap()
}

/// `inner` (its winding reversed) inside `outer`: a closed hollow.
fn hollow_box(outer: f64, wall: f64) -> Mesh {
    let mut m = cube(outer);
    let mut cavity = cuboid(
        Vec3::new(wall, wall, wall),
        Vec3::new(outer - wall, outer - wall, outer - wall),
    );
    for t in &mut cavity.triangles {
        t.swap(1, 2);
    }
    m.append(&cavity);
    m
}

fn three_mf_package(model: &str) -> Vec<u8> {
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
    z.finish().unwrap()
}

fn mesh_xml(m: &Mesh) -> String {
    let mut s = String::from("<mesh><vertices>");
    for p in &m.positions {
        s += &format!("<vertex x=\"{}\" y=\"{}\" z=\"{}\"/>", p[0], p[1], p[2]);
    }
    s += "</vertices><triangles>";
    for t in &m.triangles {
        s += &format!(
            "<triangle v1=\"{}\" v2=\"{}\" v3=\"{}\"/>",
            t[0], t[1], t[2]
        );
    }
    s + "</triangles></mesh>"
}

// ----- STL -------------------------------------------------------------------

/// ASCII STL as different tools write it: CRLF, tabs, upper case keywords,
/// no final `endsolid`, a facet normal of NaN (ignored), several solids.
#[test]
fn ascii_stl_variants_read() {
    let m = cube(2.0);
    let crlf = ascii_stl(&m, "\r\n");
    assert_eq!(stl::read_stl(crlf.as_bytes()).unwrap().triangles.len(), 12);
    let upper = ascii_stl(&m, "\n")
        .replace("facet", "FACET")
        .replace("vertex", "VERTEX")
        .replace("  ", "\t");
    let r = stl::read_stl(upper.replace("solid", "SOLID").as_bytes()).unwrap();
    assert!((r.signed_volume() - 8.0).abs() < 1e-6);
    let no_end = ascii_stl(&m, "\n").replace("endsolid test\n", "");
    assert_eq!(
        stl::read_stl(no_end.as_bytes()).unwrap().triangles.len(),
        12
    );
    let nan_normal =
        ascii_stl(&m, "\n").replacen("facet normal 0 0 -1", "facet normal nan nan nan", 1);
    assert_eq!(
        stl::read_stl(nan_normal.as_bytes())
            .unwrap()
            .triangles
            .len(),
        12
    );
    // A solid name with non-UTF-8 bytes (Latin-1 "é").
    let mut latin = b"solid caf\xe9\n".to_vec();
    latin.extend_from_slice(ascii_stl(&m, "\n").split_once('\n').unwrap().1.as_bytes());
    assert_eq!(stl::read_stl(&latin).unwrap().triangles.len(), 12);
}

/// A binary STL whose 80-byte header begins with "solid" (SolidWorks and
/// others write that) and carries trailing bytes still reads as binary.
#[test]
fn binary_stl_with_solid_header_and_trailing_bytes() {
    let mut b = binary(&cube(3.0));
    b[..13].copy_from_slice(b"solid facet x");
    b.extend_from_slice(b"\0\0trailing");
    let r = stl::read_stl(&b).unwrap();
    assert_eq!(r.triangles.len(), 12);
    assert!((r.signed_volume() - 27.0).abs() < 1e-6);
}

/// One triangle with a NaN corner should not make the whole file
/// unreadable: the other triangles are good. Today the file is refused.
#[test]
fn binary_stl_with_one_nan_triangle_keeps_the_rest() {
    let mut b = binary(&cube(1.0));
    // Add a 13th record whose first corner is NaN.
    let mut rec = vec![0u8; 50];
    rec[12..16].copy_from_slice(&f32::NAN.to_le_bytes());
    b.extend_from_slice(&rec);
    b[80..84].copy_from_slice(&13u32.to_le_bytes());
    let r = stl::read_stl(&b);
    assert!(r.is_ok(), "{r:?}");
    assert_eq!(r.unwrap().triangles.len(), 12);
}

/// A binary STL whose triangle count field is 0 (written by some
/// streaming exporters) but whose records are all there.
#[test]
fn binary_stl_with_zero_count_but_records_reads_by_size() {
    let mut b = binary(&cube(1.0));
    b[80..84].copy_from_slice(&0u32.to_le_bytes());
    let r = stl::read_stl(&b);
    assert!(r.is_ok(), "{r:?}");
}

/// A cut-off download: the count says 12 triangles but the last record is
/// missing half its bytes. Today the file is refused with a technical
/// message; the 11 whole triangles could be read and the gap reported.
#[test]
fn truncated_binary_stl_reads_the_whole_records() {
    let b = binary(&cube(1.0));
    let cut = &b[..b.len() - 25];
    let r = stl::read_stl(cut);
    assert!(r.is_ok(), "{:?}", r.as_ref().err().map(ToString::to_string));
}

/// ASCII STL saved by a Windows text tool with a UTF-8 byte-order mark
/// before "solid": read as binary garbage and refused.
#[test]
fn ascii_stl_with_byte_order_mark_reads() {
    let mut b = vec![0xEF, 0xBB, 0xBF];
    b.extend_from_slice(ascii_stl(&cube(1.0), "\r\n").as_bytes());
    let r = stl::read_stl(&b);
    assert!(r.is_ok(), "{:?}", r.as_ref().err().map(ToString::to_string));
}

/// Empty and tiny files fail with an error, never a panic, and the error
/// text says what is wrong.
#[test]
fn empty_and_tiny_files_fail_cleanly() {
    for (bytes, ext) in [
        (&b""[..], Some("stl")),
        (&b""[..], Some("obj")),
        (&b""[..], Some("3mf")),
        (&b""[..], Some("glb")),
        (&b""[..], Some("zip")),
        (&b"solid\n"[..], Some("stl")),
        (&[0u8; 83][..], Some("stl")),
        (&[0u8; 84][..], Some("stl")),
        (&b"\0\0\0"[..], None),
    ] {
        let r = load_model_bytes(bytes, ext, "x");
        assert!(r.is_err(), "{ext:?} {} bytes", bytes.len());
    }
    let e = load_model_bytes(b"", Some("stl"), "x")
        .unwrap_err()
        .to_string();
    eprintln!("empty .stl: {e}");
    let e = load_model_bytes(&[0u8; 84], Some("stl"), "x")
        .unwrap_err()
        .to_string();
    eprintln!("84 zero bytes .stl: {e}");
}

/// The error text a person sees for broken files is plain, American
/// English ("unrecognized"), and does not talk about bytes and offsets.
/// (Fixer: one infinite corner and a cut-off last record are now read
/// past (IMPORT-5, IMPORT-6), so the broken STLs here have every corner
/// infinite and no whole record.)
#[test]
fn error_messages_are_plain_language() {
    let mut b = binary(&cube(1.0));
    for t in 0..12 {
        let o = 84 + t * 50 + 12;
        b[o..o + 4].copy_from_slice(&f32::INFINITY.to_le_bytes());
    }
    let msgs = [
        load_model_bytes(b"hello", None, "x")
            .unwrap_err()
            .to_string(),
        stl::read_stl(&b).unwrap_err().to_string(),
        stl::read_stl(&b[..84 + 40]).unwrap_err().to_string(),
    ];
    for m in &msgs {
        eprintln!("{m}");
        assert!(!m.contains("unrecognised"), "British spelling: {m}");
        assert!(!m.contains("byte"), "technical: {m}");
    }
}

/// Duplicate and degenerate triangles survive import untouched (the
/// importer never repairs) and the check reports them.
#[test]
fn duplicate_and_degenerate_triangles_are_reported() {
    let mut m = cube(1.0);
    m.triangles.push(m.triangles[0]);
    let mut flipped = m.triangles[1];
    flipped.swap(1, 2);
    m.triangles.push(flipped);
    // Zero-area sliver whose corners are all different points on a line.
    m.positions.push([0.5, 0.0, 0.0]);
    m.triangles.push([0, 1, 8]);
    let r = stl::read_stl(&binary(&m)).unwrap();
    assert_eq!(r.triangles.len(), 15);
    let a = analyze(&r);
    assert_eq!(a.duplicate_triangles, 2, "{a:?}");
    assert!(!a.is_closed());
    let (fixed, rep) = repair::repair(
        &r,
        &RepairOptions {
            remove_degenerate: Some(0.0),
            remove_duplicates: true,
            ..Default::default()
        },
    );
    assert_eq!(rep.duplicates_removed, 2);
    // The collinear sliver has three distinct indices: it is not
    // "degenerate" by index and stays; with a min-area it would go.
    eprintln!("after: {:?}", analyze(&fixed));
}

/// Large binary STL: load time and size (2 M triangles, ~100 MB).
#[test]
fn large_binary_stl_loads_in_reasonable_time() {
    // A finely split height field: 1000 × 1000 cells, closed underneath.
    let n = 1000;
    let heights: Vec<f64> = (0..(n + 1) * (n + 1))
        .map(|i| {
            let (x, y) = ((i % (n + 1)) as f64, (i / (n + 1)) as f64);
            2.0 + (x * 0.05).sin() + (y * 0.07).cos()
        })
        .collect();
    let m = rs_mesh::shapes::height_field(&heights, n + 1, 0.1);
    let b = binary(&m);
    let tris = m.triangles.len();
    let t0 = Instant::now();
    let r = load_model_bytes(&b, Some("stl"), "big").unwrap();
    let load = t0.elapsed();
    let t1 = Instant::now();
    let a = analyze(&r[0].mesh);
    let check = t1.elapsed();
    eprintln!(
        "{tris} triangles ({:.0} MB): load {:.0} ms, check {:.0} ms, closed {}",
        b.len() as f64 / 1e6,
        load.as_secs_f64() * 1e3,
        check.as_secs_f64() * 1e3,
        a.is_closed()
    );
    assert_eq!(r[0].mesh.triangles.len(), tris);
    assert!(load.as_secs_f64() < 10.0);
}

// ----- OBJ ------------------------------------------------------------------

/// OBJ variants: CRLF, `v x y z w`, vertex colours, `vt`/`vn`, groups,
/// negative indices; and a file with only CR line ends (classic Mac).
#[test]
fn obj_variants_read() {
    let src = "v 0 0 0 1.0\r\nv 1 0 0 1 0 0\r\nv 0 1 0\r\nvt 0 0\r\ng part\r\nusemtl red\r\nf -3/1 -2/1 -1/1\r\n";
    let o = obj::read_obj(src.as_bytes(), "x").unwrap();
    assert_eq!(o[0].mesh.triangles.len(), 1);
}

#[test]
fn obj_with_line_continuations_and_cr_only_line_ends_read() {
    // A long face record split with a backslash (joined into one line).
    let cont = "v 0 0 0\nv 1 0 0\nv 0 1 0\nv 0 0 1\nf 1 2 \\\n 3\n";
    let r = obj::read_obj(cont.as_bytes(), "x");
    assert!(r.is_ok(), "{r:?}");
    let cr = "v 0 0 0\rv 1 0 0\rv 0 1 0\rf 1 2 3\r";
    let r = obj::read_obj(cr.as_bytes(), "x");
    assert!(r.is_ok(), "{r:?}");
}

/// Two OBJ objects with the same name stay two objects (named alike).
#[test]
fn obj_objects_with_the_same_name() {
    let src =
        "o part\nv 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\no part\nv 5 0 0\nv 6 0 0\nv 5 1 0\nf 4 5 6\n";
    let o = obj::read_obj(src.as_bytes(), "x").unwrap();
    assert_eq!(o.len(), 2);
    assert_eq!((o[0].name.as_str(), o[1].name.as_str()), ("part", "part"));
}

// ----- 3MF ------------------------------------------------------------------

/// 3MF objects of type "support" (a slicer's own supports, as some tools
/// export them) are not models.
#[test]
fn three_mf_support_items_are_not_models() {
    let model = format!(
        "<model unit=\"millimeter\"><resources>\
         <object id=\"1\" type=\"model\" name=\"part\">{}</object>\
         <object id=\"2\" type=\"support\" name=\"supports\">{}</object>\
         <object id=\"3\" type=\"solidsupport\" name=\"solid supports\">{}</object>\
         </resources><build><item objectid=\"1\"/><item objectid=\"2\"/>\
         <item objectid=\"3\"/></build></model>",
        mesh_xml(&cube(10.0)),
        mesh_xml(&cuboid(Vec3::new(0.0, 0.0, -5.0), Vec3::new(1.0, 1.0, 0.0))),
        mesh_xml(&cuboid(Vec3::new(2.0, 0.0, -5.0), Vec3::new(3.0, 1.0, 0.0))),
    );
    let objs = threemf::read_3mf(&three_mf_package(&model)).unwrap();
    let names: Vec<&str> = objs.iter().map(|o| o.name.as_str()).collect();
    assert_eq!(names, ["part"], "{names:?}");
}

/// An unknown unit falls back to millimetres instead of failing the file.
#[test]
fn three_mf_unknown_unit_falls_back_to_millimetres() {
    let model = format!(
        "<model unit=\"millimeters\"><resources><object id=\"1\" type=\"model\">{}</object>\
         </resources><build><item objectid=\"1\"/></build></model>",
        mesh_xml(&cube(10.0))
    );
    let r = threemf::read_3mf(&three_mf_package(&model));
    assert!(r.is_ok(), "{r:?}");
}

/// A 3MF in inches comes in scaled to millimetres, translation included;
/// a mirroring build transform keeps the mesh outward.
#[test]
fn three_mf_inches_and_mirrored_items() {
    let model = format!(
        "<model unit=\"inch\"><resources><object id=\"1\" type=\"model\">{}</object>\
         </resources><build><item objectid=\"1\" transform=\"-1 0 0 0 1 0 0 0 1 2 0 0\"/></build></model>",
        mesh_xml(&cube(1.0))
    );
    let o = threemf::read_3mf(&three_mf_package(&model)).unwrap();
    let m = o[0].mesh.transformed(&o[0].transform);
    let b = m.bounds();
    assert!((b.size().x - 25.4).abs() < 1e-3, "{b:?}");
    assert!((b.min.x - 25.4).abs() < 1e-3, "translation scaled: {b:?}");
    assert!(m.signed_volume() > 0.0);
    assert!((m.signed_volume() - 25.4f64.powi(3)).abs() < 1.0);
}

/// A 3MF package with ZIP64 records (lib3mf, used by many CAD exporters,
/// writes them even for small files) is refused as "unsupported ZIP
/// feature". The archive itself is ordinary; only the end records are
/// the 64-bit kind.
#[test]
fn three_mf_with_zip64_end_records_reads() {
    let model = format!(
        "<model unit=\"millimeter\"><resources><object id=\"1\" type=\"model\">{}</object>\
         </resources><build><item objectid=\"1\"/></build></model>",
        mesh_xml(&cube(10.0))
    );
    let plain = three_mf_package(&model);
    let eocd = plain.len() - 22;
    let le16 = |b: &[u8], o: usize| u16::from_le_bytes([b[o], b[o + 1]]) as u64;
    let le32 = |b: &[u8], o: usize| u32::from_le_bytes(b[o..o + 4].try_into().unwrap()) as u64;
    let count = le16(&plain, eocd + 10);
    let cd_size = le32(&plain, eocd + 12);
    let cd_offset = le32(&plain, eocd + 16);
    let mut z = plain[..eocd].to_vec();
    let rec_at = z.len() as u64;
    z.extend_from_slice(&0x0606_4b50u32.to_le_bytes());
    z.extend_from_slice(&44u64.to_le_bytes());
    z.extend_from_slice(&45u16.to_le_bytes());
    z.extend_from_slice(&45u16.to_le_bytes());
    z.extend_from_slice(&0u32.to_le_bytes());
    z.extend_from_slice(&0u32.to_le_bytes());
    z.extend_from_slice(&count.to_le_bytes());
    z.extend_from_slice(&count.to_le_bytes());
    z.extend_from_slice(&cd_size.to_le_bytes());
    z.extend_from_slice(&cd_offset.to_le_bytes());
    z.extend_from_slice(&0x0706_4b50u32.to_le_bytes());
    z.extend_from_slice(&0u32.to_le_bytes());
    z.extend_from_slice(&rec_at.to_le_bytes());
    z.extend_from_slice(&1u32.to_le_bytes());
    z.extend_from_slice(&plain[eocd..]);
    let r = load_model_bytes(&z, Some("3mf"), "x");
    assert!(r.is_ok(), "{:?}", r.as_ref().err().map(ToString::to_string));
}

/// Every truncation of a 3MF fails or parses, never panics; a 3MF with
/// a triangle out of range is refused with an error.
#[test]
fn three_mf_truncations_and_bad_indices() {
    let model = format!(
        "<model><resources><object id=\"1\" type=\"model\">{}</object>\
         </resources><build><item objectid=\"1\"/></build></model>",
        mesh_xml(&cube(10.0))
    );
    let p = three_mf_package(&model);
    for len in 0..p.len() {
        let _ = load_model_bytes(&p[..len], Some("3mf"), "x");
    }
    let nan = model.replacen("x=\"0\"", "x=\"NaN\"", 1);
    assert!(threemf::read_3mf(&three_mf_package(&nan)).is_err());
}

// ----- repair -----------------------------------------------------------------

/// Repair on a correct hollow (a solid with a sealed inner cavity, wound
/// inward as it must be) turns the cavity outward and then removes it as
/// a "hidden inner piece": the hollow becomes solid. Default repair
/// settings (Join points, Remove broken, Fix flipped, Fill holes, Remove
/// hidden on).
#[test]
fn repair_keeps_a_sealed_hollow() {
    let m = hollow_box(20.0, 2.0);
    let before = analyze(&m);
    assert!(before.is_clean(), "{before:?}");
    let want = 20f64.powi(3) - 16f64.powi(3);
    assert!((before.signed_volume - want).abs() < 1e-6);
    let opts = RepairOptions {
        weld_tolerance: Some(1e-4),
        remove_degenerate: Some(0.0),
        remove_duplicates: true,
        orient: true,
        fill_holes_max_edges: Some(100_000),
        remove_small_shells: None,
        remove_hidden_shells: true,
    };
    let (fixed, rep) = repair::repair(&m, &opts);
    eprintln!(
        "flipped {} (components inverted {}), hidden removed {}, volume {:.0} → {:.0} mm³",
        rep.orient.flipped,
        rep.orient.components_inverted,
        rep.hidden_shells_removed,
        before.signed_volume,
        rep.after.signed_volume
    );
    assert!(
        (fixed.signed_volume() - want).abs() < 1e-6,
        "hollow became {:.0} mm³ (want {want:.0})",
        fixed.signed_volume()
    );
}

/// Orient alone already turns the cavity of a hollow outward.
#[test]
fn orient_keeps_a_cavity_inward() {
    let mut m = hollow_box(20.0, 2.0);
    let rep = repair::orient_consistently(&mut m);
    assert_eq!(rep.flipped, 0, "{rep:?}");
}

/// Whole mesh inside out → repair turns it outward; a few flipped faces
/// are turned; two overlapping cubes stay both (neither is hidden).
#[test]
fn repair_turns_inside_out_and_keeps_overlaps() {
    let mut inv = cube(5.0);
    for t in &mut inv.triangles {
        t.swap(1, 2);
    }
    let (fixed, _) = repair::repair(
        &inv,
        &RepairOptions {
            orient: true,
            ..Default::default()
        },
    );
    assert!((fixed.signed_volume() - 125.0).abs() < 1e-6);
    let mut both = cube(10.0);
    both.append(&cuboid(
        Vec3::new(5.0, 5.0, 5.0),
        Vec3::new(15.0, 15.0, 15.0),
    ));
    let (fixed, rep) = repair::repair(
        &both,
        &RepairOptions {
            orient: true,
            remove_hidden_shells: true,
            ..Default::default()
        },
    );
    assert_eq!(rep.hidden_shells_removed, 0);
    assert_eq!(fixed.triangles.len(), 24);
}

/// Filling one big hole (an open-bottomed cylinder, as scans and
/// sculpts often are) finishes quickly.
#[test]
fn fill_one_big_hole_time() {
    for n in [500usize, 1000, 2000] {
        let mut m = rs_mesh::shapes::frustum(40.0, 40.0, 10.0, n, 0.0);
        // Drop the bottom cap: every triangle touching z = 0 only.
        m.triangles
            .retain(|t| !t.iter().all(|&i| m.positions[i as usize][2].abs() < 1e-6));
        let r = analyze(&m);
        let t0 = Instant::now();
        let f = repair::fill_holes(&mut m, 100_000);
        let dt = t0.elapsed().as_secs_f64();
        eprintln!(
            "hole of {} edges: filled {} loops in {:.2} s, closed {}",
            r.open_edges,
            f.loops_filled,
            dt,
            analyze(&m).is_closed()
        );
        assert!(analyze(&m).is_closed());
    }
}

#[test]
fn fill_a_5000_edge_hole_within_two_seconds() {
    let n = 5000;
    let mut m = rs_mesh::shapes::frustum(40.0, 40.0, 10.0, n, 0.0);
    m.triangles
        .retain(|t| !t.iter().all(|&i| m.positions[i as usize][2].abs() < 1e-6));
    let t0 = Instant::now();
    repair::fill_holes(&mut m, 100_000);
    let dt = t0.elapsed().as_secs_f64();
    eprintln!("5000-edge hole: {dt:.1} s");
    assert!(dt < 2.0, "{dt:.1} s");
}

/// Joining points with the default tolerance on a model far from the
/// origin, and on a tiny model (0.5 mm): nothing collapses.
#[test]
fn weld_on_far_and_tiny_models() {
    let far = cuboid(
        Vec3::new(10_000.0, 10_000.0, 0.0),
        Vec3::new(10_010.0, 10_010.0, 10.0),
    );
    let mut f = far.clone();
    assert_eq!(repair::weld_within(&mut f, 1e-4), 0);
    assert_eq!(f.triangles.len(), 12);
    let mut tiny = cube(0.0005);
    let merged = repair::weld_within(&mut tiny, 1e-4);
    eprintln!("0.5 µm cube: {merged} points merged at the default 0.0001 mm");
    let mut small = cube(0.5);
    assert_eq!(repair::weld_within(&mut small, 1e-4), 0);
}

/// Many separate shells (a sprue of 2,000 small parts): check and repair
/// run in reasonable time and keep every part.
#[test]
fn many_shells_check_and_repair() {
    let mut m = Mesh::default();
    for i in 0..2000 {
        let (x, y) = ((i % 50) as f64 * 3.0, (i / 50) as f64 * 3.0);
        m.append(&cuboid(
            Vec3::new(x, y, 0.0),
            Vec3::new(x + 2.0, y + 2.0, 2.0),
        ));
    }
    let t0 = Instant::now();
    let a = analyze(&m);
    assert_eq!(a.components, 2000);
    let (fixed, rep) = repair::repair(
        &m,
        &RepairOptions {
            weld_tolerance: Some(1e-4),
            remove_degenerate: Some(0.0),
            remove_duplicates: true,
            orient: true,
            fill_holes_max_edges: Some(100_000),
            remove_small_shells: None,
            remove_hidden_shells: true,
        },
    );
    eprintln!(
        "2000 shells: check + repair {:.2} s",
        t0.elapsed().as_secs_f64()
    );
    assert_eq!(rep.hidden_shells_removed, 0);
    assert_eq!(analyze(&fixed).components, 2000);
}

/// A model with the wrong error variant is still an error, not a panic,
/// for a ZIP with no models in it.
#[test]
fn zip_without_models_is_an_error() {
    let mut z = ZipWriter::new();
    z.add("readme.txt", b"hello", true).unwrap();
    let b = z.finish().unwrap();
    let r = load_model_bytes(&b, Some("zip"), "x");
    assert!(matches!(r, Err(MeshError::UnknownFormat { .. })), "{r:?}");
}

/// A file whose extension does not match its contents (an OBJ saved as
/// `.stl`, an STL named `.obj`, a 3MF renamed `.stl`): the extension wins
/// and the file is refused, although the contents say what it is.
#[test]
fn wrong_extension_falls_back_to_the_contents() {
    let m = cube(4.0);
    let objb = obj::obj_bytes(&[("c", &m)]).unwrap();
    let stlb = binary(&m);
    let tmf = threemf::threemf_bytes(&[threemf::ThreeMfObject {
        name: "c",
        mesh: &m,
        transform: rs_mesh::Mat4::IDENTITY,
    }])
    .unwrap();
    let mut failed = Vec::new();
    for (what, bytes, ext) in [
        ("OBJ as .stl", &objb, "stl"),
        ("STL as .obj", &stlb, "obj"),
        ("3MF as .stl", &tmf, "stl"),
        ("STL as .3mf", &stlb, "3mf"),
    ] {
        if let Err(e) = load_model_bytes(bytes, Some(ext), "x") {
            failed.push(format!("{what}: {e}"));
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");
}

/// Upper-case extensions and no extension at all read by contents.
#[test]
fn upper_case_and_missing_extensions() {
    let m = cube(4.0);
    assert!(load_model_bytes(&binary(&m), Some("STL"), "x").is_ok());
    assert!(load_model_bytes(&binary(&m), None, "x").is_ok());
    let o = obj::obj_bytes(&[("c", &m)]).unwrap();
    assert!(load_model_bytes(&o, Some("Obj"), "x").is_ok());
    assert!(load_model_bytes(&o, None, "x").is_ok());
}
