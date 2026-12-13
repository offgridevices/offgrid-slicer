//! Print settings: the printer and resin profile editor, the slicer's image
//! quality settings, the preferences file (chosen profiles, recent files,
//! autosave interval) and autosave with crash recovery.
//!
//! Files in the configuration folder ([`profiles::config_dir`]):
//! * `preferences.json`: [`Preferences`], written a moment after a change
//!   and on exit;
//! * `printers/*.json`, `resins/*.json`: the user's profiles, written only by
//!   Save / Save as and removed by Delete;
//! * `recovery.rsproj`: the plate, written every few minutes while it has
//!   unsaved changes and removed on a clean exit;
//! * `last-session.rsproj`: the plates as they were at the last clean exit,
//!   when they were not a saved project as it is, to offer at the next
//!   start.

use crate::i18n::tr;
use std::cell::Cell;

use crate::file_window::{self, FileWindow, Pick};
use crate::limits::{self, Limit};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use eframe::egui::{self, Stroke};
use rs_core::profiles::{self, FieldError, ProfileError};
use rs_core::{
    AntiAliasing, ImageEffects, InteriorMode, PrinterProfile, Proven, RangeSetting, ResinProfile,
    StageSettings,
};
use serde::{Deserialize, Serialize};

use crate::app::App;
use crate::explain::{self, Topic};
use crate::icons::Icon;
use crate::jobs::{Job, take_done};
use crate::layout;
use crate::theme;
use crate::ui_kit::segmented;
use crate::ui_kit::tokens::color;
use crate::ui_kit::tokens::size;
use crate::ui_kit::tokens::space;
use crate::ui_kit::tokens::text;
use crate::ui_kit::{Button, Checkbox, Select, Text, TextField};

const PREFERENCES_FILE: &str = "preferences.json";
const LAST_SESSION_FILE: &str = "last-session.rsproj";
const RECOVERY_FILE: &str = "recovery.rsproj";
/// With more than one tab, or a tab with a name: which tab each copy is
/// for (beside `recovery.rsproj`, `recovery-2.rsproj`, …).
const RECOVERY_TABS: &str = "recovery-tabs.json";
const LAST_SESSION_TABS: &str = "last-session-tabs.json";

/// The tabs a recovery copy or the last session holds.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
struct TabsFile {
    /// The open tab's place.
    current: usize,
    tabs: Vec<TabEntry>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct TabEntry {
    /// The name given the tab, if any.
    #[serde(default)]
    name: Option<String>,
    /// The project it had open, saved as it was.
    #[serde(default)]
    project: Option<PathBuf>,
    /// Else a copy of its plates, in the configuration folder.
    #[serde(default)]
    copy: Option<String>,
}

/// The file of tab `k`'s copy, after `first`: `recovery.rsproj`,
/// `recovery-2.rsproj`, …
fn copy_name(first: &str, k: usize) -> String {
    if k == 0 {
        first.to_string()
    } else {
        format!("{}-{}.rsproj", first.trim_end_matches(".rsproj"), k + 1)
    }
}

/// Remove the copies named after `first`, and the tabs file `tabs`.
fn remove_copies(dir: &Path, first: &str, tabs: &str) {
    let _ = std::fs::remove_file(dir.join(tabs));
    for k in 0..crate::tabs::MAX_TABS {
        let _ = std::fs::remove_file(dir.join(copy_name(first, k)));
    }
}

/// The tabs file `tabs` in `dir`, when its files are there: each tab's
/// name, file and whether that is a copy, and the open tab's place.
type KeptTabs = (Vec<(Option<String>, PathBuf, bool)>, usize);
fn read_tabs(dir: &Path, tabs: &str) -> Option<KeptTabs> {
    let f: TabsFile = serde_json::from_slice(&std::fs::read(dir.join(tabs)).ok()?).ok()?;
    let list: Vec<_> = f
        .tabs
        .into_iter()
        .filter_map(|t| match (t.copy, t.project) {
            (Some(c), _) => Some((t.name, dir.join(c), true)),
            (None, Some(p)) => Some((t.name, p, false)),
            (None, None) => None,
        })
        .filter(|(_, p, _)| p.is_file())
        .collect();
    (!list.is_empty()).then_some((list, f.current))
}

/// Write `kept` as copies after `first` in `dir` (a saved project is only
/// named), with the tabs file `tabs` when there is more than one or one
/// has a name.
fn write_tabs(
    dir: &Path,
    first: &str,
    tabs: &str,
    kept: &[crate::tabs::Kept],
    current: usize,
    copy_saved: bool,
) -> Result<(), String> {
    let mut file = TabsFile {
        current,
        tabs: Vec::new(),
    };
    for (k, t) in kept.iter().enumerate() {
        let copy = (copy_saved || !t.saved).then(|| copy_name(first, k));
        if let Some(c) = &copy {
            rs_scene::save_plates(&t.plates, dir.join(c)).map_err(|e| e.to_string())?;
        }
        file.tabs.push(TabEntry {
            name: t.name.clone(),
            project: t.project.clone().filter(|_| t.saved),
            copy,
        });
    }
    if kept.len() > 1 || kept.iter().any(|t| t.name.is_some()) {
        let json = serde_json::to_vec_pretty(&file).map_err(|e| e.to_string())?;
        write_atomic(&dir.join(tabs), &json)?;
    } else {
        let _ = std::fs::remove_file(dir.join(tabs));
    }
    for k in kept.len()..crate::tabs::MAX_TABS {
        let _ = std::fs::remove_file(dir.join(copy_name(first, k)));
    }
    Ok(())
}
/// Longest recent-files list.
pub const RECENT_MAX: usize = 10;
/// Autosave choices offered in the Settings menu, minutes (0 = off).
const AUTOSAVE_CHOICES: [u32; 6] = [0, 1, 2, 5, 10, 15];
/// Save reminder choices offered in the Settings menu, minutes (0 = off).
const REMIND_CHOICES: [u32; 5] = [0, 5, 10, 15, 30];

// ===== Preferences ==========================================================

/// Which profile is selected: a built-in one by its display name, or one of
/// the user's files by file name (inside `printers/` or `resins/`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "source", content = "name", rename_all = "snake_case")]
pub enum ProfileRef {
    Builtin(String),
    User(String),
}

/// What happens to models left outside the plate by a change of printer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OutsideAfterPrinter {
    #[default]
    Ask,
    Leave,
    Move,
}

impl OutsideAfterPrinter {
    const ALL: [Self; 3] = [Self::Ask, Self::Leave, Self::Move];

    fn label(self) -> &'static str {
        match self {
            Self::Ask => "Ask",
            Self::Leave => "Leave them",
            Self::Move => "Move them to new plates",
        }
    }
}

/// Settings remembered between launches.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Preferences {
    pub printer: Option<ProfileRef>,
    pub resin: Option<ProfileRef>,
    /// The resin profile last used with each printer, by the printer
    /// profile's name: the printer list goes back to it when that printer
    /// is used again.
    pub resin_by_printer: std::collections::BTreeMap<String, ProfileRef>,
    /// Anti-aliasing, blur and grey offset (slicer settings, not part of a
    /// resin profile).
    pub effects: ImageEffects,
    /// Recently opened or saved projects and models, most recent first.
    pub recent_files: Vec<PathBuf>,
    /// Minutes between automatic recovery copies; 0 turns autosave off.
    pub autosave_minutes: u32,
    /// Minutes models may sit on plates never saved as a project before a
    /// reminder to save them; 0 turns the reminder off.
    pub remind_save_minutes: u32,
    /// When the app last closed normally (seconds since 1970).
    pub last_clean_exit: Option<u64>,
    /// Offer, at start, to reopen what was on the plates at the last exit.
    pub reopen_last: bool,
    /// Reopen them at start without asking ("Don't ask" with Reopen).
    pub reopen_without_asking: bool,
    /// What happens to models outside the plate after a change of printer.
    pub outside_after_printer: OutsideAfterPrinter,
    /// The project open at the last exit, saved as it was then.
    pub last_project: Option<PathBuf>,
    /// Camera views saved with Cmd+Option+1-4, recalled with Option+1-4.
    pub saved_views: [Option<SavedView>; 4],
    /// Screen points in one centimetre, for the actual-size view.
    pub screen_points_per_cm: f64,
    /// The application exported files open in ("Open in …").
    pub external_app: Option<PathBuf>,
    /// Keyboard shortcuts set other than the usual ones (action name to
    /// keys, empty for none).
    pub shortcuts: std::collections::BTreeMap<String, String>,
    /// Show the model's measurements in inches.
    pub inches: bool,
    /// Nothing fades: hover fills, folds, menus and tooltips change at once.
    pub reduce_motion: bool,
    /// A release looks once a day for a newer version (Settings › Check
    /// for updates automatically).
    pub check_updates: bool,
    /// When it last looked (seconds since 1970).
    pub last_update_check: Option<u64>,
    /// The left sidebar is open (else slid away, peeking from the left
    /// edge), and its width in points.
    pub sidebar_open: bool,
    pub sidebar_width: f32,
    /// Open every exported print file in `external_app` straight away.
    pub open_after_export: bool,
    /// The Prusa SL1 / SL1S on the network.
    pub prusa: crate::prusa_link::Login,
    /// A printer of another make to send to.
    pub network_printer: crate::net_printers::Login,
    /// The printer driven over USB.
    pub usb: crate::usb_print::UsbLink,
    /// The language the app speaks (`en`, `de`, …).
    pub language: String,
    pub space_mouse: crate::spacemouse::Prefs,
    /// Imported models start lifted off the plate by the supports lift
    /// height, ready for supports.
    pub lift_on_import: bool,
    /// Where an added project's models go when there are models on the
    /// plates.
    pub project_into: crate::project_import::ProjectInto,
    /// Projects already opened in tabs of their own: preferences from
    /// before tabs had "Ask every time", which now becomes "In a new tab"
    /// once.
    pub tabs_known: bool,
    /// The folder the model library shows.
    pub library_dir: Option<PathBuf>,
    /// The folder print files go to: save dialogs open there and "Save to"
    /// writes there without asking.
    pub export_dir: Option<PathBuf>,
    /// The folder printer recordings (time-lapse videos) are downloaded
    /// to; `None` is ~/Movies/OffGrid Slicer.
    pub recordings_dir: Option<PathBuf>,
    /// The first-run setup (and before it the guided tour) was finished
    /// or skipped once.
    pub tour_seen: bool,
    /// Look for printers on the network when the app opens: `None` until
    /// the person answers the setup's network step (macOS asks to allow
    /// incoming connections the first time the app looks), `Some(false)`
    /// for "Use a USB stick only".
    pub network_search: Option<bool>,
    /// Models cast shadows on the plate in the 3-D view.
    pub view_shadows: bool,
    /// Creases and contact with the plate darken in the 3-D view.
    pub view_ambient_occlusion: bool,
    /// The 3-D view's corners darken.
    pub view_vignette: bool,
    /// The Start panel shows a tip.
    pub show_tips: bool,
    /// Which tip shows next (it moves on each launch).
    pub next_tip: usize,
    /// Room around each drain hole plug in its hole, per side (mm).
    pub plug_gap_mm: f64,
    /// Gap between models when arranging (mm).
    pub arrange_spacing_mm: f64,
    /// Arranging may turn models in quarter turns to fit more.
    pub arrange_turn: bool,
    /// How closely "Find islands" looks: Quick, Normal or Fine.
    pub island_precision: String,
    /// Islands smaller than this are not marked (mm²).
    pub island_min_area_mm2: f64,
    /// Islands a support already touches are not marked.
    pub island_skip_supported: bool,
    pub repair: crate::model_ops::RepairPrefs,
    /// Offer to reload a model when its file is saved again.
    pub watch_files: bool,
    /// The graphics card asked for when the app opens: empty for
    /// automatic, `low_power` or `high_performance`.
    pub graphics_card: String,
    /// Show frames as soon as drawn rather than in step with the screen.
    pub unlimited_frames: bool,
    /// Draw the 3-D view at one pixel per point (less power on sharp screens).
    pub eco_mode: bool,
    /// Note exported and sent prints in the print journal.
    pub journal: bool,
    /// Show a desktop notification when the connected printer's print ends.
    pub notify_print_done: bool,
    /// Quarter turns clockwise the printer's camera picture is shown with.
    pub camera_turns: u8,
    /// Pushover messages when a print ends.
    pub pushover: crate::notify::Pushover,
    /// Hollowing and drain-hole settings last used.
    pub hollow: crate::panels::HollowPrefs,
    /// Raft settings last used (`None` until changed: the default raft).
    pub raft: Option<rs_scene::FoundationSettings>,
    /// Painted-area support settings last used.
    pub area: crate::support_tools::AreaPrefs,
    /// Support tool settings last used (painting, drawing, grid, bracing).
    pub support_tools: crate::support_tools::ToolPrefs,
    /// The support panel's settings last used and the support preset they
    /// came from (`support_presets::record`); `None` until changed.
    pub supports: Option<serde_json::Value>,
    /// How much the app writes to its log files.
    pub logs: crate::logs::Detail,
}

/// A saved camera position.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SavedView {
    pub target: [f64; 3],
    pub yaw: f64,
    pub pitch: f64,
    pub distance: f64,
}

/// Points per centimetre assumed until the user calibrates (about right
/// for a MacBook screen at its default scaling).
pub const DEFAULT_POINTS_PER_CM: f64 = 50.0;

impl Default for Preferences {
    fn default() -> Self {
        Self {
            printer: None,
            resin: None,
            resin_by_printer: Default::default(),
            effects: ImageEffects::default(),
            recent_files: Vec::new(),
            autosave_minutes: 5,
            remind_save_minutes: 5,
            last_clean_exit: None,
            reopen_last: true,
            reopen_without_asking: false,
            outside_after_printer: OutsideAfterPrinter::Ask,
            last_project: None,
            saved_views: [None; 4],
            screen_points_per_cm: DEFAULT_POINTS_PER_CM,
            external_app: None,
            open_after_export: false,
            prusa: Default::default(),
            network_printer: Default::default(),
            usb: Default::default(),
            language: "en".into(),
            space_mouse: Default::default(),
            inches: false,
            reduce_motion: false,
            check_updates: true,
            last_update_check: None,
            sidebar_open: true,
            sidebar_width: crate::layout::SIDEBAR_W,
            shortcuts: Default::default(),
            lift_on_import: false,
            project_into: Default::default(),
            tabs_known: false,
            library_dir: None,
            export_dir: None,
            recordings_dir: None,
            tour_seen: false,
            network_search: None,
            view_shadows: true,
            view_ambient_occlusion: true,
            view_vignette: false,
            show_tips: true,
            next_tip: 0,
            plug_gap_mm: rs_hollow::PLUG_GAP_MM,
            arrange_spacing_mm: 3.0,
            arrange_turn: true,
            island_precision: "Normal".into(),
            island_min_area_mm2: 0.0,
            island_skip_supported: true,
            repair: Default::default(),
            watch_files: true,
            graphics_card: String::new(),
            unlimited_frames: false,
            eco_mode: false,
            journal: true,
            notify_print_done: true,
            camera_turns: 0,
            pushover: Default::default(),
            hollow: Default::default(),
            area: Default::default(),
            support_tools: Default::default(),
            supports: None,
            raft: None,
            logs: Default::default(),
        }
    }
}

impl Preferences {
    /// Read `dir/preferences.json`; a missing or unreadable file gives the
    /// defaults (with the reason when the file exists but is broken).
    pub fn load(dir: &Path) -> (Self, Option<String>) {
        let path = dir.join(PREFERENCES_FILE);
        match std::fs::read_to_string(&path) {
            Ok(text) => match serde_json::from_str(&text) {
                Ok(p) => (p, None),
                Err(e) => (
                    Self::default(),
                    Some(crate::i18n::trf(
                        "{}: {}; using defaults",
                        &[&path.display(), &e],
                    )),
                ),
            },
            Err(_) => (Self::default(), None),
        }
    }

    /// Write `dir/preferences.json` through a temporary file.
    pub fn save(&self, dir: &Path) -> Result<(), String> {
        let text = serde_json::to_string_pretty(self).map_err(|e| e.to_string())? + "\n";
        write_atomic(&dir.join(PREFERENCES_FILE), text.as_bytes())
    }

    /// Put `path` at the top of the recent list (moving it if present) and
    /// keep at most [`RECENT_MAX`] entries.
    pub fn add_recent(&mut self, path: PathBuf) {
        self.recent_files.retain(|p| p != &path);
        self.recent_files.insert(0, path);
        self.recent_files.truncate(RECENT_MAX);
    }
}

pub(crate) fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let err = |e: std::io::Error| format!("{}: {e}", path.display());
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(err)?;
    }
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    std::fs::write(&tmp, bytes).map_err(err)?;
    std::fs::rename(&tmp, path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        err(e)
    })
}

pub(crate) fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// The recovery copy in `dir` if the last session did not end cleanly after
/// writing it. A copy older than the last clean exit is stale and removed.
fn recovery_candidate(dir: &Path, last_clean_exit: Option<u64>) -> Option<(PathBuf, SystemTime)> {
    let path = dir.join(RECOVERY_FILE);
    let modified = std::fs::metadata(&path).and_then(|m| m.modified()).ok()?;
    let secs = modified
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    if last_clean_exit.is_some_and(|t| secs < t) {
        let _ = std::fs::remove_file(&path);
        return None;
    }
    Some((path, modified))
}

/// What was open when the app last closed normally.
#[derive(Debug, Clone, PartialEq)]
enum LastSession {
    /// A project, saved as it was then.
    Project(PathBuf),
    /// A copy of plates that were not, and when it was written.
    Copy(PathBuf, SystemTime),
    /// Several tabs (or one with a name): each one's name, file and
    /// whether that is a copy; the open one; and when they were kept.
    Tabs(Vec<(Option<String>, PathBuf, bool)>, usize, SystemTime),
}

/// What the last clean exit left in `dir` to reopen, if anything.
fn last_session(dir: &Path, prefs: &Preferences) -> Option<LastSession> {
    if let Some((tabs, current)) = read_tabs(dir, LAST_SESSION_TABS) {
        let when = std::fs::metadata(dir.join(LAST_SESSION_TABS))
            .and_then(|m| m.modified())
            .unwrap_or_else(|_| SystemTime::now());
        return Some(LastSession::Tabs(tabs, current, when));
    }
    let copy = dir.join(LAST_SESSION_FILE);
    if let Ok(when) = std::fs::metadata(&copy).and_then(|m| m.modified()) {
        return Some(LastSession::Copy(copy, when));
    }
    prefs
        .last_project
        .clone()
        .filter(|p| p.is_file())
        .map(LastSession::Project)
}

/// At a clean exit, leave what is on the plates for the next start: the
/// project's path when it is saved as it is, else a copy of the plates.
/// Kept even when the start offers nothing, so plates closed without
/// saving can still be found (the preference decides only the offer).
fn keep_last_session(app: &mut App) {
    let Some(dir) = app.settings.dir.clone() else {
        return;
    };
    // Not answered yet: still the one to offer.
    if app.settings.last_session.is_some() {
        return;
    }
    remove_copies(&dir, LAST_SESSION_FILE, LAST_SESSION_TABS);
    app.settings.prefs.last_project = None;
    app.settings.mark_prefs();
    let (kept, current) = crate::tabs::keep_all(app);
    match kept.as_slice() {
        [] => {}
        // One tab: its project, or a copy of its plates.
        [one] if one.name.is_none() => match &one.project {
            Some(p) if one.saved => app.settings.prefs.last_project = Some(p.clone()),
            _ => {
                let _ = rs_scene::save_plates(&one.plates, dir.join(LAST_SESSION_FILE));
            }
        },
        _ => {
            let _ = write_tabs(
                &dir,
                LAST_SESSION_FILE,
                LAST_SESSION_TABS,
                &kept,
                current,
                false,
            );
        }
    }
}

// ===== Profiles =============================================================

/// What the editor needs from a printer or resin profile.
trait Profile: Clone + PartialEq {
    /// Sub-folder of the configuration folder.
    const SUBDIR: &'static str;
    const NOUN: &'static str;
    /// The name of the profile picker, as the Prepare panel labels it.
    const PICKER: &'static str;
    fn builtins() -> Vec<Self>;
    /// The profile the app starts with when nothing else is chosen.
    fn fallback() -> Self;
    /// Saved under a name the user types (printers); otherwise the name
    /// comes from the profile's own facts (resins), so one profile has one
    /// name and no variants.
    const TYPED_NAME: bool;
    /// Name shown in lists; also the key of a built-in profile.
    fn label(&self) -> String;
    /// Whether `key`, a built-in's key as saved in the preferences, names
    /// this profile.
    fn is_named(&self, key: &str) -> bool {
        self.label() == key
    }
    /// What Save as writes: these values under `name` (when typed), for
    /// the printer named `printer`.
    fn saved_as(&self, name: &str, printer: &str) -> Self;
    /// Why Save as cannot name this profile yet.
    fn unnamed(&self) -> Option<&'static str> {
        None
    }
    /// When a good print proved these settings: they then stay as they are.
    fn proven(&self) -> Option<&Proven> {
        None
    }
    fn read_file(path: &Path) -> Result<Self, ProfileError>;
    fn write_file(&self, path: &Path) -> Result<(), ProfileError>;
}

impl Profile for PrinterProfile {
    const SUBDIR: &'static str = "printers";
    const NOUN: &'static str = "printer";
    const PICKER: &'static str = "Printer profile";
    fn builtins() -> Vec<Self> {
        profiles::builtin_printers()
    }
    fn fallback() -> Self {
        PrinterProfile::elegoo_saturn_4_ultra()
    }
    const TYPED_NAME: bool = true;
    fn label(&self) -> String {
        self.name.trim().to_string()
    }
    fn saved_as(&self, name: &str, _printer: &str) -> Self {
        Self {
            name: name.to_string(),
            ..self.clone()
        }
    }
    fn read_file(path: &Path) -> Result<Self, ProfileError> {
        PrinterProfile::load(path)
    }
    fn write_file(&self, path: &Path) -> Result<(), ProfileError> {
        self.save(path)
    }
}

