//! Searching orientations: a global sweep over down directions, then a
//! local pattern search around the best few.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use rayon::prelude::*;
use rs_mesh::{Mat4, Mesh, Vec3};

use crate::OrientError;
use crate::features::{FeatureVector, MeasureParams, Metrics, Prepared, Scale, fibonacci_sphere};
use crate::fit::{Outline, Room};
use crate::model::{Heuristic, OrientModel, Preset};
use crate::rotation::{down_for_rotation, euler_deg, rotation_for_down};
use crate::standard::{Standard, first_best};
use crate::trial::{
    FINAL_TRIALS, MEASURABLY_LESS, QUICK_STEP_MM, Trial, TrialOptions, run_trial, suction_cups,
};

/// At most this many of the standard rule's best ways up are checked for
/// suction cups (see [`Orienter::without_cups`]).
pub const CUP_CHECKS: usize = 6;

/// How [`auto_orient`] chooses the way up.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Method {
    /// The standard rule ([`crate::standard`]): a short list of ways up in
    /// the model's principal frame, the one leaving the least area needing
    /// support. Fast on any mesh; `model`, `trial` and the sweep settings
    /// are not used.
    #[default]
    Standard,
    /// A sweep over the sphere scored by `model`, refined, then (with
    /// `trial`) trial supports on the best few.
    Search,
}

/// Auto-orient settings.
#[derive(Clone)]
pub struct OrientOptions {
    /// How the way up is chosen.
    pub method: Method,
    /// Downward surfaces tilted less than this from horizontal need supports
    /// (the resin profile's support angle).
    pub overhang_angle_deg: f64,
    /// How far supports lift the model off the plate; 0 = printed straight
    /// on the plate (faces touching the plate then need no supports).
    pub lift_mm: f64,
    /// Down directions tried in the global sweep (Fibonacci sphere).
    pub sphere_candidates: usize,
    /// Also try putting the largest flat areas face down (this many).
    pub flat_face_candidates: usize,
    /// Best distinct candidates refined by local search.
    pub refine_seeds: usize,
    /// Support rays per candidate.
    pub support_samples: usize,
    /// Suction-cup probes per candidate; 0 turns the check off.
    pub suction_samples: usize,
    /// Scores the candidates (lower is better).
    pub model: Arc<dyn OrientModel>,
    /// Choose between the refined best few, the orientation as given and
    /// the six axis orientations by placing trial supports on each
    /// ([`crate::trial`]). `None` picks the best model score instead.
    pub trial: Option<TrialOptions>,
    /// The space the model must fit in (the build volume less margins and
    /// the support lift). When set, only orientations that fit are chosen,
    /// if any do; the result is also turned about Z to fit.
    pub room: Option<Room>,
}

impl std::fmt::Debug for OrientOptions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OrientOptions")
            .field("method", &self.method)
            .field("overhang_angle_deg", &self.overhang_angle_deg)
            .field("lift_mm", &self.lift_mm)
            .field("sphere_candidates", &self.sphere_candidates)
            .field("flat_face_candidates", &self.flat_face_candidates)
            .field("refine_seeds", &self.refine_seeds)
            .field("support_samples", &self.support_samples)
            .field("suction_samples", &self.suction_samples)
            .field("model", &self.model.name())
            .field("trial", &self.trial)
            .field("room", &self.room)
            .finish()
    }
}

impl Default for OrientOptions {
    fn default() -> Self {
        Self {
            method: Method::default(),
            overhang_angle_deg: 45.0,
            lift_mm: 5.0,
            sphere_candidates: 256,
            flat_face_candidates: 12,
            refine_seeds: 6,
            support_samples: 256,
            suction_samples: 48,
            model: Arc::new(Heuristic::default()),
            trial: Some(TrialOptions::default()),
            room: None,
        }
    }
}

/// One scored orientation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Evaluation {
    /// Model-frame direction that points at the plate.
    pub down: Vec3,
    /// Object rotation that realises it.
    pub rotation: Mat4,
    pub metrics: Metrics,
    pub features: FeatureVector,
    /// Model score, lower is better.
    pub score: f64,
    /// Per-feature contributions, when the model is additive.
    pub terms: Option<FeatureVector>,
    /// Trial supports, for the candidates that had them.
    pub trial: Option<Trial>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct OrientResult {
    /// The new object rotation (replaces the old one; re-seat the object on
    /// the plate afterwards).
    pub rotation: Mat4,
    /// The same as Euler degrees `[x, y, z]`, `R = Rz · Ry · Rx`.
    pub euler_deg: [f64; 3],
    pub best: Evaluation,
    /// The mesh as given (identity rotation), for comparison, with its
    /// final trial supports when it fit the plate.
    pub original: Evaluation,
    pub candidates_evaluated: usize,
    /// Distinct orientations that got trial supports (0 without the trial
    /// step).
    pub trials: usize,
    /// How it was chosen.
    pub method: Method,
    /// Name of the scorer used.
    pub model: String,
}

