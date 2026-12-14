//! Colours by role, light and dark: **every colour the app uses is
//! defined here**, interface and 3-D scene alike, so a rebrand is an edit
//! to this file.
//!
//! Day and night as the Mac's appearance is set (the window follows it
//! live). In both the surfaces are layered, each a step out from what it
//! sits on: the ground (bars, tool strip, under the side panel: Hangar
//! White by day, Coal at night), the 3-D view's rounded panel (white,
//! Black Box), the boxes (white, Raised), then pop-outs (white with a
//! stronger line, Graphite). Black Box
//! (Hangar White at night) marks the default button and where you are:
//! the tab, the step, the tool. A choice inside a box is quieter
//! ([`chosen`]: a light wash with a ring at night). Recorder Orange marks only the one
//! thing to look at now: at most one [attention button](crate::ui_kit::Look::Attention) per screen, and
//! never as text on a light ground.
//!
//! Beside the neutrals sits a small set of hues, as hints that always
//! stand beside a word or a glyph (`docs/colour.md`): four status
//! colours ([`ok`], [`working`], [`warn`] for attention, [`error`] for a
//! problem) and a colour family per kind of icon ([`Tint`](crate::theme::Tint), with three
//! shades each, `docs/icons.md`). Colour lives in small marks (icons,
//! dots, a status word, a card's eyebrow); surfaces and body text stay
//! neutral.
//!

use eframe::egui::Color32;
use std::sync::atomic::{AtomicBool, Ordering};

// ===== Brand inks ===========================================================
// The OffGrid palette, brand v5.0.0 (offgrid-brand
// current/handoff/tokens/tokens.json). Each is named after its token.

/// Recorder Orange, token `color.ember` (v5.0.0): attention only.
const RECORDER_ORANGE: Color32 = Color32::from_rgb(0xFF, 0x51, 0x00);
/// The attention button under the pointer, token `accent-hover` (v5.0.0).
const RECORDER_ORANGE_HOVER: Color32 = Color32::from_rgb(0xFF, 0x6A, 0x26);
/// The attention button pressed, token `accent-active` (v5.0.0).
const RECORDER_ORANGE_PRESSED: Color32 = Color32::from_rgb(0xE0, 0x48, 0x00);
/// Black Box, tokens `color.pitch` and `color.ink` (v5.0.0).
const BLACK_BOX: Color32 = Color32::from_rgb(0x11, 0x11, 0x11);
/// Graphite, token `color.bark` (v5.0.0).
const GRAPHITE: Color32 = Color32::from_rgb(0x2B, 0x2B, 0x2A);
/// Coal, token `color.coal` (v5.0.0).
const COAL: Color32 = Color32::from_rgb(0x0A, 0x0A, 0x0A);
/// Hangar White, tokens `color.bone` and `color.ground` (v5.0.0).
const HANGAR_WHITE: Color32 = Color32::from_rgb(0xF2, 0xEF, 0xEA);
/// Sand, token `color.sand` (v5.0.0).
const SAND: Color32 = Color32::from_rgb(0xC9, 0xC4, 0xBA);
/// Dim, token `color.dim` (v5.0.0): control lines.
const DIM: Color32 = Color32::from_rgb(0x8E, 0x8A, 0x83);
/// Surface, token `color.surface` (v5.0.0).
const SURFACE: Color32 = Color32::from_rgb(0xE7, 0xE3, 0xDB);
/// Raised (white), token `color.raised` (v5.0.0).
const RAISED: Color32 = Color32::from_rgb(0xFF, 0xFF, 0xFF);
/// Ink-2, token `color.ink-2` (v5.0.0).
const INK_2: Color32 = Color32::from_rgb(0x4A, 0x48, 0x44);
/// Ink-3, token `color.ink-3` (v5.0.0): muted words by day.
const INK_3: Color32 = Color32::from_rgb(0x5E, 0x5B, 0x55);
/// Oxide, token `color.destructive` (v5.0.0): faults by day.
const OXIDE: Color32 = Color32::from_rgb(0xA3, 0x22, 0x1A);
/// Oxide as words on dark, token `theme.dark.destructive-text` (v5.0.0).
const OXIDE_ON_DARK: Color32 = Color32::from_rgb(0xE8, 0x57, 0x4C);
/// Raised at night, token `theme.dark.bg-raised` (v5.0.0).
const NIGHT_RAISED: Color32 = Color32::from_rgb(0x1C, 0x1C, 0x1B);
/// Muted words at night, token `theme.dark.fg-muted` (v5.0.0).
const NIGHT_MUTED: Color32 = Color32::from_rgb(0x9A, 0x96, 0x8E);

