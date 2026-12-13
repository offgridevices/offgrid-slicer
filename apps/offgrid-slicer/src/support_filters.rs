//! Show, hide and select supports by kind (light, medium, heavy, mini,
//! branch, brace, passing through the model, inside a hollow model, or
//! standing on a model), hide the selected ones, and find supports that
//! pass through a model (support visibility filters and collision check).
//! Hiding is only for
//! looking: hidden supports are still printed.

use crate::i18n::tr;
use std::collections::BTreeSet;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::{Duration, Instant};

use eframe::egui;
use rs_mesh::{Bvh, Mesh};
use rs_scene::{ParametricSupport, SupportSettings};

use crate::app::App;
use crate::ui_kit::tokens::text;
use crate::ui_kit::{Button, Checkbox, Text};
use crate::{rows, theme};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Group {
    Light,
    Medium,
    Heavy,
    Mini,
    /// Its base stands on another support.
    Branch,
    /// Its tip rests on another support.
    Brace,
    /// Found passing through a model.
    Inside,
    /// Holds a hollow model up from inside its cavity.
    Cavity,
    /// Stands on a model rather than the plate (not in a cavity): the
    /// supports that can leave marks on the model's own surface.
    OnModel,
}

impl Group {
    pub const ALL: [Self; 9] = [
        Self::Light,
        Self::Medium,
        Self::Heavy,
        Self::Mini,
        Self::Branch,
        Self::Brace,
        Self::Inside,
        Self::Cavity,
        Self::OnModel,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Light => "Light",
            Self::Medium => "Medium",
            Self::Heavy => "Heavy",
            Self::Mini => "Mini",
            Self::Branch => "Branches",
            Self::Brace => "Braces",
            Self::Inside => "Through the model",
            Self::Cavity => "Inside hollow models",
            Self::OnModel => "Standing on a model",
        }
    }
}

/// Weight from the tip's contact diameter (the presets' 0.3, 0.6 and
/// 1.0 mm sit well inside these bands).
fn weight(settings: &SupportSettings) -> Group {
    match settings.tip.as_ref().map(|t| t.point_diameter) {
        Some(d) if d < 0.45 => Group::Light,
        Some(d) if d >= 0.8 => Group::Heavy,
        _ => Group::Medium,
    }
}

/// The groups `s` belongs to.
pub fn groups_of(app: &App, s: &ParametricSupport) -> Vec<Group> {
    let mut g = vec![weight(
        s.settings.as_ref().unwrap_or(&app.supports.settings),
    )];
    if s.mini {
        g.push(Group::Mini);
    }
    if s.parent_base_id.is_some() {
        g.push(Group::Branch);
    }
    if s.parent_tip_id.is_some() {
        g.push(Group::Brace);
    }
    if app.supports.edit.inside.contains(&s.id) {
        g.push(Group::Inside);
    }
    if s.in_fill {
        g.push(Group::Cavity);
    } else if s.base_on_model {
        g.push(Group::OnModel);
    }
    g
}

/// The support is hidden from view: by a tag, its group, or "Hide selected".
pub fn hidden(app: &App, s: &ParametricSupport) -> bool {
    let e = &app.supports.edit;
    crate::support_tags::hidden(app, s)
        || e.hidden_ids.contains(&s.id)
        || (!e.hidden_groups.is_empty()
            && groups_of(app, s)
                .iter()
                .any(|g| e.hidden_groups.contains(g)))
}

/// Ids of the supports in `group`.
pub fn ids_in(app: &App, group: Group) -> BTreeSet<String> {
    app.scene
        .supports
        .iter()
        .filter(|s| groups_of(app, s).contains(&group))
        .map(|s| s.id.clone())
        .collect()
}

/// What the through-the-model check looks at, taken from the scene so it
/// can run away from the screen.
struct Probe {
    bvh: Arc<Bvh>,
    supports: Vec<Probed>,
}

/// A support to check.
struct Probed {
    id: String,
    mesh: Arc<Mesh>,
    /// Its joints as built.
    axis: Option<rs_supports::SupportAxis>,
    contact: rs_supports::Contact,
}

fn probe_of(app: &mut App) -> Probe {
    let (_, bvh) = crate::supports::ground(app);
    Probe {
        bvh,
        supports: to_probe(app),
    }
}

