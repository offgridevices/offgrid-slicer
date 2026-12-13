//! Probe (test/settings): each raft shape's starting settings against the
//! expected values a raft gets when that shape is picked.

use rs_supports::RaftShape;

/// (shape, size mm, flare %, scale %, precision mm) expected; `None` where
/// the shape sets no value.
type Start = (RaftShape, f64, Option<f64>, f64, Option<f64>);

const EXPECTED: &[Start] = &[
    (RaftShape::Wall, 1.0, Some(200.0), 100.0, Some(0.5)),
    (RaftShape::Outline, 0.5, Some(100.0), 200.0, Some(1.0)),
    (RaftShape::Rectangle, 0.5, Some(100.0), 100.0, None),
    (RaftShape::Grid, 1.5, None, 100.0, None),
    (RaftShape::Pixels, 0.5, Some(100.0), 200.0, Some(1.0)),
    (RaftShape::RoundPixels, 0.5, Some(100.0), 200.0, Some(1.0)),
    (RaftShape::Web, 0.5, None, 100.0, None),
    (RaftShape::Cylinder, 0.5, Some(100.0), 100.0, None),
    (RaftShape::Cube, 0.5, Some(100.0), 100.0, None),
];

#[test]
fn raft_shapes_start_with_expected_settings() {
    let mut off = Vec::new();
    for &(shape, size, angle, scale, precision) in EXPECTED {
        let f = shape.defaults();
        if f.size != size {
            off.push(format!("{shape:?} thickness {} (expected {size})", f.size));
        }
        if let Some(a) = angle
            && f.angle != a
        {
            off.push(format!("{shape:?} flare {} (expected {a})", f.angle));
        }
        if f.scale != scale {
            off.push(format!("{shape:?} scale {} (expected {scale})", f.scale));
        }
        if let Some(p) = precision
            && f.precision != p
        {
            off.push(format!("{shape:?} spacing {} (expected {p})", f.precision));
        }
    }
    assert!(off.is_empty(), "{off:#?}");
}
