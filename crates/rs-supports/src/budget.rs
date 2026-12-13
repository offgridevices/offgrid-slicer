//! How many overhang tips a part needs, by the load each tip carries.
//!
//! Spacing tips evenly over every surface flatter than the overhang angle
//! puts far more tips under a part than it needs where the part grows out
//! slowly from what is already held: each layer of a tilted plate adds
//! only a thin band of new area at its edge, which the cured layers below
//! hold on to. Every tip on the plate is also one more column the vat film
//! pulls on, and one more mark on the part.
//!
//! So overhang tips are counted against a strength budget instead:
//!
//! * The part is scanned bottom up on a coarse grid ([`LoadBudget::cell_mm`],
//!   [`LoadBudget::layer_mm`]); regions joined through the layers below
//!   are one piece.
//! * Each tip holding a piece carries [`LoadBudget::tip_mm2`] of its
//!   cross-section, and what it carries grows by
//!   [`LoadBudget::growth_per_mm`] for every millimetre built above it, as
//!   the cured layers spread the load. Where a piece's cross-section
//!   outgrows what its tips carry, the overhang places in that layer get
//!   tips.
//! * The film's whole pull on a piece is held by its tips: each also holds
//!   a fixed cross-section, what its contact point holds against the
//!   film's pull (as the support check measures it, lean included),
//!   planned with [`LoadBudget::strength_margin`] to spare. Where a piece
//!   outgrows that, it gets tips at its overhang places or, failing those,
//!   its steeper undersides. A piece standing on the plate needs neither.
//! * Pieces smaller than [`LoadBudget::min_share`] of one tip's area need
//!   no overhang tips.
//! * An overhang place with nothing in the layer below within
//!   [`LoadBudget::far_mm`] (the middle of a broad flat roof) gets a tip
//!   when no tip stands closer than its spacing.
//! * A new tip for area keeps [`LoadBudget::clear_mm`] from the piece's
//!   own tips placed in the last [`LoadBudget::clear_height_mm`] below it,
//!   so tips spread over the piece instead of bunching at its lowest edge.
//!   Tips of other pieces close by hold nothing of this one: only the
//!   closest two tips may be (`min_apart`) keeps a new tip from them.
//! * However little load a part carries, no overhang place is left further
//!   than [`LoadBudget::reach`] times the overhang spacing from a tip: the
//!   film pulls hardest on the newest layer, and a long overhang held only
//!   at one end levers off its tips or bends.
//!
//! Islands keep their own tips (counted in the budget); the budget only
//! decides which overhang places get one.

use rs_mesh::{Mesh, Vec3};

use crate::layers::{Candidate, LayerStack, SpatialHash};
use crate::quality::{Pieces, label};

/// Load budget of automatic overhang tips (see the module notes).
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct LoadBudget {
    /// Count overhang tips by the load they carry; off, overhang tips are
    /// spaced evenly and the budget only adds tips where a part's tips
    /// would not hold the film's pull (the strength rule below).
    pub by_area: bool,
    /// Cross-section one tip carries where it touches, mm².
    pub tip_mm2: f64,
    /// What a piece carries grows by this factor per mm built above.
    pub growth_per_mm: f64,
    /// Pieces under this share of one tip's load need no overhang tips.
    pub min_share: f64,
    /// Overhang places with no part of the layer below this close always
    /// get a tip, mm.
    pub far_mm: f64,
    /// A new tip keeps this far from tips placed just below it, mm.
    pub clear_mm: f64,
    /// … placed within this height below it, mm.
    pub clear_height_mm: f64,
    /// No overhang place is further than this share of its spacing from
    /// a tip.
    pub reach: f64,
    /// Tips are planned to hold this many times the film's pull on their
    /// piece (2: half the support check's limit, about where layouts that
    /// print well stand, leaving room for a film that pulls harder than
    /// estimated).
    pub strength_margin: f64,
    /// Grid cell and layer step of the scan, mm.
    pub cell_mm: f64,
    pub layer_mm: f64,
}

impl Default for LoadBudget {
    fn default() -> Self {
        Self::with_tip_mm2(18.0)
    }
}

impl LoadBudget {
    /// The budget with each tip holding `tip_mm2`.
    pub fn with_tip_mm2(tip_mm2: f64) -> Self {
        Self {
            by_area: true,
            tip_mm2,
            // 12 % more for every 0.2 mm built above.
            growth_per_mm: 1.12f64.powf(5.0),
            min_share: 1.0 / 6.0,
            far_mm: 3.0,
            clear_mm: 3.0,
            clear_height_mm: 3.0,
            reach: 2.0,
            strength_margin: 2.0,
            cell_mm: 0.2,
            layer_mm: 0.2,
        }
    }
}