/// A mesh prepared for evaluating orientations.
pub struct Orienter {
    prepared: Prepared,
    /// The mesh, kept for trial supports.
    mesh: Option<Mesh>,
    params: MeasureParams,
    model: Arc<dyn OrientModel>,
    opts: OrientOptions,
    evaluated: AtomicUsize,
    /// The model's outline, to tell which orientations fit `opts.room`.
    outline: Option<Outline>,
    /// Only orientations that fit are wanted (set once some are known to).
    must_fit: AtomicBool,
}

impl Orienter {
    /// Prepare `mesh`, given in the object's own frame (unrotated): the
    /// rotations found are the object's absolute rotation.
    pub fn new(mesh: &Mesh, opts: &OrientOptions) -> Result<Self, OrientError> {
        if mesh
            .positions
            .iter()
            .any(|p| !p.iter().all(|v| v.is_finite()))
        {
            return Err(OrientError::InvalidMesh);
        }
        let prepared = Prepared::new(mesh).ok_or(OrientError::EmptyMesh)?;
        Ok(Self {
            prepared,
            mesh: (opts.trial.is_some() || opts.method == Method::Standard).then(|| mesh.clone()),
            params: MeasureParams::new(
                opts.overhang_angle_deg,
                opts.lift_mm,
                opts.support_samples,
                opts.suction_samples,
            ),
            model: Arc::clone(&opts.model),
            opts: opts.clone(),
            evaluated: AtomicUsize::new(0),
            outline: opts.room.map(|_| Outline::of(mesh)),
            must_fit: AtomicBool::new(false),
        })
    }

    /// The constants features are normalised by.
    pub fn scale(&self) -> Scale {
        self.prepared.scale
    }

    /// Measurements and features of one down direction, unscored.
    pub fn measure(&self, down: Vec3) -> (Metrics, FeatureVector) {
        let m = self.prepared.measure(down.normalized(), &self.params);
        (m, m.features(&self.prepared.scale))
    }

    /// Score an existing object rotation.
    pub fn evaluate_rotation(&self, rotation: &Mat4) -> Result<Evaluation, OrientError> {
        let mut e = self
            .evaluate_downs(&[down_for_rotation(rotation)])?
            .remove(0);
        e.rotation = *rotation;
        Ok(e)
    }

    /// Score down directions (in parallel).
    pub fn evaluate_downs(&self, downs: &[Vec3]) -> Result<Vec<Evaluation>, OrientError> {
        let measured: Vec<(Vec3, Metrics, FeatureVector)> = downs
            .par_iter()
            .map(|d| {
                let d = d.normalized();
                let (m, f) = self.measure(d);
                (d, m, f)
            })
            .collect();
        self.evaluated.fetch_add(downs.len(), Ordering::Relaxed);
        let feats: Vec<FeatureVector> = measured.iter().map(|m| m.2).collect();
        let scores = self.model.score(&feats)?;
        if scores.len() != feats.len() {
            return Err(OrientError::Model(format!(
                "{} returned {} scores for {} candidates",
                self.model.name(),
                scores.len(),
                feats.len()
            )));
        }
        Ok(measured
            .into_iter()
            .zip(scores)
            .map(|((down, metrics, features), score)| Evaluation {
                down,
                rotation: rotation_for_down(down),
                metrics,
                features,
                score: if score.is_nan() { f64::INFINITY } else { score },
                terms: self.model.terms(&features),
                trial: None,
            })
            .collect())
    }

    /// Whether `rotation` fits the room (always, without one).
    fn fits(&self, rotation: &Mat4) -> bool {
        match (&self.outline, self.opts.room) {
            (Some(o), Some(room)) => o.roughly_fits(rotation, room),
            _ => true,
        }
    }

    /// Of `list`, the orientations wanted: those that fit, once fitting is
    /// required.
    fn wanted(&self, list: Vec<Evaluation>) -> Vec<Evaluation> {
        if self.must_fit.load(Ordering::Relaxed) {
            list.into_iter()
                .filter(|e| self.fits(&e.rotation))
                .collect()
        } else {
            list
        }
    }

