//! How well a set of supports holds a model: the numbers a person (or a
//! test, or auto-orient) can judge a support layout by.
//!
//! * **Islands left**: the model and its supports are sliced together and
//!   searched for regions printing in mid-air ([`crate::find_islands`]).
//! * **Uncovered places**: every place automatic supports would put a tip
//!   (island starts and overhangs flatter than the angle, see
//!   [`crate::auto_supports`]) that has no support tip within the reach
//!   the spacing gives it. Places automatic supports leave out on purpose
//!   (drain holes, sealed cavities, faces buried inside the model, the
//!   model's own foot on the plate) are not counted.
//! * **Contact area**: the summed area of every tip's contact point, the
//!   marks left on the model once the supports are cut off.
//! * **Peel load**: as each layer is pulled off the vat film, the film
//!   pulls on that layer's cross-section. The pull on each piece of the
//!   model is carried by the tips holding that piece (every tip under the
//!   part of the model it is joined to so far, through the layers below).
//!   [`Quality::worst_tip_load`] is the largest share of that pull per
//!   unit of contact area anywhere in the print, as a fraction of what a
//!   contact point holds: above 1, tips there are likely to tear off.
//!   The film pulls straight down; a tip leaning off vertical takes that
//!   pull partly sideways, bending its cone ([`bending_share`]), so it
//!   holds less than a straight one with the same contact point.
//!   It compares layouts and orientations; the absolute numbers are
//!   estimates (see [`QualityOptions::peel_kpa`]). A piece the film pulls
//!   on that no tip holds at all has no such share: it is
//!   [`Quality::unheld`], and it will come off its supports.

use rayon::prelude::*;
use rs_mesh::{Bvh, Mesh, Vec3};
use rs_scene::ParametricSupport;

use crate::auto::{AutoSupportOptions, Exclusions, PlateContact, find_candidates};
use crate::build::{BuildOptions, SupportBuilder};
use crate::layers::{Candidate, Cells, IslandStart, LayerStack, SpatialHash};
use crate::place::tip_settings;
use crate::{Island, IslandOptions, find_islands};

/// How [`assess`] measures.
#[derive(Debug, Clone, PartialEq)]
pub struct QualityOptions {
    /// What needs support, as automatic supports see it (overhang angle,
    /// spacing, gap, scan step, drain holes, …).
    pub auto: AutoSupportOptions,
    /// How far, as a share of the spacing automatic supports use there, a
    /// place needing support may be from the nearest tip and still count
    /// as held.
    pub reach_share: f64,
    /// Pull of the vat film on each layer as it is peeled off, kPa
    /// (= mN per mm²).
    pub peel_kpa: f64,
    /// What a tip's contact point holds before it tears, MPa (= N per mm²
    /// of contact).
    pub tip_mpa: f64,
    /// Layer step of the peel scan, mm (coarser than printing is enough).
    pub peel_layer_mm: f64,
    /// Grid cell of the peel scan, mm.
    pub peel_cell_mm: f64,
    /// Slice the model with its supports to find islands left in mid-air
    /// and measure the supports' resin. Off where slicing finds them anyway
    /// (the app's check after placing supports), which leaves
    /// [`Quality::islands_left`], `specks_left` and `resin_mm3` at 0.
    pub islands: bool,
    /// After automatic placement ([`crate::auto_supports_checked`]), give
    /// whatever this check still finds unheld a tip of its own. Off where
    /// the check compares layouts as placed (scoring orientations).
    pub repair: bool,
}

impl Default for QualityOptions {
    fn default() -> Self {
        Self::for_auto(AutoSupportOptions::default())
    }
}

impl QualityOptions {
    /// Measuring supports placed with `auto`.
    /// Tips hold as the resin does ([`AutoSupportOptions::tip_hold`]).
    pub fn for_auto(auto: AutoSupportOptions) -> Self {
        let tip_mpa = TIP_MPA * auto.tip_hold;
        Self {
            auto,
            reach_share: 1.0,
            peel_kpa: PEEL_KPA,
            tip_mpa,
            peel_layer_mm: 0.1,
            peel_cell_mm: 0.2,
            islands: true,
            repair: true,
        }
    }
}

/// Pull of the vat film per area of the layer being peeled, kPa: the top
/// of the 12–19 kPa measured on tuned FEP films in consumer printers
/// (academic tests with large areas or fast lifts reach 44–97 kPa). An
/// estimate for comparing layouts, not a measurement of any one printer.
pub const PEEL_KPA: f64 = 19.0;

/// What a contact point holds, MPa (N per mm² of contact): about 20 MPa
/// for freshly printed (green) resin, cut by a safety factor of 4 for
/// thin, briefly exposed tips. An estimate: no measured pull-off force
/// of a support tip is published.
pub const TIP_MPA: f64 = 5.0;

/// Longest island one tip with a contact point of `contact_mm2` holds,
/// mm: PrusaSlicer's fit to its own print tests (about 1.65 mm for a
/// 0.4 mm contact, 1.85 mm for 0.5 mm).
pub fn one_tip_holds_mm(contact_mm2: f64) -> f64 {
    2.9 * contact_mm2 + 1.3
}

/// Longest island two tips hold, mm (PrusaSlicer's print tests, 0.4 mm
/// contacts); longer ones are held by tips spaced as for overhangs.
pub const TWO_TIPS_HOLD_MM: f64 = 6.5;

/// Pieces smaller than this hold no weight worth weighing, mm²
/// (PrusaSlicer leaves islands under 0.2 mm across unsupported).
pub const SPECK_MM2: f64 = 0.13;

/// One place needing support with no tip in reach.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Uncovered {
    pub point: [f64; 3],
    /// An island's start (else an overhang).
    pub island: bool,
    /// Distance to the nearest tip, mm (`f64::INFINITY` when none is near).
    pub nearest_mm: f64,
}

