//! File › Add shape or text…: simple solids, raised 3-D text and pictures
//! made solid (a relief, or a lithophane to hold to the light), made
//! here and placed beside the models already on the plate, or stamped onto
//! a model's surface: raised on it, or cut into it.

use crate::i18n::tr;
use crate::limits::{self, Field, Limit};

use eframe::egui;
use rs_mesh::{Mat4, Mesh, Vec3, shapes};
use rs_scene::{ObjectKind, ShapeFont, ShapeKind, ShapeRecipe};
use skrifa::instance::{LocationRef, Size};
use skrifa::outline::{DrawSettings, OutlinePen};
use skrifa::{FontRef, GlyphId, MetadataProvider};

use crate::app::App;
use crate::icons::Icon;
use crate::theme;
use crate::ui_kit::segmented;
use crate::ui_kit::tokens::space;
use crate::ui_kit::{Button, Text, TextField};

/// The kinds, in the window's order.
pub(crate) const KINDS: [ShapeKind; 8] = [
    ShapeKind::Cube,
    ShapeKind::Sphere,
    ShapeKind::Cylinder,
    ShapeKind::Cone,
    ShapeKind::Pyramid,
    ShapeKind::Ring,
    ShapeKind::Text,
    ShapeKind::Picture,
];

fn kind_name(k: ShapeKind) -> &'static str {
    match k {
        ShapeKind::Cube => "Cube",
        ShapeKind::Sphere => "Sphere",
        ShapeKind::Cylinder => "Cylinder",
        ShapeKind::Cone => "Cone",
        ShapeKind::Pyramid => "Pyramid",
        ShapeKind::Ring => "Ring",
        ShapeKind::Text => "Text",
        ShapeKind::Picture => "Picture",
    }
}

#[derive(Default)]
pub struct AddShapeUi {
    pub open: bool,
    /// The settings in the window.
    pub recipe: ShapeRecipe,
    /// The model the window changes, when it was opened to edit one.
    pub editing: Option<u64>,
    /// How the next click on a model stamps the shape or text onto it.
    pub stamp: Stamp,
    error: Option<String>,
}

/// How a shape or text goes onto a model's surface.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Stamp {
    /// Standing out of the surface, made part of the model.
    #[default]
    Raise,
    /// Sunk into the surface, as a hole that moves with the model.
    Cut,
}

/// How far a stamp reaches past the surface on its other side, mm: into
/// the model under raised letters, out of it over cut ones, so a curved
/// surface leaves no gap.
const STAMP_OVERLAP_MM: f64 = 0.5;

/// Collects a glyph's outline as polygons, curves flattened.
struct Flatten {
    loops: Vec<Vec<[f64; 2]>>,
    current: Vec<[f64; 2]>,
    scale: f64,
    at: [f64; 2],
}

/// Straight pieces per curve.
const CURVE_STEPS: usize = 8;

impl Flatten {
    fn point(&self, x: f32, y: f32) -> [f64; 2] {
        [
            self.at[0] + f64::from(x) * self.scale,
            self.at[1] + f64::from(y) * self.scale,
        ]
    }

    fn last(&self) -> [f64; 2] {
        *self.current.last().unwrap_or(&self.at)
    }

    fn finish(&mut self) {
        if self.current.len() >= 3 {
            self.loops.push(std::mem::take(&mut self.current));
        }
        self.current.clear();
    }
}

impl OutlinePen for Flatten {
    fn move_to(&mut self, x: f32, y: f32) {
        self.finish();
        let p = self.point(x, y);
        self.current.push(p);
    }

    fn line_to(&mut self, x: f32, y: f32) {
        let p = self.point(x, y);
        self.current.push(p);
    }

    fn quad_to(&mut self, cx: f32, cy: f32, x: f32, y: f32) {
        let (a, c, b) = (self.last(), self.point(cx, cy), self.point(x, y));
        for i in 1..=CURVE_STEPS {
            let t = i as f64 / CURVE_STEPS as f64;
            let u = 1.0 - t;
            self.current.push([
                u * u * a[0] + 2.0 * u * t * c[0] + t * t * b[0],
                u * u * a[1] + 2.0 * u * t * c[1] + t * t * b[1],
            ]);
        }
    }

