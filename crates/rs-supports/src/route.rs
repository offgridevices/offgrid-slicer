//! Routing a support added by hand: the rules followed for one click, in
//! three phases.
//!
//! 1. The tip. A tip under 0.5 mm is refused. The tip leans along the
//!    surface normal, but never more than [`RouteConfig::max_tip_angle`]
//!    from straight down. If the contact cone along that has no room, the
//!    tip tries straight down and then turns around its heading in 30°
//!    steps; when none has room for at least 80 % of the tip, the support
//!    becomes a mini onto the model just below.
//! 2. The shaft. From the tip join it drops straight to the plate when it
//!    can. Otherwise it runs diagonally (45° from down along the tip's
//!    heading, then along the tip, then 45° in other headings) to the
//!    nearest point from which it can drop to the plate, and bends there.
//! 3. The model. With no way to the plate, it becomes a mini when the model
//!    is within 5 mm under the tip, else it stands on the model below.

use std::f64::consts::{PI, TAU};

use rs_mesh::{Bvh, Mesh, Vec3};
use rs_scene::support::{BaseSettings, TipSettings};
use rs_scene::{ParametricSupport, SupportSettings};

use crate::place::{support_fits, tip_settings};
use crate::preset::SupportPreset;

const DOWN: Vec3 = Vec3::new(0.0, 0.0, -1.0);
/// A tip lower than this over the plate is refused.
const MIN_TIP_Z: f64 = 0.5;
/// A bend is never lower than this over the plate.
const MIN_BEND_Z: f64 = 1.0;
/// The diagonal shaft is tried in steps of this, from one step out.
const BEND_STEP: f64 = 1.0;
/// Rays around a line in the shaft and foot casts.
const CIRCLE_RAYS: usize = 6;
/// Rays around the rim of a tip's contact cone.
const CONE_RAYS: usize = 5;
/// A mini needs the surface it lands on to face the tip within this.
const MINI_MAX_INCIDENCE_DEG: f64 = 81.0;
/// The last mini tried for a blocked tip reaches this far straight down.
const LAST_MINI_REACH: f64 = 2.0;

/// The limits a hand-added support is routed by; the defaults are the
/// values used for a click.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RouteConfig {
    /// Most the tip leans from straight down (degrees).
    pub max_tip_angle: f64,
    /// Farthest a mini support reaches (mm).
    pub max_mini_length: f64,
    /// Room kept around every cast (mm; never under 0.3).
    pub safe_dist: f64,
    /// Longest diagonal shaft up to 45° from down (mm); it shrinks to 60 %
    /// of this at `max_tip_angle`.
    pub max_mid_length: f64,
    /// A foot stands on the model below as it is when that surface is
    /// within this of level (degrees).
    pub max_ground_angle: f64,
    /// Angle for the short upright foot on a crowded model (degrees).
    pub foot_angle: f64,
    /// Widest gap between the rays around a cast (mm).
    pub ray_spacing: f64,
}

impl Default for RouteConfig {
    fn default() -> Self {
        Self {
            max_tip_angle: 60.0,
            max_mini_length: 5.0,
            safe_dist: 0.5,
            max_mid_length: 25.0,
            max_ground_angle: 20.0,
            foot_angle: 20.0,
            ray_spacing: 1.2,
        }
    }
}

/// How a routed support ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Route {
    /// Straight down from the tip join to the plate.
    Plate,
    /// Diagonally from the tip join, then straight down to the plate.
    Bent,
    /// On the model below, on a foot.
    OnModel,
    /// A mini support onto the model next to the tip.
    Mini,
}

/// Why a click gets no support.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RouteRefusal {
    /// The tip is under 0.5 mm from the plate.
    TipTooLow,
    /// No room for a tip, a shaft to the plate, or a foot on the model.
    NoRoom,
}

/// A routed support and how it ends.
#[derive(Debug, Clone, PartialEq)]
pub struct Routed {
    pub support: ParametricSupport,
    pub route: Route,
}

