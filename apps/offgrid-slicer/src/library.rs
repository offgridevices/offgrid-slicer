//! Model library: a folder of your own models, browsed with thumbnails and
//! added to the plate with a click, kept on the Mac.

use crate::i18n::tr;
use std::path::{Path, PathBuf};

use eframe::egui;
use rs_mesh::{Mesh, Vec3};

use crate::app::App;
use crate::icons::Icon;
use crate::jobs::{Job, take_done};
use crate::theme;
use crate::ui_kit::tokens::color;
use crate::ui_kit::tokens::text;
use crate::ui_kit::{Button, SearchField, Text};

/// Thumbnail size, pixels.
pub const THUMB_PX: usize = 96;
/// Model file types the library lists.
const EXTENSIONS: &[&str] = rs_mesh::io::IMPORT_EXTENSIONS;
/// Folders deeper than this under the library folder are not searched.
const MAX_DEPTH: usize = 4;
/// At most this many models are read from one folder tree.
const MAX_MODELS: usize = 400;

/// One model in the library.
pub struct Entry {
    pub path: PathBuf,
    pub name: String,
    /// Width, depth and height, mm.
    pub size: [f64; 3],
    pub triangles: usize,
    /// RGBA, `THUMB_PX` square.
    thumb: Vec<u8>,
    texture: Option<egui::TextureHandle>,
}

#[derive(Default)]
pub struct LibraryUi {
    pub open: bool,
    entries: Vec<Entry>,
    /// Files that could not be read, with the reason.
    failed: Vec<(PathBuf, String)>,
    /// More models than `MAX_MODELS` were found.
    truncated: bool,
    filter: String,
    scan: Option<Job<Scan>>,
    scanned: Option<PathBuf>,
}

#[cfg(test)]
impl LibraryUi {
    /// What is typed in its search box.
    pub fn filter(&self) -> &str {
        &self.filter
    }
}

struct Scan {
    entries: Vec<Entry>,
    failed: Vec<(PathBuf, String)>,
    truncated: bool,
}

/// Model files under `dir` (sorted, at most `limit`, and whether more were
/// left out).
/// Library folder made inside iCloud Drive by "Use iCloud Drive".
pub const ICLOUD_LIBRARY: &str = "OffGrid Slicer Library";

/// The iCloud Drive folder, when iCloud Drive is set up on this Mac. Files
/// put there are synced by macOS; the app itself goes online for nothing.
pub fn icloud_drive(home: &Path) -> Option<PathBuf> {
    let d = home.join("Library/Mobile Documents/com~apple~CloudDocs");
    d.is_dir().then_some(d)
}

pub fn find_models(dir: &Path, limit: usize) -> (Vec<PathBuf>, bool) {
    let mut out = Vec::new();
    let mut stack = vec![(dir.to_path_buf(), 0usize)];
    let mut more = false;
    while let Some((d, depth)) = stack.pop() {
        let Ok(read) = std::fs::read_dir(&d) else {
            continue;
        };
        let mut items: Vec<PathBuf> = read.filter_map(|e| e.ok().map(|e| e.path())).collect();
        items.sort();
        for p in items {
            let name = p.file_name().map(|n| n.to_string_lossy().into_owned());
            if name.as_deref().is_some_and(|n| n.starts_with('.')) {
                continue;
            }
            // Links are not followed, so a link loop cannot trap the scan.
            let Ok(meta) = std::fs::symlink_metadata(&p) else {
                continue;
            };
            if meta.is_dir() {
                if depth < MAX_DEPTH {
                    stack.push((p, depth + 1));
                }
            } else if meta.is_file()
                && p.extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| EXTENSIONS.contains(&e.to_ascii_lowercase().as_str()))
            {
                if out.len() == limit {
                    more = true;
                    continue;
                }
                out.push(p);
            }
        }
    }
    out.sort();
    (out, more)
}