    fn curve_to(&mut self, c0x: f32, c0y: f32, c1x: f32, c1y: f32, x: f32, y: f32) {
        let a = self.last();
        let (c0, c1, b) = (self.point(c0x, c0y), self.point(c1x, c1y), self.point(x, y));
        for i in 1..=CURVE_STEPS {
            let t = i as f64 / CURVE_STEPS as f64;
            let u = 1.0 - t;
            let (w0, w1, w2, w3) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
            self.current.push([
                w0 * a[0] + w1 * c0[0] + w2 * c1[0] + w3 * b[0],
                w0 * a[1] + w1 * c0[1] + w2 * c1[1] + w3 * b[1],
            ]);
        }
    }

    fn close(&mut self) {
        self.finish();
    }
}

/// Outlines of `text` in the font `data` (face `index`), capital letters
/// `letter_mm` tall, lines below one another, centred on the origin.
pub fn text_outlines(
    data: &[u8],
    index: u32,
    text: &str,
    letter_mm: f64,
) -> Result<Vec<Vec<[f64; 2]>>, String> {
    let font = FontRef::from_index(data, index)
        .map_err(|e| crate::i18n::trf("not a font file ({})", &[&e]))?;
    let size = Size::unscaled();
    let at = LocationRef::default();
    let m = font.metrics(size, at);
    let cap = m
        .cap_height
        .filter(|c| *c > 0.0)
        .unwrap_or(m.ascent * 0.7)
        .max(1.0);
    let scale = letter_mm / f64::from(cap);
    let line = f64::from(m.ascent - m.descent + m.leading) * scale;
    let advance = font.glyph_metrics(size, at);
    let charmap = font.charmap();
    let glyphs = font.outline_glyphs();
    let mut pen = Flatten {
        loops: Vec::new(),
        current: Vec::new(),
        scale,
        at: [0.0, 0.0],
    };
    for (row, text) in text.lines().enumerate() {
        pen.at = [0.0, -(row as f64) * line];
        for ch in text.chars() {
            let id = charmap.map(ch).unwrap_or(GlyphId::new(0));
            if let Some(g) = glyphs.get(id) {
                g.draw(DrawSettings::unhinted(size, at), &mut pen)
                    .map_err(|e| {
                        crate::i18n::trf(
                            "letter {} could not be read ({})",
                            &[&format!("{ch:?}"), &e],
                        )
                    })?;
                pen.finish();
            }
            pen.at[0] += f64::from(advance.advance_width(id).unwrap_or(0.0)) * scale;
        }
    }
    let mut loops = pen.loops;
    if loops.is_empty() {
        return Err(crate::i18n::tr("the text has no letters to raise").to_string());
    }
    let (mut lo, mut hi) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
    for p in loops.iter().flatten() {
        lo = [lo[0].min(p[0]), lo[1].min(p[1])];
        hi = [hi[0].max(p[0]), hi[1].max(p[1])];
    }
    let mid = [(lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0];
    for p in loops.iter_mut().flatten() {
        *p = [p[0] - mid[0], p[1] - mid[1]];
    }
    Ok(loops)
}

/// The bytes and face index of `font`.
fn font_bytes(font: &ShapeFont) -> Result<(Vec<u8>, u32), String> {
    let builtin = |name: &str| {
        let defs = egui::FontDefinitions::default();
        defs.font_data
            .get(name)
            .map(|d| ((*d.font).as_ref().to_vec(), d.index))
            .ok_or_else(|| crate::i18n::trf("the built-in font {} is missing", &[&name]))
    };
    match font {
        ShapeFont::Sans => builtin("Ubuntu-Light"),
        ShapeFont::Mono => builtin("Hack"),
        ShapeFont::File(p) => std::fs::read(p)
            .map(|b| (b, 0))
            .map_err(|e| format!("{}: {e}", p.display())),
    }
}

/// The solid `r` makes and its name.
pub fn build(r: &ShapeRecipe) -> Result<(Mesh, String), String> {
    let [w, d, h] = r.size_mm.map(|v| v.max(0.1));
    let round = 96;
    let mesh = match r.kind {
        ShapeKind::Cube => rs_mesh::cuboid(
            rs_mesh::Vec3::new(-w / 2.0, -d / 2.0, 0.0),
            rs_mesh::Vec3::new(w / 2.0, d / 2.0, h),
        ),
        ShapeKind::Sphere => shapes::sphere(w / 2.0, round),
        ShapeKind::Cylinder => shapes::frustum(w / 2.0, w / 2.0, h, round, 0.0),
        ShapeKind::Cone => shapes::frustum(w / 2.0, 0.0, h, round, 0.0),
        ShapeKind::Pyramid => shapes::pyramid(w, h),
        ShapeKind::Ring => {
            let tube = r.tube_mm.clamp(0.1, w / 2.0);
            shapes::torus(w / 2.0 - tube / 2.0, tube / 2.0, round)
        }
        ShapeKind::Text => return text_mesh(r),
        ShapeKind::Picture => return picture_mesh(&r.picture),
    };
    Ok((mesh, build_name(r)))
}

/// Points across a picture's longer side at most: finer than most resin
/// printers' pixels at the usual sizes, and a mesh that stays quick.
const PICTURE_SAMPLES: usize = 400;

/// The picture's brightness (0 black … 1 white, see-through counted as
/// white), shrunk to at most [`PICTURE_SAMPLES`] across by averaging:
/// row after row, the top row first, and the number across.
pub fn picture_brightness(bytes: &[u8]) -> Result<(Vec<f64>, usize), String> {
    let img = image::load_from_memory_with_format(bytes, image::ImageFormat::Png)
        .map_err(|e| crate::i18n::trf("not a PNG picture ({})", &[&e]))?
        .to_luma_alpha8();
    let (w, h) = (img.width() as usize, img.height() as usize);
    if w < 2 || h < 2 {
        return Err(tr("the picture is too small").to_string());
    }
    let shrink = w.max(h).div_ceil(PICTURE_SAMPLES).max(1);
    let (nx, ny) = (w.div_ceil(shrink).max(2), h.div_ceil(shrink).max(2));
    let mut out = vec![0.0; nx * ny];
    for (j, row) in out.chunks_mut(nx).enumerate() {
        for (i, v) in row.iter_mut().enumerate() {
            let (x0, y0) = ((i * shrink).min(w - 1), (j * shrink).min(h - 1));
            let (x1, y1) = ((x0 + shrink).min(w), (y0 + shrink).min(h));
            let mut sum = 0.0;
            for y in y0..y1 {
                for x in x0..x1 {
                    let [l, a] = img.get_pixel(x as u32, y as u32).0;
                    let a = f64::from(a) / 255.0;
                    sum += f64::from(l) / 255.0 * a + (1.0 - a);
                }
            }
            *v = sum / ((x1 - x0) * (y1 - y0)) as f64;
        }
    }
    Ok((out, nx))
}

fn picture_mesh(p: &rs_scene::PictureRecipe) -> Result<(Mesh, String), String> {
    let Some(file) = &p.file else {
        return Err(tr("choose a PNG picture first").to_string());
    };
    let bytes = std::fs::read(file).map_err(|e| format!("{}: {e}", file.display()))?;
    let (light, nx) = picture_brightness(&bytes)?;
    let ny = light.len() / nx;
    let (base, relief) = (p.base_mm.max(0.1), p.relief_mm.max(0.0));
    // The picture's top row is at the back (largest y).
    let mut heights = Vec::with_capacity(light.len());
    for row in light.chunks(nx).rev() {
        heights.extend(
            row.iter()
                .map(|&v| base + relief * if p.darker_thicker { 1.0 - v } else { v }),
        );
    }
    let step = p.width_mm.max(1.0) / (nx - 1) as f64;
    let mut mesh = shapes::height_field(&heights, nx, step);
    mesh.transform(&Mat4::translation(Vec3::new(
        -((nx - 1) as f64) * step / 2.0,
        -((ny - 1) as f64) * step / 2.0,
        0.0,
    )));
    let name = file.file_stem().map_or_else(
        || "Picture".to_string(),
        |n| n.to_string_lossy().into_owned(),
    );
    Ok((mesh, name))
}

fn text_mesh(r: &ShapeRecipe) -> Result<(Mesh, String), String> {
    let (bytes, index) = font_bytes(&r.font)?;
    let outlines = text_outlines(&bytes, index, &r.text, r.letter_mm.max(0.5))?;
    let base = r.base_mm.max(0.0);
    let mut mesh = shapes::extrude(&outlines, r.depth_mm.max(0.1));
    if base > 0.0 {
        mesh.transform(&rs_mesh::Mat4::translation(rs_mesh::Vec3::new(
            0.0, 0.0, base,
        )));
        let b = mesh.bounds();
        let margin = r.letter_mm * 0.3;
        let (x0, y0, x1, y1) = (
            b.min.x - margin,
            b.min.y - margin,
            b.max.x + margin,
            b.max.y + margin,
        );
        mesh.append(&shapes::extrude(
            &[vec![[x0, y0], [x1, y0], [x1, y1], [x0, y1]]],
            base,
        ));
    }
    Ok((mesh, build_name(r)))
}

/// Start stamping the window's shape or text onto models: the next click
/// on a model puts it there.
pub fn start_stamp(app: &mut App, how: Stamp) {
    app.add_shape.stamp = how;
    app.add_shape.error = None;
    app.tool = crate::app::Tool::Stamp;
}

/// The hint shown while stamping.
pub fn stamp_hint(app: &App) -> &'static str {
    match app.add_shape.stamp {
        Stamp::Raise => "Click on a model where the text or shape should stand out (Esc to finish)",
        Stamp::Cut => "Click on a model where the text or shape should be cut in (Esc to finish)",
    }
}

