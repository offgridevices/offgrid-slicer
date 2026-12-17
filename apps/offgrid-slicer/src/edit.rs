//! Editing objects: the selection (one primary object plus others), delete,
//! duplicate, copy and paste, showing and hiding, mirroring, the measure
//! tool and plate checks.

use std::sync::Arc;

use eframe::egui;
use rs_mesh::{Aabb, Mat4, Mesh, Vec3};
use rs_scene::{FoundationSettings, ObjectKind, ParametricSupport};

use crate::app::{App, Placement};
use crate::theme;
use crate::ui_kit::tokens::color;
use crate::ui_kit::tokens::radius;
use crate::viewport::Camera;

/// One copied object with what belongs to it.
#[derive(Clone)]
pub struct ClipItem {
    name: String,
    mesh: Arc<Mesh>,
    hollow_inner: Option<Arc<Mesh>>,
    hollow_recipe: Option<rs_scene::HollowRecipe>,
    hollow_blockers: Vec<rs_scene::HollowBlocker>,
    placement: Placement,
    transform: Mat4,
    /// Drain holes and other attached objects (meshes in the model's own
    /// coordinates).
    attached: Vec<(String, ObjectKind, Arc<Mesh>)>,
    supports: Vec<ParametricSupport>,
    raft: Option<FoundationSettings>,
    shape: Option<rs_scene::ShapeRecipe>,
}

impl App {
    // ----- selection ------------------------------------------------------

    /// Selected objects, the primary one first.
    pub fn selection(&self) -> Vec<u64> {
        self.selected
            .into_iter()
            .chain(self.extra_selected.iter().copied())
            .filter(|id| self.scene.object(*id).is_some())
            .collect()
    }

    /// The drain hole picked on the selected model, if it still is.
    pub fn picked_hole(&self) -> Option<u64> {
        let hole = self.hollow.picked_hole?;
        (self.extra_selected.is_empty()
            && self.selected.is_some()
            && self.scene.attached.get(&hole) == self.selected.as_ref())
        .then_some(hole)
    }

    pub fn is_selected(&self, id: u64) -> bool {
        self.selected == Some(id) || self.extra_selected.contains(&id)
    }

    /// Click on an object: select only it, or with Shift/Cmd add or remove it.
    pub fn click_select(&mut self, id: u64, additive: bool) {
        // A drain hole selects its model, and is picked on it: Delete
        // then removes the hole alone.
        self.hollow.picked_hole = (!additive
            && self.scene.attached.contains_key(&id)
            && self
                .scene
                .object(id)
                .is_some_and(|o| o.kind == ObjectKind::Hole))
        .then_some(id);
        let id = self.scene.attached.get(&id).copied().unwrap_or(id);
        if !additive {
            self.extra_selected.clear();
            self.selected = Some(id);
            return;
        }
        if self.selected == Some(id) {
            // Remove the primary; the next one takes its place.
            self.selected = self.extra_selected.pop_first();
        } else if !self.extra_selected.remove(&id) {
            if let Some(p) = self.selected {
                self.extra_selected.insert(p);
            }
            self.selected = Some(id);
        }
    }

    pub fn select_all(&mut self) {
        let models: Vec<u64> = self
            .scene
            .objects
            .iter()
            .filter(|o| o.kind == ObjectKind::Model && o.visible)
            .map(|o| o.id)
            .collect();
        self.selected = models.first().copied();
        self.extra_selected = models.into_iter().skip(1).collect();
    }

    /// Select every visible model that lies wholly inside the build volume
    /// ("select all on plate").
    pub fn select_on_plate(&mut self) {
        let outside = outside_plate(self);
        let models: Vec<u64> = self
            .scene
            .objects
            .iter()
            .filter(|o| o.kind == ObjectKind::Model && o.visible && !outside.contains(&o.id))
            .map(|o| o.id)
            .collect();
        self.selected = models.first().copied();
        self.extra_selected = models.into_iter().skip(1).collect();
    }

    pub fn clear_selection(&mut self) {
        self.selected = None;
        self.extra_selected.clear();
        self.hollow.picked_hole = None;
    }

    // ----- delete and duplicate ---------------------------------------------

    /// Objects attached to `id` (drain holes, sockets), oldest first.
    pub(crate) fn children_of(&self, id: u64) -> Vec<u64> {
        let mut c: Vec<u64> = self
            .scene
            .attached
            .iter()
            .filter(|(_, p)| **p == id)
            .map(|(c, _)| *c)
            .collect();
        c.sort_unstable();
        c
    }

    pub(crate) fn remove_with_children(&mut self, id: u64) {
        self.scene.remove_object(id);
        self.placements.remove(&id);
        crate::supports::forget(self, id);
        self.scene.attached.remove(&id);
        for c in self.children_of(id) {
            self.scene.remove_object(c);
            self.scene.attached.remove(&c);
        }
    }

    pub fn delete_selected(&mut self) {
        if let Some(hole) = self.picked_hole() {
            self.checkpoint();
            let name = self.scene.object(hole).map(|o| o.name.clone());
            self.remove_with_children(hole);
            self.hollow.picked_hole = None;
            self.changed();
            if let Some(n) = name {
                self.message = Some((crate::i18n::trf("Deleted {}", &[&n]), false));
            }
            return;
        }
        let ids = self.selection();
        if ids.is_empty() {
            return;
        }
        self.checkpoint();
        for id in ids {
            self.remove_with_children(id);
        }
        self.clear_selection();
        self.changed();
    }

