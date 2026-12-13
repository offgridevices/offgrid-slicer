//! The window at any size, from the smallest it opens at to a large
//! monitor: the left sidebar, the 3-D view and the right panel never
//! overlap (in a narrow window the sidebar shows as a card over the view,
//! never over the panel), the view pad and its chips sit inside the view
//! (clear of the panel and of the sidebar), and nothing in the panel runs
//! past its edge (names wrap, and choices and values go under their names,
//! rather than widen it).

use eframe::egui::{self, Rect, pos2, vec2};

use crate::app::Screen;
use crate::layout::MIN_WINDOW;
use crate::ui_kit::tokens::space;
use crate::ui_tests::{Harness, SCREEN};
use crate::ui_tests_icons::save_crop;
use space::PANEL_MARGIN;

/// The window sizes checked: the smallest, a small laptop's, a monitor's.
const SIZES: [[f32; 2]; 3] = [MIN_WINDOW, [900.0, 600.0], [1440.0, 900.0]];

/// A window of `size` on `step`, with a model on the plate, settled: its
/// rows have found their places (none still moving between beside its
/// name and under it, frame after frame).
fn window(size: [f32; 2], step: Screen, dark: bool) -> Harness {
    let mut h = Harness::new();
    h.mac_dark(dark);
    h.add_block([10.0, 10.0, 10.0]);
    h.app.screen = step;
    h.screen = vec2(size[0], size[1]);
    settle(&mut h, &format!("{step:?} at {}×{}", size[0], size[1]));
    h
}

/// Let the window settle, and check it has: a frame that lays itself out
/// again takes more than one pass.
fn settle(h: &mut Harness, what: &str) {
    h.settle();
    let before = h.ctx.cumulative_pass_nr();
    h.step(Vec::new());
    assert_eq!(
        h.ctx.cumulative_pass_nr() - before,
        1,
        "{what}: still laying itself out"
    );
}

/// The left sidebar as it can be in a window: docked open beside the
/// view, closed, or (in a window too narrow for it to dock) shown as a
/// card over the view by its key.
#[derive(Clone, Copy, Debug)]
enum Side {
    Open,
    Closed,
    Card,
}

/// Put the sidebar of `h` as `side` (left as it is where the window does
/// not have that state: a card needs a narrow window).
fn set_side(h: &mut Harness, side: Side) {
    let docks = crate::sidebar::docks(&h.ctx);
    match side {
        Side::Open => crate::sidebar::set_open(&mut h.app, true),
        Side::Closed => crate::sidebar::set_open(&mut h.app, false),
        Side::Card if !docks => {
            if !crate::sidebar::peeking(&h.ctx) {
                crate::sidebar::toggle(&mut h.app, &h.ctx);
            }
        }
        Side::Card => {}
    }
}

/// The left sidebar's right side where it shows (docked or as a card):
/// its Move tool's row spans it but for equal margins.
fn sidebar_right(h: &Harness) -> Option<f32> {
    let row = h.find("Move tool")?;
    Some(row.right() + row.left())
}

/// Where the right panel starts: the window's width less the panel's, as
/// the panel last laid itself out.
fn panel_left(h: &Harness) -> f32 {
    let key = egui::Id::unique("panel").with("share");
    let (_, _, width) = h
        .ctx
        .data(|d| d.get_temp::<(f32, f32, f32)>(key))
        .expect("the right panel was shown");
    h.screen.x - width
}

/// The sidebar, the view and the panel side by side, none over another
/// (a sidebar shown as a card is over the view, as it should be, but
/// never over the panel), and every control of the panel inside it.
fn check(h: &Harness, what: &str) {
    let view = h.app.view_rect.expect("3-D view drawn");
    let panel = panel_left(h);
    assert!(view.left() >= -0.5, "{what}: the view {view:?}");
    match sidebar_right(h) {
        Some(side) if crate::sidebar::peeking(&h.ctx) => assert!(
            side <= panel + 0.5,
            "{what}: the sidebar's card (to {side}) is over the panel, which starts at {panel}"
        ),
        Some(side) => assert!(
            view.left() >= side - 0.5,
            "{what}: the view {view:?} is under the sidebar (to {side})"
        ),
        None => {}
    }
    assert!(
        view.right() <= panel + 0.5,
        "{what}: the view {view:?} runs under the panel, which starts at {panel}"
    );
    let controls = h.app.agent.lock().tree.controls();
    // The view pad and its chips: in the view's upper right, inside it,
    // clear of the panel and of the sidebar (docked or a card).
    let pad = crate::view_tools::cube_area(view);
    assert!(
        view.contains_rect(pad),
        "{what}: the view pad's corner {pad:?} is not inside the view {view:?}"
    );
    let side = sidebar_right(h);
    for chip in ["Home view", "Turn around", "Perspective or flat"] {
        let name = crate::i18n::tr(chip);
        let c = controls
            .iter()
            .find(|c| c.name == name)
            .unwrap_or_else(|| panic!("{what}: no {chip} chip"));
        let r = Rect::from_min_max(pos2(c.rect[0], c.rect[1]), pos2(c.rect[2], c.rect[3]));
        assert!(
            pad.contains_rect(r) && view.contains_rect(r),
            "{what}: the {chip} chip {r:?} is out of the pad's corner {pad:?}"
        );
        assert!(
            r.right() <= panel + 0.5,
            "{what}: the {chip} chip is over the panel"
        );
        if let Some(side) = side {
            assert!(
                r.left() >= side - 0.5,
                "{what}: the {chip} chip is under the sidebar (to {side})"
            );
        }
    }
    let edge = h.screen.x - f32::from(PANEL_MARGIN);
    let past: Vec<_> = controls
        .iter()
        .filter(|c| c.rect[0] >= panel && c.rect[2] > edge + 0.5)
        .map(|c| (&c.name, c.rect[2]))
        .collect();
    assert!(
        past.is_empty(),
        "{what}: past the panel's edge ({edge}): {past:?}"
    );
}

