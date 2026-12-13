//! The second layout pass: the "OffGrid Slicer" menu, the left strip's More
//! tools and Settings, the printer card, the Objects list with its
//! pictures, and the right panel's boxes. Each works by mouse, by keyboard
//! where it has a key, and for agents by name; pictures in both looks for
//! a person to check (`RS_UI_PICTURES`).

use std::sync::Arc;

use serde_json::json;

use crate::app::{Screen, Tool};
use crate::ui_tests::Harness;

/// `names.len()` small models, named in that order.
fn add_models(h: &mut Harness, names: &[&str]) -> Vec<u64> {
    let mut ids = Vec::new();
    for (k, name) in names.iter().enumerate() {
        let mesh = rs_mesh::cuboid(
            rs_mesh::Vec3::ZERO,
            rs_mesh::Vec3::new(8.0, 8.0, 4.0 + k as f64),
        );
        ids.push(h.app.add_mesh(name, mesh, None));
    }
    h.app.clear_selection();
    h.step(Vec::new());
    ids
}

/// Frames until object `id`'s picture is drawn; whether it was.
fn wait_for_thumb(h: &mut Harness, id: u64) -> bool {
    for _ in 0..400 {
        if crate::objects::has_thumb(&h.ctx, id) {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
        h.step(Vec::new());
    }
    false
}

/// The menus sit in the "OffGrid Slicer" menu; agents and the mouse open it
/// by name, and Settings is the strip's gear, not a top-bar menu.
#[test]
fn app_menu_holds_file_edit_view_help() {
    let mut h = Harness::new();
    for gone in ["File", "Edit", "View", "Help"] {
        assert!(
            !h.has(gone),
            "{gone} is inside the app menu: {:?}",
            h.labels()
        );
    }
    h.click("OffGrid Slicer");
    for menu in ["File", "Edit", "View", "Help"] {
        assert!(h.has(menu), "{menu}: {:?}", h.labels());
    }
    h.click("File");
    assert!(
        h.labels().iter().any(|l| l.starts_with("New tab")),
        "{:?}",
        h.labels()
    );
    h.picture("app-menu-file");
}

/// Mirror, Measure and Drain hole moved into More tools: clicking a row
/// chooses the tool, More shows chosen while one of them is, and their
/// keys still work.
#[test]
fn more_tools_pop_out() {
    let mut h = Harness::new();
    h.add_block([20.0, 20.0, 20.0]);
    h.settle();
    for gone in ["Mirror tool", "Measure tool", "Drain hole tool"] {
        assert!(!h.has(gone), "{gone} is in More tools: {:?}", h.labels());
    }
    h.click("More tools");
    for tool in ["Mirror tool", "Measure tool", "Drain hole tool"] {
        assert!(h.has(tool), "{tool}: {:?}", h.labels());
    }
    h.picture("more-tools");
    h.click("Measure tool");
    assert_eq!(h.app.tool, Tool::Measure);
    h.settle();
    assert!(!h.has("Drain hole tool"), "the pop-out closes");
    // Agents reach a row the same way, by name.
    h.agent_ok("click", json!({"name": "More tools"}));
    h.agent_ok("click", json!({"name": "Drain hole tool"}));
    assert_eq!(h.app.tool, Tool::DrainHole);
    // M still chooses Mirror without opening anything.
    h.app.tool = Tool::Select;
    h.agent_ok("press_key", json!({"keys": "m"}));
    assert_eq!(h.app.tool, Tool::Mirror);
}

/// The gear at the strip's bottom opens the settings list, by mouse and
/// by name; it is the strip's last button.
#[test]
fn settings_gear_at_the_bottom() {
    let mut h = Harness::new();
    let gear = h.find("Settings").expect("the gear");
    let fit = h.find("Fit view").expect("Fit view");
    assert!(gear.top() > fit.bottom(), "{gear:?} below {fit:?}");
    assert!(gear.left() < 60.0, "in the left strip: {gear:?}");
    h.click("Settings");
    for item in ["Print settings…", "Language", "Reset all preferences…"] {
        assert!(
            h.labels().iter().any(|l| l.starts_with(item)),
            "{item}: {:?}",
            h.labels()
        );
    }
    h.picture("settings-gear");
    h.agent_ok("click", json!({"name": "Print settings…"}));
    assert!(h.app.settings.open, "print settings open");
}

/// The printer card: our own drawing, the printer, the resin, the state;
/// a click opens the pickers, for agents too.
#[test]
fn printer_card() {
    for dark in [false, true] {
        let mut h = Harness::new();
        h.mac_dark(dark);
        h.settle();
        let card = h.find("Printer and resin details").expect("the card");
        let panel = h.app.view_rect.unwrap().right();
        assert!(card.left() >= panel, "in the right panel: {card:?}");
        assert!(card.height() >= 52.0, "room for the drawing: {card:?}");
        h.picture(if dark {
            "printer-card-dark"
        } else {
            "printer-card"
        });
        h.agent_ok("click", json!({"name": "Printer and resin details"}));
        assert!(h.has("Resin profile"), "{:?}", h.labels());
    }
}

/// The Objects list: a row per object with its picture, select, Shift
/// adds, the eye hides and shows, Sort, rename by double-click; the
/// picture is drawn again only when the shape changes.
#[test]
fn objects_list_with_pictures() {
    let mut h = Harness::new();
    assert!(!h.has("Objects"), "nothing on an empty plate");
    let ids = add_models(&mut h, &["Rook", "Bishop", "Knight"]);
    let view = h.app.view_rect.unwrap();
    for name in [
        "Objects",
        "Rook",
        "Bishop",
        "Knight",
        "Hide Rook",
        "Sort A–Z",
    ] {
        let r = h
            .find(name)
            .unwrap_or_else(|| panic!("no {name:?}: {:?}", h.labels()));
        assert!(r.left() >= view.right(), "{name} is over the plate: {r:?}");
    }
    for &id in &ids {
        assert!(wait_for_thumb(&mut h, id), "picture of {id}");
    }
    h.picture("objects-list");
    // Click, then Shift-click adds.
    h.agent_ok("click", json!({"name": "Bishop"}));
    assert_eq!(h.app.selection(), vec![ids[1]]);
    h.agent_ok("click", json!({"name": "Knight", "modifiers": ["shift"]}));
    let mut chosen = h.app.selection();
    chosen.sort_unstable();
    assert_eq!(chosen, vec![ids[1], ids[2]]);
    // The eye is named for what it does.
    h.agent_ok("click", json!({"name": "Hide Rook"}));
    assert!(!h.app.scene.object(ids[0]).unwrap().visible);
    h.agent_ok("click", json!({"name": "Show Rook"}));
    assert!(h.app.scene.object(ids[0]).unwrap().visible);
    h.click("Sort A–Z");
    let order: Vec<&str> = h
        .app
        .scene
        .objects
        .iter()
        .map(|o| o.name.as_str())
        .collect();
    assert_eq!(order, ["Bishop", "Knight", "Rook"]);
    // Double-click renames in place (apart in time from the clicks
    // before, or egui counts a triple).
    for _ in 0..30 {
        h.step(Vec::new());
    }
    h.agent_ok("click", json!({"name": "Rook", "double": true}));
    h.agent_ok("set_value", json!({"name": "New name", "value": "Castle"}));
    h.agent_ok("press_key", json!({"keys": "return"}));
    assert_eq!(h.app.scene.object(ids[0]).unwrap().name, "Castle");
    // A new shape: the picture is drawn again.
    let o = h
        .app
        .scene
        .objects
        .iter_mut()
        .find(|o| o.id == ids[0])
        .unwrap();
    o.mesh = Arc::new(rs_mesh::cuboid(
        rs_mesh::Vec3::ZERO,
        rs_mesh::Vec3::new(20.0, 4.0, 4.0),
    ));
    h.step(Vec::new());
    assert!(!crate::objects::has_thumb(&h.ctx, ids[0]), "drawn again");
    assert!(wait_for_thumb(&mut h, ids[0]), "and shown");
    // Not on Preview.
    h.app.screen = Screen::Preview;
    h.step(Vec::new());
    assert!(!h.has("Hide Bishop"), "{:?}", h.labels());
}

/// The right panel's boxes: information (grey, no fields) apart from
/// settings, in both looks.
#[test]
fn panel_boxes() {
    for dark in [false, true] {
        let mut h = Harness::new();
        h.mac_dark(dark);
        let id = h.add_block([20.0, 20.0, 30.0]);
        h.app.selected = Some(id);
        h.settle();
        for title in [
            "Objects",
            "Print time",
            "Place and orient",
            "Object details",
            "Resin",
        ] {
            h.reveal(title);
            assert!(h.has(title), "{title}: {:?}", h.labels());
        }
        h.picture(if dark {
            "boxes-prepare-dark"
        } else {
            "boxes-prepare"
        });
        h.app.screen = Screen::Preview;
        h.settle();
        for title in ["Print summary", "Export"] {
            assert!(h.has(title), "{title}: {:?}", h.labels());
        }
        h.picture(if dark {
            "boxes-preview-dark"
        } else {
            "boxes-preview"
        });
    }
}