/// An island longer than its tips hold.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ShortIsland {
    /// Where it starts (its tip's place).
    pub point: [f64; 3],
    /// Its length in its first layer, mm (see `IslandStart::length_mm`).
    pub length_mm: f64,
    /// Tips under it.
    pub tips: usize,
}

/// Where tips carry the most peel load.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct TipLoad {
    /// Load as a share of what the tips there hold (above 1: likely to
    /// tear).
    pub ratio: f64,
    /// Pull on that piece of the model, N.
    pub force_n: f64,
    /// Tips holding it.
    pub tips: usize,
    /// Height of the layer, mm, and the piece's centre there.
    pub at: [f64; 3],
}

/// A piece of the model the film pulls on with no tip holding it (not on
/// the plate, and no speck): it comes away with the film.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Unheld {
    /// Height of the layer it is first pulled in, mm, and its centre there.
    pub at: [f64; 3],
    /// Its cross-section there, mm², and the film's pull on it, N.
    pub area_mm2: f64,
    pub force_n: f64,
}

/// What [`assess`] found.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Quality {
    /// Supports holding the model (not braces).
    pub supports: usize,
    /// Of those, standing on the model (they leave marks there too).
    pub on_model: usize,
    /// Braces between supports.
    pub braces: usize,
    /// Summed area of the tips' contact points, mm².
    pub contact_mm2: f64,
    /// Resin in the supports, mm³.
    pub resin_mm3: f64,
    /// Regions of the model and supports printing in mid-air, and their
    /// summed area, mm² (specks aside).
    pub islands_left: usize,
    pub islands_left_mm2: f64,
    /// Those regions: where each starts.
    pub islands_left_at: Vec<Island>,
    /// Specks printing in mid-air: regions under [`SPECK_MM2`], too small
    /// to weigh on anything (PrusaSlicer leaves them unsupported).
    pub specks_left: usize,
    /// Places needing support, and those with no tip in reach.
    pub places: usize,
    pub uncovered: Vec<Uncovered>,
    /// Islands too long for the tips under them: one contact point holds
    /// an island only so long ([`one_tip_holds_mm`]), two up to
    /// [`TWO_TIPS_HOLD_MM`].
    pub short_of_tips: Vec<ShortIsland>,
    /// Largest cross-section of the model, mm², and the film's pull on it,
    /// N.
    pub peak_area_mm2: f64,
    pub peak_peel_n: f64,
    /// The film's largest pull on a layer's parts held by tips (not on the
    /// plate), N.
    pub peak_held_peel_n: f64,
    /// Where tips carry the most load for their contact area (of the
    /// pieces some tip holds; a finite ratio).
    pub worst_tip_load: TipLoad,
    /// The contact points of the tips holding that piece.
    pub worst_held_by: Vec<[f64; 3]>,
    /// Pieces no tip holds, lowest first, each once.
    pub unheld: Vec<Unheld>,
    /// Layers (of the peel scan, [`QualityOptions::peel_layer_mm`] apart)
    /// in which some piece pulls harder than its tips hold.
    pub overloaded_layers: usize,
}

impl Quality {
    /// Every island held, every place needing support in reach of a tip
    /// and no tip loaded past what it holds.
    pub fn sound(&self) -> bool {
        self.islands_left == 0
            && self.uncovered.is_empty()
            && self.short_of_tips.is_empty()
            && self.overloaded_layers == 0
            && self.unheld.is_empty()
    }
}

/// A support holds the model with its tip (a brace's tip is on another
/// support).
fn holds_model(s: &ParametricSupport) -> bool {
    s.parent_tip_id.is_none()
}

/// Measure how well `supports` (world mm, as placed for `model`) hold
/// `model`. `build` gives the shapes of supports without settings of
/// their own.
pub fn assess(
    model: &Mesh,
    bvh: &Bvh,
    supports: &[ParametricSupport],
    build: &BuildOptions,
    opts: &QualityOptions,
) -> Quality {
    let (islands, overhangs, _) = find_candidates(model, bvh, &opts.auto, &|| false);
    measure(model, bvh, supports, build, opts, &islands, &overhangs)
}

/// [`assess`] with the places needing support already found (`islands`
/// and `overhangs`, as [`find_candidates`] gives them for `opts.auto`).
pub(crate) fn measure(
    model: &Mesh,
    bvh: &Bvh,
    supports: &[ParametricSupport],
    build: &BuildOptions,
    opts: &QualityOptions,
    islands: &[IslandStart],
    overhangs: &[Candidate],
) -> Quality {
    measure_with(
        model, bvh, supports, build, opts, islands, overhangs, None, None,
    )
}

/// A part of the model the film pulls on harder than its tips hold, at
/// the layer of the peel scan where that is worst.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Overload {
    /// The film's pull over what the part's tips hold there.
    pub ratio: f64,
    /// The pull on the part there and what its tips hold, N.
    pub force_n: f64,
    pub holds_n: f64,
    /// That layer and the part's cells there, on the scan's grid
    /// ([`LayerStack::new`] with [`QualityOptions::peel_layer_mm`] and
    /// [`QualityOptions::peel_cell_mm`]).
    pub layer: usize,
    pub cells: Vec<usize>,
    /// The part's number in the scan (pieces joined so far share it).
    root: u32,
}

/// [`measure`], with the parts loaded past what their tips hold, worst
/// first, measured on `stack` (the model's peel scan, see [`Overload`]).
#[allow(clippy::too_many_arguments)]
pub(crate) fn measure_overloads(
    model: &Mesh,
    bvh: &Bvh,
    supports: &[ParametricSupport],
    build: &BuildOptions,
    opts: &QualityOptions,
    islands: &[IslandStart],
    overhangs: &[Candidate],
    stack: &LayerStack,
) -> (Quality, Vec<Overload>) {
    let mut overloads = Vec::new();
    let q = measure_with(
        model,
        bvh,
        supports,
        build,
        opts,
        islands,
        overhangs,
        None,
        Some((stack, &mut overloads)),
    );
    (q, overloads)
}

