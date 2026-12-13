//! The left sidebar: open with names by default, dragged between its
//! limits by its edge, closed and opened by its edge, the title bar's
//! button, its key (Cmd+\\), the View menu and agents, sliding as it goes,
//! peeking from the window's left edge while closed, over the 3-D view in
//! a narrow window, and remembered.

use eframe::egui::{self, Event, Key, Modifiers, PointerButton, Pos2, Rect};
use serde_json::json;

use crate::layout::{SIDEBAR_MAX, SIDEBAR_MIN, SIDEBAR_W};
use crate::sidebar;
use crate::ui_kit::tokens::color;
use crate::ui_kit::tokens::space;
use crate::ui_tests::Harness;

const TOOLS: [&str; 4] = ["Move tool", "Rotate tool", "Scale tool", "Lay flat tool"];

fn sidebar_harness() -> Harness {
    let mut h = Harness::new();
    h.add_block([10.0, 10.0, 10.0]);
    h.settle();
    h
}

/// The sidebar's width as drawn: the Move tool's row spans it but for
/// its margins, so its right side plus the margin.
fn drawn_width(h: &Harness) -> Option<f32> {
    let row = h.find("Move tool")?;
    Some(row.right() + row.left())
}

fn shown(h: &Harness) -> bool {
    TOOLS.iter().all(|t| h.has(t))
}

fn press(h: &mut Harness, at: Pos2) {
    h.step(vec![Event::PointerMoved(at)]);
    h.step(vec![Event::PointerButton {
        pos: at,
        button: PointerButton::Primary,
        pressed: true,
        modifiers: Modifiers::NONE,
    }]);
}

fn release(h: &mut Harness, at: Pos2) {
    h.step(vec![Event::PointerButton {
        pos: at,
        button: PointerButton::Primary,
        pressed: false,
        modifiers: Modifiers::NONE,
    }]);
    h.step(Vec::new());
}

/// Drag the sidebar's edge to `x`, in small steps as a hand would.
fn drag_edge_to(h: &mut Harness, x: f32) {
    let edge = h.find("Sidebar edge").expect("the sidebar's edge");
    let from = edge.center();
    press(h, from);
    for i in 1..=10 {
        let t = i as f32 / 10.0;
        let p = Pos2::new(from.x + (x - from.x) * t, from.y);
        h.step(vec![Event::PointerMoved(p)]);
    }
    release(h, Pos2::new(x, from.y));
    h.settle();
}

#[test]
fn it_opens_with_names_and_closes_by_key_button_edge_and_menu() {
    let mut h = sidebar_harness();
    // Open at first, every tool with its name, as wide as it is set.
    assert!(sidebar::is_open(&h.app));
    assert!(shown(&h), "{:?}", h.labels());
    let w = drawn_width(&h).unwrap();
    assert!((w - SIDEBAR_W).abs() < 1.0, "{w}");
    // The 3-D view meets it.
    let view = h.app.view_rect.unwrap();
    assert!((view.left() - SIDEBAR_W).abs() < 1.0, "{view:?}");
    h.picture("sidebar-open");

    // The key closes it: the tools go, and the view takes the room,
    // inset from the window's side as from its others.
    h.key(Modifiers::MAC_CMD | Modifiers::COMMAND, Key::Backslash);
    h.settle();
    assert!(!sidebar::is_open(&h.app));
    assert!(TOOLS.iter().all(|t| !h.has(t)), "{:?}", h.labels());
    let view = h.app.view_rect.unwrap();
    assert!(
        (view.left() - f32::from(space::VIEW_INSET)).abs() < 1.0,
        "{view:?}"
    );
    h.picture("sidebar-closed");
    // And opens it again.
    h.key(Modifiers::MAC_CMD | Modifiers::COMMAND, Key::Backslash);
    h.settle();
    assert!(shown(&h));

    // The title bar's button says what it will do, and its tip the key.
    let button = h.find("Close sidebar").unwrap();
    h.step(vec![Event::PointerMoved(button.center())]);
    for _ in 0..90 {
        h.step(Vec::new());
    }
    let words: Vec<String> = h.texts().into_iter().map(|(t, _, _)| t).collect();
    assert!(
        words.iter().any(|t| t == "Close sidebar (Cmd+Backslash)"),
        "{words:?}"
    );
    h.picture("sidebar-button-tip");
    h.click("Close sidebar");
    h.settle();
    assert!(!sidebar::is_open(&h.app) && !shown(&h));
    h.click("Open sidebar");
    h.settle();
    assert!(sidebar::is_open(&h.app) && shown(&h));

    // A click on its edge closes it.
    let edge = h.find("Sidebar edge").unwrap();
    h.click_at(edge.center());
    h.settle();
    assert!(!sidebar::is_open(&h.app));
    assert!(!h.has("Sidebar edge"));

    // So does the View menu's tick.
    h.menu("View");
    h.click("Sidebar");
    h.settle();
    assert!(sidebar::is_open(&h.app) && shown(&h));

    // A tool picked from it is the tool in use.
    h.click("Scale tool");
    assert_eq!(h.app.tool, crate::app::Tool::Scale);

    // The key waits while words are typed in a field.
    h.click("1  Prepare");
    h.click(crate::settings_search::BOX_NAME);
    h.key(Modifiers::MAC_CMD | Modifiers::COMMAND, Key::Backslash);
    assert!(sidebar::is_open(&h.app));
}

