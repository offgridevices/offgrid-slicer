//! Low-detail generator ("Simplify" on the Prepare screen): cuts a model's
//! triangle count while keeping its shape, previews the result with a
//! wireframe, and either replaces the model with it or exports it with a
//! baked normal map (OBJ + MTL + PNG) for previews and other 3-D apps.
//! It writes files any 3-D app opens.

use crate::i18n::tr;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use eframe::egui;
use rs_mesh::{BakeOptions, Mesh, SimplifyOptions};
use rs_scene::ObjectKind;

use crate::app::App;
use crate::jobs::{Job, take_done};
use crate::theme;
use crate::ui_kit::tokens::color;
use crate::ui_kit::{Button, Checkbox, Select, Text};

pub struct Preview {
    pub object: u64,
    /// The model mesh this was made from (a changed model drops it).
    from: Arc<Mesh>,
    pub mesh: Arc<Mesh>,
    /// Edges of `mesh` as line pieces.
    wire: Arc<Mesh>,
}

pub struct Exported {
    files: Vec<PathBuf>,
    size: u32,
    rgba: Vec<u8>,
}

pub struct LowDetailUi {
    pub target: usize,
    pub aggressiveness: f64,
    pub texture: u32,
    pub border: u32,
    pub spacing: u32,
    pub show_original: bool,
    pub wireframe: bool,
    pub preview: Option<Preview>,
    job: Option<Job<Result<Preview, String>>>,
    export_job: Option<Job<Result<Exported, String>>>,
    pub note: Option<(String, bool)>,
    normal_tex: Option<egui::TextureHandle>,
}

impl Default for LowDetailUi {
    fn default() -> Self {
        Self {
            target: 2000,
            aggressiveness: 7.0,
            texture: 2048,
            border: 2,
            spacing: 4,
            show_original: false,
            wireframe: true,
            preview: None,
            job: None,
            export_job: None,
            note: None,
            normal_tex: None,
        }
    }
}

impl LowDetailUi {
    pub fn busy(&self) -> bool {
        self.job.is_some() || self.export_job.is_some()
    }

    /// The mesh to draw for `object` while a preview of it is shown.
    pub fn shown_mesh(&self, object: u64) -> Option<Arc<Mesh>> {
        self.preview
            .as_ref()
            .filter(|p| p.object == object && !self.show_original)
            .map(|p| p.mesh.clone())
    }

    /// The preview's wireframe (object, edges), when switched on.
    pub fn wire(&self) -> Option<(u64, Arc<Mesh>)> {
        self.preview
            .as_ref()
            .filter(|_| self.wireframe && !self.show_original)
            .map(|p| (p.object, p.wire.clone()))
    }
}

/// Binary STL size for a triangle count.
fn stl_bytes(triangles: usize) -> u64 {
    84 + 50 * triangles as u64
}

fn megabytes(bytes: u64) -> String {
    if bytes >= 1_000_000 {
        format!("{:.1} MB", bytes as f64 / 1e6)
    } else {
        format!("{:.0} kB", bytes as f64 / 1e3)
    }
}

pub fn start_preview(app: &mut App, ctx: &egui::Context, id: u64) {
    let Some(o) = app.scene.object(id) else {
        return;
    };
    if app.low_detail.job.is_some() {
        return;
    }
    let from = o.mesh.clone();
    let opts = SimplifyOptions {
        target_triangles: app.low_detail.target,
        aggressiveness: app.low_detail.aggressiveness,
    };
    app.low_detail.job = Some(Job::spawn("Simplifying", ctx, move |_| {
        let mesh = rs_mesh::simplify(&from, &opts);
        if mesh.triangles.is_empty() {
            return Err(crate::i18n::tr("Simplifying left nothing of this model").to_string());
        }
        let wire = Arc::new(crate::view_tools::edges(&mesh));
        Ok(Preview {
            object: id,
            from,
            mesh: Arc::new(mesh),
            wire,
        })
    }));
}

/// Swap the model's mesh for the previewed one (undoable).
pub fn replace(app: &mut App) {
    let Some(p) = app.low_detail.preview.take() else {
        return;
    };
    let Some(o) = app.scene.object(p.object) else {
        return;
    };
    if !Arc::ptr_eq(&o.mesh, &p.from) {
        return;
    }
    let (before, after) = (o.mesh.triangles.len(), p.mesh.triangles.len());
    app.checkpoint();
    if let Some(o) = app.scene.object_mut(p.object) {
        o.mesh = p.mesh;
    }
    crate::supports::reshaped(app, p.object);
    app.changed();
    app.low_detail.note = Some((
        crate::i18n::trf(
            "Model simplified from {} to {} triangles",
            &[&before, &after],
        ),
        false,
    ));
}