// ===== Hues beside the neutrals (docs/colour.md) ===========================
// Each has a day value, readable as words on white and Hangar White, and a
// night value, readable on Black Box and Raised at night.

/// Moss, the brand's status green before v5 (`moss`): ready, done, good.
const MOSS: Color32 = Color32::from_rgb(0x6E, 0x9B, 0x6E);
/// Moss as words on a light ground (the old `mossInk`).
const MOSS_INK: Color32 = Color32::from_rgb(0x3E, 0x5F, 0x3E);
/// Moss a step lighter, as words at night (5:1 also on its own card).
const MOSS_NIGHT: Color32 = Color32::from_rgb(0x7A, 0xA8, 0x7A);
/// Lamp Amber, token `color.lamp`: something to check.
const LAMP_AMBER: Color32 = Color32::from_rgb(0xFF, 0xB0, 0x20);
/// Lamp Amber darkened to read as words on a light ground.
const LAMP_INK: Color32 = Color32::from_rgb(0x8A, 0x5A, 0x00);
/// Signal, a calm blue: at work, in progress.
const SIGNAL: Color32 = Color32::from_rgb(0x8C, 0xAB, 0xD6);
/// Signal as words on a light ground.
const SIGNAL_INK: Color32 = Color32::from_rgb(0x3A, 0x64, 0x91);
/// Signal at full strength, for marks in the 3-D view on either ground.
const SIGNAL_BRIGHT: Color32 = Color32::from_rgb(0x55, 0x85, 0xCC);

/// `day` in the light look, `night` in the dark one.
pub(crate) fn pick(day: Color32, night: Color32) -> Color32 {
    if light() { day } else { night }
}

/// An ink as 3-D scene colour (RGBA 0..1).
const fn rgba(c: Color32, a: f32) -> [f32; 4] {
    [
        c.r() as f32 / 255.0,
        c.g() as f32 / 255.0,
        c.b() as f32 / 255.0,
        a,
    ]
}

// ===== Interface ============================================================

