//! Rafts ("foundations"): the slab plate supports stand on.
//!
//! The default, `vectorielWall`, outlines the model's top-down
//! silhouette: the silhouette is rendered to a grid
//! (`precision / 5` mm per cell, at least 0.1), traces it, wraps the trace
//! in a hull and extrudes that with a flared wall (`size` thick, flaring by
//! `angle`% of `size`, a `wall`-wide rim `extraWall` above the slab), plate
//! support feet stamped into the grid as discs. Lines and curves are
//! fitted to the cell outline through the cell-edge midpoints, sampled
//! (see `trace`) and wrapped in a concave hull at a concavity of
//! `20 · concavity` cells.
//!
//! The other shapes: the same outline without the wall; a rectangle or a
//! grid of pointed bars over the model's box (widened to every plate
//! foot); "pixels", a frustum on every footprint cell; a web of bars
//! joining the plate feet along a Delaunay triangulation; a disc or a
//! block. Every shape flares outward toward the plate by `angle`% of its
//! thickness, so it lifts off the plate edge first.

use std::f64::consts::{FRAC_PI_2, FRAC_PI_4};

use rs_mesh::{Mat4, Mesh, Vec3};
use rs_scene::FoundationSettings;

use crate::shape::{MeshBuilder, Tube, rot_x, translate};

/// Raft shapes this crate builds (`foundation.type`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RaftShape {
    /// Hull of the model's footprint with a flared wall (`vectorielWall`).
    Wall,
    /// Hull of the footprint, no wall (`vectoriel`).
    Outline,
    /// Rectangle over the model's box (`rectangle`).
    Rectangle,
    /// Crossed pointed bars over the model's box (`grid`).
    Grid,
    /// A square frustum on every footprint cell (`pixelate`).
    Pixels,
    /// A round frustum on every footprint cell (`pixelateRound`).
    RoundPixels,
    /// A pad under every plate foot, joined by bars (`triangle`).
    Web,
    /// Round slab around the model's bounding box (`cylinder`).
    Cylinder,
    /// Square slab, turned 45° (`cube`).
    Cube,
}

impl RaftShape {
    pub const ALL: [Self; 9] = [
        Self::Wall,
        Self::Outline,
        Self::Rectangle,
        Self::Grid,
        Self::Pixels,
        Self::RoundPixels,
        Self::Web,
        Self::Cylinder,
        Self::Cube,
    ];

    /// The shape's name in the settings (`foundation.type`).
    pub fn kind(self) -> &'static str {
        match self {
            Self::Wall => "vectorielWall",
            Self::Outline => "vectoriel",
            Self::Rectangle => "rectangle",
            Self::Grid => "grid",
            Self::Pixels => "pixelate",
            Self::RoundPixels => "pixelateRound",
            Self::Web => "triangle",
            Self::Cylinder => "cylinder",
            Self::Cube => "cube",
        }
    }

    /// What the app calls it.
    pub fn label(self) -> &'static str {
        match self {
            Self::Wall => "Outline with wall",
            Self::Outline => "Outline",
            Self::Rectangle => "Rectangle",
            Self::Grid => "Grid",
            Self::Pixels => "Pixels",
            Self::RoundPixels => "Round pixels",
            Self::Web => "Web between feet",
            Self::Cylinder => "Disc",
            Self::Cube => "Block",
        }
    }

    pub fn parse(kind: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|s| s.kind() == kind)
    }

    /// Supports stand on top of the raft (their base join starts at its
    /// top); for the box shapes it reaches down to the plate instead.
    pub fn supports_on_top(self) -> bool {
        !matches!(
            self,
            Self::Cylinder | Self::Cube | Self::Rectangle | Self::Grid
        )
    }

    /// Starting settings for this shape.
    pub fn defaults(self) -> FoundationSettings {
        let mut f = FoundationSettings {
            kind: self.kind().into(),
            enabled: true,
            base_support: true,
            size: 1.0,
            angle: 200.0,
            wall: 1.0,
            extra_wall: 1.0,
            scale: 100.0,
            concavity: 10.0,
            precision: 0.5,
            z_limit: 0.0,
            round: 1.0,
            extra: Default::default(),
        };
        match self {
            // Cylinder, cube and rectangle are 0.5 mm thick, flaring 100%;
            // vectoriel (Outline) and the pixel shapes 0.5 mm, 100%, scale
            // 200, spacing 1; vectorielWall keeps the base values.
            Self::Rectangle => {
                f.size = 0.5;
                f.angle = 100.0;
                f.set_extra_f64("width", 100.0);
                f.set_extra_f64("height", 100.0);
            }
            Self::Grid => {
                f.angle = 100.0;
                f.size = 1.5;
                f.set_extra_f64("width", 100.0);
                f.set_extra_f64("height", 100.0);
            }
            Self::Outline | Self::Pixels | Self::RoundPixels => {
                f.scale = 200.0;
                f.precision = 1.0;
                f.size = 0.5;
                f.angle = 100.0;
            }
            Self::Cylinder | Self::Cube => {
                f.size = 0.5;
                f.angle = 100.0;
            }
            Self::Web => f.size = 0.5,
            Self::Wall => {}
        }
        f
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum RaftError {
    /// `foundation.enabled` is off.
    Disabled,
    /// A raft type this crate does not build (its name).
    Unsupported(String),
    /// The model has no footprint (empty mesh).
    EmptyFootprint,
}

impl std::fmt::Display for RaftError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Disabled => write!(f, "the raft is disabled"),
            Self::Unsupported(k) => write!(f, "raft type {k:?} is not supported"),
            Self::EmptyFootprint => write!(f, "the model has no footprint"),
        }
    }
}

impl std::error::Error for RaftError {}

/// What a raft is built around.
#[derive(Debug, Clone, Copy)]
pub struct RaftInput<'a> {
    pub settings: &'a FoundationSettings,
    /// The model, world coordinates.
    pub model: &'a Mesh,
    /// The raft's frame in world: `T(x, y, 0) · Rz` of the object.
    pub frame: Mat4,
    /// Plate size in mm; the footprint is rendered over at most twice the
    /// larger side.
    pub plate_size: [f64; 2],
    /// Plate-standing support feet (world position, footprint radius), as
    /// [`crate::SupportBuilder::plate_footprints`] gives them; they widen
    /// the area the footprint is rendered over.
    pub feet: &'a [(Vec3, f64)],
}

/// The raft mesh (world coordinates, closed).
pub fn build_raft(input: &RaftInput<'_>) -> Result<Mesh, RaftError> {
    let s = input.settings;
    if !s.enabled {
        return Err(RaftError::Disabled);
    }
    let shape = RaftShape::parse(&s.kind).ok_or_else(|| RaftError::Unsupported(s.kind.clone()))?;
    let local = input.frame.inverse_affine().unwrap_or(Mat4::IDENTITY);
    let mut b = MeshBuilder::default();
    match shape {
        RaftShape::Wall | RaftShape::Outline => return outline(input, &local, shape),
        RaftShape::Pixels | RaftShape::RoundPixels => pixels(input, &local, shape, &mut b)?,
        RaftShape::Web => web(input, &mut b)?,
        RaftShape::Rectangle | RaftShape::Grid => {
            let (lo, hi) = model_box(input, &local, true)?;
            let (cx, cy) = ((lo.x + hi.x) / 2.0, (lo.y + hi.y) / 2.0);
            let k = s.scale / 100.0;
            let hx = (hi.x - lo.x) / 2.0 * s.extra_f64("width", 100.0) / 100.0 * k;
            let hy = (hi.y - lo.y) / 2.0 * s.extra_f64("height", 100.0) / 100.0 * k;
            let place = input.frame * translate(cx, cy, 0.0);
            if shape == RaftShape::Rectangle {
                let flare = s.size * s.angle / 100.0;
                let rect = |e: f64| {
                    [
                        (-hx - e, -hy - e),
                        (hx + e, -hy - e),
                        (hx + e, hy + e),
                        (-hx - e, hy + e),
                    ]
                };
                b.add(&Tube::loft(&rect(flare), &rect(0.0), s.size).transform(&place));
            } else {
                grid(hx, hy, s, &place, &mut b);
            }
        }
        RaftShape::Cylinder | RaftShape::Cube => {
            // The model's box with the object's Z rotation undone,
            // relative to the object's position, flattened.
            let (lo, hi) = model_box(input, &local, false)?;
            let (cx, cy) = ((lo.x + hi.x) / 2.0, (lo.y + hi.y) / 2.0);
            let flare = s.size * s.angle / 100.0;
            let place = translate(cx, cy, s.size / 2.0);
            let tube = if shape == RaftShape::Cylinder {
                let r = Vec3::new(hi.x - lo.x, hi.y - lo.y, 0.0).length() * 0.51 * s.scale / 100.0;
                Tube::cylinder(r, r + flare, s.size, 30)
                    .transform(&(input.frame * place * rot_x(-FRAC_PI_2)))
            } else {
                let r = (hi.x - lo.x).max(hi.y - lo.y) * 0.75 * s.scale / 100.0;
                let turn = Mat4::rotation(Vec3::Z, FRAC_PI_4) * rot_x(-FRAC_PI_2);
                Tube::cylinder(r, r + flare, s.size, 4).transform(&(input.frame * place * turn))
            };
            b.add(&tube);
        }
    }
    Ok(b.into_mesh())
}

