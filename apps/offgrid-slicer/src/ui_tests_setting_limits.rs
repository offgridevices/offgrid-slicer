//! The limits of every number outside the supports panel: each field
//! keeps to its lowest and highest value when typed, dragged or set by an
//! agent, says so at the limit, follows the values its limit depends on,
//! keeps values that came with a file until they are changed, and lets no
//! value that is not a number reach slicing.

use eframe::egui::{self, Event, Modifiers, PointerButton, Pos2};
use serde_json::{Value, json};

use crate::app::{App, Screen};
use crate::limits::{self, Limit};
use crate::ui_tests::Harness;

const PRINT: Option<&str> = Some("Print settings");

/// One field: its name (and window), its limit, and the value behind it
/// in the field's own unit.
struct Case {
    name: &'static str,
    window: Option<&'static str>,
    lim: Limit,
    whole: bool,
    /// Which of the controls with this name (a tick box may share it).
    nth: u64,
    value: fn(&App) -> f64,
}

fn case(name: &'static str, lim: Limit, value: fn(&App) -> f64) -> Case {
    Case {
        name,
        window: None,
        lim,
        whole: false,
        nth: 0,
        value,
    }
}

impl Case {
    fn print(mut self) -> Self {
        self.window = PRINT;
        self
    }

    fn whole(mut self) -> Self {
        self.whole = true;
        self
    }
}

fn params(c: &Case, extra: Value) -> Value {
    let mut p = json!({"name": c.name, "nth": c.nth});
    if let Some(w) = c.window {
        p["window"] = json!(w);
    }
    for (k, v) in extra.as_object().expect("object") {
        p[k] = v.clone();
    }
    p
}

fn set(h: &mut Harness, c: &Case, value: Value) -> Value {
    let p = params(c, json!({ "value": value }));
    let r = h.agent_ok("set_value", p);
    h.step(Vec::new());
    r
}

/// Type `text` into the field, as a person would, and press Return.
fn typed(h: &mut Harness, c: &Case, text: &str) {
    h.agent_ok(
        "type_text",
        params(c, json!({"text": text, "replace": true})),
    );
    h.agent_ok("press_key", json!({"keys": "return"}));
    h.step(Vec::new());
}

/// Where the field is in the window.
fn rect_of(h: &Harness, c: &Case) -> [f32; 4] {
    let all = h.app.agent.lock().tree.controls();
    crate::agent::tree::find(&all, None, Some(c.name), c.window, c.nth as usize, true)
        .unwrap_or_else(|e| panic!("{}: {e}", c.name))
        .rect
}

/// Scroll the field well into view (away from a window's edges) with the
/// mouse wheel.
fn reveal(h: &mut Harness, c: &Case) {
    let screen = h.ctx.content_rect();
    // The part of the window (or the main window) a field shows in.
    let (top, bottom) = match c.window {
        // The only window open in these tests; one that does not resize
        // shows all it has.
        Some(_) => match (h.find("Close window"), h.find("Resize window bottom edge")) {
            (Some(top), Some(bottom)) => (top.bottom() + 80.0, bottom.top() - 40.0),
            _ => (0.0, screen.bottom()),
        },
        None => (160.0, screen.bottom() - 160.0),
    };
    let mut last = None;
    for _ in 0..80 {
        let r = rect_of(h, c);
        let dy = if r[3] > bottom {
            -60.0
        } else if r[1] < top {
            60.0
        } else {
            0.0
        };
        // In place, or as far as it scrolls.
        if dy == 0.0 || last == Some(r) {
            for _ in 0..40 {
                h.step(Vec::new());
            }
            return;
        }
        last = Some(r);
        let at = Pos2::new((r[0] + r[2]) / 2.0, screen.center().y);
        h.step(vec![
            Event::PointerMoved(at),
            Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(0.0, dy),
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Unknown,
                modifiers: Modifiers::NONE,
            },
        ]);
        for _ in 0..10 {
            h.step(Vec::new());
        }
    }
    panic!("could not scroll {} into view", c.name);
}

/// Drag the field `dx` points sideways with the mouse.
fn dragged(h: &mut Harness, c: &Case, dx: f32) {
    reveal(h, c);
    let rect = rect_of(h, c);
    let at = Pos2::new((rect[0] + rect[2]) / 2.0, (rect[1] + rect[3]) / 2.0);
    h.step(vec![Event::PointerMoved(at)]);
    h.step(vec![Event::PointerButton {
        pos: at,
        button: PointerButton::Primary,
        pressed: true,
        modifiers: Modifiers::NONE,
    }]);
    let end = Pos2::new(at.x + dx, at.y);
    for k in 1..=20 {
        let t = k as f32 / 20.0;
        h.step(vec![Event::PointerMoved(at.lerp(end, t))]);
    }
    h.step(vec![Event::PointerButton {
        pos: end,
        button: PointerButton::Primary,
        pressed: false,
        modifiers: Modifiers::NONE,
    }]);
    h.step(Vec::new());
}

/// The note shown at a limit, if one is up.
fn note(h: &Harness) -> Option<String> {
    h.labels()
        .into_iter()
        .find(|l| l.starts_with("Highest allowed") || l.starts_with("Lowest allowed"))
        .map(str::to_string)
}

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-6 * a.abs().max(b.abs()).max(1.0)
}

fn expect(h: &Harness, c: &Case, want: f64, what: &str) {
    let got = (c.value)(&h.app);
    assert!(
        near(got, want),
        "{}: {what}: got {got}, want {want}",
        c.name
    );
}

