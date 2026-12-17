//! What an agent can do. Most tools act through the window exactly as a
//! person does: they click, type, drag and press keys on the controls a
//! person sees. The rest read the scene (models, supports, the sliced
//! layers) and stand in for the system's file windows, which an agent
//! cannot use.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui::accesskit::{self, Action, ActionData, NodeId};
use eframe::egui::{self, Event, Key, Modifiers, PointerButton, Pos2, Vec2};
use rs_mesh::Vec3;
use rs_scene::ObjectKind;
use serde_json::{Value, json};

use super::tree::{self, Control};
use super::{Batch, Check, Pace, Reply};
use crate::app::App;

/// How a tool answers: now, or once `check` has an answer (asked each
/// frame for `Pace::Frames`, a few times a second for `Pace::Poll`).
pub enum Step {
    Done(Reply),
    Wait(Duration, Pace, Check),
}

/// A tool as agents see it.
pub struct Tool {
    pub name: &'static str,
    pub description: &'static str,
    pub schema: Value,
}

/// How to work the app, for AI apps.
pub const GUIDE: &str = "OffGrid Slicer prepares models for resin 3-D printing. Work it as a person \
would: get_state for the plate, get_controls for the buttons and fields on screen, then click, \
set_value, type_text, press_key, drag and scroll. Folded sections (e.g. 'Orientation'; role \
disclosure_triangle, expanded false) open with a click and show more controls. A name in two of the app's windows (e.g. the main one and \
'Batch') needs window; an open menu's items come first. Each tab across the top is a whole \
project (tabs lists, opens, adds, renames, moves and closes them). The steps, at the top of the \
right panel, are '1  Prepare' (models and their supports) and '2  Preview' (slices when it opens, \
then exports), under the printer card ('Printer and resin details', which picks the printer and \
resin); the 'OffGrid Slicer' menu at the top left holds File, Edit, View and Help; the left strip \
has '3D Printer' (finds printers), 'Import', 'Library', the tools, 'More tools' (Mirror, Measure, \
Drain hole) and, at its bottom, 'Settings'. The Objects list in Prepare selects, renames \
(double-click) and hides models ('Hide <name>'). A usual \
job: open_files; optionally open 'Orientation' and click 'Auto-orient' (or \
set_model_placement); click 'Selected model' under Automatic supports; click '2  Preview', which \
slices; wait_until_idle; then export_print_file. To move a model, set_model_placement or drag it; to move a support's \
tip or base, move_support, or click 'Select supports tool', select it, and drag that end \
(point_on_screen finds it from get_supports; Option drags its bend instead). screenshot shows the window and get_layer_image a sliced layer. Paths \
for open, export and save go to the file tools: the system's file windows are not part of the \
app. Starting a print asks for confirmation; print only when the person asked for it.";

const NOT_SLICED: &str = "not sliced yet: open the Preview step, which slices";