/// The model's box in the raft frame (`local`: world → raft frame),
/// widened to cover every plate foot when `feet`.
fn model_box(input: &RaftInput<'_>, local: &Mat4, feet: bool) -> Result<(Vec3, Vec3), RaftError> {
    let (mut lo, mut hi) = (
        Vec3::new(f64::INFINITY, f64::INFINITY, f64::INFINITY),
        Vec3::new(f64::NEG_INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY),
    );
    for p in &input.model.positions {
        let q = local.transform_point(Vec3::from_f32(*p));
        lo = lo.min(q);
        hi = hi.max(q);
    }
    if lo.x > hi.x {
        return Err(RaftError::EmptyFootprint);
    }
    if feet {
        for &(foot, r) in input.feet {
            let q = local.transform_point(foot);
            let r = Vec3::new(r, r, 0.0);
            lo = lo.min(q - r);
            hi = hi.max(q + r);
        }
    }
    Ok((lo, hi))
}

/// A bar's cross-section (across, up): `width` wide, `height` tall, with a
/// pointed top so resin drains off it and it peels from the plate easily.
fn bar_profile(width: f64, height: f64) -> [(f64, f64); 5] {
    let w = width / 2.0;
    let shoulder = (height - w).max(height * 0.5);
    [
        (-w, 0.0),
        (w, 0.0),
        (w, shoulder),
        (0.0, height),
        (-w, shoulder),
    ]
}

/// A straight bar from `a` to `b` on the plate (raft frame, then `place`).
fn bar(a: (f64, f64), b: (f64, f64), profile: &[(f64, f64)], place: &Mat4) -> Option<Tube> {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let len = (dx * dx + dy * dy).sqrt();
    if len < 1e-6 {
        return None;
    }
    let (nx, ny) = (-dy / len, dx / len);
    let mid = profile
        .iter()
        .fold((0.0, 0.0), |s, p| (s.0 + p.0, s.1 + p.1));
    let mid = (mid.0 / profile.len() as f64, mid.1 / profile.len() as f64);
    let at = |p: (f64, f64), u: f64, z: f64| Vec3::new(p.0 + nx * u, p.1 + ny * u, z);
    let ring = |p: (f64, f64)| profile.iter().map(|&(u, z)| at(p, u, z)).collect();
    Some(
        Tube {
            start: at(a, mid.0, mid.1),
            rings: vec![ring(a), ring(b)],
            end: at(b, mid.0, mid.1),
        }
        .transform(place),
    )
}

/// The `grid` raft: bars along X and Y every `2 · wall`, `wall` wide and
/// `size` tall, over `±hx × ±hy` (bars on the edges too).
fn grid(hx: f64, hy: f64, s: &FoundationSettings, place: &Mat4, b: &mut MeshBuilder) {
    let width = s.wall.max(0.2);
    let profile = bar_profile(width, s.size);
    // At most a few hundred bars each way.
    let pitch = (2.0 * width).max(2.0 * hx.max(hy) / 400.0);
    let lines = |half: f64| -> Vec<f64> {
        let inner = (half - width / 2.0).max(0.0);
        let n = ((2.0 * inner / pitch).round() as usize).max(1);
        (0..=n)
            .map(|i| -inner + 2.0 * inner * i as f64 / n as f64)
            .collect()
    };
    for y in lines(hy) {
        b.add_some(bar((-hx, y), (hx, y), &profile, place));
    }
    for x in lines(hx) {
        b.add_some(bar((x, -hy), (x, hy), &profile, place));
    }
}

/// Pixel rafts: a frustum on every footprint cell (`precision` mm
/// apart), top radius `precision · scale%`, flaring by `angle`% of `size`
/// toward the plate; four sides turned 45° or twelve.
fn pixels(
    input: &RaftInput<'_>,
    local: &Mat4,
    shape: RaftShape,
    b: &mut MeshBuilder,
) -> Result<(), RaftError> {
    let s = input.settings;
    let round = shape == RaftShape::RoundPixels;
    let budget = if round { 12_000 } else { 25_000 };
    let mut cell = s.precision.max(0.2);
    let (filled, n) = loop {
        let (filled, n) = footprint_cells(input, local, cell)?;
        // Cells far apart enough to keep the mesh a reasonable size.
        if filled.iter().filter(|&&f| f).count() <= budget * 2 {
            break (filled, n);
        }
        cell *= 1.25;
    };
    let top = cell * s.scale / 100.0;
    let bottom = top + s.size * s.angle / 100.0;
    let sides = if round { 12 } else { 4 };
    let turn = if round {
        rot_x(-FRAC_PI_2)
    } else {
        Mat4::rotation(Vec3::Z, FRAC_PI_4) * rot_x(-FRAC_PI_2)
    };
    let template = Tube::cylinder(top, bottom, s.size, sides);
    let at = |i: usize, j: usize| filled[j * n + i];
    let c = n as f64 / 2.0;
    for j in 0..n {
        for i in 0..n {
            if !at(i, j) {
                continue;
            }
            // A square frustum at least a cell wide is covered by its four
            // neighbours' (corner to corner) when they are all there, so
            // every other inner cell can go.
            let inner = i > 0 && j > 0 && i + 1 < n && j + 1 < n;
            if !round
                && top >= cell
                && (i + j) % 2 == 1
                && inner
                && at(i - 1, j)
                && at(i + 1, j)
                && at(i, j - 1)
                && at(i, j + 1)
            {
                continue;
            }
            let (x, y) = ((i as f64 + 0.5 - c) * cell, (j as f64 + 0.5 - c) * cell);
            let place = input.frame * translate(x, y, s.size / 2.0) * turn;
            b.add(&template.clone().transform(&place));
        }
    }
    Ok(())
}

/// The `triangle` raft: a pad under every plate foot, the feet joined
/// by bars along their Delaunay triangulation. Bars much longer than the
/// usual one are left out (they add resin to peel and little hold), but
/// never so many that the raft falls apart: the shortest of them that
/// join the pieces left stay, so every foot stands on one raft, which
/// holds better and peels as one.
fn web(input: &RaftInput<'_>, b: &mut MeshBuilder) -> Result<(), RaftError> {
    let s = input.settings;
    let mut feet: Vec<(f64, f64, f64)> = Vec::new();
    for &(p, r) in input.feet {
        if !feet
            .iter()
            .any(|f| (f.0 - p.x).abs() < 1e-3 && (f.1 - p.y).abs() < 1e-3)
        {
            feet.push((p.x, p.y, r.max(0.5)));
        }
    }
    if feet.is_empty() {
        return Err(RaftError::EmptyFootprint);
    }
    for &(x, y, r) in &feet {
        let pad = Tube::cylinder(r, r + s.size * s.angle / 100.0, s.size, 16);
        b.add(&pad.transform(&(translate(x, y, s.size / 2.0) * rot_x(-FRAC_PI_2))));
    }
    let points: Vec<(f64, f64)> = feet.iter().map(|f| (f.0, f.1)).collect();
    let edges = delaunay_edges(&points);
    let length = |&(i, j): &(usize, usize)| {
        let (a, b) = (points[i], points[j]);
        ((a.0 - b.0).powi(2) + (a.1 - b.1).powi(2)).sqrt()
    };
    let mut lengths: Vec<f64> = edges.iter().map(length).collect();
    lengths.sort_by(f64::total_cmp);
    let longest = lengths
        .get(lengths.len() / 2)
        .map_or(f64::INFINITY, |m| m * 3.0);
    let profile = bar_profile(s.wall.max(0.3), s.size);
    for e in joined(&edges, points.len(), |e| length(e) <= longest, length) {
        b.add_some(bar(points[e.0], points[e.1], &profile, &Mat4::IDENTITY));
    }
    Ok(())
}

/// The `edges` that `keep` picks, then the shortest others (by `length`)
/// that join what those leave apart, until all of the `n` points that
/// `edges` connect hang together, as few as it takes (Kruskal's way).
fn joined(
    edges: &[(usize, usize)],
    n: usize,
    keep: impl Fn(&(usize, usize)) -> bool,
    length: impl Fn(&(usize, usize)) -> f64,
) -> Vec<(usize, usize)> {
    fn find(root: &mut [usize], mut i: usize) -> usize {
        while root[i] != i {
            root[i] = root[root[i]];
            i = root[i];
        }
        i
    }
    let mut root: Vec<usize> = (0..n).collect();
    let mut out = Vec::new();
    let mut rest = Vec::new();
    for &e in edges {
        if keep(&e) {
            let (a, b) = (find(&mut root, e.0), find(&mut root, e.1));
            root[a] = b;
            out.push(e);
        } else {
            rest.push(e);
        }
    }
    rest.sort_by(|a, b| length(a).total_cmp(&length(b)));
    for e in rest {
        let (a, b) = (find(&mut root, e.0), find(&mut root, e.1));
        if a != b {
            root[a] = b;
            out.push(e);
        }
    }
    out
}

