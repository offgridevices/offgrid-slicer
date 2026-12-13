//! Keyboard shortcuts one can change: each action has a default key, and
//! the Keyboard shortcuts window (Help menu, Preferences) sets another,
//! remembered in the preferences. Keys tied to a place (arrows for layers,
//! number keys for views, Copy and Paste, Delete, Esc) stay as they are.

use crate::i18n::tr;
use std::collections::BTreeMap;

use eframe::egui::{self, Key, Modifiers};

use crate::app::App;
use crate::theme;
use crate::ui_kit::tokens::size;
use crate::ui_kit::tokens::space;
use crate::ui_kit::{Button, Keycap, Text};

/// What a shortcut does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Action {
    NewProject,
    NewTab,
    CloseTab,
    Import,
    Save,
    SaveAs,
    SaveLite,
    ExportSlices,
    ExportModels,
    ExportAsLoaded,
    GoToPreview,
    Undo,
    Redo,
    SelectAll,
    SelectPlate,
    Deselect,
    Duplicate,
    DuplicateInPlace,
    Move,
    Rotate,
    Scale,
    Mirror,
    Arrange,
    PrepareAll,
    FitView,
    FitAllPlates,
    NextPlate,
    PreviousPlate,
    MoveToNextPlate,
    Hide,
    ShowSupports,
    Skeleton,
    HidePanels,
    Sidebar,
    AutoOrient,
    AutoSupport,
    Vertical,
    Pillar,
    Straight,
    Recalculate,
    Light,
    Medium,
    Heavy,
    Preset1,
    Preset2,
    Preset3,
    Brace,
    Branch,
    Tag,
    Rename,
    EditShape,
    ResinSettings,
}

/// A key with the modifiers held for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Combo {
    /// Cmd on a Mac (Ctrl elsewhere).
    pub cmd: bool,
    /// Control on a Mac.
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub key: Key,
}

const fn k(key: Key) -> Combo {
    Combo {
        cmd: false,
        ctrl: false,
        alt: false,
        shift: false,
        key,
    }
}
const fn cmd(key: Key) -> Combo {
    Combo {
        cmd: true,
        ..k(key)
    }
}
const fn cmd_shift(key: Key) -> Combo {
    Combo {
        shift: true,
        ..cmd(key)
    }
}
const fn cmd_alt(key: Key) -> Combo {
    Combo {
        alt: true,
        ..cmd(key)
    }
}
const fn alt(key: Key) -> Combo {
    Combo {
        alt: true,
        ..k(key)
    }
}
const fn alt_shift(key: Key) -> Combo {
    Combo {
        shift: true,
        ..alt(key)
    }
}
const fn shift(key: Key) -> Combo {
    Combo {
        shift: true,
        ..k(key)
    }
}