/// A support for a click at `tip` (world mm) on a surface with outward
/// normal `tip_normal`, routed by the rules in the module docs. `scene` and
/// `bvh` are everything a support may land on. The tip's lean is stored as
/// the support's tip normal with the tip angle 100 (along it). The id is
/// empty for the caller to assign.
pub fn route_support(
    tip: [f64; 3],
    tip_normal: [f64; 3],
    object_id: Option<String>,
    settings: SupportSettings,
    scene: &Mesh,
    bvh: &Bvh,
    cfg: &RouteConfig,
) -> Result<Routed, RouteRefusal> {
    let r = Router {
        mesh: scene,
        bvh,
        safe: cfg.safe_dist.max(0.3),
        cfg,
    };
    let t = Vec3::new(tip[0], tip[1], tip[2]);
    if t.z < MIN_TIP_Z {
        return Err(RouteRefusal::TipTooLow);
    }
    let surface = Vec3::new(tip_normal[0], tip_normal[1], tip_normal[2]).normalized();
    let mut ts = tip_settings(&settings);
    let bs = settings.base.clone().unwrap_or_else(default_base);
    let point_r = ts.point_diameter / 2.0;
    let shaft_r = ts.diameter / 2.0;

    let fits = |s: &ParametricSupport| support_fits(s, bvh, None);

    // 1. The tip.
    let mut lean = lean_limited(surface, cfg.max_tip_angle);
    let follow = r.cone(t, surface, lean, point_r, shaft_r + r.safe, ts.length);
    if follow.inside || follow.nearest <= r.safe + ts.length + shaft_r {
        let shortest = 0.8 * ts.length;
        match r.escape(t, surface, lean, point_r, shaft_r + r.safe, ts.length) {
            Some((dir, room)) if room >= shortest => {
                if room < ts.length {
                    ts.length = shortest;
                }
                lean = dir;
            }
            _ => {
                let below = |c: &&Contact| c.point.z < t.z;
                let nearest_below = follow
                    .contacts
                    .iter()
                    .filter(below)
                    .min_by(|a, b| a.t.total_cmp(&b.t))
                    .copied();
                return [
                    r.mini_contact(t, DOWN, point_r, cfg.max_mini_length),
                    r.mini_contact(t, lean, point_r, cfg.max_mini_length),
                    nearest_below,
                    r.contact(t + DOWN * 0.05, DOWN, LAST_MINI_REACH),
                ]
                .into_iter()
                .flatten()
                .map(|foot| {
                    finish(
                        tip,
                        lean,
                        object_id.clone(),
                        settings.clone(),
                        ts.clone(),
                        Ending::Mini(foot),
                    )
                })
                .find(|routed| fits(&routed.support))
                .ok_or(RouteRefusal::NoRoom);
            }
        }
    }
    let join = t + lean * ts.length;
    // Each ending in turn, the first that keeps out of the model.
    let end = |ending| {
        let routed = finish(
            tip,
            lean,
            object_id.clone(),
            settings.clone(),
            ts.clone(),
            ending,
        );
        fits(&routed.support).then_some(routed)
    };

    // 2. The shaft: straight down, else bent.
    if r.rod_clear(join, DOWN, shaft_r, join.z + 1.0) {
        let height = bs.join_length.min(join.z * 0.25);
        if let Some(routed) = end(Ending::Plate { join, height }) {
            return Ok(routed);
        }
    }
    let join_r = bs.join_diameter / 2.0;
    let toward = aim(heading(lean), 45.0);
    let bend = std::iter::once((toward, reach(toward, cfg)))
        .chain(std::iter::once((lean, reach(lean, cfg))))
        .chain(around(heading(toward), 360.0).map(|h| (aim(h, 45.0), cfg.max_mid_length)))
        .filter_map(|(dir, len)| {
            r.bend_along(join, dir, shaft_r, join_r, len, &|p| {
                end(Ending::Bent(p)).is_some()
            })
        })
        .find_map(|p| end(Ending::Bent(p)));
    if let Some(routed) = bend {
        return Ok(routed);
    }

    // 3. The model.
    if let Some(routed) = r
        .mini_contact(t, DOWN, point_r, cfg.max_mini_length)
        .and_then(|c| end(Ending::Mini(c)))
    {
        return Ok(routed);
    }
    let below = r.probe(join, DOWN, shaft_r + r.safe);
    let foot_gap = bs.join_length;
    if let Some(routed) = r
        .foot_with_room(join, &below, shaft_r, foot_gap, &settings)
        .and_then(|c| end(Ending::Model { at: c, foot: 1.0 }))
    {
        return Ok(routed);
    }
    if let (Some(n), Some(c)) = (below.nearest, below.center)
        && tilt_from_down(-n.normal) < cfg.max_ground_angle
        && below
            .contacts
            .iter()
            .all(|k| k.point.z - c.point.z <= 2.0 * foot_gap)
        && let Some(routed) = end(Ending::Model { at: n, foot: 1.0 })
    {
        return Ok(routed);
    }
    let c = below.center.ok_or(RouteRefusal::NoRoom)?;
    let rise = cfg.foot_angle.to_radians().cos();
    let last = if c.point.z + rise <= join.z {
        let upright = Contact {
            normal: Vec3::Z,
            ..c
        };
        end(Ending::Model {
            at: upright,
            foot: rise,
        })
    } else if c.point.z < join.z {
        end(Ending::Mini(c))
    } else {
        None
    };
    last.ok_or(RouteRefusal::NoRoom)
}

