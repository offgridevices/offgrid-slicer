//! The finish of the whole window: pictures of every menu, pop-out,
//! window and message, in both looks and at a normal and a narrow window
//! size, for a person to check (`RS_UI_PICTURES`), and the rules that keep
//! them lined up: a highlight centred on its words, menu columns that line
//! up, rows of one height, and no words cut off in any language.

use eframe::egui::{self, Event, Modifiers, PointerButton, Pos2};

use crate::ui_kit::tokens::color;
use crate::ui_kit::tokens::size;
use crate::ui_kit::tokens::text;
use crate::ui_tests::Harness;

/// Frames enough for windows and pop-ups to finish fading in.
fn calm(h: &mut Harness) {
    for _ in 0..12 {
        h.step(Vec::new());
    }
    h.settle();
}

fn hover(h: &mut Harness, pos: Pos2) {
    h.step(vec![Event::PointerMoved(pos)]);
    h.step(Vec::new());
}

fn right_click(h: &mut Harness, pos: Pos2) {
    h.step(vec![Event::PointerMoved(pos)]);
    for pressed in [true, false] {
        h.step(vec![Event::PointerButton {
            pos,
            button: PointerButton::Secondary,
            pressed,
            modifiers: Modifiers::NONE,
        }]);
    }
    h.step(Vec::new());
}

/// Close whatever pop-up is open, as Escape does.
fn escape(h: &mut Harness) {
    h.key(Modifiers::NONE, egui::Key::Escape);
    h.step(Vec::new());
}

