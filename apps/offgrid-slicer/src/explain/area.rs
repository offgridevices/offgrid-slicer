//! The painted-area cards: a tilted plate high over the plate, its whole
//! underside painted, supported by the app's own area supports
//! (`rs_supports::area_supports`, as Fill painted area does it): the
//! outline row Medium, where it starts Heavy, the inside Light. The
//! supports a card is about are marked.

use std::sync::Arc;

use rs_mesh::{Bvh, Mat4, Mesh, Vec3};
use rs_supports::{AreaRole, AreaStyles, AreaSupportOptions, BuildOptions, SupportPreset};

use super::{Look, Scene, look, slab};

/// Which setting a card sweeps.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Part {
    Outline,
    OutlineSpacing,
    SecondRow,
    SecondRowIn,
    Inside,
    InsideSpacing,
    InsideGap,
    WiderHigher,
    HeavierStart,
}

/// A plate 22 × 14 mm tilted 20°, its lowest edge 6 mm up.
fn plate() -> Mesh {
    let mut m = slab([-11.0, -7.0, 0.0], [11.0, 7.0, 2.0]);
    m.transform(&Mat4::rotation(Vec3::Y, 20f64.to_radians()));
    let low = m.bounds().min.z;
    m.transform(&Mat4::translation(Vec3::new(0.0, 0.0, 6.0 - low)));
    m
}

/// Frame `k` (value `v`) of `part`'s card.
pub(super) fn scene(part: Part, k: usize, v: f64) -> Scene {
    let on = k > 0;
    let mut o = AreaSupportOptions {
        // As the panel starts: the inside a little apart from the outline.
        outline_spacing_mm: 2.5,
        spacing_mm: 2.5,
        ..AreaSupportOptions::default()
    };
    match part {
        Part::Outline => o.outline = on,
        Part::OutlineSpacing => o.outline_spacing_mm = v,
        Part::SecondRow => o.second_row_mm = on.then_some(1.5),
        Part::SecondRowIn => o.second_row_mm = Some(v),
        Part::Inside => o.inside = on,
        Part::InsideSpacing => o.spacing_mm = v,
        Part::InsideGap => o.inside_gap_mm = v,
        Part::WiderHigher => o.height_spread = v,
        Part::HeavierStart => o.start_share = v / 100.0,
    }
    let model = plate();
    let bvh = Bvh::build(&model);
    let painted: Vec<u32> = (0..model.triangles.len() as u32)
        .filter(|&t| model.face_normal(t as usize).z < -0.3)
        .collect();
    let [outline, start, inside] = [
        SupportPreset::Medium,
        SupportPreset::Heavy,
        SupportPreset::Light,
    ]
    .map(SupportPreset::settings);
    let styles = AreaStyles {
        outline: &outline,
        start: &start,
        inside: &inside,
    };
    let r = rs_supports::area_supports(&model, &bvh, &painted, Some("m".into()), &styles, &o);
    let marked = |role: AreaRole| match part {
        Part::Outline | Part::OutlineSpacing | Part::SecondRow | Part::SecondRowIn => {
            role != AreaRole::Inside
        }
        Part::Inside | Part::InsideSpacing | Part::InsideGap => role == AreaRole::Inside,
        Part::WiderHigher => true,
        Part::HeavierStart => role == AreaRole::Start,
    };
    let options = BuildOptions::default();
    let built = rs_supports::SupportBuilder::new(&r.supports, &options);
    let (mut mark, mut rest) = (Mesh::default(), Mesh::default());
    for (i, role) in r.roles.iter().enumerate() {
        if marked(*role) { &mut mark } else { &mut rest }.append(&built.support_mesh(i));
    }
    Scene {
        parts: vec![
            (Arc::new(rest), Look::Support),
            (Arc::new(mark), Look::Mark),
            (Arc::new(model), Look::Model),
        ],
        // From below the plate's lower edge, so the underside's supports
        // show.
        camera: look(Vec3::new(0.0, 0.0, 7.0), 60.0, 200.0, 14.0),
        overhangs: None,
    }
}

