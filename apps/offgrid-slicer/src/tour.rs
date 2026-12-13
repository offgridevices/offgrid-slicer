//! Guided tour ("Show me around"): four cards, from the first-run setup's
//! last step and from Help, that point at the parts of the window a print
//! is made with. The window dims, with a rounded opening round the part a
//! card is about and a thin orange outline on it; the card sits beside
//! that part with a pointer to it, inside the window. Every part it points
//! at is always there, even on an empty plate.

use crate::i18n::tr;
use eframe::egui::{self, Color32};

use crate::app::{App, Screen};
use crate::theme;
use crate::ui_kit::tokens::color;
use crate::ui_kit::tokens::radius;
use crate::ui_kit::tokens::text;
use crate::ui_kit::{Button, Look, Surface, Text};

/// Where a card points.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Target {
    /// The Import and Library buttons.
    Import,
    /// The tools in the strip left of the 3-D view.
    Tools,
    /// The printer and resin chip at the top of the side panel.
    Printer,
    /// The Prepare and Preview steps.
    Steps,
}

struct Step {
    title: &'static str,
    text: &'static str,
    /// The step of the work the card is about, shown while it is up.
    screen: Option<Screen>,
    target: Target,
}

/// The printer and resin are chosen in the first-run setup, so the tour
/// starts at the models.
const STEPS: &[Step] = &[
    Step {
        title: "Bring in models",
        text: "Import STL, OBJ or 3MF files, or drop them on the window. \
               Library shows a folder of your own models.",
        screen: None,
        target: Target::Import,
    },
    Step {
        title: "Place them",
        text: "Move, turn, scale and mirror with these tools. Hover a tool \
               for its name and key; drag in the view to look around.",
        screen: Some(Screen::Prepare),
        target: Target::Tools,
    },
    Step {
        title: "Your printer",
        text: "The printer and resin you print with, and whether the \
               printer is connected. Click it to change them or send a print.",
        screen: None,
        target: Target::Printer,
    },
    Step {
        title: "Prepare, then Preview",
        text: "Prepare places and supports the models: press P to turn, \
               support, arrange and slice everything at once. Preview shows \
               the layers; send or save the print from there.",
        screen: None,
        target: Target::Steps,
    },
];

/// The card's width inside its margins.
const CARD_W: f32 = 320.0;
/// Room between the outline and what it outlines.
const PAD: f32 = 6.0;
/// The opening's corners.
const HOLE_RADIUS: f32 = 12.0;
/// Between the opening and the card (the pointer sits in it).
const GAP: f32 = 16.0;
/// How far the pointer stands out of the card, and half its base.
const POINTER: f32 = 8.0;
/// The least room kept between the card and the window's edge.
const EDGE: f32 = 8.0;

#[derive(Default)]
pub struct Tour {
    /// The card showing, while the tour runs.
    pub step: Option<usize>,
    /// Where the left strip drew Import and Library, and its tools.
    pub import_rect: Option<egui::Rect>,
    pub tools_rect: Option<egui::Rect>,
    /// Where the side panel drew the printer chip and the steps.
    pub chip_rect: Option<egui::Rect>,
    pub steps_rect: Option<egui::Rect>,
    /// The card's size last frame, to place it before it is drawn.
    card_size: Option<egui::Vec2>,
}

pub fn start(app: &mut App) {
    // Every part the cards point at is in the side panels.
    app.hide_panels = false;
    crate::sidebar::set_open(app, true);
    app.tour.card_size = None;
    go(app, 0);
}

/// Whether the tour is showing (the app's shortcuts wait meanwhile).
pub fn showing(app: &App) -> bool {
    app.tour.step.is_some()
}

/// The tour for agents (`get_state`'s `tour`).
pub fn state(app: &App) -> Option<serde_json::Value> {
    let i = app.tour.step?;
    let s = &STEPS[i.min(STEPS.len() - 1)];
    Some(serde_json::json!({
        "card": i + 1,
        "of": STEPS.len(),
        "title": s.title,
        "text": s.text,
    }))
}

fn go(app: &mut App, i: usize) {
    app.tour.step = Some(i);
    if let Some(s) = STEPS[i].screen {
        app.screen = s;
    }
}

fn finish(app: &mut App) {
    app.tour.step = None;
    if !app.settings.prefs.tour_seen {
        app.settings.prefs.tour_seen = true;
        app.settings.mark_prefs();
    }
}

