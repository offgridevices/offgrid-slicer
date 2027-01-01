//! Placing one tip: the fallbacks automatic, painted and recalculated
//! supports share, mini supports, and clearance tests against the model.

use rs_mesh::{Bvh, Mesh, Vec3};
use rs_scene::{ParametricSupport, SupportSettings};

use crate::SupportAxis;
use crate::edge::keep_join_on_plate;
use crate::layers::{Candidate, normal_of};
use crate::preset::{SupportPreset, support_at, tip_join};

/// Most a routed shaft leans from vertical by default, degrees.
pub const DEFAULT_MAX_LEAN_DEG: f64 = 35.0;

/// Longest mini support, mm.
pub const MAX_MINI_LENGTH_MM: f64 = 5.0;

/// Shortest mini support, mm: a narrower gap closes as it prints (ten
/// layers of 0.05 mm), so a mini there is only a blob in a crevice.
pub const MIN_MINI_LENGTH_MM: f64 = 0.5;

/// The tip settings of `settings`, or the default preset's.
pub(crate) fn tip_settings(settings: &SupportSettings) -> rs_scene::support::TipSettings {
    settings
        .tip
        .clone()
        .unwrap_or_else(|| SupportPreset::Medium.settings().tip.unwrap_or_default())
}

/// Blend `n` toward straight down by `(100 − angle) / 100` (the tip's
/// direction, as [`support_at`] and the builder take it).
pub(crate) fn blend_down(n: Vec3, angle: f64) -> Vec3 {
    (n + (-Vec3::Z - n) * ((100.0 - angle) / 100.0)).normalized()
}

/// A support for a tip at `c` ([`place_tip_freely`]), its contact cone
/// kept from leaning out past the edge of a `plate_mm` plate
/// ([`keep_join_on_plate`]).
pub(crate) fn place_tip(
    c: Candidate,
    object_id: Option<String>,
    settings: &SupportSettings,
    model: &Mesh,
    bvh: &Bvh,
    max_lean_deg: Option<f64>,
    plate_mm: Option<[f64; 2]>,
) -> Option<ParametricSupport> {
    place_tip_freely(c, object_id, settings, model, bvh, max_lean_deg, plate_mm)
        .map(|s| keep_join_on_plate(s, model, bvh, max_lean_deg, plate_mm))
}

/// A support for a tip at `c`: its contact cone along the surface normal
/// if that is clear of the model, else straight down, else down tipped 30°
/// in eight directions (on the model below, with its foot straight down
/// when one along the surface there has no room), else a mini support to
/// the model just below (within twice the tip length). `None` when nothing fits. With
/// `max_lean_deg`, a shaft that would stand on the model leans around it
/// to the plate instead when it can ([`route_to_plate`]), its base kept on
/// a `plate_mm` plate when given. One standing on the plate whose shaft or
/// base disc would run into the model leans to where it has room.
pub(crate) fn place_tip_freely(
    c: Candidate,
    object_id: Option<String>,
    settings: &SupportSettings,
    model: &Mesh,
    bvh: &Bvh,
    max_lean_deg: Option<f64>,
    plate_mm: Option<[f64; 2]>,
) -> Option<ParametricSupport> {
    let low;
    let settings = match low_tip(settings, c.point.z) {
        Some(s) => {
            low = s;
            &low
        }
        None => settings,
    };
    let tip = tip_settings(settings);
    let tilted = (0..8).map(|k| {
        let a = std::f64::consts::FRAC_PI_4 * f64::from(k);
        Vec3::new(0.5 * a.cos(), 0.5 * a.sin(), -0.75f64.sqrt())
    });
    let dirs: Vec<Vec3> = [c.normal, -Vec3::Z]
        .into_iter()
        .chain(tilted)
        .filter(|&n| {
            clear_cone(
                bvh,
                c.point,
                blend_down(n, tip.angle),
                tip.length,
                tip.diameter / 2.0,
            )
        })
        .collect();
    let fits = |s: &ParametricSupport| support_fits(s, bvh, plate_mm);
    let at = |n: Vec3| {
        support_at(
            [c.point.x, c.point.y, c.point.z],
            [n.x, n.y, n.z],
            object_id.clone(),
            settings.clone(),
            model,
            bvh,
        )
    };
    if let Some(&first) = dirs.first() {
        let s = at(first);
        if s.base_on_model {
            // Standing on the model: lean around it from this tip
            // direction, or from the next ones that fit.
            if let Some(lean) = max_lean_deg
                && let Some(routed) = dirs.iter().find_map(|&n| {
                    let s = ParametricSupport {
                        tip_normal: [n.x, n.y, n.z],
                        ..s.clone()
                    };
                    route_to_plate(&s, bvh, lean, plate_mm)
                })
            {
                return Some(routed);
            }
        } else if fits(&s) {
            return Some(s);
        } else if let Some(routed) = route_to_plate(
            &s,
            bvh,
            max_lean_deg.unwrap_or(DEFAULT_MAX_LEAN_DEG),
            plate_mm,
        ) {
            // On the plate, but its drop only just missed a model: its
            // shaft or base disc would print into it. Lean it to where it
            // has room, even with leaning off, since standing there spoils
            // the model.
            return Some(routed);
        }
    }
    // Standing as it falls from any tip direction with room: on the plate,
    // or on the model below with room for its foot.
    if let Some(s) = dirs.iter().map(|&n| at(n)).find(|s| fits(s)) {
        return Some(s);
    }
    // On the model below in a narrow place, where a foot along a sloping
    // floor runs into a wall: its foot straight down instead.
    if let Some(s) = dirs
        .iter()
        .map(|&n| at(n))
        .filter(|s| s.base_on_model)
        .map(|s| ParametricSupport {
            base_normal: [0.0, 0.0, 1.0],
            ..s
        })
        .find(|s| fits(s))
    {
        return Some(s);
    }
    // Too close to the model below for a shaft and foot, or no way down
    // clear of it: a mini onto the model just below.
    let n = c.normal;
    mini_support_at(
        [c.point.x, c.point.y, c.point.z],
        [n.x, n.y, n.z],
        object_id,
        settings.clone(),
        model,
        bvh,
        (2.0 * tip.length).min(MAX_MINI_LENGTH_MM),
    )
    .filter(|s| fits(s))
}