impl Profile for ResinProfile {
    const SUBDIR: &'static str = "resins";
    const NOUN: &'static str = "resin profile";
    const PICKER: &'static str = "Resin profile";
    fn builtins() -> Vec<Self> {
        profiles::builtin_resins()
    }
    fn fallback() -> Self {
        rs_core::resin::fixture_abs_like_v3_black_50um()
    }
    const TYPED_NAME: bool = false;
    fn label(&self) -> String {
        self.identity()
    }
    /// Built-ins were saved by their header name before profiles
    /// named their printer.
    fn is_named(&self, key: &str) -> bool {
        let header = self
            .header_name()
            .replace('\u{2655}', " ")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        self.label() == key || header == key
    }
    fn saved_as(&self, _name: &str, printer: &str) -> Self {
        Self {
            printer: printer.to_string(),
            proven: None,
            ..self.clone()
        }
    }
    fn unnamed(&self) -> Option<&'static str> {
        (self.brand.trim().is_empty() || self.name.trim().is_empty())
            .then_some("Fill in the brand and the resin name first")
    }
    fn proven(&self) -> Option<&Proven> {
        self.proven.as_ref()
    }
    fn read_file(path: &Path) -> Result<Self, ProfileError> {
        ResinProfile::load(path)
    }
    fn write_file(&self, path: &Path) -> Result<(), ProfileError> {
        self.save(path)
    }
}

enum Confirm {
    Delete,
    Overwrite(String),
    Unlock,
}

/// What a profile's open file window is for.
#[derive(Clone, Copy)]
enum ProfileFile {
    Export,
    Import,
}

/// The selected profile of one kind, the values it was saved with (for
/// "modified" and Revert) and the user's profile files.
struct Slot<T> {
    sel: ProfileRef,
    saved: T,
    /// File name and load result of every file in the user's folder.
    user: Vec<(String, Result<T, String>)>,
    /// Name typed for Save as.
    save_as: Option<String>,
    /// Save as is a Rename of this file: it goes once saved under the new
    /// name.
    renaming: Option<String>,
    confirm: Option<Confirm>,
    file: Option<(FileWindow, ProfileFile)>,
}

impl<T: Profile> Slot<T> {
    fn new(sel: ProfileRef, saved: T) -> Self {
        Self {
            sel,
            saved,
            user: Vec::new(),
            save_as: None,
            renaming: None,
            confirm: None,
            file: None,
        }
    }

    fn folder(dir: Option<&Path>) -> Option<PathBuf> {
        dir.map(|d| d.join(T::SUBDIR))
    }

    fn reload(&mut self, dir: Option<&Path>) {
        self.user = Self::folder(dir)
            .map(|d| {
                profiles::load_all(&d, T::read_file)
                    .into_iter()
                    .map(|(p, r)| {
                        let name = p
                            .file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_default();
                        (name, r.map_err(|e| e.to_string()))
                    })
                    .collect()
            })
            .unwrap_or_default();
    }

    fn resolve(r: &ProfileRef, dir: Option<&Path>) -> Result<T, String> {
        match r {
            ProfileRef::Builtin(name) => T::builtins()
                .into_iter()
                .find(|b| b.is_named(name))
                .ok_or_else(|| {
                    crate::i18n::trf(
                        "there is no built-in {} {}",
                        &[&tr(T::NOUN), &format!("{name:?}")],
                    )
                }),
            ProfileRef::User(file) => {
                let d = Self::folder(dir).ok_or("the home folder is unknown")?;
                T::read_file(&d.join(file)).map_err(|e| e.to_string())
            }
        }
    }

    fn selected_label(&self) -> String {
        match &self.sel {
            ProfileRef::Builtin(name) => name.clone(),
            ProfileRef::User(file) => self
                .user
                .iter()
                .find(|(f, _)| f == file)
                .and_then(|(_, r)| r.as_ref().ok())
                .map_or_else(|| file.clone(), shown),
        }
    }

    fn select(&mut self, sel: ProfileRef, values: T, current: &mut T) {
        self.sel = sel;
        self.saved = values.clone();
        *current = values;
        self.save_as = None;
        self.renaming = None;
        self.confirm = None;
    }
}

/// What a profile control did.
#[derive(Default)]
struct Outcome {
    /// The working values were replaced (another profile, Revert, Save as).
    values: bool,
    /// The selection changed (remember it in the preferences).
    selection: bool,
    message: Option<(String, bool)>,
}

/// The file a profile named `name` is saved to: the file of the profile
/// with that name, else a file no other profile uses ("a/b" and "a:b"
/// both make a_b.json; the second gets "a_b 2.json").
fn free_file_name<T: Profile>(user: &[(String, Result<T, String>)], name: &str) -> String {
    let first = profiles::file_name_for(name);
    let stem = first.trim_end_matches(".json").to_string();
    let other = |f: &str| {
        user.iter().any(|(file, p)| {
            file.eq_ignore_ascii_case(f) && !p.as_ref().is_ok_and(|p| p.label() == name)
        })
    };
    let mut file = first;
    let mut n = 2;
    while other(&file) {
        file = format!("{stem} {n}.json");
        n += 1;
    }
    file
}

/// A profile as lists show it: its name, and whether it is proven.
fn shown<T: Profile>(p: &T) -> String {
    match p.proven() {
        Some(_) => crate::i18n::trf("{} (proven)", &[&p.label()]),
        None => p.label(),
    }
}

/// Combo box listing built-in and user profiles.
fn picker<T: Profile>(ui: &mut egui::Ui, slot: &mut Slot<T>, current: &mut T) -> Outcome {
    let mut out = Outcome::default();
    let modified = &slot.saved != current;
    let text = format!(
        "{}{}",
        slot.selected_label(),
        if modified { "  (modified)" } else { "" }
    );
    let mut chosen: Option<(ProfileRef, T)> = None;
    let r = Select::new(T::SUBDIR)
        .width(ui.available_width().min(380.0))
        .selected_text(text)
        .show(ui, |ui| {
            ui.label(Text::help(tr("Built-in")));
            for b in T::builtins() {
                let r = ProfileRef::Builtin(b.label());
                if crate::menus::option(ui, slot.sel == r, b.label()).clicked() {
                    chosen = Some((r, b));
                }
            }
            if !slot.user.is_empty() {
                ui.separator();
                ui.label(Text::help(tr("Your profiles")));
            }
            for (file, p) in &slot.user {
                match p {
                    Ok(p) => {
                        let r = ProfileRef::User(file.clone());
                        if crate::menus::option(ui, slot.sel == r, shown(p)).clicked() {
                            chosen = Some((r, p.clone()));
                        }
                    }
                    Err(e) => {
                        ui.add_enabled(
                            false,
                            egui::Label::new(crate::i18n::trf("{} (not usable)", &[&file])),
                        )
                        .on_disabled_hover_text(e);
                    }
                }
            }
        })
        .response;
    row_card(r).accessible_name(tr(T::PICKER));
    if let Some((r, values)) = chosen
        && (r != slot.sel || &values != current)
    {
        slot.select(r, values, current);
        out.values = true;
        out.selection = true;
    }
    out
}

/// Save, Save as, Delete and Revert for the selected profile.
fn profile_actions<T: Profile>(
    ui: &mut egui::Ui,
    slot: &mut Slot<T>,
    current: &mut T,
    dir: Option<&Path>,
    valid: bool,
    printer: &str,
    revert: bool,
) -> Outcome {
    let mut out = Outcome::default();
    let modified = &slot.saved != current;
    let proven = slot.saved.proven().cloned();
    let user_file = match &slot.sel {
        ProfileRef::User(f) => Some(f.clone()),
        ProfileRef::Builtin(_) => None,
    };
    let folder = Slot::<T>::folder(dir);
    let no_folder = "The home folder is unknown, so profiles cannot be saved";
    if let Some((w, _)) = &mut slot.file
        && let Some(paths) = w.answer(ui.ctx())
        && let Some((_, what)) = slot.file.take()
        && let Some(path) = paths.first()
    {
        match what {
            ProfileFile::Export => {
                out.message = Some(match current.write_file(path) {
                    Ok(()) => (
                        crate::i18n::trf("Exported {} to {}", &[&current.label(), &path.display()]),
                        false,
                    ),
                    Err(e) => (e.to_string(), true),
                });
            }
            ProfileFile::Import => {
                if let Some(folder) = &folder {
                    match import_profile::<T>(path, folder) {
                        Ok((file, p)) => {
                            slot.reload(dir);
                            out.message = Some((
                                crate::i18n::trf("Imported {} as {}", &[&p.label(), &file]),
                                false,
                            ));
                            slot.select(ProfileRef::User(file), p, current);
                            out.values = true;
                            out.selection = true;
                        }
                        Err(e) => out.message = Some((e, true)),
                    }
                }
            }
        }
    }
    ui.horizontal_wrapped(|ui| {
        let save = Button::new("Save")
            .icon(Icon::Save)
            .enabled(
                valid && modified && user_file.is_some() && folder.is_some() && proven.is_none(),
            )
            .show(ui)
            .on_disabled_hover_text(tr(if user_file.is_none() {
                "Built-in profiles are read-only: use Save as"
            } else if proven.is_some() {
                "Proven by a good print, so these settings stay as they are: \
                 Save as for another layer height or printer, or Unlock"
            } else if !valid {
                "Fix the settings marked in red first"
            } else {
                "No changes to save"
            }));
        if save.clicked()
            && let (Some(file), Some(folder)) = (&user_file, &folder)
        {
            match current.write_file(&folder.join(file)) {
                Ok(()) => {
                    slot.saved = current.clone();
                    slot.reload(dir);
                    out.message = Some((crate::i18n::trf("Saved {}", &[&current.label()]), false));
                }
                Err(e) => out.message = Some((e.to_string(), true)),
            }
        }
        let unnamed = current.unnamed();
        if Button::new("Save as…")
            .icon(Icon::Save)
            .enabled(valid && folder.is_some() && unnamed.is_none())
            .show(ui)
            .on_disabled_hover_text(tr(if folder.is_none() {
                no_folder
            } else {
                unnamed.unwrap_or("Fix the settings marked in red first")
            }))
            .clicked()
        {
            slot.save_as = Some(if T::TYPED_NAME {
                format!("{} copy", current.label())
            } else {
                String::new()
            });
            slot.renaming = None;
            slot.confirm = None;
        }
        if T::TYPED_NAME
            && Button::new("Rename…")
                .enabled(user_file.is_some() && !modified && proven.is_none())
                .show(ui)
                .on_disabled_hover_text(tr(if user_file.is_none() {
                    "Built-in profiles cannot be renamed: use Save as"
                } else if proven.is_some() {
                    "Proven by a good print: Unlock it first"
                } else {
                    "Save or revert the changes first"
                }))
                .clicked()
        {
            slot.save_as = Some(current.label());
            slot.renaming = user_file.clone();
            slot.confirm = None;
        }
        if Button::new("Delete")
            .icon(Icon::Delete)
            .enabled(user_file.is_some())
            .show(ui)
            .on_disabled_hover_text(tr("Built-in profiles cannot be deleted"))
            .clicked()
        {
            slot.confirm = Some(Confirm::Delete);
        }
        if revert
            && Button::new("Revert")
                .icon(Icon::Undo)
                .enabled(modified)
                .show(ui)
                .on_hover_text(tr("Go back to the values last saved in this profile"))
                .clicked()
        {
            *current = slot.saved.clone();
            out.values = true;
        }
        if Button::new("Export…")
            .icon(Icon::Export)
            .enabled(valid)
            .show(ui)
            .on_hover_text(crate::i18n::trf(
                "Save this {} as a file to share",
                &[&T::NOUN],
            ))
            .clicked()
            && let Some(w) = FileWindow::open(
                rfd::AsyncFileDialog::new()
                    .set_title(crate::i18n::trf("Export {}", &[&T::NOUN]))
                    .set_file_name(profiles::file_name_for(&current.label()))
                    .add_filter("Profile", &["json"]),
                Pick::Save,
            )
        {
            slot.file = Some((w, ProfileFile::Export));
        }
        if Button::new("Import…")
            .icon(Icon::Import)
            .enabled(folder.is_some())
            .show(ui)
            .on_hover_text(crate::i18n::trf(
                "Add a {} someone shared as a file",
                &[&T::NOUN],
            ))
            .clicked()
            && let Some(w) = FileWindow::open(
                rfd::AsyncFileDialog::new()
                    .set_title(crate::i18n::trf("Import {}", &[&T::NOUN]))
                    .add_filter("Profile", &["json"]),
                Pick::File,
            )
        {
            slot.file = Some((w, ProfileFile::Import));
        }
    });

    // Save as: the name (typed, or made from the profile's facts), then a
    // check before replacing another file.
    if let (Some(name), Some(folder)) = (slot.save_as.clone(), &folder) {
        let mut name = name;
        let mut go = false;
        let mut cancel = false;
        let p = current.saved_as(name.trim(), printer);
        ui.horizontal_wrapped(|ui| {
            if T::TYPED_NAME {
                let label = theme::key(ui, "New name");
                let r = TextField::new(&mut name)
                    .width(200.0)
                    .show(ui)
                    .labelled_by(label.id);
                if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    go = true;
                }
                go |= Button::new("Save")
                    .icon(Icon::Save)
                    .enabled(!name.trim().is_empty())
                    .show(ui)
                    .clicked();
            } else {
                go |= Button::words(crate::i18n::trf("Save as {}", &[&p.label()]))
                    .show(ui)
                    .clicked();
            }
            cancel = Button::new("Cancel").show(ui).clicked();
        });
        let p = current.saved_as(name.trim(), printer);
        let file = free_file_name(&slot.user, &p.label());
        // A built-in's name would list two profiles alike.
        let builtin = T::TYPED_NAME
            && T::builtins()
                .iter()
                .any(|b| b.label().trim().eq_ignore_ascii_case(p.label().trim()));
        if builtin {
            ui.label(Text::warn(crate::i18n::trf(
                "{} is the name of a built-in profile: choose another name",
                &[&p.label()],
            )));
            go = false;
        }
        if go && T::TYPED_NAME && name.trim().is_empty() {
            out.message = Some((tr("Type a name for the profile first").to_string(), true));
            go = false;
        }
        let replaces_proven = slot
            .user
            .iter()
            .any(|(f, r)| f == &file && r.as_ref().is_ok_and(|r| r.proven().is_some()));
        if replaces_proven {
            ui.label(Text::warn(crate::i18n::trf(
                "{} is proven by a good print: unlock it before replacing it",
                &[&p.label()],
            )));
            go = false;
        }
        if let Some(Confirm::Overwrite(f)) = &slot.confirm
            && f == &file
        {
            ui.horizontal_wrapped(|ui| {
                ui.label(Text::warn(crate::i18n::trf(
                    "{} already exists. Replace it?",
                    &[&file],
                )));
                if Button::new("Replace").show(ui).clicked() {
                    go = true;
                }
            });
        } else if go && folder.join(&file).exists() {
            slot.confirm = Some(Confirm::Overwrite(file.clone()));
            go = false;
        }
        if cancel {
            slot.save_as = None;
            slot.renaming = None;
            slot.confirm = None;
        } else if go && (!T::TYPED_NAME || !name.trim().is_empty()) {
            match p.write_file(&folder.join(&file)) {
                Ok(()) => {
                    let renamed = slot.renaming.take().filter(|old| *old != file);
                    out.message = Some(match &renamed {
                        Some(old) => match std::fs::remove_file(folder.join(old)) {
                            Ok(()) => (
                                crate::i18n::trf("Renamed to {} ({})", &[&p.label(), &file]),
                                false,
                            ),
                            Err(e) => (format!("{old}: {e}"), true),
                        },
                        None => (
                            crate::i18n::trf("Saved {} as {}", &[&p.label(), &file]),
                            false,
                        ),
                    });
                    slot.reload(dir);
                    slot.select(ProfileRef::User(file), p, current);
                    out.values = true;
                    out.selection = true;
                }
                Err(e) => {
                    out.message = Some((e.to_string(), true));
                    slot.save_as = Some(name);
                }
            }
        } else {
            slot.save_as = Some(name);
        }
    }

    if matches!(slot.confirm, Some(Confirm::Delete))
        && let (Some(file), Some(folder)) = (&user_file, &folder)
    {
        ui.horizontal_wrapped(|ui| {
            ui.label(Text::warn(crate::i18n::trf(
                "Delete {} from your profiles?",
                &[&file],
            )));
            if Button::new("Delete").icon(Icon::Delete).show(ui).clicked() {
                match std::fs::remove_file(folder.join(file)) {
                    Ok(()) => {
                        slot.reload(dir);
                        let fallback = T::fallback();
                        slot.select(ProfileRef::Builtin(fallback.label()), fallback, current);
                        out.values = true;
                        out.selection = true;
                        out.message = Some((
                            crate::i18n::trf(
                                "Deleted {}; now using {}",
                                &[&file, &current.label()],
                            ),
                            false,
                        ));
                    }
                    Err(e) => out.message = Some((format!("{file}: {e}"), true)),
                }
            }
            if Button::new("Keep").show(ui).clicked() {
                slot.confirm = None;
            }
        });
    }
    out
}

/// The resin settings a print file was made with, over `base`.
pub fn resin_from_file(path: &Path, base: &ResinProfile) -> Result<ResinProfile, String> {
    let data = std::fs::read(path)
        .map_err(|e| crate::i18n::trf("Could not read {}: {}", &[&path.display(), &e]))?;
    rs_formats::resin_read::resin_settings(&data, base)
        .map(|(r, _)| r)
        .map_err(|e| {
            crate::i18n::trf(
                "{} is not a print file this app reads: {}",
                &[&path.display(), &e],
            )
        })
}

/// Check a shared profile file and add it to the user's profiles under a
/// name not yet taken. Returns the file name and the profile.
fn import_profile<T: Profile>(path: &Path, folder: &Path) -> Result<(String, T), String> {
    let p = T::read_file(path).map_err(|e| e.to_string())?;
    let file = crate::backup::free_name(folder, &profiles::file_name_for(&p.label()));
    p.write_file(&folder.join(&file))
        .map_err(|e| e.to_string())?;
    Ok((file, p))
}

// ===== Window state =========================================================

