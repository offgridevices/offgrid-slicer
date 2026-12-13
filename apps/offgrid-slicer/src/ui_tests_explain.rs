//! Hover cards that explain settings (`explain.rs`): hovering a field opens
//! its card, the card's animation moves and shows the setting it sweeps,
//! nothing is drawn while no card is open, and every card's words are
//! translated.

use eframe::egui::{self, Event, Pos2};
use serde_json::json;

use crate::explain::{self, Topic};
use crate::ui_kit::tokens::space;
use crate::ui_tests::Harness;

/// Save `px` (the card picture's size) as `<name>.png` in `RS_UI_PICTURES`.
fn save(name: &str, px: &[[u8; 4]]) {
    let Ok(dir) = std::env::var("RS_UI_PICTURES") else {
        return;
    };
    let [w, h] = explain::PICTURE_SIZE;
    let rgba: Vec<u8> = px.iter().flatten().copied().collect();
    let png = rs_camera::png::encode_rgba(w, h, &rgba);
    std::fs::write(std::path::Path::new(&dir).join(format!("{name}.png")), png).unwrap();
}

/// How many pixels differ clearly between two pictures.
fn differing(a: &[[u8; 4]], b: &[[u8; 4]]) -> usize {
    a.iter()
        .zip(b)
        .filter(|(p, q)| (0..3).any(|i| p[i].abs_diff(q[i]) > 24))
        .count()
}

/// Every animation's two ends differ plainly: the swept setting shows.
#[test]
fn explain_animations_show_their_setting() {
    for topic in Topic::ALL {
        let n = explain::frames(topic);
        if n == 0 {
            continue;
        }
        let Some((first, a)) = explain::still(topic, 0) else {
            eprintln!("no GPU: animations not checked");
            return;
        };
        let (last, b) = explain::still(topic, n - 1).expect("drawn");
        save(&format!("explain-{topic:?}-0"), &first);
        save(&format!("explain-{topic:?}-1"), &last);
        // A turning scene shows one thing throughout; any other sweep's
        // value changes.
        if !explain::turns(topic) {
            assert_ne!(a, b, "{topic:?}: the value shown changes");
        }
        let d = differing(&first, &last);
        assert!(
            d > 400,
            "{topic:?}: only {d} pixels change between the ends"
        );
    }
}

/// Rest the pointer at `pos` for `frames` frames (a 60th of a second each).
fn rest(h: &mut Harness, pos: Pos2, frames: usize) {
    h.step(vec![Event::PointerMoved(pos)]);
    for _ in 0..frames {
        h.step(Vec::new());
    }
}

/// Hovering a resin setting opens its card after the usual delay; its
/// animation draws the swept setting, low end first and then the high
/// end; nothing is drawn while no card is open.
#[test]
fn hovering_a_setting_opens_its_moving_card() {
    let mut h = Harness::new();
    crate::settings_ui::open_resin_settings(&mut h.app);
    for _ in 0..30 {
        h.step(Vec::new());
    }
    assert_eq!(
        explain::pictures_drawn(&h.ctx),
        0,
        "drawn with no card open"
    );
    let field = h
        .find_near("Layer height", "Bottom layers")
        .expect("layer height in the resin settings");
    // The card's words, which wrap over lines of their own.
    let words = "How thick each layer is.";
    let card = |h: &Harness| h.labels().iter().any(|l| l.starts_with(words));
    rest(&mut h, field.center(), 10);
    assert!(!card(&h), "a card opens only after the hover delay");
    for _ in 0..30 {
        h.step(Vec::new());
    }
    h.picture("explain-card-open");
    assert!(card(&h), "no card: {:?}", h.labels());
    let Some(low) = explain::last_picture(&h.ctx) else {
        eprintln!("no GPU: the card's animation not checked");
        return;
    };
    assert_eq!(explain::last_label(&h.ctx).as_deref(), Some("20 µm"));
    h.picture("explain-card-low");
    // Past the first pause and the move: the high end.
    for _ in 0..150 {
        h.step(Vec::new());
    }
    assert_eq!(explain::last_label(&h.ctx).as_deref(), Some("100 µm"));
    let high = explain::last_picture(&h.ctx).expect("drawn");
    h.picture("explain-card-high");
    let d = differing(&low, &high);
    assert!(d > 400, "only {d} pixels differ between the ends");
    // Drawn about 30 times a second while moving, never more.
    let drawn = explain::pictures_drawn(&h.ctx);
    assert!((2..=60).contains(&drawn), "{drawn} pictures in 3 s");
    // Away from it the card closes and nothing more is drawn.
    rest(&mut h, Pos2::new(700.0, 450.0), 5);
    assert!(!card(&h));
    let closed = explain::pictures_drawn(&h.ctx);
    for _ in 0..120 {
        h.step(Vec::new());
    }
    assert_eq!(explain::pictures_drawn(&h.ctx), closed);
}