/// Every edge of one field: the lowest and highest, under and over them,
/// zero, negative and very large, input that is no number, each set by an
/// agent, typed and dragged.
fn edges(h: &mut Harness, c: &Case) {
    let lim = c.lim;
    let span = (lim.max - lim.min).max(1.0);
    let mid = (lim.min + lim.max) / 2.0;
    let mid = if c.whole { mid.round() } else { mid };
    // An agent's set_value, as typing it would be.
    for (asked, what) in [
        (lim.min, "the lowest"),
        (lim.max, "the highest"),
        (lim.min - span, "under the lowest"),
        (lim.max + span, "over the highest"),
        (0.0, "zero"),
        (-5.0, "negative"),
        (1e12, "very large"),
        (-1e12, "very negative"),
    ] {
        let r = set(h, c, json!(asked));
        let want = lim.clamp(asked);
        expect(h, c, want, what);
        assert_eq!(
            r.get("limited").is_some(),
            !near(asked, want),
            "{}: {what}: {r}",
            c.name
        );
        let ctl = &r["control"];
        assert_eq!(
            (ctl["min"].as_f64(), ctl["max"].as_f64()),
            (Some(lim.min), Some(lim.max)),
            "{}: the agent is told the limits: {r}",
            c.name
        );
    }
    set(h, c, json!(mid));
    expect(h, c, mid, "the middle");
    for bad in ["NaN", "inf", "-inf"] {
        let e = h
            .agent("set_value", params(c, json!({ "value": bad })))
            .expect_err("not a number");
        assert!(e.contains("is not a number"), "{}: {e}", c.name);
        h.step(Vec::new());
        expect(h, c, mid, bad);
    }

    // Typed: over and under are kept to the limit, with a note at the top.
    typed(h, c, &format!("{}", lim.max + span));
    expect(h, c, lim.max, "typed over the highest");
    let n = note(h).unwrap_or_else(|| panic!("{}: no note: {:?}", c.name, h.labels()));
    assert!(n.starts_with("Highest allowed"), "{}: {n}", c.name);
    typed(h, c, &format!("{}", lim.min - span));
    expect(h, c, lim.min, "typed under the lowest");
    if lim.min != 0.0 {
        let n = note(h).unwrap_or_else(|| panic!("{}: no note: {:?}", c.name, h.labels()));
        assert!(n.starts_with("Lowest allowed"), "{}: {n}", c.name);
    }
    typed(h, c, &format!("{mid}"));
    expect(h, c, mid, "typed in range");
    for bad in ["abc", "inf", "NaN", ""] {
        typed(h, c, bad);
        expect(h, c, mid, &format!("typed {bad:?}"));
    }

    // Dragged: a drag past either end stops there.
    set(h, c, json!(lim.max));
    dragged(h, c, 300.0);
    expect(h, c, lim.max, "dragged past the highest");
    assert!(
        note(h).is_some_and(|n| n.starts_with("Highest allowed")),
        "{}: no note after the drag: {:?}",
        c.name,
        h.labels()
    );
    dragged(h, c, -40.0);
    let back = (c.value)(&h.app);
    assert!(back < lim.max, "{}: dragging down moved it: {back}", c.name);
    set(h, c, json!(lim.min));
    dragged(h, c, -300.0);
    expect(h, c, lim.min, "dragged past the lowest");
    set(h, c, json!(mid));
}

fn placement(app: &App) -> crate::app::Placement {
    app.placements[&app.selected.expect("selected")]
}

fn model_size(app: &App, k: usize) -> f64 {
    let s = app
        .scene
        .object(app.selected.expect("selected"))
        .expect("model")
        .world_bounds()
        .size();
    [s.x, s.y, s.z][k]
}

/// Position and size of a model, copies, arranging and the
/// lift for supports, on the Prepare step.
#[test]
fn object_fields_keep_to_their_limits() {
    let mut h = Harness::new();
    h.add_block([10.0, 10.0, 5.0]);
    h.settle();
    h.agent_ok("click", json!({"name": "Orientation"}));
    // Arrange is a fold in Place and orient, shut at first.
    h.agent_ok("click", json!({"name": "Arrange"}));
    h.step(Vec::new());
    let p = h.app.printer.clone();
    let cases = [
        case("Number of copies", limits::COPIES, |a| f64::from(a.copies)).whole(),
        case("Position X", limits::position_mm(p.size_x_mm), |a| {
            placement(a).pos[0]
        }),
        case("Position Y", limits::position_mm(p.size_y_mm), |a| {
            placement(a).pos[1]
        }),
        case("Position Lift", limits::lift_height_mm(p.size_z_mm), |a| {
            placement(a).pos[2]
        }),
        case("Lift", limits::LIFT_MM, |a| a.orient.lift_mm),
        case("Spacing", limits::ARRANGE_SPACING_MM, |a| {
            a.settings.prefs.arrange_spacing_mm
        }),
    ];
    for c in &cases {
        edges(&mut h, c);
    }
    // The size of each side (the block back at its own size between).
    for (k, name) in ["Size X", "Size Y", "Size Z"].into_iter().enumerate() {
        h.click("Reset scale");
        h.click("Reset rotation");
        let c = Case {
            name,
            window: None,
            lim: limits::SIZE_MM,
            whole: false,
            nth: 0,
            value: [
                |a: &App| model_size(a, 0),
                |a: &App| model_size(a, 1),
                |a: &App| model_size(a, 2),
            ][k],
        };
        for (asked, want) in [(0.0, 0.01), (-3.0, 0.01), (1e9, 2000.0), (25.0, 25.0)] {
            set(&mut h, &c, json!(asked));
            expect(&h, &c, want, &format!("size {asked}"));
        }
    }
    let shown: Vec<f64> = (0..3).map(|k| model_size(&h.app, k)).collect();
    assert!(shown.iter().all(|v| v.is_finite()), "{shown:?}");
}

