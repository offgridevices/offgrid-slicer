//! Bringing a project in while there are models on the plates: its models go onto the
//! plates already there (its first plate onto the first, and so on, with
//! new plates for the rest), onto new plates after them, or the project
//! replaces what is there; or it opens in a tab of its own, the usual
//! choice. The app asks each time when the settings say so; with nothing
//! on the plates a project simply opens there.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};

use eframe::egui;
use rs_scene::{FoundationSettings, ObjectKind};
use serde::{Deserialize, Serialize};

use crate::app::App;
use crate::i18n::{tr, trf};
use crate::plates::Parked;
use crate::ui_kit::{Button, Checkbox, Text};

/// Where a project's models go when there are models on the plates.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProjectInto {
    /// Ask each time.
    Ask,
    /// In a new tab of its own (while there is room for one).
    #[default]
    NewTab,
    /// Its plates onto the plates already there, in order.
    OntoPlates,
    /// Its plates as new plates after the others.
    NewPlates,
    /// Close what is there and open the project instead.
    Replace,
}

impl ProjectInto {
    /// The choices once asked, in the order offered.
    pub const CHOICES: [Self; 4] = [
        Self::NewTab,
        Self::OntoPlates,
        Self::NewPlates,
        Self::Replace,
    ];

    /// Its button label.
    pub fn label(self) -> &'static str {
        match self {
            Self::Ask => "Ask every time",
            Self::NewTab => "In a new tab",
            Self::OntoPlates => "Onto the plates here",
            Self::NewPlates => "Onto new plates",
            Self::Replace => "Instead of what's here",
        }
    }

    /// The name agents give it (`open_files`' `projects`).
    pub fn key(self) -> &'static str {
        match self {
            Self::Ask => "ask",
            Self::NewTab => "new_tab",
            Self::OntoPlates => "onto_plates",
            Self::NewPlates => "new_plates",
            Self::Replace => "replace",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        [Self::Ask]
            .into_iter()
            .chain(Self::CHOICES)
            .find(|c| c.key() == key)
    }
}

/// Projects (and the models opened with them) waiting to be brought in.
#[derive(Default)]
pub struct Pending {
    projects: VecDeque<PathBuf>,
    models: Vec<PathBuf>,
    /// The choice for the projects still waiting, once made.
    choice: Option<ProjectInto>,
    /// The window asking is open.
    pub asking: bool,
    /// Its "Remember my choice" box.
    remember: bool,
}

impl Pending {
    /// The project the window asks about.
    pub fn asking_about(&self) -> Option<&Path> {
        self.asking
            .then(|| self.projects.front().map(PathBuf::as_path))
            .flatten()
    }
}

/// Whether bringing in `paths` would have to ask where its projects go.
pub fn would_ask(app: &App, paths: &[PathBuf]) -> bool {
    paths.iter().any(|p| is_project(p))
        && app.settings.prefs.project_into == ProjectInto::Ask
        && has_models(app)
}

pub fn is_project(p: &Path) -> bool {
    matches!(
        p.extension()
            .and_then(|e| e.to_str())
            .map(str::to_ascii_lowercase)
            .as_deref(),
        Some("rsproj")
    )
}

/// Any object on any plate.
fn has_models(app: &App) -> bool {
    !app.scene.objects.is_empty()
        || app
            .plates
            .parked()
            .any(|(_, p)| !p.scene.objects.is_empty())
}

/// Bring in `projects`, then load `models`; `choice` answers the question
/// ahead (agents), otherwise the settings' choice or the window does.
pub fn bring(
    app: &mut App,
    ctx: &egui::Context,
    projects: Vec<PathBuf>,
    models: Vec<PathBuf>,
    choice: Option<ProjectInto>,
) {
    let p = &mut app.project_import;
    p.projects.extend(projects);
    p.models.extend(models);
    if let Some(c) = choice.filter(|c| *c != ProjectInto::Ask) {
        p.choice = Some(c);
    }
    go_on(app, ctx);
}

/// Bring in what is waiting, until a question has to be asked.
fn go_on(app: &mut App, ctx: &egui::Context) {
    while let Some(path) = app.project_import.projects.front().cloned() {
        let into = if !has_models(app) {
            ProjectInto::Replace
        } else if let Some(c) = app.project_import.choice {
            c
        } else if app.settings.prefs.project_into != ProjectInto::Ask
            // With every tab open, where else it goes is asked.
            && !(app.settings.prefs.project_into == ProjectInto::NewTab && app.tabs.full())
        {
            app.settings.prefs.project_into
        } else {
            app.project_import.asking = true;
            return;
        };
        app.project_import.projects.pop_front();
        match into {
            ProjectInto::Replace => app.open_project(&path),
            ProjectInto::NewTab => {
                if crate::tabs::new_tab(app) {
                    app.open_project(&path);
                } else {
                    // No room for a tab (its message says so): ask again.
                    app.project_import.projects.push_front(path);
                    app.project_import.choice = None;
                    app.project_import.asking = true;
                    return;
                }
            }
            _ => add(app, &path, into),
        }
    }
    app.project_import.choice = None;
    let models = std::mem::take(&mut app.project_import.models);
    app.import_models(ctx, models);
}

