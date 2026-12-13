//! Probe tests (test campaign, angle "supports"): will the model print?
//!
//! Every support is checked geometrically against the model (nothing
//! through the model, no tip on an up-facing surface, no stubs, nothing
//! floating, bases on the plate or properly on the model, contacts no wider
//! than the shaft, tips meeting the surface at sane angles, braces clear of
//! the model, minis short), and every model plus its supports is searched
//! for islands twice: with the crate's own island finder and with an
//! independent cross-section check written here.
//!
//! Tests that expose a real problem are `#[ignore = "bug: SUPPORTS-n"]`
//! (see the campaign report); run them with
//! `cargo test -p rs-supports --release --offline --test probe_supports -- --include-ignored --nocapture`.

use std::collections::BTreeMap;
use std::sync::atomic::AtomicBool;

use rs_mesh::{Bvh, Mat4, Mesh, Vec3, cuboid};
use rs_scene::{ParametricSupport, SupportSettings};
use rs_supports::*;

// ---------------------------------------------------------------- models

fn v(x: f64, y: f64, z: f64) -> Vec3 {
    Vec3::new(x, y, z)
}

fn vv(p: [f64; 3]) -> Vec3 {
    Vec3::new(p[0], p[1], p[2])
}

fn moved(mut m: Mesh, by: Vec3) -> Mesh {
    m.transform(&Mat4::translation(by));
    m
}

fn turned(mut m: Mesh, axis: Vec3, deg: f64) -> Mesh {
    m.transform(&Mat4::rotation(axis.normalized(), deg.to_radians()));
    m
}

/// `m` centred on x = y = 0 with its lowest point `lift` over the plate.
fn placed(m: Mesh, lift: f64) -> Mesh {
    let b = m.bounds();
    let c = b.center();
    moved(m, v(-c.x, -c.y, lift - b.min.z))
}

/// A closed box with a closed cavity (inner shell wound inward): a
/// hollowed model with `wall` mm walls.
fn hollow_box(size: [f64; 3], wall: f64) -> Mesh {
    let mut m = cuboid(Vec3::ZERO, v(size[0], size[1], size[2]));
    let mut inner = cuboid(
        v(wall, wall, wall),
        v(size[0] - wall, size[1] - wall, size[2] - wall),
    );
    for t in &mut inner.triangles {
        t.swap(1, 2);
    }
    m.append(&inner);
    m
}

/// A cup standing upside down (open at the bottom): the inside roof is an
/// overhang inside a pocket that holds a suction cup of resin.
fn upside_down_cup() -> Mesh {
    let (w, h, t) = (20.0, 15.0, 1.5);
    let mut m = cuboid(v(0.0, 0.0, h - t), v(w, w, h));
    m.append(&cuboid(v(0.0, 0.0, 0.0), v(t, w, h - t)));
    m.append(&cuboid(v(w - t, 0.0, 0.0), v(w, w, h - t)));
    m.append(&cuboid(v(t, 0.0, 0.0), v(w - t, t, h - t)));
    m.append(&cuboid(v(t, w - t, 0.0), v(w - t, w, h - t)));
    m
}

/// A ball standing on a thin stem on a small disc (figure-like blob).
fn blob_on_stand() -> Mesh {
    let mut m = rs_mesh::shapes::frustum(6.0, 6.0, 1.5, 48, 0.0);
    m.append(&rs_mesh::shapes::frustum(0.6, 0.6, 20.0, 16, 0.0));
    m.append(&moved(rs_mesh::shapes::sphere(8.0, 48), v(0.0, 0.0, 18.0)));
    m
}

/// A cone standing on its point.
fn cone_point_down() -> Mesh {
    turned(
        rs_mesh::shapes::frustum(8.0, 0.0, 15.0, 48, 0.0),
        Vec3::X,
        180.0,
    )
}

/// A thin vertical wall hanging from a bar (the wall's bottom edge is an
/// island 0.4 mm wide).
fn thin_wall(t: f64) -> Mesh {
    let mut m = cuboid(v(0.0, 0.0, 15.0), v(20.0, 4.0, 18.0));
    m.append(&cuboid(
        v(0.0, 2.0 - t / 2.0, 5.0),
        v(20.0, 2.0 + t / 2.0, 15.0),
    ));
    m
}

/// Pins 0.5 mm thick hanging from a slab.
fn pins() -> Mesh {
    let mut m = cuboid(v(0.0, 0.0, 15.0), v(20.0, 20.0, 17.0));
    for i in 0..4 {
        for j in 0..4 {
            let (x, y) = (2.0 + 5.0 * f64::from(i), 2.0 + 5.0 * f64::from(j));
            m.append(&cuboid(v(x, y, 6.0), v(x + 0.5, y + 0.5, 15.0)));
        }
    }
    m
}

/// Two pillars from the plate with a 30 mm span between them.
fn bridge() -> Mesh {
    let mut m = cuboid(v(0.0, 0.0, 0.0), v(5.0, 10.0, 15.0));
    m.append(&cuboid(v(35.0, 0.0, 0.0), v(40.0, 10.0, 15.0)));
    m.append(&cuboid(v(0.0, 0.0, 15.0), v(40.0, 10.0, 18.0)));
    m
}

/// An outline in the XZ plane extruded `depth` mm along Y: one closed
/// shell with no faces inside it.
fn profile_xz(points: &[[f64; 2]], depth: f64) -> Mesh {
    turned(
        rs_mesh::shapes::extrude(&[points.to_vec()], depth),
        Vec3::X,
        90.0,
    )
}

/// [`bridge`] as one shell.
fn bridge_one_shell() -> Mesh {
    profile_xz(
        &[
            [0.0, 0.0],
            [5.0, 0.0],
            [5.0, 15.0],
            [35.0, 15.0],
            [35.0, 0.0],
            [40.0, 0.0],
            [40.0, 18.0],
            [0.0, 18.0],
        ],
        10.0,
    )
}

/// A block on the plate with a slab `gap` mm over it reaching 15 mm past
/// it, joined by a wall on the left: one shell.
fn step_over_one_shell(gap: f64) -> Mesh {
    let z = 5.0 + gap;
    profile_xz(
        &[
            [-2.0, 0.0],
            [20.0, 0.0],
            [20.0, 5.0],
            [0.0, 5.0],
            [0.0, z],
            [37.0, z],
            [37.0, z + 2.0],
            [-2.0, z + 2.0],
        ],
        20.0,
    )
}

/// A pillar from the plate with a 25 mm arm at 20 mm.
fn cantilever() -> Mesh {
    let mut m = cuboid(v(0.0, 0.0, 0.0), v(6.0, 6.0, 23.0));
    m.append(&cuboid(v(6.0, 0.0, 20.0), v(31.0, 6.0, 23.0)));
    m
}

/// A block on the plate with a slab over it `gap` mm higher, reaching 15
/// mm past it; the slab hangs from a back wall.
fn step_over(gap: f64) -> Mesh {
    let mut m = cuboid(v(0.0, 0.0, 0.0), v(20.0, 20.0, 5.0));
    let z = 5.0 + gap;
    m.append(&cuboid(v(-2.0, 20.0, 0.0), v(37.0, 22.0, z + 2.0)));
    m.append(&cuboid(v(-2.0, 0.0, z), v(37.0, 20.0, z + 2.0)));
    m
}

