//! Project tabs, like a browser's across the top of the window: each tab
//! is a whole project (its plates, models, supports, slices, undo steps,
//! the file it is saved in and whether it has unsaved changes). The open
//! tab's project lives in the app's own fields, as it always has; the
//! others are parked here and traded in when their tab is chosen, so
//! nothing else in the app needs to know about tabs.

use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::Arc;

use eframe::egui::{self, Key, KeyboardShortcut, Modifiers};
use rs_core::{PrinterProfile, ResinProfile};
use rs_mesh::Mesh;
use rs_scene::Scene;

use crate::app::{App, Placement, Screen};
use crate::i18n::{tr, trf};
use crate::jobs::Job;
use crate::slicing::{SliceJobOutput, Sliced};
use crate::ui_kit::tokens::color;
use crate::ui_kit::tokens::radius;
use crate::ui_kit::{Button, TextField};

/// The most tabs open at once.
pub const MAX_TABS: usize = 8;

macro_rules! project {
    ($($field:ident: $ty:ty,)*) => {
        /// Everything that belongs to one project, parked while another
        /// tab is open.
        #[derive(Default)]
        pub struct Project {
            $(pub $field: $ty,)*
            /// The view of its plate.
            pub camera: Option<crate::viewport::Camera>,
            /// The printer and resin it was last open with: a tab opened
            /// with others slices again.
            pub profiles: Option<(PrinterProfile, ResinProfile)>,
        }

        impl Project {
            /// Trade this project for the app's live one.
            fn trade(&mut self, app: &mut App) {
                $(std::mem::swap(&mut self.$field, &mut app.$field);)*
            }
        }
    };
}

project! {
    scene: Scene,
    placements: HashMap<u64, Placement>,
    imported: HashMap<u64, Placement>,
    selected: Option<u64>,
    extra_selected: BTreeSet<u64>,
    measure: Vec<rs_mesh::Vec3>,
    mesh_reports: HashMap<u64, (Arc<Mesh>, rs_mesh::MeshReport)>,
    screen: Screen,
    attach_from: Option<crate::attach::From>,
    version: u64,
    inputs_seen: Option<crate::app::InputsSeen>,
    saved_version: Option<u64>,
    gesture: Option<crate::app::Gesture>,
    import_job: Option<Job<crate::import::Batch>>,
    import_queue: Vec<PathBuf>,
    import_outcomes: crate::import::Outcomes,
    slice_job: Option<Job<SliceJobOutput>>,
    slice_for: u64,
    slice_failed: Option<u64>,
    slice_cancelled: Option<u64>,
    earlier_slices: Vec<Sliced>,
    kept_slices: Vec<crate::plates::KeptSlice>,
    sliced: Option<Sliced>,
    layer: usize,
    section_pixels: crate::pixel_layer::SectionPixels,
    plates: crate::plates::Plates,
    sim_parts: Option<crate::simulator::Parts>,
    plate_export: Option<crate::plates::ExportRun>,
    last_export: Option<PathBuf>,
    hollow: crate::panels::HollowUi,
    supports: crate::supports::SupportUi,
    model_ops: crate::model_ops::ModelOpsUi,
    low_detail: crate::low_detail::LowDetailUi,
    orient: crate::panels::OrientUi,
    work_job: Option<Job<crate::panels::WorkResult>>,
    project_path: Option<PathBuf>,
    project_lite: bool,
    version_offer: Option<crate::versions::Offer>,
    undo: Vec<crate::app::Snapshot>,
    redo: Vec<crate::app::Snapshot>,
    wires: crate::view_tools::Wires,
    watch: crate::watch::Watch,
    overlaps: crate::edit::Overlaps,
    support_reach: crate::edit::SupportReach,
    magic: Option<crate::magic::Magic>,
    prepared_note: Option<(u64, String, bool)>,
    clip: crate::app::Clip,
    plate_warnings: Vec<String>,
    playing: Option<std::time::Instant>,
    play_paused: bool,
}

