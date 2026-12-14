//! Application state and the main window layout: a title bar with the
//! menus and the project tabs, a left tool strip, the 3-D view, a right-hand
//! panel (the printer and resin, the Prepare → Preview steps and the step's
//! settings) and a thin status bar.

use crate::i18n::tr;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use eframe::egui::{self, Color32};
use rs_core::{PrinterProfile, ResinProfile};
use rs_mesh::{Bvh, Mat4, Mesh, Vec3};
use rs_scene::{ObjectKind, Scene};

use crate::icons::{self, Icon};
use crate::jobs::{Job, take_done};
use crate::layout;
use crate::printer_ui::PrinterUi;
use crate::slicing::{SliceJobOutput, Sliced};
use crate::theme;
use crate::ui_kit::segmented;
use crate::ui_kit::tokens::color;
use crate::ui_kit::tokens::motion;
use crate::ui_kit::tokens::radius;
use crate::ui_kit::tokens::size;
use crate::ui_kit::tokens::space;
use crate::ui_kit::tokens::text;
use crate::ui_kit::{Button, Keycap, StatusDot, Surface, Text, Tooltip};
use crate::viewport::{DrawItem, FrameSettings, Viewport};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Screen {
    Printer,
    /// Models and their supports.
    #[default]
    Prepare,
    /// The print as sliced: it slices on arrival, and exports.
    Preview,
}

/// The key that switches between Prepare and Preview, in the words the
/// menus and tooltips show as its key cap (⇥).
pub const TAB_KEY: &str = "Tab";

/// A window (one of egui's, with a title bar) or a menu or drop-down was
/// open over the main window last frame: Tab is then for its controls.
pub fn window_or_menu_open(ctx: &egui::Context) -> bool {
    if egui::Popup::is_any_open(ctx) {
        return true;
    }
    // egui names each window's title bar `__title_click` under the
    // window's own layer.
    let layers = ctx.memory(|m| m.areas().visible_layer_ids());
    layers.into_iter().any(|l| {
        l.order == egui::Order::Middle && ctx.read_response(l.id.with("__title_click")).is_some()
    })
}

/// Esc in a window with a search box (`query`, typed in the box `search`),
/// before the window draws: with something typed it clears that and puts
/// the cursor back in the box (egui takes it out on Esc), ready for more;
/// with nothing typed it closes the window (true). Not while a drop-down
/// is open: Esc closes that first.
pub fn search_window_escape(ctx: &egui::Context, query: &mut String, search: egui::Id) -> bool {
    if egui::Popup::is_any_open(ctx)
        || !ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
    {
        return false;
    }
    if query.is_empty() {
        return true;
    }
    query.clear();
    ctx.memory_mut(|m| m.request_focus(search));
    false
}

/// Say in the status line when AI assistants connect somewhere unusual,
/// or cannot connect at all, not only in the log.
pub fn report_agent_connection(app: &mut App) {
    use crate::agent::Listening;
    app.message = match &app.agent.listening {
        Listening::Short(_) => Some((
            tr("AI assistants connect through the temporary folder: the settings folder's path is too long").into(),
            false,
        )),
        Listening::Failed(why) => Some((
            crate::i18n::trf("AI assistants cannot connect: {}", &[why]),
            true,
        )),
        _ => return,
    };
}

/// The files given on the command line. Switches are left out: macOS and
/// Xcode pass their own, a name with a dash and often a value after it
/// (`-psn_0_1234`, `-NSDocumentRevisionsDebugMode YES`,
/// `-AppleInterfaceStyle Dark`). After `--` everything is a file.
fn launch_files(args: impl IntoIterator<Item = std::ffi::OsString>) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let mut args = args.into_iter().peekable();
    while let Some(a) = args.next() {
        let text = a.to_string_lossy();
        if text == "--" {
            files.extend(args.map(PathBuf::from));
            break;
        }
        if text.starts_with('-') && text.len() > 1 {
            // A `-psn_` process number stands alone; other switches take
            // the next word as their value, unless it is a switch too.
            let value_next = !text.starts_with("-psn_")
                && args
                    .peek()
                    .is_some_and(|n| !n.to_string_lossy().starts_with('-'));
            if value_next {
                args.next();
            }
            continue;
        }
        files.push(PathBuf::from(a));
    }
    files
}

/// The fixed camera views: menu label, key, yaw and pitch (degrees).
/// An ISO/IEC 7810 ID-1 card (a bank card), mm.
const SCALE_CARD_MM: [f64; 3] = [85.6, 53.98, 0.76];
/// Room between the models and the scale card, mm.
const SCALE_CARD_GAP_MM: f64 = 5.0;

fn scale_card_mesh() -> Arc<rs_mesh::Mesh> {
    static CARD: std::sync::OnceLock<Arc<rs_mesh::Mesh>> = std::sync::OnceLock::new();
    CARD.get_or_init(|| {
        let [x, y, z] = SCALE_CARD_MM;
        Arc::new(rs_mesh::cuboid(Vec3::ZERO, Vec3::new(x, y, z)))
    })
    .clone()
}

/// One press of Shift+Left/Right or Option+Up/Down turns the camera this far.
const TURN_DEG: f64 = 15.0;
/// One press of Cmd+arrow slides the view this many points.
const PAN_STEP: f64 = 40.0;

/// The views the number keys give: name, key, turn and tilt.
const VIEWS: &[(&str, egui::Key, f64, f64)] = &[
    ("Top", egui::Key::Num1, 0.0, 89.0),
    ("Bottom", egui::Key::Num2, 0.0, -89.0),
    ("Front", egui::Key::Num3, 0.0, 0.0),
    ("Back", egui::Key::Num4, 180.0, 0.0),
    ("Left", egui::Key::Num5, -90.0, 0.0),
    ("Right", egui::Key::Num6, 90.0, 0.0),
];

/// A strip button: what it does, its icon, name, shortcut key and tip.
type StripItem = (StripAction, Icon, &'static str, &'static str, &'static str);

/// What the strip's column gave back: the clicked button's action, where
/// Import and Library are (for the tour), and the buttons whose pop-outs
/// open from them.
#[derive(Default)]
struct StripColumn {
    clicked: Option<StripAction>,
    files: Option<egui::Rect>,
    /// Where the tools are (for the tour).
    tools: Option<egui::Rect>,
    more: Option<egui::Response>,
    settings: Option<egui::Response>,
}

/// What a left-strip button does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StripAction {
    Tool(Tool),
    Printer,
    Import,
    Library,
    Fit,
    /// Opens the pop-out of the tools used less often.
    More,
    /// Opens the settings list (pinned at the strip's bottom).
    Settings,
}

/// The tools in the strip's "More tools" pop-out: (tool, icon, name,
/// shortcut, what it does).
const MORE_TOOLS: [(Tool, Icon, &str, &str, &str); 3] = [
    (
        Tool::Mirror,
        Icon::Mirror,
        "Mirror",
        "M",
        "Then press X, Y or Z to mirror the selection",
    ),
    (
        Tool::Measure,
        Icon::Measure,
        "Measure",
        "",
        "Click two points",
    ),
    (
        Tool::DrainHole,
        Icon::DrainHole,
        "Drain hole",
        "",
        "Click on the model to add a drain hole",
    ),
];

/// The button that opens the pop-out holding control `name` (as shown,
/// or in English), for controls that are only on screen once it is open.
pub fn opened_by(name: &str) -> Option<&'static str> {
    let is = |n: &str| name.eq_ignore_ascii_case(n) || name == tr(n);
    if ["File", "Edit", "View", "Help"].into_iter().any(is) {
        return Some("OffGrid Slicer");
    }
    MORE_TOOLS
        .iter()
        .any(|m| {
            is(m.2) || is(&crate::i18n::trf("{} tool", &[&tr(m.2)])) || is(&format!("{} tool", m.2))
        })
        .then_some("More tools")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    Select,
    Move,
    Rotate,
    Scale,
    LayFlat,
    DrainHole,
    /// Hollow blocker: click where the model must stay solid.
    Blocker,
    AddSupport,
    RemoveSupport,
    SelectSupport,
    PaintSupport,
    Measure,
    Mirror,
    /// Attach a model onto another: two clicks.
    Attach,
    /// Stamp the Add shape or text window's shape onto a model: a click.
    Stamp,
}

/// Editable placement of an object: the
/// mesh is centred on `center`, scaled, rotated (Euler degrees, R = Rz·Ry·Rx),
/// moved to (x, y) and lifted so its lowest point is at `pos[2]`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Placement {
    pub center: [f64; 3],
    pub pos: [f64; 3],
    pub rot: [f64; 3],
    pub scale: [f64; 3],
}

impl Placement {
    pub fn for_mesh(mesh: &Mesh) -> Self {
        let c = mesh.bounds().center();
        Self {
            center: [c.x, c.y, c.z],
            pos: [0.0; 3],
            rot: [0.0; 3],
            scale: [1.0; 3],
        }
    }

    pub fn matrix(&self, mesh: &Mesh) -> Mat4 {
        rs_scene::placement_matrix(mesh, self.center, self.rot, self.scale, self.pos)
    }
}

impl From<Placement> for rs_scene::Placed {
    fn from(p: Placement) -> Self {
        Self {
            center: p.center,
            pos: p.pos,
            rot: p.rot,
            scale: p.scale,
        }
    }
}

impl From<rs_scene::Placed> for Placement {
    fn from(p: rs_scene::Placed) -> Self {
        Self {
            center: p.center,
            pos: p.pos,
            rot: p.rot,
            scale: p.scale,
        }
    }
}

/// Placements as a project keeps them.
fn placed(placements: &HashMap<u64, Placement>) -> BTreeMap<u64, rs_scene::Placed> {
    placements.iter().map(|(&id, &p)| (id, p.into())).collect()
}

/// Euler angles (degrees) of a rotation R = Rz(c)·Ry(b)·Rx(a).
pub fn euler_zyx_deg(r: &Mat4) -> [f64; 3] {
    let m = &r.0;
    let b = (-m[2][0]).clamp(-1.0, 1.0).asin();
    let (a, c) = if b.cos().abs() > 1e-9 {
        (m[2][1].atan2(m[2][2]), m[1][0].atan2(m[0][0]))
    } else {
        // Gimbal lock: put everything in a.
        ((-m[1][2]).atan2(m[1][1]), 0.0)
    };
    [a.to_degrees(), b.to_degrees(), c.to_degrees()]
}

pub fn rotation_zyx(rot_deg: [f64; 3]) -> Mat4 {
    Mat4::rotation(Vec3::new(0.0, 0.0, 1.0), rot_deg[2].to_radians())
        * Mat4::rotation(Vec3::new(0.0, 1.0, 0.0), rot_deg[1].to_radians())
        * Mat4::rotation(Vec3::new(1.0, 0.0, 0.0), rot_deg[0].to_radians())
}

#[derive(Clone)]
pub(crate) struct Snapshot {
    scene: Scene,
    placements: HashMap<u64, Placement>,
    selected: Option<u64>,
    extra_selected: BTreeSet<u64>,
    plates: crate::plates::Plates,
    /// The Prepare step's settings: what undo brings back besides the
    /// plates (see [`Settings`]).
    settings: Settings,
    /// The version of the plate it holds.
    stamp: Stamp,
}

/// Every Prepare setting undo brings back with the plate: the support,
/// raft and hollowing settings ([`PrepareSettings`], which P resets too)
/// and the panel's other choices, kept between launches ([`PanelPrefs`]).
/// A change to any of them, by any control, window or agent tool, is an
/// undo step of its own once it is made ([`App::note_settings`]).
#[derive(Clone, Debug)]
pub(crate) struct Settings {
    pub prepare: PrepareSettings,
    pub panel: PanelPrefs,
    /// How well the resin holds on supports, with the resin profile it is
    /// in (its identity): kept in the resin profile, but picked in the
    /// Supports panel beside the settings it changes, so undo brings it
    /// back with them (the rest of the resin profile it leaves as it is).
    /// Another resin profile taken is no step: undo leaves it as it is.
    pub resin_hold: (String, rs_core::SupportHold),
}

impl PartialEq for Settings {
    fn eq(&self, other: &Self) -> bool {
        self.prepare == other.prepare
            && self.panel == other.panel
            && (self.resin_hold.0 != other.resin_hold.0 || self.resin_hold.1 == other.resin_hold.1)
    }
}

impl Settings {
    pub(crate) fn of(app: &App) -> Self {
        Self {
            prepare: PrepareSettings::of(app),
            panel: PanelPrefs::of(app),
            resin_hold: (app.resin.identity(), app.resin.support_hold),
        }
    }

    fn put(&self, app: &mut App) {
        self.prepare.put(app);
        self.panel.put(app);
        if app.resin.identity() == self.resin_hold.0 {
            app.resin.support_hold = self.resin_hold.1;
        }
    }

    /// What changed from `self` to `now`, as the Edit menu names the step.
    fn change(&self, now: &Self) -> &'static str {
        if self.resin_hold.0 == now.resin_hold.0 && self.resin_hold.1 != now.resin_hold.1 {
            return "Change how the resin holds on supports";
        }
        let (a, b) = (&self.prepare, &now.prepare);
        if a.raft != b.raft {
            let mut size_only = a.raft.clone();
            size_only.size = b.raft.size;
            return if size_only == b.raft {
                "Raft thickness"
            } else {
                "Change the raft"
            };
        }
        if a.preset_in_use != b.preset_in_use {
            return "Change the support preset";
        }
        if a.supports != b.supports {
            return "Change the support settings";
        }
        if a.hollow != b.hollow {
            return "Change the hollowing";
        }
        if self.panel.arrange != now.panel.arrange {
            return "Change the arrange settings";
        }
        if self.panel.islands != now.panel.islands {
            return "Change the island check";
        }
        if self.panel.repair != now.panel.repair {
            return "Change the repair settings";
        }
        "Change the Prepare settings"
    }
}

/// The Prepare panel's choices kept between launches, beside the support,
/// raft and hollowing settings: arranging, the island check, plugs,
/// repair, and keeping hand-placed supports.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct PanelPrefs {
    arrange: (f64, bool),
    islands: (String, f64, bool),
    plug_gap_mm: f64,
    repair: crate::model_ops::RepairPrefs,
    keep_hand_placed: bool,
}

impl PanelPrefs {
    fn of(app: &App) -> Self {
        let p = &app.settings.prefs;
        Self {
            arrange: (p.arrange_spacing_mm, p.arrange_turn),
            islands: (
                p.island_precision.clone(),
                p.island_min_area_mm2,
                p.island_skip_supported,
            ),
            plug_gap_mm: p.plug_gap_mm,
            repair: p.repair.clone(),
            keep_hand_placed: app.supports.keep_hand_placed,
        }
    }

    fn put(&self, app: &mut App) {
        let p = &mut app.settings.prefs;
        (p.arrange_spacing_mm, p.arrange_turn) = self.arrange;
        (
            p.island_precision,
            p.island_min_area_mm2,
            p.island_skip_supported,
        ) = self.islands.clone();
        p.plug_gap_mm = self.plug_gap_mm;
        p.repair = self.repair.clone();
        app.supports.keep_hand_placed = self.keep_hand_placed;
    }
}

/// The Prepare settings as of the last undo step ([`App::note_settings`]).
#[derive(Clone)]
pub(crate) struct SettingsSeen {
    settings: Settings,
    /// The plate's version while they were so.
    stamp: Stamp,
    /// An undo step was just taken ([`App::checkpoint`]) for a change that
    /// may include a setting: it holds the settings before, so the setting
    /// changed with it is part of that step, not one of its own.
    covered: Option<usize>,
}

/// The Prepare step's settings that undo brings back with the plate, and
/// that P puts back to the recommended ones: the support preset's values
/// and which preset they came from, the raft of models without their own
/// (theirs are in the scene), and the hollowing settings.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct PrepareSettings {
    pub supports: crate::support_presets::Values,
    pub preset_in_use: Option<String>,
    pub raft: rs_scene::FoundationSettings,
    pub hollow: crate::panels::HollowPrefs,
}

impl PrepareSettings {
    /// The settings in `app` now.
    pub fn of(app: &App) -> Self {
        Self {
            supports: crate::support_presets::Values::of(&app.supports),
            preset_in_use: app.supports.preset_in_use.clone(),
            raft: app.supports.raft.clone(),
            hollow: crate::panels::HollowPrefs::of(&app.hollow),
        }
    }

    /// Put these settings into `app`.
    pub fn put(&self, app: &mut App) {
        self.supports.put(&mut app.supports);
        app.supports.preset_in_use = self.preset_in_use.clone();
        app.supports.raft = self.raft.clone();
        self.hollow.apply(&mut app.hollow);
    }
}

/// Which plate a version stands for. Undo and redo bring a version back
/// with the plate it was given to, so a
/// slice or a save of that plate counts again; but only while the printer,
/// resin and image settings, which undo leaves as they are, are as they
/// were then.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Stamp {
    version: u64,
    settings: u64,
}

impl Stamp {
    /// Whether the settings were the same at both.
    pub(crate) fn same_settings(self, other: Self) -> bool {
        self.settings == other.settings
    }
}

/// What the slicer reads besides the plate, as hashes: the printer, resin
/// and image settings, and the raft of models without their own. A plate
/// version stands for these as they were when it was given out
/// ([`App::note_slice_inputs`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct InputsSeen {
    settings: u64,
    raft: u64,
}

/// A hash of `v` as it prints with `{:?}` (every field, floats exactly),
/// made without building the text.
fn debug_hash(v: &impl std::fmt::Debug) -> u64 {
    use std::fmt::Write;
    use std::hash::Hasher;
    struct Feed(std::collections::hash_map::DefaultHasher);
    impl Write for Feed {
        fn write_str(&mut self, s: &str) -> std::fmt::Result {
            self.0.write(s.as_bytes());
            Ok(())
        }
    }
    let mut f = Feed(std::collections::hash_map::DefaultHasher::new());
    let _ = write!(f, "{v:?}");
    f.0.finish()
}

/// One undo step for changes over several frames (a drag, Prepare
/// everything), dropped at the end when nothing changed.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Gesture {
    undo_len: usize,
    version: u64,
}

pub struct App {
    pub viewport: Option<Viewport>,
    pub scene: Scene,
    pub placements: HashMap<u64, Placement>,
    /// Each model's placement as it was opened onto the plate, for Reset
    /// model. Models made another way (copies, projects) have none.
    pub imported: HashMap<u64, Placement>,
    /// The primary selected object (its settings show in the panels).
    pub selected: Option<u64>,
    /// Other selected objects.
    pub extra_selected: BTreeSet<u64>,
    pub clipboard: Vec<crate::edit::ClipItem>,
    pub paste_count: u32,
    /// The clipboard was cut, not copied: its first paste goes where the
    /// objects stood (on whichever plate is live), clear of the others.
    pub clip_cut: bool,
    /// Points picked with the measure tool (world mm).
    pub measure: Vec<Vec3>,
    /// Scale all three axes together in the Object panel.
    pub uniform_scale: bool,
    /// What the open right-click menu is for.
    pub context_target: Option<crate::context_menu::Target>,
    /// Edit › History is open.
    pub show_history: bool,
    pub add_shape: crate::add_shape::AddShapeUi,
    /// How many copies "Make copies" makes.
    pub copies: u32,
    /// Mesh checks by object, kept while the object's mesh is unchanged.
    pub(crate) mesh_reports: HashMap<u64, (Arc<Mesh>, rs_mesh::MeshReport)>,
    pub screen: Screen,
    pub tool: Tool,
    /// The first click of the attach tool.
    pub attach_from: Option<crate::attach::From>,
    /// File › Print journal.
    pub journal: crate::journal::Journal,
    pub printer: PrinterProfile,
    pub resin: ResinProfile,
    pub printer_ui: PrinterUi,
    /// Print settings window, preferences and autosave.
    pub settings: crate::settings_ui::SettingsUi,
    pub message: Option<(String, bool)>,
    /// The plate's version: a new one on every change that affects
    /// slicing, an earlier one again when undo or redo brings that plate
    /// back (see [`Stamp`]).
    pub version: u64,
    /// The last version given out: each change takes the next.
    last_version: u64,
    /// The slicer's other inputs when this plate's version was given out
    /// (each project tab its own), and a number that changes with the
    /// printer, resin and image settings.
    pub(crate) inputs_seen: Option<InputsSeen>,
    settings_epoch: u64,
    /// The drag in the view or in a field now going on, as one undo step.
    pub(crate) gesture: Option<Gesture>,
    /// While models are dragged: the other plate they would land on if let
    /// go now, lit in the view.
    pub plate_drop: Option<usize>,
    /// [`Self::version`] when the plate was last saved to or opened from
    /// a project; none while it never was.
    pub saved_version: Option<u64>,
    /// Closing with unsaved changes asks first.
    pub quit: crate::quit::Quit,
    /// Projects waiting to be added to the plates.
    pub project_import: crate::project_import::Pending,
    pub import_job: Option<Job<crate::import::Batch>>,
    /// Model files opened while an import runs, imported after it.
    pub import_queue: Vec<PathBuf>,
    /// What happened to the files imported last (for agents).
    pub import_outcomes: crate::import::Outcomes,
    pub slice_job: Option<Job<SliceJobOutput>>,
    /// The plate version the running slice is for.
    pub slice_for: u64,
    /// The plate version whose slicing failed: not sliced again on its
    /// own until something changes.
    pub slice_failed: Option<u64>,
    /// The plate version whose slicing was cancelled: not sliced again
    /// on its own while the Preview step stays open.
    pub slice_cancelled: Option<u64>,
    pub sliced: Option<Sliced>,
    /// Slices made before the last one, newest first: undo or redo back
    /// to the plate one was made of shows it again.
    pub(crate) earlier_slices: Vec<Sliced>,
    /// The Export view shows the print up to this layer (from 0).
    pub layer: usize,
    /// Cmd+L: put the cursor in the layer number field next frame.
    pub focus_layer: bool,
    /// The section view's cut across Z drawn as its printed pixels.
    pub pixel_perfect: bool,
    pub section_pixels: crate::pixel_layer::SectionPixels,
    /// The project's other plates (the live one is `scene`).
    pub plates: crate::plates::Plates,
    /// Slices of plates that are not live, newest first.
    pub(crate) kept_slices: Vec<crate::plates::KeptSlice>,
    /// The other plates' supports and rafts as drawn beside the live one.
    pub(crate) plate_looks: crate::all_plates::Looks,
    /// Export view as on the printer (see `simulator`).
    pub simulator: bool,
    pub sim_parts: Option<crate::simulator::Parts>,
    /// Writing every plate's print file, while that runs.
    pub plate_export: Option<crate::plates::ExportRun>,
    /// The file the last export wrote, for "Show in Finder" and "Open in".
    pub last_export: Option<PathBuf>,
    pub overhang_tint: bool,
    pub hollow: crate::panels::HollowUi,
    pub supports: crate::supports::SupportUi,
    /// What the last repair from "Check before printing" changed.
    pub print_fixes: crate::print_fixes::Shown,
    /// The user's support presets, shared by every tab.
    pub support_presets: crate::support_presets::Library,
    pub model_ops: crate::model_ops::ModelOpsUi,
    pub low_detail: crate::low_detail::LowDetailUi,
    pub orient: crate::panels::OrientUi,
    pub work_job: Option<Job<crate::panels::WorkResult>>,
    pub project_path: Option<PathBuf>,
    /// The project at `project_path` is a lite one: Save keeps it lite.
    pub project_lite: bool,
    /// An autosaved version offered in place of the project just opened.
    pub version_offer: Option<crate::versions::Offer>,
    bvhs: HashMap<usize, Arc<Bvh>>,
    pub(crate) undo: Vec<Snapshot>,
    /// While set, `checkpoint` adds no undo step: several changes (a
    /// drawn row of supports, a support and its mirror) undo as one.
    pub(crate) hold_checkpoints: bool,
    /// The window's egui context (for background work started outside a
    /// frame's own context), refreshed every frame.
    pub ctx: egui::Context,
    pub(crate) redo: Vec<Snapshot>,
    /// The Prepare settings as of the last undo step: a change from them is
    /// a step of its own ([`App::note_settings`]). None: take them as they
    /// are, with no step (a project just opened or switched to).
    pub(crate) settings_seen: Option<SettingsSeen>,
    /// The drag, or the field being typed in, that the last undo step was
    /// taken in ([`App::checkpoint`]).
    checkpoint_gesture: Option<egui::Id>,
    /// A model's or plate's name being typed.
    pub renaming: Option<crate::rename::Renaming>,
    /// A bank card beside the models, for a sense of their size.
    pub scale_card: bool,
    /// Skeleton view: models see-through so supports show (Space).
    pub skeleton: bool,
    /// Letters typed with no field to type into, and a P waiting to tell
    /// a press from typing.
    pub typing: crate::typing::Typing,
    /// The text or number field typed in since it got the keyboard: Tab
    /// from it goes to the other step ([`App::tab_key`]).
    typed_in: Option<egui::Id>,
    /// The step the window was on last frame (Skeleton view ends with it).
    skeleton_screen: Screen,
    /// Models' triangle edges drawn over them.
    pub wireframe: bool,
    /// The view turned over, the way the part hangs from the build plate
    /// in the printer ("flip camera").
    pub flip_view: bool,
    /// The camera gliding to the home view.
    pub camera_move: Option<crate::view_tools::CameraMove>,
    pub(crate) wires: crate::view_tools::Wires,
    /// Counts, volumes and size of the plate in the view's corner.
    pub scene_info: bool,
    /// The move tool's arrow being dragged.
    pub axis_drag: Option<crate::view_tools::AxisDrag>,
    /// The files models came from, to reload them when they change.
    pub watch: crate::watch::Watch,
    /// Support or hole settings copied to paste onto others.
    pub copied: crate::copy_settings::Copied,
    /// "Prepare everything" in progress.
    pub magic: Option<crate::magic::Magic>,
    /// What "Prepare everything" reported, kept to show with the slice
    /// it goes on to: of the plate as it left it (that version).
    pub prepared_note: Option<(u64, String, bool)>,
    pub prusa: crate::prusa_link::PrusaUi,
    pub net: crate::net_printers::NetUi,
    pub notify: crate::notify::NotifyUi,
    /// The graphics card drawing the window, as the system names it.
    pub gpu_name: Option<String>,
    pub space_mouse: crate::spacemouse::SpaceMouse,
    /// The open file window, if any, and what to do with its answer.
    pub file_window: crate::file_window::Waiting,
    /// AI agents working the app (see `agent`).
    pub agent: crate::agent::Agent,
    /// Models found overlapping, kept until one changes or moves.
    pub overlaps: crate::edit::Overlaps,
    /// How far the supports and rafts reach, kept until they change.
    pub support_reach: crate::edit::SupportReach,
    /// The Keyboard shortcuts window.
    pub keymap: crate::keymap::KeymapUi,
    /// USB drives to export to.
    pub usb: crate::usb::Usb,
    pub usb_print: crate::usb_print::UsbPrintUi,
    /// A USB printer controlled by hand.
    pub usb_control: crate::usb_control::UsbControl,
    /// Measuring the screen's light for the screen mask.
    pub mask_measure: crate::mask_measure::MaskMeasure,
    /// Option+Cmd+S: side panels hidden, leaving the 3-D view.
    pub hide_panels: bool,
    /// The Prepare panel's settings search.
    pub search: crate::settings_search::SearchUi,
    pub clip: Clip,
    /// Actual-size view: from above, one millimetre on the plate is one
    /// millimetre on the screen (until the view is zoomed).
    pub actual_size: bool,
    pub batch: crate::batch::BatchUi,
    pub library: crate::library::LibraryUi,
    /// The printer list window.
    pub printer_list: crate::printer_list::PrinterList,
    pub tour: crate::tour::Tour,
    /// The first-run setup.
    pub onboarding: crate::onboarding::Onboarding,
    pub updates: crate::updates::UpdatesUi,
    pub users: crate::users::UsersUi,
    /// Where the 3-D view was drawn last frame.
    pub view_rect: Option<egui::Rect>,
    /// Where the printer and print summary sits in the 3-D view's lower
    /// left corner (none when hidden), which the plate strip and the save
    /// reminder keep clear of.
    pub info_rect: Option<egui::Rect>,
    /// Where the plate strip was drawn this frame (none when hidden), which
    /// the save reminder keeps clear of.
    pub strip_rect: Option<egui::Rect>,
    /// The cards in the 3-D view's lower left corner (model file changed,
    /// not saved yet).
    pub left_cards: crate::layout::LeftCards,
    /// Where the actual-size ruler and its label sit in the 3-D view's lower
    /// right corner (none when off), which the cards over the view keep
    /// clear of.
    pub ruler_rect: Option<egui::Rect>,
    /// The plate's warnings as the 3-D view last found them (models off
    /// the plate, touching, suction cups), for agents.
    pub plate_warnings: Vec<String>,
    /// Errors and plate warnings, on the card in the 3-D view's corner.
    pub problems: crate::problems::Problems,
    /// The layers playing on the Preview step: when the next is due.
    pub playing: Option<std::time::Instant>,
    /// Playing paused part way (Stop ends it).
    pub play_paused: bool,
    /// How fast the layers play: 1, 2, 4 or 8 times.
    pub play_speed: u32,
    /// The open project tabs (the open tab's project is in the fields
    /// above).
    pub tabs: crate::tabs::Tabs,
}

