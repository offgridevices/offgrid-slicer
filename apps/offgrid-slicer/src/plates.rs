//! Several plates in one project (multi-plate):
//! the plate being worked on is the live scene, and the others wait here.
//! Slicing, supports and the views only ever see the live plate, so they
//! need no idea of plates. Object ids are unique across all plates, so
//! per-object settings (rafts, tags…) stay valid when objects move between
//! plates.

use crate::i18n::tr;
use std::collections::{BTreeSet, HashMap};

use eframe::egui;
use rs_scene::{ObjectKind, Scene};

use crate::app::{App, Placement};
use crate::icons::Icon;
use crate::ui_kit::segmented;
use crate::ui_kit::{Button, Look, Surface, Text};

/// A plate that is not the live one.
#[derive(Clone, Default)]
pub struct Parked {
    pub scene: Scene,
    pub placements: HashMap<u64, Placement>,
}

impl Parked {
    fn models(&self) -> usize {
        self.scene
            .objects
            .iter()
            .filter(|o| o.kind == ObjectKind::Model)
            .count()
    }
}

/// Every plate of the project, in order. The live plate's slot is empty:
/// its contents are in `App::scene`, `placements` and `attached`.
#[derive(Clone)]
pub struct Plates {
    pub current: usize,
    pub slots: Vec<Option<Parked>>,
}

impl Default for Plates {
    fn default() -> Self {
        Self {
            current: 0,
            slots: vec![None],
        }
    }
}

impl Plates {
    pub fn count(&self) -> usize {
        self.slots.len()
    }

    /// The plates that are not live, by number.
    pub fn parked(&self) -> impl Iterator<Item = (usize, &Parked)> {
        self.slots
            .iter()
            .enumerate()
            .filter_map(|(i, s)| s.as_ref().map(|p| (i, p)))
    }
}

/// Slices of plates kept while other plates are live, at most this many.
const KEPT_SLICES: usize = 3;

/// A plate's slice kept when another plate was made live, with the plate
/// as it was sliced: switching back to that plate unchanged shows it
/// again instead of slicing again.
pub struct KeptSlice {
    plate: Parked,
    settings: crate::app::Stamp,
    sliced: crate::slicing::Sliced,
}

/// The id past every object on every plate.
fn next_id(app: &App) -> u64 {
    app.plates
        .parked()
        .map(|(_, p)| p.scene.next_id())
        .fold(app.scene.next_id(), u64::max)
}

fn park_live(app: &mut App) -> Parked {
    Parked {
        scene: std::mem::take(&mut app.scene),
        placements: std::mem::take(&mut app.placements),
    }
}

/// Make plate `i` the live one. Not an undo step of its own.
pub fn switch(app: &mut App, i: usize) {
    if i == app.plates.current || i >= app.plates.count() {
        return;
    }
    let Some(mut incoming) = app.plates.slots[i].take() else {
        return;
    };
    let next = next_id(app).max(incoming.scene.next_id());
    let current = app.plates.current;
    // Which plate is live is not in the project file: a saved project
    // stays saved however the plates are gone through.
    let saved = app.saved_version == Some(app.version);
    // A slice still being made is of the plate going away.
    if let Some(job) = app.slice_job.take() {
        job.cancel();
    }
    let leaving = app.stamp();
    let slice = app.sliced.take().filter(|s| s.version == app.version);
    let parked = park_live(app);
    if let Some(sliced) = slice {
        app.kept_slices.insert(
            0,
            KeptSlice {
                plate: parked.clone(),
                settings: leaving,
                sliced,
            },
        );
        app.kept_slices.truncate(KEPT_SLICES);
    }
    app.plates.slots[current] = Some(parked);
    // Its slice, if it is as it was sliced, with the same settings.
    let settings = app.stamp();
    let kept = app.kept_slices.iter().position(|k| {
        k.settings.same_settings(settings)
            && k.plate.placements == incoming.placements
            && k.plate.scene == incoming.scene
    });
    incoming.scene.reserve_ids_from(next);
    app.scene = incoming.scene;
    app.placements = incoming.placements;
    app.plates.current = i;
    app.clear_selection();
    // A new version for the plate now live (what was drawn, sliced and
    // checked was of the other one), not an edit.
    app.changed();
    if saved {
        app.saved_version = Some(app.version);
    }
    if let Some(k) = kept {
        let mut sliced = app.kept_slices.remove(k).sliced;
        sliced.version = app.version;
        app.layer = sliced.layers.len().saturating_sub(1);
        app.sliced = Some(sliced);
    }
}