/// The scale in % keeps the model between 0.01 mm and 2000 mm, whatever
/// its size, and the agent's set_model_placement keeps to the same.
#[test]
fn scale_follows_the_size_limits() {
    let mut h = Harness::new();
    let id = h.add_block([10.0, 4.0, 2.0]);
    h.settle();
    // The longest side reaches 2000 mm first, the shortest 0.01 mm.
    let c = case("Scale", limits::scale_pct(10.0, 100.0), |a| {
        placement(a).scale[0] * 100.0
    });
    let lim = Limit::new(0.01 / 2.0 * 100.0, 2000.0 / 10.0 * 100.0);
    for (asked, want) in [
        (lim.max * 3.0, lim.max),
        (0.0, lim.min),
        (-50.0, lim.min),
        (150.0, 150.0),
    ] {
        let r = set(&mut h, &c, json!(asked));
        expect(&h, &c, want, &format!("scale {asked}"));
        if !near(asked, want) {
            assert!(r.get("limited").is_some(), "{r}");
        }
    }
    assert!(near(model_size(&h.app, 0), 15.0));
    // Typed and dragged.
    typed(&mut h, &c, "1e9");
    assert!(
        near(model_size(&h.app, 0), 2000.0),
        "{}",
        model_size(&h.app, 0)
    );
    assert!(note(&h).is_some(), "{:?}", h.labels());
    h.click("Reset scale");

    // As an agent places it.
    let r = h.agent_ok(
        "set_model_placement",
        json!({"id": id, "position": [1e9, -1e9, -4.0], "rotation": [720.0, 0.0, -900.0], "scale": [1e6, 1.0, 1.0]}),
    );
    let limited = r["limited"].as_array().expect("limited");
    // Turns are never cut: 720° and −900° are whole turns off (PLACEMENT-2).
    assert_eq!(limited.len(), 4, "{r}");
    let p = h.app.placements[&id];
    let printer = &h.app.printer;
    assert_eq!(p.pos, [printer.size_x_mm, -printer.size_y_mm, 0.0]);
    assert_eq!(p.rot, [0.0, 0.0, -180.0]);
    assert!(
        near(model_size(&h.app, 0), 2000.0),
        "{}",
        model_size(&h.app, 0)
    );
    for bad in [
        json!({"scale": [0.0, 1.0, 1.0]}),
        json!({"scale": [-1.0, 1.0, 1.0]}),
    ] {
        let mut q = bad;
        q["id"] = json!(id);
        assert!(h.agent("set_model_placement", q).is_err());
    }
}

/// Lengths in inches keep to the same limits, typed in inches.
#[test]
fn inches_keep_to_the_same_limits() {
    let mut h = Harness::new();
    h.add_block([10.0, 10.0, 5.0]);
    h.app.settings.prefs.inches = true;
    h.settle();
    let c = case(
        "Position Lift",
        limits::lift_height_mm(h.app.printer.size_z_mm),
        |a| placement(a).pos[2],
    );
    // 1 inch is 25.4 mm.
    typed(&mut h, &c, "1");
    expect(&h, &c, 25.4, "one inch");
    typed(&mut h, &c, "100");
    expect(&h, &c, c.lim.max, "100 inches");
    h.picture("limit-note");
    let n = note(&h).expect("note");
    assert!(n.contains(" in"), "{n}");
    typed(&mut h, &c, "-1");
    expect(&h, &c, 0.0, "below the plate");
    h.app.settings.prefs.inches = false;
}

/// Hollowing, infill and drain holes.
#[test]
fn hollow_and_drain_hole_fields_keep_to_their_limits() {
    let mut h = Harness::new();
    let id = h.add_block([12.0, 12.0, 8.0]);
    h.settle();
    h.agent_ok("click", json!({"name": "Hollow and drain holes"}));
    h.step(Vec::new());
    h.agent_ok("click", json!({"name": "Hollow"}));
    h.settle();
    h.app.selected = Some(id);
    h.step(Vec::new());
    h.agent_ok("click", json!({"name": "Add drain holes automatically"}));
    h.settle();
    h.app.hollow.infill = true;
    h.app.hollow.precision_mm = Some(0.5);
    h.agent_ok("click", json!({"name": "More hollowing settings"}));
    h.step(Vec::new());
    let cases = [
        case("Wall thickness", limits::HOLLOW_WALL_MM, |a| {
            a.hollow.wall_mm
        }),
        case("Strut spacing", limits::INFILL_SPACING_MM, |a| {
            a.hollow.infill_settings.interval_mm
        }),
        case("Density", limits::INFILL_DENSITY_PCT, |a| {
            a.hollow.infill_settings.density * 100.0
        }),
        case("Precision", limits::HOLLOW_PRECISION_MM, |a| {
            a.hollow.precision_mm.unwrap_or(f64::NAN)
        }),
        case("Smallest pocket", limits::SMALLEST_POCKET_MM3, |a| {
            a.hollow.min_pocket_mm3
        }),
        case("Drain hole diameter", limits::DRAIN_DIAMETER_MM, |a| {
            a.hollow.drain_diameter_mm
        }),
        case("Past the wall", limits::DRAIN_DEPTH_MM, |a| {
            a.hollow.drain_penetration_mm
        }),
        case("Plug gap", limits::PLUG_GAP_MM, |a| {
            a.settings.prefs.plug_gap_mm
        }),
        case("Number of drain holes", limits::AUTO_HOLES, |a| {
            f64::from(a.hollow.auto_holes)
        })
        .whole(),
        case("Solid size", limits::SOLID_SIZE_MM, |a| {
            a.hollow.blocker_diameter_mm
        }),
    ];
    for c in &cases {
        edges(&mut h, c);
    }
}