/// Where resin values in use were taken from.
#[derive(Debug, Clone, PartialEq)]
enum TakenFrom {
    /// A print file, by its name.
    File(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tab {
    Printer,
    Resin,
    Image,
}

/// Print settings window, preferences and autosave state, kept in the app.
pub struct SettingsUi {
    /// Configuration folder (`None` when the home folder is unknown).
    dir: Option<PathBuf>,
    pub prefs: Preferences,
    /// "Reset all preferences?" is being asked.
    pub asking_reset: bool,
    /// A list or menu was open over the window last frame (Escape closed
    /// it, not the window).
    list_was_open: bool,
    prefs_dirty: bool,
    prefs_written: Instant,
    pub open: bool,
    tab: Tab,
    /// Bring the window in front of the others at the next frame.
    raise: bool,
    printer: Slot<PrinterProfile>,
    resin: Slot<ResinProfile>,
    /// Resin values taken from a file (a print file or a project) since
    /// the profile was chosen or saved: where from, and the values as
    /// taken, which "Back to …" restores.
    resin_from: Option<(TakenFrom, ResinProfile)>,
    pub(crate) status: Option<(String, bool)>,
    /// [`crate::tabs::stamp`] at the last recovery copy (or the start).
    autosave_version: u64,
    /// When the scene first changed after the last recovery copy.
    dirty_since: Option<Instant>,
    autosave_job: Option<Job<Result<(), String>>>,
    /// A recovery copy from a session that did not end cleanly.
    recovery: Option<(PathBuf, SystemTime)>,
    /// What was open at the last clean exit, offered until answered.
    last_session: Option<LastSession>,
    /// "Don't ask when the app starts", ticked in that offer.
    dont_offer_last: bool,
    /// Models a change of printer left outside its plate, waiting for
    /// Leave or Move: how many.
    outside_ask: Option<usize>,
    /// Since when models are on plates that are no saved project.
    pub(crate) unsaved_since: Option<Instant>,
    /// The save reminder: (shown now, already shown for these plates).
    save_reminder: (bool, bool),
    /// "Remember my choice", ticked in that question.
    remember_outside: bool,
    /// Problem found while reading the preferences, shown once at start.
    startup_note: Option<String>,
}

impl SettingsUi {
    /// The resin profile picked in the resin profile list.
    pub fn resin_selected(&self) -> &ProfileRef {
        &self.resin.sel
    }

    /// Read the preferences and profile lists from `dir` (normally
    /// [`profiles::config_dir`]).
    pub fn new(dir: Option<PathBuf>) -> Self {
        let (prefs, note) = dir
            .as_deref()
            .map_or((Preferences::default(), None), Preferences::load);
        let recovery = dir
            .as_deref()
            .and_then(|d| recovery_candidate(d, prefs.last_clean_exit));
        let last_session = dir
            .as_deref()
            .filter(|_| recovery.is_none() && prefs.reopen_last)
            .and_then(|d| last_session(d, &prefs));
        let printer = PrinterProfile::fallback();
        let resin = ResinProfile::fallback();
        let mut s = Self {
            dir,
            prefs,
            asking_reset: false,
            list_was_open: false,
            prefs_dirty: false,
            prefs_written: Instant::now(),
            open: false,
            tab: Tab::Resin,
            raise: false,
            printer: Slot::new(ProfileRef::Builtin(printer.label()), printer),
            resin: Slot::new(ProfileRef::Builtin(resin.label()), resin),
            resin_from: None,
            status: None,
            autosave_version: 0,
            dirty_since: None,
            autosave_job: None,
            recovery,
            last_session,
            dont_offer_last: false,
            outside_ask: None,
            unsaved_since: None,
            save_reminder: (false, false),
            remember_outside: false,
            startup_note: note,
        };
        s.printer.reload(s.dir.as_deref());
        s.resin.reload(s.dir.as_deref());
        s
    }

    pub fn mark_prefs(&mut self) {
        self.prefs_dirty = true;
    }

    /// The configuration folder (`None` when the home folder is unknown).
    pub fn dir(&self) -> Option<&Path> {
        self.dir.as_deref()
    }

    /// Write the preferences if they changed, at most once a second unless
    /// `now` is set.
    fn flush_prefs(&mut self, now: bool) -> Option<String> {
        if !self.prefs_dirty || (!now && self.prefs_written.elapsed() < Duration::from_secs(1)) {
            return None;
        }
        let dir = self.dir.as_deref()?;
        self.prefs_dirty = false;
        self.prefs_written = Instant::now();
        self.prefs.save(dir).err()
    }

    fn recovery_path(&self) -> Option<PathBuf> {
        self.dir.as_deref().map(|d| d.join(RECOVERY_FILE))
    }

    /// The engine settings for slicing.
    pub fn slice_settings(&self) -> rs_engine::SliceSettings {
        crate::slicing::slice_settings(&self.prefs.effects)
    }
}

// ===== App hooks ============================================================

/// Open the resin settings (layer height, exposure, bottom layers, lift):
/// the Print settings window on its Resin tab. For the Settings menu, its
/// shortcut, the Prepare panel and the resin name in the tool bar.
pub fn open_resin_settings(app: &mut App) {
    app.settings.open = true;
    app.settings.tab = Tab::Resin;
    app.settings.raise = true;
}

/// Open the print settings window on its image quality tab (tests).
#[cfg(test)]
pub fn open_image_settings(app: &mut App) {
    open_resin_settings(app);
    app.settings.tab = Tab::Image;
}

/// Open the print settings window on its printer tab (tests).
#[cfg(test)]
pub fn open_printer_settings(app: &mut App) {
    open_resin_settings(app);
    app.settings.tab = Tab::Printer;
}

/// Apply the remembered printer and resin profile. Call once, right after
/// the app is created.
pub fn startup(app: &mut App) {
    let p = &mut app.settings.prefs;
    if !p.tabs_known {
        if p.project_into == crate::project_import::ProjectInto::Ask {
            p.project_into = crate::project_import::ProjectInto::NewTab;
        }
        p.tabs_known = true;
        app.settings.mark_prefs();
    }
    apply_remembered(app);
    let mut notes = apply_profiles(app);
    notes.extend(app.settings.startup_note.take());
    if !notes.is_empty() {
        app.message = Some((notes.join(" · "), true));
    }
    app.settings.autosave_version = crate::tabs::stamp(app);
}

/// Put the remembered hollowing and raft settings into the app.
pub(crate) fn apply_remembered(app: &mut App) {
    app.settings.prefs.hollow.apply(&mut app.hollow);
    app.settings.prefs.area.apply(&mut app.supports.edit);
    app.settings
        .prefs
        .support_tools
        .apply(&mut app.supports.edit);
    app.supports.raft = app
        .settings
        .prefs
        .raft
        .clone()
        .unwrap_or_else(crate::supports::default_raft);
    crate::support_presets::apply_remembered(app);
}

/// Note hollowing, support tool, painted-area and raft settings that
/// changed, to remember them.
fn remember(app: &mut App) {
    let hollow = crate::panels::HollowPrefs::of(&app.hollow);
    if app.settings.prefs.hollow != hollow {
        app.settings.prefs.hollow = hollow;
        app.settings.mark_prefs();
    }
    let area = crate::support_tools::AreaPrefs::of(&app.supports.edit);
    if app.settings.prefs.area != area {
        app.settings.prefs.area = area;
        app.settings.mark_prefs();
    }
    let tools = crate::support_tools::ToolPrefs::of(&app.supports.edit);
    if app.settings.prefs.support_tools != tools {
        app.settings.prefs.support_tools = tools;
        app.settings.mark_prefs();
    }
    crate::support_presets::remember(app);
    let raft = &app.supports.raft;
    let default = *raft == crate::supports::default_raft();
    if app.settings.prefs.raft.as_ref() != Some(raft)
        && !(default && app.settings.prefs.raft.is_none())
    {
        app.settings.prefs.raft = Some(raft.clone());
        app.settings.mark_prefs();
    }
}

/// Start from the default printer and resin (a user with no choices yet).
pub(crate) fn use_default_profiles(app: &mut App) {
    app.printer = PrinterProfile::fallback();
    app.resin = ResinProfile::fallback();
}

/// Select the printer and resin the preferences name; problems as notes.
fn apply_profiles(app: &mut App) -> Vec<String> {
    let dir = app.settings.dir.clone();
    let mut notes = Vec::new();
    if let Some(r) = app.settings.prefs.printer.clone() {
        match Slot::<PrinterProfile>::resolve(&r, dir.as_deref()) {
            Ok(p) => app.settings.printer.select(r, p, &mut app.printer),
            Err(e) => notes.push(crate::i18n::trf("Printer profile not loaded: {}", &[&e])),
        }
    } else {
        let p = app.printer.clone();
        app.settings.printer.sel = ProfileRef::Builtin(p.label());
        app.settings.printer.saved = p;
    }
    if let Some(r) = app.settings.prefs.resin.clone() {
        match Slot::<ResinProfile>::resolve(&r, dir.as_deref()) {
            Ok(p) => {
                let r = match r {
                    ProfileRef::Builtin(_) => ProfileRef::Builtin(p.label()),
                    user => user,
                };
                app.settings.resin.select(r, p, &mut app.resin)
            }
            Err(e) => notes.push(crate::i18n::trf("Resin profile not loaded: {}", &[&e])),
        }
    } else {
        let r = app.resin.clone();
        app.settings.resin.sel = ProfileRef::Builtin(r.label());
        app.settings.resin.saved = r;
    }
    notes
}

/// Settings > Back up settings…: write everything to one file.
fn back_up(app: &mut App) {
    let Some(dir) = app.settings.dir.clone() else {
        app.message = Some((tr("The home folder is unknown").into(), true));
        return;
    };
    let mut dialog = rfd::AsyncFileDialog::new()
        .set_title(tr("Back up settings"))
        .set_file_name(format!(
            "OffGrid Slicer settings.{}",
            crate::backup::EXTENSION
        ))
        .add_filter("Settings backup", &[crate::backup::EXTENSION]);
    if let Some(d) = crate::backup::default_folder() {
        dialog = dialog.set_directory(d);
    }
    file_window::ask(
        &mut app.file_window,
        dialog,
        Pick::Save,
        move |app, _, p| back_up_to(app, &dir, &p[0]),
    );
}

fn back_up_to(app: &mut App, dir: &Path, path: &Path) {
    app.message = Some(
        match crate::backup::collect(dir, &app.settings.prefs)
            .and_then(|b| crate::backup::write(path, &b))
        {
            Ok(()) => (
                crate::i18n::trf("Settings backed up to {}", &[&path.display()]),
                false,
            ),
            Err(e) => (crate::i18n::trf("Backup not written: {}", &[&e]), true),
        },
    );
}

/// Settings > Restore settings…: add a backup's profiles and presets and
/// take its preferences.
fn restore(app: &mut App) {
    if app.settings.dir.is_none() {
        app.message = Some((tr("The home folder is unknown").into(), true));
        return;
    }
    let mut dialog = rfd::AsyncFileDialog::new()
        .set_title(tr("Restore settings"))
        .add_filter("Settings backup", &[crate::backup::EXTENSION]);
    if let Some(d) = crate::backup::default_folder() {
        dialog = dialog.set_directory(d);
    }
    file_window::ask(
        &mut app.file_window,
        dialog,
        Pick::File,
        |app, _, p| match restore_from(app, &p[0]) {
            Ok(text) => app.message = Some((text, false)),
            Err(e) => app.message = Some((crate::i18n::trf("Not restored: {}", &[&e]), true)),
        },
    );
}

/// Restore the backup at `path` into the configuration folder and the
/// running app.
pub(crate) fn restore_from(app: &mut App, path: &Path) -> Result<String, String> {
    let dir = app
        .settings
        .dir
        .clone()
        .ok_or("the home folder is unknown")?;
    let b = crate::backup::read(path)?;
    let (prefs, done) = crate::backup::restore(&dir, &b, &app.settings.prefs)?;
    app.settings.prefs = prefs;
    app.settings.mark_prefs();
    app.settings.printer.reload(Some(&dir));
    app.settings.resin.reload(Some(&dir));
    let notes = apply_profiles(app);
    crate::support_presets::reload(app);
    let mut text = done.message();
    if !notes.is_empty() {
        text += &format!(" · {}", notes.join(" · "));
    }
    Ok(text)
}

/// Remember opened files in the recent list.
pub fn note_recent(app: &mut App, paths: &[PathBuf]) {
    for p in paths {
        let p = std::path::absolute(p).unwrap_or_else(|_| p.clone());
        app.settings.prefs.add_recent(p);
    }
    app.settings.mark_prefs();
}

/// The project was saved to `path`: remember it and drop the recovery copy.
pub fn project_saved(app: &mut App, path: &Path) {
    note_recent(app, &[path.to_path_buf()]);
    // Other tabs with unsaved changes keep the recovery copy.
    let open = app.tabs.current;
    if (0..app.tabs.count()).any(|i| i != open && crate::tabs::unsaved(app, i)) {
        return;
    }
    app.settings.autosave_version = crate::tabs::stamp(app);
    app.settings.dirty_since = None;
    if app.settings.recovery.is_none()
        && app.settings.autosave_job.is_none()
        && let Some(dir) = app.settings.dir()
    {
        remove_copies(dir, RECOVERY_FILE, RECOVERY_TABS);
    }
}

/// The app is closing normally: record it and remove the recovery copy
/// (unless the user has not yet decided whether to restore one).
pub fn clean_exit(app: &mut App) {
    let s = &mut app.settings;
    if let Some(job) = &mut s.autosave_job {
        let until = Instant::now() + Duration::from_secs(5);
        while job.poll().is_none() && !job.is_finished() && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    if s.recovery.is_none() {
        if let Some(dir) = s.dir() {
            remove_copies(dir, RECOVERY_FILE, RECOVERY_TABS);
        }
        s.prefs.last_clean_exit = Some(unix_now());
        s.mark_prefs();
    }
    keep_last_session(app);
    app.settings.flush_prefs(true);
}

/// Per-frame work: the window, the restore prompt, autosave, writing the
/// preferences, and the Cmd+, shortcut.
pub fn ui(app: &mut App, ctx: &egui::Context) {
    use egui::{Key, KeyboardShortcut, Modifiers};
    if ctx.input_mut(|i| i.consume_shortcut(&KeyboardShortcut::new(Modifiers::COMMAND, Key::Comma)))
    {
        app.settings.open = !app.settings.open;
    }
    remember(app);
    window(app, ctx);
    reset_dialog(app, ctx);
    recovery_dialog(app, ctx);
    last_session_dialog(app, ctx);
    outside_dialog(app, ctx);
    crate::versions::dialog(app, ctx);
    save_reminder(app, ctx);
    autosave_tick(app, ctx);
    if let Some(e) = app.settings.flush_prefs(false) {
        app.message = Some((
            crate::i18n::trf("Could not save preferences: {}", &[&e]),
            true,
        ));
    }
    if app.settings.prefs_dirty {
        ctx.request_repaint_after(Duration::from_secs(1));
    }
}

/// The Settings button's list (bottom of the left strip): the print
/// settings, autosave and the app's preferences, as menu rows
/// ([`crate::menus`]): actions, settings that are on or off (a tick), and
/// choices of a few (a submenu with a dot on the chosen one).
pub fn items(app: &mut App, ui: &mut egui::Ui) {
    use crate::menus::{self, Item};
    let key = crate::keymap::key_text(
        &app.settings.prefs.shortcuts,
        crate::keymap::Action::ResinSettings,
    );
    if Item::new(tr("Resin settings…"))
        .key(key)
        .show(ui)
        .on_hover_text(tr("Layer height, exposure, bottom layers and lift"))
        .clicked()
    {
        open_resin_settings(app);
    }
    if Item::new(tr("Print settings…"))
        .key("Cmd+,")
        .show(ui)
        .on_hover_text(tr("Printer, resin and image quality settings"))
        .clicked()
    {
        app.settings.open = true;
    }
    crate::users::menu_item(app, ui);
    menus::separator(ui);
    menus::sub(ui, "Autosave", |ui| {
        for m in AUTOSAVE_CHOICES {
            let text = if m == 0 {
                tr("Off").to_string()
            } else {
                crate::i18n::trf("Every {} min", &[&m])
            };
            if menus::radio(ui, app.settings.prefs.autosave_minutes == m, text).clicked() {
                app.settings.prefs.autosave_minutes = m;
                app.settings.dirty_since = None;
                app.settings.mark_prefs();
            }
        }
    });
    menus::sub(ui, "Remind me to save", |ui| {
        for m in REMIND_CHOICES {
            let text = if m == 0 {
                tr("Off").to_string()
            } else {
                crate::i18n::trf("After {} min", &[&m])
            };
            if menus::radio(ui, app.settings.prefs.remind_save_minutes == m, text).clicked() {
                app.settings.prefs.remind_save_minutes = m;
                app.settings.mark_prefs();
            }
        }
    });
    if menus::check(
        ui,
        &mut app.settings.prefs.reopen_last,
        "Offer the last plates at start",
    )
    .on_hover_text(tr(
        "When the app starts, offer to reopen what was on the plates when it last closed",
    ))
    .changed()
    {
        app.settings.mark_prefs();
    }
    let mut again = app.settings.prefs.reopen_without_asking;
    let r = Item::new(tr("Reopen them without asking"))
        .mark(menus::Mark::Check(again))
        .enabled(app.settings.prefs.reopen_last)
        .show(ui);
    if r.clicked() {
        again = !again;
        app.settings.prefs.reopen_without_asking = again;
        app.settings.mark_prefs();
    }
    let mut look = app.settings.prefs.network_search == Some(true);
    if menus::check(ui, &mut look, "Look for printers at start")
        .on_hover_text(tr(
            "When the app opens, look for printers on your network. The first time, macOS asks whether to allow it.",
        ))
        .changed()
    {
        app.settings.prefs.network_search = Some(look);
        app.settings.mark_prefs();
    }
    menus::separator(ui);
    menus::sub(ui, "Opening files", |ui| {
        let lift = app.orient.lift_mm;
        let text = crate::i18n::trf(
            "Lift imported models {} mm for supports",
            &[&format!("{:.1}", lift)],
        );
        let mut lift_on = app.settings.prefs.lift_on_import;
        if Item::new(text)
            .mark(menus::Mark::Check(lift_on))
            .show(ui)
            .on_hover_text(tr("The height is the supports lift in Orientation"))
            .clicked()
        {
            lift_on = !lift_on;
            app.settings.prefs.lift_on_import = lift_on;
            app.settings.mark_prefs();
        }
        if menus::check(
            ui,
            &mut app.settings.prefs.watch_files,
            "Offer to reload models when their file changes",
        )
        .changed()
        {
            app.settings.mark_prefs();
        }
        menus::separator(ui);
        menus::note(ui, "Projects added to a plate with models go");
        use crate::project_import::ProjectInto;
        let now = app.settings.prefs.project_into;
        for c in [ProjectInto::Ask].into_iter().chain(ProjectInto::CHOICES) {
            if menus::radio(ui, now == c, tr(c.label()))
                .on_hover_text(tr(
                    "Where the models of a project you open go while there are models on the plates",
                ))
                .clicked()
            {
                app.settings.prefs.project_into = c;
                app.settings.mark_prefs();
            }
        }
    });
    menus::sub(ui, "Models outside a new printer's plate", |ui| {
        for c in OutsideAfterPrinter::ALL {
            if menus::radio(
                ui,
                app.settings.prefs.outside_after_printer == c,
                tr(c.label()),
            )
            .clicked()
            {
                app.settings.prefs.outside_after_printer = c;
                app.settings.mark_prefs();
            }
        }
    });
    menus::sub(ui, "Model sizes in", |ui| {
        for (inch, name) in [(false, tr("millimetres")), (true, tr("inches"))] {
            if menus::radio(ui, app.settings.prefs.inches == inch, name)
                .on_hover_text(tr("Support, hollow and resin settings stay in millimetres"))
                .clicked()
            {
                app.settings.prefs.inches = inch;
                app.settings.mark_prefs();
            }
        }
    });
    // Language names are written in their own language.
    menus::sub(ui, "Language", |ui| {
        for (code, name, _) in crate::i18n::LANGUAGES {
            if menus::radio(ui, app.settings.prefs.language == *code, *name).clicked() {
                app.settings.prefs.language = (*code).into();
                app.settings.mark_prefs();
                ui.close();
            }
        }
    });
    if menus::check(ui, &mut app.settings.prefs.reduce_motion, "Reduce motion")
        .on_hover_text(tr(
            "Hover colors, folds, menus and tips change at once instead of fading. On by itself when the Mac reduces motion.",
        ))
        .changed()
    {
        app.settings.mark_prefs();
    }
    crate::updates::menu(app, ui);
    crate::performance::menu(app, ui);
    crate::spacemouse::menu(app, ui);
    crate::logs::menu(app, ui);
    if menus::item(ui, "Keyboard shortcuts…").clicked() {
        app.keymap.open = true;
    }
    menus::separator(ui);
    if menus::item(ui, "Back up settings…")
        .on_hover_text(tr(
            "Preferences, your printer and resin profiles and support presets in one file",
        ))
        .clicked()
    {
        ui.close();
        back_up(app);
    }
    if menus::item(ui, "Restore settings…")
        .on_hover_text(tr(
            "Adds a backup's profiles and presets; nothing of yours is replaced",
        ))
        .clicked()
    {
        ui.close();
        restore(app);
    }
    if menus::item(ui, "Reset all preferences…").clicked() {
        app.settings.asking_reset = true;
        ui.close();
    }
}

/// Put every preference back as it was at installation. The chosen
/// printer and resin, recent files and printer connections stay, as do
/// profiles and presets (they are not preferences). The old preferences
/// are first copied beside them, never over another file; returns that
/// copy's path (`None` without a configuration folder).
pub fn reset_preferences(app: &mut App) -> Result<Option<PathBuf>, String> {
    let old = app.settings.prefs.clone();
    let backup = match app.settings.dir() {
        Some(dir) => {
            let path = crate::batch::free_path(dir, "preferences-backup.json");
            let text = serde_json::to_string_pretty(&old).map_err(|e| e.to_string())? + "\n";
            write_atomic(&path, text.as_bytes())?;
            Some(path)
        }
        None => None,
    };
    app.settings.prefs = Preferences {
        printer: old.printer,
        resin: old.resin,
        recent_files: old.recent_files,
        last_clean_exit: old.last_clean_exit,
        tour_seen: old.tour_seen,
        network_search: old.network_search,
        prusa: old.prusa,
        network_printer: old.network_printer,
        usb: old.usb,
        pushover: old.pushover,
        ..Preferences::default()
    };
    apply_remembered(app);
    app.settings.mark_prefs();
    if let Some(e) = app.settings.flush_prefs(true) {
        return Err(e);
    }
    Ok(backup)
}

/// "Reset all preferences?", while asked.
fn reset_dialog(app: &mut App, ctx: &egui::Context) {
    if !app.settings.asking_reset {
        return;
    }
    let mut reset = None;
    egui::Window::new(tr("Reset all preferences?"))
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        .show(ctx, |ui| {
            ui.label(tr(
                "Every preference goes back to how it was when the app was installed: \
                 image settings, shortcuts, look, language, units and the rest. Your \
                 printer and resin choice, recent files, printer connections, profiles \
                 and presets stay. A copy of the old preferences is kept.",
            ));
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if Button::new("Reset").show(ui).clicked() {
                    reset = Some(true);
                }
                if Button::new("Cancel").show(ui).clicked() {
                    reset = Some(false);
                }
            });
        });
    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        reset = Some(false);
    }
    let Some(reset) = reset else { return };
    app.settings.asking_reset = false;
    if reset {
        app.message = Some(match reset_preferences(app) {
            Ok(Some(copy)) => (
                crate::i18n::trf(
                    "Preferences reset; the old ones are in {}",
                    &[&copy.display()],
                ),
                false,
            ),
            Ok(None) => (tr("Preferences reset").into(), false),
            Err(e) => (
                crate::i18n::trf("Could not reset preferences: {}", &[&e]),
                true,
            ),
        });
    }
}

/// "Open recent" submenu for the File menu.
pub fn recent_menu(app: &mut App, ui: &mut egui::Ui, ctx: &egui::Context) {
    use crate::menus::{self, Item};
    menus::sub(ui, "Open recent", |ui| {
        if app.settings.prefs.recent_files.is_empty() {
            menus::note(ui, "No recent files");
            return;
        }
        let mut open = None;
        for p in &app.settings.prefs.recent_files {
            let name = p
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| p.display().to_string());
            let found = p.exists();
            let r = Item::new(name).enabled(found).show(ui);
            let r = if found {
                r.on_hover_text(p.display().to_string())
            } else {
                r.on_disabled_hover_text(crate::i18n::trf("{} (not found)", &[&p.display()]))
            };
            if r.clicked() {
                open = Some(p.clone());
            }
        }
        menus::separator(ui);
        if menus::item(ui, "Clear list").clicked() {
            app.settings.prefs.recent_files.clear();
            app.settings.mark_prefs();
        }
        if let Some(p) = open {
            app.open_paths(ctx, vec![p]);
        }
    });
}

// ===== Prepare panel summary ================================================

/// The printer and resin pickers, their key values and Resin settings
/// (the Prepare panel's section and the printer chip's menu).
pub fn pickers(app: &mut App, ui: &mut egui::Ui) {
    printer_and_resin(app, ui);
    resin_values(app, ui);
}

/// The printer and resin pickers alone (the first-run setup shows these).
pub fn printer_and_resin(app: &mut App, ui: &mut egui::Ui) {
    theme::key(ui, "Printer");
    let o = picker(ui, &mut app.settings.printer, &mut app.printer);
    after_printer(app, o);
    crate::printer_list::open_button(app, ui);
    theme::key(ui, "Resin profile");
    let o = picker(ui, &mut app.settings.resin, &mut app.resin);
    after_resin(app, o);
    makers_resin_offer(app, ui);
}

/// The maker's recommended resin settings for the printer in use, offered
/// as the starting point while a built-in profile other than them is in
/// use, unchanged: never in place of the person's own profile or of
/// changes not yet saved, and only used when asked.
fn makers_resin_offer(app: &mut App, ui: &mut egui::Ui) {
    let Some(r) = makers_resin(&app.printer.name) else {
        return;
    };
    let slot = &app.settings.resin;
    let builtin = matches!(slot.sel, ProfileRef::Builtin(_));
    if !builtin || slot.sel == ProfileRef::Builtin(r.label()) || slot.saved != app.resin {
        return;
    }
    let mut short = r.clone();
    short.printer.clear();
    ui.label(Text::muted(crate::i18n::trf(
        "The maker recommends {} for this printer.",
        &[&short.identity()],
    )));
    if Button::new("Use the maker's settings")
        .icon(Icon::Resin)
        .show(ui)
        .on_hover_text(r.comment.clone())
        .clicked()
        && let Some(name) = use_makers_resin(app, &app.printer.name.clone())
    {
        app.message = Some((crate::i18n::trf("Now using {}", &[&name]), false));
    }
}