pub fn catalogue() -> Vec<Tool> {
    let control = json!({
        "id": {"type": "integer", "description": "Control id from get_controls."},
        "name": {"type": "string", "description": "Control name: exact, any case, or part of it."},
        "window": {"type": "string", "description": "Only in this window of the app, by title ('main' for the main one); needed when the name is in more than one."},
        "nth": {"type": "integer", "minimum": 0, "description": "Which match, from 0."}
    });
    let point = json!({
        "x": {"type": "number", "description": "Window points from the left."},
        "y": {"type": "number", "description": "Window points from the top."}
    });
    let mods = json!({
        "type": "array",
        "items": {"enum": ["cmd", "ctrl", "shift", "alt"]},
        "description": "Keys held down."
    });
    let obj = |props: Value, required: &[&str]| json!({"type": "object", "properties": props, "required": required, "additionalProperties": false});
    let merge = |a: &Value, b: Value| {
        let mut m = a.as_object().cloned().unwrap_or_default();
        m.extend(b.as_object().cloned().unwrap_or_default());
        Value::Object(m)
    };
    let path = json!({"type": "string", "description": "Absolute path."});
    let overwrite =
        json!({"type": "boolean", "description": "Replace a file already there (default false)."});
    vec![
        Tool {
            name: "get_state",
            description: "The plate: tab (the open project tab: number, name, of how many), screen, sidebar (the left sidebar: open, width, min_width, max_width, peeking; set_sidebar changes it), tool, printer, resin, network_printer (the printer chosen on the network: address, name, state, connected, free storage, the UV LED's temperature, and details_open: the open pop-up of a file or past print, as printer_details answers), plates (with more than one: each plate's number, name, models and which is current), height_ranges (settings that change from a height up, if any), models (id, size, place, rotation, scale, supports, where on screen; a hollowed model its hollow: wall_mm, infill, cavity_mm3; keep_solid areas (center_mm, size_mm, shape); a drain hole also its entry point, direction, width, depth and shape, picked when it was clicked (Delete removes it alone), and entry_on_screen when it is in sight, from where a drag with the drain hole tool moves it), selection, slicing result, slice_state (current: the slice is of the plate as it is now; slicing; out_of_date: the plate changed since; not_sliced; failed; cancelled. Opening Preview, by Tab, a click or press_key, slices a plate that changed or was never sliced and keeps it current; Prepare never slices), current layer, warnings (the plate's warnings: models off the plate, touching, suction cups), suction_cups (each cup: model, largest_area_mm2, largest_at_mm, from_mm, to_mm, closed, and vent_button, the button that drills a drain hole into it), problems (the problems card in the 3-D view's corner, newest first: kind, status, text, when, the names of its copy_button and close_button, and on_screen, false while behind its N more row; get_problem_report gives the text Copy copies), print_problems (what the Preview step warns would spoil the print: copied supports, supports through a model, parts in mid-air, places needing support out of reach of a tip, parts nothing holds up, trapped resin, suction cups, models off the plate), print_fixes (those repair_print_problems mends: problem, fix, and button, the Preview button that does the same), print_journal (the print journal: open, keeping, the newest entries with row, file, when, printer, resin, outcome, cause, rating, comment, plate_fingerprint and per model fingerprint, down, supports, on_model and the support check's verdict), support_check (how well the supports hold each model, measured with automatic supports or by the Check supports button: fresh (false once the plate changed), and per model sound, places_needing_support, out_of_reach, islands_short_of_tips, peak_peel_n, worst_tip_load (ratio of the peel's pull to what the tips under a part hold; above 1 a tip may tear; only parts some tip holds), overloaded_layers, unheld_parts (parts the peel pulls on that no tip holds at all, which come off the supports: at_mm, area_mm2, pull_n) and problems), a measurement, a print over USB in progress (layer, what it is doing, paused), the USB printer controls (connected, light, cleaning, console), screen-mask measuring (area being measured, Mango UV sensor, picture on the printer's screen), running tasks, view_angle (the 3-D view's camera: yaw, pitch, perspective, upside_down, and looking_from: the name of the view pad's side, edge or corner it looks from, to click, or null), last message.",
            schema: obj(json!({}), &[]),
        },
        Tool {
            name: "get_controls",
            description: "Controls on screen in reading order: id, role, name, value, checked, enabled, rect [left, top, right, bottom] in window points.",
            schema: obj(
                json!({
                    "text": {"type": "string", "description": "Only names or values containing this (any case)."},
                    "role": {"type": "string", "description": "Only this role, e.g. button, check_box, slider, text_input."},
                    "all": {"type": "boolean", "description": "Include plain text, not only controls (default false)."},
                    "limit": {"type": "integer", "minimum": 1, "description": "At most this many (default 200)."}
                }),
                &[],
            ),
        },
        Tool {
            name: "screenshot",
            description: "A PNG of the window, or of a region of it. The answer says how image pixels map to window points.",
            schema: obj(
                json!({
                    "region": {"type": "array", "items": {"type": "number"}, "minItems": 4, "maxItems": 4, "description": "[left, top, right, bottom] in window points."},
                    "max_size": {"type": "integer", "minimum": 64, "description": "Longest side in pixels (default 1280)."}
                }),
                &[],
            ),
        },
        Tool {
            name: "get_layer_image",
            description: "A PNG of one sliced layer as the printer's screen lights it (white = cured), cropped to the lit area.",
            schema: obj(
                json!({
                    "layer": {"type": "integer", "minimum": 0, "description": "Layer from 0 (default: the current layer)."},
                    "max_size": {"type": "integer", "minimum": 64, "description": "Longest side in pixels (default 1024)."}
                }),
                &[],
            ),
        },
        Tool {
            name: "get_supports",
            description: "Supports on the plate: id, model, kind, tip and base (mm), contact_diameter (mm: the tip's size, small for light supports and large for heavy ones); tags (the support's tags, if any); true flags among base_on_model, in_hollow (stands inside a hollow model's cavity), mini, straight, vertical, auto (placed by automatic supports, which a rerun may replace), selected and hidden (not shown, by Show and its filters or a hidden tag); need_pct (automatic supports: how much the model needs the tip, 0-100). A selected support also has tip_join and base_join, the bends of its skeleton (mm), which, like its tip and base, drag in the 3-D view with the support selection tool.",
            schema: obj(
                json!({
                    "model": {"type": "integer", "description": "Only this model's supports."},
                    "offset": {"type": "integer", "minimum": 0},
                    "limit": {"type": "integer", "minimum": 1, "description": "Default 200."}
                }),
                &[],
            ),
        },
        Tool {
            name: "what_is_at",
            description: "What is under a window point: a control, or in the 3-D view a model or support and the point hit (mm).",
            schema: obj(point.clone(), &["x", "y"]),
        },
        Tool {
            name: "point_on_screen",
            description: "Where a plate point (mm) shows in the 3-D view, in window points.",
            schema: obj(
                json!({"x": {"type": "number"}, "y": {"type": "number"}, "z": {"type": "number"}}),
                &["x", "y", "z"],
            ),
        },
        Tool {
            name: "click",
            description: "Click a control (by id or name) or a window point, as with the mouse. Right-click opens menus; double-click and held keys work too.",
            schema: obj(
                merge(
                    &control,
                    merge(
                        &point,
                        json!({
                            "button": {"enum": ["left", "right", "middle"]},
                            "double": {"type": "boolean"},
                            "modifiers": mods
                        }),
                    ),
                ),
                &[],
            ),
        },
        Tool {
            name: "set_value",
            description: "Set a field, slider or number box to a value, as typing it in would.",
            schema: obj(
                merge(&control, json!({"value": {"type": ["number", "string"]}})),
                &["value"],
            ),
        },
        Tool {
            name: "type_text",
            description: "Type text, into a control if given (after clicking into it), else wherever the keyboard is.",
            schema: obj(
                merge(
                    &control,
                    json!({
                        "text": {"type": "string"},
                        "replace": {"type": "boolean", "description": "Select what is there first, to replace it."}
                    }),
                ),
                &["text"],
            ),
        },
        Tool {
            name: "undo",
            description: "Undo or redo, as Edit › Undo and Redo (Cmd+Z, Shift+Cmd+Z) do: every change to the plates and every Prepare setting (supports, raft, hollowing, arranging, the island check, repair) is a step; everything P does is one step, an automatic step (auto-orient, automatic supports, arranging) one each, a drag one. Selecting alone is no step. A change after an undo clears what there was to redo. steps: how many (default 1); redo: true redoes instead. Answers with what was undone or redone (each step's name), undo and redo (the steps' names now next, null when there is none) and slice_current (whether the plate's slice, if one is kept for it, is current again).",
            schema: obj(
                json!({
                    "steps": {"type": "integer", "minimum": 1, "maximum": 40},
                    "redo": {"type": "boolean"}
                }),
                &[],
            ),
        },
        Tool {
            name: "press_key",
            description: "Press a key or shortcut, e.g. 'Delete', 'Escape', 'cmd+z', 'shift+tab', 'cmd+shift+s'.",
            schema: obj(
                json!({
                    "keys": {"type": "string"},
                    "repeat": {"type": "integer", "minimum": 1, "maximum": 100}
                }),
                &["keys"],
            ),
        },
        Tool {
            name: "scroll",
            description: "Scroll at a point or control (in the 3-D view this zooms). With a control and no amount, scrolls it into view.",
            schema: obj(
                merge(
                    &control,
                    merge(
                        &point,
                        json!({
                            "dx": {"type": "number"},
                            "dy": {"type": "number", "description": "Points; positive scrolls up / zooms in."},
                            "modifiers": mods
                        }),
                    ),
                ),
                &[],
            ),
        },
        Tool {
            name: "drag",
            description: "Drag with the mouse from one window point to another: move or turn the view, move models, drag sliders, draw supports. pressure (0 to 1) drags as a pen pressing that hard (a mouse counts as 0.5).",
            schema: obj(
                json!({
                    "from": {"type": "array", "items": {"type": "number"}, "minItems": 2, "maxItems": 2},
                    "to": {"type": "array", "items": {"type": "number"}, "minItems": 2, "maxItems": 2},
                    "button": {"enum": ["left", "right", "middle"]},
                    "modifiers": mods,
                    "steps": {"type": "integer", "minimum": 1, "maximum": 200},
                    "pressure": {"type": "number", "minimum": 0, "maximum": 1}
                }),
                &["from", "to"],
            ),
        },
        Tool {
            name: "hover",
            description: "Rest the mouse on a control or point, to show its tip.",
            schema: obj(merge(&control, point.clone()), &[]),
        },
        Tool {
            name: "select",
            description: "Select models and supports by id, as clicking them would ([] clears).",
            schema: obj(
                json!({
                    "models": {"type": "array", "items": {"type": "integer"}},
                    "supports": {"type": "array", "items": {"type": "string"}}
                }),
                &[],
            ),
        },
        Tool {
            name: "set_model_placement",
            description: "Move, turn or scale a model, as the Object panel's fields do, or put it back as it was opened (reset, as the Reset model button). One undo step.",
            schema: obj(
                json!({
                    "id": {"type": "integer"},
                    "reset": {"type": "boolean", "description": "Back as it was opened: place, turn and size (Reset model). The other fields are ignored."},
                    "position": {"type": "array", "items": {"type": "number"}, "minItems": 3, "maxItems": 3, "description": "mm: x, y, and lift above the plate."},
                    "rotation": {"type": "array", "items": {"type": "number"}, "minItems": 3, "maxItems": 3, "description": "Degrees about x, y, z; past a full turn, whole turns come off (450 is 90)."},
                    "scale": {"type": "array", "items": {"type": "number"}, "minItems": 3, "maxItems": 3, "description": "1 = actual size."}
                }),
                &["id"],
            ),
        },
        Tool {
            name: "move_support",
            description: "Move a support as dragging its ends in the 3-D view does. tip (x, y, z in mm) moves where it touches the model: to the nearest model surface point (within 5 mm); the base stays where it is and the shaft leans to the new tip, its contact cone at most 60° from straight down, unless the shaft would then run into the model, when the support is placed there again as a new one would be, leaning or bending around the model to the plate. base (x, y) stands it on the plate there, or at the nearest spot within 8 mm where its shaft has room; (x, y, z) above the plate stands it on the model surface there. Minis, branches and braces have no base to move; braces no tip either. One undo step. Answers with the support's tip and base, base_on_model, and warning when the new place is poor (a surface facing up, or a shaft into the model).",
            schema: obj(
                json!({
                    "id": {"type": "string", "description": "Support id from get_supports."},
                    "tip": {"type": "array", "items": {"type": "number"}, "minItems": 3, "maxItems": 3, "description": "mm: a point on (or within 5 mm of) a model."},
                    "base": {"type": "array", "items": {"type": "number"}, "minItems": 2, "maxItems": 3, "description": "mm: x, y on the plate, or x, y, z on a model."}
                }),
                &["id"],
            ),
        },
        Tool {
            name: "open_files",
            description: "Open models or a project, as File › Open does; a PNG opens in Add shape or text. Answers once they are on the plate, with `added` (the new models), `not_models` (files that opened as something else, and as what), `failed` (model files that could not be opened, each with a plain `reason` and a technical `detail`; the others come in all the same), `notes` (what was read past in a file, such as left-out broken triangles) and `queued` (when an import was already running: these files were imported after it). An OBJ comes in as one model; the parts of a 3MF keep their layout. While there are models on the plates, a project's models go where `projects` says (new_tab: in a tab of its own; onto_plates: its first plate onto the first plate here and so on, new plates for the rest; new_plates: after the plates here; replace: instead of what is here, as one undo step); without it the setting chosen in Settings applies, and if that is to ask, the call is refused.",
            schema: obj(
                json!({
                    "paths": {"type": "array", "items": {"type": "string"}, "minItems": 1},
                    "projects": {"type": "string", "enum": ["new_tab", "onto_plates", "new_plates", "replace"]},
                }),
                &["paths"],
            ),
        },
        Tool {
            name: "answer_file_window",
            description: "Answer the file window your click opened: buttons such as 'Load from a mask image…', 'Take settings from a print file…' or 'Restore settings…' wait for this instead of showing the system's window (the click's answer has file_window). Give the existing file(s) or folder to open, or a new file to save to; an empty list cancels.",
            schema: obj(
                json!({"paths": {"type": "array", "items": {"type": "string"}}}),
                &["paths"],
            ),
        },
        Tool {
            name: "export_print_file",
            description: "Write the sliced plate as a print file. The chosen printer's own format is used when the path has its ending (get_state shows it as print_file); another ending picks that format: .goo, .prz, .sl1, .sl1s, .zip (layer images), .nanodlp, .cws, .cbddlp, .photon, .ctb (classic CTB v2; v3 when the printer reads it), .fdg, .phz, or an Anycubic ending (.pwmx, .pwma, .pwmb, .pm3, .pm4n, .pm5, .pm5s, .photons, …). CTB v4 is not offered. A plate with a model, support or raft outside the printable area is not sliced: this says why (get_state's outside).",
            schema: obj(json!({"path": path, "overwrite": overwrite}), &["path"]),
        },
        Tool {
            name: "export_models",
            description: "Write the selected models (or all) as a mesh file (.stl, .obj, .3mf or .glb): hollowed, with drain holes cut in and their supports and rafts.",
            schema: obj(
                json!({
                    "path": path,
                    "original": {"type": "boolean", "description": "As placed, without supports, rafts, hollowing or drain holes."},
                    "overwrite": overwrite
                }),
                &["path"],
            ),
        },
        Tool {
            name: "save_project",
            description: "Save the project (all plates, supports and settings), or with selection only the selected models (with their holes, supports and rafts) as a project of their own, leaving the open one as it is. lite leaves models that are still as their files have them in those files instead of copying them in (keep the files with the project).",
            schema: obj(
                json!({"path": path, "overwrite": overwrite, "selection": {"type": "boolean", "description": "Only the selected models. Default false."}, "lite": {"type": "boolean", "description": "A lite project: models stay in their own files. Default: lite when saving a lite project over itself, otherwise false; not with selection."}}),
                &["path"],
            ),
        },
        Tool {
            name: "set_sidebar",
            description: "The left sidebar (the tools, Import, Library and Settings with their names). open: true slides it open, false slides it away (the 3-D view grows; the user peeks at it from the window's left edge). width sets how wide it is when open, in points, within min_width to max_width (get_state's sidebar; at most a quarter of the window). Both are remembered. Answers with the sidebar as it is then. The sidebar key (Cmd+\\ unless changed) and the title bar's sidebar button do the same for the user.",
            schema: obj(
                json!({
                    "open": {"type": "boolean"},
                    "width": {"type": "number", "description": "Points, within get_state's sidebar min_width and max_width."}
                }),
                &[],
            ),
        },
        Tool {
            name: "tabs",
            description: "The project tabs across the top: each is a whole project (plates, models, supports, slices, undo steps, its file). Without action, lists them (number from 1, name, open, unsaved, project_file, empty). new opens a new empty tab (at most 8); open, close, rename (with name; empty gives back its file's name) and move (to a place) act on tab (default: the open one). Closing a tab with unsaved changes is refused unless discard is true: save_project first to keep them. Closing the last tab leaves one empty tab. Answers with the tabs as they are then.",
            schema: obj(
                json!({
                    "action": {"type": "string", "enum": ["list", "new", "open", "close", "rename", "move"]},
                    "tab": {"type": "integer", "minimum": 1, "description": "Tab number, from 1 on the left."},
                    "name": {"type": "string"},
                    "to": {"type": "integer", "minimum": 1, "description": "For move: its new place."},
                    "discard": {"type": "boolean", "description": "For close: drop unsaved changes. Default false."}
                }),
                &[],
            ),
        },
        Tool {
            name: "plates",
            description: "The build plates of the open project, all drawn in the 3-D view at once: the current plate as usual, the others beside it, dimmed. Everything else (selection, supports, Prepare everything, slicing, export, the layer slider, get_state) is about the current plate only. Without action, lists them (number from 1, name, models, supports, current, drawn_at_mm: where its middle is drawn from the current plate's). open makes plate the current one (the view follows it there); next and previous go round; show_all frames every plate in the view, for a screenshot of all of them (wait_until_idle first: the view glides there, and the other plates' supports are drawn in the background). Answers with the plates as they are then.",
            schema: obj(
                json!({
                    "action": {"type": "string", "enum": ["list", "open", "next", "previous", "show_all"]},
                    "plate": {"type": "integer", "minimum": 1, "description": "For open: the plate's number."}
                }),
                &[],
            ),
        },
        Tool {
            name: "move_to_plate",
            description: "Move models to another build plate, as dragging them onto it, its right-click Move to plate, Shift+N or Cut and Paste does. They take their supports, raft, cut-out holes and attached parts with them and keep their turn and place, each moved to the nearest free spot where it would overlap a model there or reach past the plate's edge. That plate becomes the current one, with them selected; it is one undo step, and both plates' slices go out of date. If one finds no room there, nothing moves and the error says so. models: their ids (default: the selection), on the current plate. plate: the plate's number, or \"new\" for a new plate after the others. Answers with plate, moved (ids), nudged (how many were moved aside), plates and message. All plates share the project's printer and resin settings.",
            schema: obj(
                json!({
                    "models": {"type": "array", "items": {"type": "integer"}, "description": "Model ids on the current plate. Default: the selection."},
                    "plate": {"description": "The plate's number (from 1), or \"new\".", "oneOf": [{"type": "integer", "minimum": 1}, {"type": "string", "enum": ["new"]}]}
                }),
                &["plate"],
            ),
        },
        Tool {
            name: "support_presets",
            description: "Support presets, as the 'Support preset' box in Prepare has them: each names every support setting (the support type, the shape of new supports and the automatic-support settings). Light, Medium and Heavy are built in and cannot be changed, renamed or deleted; the person's own presets are kept on this Mac and shared by every tab. Without action, lists them (built_in, yours), with in_use (the preset the support settings came from; null: none) and modified (the settings differ from it). pick uses preset name for new and automatic supports (supports on the plate stay as they are); reset puts back the values of the preset in use; save_new saves the current settings as the person's preset name and uses it; update saves them into the person's preset in use; rename renames name to new_name; duplicate copies name (built-in or theirs) as new_name (default '<name> copy'), and uses the copy unless the settings were modified; delete deletes name (settings from it stay, as no preset's); show gives the values of name; export writes the person's presets names (default: all of theirs) to path (.json) to share; import adds the presets in the file at path (one of the same name and different values comes in as 'name (imported)'). Answers with the presets as they are then and message.",
            schema: obj(
                json!({
                    "action": {"type": "string", "enum": ["list", "pick", "reset", "save_new", "update", "rename", "duplicate", "delete", "show", "export", "import"]},
                    "name": {"type": "string", "description": "A preset's name (any case)."},
                    "new_name": {"type": "string", "description": "For rename and duplicate."},
                    "names": {"type": "array", "items": {"type": "string"}, "description": "For export: the person's presets to write. Default: all of theirs."},
                    "path": path,
                    "overwrite": overwrite
                }),
                &[],
            ),
        },
        Tool {
            name: "get_settings",
            description: "Every value of the printer and resin profiles in use, as Print settings shows them (the printer's screen, build size and moves; the resin's exposures, lifts, waits and layer height). which: printer or resin for one of them.",
            schema: obj(
                json!({"which": {"type": "string", "enum": ["printer", "resin"]}}),
                &[],
            ),
        },
        Tool {
            name: "check_model",
            description: "A model's mesh health: open edges and their loops, non-manifold edges, flipped (inconsistently wound) edges, degenerate and duplicate triangles, separate shells, whether it is watertight and inside out, and its volume as placed.",
            schema: obj(json!({"id": {"type": "integer"}}), &["id"]),
        },
        Tool {
            name: "read_log",
            description: "The app's log, to find out what went wrong: the last lines of a log file (today's app log unless file names another), each with its time (UTC), level, thread and source. Also lists the log files there are (kept 30 days) and how much is being written (Settings › Logs). Text typed into fields is never in the log.",
            schema: obj(
                json!({
                    "lines": {"type": "integer", "minimum": 1, "maximum": 5000, "description": "Default 200."},
                    "contains": {"type": "string", "description": "Only lines with this text."},
                    "file": {"type": "string", "description": "A log file from files, e.g. app-2026-12-06.log or mcp-2026-12-06.log."}
                }),
                &[],
            ),
        },
        Tool {
            name: "get_problem_report",
            description: "The detailed report a problem's Copy button copies, for explaining an error or warning: the problem, when, the app version, macOS, screen, tool, printer and resin profile names, each model (size, place, rotation, scale, supports, inside the build area or not), the slicing state, and the last warning and error lines of today's app log with its path.",
            schema: obj(
                json!({"item": {"type": "integer", "minimum": 0, "description": "Which problem in get_state's problems, from 0 (default: the newest)."}}),
                &[],
            ),
        },
        Tool {
            name: "search_settings",
            description: "Search the Prepare panel's settings, as typing in its \"Search settings\" box does (the panel then shows only what matches, folds opened, settings a switch hides shown too). Matching: each word typed matches the start of a word of a setting's name (from 3 letters also inside words), as shown in the app's language or in English, or one of its synonyms (\"brim\" finds Raft); a box whose title matches shows all of it; only when nothing matches exactly, close matches allow a typo. Answers with found: each match in panel order, with name (as shown), english, boxes (the titles it is in), matched (name, english, synonym or box), on_screen, and control (the control's id and name from get_controls, for set_value or click). close: true when only close matches were found; note when nothing was found. An empty query clears the search and the panel is as it was. Opens the Prepare step.",
            schema: obj(
                json!({"query": {"type": "string", "description": "What to type; empty clears the search."}}),
                &["query"],
            ),
        },
        Tool {
            name: "repair_print_problems",
            description: "Mend what the Preview step's \"Check before printing\" finds, as its buttons do (one undo step): copied supports standing exactly on another are removed (copied_supports); supports passing through a model are routed again clear of it, or removed where no way down is clear (through_model); closed pockets and suction cups get a drain hole each (pockets); a plate not sliced because models, supports or a raft reach past its edge is arranged (arrange: offered only when arranging would make everything fit, as the button beside \"Not sliced\" is). get_state's print_fixes lists the problems that have a fix now. Answers with what was done; the supports routed again are selected, and the removed ones are outlined on the model for a few seconds.",
            schema: obj(
                json!({"fixes": {"type": "array", "items": {"type": "string", "enum": ["copied_supports", "through_model", "pockets", "arrange"]}, "description": "Which to mend (default: every one print_fixes lists)."}}),
                &[],
            ),
        },
        Tool {
            name: "print_check_brief",
            description: "The brief the Preview step's \"Copy for AI\" button copies (under \"Check before printing\"): every problem it finds in plain words, which have a one-click fix (repair_print_problems' fix ids), the settings behind them (printer and resin profiles, layer height, bottom layers, raft, support preset, the inside), each model's size and supports, and the tools that mend them. Changes nothing.",
            schema: obj(json!({}), &[]),
        },
        Tool {
            name: "find_printers",
            description: "Search the printer list (Settings › Printer list…, also beside the printer and resin pickers): every printer the app knows, by maker (alphabetically), then the user's own printer profiles. Matching: every word of the query is in the printer's name, another name of it, its profile's name or its print file (\".prz\"), ignoring case and spaces (\"revo max\", \"16k\", \"mighty\", \"prz\"); an empty query lists them all. Answers with printers, in the list's order, each with name (maker and model as the maker writes them), brand, model, aliases, status (ready: printed on; untested: set up from the maker's published facts; not_supported_yet, with reason; yours), status_text, pixels, pixel_um, build_volume_mm, file (its print file's ending), profile (the printer profile using it picks; null when it cannot be used), product_page (the maker's page), picture (what its picture shows: the maker's photo, or our drawing) and in_use. Changes nothing.",
            schema: obj(
                json!({"query": {"type": "string", "description": "What to search for; empty lists every printer."}}),
                &[],
            ),
        },
        Tool {
            name: "choose_printer",
            description: "Use a printer from the printer list, as its Use this printer button does: the printer profile becomes this printer's (models outside its plate are handled as picking a printer profile handles them) and, unless use_recommended_resin is false, the resin profile becomes the one last used with this printer, else the maker's recommended settings for it when the app has them (Elegoo's ABS-Like Resin 3.0 Black for the Saturn 4 Ultra, Phrozen's Aqua 8K Resin Gray for each Phrozen Revo); with neither, the resin stays. name: the printer's name, another name of it or its profile's name (any case); else the one printer a search for it finds. A printer that is not supported yet is refused with the reason. Answers with printer, profile, resin (the resin profile now used) and resin_switched.",
            schema: obj(
                json!({
                    "name": {"type": "string", "description": "The printer, e.g. \"Phrozen Sonic Mighty Revo 16K\" or \"Revo MAX\"."},
                    "use_recommended_resin": {"type": "boolean", "description": "Also switch to resin settings for this printer: the ones last used with it, else the maker's recommended ones when the app has them. Default true."}
                }),
                &["name"],
            ),
        },
        Tool {
            name: "printer_details",
            description: "Open the pop-up of one file on the network printer or one past print of its print history, as clicking its picture or name on the printer screen does, and read what it shows: name, place (\"Past print · 3 of 28\"), outcome (a past print's), every fact (group, label, value: when it was sliced or printed, how long it took, layers, layer height, height, resin, exposures, the resin profile, how often the file was printed), the picture's size (the printer's biggest: 400 x 300 for a past print, 290 x 290 for a GOO file), and the print and delete buttons (enabled, or why not). Answers once the picture and the file's facts are read. Nothing is printed or deleted: those buttons ask first, as on screen. Without name and item, answers for the pop-up already open. close: true closes it.",
            schema: obj(
                json!({
                    "list": {"type": "string", "enum": ["files", "history"], "description": "Files on the printer, or the print history. Default files."},
                    "name": {"type": "string", "description": "The file's name (for history: the latest print of it, or a task id)."},
                    "item": {"type": "integer", "minimum": 1, "description": "The item's number in the list as shown, from 1."},
                    "close": {"type": "boolean", "description": "Close the pop-up."}
                }),
                &[],
            ),
        },
        Tool {
            name: "print_control",
            description: "The network printer's print in progress, as the printer screen's Now printing view shows it, and its Pause, Resume and Stop buttons. action status (the default) answers what the view shows: file, stage (Homing, Lowering, Exposing, Lifting, Pausing, Paused, Stopping, Finishing…), layer, total_layers, percent, elapsed_s, left_s, recording_time_lapse, camera_on, picture (shown, reading or none), controls (pause, resume and stop: enabled, or why not), waiting_for (a command the printer has not finished) and last_command (what came of the last one); after a print ends, ended (outcome finished, stopped or ended, took_s, layer, total_layers, time_lapse: {ready: path}, \"being_made\" or null) until Done; printing: false when nothing prints. pause and resume act as their buttons (no question asked) and answer once the printer has paused or resumed, or said no. stop ends the print for good: it is refused unless confirm is true, which stands for the person's yes to \"Stop this print? It can't be resumed.\" (on screen Stop asks that in a window). Stop, pause or resume only when the person asked for it. done closes an ended print's summary, as Done does.",
            schema: obj(
                json!({
                    "action": {"type": "string", "enum": ["status", "pause", "resume", "stop", "done"], "description": "Default status."},
                    "confirm": {"type": "boolean", "description": "Required true for stop: the person has said yes to stopping this print."}
                }),
                &[],
            ),
        },
        Tool {
            name: "list_recordings",
            description: "The network printer's time-lapse videos, as the Recordings section of the printer screen lists them (in the printer's history order, newest first). With its time-lapse setting on, an ELEGOO SDCP printer (Saturn 4 Ultra) films each print and keeps about 20 videos, replacing the oldest by itself. Answers once the history and the videos' sizes are read (just after the app starts it waits while the app looks for the printer, then up to 15 s for the printer to answer, and adds connecting if it has not: the list may then be incomplete): printer, folder (where downloads go; default ~/Movies/OffGrid Slicer), time_lapse_on (false: the printer records nothing; time_lapse_note says so), printer_keeps_about, still_being_made, recordings (each: item, print_file, task_id, saves_as (the file name it gets), date (null when the printer's clock gave no believable date: \"date unknown\" on screen), length_s, size_bytes, state (on_printer, partly_downloaded with kept_bytes (cancelled: its Resume carries on), waiting, downloading with done_bytes/total_bytes, downloaded with saved_as, failed with error), on_printer_at), download (a running download: share_done, files_done, files, done_bytes, total_bytes) and note (for a Phrozen printer: its videos are only in the Phrozen GO app). Reading only: changes nothing.",
            schema: obj(json!({}), &[]),
        },
        Tool {
            name: "download_recording",
            description: "Download time-lapse videos from the network printer to the recordings folder, as the Recordings section's Download (Resume for a partly downloaded one, Retry for a failed one) and Download all buttons do: one at a time, into a hidden part file first, resumed after a cut connection, named only when whole, numbered (\"name (2).mp4\") rather than overwriting a file. Download all skips videos already in the folder (same name and size). Nothing on the printer is deleted or changed. Give all: true, or name (a print file, a saves_as name or a task id; any case; the newest recording of it) or item (its number in list_recordings, from 1). folder (a full path) first sets the recordings folder, as Change… does (kept for next time); folder alone only sets it. cancel: true stops the running download (what came is kept, so the next download carries on). wait (default true): answer when the download ends, with saved, failed, not_downloaded and already_in_folder (skipped) besides list_recordings' answer; false answers at once.",
            schema: obj(
                json!({
                    "all": {"type": "boolean", "description": "Every recording not in the folder yet (Download all)."},
                    "name": {"type": "string", "description": "A print file, saves_as name or task id."},
                    "item": {"type": "integer", "minimum": 1, "description": "Its number in list_recordings, from 1."},
                    "folder": {"type": "string", "description": "Full path of the folder to save recordings in from now on."},
                    "cancel": {"type": "boolean", "description": "Stop the running download."},
                    "wait": {"type": "boolean", "description": "Answer when the download ends (default true)."},
                    "timeout_s": {"type": "number", "minimum": 1, "description": "Longest wait, default 600."}
                }),
                &[],
            ),
        },
        Tool {
            name: "check_for_updates",
            description: "Updates, as Help › About OffGrid Slicer, the title bar's Update button and Settings › Check for updates automatically show them. A release (installed from offgridevices.com/slicer) looks once a day for a newer release on GitHub when automatic is on; a build made from the source folder compares with that folder instead (nothing goes online). check (default true) looks now, as About's Check for updates does, and answers when the look is done; automatic (releases only) turns the daily look on or off first. Answers kind (release or source), this_version, and for a release: automatic, last_checked_unix_s, newest, update_available (the version the Update button installs, or null), could_not_check, can_update_itself and why_not; for a source build: newer_source (commits, latest), up_to_date and could_not_check.",
            schema: obj(
                json!({
                    "check": {"type": "boolean", "description": "Look now (default true)."},
                    "automatic": {"type": "boolean", "description": "Releases only: look once a day by itself."},
                    "timeout_s": {"type": "number", "minimum": 1, "description": "Longest wait, default 60."}
                }),
                &[],
            ),
        },
        Tool {
            name: "install_update",
            description: "The title bar's Update to the latest version button: closes OffGrid Slicer (asking about unsaved changes first, as quitting does: save_project before, or answer the question), and as it exits the installer inside the app puts the newer release in its place and opens it again; if that fails the old version opens again and says why. This connection ends when the app closes. Only for a release with update_available (check_for_updates); otherwise it says why not. Answers closing: true and the version.",
            schema: obj(json!({}), &[]),
        },
        Tool {
            name: "wait_until_idle",
            description: "Wait until opening, slicing, supporting and exporting are done.",
            schema: obj(
                json!({"timeout_s": {"type": "number", "minimum": 1, "description": "Default 600."}}),
                &[],
            ),
        },
    ]
}