/// One tab.
pub struct Tab {
    /// Stays with the tab while it is moved.
    pub id: u64,
    /// The name the user gave it, if any.
    pub name: Option<String>,
    /// "Project 2" until it has a name or a file.
    pub number: usize,
    /// Its project while another tab is open.
    parked: Option<Box<Project>>,
}

/// The open tabs.
pub struct Tabs {
    pub list: Vec<Tab>,
    /// The open tab's place in `list`.
    pub current: usize,
    next_id: u64,
    /// A tab's name being typed: its id, the text, and whether the field
    /// still has to take the keyboard.
    pub renaming: Option<(u64, String, bool)>,
    /// The tab whose unsaved changes are asked about before it closes.
    pub asking_close: Option<u64>,
    /// Save was chosen there: close the tab once it is saved.
    close_after_save: Option<u64>,
}

impl Default for Tabs {
    fn default() -> Self {
        Self {
            list: vec![Tab {
                id: 1,
                name: None,
                number: 1,
                parked: None,
            }],
            current: 0,
            next_id: 2,
            renaming: None,
            asking_close: None,
            close_after_save: None,
        }
    }
}

impl Tabs {
    pub fn count(&self) -> usize {
        self.list.len()
    }

    /// The place of the tab with `id`.
    pub fn index_of(&self, id: u64) -> Option<usize> {
        self.list.iter().position(|t| t.id == id)
    }

    pub fn full(&self) -> bool {
        self.list.len() >= MAX_TABS
    }
}

/// The parts of a tab's project its name and state come from.
fn facts(app: &App, i: usize) -> Option<(Option<&PathBuf>, bool)> {
    let tab = app.tabs.list.get(i)?;
    Some(if i == app.tabs.current {
        (app.project_path.as_ref(), crate::quit::unsaved(app))
    } else {
        let p = tab.parked.as_deref()?;
        (
            p.project_path.as_ref(),
            crate::quit::unsaved_parts(
                p.version,
                p.saved_version,
                p.scene.objects.is_empty(),
                p.project_path.is_some(),
                p.plates.count(),
            ),
        )
    })
}

/// What tab `i` is called: the name given it, else its project file's,
/// else "Project N".
pub fn name(app: &App, i: usize) -> String {
    let Some(tab) = app.tabs.list.get(i) else {
        return String::new();
    };
    if let Some(n) = &tab.name {
        return n.clone();
    }
    facts(app, i)
        .and_then(|(path, _)| path?.file_stem().map(|s| s.to_string_lossy().into_owned()))
        .unwrap_or_else(|| trf("Project {}", &[&tab.number]))
}

/// Whether tab `i` has changes not saved in a project.
pub fn unsaved(app: &App, i: usize) -> bool {
    facts(app, i).is_some_and(|(_, u)| u)
}

/// Whether tab `i` is an untouched new project.
pub fn is_empty(app: &App, i: usize) -> bool {
    if i == app.tabs.current {
        return app.scene.objects.is_empty()
            && app.plates.count() == 1
            && app.project_path.is_none();
    }
    app.tabs.list[i].parked.as_deref().is_some_and(|p| {
        p.scene.objects.is_empty() && p.plates.count() == 1 && p.project_path.is_none()
    })
}

/// Make tab `to` the open one, without the tidying a person's switch does
/// (for looking into every tab and back).
fn trade_to(app: &mut App, to: usize) {
    let from = app.tabs.current;
    if to == from || to >= app.tabs.list.len() {
        return;
    }
    let mut p = app.tabs.list[to].parked.take().unwrap_or_default();
    p.trade(app);
    // The settings of the tab switched to are as they are: no undo step.
    app.settings_seen = None;
    if let Some(vp) = &mut app.viewport {
        let parked = p.camera.take();
        p.camera = Some(vp.camera);
        if let Some(c) = parked {
            vp.camera = c;
        }
    }
    let theirs = p.profiles.take();
    p.profiles = Some((app.printer.clone(), app.resin.clone()));
    app.tabs.list[from].parked = Some(p);
    app.tabs.current = to;
    if theirs.is_some_and(|(printer, resin)| printer != app.printer || resin != app.resin) {
        // Opened with another printer or resin since: slice it again.
        app.scene.set_printer(app.printer.name.clone());
        app.scene.set_resin(app.resin.header_name());
        app.sliced = None;
        app.changed();
    }
}