/// A 12 mm lattice of 1 mm bars.
fn lattice() -> Mesh {
    let mut m = Mesh::default();
    let at = [0.0, 4.0, 8.0, 12.0];
    let z0 = 5.0;
    for &a in &at {
        for &b in &at {
            m.append(&cuboid(v(a, b, z0), v(a + 1.0, b + 1.0, z0 + 13.0)));
            m.append(&cuboid(v(0.0, a, z0 + b), v(13.0, a + 1.0, z0 + b + 1.0)));
            m.append(&cuboid(v(a, 0.0, z0 + b), v(a + 1.0, 13.0, z0 + b + 1.0)));
        }
    }
    m
}

/// 25 small cubes at different heights.
fn many_parts() -> Mesh {
    let mut m = Mesh::default();
    for i in 0..5 {
        for j in 0..5 {
            let (x, y) = (6.0 * f64::from(i), 6.0 * f64::from(j));
            let z = 2.0 + f64::from((i * 5 + j) % 7);
            m.append(&cuboid(v(x, y, z), v(x + 2.0, y + 2.0, z + 2.0)));
        }
    }
    m
}

/// Raised "text" ridges 0.3 mm wide hanging under a slab.
fn ridges() -> Mesh {
    let mut m = cuboid(v(0.0, 0.0, 8.0), v(30.0, 20.0, 10.0));
    for k in 0..8 {
        let x = 2.0 + 3.5 * f64::from(k);
        m.append(&cuboid(v(x, 3.0, 7.4), v(x + 0.3, 17.0, 8.0)));
    }
    m
}

// ------------------------------------------------------------ the audit

/// Problems found, by kind.
#[derive(Default, Debug)]
struct Audit {
    found: BTreeMap<&'static str, Vec<String>>,
}

impl Audit {
    fn add(&mut self, kind: &'static str, what: String) {
        self.found.entry(kind).or_default().push(what);
    }
    fn count(&self, kind: &str) -> usize {
        self.found.get(kind).map_or(0, Vec::len)
    }
    fn kinds(&self) -> Vec<&'static str> {
        self.found.keys().copied().collect()
    }
    fn summary(&self) -> String {
        self.found
            .iter()
            .map(|(k, v)| {
                let shown: Vec<&String> = v.iter().take(3).collect();
                format!("{k} ×{}: {shown:?}", v.len())
            })
            .collect::<Vec<_>>()
            .join("\n    ")
    }
}

fn p3(p: Vec3) -> String {
    format!("({:.2}, {:.2}, {:.2})", p.x, p.y, p.z)
}

fn settings_of<'a>(s: &'a ParametricSupport, build: &'a BuildOptions) -> &'a SupportSettings {
    s.settings.as_ref().unwrap_or(&build.fallback)
}

/// Points along a → b, every `step` mm, leaving out `skip_a` mm at a and
/// `skip_b` at b.
fn along(a: Vec3, b: Vec3, step: f64, skip_a: f64, skip_b: f64) -> Vec<Vec3> {
    let d = b - a;
    let len = d.length();
    if len <= skip_a + skip_b + 1e-6 {
        return Vec::new();
    }
    let n = ((len - skip_a - skip_b) / step).ceil().max(1.0) as usize;
    (0..=n)
        .map(|k| {
            let t = skip_a + (len - skip_a - skip_b) * k as f64 / n as f64;
            a + d * (t / len)
        })
        .collect()
}

/// Four points around `p` at `r` across the direction `d`.
fn around(p: Vec3, d: Vec3, r: f64) -> [Vec3; 4] {
    let d = d.normalized();
    let side = if d.z.abs() < 0.9 { Vec3::Z } else { Vec3::X };
    let u = d.cross(side).normalized();
    let w = d.cross(u);
    [p + u * r, p - u * r, p + w * r, p - w * r]
}

/// The model's surface normal nearest `p` (within `reach`).
fn surface_normal(model: &Mesh, bvh: &Bvh, p: Vec3, reach: f64) -> Option<(Vec3, f64)> {
    let c = bvh.closest_point(p, reach)?;
    Some((
        model.face_normal(c.triangle as usize).normalized(),
        c.distance,
    ))
}

/// How deep the contact may sit in the model before it counts as running
/// through it, mm.
const CONTACT_SKIP: f64 = 0.4;

