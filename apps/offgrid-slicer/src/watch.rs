//! Models remember the file they came from. When that file changes on disk
//! (saved again from a CAD program, say) the app offers to load the new
//! version in place, keeping where the model sits on the plate. A lite
//! project ("save as lite") leaves such models in
//! their files instead of keeping copies.

use crate::i18n::tr;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use eframe::egui;
use rs_mesh::{Mat4, Mesh};

use crate::app::App;
use crate::theme;
use crate::ui_kit::tokens::color;
use crate::ui_kit::{Button, Text};

/// How often the files are looked at.
const EVERY: Duration = Duration::from_secs(1);

/// When a file was last written and its size: what tells a new version.
type Stamp = (SystemTime, u64);

fn stamp(path: &std::path::Path) -> Option<Stamp> {
    let m = std::fs::metadata(path).ok()?;
    Some((m.modified().ok()?, m.len()))
}

/// The file a model came from.
pub struct Source {
    pub path: PathBuf,
    /// The model's name inside the file (a file may hold several).
    pub part: String,
    /// Which of the file's models named `part` it is, from 0.
    pub nth: usize,
    /// What the model's shape went through since it was read from the
    /// file: its mesh is the file's, transformed by this (a reopened
    /// project bakes each model's placement into its shape).
    pub baked: Mat4,
    stamp: Option<Stamp>,
}

#[derive(Default)]
pub struct Watch {
    pub sources: HashMap<u64, Source>,
    last_look: Option<Instant>,
    /// Models whose file changed, waiting for Reload or Ignore.
    pub changed: Vec<u64>,
}

impl Watch {
    pub fn remember(&mut self, id: u64, path: PathBuf, part: String, nth: usize, baked: Mat4) {
        let stamp = stamp(&path);
        self.sources.insert(
            id,
            Source {
                path,
                part,
                nth,
                baked,
                stamp,
            },
        );
    }

    /// Look at the files (at most once a second); a changed one marks its
    /// models. `alive` says which models are still on the plate.
    pub fn look(&mut self, alive: impl Fn(u64) -> bool, force: bool) {
        if !force && self.last_look.is_some_and(|t| t.elapsed() < EVERY) {
            return;
        }
        self.last_look = Some(Instant::now());
        self.sources.retain(|id, _| alive(*id));
        self.changed.retain(|id| alive(*id));
        for (id, s) in &mut self.sources {
            let now = stamp(&s.path);
            if now.is_some() && now != s.stamp {
                s.stamp = now;
                if !self.changed.contains(id) {
                    self.changed.push(*id);
                }
            }
        }
    }
}

/// Load model `id` again from its file, keeping its place on the plate.
pub fn reload(app: &mut App, id: u64) -> Result<String, String> {
    let s = app
        .watch
        .sources
        .get(&id)
        .ok_or("This model was not loaded from a file")?;
    let (path, part, nth, baked) = (s.path.clone(), s.part.clone(), s.nth, s.baked);
    let file = path.file_name().map_or_else(
        || path.display().to_string(),
        |f| f.to_string_lossy().into(),
    );
    let mesh = baked_into(
        load_part(&path, &part, nth, repair_on_import(app).as_ref())?,
        &baked,
    );
    app.checkpoint();
    let c = mesh.bounds().center();
    let name = match app.scene.object_mut(id) {
        Some(obj) => {
            obj.mesh = Arc::new(mesh);
            obj.name.clone()
        }
        None => return Err(crate::i18n::tr("The model is gone").to_string()),
    };
    crate::supports::reshaped(app, id);
    if let Some(pl) = app.placements.get_mut(&id) {
        pl.center = [c.x, c.y, c.z];
    }
    app.apply_placement(id);
    app.changed();
    app.watch.changed.retain(|c| *c != id);
    let key = crate::supports::obj_key(id);
    let supported = app
        .scene
        .supports
        .iter()
        .any(|s| s.object_id_tip.as_deref() == Some(key.as_str()));
    Ok(if supported {
        crate::i18n::trf(
            "Reloaded {} from {}; check that its supports still fit",
            &[&name, &file],
        )
    } else {
        crate::i18n::trf("Reloaded {} from {}", &[&name, &file])
    })
}

/// The repair a model gets as it is imported, if any.
pub fn repair_on_import(app: &App) -> Option<rs_mesh::repair::RepairOptions> {
    let prefs = &app.settings.prefs.repair;
    (prefs.on_import || crate::batch::repairs(app)).then(|| prefs.options())
}