#[test]
fn its_edge_drags_between_the_limits_and_closes_at_the_window_side() {
    let mut h = sidebar_harness();
    let max = sidebar::range(h.screen.x).max;
    assert_eq!(max, SIDEBAR_MAX);
    // The pointer changes to the resize arrows over the edge.
    let edge = h.find("Sidebar edge").unwrap();
    h.step(vec![Event::PointerMoved(edge.center())]);
    h.step(Vec::new());
    assert_eq!(h.cursor, egui::CursorIcon::ResizeHorizontal);
    // Wider: up to its widest, no further.
    drag_edge_to(&mut h, 240.0);
    assert!((h.app.settings.prefs.sidebar_width - 240.0).abs() < 1.0);
    assert!((drawn_width(&h).unwrap() - 240.0).abs() < 1.0);
    drag_edge_to(&mut h, 700.0);
    assert_eq!(h.app.settings.prefs.sidebar_width, max);
    assert!((h.app.view_rect.unwrap().left() - max).abs() < 1.0);
    // Narrower: down to its narrowest, where it stays open.
    drag_edge_to(&mut h, 100.0);
    assert_eq!(h.app.settings.prefs.sidebar_width, SIDEBAR_MIN);
    assert!(sidebar::is_open(&h.app) && shown(&h));
    h.picture("sidebar-narrowest");
    // Let go near the window's side: it closes, keeping the width it had
    // for when it opens again.
    drag_edge_to(&mut h, 220.0);
    drag_edge_to(&mut h, 12.0);
    assert!(!sidebar::is_open(&h.app));
    assert!((h.app.settings.prefs.sidebar_width - 220.0).abs() < 1.0);
    h.key(Modifiers::MAC_CMD | Modifiers::COMMAND, Key::Backslash);
    h.settle();
    assert!((drawn_width(&h).unwrap() - 220.0).abs() < 1.0);

    // A small window keeps a quarter of it at most.
    assert_eq!(sidebar::range(640.0).max, SIDEBAR_MIN);
    assert_eq!(sidebar::range(1000.0).max, 250.0);
}