/// The question, while one is asked.
pub fn frame(app: &mut App, ctx: &egui::Context) {
    let Some(path) = app.project_import.asking_about().map(Path::to_path_buf) else {
        return;
    };
    let name = file_name(&path);
    let mut answer = None;
    let mut cancel = false;
    egui::Window::new(tr("Add a project"))
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        .show(ctx, |ui| {
            ui.label(trf(
                "There are models on the plates already. Where should the models of {} go?",
                &[&name],
            ));
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                for c in ProjectInto::CHOICES {
                    if c == ProjectInto::NewTab && app.tabs.full() {
                        continue;
                    }
                    let hint = match c {
                        ProjectInto::NewTab => tr("Open it in a tab of its own, beside this one"),
                        ProjectInto::OntoPlates => tr(
                            "Its first plate onto the first plate here, and so on; new plates for the rest",
                        ),
                        ProjectInto::NewPlates => tr("Its plates after the plates here"),
                        _ => tr("Close what's here and open the project (Cmd+Z brings it back)"),
                    };
                    if Button::new(c.label()).show(ui).on_hover_text(hint).clicked() {
                        answer = Some(c);
                    }
                }
                if Button::new("Cancel").show(ui).clicked() {
                    cancel = true;
                }
            });
            Checkbox::words(&mut app.project_import.remember, Text::muted(tr("Remember my choice (Settings changes it)"))).show(ui);
        });
    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        cancel = true;
    }
    if cancel {
        answer_with(app, ctx, None);
    } else if answer.is_some() {
        answer_with(app, ctx, answer);
    }
}

