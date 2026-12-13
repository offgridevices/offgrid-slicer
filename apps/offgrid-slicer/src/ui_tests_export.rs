//! The Preview step: one panel with the print file's numbers and buttons,
//! the layer bar on the right edge of the 3-D view with its playback
//! (Play/Pause, Speed, Reset), and the print simulator.

use eframe::egui::{Event, Key, Modifiers, PointerButton, Pos2, Rect, Vec2};
use serde_json::json;

use crate::layer_bar::full_view;
use crate::ui_kit::tokens::color;
use crate::ui_tests::Harness;

/// A block sliced on the Export step.
fn sliced(size: [f64; 3]) -> Harness {
    let mut h = Harness::new();
    h.add_block(size);
    h.click("2  Preview");
    h.settle();
    assert!(h.app.sliced.as_ref().is_some_and(|s| s.layers.len() > 20));
    h
}

fn last(h: &Harness) -> usize {
    h.app.sliced.as_ref().unwrap().layers.len() - 1
}

/// Frames for a while, so playing layers move on.
fn run(h: &mut Harness, frames: usize) {
    for _ in 0..frames {
        std::thread::sleep(std::time::Duration::from_millis(15));
        h.step(Vec::new());
    }
}

/// The layer bar on screen.
fn bar(h: &Harness) -> Rect {
    let bars: Vec<_> = h
        .widgets
        .iter()
        .filter(|(l, _)| l == "Layer bar")
        .map(|(_, r)| *r)
        .collect();
    assert_eq!(bars.len(), 1, "{:?}", h.labels());
    bars[0]
}

/// Press at `from`, move to `to` in a few steps, and let go.
fn drag(h: &mut Harness, from: Pos2, to: Pos2) {
    h.step(vec![Event::PointerMoved(from)]);
    h.step(vec![Event::PointerButton {
        pos: from,
        button: PointerButton::Primary,
        pressed: true,
        modifiers: Modifiers::NONE,
    }]);
    for k in 1..=6 {
        h.step(vec![Event::PointerMoved(
            from + (to - from) * k as f32 / 6.0,
        )]);
    }
    h.step(vec![Event::PointerButton {
        pos: to,
        button: PointerButton::Primary,
        pressed: false,
        modifiers: Modifiers::NONE,
    }]);
    h.step(Vec::new());
}

/// Scroll by `lines` wheel notches (up is positive) with the pointer at `at`.
fn wheel(h: &mut Harness, at: Pos2, lines: f32) {
    h.step(vec![Event::PointerMoved(at)]);
    h.step(vec![Event::MouseWheel {
        unit: eframe::egui::MouseWheelUnit::Line,
        delta: Vec2::new(0.0, lines),
        phase: eframe::egui::TouchPhase::Move,
        source: eframe::egui::MouseWheelSource::Unknown,
        modifiers: Modifiers::NONE,
    }]);
    h.step(Vec::new());
}

/// One panel on the right, as on Prepare: the 3-D view is as wide, and the
/// layer bar stands tall at the view's right edge, beside the panel; the
/// typed layer number stays in the panel, under the export buttons.
#[test]
fn the_layer_bar_stands_at_the_right_of_the_view() {
    let mut h = sliced([10.0, 10.0, 3.0]);
    let export_view = h.app.view_rect.unwrap();
    let button = h.find("Export slices to file").unwrap();
    assert!(!h.has("Layer preview"), "{:?}", h.labels());
    let b = bar(&h);
    // Upright, in the view and against its right edge, most of its height.
    assert!(b.height() > 5.0 * b.width(), "{b:?}");
    assert!(b.right() <= export_view.right() && export_view.right() - b.right() < 30.0);
    assert!(
        b.height() > export_view.height() / 2.0,
        "{b:?} in {export_view:?}"
    );
    assert!(export_view.right() <= button.left());
    // Its playback buttons under it.
    for name in ["Play", "Speed 1×", "Reset"] {
        let r = h.find(name).unwrap_or_else(|| panic!("no {name}"));
        assert!(
            r.top() > b.bottom() && (r.center().x - b.center().x).abs() < 2.0,
            "{name}"
        );
    }
    let layer = h.find("Layer").unwrap();
    assert!(layer.left() >= button.left() - 1.0 && layer.top() > button.bottom());
    h.picture("preview-layer-bar");
    h.click("1  Prepare");
    h.step(Vec::new());
    let prepare_view = h.app.view_rect.unwrap();
    assert!((prepare_view.width() - export_view.width()).abs() < 1.0);
    assert!(!h.has("Layer bar") && !h.has("Play"), "only on Preview");
    // Moved to the File menu: no longer in the panel.
    h.click("2  Preview");
    h.step(Vec::new());
    for gone in [
        "Export 3D",
        "Export models (STL, OBJ, 3MF)…",
        "Save project…",
    ] {
        assert!(!h.has(gone), "{gone}");
    }
}

