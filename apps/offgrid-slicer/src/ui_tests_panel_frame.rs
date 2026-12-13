//! The right panel's frame: nothing in it is cut off or drawn over
//! something else, at the smallest window and the narrowest panel.

use eframe::egui::{self, Rect};

use crate::ui_kit::tokens::color;
use crate::ui_tests::Harness;

fn calm(h: &mut Harness) {
    for _ in 0..12 {
        h.step(Vec::new());
    }
    h.settle();
}

/// The panel's scrolled settings keep their whole width, out to the
/// printer card's right edge, and its scroll bar sits in the margin beside
/// them, over none of them: at the smallest window (the bar shows) and at
/// a usual one.
#[test]
fn scrolled_settings_reach_the_cards_edge_and_the_bar_sits_beside_them() {
    for screen in [egui::vec2(640.0, 544.0), egui::vec2(1440.0, 900.0)] {
        let mut h = Harness::new();
        h.screen = screen;
        h.add_tee();
        calm(&mut h);
        let card = h
            .find("Printer and resin details")
            .expect("the printer card");
        // Below the steps' tabs and the search box: the scrolled rows.
        let below = card.bottom() + 60.0;
        let visible = |r: Rect, clip: Rect| {
            r.top() < clip.bottom() - 0.5
                && r.bottom() > clip.top() + 0.5
                && r.left() > card.left() - 1.0
        };
        let mut rows = 0;
        let mut reach = f32::NEG_INFINITY;
        let mut shapes: Vec<(String, Rect, Rect)> = h
            .rounded_rects()
            .into_iter()
            .map(|(r, clip)| ("box".to_string(), r, clip))
            .collect();
        shapes.extend(h.texts());
        for (what, r, clip) in shapes {
            if clip.top() < below || !visible(r, clip) {
                continue;
            }
            rows += 1;
            reach = reach.max(clip.right());
            assert!(
                r.right() <= clip.right() + 0.5,
                "{screen:?}: {what} {r:?} is cut off by {clip:?}"
            );
        }
        assert!(rows > 10, "{screen:?}: only {rows} rows seen");
        assert!(
            reach >= card.right() - 0.5,
            "{screen:?}: the rows are cut at {reach}, short of the card's edge {}",
            card.right()
        );
        // The bar: whatever is drawn right of the card's edge starts at
        // it, in the margin.
        let bar: Vec<Rect> = h
            .filled_rects()
            .into_iter()
            .map(|(r, _)| r)
            .filter(|r| {
                r.top() > below && r.right() > card.right() + 0.5 && r.left() > card.center().x
            })
            .collect();
        for r in &bar {
            assert!(
                r.left() >= card.right() - 0.5,
                "{screen:?}: {r:?} is drawn over the rows (their edge {})",
                card.right()
            );
        }
        if screen.x < 700.0 {
            assert!(!bar.is_empty(), "{screen:?}: no scroll bar");
        }
    }
}

/// The visible tooltips' rectangles.
fn open_tips(h: &Harness) -> Vec<Rect> {
    h.ctx.memory(|m| {
        m.layer_ids()
            .filter(|l| l.order == egui::Order::Tooltip && m.areas().is_visible(l))
            .filter_map(|l| m.area_rect(l.id))
            .collect()
    })
}

/// Whether `c` is `want` at some opacity (as a fade draws it).
fn same_colour(c: egui::Color32, want: egui::Color32) -> bool {
    let o = f32::from(c.a()) / f32::from(want.a());
    let f = want.gamma_multiply(o);
    [
        c.r().abs_diff(f.r()),
        c.g().abs_diff(f.g()),
        c.b().abs_diff(f.b()),
    ]
    .iter()
    .all(|d| *d <= 3)
}