fn target_rect(app: &App, t: Target) -> Option<egui::Rect> {
    match t {
        Target::Import => app.tour.import_rect,
        Target::Tools => app.tour.tools_rect,
        Target::Printer => app.tour.chip_rect,
        Target::Steps => app.tour.steps_rect,
    }
}

/// Which side of the opening the card is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Side {
    Right,
    Left,
    Below,
}

/// Where the card goes beside `hole`: right of it if it fits, else left,
/// else below, always inside `screen`.
fn place(hole: egui::Rect, size: egui::Vec2, screen: egui::Rect) -> (egui::Rect, Side) {
    let inside = screen.shrink(EDGE);
    let (side, min) = if inside.right() - hole.right() >= size.x + GAP {
        (
            Side::Right,
            egui::pos2(hole.right() + GAP, hole.center().y - size.y / 2.0),
        )
    } else if hole.left() - inside.left() >= size.x + GAP {
        (
            Side::Left,
            egui::pos2(hole.left() - GAP - size.x, hole.center().y - size.y / 2.0),
        )
    } else {
        (
            Side::Below,
            egui::pos2(hole.center().x - size.x / 2.0, hole.bottom() + GAP),
        )
    };
    let x = min
        .x
        .clamp(inside.left(), (inside.right() - size.x).max(inside.left()));
    let y = min
        .y
        .clamp(inside.top(), (inside.bottom() - size.y).max(inside.top()));
    (egui::Rect::from_min_size(egui::pos2(x, y), size), side)
}

/// The window darkened round `hole`, a rounded opening. One mesh, so the
/// pieces meet without seams.
fn scrim(screen: egui::Rect, hole: Option<egui::Rect>, color: Color32) -> egui::Mesh {
    let mut mesh = egui::Mesh::default();
    let Some(h) = hole else {
        mesh.add_colored_rect(screen, color);
        return mesh;
    };
    let h = h.intersect(screen);
    let r = HOLE_RADIUS.min(h.width() / 2.0).min(h.height() / 2.0);
    let rect = |a: egui::Pos2, b: egui::Pos2| egui::Rect::from_two_pos(a, b);
    for piece in [
        rect(screen.left_top(), egui::pos2(screen.right(), h.top())),
        rect(egui::pos2(screen.left(), h.bottom()), screen.right_bottom()),
        rect(
            egui::pos2(screen.left(), h.top()),
            egui::pos2(h.left(), h.bottom()),
        ),
        rect(
            egui::pos2(h.right(), h.top()),
            egui::pos2(screen.right(), h.bottom()),
        ),
    ] {
        if piece.is_positive() {
            mesh.add_colored_rect(piece, color);
        }
    }
    // Each corner of the opening: the square there less its quarter circle.
    const ARC: usize = 8;
    for (sx, sy) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
        let corner = egui::pos2(
            if sx < 0.0 { h.left() } else { h.right() },
            if sy < 0.0 { h.top() } else { h.bottom() },
        );
        let centre = corner - egui::vec2(sx * r, sy * r);
        let at = |t: f32| {
            let a = t * std::f32::consts::FRAC_PI_2;
            centre + egui::vec2(sx * r * a.sin(), sy * r * a.cos())
        };
        let base = mesh.vertices.len() as u32;
        mesh.colored_vertex(corner, color);
        for k in 0..=ARC {
            mesh.colored_vertex(at(k as f32 / ARC as f32), color);
        }
        for k in 0..ARC as u32 {
            mesh.add_triangle(base, base + 1 + k, base + 2 + k);
        }
    }
    mesh
}

/// What a button or key asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Act {
    Go(usize),
    Finish,
}