/// Run `f` with each tab open in turn (its place given), then open the
/// tab that was.
pub fn with_each(app: &mut App, mut f: impl FnMut(&mut App, usize)) {
    let back = app.tabs.current;
    for i in 0..app.tabs.list.len() {
        trade_to(app, i);
        f(app, i);
    }
    trade_to(app, back);
}

/// Open tab `i` as a person does: what was being dragged or typed stops.
pub fn switch(app: &mut App, i: usize) {
    if i == app.tabs.current || i >= app.tabs.list.len() || crate::file_window::is_open() {
        return;
    }
    let fresh = app.tabs.list[i]
        .parked
        .as_deref()
        .is_none_or(|p| p.camera.is_none());
    app.end_gestures();
    trade_to(app, i);
    if fresh {
        app.home_view();
    }
}

/// A new, empty tab after the others, opened. Says no (with a message)
/// when [`MAX_TABS`] are open.
pub fn new_tab(app: &mut App) -> bool {
    if app.tabs.full() {
        app.message = Some((
            trf(
                "{} tabs are open, the most there can be: close one first",
                &[&MAX_TABS],
            ),
            true,
        ));
        return false;
    }
    let id = app.tabs.next_id;
    app.tabs.next_id += 1;
    // The lowest number no open tab holds, named or not, so a new tab
    // beside a renamed "Project 1" is not one too.
    let number = (1..)
        .find(|n| !app.tabs.list.iter().any(|t| t.number == *n))
        .unwrap_or(1);
    let mut project = Box::<Project>::default();
    project.profiles = Some((app.printer.clone(), app.resin.clone()));
    app.tabs.list.push(Tab {
        id,
        name: None,
        number,
        parked: Some(project),
    });
    let i = app.tabs.list.len() - 1;
    app.end_gestures();
    trade_to(app, i);
    start_project(app);
    true
}

/// The open tab's new, empty project: the settings the app remembers, the
/// printer and resin in use, a version no other tab's plate had (versions
/// are given out app-wide), and the home view.
fn start_project(app: &mut App) {
    crate::settings_ui::apply_remembered(app);
    app.scene.set_printer(app.printer.name.clone());
    app.scene.set_resin(app.resin.header_name());
    app.changed();
    app.saved_version = None;
    app.home_view();
}

/// Close tab `i`, asking first when it has unsaved changes.
pub fn close(app: &mut App, i: usize) {
    if i >= app.tabs.list.len() {
        return;
    }
    if unsaved(app, i) {
        app.tabs.asking_close = Some(app.tabs.list[i].id);
        return;
    }
    close_now(app, i);
}

/// Close tab `i`, dropping its unsaved changes. The last tab is replaced
/// by an empty one.
pub fn close_now(app: &mut App, i: usize) {
    let n = app.tabs.list.len();
    if i >= n {
        return;
    }
    if n == 1 {
        if let Some(j) = &app.slice_job {
            j.cancel();
        }
        let tab = Tab {
            id: app.tabs.next_id,
            name: None,
            number: 1,
            parked: None,
        };
        app.tabs.next_id += 1;
        // An empty project traded in, the old one dropped.
        let mut old = Box::<Project>::default();
        old.trade(app);
        app.tabs.list = vec![tab];
        app.tabs.current = 0;
        app.end_gestures();
        start_project(app);
        return;
    }
    if i == app.tabs.current {
        // The tab on its right, or on its left for the last.
        switch(app, if i + 1 < n { i + 1 } else { i - 1 });
    }
    let tab = app.tabs.list.remove(i);
    if app.tabs.current > i {
        app.tabs.current -= 1;
    }
    if let Some(j) = tab.parked.as_ref().and_then(|p| p.slice_job.as_ref()) {
        j.cancel();
    }
}

/// Give tab `i` a name; an empty one gives it back its file's.
pub fn rename(app: &mut App, i: usize, text: &str) {
    if let Some(t) = app.tabs.list.get_mut(i) {
        let text = text.trim();
        t.name = (!text.is_empty()).then(|| text.to_string());
    }
}