    /// Search for the best orientation. `progress` gets 0..=1.
    pub fn run(
        &self,
        progress: &(dyn Fn(f64) + Sync),
        cancel: &AtomicBool,
    ) -> Result<OrientResult, OrientError> {
        let check = || {
            if cancel.load(Ordering::Relaxed) {
                Err(OrientError::Cancelled)
            } else {
                Ok(())
            }
        };
        check()?;
        if self.opts.method == Method::Standard {
            return self.run_standard(progress, check);
        }
        let original = self.evaluate_rotation(&Mat4::IDENTITY)?;
        let mut downs = fibonacci_sphere(self.opts.sphere_candidates.max(6));
        downs.extend(self.prepared.flat_normals(self.opts.flat_face_candidates));
        downs.push(original.down);
        let mut sweep = self.evaluate_downs(&downs)?;
        if let (Some(outline), Some(room)) = (&self.outline, self.opts.room) {
            if sweep.iter().any(|e| self.fits(&e.rotation)) {
                self.must_fit.store(true, Ordering::Relaxed);
                sweep = self.wanted(sweep);
            } else if let Some(r) = outline.fitting_rotation(&Mat4::IDENTITY, room) {
                // Only a narrow range of tilts fits: start from one.
                self.must_fit.store(true, Ordering::Relaxed);
                sweep = vec![self.evaluate_rotation(&r)?];
            }
        }
        progress(0.3);
        check()?;
        sweep.sort_by(|a, b| a.score.total_cmp(&b.score));
        let mut seeds: Vec<Evaluation> = Vec::new();
        let min_sep = 15f64.to_radians().cos();
        for e in sweep {
            if seeds.len() >= self.opts.refine_seeds.max(1) {
                break;
            }
            if seeds.iter().all(|s| s.down.dot(e.down) < min_sep) {
                seeds.push(e);
            }
        }
        // Start at half the sweep's spacing; stop below 0.5°.
        let spacing = (4.0 * std::f64::consts::PI / downs.len() as f64).sqrt();
        let done = AtomicUsize::new(0);
        let total = seeds.len();
        let refined: Vec<Result<Evaluation, OrientError>> = seeds
            .into_par_iter()
            .map(|seed| {
                let r = self.refine(seed, spacing * 0.5, &check);
                let n = done.fetch_add(1, Ordering::Relaxed) + 1;
                progress(0.3 + 0.3 * n as f64 / total as f64);
                r
            })
            .collect();
        let mut shortlist = Vec::with_capacity(refined.len() + 7);
        for r in refined {
            shortlist.push(r?);
        }
        let (best, given, trials) = self.choose(shortlist, &original, progress, cancel)?;
        let original = Evaluation {
            trial: given.and_then(|g| g.trial),
            ..original
        };
        // Turned (or nudged) to fit, when it can be.
        let rotation = match (&self.outline, self.opts.room) {
            (Some(o), Some(room)) => o
                .fitting_rotation(&best.rotation, room)
                .unwrap_or(best.rotation),
            _ => best.rotation,
        };
        Ok(OrientResult {
            rotation,
            euler_deg: euler_deg(&rotation),
            best,
            original,
            candidates_evaluated: self.evaluated.load(Ordering::Relaxed),
            trials,
            method: Method::Search,
            model: self.model.name(),
        })
    }

    /// [`Method::Standard`]: the first way up of the standard list with the
    /// least area needing support, of those that fit the room when any do.
    /// The best and the orientation as given are measured on the full mesh
    /// for the result; their scores are the rule's areas (mm²).
    fn run_standard(
        &self,
        progress: &(dyn Fn(f64) + Sync),
        check: impl Fn() -> Result<(), OrientError>,
    ) -> Result<OrientResult, OrientError> {
        let rule = Standard::new(
            &self.prepared,
            self.opts.overhang_angle_deg,
            self.opts.lift_mm > 0.0,
        );
        let ranked = rule.ranked();
        progress(0.6);
        check()?;
        let fitting: Vec<(Vec3, f64)> = ranked
            .iter()
            .copied()
            .filter(|&(up, _)| self.fits(&rotation_for_down(-up)))
            .collect();
        let pool = if fitting.is_empty() {
            &ranked
        } else {
            &fitting
        };
        let (up, area) = self.without_cups(pool, &check)?;
        let mut best = self.evaluate_downs(&[-up])?.remove(0);
        best.score = area;
        best.terms = None;
        let mut original = self.evaluate_rotation(&Mat4::IDENTITY)?;
        original.score = rule.score(-original.down);
        original.terms = None;
        progress(0.9);
        let rotation = match (&self.outline, self.opts.room) {
            (Some(o), Some(room)) => o
                .fitting_rotation(&best.rotation, room)
                .unwrap_or(best.rotation),
            _ => best.rotation,
        };
        Ok(OrientResult {
            rotation,
            euler_deg: euler_deg(&rotation),
            best,
            original,
            candidates_evaluated: ranked.len(),
            trials: 0,
            method: Method::Standard,
            model: "standard".into(),
        })
    }