/// A tooltip appears once, in the tip's own look, from its first frame:
/// while it fades in it is never a pop-out's ground that then turns into
/// the tip's (dark, then white, at night). egui fades it in by scaling its
/// colours, which the tips' own look must follow.
#[test]
fn a_tip_appears_in_its_own_look_from_its_first_frame() {
    for dark in [true, false] {
        let mut h = Harness::new();
        // Tests run with Settings › Reduce motion on; tips fade in only
        // with it off, as most people have it.
        h.app.settings.prefs.reduce_motion = false;
        h.mac_dark(dark);
        h.add_tee();
        calm(&mut h);
        // A step tab's tip, always in sight.
        let at = h.find("2  Preview").expect("the Preview tab").center();
        let away = egui::pos2(h.screen.x / 2.0, 4.0);
        h.step(vec![egui::Event::PointerMoved(away)]);
        calm(&mut h);
        assert!(open_tips(&h).is_empty());
        h.step(vec![egui::Event::PointerMoved(at)]);
        let mut frames = 0;
        for _ in 0..120 {
            h.step(Vec::new());
            let tips = open_tips(&h);
            let Some(tip) = tips.first() else {
                assert_eq!(frames, 0, "the tip closed while the pointer rests");
                continue;
            };
            // The tip's ground: the largest shape filled inside it.
            let ground = h
                .filled_rects()
                .into_iter()
                .filter(|(r, _)| tip.expand(1.0).contains_rect(*r))
                .max_by(|a, b| a.0.area().total_cmp(&b.0.area()));
            // Its first frame only measures it (egui draws nothing).
            let Some((r, c)) = ground else {
                assert_eq!(frames, 0, "the tip {tip:?} stopped being drawn");
                continue;
            };
            frames += 1;
            if frames == 1 {
                let look = if dark { "dark" } else { "light" };
                h.picture(&format!("tip-first-frame-{look}"));
            }
            assert!(
                same_colour(c, color::tip_back()),
                "frame {frames} of the tip (dark: {dark}): ground {c:?} {r:?}, not the tip's {:?}",
                color::tip_back()
            );
            if frames == 12 {
                break;
            }
        }
        assert!(frames >= 12, "the tip did not open (dark: {dark})");
    }
}

/// Scroll the panel's rows under `at` by `dy` points (negative: down).
fn wheel(h: &mut Harness, at: egui::Pos2, dy: f32) {
    h.step(vec![
        egui::Event::PointerMoved(at),
        egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, dy),
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Unknown,
            modifiers: egui::Modifiers::NONE,
        },
    ]);
    calm(h);
}

/// The top and bottom of what the panel's scrolled rows draw in sight,
/// and the bottom of the rows' clip.
fn drawn_rows(h: &Harness, card: Rect) -> (f32, f32, f32) {
    let below = card.bottom() + 60.0;
    let (mut top, mut bottom, mut clip_bottom) = (f32::INFINITY, f32::NEG_INFINITY, 0.0f32);
    let mut take = |r: Rect, clip: Rect| {
        if r.left() >= card.left() - 1.0 && clip.top() > below && r.top() < clip.bottom() - 0.5 {
            top = top.min(r.top().max(clip.top()));
            bottom = bottom.max(r.bottom().min(clip.bottom()));
            clip_bottom = clip_bottom.max(clip.bottom());
        }
    };
    for (r, clip) in h.rounded_rects() {
        take(r, clip);
    }
    for (_, r, clip) in h.texts() {
        take(r, clip);
    }
    // A row's own height, not only its ink (a check box's sits in the
    // middle of its row).
    for (_, r) in &h.widgets {
        if r.left() >= card.left() - 1.0 && r.top() > below && r.top() < clip_bottom - 0.5 {
            bottom = bottom.max(r.bottom().min(clip_bottom));
        }
    }
    (top, bottom, clip_bottom)
}