/// A new empty plate after the others, made live. Returns its index.
pub fn add(app: &mut App) -> usize {
    app.checkpoint();
    add_quietly(app)
}

fn add_quietly(app: &mut App) -> usize {
    let mut scene = Scene::new();
    scene.printer = app.scene.printer.clone();
    scene.resin = app.scene.resin.clone();
    scene.reserve_ids_from(next_id(app));
    app.plates.slots.push(Some(Parked {
        scene,
        ..Default::default()
    }));
    let i = app.plates.count() - 1;
    switch(app, i);
    i
}

/// Remove plate `i` and everything on it (Cmd+Z brings it back). The last
/// plate stays.
pub fn delete(app: &mut App, i: usize) {
    if app.plates.count() < 2 || i >= app.plates.count() {
        return;
    }
    app.checkpoint();
    if i == app.plates.current {
        switch(app, if i == 0 { 1 } else { i - 1 });
    }
    app.plates.slots.remove(i);
    if app.plates.current > i {
        app.plates.current -= 1;
    }
    app.message = Some((
        crate::i18n::trf("Deleted plate {} (Cmd+Z brings it back)", &[&(i + 1)]),
        false,
    ));
}

/// Where models are moved to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dest {
    /// An existing plate, by index.
    Plate(usize),
    /// A new plate after the others.
    New,
}

/// Where [`move_models`] put the models.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Moved {
    /// The plate they are on now (live), by index.
    pub plate: usize,
    /// How many were moved aside to a free spot.
    pub nudged: usize,
}

/// The selected models (not their parts) of the live plate.
pub fn selected_models(app: &App) -> Vec<u64> {
    app.selection()
        .into_iter()
        .filter(|id| !app.scene.attached.contains_key(id))
        .filter(|id| {
            app.scene
                .object(*id)
                .is_some_and(|o| o.kind == ObjectKind::Model)
        })
        .collect()
}

/// Move the selected models to `dest`, as [`move_models`] does.
pub fn move_selection(app: &mut App, dest: Dest) -> Result<Moved, String> {
    let ids = selected_models(app);
    move_models(app, &ids, dest, [0.0, 0.0])
}

