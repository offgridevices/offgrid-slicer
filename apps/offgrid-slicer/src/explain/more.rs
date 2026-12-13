//! The scenes of the cards for rafts, the printer's motion and light, the
//! layer images, hollowing and placing models: each a small piece of real
//! geometry (the raft from the raft builder, supports from the support
//! builder) or a plain drawing of the printer, with the one part the card
//! is about in [`Look::Mark`].

use std::sync::Arc;

use rs_mesh::{Mat4, Mesh, Vec3};
use rs_scene::FoundationSettings;
use rs_supports::{
    AutoSupportOptions, BuildOptions, RaftBase, RaftInput, RaftShape, SupportPreset,
};

use super::{Look, Scene, Sweep, Topic, auto_supports, ball, look, slab};
use crate::viewport::Camera;

/// Frame `k` of `topic` (one of this file's).
pub(super) fn scene(topic: Topic, sweep: Sweep, k: usize) -> Scene {
    let v = sweep.value(k);
    let on = k > 0;
    match topic {
        Topic::RaftShape => raft(RaftShape::ALL[k % RaftShape::ALL.len()], |_| {}),
        Topic::RaftThickness => raft(RaftShape::Wall, |r| r.size = v),
        Topic::RaftFlare => raft(RaftShape::Rectangle, |r| {
            r.size = 1.5;
            r.angle = v;
        }),
        Topic::RaftGrow => raft(RaftShape::Outline, |r| r.scale = v),
        Topic::RaftWidth => raft(RaftShape::Rectangle, |r| r.set_extra_f64("width", v)),
        Topic::RaftDepth => raft(RaftShape::Rectangle, |r| r.set_extra_f64("height", v)),
        Topic::RaftSize => raft(RaftShape::Cylinder, |r| r.scale = v),
        // Pads small enough to stand apart, without the flare at their
        // foot, so each pad shows.
        Topic::RaftPixelSpacing => raft(RaftShape::Pixels, |r| {
            r.precision = v;
            r.scale = 30.0;
            r.angle = 0.0;
        }),
        Topic::RaftPixelSize => raft(RaftShape::Pixels, |r| {
            r.precision = 1.5;
            r.scale = v;
            r.angle = 0.0;
        }),
        Topic::RaftWallWidth => raft(RaftShape::Wall, |r| r.wall = v),
        Topic::RaftWallHeight => raft(RaftShape::Wall, |r| r.extra_wall = v),
        Topic::RaftBarWidth => raft(RaftShape::Grid, |r| r.wall = v),
        Topic::SupportsOnRaft => raft(RaftShape::Rectangle, |r| r.base_support = on),
        Topic::ExposureTime => cure((v - 1.0) / 4.0),
        Topic::LightIntensity => cure((v - 30.0) / 70.0),
        Topic::BottomExposure => bottom((v - 10.0) / 50.0),
        Topic::BottomLayers => layers(v as usize, 0),
        Topic::TransitionLayers => layers(3, v as usize),
        Topic::LiftDistance | Topic::Lift2Distance => {
            let first = if topic == Topic::Lift2Distance {
                2.0
            } else {
                0.0
            };
            printer(first + v, 0.0, (first > 0.0).then_some(first))
        }
        Topic::LiftSpeed | Topic::Lift2Speed => {
            let lo = if topic == Topic::Lift2Speed {
                60.0
            } else {
                30.0
            };
            // The layer still sticks to the film: the film is pulled up
            // with it, further the faster the plate rises.
            let bow = pull(v, lo);
            printer(bow, bow, None)
        }
        Topic::RetractSpeed | Topic::Retract2Speed => printer(0.8, -pull(v, 30.0), None),
        Topic::Retract2Distance => printer(v, 0.0, Some(0.0)),
        Topic::AntiAliasing => super::raster::scene(super::raster::Part::AntiAliasing, k, v),
        Topic::Blur => super::raster::scene(super::raster::Part::Blur, k, v),
        Topic::WallThickness => hollow_box(v, None),
        Topic::DrainHoleDiameter => hollow_box(2.0, Some(v)),
        Topic::ModelLift => lifted(v),
        Topic::ArrangeSpacing => super::object::packed(4, v, true).0,
        _ => Scene {
            parts: Vec::new(),
            camera: Camera::default(),
            overhangs: None,
        },
    }
}