/// `s` as the builder draws it keeps out of the model in `bvh` (whose
/// inside is told by winding, so overlapping shells count as one solid):
/// its contact cone past the contact, its shaft (axis and skin), its foot
/// short of the surface it stands on, and a plate base's disc, which
/// stays on a `plate_mm` plate. A shaft that runs upward (contact cone and
/// foot folded over each other) or a cone rising from its tip does not
/// fit either; nor one that [`passes_through`] the model (a join ball
/// sunk into the slope a foot stands on, say). Braces are checked along
/// their length, minis from end to end (and are at least
/// [`MIN_MINI_LENGTH_MM`] long).
pub fn support_fits(s: &ParametricSupport, bvh: &Bvh, plate_mm: Option<[f64; 2]>) -> bool {
    /// Left unchecked next to a contact with the model, mm.
    const CONTACT_MM: f64 = 0.4;
    let settings = s
        .settings
        .clone()
        .unwrap_or_else(|| SupportPreset::Medium.settings());
    let options = crate::BuildOptions {
        fallback: settings.clone(),
        ..crate::BuildOptions::default()
    };
    let a = crate::support_axis(s, &options);
    let mut hits = Vec::new();
    let mut inside = |p: Vec3| p.z > 0.02 && bvh.contains(p, &mut hits);
    if s.parent_tip_id.is_some() {
        return !along(a.base, a.tip, 0.0, 0.0).any(&mut inside);
    }
    if s.mini {
        return (a.tip - a.base).length() >= MIN_MINI_LENGTH_MM
            && !along(a.tip, a.base, CONTACT_MM, CONTACT_MM).any(&mut inside);
    }
    let cone = a.tip_join - a.tip;
    if a.tip_join.z < a.base_join.z - 0.05 || (cone.length() > 1e-6 && cone.normalized().z > 0.2) {
        return false;
    }
    let foot = if s.base_on_model { CONTACT_MM } else { 0.0 };
    let axis = along(a.tip, a.tip_join, CONTACT_MM, 0.0)
        .chain(along(a.tip_join, a.base_join, 0.0, 0.0))
        .chain(along(a.base_join, a.base, 0.0, foot));
    let r = 0.45 * a.shaft_diameter_top.min(a.shaft_diameter_bottom);
    let d = a.tip_join - a.base_join;
    let (u, w) = if d.length() > 1e-9 {
        let d = d.normalized();
        let side = if d.z.abs() < 0.9 { Vec3::Z } else { Vec3::X };
        let u = d.cross(side).normalized();
        (u, d.cross(u))
    } else {
        (Vec3::X, Vec3::Y)
    };
    let skin = along(a.base_join, a.tip_join, 0.3, 0.3)
        .flat_map(|p| [p + u * r, p - u * r, p + w * r, p - w * r]);
    if axis.chain(skin).any(&mut inside) {
        return false;
    }
    // Its joins and the rest of its skin, as the check before printing
    // finds them.
    let mesh = crate::build_support_mesh(s, &options);
    if passes_through(&mesh, Some(&a), &Contact::of(s, &settings), bvh) {
        return false;
    }
    if s.base_on_model || s.parent_base_id.is_some() {
        return true;
    }
    let b = settings
        .base
        .clone()
        .or(SupportPreset::Medium.settings().base)
        .unwrap_or_default();
    let disc_r = b.diameter / 2.0;
    if let Some([w, h]) = plate_mm
        && (a.base.x.abs() + disc_r > w / 2.0 + 1e-6 || a.base.y.abs() + disc_r > h / 2.0 + 1e-6)
    {
        return false;
    }
    // The disc's centre and three rings out to its rim, 24 points each
    // (a corner of the model poking in between them is under 0.15 mm in).
    let z = (b.length / 2.0).max(0.03);
    let centre = Vec3::new(a.base.x, a.base.y, z);
    let rings = [0.4, 0.75, 1.0].into_iter().flat_map(|f| {
        (0..24).map(move |k| {
            let t = std::f64::consts::TAU * f64::from(k) / 24.0;
            centre + Vec3::new(f * disc_r * t.cos(), f * disc_r * t.sin(), 0.0)
        })
    });
    !std::iter::once(centre).chain(rings).any(&mut inside)
}