/// The maker's recommended resin settings built in for the printer named
/// `printer`, if the app has them.
pub fn makers_resin(printer: &str) -> Option<ResinProfile> {
    profiles::builtin_resins()
        .into_iter()
        .find(|r| r.official && r.printer == printer)
}

/// The Prepare panel's Resin section: what the slices will use, and the
/// way to change it.
pub fn resin_section(app: &mut App, ui: &mut egui::Ui) {
    theme::info(ui, "Resin", |ui| resin_values(app, ui));
}

/// The resin's key values and Resin settings.
fn resin_values(app: &mut App, ui: &mut egui::Ui) {
    let r = &app.resin;
    theme::row(
        ui,
        "Layer height",
        &format!("{} µm", fmt_num(r.normal.layer_height_um)),
    );
    theme::row(
        ui,
        "Exposure time",
        &format!("{} s", fmt_num(r.normal.exposure_s)),
    );
    theme::row(
        ui,
        "Bottom exposure",
        &crate::i18n::trf(
            "{} s × {} layers",
            &[&fmt_num(r.bottom.exposure_s), &r.bottom_layer_count],
        ),
    );
    let e = &app.settings.prefs.effects;
    theme::row(ui, "Image", &effects_text(e));
    let tip = crate::keymap::with_key(
        &app.settings.prefs.shortcuts,
        tr("Change the layer height, exposure, bottom layers and lift"),
        crate::keymap::Action::ResinSettings,
    );
    if Button::new("Resin settings…")
        .icon(Icon::Resin)
        .searched()
        .show(ui)
        .on_hover_text(tip)
        .clicked()
    {
        open_resin_settings(app);
    }
}

fn effects_text(e: &ImageEffects) -> String {
    let aa = if e.anti_aliasing.is_on() {
        crate::i18n::trf(
            "anti-aliasing x{}{}",
            &[
                &e.anti_aliasing.level(),
                &if e.hd_anti_aliasing { " HD" } else { "" },
            ],
        )
    } else {
        tr("no anti-aliasing").to_string()
    };
    let mut s = aa;
    if e.blur_px > 0 {
        s.push_str(&crate::i18n::trf(", blur {} px", &[&e.blur_px]));
        if e.dilate_blur {
            s.push_str(" outward");
        }
    }
    if e.grey_offset_pct > 0 {
        s.push_str(&crate::i18n::trf(", grey {} %", &[&e.grey_offset_pct]));
    }
    match e.interior {
        InteriorMode::Solid => {}
        InteriorMode::Dim => s.push_str(&crate::i18n::trf(
            ", inside at {} %",
            &[&e.interior_dim_pct],
        )),
        InteriorMode::Grid => s.push_str(crate::i18n::tr(", inside grid walls")),
        InteriorMode::Diagonal => s.push_str(crate::i18n::tr(", inside diagonal walls")),
        InteriorMode::Lattice => s.push_str(crate::i18n::tr(", inside lattice")),
        InteriorMode::Gyroid => s.push_str(crate::i18n::tr(", inside gyroid")),
    }
    s
}

/// A number without trailing zeros (at most 3 decimals).
fn fmt_num(v: f64) -> String {
    let s = format!("{v:.3}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

fn after_printer(app: &mut App, o: Outcome) {
    if o.values {
        app.scene.set_printer(app.printer.name.clone());
        app.changed();
        outside_after_printer(app);
    }
    if o.selection {
        app.settings.prefs.printer = Some(app.settings.printer.sel.clone());
        app.settings.mark_prefs();
    }
    if let Some(m) = o.message {
        app.settings.status = Some(m);
    }
}

/// Use `values` as the printer, as picking it from the printer profile
/// list does: `sel` is a built-in by its name, or one of the user's by its
/// file (the printer list's Use this printer).
pub fn use_printer(app: &mut App, sel: ProfileRef, values: PrinterProfile) {
    if sel == app.settings.printer.sel && values == app.printer {
        return;
    }
    app.settings.printer.select(sel, values, &mut app.printer);
    after_printer(
        app,
        Outcome {
            values: true,
            selection: true,
            message: None,
        },
    );
}

/// Use the maker's recommended resin settings built in for the printer
/// named `printer`, if the app has them: their name.
pub fn use_makers_resin(app: &mut App, printer: &str) -> Option<String> {
    let r = makers_resin(printer)?;
    Some(use_resin(app, ProfileRef::Builtin(r.label()), r))
}

/// Use the resin profile last used with the printer named `printer`, if
/// one was and it can still be read: its name.
pub fn use_last_resin(app: &mut App, printer: &str) -> Option<String> {
    let r = app.settings.prefs.resin_by_printer.get(printer)?.clone();
    let p = Slot::<ResinProfile>::resolve(&r, app.settings.dir.as_deref()).ok()?;
    let r = match r {
        ProfileRef::Builtin(_) => ProfileRef::Builtin(p.label()),
        user => user,
    };
    Some(use_resin(app, r, p))
}

/// Note the resin profile in use as the one last used with the printer in
/// use.
pub fn remember_resin(app: &mut App) {
    let (printer, sel) = (app.printer.name.clone(), app.settings.resin.sel.clone());
    if app.settings.prefs.resin_by_printer.get(&printer) != Some(&sel) {
        app.settings.prefs.resin_by_printer.insert(printer, sel);
        app.settings.mark_prefs();
    }
}

/// Use `values` as the resin, as picking it from the resin profile list
/// does: its name, without the printer it is for.
fn use_resin(app: &mut App, sel: ProfileRef, values: ResinProfile) -> String {
    let mut short = values.clone();
    short.printer.clear();
    if sel != app.settings.resin.sel || values != app.resin {
        app.settings.resin.select(sel, values, &mut app.resin);
        after_resin(
            app,
            Outcome {
                values: true,
                selection: true,
                message: None,
            },
        );
    }
    short.identity()
}

/// The user's own printer profiles that can be read: file and values.
pub fn user_printers(app: &App) -> Vec<(String, PrinterProfile)> {
    app.settings
        .printer
        .user
        .iter()
        .filter_map(|(f, p)| p.as_ref().ok().map(|p| (f.clone(), p.clone())))
        .collect()
}

fn after_resin(app: &mut App, o: Outcome) {
    if o.values {
        app.scene.set_resin(app.resin.header_name());
        app.changed();
    }
    if o.selection {
        // Another profile: its own values are the ones to go back to.
        app.settings.resin_from = None;
        app.settings.prefs.resin = Some(app.settings.resin.sel.clone());
        app.settings.mark_prefs();
        remember_resin(app);
    }
    if let Some(m) = o.message {
        app.settings.status = Some(m);
    }
}

/// Today, `YYYY-MM-DD` (UTC).
/// "Proven by a good print" for the selected resin profile: Mark as proven
/// once a print came out well, after which Save leaves it alone; Unlock to
/// change it again.
fn proven_controls(app: &mut App, ui: &mut egui::Ui) -> Outcome {
    let mut out = Outcome::default();
    let dir = app.settings.dir.clone();
    let slot = &mut app.settings.resin;
    let (ProfileRef::User(file), Some(folder)) = (
        slot.sel.clone(),
        Slot::<ResinProfile>::folder(dir.as_deref()),
    ) else {
        return out;
    };
    // The profile to write and what to say once it is written.
    let mut write: Option<(ResinProfile, String)> = None;
    let modified = slot.saved != app.resin;
    ui.horizontal_wrapped(|ui| match slot.saved.proven.clone() {
        Some(p) => {
            let print = if p.print.is_empty() {
                String::new()
            } else {
                format!(" ({})", p.print)
            };
            ui.label(Text::ok(crate::i18n::trf(
                "Proven by a good print on {}{}",
                &[&p.on, &print],
            )));
            if matches!(slot.confirm, Some(Confirm::Unlock)) {
                ui.label(Text::warn(tr(
                    "Unlock? Its settings can then change, and it is no longer proven",
                )));
                if Button::new("Unlock").icon(Icon::Unlock).show(ui).clicked() {
                    let r = ResinProfile {
                        proven: None,
                        ..slot.saved.clone()
                    };
                    let done = crate::i18n::trf("Unlocked {}", &[&r.identity()]);
                    write = Some((r, done));
                }
                if Button::new("Keep").show(ui).clicked() {
                    slot.confirm = None;
                }
            } else if Button::new("Unlock…")
                .icon(Icon::Unlock)
                .show(ui)
                .on_hover_text(tr("Allow changes to these proven settings"))
                .clicked()
            {
                slot.confirm = Some(Confirm::Unlock);
            }
        }
        None => {
            if Button::new("Mark as proven")
                .icon(Icon::Check)
                .enabled(!modified)
                .show(ui)
                .on_hover_text(tr(
                    "A print with these settings came out well: keep them exactly as they \
                     are from now on",
                ))
                .on_disabled_hover_text(tr("Save the changes first"))
                .clicked()
            {
                let print = app
                    .last_export
                    .as_ref()
                    .and_then(|p| p.file_name())
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let r = ResinProfile {
                    proven: Some(Proven {
                        on: rs_engine::today_local(),
                        print,
                    }),
                    ..slot.saved.clone()
                };
                let done = crate::i18n::trf("{} is proven", &[&r.identity()]);
                write = Some((r, done));
            }
        }
    });
    if let Some((r, done)) = write {
        match r.write_file(&folder.join(&file)) {
            Ok(()) => {
                slot.select(ProfileRef::User(file), r, &mut app.resin);
                slot.reload(dir.as_deref());
                out.values = true;
                out.message = Some((done, false));
            }
            Err(e) => out.message = Some((e.to_string(), true)),
        }
    }
    out
}

/// What the Preview step warns about the resin profile: settings made for
/// another printer, or proven settings changed for this print.
pub(crate) fn resin_problems(app: &App) -> Vec<String> {
    let mut out = Vec::new();
    let r = &app.resin;
    if let Some(other) = r.other_printer(&app.printer.name) {
        out.push(crate::i18n::trf(
            "The resin profile {} is set up for the {}, not the {}: its exposure may be \
             wrong for this printer",
            &[&r.identity(), &other, &app.printer.name.trim()],
        ));
    }
    let (printer, resin) = (app.printer.name.trim(), r.identity());
    let args: [&dyn std::fmt::Display; 2] = [&printer, &resin];
    match rs_core::stuck_layers(&app.printer, r) {
        [true, true] => out.push(crate::i18n::trf(
            "The {} lifts instead of tilting its vat, but the resin profile {} gives none of \
             its layers a lift: they would stay stuck to the vat film. Set a lift distance in \
             the resin profile",
            &args,
        )),
        [true, false] => out.push(crate::i18n::trf(
            "The {} lifts instead of tilting its vat, but the resin profile {} gives its \
             bottom layers no lift: they would stay stuck to the vat film. Set a lift distance \
             in the resin profile",
            &args,
        )),
        [false, true] => out.push(crate::i18n::trf(
            "The {} lifts instead of tilting its vat, but the resin profile {} gives its \
             normal layers no lift: they would stay stuck to the vat film. Set a lift distance \
             in the resin profile",
            &args,
        )),
        [false, false] => {}
    }
    let saved = &app.settings.resin.saved;
    if saved.proven.is_some() && saved != r {
        out.push(crate::i18n::trf(
            "The proven settings of {} were changed for this print",
            &[&saved.identity()],
        ));
    }
    out
}

// ===== Window ===============================================================

fn window(app: &mut App, ctx: &egui::Context) {
    if !app.settings.open {
        return;
    }
    next_label_column(ctx);
    // Escape closes the window, however it was opened, unless a field has
    // the keyboard (the key leaves the field), a list is or was just open
    // (the key closes the list) or the reset question is up.
    let list_open = egui::Popup::is_any_open(ctx);
    let list_was_open = std::mem::replace(&mut app.settings.list_was_open, list_open);
    let escape = !ctx.egui_wants_keyboard_input()
        && !list_open
        && !list_was_open
        && !app.settings.asking_reset
        && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
    let mut open = !escape;
    let shown = egui::Window::new(tr("Print settings"))
        .open(&mut open)
        // Below the menu and tool bars, beside the tool strip.
        .default_pos(crate::layout::WINDOW_POS)
        // Wide enough for every tab's widest row, so switching tabs does
        // not change the window's width (and with it every right edge).
        .default_width(640.0)
        .min_width(640.0)
        .default_height(620.0)
        .resizable(true)
        .collapsible(false)
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                for (tab, icon, text) in [
                    (Tab::Resin, Icon::Resin, "Resin"),
                    (Tab::Printer, Icon::Printer, "Printer"),
                    (Tab::Image, Icon::ImageQuality, "Image quality"),
                ] {
                    let r = crate::icons::toggle(ui, app.settings.tab == tab, icon, text);
                    let r = crate::ui_kit::audit::not_a_setting(r, "a tab: which settings show");
                    let name = crate::i18n::trf("{} settings", &[&tr(text)]);
                    if r.accessible_name(name).clicked() {
                        app.settings.tab = tab;
                    }
                }
            });
            if let Some((m, err)) = &app.settings.status {
                ui.label(Text::tinted(
                    m,
                    if *err { color::error() } else { color::ok() },
                ));
            }
            ui.separator();
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| match app.settings.tab {
                    Tab::Printer => printer_tab(app, ui),
                    Tab::Resin => resin_tab(app, ui),
                    Tab::Image => image_tab(app, ui),
                });
        });
    if std::mem::take(&mut app.settings.raise)
        && let Some(w) = shown
    {
        ctx.move_to_top(w.response.layer_id);
    }
    app.settings.open = open;
}

/// Validation problems of the values being edited. Fields that show a
/// problem are outlined in red and the messages listed under their group;
/// anything not shown by a field is listed at the end.
struct Errors {
    list: Vec<FieldError>,
    shown: Vec<Cell<bool>>,
}

impl Errors {
    fn of(r: Result<(), ProfileError>) -> Self {
        let list = match r {
            Ok(()) => Vec::new(),
            Err(ProfileError::Invalid(v)) => v,
            Err(e) => vec![FieldError {
                field: String::new(),
                message: e.to_string(),
            }],
        };
        let shown = list.iter().map(|_| Cell::new(false)).collect();
        Self { list, shown }
    }

    fn is_empty(&self) -> bool {
        self.list.is_empty()
    }

    /// Messages for `field`, marked as shown.
    fn take(&self, field: &str) -> Vec<String> {
        self.list
            .iter()
            .zip(&self.shown)
            .filter(|(e, _)| e.field == field)
            .map(|(e, s)| {
                s.set(true);
                e.message.clone()
            })
            .collect()
    }

    fn unshown(&self) -> Vec<String> {
        self.list
            .iter()
            .zip(&self.shown)
            .filter(|(_, s)| !s.get())
            .map(|(e, _)| e.to_string())
            .collect()
    }
}

/// Collects the messages of one group of fields.
struct Form<'a> {
    errs: &'a Errors,
    notes: Vec<String>,
    changed: bool,
}

impl<'a> Form<'a> {
    fn new(errs: &'a Errors) -> Self {
        Self {
            errs,
            notes: Vec::new(),
            changed: false,
        }
    }

    /// Is `field` invalid? Its messages are queued under `label`.
    fn bad(&mut self, field: &str, label: &str) -> bool {
        let label = tr(label);
        let m = self.errs.take(field);
        let bad = !m.is_empty();
        self.notes
            .extend(m.into_iter().map(|m| format!("{label}: {m}")));
        bad
    }

    fn show_notes(&mut self, ui: &mut egui::Ui) {
        for n in self.notes.drain(..) {
            ui.label(Text::error(n));
        }
    }
}

/// Add a widget, outlined in red when `bad`.
fn outlined(ui: &mut egui::Ui, bad: bool, add: impl FnOnce(&mut egui::Ui) -> bool) -> bool {
    // Always in a scope, so the field keeps its id (and an agent's handle
    // on it) when it turns red or back.
    ui.scope(|ui| {
        if bad {
            let w = &mut ui.visuals_mut().widgets;
            for s in [&mut w.inactive, &mut w.hovered, &mut w.active] {
                s.bg_stroke = Stroke::new(1.5, color::error());
            }
        }
        add(ui)
    })
    .inner
}

/// Where the print settings window keeps the width of its label column:
/// the widest label of the last frame, and of this frame so far.
fn label_column_id() -> egui::Id {
    egui::Id::unique("settings label column")
}

/// Begin a frame of the print settings window: the widest label of the
/// last frame sets the label column of this one.
fn next_label_column(ctx: &egui::Context) {
    ctx.data_mut(|d| {
        let (_, widest) = d
            .get_temp::<(f32, f32)>(label_column_id())
            .unwrap_or_default();
        d.insert_temp::<(f32, f32)>(label_column_id(), (widest, 0.0));
    });
}

/// The print settings window's one label column: as wide as its widest
/// label, and at least [`size::LABEL_W`], so every group's fields line
/// up whatever the language.
fn label_column(ctx: &egui::Context) -> f32 {
    ctx.data(|d| d.get_temp::<(f32, f32)>(label_column_id()))
        .map_or(0.0, |(w, _)| w)
        .max(size::LABEL_W)
}

/// A [`theme::form`] of the print settings: `cols` cells a row, a
/// [`label`] first, then fields [`size::VALUE_W`] wide.
fn form(ui: &mut egui::Ui, id: &str, cols: usize, body: impl FnOnce(&mut egui::Ui)) {
    theme::form(egui::Grid::new(id))
        .num_columns(cols)
        // The label column is set by the labels themselves.
        .min_col_width(size::VALUE_W)
        .show(ui, |ui| {
            ROW.with(|c| *c.borrow_mut() = None);
            body(ui);
            ROW.with(|c| *c.borrow_mut() = None);
        });
}

/// Two fields side by side, or one wide field (a name), so its right edge
/// meets theirs.
const WIDE_W: f32 = size::VALUE_W * 2.0 + 12.0;

thread_local! {
    /// The card of the row being drawn, with why it is off if it is: its
    /// label opens it, and so does each field and switch on the row
    /// ([`row_card`]). Set by the row's label, cleared by a row without.
    static ROW: std::cell::RefCell<Option<(Topic, Option<String>)>> =
        const { std::cell::RefCell::new(None) };
}

/// `r` opens its row's card, if the row has one.
fn row_card(r: egui::Response) -> egui::Response {
    match ROW.with(|c| c.borrow().clone()) {
        Some((topic, off)) => explain::on_hover_off(r, topic, off.as_deref()),
        None => r,
    }
}

/// A row's label in the window's label column; its id names the row's
/// field (`Response::labelled_by`). Its hint is its card's words.
fn label(ui: &mut egui::Ui, text: &'static str, hint: &'static str) -> egui::Id {
    match card(text, hint) {
        Some(topic) => explained_label(ui, text, topic),
        None => {
            ROW.with(|c| *c.borrow_mut() = None);
            label_cell(ui, text).id
        }
    }
}

/// The card of a row named `text` with the hint `hint`: the hint's words,
/// or for a row with none, its own.
fn card(text: &'static str, hint: &'static str) -> Option<Topic> {
    use crate::explain::Words as W;
    // A setting whose card has a picture: the card's words are the row's.
    if let Some(t) = Topic::WINDOW
        .into_iter()
        .find(|t| t.title() == text && t.sentence() == hint)
    {
        return Some(t);
    }
    if !hint.is_empty() {
        return Some(Topic::Hint(text, hint));
    }
    Some(Topic::Words(match text {
        "Printer profile" => W::PrinterProfile,
        "Use the mask" => W::UseTheMask,
        "Grid" => W::MaskGrid,
        _ => return None,
    }))
}

/// A [`label`] whose card explains its setting.
fn explained_label(ui: &mut egui::Ui, text: &str, topic: Topic) -> egui::Id {
    explained_label_off(ui, text, topic, None)
}

/// [`explained_label`] of a setting that is off for the reason `off`
/// (see [`explain::on_hover_off`]).
fn explained_label_off(ui: &mut egui::Ui, text: &str, topic: Topic, off: Option<&str>) -> egui::Id {
    let r = label_cell(ui, text);
    let id = r.id;
    ROW.with(|c| *c.borrow_mut() = Some((topic, off.map(str::to_owned))));
    explain::on_hover_off(r, topic, off);
    id
}

/// Why the platform's lift and retract settings are dimmed: the printer
/// peels by tilting and its Z lift and retract is off.
const Z_LIFT_OFF: &str = "On only when Z lift and retract is on";

/// Why the rim's grey level is dimmed.
const GREY_OFF: &str = "On only when Grey compensation is on";

/// The card that explains a resin setting, by its profile field
/// (`normal.exposure_s`); `None` where the words are enough.
fn resin_topic(field: &str) -> Option<Topic> {
    Some(match field {
        "normal.layer_height_um" => Topic::LayerHeight,
        "normal.exposure_s" => Topic::ExposureTime,
        "bottom.exposure_s" => Topic::BottomExposure,
        "bottom_layer_count" => Topic::BottomLayers,
        "normal.lift_mm" => Topic::LiftDistance,
        "normal.lift_speed_mm_min" => Topic::LiftSpeed,
        "normal.pwm_percent" => Topic::LightIntensity,
        "normal.lift2_mm" => Topic::Lift2Distance,
        "normal.lift2_speed_mm_min" => Topic::Lift2Speed,
        "normal.retract_speed_mm_min" => Topic::RetractSpeed,
        "normal.retract2_mm" => Topic::Retract2Distance,
        "normal.retract2_speed_mm_min" => Topic::Retract2Speed,
        _ => return None,
    })
}

/// A row's label, explained by its field's card if it has one, else by
/// `hint`.
fn field_label(ui: &mut egui::Ui, text: &'static str, hint: &'static str, field: &str) -> egui::Id {
    field_label_off(ui, text, hint, field, None)
}

/// [`field_label`] of a row that is off for the reason `off`.
fn field_label_off(
    ui: &mut egui::Ui,
    text: &'static str,
    hint: &'static str,
    field: &str,
    off: Option<&str>,
) -> egui::Id {
    match resin_topic(field).or_else(|| card(text, hint)) {
        Some(topic) => explained_label_off(ui, text, topic, off),
        None => {
            ROW.with(|c| *c.borrow_mut() = None);
            label_cell(ui, text).id
        }
    }
}