/// A small shaded picture of `mesh` from the default view direction
/// (front left, from above), orthographic, on a clear background.
pub fn thumbnail(mesh: &Mesh, px: usize) -> Vec<u8> {
    let mut rgba = vec![0u8; px * px * 4];
    let b = mesh.bounds();
    if mesh.triangles.is_empty() || !b.max.x.is_finite() {
        return rgba;
    }
    // Camera basis: the app's home view (yaw -30°, pitch 28°).
    let (yaw, pitch) = ((-30.0f64).to_radians(), 28.0f64.to_radians());
    let back = Vec3::new(
        yaw.sin() * pitch.cos(),
        -yaw.cos() * pitch.cos(),
        pitch.sin(),
    );
    let right = Vec3::new(0.0, 0.0, 1.0).cross(back).normalized();
    let up = back.cross(right);
    let c = b.center();
    let project = |p: Vec3| {
        let d = p - c;
        [d.dot(right), d.dot(up), d.dot(back)]
    };
    let pts: Vec<[f64; 3]> = mesh
        .positions
        .iter()
        .map(|&p| project(Vec3::from_f32(p)))
        .collect();
    let half = pts
        .iter()
        .map(|p| p[0].abs().max(p[1].abs()))
        .fold(0.0f64, f64::max)
        .max(1e-9);
    let scale = (px as f64 * 0.46) / half;
    let to_px = |p: [f64; 3]| {
        [
            px as f64 / 2.0 + p[0] * scale,
            px as f64 / 2.0 - p[1] * scale,
            p[2],
        ]
    };
    let light = (back + up * 0.6 + right * 0.3).normalized();
    let base = color::model();
    let mut depth = vec![f64::NEG_INFINITY; px * px];
    for t in &mesh.triangles {
        let [a, bb, cc] = t.map(|i| pts[i as usize]);
        let n = {
            let u = Vec3::new(bb[0] - a[0], bb[1] - a[1], bb[2] - a[2]);
            let v = Vec3::new(cc[0] - a[0], cc[1] - a[1], cc[2] - a[2]);
            u.cross(v)
        };
        // Faces turned away (normal pointing into the screen) are hidden.
        if n.z <= 0.0 {
            continue;
        }
        let n = n.normalized();
        let lit_view = Vec3::new(light.dot(right), light.dot(up), light.dot(back));
        let shade = 0.35 + 0.65 * n.dot(lit_view).max(0.0);
        let [a, bb, cc] = [a, bb, cc].map(to_px);
        let x0 = a[0].min(bb[0]).min(cc[0]).floor().max(0.0) as usize;
        let x1 = (a[0].max(bb[0]).max(cc[0]).ceil() as usize).min(px - 1);
        let y0 = a[1].min(bb[1]).min(cc[1]).floor().max(0.0) as usize;
        let y1 = (a[1].max(bb[1]).max(cc[1]).ceil() as usize).min(px - 1);
        let area = (bb[0] - a[0]) * (cc[1] - a[1]) - (bb[1] - a[1]) * (cc[0] - a[0]);
        if area.abs() < 1e-12 || x0 > x1 || y0 > y1 {
            continue;
        }
        for y in y0..=y1 {
            for x in x0..=x1 {
                let (fx, fy) = (x as f64 + 0.5, y as f64 + 0.5);
                let w0 = (bb[0] - fx) * (cc[1] - fy) - (bb[1] - fy) * (cc[0] - fx);
                let w1 = (cc[0] - fx) * (a[1] - fy) - (cc[1] - fy) * (a[0] - fx);
                let w2 = (a[0] - fx) * (bb[1] - fy) - (a[1] - fy) * (bb[0] - fx);
                let inside = if area > 0.0 {
                    w0 >= 0.0 && w1 >= 0.0 && w2 >= 0.0
                } else {
                    w0 <= 0.0 && w1 <= 0.0 && w2 <= 0.0
                };
                if !inside {
                    continue;
                }
                let z = (w0 * a[2] + w1 * bb[2] + w2 * cc[2]) / area;
                let k = y * px + x;
                if z > depth[k] {
                    depth[k] = z;
                    for (ch, v) in base[..3].iter().enumerate() {
                        rgba[k * 4 + ch] =
                            (v * shade as f32 * 255.0).round().clamp(0.0, 255.0) as u8;
                    }
                    rgba[k * 4 + 3] = 255;
                }
            }
        }
    }
    rgba
}

fn read_entry(path: &Path) -> Result<Entry, String> {
    let objects = rs_mesh::load_model(path).map_err(|e| e.to_string())?;
    let mut mesh = Mesh::default();
    for o in objects {
        let m = if o.transform == rs_mesh::Mat4::IDENTITY {
            o.mesh
        } else {
            o.mesh.transformed(&o.transform)
        };
        mesh.append(&m);
    }
    let s = mesh.bounds().size();
    Ok(Entry {
        name: path
            .file_stem()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default(),
        path: path.to_path_buf(),
        size: [s.x, s.y, s.z],
        triangles: mesh.triangles.len(),
        thumb: thumbnail(&mesh, THUMB_PX),
        texture: None,
    })
}

