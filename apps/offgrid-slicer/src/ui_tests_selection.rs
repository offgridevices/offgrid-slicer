//! What is selected reads at a glance: a selected model, selected
//! supports and the support under the pointer each take their own blue,
//! apart from plain models and supports and from the out-of-bounds red,
//! in both looks; the Objects list and the Supports panel show the same
//! blues. Also: the window follows the Mac's light or dark mode, and old
//! preferences that chose one still load.

use serde_json::json;

use crate::ui_kit::tokens::color;
use crate::ui_tests::Harness;

/// The 3-D view's pixels that differ between two pictures of it.
fn changed(h: &Harness, a: &[[u8; 4]], b: &[[u8; 4]]) -> Vec<usize> {
    let rect = h.app.view_rect.expect("3-D view drawn");
    let w = h.screen.x as usize;
    (rect.top() as usize + 1..rect.bottom() as usize - 1)
        .flat_map(|y| (rect.left() as usize + 1..rect.right() as usize - 1).map(move |x| y * w + x))
        .filter(|&i| {
            (0..3)
                .map(|k| a[i][k].abs_diff(b[i][k]) as u32)
                .sum::<u32>()
                > 30
        })
        .collect()
}

/// The middle colour (per channel) of a picture at these pixels.
fn median(px: &[[u8; 4]], at: &[usize]) -> [i32; 3] {
    assert!(at.len() > 50, "too few pixels to judge: {}", at.len());
    let mut out = [0; 3];
    for (k, o) in out.iter_mut().enumerate() {
        let mut v: Vec<u8> = at.iter().map(|&i| px[i][k]).collect();
        v.sort_unstable();
        *o = i32::from(v[v.len() / 2]);
    }
    out
}

fn apart(a: [i32; 3], b: [i32; 3]) -> i32 {
    (0..3).map(|k| (a[k] - b[k]).abs()).sum()
}

/// Plainly blue: blue well above red and above green.
fn blue(c: [i32; 3]) -> bool {
    c[2] > c[0] + 60 && c[2] > c[1] + 15
}

/// Plainly red, as the out-of-bounds mark is.
fn red(c: [i32; 3]) -> bool {
    c[0] > c[1] + 60 && c[0] > c[2] + 60
}

/// A block lifted 6 mm with supports under it, nothing selected, on the
/// Supports step, seen from the starting angle.
fn block_with_supports(h: &mut Harness) -> u64 {
    let id = h.add_block([24.0, 16.0, 8.0]);
    let p = h.app.placements.get_mut(&id).expect("placed");
    p.pos[2] = 6.0;
    h.app.apply_placement(id);
    h.click("1  Prepare");
    h.click("Selected model");
    h.settle();
    assert!(h.app.scene.supports.len() >= 4, "auto supports added");
    h.agent_ok("select", json!({"models": [], "supports": []}));
    h.look_at_models();
    h.settle();
    id
}

/// Rest the pointer on a support's shaft, front ones first, as picking
/// supports does: one standing on the plate if any shows (a branch's foot
/// is on its column, where it has no handle of its own).
fn hover_a_support(h: &mut Harness) {
    let mut ends: Vec<([f64; 3], [f64; 3])> = h
        .app
        .scene
        .supports
        .iter()
        .map(|s| (s.tip, s.base))
        .collect();
    ends.sort_by(|a, b| a.1[1].total_cmp(&b.1[1]));
    let mut any = None;
    for (tip, base) in ends {
        let at = |k: usize| base[k] + (tip[k] - base[k]) * 0.3;
        let p = h.project(rs_mesh::Vec3::new(at(0), at(1), at(2)));
        h.step(vec![eframe::egui::Event::PointerMoved(p)]);
        h.step(Vec::new());
        if let Some(i) = h.app.supports.hovered {
            if !h.app.scene.supports[i].base_on_model {
                return;
            }
            any.get_or_insert(p);
        }
    }
    let p = any.expect("no support under the pointer");
    h.step(vec![eframe::egui::Event::PointerMoved(p)]);
    h.step(Vec::new());
}

/// Half the supports, by id.
fn some_supports(h: &Harness) -> Vec<String> {
    h.app
        .scene
        .supports
        .iter()
        .step_by(2)
        .map(|s| s.id.clone())
        .collect()
}