/// The arguments' names against the tool's schema: none it does not
/// take (a misspelt one would otherwise do nothing) and none missing.
fn check_arguments(name: &str, p: &Value) -> Result<(), String> {
    let Some(tool) = catalogue().into_iter().find(|t| t.name == name) else {
        return Err(format!("no tool {name:?}"));
    };
    let empty = serde_json::Map::new();
    let given = match p {
        Value::Null => &empty,
        Value::Object(o) => o,
        _ => return Err("arguments must be an object".into()),
    };
    let takes = tool.schema["properties"]
        .as_object()
        .cloned()
        .unwrap_or_default();
    if let Some(bad) = given.keys().find(|k| !takes.contains_key(*k)) {
        let names: Vec<&str> = takes.keys().map(String::as_str).collect();
        return Err(format!(
            "{name} takes no argument {bad:?}; it takes: {}",
            if names.is_empty() {
                "none".to_string()
            } else {
                names.join(", ")
            }
        ));
    }
    let required = tool.schema["required"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    if let Some(missing) = required
        .iter()
        .filter_map(Value::as_str)
        .find(|r| !given.contains_key(*r))
    {
        return Err(format!("{name} needs {missing:?}"));
    }
    for (k, v) in given {
        check_value(k, v, &takes[k])?;
    }
    Ok(())
}

/// One argument against its schema: its type, choices, least and most,
/// and a list's length and items. A value of the wrong kind is refused,
/// not taken as the default.
fn check_value(name: &str, v: &Value, schema: &Value) -> Result<(), String> {
    let shown = || {
        let t = v.to_string();
        if t.chars().count() > 40 {
            format!("{}…", t.chars().take(40).collect::<String>())
        } else {
            t
        }
    };
    let is = |t: &str| match t {
        "integer" => {
            v.is_i64()
                || v.is_u64()
                || v.as_f64()
                    .is_some_and(|x| x.is_finite() && x.fract() == 0.0)
        }
        "number" => v.is_number(),
        "string" => v.is_string(),
        "boolean" => v.is_boolean(),
        "array" => v.is_array(),
        "object" => v.is_object(),
        _ => false,
    };
    let kinds: Vec<&str> = match &schema["type"] {
        Value::String(t) => vec![t.as_str()],
        Value::Array(a) => a.iter().filter_map(Value::as_str).collect(),
        _ => Vec::new(),
    };
    if !kinds.is_empty() && !kinds.iter().any(|t| is(t)) {
        let words: Vec<&str> = kinds
            .iter()
            .map(|t| match *t {
                "integer" => "a whole number",
                "number" => "a number",
                "string" => "text",
                "boolean" => "true or false",
                "array" => "a list",
                _ => "an object",
            })
            .collect();
        return Err(format!(
            "{name} must be {}, not {}",
            words.join(" or "),
            shown()
        ));
    }
    if let Some(choices) = schema["enum"].as_array()
        && !choices.contains(v)
    {
        let names: Vec<String> = choices.iter().map(Value::to_string).collect();
        return Err(format!(
            "{name} must be one of {}, not {}",
            names.join(", "),
            shown()
        ));
    }
    if let Some(x) = v.as_f64() {
        if let Some(lo) = schema["minimum"].as_f64()
            && x < lo
        {
            return Err(format!("{name} must be at least {lo}, not {}", shown()));
        }
        if let Some(hi) = schema["maximum"].as_f64()
            && x > hi
        {
            return Err(format!("{name} must be at most {hi}, not {}", shown()));
        }
    }
    if let Some(items) = v.as_array() {
        let (lo, hi) = (schema["minItems"].as_u64(), schema["maxItems"].as_u64());
        let n = items.len() as u64;
        if lo.is_some_and(|lo| n < lo) || hi.is_some_and(|hi| n > hi) {
            let want = match (lo, hi) {
                (Some(a), Some(b)) if a == b => format!("{a}"),
                (Some(a), Some(b)) => format!("{a} to {b}"),
                (Some(a), None) => format!("at least {a}"),
                (None, Some(b)) => format!("at most {b}"),
                (None, None) => String::new(),
            };
            return Err(format!("{name} takes {want} item(s), not {n}"));
        }
        for (i, item) in items.iter().enumerate() {
            check_value(&format!("{name}[{i}]"), item, &schema["items"])?;
        }
    }
    Ok(())
}

/// Run a tool.
pub fn call(app: &mut App, ctx: &egui::Context, name: &str, p: &Value) -> Step {
    if let Err(e) = check_arguments(name, p) {
        return Step::Done(Err(e));
    }
    let r = match name {
        "get_state" => {
            let in_sight = holes_in_sight(app);
            Ok(state(app, ctx, &in_sight))
        }
        "get_controls" => Ok(controls(app, p)),
        "screenshot" => return screenshot(app, ctx, p),
        "get_layer_image" => layer_image(app, p),
        "get_supports" => Ok(supports(app, p)),
        "what_is_at" => what_is_at(app, p),
        "point_on_screen" => point_on_screen(app, p),
        "click" => return click(app, p),
        "set_value" => return set_value(app, p),
        "type_text" => return type_text(app, p),
        "press_key" => return press_key(app, p),
        "scroll" => return scroll(app, p),
        "drag" => return drag(app, p),
        "hover" => return hover(app, p),
        "select" => select(app, p),
        "undo" => Ok(undo(app, p)),
        "set_model_placement" => set_model_placement(app, p),
        "move_support" => move_support(app, p),
        "open_files" => return open_files(app, ctx, p),
        "answer_file_window" => return answer_file_window(app, p),
        "export_print_file" => return export_print_file(app, p),
        "export_models" => export_models(app, p),
        "save_project" => save_project(app, p),
        "set_sidebar" => set_sidebar(app, ctx, p),
        "tabs" => tabs(app, p),
        "plates" => plates(app, p),
        "move_to_plate" => move_to_plate(app, p),
        "support_presets" => support_presets(app, p),
        "read_log" => read_log(p),
        "get_problem_report" => crate::problems::report_of(app, u(p, "item").unwrap_or(0) as usize)
            .map(|text| json!({ "text": text })),
        "get_settings" => get_settings(app, p),
        "check_model" => check_model(app, p),
        "repair_print_problems" => repair_print_problems(app, p),
        "print_check_brief" => Ok(json!({ "text": crate::check_brief::brief(app) })),
        "wait_until_idle" => return wait_until_idle(p),
        "check_for_updates" => return check_for_updates(app, ctx, p),
        "install_update" => crate::updates::install_update(app, ctx).map(|version| {
            json!({
                "closing": true,
                "version": version,
                "unsaved_changes": crate::quit::any_unsaved(app),
            })
        }),
        "printer_details" => return printer_details(app, ctx, p),
        "print_control" => return print_control(app, ctx, p),
        "list_recordings" => return super::recordings::list(),
        "download_recording" => return super::recordings::download(app, ctx, p),
        "search_settings" => return search_settings(app, ctx, p),
        "find_printers" => Ok(super::printers::find(app, s(p, "query").unwrap_or(""))),
        "choose_printer" => match s(p, "name") {
            Some(name) => super::printers::choose(
                app,
                name,
                p.get("use_recommended_resin")
                    .and_then(Value::as_bool)
                    .unwrap_or(true),
            ),
            None => Err("give name (find_printers lists them)".into()),
        },
        _ => Err(format!("no tool {name:?}; tools/list names them")),
    };
    Step::Done(r)
}

/// Mend the problems "Check before printing" finds ([`crate::print_fixes`]).
fn repair_print_problems(app: &mut App, p: &Value) -> Result<Value, String> {
    use crate::print_fixes::Fix;
    let can: Vec<Fix> = crate::panels::print_checks(app)
        .iter()
        .filter_map(|c| c.fix)
        .collect();
    let fixes: Vec<Fix> = match p.get("fixes").and_then(Value::as_array) {
        Some(asked) => asked
            .iter()
            .map(|f| {
                let id = f.as_str().unwrap_or_default();
                Fix::from_id(id).ok_or_else(|| format!("no fix {id:?}"))
            })
            .collect::<Result<_, _>>()?,
        None => can.clone(),
    };
    let done = crate::print_fixes::run(app, &fixes);
    Ok(json!({
        "done": done,
        "selected": app.supports.edit.selected,
        "asked": fixes.iter().map(|f| f.id()).collect::<Vec<_>>(),
        "had_a_problem": fixes.iter().filter(|f| can.contains(f)).map(|f| f.id()).collect::<Vec<_>>(),
    }))
}

/// Type into the settings search, then answer with what the panel found
/// once it has been drawn.
fn search_settings(app: &mut App, ctx: &egui::Context, p: &Value) -> Step {
    let Some(query) = s(p, "query") else {
        return Step::Done(Err("give query (empty clears the search)".into()));
    };
    app.screen = crate::app::Screen::Prepare;
    app.search.set(query);
    ctx.request_repaint();
    // Drawn, and the control list made from that drawing.
    let due = app.agent.frames() + 3;
    Step::Wait(
        Duration::from_secs(10),
        Pace::Frames,
        Box::new(move |app, ctx| {
            if app.agent.frames() < due {
                ctx.request_repaint();
                return None;
            }
            Some(Ok(search_found(app)))
        }),
    )
}

/// What the settings search shows now.
pub fn search_found(app: &App) -> Value {
    let search = &app.search;
    if !search.searching() {
        return json!({"query": search.text, "found": [], "cleared": true});
    }
    let controls = app.agent.lock().tree.controls();
    let found: Vec<Value> = search
        .found
        .iter()
        .map(|f| {
            let mut v = json!({
                "name": f.name,
                "english": f.english,
                "boxes": f.boxes,
                "matched": if search.close { "close" } else { f.how.name() },
                "on_screen": f.rect.is_positive() && search.in_sight.is_some_and(|r| r.contains_rect(f.rect)),
            });
            // The row's control: the one the row named, else the first a
            // person can act on in it (a checkbox or button is its row).
            let own = f.control.map(|id| id.accesskit_id().0);
            let control = own
                .and_then(|node| controls.iter().find(|c| c.node == node))
                .or_else(|| {
                    controls.iter().find(|c| {
                        c.window.is_none()
                            && !c.in_menu
                            && c.role != accesskit::Role::Label
                            && c.is_interactive()
                            && f.rect
                                .expand(1.0)
                                .contains(egui::pos2(c.center()[0], c.center()[1]))
                    })
                });
            if let Some(c) = control {
                v["control"] = json!({"id": c.id, "name": c.name, "role": tree::role_name(c.role)});
            }
            v
        })
        .collect();
    let mut v = json!({"query": search.text, "found": found});
    if search.close && !search.found.is_empty() {
        v["close"] = json!(true);
    }
    if search.found.is_empty() {
        v["note"] = json!(format!(
            "No settings match '{}'. A model's own settings (Object, Orientation, Hollow) show only while a model is selected; the resin's settings are in Print settings (get_settings, or set_value with window \"Print settings\").",
            search.text.trim()
        ));
    }
    v
}

fn get_settings(app: &App, p: &Value) -> Result<Value, String> {
    let json = |v: Result<Value, serde_json::Error>| v.map_err(|e| e.to_string());
    match s(p, "which") {
        Some("printer") => Ok(json!({"printer": json(serde_json::to_value(&app.printer))?})),
        Some("resin") => Ok(json!({"resin": json(serde_json::to_value(&app.resin))?})),
        _ => Ok(json!({
            "printer": json(serde_json::to_value(&app.printer))?,
            "resin": json(serde_json::to_value(&app.resin))?,
        })),
    }
}

fn check_model(app: &App, p: &Value) -> Result<Value, String> {
    let id = u(p, "id").ok_or("give id")?;
    let o = app
        .scene
        .object(id)
        .ok_or_else(|| format!("no model {id}"))?;
    let r = rs_mesh::analyze(&o.mesh);
    // The file's mesh scaled as placed: volume and area as printed.
    let det = {
        let m = o.transform;
        let c = |k: usize| rs_mesh::Vec3::new(m.0[k][0], m.0[k][1], m.0[k][2]);
        c(0).dot(c(1).cross(c(2))).abs()
    };
    Ok(json!({
        "id": id,
        "name": o.name,
        "watertight": r.is_closed(),
        "triangles": r.triangles,
        "vertices": r.vertices,
        "shells": r.components,
        "open_edges": r.open_edges,
        "open_edge_loops": r.boundary_loops,
        "non_manifold_edges": r.non_manifold_edges,
        "flipped_edges": r.inconsistent_edges,
        "degenerate_triangles": r.degenerate_triangles,
        "duplicate_triangles": r.duplicate_triangles,
        "volume_mm3": round(r.signed_volume.abs() * det),
        "inside_out": r.signed_volume < 0.0,
    }))
}

fn read_log(p: &Value) -> Result<Value, String> {
    let dir = crate::logs::dir().ok_or("this Mac has no folder for log files")?;
    let lines = u(p, "lines").unwrap_or(200).clamp(1, 5000) as usize;
    crate::logs::read(&dir, s(p, "file"), lines, s(p, "contains"))
}

// ----- parameters ------------------------------------------------------------

fn f(p: &Value, k: &str) -> Option<f64> {
    p.get(k).and_then(Value::as_f64)
}

fn u(p: &Value, k: &str) -> Option<u64> {
    p.get(k).and_then(Value::as_u64)
}

fn s<'a>(p: &'a Value, k: &str) -> Option<&'a str> {
    p.get(k).and_then(Value::as_str)
}