// ===== Rafts =====================================================================

/// The ball on automatic supports over a raft of `shape`, its settings
/// changed by `set`; the raft in [`Look::Mark`].
fn raft(shape: RaftShape, set: impl FnOnce(&mut FoundationSettings)) -> Scene {
    let mut r = shape.defaults();
    set(&mut r);
    let model = ball();
    let o = AutoSupportOptions::for_preset(SupportPreset::Medium);
    let options = BuildOptions {
        raft: RaftBase::from_foundation(&r),
        ..BuildOptions::default()
    };
    let (supports, feet) = auto_supports(&model, &o, &options);
    let input = RaftInput {
        settings: &r,
        model: &model,
        frame: Mat4::IDENTITY,
        plate_size: [super::PLATE_MM, super::PLATE_MM],
        feet: &feet,
    };
    let raft = rs_supports::build_raft(&input).unwrap_or_default();
    Scene {
        parts: vec![
            (Arc::new(raft), Look::Mark),
            (Arc::new(supports), Look::Support),
            (Arc::new(model), Look::Model),
        ],
        camera: look(Vec3::new(0.0, 0.0, 2.0), 40.0, 160.0, 34.0),
        overhangs: None,
    }
}

// ===== The printer: plate, print and film ========================================

/// Where the vat's film is, mm above the screen (the scene's plate).
const FILM_Z: f64 = 4.0;
/// The film's thickness, drawn.
const FILM_T: f64 = 0.4;
/// The print hanging from the build plate: its height and footprint.
const PRINT_H: f64 = 7.0;
const PRINT_W: f64 = 10.0;
/// The build plate's footprint and thickness.
const PLATE_W: f64 = 26.0;
const PLATE_T: f64 = 3.0;

/// How far the film bows at speed `v` mm/min (from `lo`, the low end of
/// the card's sweep): more the faster the plate moves.
fn pull(v: f64, lo: f64) -> f64 {
    0.25 + 2.5 * ((v - lo) / (lo * 9.0)).clamp(0.0, 1.0)
}

/// The printer as the layer peels: the print hanging from the build plate
/// `gap` mm above the film, the film bowed `bow` mm toward the print
/// (below 0: away from it, as the plate comes down). The gap is marked;
/// with `first`, only the part above that height (a second stage).
fn printer(gap: f64, bow: f64, first: Option<f64>) -> Scene {
    let top = FILM_Z + FILM_T;
    let print_lo = top + gap;
    let half = PRINT_W / 2.0;
    let print = slab([-half, -half, print_lo], [half, half, print_lo + PRINT_H]);
    let p = PLATE_W / 2.0;
    let plate_lo = print_lo + PRINT_H;
    let plate = slab([-p, -p * 0.7, plate_lo], [p, p * 0.7, plate_lo + PLATE_T]);
    // The gap, as a thin amber post beside the print.
    let from = top + first.unwrap_or(0.0);
    let mark = if print_lo - from > 0.05 {
        let mut m = rs_mesh::shapes::frustum(0.35, 0.35, print_lo - from, 16, 0.0);
        m.transform(&Mat4::translation(Vec3::new(half + 2.0, 0.0, from)));
        m
    } else {
        Mesh::default()
    };
    Scene {
        parts: vec![
            (Arc::new(film(bow)), Look::Film),
            (Arc::new(print), Look::Model),
            (Arc::new(plate), Look::Metal),
            (Arc::new(mark), Look::Mark),
        ],
        camera: look(Vec3::new(0.0, 0.0, 9.0), 60.0, 160.0, 2.0),
        overhangs: None,
    }
}

