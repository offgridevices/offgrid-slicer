//! The Prepare panel's settings search: typing narrows the panel to the
//! settings that match, opens the folds that hold them, shows settings a
//! switch hides, marks what matched and leaves the panel as it was when
//! cleared; by keyboard, mouse and agent alike.

use eframe::egui::{Key, Modifiers};
use serde_json::{Value, json};

use crate::ui_kit::tokens::color;
use crate::ui_tests::Harness;

const BOX: &str = "Search settings";

/// A plate with one block, nothing selected, the raft off, on the Prepare
/// step.
fn plate() -> Harness {
    let mut h = Harness::new();
    h.add_block([10.0, 10.0, 10.0]);
    h.app.selected = None;
    h.app.supports.raft.enabled = false;
    h.settle();
    h
}

/// Type `text` into the search box as a person does: Cmd+F, then the keys.
fn search(h: &mut Harness, text: &str) {
    h.key(Modifiers::COMMAND, Key::F);
    h.type_text(text);
    h.step(Vec::new());
    h.step(Vec::new());
}

fn has_focus(h: &Harness, id: eframe::egui::Id) -> bool {
    h.ctx.memory(|m| m.has_focus(id))
}

fn box_focused(h: &Harness) -> bool {
    has_focus(h, eframe::egui::Id::unique("settings search box"))
}

/// The panel's controls below the search box (not its text), by name, as
/// agents see them.
fn panel_controls(h: &mut Harness) -> Vec<String> {
    let top = h.find(BOX).expect("search box").bottom();
    let left = h.find(BOX).expect("search box").left() - 20.0;
    let list = h.agent_ok("get_controls", json!({}));
    list["controls"]
        .as_array()
        .expect("controls")
        .iter()
        .filter(|c| {
            let r = &c["rect"];
            c["role"] != "label"
                && r[1].as_f64().unwrap_or(0.0) >= f64::from(top) - 1.0
                && r[0].as_f64().unwrap_or(0.0) >= f64::from(left)
        })
        .map(|c| c["name"].as_str().unwrap_or("").to_string())
        .collect()
}

fn names(found: &Value) -> Vec<String> {
    found["found"]
        .as_array()
        .expect("found")
        .iter()
        .map(|f| f["name"].as_str().unwrap_or("").to_string())
        .collect()
}

/// "ra" shows the raft box at once, with the raft's own settings although
/// the raft is off, and nothing that does not match.
#[test]
fn ra_shows_the_raft_settings_only() {
    let mut h = plate();
    assert!(!h.app.supports.raft.enabled, "the raft starts off");
    assert!(
        !h.has("Thickness"),
        "the raft's settings are hidden while it is off"
    );
    assert!(h.has("Prepare everything"));
    search(&mut h, "ra");
    assert_eq!(h.app.search.text, "ra");
    for shown in [
        "Raft under supported models",
        "Shape",
        "Thickness",
        "Edge flare",
    ] {
        assert!(h.has(shown), "{shown} should show; have {:?}", h.labels());
    }
    for gone in [
        "Arrange all objects",
        "Prepare everything",
        "Exposure time",
        "Spacing",
    ] {
        assert!(!h.has(gone), "{gone} should be hidden");
    }
    // The raft is still off: the search only shows its settings.
    assert!(!h.app.supports.raft.enabled);
    // Its title is the box's find; Arrange does not match "ra" (only word
    // starts count for two letters).
    let found = h.agent_ok("search_settings", json!({"query": "ra"}));
    let n = names(&found);
    assert!(n.contains(&"Raft".to_string()), "{n:?}");
    assert!(!n.iter().any(|f| f.contains("Arrange")), "{n:?}");
}

/// A find can be changed where it is, and that is one undo step.
#[test]
fn a_find_changes_in_place() {
    let mut h = plate();
    search(&mut h, "thick");
    let before = h.app.supports.raft.size;
    h.agent_ok(
        "set_value",
        json!({"name": "Thickness", "value": before + 0.5}),
    );
    h.settle();
    assert!((h.app.supports.raft.size - (before + 0.5)).abs() < 1e-9);
    // In the box, Cmd+Z undoes typing; the person clicks away first.
    h.ctx
        .memory_mut(|m| m.surrender_focus(eframe::egui::Id::unique("settings search box")));
    h.key(Modifiers::COMMAND, Key::Z);
    h.settle();
    assert!((h.app.supports.raft.size - before).abs() < 1e-9);
}