/// Recorder Orange (token `accent`): the one thing to look at now, such as
/// the screen's [attention button](crate::ui_kit::Look::Attention) or the tour's highlight. Never a
/// selection, and never text on a light ground.
pub const ACCENT: Color32 = RECORDER_ORANGE;
/// Words on an orange fill (token `on-accent`).
const ON_ACCENT: Color32 = BLACK_BOX;
/// Menu bar, tool bar, status bar, tool strip and the ground under the
/// side panel's boxes and the 3-D view's panel: one step under the view
/// and the boxes, so they read as layers on it (Hangar White by day, Coal
/// at night).
pub fn bar() -> Color32 {
    pick(HANGAR_WHITE, COAL)
}
/// Side panels and windows (token `bg-raised`).
pub fn panel() -> Color32 {
    pick(RAISED, NIGHT_RAISED)
}
/// An idle tool button: none of its own, as a toolbar's ghost buttons.
pub fn header() -> Color32 {
    Color32::TRANSPARENT
}
/// Text fields and other wells: a step over the panel's ground they sit
/// on (white on the Hangar White ground by day, Night Raised on Coal at
/// night), their edge the control line.
pub fn well() -> Color32 {
    pick(RAISED, NIGHT_RAISED)
}
/// A card inside a panel, such as a tip.
pub fn faint() -> Color32 {
    pick(HANGAR_WHITE, BLACK_BOX)
}
/// A quiet button or an unchosen toggle (token `soft`: ink at 6 % by
/// day, light ink at 7 % at night). Every quiet control climbs the same
/// three steps: this at rest, [`button_hover`] under the pointer,
/// [`button_pressed`] while pressed.
pub fn button() -> Color32 {
    pick(
        Color32::from_rgba_unmultiplied(0x11, 0x11, 0x11, 15),
        Color32::from_rgba_unmultiplied(0xF2, 0xEF, 0xEA, 18),
    )
}
/// [`button`] under the pointer (token `soft-strong`: ink at 10 % by day,
/// 11 % at night).
pub fn button_hover() -> Color32 {
    pick(
        Color32::from_rgba_unmultiplied(0x11, 0x11, 0x11, 26),
        Color32::from_rgba_unmultiplied(0xF2, 0xEF, 0xEA, 28),
    )
}
/// [`button`] while pressed: it sinks below its resting fill (ink at 3 %
/// by day, 4 % at night).
pub fn button_pressed() -> Color32 {
    pick(
        Color32::from_rgba_unmultiplied(0x11, 0x11, 0x11, 8),
        Color32::from_rgba_unmultiplied(0xF2, 0xEF, 0xEA, 10),
    )
}
/// A row or a tool under the pointer that has no fill of its own (a menu
/// row, a list row, a tool of the strip): a soft wash, ink at 6 % by day,
/// 8 % at night.
pub fn row_hover() -> Color32 {
    pick(
        Color32::from_rgba_unmultiplied(0x11, 0x11, 0x11, 15),
        Color32::from_rgba_unmultiplied(0xF2, 0xEF, 0xEA, 20),
    )
}
/// The chosen one of a row of choices (Light, Medium, Heavy; a window's
/// tabs), always on its [`track`](crate::theme::track): its fill alone marks it, no ring and
/// no box round it. By day a white segment on the grey track, at night a
/// light wash a clear step over the track (Hangar White at 16 %); quieter
/// than the [`selected`] fill that marks where you are (the tool, the
/// step).
pub fn chosen() -> Color32 {
    pick(
        RAISED,
        Color32::from_rgba_unmultiplied(0xF2, 0xEF, 0xEA, 41),
    )
}
/// Words and icons on [`chosen`].
pub fn on_chosen() -> Color32 {
    text()
}
/// The chosen tool, button or row off a track (an object in the list):
/// a quiet wash a step over the ground, the words in their own ink. At
/// night the same wash as [`chosen`] on a track (Hangar White at 16 %);
/// by day ink at 8 %, as a white segment would not show on the ground.
pub fn selected() -> Color32 {
    pick(
        Color32::from_rgba_unmultiplied(0x11, 0x11, 0x11, 20),
        Color32::from_rgba_unmultiplied(0xF2, 0xEF, 0xEA, 41),
    )
}
/// Words and icons on [`selected`]: the words' own ink.
pub fn on_selected() -> Color32 {
    text()
}
/// 1 pt dividers and the outline of a box (token `hairline-color`; light
/// ink at 8 % at night: enough to see the edge, too faint to draw the
/// eye).
pub fn hairline() -> Color32 {
    pick(
        Color32::from_rgba_unmultiplied(0x11, 0x11, 0x11, 36),
        Color32::from_rgba_unmultiplied(0xF2, 0xEF, 0xEA, 20),
    )
}
/// Outlines of menus, pop-ups and windows (token `hairline-strong`; light
/// ink at 12 % at night).
pub fn hairline_strong() -> Color32 {
    pick(
        Color32::from_rgba_unmultiplied(0x11, 0x11, 0x11, 71),
        Color32::from_rgba_unmultiplied(0xF2, 0xEF, 0xEA, 31),
    )
}
/// A text field's or a quiet control's outline at rest (the words' ink
/// at 16 % by day, 10 % at night): the Dim control line comes on under
/// the pointer, while pressed and while its list is open.
pub fn control_line() -> Color32 {
    pick(
        Color32::from_rgba_unmultiplied(0x11, 0x11, 0x11, 41),
        Color32::from_rgba_unmultiplied(0xF2, 0xEF, 0xEA, 26),
    )
}
/// Pop-outs (menus, lists, tooltips, setting explainers) and windows: one
/// step lighter than the box they open from (Graphite at night).
pub fn popout() -> Color32 {
    pick(RAISED, GRAPHITE)
}
/// Words a step under the main ones, where they explain (the setting
/// explainers' sentences): Sand at night, Ink 2 by day.
pub fn soft_text() -> Color32 {
    pick(INK_2, SAND)
}
/// The value chip over an explainer's picture: Coal at 72%, a Hangar
/// White 14% edge and Hangar White figures, in both looks.
pub fn value_chip() -> (Color32, Color32, Color32) {
    (
        Color32::from_rgba_unmultiplied(0x0A, 0x0A, 0x0A, 184),
        Color32::from_rgba_unmultiplied(0xF2, 0xEF, 0xEA, 36),
        HANGAR_WHITE,
    )
}
/// A tooltip's ground: inverted, the words' own ink (Hangar White at
/// night, Black Box by day), so a tip reads apart from the pop-outs.
pub fn tip_back() -> Color32 {
    pick(BLACK_BOX, HANGAR_WHITE)
}
/// A tooltip's words.
pub fn tip_text() -> Color32 {
    pick(HANGAR_WHITE, BLACK_BOX)
}
/// The key cap in a tooltip: a step into the tip's ground.
pub fn tip_key_back() -> Color32 {
    pick(GRAPHITE, SURFACE)
}
/// The edge of the 3-D view's panel and the ring just outside it: by day
/// the words' ink at 12 % and no ring (the white panel already stands out
/// on the Hangar White ground), at night light ink at 11 % and a dark
/// ring.
pub fn view_edge() -> (Color32, Color32) {
    if light() {
        (
            Color32::from_rgba_unmultiplied(0x11, 0x11, 0x11, 31),
            Color32::TRANSPARENT,
        )
    } else {
        (
            Color32::from_rgba_unmultiplied(0xF2, 0xEF, 0xEA, 28),
            Color32::from_black_alpha(128),
        )
    }
}
/// Ring around the control that has the keyboard (the brand's focus ring
/// is the type colour).
/// Behind the letters a settings search matched: the accent, see-through.
pub fn search_mark() -> Color32 {
    let a = if light() { 70 } else { 110 };
    Color32::from_rgba_unmultiplied(ACCENT.r(), ACCENT.g(), ACCENT.b(), a)
}