/// Resin settings: the main ones and every one under Advanced.
#[test]
fn resin_fields_keep_to_their_limits() {
    let mut h = Harness::new();
    h.add_block([10.0, 10.0, 5.0]);
    h.settle();
    // The platform moves too, in two stages, so every move is offered.
    h.app.resin.lift_retract_enabled = true;
    h.app.resin.two_stage_motion = true;
    for s in [&mut h.app.resin.bottom, &mut h.app.resin.normal] {
        s.lift_mm = 50.0;
        s.lift2_mm = 50.0;
        s.balance_retract();
    }
    crate::settings_ui::open_resin_settings(&mut h.app);
    h.step(Vec::new());
    h.step(Vec::new());
    for g in [
        "Advanced",
        "Lift and retract",
        "Waits",
        "Size compensation",
        "Cost",
    ] {
        h.agent_ok("click", json!({"name": g, "window": "Print settings"}));
        h.step(Vec::new());
    }
    h.app.resin.compensation_use_grey = true;
    h.step(Vec::new());
    type V = fn(&App) -> f64;
    let mut cases = vec![
        case("Layer height", limits::LAYER_HEIGHT_UM, |a| {
            a.resin.normal.layer_height_um
        })
        .print(),
        case("Exposure time", limits::EXPOSURE_S, |a| {
            a.resin.normal.exposure_s
        })
        .print(),
        case("Bottom exposure time", limits::EXPOSURE_S, |a| {
            a.resin.bottom.exposure_s
        })
        .print(),
        case("Bottom layers", limits::LAYER_COUNT, |a| {
            f64::from(a.resin.bottom_layer_count)
        })
        .print()
        .whole(),
        case("Transition layers", limits::LAYER_COUNT, |a| {
            f64::from(a.resin.transition_layer_count)
        })
        .print()
        .whole(),
        case("Shrink X", limits::SHRINK_PCT, |a| a.resin.shrink_x_pct).print(),
        case("Shrink Y", limits::SHRINK_PCT, |a| a.resin.shrink_y_pct).print(),
        case("Shrink Z", limits::SHRINK_PCT, |a| a.resin.shrink_z_pct).print(),
        case("Price", limits::PRICE, |a| a.resin.price).print(),
        case("Bottle volume", limits::BOTTLE_ML, |a| {
            a.resin.price_unit_ml
        })
        .print(),
    ];
    // Both stages of every per-stage setting.
    let staged: [(&str, Limit, V, V); 14] = [
        (
            "Layer height",
            limits::LAYER_HEIGHT_UM,
            |a| a.resin.bottom.layer_height_um,
            |a| a.resin.normal.layer_height_um,
        ),
        (
            "Exposure",
            limits::EXPOSURE_S,
            |a| a.resin.bottom.exposure_s,
            |a| a.resin.normal.exposure_s,
        ),
        (
            "Light intensity",
            limits::LIGHT_PCT,
            |a| a.resin.bottom.pwm_percent,
            |a| a.resin.normal.pwm_percent,
        ),
        (
            "Lift distance",
            limits::MOVE_MM,
            |a| a.resin.bottom.lift_mm,
            |a| a.resin.normal.lift_mm,
        ),
        (
            "Lift speed",
            limits::SPEED_MM_MIN,
            |a| a.resin.bottom.lift_speed_mm_min,
            |a| a.resin.normal.lift_speed_mm_min,
        ),
        (
            "Lift 2 distance",
            limits::MOVE_MM,
            |a| a.resin.bottom.lift2_mm,
            |a| a.resin.normal.lift2_mm,
        ),
        (
            "Lift 2 speed",
            limits::SPEED_MM_MIN,
            |a| a.resin.bottom.lift2_speed_mm_min,
            |a| a.resin.normal.lift2_speed_mm_min,
        ),
        (
            "Retract speed",
            limits::SPEED_MM_MIN,
            |a| a.resin.bottom.retract_speed_mm_min,
            |a| a.resin.normal.retract_speed_mm_min,
        ),
        (
            "Retract 2 speed",
            limits::SPEED_MM_MIN,
            |a| a.resin.bottom.retract2_speed_mm_min,
            |a| a.resin.normal.retract2_speed_mm_min,
        ),
        (
            "Light-off delay",
            limits::WAIT_S,
            |a| a.resin.bottom.light_off_delay_s,
            |a| a.resin.normal.light_off_delay_s,
        ),
        (
            "Rest before lift",
            limits::WAIT_S,
            |a| a.resin.bottom.wait_before_lift_s,
            |a| a.resin.normal.wait_before_lift_s,
        ),
        (
            "Rest after lift",
            limits::WAIT_S,
            |a| a.resin.bottom.wait_after_lift_s,
            |a| a.resin.normal.wait_after_lift_s,
        ),
        (
            "Rest after retract",
            limits::WAIT_S,
            |a| a.resin.bottom.wait_after_retract_s,
            |a| a.resin.normal.wait_after_retract_s,
        ),
        (
            "XY compensation",
            limits::XY_COMPENSATION_MM,
            |a| a.resin.bottom.xy_compensation_mm,
            |a| a.resin.normal.xy_compensation_mm,
        ),
    ];
    let names: Vec<(String, String)> = staged
        .iter()
        .map(|(n, ..)| (format!("Bottom layers {n}"), format!("Normal layers {n}")))
        .collect();
    for ((_, lim, bottom, normal), (b, n)) in staged.iter().zip(&names) {
        for (name, value) in [(b, *bottom), (n, *normal)] {
            cases.push(Case {
                name: Box::leak(name.clone().into_boxed_str()),
                window: PRINT,
                lim: *lim,
                whole: false,
                nth: 0,
                value,
            });
        }
    }
    for (name, value) in [
        (
            "Bottom layers Rim grey level",
            (|a: &App| a.resin.bottom.compensation_grey_pct) as V,
        ),
        ("Normal layers Rim grey level", |a: &App| {
            a.resin.normal.compensation_grey_pct
        }),
    ] {
        cases.push(case(name, limits::GREY_PCT, value).print());
    }
    // Whole profiles of moves are needed: keep both lifts long so the
    // retracts stay valid while the speeds are tried. The waits shown
    // follow the wait mode and whether the printer tilts its vat: the
    // rest at the top of the lift (on a printer that lifts), then the
    // light-off delay (in its mode).
    h.app.printer.tilt_release = false;
    h.step(Vec::new());
    for c in &cases {
        if c.name.contains("Lift distance")
            || c.name.contains("Lift 2 distance")
            || c.name.contains("Light-off delay")
        {
            continue;
        }
        edges(&mut h, c);
    }
    h.app.resin.wait_mode_is_light_off_delay = true;
    h.step(Vec::new());
    for c in cases.iter().filter(|c| c.name.contains("Light-off delay")) {
        edges(&mut h, c);
    }
    h.app.resin.wait_mode_is_light_off_delay = false;
    h.step(Vec::new());
    for c in cases
        .iter()
        .filter(|c| c.name.contains("Lift distance") || c.name.contains("Lift 2 distance"))
    {
        edges(&mut h, c);
        set(&mut h, c, json!(50.0));
    }
}