/// The frame a stamp at `point` (world) on a surface facing `normal` is
/// built in: its X along the surface reading left to right, its Y up the
/// surface (towards the top of the plate, or the back on a flat face), its
/// Z out of the surface.
fn stamp_frame(point: Vec3, normal: Vec3) -> Mat4 {
    let n = normal.normalized();
    let mut up = Vec3::Z - n * n.z;
    if up.length() < 0.3 {
        up = Vec3::Y - n * n.y;
    }
    let up = up.normalized();
    let right = up.cross(n);
    Mat4([
        [right.x, up.x, n.x, point.x],
        [right.y, up.y, n.y, point.y],
        [right.z, up.z, n.z, point.z],
        [0.0, 0.0, 0.0, 1.0],
    ])
}

/// Stamp the window's shape or text onto model `model` at `point` (world),
/// where its surface faces `normal`, as one undo step. Raised, it becomes
/// part of the model; cut in, a hole that moves with it.
pub fn stamp(app: &mut App, model: u64, point: Vec3, normal: Vec3) {
    if app
        .scene
        .object(model)
        .is_none_or(|o| o.kind != ObjectKind::Model)
        || normal.length() < 1e-9
    {
        return;
    }
    let how = app.add_shape.stamp;
    let mut r = app.add_shape.recipe.clone();
    // Letters reach through the surface by the overlap; a base plate has no
    // place on a model.
    if r.kind == ShapeKind::Text {
        r.base_mm = 0.0;
        r.depth_mm = r.depth_mm.max(0.1) + STAMP_OVERLAP_MM;
    }
    let (mut mesh, name) = match build(&r) {
        Ok(made) => made,
        Err(e) => {
            app.message = Some((e.clone(), true));
            app.add_shape.error = Some(e);
            return;
        }
    };
    // Centred on the point, bottom at 0 then moved so the overlap is on
    // the far side of the surface.
    let b = mesh.bounds();
    let c = b.center();
    let height = b.max.z - b.min.z;
    let z0 = match how {
        Stamp::Raise => -STAMP_OVERLAP_MM.min(height / 2.0),
        Stamp::Cut => STAMP_OVERLAP_MM.min(height / 2.0) - height,
    };
    mesh.transform(&Mat4::translation(Vec3::new(-c.x, -c.y, z0 - b.min.z)));
    mesh.transform(&stamp_frame(point, normal));
    app.checkpoint();
    match how {
        Stamp::Raise => {
            let Some(o) = app.scene.object(model) else {
                return;
            };
            let Some(inv) = o.transform.inverse_affine() else {
                return;
            };
            let mut joined = (*o.mesh).clone();
            joined.append(&mesh.transformed(&inv));
            if let Some(o) = app.scene.object_mut(model) {
                o.mesh = std::sync::Arc::new(joined);
                // It is no longer the shape it was made as.
                o.shape = None;
            }
            crate::supports::reshaped(app, model);
            // Raised under the model, it lifts it so nothing goes below
            // the plate.
            app.apply_placement(model);
        }
        Stamp::Cut => {
            let keep = app.selected;
            crate::model_ops::attach_hole(app, model, &name, &mesh);
            app.selected = keep;
        }
    }
    app.changed();
    let on = app
        .scene
        .object(model)
        .map(|o| o.name.clone())
        .unwrap_or_default();
    app.message = Some((
        match how {
            Stamp::Raise => crate::i18n::trf("Raised {} on {}", &[&name, &on]),
            Stamp::Cut => crate::i18n::trf("Cut {} into {}", &[&name, &on]),
        },
        false,
    ));
}