/// Section view: everything past a plane across one axis is hidden, to
/// look inside models and at the supports under them.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Clip {
    pub on: bool,
    /// 0 = X, 1 = Y, 2 = Z.
    pub axis: usize,
    /// The top cut: everything past it is hidden.
    pub at_mm: f64,
    /// The bottom cut: everything before it is hidden too
    /// (`f64::NEG_INFINITY` for none).
    pub from_mm: f64,
    /// Show what lies outside the two cuts instead of between them.
    pub invert: bool,
}

impl Default for Clip {
    fn default() -> Self {
        Self {
            on: false,
            axis: 2,
            at_mm: 0.0,
            from_mm: f64::NEG_INFINITY,
            invert: false,
        }
    }
}

/// The section view as rays see it: between `from` and `to` along `axis`
/// is shown, or with `invert` hidden.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Section {
    pub axis: usize,
    pub from: f64,
    pub to: f64,
    pub invert: bool,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        theme::install(&cc.egui_ctx);
        let viewport = cc.wgpu_render_state.as_ref().map(Viewport::new);
        let mut app = Self::bare(
            viewport,
            crate::settings_ui::SettingsUi::new(crate::users::startup_dir(
                rs_core::profiles::config_dir(),
            )),
        );
        app.gpu_name = cc.wgpu_render_state.as_ref().map(|r| {
            let i = r.adapter.get_info();
            format!("{} ({:?})", i.name, i.backend)
        });
        crate::settings_ui::startup(&mut app);
        crate::spacemouse::start(&mut app, &cc.egui_ctx);
        crate::agent::start(&mut app, &cc.egui_ctx);
        crate::tips::at_launch(&mut app);
        app.scene.set_printer(app.printer.name.clone());
        app.scene.set_resin(app.resin.header_name());
        // The first-run setup on a first run; looking for the printer,
        // once the person has said yes to it (macOS
        // asks to allow it the first time).
        if crate::onboarding::at_launch(&mut app) {
            app.printer_ui.discover(&cc.egui_ctx);
        }
        crate::updates::check_at_launch(&mut app, &cc.egui_ctx);
        // Files given on the command line.
        let args = launch_files(std::env::args_os().skip(1));
        if !args.is_empty() {
            app.open_paths(&cc.egui_ctx, args);
        }
        // Files macOS asks for (Finder, Open With, the Dock icon) are taken
        // each frame; a new one wakes the app.
        let ctx = cc.egui_ctx.clone();
        rs_open_files::set_wake(Box::new(move || ctx.request_repaint()));
        // Cmd+Q, the Dock's Quit and the like close the window as its close
        // button does, so unsaved work is asked about first.
        rs_open_files::own_quit();
        rs_open_files::name_menu("OffGrid Slicer");
        app
    }

    /// The app with default state and no window: what `new` builds on, and
    /// what tests drive.
    pub fn bare(viewport: Option<Viewport>, settings: crate::settings_ui::SettingsUi) -> Self {
        Self {
            viewport,
            scene: Scene::new(),
            placements: HashMap::new(),
            imported: HashMap::new(),
            selected: None,
            extra_selected: BTreeSet::new(),
            clipboard: Vec::new(),
            paste_count: 0,
            clip_cut: false,
            measure: Vec::new(),
            uniform_scale: true,
            copies: 4,
            show_history: false,
            add_shape: Default::default(),
            context_target: None,
            mesh_reports: HashMap::new(),
            screen: Screen::Prepare,
            tool: Tool::Select,
            attach_from: None,
            journal: Default::default(),
            printer: PrinterProfile::elegoo_saturn_4_ultra(),
            resin: rs_core::resin::fixture_abs_like_v3_black_50um(),
            printer_ui: PrinterUi::default(),
            settings,
            message: None,
            version: 0,
            last_version: 0,
            inputs_seen: None,
            settings_epoch: 0,
            gesture: None,
            plate_drop: None,
            saved_version: None,
            quit: Default::default(),
            project_import: Default::default(),
            import_job: None,
            import_queue: Vec::new(),
            import_outcomes: Default::default(),
            slice_job: None,
            slice_for: 0,
            slice_failed: None,
            slice_cancelled: None,
            sliced: None,
            earlier_slices: Vec::new(),
            layer: 0,
            focus_layer: false,
            pixel_perfect: false,
            section_pixels: Default::default(),
            plates: Default::default(),
            kept_slices: Vec::new(),
            plate_looks: Default::default(),
            plate_export: None,
            simulator: false,
            sim_parts: None,
            last_export: None,
            overhang_tint: true,
            hollow: Default::default(),
            supports: Default::default(),
            print_fixes: Default::default(),
            support_presets: Default::default(),
            model_ops: Default::default(),
            low_detail: Default::default(),
            orient: Default::default(),
            work_job: None,
            project_path: None,
            project_lite: false,
            version_offer: None,
            bvhs: HashMap::new(),
            undo: Vec::new(),
            hold_checkpoints: false,
            ctx: egui::Context::default(),
            redo: Vec::new(),
            settings_seen: None,
            checkpoint_gesture: None,
            renaming: None,
            scale_card: false,
            skeleton: false,
            typing: Default::default(),
            typed_in: None,
            skeleton_screen: Screen::Prepare,
            wireframe: false,
            flip_view: false,
            camera_move: None,
            wires: Default::default(),
            scene_info: false,
            axis_drag: None,
            watch: Default::default(),
            copied: Default::default(),
            magic: None,
            prepared_note: None,
            prusa: Default::default(),
            net: Default::default(),
            notify: Default::default(),
            gpu_name: None,
            space_mouse: Default::default(),
            file_window: Default::default(),
            agent: Default::default(),
            usb: Default::default(),
            usb_print: Default::default(),
            mask_measure: Default::default(),
            usb_control: Default::default(),
            keymap: Default::default(),
            overlaps: Default::default(),
            support_reach: Default::default(),
            hide_panels: false,
            search: Default::default(),
            clip: Clip::default(),
            actual_size: false,
            playing: None,
            play_paused: false,
            play_speed: 1,
            batch: Default::default(),
            library: Default::default(),
            printer_list: Default::default(),
            tour: Default::default(),
            onboarding: Default::default(),
            updates: Default::default(),
            users: Default::default(),
            view_rect: None,
            info_rect: None,
            strip_rect: None,
            ruler_rect: None,
            left_cards: Default::default(),
            plate_warnings: Vec::new(),
            problems: Default::default(),
            tabs: Default::default(),
        }
    }

    // ----- scene editing -------------------------------------------------

    /// While set, changes add no undo step of their own: a drawn row of
    /// supports, or everything Prepare everything does, undoes as one.
    fn holding(&self) -> bool {
        self.hold_checkpoints || self.magic.is_some()
    }

    pub fn checkpoint(&mut self) {
        if self.holding() {
            return;
        }
        // A drag is one step, and so is a number typed into a field: a
        // control that takes a step for each change takes one as the drag
        // or the typing starts, and the rest belong to it.
        let gesture = self.ctx.dragged_id().or_else(|| {
            self.ctx
                .text_edit_focused()
                .then(|| self.ctx.memory(|m| m.focused()))
                .flatten()
        });
        let covered = self.settings_seen.as_ref().and_then(|s| s.covered);
        if gesture.is_some()
            && self.checkpoint_gesture == gesture
            && covered == Some(self.undo.len())
        {
            return;
        }
        self.checkpoint_gesture = gesture;
        // A setting changed before this is a step of its own.
        self.note_settings(false);
        let s = self.snapshot();
        self.push_undo(s);
        if let Some(seen) = &mut self.settings_seen {
            seen.covered = Some(self.undo.len());
        }
    }

    /// A new undo step: nothing is left to redo.
    fn push_undo(&mut self, s: Snapshot) {
        self.undo.push(s);
        if self.undo.len() > 40 {
            self.undo.remove(0);
        }
        self.redo.clear();
    }

    /// The plate's version and settings count as they are, without noting
    /// any change first ([`Self::stamp`] notes them).
    fn stamp_now(&self) -> Stamp {
        Stamp {
            version: self.version,
            settings: self.settings_epoch,
        }
    }

    /// A Prepare setting changed since the last undo step ([`Settings`]):
    /// whichever control, window or agent tool changed it, that change is
    /// an undo step of its own, holding the settings before it. While
    /// `busy` (something dragged, a field being typed in, a button held
    /// down) the change is not over yet: it becomes one step when it is. A
    /// setting changed with a step just taken ([`Self::checkpoint`], a
    /// gesture, everything P does) belongs to that step. Run at the start
    /// of each frame, before the slice's inputs are noted, and before any
    /// step is taken or undone.
    pub(crate) fn note_settings(&mut self, busy: bool) {
        let now = Settings::of(self);
        let stamp = self.stamp_now();
        let Some(seen) = self.settings_seen.take() else {
            self.settings_seen = Some(SettingsSeen {
                settings: now,
                stamp,
                covered: None,
            });
            return;
        };
        if seen.settings == now || busy {
            let same = seen.settings == now;
            self.settings_seen = Some(if same {
                SettingsSeen {
                    settings: now,
                    stamp,
                    // A step taken in a drag still going on holds what the
                    // rest of the drag changes.
                    covered: if busy { seen.covered } else { None },
                }
            } else {
                seen
            });
            return;
        }
        let covered = seen.covered == Some(self.undo.len());
        if !covered && !self.holding() {
            let before = Snapshot {
                stamp: seen.stamp,
                settings: seen.settings,
                ..self.snapshot_as_is(stamp)
            };
            self.push_undo(before);
        }
        self.settings_seen = Some(SettingsSeen {
            settings: now,
            stamp,
            covered: None,
        });
    }

    /// Forget the last undo step (taken for a change that did not happen).
    pub(crate) fn drop_checkpoint(&mut self) {
        if !self.holding() {
            self.undo.pop();
        }
    }

    /// Undo the step just begun with [`Self::checkpoint`] for a change that
    /// could not be finished: everything is as before it, with nothing to
    /// redo.
    pub(crate) fn take_back(&mut self) {
        if !self.holding()
            && let Some(s) = self.undo.pop()
        {
            self.restore(s);
        }
    }

    /// Run `f` as one undo step; it says whether it changed anything.
    pub(crate) fn one_step(&mut self, f: impl FnOnce(&mut Self) -> bool) -> bool {
        if self.holding() {
            return f(self);
        }
        self.checkpoint();
        self.hold_checkpoints = true;
        let changed = f(self);
        self.hold_checkpoints = false;
        if !changed {
            self.drop_checkpoint();
        }
        changed
    }

    /// Start changes that take several frames as one undo step; give the
    /// answer to [`Self::end_gesture`] when they end.
    pub(crate) fn begin_gesture(&mut self) -> Option<Gesture> {
        if self.holding() {
            return None;
        }
        self.checkpoint();
        Some(Gesture {
            undo_len: self.undo.len(),
            version: self.version,
        })
    }

    /// The changes begun with `g` ended: without a change to the plate,
    /// their undo step goes.
    pub(crate) fn end_gesture(&mut self, g: Option<Gesture>) {
        if let Some(g) = g
            && self.version == g.version
            && self.undo.len() == g.undo_len
        {
            self.undo.pop();
        }
    }

    /// End the drag going on in the view or in a field, if any.
    pub(crate) fn end_drag_gesture(&mut self) {
        let g = self.gesture.take();
        self.end_gesture(g);
    }

    fn snapshot(&mut self) -> Snapshot {
        let stamp = self.stamp();
        self.snapshot_as_is(stamp)
    }

    /// Everything undo brings back, as it is now, stamped `stamp`.
    fn snapshot_as_is(&self, stamp: Stamp) -> Snapshot {
        Snapshot {
            stamp,
            scene: self.scene.clone(),
            placements: self.placements.clone(),
            selected: self.selected,
            extra_selected: self.extra_selected.clone(),
            plates: self.plates.clone(),
            settings: Settings::of(self),
        }
    }

    fn restore(&mut self, s: Snapshot) {
        s.settings.put(self);
        self.scene = s.scene;
        self.placements = s.placements;
        self.selected = s.selected;
        self.extra_selected = s.extra_selected;
        self.plates = s.plates;
        self.unstamp(s.stamp);
        self.settings_seen = Some(SettingsSeen {
            settings: s.settings,
            stamp: self.stamp_now(),
            covered: None,
        });
        // The plate's slice, if it was sliced as it is now.
        let fresh = |s: &Sliced| s.version == self.version;
        if !self.sliced.as_ref().is_some_and(fresh)
            && let Some(k) = self.earlier_slices.iter().position(fresh)
        {
            let s = self.earlier_slices.remove(k);
            if let Some(old) = self.sliced.replace(s) {
                self.keep_earlier_slice(old);
            }
            self.layer = self.layer.min(
                self.sliced
                    .as_ref()
                    .map_or(0, |s| s.layers.len().saturating_sub(1)),
            );
        }
    }

    /// Keep a slice replaced by a newer one, for undo to bring back.
    fn keep_earlier_slice(&mut self, s: Sliced) {
        // At most this many, each the size of its print file.
        const KEPT: usize = 2;
        self.earlier_slices.insert(0, s);
        self.earlier_slices.truncate(KEPT);
    }

    pub fn undo(&mut self) {
        // A setting just changed is the step undone first.
        self.note_settings(false);
        if let Some(s) = self.undo.pop() {
            let now = self.snapshot();
            self.redo.push(now);
            self.restore(s);
        }
    }

    pub fn redo(&mut self) {
        self.note_settings(false);
        if let Some(s) = self.redo.pop() {
            let now = self.snapshot();
            self.undo.push(now);
            self.restore(s);
        }
    }

    /// The plate changed: it gets a version no other plate had.
    pub fn changed(&mut self) {
        self.last_version += 1;
        self.version = self.last_version;
    }

    /// Every change to what the slicer reads besides the plate gives the
    /// plate a new version, whichever control, agent tool or window made
    /// it: so a slice is current only while every one of its inputs is as
    /// it was (the plate itself takes a new version with each edit). Run
    /// at the start of each frame and before slicing.
    pub(crate) fn note_slice_inputs(&mut self) {
        let now = InputsSeen {
            settings: debug_hash(&(&self.printer, &self.resin, self.settings.slice_settings())),
            raft: debug_hash(&self.supports.raft),
        };
        let Some(seen) = self.inputs_seen.replace(now) else {
            return;
        };
        if seen.settings != now.settings {
            self.settings_epoch += 1;
        }
        if seen != now {
            self.changed();
        }
    }

    /// The plate's version now, to bring back with the plate.
    pub(crate) fn stamp(&mut self) -> Stamp {
        self.note_slice_inputs();
        Stamp {
            version: self.version,
            settings: self.settings_epoch,
        }
    }

    /// The plate stamped `s` is back: its version again, unless the
    /// settings changed since (then it is a plate not seen before).
    fn unstamp(&mut self, s: Stamp) {
        if self.stamp().settings == s.settings {
            self.version = s.version;
        } else {
            self.changed();
        }
    }

    /// Every state undo and redo can reach, oldest first, each named by the
    /// step that led to it, with how far it is: negative = that many undos,
    /// 0 = now, positive = that many redos.
    pub fn history(&self) -> Vec<(String, isize)> {
        // Every plate's name, the live one's from its scene.
        let names = |scene: &Scene, plates: &crate::plates::Plates| -> Vec<Option<String>> {
            plates
                .slots
                .iter()
                .map(|p| p.as_ref().map_or(&scene.name, |p| &p.scene.name).clone())
                .collect()
        };
        let other = |s: &Snapshot| {
            (
                (s.settings.clone(), s.scene.rafts.clone()),
                names(&s.scene, &s.plates),
            )
        };
        let mut states: Vec<(&Scene, _)> = self.undo.iter().map(|s| (&s.scene, other(s))).collect();
        let now = states.len();
        states.push((
            &self.scene,
            (
                (Settings::of(self), self.scene.rafts.clone()),
                names(&self.scene, &self.plates),
            ),
        ));
        states.extend(self.redo.iter().rev().map(|s| (&s.scene, other(s))));
        let mut out = vec![("Start".to_string(), -(now as isize))];
        for (k, w) in states.windows(2).enumerate() {
            let mut step = crate::history::describe(w[0].0, w[1].0);
            let (was, after) = (&w[0].1.0, &w[1].1.0);
            if step == crate::history::NO_CHANGE && was.0 != after.0 {
                step = crate::i18n::tr(was.0.change(&after.0)).to_string();
            } else if step == crate::history::NO_CHANGE && was.1 != after.1 {
                step = crate::i18n::tr("Change the raft").to_string();
            } else if step == crate::history::NO_CHANGE && w[0].1.1 != w[1].1.1 {
                step = crate::i18n::tr("Rename a plate").to_string();
            }
            out.push((step, k as isize + 1 - now as isize));
        }
        out
    }

    /// The step Undo takes back and the one Redo does again, named as the
    /// History window names them.
    pub fn next_steps(&self) -> (Option<String>, Option<String>) {
        let h = self.history();
        let at = |k: isize| h.iter().find(|(_, d)| *d == k).map(|(s, _)| s.clone());
        (
            (!self.undo.is_empty()).then(|| at(0)).flatten(),
            (!self.redo.is_empty()).then(|| at(1)).flatten(),
        )
    }

    /// Undo (negative) or redo (positive) this many steps.
    pub fn jump_history(&mut self, steps: isize) {
        for _ in 0..steps.unsigned_abs() {
            if steps < 0 {
                self.undo();
            } else {
                self.redo();
            }
        }
    }

    /// The mesh check of object `id`, worked out once per mesh.
    pub fn mesh_report(&mut self, id: u64) -> Option<rs_mesh::MeshReport> {
        let mesh = self.scene.object(id)?.mesh.clone();
        if let Some((m, r)) = self.mesh_reports.get(&id)
            && Arc::ptr_eq(m, &mesh)
        {
            return Some(r.clone());
        }
        let r = rs_mesh::analyze(&mesh);
        // Forget objects that are gone, so their meshes are freed.
        let scene = &self.scene;
        self.mesh_reports.retain(|k, _| scene.object(*k).is_some());
        self.mesh_reports.insert(id, (mesh, r.clone()));
        Some(r)
    }

    /// Re-apply an object's placement to its transform.
    pub fn apply_placement(&mut self, id: u64) {
        let Some(p) = self.placements.get(&id).copied() else {
            return;
        };
        let Some(o) = self.scene.object_mut(id) else {
            return;
        };
        let old = o.transform;
        o.transform = p.matrix(&o.mesh);
        let t = o.transform;
        if old != t {
            crate::supports::follow(self, id, &old, &t);
        }
        let children: Vec<u64> = self
            .scene
            .attached
            .iter()
            .filter(|(_, parent)| **parent == id)
            .map(|(c, _)| *c)
            .collect();
        for c in children {
            if let Some(child) = self.scene.object_mut(c) {
                let was = child.mesh.transformed(&child.transform);
                child.transform = t;
                crate::copy_settings::keep_round(child, &was);
            }
        }
        self.changed();
    }

    pub fn add_mesh(&mut self, name: &str, mesh: Mesh, placement: Option<Placement>) -> u64 {
        let mesh = Arc::new(mesh);
        let mut p = placement.unwrap_or_else(|| Placement::for_mesh(&mesh));
        if placement.is_none() {
            let [dx, dy] = self.room_beside(&[(&*mesh, p.matrix(&mesh))], mesh.bounds().size().x);
            p.pos[0] += dx;
            p.pos[1] += dy;
            if self.settings.prefs.lift_on_import {
                p.pos[2] = self.orient.lift_mm;
            }
        }
        let name = self.unique_name(name);
        let id = self
            .scene
            .add_object(&name, ObjectKind::Model, mesh.clone(), p.matrix(&mesh));
        self.placements.insert(id, p);
        self.imported.insert(id, p);
        self.click_select(id, false);
        self.changed();
        id
    }

    /// Add the parts of one assembly (a 3MF of several parts, say) as
    /// models that keep where the file puts them relative to each other:
    /// the whole is centred and stood on the plate, beside the models
    /// already there, as one model would be. Returns their ids, in order;
    /// they end up selected.
    pub fn add_assembly(&mut self, parts: Vec<(String, Mesh)>) -> Vec<u64> {
        let parts: Vec<(String, Arc<Mesh>)> =
            parts.into_iter().map(|(n, m)| (n, Arc::new(m))).collect();
        let whole = parts
            .iter()
            .fold(rs_mesh::Aabb::EMPTY, |b, (_, m)| b.union(m.bounds()));
        let wc = whole.center();
        let mut placed: Vec<Placement> = parts
            .iter()
            .map(|(_, m)| {
                let b = m.bounds();
                let c = b.center();
                Placement {
                    center: [c.x, c.y, c.z],
                    pos: [c.x - wc.x, c.y - wc.y, b.min.z - whole.min.z],
                    rot: [0.0; 3],
                    scale: [1.0; 3],
                }
            })
            .collect();
        let items: Vec<(&Mesh, Mat4)> = parts
            .iter()
            .zip(&placed)
            .map(|((_, m), p)| (&**m, p.matrix(m)))
            .collect();
        let [dx, dy] = self.room_beside(&items, whole.size().x);
        let lift = self
            .settings
            .prefs
            .lift_on_import
            .then_some(self.orient.lift_mm);
        let mut ids = Vec::with_capacity(parts.len());
        for ((name, mesh), p) in parts.into_iter().zip(&mut placed) {
            p.pos[0] += dx;
            p.pos[1] += dy;
            if let Some(l) = lift {
                p.pos[2] += l;
            }
            let name = self.unique_name(&name);
            let id = self
                .scene
                .add_object(&name, ObjectKind::Model, mesh.clone(), p.matrix(&mesh));
            self.placements.insert(id, *p);
            self.imported.insert(id, *p);
            self.click_select(id, !ids.is_empty());
            ids.push(id);
        }
        self.changed();
        ids
    }

    /// How far to move new models (placed about the plate's centre) to free
    /// space beside the models already on the plate (as turned when
    /// loaded); past the plate's right edge, with a note, when there is no
    /// room. `width` is the new models' width along x.
    fn room_beside(&mut self, items: &[(&Mesh, Mat4)], width: f64) -> [f64; 2] {
        let fixed: Vec<rs_orient::arrange::ArrangeItem> = self
            .scene
            .objects
            .iter()
            .filter(|o| o.kind == ObjectKind::Model && o.visible)
            .map(|o| rs_orient::arrange::ArrangeItem::from_meshes(&[(&o.mesh, &o.transform)]))
            .collect();
        if fixed.is_empty() {
            return [0.0, 0.0];
        }
        let refs: Vec<(&Mesh, &Mat4)> = items.iter().map(|(m, t)| (*m, t)).collect();
        let item = rs_orient::arrange::ArrangeItem::from_meshes(&refs);
        let opts = rs_orient::arrange::ArrangeOptions {
            rotations: 1,
            center: false,
            ..Default::default()
        };
        match rs_orient::arrange::place_beside(
            &fixed,
            &item,
            [self.printer.size_x_mm, self.printer.size_y_mm],
            &opts,
        ) {
            Some(a) => [a.translation[0], a.translation[1]],
            None => {
                let b = self.scene.bounds();
                self.message = Some((
                    tr("No room left on the plate: the new model is beside it").into(),
                    true,
                ));
                [b.max.x + width / 2.0 + opts.spacing_mm, 0.0]
            }
        }
    }

    // ----- files ----------------------------------------------------------

    pub fn import_dialog(&mut self) {
        let mut kinds = rs_mesh::io::IMPORT_EXTENSIONS.to_vec();
        kinds.push("rsproj");
        crate::file_window::ask(
            &mut self.file_window,
            rfd::AsyncFileDialog::new()
                .set_title(tr("Import models"))
                .add_filter("3D models and projects", &kinds)
                .add_filter("Pictures to make solid (PNG)", &["png"]),
            crate::file_window::Pick::Files,
            |app, ctx, files| app.open_paths(ctx, files),
        );
    }

    pub fn open_paths(&mut self, ctx: &egui::Context, paths: Vec<PathBuf>) {
        self.open_paths_into(ctx, paths, None);
    }

    /// Open files; `projects` says where projects go when there are models
    /// on the plates (otherwise the settings say, or the app asks).
    pub fn open_paths_into(
        &mut self,
        ctx: &egui::Context,
        paths: Vec<PathBuf>,
        projects: Option<crate::project_import::ProjectInto>,
    ) {
        // A picture opens in Add shape or text, to be made solid.
        let (pictures, paths): (Vec<PathBuf>, Vec<PathBuf>) = paths
            .into_iter()
            .partition(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("png")));
        if let Some(p) = pictures.into_iter().next() {
            crate::add_shape::start_picture(self, p);
        }
        if paths.is_empty() {
            return;
        }
        crate::settings_ui::note_recent(self, &paths);
        let (to_open, models): (Vec<PathBuf>, Vec<PathBuf>) = paths
            .into_iter()
            .partition(|p| crate::project_import::is_project(p));
        crate::project_import::bring(self, ctx, to_open, models, projects);
    }

    /// Load model files onto the plate in the background. Files opened
    /// while an import runs wait, and are imported after it.
    pub fn import_models(&mut self, ctx: &egui::Context, models: Vec<PathBuf>) {
        if models.is_empty() {
            return;
        }
        if self.import_job.is_some() {
            self.import_queue.extend(models);
            return;
        }
        let repair = crate::watch::repair_on_import(self);
        self.import_job = Some(Job::spawn("Importing", ctx, move |ctl| {
            crate::import::read_files(&models, repair.as_ref(), ctl)
        }));
    }

    /// Put an import's models on the plate and say what came in and what
    /// could not (a file that failed is named on the problems card; the
    /// others come in all the same).
    fn finish_import(&mut self, batch: crate::import::Batch) {
        use crate::import::{failure_text, file_name, note_loses_shape, note_text};
        let crate::import::Batch { files, failed, .. } = batch;
        if !files.is_empty() {
            self.checkpoint();
        }
        self.message = None;
        let mut n = 0;
        let mut said = Vec::new();
        let mut warn = false;
        for f in files {
            let keys: Vec<(String, usize)> =
                f.models.iter().map(|m| (m.name.clone(), m.nth)).collect();
            let ids = if f.assembled {
                self.add_assembly(f.models.into_iter().map(|m| (m.name, m.mesh)).collect())
            } else {
                f.models
                    .into_iter()
                    .map(|m| self.add_mesh(&m.name, m.mesh, None))
                    .collect()
            };
            n += ids.len();
            for (id, (part, nth)) in ids.into_iter().zip(keys) {
                self.watch
                    .remember(id, f.path.clone(), part, nth, Mat4::IDENTITY);
            }
            let notes: Vec<String> = f.notes.iter().map(note_text).collect();
            if !notes.is_empty() {
                warn |= f.notes.iter().any(note_loses_shape);
                said.push(format!("{}: {}", file_name(&f.path), notes.join("; ")));
            }
            self.import_outcomes.read(&f.path, notes);
        }
        for (path, e) in &failed {
            log::warn!("could not import {}: {}", path.display(), e.technical());
            let text = failure_text(path, e);
            self.import_outcomes.failed(path, &text, &e.technical());
            said.push(text);
            warn = true;
        }
        let mut parts = Vec::new();
        if n > 0 {
            parts.push(crate::i18n::trf("Imported {} object(s)", &[&n]));
        }
        if let Some((m, w)) = self.message.take() {
            parts.push(m);
            warn |= w;
        }
        parts.extend(said);
        if !parts.is_empty() {
            self.message = Some((parts.join(". "), warn));
        }
        if n > 0 {
            self.fit_view();
        }
    }

    /// Open the project at `path` in place of the plates. The file is read
    /// first: one that cannot be read leaves the plates as they are.
    pub fn open_project(&mut self, path: &Path) {
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let repair = crate::watch::repair_on_import(self);
        let read = crate::project_import::read_rsproj(path, repair.as_ref());
        let read = match read {
            Ok(r) => r,
            Err(e) => {
                self.message = Some((e, true));
                if ext == "rsproj" {
                    crate::versions::opened(self, path, true);
                }
                return;
            }
        };
        self.checkpoint();
        self.plates = Default::default();
        let notes = self.open_rsproj(read);
        self.project_path = (ext == "rsproj").then(|| path.to_path_buf());
        let mut m = crate::i18n::trf(
            "Opened {}",
            &[&path
                .file_name()
                .map(|n| n.to_string_lossy())
                .unwrap_or_default()],
        );
        if !notes.is_empty() {
            m.push_str(&crate::i18n::trf(
                " ({} note(s): {})",
                &[&notes.len(), &notes.join("; ")],
            ));
        }
        self.message = Some((m, false));
        self.changed();
        if self.project_path.is_some() {
            self.saved_version = Some(self.version);
        }
        self.fit_view();
        if ext == "rsproj" {
            crate::versions::opened(self, path, false);
        }
    }

    /// Open plates the app kept (a recovery copy, the plates from last
    /// time, an autosave): not a project of the person's, so Save asks
    /// where to put them and closing asks first. Whether they opened.
    pub fn open_copy(&mut self, path: &Path) -> bool {
        self.open_project(path);
        if self.message.as_ref().is_some_and(|m| m.1) {
            return false;
        }
        self.project_path = None;
        self.project_lite = false;
        self.saved_version = None;
        true
    }

    fn open_rsproj(&mut self, read: crate::project_import::RsProj) -> Vec<String> {
        // Live raft settings are the app's; only the file's first plate's
        // are taken.
        let (mut parked, raft, mut notes) = (read.plates, read.raft, read.notes);
        // Its objects may reuse ids: forget the files of the models before it.
        self.watch = Default::default();
        let first = parked.remove(0);
        self.scene = first.scene;
        self.placements = first.placements;
        if let Some(raft) = raft {
            self.supports.raft = raft;
        }
        if let Some(v) = &read.support_preset {
            notes.extend(crate::support_presets::take_record(self, v));
        }
        self.plates = crate::plates::Plates {
            current: 0,
            slots: std::iter::once(None)
                .chain(parked.into_iter().map(Some))
                .collect(),
        };
        self.selected = None;
        // Models a lite project left in their files are watched as if
        // imported, and stay linked when it is saved lite again.
        self.project_lite = !read.from_files.is_empty();
        for (id, file, part, nth, baked) in read.from_files {
            self.watch.remember(id, file, part, nth, baked);
        }
        let n = self.plates.count();
        if n > 1 {
            notes.insert(0, format!("{n} plates"));
        }
        notes
    }

    /// Every plate's scene, in order (the live one as it is now), each
    /// with the raft settings in use, as a project keeps them.
    pub fn all_plates(&self) -> Vec<Scene> {
        self.plates
            .slots
            .iter()
            .map(|s| {
                let (mut scene, placements) = match s {
                    Some(p) => (p.scene.clone(), &p.placements),
                    None => (self.scene.clone(), &self.placements),
                };
                scene.placements = placed(placements);
                scene.raft = Some(self.supports.raft.clone());
                scene.support_preset = Some(crate::support_presets::record(&self.supports));
                scene
            })
            .collect()
    }
}