#[test]
fn names_never_run_past_the_sidebar() {
    let mut h = sidebar_harness();
    h.click("1  Prepare");
    for w in [SIDEBAR_MIN, SIDEBAR_W, SIDEBAR_MAX] {
        h.agent_ok("set_sidebar", json!({"width": w}));
        h.settle();
        // Every word drawn in the sidebar ends inside it, left of its
        // edge with the row's margin.
        let side = Rect::from_min_max(Pos2::new(0.0, 40.0), Pos2::new(w, h.screen.y - 40.0));
        let mut seen = 0;
        for (text, r, _) in h.texts() {
            if side.contains(r.left_center()) && r.left() > 8.0 {
                seen += 1;
                assert!(r.right() <= w - 7.5, "{text:?} at {r:?} in {w}");
            }
        }
        assert!(seen >= 12, "{w}: {seen} names");
    }
    // A name longer than its row ends in "…" inside the row, and its key
    // is left out for want of room.
    let ctx = egui::Context::default();
    crate::theme::install(&ctx);
    let row = Rect::from_min_size(Pos2::new(8.0, 8.0), egui::vec2(120.0, 40.0));
    let raw = egui::RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(400.0, 200.0))),
        ..Default::default()
    };
    let mut out = ctx.run_ui(raw, |ui| {
        crate::icons::strip_row(
            ui,
            row,
            egui::Id::unique("long row"),
            crate::icons::Icon::Move,
            false,
            "A very long tool name indeed",
            "T",
        );
    });
    fn walk(s: &egui::Shape, out: &mut Vec<(String, char, Rect)>) {
        match s {
            egui::Shape::Text(t) => {
                let last = t
                    .galley
                    .rows
                    .iter()
                    .flat_map(|r| r.row.glyphs.iter())
                    .last()
                    .map_or(' ', |g| g.chr);
                let r = t.galley.rect.translate(t.pos.to_vec2());
                out.push((t.galley.text().to_owned(), last, r));
            }
            egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, out)),
            _ => {}
        }
    }
    out.textures_delta.clear();
    let mut texts = Vec::new();
    for c in &out.shapes {
        walk(&c.shape, &mut texts);
    }
    assert_eq!(texts.len(), 1, "{texts:?}");
    let (_, last, r) = &texts[0];
    assert_eq!(*last, '\u{2026}', "{texts:?}");
    assert!(r.right() <= row.right() - 7.5, "{r:?}");
}