pub fn export_dialog(app: &mut App) {
    let name = app
        .low_detail
        .preview
        .as_ref()
        .and_then(|p| app.scene.object(p.object))
        .map(|o| format!("{}-low.obj", o.name.trim_end_matches(".stl")))
        .unwrap_or_else(|| "low-detail.obj".into());
    crate::file_window::ask(
        &mut app.file_window,
        rfd::AsyncFileDialog::new()
            .set_title(tr("Export low-detail model"))
            .add_filter("OBJ with normal map", &["obj"])
            .set_file_name(name),
        crate::file_window::Pick::Save,
        |app, ctx, mut p| export_to(app, ctx, p.remove(0)),
    );
}

/// Bake the normal map and write `<stem>.obj`, `<stem>.mtl` and
/// `<stem>_normal.png` next to `path`, in plate coordinates.
pub fn export_to(app: &mut App, ctx: &egui::Context, path: PathBuf) {
    let ld = &app.low_detail;
    let Some(p) = &ld.preview else { return };
    let Some(o) = app.scene.object(p.object) else {
        return;
    };
    if ld.export_job.is_some() {
        return;
    }
    let (low, high) = (p.mesh.clone(), o.mesh.clone());
    let transform = o.transform;
    let opts = BakeOptions {
        size: ld.texture,
        border_px: ld.border,
        spacing_px: ld.spacing,
    };
    app.low_detail.export_job = Some(Job::spawn("Baking normal map", ctx, move |_| {
        let low = low.transformed(&transform);
        let high = high.transformed(&transform);
        let map = rs_mesh::bake_normal_map(&low, &high, &opts)?;
        write_files(&path, &low, &map)
    }));
}

fn write_files(path: &Path, low: &Mesh, map: &rs_mesh::NormalMap) -> Result<Exported, String> {
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "low-detail".into());
    let dir = path.parent().unwrap_or(Path::new("."));
    let (obj, mtl, png) = (
        dir.join(format!("{stem}.obj")),
        format!("{stem}.mtl"),
        format!("{stem}_normal.png"),
    );
    let write = |p: &Path, bytes: &[u8]| {
        std::fs::write(p, bytes).map_err(|e| format!("{}: {e}", p.display()))
    };
    write(
        &obj,
        rs_mesh::bake::textured_obj(low, &map.uvs, &mtl, "lowdetail").as_bytes(),
    )?;
    write(
        &dir.join(&mtl),
        rs_mesh::bake::textured_mtl("lowdetail", &png).as_bytes(),
    )?;
    write(
        &dir.join(&png),
        &rs_camera::png::encode_rgba(map.size, map.size, &map.rgba),
    )?;
    Ok(Exported {
        files: vec![obj, dir.join(mtl), dir.join(png)],
        size: map.size,
        rgba: map.rgba.clone(),
    })
}

pub fn poll(app: &mut App, ctx: &egui::Context) {
    if let Some(r) = take_done(&mut app.low_detail.job) {
        match r {
            Ok(p) => {
                app.low_detail.preview = Some(p);
                app.low_detail.note = None;
            }
            Err(e) => app.low_detail.note = Some((e, true)),
        }
    }
    if let Some(r) = take_done(&mut app.low_detail.export_job) {
        match r {
            Ok(e) => {
                let bytes: u64 = e
                    .files
                    .iter()
                    .filter_map(|f| std::fs::metadata(f).ok())
                    .map(|m| m.len())
                    .sum();
                let folder = e.files[0]
                    .parent()
                    .map(|d| d.display().to_string())
                    .unwrap_or_default();
                app.low_detail.note = Some((
                    crate::i18n::trf(
                        "Exported {} with its material and normal map ({}) to {}",
                        &[
                            &e.files[0]
                                .file_name()
                                .map(|n| n.to_string_lossy().into_owned())
                                .unwrap_or_default(),
                            &megabytes(bytes),
                            &folder,
                        ],
                    ),
                    false,
                ));
                // Thumbnail of the map for the panel.
                let n = e.size as usize;
                let step = (n / 256).max(1);
                let m = n / step;
                let mut small = Vec::with_capacity(m * m * 4);
                for y in 0..m {
                    for x in 0..m {
                        let i = (y * step * n + x * step) * 4;
                        small.extend_from_slice(&e.rgba[i..i + 4]);
                    }
                }
                let img = egui::ColorImage::from_rgba_unmultiplied([m, m], &small);
                app.low_detail.normal_tex =
                    Some(ctx.load_texture("normal map", img, egui::TextureOptions::LINEAR));
            }
            Err(e) => {
                app.low_detail.note = Some((crate::i18n::trf("Could not export: {}", &[&e]), true))
            }
        }
    }
    // A preview of a model that has changed or gone is stale.
    let stale = app.low_detail.preview.as_ref().is_some_and(|p| {
        app.scene
            .object(p.object)
            .is_none_or(|o| !Arc::ptr_eq(&o.mesh, &p.from))
            || app.selected != Some(p.object)
    });
    if stale {
        app.low_detail.preview = None;
    }
}

