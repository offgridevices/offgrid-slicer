//! Two limits on where automatic supports go, kept in support presets:
//! only supports that stand on the plate, and only where the model is
//! painted. They choose among what automatic placement found; placement
//! itself is unchanged. A support left out takes with it whatever stands
//! or rests on it (branches and braces).

use std::collections::{BTreeSet, HashSet};
use std::sync::Arc;

use rs_mesh::{Bvh, Mat4, Vec3};
use rs_scene::ParametricSupport;

use crate::app::App;
use crate::i18n::trf;

/// How far a tip may sit from the painted surface and still count as on
/// it, mm: tips end on the surface or sink into it by the contact depth.
const TIP_REACH_MM: f64 = 1.0;

/// The limits for one model, taken when placement starts so that the
/// result follows the settings and paint of that moment.
pub struct Rule {
    plate_only: bool,
    /// `Some` when supports keep to the painted area; that holds `None`
    /// when nothing is painted on the model.
    painted: Option<Option<Painted>>,
}

/// The triangles painted on a model, in the world mesh it was painted on.
struct Painted {
    bvh: Arc<Bvh>,
    triangles: BTreeSet<u32>,
    /// From the model where it stands now to where it was painted.
    to_paint: Mat4,
    /// The model's key, as supports name the model their tip is on.
    key: String,
}

/// What [`Rule::apply`] left out, by reason (each with what stood on it).
#[derive(Debug, Default, PartialEq, Eq)]
pub struct LeftOut {
    pub on_model: usize,
    pub unpainted: usize,
    /// Nothing is painted on the model, so it got no supports.
    pub nothing_painted: bool,
}

impl Rule {
    /// The limits the automatic-support settings set for `model`.
    pub fn of(app: &App, model: u64) -> Self {
        let a = &app.supports.auto;
        let painted = a.painted_only.then(|| {
            let now = app.scene.object(model)?.transform;
            let (bvh, triangles, at) = crate::support_tools::painted(app, model)?;
            Some(Painted {
                bvh,
                triangles,
                to_paint: at * now.inverse_affine()?,
                key: crate::supports::obj_key(model),
            })
        });
        Self {
            plate_only: a.plate_only,
            painted,
        }
    }

    /// Whether this rule leaves anything out at all.
    pub fn limits(&self) -> bool {
        self.plate_only || self.painted.is_some()
    }

    /// Drop the supports this rule leaves out, and what stands on them.
    pub fn apply(&self, supports: &mut Vec<ParametricSupport>) -> LeftOut {
        let mut left = LeftOut::default();
        if self.plate_only {
            // A branch's base is on its parent, not the model: it goes only
            // with a parent that goes.
            left.on_model = drop_with_dependents(supports, ParametricSupport::stands_on_model);
        }
        match &self.painted {
            None => {}
            Some(None) => {
                left.nothing_painted = !supports.is_empty();
                left.unpainted = supports.len();
                supports.clear();
            }
            Some(Some(p)) => {
                left.unpainted = drop_with_dependents(supports, |s| !p.holds(s));
            }
        }
        left
    }
}

impl Painted {
    /// Whether the support's tip is on a painted triangle. Tips resting on
    /// another support go with that support.
    fn holds(&self, s: &ParametricSupport) -> bool {
        if s.parent_tip_id.is_some() || s.object_id_tip.as_deref() != Some(self.key.as_str()) {
            return true;
        }
        let [x, y, z] = s.tip;
        let at = self.to_paint.transform_point(Vec3::new(x, y, z));
        self.bvh
            .closest_point(at, TIP_REACH_MM)
            .is_some_and(|c| self.triangles.contains(&c.triangle))
    }
}

impl LeftOut {
    /// Notes for the "left unsupported" list, naming the model.
    pub fn notes(&self, name: &str) -> Vec<String> {
        let mut notes = Vec::new();
        if self.on_model > 0 {
            notes.push(trf(
                "{}: {} support(s) left out: they would stand on the model (Only supports that stand on the plate)",
                &[&name, &self.on_model],
            ));
        }
        if self.nothing_painted {
            notes.push(trf(
                "{}: no supports, as nothing is painted on it (Only where painted): paint where they go with Paint supports",
                &[&name],
            ));
        } else if self.unpainted > 0 {
            notes.push(trf(
                "{}: {} support(s) outside the painted area left out (Only where painted)",
                &[&name, &self.unpainted],
            ));
        }
        notes
    }
}