/// Where a support is meant to touch the model: around its tip, and
/// around its base when it stands on a model.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Contact {
    pub tip: Vec3,
    /// The base, when it stands on a model.
    pub base: Option<Vec3>,
    /// How far from the tip, and from a base on a model, the support may
    /// touch the model, mm: the tip's (or foot's) length and 0.5 mm, and
    /// at the tip no less than the shaft is wide there (a tip cut short
    /// under a model low over the plate fuses its join with the model).
    pub tip_reach: f64,
    pub base_reach: f64,
}

impl Contact {
    /// Where support `s`, shaped by `settings`, touches the model.
    pub fn of(s: &ParametricSupport, settings: &SupportSettings) -> Self {
        Self {
            tip: Vec3::new(s.tip[0], s.tip[1], s.tip[2]),
            base: s
                .base_on_model
                .then(|| Vec3::new(s.base[0], s.base[1], s.base[2])),
            tip_reach: settings
                .tip
                .as_ref()
                .map_or(3.5, |t| (t.length + 0.5).max(t.diameter)),
            base_reach: settings.base_tip.as_ref().map_or(3.0, |t| t.length) + 0.5,
        }
    }

    /// Whether `q` is away from where the support touches the model.
    pub fn away(&self, q: Vec3) -> bool {
        (q - self.tip).length() > self.tip_reach
            && self.base.is_none_or(|b| (q - b).length() > self.base_reach)
    }
}

/// How far apart points along a shaft are checked by [`passes_through`],
/// mm: less than the thinnest wall worth noticing.
pub const AXIS_STEP_MM: f64 = 0.5;

/// The points of a support built as `mesh` with joints `axis` that
/// [`passes_through`] checks: the corners of the mesh (`true`), and
/// points along the axis [`AXIS_STEP_MM`] apart (`false`), as a shaft
/// crossing a model has no corner inside it.
pub fn body_points<'a>(
    mesh: &'a Mesh,
    axis: Option<&SupportAxis>,
) -> impl Iterator<Item = (bool, Vec3)> + 'a {
    let corners = mesh
        .positions
        .iter()
        .map(|&[x, y, z]| (true, Vec3::new(f64::from(x), f64::from(y), f64::from(z))));
    let along = axis.copied().into_iter().flat_map(|a| {
        [(a.tip_join, a.base_join), (a.base_join, a.base)]
            .into_iter()
            .flat_map(|(from, to)| {
                let n = ((to - from).length() / AXIS_STEP_MM).ceil().max(1.0) as usize;
                (0..=n).map(move |k| (false, from.lerp(to, k as f64 / n as f64)))
            })
    });
    corners.chain(along)
}

/// Whether a support built as `mesh` with joints `axis`, touching the
/// model at `contact`, passes through the model in `bvh`: one of its
/// [`body_points`] away from the contact and off the plate is inside it.
/// The one test of a support through the model: the app's check before
/// printing asks it of every support, and [`support_fits`] of every
/// support it places.
pub fn passes_through(
    mesh: &Mesh,
    axis: Option<&SupportAxis>,
    contact: &Contact,
    bvh: &Bvh,
) -> bool {
    let mut hits = Vec::new();
    body_points(mesh, axis)
        .any(|(_, q)| contact.away(q) && q.z > 0.05 && bvh.contains(q, &mut hits))
}

/// Points 0.2 mm apart from `a` to `b`, leaving out `skip_a` at `a` and
/// `skip_b` at `b`.
fn along(a: Vec3, b: Vec3, skip_a: f64, skip_b: f64) -> impl Iterator<Item = Vec3> {
    let d = b - a;
    let len = d.length();
    let span = len - skip_a - skip_b;
    let n = if span > 0.0 {
        (span / 0.2).ceil() as usize
    } else {
        0
    };
    let dir = if len > 1e-12 { d / len } else { Vec3::ZERO };
    (0..=n)
        .filter(move |_| span > 0.0)
        .map(move |k| a + dir * (skip_a + span * k as f64 / n.max(1) as f64))
}

/// Shortest a tip is cut to near the plate, mm.
const MIN_LOW_TIP_MM: f64 = 0.2;