/// Open the window on model `id`'s settings, to change it. Says whether
/// the model was made with Add shape or text.
pub fn start_edit(app: &mut App, id: u64) -> bool {
    let Some(r) = app.scene.object(id).and_then(|o| o.shape.clone()) else {
        return false;
    };
    let s = &mut app.add_shape;
    s.recipe = r;
    s.editing = Some(id);
    s.error = None;
    s.open = true;
    true
}

/// Open the window on the picture `file`, to make it solid.
pub fn start_picture(app: &mut App, file: std::path::PathBuf) {
    let r = &mut app.add_shape.recipe;
    r.kind = ShapeKind::Picture;
    r.picture.file = Some(file);
    start_add(app);
}

/// Open the window to add a new shape or text.
pub fn start_add(app: &mut App) {
    let s = &mut app.add_shape;
    s.editing = None;
    s.error = None;
    s.open = true;
}

fn add(app: &mut App) {
    let recipe = app.add_shape.recipe.clone();
    match build(&recipe) {
        Ok((mesh, name)) => {
            app.checkpoint();
            let id = app.add_mesh(&name, mesh, None);
            if let Some(o) = app.scene.object_mut(id) {
                o.shape = Some(recipe);
            }
            app.add_shape.error = None;
            app.message = Some((crate::i18n::trf("Added {}", &[&name]), false));
        }
        Err(e) => app.add_shape.error = Some(e),
    }
}