/// Bake each object's transform into its mesh so every object is editable
/// from a clean placement; returns those placements.
/// Attached objects (drain holes) keep no placement of their own: they end
/// in their parent's new coordinates, with its transform.
/// Turn each object's transform into a placement, baking the rest into
/// its shape. Returns the placements, and per object the transform its
/// shape went through (`into_shapes`).
/// A model the scene keeps a placement for, which still places its shape
/// as its transform does, keeps that placement and its shape as they are:
/// a project opened again is the plate that was saved, down to how its
/// supports are built (their facets turn with the placement).
pub(crate) fn bake_placements(scene: &mut Scene) -> (HashMap<u64, Placement>, HashMap<u64, Mat4>) {
    let mut placements = HashMap::new();
    let mut into_shapes = HashMap::new();
    let saved = std::mem::take(&mut scene.placements);
    let mut kept = HashSet::new();
    {
        let attached = scene.attached.clone();
        for o in scene
            .objects
            .iter_mut()
            .filter(|o| !attached.contains_key(&o.id))
        {
            if let Some(p) = saved.get(&o.id).map(|&p| Placement::from(p))
                && same_matrix(&p.matrix(&o.mesh), &o.transform)
            {
                placements.insert(o.id, p);
                kept.insert(o.id);
                continue;
            }
            if o.transform != Mat4::IDENTITY {
                let t = o.transform;
                o.mesh = Arc::new(o.mesh.transformed(&t));
                o.rebase_hollow(&t);
                into_shapes.insert(o.id, t);
            }
            let b = o.mesh.bounds();
            let c = b.center();
            let p = Placement {
                center: [c.x, c.y, c.z],
                pos: [c.x, c.y, b.min.z],
                rot: [0.0; 3],
                scale: [1.0; 3],
            };
            o.transform = p.matrix(&o.mesh);
            placements.insert(o.id, p);
        }
        for (child, parent) in attached {
            // Already in its kept parent's coordinates, with its transform.
            if kept.contains(&parent) {
                continue;
            }
            let Some(t) = scene.object(parent).map(|o| o.transform) else {
                continue;
            };
            let Some(o) = scene.object_mut(child) else {
                continue;
            };
            // Saved with the parent's old transform: to the world, then
            // into the parent's new coordinates.
            let to_parent = t.inverse_affine().unwrap_or(Mat4::IDENTITY) * o.transform;
            o.mesh = Arc::new(o.mesh.transformed(&to_parent));
            o.rebase_hollow(&to_parent);
            o.transform = t;
            into_shapes.insert(child, to_parent);
        }
    }
    (placements, into_shapes)
}

/// The same transform, but for rounding far below a micrometre.
fn same_matrix(a: &Mat4, b: &Mat4) -> bool {
    a.0.iter()
        .flatten()
        .zip(b.0.iter().flatten())
        .all(|(x, y)| (x - y).abs() <= 1e-9 * (1.0 + x.abs().max(y.abs())))
}

impl App {
    pub fn save_project(&mut self, save_as: bool) {
        if let (Some(p), false) = (&self.project_path, save_as) {
            let p = p.clone();
            if self.project_lite {
                crate::watch::save_lite_to(self, p);
            } else {
                self.save_project_to(p);
            }
            return;
        }
        crate::file_window::ask(
            &mut self.file_window,
            rfd::AsyncFileDialog::new()
                .set_title(tr("Save project"))
                .add_filter("OffGrid Slicer project", &["rsproj"])
                .set_file_name("scene.rsproj"),
            crate::file_window::Pick::Save,
            |app, _, mut p| app.save_project_to(project_file(p.remove(0))),
        );
    }

    /// The live plate cut down to the selected models, with their drain
    /// holes, supports and rafts and the raft settings in use; `None`
    /// with nothing selected.
    pub fn selection_scene(&self) -> Option<Scene> {
        let picked: BTreeSet<u64> = self.selection().into_iter().collect();
        if picked.is_empty() {
            return None;
        }
        let keep = |id: &u64| {
            picked.contains(id)
                || self
                    .scene
                    .attached
                    .get(id)
                    .is_some_and(|p| picked.contains(p))
        };
        let mut scene = self.scene.clone();
        scene.name = None;
        scene.objects.retain(|o| keep(&o.id));
        scene.attached.retain(|c, _| keep(c));
        scene.rafts.retain(|id, _| keep(id));
        let keys: HashSet<String> = scene
            .objects
            .iter()
            .map(|o| crate::supports::obj_key(o.id))
            .collect();
        let mut gone: HashSet<String> = scene
            .supports
            .iter()
            .filter(|s| s.object_id_tip.as_ref().is_none_or(|k| !keys.contains(k)))
            .map(|s| s.id.clone())
            .collect();
        crate::supports::with_dependents(&scene.supports, &mut gone);
        scene.supports.retain(|s| !gone.contains(&s.id));
        scene.placements = placed(&self.placements);
        scene.placements.retain(|id, _| keep(id));
        scene.raft = Some(self.supports.raft.clone());
        scene.support_preset = Some(crate::support_presets::record(&self.supports));
        Some(scene)
    }

    /// Save the selected models as a project of their own (see
    /// [`Self::selection_scene`]); the open project is left as it is.
    pub fn save_selection_to(&mut self, path: PathBuf) {
        let Some(scene) = self.selection_scene() else {
            self.message = Some((tr("Select the models to save first").into(), true));
            return;
        };
        let n = scene
            .objects
            .iter()
            .filter(|o| !scene.attached.contains_key(&o.id))
            .count();
        self.message = Some(match rs_scene::save_plates(&[scene], &path) {
            Ok(()) => (
                crate::i18n::trf("Saved {} model(s) to {}", &[&n, &path.display()]),
                false,
            ),
            Err(e) => (crate::i18n::trf("Could not save: {}", &[&e]), true),
        });
    }

    /// Ask where to save the selected models as a project.
    pub fn save_selection_dialog(&mut self) {
        if self.selection().is_empty() {
            self.message = Some((tr("Select the models to save first").into(), true));
            return;
        }
        crate::file_window::ask(
            &mut self.file_window,
            rfd::AsyncFileDialog::new()
                .set_title(tr("Save the selection as a project"))
                .add_filter("OffGrid Slicer project", &["rsproj"])
                .set_file_name("selection.rsproj"),
            crate::file_window::Pick::Save,
            |app, _, mut p| app.save_selection_to(project_file(p.remove(0))),
        );
    }

    pub(crate) fn save_project_to(&mut self, path: PathBuf) {
        match rs_scene::save_plates(&self.all_plates(), &path) {
            Ok(()) => {
                self.message = Some((crate::i18n::trf("Saved {}", &[&path.display()]), false));
                crate::settings_ui::project_saved(self, &path);
                self.project_path = Some(path);
                self.project_lite = false;
                self.saved_version = Some(self.version);
            }
            Err(e) => self.message = Some((crate::i18n::trf("Could not save: {}", &[&e]), true)),
        }
    }

    // ----- view -------------------------------------------------------------

    pub fn fit_view(&mut self) {
        self.actual_size = false;
        let Some(vp) = &mut self.viewport else { return };
        let b = self.scene.bounds();
        if b.max.x.is_finite() && b.min.x <= b.max.x {
            vp.camera.target = b.center();
            vp.camera.distance = (b.size().length() * 2.2).clamp(40.0, 900.0);
        } else {
            vp.camera = Default::default();
        }
    }

    /// Range the section view moves over: the scene, else the build volume.
    pub fn clip_range(&self) -> (f64, f64) {
        let a = self.clip.axis.min(2);
        let b = self.scene.bounds();
        if b.max.x.is_finite() && b.min[a] <= b.max[a] {
            (b.min[a], b.max[a])
        } else {
            let half = [self.printer.size_x_mm / 2.0, self.printer.size_y_mm / 2.0];
            match a {
                2 => (0.0, self.printer.size_z_mm),
                _ => (-half[a], half[a]),
            }
        }
    }

    /// Move the bottom cut of the section by `mm` (from the bottom of the
    /// scene when it has none), never past the top cut; turns the section
    /// view on first.
    pub fn nudge_clip_bottom(&mut self, mm: f64) {
        let (lo, hi) = self.clip_range();
        if !self.clip.on {
            self.clip.on = true;
            self.clip.at_mm = hi;
        }
        let at = self.clip.from_mm.max(lo) + mm;
        self.clip.from_mm = if at <= lo {
            f64::NEG_INFINITY
        } else {
            at.min(self.clip.at_mm)
        };
    }

    /// Move the section plane by `mm`; turns the section view on at the top
    /// of the scene first.
    pub fn nudge_clip(&mut self, mm: f64) {
        let (lo, hi) = self.clip_range();
        if !self.clip.on {
            self.clip.on = true;
            self.clip.at_mm = hi;
        }
        self.clip.at_mm = (self.clip.at_mm + mm).clamp(lo, hi);
        // The bottom cut stays below it.
        self.clip.from_mm = self.clip.from_mm.min(self.clip.at_mm);
    }

    pub(crate) fn bvh_for(&mut self, mesh: &Arc<Mesh>) -> Arc<Bvh> {
        let key = Arc::as_ptr(mesh) as usize;
        self.bvhs
            .entry(key)
            .or_insert_with(|| Arc::new(Bvh::build(mesh)))
            .clone()
    }

    /// The parts of a ray the section view leaves visible, as start and
    /// end ray parameters, nearest first; empty if all of it is hidden.
    pub fn visible_spans(&self, origin: Vec3, dir: Vec3) -> Vec<(f64, f64)> {
        let section = (self.clip.on && self.screen != Screen::Preview).then_some(Section {
            axis: self.clip.axis.min(2),
            from: self.clip.from_mm,
            to: self.clip.at_mm,
            invert: self.clip.invert,
        });
        visible_spans(section, origin, dir)
    }

    /// Closest object under a world ray: (object id, world hit point, world normal).
    /// Whether a click in the 3-D view picks supports: the select tool on
    /// the Prepare step (a click on a model there still picks the model),
    /// or the select-supports tool an agent may choose by name.
    pub fn picks_supports(&self) -> bool {
        self.tool == Tool::SelectSupport
            || (self.tool == Tool::Select && self.screen == Screen::Prepare)
    }

    pub(crate) fn pick(&mut self, origin: Vec3, dir: Vec3) -> Option<(u64, Vec3, Vec3)> {
        self.visible_spans(origin, dir)
            .into_iter()
            .find_map(|(t0, t1)| self.pick_in(origin, dir, t0, t1))
    }

    /// Closest object under the part of a world ray from `t0` to `t1`.
    fn pick_in(&mut self, origin: Vec3, dir: Vec3, t0: f64, t1: f64) -> Option<(u64, Vec3, Vec3)> {
        let start = origin + dir * t0;
        let mut best: Option<(f64, u64, Vec3, Vec3)> = None;
        let objs: Vec<(u64, Arc<Mesh>, Mat4)> = self
            .scene
            .objects
            .iter()
            .filter(|o| o.visible)
            .map(|o| (o.id, o.mesh.clone(), o.transform))
            .collect();
        for (id, mesh, t) in objs {
            let Some(inv) = t.inverse_affine() else {
                continue;
            };
            let bvh = self.bvh_for(&mesh);
            let (o, d) = (inv.transform_point(start), inv.transform_vector(dir));
            if let Some(hit) = bvh.ray_cast(o, d, t1 - t0) {
                let wp = t.transform_point(hit.point);
                let dist = (wp - origin).length();
                if best.as_ref().is_none_or(|b| dist < b.0) {
                    let n_local = mesh.face_normal(hit.triangle as usize);
                    let n = inv_transpose(&inv, n_local);
                    best = Some((dist, id, wp, n));
                }
            }
        }
        self.bvhs.retain(|_, b| Arc::strong_count(b) > 1 || true);
        best.map(|(_, id, p, n)| (id, p, n))
    }

    // ----- frame ------------------------------------------------------------