    pub fn duplicate_selected(&mut self) {
        let items = self.clip_items();
        if items.is_empty() {
            return;
        }
        self.checkpoint();
        // Side by side, past the widest copied object.
        let width = items
            .iter()
            .map(|c| c.mesh.bounds_transformed(&c.transform).size().x)
            .fold(0.0, f64::max);
        self.place_items(&items, [width + 5.0, 0.0]);
    }

    /// `n` copies of the selection, then the plate arranged (one undo step).
    pub fn make_copies(&mut self, n: u32) {
        let items = self.clip_items();
        if items.is_empty() || n == 0 {
            return;
        }
        self.checkpoint();
        let mut made = Vec::new();
        for _ in 0..n {
            self.place_items(&items, [0.0, 0.0]);
            made.extend(self.selection());
        }
        crate::panels::arrange_and_report(self);
        self.clear_selection();
        for id in made {
            self.click_select(id, true);
        }
    }

    /// Copies on top of the originals (Option+Shift+D).
    pub fn duplicate_in_place(&mut self) {
        let items = self.clip_items();
        if items.is_empty() {
            return;
        }
        self.checkpoint();
        self.place_items(&items, [0.0, 0.0]);
    }

    /// `base` if no model has that name, else `base 2`, `base 3`, ...
    /// (a trailing number on `base` is replaced, so copies of `cat 2`
    /// become `cat 3`, not `cat 2 2`).
    pub fn unique_name(&self, base: &str) -> String {
        let taken = |n: &str| {
            self.scene
                .objects
                .iter()
                .any(|o| o.kind == ObjectKind::Model && o.name == n)
        };
        if !taken(base) {
            return base.to_string();
        }
        let stem = match base.rsplit_once(' ') {
            Some((s, n)) if !s.is_empty() && n.parse::<u32>().is_ok() => s,
            _ => base,
        };
        (2..)
            .map(|k| format!("{stem} {k}"))
            .find(|n| !taken(n))
            .unwrap_or_else(|| base.to_string())
    }

    // ----- clipboard -----------------------------------------------------------

    fn clip_items(&self) -> Vec<ClipItem> {
        self.selection()
            .into_iter()
            .filter_map(|id| {
                let o = self.scene.object(id)?;
                let placement = *self.placements.get(&id)?;
                let key = id.to_string();
                Some(ClipItem {
                    name: o.name.clone(),
                    mesh: o.mesh.clone(),
                    hollow_inner: o.hollow_inner.clone(),
                    hollow_recipe: o.hollow_recipe,
                    hollow_blockers: o.hollow_blockers.clone(),
                    placement,
                    transform: o.transform,
                    attached: self
                        .children_of(id)
                        .into_iter()
                        .filter_map(|c| self.scene.object(c))
                        .map(|c| (c.name.clone(), c.kind, c.mesh.clone()))
                        .collect(),
                    supports: self
                        .scene
                        .supports
                        .iter()
                        .filter(|s| s.object_id_tip.as_deref() == Some(key.as_str()))
                        .cloned()
                        .collect(),
                    raft: self.scene.rafts.get(&id).cloned(),
                    shape: o.shape.clone(),
                })
            })
            .collect()
    }

    /// Copy the selection. The objects stay inside the app; the system
    /// clipboard gets a short note so the paste key reaches us (on macOS the
    /// window only reports a paste when the clipboard holds text).
    pub fn copy_selection(&mut self, ctx: &egui::Context) {
        self.clipboard = self.clip_items();
        self.paste_count = 0;
        self.clip_cut = false;
        if !self.clipboard.is_empty() {
            let note = crate::i18n::trf("Copied {} object(s)", &[&self.clipboard.len()]);
            ctx.copy_text(format!("OffGrid Slicer: {note}"));
            self.message = Some((note, false));
        }
    }

    pub fn cut_selection(&mut self, ctx: &egui::Context) {
        self.copy_selection(ctx);
        self.clip_cut = !self.clipboard.is_empty();
        self.delete_selected();
    }

    pub fn paste(&mut self) {
        if self.clipboard.is_empty() {
            return;
        }
        self.checkpoint();
        let items = self.clipboard.clone();
        if std::mem::take(&mut self.clip_cut) {
            // A cut goes back where it stood, on this plate or another:
            // that is how a model is carried from plate to plate.
            self.place_items(&items, [0.0, 0.0]);
            let pasted = self.selection();
            if let Err(names) = crate::plates::settle(self, &pasted) {
                self.message = Some((
                    crate::i18n::trf(
                        "No room on plate {} for {}: it overlaps another model",
                        &[&(self.plates.current + 1), &names.join(", ")],
                    ),
                    true,
                ));
            }
            return;
        }
        self.paste_count += 1;
        let step = 10.0 * self.paste_count as f64;
        self.place_items(&items, [step, -step]);
    }