/// Where a tip's part would be loaded most without it (see `peel`).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct Worst {
    /// The film's pull over what the part's other tips hold there.
    pub load: f64,
    /// The layer and the part there (its number in that layer's scan):
    /// tips with the same are under the same part at the same layer.
    pub piece: (usize, u32),
    /// The pull on the part there, what all its tips hold and what this
    /// one holds, N.
    pub force_n: f64,
    pub holds_n: f64,
    pub own_n: f64,
}

/// [`measure`], with `without` as `peel` fills it, for the supports
/// holding the model in their order.
#[allow(clippy::too_many_arguments)]
fn measure_with(
    model: &Mesh,
    bvh: &Bvh,
    supports: &[ParametricSupport],
    build: &BuildOptions,
    opts: &QualityOptions,
    islands: &[IslandStart],
    overhangs: &[Candidate],
    without: Option<&mut [Worst]>,
    overloads: Option<(&LayerStack, &mut Vec<Overload>)>,
) -> Quality {
    let mut q = Quality::default();
    let holding: Vec<&ParametricSupport> = supports.iter().filter(|s| holds_model(s)).collect();
    q.supports = holding.len();
    q.on_model = holding.iter().filter(|s| s.stands_on_model()).count();
    q.braces = supports.len() - holding.len();
    let contact = |s: &ParametricSupport| {
        let settings = s.settings.as_ref().unwrap_or(&build.fallback);
        let d = tip_settings(settings).point_diameter.max(0.0);
        std::f64::consts::PI * d * d / 4.0
    };
    q.contact_mm2 = holding.iter().map(|s| contact(s)).sum();
    // What each tip holds against the film's straight pull, N.
    let holds = |s: &ParametricSupport| {
        let settings = s.settings.as_ref().unwrap_or(&build.fallback);
        opts.tip_mpa * contact(s) / bending_share(s, settings)
    };

    if opts.islands {
        let built = SupportBuilder::new(supports, build).combined_mesh();
        q.resin_mm3 = built.signed_volume().abs();
        let mut all = model.clone();
        all.append(&built);
        let all_bvh = Bvh::build(&all);
        let left = find_islands(&all, &all_bvh, &IslandOptions::default());
        let (specks, left): (Vec<&Island>, Vec<&Island>) =
            left.iter().partition(|i| i.area_mm2 < SPECK_MM2);
        q.specks_left = specks.len();
        q.islands_left = left.len();
        q.islands_left_mm2 = left.iter().map(|i| i.area_mm2).sum();
        q.islands_left_at = left.iter().map(|i| **i).collect();
    }

    coverage(model, bvh, &holding, opts, islands, overhangs, &mut q);
    match overloads {
        Some((stack, out)) => peel(
            model,
            stack,
            islands,
            &holding,
            &holds,
            opts,
            &mut q,
            without,
            Some(out),
        ),
        None => {
            if let Some(stack) =
                LayerStack::new(model, opts.peel_layer_mm, opts.peel_cell_mm, &|| false)
            {
                peel(
                    model, &stack, islands, &holding, &holds, opts, &mut q, without, None,
                );
            }
        }
    }
    q
}

/// How much the model needs each tip, with every tip in place: see
/// [`tip_needs`].
pub(crate) struct TipNeeds {
    /// Per support, 0–1; `None` for one holding no tip of its own (a
    /// brace).
    pub need: Vec<Option<f64>>,
    /// Per place needing support: the tips in its reach, nearest first,
    /// with their distance (`usize::MAX` for a tip placed by hand), and
    /// that reach, mm.
    pub places: Vec<(Vec<(usize, f64)>, f64)>,
    /// Islands too long for one tip, with two or more under them: those
    /// tips (two must stay).
    pub pairs: Vec<Vec<usize>>,
    /// Per support holding the model: where its part would be loaded most
    /// without it.
    pub worst: Vec<Option<Worst>>,
    /// The check of the whole layout (islands left in mid-air not
    /// sliced, whatever `opts.islands` says).
    pub quality: Quality,
}