    pub(crate) fn poll_jobs(&mut self, ctx: &egui::Context) {
        if let Some(batch) = take_done(&mut self.import_job) {
            let waiting = std::mem::take(&mut self.import_queue);
            if batch.cancelled {
                // Cancel stops the files waiting too.
                self.message = Some((tr("Import canceled").into(), false));
            } else {
                self.finish_import(batch);
                self.import_models(ctx, waiting);
            }
        }
        crate::pixel_layer::poll(self, ctx);
        let cancelled = self.slice_job.as_ref().is_some_and(Job::cancelled);
        if let Some(out) = take_done(&mut self.slice_job) {
            match out {
                Ok(s) => {
                    // Sliced again, stay at the height shown,
                    // unless that was the top; a first slice shows the top.
                    let top = s.layers.len().saturating_sub(1);
                    let shown = self.sliced.as_ref().and_then(|old| {
                        let l = old.layers.get(self.layer)?;
                        (self.layer + 1 < old.layers.len()).then_some(l.top_z_mm)
                    });
                    self.layer = shown.map_or(top, |z| {
                        s.layers
                            .iter()
                            .position(|l| l.top_z_mm >= z - 1e-6)
                            .unwrap_or(top)
                    });
                    // The print time and resin are in the Preview panel.
                    self.message = Some((
                        crate::i18n::trf(
                            "Sliced {} layers in {} s",
                            &[&s.layers.len(), &format!("{:.2}", s.elapsed_s)],
                        ),
                        false,
                    ));
                    // Not with a slice of the plate changed since: the
                    // note is of the plate as it was prepared.
                    if s.version == self.version
                        && let Some((prepared, note, warn)) = self.prepared_note.take()
                        && prepared == s.version
                        && let Some((sliced, _)) = &self.message
                    {
                        self.message = Some((format!("{note}. {sliced}"), warn));
                    }
                    if let Some(old) = self.sliced.replace(s) {
                        self.keep_earlier_slice(old);
                    }
                }
                // Cancelled: no failure, nothing to fix.
                Err(_) if cancelled => {
                    self.prepared_note = None;
                    self.slice_cancelled = Some(self.slice_for);
                    self.message = Some((tr("Slicing was cancelled").into(), false));
                }
                Err(e) => {
                    self.prepared_note = None;
                    self.slice_failed = Some(self.slice_for);
                    self.message = Some((e, true));
                }
            }
        }
        if let Some(r) = take_done(&mut self.work_job) {
            crate::panels::apply_work_result(self, r);
        }
        // Recordings go to the folder the preferences name, and a Phrozen
        // printer's section says where its videos are.
        self.printer_ui.recordings.folder = self.settings.prefs.recordings_dir.clone();
        self.printer_ui.recordings.phrozen =
            self.printer.name.to_ascii_lowercase().contains("phrozen");
        self.printer_ui.poll(ctx);
        if std::mem::take(&mut self.printer_ui.recordings.pick_folder) {
            crate::recordings::pick_folder(self);
        }
        crate::supports::poll(self, ctx);
        crate::magic::poll(self, ctx);
        crate::notify::frame(self);
        if let Some(name) = self.printer_ui.sent.take() {
            crate::journal::record(self, &name, &self.printer.name.clone());
        }
        crate::prusa_link::poll(self);
        crate::net_printers::poll(self);
        crate::spacemouse::frame(self, ctx);
        crate::file_window::poll(self, ctx);
        let asked = rs_open_files::take();
        if !asked.is_empty() {
            self.open_paths(ctx, asked);
        }
        crate::model_ops::poll(self, ctx);
        crate::panels::rehollow_poll(self, ctx);
        crate::batch::poll(self, ctx);
        crate::plates::poll_export(self, ctx);
        crate::all_plates::refresh(self);
        crate::library::poll(self);
        crate::low_detail::poll(self, ctx);
        if self.import_job.is_some()
            || self.low_detail.busy()
            || self.slice_job.is_some()
            || self.work_job.is_some()
        {
            ctx.request_repaint_after(std::time::Duration::from_millis(50));
        }
    }

    /// A window with a search box is open (Printer list, Model library,
    /// Print journal): Esc is for it.
    fn search_window_open(&self) -> bool {
        self.printer_list.open || self.library.open || self.journal.open
    }

    fn shortcuts(&mut self, ctx: &egui::Context) {
        // The first-run setup and the tour take Enter, Escape and the
        // arrows for their own buttons; so does a printer file's pop-up,
        // and nothing behind it (a model on the plate) may move or be
        // deleted meanwhile.
        if crate::onboarding::showing(self)
            || crate::tour::showing(self)
            || self.printer_ui.details.open.is_some()
        {
            crate::typing::drop_held(self);
            return;
        }
        // Typing into a field holds every other key back (a letter is
        // typed, not a tool picked); Tab still goes to the other step. A
        // button that Tab moved the focus to must not switch every
        // shortcut off.
        if ctx.text_edit_focused() {
            let typed = ctx.input(|i| {
                i.events.iter().any(|e| {
                    matches!(
                        e,
                        egui::Event::Text(_)
                            | egui::Event::Paste(_)
                            | egui::Event::Key {
                                key: egui::Key::Backspace | egui::Key::Delete,
                                pressed: true,
                                ..
                            }
                    )
                })
            });
            if typed {
                self.typed_in = ctx.memory(|m| m.focused());
            }
            crate::typing::drop_held(self);
            self.tab_key(ctx);
            return;
        }
        self.typed_in = None;
        // A new key being chosen in the Keyboard shortcuts window.
        if crate::keymap::capture(self, ctx) {
            crate::typing::drop_held(self);
            return;
        }
        // Letters typed as a word are not shortcuts.
        crate::typing::intercept(self, ctx);
        self.tab_key(ctx);
        self.camera_keys(ctx);
        let keys = self.settings.prefs.shortcuts.clone();
        for a in crate::keymap::take(ctx, &keys) {
            self.run_action(ctx, a);
        }
        use egui::{Key, KeyboardShortcut, Modifiers};
        if ctx.input_mut(|i| i.consume_shortcut(&KeyboardShortcut::new(Modifiers::COMMAND, Key::O)))
        {
            self.import_dialog();
        }
        let cmd = |k| KeyboardShortcut::new(Modifiers::COMMAND, k);
        if ctx.input_mut(|i| {
            i.consume_shortcut(&cmd(Key::C)) || i.events.contains(&egui::Event::Copy)
        }) {
            self.copy_selection(ctx);
        }
        if ctx
            .input_mut(|i| i.consume_shortcut(&cmd(Key::X)) || i.events.contains(&egui::Event::Cut))
        {
            self.cut_selection(ctx);
        }
        if ctx.input_mut(|i| {
            i.consume_shortcut(&cmd(Key::V))
                || i.events.iter().any(|e| matches!(e, egui::Event::Paste(_)))
        }) {
            self.paste();
        }
        let plain =
            |i: &egui::InputState, k| i.key_pressed(k) && !i.modifiers.command && !i.modifiers.alt;
        let (del, up, down, esc) = ctx.input(|i| {
            (
                i.key_pressed(Key::Delete) || i.key_pressed(Key::Backspace),
                i.key_pressed(Key::ArrowUp),
                i.key_pressed(Key::ArrowDown),
                // Escape closes Print settings, or a window with a search
                // box, when one is open, and only that.
                i.key_pressed(Key::Escape) && !self.settings.open && !self.search_window_open(),
            )
        });
        self.view_keys(ctx);
        let zoom = |k| KeyboardShortcut::new(Modifiers::COMMAND, k);
        let (plus, minus) = ctx.input_mut(|i| {
            (
                i.consume_shortcut(&zoom(Key::Equals)) || i.consume_shortcut(&zoom(Key::Plus)),
                i.consume_shortcut(&zoom(Key::Minus)),
            )
        });
        if plus || minus {
            self.actual_size = false;
        }
        if let Some(vp) = &mut self.viewport {
            if plus {
                vp.camera.zoom(ZOOM_STEP);
            }
            if minus {
                vp.camera.zoom(-ZOOM_STEP);
            }
        }
        let (pg_up, pg_down, home, end, fine, bottom) = ctx.input(|i| {
            (
                i.key_pressed(Key::PageUp),
                i.key_pressed(Key::PageDown),
                i.key_pressed(Key::Home),
                i.key_pressed(Key::End),
                if i.modifiers.shift { 5.0 } else { 1.0 },
                i.modifiers.alt,
            )
        });
        let plain_page = ctx.input(|i| !i.modifiers.command && !i.modifiers.alt);
        if crate::layer_bar::shown(self) && plain_page {
            // The layer bar's page keys: ten layers (Shift: fifty); Home
            // the last layer (the whole model), End the first.
            let page = crate::layer_bar::PAGE as i64 * fine as i64;
            if pg_up {
                crate::layer_bar::step(self, page);
            }
            if pg_down {
                crate::layer_bar::step(self, -page);
            }
            if home {
                crate::layer_bar::go_to(self, usize::MAX);
            }
            if end {
                crate::layer_bar::go_to(self, 0);
            }
        } else if self.screen != Screen::Preview {
            // Option moves the bottom cut.
            let step = |app: &mut Self, mm: f64| {
                if bottom {
                    app.nudge_clip_bottom(mm);
                } else {
                    app.nudge_clip(mm);
                }
            };
            if pg_down {
                step(self, -fine);
            }
            if pg_up {
                step(self, fine);
            }
            if home {
                self.clip.on = false;
            }
        }
        // Slicing, with no drop-down or menu open to close first.
        let slicing = self
            .slice_job
            .as_ref()
            .filter(|j| !j.cancelled() && !egui::Popup::is_any_open(ctx));
        if esc && crate::magic::finishing(self).is_some() {
            // Escape stops P's last steps, as their Cancel does.
            crate::magic::stop(self);
        } else if let (true, Some(job)) = (esc, slicing) {
            // And slicing, as the status bar's Cancel does.
            job.cancel();
        } else if esc {
            if !self.supports.edit.selected.is_empty() {
                self.supports.edit.selected.clear();
            } else if self.measure.is_empty() && self.tool == Tool::Select {
                self.clear_selection();
            }
            self.measure.clear();
            self.attach_from = None;
            self.tool = Tool::Select;
        }
        // Mirror tool: X, Y or Z mirrors the selection across that axis.
        if self.tool == Tool::Mirror {
            for (k, key) in [Key::X, Key::Y, Key::Z].into_iter().enumerate() {
                if ctx.input(|i| plain(i, key) && !i.modifiers.shift) {
                    self.mirror_selection(k);
                }
            }
        }
        // Selected supports go first; then the selected models.
        if del && !crate::support_tools::delete_selected(self) {
            self.delete_selected();
        }
        if self.sliced.is_some() {
            let step = if ctx.input(|i| i.modifiers.shift) {
                5
            } else {
                1
            };
            if up {
                crate::layer_bar::step(self, step);
            }
            if down {
                crate::layer_bar::step(self, -step);
            }
        }
        if let Some(vp) = &mut self.viewport {
            for &(_, k, yaw, pitch) in VIEWS {
                if ctx.input(|i| i.key_pressed(k) && i.modifiers.is_none()) {
                    vp.camera.set_view(yaw, pitch);
                }
            }
            if ctx.input(|i| i.key_pressed(Key::Num0) && i.modifiers.is_none()) {
                vp.camera.ortho = !vp.camera.ortho;
            }
        }
        if ctx.input(|i| i.key_pressed(Key::Num7) && i.modifiers.is_none()) {
            crate::view_tools::turn_around(self);
        }
        if ctx.input(|i| i.key_pressed(Key::Num9) && i.modifiers.is_none()) {
            self.flip_view = !self.flip_view;
        }
    }

    /// Do what a changeable shortcut stands for.
    fn run_action(&mut self, ctx: &egui::Context, a: crate::keymap::Action) {
        use crate::keymap::Action as A;
        use crate::support_tools::{Reshape, reshape};
        let weight = |k: usize| Reshape::Restyle(Some(rs_supports::SupportPreset::ALL[k]));
        match a {
            A::NewProject => self.new_scene(),
            A::NewTab => {
                crate::tabs::new_tab(self);
            }
            A::CloseTab => crate::tabs::close(self, self.tabs.current),
            A::Import => self.import_dialog(),
            A::Save => self.save_project(false),
            A::SaveAs => self.save_project(true),
            A::SaveLite => crate::watch::save_lite_dialog(self),
            A::ExportSlices => crate::panels::export_dialog(self),
            A::ExportModels => crate::model_ops::export_dialog(self, false),
            A::ExportAsLoaded => crate::model_ops::export_dialog(self, true),
            A::GoToPreview => self.screen = Screen::Preview,
            A::Undo => self.undo(),
            A::Redo => self.redo(),
            A::SelectAll => self.select_all(),
            A::SelectPlate => self.select_on_plate(),
            A::Deselect => self.clear_selection(),
            // On the Supports screen with supports selected: copy those.
            A::Duplicate | A::DuplicateInPlace
                if self.screen == Screen::Prepare && !self.supports.edit.selected.is_empty() =>
            {
                crate::support_tools::duplicate_selected(self);
            }
            A::Duplicate => self.duplicate_selected(),
            A::Rename => {
                if let Some(id) = self.selected {
                    crate::rename::start(self, crate::rename::Target::Model(id));
                }
            }
            A::EditShape => {
                let made_here = self
                    .selected
                    .filter(|&id| crate::add_shape::start_edit(self, id));
                if self.selected.is_some() && made_here.is_none() {
                    self.message = Some((
                        tr("Only shapes and text added here can be edited this way").to_string(),
                        true,
                    ));
                }
            }
            A::DuplicateInPlace => self.duplicate_in_place(),
            A::ResinSettings => crate::settings_ui::open_resin_settings(self),
            A::Move => self.tool = Tool::Move,
            A::Rotate => self.tool = Tool::Rotate,
            A::Scale => self.tool = Tool::Scale,
            A::Mirror => self.tool = Tool::Mirror,
            A::Arrange => crate::panels::arrange_plate(self),
            A::PrepareAll => crate::magic::start(self, ctx),
            A::FitView => self.fit_view(),
            A::FitAllPlates => crate::all_plates::fit_all(self),
            A::NextPlate => crate::all_plates::step(self, 1),
            A::PreviousPlate => crate::all_plates::step(self, -1),
            A::MoveToNextPlate => {
                let to = crate::plates::next_dest(self);
                let _ = crate::plates::move_selection(self, to);
            }
            A::Hide => self.toggle_hidden(),
            A::ShowSupports => {
                let s = &mut self.supports.edit.show_supports;
                *s = !*s;
            }
            A::Skeleton => self.skeleton = !self.skeleton,
            A::Sidebar => crate::sidebar::toggle(self, ctx),
            A::HidePanels => {
                self.hide_panels = !self.hide_panels;
                // egui's own Tab navigation moved the focus to a widget too.
                ctx.memory_mut(|m| {
                    if let Some(id) = m.focused() {
                        m.surrender_focus(id);
                    }
                });
            }
            A::AutoOrient => {
                if let Some(id) = self.selected
                    && self.work_job.is_none()
                {
                    crate::panels::start_orient(self, ctx, id);
                }
            }
            A::AutoSupport => {
                let sel = self.selection();
                let pool: Vec<u64> = if sel.is_empty() {
                    self.scene.objects.iter().map(|o| o.id).collect()
                } else {
                    sel
                };
                let models: Vec<u64> = pool
                    .into_iter()
                    .filter(|id| {
                        self.scene
                            .object(*id)
                            .is_some_and(|o| o.visible && o.kind == ObjectKind::Model)
                    })
                    .collect();
                if !models.is_empty() {
                    crate::supports::start_auto(self, ctx, &models);
                }
            }
            A::Vertical => reshape(self, Reshape::Vertical),
            A::Pillar => reshape(self, Reshape::Pillar),
            A::Straight => reshape(self, Reshape::Straight),
            A::Recalculate => reshape(self, Reshape::Recalculate),
            A::Light => reshape(self, weight(0)),
            A::Medium => reshape(self, weight(1)),
            A::Heavy => reshape(self, weight(2)),
            A::Preset1 => reshape(self, Reshape::Favourite(0)),
            A::Preset2 => reshape(self, Reshape::Favourite(1)),
            A::Preset3 => reshape(self, Reshape::Favourite(2)),
            A::Brace => crate::support_tools::brace(self, self.selected),
            A::Branch => crate::support_tools::branch_selected(self),
            A::Tag => {
                self.screen = Screen::Prepare;
                self.supports.edit.focus_tag_name = true;
            }
        }
    }

    /// Home view (Option+H), turning the camera in 15° steps (Shift+Left
    /// and Right around, Option+Up and Down over), and Cmd+L to type a
    /// layer number.
    fn camera_keys(&mut self, ctx: &egui::Context) {
        use egui::{Key, KeyboardShortcut, Modifiers};
        let hit = |m, k| ctx.input_mut(|i| i.consume_shortcut(&KeyboardShortcut::new(m, k)));
        if hit(Modifiers::ALT, Key::H) {
            self.home_view();
        }
        if hit(Modifiers::COMMAND, Key::L) {
            if self.sliced.as_ref().is_some_and(|s| !s.layers.is_empty()) {
                self.screen = Screen::Preview;
                self.focus_layer = true;
            } else {
                self.message = Some((
                    tr("Slice first: the layers come from the Export tab").into(),
                    true,
                ));
            }
        }
        let turns = [
            (Modifiers::SHIFT, Key::ArrowLeft, TURN_DEG, 0.0),
            (Modifiers::SHIFT, Key::ArrowRight, -TURN_DEG, 0.0),
            (Modifiers::ALT, Key::ArrowUp, 0.0, TURN_DEG),
            (Modifiers::ALT, Key::ArrowDown, 0.0, -TURN_DEG),
        ];
        for (m, k, yaw, pitch) in turns {
            if hit(m, k)
                && let Some(vp) = &mut self.viewport
            {
                let c = &mut vp.camera;
                c.set_view(c.yaw + yaw, (c.pitch + pitch).clamp(-89.0, 89.0));
            }
        }
        // Cmd+arrows slide the view, as dragging with the right button does.
        let height = self.view_rect.map_or(600.0, |r| f64::from(r.height()));
        let pans = [
            (Key::ArrowLeft, -PAN_STEP, 0.0),
            (Key::ArrowRight, PAN_STEP, 0.0),
            (Key::ArrowUp, 0.0, -PAN_STEP),
            (Key::ArrowDown, 0.0, PAN_STEP),
        ];
        for (k, dx, dy) in pans {
            if hit(Modifiers::COMMAND, k)
                && let Some(vp) = &mut self.viewport
            {
                vp.camera.pan(dx, dy, height);
            }
        }
    }

    /// Home: the starting camera angle, framing the whole plate and every
    /// model on it, reached in a short, calm glide.
    pub fn home_view(&mut self) {
        self.actual_size = false;
        let Some(to) = self.home_camera() else { return };
        if let Some(vp) = &self.viewport {
            self.camera_move = Some(crate::view_tools::CameraMove::new(vp.camera, to));
        }
    }

    /// The camera of the home view: the angle the app starts at, looking at
    /// the middle of the plate and its models from just far enough to see
    /// them all. It keeps the camera's lens (orthographic or not) and
    /// whether the view is upside down.
    pub fn home_camera(&self) -> Option<crate::viewport::Camera> {
        let vp = self.viewport.as_ref()?;
        let start = crate::viewport::Camera::default();
        let mut c = vp.camera;
        c.set_view(start.yaw, start.pitch);
        let (hx, hy) = (self.printer.size_x_mm / 2.0, self.printer.size_y_mm / 2.0);
        let mut b = rs_mesh::Aabb {
            min: Vec3::new(-hx, -hy, 0.0),
            max: Vec3::new(hx, hy, 0.0),
        };
        let models = self.scene.bounds();
        if models.max.x.is_finite() && models.min.x <= models.max.x {
            b = b.union(models);
        }
        let aspect = self.view_rect.map_or(1.6, |r| {
            f64::from(r.width()) / f64::from(r.height().max(1.0))
        });
        c.target = b.center();
        c.distance = crate::view_tools::frame_distance(&c, b, aspect);
        Some(c)
    }

    /// Saved views (Option+1-4 recall, Cmd+Option+1-4 save).
    fn view_keys(&mut self, ctx: &egui::Context) {
        use egui::{Key, KeyboardShortcut, Modifiers};
        for (k, key) in [Key::Num1, Key::Num2, Key::Num3, Key::Num4]
            .into_iter()
            .enumerate()
        {
            let save = KeyboardShortcut::new(Modifiers::COMMAND | Modifiers::ALT, key);
            let recall = KeyboardShortcut::new(Modifiers::ALT, key);
            if ctx.input_mut(|i| i.consume_shortcut(&save)) {
                self.save_view(k);
            } else if ctx.input_mut(|i| i.consume_shortcut(&recall)) {
                self.recall_view(k);
            }
        }
    }

    pub fn save_view(&mut self, k: usize) {
        let Some(vp) = &self.viewport else { return };
        let c = vp.camera;
        self.settings.prefs.saved_views[k] = Some(crate::settings_ui::SavedView {
            target: [c.target.x, c.target.y, c.target.z],
            yaw: c.yaw,
            pitch: c.pitch,
            distance: c.distance,
        });
        self.settings.mark_prefs();
        self.message = Some((
            crate::i18n::trf(
                "Saved view {} (Option+{} brings it back)",
                &[&(k + 1), &(k + 1)],
            ),
            false,
        ));
    }

    pub fn recall_view(&mut self, k: usize) {
        let Some(v) = self.settings.prefs.saved_views[k] else {
            self.message = Some((
                crate::i18n::trf(
                    "No view {} saved yet: Cmd+Option+{} saves one",
                    &[&(k + 1), &(k + 1)],
                ),
                true,
            ));
            return;
        };
        if let Some(vp) = &mut self.viewport {
            vp.camera.target = Vec3::new(v.target[0], v.target[1], v.target[2]);
            vp.camera.yaw = v.yaw;
            vp.camera.pitch = v.pitch;
            vp.camera.distance = v.distance;
            self.actual_size = false;
        }
    }

    /// Camera distance at which `points_per_mm` screen points show one
    /// millimetre at the target, for a view `height` points tall.
    pub fn actual_size_distance(height: f64, fov_deg: f64, points_per_mm: f64) -> f64 {
        height / (2.0 * points_per_mm * (fov_deg.to_radians() / 2.0).tan())
    }

    /// Start over with an empty plate (undoable).
    pub fn new_scene(&mut self) {
        if self.scene.objects.is_empty()
            && self.scene.supports.is_empty()
            && self.plates.count() == 1
        {
            return;
        }
        self.checkpoint();
        self.clear_plate();
        self.plates = Default::default();
        self.message = Some((
            tr("New project (Cmd+Z brings the old one back)").into(),
            false,
        ));
    }

    /// The models being dragged across the plate with the move tool, with
    /// their poses when taken, if they are.
    fn dragged_from(&self) -> Option<Vec<(u64, Placement)>> {
        self.axis_drag
            .as_ref()
            .and_then(|d| d.moving())
            .map(<[_]>::to_vec)
    }

    /// Stop what the pointer or keyboard was in the middle of (a drag, a
    /// name being typed, the camera gliding), as when another tab opens.
    pub fn end_gestures(&mut self) {
        self.axis_drag = None;
        self.plate_drop = None;
        self.camera_move = None;
        self.renaming = None;
        self.context_target = None;
        self.hold_checkpoints = false;
    }

    /// Remove every object and support.
    pub fn clear_plate(&mut self) {
        let ids: Vec<u64> = self.scene.objects.iter().map(|o| o.id).collect();
        for id in ids {
            crate::supports::forget(self, id);
            self.remove_with_children(id);
        }
        self.scene.supports.clear();
        self.clear_selection();
        self.project_path = None;
        if let Some(old) = self.sliced.take() {
            self.keep_earlier_slice(old);
        }
        self.changed();
    }