    /// Add copies of `items`, moved by `offset` (mm, plate X/Y), and select them.
    fn place_items(&mut self, items: &[ClipItem], offset: [f64; 2]) {
        self.clear_selection();
        for c in items {
            let mut p = c.placement;
            p.pos[0] += offset[0];
            p.pos[1] += offset[1];
            let t = p.matrix(&c.mesh);
            let id = self.scene.add_object(
                &self.unique_name(&c.name),
                ObjectKind::Model,
                c.mesh.clone(),
                t,
            );
            if let Some(o) = self.scene.object_mut(id) {
                o.hollow_inner = c.hollow_inner.clone();
                o.hollow_blockers = c.hollow_blockers.clone();
                // Its walls hold as they did on the copied model: the
                // recipe's transform follows the copy's.
                o.hollow_recipe = c.hollow_recipe.map(|mut r| {
                    if let Some(back) = c.transform.inverse_affine() {
                        r.transform = (Mat4(r.transform) * back * t).0;
                    }
                    r
                });
                o.shape = c.shape.clone();
            }
            self.placements.insert(id, p);
            for (name, kind, mesh) in &c.attached {
                let child = self.scene.add_object(name, *kind, mesh.clone(), t);
                self.scene.attached.insert(child, id);
            }
            if let Some(r) = &c.raft {
                self.scene.rafts.insert(id, r.clone());
            }
            crate::supports::paste(self, &c.supports, id, &c.transform, &t);
            self.click_select(id, true);
        }
        self.changed();
    }

    // ----- visibility ------------------------------------------------------------

    /// Order the object list by name (numbers in names in number order).
    pub fn sort_objects_by_name(&mut self) {
        self.checkpoint();
        self.scene
            .objects
            .sort_by_cached_key(|o| natural_key(&o.name));
        self.changed();
    }

    /// Hide every model that is not selected; if that is already so, show
    /// them all again.
    pub fn show_only_selected(&mut self) {
        let sel = self.selection();
        if sel.is_empty() {
            return;
        }
        let others: Vec<u64> = self
            .scene
            .objects
            .iter()
            .filter(|o| o.kind == ObjectKind::Model && !sel.contains(&o.id))
            .map(|o| o.id)
            .collect();
        let show = others
            .iter()
            .all(|id| self.scene.object(*id).is_some_and(|o| !o.visible));
        for id in others {
            self.set_visible(id, show);
        }
        for id in sel {
            self.set_visible(id, true);
        }
        self.changed();
    }

    /// Hide the selection, or show it again if all of it is hidden.
    pub fn toggle_hidden(&mut self) {
        let ids = self.selection();
        if ids.is_empty() {
            return;
        }
        let show = ids
            .iter()
            .all(|id| self.scene.object(*id).is_some_and(|o| !o.visible));
        for id in ids {
            self.set_visible(id, show);
        }
        self.changed();
    }

    pub fn set_visible(&mut self, id: u64, visible: bool) {
        for i in std::iter::once(id).chain(self.children_of(id)) {
            if let Some(o) = self.scene.object_mut(i) {
                o.visible = visible;
            }
        }
    }

    pub fn show_all(&mut self) {
        for o in &mut self.scene.objects {
            o.visible = true;
        }
        self.changed();
    }

    // ----- mirror ---------------------------------------------------------------------

    /// Mirror every selected object across a plate axis (0 = X, 1 = Y,
    /// 2 = Z) through its own centre.
    pub fn mirror_selection(&mut self, axis: usize) {
        let ids = self.selection();
        if ids.is_empty() {
            return;
        }
        self.checkpoint();
        for id in ids {
            let Some(o) = self.scene.object(id) else {
                continue;
            };
            let c = o.world_bounds().center();
            let mut s = [1.0; 3];
            s[axis] = -1.0;
            let op = Mat4::translation(c)
                * Mat4::scale(Vec3::new(s[0], s[1], s[2]))
                * Mat4::translation(Vec3::ZERO - c);
            self.rebake(id, &op);
        }
        self.changed();
    }

    /// Apply a world-space operation to an object for good: its mesh, cavity,
    /// attached holes and supports change, and its placement starts afresh
    /// (no rotation, scale 1) where the object now is.
    fn rebake(&mut self, id: u64, op: &Mat4) {
        let Some(o) = self.scene.object(id) else {
            return;
        };
        let old_t = o.transform;
        let to_world = *op * old_t;
        let world = o.mesh.transformed(&to_world);
        let b = world.bounds();
        let c = b.center();
        let p = Placement {
            center: [c.x, c.y, c.z],
            pos: [c.x, c.y, b.min.z],
            rot: [0.0; 3],
            scale: [1.0; 3],
        };
        let new_t = p.matrix(&world);
        let Some(back) = new_t.inverse_affine() else {
            return;
        };
        crate::supports::follow(self, id, &old_t, &to_world);
        let local = back * to_world;
        if let Some(o) = self.scene.object_mut(id) {
            o.mesh = Arc::new(world.transformed(&back));
            o.rebase_hollow(&local);
            o.transform = new_t;
        }
        for ch in self.children_of(id) {
            if let Some(o) = self.scene.object_mut(ch) {
                o.mesh = Arc::new(o.mesh.transformed(&local));
                o.transform = new_t;
            }
        }
        self.placements.insert(id, p);
    }

    // ----- turn / scale ---------------------------------------------------------

    /// Turn the selection by 90° steps about a plate axis.
    pub fn rotate_selection_90(&mut self, axis: usize, quarter_turns: i32) {
        let ids = self.selection();
        if ids.is_empty() {
            return;
        }
        self.checkpoint();
        let mut a = [0.0; 3];
        a[axis] = 1.0;
        let r = Mat4::rotation(
            Vec3::new(a[0], a[1], a[2]),
            f64::from(quarter_turns) * std::f64::consts::FRAC_PI_2,
        );
        for id in ids {
            if let Some(mut p) = self.placements.get(&id).copied() {
                p.rot = crate::app::euler_zyx_deg(&(r * crate::app::rotation_zyx(p.rot)));
                self.placements.insert(id, p);
                self.apply_placement(id);
            }
        }
    }