/// Move the live plate's models `ids`, with their supports, raft, cut-out
/// holes and attached parts, to `dest`, in the same turn, `shift` (mm,
/// plate XY) from where they stood. Each lands on that plate clear of the
/// models there, moved to the nearest free spot when it must be. That
/// plate becomes the live one with them selected; it is one undo step.
/// Returns where they went, or why nothing moved (also the message).
pub fn move_models(
    app: &mut App,
    ids: &[u64],
    dest: Dest,
    shift: [f64; 2],
) -> Result<Moved, String> {
    let ids: BTreeSet<u64> = ids
        .iter()
        .copied()
        .filter(|id| !app.scene.attached.contains_key(id) && app.scene.object(*id).is_some())
        .collect();
    let refused = match dest {
        _ if ids.is_empty() => Some(tr("Select a model to move to another plate").to_owned()),
        Dest::Plate(t) if t == app.plates.current => {
            Some(crate::i18n::trf("Already on plate {}", &[&(t + 1)]))
        }
        Dest::Plate(t) if t >= app.plates.count() => {
            Some(crate::i18n::trf("There is no plate {}", &[&(t + 1)]))
        }
        _ => None,
    };
    if let Some(why) = refused {
        app.message = Some((why.clone(), true));
        return Err(why);
    }
    app.checkpoint();
    let moving = take(app, &ids);
    // What was sliced or checked was of the plate with them on it.
    app.changed();
    let target = match dest {
        Dest::Plate(t) => {
            switch(app, t);
            t
        }
        Dest::New => add_quietly(app),
    };
    let moved: Vec<u64> = moving.placements.keys().copied().collect();
    put_live(app, moving);
    for id in &moved {
        if let Some(p) = app.placements.get_mut(id) {
            p.pos[0] += shift[0];
            p.pos[1] += shift[1];
        }
        app.apply_placement(*id);
    }
    let ids: Vec<u64> = ids.into_iter().collect();
    let nudged = match settle(app, &ids) {
        Ok(n) => n,
        Err(names) => {
            app.take_back();
            let why = crate::i18n::trf(
                "No room on plate {} for {}: nothing was moved",
                &[&(target + 1), &names.join(", ")],
            );
            app.message = Some((why.clone(), true));
            return Err(why);
        }
    };
    app.clear_selection();
    for id in &ids {
        app.click_select(*id, true);
    }
    let mut text = crate::i18n::trf(
        "Moved {} model(s) to plate {}",
        &[&ids.len(), &(target + 1)],
    );
    if nudged > 0 {
        text.push_str(&crate::i18n::trf(
            "; {} moved aside to a free spot",
            &[&nudged],
        ));
    }
    app.message = Some((text, false));
    Ok(Moved {
        plate: target,
        nudged,
    })
}

/// Move each of the live plate's models `ids` that overlaps another model
/// or reaches past the plate's edge to the nearest free spot, the others
/// staying put. Returns how many moved, or the names of those with no
/// room anywhere.
pub(crate) fn settle(app: &mut App, ids: &[u64]) -> Result<usize, Vec<String>> {
    let others: Vec<u64> = app
        .scene
        .objects
        .iter()
        .filter(|o| o.kind == ObjectKind::Model && o.visible && !ids.contains(&o.id))
        .map(|o| o.id)
        .collect();
    let mut fixed = crate::panels::footprints(app, &others, true);
    let plate = [app.printer.size_x_mm, app.printer.size_y_mm];
    let opts = rs_orient::arrange::ArrangeOptions {
        rotations: 1,
        center: false,
        ..crate::panels::arrange_options(&app.settings.prefs)
    };
    let holes = crate::edit::free_holes_on(&app.scene, ids);
    let (mut nudged, mut no_room) = (0, Vec::new());
    for &id in ids {
        let Some(item) = crate::panels::footprints(app, &[id], true).pop() else {
            continue;
        };
        // Closer to the edge than the margin only when it must, as Arrange.
        let spot = rs_orient::arrange::place_near(&fixed, &item, plate, &opts).or_else(|| {
            let edge = rs_orient::arrange::ArrangeOptions {
                margin_mm: 0.0,
                ..opts
            };
            rs_orient::arrange::place_near(&fixed, &item, plate, &edge)
        });
        let Some(spot) = spot else {
            no_room.push(
                app.scene
                    .object(id)
                    .map_or_else(String::new, |o| o.name.clone()),
            );
            continue;
        };
        let t = spot.translation;
        if t[0].hypot(t[1]) > 1e-6 {
            nudged += 1;
            let riders = holes.iter().filter(|(_, m)| *m == id).map(|(h, _)| *h);
            for obj in std::iter::once(id).chain(riders) {
                if let Some(p) = app.placements.get_mut(&obj) {
                    p.pos[0] += t[0];
                    p.pos[1] += t[1];
                }
                app.apply_placement(obj);
            }
        }
        fixed.push(rs_orient::arrange::ArrangeItem {
            points: item.points.iter().map(|&q| spot.apply(q)).collect(),
        });
    }
    if no_room.is_empty() {
        Ok(nudged)
    } else {
        Err(no_room)
    }
}