/// The panel and the 3-D view share their bottom edge at every scroll
/// position: scrolled to the very bottom, the last row ends on the view's
/// bottom edge, not above it (the panel looking shorter than the view)
/// nor past it. At the smallest window and a usual one, on each screen.
#[test]
fn scrolled_to_the_bottom_the_rows_end_on_the_views_bottom_edge() {
    use crate::app::Screen;
    for screen in [egui::vec2(640.0, 544.0), egui::vec2(1440.0, 900.0)] {
        for place in ["prepare", "preview", "printer"] {
            let mut h = Harness::new();
            h.screen = screen;
            let id = h.add_tee();
            h.app.click_select(id, false);
            match place {
                "preview" => {
                    h.click("2  Preview");
                    h.settle();
                }
                "printer" => h.app.screen = Screen::Printer,
                _ => {}
            }
            calm(&mut h);
            let card = h
                .find("Printer and resin details")
                .expect("the printer card");
            let view = h.app.view_rect.expect("the 3-D view");
            assert!(
                (card.top() - view.top()).abs() < 0.5,
                "{screen:?} {place}: the panel starts at {}, the view at {}",
                card.top(),
                view.top()
            );
            let at = egui::pos2(card.center().x, view.bottom() - 40.0);
            let before = h.texts();
            for _ in 0..4 {
                wheel(&mut h, at, -20000.0);
            }
            let scrolled = h.texts() != before;
            let (_, bottom, clip_bottom) = drawn_rows(&h, card);
            assert!(
                bottom <= view.bottom() + 0.5,
                "{screen:?} {place}: rows drawn down to {bottom}, past the view's bottom {}",
                view.bottom()
            );
            if !scrolled {
                continue;
            }
            if place == "printer" {
                let look = if screen.x < 700.0 { "small" } else { "usual" };
                h.picture(&format!("bottom-{place}-{look}"));
            }
            assert!(
                (bottom - view.bottom()).abs() < 0.5,
                "{screen:?} {place}: scrolled to the bottom, the rows end at {bottom}, \
                 the view at {} (rows' clip {clip_bottom})",
                view.bottom()
            );
        }
    }
}

/// Open every shut fold in the panel (right of `left`).
fn open_folds(h: &mut Harness, left: f32) {
    let mut tried = std::collections::HashSet::new();
    loop {
        let next = h.app.agent.lock().tree.controls().into_iter().find(|c| {
            c.expanded == Some(false)
                && c.role != egui::accesskit::Role::ComboBox
                && c.rect[0] >= left
                && !tried.contains(&c.id)
        });
        let Some(c) = next else { break };
        tried.insert(c.id);
        h.agent_ok("click", serde_json::json!({"id": c.id}));
        h.settle();
        if tried.len() > 200 {
            break;
        }
    }
}

/// The panel's controls (right of `left`): name, role and rect.
fn panel_controls(h: &Harness, left: f32) -> Vec<(String, String, Rect)> {
    h.app
        .agent
        .lock()
        .tree
        .controls()
        .into_iter()
        .filter(|c| c.rect[0] >= left)
        .map(|c| {
            let r = Rect::from_min_max(
                egui::pos2(c.rect[0], c.rect[1]),
                egui::pos2(c.rect[2], c.rect[3]),
            );
            (c.name.clone(), format!("{:?}", c.role), r)
        })
        .collect()
}

/// What is wrong with the panel's controls: past the rows' edge, or drawn
/// over one another.
fn control_faults(h: &Harness, left: f32, edge: f32) -> Vec<String> {
    let all = panel_controls(h, left);
    let mut out = Vec::new();
    for (name, role, r) in &all {
        if r.right() > edge + 0.5 {
            out.push(format!("past the edge {edge}: {name:?} {role} {r:?}"));
        }
    }
    for (i, a) in all.iter().enumerate() {
        for b in &all[i + 1..] {
            let o = a.2.intersect(b.2);
            if o.width() > 1.0
                && o.height() > 1.0
                && !a.2.contains_rect(b.2)
                && !b.2.contains_rect(a.2)
            {
                out.push(format!("overlap {:?} {:?} / {:?} {:?}", a.0, a.2, b.0, b.2));
            }
        }
    }
    out
}