/// A field that shows its row's card too (`field` as for [`resin_topic`]).
fn explained(r: egui::Response, field: &str) -> egui::Response {
    explained_off(r, field, None)
}

/// [`explained`] for a field that is off for the reason `off`. A field
/// drawn by [`number`] under its row's label opens that card already.
fn explained_off(r: egui::Response, field: &str, off: Option<&str>) -> egui::Response {
    let shown = ROW.with(|c| c.borrow().as_ref().map(|(t, _)| *t));
    match resin_topic(field) {
        Some(topic) if shown != Some(topic) => explain::on_hover_off(r, topic, off),
        _ => r,
    }
}

/// [`label`]'s words in the label column.
fn label_cell(ui: &mut egui::Ui, text: &str) -> egui::Response {
    let column = label_column(ui.ctx());
    let r = ui
        .horizontal(|ui| {
            let r = theme::key(ui, text);
            // Room after a short label, so the column is as wide in
            // every form of the window.
            let room = column - r.rect.width() - ui.spacing().item_spacing.x;
            if room > 0.0 {
                ui.add_space(room);
            }
            r
        })
        .inner;
    let width = r.rect.width();
    ui.ctx().data_mut(|d| {
        let c = d.get_temp_mut_or_default::<(f32, f32)>(label_column_id());
        c.1 = c.1.max(width);
    });
    r
}

/// An empty grid cell: takes the cell's place without a widget a screen
/// reader or agent would stop at.
fn blank(ui: &mut egui::Ui) {
    ROW.with(|c| *c.borrow_mut() = None);
    ui.allocate_exact_size(egui::Vec2::ZERO, egui::Sense::hover());
}

/// A number field [`size::VALUE_W`] wide, so a form's fields line up; it
/// opens its row's card ([`row_card`]).
fn number(ui: &mut egui::Ui, value: impl egui::Widget) -> egui::Response {
    row_card(ui.add_sized([size::VALUE_W, size::ROW_H], value))
}

fn drag_f64(
    ui: &mut egui::Ui,
    v: &mut f64,
    lim: Limit,
    speed: f64,
    suffix: &'static str,
) -> egui::Response {
    number(
        ui,
        limits::Field::new(v, lim)
            .speed(speed)
            .suffix(suffix)
            .decimals(3),
    )
}

/// A length kept in µm (`lim` too), edited in mm, named by the label
/// `name`.
fn drag_um(ui: &mut egui::Ui, name: egui::Id, um: &mut u32, lim: Limit) -> bool {
    let mut mm = f64::from(*um) / 1000.0;
    let lim_mm = Limit::new(lim.min / 1000.0, lim.max / 1000.0);
    let changed = number(
        ui,
        limits::Field::new(&mut mm, lim_mm)
            .speed(0.01)
            .decimals(2)
            .suffix(" mm"),
    )
    .labelled_by(name)
    .changed();
    if changed {
        *um = (mm * 1000.0).round() as u32;
    }
    changed
}

/// Inside the model: solid, dimmed or a grid of walls.
fn interior_rows(ui: &mut egui::Ui, f: &mut Form, e: &mut ImageEffects) {
    label(
        ui,
        "Inside",
        "What the light does inside the model, away from every surface. The outside \
         and a skin under the top and over the bottom always print solid.",
    );
    let mut pick = |ui: &mut egui::Ui| {
        ui.horizontal_wrapped(|ui| {
            for (mode, text) in [
                (InteriorMode::Solid, "Solid"),
                (InteriorMode::Dim, "Dimmed"),
                (InteriorMode::Grid, "Grid walls"),
                (InteriorMode::Diagonal, "Diagonal walls"),
                (InteriorMode::Lattice, "Lattice"),
                (InteriorMode::Gyroid, "Gyroid"),
            ] {
                let r = segmented::toggle(ui, e.interior == mode, text);
                if r.clicked() && e.interior != mode {
                    e.interior = mode;
                    f.changed = true;
                }
            }
        });
    };
    // One card for the whole row of patterns, so it opens above or below
    // them and not over the others.
    match ROW.with(|c| c.borrow().as_ref().map(|(t, _)| *t)) {
        Some(topic) => explain::row(ui, topic, pick),
        None => pick(ui),
    }
    ui.end_row();
    if e.interior == InteriorMode::Solid {
        return;
    }
    for (field, text, hint, v, range) in [
        (
            "interior_wall_um",
            "Wall",
            "Solid kept inside every outline",
            &mut e.interior_wall_um,
            limits::INTERIOR_WALL_UM,
        ),
        (
            "interior_skin_um",
            "Top and bottom skin",
            "Solid kept under top surfaces and over bottom ones",
            &mut e.interior_skin_um,
            limits::INTERIOR_SKIN_UM,
        ),
    ] {
        let name = label(ui, text, hint);
        let bad = f.bad(field, text);
        f.changed |= outlined(ui, bad, |ui| drag_um(ui, name, v, range));
        ui.end_row();
    }
    if e.interior == InteriorMode::Dim {
        let name = label(ui, "Inside light", "Light inside, as a share of full light");
        let bad = f.bad("interior_dim_pct", "Inside light");
        f.changed |= outlined(ui, bad, |ui| {
            number(
                ui,
                limits::Field::byte(&mut e.interior_dim_pct, limits::INTERIOR_DIM_PCT).suffix(" %"),
            )
            .labelled_by(name)
            .changed()
        });
        ui.end_row();
    } else {
        // The spacing leaves room between the walls: at least the wall
        // and a little more, and it follows a thicker wall.
        let pitch_lim = limits::infill_pitch_um(f64::from(e.infill_line_um));
        let line_before = e.infill_line_um;
        for (field, text, hint, v, range) in [
            (
                "infill_pitch_um",
                "Inside spacing",
                "Distance between the inside walls (one repeat of a gyroid)",
                &mut e.infill_pitch_um,
                pitch_lim,
            ),
            (
                "infill_line_um",
                "Inside wall",
                "Thickness of the inside walls",
                &mut e.infill_line_um,
                limits::INFILL_LINE_UM,
            ),
        ] {
            let name = label(ui, text, hint);
            let bad = f.bad(field, text);
            f.changed |= outlined(ui, bad, |ui| drag_um(ui, name, v, range));
            ui.end_row();
        }
        if e.infill_line_um != line_before {
            let least = limits::infill_pitch_um(f64::from(e.infill_line_um)).min;
            e.infill_pitch_um = e.infill_pitch_um.max(least as u32);
        }
        blank(ui);
        ui.label(
            Text::warn(tr(
                "The inside stays liquid resin: add drain holes to empty it.",
            ))
            .size(text::HELP_SIZE),
        );
        ui.end_row();
    }
}

fn drag_u32(ui: &mut egui::Ui, v: &mut u32, lim: Limit, suffix: &'static str) -> egui::Response {
    number(ui, limits::Field::count(v, lim).suffix(suffix))
}

/// A labelled single-value grid row.
#[allow(clippy::too_many_arguments)]
fn num_row(
    ui: &mut egui::Ui,
    f: &mut Form,
    text: &'static str,
    hint: &'static str,
    field: &str,
    v: &mut f64,
    lim: Limit,
    speed: f64,
    suffix: &'static str,
) {
    let name = field_label(ui, text, hint, field);
    let bad = f.bad(field, text);
    f.changed |= outlined(ui, bad, |ui| {
        explained(drag_f64(ui, v, lim, speed, suffix), field)
            .labelled_by(name)
            .changed()
    });
    ui.end_row();
}

/// An On/Off button named `name` (its row's label), so each is told apart
/// and says whether it is on.
fn switch(ui: &mut egui::Ui, v: &mut bool, name: &str) -> bool {
    let r = segmented::toggle(ui, *v, if *v { tr("On") } else { tr("Off") });
    let clicked = row_card(r.accessible_name(tr(name))).clicked();
    if clicked {
        *v = !*v;
    }
    clicked
}

/// An on/off row; returns its label's id.
fn switch_row(
    ui: &mut egui::Ui,
    f: &mut Form,
    text: &'static str,
    hint: &'static str,
    v: &mut bool,
) -> egui::Id {
    let name = label(ui, text, hint);
    f.changed |= switch(ui, v, text);
    ui.end_row();
    name
}

/// Where the title of a settings group to open and show is kept, for a
/// frame (see [`group`]).
fn open_group_id() -> egui::Id {
    egui::Id::unique("settings group to open")
}

/// A group of settings that folds away ([`theme::fold`]), at first open
/// when `open` is; opened and shown when asked for (see
/// [`open_group_id`]).
fn group(ui: &mut egui::Ui, title: &str, open: bool, body: impl FnOnce(&mut egui::Ui)) {
    let id = open_group_id();
    let wanted = ui.ctx().data(|d| d.get_temp::<String>(id)).as_deref() == Some(title);
    if wanted {
        ui.ctx().data_mut(|d| d.remove::<String>(id));
    }
    if open {
        // `theme::fold` starts folded: unless folded or opened before, a
        // group that starts open is stored open under the fold's own id.
        let fold = ui.make_persistent_id(("fold", title));
        if egui::collapsing_header::CollapsingState::load(ui.ctx(), fold).is_none() {
            egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), fold, true)
                .store(ui.ctx());
        }
    }
    theme::fold(ui, title, wanted, |ui| {
        if wanted {
            ui.scroll_to_cursor(Some(egui::Align::TOP));
        }
        body(ui);
    });
}

/// Settings that change from `from_mm` up, added from the layer slider
/// (a layer zone): a change by height there,
/// at first the same as the settings it takes over from, shown in the
/// resin settings to be edited. One already there is just shown.
pub(crate) fn change_from_height(app: &mut App, ctx: &egui::Context, from_mm: f64) {
    let from_mm = rs_core::layers::round_um(from_mm.max(0.0));
    let r = &mut app.resin;
    let there = r
        .height_ranges
        .iter()
        .any(|h| (h.from_mm - from_mm).abs() < 1e-6);
    if !there {
        let range = match r.range_at(from_mm) {
            Some(h) => rs_core::HeightRange {
                from_mm,
                ..h.clone()
            },
            None => rs_core::HeightRange {
                from_mm,
                layer_height_um: r.normal.layer_height_um,
                exposure_s: r.normal.exposure_s,
                changes: Default::default(),
            },
        };
        r.height_ranges.push(range);
        r.height_ranges
            .sort_by(|a, b| a.from_mm.total_cmp(&b.from_mm));
        after_resin(
            app,
            Outcome {
                values: true,
                ..Default::default()
            },
        );
    }
    app.message = Some((
        crate::i18n::trf(
            "Settings from {} mm up: change them under Changes by height",
            &[&fmt_num(from_mm)],
        ),
        false,
    ));
    open_resin_settings(app);
    ctx.data_mut(|d| d.insert_temp(open_group_id(), "Changes by height".to_string()));
}

fn unshown(ui: &mut egui::Ui, errs: &Errors) {
    let rest = errs.unshown();
    if !rest.is_empty() {
        ui.add_space(4.0);
        for m in rest {
            ui.label(Text::error(m));
        }
    }
}

// ----- Printer ----------------------------------------------------------------

fn printer_tab(app: &mut App, ui: &mut egui::Ui) {
    let dir = app.settings.dir.clone();
    // The profile, as the resin settings show theirs.
    form(ui, "printer_profile", 2, |ui| {
        label(ui, "Printer profile", "");
        ui.horizontal(|ui| {
            let o = picker(ui, &mut app.settings.printer, &mut app.printer);
            after_printer(app, o);
            crate::printer_list::open_button(app, ui);
        });
        ui.end_row();
    });
    let errs = Errors::of(app.printer.validate());
    let o = profile_actions(
        ui,
        &mut app.settings.printer,
        &mut app.printer,
        dir.as_deref(),
        errs.is_empty(),
        "",
        true,
    );
    after_printer(app, o);
    ui.add_space(space::SECTION_GAP);

    let p = &mut app.printer;
    let mut f = Form::new(&errs);
    theme::section(ui, "Printer", |ui| {
        form(ui, "printer_grid", 2, |ui| {
            let name = label(ui, "Name", "Written into the printer file");
            let bad = f.bad("name", "Name");
            f.changed |= outlined(ui, bad, |ui| {
                TextField::new(&mut p.name)
                    .width(WIDE_W)
                    .show(ui)
                    .labelled_by(name)
                    .changed()
            });
            ui.end_row();

            label(ui, "Resolution", "Screen pixels along X and Y");
            let (bx, by) = (
                f.bad("resolution_x", "Resolution X"),
                f.bad("resolution_y", "Resolution Y"),
            );
            ui.horizontal(|ui| {
                // Keep the pixel size when the resolution changes.
                let pitch = [p.pixel_size_x_mm(), p.pixel_size_y_mm()];
                let mut res = [p.resolution_x, p.resolution_y];
                let cx = outlined(ui, bx, |ui| {
                    drag_u32(ui, &mut res[0], limits::RESOLUTION_PX, " px")
                        .accessible_name(tr("Resolution X"))
                        .changed()
                });
                ui.label("x");
                let cy = outlined(ui, by, |ui| {
                    drag_u32(ui, &mut res[1], limits::RESOLUTION_PX, " px")
                        .accessible_name(tr("Resolution Y"))
                        .changed()
                });
                if cx || cy {
                    (p.resolution_x, p.resolution_y) = (res[0], res[1]);
                    if pitch[0].is_finite() {
                        p.size_x_mm = area_mm(res[0], pitch[0] * 1000.0);
                    }
                    if pitch[1].is_finite() {
                        p.size_y_mm = area_mm(res[1], pitch[1] * 1000.0);
                    }
                    f.changed = true;
                }
            });
            ui.end_row();

            label(ui, "Pixel size", "Size of one screen pixel along X and Y");
            let (bx, by) = (
                f.bad("size_x_mm", "Pixel size X"),
                f.bad("size_y_mm", "Pixel size Y"),
            );
            ui.horizontal(|ui| {
                let mut um = [p.pixel_size_x_mm() * 1000.0, p.pixel_size_y_mm() * 1000.0];
                if outlined(ui, bx, |ui| {
                    drag_f64(ui, &mut um[0], limits::PIXEL_UM, 0.01, " µm")
                        .accessible_name(tr("Pixel size X"))
                        .changed()
                }) {
                    p.size_x_mm = area_mm(p.resolution_x, um[0]);
                    f.changed = true;
                }
                ui.label("x");
                if outlined(ui, by, |ui| {
                    drag_f64(ui, &mut um[1], limits::PIXEL_UM, 0.01, " µm")
                        .accessible_name(tr("Pixel size Y"))
                        .changed()
                }) {
                    p.size_y_mm = area_mm(p.resolution_y, um[1]);
                    f.changed = true;
                }
            });
            ui.end_row();

            label(ui, "Printable area", "Resolution x pixel size");
            let area = format!("{} × {} mm", fmt_num(p.size_x_mm), fmt_num(p.size_y_mm));
            ui.label(theme::figures(ui, &area, color::text()));
            ui.end_row();

            num_row(
                ui,
                &mut f,
                "Build height",
                "Highest the platform can go",
                "size_z_mm",
                &mut p.size_z_mm,
                limits::PRINTER_SIZE_MM,
                0.5,
                " mm",
            );
            switch_row(
                ui,
                &mut f,
                "Mirror X",
                "The printer flips the image left to right",
                &mut p.mirror_x,
            );
            switch_row(
                ui,
                &mut f,
                "Mirror Y",
                "The printer flips the image front to back",
                &mut p.mirror_y,
            );
            switch_row(
                ui,
                &mut f,
                "Tilt release",
                "The vat tilts to peel each layer instead of the platform moving up and down",
                &mut p.tilt_release,
            );
            let name = label(ui, "Print file", "The kind of file the printer prints from");
            let chosen = crate::print_files::format_of(p);
            let r = Select::new("printer print file")
                .width(WIDE_W)
                .selected_text(tr(chosen.name))
                .height(320.0)
                .show(ui, |ui| {
                    for fmt in crate::print_files::FORMATS {
                        let text = format!("{} (.{})", tr(fmt.name), fmt.ending);
                        if crate::menus::option(ui, fmt.id == chosen.id, text).clicked()
                            && fmt.id != chosen.id
                        {
                            p.file_format = fmt.id.into();
                            f.changed = true;
                        }
                    }
                })
                .response;
            row_card(r).labelled_by(name);
            ui.end_row();
            let name = label(
                ui,
                "Send over the network",
                "How print files reach the printer over Wi-Fi or a cable",
            );
            let ways = [
                (rs_core::Network::ByFile, "By its print file"),
                (rs_core::Network::Elegoo, "Elegoo (SDCP)"),
                (rs_core::Network::Other, "Other network printers"),
            ];
            let shown = ways.iter().find(|w| w.0 == p.network).map_or("", |w| w.1);
            let r = Select::new("printer network sending")
                .width(WIDE_W)
                .selected_text(tr(shown))
                .show(ui, |ui| {
                    for (way, text) in ways {
                        if crate::menus::option(ui, way == p.network, tr(text)).clicked()
                            && way != p.network
                        {
                            p.network = way;
                            f.changed = true;
                        }
                    }
                })
                .response;
            row_card(r).labelled_by(name);
            ui.end_row();
        });
        f.show_notes(ui);
    });
    unshown(ui, &errs);
    let view = MaskView {
        screen: app.settings.prefs.usb.screen.is_some() && !crate::usb_print::printing(app),
        showing: app.usb_print.showing,
        sensor_on: crate::mask_measure::sensor_on(app),
        status: app.mask_measure.status.clone(),
    };
    let mut ask = MaskAsk::default();
    let mask_changed = mask_group(
        ui,
        &mut app.printer.lcd_mask,
        &mut app.mask_measure.cell,
        &view,
        &mut ask,
    );
    if ask.load {
        file_window::ask(
            &mut app.file_window,
            rfd::AsyncFileDialog::new()
                .set_title(tr("Mask image"))
                .add_filter("Image", &["png"]),
            Pick::File,
            |app, _, p| mask_from_image(app, &p[0]),
        );
    }
    if ask.save {
        file_window::ask(
            &mut app.file_window,
            rfd::AsyncFileDialog::new()
                .set_title(tr("Save the mask image"))
                .add_filter("Image", &["png"])
                .set_file_name("mask.png"),
            Pick::Save,
            |app, _, mut p| crate::mask_measure::save_picture(app, &p.remove(0)),
        );
    }
    if ask.sensor {
        crate::mask_measure::toggle_sensor(app);
    }
    if let Some(show) = ask.show {
        app.usb_print.showing = show;
    }
    let gcode_changed = gcode_group(ui, &mut app.printer);
    let tilt_changed = sl1_tilt_group(ui, &mut app.printer);
    if f.changed || mask_changed || gcode_changed || tilt_changed {
        app.scene.set_printer(app.printer.name.clone());
        app.changed();
    }
}

/// "Vat tilt" group, for printers reading Prusa SL1 files: the tilt speed
/// and the layer size from which a tilt is slow, both written into the file.
fn sl1_tilt_group(ui: &mut egui::Ui, p: &mut PrinterProfile) -> bool {
    if crate::print_files::format_of(p).id != "sl1" {
        return false;
    }
    let mut changed = false;
    group(ui, "Vat tilt", false, |ui| {
        let t = &mut p.sl1_tilt;
        form(ui, "vat_tilt", 2, |ui| {
            label(ui, "Tilt", "");
            ui.horizontal_wrapped(|ui| {
                for (speed, text) in [
                    (rs_core::TiltSpeed::Fast, "Fast tilt"),
                    (rs_core::TiltSpeed::Slow, "Slow tilt"),
                    (rs_core::TiltSpeed::HighViscosity, "High viscosity tilt"),
                ] {
                    if segmented::toggle(ui, t.speed == speed, text).clicked() && t.speed != speed {
                        t.speed = speed;
                        changed = true;
                    }
                }
            });
            ui.end_row();
            let name = label(
                ui,
                "Slow tilt above",
                "Layers lighting more of the screen than this count as large ones, \
                 tilted slowly, in the file",
            );
            changed |= number(
                ui,
                limits::Field::new(&mut t.area_fill_pct, limits::SLOW_TILT_AREA_PCT)
                    .speed(0.5)
                    .suffix(" %"),
            )
            .labelled_by(name)
            .changed();
            ui.end_row();
        });
    });
    changed
}

/// "G-code" group, for printers whose files carry G-code: the printer's
/// own templates, part by part.
fn gcode_group(ui: &mut egui::Ui, p: &mut PrinterProfile) -> bool {
    let format = crate::print_files::format_of(p);
    if !crate::print_files::uses_gcode(format) {
        return false;
    }
    let mut changed = false;
    group(ui, "G-code", !p.gcode.is_empty(), |ui| {
        ui.label(Text::muted(tr(
            "The printer's own G-code. A part left empty is written as built in. \
                 [[name]] or $name is replaced by the value of that name, and arithmetic in \
                 (…) or {{…}} is worked out, such as (2 * [[liftDistance]]). Code between \
                 *** lines is only worked out when it returns a calculation.",
        )));
        let t = &mut p.gcode;
        for (part, title) in [
            (&mut t.header, "Header"),
            (&mut t.start, "Start"),
            (&mut t.layer, "Each layer"),
            (&mut t.end, "End"),
            (&mut t.stop, "When a print over USB is stopped"),
        ] {
            ui.label(Text::strong(tr(title)));
            changed |= TextField::lines(part, 4)
                .lock_focus()
                .fill()
                .hint("Built in")
                .show(ui)
                .accessible_name(crate::i18n::trf("G-code {}", &[&tr(title)]))
                .changed();
        }
        theme::fold(ui, "Names to use", false, |ui| {
            let list = |names: &[&str]| {
                names
                    .iter()
                    .map(|n| format!("[[{n}]]"))
                    .collect::<Vec<_>>()
                    .join("  ")
            };
            ui.label(Text::strong(tr("Each layer:")));
            ui.label(Text::body(list(rs_formats::zips::LAYER_NAMES)).size(text::HELP_SIZE));
            ui.label(Text::strong(tr("The whole print (every part):")));
            ui.label(Text::body(list(rs_formats::zips::STATIC_NAMES)).size(text::HELP_SIZE));
        });
        ui.horizontal_wrapped(|ui| {
            if Button::new("Start from the built-in G-code")
                .icon(Icon::File)
                .show(ui)
                .on_hover_text(tr("Fill the empty parts with what is written now, to edit"))
                .clicked()
            {
                let b = rs_formats::zips::built_in_template();
                for (part, built) in [
                    (&mut p.gcode.header, b.header),
                    (&mut p.gcode.start, b.start),
                    (&mut p.gcode.layer, b.layer),
                    (&mut p.gcode.end, b.end),
                    (&mut p.gcode.stop, b.stop),
                ] {
                    if part.trim().is_empty() {
                        *part = built;
                    }
                }
                changed = true;
            }
            if Button::new("Use the built-in G-code")
                .icon(Icon::File)
                .enabled(!p.gcode.is_empty())
                .show(ui)
                .on_hover_text(tr("Clear every part"))
                .clicked()
            {
                p.gcode = rs_core::GcodeTemplate::default();
                changed = true;
            }
        });
    });
    changed
}