/// The second retract is never more than both lifts (the first
/// retract is lift + lift 2 − retract 2, never below 0): a shorter lift
/// takes it down with it, a longer one leaves it.
#[test]
fn retract_follows_the_lifts() {
    let mut h = Harness::new();
    h.app.resin.lift_retract_enabled = true;
    h.app.resin.two_stage_motion = true;
    let s = &mut h.app.resin.normal;
    for v in [
        &mut s.lift_speed_mm_min,
        &mut s.lift2_speed_mm_min,
        &mut s.retract_speed_mm_min,
        &mut s.retract2_speed_mm_min,
    ] {
        *v = 60.0;
    }
    crate::settings_ui::open_resin_settings(&mut h.app);
    h.step(Vec::new());
    for g in ["Advanced", "Lift and retract"] {
        h.agent_ok("click", json!({"name": g, "window": "Print settings"}));
        h.step(Vec::new());
    }
    let named = |n: &'static str, value: fn(&App) -> f64| case(n, limits::MOVE_MM, value).print();
    let lift = named("Normal layers Lift distance", |a| a.resin.normal.lift_mm);
    let lift2 = named("Normal layers Lift 2 distance", |a| a.resin.normal.lift2_mm);
    let retract2 = named("Normal layers Retract 2 distance", |a| {
        a.resin.normal.retract2_mm
    });
    set(&mut h, &lift, json!(3.0));
    set(&mut h, &lift2, json!(2.0));
    // At most both lifts.
    let r = set(&mut h, &retract2, json!(9.0));
    expect(&h, &retract2, 5.0, "retract 2 over both lifts");
    assert_eq!(r["control"]["max"].as_f64(), Some(5.0), "{r}");
    assert!(r["limited"].is_string(), "{r}");
    typed(&mut h, &retract2, "7");
    expect(&h, &retract2, 5.0, "typed over both lifts");
    let n = note(&h).expect("note");
    assert!(n.contains("5 mm"), "{n}");
    // A shorter lift takes it down; the platform still comes all the way back.
    set(&mut h, &lift, json!(1.0));
    let s = &h.app.resin.normal;
    assert_eq!((s.retract2_mm, s.retract_mm), (3.0, 0.0));
    assert_eq!(s.total_lift_mm(), s.total_retract_mm());
    // A longer lift leaves it, and the first retract makes up the rest.
    set(&mut h, &lift, json!(6.0));
    let s = &h.app.resin.normal;
    assert_eq!((s.retract2_mm, s.retract_mm), (3.0, 5.0));
    assert!(
        h.app.resin.validate().is_ok(),
        "{:?}",
        h.app.resin.validate()
    );
}

/// Heights in the resin settings stop at the printer's build height.
#[test]
fn heights_stop_at_the_build_height() {
    let mut h = Harness::new();
    // One-stage moves, where the slow section is offered.
    h.app.resin.lift_retract_enabled = true;
    h.app.resin.two_stage_motion = false;
    h.app.resin.slow_section = Some(rs_core::SlowSection::default());
    crate::settings_ui::open_resin_settings(&mut h.app);
    h.step(Vec::new());
    for g in ["Advanced", "Lift and retract", "Changes by height"] {
        h.agent_ok("click", json!({"name": g, "window": "Print settings"}));
        h.step(Vec::new());
    }
    h.agent_ok(
        "click",
        json!({"name": "Add a change by height", "window": "Print settings"}),
    );
    h.step(Vec::new());
    let top = h.app.printer.size_z_mm;
    let from = case("From", limits::FROM_HEIGHT_MM.at_most(top), |a| {
        a.resin.height_ranges[0].from_mm
    })
    .print();
    edges(&mut h, &from);
    let exposure = case("Exposure", limits::RANGE_EXPOSURE_S, |a| {
        a.resin.height_ranges[0].exposure_s
    })
    .print();
    edges(&mut h, &exposure);
    let up_to = case("Up to", limits::SLOW_HEIGHT_MM.at_most(top), |a| {
        a.resin
            .slow_section
            .as_ref()
            .map_or(f64::NAN, |s| s.height_mm)
    })
    .print();
    let r = set(&mut h, &up_to, json!(5000.0));
    expect(&h, &up_to, up_to.lim.max, "past the build height");
    assert!(r["limited"].is_string(), "{r}");
    typed(&mut h, &up_to, "5000");
    let n = note(&h).expect("note");
    assert!(n.contains("200 mm"), "{n}");
    for (name, lim, value) in [
        (
            "Lift distance",
            limits::MOVE_MM,
            (|a: &App| {
                a.resin
                    .slow_section
                    .as_ref()
                    .map_or(f64::NAN, |s| s.lift_mm)
            }) as fn(&App) -> f64,
        ),
        ("Lift speed", limits::SPEED_MM_MIN, |a| {
            a.resin
                .slow_section
                .as_ref()
                .map_or(f64::NAN, |s| s.lift_speed_mm_min)
        }),
        ("Retract speed", limits::SPEED_MM_MIN, |a| {
            a.resin
                .slow_section
                .as_ref()
                .map_or(f64::NAN, |s| s.retract_speed_mm_min)
        }),
        ("Light-off delay", limits::WAIT_S, |a| {
            a.resin
                .slow_section
                .as_ref()
                .map_or(f64::NAN, |s| s.light_off_delay_s)
        }),
    ] {
        let c = Case {
            name: Box::leak(format!("Slow section {name}").into_boxed_str()),
            window: PRINT,
            lim,
            whole: false,
            nth: 0,
            value,
        };
        edges(&mut h, &c);
    }
}