/// How much the model needs each tip of `supports` (placed for `model`
/// as automatic placement with `opts.auto` places them; `island` says
/// which hold an island's lowest point), 0–1, worked out from what this
/// check measures, with every tip in place: how close to what the check
/// allows the model would come without it. The largest of:
///
/// * **Island**: 1 for an island's lowest point; without its tip it
///   starts on the vat film. 1 too for each of the only two tips under an
///   island too long for one ([`Quality::short_of_tips`]).
/// * **Reach**: for the places needing support this tip is the nearest
///   tip to, how far the next nearest stands, as a share of the reach
///   [`Quality::uncovered`] allows there: 1 where none would be in reach.
/// * **Film pull**: the worst load the tip's part would put on its other
///   tips without it (the film's pull over what they hold, as
///   [`Quality::worst_tip_load`] measures it), as a share of the load
///   tips are planned to carry (1 over
///   [`crate::LoadBudget::strength_margin`]): 1 where the others would
///   carry more, or the tip is its part's only one.
#[allow(clippy::too_many_arguments)]
pub(crate) fn tip_needs(
    model: &Mesh,
    bvh: &Bvh,
    supports: &[ParametricSupport],
    island: &[bool],
    build: &BuildOptions,
    opts: &QualityOptions,
    islands: &[IslandStart],
    overhangs: &[Candidate],
) -> TipNeeds {
    let mut opts = opts.clone();
    opts.islands = false;
    let holding: Vec<usize> = (0..supports.len())
        .filter(|&i| holds_model(&supports[i]))
        .collect();
    let mut without = vec![Worst::default(); holding.len()];
    let quality = measure_with(
        model,
        bvh,
        supports,
        build,
        &opts,
        islands,
        overhangs,
        Some(&mut without),
        None,
    );
    let a = &opts.auto;
    let margin = a
        .budget
        .map_or(crate::LoadBudget::default().strength_margin, |b| {
            b.strength_margin
        })
        .max(1.0);
    let mut need: Vec<Option<f64>> = vec![None; supports.len()];
    let mut worst: Vec<Option<Worst>> = vec![None; supports.len()];
    for (k, &i) in holding.iter().enumerate() {
        worst[i] = (without[k].holds_n > 0.0).then_some(without[k]);
        let pull = (without[k].load * margin).min(1.0);
        let island = island.get(i).copied().unwrap_or(false);
        need[i] = Some(if island { 1.0 } else { pull.max(0.0) });
    }
    let raise = |i: usize, n: f64, need: &mut [Option<f64>]| {
        if let Some(m) = &mut need[i] {
            *m = m.max(n.min(1.0));
        }
    };
    // Places in reach of each tip, as `coverage` reaches them.
    let foot = PlateContact::of(model);
    let len = tip_settings(&a.settings).length;
    let held = |p: Vec3| p.z < len && foot.holds(p, a.overhang_angle_deg, len);
    let share = a.flat_share.map_or(1.0, |s| s.clamp(0.2, 2.0)).max(1.0);
    let budget_reach = a.budget.map_or(1.0, |b| b.reach.max(1.0));
    let cell = (2.0 * a.spacing_mm * share * budget_reach * opts.reach_share)
        .max(a.min_tip_spacing_mm)
        .max(0.5);
    let key = |p: Vec3| {
        (
            (p.x / cell).floor() as i64,
            (p.y / cell).floor() as i64,
            (p.z / cell).floor() as i64,
        )
    };
    let mut grid: std::collections::HashMap<(i64, i64, i64), Vec<usize>> =
        std::collections::HashMap::new();
    let tip = |s: &ParametricSupport| Vec3::new(s.tip[0], s.tip[1], s.tip[2]);
    for &i in &holding {
        grid.entry(key(tip(&supports[i]))).or_default().push(i);
    }
    let by_hand: Vec<Vec3> = a
        .held_tips
        .iter()
        .map(|&[x, y, z]| Vec3::new(x, y, z))
        .collect();
    let mut places = Vec::new();
    let all = islands
        .iter()
        .map(|i| (i.tip, true))
        .chain(overhangs.iter().map(|c| (*c, false)));
    for (c, is_island) in all {
        if held(c.point) {
            continue;
        }
        let reach = if is_island {
            a.min_tip_spacing_mm.max(0.5)
        } else {
            a.spacing_mm * share * budget_reach / c.down.max(0.5)
        } * opts.reach_share
            + 1e-6;
        let r = (reach / cell).ceil() as i64;
        let (x, y, z) = key(c.point);
        let mut near: Vec<(usize, f64)> = Vec::new();
        for dx in -r..=r {
            for dy in -r..=r {
                for dz in -r..=r {
                    if let Some(at) = grid.get(&(x + dx, y + dy, z + dz)) {
                        near.extend(at.iter().filter_map(|&i| {
                            let d = (tip(&supports[i]) - c.point).length();
                            (d <= reach).then_some((i, d))
                        }));
                    }
                }
            }
        }
        near.extend(by_hand.iter().filter_map(|&p| {
            let d = (p - c.point).length();
            (d <= reach).then_some((usize::MAX, d))
        }));
        if near.is_empty() {
            continue;
        }
        near.sort_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0)));
        if near[0].0 != usize::MAX {
            let next = near.get(1).map_or(reach, |n| n.1);
            raise(near[0].0, next / reach, &mut need);
        }
        places.push((near, reach));
    }
    // Islands too long for one tip, as `coverage` counts their tips.
    let island_tip = a.island_settings.as_ref().unwrap_or(&a.settings);
    let d = tip_settings(island_tip).point_diameter.max(0.0);
    let one = one_tip_holds_mm(std::f64::consts::PI * d * d / 4.0);
    let mut pairs = Vec::new();
    for i in islands {
        let length = i.length_mm();
        if held(i.tip.point) || length <= one || length > TWO_TIPS_HOLD_MM {
            continue;
        }
        let near: Vec<usize> = holding
            .iter()
            .copied()
            .filter(|&k| (tip(&supports[k]) - i.tip.point).length() <= length / 2.0 + 0.5)
            .collect();
        if near.len() < 2 {
            continue;
        }
        if near.len() == 2 {
            for &k in &near {
                raise(k, 1.0, &mut need);
            }
        }
        pairs.push(near);
    }
    TipNeeds {
        need,
        places,
        pairs,
        worst,
        quality,
    }
}