fn b(p: &Value, k: &str) -> bool {
    p.get(k).and_then(Value::as_bool).unwrap_or(false)
}

fn nums<const N: usize>(p: &Value, k: &str) -> Result<Option<[f64; N]>, String> {
    let Some(v) = p.get(k) else { return Ok(None) };
    let a: Vec<f64> = v
        .as_array()
        .map(|a| a.iter().filter_map(Value::as_f64).collect())
        .unwrap_or_default();
    a.try_into()
        .map(Some)
        .map_err(|_| format!("{k} takes {N} numbers"))
}

fn point(p: &Value) -> Option<Pos2> {
    Some(Pos2::new(f(p, "x")? as f32, f(p, "y")? as f32))
}

fn modifiers(p: &Value) -> Result<Modifiers, String> {
    let mut m = Modifiers::NONE;
    for k in p
        .get("modifiers")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        add_modifier(&mut m, k.as_str().unwrap_or_default())?;
    }
    Ok(m)
}

fn add_modifier(m: &mut Modifiers, name: &str) -> Result<(), String> {
    match name.to_lowercase().as_str() {
        "cmd" | "command" | "meta" | "super" => {
            m.mac_cmd = true;
            m.command = true;
        }
        "ctrl" | "control" => m.ctrl = true,
        "shift" => m.shift = true,
        "alt" | "option" | "opt" => m.alt = true,
        other => return Err(format!("no modifier key {other:?}")),
    }
    Ok(())
}

fn button(p: &Value) -> Result<PointerButton, String> {
    match s(p, "button").unwrap_or("left") {
        "left" => Ok(PointerButton::Primary),
        "right" => Ok(PointerButton::Secondary),
        "middle" => Ok(PointerButton::Middle),
        other => Err(format!("no mouse button {other:?}")),
    }
}

/// The control the parameters name, if they name one; with
/// `wants_value`, one that takes a value comes before others of its name
/// (a check box and its number field share a label).
fn target(app: &App, p: &Value, wants_value: bool) -> Option<Result<Control, String>> {
    let (id, name) = (u(p, "id"), s(p, "name"));
    if id.is_none() && name.is_none() {
        return None;
    }
    let controls = app.agent.lock().tree.controls();
    let nth = u(p, "nth").unwrap_or(0) as usize;
    Some(tree::find(&controls, id, name, s(p, "window"), nth, wants_value).cloned())
}

/// A control or a window point.
fn place(app: &App, p: &Value) -> Result<(Pos2, Option<Control>), String> {
    match target(app, p, false) {
        Some(c) => {
            let c = c?;
            Ok((Pos2::from(c.center()), Some(c)))
        }
        None => point(p)
            .map(|q| (q, None))
            .ok_or_else(|| "give a control (id or name) or a point (x and y)".into()),
    }
}

fn usable(c: &Control) -> Result<(), String> {
    if c.enabled {
        Ok(())
    } else {
        Err(format!("{:?} is greyed out now", c.name))
    }
}

// ----- input -------------------------------------------------------------------

fn batch(events: Vec<Event>, modifiers: Modifiers) -> Batch {
    Batch { events, modifiers }
}

fn action(id: u64, action: Action, data: Option<ActionData>) -> Event {
    Event::AccessKitActionRequest(accesskit::ActionRequest {
        action,
        target_tree: accesskit::TreeId::ROOT,
        target_node: NodeId(id),
        data,
    })
}

fn press(pos: Pos2, button: PointerButton, pressed: bool, modifiers: Modifiers) -> Event {
    Event::PointerButton {
        pos,
        button,
        pressed,
        modifiers,
    }
}

fn mouse_click(pos: Pos2, button: PointerButton, double: bool, m: Modifiers) -> Vec<Batch> {
    let mut out = vec![batch(vec![Event::PointerMoved(pos)], m)];
    for _ in 0..if double { 2 } else { 1 } {
        out.push(batch(vec![press(pos, button, true, m)], m));
        out.push(batch(vec![press(pos, button, false, m)], m));
    }
    out
}

fn key_events(key: Key, m: Modifiers, pressed: bool) -> Vec<Event> {
    let mut out = Vec::new();
    // The window system also says Copy and Cut for their shortcuts.
    if pressed && m.command && !m.shift && !m.alt {
        match key {
            Key::C => out.push(Event::Copy),
            Key::X => out.push(Event::Cut),
            _ => {}
        }
    }
    out.push(Event::Key {
        key,
        physical_key: None,
        pressed,
        repeat: false,
        modifiers: m,
    });
    out
}

/// A shortcut like `cmd+shift+z`.
fn parse_keys(text: &str) -> Result<(Key, Modifiers), String> {
    let text = text.trim();
    // "cmd++" means the plus key.
    let (mods, key) = match text.strip_suffix("++") {
        Some(rest) => (rest, "Plus"),
        None => text.rsplit_once('+').unwrap_or(("", text)),
    };
    let mut m = Modifiers::NONE;
    for part in mods.split('+').map(str::trim).filter(|s| !s.is_empty()) {
        add_modifier(&mut m, part)?;
    }
    let alias = match key.to_lowercase().as_str() {
        "esc" => "Escape",
        "return" => "Enter",
        "del" => "Delete",
        "space" | " " => "Space",
        _ => key,
    };
    let key = Key::from_name(alias)
        .or_else(|| Key::from_name(&alias.to_uppercase()))
        .or_else(|| {
            let mut c = alias.chars();
            let first = c.next()?.to_uppercase().collect::<String>();
            Key::from_name(&(first + c.as_str()))
        })
        .ok_or_else(|| format!("no key named {key:?}"))?;
    Ok((key, m))
}

/// Deliver input, then answer once its effect has been drawn.
fn act(app: &App, batches: Vec<Batch>, mut then: impl FnMut(&mut App) -> Value + 'static) -> Step {
    let due = app.agent.send_input(batches);
    Step::Wait(
        Duration::from_secs(10),
        Pace::Frames,
        Box::new(move |app, _| (app.agent.frames() >= due).then(|| Ok(then(app)))),
    )
}

/// After an action: where the app is and what it said.
fn after(app: &App) -> Value {
    let mut v = json!({"screen": screen_name(app)});
    if let Some((m, err)) = &app.message {
        v["message"] = json!(m);
        if *err {
            v["error"] = json!(true);
        }
    }
    let busy = running(app);
    if !busy.is_empty() {
        v["busy"] = json!(busy);
    }
    if let Some(w) = waiting_file_window() {
        v["file_window"] = w;
    }
    v
}

/// The file window waiting for answer_file_window, if any.
fn waiting_file_window() -> Option<Value> {
    use crate::file_window::Pick;
    let pick = crate::file_window::waiting_for_agent()?;
    let wants = match pick {
        Pick::File => "one existing file",
        Pick::Files => "one or more existing files",
        Pick::Folder => "an existing folder",
        Pick::Save => "a new file to save to",
    };
    Some(json!({"waiting": true, "wants": wants, "answer_with": "answer_file_window"}))
}

fn answer_file_window(app: &App, p: &Value) -> Step {
    let paths: Vec<PathBuf> = p
        .get("paths")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_str().map(PathBuf::from))
        .collect();
    match crate::file_window::agent_answer(paths) {
        // A couple of frames for the app to take the answer and act on it.
        Ok(()) => act(
            app,
            vec![
                batch(Vec::new(), Modifiers::NONE),
                batch(Vec::new(), Modifiers::NONE),
            ],
            |app| after(app),
        ),
        Err(e) => Step::Done(Err(e)),
    }
}

/// How a click is made.
enum Press {
    Input(Vec<Batch>),
    /// On a control while a drop-down list or menu is open.
    WithListOpen(Control),
}

fn click(app: &App, p: &Value) -> Step {
    let r = (|| {
        let (pos, c) = place(app, p)?;
        let (button, double, m) = (button(p)?, b(p, "double"), modifiers(p)?);
        let plain = button == PointerButton::Primary && !double && m.is_none();
        Ok(match c {
            Some(c) => {
                usable(&c)?;
                // A text field takes the keyboard from a press of the
                // mouse, as a person's click gives it (Tab then moves on
                // from it rather than switching the steps).
                let typed = matches!(
                    c.role,
                    accesskit::Role::TextInput | accesskit::Role::MultilineTextInput
                );
                if !(plain && c.click) || typed {
                    Press::Input(mouse_click(pos, button, double, m))
                } else if egui::Popup::is_any_open(&app.ctx) {
                    Press::WithListOpen(c)
                } else {
                    Press::Input(vec![batch(vec![action(c.node, Action::Click, None)], m)])
                }
            }
            None => Press::Input(mouse_click(pos, button, double, m)),
        })
    })();
    match r {
        Ok(Press::Input(batches)) => act(app, batches, |app| after(app)),
        Ok(Press::WithListOpen(c)) => click_with_list_open(app, c),
        Err(e) => Step::Done(Err(e)),
    }
}

/// Click `c` while a drop-down list or menu is open, as a person does:
/// scroll it into view, then press the mouse where it now is. An open list
/// closes on a pointer click (after a pick, or a click elsewhere); the
/// accessibility press is not one and would leave it open.
fn click_with_list_open(app: &App, c: Control) -> Step {
    // The scroll, and a frame for the control to be drawn where it went.
    let mut due = app.agent.send_input(vec![
        batch(
            vec![action(c.node, Action::ScrollIntoView, None)],
            Modifiers::NONE,
        ),
        batch(Vec::new(), Modifiers::NONE),
    ]);
    let mut pressed = false;
    Step::Wait(
        Duration::from_secs(10),
        Pace::Frames,
        Box::new(move |app, _| {
            if app.agent.frames() < due {
                return None;
            }
            if pressed {
                return Some(Ok(after(app)));
            }
            let now = app.agent.lock().tree.controls();
            let Some(now) = now.iter().find(|k| k.id == c.id) else {
                return Some(Err(format!("{:?} went away before the click", c.name)));
            };
            let at = Pos2::from(now.center());
            due = app.agent.send_input(mouse_click(
                at,
                PointerButton::Primary,
                false,
                Modifiers::NONE,
            ));
            pressed = true;
            None
        }),
    )
}

fn set_value(app: &App, p: &Value) -> Step {
    let r = (|| {
        let c = target(app, p, true).ok_or("give the control's id or name")??;
        usable(&c)?;
        if !c.set_value {
            return Err(format!(
                "{:?} takes no value; click it or type_text into it",
                c.name
            ));
        }
        let data = match p.get("value") {
            Some(Value::Number(n)) => ActionData::NumericValue(n.as_f64().unwrap_or_default()),
            // A number field reads text as typing into it does (a decimal
            // comma too); other text is refused, not dropped.
            Some(Value::String(t)) if c.number.is_some() => match crate::limits::parse(t) {
                Some(n) => ActionData::NumericValue(n),
                None => {
                    return Err(format!(
                        "{t:?} is not a number; {:?} takes a number, such as 1.5",
                        c.name
                    ));
                }
            },
            Some(Value::String(t)) => ActionData::Value(t.as_str().into()),
            _ => return Err("value must be a number or text".into()),
        };
        Ok((c.id, c.node, data))
    })();
    let (id, node, data) = match r {
        Ok(x) => x,
        Err(e) => return Step::Done(Err(e)),
    };
    let asked = match &data {
        ActionData::NumericValue(n) => Some(*n),
        _ => None,
    };
    let batches = vec![batch(
        vec![action(node, Action::SetValue, Some(data))],
        Modifiers::NONE,
    )];
    act(app, batches, move |app| {
        let mut v = after(app);
        let controls = app.agent.lock().tree.controls();
        if let Some(c) = controls.iter().find(|c| c.id == id) {
            v["control"] = c.to_json();
            // Kept to the field's limits, as for a person typing.
            if let (Some(n), Some(x), Some([lo, hi])) = (asked, c.number, c.range)
                && (n - x).abs() > 1e-9 * n.abs().max(1.0)
            {
                let (above, below) = (x >= hi, x <= lo);
                let [n, x, lo, hi] = [n, x, lo, hi].map(tree::short_text);
                v["limited"] = json!(if above {
                    format!("{n} is above the highest allowed, {hi}; set to {x}")
                } else if below {
                    format!("{n} is below the lowest allowed, {lo}; set to {x}")
                } else {
                    format!("set to {x}")
                });
            }
        }
        v
    })
}

fn type_text(app: &App, p: &Value) -> Step {
    let r = (|| {
        let text = s(p, "text").ok_or("give text")?.to_string();
        let mut batches = Vec::new();
        if let Some(c) = target(app, p, true) {
            let c = c?;
            usable(&c)?;
            batches.push(batch(
                vec![action(c.node, Action::Focus, None)],
                Modifiers::NONE,
            ));
        }
        if b(p, "replace") {
            let m = Modifiers::MAC_CMD | Modifiers::COMMAND;
            batches.push(batch(key_events(Key::A, m, true), m));
            batches.push(batch(key_events(Key::A, m, false), m));
        }
        batches.push(batch(vec![Event::Text(text)], Modifiers::NONE));
        Ok(batches)
    })();
    match r {
        Ok(batches) => act(app, batches, |app| after(app)),
        Err(e) => Step::Done(Err(e)),
    }
}

fn press_key(app: &App, p: &Value) -> Step {
    let r = (|| {
        let (key, m) = parse_keys(s(p, "keys").ok_or("give keys, e.g. 'cmd+z'")?)?;
        let repeat = u(p, "repeat").unwrap_or(1).clamp(1, 100);
        let mut batches = Vec::new();
        for _ in 0..repeat {
            batches.push(batch(key_events(key, m, true), m));
            batches.push(batch(key_events(key, m, false), m));
        }
        Ok(batches)
    })();
    match r {
        Ok(batches) => act(app, batches, |app| after(app)),
        Err(e) => Step::Done(Err(e)),
    }
}

