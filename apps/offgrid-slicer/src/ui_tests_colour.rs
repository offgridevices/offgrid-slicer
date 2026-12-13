//! Colour and motion (`docs/colour.md`): the status and icon colours read
//! on every ground in both looks, icons are one colour,
//! Reduce motion stops every fade, and pictures of the main screens for a
//! person to check (`RS_UI_PICTURES`).

use eframe::egui::{self, Color32};

use crate::app::Screen;
use crate::icons::Icon;
use crate::theme;
use crate::ui_kit::tokens::color;
use crate::ui_kit::tokens::color::Status;
use crate::ui_kit::tokens::motion;
use crate::ui_tests::Harness;

/// WCAG 2 relative luminance of an opaque colour.
fn luminance(c: Color32) -> f64 {
    let lin = |v: u8| {
        let v = f64::from(v) / 255.0;
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * lin(c.r()) + 0.7152 * lin(c.g()) + 0.0722 * lin(c.b())
}

/// WCAG 2 contrast ratio of two opaque colours.
fn contrast(a: Color32, b: Color32) -> f64 {
    let (la, lb) = (luminance(a), luminance(b));
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

/// `top` (maybe see-through) laid over the opaque `ground`.
fn over(top: Color32, ground: Color32) -> Color32 {
    let a = f32::from(top.a()) / 255.0;
    // Colours are kept premultiplied.
    let mix = |t: u8, g: u8| (f32::from(t) + f32::from(g) * (1.0 - a)).round() as u8;
    Color32::from_rgb(
        mix(top.r(), ground.r()),
        mix(top.g(), ground.g()),
        mix(top.b(), ground.b()),
    )
}

/// Run `check` in the bright look and then the dark one.
fn in_both_looks(mut check: impl FnMut(&str)) {
    let ctx = egui::Context::default();
    for (look, name) in [(true, "bright"), (false, "dark")] {
        theme::show_look(&ctx, look);
        check(name);
    }
}

/// Words in a status colour pass 4.5:1 on panels, bars and cards, and on
/// their own status card's wash; icons, at rest and under the pointer,
/// pass 4.5:1 on panels, bars, cards and pop-outs and under the hover
/// fills, and a title's icon on its card or window. The four statuses are told apart
/// from each other and from Recorder Orange.
#[test]
fn colour_roles_read_on_every_ground() {
    in_both_looks(|look| {
        let grounds = [
            ("panel", color::panel()),
            ("bar", color::bar()),
            ("card", color::faint()),
        ];
        for s in Status::ALL {
            for (g, ground) in grounds {
                let r = contrast(s.color(), ground);
                assert!(r >= 4.5, "{look}: {s:?} on {g} is {r:.2}:1");
            }
            let wash = over(s.wash(), color::panel());
            for (what, ink) in [("its colour", s.color()), ("ink", color::text())] {
                let r = contrast(ink, wash);
                assert!(r >= 4.5, "{look}: {what} on the {s:?} card is {r:.2}:1");
            }
            assert_ne!(s.color(), color::ACCENT);
        }
        for (i, a) in Status::ALL.iter().enumerate() {
            for b in &Status::ALL[i + 1..] {
                assert_ne!(a.color(), b.color(), "{look}: {a:?} and {b:?}");
            }
        }
        let icon_grounds = [
            ("panel", color::panel()),
            ("bar", color::bar()),
            ("card", color::faint()),
            ("pop-out", color::popout()),
            ("hover", over(color::button_hover(), color::bar())),
            ("row hover", over(color::row_hover(), color::popout())),
        ];
        for (what, c) in [
            ("icons", color::icon()),
            ("icons under the pointer", color::icon_hover()),
        ] {
            for (g, ground) in icon_grounds {
                let r = contrast(c, ground);
                assert!(r >= 4.5, "{look}: {what} on {g} are {r:.2}:1");
            }
        }
        // A title's icon sits on its card or window, never on a hover.
        for (g, ground) in &icon_grounds[..4] {
            let r = contrast(color::title_icon(), *ground);
            assert!(r >= 4.5, "{look}: title icons on {g} are {r:.2}:1");
        }
        let r = contrast(color::text(), over(color::progress_fill(), color::bar()));
        assert!(r >= 4.5, "{look}: progress words are {r:.2}:1");
    });
}

/// Icons are one colour, status icons their status's, and under the
/// pointer an icon brightens to the words' ink.
#[test]
fn icons_are_one_colour() {
    in_both_looks(|look| {
        for icon in [
            Icon::Move,
            Icon::Repair,
            Icon::Plate,
            Icon::SupportAdd,
            Icon::Slice,
            Icon::Printer,
            Icon::Fit,
            Icon::Settings,
            Icon::Undo,
            Icon::Close,
        ] {
            assert_eq!(icon.ink(), color::icon(), "{look}: {icon:?}");
            assert_eq!(icon.ink_hovered(1.0), color::icon_hover(), "{look}");
        }
        for (icon, s) in [
            (Icon::Check, Status::Ok),
            (Icon::Info, Status::Working),
            (Icon::Warning, Status::Attention),
            (Icon::Error, Status::Problem),
        ] {
            assert_eq!(icon.ink(), s.color(), "{look}: {icon:?}");
            assert_eq!(icon.ink_hovered(1.0), s.color(), "{look}: {icon:?}");
            assert_eq!(crate::icons::for_status(s), icon);
        }
    });
}

/// The left strip draws an unchosen tool in the icon colour and the
/// chosen one in the selection ink.
#[test]
fn strip_icons_show_the_icon_colour() {
    let mut h = Harness::new();
    h.settle();
    let strip = egui::Rect::from_min_max(egui::pos2(0.0, 70.0), egui::pos2(56.0, 700.0));
    let Some(px) = h.picture("colour-strip") else {
        return; // no GPU
    };
    let w = h.screen.x as usize;
    let count = |c: Color32| {
        px.iter()
            .enumerate()
            .filter(|(i, _)| strip.contains(egui::pos2((i % w) as f32, (i / w) as f32)))
            .filter(|(_, p)| (0..3).all(|k| p[k].abs_diff([c.r(), c.g(), c.b()][k]) <= 6))
            .count()
    };
    assert!(count(color::icon()) > 100, "the tools");
    assert!(count(color::on_selected()) > 20, "the chosen tool");
}

/// Settings › Reduce motion stops every fade: the window's animation time
/// is zero and hover fills change at once; turned off, things fade again.
#[test]
fn reduce_motion_turns_motion_off() {
    let mut h = with_motion();
    assert_eq!(h.ctx.global_style().animation_time, motion::SWAP);
    h.click("Settings");
    h.click("Reduce motion");
    h.settle();
    assert!(h.app.settings.prefs.reduce_motion);
    assert_eq!(h.ctx.global_style().animation_time, 0.0);
    // A hover fill is at its end the moment the pointer arrives.
    let id = egui::Id::unique("colour test hover");
    assert_eq!(motion::fade(&h.ctx, id, false), 0.0);
    assert_eq!(motion::fade(&h.ctx, id, true), 1.0);
    h.click("Settings");
    h.click("Reduce motion");
    h.settle();
    assert!(!h.app.settings.prefs.reduce_motion);
    assert_eq!(h.ctx.global_style().animation_time, motion::SWAP);
}

/// A hover fill fades in over the state time, steadily and without
/// overshoot; with motion off it is there at once.
#[test]
fn hover_fills_fade_unless_motion_is_off() {
    for motion in [true, false] {
        let ctx = egui::Context::default();
        theme::install(&ctx);
        let id = egui::Id::unique("hover fade");
        let mut seen = Vec::new();
        for frame in 0..16 {
            let raw = egui::RawInput {
                time: Some(f64::from(frame) / 60.0),
                predicted_dt: 1.0 / 60.0,
                ..Default::default()
            };
            let mut out = ctx.run_ui(raw, |ui| {
                motion::set_motion(ui.ctx(), motion);
                seen.push(motion::fade(ui.ctx(), id, frame > 0));
            });
            // Nothing uploads the font atlas here; dropping it unread trips
            // egui's debug check.
            out.textures_delta.clear();
        }
        assert_eq!(seen[0], 0.0);
        assert!(seen.windows(2).all(|w| w[0] <= w[1]), "{seen:?}");
        assert!(seen.iter().all(|t| (0.0..=1.0).contains(t)), "{seen:?}");
        assert_eq!(*seen.last().unwrap(), 1.0);
        if motion {
            assert!(seen[1] > 0.0 && seen[1] < 1.0, "{seen:?}");
            // Done within the state time (and a frame).
            let frames = (motion::STATE * 60.0).ceil() as usize + 1;
            assert_eq!(seen[frames + 1], 1.0, "{seen:?}");
        } else {
            assert_eq!(seen[1], 1.0, "{seen:?}");
        }
    }
}

/// A harness with motion on, as the app starts (tests run without it).
fn with_motion() -> Harness {
    let mut h = Harness::new();
    h.app.settings.prefs.reduce_motion = false;
    h.settle();
    h
}

/// A fold's content takes its place at once (nothing below it moves while
/// it fades in), and the next step's panel replaces the last one in place.
#[test]
fn folds_open_without_moving_the_layout() {
    let mut h = with_motion();
    h.add_tee();
    h.click("2  Preview");
    h.settle();
    h.reveal("Export folder");
    h.click("Export folder");
    h.step(Vec::new());
    let first = h.find("Layer").expect("the layer field");
    for _ in 0..12 {
        h.step(Vec::new());
    }
    assert_eq!(h.find("Layer"), Some(first), "the layer row stayed put");
}

/// Let fades finish.
fn rest(h: &mut Harness) {
    h.settle();
    for _ in 0..14 {
        h.step(Vec::new());
    }
}

/// The main screens by day and by night, with the colours in use: the
/// three steps (a mid-air block for the export check), the printer screen
/// printing and its chip's menu, the Settings menu, the printer settings
/// window and the save reminder.
#[test]
fn colour_screens_pictures() {
    for (look, name) in [(true, "bright"), (false, "dark")] {
        let mut h = Harness::new();
        h.mac_dark(!look);
        rest(&mut h);
        h.add_tee();
        h.app.selected = None;
        rest(&mut h);
        h.picture(&format!("colour-{name}-1-prepare"));
        h.click("1  Prepare");
        rest(&mut h);
        h.picture(&format!("colour-{name}-2-supports"));
        // A block lifted off the plate: the export step's check card.
        let id = h.add_block([10.0, 10.0, 4.0]);
        let mut p = h.app.placements[&id];
        p.pos = [25.0, 0.0, 5.0];
        h.app.placements.insert(id, p);
        h.app.apply_placement(id);
        h.app.changed();
        h.click("2  Preview");
        rest(&mut h);
        h.picture(&format!("colour-{name}-3-export"));
        h.app.message = Some(("Could not save: the disk is full".into(), true));
        rest(&mut h);
        h.picture(&format!("colour-{name}-3b-export-error"));
        h.app.message = None;
        crate::ui_tests_printer::stand_in(
            &mut h,
            serde_json::json!({
                "CurrentStatus": [1], "TempOfUVLED": 31.4,
                "PrintInfo": { "Status": 3, "CurrentLayer": 120, "TotalLayer": 420,
                               "CurrentTicks": 1_000_000, "TotalTicks": 4_000_000,
                               "Filename": "cube.goo", "ErrorNumber": 0 }
            }),
        );
        h.app.screen = Screen::Printer;
        rest(&mut h);
        h.picture(&format!("colour-{name}-4-printer"));
        h.click("Printer and resin details");
        rest(&mut h);
        h.picture(&format!("colour-{name}-4b-printer-chip"));
        h.key(egui::Modifiers::NONE, egui::Key::Escape);
        h.app.printer_ui.chip_open = false;
        h.app.screen = Screen::Prepare;
        rest(&mut h);
        h.click("Settings");
        rest(&mut h);
        h.picture(&format!("colour-{name}-5-settings-menu"));
        h.key(egui::Modifiers::NONE, egui::Key::Escape);
        h.app.settings.open = true;
        rest(&mut h);
        h.click("Printer settings");
        rest(&mut h);
        h.picture(&format!("colour-{name}-6-printer-settings"));
        h.app.settings.open = false;
        h.app.settings.unsaved_since =
            std::time::Instant::now().checked_sub(std::time::Duration::from_secs(3600));
        rest(&mut h);
        h.picture(&format!("colour-{name}-7-save-reminder"));
    }
}