pub fn focus() -> Color32 {
    text()
}
/// Words (token `fg`).
pub fn text() -> Color32 {
    pick(BLACK_BOX, HANGAR_WHITE)
}
/// Labels and notes (token `fg-muted`).
pub fn muted() -> Color32 {
    pick(INK_3, NIGHT_MUTED)
}
/// Text drawn over the 3-D view.
pub fn overlay_text() -> Color32 {
    text()
}
/// Behind a reading drawn over the 3-D view (how far a handle is dragged).
pub fn overlay_back() -> Color32 {
    pick(
        Color32::from_rgba_unmultiplied(0xFF, 0xFF, 0xFF, 230),
        Color32::from_rgba_unmultiplied(0x1C, 0x1C, 0x1B, 230),
    )
}
/// Status `ok`, Moss: something went well, a printer is ready.
pub fn ok() -> Color32 {
    pick(MOSS_INK, MOSS_NIGHT)
}
/// Status `working`, Signal: a printer at work, a job in progress.
pub fn working() -> Color32 {
    pick(SIGNAL_INK, SIGNAL)
}
/// Status `attention`, Lamp: something to check before going on.
pub fn warn() -> Color32 {
    pick(LAMP_INK, LAMP_AMBER)
}
/// The mark beside support settings that differ from their preset: Lamp,
/// something to check (the settings are not the preset's any more).
pub fn preset_changed() -> Color32 {
    warn()
}
/// Status `problem`, Oxide: a fault or failure.
pub fn error() -> Color32 {
    pick(OXIDE, OXIDE_ON_DARK)
}

/// The four states a thing can be in, each a colour, an icon and always
/// a word beside them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Ok,
    Working,
    Attention,
    Problem,
}

impl Status {
    #[cfg(test)]
    pub const ALL: [Status; 4] = [Self::Ok, Self::Working, Self::Attention, Self::Problem];

    /// Its colour, for words, icons and dots.
    pub fn color(self) -> Color32 {
        match self {
            Self::Ok => ok(),
            Self::Working => working(),
            Self::Attention => warn(),
            Self::Problem => error(),
        }
    }

    /// Its colour as a soft wash behind a card: faint enough that ink
    /// words on it keep their contrast.
    pub fn wash(self) -> Color32 {
        let c = match self {
            Self::Ok => MOSS,
            Self::Working => SIGNAL_BRIGHT,
            Self::Attention => LAMP_AMBER,
            Self::Problem => OXIDE,
        };
        let a = if light() { 0.08 } else { 0.12 };
        Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), (a * 255.0) as u8)
    }
}