fn scroll(app: &App, p: &Value) -> Step {
    let r = (|| {
        let (pos, c) = place(app, p)?;
        let (dx, dy) = (f(p, "dx").unwrap_or(0.0), f(p, "dy").unwrap_or(0.0));
        if let Some(c) = &c
            && dx == 0.0
            && dy == 0.0
        {
            return Ok(vec![batch(
                vec![action(c.node, Action::ScrollIntoView, None)],
                Modifiers::NONE,
            )]);
        }
        let m = modifiers(p)?;
        Ok(vec![
            batch(vec![Event::PointerMoved(pos)], m),
            batch(
                vec![Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: Vec2::new(dx as f32, dy as f32),
                    phase: egui::TouchPhase::Move,
                    source: egui::MouseWheelSource::Unknown,
                    modifiers: m,
                }],
                m,
            ),
        ])
    })();
    match r {
        Ok(batches) => act(app, batches, |app| after(app)),
        Err(e) => Step::Done(Err(e)),
    }
}

fn drag(app: &App, p: &Value) -> Step {
    let r = (|| {
        let from = nums::<2>(p, "from")?.ok_or("give from: [x, y]")?;
        let to = nums::<2>(p, "to")?.ok_or("give to: [x, y]")?;
        let (button, m) = (button(p)?, modifiers(p)?);
        let steps = u(p, "steps").unwrap_or(12).clamp(1, 200);
        let force = match f(p, "pressure") {
            Some(v) if (0.0..=1.0).contains(&v) => Some(v as f32),
            Some(_) => return Err("pressure is 0 to 1".to_string()),
            None => None,
        };
        let at = |t: f64| {
            Pos2::new(
                (from[0] + (to[0] - from[0]) * t) as f32,
                (from[1] + (to[1] - from[1]) * t) as f32,
            )
        };
        // A pen reports its force with touch events beside the pointer's.
        let pen = |pos: Pos2, phase: egui::TouchPhase| {
            force.map(|f| Event::Touch {
                device_id: egui::TouchDeviceId(0),
                id: egui::TouchId(0),
                phase,
                pos,
                force: Some(f),
            })
        };
        let with = |mut events: Vec<Event>, touch: Option<Event>| {
            events.extend(touch);
            events
        };
        let mut out = vec![
            batch(vec![Event::PointerMoved(at(0.0))], m),
            batch(
                with(
                    vec![press(at(0.0), button, true, m)],
                    pen(at(0.0), egui::TouchPhase::Start),
                ),
                m,
            ),
        ];
        for i in 1..=steps {
            let q = at(i as f64 / steps as f64);
            out.push(batch(
                with(vec![Event::PointerMoved(q)], pen(q, egui::TouchPhase::Move)),
                m,
            ));
        }
        out.push(batch(
            with(
                vec![press(at(1.0), button, false, m)],
                pen(at(1.0), egui::TouchPhase::End),
            ),
            m,
        ));
        Ok(out)
    })();
    match r {
        Ok(batches) => act(app, batches, |app| after(app)),
        Err(e) => Step::Done(Err(e)),
    }
}

fn hover(app: &App, p: &Value) -> Step {
    let pos = match place(app, p) {
        Ok((pos, _)) => pos,
        Err(e) => return Step::Done(Err(e)),
    };
    let due = app
        .agent
        .send_input(vec![batch(vec![Event::PointerMoved(pos)], Modifiers::NONE)]);
    // Tips show after the mouse rests a moment.
    let shown = Instant::now() + Duration::from_millis(700);
    Step::Wait(
        Duration::from_secs(10),
        Pace::Frames,
        Box::new(move |app, _| {
            (app.agent.frames() >= due && Instant::now() >= shown).then(|| Ok(after(app)))
        }),
    )
}

// ----- seeing --------------------------------------------------------------------

/// Where the plate's slice stands: `current` (the slice is of the plate
/// as it is now), `slicing` (it is being sliced), `out_of_date` (the
/// plate changed since its last slice: the Preview step slices it again),
/// `not_sliced`, `failed` or `cancelled` (of the plate as it is now).
/// Where the open plate's slice stands, as get_state's `slice_state` says:
/// current, slicing, failed, cancelled, out_of_date or not_sliced.
pub(crate) fn slice_state(app: &App) -> &'static str {
    let v = app.version;
    if crate::panels::current_slice(app).is_some() {
        "current"
    } else if app.slice_job.is_some() && app.slice_for == v {
        "slicing"
    } else if app.slice_failed == Some(v) {
        "failed"
    } else if app.slice_cancelled == Some(v) {
        "cancelled"
    } else if app.sliced.is_some() {
        "out_of_date"
    } else {
        "not_sliced"
    }
}

fn screen_name(app: &App) -> String {
    format!("{:?}", app.screen).to_lowercase()
}

/// Tasks running in the background.
pub fn running(app: &App) -> Vec<String> {
    // Every background job of this window, until its result is applied;
    // then the work that runs frame by frame instead.
    let mut out = crate::jobs::running(&app.ctx);
    let flags = [
        (
            crate::magic::running(app) || crate::typing::p_waiting(app),
            "Preparing everything",
        ),
        (
            app.orient.then_support.is_some(),
            "Orienting, then supporting",
        ),
        (crate::batch::is_running(app), "Slicing a batch"),
        (crate::panels::slice_due(app), "Slicing the plate"),
        (
            !app.supports.reseat.is_empty() || !app.supports.redo_auto.is_empty(),
            "Placing supports again after the model changed",
        ),
        (
            crate::support_filters::pending(app),
            "Checking for supports through the model",
        ),
        (
            crate::model_ops::suction_check_due(app),
            "Checking drain holes and suction cups",
        ),
        (app.plate_export.is_some(), "Exporting plates"),
        (
            crate::all_plates::looks_pending(app),
            "Drawing the other plates",
        ),
        // The view gliding to a new framing (Home, fit, another plate):
        // a screenshot waits for where it ends.
        (app.camera_move.is_some(), "Moving the view"),
        (
            crate::file_window::is_open(),
            "A file window is open (a person must answer it)",
        ),
    ];
    out.extend(flags.iter().filter(|f| f.0).map(|f| f.1.to_string()));
    // P's last step, as its status bar shows it.
    if let Some(stage) = crate::magic::finishing(app) {
        out.push(stage.name().to_string());
    }
    out
}

fn round(x: f64) -> f64 {
    (x * 1000.0).round() / 1000.0
}

fn v3(v: Vec3) -> [f64; 3] {
    [round(v.x), round(v.y), round(v.z)]
}

/// Where a plate point (mm) shows in the window, if in front of the camera.
pub fn project(app: &App, p: Vec3) -> Option<Pos2> {
    let rect = app.view_rect?;
    let vp = app.viewport.as_ref()?;
    let aspect = f64::from(rect.width()) / f64::from(rect.height().max(1.0));
    let m = vp.camera.view_proj(aspect);
    let c = [0, 1, 3].map(|r| m.0[r][0] * p.x + m.0[r][1] * p.y + m.0[r][2] * p.z + m.0[r][3]);
    if c[2] <= 0.0 {
        return None;
    }
    let (x, y) = (c[0] / c[2], c[1] / c[2]);
    Some(Pos2::new(
        rect.left() + ((x + 1.0) / 2.0) as f32 * rect.width(),
        rect.top() + ((1.0 - y) / 2.0) as f32 * rect.height(),
    ))
}

/// Where drain hole `o` goes into its model (on the plate), which way, and
/// its settings; `None` for other objects.
fn hole_entry(
    app: &App,
    o: &rs_scene::SceneObject,
) -> Option<(Vec3, Vec3, crate::copy_settings::HoleSettings)> {
    if o.kind != ObjectKind::Hole || !app.scene.attached.contains_key(&o.id) {
        return None;
    }
    let world = o.world_mesh();
    let s = crate::copy_settings::hole_settings(&world)?;
    let a = rs_hollow::hole_axis(&world)?;
    let inward = (a.end - a.start).normalized();
    Some((
        a.start + inward * rs_hollow::HOLE_OUTSIDE_MARGIN_MM,
        inward,
        s,
    ))
}

/// Drain holes whose entry point is in sight: a press there picks them.
fn holes_in_sight(app: &mut App) -> std::collections::HashSet<u64> {
    let entries: Vec<(u64, Pos2)> = app
        .scene
        .objects
        .iter()
        .filter_map(|o| {
            let (entry, ..) = hole_entry(app, o)?;
            let q = project(app, entry)?;
            app.view_rect
                .is_some_and(|r| r.contains(q))
                .then_some((o.id, q))
        })
        .collect();
    entries
        .into_iter()
        .filter(|&(id, q)| {
            ray(app, q)
                .and_then(|(o, dir)| app.pick(o, dir))
                .is_some_and(|(hit, ..)| hit == id)
        })
        .map(|(id, _)| id)
        .collect()
}

/// A drain hole's size and where it goes into its model (what the hole
/// list shows and a drag with the drain hole tool moves), on the plate;
/// where it shows when it is in sight.
fn drain_hole_json(
    app: &App,
    o: &rs_scene::SceneObject,
    in_sight: &std::collections::HashSet<u64>,
) -> Option<Value> {
    let (entry, inward, s) = hole_entry(app, o)?;
    let v3 = |p: Vec3| [round(p.x), round(p.y), round(p.z)];
    let mut v = json!({
        "entry_mm": v3(entry),
        "inward": v3(inward),
        "diameter_mm": round(s.diameter_mm),
        "depth_mm": round(s.depth_mm),
        "square": s.sides == 4,
    });
    if in_sight.contains(&o.id)
        && let Some(q) = project(app, entry)
    {
        v["entry_on_screen"] = json!([q.x.round(), q.y.round()]);
    }
    if app.picked_hole() == Some(o.id) {
        v["picked"] = json!(true);
    }
    if let Some((_, _, reach)) = crate::model_ops::current_hole_problems(app)
        .iter()
        .find(|(h, _, _)| *h == o.id)
    {
        v["problem"] = match *reach {
            rs_hollow::HoleReach::Short { short_mm } => {
                json!({"kind": "short_of_hollow", "short_mm": round(short_mm)})
            }
            rs_hollow::HoleReach::Misses => json!({"kind": "misses_model"}),
            rs_hollow::HoleReach::AwayFromHollow | rs_hollow::HoleReach::Opens => {
                json!({"kind": "away_from_hollow"})
            }
        };
        v["problem"]["message"] = json!(crate::model_ops::hole_problem_text(*reach));
    }
    Some(v)
}

/// A hollowed model's hollowing: how it was made and what it removed.
fn hollow_json(o: &rs_scene::SceneObject) -> Option<Value> {
    let inner = o.hollow_inner.as_ref()?;
    let removed = -inner.signed_volume() * o.transform.det3().abs();
    let mut v = json!({"cavity_mm3": round(removed)});
    if let Some(r) = &o.hollow_recipe {
        v["wall_mm"] = json!(round(r.wall_mm));
        if let Some(f) = &r.infill {
            let kind = ["pillars", "lattice", "dense_lattice"][usize::from(f.kind.min(2))];
            v["infill"] = json!({
                "kind": kind,
                "spacing_mm": round(f.interval_mm),
                "density_pct": round(f.density * 100.0),
            });
        }
        v["walls_hold"] = json!(r.holds_for(&o.transform));
    }
    Some(v)
}