/// The `nth` model named `part` of the file at `path`, as importing it
/// gives it ([`crate::import::read_file`]): placed as the file places it,
/// and repaired with `repair`. A file of one model is that model, renamed
/// or not; a part of an OBJ that importing now joins into one model (as a
/// lite project of an older version may name it) is found by its object.
/// A file that is cut off (likely still being saved) is refused.
pub fn load_part(
    path: &Path,
    part: &str,
    nth: usize,
    repair: Option<&rs_mesh::repair::RepairOptions>,
) -> Result<Mesh, String> {
    let file = crate::import::file_name(path);
    let read = crate::import::read_file(path, repair)
        .map_err(|e| crate::import::failure_text(path, &e))?;
    // A file cut off is most likely still being saved: keep the model.
    if let Some(n) = read.notes.iter().find(|n| {
        matches!(n, rs_mesh::ImportNote::TriangleCountMismatch { claimed, read } if read < claimed)
    }) {
        return Err(crate::i18n::trf(
            "{} could not be opened: {}",
            &[&file, &crate::import::note_text(n)],
        ));
    }
    let mut models = read.models;
    let mesh = if let Some(at) = models
        .iter()
        .position(|m| m.name == part && m.nth == nth)
        .or((models.len() == 1).then_some(0))
    {
        models.swap_remove(at).mesh
    } else {
        let o = rs_mesh::load_model(path)
            .ok()
            .and_then(|objs| objs.into_iter().filter(|o| o.name == part).nth(nth))
            .ok_or_else(|| crate::i18n::trf("{} is no longer in {}", &[&part, &file]))?;
        let mut mesh = o.mesh.transformed(&o.transform);
        if let Some(options) = repair {
            let (fixed, r) = rs_mesh::repair::repair(&mesh, options);
            if crate::model_ops::repair_changed(&r) {
                mesh = fixed;
            }
        }
        mesh
    };
    if mesh.triangles.is_empty() {
        return Err(crate::i18n::trf("{} has no surface", &[&file]));
    }
    Ok(mesh)
}

/// `mesh` transformed by `baked`, as a model remembered with it has it.
fn baked_into(mesh: Mesh, baked: &Mat4) -> Mesh {
    if *baked == Mat4::IDENTITY {
        mesh
    } else {
        mesh.transformed(baked)
    }
}

/// Ask where to save a lite project.
pub(crate) fn save_lite_dialog(app: &mut App) {
    crate::file_window::ask(
        &mut app.file_window,
        rfd::AsyncFileDialog::new()
            .set_title(tr("Save lite project"))
            .add_filter("OffGrid Slicer project", &["rsproj"])
            .set_file_name("scene-lite.rsproj"),
        crate::file_window::Pick::Save,
        |app, _, mut p| save_lite_to(app, crate::app::project_file(p.remove(0))),
    );
}

/// Save every plate as a lite project at `path`: models whose file still
/// gives exactly their shape stay in that file instead of being copied
/// in; the rest (repaired, cut, made in the app) are kept as a full
/// project keeps them.
pub(crate) fn save_lite_to(app: &mut App, path: PathBuf) {
    let mut plates = app.all_plates();
    let dir = path.parent().map(Path::to_path_buf).unwrap_or_default();
    let repair = repair_on_import(app);
    // What each file part gives now and its fingerprint, read once.
    let mut read: HashMap<(PathBuf, String, usize), Option<(Mesh, String)>> = HashMap::new();
    // By shape: its link, and what it went through since it was read.
    let mut links: HashMap<usize, (rs_scene::LinkedMesh, Mat4)> = HashMap::new();
    let mut seen = std::collections::HashSet::new();
    for o in plates.iter().flat_map(|p| &p.objects) {
        let key = Arc::as_ptr(&o.mesh) as usize;
        let Some(src) = app.watch.sources.get(&o.id) else {
            continue;
        };
        if !seen.insert(key) || src.baked.inverse_affine().is_none() {
            continue;
        }
        let file = std::fs::canonicalize(&src.path).unwrap_or_else(|_| src.path.clone());
        let Some((now, md5)) = read
            .entry((file.clone(), src.part.clone(), src.nth))
            .or_insert_with(|| {
                let m = load_part(&file, &src.part, src.nth, repair.as_ref()).ok()?;
                let md5 = rs_scene::LinkedMesh::fingerprint(&m).ok()?;
                Some((m, md5))
            })
            .as_ref()
        else {
            continue;
        };
        let as_read = if src.baked == Mat4::IDENTITY {
            Ok(md5.clone())
        } else {
            rs_scene::LinkedMesh::fingerprint(&now.transformed(&src.baked))
        };
        let mine = rs_scene::LinkedMesh::fingerprint(&o.mesh);
        if matches!((mine, as_read), (Ok(a), Ok(b)) if a == b) {
            let relative = file
                .strip_prefix(std::fs::canonicalize(&dir).unwrap_or_else(|_| dir.clone()))
                .ok()
                .map(|r| r.to_string_lossy().into_owned());
            let link = rs_scene::LinkedMesh {
                path: file.to_string_lossy().into_owned(),
                relative,
                part: src.part.clone(),
                nth: src.nth,
                md5: md5.clone(),
            };
            links.insert(key, (link, src.baked));
        }
    }
    // A linked model is saved as its file's shape: what that shape went
    // through moves into its transform (and its hollow's shape with it).
    for o in plates.iter_mut().flat_map(|p| &mut p.objects) {
        let Some((_, baked)) = links.get(&(Arc::as_ptr(&o.mesh) as usize)) else {
            continue;
        };
        if *baked != Mat4::IDENTITY {
            let back = baked.inverse_affine().unwrap_or(Mat4::IDENTITY);
            o.transform = o.transform * *baked;
            o.rebase_hollow(&back);
        }
    }
    let n = links.len();
    match rs_scene::save_linked_plates(&plates, &path, &|m| {
        links
            .get(&(Arc::as_ptr(m) as usize))
            .map(|(l, _)| l.clone())
    }) {
        Ok(()) => {
            app.message = Some((
                if n > 0 {
                    crate::i18n::trf(
                        "Saved {}, leaving {} model(s) in their own files: keep those files with it",
                        &[&path.display(), &n],
                    )
                } else {
                    crate::i18n::trf(
                        "Saved {} as a full project: no model is still as its file has it",
                        &[&path.display()],
                    )
                },
                false,
            ));
            crate::settings_ui::project_saved(app, &path);
            app.project_path = Some(path);
            // Save in place keeps it lite while it leaves any model out.
            app.project_lite = n > 0;
            app.saved_version = Some(app.version);
        }
        Err(e) => app.message = Some((crate::i18n::trf("Could not save: {}", &[&e]), true)),
    }
}