/// The vat's film, round, with a smooth bow of `bow` mm in its middle
/// (up toward the print, or down when below 0).
fn film(bow: f64) -> Mesh {
    let r = 18.0;
    let mut rings = vec![(0.0, r), (FILM_T, r)];
    if bow.abs() > 1e-3 {
        // Flat under the print's footprint, easing down outside it.
        let n = 16;
        let flat = PRINT_W / 2.0;
        for i in 1..=n {
            let x = flat + (r - flat) * (1.0 - i as f64 / n as f64);
            let h = bow.abs() * (-((x - flat) / 3.5).powi(2)).exp();
            rings.push((FILM_T + h, x));
        }
    }
    let mut m = rs_mesh::shapes::lathe(&rings, 64, 0.0);
    if bow < 0.0 {
        m.mirror(Vec3::new(0.0, 0.0, FILM_T / 2.0), Vec3::Z);
    }
    m.transform(&Mat4::translation(Vec3::new(0.0, 0.0, FILM_Z)));
    m
}

// ===== Light and layers ==========================================================

/// A test piece with fine pins and a narrow slot, as cured by a dose
/// `c` (0 too little, 1 too much): thin pins break off when underexposed,
/// everything swells and the slot closes when overexposed.
fn cure(c: f64) -> Scene {
    let c = c.clamp(0.0, 1.0);
    let bleed = -0.22 + 0.5 * c;
    let mut m = slab([-8.0, -3.0, 0.0], [8.0, 3.0, 1.2]);
    // Pins, thinnest first.
    for (i, d) in [0.3, 0.45, 0.6, 0.8, 1.0].into_iter().enumerate() {
        let r = d / 2.0 + bleed;
        if r < 0.08 {
            continue; // too thin to cure: missing
        }
        // A thin pin that barely cures breaks off part way.
        let h = 6.0 * ((r - 0.08) / 0.2).clamp(0.25, 1.0);
        let mut pin = rs_mesh::shapes::frustum(r, r, h, 24, 0.0);
        pin.transform(&Mat4::translation(Vec3::new(
            -6.5 + i as f64 * 2.4,
            -1.2,
            1.2,
        )));
        m.append(&pin);
    }
    // Two walls with a 0.8 mm slot between them, narrowing as it bleeds.
    let gap = (0.8 - 2.0 * bleed).max(0.0);
    let w = 0.7 + bleed;
    let x0 = 3.0 - gap / 2.0;
    m.append(&slab([x0 - w, 0.6, 1.2], [x0, 2.6, 6.0]));
    m.append(&slab([x0 + gap, 0.6, 1.2], [x0 + gap + w, 2.6, 6.0]));
    Scene {
        parts: vec![(Arc::new(m), Look::Model)],
        camera: look(Vec3::new(0.0, 0.0, 3.2), 24.0, 200.0, 18.0),
        overhangs: None,
    }
}

/// A block on the plate whose first layers (marked) are cured by a bottom
/// dose `c`: too little and they shrink and let go of the plate, too much
/// and they spread into a foot.
fn bottom(c: f64) -> Scene {
    let c = c.clamp(0.0, 1.0);
    let grow = -0.6 + 1.8 * c;
    let lift = 0.9 * (1.0 - 2.0 * c).max(0.0);
    let (band, h) = (1.2, 5.0);
    let foot = slab(
        [-5.0 - grow, -5.0 - grow, lift],
        [5.0 + grow, 5.0 + grow, lift + band],
    );
    let body = slab([-5.0, -5.0, lift + band], [5.0, 5.0, lift + band + h]);
    Scene {
        parts: vec![(Arc::new(foot), Look::Mark), (Arc::new(body), Look::Model)],
        camera: look(Vec3::new(0.0, 0.0, 2.5), 34.0, 160.0, 14.0),
        overhangs: None,
    }
}

/// A block printed in thick, visible layers: the first `bottom` marked,
/// the next `transition` stepping from the mark to the model's colour.
fn layers(bottom: usize, transition: usize) -> Scene {
    let (n, t, seam) = (16, 0.55, 0.07);
    let mut parts = Vec::new();
    for i in 0..n {
        let z = i as f64 * t;
        let layer = slab([-5.0, -4.0, z], [5.0, 4.0, z + t - seam]);
        let look = if i < bottom {
            Look::Mark
        } else if i < bottom + transition {
            let f = (i - bottom + 1) as f64 / (transition + 1) as f64;
            Look::Blend((f * 255.0).round() as u8)
        } else {
            Look::Model
        };
        parts.push((Arc::new(layer), look));
    }
    Scene {
        parts,
        camera: look(Vec3::new(0.0, 0.0, 4.4), 30.0, 160.0, 12.0),
        overhangs: None,
    }
}