/// Agents cannot see the animation: the field's description carries the
/// card's sentence.
#[test]
fn agents_read_the_cards_sentence() {
    let mut h = Harness::new();
    crate::settings_ui::open_resin_settings(&mut h.app);
    h.step(Vec::new());
    h.step(Vec::new());
    let c = h.agent_ok("get_controls", json!({"text": "Exposure time"}));
    let text = c.to_string();
    assert!(
        text.contains(Topic::ExposureTime.sentence()),
        "no sentence in {text}"
    );
}

/// Every card's title and sentence are translated in every language.
#[test]
fn every_card_is_translated() {
    for (i, (code, ..)) in crate::i18n::LANGUAGES.iter().enumerate().skip(1) {
        crate::i18n::use_index(i);
        for topic in Topic::every() {
            let words = [topic.title(), topic.sentence()];
            // Axis letters read the same in every language.
            let names = topic.sweep_names().iter().filter(|n| n.len() > 1);
            for english in words.iter().chain(names) {
                assert!(
                    crate::i18n::has(english),
                    "{code}: {english:?} not translated"
                );
            }
        }
    }
    crate::i18n::use_index(0);
}

/// The support settings' cards are hooked up by their labels on the
/// Supports panel (`supports.rs`): each title is a label there.
#[test]
fn support_cards_match_the_supports_panel() {
    let mut h = Harness::new();
    h.add_tee();
    h.agent_ok("click", json!({"name": "1  Prepare"}));
    // The plate grid's settings are in a card that starts shut.
    h.agent_ok("click", json!({"name": "Bracing and plate grid"}));
    h.step(Vec::new());
    for topic in Topic::ALL {
        if topic.home() != explain::Home::Supports {
            continue;
        }
        assert!(h.has(topic.title()), "{topic:?}: {:?}", h.labels());
    }
}

/// The open hover cards' rectangles.
fn open_cards(h: &Harness) -> Vec<egui::Rect> {
    h.ctx.memory(|m| {
        m.layer_ids()
            .filter(|l| l.order == egui::Order::Tooltip && m.areas().is_visible(l))
            .filter_map(|l| m.area_rect(l.id))
            .collect()
    })
}

/// The controls with cards now, in the Settings window or (`window`
/// false) the side panel, in their order down it: each topic once, with
/// where its row is laid out and the part in sight.
fn panel_items(h: &Harness, window: bool) -> Vec<(Topic, egui::Rect, egui::Rect)> {
    let mut out: Vec<(Topic, egui::Rect, egui::Rect)> = Vec::new();
    for (topic, rect, seen, in_window) in explain::explained(&h.ctx) {
        if in_window != window {
            continue;
        }
        match out.iter_mut().find(|o| o.0 == topic) {
            // A row's label and value both open it: the row is both.
            Some(o) if (o.1.center().y - rect.center().y).abs() < 20.0 => {
                o.1 = o.1.union(rect);
                // Hovered on one of them (the last, rightmost: its value),
                // not on the gap between.
                if seen.is_positive() {
                    o.2 = seen;
                }
            }
            Some(_) => {}
            None => out.push((topic, rect, seen)),
        }
    }
    out.sort_by(|a, b| a.1.top().total_cmp(&b.1.top()));
    out
}

/// Scroll `topic`'s row into sight (wheeling where the panel is, at
/// `wheel_x`); where its row is then, and the part in sight.
fn into_sight(
    h: &mut Harness,
    topic: Topic,
    window: bool,
    wheel_x: f32,
) -> (egui::Rect, egui::Rect) {
    for _ in 0..40 {
        let items = panel_items(h, window);
        let (_, row, seen) = *items
            .iter()
            .find(|i| i.0 == topic)
            .unwrap_or_else(|| panic!("{topic:?} gone: {items:?}"));
        if seen.is_positive() && seen.height() >= row.height().min(16.0) {
            return (row, seen);
        }
        // Wheel it towards the middle of the room.
        let middle = h.screen.y / 2.0;
        h.step(vec![
            Event::PointerMoved(Pos2::new(row.center().x.min(wheel_x), middle)),
            Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(0.0, (middle - row.center().y).clamp(-300.0, 300.0)),
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Unknown,
                modifiers: egui::Modifiers::NONE,
            },
        ]);
        h.step(Vec::new());
        for _ in 0..20 {
            h.step(Vec::new());
        }
    }
    panic!(
        "{topic:?} never came into sight: {:?} screen {:?}",
        panel_items(h, window),
        h.app.screen
    );
}