/// Every action: its name in the preferences, what it is called, and its
/// key until changed.
pub const ACTIONS: &[(Action, &str, &str, Combo)] = &[
    (Action::NewProject, "new", "New project", cmd(Key::N)),
    (Action::NewTab, "new_tab", "New tab", cmd(Key::T)),
    (Action::CloseTab, "close_tab", "Close tab", cmd(Key::W)),
    (Action::Import, "import", "Import or open", cmd(Key::I)),
    (Action::Save, "save", "Save project", cmd(Key::S)),
    (
        Action::SaveAs,
        "save_as",
        "Save project as",
        cmd_shift(Key::S),
    ),
    (
        Action::SaveLite,
        "save_lite",
        "Save lite project",
        cmd_alt(Key::S),
    ),
    (Action::ExportSlices, "export", "Export slices", cmd(Key::E)),
    (
        Action::ExportModels,
        "export_models",
        "Export the selected models",
        cmd_shift(Key::E),
    ),
    (
        Action::ExportAsLoaded,
        "export_loaded",
        "Export them as loaded, without supports",
        Combo {
            alt: true,
            ..cmd(Key::E)
        },
    ),
    (
        Action::GoToPreview,
        "to_export",
        "Go to Preview",
        cmd(Key::P),
    ),
    (Action::Undo, "undo", "Undo", cmd(Key::Z)),
    (Action::Redo, "redo", "Redo", cmd_shift(Key::Z)),
    (Action::SelectAll, "select_all", "Select all", cmd(Key::A)),
    (
        Action::SelectPlate,
        "select_plate",
        "Select all on the plate",
        cmd_shift(Key::A),
    ),
    (Action::Deselect, "deselect", "Deselect", cmd(Key::D)),
    (
        Action::Duplicate,
        "duplicate",
        "Duplicate beside",
        alt(Key::D),
    ),
    (
        Action::DuplicateInPlace,
        "duplicate_in_place",
        "Duplicate in place",
        alt_shift(Key::D),
    ),
    (Action::Move, "move", "Move tool", k(Key::T)),
    (Action::Rotate, "rotate", "Rotate tool", k(Key::R)),
    (Action::Scale, "scale", "Scale tool", k(Key::S)),
    (
        Action::Mirror,
        "mirror",
        "Mirror tool (then X, Y or Z)",
        k(Key::M),
    ),
    (Action::Arrange, "arrange", "Arrange the plate", k(Key::A)),
    (
        Action::PrepareAll,
        "prepare_all",
        "Prepare everything from scratch with the recommended settings, then slice",
        k(Key::P),
    ),
    (Action::FitView, "fit", "Fit the view", k(Key::F)),
    (
        Action::FitAllPlates,
        "fit_all_plates",
        "Fit all plates in the view",
        shift(Key::F),
    ),
    (
        Action::NextPlate,
        "next_plate",
        "Next plate",
        k(Key::CloseBracket),
    ),
    (
        Action::PreviousPlate,
        "previous_plate",
        "Previous plate",
        k(Key::OpenBracket),
    ),
    (
        Action::MoveToNextPlate,
        "move_to_next_plate",
        "Move the selection to the next plate (or a new one)",
        shift(Key::N),
    ),
    (
        Action::Hide,
        "hide",
        "Hide or show the selection",
        k(Key::V),
    ),
    (
        Action::ShowSupports,
        "show_supports",
        "Hide or show supports",
        shift(Key::V),
    ),
    (Action::Skeleton, "skeleton", "Skeleton view", k(Key::Space)),
    (
        Action::HidePanels,
        "hide_panels",
        "Hide or show the panels",
        // Not Shift+Tab, which moves the keyboard back a control, nor
        // Option+Cmd+S, save lite: the key Mac apps
        // show and hide their sidebar with.
        Combo {
            ctrl: true,
            ..cmd(Key::S)
        },
    ),
    (
        Action::Sidebar,
        "sidebar",
        "Open or close the sidebar",
        // [ and ] go through the plates; Ctrl+Cmd+S hides both panels.
        cmd(Key::Backslash),
    ),
    (
        Action::AutoOrient,
        "auto_orient",
        "Auto-orient",
        alt_shift(Key::O),
    ),
    (
        Action::AutoSupport,
        "auto_support",
        "Automatic supports",
        alt_shift(Key::S),
    ),
    (
        Action::Vertical,
        "vertical",
        "Selected supports: vertical",
        alt(Key::V),
    ),
    (
        Action::Pillar,
        "pillar",
        "Selected supports: pillar",
        alt(Key::P),
    ),
    (
        Action::Straight,
        "straight",
        "Selected supports: straight",
        alt(Key::S),
    ),
    (
        Action::Recalculate,
        "recalculate",
        "Selected supports: recalculate",
        alt(Key::R),
    ),
    (
        Action::Light,
        "light",
        "Selected supports: light",
        cmd(Key::Num1),
    ),
    (
        Action::Medium,
        "medium",
        "Selected supports: medium",
        cmd(Key::Num2),
    ),
    (
        Action::Heavy,
        "heavy",
        "Selected supports: heavy",
        cmd(Key::Num3),
    ),
    (
        Action::Preset1,
        "preset_1",
        "Selected supports: first saved preset",
        cmd(Key::Num4),
    ),
    (
        Action::Preset2,
        "preset_2",
        "Selected supports: second saved preset",
        cmd(Key::Num5),
    ),
    (
        Action::Preset3,
        "preset_3",
        "Selected supports: third saved preset",
        cmd(Key::Num6),
    ),
    (Action::Brace, "brace", "Brace supports", alt(Key::B)),
    (
        Action::Branch,
        "branch",
        "Branch the selected supports off taller ones",
        alt_shift(Key::P),
    ),
    (Action::Tag, "tag", "Tag the selected supports", alt(Key::T)),
    (
        Action::Rename,
        "rename",
        "Rename the selected model",
        k(Key::F2),
    ),
    (
        Action::EditShape,
        "edit_shape",
        "Edit the selected shape or text",
        shift(Key::F2),
    ),
    (
        Action::ResinSettings,
        "resin_settings",
        "Resin settings",
        cmd(Key::R),
    ),
];