/// Icons of the interface: one colour, a step quieter than the words
/// (Sand at night, Ink 2 by day), so the words lead and the icons help
/// the eye find a tool. Status icons keep their status's colour
/// ([`Status::color`]); the 3-D view's colours (axes, supports,
/// overhangs) are their own.
pub fn icon() -> Color32 {
    soft_text()
}
/// An icon under the pointer: the words' own ink.
pub fn icon_hover() -> Color32 {
    text()
}
/// The icon before a card's title: quieter still, so the title leads, in
/// the labels' muted ink (a step over Dim at night, which is under 4.5:1
/// on a window's Graphite).
pub fn title_icon() -> Color32 {
    muted()
}

/// The layer bar's band for a stretch of layers `layer_height_um`
/// thick: thin layers light, thick ones dark (Sand to Ink-3, which read on both grounds).
pub fn layer_zone(layer_height_um: f64) -> Color32 {
    let t = ((layer_height_um - 25.0) / (150.0 - 25.0)).clamp(0.0, 1.0) as f32;
    SAND.lerp_to_gamma(INK_3, t)
}
/// The printer's screen when printing over USB: dark blocks the light.
pub const PRINTER_SCREEN_DARK: Color32 = Color32::BLACK;
/// Layers on the printer's screen are drawn untinted: every pixel as
/// sliced.
pub const PRINTER_SCREEN_LAYER_TINT: Color32 = Color32::WHITE;
/// The whole printer's screen clear, cleaning the vat.
pub const PRINTER_SCREEN_CLEAR: Color32 = Color32::WHITE;
/// The test image's frame and words on the printer's screen.
pub const PRINTER_SCREEN_TEST: Color32 = Color32::WHITE;

// ===== Over the 3-D view ====================================================
// The brand does not cover a 3-D editor. These keep its rules: faults in
// Oxide, the one active mark (a handle, the measure line) in Recorder
// Orange with a Black Box ring, information (painted areas) in Signal,
// everything else in warm greys.

/// Island markers: unsupported islands are faults.
pub const ISLAND: Color32 = OXIDE_ON_DARK;
/// Measure tool line and points: the tool's one active mark.
pub const MEASURE: Color32 = RECORDER_ORANGE;
/// Handles on a selected support's tip and base, to drag them.
pub const HANDLE: Color32 = RECORDER_ORANGE;
pub const HANDLE_RING: Color32 = BLACK_BOX;
/// The layer bar on the right of the 3-D view (Preview step): the rail
/// of layers still to print, raised as the panels are, and the layers
/// printed up to the shown one, in the labels' ink. Its handle is the
/// one active mark ([`HANDLE`], ringed in [`HANDLE_RING`]).
pub fn layer_rail() -> Color32 {
    panel()
}
pub fn layer_rail_edge() -> Color32 {
    hairline_strong()
}
pub fn layer_printed() -> Color32 {
    muted()
}
/// The view pad in the 3-D view's corner (its X, Y and Z balls): the
/// disc and its edge.
pub fn view_pad() -> Color32 {
    pick(HANGAR_WHITE, NIGHT_RAISED)
}
pub fn view_pad_edge() -> Color32 {
    pick(
        Color32::from_black_alpha(20),
        Color32::from_rgba_unmultiplied(HANGAR_WHITE.r(), HANGAR_WHITE.g(), HANGAR_WHITE.b(), 20),
    )
}
/// The round buttons on the pad's shoulders (Home, Turn around, the
/// lens): fill, edge, and the icon at rest and under the pointer.
pub fn view_chip() -> Color32 {
    pick(RAISED, GRAPHITE)
}
pub fn view_chip_edge() -> Color32 {
    pick(
        Color32::from_black_alpha(36),
        Color32::from_rgba_unmultiplied(HANGAR_WHITE.r(), HANGAR_WHITE.g(), HANGAR_WHITE.b(), 31),
    )
}
pub fn view_chip_ink() -> Color32 {
    pick(INK_2, SAND)
}
pub fn view_chip_ink_hot() -> Color32 {
    text()
}
/// The letter on an axis ball.
pub const AXIS_LETTER: Color32 = BLACK_BOX;
/// The move tool's X, Y and Z arrows: as every 3-D program, red, green
/// and blue, taken from the palette (Oxide on dark, Moss, Signal).
pub const AXES: [Color32; 3] = [OXIDE_ON_DARK, MOSS, SIGNAL_BRIGHT];
/// The grip under the pointer or being dragged: the ink of the ground.
pub fn axis_hot() -> Color32 {
    text()
}
/// A thin edge round the grips, so they show on a model of their colour.
pub fn grip_edge() -> Color32 {
    if light() {
        Color32::from_black_alpha(90)
    } else {
        Color32::from_black_alpha(150)
    }
}