/// The room every card stays in: under the title bar, over the status bar
/// (where the 3-D view's panel ends), right of the left sidebar where it
/// stands beside the view or peeks over it, inside the window, all 8
/// points in.
fn room(h: &Harness) -> egui::Rect {
    let view = h.app.view_rect.expect("the 3-D view");
    let inset = f32::from(space::VIEW_INSET);
    let docked = crate::sidebar::is_open(&h.app)
        && !h.app.hide_panels
        && h.screen.x >= crate::sidebar::DOCK_FROM;
    let left = if docked {
        view.left() - inset
    } else if crate::sidebar::peeking(&h.ctx) {
        crate::sidebar::width(&h.app, h.screen.x)
    } else {
        0.0
    };
    egui::Rect::from_min_max(
        Pos2::new(left, crate::app::TITLE_BAR_HEIGHT),
        Pos2::new(h.screen.x, view.bottom() + inset),
    )
    .shrink(8.0)
}

/// Hover `topic`'s row and check its card: one card, inside the room,
/// never over its row, its picture smaller where the whole card has no
/// room; resting on the card closes it (it does not hold the pointer), and
/// so does leaving the row.
fn check_card(h: &mut Harness, topic: Topic, window: bool, wheel_x: f32, case: &str) {
    let (row, seen) = into_sight(h, topic, window, wheel_x);
    // Start from the top of the window, at the title bar's right end
    // (past the tabs), where nothing opens a card or a tip: in a small
    // window its middle is on a tab, whose tip shows at once after a card.
    let away = Pos2::new(h.screen.x - 8.0, 4.0);
    rest(h, away, 5);
    assert!(open_cards(h).is_empty(), "{case}: a card open from nowhere");
    rest(h, seen.center(), 60);
    let cards = open_cards(h);
    let [card] = cards[..] else {
        h.picture(&format!("explain-fit-FAILED-{case}"));
        panic!("{case}: cards {cards:?} on {topic:?} at {seen:?}");
    };
    let room = room(h);
    assert!(
        room.expand(0.5).contains_rect(card),
        "{case}: card {card:?} not in {room:?}"
    );
    assert!(
        !card.intersects(row.shrink2(egui::vec2(0.0, 0.5))),
        "{case}: card {card:?} over its row {row:?}"
    );
    h.picture(&format!("explain-fit-{case}"));
    // On the card itself, off its row: that card closes.
    rest(h, card.center(), 40);
    assert!(
        !open_cards(h)
            .iter()
            .any(|c| (c.min - card.min).length() < 1.0),
        "{case}: the card holds the pointer"
    );
    // Off the row: nothing stays open.
    rest(h, away, 10);
    assert!(open_cards(h).is_empty(), "{case}: a card stays open");
}