/// Dragging the bar shows the layer under the pointer, live: the bottom is
/// the first layer and the top the last; a click on the rail goes there.
#[test]
fn dragging_the_layer_bar_moves_through_the_layers() {
    let mut h = sliced([10.0, 10.0, 6.0]);
    let top = last(&h);
    let b = bar(&h);
    let camera = h.app.viewport.as_ref().unwrap().camera;
    let (x, low, high) = (b.center().x, b.bottom() - 2.0, b.top() + 2.0);
    drag(&mut h, Pos2::new(x, high), Pos2::new(x, low));
    assert_eq!(h.app.layer, 0, "the bottom is the first layer");
    // Live: half way up while still held.
    let mid = Pos2::new(x, b.center().y);
    h.step(vec![Event::PointerMoved(Pos2::new(x, low))]);
    h.step(vec![Event::PointerButton {
        pos: Pos2::new(x, low),
        button: PointerButton::Primary,
        pressed: true,
        modifiers: Modifiers::NONE,
    }]);
    for k in 1..=4 {
        h.step(vec![Event::PointerMoved(
            Pos2::new(x, low) + (mid - Pos2::new(x, low)) * k as f32 / 4.0,
        )]);
    }
    let held = h.app.layer;
    assert!(held.abs_diff(top / 2) <= top / 10 + 1, "{held} of {top}");
    h.step(vec![Event::PointerButton {
        pos: mid,
        button: PointerButton::Primary,
        pressed: false,
        modifiers: Modifiers::NONE,
    }]);
    // Its number and height show beside the handle.
    let z = h.app.sliced.as_ref().unwrap().layers[held].top_z_mm;
    let text: Vec<String> = h.texts().into_iter().map(|t| t.0).collect();
    assert!(
        text.contains(&(held + 1).to_string()),
        "the layer number beside the handle: {text:?}"
    );
    assert!(
        text.contains(&crate::units::len(z, 3)),
        "the layer height beside the handle: {text:?}"
    );
    h.picture("preview-layer-bar-dragged");
    // A drag to the top is the whole model again.
    drag(&mut h, mid, Pos2::new(x, high));
    assert_eq!(h.app.layer, top);
    assert!(full_view(&h.app));
    // A click low on the rail goes there.
    h.click_at(Pos2::new(x, low));
    assert_eq!(h.app.layer, 0);
    // The 3-D view did not turn or slide under the bar.
    let now = &h.app.viewport.as_ref().unwrap().camera;
    assert_eq!(
        (now.yaw, now.pitch, now.target),
        (camera.yaw, camera.pitch, camera.target)
    );
}

/// The mouse wheel over the bar steps the layers (up is up) and does not
/// zoom the view; elsewhere it zooms as before.
#[test]
fn the_wheel_over_the_layer_bar_steps_layers() {
    let mut h = sliced([10.0, 10.0, 6.0]);
    let top = last(&h);
    let b = bar(&h);
    let distance = h.app.viewport.as_ref().unwrap().camera.distance;
    wheel(&mut h, b.center(), -3.0);
    assert_eq!(h.app.layer, top - 3);
    wheel(&mut h, b.center(), 1.0);
    assert_eq!(h.app.layer, top - 2);
    assert_eq!(
        h.app.viewport.as_ref().unwrap().camera.distance,
        distance,
        "no zoom over the bar"
    );
    // Not past either end.
    wheel(&mut h, b.center(), 50.0);
    assert_eq!(h.app.layer, top);
}