/// Keys that do the same thing whatever the settings say.
pub const FIXED: &[(&str, &str)] = &[
    (
        "Tab",
        "Switch between Prepare and Preview (in a field, the next field)",
    ),
    ("Cmd+O", "Open (as well as the import key)"),
    (
        "Control+Tab · Control+Shift+Tab",
        "Next tab · previous tab (also Cmd+Shift+] and [)",
    ),
    ("Control+1-8 · Control+9", "That tab · the last tab"),
    ("Cmd+C / X / V", "Copy, cut, paste"),
    ("Delete", "Delete the selection"),
    ("Esc", "Deselect supports, stop the tool"),
    ("M, then X / Y / Z", "Mirror the selection across that axis"),
    (
        "Option+click · Control+Option+click",
        "Adding supports: on the nearest support · mini",
    ),
    (
        "PgDn / PgUp · Home",
        "Section view down, up · off (Shift: 5 mm)",
    ),
    ("Option+PgDn / PgUp", "Section view's bottom cut down, up"),
    (
        "1-6 · Cmd+= / Cmd+-",
        "Top, bottom, front, back, left, right · zoom",
    ),
    (
        "Option+H · 0 · 9",
        "Home view · orthographic on or off · upside down or not",
    ),
    (
        "Shift+Left / Right · Option+Up / Down",
        "Turn the camera around · over",
    ),
    ("Cmd+Arrows", "Slide the view"),
    ("Option+1-4 · Cmd+Option+1-4", "Saved view · save the view"),
    ("Up / Down (Shift: 5)", "Next, previous layer"),
    (
        "PgUp / PgDn (Shift: 50) · Home / End",
        "Preview: 10 layers up, down · last, first layer",
    ),
    ("Cmd+L", "Go to a layer"),
    ("Cmd+F", "Search the settings"),
    ("Cmd+,", "Print settings"),
];