/// The printer's screen and build height.
#[test]
fn printer_fields_keep_to_their_limits() {
    let mut h = Harness::new();
    crate::settings_ui::open_resin_settings(&mut h.app);
    h.step(Vec::new());
    h.agent_ok(
        "click",
        json!({"name": "Printer settings", "window": "Print settings"}),
    );
    h.step(Vec::new());
    let cases = [
        case("Resolution X", limits::RESOLUTION_PX, |a| {
            f64::from(a.printer.resolution_x)
        })
        .print()
        .whole(),
        case("Resolution Y", limits::RESOLUTION_PX, |a| {
            f64::from(a.printer.resolution_y)
        })
        .print()
        .whole(),
        case("Pixel size X", limits::PIXEL_UM, |a| {
            a.printer.pixel_size_x_mm() * 1000.0
        })
        .print(),
        case("Pixel size Y", limits::PIXEL_UM, |a| {
            a.printer.pixel_size_y_mm() * 1000.0
        })
        .print(),
        case("Build height", limits::PRINTER_SIZE_MM, |a| {
            a.printer.size_z_mm
        })
        .print(),
    ];
    for c in &cases {
        // The pixel size keeps the resolution: start each from the printer's own.
        h.app.printer = rs_core::PrinterProfile::elegoo_saturn_4_ultra();
        h.step(Vec::new());
        edges(&mut h, c);
    }
}

/// Image settings: blur, grey offset and the inside of models.
#[test]
fn image_fields_keep_to_their_limits() {
    let mut h = Harness::new();
    crate::settings_ui::open_resin_settings(&mut h.app);
    h.step(Vec::new());
    h.agent_ok(
        "click",
        json!({"name": "Image quality settings", "window": "Print settings"}),
    );
    h.step(Vec::new());
    for c in [
        case("Blur", limits::BLUR_PX, |a| {
            f64::from(a.settings.prefs.effects.blur_px)
        })
        .print()
        .whole(),
        case("Grey offset", limits::GREY_OFFSET_PCT, |a| {
            f64::from(a.settings.prefs.effects.grey_offset_pct)
        })
        .print()
        .whole(),
    ] {
        edges(&mut h, &c);
    }
    let mm = |l: Limit| Limit::new(l.min / 1000.0, l.max / 1000.0);
    h.app.settings.prefs.effects.interior = rs_core::InteriorMode::Dim;
    h.step(Vec::new());
    for c in [
        case("Wall", mm(limits::INTERIOR_WALL_UM), |a| {
            f64::from(a.settings.prefs.effects.interior_wall_um) / 1000.0
        })
        .print(),
        case("Top and bottom skin", mm(limits::INTERIOR_SKIN_UM), |a| {
            f64::from(a.settings.prefs.effects.interior_skin_um) / 1000.0
        })
        .print(),
        case("Inside light", limits::INTERIOR_DIM_PCT, |a| {
            f64::from(a.settings.prefs.effects.interior_dim_pct)
        })
        .print()
        .whole(),
    ] {
        edges(&mut h, &c);
    }
    h.app.settings.prefs.effects.interior = rs_core::InteriorMode::Grid;
    h.step(Vec::new());
    let line = case("Inside wall", mm(limits::INFILL_LINE_UM), |a| {
        f64::from(a.settings.prefs.effects.infill_line_um) / 1000.0
    })
    .print();
    edges(&mut h, &line);
    // The spacing leaves room for the walls, and follows a thicker wall.
    set(&mut h, &line, json!(0.8));
    let pitch = case("Inside spacing", mm(limits::infill_pitch_um(800.0)), |a| {
        f64::from(a.settings.prefs.effects.infill_pitch_um) / 1000.0
    })
    .print();
    edges(&mut h, &pitch);
    set(&mut h, &pitch, json!(2.0));
    set(&mut h, &line, json!(5.0));
    expect(&h, &pitch, 5.1, "spacing after a thicker wall");
    set(&mut h, &line, json!(1.0));
    expect(&h, &pitch, 5.1, "spacing kept after a thinner wall");
    assert!(h.app.settings.prefs.effects.validate().is_ok());
}

/// The raft's settings keep to the raft limits.
#[test]
fn raft_fields_keep_to_their_limits() {
    let mut h = Harness::new();
    // The outline with a wall shows every field these cover.
    h.app.supports.raft = rs_supports::RaftShape::Wall.defaults();
    h.add_tee();
    h.click("1  Prepare");
    assert_eq!(h.app.screen, Screen::Prepare);
    h.step(Vec::new());
    for c in [
        case("Thickness", limits::RAFT_THICKNESS_MM, |a| {
            a.supports.raft.size
        }),
        case("Edge flare", limits::RAFT_FLARE_PCT, |a| {
            a.supports.raft.angle
        }),
        case("Grow outline", limits::RAFT_SCALE_PCT, |a| {
            a.supports.raft.scale
        }),
        case("Wall width", limits::RAFT_WALL_MM, |a| a.supports.raft.wall),
        case("Wall height", limits::RAFT_WALL_MM, |a| {
            a.supports.raft.extra_wall
        }),
    ] {
        edges(&mut h, &c);
    }
}

