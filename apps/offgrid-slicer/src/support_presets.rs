//! Support presets: a name for every setting of the support panel (the
//! support type, the shape of new supports and the automatic-support
//! settings), to come back to with one pick.
//!
//! - Light, Medium and Heavy are built in and cannot be changed, renamed
//!   or deleted.
//! - The user's own presets live in `support-presets.json` in the settings
//!   folder, kept by the app ([`Library`]), not by each project tab.
//! - The panel remembers which preset its settings came from
//!   (`SupportUi::preset_in_use`) and shows when they differ from it; the
//!   app remembers that between launches, and a project file keeps it.
//! - A preset stores every field of [`AutoUi`] and [`SupportSettings`] as
//!   JSON: a setting added later is saved with presets as soon as it is
//!   added, and presets saved before it existed take their type's default.
//! - Presets go to friends as a file ([`export_to`], [`import_from`]).

use std::path::{Path, PathBuf};

use eframe::egui;
use rs_scene::SupportSettings;
use rs_supports::SupportPreset;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::app::App;
use crate::i18n::{tr, trf};
use crate::icons::Icon;
use crate::supports::{AutoUi, SupportUi};
use crate::ui_kit::tokens::color;
use crate::ui_kit::tokens::size;
use crate::ui_kit::{Button, MoreMenu, Select, StatusDot, Text, TextField};
use crate::{rows, theme};

const FILE: &str = "support-presets.json";
/// The `format` of a presets file (the library and shared files alike).
pub const FORMAT: &str = "support-presets";
const VERSION: u32 = 1;
/// The ending of a shared presets file.
pub const EXTENSION: &str = "json";

// ----- values ----------------------------------------------------------------

/// Everything a preset sets.
#[derive(Debug, Clone, PartialEq)]
pub struct Values {
    /// The built-in type the shape started from (its icon, and the
    /// defaults of anything a preset does not say).
    pub kind: SupportPreset,
    /// The shape of new supports.
    pub shape: SupportSettings,
    /// Automatic placement.
    pub auto: AutoUi,
}

impl Values {
    /// A built-in preset's values.
    pub fn builtin(p: SupportPreset) -> Self {
        Self {
            kind: p,
            shape: p.settings(),
            auto: AutoUi::for_preset(p),
        }
    }

    /// The support panel's values now.
    pub fn of(s: &SupportUi) -> Self {
        Self {
            kind: s.preset,
            shape: s.settings.clone(),
            auto: s.auto.clone(),
        }
    }

    /// Whether the support panel shows exactly these values.
    pub fn shown_in(&self, s: &SupportUi) -> bool {
        self.kind == s.preset && self.shape == s.settings && self.auto == s.auto
    }

    /// Put these values into the support panel.
    pub fn put(&self, s: &mut SupportUi) {
        s.preset = self.kind;
        s.settings = self.shape.clone();
        s.auto = self.auto.clone();
    }

    /// As kept in files: `type`, `shape` and `auto`.
    pub fn to_json(&self) -> Value {
        json!({
            "type": self.kind,
            "shape": self.shape,
            "auto": self.auto,
        })
    }

    /// Read values written by [`Self::to_json`], by this version or an
    /// earlier or later one: what `v` does not say comes from its type's
    /// built-in values, and what this version does not know is left out.
    pub fn from_json(v: &Value) -> Result<Self, String> {
        let kind = match v.get("type") {
            Some(t) => serde_json::from_value(t.clone()).map_err(|e| format!("type: {e}"))?,
            None => SupportPreset::Medium,
        };
        let base = Self::builtin(kind);
        let mut shape = serde_json::to_value(&base.shape).map_err(|e| e.to_string())?;
        let mut auto = serde_json::to_value(&base.auto).map_err(|e| e.to_string())?;
        if let Some(s) = v.get("shape") {
            overlay(&mut shape, s);
        }
        if let Some(a) = v.get("auto") {
            overlay(&mut auto, a);
        }
        Ok(Self {
            kind,
            shape: serde_json::from_value(shape).map_err(|e| format!("shape: {e}"))?,
            auto: serde_json::from_value(auto).map_err(|e| format!("auto: {e}"))?,
        })
    }
}

/// Lay `top` over `base`: objects key by key (keys `base` lacks are left
/// out, so values from a later version are not taken), anything else
/// replaced.
fn overlay(base: &mut Value, top: &Value) {
    match (base, top) {
        (Value::Object(b), Value::Object(t)) => {
            for (k, v) in b.iter_mut() {
                if let Some(tv) = t.get(k) {
                    overlay(v, tv);
                }
            }
        }
        (b, t) => *b = t.clone(),
    }
}

// ----- presets and the library ----------------------------------------------

/// One of the user's presets.
#[derive(Debug, Clone, PartialEq)]
pub struct Preset {
    pub name: String,
    pub values: Values,
}

impl Serialize for Preset {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let mut v = self.values.to_json();
        v["name"] = json!(self.name);
        v.serialize(s)
    }
}

impl<'de> Deserialize<'de> for Preset {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let v = Value::deserialize(d)?;
        Preset::from_json(&v).map_err(serde::de::Error::custom)
    }
}

