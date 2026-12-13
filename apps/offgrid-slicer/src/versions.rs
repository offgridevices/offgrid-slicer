//! Autosaved versions of an open project: while a project is open, autosave
//! also writes a dated copy into a folder beside it
//! (`plate_autosave/plate_2026-12-06_14-05-09.rsproj` for `plate.rsproj`,
//! in UTC), keeping the newest [`KEEP`]. Opening the project when a newer
//! version is there, or when the project itself cannot be read, offers that
//! version instead.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use eframe::egui;

use crate::app::App;
use crate::i18n::{tr, trf};
use crate::ui_kit::Button;
use crate::ui_kit::segmented;

/// Versions kept per project; older ones are removed as new ones come.
pub const KEEP: usize = 10;

/// The folder a project's versions are in.
pub fn dir_for(project: &Path) -> Option<PathBuf> {
    let stem = project.file_stem()?.to_string_lossy();
    Some(project.with_file_name(format!("{stem}_autosave")))
}

/// Whether `name` is one of `stem`'s versions: `{stem}_YYYY-MM-DD_HH-MM-SS.rsproj`.
fn is_version(name: &str, stem: &str) -> bool {
    let Some(date) = name
        .strip_prefix(stem)
        .and_then(|r| r.strip_prefix('_'))
        .and_then(|r| r.strip_suffix(".rsproj"))
    else {
        return false;
    };
    date.len() == 19
        && date.char_indices().all(|(i, c)| match i {
            4 | 7 | 13 | 16 => c == '-',
            10 => c == '_',
            _ => c.is_ascii_digit(),
        })
}

/// The project a version belongs to, if `path` is one.
pub fn project_of(path: &Path) -> Option<PathBuf> {
    let name = path.file_name()?.to_string_lossy();
    let folder = path.parent()?;
    let stem = folder.file_name()?.to_string_lossy();
    let stem = stem.strip_suffix("_autosave")?;
    is_version(&name, stem).then(|| folder.with_file_name(format!("{stem}.rsproj")))
}

/// The project's versions, oldest first.
pub fn list(project: &Path) -> Vec<PathBuf> {
    let (Some(dir), Some(stem)) = (dir_for(project), project.file_stem()) else {
        return Vec::new();
    };
    let stem = stem.to_string_lossy();
    let mut found: Vec<PathBuf> = std::fs::read_dir(&dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .is_some_and(|n| is_version(&n.to_string_lossy(), &stem))
        })
        .collect();
    // The dates in the names sort as the times they were written.
    found.sort();
    found
}

/// Write the plates as a version of `project` made at `secs` (seconds
/// since 1970), and remove the oldest beyond [`KEEP`].
pub fn write(plates: &[rs_scene::Scene], project: &Path, secs: i64) -> Result<PathBuf, String> {
    let dir = dir_for(project).ok_or("the project has no file name")?;
    let stem = project.file_stem().unwrap_or_default().to_string_lossy();
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let iso = rs_engine::iso_utc(secs, 0);
    // "YYYY-MM-DDTHH:MM:SS.sssZ" → "YYYY-MM-DD_HH-MM-SS"
    let date = format!("{}_{}", &iso[..10], iso[11..19].replace(':', "-"));
    let path = dir.join(format!("{stem}_{date}.rsproj"));
    rs_scene::save_plates(plates, &path).map_err(|e| e.to_string())?;
    let all = list(project);
    for old in &all[..all.len().saturating_sub(KEEP)] {
        let _ = std::fs::remove_file(old);
    }
    Ok(path)
}

/// The newest version of `project`, if it was written after the project.
fn newer(project: &Path) -> Option<(PathBuf, SystemTime)> {
    let saved = std::fs::metadata(project).and_then(|m| m.modified()).ok()?;
    let latest = list(project).pop()?;
    let when = std::fs::metadata(&latest).and_then(|m| m.modified()).ok()?;
    (when > saved).then_some((latest, when))
}

/// A version offered in place of the project just opened.
#[derive(Debug, Clone)]
pub struct Offer {
    project: PathBuf,
    version: PathBuf,
    when: SystemTime,
    /// The project itself could not be read.
    unreadable: bool,
}