/// Places needing support with no tip in reach.
fn coverage(
    model: &Mesh,
    bvh: &Bvh,
    holding: &[&ParametricSupport],
    opts: &QualityOptions,
    islands: &[IslandStart],
    overhangs: &[Candidate],
    q: &mut Quality,
) {
    let a = &opts.auto;
    let foot = PlateContact::of(model);
    let len = tip_settings(&a.settings).length;
    let held = |p: Vec3| p.z < len && foot.holds(p, a.overhang_angle_deg, len);
    let exclusions = Exclusions::new(model, bvh, a);
    let share = a.flat_share.map_or(1.0, |s| s.clamp(0.2, 2.0)).max(1.0);
    // Overhang tips counted by load stand up to this share of the
    // spacing apart.
    let budget_reach = a.budget.map_or(1.0, |b| b.reach.max(1.0));
    let longest = 2.0 * a.spacing_mm * share * budget_reach * opts.reach_share;
    let mut tips = SpatialHash::new(longest.max(a.min_tip_spacing_mm).max(0.5));
    for s in holding {
        tips.insert(Vec3::new(s.tip[0], s.tip[1], s.tip[2]));
    }
    for &[x, y, z] in &a.held_tips {
        tips.insert(Vec3::new(x, y, z));
    }
    // Islands long enough to need two tips.
    let island_tip = a.island_settings.as_ref().unwrap_or(&a.settings);
    let d = tip_settings(island_tip).point_diameter.max(0.0);
    let one = one_tip_holds_mm(std::f64::consts::PI * d * d / 4.0);
    for i in islands {
        let length = i.length_mm();
        if held(i.tip.point) || length <= one || length > TWO_TIPS_HOLD_MM {
            continue;
        }
        let near = holding
            .iter()
            .filter(|s| {
                let t = Vec3::new(s.tip[0], s.tip[1], s.tip[2]);
                (t - i.tip.point).length() <= length / 2.0 + 0.5
            })
            .count();
        if near < 2 {
            q.short_of_tips.push(ShortIsland {
                point: [i.tip.point.x, i.tip.point.y, i.tip.point.z],
                length_mm: length,
                tips: near,
            });
        }
    }
    let places = islands
        .iter()
        .map(|i| (i.tip, true))
        .chain(overhangs.iter().map(|c| (*c, false)));
    for (c, island) in places {
        if held(c.point) {
            continue;
        }
        q.places += 1;
        let reach = if island {
            a.min_tip_spacing_mm.max(0.5)
        } else {
            a.spacing_mm * share * budget_reach / c.down.max(0.5)
        } * opts.reach_share;
        if tips.any_within(c.point, reach + 1e-6) || exclusions.check(bvh, &c).is_some() {
            continue;
        }
        q.uncovered.push(Uncovered {
            point: [c.point.x, c.point.y, c.point.z],
            island,
            nearest_mm: tips
                .nearest_within(c.point, 2.0 * longest)
                .unwrap_or(f64::INFINITY),
        });
    }
}

/// Union-find over the pieces of the model, layer by layer.
#[derive(Default)]
pub(crate) struct Pieces {
    pub(crate) parent: Vec<u32>,
    /// Per root: what the tips joined to it hold, N, how many there are,
    /// and whether it stands on the plate.
    holds_n: Vec<f64>,
    tips: Vec<usize>,
    on_plate: Vec<bool>,
}

impl Pieces {
    pub(crate) fn add(&mut self) -> u32 {
        let id = self.parent.len() as u32;
        self.parent.push(id);
        self.holds_n.push(0.0);
        self.tips.push(0);
        self.on_plate.push(false);
        id
    }

    pub(crate) fn root(&mut self, mut a: u32) -> u32 {
        while self.parent[a as usize] != a {
            let p = self.parent[a as usize];
            self.parent[a as usize] = self.parent[p as usize];
            a = p;
        }
        a
    }

    pub(crate) fn join(&mut self, a: u32, b: u32) {
        let (a, b) = (self.root(a), self.root(b));
        if a == b {
            return;
        }
        let (keep, gone) = if a < b { (a, b) } else { (b, a) };
        self.parent[gone as usize] = keep;
        self.holds_n[keep as usize] += self.holds_n[gone as usize];
        self.tips[keep as usize] += self.tips[gone as usize];
        self.on_plate[keep as usize] |= self.on_plate[gone as usize];
    }
}

/// How far round a piece the check looks for what it rests on, cells.
const RESTS_CELLS: isize = 3;

/// How far from an island's first point the piece it starts may lie in
/// the scan's layer, cells.
const START_CELLS: isize = 5;

/// How far above an island's first point the scan may first see its
/// piece, mm.
const START_OPEN_MM: f64 = 1.0;

/// The label in `labels` nearest `p` within `reach` cells (by distance
/// from cell centre to `p`), if any: a tip on an underside is given to
/// the piece it touches, not to a neighbour that happens to come first.
fn nearest_label(
    labels: &[u32],
    w: usize,
    h: usize,
    g: &crate::layers::Grid,
    p: Vec3,
    reach: isize,
) -> Option<u32> {
    let ci = ((p.x - g.x0) / g.cell).floor() as isize;
    let cj = ((p.y - g.y0) / g.cell).floor() as isize;
    let mut best: Option<(f64, u32)> = None;
    for y in (cj - reach).max(0)..=(cj + reach).min(h as isize - 1) {
        for x in (ci - reach).max(0)..=(ci + reach).min(w as isize - 1) {
            let id = labels[y as usize * w + x as usize];
            if id == u32::MAX {
                continue;
            }
            let dx = g.x0 + (x as f64 + 0.5) * g.cell - p.x;
            let dy = g.y0 + (y as f64 + 0.5) * g.cell - p.y;
            let d = dx * dx + dy * dy;
            if best.is_none_or(|b| d < b.0) {
                best = Some((d, id));
            }
        }
    }
    best.map(|b| b.1)
}

/// Label the 4-connected pieces of `layer` in `out`, whose other cells
/// must be `u32::MAX`, numbered from 0 in the order of their first cell;
/// returns how many there are. Only filled cells are visited (most of a
/// layer is empty).
pub(crate) fn label(layer: &Cells, w: usize, h: usize, out: &mut [u32]) -> u32 {
    let mut count = 0;
    let mut stack = Vec::new();
    for start in layer.ones() {
        if out[start] != u32::MAX {
            continue;
        }
        let id = count;
        count += 1;
        out[start] = id;
        stack.push(start);
        while let Some(c) = stack.pop() {
            let (i, j) = (c % w, c / w);
            let mut visit = |n: usize| {
                if layer[n] && out[n] == u32::MAX {
                    out[n] = id;
                    stack.push(n);
                }
            };
            if i > 0 {
                visit(c - 1);
            }
            if i + 1 < w {
                visit(c + 1);
            }
            if j > 0 {
                visit(c - w);
            }
            if j + 1 < h {
                visit(c + w);
            }
        }
    }
    count
}