impl Preset {
    fn from_json(v: &Value) -> Result<Self, String> {
        let name = v
            .get("name")
            .and_then(Value::as_str)
            .ok_or("a preset without a name")?
            .to_string();
        let values = if v.get("auto").is_some() || v.get("shape").is_some() {
            Values::from_json(v)?
        } else {
            // Written before presets kept every setting.
            let old: Legacy = serde_json::from_value(v.clone()).map_err(|e| e.to_string())?;
            old.values()
        };
        Ok(Self { name, values })
    }
}

/// The built-in presets' names, as files and agents give them.
pub fn builtin_names() -> [&'static str; 3] {
    SupportPreset::ALL.map(SupportPreset::name)
}

fn builtin_named(name: &str) -> Option<SupportPreset> {
    SupportPreset::ALL
        .into_iter()
        .find(|p| p.name().eq_ignore_ascii_case(name.trim()))
}

/// The user's presets, read from the settings folder when first needed.
/// One for the whole app: every tab sees the same presets.
#[derive(Default)]
pub struct Library {
    pub(crate) loaded: bool,
    pub saved: Vec<Preset>,
    /// A name being typed, or a deletion waiting for its yes.
    form: Option<Form>,
    /// The name field takes the keyboard when it next shows.
    focus: bool,
    /// The panel's support values and preset last remembered in the
    /// preferences.
    remembered: Option<(Option<String>, Values)>,
}

impl Library {
    /// The user's preset called `name` (any case).
    pub fn mine(&self, name: &str) -> Option<&Preset> {
        let name = name.trim();
        self.saved
            .iter()
            .find(|p| p.name.eq_ignore_ascii_case(name))
    }

    /// A preset's values and its name as written, built-in or the user's.
    pub fn find(&self, name: &str) -> Option<(String, Values)> {
        match builtin_named(name) {
            Some(p) => Some((p.name().to_string(), Values::builtin(p))),
            None => self.mine(name).map(|p| (p.name.clone(), p.values.clone())),
        }
    }

    /// Why `name` cannot name a preset (other than `except`, being
    /// renamed), if it cannot.
    pub fn name_problem(&self, name: &str, except: Option<&str>) -> Option<&'static str> {
        let name = name.trim();
        if name.is_empty() {
            Some("Type a name")
        } else if builtin_named(name).is_some()
            || SupportPreset::ALL
                .into_iter()
                .any(|p| tr(p.name()).eq_ignore_ascii_case(name))
        {
            Some("Light, Medium and Heavy are the built-in presets")
        } else if self
            .mine(name)
            .is_some_and(|p| except.is_none_or(|e| !p.name.eq_ignore_ascii_case(e)))
        {
            Some("You already have a preset with this name")
        } else {
            None
        }
    }

    /// `name`, or the first of "name 2", "name 3"… that is free.
    fn free_name(&self, name: &str) -> String {
        let name = name.trim();
        if self.name_problem(name, None).is_none() {
            return name.to_string();
        }
        (2..)
            .map(|n| format!("{name} {n}"))
            .find(|n| self.name_problem(n, None).is_none())
            .expect("a free name")
    }
}

/// What the presets box is asking for.
#[derive(Debug, Clone, PartialEq)]
enum Form {
    /// A name for the current settings as a new preset.
    SaveNew(String),
    /// A name for a copy of the preset `from`.
    Duplicate { from: String, name: String },
    /// A new name for the user's preset `from`.
    Rename { from: String, name: String },
    /// The user's preset to delete, waiting for a yes.
    Delete(String),
}

/// The presets file in the configuration folder `dir`.
pub fn file_in(dir: &Path) -> PathBuf {
    dir.join(FILE)
}

fn path(app: &App) -> Option<PathBuf> {
    app.settings.dir().map(file_in)
}

/// A presets file, as kept in the settings folder and shared: the
/// library's, one exported, or one written by an earlier version (a bare
/// list).
pub fn parse(text: &str) -> Result<Vec<Preset>, String> {
    let v: Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
    let list = match &v {
        Value::Array(_) => v,
        Value::Object(o) if o.get("format").and_then(Value::as_str) == Some(FORMAT) => {
            if o.get("version").and_then(Value::as_u64) > Some(u64::from(VERSION)) {
                // A later version's file still reads: what it adds is left
                // out (`Values::from_json`).
                log::info!("support presets file of a later version");
            }
            o.get("presets")
                .cloned()
                .unwrap_or(Value::Array(Vec::new()))
        }
        _ => return Err(tr("not a support presets file").into()),
    };
    serde_json::from_value(list).map_err(|e| e.to_string())
}

