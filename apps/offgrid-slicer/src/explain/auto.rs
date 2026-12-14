//! The automatic-support cards' scenes: real supports from the app's own
//! automatic supports (`rs_supports::auto_supports`) and support builder,
//! the supports a card is about in [`Look::Mark`]. Two models: the ball
//! lifted high on tall supports (bracing, branching), and a mushroom, a
//! wide top on a stem over a low base, whose supports would stand on the
//! base (leaning, plate only).

use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use rs_mesh::{Bvh, Mat4, Mesh, Vec3};
use rs_scene::ParametricSupport;
use rs_supports::{AutoSupportOptions, BuildOptions, ParentingOptions, SupportPreset};

use super::{BALL_R, Look, Scene, look, slab};

/// Which setting a card sweeps.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Part {
    Brace,
    BraceAbove,
    Branch,
    BranchReach,
    BranchesPer,
    BranchSecond,
    Trees,
    Lean,
    LeanAtMost,
    PlateOnly,
    IslandSpacing,
    SkipSmall,
    ByLoad,
    MoreTips,
    ExtraSpacing,
    Steadying,
    SteadySpacing,
}

/// Half the mushroom's base, mm.
const BASE: f64 = 7.0;

/// How high the ball stands, mm: tall enough to brace.
const LIFT: f64 = 16.0;

fn ball() -> Mesh {
    let mut m = rs_mesh::shapes::sphere(BALL_R, 96);
    m.transform(&Mat4::translation(Vec3::new(0.0, 0.0, LIFT)));
    m
}

/// A wide top on a stem over a low base: supports under the top's rim
/// would stand on the base.
fn mushroom() -> Mesh {
    let mut m = slab([-BASE, -BASE, 0.0], [BASE, BASE, 5.0]);
    m.append(&slab([-2.5, -2.5, 5.0], [2.5, 2.5, 12.0]));
    m.append(&slab([-11.0, -11.0, 12.0], [11.0, 11.0, 14.0]));
    m
}

/// Where the comb's posts end, mm up.
const POST_END: f64 = 6.0;

/// A bar high over the plate with posts hanging from it, from thin to
/// wide: each post's end is an island.
fn comb() -> Mesh {
    let mut m = slab([-15.0, -4.0, 14.0], [15.0, 4.0, 16.0]);
    for (x, w) in [(-11.0, 0.8), (-6.5, 1.6), (-1.5, 2.6), (7.5, 7.0)] {
        m.append(&slab(
            [x - w / 2.0, -w.min(6.0) / 2.0, POST_END],
            [x + w / 2.0, w.min(6.0) / 2.0, 14.0],
        ));
    }
    m
}

/// A cone hanging point down from a bar: the island at its point grows
/// fast into a heavy part.
fn cone() -> Mesh {
    let mut m = slab([-6.0, -6.0, 14.0], [6.0, 6.0, 16.0]);
    // Sides about 60° from flat: too steep for overhang supports, flat
    // enough for extra tips.
    let mut c = rs_mesh::shapes::frustum(0.4, 3.0, 4.5, 48, 0.0);
    c.transform(&Mat4::translation(Vec3::new(0.0, 0.0, POST_END)));
    m.append(&c);
    m.append(&slab([-1.5, -1.5, POST_END + 4.5], [1.5, 1.5, 14.0]));
    m
}

/// A tall slab leaning out over the plate: its underside is too steep to
/// need support, but the slab may sway.
fn leaning() -> Mesh {
    let mut m = slab([-6.0, -1.5, 0.0], [6.0, 1.5, 24.0]);
    m.transform(&Mat4::rotation(Vec3::Y, 24f64.to_radians()));
    let low = m.bounds().min.z;
    m.transform(&Mat4::translation(Vec3::new(0.0, 0.0, 1.0 - low)));
    m
}