/// Make model `id` again from the window's settings, where it stands. A
/// name it was given by its old settings follows the new ones; one the
/// user chose stays. Its hollow is gone with its old surface.
fn update(app: &mut App, id: u64) {
    let recipe = app.add_shape.recipe.clone();
    let (mesh, name) = match build(&recipe) {
        Ok(made) => made,
        Err(e) => {
            app.add_shape.error = Some(e);
            return;
        }
    };
    let Some(old) = app.scene.object(id) else {
        app.add_shape.error = Some(tr("The model is gone").to_string());
        return;
    };
    // "Cube", or "Cube 2" beside another cube.
    let old_auto = old.shape.as_ref().map(build_name);
    let auto_named = old_auto.as_deref().is_some_and(|auto| {
        old.name == auto
            || old
                .name
                .strip_prefix(auto)
                .and_then(|n| n.strip_prefix(' '))
                .is_some_and(|n| n.parse::<u32>().is_ok())
    });
    let new_name =
        (auto_named && old_auto.as_deref() != Some(name.as_str())).then(|| app.unique_name(&name));
    app.checkpoint();
    let c = mesh.bounds().center();
    if let Some(o) = app.scene.object_mut(id) {
        o.mesh = std::sync::Arc::new(mesh);
        o.hollow_inner = None;
        o.hollow_recipe = None;
        o.shape = Some(recipe);
        if let Some(n) = new_name {
            o.name = n;
        }
    }
    crate::supports::reshaped(app, id);
    if let Some(pl) = app.placements.get_mut(&id) {
        pl.center = [c.x, c.y, c.z];
    }
    app.apply_placement(id);
    app.changed();
    app.add_shape.error = None;
    let shown = app
        .scene
        .object(id)
        .map(|o| o.name.clone())
        .unwrap_or_default();
    let key = crate::supports::obj_key(id);
    let supported = app
        .scene
        .supports
        .iter()
        .any(|s| s.object_id_tip.as_deref() == Some(key.as_str()));
    app.message = Some((
        if supported {
            crate::i18n::trf("Updated {}; check that its supports still fit", &[&shown])
        } else {
            crate::i18n::trf("Updated {}", &[&shown])
        },
        false,
    ));
}

/// The name `r` gives its model: the kind, or the text's first line.
fn build_name(r: &ShapeRecipe) -> String {
    let line: String = match r.kind {
        ShapeKind::Text => r
            .text
            .lines()
            .next()
            .unwrap_or("")
            .chars()
            .take(24)
            .collect(),
        ShapeKind::Picture => {
            return r
                .picture
                .file
                .as_ref()
                .and_then(|f| f.file_stem())
                .map_or_else(|| "Picture".into(), |n| n.to_string_lossy().into_owned());
        }
        k => return kind_name(k).into(),
    };
    if line.trim().is_empty() {
        "Text".into()
    } else {
        line
    }
}

/// A size row, its label and field opening the card `card`.
fn mm(ui: &mut egui::Ui, label: &str, card: crate::explain::Words, v: &mut f64, lim: Limit) {
    let topic = crate::explain::Topic::Words(card);
    let name = crate::explain::on_hover(ui.label(Text::muted(tr(label))), topic);
    let r = ui.add(Field::new(v, lim).speed(0.1).decimals(2).suffix(" mm"));
    crate::explain::on_hover(r, topic).labelled_by(name.id);
    ui.end_row();
}