/// One layer of the peel scan, worked out on its own with its pieces
/// numbered as [`label`] numbers them: per piece, its cells and the sums
/// of their columns and rows (for the centre); and the joins of its
/// pieces to those of the layer below they rest on (one cell of
/// tolerance), in the order the scan makes them.
struct LayerPieces {
    cells: Vec<(u64, u64, u64)>,
    joins: Vec<(u32, u32)>,
}

/// Work out layer `layer`, labelled in `here` with `count` pieces, over
/// the labels of the layer below (none for the first layer).
fn layer_pieces(
    layer: &Cells,
    count: u32,
    here: &[u32],
    below: Option<&[u32]>,
    w: usize,
    h: usize,
) -> LayerPieces {
    let mut cells = vec![(0, 0, 0); count as usize];
    let mut joins = Vec::new();
    let mut last = (u32::MAX, u32::MAX);
    for c in layer.ones() {
        let id = here[c];
        let (i, j) = (c % w, c / w);
        let e = &mut cells[id as usize];
        e.0 += 1;
        e.1 += i as u64;
        e.2 += j as u64;
        let Some(below) = below else { continue };
        for y in j.saturating_sub(1)..=(j + 1).min(h - 1) {
            for x in i.saturating_sub(1)..=(i + 1).min(w - 1) {
                let b = below[y * w + x];
                if b != u32::MAX && (id, b) != last {
                    joins.push((id, b));
                    last = (id, b);
                }
            }
        }
    }
    LayerPieces { cells, joins }
}

/// How much more a tip's cone is stressed by a pull straight down than
/// by the same pull along its axis (1 for a straight tip).
///
/// A tip leaning θ off vertical takes the pull F as F·cos θ along its
/// axis, highest at the contact point (radius r₀), and F·sin θ sideways,
/// which bends the cone: x along the cone from the contact, the bending
/// stress is 4·F·sin θ·x / (π·r(x)³) with r(x) = r₀ + s·x. Compared with
/// the axial stress at the contact, F / (π·r₀²), the bending peaks where
/// x / r(x)³ does, at x = r₀ / (2s) (or the tip's end, if shorter), at
/// 4·r₀²·x / r(x)³ times. The two are added, as a crack starting from
/// either gives way.
pub(crate) fn bending_share(s: &ParametricSupport, settings: &rs_scene::SupportSettings) -> f64 {
    let n = Vec3::new(s.tip_normal[0], s.tip_normal[1], s.tip_normal[2]);
    bending_share_at(n, settings)
}

/// [`bending_share`] of a tip of `settings` on a surface facing `n`.
pub(crate) fn bending_share_at(n: Vec3, settings: &rs_scene::SupportSettings) -> f64 {
    let tip = tip_settings(settings);
    let r0 = (tip.point_diameter / 2.0).max(0.01);
    let length = tip.length.max(0.0);
    let slope = ((tip.diameter - tip.point_diameter) / 2.0 / length.max(1e-6)).max(0.0);
    if n.length() < 1e-9 || length <= 0.0 {
        return 1.0;
    }
    let dir = crate::place::blend_down(n.normalized(), tip.angle);
    // dir runs from the contact into the support, downward for a tip
    // holding an underside.
    let cos = (-dir.z).clamp(0.0, 1.0);
    let sin = (1.0 - cos * cos).sqrt();
    let x = if slope > 0.0 {
        (r0 / (2.0 * slope)).min(length)
    } else {
        length
    };
    let r = r0 + slope * x;
    cos + 4.0 * r0 * r0 * x / (r * r * r) * sin
}