/// "Screen mask" group: UV-meter readings over a grid of the screen.
/// Take the screen mask's readings from a mask image (PNG).
fn mask_from_image(app: &mut App, path: &Path) {
    let read = std::fs::read(path)
        .map_err(|e| e.to_string())
        .and_then(|b| image::load_from_memory(&b).map_err(|e| e.to_string()))
        .and_then(|img| {
            let grey = img.to_luma8();
            app.printer
                .lcd_mask
                .from_mask_image(grey.width(), grey.height(), grey.as_raw())
        });
    app.settings.status = Some(match read {
        Ok(()) => {
            app.printer.lcd_mask.enabled = true;
            app.scene.set_printer(app.printer.name.clone());
            app.changed();
            (
                crate::i18n::trf(
                    "Took the mask from {}: check it, then Save the printer",
                    &[&path.display()],
                ),
                false,
            )
        }
        Err(e) => (
            crate::i18n::trf(
                "Could not read the mask image {}: {}",
                &[&path.display(), &e],
            ),
            true,
        ),
    });
}

/// What the screen mask group shows of the measuring tools.
struct MaskView {
    /// A USB printer's screen is chosen and free.
    screen: bool,
    showing: Option<crate::usb_print::Showing>,
    sensor_on: bool,
    status: Option<(String, bool)>,
}

/// What the screen mask group asked for.
#[derive(Default)]
struct MaskAsk {
    load: bool,
    save: bool,
    /// Start or stop the Mango UV sensor.
    sensor: bool,
    /// A new picture for the printer's screen.
    show: Option<Option<crate::usb_print::Showing>>,
}

fn mask_group(
    ui: &mut egui::Ui,
    m: &mut rs_core::mask::LcdMask,
    cell: &mut usize,
    view: &MaskView,
    ask: &mut MaskAsk,
) -> bool {
    use crate::usb_print::Showing;
    let mut changed = false;
    group(ui, "Screen mask", m.enabled, |ui| {
        ui.label(Text::help(tr(
            "Evens out the light of the screen: measure each area with a UV meter \
                 (first row = top of the layer image) and enter the readings. Brighter \
                 areas are dimmed to match the dimmest. Save the printer to keep them.",
        )));
        form(ui, "mask_form", 2, |ui| {
            label(ui, "Use the mask", "");
            changed |= switch(ui, &mut m.enabled, "Use the mask");
            ui.end_row();
            label(ui, "Grid", "");
            ui.horizontal(|ui| {
                let (mut c, mut r) = (m.cols, m.rows);
                let a = drag_u32(ui, &mut c, limits::MASK_GRID, " columns")
                    .accessible_name(tr("Mask columns"))
                    .changed();
                let b = drag_u32(ui, &mut r, limits::MASK_GRID, " rows")
                    .accessible_name(tr("Mask rows"))
                    .changed();
                if a || b {
                    m.resize(c, r);
                    changed = true;
                }
            });
            ui.end_row();
        });
        ui.horizontal_wrapped(|ui| {
            if Button::new("Load from a mask image…")
                .icon(Icon::Import)
                .show(ui)
                .on_hover_text(tr(
                    "Fill the readings from a PNG mask (white = full light, darker = dimmed), \
                     averaged over each area of the grid",
                ))
                .clicked()
            {
                ask.load = true;
            }
            if Button::new("Save the mask image…")
                .icon(Icon::SaveFile)
                .enabled(m.validate().is_ok())
                .show(ui)
                .on_hover_text(tr(
                    "Save the mask as a PNG the size of the printer's screen (white = full light)",
                ))
                .clicked()
            {
                ask.save = true;
            }
        });
        let n = m.readings.len();
        *cell = (*cell).min(n.saturating_sub(1));
        ui.horizontal_wrapped(|ui| {
            let (row, col) = (*cell as u32 / m.cols + 1, *cell as u32 % m.cols + 1);
            ui.label(crate::i18n::trf(
                "Area being measured: row {} column {}",
                &[&row, &col],
            ));
            if Button::new("Previous area")
                .enabled(*cell > 0)
                .show(ui)
                .clicked()
            {
                *cell -= 1;
            }
            if Button::new("Next area")
                .enabled(*cell + 1 < n)
                .show(ui)
                .clicked()
            {
                *cell += 1;
            }
            if Button::new("Fill every area with this reading")
                .show(ui)
                .on_hover_text(tr("Every area gets the reading of the area being measured"))
                .clicked()
                && let Some(&v) = m.readings.get(*cell)
            {
                m.readings.iter_mut().for_each(|r| *r = v);
                changed = true;
            }
        });
        ui.horizontal_wrapped(|ui| {
            let toggle = |ui: &mut egui::Ui, what: Showing, show: &str, hide: &str, hover: &str| {
                let on = view.showing == Some(what);
                let r = Button::new(if on { hide } else { show })
                    .enabled(view.screen)
                    .show(ui)
                    .on_hover_text(tr(hover))
                    .on_disabled_hover_text(tr(
                        "Choose the USB printer's screen under Print over USB first",
                    ));
                r.clicked().then_some((!on).then_some(what))
            };
            if let Some(s) = toggle(
                ui,
                Showing::Spots,
                "Show measuring spots on the printer's screen",
                "Hide the measuring spots",
                "A spot in the middle of each area, the area being measured larger: turn \
                 the printer's light on and put the meter on it",
            ) {
                ask.show = Some(s);
            }
            if let Some(s) = toggle(
                ui,
                Showing::Mask,
                "Show the mask on the printer's screen",
                "Hide the mask",
                "Shows how much light each part of the screen keeps, to check the readings",
            ) {
                ask.show = Some(s);
            }
            let sensor = if view.sensor_on {
                "Stop reading the sensor"
            } else {
                "Read with a Mango UV sensor"
            };
            if Button::new(sensor)
                .show(ui)
                .on_hover_text(tr(
                    "Each press of the sensor's button fills the area being measured, then \
                     moves to the next area",
                ))
                .clicked()
            {
                ask.sensor = true;
            }
        });
        if let Some((text, failed)) = &view.status {
            let colour = if *failed {
                color::error()
            } else {
                color::muted()
            };
            ui.label(Text::tinted(text, colour));
        }
        egui::ScrollArea::both()
            .max_height(260.0)
            .id_salt("mask readings")
            .show(ui, |ui| {
                egui::Grid::new("mask grid")
                    .spacing([4.0, 4.0])
                    .show(ui, |ui| {
                        for row in 0..m.rows {
                            for col in 0..m.cols {
                                let at = (row * m.cols + col) as usize;
                                let r = ui
                                    .add(
                                        limits::Field::new(
                                            &mut m.readings[at],
                                            limits::MASK_READING,
                                        )
                                        .speed(0.5)
                                        .decimals(2),
                                    )
                                    .accessible_name(crate::i18n::trf(
                                        "Reading, row {} column {}",
                                        &[&(row + 1), &(col + 1)],
                                    ));
                                let reading = Topic::Words(crate::explain::Words::MaskReading);
                                let r = explain::on_hover(r, reading);
                                changed |= r.changed();
                                // Choosing a reading measures its area.
                                if r.gained_focus() || r.clicked() || r.drag_started() {
                                    *cell = at;
                                }
                                if at == *cell {
                                    ui.painter().rect_stroke(
                                        r.rect.expand(2.0),
                                        2.0,
                                        egui::Stroke::new(1.5, color::focus()),
                                        egui::StrokeKind::Outside,
                                    );
                                }
                            }
                            ui.end_row();
                        }
                    });
            });
        match m.validate() {
            Ok(()) => {
                let f = m.cell_factors();
                let least = f.iter().copied().fold(1.0, f64::min);
                ui.label(Text::muted(crate::i18n::trf(
                    "The brightest area gets {} % of its light",
                    &[&format!("{:.0}", least * 100.0)],
                )));
            }
            Err(e) => {
                ui.label(Text::error(e));
            }
        }
    });
    changed
}

/// Printable length for `n` pixels of `um` micrometres, rounded like
/// [`PrinterProfile::custom`].
fn area_mm(n: u32, um: f64) -> f64 {
    (f64::from(n) * um / 1000.0 * 1e6).round() / 1e6
}

// ----- Resin ------------------------------------------------------------------

/// One row with a bottom-layer and a normal-layer value.
#[allow(clippy::too_many_arguments)]
fn stage_row(
    ui: &mut egui::Ui,
    f: &mut Form,
    cols: [egui::Id; 2],
    r: &mut ResinProfile,
    text: &'static str,
    hint: &'static str,
    key: &str,
    get: fn(&mut StageSettings) -> &mut f64,
    lim: impl Fn(&StageSettings) -> Limit,
    speed: f64,
    suffix: &'static str,
    off: Option<&str>,
) -> bool {
    let name = field_label_off(ui, text, hint, &format!("normal.{key}"), off);
    let mut changed = false;
    for ((stage, nice), col) in [("bottom", "Bottom"), ("normal", "Normal")]
        .into_iter()
        .zip(cols)
    {
        let bad = f.bad(
            &format!("{stage}.{key}"),
            &format!("{nice} {}", text.to_lowercase()),
        );
        let s = if stage == "bottom" {
            &mut r.bottom
        } else {
            &mut r.normal
        };
        let lim = lim(s);
        let v = get(s);
        changed |= outlined(ui, bad, |ui| {
            ui.add_enabled_ui(off.is_none(), |ui| {
                explained_off(
                    drag_f64(ui, v, lim, speed, suffix),
                    &format!("normal.{key}"),
                    off,
                )
                .labelled_by(col)
                .labelled_by(name)
                .changed()
            })
            .inner
        });
    }
    ui.end_row();
    f.changed |= changed;
    changed
}

/// The column headings over [`stage_row`]s; their ids name the rows'
/// fields with the row's label ("Bottom layers Exposure").
fn stage_header(ui: &mut egui::Ui) -> [egui::Id; 2] {
    blank(ui);
    let bottom = ui.label(Text::strong(tr("Bottom layers"))).id;
    let normal = ui.label(Text::strong(tr("Normal layers"))).id;
    ui.end_row();
    [bottom, normal]
}

/// Resin > Take settings from a print file…, once the file is chosen.
/// Take `printer` and `resin` into use as unsaved changes to the chosen
/// profiles (as from the print journal).
pub(crate) fn use_profiles(app: &mut App, printer: PrinterProfile, resin: ResinProfile) {
    app.printer = printer;
    after_printer(
        app,
        Outcome {
            values: true,
            ..Default::default()
        },
    );
    app.resin = resin;
    after_resin(
        app,
        Outcome {
            values: true,
            ..Default::default()
        },
    );
}

/// Print files resin settings can be taken from.
/// How a setting a height range changes is shown: its label and hint
/// (those of its row above), bounds, drag step and unit.
fn range_setting_ui(k: RangeSetting) -> (&'static str, &'static str, Limit, f64, &'static str) {
    use RangeSetting as S;
    let (wait, mm, speed) = (limits::WAIT_S, limits::MOVE_MM, limits::SPEED_MM_MIN);
    match k {
        S::LightOffDelay => (
            "Light-off delay",
            "Pause with the light off after each layer",
            wait,
            0.1,
            " s",
        ),
        S::RestBeforeLift => (
            "Rest before lift",
            "Wait after the exposure, before lifting",
            wait,
            0.1,
            " s",
        ),
        S::RestAfterLift => (
            "Rest after lift",
            "Wait at the top of the lift",
            wait,
            0.1,
            " s",
        ),
        S::RestAfterRetract => (
            "Rest after retract",
            "Wait after retracting, before the next exposure",
            wait,
            0.1,
            " s",
        ),
        S::Lift => (
            "Lift distance",
            "First-stage lift after each layer",
            mm,
            0.1,
            " mm",
        ),
        S::LiftSpeed => ("Lift speed", "", speed, 1.0, " mm/min"),
        S::Lift2 => ("Lift 2 distance", "Second-stage lift", mm, 0.1, " mm"),
        S::Lift2Speed => ("Lift 2 speed", "", speed, 1.0, " mm/min"),
        S::RetractSpeed => ("Retract speed", "", speed, 1.0, " mm/min"),
        S::Retract2 => (
            "Retract 2 distance",
            "Second-stage retract, the last part of the way down",
            mm,
            0.1,
            " mm",
        ),
        S::Retract2Speed => ("Retract 2 speed", "", speed, 1.0, " mm/min"),
        S::LightIntensity => (
            "Light intensity",
            "UV power (PWM) in percent of full power",
            limits::LIGHT_PCT,
            1.0,
            " %",
        ),
    }
}

const RESIN_FILE_ENDINGS: &[&str] = &[
    "goo", "prz", "ctb", "cbddlp", "photon", "photons", "fdg", "phz", "pwmx", "pwma", "pwmb",
    "pwms", "pwmo", "pmsq", "pm3", "pm3m", "pm3r", "pm3n", "pm4n", "pm5", "pm5s", "m5sp", "px6s",
    "pmx2", "dl2p", "dlp", "pwx", "pw0", "pws", "sl1", "sl1s", "uvj", "jxs", "cxdlp", "cxdlpv4",
    "mdlp", "gr1", "osla", "lgs", "lgs30", "lgs120", "n4", "n7", "vdt", "nanodlp", "cws", "wh",
    "osf", "svgx", "fhd", "wow",
];

fn resin_from_print_file(app: &mut App, path: &Path) {
    let o = Outcome {
        message: Some(match resin_from_file(path, &app.resin) {
            Ok(r) => {
                let name = path.file_name().map_or_else(
                    || path.display().to_string(),
                    |n| n.to_string_lossy().into(),
                );
                app.settings.resin_from = Some((TakenFrom::File(name), r.clone()));
                app.resin = r;
                (
                    "Took the resin settings from the file: check them, then Save or Save as"
                        .into(),
                    false,
                )
            }
            Err(e) => (e, true),
        }),
        values: true,
        ..Default::default()
    };
    after_resin(app, o);
}

/// Where the resin values in use come from, and the values "Back to …"
/// restores.
struct ResinSource {
    /// "Built-in profile", "Taken from part.goo", …
    says: String,
    /// The reset button's words.
    back: String,
    values: ResinProfile,
}

fn resin_source(app: &App) -> ResinSource {
    if let Some((from, values)) = &app.settings.resin_from {
        let TakenFrom::File(name) = from;
        let (says, back) = (
            crate::i18n::trf("Taken from {}", &[name]),
            crate::i18n::trf("Back to the values from {}", &[name]),
        );
        return ResinSource {
            says,
            back,
            values: values.clone(),
        };
    }
    let slot = &app.settings.resin;
    let (says, back) = match (&slot.sel, slot.saved.official) {
        // Marked in the profile as the resin maker's own.
        (_, true) => ("The resin maker's profile", "Back to the maker's values"),
        (ProfileRef::Builtin(_), false) => ("Built-in profile", "Back to the built-in values"),
        (ProfileRef::User(_), false) => ("Your saved profile", "Back to your saved values"),
    };
    ResinSource {
        says: tr(says).to_string(),
        back: tr(back).to_string(),
        values: slot.saved.clone(),
    }
}

/// How many single values differ between two resin profiles.
fn changed_values(a: &ResinProfile, b: &ResinProfile) -> usize {
    fn count(a: &serde_json::Value, b: &serde_json::Value) -> usize {
        use serde_json::Value as V;
        match (a, b) {
            (V::Object(x), V::Object(y)) => {
                let keys: std::collections::BTreeSet<&String> = x.keys().chain(y.keys()).collect();
                keys.into_iter()
                    .map(|k| count(x.get(k).unwrap_or(&V::Null), y.get(k).unwrap_or(&V::Null)))
                    .sum()
            }
            (V::Array(x), V::Array(y)) if x.len() == y.len() => {
                x.iter().zip(y).map(|(x, y)| count(x, y)).sum()
            }
            _ => usize::from(a != b),
        }
    }
    if a == b {
        return 0;
    }
    match (serde_json::to_value(a), serde_json::to_value(b)) {
        (Ok(a), Ok(b)) => count(&a, &b),
        _ => 1,
    }
}

/// The third cell of a main resin row: what the value was before it was
/// changed, or nothing.
fn was_note(ui: &mut egui::Ui, changed: bool, was: &str) {
    if changed {
        let text = crate::i18n::trf("changed, was {}", &[&was]);
        ui.label(Text::warn(text));
    } else {
        blank(ui);
    }
}

/// One of the main resin settings: label, field and [`was_note`].
#[allow(clippy::too_many_arguments)]
fn main_row(
    ui: &mut egui::Ui,
    f: &mut Form,
    text: &'static str,
    hint: &'static str,
    field: &str,
    v: &mut f64,
    was: f64,
    lim: Limit,
    speed: f64,
    suffix: &'static str,
) {
    let name = field_label(ui, text, hint, field);
    let bad = f.bad(field, text);
    f.changed |= outlined(ui, bad, |ui| {
        explained(drag_f64(ui, v, lim, speed, suffix), field)
            .labelled_by(name)
            .changed()
    });
    was_note(ui, *v != was, &format!("{}{suffix}", fmt_num(was)));
    ui.end_row();
}