/// After `project` opened (or, with `failed`, did not): offer its newest
/// version when that is newer, or when the project could not be read.
pub fn opened(app: &mut App, project: &Path, failed: bool) {
    app.version_offer = None;
    if project_of(project).is_some() {
        return;
    }
    let found = if failed {
        list(project).pop().and_then(|v| {
            let when = std::fs::metadata(&v).and_then(|m| m.modified()).ok()?;
            Some((v, when))
        })
    } else {
        newer(project)
    };
    app.version_offer = found.map(|(version, when)| Offer {
        project: project.to_path_buf(),
        version,
        when,
        unreadable: failed,
    });
}

/// Open the offered version in the project's place: Save writes it over
/// the project.
fn open_version(app: &mut App, o: &Offer) {
    // Not the project as saved: Save writes it there.
    if !app.open_copy(&o.version) {
        return;
    }
    app.project_path = Some(o.project.clone());
    app.message = Some((
        trf(
            "Opened the autosave from {}; Save puts it in {}",
            &[&crate::settings_ui::age_text(o.when), &name(&o.project)],
        ),
        false,
    ));
}

fn name(p: &Path) -> String {
    p.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// The offer, each frame while there is one.
pub fn dialog(app: &mut App, ctx: &egui::Context) {
    let Some(o) = app.version_offer.clone() else {
        return;
    };
    let mut choice = None;
    egui::Window::new(tr("Autosaved version"))
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        .show(ctx, |ui| {
            let age = crate::settings_ui::age_text(o.when);
            ui.label(if o.unreadable {
                trf(
                    "{} could not be opened. Its autosave from {} can be.",
                    &[&name(&o.project), &age],
                )
            } else {
                trf(
                    "{} has an autosave from {}, newer than the project as saved.",
                    &[&name(&o.project), &age],
                )
            });
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                let keep = if o.unreadable {
                    "Not now"
                } else {
                    "Keep the project"
                };
                if Button::new(keep).show(ui).clicked() {
                    choice = Some(false);
                }
                if segmented::toggle(ui, true, "Open the autosave").clicked() {
                    choice = Some(true);
                }
            });
        });
    let Some(open) = choice else {
        return;
    };
    app.version_offer = None;
    if open {
        open_version(app, &o);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_are_named_by_their_project_and_date() {
        assert!(is_version("plate_2026-12-06_14-05-09.rsproj", "plate"));
        assert!(!is_version("plate_2026-12-06.rsproj", "plate"));
        assert!(!is_version("plate_2026-12-06_14-05-09.stl", "plate"));
        assert!(!is_version("other_2026-12-06_14-05-09.rsproj", "plate"));
        let v = Path::new("/a/plate_autosave/plate_2026-12-06_14-05-09.rsproj");
        assert_eq!(project_of(v), Some(PathBuf::from("/a/plate.rsproj")));
        assert_eq!(project_of(Path::new("/a/plate.rsproj")), None);
        assert_eq!(
            dir_for(Path::new("/a/plate.rsproj")),
            Some(PathBuf::from("/a/plate_autosave"))
        );
    }

    #[test]
    fn only_the_newest_versions_are_kept() {
        let dir = std::env::temp_dir().join(format!("rs-versions-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let project = dir.join("plate.rsproj");
        let mut scene = rs_scene::Scene::new();
        scene.add_object(
            "cube",
            rs_scene::ObjectKind::Model,
            std::sync::Arc::new(rs_mesh::cuboid(
                rs_mesh::Vec3::ZERO,
                rs_mesh::Vec3::new(5.0, 5.0, 5.0),
            )),
            rs_mesh::Mat4::IDENTITY,
        );
        // Someone else's file in the folder is left alone.
        let vdir = dir_for(&project).unwrap();
        std::fs::create_dir_all(&vdir).unwrap();
        std::fs::write(vdir.join("notes.txt"), "mine").unwrap();
        for k in 0..(KEEP as i64 + 3) {
            write(std::slice::from_ref(&scene), &project, 1_800_000_000 + k).unwrap();
        }
        let all = list(&project);
        assert_eq!(all.len(), KEEP);
        assert!(
            all[0].ends_with("plate_2027-01-15_08-00-03.rsproj"),
            "{all:?}"
        );
        assert!(vdir.join("notes.txt").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