    /// The window's title bar: drawn by the app (macOS window buttons sit on
    /// its left), holding the menus and the window title, and dragging the
    /// window from its empty space.
    fn title_bar(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let rect = ui.max_rect();
        // Registered before the menus so they stay clickable on top of it.
        let bg = ui.interact(
            rect,
            egui::Id::unique("title bar"),
            // Not in the Tab order: it only moves the window.
            egui::Sense::CLICK | egui::Sense::DRAG,
        );
        bg.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TitleBar, true, tr("Title bar")));
        if bg.drag_started_by(egui::PointerButton::Primary) {
            ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
        }
        if bg.double_clicked() {
            let max = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(!max));
        }
        // The open tab's name is the window's (for the Window menu and
        // Mission Control); the bar itself shows the tabs.
        let title = format!(
            "OffGrid Slicer \u{b7} {}",
            crate::tabs::name(self, self.tabs.current)
        );
        let title_id = egui::Id::unique("window title");
        if ctx.data(|d| d.get_temp::<String>(title_id)).as_ref() != Some(&title) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            ctx.data_mut(|d| d.insert_temp(title_id, title));
        }
        let menus_end = ui
            .horizontal_centered(|ui| {
                ui.add_space(WINDOW_BUTTONS_WIDTH);
                crate::sidebar::title_button(self, ui);
                self.menu_bar(ui)
            })
            .inner;
        // The tabs fill the rest of the bar, after the menus.
        // As far from the app's name as the tabs are from each other.
        let gap = ui.spacing().item_spacing.x;
        // A newer release puts its button at the bar's right end; the tabs
        // stop short of it.
        let mut right = rect.right();
        if let Some(next) = self.updates.available.clone() {
            let button = ui
                .scope_builder(
                    egui::UiBuilder::new()
                        .max_rect(rect)
                        .layout(egui::Layout::right_to_left(egui::Align::Center)),
                    |ui| {
                        ui.add_space(gap);
                        crate::ui_kit::Button::new("Update to the latest version")
                            .icon(crate::icons::Icon::Refresh)
                            .primary()
                            .show(ui)
                            .on_hover_text(crate::i18n::trf(
                                "OffGrid Slicer {} is out: closes, updates and opens again",
                                &[&next],
                            ))
                    },
                )
                .inner;
            if button.clicked() {
                let ctx = ui.ctx().clone();
                let _ = crate::updates::install_update(self, &ctx);
            }
            right = button.rect.left() - gap;
        }
        let room = egui::Rect::from_min_max(
            egui::pos2(menus_end + gap, rect.top()),
            egui::pos2(right, rect.bottom()),
        );
        ui.scope_builder(
            egui::UiBuilder::new()
                .max_rect(room)
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
            |ui| crate::tabs::bar(self, ui),
        );
    }

    /// The app's name at the left of the title bar, which opens the
    /// menus: a pill the size and shape of the tabs beside it. Gives back
    /// the x where it ends.
    fn menu_bar(&mut self, ui: &mut egui::Ui) -> f32 {
        let name = "OffGrid Slicer";
        // The brand's app name: Archivo wide and heavy, in capitals (put
        // in capitals here: its name for agents stays as written), 14 pt,
        // tracked out a fiftieth of its size.
        let type_size = text::APP_NAME_SIZE;
        let galley = ui
            .painter()
            .layout_job(egui::text::LayoutJob::single_section(
                name.to_uppercase(),
                egui::TextFormat {
                    font_id: egui::FontId::new(type_size, text::display_family()),
                    extra_letter_spacing: type_size * 0.02,
                    color: color::text(),
                    ..Default::default()
                },
            ));
        let size = egui::vec2(
            galley.size().x + 2.0 * crate::tabs::PILL_PAD,
            crate::tabs::pill_height(ui),
        );
        let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::click());
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name));
        let popup = crate::menus::popup(&resp)
            .align(egui::RectAlign::BOTTOM_START)
            .gap(3.0);
        let open = egui::Popup::is_id_open(ui.ctx(), popup.get_id());
        crate::tabs::paint_pill(ui, rect, &resp, open);
        // The capitals in the middle of the pill: centred across, and
        // their cap height centred on its middle line.
        let baseline = galley
            .rows
            .first()
            .and_then(|r| r.glyphs.first())
            .map_or(galley.size().y, |g| g.pos.y);
        let at = egui::pos2(
            rect.center().x - galley.size().x / 2.0,
            rect.center().y - baseline + crate::ui_kit::tokens::fonts::cap_height(type_size) / 2.0,
        );
        ui.painter().galley(at, galley, color::text());
        popup.show(|ui| self.app_menu(ui));
        rect.right()
    }

    /// The menus the app's name opens: File, Edit, View and Help.
    fn app_menu(&mut self, ui: &mut egui::Ui) {
        use crate::keymap::Action as A;
        use crate::menus::{self, Item};
        let ctx = ui.ctx().clone();
        // The keys the items have now, as the Keyboard shortcuts window
        // sets them.
        let keys = self.settings.prefs.shortcuts.clone();
        let key = |a| crate::keymap::key_text(&keys, a);
        menus::sub_bare(ui, "File", |ui| {
            if Item::new(tr("New tab"))
                .key(key(A::NewTab))
                .enabled(!self.tabs.full())
                .show(ui)
                .clicked()
            {
                crate::tabs::new_tab(self);
            }
            if Item::new(tr("Close tab"))
                .key(key(A::CloseTab))
                .show(ui)
                .clicked()
            {
                crate::tabs::close(self, self.tabs.current);
            }
            menus::separator(ui);
            if Item::new(tr("Import model or project…"))
                .key(key(A::Import))
                .show(ui)
                .clicked()
            {
                self.import_dialog();
            }
            if menus::item(ui, "Add shape or text…").clicked() {
                crate::add_shape::start_add(self);
            }
            crate::settings_ui::recent_menu(self, ui, &ctx);
            menus::separator(ui);
            if Item::new(tr("Save project"))
                .key(key(A::Save))
                .show(ui)
                .clicked()
            {
                self.save_project(false);
            }
            if Item::new(tr("Save project as…"))
                .key(key(A::SaveAs))
                .show(ui)
                .clicked()
            {
                self.save_project(true);
            }
            if Item::new(tr("Save lite project…"))
                .key(key(A::SaveLite))
                .show(ui)
                .on_hover_text(tr(
                    "A small project that leaves models in the files they were \
                     loaded from, as long as those still have them as they are: \
                     keep those files with it",
                ))
                .clicked()
            {
                crate::watch::save_lite_dialog(self);
            }
            if Item::new(tr("Save selection as project…"))
                .enabled(!self.selection().is_empty())
                .show(ui)
                .on_hover_text(tr(
                    "Only the selected models, with their holes, supports and rafts, \
                     as a project of their own",
                ))
                .clicked()
            {
                self.save_selection_dialog();
            }
            menus::separator(ui);
            if Item::new(tr("Export slices…"))
                .key(key(A::ExportSlices))
                .show(ui)
                .clicked()
            {
                crate::panels::export_dialog(self);
            }
            if Item::new(tr("Export models (STL, OBJ, 3MF)…"))
                .key(key(A::ExportModels))
                .show(ui)
                .clicked()
            {
                crate::model_ops::export_dialog(self, false);
            }
            if Item::new(tr("Export original models…"))
                .key(key(A::ExportAsLoaded))
                .show(ui)
                .on_hover_text(tr("The models alone: no supports, rafts or hollowing"))
                .clicked()
            {
                crate::model_ops::export_dialog(self, true);
            }
            menus::separator(ui);
            if menus::item(ui, "Model library…").clicked() {
                self.library.open = true;
            }
            if menus::item(ui, "Batch…").clicked() {
                self.batch.open = true;
            }
            if menus::item(ui, "Print journal…").clicked() {
                self.journal.open = true;
            }
            menus::separator(ui);
            if Item::new(tr("Quit")).key("Cmd+Q").show(ui).clicked() {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        });
        menus::sub_bare(ui, "Edit", |ui| {
            let (undo, redo) = self.next_steps();
            let undo = undo.map_or_else(
                || tr("Undo").to_string(),
                |s| crate::i18n::trf("Undo {}", &[&s]),
            );
            let redo = redo.map_or_else(
                || tr("Redo").to_string(),
                |s| crate::i18n::trf("Redo {}", &[&s]),
            );
            if Item::new(undo)
                .key(key(A::Undo))
                .enabled(!self.undo.is_empty())
                .show(ui)
                .clicked()
            {
                self.undo();
            }
            if Item::new(redo)
                .key(key(A::Redo))
                .enabled(!self.redo.is_empty())
                .show(ui)
                .clicked()
            {
                self.redo();
            }
            if menus::item(ui, "History…").clicked() {
                self.show_history = true;
            }
            menus::separator(ui);
            let any = self.selected.is_some();
            if Item::new(tr("Cut"))
                .key("Cmd+X")
                .enabled(any)
                .show(ui)
                .clicked()
            {
                self.cut_selection(ui.ctx());
            }
            if Item::new(tr("Copy"))
                .key("Cmd+C")
                .enabled(any)
                .show(ui)
                .clicked()
            {
                self.copy_selection(ui.ctx());
            }
            if Item::new(tr("Paste"))
                .key("Cmd+V")
                .enabled(!self.clipboard.is_empty())
                .show(ui)
                .clicked()
            {
                self.paste();
            }
            if Item::new(tr("Duplicate"))
                .key(key(A::Duplicate))
                .enabled(any)
                .show(ui)
                .clicked()
            {
                self.duplicate_selected();
            }
            if Item::new(tr("Delete"))
                .key("Delete")
                .enabled(any)
                .show(ui)
                .clicked()
            {
                self.delete_selected();
            }
            menus::separator(ui);
            if Item::new(tr("Select all"))
                .key(key(A::SelectAll))
                .show(ui)
                .clicked()
            {
                self.select_all();
            }
            if Item::new(tr("Deselect"))
                .key(key(A::Deselect))
                .enabled(any)
                .show(ui)
                .clicked()
            {
                self.clear_selection();
            }
            if Item::new(tr("Select all on the plate"))
                .key(key(A::SelectPlate))
                .show(ui)
                .on_hover_text(tr("Leaves out models that stick out of the build area"))
                .clicked()
            {
                self.select_on_plate();
            }
            if Item::new(tr("Hide or show"))
                .key(key(A::Hide))
                .enabled(any)
                .show(ui)
                .clicked()
            {
                self.toggle_hidden();
            }
            if menus::item(ui, "Show all").clicked() {
                self.show_all();
            }
            menus::separator(ui);
            let models = self
                .scene
                .objects
                .iter()
                .any(|o| o.kind == ObjectKind::Model && o.visible);
            let busy = self.work_job.is_some() || crate::magic::running(self);
            if Item::new(tr("Prepare everything"))
                .key(key(A::PrepareAll))
                .enabled(models && !busy)
                .show(ui)
                .clicked()
            {
                crate::magic::start(self, ui.ctx());
            }
            if Item::new(tr("Arrange all objects"))
                .key(key(A::Arrange))
                .enabled(models)
                .show(ui)
                .clicked()
            {
                crate::panels::arrange_plate(self);
            }
            menus::separator(ui);
            if menus::item(ui, "New plate").clicked() {
                crate::plates::add(self);
            }
            menus::sub(ui, "Move the selection to plate", |ui| {
                crate::plates::move_menu(self, ui);
            });
        });
        menus::sub_bare(ui, "View", |ui| self.view_menu(ui, &key));
        menus::sub_bare(ui, "Help", |ui| {
            menus::note(
                ui,
                "OffGrid Slicer: a local, offline slicer for MSLA printers.",
            );
            menus::note(ui, "Orbit: drag · Pan: right-drag · Zoom: scroll");
            menus::separator(ui);
            if menus::item(ui, "Welcome and setup").clicked() {
                crate::onboarding::start(self);
            }
            if menus::item(ui, "Guided tour").clicked() {
                crate::tour::start(self);
            }
            if menus::item(ui, "About OffGrid Slicer").clicked() {
                self.updates.open = true;
            }
            crate::tips::menu_item(self, ui);
            menus::separator(ui);
            if menus::item(ui, "Show settings folder")
                .on_hover_text(tr("Profiles, presets and preferences, in Finder"))
                .clicked()
            {
                crate::external::reveal_settings(self);
            }
            if menus::item(ui, "Show log files")
                .on_hover_text(tr("What the app did, to find and fix problems, in Finder"))
                .clicked()
            {
                crate::logs::reveal(self);
            }
            if menus::item(ui, "Keyboard shortcuts…").clicked() {
                self.keymap.open = true;
            }
        });
    }

    /// The View menu: where to look from, and what the 3-D view shows.
    fn view_menu(&mut self, ui: &mut egui::Ui, key: &dyn Fn(crate::keymap::Action) -> String) {
        use crate::keymap::Action as A;
        use crate::menus::{self, Item};
        // The other step, as Tab switches to it.
        let (other, words) = if self.screen == Screen::Prepare {
            (Screen::Preview, "Go to Preview")
        } else {
            (Screen::Prepare, "Go to Prepare")
        };
        if Item::new(tr(words)).key(TAB_KEY).show(ui).clicked() {
            self.screen = other;
        }
        menus::separator(ui);
        if Item::new(tr("Fit to scene"))
            .key(key(A::FitView))
            .show(ui)
            .clicked()
        {
            self.fit_view();
        }
        if self.plates.count() > 1 {
            if Item::new(tr("Fit all plates"))
                .key(key(A::FitAllPlates))
                .show(ui)
                .clicked()
            {
                crate::all_plates::fit_all(self);
            }
            if Item::new(tr("Next plate"))
                .key(key(A::NextPlate))
                .show(ui)
                .clicked()
            {
                crate::all_plates::step(self, 1);
            }
            if Item::new(tr("Previous plate"))
                .key(key(A::PreviousPlate))
                .show(ui)
                .clicked()
            {
                crate::all_plates::step(self, -1);
            }
        }
        if Item::new(tr("Home view"))
            .key("Option+H")
            .show(ui)
            .clicked()
        {
            self.home_view();
        }
        if Item::new(tr("Turn around"))
            .key("7")
            .show(ui)
            .on_hover_text(tr("Turn around: look from the opposite side"))
            .clicked()
        {
            crate::view_tools::turn_around(self);
        }
        menus::separator(ui);
        if let Some(vp) = &mut self.viewport {
            for &(name, k, yaw, pitch) in VIEWS {
                if Item::new(tr(name)).key(k.name()).show(ui).clicked() {
                    vp.camera.set_view(yaw, pitch);
                }
            }
            menus::separator(ui);
            menus::check_key(ui, &mut vp.camera.ortho, "Orthographic", "0")
                .on_hover_text(tr("No perspective: sizes and lines stay true at any depth"));
        }
        menus::check_key(ui, &mut self.flip_view, "Upside down", "9").on_hover_text(tr(
            "Turn the view over, the way the part hangs from the build plate in the printer",
        ));
        menus::sub(ui, "Saved views", |ui| {
            for k in 0..4 {
                let have = self.settings.prefs.saved_views[k].is_some();
                let name = crate::i18n::trf("View {}", &[&(k + 1)]);
                if Item::new(name)
                    .key(format!("Option+{}", k + 1))
                    .enabled(have)
                    .show(ui)
                    .clicked()
                {
                    self.recall_view(k);
                }
            }
            menus::separator(ui);
            for k in 0..4 {
                let name = crate::i18n::trf("Save as view {}", &[&(k + 1)]);
                if Item::new(name)
                    .key(format!("Cmd+Option+{}", k + 1))
                    .show(ui)
                    .clicked()
                {
                    self.save_view(k);
                }
            }
        });
        menus::separator(ui);
        menus::check(ui, &mut self.overhang_tint, "Show overhangs");
        menus::check_key(ui, &mut self.skeleton, "Skeleton view", "Space")
            .on_hover_text(tr("See-through models, so the supports show"));
        menus::check(ui, &mut self.wireframe, "Wireframe")
            .on_hover_text(tr("Draw the models' triangle edges"));
        menus::check(ui, &mut self.scene_info, "Scene info").on_hover_text(tr(
            "Models, triangles, volumes, supports and size in the corner",
        ));
        let mut on = self.clip.on;
        if menus::check_key(ui, &mut on, "Section view", "PgDn")
            .on_hover_text(tr(
                "Hide everything past a plane, to look inside. PgDn / PgUp move it, Home turns it off",
            ))
            .changed()
        {
            if on {
                self.nudge_clip(0.0);
            } else {
                self.clip.on = false;
            }
        }
        menus::separator(ui);
        let mut sidebar = crate::sidebar::is_open(self) && !self.hide_panels;
        if menus::check_key(ui, &mut sidebar, "Sidebar", &key(A::Sidebar))
            .on_hover_text(tr("The tools on the left: drag its edge to resize it"))
            .clicked()
        {
            crate::sidebar::set_open(self, sidebar);
        }
        let p = &mut self.settings.prefs;
        let effects = [
            menus::check(ui, &mut p.view_shadows, "Shadows")
                .on_hover_text(tr("Models and supports cast shadows on the plate")),
            menus::check(ui, &mut p.view_ambient_occlusion, "Ambient occlusion")
                .on_hover_text(tr("Creases and where models meet the plate look darker")),
            menus::check(ui, &mut p.view_vignette, "Vignette").on_hover_text(tr("Darker corners")),
        ];
        if effects.iter().any(egui::Response::changed) {
            self.settings.mark_prefs();
        }
        menus::separator(ui);
        menus::check(ui, &mut self.scale_card, "Bank card for scale")
            .on_hover_text(tr("An 85.6 × 54 mm card on the plate beside the models"));
        if menus::check(ui, &mut self.actual_size, "Actual size")
            .on_hover_text(tr("From above, at the model's real size on this screen"))
            .changed()
            && self.actual_size
        {
            self.message = Some((
                tr("Hold a ruler to the 5 cm mark; if it is off, set Screen scale under View")
                    .into(),
                false,
            ));
        }
        menus::field(ui, "Screen scale", |ui, name| {
            let mut v = self.settings.prefs.screen_points_per_cm;
            if ui
                .add(
                    crate::limits::Field::new(&mut v, crate::limits::SCREEN_SCALE)
                        .speed(0.1)
                        .suffix(" pt/cm"),
                )
                .on_hover_text(tr("Adjust until the 5 cm ruler matches a real ruler"))
                .labelled_by(name)
                .changed()
            {
                self.settings.prefs.screen_points_per_cm = v;
                self.settings.mark_prefs();
            }
        });
    }

    /// The steps at the top of the right panel, as tabs: Prepare (models
    /// and their supports) and Preview (slices on arrival, and exports).
    /// Tab switches between them ([`Self::tab_key`]).
    fn steps(&mut self, ui: &mut egui::Ui) {
        let tip = |words: &str| Keycap::after(tr(words), TAB_KEY);
        // The tabs' one track spans the panel's content, edge to edge, as
        // every full-width thing in the panel does.
        let row = segmented::segments(ui, |ui| {
            ui.horizontal(|ui| {
                let w = ((ui.available_width() - size::TRACK_PAD) / 2.0).max(60.0);
                for (s, icon, label, words) in [
                    (
                        Screen::Prepare,
                        Icon::Model,
                        "1  Prepare",
                        "Place, orient, hollow and support the models",
                    ),
                    (
                        Screen::Preview,
                        Icon::Slice,
                        "2  Preview",
                        "The print layer by layer: slices when it opens, then export or send it",
                    ),
                ] {
                    let on = self.screen == s;
                    let r = segmented::step_tab(ui, on, icons::atom(icon), label, w);
                    // The step Tab goes to shows its key, so the key is learnt.
                    if !on {
                        let wide = ui
                            .painter()
                            .layout_no_wrap(
                                tr(label).to_owned(),
                                egui::TextStyle::Button.resolve(ui.style()),
                                color::text(),
                            )
                            .size()
                            .x
                            + crate::icons::ATOM_SIZE
                            + ui.spacing().icon_spacing;
                        Keycap::paint(ui, r.rect, wide, TAB_KEY);
                    }
                    if r.on_hover_text(tip(words)).clicked() {
                        self.screen = s;
                    }
                }
            })
        });
        self.tour.steps_rect = Some(row.response.rect);
        ui.add_space(space::SECTION_GAP);
    }

    /// Tab, with no field or control holding the keyboard and no window
    /// or menu open: switch between Prepare and Preview (from the Printer
    /// screen, to Prepare). Going to Preview slices the plate there, if
    /// it changed since its last slice (`panels::keep_sliced`).
    ///
    /// egui's own Tab moves the keyboard from control to control. Once a
    /// field or a control has the keyboard (a click in a field, or
    /// Shift+Tab to the last control), Tab keeps doing that; Esc lets go
    /// of the keyboard, and Tab switches the steps again.
    /// Tab goes from Prepare to Preview (which slices with the settings
    /// as they are) and back. It does so from a number or text field just
    /// typed into too, keeping what was typed: so "change the raft, Tab"
    /// slices with the new raft. A button the keyboard moved to, or a field
    /// it moved to and nothing was typed in, keeps Tab for moving on to the
    /// next control.
    fn tab_key(&mut self, ctx: &egui::Context) {
        let focused = ctx.memory(|m| m.focused());
        let typed_here = ctx.text_edit_focused() && focused.is_some() && focused == self.typed_in;
        let moving_focus = focused.is_some() && !typed_here;
        if moving_focus || window_or_menu_open(ctx) {
            return;
        }
        let pressed = ctx.input_mut(|i| {
            let before = i.events.len();
            i.events.retain(|e| {
                !matches!(
                    e,
                    egui::Event::Key {
                        key: egui::Key::Tab,
                        pressed: true,
                        modifiers,
                        ..
                    } if modifiers.is_none()
                )
            });
            i.events.len() != before
        });
        if !pressed {
            return;
        }
        // egui read the Tab as the frame began: it would give the
        // keyboard to the first control instead.
        ctx.memory_mut(|m| m.move_focus(egui::FocusDirection::None));
        self.screen = match self.screen {
            Screen::Prepare => Screen::Preview,
            Screen::Preview | Screen::Printer => Screen::Prepare,
        };
    }

    /// The left strip's buttons in groups: (action, icon, name, shortcut,
    /// what it does).
    fn strip_groups(&self) -> Vec<Vec<StripItem>> {
        use StripAction::{Fit, Import, Library, Printer, Tool as T};
        let mut groups = vec![
            vec![
                (
                    Printer,
                    Icon::Printer,
                    "3D Printer",
                    "",
                    "Find, watch and send to your printer",
                ),
                (
                    Import,
                    Icon::Import,
                    "Import",
                    "",
                    "Open models or a project",
                ),
                (
                    Library,
                    Icon::Library,
                    "Library",
                    "",
                    "Models and projects you keep",
                ),
            ],
            vec![
                (
                    T(Tool::Select),
                    Icon::Select,
                    "Select",
                    "",
                    "Click an object to select it",
                ),
                (
                    T(Tool::Move),
                    Icon::Move,
                    "Move",
                    "T",
                    "Drag its arrows or square to move the selection",
                ),
                (
                    T(Tool::Rotate),
                    Icon::Rotate,
                    "Rotate",
                    "R",
                    "Drag its rings to turn the selection",
                ),
                (
                    T(Tool::Scale),
                    Icon::Scale,
                    "Scale",
                    "S",
                    "Drag its handles or middle box to resize the selection",
                ),
                (
                    T(Tool::LayFlat),
                    Icon::LayFlat,
                    "Lay flat",
                    "",
                    "Click the face that should rest on the plate",
                ),
                (
                    StripAction::More,
                    Icon::MoreTools,
                    "More tools",
                    "",
                    "Mirror, measure and drain holes",
                ),
            ],
        ];
        if self.screen == Screen::Prepare {
            groups.push(vec![
                (
                    T(Tool::AddSupport),
                    Icon::SupportAdd,
                    "Add supports",
                    "",
                    "Click on a model",
                ),
                (
                    T(Tool::RemoveSupport),
                    Icon::SupportRemove,
                    "Remove supports",
                    "",
                    "Click a support",
                ),
                (
                    T(Tool::PaintSupport),
                    Icon::Paint,
                    "Paint supports",
                    "",
                    "Drag over a model; Shift+drag erases",
                ),
            ]);
        }
        groups.push(vec![(
            Fit,
            Icon::Fit,
            "Fit view",
            "F",
            "Fit the models in the view",
        )]);
        groups
    }

    /// The left sidebar (see [`crate::sidebar`]): a panel as wide as it is
    /// open, its buttons sliding out to the left with its right side as
    /// it closes, its drag edge once fully open, and while closed the
    /// card that peeks in from the window's left edge. Gives back how far
    /// open it is, and where the peeking card is while it shows.
    fn left_sidebar(&mut self, ui: &mut egui::Ui) -> (f32, Option<egui::Rect>) {
        let ctx = ui.ctx().clone();
        let w = crate::sidebar::width(self, ctx.content_rect().width());
        let shown = crate::sidebar::shown(self, &ctx);
        // Below the title bar and above the status bar.
        let rows = ui.available_rect_before_wrap();
        if shown > 0.0 {
            let panel = egui::Panel::left("strip")
                .resizable(false)
                .exact_size((w * shown).max(1.0))
                .frame(Surface::bar())
                .show_separator_line(false)
                .show(ui, |ui| {
                    let rect = ui.max_rect();
                    ui.set_clip_rect(rect.intersect(ui.clip_rect()));
                    let column = egui::Rect::from_x_y_ranges(
                        egui::Rangef::new(rect.right() - w, rect.right()),
                        rect.y_range(),
                    );
                    self.sidebar_buttons(ui, column);
                });
            if shown >= 1.0 {
                let r = panel.response.rect;
                crate::sidebar::edge(self, &ctx, r.right(), r.y_range());
            }
        }
        // The peek card lines up with the 3-D view's panel.
        let inset = f32::from(space::VIEW_INSET);
        let card = egui::Rect::from_min_size(
            rows.min + egui::vec2(0.0, inset),
            egui::vec2(w, rows.height() - 2.0 * inset),
        );
        let on = crate::sidebar::want_peek(self, &ctx, rows, card);
        let peek = crate::sidebar::peek_amount(&ctx, on);
        let mut peeking = None;
        if shown <= 0.0 && peek > 0.0 {
            peeking = Some(card);
            // From fully out of sight (its edge too) to in place.
            let card = card.translate(egui::vec2(-(w + 16.0) * (1.0 - peek), 0.0));
            egui::Area::new(egui::Id::unique("left sidebar peek"))
                .order(egui::Order::Foreground)
                .fixed_pos(card.min)
                .constrain(false)
                .fade_in(false)
                .show(&ctx, |ui| {
                    let r = radius::CARD;
                    let corners = egui::CornerRadius {
                        nw: 0,
                        ne: r,
                        se: r,
                        sw: 0,
                    };
                    ui.painter().rect(
                        card,
                        corners,
                        color::popout(),
                        ui.visuals().window_stroke,
                        egui::StrokeKind::Inside,
                    );
                    // The card takes the pointer from the view under it.
                    ui.allocate_rect(card, egui::Sense::hover());
                    ui.set_clip_rect(card);
                    self.sidebar_buttons(ui, card);
                });
        }
        (shown, peeking)
    }

    /// The sidebar's buttons in a column at `rect`, with what they do.
    /// Either way (docked or peeking) they are the same controls, so
    /// agents and screen readers see each tool once.
    fn sidebar_buttons(&mut self, ui: &mut egui::Ui, rect: egui::Rect) {
        let groups = self.strip_groups();
        let buttons: usize = groups.iter().map(Vec::len).sum();
        // Settings is one more button, in a group of its own at the bottom.
        let size = layout::strip_button(rect.height() - 12.0, buttons + 1, groups.len() + 1);
        let id = egui::Id::unique("left strip");
        let column = self.strip_column(ui, &groups, rect, size, rect.width(), id.with("column"));
        self.tour.import_rect = column.files;
        self.tour.tools_rect = column.tools;
        if let Some(more) = &column.more {
            crate::menus::popup(more)
                .align(egui::RectAlign::RIGHT_START)
                .gap(6.0)
                .show(|ui| self.more_tools(ui));
        }
        if let Some(settings) = &column.settings {
            crate::menus::popup(settings)
                .align(egui::RectAlign::RIGHT_END)
                .gap(6.0)
                .show(|ui| crate::settings_ui::items(self, ui));
        }
        match column.clicked {
            Some(StripAction::Tool(t)) => self.tool = t,
            Some(StripAction::Printer) => self.screen = Screen::Printer,
            Some(StripAction::Import) => self.import_dialog(),
            Some(StripAction::Library) => self.library.open = !self.library.open,
            Some(StripAction::Fit) => self.fit_view(),
            // Their pop-outs open from the button's own response.
            Some(StripAction::More | StripAction::Settings) | None => {}
        }
    }

    /// The icon and English name of tool `t`, as the strip or its "More
    /// tools" pop-out shows it.
    fn tool_name(&self, t: Tool) -> Option<(Icon, &'static str)> {
        self.strip_groups()
            .into_iter()
            .flatten()
            .find_map(|(a, icon, name, _, _)| (a == StripAction::Tool(t)).then_some((icon, name)))
            .or_else(|| {
                MORE_TOOLS
                    .iter()
                    .find(|m| m.0 == t)
                    .map(|&(_, icon, name, _, _)| (icon, name))
            })
    }

    /// Each mode that stays on until it is turned off, a tool other than
    /// Select and Skeleton view, named on a chip over the view with the
    /// key that ends it: a click on the chip ends it too. So a key pressed
    /// by mistake never leaves the view acting oddly without a word.
    /// `top`: under the tool's hint, so neither covers the other.
    fn mode_chips(&mut self, ui: &mut egui::Ui, rect: egui::Rect, top: f32) {
        let mut chips: Vec<(Icon, String, bool)> = Vec::new();
        if self.tool != Tool::Select
            && let Some((icon, name)) = self.tool_name(self.tool)
        {
            let tool = crate::i18n::trf("{} tool", &[&tr(name)]);
            chips.push((
                icon,
                crate::i18n::trf("{} · Esc for Select", &[&tool]),
                false,
            ));
        }
        if self.skeleton {
            let key = crate::keymap::key_text(
                &self.settings.prefs.shortcuts,
                crate::keymap::Action::Skeleton,
            );
            let text = if key.is_empty() {
                tr("Skeleton view").to_string()
            } else {
                crate::i18n::trf("Skeleton view · {} to turn off", &[&key])
            };
            chips.push((Icon::Eye, text, true));
        }
        if chips.is_empty() {
            return;
        }
        let area = egui::Rect::from_min_size(
            egui::pos2(rect.left() + 12.0, top),
            egui::vec2(
                (rect.width() - 24.0).max(0.0),
                crate::ui_kit::tokens::size::ROW_H,
            ),
        );
        ui.scope_builder(
            egui::UiBuilder::new()
                .max_rect(area)
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
            |ui| {
                for (icon, text, skeleton) in chips {
                    let r = Button::words(text)
                        .icon(icon)
                        .show(ui)
                        .on_hover_text(tr("Click to turn it off"));
                    if r.clicked() {
                        if skeleton {
                            self.skeleton = false;
                        } else {
                            self.tool = Tool::Select;
                        }
                    }
                }
            },
        );
    }

    /// The "More tools" pop-out: one menu row per tool, its icon, name and
    /// key as the strip's own rows have them; the tool in use stays lit.
    fn more_tools(&mut self, ui: &mut egui::Ui) {
        for (tool, icon, name, key, tip) in MORE_TOOLS {
            let name = tr(name);
            let resp = crate::menus::Item::new(name)
                .icon(icon)
                .key(key)
                .chosen(self.tool == tool)
                .show(ui)
                .accessible_name(crate::i18n::trf("{} tool", &[&name]))
                .on_hover_text(tr(tip));
            if resp.clicked() {
                self.tool = tool;
                ui.close();
            }
        }
    }

    /// Lay out the strip's buttons in a column `width` wide from the top of
    /// `rect`, with Settings pinned at its bottom.
    fn strip_column(
        &self,
        ui: &mut egui::Ui,
        groups: &[Vec<StripItem>],
        rect: egui::Rect,
        size: f32,
        width: f32,
        id: egui::Id,
    ) -> StripColumn {
        let margin = (layout::STRIP_W - size) / 2.0;
        let mut y = rect.top() + 6.0;
        let mut column = StripColumn::default();
        let bottom = (
            StripAction::Settings,
            Icon::Gear,
            "Settings",
            "",
            "Preferences, language and backups",
        );
        let rows = groups
            .iter()
            .enumerate()
            .flat_map(|(g, group)| {
                group
                    .iter()
                    .enumerate()
                    .map(move |(i, item)| (g > 0 && i == 0, *item))
            })
            .chain(std::iter::once((false, bottom)));
        for (gap, (action, icon, name, key, tip)) in rows {
            if gap {
                // A short hairline in the middle of the gap, so groups
                // read as groups rather than as uneven spacing.
                let mid = y + (layout::STRIP_GROUP_GAP - 2.0 * layout::STRIP_GAP) / 2.0;
                // Across the row in the open sidebar, a short dash under
                // an icon alone.
                let ends = if width > layout::STRIP_W {
                    rect.left() + margin + 8.0..=rect.left() + width - margin - 8.0
                } else {
                    let inset = rect.left() + margin + size * 0.25;
                    inset..=inset + size * 0.5
                };
                ui.painter().hline(
                    ends,
                    mid.round() + 0.5,
                    egui::Stroke::new(1.0, color::hairline()),
                );
                y += layout::STRIP_GROUP_GAP - layout::STRIP_GAP;
            }
            if action == StripAction::Settings {
                y = y.max(rect.bottom() - 6.0 - size);
            }
            let (name, tip) = (tr(name), tr(tip));
            let on = match action {
                StripAction::Tool(t) => self.tool == t,
                StripAction::Printer => self.screen == Screen::Printer,
                StripAction::Library => self.library.open,
                StripAction::More => MORE_TOOLS.iter().any(|m| m.0 == self.tool),
                StripAction::Import | StripAction::Fit | StripAction::Settings => false,
            };
            let row = egui::Rect::from_min_size(
                egui::pos2(rect.left() + margin, y),
                egui::vec2((width - 2.0 * margin).max(size), size),
            );
            // Open rows show the name and key, so the tip says only
            // what the tool does; it sits beside the strip, clear of
            // the rows below.
            let tip = if row.width() > layout::STRIP_W {
                egui::WidgetText::from(tip)
            } else {
                Keycap::after(&format!("{name}: {tip}"), key)
            };
            let mut resp = icons::strip_row(ui, row, id.with(name), icon, on, name, key);
            if let StripAction::Tool(_) = action {
                // Apart from the panels' buttons of the same name.
                resp = resp.accessible_name(crate::i18n::trf("{} tool", &[&name]));
            }
            if !egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&resp)) {
                Tooltip::beside(&resp, egui::RectAlign::RIGHT, 10.0, |ui| ui.label(tip));
            }
            if matches!(action, StripAction::Import | StripAction::Library) {
                column.files = Some(column.files.map_or(resp.rect, |r| r.union(resp.rect)));
            }
            if matches!(action, StripAction::Tool(_) | StripAction::More) {
                column.tools = Some(column.tools.map_or(resp.rect, |r| r.union(resp.rect)));
            }
            if resp.clicked() {
                column.clicked = Some(action);
            }
            match action {
                StripAction::More => column.more = Some(resp),
                StripAction::Settings => column.settings = Some(resp),
                _ => {}
            }
            y += size + layout::STRIP_GAP;
        }
        column
    }

    /// Where the scale card lies: flat on the plate, in front of the
    /// models' left side (or at the middle of an empty plate).
    pub fn scale_card_place(&self) -> Mat4 {
        let b = self.scene.bounds();
        let at = if b.min.x <= b.max.x && b.max.x.is_finite() {
            Vec3::new(b.min.x, b.min.y - SCALE_CARD_MM[1] - SCALE_CARD_GAP_MM, 0.0)
        } else {
            Vec3::new(-SCALE_CARD_MM[0] / 2.0, -SCALE_CARD_MM[1] / 2.0, 0.0)
        };
        Mat4::translation(at)
    }

    /// The view effects the preferences ask for (no shadows in the print
    /// simulator, where the plate hangs above the part).
    pub(crate) fn view_effects(&self) -> crate::viewport::ViewEffects {
        let p = &self.settings.prefs;
        crate::viewport::ViewEffects {
            shadows: p.view_shadows && !crate::simulator::active(self),
            ambient_occlusion: p.view_ambient_occlusion,
            vignette: p.view_vignette,
            shadow_color: color::plate_shadow(),
        }
    }

    pub(crate) fn draw_items(&mut self) -> Vec<DrawItem> {
        let mut items = Vec::new();
        items.extend(crate::plate_grid::draw_item(self));
        if let Some((id, wire)) = self.low_detail.wire()
            && let Some(o) = self.scene.object(id)
        {
            items.push(DrawItem {
                mesh: wire,
                transform: o.transform,
                color: color::WIREFRAME,
                unlit: true,
                ignore_clip: false,
                lines: true,
                tint_overhangs: false,
                casts_shadow: false,
                marks_outside: false,
            });
        }
        if self.scale_card {
            items.push(DrawItem {
                mesh: scale_card_mesh(),
                transform: self.scale_card_place(),
                color: color::SCALE_CARD,
                unlit: false,
                ignore_clip: true,
                lines: false,
                tint_overhangs: false,
                casts_shadow: false,
                marks_outside: false,
            });
        }
        // What lies outside the printable volume is marked red by the 3-D
        // view itself, part by part (see `FrameSettings::outside`).
        let mut wired = Vec::new();
        // While painting, the painted area is the one blue on a model.
        let painting = self.tool == Tool::PaintSupport;
        let picked = self.picked_hole();
        for o in self.scene.objects.iter().filter(|o| o.visible) {
            let selected = self.is_selected(o.id) && !painting;
            let color = match o.kind {
                ObjectKind::Model if selected => color::model_selected(),
                ObjectKind::Model => color::model(),
                ObjectKind::Hole if picked == Some(o.id) => color::hole_selected(),
                ObjectKind::Hole => color::HOLE,
                ObjectKind::Support => color::support(),
                ObjectKind::Raft => color::raft(),
            };
            let mut color = color;
            // See-through also while Contact depth is edited, so the tips
            // going into the model show.
            if (self.skeleton || crate::supports::peeking(self)) && o.kind == ObjectKind::Model {
                color[3] = color::SKELETON_ALPHA;
            }
            let mesh = self
                .low_detail
                .shown_mesh(o.id)
                .unwrap_or_else(|| o.mesh.clone());
            // The simplified preview draws its own wireframe.
            if self.wireframe
                && o.kind == ObjectKind::Model
                && self.low_detail.wire().is_none_or(|(id, _)| id != o.id)
            {
                wired.push(mesh.clone());
                items.push(DrawItem {
                    mesh: self.wires.of(&mesh),
                    transform: o.transform,
                    color: color::WIREFRAME,
                    unlit: true,
                    ignore_clip: false,
                    lines: true,
                    tint_overhangs: false,
                    casts_shadow: false,
                    marks_outside: false,
                });
            }
            items.push(DrawItem {
                mesh,
                transform: o.transform,
                color,
                unlit: false,
                ignore_clip: false,
                lines: false,
                tint_overhangs: o.kind == ObjectKind::Model,
                casts_shadow: o.kind != ObjectKind::Hole,
                marks_outside: o.kind != ObjectKind::Hole && self.plate_drop.is_none(),
            });
            if let Some(inner) = &o.hollow_inner
                && !self.skeleton
            {
                items.push(DrawItem {
                    mesh: inner.clone(),
                    transform: o.transform,
                    color: color::HOLLOW_INNER,
                    unlit: false,
                    ignore_clip: false,
                    lines: false,
                    tint_overhangs: false,
                    casts_shadow: false,
                    marks_outside: true,
                });
            }
        }
        let hovered = if self.tool == Tool::RemoveSupport || self.picks_supports() {
            self.supports.hovered
        } else {
            None
        };
        if self.screen == Screen::Prepare {
            let blockers = self
                .scene
                .objects
                .iter()
                .filter(|o| o.visible)
                .flat_map(|o| {
                    o.hollow_blockers
                        .iter()
                        .map(|b| (b.on_plate(&o.transform), b.shape))
                });
            for ((c, r), shape) in blockers {
                items.push(DrawItem {
                    mesh: self.hollow.blocker_mesh(crate::panels::hollow_shape(shape)),
                    transform: Mat4::translation(c) * Mat4::scale(Vec3::new(r, r, r)),
                    color: color::BLOCKER,
                    unlit: false,
                    ignore_clip: false,
                    lines: false,
                    tint_overhangs: false,
                    casts_shadow: false,
                    marks_outside: false,
                });
            }
        }
        if let Some(m) = crate::model_ops::cut_preview(self) {
            items.push(DrawItem {
                mesh: m,
                transform: Mat4::IDENTITY,
                color: color::CUT_PLANE,
                unlit: true,
                ignore_clip: false,
                lines: false,
                tint_overhangs: false,
                casts_shadow: false,
                marks_outside: false,
            });
        }
        if let Some(m) = crate::support_tools::paint_overlay(self) {
            items.push(DrawItem {
                mesh: m,
                transform: Mat4::IDENTITY,
                color: color::PAINT,
                unlit: false,
                ignore_clip: false,
                lines: false,
                tint_overhangs: false,
                casts_shadow: false,
                marks_outside: false,
            });
        }
        // Supports a repair just removed: outlined for a moment.
        if let Some(gone) = self.print_fixes.outline() {
            wired.push(gone.clone());
            items.push(DrawItem {
                mesh: self.wires.of(&gone),
                transform: Mat4::IDENTITY,
                color: color::SUPPORT_INSIDE,
                unlit: true,
                ignore_clip: false,
                lines: true,
                tint_overhangs: false,
                casts_shadow: false,
                marks_outside: false,
            });
        }
        let show = self.supports.edit.show_supports;
        let selected: Vec<bool> = (0..self.scene.supports.len())
            .map(|i| crate::support_tools::is_selected(self, i))
            .collect();
        let inside: Vec<bool> = self
            .scene
            .supports
            .iter()
            .map(|s| self.supports.edit.inside.contains(&s.id))
            .collect();
        let tag_hidden: Vec<bool> = self
            .scene
            .supports
            .iter()
            .map(|s| crate::support_filters::hidden(self, s))
            .collect();
        let flag = |v: &[bool], i: usize| v.get(i).copied().unwrap_or(false);
        // Coloured by how much the model needs each tip, where placement
        // rated it.
        let need: Vec<Option<f64>> = self
            .scene
            .supports
            .iter()
            .map(|s| s.need.filter(|_| self.supports.colour_by_need && s.auto))
            .collect();
        // Supports in the plain colour are drawn merged in groups; the
        // others (hovered, selected, inside a model, coloured by need) one
        // by one.
        let n = self.scene.supports.len();
        let plain: Vec<bool> = (0..n)
            .map(|i| {
                show && !flag(&tag_hidden, i)
                    && hovered != Some(i)
                    && !flag(&selected, i)
                    && !flag(&inside, i)
                    && need.get(i).is_none_or(Option::is_none)
            })
            .collect();
        for mesh in crate::supports::plain_groups(self, &plain) {
            items.push(DrawItem {
                mesh,
                transform: Mat4::IDENTITY,
                color: color::support(),
                unlit: false,
                ignore_clip: false,
                lines: false,
                tint_overhangs: false,
                casts_shadow: true,
                marks_outside: true,
            });
        }
        // A support being dragged shows where it would go, built alone.
        let preview = crate::support_drag::preview(self);
        let built = crate::supports::shown(self);
        for (i, m) in built.supports.iter().enumerate() {
            let moving = preview.as_ref().filter(|(j, _, _)| *j == i);
            let (m, poor) = moving.map_or((m, false), |(_, mesh, poor)| (mesh, *poor));
            if m.triangles.is_empty() || !show || flag(&tag_hidden, i) || flag(&plain, i) {
                continue;
            }
            let color = if poor {
                color::SUPPORT_INSIDE
            } else if hovered == Some(i) {
                color::support_hover()
            } else if flag(&selected, i) {
                color::support_selected()
            } else if flag(&inside, i) {
                color::SUPPORT_INSIDE
            } else if let Some(n) = need.get(i).copied().flatten() {
                color::support_need(n)
            } else {
                color::SUPPORT_INSIDE
            };
            items.push(DrawItem {
                mesh: m.clone(),
                transform: Mat4::IDENTITY,
                color,
                unlit: false,
                ignore_clip: false,
                lines: false,
                tint_overhangs: false,
                casts_shadow: true,
                marks_outside: true,
            });
        }
        for (_, m) in &built.rafts {
            items.push(DrawItem {
                mesh: m.clone(),
                transform: Mat4::IDENTITY,
                color: color::raft(),
                unlit: false,
                ignore_clip: false,
                lines: false,
                tint_overhangs: false,
                casts_shadow: true,
                marks_outside: true,
            });
        }
        items.extend(crate::simulator::items(self));
        items.extend(crate::pixel_layer::item(self));
        self.wires.retain(&wired);
        items
    }

    /// Floating controls for the section view.
    fn section_bar(&mut self, ctx: &egui::Context, rect: egui::Rect) {
        egui::Area::new(egui::Id::unique("section view bar"))
            .fixed_pos(rect.left_top() + egui::vec2(12.0, 12.0))
            .show(ctx, |ui| {
                // A pop-out over the view, as the plates bar.
                Surface::window(ui.style())
                    .corner_radius(radius::CARD)
                    .inner_margin(egui::Margin::symmetric(8, 5))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(Text::muted(tr("Section")));
                            for (k, a) in ["X", "Y", "Z"].iter().enumerate() {
                                if theme::in_row(
                                    segmented::toggle(ui, self.clip.axis == k, a),
                                    "Section",
                                    a,
                                )
                                .clicked()
                                    && self.clip.axis != k
                                {
                                    self.clip.axis = k;
                                    self.clip.at_mm = self.clip_range().1;
                                    self.clip.from_mm = f64::NEG_INFINITY;
                                }
                            }
                            let (lo, hi) = self.clip_range();
                            ui.spacing_mut().slider_width = 140.0;
                            // Named themselves, not by a label: a slider's
                            // number box takes its name from the slider.
                            let mut from = self.clip.from_mm.max(lo);
                            if ui
                                .add(
                                    egui::Slider::new(&mut from, lo..=hi)
                                        .custom_parser(crate::limits::parse)
                                        .suffix(" mm")
                                        .max_decimals(1),
                                )
                                .accessible_name(tr("Section bottom"))
                                .on_hover_text(tr(
                                    "Hide everything below this too (Option+PgDn / PgUp)",
                                ))
                                .changed()
                            {
                                self.clip.from_mm = if from <= lo {
                                    f64::NEG_INFINITY
                                } else {
                                    from.min(self.clip.at_mm)
                                };
                            }
                            if ui
                                .add(
                                    egui::Slider::new(&mut self.clip.at_mm, lo..=hi)
                                        .custom_parser(crate::limits::parse)
                                        .suffix(" mm")
                                        .max_decimals(1),
                                )
                                .accessible_name(tr("Section"))
                                .changed()
                            {
                                self.clip.from_mm = self.clip.from_mm.min(self.clip.at_mm);
                            }
                            if self.clip.axis == 2
                                && segmented::toggle(ui, self.pixel_perfect, "Pixels")
                                    .accessible_name(tr("Section pixels"))
                                    .on_hover_text(tr(
                                        "Show the cut as the pixels the printer lights at this height",
                                    ))
                                    .clicked()
                            {
                                self.pixel_perfect = !self.pixel_perfect;
                            }
                            if segmented::toggle(ui, self.clip.invert, "Invert")
                                .accessible_name(tr("Invert section"))
                                .on_hover_text(tr(
                                    "Show what lies outside the cuts instead of between them",
                                ))
                                .clicked()
                            {
                                self.clip.invert = !self.clip.invert;
                            }
                            if Button::new("Close").show(ui).on_hover_text(tr("Home")).clicked() {
                                self.clip.on = false;
                            }
                        });
                    });
            });
    }

    /// Paint what a finished lasso loop encloses on the selected model (or
    /// the model under the loop's start).
    fn finish_lasso(&mut self, poly: &[egui::Pos2], rect: egui::Rect, aspect: f64, erase: bool) {
        let Some(vp) = &self.viewport else { return };
        let cam = vp.camera;
        let ndc_of = |p: egui::Pos2| {
            [
                f64::from((p.x - rect.left()) / rect.width() * 2.0 - 1.0),
                f64::from(1.0 - (p.y - rect.top()) / rect.height() * 2.0),
            ]
        };
        let model = self
            .selected
            .filter(|id| {
                self.scene
                    .object(*id)
                    .is_some_and(|o| o.kind == ObjectKind::Model)
            })
            .or_else(|| {
                let (o, dir) = cam.ray(ndc_of(*poly.first()?), aspect);
                self.pick(o, dir).map(|(id, _, _)| id)
            });
        let Some(model) = model else {
            self.message = Some((
                tr("Select a model, then draw the lasso round an area of it").into(),
                true,
            ));
            return;
        };
        let to_screen = |p: Vec3| {
            cam.project(p, aspect).map(|[x, y]| {
                egui::pos2(
                    rect.left() + ((x + 1.0) / 2.0) as f32 * rect.width(),
                    rect.top() + ((1.0 - y) / 2.0) as f32 * rect.height(),
                )
            })
        };
        let n = crate::support_tools::lasso(self, model, poly, cam.eye(), to_screen, erase);
        self.message = Some((
            format!(
                "{} {n} triangle(s)",
                if erase { "Unpainted" } else { "Painted" }
            ),
            false,
        ));
    }

    /// Where card `id` goes in the 3-D view's lower left corner: the part
    /// of the view it floats in (left of the layer bar) and its bottom edge.
    /// Clear of the plate strip, the summary, the ruler, the problems card
    /// and the cards below it in the corner, and never up over the view
    /// cube, unless a window too small for the stack and the problems card
    /// leaves no other room.
    pub fn left_card(&self, ctx: &egui::Context, id: egui::Id) -> Option<(egui::Rect, f32)> {
        use crate::layout::CARD_MARGIN;
        let full = self.view_rect?;
        let view = crate::layer_bar::beside(self, full);
        let span = crate::layout::card_span(view, egui::Align2::LEFT_BOTTOM);
        let cube = crate::view_tools::cube_area(full);
        let mut top = if cube.x_range().intersects(span) {
            crate::view_tools::below_cube(full)
        } else {
            view.top() + CARD_MARGIN
        };
        // A problems card under the stack keeps its least room.
        if let Some(card) = self.problems.rect.filter(|c| c.x_range().intersects(span)) {
            let room = card.bottom() - crate::problems::MIN_ROOM - CARD_MARGIN;
            top = top
                .min(room - self.left_cards.height_last())
                .max(view.top() + CARD_MARGIN);
        }
        let below = [
            self.strip_rect,
            self.info_rect,
            self.ruler_rect,
            self.problems.rect,
        ];
        let bottom = self
            .left_cards
            .bottom(ctx, id, view, top, below.into_iter().flatten());
        Some((view, bottom))
    }

    fn viewport_ui(&mut self, ui: &mut egui::Ui) {
        let rect = ui.available_rect_before_wrap();
        self.view_rect = Some(rect);
        crate::view_tools::glide(self, ui.ctx());
        let response = ui.allocate_rect(rect, egui::Sense::click_and_drag());
        // A measurement shows as the view's value, for screen readers and
        // agents as well as on screen.
        let measured = crate::edit::measure_text(self);
        response.widget_info(|| {
            let mut info = egui::WidgetInfo::labeled(egui::Role::Canvas, true, tr("3-D view"));
            info.current_text_value = measured.clone();
            info
        });
        let ppp = crate::performance::view_pixels_per_point(
            &self.settings.prefs,
            ui.ctx().pixels_per_point(),
        );
        let size_px = [(rect.width() * ppp) as u32, (rect.height() * ppp) as u32];
        let aspect = f64::from(rect.width()) / f64::from(rect.height().max(1.0));

        // Input.
        let hover = response.hover_pos();
        let ndc_of = |p: egui::Pos2| {
            [
                f64::from((p.x - rect.left()) / rect.width() * 2.0 - 1.0),
                f64::from(1.0 - (p.y - rect.top()) / rect.height() * 2.0),
            ]
        };
        if let Some(vp) = &mut self.viewport
            && zoom_and_pan(vp, ui, &response, rect)
        {
            self.actual_size = false;
        }
        let primary_drag = response.dragged_by(egui::PointerButton::Primary);
        let press = ui.input(|i| i.pointer.press_origin());
        // The move, rotate and scale tools act only through their grips:
        // drag an arrow, a ring, a handle, the square or the box. A drag
        // that starts anywhere else, on the model too, turns the view as
        // it does with no tool.
        if response.drag_started_by(egui::PointerButton::Primary)
            && matches!(self.tool, Tool::Move | Tool::Rotate | Tool::Scale)
            && self.screen != Screen::Preview
            && let Some(p) = press
        {
            crate::view_tools::start_axis_drag(self, rect, p);
        }
        // Over a grip, the hand says it can be taken.
        if self.screen != Screen::Preview
            && (self.axis_drag.is_some()
                || hover.is_some_and(|p| {
                    !primary_drag && crate::view_tools::grip_at(self, rect, p).is_some()
                }))
        {
            ui.ctx().set_cursor_icon(if self.axis_drag.is_some() {
                egui::CursorIcon::Grabbing
            } else {
                egui::CursorIcon::Grab
            });
        }
        // Add-support tool: a drag that starts on a model draws supports.
        if response.drag_started_by(egui::PointerButton::Primary)
            && self.tool == Tool::AddSupport
            && self.supports.edit.draw
            && let (Some(p), Some(vp)) = (press, &self.viewport)
        {
            let (o, dir) = vp.camera.ray(ndc_of(p), aspect);
            if let Some((id, hit, n)) = self.pick(o, dir)
                && self
                    .scene
                    .object(id)
                    .is_some_and(|o| o.kind == ObjectKind::Model)
            {
                crate::support_tools::start_stroke(self);
                crate::support_tools::stroke_to(self, id, hit, n);
            }
        }
        // Drain hole tool: a drag that starts on a hole moves it.
        if response.drag_started_by(egui::PointerButton::Primary)
            && self.tool == Tool::DrainHole
            && let (Some(p), Some(vp)) = (press, &self.viewport)
        {
            let (o, dir) = vp.camera.ray(ndc_of(p), aspect);
            crate::panels::grab_drain_hole(self, o, dir);
        }
        // Keep-solid tool: a drag that starts on a model paints solid regions.
        if response.drag_started_by(egui::PointerButton::Primary)
            && self.tool == Tool::Blocker
            && let (Some(p), Some(vp)) = (press, &self.viewport)
        {
            let (o, dir) = vp.camera.ray(ndc_of(p), aspect);
            self.hollow.painting = self.pick(o, dir).is_some();
            if self.hollow.painting {
                // The whole drag is one undo step (dropped if it changes nothing).
                self.checkpoint();
                self.hollow.painted = false;
            }
        }
        // Select-support tool: drag a selected support's tip, bend or base.
        if response.drag_started_by(egui::PointerButton::Primary)
            && self.picks_supports()
            // Where the button went down: a drag starts only once the
            // pointer has moved some way from it.
            && let Some(p) = ui.input(|i| i.pointer.press_origin())
            && let Some(h) = crate::support_drag::handle_at(
                self,
                p,
                rect,
                ui.input(|i| i.modifiers.alt),
            )
        {
            crate::support_drag::start(self, h);
        }
        if primary_drag {
            if self.axis_drag.is_some() {
                if let (Some(o), Some(p)) = (press, response.interact_pointer_pos()) {
                    let snap = ui.input(|i| i.modifiers.shift);
                    crate::view_tools::drag_axis(self, p - o, snap);
                }
            } else if self.supports.edit.dragging.is_some()
                && let (Some(p), Some(vp)) = (response.interact_pointer_pos(), &self.viewport)
            {
                let (o, dir) = vp.camera.ray(ndc_of(p), aspect);
                crate::support_drag::drag_to(self, o, dir);
            } else if let (Some(_), Some(p), Some(vp)) = (
                self.hollow.moving_hole,
                response.interact_pointer_pos(),
                &self.viewport,
            ) {
                let (o, dir) = vp.camera.ray(ndc_of(p), aspect);
                crate::panels::drag_drain_hole(self, o, dir);
            } else if self.tool == Tool::PaintSupport
                && self.supports.edit.paint_mode == crate::support_tools::PaintMode::Lasso
            {
                if let Some(p) = response.interact_pointer_pos() {
                    let l = &mut self.supports.edit.lasso;
                    if l.last().is_none_or(|q| q.distance(p) > 2.0) {
                        l.push(p);
                    }
                }
            } else if self.tool == Tool::PaintSupport {
                if let Some(p) = response.interact_pointer_pos() {
                    // Paint along the whole stroke since the last frame, not
                    // only where the pointer is now.
                    let from = p - response.drag_delta();
                    let steps = ((p - from).length() / 4.0).ceil().max(1.0) as usize;
                    let erase = ui.input(|i| i.modifiers.shift);
                    for k in 1..=steps {
                        let q = from + (p - from) * (k as f32 / steps as f32);
                        let Some(vp) = &self.viewport else { break };
                        let (o, dir) = vp.camera.ray(ndc_of(q), aspect);
                        crate::support_tools::paint(self, o, dir, erase);
                    }
                }
            } else if self.hollow.painting {
                if let Some(p) = response.interact_pointer_pos() {
                    let from = p - response.drag_delta();
                    let steps = ((p - from).length() / 3.0).ceil().max(1.0) as usize;
                    let erase = ui.input(|i| i.modifiers.shift);
                    for k in 1..=steps {
                        let q = from + (p - from) * (k as f32 / steps as f32);
                        let Some(vp) = &self.viewport else { break };
                        let (o, dir) = vp.camera.ray(ndc_of(q), aspect);
                        if let Some((id, hit, _)) = self.pick(o, dir) {
                            if erase {
                                crate::panels::remove_blockers_at(self, id, hit, true);
                            } else {
                                crate::panels::paint_blocker(self, id, hit);
                            }
                        }
                    }
                }
            } else if self.supports.edit.stroke.is_some() {
                if let Some(p) = response.interact_pointer_pos() {
                    // Along the whole movement since the last frame.
                    let from = p - response.drag_delta();
                    let steps = ((p - from).length() / 3.0).ceil().max(1.0) as usize;
                    for k in 1..=steps {
                        let q = from + (p - from) * (k as f32 / steps as f32);
                        let Some(vp) = &self.viewport else { break };
                        let (o, dir) = vp.camera.ray(ndc_of(q), aspect);
                        if let Some((id, hit, n)) = self.pick(o, dir) {
                            crate::support_tools::stroke_to(self, id, hit, n);
                        }
                    }
                }
            } else if let Some(vp) = &mut self.viewport {
                let d = response.drag_delta();
                vp.camera.orbit(f64::from(d.x), f64::from(d.y));
            }
        }
        // Over another plate, that plate lights up: they land there.
        if primary_drag && self.plates.count() > 1 {
            self.plate_drop = self
                .dragged_from()
                .and_then(|from| crate::plates::drop_target_of(self, &from));
        }
        if response.drag_stopped() {
            if let Some(from) = self.dragged_from() {
                crate::plates::drop_dragged(self, &from);
            }
            self.axis_drag = None;
            self.end_drag_gesture();
            crate::support_drag::finish(self);
            crate::support_tools::end_stroke(self);
            if std::mem::take(&mut self.hollow.painting) && !self.hollow.painted {
                self.drop_checkpoint();
            }
            self.hollow.moving_hole = None;
            if !self.supports.edit.lasso.is_empty() {
                let poly = std::mem::take(&mut self.supports.edit.lasso);
                self.finish_lasso(&poly, rect, aspect, ui.input(|i| i.modifiers.shift));
            }
        }
        if response.secondary_clicked()
            && let (Some(p), Some(vp)) = (response.interact_pointer_pos(), &self.viewport)
        {
            use crate::context_menu::Target;
            let (o, dir) = vp.camera.ray(ndc_of(p), aspect);
            let support = if self.screen == Screen::Prepare {
                crate::supports::pick(self, o, dir)
            } else {
                None
            };
            let target = match (support, self.pick(o, dir)) {
                (Some((i, _)), _) => Target::Support(i),
                (None, Some((id, _, _))) => match self.scene.object(id).map(|o| o.kind) {
                    Some(ObjectKind::Hole) => Target::Hole(id),
                    _ => Target::Model(self.scene.attached.get(&id).copied().unwrap_or(id)),
                },
                (None, None) => Target::Empty,
            };
            crate::context_menu::right_clicked(self, target);
        }
        crate::menus::context_menu(&response, |ui| crate::context_menu::menu(self, ui));
        let additive = ui.input(|i| i.modifiers.shift || i.modifiers.command);
        // A click on a grip (pressed and let go without moving) keeps the
        // selection: it was aimed at the grip, not at what lies behind it.
        let on_grip = self.screen != Screen::Preview
            && response
                .interact_pointer_pos()
                .is_some_and(|p| crate::view_tools::grip_at(self, rect, p).is_some());
        if response.clicked()
            && !on_grip
            && let (Some(p), Some(vp)) = (response.interact_pointer_pos(), &self.viewport)
        {
            let (o, dir) = vp.camera.ray(ndc_of(p), aspect);
            let hit = self.pick(o, dir);
            // With the move, rotate, scale or mirror tool a support is
            // still taken by a click, the tool giving way to Select: a
            // support never ignores a click without a word.
            let transforming = self.screen == Screen::Prepare
                && matches!(
                    self.tool,
                    Tool::Move | Tool::Rotate | Tool::Scale | Tool::Mirror
                );
            let support =
                if self.tool == Tool::RemoveSupport || self.picks_supports() || transforming {
                    crate::supports::pick(self, o, dir)
                } else {
                    None
                };
            // Picking supports, the nearer of a support and a model wins.
            let support_first = support
                .is_some_and(|(_, t)| hit.is_none_or(|(_, p, _)| t <= (p - o).length() + 1e-6));
            // Another plate (or what is on it) nearer than anything on
            // this one: that plate is worked on next.
            let nearest = hit
                .map(|(_, p, _)| (p - o).length())
                .into_iter()
                .chain(support.map(|(_, t)| t))
                .chain(crate::all_plates::live_floor_at(self, o, dir))
                .fold(f64::INFINITY, f64::min);
            let other = crate::all_plates::plate_at(self, o, dir)
                .filter(|&(_, t)| t < nearest)
                .map(|(i, _)| i);
            if let Some(i) = other {
                crate::all_plates::activate(self, i);
            } else {
                match (self.tool, hit) {
                    _ if transforming && support_first => {
                        self.tool = Tool::Select;
                        crate::support_tools::click(self, support.map(|(i, _)| i), additive);
                    }
                    _ if self.picks_supports() && (support_first || hit.is_none()) => {
                        crate::support_tools::click(self, support.map(|(i, _)| i), additive);
                    }
                    (_, Some((id, _, _))) if self.picks_supports() => {
                        crate::support_tools::click(self, None, additive);
                        self.click_select(id, additive);
                    }
                    (Tool::RemoveSupport, _) => {
                        if let Some((i, _)) = support {
                            crate::supports::remove(self, i);
                        }
                    }
                    (Tool::PaintSupport, _) => {
                        let erase = ui.input(|i| i.modifiers.shift);
                        crate::support_tools::paint(self, o, dir, erase);
                    }
                    (Tool::AddSupport, Some((id, p, n))) => {
                        // Click modifiers: Option for a support on a
                        // support, Control+Option for a mini.
                        use crate::support_tools::AddKind;
                        let kind = ui.input(|i| match (i.modifiers.alt, i.modifiers.ctrl) {
                            (true, true) => AddKind::Mini,
                            (true, false) => AddKind::Branch,
                            _ => self.supports.edit.add_kind,
                        });
                        crate::support_tools::place(self, kind, id, p, n);
                    }
                    // A missed click while placing supports keeps the selection.
                    (Tool::AddSupport, None) => {}
                    (Tool::LayFlat, Some((id, _, n))) => self.lay_flat(id, n),
                    (Tool::Attach, Some((id, p, n))) => crate::attach::click(self, id, p, n),
                    (Tool::Attach, None) => {}
                    (Tool::DrainHole, Some((id, p, n))) => {
                        crate::panels::add_drain_hole(self, id, p, n)
                    }
                    (Tool::Blocker, Some((id, p, _))) => {
                        if ui.input(|i| i.modifiers.shift) {
                            crate::panels::remove_blockers_at(self, id, p, false);
                        } else {
                            crate::panels::add_blocker(self, id, p);
                        }
                    }
                    (Tool::Measure, Some((_, p, _))) => crate::edit::add_measure_point(self, p),
                    (Tool::Measure, None) => {}
                    (Tool::Stamp, Some((id, p, n))) => crate::add_shape::stamp(self, id, p, n),
                    (Tool::Stamp, None) => {}
                    (_, Some((id, _, _))) => self.click_select(id, additive),
                    (_, None) if !additive => self.clear_selection(),
                    (_, None) => {}
                }
            }
        }

        if self.tool == Tool::RemoveSupport || self.picks_supports() {
            self.supports.hovered = match (hover, &self.viewport) {
                (Some(p), Some(vp)) => {
                    let (o, dir) = vp.camera.ray(ndc_of(p), aspect);
                    crate::supports::pick(self, o, dir).map(|(i, _)| i)
                }
                _ => None,
            };
        }

        self.supports.edit.aim = match (self.tool, hover, &self.viewport) {
            (Tool::AddSupport, Some(p), Some(vp)) => {
                let (o, dir) = vp.camera.ray(ndc_of(p), aspect);
                self.pick(o, dir)
                    .filter(|(id, _, _)| {
                        self.scene
                            .object(*id)
                            .is_some_and(|o| o.kind == ObjectKind::Model)
                    })
                    .map(|(_, hit, n)| (hit, n))
            }
            _ => None,
        };

        // Render.
        if self.actual_size
            && let Some(vp) = &mut self.viewport
        {
            let per_mm = self.settings.prefs.screen_points_per_cm / 10.0;
            vp.camera.set_view(0.0, 89.0);
            vp.camera.distance =
                Self::actual_size_distance(f64::from(rect.height()), vp.camera.fov_deg, per_mm);
        }
        let current = crate::panels::current_slice(self);
        let (clip_from, clip_at, clip_axis) = match (current, self.screen) {
            // The print up to the current layer (the whole model while
            // the plate as it is now is sliced).
            (Some(s), Screen::Preview) if !s.layers.is_empty() => {
                let i = self.layer.min(s.layers.len() - 1);
                (f64::NEG_INFINITY, s.layers[i].top_z_mm, 2)
            }
            _ if self.clip.on => (self.clip.from_mm, self.clip.at_mm, self.clip.axis),
            _ => (f64::NEG_INFINITY, f64::INFINITY, 2),
        };
        let clip_invert = self.clip.on && self.clip.invert && self.screen != Screen::Preview;
        let mut items = self.draw_items();
        items.extend(crate::all_plates::draw_items(self));
        let fs = FrameSettings {
            clip_at,
            clip_from,
            clip_axis,
            clip_invert,
            overhang_tint: self.overhang_tint && self.screen != Screen::Preview,
            overhang_deg: 45.0,
            plate: [
                self.printer.size_x_mm,
                self.printer.size_y_mm,
                self.printer.size_z_mm,
            ],
            background: color::view_bg(),
            overhang_color: color::OVERHANG,
            plate_color: color::plate(),
            grid_color: color::plate_grid(),
            effects: self.view_effects(),
            // Not while models are carried over another plate (it is lit).
            outside: if self.plate_drop.is_none() {
                Some(crate::viewport::OutsideMark {
                    color: color::outside(),
                    sides: crate::edit::outside_now(self).sides,
                })
            } else {
                None
            },
            other_plates: crate::all_plates::other_plates(self),
        };
        let upside_down = self.flip_view || crate::simulator::active(self);
        if let Some(vp) = &mut self.viewport {
            vp.camera.upside_down = upside_down;
            let id = vp.render(size_px, &items, &fs);
            let uv = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
            if self.hide_panels {
                ui.painter().image(id, rect, uv, Color32::WHITE);
            } else {
                ui.painter().add(
                    egui::epaint::RectShape::filled(rect, radius::CARD, Color32::WHITE)
                        .with_texture(id, uv),
                );
            }
        } else {
            ui.painter().text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                "3-D view needs a GPU (wgpu)",
                egui::FontId::proportional(16.0),
                color::error(),
            );
        }

        // The lasso being drawn, over the 3-D image.
        if self.supports.edit.lasso.len() > 1 {
            let mut pts = self.supports.edit.lasso.clone();
            pts.push(pts[0]);
            ui.painter().add(egui::Shape::line(
                pts,
                egui::Stroke::new(1.5, color::overlay_text()),
            ));
        }
        if self.clip.on && self.screen == Screen::Prepare {
            self.section_bar(ui.ctx(), rect);
        }
        self.ruler_rect = None;
        if self.actual_size {
            // A 5 cm ruler to check (and calibrate) the scale.
            let cm = self.settings.prefs.screen_points_per_cm as f32;
            let y = rect.bottom() - 24.0;
            // Left of the layer bar on the Preview step.
            let x0 = rect.right() - 20.0 - crate::layer_bar::room(self) - 5.0 * cm;
            let p = ui.painter();
            let stroke = egui::Stroke::new(2.0, color::overlay_text());
            p.line_segment([egui::pos2(x0, y), egui::pos2(x0 + 5.0 * cm, y)], stroke);
            for k in 0..=5 {
                let x = x0 + k as f32 * cm;
                p.line_segment([egui::pos2(x, y - 6.0), egui::pos2(x, y)], stroke);
            }
            let label = p.text(
                egui::pos2(x0, y - 8.0),
                egui::Align2::LEFT_BOTTOM,
                "5 cm (actual size)",
                egui::FontId::proportional(text::HELP_SIZE),
                color::overlay_text(),
            );
            let line = egui::Rect::from_min_max(
                egui::pos2(x0, y - 6.0),
                egui::pos2(x0 + 5.0 * cm, y + 1.0),
            );
            self.ruler_rect = Some(label.union(line));
        }

        // Status overlay, bottom-left, under the
        // scene summary when that is on.
        let lines = if self.scene_info {
            crate::view_tools::scene_info(self)
        } else {
            Vec::new()
        };
        let mut y = rect.bottom() - 10.0;
        self.info_rect = None;
        for l in lines.iter().rev() {
            let r = ui.painter().text(
                egui::pos2(rect.left() + 12.0, y),
                egui::Align2::LEFT_BOTTOM,
                l,
                egui::FontId::proportional(13.0),
                color::overlay_text(),
            );
            self.info_rect = Some(self.info_rect.map_or(r, |i| i.union(r)));
            y -= 17.0;
        }
        let tool_hint = match self.tool {
            Tool::LayFlat => Some("Click the face that should rest on the plate"),
            Tool::Attach => Some(crate::attach::hint(self)),
            Tool::DrainHole => {
                Some("Click on the model where a drain hole should go; drag a hole to move it")
            }
            Tool::Blocker => Some("Click where the model must stay solid when hollowed"),
            Tool::Move => Some(
                "Drag an arrow to move along its axis, or the square to slide over the plate; \
                 drag anywhere else to turn the view",
            ),
            Tool::Rotate => Some(
                "Drag a ring to turn about that axis (Shift: 15° steps); drag anywhere else to \
                 turn the view",
            ),
            Tool::Scale => Some(
                "Drag a handle to stretch along that axis, or the middle box to resize evenly; \
                 drag anywhere else to turn the view",
            ),
            Tool::Measure => Some("Click two points on a model to measure (Esc to finish)"),
            Tool::Mirror => Some("Press X, Y or Z to mirror the selection across that axis"),
            Tool::Stamp => Some(crate::add_shape::stamp_hint(self)),
            _ if self.picks_supports() => crate::support_drag::view_hint(self),
            _ => None,
        };
        crate::edit::draw_measure(self, ui.painter(), rect);
        crate::support_tools::draw_islands(self, ui.painter(), rect);
        crate::support_tools::draw_aim(self, ui.painter(), rect);
        crate::support_drag::draw_handles(self, ui.painter(), rect);
        if self.screen != Screen::Preview {
            crate::view_tools::draw_grips(self, ui.painter(), rect, hover);
        }
        crate::all_plates::labels(self, ui, rect);
        // What the tool wants, across the top; the modes left on under it.
        // Within the width left of the view cube, wrapped if it is longer.
        let hint_rect = tool_hint.map(|h| {
            let left = rect.left() + 12.0;
            let right = crate::view_tools::cube_area(rect).left() - 12.0;
            let mut job = egui::text::LayoutJob::simple(
                tr(h).to_string(),
                egui::FontId::proportional(14.0),
                color::overlay_text(),
                (right - left).max(80.0),
            );
            job.halign = egui::Align::Center;
            let galley = ui.painter().layout_job(job);
            let at = egui::pos2((left + right) / 2.0, rect.top() + 14.0);
            let shown = galley.rect.translate(at.to_vec2());
            ui.painter().galley(at, galley, color::overlay_text());
            shown
        });
        let chips_top = hint_rect.map_or(rect.top() + 10.0, |h| h.bottom() + 8.0);
        self.mode_chips(ui, rect, chips_top);
        crate::view_tools::view_cube(self, ui, rect);
        crate::layer_bar::show(self, ui, rect);
        // The plate's warnings go to the problems card (`problems::frame`).
        let warnings = crate::edit::plate_warnings(self);
        let now = ui.input(|i| i.time);
        self.problems.set_warnings(&warnings, now);
        let warnings: Vec<String> = warnings.into_iter().map(|w| w.text).collect();
        // What is written over the view, for screen readers and agents:
        // what the tool wants, then the warnings.
        let about: Vec<String> = tool_hint
            .map(|h| tr(h).to_string())
            .into_iter()
            .chain(warnings.iter().cloned())
            .collect();
        if !about.is_empty() {
            ui.ctx()
                .accesskit_node_builder(response.id, |n| n.set_description(about.join(". ")));
        }
        self.plate_warnings = warnings;
        // The view's panel edge: a faint line just inside and a dark ring
        // just outside, so its rounded corners show on the ground.
        if !self.hide_panels {
            let (edge, ring) = color::view_edge();
            let r = radius::CARD;
            let p = ui.painter();
            p.rect_stroke(
                rect,
                r,
                egui::Stroke::new(1.0, edge),
                egui::StrokeKind::Inside,
            );
            p.rect_stroke(
                rect,
                r,
                egui::Stroke::new(1.0, ring),
                egui::StrokeKind::Outside,
            );
        }
    }

    /// Rotate so the clicked face rests on the plate.
    fn lay_flat(&mut self, id: u64, world_normal: Vec3) {
        let Some(mut pl) = self.placements.get(&id).copied() else {
            return;
        };
        let align = align_to_down(world_normal);
        self.checkpoint();
        pl.rot = euler_zyx_deg(&(align * rotation_zyx(pl.rot)));
        pl.pos[2] = 0.0;
        self.placements.insert(id, pl);
        self.apply_placement(id);
        self.tool = Tool::Select;
    }
}