/// Draw the current card, its opening and its outline.
pub fn show(app: &mut App, ctx: &egui::Context) {
    let Some(i) = app.tour.step else { return };
    let i = i.min(STEPS.len() - 1);
    let step = &STEPS[i];
    let last = i + 1 == STEPS.len();
    let next = if last { Act::Finish } else { Act::Go(i + 1) };
    let mut act = None;
    // Keys: → and Enter go on, ← goes back, Escape ends the tour.
    // Enter presses a button the keyboard is on rather than Next.
    let focused = ctx.memory(|m| m.focused().is_some());
    if !egui::Popup::is_any_open(ctx) {
        ctx.input(|inp| {
            if inp.key_pressed(egui::Key::Escape) {
                act = Some(Act::Finish);
            } else if inp.key_pressed(egui::Key::ArrowRight)
                || (inp.key_pressed(egui::Key::Enter) && !focused)
            {
                act = Some(next);
            } else if inp.key_pressed(egui::Key::ArrowLeft) && i > 0 {
                act = Some(Act::Go(i - 1));
            }
        });
    }
    let screen = ctx.content_rect();
    let hole = target_rect(app, step.target)
        .map(|r| r.expand(PAD))
        .filter(|r| r.intersects(screen));
    // The dimmed window takes the clicks, so only the card answers.
    egui::Area::new(egui::Id::unique("tour backdrop"))
        .order(egui::Order::Foreground)
        .fixed_pos(screen.min)
        .interactable(true)
        .show(ctx, |ui| {
            ui.allocate_rect(screen, egui::Sense::click_and_drag());
            let p = ui.painter();
            p.add(scrim(screen, hole, color::scrim()));
            if let Some(h) = hole {
                p.rect_stroke(
                    h,
                    HOLE_RADIUS,
                    egui::Stroke::new(2.0, color::ACCENT),
                    egui::StrokeKind::Middle,
                );
            }
        });
    let size = app
        .tour
        .card_size
        .unwrap_or(egui::vec2(CARD_W + 40.0, 220.0));
    let (at, side) = match hole {
        Some(h) => {
            let (r, side) = place(h, size, screen);
            (r, Some(side))
        }
        None => (egui::Rect::from_center_size(screen.center(), size), None),
    };
    let card = egui::Area::new(egui::Id::unique("tour card"))
        .order(egui::Order::Foreground)
        .fixed_pos(at.min)
        .accessible_name(tr("Show me around"))
        .role(egui::accesskit::Role::Window)
        .show(ctx, |ui| {
            Surface::sheet()
                .inner_margin(egui::Margin::symmetric(20, 16))
                .show(ui, |ui| {
                    ui.set_width(CARD_W);
                    ui.spacing_mut().item_spacing.y = 8.0;
                    ui.horizontal(|ui| {
                        ui.label(Text::eyebrow(&crate::i18n::trf(
                            "Show me around · {} of {}",
                            &[&(i + 1), &STEPS.len()],
                        )));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            theme::step_dots(ui, i, STEPS.len());
                        });
                    });
                    ui.label(
                        Text::body(tr(step.title))
                            .family(text::semibold())
                            .size(16.0),
                    );
                    ui.label(Text::soft(tr(step.text)));
                    ui.add_space(2.0);
                    ui.horizontal(|ui| {
                        if Button::new("Skip the tour")
                            .look(Look::Ghost)
                            .tall()
                            .show(ui)
                            .clicked()
                        {
                            act = Some(Act::Finish);
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let word = if last { "Done" } else { "Next" };
                            if Button::new(word).primary().tall().show(ui).clicked() {
                                act = Some(next);
                            }
                            if i > 0
                                && Button::new("Back")
                                    .look(Look::Ghost)
                                    .tall()
                                    .show(ui)
                                    .clicked()
                            {
                                act = Some(Act::Go(i - 1));
                            }
                        });
                    });
                    ui.label(Text::eyebrow("Arrow keys to move · Esc to close"));
                });
        });
    let drawn = card.response.rect;
    ctx.move_to_top(card.response.layer_id);
    if app.tour.card_size != Some(drawn.size()) {
        app.tour.card_size = Some(drawn.size());
        ctx.request_repaint();
    }
    if let (Some(h), Some(side)) = (hole, side) {
        pointer(ctx, card.response.layer_id, drawn, h, side);
    }
    match act {
        Some(Act::Go(n)) => go(app, n),
        Some(Act::Finish) => finish(app),
        None => {}
    }
}