    /// Put the selected models back where they are in the files they were
    /// loaded from (their "original position"), keeping
    /// their turn and size, so parts made to fit together come back
    /// together. The lowest of them keeps its current lift; the others
    /// keep their heights from the files above it. Returns how many moved.
    pub fn move_to_file_position(&mut self) -> usize {
        // Each model's own centre in its file, where it is now, and how far
        // its lowest point is under that centre.
        let at: Vec<(u64, Vec3, Vec3, f64)> = self
            .selection()
            .into_iter()
            .filter_map(|id| {
                let c = self.placements.get(&id)?.center;
                let file = Vec3::new(c[0], c[1], c[2]);
                let o = self.scene.object(id)?;
                let now = o.transform.transform_point(file);
                Some((id, file, now, now.z - o.world_bounds().min.z))
            })
            .collect();
        let floor = |(_, file, _, below): &(u64, Vec3, Vec3, f64)| file.z - below;
        let Some(lowest) = at.iter().map(floor).reduce(f64::min) else {
            return 0;
        };
        let lift = at
            .iter()
            .filter_map(|(id, ..)| self.placements.get(id).map(|p| p.pos[2]))
            .fold(f64::INFINITY, f64::min);
        self.checkpoint();
        let mut moved = 0;
        for a in &at {
            let (id, file, now, _) = *a;
            let Some(mut p) = self.placements.get(&id).copied() else {
                continue;
            };
            let before = p;
            p.pos[0] += file.x - now.x;
            p.pos[1] += file.y - now.y;
            p.pos[2] = lift + floor(a) - lowest;
            if p != before {
                moved += 1;
                self.placements.insert(id, p);
                self.apply_placement(id);
            }
        }
        if moved > 0 {
            self.changed();
        }
        moved
    }

    /// Multiply the selection's scale by `factor`, as far as every selected
    /// model stays within the sizes the Object panel allows
    /// ([`crate::limits::SIZE_MM`] along each side); all by the same factor,
    /// so they keep their sizes to each other.
    pub fn scale_selection(&mut self, factor: f64) {
        if !(factor.is_finite() && factor > 0.0) {
            return;
        }
        let ids: Vec<u64> = self
            .selection()
            .into_iter()
            .filter(|id| self.placements.contains_key(id))
            .collect();
        let lim = crate::limits::SIZE_MM;
        // Uniform scaling scales each model's size by the same factor.
        let mut f = factor;
        for id in &ids {
            let Some(o) = self.scene.object(*id) else {
                continue;
            };
            let s = o.world_bounds().size();
            let sides = [s.x, s.y, s.z];
            let (small, large) = sides
                .iter()
                .filter(|v| **v > 0.0)
                .fold((f64::INFINITY, 0.0_f64), |(lo, hi), v| {
                    (lo.min(*v), hi.max(*v))
                });
            if large > 0.0 {
                // Never past a limit; one already past stays put rather
                // than jump to it.
                f = f
                    .min((lim.max / large).max(1.0))
                    .max((lim.min / small).min(1.0));
            }
        }
        if (f - 1.0).abs() < 1e-12 {
            return;
        }
        for id in ids {
            if let Some(p) = self.placements.get_mut(&id) {
                p.scale = p.scale.map(|s| s * f);
                self.apply_placement(id);
            }
        }
    }

    /// One of the Object panel's placement buttons, on every selected
    /// model at once (one undo step).
    pub fn place_selection(&mut self, what: PlaceAll) {
        let ids: Vec<u64> = self
            .selection()
            .into_iter()
            .filter(|id| self.placements.contains_key(id))
            .collect();
        if ids.is_empty() {
            return;
        }
        let before: Vec<Placement> = ids.iter().map(|id| self.placements[id]).collect();
        let mut after = before.clone();
        match what {
            PlaceAll::Centre => {}
            PlaceAll::Drop => after.iter_mut().for_each(|p| p.pos[2] = 0.0),
            PlaceAll::ResetRotation => after.iter_mut().for_each(|p| p.rot = [0.0; 3]),
            PlaceAll::ResetScale => after.iter_mut().for_each(|p| p.scale = [1.0; 3]),
            PlaceAll::ResetModel => {
                for (id, p) in ids.iter().zip(&mut after) {
                    *p = self.as_imported(*id, p);
                }
            }
            PlaceAll::Fit => {
                // Scaled together about their middle (each one's lowest
                // point keeps its height over the lowest of them).
                let b = self.bounds_of(&ids);
                let lift = after
                    .iter()
                    .map(|p| p.pos[2])
                    .fold(f64::INFINITY, f64::min)
                    .max(0.0);
                let room = [
                    self.printer.size_x_mm,
                    self.printer.size_y_mm,
                    self.printer.size_z_mm - lift,
                ];
                let s = b.size();
                let f = crate::panels::fit_factor([s.x, s.y, s.z], room);
                let c = b.center();
                for p in &mut after {
                    p.scale = p.scale.map(|v| v * f);
                    p.pos[0] = c.x + (p.pos[0] - c.x) * f;
                    p.pos[1] = c.y + (p.pos[1] - c.y) * f;
                    p.pos[2] = lift + (p.pos[2] - lift) * f;
                }
            }
        }
        self.one_step(|app| {
            let set = |app: &mut App, after: &[Placement]| {
                for (id, p) in ids.iter().zip(after) {
                    app.placements.insert(*id, *p);
                    app.apply_placement(*id);
                }
            };
            set(app, &after);
            if matches!(what, PlaceAll::Centre | PlaceAll::Fit) {
                // Their outline, as they now are, centred on the plate.
                let c = app.bounds_of(&ids).center();
                for p in &mut after {
                    p.pos[0] -= c.x;
                    p.pos[1] -= c.y;
                }
                set(app, &after);
            }
            after != before
        });
    }