/// The plate whose area holds point `xy` (mm, from the live plate's
/// middle, as the plates are drawn), if any: none in the gaps between.
pub fn plate_under(app: &App, xy: [f64; 2]) -> Option<usize> {
    let half = [app.printer.size_x_mm / 2.0, app.printer.size_y_mm / 2.0];
    (0..app.plates.count()).find(|&i| {
        let [x, y] = crate::all_plates::offset(app, i);
        (xy[0] - x).abs() <= half[0] && (xy[1] - y).abs() <= half[1]
    })
}

/// The middle of the live plate's objects `ids`, plate XY.
fn middle(app: &App, ids: &[u64]) -> Option<[f64; 2]> {
    let mut b = rs_mesh::Aabb::EMPTY;
    for id in ids {
        if let Some(o) = app.scene.object(*id) {
            b = b.union(o.world_bounds());
        }
    }
    let c = b.center();
    (c.x.is_finite() && c.y.is_finite()).then_some([c.x, c.y])
}

/// Where the live plate's models `ids` would land if let go now: the plate
/// under their middle, or `None` between plates.
pub fn drop_target(app: &App, ids: &[u64]) -> Option<usize> {
    middle(app, ids).and_then(|m| plate_under(app, m))
}

/// The models (not their parts) among the dragged objects.
fn dragged_models(app: &App, from: &[(u64, Placement)]) -> Vec<u64> {
    from.iter()
        .map(|(id, _)| *id)
        .filter(|id| {
            !app.scene.attached.contains_key(id)
                && app
                    .scene
                    .object(*id)
                    .is_some_and(|o| o.kind == ObjectKind::Model)
        })
        .collect()
}

/// While objects `from` are dragged: the other plate they would land on if
/// let go now.
pub fn drop_target_of(app: &App, from: &[(u64, Placement)]) -> Option<usize> {
    drop_target(app, &dragged_models(app, from)).filter(|&i| i != app.plates.current)
}

/// A drag of models ended. `start`: each dragged object with its pose when
/// taken. Let go over the live plate, they stay. Over another plate, they
/// move there (one undo step with the drag, as [`move_models`]; with no
/// room there they go back). Between plates, they go back where they
/// started.
pub fn drop_dragged(app: &mut App, start: &[(u64, Placement)]) {
    app.plate_drop = None;
    if app.plates.count() < 2 {
        return;
    }
    let ids = dragged_models(app, start);
    let Some(&(first, from)) = start.iter().find(|(id, _)| ids.contains(id)) else {
        return;
    };
    let target = drop_target(app, &ids);
    if target == Some(app.plates.current) {
        return;
    }
    let now = app.placements.get(&first).map_or(from.pos, |p| p.pos);
    let moved = [now[0] - from.pos[0], now[1] - from.pos[1]];
    // Back as they were before the drag, its undo step gone: the move to
    // the other plate is the one step.
    if app.gesture.take().is_some() {
        app.take_back();
    } else {
        for (id, p) in start {
            app.placements.insert(*id, *p);
            app.apply_placement(*id);
        }
    }
    match target {
        Some(j) => {
            let [x, y] = crate::all_plates::offset(app, j);
            let _ = move_models(app, &ids, Dest::Plate(j), [moved[0] - x, moved[1] - y]);
        }
        None => {
            app.message = Some((
                tr("Dropped off the plates: put back where it was").to_owned(),
                false,
            ));
        }
    }
}

/// "Plate 2", or "Plate 2 · Rings" once it has a name.
pub fn label(app: &App, i: usize) -> String {
    let name = match app.plates.slots.get(i) {
        Some(Some(p)) => &p.scene.name,
        _ => &app.scene.name,
    };
    match name {
        Some(name) => crate::i18n::trf("Plate {} \u{b7} {}", &[&(i + 1), name]),
        None => crate::i18n::trf("Plate {}", &[&(i + 1)]),
    }
}

/// The plate after the live one, or a new one after the last.
pub fn next_dest(app: &App) -> Dest {
    match app.plates.current + 1 {
        n if n < app.plates.count() => Dest::Plate(n),
        _ => Dest::New,
    }
}