/// Rotation that turns direction `n` to point straight down (−Z).
pub fn align_to_down(n: Vec3) -> Mat4 {
    let n = n.normalized();
    let down = Vec3::new(0.0, 0.0, -1.0);
    let axis = n.cross(down);
    let angle = n.dot(down).clamp(-1.0, 1.0).acos();
    if axis.length() < 1e-9 {
        if angle > 1.0 {
            Mat4::rotation(Vec3::new(1.0, 0.0, 0.0), std::f64::consts::PI)
        } else {
            Mat4::IDENTITY
        }
    } else {
        Mat4::rotation(axis.normalized(), angle)
    }
}

/// Transform a normal with the inverse transpose of a placement.
pub(crate) fn inv_transpose(inv: &Mat4, n: Vec3) -> Vec3 {
    let m = &inv.0;
    Vec3::new(
        m[0][0] * n.x + m[1][0] * n.y + m[2][0] * n.z,
        m[0][1] * n.x + m[1][1] * n.y + m[2][1] * n.z,
        m[0][2] * n.x + m[1][2] * n.y + m[2][2] * n.z,
    )
    .normalized()
}

impl eframe::App for App {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        crate::agent::keep_drawing(self, ctx);
        crate::awake::hold(
            crate::agent::waiting(self) || !crate::agent::tools::running(self).is_empty(),
        );
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        crate::performance::frame(self, frame);
        // A setting changed last frame is an undo step, once whatever
        // changed it is over.
        let busy = {
            let ctx = ui.ctx();
            ctx.dragged_id().is_some()
                || ctx.text_edit_focused()
                || ctx.input(|i| i.pointer.any_down())
        };
        self.note_settings(busy);
        self.note_slice_inputs();
        // Skeleton view is for the step it was turned on in: the other
        // step shows the models whole again.
        if self.screen != self.skeleton_screen {
            self.skeleton = false;
            self.skeleton_screen = self.screen;
        }
        let ctx = ui.ctx().clone();
        self.ctx = ctx.clone();
        self.left_cards.begin_frame();
        crate::units::set_inches(self.settings.prefs.inches);
        // Light or dark as the Mac is set; the window restyles when the
        // Mac switches.
        theme::follow(&ctx);
        motion::set_motion(&ctx, !self.settings.prefs.reduce_motion);
        crate::i18n::set(&self.settings.prefs.language);
        crate::agent::serve(self, &ctx);
        theme::focus_ring(&ctx);
        crate::explain::provide(&ctx, self.viewport.as_ref());
        self.poll_jobs(&ctx);
        crate::tabs::shortcuts(self, &ctx);
        self.shortcuts(&ctx);
        crate::settings_search::shortcut(self, &ctx);
        // Files dropped on the window.
        let dropped: Vec<PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .map(|f| f.path().to_path_buf())
                .collect()
        });
        if !dropped.is_empty() {
            self.open_paths(&ctx, dropped);
        }

        egui::Panel::top("menu")
            .frame(Surface::bar().inner_margin(egui::Margin::symmetric(6, 0)))
            .exact_size(TITLE_BAR_HEIGHT)
            .show_separator_line(false)
            .show(ui, |ui| self.title_bar(ui));
        egui::Panel::bottom("status")
            .frame(Surface::bar().inner_margin(egui::Margin::symmetric(space::PANEL_MARGIN, 4)))
            .show_separator_line(false)
            .show(ui, |ui| {
                // The status bar's words at the help size, quieter than
                // the panels'.
                ui.style_mut().text_styles.insert(
                    egui::TextStyle::Body,
                    egui::FontId::proportional(text::HELP_SIZE),
                );
                ui.horizontal(|ui| {
                    // What is going on now: work in progress and the last
                    // message. As tall as a row whether or not a job shows
                    // its progress, so the bar never jumps.
                    ui.set_min_height(size::ROW_H);
                    job_status(ui, self.import_job.as_ref());
                    job_status(ui, self.slice_job.as_ref());
                    job_status(ui, self.work_job.as_ref());
                    if crate::magic::finish_status(ui, self) {
                        crate::magic::stop(self);
                    }
                    if self.agent.at_work() {
                        ui.label(Text::muted(tr("An AI assistant is using the app")));
                    }
                    if let Some((m, err)) = &self.message {
                        // A fault after its icon, in Oxide; other news
                        // after a Moss dot, the brand's mark for done.
                        if *err {
                            theme::status_icon(ui, color::Status::Problem);
                            ui.label(Text::error(m));
                        } else {
                            StatusDot::show(ui, color::ok());
                            ui.label(Text::muted(m));
                        }
                    }
                });
            });
        // Hover cards open between the title bar and the status bar.
        crate::explain::set_room(ui.ctx(), ui.available_rect_before_wrap());
        // How far the left sidebar is open (it slides).
        let mut sidebar_shown = 0.0;
        // While the network printer prints, the printer screen's big area
        // is the Now printing view; the side panel leaves the print to it.
        let live = self.screen == Screen::Printer && crate::print_live::showing(&self.printer_ui);
        self.printer_ui.live_shown = live;
        if !self.hide_panels {
            let peeking;
            (sidebar_shown, peeking) = self.left_sidebar(ui);
            // Nor over the left sidebar, beside the view or over it.
            let mut room = ui.available_rect_before_wrap();
            if let Some(card) = peeking {
                room.min.x = room.min.x.max(card.right());
            }
            crate::explain::set_room(ui.ctx(), room);
            layout::right_panel(
                ui,
                "panel",
                layout::side_panel,
                Surface::side_panel(),
                |ui| {
                    // Always in sight: the printer and resin, then the steps.
                    let chip = ui.scope(|ui| crate::printer_ui::chip(self, ui));
                    self.tour.chip_rect = Some(chip.response.rect);
                    self.steps(ui);
                    if self.screen == Screen::Prepare {
                        crate::settings_search::bar(self, ui);
                    }
                    // A new step's panel fades in where the last one was.
                    motion::swap_in(ui, egui::Id::unique("side panel step"), self.screen);
                    // A search scrolls on its own, so the panel keeps its
                    // place for when the search is cleared.
                    let searching = self.screen == Screen::Prepare && self.search.searching();
                    layout::panel_scroll(ui, ("side panel", self.screen, searching), |ui| {
                        match self.screen {
                            Screen::Printer => {
                                // Its values end where the boxed steps' do.
                                theme::as_in_box(ui, |ui| {
                                    // The chosen printer's link first.
                                    let prusa = crate::prusa_link::chosen(self);
                                    if prusa {
                                        crate::prusa_link::section(self, ui);
                                    }
                                    self.printer_ui.camera.turns = self.settings.prefs.camera_turns;
                                    self.printer_ui.ui(ui);
                                    if self.printer_ui.camera.turns
                                        != self.settings.prefs.camera_turns
                                    {
                                        self.settings.prefs.camera_turns =
                                            self.printer_ui.camera.turns;
                                        self.settings.mark_prefs();
                                    }
                                    crate::notify::setting(self, ui);
                                    if !prusa {
                                        crate::prusa_link::section(self, ui);
                                    }
                                    crate::net_printers::section(self, ui);
                                    crate::usb_print::section(self, ui);
                                });
                            }
                            Screen::Prepare => {
                                crate::settings_search::panel(self, ui, |app, ui| {
                                    theme::boxed_panel(|| crate::panels::prepare(app, ui));
                                });
                            }
                            Screen::Preview => {
                                theme::boxed_panel(|| crate::panels::export(self, ui));
                            }
                        }
                    });
                },
            );
        }
        crate::layer_bar::play_tick(self, &ctx);
        // The 3-D view is a panel of its own, its corners rounded, inset on
        // the ground: it meets the tool strip on the left, starts at the
        // title bar's foot (the bar's own room under its tabs is the gap)
        // and sits `VIEW_INSET` from the side panel and the status bar
        // (none with the panels hidden).
        let inset = if self.hide_panels {
            0
        } else {
            space::VIEW_INSET
        };
        // It meets the sidebar, and is inset from the window's side once
        // the sidebar has slid away.
        let left = (f32::from(inset) * (1.0 - sidebar_shown)).round() as i8;
        egui::CentralPanel::default()
            .frame(Surface::bar().inner_margin(egui::Margin {
                left,
                right: 0,
                top: 0,
                bottom: inset,
            }))
            .show(ui, |ui| {
                if live {
                    self.printer_ui.camera.turns = self.settings.prefs.camera_turns;
                    crate::print_live::view(&mut self.printer_ui, ui);
                    if self.printer_ui.camera.turns != self.settings.prefs.camera_turns {
                        self.settings.prefs.camera_turns = self.printer_ui.camera.turns;
                        self.settings.mark_prefs();
                    }
                } else {
                    self.viewport_ui(ui);
                }
            });
        crate::plates::strip(self, &ctx);
        crate::history::window(self, &ctx);
        crate::journal::window(self, &ctx);
        crate::file_window::agent_card(&ctx);
        crate::add_shape::window(self, &ctx);
        crate::batch::window(self, &ctx);
        crate::keymap::window(self, &ctx);
        crate::library::window(self, &ctx);
        crate::printer_list::window(self, &ctx);
        crate::updates::frame(self, &ctx);
        crate::users::window(self, &ctx);
        crate::watch::frame(self, &ctx);
        crate::tour::show(self, &ctx);
        crate::onboarding::show(self, &ctx);
        // Before the settings are drawn, so a reading shows at once.
        crate::mask_measure::poll(self);
        crate::settings_ui::ui(self, &ctx);
        self.printer_ui.confirm_dialog(&ctx);
        crate::usb_print::frame(self, &ctx);
        crate::usb_control::frame(self, &ctx);
        crate::usb::wifi_window(self, &ctx);
        crate::project_import::frame(self, &ctx);
        crate::tabs::frame(self, &ctx);
        // Whether the side panels show or not.
        crate::panels::keep_sliced(self, &ctx);
        crate::quit::frame(self, &ctx);
        crate::rename::end_frame(self, &ctx);
        // Last, so an error from anywhere in this frame is on it.
        crate::problems::frame(self, &ctx);
        crate::logs::after_frame(&ctx, &self.message, self.settings.prefs.logs);
    }

    fn on_exit(&mut self) {
        log::info!("closing");
        crate::journal::on_exit(self);
        crate::settings_ui::clean_exit(self);
        self.printer_ui.shutdown();
        if let Some(j) = &self.slice_job {
            j.cancel();
        }
        crate::updates::on_exit(self);
    }
}