/// The supports to check, as built.
fn to_probe(app: &mut App) -> Vec<Probed> {
    // The supports only: no waiting for a raft.
    let built = crate::supports::shown(app);
    let meshes = built.supports.clone();
    let axes = built.axes.clone();
    let global = app.supports.settings.clone();
    app.scene
        .supports
        .iter()
        .zip(meshes.into_iter().zip(axes))
        .filter(|(s, _)| !collision_accepted(s))
        .map(|(s, (mesh, axis))| probed(&global, s, mesh, axis))
        .collect()
}

/// Support `s` to check, built as `mesh` with joints `axis` (`global`:
/// the settings of a support without its own).
fn probed(
    global: &SupportSettings,
    s: &ParametricSupport,
    mesh: Arc<Mesh>,
    axis: Option<rs_supports::SupportAxis>,
) -> Probed {
    Probed {
        id: s.id.clone(),
        mesh,
        axis,
        contact: rs_supports::Contact::of(s, s.settings.as_ref().unwrap_or(global)),
    }
}

/// Whether support `s`, not on the plate yet and standing on no other
/// support, would pass through a model, as the check finds it.
pub fn would_pass_through(app: &mut App, s: &ParametricSupport) -> bool {
    let (_, bvh) = crate::supports::ground(app);
    let options = crate::supports::build_options(app, crate::supports::object_of(s));
    let mesh = Arc::new(rs_supports::build_support_mesh(s, &options));
    let axis = Some(rs_supports::support_axis(s, &options));
    let one = probed(&app.supports.settings, s, mesh, axis);
    !probe(&Probe {
        bvh,
        supports: vec![one],
    })
    .is_empty()
}

/// The points of support `id` the check finds inside a model: each with
/// what it is (`corner` of the mesh or `axis`) and its distance from the
/// tip and from the base. For probes.
#[cfg(test)]
pub fn inside_points(app: &mut App, id: &str) -> Vec<(&'static str, [f64; 3], f64, f64)> {
    let p = probe_of(app);
    let Some(s) = p.supports.iter().find(|s| s.id == id) else {
        return Vec::new();
    };
    let mut hits = Vec::new();
    let c = s.contact;
    let base = c.base.unwrap_or(rs_mesh::Vec3::new(f64::NAN, 0.0, 0.0));
    rs_supports::body_points(&s.mesh, s.axis.as_ref())
        .filter(|&(_, q)| c.away(q) && q.z > 0.05 && p.bvh.contains(q, &mut hits))
        .map(|(corner, q)| {
            (
                if corner { "corner" } else { "axis" },
                [q.x, q.y, q.z],
                (q - c.tip).length(),
                (q - base).length(),
            )
        })
        .collect()
}

/// Ids of the supports whose body (away from where they touch the model)
/// is inside a model.
fn probe(p: &Probe) -> BTreeSet<String> {
    p.supports
        .iter()
        .filter(|s| rs_supports::passes_through(&s.mesh, s.axis.as_ref(), &s.contact, &p.bvh))
        .map(|s| s.id.clone())
        .collect()
}

/// Supports whose body (away from where they touch the model) is inside a
/// model.
pub fn find_inside(app: &mut App) -> BTreeSet<String> {
    probe(&probe_of(app))
}

/// Keeps the supports passing through a model found as the scene changes
/// (collisions are checked as you edit): a check runs in
/// the background once the scene has been still for a moment.
pub struct LiveCheck {
    pub on: bool,
    /// Scene version `inside` was found for.
    checked: Option<u64>,
    /// When the scene last changed, by version.
    seen: Option<(u64, Instant)>,
    running: Option<(u64, Receiver<Checked>)>,
}

/// A check done away from the screen: the supports found, and the models'
/// ground when the check had to make it (kept for the next check and the
/// support tools).
struct Checked {
    found: BTreeSet<String>,
    made: Option<crate::supports::Ground>,
}

impl Default for LiveCheck {
    fn default() -> Self {
        Self {
            on: true,
            checked: None,
            seen: None,
            running: None,
        }
    }
}

/// How long the scene stays still before it is checked.
const SETTLE: Duration = Duration::from_millis(400);

/// Whether the supports found passing through a model are those of the
/// scene as it is now.
pub fn checked_now(app: &App) -> bool {
    app.supports.edit.live.checked == Some(app.version)
}

/// A check of the current scene is still to come (agents wait for it).
pub fn pending(app: &App) -> bool {
    app.supports.edit.live.on && !app.scene.supports.is_empty() && !checked_now(app)
}