    /// Of `pool` (ways up and their areas needing support, in list order),
    /// the best that leaves no suction cup: a cup pulls on the part every
    /// layer, which no saving in supports is worth. The ways up are checked
    /// best first with the slicer's own detector, at most [`CUP_CHECKS`];
    /// when all of those seal a cup (or the model is too large for the
    /// detector), the best.
    fn without_cups(
        &self,
        pool: &[(Vec3, f64)],
        check: &impl Fn() -> Result<(), OrientError>,
    ) -> Result<(Vec3, f64), OrientError> {
        let first = first_best(pool).ok_or(OrientError::EmptyMesh)?;
        let Some(mesh) = &self.mesh else {
            return Ok(pool[first]);
        };
        // Best first; ties keep list order.
        let mut order: Vec<usize> = (0..pool.len()).collect();
        order.sort_by(|&a, &b| pool[a].1.total_cmp(&pool[b].1).then(a.cmp(&b)));
        order.retain(|&i| i != first);
        order.insert(0, first);
        for &i in order.iter().take(CUP_CHECKS) {
            check()?;
            let mut placed = mesh.transformed(&rotation_for_down(-pool[i].0));
            let low = placed.bounds().min.z;
            placed.transform(&Mat4::translation(Vec3::new(
                0.0,
                0.0,
                self.opts.lift_mm - low,
            )));
            match suction_cups(&placed) {
                Some((0, _)) => return Ok(pool[i]),
                Some(_) => {}
                None => break,
            }
        }
        Ok(pool[first])
    }

    /// The best of the refined `shortlist`: with trial supports, the
    /// lowest trial cost among it, the orientation as given and the six
    /// axis orientations; otherwise the lowest model score. Returns it, the
    /// orientation as given with its final trial (when it had one) and how
    /// many trials ran.
    fn choose(
        &self,
        mut shortlist: Vec<Evaluation>,
        original: &Evaluation,
        progress: &(dyn Fn(f64) + Sync),
        cancel: &AtomicBool,
    ) -> Result<(Evaluation, Option<Evaluation>, usize), OrientError> {
        let (Some(trial), Some(mesh)) = (&self.opts.trial, &self.mesh) else {
            let best = shortlist
                .into_iter()
                .min_by(|a, b| a.score.total_cmp(&b.score))
                .ok_or(OrientError::EmptyMesh)?;
            return Ok((best, None, 0));
        };
        let axes = [Vec3::X, -Vec3::X, Vec3::Y, -Vec3::Y, Vec3::Z, -Vec3::Z];
        shortlist.push(*original);
        shortlist.extend(self.evaluate_downs(&axes)?);
        let shortlist = self.wanted(shortlist);
        // Drop near-duplicates (within 3°), keeping the first.
        let same = 3f64.to_radians().cos();
        let mut distinct: Vec<Evaluation> = Vec::with_capacity(shortlist.len());
        for e in shortlist {
            if distinct.iter().all(|d| d.down.dot(e.down) < same) {
                distinct.push(e);
            }
        }
        let tried = distinct.len();
        // The orientation as given (if it fits) gets a final trial too.
        let as_given = |e: &Evaluation| e.down.dot(original.down) >= same;
        let given = distinct.iter().find(|e| as_given(e)).copied();
        // At most: one more for a way up without a suction cup.
        let total = tried + FINAL_TRIALS.min(tried) + 1 + usize::from(given.is_some());
        let done = AtomicUsize::new(0);
        let tick = || {
            let n = done.fetch_add(1, Ordering::Relaxed) + 1;
            progress(0.6 + 0.4 * n as f64 / total as f64);
        };
        let round = |list: Vec<Evaluation>,
                     step: f64,
                     check: bool|
         -> Result<Vec<Evaluation>, OrientError> {
            let tried: Vec<Option<Evaluation>> = list
                .into_par_iter()
                .map(|mut e| {
                    e.trial = run_trial(
                        mesh,
                        &e.rotation,
                        self.opts.lift_mm,
                        &e.metrics,
                        trial,
                        step,
                        check,
                        cancel,
                    );
                    tick();
                    e.trial.map(|_| e)
                })
                .collect();
            if cancel.load(Ordering::Relaxed) {
                return Err(OrientError::Cancelled);
            }
            let mut tried: Vec<Evaluation> = tried.into_iter().flatten().collect();
            let cost = |e: &Evaluation| e.trial.map_or(f64::INFINITY, |t| t.cost);
            tried.sort_by(|a, b| {
                cost(a)
                    .total_cmp(&cost(b))
                    .then(a.score.total_cmp(&b.score))
            });
            Ok(tried)
        };
        let mut quick = round(distinct, QUICK_STEP_MM, false)?;
        // The cheapest without a suction cup is tried again too: ways up
        // with one can need fewer supports and fill the last round.
        let no_cup = |e: &Evaluation| e.trial.is_some_and(|t| t.cups == 0);
        let dry = quick.iter().find(|e| no_cup(e)).copied();
        quick.truncate(FINAL_TRIALS);
        if let Some(d) = dry.filter(|_| !quick.iter().any(no_cup)) {
            quick.push(d);
        }
        if let Some(g) = given.filter(|_| !quick.iter().any(as_given)) {
            quick.push(g);
        }
        let finals = round(quick, 0.0, true)?;
        // Balanced or for the best surface, the orientation as given stays
        // unless another is measurably better (see [`better`]); for the fewest
        // supports or the fastest print, any may win. Then the fewest
        // problems, then the lowest cost (`finals` is sorted by cost).
        let given = finals.iter().find(|e| as_given(e)).copied();
        let keep_given = matches!(trial.goal, Preset::Balanced | Preset::BestSurface);
        let problems = |e: &&Evaluation| {
            e.trial
                .and_then(|t| t.safety)
                .map_or(usize::MAX, |s| s.problems)
        };
        let best = match given.filter(|_| keep_given) {
            Some(g) => finals
                .iter()
                .filter(|e| better(e, &g))
                .min_by_key(problems)
                .copied()
                .unwrap_or(g),
            None => finals
                .iter()
                .min_by_key(problems)
                .copied()
                .ok_or(OrientError::EmptyMesh)?,
        };
        Ok((best, given, tried))
    }