/// Answer the question: a choice, or `None` to bring in no more projects
/// (models opened with them still load).
pub fn answer_with(app: &mut App, ctx: &egui::Context, answer: Option<ProjectInto>) {
    let p = &mut app.project_import;
    if !p.asking {
        return;
    }
    p.asking = false;
    let remember = std::mem::take(&mut p.remember);
    match answer {
        Some(c) => {
            p.choice = Some(c);
            if remember {
                app.settings.prefs.project_into = c;
                app.settings.mark_prefs();
            }
        }
        None => p.projects.clear(),
    }
    go_on(app, ctx);
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

// ----- reading projects -----------------------------------------------------------

/// A project of ours read for the plates.
pub struct RsProj {
    pub plates: Vec<Parked>,
    /// The raft settings of its first plate.
    pub raft: Option<FoundationSettings>,
    /// The support settings and preset in use when it was saved
    /// (`support_presets::record`).
    pub support_preset: Option<serde_json::Value>,
    pub notes: Vec<String>,
    /// Models a lite project left in their files: id, file, part (name
    /// and which of that name), and what the model's shape went through
    /// since it was read from there.
    pub from_files: Vec<(u64, PathBuf, String, usize, rs_mesh::Mat4)>,
}

/// Read a project of ours; a lite one's models are read from their files
/// as importing them would (`repair`).
pub fn read_rsproj(
    path: &Path,
    repair: Option<&rs_mesh::repair::RepairOptions>,
) -> Result<RsProj, String> {
    let shown = |e: &rs_scene::SceneError| crate::import::project_failure_text(path, e);
    let data = std::fs::read(path).map_err(|e| {
        shown(&rs_scene::SceneError::Io {
            path: path.display().to_string(),
            detail: e.to_string(),
        })
    })?;
    let dir = path.parent().unwrap_or(Path::new("."));
    let mut notes = Vec::new();
    let read = rs_scene::plates_from_linked_project_bytes(&data, &mut |l| {
        let file =
            crate::watch::find_linked(l, dir).ok_or_else(|| rs_scene::SceneError::Unsupported {
                detail: trf(
                    "{} is missing: the project keeps {} there",
                    &[&l.path, &l.part],
                ),
            })?;
        let mesh = crate::watch::load_part(&file, &l.part, l.nth, repair)
            .map_err(|detail| rs_scene::SceneError::Unsupported { detail })?;
        if rs_scene::LinkedMesh::fingerprint(&mesh).ok().as_deref() != Some(l.md5.as_str()) {
            notes.push(trf(
                "{} changed since the project was saved: {} is as the file has it now",
                &[&file_name(&file), &l.part],
            ));
        }
        Ok(mesh)
    })
    .map_err(|e| shown(&e))?;
    let mut raft = None;
    let mut support_preset = None;
    let mut baked = std::collections::HashMap::new();
    let plates: Vec<Parked> = read
        .plates
        .into_iter()
        .map(|mut scene| {
            let (placements, into_shapes) = crate::app::bake_placements(&mut scene);
            baked.extend(into_shapes);
            if raft.is_none() {
                raft = scene.raft.take();
            }
            scene.raft = None;
            if support_preset.is_none() {
                support_preset = scene.support_preset.take();
            }
            scene.support_preset = None;
            Parked { scene, placements }
        })
        .collect();
    let from_files = read
        .from_files
        .into_iter()
        .filter_map(|(id, l)| {
            let file = crate::watch::find_linked(&l, dir)?;
            let m = baked.get(&id).copied().unwrap_or(rs_mesh::Mat4::IDENTITY);
            Some((id, file, l.part, l.nth, m))
        })
        .collect();
    Ok(RsProj {
        plates,
        raft,
        support_preset,
        notes,
        from_files,
    })
}

// ----- adding to the plates -------------------------------------------------------

/// Add the project at `path` to the plates (one undo step).
fn add(app: &mut App, path: &Path, into: ProjectInto) {
    let name = file_name(path);
    let read = read_rsproj(path, crate::watch::repair_on_import(app).as_ref())
        .map(|p| (p.plates, p.raft, p.notes));
    let (mut plates, raft, notes) = match read {
        Ok(r) => r,
        Err(e) => {
            app.message = Some((e, true));
            return;
        }
    };
    app.checkpoint();
    let mut next = next_object_id(app);
    let mut taken: HashSet<String> = all_support_ids(app);
    for plate in &mut plates {
        next = renumber(plate, next, &mut taken, &mut |t| app.supports.fresh_id(t));
        // Its models keep the raft they were laid out with.
        if let Some(r) = raft.as_ref().filter(|r| **r != app.supports.raft) {
            keep_raft(plate, r);
        }
    }
    let models: usize = plates.iter().map(model_count).sum();
    let first_new = app.plates.count();
    for (i, plate) in plates.into_iter().enumerate() {
        if into == ProjectInto::OntoPlates && i < first_new {
            crate::plates::put_into(app, i, plate);
        } else {
            crate::plates::push(app, plate);
        }
    }
    let added = app.plates.count() - first_new;
    let mut m = match into {
        ProjectInto::OntoPlates if added == 0 => {
            trf("Added {} model(s) from {} to the plates", &[&models, &name])
        }
        ProjectInto::OntoPlates => trf(
            "Added {} model(s) from {} to the plates ({} new)",
            &[&models, &name, &added],
        ),
        _ => trf("Added {} as {} new plate(s)", &[&name, &added]),
    };
    if !notes.is_empty() {
        m.push_str(&trf(
            " ({} note(s): {})",
            &[&notes.len(), &notes.join("; ")],
        ));
    }
    app.message = Some((m, false));
    app.changed();
}

fn model_count(p: &Parked) -> usize {
    p.scene
        .objects
        .iter()
        .filter(|o| o.kind == ObjectKind::Model && !p.scene.attached.contains_key(&o.id))
        .count()
}

/// The id past every object on every plate.
fn next_object_id(app: &App) -> u64 {
    app.plates
        .parked()
        .map(|(_, p)| p.scene.next_id())
        .chain(app.scene.objects.iter().map(|o| o.id + 1))
        .fold(app.scene.next_id(), u64::max)
}

fn all_support_ids(app: &App) -> HashSet<String> {
    app.plates
        .parked()
        .flat_map(|(_, p)| p.scene.supports.iter())
        .chain(&app.scene.supports)
        .map(|s| s.id.clone())
        .collect()
}

/// Give the plate's objects ids from `next` on, and its supports ids not
/// in `taken`, keeping every reference to them; returns the id after its
/// last object.
fn renumber(
    plate: &mut Parked,
    next: u64,
    taken: &mut HashSet<String>,
    fresh: &mut dyn FnMut(&HashSet<String>) -> String,
) -> u64 {
    let mut ids: Vec<u64> = plate.scene.objects.iter().map(|o| o.id).collect();
    ids.sort_unstable();
    let map: HashMap<u64, u64> = ids
        .iter()
        .enumerate()
        .map(|(k, &id)| (id, next + k as u64))
        .collect();
    let to = |id: u64| map.get(&id).copied().unwrap_or(id);
    let scene = &mut plate.scene;
    for o in &mut scene.objects {
        o.id = to(o.id);
    }
    plate.placements = std::mem::take(&mut plate.placements)
        .into_iter()
        .map(|(id, p)| (to(id), p))
        .collect();
    scene.attached = std::mem::take(&mut scene.attached)
        .into_iter()
        .map(|(c, p)| (to(c), to(p)))
        .collect();
    scene.rafts = std::mem::take(&mut scene.rafts)
        .into_iter()
        .map(|(id, r)| (to(id), r))
        .collect::<BTreeMap<_, _>>();
    let key = |k: &mut Option<String>| {
        if let Some(id) = k.as_deref().and_then(|s| s.parse::<u64>().ok()) {
            *k = Some(crate::supports::obj_key(to(id)));
        }
    };
    let mut renamed: HashMap<String, String> = HashMap::new();
    for s in &mut scene.supports {
        key(&mut s.object_id_tip);
        key(&mut s.object_id_base);
        if taken.contains(&s.id) {
            let id = fresh(taken);
            renamed.insert(std::mem::replace(&mut s.id, id.clone()), id);
        }
        taken.insert(s.id.clone());
    }
    for s in &mut scene.supports {
        for parent in [&mut s.parent_tip_id, &mut s.parent_base_id] {
            if let Some(new) = parent.as_ref().and_then(|p| renamed.get(p)) {
                *parent = Some(new.clone());
            }
        }
    }
    let end = next + ids.len() as u64;
    scene.reserve_ids_from(end);
    end
}

/// Give the plate's models without a raft of their own the raft `r`.
fn keep_raft(plate: &mut Parked, r: &FoundationSettings) {
    let scene = &mut plate.scene;
    for o in &scene.objects {
        if o.kind == ObjectKind::Model && !scene.attached.contains_key(&o.id) {
            scene.rafts.entry(o.id).or_insert_with(|| r.clone());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::Placement;
    use rs_mesh::Mat4;
    use rs_scene::Scene;
    use std::collections::BTreeSet;
    use std::sync::Arc;

    fn plate(ids: &[u64]) -> Parked {
        let mut scene = Scene::new();
        let mesh = Arc::new(rs_mesh::cuboid(
            rs_mesh::Vec3::ZERO,
            rs_mesh::Vec3::new(1.0, 1.0, 1.0),
        ));
        for &id in ids {
            scene.reserve_ids_from(id);
            let got = scene.add_object("m", ObjectKind::Model, mesh.clone(), Mat4::IDENTITY);
            assert_eq!(got, id);
        }
        let place = Placement {
            center: [0.0; 3],
            pos: [0.0; 3],
            rot: [0.0; 3],
            scale: [1.0; 3],
        };
        let placements = ids.iter().map(|&id| (id, place)).collect();
        Parked { scene, placements }
    }

    #[test]
    fn renumbering_keeps_every_reference() {
        let mut p = plate(&[1, 2]);
        p.scene.attached.insert(2, 1);
        p.scene.rafts.insert(1, FoundationSettings::default());
        let support = |id: &str, parent: Option<&str>| rs_scene::ParametricSupport {
            id: id.into(),
            object_id_tip: Some("1".into()),
            parent_tip_id: parent.map(Into::into),
            ..Default::default()
        };
        p.scene.supports = vec![support("s1", None), support("s2", Some("s1"))];
        let mut taken: HashSet<String> = ["s1".to_string()].into();
        let mut n = 0;
        let end = renumber(&mut p, 10, &mut taken, &mut |t| loop {
            n += 1;
            let id = format!("x{n}");
            if !t.contains(&id) {
                return id;
            }
        });
        assert_eq!(end, 12);
        let ids: Vec<u64> = p.scene.objects.iter().map(|o| o.id).collect();
        assert_eq!(ids, [10, 11]);
        assert_eq!(
            p.placements.keys().copied().collect::<BTreeSet<_>>(),
            [10, 11].into()
        );
        assert_eq!(p.scene.attached, [(11, 10)].into());
        assert!(p.scene.rafts.contains_key(&10));
        // The clashing support is renamed, and the one braced to it follows.
        let s = &p.scene.supports;
        assert_eq!(s[0].id, "x1");
        assert_eq!(s[0].object_id_tip.as_deref(), Some("10"));
        assert_eq!(s[1].id, "s2");
        assert_eq!(s[1].parent_tip_id.as_deref(), Some("x1"));
        assert!(taken.contains("x1") && taken.contains("s2"));
        assert!(p.scene.next_id() >= 12);
    }
}