/// Each frame: take a finished check, or start one once the scene has
/// settled since it last changed.
pub fn keep_checked(app: &mut App, ctx: &egui::Context) {
    let version = app.version;
    let live = &mut app.supports.edit.live;
    if let Some((v, rx)) = &live.running {
        let v = *v;
        match rx.try_recv() {
            Ok(Checked { found, made }) => {
                live.running = None;
                if v == version {
                    live.checked = Some(version);
                    app.supports.edit.inside = found;
                }
                if let Some(g) = made {
                    crate::supports::keep_ground(app, g);
                }
            }
            Err(TryRecvError::Empty) => {
                ctx.request_repaint_after(Duration::from_millis(100));
                return;
            }
            Err(TryRecvError::Disconnected) => live.running = None,
        }
    }
    let live = &mut app.supports.edit.live;
    if !live.on || live.checked == Some(version) {
        return;
    }
    if app.scene.supports.is_empty() {
        live.checked = Some(version);
        app.supports.edit.inside.clear();
        return;
    }
    match live.seen {
        Some((v, at)) if v == version => {
            if at.elapsed() < SETTLE || ctx.input(|i| i.pointer.any_down()) {
                ctx.request_repaint_after(SETTLE);
                return;
            }
        }
        _ => {
            live.seen = Some((version, Instant::now()));
            ctx.request_repaint_after(SETTLE);
            return;
        }
    }
    // The models' ground is made here too when it is not ready (after a
    // project opens or a model changes): for a million triangles that takes
    // a third of a second, too long to hold a frame.
    let ground = crate::supports::ground_or_parts(app);
    let supports = to_probe(app);
    let (tx, rx) = std::sync::mpsc::channel();
    let repaint = ctx.clone();
    std::thread::spawn(move || {
        let (bvh, made) = match ground {
            Ok((_, bvh)) => (bvh, None),
            Err(parts) => {
                let g = parts.make();
                (g.bvh.clone(), Some(g))
            }
        };
        let found = probe(&Probe { bvh, supports });
        let _ = tx.send(Checked { found, made });
        repaint.request_repaint();
    });
    app.supports.edit.live.running = Some((version, rx));
}

/// Check now, unless the found supports are already the current scene's
/// (for exports that cannot wait for the background check).
pub fn ensure_checked(app: &mut App) {
    if !checked_now(app) {
        app.supports.edit.inside = find_inside(app);
        app.supports.edit.live.checked = Some(app.version);
    }
}

/// The key a support keeps the user's yes under.
const ACCEPTED: &str = "collisionIsAccepted";

/// The user said this support may pass through the model.
pub fn collision_accepted(s: &ParametricSupport) -> bool {
    s.extra
        .get(ACCEPTED)
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false)
}

/// Let the selected supports pass through the model: the check no longer
/// finds them. Undoable.
pub fn accept_collision(app: &mut App) {
    let sel = app.supports.edit.selected.clone();
    if sel.is_empty() {
        return;
    }
    app.checkpoint();
    let mut n = 0;
    for s in app
        .scene
        .supports
        .iter_mut()
        .filter(|s| sel.contains(&s.id))
    {
        s.extra.insert(ACCEPTED.into(), true.into());
        n += 1;
    }
    app.supports.edit.inside.retain(|id| !sel.contains(id));
    app.changed();
    app.message = Some((
        crate::i18n::trf("{} support(s) may pass through the model", &[&n]),
        false,
    ));
}