/// The first and the last card of every panel that has cards (the
/// Printer and Prepare steps' side panels with a model selected, and the
/// resin settings) in the smallest window, a middling one and a large
/// one, light and dark, in the large one with the sidebar closed too, and
/// in the smallest with the sidebar shown over the view by its key: every
/// card opens inside the room, never over its row, and lets go of the
/// pointer. (Where it goes and how its animation shrinks: the unit test
/// in `explain.rs`.)
#[test]
fn cards_fit_between_the_bars() {
    let mut checked = 0;
    for dark in [false, true] {
        for (w, tall) in [(640.0, 544.0), (900.0, 700.0), (1440.0, 900.0)] {
            // The sidebar open, closed, or (in the small window, where it
            // stays out of the view's way) shown over the view by its key.
            let sidebars: &[(bool, bool)] = if w > 1000.0 {
                &[(true, false), (false, false)]
            } else if w < 700.0 {
                &[(true, false), (true, true)]
            } else {
                &[(true, false)]
            };
            for &(open, over) in sidebars {
                let mut h = Harness::new();
                h.mac_dark(dark);
                h.screen = egui::vec2(w, tall);
                h.add_block([10.0, 10.0, 10.0]);
                crate::sidebar::set_open(&mut h.app, open);
                h.settle();
                if over {
                    h.key(
                        egui::Modifiers::MAC_CMD | egui::Modifiers::COMMAND,
                        egui::Key::Backslash,
                    );
                    h.settle();
                    assert!(crate::sidebar::peeking(&h.ctx), "sidebar over the view");
                }
                let look = if dark { "dark" } else { "light" };
                let side = match (open, over) {
                    (_, true) => "-sidebar-over-view",
                    (false, _) => "-sidebar-closed",
                    _ => "",
                };
                for (step, screen) in [
                    ("printer", crate::app::Screen::Printer),
                    ("prepare", crate::app::Screen::Prepare),
                ] {
                    h.app.screen = screen;
                    h.settle();
                    let items = panel_items(&h, false);
                    let (Some(first), Some(last)) = (items.first(), items.last()) else {
                        continue;
                    };
                    let (first, last) = (first.0, last.0);
                    let panel_x = h.screen.x - 60.0;
                    for (end, topic) in [("first", first), ("last", last)] {
                        let case = format!("{step}-{end}-{w}-{look}{side}");
                        check_card(&mut h, topic, false, panel_x, &case);
                        checked += 1;
                    }
                }
                if over {
                    // The resin settings window covers the small window.
                    continue;
                }
                // The Settings window: the resin settings, their advanced
                // part open, and the image quality.
                crate::settings_ui::open_resin_settings(&mut h.app);
                h.settle();
                h.click("Advanced");
                h.settle();
                for tab in ["resin", "image-quality"] {
                    if tab == "image-quality" {
                        crate::settings_ui::open_image_settings(&mut h.app);
                        h.settle();
                    }
                    let items = panel_items(&h, true);
                    let first = items.first().expect("the window's cards").0;
                    let last = items.last().unwrap().0;
                    let wheel_x = items[0].1.center().x;
                    for (end, topic) in [("first", first), ("last", last)] {
                        let case = format!("{tab}-{end}-{w}-{look}{side}");
                        check_card(&mut h, topic, true, wheel_x, &case);
                        checked += 1;
                    }
                }
            }
        }
    }
    assert!(checked >= 52, "only {checked} cards checked");
}

/// Open the Print settings window with every part of its resin settings
/// open.
fn open_every_resin_part(h: &mut Harness) {
    crate::settings_ui::open_resin_settings(&mut h.app);
    h.settle();
    for part in ["Advanced", "Lift and retract", "Waits", "Size compensation"] {
        h.agent_ok("click", json!({ "name": part }));
        h.settle();
    }
}

/// Every setting with a card opens it from its field as well as its label:
/// in the Settings window each card's topic has a control in the fields'
/// column (right of the labels), on the resin and image quality tabs alike.
#[test]
fn every_field_opens_its_card() {
    let mut h = Harness::new();
    open_every_resin_part(&mut h);
    let mut topics = 0;
    for tab in ["resin", "image quality"] {
        if tab == "image quality" {
            crate::settings_ui::open_image_settings(&mut h.app);
            h.settle();
        }
        let controls: Vec<_> = explain::explained(&h.ctx)
            .into_iter()
            .filter(|c| c.3)
            .collect();
        let labels_left = controls
            .iter()
            .map(|c| c.1.left())
            .fold(f32::INFINITY, f32::min);
        let mut seen: Vec<Topic> = Vec::new();
        for c in &controls {
            if !seen.contains(&c.0) {
                seen.push(c.0);
            }
        }
        assert!(seen.len() >= 2, "{tab}: {seen:?}");
        for topic in seen {
            assert!(
                controls
                    .iter()
                    .any(|c| c.0 == topic && c.1.left() > labels_left + 40.0),
                "{tab}: {topic:?} opens its card from its label only: {controls:?}"
            );
            topics += 1;
        }
    }
    assert!(topics >= 15, "only {topics} settings");
}