    /// Model `id`'s placement as it was opened onto the plate: its place,
    /// turn and size then, about its own middle now (a repair may have
    /// moved that). A model with none (a copy, or one from a project)
    /// keeps its place on the plate, unturned, at its own size, down where
    /// a newly opened model goes.
    fn as_imported(&self, id: u64, now: &Placement) -> Placement {
        match self.imported.get(&id) {
            Some(was) => Placement {
                center: now.center,
                ..*was
            },
            None => Placement {
                center: now.center,
                pos: [
                    now.pos[0],
                    now.pos[1],
                    if self.settings.prefs.lift_on_import {
                        self.orient.lift_mm
                    } else {
                        0.0
                    },
                ],
                rot: [0.0; 3],
                scale: [1.0; 3],
            },
        }
    }

    /// Reset model: the selected models back as they were opened (place,
    /// turn and size), as one undo step, saying so. Returns how many
    /// changed.
    pub fn reset_models(&mut self) -> usize {
        let ids: Vec<u64> = self
            .selection()
            .into_iter()
            .filter(|id| self.placements.contains_key(id))
            .collect();
        let changed = ids
            .iter()
            .filter(|id| {
                let p = self.placements[*id];
                self.as_imported(**id, &p) != p
            })
            .count();
        self.place_selection(PlaceAll::ResetModel);
        self.message = Some((
            match (ids.len(), changed) {
                (0, _) => crate::i18n::tr("Select a model to reset").to_string(),
                (_, 0) => crate::i18n::tr("Already as it was opened: nothing to reset").to_string(),
                (_, 1) => {
                    crate::i18n::tr("Put 1 model back as it was opened (Cmd+Z takes it back)")
                        .to_string()
                }
                (_, n) => crate::i18n::trf(
                    "Put {} models back as they were opened (Cmd+Z takes them back)",
                    &[&n],
                ),
            },
            false,
        ));
        changed
    }

    /// The world bounds of the objects `ids`.
    fn bounds_of(&self, ids: &[u64]) -> Aabb {
        ids.iter()
            .filter_map(|id| self.scene.object(*id))
            .fold(Aabb::EMPTY, |b, o| b.union(o.world_bounds()))
    }
}

/// What the Object panel's placement buttons do, to each selected model.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlaceAll {
    /// Their outline centred on the plate, kept as they are laid out.
    Centre,
    /// Each one down on the plate.
    Drop,
    /// Each one's turn undone.
    ResetRotation,
    /// Each one back to its own size.
    ResetScale,
    /// Each one back as it was opened: place, turn and size.
    ResetModel,
    /// Scaled together as large as the printer makes them, centred.
    Fit,
}

// ----- plate checks ------------------------------------------------------------

/// How far past the printable volume something may reach and still count
/// as inside it, mm (well under a printed pixel). The 3-D view marks what
/// lies outside by the same measure.
pub const OUTSIDE_EPS_MM: f64 = 0.01;

/// The printable volume, plate centre at the origin.
pub fn build_volume(app: &App) -> Aabb {
    let (x, y) = (app.printer.size_x_mm / 2.0, app.printer.size_y_mm / 2.0);
    Aabb {
        min: Vec3::new(-x, -y, 0.0),
        max: Vec3::new(x, y, app.printer.size_z_mm),
    }
}

/// Visible models (their supports and raft aside) that reach outside the
/// printable volume: the models part of [`Outside`].
pub fn outside_plate(app: &App) -> Vec<u64> {
    outside(&app.scene, build_volume(app))
}

/// What reaches outside the printable volume on the live plate: models,
/// supports and rafts, past any side or the top. The one decision the 3-D
/// view's red marks, the problems card, P, slicing (which refuses such a
/// plate), the export checks and the agents' state all read.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Outside {
    /// Visible models that reach past the volume, in plate order.
    pub models: Vec<u64>,
    /// Of those, the ones larger than the volume along some side: no
    /// place on the plate holds them.
    pub too_big: Vec<u64>,
    /// Supports or a raft (built, or baked into objects) reach past it.
    pub supports: bool,
    /// The volume's sides anything printed reaches past, in the order of
    /// [`crate::viewport::OutsideMark::sides`].
    pub sides: [bool; 6],
}

impl Outside {
    /// Everything printed lies inside.
    pub fn is_empty(&self) -> bool {
        self.models.is_empty() && !self.supports
    }

