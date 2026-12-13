//! Every setting explains itself: the guard in `ui_kit/audit.rs`. This
//! opens every panel and window that holds settings, every fold open and
//! every switch that shows more settings on, and fails, naming them, on
//! settings no hover card explains. A control that is not a setting says
//! so in the code (`audit::not_a_setting`, with why).

use crate::app::{Screen, Tool};
use crate::ui_kit::audit;
use crate::ui_tests::Harness;

/// The settings with no card now, each named by the words on it or the
/// words nearest left of it on its row, with `place`.
fn missing(h: &Harness, place: &str) -> Vec<String> {
    audit::unexplained(&h.ctx)
        .into_iter()
        .map(|d| {
            let on = h
                .widgets
                .iter()
                .filter(|(l, r)| !l.is_empty() && r.intersect(d.rect).area() > 0.5 * r.area())
                .map(|(l, _)| l.clone())
                .next();
            let left = || {
                h.widgets
                    .iter()
                    .filter(|(l, r)| {
                        !l.is_empty()
                            && r.right() <= d.rect.left() + 1.0
                            && (r.center().y - d.rect.center().y).abs() < 10.0
                    })
                    .max_by(|a, b| a.1.right().total_cmp(&b.1.right()))
                    .map(|(l, _)| l.clone())
            };
            // A number shows its value: its name is the label left of it.
            let name = match d.kind {
                "number field" | "slider" | "drop-down list" => left().or(on),
                _ => on.or_else(left),
            }
            .unwrap_or_else(|| format!("{:?}", d.rect));
            format!("{} \"{name}\" ({place})", d.kind)
        })
        .collect()
}

fn look(h: &mut Harness, place: &str, out: &mut Vec<String>, seen: &mut usize) {
    h.settle();
    h.step(Vec::new());
    *seen += audit::drawn(&h.ctx);
    HINTS.set(HINTS.get() + hints_translated(h, place));
    // The side panel stays drawn under the windows: each setting once.
    for m in missing(h, place) {
        let what = &m[..=m.rfind('"').unwrap_or(m.len() - 1)];
        if !out.iter().any(|o: &String| o.starts_with(what)) {
            out.push(m);
        }
    }
}