/// A dimmed field still opens its card, and the card says why it is off;
/// agents read the same in its description.
#[test]
fn dimmed_field_card_says_why() {
    let mut h = Harness::new();
    h.mac_dark(true);
    // A printer that peels by tilting, its platform moves off: the lift and
    // retract fields are dimmed.
    h.app.resin.lift_retract_enabled = false;
    open_every_resin_part(&mut h);
    let why = "On only when Z lift and retract is on";
    let controls = h.agent_ok("get_controls", json!({ "text": "Lift distance" }));
    let field = controls["controls"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["role"] == "spin_button")
        .unwrap_or_else(|| panic!("no Lift distance field: {controls}"))
        .clone();
    assert_eq!(field["enabled"], false, "the field is dimmed: {field}");
    let tip = field["tip"].as_str().unwrap_or_default();
    assert!(tip.contains(why), "agents read why: {tip:?}");
    // Into sight in the window's own list, then rest on the field.
    h.agent_ok("scroll", json!({ "id": field["id"] }));
    h.settle();
    let controls = h.agent_ok("get_controls", json!({ "text": "Lift distance" }));
    let r = controls["controls"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == field["id"])
        .unwrap()["rect"]
        .clone();
    let n = |i: usize| r[i].as_f64().unwrap() as f32;
    let row = egui::Rect::from_min_max(Pos2::new(n(0), n(1)), Pos2::new(n(2), n(3)));
    let away = Pos2::new(h.screen.x / 2.0, 4.0);
    rest(&mut h, away, 5);
    assert!(open_cards(&h).is_empty());
    rest(&mut h, row.center(), 60);
    let cards = open_cards(&h);
    let [card] = cards[..] else {
        panic!("one card on the dimmed field, not {cards:?}");
    };
    assert!(!card.intersects(row.shrink2(egui::vec2(0.0, 0.5))));
    let says = h
        .texts()
        .into_iter()
        .any(|(t, r, _)| t.contains(why) && card.contains_rect(r));
    assert!(says, "the card says why: {:?}", h.texts());
    h.picture("explain-dimmed-field-dark");
    rest(&mut h, away, 10);
    assert!(open_cards(&h).is_empty(), "the card closes off the field");
}