/// What `c` always does, when it is one of the [`FIXED`] keys: those are
/// handled after the changeable shortcuts, so a shortcut given one would
/// take it away from what it always does.
pub fn fixed_use(c: Combo) -> Option<&'static str> {
    let plain = !c.cmd && !c.ctrl && !c.alt;
    let cmd_only = c.cmd && !c.ctrl && !c.alt && !c.shift;
    let what = match c.key {
        // Pressed with any modifiers.
        Key::Delete | Key::Backspace => "Delete the selection",
        Key::Escape => "Deselect supports, stop the tool",
        Key::Tab if plain && !c.shift => {
            "Switch between Prepare and Preview (in a field, the next field)"
        }
        Key::PageUp | Key::PageDown | Key::Home if c.alt && !c.cmd && !c.ctrl => {
            "Section view's bottom cut down, up"
        }
        Key::PageUp | Key::PageDown | Key::Home => "Section view down, up · off (Shift: 5 mm)",
        Key::End => "Preview: 10 layers up, down · last, first layer",
        Key::ArrowUp | Key::ArrowDown if c.alt && !c.cmd && !c.ctrl && !c.shift => {
            "Turn the camera around · over"
        }
        Key::ArrowUp | Key::ArrowDown if cmd_only => "Slide the view",
        Key::ArrowUp | Key::ArrowDown => "Next, previous layer",
        Key::ArrowLeft | Key::ArrowRight if plain && c.shift => "Turn the camera around · over",
        Key::ArrowLeft | Key::ArrowRight if cmd_only => "Slide the view",
        Key::O if cmd_only => "Open (as well as the import key)",
        Key::C | Key::X | Key::V if cmd_only => "Copy, cut, paste",
        Key::L if cmd_only => "Go to a layer",
        Key::F if cmd_only => "Search the settings",
        Key::Comma if cmd_only => "Print settings",
        Key::Equals | Key::Plus | Key::Minus if c.cmd && !c.ctrl && !c.alt => {
            "Top, bottom, front, back, left, right · zoom"
        }
        Key::X | Key::Y | Key::Z if plain && !c.shift => "Mirror the selection across that axis",
        Key::Num1 | Key::Num2 | Key::Num3 | Key::Num4 | Key::Num5 | Key::Num6
            if plain && !c.shift =>
        {
            "Top, bottom, front, back, left, right · zoom"
        }
        Key::Num0 | Key::Num9 if plain && !c.shift => {
            "Home view · orthographic on or off · upside down or not"
        }
        Key::Num7 if plain && !c.shift => "Turn around: look from the opposite side",
        Key::Num1 | Key::Num2 | Key::Num3 | Key::Num4 if c.alt && !c.ctrl && !c.shift => {
            "Saved view · save the view"
        }
        Key::H if c.alt && !c.cmd && !c.ctrl && !c.shift => {
            "Home view · orthographic on or off · upside down or not"
        }
        _ => return None,
    };
    Some(what)
}

impl Combo {
    fn of(m: Modifiers, key: Key) -> Self {
        Self {
            cmd: m.command,
            // Elsewhere Cmd is Ctrl, and both are set for it; on a Mac
            // Control is a key of its own.
            ctrl: m.ctrl && (m.mac_cmd || !m.command),
            alt: m.alt,
            shift: m.shift,
            key,
        }
    }

    /// As shown and saved: "Shift+Cmd+Z", "Option+D", "T".
    pub fn text(self) -> String {
        let mut s = String::new();
        for (on, name) in [
            (self.ctrl, "Ctrl+"),
            (self.alt, "Option+"),
            (self.shift, "Shift+"),
            (self.cmd, "Cmd+"),
        ] {
            if on {
                s.push_str(name);
            }
        }
        s.push_str(self.key.name());
        s
    }

    /// Read back what [`Self::text`] wrote.
    pub fn parse(text: &str) -> Option<Self> {
        let mut c = k(Key::A);
        let mut parts: Vec<&str> = text.split('+').collect();
        // "Cmd++" ends in an empty part: the plus key.
        let key = match parts.pop()? {
            "" if text.ends_with("++") => {
                parts.pop();
                "Plus"
            }
            name => name,
        };
        c.key = Key::from_name(key)?;
        for p in parts {
            match p {
                "Ctrl" => c.ctrl = true,
                "Option" => c.alt = true,
                "Shift" => c.shift = true,
                "Cmd" => c.cmd = true,
                _ => return None,
            }
        }
        Some(c)
    }
}