#[test]
fn it_is_remembered_across_a_restart() {
    let dir = std::env::temp_dir().join(format!("rs-sidebar-ui-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    {
        let mut h = Harness::in_folder(Some(dir.clone()));
        crate::settings_ui::startup(&mut h.app);
        h.settle();
        assert!(sidebar::is_open(&h.app));
        drag_edge_to(&mut h, 236.0);
        h.key(Modifiers::MAC_CMD | Modifiers::COMMAND, Key::Backslash);
        h.settle();
        crate::settings_ui::clean_exit(&mut h.app);
    }
    let mut h = Harness::in_folder(Some(dir.clone()));
    crate::settings_ui::startup(&mut h.app);
    h.settle();
    assert!(!sidebar::is_open(&h.app), "came back open");
    assert!(!shown(&h));
    assert!((h.app.settings.prefs.sidebar_width - 236.0).abs() < 1.0);
    h.click("Open sidebar");
    h.settle();
    assert!((drawn_width(&h).unwrap() - 236.0).abs() < 1.0);
    let _ = std::fs::remove_dir_all(&dir);
}

/// With motion on it slides away as one piece over a quarter second, the
/// view's edge following, and stops closed; with Reduce motion it goes at
/// once.
#[test]
fn it_slides_and_the_slide_finishes() {
    let mut h = sidebar_harness();
    h.app.settings.prefs.reduce_motion = false;
    h.settle();
    let start = h.find("Move tool").unwrap();
    h.key(Modifiers::MAC_CMD | Modifiers::COMMAND, Key::Backslash);
    let mut lefts = vec![start.left()];
    let mut views = vec![h.app.view_rect.unwrap().left()];
    for _ in 0..40 {
        h.step(Vec::new());
        if let Some(r) = h.find("Move tool") {
            // The row keeps its width: it moves, it does not squash.
            assert!((r.width() - start.width()).abs() < 0.5, "{r:?}");
            lefts.push(r.left());
        }
        views.push(h.app.view_rect.unwrap().left());
    }
    // Part way at some frames, then gone.
    assert!(lefts.len() > 4, "{lefts:?}");
    assert!(lefts.windows(2).all(|w| w[1] <= w[0] + 0.01), "{lefts:?}");
    assert!(views.windows(2).all(|w| w[1] <= w[0] + 0.01), "{views:?}");
    assert!(!shown(&h));
    assert!((views.last().unwrap() - f32::from(space::VIEW_INSET)).abs() < 1.0);
    // Ease-out: the first half of the slide covers most of the way.
    let mid = lefts[lefts.len() / 2];
    assert!(start.left() - mid > (start.left() - lefts.last().unwrap()) * 0.5);
    // The slide takes about a quarter second at 60 frames a second.
    let frames = views.iter().position(|v| (*v - 8.0).abs() < 0.5).unwrap();
    assert!((10..=22).contains(&frames), "{frames} frames");
    // Back open, it ends where it started.
    h.key(Modifiers::MAC_CMD | Modifiers::COMMAND, Key::Backslash);
    for _ in 0..40 {
        h.step(Vec::new());
    }
    assert_eq!(h.find("Move tool").unwrap(), start);

    // Reduce motion: closed the next frame.
    h.app.settings.prefs.reduce_motion = true;
    h.settle();
    h.key(Modifiers::MAC_CMD | Modifiers::COMMAND, Key::Backslash);
    assert!(!shown(&h));
    assert!((h.app.view_rect.unwrap().left() - 8.0).abs() < 0.5);
}

#[test]
fn closed_it_peeks_from_the_window_edge_in_both_looks() {
    for dark in [true, false] {
        let mut h = sidebar_harness();
        h.mac_dark(dark);
        h.key(Modifiers::MAC_CMD | Modifiers::COMMAND, Key::Backslash);
        h.settle();
        assert!(!shown(&h));
        // Rest on the window's left edge: it comes in over the view as a
        // card, the tools usable.
        h.step(vec![Event::PointerMoved(Pos2::new(3.0, 400.0))]);
        h.settle();
        assert!(shown(&h), "{:?}", h.labels());
        let state = h.agent_ok("get_state", json!({}));
        assert_eq!(state["sidebar"]["peeking"], json!(true), "{state}");
        assert_eq!(state["sidebar"]["open"], json!(false));
        let card = color::popout();
        let w = sidebar::width(&h.app, h.screen.x);
        assert!(
            h.filled_rects()
                .iter()
                .any(|(r, c)| *c == card && (r.width() - w).abs() < 1.0 && r.left().abs() < 1.0),
            "no peek card"
        );
        h.picture(if dark {
            "sidebar-peek-dark"
        } else {
            "sidebar-peek-light"
        });
        let scale = h.find("Scale tool").unwrap();
        h.click_at(scale.center());
        assert_eq!(h.app.tool, crate::app::Tool::Scale);
        assert!(shown(&h), "it stays while the pointer is on it");
        // Off it: it goes again; the sidebar stays closed.
        h.step(vec![Event::PointerMoved(Pos2::new(700.0, 400.0))]);
        h.settle();
        assert!(!shown(&h));
        assert!(!sidebar::is_open(&h.app));
        // A drag in the view that passes the edge does not bring it.
        press(&mut h, Pos2::new(600.0, 400.0));
        h.step(vec![Event::PointerMoved(Pos2::new(2.0, 400.0))]);
        h.step(Vec::new());
        h.step(Vec::new());
        assert!(!shown(&h));
        release(&mut h, Pos2::new(2.0, 400.0));
    }
}

#[test]
fn agents_open_close_and_size_it() {
    let mut h = sidebar_harness();
    let state = h.agent_ok("get_state", json!({}));
    let s = &state["sidebar"];
    assert_eq!(s["open"], json!(true), "{state}");
    assert_eq!(s["width"], json!(SIDEBAR_W));
    assert_eq!(s["min_width"], json!(SIDEBAR_MIN));
    assert_eq!(s["max_width"], json!(SIDEBAR_MAX));
    let v = h.agent_ok("set_sidebar", json!({"open": false}));
    assert_eq!(v["open"], json!(false));
    h.settle();
    assert!(!shown(&h));
    let v = h.agent_ok("set_sidebar", json!({"open": true, "width": 250}));
    assert_eq!(v["open"], json!(true));
    assert_eq!(v["width"], json!(250.0));
    h.settle();
    assert!((drawn_width(&h).unwrap() - 250.0).abs() < 1.0);
    // Out of range: refused, with the range.
    let err = h.agent("set_sidebar", json!({"width": 500})).unwrap_err();
    assert!(err.contains("168") && err.contains("280"), "{err}");
    assert_eq!(h.app.settings.prefs.sidebar_width, 250.0);
    // The edge, the button and the key are there for agents too.
    let controls = h.agent_ok("get_controls", json!({}));
    let text = controls.to_string();
    assert!(
        text.contains("Sidebar edge") && text.contains("Close sidebar"),
        "{text}"
    );
    h.agent_ok("press_key", json!({"keys": "cmd+\\"}));
    h.settle();
    assert!(!sidebar::is_open(&h.app));
}

/// The panels' hide key hides the sidebar with them; the sidebar's key
/// brings both back.
#[test]
fn hidden_panels_come_back_with_the_sidebar() {
    let mut h = sidebar_harness();
    h.key(
        Modifiers::CTRL | Modifiers::MAC_CMD | Modifiers::COMMAND,
        Key::S,
    );
    h.settle();
    assert!(h.app.hide_panels && !shown(&h));
    assert!(h.has("Open sidebar"));
    h.key(Modifiers::MAC_CMD | Modifiers::COMMAND, Key::Backslash);
    h.settle();
    assert!(!h.app.hide_panels && shown(&h));
}

/// A window narrower than [`sidebar::DOCK_FROM`] keeps it out of the 3-D
/// view's way, though it stays open: the view takes the room, its key and
/// button show it as a card over the view, a click in the view puts it
/// away, and a wider window brings it back beside the view.
#[test]
fn a_narrow_window_shows_it_over_the_view() {
    let mut h = sidebar_harness();
    h.screen = egui::Vec2::from(crate::layout::MIN_WINDOW);
    h.settle();
    assert!(sidebar::is_open(&h.app));
    assert!(!shown(&h), "{:?}", h.labels());
    let view = h.app.view_rect.unwrap();
    let inset = f32::from(space::VIEW_INSET);
    assert!((view.left() - inset).abs() < 1.0, "{view:?}");
    let state = h.agent_ok("get_state", json!({}));
    assert_eq!(state["sidebar"]["fits"], json!(false), "{state}");

    // Its key shows it over the view, which keeps its room.
    h.key(Modifiers::MAC_CMD | Modifiers::COMMAND, Key::Backslash);
    h.settle();
    assert!(shown(&h) && sidebar::peeking(&h.ctx));
    let over = h.app.view_rect.unwrap();
    assert!((over.left() - inset).abs() < 1.0, "{over:?}");
    h.picture("sidebar-narrow-over-view");
    // A tool picked from it is the tool in use; it stays meanwhile.
    h.click("Scale tool");
    h.settle();
    assert_eq!(h.app.tool, crate::app::Tool::Scale);
    assert!(shown(&h));
    // A click in the view puts it away.
    h.click_at(Pos2::new(view.right() - 40.0, view.center().y));
    h.settle();
    assert!(!shown(&h) && !sidebar::peeking(&h.ctx));
    // The title bar's button shows it and puts it away too.
    h.click("Open sidebar");
    h.settle();
    assert!(shown(&h));
    h.click("Close sidebar");
    h.settle();
    assert!(!shown(&h));
    // Still open as far as it is kept: a wider window has it beside the
    // view again.
    assert!(sidebar::is_open(&h.app));
    h.screen = egui::vec2(1440.0, 900.0);
    h.settle();
    assert!(shown(&h));
    let view = h.app.view_rect.unwrap();
    assert!((view.left() - SIDEBAR_W).abs() < 1.0, "{view:?}");
}
