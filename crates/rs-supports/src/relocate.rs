//! Moving one support's base by hand, as the 3-D view's handles and the
//! agent's `move_support` do: to a spot on the plate with room.

use rs_mesh::Bvh;
use rs_scene::ParametricSupport;

use crate::place::PlateFit;

/// The spot nearest `at` (x, y on the plate, within `reach` mm) where `s`
/// can stand on the plate with room: its shaft from its tip join, its
/// plate join and its base disc clear of the model by 0.2 mm, and on a
/// `plate_mm` plate. Rings 1 mm apart, 16 places each, are tried nearest
/// first. `None` when nothing in reach has room, or the tip join is too
/// low for a shaft.
pub fn nearest_base_with_room(
    s: &ParametricSupport,
    bvh: &Bvh,
    at: [f64; 2],
    plate_mm: Option<[f64; 2]>,
    reach: f64,
) -> Option<[f64; 2]> {
    const STEP_MM: f64 = 1.0;
    const DIRECTIONS: u32 = 16;
    let fit = PlateFit::of(s, plate_mm)?;
    if fit.clear(bvh, at[0], at[1]) {
        return Some(at);
    }
    let rings = (reach / STEP_MM).floor() as u32;
    (1..=rings).find_map(|k| {
        let r = STEP_MM * f64::from(k);
        (0..DIRECTIONS).find_map(|j| {
            let a = std::f64::consts::TAU * f64::from(j) / f64::from(DIRECTIONS);
            let (x, y) = (at[0] + r * a.cos(), at[1] + r * a.sin());
            fit.clear(bvh, x, y).then_some([x, y])
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::SupportPreset;
    use crate::layers::Candidate;
    use crate::place::place_tip;
    use rs_mesh::Vec3;
    use rs_mesh::cuboid;

    #[test]
    fn a_moved_base_finds_room_beside_a_block() {
        // A slab 10 mm up and a block on the plate under part of it.
        let mut m = cuboid(Vec3::new(-10.0, -10.0, 10.0), Vec3::new(10.0, 10.0, 12.0));
        m.append(&cuboid(
            Vec3::new(0.0, -10.0, 0.0),
            Vec3::new(10.0, 10.0, 4.0),
        ));
        let bvh = Bvh::build(&m);
        let settings = SupportPreset::Medium.settings();
        let s = place_tip(
            Candidate::on_surface(Vec3::new(-5.0, 0.0, 10.0), -Vec3::Z),
            None,
            &settings,
            &m,
            &bvh,
            Some(35.0),
            None,
        )
        .expect("room under the slab");
        assert!(!s.base_on_model);
        // Asked to stand in the block: it stands just beside it instead.
        let [x, _] = nearest_base_with_room(&s, &bvh, [2.0, 0.0], None, 8.0).unwrap();
        assert!(x < 0.0, "{x}");
        // Room where it is.
        let here = [s.base[0], s.base[1]];
        assert_eq!(
            nearest_base_with_room(&s, &bvh, here, None, 8.0),
            Some(here)
        );
    }
}