/// Edges of the Delaunay triangulation of `p` (Bowyer–Watson); points all
/// on one line are chained in order instead.
pub(crate) fn delaunay_edges(p: &[(f64, f64)]) -> Vec<(usize, usize)> {
    let n = p.len();
    if n < 2 {
        return Vec::new();
    }
    let (mut lo, mut hi) = (
        (f64::INFINITY, f64::INFINITY),
        (f64::NEG_INFINITY, f64::NEG_INFINITY),
    );
    for &(x, y) in p {
        lo = (lo.0.min(x), lo.1.min(y));
        hi = (hi.0.max(x), hi.1.max(y));
    }
    let span = (hi.0 - lo.0).max(hi.1 - lo.1).max(1.0);
    let mid = ((lo.0 + hi.0) / 2.0, (lo.1 + hi.1) / 2.0);
    let mut pts = p.to_vec();
    pts.push((mid.0 - 20.0 * span, mid.1 - 10.0 * span));
    pts.push((mid.0 + 20.0 * span, mid.1 - 10.0 * span));
    pts.push((mid.0, mid.1 + 20.0 * span));
    let orient = |a: usize, b: usize, c: usize| {
        let (a, b, c) = (pts[a], pts[b], pts[c]);
        (b.0 - a.0) * (c.1 - a.1) - (b.1 - a.1) * (c.0 - a.0)
    };
    // `d` is strictly inside the circle through counter-clockwise `t`.
    let in_circle = |t: [usize; 3], d: (f64, f64)| {
        let [a, b, c] = t.map(|i| (pts[i].0 - d.0, pts[i].1 - d.1));
        let la = a.0 * a.0 + a.1 * a.1;
        let lb = b.0 * b.0 + b.1 * b.1;
        let lc = c.0 * c.0 + c.1 * c.1;
        a.0 * (b.1 * lc - lb * c.1) - a.1 * (b.0 * lc - lb * c.0) + la * (b.0 * c.1 - b.1 * c.0)
            > 0.0
    };
    let mut tris: Vec<[usize; 3]> = vec![[n, n + 1, n + 2]];
    for (i, &d) in p.iter().enumerate() {
        let (bad, keep): (Vec<[usize; 3]>, Vec<[usize; 3]>) =
            tris.into_iter().partition(|&t| in_circle(t, d));
        tris = keep;
        let mut rim: Vec<(usize, usize)> = Vec::new();
        for t in &bad {
            for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
                if let Some(k) = rim.iter().position(|&(x, y)| x == b && y == a) {
                    rim.swap_remove(k);
                } else {
                    rim.push((a, b));
                }
            }
        }
        for (a, b) in rim {
            if orient(a, b, i) > 0.0 {
                tris.push([a, b, i]);
            }
        }
    }
    let mut edges: Vec<(usize, usize)> = tris
        .iter()
        .filter(|t| t.iter().all(|&v| v < n))
        .flat_map(|t| [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])])
        .map(|(a, b)| (a.min(b), a.max(b)))
        .collect();
    edges.sort_unstable();
    edges.dedup();
    if edges.is_empty() {
        let mut order: Vec<usize> = (0..n).collect();
        order.sort_by(|&a, &b| {
            let key = |i: usize| (p[i].0 - lo.0) + (p[i].1 - lo.1);
            key(a).total_cmp(&key(b))
        });
        edges = order
            .windows(2)
            .map(|w| (w[0].min(w[1]), w[0].max(w[1])))
            .collect();
    }
    edges
}

/// Footprint cells `precision` mm wide around the raft origin, plate feet
/// stamped as discs: the grid (`n × n`, row-major) and `n`. Cell `(i, j)`
/// spans `[(i − n/2)·precision, …)` in the raft frame.
fn footprint_cells(
    input: &RaftInput<'_>,
    local: &Mat4,
    precision: f64,
) -> Result<(Vec<bool>, usize), RaftError> {
    let model = input.model;
    // Extent rendered: the model's bounding-sphere diameter, widened to
    // reach every plate foot, capped by the plate.
    let (mut lo, mut hi) = (
        Vec3::new(f64::INFINITY, f64::INFINITY, f64::INFINITY),
        Vec3::new(f64::NEG_INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY),
    );
    for p in &model.positions {
        let q = Vec3::from_f32(*p);
        lo = lo.min(q);
        hi = hi.max(q);
    }
    if lo.x > hi.x {
        return Err(RaftError::EmptyFootprint);
    }
    let mut extent = (hi - lo).length();
    let origin = input.frame.transform_point(Vec3::ZERO);
    for &(foot, radius) in input.feet {
        let d = Vec3::new(foot.x - origin.x, foot.y - origin.y, 0.0).length();
        extent = extent.max((d + radius.ceil()) * 2.0);
    }
    let extent = (input.plate_size[0].max(input.plate_size[1]) * 2.0).min(extent);
    let n = ((extent / precision).floor() as usize).max(1);
    let mut filled = footprint(model, local, n, extent);
    // Then each plate foot is stamped as a disc of whole cells, placed
    // and sized at the nominal precision.
    let c = n as f64 / 2.0;
    for &(foot, radius) in input.feet {
        let q = local.transform_point(foot);
        let (fx, fy) = (
            (q.x / precision + c).floor() as i64,
            (q.y / precision + c).floor() as i64,
        );
        let r = (radius / precision).ceil() as i64;
        for dy in -r..=r {
            for dx in -r..=r {
                let (x, y) = (fx + dx, fy + dy);
                if dx * dx + dy * dy <= r * r
                    && x >= 0
                    && y >= 0
                    && (x as usize) < n
                    && (y as usize) < n
                {
                    filled[y as usize * n + x as usize] = true;
                }
            }
        }
    }
    Ok((filled, n))
}

/// The `vectorielWall` raft, or `vectoriel` (the slab alone, flaring
/// toward the plate): one raft under each group of footprint whose rafts
/// would not touch (see [`outline_parts`]).
fn outline(input: &RaftInput<'_>, local: &Mat4, shape: RaftShape) -> Result<Mesh, RaftError> {
    let mut mesh = Mesh::default();
    for rings in outline_parts(input, local, shape)? {
        mesh.append(&wall_mesh(&rings));
    }
    Ok(mesh)
}

/// The rings of each separate raft [`outline`] closes into a solid, bottom
/// first. Parts of the footprint (separate bodies of one model, or feet
/// standing apart) whose rafts would stay apart get a raft each, wrapped
/// in a hull of their own: one hull spanning them would cover the plate
/// between them, and every square millimetre of raft is peeled off the vat
/// film each layer it prints for nothing.
fn outline_parts(
    input: &RaftInput<'_>,
    local: &Mat4,
    shape: RaftShape,
) -> Result<Vec<Vec<Vec<Vec3>>>, RaftError> {
    let s = input.settings;
    let precision = (s.precision / 5.0).max(0.1);
    let (filled, n) = footprint_cells(input, local, precision)?;
    // Two parts share a raft when theirs would touch: each reaches past
    // its outline by the flare (and by the scale), with a little room.
    let reach = s.size * s.angle / 100.0 + (s.scale / 100.0 - 1.0).max(0.0) * precision;
    let apart = ((reach.max(0.0) + PARTS_APART_MM / 2.0) / precision).ceil() as usize;
    let mut parts = Vec::new();
    for (cells, side, x0, y0) in footprint_groups(&filled, n, apart) {
        if let Some(rings) = part_rings(input, &cells, side, (x0, y0), n, precision, shape) {
            parts.push(rings);
        }
    }
    if parts.is_empty() {
        return Err(RaftError::EmptyFootprint);
    }
    Ok(parts)
}

/// Gap kept between two separate rafts at their widest, mm.
const PARTS_APART_MM: f64 = 1.0;