/// Move tab `from` to place `to`; it stays open if it was.
pub fn move_tab(app: &mut App, from: usize, to: usize) {
    let n = app.tabs.list.len();
    if from >= n || to >= n || from == to {
        return;
    }
    let open = app.tabs.list[app.tabs.current].id;
    let tab = app.tabs.list.remove(from);
    app.tabs.list.insert(to, tab);
    app.tabs.current = app.tabs.index_of(open).unwrap_or(0);
}

/// Keys: new and close tab (the keyboard shortcuts window sets them),
/// Ctrl+Tab and Ctrl+Shift+Tab (or Cmd+Shift+] and [) for the next and
/// previous tab, Ctrl+1–8 for a tab and Ctrl+9 for the last.
pub fn shortcuts(app: &mut App, ctx: &egui::Context) {
    let n = app.tabs.list.len();
    let cur = app.tabs.current;
    let hit =
        |m: Modifiers, k: Key| ctx.input_mut(|i| i.consume_shortcut(&KeyboardShortcut::new(m, k)));
    let ctrl = Modifiers::CTRL;
    if hit(ctrl | Modifiers::SHIFT, Key::Tab)
        || hit(Modifiers::COMMAND | Modifiers::SHIFT, Key::OpenBracket)
    {
        switch(app, (cur + n - 1) % n);
    } else if hit(ctrl, Key::Tab) || hit(Modifiers::COMMAND | Modifiers::SHIFT, Key::CloseBracket) {
        switch(app, (cur + 1) % n);
    }
    // Control and a number: on a Mac, Cmd and a number are taken.
    if cfg!(target_os = "macos") {
        let keys = [
            Key::Num1,
            Key::Num2,
            Key::Num3,
            Key::Num4,
            Key::Num5,
            Key::Num6,
            Key::Num7,
            Key::Num8,
            Key::Num9,
        ];
        for (k, key) in keys.into_iter().enumerate() {
            if hit(ctrl, key) {
                switch(app, if k == 8 { n - 1 } else { k });
            }
        }
    }
}

/// A pill of the title bar (the app's name, a tab, the +): its height,
/// 4 pt clear of the bar's top and of its foot, where the panels start.
pub const PILL_H: f32 = crate::app::TITLE_BAR_HEIGHT - 8.0;
/// From a pill's edge to its words.
pub const PILL_PAD: f32 = 10.0;
/// A pill's corner: the brand's control corner, as every button's.
pub const PILL_RADIUS: u8 = radius::CONTROL;

/// [`PILL_H`], or less in a bar that is lower than the title bar.
pub fn pill_height(ui: &egui::Ui) -> f32 {
    PILL_H.min(ui.available_height()).max(18.0)
}

/// The ground of a title-bar pill that has no fill at rest (the app's
/// name, the +): the hover fill under the pointer or while its menu is
/// `open`, a deeper one while pressed.
pub fn paint_pill(ui: &egui::Ui, rect: egui::Rect, resp: &egui::Response, open: bool) {
    let fill = if resp.is_pointer_button_down_on() {
        ui.visuals().widgets.active.weak_bg_fill
    } else if open || resp.hovered() {
        color::button_hover()
    } else {
        return;
    };
    ui.painter().rect_filled(rect, PILL_RADIUS, fill);
}