/// Where a lite project's model file is: where it was, else beside the
/// project as it was then.
pub fn find_linked(l: &rs_scene::LinkedMesh, project_dir: &Path) -> Option<PathBuf> {
    let at = PathBuf::from(&l.path);
    if at.is_file() {
        return Some(at);
    }
    l.relative
        .as_ref()
        .map(|r| project_dir.join(r))
        .filter(|p| p.is_file())
}

/// The "Model file changed" notice's card, in [`App::left_cards`].
pub fn card_id() -> egui::Id {
    egui::Id::unique("model file changed")
}

/// Look at the files and show the "file changed" notice.
pub fn frame(app: &mut App, ctx: &egui::Context) {
    if !app.settings.prefs.watch_files || app.watch.sources.is_empty() {
        return;
    }
    let scene = &app.scene;
    app.watch.look(|id| scene.object(id).is_some(), false);
    // Keep looking while nothing else redraws the window.
    ctx.request_repaint_after(EVERY);
    if app.watch.changed.is_empty() {
        return;
    }
    // In the 3-D view's lower left corner, under the save reminder.
    let card_id = card_id();
    let Some((view, bottom)) = app.left_card(ctx, card_id) else {
        return;
    };
    let mut act: Option<(u64, bool)> = None;
    let card = crate::layout::view_card(
        ctx,
        card_id,
        Some(tr("Model file changed")),
        view,
        egui::Align2::LEFT_BOTTOM,
        bottom,
        |ui| {
            ui.horizontal_top(|ui| {
                ui.vertical(|ui| {
                    ui.add_space(2.0);
                    theme::status_icon(ui, color::Status::Attention);
                });
                ui.vertical(|ui| {
                    ui.label(Text::ink(tr("Model file changed")).strong());
                    ui.label(Text::muted(tr("A newer version of these files was saved:")));
                });
            });
            for &id in &app.watch.changed {
                let Some(o) = app.scene.object(id) else {
                    continue;
                };
                ui.horizontal_wrapped(|ui| {
                    ui.label(&o.name);
                    if Button::new("Reload").show(ui).clicked() {
                        act = Some((id, true));
                    }
                    if Button::new("Ignore").show(ui).clicked() {
                        act = Some((id, false));
                    }
                });
            }
        },
    );
    app.left_cards.drawn(card_id, card.response.rect);
    match act {
        Some((id, true)) => {
            let r = reload(app, id);
            app.message = Some(match r {
                Ok(m) => (m, false),
                Err(e) => (crate::i18n::trf("Could not reload: {}", &[&e]), true),
            });
        }
        Some((id, false)) => app.watch.changed.retain(|c| *c != id),
        None => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_version_of_the_file_is_noticed_once() {
        let dir = std::env::temp_dir().join(format!("rs-watch-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("a.stl");
        std::fs::write(&path, b"one").unwrap();
        let mut w = Watch::default();
        w.remember(7, path.clone(), "a".into(), 0, Mat4::IDENTITY);
        w.look(|_| true, true);
        assert!(w.changed.is_empty());
        std::fs::write(&path, b"version two").unwrap();
        w.look(|_| true, true);
        assert_eq!(w.changed, [7]);
        w.look(|_| true, true);
        assert_eq!(w.changed, [7], "noticed once");
        // A model taken off the plate is forgotten.
        w.look(|_| false, true);
        assert!(w.sources.is_empty() && w.changed.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