fn state(app: &mut App, ctx: &egui::Context, in_sight: &std::collections::HashSet<u64>) -> Value {
    let outside = crate::edit::outside_now(app);
    // Supports cut back to the plate's edge (they print; said so).
    let trimmed =
        crate::supports::trimmed_note(app).map(|n| (n, crate::supports::shown(app).trimmed));
    let checks = crate::panels::print_checks(app);
    let problems: Vec<&String> = checks.iter().map(|c| &c.text).collect();
    let fixes: Vec<Value> = checks
        .iter()
        .filter_map(|c| {
            c.fix.map(|f| {
                json!({"problem": c.text, "fix": f.id(), "button": f.label(&app.settings.prefs.shortcuts)})
            })
        })
        .collect();
    let app = &*app;
    let models: Vec<Value> = app
        .scene
        .objects
        .iter()
        .filter(|o| o.kind != ObjectKind::Support)
        .map(|o| {
            let bb = o.world_bounds();
            let key = crate::supports::obj_key(o.id);
            let supports = app
                .scene
                .supports
                .iter()
                .filter(|s| s.object_id_tip.as_deref() == Some(key.as_str()))
                .count();
            let mut v = json!({
                "id": o.id,
                "name": o.name,
                "kind": format!("{:?}", o.kind).to_lowercase(),
                "size_mm": v3(bb.max - bb.min),
                "bounds_mm": [v3(bb.min), v3(bb.max)],
                "supports": supports,
            });
            if !o.visible {
                v["hidden"] = json!(true);
            }
            if app.is_selected(o.id) {
                v["selected"] = json!(true);
            }
            if outside.models.contains(&o.id) {
                v["outside"] = json!(true);
            }
            if let Some(parent) = app.scene.attached.get(&o.id) {
                v["attached_to"] = json!(parent);
            }
            if let Some(pl) = app.placements.get(&o.id) {
                v["position"] = json!(pl.pos.map(round));
                v["rotation"] = json!(pl.rot.map(round));
                v["scale"] = json!(pl.scale.map(round));
            }
            let c = (bb.min + bb.max) * 0.5;
            if let (Some(q), Some(r)) = (project(app, c), app.view_rect)
                && r.contains(q)
            {
                v["on_screen"] = json!([q.x.round(), q.y.round()]);
            }
            if !o.note.is_empty() {
                v["note"] = json!(o.note);
            }
            if let Some(h) = drain_hole_json(app, o, in_sight) {
                v["drain_hole"] = h;
            }
            if let Some(h) = hollow_json(o) {
                v["hollow"] = h;
            }
            if !o.hollow_blockers.is_empty() {
                v["keep_solid"] = json!(
                    o.hollow_blockers
                        .iter()
                        .map(|b| {
                            let (c, r) = b.on_plate(&o.transform);
                            json!({
                                "center_mm": v3(c),
                                "size_mm": round(2.0 * r),
                                "shape": format!("{:?}", b.shape).to_lowercase(),
                            })
                        })
                        .collect::<Vec<_>>()
                );
            }
            if !o.interior && o.kind == ObjectKind::Model {
                v["solid_inside"] = json!(true);
            }
            v
        })
        .collect();
    let mut v = json!({
        "tab": {
            "number": app.tabs.current + 1,
            "name": crate::tabs::name(app, app.tabs.current),
            "of": app.tabs.count(),
        },
        "screen": screen_name(app),
        "tool": format!("{:?}", app.tool),
        "printer": app.printer.name,
        "print_file": {
            "format": crate::print_files::format_of(&app.printer).name,
            "ending": crate::print_files::ending(&app.printer),
        },
        "resin": app.resin.identity(),
        "resin_proven": app.resin.proven,
        // The maker's recommended settings for this printer, when the app
        // has them (the printer card's "Use the maker's settings" uses them).
        "resin_recommended": crate::settings_ui::makers_resin(&app.printer.name).map(|r| json!({
            "resin": r.identity(),
            "in_use": app.settings.resin_selected() == &crate::settings_ui::ProfileRef::Builtin(r.identity()),
            "note": r.comment,
        })),
        "models": models,
        "supports": app.scene.supports.len(),
        "support_preset": {
            "in_use": crate::support_presets::in_use(app),
            "modified": crate::support_presets::modified(app),
        },
        "window": [ctx.content_rect().width().round(), ctx.content_rect().height().round()],
        "font": crate::ui_kit::tokens::fonts::typeface(ctx).name(),
        "sidebar": crate::sidebar::state(app, ctx),
    });
    if let Some(setup) = crate::onboarding::state(app) {
        v["setup"] = setup;
    }
    if let Some(tour) = crate::tour::state(app) {
        v["tour"] = tour;
    }
    if app.search.searching() {
        v["settings_search"] = json!({"query": app.search.text, "found": app.search.found.len()});
    }
    // The move, rotate or scale tool's grips: where to take each with
    // `drag` (a drag anywhere else turns the view).
    if let Some(view) = app.view_rect
        && app.screen != crate::app::Screen::Preview
    {
        let grips: Vec<Value> = crate::view_tools::grips(app, view)
            .iter()
            .filter_map(|g| {
                let at = crate::view_tools::take_point(app, view, g)?;
                Some(json!({"name": grip_name(g.kind, g.axis), "at": [at.x.round(), at.y.round()]}))
            })
            .collect();
        if !grips.is_empty() {
            v["grips"] = json!(grips);
        }
    }
    // The plate strip: each plate's number, name and models; the current
    // one is the plate the rest of this state is about.
    if app.plates.count() > 1 {
        v["plates"] = plate_list(app);
    }
    // Settings that change from a height up (layer zones).
    if !app.resin.height_ranges.is_empty() {
        v["height_ranges"] = json!(app.resin.height_ranges);
    }
    if let Some(r) = app.view_rect {
        v["view_3d"] = json!([r.left(), r.top(), r.right(), r.bottom()].map(f32::round));
    }
    // The 3-D view's camera: its angle, lens and, when it looks from one
    // of the view pad's sides, edges or corners, which (as its button's
    // name, to click).
    if let Some(vp) = &app.viewport {
        let c = &vp.camera;
        v["view_angle"] = json!({
            "yaw": round(c.yaw),
            "pitch": round(c.pitch),
            "perspective": !c.ortho,
            "upside_down": c.upside_down,
            "looking_from": crate::view_tools::looking_from(c)
                .map(|s| crate::view_tools::view_name(s.dir)),
        });
    }
    let controls = app.agent.lock().tree.controls();
    if let Some(c) = controls.iter().find(|c| c.focused) {
        v["focused"] = c.to_json();
    }
    let sel = &app.supports.edit.selected;
    if !sel.is_empty() {
        v["selected_supports"] = json!(sel.len());
    }
    if !app.scene.supports.is_empty() {
        v["supports_through_model"] = json!({
            "ids": app.supports.edit.inside,
            "up_to_date": crate::support_filters::checked_now(app),
        });
    }
    if let Some(s) = &app.sliced {
        v["sliced"] = json!({
            "layers": s.layers.len(),
            "current_layer": app.layer,
            "height_mm": round(s.layers.last().map_or(0.0, |l| l.top_z_mm)),
            "print_time_s": s.print_time_s,
            "resin_ml": round(s.volume_mm3 / 1000.0),
            "resin_cost": round(s.resin_cost),
            "currency": s.currency,
            "unsupported_starts": s.islands_z.len(),
            "unsupported_start_heights_mm": s
                .islands_z
                .iter()
                .take(100)
                .map(|&z| round(z))
                .collect::<Vec<_>>(),
            "up_to_date": s.version == app.version,
        });
    }
    v["slice_state"] = json!(slice_state(app));
    if let Some(p) = &app.project_path {
        v["project"] = json!(p);
    }
    if let Some(p) = app.printer_ui.state_json() {
        v["network_printer"] = p;
        // Sending is blocked while it is not the printer chosen.
        if let Some(m) = crate::printer_match::mismatch(app) {
            v["network_printer"]["not_the_printer_chosen"] = json!({
                "connected": m.connected,
                "chosen": m.chosen,
                "why": m.why(),
                "switch_back_to": m.back.as_ref().map(|e| e.name()),
            });
        }
    }
    if let Some(c) = app.printer_ui.camera.state() {
        v["camera"] = c;
    }
    if let Some(u) = crate::usb_print::state(app) {
        v["usb_print"] = u;
    }
    if let Some(c) = crate::usb_control::state(app) {
        v["usb_control"] = c;
    }
    if let Some(b) = crate::batch::state(app) {
        v["batch"] = b;
    }
    if let Some(m) = crate::mask_measure::state(app) {
        v["mask_measuring"] = m;
    }
    if !app.plate_warnings.is_empty() {
        v["warnings"] = json!(app.plate_warnings);
    }
    let cups = crate::model_ops::current_cups(app);
    if !cups.is_empty() {
        v["suction_cups"] = json!(
            cups.iter()
                .enumerate()
                .map(|(k, (model, c))| {
                    let mut j = json!({
                        "cup": k + 1,
                        "model": model,
                        "largest_area_mm2": round(c.max_area_mm2),
                        "largest_at_mm": round(c.max_area_z),
                        "from_mm": round(c.z_min),
                        "to_mm": round(c.z_max),
                        "closed": c.enclosed,
                    });
                    if k < 10 {
                        j["vent_button"] =
                            json!(crate::i18n::trf("Add drain hole to cup {}", &[&(k + 1)]));
                    }
                    j
                })
                .collect::<Vec<_>>()
        );
    }
    if let Some(p) = crate::problems::state(app) {
        v["problems"] = p;
    }
    if !problems.is_empty() {
        v["print_problems"] = json!(problems);
    }
    if !fixes.is_empty() {
        v["print_fixes"] = json!(fixes);
    }
    v["print_journal"] = crate::journal::state(app);
    if let Some(c) = crate::support_check::state(app) {
        v["support_check"] = c;
    }
    v["support_density"] = crate::supports::density_state(app);
    if let Some(why) = outside.refusal() {
        let names = ["-x", "+x", "-y", "+y", "below the plate", "top"];
        v["outside"] = json!({
            "models": outside.models,
            "too_big": outside.too_big,
            "supports_or_raft": outside.supports,
            "sides": names
                .iter()
                .zip(outside.sides)
                .filter(|(_, past)| *past)
                .map(|(n, _)| *n)
                .collect::<Vec<_>>(),
            "not_sliced_because": why,
        });
    }
    if let Some((note, (count, by))) = &trimmed {
        v["supports_trimmed"] = json!({
            "count": count,
            "up_to_mm": (by * 100.0).round() / 100.0,
            "message": note,
        });
    }
    if let [a, b] = app.measure.as_slice() {
        let d = *b - *a;
        let (from, to) = ([a.x, a.y, a.z].map(round), [b.x, b.y, b.z].map(round));
        let along = [d.x.abs(), d.y.abs(), d.z.abs()].map(round);
        v["measure"] = json!({
            "from_mm": from,
            "to_mm": to,
            "distance_mm": round(d.length()),
            "dx_dy_dz_mm": along,
        });
    }
    let c = crate::agent::connection(app);
    if !c.is_null() {
        v["connection"] = c;
    }
    let m = after(app);
    for k in ["message", "error", "busy", "file_window"] {
        if let Some(x) = m.get(k) {
            v[k] = x.clone();
        }
    }
    v
}

fn controls(app: &App, p: &Value) -> Value {
    let text = s(p, "text").map(str::to_lowercase);
    let role = s(p, "role");
    let all = b(p, "all");
    let limit = u(p, "limit").unwrap_or(200) as usize;
    let list = app.agent.lock().tree.controls();
    let hits: Vec<Value> = list
        .iter()
        .filter(|c| all || c.is_interactive())
        .filter(|c| {
            text.as_ref().is_none_or(|t| {
                c.name.to_lowercase().contains(t)
                    || c.value
                        .as_ref()
                        .is_some_and(|v| v.to_lowercase().contains(t))
            })
        })
        .map(Control::to_json)
        .filter(|c| role.is_none_or(|r| c["role"] == r))
        .collect();
    let total = hits.len();
    let mut v = json!({"controls": hits.into_iter().take(limit).collect::<Vec<_>>()});
    if total > limit {
        v["more"] = json!(total - limit);
    }
    v
}

fn supports(app: &App, p: &Value) -> Value {
    let keys: std::collections::HashMap<String, u64> = app
        .scene
        .objects
        .iter()
        .map(|o| (crate::supports::obj_key(o.id), o.id))
        .collect();
    let model = u(p, "model");
    let offset = u(p, "offset").unwrap_or(0) as usize;
    let limit = u(p, "limit").unwrap_or(200) as usize;
    let all: Vec<_> = app
        .scene
        .supports
        .iter()
        .map(|s| {
            let owner = s.object_id_tip.as_ref().and_then(|k| keys.get(k)).copied();
            (s, owner)
        })
        .filter(|(_, owner)| model.is_none() || *owner == model)
        .collect();
    let total = all.len();
    let page: Vec<Value> = all
        .into_iter()
        .skip(offset)
        .take(limit)
        .map(|(s, owner)| {
            let mut v = json!({
                "id": s.id,
                "model": owner,
                "kind": format!("{:?}", s.kind).to_lowercase(),
                "tip": s.tip.map(round),
                "base": s.base.map(round),
            });
            // The tip's contact size, which tells light from heavy supports.
            if let Some(tip) = s.settings.as_ref().and_then(|t| t.tip.as_ref()) {
                v["contact_diameter"] = json!(round(tip.point_diameter));
            }
            // How much the model needs the tip, percent, as placement rated it.
            if let Some(n) = s.need.filter(|_| s.auto) {
                v["need_pct"] = json!((n * 100.0).round());
            }
            for (on, k) in [
                (s.base_on_model, "base_on_model"),
                (s.in_fill, "in_hollow"),
                (s.mini, "mini"),
                (s.straight, "straight"),
                (s.vertical, "vertical"),
                (s.auto, "auto"),
                (app.supports.edit.selected.contains(&s.id), "selected"),
                (crate::support_filters::hidden(app, s), "hidden"),
            ] {
                if on {
                    v[k] = json!(true);
                }
            }
            let tags = crate::support_tags::tags_of(s);
            if !tags.is_empty() {
                v["tags"] = json!(tags);
            }
            // A selected support's bends, which drag like its tip and base.
            if app.supports.edit.selected.contains(&s.id) {
                use crate::support_drag::SupportPart;
                let parts = crate::support_drag::draggable(s);
                if parts.contains(&SupportPart::TipJoin) {
                    let (tip_join, base_join) = crate::support_drag::bends(app, s);
                    let at = |p: Vec3| json!([p.x, p.y, p.z].map(round));
                    v["tip_join"] = at(tip_join);
                    if parts.contains(&SupportPart::BaseJoin) {
                        v["base_join"] = at(base_join);
                    }
                }
            }
            v
        })
        .collect();
    json!({
        "total": total,
        "supports": page,
    })
}

/// The ray into the 3-D view through a window point.
fn ray(app: &App, q: Pos2) -> Option<(Vec3, Vec3)> {
    let rect = app.view_rect.filter(|r| r.contains(q))?;
    let vp = app.viewport.as_ref()?;
    let aspect = f64::from(rect.width()) / f64::from(rect.height().max(1.0));
    let ndc = [
        f64::from((q.x - rect.left()) / rect.width() * 2.0 - 1.0),
        f64::from(1.0 - (q.y - rect.top()) / rect.height() * 2.0),
    ];
    Some(vp.camera.ray(ndc, aspect))
}

fn what_is_at(app: &mut App, p: &Value) -> Reply {
    let q = point(p).ok_or("give x and y")?;
    // The smallest control there; in the 3-D view itself, what it shows.
    let controls = app.agent.lock().tree.controls();
    let area = |c: &Control| (c.rect[2] - c.rect[0]) * (c.rect[3] - c.rect[1]);
    let over = controls
        .iter()
        .filter(|c| c.rect[0] <= q.x && q.x <= c.rect[2] && c.rect[1] <= q.y && q.y <= c.rect[3])
        .min_by(|a, b| area(a).total_cmp(&area(b)));
    if let Some(c) = over
        && c.role != accesskit::Role::Canvas
    {
        return Ok(json!({"control": c.to_json()}));
    }
    // A grip of the move, rotate or scale tool: dragging it changes the
    // selection; a drag anywhere else turns the view.
    if let Some(view) = app.view_rect
        && app.screen != crate::app::Screen::Preview
        && let Some((g, _)) = crate::view_tools::grip_at(app, view, q)
    {
        return Ok(json!({"grip": grip_name(g.kind, g.axis)}));
    }
    let Some((o, dir)) = ray(app, q) else {
        return Ok(json!({"nothing": true}));
    };
    let model = app
        .pick(o, dir)
        .map(|(id, hit, n)| (id, hit, n, (hit - o).length()));
    let support = crate::supports::pick(app, o, dir);
    if let Some((i, t)) = support
        && model.is_none_or(|m| t < m.3)
        && let Some(s) = app.scene.supports.get(i)
    {
        return Ok(json!({"support": s.id, "point_mm": v3(o + dir * t)}));
    }
    if let Some((id, hit, n, _)) = model {
        let id = app.scene.attached.get(&id).copied().unwrap_or(id);
        let name = app.scene.object(id).map(|o| o.name.clone());
        return Ok(json!({"model": id, "name": name, "point_mm": v3(hit), "normal": v3(n)}));
    }
    // The plate, where the ray meets z = 0.
    if dir.z.abs() > 1e-9 {
        let t = -o.z / dir.z;
        if t > 0.0 {
            return Ok(json!({"plate_mm": v3(o + dir * t)}));
        }
    }
    Ok(json!({"nothing": true}))
}

/// What agents call a grip of the move, rotate or scale tool.
pub fn grip_name(kind: crate::view_tools::GripKind, axis: usize) -> String {
    use crate::view_tools::GripKind as G;
    let a = ["X", "Y", "Z"][axis.min(2)];
    match kind {
        G::Move => format!("Move arrow {a}"),
        G::Rotate => format!("Rotate ring {a}"),
        G::Scale => format!("Scale handle {a}"),
        G::Plane => "Move square XY".into(),
        G::Uniform => "Scale box (all axes)".into(),
    }
}

fn point_on_screen(app: &App, p: &Value) -> Reply {
    let (Some(x), Some(y), Some(z)) = (f(p, "x"), f(p, "y"), f(p, "z")) else {
        return Err("give x, y and z in mm".into());
    };
    let q = project(app, Vec3::new(x, y, z)).ok_or("behind the camera or no 3-D view")?;
    let visible = app.view_rect.is_some_and(|r| r.contains(q));
    Ok(json!({"x": q.x.round(), "y": q.y.round(), "in_view": visible}))
}

/// A picture as PNG for an agent: rows of RGBA, shrunk to fit `max`.
fn png(rgba: &[u8], w: usize, h: usize, max: usize) -> (Vec<u8>, usize, usize, usize) {
    let factor = w.max(h).div_ceil(max.max(1)).max(1);
    let (ow, oh) = (w.div_ceil(factor), h.div_ceil(factor));
    let mut out = vec![0u8; ow * oh * 4];
    for oy in 0..oh {
        for ox in 0..ow {
            let mut acc = [0u32; 4];
            let mut n = 0;
            for y in oy * factor..((oy + 1) * factor).min(h) {
                for x in ox * factor..((ox + 1) * factor).min(w) {
                    let i = (y * w + x) * 4;
                    for (a, v) in acc.iter_mut().zip(&rgba[i..i + 4]) {
                        *a += u32::from(*v);
                    }
                    n += 1;
                }
            }
            let o = (oy * ow + ox) * 4;
            for (k, a) in acc.iter().enumerate() {
                out[o + k] = (a / n.max(1)) as u8;
            }
        }
    }
    let png = rs_camera::png::encode_rgba(ow as u32, oh as u32, &out);
    (png, ow, oh, factor)
}

fn screenshot(app: &App, ctx: &egui::Context, p: &Value) -> Step {
    let region = match nums::<4>(p, "region") {
        Ok(r) => r,
        Err(e) => return Step::Done(Err(e)),
    };
    let max = u(p, "max_size").unwrap_or(1280).max(64) as usize;
    let shared = app.agent.shared.clone();
    shared.lock().unwrap_or_else(|e| e.into_inner()).picture = None;
    let wake = ctx.clone();
    ctx.request_screenshot(move |img| {
        shared.lock().unwrap_or_else(|e| e.into_inner()).picture = Some(img);
        wake.request_repaint();
    });
    let ppp = ctx.pixels_per_point();
    Step::Wait(
        Duration::from_secs(10),
        Pace::Frames,
        Box::new(move |app, _| {
            let img: Arc<egui::ColorImage> = app.agent.lock().picture.take()?;
            Some(picture(&img, ppp, region, max))
        }),
    )
}

