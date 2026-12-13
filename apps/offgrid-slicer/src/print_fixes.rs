//! Repair for "Check before printing": the problems it can mend in one
//! click, and the mending. Each fix changes the plate in one undo step,
//! says what it did, and shows it on the model: the supports it routed
//! again are selected, the ones it removed are outlined for a moment, and
//! the drain holes it drilled are on the model.

use std::collections::{BTreeSet, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use rs_mesh::Mesh;
use rs_scene::ParametricSupport;

use crate::app::App;
use crate::i18n::{tr, trf};

/// A problem "Check before printing" finds that Repair can mend.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Fix {
    /// Supports passing through a model: routed again clear of it, or
    /// removed where no route is clear.
    Through,
    /// Supports standing exactly on another: the copies removed.
    Stacked,
    /// Closed pockets and suction cups: a drain hole into each.
    Pockets,
    /// Models, supports or a raft reaching outside the printable area, so
    /// the plate is not sliced: arranging the plate brings them all in
    /// (offered only when a dry run says it would,
    /// [`crate::panels::arrange_fits`]).
    Arrange,
}

impl Fix {
    pub const ALL: [Self; 4] = [Self::Stacked, Self::Through, Self::Pockets, Self::Arrange];

    /// Its button, as shown and as an agent clicks it.
    pub fn button(self) -> &'static str {
        match self {
            Self::Through => "Fix supports through the model",
            Self::Stacked => "Remove copied supports",
            Self::Pockets => "Add drain holes to the pockets",
            Self::Arrange => "Arrange the plate",
        }
    }

    /// Its button's words as shown (translated), with the key that does
    /// the same where there is one: "Arrange the plate (A)". Agents click
    /// it by these words.
    pub fn label(self, keys: &std::collections::BTreeMap<String, String>) -> String {
        match self {
            Self::Arrange => {
                crate::keymap::with_key(keys, tr(self.button()), crate::keymap::Action::Arrange)
                    .text()
                    .to_string()
            }
            _ => tr(self.button()).to_string(),
        }
    }

    /// Its name in the agent tools.
    pub fn id(self) -> &'static str {
        match self {
            Self::Through => "through_model",
            Self::Stacked => "copied_supports",
            Self::Pockets => "pockets",
            Self::Arrange => "arrange",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|f| f.id() == id)
    }
}

/// How long removed supports stay outlined after a repair.
const OUTLINE_FOR: Duration = Duration::from_secs(4);

/// What the last repair changed, shown on the model.
#[derive(Default)]
pub struct Shown {
    /// The supports it removed, as they were built, and until when they
    /// stay outlined.
    pub removed: Option<(Arc<Mesh>, Instant)>,
    /// Whether arranging would bring the plate inside the printable area,
    /// for the plate and arrange settings it was found for
    /// ([`crate::panels::arrange_fits`]).
    pub arrange_fits: Option<([u64; 6], bool)>,
}

impl Shown {
    /// The removed supports' outline, while it is shown.
    pub fn outline(&self) -> Option<Arc<Mesh>> {
        self.removed
            .as_ref()
            .filter(|(_, until)| Instant::now() < *until)
            .map(|(m, _)| m.clone())
    }
}

/// Supports standing exactly on another: the later copies, by id.
pub fn copies(app: &App) -> BTreeSet<String> {
    rs_supports::stacked_on(&app.scene.supports)
        .into_iter()
        .zip(&app.scene.supports)
        .filter(|(under, _)| under.is_some())
        .map(|(_, s)| s.id.clone())
        .collect()
}