/// A fold opens where something in it matches, and is as it was after.
#[test]
fn folds_open_for_finds_and_stay_as_they_were() {
    let mut h = plate();
    let id = h.app.scene.objects[0].id;
    h.app.selected = Some(id);
    h.settle();
    // The hollowing fold starts shut.
    assert!(h.has("Hollow and drain holes"));
    assert!(!h.has("Wall thickness"));
    search(&mut h, "wall");
    assert!(h.has("Wall thickness"), "have {:?}", h.labels());
    assert!(!h.has("Orientation"), "a fold without a find is gone");
    h.key(Modifiers::NONE, Key::Escape);
    h.step(Vec::new());
    assert_eq!(h.app.search.text, "");
    assert!(h.has("Hollow and drain holes"));
    assert!(!h.has("Wall thickness"), "the fold is shut again");
}

/// Clearing puts back the panel exactly: the same controls in the same
/// places, the scroll where it was, hidden settings hidden.
#[test]
fn clearing_restores_the_panel() {
    let mut h = plate();
    let id = h.app.scene.objects[0].id;
    h.app.selected = Some(id);
    h.settle();
    // Scrolled down a little, as a person leaves it.
    h.reveal("Raft under supported models");
    h.step(Vec::new());
    let before = h.widgets.clone();
    search(&mut h, "spac");
    assert_ne!(h.widgets, before);
    // Esc clears; a second Esc leaves the box.
    h.key(Modifiers::NONE, Key::Escape);
    assert!(box_focused(&h), "the first Esc only clears");
    h.key(Modifiers::NONE, Key::Escape);
    assert!(!box_focused(&h));
    h.step(Vec::new());
    h.step(Vec::new());
    let after = h.widgets.clone();
    let strip = |w: &[(String, eframe::egui::Rect)]| -> Vec<(String, [i32; 4])> {
        w.iter()
            .map(|(l, r)| {
                (
                    l.clone(),
                    [r.left(), r.top(), r.right(), r.bottom()].map(|v| v.round() as i32),
                )
            })
            .collect()
    };
    assert_eq!(strip(&after), strip(&before));
}

/// Cmd+F reaches the box from anywhere, Up and Down go through the finds,
/// Enter puts the keyboard on the find's control.
#[test]
fn keys_find_and_reach_a_setting() {
    let mut h = plate();
    h.app.screen = crate::app::Screen::Preview;
    h.settle();
    h.key(Modifiers::COMMAND, Key::F);
    h.step(Vec::new());
    assert_eq!(h.app.screen, crate::app::Screen::Prepare);
    assert!(box_focused(&h));
    h.type_text("edge fl");
    h.step(Vec::new());
    assert!(h.has("Edge flare"));
    h.key(Modifiers::NONE, Key::ArrowDown);
    let current = h.app.search.current.expect("a current find");
    let control = h.app.search.found[current].control;
    assert_eq!(h.app.search.found[current].english, "Edge flare");
    h.key(Modifiers::NONE, Key::Enter);
    h.step(Vec::new());
    let control = control.expect("the row's control");
    assert!(
        has_focus(&h, control),
        "Enter puts the keyboard on Edge flare"
    );
    assert!(!box_focused(&h));
}

/// Agents and people get the same finds: each with the control to set.
#[test]
fn agents_search_as_people_do() {
    let mut h = plate();
    let found = h.agent_ok("search_settings", json!({"query": "edge"}));
    assert_eq!(h.app.search.text, "edge");
    let list = found["found"].as_array().expect("found");
    let edge = list
        .iter()
        .find(|f| f["english"] == "Edge flare")
        .unwrap_or_else(|| panic!("Edge flare in {found}"));
    assert_eq!(edge["matched"], "name");
    assert_eq!(edge["boxes"], json!(["Raft"]));
    let control = edge["control"]["name"].as_str().expect("control name");
    // What get_controls lists under the box is what the search found.
    let shown = panel_controls(&mut h);
    assert!(shown.contains(&control.to_string()), "{shown:?}");
    h.agent_ok("set_value", json!({"name": control, "value": 20}));
    h.settle();
    assert!((h.app.supports.raft.angle - 20.0).abs() < 1e-9);
    let state = h.agent_ok("get_state", json!({}));
    assert_eq!(state["settings_search"]["query"], "edge");
    // An empty query clears.
    let cleared = h.agent_ok("search_settings", json!({"query": ""}));
    assert_eq!(cleared["cleared"], true);
    assert!(h.has("Prepare everything"));
}

/// A typo finds its setting only when nothing matches exactly, and says so.
#[test]
fn typos_find_close_matches() {
    let mut h = plate();
    search(&mut h, "thiknes");
    assert!(h.has("Thickness"), "have {:?}", h.labels());
    assert!(h.app.search.close);
    let painted = h
        .texts()
        .into_iter()
        .map(|t| t.0)
        .collect::<Vec<_>>()
        .join("\n");
    assert!(painted.contains("No exact match"), "{painted}");
    let found = h.agent_ok("search_settings", json!({"query": "thiknes"}));
    assert_eq!(found["close"], true);
}