fn resin_tab(app: &mut App, ui: &mut egui::Ui) {
    let dir = app.settings.dir.clone();
    let saved_before = app.settings.resin.saved.clone();
    let errs = Errors::of(app.resin.validate());
    let source = resin_source(app);
    let mut f = Form::new(&errs);

    // The profile, where its values come from, and the way back to them.
    form(ui, "resin_profile", 2, |ui| {
        {
            label(
                ui,
                "Resin profile",
                "The resin and the settings it prints with",
            );
            let o = picker(ui, &mut app.settings.resin, &mut app.resin);
            after_resin(app, o);
            ui.end_row();
            blank(ui);
            let changed = changed_values(&source.values, &app.resin);
            ui.label(Text::muted(match changed {
                0 => source.says.clone(),
                1 => crate::i18n::trf("{}, with 1 change", &[&source.says]),
                n => crate::i18n::trf("{}, with {} changes", &[&source.says, &n]),
            }));
            ui.end_row();
        }
        blank(ui);
        ui.horizontal(|ui| {
            if Button::words(source.back.as_str())
                .enabled(source.values != app.resin)
                .show(ui)
                .on_hover_text(tr("Undo every change to these values"))
                .clicked()
            {
                app.resin = source.values.clone();
                after_resin(
                    app,
                    Outcome {
                        values: true,
                        ..Default::default()
                    },
                );
            }
            if Button::new("Take settings from a print file…")
                .icon(Icon::File)
                .show(ui)
                .on_hover_text(tr(
                    "Use the settings a print file was made with, such as one from the printer \
                     maker's own slicer. Reads GOO, CTB, Photon Workshop, SL1, UVJ, JXS, \
                     Creality Halot, Makerbase, OSLA, Longer and Anet print files; Save or Save \
                     as keeps them",
                ))
                .clicked()
            {
                file_window::ask(
                    &mut app.file_window,
                    rfd::AsyncFileDialog::new()
                        .set_title(tr("Print file to take resin settings from"))
                        .add_filter("Print file", RESIN_FILE_ENDINGS),
                    Pick::File,
                    |app, _, p| resin_from_print_file(app, &p[0]),
                );
            }
        });
        ui.end_row();
    });
    ui.add_space(space::SECTION_GAP);

    // What people change first, in plain words, and keeping them.
    let base = &source.values;
    theme::section(ui, "Main settings", |ui| {
        let r = &mut app.resin;
        form(ui, "resin_main", 3, |ui| {
            let was = r.normal.layer_height_um;
            main_row(
                ui,
                &mut f,
                "Layer height",
                "",
                "normal.layer_height_um",
                &mut r.normal.layer_height_um,
                base.normal.layer_height_um,
                limits::LAYER_HEIGHT_UM,
                1.0,
                " µm",
            );
            // Bottom layers keep the same height unless set apart under
            // Advanced.
            if r.normal.layer_height_um != was && r.bottom.layer_height_um == was {
                r.bottom.layer_height_um = r.normal.layer_height_um;
            }
            main_row(
                ui,
                &mut f,
                "Exposure time",
                "",
                "normal.exposure_s",
                &mut r.normal.exposure_s,
                base.normal.exposure_s,
                limits::EXPOSURE_S,
                0.05,
                " s",
            );
            main_row(
                ui,
                &mut f,
                "Bottom exposure time",
                "",
                "bottom.exposure_s",
                &mut r.bottom.exposure_s,
                base.bottom.exposure_s,
                limits::EXPOSURE_S,
                0.05,
                " s",
            );
            let name = explained_label(ui, "Bottom layers", Topic::BottomLayers);
            let bad = f.bad("bottom_layer_count", "Bottom layers");
            f.changed |= outlined(ui, bad, |ui| {
                drag_u32(ui, &mut r.bottom_layer_count, limits::LAYER_COUNT, "")
                    .labelled_by(name)
                    .changed()
            });
            was_note(
                ui,
                r.bottom_layer_count != base.bottom_layer_count,
                &base.bottom_layer_count.to_string(),
            );
            ui.end_row();
        });
        f.show_notes(ui);
        let printer = app.printer.name.clone();
        let o = profile_actions(
            ui,
            &mut app.settings.resin,
            &mut app.resin,
            dir.as_deref(),
            errs.is_empty(),
            &printer,
            false,
        );
        after_resin(app, o);
        let o = proven_controls(app, ui);
        after_resin(app, o);
    });
    // Saved: the profile's values are now the ones to go back to.
    if app.settings.resin.saved != saved_before {
        app.settings.resin_from = None;
    }

    let tilt = app.printer.tilt_release;
    // Heights past the build height have no layers to change.
    let build_h = app.printer.size_z_mm;
    let saved = &app.settings.resin.user;
    let r = &mut app.resin;
    // A group asked for (Changes by height from the layer slider) opens
    // Advanced too.
    let wanted = ui
        .ctx()
        .data(|d| d.get_temp::<String>(open_group_id()))
        .is_some();
    theme::fold(ui, "Advanced", wanted, |ui| {
        group(ui, "Name", false, |ui| {
            form(ui, "resin_name", 2, |ui| {
                for (text, hint, v) in [
                    ("Brand", "Who makes the resin, e.g. Elegoo", &mut r.brand),
                    (
                        "Resin name",
                        "The resin's product name, e.g. ABS-Like V3",
                        &mut r.name,
                    ),
                    ("Colour", "", &mut r.color),
                    (
                        "Note",
                        "Anything worth remembering; not part of the name",
                        &mut r.comment,
                    ),
                ] {
                    let name = label(ui, text, hint);
                    f.changed |= TextField::new(v)
                        .width(WIDE_W)
                        .show(ui)
                        .labelled_by(name)
                        .changed();
                    ui.end_row();
                }
                label(
                    ui,
                    "For printer",
                    "Save as makes the profile for the printer in use",
                );
                ui.label(if r.printer.trim().is_empty() {
                    tr("Not recorded").to_string()
                } else {
                    r.printer.clone()
                });
                ui.end_row();
            });
            ui.label(Text::help(crate::i18n::trf("Name: {}", &[&r.identity()])));
        });

        group(ui, "Layers and exposure", true, |ui| {
            form(ui, "resin_exposure", 3, |ui| {
                let cols = stage_header(ui);
                stage_row(
                    ui,
                    &mut f,
                    cols,
                    r,
                    "Layer height",
                    "",
                    "layer_height_um",
                    |s| &mut s.layer_height_um,
                    |_| limits::LAYER_HEIGHT_UM,
                    1.0,
                    " µm",
                    None,
                );
                stage_row(
                    ui,
                    &mut f,
                    cols,
                    r,
                    "Exposure",
                    "",
                    "exposure_s",
                    |s| &mut s.exposure_s,
                    |_| limits::EXPOSURE_S,
                    0.05,
                    " s",
                    None,
                );
                stage_row(
                    ui,
                    &mut f,
                    cols,
                    r,
                    "Light intensity",
                    "UV power (PWM) in percent of full power",
                    "pwm_percent",
                    |s| &mut s.pwm_percent,
                    |_| limits::LIGHT_PCT,
                    1.0,
                    " %",
                    None,
                );
            });
            form(ui, "resin_layer_counts", 2, |ui| {
                let name = explained_label(ui, "Transition layers", Topic::TransitionLayers);
                let bad = f.bad("transition_layer_count", "Transition layers");
                f.changed |= outlined(ui, bad, |ui| {
                    drag_u32(ui, &mut r.transition_layer_count, limits::LAYER_COUNT, "")
                        .labelled_by(name)
                        .changed()
                });
                ui.end_row();
            });
            f.show_notes(ui);
        });

        group(ui, "Lift and retract", false, |ui| {
            let mut moves = true;
            form(ui, "resin_motion_switches", 2, |ui| {
                if tilt {
                    switch_row(
                        ui,
                        &mut f,
                        "Z lift and retract",
                        "This printer peels by tilting the vat. On: also move the platform",
                        &mut r.lift_retract_enabled,
                    );
                    switch_row(
                        ui,
                        &mut f,
                        "Two-stage motion",
                        "Lift and retract in two stages with their own distance and speed",
                        &mut r.two_stage_motion,
                    );
                    moves = r.lift_retract_enabled;
                }
            });
            if !moves {
                ui.label(Text::muted(tr(
                    "Tilt release only: the platform does not move between layers.",
                )));
            }
            let two_stage = !tilt || r.two_stage_motion;
            let moves_off = (!moves).then_some(Z_LIFT_OFF);
            let mut lifts_changed = false;
            form(ui, "resin_motion", 3, |ui| {
                let cols = stage_header(ui);
                lifts_changed |= stage_row(
                    ui,
                    &mut f,
                    cols,
                    r,
                    "Lift distance",
                    "",
                    "lift_mm",
                    |s| &mut s.lift_mm,
                    |_| limits::MOVE_MM,
                    0.1,
                    " mm",
                    moves_off,
                );
                stage_row(
                    ui,
                    &mut f,
                    cols,
                    r,
                    "Lift speed",
                    "",
                    "lift_speed_mm_min",
                    |s| &mut s.lift_speed_mm_min,
                    |_| limits::SPEED_MM_MIN,
                    1.0,
                    " mm/min",
                    moves_off,
                );
                if two_stage {
                    lifts_changed |= stage_row(
                        ui,
                        &mut f,
                        cols,
                        r,
                        "Lift 2 distance",
                        "Second-stage lift",
                        "lift2_mm",
                        |s| &mut s.lift2_mm,
                        |_| limits::MOVE_MM,
                        0.1,
                        " mm",
                        moves_off,
                    );
                    stage_row(
                        ui,
                        &mut f,
                        cols,
                        r,
                        "Lift 2 speed",
                        "",
                        "lift2_speed_mm_min",
                        |s| &mut s.lift2_speed_mm_min,
                        |_| limits::SPEED_MM_MIN,
                        1.0,
                        " mm/min",
                        moves_off,
                    );
                }
                label(
                    ui,
                    "Retract distance",
                    if two_stage {
                        "Set automatically: lift + lift 2 - retract 2, so the platform comes back \
                     to where it was"
                    } else {
                        "The same as the lift distance"
                    },
                );
                for s in [&r.bottom, &r.normal] {
                    let d = if two_stage { s.retract_mm } else { s.lift_mm };
                    let text = format!("{} mm", fmt_num(d));
                    row_card(ui.label(theme::figures(ui, &text, color::text())));
                }
                ui.end_row();
                // Balance problems are reported on retract_mm.
                f.bad("bottom.retract_mm", "Bottom retract distance");
                f.bad("normal.retract_mm", "Normal retract distance");
                stage_row(
                    ui,
                    &mut f,
                    cols,
                    r,
                    "Retract speed",
                    "",
                    "retract_speed_mm_min",
                    |s| &mut s.retract_speed_mm_min,
                    |_| limits::SPEED_MM_MIN,
                    1.0,
                    " mm/min",
                    moves_off,
                );
                if two_stage {
                    lifts_changed |= stage_row(
                        ui,
                        &mut f,
                        cols,
                        r,
                        "Retract 2 distance",
                        "Second-stage retract, the last part of the way down",
                        "retract2_mm",
                        |s| &mut s.retract2_mm,
                        |s| limits::retract2_mm(s.lift_mm, s.lift2_mm),
                        0.1,
                        " mm",
                        moves_off,
                    );
                    stage_row(
                        ui,
                        &mut f,
                        cols,
                        r,
                        "Retract 2 speed",
                        "",
                        "retract2_speed_mm_min",
                        |s| &mut s.retract2_speed_mm_min,
                        |_| limits::SPEED_MM_MIN,
                        1.0,
                        " mm/min",
                        moves_off,
                    );
                }
            });
            if lifts_changed {
                for s in [&mut r.bottom, &mut r.normal] {
                    // A shorter lift takes the second retract down with it.
                    s.retract2_mm = limits::retract2_mm(s.lift_mm, s.lift2_mm).clamp(s.retract2_mm);
                    s.balance_retract();
                }
            }
            // One-stage moves only.
            if moves && !two_stage {
                form(ui, "resin_slow_section", 2, |ui| {
                    let mut on = r.slow_section.is_some();
                    let heading = switch_row(
                        ui,
                        &mut f,
                        "Slow section",
                        "Different lift and retract for the first layers, up to a height",
                        &mut on,
                    );
                    if on != r.slow_section.is_some() {
                        r.slow_section = on.then(rs_core::SlowSection::default);
                    }
                    if let Some(slow) = &mut r.slow_section {
                        let rows = [
                            (
                                "Up to",
                                "Layers that start below this height",
                                &mut slow.height_mm,
                                limits::SLOW_HEIGHT_MM.at_most(build_h),
                                0.1,
                                " mm",
                            ),
                            (
                                "Lift distance",
                                "Also the retract distance",
                                &mut slow.lift_mm,
                                limits::MOVE_MM,
                                0.1,
                                " mm",
                            ),
                            (
                                "Lift speed",
                                "",
                                &mut slow.lift_speed_mm_min,
                                limits::SPEED_MM_MIN,
                                1.0,
                                " mm/min",
                            ),
                            (
                                "Retract speed",
                                "",
                                &mut slow.retract_speed_mm_min,
                                limits::SPEED_MM_MIN,
                                1.0,
                                " mm/min",
                            ),
                            (
                                "Light-off delay",
                                "",
                                &mut slow.light_off_delay_s,
                                limits::WAIT_S,
                                0.1,
                                " s",
                            ),
                        ];
                        for (text, hint, v, range, speed, suffix) in rows {
                            let name = label(ui, text, hint);
                            f.changed |= drag_f64(ui, v, range, speed, suffix)
                                .labelled_by(heading)
                                .labelled_by(name)
                                .changed();
                            ui.end_row();
                        }
                    }
                });
            }
            f.show_notes(ui);
        });

        group(ui, "Changes by height", false, |ui| {
            ui.label(Text::help(tr(
                "From a height upward, use another layer height, exposure or other \
                 normal-layer setting (until the next change). Bottom and transition layers \
                 keep their own.",
            )));
            // What the plate's motion leaves to change.
            let moves = !tilt || r.lift_retract_enabled;
            let two_stage = !tilt || r.two_stage_motion;
            let offered = |k: RangeSetting| {
                use RangeSetting as S;
                match k {
                    S::Lift | S::LiftSpeed | S::RetractSpeed => moves,
                    S::Lift2 | S::Lift2Speed | S::Retract2 | S::Retract2Speed => moves && two_stage,
                    _ => true,
                }
            };
            let normal = r.normal.clone();
            let mut remove = None;
            for (i, h) in r.height_ranges.iter_mut().enumerate() {
                if i > 0 {
                    ui.separator();
                }
                form(ui, &format!("resin_height_range_{i}"), 3, |ui| {
                    for (field, text, v, range, speed, suffix) in [
                        (
                            "from_mm",
                            "From",
                            &mut h.from_mm,
                            limits::FROM_HEIGHT_MM.at_most(build_h),
                            0.1,
                            " mm",
                        ),
                        (
                            "layer_height_um",
                            "Layer height",
                            &mut h.layer_height_um,
                            limits::LAYER_HEIGHT_UM,
                            1.0,
                            " µm",
                        ),
                        (
                            "exposure_s",
                            "Exposure",
                            &mut h.exposure_s,
                            limits::RANGE_EXPOSURE_S,
                            0.05,
                            " s",
                        ),
                    ] {
                        let normal = format!("normal.{field}");
                        let name = field_label(ui, text, "", &normal);
                        let key = format!("height_ranges[{i}].{field}");
                        let bad = f.bad(&key, "Changes by height");
                        f.changed |= outlined(ui, bad, |ui| {
                            explained(drag_f64(ui, v, range, speed, suffix), &normal)
                                .labelled_by(name)
                                .changed()
                        });
                        if field == "from_mm" && Button::new("Remove").show(ui).clicked() {
                            remove = Some(i);
                        }
                        ui.end_row();
                    }
                    // The range's other changes, one row each.
                    let mut stop = None;
                    for (&k, v) in &mut h.changes {
                        let (text, hint, range, speed, suffix) = range_setting_ui(k);
                        let normal = format!("normal.{}", k.key());
                        let name = field_label(ui, text, hint, &normal);
                        let key = format!("height_ranges[{i}].{}", k.key());
                        let bad = f.bad(&key, "Changes by height");
                        f.changed |= outlined(ui, bad, |ui| {
                            explained(drag_f64(ui, v, range, speed, suffix), &normal)
                                .labelled_by(name)
                                .changed()
                        });
                        let x = Button::words("×")
                            .show(ui)
                            .on_hover_text(tr("Stop changing this setting here"));
                        if theme::in_row(x, "Stop changing", text).clicked() {
                            stop = Some(k);
                        }
                        ui.end_row();
                    }
                    if let Some(k) = stop {
                        h.changes.remove(&k);
                        f.changed = true;
                    }
                    let left: Vec<RangeSetting> = RangeSetting::ALL
                        .into_iter()
                        .filter(|&k| offered(k) && !h.changes.contains_key(&k))
                        .collect();
                    blank(ui);
                    ui.horizontal(|ui| {
                        if !left.is_empty() {
                            crate::menus::button(ui, tr("Also change…"), |ui| {
                                for k in left {
                                    let (text, hint, ..) = range_setting_ui(k);
                                    let b = crate::menus::Item::new(tr(text)).show(ui);
                                    if !hint.is_empty() {
                                        b.clone().on_hover_text(tr(hint));
                                    }
                                    if b.clicked() {
                                        h.changes.insert(k, k.value(&normal));
                                        f.changed = true;
                                        ui.close();
                                    }
                                }
                            })
                            .on_hover_text(tr(
                                "Change another normal-layer setting from this height up",
                            ));
                        }
                        // Another resin's settings from here up.
                        crate::menus::button(ui, tr("Use a resin's settings…"), |ui| {
                            let mut take = |p: &ResinProfile| {
                                *h = rs_core::HeightRange::taking(
                                    h.from_mm, &normal, &p.normal, offered,
                                );
                                f.changed = true;
                            };
                            egui::ScrollArea::vertical()
                                .max_height(320.0)
                                .show(ui, |ui| {
                                    for p in <ResinProfile as Profile>::builtins() {
                                        if crate::menus::Item::new(p.label()).show(ui).clicked() {
                                            take(&p);
                                            ui.close();
                                        }
                                    }
                                    let mine: Vec<&ResinProfile> =
                                        saved.iter().filter_map(|(_, p)| p.as_ref().ok()).collect();
                                    if !mine.is_empty() {
                                        crate::menus::separator(ui);
                                        crate::menus::note(ui, "Your profiles");
                                    }
                                    for p in mine {
                                        if crate::menus::Item::new(p.label()).show(ui).clicked() {
                                            take(p);
                                            ui.close();
                                        }
                                    }
                                });
                        })
                        .on_hover_text(tr(
                            "From this height up, print with another resin's layer \
                             height, exposure, waits, moves and light",
                        ));
                    });
                    ui.end_row();
                });
            }
            if let Some(i) = remove {
                r.height_ranges.remove(i);
                f.changed = true;
            }
            if Button::new("Add a change by height")
                .icon(Icon::Add)
                .show(ui)
                .clicked()
            {
                let from = r
                    .height_ranges
                    .iter()
                    .map(|h| h.from_mm)
                    .fold(0.0, f64::max)
                    + 10.0;
                r.height_ranges.push(rs_core::HeightRange {
                    from_mm: from,
                    layer_height_um: r.normal.layer_height_um,
                    exposure_s: r.normal.exposure_s,
                    changes: Default::default(),
                });
                f.changed = true;
            }
            f.show_notes(ui);
        });

        group(ui, "Waits", false, |ui| {
            // The light-off delay, or the three
            // rest times, as the wait mode says; no rest at the top of a
            // lift on a printer that peels by tilting the vat.
            let light_off = r.wait_mode_is_light_off_delay;
            form(ui, "resin_waits", 3, |ui| {
                let cols = stage_header(ui);
                for (text, hint, key, get) in [
                    (
                        "Light-off delay",
                        "Pause with the light off after each layer",
                        "light_off_delay_s",
                        (|s: &mut StageSettings| &mut s.light_off_delay_s)
                            as fn(&mut StageSettings) -> &mut f64,
                    ),
                    (
                        "Rest before lift",
                        "Wait after the exposure, before lifting",
                        "wait_before_lift_s",
                        |s: &mut StageSettings| &mut s.wait_before_lift_s,
                    ),
                    (
                        "Rest after lift",
                        "Wait at the top of the lift",
                        "wait_after_lift_s",
                        |s: &mut StageSettings| &mut s.wait_after_lift_s,
                    ),
                    (
                        "Rest after retract",
                        "Wait after retracting, before the next exposure",
                        "wait_after_retract_s",
                        |s: &mut StageSettings| &mut s.wait_after_retract_s,
                    ),
                ] {
                    let shown = match key {
                        "light_off_delay_s" => light_off,
                        "wait_after_lift_s" => !light_off && !tilt,
                        _ => !light_off,
                    };
                    if !shown {
                        continue;
                    }
                    stage_row(
                        ui,
                        &mut f,
                        cols,
                        r,
                        text,
                        hint,
                        key,
                        get,
                        |_| limits::WAIT_S,
                        0.1,
                        " s",
                        None,
                    );
                }
            });
            form(ui, "resin_wait_mode", 2, |ui| {
                switch_row(
                    ui,
                    &mut f,
                    "Estimate with light-off delay",
                    "Print-time estimate in the file header: count the light-off delay instead \
                 of the three rest times",
                    &mut r.wait_mode_is_light_off_delay,
                );
            });
            f.show_notes(ui);
        });

        group(ui, "Size compensation", false, |ui| {
            form(ui, "resin_xy", 3, |ui| {
                let cols = stage_header(ui);
                stage_row(
                    ui,
                    &mut f,
                    cols,
                    r,
                    "XY compensation",
                    "Grow (positive) or shrink (negative) every outline. The bottom value is the \
                 elephant-foot compensation; transition layers blend between the two",
                    "xy_compensation_mm",
                    |s| &mut s.xy_compensation_mm,
                    |_| limits::XY_COMPENSATION_MM,
                    0.005,
                    " mm",
                    None,
                );
                stage_row(
                    ui,
                    &mut f,
                    cols,
                    r,
                    "Rim grey level",
                    "With grey compensation on: light level of the trimmed rim",
                    "compensation_grey_pct",
                    |s| &mut s.compensation_grey_pct,
                    |_| limits::GREY_PCT,
                    1.0,
                    " %",
                    (!r.compensation_use_grey).then_some(GREY_OFF),
                );
            });
            form(ui, "resin_compensation", 2, |ui| {
                switch_row(
                    ui,
                    &mut f,
                    "Grey compensation",
                    "Dim the trimmed rim instead of switching it off",
                    &mut r.compensation_use_grey,
                );
                switch_row(
                    ui,
                    &mut f,
                    "Compensate supports",
                    "Apply XY compensation to supports and rafts too",
                    &mut r.compensate_supports,
                );
                for (text, key, v) in [
                    ("Shrink X", "shrink_x_pct", &mut r.shrink_x_pct),
                    ("Shrink Y", "shrink_y_pct", &mut r.shrink_y_pct),
                    ("Shrink Z", "shrink_z_pct", &mut r.shrink_z_pct),
                ] {
                    num_row(
                        ui,
                        &mut f,
                        text,
                        "Scale the plate before slicing to make up for resin shrinkage (100 % = none)",
                        key,
                        v,
                        limits::SHRINK_PCT,
                        0.05,
                        " %",
                    );
                }
            });
            f.show_notes(ui);
        });

        group(ui, "Cost", false, |ui| {
            form(ui, "resin_cost", 2, |ui| {
                num_row(
                    ui,
                    &mut f,
                    "Price",
                    "Price of one bottle",
                    "price",
                    &mut r.price,
                    limits::PRICE,
                    0.1,
                    "",
                );
                num_row(
                    ui,
                    &mut f,
                    "Bottle volume",
                    "Volume the price is for",
                    "price_unit_ml",
                    &mut r.price_unit_ml,
                    limits::BOTTLE_ML,
                    10.0,
                    " ml",
                );
                let name = label(ui, "Currency", "Currency code, e.g. USD or EUR");
                let bad = f.bad("currency", "Currency");
                f.changed |= outlined(ui, bad, |ui| {
                    TextField::new(&mut r.currency)
                        .width(size::VALUE_W)
                        .show(ui)
                        .labelled_by(name)
                        .changed()
                });
                ui.end_row();
            });
            if r.price > 0.0 && r.price_unit_ml > 0.0 {
                ui.label(Text::muted(format!(
                    "{:.3} {} per ml",
                    r.price / r.price_unit_ml,
                    r.currency
                )));
            }
            f.show_notes(ui);
        });
    });
    unshown(ui, &errs);
    if f.changed {
        app.scene.set_resin(app.resin.header_name());
        app.changed();
    }
}

// ----- Image quality ----------------------------------------------------------

fn image_tab(app: &mut App, ui: &mut egui::Ui) {
    ui.label(Text::muted(tr(
        "Image settings apply to every printer and resin profile and are remembered \
             between sessions.",
    )));
    ui.add_space(4.0);
    let errs = Errors::of(app.settings.prefs.effects.validate());
    let e = &mut app.settings.prefs.effects;
    let mut f = Form::new(&errs);
    form(ui, "image_quality", 2, |ui| {
        explained_label(ui, "Anti-aliasing", Topic::AntiAliasing);
        ui.horizontal(|ui| {
            for a in AntiAliasing::ALL {
                let text = if a.is_on() {
                    format!("x{}", a.level())
                } else {
                    tr("Off").into()
                };
                let b = segmented::toggle(ui, e.anti_aliasing == a, &text);
                if explain::on_hover(b, Topic::AntiAliasing).clicked() && e.anti_aliasing != a {
                    e.anti_aliasing = a;
                    f.changed = true;
                }
            }
        });
        ui.end_row();
        if e.anti_aliasing.is_on() && e.blur_px == 0 {
            label(
                ui,
                "HD anti-aliasing",
                "Grey from how much of each edge pixel the model covers, instead of ramps \
                 along stair steps",
            );
            f.changed |= Checkbox::new(&mut e.hd_anti_aliasing, "Use HD")
                .show(ui)
                .changed();
            ui.end_row();
        }
        let name = explained_label(ui, "Blur", Topic::Blur);
        let bad = f.bad("blur_px", "Blur");
        f.changed |= outlined(ui, bad, |ui| {
            drag_u32(ui, &mut e.blur_px, limits::BLUR_PX, " px")
                .labelled_by(name)
                .changed()
        });
        ui.end_row();
        if e.blur_px > 0 {
            label(
                ui,
                "Dilate",
                "Keep pixels the model fills fully lit: the blur only adds grey outside the \
                 edge, so thin parts do not get thinner",
            );
            f.changed |= Checkbox::new(&mut e.dilate_blur, "Blur outward only")
                .show(ui)
                .changed();
            ui.end_row();
        }
        let name = label(
            ui,
            "Grey offset",
            "Lowest light level of any lit pixel, so faint edge pixels still cure",
        );
        let bad = f.bad("grey_offset_pct", "Grey offset");
        f.changed |= outlined(ui, bad, |ui| {
            number(
                ui,
                limits::Field::byte(&mut e.grey_offset_pct, limits::GREY_OFFSET_PCT).suffix(" %"),
            )
            .labelled_by(name)
            .changed()
        });
        ui.end_row();
        switch_row(
            ui,
            &mut f,
            "Effects on supports",
            "Also anti-alias and blur supports and rafts",
            &mut e.effects_on_supports,
        );
        interior_rows(ui, &mut f, e);
    });
    f.show_notes(ui);
    unshown(ui, &errs);
    if f.changed {
        app.settings.mark_prefs();
        app.changed();
    }
}