/// Remove the supports `out` picks and those standing or resting on them,
/// by the parent links placement gave them; how many went.
pub(crate) fn drop_with_dependents(
    supports: &mut Vec<ParametricSupport>,
    out: impl Fn(&ParametricSupport) -> bool,
) -> usize {
    let flagged: Vec<bool> = supports.iter().map(&out).collect();
    if !flagged.contains(&true) {
        return 0;
    }
    let mut gone: HashSet<String> = supports
        .iter()
        .zip(&flagged)
        .filter(|(s, out)| **out && !s.id.is_empty())
        .map(|(s, _)| s.id.clone())
        .collect();
    crate::supports::with_dependents(supports, &mut gone);
    let before = supports.len();
    let mut k = 0;
    supports.retain(|s| {
        let keep = !flagged[k] && !(!s.id.is_empty() && gone.contains(&s.id));
        k += 1;
        keep
    });
    before - supports.len()
}

#[cfg(test)]
mod tests {
    use super::*;
    use rs_mesh::cuboid;

    fn support(id: &str, tip: [f64; 3], on_model: bool) -> ParametricSupport {
        ParametricSupport {
            id: id.into(),
            object_id_tip: Some("1".into()),
            tip,
            base: [tip[0], tip[1], if on_model { 5.0 } else { 0.0 }],
            base_on_model: on_model,
            ..Default::default()
        }
    }

    #[test]
    fn plate_only_drops_supports_on_the_model_and_their_branches() {
        let mut s = vec![
            support("a", [0.0, 0.0, 10.0], false),
            support("b", [5.0, 0.0, 10.0], true),
            ParametricSupport {
                parent_base_id: Some("b".into()),
                ..support("c", [6.0, 0.0, 10.0], false)
            },
            ParametricSupport {
                parent_base_id: Some("a".into()),
                ..support("d", [1.0, 0.0, 10.0], false)
            },
            // A branch marked as on the model, standing on a trunk that
            // stands on the plate, stays.
            ParametricSupport {
                parent_base_id: Some("a".into()),
                ..support("e", [2.0, 0.0, 10.0], true)
            },
        ];
        let rule = Rule {
            plate_only: true,
            painted: None,
        };
        let left = rule.apply(&mut s);
        assert_eq!(left.on_model, 2);
        let ids: Vec<&str> = s.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, ["a", "d", "e"]);
    }

    #[test]
    fn painted_only_keeps_tips_on_painted_triangles() {
        // A 10 mm cube whose bottom (the two triangles facing down) is
        // painted: tips under it stay, tips elsewhere go.
        let mesh = cuboid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0));
        let bvh = Arc::new(Bvh::build(&mesh));
        let bottom: BTreeSet<u32> = (0..mesh.triangles.len() as u32)
            .filter(|&t| mesh.face_normal(t as usize).z < -0.9)
            .collect();
        assert_eq!(bottom.len(), 2);
        let rule = |triangles| Rule {
            plate_only: false,
            painted: Some(Some(Painted {
                bvh: bvh.clone(),
                triangles,
                to_paint: Mat4::IDENTITY,
                key: "1".into(),
            })),
        };
        let mut s = vec![
            support("under", [5.0, 5.0, 0.0], false),
            support("side", [10.0, 5.0, 5.0], false),
            ParametricSupport {
                parent_tip_id: Some("under".into()),
                object_id_tip: None,
                ..support("brace", [20.0, 20.0, 3.0], false)
            },
        ];
        let left = rule(bottom.clone()).apply(&mut s);
        assert_eq!(left.unpainted, 1);
        let ids: Vec<&str> = s.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, ["under", "brace"]);
        // Nothing painted on the model: no supports, and a note says why.
        let mut s = vec![support("under", [5.0, 5.0, 0.0], false)];
        let none = Rule {
            plate_only: false,
            painted: Some(None),
        };
        let left = none.apply(&mut s);
        assert!(s.is_empty() && left.nothing_painted);
        assert_eq!(left.notes("Cube").len(), 1);
        // A painted triangle elsewhere leaves the bottom's tips out.
        let side = (0..mesh.triangles.len() as u32)
            .find(|t| !bottom.contains(t))
            .unwrap();
        let mut s = vec![support("under", [5.0, 5.0, 0.0], false)];
        assert_eq!(rule(BTreeSet::from([side])).apply(&mut s).unpainted, 1);
    }
}