/// The tabs in the title bar, after the menus: each tab's name (double-
/// click renames it, a drag moves it, its × closes it, a right-click has
/// both) and the + that opens a new one.
pub fn bar(app: &mut App, ui: &mut egui::Ui) {
    let n = app.tabs.list.len();
    let h = pill_height(ui);
    let plus_w = h;
    // Room kept free on the right for dragging the window.
    let room = ui.available_width() - plus_w - 48.0;
    // As wide as there is room for, up to a name's worth.
    let w = (room / n as f32 - 2.0).clamp(48.0, 200.0);
    let mut act = None;
    let mut rects = Vec::with_capacity(n);
    for i in 0..n {
        let (rect, a) = tab(app, ui, i, egui::vec2(w, h));
        rects.push(rect);
        act = act.or(a);
    }
    // Dropping a dragged tab between others moves it there.
    if let Some((from, x)) = dragged(ui, app) {
        // Its place: after every other tab whose middle the pointer passed.
        let to = rects
            .iter()
            .enumerate()
            .filter(|&(j, r)| j != from && r.center().x < x)
            .count();
        if to != from {
            act = Some(Act::Move(from, to));
        }
    }
    let hint = if app.tabs.full() {
        trf("{} tabs are open, the most there can be", &[&MAX_TABS]).into()
    } else {
        crate::keymap::with_key(
            &app.settings.prefs.shortcuts,
            tr("New tab"),
            crate::keymap::Action::NewTab,
        )
    };
    let plus = plus_button(ui, egui::vec2(plus_w, h), !app.tabs.full(), hint);
    if plus.clicked() {
        act = Some(Act::New);
    }
    match act {
        Some(Act::Open(i)) => switch(app, i),
        Some(Act::Close(i)) => close(app, i),
        Some(Act::Rename(i)) => {
            app.tabs.renaming = Some((app.tabs.list[i].id, name(app, i), true));
        }
        Some(Act::Move(from, to)) => move_tab(app, from, to),
        Some(Act::New) => {
            new_tab(app);
        }
        None => {}
    }
}

enum Act {
    Open(usize),
    Close(usize),
    Rename(usize),
    Move(usize, usize),
    New,
}

/// The tab being dragged and the pointer's x, while a drag goes on.
fn dragged(ui: &egui::Ui, app: &App) -> Option<(usize, f32)> {
    let id = ui.ctx().dragged_id()?;
    let i = app
        .tabs
        .list
        .iter()
        .position(|t| egui::Id::unique(("project_tab", t.id)) == id)?;
    Some((i, ui.ctx().pointer_interact_pos()?.x))
}