// ===== Autosave and recovery =================================================

fn autosave_tick(app: &mut App, ctx: &egui::Context) {
    let stamp = crate::tabs::stamp(app);
    if let Some(r) = take_done(&mut app.settings.autosave_job)
        && let Err(e) = r
    {
        app.message = Some((crate::i18n::trf("Autosave failed: {}", &[&e]), true));
    }
    let s = &mut app.settings;
    // Never overwrite a recovery copy the user has not decided about.
    if s.prefs.autosave_minutes == 0 || s.recovery.is_some() || s.autosave_job.is_some() {
        return;
    }
    let Some(path) = s.recovery_path() else {
        return;
    };
    if stamp == s.autosave_version {
        s.dirty_since = None;
        return;
    }
    let since = *s.dirty_since.get_or_insert_with(Instant::now);
    let interval = Duration::from_secs(u64::from(s.prefs.autosave_minutes) * 60);
    let elapsed = since.elapsed();
    if elapsed < interval {
        ctx.request_repaint_after(interval - elapsed);
        return;
    }
    s.autosave_version = stamp;
    s.dirty_since = None;
    let Some(dir) = path.parent().map(Path::to_path_buf) else {
        return;
    };
    // Every tab with models, each in a copy of its own.
    let (kept, current) = crate::tabs::keep_all(app);
    if kept.is_empty() {
        remove_copies(&dir, RECOVERY_FILE, RECOVERY_TABS);
        return;
    }
    let now = unix_now() as i64;
    app.settings.autosave_job = Some(Job::spawn("Autosave", ctx, move |_| {
        std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        write_tabs(&dir, RECOVERY_FILE, RECOVERY_TABS, &kept, current, true)?;
        // A project with changes also gets a dated version beside it.
        for t in kept.iter().filter(|t| !t.saved) {
            if let Some(p) = &t.project {
                crate::versions::write(&t.plates, p, now)?;
            }
        }
        Ok(())
    }));
}

/// Tests: the next frame writes the recovery copy, as if the autosave
/// interval had passed.
#[cfg(test)]
pub(crate) fn autosave_due(app: &mut App) {
    app.settings.autosave_version = app.settings.autosave_version.wrapping_add(1);
    app.settings.dirty_since = Instant::now().checked_sub(Duration::from_secs(24 * 3600));
}

pub(crate) fn age_text(t: SystemTime) -> String {
    let s = SystemTime::now()
        .duration_since(t)
        .map_or(0, |d| d.as_secs());
    match s {
        0..60 => crate::i18n::tr("less than a minute ago").to_string(),
        60..3600 => crate::i18n::trf("{} min ago", &[&(s / 60)]),
        3600..86_400 => crate::i18n::trf("{} h ago", &[&(s / 3600)]),
        _ => crate::i18n::trf("{} days ago", &[&(s / 86_400)]),
    }
}

fn recovery_dialog(app: &mut App, ctx: &egui::Context) {
    let Some((path, when)) = app.settings.recovery.clone() else {
        return;
    };
    let tabs = app.settings.dir().and_then(|d| read_tabs(d, RECOVERY_TABS));
    let mut choice = None;
    egui::Window::new(tr("Restore unsaved work?"))
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        .show(ctx, |ui| {
            ui.label(tr("OffGrid Slicer did not close normally last time."));
            match tabs.as_ref().map(|(t, _)| t.len()) {
                Some(n) if n > 1 => ui.label(crate::i18n::trf(
                    "A copy of the plates in {} tabs was saved automatically {}.",
                    &[&n, &age_text(when)],
                )),
                _ => ui.label(crate::i18n::trf(
                    "A copy of the plate was saved automatically {}.",
                    &[&age_text(when)],
                )),
            };
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if Button::new("Discard").show(ui).clicked() {
                    choice = Some(false);
                }
                if segmented::toggle(ui, true, "Restore").clicked() {
                    choice = Some(true);
                }
            });
        });
    let Some(restore) = choice else {
        return;
    };
    app.settings.recovery = None;
    if !restore {
        if let Some(dir) = path.parent() {
            remove_copies(dir, RECOVERY_FILE, RECOVERY_TABS);
        }
        return;
    }
    if let Some((tabs, current)) = tabs {
        // Each tab's copy in a tab again; Save asks where to put each.
        let tabs = tabs.into_iter().map(|(n, p, _)| (n, p, true)).collect();
        crate::tabs::restore(app, tabs, current);
        app.message = Some((
            tr("Restored the automatic copy. Save the project to keep it.").into(),
            false,
        ));
        return;
    }
    if let Err(e) = rs_scene::load_plates(&path) {
        app.message = Some((
            crate::i18n::trf("The recovery copy cannot be opened: {}", &[&e]),
            true,
        ));
        let _ = std::fs::remove_file(&path);
        return;
    }
    // The copy is not the user's project: Save asks where to put it. The
    // file stays until the next autosave replaces it or the app closes.
    if !app.open_copy(&path) {
        return;
    }
    app.message = Some((
        tr("Restored the automatic copy. Save the project to keep it.").into(),
        false,
    ));
}

/// Once models have sat for a while on plates that were never saved as a
/// project, suggest saving them (once, until they are saved or cleared).
fn save_reminder(app: &mut App, ctx: &egui::Context) {
    let minutes = app.settings.prefs.remind_save_minutes;
    let unsaved = minutes > 0
        && app.project_path.is_none()
        && (!app.scene.objects.is_empty() || app.plates.count() > 1);
    let s = &mut app.settings;
    if !unsaved {
        s.unsaved_since = None;
        s.save_reminder = (false, false);
        return;
    }
    let since = *s.unsaved_since.get_or_insert_with(Instant::now);
    if !s.save_reminder.1 {
        let wait = Duration::from_secs(u64::from(minutes) * 60);
        match wait.checked_sub(since.elapsed()) {
            Some(left) if !left.is_zero() => {
                ctx.request_repaint_after(left);
                return;
            }
            _ => s.save_reminder = (true, true),
        }
    }
    if !s.save_reminder.0 {
        return;
    }
    // In the 3-D view's lower left corner, above the model-file notice.
    let id = save_card_id();
    let Some((view, bottom)) = app.left_card(ctx, id) else {
        return;
    };
    let mut close = false;
    let card = layout::view_card(
        ctx,
        id,
        Some(tr("Not saved yet")),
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
                    ui.label(Text::ink(tr("Not saved yet")).strong());
                    ui.add(
                        egui::Label::new(Text::ink(tr(
                            "These plates have never been saved as a project. Save them to keep them.",
                        )))
                        .wrap(),
                    );
                });
            });
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                if Button::new("Save project…")
                    .icon(Icon::Save)
                    .show(ui)
                    .clicked()
                {
                    close = true;
                    app.save_project(true);
                }
                if Button::new("Save lite project…")
                    .icon(Icon::Save)
                    .show(ui)
                    .clicked()
                {
                    close = true;
                    crate::watch::save_lite_dialog(app);
                }
                if Button::new("Not now").show(ui).clicked() {
                    close = true;
                }
            });
        },
    );
    app.left_cards.drawn(id, card.response.rect);
    if close {
        app.settings.save_reminder.0 = false;
    }
}

/// The save reminder's card, in [`App::left_cards`].
pub fn save_card_id() -> egui::Id {
    egui::Id::unique("save reminder")
}

/// The printer changed: models now outside its plate are left, moved to
/// new plates, or asked about, as the preferences say.
fn outside_after_printer(app: &mut App) {
    let n = crate::plates::outside_count(app);
    if n == 0 {
        return;
    }
    match app.settings.prefs.outside_after_printer {
        OutsideAfterPrinter::Leave => {}
        OutsideAfterPrinter::Move => move_outside(app),
        OutsideAfterPrinter::Ask => app.settings.outside_ask = Some(n),
    }
}

fn move_outside(app: &mut App) {
    let (moved, o) = crate::plates::move_outside(app);
    let mut m = crate::i18n::trf(
        "Moved {} model(s) outside the plate onto {} new plate(s)",
        &[&moved, &o.added],
    );
    if o.too_big > 0 {
        m.push_str("; ");
        m.push_str(&crate::i18n::trf(
            "{} model(s) are too big for this printer",
            &[&o.too_big],
        ));
    }
    if o.left > 0 {
        m.push_str(&crate::i18n::trf(
            "; {} object(s) stay where they were: Arrange makes at most {} new plates at a time, so arrange again for more",
            &[&o.left, &crate::plates::MAX_OVERFLOW_PLATES],
        ));
    }
    app.message = Some((m, o.too_big > 0 || o.left > 0));
}

/// Leave or move the models a change of printer left outside its plate.
fn outside_dialog(app: &mut App, ctx: &egui::Context) {
    let Some(n) = app.settings.outside_ask else {
        return;
    };
    let mut choice = None;
    egui::Window::new(tr("Models outside the plate"))
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        .show(ctx, |ui| {
            ui.label(crate::i18n::trf(
                "{} model(s) do not fit on the {}'s plate.",
                &[&n, &app.printer.name],
            ));
            Checkbox::new(&mut app.settings.remember_outside, "Remember my choice").show(ui);
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if Button::new("Leave them").show(ui).clicked() {
                    choice = Some(OutsideAfterPrinter::Leave);
                }
                if segmented::toggle(ui, true, "Move them to new plates").clicked() {
                    choice = Some(OutsideAfterPrinter::Move);
                }
            });
        });
    let Some(c) = choice else {
        return;
    };
    app.settings.outside_ask = None;
    if app.settings.remember_outside {
        app.settings.prefs.outside_after_printer = c;
        app.settings.mark_prefs();
    }
    if c == OutsideAfterPrinter::Move {
        move_outside(app);
    }
}

/// At start, offer what was open when the app last closed, until the plate
/// gets something else.
fn last_session_dialog(app: &mut App, ctx: &egui::Context) {
    let Some(last) = app.settings.last_session.clone() else {
        return;
    };
    if app.import_job.is_some() {
        return;
    }
    // Models opened meanwhile (from the Finder, say) take its place.
    if !app.scene.objects.is_empty() {
        app.settings.last_session = None;
        return;
    }
    let mut choice = app.settings.prefs.reopen_without_asking.then_some(true);
    if choice.is_none() {
        last_session_window(app, ctx, &last, &mut choice);
    }
    let Some(reopen) = choice else {
        return;
    };
    app.settings.last_session = None;
    if app.settings.dont_offer_last {
        // Not asked again: Reopen means always reopen, Start empty never.
        if reopen {
            app.settings.prefs.reopen_without_asking = true;
        } else {
            app.settings.prefs.reopen_last = false;
        }
        app.settings.mark_prefs();
    }
    match (reopen, last) {
        (true, LastSession::Project(p)) => app.open_project(&p),
        // The copy is not the user's project: Save asks where to put it.
        (true, LastSession::Copy(p, _)) => {
            if app.open_copy(&p) {
                app.message = Some((
                    tr("Reopened the plates from last time. Save the project to keep them.").into(),
                    false,
                ));
            }
        }
        (true, LastSession::Tabs(tabs, current, _)) => {
            let copies = tabs.iter().any(|t| t.2);
            crate::tabs::restore(app, tabs, current);
            if copies {
                app.message = Some((
                    tr("Reopened the plates from last time. Save the project to keep them.").into(),
                    false,
                ));
            }
        }
        (false, LastSession::Copy(p, _)) => {
            let _ = std::fs::remove_file(p);
        }
        (false, LastSession::Tabs(..)) => {
            if let Some(dir) = app.settings.dir.clone() {
                remove_copies(&dir, LAST_SESSION_FILE, LAST_SESSION_TABS);
            }
        }
        (false, LastSession::Project(_)) => {}
    }
}

/// The offer itself; sets `choice` when answered.
fn last_session_window(
    app: &mut App,
    ctx: &egui::Context,
    last: &LastSession,
    choice: &mut Option<bool>,
) {
    egui::Window::new(tr("Pick up where you left off?"))
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        .show(ctx, |ui| {
            ui.label(match last {
                LastSession::Project(p) => crate::i18n::trf(
                    "{} was open when OffGrid Slicer last closed.",
                    &[&p.file_name()
                        .map(|n| n.to_string_lossy())
                        .unwrap_or_default()],
                ),
                LastSession::Copy(_, when) => crate::i18n::trf(
                    "The plates as they were when OffGrid Slicer last closed, {}.",
                    &[&age_text(*when)],
                ),
                LastSession::Tabs(tabs, _, when) => crate::i18n::trf(
                    "The {} tabs that were open when OffGrid Slicer last closed, {}.",
                    &[&tabs.len(), &age_text(*when)],
                ),
            });
            Checkbox::new(
                &mut app.settings.dont_offer_last,
                "Don't ask when the app starts",
            )
            .show(ui);
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if Button::new("Start empty").show(ui).clicked() {
                    *choice = Some(false);
                }
                if segmented::toggle(ui, true, "Reopen").clicked() {
                    *choice = Some(true);
                }
            });
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!(
            "offgrid-slicer-settings-{}-{name}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn preferences_round_trip() {
        let dir = scratch("prefs");
        // Missing file: defaults.
        assert_eq!(Preferences::load(&dir).0, Preferences::default());
        let mut p = Preferences {
            printer: Some(ProfileRef::Builtin("Elegoo Saturn 4 Ultra".into())),
            resin: Some(ProfileRef::User("My resin 50um.json".into())),
            effects: ImageEffects {
                anti_aliasing: AntiAliasing::X4,
                hd_anti_aliasing: true,
                blur_px: 2,
                dilate_blur: false,
                grey_offset_pct: 15,
                effects_on_supports: true,
                ..ImageEffects::default()
            },
            autosave_minutes: 2,
            last_clean_exit: Some(1_700_000_000),
            ..Preferences::default()
        };
        p.add_recent(PathBuf::from("/tmp/a.rsproj"));
        p.save(&dir).unwrap();
        let (back, note) = Preferences::load(&dir);
        assert_eq!(back, p);
        assert!(note.is_none());
        // Older or partial files keep loading; missing fields take defaults.
        std::fs::write(dir.join(PREFERENCES_FILE), r#"{"autosave_minutes": 0}"#).unwrap();
        let (back, _) = Preferences::load(&dir);
        assert_eq!(back.autosave_minutes, 0);
        assert_eq!(back.effects, ImageEffects::default());
        // A broken file gives defaults and says why.
        std::fs::write(dir.join(PREFERENCES_FILE), "{").unwrap();
        let (back, note) = Preferences::load(&dir);
        assert_eq!(back, Preferences::default());
        assert!(note.is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn recent_files_dedupe_cap_and_order() {
        let mut p = Preferences::default();
        for i in 0..12 {
            p.add_recent(PathBuf::from(format!("/m/{i}.stl")));
        }
        assert_eq!(p.recent_files.len(), RECENT_MAX);
        assert_eq!(p.recent_files[0], PathBuf::from("/m/11.stl"));
        assert_eq!(p.recent_files[9], PathBuf::from("/m/2.stl"));
        // Re-opening moves the file to the top without duplicating it.
        p.add_recent(PathBuf::from("/m/5.stl"));
        assert_eq!(p.recent_files.len(), RECENT_MAX);
        assert_eq!(p.recent_files[0], PathBuf::from("/m/5.stl"));
        assert_eq!(
            p.recent_files
                .iter()
                .filter(|f| f.ends_with("5.stl"))
                .count(),
            1
        );
        assert_eq!(p.recent_files[1], PathBuf::from("/m/11.stl"));
    }

    #[test]
    fn recovery_copy_is_offered_only_after_an_unclean_exit() {
        let dir = scratch("recovery");
        std::fs::create_dir_all(&dir).unwrap();
        assert!(recovery_candidate(&dir, None).is_none());
        let file = dir.join(RECOVERY_FILE);
        std::fs::write(&file, b"x").unwrap();
        // Written after the last clean exit: offered.
        assert!(recovery_candidate(&dir, Some(0)).is_some());
        assert!(recovery_candidate(&dir, None).is_some());
        // Older than the last clean exit: stale, removed.
        assert!(recovery_candidate(&dir, Some(unix_now() + 3600)).is_none());
        assert!(!file.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A backup made on one Mac, restored into the running app on another:
    /// the backed-up resin is selected and the support presets are there.
    #[test]
    fn a_backup_restores_into_the_running_app() {
        let mac_a = scratch("backup-a");
        let mut r = ResinProfile::fallback();
        r.name = "Tough".into();
        r.normal.exposure_s = 2.7;
        let file = profiles::file_name_for(&r.label());
        r.write_file(&mac_a.join("resins").join(&file)).unwrap();
        let preset = crate::support_presets::Preset {
            name: "Minis".into(),
            values: crate::support_presets::Values::builtin(rs_supports::SupportPreset::Medium),
        };
        crate::support_presets::save(
            &crate::support_presets::file_in(&mac_a),
            std::slice::from_ref(&preset),
        )
        .unwrap();
        let prefs = Preferences {
            resin: Some(ProfileRef::User(file.clone())),
            ..Preferences::default()
        };
        let backup = mac_a.join("settings.rsbackup");
        crate::backup::write(&backup, &crate::backup::collect(&mac_a, &prefs).unwrap()).unwrap();

        let mac_b = scratch("backup-b");
        let mut app = App::bare(None, SettingsUi::new(Some(mac_b.clone())));
        startup(&mut app);
        assert_ne!(app.resin, r);
        let text = restore_from(&mut app, &backup).unwrap();
        assert!(text.contains("1 resin profile"), "{text}");
        assert_eq!(app.resin, r);
        assert_eq!(app.settings.prefs.resin, Some(ProfileRef::User(file)));
        assert_eq!(app.support_presets.saved, vec![preset]);
        // A file that is not a backup changes nothing.
        let other = mac_b.join("other.rsbackup");
        std::fs::write(&other, "[]").unwrap();
        assert!(restore_from(&mut app, &other).is_err());
        assert_eq!(app.resin, r);
        let _ = std::fs::remove_dir_all(&mac_a);
        let _ = std::fs::remove_dir_all(&mac_b);
    }

    /// A shared profile file comes in as a new profile, never over one.
    #[test]
    fn shared_profiles_import_beside_existing_ones() {
        let dir = scratch("import");
        let mut r = ResinProfile::fallback();
        r.name = "Shared".into();
        let shared = dir.join("from a friend.json");
        r.write_file(&shared).unwrap();
        let folder = dir.join("resins");
        let (a, got) = import_profile::<ResinProfile>(&shared, &folder).unwrap();
        let (b, _) = import_profile::<ResinProfile>(&shared, &folder).unwrap();
        assert_eq!(got, r);
        assert_ne!(a, b);
        assert!(folder.join(&a).exists() && folder.join(&b).exists());
        std::fs::write(&shared, "{\"name\": 3}").unwrap();
        assert!(import_profile::<ResinProfile>(&shared, &folder).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn profiles_resolve_from_the_injected_folder() {
        let dir = scratch("profiles");
        let s = SettingsUi::new(Some(dir.clone()));
        assert_eq!(s.prefs, Preferences::default());
        assert!(s.resin.user.is_empty());
        // Built-ins by name.
        let b = Slot::<ResinProfile>::resolve(
            &ProfileRef::Builtin("Elegoo ABS-Like V3 Black 50um".into()),
            Some(&dir),
        )
        .unwrap();
        assert_eq!(b, ResinProfile::fallback());
        assert!(
            Slot::<PrinterProfile>::resolve(&ProfileRef::Builtin("Nope".into()), Some(&dir))
                .is_err()
        );
        // A user profile saved where the editor saves it.
        let mut r = ResinProfile::fallback();
        r.name = "Tough".into();
        r.price = 30.0;
        let file = profiles::file_name_for(&r.label());
        r.write_file(&dir.join("resins").join(&file)).unwrap();
        let mut slot = Slot::new(ProfileRef::User(file.clone()), r.clone());
        slot.reload(Some(&dir));
        assert_eq!(slot.user.len(), 1);
        assert_eq!(
            slot.selected_label(),
            "Elegoo Tough Black 50 µm, Elegoo Saturn 4 Ultra"
        );
        assert_eq!(
            Slot::<ResinProfile>::resolve(&ProfileRef::User(file), Some(&dir)).unwrap(),
            r
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_resin_is_named_by_what_it_is_and_its_printer() {
        let mut r = ResinProfile::fallback();
        r.official = true;
        r.comment = "fast".into();
        // No crown, and the note is not part of the name.
        assert_eq!(
            r.label(),
            "Elegoo ABS-Like V3 Black 50 µm, Elegoo Saturn 4 Ultra"
        );
        // Preferences saved by the old header name still find the built-in.
        assert!(r.is_named("Elegoo ABS-Like V3 Black 50um (fast)"));
        // Save as makes it for the printer in use, not yet proven.
        r.proven = Some(Proven {
            on: "2026-12-06".into(),
            print: String::new(),
        });
        let copy = r.saved_as("ignored", "Elegoo Mars 5");
        assert_eq!(
            copy.label(),
            "Elegoo ABS-Like V3 Black 50 µm, Elegoo Mars 5"
        );
        assert!(copy.proven.is_none());
        r.brand.clear();
        assert!(r.unnamed().is_some());
    }
}