/// The window's picture, or a region of it (window points), for an agent.
fn picture(img: &egui::ColorImage, ppp: f32, region: Option<[f64; 4]>, max: usize) -> Reply {
    let [w, h] = img.resolution();
    let ppp = f64::from(ppp);
    let [l, t, r, b] = region.unwrap_or([0.0, 0.0, w as f64 / ppp, h as f64 / ppp]);
    let px = |v: f64, lim: usize| ((v * ppp).round().max(0.0) as usize).min(lim);
    let (x0, y0, x1, y1) = (px(l, w), px(t, h), px(r, w), px(b, h));
    if x1 <= x0 || y1 <= y0 {
        return Err("the region is empty or outside the window".into());
    }
    let mut rgba = Vec::with_capacity((x1 - x0) * (y1 - y0) * 4);
    for y in y0..y1 {
        for c in &img.pixels()[y * w + x0..y * w + x1] {
            rgba.extend_from_slice(&c.to_srgba_unmultiplied());
        }
    }
    let (data, ow, oh, factor) = png(&rgba, x1 - x0, y1 - y0, max);
    Ok(json!({
        "width": ow,
        "height": oh,
        "origin": [x0 as f64 / ppp, y0 as f64 / ppp],
        "points_per_pixel": factor as f64 / ppp,
        "png_base64": super::mcp::base64(&data),
    }))
}

fn layer_image(app: &App, p: &Value) -> Reply {
    let s = app.sliced.as_ref().ok_or(NOT_SLICED)?;
    let layer = u(p, "layer").map_or(app.layer, |l| l as usize);
    let encoded = s
        .encoded(layer)
        .ok_or_else(|| format!("layer {layer} of {}: layers count from 0", s.layers.len()))?;
    let crop = s.crop.ok_or("nothing is lit on any layer")?;
    let max = u(p, "max_size").unwrap_or(1024).max(64) as u32;
    let factor = crate::layer_image::factor_for(&crop, max);
    let (grey, [w, h]) = crate::layer_image::layer_grey(encoded, s.screen_width, crop, factor)?;
    let rgba: Vec<u8> = grey.iter().flat_map(|&g| [g, g, g, 255]).collect();
    let data = rs_camera::png::encode_rgba(w as u32, h as u32, &rgba);
    Ok(json!({
        "layer": layer,
        "layers": s.layers.len(),
        "top_mm": s.layers.get(layer).map(|l| round(l.top_z_mm)),
        "width": w,
        "height": h,
        "screen_pixels_per_pixel": factor,
        "png_base64": super::mcp::base64(&data),
    }))
}

// ----- doing ---------------------------------------------------------------------

fn undo(app: &mut App, p: &Value) -> Value {
    let steps = p
        .get("steps")
        .and_then(Value::as_u64)
        .unwrap_or(1)
        .clamp(1, 40);
    let redo = p.get("redo").and_then(Value::as_bool).unwrap_or(false);
    let mut done = Vec::new();
    for _ in 0..steps {
        let (undo, again) = app.next_steps();
        let Some(step) = (if redo { again } else { undo }) else {
            break;
        };
        if redo {
            app.redo();
        } else {
            app.undo();
        }
        done.push(step);
    }
    let (undo, again) = app.next_steps();
    let mut out = json!({
        "undo": undo,
        "redo": again,
        "slice_current": crate::panels::current_slice(app).is_some(),
    });
    out[if redo { "redone" } else { "undone" }] = json!(done);
    out
}

fn select(app: &mut App, p: &Value) -> Reply {
    if let Some(ids) = p.get("models").and_then(Value::as_array) {
        let ids: Vec<u64> = ids.iter().filter_map(Value::as_u64).collect();
        if let Some(bad) = ids.iter().find(|id| app.scene.object(**id).is_none()) {
            return Err(format!("no model {bad}"));
        }
        app.clear_selection();
        for (i, id) in ids.iter().enumerate() {
            app.click_select(*id, i > 0);
        }
    }
    if let Some(ids) = p.get("supports").and_then(Value::as_array) {
        let ids: Vec<String> = ids
            .iter()
            .filter_map(|v| v.as_str().map(str::to_string))
            .collect();
        if let Some(bad) = ids
            .iter()
            .find(|id| !app.scene.supports.iter().any(|s| &s.id == *id))
        {
            return Err(format!("no support {bad:?}"));
        }
        app.supports.edit.selected = ids.into_iter().collect();
    }
    Ok(json!({"models": app.selection(), "supports": app.supports.edit.selected.len()}))
}

fn set_model_placement(app: &mut App, p: &Value) -> Reply {
    let id = u(p, "id").ok_or("give the model's id")?;
    if !app.placements.contains_key(&id) {
        return Err(format!("no model {id} to place (get_state lists them)"));
    }
    // Reset model: back as it was opened, as the button does (one undo
    // step; the selection stays as it was).
    if b(p, "reset") {
        let was = (app.selected, app.extra_selected.clone());
        app.selected = Some(id);
        app.extra_selected.clear();
        app.reset_models();
        (app.selected, app.extra_selected) = was;
        let pl = app.placements[&id];
        return Ok(json!({
            "position": pl.pos.map(round),
            "rotation": pl.rot.map(round),
            "scale": pl.scale.map(round),
            "message": app.message.as_ref().map(|m| m.0.clone()),
        }));
    }
    let (pos, rot, scale) = (
        nums::<3>(p, "position")?,
        nums::<3>(p, "rotation")?,
        nums::<3>(p, "scale")?,
    );
    if scale.is_some_and(|s| s.iter().any(|v| !v.is_finite() || *v <= 0.0)) {
        return Err("scale must be above 0 (1 is the model's own size)".into());
    }
    if [pos, rot]
        .iter()
        .flatten()
        .any(|v| v.iter().any(|x| !x.is_finite()))
    {
        return Err("position and rotation must be numbers".into());
    }
    let before = app.placements[&id];
    // Kept to the Object panel's limits, saying which were reached.
    let mut limited = Vec::new();
    let mut keep = |name: &str, v: &mut f64, lim: crate::limits::Limit, unit: &'static str| {
        let c = lim.clamp(*v);
        if c != *v {
            let unit = crate::limits::Unit::Suffix(unit);
            limited.push(format!(
                "{name}: {}",
                crate::limits::limit_text(c >= lim.max, lim, unit, None)
            ));
            *v = c;
        }
    };
    let mut after = before;
    if let Some(mut v) = pos {
        let printer = [app.printer.size_x_mm, app.printer.size_y_mm];
        for k in 0..2 {
            let lim = crate::limits::position_mm(printer[k]);
            keep(["position x", "position y"][k], &mut v[k], lim, " mm");
        }
        let lim = crate::limits::lift_height_mm(app.printer.size_z_mm);
        keep("position z (lift)", &mut v[2], lim, " mm");
        after.pos = v;
    }
    if let Some(v) = rot {
        // A turn is never cut: whole turns come off (450° is 90°).
        after.rot = v.map(crate::limits::turn_deg);
    }
    if let Some(mut v) = scale {
        let size = app
            .scene
            .object(id)
            .map(|o| o.world_bounds().size())
            .unwrap_or(rs_mesh::Vec3::ZERO);
        for (k, d) in [size.x, size.y, size.z].into_iter().enumerate() {
            let pct = crate::limits::scale_pct(d, before.scale[k].abs() * 100.0);
            let lim = crate::limits::Limit::new(pct.min / 100.0, pct.max / 100.0);
            keep(["scale x", "scale y", "scale z"][k], &mut v[k], lim, "");
        }
        after.scale = v;
    }
    let (pos, rot, scale) = (
        pos.map(|_| after.pos),
        rot.map(|_| after.rot),
        scale.map(|_| after.scale),
    );
    // Only a real change is a step to undo, as in the Object panel.
    let changed = (after.pos, after.rot, after.scale) != (before.pos, before.rot, before.scale);
    if changed {
        app.checkpoint();
    }
    let pl = app.placements.get_mut(&id).expect("checked above");
    if let Some(v) = pos {
        pl.pos = v;
    }
    if let Some(v) = rot {
        pl.rot = v;
    }
    if let Some(v) = scale {
        pl.scale = v;
    }
    if changed {
        app.apply_placement(id);
    }
    let pl = app.placements[&id];
    let mut v = json!({
        "position": pl.pos.map(round),
        "rotation": pl.rot.map(round),
        "scale": pl.scale.map(round),
    });
    if !limited.is_empty() {
        v["limited"] = json!(limited);
    }
    Ok(v)
}

fn move_support(app: &mut App, p: &Value) -> Reply {
    let id = s(p, "id").ok_or("give the support's id")?;
    let tip = nums::<3>(p, "tip")?;
    let base = match p.get("base") {
        None => None,
        Some(v) => match v
            .as_array()
            .map(|a| a.iter().filter_map(Value::as_f64).collect::<Vec<_>>())
            .as_deref()
        {
            Some(&[x, y]) => Some([x, y, 0.0]),
            Some(&[x, y, z]) => Some([x, y, z]),
            _ => return Err("base takes 2 or 3 numbers".into()),
        },
    };
    if tip.is_none() && base.is_none() {
        return Err("give tip, base or both".into());
    }
    use crate::support_drag::{AGENT_SNAP_MM, MoveError};
    let (moved, poor) =
        crate::support_drag::move_support(app, id, tip, base).map_err(|e| match e {
            MoveError::NoSupport => format!("no support {id:?} (get_supports lists them)"),
            MoveError::Brace => {
                format!("support {id:?} is a brace: its ends stay on the supports it joins")
            }
            MoveError::NoBase => format!(
                "support {id:?} has no base to move: a mini, branch or brace stands where it is put"
            ),
            MoveError::NoSurface { tip } => format!(
                "no model surface within {AGENT_SNAP_MM} mm of the {}",
                if tip { "tip" } else { "base" }
            ),
        })?;
    let mut out = json!({
        "id": moved.id,
        "tip": moved.tip.map(round),
        "base": moved.base.map(round),
        "base_on_model": moved.base_on_model,
    });
    if let Some(poor) = poor {
        out["warning"] = json!(poor.text());
    }
    Ok(out)
}

fn open_files(app: &mut App, ctx: &egui::Context, p: &Value) -> Step {
    let paths: Vec<PathBuf> = p
        .get("paths")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_str().map(PathBuf::from))
        .collect();
    if paths.is_empty() {
        return Step::Done(Err("give paths".into()));
    }
    if let Some(missing) = paths.iter().find(|p| !p.is_file()) {
        return Step::Done(Err(format!("no file at {}", missing.display())));
    }
    use crate::project_import::{ProjectInto, would_ask};
    let into = match p.get("projects").and_then(Value::as_str) {
        None => None,
        Some(k) => match ProjectInto::from_key(k) {
            Some(c) if c != ProjectInto::Ask => Some(c),
            _ => {
                return Step::Done(Err(format!(
                    "projects must be onto_plates, new_plates or replace, not {k}"
                )));
            }
        },
    };
    if into.is_none() && would_ask(app, &paths) {
        return Step::Done(Err(
            "there are models on the plates: say where the project's models go with projects: \
             onto_plates (its plates onto these, in order), new_plates (after these) or replace"
                .into(),
        ));
    }
    // Files that open as something other than models, as open_paths_into
    // sends them, so the answer says where each went.
    let elsewhere: Vec<Value> = paths
        .iter()
        .filter_map(|p| {
            let went = if p.extension().is_some_and(|e| e.eq_ignore_ascii_case("png")) {
                "picture in Add shape or text, to be made solid"
            } else {
                return None;
            };
            Some(json!({"path": p.display().to_string(), "opened_as": went}))
        })
        .collect();
    let before: std::collections::HashSet<u64> = app.scene.objects.iter().map(|o| o.id).collect();
    // Files opened while an import runs wait for it: the answer comes
    // once both are in.
    let queued = app.import_job.is_some();
    let from = app.import_outcomes.count;
    app.open_paths_into(ctx, paths, into);
    Step::Wait(
        Duration::from_secs(600),
        Pace::Poll,
        Box::new(move |app, _| {
            if app.import_job.is_some() {
                return None;
            }
            let added: Vec<Value> = app
                .scene
                .objects
                .iter()
                .filter(|o| !before.contains(&o.id) && o.kind == ObjectKind::Model)
                .map(|o| json!({"id": o.id, "name": o.name}))
                .collect();
            let mut v = after(app);
            v["added"] = json!(added);
            if queued {
                v["queued"] = json!(
                    "an import was running: these files were imported after it, and added lists that import's models too"
                );
            }
            let mut failed = Vec::new();
            let mut notes = Vec::new();
            for o in app.import_outcomes.since(from) {
                let path = o.path.display().to_string();
                if let Some((reason, detail)) = &o.failed {
                    failed.push(json!({"path": path, "reason": reason, "detail": detail}));
                }
                if !o.notes.is_empty() {
                    notes.push(json!({"path": path, "notes": o.notes}));
                }
            }
            if !failed.is_empty() {
                v["failed"] = json!(failed);
            }
            if !notes.is_empty() {
                v["notes"] = json!(notes);
            }
            if !elsewhere.is_empty() {
                v["not_models"] = json!(elsewhere);
            }
            Some(Ok(v))
        }),
    )
}

/// A path a file may be written to.
fn writable(p: &Value) -> Result<PathBuf, String> {
    let path = PathBuf::from(s(p, "path").ok_or("give a path")?);
    if !path.is_absolute() {
        return Err("give an absolute path".into());
    }
    if path.parent().is_none_or(|d| !d.is_dir()) {
        return Err(format!("no folder for {}", path.display()));
    }
    if path.exists() && !b(p, "overwrite") {
        return Err(format!(
            "{} is already there; pass overwrite: true to replace it",
            path.display()
        ));
    }
    Ok(path)
}

/// The app's answer once it has said something about the work.
fn outcome(app: &App) -> Reply {
    match &app.message {
        Some((m, true)) => Err(m.clone()),
        _ => Ok(after(app)),
    }
}

fn export_print_file(app: &mut App, p: &Value) -> Step {
    let path = match writable(p) {
        Ok(x) => x,
        Err(e) => return Step::Done(Err(e)),
    };
    // A plate reaching outside the printer is not sliced (as by P and the
    // Preview step): say why rather than "not sliced".
    crate::supports::built(app);
    if let Some(why) = crate::edit::outside_now(app).refusal() {
        return Step::Done(Err(format!("{why}. Nothing was exported")));
    }
    let fresh = app
        .sliced
        .as_ref()
        .is_some_and(|s| s.version == app.version);
    if !fresh && app.slice_cancelled == Some(app.version) {
        return Step::Done(Err(
            "slicing was cancelled: click \"Slice again\" on the Export screen, then wait_until_idle"
                .into(),
        ));
    }
    match &app.sliced {
        None => return Step::Done(Err(NOT_SLICED.into())),
        Some(s) if s.version != app.version => {
            return Step::Done(Err(
                "the plate changed since it was sliced: open the Preview step and wait_until_idle"
                    .into(),
            ));
        }
        _ => {}
    }
    app.message = None;
    crate::panels::write_slices(app, &path);
    Step::Wait(
        Duration::from_secs(600),
        Pace::Poll,
        Box::new(move |app, _| app.work_job.is_none().then(|| outcome(app))),
    )
}

fn export_models(app: &mut App, p: &Value) -> Reply {
    let path = writable(p)?;
    app.message = None;
    crate::model_ops::export_to(app, &path, b(p, "original"));
    outcome(app)
}

