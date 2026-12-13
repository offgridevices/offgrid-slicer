//! Test shapes for checking orientation and supports: the kinds of model
//! people print in resin, each with the trouble it brings (used by the
//! audit example, the regression tests and the app's picture tests).

use std::f64::consts::PI;

use rs_mesh::shapes::{extrude, frustum, sphere, torus};
use rs_mesh::{Mat4, Mesh, Vec3, cuboid};

/// Every sample with its name.
pub fn all() -> Vec<(&'static str, Mesh)> {
    vec![
        ("figure", figure()),
        ("tower", tower()),
        ("cup", cup()),
        ("plate", plate()),
        ("bracket", bracket()),
    ]
}

fn v(x: f64, y: f64, z: f64) -> Vec3 {
    Vec3::new(x, y, z)
}

fn moved(mut m: Mesh, by: Vec3) -> Mesh {
    m.transform(&Mat4::translation(by));
    m
}

fn turned(mut m: Mesh, axis: Vec3, deg: f64) -> Mesh {
    m.transform(&Mat4::rotation(axis, deg.to_radians()));
    m
}

/// A miniature on a round base: legs, body, head with a hat brim, one arm
/// held out and a sword raised.
pub fn figure() -> Mesh {
    let mut m = frustum(12.5, 12.0, 3.0, 64, 0.0);
    for x in [-3.0, 3.0] {
        m.append(&moved(frustum(2.2, 2.6, 14.0, 24, 0.0), v(x, 0.0, 3.0)));
    }
    m.append(&moved(frustum(5.5, 6.5, 13.0, 32, 0.0), v(0.0, 0.0, 16.0)));
    m.append(&moved(sphere(4.0, 32), v(0.0, 0.0, 33.0)));
    m.append(&moved(torus(4.5, 0.8, 32), v(0.0, 0.0, 34.5)));
    // Arm out sideways, a hand at its end.
    let arm = turned(frustum(1.8, 1.5, 11.0, 20, 0.0), Vec3::Y, 90.0);
    m.append(&moved(arm, v(5.0, 0.0, 26.0)));
    m.append(&moved(sphere(2.0, 16), v(16.5, 0.0, 26.0)));
    // A sword raised from the hand, tilted forward.
    let blade = turned(cuboid(v(-0.6, -0.2, 0.0), v(0.6, 0.2, 18.0)), Vec3::X, 25.0);
    m.append(&moved(blade, v(16.5, 0.0, 27.0)));
    m
}

/// A tall tower with ledges on alternate sides and a cantilevered top.
pub fn tower() -> Mesh {
    let mut m = cuboid(v(-5.0, -5.0, 0.0), v(5.0, 5.0, 80.0));
    for (k, z) in [20.0, 40.0, 60.0].into_iter().enumerate() {
        let (x0, x1) = if k % 2 == 0 {
            (5.0, 15.0)
        } else {
            (-15.0, -5.0)
        };
        m.append(&cuboid(v(x0, -3.0, z), v(x1, 3.0, z + 2.0)));
    }
    m.append(&cuboid(v(-5.0, -5.0, 80.0), v(25.0, 5.0, 83.0)));
    m
}

/// A solid turned about z through the profile `(r, z)`, which starts and
/// ends on the axis.
fn revolve(profile: &[(f64, f64)], segments: usize) -> Mesh {
    let n = segments;
    let mut p = Vec::new();
    for &(r, z) in profile {
        for k in 0..n {
            let a = 2.0 * PI * k as f64 / n as f64;
            p.push([(r * a.cos()) as f32, (r * a.sin()) as f32, z as f32]);
        }
    }
    let mut t = Vec::new();
    for i in 0..profile.len() - 1 {
        for k in 0..n {
            let (a, b) = ((i * n + k) as u32, (i * n + (k + 1) % n) as u32);
            let (c, d) = (a + n as u32, b + n as u32);
            t.push([a, b, d]);
            t.push([a, d, c]);
        }
    }
    let mut m = Mesh::new(p, t);
    if m.signed_volume() < 0.0 {
        for tri in &mut m.triangles {
            tri.swap(1, 2);
        }
    }
    m
}

/// An open cup standing on its floor, opening up: printed so, the film
/// seals its opening and every peel pulls a vacuum in it (a suction cup);
/// turned opening down, resin flows in from below.
pub fn cup() -> Mesh {
    let (r, h, wall) = (15.0, 30.0, 2.0);
    let profile = [
        (0.0, 0.0),
        (r, 0.0),
        (r, h),
        (r - wall, h),
        (r - wall, wall),
        (0.0, wall),
    ];
    revolve(&profile, 64)
}

/// A flat plate.
pub fn plate() -> Mesh {
    cuboid(v(-30.0, -20.0, 0.0), v(30.0, 20.0, 2.0))
}

/// An L bracket with two holes in each leg.
pub fn bracket() -> Mesh {
    let circle = |cx: f64, cy: f64, r: f64| -> Vec<[f64; 2]> {
        (0..32)
            .map(|k| {
                let a = 2.0 * PI * f64::from(k) / 32.0;
                [cx + r * a.cos(), cy + r * a.sin()]
            })
            .collect()
    };
    let foot = vec![
        vec![[0.0, 0.0], [40.0, 0.0], [40.0, 20.0], [0.0, 20.0]],
        circle(10.0, 10.0, 2.5),
        circle(30.0, 10.0, 2.5),
    ];
    let mut m = extrude(&foot, 4.0);
    let wall = extrude(&foot, 4.0);
    let wall = turned(wall, Vec3::X, 90.0);
    m.append(&moved(wall, v(0.0, 4.0, 0.0)));
    m
}