/// The layer moves by the arrow and page keys and an agent, and only the
/// print up to it shows; resting on a layer below the top draws it as the
/// pixels the printer lights.
#[test]
fn the_layer_moves_by_keys_and_agents_and_shows_its_pixels() {
    let mut h = sliced([10.0, 6.0, 3.0]);
    let top = last(&h);
    assert_eq!(h.app.layer, top, "a first slice shows the top");
    assert!(full_view(&h.app));
    // The pixels are made in the background: once to start them, then
    // when they are done.
    let pixels = |h: &mut Harness| {
        h.app.draw_items();
        h.settle();
        h.app
            .draw_items()
            .into_iter()
            .find(|d| d.color == color::LAYER_PIXELS)
    };
    assert!(pixels(&mut h).is_none(), "none on the whole model");
    h.key(Modifiers::NONE, Key::ArrowDown);
    assert_eq!(h.app.layer, top - 1);
    h.key(Modifiers::SHIFT, Key::ArrowDown);
    assert_eq!(h.app.layer, top - 6);
    h.key(Modifiers::NONE, Key::ArrowUp);
    assert_eq!(h.app.layer, top - 5);
    h.key(Modifiers::NONE, Key::PageDown);
    assert_eq!(h.app.layer, top - 15);
    h.key(Modifiers::NONE, Key::PageUp);
    assert_eq!(h.app.layer, top - 5);
    h.key(Modifiers::NONE, Key::End);
    assert_eq!(h.app.layer, 0);
    h.key(Modifiers::NONE, Key::Home);
    assert_eq!(h.app.layer, top);
    // The bar, as an agent sets it (from 1), and the typed number.
    h.agent_ok("set_value", json!({"name": "Layer bar", "value": 7}));
    assert_eq!(h.app.layer, 6);
    let c = h.agent_ok("get_controls", json!({}));
    assert!(c.to_string().contains("Layer bar"), "{c}");
    h.agent_ok("set_value", json!({"name": "Layer", "value": 10}));
    assert_eq!(h.app.layer, 9);
    assert!(!full_view(&h.app));
    let s = h.app.sliced.as_ref().unwrap();
    let z = s.layers[9].top_z_mm;
    let d = pixels(&mut h).expect("the layer's pixels");
    assert!((d.mesh.bounds().min.z - z).abs() < 0.02);
    // Cmd+L puts the cursor in the layer number.
    h.key(Modifiers::COMMAND, Key::L);
    h.step(Vec::new());
    let focused = h.ctx.memory(|m| m.focused());
    assert!(focused.is_some());
}

/// The speed button steps 1×, 2×, 4×, 8× and back to 1×, saying which.
#[test]
fn speed_button_cycles() {
    let mut h = sliced([10.0, 10.0, 3.0]);
    assert_eq!(h.app.play_speed, 1);
    for (now, next) in [(1, 2), (2, 4), (4, 8), (8, 1)] {
        h.click(&format!("Speed {now}×"));
        assert_eq!(h.app.play_speed, next);
        assert!(h.has(&format!("Speed {next}×")), "{:?}", h.labels());
    }
    // Faster plays more layers in the same time.
    h.click("Speed 1×");
    h.click("Speed 2×");
    h.click("Speed 4×");
    assert_eq!(h.app.play_speed, 8);
    h.app.layer = 0;
    h.click("Play");
    run(&mut h, 4);
    assert!(h.app.layer >= 8, "{}", h.app.layer);
}

/// Play steps up through the layers and Pause holds them; moving the bar
/// ends playing there; played to the top, the whole model is back.
#[test]
fn play_pause_and_stop() {
    let mut h = sliced([10.0, 10.0, 6.0]);
    // From the top, playing starts at the first layer.
    h.click("Play");
    assert!(h.app.playing.is_some());
    run(&mut h, 20);
    let at = h.app.layer;
    assert!(at > 0 && at < last(&h), "{at}");
    assert!(
        h.find("Reset").is_some() && !full_view(&h.app),
        "Reset while playing"
    );
    h.picture("export-playing");
    h.click("Pause");
    assert!(h.app.playing.is_none() && h.app.play_paused);
    let held = h.app.layer;
    run(&mut h, 10);
    assert_eq!(h.app.layer, held, "paused");
    // Moving the bar ends playing where it is put: at the first layer here.
    h.click("Play");
    assert!(h.app.playing.is_some());
    h.agent_ok("set_value", json!({"name": "Layer bar", "value": 1}));
    assert!(h.app.playing.is_none() && !h.app.play_paused);
    assert_eq!(h.app.layer, 0);
    // Played through, it ends on the whole model.
    h.click("Speed 1×");
    h.click("Speed 2×");
    h.click("Speed 4×");
    h.agent_ok("click", json!({"name": "Play"}));
    let t0 = std::time::Instant::now();
    while h.app.playing.is_some() {
        assert!(t0.elapsed().as_secs() < 30, "still playing");
        run(&mut h, 1);
    }
    assert_eq!(h.app.layer, last(&h));
    assert!(full_view(&h.app));
    // Leaving the step pauses it.
    h.click("Speed 8×");
    h.app.layer = 0;
    h.click("Play");
    h.click("1  Prepare");
    h.step(Vec::new());
    assert!(h.app.playing.is_none() && h.app.play_paused);
}