/// "Show and select" in the Supports panel.
pub fn panel(app: &mut App, ui: &mut egui::Ui) {
    theme::fold(ui, "Show and select", false, |ui| {
        // Each group: shown or not at the left; how many and Select
        // flush right.
        for g in Group::ALL {
            let n = ids_in(app, g).len();
            // A group's line is a row of the search, by the group's name.
            crate::settings_search::row(ui, g.name(), |ui, hit| {
                // How many and Select beside the check box, or under it
                // where the panel is narrow.
                let was_shown = !app.supports.edit.hidden_groups.contains(&g);
                let (shown, select) = crate::layout::beside_or_under(
                    ui,
                    ("support_group", g.name()),
                    |ui| {
                        let mut shown = was_shown;
                        let text = hit.text(ui, tr(g.name()), ui.visuals().text_color());
                        let r = Checkbox::words(&mut shown, text).show(ui);
                        let r = crate::ui_kit::audit::not_a_setting(
                            r,
                            "shows or hides a group in the view; prints them all the same",
                        );
                        hit.control(r.id);
                        theme::in_row(r, "Show", g.name())
                            .changed()
                            .then_some(shown)
                    },
                    |ui, _| {
                        let r = Button::new("Select").enabled(n > 0).show(ui);
                        let select = theme::in_row(r, "Select", g.name())
                            .on_hover_text(tr("Select every support in this group"))
                            .clicked();
                        ui.label(Text::muted(n.to_string()).family(text::value_family()));
                        select
                    },
                );
                match shown {
                    Some(true) => {
                        app.supports.edit.hidden_groups.remove(&g);
                    }
                    Some(false) => {
                        app.supports.edit.hidden_groups.insert(g);
                    }
                    None => {}
                }
                if select {
                    app.supports.edit.selected = ids_in(app, g);
                }
            });
        }
        crate::settings_search::wrapped(ui, |ui| {
            let any = !app.supports.edit.selected.is_empty();
            if Button::new("Hide selected")
                .enabled(any)
                .searched()
                .show(ui)
                .clicked()
            {
                let sel = std::mem::take(&mut app.supports.edit.selected);
                app.supports.edit.hidden_ids.extend(sel);
            }
            let hiding = !app.supports.edit.hidden_ids.is_empty()
                || !app.supports.edit.hidden_groups.is_empty();
            if Button::new("Show all")
                .enabled(hiding)
                .searched()
                .show(ui)
                .clicked()
            {
                app.supports.edit.hidden_ids.clear();
                app.supports.edit.hidden_groups.clear();
            }
        });
        if Button::new("Find supports through the model")
            .searched()
            .show(ui)
            .on_hover_text(tr(
                "Supports whose body runs inside a model; they are selected",
            ))
            .clicked()
        {
            let found = find_inside(app);
            app.message = Some(match found.len() {
                0 => ("No support passes through a model".into(), false),
                n => (
                    crate::i18n::trf(
                        "{} support(s) pass through a model: they are selected",
                        &[&n],
                    ),
                    true,
                ),
            });
            app.supports.edit.selected = found.clone();
            app.supports.edit.inside = found;
            app.supports.edit.live.checked = Some(app.version);
        }
        let r = Checkbox::new(&mut app.supports.edit.live.on, "Check while editing")
            .searched()
            .show(ui)
            .on_hover_text(tr(
                "Look for supports through the model after each change and show them in red",
            ));
        crate::ui_kit::audit::not_a_setting(r, "marks supports in the view; changes no print");
        let selected_inside = app
            .supports
            .edit
            .selected
            .iter()
            .any(|id| app.supports.edit.inside.contains(id));
        if Button::new("Accept passing through the model").enabled(selected_inside).searched().show(ui)
        .on_hover_text(tr(
            "The selected supports may pass through the model; the check skips them from now on",
        ))
        .clicked()
        {
            accept_collision(app);
        }
        rows::note(ui, "Hidden supports are still printed.");
    });
}

#[cfg(test)]
mod tests {
    use crate::ui_tests::Harness;
    use serde_json::json;

    /// After a project opens, the first check for supports through the
    /// model makes the models' ground (a third of a second for a million
    /// triangles) away from the screen, so no frame waits for it; the
    /// ground is then kept for the next check and the support tools.
    #[test]
    fn the_first_check_after_opening_makes_the_ground_away_from_the_screen() {
        let dir = std::env::temp_dir().join(format!("rs-ground-open-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(&dir).unwrap();
        let project = dir.join("tee.rsproj");
        let mut saved = Harness::new();
        saved.add_tee();
        saved.click("1  Prepare");
        saved.click("Selected model");
        saved.settle();
        assert!(!saved.app.scene.supports.is_empty());
        saved.agent_ok("save_project", json!({"path": project}));

        let mut h = Harness::new();
        h.app.open_project(&project);
        assert!(!h.app.scene.supports.is_empty(), "{:?}", h.app.message);
        assert!(crate::supports::ground_or_parts(&h.app).is_err());
        // Frames until the check starts: the frame that starts it has not
        // made the ground itself.
        let t0 = std::time::Instant::now();
        while h.app.supports.edit.live.running.is_none() {
            assert!(super::pending(&h.app), "checked without a check");
            assert!(
                t0.elapsed().as_secs() < crate::ui_tests::HANG_SECS,
                "the check never started"
            );
            h.step(Vec::new());
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert!(
            crate::supports::ground_or_parts(&h.app).is_err(),
            "the ground was made in a frame"
        );
        h.settle();
        assert!(super::checked_now(&h.app));
        assert!(h.app.supports.edit.inside.is_empty());
        assert!(
            crate::supports::ground_or_parts(&h.app).is_ok(),
            "the ground made by the check is kept"
        );
        std::fs::remove_dir_all(&dir).ok();
    }
}