/// `settings` made to fit a tip `height` mm over the plate, when its own
/// would end too low: the support keeps its plate join under its tip
/// rather than end as a squashed or upturned cone. The tip is cut to leave
/// room for the base and plate join (and 0.3 mm of shaft), narrowed so its
/// wide end stays above the plate, and the plate join made no wider than
/// the room under the tip join. `None` when the tip fits.
fn low_tip(settings: &SupportSettings, height: f64) -> Option<SupportSettings> {
    let mut tip = tip_settings(settings);
    let mut b = settings
        .base
        .clone()
        .or(SupportPreset::Medium.settings().base)
        .unwrap_or_default();
    let join_d = b.join_diameter.min(height);
    let below = b.length.max(join_d / 2.0) + 0.1;
    let room = (height - below - 0.3).max(MIN_LOW_TIP_MM);
    let end = height - tip.length;
    let folds = end < b.join_diameter / 2.0 + 0.05 || end < tip.diameter / 2.0 + 0.1;
    if tip.length <= room && !folds {
        return None;
    }
    tip.length = tip.length.min(room);
    let end = height - tip.length;
    tip.diameter = tip.diameter.min(2.0 * (end - 0.1)).max(0.2);
    tip.point_diameter = tip.point_diameter.min(tip.diameter);
    b.join_diameter = b.join_diameter.min(2.0 * (end - 0.05)).max(0.2);
    Some(SupportSettings {
        tip: Some(tip),
        base: Some(b),
        ..settings.clone()
    })
}

/// `s` (whose straight drop lands on the model) with its shaft leaning
/// from the tip join down to the plate, clear of the model, so it leaves
/// no mark on it. Leans of 5°, 10°, … up to `max_lean_deg` from vertical
/// are tried, smallest first, each in 16 directions starting toward the
/// plate's centre; the shaft, the plate join and the base disc all need
/// room (with a 0.2 mm margin), and with `plate_mm` (the plate's size,
/// centred on x = y = 0) the disc stays on the plate. `None` when no lean
/// fits.
pub fn route_to_plate(
    s: &ParametricSupport,
    bvh: &Bvh,
    max_lean_deg: f64,
    plate_mm: Option<[f64; 2]>,
) -> Option<ParametricSupport> {
    const DIRECTIONS: usize = 16;
    let fit = PlateFit::of(s, plate_mm)?;
    // Toward the centre first, then either side of it in turn.
    let inward = (-fit.join.y).atan2(-fit.join.x);
    let turns = (0..DIRECTIONS as i32).map(|k| if k % 2 == 0 { k / 2 } else { -(k + 1) / 2 });
    let max = max_lean_deg.clamp(0.0, 80.0);
    let mut leans: Vec<f64> = (1..)
        .map(|k| 5.0 * f64::from(k))
        .take_while(|&d| d < max)
        .collect();
    leans.push(max);
    for lean in leans {
        let reach = fit.drop() * lean.to_radians().tan();
        for k in turns.clone() {
            let a = inward + std::f64::consts::TAU * f64::from(k) / DIRECTIONS as f64;
            let (x, y) = (fit.join.x + reach * a.cos(), fit.join.y + reach * a.sin());
            if fit.clear(bvh, x, y) {
                let stood = fit.stand(s, x, y);
                if support_fits(&stood, bvh, plate_mm) {
                    return Some(stood);
                }
            }
        }
    }
    None
}

/// Where a support's shaft can come down to the plate: its tip join, the
/// builder's plate join height, the room the shaft, join and base disc
/// need (with a 0.2 mm margin), and the plate's size when known.
pub(crate) struct PlateFit {
    pub(crate) join: Vec3,
    plate_mm: Option<[f64; 2]>,
    foot: f64,
    shaft_r: f64,
    join_r: f64,
    disc_r: f64,
    disc_h: f64,
}

impl PlateFit {
    pub(crate) fn of(s: &ParametricSupport, plate_mm: Option<[f64; 2]>) -> Option<Self> {
        const MARGIN: f64 = 0.2;
        let settings = s.settings.clone().unwrap_or_default();
        let fallback = SupportPreset::Medium.settings();
        let ts = tip_settings(&settings);
        let b = settings.base.clone().or(fallback.base).unwrap_or_default();
        let tip = Vec3::new(s.tip[0], s.tip[1], s.tip[2]);
        let n = Vec3::new(s.tip_normal[0], s.tip_normal[1], s.tip_normal[2]).normalized();
        let join = tip_join(tip, n, &ts);
        // The builder's plate join: this tall, then the shaft.
        let foot = join.z.min(b.join_length).max(b.join_diameter / 2.0);
        (join.z - foot > 0.0).then_some(Self {
            join,
            plate_mm,
            foot,
            shaft_r: ts.diameter.max(b.join_diameter) / 2.0 + MARGIN,
            join_r: b.join_diameter / 2.0 + MARGIN,
            disc_r: b.diameter / 2.0 + MARGIN,
            disc_h: b.length + MARGIN,
        })
    }

    /// Height the shaft falls from the tip join to the plate join, mm.
    pub(crate) fn drop(&self) -> f64 {
        self.join.z - self.foot
    }