/// Read the library folder again in the background.
pub fn rescan(app: &mut App, ctx: &egui::Context) {
    let Some(dir) = app.settings.prefs.library_dir.clone() else {
        return;
    };
    if app.library.scan.is_some() {
        return;
    }
    app.library.scanned = Some(dir.clone());
    app.library.scan = Some(Job::spawn("Reading the library", ctx, move |ctl| {
        let (files, truncated) = find_models(&dir, MAX_MODELS);
        let mut scan = Scan {
            entries: Vec::new(),
            failed: Vec::new(),
            truncated,
        };
        for (i, f) in files.iter().enumerate() {
            if ctl.cancel_flag().load(std::sync::atomic::Ordering::Relaxed) {
                break;
            }
            match read_entry(f) {
                Ok(e) => scan.entries.push(e),
                Err(e) => scan.failed.push((f.clone(), e)),
            }
            ctl.set_progress((i + 1) as f64 / files.len().max(1) as f64);
        }
        scan
    }));
}

pub fn poll(app: &mut App) {
    if let Some(scan) = take_done(&mut app.library.scan) {
        app.library.entries = scan.entries;
        app.library.failed = scan.failed;
        app.library.truncated = scan.truncated;
    }
}

pub fn busy(app: &App) -> bool {
    app.library.scan.is_some()
}