/// `n` (unit), or, when it leans more than `max_deg` from straight down,
/// the direction with its heading that leans exactly `max_deg`.
pub fn lean_limited(n: Vec3, max_deg: f64) -> Vec3 {
    if tilt_from_down(n) <= max_deg {
        n
    } else {
        aim(heading(n), max_deg)
    }
}

/// Degrees between `v` and straight down.
fn tilt_from_down(v: Vec3) -> f64 {
    let len = v.length();
    if len < 1e-12 {
        return 0.0;
    }
    (-v.z / len).clamp(-1.0, 1.0).acos().to_degrees()
}

/// The compass heading of `v` (radians from +X); +X for a vertical `v`.
fn heading(v: Vec3) -> f64 {
    if v.x.abs() < 1e-12 && v.y.abs() < 1e-12 {
        0.0
    } else {
        v.y.atan2(v.x)
    }
}

/// The unit direction with compass `heading` leaning `tilt_deg` from down.
fn aim(heading: f64, tilt_deg: f64) -> Vec3 {
    let (s, c) = tilt_deg.to_radians().sin_cos();
    Vec3::new(s * heading.cos(), s * heading.sin(), -c)
}

/// Headings turned 30°, 60°, … 150° each way from `h` (the + turn first),
/// while the two turns together stay under `span_deg`.
fn around(h: f64, span_deg: f64) -> impl Iterator<Item = f64> {
    (1..=5)
        .map(|k| 30.0 * f64::from(k))
        .take_while(move |a| 2.0 * a < span_deg)
        .flat_map(move |a: f64| [h + a.to_radians(), h - a.to_radians()])
}

/// Farthest the diagonal shaft may run along `dir`: the full length up to
/// 45° from down, 60 % of it at the tip's lean limit, in proportion between.
fn reach(dir: Vec3, cfg: &RouteConfig) -> f64 {
    let full = cfg.max_mid_length;
    if cfg.max_tip_angle <= 45.0 {
        return full;
    }
    let k = (tilt_from_down(dir) - 45.0) / (cfg.max_tip_angle - 45.0);
    (full - 0.4 * full * k).min(full)
}

/// Unit vectors across `d`.
fn across(d: Vec3) -> (Vec3, Vec3) {
    let side = if d.z.abs() < 0.9 { Vec3::Z } else { Vec3::X };
    let u = d.cross(side).normalized();
    (u, d.cross(u))
}

/// `n` unit offsets evenly round `d`.
fn ring(d: Vec3, n: usize) -> impl Iterator<Item = Vec3> {
    let (u, w) = across(d);
    (0..n).map(move |k| {
        let a = TAU * k as f64 / n as f64;
        u * a.cos() + w * a.sin()
    })
}