/// Nothing, the model, some supports, and both selected, by day and by
/// night: each state's colours measured on screen. A selected model, a
/// selected support and the support under the pointer are blue, each
/// clearly apart from the others, from plain models and supports, and
/// from the out-of-bounds red.
#[test]
fn selection_reads_at_a_glance_in_both_looks() {
    for bright in [true, false] {
        let mut h = Harness::new();
        if h.app.viewport.is_none() {
            return;
        }
        h.mac_dark(!bright);
        let look = if bright { "bright" } else { "dark" };
        let id = block_with_supports(&mut h);
        h.picture(&format!("selection-{look}-0-nothing"));
        h.agent_ok("select", json!({"models": [id]}));
        h.settle();
        h.picture(&format!("selection-{look}-1-model"));
        h.agent_ok(
            "select",
            json!({"models": [], "supports": some_supports(&h)}),
        );
        h.settle();
        h.picture(&format!("selection-{look}-2-supports"));
        h.agent_ok("select", json!({"models": [id]}));
        h.settle();
        h.picture(&format!("selection-{look}-3-both"));

        // Measured with the measure tool, which hides the handles drawn on
        // selected supports' ends.
        h.app.tool = crate::app::Tool::Measure;
        h.agent_ok("select", json!({"models": [], "supports": []}));
        h.settle();
        let none = h.picture(&format!("measure-{look}-nothing")).unwrap();
        h.agent_ok("select", json!({"models": [id]}));
        h.settle();
        let model_on = h.picture(&format!("measure-{look}-model")).unwrap();
        let model_px = changed(&h, &none, &model_on);
        h.agent_ok(
            "select",
            json!({"models": [], "supports": some_supports(&h)}),
        );
        h.settle();
        let sup_on = h.picture(&format!("measure-{look}-supports")).unwrap();
        let sup_px = changed(&h, &none, &sup_on);

        // The support under the pointer while picking supports.
        h.agent_ok("select", json!({"models": [], "supports": []}));
        h.app.tool = crate::app::Tool::SelectSupport;
        hover_a_support(&mut h);
        let hover_on = h.picture(&format!("selection-{look}-4-hover")).unwrap();
        let hover_px = changed(&h, &none, &hover_on);

        let model = median(&none, &model_px);
        let model_sel = median(&model_on, &model_px);
        let support = median(&none, &sup_px);
        let support_sel = median(&sup_on, &sup_px);
        let hover = median(&hover_on, &hover_px);
        let outside = {
            let [r, g, b, _] = color::outside().map(|v| (v * 255.0) as i32);
            [r, g, b]
        };
        let seen = format!(
            "{look}: model {model:?}, selected {model_sel:?}, support {support:?}, \
             selected {support_sel:?}, hover {hover:?}"
        );
        assert!(!blue(model) && !blue(support), "{seen}");
        assert!(blue(model_sel) && blue(support_sel), "{seen}");
        assert!(
            !red(model_sel) && !red(support_sel) && !red(hover),
            "{seen}"
        );
        let pairs = [
            ("model and selected model", model, model_sel, 120),
            ("support and selected support", support, support_sel, 120),
            ("selected model and support", model_sel, support_sel, 90),
            ("support and hover", support, hover, 45),
            ("hover and selected support", hover, support_sel, 90),
            ("selected model and red", model_sel, outside, 200),
            ("selected support and red", support_sel, outside, 200),
        ];
        for (what, a, b, least) in pairs {
            assert!(apart(a, b) >= least, "{what} too close; {seen}");
        }
    }
}

/// The Supports panel's count of selected supports carries a dot in the
/// selected supports' blue.
#[test]
fn selected_supports_count_has_their_blue() {
    let mut h = Harness::new();
    if h.app.viewport.is_none() {
        return;
    }
    block_with_supports(&mut h);
    h.agent_ok("select", json!({"supports": some_supports(&h)}));
    h.settle();
    h.reveal("Selected");
    let px = h.picture("selection-count").unwrap();
    let label = h.find("Selected").expect("the count's row");
    let w = h.screen.x as usize;
    let want = color::support_selected_ink();
    let row = (label.top() as usize..label.bottom() as usize)
        .flat_map(|y| (label.right() as usize..w).map(move |x| y * w + x));
    let dots = row
        .filter(|&i| (0..3).all(|k| px[i][k].abs_diff([want.r(), want.g(), want.b()][k]) <= 6))
        .count();
    assert!(dots > 10, "dot pixels {dots}");
}