/// The Add shape or text window; opened on a model made here, it
/// changes that model.
pub fn window(app: &mut App, ctx: &egui::Context) {
    use crate::explain::{Topic, Words as W, on_hover};
    if !app.add_shape.open {
        return;
    }
    // A model being edited that is gone (deleted, undone) leaves the
    // window adding instead.
    if let Some(id) = app.add_shape.editing
        && app.scene.object(id).is_none()
    {
        app.add_shape.editing = None;
    }
    let editing = app.add_shape.editing;
    let editing_name = editing
        .and_then(|id| app.scene.object(id))
        .map(|o| o.name.clone());
    let mut open = true;
    let (mut add_now, mut update_now) = (false, false);
    let title = if editing.is_some() {
        tr("Edit shape or text")
    } else {
        tr("Add shape or text")
    };
    egui::Window::new(title)
        .default_pos(crate::layout::WINDOW_POS)
        .id(egui::Id::unique("add shape window"))
        .open(&mut open)
        .resizable(false)
        .collapsible(false)
        .show(ctx, |ui| {
            if let Some(name) = &editing_name {
                ui.label(Text::muted(crate::i18n::trf("Changing {}", &[name])));
            }
            let s = &mut app.add_shape;
            let r = &mut s.recipe;
            ui.horizontal_wrapped(|ui| {
                for k in KINDS {
                    let t = segmented::toggle(ui, r.kind == k, kind_name(k));
                    if on_hover(t, Topic::Words(W::ShapeKind)).clicked() {
                        r.kind = k;
                        s.error = None;
                    }
                }
            });
            theme::form(egui::Grid::new("add shape sizes")).show(ui, |ui| match r.kind {
                ShapeKind::Cube => {
                    mm(
                        ui,
                        "Width",
                        W::ShapeWidth,
                        &mut r.size_mm[0],
                        limits::SHAPE_MM,
                    );
                    mm(
                        ui,
                        "Depth",
                        W::ShapeDepth,
                        &mut r.size_mm[1],
                        limits::SHAPE_MM,
                    );
                    mm(
                        ui,
                        "Height",
                        W::ShapeHeight,
                        &mut r.size_mm[2],
                        limits::SHAPE_MM,
                    );
                }
                ShapeKind::Sphere => mm(
                    ui,
                    "Diameter",
                    W::ShapeDiameter,
                    &mut r.size_mm[0],
                    limits::SHAPE_MM,
                ),
                ShapeKind::Cylinder | ShapeKind::Cone => {
                    mm(
                        ui,
                        "Diameter",
                        W::ShapeDiameter,
                        &mut r.size_mm[0],
                        limits::SHAPE_MM,
                    );
                    mm(
                        ui,
                        "Height",
                        W::ShapeHeight,
                        &mut r.size_mm[2],
                        limits::SHAPE_MM,
                    );
                }
                ShapeKind::Pyramid => {
                    mm(
                        ui,
                        "Base side",
                        W::BaseSide,
                        &mut r.size_mm[0],
                        limits::SHAPE_MM,
                    );
                    mm(
                        ui,
                        "Height",
                        W::ShapeHeight,
                        &mut r.size_mm[2],
                        limits::SHAPE_MM,
                    );
                }
                ShapeKind::Ring => {
                    mm(
                        ui,
                        "Outer diameter",
                        W::OuterDiameter,
                        &mut r.size_mm[0],
                        limits::RING_MM,
                    );
                    // At most the ring's radius, following a smaller ring.
                    let lim = limits::ring_thickness_mm(r.size_mm[0]);
                    r.tube_mm = r.tube_mm.min(lim.max);
                    mm(ui, "Thickness", W::RingThickness, &mut r.tube_mm, lim);
                }
                ShapeKind::Text => {
                    let name = ui.label(Text::muted(tr("Text")));
                    TextField::lines(&mut r.text, 2)
                        .width(220.0)
                        .show(ui)
                        .labelled_by(name.id);
                    ui.end_row();
                    mm(
                        ui,
                        "Letter height",
                        W::LetterHeight,
                        &mut r.letter_mm,
                        limits::LETTER_MM,
                    );
                    mm(
                        ui,
                        "Raised by",
                        W::RaisedBy,
                        &mut r.depth_mm,
                        limits::RAISED_MM,
                    );
                    mm(
                        ui,
                        "Base plate",
                        W::BasePlate,
                        &mut r.base_mm,
                        limits::BASE_PLATE_MM,
                    );
                    ui.label(Text::muted(tr("Font")));
                    ui.horizontal(|ui| {
                        let font = Topic::Words(W::Font);
                        let t = segmented::toggle(ui, r.font == ShapeFont::Sans, "Sans");
                        if on_hover(t, font).clicked() {
                            r.font = ShapeFont::Sans;
                        }
                        let t = segmented::toggle(ui, r.font == ShapeFont::Mono, "Mono");
                        if on_hover(t, font).clicked() {
                            r.font = ShapeFont::Mono;
                        }
                        let file = match &r.font {
                            ShapeFont::File(p) => p
                                .file_name()
                                .map_or("Font file".into(), |n| n.to_string_lossy().into_owned()),
                            _ => crate::i18n::tr("Font file…").to_string(),
                        };
                        let chosen = matches!(r.font, ShapeFont::File(_));
                        if on_hover(segmented::toggle(ui, chosen, &file), font).clicked() {
                            crate::file_window::ask(
                                &mut app.file_window,
                                rfd::AsyncFileDialog::new()
                                    .add_filter("Fonts", &["ttf", "otf", "ttc"])
                                    .set_directory(system_fonts()),
                                crate::file_window::Pick::File,
                                |app, _, mut p| {
                                    app.add_shape.recipe.font = ShapeFont::File(p.remove(0))
                                },
                            );
                        }
                    });
                    ui.end_row();
                }
                ShapeKind::Picture => {
                    let p = &mut r.picture;
                    ui.label(Text::muted(tr("Picture file")));
                    let file = p.file.as_ref().and_then(|f| f.file_name()).map_or_else(
                        || tr("Choose a PNG picture…").to_string(),
                        |n| n.to_string_lossy().into_owned(),
                    );
                    let t = segmented::toggle(ui, p.file.is_some(), &file);
                    if on_hover(t, Topic::Words(W::PictureFile)).clicked() {
                        crate::file_window::ask(
                            &mut app.file_window,
                            rfd::AsyncFileDialog::new().add_filter("PNG", &["png"]),
                            crate::file_window::Pick::File,
                            |app, _, mut f| {
                                app.add_shape.recipe.picture.file = Some(f.remove(0));
                                app.add_shape.error = None;
                            },
                        );
                    }
                    ui.end_row();
                    mm(
                        ui,
                        "Width",
                        W::PictureWidth,
                        &mut p.width_mm,
                        limits::PICTURE_WIDTH_MM,
                    );
                    mm(
                        ui,
                        "Thinnest",
                        W::Thinnest,
                        &mut p.base_mm,
                        limits::PICTURE_THINNEST_MM,
                    );
                    mm(
                        ui,
                        "Relief",
                        W::Relief,
                        &mut p.relief_mm,
                        limits::PICTURE_RELIEF_MM,
                    );
                    ui.label(Text::muted(tr("Thicker where")));
                    ui.horizontal(|ui| {
                        let thicker = Topic::Words(W::ThickerWhere);
                        let t = segmented::toggle(ui, p.darker_thicker, "Darker (lithophane)");
                        if on_hover(t, thicker).clicked() {
                            p.darker_thicker = true;
                        }
                        let t = segmented::toggle(ui, !p.darker_thicker, "Lighter (relief)");
                        if on_hover(t, thicker).clicked() {
                            p.darker_thicker = false;
                        }
                    });
                    ui.end_row();
                }
            });
            if let Some(e) = &s.error {
                ui.label(Text::warn(e));
            }
            // The other ways to use it first: the window's main button
            // ends it.
            if editing.is_some() {
                add_now = Button::new("Add as a new model")
                    .icon(Icon::Add)
                    .show(ui)
                    .on_hover_text(tr("Keep the model as it is and add another"))
                    .clicked();
            } else {
                theme::field_row(ui, "Or put it on a model:", |ui, _| {
                    let tool = app.tool == crate::app::Tool::Stamp;
                    // Right to left: Cut in first, so they read Raised, Cut in.
                    for (how, label) in [(Stamp::Cut, "Cut in"), (Stamp::Raise, "Raised")] {
                        let on = tool && app.add_shape.stamp == how;
                        let t = segmented::toggle(ui, on, label);
                        let t =
                            crate::ui_kit::audit::not_a_setting(t, "a tool: then click a model");
                        if t.on_hover_text(match how {
                            Stamp::Raise => {
                                tr("Then click a model: it stands out of the surface there")
                            }
                            Stamp::Cut => {
                                tr("Then click a model: it is cut into the surface there")
                            }
                        })
                        .clicked()
                        {
                            if on {
                                app.tool = crate::app::Tool::Select;
                            } else {
                                start_stamp(app, how);
                            }
                        }
                    }
                });
            }
            ui.add_space(space::SECTION_GAP / 2.0);
            if editing.is_some() {
                update_now = Button::new("Update the model")
                    .icon(Icon::Refresh)
                    .primary()
                    .wide()
                    .show(ui)
                    .clicked();
            } else {
                add_now = Button::new("Add to the plate")
                    .icon(Icon::Add)
                    .primary()
                    .wide()
                    .show(ui)
                    .clicked();
            }
        });
    if !open {
        app.add_shape.open = false;
        app.add_shape.editing = None;
    }
    if let (true, Some(id)) = (update_now, editing) {
        update(app, id);
    } else if add_now {
        add(app);
    }
}