/// Which overhang places (`overhangs`, lowest first) and steeper underside
/// places (`steep`, lowest first) get tips, returned as indices into each,
/// given the tips already holding the model (`fixed`, world mm, with the
/// load each carries: islands and tips placed by hand; see [`Load`]);
/// `carry` gives a new tip's at a place;
/// `spacing` (by index) keeps tips under broad roofs apart, `min_apart`
/// is the closest two tips may be;
/// `open` says whether a place may take a tip at all (not in a drain
/// hole, a sealed cavity or buried in the model); `kept` holds every tip
/// placed so far and gets the new ones.
#[allow(clippy::too_many_arguments)]
pub(crate) fn choose(
    model: &Mesh,
    budget: &LoadBudget,
    fixed: &[(Vec3, Load)],
    overhangs: &[Candidate],
    steep: &[Candidate],
    carry: &dyn Fn(&Candidate) -> Load,
    spacing: &dyn Fn(usize, &Candidate) -> f64,
    min_apart: f64,
    open: &mut dyn FnMut(&Candidate) -> bool,
    kept: &mut SpatialHash,
    stop: &(dyn Fn() -> bool + Sync),
) -> (Vec<usize>, Vec<usize>) {
    let mut out = Vec::new();
    let mut out_steep = Vec::new();
    let Some(stack) = LayerStack::new(model, budget.layer_mm, budget.cell_mm, stop) else {
        return (out, out_steep);
    };
    let g = &stack.grid;
    let (w, h) = (g.w, g.h);
    let cell_area = g.cell * g.cell;
    let layers = stack.zs.len();
    let grow = budget.growth_per_mm.max(1.0).powf(stack.z_step);
    let on_plate = model.bounds().min.z <= crate::auto::PlateContact::ON_PLATE_MM;
    // Tips and places by layer.
    let mut tips_at: Vec<Vec<(Vec3, Load)>> = vec![Vec::new(); layers];
    for &(p, load) in fixed {
        tips_at[stack.layer_at(p.z)].push((p, load));
    }
    let mut places_at: Vec<Vec<usize>> = vec![Vec::new(); layers];
    for (i, c) in overhangs.iter().enumerate() {
        places_at[stack.layer_at(c.point.z)].push(i);
    }
    let mut steep_at: Vec<Vec<usize>> = vec![Vec::new(); layers];
    for (i, c) in steep.iter().enumerate() {
        steep_at[stack.layer_at(c.point.z)].push(i);
    }
    // Tips placed so far with the piece each holds, for the clearance
    // below new ones.
    let mut recent: Vec<(Vec3, u32)> = Vec::new();
    let cell_of = |p: Vec3| -> (isize, isize) {
        (
            ((p.x - g.x0) / g.cell).floor() as isize,
            ((p.y - g.y0) / g.cell).floor() as isize,
        )
    };
    let far_cells = (budget.far_mm / g.cell).ceil() as isize;

    let mut pieces = Pieces::default();
    // Per piece root: what its tips carry as the load spreads and what
    // they hold against the film's pull, mm² (infinite on the plate).
    let mut carries: Vec<Load> = Vec::new();
    let mut here = vec![u32::MAX; w * h];
    let mut below = vec![u32::MAX; w * h];
    let mut below_first = 0u32;
    for k in 0..layers {
        if stop() {
            break;
        }
        let layer = &stack.filled[k];
        // `here` still holds the labels of two layers down.
        if k >= 2 {
            for c in stack.filled[k - 2].ones() {
                here[c] = u32::MAX;
            }
        }
        let count = label(layer, w, h, &mut here);
        let first = pieces.parent.len() as u32;
        for _ in 0..count {
            pieces.add();
            carries.push(if k == 0 && on_plate {
                [f64::INFINITY; 2]
            } else {
                [0.0; 2]
            });
        }
        // Join to the pieces below (corners touching count), and add up
        // each piece's cross-section here.
        let mut area = vec![0u64; count as usize];
        if k > 0 {
            let below_layer = &stack.filled[k - 1];
            let mut last = (u32::MAX, u32::MAX);
            for c in layer.ones() {
                let id = here[c];
                area[id as usize] += 1;
                let (i, j) = (c % w, c / w);
                for y in j.saturating_sub(1)..=(j + 1).min(h - 1) {
                    for x in i.saturating_sub(1)..=(i + 1).min(w - 1) {
                        let n = y * w + x;
                        if below_layer[n] && (id, below[n]) != last {
                            last = (id, below[n]);
                            join(
                                &mut pieces,
                                &mut carries,
                                first + id,
                                below_first + below[n],
                            );
                        }
                    }
                }
            }
        } else {
            for c in layer.ones() {
                area[here[c] as usize] += 1;
            }
        }
        // What each piece here carries grows with the layer just built,
        // once per piece (pieces of this layer may share a root).
        let mut roots: Vec<u32> = (0..count).map(|id| pieces.root(first + id)).collect();
        let mut need: Vec<(u32, f64)> = roots
            .iter()
            .zip(&area)
            .map(|(&r, &n)| (r, n as f64 * cell_area))
            .collect();
        need.sort_unstable_by_key(|n| n.0);
        need.dedup_by(|b, a| {
            let same = a.0 == b.0;
            if same {
                a.1 += b.1;
            }
            same
        });
        roots.sort_unstable();
        roots.dedup();
        for &r in &roots {
            carries[r as usize][0] *= grow;
        }
        // The piece a point of this layer is in (looked for a couple of
        // cells around, as a tip touches the underside).
        let piece_at = |p: Vec3, pieces: &mut Pieces| -> Option<u32> {
            let (ci, cj) = cell_of(p);
            for r in 0..=2isize {
                for y in (cj - r).max(0)..=(cj + r).min(h as isize - 1) {
                    for x in (ci - r).max(0)..=(ci + r).min(w as isize - 1) {
                        let id = here[y as usize * w + x as usize];
                        if id != u32::MAX {
                            return Some(pieces.root(first + id));
                        }
                    }
                }
            }
            None
        };
        for &(p, load) in &tips_at[k] {
            if let Some(r) = piece_at(p, &mut pieces) {
                add(&mut carries[r as usize], load);
                recent.push((p, r));
            }
        }
        // Nothing joins during the rest of the layer: roots stay put.
        // Whether a piece outgrows what its tips carry, and what they hold.
        let needs = |r: u32, carries: &[Load]| {
            let n = need
                .binary_search_by_key(&r, |n| n.0)
                .map_or(0.0, |i| need[i].1);
            let c = carries[r as usize];
            let big = n >= budget.min_share * budget.tip_mm2;
            (
                budget.by_area && big && n > c[0],
                big && n * budget.strength_margin.max(1.0) > c[1],
            )
        };
        for &i in &places_at[k] {
            let c = &overhangs[i];
            let Some(r) = piece_at(c.point, &mut pieces) else {
                continue;
            };
            // Nothing below reaches out to it: a tip whatever the load.
            let far = k == 0 || {
                let (ci, cj) = cell_of(c.point);
                let below_layer = &stack.filled[k - 1];
                !(-far_cells..=far_cells).any(|dy| {
                    (-far_cells..=far_cells).any(|dx| {
                        let (x, y) = (ci + dx, cj + dy);
                        dx * dx + dy * dy <= far_cells * far_cells
                            && x >= 0
                            && y >= 0
                            && (x as usize) < w
                            && (y as usize) < h
                            && below_layer[y as usize * w + x as usize]
                    })
                })
            };
            let spacing = spacing(i, c);
            let wanted = if !budget.by_area {
                // Placed evenly already: a tip only where a piece needs it
                // for strength.
                needs(r, &carries).1 && !kept.any_within(c.point, min_apart)
            } else if far {
                !kept.any_within(c.point, spacing)
            } else {
                // Tips for load spread over the piece; tips for strength
                // go wherever the piece needs them.
                let (share, strength) = needs(r, &carries);
                !kept.any_within(c.point, spacing * budget.reach.max(1.0))
                    || (strength
                        || share && !own_tip_below(&mut pieces, &recent, r, c.point, budget))
                        && !kept.any_within(c.point, min_apart)
            };
            if wanted && open(c) {
                kept.insert(c.point);
                recent.push((c.point, r));
                add(&mut carries[r as usize], carry(c));
                out.push(i);
            }
        }
        // Pieces still pulled harder than their tips hold, with no
        // overhang place left: their steeper undersides.
        for &i in &steep_at[k] {
            let c = &steep[i];
            let Some(r) = piece_at(c.point, &mut pieces) else {
                continue;
            };
            if needs(r, &carries).1 && !kept.any_within(c.point, min_apart) && open(c) {
                kept.insert(c.point);
                recent.push((c.point, r));
                add(&mut carries[r as usize], carry(c));
                out_steep.push(i);
            }
        }
        std::mem::swap(&mut here, &mut below);
        below_first = first;
    }
    (out, out_steep)
}

/// What a tip carries as the load spreads, and the cross-section it holds
/// against the film's pull, mm².
pub(crate) type Load = [f64; 2];

fn add(a: &mut Load, b: Load) {
    a[0] += b[0];
    a[1] += b[1];
}

/// Join two pieces, adding what they hold and need.
fn join(pieces: &mut Pieces, carries: &mut [Load], a: u32, b: u32) {
    let (ra, rb) = (pieces.root(a), pieces.root(b));
    if ra == rb {
        return;
    }
    let mut sum = carries[ra as usize];
    add(&mut sum, carries[rb as usize]);
    pieces.join(ra, rb);
    let r = pieces.root(ra);
    carries[r as usize] = sum;
}

/// A tip of piece `r` within the clearance below `p`.
fn own_tip_below(
    pieces: &mut Pieces,
    recent: &[(Vec3, u32)],
    r: u32,
    p: Vec3,
    budget: &LoadBudget,
) -> bool {
    recent.iter().rev().any(|&(q, at)| {
        let side = Vec3::new(q.x - p.x, q.y - p.y, 0.0).length();
        side < budget.clear_mm
            && q.z <= p.z
            && p.z - q.z <= budget.clear_height_mm
            && pieces.root(at) == r
    })
}