/// Sets a context's fonts.
type InstallFonts = fn(&egui::Context);

/// The fonts the panel is checked in: the app's own, as the harness
/// starts (the Mac's SF Pro, read where macOS keeps it, else the bundled
/// Archivo), and the bundled Archivo.
fn fonts() -> [(&'static str, InstallFonts); 2] {
    [
        ("system", |_| {}),
        ("archivo", crate::ui_kit::tokens::fonts::install_brand_fonts),
    ]
}

/// The panel's buttons whose words take more than one line, scrolling
/// the panel through, a page at a time (a button out of sight draws no
/// words), then back to its top. (The printer card, above the rows, is a
/// button of three lines of its own.)
fn wrapped_buttons(h: &mut Harness, card: Rect) -> Vec<String> {
    let view = h.app.view_rect.expect("the 3-D view");
    let at = egui::pos2(card.center().x, view.bottom() - 40.0);
    let page = (view.bottom() - card.bottom() - 120.0).max(40.0);
    let flip = |h: &mut Harness, dy: f32| {
        h.step(vec![
            egui::Event::PointerMoved(at),
            egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(0.0, dy),
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Unknown,
                modifiers: egui::Modifiers::NONE,
            },
        ]);
        h.step(Vec::new());
        h.step(Vec::new());
    };
    let mut out = std::collections::BTreeSet::new();
    let mut last = Vec::new();
    for _ in 0..200 {
        let words = h.galleys();
        for (label, role, r) in panel_controls(h, card.left() - 1.0) {
            if role != "Button" || r.top() < card.bottom() {
                continue;
            }
            let wrapped = words.iter().any(|(pos, g, _)| {
                g.rows.len() > 1 && r.expand(0.5).contains_rect(g.rect.translate(pos.to_vec2()))
            });
            if wrapped {
                out.insert(format!("words wrapped: {label:?}"));
            }
        }
        let now = h.texts();
        if now == last {
            break;
        }
        last = now;
        flip(h, -page);
    }
    flip(h, 1.0e6);
    calm(h);
    out.into_iter().collect()
}

/// What is wrong in the panel as it is now, with every fold in it opened:
/// controls past the rows' right edge (the printer card's) or drawn over
/// one another, and buttons whose words wrap. For other tests' panels too.
pub(crate) fn panel_faults(h: &mut Harness) -> Vec<String> {
    calm(h);
    let card = h
        .find("Printer and resin details")
        .expect("the printer card");
    let (left, edge) = (card.left() - 1.0, card.right());
    open_folds(h, left);
    calm(h);
    let mut seen = control_faults(h, left, edge);
    seen.extend(wrapped_buttons(h, card));
    seen
}