    /// Why such a plate is not sliced, and what to do; `None` when
    /// everything lies inside.
    pub fn refusal(&self) -> Option<String> {
        use crate::i18n::{tr, trf};
        Some(if !self.too_big.is_empty() {
            trf(
                "Not sliced: {} model(s) do not fit the printer; scale or cut them",
                &[&self.too_big.len()],
            )
        } else if !self.models.is_empty() {
            trf(
                "Not sliced: {} model(s) reach outside the printable area; move them in or arrange the plate",
                &[&self.models.len()],
            )
        } else if self.supports {
            tr("Not sliced: supports or a raft reach past the plate's edge; move the models in")
                .to_string()
        } else {
            return None;
        })
    }
}

/// What reaches outside the printable volume now (see [`Outside`]).
/// Supports and rafts are taken as drawn: a raft still being made keeps
/// its last shape, so a drag never waits on it; to decide on slicing, make
/// them current first ([`crate::supports::built`]).
pub fn outside_now(app: &mut App) -> Outside {
    let v = build_volume(app);
    let mut sides = [false; 6];
    let mut add = |b: Aabb| {
        let past = sides_past(b, v);
        for (s, p) in sides.iter_mut().zip(past) {
            *s |= p;
        }
        past.contains(&true)
    };
    let mut supports = add(support_reach(app));
    let (mut models, mut too_big) = (Vec::new(), Vec::new());
    let room = v.size();
    for o in app.scene.objects.iter().filter(|o| o.visible) {
        let b = o.world_bounds();
        match o.kind {
            ObjectKind::Hole => {}
            ObjectKind::Support | ObjectKind::Raft => supports |= add(b),
            ObjectKind::Model => {
                if add(b) {
                    models.push(o.id);
                    let s = b.size();
                    let eps = OUTSIDE_EPS_MM;
                    if s.x > room.x + eps || s.y > room.y + eps || s.z > room.z + eps {
                        too_big.push(o.id);
                    }
                }
            }
        }
    }
    Outside {
        models,
        too_big,
        supports,
        sides,
    }
}

/// Objects cut out as holes on their own ("Cut out as a hole", not a
/// model's drain hole) and the model each cuts: the one it overlaps most.
/// Such a hole belongs where it cuts, so it goes with that model when the
/// model is arranged or moved to another plate. Only pairs whose model is
/// one of `models`.
pub fn free_holes_on(scene: &rs_scene::Scene, models: &[u64]) -> Vec<(u64, u64)> {
    let overlap = |a: Aabb, b: Aabb| {
        let d = |lo: f64, hi: f64| (hi - lo).max(0.0);
        d(a.min.x.max(b.min.x), a.max.x.min(b.max.x))
            * d(a.min.y.max(b.min.y), a.max.y.min(b.max.y))
            * d(a.min.z.max(b.min.z), a.max.z.min(b.max.z))
    };
    let all: Vec<(u64, Aabb)> = scene
        .objects
        .iter()
        .filter(|o| o.kind == ObjectKind::Model)
        .map(|o| (o.id, o.world_bounds()))
        .collect();
    scene
        .objects
        .iter()
        .filter(|h| h.kind == ObjectKind::Hole && !scene.attached.contains_key(&h.id))
        .filter_map(|h| {
            let hb = h.world_bounds();
            let (model, v) = all
                .iter()
                .map(|(m, b)| (*m, overlap(hb, *b)))
                .max_by(|a, b| a.1.total_cmp(&b.1))?;
            (v > 0.0 && models.contains(&model)).then_some((h.id, model))
        })
        .collect()
}

/// Move model `id` the least it takes for its outline to lie on the plate
/// (centred along a side it is too long for). Returns whether it moved.
pub fn pull_onto_plate(app: &mut App, id: u64) -> bool {
    let (Some(o), Some(mut p)) = (app.scene.object(id), app.placements.get(&id).copied()) else {
        return false;
    };
    let b = o.world_bounds();
    let v = build_volume(app);
    let shift = |lo: f64, hi: f64, min: f64, max: f64| {
        if hi - lo > max - min {
            (min + max - lo - hi) / 2.0
        } else if lo < min {
            min - lo
        } else if hi > max {
            max - hi
        } else {
            0.0
        }
    };
    let dx = shift(b.min.x, b.max.x, v.min.x, v.max.x);
    let dy = shift(b.min.y, b.max.y, v.min.y, v.max.y);
    if dx == 0.0 && dy == 0.0 {
        return false;
    }
    p.pos[0] += dx;
    p.pos[1] += dy;
    app.placements.insert(id, p);
    app.apply_placement(id);
    true
}

/// The visible models of `scene` that reach outside the volume `v`.
pub fn outside(scene: &rs_scene::Scene, v: Aabb) -> Vec<u64> {
    scene
        .objects
        .iter()
        .filter(|o| o.visible && o.kind == ObjectKind::Model)
        .filter(|o| sides_past(o.world_bounds(), v).contains(&true))
        .map(|o| o.id)
        .collect()
}

/// The sides of volume `v` that `b` reaches past: −X, +X, −Y, +Y, bottom
/// and top.
fn sides_past(b: Aabb, v: Aabb) -> [bool; 6] {
    if b.is_empty() {
        return [false; 6];
    }
    let eps = OUTSIDE_EPS_MM;
    [
        b.min.x < v.min.x - eps,
        b.max.x > v.max.x + eps,
        b.min.y < v.min.y - eps,
        b.max.y > v.max.y + eps,
        b.min.z < v.min.z - eps,
        b.max.z > v.max.z + eps,
    ]
}