/// The library window (toolbar "Library", File > Model library).
pub fn window(app: &mut App, ctx: &egui::Context) {
    if !app.library.open {
        return;
    }
    let search_box = egui::Id::unique("library_search");
    if crate::app::search_window_escape(ctx, &mut app.library.filter, search_box) {
        app.library.open = false;
        return;
    }
    if app.library.scanned != app.settings.prefs.library_dir && !busy(app) {
        rescan(app, ctx);
    }
    let mut open = true;
    let mut import = None;
    let centre = ctx.content_rect().center();
    egui::Window::new(tr("Model library"))
        .open(&mut open)
        .pivot(egui::Align2::CENTER_CENTER)
        .default_pos(centre)
        .default_size([560.0, 480.0])
        .resizable(true)
        .collapsible(false)
        .show(ctx, |ui| {
            let folder = app.settings.prefs.library_dir.as_ref().map_or_else(
                || tr("No folder chosen").to_string(),
                |d| d.display().to_string(),
            );
            theme::row(ui, "Folder", &folder);
            ui.horizontal_wrapped(|ui| {
                if Button::new("Choose folder…")
                    .icon(Icon::ChooseFolder)
                    .show(ui)
                    .clicked()
                {
                    crate::file_window::ask(
                        &mut app.file_window,
                        rfd::AsyncFileDialog::new().set_title(tr("Folder with your models")),
                        crate::file_window::Pick::Folder,
                        |app, _, mut d| {
                            app.settings.prefs.library_dir = Some(d.remove(0));
                            app.settings.mark_prefs();
                        },
                    );
                }
                let drive = rs_core::profiles::home_dir().and_then(|h| icloud_drive(&h));
                let in_cloud = drive.as_ref().is_some_and(|d| {
                    [ICLOUD_LIBRARY, rs_core::profiles::OLD_ICLOUD_LIBRARY]
                        .iter()
                        .any(|n| app.settings.prefs.library_dir.as_ref() == Some(&d.join(n)))
                });
                if let Some(cloud) = drive.map(|d| d.join(ICLOUD_LIBRARY))
                    && !in_cloud
                    && Button::new("Use iCloud Drive")
                        .icon(Icon::Cloud)
                        .show(ui)
                        .on_hover_text(crate::i18n::trf(
                            "Keep the library in iCloud Drive › {}: your other \
                             Macs see the same models",
                            &[&ICLOUD_LIBRARY],
                        ))
                        .clicked()
                {
                    match std::fs::create_dir_all(&cloud) {
                        Ok(()) => {
                            app.settings.prefs.library_dir = Some(cloud);
                            app.settings.mark_prefs();
                        }
                        Err(e) => {
                            app.message = Some((format!("{}: {e}", cloud.display()), true));
                        }
                    }
                }
                if app.settings.prefs.library_dir.is_some()
                    && Button::new("Refresh")
                        .icon(Icon::Refresh)
                        .enabled(!busy(app))
                        .show(ui)
                        .clicked()
                {
                    rescan(app, ctx);
                }
            });
            if app.settings.prefs.library_dir.is_none() {
                ui.label(tr(
                    "Choose the folder where you keep your STL, OBJ and 3MF files.",
                ));
                return;
            }
            SearchField::new(&mut app.library.filter, "Search models")
                .id(search_box)
                .show(ui);
            if let Some(job) = &app.library.scan {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(crate::i18n::trf(
                        "Reading models… {}%",
                        &[&format!("{:.0}", f64::from(job.progress()) * 100.0)],
                    ));
                });
                return;
            }
            let filter = app.library.filter.to_lowercase();
            let lib = &mut app.library;
            let shown: Vec<usize> = (0..lib.entries.len())
                .filter(|&i| {
                    filter.is_empty() || lib.entries[i].name.to_lowercase().contains(&filter)
                })
                .collect();
            ui.label(Text::muted(format!(
                "{}{}{}",
                crate::i18n::trf("{} of {} model(s)", &[&shown.len(), &lib.entries.len()]),
                if lib.truncated {
                    crate::i18n::trf(" (only the first {} are read)", &[&MAX_MODELS])
                } else {
                    String::new()
                },
                if lib.failed.is_empty() {
                    String::new()
                } else {
                    crate::i18n::trf(", {} could not be read", &[&lib.failed.len()])
                }
            )));
            egui::ScrollArea::vertical().show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    for i in shown {
                        let e = &mut lib.entries[i];
                        let tex = e.texture.get_or_insert_with(|| {
                            let img = egui::ColorImage::from_rgba_unmultiplied(
                                [THUMB_PX, THUMB_PX],
                                &e.thumb,
                            );
                            ctx.load_texture(
                                format!("library {}", e.path.display()),
                                img,
                                egui::TextureOptions::LINEAR,
                            )
                        });
                        let card = ui
                            .vertical(|ui| {
                                ui.set_width(THUMB_PX as f32 + 16.0);
                                let r = Button::picture(egui::Image::new((
                                    tex.id(),
                                    egui::vec2(THUMB_PX as f32, THUMB_PX as f32),
                                )))
                                .show(ui);
                                ui.label(Text::body(&e.name).size(text::HELP_SIZE));
                                ui.label(Text::help(format!(
                                    "{:.0} × {:.0} × {:.0} mm",
                                    e.size[0], e.size[1], e.size[2]
                                )));
                                r
                            })
                            .inner;
                        if card
                            .on_hover_text(format!(
                                "{}\n{}",
                                e.path.display(),
                                crate::i18n::trf(
                                    "{} triangles. Click to add it to the plate.",
                                    &[&e.triangles],
                                )
                            ))
                            .clicked()
                        {
                            import = Some(e.path.clone());
                        }
                    }
                });
            });
        });
    app.library.open = open;
    if let Some(path) = import {
        app.import_models(ctx, vec![path]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pixel(img: &[u8], x: usize, y: usize) -> [u8; 4] {
        let k = (y * THUMB_PX + x) * 4;
        [img[k], img[k + 1], img[k + 2], img[k + 3]]
    }

    /// A cube fills the middle of its thumbnail, leaves the corners clear,
    /// and shows its faces in different shades.
    #[test]
    fn a_cube_thumbnail_is_shaded_and_centred() {
        let m = rs_mesh::cuboid(Vec3::ZERO, Vec3::new(20.0, 20.0, 20.0));
        let img = thumbnail(&m, THUMB_PX);
        let c = THUMB_PX / 2;
        assert_eq!(pixel(&img, c, c)[3], 255);
        assert_eq!(pixel(&img, 0, 0)[3], 0);
        assert_eq!(pixel(&img, THUMB_PX - 1, THUMB_PX - 1)[3], 0);
        let mut shades: Vec<u8> = (0..THUMB_PX * THUMB_PX)
            .map(|k| &img[k * 4..k * 4 + 4])
            .filter(|p| p[3] == 255)
            .map(|p| p[0])
            .collect();
        shades.sort_unstable();
        shades.dedup();
        assert!(shades.len() >= 3, "{shades:?}");
    }

    /// Model files are found in subfolders (not hidden ones), sorted, and
    /// the count is capped.
    #[test]
    fn models_are_found_under_the_folder() {
        let dir = std::env::temp_dir().join(format!("rs-library-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("parts/deep")).unwrap();
        std::fs::create_dir_all(dir.join(".hidden")).unwrap();
        for f in [
            "b.stl",
            "a.OBJ",
            "notes.txt",
            "parts/c.3mf",
            "parts/deep/d.stl",
            ".hidden/e.stl",
        ] {
            std::fs::write(dir.join(f), b"x").unwrap();
        }
        let (all, more) = find_models(&dir, 10);
        let names: Vec<String> = all
            .iter()
            .map(|p| p.strip_prefix(&dir).unwrap().display().to_string())
            .collect();
        assert_eq!(names, ["a.OBJ", "b.stl", "parts/c.3mf", "parts/deep/d.stl"]);
        assert!(!more);
        let (two, more) = find_models(&dir, 2);
        assert_eq!(two.len(), 2);
        assert!(more);
        std::fs::remove_dir_all(&dir).ok();
    }
}