// ===== 3-D scene (RGBA 0..1, as shown on screen) ===========================

/// Viewport background (RGB): white by day, Black Box at night.
pub fn view_bg() -> [f64; 3] {
    let [r, g, b, _] = rgba(pick(RAISED, BLACK_BOX), 1.0);
    [f64::from(r), f64::from(g), f64::from(b)]
}

/// The model in the hover cards' little 3-D pictures: a soft Heather, the
/// tint of the model tools, so the support beside it reads apart at a
/// glance.
pub fn explain_model() -> [f32; 4] {
    rgba(Color32::from_rgb(0x9A, 0x92, 0xD4), 1.0)
}
/// The part an explainer card is about (the bottom layers, a raft's
/// wall): Lamp Amber, so it stands out from the violet model and the
/// grey supports in either look.
pub const EXPLAIN_MARK: [f32; 4] = rgba(LAMP_AMBER, 1.0);
/// The printer's build plate in an explainer card: brushed metal.
pub fn explain_metal() -> [f32; 4] {
    rgba(pick(DIM, Color32::from_rgb(0x6A, 0x67, 0x62)), 1.0)
}
/// The vat's clear film in an explainer card.
pub const EXPLAIN_FILM: [f32; 4] = rgba(SIGNAL_BRIGHT, 0.45);
/// A hole (a drain hole) in an explainer card.
pub const EXPLAIN_HOLE: [f32; 4] = rgba(BLACK_BOX, 1.0);

/// The line round the plate being worked on, when the project has
/// several: Recorder Orange, the one accent.
pub fn live_plate() -> [f32; 4] {
    rgba(RECORDER_ORANGE, 1.0)
}