/// One tab; its rectangle and what was done to it.
fn tab(app: &mut App, ui: &mut egui::Ui, i: usize, size: egui::Vec2) -> (egui::Rect, Option<Act>) {
    let id = app.tabs.list[i].id;
    let open = i == app.tabs.current;
    let label = name(app, i);
    let changed = unsaved(app, i);
    // Being renamed: a field in its place.
    if let Some((rid, text, focus)) = app.tabs.renaming.as_mut()
        && *rid == id
    {
        let r = TextField::new(text)
            .size(size)
            .show(ui)
            .accessible_name(tr("Tab name"));
        if std::mem::take(focus) {
            r.request_focus();
        }
        if r.lost_focus() {
            let escape = ui.input(|k| k.key_pressed(Key::Escape));
            let text = std::mem::take(text);
            app.tabs.renaming = None;
            if !escape {
                rename(app, i, &text);
            }
        }
        return (r.rect, None);
    }
    let (_, rect) = ui.allocate_space(size);
    let resp = ui.interact(
        rect,
        egui::Id::unique(("project_tab", id)),
        egui::Sense::click_and_drag(),
    );
    let shown = if changed {
        format!("{label} •")
    } else {
        label.clone()
    };
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Tab, true, open, &shown));
    let hovered = resp.hovered() || resp.dragged();
    let fill = if open {
        color::panel()
    } else if hovered {
        color::button_hover()
    } else {
        // Closed tabs are words on the bar, as the app's name is; the
        // pointer brings up the same pill.
        egui::Color32::TRANSPARENT
    };
    let painter = ui.painter();
    painter.rect_filled(rect, PILL_RADIUS, fill);
    if open {
        painter.rect_stroke(
            rect,
            PILL_RADIUS,
            egui::Stroke::new(1.0, color::hairline()),
            egui::StrokeKind::Inside,
        );
    }
    // The × on the open tab and the one under the pointer.
    let x_size = 16.0;
    let x_rect = egui::Rect::from_center_size(
        egui::pos2(rect.right() - 6.0 - x_size / 2.0, rect.center().y),
        egui::vec2(x_size, x_size),
    );
    let mut act = None;
    let show_x = open || hovered;
    let text_right = if show_x {
        x_rect.left() - 4.0
    } else {
        rect.right() - PILL_PAD
    };
    let color = if open { color::text() } else { color::muted() };
    let galley = painter.layout(
        shown.clone(),
        egui::TextStyle::Body.resolve(ui.style()),
        color,
        f32::INFINITY,
    );
    let text_rect = egui::Rect::from_min_max(
        egui::pos2(rect.left() + PILL_PAD, rect.top()),
        egui::pos2(text_right, rect.bottom()),
    );
    painter.with_clip_rect(text_rect).galley(
        egui::pos2(text_rect.left(), rect.center().y - galley.size().y / 2.0),
        galley,
        color,
    );
    if show_x {
        let x = ui.interact(
            x_rect,
            egui::Id::unique(("project_tab_close", id)),
            egui::Sense::click(),
        );
        x.widget_info(|| {
            egui::WidgetInfo::labeled(egui::Role::Button, true, trf("Close {}", &[&label]))
        });
        if x.hovered() {
            painter.rect_filled(
                x_rect,
                egui::CornerRadius::from(radius::BADGE),
                color::button_hover(),
            );
        }
        let c = x_rect.center();
        let d = 3.5;
        let stroke = egui::Stroke::new(1.3, color);
        painter.line_segment([c + egui::vec2(-d, -d), c + egui::vec2(d, d)], stroke);
        painter.line_segment([c + egui::vec2(-d, d), c + egui::vec2(d, -d)], stroke);
        if x.clicked() {
            act = Some(Act::Close(i));
        }
        x.on_hover_text(tr("Close tab"));
    }
    if act.is_none() {
        if resp.double_clicked() {
            act = Some(Act::Rename(i));
        } else if resp.clicked() {
            act = Some(Act::Open(i));
        } else if resp.middle_clicked() {
            act = Some(Act::Close(i));
        }
    }
    crate::menus::context_menu(&resp, |ui| {
        if crate::menus::item(ui, "Rename tab").clicked() {
            act = Some(Act::Rename(i));
        }
        if crate::menus::Item::new(tr("Close tab"))
            .key(crate::keymap::key_text(
                &app.settings.prefs.shortcuts,
                crate::keymap::Action::CloseTab,
            ))
            .show(ui)
            .clicked()
        {
            act = Some(Act::Close(i));
        }
    });
    let path = facts(app, i).and_then(|(p, _)| p.cloned());
    let mut hint = path.map_or_else(
        || tr("Not saved yet").to_string(),
        |p| p.display().to_string(),
    );
    if changed {
        hint.push('\n');
        hint.push_str(tr("Has changes that are not saved"));
    }
    hint.push('\n');
    hint.push_str(tr("Double-click to rename, drag to move"));
    resp.on_hover_text(format!("{label}\n{hint}"));
    (rect, act)
}

/// The + after the tabs.
fn plus_button(
    ui: &mut egui::Ui,
    size: egui::Vec2,
    enabled: bool,
    hint: egui::WidgetText,
) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(
        size,
        if enabled {
            egui::Sense::click()
        } else {
            egui::Sense::hover()
        },
    );
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, tr("New tab")));
    let color = if enabled {
        color::text()
    } else {
        color::muted()
    };
    if enabled {
        paint_pill(ui, rect, &resp, false);
    }
    let c = rect.center();
    let d = 5.0;
    let stroke = egui::Stroke::new(1.4, color);
    ui.painter()
        .line_segment([c - egui::vec2(d, 0.0), c + egui::vec2(d, 0.0)], stroke);
    ui.painter()
        .line_segment([c - egui::vec2(0.0, d), c + egui::vec2(0.0, d)], stroke);
    resp.on_hover_text(hint)
}