/// At the smallest window, where the panel is its narrowest, nothing in
/// the panel runs past the rows' right edge or is drawn over something
/// else, and no button's words wrap onto a second line, with every fold
/// open: on each screen, for each tool's settings, in each font. Rows too
/// wide for the panel stack instead; the panel is as wide as its widest
/// one-line button needs, in the font in use.
#[test]
fn at_the_smallest_window_nothing_in_the_panel_is_cut_off_or_overlaps() {
    use crate::app::{Screen, Tool};
    // Each fault, with where it was seen.
    let mut faults = std::collections::BTreeMap::<String, Vec<String>>::new();
    for (font, install) in fonts() {
        let mut h = Harness::new();
        install(&h.ctx);
        h.screen = egui::vec2(crate::layout::MIN_WINDOW[0], crate::layout::MIN_WINDOW[1]);
        let id = h.add_tee();
        h.app.click_select(id, false);
        let mut places: Vec<(String, Tool, Screen)> =
            vec![("selected".into(), Tool::Select, Screen::Prepare)];
        for tool in [
            Tool::Move,
            Tool::Rotate,
            Tool::Scale,
            Tool::LayFlat,
            Tool::DrainHole,
            Tool::Blocker,
            Tool::AddSupport,
            Tool::RemoveSupport,
            Tool::SelectSupport,
            Tool::PaintSupport,
            Tool::Measure,
            Tool::Mirror,
            Tool::Attach,
            Tool::Stamp,
        ] {
            places.push((format!("{tool:?}"), tool, Screen::Prepare));
        }
        places.push(("preview".into(), Tool::Select, Screen::Preview));
        places.push(("printer".into(), Tool::Select, Screen::Printer));
        for (name, tool, screen) in places {
            h.app.tool = tool;
            if screen == Screen::Preview {
                h.click("2  Preview");
                h.settle();
            } else {
                h.app.screen = screen;
            }
            for f in panel_faults(&mut h) {
                faults.entry(f).or_default().push(format!("{font}, {name}"));
            }
        }
    }
    let list: Vec<String> = faults
        .iter()
        .map(|(f, at)| format!("{f}\n    at {}", at.join("; ")))
        .collect();
    assert!(
        faults.is_empty(),
        "{} faults:\n{}",
        faults.len(),
        list.join("\n")
    );
}

/// The Export step at the smallest window, in the app's own font (the
/// Mac's SF Pro), in its dark and light looks: the main buttons' words
/// each on one line.
#[test]
fn pictures_of_the_export_step_at_the_smallest_window() {
    for dark in [true, false] {
        let mut h = Harness::new();
        h.mac_dark(dark);
        h.screen = egui::vec2(crate::layout::MIN_WINDOW[0], crate::layout::MIN_WINDOW[1]);
        h.add_tee();
        h.click("2  Preview");
        h.settle();
        calm(&mut h);
        // Down to the Export buttons.
        let card = h
            .find("Printer and resin details")
            .expect("the printer card");
        let view = h.app.view_rect.expect("the 3-D view");
        wheel(
            &mut h,
            egui::pos2(card.center().x, view.bottom() - 40.0),
            -250.0,
        );
        let look = if dark { "dark" } else { "light" };
        h.picture(&format!("export-step-smallest-window-{look}"));
    }
}

/// The panel at the smallest window with every fold open, scrolled to the
/// rows that used to run past its edge, in the Mac's dark and light looks.
#[test]
fn pictures_of_the_narrow_panel() {
    use crate::app::Tool;
    for dark in [true, false] {
        let mut h = Harness::new();
        h.mac_dark(dark);
        h.screen = egui::vec2(crate::layout::MIN_WINDOW[0], crate::layout::MIN_WINDOW[1]);
        calm(&mut h);
        let card = h
            .find("Printer and resin details")
            .expect("the printer card");
        let id = h.add_tee();
        h.app.click_select(id, false);
        for (tool, rows) in [
            (
                Tool::Select,
                [
                    "Aggressiveness",
                    "Save as new preset…",
                    "Join points closer than",
                ]
                .as_slice(),
            ),
            (
                Tool::PaintSupport,
                ["Style and tag of each part"].as_slice(),
            ),
        ] {
            h.app.tool = tool;
            calm(&mut h);
            open_folds(&mut h, card.left() - 1.0);
            calm(&mut h);
            for row in rows {
                let at = h
                    .app
                    .agent
                    .lock()
                    .tree
                    .controls()
                    .into_iter()
                    .find(|c| c.name == *row)
                    .map(|c| c.id);
                let Some(at) = at else { continue };
                h.agent_ok("scroll", serde_json::json!({"id": at}));
                calm(&mut h);
                let look = if dark { "dark" } else { "light" };
                let slug: String = row
                    .chars()
                    .filter(char::is_ascii_alphanumeric)
                    .collect::<String>()
                    .to_lowercase();
                h.picture(&format!("narrow-{slug}-{look}"));
            }
        }
    }
}