    fn refine(
        &self,
        mut cur: Evaluation,
        mut step: f64,
        check: &(dyn Fn() -> Result<(), OrientError> + Sync),
    ) -> Result<Evaluation, OrientError> {
        let min_step = 0.5f64.to_radians();
        for _ in 0..40 {
            if step < min_step {
                break;
            }
            check()?;
            let d = cur.down;
            let side = if d.x.abs() < 0.9 { Vec3::X } else { Vec3::Y };
            let e1 = d.cross(side).normalized();
            let e2 = d.cross(e1);
            let (s, c) = step.sin_cos();
            let ring: Vec<Vec3> = (0..6)
                .map(|k| {
                    let (ps, pc) = (k as f64 * std::f64::consts::FRAC_PI_3).sin_cos();
                    d * c + (e1 * pc + e2 * ps) * s
                })
                .collect();
            let next = self
                .wanted(self.evaluate_downs(&ring)?)
                .into_iter()
                .min_by(|a, b| a.score.total_cmp(&b.score));
            match next {
                Some(n) if n.score < cur.score => cur = n,
                _ => step *= 0.5,
            }
        }
        Ok(cur)
    }
}

/// Whether `e` is measurably better than `given` with trial supports:
/// it holds the print better (fewer problems, or as many and a peel pull
/// on the parts tips hold more than a tenth smaller), or it holds it as
/// well (no more problems, no more pull) and costs more than a tenth less
/// (fewer supports, marks, resin, height). [`MEASURABLY_LESS`] is that
/// tenth.
fn better(e: &Evaluation, given: &Evaluation) -> bool {
    let (Some(t), Some(g)) = (e.trial, given.trial) else {
        return false;
    };
    let (Some(a), Some(b)) = (t.safety, g.safety) else {
        return false;
    };
    let safer = a.problems < b.problems
        || (a.problems == b.problems && a.peak_peel_n < MEASURABLY_LESS * b.peak_peel_n);
    let as_safe = a.problems <= b.problems && a.peak_peel_n <= b.peak_peel_n + 1e-9;
    safer || (as_safe && t.cost < MEASURABLY_LESS * g.cost)
}

/// Find the best orientation for `mesh` (in the object's own, unrotated
/// frame). `progress` gets 0..=1; set `cancel` to stop early.
pub fn auto_orient(
    mesh: &Mesh,
    opts: &OrientOptions,
    progress: &(dyn Fn(f64) + Sync),
    cancel: &AtomicBool,
) -> Result<OrientResult, OrientError> {
    let o = Orienter::new(mesh, opts)?;
    progress(0.05);
    o.run(progress, cancel)
}
