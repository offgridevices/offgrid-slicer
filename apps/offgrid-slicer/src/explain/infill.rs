//! The infill cards' scenes: a block hollowed by the app's own hollowing
//! (`rs_hollow`) with its real struts inside, cut open at the front and
//! slowly turning so the struts show. Each infill type uses the same block,
//! wall, strut spacing and density (the app's defaults), so the cards show
//! only how the types differ.
//!
//! Hollowing takes a moment, so each type's block is made once, on a thread
//! of its own, the first time a card needs it ([`ready`]), and kept. Until
//! then the card shows its words.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use rs_hollow::{HollowSettings, InfillSettings, InfillType};
use rs_mesh::{Mat4, Mesh, Vec3};

use super::{Look, Scene, look, slab};

/// The block's side, mm: room for a few struts of every type.
const SIDE: f64 = 24.0;
/// Hollowing grid step, mm: fine enough for the dense lattice's thin struts
/// (the app's default step would leave them broken at this size).
const RESOLUTION: f64 = 0.3;
/// The types, in the order the panel lists them.
pub(super) const TYPES: [InfillType; 3] = [
    InfillType::Pillars,
    InfillType::Lattice,
    InfillType::Lattice2x,
];

/// The settings every card shows: the app's defaults.
pub(super) fn settings(kind: InfillType) -> HollowSettings {
    HollowSettings {
        resolution_mm: Some(RESOLUTION),
        infill: Some(InfillSettings {
            kind,
            ..InfillSettings::default()
        }),
        ..HollowSettings::default()
    }
}

/// One hollowed block, cut open: its walls and its struts.
struct Block {
    walls: Arc<Mesh>,
    struts: Arc<Mesh>,
}

static BLOCKS: [OnceLock<Block>; 3] = [const { OnceLock::new() }; 3];
static STARTED: [AtomicBool; 3] = [const { AtomicBool::new(false) }; 3];
/// The three blocks side by side, smaller, for the Infill card.
static TRIO: OnceLock<[Block; 3]> = OnceLock::new();

fn index(kind: InfillType) -> usize {
    TYPES.iter().position(|k| *k == kind).unwrap_or(0)
}

/// `kind`'s block, made now if it is not yet (waiting for a thread making
/// it).
fn block(kind: InfillType) -> &'static Block {
    BLOCKS[index(kind)].get_or_init(|| make(kind))
}

/// Whether the blocks `kinds` are ready to draw; any not yet started is
/// started on a thread of its own.
pub(super) fn ready(kinds: &[InfillType]) -> bool {
    let mut all = true;
    for &kind in kinds {
        let i = index(kind);
        if BLOCKS[i].get().is_some() {
            continue;
        }
        all = false;
        if !STARTED[i].swap(true, Ordering::SeqCst) {
            std::thread::spawn(move || {
                block(kind);
            });
        }
    }
    all
}

/// Hollow the block with `kind`'s struts and cut its front open.
fn make(kind: InfillType) -> Block {
    make_with(&settings(kind))
}

/// Hollow the block with the settings `s` and cut its front open.
fn make_with(s: &HollowSettings) -> Block {
    let h = SIDE / 2.0;
    let cube = slab([-h, -h, 0.0], [h, h, SIDE]);
    let t = s.wall_thickness_mm;
    let inner = rs_hollow::hollow(&cube, s)
        .map(|r| r.inner)
        .unwrap_or_default();
    // The inner shell: the cavity's walls and the struts' surfaces. A
    // triangle deeper inside than the wall is on a strut. The cavity's
    // front face goes, so the front is open.
    let deep = t + 2.0 * RESOLUTION;
    let mut walls = Mesh::default();
    let mut struts = Mesh::default();
    for tri in &inner.triangles {
        let p = tri.map(|i| inner.positions[i as usize]);
        let c = centre(&p);
        let in_from = (c.x + h)
            .min(h - c.x)
            .min(c.y + h)
            .min(h - c.y)
            .min(c.z)
            .min(SIDE - c.z);
        let target = if in_from > deep {
            &mut struts
        } else if c.y < -h + deep {
            continue;
        } else {
            &mut walls
        };
        let n = target.positions.len() as u32;
        target.positions.extend_from_slice(&p);
        target.triangles.push([n, n + 1, n + 2]);
    }
    // The outside: every face but the front, and a frame round the opening
    // where the front wall was cut, so the walls read as solid.
    let o = 0.002;
    walls.append(&slab([-h, -h + t, 0.0], [h, h, o]));
    walls.append(&slab([-h, -h + t, SIDE - o], [h, h, SIDE]));
    walls.append(&slab([-h, -h + t, 0.0], [-h + o, h, SIDE]));
    walls.append(&slab([h - o, -h + t, 0.0], [h, h, SIDE]));
    walls.append(&slab([-h, h - o, 0.0], [h, h, SIDE]));
    walls.append(&slab([-h, -h, 0.0], [h, -h + t, t]));
    walls.append(&slab([-h, -h, SIDE - t], [h, -h + t, SIDE]));
    walls.append(&slab([-h, -h, t], [-h + t, -h + t, SIDE - t]));
    walls.append(&slab([h - t, -h, t], [h, -h + t, SIDE - t]));
    Block {
        walls: Arc::new(walls),
        struts: Arc::new(struts),
    }
}

/// A triangle's centre.
fn centre(p: &[[f32; 3]; 3]) -> Vec3 {
    let c = |a: usize| f64::from(p[0][a] + p[1][a] + p[2][a]) / 3.0;
    Vec3::new(c(0), c(1), c(2))
}