/// Reset brings back the whole sliced model from a layer, a paused
/// playback or the print simulator, and is the only way back that is
/// needed; there is nothing to reset on the whole model.
#[test]
fn reset_returns_to_the_full_view() {
    let mut h = sliced([10.0, 10.0, 3.0]);
    let top = last(&h);
    assert!(
        h.agent("click", json!({"name": "Reset"})).is_err(),
        "nothing to reset"
    );
    h.app.layer = top / 2;
    h.step(Vec::new());
    h.picture("export-on-a-layer");
    h.click("Reset");
    assert_eq!(h.app.layer, top);
    assert!(full_view(&h.app));
    // From a pause.
    h.click("Play");
    run(&mut h, 5);
    h.click("Pause");
    h.agent_ok("click", json!({"name": "Reset"}));
    assert!(full_view(&h.app) && h.app.layer == top);
    // From the print simulator.
    h.click("Print simulator");
    assert!(h.app.simulator && !full_view(&h.app));
    h.click("Reset");
    assert!(!h.app.simulator && full_view(&h.app));
    h.picture("export-normal");
}

/// The layer controls keep only what is needed: no choice of what to show
/// around the layer, no 2-D picture or its flip, no pixel switch (the
/// pixels show by themselves on a layer), and no Stop (Pause holds, and
/// the bar goes to any layer).
#[test]
fn layer_controls_are_reduced() {
    let h = sliced([10.0, 10.0, 3.0]);
    for gone in [
        "Show",
        "Whole",
        "Printed",
        "This layer",
        "To print",
        "As written to the file",
        "Printed pixels in 3-D",
        "Layer preview",
        "Stop",
    ] {
        assert!(!h.has(gone), "{gone} still there");
    }
    for kept in [
        "Play",
        "Speed 1×",
        "Reset",
        "Print simulator",
        "Layer",
        "Layer bar",
    ] {
        assert!(h.has(kept), "no {kept}: {:?}", h.labels());
    }
}

/// The print simulator turns the Export view over, shows the printer at
/// the current layer and how long the print has run; it ends when
/// switched off or when leaving Export.
#[test]
fn print_simulator_turns_the_view_over_at_the_layer() {
    let mut h = Harness::new();
    h.add_tee();
    h.click("2  Preview");
    h.settle();
    let n = h.app.sliced.as_ref().unwrap().layers.len();
    h.app.layer = n / 2;
    h.click("Print simulator");
    assert!(h.app.simulator && crate::simulator::active(&h.app));
    h.step(Vec::new());
    assert!(h.app.viewport.as_ref().unwrap().camera.upside_down);
    assert!(
        h.labels().iter().any(|l| l.contains("printed of")),
        "{:?}",
        h.labels()
    );
    let half = crate::simulator::elapsed_s(&h.app).unwrap();
    let total = f64::from(h.app.sliced.as_ref().unwrap().print_time_s);
    assert!(half > 0.0 && half < total, "{half} of {total}");
    let items = h.app.draw_items();
    assert!(items.iter().filter(|i| i.ignore_clip).count() >= 5);
    // The build plate (z = 0) shows above the layer being printed.
    let z = crate::simulator::height_mm(&h.app);
    let plate = h.project(rs_mesh::Vec3::new(0.0, 0.0, 0.0));
    let layer = h.project(rs_mesh::Vec3::new(0.0, 0.0, z));
    assert!(plate.y < layer.y, "plate {plate:?} layer {layer:?}");
    h.picture("export-simulator");
    h.click("Print simulator");
    h.step(Vec::new());
    assert!(!h.app.viewport.as_ref().unwrap().camera.upside_down);
    h.click("Print simulator");
    h.click("1  Prepare");
    h.step(Vec::new());
    assert!(!crate::simulator::active(&h.app));
    assert!(!h.app.viewport.as_ref().unwrap().camera.upside_down);
}

/// The main action comes first: with an Elegoo printer connected, sending
/// to it (the print file below); without one, the print file, and the
/// send button opens the 3D Printer tab to find the printer. Nothing is
/// sent: the address is a documentation one and Send is never clicked.
#[test]
fn the_main_action_comes_first() {
    let mut h = sliced([10.0, 10.0, 3.0]);
    let send = "Send wirelessly to 3D printer";
    let file = "Export slices to file";
    assert!(h.find(file).unwrap().top() < h.find(send).unwrap().top());
    h.click(send);
    assert_eq!(h.app.screen, crate::app::Screen::Printer);
    h.click("2  Preview");
    h.app.printer_ui.selected = Some("192.0.2.1".parse().unwrap());
    h.step(Vec::new());
    h.step(Vec::new());
    assert!(h.find(send).unwrap().top() < h.find(file).unwrap().top());
    h.picture("export-printer-connected");
}