/// Values outside the limits that came with a profile or project stay as
/// they came until they are changed, with the allowed
/// values on hover; a change keeps to the limit.
#[test]
fn values_from_files_are_kept_until_changed() {
    let mut h = Harness::new();
    h.add_block([10.0, 10.0, 5.0]);
    // As an old project or a profile file might have them.
    h.app.settings.prefs.arrange_spacing_mm = 0.1;
    h.app.hollow.wall_mm = 15.0;
    h.app.resin.normal.layer_height_um = 700.0;
    h.settle();
    h.agent_ok("click", json!({"name": "Hollow and drain holes"}));
    crate::settings_ui::open_resin_settings(&mut h.app);
    for _ in 0..5 {
        h.step(Vec::new());
    }
    assert_eq!(h.app.settings.prefs.arrange_spacing_mm, 0.1);
    assert_eq!(h.app.hollow.wall_mm, 15.0);
    assert_eq!(h.app.resin.normal.layer_height_um, 700.0);
    // The resin form marks it, as for any value it cannot print with.
    assert!(h.app.resin.validate().is_err());
    // Hovering tells the allowed values.
    let wall = case("Wall thickness", limits::HOLLOW_WALL_MM, |a| {
        a.hollow.wall_mm
    });
    reveal(&mut h, &wall);
    h.agent_ok("hover", json!({"name": "Wall thickness"}));
    for _ in 0..60 {
        h.step(Vec::new());
    }
    assert!(
        h.labels()
            .iter()
            .any(|l| l.starts_with("Outside the allowed 0.5 mm to 10 mm")),
        "{:?}",
        h.labels()
    );
    // A change keeps to the limit.
    dragged(&mut h, &wall, 20.0);
    expect(&h, &wall, 10.0, "nudged from 15 mm");
    let layer = case("Layer height", limits::LAYER_HEIGHT_UM, |a| {
        a.resin.normal.layer_height_um
    })
    .print();
    set(&mut h, &layer, json!(800.0));
    expect(&h, &layer, 500.0, "set over the highest");
    assert!(h.app.resin.validate().is_ok());
}