/// The rings of one part's raft, its cells cut out of the full `n × n`
/// grid as a `side × side` square from cell `(x0, y0)`.
fn part_rings(
    input: &RaftInput<'_>,
    cells: &[bool],
    side: usize,
    (x0, y0): (usize, usize),
    n: usize,
    precision: f64,
    shape: RaftShape,
) -> Option<Vec<Vec<Vec3>>> {
    let s = input.settings;
    let c = n as f64 / 2.0;
    // The concavity is in cells: `concavity` per millimetre (twice for
    // the hull).
    let concavity = s.concavity.max(1.0) / precision;
    let points = crate::trace::outline_points(cells, side, concavity);
    let hull = crate::hull::concave_hull(&points, concavity * 2.0);
    if hull.len() < 3 {
        return None;
    }
    // Grid units to the raft frame (scaled by the nominal precision, not
    // the rendered cell size).
    let (ox, oy) = (x0 as f64 - c + TRACE_SHIFT.0, y0 as f64 - c + TRACE_SHIFT.1);
    let mut outline: Vec<(f64, f64)> = hull.iter().map(|&(x, y)| (x + ox, y + oy)).collect();
    if signed_area(&outline) > 0.0 {
        outline.reverse(); // clockwise, for extruding
    }
    let grow = s.scale / 100.0 - 1.0;
    if grow != 0.0 {
        outline = offset(&outline, grow);
        // Every ring is moved from this one: corners where a fold shrank
        // count once.
        outline.dedup();
        if outline.len() > 1 && outline[0] == outline[outline.len() - 1] {
            outline.pop();
        }
        if outline.len() < 3 {
            return None;
        }
    }
    let flare = s.size * s.angle / 100.0 / precision;
    let ring = |amount: f64, z: f64| -> Vec<Vec3> {
        offset(&outline, amount)
            .into_iter()
            .map(|(x, y)| {
                input
                    .frame
                    .transform_point(Vec3::new(x * precision, y * precision, z))
            })
            .collect()
    };
    if shape == RaftShape::Outline {
        return Some(vec![ring(flare, 0.0), ring(0.0, s.size)]);
    }
    let rim = s.wall / precision;
    let top = s.size + s.extra_wall;
    Some(vec![
        ring(0.0, 0.0),
        ring(flare, top),
        ring(flare - rim, top),
        ring(0.0, s.size),
    ])
}

/// The filled cells of an `n × n` grid split into groups lying more than
/// `2 · apart` cells from each other (closer cells join one group), each
/// as `(cells, side, x0, y0)`: a `side × side` square cut from cell
/// `(x0, y0)` holding only that group's filled cells, one empty cell
/// round it. Groups come in order of their first cell (row by row).
fn footprint_groups(
    filled: &[bool],
    n: usize,
    apart: usize,
) -> Vec<(Vec<bool>, usize, usize, usize)> {
    // Grow every filled cell into a square `apart` cells each way; groups
    // are the connected regions of what that covers.
    let grow_rows = |src: &[bool]| -> Vec<bool> {
        let mut out = vec![false; n * n];
        for j in 0..n {
            let row = &src[j * n..(j + 1) * n];
            // Cells within `apart` of a filled one along the row.
            let mut last: Option<usize> = None;
            for i in 0..n {
                if row[i] {
                    last = Some(i);
                }
                if last.is_some_and(|l| i - l <= apart) {
                    out[j * n + i] = true;
                }
            }
            let mut next: Option<usize> = None;
            for i in (0..n).rev() {
                if row[i] {
                    next = Some(i);
                }
                if next.is_some_and(|l| l - i <= apart) {
                    out[j * n + i] = true;
                }
            }
        }
        out
    };
    let transpose = |src: &[bool]| -> Vec<bool> {
        let mut out = vec![false; n * n];
        for j in 0..n {
            for i in 0..n {
                out[i * n + j] = src[j * n + i];
            }
        }
        out
    };
    let grown = transpose(&grow_rows(&transpose(&grow_rows(filled))));
    // Label the grown regions (4-neighbours; the squares overlap anyway).
    let mut label = vec![u32::MAX; n * n];
    let mut groups = Vec::new();
    let mut stack = Vec::new();
    for start in 0..n * n {
        if !grown[start] || label[start] != u32::MAX {
            continue;
        }
        let id = groups.len() as u32;
        let (mut lo, mut hi) = ((n, n), (0, 0));
        let mut any = false;
        label[start] = id;
        stack.push(start);
        while let Some(k) = stack.pop() {
            let (i, j) = (k % n, k / n);
            if filled[k] {
                any = true;
                lo = (lo.0.min(i), lo.1.min(j));
                hi = (hi.0.max(i), hi.1.max(j));
            }
            let mut visit = |q: usize| {
                if grown[q] && label[q] == u32::MAX {
                    label[q] = id;
                    stack.push(q);
                }
            };
            if i > 0 {
                visit(k - 1);
            }
            if i + 1 < n {
                visit(k + 1);
            }
            if j > 0 {
                visit(k - n);
            }
            if j + 1 < n {
                visit(k + n);
            }
        }
        groups.push(any.then_some((lo, hi)));
    }
    groups
        .iter()
        .enumerate()
        .filter_map(|(id, b)| {
            let (lo, hi) = (*b)?;
            // One empty cell round the group, as the full grid has at
            // its edge (cells past the grid stay empty).
            let x0 = lo.0.saturating_sub(1);
            let y0 = lo.1.saturating_sub(1);
            let side = (hi.0 - x0 + 2).max(hi.1 - y0 + 2);
            let mut cells = vec![false; side * side];
            for y in 0..side {
                for x in 0..side {
                    let (i, j) = (x0 + x, y0 + y);
                    if i < n && j < n && filled[j * n + i] && label[j * n + i] == id as u32 {
                        cells[y * side + x] = true;
                    }
                }
            }
            Some((cells, side, x0, y0))
        })
        .collect()
}

/// Where the traced outline sits relative to cell corners, in cells (trace
/// coordinates plus a `+1` x shift).
const TRACE_SHIFT: (f64, f64) = (1.0, 0.0);

/// Cells of an `n × n` grid spanning `extent` mm around the raft origin
/// whose centres the model covers seen from above (`local`: world → raft
/// frame). Row `j` is at `y = −extent/2 + (j + ½)·cell`.
fn footprint(model: &Mesh, local: &Mat4, n: usize, extent: f64) -> Vec<bool> {
    let mut grid = vec![false; n * n];
    let cell = extent / n as f64;
    let half = extent / 2.0;
    let to_grid = |p: [f32; 3]| {
        let q = local.transform_point(Vec3::from_f32(p));
        ((q.x + half) / cell - 0.5, (q.y + half) / cell - 0.5)
    };
    let last = n as f64 - 1.0;
    for t in &model.triangles {
        let [a, b, c] = t.map(|i| to_grid(model.positions[i as usize]));
        let area = (b.0 - a.0) * (c.1 - a.1) - (b.1 - a.1) * (c.0 - a.0);
        if area == 0.0 {
            continue;
        }
        let x0 = a.0.min(b.0).min(c.0).ceil().max(0.0);
        let x1 = a.0.max(b.0).max(c.0).floor().min(last);
        let y0 = a.1.min(b.1).min(c.1).ceil().max(0.0);
        let y1 = a.1.max(b.1).max(c.1).floor().min(last);
        if x0 > x1 || y0 > y1 {
            continue;
        }
        let edge = |p: (f64, f64), q: (f64, f64), x: f64, y: f64| {
            ((q.0 - p.0) * (y - p.1) - (q.1 - p.1) * (x - p.0)) * area.signum()
        };
        for j in y0 as usize..=y1 as usize {
            for i in x0 as usize..=x1 as usize {
                let (x, y) = (i as f64, j as f64);
                if edge(a, b, x, y) >= 0.0 && edge(b, c, x, y) >= 0.0 && edge(c, a, x, y) >= 0.0 {
                    grid[j * n + i] = true;
                }
            }
        }
    }
    grid
}

fn signed_area(p: &[(f64, f64)]) -> f64 {
    let n = p.len();
    (0..n)
        .map(|i| p[i].0 * p[(i + 1) % n].1 - p[(i + 1) % n].0 * p[i].1)
        .sum::<f64>()
        / 2.0
}

/// An extrusion's bevel vector: moving a vertex by it shifts
/// both adjacent edges of a clockwise outline outward by one unit, capped
/// at √2 long.
fn bevel(pt: (f64, f64), prev: (f64, f64), next: (f64, f64)) -> (f64, f64) {
    let (vpx, vpy) = (pt.0 - prev.0, pt.1 - prev.1);
    let (vnx, vny) = (next.0 - pt.0, next.1 - pt.1);
    let vp_lsq = vpx * vpx + vpy * vpy;
    let collinear = vpx * vny - vpy * vnx;
    let (tx, ty, shrink) = if collinear.abs() > f64::EPSILON {
        let vp_len = vp_lsq.sqrt();
        let vn_len = (vnx * vnx + vny * vny).sqrt();
        let (psx, psy) = (prev.0 - vpy / vp_len, prev.1 + vpx / vp_len);
        let (nsx, nsy) = (next.0 - vny / vn_len, next.1 + vnx / vn_len);
        let sf = ((nsx - psx) * vny - (nsy - psy) * vnx) / (vpx * vny - vpy * vnx);
        let (tx, ty) = (psx + vpx * sf - pt.0, psy + vpy * sf - pt.1);
        let lsq = tx * tx + ty * ty;
        if lsq <= 2.0 {
            return (tx, ty);
        }
        (tx, ty, (lsq / 2.0).sqrt())
    } else {
        let same = if vpx > f64::EPSILON {
            vnx > f64::EPSILON
        } else if vpx < -f64::EPSILON {
            vnx < -f64::EPSILON
        } else {
            vpy.signum() == vny.signum()
        };
        if same {
            (-vpy, vpx, vp_lsq.sqrt())
        } else {
            (vpx, vpy, (vp_lsq / 2.0).sqrt())
        }
    };
    (tx / shrink, ty / shrink)
}