/// Nothing found: the panel says so and shows nothing else, not even a
/// control drawn outside the search's rows.
#[test]
fn nothing_found_leaves_only_the_empty_state() {
    for selected in [false, true] {
        let mut h = plate();
        if selected {
            h.app.selected = Some(h.app.scene.objects[0].id);
            h.settle();
        }
        search(&mut h, "zzqx");
        let shown = panel_controls(&mut h);
        assert_eq!(
            shown,
            vec!["Open Print settings".to_string()],
            "selected: {selected}"
        );
        let found = h.agent_ok("search_settings", json!({"query": "zzqx"}));
        assert!(
            found["note"]
                .as_str()
                .unwrap_or("")
                .contains("No settings match")
        );
    }
}

/// A box whose title matches shows all of it; synonyms find their setting.
#[test]
fn titles_and_synonyms_find_whole_boxes() {
    let mut h = plate();
    search(&mut h, "brim");
    assert!(h.has("Thickness"), "brim is a raft; have {:?}", h.labels());
    let found = h.agent_ok("search_settings", json!({"query": "brim"}));
    let raft = &found["found"][0];
    assert_eq!(raft["english"], "Raft");
    assert_eq!(raft["matched"], "synonym");
}

/// In other languages, the name as shown and the English name both find
/// a setting, accents or not.
#[test]
fn every_language_searches_its_own_words_and_english() {
    let mut h = plate();
    h.app.settings.prefs.language = "fr".into();
    h.settle();
    // "Épaisseur" typed without its accent.
    search(&mut h, "epaiss");
    assert!(h.has("Épaisseur"), "have {:?}", h.labels());
    let found = h.agent_ok("search_settings", json!({"query": "thickness"}));
    let names = names(&found);
    assert!(names.contains(&"Épaisseur".to_string()), "{names:?}");
    // "Radeau" is French for raft.
    h.agent_ok("search_settings", json!({"query": "rad"}));
    assert!(h.has("Épaisseur"));
    crate::i18n::use_index(0);
}

/// The marks show in the picture: the accent bar beside each find, the
/// matched letters on the search's colour; by day and at night.
#[test]
fn finds_are_marked_by_day_and_at_night() {
    for dark in [false, true] {
        let mut h = plate();
        h.mac_dark(dark);
        search(&mut h, "ra");
        let name = if dark {
            "settings-search-ra-night"
        } else {
            "settings-search-ra-day"
        };
        let Some(px) = h.picture(name) else {
            return; // No GPU here: the other tests cover the rest.
        };
        assert!(
            h.count_color(&px, color::ACCENT) > 20,
            "{name}: no find marks"
        );
        search(&mut h, "zzqx");
        let empty = if dark {
            "settings-search-empty-night"
        } else {
            "settings-search-empty-day"
        };
        let _ = h.picture(empty);
    }
}

/// Typing a search keeps each frame well under a 60-a-second screen's
/// 16.7 ms on a plate of supported models.
#[test]
fn typing_a_search_keeps_frames_fast() {
    let mut h = Harness::new();
    for _ in 0..6 {
        h.add_mesh(rs_mesh::shapes::sphere(7.0, 64));
    }
    h.settle();
    crate::panels::arrange_plate(&mut h.app);
    let ids: Vec<u64> = h.app.scene.objects.iter().map(|o| o.id).collect();
    let ctx = h.ctx.clone();
    crate::supports::start_auto(&mut h.app, &ctx, &ids);
    h.settle();
    h.app.selected = ids.first().copied();
    h.settle();
    h.key(Modifiers::COMMAND, Key::F);
    let mut times = Vec::new();
    for _ in 0..3 {
        for c in "raft thickness".chars() {
            let t = std::time::Instant::now();
            h.type_text(&c.to_string());
            times.push(t.elapsed());
        }
        for _ in 0.."raft thickness".len() {
            let t = std::time::Instant::now();
            h.key(Modifiers::NONE, Key::Backspace);
            times.push(t.elapsed() / 3);
        }
    }
    times.sort();
    let ms = |d: std::time::Duration| d.as_secs_f64() * 1000.0;
    let (mid, p95, max) = (
        ms(times[times.len() / 2]),
        ms(times[times.len() * 95 / 100]),
        ms(times[times.len() - 1]),
    );
    eprintln!(
        "frame time typing a search: middle {mid:.2} ms, 95% {p95:.2} ms, slowest {max:.2} ms"
    );
    assert!(p95 < 16.7, "95% of frames under 16.7 ms; was {p95:.2} ms");
}