/// The camera's turn at frame `k` of `steps`, degrees: from the front's
/// left to its right, never round to the closed back.
fn yaw(k: usize, steps: usize, from: f64, to: f64) -> f64 {
    from + (to - from) * k as f64 / steps.max(1) as f64
}

/// One type's block at frame `k` of `steps`, the struts marked.
pub(super) fn one(kind: InfillType, k: usize, steps: usize) -> Scene {
    let b = block(kind);
    Scene {
        parts: vec![
            (b.struts.clone(), Look::Mark),
            (b.walls.clone(), Look::Model),
        ],
        camera: look(
            Vec3::new(0.0, 0.0, SIDE / 2.0),
            62.0,
            yaw(k, steps, -14.0, 40.0),
            18.0,
        ),
        overhangs: None,
    }
}

/// The three types side by side (Pillars, Lattice, Dense lattice from the
/// left), at frame `k` of `steps`.
pub(super) fn trio(k: usize, steps: usize) -> Scene {
    let blocks = TRIO.get_or_init(|| {
        TYPES.map(|kind| {
            let b = block(kind);
            let x = (index(kind) as f64 - 1.0) * 18.0;
            let place =
                Mat4::translation(Vec3::new(x, 0.0, 0.0)) * Mat4::scale(Vec3::new(0.6, 0.6, 0.6));
            let moved = |m: &Mesh| {
                let mut m = m.clone();
                m.transform(&place);
                Arc::new(m)
            };
            Block {
                walls: moved(&b.walls),
                struts: moved(&b.struts),
            }
        })
    });
    let mut parts = Vec::new();
    for b in blocks {
        parts.push((b.struts.clone(), Look::Mark));
        parts.push((b.walls.clone(), Look::Model));
    }
    Scene {
        parts,
        camera: look(
            Vec3::new(0.0, 0.0, 0.3 * SIDE),
            78.0,
            yaw(k, steps, -8.0, 22.0),
            16.0,
        ),
        overhangs: None,
    }
}

// ===== Strut spacing and density =================================================

/// A block of the strut spacing and density cards: spacing in hundredths
/// of a mm, density in thousandths.
type Key = (u32, u32);

/// The blocks of the spacing and density cards made so far, and those
/// being made.
static SWEPT: Mutex<BTreeMap<Key, Arc<Block>>> = Mutex::new(BTreeMap::new());
static SWEPT_STARTED: Mutex<BTreeSet<Key>> = Mutex::new(BTreeSet::new());

fn key(interval_mm: f64, density: f64) -> Key {
    (
        (interval_mm * 100.0).round() as u32,
        (density * 1000.0).round() as u32,
    )
}

/// The settings of a spacing or density card's block: the app's own
/// infill type, at `interval_mm` apart and `density` full.
fn swept_settings(interval_mm: f64, density: f64) -> HollowSettings {
    HollowSettings {
        resolution_mm: Some(RESOLUTION),
        infill: Some(InfillSettings {
            interval_mm,
            density,
            ..InfillSettings::default()
        }),
        ..HollowSettings::default()
    }
}

/// Whether the blocks for every `(spacing mm, density)` in `values` are
/// made; those not yet started are started, each on a thread of its own.
pub(super) fn swept_ready(values: &[(f64, f64)]) -> bool {
    let mut all = true;
    for &(interval, density) in values {
        let k = key(interval, density);
        if SWEPT.lock().is_ok_and(|m| m.contains_key(&k)) {
            continue;
        }
        all = false;
        if SWEPT_STARTED.lock().is_ok_and(|mut s| s.insert(k)) {
            std::thread::spawn(move || {
                let b = Arc::new(make_with(&swept_settings(interval, density)));
                if let Ok(mut m) = SWEPT.lock() {
                    m.insert(k, b);
                }
            });
        }
    }
    all
}

/// The block with struts `interval_mm` apart filling `density` of the
/// hollow, seen from the front, the struts marked (made now if it is not
/// yet).
pub(super) fn swept(interval_mm: f64, density: f64) -> Scene {
    let k = key(interval_mm, density);
    let made = SWEPT.lock().ok().and_then(|m| m.get(&k).cloned());
    let b = made.unwrap_or_else(|| {
        let b = Arc::new(make_with(&swept_settings(interval_mm, density)));
        if let Ok(mut m) = SWEPT.lock() {
            m.insert(k, b.clone());
        }
        b
    });
    Scene {
        parts: vec![
            (b.struts.clone(), Look::Mark),
            (b.walls.clone(), Look::Model),
        ],
        camera: look(Vec3::new(0.0, 0.0, SIDE / 2.0), 62.0, 14.0, 18.0),
        overhangs: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_type_has_real_struts_and_an_open_front() {
        let mut sizes = Vec::new();
        for kind in TYPES {
            let b = make(kind);
            assert!(!b.struts.triangles.is_empty(), "{kind:?}: no struts");
            // Nothing of the walls in front of the cut.
            let front = -SIDE / 2.0;
            let t = settings(kind).wall_thickness_mm;
            for tri in &b.walls.triangles {
                let c = centre(&tri.map(|i| b.walls.positions[i as usize]));
                let in_opening =
                    c.x.abs() < SIDE / 2.0 - t - 0.5 && c.z > t + 0.5 && c.z < SIDE - t - 0.5;
                assert!(
                    !(in_opening && c.y < front + t),
                    "{kind:?}: wall across the opening at {c:?}"
                );
            }
            sizes.push(b.struts.triangles.len());
        }
        // The types differ: the lattice has more strut surface than the
        // pillars, the dense lattice more again.
        assert!(sizes[0] < sizes[1] && sizes[1] < sizes[2], "{sizes:?}");
    }
}