/// `outline` (clockwise) with every vertex moved by `amount` bevel vectors,
/// then [`untangled`].
fn offset(outline: &[(f64, f64)], amount: f64) -> Vec<(f64, f64)> {
    let n = outline.len();
    let moved: Vec<(f64, f64)> = (0..n)
        .map(|i| {
            let (x, y) = outline[i];
            let (dx, dy) = bevel(outline[i], outline[(i + n - 1) % n], outline[(i + 1) % n]);
            (x + dx * amount, y + dy * amount)
        })
        .collect();
    if amount == 0.0 {
        moved
    } else {
        untangled(moved, outline)
    }
}

/// The ring `p`, moved from `from` corner by corner, with no edge running
/// backwards and none crossing another. Moving an outline's corners
/// outward pulls the two sides of an inside corner toward each other: at
/// a sharp corner a short edge between them shrinks past nothing and turns
/// round, and across a notch narrower than twice the move the sides cross,
/// leaving a small loop that runs the wrong way. Either way the raft's
/// sloped edge folds over itself there. An edge that turned round shrinks
/// to the point where the lines of its neighbours meet (they keep their
/// direction); a loop shrinks to the point where its sides cross. Every
/// other corner stays where the bevel put it, and the ring keeps its
/// corner count (the raft's walls join its rings corner to corner).
fn untangled(mut p: Vec<(f64, f64)>, from: &[(f64, f64)]) -> Vec<(f64, f64)> {
    let n = p.len();
    for _ in 0..2 * n {
        if let Some(k) = turned_round(&p, from) {
            let k1 = (k + 1) % n;
            let x = where_neighbours_meet(&p, k)
                .unwrap_or(((p[k].0 + p[k1].0) / 2.0, (p[k].1 + p[k1].1) / 2.0));
            // The corners already on either end go with them.
            let (a, b) = (p[k], p[k1]);
            let mut i = k;
            while p[i] == a {
                p[i] = x;
                i = (i + n - 1) % n;
                if i == k {
                    break;
                }
            }
            let mut i = k1;
            while p[i] == b {
                p[i] = x;
                i = (i + 1) % n;
                if i == k1 {
                    break;
                }
            }
            continue;
        }
        let Some((i, j, x)) = first_crossing(&p) else {
            break;
        };
        // The ring splits at `x` into p[i+1..=j] and the rest; the loop that
        // runs the wrong way (or the smaller, if both run the right way)
        // shrinks to `x`.
        let inner: Vec<(f64, f64)> = std::iter::once(x)
            .chain(p[i + 1..=j].iter().copied())
            .collect();
        let outer: Vec<(f64, f64)> = std::iter::once(x)
            .chain(p[j + 1..].iter().copied())
            .chain(p[..=i].iter().copied())
            .collect();
        if signed_area(&inner) >= signed_area(&outer) {
            p[i + 1..=j].fill(x);
        } else {
            p[j + 1..].fill(x);
            p[..=i].fill(x);
        }
    }
    p
}

/// An edge of `p` (of some length) running against the same edge of
/// `from`.
fn turned_round(p: &[(f64, f64)], from: &[(f64, f64)]) -> Option<usize> {
    let n = p.len();
    (0..n).find(|&k| {
        let k1 = (k + 1) % n;
        let e = (p[k1].0 - p[k].0, p[k1].1 - p[k].1);
        let o = (from[k1].0 - from[k].0, from[k1].1 - from[k].1);
        e.0 * o.0 + e.1 * o.1 < 0.0
    })
}

/// Where the lines of the edges before and after edge `k` of `p` meet
/// (edges of no length passed over), if they do near it.
fn where_neighbours_meet(p: &[(f64, f64)], k: usize) -> Option<(f64, f64)> {
    let n = p.len();
    let k1 = (k + 1) % n;
    // The edge before: from the last corner not on p[k] to p[k].
    let mut a = (k + n - 1) % n;
    while p[a] == p[k] && a != k1 {
        a = (a + n - 1) % n;
    }
    let mut b = (k1 + 1) % n;
    while p[b] == p[k1] && b != k {
        b = (b + 1) % n;
    }
    let (p0, d0) = (p[k], (p[k].0 - p[a].0, p[k].1 - p[a].1));
    let (p1, d1) = (p[k1], (p[b].0 - p[k1].0, p[b].1 - p[k1].1));
    let den = d0.0 * d1.1 - d0.1 * d1.0;
    let scale = (d0.0.hypot(d0.1)) * (d1.0.hypot(d1.1));
    if den.abs() <= 1e-9 * scale {
        return None;
    }
    let t = ((p1.0 - p0.0) * d1.1 - (p1.1 - p0.1) * d1.0) / den;
    let x = (p0.0 + d0.0 * t, p0.1 + d0.1 * t);
    // Near: no farther from the edge than it is long, plus a cell.
    let mid = ((p[k].0 + p[k1].0) / 2.0, (p[k].1 + p[k1].1) / 2.0);
    let len = (p[k1].0 - p[k].0).hypot(p[k1].1 - p[k].1);
    ((x.0 - mid.0).hypot(x.1 - mid.1) <= len + 1.0).then_some(x)
}

/// Two edges of the ring `p` that cross (not neighbours, both of some
/// length): their first corners `i < j` and the crossing point.
fn first_crossing(p: &[(f64, f64)]) -> Option<(usize, usize, (f64, f64))> {
    let n = p.len();
    let edge = |k: usize| (p[k], p[(k + 1) % n]);
    // Edges by their left end, swept left to right.
    let mut order: Vec<usize> = (0..n).filter(|&k| p[k] != p[(k + 1) % n]).collect();
    let left = |k: usize| p[k].0.min(p[(k + 1) % n].0);
    let right = |k: usize| p[k].0.max(p[(k + 1) % n].0);
    order.sort_by(|&a, &b| left(a).total_cmp(&left(b)));
    let cross = |o: (f64, f64), a: (f64, f64), b: (f64, f64)| {
        (a.0 - o.0) * (b.1 - o.1) - (a.1 - o.1) * (b.0 - o.0)
    };
    for (s, &a) in order.iter().enumerate() {
        let (pa, qa) = edge(a);
        let (ylo, yhi) = (pa.1.min(qa.1), pa.1.max(qa.1));
        for &b in &order[s + 1..] {
            if left(b) > right(a) {
                break;
            }
            if b == (a + 1) % n || a == (b + 1) % n {
                continue;
            }
            let (pb, qb) = edge(b);
            if pb.1.max(qb.1) < ylo || pb.1.min(qb.1) > yhi {
                continue;
            }
            let (d1, d2) = (cross(pa, qa, pb), cross(pa, qa, qb));
            let (d3, d4) = (cross(pb, qb, pa), cross(pb, qb, qa));
            if d1 * d2 < 0.0 && d3 * d4 < 0.0 {
                let t = d3 / (d3 - d4);
                let x = (pa.0 + (qa.0 - pa.0) * t, pa.1 + (qa.1 - pa.1) * t);
                return Some((a.min(b), a.max(b), x));
            }
        }
    }
    None
}

/// Closed wall solid: bottom lid on ring 0, top lid on the last ring, sides
/// between consecutive rings (same vertex count). The rings follow a
/// traced outline that bends in and out, so each lid is triangulated as
/// the polygon it is: a fan from one corner would cover every dent twice,
/// once the wrong way round, and the 3-D view would show that as dark
/// flickering streaks across the raft.
fn wall_mesh(rings: &[Vec<Vec3>]) -> Mesh {
    let n = rings[0].len() as u32;
    let mut positions: Vec<[f32; 3]> = Vec::with_capacity(rings.len() * n as usize);
    for r in rings {
        positions.extend(r.iter().map(|p| p.to_f32()));
    }
    // A corner where an untangled fold shrank sits on its neighbours: the
    // run of them is one vertex (the run's first, as the lids use it), and
    // the wall triangles that run closes up to nothing are left out.
    let mut same: Vec<u32> = (0..positions.len() as u32).collect();
    for (l, r) in rings.iter().enumerate() {
        let base = l * n as usize;
        let len = r.len();
        let Some(start) = (0..len).find(|&k| r[k] != r[(k + len - 1) % len]) else {
            continue;
        };
        for step in 1..len {
            let k = (start + step) % len;
            let prev = (k + len - 1) % len;
            if r[k] == r[prev] {
                same[base + k] = same[base + prev];
            }
        }
    }
    let mut triangles = Vec::new();
    let last = (rings.len() as u32 - 1) * n;
    for [a, b, c] in lid(&rings[0]) {
        triangles.push([a, b, c]);
    }
    for [a, b, c] in lid(&rings[rings.len() - 1]) {
        triangles.push([last + a, last + c, last + b]);
    }
    for l in 0..rings.len() - 1 {
        if let Some(face) = flat_band(rings, l) {
            triangles.extend(face);
            continue;
        }
        let (a, b) = (l as u32 * n, (l as u32 + 1) * n);
        for k in 0..n {
            let k1 = (k + 1) % n;
            triangles.push([a + k, b + k, b + k1]);
            triangles.push([a + k, b + k1, a + k1]);
        }
    }
    let triangles: Vec<[u32; 3]> = triangles
        .into_iter()
        .map(|t| t.map(|i| same[i as usize]))
        .filter(|t| t[0] != t[1] && t[1] != t[2] && t[0] != t[2])
        .collect();
    let mut mesh = Mesh::new(positions, triangles);
    if mesh.signed_volume() < 0.0 {
        for t in &mut mesh.triangles {
            t.swap(1, 2);
        }
    }
    mesh
}