fn default_base() -> BaseSettings {
    SupportPreset::Medium.settings().base.unwrap_or_default()
}

/// A model surface a ray met: distance along the ray, point, outward
/// normal.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Contact {
    t: f64,
    point: Vec3,
    normal: Vec3,
}

/// What a bundle of parallel rays met.
#[derive(Debug, Default)]
struct Probe {
    /// Some ray started inside the model.
    inside: bool,
    nearest: Option<Contact>,
    center: Option<Contact>,
    contacts: Vec<Contact>,
}

/// What the lines of a contact cone met.
#[derive(Debug, Default)]
struct Cone {
    inside: bool,
    /// Distance from the tip to the nearest contact (∞ for none).
    nearest: f64,
    contacts: Vec<Contact>,
}

struct Router<'a> {
    mesh: &'a Mesh,
    bvh: &'a Bvh,
    cfg: &'a RouteConfig,
    safe: f64,
}

impl Router<'_> {
    /// The first surface along a ray, if it is met from outside within
    /// `len`.
    fn contact(&self, from: Vec3, dir: Vec3, len: f64) -> Option<Contact> {
        let h = self.bvh.ray_cast(from, dir, len)?;
        h.front_face.then(|| Contact {
            t: h.t,
            point: h.point,
            normal: self.mesh.face_normal(h.triangle as usize),
        })
    }

    /// Enough rays round a circle of `radius` that neighbours are at most
    /// the ray spacing apart (at least six).
    fn rays(&self, radius: f64) -> usize {
        let half = self.cfg.ray_spacing / 2.0;
        if radius <= half {
            CIRCLE_RAYS
        } else {
            ((PI / (half / radius).asin()).ceil() as usize).max(CIRCLE_RAYS)
        }
    }

    /// A rod of `radius` from `from` along unit `dir` for `len`: its axis
    /// and lines round it the safe distance out meet no model above the
    /// plate within `len`, and none starts inside the model.
    fn rod_clear(&self, from: Vec3, dir: Vec3, radius: f64, len: f64) -> bool {
        let r = radius + self.safe;
        std::iter::once(Vec3::ZERO)
            .chain(ring(dir, self.rays(r)).map(|o| o * r))
            .all(|o| match self.bvh.ray_cast(from + o, dir, f64::INFINITY) {
                None => true,
                Some(h) => h.front_face && (h.t > len || h.point.z <= 1e-6),
            })
    }

    /// Parallel rays along unit `dir` from `from` and a ring of `radius`
    /// round it.
    fn probe(&self, from: Vec3, dir: Vec3, radius: f64) -> Probe {
        let mut p = Probe::default();
        let offsets = std::iter::once(Vec3::ZERO).chain(ring(dir, CIRCLE_RAYS).map(|o| o * radius));
        for (i, o) in offsets.enumerate() {
            let Some(h) = self.bvh.ray_cast(from + o, dir, f64::INFINITY) else {
                continue;
            };
            if !h.front_face {
                p.inside = true;
                continue;
            }
            let c = Contact {
                t: h.t,
                point: h.point,
                normal: self.mesh.face_normal(h.triangle as usize),
            };
            if i == 0 {
                p.center = Some(c);
            }
            if p.nearest.is_none_or(|n| c.t < n.t) {
                p.nearest = Some(c);
            }
            p.contacts.push(c);
        }
        p
    }

    /// The contact cone of a tip at `tip` on a surface with outward normal
    /// `surface`, along unit `dir`: its axis and lines from a ring of
    /// `contact_r` at the tip to a ring of `far_r` `length` along `dir`,
    /// each followed on until it meets the model. Each line starts just off
    /// the surface; one that cannot (it runs into the surface) or that
    /// starts in the model counts as inside.
    fn cone(
        &self,
        tip: Vec3,
        surface: Vec3,
        dir: Vec3,
        contact_r: f64,
        far_r: f64,
        length: f64,
    ) -> Cone {
        let mut c = Cone {
            nearest: f64::INFINITY,
            ..Cone::default()
        };
        let cos = dir.dot(surface);
        if cos < 0.1 {
            c.inside = true;
            return c;
        }
        let lift = 0.05 + contact_r * (1.0 - cos * cos).sqrt() / cos;
        let lines = std::iter::once((Vec3::ZERO, Vec3::ZERO))
            .chain(ring(dir, CONE_RAYS).map(|o| (o * contact_r, o * far_r)));
        for (near, far) in lines {
            let start = tip + near + dir * lift;
            let to = tip + far + dir * length - start;
            let along = to.normalized();
            let Some(h) = self.bvh.ray_cast(start, along, f64::INFINITY) else {
                continue;
            };
            if !h.front_face {
                c.inside = true;
                continue;
            }
            let k = Contact {
                t: h.t + lift,
                point: h.point,
                normal: self.mesh.face_normal(h.triangle as usize),
            };
            c.nearest = c.nearest.min(k.t);
            c.contacts.push(k);
        }
        c
    }

    /// A blocked tip's way out: its cone straight down, then turned round
    /// the surface's heading in 30° steps (leaning as the tip does, or 45°
    /// for a tip within 30° of down). The first that starts outside the
    /// model, with the room it has.
    fn escape(
        &self,
        tip: Vec3,
        surface: Vec3,
        lean: Vec3,
        contact_r: f64,
        far_r: f64,
        length: f64,
    ) -> Option<(Vec3, f64)> {
        let tilt = match tilt_from_down(lean) {
            a if a < 30.0 => 45.0,
            a => a,
        };
        std::iter::once(DOWN)
            .chain(around(heading(surface), 350.0).map(|h| aim(h, tilt)))
            .find_map(|dir| {
                let c = self.cone(tip, surface, dir, contact_r, far_r, length);
                (!c.inside).then_some((dir, c.nearest))
            })
    }

    /// A mini from `from` along `dir` within `reach`: it lands from outside
    /// on a surface facing back at it within 81°, and rays a ring of twice
    /// `r` round it land no more than `r` above it.
    fn mini_contact(&self, from: Vec3, dir: Vec3, r: f64, reach: f64) -> Option<Contact> {
        let start = from + dir * 0.05;
        let c = self.contact(start, dir, reach)?;
        if (-c.normal).dot(dir) < MINI_MAX_INCIDENCE_DEG.to_radians().cos() {
            return None;
        }
        let flat = ring(dir, CIRCLE_RAYS).all(|o| {
            match self
                .bvh
                .ray_cast(start + o * (2.0 * r), dir, reach + 2.0 * r)
            {
                Some(h) if h.front_face => h.point.z - c.point.z <= r,
                // A ray that misses, or starts in the tip's own surface.
                _ => true,
            }
        });
        flat.then_some(c)
    }

    /// The nearest point along unit `dir` from `join`, in whole steps,
    /// within `limit` and before the model, from which a rod drops clear to
    /// the plate (`near_r` for the first step, `far_r` past it) and the
    /// support bent there `fits` (its base disc too).
    fn bend_along(
        &self,
        join: Vec3,
        dir: Vec3,
        near_r: f64,
        far_r: f64,
        limit: f64,
        fits: &dyn Fn(Vec3) -> bool,
    ) -> Option<Vec3> {
        let mut limit = limit;
        if let Some(c) = self.probe(join, dir, near_r + self.safe).nearest
            && c.t > 0.0
        {
            limit = limit.min(c.t);
        }
        let at = |k: usize| join + dir * (BEND_STEP * k as f64);
        let drops =
            |p: Vec3, r: f64| p.z >= MIN_BEND_Z && self.rod_clear(p, DOWN, r, p.z + 1.0) && fits(p);
        let first = at(1);
        if first.z < MIN_BEND_Z {
            return None;
        }
        if drops(first, near_r) {
            return Some(first);
        }
        // The farthest step within reach that is high enough.
        let mut hi = ((limit - BEND_STEP) / BEND_STEP).floor().max(0.0) as usize;
        while hi > 1 && at(hi).z < MIN_BEND_Z {
            hi -= 1;
        }
        if hi < 2 || !drops(at(hi), far_r) {
            return None;
        }
        // The nearest step that drops clear (step 1 does not).
        let mut lo = 1;
        while hi - lo > 1 {
            let mid = (lo + hi) / 2;
            if drops(at(mid), far_r) {
                hi = mid;
            } else {
                lo = mid;
            }
        }
        Some(at(hi))
    }

    /// The model surface under `join` (from `below`) when the shaft
    /// reaches a foot `gap` off it and the foot's cone has room, trying a
    /// surface the shaft runs into instead once.
    fn foot_with_room(
        &self,
        join: Vec3,
        below: &Probe,
        shaft_r: f64,
        gap: f64,
        settings: &SupportSettings,
    ) -> Option<Contact> {
        if below.inside {
            return None;
        }
        let foot_point_r = settings
            .base_tip
            .as_ref()
            .map_or(0.25, |f| f.point_diameter / 2.0);
        let mut c = below.nearest?;
        for _ in 0..2 {
            let foot = c.point + c.normal * gap;
            if join.z < foot.z {
                return None;
            }
            let to = foot - join;
            let len = to.length();
            let hit = if len > 1e-9 {
                self.probe(join, to / len, shaft_r + self.safe)
                    .nearest
                    .filter(|h| h.t < len)
            } else {
                None
            };
            match hit {
                Some(h) => c = h,
                None => {
                    let cone = self.cone(
                        c.point,
                        c.normal,
                        c.normal,
                        foot_point_r,
                        shaft_r + 0.7,
                        2.0 * gap,
                    );
                    let fits = !cone.inside && cone.nearest > 2.0 * gap + foot_point_r;
                    return fits.then_some(c);
                }
            }
        }
        None
    }
}