/// The "Move to plate" submenu's rows: every plate (the live one, where
/// the selection is, greyed) and a new plate.
pub fn move_menu(app: &mut App, ui: &mut egui::Ui) {
    use crate::menus::Item;
    let any = !selected_models(app).is_empty();
    let next = next_dest(app);
    let key = crate::keymap::key_text(
        &app.settings.prefs.shortcuts,
        crate::keymap::Action::MoveToNextPlate,
    );
    let mut chosen = None;
    for i in 0..app.plates.count() {
        let here = i == app.plates.current;
        let mut row = Item::new(label(app, i)).enabled(any && !here);
        if next == Dest::Plate(i) {
            row = row.key(key.clone());
        }
        if row.show(ui).clicked() {
            chosen = Some(Dest::Plate(i));
        }
    }
    crate::menus::separator(ui);
    let mut row = Item::new(tr("New plate")).enabled(any);
    if next == Dest::New {
        row = row.key(key);
    }
    if row.show(ui).clicked() {
        chosen = Some(Dest::New);
    }
    if let Some(dest) = chosen {
        ui.close();
        let _ = move_selection(app, dest);
    }
}

/// Lift the objects `ids` (and what is attached to them, and their
/// supports) out of the live plate.
fn take(app: &mut App, ids: &BTreeSet<u64>) -> Parked {
    let mut all: BTreeSet<u64> = ids.clone();
    // Holes cut out of these models go with them.
    let models: Vec<u64> = ids.iter().copied().collect();
    all.extend(
        crate::edit::free_holes_on(&app.scene, &models)
            .into_iter()
            .map(|(h, _)| h),
    );
    all.extend(
        app.scene
            .attached
            .iter()
            .filter(|(_, parent)| ids.contains(parent))
            .map(|(child, _)| *child),
    );
    let mut out = Parked::default();
    let keys: BTreeSet<String> = ids.iter().map(|&id| crate::supports::obj_key(id)).collect();
    let (mine, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut app.scene.supports)
        .into_iter()
        .partition(|s| s.object_id_tip.as_ref().is_some_and(|k| keys.contains(k)));
    app.scene.supports = rest;
    out.scene.supports = mine;
    for id in &all {
        if let Some(o) = app.scene.remove_object(*id) {
            out.scene.objects.push(o);
        }
        if let Some(p) = app.placements.remove(id) {
            out.placements.insert(*id, p);
        }
        if let Some(parent) = app.scene.attached.remove(id) {
            out.scene.attached.insert(*id, parent);
        }
        if let Some(r) = app.scene.rafts.remove(id) {
            out.scene.rafts.insert(*id, r);
        }
    }
    out
}

fn put(into: &mut Parked, from: Parked) {
    let next = from
        .scene
        .objects
        .iter()
        .map(|o| o.id + 1)
        .max()
        .unwrap_or(1);
    into.scene.reserve_ids_from(next);
    into.scene.objects.extend(from.scene.objects);
    into.scene.supports.extend(from.scene.supports);
    into.placements.extend(from.placements);
    into.scene.attached.extend(from.scene.attached);
    into.scene.rafts.extend(from.scene.rafts);
}

/// Add `from`'s objects to plate `i` (the live one or a parked one).
pub fn put_into(app: &mut App, i: usize, from: Parked) {
    if i == app.plates.current {
        put_live(app, from);
    } else if let Some(Some(p)) = app.plates.slots.get_mut(i) {
        let name = from.scene.name.clone();
        put(p, from);
        if p.scene.name.is_none() {
            p.scene.name = name;
        }
    }
}

/// `plate` as a new plate after the others (not made live).
pub fn push(app: &mut App, mut plate: Parked) {
    plate.scene.printer = app.scene.printer.clone();
    plate.scene.resin = app.scene.resin.clone();
    app.plates.slots.push(Some(plate));
}

/// What [`overflow`] did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Overflow {
    /// New plates made.
    pub added: usize,
    /// Models that fit on no plate at all (too big for the printer).
    pub too_big: usize,
    /// Models left where they were: [`MAX_OVERFLOW_PLATES`] new plates
    /// were made and they still had no place.
    pub left: usize,
}

