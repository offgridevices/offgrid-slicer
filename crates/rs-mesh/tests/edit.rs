//! Model editing: planar cut and export round trips, on synthetic meshes.

use rs_mesh::io::obj::{obj_bytes, read_obj};
use rs_mesh::io::threemf::{ThreeMfObject, read_3mf, threemf_bytes};
use rs_mesh::{CutKeep, Mat4, Plane, Vec3, cuboid, load_model_bytes, planar_cut};

#[test]
fn obj_and_3mf_round_trip() {
    let a = cuboid(Vec3::new(-1.5, 0.25, 3.0), Vec3::new(2.0, 1.0, 7.125));
    // Awkward coordinates: tiny, huge and negative zero.
    let mut b = planar_cut(
        &cuboid(Vec3::new(0.1, 0.2, 0.3), Vec3::new(1e4, 3.3, 1e-3 + 0.3)),
        &Plane::new(Vec3::new(5.0, 0.0, 0.0), Vec3::new(1.0, 0.3, 0.0)),
        CutKeep::Below,
    )
    .unwrap()
    .below;
    b.positions[0][2] = -0.0;
    b.positions[1][0] = 1.0e-30;
    let objects = [("box & <cut>", &a), ("piece #2\nline", &b)];

    // OBJ: same triangle soups (vertices are renumbered by first use).
    let data = obj_bytes(&objects).unwrap();
    let back = read_obj(&data, "x").unwrap();
    assert_eq!(back.len(), 2);
    assert_eq!(back[0].name, "box & <cut>");
    assert_eq!(back[1].name, "piece _2_line");
    for (o, (_, m)) in back.iter().zip(&objects) {
        assert_eq!(o.mesh.to_soup(), m.to_soup());
    }
    let sniffed = load_model_bytes(&data, None, "x").unwrap();
    assert_eq!(sniffed.len(), 2);

    // 3MF: identical meshes, names and transforms.
    let tr = Mat4::compose(
        Vec3::new(10.0, -2.5, 0.125),
        Vec3::new(0.1, 0.2, 0.3),
        Vec3::new(1.0, 1.0, 1.0),
    );
    let objs = [
        ThreeMfObject {
            name: objects[0].0,
            mesh: &a,
            transform: Mat4::IDENTITY,
        },
        ThreeMfObject {
            name: objects[1].0,
            mesh: &b,
            transform: tr,
        },
    ];
    let data = threemf_bytes(&objs).unwrap();
    let back = read_3mf(&data).unwrap();
    assert_eq!(back.len(), 2);
    assert_eq!(back[0].name, "box & <cut>");
    assert_eq!(back[1].name, "piece #2 line");
    assert_eq!(back[0].mesh, a);
    assert_eq!(back[0].transform, Mat4::IDENTITY);
    // −0.0 is welded to 0.0 by the reader; otherwise bit-identical.
    let mut b0 = b.clone();
    b0.positions[0][2] = 0.0;
    assert_eq!(back[1].mesh, b0);
    assert_eq!(back[1].transform, tr);
    let sniffed = load_model_bytes(&data, None, "x").unwrap();
    assert_eq!(sniffed.len(), 2);

    // Writers refuse what readers would reject.
    let mut bad = a.clone();
    bad.positions[0][0] = f32::NAN;
    assert!(obj_bytes(&[("bad", &bad)]).is_err());
    assert!(
        threemf_bytes(&[ThreeMfObject {
            name: "bad",
            mesh: &bad,
            transform: Mat4::IDENTITY
        }])
        .is_err()
    );
}