/// The film's pull on each layer and how the tips under each piece share
/// it.
///
/// With `without` (one entry per tip of `holding`), each tip also gets
/// the worst load its piece would carry without it: the film's pull on
/// the piece over what its other tips hold, at the layer where that is
/// largest (infinite for a piece's only tip); see [`Worst`].
///
/// With `overloads`, each piece pulled on harder than its tips hold is
/// added there once, at its worst layer, worst first (see [`Overload`]).
#[allow(clippy::too_many_arguments)]
fn peel(
    model: &Mesh,
    stack: &LayerStack,
    islands: &[IslandStart],
    holding: &[&ParametricSupport],
    holds: &dyn Fn(&ParametricSupport) -> f64,
    opts: &QualityOptions,
    q: &mut Quality,
    mut without: Option<&mut [Worst]>,
    mut overloads: Option<&mut Vec<Overload>>,
) {
    let g = &stack.grid;
    let (w, h) = (g.w, g.h);
    let cell_area = g.cell * g.cell;
    let kpa_to_n = opts.peel_kpa * 1e-3;
    // Tips by the layer their contact is in, lowest first.
    let mut tips: Vec<(usize, Vec3, f64, usize)> = holding
        .iter()
        .enumerate()
        .map(|(i, s)| {
            let p = Vec3::new(s.tip[0], s.tip[1], s.tip[2]);
            // From the first slice at or above the contact, or one just
            // under it: a contact a hair above a slice touches the piece
            // that slice starts.
            (stack.layer_at(p.z - stack.z_step / 4.0), p, holds(s), i)
        })
        .collect();
    tips.sort_by_key(|t| t.0);
    let mut next_tip = 0;
    // Tips not yet found in a piece: tried for a few layers above their
    // own, as the contact is on the underside.
    let mut pending: Vec<(usize, Vec3, f64, usize)> = Vec::new();
    // Tips that found their piece: contact point, that piece, which tip
    // it is and what it holds.
    let mut attached: Vec<(Vec3, u32, usize, f64)> = Vec::new();
    let reach = 2isize;
    let on_plate = model.bounds().min.z <= PlateContact::ON_PLATE_MM;

    // Pieces already said to be unheld (their roots then).
    let mut unheld_roots: Vec<u32> = Vec::new();
    // Island starts in this layer with the new piece each starts.
    let mut started: Vec<(Vec3, u32)> = Vec::new();
    // Pieces resting on solid too thin for the grid: held.
    let mut resting: Vec<u32> = Vec::new();
    // Island starts, lowest first, and those no piece has shown up at yet.
    let mut starts: Vec<Vec3> = islands.iter().map(|i| i.tip.point).collect();
    starts.sort_by(|a, b| a.z.total_cmp(&b.z));
    let mut next_start = 0;
    let mut open_starts: Vec<Vec3> = Vec::new();
    let mut pieces = Pieces {
        parent: Vec::new(),
        holds_n: Vec::new(),
        tips: Vec::new(),
        on_plate: Vec::new(),
    };
    // Layers are labelled and worked out on their own a batch at a time,
    // on as many threads, then joined in order: pieces get the same
    // numbers and joins happen in the same order whatever the threads.
    // Each layer of a batch has a grid of labels, and so does the layer
    // under the batch: layer k's is grid k % (batch + 1).
    let layers = stack.zs.len();
    let batch = rayon::current_num_threads().clamp(1, 16);
    let grid_of = |k: usize| k % (batch + 1);
    let mut grids: Vec<(Vec<u32>, Option<usize>)> = vec![(vec![u32::MAX; w * h], None); batch + 1];
    let mut below_first = 0;
    for start in (0..layers).step_by(batch) {
        let end = (start + batch).min(layers);
        let counts: Vec<(usize, u32)> = grids
            .par_iter_mut()
            .enumerate()
            .filter_map(|(gi, (grid, held))| {
                let k = (start..end).find(|&k| grid_of(k) == gi)?;
                // Empty of the layer it held before.
                if let Some(old) = held.take() {
                    for c in stack.filled[old].ones() {
                        grid[c] = u32::MAX;
                    }
                }
                *held = Some(k);
                Some((k, label(&stack.filled[k], w, h, grid)))
            })
            .collect();
        let mut count = vec![0; end - start];
        for (k, n) in counts {
            count[k - start] = n;
        }
        let worked: Vec<LayerPieces> = (start..end)
            .into_par_iter()
            .map(|k| {
                let below = (k > 0).then(|| grids[grid_of(k - 1)].0.as_slice());
                layer_pieces(
                    &stack.filled[k],
                    count[k - start],
                    &grids[grid_of(k)].0,
                    below,
                    w,
                    h,
                )
            })
            .collect();
        for (k, LayerPieces { cells, joins }) in (start..end).zip(worked) {
            let here = &grids[grid_of(k)].0;
            let first = pieces.parent.len() as u32;
            for _ in 0..cells.len() {
                pieces.add();
            }
            let n = cells.len();
            if k == 0 && on_plate {
                for id in first..first + n as u32 {
                    pieces.on_plate[id as usize] = true;
                }
            }
            for &(id, b) in &joins {
                pieces.join(first + id, below_first + b);
            }
            // A piece touching nothing in the layer below where the island
            // finder, slicing exactly at the printer's layers, finds no
            // island (a bit of a thin edge the grid breaks off, or an
            // underside joined to the rest in the layer between these) is
            // part of what it rests on: joined to the nearest piece below.
            started.clear();
            // Island starts up to this slice (or a hair over it), open
            // until a piece shows up next to one: an island's thin first
            // bit may fill no cell for a few slices.
            let hi = stack.zs[k] + stack.z_step / 4.0;
            while next_start < starts.len() && starts[next_start].z <= hi {
                open_starts.push(starts[next_start]);
                next_start += 1;
            }
            open_starts.retain(|p| stack.zs[k] - p.z <= START_OPEN_MM);
            if k > 0 || !on_plate {
                let mut born = vec![true; n];
                for &(id, _) in &joins {
                    born[id as usize] = false;
                }
                if born.iter().any(|&b| b) {
                    // A new piece with an island's first point next to it is
                    // that island.
                    let mut far_starts = Vec::new();
                    open_starts.retain(|&p| match nearest_label(here, w, h, g, p, 1) {
                        Some(id) => {
                            born[id as usize] = false;
                            false
                        }
                        None => {
                            far_starts.push(p);
                            true
                        }
                    });
                    let below = (k > 0).then(|| &grids[grid_of(k - 1)].0);
                    for c in stack.filled[k].ones() {
                        let id = here[c] as usize;
                        let Some(below) = below.filter(|_| born[id]) else {
                            continue;
                        };
                        let (i, j) = (c % w, c / w);
                        let p = Vec3::new(
                            g.x0 + (i as f64 + 0.5) * g.cell,
                            g.y0 + (j as f64 + 0.5) * g.cell,
                            0.0,
                        );
                        if let Some(b) = nearest_label(below, w, h, g, p, RESTS_CELLS) {
                            pieces.join(first + id as u32, below_first + b);
                            born[id] = false;
                        }
                    }
                    // One resting on nothing, with an island's first point
                    // further off (the island's thin lowest bit fills no
                    // cell): that island, held by its tip.
                    let unmatched: Vec<u32> = here
                        .iter()
                        .map(|&id| {
                            if id != u32::MAX && born[id as usize] {
                                id
                            } else {
                                u32::MAX
                            }
                        })
                        .collect();
                    for p in far_starts {
                        if let Some(id) = nearest_label(&unmatched, w, h, g, p, START_CELLS) {
                            started.push((p, first + id));
                            born[id as usize] = false;
                            open_starts.retain(|&q| q != p);
                        }
                    }
                    // Still alone: the island finder, at the printer's
                    // layers on a finer grid, finds no island starting
                    // here, so it rests on solid too thin for this scan's
                    // grid, held as the printed layers are.
                    for id in (0..n).filter(|&id| born[id]) {
                        resting.push(first + id as u32);
                    }
                }
            }
            below_first = first;
            while next_tip < tips.len() && tips[next_tip].0 <= k {
                pending.push(tips[next_tip]);
                next_tip += 1;
            }
            pending.retain(|&(layer, p, holds, tip)| {
                if let Some(&(_, id)) = started.iter().find(|s| (s.0 - p).length() < 0.1) {
                    let r = pieces.root(id);
                    pieces.holds_n[r as usize] += holds;
                    pieces.tips[r as usize] += 1;
                    attached.push((p, id, tip, holds));
                    return false;
                }
                // Within a cell of the contact, the piece it touches;
                // further only once its own has had its layers to show up
                // (a neighbour below the underside is not it).
                let r = if k + 1 >= layer + 4 { reach } else { 1 };
                match nearest_label(here, w, h, g, p, r).map(|id| first + id) {
                    Some(id) => {
                        let r = pieces.root(id);
                        pieces.holds_n[r as usize] += holds;
                        pieces.tips[r as usize] += 1;
                        attached.push((p, id, tip, holds));
                        false
                    }
                    None => k < layer + 4 || open_starts.iter().any(|s| (*s - p).length() < 0.1),
                }
            });
            // Area per piece of the model (joined across layers) in this
            // layer, lowest piece first: (root, cells, column sum, row sum).
            let mut area: Vec<(u32, u64, u64, u64)> = cells
                .iter()
                .enumerate()
                .map(|(local, &(n, si, sj))| (pieces.root(first + local as u32), n, si, sj))
                .collect();
            area.sort_unstable_by_key(|a| a.0);
            area.dedup_by(|b, a| {
                let same = a.0 == b.0;
                if same {
                    a.1 += b.1;
                    a.2 += b.2;
                    a.3 += b.3;
                }
                same
            });
            let total = area.iter().map(|a| a.1).sum::<u64>() as f64 * cell_area;
            if total > q.peak_area_mm2 {
                q.peak_area_mm2 = total;
            }
            let mut overloaded = false;
            let mut held = 0.0;
            for &(r, n, si, sj) in &area {
                if pieces.on_plate[r as usize] {
                    continue;
                }
                let a = n as f64 * cell_area;
                let force = kpa_to_n * a;
                held += force;
                let holds = pieces.holds_n[r as usize];
                // A speck in mid-air is an island ([`Quality::islands_left`]);
                // its pull is no measure of the tips.
                if holds <= 0.0 && a < SPECK_MM2 {
                    continue;
                }
                let n_cells = n as f64;
                let centre = [
                    g.x0 + (si as f64 / n_cells + 0.5) * g.cell,
                    g.y0 + (sj as f64 / n_cells + 0.5) * g.cell,
                    stack.zs[k],
                ];
                if holds <= 0.0 && resting.iter().any(|&p| pieces.root(p) == r) {
                    continue;
                }
                // A tip close by still finding its piece: judged once it
                // has.
                let c = Vec3::new(centre[0], centre[1], centre[2]);
                if holds <= 0.0
                    && pending.iter().any(|t| {
                        Vec3::new(t.1.x - c.x, t.1.y - c.y, 0.0).length()
                            <= START_CELLS as f64 * g.cell
                    })
                {
                    continue;
                }
                if holds <= 0.0 {
                    // No tip holds it: no share of anything, a fault of
                    // its own, said once per piece.
                    if !unheld_roots.contains(&r) {
                        unheld_roots.push(r);
                        q.unheld.push(Unheld {
                            at: centre,
                            area_mm2: a,
                            force_n: force,
                        });
                    }
                    continue;
                }
                let ratio = force / holds;
                overloaded |= ratio > 1.0;
                if let Some(out) = overloads.as_deref_mut().filter(|_| ratio > 1.0) {
                    let at = out.iter().position(|o| o.root == r);
                    if at.is_none_or(|i| ratio > out[i].ratio) {
                        let cells: Vec<usize> = stack.filled[k]
                            .ones()
                            .filter(|&c| pieces.root(first + here[c]) == r)
                            .collect();
                        let o = Overload {
                            ratio,
                            force_n: force,
                            holds_n: holds,
                            layer: k,
                            cells,
                            root: r,
                        };
                        match at {
                            Some(i) => out[i] = o,
                            None => out.push(o),
                        }
                    }
                }
                if ratio > q.worst_tip_load.ratio {
                    q.worst_tip_load = TipLoad {
                        ratio,
                        force_n: force,
                        tips: pieces.tips[r as usize],
                        at: centre,
                    };
                    q.worst_held_by = attached
                        .iter()
                        .filter(|t| pieces.root(t.1) == r)
                        .map(|t| [t.0.x, t.0.y, t.0.z])
                        .collect();
                }
            }
            if let Some(without) = without.as_deref_mut() {
                for &(_, id, tip, own) in &attached {
                    let r = pieces.root(id);
                    if pieces.on_plate[r as usize] {
                        continue;
                    }
                    let Ok(i) = area.binary_search_by_key(&r, |a| a.0) else {
                        continue;
                    };
                    let force = kpa_to_n * area[i].1 as f64 * cell_area;
                    let all = pieces.holds_n[r as usize];
                    let rest = all - own;
                    let load = if rest > 1e-12 {
                        force / rest
                    } else {
                        f64::INFINITY
                    };
                    if load > without[tip].load {
                        without[tip] = Worst {
                            load,
                            piece: (k, r),
                            force_n: force,
                            holds_n: all,
                            own_n: own,
                        };
                    }
                }
            }
            q.overloaded_layers += usize::from(overloaded);
            q.peak_held_peel_n = q.peak_held_peel_n.max(held);
        }
    }
    q.peak_peel_n = kpa_to_n * q.peak_area_mm2;
    if let Some(out) = overloads {
        // Pieces joined higher up are one part: its worst layer stands
        // for it.
        for o in out.iter_mut() {
            o.root = pieces.root(o.root);
        }
        out.sort_by(|a, b| a.root.cmp(&b.root).then(b.ratio.total_cmp(&a.ratio)));
        out.dedup_by_key(|o| o.root);
        out.sort_by(|a, b| b.ratio.total_cmp(&a.ratio).then(a.layer.cmp(&b.layer)));
    }
}