fn save_project(app: &mut App, p: &Value) -> Reply {
    let path = writable(p)?;
    // As the Save window, which saves only projects.
    if !path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("rsproj"))
    {
        return Err(format!(
            "a project is saved as .rsproj; give a path ending in .rsproj, not {}",
            path.display()
        ));
    }
    app.message = None;
    let on = |k: &str| p.get(k).and_then(Value::as_bool).unwrap_or(false);
    // Saving a lite project over itself keeps it lite, as File › Save does.
    let lite = match p.get("lite").and_then(Value::as_bool) {
        Some(l) => l,
        None => !on("selection") && app.project_lite && app.project_path.as_ref() == Some(&path),
    };
    if on("selection") && lite {
        return Err("a lite project is the whole project: give lite or selection".into());
    }
    if on("selection") {
        app.save_selection_to(path);
    } else if lite {
        crate::watch::save_lite_to(app, path);
    } else {
        app.save_project_to(path);
    }
    outcome(app)
}

/// Each plate: number, name, models and supports, the current (live) one
/// marked, and where its middle is drawn from the live plate's (mm).
fn plate_list(app: &App) -> Value {
    let plates: Vec<Value> = app
        .plates
        .slots
        .iter()
        .enumerate()
        .map(|(i, slot)| {
            let scene = slot.as_ref().map_or(&app.scene, |p| &p.scene);
            let models = scene
                .objects
                .iter()
                .filter(|o| o.kind == ObjectKind::Model)
                .count();
            let mut p = json!({
                "number": i + 1,
                "models": models,
                "supports": scene.supports.len(),
                "drawn_at_mm": crate::all_plates::offset(app, i),
            });
            if let Some(name) = &scene.name {
                p["name"] = json!(name);
            }
            if slot.is_none() {
                p["current"] = json!(true);
            }
            p
        })
        .collect();
    json!(plates)
}

fn plates(app: &mut App, p: &Value) -> Reply {
    let n = app.plates.count();
    match s(p, "action").unwrap_or("list") {
        "list" => {}
        "open" => {
            let Some(i) = u(p, "plate").filter(|&i| i >= 1 && (i as usize) <= n) else {
                return Err(format!("open needs plate, from 1 to {n}"));
            };
            crate::all_plates::activate(app, i as usize - 1);
        }
        "next" => crate::all_plates::step(app, 1),
        "previous" => crate::all_plates::step(app, -1),
        "show_all" => crate::all_plates::fit_all(app),
        other => return Err(format!("no action {other:?}")),
    }
    Ok(json!({"plates": plate_list(app), "current": app.plates.current + 1}))
}

fn set_sidebar(app: &mut App, ctx: &egui::Context, p: &Value) -> Reply {
    let window_w = ctx.content_rect().width();
    if let Some(w) = f(p, "width") {
        let r = crate::sidebar::range(window_w);
        let w = w as f32;
        if !w.is_finite() || !r.contains(w) {
            return Err(format!(
                "width must be from {} to {} points in this window, not {w}",
                r.min, r.max
            ));
        }
        crate::sidebar::set_width(app, w, window_w);
    }
    if let Some(open) = p.get("open").and_then(Value::as_bool) {
        crate::sidebar::set_open(app, open);
    }
    Ok(crate::sidebar::state(app, ctx))
}

fn move_to_plate(app: &mut App, p: &Value) -> Reply {
    let n = app.plates.count();
    let dest = match p.get("plate") {
        Some(Value::String(w)) if w == "new" => crate::plates::Dest::New,
        Some(v) => match v.as_u64() {
            Some(i) if i >= 1 && (i as usize) <= n => crate::plates::Dest::Plate(i as usize - 1),
            _ => return Err(format!("plate must be from 1 to {n}, or \"new\"")),
        },
        None => return Err("move_to_plate needs plate".into()),
    };
    let ids: Vec<u64> = match p.get("models").and_then(Value::as_array) {
        Some(ids) => ids.iter().filter_map(Value::as_u64).collect(),
        None => crate::plates::selected_models(app),
    };
    if let Some(bad) = ids.iter().find(|id| app.scene.object(**id).is_none()) {
        return Err(format!(
            "no model {bad} on the current plate ({})",
            app.plates.current + 1
        ));
    }
    let moved = crate::plates::move_models(app, &ids, dest, [0.0, 0.0])?;
    let message = app
        .message
        .as_ref()
        .map(|m| m.0.clone())
        .unwrap_or_default();
    Ok(json!({
        "plate": moved.plate + 1,
        "moved": ids,
        "nudged": moved.nudged,
        "plates": plate_list(app),
        "message": message,
    }))
}

fn tabs(app: &mut App, p: &Value) -> Reply {
    let n = app.tabs.count();
    let tab = match u(p, "tab") {
        Some(t) if t >= 1 && (t as usize) <= n => t as usize - 1,
        Some(t) => return Err(format!("no tab {t}: there are {n}")),
        None => app.tabs.current,
    };
    app.message = None;
    match s(p, "action").unwrap_or("list") {
        "list" => {}
        "new" => {
            if !crate::tabs::new_tab(app) {
                return outcome(app);
            }
        }
        "open" => crate::tabs::switch(app, tab),
        "close" => {
            if crate::tabs::unsaved(app, tab) && !b(p, "discard") {
                return Err(format!(
                    "tab {} ({}) has unsaved changes: save_project first, or close with discard: true",
                    tab + 1,
                    crate::tabs::name(app, tab)
                ));
            }
            crate::tabs::close_now(app, tab);
        }
        "rename" => {
            let Some(name) = s(p, "name") else {
                return Err("rename needs name".into());
            };
            crate::tabs::rename(app, tab, name);
        }
        "move" => {
            let Some(to) = u(p, "to").filter(|&t| t >= 1 && (t as usize) <= n) else {
                return Err(format!("move needs to, from 1 to {n}"));
            };
            crate::tabs::move_tab(app, tab, to as usize - 1);
        }
        other => return Err(format!("no action {other:?}")),
    }
    let mut v = crate::tabs::state(app);
    if let Some((m, err)) = &app.message {
        v["message"] = json!(m);
        if *err {
            v["error"] = json!(true);
        }
    }
    Ok(v)
}

fn support_presets(app: &mut App, p: &Value) -> Reply {
    use crate::support_presets as sp;
    sp::ensure_loaded(app);
    let name = || s(p, "name").ok_or_else(|| "give name: a preset's name".to_string());
    let mut out = json!({});
    let action = s(p, "action").unwrap_or("list");
    let message = match action {
        "list" => None,
        "pick" => Some(sp::pick(app, name()?)?),
        "reset" => Some(sp::reset(app)?),
        "save_new" => Some(sp::save_new(app, name()?)?),
        "update" => Some(sp::update(app)?),
        "rename" => {
            let to = s(p, "new_name").ok_or("rename needs new_name")?;
            Some(sp::rename(app, name()?, to)?)
        }
        "duplicate" => {
            let from = name()?;
            let to = match s(p, "new_name") {
                Some(t) => t.to_string(),
                None => sp::copy_name(app, from),
            };
            Some(sp::duplicate(app, from, &to)?)
        }
        "delete" => Some(sp::delete(app, name()?)?),
        "show" => {
            let n = name()?;
            let (n, values) = app
                .support_presets
                .find(n)
                .ok_or_else(|| format!("no support preset {n:?}"))?;
            out["preset"] = json!(n);
            out["values"] = values.to_json();
            None
        }
        "export" => {
            let path = writable(p)?;
            let names: Vec<String> = p
                .get("names")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
            Some(sp::export_to(app, &names, &path)?)
        }
        "import" => {
            let path = PathBuf::from(s(p, "path").ok_or("give a path")?);
            if !path.is_file() {
                return Err(format!("no file at {}", path.display()));
            }
            let (m, added) = sp::import_from(app, &path)?;
            out["added"] = json!(added);
            Some(m)
        }
        other => return Err(format!("no action {other:?}")),
    };
    out["built_in"] = json!(sp::builtin_names());
    out["yours"] = json!(
        app.support_presets
            .saved
            .iter()
            .map(|p| p.name.as_str())
            .collect::<Vec<_>>()
    );
    out["in_use"] = json!(sp::in_use(app));
    out["modified"] = json!(sp::modified(app));
    if let Some(m) = message {
        out["message"] = json!(m);
    }
    Ok(out)
}

/// Open a printer file's or past print's pop-up and answer with its facts
/// once its picture is read.
fn printer_details(app: &mut App, ctx: &egui::Context, p: &Value) -> Step {
    use crate::printer_details::List;
    let ui = &mut app.printer_ui;
    if b(p, "close") {
        ui.details.open = None;
        return Step::Done(Ok(json!({"closed": true})));
    }
    let list = match s(p, "list") {
        None | Some("files") => List::Files,
        Some("history") => List::History,
        Some(other) => return Step::Done(Err(format!("list is files or history, not {other:?}"))),
    };
    let (name, number) = (s(p, "name"), u(p, "item").map(|n| n as usize));
    if name.is_some() || number.is_some() {
        if ui.selected.is_none() {
            return Step::Done(Err(
                "no printer is chosen: pick one on the printer screen first".into(),
            ));
        }
        match ui.find_item(list, name, number) {
            Ok(item) => ui.details.open = Some(item),
            Err(e) => return Step::Done(Err(e)),
        }
    } else if ui.details.open.is_none() {
        return Step::Done(Err("no pop-up is open: give name or item".into()));
    }
    app.screen = crate::app::Screen::Printer;
    ctx.request_repaint();
    // Drawn at least once, and the picture read (or found missing).
    let due = app.agent.frames() + 2;
    Step::Wait(
        Duration::from_secs(20),
        Pace::Frames,
        Box::new(move |app, ctx| {
            let ui = &app.printer_ui;
            if app.agent.frames() < due || ui.details.loading() {
                ctx.request_repaint();
                return None;
            }
            Some(
                ui.details_json()
                    .ok_or_else(|| "the pop-up closed (its item is gone)".to_string()),
            )
        }),
    )
}

/// The Now printing view's state for an agent, or that nothing prints.
fn now_printing(app: &App) -> Value {
    crate::print_live::json(&app.printer_ui).unwrap_or_else(|| json!({"printing": false}))
}

fn print_control(app: &mut App, ctx: &egui::Context, p: &Value) -> Step {
    use crate::print_live::Command;
    let action = s(p, "action").unwrap_or("status");
    if app.printer_ui.selected.is_none() {
        return Step::Done(Err(
            "no network printer is chosen: pick one on the printer screen first".into(),
        ));
    }
    match action {
        "status" => return Step::Done(Ok(now_printing(app))),
        "done" => {
            app.printer_ui.live.done();
            return Step::Done(Ok(now_printing(app)));
        }
        _ => {}
    }
    let Some(cmd) = Command::parse(action) else {
        return Step::Done(Err(format!(
            "action is status, pause, resume, stop or done, not {action:?}"
        )));
    };
    if cmd == Command::Stop && !b(p, "confirm") {
        return Step::Done(Err(
            "stopping can't be undone (the print can't be resumed): call again with confirm: true once the person has said yes".into(),
        ));
    }
    app.screen = crate::app::Screen::Printer;
    if let Err(e) = crate::print_live::press(&mut app.printer_ui, ctx, cmd, true) {
        return Step::Done(Err(e));
    }
    ctx.request_repaint();
    Step::Wait(
        crate::print_live::WAIT_FOR + Duration::from_secs(5),
        Pace::Poll,
        Box::new(move |app, ctx| {
            let p = &app.printer_ui;
            let failed = matches!(p.live.note, Some((_, true)));
            // Stop answers once the print has ended, with its summary.
            let ending = cmd == Command::Stop && crate::print_live::printing(p) && !failed;
            if p.live.pending().is_some() || ending {
                ctx.request_repaint();
                return None;
            }
            let v = now_printing(app);
            Some(match &app.printer_ui.live.note {
                Some((said, true)) => Err(said.clone()),
                _ => Ok(v),
            })
        }),
    )
}

/// Updates: set the daily look, look now, answer when done.
fn check_for_updates(app: &mut App, ctx: &egui::Context, p: &Value) -> Step {
    if let Some(on) = p.get("automatic").and_then(Value::as_bool) {
        if app.updates.releases.is_none() {
            return Step::Done(Err(
                "automatic is for a release; this build compares with its source folder".into(),
            ));
        }
        app.settings.prefs.check_updates = on;
        app.settings.mark_prefs();
    }
    if !p.get("check").and_then(Value::as_bool).unwrap_or(true) {
        return Step::Done(Ok(crate::updates::state(app)));
    }
    crate::updates::check_now(app, ctx);
    let secs = f(p, "timeout_s").unwrap_or(60.0).clamp(1.0, 600.0);
    Step::Wait(
        Duration::from_secs_f64(secs),
        Pace::Poll,
        Box::new(|app, _| {
            (!crate::updates::checking_online(app) && !crate::updates::checking(app))
                .then(|| Ok(crate::updates::state(app)))
        }),
    )
}

fn wait_until_idle(p: &Value) -> Step {
    let secs = f(p, "timeout_s").unwrap_or(600.0).clamp(1.0, 3600.0);
    Step::Wait(
        Duration::from_secs_f64(secs),
        Pace::Poll,
        Box::new(|app, _| running(app).is_empty().then(|| Ok(after(app)))),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortcuts_parse() {
        let cmd = Modifiers::MAC_CMD | Modifiers::COMMAND;
        assert_eq!(parse_keys("cmd+z"), Ok((Key::Z, cmd)));
        assert_eq!(
            parse_keys("cmd+shift+Z"),
            Ok((Key::Z, cmd | Modifiers::SHIFT))
        );
        assert_eq!(parse_keys("Delete"), Ok((Key::Delete, Modifiers::NONE)));
        assert_eq!(parse_keys("esc"), Ok((Key::Escape, Modifiers::NONE)));
        assert_eq!(parse_keys("cmd++"), Ok((Key::Plus, cmd)));
        assert_eq!(parse_keys("tab"), Ok((Key::Tab, Modifiers::NONE)));
        assert!(parse_keys("hyper+q").is_err());
    }

    #[test]
    fn pictures_crop_to_window_points_and_shrink() {
        let img = egui::ColorImage::filled([200, 100], egui::Color32::RED);
        // Window points are half the pixels at 2 pixels per point.
        let v = picture(&img, 2.0, Some([10.0, 10.0, 60.0, 30.0]), 64).unwrap();
        assert_eq!(
            (v["width"].as_u64(), v["height"].as_u64()),
            (Some(50), Some(20))
        );
        assert_eq!(v["origin"], json!([10.0, 10.0]));
        assert_eq!(v["points_per_pixel"], 1.0);
        assert!(v["png_base64"].as_str().unwrap().starts_with("iVBORw0KGgo"));
        let whole = picture(&img, 2.0, None, 1280).unwrap();
        assert_eq!(
            (whole["width"].as_u64(), whole["points_per_pixel"].as_f64()),
            (Some(200), Some(0.5))
        );
        assert!(picture(&img, 2.0, Some([150.0, 0.0, 300.0, 10.0]), 64).is_err());
    }

    #[test]
    fn every_tool_has_a_schema_and_a_handler() {
        let names: Vec<&str> = catalogue().iter().map(|t| t.name).collect();
        let mut unique = names.clone();
        unique.sort_unstable();
        unique.dedup();
        assert_eq!(unique.len(), names.len(), "tool names repeat");
        for t in catalogue() {
            assert_eq!(t.schema["type"], "object", "{}", t.name);
        }
    }

    #[test]
    fn arguments_a_tool_does_not_take_are_refused() {
        assert_eq!(check_arguments("select", &json!({"models": [1]})), Ok(()));
        assert_eq!(check_arguments("get_state", &Value::Null), Ok(()));
        let e = check_arguments("select", &json!({"ids": [1]})).unwrap_err();
        assert!(e.contains("\"ids\"") && e.contains("models"), "{e}");
        let e = check_arguments("open_files", &json!({})).unwrap_err();
        assert!(e.contains("paths"), "{e}");
        assert!(check_arguments("nope", &json!({})).is_err());
    }
}