/// The flat face between rings `l` and `l + 1` when both lie at one
/// height (the wall's rim on top), as triangles of indices into all the
/// rings, facing up when the rings beside it are lower. Filled as the
/// ring with a hole it is, not ring to ring: where a notch closed over in
/// the outer ring and not yet in the inner one, a strip from ring to ring
/// could lie the wrong way round across it.
fn flat_band(rings: &[Vec<Vec3>], l: usize) -> Option<Vec<[u32; 3]>> {
    let (r0, r1) = (&rings[l], &rings[l + 1]);
    let z = r0[0].z;
    if r0.iter().chain(r1).any(|p| p.z != z) {
        return None;
    }
    let n = r0.len();
    let below = |m: Option<&Vec<Vec3>>| m.is_none_or(|r| r[0].z < z);
    let up = below(l.checked_sub(1).map(|m| &rings[m])) && below(rings.get(l + 2));
    let mut pts: Vec<[f64; 2]> = Vec::with_capacity(2 * n);
    pts.extend(r0.iter().chain(r1).map(|p| [p.x, p.y]));
    // Each ring once around (corners on their neighbour count once),
    // counter-clockwise for the outer, clockwise for the hole.
    let around = |base: usize, r: &[Vec3], ccw: bool| -> Vec<u32> {
        let xy: Vec<(f64, f64)> = r.iter().map(|p| (p.x, p.y)).collect();
        let mut order: Vec<u32> = (0..n)
            .filter(|&k| xy[k] != xy[(k + n - 1) % n])
            .map(|k| (base + k) as u32)
            .collect();
        if (signed_area(&xy) > 0.0) != ccw {
            order.reverse();
        }
        order
    };
    let area = |r: &[Vec3]| signed_area(&r.iter().map(|p| (p.x, p.y)).collect::<Vec<_>>()).abs();
    let (outer, inner) = if area(r0) >= area(r1) {
        (around(0, r0, true), around(n, r1, false))
    } else {
        (around(n, r1, true), around(0, r0, false))
    };
    let base = (l * n) as u32;
    let tris = rs_mesh::triangulate_loops(&pts, &[outer, inner]);
    // Counter-clockwise seen from above faces up; the rings' own way round
    // decides which way the walls face, so follow it as the lids do.
    let clockwise = signed_area(&r0.iter().map(|p| (p.x, p.y)).collect::<Vec<_>>()) < 0.0;
    let flip = up != clockwise;
    Some(
        tris.into_iter()
            .map(|[a, b, c]| {
                let t = if flip { [a, c, b] } else { [a, b, c] };
                t.map(|i| base + i)
            })
            .collect(),
    )
}

/// A ring's flat face seen from above, as triangles of ring indices wound
/// the way the ring runs.
fn lid(ring: &[Vec3]) -> Vec<[u32; 3]> {
    let xy: Vec<(f64, f64)> = ring.iter().map(|p| (p.x, p.y)).collect();
    let clockwise = signed_area(&xy) < 0.0;
    // A corner where an untangled fold shrank sits on its neighbour: the
    // lid uses one of them.
    let n = ring.len();
    let mut order: Vec<u32> = (0..n as u32)
        .filter(|&k| xy[k as usize] != xy[(k as usize + n - 1) % n])
        .collect();
    if clockwise {
        order.reverse();
    }
    let pts: Vec<[f64; 2]> = xy.iter().map(|&(x, y)| [x, y]).collect();
    // Counter-clockwise triangles; turned back to run as the ring does.
    let mut tris = rs_mesh::triangulate_loops(&pts, &[order]);
    if clockwise {
        for t in &mut tris {
            t.swap(1, 2);
        }
    }
    tris
}

#[cfg(test)]
mod tests {
    use super::*;
    use rs_mesh::cuboid;

    fn settings(kind: &str) -> FoundationSettings {
        FoundationSettings {
            kind: kind.into(),
            enabled: true,
            base_support: true,
            size: 1.0,
            angle: 200.0,
            wall: 1.0,
            extra_wall: 1.0,
            scale: 100.0,
            concavity: 10.0,
            precision: 0.5,
            ..Default::default()
        }
    }

    fn closed(m: &Mesh) {
        let r = rs_mesh::analyze(m);
        assert_eq!(
            (r.open_edges, r.non_manifold_edges, r.inconsistent_edges),
            (0, 0, 0),
            "{r:?}"
        );
        assert!(m.signed_volume() > 0.0);
    }

    #[test]
    fn wall_raft_follows_the_footprint() {
        let model = cuboid(Vec3::new(-10.0, -5.0, 5.0), Vec3::new(10.0, 5.0, 15.0));
        let f = settings("vectorielWall");
        let input = RaftInput {
            settings: &f,
            model: &model,
            frame: Mat4::IDENTITY,
            plate_size: [200.0, 120.0],
            feet: &[],
        };
        let raft = build_raft(&input).unwrap();
        closed(&raft);
        let b = raft.bounds();
        // Footprint 20 × 10 mm (to a cell), flaring 2 mm at the rim 2 mm up.
        assert!((b.max.z - 2.0).abs() < 1e-6 && b.min.z.abs() < 1e-6);
        assert!((b.max.x - b.min.x - 24.0).abs() < 0.5, "{b:?}");
        assert!((b.max.y - b.min.y - 14.0).abs() < 0.5, "{b:?}");
        // Slab 1 mm thick flaring 45°: about (20+1)·(10+1) mm², plus the rim.
        let v = raft.signed_volume();
        assert!(v > 20.0 * 10.0 && v < 26.0 * 16.0, "{v}");
    }

    /// Plate area a raft covers: its bottom lid.
    fn plate_area(raft: &Mesh) -> f64 {
        raft.triangles
            .iter()
            .map(|t| t.map(|i| Vec3::from_f32(raft.positions[i as usize])))
            .filter(|p| p.iter().all(|q| q.z.abs() < 1e-4))
            .map(|[a, b, c]| -(b - a).cross(c - a).z / 2.0)
            .sum()
    }

    #[test]
    fn separate_parts_get_separate_rafts() {
        // One model made of two bodies 30 mm apart, lifted on supports, as
        // two parts loaded from one file are.
        // (Centred on the raft's origin, as a model is on its own.)
        let mut model = cuboid(Vec3::new(-45.0, -5.0, 5.0), Vec3::new(-15.0, 5.0, 8.0));
        model.append(&cuboid(
            Vec3::new(15.0, -5.0, 5.0),
            Vec3::new(45.0, 5.0, 8.0),
        ));
        // A foot just past one body's edge, and one standing well apart.
        let feet = [
            (Vec3::new(-47.0, 0.0, 0.0), 2.0),
            (Vec3::new(0.0, 25.0, 0.0), 2.0),
        ];
        for shape in [RaftShape::Wall, RaftShape::Outline] {
            let f = shape.defaults();
            let input = RaftInput {
                settings: &f,
                model: &model,
                frame: Mat4::IDENTITY,
                plate_size: [200.0, 120.0],
                feet: &feet,
            };
            let raft = build_raft(&input).unwrap();
            closed(&raft);
            let parts = rs_mesh::split_parts(&raft);
            // Each body with the foot beside it, and the lone foot.
            assert_eq!(parts.len(), 3, "{shape:?}");
            let mut areas: Vec<f64> = parts.iter().map(plate_area).collect();
            areas.sort_by(f64::total_cmp);
            // The foot's pad: about its disc (grown by the flare for the
            // slab-only shape, which flares toward the plate).
            assert!(areas[0] > 10.0 && areas[0] < 70.0, "{shape:?} {areas:?}");
            // Each body: 30 × 10 mm² (and the foot beside one), up to
            // (30 + 4) × (10 + 4) with the flare; not the plate between.
            for a in &areas[1..] {
                assert!(*a > 290.0 && *a < 520.0, "{shape:?} {areas:?}");
            }
            let total: f64 = areas.iter().sum();
            assert!(total < 1100.0, "{shape:?} {total}");
        }
    }