// ===== Hollowing and drain holes =================================================

/// A hollowed block with walls `t` thick, cut open at the front so its
/// inside shows; with a drain hole of `hole` mm through its top. (The
/// infill cards' blocks are hollowed for real: `infill.rs`.)
fn hollow_box(t: f64, hole: Option<f64>) -> Scene {
    let (w, d, h) = (9.0, 7.0, 12.0);
    let mut m = Mesh::default();
    // Floor, back, sides; the front is cut away.
    m.append(&slab([-w, -d, 0.0], [w, d, t]));
    m.append(&slab([-w, d - t, t], [w, d, h - t]));
    m.append(&slab([-w, -d, t], [-w + t, d - t, h - t]));
    m.append(&slab([w - t, -d, t], [w, d - t, h - t]));
    let mut parts = Vec::new();
    match hole {
        Some(dia) => {
            // The lid, whole, with a hole through it; the dark inside shows
            // through the hole.
            let r = dia / 2.0;
            let outline = vec![[-w, -d], [w, -d], [w, d], [-w, d]];
            let circle: Vec<[f64; 2]> = (0..48)
                .map(|i| {
                    let a = std::f64::consts::TAU * i as f64 / 48.0;
                    [r * a.cos(), r * a.sin()]
                })
                .collect();
            let mut lid = rs_mesh::shapes::extrude(&[outline, circle], t);
            lid.transform(&Mat4::translation(Vec3::new(0.0, 0.0, h - t)));
            m.append(&lid);
            // Closed at the front too, seen from above.
            m.append(&slab([-w, -d, t], [w, -d + t, h - t]));
            let dark = slab([-w + t, -d + t, t], [w - t, d - t, t + 0.1]);
            parts.push((Arc::new(dark), Look::Hole));
            parts.push((Arc::new(m), Look::Model));
            return Scene {
                parts,
                camera: look(Vec3::new(0.0, 0.0, h - 2.0), 34.0, 160.0, 58.0),
                overhangs: None,
            };
        }
        None => {
            m.append(&slab([-w, -d, h - t], [w, d, h]));
        }
    }
    parts.push((Arc::new(m), Look::Model));
    Scene {
        parts,
        // From the open front (the camera at yaw 180 looks at the back).
        camera: look(Vec3::new(0.0, 0.0, h / 2.0), 44.0, 20.0, 16.0),
        overhangs: None,
    }
}

/// The hollowed block cut open at the front (walls 2 mm), with the drain
/// hole the app cuts (`rs_hollow::drain_hole`) through the middle of its
/// top: `diameter` wide, reaching `past` mm past the wall into the hollow,
/// with `sides` sides (4: square). The hole marked.
pub(super) fn drain_hole(diameter: f64, past: f64, sides: u32) -> Scene {
    let t = 2.0;
    let mut scene = hollow_box(t, None);
    // Near the open front, so its end inside the hollow shows.
    let top = Vec3::new(0.0, -3.0, 12.0);
    let depth = rs_hollow::drain_depth_through_wall(t, past);
    let hole = rs_hollow::drain_hole(top, Vec3::new(0.0, 0.0, -1.0), diameter, depth, sides);
    scene.parts.insert(0, (Arc::new(hole), Look::Mark));
    // From the open front, level with the top, so the hole shows above it
    // and inside the hollow.
    scene.camera = look(Vec3::new(0.0, 0.0, 9.0), 40.0, 20.0, 8.0);
    scene
}

/// The hollow block's two closed shells as the hollowing leaves them: the
/// outside, and the inside wound into the cavity (walls `t` thick), `up`
/// mm over the plate.
fn shells(t: f64, up: f64) -> (Mesh, Mesh) {
    let (w, d, h) = (9.0, 7.0, 12.0);
    let outer = slab([-w, -d, up], [w, d, up + h]);
    let mut inner = slab([-w + t, -d + t, up + t], [w - t, d - t, up + h - t]);
    for tri in &mut inner.triangles {
        tri.swap(1, 2);
    }
    (outer, inner)
}

