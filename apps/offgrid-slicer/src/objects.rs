//! The Objects list: every object on the plate, in a box near the top of
//! the Prepare panel, so it never covers the plate. It shows nothing on an
//! empty plate and scrolls inside itself past [`ROWS_SHOWN`] rows, so the
//! selected model's settings stay in reach.
//!
//! A row is a small picture of the object and its name: click to select
//! (Shift or Cmd adds), double-click or right-click to rename; its eye at
//! the right hides or shows it. Each picture is drawn once per change of
//! the object's shape, away from the window's thread.

use std::collections::HashMap;
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex, Weak};

use eframe::egui::{self, Rect, Sense, pos2, vec2};
use rs_mesh::Mesh;
use rs_scene::ObjectKind;

use crate::app::App;
use crate::i18n::{tr, trf};
use crate::icons::{self, Icon};
use crate::theme;
use crate::ui_kit::tokens::color;
use crate::ui_kit::tokens::radius;
use crate::ui_kit::tokens::size;
use crate::ui_kit::{Button, Text};

/// The section's title, also its fold's name.
const TITLE: &str = "Objects";

/// Rows shown before the list scrolls; the half row peeking below says
/// there is more.
const ROWS_SHOWN: f32 = 8.5;

/// Space between rows, points.
const ROW_GAP: f32 = 2.0;

/// A row's height: its picture and a little air.
const ROW: f32 = 36.0;

/// A picture's side, pixels (drawn at 28 points, sharp on Retina).
const THUMB_PX: usize = 56;

/// One object's picture: the shape it shows, and the picture once drawn.
struct Thumb {
    mesh: Weak<Mesh>,
    texture: Option<egui::TextureHandle>,
    drawing: Option<Receiver<Vec<u8>>>,
    /// The frame the drawing began in.
    since: u64,
}

/// The pictures by object; kept in the window's memory.
#[derive(Default)]
struct Thumbs(HashMap<u64, Thumb>);

/// The picture of object `id` whose shape is `mesh`: drawn the first time
/// it is asked for and again only when the shape changes; `None` while it
/// is being drawn. A drawing is taken from the next frame on, never in the
/// frame that began it, so a new shape's old picture is gone for at least
/// one frame however fast the drawing thread runs (the thread's repaint
/// brings that next frame).
fn thumb(ctx: &egui::Context, id: u64, mesh: &Arc<Mesh>) -> Option<egui::TextureHandle> {
    let all = ctx.data_mut(|d| {
        d.get_temp_mut_or_default::<Arc<Mutex<Thumbs>>>(egui::Id::unique("object thumbnails"))
            .clone()
    });
    let mut all = all.lock().ok()?;
    let fresh = all
        .0
        .get(&id)
        .is_some_and(|t| Weak::ptr_eq(&t.mesh, &Arc::downgrade(mesh)));
    if !fresh {
        let (tx, rx) = channel();
        let m = Arc::clone(mesh);
        let repaint = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(crate::library::thumbnail(&m, THUMB_PX));
            repaint.request_repaint();
        });
        all.0.insert(
            id,
            Thumb {
                mesh: Arc::downgrade(mesh),
                texture: None,
                drawing: Some(rx),
                since: ctx.cumulative_frame_nr(),
            },
        );
    }
    let t = all.0.get_mut(&id)?;
    let later = ctx.cumulative_frame_nr() > t.since;
    if let Some(rgba) = t
        .drawing
        .as_ref()
        .filter(|_| later)
        .and_then(|rx| rx.try_recv().ok())
    {
        let image = egui::ColorImage::from_rgba_unmultiplied([THUMB_PX, THUMB_PX], &rgba);
        t.texture =
            Some(ctx.load_texture(format!("object {id}"), image, egui::TextureOptions::LINEAR));
        t.drawing = None;
    }
    t.texture.clone()
}

/// Forget the pictures of objects that are gone.
fn keep_thumbs(ctx: &egui::Context, ids: &[u64]) {
    let all = ctx.data(|d| d.get_temp::<Arc<Mutex<Thumbs>>>(egui::Id::unique("object thumbnails")));
    if let Some(all) = all
        && let Ok(mut all) = all.lock()
    {
        all.0.retain(|id, _| ids.contains(id));
    }
}

/// Whether object `id`'s picture is drawn (for tests).
#[cfg(test)]
pub fn has_thumb(ctx: &egui::Context, id: u64) -> bool {
    ctx.data(|d| d.get_temp::<Arc<Mutex<Thumbs>>>(egui::Id::unique("object thumbnails")))
        .and_then(|all| {
            all.lock()
                .ok()
                .map(|a| a.0.get(&id).is_some_and(|t| t.texture.is_some()))
        })
        .unwrap_or(false)
}

/// One row: the object, its name, whether it shows, what it is, and
/// whether it was made here (a shape or text that can be edited).
struct Row {
    id: u64,
    mesh: Arc<Mesh>,
    name: String,
    visible: bool,
    kind: ObjectKind,
    made_here: bool,
}