    #[test]
    fn parts_whose_rafts_would_touch_share_one() {
        // Two bodies 3 mm apart: their 2 mm flares would overlap.
        let mut model = cuboid(Vec3::new(-20.0, -5.0, 5.0), Vec3::new(-1.5, 5.0, 8.0));
        model.append(&cuboid(
            Vec3::new(1.5, -5.0, 5.0),
            Vec3::new(20.0, 5.0, 8.0),
        ));
        let f = RaftShape::Wall.defaults();
        let input = RaftInput {
            settings: &f,
            model: &model,
            frame: Mat4::IDENTITY,
            plate_size: [200.0, 120.0],
            feet: &[],
        };
        let raft = build_raft(&input).unwrap();
        closed(&raft);
        assert_eq!(rs_mesh::split_parts(&raft).len(), 1);
    }

    /// The raft's flat top and bottom each cover the outline once: every
    /// triangle lying flat at `z` faces outward (up on the top, down on
    /// the bottom), so none overlaps another the wrong way round. A
    /// triangle facing the wrong way shares its depth with the one it
    /// overlaps, and the 3-D view drew it dark in flickering streaks.
    fn lids_cover_once(raft: &Mesh, top: f64, what: &str) {
        // Slivers along a straight run of the outline have no area to
        // speak of; rounding to f32 can tip them either way.
        const SLIVER_MM2: f64 = 1e-4;
        let (mut up, mut down, mut wrong) = (0.0, 0.0, 0usize);
        for t in &raft.triangles {
            let [a, b, c] = t.map(|i| Vec3::from_f32(raft.positions[i as usize]));
            let flat = |z: f64| [a, b, c].iter().all(|p| (p.z - z).abs() < 1e-4);
            let area_z = (b - a).cross(c - a).z / 2.0;
            if flat(top) {
                up += area_z;
                wrong += usize::from(area_z < -SLIVER_MM2);
            } else if flat(0.0) {
                down -= area_z;
                wrong += usize::from(area_z > SLIVER_MM2);
            }
        }
        assert_eq!(
            wrong, 0,
            "{what}: lid triangles facing inward (top {up} mm², bottom {down} mm²)"
        );
        assert!(up > 0.0 && down > 0.0, "{what}: {up} {down}");
    }

    #[test]
    fn outline_rafts_lids_face_outward_on_concave_footprints() {
        // A U from above: a notch 16 mm wide and 20 deep.
        let u = rs_mesh::shapes::extrude(
            &[vec![
                [-20.0, -15.0],
                [20.0, -15.0],
                [20.0, 15.0],
                [8.0, 15.0],
                [8.0, -5.0],
                [-8.0, -5.0],
                [-8.0, 15.0],
                [-20.0, 15.0],
            ]],
            10.0,
        );
        // The default outline bends in a little at the notch; a low
        // concavity follows it all the way in.
        for shape in [RaftShape::Wall, RaftShape::Outline] {
            for concavity in [None, Some(1.0)] {
                let mut f = shape.defaults();
                if let Some(c) = concavity {
                    f.concavity = c;
                }
                let raft = build(&f, &u, &[]);
                closed(&raft);
                lids_cover_once(
                    &raft,
                    f.size,
                    &format!("{shape:?} concavity {}", f.concavity),
                );
            }
        }
    }

    /// Surfaces straight below `o`.
    fn hits(bvh: &rs_mesh::Bvh, o: Vec3) -> usize {
        let mut out = Vec::new();
        bvh.ray_hits(o, Vec3::new(0.0, 0.0, -1.0), 100.0, &mut out);
        out.len()
    }

    fn feet() -> Vec<(Vec3, f64)> {
        [
            (-8.0, -4.0),
            (8.0, -4.0),
            (8.0, 4.0),
            (-8.0, 4.0),
            (0.0, 0.0),
            (12.0, 0.0),
        ]
        .map(|(x, y)| (Vec3::new(x, y, 0.0), 0.6))
        .to_vec()
    }

    fn build(f: &FoundationSettings, model: &Mesh, feet: &[(Vec3, f64)]) -> Mesh {
        let input = RaftInput {
            settings: f,
            model,
            frame: Mat4::IDENTITY,
            plate_size: [200.0, 120.0],
            feet,
        };
        build_raft(&input).unwrap()
    }

    #[test]
    fn every_shape_is_closed_and_on_the_plate() {
        let model = cuboid(Vec3::new(-10.0, -5.0, 5.0), Vec3::new(10.0, 5.0, 15.0));
        let feet = feet();
        for shape in RaftShape::ALL {
            let f = shape.defaults();
            assert_eq!(RaftShape::parse(&f.kind), Some(shape));
            let raft = build(&f, &model, &feet);
            closed(&raft);
            let b = raft.bounds();
            assert!(b.min.z.abs() < 1e-5, "{shape:?} {b:?}");
            assert!(b.max.z <= f.size + f.extra_wall + 1e-5, "{shape:?} {b:?}");
        }
        let f = FoundationSettings {
            kind: "spiral".into(),
            ..settings("grid")
        };
        let input = RaftInput {
            settings: &f,
            model: &model,
            frame: Mat4::IDENTITY,
            plate_size: [200.0, 120.0],
            feet: &[],
        };
        assert_eq!(
            build_raft(&input).unwrap_err(),
            RaftError::Unsupported("spiral".into())
        );
    }

    #[test]
    fn rectangle_and_grid_cover_the_box_and_every_foot() {
        let model = cuboid(Vec3::new(-10.0, -5.0, 5.0), Vec3::new(10.0, 5.0, 15.0));
        let feet = feet();
        let rect = build(&RaftShape::Rectangle.defaults(), &model, &feet);
        let b = rect.bounds();
        // x reaches the foot at 12 (+0.6), y the model (±5); flaring
        // 0.5 mm (100% of the 0.5 mm thickness).
        assert!(
            (b.min.x + 10.5).abs() < 1e-4 && (b.max.x - 13.1).abs() < 1e-4,
            "{b:?}"
        );
        assert!((b.max.y - 5.5).abs() < 1e-4, "{b:?}");
        let mut half = RaftShape::Rectangle.defaults();
        half.set_extra_f64("width", 50.0);
        let b2 = build(&half, &model, &feet).bounds();
        assert!(((b2.max.x - b2.min.x) - ((b.max.x - b.min.x - 1.0) / 2.0 + 1.0)).abs() < 1e-4);

        let grid = build(&RaftShape::Grid.defaults(), &model, &feet);
        let g = grid.bounds();
        assert!((g.max.x - 12.6).abs() < 1e-4, "{g:?}");
        // Bars a wall apart each way: about a quarter left open.
        let bvh = rs_mesh::Bvh::build(&grid);
        let (mut open, mut all) = (0, 0);
        for i in 0..100 {
            for j in 0..40 {
                let x = g.min.x + (g.max.x - g.min.x) * (i as f64 + 0.5) / 100.0;
                let y = g.min.y + (g.max.y - g.min.y) * (j as f64 + 0.5) / 40.0;
                all += 1;
                open += usize::from(hits(&bvh, Vec3::new(x, y, 5.0)) == 0);
            }
        }
        assert!(open * 6 > all && open * 3 < all, "{open} of {all} open");
    }

    #[test]
    fn pixels_follow_the_footprint() {
        let model = cuboid(Vec3::new(-10.0, -5.0, 5.0), Vec3::new(10.0, 5.0, 15.0));
        for shape in [RaftShape::Pixels, RaftShape::RoundPixels] {
            let raft = build(&shape.defaults(), &model, &[]);
            let b = raft.bounds();
            // Cells over 20 × 10 mm, each reaching 2 mm (+0.5 flare) out.
            assert!(b.max.x > 11.0 && b.max.x < 13.0, "{shape:?} {b:?}");
            assert!(b.max.y > 6.0 && b.max.y < 8.0, "{shape:?} {b:?}");
        }
        // Dropping every other inner square cell keeps its area covered.
        let f = RaftShape::Pixels.defaults();
        let raft = build(&f, &model, &[]);
        let bvh = rs_mesh::Bvh::build(&raft);
        for x in -9..=9 {
            for y in -4..=4 {
                let o = Vec3::new(x as f64 + 0.25, y as f64 + 0.3, 5.0);
                assert!(hits(&bvh, o) > 0, "hole at {x},{y}");
            }
        }
    }

    #[test]
    fn web_joins_the_feet() {
        let model = cuboid(Vec3::new(-10.0, -5.0, 5.0), Vec3::new(10.0, 5.0, 15.0));
        let raft = build(&RaftShape::Web.defaults(), &model, &feet());
        let b = raft.bounds();
        assert!(b.min.x < -8.0 && b.max.x > 12.0, "{b:?}");
        // Halfway between two feet there is a bar.
        let bvh = rs_mesh::Bvh::build(&raft);
        assert!(hits(&bvh, Vec3::new(0.0, -4.0, 5.0)) > 0);
        assert_eq!(hits(&bvh, Vec3::new(-3.0, 3.0, 5.0)), 0);
    }