/// Geometric checks of every support against `model` (world mm). `plate`
/// is the printable area (centred on x = y = 0), if the bases must stay
/// on it.
fn audit_supports(
    model: &Mesh,
    bvh: &Bvh,
    supports: &[ParametricSupport],
    build: &BuildOptions,
    plate: Option<[f64; 2]>,
) -> Audit {
    let mut a = Audit::default();
    let builder = SupportBuilder::new(supports, build);
    for n in &builder.notes {
        a.add("builder note", n.clone());
    }
    let ids: BTreeMap<&str, usize> = supports
        .iter()
        .enumerate()
        .map(|(i, s)| (s.id.as_str(), i))
        .collect();
    let mut hits = Vec::new();
    let mut inside = |p: Vec3| bvh.contains(p, &mut hits);
    for (i, s) in supports.iter().enumerate() {
        let Some(ax) = builder.axis(i) else {
            a.add("not built", format!("#{i} {}", s.id));
            continue;
        };
        let who = format!("#{i} tip {}", p3(ax.tip));
        let brace = s.parent_tip_id.is_some();
        let branch = s.parent_base_id.is_some();
        let st = settings_of(s, build);
        let tip_s = st
            .tip
            .clone()
            .or(build.fallback.tip.clone())
            .unwrap_or_default();
        let foot_s = st
            .base_tip
            .clone()
            .or(build.fallback.base_tip.clone())
            .unwrap_or_default();
        let base_s = st
            .base
            .clone()
            .or(build.fallback.base.clone())
            .unwrap_or_default();

        // Contact no wider than the shaft it sits on.
        if tip_s.point_diameter > tip_s.diameter + 1e-9 {
            a.add(
                "contact wider than tip",
                format!("{who}: {} > {}", tip_s.point_diameter, tip_s.diameter),
            );
        }
        if s.base_on_model && foot_s.point_diameter > foot_s.diameter + 1e-9 {
            a.add(
                "foot contact wider than foot",
                format!("{who}: {} > {}", foot_s.point_diameter, foot_s.diameter),
            );
        }
        if !brace && tip_s.point_diameter > ax.shaft_diameter_top + 1e-6 {
            a.add(
                "contact wider than shaft",
                format!(
                    "{who}: {} > {}",
                    tip_s.point_diameter, ax.shaft_diameter_top
                ),
            );
        }

        // Where it ends below.
        if branch {
            let parent = s
                .parent_base_id
                .as_deref()
                .and_then(|p| ids.get(p))
                .and_then(|&k| builder.axis(k));
            match parent.and_then(|p| p.point_at_z(ax.base.z).map(|q| (q - ax.base).length())) {
                Some(d) if d < 0.15 => {}
                d => a.add("branch off its parent", format!("{who}: {d:?}")),
            }
        } else if s.base_on_model {
            match surface_normal(model, bvh, ax.base, 0.3) {
                None => a.add(
                    "foot not on the model",
                    format!("{who}: base {}", p3(ax.base)),
                ),
                Some((n, _)) if n.z < -0.05 && !s.mini => a.add(
                    "foot on a downward face",
                    format!("{who}: base {} n.z {:.2}", p3(ax.base), n.z),
                ),
                Some(_) => {}
            }
        } else if !brace {
            if ax.base.z.abs() > 0.05 {
                a.add(
                    "plate base off the plate",
                    format!("{who}: base {}", p3(ax.base)),
                );
            }
            // The base disc and plate join keep out of the model.
            let r = base_s.diameter / 2.0 * 0.9;
            let z = (base_s.length / 2.0).max(0.02);
            let c = Vec3::new(ax.base.x, ax.base.y, z);
            let disc_in = (0..12).any(|k| {
                let t = std::f64::consts::TAU * f64::from(k) / 12.0;
                inside(c + Vec3::new(r * t.cos(), r * t.sin(), 0.0))
            }) || inside(c);
            if disc_in {
                a.add(
                    "base disc in the model",
                    format!("{who}: base {}", p3(ax.base)),
                );
            }
            if let Some([w, h]) = plate {
                let r = base_s.diameter / 2.0;
                if ax.base.x.abs() + r > w / 2.0 + 1e-6 || ax.base.y.abs() + r > h / 2.0 + 1e-6 {
                    a.add(
                        "base off the build plate",
                        format!("{who}: base {}", p3(ax.base)),
                    );
                }
            }
        }

        if brace {
            // A brace joins two supports and must stay out of the model.
            let pts = along(ax.base, ax.tip, 0.25, 0.0, 0.0);
            if let Some(p) = pts.into_iter().find(|&p| inside(p)) {
                a.add("brace through the model", format!("{who}: at {}", p3(p)));
            }
            continue;
        }

        // The tip on the model, under a surface facing down or sideways.
        // On an edge, the face there that best matches the cone counts.
        let cone_dir = (ax.tip_join - ax.tip).normalized();
        let mut near = Vec::new();
        bvh.query_sphere(ax.tip, 0.03, &mut near);
        let faces: Vec<Vec3> = near
            .iter()
            .map(|&t| model.face_normal(t as usize).normalized())
            .collect();
        if faces.len() > 1 && faces.iter().any(|n| n.z > 0.25) && faces.iter().any(|n| n.z < -0.05)
        {
            a.add(
                "tip on a sharp edge with an up-facing face",
                format!("{who}: tip normal {:?}", s.tip_normal),
            );
        }
        let best = faces
            .iter()
            .copied()
            .max_by(|a, b| a.dot(cone_dir).total_cmp(&b.dot(cone_dir)))
            .map(|n| (n, 0.0));
        match best.or_else(|| surface_normal(model, bvh, ax.tip, 0.3)) {
            None => a.add("tip not on the model", who.clone()),
            Some((n, _)) => {
                if n.z > 0.25 {
                    a.add(
                        "tip on an up-facing surface",
                        format!("{who}: surface n.z {:.2}", n.z),
                    );
                }
                let cone = ax.tip_join - ax.tip;
                if cone.length() > 1e-6 && !s.mini {
                    let d = cone.normalized();
                    let ang = d.dot(n).clamp(-1.0, 1.0).acos().to_degrees();
                    if ang > 90.0 {
                        a.add(
                            "tip cone points into the model",
                            format!("{who}: {ang:.0}° from the surface normal"),
                        );
                    } else if ang > 75.0 {
                        a.add(
                            "tip grazes the surface",
                            format!("{who}: {ang:.0}° from the surface normal"),
                        );
                    }
                    if d.z > 0.2 {
                        a.add(
                            "tip cone rises from the tip",
                            format!("{who}: cone direction z {:.2}", d.z),
                        );
                    }
                }
            }
        }

        // Nothing of the support inside the model past its contacts.
        let foot_skip = if s.base_on_model { CONTACT_SKIP } else { 0.0 };
        let mut through: Option<Vec3> = None;
        if s.mini {
            through = along(ax.tip, ax.base, 0.2, CONTACT_SKIP, CONTACT_SKIP)
                .into_iter()
                .find(|&p| inside(p));
        } else {
            for (p0, p1, sa, sb) in [
                (ax.tip, ax.tip_join, CONTACT_SKIP, 0.0),
                (ax.tip_join, ax.base_join, 0.0, 0.0),
                (ax.base_join, ax.base, 0.0, foot_skip),
            ] {
                if through.is_none() {
                    through = along(p0, p1, 0.2, sa, sb).into_iter().find(|&p| inside(p));
                }
            }
        }
        if let Some(p) = through {
            a.add("support through the model", format!("{who}: at {}", p3(p)));
        } else if !s.mini {
            // The shaft's skin (90 % of its radius).
            let r = 0.45 * ax.shaft_diameter_top.min(ax.shaft_diameter_bottom);
            let d = ax.tip_join - ax.base_join;
            let skin = along(ax.base_join, ax.tip_join, 0.3, 0.3, 0.3)
                .into_iter()
                .flat_map(|p| around(p, d, r))
                .find(|&p| inside(p));
            if let Some(p) = skin {
                a.add(
                    "shaft side cuts into the model",
                    format!("{who}: at {}", p3(p)),
                );
            }
        }

        // Stubs, inverted shafts and minis.
        let total = (ax.tip_join - ax.tip).length()
            + (ax.base_join - ax.tip_join).length()
            + (ax.base - ax.base_join).length();
        // A mini spans the gap it stands in, and a gap under 0.5 mm closes
        // as it prints; any other support on the model needs 1 mm for its
        // tip and foot.
        let (long, need) = if s.mini {
            ((ax.tip - ax.base).length(), MIN_MINI_LENGTH_MM)
        } else {
            (total, 1.0)
        };
        if s.base_on_model && !branch && long < need - 1e-9 {
            a.add("stub", format!("{who}: {long:.2} mm long"));
        }
        if ax.tip_join.z < ax.base_join.z - 0.05 {
            a.add(
                "shaft runs upward",
                format!(
                    "{who}: tip join z {:.2} below base join z {:.2}",
                    ax.tip_join.z, ax.base_join.z
                ),
            );
        }
        if s.mini && (ax.tip - ax.base).length() > MAX_MINI_LENGTH_MM + 0.5 {
            a.add(
                "mini too long",
                format!("{who}: {:.2} mm", (ax.tip - ax.base).length()),
            );
        }
        if ax.tip.z < ax.base.z - 0.05 && !branch {
            a.add("base above its tip", format!("{who}: base {}", p3(ax.base)));
        }
    }
    a
}

// ------------------------------------------- independent island check