/// Mend `fixes` in one undo step; returns what was done, in words (also
/// the app's message).
pub fn run(app: &mut App, fixes: &[Fix]) -> String {
    let mut said = Vec::new();
    let mut removed: Vec<Arc<Mesh>> = Vec::new();
    let mut moved: BTreeSet<String> = BTreeSet::new();
    app.one_step(|app| {
        for &fix in fixes {
            match fix {
                Fix::Stacked => {
                    let gone: HashSet<String> = copies(app).into_iter().collect();
                    if !gone.is_empty() {
                        // The copies look like the support they stand on:
                        // nothing to outline.
                        drop_supports(app, &gone);
                        said.push(trf("removed {} copied support(s)", &[&gone.len()]));
                    }
                }
                Fix::Through => {
                    let (rerouted, gone) = through(app, &mut removed);
                    moved.extend(rerouted.iter().cloned());
                    if !rerouted.is_empty() {
                        said.push(trf(
                            "routed {} support(s) clear of the model",
                            &[&rerouted.len()],
                        ));
                    }
                    if gone > 0 {
                        said.push(trf(
                            "removed {} with no clear way down",
                            &[&gone],
                        ));
                    }
                }
                Fix::Arrange => {
                    let before = app.placements.clone();
                    crate::panels::arrange_and_report(app);
                    if app.placements != before
                        && let Some((done, _)) = &app.message
                    {
                        // "Arranged 2 object(s)" goes on lower case.
                        let mut c = done.chars();
                        said.push(
                            c.next()
                                .map(|f| f.to_lowercase().chain(c).collect())
                                .unwrap_or_default(),
                        );
                    }
                }
                Fix::Pockets => {
                    let cups = crate::model_ops::current_cups(app).to_vec();
                    let holes = cups
                        .iter()
                        .filter(|(model, cup)| crate::model_ops::vent(app, *model, cup))
                        .count();
                    if holes > 0 {
                        said.push(trf("drilled {} drain hole(s)", &[&holes]));
                    }
                    let left = cups.len() - holes;
                    if left > 0 {
                        said.push(trf(
                            "the plate closes every way out of {} pocket(s): raise the model on supports",
                            &[&left],
                        ));
                    }
                }
            }
        }
        !said.is_empty()
    });
    let any_moved = !moved.is_empty();
    if any_moved {
        app.supports.edit.selected = moved;
    }
    if !removed.is_empty() {
        let mut all = Mesh::default();
        for m in &removed {
            all.append(m);
        }
        app.print_fixes.removed = Some((Arc::new(all), Instant::now() + OUTLINE_FOR));
    }
    let text = if said.is_empty() {
        tr("Nothing to repair").to_string()
    } else {
        let mut t = trf("Repaired: {}", &[&said.join("; ")]);
        if any_moved {
            t.push_str(". ");
            t.push_str(tr("The supports routed again are selected"));
        }
        t
    };
    app.message = Some((text.clone(), false));
    text
}

/// Remove supports `gone` and those standing on them (no undo step).
fn drop_supports(app: &mut App, gone: &HashSet<String>) {
    let mut gone = gone.clone();
    crate::supports::with_dependents(&app.scene.supports, &mut gone);
    app.scene.supports.retain(|s| !gone.contains(&s.id));
    app.supports.edit.selected.retain(|id| !gone.contains(id));
    app.changed();
}

/// Route each support found passing through a model again, as a click
/// at its tip would (supports standing on it go with it, routed alone);
/// remove one whose new route still passes through. Returns the ids
/// routed again, and how many were removed; the removed ones' meshes go to
/// `removed`.
fn through(app: &mut App, removed: &mut Vec<Arc<Mesh>>) -> (Vec<String>, usize) {
    crate::support_filters::ensure_checked(app);
    let mut ids: HashSet<String> = app.supports.edit.inside.iter().cloned().collect();
    if ids.is_empty() {
        return (Vec::new(), 0);
    }
    crate::supports::with_dependents(&app.scene.supports, &mut ids);
    let built = crate::supports::shown(app).supports.clone();
    let mut rerouted = Vec::new();
    let mut gone = HashSet::new();
    // Plate order: a support before those standing on it.
    let todo: Vec<(usize, ParametricSupport)> = app
        .scene
        .supports
        .iter()
        .enumerate()
        .filter(|(_, s)| ids.contains(&s.id))
        .map(|(k, s)| (k, s.clone()))
        .collect();
    for (k, old) in todo {
        let routed = crate::supports::object_of(&old).and_then(|object| {
            let settings = old
                .settings
                .clone()
                .unwrap_or_else(|| app.supports.settings.clone());
            let r = crate::supports::route(app, object, old.tip, old.tip_normal, settings).ok()?;
            let mut s = r.support;
            s.id = old.id.clone();
            s.auto = old.auto;
            s.extra = old.extra.clone();
            crate::supports::mark_cavity(app, std::slice::from_mut(&mut s));
            (!crate::support_filters::would_pass_through(app, &s)).then_some(s)
        });
        match routed {
            Some(s) => {
                if let Some(slot) = app.scene.supports.iter_mut().find(|x| x.id == s.id) {
                    *slot = s;
                    rerouted.push(old.id);
                }
            }
            None => {
                if let Some(m) = built.get(k) {
                    removed.push(m.clone());
                }
                gone.insert(old.id);
            }
        }
    }
    let n = gone.len();
    if n > 0 {
        app.scene.supports.retain(|s| !gone.contains(&s.id));
        app.supports.edit.selected.retain(|id| !gone.contains(id));
    }
    app.changed();
    (rerouted, n)
}