/// Bounds of the supports and rafts as last built, and of each of their
/// meshes (supports are rebuilt one by one as they change, so most of
/// these stay as they were).
pub struct SupportReach {
    version: u64,
    /// The rafts were current then (a raft made since, for the same
    /// plate, changes the reach).
    rafts_current: bool,
    reach: Aabb,
    meshes: std::collections::HashMap<usize, (std::sync::Weak<Mesh>, Aabb)>,
}

impl Default for SupportReach {
    fn default() -> Self {
        Self {
            version: u64::MAX,
            rafts_current: false,
            reach: Aabb::EMPTY,
            meshes: Default::default(),
        }
    }
}

/// The bounds of every support and raft as drawn (empty without any); a
/// raft still being made keeps its last shape, so a drag never waits on it.
fn support_reach(app: &mut App) -> Aabb {
    let version = app.version;
    let built = crate::supports::shown(app);
    let rafts_current = built.rafts_current;
    if app.support_reach.version == version && app.support_reach.rafts_current == rafts_current {
        return app.support_reach.reach;
    }
    let built = crate::supports::shown(app);
    let meshes: Vec<Arc<Mesh>> = built
        .supports
        .iter()
        .chain(built.rafts.iter().map(|(_, m)| m))
        .cloned()
        .collect();
    let cache = &mut app.support_reach;
    let mut kept = std::collections::HashMap::with_capacity(meshes.len());
    let mut reach = Aabb::EMPTY;
    for m in &meshes {
        let key = Arc::as_ptr(m) as usize;
        let b = match cache.meshes.remove(&key) {
            Some((weak, b)) if std::ptr::eq(weak.as_ptr(), Arc::as_ptr(m)) => b,
            _ => m.bounds(),
        };
        kept.insert(key, (Arc::downgrade(m), b));
        reach = reach.union(b);
    }
    *cache = SupportReach {
        version,
        rafts_current,
        reach,
        meshes: kept,
    };
    reach
}

/// A model as [`overlapping`] saw it: id, mesh and placement.
type ModelKey = (u64, Arc<Mesh>, [[f64; 4]; 4]);

/// The models [`overlapping`] last looked at (each mesh, held so a
/// replaced one is not taken for a new one, and its placement) and what
/// it found.
#[derive(Default)]
pub struct Overlaps {
    key: Vec<ModelKey>,
    pairs: Vec<(u64, u64)>,
}

/// Pairs of visible models whose outlines on the plate overlap where
/// their heights do too (they may touch or fuse when printed). Worked out
/// again only when a model changes or moves.
pub fn overlapping(app: &mut App) -> Vec<(u64, u64)> {
    let models: Vec<&rs_scene::SceneObject> = app
        .scene
        .objects
        .iter()
        .filter(|o| o.visible && o.kind == ObjectKind::Model)
        .collect();
    let key: Vec<ModelKey> = models
        .iter()
        .map(|o| (o.id, o.mesh.clone(), o.transform.0))
        .collect();
    let same = |a: &[ModelKey]| {
        a.len() == key.len()
            && a.iter()
                .zip(&key)
                .all(|(x, y)| x.0 == y.0 && Arc::ptr_eq(&x.1, &y.1) && x.2 == y.2)
    };
    if same(&app.overlaps.key) {
        return app.overlaps.pairs.clone();
    }
    let boxes: Vec<(u64, Aabb)> = models.iter().map(|o| (o.id, o.world_bounds())).collect();
    let mut hulls: std::collections::HashMap<u64, Vec<[f64; 2]>> = Default::default();
    let mut hull = |id: u64| -> Vec<[f64; 2]> {
        hulls
            .entry(id)
            .or_insert_with(|| {
                let o = models.iter().find(|o| o.id == id).expect("listed");
                let item = rs_orient::arrange::ArrangeItem::from_meshes(&[(&o.mesh, &o.transform)]);
                rs_orient::arrange::convex_hull(&item.points)
            })
            .clone()
    };
    let mut pairs = Vec::new();
    for (i, (a, ab)) in boxes.iter().enumerate() {
        for (b, bb) in &boxes[i + 1..] {
            let apart = ab.max.x < bb.min.x
                || bb.max.x < ab.min.x
                || ab.max.y < bb.min.y
                || bb.max.y < ab.min.y
                || ab.max.z < bb.min.z
                || bb.max.z < ab.min.z;
            // Boxes of tilted models overlap more often than the models.
            if !apart && rs_orient::arrange::hulls_overlap(&hull(*a), &hull(*b)) {
                pairs.push((*a, *b));
            }
        }
    }
    app.overlaps = Overlaps {
        key,
        pairs: pairs.clone(),
    };
    pairs
}