// ----- Supports by hand -----------------------------------------------------------

/// A support under `model` straight above `(x, y)` on the plate, Medium,
/// built as the app adds one (`rs_supports::support_at`); none where the
/// model is not over that point.
fn by_hand(model: &Mesh, bvh: &Bvh, x: f64, y: f64) -> Option<Mesh> {
    let hit = bvh.ray_cast(Vec3::new(x, y, -1.0), Vec3::Z, 100.0)?;
    let n = model.face_normal(hit.triangle as usize);
    let options = BuildOptions::default();
    Some(
        super::support(
            model,
            hit.point,
            n,
            SupportPreset::Medium.settings(),
            &options,
        )
        .0,
    )
}

/// A row of supports drawn under a flat plate along a 16 mm line, one
/// every `gap` mm as Draw places them.
pub(super) fn drawn(gap: f64) -> Scene {
    let model = slab([-11.0, -7.0, 8.0], [11.0, 7.0, 10.0]);
    let bvh = Bvh::build(&model);
    let mut row = Mesh::default();
    let mut x = -8.0;
    while x <= 8.0 + 1e-9 {
        if let Some(m) = by_hand(&model, &bvh, x, 0.0) {
            row.append(&m);
        }
        x += gap.max(0.1);
    }
    Scene {
        parts: vec![(Arc::new(row), Look::Mark), (Arc::new(model), Look::Model)],
        camera: look(Vec3::new(0.0, 0.0, 6.0), 46.0, 200.0, 12.0),
        overhangs: None,
    }
}

/// One support added under the tilted plate and, with Mirror on `axis`
/// (0 left–right, 1 front–back), its twin: the point reflected across the
/// model's middle, then found on the surface again, as the tool does it.
pub(super) fn mirrored(axis: Option<usize>) -> Scene {
    let model = plate();
    let bvh = Bvh::build(&model);
    let middle = model.bounds().center();
    let at = [middle.x + 6.0, middle.y + 3.5];
    let one = by_hand(&model, &bvh, at[0], at[1]).unwrap_or_default();
    let mut twin = Mesh::default();
    if let Some(axis) = axis {
        let mut p = at;
        p[axis] = 2.0 * middle[axis] - p[axis];
        twin = by_hand(&model, &bvh, p[0], p[1]).unwrap_or_default();
    }
    Scene {
        parts: vec![
            (Arc::new(one), Look::Support),
            (Arc::new(twin), Look::Mark),
            (Arc::new(model), Look::Model),
        ],
        camera: look(Vec3::new(0.0, 0.0, 7.0), 60.0, 200.0, 30.0),
        overhangs: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn marked(part: Part, k: usize, v: f64) -> usize {
        scene(part, k, v).parts[1].0.triangles.len()
    }

    #[test]
    fn area_scenes_follow_their_setting() {
        assert_eq!(marked(Part::Outline, 0, 0.0), 0, "no outline row");
        assert!(marked(Part::Outline, 1, 0.0) > 0, "an outline row");
        assert_eq!(marked(Part::Inside, 0, 0.0), 0, "no inside");
        assert!(marked(Part::Inside, 1, 0.0) > 0, "inside filled");
        assert!(marked(Part::SecondRow, 1, 0.0) > marked(Part::SecondRow, 0, 0.0));
        assert_eq!(marked(Part::HeavierStart, 0, 0.0), 0);
        assert!(
            marked(Part::HeavierStart, 1, 50.0) > 0,
            "heavier at the start"
        );
        assert!(marked(Part::InsideSpacing, 0, 1.5) > marked(Part::InsideSpacing, 1, 4.0));
        let n = |s: Scene| s.parts[0].0.triangles.len();
        assert!(n(drawn(1.0)) > n(drawn(4.0)), "closer, more");
        let twin = |s: Scene| s.parts[1].0.triangles.len();
        assert_eq!(twin(mirrored(None)), 0);
        assert!(twin(mirrored(Some(0))) > 0 && twin(mirrored(Some(1))) > 0);
    }
}