/// The "Simplify (low detail)" section of the Prepare panel.
pub fn panel(app: &mut App, ui: &mut egui::Ui) {
    let Some(id) = app.selected.filter(|id| {
        app.scene
            .object(*id)
            .is_some_and(|o| o.kind == ObjectKind::Model)
    }) else {
        return;
    };
    let now = app
        .scene
        .object(id)
        .map(|o| o.mesh.triangles.len())
        .unwrap_or(0);
    let open = app.low_detail.preview.is_some();
    theme::fold(ui, "Simplify (low detail)", open, |ui| {
        // Its settings work together: a search that finds the box shows
        // all of it.
        let Some(()) = crate::settings_search::extra(ui, |_| ()) else {
            return;
        };
        ui.label(
            Text::help(tr("Fewer triangles, same shape: lighter files and a faster app for huge scans. The export also keeps the fine detail as a normal-map texture.")),
        );
        theme::row(
            ui,
            "Triangles now",
            &format!("{now} ({})", megabytes(stl_bytes(now))),
        );
        let ld = &mut app.low_detail;
        ui.horizontal(|ui| {
            let name = ui.label(Text::muted(tr("Keep")));
            let r = ui.add(
                crate::ui_kit::NumberField::new(&mut ld.target)
                    .custom_parser(crate::limits::parse)
                    .range(4..=now.max(4))
                    .speed(20.0)
                    .suffix(" triangles"),
            );
            crate::explain::on_hover(r, crate::explain::Topic::KeepTriangles).labelled_by(name.id);
        });
        // The slider beside its name, or under it where the panel is
        // narrow.
        crate::layout::beside_or_under(
            ui,
            "aggressiveness",
            |ui| ui.label(Text::muted(tr("Aggressiveness"))),
            |ui, _| {
                let slider = egui::Slider::new(&mut ld.aggressiveness, 2.0..=10.0)
                    .custom_parser(crate::limits::parse)
                    .step_by(0.5)
                    .max_decimals(1);
                let r = crate::layout::filling_slider(ui, slider);
                crate::explain::on_hover(r, crate::explain::Topic::Aggressiveness)
                    // Named itself, not by the label: the slider's number
                    // box takes its name from the slider.
                    .accessible_name(tr("Aggressiveness"));
            },
        );
        let busy = ld.job.is_some();
        if Button::new(if busy { "Simplifying…" } else { "Preview" })
            .enabled(!busy)
            .show(ui)
            .clicked()
        {
            start_preview(app, ui.ctx(), id);
        }
        let ld = &mut app.low_detail;
        if let Some(p) = ld.preview.as_ref().filter(|p| p.object == id) {
            let after = p.mesh.triangles.len();
            theme::row(
                ui,
                "Result",
                &crate::i18n::trf(
                    "{} triangles ({}, {} % of now)",
                    &[
                        &after,
                        &megabytes(stl_bytes(after)),
                        &format!("{:.1}", after as f64 / now.max(1) as f64 * 100.0),
                    ],
                ),
            );
            crate::ui_kit::audit::not_a_setting(
                Checkbox::new(&mut ld.show_original, "Show the original").show(ui),
                "how the preview is shown; changes no model",
            );
            crate::ui_kit::audit::not_a_setting(
                Checkbox::new(&mut ld.wireframe, "Wireframe")
                    .enabled(!ld.show_original)
                    .show(ui),
                "how the preview is shown; changes no model",
            );
            let mut replace_now = false;
            ui.horizontal(|ui| {
                if Button::new("Replace model")
                    .show(ui)
                    .on_hover_text(tr(
                        "Use the simplified mesh for this model (Cmd+Z undoes it)",
                    ))
                    .clicked()
                {
                    replace_now = true;
                }
                if Button::new("Discard").show(ui).clicked() {
                    ld.preview = None;
                }
            });
            if replace_now {
                replace(app);
                return;
            }
            let ld = &mut app.low_detail;
            ui.add_space(4.0);
            let heading = ui.label(Text::strong(tr("Normal map"))).id;
            ui.horizontal(|ui| {
                let name = ui.label(Text::muted(tr("Texture")));
                let r = Select::new("normal map size")
                    .selected_text(format!("{} px", ld.texture))
                    .show(ui, |ui| {
                        for s in [512, 1024, 2048, 4096] {
                            crate::menus::option_value(ui, &mut ld.texture, s, format!("{s} px"));
                        }
                    })
                    .response;
                crate::explain::on_hover(
                    r,
                    crate::explain::Topic::Words(crate::explain::Words::NormalMapTexture),
                )
                .labelled_by(heading)
                .labelled_by(name.id);
            });
            ui.horizontal(|ui| {
                let name = ui.label(Text::muted(tr("Border")));
                let r = ui.add(
                    crate::limits::Field::count(&mut ld.border, crate::limits::NORMAL_MAP_PAD_PX)
                        .suffix(" px"),
                );
                crate::explain::on_hover(
                    r,
                    crate::explain::Topic::Words(crate::explain::Words::NormalMapBorder),
                )
                .labelled_by(heading)
                .labelled_by(name.id);
                let name = ui.label(Text::muted(tr("Spacing")));
                let r = ui.add(
                    crate::limits::Field::count(&mut ld.spacing, crate::limits::NORMAL_MAP_PAD_PX)
                        .suffix(" px"),
                );
                crate::explain::on_hover(
                    r,
                    crate::explain::Topic::Words(crate::explain::Words::NormalMapSpacing),
                )
                .labelled_by(heading)
                .labelled_by(name.id);
            });
            let exporting = ld.export_job.is_some();
            if Button::new(if exporting {
                "Baking…"
            } else {
                "Export OBJ with normal map…"
            })
            .enabled(!exporting)
            .show(ui)
            .clicked()
            {
                export_dialog(app);
            }
        }
        let ld = &app.low_detail;
        if let Some((text, bad)) = &ld.note {
            ui.label(Text::tinted(
                text,
                if *bad { color::warn() } else { color::ok() },
            ));
        }
        if let Some(tex) = &ld.normal_tex {
            let w = ui.available_width().min(256.0);
            ui.image((tex.id(), egui::vec2(w, w)));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// On a real GPU the wireframe darkens the model where its edges run.
    /// `RS_MODEL` draws that model instead of a ball; `RS_LOWDETAIL_DUMP`
    /// saves the picture (PPM).
    #[test]
    fn wireframe_draws_over_the_model() {
        let Some(mut vp) = crate::viewport::headless_viewport() else {
            return;
        };
        let high = match std::env::var("RS_MODEL") {
            Ok(p) => rs_mesh::load_model(p).unwrap().remove(0).mesh,
            Err(_) => {
                let mut m = rs_mesh::cuboid(
                    rs_mesh::Vec3::new(-10.0, -10.0, 0.0),
                    rs_mesh::Vec3::new(10.0, 10.0, 20.0),
                );
                m.triangles.truncate(12);
                m
            }
        };
        let low = Arc::new(rs_mesh::simplify(&high, &SimplifyOptions::default()));
        let wire = Arc::new(crate::view_tools::edges(&low));
        let b = low.bounds();
        vp.camera.target = b.center();
        vp.camera.distance = b.size().length() * 1.5;
        vp.camera.set_view(35.0, 25.0);
        let fs = crate::viewport::FrameSettings {
            clip_at: f64::INFINITY,
            clip_from: f64::NEG_INFINITY,
            clip_axis: 2,
            clip_invert: false,
            overhang_tint: false,
            overhang_deg: 45.0,
            plate: [200.0, 200.0, 200.0],
            background: color::view_bg(),
            overhang_color: color::OVERHANG,
            plate_color: color::plate(),
            grid_color: color::plate_grid(),
            effects: crate::viewport::ViewEffects::NONE,
            outside: None,
            other_plates: Vec::new(),
        };
        let item = |mesh: Arc<Mesh>, color, lines| crate::viewport::DrawItem {
            mesh,
            transform: rs_mesh::Mat4::IDENTITY,
            color,
            unlit: lines,
            ignore_clip: false,
            lines,
            tint_overhangs: false,
            casts_shadow: false,
            marks_outside: false,
        };
        let size = [640, 480];
        let model = item(low.clone(), color::model(), false);
        vp.render(size, std::slice::from_ref(&model), &fs);
        let plain = vp.read_pixels();
        vp.render(size, &[model, item(wire, color::WIREFRAME, true)], &fs);
        let px = vp.read_pixels();
        if let Ok(out) = std::env::var("RS_LOWDETAIL_DUMP") {
            let mut ppm = format!("P6 {} {} 255\n", size[0], size[1]).into_bytes();
            for p in &px {
                ppm.extend_from_slice(&p[..3]);
            }
            std::fs::write(out, ppm).unwrap();
        }
        let darker = plain
            .iter()
            .zip(&px)
            .filter(|(a, b)| a[0] > 120 && u16::from(b[0]) + 40 < u16::from(a[0]))
            .count();
        assert!(darker > 300, "{darker}");
    }

    #[test]
    fn sizes_read_well() {
        assert_eq!(stl_bytes(2000), 100_084);
        assert_eq!(megabytes(100_084), "100 kB");
        assert_eq!(megabytes(7_500_084), "7.5 MB");
    }
}