    /// A foot standing far from the others still joins them: by the
    /// shortest bar there is, so the raft stays one piece.
    #[test]
    fn web_keeps_a_far_foot_joined() {
        let model = cuboid(Vec3::new(-10.0, -5.0, 5.0), Vec3::new(40.0, 5.0, 15.0));
        let mut feet: Vec<(Vec3, f64)> = Vec::new();
        for i in 0..5 {
            for j in 0..3 {
                feet.push((Vec3::new(i as f64 * 2.0, j as f64 * 2.0, 0.0), 0.5));
            }
        }
        // 30 mm away, past three times the usual 2 mm bar.
        feet.push((Vec3::new(38.0, 2.0, 0.0), 0.5));
        let raft = build(&RaftShape::Web.defaults(), &model, &feet);
        let bvh = rs_mesh::Bvh::build(&raft);
        for x in [12.0, 20.0, 30.0, 36.0] {
            assert!(hits(&bvh, Vec3::new(x, 2.0, 5.0)) > 0, "no bar at x = {x}");
        }
        // Only that one long bar: none from the far foot to a farther corner.
        assert_eq!(hits(&bvh, Vec3::new(20.0, 0.6, 5.0)), 0);
    }

    #[test]
    fn joined_adds_the_fewest_shortest_bars() {
        // Two pairs 1 apart, the pairs 10 and 12 apart: one long bar joins.
        let p: [(f64, f64); 4] = [(0.0, 0.0), (1.0, 0.0), (11.0, 0.0), (12.0, 0.0)];
        let edges = [(0, 1), (2, 3), (1, 2), (0, 3)];
        let len = |&(a, b): &(usize, usize)| (p[a].0 - p[b].0).abs();
        let e = joined(&edges, 4, |e| len(e) < 5.0, len);
        assert_eq!(e, [(0, 1), (2, 3), (1, 2)]);
        // All kept: nothing added.
        assert_eq!(joined(&edges, 4, |_| true, len).len(), 4);
    }

    #[test]
    fn delaunay_of_a_square_and_its_centre() {
        let p = [(0.0, 0.0), (2.0, 0.0), (2.0, 2.0), (0.0, 2.0), (1.0, 1.1)];
        let e = delaunay_edges(&p);
        assert_eq!(e.len(), 8, "{e:?}");
        assert!(!e.contains(&(0, 2)) && !e.contains(&(1, 3)));
        // Points on a line are chained.
        let line = [(0.0, 0.0), (2.0, 2.0), (1.0, 1.0)];
        assert_eq!(delaunay_edges(&line), [(0, 2), (1, 2)]);
        // Scattered points: a triangulation has 3n − 3 − hull edges.
        let mut pts = Vec::new();
        let mut seed = 7u64;
        for _ in 0..60 {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            let x = (seed >> 33) as f64 / (1u64 << 31) as f64 * 50.0;
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            let y = (seed >> 33) as f64 / (1u64 << 31) as f64 * 30.0;
            pts.push((x, y));
        }
        let e = delaunay_edges(&pts);
        // An infinite concavity leaves the convex hull.
        let hull = crate::hull::concave_hull(&pts, f64::INFINITY).len();
        assert_eq!(e.len(), 3 * pts.len() - 3 - hull);
    }

    /// Pairs of edges of `ring` (seen from above) that cross, not counting
    /// neighbours or edges of no length.
    fn crossings(ring: &[Vec3]) -> usize {
        let n = ring.len();
        let p: Vec<(f64, f64)> = ring.iter().map(|v| (v.x, v.y)).collect();
        let cross = |o: (f64, f64), a: (f64, f64), b: (f64, f64)| {
            (a.0 - o.0) * (b.1 - o.1) - (a.1 - o.1) * (b.0 - o.0)
        };
        let mut count = 0;
        for i in 0..n {
            let (a, b) = (p[i], p[(i + 1) % n]);
            if a == b {
                continue;
            }
            for j in i + 2..n {
                if (j + 1) % n == i {
                    continue;
                }
                let (c, d) = (p[j], p[(j + 1) % n]);
                if c == d {
                    continue;
                }
                let (d1, d2) = (cross(a, b, c), cross(a, b, d));
                let (d3, d4) = (cross(c, d, a), cross(c, d, b));
                if d1 * d2 < 0.0 && d3 * d4 < 0.0 {
                    count += 1;
                }
            }
        }
        count
    }

    /// A U seen from above, `notch` mm wide and 20 deep, turned `turn`°.
    fn u_part(notch: f64, turn: f64) -> Mesh {
        let h = notch / 2.0;
        rs_mesh::shapes::extrude(
            &[vec![
                [-20.0, -15.0],
                [20.0, -15.0],
                [20.0, 15.0],
                [h, 15.0],
                [h, -5.0],
                [-h, -5.0],
                [-h, 15.0],
                [-20.0, 15.0],
            ]],
            10.0,
        )
        .transformed(&Mat4::rotation(Vec3::Z, turn.to_radians()))
    }

    /// The raft's sloped edge at the inside corners of a notch: no edge of
    /// any of its rings runs against the outline (an edge that shrank past
    /// nothing and turned round) or crosses another (a loop folded the
    /// wrong way), and every flat face looks the way it should. Notches
    /// wide and narrow, square to the plate and turned, followed loosely
    /// and closely, with and without the wall.
    #[test]
    fn sloped_edge_never_folds_at_inside_corners() {
        for shape in [RaftShape::Wall, RaftShape::Outline] {
            for notch in [16.0, 5.0, 3.0] {
                for turn in [0.0, 25.0] {
                    for concavity in [None, Some(1.0)] {
                        let mut f = shape.defaults();
                        if let Some(c) = concavity {
                            f.concavity = c;
                        }
                        let what = format!(
                            "{shape:?}, notch {notch} mm, turned {turn}°, concavity {}",
                            f.concavity
                        );
                        let model = u_part(notch, turn);
                        let input = RaftInput {
                            settings: &f,
                            model: &model,
                            frame: Mat4::IDENTITY,
                            plate_size: [200.0, 120.0],
                            feet: &[],
                        };
                        let mut parts = outline_parts(&input, &Mat4::IDENTITY, shape).unwrap();
                        assert_eq!(parts.len(), 1, "{what}");
                        let rings = parts.remove(0);
                        // The ring the others are moved from.
                        let outline = if shape == RaftShape::Wall {
                            &rings[0]
                        } else {
                            &rings[1]
                        };
                        for (l, r) in rings.iter().enumerate() {
                            let n = r.len();
                            let back = (0..n)
                                .filter(|&k| {
                                    let e = r[(k + 1) % n] - r[k];
                                    let o = outline[(k + 1) % n] - outline[k];
                                    e.x * o.x + e.y * o.y < 0.0
                                })
                                .count();
                            assert_eq!(back, 0, "{what}: ring {l} has edges running backwards");
                            assert_eq!(crossings(r), 0, "{what}: ring {l} crosses itself");
                        }
                        let raft = wall_mesh(&rings);
                        closed(&raft);
                        lids_cover_once(&raft, f.size, &what);
                        if shape == RaftShape::Wall {
                            lids_cover_once(&raft, f.size + f.extra_wall, &format!("{what}, rim"));
                        }
                    }
                }
            }
        }
    }

    /// Where nothing folds, the sloped edge is a plain bevel: every corner
    /// moved by its bevel vector.
    #[test]
    fn outline_away_from_folds_is_a_plain_bevel() {
        let plain = |o: &[(f64, f64)], amount: f64| -> Vec<(f64, f64)> {
            let n = o.len();
            (0..n)
                .map(|i| {
                    let (dx, dy) = bevel(o[i], o[(i + n - 1) % n], o[(i + 1) % n]);
                    (o[i].0 + dx * amount, o[i].1 + dy * amount)
                })
                .collect()
        };
        // Clockwise: a rectangle, and an L whose inside corner is far wider
        // than the move.
        let rect = [(0.0, 0.0), (0.0, 40.0), (60.0, 40.0), (60.0, 0.0)];
        let l = [
            (0.0, 0.0),
            (0.0, 60.0),
            (30.0, 60.0),
            (30.0, 30.0),
            (60.0, 30.0),
            (60.0, 0.0),
        ];
        for amount in [1.0, 10.0, 20.0] {
            assert_eq!(offset(&rect, amount), plain(&rect, amount));
            assert_eq!(offset(&l, amount), plain(&l, amount));
        }
        // A notch 4 cells wide moved 20: only the corners that fold move
        // elsewhere, and those meet in one point.
        let notch = [
            (0.0, 0.0),
            (0.0, 60.0),
            (28.0, 60.0),
            (28.0, 20.0),
            (32.0, 20.0),
            (32.0, 60.0),
            (60.0, 60.0),
            (60.0, 0.0),
        ];
        let (got, want) = (offset(&notch, 20.0), plain(&notch, 20.0));
        let moved: Vec<(f64, f64)> = got
            .iter()
            .zip(&want)
            .filter(|(g, w)| g != w)
            .map(|(g, _)| *g)
            .collect();
        assert!(!moved.is_empty() && moved.len() <= 4, "{got:?}");
        assert!(moved.iter().all(|&p| p == moved[0]), "{moved:?}");
        assert_eq!(
            got.iter().filter(|p| !moved.contains(p)).count(),
            8 - moved.len()
        );
    }
}