    /// A base at (x, y) on the plate has room.
    pub(crate) fn clear(&self, bvh: &Bvh, x: f64, y: f64) -> bool {
        let on_plate = self.plate_mm.is_none_or(|[w, h]| {
            x.abs() + self.disc_r <= w / 2.0 && y.abs() + self.disc_r <= h / 2.0
        });
        if !on_plate {
            return false;
        }
        let base = Vec3::new(x, y, 0.0);
        let base_join = Vec3::new(x, y, self.foot);
        // The disc's centre and rim: nothing above within the disc's
        // height, and not inside the model (told by winding, so a face
        // buried where two shells overlap is not taken for the outside).
        let mut hits = Vec::new();
        let disc_clear = std::iter::once((0.0, 0.0))
            .chain((0..16).map(|j| {
                let t = std::f64::consts::TAU * f64::from(j) / 16.0;
                (self.disc_r * t.cos(), self.disc_r * t.sin())
            }))
            .all(|(ox, oy)| {
                let p = Vec3::new(x + ox, y + oy, 0.01);
                bvh.ray_cast(p, Vec3::Z, f64::INFINITY)
                    .is_none_or(|h| h.t > self.disc_h)
                    && !bvh.contains(p, &mut hits)
            });
        disc_clear
            && clear_rod(bvh, base + Vec3::Z * 0.01, base_join, self.join_r)
            && clear_rod(bvh, base_join, self.join, self.shaft_r)
    }

    /// `s` standing at (x, y) on the plate.
    pub(crate) fn stand(&self, s: &ParametricSupport, x: f64, y: f64) -> ParametricSupport {
        ParametricSupport {
            base: [x, y, 0.0],
            base_normal: [0.0, 0.0, 1.0],
            base_on_model: false,
            ..s.clone()
        }
    }
}

/// A mini support ("support to support"/model-to-model mini): a
/// short support from `tip` straight down onto the model surface within
/// `reach` mm (minis are capped at [`MAX_MINI_LENGTH_MM`]). Its base
/// stands on the model (`base_on_model`, `mini`); the builder draws it as
/// one short cone aimed at the foot. `None` when no model surface faces up
/// within reach. The id is empty for the caller to assign.
pub fn mini_support_at(
    tip: [f64; 3],
    tip_normal: [f64; 3],
    object_id: Option<String>,
    settings: SupportSettings,
    model: &Mesh,
    bvh: &Bvh,
    reach: f64,
) -> Option<ParametricSupport> {
    let p = Vec3::new(tip[0], tip[1], tip[2]);
    let hit = bvh
        .ray_cast(p - Vec3::Z * 0.05, -Vec3::Z, reach)
        .filter(|h| h.front_face)?;
    let n = normal_of(model, hit.triangle);
    Some(ParametricSupport {
        object_id_tip: object_id.clone(),
        object_id_base: object_id,
        tip,
        tip_normal,
        base: [hit.point.x, hit.point.y, hit.point.z],
        base_normal: [n.x, n.y, n.z],
        base_on_model: true,
        mini: true,
        settings: Some(settings),
        ..Default::default()
    })
}

/// Thinnest gap a mini support crosses under an island, mm: one layer
/// joins on its own.
pub const MIN_GAP_MINI_MM: f64 = 0.05;

/// A mini support under an island too close above the model for anything
/// else: across a gap thinner than [`MIN_MINI_LENGTH_MM`] (and at least
/// [`MIN_GAP_MINI_MM`]) straight down to the model. Without it the island
/// starts on the vat film, a gap that thin does not close as the island
/// prints, and the island is lost. `None` when no surface facing up is that
/// close below, or the way down crosses the model.
pub(crate) fn gap_mini_at(
    c: Candidate,
    object_id: Option<String>,
    settings: &SupportSettings,
    model: &Mesh,
    bvh: &Bvh,
) -> Option<ParametricSupport> {
    let n = c.normal;
    let s = mini_support_at(
        [c.point.x, c.point.y, c.point.z],
        [n.x, n.y, n.z],
        object_id,
        settings.clone(),
        model,
        bvh,
        MIN_MINI_LENGTH_MM,
    )?;
    let v = |p: [f64; 3]| Vec3::new(p[0], p[1], p[2]);
    let (tip, base) = (v(s.tip), v(s.base));
    let gap = (tip - base).length();
    let mid = (tip + base) * 0.5;
    (gap >= MIN_GAP_MINI_MM && !bvh.contains(mid, &mut Vec::new())).then_some(s)
}

/// A tip's contact cone from `p` along `dir` for `length`, widening to
/// `radius`, stays out of the model: it starts just off the surface
/// outside the model (a cone wholly inside crosses no face), and its axis
/// and four lines from its point to its rim cross nothing.
pub(crate) fn clear_cone(bvh: &Bvh, p: Vec3, dir: Vec3, length: f64, radius: f64) -> bool {
    let start = p + dir * 0.05;
    if inside(bvh, start) {
        return false;
    }
    let side = if dir.z.abs() < 0.9 { Vec3::Z } else { Vec3::X };
    let u = dir.cross(side).normalized();
    let w = dir.cross(u);
    [Vec3::ZERO, u, -u, w, -w].into_iter().all(|o| {
        let to = p + dir * length + o * radius - start;
        let len = to.length();
        bvh.ray_cast(start, to / len, len).is_none()
    })
}