/// Extreme values that are allowed still slice and export: no value that
/// is not a number reaches the layers or the file.
#[test]
fn extreme_allowed_values_still_slice() {
    let mut h = Harness::new();
    h.add_block([4.0, 4.0, 1.0]);
    h.settle();
    let typed_settings = [
        ("Layer height", "500"),
        ("Exposure time", "600"),
        ("Bottom exposure time", "0"),
        ("Bottom layers", "1000"),
        ("Bottom layers Light intensity", "1"),
        ("Transition layers", "1000"),
        ("Bottom layers XY compensation", "2"),
        ("Normal layers XY compensation", "-2"),
        ("Shrink X", "150"),
        ("Shrink Y", "50"),
        ("Bottle volume", "0.001"),
    ];
    crate::settings_ui::open_resin_settings(&mut h.app);
    h.step(Vec::new());
    for g in ["Advanced", "Size compensation", "Cost"] {
        h.agent_ok("click", json!({"name": g, "window": "Print settings"}));
        h.step(Vec::new());
    }
    for (name, v) in typed_settings {
        let c = case(name, Limit::new(f64::MIN, f64::MAX), |_| 0.0).print();
        typed(&mut h, &c, v);
    }
    // Every wait and the image effects at their highest too.
    for s in [&mut h.app.resin.bottom, &mut h.app.resin.normal] {
        s.wait_before_lift_s = limits::WAIT_S.max;
        s.wait_after_retract_s = limits::WAIT_S.max;
    }
    let e = &mut h.app.settings.prefs.effects;
    e.blur_px = limits::BLUR_PX.max as u32;
    e.grey_offset_pct = 100;
    h.app.settings.open = false;
    assert!(
        h.app.resin.validate().is_ok(),
        "{:?}",
        h.app.resin.validate()
    );
    assert_eq!(h.app.resin.normal.layer_height_um, 500.0);
    assert_eq!(h.app.resin.bottom.xy_compensation_mm, 2.0);
    h.app.changed();
    let ctx = h.ctx.clone();
    crate::panels::start_slice(&mut h.app, &ctx).expect("slices");
    h.agent_ok("wait_until_idle", json!({}));
    h.settle();
    let s = h
        .app
        .sliced
        .as_ref()
        .unwrap_or_else(|| panic!("{:?}", h.app.message));
    assert!(s.print_time_s > 0, "{}", s.print_time_s);
    assert!(
        s.volume_mm3.is_finite() && s.volume_mm3 > 0.0,
        "{}",
        s.volume_mm3
    );
    assert!(s.resin_cost.is_finite(), "{}", s.resin_cost);
    let dir = std::env::temp_dir().join(format!("rs-limits-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let out = dir.join("extremes.goo");
    let r = h.agent_ok("export_print_file", json!({"path": out.to_string_lossy()}));
    assert!(out.exists(), "{r}");
    let bytes = std::fs::read(&out).unwrap();
    assert!(bytes.len() > 100);
    remove(&out);
}

fn remove(p: &std::path::Path) {
    let _ = std::fs::remove_file(p);
    if let Some(d) = p.parent() {
        let _ = std::fs::remove_dir(d);
    }
}

/// Other tools' numbers: Batch placing, the cut, repairs and the ruler.
#[test]
fn other_tool_fields_keep_to_their_limits() {
    let mut h = Harness::new();
    h.add_block([10.0, 10.0, 5.0]);
    h.settle();
    h.agent_ok("click", json!({"name": "Repair"}));
    h.step(Vec::new());
    h.agent_ok("click", json!({"name": "Repair settings"}));
    h.step(Vec::new());
    h.app.settings.prefs.repair.join_points = true;
    h.app.settings.prefs.repair.remove_small = true;
    h.step(Vec::new());
    for c in [
        case("Join points closer than", limits::REPAIR_JOIN_MM, |a| {
            a.settings.prefs.repair.join_mm
        }),
        case("Remove loose pieces under", limits::LOOSE_PIECE_MM3, |a| {
            a.settings.prefs.repair.small_mm3
        }),
    ] {
        edges(&mut h, &c);
    }
}

/// Shapes to add: each size keeps to its limits, and a ring's thickness
/// stays at most its radius, following a smaller ring down.
#[test]
fn shape_fields_keep_to_their_limits() {
    let mut h = Harness::new();
    crate::add_shape::start_add(&mut h.app);
    h.step(Vec::new());
    let w = Some("Add shape or text");
    let shape = |name, lim, value| Case {
        window: w,
        ..case(name, lim, value)
    };
    for c in [
        shape("Width", limits::SHAPE_MM, |a| a.add_shape.recipe.size_mm[0]),
        shape("Depth", limits::SHAPE_MM, |a| a.add_shape.recipe.size_mm[1]),
        shape("Height", limits::SHAPE_MM, |a| {
            a.add_shape.recipe.size_mm[2]
        }),
    ] {
        edges(&mut h, &c);
    }
    h.agent_ok("click", json!({"name": "Ring", "window": w}));
    h.step(Vec::new());
    let outer = shape("Outer diameter", limits::RING_MM, |a| {
        a.add_shape.recipe.size_mm[0]
    });
    edges(&mut h, &outer);
    set(&mut h, &outer, json!(40.0));
    let thickness = shape("Thickness", limits::ring_thickness_mm(40.0), |a| {
        a.add_shape.recipe.tube_mm
    });
    edges(&mut h, &thickness);
    set(&mut h, &thickness, json!(15.0));
    // A smaller ring takes the thickness down with it; a larger one keeps it.
    set(&mut h, &outer, json!(10.0));
    expect(&h, &thickness, 5.0, "after a smaller ring");
    set(&mut h, &outer, json!(30.0));
    expect(&h, &thickness, 5.0, "after a larger ring");
    let r = set(&mut h, &thickness, json!(20.0));
    expect(&h, &thickness, 15.0, "at most the radius");
    assert_eq!(r["control"]["max"].as_f64(), Some(15.0), "{r}");
    h.agent_ok("click", json!({"name": "Text", "window": w}));
    h.step(Vec::new());
    for c in [
        shape("Letter height", limits::LETTER_MM, |a| {
            a.add_shape.recipe.letter_mm
        }),
        shape("Raised by", limits::RAISED_MM, |a| {
            a.add_shape.recipe.depth_mm
        }),
        shape("Base plate", limits::BASE_PLATE_MM, |a| {
            a.add_shape.recipe.base_mm
        }),
    ] {
        edges(&mut h, &c);
    }
}

/// The cut's tilt and its alignment pegs.
#[test]
fn cut_fields_keep_to_their_limits() {
    let mut h = Harness::new();
    h.add_block([20.0, 20.0, 20.0]);
    h.settle();
    h.agent_ok("click", json!({"name": "Cut and split"}));
    h.agent_ok("click", json!({"name": "Add alignment pegs"}));
    h.step(Vec::new());
    for c in [
        case("Tilt X", limits::CUT_TILT_DEG, |a| {
            a.model_ops.cut.tilt_deg[0]
        }),
        case("Tilt Y", limits::CUT_TILT_DEG, |a| {
            a.model_ops.cut.tilt_deg[1]
        }),
        case("Peg length", limits::PEG_LENGTH_MM, |a| {
            a.model_ops.cut.peg_len_mm
        }),
        case("Tip chamfer", limits::PEG_CHAMFER_MM, |a| {
            a.model_ops.cut.peg_chamfer_mm
        }),
        case("Peg size", limits::PEG_SIZE_MM, |a| a.model_ops.cut.peg_mm),
        case("Fit gap", limits::PEG_GAP_MM, |a| {
            a.model_ops.cut.peg_gap_mm
        }),
    ] {
        edges(&mut h, &c);
    }
}

/// Placing in a batch: scale and lift (turns are never cut).
#[test]
fn batch_fields_keep_to_their_limits() {
    let mut h = Harness::new();
    h.app.batch.open = true;
    h.step(Vec::new());
    h.step(Vec::new());
    let w = Some("Batch");
    let batch = |name, lim, value| Case {
        window: w,
        ..case(name, lim, value)
    };
    for c in [
        batch("Scale", limits::BATCH_SCALE_PCT, |a| a.batch.scale_pct),
        batch("Lift", limits::LIFT_MM, |a| a.batch.lift_mm),
    ] {
        edges(&mut h, &c);
    }
}

/// Where a model can go follows the printer: within a plate's size of the
/// middle and up to the build height, for a person and an agent alike. A
/// model placed before the printer changed stays where it was.
#[test]
fn placement_limits_follow_the_printer() {
    let mut h = Harness::new();
    let id = h.add_block([10.0, 10.0, 5.0]);
    h.settle();
    let top = h.app.printer.size_z_mm;
    let c = case("Position Lift", limits::lift_height_mm(top), |a| {
        placement(a).pos[2]
    });
    set(&mut h, &c, json!(top - 10.0));
    // A shorter printer: the limit drops, the model stays where it was.
    h.app.printer.size_z_mm = 100.0;
    h.app.printer.size_x_mm = 50.0;
    h.step(Vec::new());
    h.step(Vec::new());
    expect(&h, &c, top - 10.0, "kept after the printer changed");
    let r = set(&mut h, &c, json!(150.0));
    expect(&h, &c, 100.0, "the new build height");
    assert_eq!(r["control"]["max"].as_f64(), Some(100.0), "{r}");
    let x = case("Position X", limits::position_mm(50.0), |a| {
        placement(a).pos[0]
    });
    let r = set(&mut h, &x, json!(-80.0));
    expect(&h, &x, -50.0, "within a plate's size of the middle");
    assert!(r["limited"].is_string(), "{r}");
    let r = h.agent_ok(
        "set_model_placement",
        json!({"id": id, "position": [70.0, 0.0, 500.0]}),
    );
    assert_eq!(h.app.placements[&id].pos, [50.0, 0.0, 100.0], "{r}");
}