/// Each frame: the question before a tab with unsaved changes closes, and
/// closing it once the save asked for there is done.
pub fn frame(app: &mut App, ctx: &egui::Context) {
    if let Some(id) = app.tabs.close_after_save
        && !crate::file_window::is_open()
    {
        app.tabs.close_after_save = None;
        if let Some(i) = app.tabs.index_of(id) {
            if unsaved(app, i) {
                // The save was cancelled or failed (its message says why).
                app.tabs.asking_close = Some(id);
            } else {
                close_now(app, i);
            }
        }
    }
    let Some(id) = app.tabs.asking_close else {
        return;
    };
    let Some(i) = app.tabs.index_of(id) else {
        app.tabs.asking_close = None;
        return;
    };
    let label = name(app, i);
    let mut choice = None;
    egui::Window::new(tr("Save changes before closing the tab?"))
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        .show(ctx, |ui| {
            ui.label(trf(
                "{} has changes that are not saved in a project.",
                &[&label],
            ));
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if Button::new("Save project…").show(ui).clicked() {
                    choice = Some(0);
                }
                if Button::new("Don't save").show(ui).clicked() {
                    choice = Some(1);
                }
                if Button::new("Cancel").show(ui).clicked() {
                    choice = Some(2);
                }
            });
        });
    if ctx.input(|k| k.key_pressed(Key::Escape)) {
        choice = Some(2);
    }
    match choice {
        Some(0) => {
            app.tabs.asking_close = None;
            switch(app, i);
            app.tabs.close_after_save = Some(id);
            app.save_project(false);
        }
        Some(1) => {
            app.tabs.asking_close = None;
            close_now(app, i);
        }
        Some(_) => app.tabs.asking_close = None,
        None => {}
    }
}

/// What agents read of the tabs.
pub fn state(app: &App) -> serde_json::Value {
    let tabs: Vec<serde_json::Value> = (0..app.tabs.list.len())
        .map(|i| {
            let (path, changed) = facts(app, i).unwrap_or((None, false));
            serde_json::json!({
                "number": i + 1,
                "name": name(app, i),
                "open": i == app.tabs.current,
                "unsaved": changed,
                "project_file": path.map(|p| p.display().to_string()),
                "empty": is_empty(app, i),
            })
        })
        .collect();
    serde_json::json!({"open": app.tabs.current + 1, "most": MAX_TABS, "tabs": tabs})
}

/// What a tab leaves for a recovery copy or the next start.
pub struct Kept {
    /// The name given it, if any.
    pub name: Option<String>,
    pub plates: Vec<Scene>,
    pub project: Option<PathBuf>,
    /// Saved in `project` as it is.
    pub saved: bool,
}

/// Every tab with something on its plates, in order, and the place among
/// them of the open tab (or of the last one before it).
pub fn keep_all(app: &mut App) -> (Vec<Kept>, usize) {
    let open = app.tabs.current;
    let mut kept = Vec::new();
    let mut current = 0;
    with_each(app, |app, i| {
        let plates = app.all_plates();
        if plates.iter().all(|p| p.objects.is_empty()) {
            return;
        }
        if i <= open {
            current = kept.len();
        }
        kept.push(Kept {
            name: app.tabs.list[i].name.clone(),
            plates,
            project: app.project_path.clone(),
            saved: app.project_path.is_some() && app.saved_version == Some(app.version),
        });
    });
    (kept, current)
}

/// A number that changes whenever any tab's project does (or tabs open or
/// close), for autosave.
pub fn stamp(app: &App) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for (i, t) in app.tabs.list.iter().enumerate() {
        t.id.hash(&mut h);
        let v = if i == app.tabs.current {
            app.version
        } else {
            t.parked.as_deref().map_or(0, |p| p.version)
        };
        v.hash(&mut h);
    }
    h.finish()
}

/// Open kept projects again, each in a tab (the first in the open tab
/// while that is empty): `(name, file, is a copy)`. A copy is not the
/// user's project, so Save asks where to put it. Then the tab at
/// `current` among them is opened.
pub fn restore(app: &mut App, tabs: Vec<(Option<String>, PathBuf, bool)>, current: usize) {
    let mut opened = Vec::new();
    for (name, file, copy) in tabs {
        if (!opened.is_empty() || !is_empty(app, app.tabs.current)) && !new_tab(app) {
            break;
        }
        app.open_project(&file);
        if copy {
            app.project_path = None;
        }
        let i = app.tabs.current;
        app.tabs.list[i].name = name;
        opened.push(i);
    }
    if let Some(&i) = opened.get(current) {
        switch(app, i);
    }
}