/// The key `action` has now (`None`: none).
pub fn binding(keys: &BTreeMap<String, String>, action: Action) -> Option<Combo> {
    let (_, id, _, default) = ACTIONS.iter().find(|a| a.0 == action)?;
    match keys.get(*id) {
        // A fixed key stored before such keys were refused does nothing
        // here: it keeps doing what it always does.
        Some(t) => Combo::parse(t).filter(|c| fixed_use(*c).is_none()),
        None => Some(*default),
    }
}

/// A tooltip: `text`, then the key `action` has now in a key cap
/// ([`crate::ui_kit::Keycap::after`]); read as "Pack every model on the plate
/// (A)", or just `text` when it has none.
pub fn with_key(keys: &BTreeMap<String, String>, text: &str, action: Action) -> egui::WidgetText {
    Keycap::after(text, &key_text(keys, action))
}

/// A key's words ("Shift+Cmd+Z", "Option+PgDn") in the Mac's key
/// symbols (Shift, Command and Z as the Mac's menus draw them), modifiers in the Mac's order (⌃⌥⇧⌘); words
/// that are not one key ("Cmd+C / X / V") come back as they are. Only to
/// show: agents and screen readers keep the words.
pub fn symbols(text: &str) -> String {
    let mut parts: Vec<&str> = text.split('+').collect();
    // "Cmd++" ends in an empty part: the plus key.
    let key = match parts.pop() {
        Some("") if text.ends_with("++") => {
            parts.pop();
            "+"
        }
        Some(name) => name,
        None => return text.to_owned(),
    };
    if key.is_empty() || key.contains(' ') {
        return text.to_owned();
    }
    let mut mods = [false; 4];
    for p in parts {
        let at = match p {
            "Ctrl" => 0,
            "Option" => 1,
            "Shift" => 2,
            "Cmd" => 3,
            _ => return text.to_owned(),
        };
        mods[at] = true;
    }
    // The Mac's key symbols, shown only where the fonts have them
    // (`theme::key_label`).
    let mut s: String = ['\u{2303}', '\u{2325}', '\u{21E7}', '\u{2318}']
        .into_iter()
        .zip(mods)
        .filter_map(|(m, on)| on.then_some(m))
        .collect();
    // egui's names of the keys, as `Combo::text` writes them, and the
    // menus' own "PgDn".
    let named = if key == "PgDn" {
        Some(Key::PageDown)
    } else {
        Key::from_name(key)
    };
    let symbol = match named {
        Some(Key::Delete | Key::Backspace) => Some('\u{232B}'),
        Some(Key::Escape) => Some('\u{238B}'),
        Some(Key::Enter) => Some('\u{21A9}'),
        Some(Key::Tab) => Some('\u{21E5}'),
        Some(Key::ArrowLeft) => Some('\u{2190}'),
        Some(Key::ArrowRight) => Some('\u{2192}'),
        Some(Key::ArrowUp) => Some('\u{2191}'),
        Some(Key::ArrowDown) => Some('\u{2193}'),
        Some(Key::PageUp) => Some('\u{21DE}'),
        Some(Key::PageDown) => Some('\u{21DF}'),
        Some(Key::Home) => Some('\u{2196}'),
        Some(Key::End) => Some('\u{2198}'),
        Some(Key::Plus) => Some('+'),
        Some(Key::Backslash) => Some('\\'),
        Some(Key::OpenBracket) => Some('['),
        Some(Key::CloseBracket) => Some(']'),
        _ => None,
    };
    match symbol {
        Some(c) => s.push(c),
        None => s.push_str(key),
    }
    s
}

/// The key `action` has now, as a menu shows it beside the item.
pub fn key_text(keys: &BTreeMap<String, String>, action: Action) -> String {
    binding(keys, action).map_or_else(String::new, Combo::text)
}