/// After Arrange left models `unplaced` off the live plate: move them to
/// new plates, arranging each, until all have a place or
/// [`MAX_OVERFLOW_PLATES`] are made. Models that fit on no plate at all
/// (too big for the printer) come back to the live plate, which stays
/// live, as do those still without a place at the plate limit.
pub fn overflow(app: &mut App, unplaced: &[u64]) -> Overflow {
    let home = app.plates.current;
    let mut left: BTreeSet<u64> = unplaced.iter().copied().collect();
    let mut added = 0;
    while !left.is_empty() && added < MAX_OVERFLOW_PLATES {
        let moving = take(app, &left);
        add_quietly(app);
        added += 1;
        put_live(app, moving);
        let still: BTreeSet<u64> = crate::panels::arrange_live(app).into_iter().collect();
        if still.len() >= left.len() {
            // Nothing fitted even on an empty plate.
            let back = take(app, &left);
            let empty = app.plates.current;
            switch(app, home);
            put_live(app, back);
            app.plates.slots.remove(empty);
            return Overflow {
                added: added - 1,
                too_big: left.len(),
                left: 0,
            };
        }
        left = still;
    }
    switch(app, home);
    Overflow {
        added,
        too_big: 0,
        left: left.len(),
    }
}

/// Models outside the printer's plate, on every plate: how many.
pub fn outside_count(app: &App) -> usize {
    let v = crate::edit::build_volume(app);
    crate::edit::outside_plate(app).len()
        + app
            .plates
            .parked()
            .map(|(_, p)| crate::edit::outside(&p.scene, v).len())
            .sum::<usize>()
}

/// Move the models outside the printer's plate, on every plate, onto new
/// plates (one undo step); the live plate stays live. Returns the models
/// moved, and what [`overflow`] did, summed over the plates.
pub fn move_outside(app: &mut App) -> (usize, Overflow) {
    app.checkpoint();
    let home = app.plates.current;
    let mut moved = 0;
    let mut all = Overflow::default();
    for i in 0..app.plates.count() {
        let ids = if i == home {
            crate::edit::outside_plate(app)
        } else {
            let v = crate::edit::build_volume(app);
            match &app.plates.slots[i] {
                Some(p) => crate::edit::outside(&p.scene, v),
                None => Vec::new(),
            }
        };
        if ids.is_empty() {
            continue;
        }
        switch(app, i);
        let o = overflow(app, &ids);
        moved += ids.len() - o.too_big - o.left;
        all.added += o.added;
        all.too_big += o.too_big;
        all.left += o.left;
    }
    switch(app, home);
    (moved, all)
}

/// Never make more than this many plates from one Arrange (another
/// Arrange makes more).
pub const MAX_OVERFLOW_PLATES: usize = 50;

fn put_live(app: &mut App, from: Parked) {
    let name = from.scene.name.clone();
    let mut live = park_live(app);
    put(&mut live, from);
    if live.scene.name.is_none() {
        live.scene.name = name;
    }
    app.scene = live.scene;
    app.placements = live.placements;
    app.changed();
}