/// What a row asked for.
enum Ask {
    Select(u64),
    Toggle(u64),
    Rename(u64),
    EditShape(u64),
}

/// The plate's objects in the list's order; parts attached to a model
/// (its drain holes) move with it and are not listed.
fn rows(app: &App) -> Vec<Row> {
    app.scene
        .objects
        .iter()
        .filter(|o| !app.scene.attached.contains_key(&o.id))
        .map(|o| Row {
            id: o.id,
            mesh: Arc::clone(&o.mesh),
            name: o.name.clone(),
            visible: o.visible,
            kind: o.kind,
            made_here: o.shape.is_some(),
        })
        .collect()
}

/// The Objects box, near the top of the Prepare panel; nothing on an
/// empty plate.
pub fn section(app: &mut App, ui: &mut egui::Ui) {
    let rows = rows(app);
    keep_thumbs(ui.ctx(), &rows.iter().map(|r| r.id).collect::<Vec<_>>());
    if rows.is_empty() {
        return;
    }
    theme::section(ui, TITLE, |ui| list(app, ui, rows));
}

/// The rows, scrolling past [`ROWS_SHOWN`], then the list's own buttons.
fn list(app: &mut App, ui: &mut egui::Ui, rows: Vec<Row>) {
    let additive = ui.input(|i| i.modifiers.shift || i.modifiers.command);
    let pitch = ROW + ROW_GAP;
    let mut area = egui::ScrollArea::vertical()
        .id_salt("objects list")
        .max_height(pitch * ROWS_SHOWN)
        .auto_shrink([false, true]);
    // The selection changed (a click on the plate): scroll the list, and
    // only the list, to its row if that is out of sight.
    let seen = egui::Id::unique("objects list seen");
    let (was, top, height) = ui
        .data(|d| d.get_temp::<(Option<u64>, f32, f32)>(seen))
        .unwrap_or((None, 0.0, 0.0));
    if was != app.selected
        && let Some(k) = rows.iter().position(|r| Some(r.id) == app.selected)
    {
        let at = k as f32 * pitch;
        if at < top || at + ROW > top + height {
            area = area.vertical_scroll_offset((at - (height - pitch) / 2.0).max(0.0));
        }
    }
    let many = rows.len() > 1;
    let mut asks = Vec::new();
    let mut keyed = false;
    // Its bar in the box's margin, so the rows (and their eyes) keep
    // their place as the list grows long enough to scroll.
    let key = egui::Id::unique("objects list bar");
    let shown = crate::layout::scroll_in_margin(ui, key, area, |ui| {
        ui.spacing_mut().item_spacing.y = ROW_GAP;
        for row in &rows {
            let (ask, gained) = object_row(app, ui, row);
            keyed |= gained;
            if let Some(ask) = ask {
                asks.push(ask);
            }
        }
    });
    // The list's own scrolling takes a row the keyboard reached into
    // view; the panel's scrolling then takes the list.
    // At once, as the keyboard's focus moves elsewhere.
    if keyed {
        ui.scroll_to_rect_animation(shown.inner_rect, None, egui::style::ScrollAnimation::none());
    }
    let view = (
        app.selected,
        shown.state.clamped_offset().y,
        shown.inner_rect.height(),
    );
    ui.data_mut(|d| d.insert_temp(seen, view));
    // Sorting and showing only the selection mean something with two or
    // more objects.
    let (mut sort, mut solo) = (false, false);
    if many {
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            sort = Button::new("Sort A–Z")
                .show(ui)
                .on_hover_text(tr("Order the list by name"))
                .clicked();
            solo = Button::new("Show only selected")
                .show(ui)
                .on_hover_text(tr("Hide every other model; press again to show them all"))
                .clicked();
        });
    }
    for ask in asks {
        match ask {
            Ask::Select(id) => app.click_select(id, additive),
            Ask::Toggle(id) => {
                let visible = app.scene.object(id).is_some_and(|o| o.visible);
                app.set_visible(id, !visible);
                app.changed();
            }
            Ask::Rename(id) => crate::rename::start(app, crate::rename::Target::Model(id)),
            Ask::EditShape(id) => {
                crate::add_shape::start_edit(app, id);
            }
        }
    }
    if sort {
        app.sort_objects_by_name();
    }
    if solo {
        app.show_only_selected();
    }
}