/// The build plate: Surface by day, Graphite at night.
pub fn plate() -> [f32; 4] {
    rgba(pick(SURFACE, GRAPHITE), 1.0)
}
pub fn plate_grid() -> [f32; 4] {
    if light() {
        rgba(SAND, 1.0)
    } else {
        [0.27, 0.265, 0.255, 1.0]
    }
}
/// A model's shadow on the plate (View > Shadows).
pub fn plate_shadow() -> [f32; 4] {
    if light() {
        [0.80, 0.78, 0.74, 1.0]
    } else {
        rgba(COAL, 1.0)
    }
}
/// Models: a warm mid grey, never near white (lit faces reach at most
/// 97 % of it), apart from the plate, the supports and the out-of-bounds
/// red; blue only when selected ([`model_selected`]). Dim by day;
/// at night a step lighter, halfway from Dim to Sand, to stand off the
/// Graphite plate and the darker supports.
pub fn model() -> [f32; 4] {
    if light() {
        rgba(DIM, 1.0)
    } else {
        rgba(DIM.lerp_to_gamma(SAND, 0.5), 1.0)
    }
}
/// How opaque models are in skeleton view (Space), so supports show through.
pub const SKELETON_ALPHA: f32 = 0.22;
/// Printed material reaching outside the printable volume, and the
/// volume's edges it reaches past: a fault.
pub fn outside() -> [f32; 4] {
    rgba(OXIDE_ON_DARK, 1.0)
}
/// Cavity surface of a hollowed model.
pub const HOLLOW_INNER: [f32; 4] = [0.45, 0.43, 0.40, 1.0];
/// Drain holes and other subtracted objects (translucent): dark, as a hole.
pub const HOLE: [f32; 4] = rgba(GRAPHITE, 0.85);
/// The drain hole picked on its model (Delete removes it): the
/// selection's Royal, translucent as a hole.
pub fn hole_selected() -> [f32; 4] {
    let mut c = support_selected();
    c[3] = 0.85;
    c
}
/// Hollow blockers: balls kept solid (translucent).
pub const BLOCKER: [f32; 4] = rgba(INK_3, 0.5);
/// Supports: Sand by day, lighter than the models they hold; Ink-3 at
/// night, darker than them, so a model stands out among its supports.
pub fn support() -> [f32; 4] {
    rgba(pick(SAND, INK_3), 1.0)
}
/// Rafts: a step below the supports by day, Ink-2 at night.
pub fn raft() -> [f32; 4] {
    if light() {
        [0.71, 0.69, 0.65, 1.0]
    } else {
        rgba(INK_2, 1.0)
    }
}
/// A support coloured by how much the model needs its tip (0–1, see
/// "Colour supports by need"): the supports' own colour for the tips
/// needed least, rising to Lamp Amber for those needed most, as colour
/// rises with what matters (`docs/colour.md`). Never the selection's
/// blue, nor Oxide, the colour of a fault.
pub fn support_need(need: f64) -> [f32; 4] {
    let [r, g, b, a] = support();
    let [lr, lg, lb, _] = rgba(LAMP_AMBER, 1.0);
    let t = need.clamp(0.0, 1.0) as f32;
    [r + (lr - r) * t, g + (lg - g) * t, b + (lb - b) * t, a]
}
/// [`support_need`] as a panel ink, for the legend beside it.
pub fn support_need_ink(need: f64) -> Color32 {
    let [r, g, b, _] = support_need(need);
    Color32::from_rgb(
        (r * 255.0).round() as u8,
        (g * 255.0).round() as u8,
        (b * 255.0).round() as u8,
    )
}
/// Support found passing through a model: a fault.
pub const SUPPORT_INSIDE: [f32; 4] = rgba(OXIDE_ON_DARK, 1.0);
/// Cut plane preview (translucent): the one thing to look at while cutting.
pub const CUT_PLANE: [f32; 4] = rgba(RECORDER_ORANGE, 0.35);
/// Area painted for supports: Signal, the view's information colour, so it
/// stays apart from the overhang tint (Oxide) shown on the same faces.
pub const PAINT: [f32; 4] = rgba(SIGNAL_BRIGHT, 1.0);
/// The support grid on the plate (the points supports snap to): Signal,
/// the view's information colour, apart from the plate's own grid.
pub fn support_grid() -> [f32; 4] {
    rgba(SIGNAL_BRIGHT, 1.0)
}
/// Edges of a simplified model in its preview.
pub const WIREFRAME: [f32; 4] = rgba(GRAPHITE, 1.0);
/// The bank card shown beside the models for scale.
pub const SCALE_CARD: [f32; 4] = rgba(INK_3, 1.0);
/// Print simulator: build plate, screen, printer body, resin and vat walls
/// (the plate, resin and vat see-through, so the part shows inside; the
/// lid's orange tint is the UV-blocking cover's).
pub const SIM_PLATE: [f32; 4] = rgba(SAND, 0.30);
pub const SIM_SCREEN: [f32; 4] = rgba(COAL, 1.0);
pub const SIM_BODY: [f32; 4] = rgba(GRAPHITE, 1.0);
pub const SIM_RESIN: [f32; 4] = rgba(BLACK_BOX, 0.35);
pub const SIM_VAT: [f32; 4] = rgba(RECORDER_ORANGE, 0.22);
/// Overhang tint (RGB) and how strongly it is mixed in (A): a fault.
pub const OVERHANG: [f32; 4] = rgba(OXIDE_ON_DARK, 0.55);
/// A layer's printed pixels drawn in the 3-D view: the active layer.
pub const LAYER_PIXELS: [f32; 4] = rgba(RECORDER_ORANGE, 1.0);

// ===== Selection (docs/colour.md) =========================================
// What is chosen is blue, in the 3-D view and in the panels alike: the
// one hue nothing else in the view uses for a whole part. Models and
// supports stay warm greys until chosen; out of bounds is red (Oxide),
// a support's handles orange, the support tools' icons green (Moss).
// Two blues, so a chosen support still shows against a chosen model:
// Azure (light, toward cyan) for models, Royal (deep, a little
// violet) for supports. Values for the 3-D view are as the renderer takes
// them; lit, a face shows about 80 % of them, the panel ink
// ([`support_selected_ink`]).

/// A selected model in the 3-D view: Azure.
pub fn model_selected() -> [f32; 4] {
    rgba(
        pick(
            Color32::from_rgb(0x55, 0xC2, 0xFF),
            Color32::from_rgb(0x66, 0xCC, 0xFF),
        ),
        1.0,
    )
}
/// Selected supports in the 3-D view: Royal.
pub fn support_selected() -> [f32; 4] {
    rgba(
        pick(
            Color32::from_rgb(0x2E, 0x50, 0xFF),
            Color32::from_rgb(0x40, 0x6C, 0xFF),
        ),
        1.0,
    )
}
/// The support under the pointer while selecting or removing supports:
/// Sand washed with Royal, a pale blue that stands off plain supports in
/// both looks and off the deep blue of selected ones.
pub fn support_hover() -> [f32; 4] {
    let [r, g, b, a] = rgba(SAND, 1.0);
    let [sr, sg, sb, _] = support_selected();
    let t = 0.4;
    [r + (sr - r) * t, g + (sg - g) * t, b + (sb - b) * t, a]
}
/// Royal as a lit face of a selected support shows it: the mark beside
/// the count of selected supports.
pub fn support_selected_ink() -> Color32 {
    pick(
        Color32::from_rgb(0x25, 0x40, 0xCC),
        Color32::from_rgb(0x33, 0x56, 0xCC),
    )
}