/// Frame `k` (value `v`) of `part`'s card.
pub(super) fn scene(part: Part, k: usize, v: f64) -> Scene {
    let on = k > 0;
    let mut o = AutoSupportOptions::for_preset(SupportPreset::Medium);
    // Each card shows its own setting alone: the grid, braces, steadying
    // tips and island sizing the defaults turn on stay off unless the card
    // is about them.
    o.grid_mm = None;
    o.brace_above_mm = None;
    o.secondary = None;
    o.steadying = None;
    o.sizing = None;
    let model = match part {
        Part::Lean | Part::LeanAtMost | Part::PlateOnly => mushroom(),
        Part::IslandSpacing | Part::SkipSmall | Part::ByLoad => comb(),
        Part::MoreTips | Part::ExtraSpacing => cone(),
        Part::Steadying | Part::SteadySpacing => leaning(),
        _ => ball(),
    };
    // The island cards: islands alone, so their own supports show.
    if matches!(
        part,
        Part::IslandSpacing | Part::SkipSmall | Part::ByLoad | Part::MoreTips | Part::ExtraSpacing
    ) {
        o.support_overhangs = false;
    }
    match part {
        Part::Brace => o.brace_above_mm = on.then_some(10.0),
        Part::BraceAbove => o.brace_above_mm = Some(v),
        Part::Branch => o.parenting = on.then(ParentingOptions::default),
        Part::BranchReach => {
            o.parenting = Some(ParentingOptions {
                max_horizontal_mm: v,
                ..ParentingOptions::default()
            })
        }
        Part::BranchesPer => {
            o.parenting = Some(ParentingOptions {
                max_children: v as usize,
                ..ParentingOptions::default()
            })
        }
        Part::BranchSecond => {
            o.parenting = Some(ParentingOptions {
                second_parent: on,
                ..ParentingOptions::default()
            })
        }
        Part::Trees => {
            o.parenting = Some(ParentingOptions {
                tree: on,
                ..ParentingOptions::default()
            })
        }
        Part::Lean => o.max_lean_deg = on.then_some(rs_supports::DEFAULT_MAX_LEAN_DEG),
        Part::LeanAtMost => o.max_lean_deg = Some(v),
        // Upright: the rim's supports stand on the base.
        Part::PlateOnly => o.max_lean_deg = None,
        Part::IslandSpacing => o.min_tip_spacing_mm = v,
        Part::SkipSmall => o.min_island_area_mm2 = v,
        Part::ByLoad => o.sizing = on.then(rs_supports::LoadSizing::default),
        Part::MoreTips => o.secondary = on.then(rs_supports::SecondaryOptions::default),
        Part::ExtraSpacing => {
            let mut s = rs_supports::SecondaryOptions::default();
            for size in &mut s.sizes {
                size.spacing_mm = v;
            }
            o.secondary = Some(s);
        }
        Part::Steadying => o.steadying = on.then(rs_supports::SteadyingOptions::default),
        Part::SteadySpacing => {
            o.steadying = Some(rs_supports::SteadyingOptions {
                spacing_mm: v,
                ..Default::default()
            })
        }
    }
    let mut supports = place(&model, &o);
    if part == Part::PlateOnly && on {
        crate::support_placement::drop_with_dependents(&mut supports, |s| s.stands_on_model());
    }
    // The supports the card is about.
    let marked = |s: &ParametricSupport| match part {
        Part::Brace | Part::BraceAbove => s.parent_tip_id.is_some() && s.parent_base_id.is_some(),
        // Over the base, yet standing on the plate: leaned round it.
        Part::Lean | Part::LeanAtMost => {
            s.tip[0].abs() < BASE && s.tip[1].abs() < BASE && !s.base_on_model
        }
        Part::PlateOnly => s.stands_on_model(),
        Part::IslandSpacing | Part::SkipSmall | Part::ByLoad => true,
        // Off the island's own point: the extra tips.
        Part::MoreTips | Part::ExtraSpacing => s.tip[2] > POST_END + 0.5,
        Part::Steadying | Part::SteadySpacing => {
            s.settings.as_ref() == Some(&rs_supports::steadying_settings())
        }
        _ => s.parent_base_id.is_some(),
    };
    let options = BuildOptions::default();
    let built = rs_supports::SupportBuilder::new(&supports, &options);
    let (mut mark, mut rest) = (Mesh::default(), Mesh::default());
    for (i, s) in supports.iter().enumerate() {
        if marked(s) { &mut mark } else { &mut rest }.append(&built.support_mesh(i));
    }
    let middle = model.bounds().center();
    Scene {
        parts: vec![
            (Arc::new(rest), Look::Support),
            (Arc::new(mark), Look::Mark),
            (Arc::new(model), Look::Model),
        ],
        camera: if matches!(part, Part::Steadying | Part::SteadySpacing) {
            look(Vec3::new(0.0, 0.0, middle.z), 95.0, 200.0, 14.0)
        } else {
            look(Vec3::new(0.0, 0.0, middle.z * 0.6), 72.0, 200.0, 14.0)
        },
        overhangs: None,
    }
}

/// Automatic supports for `model` with `o`, ids given.
fn place(model: &Mesh, o: &AutoSupportOptions) -> Vec<ParametricSupport> {
    let bvh = Bvh::build(model);
    let cancel = AtomicBool::new(false);
    rs_supports::auto_supports(model, &bvh, Some("m".into()), o, &|_| {}, &cancel)
        .map(|r| r.supports)
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn marked(part: Part, k: usize, v: f64) -> usize {
        scene(part, k, v).parts[1].0.triangles.len()
    }

    #[test]
    fn automatic_support_scenes_follow_their_setting() {
        assert_eq!(marked(Part::Brace, 0, 0.0), 0, "no braces off");
        assert!(marked(Part::Brace, 1, 0.0) > 0, "braces on");
        assert_eq!(marked(Part::Branch, 0, 0.0), 0, "no branches off");
        assert!(marked(Part::Branch, 1, 0.0) > 0, "branches on");
        assert!(marked(Part::PlateOnly, 0, 0.0) > 0, "supports on the base");
        assert_eq!(marked(Part::PlateOnly, 1, 0.0), 0, "none on the base");
        assert_eq!(marked(Part::Lean, 0, 0.0), 0, "none lean off");
        assert!(marked(Part::Lean, 1, 0.0) > 0, "some lean on");
        assert!(marked(Part::SkipSmall, 0, 0.0) > marked(Part::SkipSmall, 1, 3.0));
        assert_eq!(marked(Part::MoreTips, 0, 0.0), 0, "no extra tips off");
        assert!(marked(Part::MoreTips, 1, 0.0) > 0, "extra tips on");
        assert_eq!(marked(Part::Steadying, 0, 0.0), 0, "no steadying off");
        assert!(marked(Part::Steadying, 1, 0.0) > 0, "steadying on");
    }
}