/// Every menu, pop-out and window, photographed as `<tag>-<what>`.
fn tour_of_the_window(h: &mut Harness, tag: &str) {
    // Every menu on screen: icons on all its plain rows, or on none; and
    // no words in a monospace font (the app has one font, Archivo).
    let mixed = std::cell::RefCell::new(Vec::new());
    let shot = |h: &mut Harness, what: &str| {
        calm(h);
        h.picture(&format!("{tag}-{what}"));
        for m in h.monospace_texts() {
            mixed
                .borrow_mut()
                .push(format!("{what}: words in monospace: {m:?}"));
        }
        for m in crate::menus::marks::mixed() {
            mixed.borrow_mut().push(format!(
                "{what}: icons on {:?}, none on {:?}",
                m.icon, m.plain
            ));
        }
    };
    h.add_tee();
    h.settle();
    shot(h, "prepare");
    // The app's name, under the pointer, then open.
    let name = h.find("OffGrid Slicer").expect("app name");
    hover(h, name.center());
    shot(h, "app-name-hover");
    h.click("OffGrid Slicer");
    shot(h, "app-menu");
    for sub in ["File", "Edit", "View", "Help"] {
        let r = h.find(sub).expect(sub);
        hover(h, r.center());
        shot(h, &format!("menu-{}", sub.to_lowercase()));
    }
    escape(h);
    escape(h);
    h.click("More tools");
    shot(h, "more-tools");
    escape(h);
    h.click("Settings");
    shot(h, "settings-pop-out");
    if let Some(r) = h.find("Autosave") {
        hover(h, r.center());
        shot(h, "settings-autosave");
    }
    escape(h);
    escape(h);
    h.app.settings.open = true;
    calm(h);
    for tab in [
        "Resin settings",
        "Printer settings",
        "Image quality settings",
    ] {
        let Some(r) = h.find(tab) else { continue };
        h.click_at(r.center());
        shot(
            h,
            &format!("settings-{}", tab.split(' ').next().unwrap().to_lowercase()),
        );
    }
    h.app.settings.open = false;
    // Right-click menus: a model in the 3-D view, a tab, an object row.
    let o = &h.app.scene.objects[0];
    let centre = o.mesh.bounds_transformed(&o.transform).center();
    let at = h.project(centre);
    right_click(h, at);
    shot(h, "context-model");
    escape(h);
    let view = h.app.view_rect.expect("the 3-D view");
    right_click(h, view.left_top() + egui::vec2(40.0, 40.0));
    shot(h, "context-empty");
    escape(h);
    if let Some(r) = h.find("Project 1") {
        right_click(h, r.center());
        shot(h, "context-tab");
        escape(h);
    }
    // A tooltip.
    let r = h.find("Move tool").expect("move tool");
    hover(h, r.center());
    for _ in 0..60 {
        h.step(Vec::new());
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    h.picture(&format!("{tag}-tooltip"));
    // Messages.
    h.app.message = Some(("Sliced 260 layers in 0.03 s".into(), false));
    shot(h, "message");
    h.app.message = Some((
        "Could not read the file: it is not a model or project".into(),
        true,
    ));
    shot(h, "error");
    h.app.message = None;
    // Windows.
    for what in ["keymap", "about", "history", "journal", "batch", "library"] {
        set_window(h, what, true);
        shot(h, what);
        set_window(h, what, false);
    }
    crate::onboarding::start(&mut h.app);
    for (n, next) in ["Get started", "Continue", "Use a USB stick only"]
        .iter()
        .enumerate()
    {
        shot(h, &format!("setup-{}", n + 1));
        h.click(next);
    }
    shot(h, "setup-4");
    escape(h);
    assert!(
        !crate::onboarding::showing(&h.app),
        "Escape skips the setup"
    );
    crate::tour::start(&mut h.app);
    shot(h, "tour");
    escape(h);
    assert_eq!(h.app.tour.step, None, "Escape ends the tour");
    h.click("2  Preview");
    h.settle();
    shot(h, "preview");
    h.click("3D Printer");
    h.settle();
    shot(h, "printer");
    let mixed = mixed.into_inner();
    assert!(mixed.is_empty(), "{tag}: {mixed:#?}");
}

fn set_window(h: &mut Harness, what: &str, on: bool) {
    let a = &mut h.app;
    *match what {
        "keymap" => &mut a.keymap.open,
        "about" => &mut a.updates.open,
        "history" => &mut a.show_history,
        "journal" => &mut a.journal.open,
        "batch" => &mut a.batch.open,
        _ => &mut a.library.open,
    } = on;
}

/// No words anywhere in the window are in a monospace font: every label,
/// number, field, setting and reading is in Archivo, the app's one font.
/// The tour opens every menu, pop-out and window, Settings, Preview and
/// the printer screen (its pictures are written only with
/// `RS_UI_PICTURES`).
#[test]
fn no_words_in_monospace() {
    let mut h = Harness::new();
    tour_of_the_window(&mut h, "one-font");
}

/// Pictures of the whole window, both looks, normal and narrow.
#[test]
fn polish_pictures() {
    if std::env::var("RS_UI_PICTURES").is_err() {
        return;
    }
    for dark in [false, true] {
        for narrow in [false, true] {
            let mut h = Harness::new();
            h.mac_dark(dark);
            if narrow {
                h.screen = egui::vec2(1024.0, 700.0);
            }
            let tag = format!(
                "polish-{}-{}",
                if dark { "dark" } else { "light" },
                if narrow { "narrow" } else { "wide" }
            );
            tour_of_the_window(&mut h, &tag);
        }
    }
}

/// The rows of the pop-up menu that covers `at`: the labelled widgets
/// on its layer, top to bottom.
fn menu_rows(h: &Harness, at: Pos2) -> Vec<(String, egui::Rect)> {
    let layer = h.ctx.layer_id_at(at).expect("a menu there");
    let mut rows: Vec<(String, egui::Rect)> = h
        .widgets
        .iter()
        .filter(|(_, r)| h.ctx.layer_id_at(r.center()) == Some(layer))
        .cloned()
        .collect();
    rows.sort_by(|a, b| a.1.top().total_cmp(&b.1.top()));
    rows
}

/// The text painted inside `row` that starts furthest left (its label),
/// and the one that ends furthest right, if another (its key).
fn row_texts(h: &Harness, row: egui::Rect) -> Vec<(String, egui::Rect, egui::Rect)> {
    let mut t: Vec<_> = h
        .texts()
        .into_iter()
        // The menu's own words: clipped to the menu (or the row), not to
        // a panel or the 3-D view behind it.
        .filter(|(_, r, clip)| row.contains(r.center()) && clip.left() >= row.left() - 12.0)
        .collect();
    t.sort_by(|a, b| a.1.left().total_cmp(&b.1.left()));
    t
}

/// The pop-up menu over `at` keeps the menu rules: rows of one height,
/// every label at one left edge, every key ending at one right edge, and
/// no words cut off.
fn lined_up(h: &Harness, at: Pos2, what: &str) {
    let rows = menu_rows(h, at);
    assert!(rows.len() >= 2, "{what}: {rows:?}");
    let mixed = crate::menus::marks::mixed();
    assert!(
        mixed.is_empty(),
        "{what}: icons on some rows only: {mixed:?}"
    );
    let (mut lefts, mut key_rights) = (Vec::new(), Vec::new());
    for (label, row) in &rows {
        if row.height() > crate::menus::ROW_H + 0.5 || row.height() < crate::menus::ROW_H - 0.5 {
            // A field's own control (a number to type) and its label.
            continue;
        }
        let texts = row_texts(h, *row);
        for (t, tr, clip) in &texts {
            assert!(
                clip.contains_rect(tr.shrink(0.5)) && row.contains_rect(tr.shrink(0.5)),
                "{what}: {t:?} cut off ({tr:?} in {clip:?}, row {row:?})"
            );
        }
        if let Some((_, l, _)) = texts.first() {
            lefts.push((label.clone(), l.left()));
        }
        if texts.len() > 1 {
            key_rights.push((label.clone(), texts.last().unwrap().1.right()));
        }
    }
    let spread = |v: &[(String, f32)]| {
        let lo = v.iter().map(|x| x.1).fold(f32::MAX, f32::min);
        let hi = v.iter().map(|x| x.1).fold(f32::MIN, f32::max);
        if v.is_empty() { 0.0 } else { hi - lo }
    };
    assert!(spread(&lefts) < 0.5, "{what}: labels start at {lefts:?}");
    assert!(
        spread(&key_rights) < 0.5,
        "{what}: keys end at {key_rights:?}"
    );
}

/// The app's name: the same height and corner as the tabs beside it, its
/// highlight the pill itself, its words in the pill's middle.
#[test]
fn app_name_pill_matches_the_tabs() {
    let mut h = Harness::new();
    crate::ui_kit::tokens::fonts::install_brand_fonts(&h.ctx);
    h.step(Vec::new());
    h.step(Vec::new());
    let name = h.find("OffGrid Slicer").expect("app name");
    let tab = h
        .widgets
        .iter()
        .find(|(l, r)| l.starts_with("Project") && r.top() < 40.0)
        .map(|(_, r)| *r)
        .expect("a tab");
    assert!(
        (name.height() - tab.height()).abs() < 0.5,
        "{name:?} vs {tab:?}"
    );
    assert!((name.top() - tab.top()).abs() < 0.5, "{name:?} vs {tab:?}");
    // In the brand's app-name type: Archivo wide and heavy, 14 pt, in
    // capitals, its cap height centred in the pill.
    let (at, galley, _) = h
        .galleys()
        .into_iter()
        .find(|(at, g, _)| {
            g.text() == "OFFGRID SLICER" && name.contains(*at + g.rect.center().to_vec2())
        })
        .expect("the name in capitals");
    let format = &galley.job.sections[0].format;
    assert_eq!(format.font_id.family, text::display_family());
    assert_eq!(format.font_id.size, text::APP_NAME_SIZE);
    assert!((format.extra_letter_spacing - 0.28).abs() < 0.01);
    let baseline = at.y + galley.rows[0].glyphs[0].pos.y;
    let ink = egui::pos2(
        at.x + galley.rect.center().x,
        baseline - crate::ui_kit::tokens::fonts::cap_height(text::APP_NAME_SIZE) / 2.0,
    );
    let off = ink - name.center();
    assert!(
        off.x.abs() < 0.75 && off.y.abs() < 0.75,
        "capitals off the middle by {off:?}"
    );
    // The pointer over it lights exactly the pill.
    hover(&mut h, name.center());
    let lit = h
        .filled_rects()
        .into_iter()
        .any(|(r, _)| (r.min - name.min).length() < 0.5 && (r.max - name.max).length() < 0.5);
    assert!(lit, "no highlight on {name:?}: {:?}", h.filled_rects());
    // And the gap to the first tab is the gap between tabs.
    let gap = tab.left() - name.right();
    assert!((gap - 8.0).abs() < 1.0, "gap {gap}");
}

/// Every menu of the app's name: rows of one height, every label at one
/// left edge, every key ending at one right edge, nothing cut off; in
/// every language.
#[test]
fn app_menus_line_up_in_every_language() {
    for (code, _, _) in crate::i18n::LANGUAGES {
        let mut h = Harness::new();
        h.app.settings.prefs.language = (*code).into();
        h.step(Vec::new());
        h.add_tee();
        h.settle();
        h.click("OffGrid Slicer");
        calm(&mut h);
        let tr = |s: &str| crate::i18n::tr(s).to_owned();
        for sub in ["File", "Edit", "View", "Help"] {
            let r = h
                .find(&tr(sub))
                .unwrap_or_else(|| panic!("{code}: no {sub}"));
            hover(&mut h, r.center());
            calm(&mut h);
            // The submenu opens beside its row, level with it.
            lined_up(
                &h,
                Pos2::new(r.right() + 30.0, r.center().y),
                &format!("{code} {sub}"),
            );
        }
    }
}

/// The strip's pop-outs and the right-click menus keep the menu rules too.
#[test]
fn pop_outs_and_right_click_menus_line_up() {
    let mut h = Harness::new();
    h.add_tee();
    h.settle();
    for (button, what) in [("Settings", "settings"), ("More tools", "more tools")] {
        h.click(button);
        calm(&mut h);
        let b = h.find(button).unwrap();
        lined_up(&h, Pos2::new(b.right() + 40.0, b.center().y), what);
        escape(&mut h);
    }
    // Settings > Performance, a submenu of choices.
    h.click("Settings");
    calm(&mut h);
    let r = h.find("Performance").expect("Performance");
    hover(&mut h, r.center());
    calm(&mut h);
    lined_up(&h, Pos2::new(r.right() + 30.0, r.center().y), "performance");
    escape(&mut h);
    escape(&mut h);
    // A model in the 3-D view.
    let o = &h.app.scene.objects[0];
    let at = h.project(o.mesh.bounds_transformed(&o.transform).center());
    right_click(&mut h, at);
    calm(&mut h);
    lined_up(&h, at + egui::vec2(30.0, 12.0), "right-click on a model");
}

/// The side panel's full-width rows (the main button) end at the right
/// edge of the printer card and the steps above them when the panel is
/// tall enough not to scroll; when it scrolls, they end where it shows
/// them, never cut, at most the scroll bar's lane in from that edge.
#[test]
fn side_panel_rows_share_one_right_edge() {
    for (screen, scrolls) in [
        (egui::vec2(1440.0, 900.0), true),
        (egui::vec2(1440.0, 3000.0), false),
    ] {
        let mut h = Harness::new();
        h.screen = screen;
        calm(&mut h);
        let card = h.find("Printer and resin details").expect("printer card");
        // The steps' track: the tabs sit its pad in from it.
        let step = h.find("2  Preview").expect("steps");
        assert!(
            (step.right() + size::TRACK_PAD - card.right()).abs() < 0.5,
            "{step:?} vs {card:?}"
        );
        let main = h.find("Import…").expect("the main button");
        let words = crate::i18n::tr("Import…");
        let (_, _, clip) = h
            .texts()
            .into_iter()
            .find(|(t, _, _)| t == words)
            .expect("its words");
        assert!(
            main.right() <= clip.right() + 0.5,
            "{screen:?}: cut at {clip:?}: {main:?}"
        );
        let lane = if scrolls {
            h.ctx.global_style().spacing.scroll.allocated_width()
        } else {
            0.0
        };
        assert!(
            main.right() <= card.right() + 0.5 && main.right() >= card.right() - lane - 0.5,
            "{screen:?} (scrolls: {scrolls}): {main:?} vs card {card:?}"
        );
    }
}

/// The brand's product type on the side panel, in every language: row
/// keys in the words' type (Archivo 400 at the body's size, in the
/// secondary ink, as written), values and numbers Archivo 500, headings and buttons Archivo
/// 600; and no words in the panel run into others or out of it, in the
/// window as it opens and in a narrow one.
#[test]
fn brand_type_on_the_panel_in_every_language() {
    use crate::i18n::tr;
    for ((code, _, _), narrow) in crate::i18n::LANGUAGES
        .iter()
        .flat_map(|l| [(l, false), (l, true)])
    {
        let mut h = Harness::new();
        // Widths measured in the brand's own fonts.
        crate::ui_kit::tokens::fonts::install_brand_fonts(&h.ctx);
        if narrow {
            h.screen = egui::vec2(1024.0, 700.0);
        }
        h.app.settings.prefs.language = (*code).into();
        h.step(Vec::new());
        h.add_tee();
        h.settle();
        // A button and a section heading: Archivo 600 (on the plate's
        // panel, with nothing selected).
        escape(&mut h);
        calm(&mut h);
        for words in ["Prepare everything", "Place and orient"] {
            let words = tr(words).to_owned();
            let g = h
                .galleys()
                .into_iter()
                .find(|(at, g, _)| g.text() == words && at.x >= panel_left(&h))
                .unwrap_or_else(|| {
                    let all: Vec<String> =
                        h.galleys().iter().map(|g| g.1.text().to_owned()).collect();
                    panic!("{code}: no {words:?} in {all:?}")
                })
                .1;
            assert_eq!(
                g.job.sections[0].format.font_id.family,
                text::semibold(),
                "{code}: {words}"
            );
        }
        let o = &h.app.scene.objects[0];
        let at = h.project(o.mesh.bounds_transformed(&o.transform).center());
        h.click_at(at);
        calm(&mut h);
        type_rules(&h, code, narrow, &["Height", "Print time", "Size", "Note"]);
        // A settings search marks the letters it matched in a key, still
        // in the key's type.
        search_marks_key(&mut h, code, narrow, "Spacing");
        h.click(tr("2  Preview"));
        h.settle();
        calm(&mut h);
        type_rules(
            &h,
            code,
            narrow,
            &[
                "Print time",
                "Layers",
                "Height",
                "Resin",
                "File size",
                "Layer",
            ],
        );
    }
}

/// Numbers that stand in a column line up on the right: Preview's print
/// summary, in the brand's fonts (whose figures are not all one width as
/// egui draws them), in every language.
#[test]
fn summary_numbers_line_up_on_the_right() {
    use crate::i18n::tr;
    for (code, _, _) in crate::i18n::LANGUAGES {
        let mut h = Harness::new();
        crate::ui_kit::tokens::fonts::install_brand_fonts(&h.ctx);
        h.app.settings.prefs.language = (*code).into();
        h.step(Vec::new());
        h.add_tee();
        h.settle();
        h.click(tr("2  Preview"));
        h.settle();
        calm(&mut h);
        let galleys = h.galleys();
        let row_of = |key: &str| {
            galleys
                .iter()
                .find(|(_, g, _)| g.text() == tr(key))
                .map(|(at, g, _)| g.rect.translate(at.to_vec2()).y_range())
                .unwrap_or_else(|| panic!("{code}: no {key:?}"))
        };
        let rights: Vec<(String, f32)> = ["Print time", "Layers", "Height", "Resin", "File size"]
            .iter()
            .map(|key| {
                let row = row_of(key);
                galleys
                    .iter()
                    .map(|(at, g, _)| (g, g.rect.translate(at.to_vec2())))
                    .find(|(g, r)| {
                        g.job.sections[0].format.font_id.family == text::value_family()
                            && row.contains(r.center().y)
                    })
                    .map(|(g, r)| (g.text().to_owned(), r.right()))
                    .unwrap_or_else(|| panic!("{code}: no value beside {key:?}"))
            })
            .collect();
        let right = rights[0].1;
        for (value, r) in &rights {
            assert!(
                (r - right).abs() < 0.5,
                "{code}: {value:?} ends at {r}, not {right}"
            );
        }
    }
}

/// Where the side panel's rows start: at its first row key ("Height").
fn panel_left(h: &Harness) -> f32 {
    let height = crate::i18n::tr("Height");
    h.galleys()
        .iter()
        .find(|(_, g, _)| g.text() == height)
        .map_or(h.screen.x - 360.0, |(at, _, _)| at.x - 1.0)
}

/// See [`brand_type_on_the_panel_in_every_language`].
fn type_rules(h: &Harness, code: &str, narrow: bool, keys: &[&str]) {
    let panel_left = panel_left(h);
    let shown: Vec<_> = h
        .galleys()
        .into_iter()
        .map(|(at, g, clip)| {
            let r = g.rect.translate(at.to_vec2());
            (g, r, clip)
        })
        .filter(|(g, r, clip)| {
            r.left() >= panel_left && r.intersects(*clip) && !g.text().trim().is_empty()
        })
        .collect();
    keys_in_brand(h, code, narrow, keys, &shown);
    // Values and numbers ("13.00 mm", "24m 23s", the Layer field's "61"):
    // Archivo 500 throughout, fields included.
    for (g, _, _) in &shown {
        let t = g.text().trim();
        let figures = t.chars().any(|c| c.is_ascii_digit())
            && t.chars().all(|c| c.is_ascii_digit() || ".,".contains(c));
        let measure = t.starts_with(|c: char| c.is_ascii_digit())
            && [" mm", " ml", " MB", "s"].iter().any(|u| t.ends_with(u));
        if figures || measure {
            for s in &g.job.sections {
                assert_eq!(
                    s.format.font_id.family,
                    text::value_family(),
                    "{code}: {t:?}"
                );
            }
        }
    }
    // Words never run into each other.
    for (i, (a, ra, ca)) in shown.iter().enumerate() {
        let ra = ra.intersect(*ca);
        for (b, rb, cb) in &shown[i + 1..] {
            let rb = rb.intersect(*cb);
            let overlap = ra.intersect(rb);
            assert!(
                overlap.width() < 1.0 || overlap.height() < 1.0,
                "{code}: {:?} runs into {:?}",
                a.text(),
                b.text()
            );
        }
    }
}

/// Each of `keys` among the words `shown` (galley, where, clip) is drawn
/// as written in the words' type (Archivo 400 at the body's size, no
/// extra spacing), in the secondary ink, uncut, and named for agents in the same words. Every key must be drawn as the window opens;
/// in a short one, the keys scrolled out of view (or part of the way out,
/// at the panel's foot) are skipped, though not the first.
fn keys_in_brand(
    h: &Harness,
    code: &str,
    narrow: bool,
    keys: &[&str],
    shown: &[(std::sync::Arc<egui::Galley>, egui::Rect, egui::Rect)],
) {
    let body = egui::TextStyle::Body.resolve(&h.ctx.global_style());
    for (i, k) in keys.iter().enumerate() {
        let words = crate::i18n::tr(k);
        let found = shown.iter().find(|(g, _, _)| g.text() == words);
        let Some((g, r, clip)) = found else {
            assert!(narrow && i > 0, "{code}: no key {words:?}");
            continue;
        };
        let f = &g.job.sections[0].format;
        assert_eq!(f.font_id, body, "{code} {words}");
        assert_eq!(f.extra_letter_spacing, 0.0, "{code} {words}");
        assert_eq!(f.color, color::soft_text(), "{code} {words}");
        let r = r.shrink(0.5);
        assert!(
            clip.x_range().contains(r.left()) && clip.x_range().contains(r.right()),
            "{code}: {words} cut off at the side: {r:?} in {clip:?}"
        );
        // Part scrolled out at the panel's foot, in a short window: as a
        // key scrolled out of view.
        if narrow && i > 0 && r.bottom() > clip.bottom() {
            continue;
        }
        assert!(clip.contains_rect(r), "{code}: {words} cut off");
        assert!(h.has(words), "{code}: {k} unnamed");
    }
}

/// The Print settings window's labels are the panel's keys, in every
/// language.
#[test]
fn settings_window_labels_in_every_language() {
    for (code, _, _) in crate::i18n::LANGUAGES {
        let mut h = Harness::new();
        crate::ui_kit::tokens::fonts::install_brand_fonts(&h.ctx);
        h.app.settings.prefs.language = (*code).into();
        h.app.settings.open = true;
        h.settle();
        let shown: Vec<_> = h
            .galleys()
            .into_iter()
            .map(|(at, g, clip)| {
                let r = g.rect.translate(at.to_vec2());
                (g, r, clip)
            })
            .filter(|(_, r, clip)| r.intersects(*clip))
            .collect();
        keys_in_brand(&h, code, false, &["Layer height", "Resin profile"], &shown);
    }
}

/// Searches the Prepare panel for `key`'s words as written and checks
/// that its key shows, as written in the key's type, with exactly the
/// matched letters on the search's mark, and is still named for agents.
/// Clears the search after.
fn search_marks_key(h: &mut Harness, code: &str, narrow: bool, key: &str) {
    let words = crate::i18n::tr(key);
    h.app.search.set(words);
    h.settle();
    calm(h);
    let body = egui::TextStyle::Body.resolve(&h.ctx.global_style());
    // The key, not the same words typed in the search box.
    let (_, g, _) = h
        .galleys()
        .into_iter()
        .find(|(at, g, _)| {
            let r = g.rect.translate(at.to_vec2());
            g.text() == words && !h.controls.iter().any(|c| c.contains(r.center()))
        })
        .unwrap_or_else(|| {
            let all: Vec<String> = h.galleys().iter().map(|g| g.1.text().to_owned()).collect();
            panic!("{code}: searching {words:?} shows no {words:?} in {all:?}")
        });
    let mut marked = String::new();
    for sec in &g.job.sections {
        let f = &sec.format;
        assert_eq!(f.font_id, body, "{code} {words}");
        if f.background == color::search_mark() {
            marked.push_str(&g.job.text[sec.byte_range.start.0..sec.byte_range.end.0]);
        }
    }
    // Each word typed marks its own letters (the spaces between may not
    // be marked).
    let letters = |t: &str| t.split_whitespace().collect::<String>();
    assert_eq!(
        letters(&marked),
        letters(words),
        "{code}: the matched letters are marked"
    );
    assert!(h.has(words), "{code}: {key} unnamed while searching");
    if !narrow {
        h.picture(&format!("brand-search-{code}"));
    }
    h.app.search.set("");
    h.settle();
}