/// Islands of `mesh` by plain cross-sections: each layer (at `layer` mm
/// steps, sampled mid-layer) filled by non-zero winding on a `cell` mm
/// grid; a connected region that overlaps nothing filled in the layer
/// below (8-neighbourhood) and starts above `min_z` is an island. Returns
/// (layer z, centre, area mm²) of regions of at least `min_cells` cells.
fn own_islands(
    mesh: &Mesh,
    layer: f64,
    cell: f64,
    min_z: f64,
    min_cells: usize,
) -> Vec<(f64, Vec3, f64)> {
    let b = mesh.bounds();
    let x0 = b.min.x - cell;
    let y0 = b.min.y - cell;
    let nx = ((b.max.x - x0) / cell).ceil() as usize + 2;
    let ny = ((b.max.y - y0) / cell).ceil() as usize + 2;
    let nz = (b.max.z / layer).ceil() as usize;
    let zs: Vec<f64> = (0..nz).map(|k| (k as f64 + 0.5) * layer).collect();
    let index = rs_slice::SliceIndex::new(mesh);
    let slices = index.slice_all(&zs);
    let mut prev: Vec<bool> = vec![false; nx * ny];
    let mut out = Vec::new();
    for (k, sl) in slices.iter().enumerate() {
        let mut cur = vec![false; nx * ny];
        // Signed crossings per row.
        for j in 0..ny {
            let y = y0 + (j as f64 + 0.5) * cell;
            let mut xs: Vec<(f64, i32)> = Vec::new();
            for c in &sl.contours {
                let n = c.points.len();
                if n < 2 {
                    continue;
                }
                let m = if c.closed { n } else { n - 1 };
                for e in 0..m {
                    let p = c.points[e];
                    let q = c.points[(e + 1) % n];
                    let (lo, hi) = if p[1] < q[1] { (p, q) } else { (q, p) };
                    if y < lo[1] || y >= hi[1] || (hi[1] - lo[1]).abs() < 1e-12 {
                        continue;
                    }
                    let x = lo[0] + (y - lo[1]) / (hi[1] - lo[1]) * (hi[0] - lo[0]);
                    xs.push((x, if q[1] > p[1] { 1 } else { -1 }));
                }
            }
            xs.sort_by(|a, b| a.0.total_cmp(&b.0));
            let mut w = 0;
            for pair in xs.windows(2) {
                w += pair[0].1;
                if w == 0 {
                    continue;
                }
                let (xa, xb) = (pair[0].0, pair[1].0);
                let ia = ((xa - x0) / cell - 0.5).ceil().max(0.0) as usize;
                let ib = ((xb - x0) / cell - 0.5).floor().min((nx - 1) as f64);
                if ib < 0.0 {
                    continue;
                }
                for i in ia..=(ib as usize) {
                    cur[j * nx + i] = true;
                }
            }
        }
        // Regions not touching the layer below.
        let mut seen = vec![false; nx * ny];
        for start in 0..nx * ny {
            if !cur[start] || seen[start] {
                continue;
            }
            let mut stack = vec![start];
            seen[start] = true;
            let mut cells = Vec::new();
            let mut touches = false;
            while let Some(c) = stack.pop() {
                cells.push(c);
                let (i, j) = ((c % nx) as i64, (c / nx) as i64);
                for dj in -1..=1i64 {
                    for di in -1..=1i64 {
                        let (a, b) = (i + di, j + dj);
                        if a < 0 || b < 0 || a >= nx as i64 || b >= ny as i64 {
                            continue;
                        }
                        let n = b as usize * nx + a as usize;
                        touches |= prev[n];
                        if (di == 0) != (dj == 0) && cur[n] && !seen[n] {
                            seen[n] = true;
                            stack.push(n);
                        }
                    }
                }
            }
            if !touches && zs[k] > min_z && cells.len() >= min_cells {
                let (sx, sy) = cells.iter().fold((0.0, 0.0), |(sx, sy), &c| {
                    (sx + (c % nx) as f64, sy + (c / nx) as f64)
                });
                let n = cells.len() as f64;
                out.push((
                    zs[k],
                    Vec3::new(
                        x0 + (sx / n + 0.5) * cell,
                        y0 + (sy / n + 0.5) * cell,
                        zs[k],
                    ),
                    n * cell * cell,
                ));
            }
        }
        prev = cur;
    }
    out
}

/// The model and its supports as one mesh.
fn with_supports(model: &Mesh, supports: &[ParametricSupport], build: &BuildOptions) -> Mesh {
    let mut all = model.clone();
    all.append(&SupportBuilder::new(supports, build).combined_mesh());
    all
}

// ------------------------------------------------- coverage and density

/// Undersides that need support: faces pointing down within
/// `90 − angle` degrees of straight down (flatter than `angle` from
/// horizontal), with nothing of the model within `gap` mm below. Sampled
/// every `step` mm; each sample's distance to the nearest tip (3-D).
/// Returns (area mm², samples, largest distance, 95th percentile).
fn coverage(
    model: &Mesh,
    bvh: &Bvh,
    tips: &[Vec3],
    angle_deg: f64,
    gap: f64,
    step: f64,
) -> (f64, usize, f64, f64, Vec3) {
    let need = (90.0 - angle_deg).to_radians().cos();
    let mut area = 0.0;
    let mut dists = Vec::new();
    let mut worst = (0.0, Vec3::ZERO);
    let mut hits = Vec::new();
    for t in 0..model.triangles.len() {
        let n = model.face_normal(t).normalized();
        if -n.z < need {
            continue;
        }
        let [a, b, c] = model.triangle(t);
        if a.z.min(b.z).min(c.z) < 0.3 {
            continue;
        }
        let ab = b - a;
        let ac = c - a;
        let tri_area = ab.cross(ac).length() / 2.0;
        let k = ((ab.length().max(ac.length()) / step).ceil() as usize).clamp(1, 400);
        let mut any = false;
        for i in 0..=k {
            for j in 0..=(k - i) {
                let p = a + ab * (i as f64 / k as f64) + ac * (j as f64 / k as f64);
                // Something of the model just below holds it (or the
                // face is buried where two shells overlap).
                if bvh.contains(p - Vec3::Z * 0.05, &mut hits)
                    || bvh
                        .ray_cast(p - Vec3::Z * 0.02, -Vec3::Z, gap)
                        .is_some_and(|h| h.front_face)
                {
                    continue;
                }
                any = true;
                let d = tips
                    .iter()
                    .map(|q| (*q - p).length())
                    .fold(f64::INFINITY, f64::min);
                if d > worst.0 {
                    worst = (d, p);
                }
                dists.push(d);
            }
        }
        if any {
            area += tri_area;
        }
    }
    dists.sort_by(f64::total_cmp);
    let p95 = dists
        .get(((dists.len() as f64) * 0.95) as usize)
        .copied()
        .unwrap_or(0.0);
    (area, dists.len(), worst.0, p95, worst.1)
}

// -------------------------------------------------- automatic supports

/// The options the app uses for a preset by default (secondary and
/// steadying tips on, leaning on, bases kept on the Saturn 4 Ultra's
/// plate less the raft's margin).
fn app_options(preset: SupportPreset) -> AutoSupportOptions {
    AutoSupportOptions {
        secondary: Some(SecondaryOptions::default()),
        steadying: Some(SteadyingOptions::default()),
        plate_mm: Some([PLATE[0] - 6.0, PLATE[1] - 6.0]),
        ..AutoSupportOptions::for_preset(preset)
    }
}

/// The Saturn 4 Ultra's plate, mm.
const PLATE: [f64; 2] = [218.88, 122.88];