/// The infill cards: hovering the Infill switch shows the three types side
/// by side, and hovering each type's toggle shows its own block, hollowed
/// by the app's hollowing with its real struts, cut open and turning. The
/// block is made on a thread of its own the first time; nothing is drawn
/// once the pointer leaves.
#[test]
fn infill_cards_show_each_type_turning() {
    for dark in [false, true] {
        let mut h = Harness::new();
        h.mac_dark(dark);
        h.add_block([20.0, 20.0, 20.0]);
        h.app.screen = crate::app::Screen::Prepare;
        h.settle();
        h.click("Hollow and drain holes");
        h.click("Infill (struts inside)");
        h.settle();
        assert!(h.app.hollow.infill, "the mouse turns infill on");
        let look = if dark { "dark" } else { "light" };
        let panel_x = h.screen.x - 60.0;
        let away = Pos2::new(h.screen.x - 8.0, 4.0);
        let settings = rs_hollow::InfillSettings::default();
        for (topic, label) in [
            (
                Topic::Infill,
                format!(
                    "{} · {:.0} %",
                    crate::units::len(settings.interval_mm, 0),
                    settings.density * 100.0
                ),
            ),
            (Topic::InfillPillars, "Pillars".to_owned()),
            (Topic::InfillLattice, "Lattice".to_owned()),
            (Topic::InfillDense, "Dense lattice".to_owned()),
        ] {
            let (_, seen) = into_sight(&mut h, topic, false, panel_x);
            rest(&mut h, away, 5);
            rest(&mut h, seen.center(), 60);
            assert_eq!(open_cards(&h).len(), 1, "{topic:?}: no card");
            assert!(
                h.labels()
                    .iter()
                    .any(|l| l.starts_with(&topic.sentence()[..20])),
                "{topic:?}: no words: {:?}",
                h.labels()
            );
            // Wait for its block (hollowed on a thread of its own).
            for _ in 0..1500 {
                if explain::last_label(&h.ctx).as_deref() == Some(label.as_str()) {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
                h.step(Vec::new());
            }
            let Some(first) = explain::last_picture(&h.ctx) else {
                eprintln!("no GPU: the infill cards' pictures not checked");
                return;
            };
            assert_eq!(
                explain::last_label(&h.ctx),
                Some(label.clone()),
                "{topic:?}"
            );
            h.picture(&format!("infill-card-{topic:?}-{look}"));
            // It turns: a second and a half on, the picture has moved.
            for _ in 0..90 {
                h.step(Vec::new());
            }
            let later = explain::last_picture(&h.ctx).expect("drawn");
            let d = differing(&first, &later);
            assert!(d > 400, "{topic:?}: only {d} pixels moved");
            save(&format!("infill-{topic:?}-{look}"), &later);
        }
        // Off the toggles, nothing more is drawn.
        rest(&mut h, away, 10);
        let drawn = explain::pictures_drawn(&h.ctx);
        for _ in 0..60 {
            h.step(Vec::new());
        }
        assert_eq!(explain::pictures_drawn(&h.ctx), drawn);
    }
}

/// Agents read each infill type's words as its toggle's description.
#[test]
fn agents_read_the_infill_types_words() {
    let mut h = Harness::new();
    h.add_block([20.0, 20.0, 20.0]);
    h.app.screen = crate::app::Screen::Prepare;
    h.settle();
    h.click("Hollow and drain holes");
    h.click("Infill (struts inside)");
    h.settle();
    for topic in [
        Topic::InfillPillars,
        Topic::InfillLattice,
        Topic::InfillDense,
    ] {
        let c = h.agent_ok("get_controls", json!({"text": topic.title()}));
        let text = c.to_string();
        assert!(
            text.contains(topic.sentence()),
            "{topic:?}: no words in {text}"
        );
    }
    let c = h.agent_ok("get_controls", json!({"text": "Infill (struts inside)"}));
    assert!(
        c.to_string().contains("pillars, lattice, dense lattice"),
        "{c}"
    );
}

/// Bracing's cards and a words-only card open under the mouse, light and
/// dark; their pictures make the contact sheet in `docs/explainers.md`.
#[test]
fn bracing_and_words_cards_open() {
    crate::theme::OPEN_EVERY_FOLD.set(true);
    for dark in [false, true] {
        let mut h = Harness::new();
        h.mac_dark(dark);
        h.add_tee();
        h.app.screen = crate::app::Screen::Prepare;
        h.app.hollow.infill = true;
        h.settle();
        let look = if dark { "dark" } else { "light" };
        let panel_x = h.screen.x - 60.0;
        let away = Pos2::new(h.screen.x - 8.0, 4.0);
        for topic in [
            Topic::BracePattern,
            Topic::StepHeight,
            Topic::StartHeight,
            Topic::ThickestBrace,
            Topic::Words(explain::Words::RaiseOnSupports),
            Topic::StrutSpacing,
        ] {
            let (_, seen) = into_sight(&mut h, topic, false, panel_x);
            rest(&mut h, away, 5);
            rest(&mut h, seen.center(), 60);
            assert_eq!(open_cards(&h).len(), 1, "{topic:?}: no card");
            assert!(
                h.labels()
                    .iter()
                    .any(|l| l.starts_with(&topic.sentence()[..12])),
                "{topic:?}: no words: {:?}",
                h.labels()
            );
            for _ in 0..30 {
                h.step(Vec::new());
            }
            h.picture(&format!("card-{topic:?}-{look}"));
        }
    }
    crate::theme::OPEN_EVERY_FOLD.set(false);
}

/// Cards in the windows open under the mouse, light and dark: a resin row
/// whose card is its hint, and an Add shape size.
#[test]
fn window_cards_open() {
    crate::theme::OPEN_EVERY_FOLD.set(true);
    for dark in [false, true] {
        let look = if dark { "dark" } else { "light" };
        for (title, open) in [("Compensate supports", 0), ("Letter height", 1)] {
            let mut h = Harness::new();
            h.mac_dark(dark);
            h.add_tee();
            if open == 0 {
                crate::settings_ui::open_resin_settings(&mut h.app);
            } else {
                h.app.add_shape.open = true;
                h.app.add_shape.recipe.kind = rs_scene::ShapeKind::Text;
            }
            h.settle();
            let topic = explain::explained(&h.ctx)
                .into_iter()
                .map(|e| e.0)
                .find(|t| t.title() == title)
                .unwrap_or_else(|| panic!("no card titled {title}"));
            let away = Pos2::new(h.screen.x - 8.0, 4.0);
            let middle = h.screen.x / 2.0;
            let (_, seen) = into_sight(&mut h, topic, true, middle);
            rest(&mut h, away, 5);
            rest(&mut h, seen.center(), 60);
            assert_eq!(open_cards(&h).len(), 1, "{title}: no card");
            assert!(
                h.labels()
                    .iter()
                    .any(|l| l.starts_with(&topic.sentence()[..12])),
                "{title}: no words: {:?}",
                h.labels()
            );
            h.picture(&format!("window-card-{}-{look}", title.replace(' ', "-")));
        }
    }
    crate::theme::OPEN_EVERY_FOLD.set(false);
}