/// Take this frame's key presses that are shortcuts, in order. Their key
/// events are used up, so nothing else acts on them too. Space and Enter
/// press the control Tab moved the keyboard to instead.
pub fn take(ctx: &egui::Context, keys: &BTreeMap<String, String>) -> Vec<Action> {
    let on_control = crate::theme::ring_on(ctx).is_some();
    // While something is dragged (a model, a grip, a number), a key
    // without Cmd, Control or Option stays out of the way: no tool or view
    // changes under the pointer.
    let dragging = ctx.dragged_id().is_some();
    let bound: Vec<(Action, Combo)> = ACTIONS
        .iter()
        .filter_map(|a| binding(keys, a.0).map(|c| (a.0, c)))
        .filter(|(_, c)| !(on_control && (*c == k(Key::Space) || *c == k(Key::Enter))))
        .filter(|(_, c)| !(dragging && !c.cmd && !c.ctrl && !c.alt))
        .collect();
    let mut out = Vec::new();
    ctx.input_mut(|i| {
        i.events.retain(|e| {
            let egui::Event::Key {
                key,
                pressed: true,
                modifiers,
                ..
            } = e
            else {
                return true;
            };
            let c = Combo::of(*modifiers, *key);
            match bound.iter().find(|b| b.1 == c) {
                Some((a, _)) => {
                    out.push(*a);
                    false
                }
                // Ctrl+Y redoes too, as on Windows (Ctrl reads as Cmd
                // there), unless it was given to something else.
                None if c == cmd(Key::Y) => {
                    out.push(Action::Redo);
                    false
                }
                None => true,
            }
        });
    });
    out
}

/// The Keyboard shortcuts window, and the new key being waited for.
#[derive(Default)]
pub struct KeymapUi {
    pub open: bool,
    /// Waiting for the keys to give this action.
    pub capture: Option<Action>,
}

/// While a new key is awaited: take the next key press for it. Returns
/// whether it is waiting (other shortcuts then do nothing).
pub fn capture(app: &mut App, ctx: &egui::Context) -> bool {
    let Some(action) = app.keymap.capture else {
        return false;
    };
    let pressed = ctx.input_mut(|i| {
        let found = i.events.iter().find_map(|e| match e {
            egui::Event::Key {
                key,
                pressed: true,
                modifiers,
                ..
            } => Some(Combo::of(*modifiers, *key)),
            _ => None,
        });
        if found.is_some() {
            i.events
                .retain(|e| !matches!(e, egui::Event::Key { .. } | egui::Event::Text(_)));
        }
        found
    });
    if let Some(c) = pressed {
        app.keymap.capture = None;
        if c != k(Key::Escape) {
            app.message = Some((
                set(&mut app.settings.prefs.shortcuts, action, Some(c)),
                false,
            ));
            app.settings.mark_prefs();
        }
    }
    true
}

fn name_of(action: Action) -> &'static str {
    ACTIONS.iter().find(|a| a.0 == action).map_or("", |a| a.2)
}

/// Give `action` the key `c` (or none); an action that had it loses it.
/// Says what happened. A key that always does something else
/// ([`fixed_use`]) is not given.
pub fn set(keys: &mut BTreeMap<String, String>, action: Action, c: Option<Combo>) -> String {
    let id = |a: Action| ACTIONS.iter().find(|x| x.0 == a).map_or("", |x| x.1);
    let mut note = String::new();
    if let Some(c) = c {
        if let Some(what) = fixed_use(c) {
            return crate::i18n::trf(
                "{} always does this: {}. Choose other keys.",
                &[&c.text(), &tr(what)],
            );
        }
        for &(other, other_id, other_name, _) in ACTIONS {
            if other != action && binding(keys, other) == Some(c) {
                keys.insert(other_id.to_owned(), String::new());
                note = crate::i18n::trf("; {} has no key now", &[&tr(other_name)]);
            }
        }
    }
    let default = ACTIONS.iter().find(|x| x.0 == action).map(|x| x.3);
    if c == default {
        keys.remove(id(action));
    } else {
        keys.insert(
            id(action).to_owned(),
            c.map_or_else(String::new, Combo::text),
        );
    }
    match c {
        Some(c) => format!("{}: {}{note}", tr(name_of(action)), c.text()),
        None => crate::i18n::trf("{} has no key now", &[&tr(name_of(action))]),
    }
}