/// The plate's problems, for the problems card, agents and screen readers:
/// models, supports or a raft outside the printable area, models that may
/// touch, suction cups.
pub fn plate_warnings(app: &mut App) -> Vec<crate::problems::Warning> {
    use crate::problems::{Kind, Warning};
    let overlaps = overlapping(app);
    // Being dragged onto another plate (lit), they are past this plate's
    // edge on purpose: no alarm for it.
    let outside = if app.plate_drop.is_some() {
        Outside::default()
    } else {
        outside_now(app)
    };
    // Supports cut back to the plate's edge print; say so.
    let trimmed = if app.plate_drop.is_some() {
        None
    } else {
        crate::supports::trimmed_note(app)
    };
    let app = &*app;
    let name = |id: u64| {
        app.scene
            .object(id)
            .map_or_else(String::new, |o| o.name.clone())
    };
    let warn = |kind, text| Warning { kind, text };
    let mut w: Vec<Warning> = outside
        .models
        .iter()
        .map(|&id| {
            warn(
                Kind::Outside,
                crate::i18n::trf("{} is outside the printable area", &[&name(id)]),
            )
        })
        .collect();
    if outside.supports {
        w.push(warn(
            Kind::Outside,
            crate::i18n::tr("Supports or a raft reach past the plate's edge").to_string(),
        ));
    }
    w.extend(overlaps.into_iter().map(|(a, b)| {
        warn(
            Kind::Touching,
            crate::i18n::trf("{} and {} may touch", &[&name(a), &name(b)]),
        )
    }));
    if let Some(t) = trimmed {
        w.push(warn(Kind::Outside, t));
    }
    let cups = crate::model_ops::current_cups(app);
    if !cups.is_empty() {
        w.push(warn(
            Kind::SuctionCups,
            crate::i18n::trf(
                "{} suction cup(s): see Suction cups in the Prepare panel",
                &[&cups.len()],
            ),
        ));
    }
    w
}

// ----- measuring ------------------------------------------------------------------------

/// Screen position of a world point, if it is in front of the camera.
pub fn project(camera: &Camera, p: Vec3, rect: egui::Rect) -> Option<egui::Pos2> {
    let aspect = f64::from(rect.width()) / f64::from(rect.height().max(1.0));
    let m = camera.view_proj(aspect).0;
    let v = [p.x, p.y, p.z, 1.0];
    let row = |r: usize| (0..4).map(|c| m[r][c] * v[c]).sum::<f64>();
    let w = row(3);
    if w <= 1e-9 {
        return None;
    }
    let (x, y) = (row(0) / w, row(1) / w);
    Some(egui::pos2(
        rect.left() + ((x + 1.0) / 2.0) as f32 * rect.width(),
        rect.top() + ((1.0 - y) / 2.0) as f32 * rect.height(),
    ))
}

/// Add a measured point; a third click starts a new measurement.
pub fn add_measure_point(app: &mut App, p: Vec3) {
    if app.measure.len() >= 2 {
        app.measure.clear();
    }
    app.measure.push(p);
}

/// The measurement between the two measured points, as the 3-D view
/// shows it and screen readers and agents read it.
pub fn measure_text(app: &App) -> Option<String> {
    let [a, b] = app.measure.as_slice() else {
        return None;
    };
    let d = *b - *a;
    let n = |v: f64| crate::units::num(v, 2);
    Some(format!(
        "{}   (X {}  Y {}  Z {})",
        crate::units::len(d.length(), 2),
        n(d.x.abs()),
        n(d.y.abs()),
        n(d.z.abs())
    ))
}

/// Draw the measurement over the 3-D view.
pub fn draw_measure(app: &App, painter: &egui::Painter, rect: egui::Rect) {
    let Some(vp) = &app.viewport else {
        return;
    };
    let pts: Vec<egui::Pos2> = app
        .measure
        .iter()
        .filter_map(|p| project(&vp.camera, *p, rect))
        .collect();
    let stroke = egui::Stroke::new(2.0, color::MEASURE);
    for p in &pts {
        painter.circle_filled(*p, 4.0, color::MEASURE);
    }
    if let ([_, _], [pa, pb], Some(text)) =
        (app.measure.as_slice(), pts.as_slice(), measure_text(app))
    {
        painter.line_segment([*pa, *pb], stroke);
        let mid = pa.lerp(*pb, 0.5) + egui::vec2(0.0, -14.0);
        // A measured length, in the values' type, as the drag readings.
        let galley = theme::painted_figures(painter, &text, None, color::overlay_text());
        let r = egui::Rect::from_center_size(mid, galley.size() + egui::vec2(12.0, 6.0));
        painter.rect_filled(r, radius::BADGE, color::overlay_back());
        painter.galley(r.min + egui::vec2(6.0, 3.0), galley, color::overlay_text());
    }
}

/// Sort key for names: lower case, with runs of digits compared as numbers
/// ("cat 2" before "cat 10").
fn natural_key(name: &str) -> Vec<(u64, String)> {
    let mut out = Vec::new();
    let mut digits = String::new();
    let mut text = String::new();
    for c in name.to_lowercase().chars() {
        if c.is_ascii_digit() {
            if !text.is_empty() {
                out.push((0, std::mem::take(&mut text)));
            }
            digits.push(c);
        } else {
            if !digits.is_empty() {
                out.push((digits.parse().unwrap_or(u64::MAX), String::new()));
                digits.clear();
            }
            text.push(c);
        }
    }
    if !digits.is_empty() {
        out.push((digits.parse().unwrap_or(u64::MAX), String::new()));
    }
    if !text.is_empty() {
        out.push((0, text));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn projection_of_the_target_is_the_view_centre() {
        let cam = Camera::default();
        let rect = egui::Rect::from_min_size(egui::pos2(10.0, 20.0), egui::vec2(800.0, 600.0));
        let p = project(&cam, cam.target, rect).expect("in front");
        assert!((p - rect.center()).length() < 0.5, "{p:?}");
    }
}