/// Whether `p` lies inside the model. A point inside a closed model has
/// the model below it; one with nothing below it down to the plate is
/// outside, even where a scanned mesh with gaps in its surface lets the
/// ray of [`Bvh::contains`] slip through and count it in.
fn inside(bvh: &Bvh, p: Vec3) -> bool {
    bvh.contains(p, &mut Vec::new()) && bvh.hit_below(p).is_some()
}

/// A rod of `radius` from `a` to `b` misses the model: its axis and four
/// lines on its surface (a simplified circle ray cast).
pub(crate) fn clear_rod(bvh: &Bvh, a: Vec3, b: Vec3, radius: f64) -> bool {
    let d = b - a;
    let len = d.length();
    if len < 1e-9 {
        return true;
    }
    let dir = d / len;
    let side = if dir.z.abs() < 0.9 { Vec3::Z } else { Vec3::X };
    let u = dir.cross(side).normalized();
    let w = dir.cross(u);
    [Vec3::ZERO, u, -u, w, -w]
        .into_iter()
        .all(|o| bvh.ray_cast(a + o * radius, dir, len).is_none())
}

#[cfg(test)]
mod tests {
    use super::*;
    use rs_mesh::cuboid;

    /// A stray wall of a scan, its face turned away, makes the spot under
    /// a roof beside it look inside the model to a single ray; with
    /// nothing below it the spot is outside and a tip fits there.
    #[test]
    fn a_stray_wall_does_not_put_the_spot_under_a_roof_inside_the_model() {
        let mut model = cuboid(Vec3::new(0.0, 0.0, 10.0), Vec3::new(4.0, 4.0, 11.0));
        let base = model.positions.len() as u32;
        model.positions.extend([
            [8.0, -5.0, 0.0],
            [8.0, 5.0, 0.0],
            [8.0, 5.0, 20.0],
            [8.0, -5.0, 20.0],
        ]);
        // Facing +x, so a ray along +x meets its back.
        model.triangles.push([base, base + 1, base + 2]);
        model.triangles.push([base, base + 2, base + 3]);
        let bvh = Bvh::build(&model);
        let under = Vec3::new(2.0, 2.0, 9.9);
        assert!(bvh.contains(under, &mut Vec::new()));
        assert!(!inside(&bvh, under));
        assert!(inside(&bvh, Vec3::new(2.0, 2.0, 10.5)));
        assert!(clear_cone(
            &bvh,
            Vec3::new(2.0, 2.0, 10.0),
            -Vec3::Z,
            3.0,
            0.65
        ));
    }

    /// A slot 2.6 mm wide running along x, its ceiling 5.45 mm over a
    /// floor that slopes up 50° across it: too far for a mini, and a
    /// foot along the sloping floor runs into the slot's wall.
    #[test]
    fn a_support_in_a_narrow_slot_stands_on_its_floor_with_its_foot_straight_down() {
        let outer = vec![[-6.0, 0.0], [6.0, 0.0], [6.0, 22.0], [-6.0, 22.0]];
        let rise = 2.6 * 50f64.to_radians().tan();
        let slot = vec![[-1.3, 10.0], [1.3, 10.0 + rise], [1.3, 17.0], [-1.3, 17.0]];
        let mut m = rs_mesh::shapes::extrude(&[outer, slot], 20.0);
        m.transform(&rs_mesh::Mat4::rotation(
            Vec3::X,
            std::f64::consts::FRAC_PI_2,
        ));
        m.transform(&rs_mesh::Mat4::rotation(
            Vec3::Z,
            std::f64::consts::FRAC_PI_2,
        ));
        let bvh = Bvh::build(&m);
        let c = Candidate::on_surface(Vec3::new(10.0, 0.0, 17.0), -Vec3::Z);
        let settings = SupportPreset::Medium.settings();
        let s = place_tip(c, None, &settings, &m, &bvh, None, None).expect("a support fits");
        assert!(!s.mini && s.base_on_model, "{s:?}");
        assert_eq!(s.base_normal, [0.0, 0.0, 1.0]);
        assert!(
            (s.base[2] - (10.0 + rise / 2.0)).abs() < 0.05,
            "{:?}",
            s.base
        );
        assert!(support_fits(&s, &bvh, None));
    }