/// The part of a ray on the kept side (coordinate ≤ `at` along `axis`)
/// of a section plane, as start and end ray parameters.
fn visible_spans(section: Option<Section>, origin: Vec3, dir: Vec3) -> Vec<(f64, f64)> {
    let all = (0.0, f64::INFINITY);
    let Some(s) = section else {
        return vec![all];
    };
    let (o, d) = (origin[s.axis], dir[s.axis]);
    // Where the ray is between the cuts.
    let band = if d.abs() < 1e-12 {
        (s.from <= o && o <= s.to).then_some(all)
    } else {
        let (a, b) = ((s.from - o) / d, (s.to - o) / d);
        let (lo, hi) = (a.min(b).max(0.0), a.max(b));
        (hi > lo).then_some((lo, hi))
    };
    match (band, s.invert) {
        (Some(b), false) => vec![b],
        (None, false) => Vec::new(),
        (None, true) => vec![all],
        (Some((lo, hi)), true) => [(0.0, lo), (hi, f64::INFINITY)]
            .into_iter()
            .filter(|(a, b)| b > a)
            .collect(),
    }
}

#[cfg(test)]
mod section_tests {
    use super::*;

    #[test]
    fn actual_size_shows_millimetres_at_scale() {
        // 600 pt tall view, 5 pt per mm: 120 mm of plate must fill it.
        let d = App::actual_size_distance(600.0, 35.0, 5.0);
        let visible = 2.0 * d * (35f64.to_radians() / 2.0).tan();
        assert!((visible - 120.0).abs() < 1e-9, "{visible}");
    }