/// The presets in `path` (none when there is no file).
pub fn load(path: &Path) -> Result<Vec<Preset>, String> {
    match std::fs::read_to_string(path) {
        Ok(text) => parse(&text).map_err(|e| format!("{}: {e}", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

/// Write `presets` to `path` as a presets file.
pub fn save(path: &Path, presets: &[Preset]) -> Result<(), String> {
    let file = json!({"format": FORMAT, "version": VERSION, "presets": presets});
    let text = serde_json::to_string_pretty(&file).map_err(|e| e.to_string())? + "\n";
    crate::settings_ui::write_atomic(path, text.as_bytes())
}

/// Add `incoming` to `into`: presets already there are skipped; one with
/// the name of a different one comes in as "name (`suffix`)". Returns the
/// names added and how many were renamed.
pub fn merge(into: &mut Vec<Preset>, incoming: &[Preset], suffix: &str) -> (Vec<String>, usize) {
    let mut added = Vec::new();
    let mut renamed = 0;
    for p in incoming {
        if into.contains(p) {
            continue;
        }
        let mut p = p.clone();
        let lib = Library {
            saved: std::mem::take(into),
            ..Default::default()
        };
        if lib.name_problem(&p.name, None).is_some() {
            let base = if p.name.trim().is_empty() {
                tr("Preset").to_string()
            } else {
                format!("{} ({suffix})", p.name.trim())
            };
            p.name = lib.free_name(&base);
            renamed += 1;
        }
        *into = lib.saved;
        added.push(p.name.clone());
        into.push(p);
    }
    (added, renamed)
}

/// Read the saved presets the first time they are needed.
pub fn ensure_loaded(app: &mut App) {
    if !app.support_presets.loaded {
        app.support_presets.loaded = true;
        match path(app).map(|p| load(&p)) {
            Some(Ok(v)) => app.support_presets.saved = v,
            Some(Err(e)) => app.message = Some((trf("Support presets: {}", &[&e]), true)),
            None => {}
        }
    }
}

/// Read the presets again (another user's settings, a restored backup).
pub fn reload(app: &mut App) {
    app.support_presets.loaded = false;
    app.support_presets.form = None;
    ensure_loaded(app);
}

fn store(app: &mut App) -> Result<(), String> {
    let Some(p) = path(app) else {
        return Err(tr("The home folder is unknown; presets not saved").into());
    };
    save(&p, &app.support_presets.saved).map_err(|e| trf("Presets not saved: {}", &[&e]))
}

// ----- what the panel and agents do -----------------------------------------

/// The preset in use, as written, if any.
pub fn in_use(app: &App) -> Option<String> {
    app.supports.preset_in_use.clone()
}

/// Whether the panel's settings differ from the preset in use (`None`
/// when no preset is in use, or it no longer exists).
pub fn modified(app: &App) -> Option<bool> {
    let name = app.supports.preset_in_use.as_deref()?;
    let (_, v) = app.support_presets.find(name)?;
    Some(!v.shown_in(&app.supports))
}

fn done(app: &mut App, r: Result<String, String>) -> Result<String, String> {
    app.message = Some(match &r {
        Ok(m) => (m.clone(), false),
        Err(e) => (e.clone(), true),
    });
    r
}

/// Use preset `name` (built-in or the user's) for new supports and
/// automatic supports. Supports already on the plate stay as they are.
pub fn pick(app: &mut App, name: &str) -> Result<String, String> {
    ensure_loaded(app);
    let r = match app.support_presets.find(name) {
        Some((name, values)) => {
            values.put(&mut app.supports);
            app.supports.preset_in_use = Some(name.clone());
            Ok(trf(
                "Using support preset \"{}\" for new supports",
                &[&name],
            ))
        }
        None => Err(trf("No support preset \"{}\"", &[&name])),
    };
    done(app, r)
}

/// Put back the values of the preset in use.
pub fn reset(app: &mut App) -> Result<String, String> {
    match app.supports.preset_in_use.clone() {
        Some(name) => pick(app, &name).map(|_| trf("Support settings back to \"{}\"", &[&name])),
        None => done(app, Err(tr("No support preset is in use").into())),
    }
}

/// Save the panel's settings as the user's new preset `name`, and use it.
pub fn save_new(app: &mut App, name: &str) -> Result<String, String> {
    ensure_loaded(app);
    if let Some(why) = app.support_presets.name_problem(name, None) {
        return done(app, Err(tr(why).into()));
    }
    let name = name.trim().to_string();
    app.support_presets.saved.push(Preset {
        name: name.clone(),
        values: Values::of(&app.supports),
    });
    let r = store(app).map(|()| {
        app.supports.preset_in_use = Some(name.clone());
        trf("Saved support preset \"{}\"", &[&name])
    });
    done(app, r)
}

/// The user's preset in use, by its place in the library; an error for a
/// built-in one or none.
fn mine_in_use(app: &App) -> Result<usize, String> {
    let Some(name) = app.supports.preset_in_use.as_deref() else {
        return Err(tr("No support preset is in use").into());
    };
    if builtin_named(name).is_some() {
        return Err(tr("Built-in presets cannot be changed: save as a new preset instead").into());
    }
    app.support_presets
        .saved
        .iter()
        .position(|p| p.name.eq_ignore_ascii_case(name))
        .ok_or_else(|| trf("No support preset \"{}\"", &[&name]))
}

/// The user's preset called `name`, by its place; an error for a built-in
/// or unknown one.
fn mine_named(app: &App, name: &str) -> Result<usize, String> {
    if builtin_named(name).is_some() {
        return Err(tr("Built-in presets cannot be renamed or deleted").into());
    }
    let name = name.trim();
    app.support_presets
        .saved
        .iter()
        .position(|p| p.name.eq_ignore_ascii_case(name))
        .ok_or_else(|| trf("No support preset \"{}\"", &[&name]))
}

/// Save the panel's settings into the user's preset in use.
pub fn update(app: &mut App) -> Result<String, String> {
    ensure_loaded(app);
    let r = mine_in_use(app).and_then(|k| {
        app.support_presets.saved[k].values = Values::of(&app.supports);
        let name = app.support_presets.saved[k].name.clone();
        store(app).map(|()| trf("Updated support preset \"{}\"", &[&name]))
    });
    done(app, r)
}

/// Rename the user's preset `from` to `to`.
pub fn rename(app: &mut App, from: &str, to: &str) -> Result<String, String> {
    ensure_loaded(app);
    let r = mine_named(app, from).and_then(|k| {
        let old = app.support_presets.saved[k].name.clone();
        if let Some(why) = app.support_presets.name_problem(to, Some(&old)) {
            return Err(tr(why).into());
        }
        let to = to.trim().to_string();
        app.support_presets.saved[k].name = to.clone();
        store(app)?;
        if app
            .supports
            .preset_in_use
            .as_deref()
            .is_some_and(|n| n.eq_ignore_ascii_case(&old))
        {
            app.supports.preset_in_use = Some(to.clone());
        }
        rename_in_areas(app, &old, &to);
        Ok(trf("Renamed support preset \"{}\" to \"{}\"", &[&old, &to]))
    });
    done(app, r)
}

/// Painted-area parts that use the user's preset `old` use it as `new`.
fn rename_in_areas(app: &mut App, old: &str, new: &str) {
    use crate::support_tools::AreaStyle;
    for part in &mut app.supports.edit.area_parts {
        if matches!(&part.style, AreaStyle::Mine(n) if n == old) {
            part.style = AreaStyle::Mine(new.to_string());
        }
    }
}

/// Copy preset `from` (built-in or the user's, as saved) as the user's new
/// preset `name`. The copy is used straight away unless the panel's
/// settings differ from the preset in use, which they keep.
pub fn duplicate(app: &mut App, from: &str, name: &str) -> Result<String, String> {
    ensure_loaded(app);
    let Some((from, values)) = app.support_presets.find(from) else {
        return done(app, Err(trf("No support preset \"{}\"", &[&from])));
    };
    if let Some(why) = app.support_presets.name_problem(name, None) {
        return done(app, Err(tr(why).into()));
    }
    let name = name.trim().to_string();
    let keep = modified(app) == Some(true) || app.supports.preset_in_use.is_none();
    app.support_presets.saved.push(Preset {
        name: name.clone(),
        values: values.clone(),
    });
    let r = store(app).map(|()| {
        if keep {
            trf("Copied \"{}\" as \"{}\"", &[&from, &name])
        } else {
            values.put(&mut app.supports);
            app.supports.preset_in_use = Some(name.clone());
            trf(
                "Copied \"{}\" as \"{}\", now in use for new supports",
                &[&from, &name],
            )
        }
    });
    done(app, r)
}

/// A free name for a copy of `from`.
pub fn copy_name(app: &App, from: &str) -> String {
    app.support_presets
        .free_name(&trf("{} copy", &[&from.trim()]))
}

/// Delete the user's preset `name`. Settings that came from it stay, as
/// settings of no preset.
pub fn delete(app: &mut App, name: &str) -> Result<String, String> {
    ensure_loaded(app);
    let r = mine_named(app, name).and_then(|k| {
        let p = app.support_presets.saved.remove(k);
        store(app)?;
        if app
            .supports
            .preset_in_use
            .as_deref()
            .is_some_and(|n| n.eq_ignore_ascii_case(&p.name))
        {
            app.supports.preset_in_use = None;
        }
        Ok(trf("Deleted support preset \"{}\"", &[&p.name]))
    });
    done(app, r)
}

/// Write the user's presets `names` (all of them when empty) to `path`,
/// to share.
pub fn export_to(app: &mut App, names: &[String], path: &Path) -> Result<String, String> {
    ensure_loaded(app);
    let r = (|| {
        let mut out = Vec::new();
        for n in names {
            if builtin_named(n).is_some() {
                return Err(tr(
                    "Built-in presets are in every copy of the app: duplicate one to share it",
                )
                .into());
            }
            let k = mine_named(app, n)?;
            out.push(app.support_presets.saved[k].clone());
        }
        if names.is_empty() {
            out = app.support_presets.saved.clone();
        }
        if out.is_empty() {
            return Err(tr("You have no presets of your own to export").into());
        }
        save(path, &out)?;
        let list = out.iter().map(|p| p.name.as_str()).collect::<Vec<_>>();
        Ok(trf(
            "Exported {} to {}",
            &[&list.join(", "), &path.display()],
        ))
    })();
    done(app, r)
}

/// Add the presets in the file at `path` to the user's; returns the
/// message and the names added.
pub fn import_from(app: &mut App, path: &Path) -> Result<(String, Vec<String>), String> {
    ensure_loaded(app);
    let r = (|| {
        let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let incoming = parse(&text).map_err(|e| format!("{}: {e}", path.display()))?;
        if incoming.is_empty() {
            return Err(tr("The file holds no support presets").to_string());
        }
        let (added, renamed) = merge(&mut app.support_presets.saved, &incoming, tr("imported"));
        store(app)?;
        let mut m = if added.is_empty() {
            tr("You already have these support presets").to_string()
        } else {
            trf("Added support presets: {}", &[&added.join(", ")])
        };
        if renamed > 0 {
            m += &trf(
                "; {} had the name of one of yours and came in under a new name",
                &[&renamed],
            );
        }
        Ok((m, added))
    })();
    let shown = r.as_ref().map(|(m, _)| m.clone()).map_err(Clone::clone);
    let _ = done(app, shown);
    r
}

fn export_dialog(app: &mut App, name: String) {
    let dialog = rfd::AsyncFileDialog::new()
        .set_title(tr("Export support preset"))
        .add_filter(tr("Support presets"), &[EXTENSION])
        .set_file_name(format!("{name}.{EXTENSION}"));
    crate::file_window::ask(
        &mut app.file_window,
        dialog,
        crate::file_window::Pick::Save,
        move |app, _, p| {
            let _ = export_to(app, &[name], &p[0]);
        },
    );
}

fn import_dialog(app: &mut App) {
    let dialog = rfd::AsyncFileDialog::new()
        .set_title(tr("Import support presets"))
        .add_filter(tr("Support presets"), &[EXTENSION]);
    crate::file_window::ask(
        &mut app.file_window,
        dialog,
        crate::file_window::Pick::File,
        |app, _, p| {
            let _ = import_from(app, &p[0]);
        },
    );
}

// ----- remembered between launches and kept in projects ---------------------

/// The panel's support settings and the preset they came from, as the
/// preferences and project files keep them.
pub fn record(s: &SupportUi) -> Value {
    let mut v = Values::of(s).to_json();
    v["name"] = json!(s.preset_in_use);
    v
}

/// Put a [`record`] into the panel. The preset it names is in use again
/// when it is one of this Mac's; otherwise the settings stay, as no
/// preset's, and the note says so.
pub fn take_record(app: &mut App, v: &Value) -> Option<String> {
    ensure_loaded(app);
    let values = match Values::from_json(v) {
        Ok(values) => values,
        Err(e) => return Some(trf("Support settings not read: {}", &[&e])),
    };
    values.put(&mut app.supports);
    let name = v.get("name").and_then(Value::as_str)?;
    match app.support_presets.find(name) {
        Some((name, _)) => {
            app.supports.preset_in_use = Some(name);
            None
        }
        None => {
            app.supports.preset_in_use = None;
            Some(trf(
                "Support preset \"{}\" is not on this Mac; its settings are in use",
                &[&name],
            ))
        }
    }
}

/// Keep the preferences' record of the panel up to date (each frame;
/// cheap while nothing changes).
pub fn remember(app: &mut App) {
    let s = &app.supports;
    let Some((n, v)) = &app.support_presets.remembered else {
        // Nothing to compare with yet: what the panel shows now is where
        // it started.
        app.support_presets.remembered = Some((s.preset_in_use.clone(), Values::of(s)));
        return;
    };
    if *n == s.preset_in_use && v.shown_in(s) {
        return;
    }
    let now = record(s);
    app.support_presets.remembered = Some((s.preset_in_use.clone(), Values::of(s)));
    if app.settings.prefs.supports.as_ref() != Some(&now) {
        app.settings.prefs.supports = Some(now);
        app.settings.mark_prefs();
    }
}

/// Put the remembered support settings into the panel (at start and in a
/// new tab).
pub fn apply_remembered(app: &mut App) {
    if let Some(v) = app.settings.prefs.supports.clone()
        && let Some(note) = take_record(app, &v)
    {
        log::info!("{note}");
    }
    app.support_presets.remembered = Some((
        app.supports.preset_in_use.clone(),
        Values::of(&app.supports),
    ));
}

// ----- the panel -------------------------------------------------------------

/// What the built-in presets are.
const SOURCE: &str = "Built in: Light, Medium and Heavy support shapes; \
     automatic spacing is 3 mm for Medium, 4 mm for Light and 2.5 mm for Heavy";

/// The Support preset box, at the top of the support settings.
pub fn panel(app: &mut App, ui: &mut egui::Ui) {
    ensure_loaded(app);
    theme::section(ui, "Support preset", |ui| {
        choose_row(app, ui);
        state_row(app, ui);
        actions_row(app, ui);
        // Naming or deleting a preset: shown with the whole box.
        crate::settings_search::extra(ui, |ui| form(app, ui));
    });
}

/// The preset name shown, translated when built in.
fn shown_name(name: &str) -> String {
    match builtin_named(name) {
        Some(p) => tr(p.name()).to_string(),
        None => name.to_string(),
    }
}

fn choose_row(app: &mut App, ui: &mut egui::Ui) {
    let current = app.supports.preset_in_use.clone();
    let mut chosen = None;
    theme::field_row(ui, "Preset", |ui, label| {
        let text = current
            .as_deref()
            .map_or_else(|| tr("Custom settings").to_string(), shown_name);
        let r = Select::new("support preset")
            .width(rows::wide_w(ui))
            .selected_text(text)
            .show(ui, |ui| {
                for p in SupportPreset::ALL {
                    let on = current.as_deref() == Some(p.name());
                    let r = crate::menus::option(ui, on, tr(p.name())).on_hover_text(tr(SOURCE));
                    // "Preset Heavy": apart from the Heavy support type.
                    if theme::in_row(r, "Preset", p.name()).clicked() {
                        chosen = Some(p.name().to_string());
                    }
                }
                ui.separator();
                if app.support_presets.saved.is_empty() {
                    ui.label(Text::help(tr("Your presets show here once saved")));
                }
                for p in &app.support_presets.saved {
                    let on = current.as_deref() == Some(p.name.as_str());
                    let r = crate::menus::option(ui, on, &p.name);
                    if theme::in_row(r, "Preset", &p.name).clicked() {
                        chosen = Some(p.name.clone());
                    }
                }
            })
            .response;
        let card = crate::explain::Topic::Words(crate::explain::Words::SupportPreset);
        crate::explain::on_hover(r, card).labelled_by(label);
    });
    if let Some(name) = chosen {
        app.support_presets.form = None;
        let _ = pick(app, &name);
    }
}

/// Whether the settings still are the preset's, with Reset and Update.
fn state_row(app: &mut App, ui: &mut egui::Ui) {
    let builtin = app
        .supports
        .preset_in_use
        .as_deref()
        .is_some_and(|n| builtin_named(n).is_some());
    match modified(app) {
        Some(true) => {
            let mut reset_it = false;
            let mut update_it = false;
            let shows = |name| crate::settings_search::shows(ui, name);
            if !(shows("Reset support settings") || !builtin && shows("Update preset")) {
                return;
            }
            ui.horizontal(|ui| {
                ui.set_min_height(size::ROW_H);
                StatusDot::show(ui, color::preset_changed());
                ui.label(Text::ink(tr("Modified")))
                    .on_hover_text(tr("These settings differ from the preset's"));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if !builtin
                        && Button::new("Update preset")
                            .icon(Icon::Save)
                            .searched()
                            .show(ui)
                            .on_hover_text(tr("Save these settings into the preset"))
                            .clicked()
                    {
                        update_it = true;
                    }
                    if Button::new("Reset support settings")
                        .icon(Icon::ResetView)
                        .searched()
                        .show(ui)
                        .on_hover_text(tr(
                            "Put back the support preset's values. Only these support \
                             settings change: your models stay as they are",
                        ))
                        .clicked()
                    {
                        reset_it = true;
                    }
                });
            });
            if reset_it {
                let _ = reset(app);
            }
            if update_it {
                let _ = update(app);
            }
        }
        // The row keeps its place while the settings match, so it coming
        // to say "Modified" as a field is dragged moves nothing below.
        Some(false) if !crate::settings_search::active(ui) => {
            ui.horizontal(|ui| {
                ui.set_min_height(size::ROW_H);
                StatusDot::show(ui, color::muted());
                ui.label(Text::muted(tr("Same as the preset")));
            });
        }
        Some(false) => {}
        None => rows::note(ui, "These settings are not saved as a preset."),
    }
}

/// What the "Preset actions" menu holds, for the settings search.
const MENU: [&str; 5] = [
    "Duplicate…",
    "Rename…",
    "Delete…",
    "Import presets…",
    "Export preset…",
];

fn actions_row(app: &mut App, ui: &mut egui::Ui) {
    let current = app.supports.preset_in_use.clone();
    let mine = current
        .as_deref()
        .filter(|n| builtin_named(n).is_none() && app.support_presets.mine(n).is_some())
        .map(str::to_string);
    let shows = |name| crate::settings_search::shows(ui, name);
    if !(shows("Save as new preset…") || MENU.iter().any(|n| shows(n))) {
        return;
    }
    // The menu ends where the list and the support type buttons end:
    // beside the Save button, or under it where the panel is narrow.
    let (save, ()) = crate::layout::beside_or_under(
        ui,
        "preset_actions",
        |ui| {
            Button::new("Save as new preset…")
                .icon(Icon::Save)
                .searched()
                .show(ui)
                .on_hover_text(tr(
                    "Save the support shape and automatic settings under a name",
                ))
                .clicked()
        },
        |ui, _| {
            crate::settings_search::menu(ui, "Preset actions", &MENU, |ui| {
                MoreMenu::new("Preset actions")
                    .show(ui, |ui| {
                        let source = current.clone();
                        if Button::new("Duplicate…")
                            .icon(Icon::Duplicate)
                            .enabled(source.is_some())
                            .show(ui)
                            .clicked()
                            && let Some(from) = source
                        {
                            let name = copy_name(app, &shown_name(&from));
                            app.support_presets.form = Some(Form::Duplicate { from, name });
                            app.support_presets.focus = true;
                            ui.close();
                        }
                        let no_mine =
                            tr("Pick one of your presets first: built-in presets stay as they are");
                        if Button::new("Rename…")
                            .enabled(mine.is_some())
                            .show(ui)
                            .on_disabled_hover_text(no_mine)
                            .clicked()
                            && let Some(from) = mine.clone()
                        {
                            app.support_presets.form = Some(Form::Rename {
                                name: from.clone(),
                                from,
                            });
                            app.support_presets.focus = true;
                            ui.close();
                        }
                        if Button::new("Delete…")
                            .icon(Icon::Delete)
                            .enabled(mine.is_some())
                            .show(ui)
                            .on_disabled_hover_text(no_mine)
                            .clicked()
                            && let Some(name) = mine.clone()
                        {
                            app.support_presets.form = Some(Form::Delete(name));
                            ui.close();
                        }
                        ui.separator();
                        if Button::new("Import presets…")
                            .icon(Icon::Import)
                            .show(ui)
                            .on_hover_text(tr("Add the presets in a file a friend sent"))
                            .clicked()
                        {
                            ui.close();
                            import_dialog(app);
                        }
                        if Button::new("Export preset…")
                            .icon(Icon::Export)
                            .enabled(mine.is_some())
                            .show(ui)
                            .on_hover_text(tr("Write this preset to a file to share it"))
                            .on_disabled_hover_text(no_mine)
                            .clicked()
                            && let Some(name) = mine.clone()
                        {
                            ui.close();
                            export_dialog(app, name);
                        }
                    })
                    .response
            });
        },
    );
    if save {
        let base = current
            .as_deref()
            .map_or_else(|| tr("My supports").to_string(), shown_name);
        let name = if current.is_some() {
            copy_name(app, &base)
        } else {
            app.support_presets.free_name(&base)
        };
        app.support_presets.form = Some(Form::SaveNew(name));
        app.support_presets.focus = true;
    }
}

/// The name being typed, or the deletion waiting for a yes.
fn form(app: &mut App, ui: &mut egui::Ui) {
    let Some(mut f) = app.support_presets.form.clone() else {
        return;
    };
    let mut close = false;
    if let Form::Delete(name) = &f {
        rows::note(
            ui,
            &trf("Delete the preset \"{}\"? This cannot be undone.", &[name]),
        );
        ui.horizontal(|ui| {
            if Button::new("Delete preset")
                .icon(Icon::Delete)
                .show(ui)
                .clicked()
            {
                let _ = delete(app, name);
                close = true;
            }
            if Button::new("Cancel").show(ui).clicked() {
                close = true;
            }
        });
    } else {
        let (name, verb, except) = match &mut f {
            Form::SaveNew(name) => (name, "Save preset", None),
            Form::Duplicate { name, .. } => (name, "Save copy", None),
            Form::Rename { from, name } => (name, "Rename preset", Some(from.clone())),
            Form::Delete(_) => unreachable!("handled above"),
        };
        let problem = app.support_presets.name_problem(name, except.as_deref());
        let focus = std::mem::take(&mut app.support_presets.focus);
        let mut go = false;
        theme::field_row(ui, "Preset name", |ui, label| {
            let r = TextField::new(name)
                .hint("Name")
                .size([rows::wide_w(ui), size::ROW_H])
                .show(ui)
                .labelled_by(label);
            if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                go = problem.is_none();
            }
            if focus {
                r.request_focus();
            }
        });
        if let Some(why) = problem {
            rows::note(ui, why);
        }
        ui.horizontal(|ui| {
            if Button::new(verb)
                .icon(Icon::Save)
                .enabled(problem.is_none())
                .show(ui)
                .clicked()
            {
                go = true;
            }
            if Button::new("Cancel").show(ui).clicked() {
                close = true;
            }
        });
        if go {
            let name = name.clone();
            let r = match &f {
                Form::SaveNew(_) => save_new(app, &name),
                Form::Duplicate { from, .. } => duplicate(app, from, &name),
                Form::Rename { from, .. } => rename(app, from, &name),
                Form::Delete(_) => unreachable!("handled above"),
            };
            close = r.is_ok();
        }
    }
    if close {
        app.support_presets.form = None;
    } else if app.support_presets.form.is_some() {
        app.support_presets.form = Some(f);
    }
}

// ----- presets saved before they kept every setting -------------------------

/// A preset as saved before presets kept every setting (a fixed list).
#[derive(Debug, Clone, Deserialize)]
struct Legacy {
    base: String,
    settings: SupportSettings,
    spacing_mm: f64,
    overhang_angle_deg: f64,
    islands: bool,
    branches: bool,
    #[serde(default)]
    route_around: bool,
    #[serde(default = "default_lean")]
    max_lean_deg: f64,
    #[serde(default)]
    snap_grid: bool,
    #[serde(default = "default_grid")]
    grid_mm: f64,
    #[serde(default)]
    reinforce: bool,
    #[serde(default)]
    brace_tall: bool,
    #[serde(default = "default_brace")]
    brace_above_mm: f64,
    #[serde(default)]
    by_load: Option<LegacyLoad>,
    #[serde(default)]
    secondary: Option<LegacySecondary>,
    #[serde(default)]
    steadying: Option<LegacySteadying>,
}

#[derive(Debug, Clone, Deserialize)]
struct LegacySecondary {
    sizes: [(bool, f64, f64, f64); 3],
    max_slope_deg: f64,
}

#[derive(Debug, Clone, Deserialize)]
struct LegacySteadying {
    spacing_mm: f64,
    min_area_mm2: f64,
    max_slope_deg: f64,
}

#[derive(Debug, Clone, Deserialize)]
struct LegacyLoad {
    presets: [String; 3],
    island_mm2: [f64; 2],
    load_mm3: [f64; 2],
}

fn default_brace() -> f64 {
    20.0
}

fn default_grid() -> f64 {
    5.0
}

fn default_lean() -> f64 {
    rs_supports::DEFAULT_MAX_LEAN_DEG
}

impl Legacy {
    fn values(self) -> Values {
        let kind = builtin_named(&self.base).unwrap_or(SupportPreset::Medium);
        let mut v = Values::builtin(kind);
        v.shape = self.settings;
        let a = &mut v.auto;
        a.spacing_mm = self.spacing_mm;
        a.overhang_angle_deg = self.overhang_angle_deg;
        a.islands = self.islands;
        a.branches = self.branches;
        a.route_around = self.route_around;
        a.max_lean_deg = self.max_lean_deg;
        a.snap_grid = self.snap_grid;
        a.grid_mm = self.grid_mm;
        a.reinforce = self.reinforce;
        a.brace_tall = self.brace_tall;
        a.brace_above_mm = self.brace_above_mm;
        a.by_load = self.by_load.is_some();
        if let Some(l) = self.by_load {
            for (k, name) in l.presets.iter().enumerate() {
                if let Some(b) = builtin_named(name) {
                    a.load_presets[k] = b;
                }
            }
            a.island_mm2 = l.island_mm2;
            a.load_mm3 = l.load_mm3;
        }
        a.secondary = self.secondary.is_some();
        if let Some(sec) = self.secondary {
            a.secondary_opts.sizes =
                sec.sizes
                    .map(|(on, height_mm, min_volume_mm3, spacing_mm)| {
                        rs_supports::SecondarySize {
                            on,
                            height_mm,
                            min_volume_mm3,
                            spacing_mm,
                        }
                    });
            a.secondary_opts.max_slope_deg = sec.max_slope_deg;
        }
        a.steadying = self.steadying.is_some();
        if let Some(st) = self.steadying {
            a.steadying_opts.spacing_mm = st.spacing_mm;
            a.steadying_opts.min_area_mm2 = st.min_area_mm2;
            a.steadying_opts.max_slope_deg = st.max_slope_deg;
        }
        v
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("rs-presets-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn minis() -> Preset {
        let mut values = Values::builtin(SupportPreset::Light);
        values.auto.spacing_mm = 2.5;
        values.auto.route_around = false;
        Preset {
            name: "Minis".into(),
            values,
        }
    }

    #[test]
    fn presets_round_trip() {
        let dir = scratch("round-trip");
        let file = dir.join(FILE);
        assert_eq!(load(&file).unwrap(), Vec::new());
        let p = minis();
        save(&file, std::slice::from_ref(&p)).unwrap();
        assert_eq!(load(&file).unwrap(), vec![p]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A preset saved before a setting existed takes that setting from
    /// its type; one from a later version with settings this one does not
    /// know still reads.
    #[test]
    fn missing_and_unknown_settings() {
        let p = minis();
        let mut v = serde_json::to_value(&p).unwrap();
        v["auto"].as_object_mut().unwrap().remove("brace_above_mm");
        v["auto"]["some_later_setting"] = json!(3);
        let back: Preset = serde_json::from_value(v).unwrap();
        assert_eq!(back, p);
        // The light type's own value, not the medium one's.
        let mut v = serde_json::to_value(&p).unwrap();
        v["auto"].as_object_mut().unwrap().remove("spacing_mm");
        let back: Preset = serde_json::from_value(v).unwrap();
        assert_eq!(
            back.values.auto.spacing_mm,
            AutoUi::for_preset(SupportPreset::Light).spacing_mm
        );
        // Saved before the placement limits existed: both off.
        let mut v = serde_json::to_value(&p).unwrap();
        v["auto"]["plate_only"] = json!(true);
        v["auto"]["painted_only"] = json!(true);
        let on: Preset = serde_json::from_value(v.clone()).unwrap();
        assert!(on.values.auto.plate_only && on.values.auto.painted_only);
        for key in ["plate_only", "painted_only"] {
            v["auto"].as_object_mut().unwrap().remove(key);
        }
        let before: Preset = serde_json::from_value(v).unwrap();
        assert!(!before.values.auto.plate_only && !before.values.auto.painted_only);
    }

    /// A presets file written by the earlier version (a bare list of the
    /// old fixed fields) still loads.
    #[test]
    fn old_presets_load() {
        let old = json!([{
            "name": "Old", "base": "Heavy",
            "settings": SupportPreset::Heavy.settings(),
            "spacing_mm": 2.0, "overhang_angle_deg": 40.0,
            "islands": true, "branches": false,
        }]);
        let got = parse(&old.to_string()).unwrap();
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].name, "Old");
        let v = &got[0].values;
        assert_eq!(v.kind, SupportPreset::Heavy);
        assert_eq!(v.auto.spacing_mm, 2.0);
        assert_eq!(v.auto.overhang_angle_deg, 40.0);
        assert!(!v.auto.branches);
    }

    #[test]
    fn names_and_merging() {
        let lib = Library {
            saved: vec![minis()],
            ..Default::default()
        };
        assert!(lib.name_problem("  ", None).is_some());
        assert!(lib.name_problem("medium", None).is_some());
        assert!(lib.name_problem("MINIS", None).is_some());
        assert!(lib.name_problem("minis", Some("Minis")).is_none());
        assert!(lib.name_problem("Big", None).is_none());
        assert_eq!(lib.free_name("Minis"), "Minis 2");

        let mut into = vec![minis()];
        let mut other = minis();
        other.values.auto.spacing_mm = 9.0;
        let (added, renamed) = merge(&mut into, &[minis(), other], "imported");
        assert_eq!(added, vec!["Minis (imported)".to_string()]);
        assert_eq!((into.len(), renamed), (2, 1));
    }

    #[test]
    fn not_a_presets_file() {
        assert!(parse(r#"{"format":"offgrid-slicer-project"}"#).is_err());
        assert!(parse("nonsense").is_err());
    }
}