    #[test]
    fn mini_lands_on_the_model_below() {
        let mut m = cuboid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(10.0, 10.0, 4.0));
        m.append(&cuboid(Vec3::new(2.0, 2.0, 6.0), Vec3::new(6.0, 6.0, 8.0)));
        let bvh = Bvh::build(&m);
        let s = SupportPreset::Medium.settings();
        let mini = mini_support_at(
            [4.0, 4.0, 6.0],
            [0.0, 0.0, -1.0],
            Some("o".into()),
            s.clone(),
            &m,
            &bvh,
            MAX_MINI_LENGTH_MM,
        )
        .unwrap();
        assert!(mini.mini && mini.base_on_model);
        assert_eq!(mini.base, [4.0, 4.0, 4.0]);
        assert_eq!(mini.base_normal, [0.0, 0.0, 1.0]);
        let r = rs_mesh::analyze(&crate::build_support_mesh(&mini, &Default::default()));
        assert_eq!(
            (r.open_edges, r.non_manifold_edges, r.inconsistent_edges),
            (0, 0, 0)
        );
        // Out of reach, or nothing below: none.
        assert!(
            mini_support_at(
                [4.0, 4.0, 6.0],
                [0.0, 0.0, -1.0],
                None,
                s.clone(),
                &m,
                &bvh,
                1.5
            )
            .is_none()
        );
        assert!(
            mini_support_at([20.0, 4.0, 6.0], [0.0, 0.0, -1.0], None, s, &m, &bvh, 5.0).is_none()
        );
    }

    /// A Heavy support standing on a block, its foot's join ball (1.5 mm
    /// round, 4 mm up) grazed by thin fins either side that miss its axis
    /// and the skin of its shaft: the check before printing finds the
    /// ball inside the model, so the support does not fit. (On a rack's
    /// bars P left three such supports the check then flagged.)
    #[test]
    fn a_join_ball_sunk_into_the_model_does_not_fit() {
        let fins = |x0: f64, x1: f64| cuboid(Vec3::new(x0, -0.3, 8.9), Vec3::new(x1, 0.3, 9.2));
        let mut m = cuboid(Vec3::new(-10.0, -10.0, 0.0), Vec3::new(10.0, 10.0, 4.0));
        let bare = m.clone();
        m.append(&fins(0.9, 1.25));
        m.append(&fins(-1.25, -0.9));
        let settings = SupportPreset::Heavy.settings();
        let support = |m: &Mesh| {
            let bvh = Bvh::build(m);
            let s = support_at(
                [0.0, 0.0, 20.0],
                [0.0, 0.0, -1.0],
                None,
                settings.clone(),
                m,
                &bvh,
            );
            (s, bvh)
        };
        let (clear, bvh) = support(&bare);
        assert!(clear.base_on_model && support_fits(&clear, &bvh, None));

        let (grazed, bvh) = support(&m);
        assert!(grazed.base_on_model && (grazed.base[2] - 4.0).abs() < 1e-9);
        let options = crate::BuildOptions::default();
        let mesh = crate::build_support_mesh(&grazed, &options);
        let axis = crate::support_axis(&grazed, &options);
        assert!(passes_through(
            &mesh,
            Some(&axis),
            &Contact::of(&grazed, &settings),
            &bvh
        ));
        assert!(!support_fits(&grazed, &bvh, None));
    }

    /// A slab 20 mm up with a block under its +X half.
    fn slab_over_block() -> Mesh {
        let mut m = cuboid(Vec3::new(-10.0, -10.0, 20.0), Vec3::new(10.0, 10.0, 22.0));
        m.append(&cuboid(
            Vec3::new(0.0, -10.0, 0.0),
            Vec3::new(10.0, 10.0, 4.0),
        ));
        m
    }

    fn down_at(point: Vec3) -> Candidate {
        Candidate {
            point,
            normal: -Vec3::Z,
            down: 1.0,
        }
    }

    #[test]
    fn a_blocked_support_leans_around_the_model_to_the_plate() {
        let m = slab_over_block();
        let bvh = Bvh::build(&m);
        let s = SupportPreset::Medium.settings();
        let c = down_at(Vec3::new(5.0, 0.0, 20.0));

        let standing = place_tip(c, None, &s, &m, &bvh, None, None).unwrap();
        assert!(standing.base_on_model);
        assert!((standing.base[2] - 4.0).abs() < 1e-9);

        let leaning = place_tip(c, None, &s, &m, &bvh, Some(DEFAULT_MAX_LEAN_DEG), None).unwrap();
        assert!(!leaning.base_on_model);
        assert_eq!(leaning.base[2], 0.0);
        assert_eq!(leaning.tip, standing.tip);
        let axis = crate::support_axis(&leaning, &crate::BuildOptions::default());
        // Leans no more than allowed, and the shaft and base miss the block.
        let shaft = axis.tip_join - axis.base_join;
        let lean = (shaft.x.hypot(shaft.y) / shaft.z).atan().to_degrees();
        assert!(
            lean > 0.0 && lean <= DEFAULT_MAX_LEAN_DEG + 1e-9,
            "lean {lean}"
        );
        assert!(clear_rod(&bvh, axis.base_join, axis.tip_join, 0.3));
        let b = s.base.clone().unwrap();
        let (x, y, r) = (leaning.base[0], leaning.base[1], b.diameter / 2.0);
        let outside_block = x + r < 0.0 || x - r > 10.0 || y.abs() - r > 10.0;
        assert!(outside_block, "base {:?}", leaning.base);

        // Too little lean allowed: it stands on the block as before.
        let stiff = place_tip(c, None, &s, &m, &bvh, Some(10.0), None).unwrap();
        assert_eq!(stiff, standing);
    }

    /// Leaning goes toward the plate's centre first, and never puts a
    /// base off the plate.
    #[test]
    fn leaning_keeps_the_base_on_the_plate() {
        let m = slab_over_block();
        let bvh = Bvh::build(&m);
        let s = SupportPreset::Medium.settings();
        let c = down_at(Vec3::new(5.0, 0.0, 20.0));
        let lean = Some(DEFAULT_MAX_LEAN_DEG);
        // From x = 5 the centre lies straight along -X.
        let inward = place_tip(c, None, &s, &m, &bvh, lean, None).unwrap();
        assert!(
            inward.base[0] < 0.0 && inward.base[1].abs() < 1e-9,
            "{:?}",
            inward.base
        );

        // The block reaches the plate's -X edge: the only way down is +X,
        // past the block, which a 24 mm plate has no room for.
        let mut m = cuboid(Vec3::new(-10.0, -10.0, 20.0), Vec3::new(10.0, 10.0, 22.0));
        m.append(&cuboid(
            Vec3::new(-12.0, -12.0, 0.0),
            Vec3::new(8.0, 12.0, 4.0),
        ));
        let bvh = Bvh::build(&m);
        let c = down_at(Vec3::new(6.0, 0.0, 20.0));
        let free = place_tip(c, None, &s, &m, &bvh, lean, None).unwrap();
        assert!(!free.base_on_model && free.base[0] > 8.0, "{:?}", free.base);
        let small = place_tip(c, None, &s, &m, &bvh, lean, Some([24.0, 24.0])).unwrap();
        assert!(small.base_on_model, "{:?}", small.base);
        let big = place_tip(c, None, &s, &m, &bvh, lean, Some([60.0, 60.0])).unwrap();
        assert_eq!(big, free);
    }

    /// A tip on a face buried where two parts overlap: its cone lies
    /// wholly inside the other part and crosses no face, yet is not clear.
    #[test]
    fn a_cone_inside_the_model_is_not_clear() {
        let mut m = cuboid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(10.0, 10.0, 20.0));
        m.append(&cuboid(
            Vec3::new(-10.0, 0.0, 8.0),
            Vec3::new(20.0, 10.0, 10.0),
        ));
        let bvh = Bvh::build(&m);
        let down = -Vec3::Z;
        assert!(!clear_cone(&bvh, Vec3::new(5.0, 5.0, 8.0), down, 3.0, 0.5));
        assert!(clear_cone(&bvh, Vec3::new(-5.0, 5.0, 8.0), down, 3.0, 0.5));
    }

    /// A slit thinner than the tip's cone lets a bare line through, not
    /// the cone.
    #[test]
    fn a_cone_needs_room_for_its_width() {
        let mut m = cuboid(Vec3::new(-5.0, -5.0, 0.0), Vec3::new(-0.15, 5.0, 4.0));
        m.append(&cuboid(
            Vec3::new(0.15, -5.0, 0.0),
            Vec3::new(5.0, 5.0, 4.0),
        ));
        let bvh = Bvh::build(&m);
        let (p, down) = (Vec3::new(0.0, 0.0, 6.0), -Vec3::Z);
        assert!(clear_cone(&bvh, p, down, 3.0, 0.0));
        assert!(!clear_cone(&bvh, p, down, 3.0, 0.5));
        assert!(clear_cone(&bvh, p, down, 1.5, 0.5));
    }

    /// A tip just beside a block drops past it, but its shaft and base
    /// disc would print into the block: it leans clear, even with leaning
    /// off.
    #[test]
    fn a_support_grazing_a_model_leans_clear_of_it() {
        let mut m = cuboid(Vec3::new(-10.0, -10.0, 20.0), Vec3::new(10.0, 10.0, 22.0));
        m.append(&cuboid(
            Vec3::new(0.0, -10.0, 0.0),
            Vec3::new(10.0, 10.0, 10.0),
        ));
        let bvh = Bvh::build(&m);
        let s = SupportPreset::Medium.settings();
        let c = down_at(Vec3::new(-0.1, 0.0, 20.0));
        for lean in [None, Some(DEFAULT_MAX_LEAN_DEG)] {
            let p = place_tip(c, None, &s, &m, &bvh, lean, None).unwrap();
            assert!(!p.base_on_model, "{lean:?}");
            let axis = crate::support_axis(&p, &crate::BuildOptions::default());
            assert!(
                clear_rod(&bvh, axis.base_join, axis.tip_join, 0.65),
                "{lean:?}"
            );
            let r = s.base.as_ref().unwrap().diameter / 2.0;
            assert!(p.base[0] + r < 0.0, "{lean:?}: base {:?}", p.base);
        }
    }

    #[test]
    fn a_free_support_is_left_straight() {
        let m = slab_over_block();
        let bvh = Bvh::build(&m);
        let s = SupportPreset::Medium.settings();
        let c = down_at(Vec3::new(-5.0, 0.0, 20.0));
        assert_eq!(
            place_tip(c, None, &s, &m, &bvh, Some(DEFAULT_MAX_LEAN_DEG), None),
            place_tip(c, None, &s, &m, &bvh, None, None)
        );
    }
}