thread_local! {
    /// How many hint cards the walk has checked.
    static HINTS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The cards made from a row's hint (`Topic::Hint`), which no list holds
/// for `every_card_is_translated`: their words in every language.
fn hints_translated(h: &Harness, place: &str) -> usize {
    let mut n = 0;
    for (topic, ..) in crate::explain::explained(&h.ctx) {
        let crate::explain::Topic::Hint(title, sentence) = topic else {
            continue;
        };
        n += 1;
        for (i, (code, ..)) in crate::i18n::LANGUAGES.iter().enumerate().skip(1) {
            crate::i18n::use_index(i);
            for english in [title, sentence] {
                let has = crate::i18n::has(english);
                crate::i18n::use_index(0);
                assert!(has, "{code}: {english:?} ({place}) not translated");
                crate::i18n::use_index(i);
            }
        }
        crate::i18n::use_index(0);
    }
    n
}

#[test]
fn every_setting_has_a_card() {
    crate::theme::OPEN_EVERY_FOLD.set(true);
    let mut h = Harness::new();
    h.screen = eframe::egui::vec2(1440.0, 4000.0);
    h.add_tee();
    h.app.screen = Screen::Prepare;
    // Switches that show more settings: on.
    h.app.hollow.infill = true;
    h.app.model_ops.cut.pegs = true;
    let a = &mut h.app.supports.auto;
    (a.by_load, a.secondary, a.steadying) = (true, true, true);
    let e = &mut h.app.supports.edit;
    e.draw = true;
    e.pressure = crate::support_tools::PressureMode::Size;
    (e.area.inside, e.area.outline) = (true, true);
    e.area.second_row_mm = Some(1.0);
    let mut out = Vec::new();
    let mut seen = 0;
    look(&mut h, "Prepare", &mut out, &mut seen);
    for tool in [
        Tool::AddSupport,
        Tool::PaintSupport,
        Tool::DrainHole,
        Tool::Blocker,
    ] {
        h.app.tool = tool;
        look(&mut h, &format!("Prepare ({tool:?})"), &mut out, &mut seen);
    }
    h.app.tool = Tool::Select;
    // The print settings, Add shape and Batch windows: next.
    crate::theme::OPEN_EVERY_FOLD.set(false);
    assert!(
        seen > 80,
        "only {seen} settings drawn: the walk missed panels"
    );
    assert!(
        out.is_empty(),
        "{} settings have no card (give each `explain::on_hover`, or \
         `audit::not_a_setting` with why if it is not a setting):\n{}",
        out.len(),
        out.join("\n")
    );
}

/// The windows that hold settings: print settings (resin, image quality,
/// printer), Add shape for every kind, and Batch.
#[test]
fn every_window_setting_has_a_card() {
    crate::theme::OPEN_EVERY_FOLD.set(true);
    let mut h = Harness::new();
    h.screen = eframe::egui::vec2(1440.0, 4000.0);
    h.add_tee();
    h.app.screen = Screen::Prepare;
    h.settle();
    // The side panel under the windows is the other test's.
    let mut under = Vec::new();
    let mut seen = 0;
    look(&mut h, "Prepare", &mut under, &mut seen);
    let mut out = under.clone();
    seen = 0;
    crate::settings_ui::open_resin_settings(&mut h.app);
    look(&mut h, "Resin settings", &mut out, &mut seen);
    crate::settings_ui::open_image_settings(&mut h.app);
    look(&mut h, "Image quality", &mut out, &mut seen);
    crate::settings_ui::open_printer_settings(&mut h.app);
    look(&mut h, "Printer settings", &mut out, &mut seen);
    h.app.settings.open = false;
    h.app.add_shape.open = true;
    for kind in crate::add_shape::KINDS {
        h.app.add_shape.recipe.kind = kind;
        look(
            &mut h,
            &format!("Add shape ({kind:?})"),
            &mut out,
            &mut seen,
        );
    }
    h.app.add_shape.open = false;
    h.app.batch.open = true;
    look(&mut h, "Batch", &mut out, &mut seen);
    crate::theme::OPEN_EVERY_FOLD.set(false);
    out.drain(..under.len());
    assert!(HINTS.get() > 30, "only {} hint cards seen", HINTS.get());
    assert!(
        seen > 60,
        "only {seen} settings drawn: the walk missed windows"
    );
    assert!(
        out.is_empty(),
        "{} settings have no card (give each `explain::on_hover`, or \
         `audit::not_a_setting` with why if it is not a setting):\n{}",
        out.len(),
        out.join("\n")
    );
}

/// Each print settings row whose card has a picture opens that card (it
/// finds it by its label and hint, `Topic::WINDOW`), not a words-only one.
#[test]
fn window_rows_open_their_picture_cards() {
    use crate::explain::Topic;
    crate::theme::OPEN_EVERY_FOLD.set(true);
    let mut h = Harness::new();
    h.screen = eframe::egui::vec2(1440.0, 4000.0);
    h.settle();
    let mut seen = std::collections::BTreeSet::new();
    let mut note = |h: &mut Harness| {
        h.settle();
        h.step(Vec::new());
        for (topic, ..) in crate::explain::explained(&h.ctx) {
            seen.insert(format!("{topic:?}"));
        }
    };
    crate::settings_ui::open_resin_settings(&mut h.app);
    note(&mut h);
    crate::settings_ui::open_image_settings(&mut h.app);
    h.app.settings.prefs.effects.anti_aliasing = rs_core::AntiAliasing::X4;
    // HD shows without blur, Dilate with it; Inside light when dimmed, the
    // walls' rows with walls.
    for (blur, mode) in [
        (0, rs_core::InteriorMode::Dim),
        (2, rs_core::InteriorMode::Grid),
    ] {
        let e = &mut h.app.settings.prefs.effects;
        e.blur_px = blur;
        e.interior = mode;
        note(&mut h);
    }
    crate::theme::OPEN_EVERY_FOLD.set(false);
    let missing: Vec<String> = Topic::WINDOW
        .iter()
        .map(|t| format!("{t:?}"))
        .filter(|t| !seen.contains(t))
        .collect();
    assert!(
        missing.is_empty(),
        "rows not showing their cards: {missing:?}"
    );
}

/// Agents read each setting's card words in `get_controls`: a bracing
/// field with its own animated card, a field under a row's card, and a
/// switch with a words card.
#[test]
fn agents_read_every_settings_card() {
    use crate::explain::{Topic, Words};
    use serde_json::json;
    crate::theme::OPEN_EVERY_FOLD.set(true);
    let mut h = Harness::new();
    h.screen = eframe::egui::vec2(1440.0, 4000.0);
    h.add_tee();
    h.app.screen = Screen::Prepare;
    h.settle();
    for (text, words) in [
        ("Step height", Topic::StepHeight.sentence()),
        ("Position X", Topic::Position.sentence()),
        ("Raise on supports", Words::RaiseOnSupports.sentence()),
    ] {
        let c = h
            .agent_ok("get_controls", json!({"text": text}))
            .to_string();
        let words = words.replace('"', "\\\"");
        assert!(c.contains(&words), "{text}: no card words in {c}");
    }
    crate::theme::OPEN_EVERY_FOLD.set(false);
}

/// Agents read the windows' card words too: a resin switch, a printer
/// field, an Add shape size and a Batch field.
#[test]
fn agents_read_the_windows_cards() {
    use crate::explain::Words;
    use serde_json::json;
    crate::theme::OPEN_EVERY_FOLD.set(true);
    let mut h = Harness::new();
    h.screen = eframe::egui::vec2(1440.0, 4000.0);
    h.add_tee();
    let read = |h: &mut Harness, text: &str, words: &str| {
        h.settle();
        let c = h
            .agent_ok("get_controls", json!({"text": text}))
            .to_string();
        let words = words.replace('"', "\\\"");
        assert!(c.contains(&words), "{text}: no card words in {c}");
    };
    crate::settings_ui::open_resin_settings(&mut h.app);
    read(
        &mut h,
        "Compensate supports",
        "Apply XY compensation to supports and rafts too",
    );
    crate::settings_ui::open_printer_settings(&mut h.app);
    read(&mut h, "Build height", "Highest the platform can go");
    h.app.settings.open = false;
    h.app.add_shape.open = true;
    read(&mut h, "Width", Words::ShapeWidth.sentence());
    h.app.add_shape.open = false;
    h.app.batch.open = true;
    read(&mut h, "Auto-orient", Words::AutoOrient.sentence());
    crate::theme::OPEN_EVERY_FOLD.set(false);
}