/// The hollow block raised 4 mm, cut open at the front, with the drain
/// holes the app's planner (`rs_hollow::plan_drain_holes`) puts in it,
/// `per_pocket` at most, marked.
pub(super) fn planned_holes(per_pocket: u32) -> Scene {
    let (t, up) = (2.0, 4.0);
    let (outer, inner) = shells(t, up);
    let d = rs_hollow::AUTO_HOLE_DIAMETER_MM;
    let plan = rs_hollow::plan_drain_holes(
        &outer,
        &inner,
        &rs_hollow::AutoHoles {
            per_pocket,
            spacing_mm: rs_hollow::AUTO_HOLE_SPACING_MM,
            diameter_mm: d,
            sides: 32,
            past_wall_mm: 2.0,
            plate_z: 0.0,
        },
    );
    let mut holes = Mesh::default();
    for p in &plan.holes {
        holes.append(&rs_hollow::drain_hole(p.entry, p.inward, d, p.depth_mm, 32));
    }
    let mut scene = hollow_box(t, None);
    for (m, _) in &mut scene.parts {
        let mut raised = (**m).clone();
        raised.transform(&Mat4::translation(Vec3::new(0.0, 0.0, up)));
        *m = Arc::new(raised);
    }
    scene.parts.insert(0, (Arc::new(holes), Look::Mark));
    scene.camera = look(Vec3::new(0.0, 0.0, up + 4.0), 42.0, 20.0, 22.0);
    scene
}

/// A plug the app makes for a drain hole (`rs_hollow::hole_plug`), `gap`
/// mm narrower than the hole on each side, set in the hole in the hollow
/// block's top; seen close up from above.
pub(super) fn plugged(gap: f64) -> Scene {
    let t = 2.0;
    let (mut solid, inner) = shells(t, 0.0);
    solid.append(&inner);
    // The hole in the middle of the top, as `hollow_box` cuts it.
    let at = Vec3::new(0.0, 0.0, 12.0);
    let hole = rs_hollow::drain_hole(at, Vec3::new(0.0, 0.0, -1.0), 4.0, t + 2.0, 32);
    let bvh = rs_mesh::Bvh::build(&solid);
    let mut plug = rs_hollow::hole_plug(&bvh, &hole, gap).unwrap_or_default();
    let top = plug.bounds().max.z;
    plug.transform(&Mat4::translation(Vec3::new(at.x, at.y, at.z - top)));
    // The lid with its hole: the dark inside shows in the gap round the
    // plug.
    let mut scene = hollow_box(t, Some(4.0));
    scene.parts.insert(0, (Arc::new(plug), Look::Mark));
    scene.camera = look(at, 14.0, 20.0, 62.0);
    scene
}

// ===== Placing models ============================================================

/// The ball standing `lift` mm above the plate on automatic supports, the
/// height marked.
pub(super) fn lifted(lift: f64) -> Scene {
    // The sphere is made resting on the plate: up by the lift alone.
    let mut model = rs_mesh::shapes::sphere(super::BALL_R, 96);
    model.transform(&Mat4::translation(Vec3::new(0.0, 0.0, lift)));
    let o = AutoSupportOptions::for_preset(SupportPreset::Medium);
    let (supports, _) = auto_supports(&model, &o, &BuildOptions::default());
    let mut mark = rs_mesh::shapes::frustum(0.3, 0.3, lift, 16, 0.0);
    mark.transform(&Mat4::translation(Vec3::new(
        -super::BALL_R - 2.5,
        0.0,
        0.0,
    )));
    Scene {
        parts: vec![
            (Arc::new(supports), Look::Support),
            (Arc::new(model), Look::Model),
            (Arc::new(mark), Look::Mark),
        ],
        camera: look(Vec3::new(0.0, 0.0, 9.0), 48.0, 165.0, 8.0),
        overhangs: None,
    }
}