/// The small triangle on the card's edge that points at the opening.
fn pointer(
    ctx: &egui::Context,
    layer: egui::LayerId,
    card: egui::Rect,
    hole: egui::Rect,
    side: Side,
) {
    let inset = radius::CARD as f32 + POINTER;
    let (tip, a, b) = match side {
        Side::Right | Side::Left => {
            let y = hole.center().y.clamp(
                card.top() + inset,
                (card.bottom() - inset).max(card.top() + inset),
            );
            let (edge, dx) = if side == Side::Right {
                (card.left(), -POINTER)
            } else {
                (card.right(), POINTER)
            };
            // The base sits a pixel inside the card, over its outline.
            let base = edge - dx.signum();
            (
                egui::pos2(edge + dx, y),
                egui::pos2(base, y - POINTER),
                egui::pos2(base, y + POINTER),
            )
        }
        Side::Below => {
            let x = hole.center().x.clamp(
                card.left() + inset,
                (card.right() - inset).max(card.left() + inset),
            );
            let base = card.top() + 1.0;
            (
                egui::pos2(x, card.top() - POINTER),
                egui::pos2(x - POINTER, base),
                egui::pos2(x + POINTER, base),
            )
        }
    };
    let p = ctx.layer_painter(layer);
    p.add(egui::Shape::convex_polygon(
        vec![a, tip, b],
        color::popout(),
        egui::Stroke::NONE,
    ));
    let edge = egui::Stroke::new(1.0, theme::sheet_edge());
    p.line_segment([a, tip], edge);
    p.line_segment([tip, b], edge);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn four_cards_with_words() {
        assert_eq!(STEPS.len(), 4);
        for s in STEPS {
            assert!(!s.title.is_empty() && s.text.len() > 20);
        }
    }

    /// The card goes right of a part on the left edge, left of a part on
    /// the right edge, and stays inside the window either way.
    #[test]
    fn the_card_sits_beside_its_part_inside_the_window() {
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1440.0, 900.0));
        let size = egui::vec2(360.0, 220.0);
        let strip = egui::Rect::from_min_max(egui::pos2(2.0, 80.0), egui::pos2(54.0, 176.0));
        let (r, side) = place(strip, size, screen);
        assert_eq!(side, Side::Right);
        assert!(r.left() >= strip.right() + GAP - 0.5 && screen.contains_rect(r));
        let chip = egui::Rect::from_min_max(egui::pos2(1082.0, 38.0), egui::pos2(1434.0, 130.0));
        let (r, side) = place(chip, size, screen);
        assert_eq!(side, Side::Left);
        assert!(r.right() <= chip.left() - GAP + 0.5 && screen.shrink(EDGE).contains_rect(r));
        // A part at the very top: the card is pushed down into the window.
        assert!(r.top() >= EDGE);
        // Too narrow for either side: below it, still inside.
        let narrow = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(500.0, 900.0));
        let mid = egui::Rect::from_min_max(egui::pos2(100.0, 40.0), egui::pos2(400.0, 80.0));
        let (r, side) = place(mid, size, narrow);
        assert_eq!(side, Side::Below);
        assert!(narrow.shrink(EDGE).contains_rect(r));
    }

    /// The dimmed window leaves the opening clear: its triangles cover
    /// the corners outside the rounded opening but not its middle.
    #[test]
    fn the_backdrop_has_a_rounded_opening() {
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400.0, 300.0));
        let hole = egui::Rect::from_min_max(egui::pos2(100.0, 100.0), egui::pos2(200.0, 160.0));
        let mesh = scrim(screen, Some(hole), Color32::BLACK);
        let covered = |p: egui::Pos2| {
            mesh.indices.chunks(3).any(|t| {
                let [a, b, c] = [0, 1, 2].map(|k| mesh.vertices[t[k] as usize].pos);
                let s = |p1: egui::Pos2, p2: egui::Pos2| {
                    (p.x - p2.x) * (p1.y - p2.y) - (p1.x - p2.x) * (p.y - p2.y)
                };
                let (d1, d2, d3) = (s(a, b), s(b, c), s(c, a));
                let neg = d1 < 0.0 || d2 < 0.0 || d3 < 0.0;
                let pos = d1 > 0.0 || d2 > 0.0 || d3 > 0.0;
                !(neg && pos)
            })
        };
        assert!(covered(egui::pos2(10.0, 10.0)), "outside is dimmed");
        assert!(!covered(egui::pos2(150.0, 130.0)), "the middle is clear");
        assert!(
            covered(egui::pos2(100.5, 100.5)),
            "the very corner is dimmed"
        );
        assert!(!covered(egui::pos2(106.0, 130.0)), "the side is clear");
    }
}