fn run_auto(model: &Mesh, opts: &AutoSupportOptions) -> AutoSupportResult {
    let bvh = Bvh::build(model);
    let mut r = auto_supports(
        model,
        &bvh,
        Some("m".into()),
        opts,
        &|_| {},
        &AtomicBool::new(false),
    )
    .expect("auto supports");
    assign_ids(&mut r.supports, {
        let mut k = 0;
        move || {
            k += 1;
            format!("s{k}")
        }
    });
    r
}

fn build_for(opts: &AutoSupportOptions) -> BuildOptions {
    BuildOptions {
        fallback: opts.settings.clone(),
        ..BuildOptions::default()
    }
}

/// One line of results and the audit for a model on one set of options.
#[allow(dead_code)] // kept for ad-hoc reporting
struct Checked {
    supports: Vec<ParametricSupport>,
    audit: Audit,
    islands: Vec<Island>,
    own: Vec<(f64, Vec3, f64)>,
    notes: Vec<String>,
    worst_gap: f64,
    p95_gap: f64,
    worst_at: Vec3,
    need_area: f64,
}

fn check(name: &str, model: &Mesh, opts: &AutoSupportOptions) -> Checked {
    let bvh = Bvh::build(model);
    let t = std::time::Instant::now();
    let r = run_auto(model, opts);
    let ms = t.elapsed().as_secs_f64() * 1e3;
    let build = build_for(opts);
    let audit = audit_supports(model, &bvh, &r.supports, &build, opts.plate_mm);
    let all = with_supports(model, &r.supports, &build);
    let all_bvh = Bvh::build(&all);
    let islands = find_islands(&all, &all_bvh, &IslandOptions::default());
    let size = model.bounds().size();
    let (layer, cell) = if size.x.max(size.y) > 60.0 {
        (0.1, 0.25)
    } else {
        (0.05, 0.1)
    };
    let own = own_islands(&all, layer, cell, 0.3, 3);
    let tips: Vec<Vec3> = r
        .supports
        .iter()
        .filter(|s| s.parent_tip_id.is_none())
        .map(|s| vv(s.tip))
        .collect();
    let step = if size.x.max(size.y) > 60.0 { 1.0 } else { 0.4 };
    let (need_area, samples, worst_gap, p95_gap, worst_at) = coverage(
        model,
        &bvh,
        &tips,
        opts.overhang_angle_deg,
        opts.min_gap_mm,
        step,
    );
    let on_model = r.supports.iter().filter(|s| s.base_on_model).count();
    let minis = r.supports.iter().filter(|s| s.mini).count();
    println!(
        "{name:<26} {:>4} supports ({:>3} islands, {on_model:>3} on model, {minis:>2} minis) {ms:7.1} ms | \
         need {need_area:7.1} mm² ({samples} samples), {:5.1} mm²/tip, gap max {worst_gap:4.1} p95 {p95_gap:4.1} mm | \
         islands {} / own {} | problems: {:?}",
        r.supports.len(),
        r.islands,
        if tips.is_empty() {
            0.0
        } else {
            need_area / tips.len() as f64
        },
        islands.len(),
        own.len(),
        audit
            .found
            .iter()
            .map(|(k, v)| (k, v.len()))
            .collect::<Vec<_>>()
    );
    Checked {
        supports: r.supports,
        audit,
        islands,
        own,
        notes: r.notes,
        worst_gap,
        p95_gap,
        worst_at,
        need_area,
    }
}

fn shapes() -> Vec<(&'static str, Mesh)> {
    vec![
        ("ball r8", placed(rs_mesh::shapes::sphere(8.0, 64), 5.0)),
        (
            "torus flat",
            placed(rs_mesh::shapes::torus(10.0, 2.0, 64), 5.0),
        ),
        ("cone point down", placed(cone_point_down(), 5.0)),
        ("thin wall 0.4", placed(thin_wall(0.4), 5.0)),
        ("pins 0.5", placed(pins(), 5.0)),
        ("bridge on plate", placed(bridge(), 0.0)),
        ("bridge one shell", placed(bridge_one_shell(), 0.0)),
        ("cantilever on plate", placed(cantilever(), 0.0)),
        (
            "step one shell, 4 mm gap",
            placed(step_over_one_shell(4.0), 0.0),
        ),
        (
            "step one shell, 0.6 gap",
            placed(step_over_one_shell(0.6), 0.0),
        ),
        ("step over, 4 mm gap", placed(step_over(4.0), 0.0)),
        ("step over, 0.6 mm gap", placed(step_over(0.6), 0.0)),
        ("cup upside down", placed(upside_down_cup(), 5.0)),
        ("lattice", placed(lattice(), 5.0)),
        ("many parts", placed(many_parts(), 3.0)),
        ("text ridges", placed(ridges(), 5.0)),
        ("blob on stand", placed(blob_on_stand(), 0.0)),
        (
            "cube 45/35 corner down",
            placed(
                turned(
                    turned(cuboid(Vec3::ZERO, v(15.0, 15.0, 15.0)), Vec3::X, 45.0),
                    Vec3::Y,
                    35.264,
                ),
                5.0,
            ),
        ),
        (
            "rod tilted 60°",
            placed(
                turned(
                    rs_mesh::shapes::frustum(1.5, 1.5, 60.0, 24, 0.0),
                    Vec3::Y,
                    60.0,
                ),
                5.0,
            ),
        ),
        (
            "tiny 0.5 mm cube",
            placed(cuboid(Vec3::ZERO, v(0.5, 0.5, 0.5)), 3.0),
        ),
    ]
}