#[test]
fn sidebar_view_and_panel_never_overlap() {
    for size in SIZES {
        for step in [Screen::Prepare, Screen::Preview, Screen::Printer] {
            for side in [Side::Open, Side::Closed, Side::Card] {
                let mut h = window(size, step, false);
                let what = format!("{step:?} at {}×{}, sidebar {side:?}", size[0], size[1]);
                set_side(&mut h, side);
                settle(&mut h, &what);
                // The state asked for is the one checked.
                let docks = crate::sidebar::docks(&h.ctx);
                let shows = sidebar_right(&h).is_some();
                let peeking = crate::sidebar::peeking(&h.ctx);
                match side {
                    Side::Open => assert!(!docks || (shows && !peeking), "{what}"),
                    Side::Closed => assert!(!shows, "{what}"),
                    Side::Card => assert!(docks || (shows && peeking), "{what}"),
                }
                check(&h, &what);
            }
        }
    }
}

/// The smallest window and a small laptop's, by day and at night, as
/// pictures in the `RS_UI_PICTURES` folder (`narrow_<width>_<step>…`),
/// drawn before they are checked, so a failure is pictured too.
#[test]
fn narrow_windows_pictured() {
    if std::env::var("RS_UI_PICTURES").is_err() {
        return;
    }
    for size in [MIN_WINDOW, [900.0, 600.0]] {
        for step in [Screen::Prepare, Screen::Printer] {
            for dark in [false, true] {
                let h = window(size, step, dark);
                let name = format!(
                    "narrow_{}_{step:?}{}",
                    size[0],
                    if dark { "_dark" } else { "" }
                );
                if let Some(px) = h.picture(&format!("{name}_full")) {
                    let r = Rect::from_min_size(pos2(0.0, 0.0), vec2(size[0], size[1]));
                    save_crop(&px, SCREEN.x as usize, r, 1, &name);
                }
            }
        }
    }
    for size in [MIN_WINDOW, [900.0, 600.0]] {
        for step in [Screen::Prepare, Screen::Printer] {
            let h = window(size, step, false);
            check(&h, &format!("{step:?} at {}×{}", size[0], size[1]));
        }
    }
}

/// The right panel's width, as the panel last laid itself out.
fn panel_width(h: &Harness) -> f32 {
    h.screen.x - panel_left(h)
}

/// Going to a step keeps the panel as wide as the user left it: no step's
/// rows widen it, for now or for after. Only a button's words may, once:
/// the first time a step shows a button wider than the panel's rows (at
/// the smallest windows), the panel widens to keep its words on one line
/// (`layout::keep_one_line`), and stays that wide on every step after.
#[test]
fn every_step_keeps_the_panels_width() {
    for size in SIZES {
        let mut h = window(size, Screen::Prepare, false);
        for step in [Screen::Printer, Screen::Preview, Screen::Prepare] {
            h.app.screen = step;
            h.settle();
        }
        let width = panel_width(&h);
        for step in [Screen::Printer, Screen::Preview, Screen::Prepare] {
            h.app.screen = step;
            h.settle();
            let now = panel_width(&h);
            assert!(
                (now - width).abs() < 0.5,
                "{step:?} at {}×{}: the panel went from {width} to {now} wide",
                size[0],
                size[1]
            );
        }
    }
}

/// How far the values of the step shown (fields, lists, buttons) end from
/// the window's right edge: the rightmost one's distance. Below the
/// panel's head (the printer chip, the steps and the search box), which
/// is the same on every step.
fn values_inset(h: &Harness) -> f32 {
    use eframe::egui::accesskit::Role;
    let panel = panel_left(h);
    let controls = h.app.agent.lock().tree.controls();
    let head = controls
        .iter()
        .filter(|c| c.rect[0] >= panel && c.rect[1] < 300.0)
        .filter(|c| c.name.ends_with("Preview") || c.name == "Search settings")
        .map(|c| c.rect[3])
        .fold(0.0, f32::max);
    let right = controls
        .iter()
        .filter(|c| c.rect[0] >= panel && c.rect[1] > head)
        .filter(|c| {
            matches!(
                c.role,
                Role::SpinButton | Role::TextInput | Role::ComboBox | Role::Button
            )
        })
        .map(|c| c.rect[2])
        .fold(f32::MIN, f32::max);
    h.screen.x - right
}

/// The values end as far in from the window's edge on every step: the
/// printer step's as the prepare step's (each inside its boxes' margin).
#[test]
fn values_end_at_one_edge_on_every_step() {
    for size in SIZES {
        let prepare = values_inset(&window(size, Screen::Prepare, false));
        for step in [Screen::Printer, Screen::Preview] {
            let inset = values_inset(&window(size, step, false));
            assert!(
                (inset - prepare).abs() < 0.5,
                "{step:?} at {}×{}: values {inset} from the edge, on Prepare {prepare}",
                size[0],
                size[1]
            );
        }
    }
}