/// The system's fonts folder, where the font picker starts.
fn system_fonts() -> std::path::PathBuf {
    if cfg!(windows) {
        rs_core::profiles::env_dir("SystemRoot")
            .unwrap_or_else(|| r"C:\Windows".into())
            .join("Fonts")
    } else {
        "/System/Library/Fonts".into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_is_raised_letters_with_their_holes() {
        let mut ui = ShapeRecipe {
            kind: ShapeKind::Text,
            text: "AB8\no".into(),
            letter_mm: 10.0,
            depth_mm: 2.0,
            ..Default::default()
        };
        let (m, name) = build(&ui).unwrap();
        assert_eq!(name, "AB8");
        let r = rs_mesh::analyze(&m);
        assert_eq!(
            (r.open_edges, r.non_manifold_edges, r.inconsistent_edges),
            (0, 0, 0),
            "{r:?}"
        );
        let b = m.bounds();
        assert!((b.max.z - 2.0).abs() < 1e-6 && b.min.z.abs() < 1e-6);
        // Two lines, capitals 10 mm tall: a bit over 20 mm in all.
        assert!(
            b.max.y - b.min.y > 20.0 && b.max.y - b.min.y < 30.0,
            "{b:?}"
        );
        assert!(b.max.x - b.min.x > 15.0, "{b:?}");
        // Letters with holes have less material than their outline:
        // the "o" is a ring.
        let o = text_outlines(&font_bytes(&ShapeFont::Sans).unwrap().0, 0, "o", 10.0).unwrap();
        assert_eq!(o.len(), 2);
        let ring = shapes::extrude(&o, 1.0).signed_volume();
        let outer = o
            .iter()
            .map(|l| shapes::extrude(std::slice::from_ref(l), 1.0).signed_volume())
            .fold(0.0, f64::max);
        assert!(ring > 0.0 && ring < outer * 0.8, "{ring} {outer}");
        // On a base plate, in the mono font.
        ui.base_mm = 1.5;
        ui.font = ShapeFont::Mono;
        let (m, _) = build(&ui).unwrap();
        assert!((m.bounds().max.z - 3.5).abs() < 1e-6);
        ui.text = "  ".into();
        assert!(build(&ui).is_err());
    }

    #[test]
    fn shapes_have_their_sizes() {
        let mut ui = ShapeRecipe::default();
        // A picture needs its file (tested with one in the UI tests).
        for k in KINDS.into_iter().filter(|k| *k != ShapeKind::Picture) {
            ui.kind = k;
            let (m, name) = build(&ui).unwrap();
            assert_eq!(name, kind_name(k));
            let b = m.bounds();
            assert!(b.min.z.abs() < 1e-5, "{k:?} {b:?}");
            if k != ShapeKind::Text {
                assert!((b.max.x - b.min.x - 20.0).abs() < 0.1, "{k:?} {b:?}");
            }
        }
    }

    /// Stamped text reads left to right, upright, seen from outside: on a
    /// front wall along +X with its top up, on a top face along +X with
    /// its top to the back, on a right wall along +Y.
    #[test]
    fn stamps_read_the_right_way_round() {
        let axes = |n: Vec3| {
            let m = stamp_frame(Vec3::ZERO, n);
            (
                m.transform_vector(Vec3::X),
                m.transform_vector(Vec3::Y),
                m.transform_vector(Vec3::Z),
            )
        };
        let near = |a: Vec3, b: Vec3| (a - b).length() < 1e-9;
        let (x, y, z) = axes(-Vec3::Y);
        assert!(near(x, Vec3::X) && near(y, Vec3::Z) && near(z, -Vec3::Y));
        let (x, y, _) = axes(Vec3::Z);
        assert!(near(x, Vec3::X) && near(y, Vec3::Y));
        let (x, y, _) = axes(Vec3::X);
        assert!(near(x, Vec3::Y) && near(y, Vec3::Z));
    }
}