/// The plate strip at the bottom of the 3-D view: one button per plate,
/// "+" for a new one; right-click a plate to move the selection there or
/// delete it.
pub fn strip(app: &mut App, ctx: &egui::Context) {
    app.strip_rect = None;
    let Some(view) = app.view_rect else { return };
    if app.scene.objects.is_empty() && app.plates.count() == 1 {
        return;
    }
    let mut action = None;
    // Centred in the view, but clear of the summary in its lower left
    // corner (sized from the strip's last frame), of the layer bar at its
    // right edge, and of the problems card in its lower right corner.
    // Left of the actual-size ruler too when there is room; else it rises
    // above the ruler if what stacks above it still fits under the view
    // cube, and as a last resort covers that passive line.
    let id = egui::Id::unique("plate strip");
    let width = ctx.memory(|m| m.area_rect(id)).map_or(200.0, |r| r.width());
    let end = app
        .problems
        .rect
        .map_or(crate::layer_bar::beside(app, view).right(), |card| {
            card.left()
        })
        .min(app.ruler_rect.map_or(f32::INFINITY, |r| r.left()))
        - 16.0;
    let left = (view.center().x - width / 2.0).min(end - width);
    let left = left.max(app.info_rect.map_or(view.left(), |r| r.right()) + 16.0);
    // Right of the cards in the lower left corner when there is room; else
    // they rise above the strip.
    let left = match app.left_cards.right_last() {
        Some(right) if right + 16.0 + width <= end => left.max(right + 16.0),
        _ => left,
    };
    let span = egui::Rangef::new(left, left + width);
    let low = view.bottom() - 8.0;
    let over_ruler = crate::layout::above(low, span, app.ruler_rect);
    let height = ctx.memory(|m| m.area_rect(id)).map_or(40.0, |r| r.height());
    let beside = crate::layer_bar::beside(app, view);
    let top = over_ruler - height - crate::layout::CARD_MARGIN;
    let bottom = if crate::problems::fits_under_cube(app, beside, span, top) {
        over_ruler
    } else {
        low
    };
    // Over the 3-D view, under menus and pop-ups.
    let shown = egui::Area::new(id)
        .order(egui::Order::Middle)
        .pivot(egui::Align2::LEFT_BOTTOM)
        // Shown at once in full, as the Objects list.
        .fade_in(false)
        .fixed_pos(egui::pos2(left, bottom))
        .show(ctx, |ui| {
            // Framed as the Objects list beside it: a window over the view.
            Surface::window(ui.style())
                .inner_margin(egui::Margin::symmetric(10, 6))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(Text::muted(tr("Plates")));
                        let has_selection = !app.selection().is_empty();
                        for i in 0..app.plates.count() {
                            let target = crate::rename::Target::Plate(i);
                            if crate::rename::field(ui, app, &target, 90.0) {
                                continue;
                            }
                            let live = i == app.plates.current;
                            let (models, name) = match &app.plates.slots[i] {
                                Some(p) => (p.models(), p.scene.name.clone()),
                                None => (
                                    app.scene
                                        .objects
                                        .iter()
                                        .filter(|o| o.kind == ObjectKind::Model)
                                        .count(),
                                    app.scene.name.clone(),
                                ),
                            };
                            let label = match name {
                                Some(name) => format!("{} \u{b7} {name}", i + 1),
                                None => format!("{}", i + 1),
                            };
                            let r = segmented::toggle(ui, live, &label).on_hover_text(
                                crate::i18n::trf(
                                    "Plate {}: {} model(s). Right-click for more.",
                                    &[&(i + 1), &models],
                                ),
                            );
                            let r = crate::ui_kit::audit::not_a_setting(
                                r,
                                "a tab: which plate is shown",
                            );
                            if r.clicked() {
                                action = Some(Action::Switch(i));
                            }
                            if r.double_clicked() {
                                action = Some(Action::Rename(i));
                            }
                            crate::menus::context_menu(&r, |ui| {
                                use crate::menus::Item;
                                if Item::new(tr("Rename this plate")).show(ui).clicked() {
                                    action = Some(Action::Rename(i));
                                    ui.close();
                                }
                                if Item::new(tr("Move the selection here"))
                                    .enabled(has_selection && !live)
                                    .show(ui)
                                    .clicked()
                                {
                                    action = Some(Action::MoveTo(i));
                                }
                                if Item::new(tr("Delete this plate"))
                                    .enabled(app.plates.count() > 1)
                                    .show(ui)
                                    .clicked()
                                {
                                    action = Some(Action::Delete(i));
                                }
                            });
                        }
                        if Button::icon_only(Icon::Add)
                            .look(Look::Plain)
                            .show(ui)
                            .accessible_name(tr("New plate"))
                            .on_hover_text(tr("New plate"))
                            .clicked()
                        {
                            action = Some(Action::Add);
                        }
                    });
                });
        });
    app.strip_rect = Some(shown.response.rect);
    match action {
        Some(Action::Switch(i)) => crate::all_plates::activate(app, i),
        Some(Action::Add) => {
            add(app);
        }
        Some(Action::MoveTo(t)) => {
            let _ = move_selection(app, Dest::Plate(t));
        }
        Some(Action::Delete(i)) => delete(app, i),
        Some(Action::Rename(i)) => crate::rename::start(app, crate::rename::Target::Plate(i)),
        None => {}
    }
}