/// Preferences saved when Settings offered Dark and Bright still load:
/// the old choice is ignored and the rest kept.
#[test]
fn old_window_colour_preferences_still_load() {
    let dir = std::env::temp_dir().join(format!("rs-old-look-prefs-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for old in ["dark", "bright", "automatic"] {
        let text = json!({"appearance": old, "inches": true}).to_string();
        std::fs::write(dir.join("preferences.json"), text).unwrap();
        let (p, problem) = crate::settings_ui::Preferences::load(&dir);
        assert_eq!(problem, None, "{old}");
        assert!(p.inches, "{old}: the rest kept");
        let saved = serde_json::to_value(&p).unwrap();
        assert!(saved.get("appearance").is_none(), "{old}: not written back");
    }
    std::fs::remove_dir_all(&dir).ok();
}

/// The user's model (`RS_RACK_STL`) with supports, nothing, the model and
/// some supports selected, in both looks, for a person to check
/// (`RS_UI_PICTURES`).
#[test]
#[ignore = "needs RS_RACK_STL"]
fn own_model_selection_pictures() {
    let path = std::env::var("RS_RACK_STL").expect("RS_RACK_STL");
    for bright in [true, false] {
        let mut h = Harness::new();
        if h.app.viewport.is_none() {
            return;
        }
        h.mac_dark(!bright);
        let look = if bright { "bright" } else { "dark" };
        let mesh = rs_mesh::load_model(&path).unwrap().remove(0).mesh;
        let id = h.add_mesh(mesh);
        h.key(eframe::egui::Modifiers::NONE, eframe::egui::Key::P);
        h.settle();
        h.click("1  Prepare");
        h.agent_ok("select", json!({"models": [], "supports": []}));
        h.look_at_models();
        h.settle();
        h.picture(&format!("own-selection-{look}-0-nothing"));
        h.agent_ok("select", json!({"models": [id]}));
        h.settle();
        h.picture(&format!("own-selection-{look}-1-model"));
        h.agent_ok(
            "select",
            json!({"models": [], "supports": some_supports(&h)}),
        );
        h.settle();
        h.picture(&format!("own-selection-{look}-2-supports"));
        h.agent_ok("select", json!({"models": [id]}));
        h.settle();
        h.picture(&format!("own-selection-{look}-3-both"));
    }
}

/// The orange handles on selected supports' ends: on every one when at
/// most `MAX_HANDLED` are selected, else only on the support under the
/// pointer or with an end near it, and never where the model hides them
/// (here the tips under the block, seen from above). Grabbing an end of
/// a big selection and agents' `move_support` still work.
#[test]
fn handles_only_on_few_supports_and_where_seen() {
    use crate::support_drag::{HANDLE_GRAB, MAX_HANDLED, SupportPart, handle_at, handles};
    let mut h = Harness::new();
    if h.app.viewport.is_none() {
        return;
    }
    block_with_supports(&mut h);
    let rect = h.app.view_rect.unwrap();
    let all: Vec<String> = h.app.scene.supports.iter().map(|s| s.id.clone()).collect();
    assert!(all.len() > MAX_HANDLED);
    let ids = |shown: &[(crate::support_drag::SupportDrag, eframe::egui::Pos2)]| {
        let mut v: Vec<String> = shown.iter().map(|(d, _)| d.id.clone()).collect();
        v.sort();
        v.dedup();
        v
    };

    // A few in the front row with their tips well in under the block (the
    // outline row's tips sit on its edge, in sight): each shows its base
    // (seen); none its tip (under the block).
    let edge = h.app.scene.objects[0].world_bounds().min.y + 1.0;
    let mut front: Vec<_> = h
        .app
        .scene
        .supports
        .iter()
        // Standing on the plate: a branch's foot is on its column.
        .filter(|s| s.tip[1] > edge && !s.base_on_model && s.parent_tip_id.is_none())
        .cloned()
        .collect();
    front.sort_by(|a, b| a.base[1].total_cmp(&b.base[1]));
    let few: Vec<String> = front.iter().take(3).map(|s| s.id.clone()).collect();
    h.agent_ok("select", json!({"supports": few}));
    h.step(Vec::new());
    let shown = handles(&mut h.app, rect, None);
    let mut want = few.clone();
    want.sort();
    assert_eq!(ids(&shown), want);
    assert!(shown.iter().any(|(d, _)| d.part == SupportPart::Base));
    assert!(
        shown.iter().all(|(d, _)| d.part != SupportPart::Tip),
        "a tip hidden by the block has a handle"
    );
    h.picture("handles-few");

    // Many: none until the pointer is on one; then only that one's.
    h.agent_ok("select", json!({"supports": all}));
    h.step(vec![eframe::egui::Event::PointerGone]);
    assert!(handles(&mut h.app, rect, None).is_empty());
    hover_a_support(&mut h);
    let under = h.app.supports.hovered.unwrap();
    let pointer = h.ctx.input(|i| i.pointer.hover_pos());
    let shown = handles(&mut h.app, rect, pointer);
    // That one's, and any other's only with an end right by the pointer
    // (under a flat underside supports stand close together).
    let hovered = h.app.scene.supports[under].id.clone();
    let q = pointer.expect("a pointer");
    assert!(ids(&shown).contains(&hovered), "{:?}", ids(&shown));
    for id in ids(&shown).iter().filter(|&id| *id != hovered) {
        assert!(
            shown
                .iter()
                .any(|(d, p)| &d.id == id && p.distance(q) <= HANDLE_GRAB),
            "{id} has handles but no end by the pointer"
        );
    }
    h.picture("handles-many-hover");

    // An end of a big selection can be grabbed where it shows.
    let base = shown
        .iter()
        .find(|(d, _)| d.part == SupportPart::Base)
        .map(|(_, p)| *p)
        .expect("a base handle under the pointer's support");
    h.step(vec![eframe::egui::Event::PointerMoved(base)]);
    let grabbed = handle_at(&mut h.app, base, rect, false).expect("grabbed");
    assert_eq!(grabbed.part, SupportPart::Base);

    // Agents move any selected support's end, shown or not.
    let s = h.app.scene.supports[0].clone();
    h.agent_ok(
        "move_support",
        json!({"id": s.id, "base": [s.base[0] - 1.0, s.base[1]]}),
    );
    let moved = h.app.scene.supports.iter().find(|m| m.id == s.id).unwrap();
    assert!(
        (moved.base[0] - (s.base[0] - 1.0)).abs() < 0.01,
        "{moved:?}"
    );
}