    #[test]
    fn rays_skip_the_hidden_side() {
        let inf = f64::INFINITY;
        let down = Vec3::new(0.0, 0.0, -1.0);
        let cut = |from: f64, to: f64, invert: bool| {
            Some(Section {
                axis: 2,
                from,
                to,
                invert,
            })
        };
        let at10 = cut(f64::NEG_INFINITY, 10.0, false);
        // From above the plane: starts where it crosses.
        assert_eq!(
            visible_spans(at10, Vec3::new(0.0, 0.0, 30.0), down),
            [(20.0, inf)]
        );
        // From below, looking up: ends there.
        let up = Vec3::new(0.0, 0.0, 1.0);
        assert_eq!(visible_spans(at10, Vec3::ZERO, up), [(0.0, 10.0)]);
        // Above, looking up: all hidden.
        assert!(visible_spans(at10, Vec3::new(0.0, 0.0, 30.0), up).is_empty());
        // Parallel to the plane.
        let side = Vec3::new(1.0, 0.0, 0.0);
        assert_eq!(
            visible_spans(at10, Vec3::new(0.0, 0.0, 5.0), side),
            [(0.0, inf)]
        );
        assert!(visible_spans(at10, Vec3::new(0.0, 0.0, 15.0), side).is_empty());
        // No section view.
        assert_eq!(visible_spans(None, Vec3::ZERO, up), [(0.0, inf)]);
        // A band from 4 to 10, looking down from 30.
        let from30 = Vec3::new(0.0, 0.0, 30.0);
        assert_eq!(
            visible_spans(cut(4.0, 10.0, false), from30, down),
            [(20.0, 26.0)]
        );
        // Inverted: above and below the band, nearest first.
        assert_eq!(
            visible_spans(cut(4.0, 10.0, true), from30, down),
            [(0.0, 20.0), (26.0, inf)]
        );
        // Inverted, starting inside the band.
        assert_eq!(
            visible_spans(cut(4.0, 10.0, true), Vec3::new(0.0, 0.0, 6.0), down),
            [(2.0, inf)]
        );
        // Inverted, parallel and outside the band: all of it.
        assert_eq!(
            visible_spans(cut(4.0, 10.0, true), Vec3::new(0.0, 0.0, 15.0), side),
            [(0.0, inf)]
        );
    }
}

/// A path the Save window gave for a project, ending in .rsproj (a name
/// typed with another ending, as "model.stl", gets it added).
pub fn project_file(path: PathBuf) -> PathBuf {
    if path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("rsproj"))
    {
        return path;
    }
    let mut name = path.clone().into_os_string();
    name.push(".rsproj");
    PathBuf::from(name)
}

/// Cmd+= / Cmd+-: one step is like this much scrolling (about 16 %).
const ZOOM_STEP: f64 = 120.0;

/// How far down the window the middle of the macOS window buttons is
/// (points; measured on macOS 26 and 27). The app cannot move them, so
/// the title bar's row is centred on them.
pub(crate) const WINDOW_BUTTONS_MIDDLE: f32 = 16.0;
/// Height of the app-drawn title bar: its row on the window buttons'
/// middle line, as far from the bar's foot as from the window's top.
pub(crate) const TITLE_BAR_HEIGHT: f32 = 2.0 * WINDOW_BUTTONS_MIDDLE;
/// Room on the left of the title bar for the macOS window buttons: they
/// end about 70 points in, and the sidebar button then stands as far from
/// them as the tabs from each other.
const WINDOW_BUTTONS_WIDTH: f32 = if cfg!(target_os = "macos") { 72.0 } else { 0.0 };

/// Progress of a running job in the status bar, with a way to stop it.
/// Scroll or pinch to zoom, right or middle drag to pan. Returns whether
/// the zoom changed.
fn zoom_and_pan(
    vp: &mut Viewport,
    ui: &egui::Ui,
    response: &egui::Response,
    rect: egui::Rect,
) -> bool {
    let mut zoomed = false;
    if response.hovered() {
        let scroll = ui.input(|i| i.smooth_scroll_delta.y + i.zoom_delta().ln() * 300.0);
        if scroll != 0.0 {
            // Toward the pointer.
            match response.hover_pos() {
                Some(p) => {
                    let ndc = [
                        f64::from((p.x - rect.left()) / rect.width() * 2.0 - 1.0),
                        f64::from(1.0 - (p.y - rect.top()) / rect.height() * 2.0),
                    ];
                    let aspect = f64::from(rect.width() / rect.height().max(1.0));
                    vp.camera.zoom_toward(f64::from(scroll), ndc, aspect);
                }
                None => vp.camera.zoom(f64::from(scroll)),
            }
            zoomed = true;
        }
    }
    let d = response.drag_delta();
    if response.dragged_by(egui::PointerButton::Secondary)
        || response.dragged_by(egui::PointerButton::Middle)
    {
        vp.camera
            .pan(f64::from(d.x), f64::from(d.y), f64::from(rect.height()));
    }
    zoomed
}

fn job_status<T>(ui: &mut egui::Ui, job: Option<&Job<T>>) {
    let Some(j) = job else {
        return;
    };
    ui.add(egui::Spinner::new().color(color::working()));
    theme::progress(
        ui,
        egui::ProgressBar::new(j.progress())
            .fill(color::progress_fill())
            .desired_width(160.0)
            .desired_height(size::ROW_H)
            .corner_radius(radius::CONTROL)
            .text(j.label.as_str()),
    );
    if Button::new("Cancel").show(ui).clicked() {
        j.cancel();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// macOS's own switches are not opened as files; the files around
    /// them are, and everything after `--` is a file.
    #[test]
    fn launch_switches_are_not_files() {
        let files = |a: &[&str]| launch_files(a.iter().map(std::ffi::OsString::from));
        assert_eq!(files(&["model.stl"]), [PathBuf::from("model.stl")]);
        assert!(files(&["-psn_0_12345"]).is_empty());
        assert!(files(&["-NSDocumentRevisionsDebugMode", "YES"]).is_empty());
        assert!(files(&["-AppleInterfaceStyle", "Light"]).is_empty());
        assert_eq!(
            files(&[
                "-psn_0_1",
                "a.stl",
                "-AppleLanguages",
                "(de)",
                "-v",
                "-x",
                "b.3mf"
            ]),
            [PathBuf::from("a.stl")],
            "a switch's value is not a file"
        );
        assert_eq!(
            files(&["-psn_0_1", "a.stl", "--", "-odd name.stl"]),
            [PathBuf::from("a.stl"), PathBuf::from("-odd name.stl")]
        );
        assert_eq!(files(&["-"]), [PathBuf::from("-")]);
    }

    #[test]
    fn euler_round_trip() {
        for rot in [
            [-56.47, -18.92, -151.18],
            [10.0, 20.0, 30.0],
            [0.0, 0.0, 0.0],
            [170.0, -60.0, 45.0],
        ] {
            let m = rotation_zyx(rot);
            let back = rotation_zyx(euler_zyx_deg(&m));
            for r in 0..3 {
                for c in 0..3 {
                    assert!((m.0[r][c] - back.0[r][c]).abs() < 1e-9, "{rot:?}");
                }
            }
        }
    }

    #[test]
    fn align_to_down_turns_any_normal_down() {
        for n in [
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.3, -0.5, 0.8),
            Vec3::new(0.0, 0.0, 1.0),
            Vec3::new(0.0, 0.0, -1.0),
            Vec3::new(-0.2, 0.9, -0.1),
        ] {
            let d = align_to_down(n).transform_vector(n.normalized());
            assert!(
                (d.z + 1.0).abs() < 1e-9 && d.x.abs() < 1e-9 && d.y.abs() < 1e-9,
                "{n:?} -> {d:?}"
            );
        }
    }

    #[test]
    fn lay_flat_rotation_composes_with_placement() {
        // A face normal of a placed object ends up facing down after the
        // new Euler angles are applied.
        let rot = [20.0, -35.0, 70.0];
        let local_n = Vec3::new(0.0, 1.0, 0.0);
        let world_n = rotation_zyx(rot).transform_vector(local_n);
        let new_rot = euler_zyx_deg(&(align_to_down(world_n) * rotation_zyx(rot)));
        let d = rotation_zyx(new_rot).transform_vector(local_n);
        assert!((d.z + 1.0).abs() < 1e-9, "{d:?}");
    }

    #[test]
    fn rotation_matches_the_placement_matrix() {
        let mesh = rs_mesh::cuboid(Vec3::new(-1.0, -2.0, -3.0), Vec3::new(4.0, 5.0, 6.0));
        let mut p = Placement::for_mesh(&mesh);
        p.rot = [-56.4766, -18.9239, -151.1855];
        let m = p.matrix(&mesh);
        let r = rotation_zyx(p.rot);
        for v in [
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            Vec3::new(0.0, 0.0, 1.0),
        ] {
            let (a, b) = (m.transform_vector(v), r.transform_vector(v));
            assert!((a - b).length() < 1e-9, "{a:?} vs {b:?}");
        }
    }

    #[test]
    fn placement_puts_lowest_point_at_lift() {
        let mesh = rs_mesh::cuboid(Vec3::new(10.0, 10.0, 10.0), Vec3::new(20.0, 30.0, 40.0));
        let mut p = Placement::for_mesh(&mesh);
        p.pos = [5.0, -3.0, 2.0];
        p.rot = [30.0, 0.0, 45.0];
        let b = mesh.bounds_transformed(&p.matrix(&mesh));
        assert!((b.min.z - 2.0).abs() < 1e-9);
        assert!((b.center().x - 5.0).abs() < 1e-6 && (b.center().y + 3.0).abs() < 1e-6);
    }
}