enum Action {
    Switch(usize),
    Add,
    MoveTo(usize),
    Delete(usize),
    Rename(usize),
}

/// Slicing every plate in turn into its own print file.
pub struct ExportRun {
    dir: std::path::PathBuf,
    home: usize,
    next: usize,
    slicing: bool,
    written: Vec<std::path::PathBuf>,
    failed: Vec<String>,
}

/// Start writing one `.goo` per plate with models into `dir`, named after
/// the plate's first model and its number (never over an existing file).
pub fn export_all(app: &mut App, dir: std::path::PathBuf) {
    if app.plate_export.is_some() {
        return;
    }
    app.plate_export = Some(ExportRun {
        dir,
        home: app.plates.current,
        next: 0,
        slicing: false,
        written: Vec::new(),
        failed: Vec::new(),
    });
}

/// "Exporting plate 2 of 3", while that runs.
pub fn export_status(app: &App) -> Option<String> {
    app.plate_export.as_ref().map(|r| {
        crate::i18n::trf(
            "Exporting plate {} of {}",
            &[&(r.next + 1), &app.plates.count()],
        )
    })
}

/// Advance the plate export. Call every frame.
pub fn poll_export(app: &mut App, ctx: &egui::Context) {
    let Some(mut run) = app.plate_export.take() else {
        return;
    };
    ctx.request_repaint_after(std::time::Duration::from_millis(50));
    if app.slice_job.is_some() {
        app.plate_export = Some(run);
        return;
    }
    if run.slicing {
        let plate = run.next + 1;
        match app.sliced.as_ref().filter(|s| s.version == app.version) {
            Some(s) => {
                let name = format!(
                    "{}-plate{plate}.{}",
                    crate::panels::print_stem(app),
                    crate::print_files::ending(&app.printer)
                );
                let path = crate::batch::free_path(&run.dir, &name);
                match crate::print_files::write(&app.printer, &path, &s.goo, &|_| {}) {
                    Ok(()) => run.written.push(path),
                    Err(e) => run.failed.push(format!("plate {plate}: {e}")),
                }
            }
            None => run.failed.push(format!(
                "plate {plate}: {}",
                app.message
                    .as_ref()
                    .map_or("slicing gave no result", |m| m.0.as_str())
            )),
        }
        run.next += 1;
        run.slicing = false;
    }
    while run.next < app.plates.count() {
        switch(app, run.next);
        let has_model = app
            .scene
            .objects
            .iter()
            .any(|o| o.kind == ObjectKind::Model && o.visible);
        if has_model {
            // A plate kept sliced as it is needs no new slice.
            let fresh = app
                .sliced
                .as_ref()
                .is_some_and(|s| s.version == app.version);
            match if fresh {
                Ok(())
            } else {
                crate::panels::start_slice(app, ctx)
            } {
                Ok(()) => {
                    run.slicing = true;
                    app.plate_export = Some(run);
                    return;
                }
                Err(why) => run.failed.push(format!("plate {}: {why}", run.next + 1)),
            }
        }
        run.next += 1;
    }
    switch(app, run.home);
    let mut text = crate::i18n::trf(
        "Exported {} plate(s) to {}",
        &[&run.written.len(), &run.dir.display()],
    );
    if !run.failed.is_empty() {
        text.push_str(&crate::i18n::trf("; failed: {}", &[&run.failed.join("; ")]));
    }
    if let Some(last) = run.written.last() {
        crate::external::note_export(app, last);
    }
    app.message = Some((text, !run.failed.is_empty()));
}