/// Selected text, the chosen line of a list and the done part of a
/// progress bar (fill, words): Sand with Black Box words by day, as the
/// brand selects text. At night Ink-3 with Hangar White words: a progress
/// bar's words also lie on its dark well, where Black Box would vanish.
pub fn text_selection() -> (Color32, Color32) {
    (pick(SAND, INK_3), pick(BLACK_BOX, HANGAR_WHITE))
}

/// A secondary button's or field's line under the pointer, pressed and
/// while its list is open: Dim, in both looks.
pub fn control_line_hot() -> Color32 {
    DIM
}

/// The orange of the screen's one attention button: rest, hover and
/// pressed fills, and the words on them.
pub fn attention_look() -> ([Color32; 3], Color32) {
    (
        [
            RECORDER_ORANGE,
            RECORDER_ORANGE_HOVER,
            RECORDER_ORANGE_PRESSED,
        ],
        ON_ACCENT,
    )
}

/// Token action-bg, action-hover and action-active, and the ink on them.
pub fn action_look() -> ([Color32; 3], Color32) {
    let fills = [
        pick(BLACK_BOX, HANGAR_WHITE),
        pick(GRAPHITE, RAISED),
        pick(COAL, SAND),
    ];
    (fills, pick(HANGAR_WHITE, BLACK_BOX))
}

/// Behind a sheet that waits for an answer (the first-run setup): the
/// window darkened, Black Box at 35 % by day, black at 55 % at night.
pub fn scrim() -> Color32 {
    pick(
        Color32::from_rgba_unmultiplied(0x11, 0x11, 0x11, 89),
        Color32::from_black_alpha(140),
    )
}

/// A list's row under the pointer (the Objects list): a soft wash, ink 4%
/// by day, Hangar White 5% at night.
pub fn list_hover() -> Color32 {
    pick(
        Color32::from_rgba_unmultiplied(0x11, 0x11, 0x11, 10),
        Color32::from_rgba_unmultiplied(0xF2, 0xEF, 0xEA, 13),
    )
}

/// The track under a row of choices: a soft wash (ink 6% by day, Hangar
/// White 6% at night), radius [`radius::CONTROL`], [`TRACK_PAD`] round
/// the choices.
pub fn track() -> Color32 {
    pick(
        Color32::from_rgba_unmultiplied(0x11, 0x11, 0x11, 15),
        Color32::from_rgba_unmultiplied(0xF2, 0xEF, 0xEA, 15),
    )
}

/// The done part of a progress bar: a light Signal by day, a deep one at
/// night, under the bar's words in ink.
pub fn progress_fill() -> Color32 {
    pick(
        Color32::from_rgb(0xC6, 0xD6, 0xEB),
        Color32::from_rgb(0x2E, 0x48, 0x66),
    )
}

// ===== Light and dark =======================================================

#[cfg(not(test))]
static LIGHT: AtomicBool = AtomicBool::new(true);

// Tests run side by side on their own threads, each with its own window;
// one test's look must not leak into another's pictures.
#[cfg(test)]
thread_local! {
    static LIGHT: AtomicBool = const { AtomicBool::new(true) };
}

/// Use the light look (true) or the dark one; [`apply`](crate::theme::apply) then restyles the
/// window.
pub(crate) fn set_light(on: bool) {
    #[cfg(not(test))]
    LIGHT.store(on, Ordering::Relaxed);
    #[cfg(test)]
    LIGHT.with(|l| l.store(on, Ordering::Relaxed));
}

/// The light look is in use.
pub fn light() -> bool {
    #[cfg(not(test))]
    return LIGHT.load(Ordering::Relaxed);
    #[cfg(test)]
    LIGHT.with(|l| l.load(Ordering::Relaxed))
}