enum Ending {
    Plate { join: Vec3, height: f64 },
    Bent(Vec3),
    Model { at: Contact, foot: f64 },
    Mini(Contact),
}

fn finish(
    tip: [f64; 3],
    lean: Vec3,
    object_id: Option<String>,
    mut settings: SupportSettings,
    mut ts: TipSettings,
    ending: Ending,
) -> Routed {
    ts.angle = 100.0;
    settings.tip = Some(ts);
    let mut s = ParametricSupport {
        object_id_tip: object_id.clone(),
        object_id_base: object_id,
        tip,
        tip_normal: [lean.x, lean.y, lean.z],
        base_normal: [0.0, 0.0, 1.0],
        ..Default::default()
    };
    let mut set_join = |height: f64| {
        let mut b = settings.base.clone().unwrap_or_else(default_base);
        b.join_length = height;
        settings.base = Some(b);
    };
    let route = match ending {
        Ending::Plate { join, height } => {
            set_join(height);
            s.base = [join.x, join.y, 0.0];
            Route::Plate
        }
        Ending::Bent(p) => {
            set_join(p.z);
            s.base = [p.x, p.y, 0.0];
            Route::Bent
        }
        Ending::Model { at, foot } => {
            let mut f = settings.base_tip.clone().unwrap_or_else(|| {
                SupportPreset::Medium
                    .settings()
                    .base_tip
                    .unwrap_or_default()
            });
            f.length = foot;
            settings.base_tip = Some(f);
            s.base = [at.point.x, at.point.y, at.point.z];
            s.base_normal = [at.normal.x, at.normal.y, at.normal.z];
            s.base_on_model = true;
            Route::OnModel
        }
        Ending::Mini(at) => {
            s.base = [at.point.x, at.point.y, at.point.z];
            s.base_normal = [at.normal.x, at.normal.y, at.normal.z];
            s.base_on_model = true;
            s.mini = true;
            Route::Mini
        }
    };
    s.settings = Some(settings);
    Routed { support: s, route }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rs_mesh::cuboid;

    fn v(a: [f64; 3]) -> Vec3 {
        Vec3::new(a[0], a[1], a[2])
    }

    fn route(m: &Mesh, tip: [f64; 3], n: [f64; 3]) -> Result<Routed, RouteRefusal> {
        let bvh = Bvh::build(m);
        let s = SupportPreset::Medium.settings();
        route_support(tip, n, None, s, m, &bvh, &RouteConfig::default())
    }

    /// The support as the builder draws it.
    fn axis(s: &ParametricSupport) -> crate::SupportAxis {
        crate::support_axis(s, &crate::BuildOptions::default())
    }

    fn tip_join(s: &ParametricSupport) -> Vec3 {
        axis(s).tip_join
    }

    #[test]
    fn free_overhang_drops_to_the_plate() {
        let m = cuboid(Vec3::new(-10.0, -10.0, 10.0), Vec3::new(10.0, 10.0, 12.0));
        let r = route(&m, [0.0, 0.0, 10.0], [0.0, 0.0, -1.0]).unwrap();
        assert_eq!(r.route, Route::Plate);
        assert_eq!(r.support.tip_normal, [0.0, 0.0, -1.0]);
        assert_eq!(r.support.base, [0.0, 0.0, 0.0]);
        // The base join is the setting or a quarter of the drop, if less.
        let b = r.support.settings.as_ref().unwrap().base.as_ref().unwrap();
        assert!((b.join_length - 0.5).abs() < 1e-9);
    }

    #[test]
    fn a_steep_surface_tilts_the_tip_to_sixty_degrees() {
        // A click on the side of a block floating 10 mm up: the surface faces
        // +X (90° from down); the tip leans 60° from down toward +X.
        let m = cuboid(Vec3::new(-10.0, -10.0, 10.0), Vec3::new(0.0, 10.0, 20.0));
        let r = route(&m, [0.0, 0.0, 15.0], [1.0, 0.0, 0.0]).unwrap();
        let n = v(r.support.tip_normal);
        assert!((tilt_from_down(n) - 60.0).abs() < 1e-9, "{n:?}");
        assert!(n.x > 0.0 && n.y.abs() < 1e-9);
        assert_eq!(r.route, Route::Plate);
        // The builder draws the tip along that lean, full length.
        let j = tip_join(&r.support);
        assert!(
            (j - (Vec3::new(0.0, 0.0, 15.0) + n * 3.0)).length() < 1e-9,
            "{j:?}"
        );
        assert!((r.support.base[0] - j.x).abs() < 1e-9);
    }

    #[test]
    fn a_tip_near_the_plate_is_refused() {
        let m = cuboid(Vec3::new(-5.0, -5.0, 0.3), Vec3::new(5.0, 5.0, 3.0));
        assert_eq!(
            route(&m, [0.0, 0.0, 0.3], [0.0, 0.0, -1.0]),
            Err(RouteRefusal::TipTooLow)
        );
    }

    #[test]
    fn a_shaft_over_a_low_step_bends_past_it_to_the_plate() {
        // A slab 20 mm up over a step 2 mm high and 4 mm wide. The tip at
        // x = 1 cannot drop straight down; the shaft runs 45° toward +X (the
        // heading a straight-down tip gets) past the step's edge,
        // far enough for its base disc, and bends there.
        let mut m = cuboid(Vec3::new(-10.0, -10.0, 20.0), Vec3::new(10.0, 10.0, 22.0));
        m.append(&cuboid(
            Vec3::new(0.0, -10.0, 0.0),
            Vec3::new(4.0, 10.0, 2.0),
        ));
        let r = route(&m, [1.0, 0.0, 20.0], [0.0, 0.0, -1.0]).unwrap();
        assert_eq!(r.route, Route::Bent);
        let b = v(r.support.base);
        let j = tip_join(&r.support);
        // The builder bends the shaft where the router found room.
        let bend = axis(&r.support).base_join;
        assert!((bend.x - b.x).abs() < 1e-9 && bend.z > 1.0, "{bend:?}");
        // The bend is past the step with its 9 mm base disc clear of it,
        // on the 45° line from the tip join, the nearest whole step out.
        let disc = 0.95 * 4.5;
        assert!(b.x - disc >= 4.0, "{b:?}");
        assert!(b.x - disc < 4.0 + 0.71, "the nearest step: {b:?}");
        let d = bend - j;
        assert!((tilt_from_down(d) - 45.0).abs() < 1e-6, "{d:?}");
        assert!((d.length() - d.length().round()).abs() < 1e-9);
        assert_eq!(b.z, 0.0);
        // Over a step too wide to bend past, it stands on the step.
        let mut m = cuboid(Vec3::new(-10.0, -10.0, 10.0), Vec3::new(10.0, 10.0, 12.0));
        m.append(&cuboid(
            Vec3::new(0.0, -10.0, 0.0),
            Vec3::new(4.0, 10.0, 2.0),
        ));
        let r = route(&m, [1.0, 0.0, 10.0], [0.0, 0.0, -1.0]).unwrap();
        assert_eq!(r.route, Route::OnModel);
        assert!((r.support.base[2] - 2.0).abs() < 1e-6);
    }

    #[test]
    fn a_shaft_boxed_in_stands_on_the_model() {
        // A slab 10 mm up over a wide block 4 mm high: no way to the plate
        // within 25 mm, so the support stands on the block on a 1 mm foot.
        let mut m = cuboid(Vec3::new(-10.0, -10.0, 10.0), Vec3::new(10.0, 10.0, 12.0));
        m.append(&cuboid(
            Vec3::new(-40.0, -40.0, 0.0),
            Vec3::new(40.0, 40.0, 4.0),
        ));
        let r = route(&m, [0.0, 0.0, 10.0], [0.0, 0.0, -1.0]).unwrap();
        assert_eq!(r.route, Route::OnModel);
        assert!((r.support.base[2] - 4.0).abs() < 1e-6);
        assert!((v(r.support.base_normal) - Vec3::Z).length() < 1e-9);
        let foot = r.support.settings.unwrap().base_tip.unwrap();
        assert_eq!(foot.length, 1.0);
    }

    #[test]
    fn a_model_just_below_the_tip_takes_a_mini() {
        // A slab 10 mm up over a wide block 6.5 mm high: 3.5 mm under the
        // tip, within a mini's 5 mm.
        let mut m = cuboid(Vec3::new(-10.0, -10.0, 10.0), Vec3::new(10.0, 10.0, 12.0));
        m.append(&cuboid(
            Vec3::new(-40.0, -40.0, 0.0),
            Vec3::new(40.0, 40.0, 6.5),
        ));
        let r = route(&m, [0.0, 0.0, 10.0], [0.0, 0.0, -1.0]).unwrap();
        assert_eq!(r.route, Route::Mini);
        assert!(r.support.mini && r.support.base_on_model);
        assert!((r.support.base[2] - 6.5).abs() < 1e-6);
    }

    #[test]
    fn a_blocked_tip_turns_to_where_it_has_room() {
        // An inner corner: a click on the underside of a ledge right by a
        // wall going down to the plate at x < 0. Its surface faces down and
        // 70° toward the wall (-X), so the tip would lean 60° into it; the
        // cone straight down has room, so the tip points down instead. A
        // straight drop would put its 9 mm base disc into the wall, so the
        // shaft bends away from it first.
        let mut m = cuboid(Vec3::new(-10.0, -10.0, 0.0), Vec3::new(0.0, 10.0, 20.0));
        m.append(&cuboid(
            Vec3::new(0.0, -10.0, 10.0),
            Vec3::new(10.0, 10.0, 12.0),
        ));
        let n = aim(PI, 70.0);
        let r = route(&m, [2.0, 0.0, 10.0], [n.x, n.y, n.z]).unwrap();
        assert_eq!(v(r.support.tip_normal), DOWN);
        assert_eq!(r.route, Route::Bent);
        assert!(r.support.base[0] >= 0.95 * 4.5, "{:?}", r.support.base);
    }

    #[test]
    fn the_diagonal_reach_shrinks_with_the_lean() {
        let cfg = RouteConfig::default();
        assert!((reach(aim(0.0, 30.0), &cfg) - 25.0).abs() < 1e-9);
        assert!((reach(aim(0.0, 45.0), &cfg) - 25.0).abs() < 1e-9);
        assert!((reach(aim(0.0, 60.0), &cfg) - 15.0).abs() < 1e-9);
    }
}