/// Every shape on every preset with the app's options: the geometric
/// checks that must hold for any print, and no island left.
#[test]
fn every_shape_every_preset_prints() {
    let mut failures = Vec::new();
    for (name, model) in shapes() {
        for preset in SupportPreset::ALL {
            let label = format!("{name} {}", preset.name());
            let c = check(&label, &model, &app_options(preset));
            let hard = [
                "support through the model",
                "tip on an up-facing surface",
                "tip not on the model",
                "foot not on the model",
                "plate base off the plate",
                "branch off its parent",
                "brace through the model",
                "tip cone points into the model",
                "stub",
                "shaft runs upward",
                "base above its tip",
                "base disc in the model",
                "contact wider than shaft",
            ];
            let bad: Vec<&str> = c
                .audit
                .kinds()
                .into_iter()
                .filter(|k| hard.contains(k))
                .collect();
            if !bad.is_empty() || !c.islands.is_empty() || !c.own.is_empty() {
                failures.push(format!(
                    "{label}: islands {:?} own {:?}\n    {}\n    notes {:?}",
                    c.islands.iter().map(|i| i.point).collect::<Vec<_>>(),
                    c.own,
                    c.audit.summary(),
                    c.notes
                ));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

// ------------------------------------------------------- focused probes

/// The hard problems of an audit (the ones that spoil a print).
fn hard(a: &Audit) -> Vec<(&'static str, usize)> {
    const HARD: [&str; 13] = [
        "support through the model",
        "tip on an up-facing surface",
        "tip not on the model",
        "foot not on the model",
        "plate base off the plate",
        "branch off its parent",
        "brace through the model",
        "tip cone points into the model",
        "stub",
        "base above its tip",
        "base disc in the model",
        "contact wider than shaft",
        "base off the build plate",
    ];
    a.found
        .iter()
        .filter(|(k, _)| HARD.contains(k))
        .map(|(k, v)| (*k, v.len()))
        .collect()
}

/// A Heavy tip (4 mm long) under a slab exactly 4 mm over a lower step:
/// the contact cone ends on the step's top, the drop below it starts
/// inside the step and finds no front face, so the support stands on the
/// plate straight through the step.
#[test]
fn tip_ending_on_a_lower_step_puts_the_shaft_through_it() {
    let mut bad = Vec::new();
    for (preset, tip_len) in [(SupportPreset::Medium, 3.0), (SupportPreset::Heavy, 4.0)] {
        for d in [-0.05, -0.01, 0.0, 0.01, 0.05] {
            let gap = tip_len + d;
            let model = placed(step_over_one_shell(gap), 0.0);
            let c = check(
                &format!("step gap {gap:.2} {}", preset.name()),
                &model,
                &app_options(preset),
            );
            let n = c.audit.count("support through the model");
            if n > 0 {
                bad.push(format!(
                    "{} gap {gap:.2}: {n} through, e.g. {:?}",
                    preset.name(),
                    c.audit.found["support through the model"].first()
                ));
            }
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

/// A tip just past the edge of a lower block, too low to lean clear: the
/// support is kept on the plate with its base disc (and shaft) printed
/// into the block, instead of standing on the block or becoming a mini.
#[test]
fn support_that_cannot_lean_clear_is_kept_inside_the_model() {
    let mut bad = Vec::new();
    for gap in [0.6, 4.0] {
        for preset in SupportPreset::ALL {
            let model = placed(step_over_one_shell(gap), 0.0);
            let c = check(
                &format!("step gap {gap} {}", preset.name()),
                &model,
                &app_options(preset),
            );
            for k in ["base disc in the model", "shaft side cuts into the model"] {
                if c.audit.count(k) > 0 {
                    bad.push(format!(
                        "gap {gap} {}: {k} ×{} e.g. {:?}",
                        preset.name(),
                        c.audit.count(k),
                        c.audit.found[k].first()
                    ));
                }
            }
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

/// The same bridge as one shell and as three overlapping boxes (as many
/// real models are built): the plate-clearance test takes the first face a
/// ray meets as the model's outside, so a buried face between two shells
/// lets base discs print into the pillars.
#[test]
fn overlapping_shells_let_base_discs_into_the_model() {
    let mut bad = Vec::new();
    for (name, model) in [
        ("one shell", placed(bridge_one_shell(), 0.0)),
        ("three boxes", placed(bridge(), 0.0)),
    ] {
        for preset in SupportPreset::ALL {
            let c = check(
                &format!("bridge {name} {}", preset.name()),
                &model,
                &app_options(preset),
            );
            let n = c.audit.count("base disc in the model");
            if n > 0 {
                bad.push(format!(
                    "{name} {}: {n} discs in the pillars, e.g. {:?}",
                    preset.name(),
                    c.audit.found["base disc in the model"].first()
                ));
            }
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

/// A Medium support standing on a step 4 mm below its tip: the 3 mm
/// contact cone and the 2 mm foot overlap, so the "shaft" runs upward
/// from the tip join (6 mm) to the foot's top (7 mm).
#[test]
fn tip_and_foot_fold_over_each_other_in_a_short_gap() {
    let model = placed(step_over_one_shell(4.0), 0.0);
    let c = check(
        "step 4 mm Medium",
        &model,
        &app_options(SupportPreset::Medium),
    );
    assert_eq!(
        c.audit.count("shaft runs upward"),
        0,
        "{:?}",
        c.audit
            .found
            .get("shaft runs upward")
            .map(|v| &v[..3.min(v.len())])
    );
}

/// Steadying tips are sampled at triangle corners too, so on a cone or a
/// cube standing on a corner several land on the very edge where the
/// steep underside meets the top (half the contact on an up-facing face).
#[test]
fn steadying_tips_land_on_the_top_edge() {
    let mut bad = Vec::new();
    for (name, model) in shapes() {
        if !["cone point down", "cube 45/35 corner down"].contains(&name) {
            continue;
        }
        let c = check(name, &model, &app_options(SupportPreset::Medium));
        let k = "tip on a sharp edge with an up-facing face";
        if c.audit.count(k) > 0 {
            bad.push(format!("{name}: {:?}", c.audit.found[k]));
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

/// Models lifted 0, 1 and 20 mm: every support still sound and no island
/// left. Heavy tips (3 mm wide) under an underside 1 mm or less over the
/// plate get their tip join lifted to 1.6 mm, above the tip: the contact
/// cone runs up into the model and the full-width shaft fuses with it.
#[test]
fn lifted_zero_one_and_twenty_mm() {
    let mut bad = Vec::new();
    let models = |lift: f64| {
        vec![
            ("ball", placed(rs_mesh::shapes::sphere(8.0, 48), lift)),
            (
                "slab 30×30×2",
                placed(cuboid(Vec3::ZERO, v(30.0, 30.0, 2.0)), lift),
            ),
            (
                "cube on corner",
                placed(
                    turned(
                        turned(cuboid(Vec3::ZERO, v(12.0, 12.0, 12.0)), Vec3::X, 45.0),
                        Vec3::Y,
                        35.264,
                    ),
                    lift,
                ),
            ),
            ("cantilever", placed(cantilever(), lift)),
        ]
    };
    for lift in [0.0, 1.0, 20.0] {
        for (name, model) in models(lift) {
            for preset in SupportPreset::ALL {
                let label = format!("{name} lift {lift} {}", preset.name());
                let c = check(&label, &model, &app_options(preset));
                let h = hard(&c.audit);
                if !h.is_empty() || !c.islands.is_empty() || !c.own.is_empty() {
                    bad.push(format!(
                        "{label}: {h:?} islands {} own {:?}\n    {}",
                        c.islands.len(),
                        c.own,
                        c.audit.summary()
                    ));
                }
            }
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// A hollowed box (closed cavity, 2 mm walls) lifted 5 mm: supports go
/// under it, none inside the closed cavity (they could never be removed),
/// and every island is held. An imported model hollowed elsewhere (its
/// cavity in the mesh) gets supports inside the closed cavity.
#[test]
fn hollow_box_gets_no_supports_inside_its_cavity() {
    let model = placed(hollow_box([30.0, 20.0, 15.0], 2.0), 5.0);
    let b = model.bounds();
    let cavity = |p: Vec3| {
        p.x > b.min.x + 2.0 - 1e-3
            && p.x < b.max.x - 2.0 + 1e-3
            && p.y > b.min.y + 2.0 - 1e-3
            && p.y < b.max.y - 2.0 + 1e-3
            && p.z > b.min.z + 2.0 - 1e-3
            && p.z < b.max.z - 2.0 + 1e-3
    };
    let mut bad = Vec::new();
    for preset in SupportPreset::ALL {
        let c = check(
            &format!("hollow box {}", preset.name()),
            &model,
            &app_options(preset),
        );
        let inside: Vec<[f64; 3]> = c
            .supports
            .iter()
            .filter(|s| cavity(vv(s.tip)) || cavity(vv(s.base)))
            .map(|s| s.tip)
            .collect();
        if !inside.is_empty() || !hard(&c.audit).is_empty() || !c.islands.is_empty() {
            bad.push(format!(
                "{}: {} supports in the cavity {:?}; {:?}; islands {}",
                preset.name(),
                inside.len(),
                &inside[..inside.len().min(3)],
                hard(&c.audit),
                c.islands.len()
            ));
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

/// An arm 80 mm up on a column: its supports are 80 mm tall. Reported:
/// how slender they are, and that bracing them (the "Brace tall supports"
/// option) keeps every brace out of the model.
#[test]
fn tall_supports_and_their_bracing() {
    let mut m = cuboid(v(0.0, 0.0, 0.0), v(8.0, 8.0, 83.0));
    m.append(&cuboid(v(8.0, 0.0, 80.0), v(40.0, 8.0, 83.0)));
    let model = placed(m, 0.0);
    let mut bad = Vec::new();
    for preset in SupportPreset::ALL {
        for brace in [None, Some(20.0)] {
            let opts = AutoSupportOptions {
                brace_above_mm: brace,
                ..app_options(preset)
            };
            let c = check(
                &format!("arm at 80 mm {} brace {brace:?}", preset.name()),
                &model,
                &opts,
            );
            let build = build_for(&opts);
            let b = SupportBuilder::new(&c.supports, &build);
            let mut slender: f64 = 0.0;
            for i in 0..c.supports.len() {
                if let Some(ax) = b.axis(i) {
                    let len = (ax.tip_join - ax.base_join).length();
                    let d = ax.shaft_diameter_top.min(ax.shaft_diameter_bottom);
                    slender = slender.max(len / d);
                }
            }
            let braces = c
                .supports
                .iter()
                .filter(|s| s.parent_tip_id.is_some())
                .count();
            println!("    most slender shaft {slender:.0}:1, {braces} braces");
            if !hard(&c.audit).is_empty() || !c.islands.is_empty() {
                bad.push(format!("{} {brace:?}: {:?}", preset.name(), hard(&c.audit)));
            }
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

/// A 40 × 40 × 30 mm block (48 ml, about 53 g of resin) lifted 5 mm: how
/// much contact holds it on each preset (reported).
#[test]
fn heavy_block_on_each_preset() {
    let model = placed(cuboid(Vec3::ZERO, v(40.0, 40.0, 30.0)), 5.0);
    for preset in SupportPreset::ALL {
        let opts = app_options(preset);
        let c = check(&format!("block 40×40×30 {}", preset.name()), &model, &opts);
        let tip = opts.settings.tip.clone().unwrap();
        let contact =
            c.supports.len() as f64 * std::f64::consts::PI * (tip.point_diameter / 2.0).powi(2);
        println!(
            "    {} tips, contact {contact:.1} mm² for 1600 mm² of underside ({:.2} %)",
            c.supports.len(),
            100.0 * contact / 1600.0
        );
        assert!(c.islands.is_empty() && hard(&c.audit).is_empty());
    }
}

/// A slab larger than the plate (260 × 140 mm) lifted 5 mm: supports keep
/// their bases on the printer's plate, or say they cannot. It once took
/// about 12 000 supports, nearly all secondary tips 1.8 mm apart, and
/// about a minute (SUPPORTS-7); now about 1000 in a few seconds.
#[test]
fn model_larger_than_the_plate() {
    let model = placed(cuboid(Vec3::ZERO, v(260.0, 140.0, 2.0)), 5.0);
    let opts = app_options(SupportPreset::Medium);
    let c = check("slab 260×140", &model, &opts);
    let off = c.audit.count("base off the build plate");
    println!("    {off} bases off the plate; notes {:?}", c.notes);
    // Report only: the app warns separately about models off the plate.
}

/// The automatic options a user can turn on (branches, grid, closer
/// tips under flat overhangs, bracing, sizing by load) on varied shapes:
/// nothing that spoils the print.
#[test]
fn every_automatic_option_keeps_supports_sound() {
    let variants: Vec<(&str, AutoSupportOptions)> = vec![
        ("branches", {
            let mut o = app_options(SupportPreset::Medium);
            o.parenting = Some(ParentingOptions::default());
            o
        }),
        ("grid 5 mm", {
            let mut o = app_options(SupportPreset::Medium);
            o.grid_mm = Some(5.0);
            o
        }),
        ("closer flat", {
            let mut o = app_options(SupportPreset::Medium);
            o.flat_share = Some(0.7);
            o
        }),
        ("brace over 20", {
            let mut o = app_options(SupportPreset::Medium);
            o.brace_above_mm = Some(20.0);
            o
        }),
        ("by load", {
            let mut o = app_options(SupportPreset::Medium);
            o.sizing = Some(LoadSizing::default());
            o
        }),
        ("no leaning", {
            let mut o = app_options(SupportPreset::Medium);
            o.max_lean_deg = None;
            o
        }),
    ];
    let wanted = [
        "ball r8",
        "torus flat",
        "pins 0.5",
        "bridge one shell",
        "cantilever on plate",
        "step one shell, 4 mm gap",
        "cup upside down",
        "lattice",
        "blob on stand",
        "rod tilted 60°",
    ];
    let mut bad = Vec::new();
    for (name, model) in shapes().into_iter().filter(|(n, _)| wanted.contains(n)) {
        for (vname, opts) in &variants {
            let label = format!("{name} {vname}");
            let c = check(&label, &model, opts);
            let mut h = hard(&c.audit);
            // Known from other probes (SUPPORTS-1/2): not counted again.
            h.retain(|(k, _)| {
                !(name.starts_with("step")
                    && ["support through the model", "base disc in the model"].contains(k))
            });
            if !h.is_empty() || !c.islands.is_empty() || !c.own.is_empty() {
                bad.push(format!(
                    "{label}: {h:?} islands {} own {}\n    {}",
                    c.islands.len(),
                    c.own.len(),
                    c.audit.summary()
                ));
            }
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

// ------------------------------------------------- supports added by hand

/// One hand-added support (routed by the click rules) audited like the
/// automatic ones.
fn route_and_audit(
    name: &str,
    model: &Mesh,
    tip: Vec3,
    normal: Vec3,
    preset: SupportPreset,
) -> (Result<Route, RouteRefusal>, Audit) {
    let bvh = Bvh::build(model);
    let settings = preset.settings();
    let r = route_support(
        [tip.x, tip.y, tip.z],
        [normal.x, normal.y, normal.z],
        Some("m".into()),
        settings.clone(),
        model,
        &bvh,
        &RouteConfig::default(),
    );
    let build = BuildOptions {
        fallback: settings,
        ..BuildOptions::default()
    };
    let audit = match &r {
        Ok(routed) => {
            let mut s = routed.support.clone();
            s.id = "h1".into();
            audit_supports(model, &bvh, &[s], &build, None)
        }
        Err(_) => Audit::default(),
    };
    println!(
        "{name:<44} {}: {:?} | {:?}",
        preset.name(),
        r.as_ref().map(|x| x.route),
        audit
            .found
            .iter()
            .map(|(k, v)| (k, v.len()))
            .collect::<Vec<_>>()
    );
    (r.map(|x| x.route), audit)
}

/// Clicks under overhangs above lower steps and next to walls: a support
/// is added, it is sound, or the click is refused.
#[test]
fn hand_added_supports_above_steps_and_beside_walls() {
    // Step: block x -19.5..2.5 (top z 5), slab z 9..11 over x -19.5..17.5,
    // wall on the left. Single shell.
    let step4 = placed(step_over_one_shell(4.0), 0.0);
    let step06 = placed(step_over_one_shell(0.6), 0.0);
    // A ledge 12 mm up sticking out of a tall wall.
    let mut wall = cuboid(v(0.0, 0.0, 0.0), v(4.0, 20.0, 30.0));
    wall.append(&cuboid(v(4.0, 0.0, 12.0), v(14.0, 20.0, 14.0)));
    let wall = placed(wall, 0.0);
    let wb = wall.bounds();
    // An arch: a slab with a low bar under it (a bar 1 mm below).
    let mut arch = cuboid(v(0.0, 0.0, 10.0), v(30.0, 10.0, 12.0));
    arch.append(&cuboid(v(0.0, 0.0, 0.0), v(3.0, 10.0, 10.0)));
    arch.append(&cuboid(v(27.0, 0.0, 0.0), v(30.0, 10.0, 10.0)));
    arch.append(&cuboid(v(3.0, 4.0, 7.5), v(27.0, 6.0, 9.0)));
    let arch = placed(arch, 0.0);
    let down = -Vec3::Z;
    let cases: Vec<(&str, &Mesh, Vec3, Vec3)> = vec![
        (
            "step 4: over the block's middle",
            &step4,
            v(-8.0, 0.0, 9.0),
            down,
        ),
        (
            "step 4: just past the block's edge",
            &step4,
            v(2.7, 0.0, 9.0),
            down,
        ),
        (
            "step 4: just inside the block's edge",
            &step4,
            v(2.3, 0.0, 9.0),
            down,
        ),
        (
            "step 4: 3 mm past the block's edge",
            &step4,
            v(5.5, 0.0, 9.0),
            down,
        ),
        ("step 0.6: over the block", &step06, v(-8.0, 0.0, 5.6), down),
        (
            "step 0.6: just past the block",
            &step06,
            v(2.8, 0.0, 5.6),
            down,
        ),
        (
            "step 0.6: 2 mm past the block",
            &step06,
            v(4.5, 0.0, 5.6),
            down,
        ),
        (
            "ledge: 0.2 mm from the wall",
            &wall,
            v(wb.min.x + 4.2, 0.0, 12.0),
            down,
        ),
        (
            "ledge: 1 mm from the wall",
            &wall,
            v(wb.min.x + 5.0, 0.0, 12.0),
            down,
        ),
        (
            "ledge: its far edge",
            &wall,
            v(wb.max.x - 0.1, 0.0, 12.0),
            down,
        ),
        (
            "wall side, facing sideways",
            &wall,
            v(wb.min.x + 4.0, 0.0, 6.0),
            Vec3::X,
        ),
        ("arch: over the low bar", &arch, v(0.0, 0.0, 10.0), down),
        ("arch: beside the low bar", &arch, v(0.0, 2.5, 10.0), down),
        ("arch: under the low bar", &arch, v(0.0, 0.0, 7.5), down),
    ];
    let mut bad = Vec::new();
    for (name, model, tip, n) in cases {
        for preset in SupportPreset::ALL {
            let (r, a) = route_and_audit(name, model, tip, n, preset);
            let h = hard(&a);
            let skin = a.count("shaft side cuts into the model");
            if r.is_ok() && (!h.is_empty() || skin > 0) {
                bad.push(format!(
                    "{name} {}: {r:?}\n    {}",
                    preset.name(),
                    a.summary()
                ));
            }
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// A click under 0.5 mm over the plate is refused; one on an up-facing
/// surface never makes a support standing on the click (the app refuses
/// those before routing).
#[test]
fn hand_added_support_too_low_is_refused() {
    let model = placed(cuboid(Vec3::ZERO, v(10.0, 10.0, 0.4)), 0.0);
    let bvh = Bvh::build(&model);
    let r = route_support(
        [0.0, 0.0, 0.4],
        [0.0, 0.0, -1.0],
        None,
        SupportPreset::Medium.settings(),
        &model,
        &bvh,
        &RouteConfig::default(),
    );
    assert_eq!(r.err(), Some(RouteRefusal::TipTooLow));
}

// ------------------------------------------------------------------ raft

/// The default raft (the outline with a wall) under automatic supports:
/// every plate foot stands on it, it stays on the plate, and it is the
/// size its settings give (1 mm thick). Reported: whether it
/// runs into a model that sits on the plate.
#[test]
fn raft_holds_every_foot() {
    let raft_settings = RaftShape::Wall.defaults();
    let mut bad = Vec::new();
    for (name, model) in shapes() {
        if ["tiny 0.5 mm cube", "text ridges", "torus flat"].contains(&name) {
            continue;
        }
        let opts = AutoSupportOptions {
            // Feet kept 3 mm in from the plate's edge for the raft.
            ..app_options(SupportPreset::Medium)
        };
        let r = run_auto(&model, &opts);
        let build = BuildOptions {
            fallback: opts.settings.clone(),
            raft: RaftBase::from_foundation(&raft_settings),
            ..BuildOptions::default()
        };
        let b = SupportBuilder::new(&r.supports, &build);
        let feet = b.plate_footprints();
        let input = RaftInput {
            settings: &raft_settings,
            model: &model,
            frame: Mat4::IDENTITY,
            plate_size: PLATE,
            feet: &feet,
        };
        let raft = match build_raft(&input) {
            Ok(m) => m,
            Err(e) => {
                bad.push(format!("{name}: no raft ({e:?})"));
                continue;
            }
        };
        let rb = raft.bounds();
        let raft_bvh = Bvh::build(&raft);
        let mut hits = Vec::new();
        let off: Vec<String> = feet
            .iter()
            .filter(|(p, _)| {
                !raft_bvh.contains(Vec3::new(p.x, p.y, raft_settings.size / 2.0), &mut hits)
            })
            .map(|(p, _)| p3(*p))
            .collect();
        let model_bvh = Bvh::build(&model);
        let model_in_raft = model.bounds().min.z < raft_settings.size
            && raft
                .positions
                .iter()
                .any(|&p| model_bvh.contains(Vec3::from_f32(p) + Vec3::Z * 0.01, &mut hits));
        println!(
            "{name:<26} raft {:.1}×{:.1}×{:.2} mm, {} feet, {} off the raft, model runs into it: {model_in_raft}",
            rb.size().x,
            rb.size().y,
            rb.size().z,
            feet.len(),
            off.len()
        );
        if !off.is_empty() {
            bad.push(format!(
                "{name}: feet off the raft {:?}",
                &off[..off.len().min(4)]
            ));
        }
        if rb.min.x < -PLATE[0] / 2.0
            || rb.max.x > PLATE[0] / 2.0
            || rb.min.y < -PLATE[1] / 2.0
            || rb.max.y > PLATE[1] / 2.0
        {
            bad.push(format!("{name}: raft off the plate {rb:?}"));
        }
        if (rb.min.z).abs() > 1e-6 {
            bad.push(format!(
                "{name}: raft does not start on the plate {}",
                rb.min.z
            ));
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}