/// The Keyboard shortcuts window (Help menu and Preferences).
pub fn window(app: &mut App, ctx: &egui::Context) {
    if !app.keymap.open {
        return;
    }
    let mut open = true;
    egui::Window::new(tr("Keyboard shortcuts"))
        .open(&mut open)
        .collapsible(false)
        .default_pos(crate::layout::WINDOW_POS)
        .default_width(440.0)
        .default_height(520.0)
        .show(ctx, |ui| {
            ui.label(Text::help(tr(
                "Click a key to change it, then press the new keys (Esc: keep it).",
            )));
            egui::ScrollArea::vertical()
                .id_salt("keymap")
                .max_height(440.0)
                .show(ui, |ui| {
                    theme::form(egui::Grid::new("keymap grid"))
                        .num_columns(3)
                        // The clear buttons' column hugs them.
                        .min_col_width(0.0)
                        .striped(true)
                        .show(ui, |ui| {
                            for &(action, _, name, _) in ACTIONS {
                                ui.label(Text::muted(tr(name)));
                                let waiting = app.keymap.capture == Some(action);
                                let text = if waiting {
                                    crate::i18n::tr("Press keys…").to_string()
                                } else {
                                    binding(&app.settings.prefs.shortcuts, action)
                                        .map_or_else(|| tr("none").to_string(), Combo::text)
                                };
                                let r = Button::words(text)
                                    .selected(waiting)
                                    .min_width(size::LABEL_W)
                                    .show(ui);
                                if r.clicked() {
                                    // Space or Enter would press the button
                                    // again instead of being the new key.
                                    r.surrender_focus();
                                    app.keymap.capture = Some(action);
                                }
                                let clear = Button::words("×").show(ui).accessible_name(format!(
                                    "{}: {}",
                                    tr(name),
                                    tr("No key for this")
                                ));
                                if clear.on_hover_text(tr("No key for this")).clicked() {
                                    app.message = Some((
                                        set(&mut app.settings.prefs.shortcuts, action, None),
                                        false,
                                    ));
                                    app.settings.mark_prefs();
                                }
                                ui.end_row();
                            }
                        });
                    ui.add_space(space::SECTION_GAP);
                    theme::section(ui, "Always", |ui| {
                        for (keys, what) in FIXED {
                            ui.horizontal(|ui| {
                                Keycap::show(ui, keys);
                                ui.label(tr(what));
                            });
                        }
                    });
                });
            if !app.settings.prefs.shortcuts.is_empty()
                && Button::new("Reset all to the usual keys")
                    .show(ui)
                    .clicked()
            {
                app.settings.prefs.shortcuts.clear();
                app.settings.mark_prefs();
            }
        });
    if !open {
        app.keymap.open = false;
        app.keymap.capture = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn combos_read_back_as_written_and_ids_are_unique() {
        for &(_, id, _, c) in ACTIONS {
            assert_eq!(Combo::parse(&c.text()), Some(c), "{id}");
            assert_eq!(ACTIONS.iter().filter(|a| a.1 == id).count(), 1, "{id}");
            assert_eq!(
                ACTIONS.iter().filter(|a| a.3 == c).count(),
                1,
                "{id} shares a key"
            );
        }
        assert_eq!(cmd_shift(Key::Z).text(), "Shift+Cmd+Z");
        assert_eq!(Combo::parse("Cmd++"), Some(cmd(Key::Plus)));
        assert_eq!(Combo::parse("Hyper+Z"), None);
        assert_eq!(Combo::parse(""), None);
    }

    /// On a Mac Control and Cmd are two keys; elsewhere Cmd is Ctrl.
    #[test]
    fn control_is_its_own_key_on_a_mac() {
        let mac = Modifiers::CTRL | Modifiers::MAC_CMD | Modifiers::COMMAND;
        let c = Combo::of(mac, Key::S);
        assert!(c.ctrl && c.cmd, "{c:?}");
        assert_eq!(c.text(), "Ctrl+Cmd+S");
        let elsewhere = Combo::of(Modifiers::CTRL | Modifiers::COMMAND, Key::S);
        assert_eq!(elsewhere, cmd(Key::S));
        assert_eq!(Combo::of(Modifiers::CTRL, Key::S).text(), "Ctrl+S");
    }

    /// Menus show keys in the Mac's symbols, modifiers in the Mac's order;
    /// words that are not one key stay as they are.
    #[test]
    fn keys_in_mac_symbols() {
        assert_eq!(symbols("Shift+Cmd+Z"), "\u{21E7}\u{2318}Z");
        assert_eq!(symbols("Cmd+Shift+S"), "\u{21E7}\u{2318}S");
        assert_eq!(symbols("Ctrl+Option+Down"), "\u{2303}\u{2325}\u{2193}");
        assert_eq!(symbols("Option+PgDn"), "\u{2325}\u{21DF}");
        assert_eq!(symbols("Cmd++"), "\u{2318}+");
        assert_eq!(symbols("Cmd+Backslash"), "\u{2318}\\");
        assert_eq!(symbols("OpenBracket"), "[");
        assert_eq!(symbols("T"), "T");
        assert_eq!(symbols("Space"), "Space");
        assert_eq!(symbols("Cmd+C / X / V"), "Cmd+C / X / V");
        assert_eq!(symbols("Hyper+K"), "Hyper+K");
    }

    /// Tooltips and menus show the key an action has now.
    #[test]
    fn hints_follow_the_keys() {
        let mut keys = BTreeMap::new();
        assert_eq!(with_key(&keys, "Pack", Action::Arrange).text(), "Pack (A)");
        assert_eq!(key_text(&keys, Action::PrepareAll), "P");
        set(&mut keys, Action::Arrange, Some(shift(Key::A)));
        assert_eq!(
            with_key(&keys, "Pack", Action::Arrange).text(),
            "Pack (Shift+A)"
        );
        set(&mut keys, Action::Arrange, None);
        assert_eq!(with_key(&keys, "Pack", Action::Arrange).text(), "Pack");
        assert_eq!(key_text(&keys, Action::Arrange), "");
    }

    /// No usual key is one that always does something else.
    #[test]
    fn usual_keys_are_not_fixed_ones() {
        for &(_, id, _, c) in ACTIONS {
            assert_eq!(fixed_use(c), None, "{id}");
        }
        assert!(fixed_use(k(Key::Delete)).is_some());
        assert!(fixed_use(cmd(Key::C)).is_some());
        assert!(fixed_use(alt(Key::H)).is_some());
        assert_eq!(fixed_use(k(Key::F)), None);
        let mut keys = BTreeMap::new();
        set(&mut keys, Action::FitView, Some(k(Key::Delete)));
        assert_eq!(binding(&keys, Action::FitView), Some(k(Key::F)));
        // One stored before is left unused.
        keys.insert("fit".into(), "Delete".into());
        assert_eq!(binding(&keys, Action::FitView), None);
    }

    #[test]
    fn a_taken_key_moves_and_defaults_are_not_stored() {
        let mut keys = BTreeMap::new();
        let note = set(&mut keys, Action::Move, Some(k(Key::R)));
        assert!(note.contains("Rotate tool has no key"), "{note}");
        assert_eq!(binding(&keys, Action::Move), Some(k(Key::R)));
        assert_eq!(binding(&keys, Action::Rotate), None);
        set(&mut keys, Action::Move, Some(k(Key::T)));
        assert!(!keys.contains_key("move"), "the usual key is not stored");
        set(&mut keys, Action::Undo, None);
        assert_eq!(binding(&keys, Action::Undo), None);
    }
}