/// A plate with one supported model (a tee), selected, the raft off.
fn supported_plate() -> Harness {
    let mut h = Harness::new();
    h.add_tee();
    h.app.supports.raft.enabled = false;
    h.app.selected = h.app.scene.objects.first().map(|o| o.id);
    h.settle();
    h.click("Selected model");
    h.settle();
    assert!(!h.app.scene.supports.is_empty(), "the tee has supports");
    h
}

/// The Supports panel is searched row by row: "island" shows the island
/// settings across its boxes and folds, and nothing else of the panel.
#[test]
fn supports_settings_are_searched_row_by_row() {
    let mut h = supported_plate();
    search(&mut h, "island");
    for shown in [
        "Support islands",
        "Island tip spacing",
        "Skip islands smaller than",
        "Find islands",
        "Skip islands that have a support",
    ] {
        assert!(h.has(shown), "{shown} should show; have {:?}", h.labels());
    }
    let _ = h.picture("settings-search-island");
    for gone in [
        "Spacing",
        "Contact diameter",
        "Snap automatic supports to the grid",
        "Brace all",
        "Clear all",
    ] {
        assert!(!h.has(gone), "{gone} should be hidden");
    }
    let found = h.agent_ok("search_settings", json!({"query": "island"}));
    let islands = found["found"]
        .as_array()
        .expect("found")
        .iter()
        .find(|f| f["english"] == "Support islands")
        .unwrap_or_else(|| panic!("Support islands in {found}"));
    assert_eq!(islands["boxes"], json!(["Automatic supports"]));
    assert_eq!(islands["control"]["role"], "check_box");
}

/// One choice of a set (the support tools) shows the whole set, and the
/// find reaches its own choice.
#[test]
fn a_choice_shows_its_set_and_reaches_its_own_button() {
    let mut h = supported_plate();
    let found = h.agent_ok("search_settings", json!({"query": "remove"}));
    assert!(h.has("Select") && h.has("Add") && h.has("Remove"));
    let remove = found["found"]
        .as_array()
        .expect("found")
        .iter()
        .find(|f| f["english"] == "Remove")
        .unwrap_or_else(|| panic!("Remove in {found}"));
    assert_eq!(remove["control"]["name"], "Remove");
    h.agent_ok("click", json!({"id": remove["control"]["id"]}));
    h.settle();
    assert_eq!(h.app.tool, crate::app::Tool::RemoveSupport);
}

/// A menu's items find the menu: "export" shows "Preset actions".
#[test]
fn menu_items_find_their_menu() {
    let mut h = supported_plate();
    let found = h.agent_ok("search_settings", json!({"query": "export"}));
    assert!(h.has("Preset actions"), "have {:?}", h.labels());
    let item = &found["found"][0];
    assert_eq!(item["english"], "Export preset…");
    assert_eq!(item["control"]["name"], "Preset actions");
}

/// Settings of a tool that is off show in a search, as switched-off
/// settings do: the Add tool's mirror and drawing settings.
#[test]
fn an_off_tools_settings_show_in_a_search() {
    let mut h = supported_plate();
    assert_ne!(h.app.tool, crate::app::Tool::AddSupport);
    assert!(!h.has("Draw by dragging"));
    search(&mut h, "drag");
    assert!(h.has("Draw by dragging"), "have {:?}", h.labels());
    assert_ne!(h.app.tool, crate::app::Tool::AddSupport, "only shown");
}

/// With every panel drawn (supports on the plate, the Add tool on, the
/// model selected), a search finding nothing leaves only the empty state.
#[test]
fn nothing_found_with_every_panel_drawn() {
    let mut h = supported_plate();
    h.app.tool = crate::app::Tool::AddSupport;
    h.settle();
    search(&mut h, "zzqx");
    assert_eq!(
        panel_controls(&mut h),
        vec!["Open Print settings".to_string()]
    );
}

/// The support shape's sizes are finds of their own, each reaching its
/// number box: "contact" finds Contact diameter in Support type, drawn
/// in the key's type.
#[test]
fn contact_diameter_is_found() {
    let mut h = supported_plate();
    let found = h.agent_ok("search_settings", json!({"query": "contact"}));
    let contact = found["found"]
        .as_array()
        .expect("found")
        .iter()
        .find(|f| f["english"] == "Contact diameter")
        .unwrap_or_else(|| panic!("Contact diameter in {found}"));
    assert!(contact["control"].is_object(), "a control in {contact}");
    assert!(h.has("Contact diameter"), "have {:?}", h.labels());
    assert!(!h.has("Island tip spacing"));
}