/// One object's row: its name filling the width (a field while it is
/// renamed) and its eye at the right end.
fn object_row(app: &mut App, ui: &mut egui::Ui, row: &Row) -> (Option<Ask>, bool) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::hover());
    let eye_rect = Rect::from_center_size(
        pos2(rect.right() - size::ROW_H / 2.0, rect.center().y),
        egui::Vec2::splat(size::ROW_H),
    );
    let pic = Rect::from_center_size(
        pos2(rect.left() + 3.0 + 14.0, rect.center().y),
        egui::Vec2::splat(28.0),
    );
    let name_rect = rect.with_max_x(eye_rect.left());
    let target = crate::rename::Target::Model(row.id);
    let renaming = app.renaming.as_ref().is_some_and(|r| r.target == target);
    let mut ask = None;
    let mut gained = false;
    let chosen = app.is_selected(row.id);
    let (ink, quiet) = if chosen {
        (color::on_selected(), color::muted())
    } else if row.visible {
        (color::text(), color::muted())
    } else {
        (color::muted(), color::muted())
    };
    let kind = match row.kind {
        ObjectKind::Model => "",
        ObjectKind::Hole => tr("(hole)"),
        ObjectKind::Support => tr("(support)"),
        ObjectKind::Raft => tr("(raft)"),
    };
    let label = if kind.is_empty() {
        row.name.clone()
    } else {
        format!("{} {kind}", row.name)
    };
    // The row's fill goes under the name and the eye alike.
    let fill = ui.painter().add(egui::Shape::Noop);
    let mut hot = false;
    if renaming {
        gained |= crate::rename::starting(app, &target);
        ui.scope_builder(
            egui::UiBuilder::new().max_rect(
                name_rect
                    .with_min_x(pic.right() + 4.0)
                    .shrink2(vec2(2.0, 0.0)),
            ),
            |ui| {
                ui.centered_and_justified(|ui| {
                    crate::rename::field(ui, app, &target, name_rect.right() - pic.right() - 8.0);
                });
            },
        );
    } else {
        let r = ui.interact(
            name_rect,
            egui::Id::unique(("objects_list_row", row.id)),
            Sense::click(),
        );
        r.widget_info(|| {
            egui::WidgetInfo::selected(egui::Role::Button, true, chosen, label.clone())
        });
        hot = r.hovered() || r.has_focus();
        gained |= r.gained_focus();
        let mut job = egui::text::LayoutJob::default();
        let style = ui.style().clone();
        let align = egui::Align::Center;
        Text::tinted(&row.name, ink).append_to(
            &mut job,
            &style,
            egui::FontSelection::Default,
            align,
        );
        if !kind.is_empty() {
            Text::tinted(format!(" {kind}"), quiet).append_to(
                &mut job,
                &style,
                egui::FontSelection::Default,
                align,
            );
        }
        let pad = pic.right() + 8.0 - name_rect.left();
        job.wrap = egui::text::TextWrapping::truncate_at_width(name_rect.width() - pad);
        let galley = ui.painter().layout_job(job);
        ui.painter().galley(
            pos2(
                name_rect.left() + pad,
                name_rect.center().y - galley.size().y / 2.0,
            ),
            galley,
            ink,
        );
        let r = r.on_hover_text(tr("Double-click to rename"));
        if r.clicked() {
            ask = Some(Ask::Select(row.id));
        }
        if r.double_clicked() {
            ask = Some(Ask::Rename(row.id));
        }
        crate::menus::context_menu(&r, |ui| {
            if row.made_here && crate::menus::item(ui, "Edit shape or text…").clicked() {
                ask = Some(Ask::EditShape(row.id));
                ui.close();
            }
            if crate::menus::item(ui, "Rename").clicked() {
                ask = Some(Ask::Rename(row.id));
                ui.close();
            }
        });
    }
    // The eye: shows or hides this object; named for what it does.
    let eye = ui.interact(
        eye_rect,
        egui::Id::unique(("objects_list_eye", row.id)),
        Sense::click(),
    );
    let what = if row.visible {
        trf("Hide {}", &[&row.name])
    } else {
        trf("Show {}", &[&row.name])
    };
    eye.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, what.clone()));
    hot |= eye.hovered();
    let (icon, eye_ink) = if row.visible {
        (Icon::Eye, if eye.hovered() { ink } else { quiet })
    } else {
        (Icon::EyeOff, ink)
    };
    icons::paint(ui.painter(), eye_rect.shrink(6.0), icon, eye_ink);
    gained |= eye.gained_focus();
    if eye.on_hover_text(what).clicked() {
        ask = Some(Ask::Toggle(row.id));
    }
    let bg = if chosen {
        color::selected()
    } else if hot {
        color::list_hover()
    } else {
        egui::Color32::TRANSPARENT
    };
    ui.painter()
        .set(fill, egui::Shape::rect_filled(rect, radius::INNER, bg));
    // The picture, on a well of its own so it reads on the selected fill.
    ui.painter()
        .rect_filled(pic.expand(1.0), radius::BADGE, color::well());
    match thumb(ui.ctx(), row.id, &row.mesh) {
        Some(t) => {
            let tint = if row.visible {
                egui::Color32::WHITE
            } else {
                egui::Color32::WHITE.gamma_multiply(0.4)
            };
            ui.painter().image(
                t.id(),
                pic,
                Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                tint,
            );
        }
        None => ui
            .ctx()
            .request_repaint_after(std::time::Duration::from_millis(50)),
    }
    (ask, gained)
}
