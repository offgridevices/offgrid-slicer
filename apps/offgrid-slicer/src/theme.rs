//! The OffGrid brand look (brand v5.0.0, the product register) and the
//! app's layout grammar. The design tokens (colours, type, spacing,
//! radii, sizes, motion) live in [`crate::ui_kit::tokens`]; this module
//! re-exports them while the components move into [`crate::ui_kit`].
//!
//! # Layout grammar (every panel, window and menu)
//! - A side panel's content sits [`VIEW_INSET`] in from its edges, and
//!   [`PANEL_MARGIN`] on the right, the scroll bar's lane ([`panel_frame`]).
//! - [`section`]: a hairline, the title in semibold under it, then the
//!   body; sections end [`SECTION_GAP`] apart. [`fold`] is a section that
//!   folds away, with its arrow before the title.
//! - [`row`] and [`field`]: the label at the left in muted ink, the value
//!   or control flush with the panel's right edge; each row at least
//!   [`ROW_H`] tall, rows `item_spacing.y` (6) apart. Controls in a
//!   [`field`] are [`VALUE_W`] wide, so a panel's fields form one column.
//!   Words, labels and numbers share one typeface (SF Pro on a Mac, see
//!   [`crate::ui_kit::tokens::fonts`]). Its figures are not all one width
//!   as egui draws them, so numbers that stand in a column are
//!   right-aligned: their last digits line up.
//! - [`form`]: windows (settings, dialogs) use a two-column grid, labels
//!   at least [`LABEL_W`] wide, controls after them, rows [`ROW_H`] tall.
//! - Buttons ([`Button`](crate::ui_kit::Button)): a quiet button hugs
//!   its words and is [`ROW_H`] tall. A panel's main buttons (primary or
//!   attention, `.wide()`) fill the width, are [`MAIN_H`] tall, stack 6
//!   apart and end the panel.
//! - Choices: a row of [`toggle`]s; the chosen one is [`chosen`].
//! - Corners ([`radius`]): controls 10, cards and windows 14, inside a
//!   card 8, checkboxes 4, keys 5, chips round. Lines are 1 pt hairlines;
//!   nothing casts a blurred shadow (the 3-D view's panel has a 1 pt dark
//!   ring, which is a hairline). A box's title has no line under it.
//! - Words are not selectable and show the arrow: only fields take text.

use crate::i18n::tr;
use crate::ui_kit::{StatusDot, Surface, Text};
use eframe::egui::{self, Color32, Stroke};

use crate::ui_kit::tokens::color::*;
use crate::ui_kit::tokens::motion;
use crate::ui_kit::tokens::radius;
use crate::ui_kit::tokens::size::*;
use crate::ui_kit::tokens::space::{self, SECTION_GAP};
use crate::ui_kit::tokens::text::*;

/// Colour the window as the Mac is set, light or dark, and switch when
/// the Mac does (light when the Mac does not say).
pub fn follow(ctx: &egui::Context) {
    show(ctx, ctx.system_theme() != Some(egui::Theme::Dark));
}

/// Use the light look (`true`) or the dark one, restyling the window when
/// it changes.
fn show(ctx: &egui::Context, on: bool) {
    set_light(on);
    if ctx.global_style().visuals.dark_mode == on {
        apply(ctx);
    }
}

/// Tests: colour `ctx` in the light or the dark look without a Mac.
#[cfg(test)]
pub fn show_look(ctx: &egui::Context, on: bool) {
    show(ctx, on);
}

// ===== Type =================================================================

/// Set the window up in the brand: its fonts, colours and spacing, and
/// the keyboard following.
pub fn install(ctx: &egui::Context) {
    crate::ui_kit::tokens::fonts::install(ctx);
    motion::read_mac_motion(ctx);
    // Folds, menus, tooltips and windows fade in over the swap time.
    ctx.all_styles_mut(|s| s.animation_time = motion::SWAP);
    // The window keeps the Mac's own appearance: egui would otherwise pin
    // it to the look [`apply`] chose, and a Mac window pinned light or
    // dark no longer hears the Mac switch, so [`follow`] would never see
    // the change (the title bar follows the Mac as the look does).
    ctx.options_mut(|o| o.sync_window_theme = false);
    apply(ctx);
    ctx.add_widget_theme(crate::ui_kit::ButtonType);
    follow_focus(ctx);
    crate::ui_kit::Tooltip::install(ctx);
}

pub fn apply(ctx: &egui::Context) {
    use egui::{CornerRadius, FontFamily, FontId, TextStyle};
    let on = light();
    let mut v = if on {
        egui::Visuals::light()
    } else {
        egui::Visuals::dark()
    };
    let control = CornerRadius::same(radius::CONTROL);
    let line = |c| Stroke::new(1.0, c);
    v.panel_fill = panel();
    v.window_fill = popout();
    v.window_stroke = line(hairline_strong());
    v.window_corner_radius = CornerRadius::same(radius::CARD);
    v.menu_corner_radius = CornerRadius::same(radius::CARD);
    v.window_shadow = egui::Shadow::NONE;
    v.popup_shadow = egui::Shadow::NONE;
    v.extreme_bg_color = well();
    v.text_edit_bg_color = Some(well());
    v.faint_bg_color = faint();
    v.weak_text_color = Some(muted());
    v.warn_fg_color = warn();
    v.error_fg_color = error();
    v.hyperlink_color = text();
    // Dimmed, still legible: at 0.4 a disabled control all but vanished
    // on the night panel.
    v.disabled_alpha = 0.5;
    let (selection, on_selection) = text_selection();
    v.selection.bg_fill = selection;
    v.selection.stroke = line(on_selection);
    v.text_cursor.stroke = Stroke::new(2.0, text());
    let w = &mut v.widgets;
    w.noninteractive.bg_fill = panel();
    w.noninteractive.weak_bg_fill = panel();
    w.noninteractive.bg_stroke = line(hairline());
    w.noninteractive.fg_stroke = line(text());
    w.noninteractive.corner_radius = control;
    // Secondary buttons and fields, in both looks: the quiet fills' three
    // steps (rest, hover, pressed) on a faint line, which turns Dim under
    // the pointer, pressed and while a list is open; fields keep their
    // well throughout.
    let fills = [button(), button_hover(), button_pressed(), button_hover()];
    let hot = control_line_hot();
    let strokes = [control_line(), hot, hot, hot];
    for (k, wv) in [&mut w.inactive, &mut w.hovered, &mut w.active, &mut w.open]
        .into_iter()
        .enumerate()
    {
        wv.weak_bg_fill = fills[k];
        wv.bg_fill = well();
        wv.bg_stroke = line(strokes[k]);
        wv.fg_stroke = line(text());
        wv.corner_radius = control;
        wv.expansion = 0.0;
    }
    ctx.set_theme(if on {
        egui::Theme::Light
    } else {
        egui::Theme::Dark
    });
    ctx.all_styles_mut(|s| {
        s.visuals = v.clone();
        let sp = &mut s.spacing;
        // Rows ROW_H tall, a step of the spacing scale apart.
        sp.item_spacing = egui::vec2(space::S, space::XS);
        sp.button_padding = egui::vec2(10.0, 4.0);
        sp.interact_size.y = ROW_H;
        // Drop-down lists show a dozen rows before they scroll.
        sp.combo_height = 12.0 * (ROW_H + 6.0);
        // Scroll bars take their own room beside a panel's rows, so
        // values aligned right are never hidden under a floating bar.
        sp.scroll = egui::style::ScrollStyle::solid();
        sp.icon_width = 16.0;
        sp.icon_width_inner = 9.0;
        sp.window_margin = egui::Margin::same(radius::CARD as i8);
        // Tooltips and pop-up cards (menus set their own, see `menus`).
        sp.menu_margin = egui::Margin::same(10);
        // The pointer shows an arrow over words, and a drag does not
        // select them: only fields take text (their I-beam is egui's own).
        s.interaction.selectable_labels = false;
        // Tooltips wait until the pointer rests, then show.
        s.interaction.tooltip_delay = 0.6;
        s.interaction.show_tooltips_only_when_still = true;
        s.text_styles = [
            // Key caps and the view cube's sides: Archivo 11 (notes are
            // at the help size, [`HELP_SIZE`]).
            (
                TextStyle::Small,
                FontId::new(LABEL_SIZE, FontFamily::Proportional),
            ),
            (
                TextStyle::Body,
                FontId::new(BODY_SIZE, FontFamily::Proportional),
            ),
            (TextStyle::Button, FontId::new(BODY_SIZE, semibold())),
            (TextStyle::Heading, FontId::new(HEADING_SIZE, semibold())),
            // Values and numbers, fields included: Archivo 500.
            (value_style(), FontId::new(BODY_SIZE, value_family())),
            // egui's own; nothing in the app is set in it.
            (
                TextStyle::Monospace,
                FontId::new(13.0, FontFamily::Monospace),
            ),
        ]
        .into();
        s.drag_value_text_style = value_style();
    });
}

// ===== Layout helpers =======================================================

/// Whether `ui` is at the top of a box, where a section needs no hairline
/// above it (the box's edge is one).
pub fn at_box_top(ui: &egui::Ui) -> bool {
    IN_BOX.get() && ui.min_rect().height() < 0.5
}

/// A section's title on its hairline, as wide as the panel, with its
/// icon: also for a part of a section that is drawn by another module.
/// Inside a box (a section of a boxed panel) it is a group's title
/// instead: [`group_title`].
pub fn section_title(ui: &mut egui::Ui, title: &str, icon: Option<crate::icons::Icon>) {
    if IN_BOX.get() && !at_box_top(ui) {
        group_title(ui, title);
        return;
    }
    let w = ui.available_width();
    if !at_box_top(ui) {
        let (rule, _) = ui.allocate_exact_size(egui::vec2(w, 1.0), egui::Sense::hover());
        ui.painter().hline(
            rule.x_range(),
            rule.center().y,
            Stroke::new(1.0, hairline()),
        );
    }
    heading(ui, title, text(), icon);
}

/// A group's title inside a section ("Support preset", "Support type"):
/// small semibold words in the quiet ink, no icon, on the content's left
/// edge, with a gap above it unless it opens its section. No line: the
/// gap is what parts it from the group above.
pub fn group_title(ui: &mut egui::Ui, title: &str) {
    named_group_title(ui, title);
}

/// [`group_title`], giving the title's id, to name the fields under it
/// ("X" under "Position" reads "Position X").
pub fn named_group_title(ui: &mut egui::Ui, title: &str) -> egui::Id {
    if !at_box_top(ui) && !under_title(ui) {
        ui.add_space(space::L - ui.spacing().item_spacing.y);
    }
    let id = ui.label(group_words(title)).id;
    box_title_gap(ui);
    id
}

/// The gap that ends a section: inside a box none, as the next group's
/// title brings its own gap and the next box its line.
pub fn section_end(ui: &mut egui::Ui) {
    if !IN_BOX.get() {
        crate::layout::gap_after(ui, SECTION_GAP);
    }
}

/// A group title's words: small, medium weight, quiet, so they label the
/// rows under them without competing with them.
fn group_words(title: &str) -> egui::WidgetText {
    Text::muted(title)
        .family(value_family())
        .size(GROUP_SIZE)
        .into()
}

thread_local! {
    /// Whether the panel being drawn sets its sections in boxes.
    static BOXED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// The boxes drawn so far in the boxed panel being drawn: each after
    /// the first has a hairline above it.
    static BOXES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Where the last section title drawn ended, with its gap (see
    /// `under_title`).
    static TITLE_END: std::cell::Cell<f32> = const { std::cell::Cell::new(f32::NAN) };
    /// Whether a box is being drawn: sections inside it are parts of it.
    static IN_BOX: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Draw `body` with its panel's sections set in boxes (the Prepare and
/// Preview panels); menus and windows it opens keep plain sections.
pub fn boxed_panel<R>(body: impl FnOnce() -> R) -> R {
    let was = BOXED.replace(true);
    let count = BOXES.replace(0);
    let r = body();
    BOXED.set(was);
    BOXES.set(count);
    r
}

/// Whether sections drawn in `ui` go in boxes: in a boxed panel, not in
/// a menu or window it opens, and not already inside a box.
pub fn boxed(ui: &egui::Ui) -> bool {
    BOXED.get() && !IN_BOX.get() && ui.layer_id().order == egui::Order::Background
}

/// Draw `body` as one box of settings in a boxed panel (its sections its
/// parts), else as it is.
pub fn group(ui: &mut egui::Ui, body: impl FnOnce(&mut egui::Ui)) {
    if boxed(ui) && crate::settings_search::active(ui) {
        searched_box(ui, BoxKind::Settings, None, body);
    } else if boxed(ui) {
        panel_box(ui, BoxKind::Settings, body);
    } else {
        body(ui);
    }
}

/// What a box holds: settings to change or facts to read (its title in
/// the quiet ink). Neither has a fill or an outline: a box's sections lie
/// on the panel's ground, parted from the box above by a hairline.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum BoxKind {
    Settings,
    Information,
}

/// A box of a boxed panel around `body`: after the first, a hairline
/// above it, [`space::M`] from the box above and [`space::L`] from its own
/// title.
pub fn panel_box<R>(ui: &mut egui::Ui, _kind: BoxKind, body: impl FnOnce(&mut egui::Ui) -> R) -> R {
    // What it holds is drawn first, its frame after, and only if something
    // went in: a box whose parts all had nothing to show (the Objects box
    // on an empty plate) leaves nothing, not even its hairline.
    let first = BOXES.get() == 0;
    let gap = ui.spacing().item_spacing.y;
    let above = if first {
        0.0
    } else {
        space::M + 1.0 + space::L - gap
    };
    let mut frame = Surface::plain().inner_margin(box_margin(ui));
    frame.inner_margin.top = above as i8;
    let mut prepared = frame.begin(ui);
    let content = &mut prepared.content_ui;
    content.set_width(content.available_width());
    let was = IN_BOX.replace(true);
    let r = body(content);
    IN_BOX.set(was);
    if content.min_rect().height() > 0.0 {
        let top = content.min_rect().top();
        let shown = prepared.end(ui);
        if !first {
            let y = top - space::L + gap - 0.5;
            ui.painter()
                .hline(shown.rect.x_range(), y, Stroke::new(1.0, hairline()));
        }
        BOXES.set(BOXES.get() + 1);
    }
    r
}

/// `body` laid out as a box's contents are, without the box: a step
/// without boxes (the printer step) has its values end where a boxed
/// step's do.
pub fn as_in_box<R>(ui: &mut egui::Ui, body: impl FnOnce(&mut egui::Ui) -> R) -> R {
    Surface::plain()
        .inner_margin(box_margin(ui))
        .show(ui, body)
        .inner
}

/// The room round a box (its frame is plain): none to see, its words on the content's edges,
/// and its right edge where the scrolling panel stops showing them (the
/// scroll bar's lane), so a value set flush right is never cut.
fn box_margin(ui: &egui::Ui) -> egui::Margin {
    let hidden = ui.available_rect_before_wrap().right() - ui.clip_rect().right();
    egui::Margin {
        right: hidden.clamp(0.0, 64.0).ceil() as i8,
        ..Default::default()
    }
}

/// A section title's type: semibold, at the heading size.
fn title_font() -> egui::FontId {
    egui::FontId::new(HEADING_SIZE, semibold())
}

/// A box of a searched panel (see `settings_search`): what it holds is
/// drawn first, its title (`None`: it has none) and frame after, and only
/// if something in it matched; else it leaves nothing, not even space.
fn searched_box(
    ui: &mut egui::Ui,
    _kind: BoxKind,
    title: Option<&str>,
    body: impl FnOnce(&mut egui::Ui),
) {
    // Every section's title in the words' ink, facts and settings alike:
    // one heading rule.
    let ink = text();
    let mut prepared = Surface::plain().inner_margin(box_margin(ui)).begin(ui);
    let content = &mut prepared.content_ui;
    let w = content.available_width();
    content.set_width(w);
    // Room for the title and the gap under it.
    let head = title.map(|t| {
        let h = heading_height(content, tr(t), crate::icons::for_section(t));
        let (_, title_rect) = content.allocate_space(egui::vec2(w, h));
        box_title_gap(content);
        title_rect
    });
    let was = IN_BOX.replace(true);
    let (matched, hit) = crate::settings_search::level(content, title, body);
    IN_BOX.set(was);
    if !matched {
        return;
    }
    if let (Some(t), Some(title_rect)) = (title, head) {
        let id = content.make_persistent_id(("box_title", t));
        let words = hit.styled(tr(t), title_font(), ink);
        paint_heading(
            content,
            title_rect,
            id,
            tr(t),
            words,
            crate::icons::for_section(t),
        );
        hit.drawn(title_rect);
    }
    prepared.paint(ui);
    prepared.allocate_space(ui);
    ui.add_space(space::XL);
}

/// A titled part of a box in a searched panel, on its hairline: as
/// [`searched_box`], the title and hairline drawn only once something
/// matched. `body` gets the title's id (to name the fields under it);
/// `gap`: the space after it.
pub fn searched_part(
    ui: &mut egui::Ui,
    title: &str,
    gap: f32,
    body: impl FnOnce(&mut egui::Ui, egui::Id),
) {
    let top = at_box_top(ui);
    let w = ui.available_width();
    let mut part = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(ui.available_rect_before_wrap())
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    part.set_width(w);
    // In a box it is a group: its title small and quiet, a gap above it
    // rather than a line (see `group_title`).
    let group = IN_BOX.get() && !top;
    if group {
        part.add_space(space::L - part.spacing().item_spacing.y);
    }
    let rule = (!top && !group).then(|| {
        part.allocate_exact_size(egui::vec2(w, 1.0), egui::Sense::hover())
            .0
    });
    let shown = tr(title);
    let icon = crate::icons::for_section(title).filter(|_| !group);
    let (font, ink) = if group {
        (egui::FontId::new(GROUP_SIZE, value_family()), muted())
    } else {
        (title_font(), text())
    };
    let h = if group {
        part.painter()
            .layout_no_wrap(shown.to_string(), font.clone(), ink)
            .size()
            .y
    } else {
        heading_height(&part, shown, icon)
    };
    let (_, title_rect) = part.allocate_space(egui::vec2(w, h));
    // The title's id is known before it is drawn, for the fields under it.
    let heading = part.make_persistent_id(("part_title", title));
    let (matched, hit) = crate::settings_search::level(&mut part, Some(title), |ui| {
        ui.vertical(|ui| {
            ui.set_width(w);
            body(ui, heading);
        });
    });
    if !matched {
        return;
    }
    if let Some(rule) = rule {
        part.painter().hline(
            rule.x_range(),
            rule.center().y,
            Stroke::new(1.0, hairline()),
        );
    }
    let words = hit.styled(shown, font, ink);
    paint_heading(&part, title_rect, heading, shown, words, icon);
    hit.drawn(title_rect);
    ui.allocate_rect(part.min_rect(), egui::Sense::hover());
    // A group in a box: the next group's title brings the gap.
    if !IN_BOX.get() {
        crate::layout::gap_after(ui, gap);
    }
}

/// The height of a searched panel's heading `shown`, with `icon`.
fn heading_height(ui: &egui::Ui, shown: &str, icon: Option<crate::icons::Icon>) -> f32 {
    let words = ui
        .painter()
        .layout_no_wrap(shown.to_string(), title_font(), text())
        .size()
        .y;
    icon.map_or(words, |_| words.max(crate::icons::ATOM_SIZE))
}

/// A searched panel's heading, painted into `rect` (kept for it before
/// what is under it was drawn) as [`heading`] draws one: its icon, then
/// `words` (with the search's marks). Named `shown` under `id`, which
/// fields under it can be named by.
fn paint_heading(
    ui: &egui::Ui,
    rect: egui::Rect,
    id: egui::Id,
    shown: &str,
    words: egui::WidgetText,
    icon: Option<crate::icons::Icon>,
) {
    let mut x = rect.left();
    if let Some(icon) = icon {
        let size = crate::icons::ATOM_SIZE;
        let at = egui::Rect::from_min_size(
            egui::pos2(x, rect.center().y - size / 2.0),
            egui::Vec2::splat(size),
        );
        crate::icons::paint(ui.painter(), at, icon, title_icon());
        x += size + 6.0;
    }
    let mut job = std::sync::Arc::unwrap_or_clone(words.into_layout_job(
        ui.style(),
        egui::FontSelection::Default,
        egui::Align::Min,
    ));
    job.wrap.max_width = f32::INFINITY;
    let galley = ui.painter().layout_job(job);
    let y = rect.center().y - galley.size().y / 2.0;
    ui.painter().galley(egui::pos2(x, y), galley, text());
    let r = ui.interact(rect, id, egui::Sense::hover());
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, shown));
}

/// A box's title, after the section's icon if it has one. No line under
/// it: the box's own edge is the only line round what it holds.
fn box_title(ui: &mut egui::Ui, title: &str, _kind: BoxKind, icon: Option<crate::icons::Icon>) {
    // Every section's title in the words' ink, facts and settings alike:
    // one heading rule.
    let ink = text();
    heading(ui, title, ink, icon);
    box_title_gap(ui);
    TITLE_END.set(ui.cursor().top());
}

/// Whether `ui` is just under its section's title, where a group's title
/// needs no gap of its own (the title's gap is the gap).
fn under_title(ui: &egui::Ui) -> bool {
    (ui.cursor().top() - TITLE_END.get()).abs() < 0.5
}

/// A section's title in semibold, after its icon when it has one
/// (`docs/icons.md`: headings carry their colour so the eye finds them
/// while scrolling).
fn heading(ui: &mut egui::Ui, title: &str, ink: Color32, icon: Option<crate::icons::Icon>) {
    let words = Text::body(title)
        .family(semibold())
        .size(HEADING_SIZE)
        .color(ink);
    match icon {
        Some(icon) => {
            // No taller than the words alone: a row's least height is the
            // height of a button, more than a heading needs.
            ui.scope(|ui| {
                ui.spacing_mut().interact_size.y = 0.0;
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = space::S;
                    crate::icons::heading_icon(ui, icon);
                    ui.label(words);
                });
            });
        }
        None => {
            ui.label(words);
        }
    }
}

/// The room under a box's title: [`space::S`] in all with the rows'
/// own spacing.
fn box_title_gap(ui: &mut egui::Ui) {
    let w = ui.available_width();
    let h = (space::S - ui.spacing().item_spacing.y).max(0.0);
    ui.allocate_exact_size(egui::vec2(w, h), egui::Sense::hover());
}

/// A titled block of a panel (see the layout grammar at the top); a box
/// of settings in a boxed panel.
pub fn section(ui: &mut egui::Ui, title: &str, body: impl FnOnce(&mut egui::Ui)) {
    titled(ui, title, BoxKind::Settings, body);
}

/// A block of facts to read (sizes, times, what a file holds): set apart
/// from settings, as a grey box in a boxed panel.
pub fn info(ui: &mut egui::Ui, title: &str, body: impl FnOnce(&mut egui::Ui)) {
    titled(ui, title, BoxKind::Information, body);
}

fn titled(ui: &mut egui::Ui, title: &str, kind: BoxKind, body: impl FnOnce(&mut egui::Ui)) {
    if crate::settings_search::active(ui) {
        if boxed(ui) {
            searched_box(ui, kind, Some(title), body);
        } else {
            searched_part(ui, title, SECTION_GAP, |ui, _| body(ui));
        }
        return;
    }
    if boxed(ui) {
        panel_box(ui, kind, |ui| {
            box_title(ui, tr(title), kind, crate::icons::for_section(title));
            body(ui);
        });
        return;
    }
    section_title(ui, tr(title), crate::icons::for_section(title));
    ui.vertical(|ui| {
        ui.set_width(ui.available_width());
        body(ui);
    });
    section_end(ui);
}

/// A section that folds away; opens by itself while `open` is true.
pub fn fold(ui: &mut egui::Ui, title: &str, open: bool, body: impl FnOnce(&mut egui::Ui)) {
    fold_as(ui, BoxKind::Settings, title, open, body);
}

/// [`fold`] of facts to read: a grey box in a boxed panel.
pub fn info_fold(ui: &mut egui::Ui, title: &str, open: bool, body: impl FnOnce(&mut egui::Ui)) {
    fold_as(ui, BoxKind::Information, title, open, body);
}

fn fold_as(
    ui: &mut egui::Ui,
    kind: BoxKind,
    title: &str,
    open: bool,
    body: impl FnOnce(&mut egui::Ui),
) {
    // While searching, a fold is open where something in it matched and
    // gone where nothing did; its own open or shut stays as it was.
    if crate::settings_search::active(ui) {
        if boxed(ui) {
            searched_box(ui, kind, Some(title), body);
        } else {
            searched_part(ui, title, SECTION_GAP, |ui, _| body(ui));
        }
        return;
    }
    if boxed(ui) {
        panel_box(ui, kind, |ui| fold_in(ui, title, open, true, body));
    } else {
        fold_in(ui, title, open, false, body);
    }
}

#[cfg(test)]
thread_local! {
    /// Every fold drawn open (tests that walk every setting).
    pub static OPEN_EVERY_FOLD: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// [`fold`], in a box (`boxed`) or on its hairline.
fn fold_in(
    ui: &mut egui::Ui,
    title: &str,
    open: bool,
    boxed: bool,
    body: impl FnOnce(&mut egui::Ui),
) {
    let id = ui.make_persistent_id(("fold", title));
    let icon = crate::icons::for_section(title);
    let title = tr(title);
    let mut state =
        egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, false);
    #[cfg(test)]
    let open = open || OPEN_EVERY_FOLD.get();
    if open {
        state.set_open(true);
    }
    let w = ui.available_width();
    // A fold inside a box is one of its groups: its title as a group's,
    // the arrow at the right edge so the words line up with the other
    // titles, and nothing under it indented.
    // A fold is a row to click: a control's height, so shut folds one
    // under another read as a list, a little apart from what is above.
    let group = IN_BOX.get() && !boxed && !at_box_top(ui);
    if group {
        ui.add_space(space::XS);
    }
    if !boxed && !group {
        let (rule, _) = ui.allocate_exact_size(egui::vec2(w, 1.0), egui::Sense::hover());
        ui.painter().hline(
            rule.x_range(),
            rule.center().y,
            Stroke::new(1.0, hairline()),
        );
    }
    // The pointer over a fold's title shows it is a button: a soft wash
    // a little past its words, painted under them.
    let wash = ui.painter().add(egui::Shape::Noop);
    let header = ui
        .horizontal(|ui| {
            ui.set_width(w);
            if group {
                ui.set_min_height(ROW_H);
                // In the secondary ink: it opens, so it reads as a thing
                // to click, a step over a plain group title.
                ui.label(group_words(title).color(soft_text()));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let size = egui::Vec2::splat(ui.spacing().icon_width);
                    let (arrow, _) = ui.allocate_exact_size(size, egui::Sense::hover());
                    fold_arrow(ui, state.openness(ui.ctx()), arrow);
                });
                return;
            }
            // Its icon and words where every section's are, the arrow at
            // the right edge; only the arrow's picture: the whole header
            // is the one button (one stop for Tab and one name).
            if let Some(icon) = icon {
                crate::icons::heading_icon(ui, icon);
            }
            ui.label(Text::ink(title).family(semibold()).size(HEADING_SIZE));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let size = egui::Vec2::splat(ui.spacing().icon_width);
                let (arrow, _) = ui.allocate_exact_size(size, egui::Sense::hover());
                fold_arrow(ui, state.openness(ui.ctx()), arrow);
            });
        })
        .response;
    // Its own id, the same every frame, so the keyboard can stay on it.
    let header = ui.interact(header.rect, id.with("header"), egui::Sense::click());
    if header.hovered() {
        ui.painter().set(
            wash,
            egui::Shape::rect_filled(
                header.rect.expand2(egui::vec2(space::XS, 2.0)),
                radius::INNER,
                list_hover(),
            ),
        );
    }
    // As egui's own sections: screen readers and agents hear it is a
    // section header, and whether it is open.
    header.widget_info(|| egui::WidgetInfo::labeled(egui::Role::DisclosureTriangle, true, title));
    ui.ctx()
        .accesskit_node_builder(header.id, |n| n.set_expanded(state.is_open()));
    if header.clicked() {
        state.toggle(ui);
    }
    let shown = state.is_open();
    // The body takes its place at once and fades in, so nothing below it
    // slides.
    let openness = state.openness(ui.ctx());
    state.store(ui.ctx());
    if shown {
        if boxed || group {
            box_title_gap(ui);
        }
        ui.vertical(|ui| {
            ui.set_width(w);
            ui.multiply_opacity(openness);
            body(ui);
        });
        if !boxed && !group {
            ui.add_space(SECTION_GAP);
        }
    } else if !boxed && !IN_BOX.get() {
        // Inside a box the box's own margin closes a shut fold.
        ui.add_space(SECTION_GAP / 2.0);
    }
}

/// A fold's arrow: a thin chevron in the line icons' weight, pointing
/// right when shut and turning down as the fold opens.
fn fold_arrow(ui: &egui::Ui, openness: f32, rect: egui::Rect) {
    let c = rect.center();
    let d = 3.5;
    let turn = egui::emath::Rot2::from_angle(openness * std::f32::consts::FRAC_PI_2);
    let pts = [
        egui::vec2(-d * 0.5, -d),
        egui::vec2(d * 0.5, 0.0),
        egui::vec2(-d * 0.5, d),
    ]
    .map(|v| c + turn * v);
    ui.painter()
        .add(egui::Shape::line(pts.to_vec(), Stroke::new(1.5, muted())));
}

/// A value as shown in a row ("13.00 mm", "about 24m 23s", "Saturn 4
/// Ultra"): weight 500 in the text ink, flush right, so a column of
/// values lines up on its last digits.
fn value_text(ui: &egui::Ui, value: &str) -> egui::WidgetText {
    let value = if crate::ui_kit::standing_in() {
        crate::ui_kit::BLANK
    } else {
        value
    };
    figures(ui, value, text()).into()
}

/// `value` in the values' type (weight 500 at the body's size), in
/// `color`.
pub fn figures(ui: &egui::Ui, value: &str, color: Color32) -> egui::text::LayoutJob {
    figures_in(ui.style(), value, None, color)
}

/// [`figures`] for words painted straight onto the view (a measure's
/// reading), in the window's style; `size` is the words' size, the body's
/// if `None`.
pub fn painted_figures(
    painter: &egui::Painter,
    value: &str,
    size: Option<f32>,
    color: Color32,
) -> std::sync::Arc<egui::Galley> {
    let style = painter.ctx().global_style();
    painter.layout_job(figures_in(&style, value, size, color))
}

fn figures_in(
    style: &egui::Style,
    value: &str,
    size: Option<f32>,
    color: Color32,
) -> egui::text::LayoutJob {
    let mut font = value_style().resolve(style);
    if let Some(size) = size {
        font.size = size;
    }
    egui::text::LayoutJob::simple_singleline(value.to_owned(), font, color)
}

/// Label on the left, value on the right.
pub fn row(ui: &mut egui::Ui, label: &str, value: &str) {
    let value = value_text(ui, value);
    row_line(ui, label, value, None);
}

/// [`row`] with a styled value (a word in a colour that says good or bad).
pub fn row_with(ui: &mut egui::Ui, label: &str, value: impl Into<egui::WidgetText>) {
    row_line(ui, label, value, None);
}

/// [`row`] with a dot before the value in the colour its things show in
/// the 3-D view (the count of selected supports, in their blue).
pub fn row_marked(ui: &mut egui::Ui, label: &str, value: &str, color: Color32) {
    crate::settings_search::row(ui, label, |ui, hit| {
        named_controls(ui, label, hit, |ui, _| {
            ui.label(value_text(ui, value));
            StatusDot::show(ui, color);
        });
    });
}

/// A setting laid out like a [`row`]: its name on the left, its controls
/// (given the name's id, to label them) on the right.
pub fn field_row(ui: &mut egui::Ui, label: &str, controls: impl FnOnce(&mut egui::Ui, egui::Id)) {
    crate::settings_search::row(ui, label, |ui, hit| {
        named_controls(ui, label, hit, |ui, name| {
            // The first control drawn is the one the keyboard goes to.
            hit.control(ui.next_auto_id());
            controls(ui, name);
        });
    });
}

/// A row's name, then its controls (given the name's id) flush right,
/// beside the name or under it: [`crate::layout::beside_or_under`]. A wide
/// control ([`crate::rows::wide_w`]) under the name takes the row's width
/// at most.
fn named_controls<R>(
    ui: &mut egui::Ui,
    label: &str,
    hit: &crate::settings_search::Hit,
    controls: impl FnOnce(&mut egui::Ui, egui::Id) -> R,
) -> R {
    crate::layout::beside_or_under(
        ui,
        ("named_controls", label),
        |ui| key_marked(ui, label, hit).id,
        |ui, name| controls(ui, *name),
    )
    .1
}

/// [`row`] with a note shown on hover.
pub fn row_hint(ui: &mut egui::Ui, label: &str, value: &str, hint: &str) {
    let value = value_text(ui, value);
    row_line(ui, label, value, Some(hint));
}

fn row_line(
    ui: &mut egui::Ui,
    label: &str,
    value: impl Into<egui::WidgetText>,
    hint: Option<&str>,
) {
    crate::settings_search::row(ui, label, |ui, hit| {
        let r = ui
            .scope(|ui| named_controls(ui, label, hit, |ui, _| ui.label(value)))
            .response;
        if let Some(hint) = hint {
            r.on_hover_text(tr(hint));
        }
    });
}

/// A control after its label, flush right and [`VALUE_W`] wide, named by
/// the label: under `heading` (the id of the heading above several fields
/// that share short labels), by the heading too, so "X" under "Position"
/// reads "Position X".
pub fn field(
    ui: &mut egui::Ui,
    heading: Option<egui::Id>,
    label: &str,
    control: impl egui::Widget,
) -> egui::Response {
    let shown = crate::settings_search::row(ui, label, |ui, hit| {
        named_controls(ui, label, hit, |ui, name| {
            let mut r = ui.add_sized([VALUE_W, ROW_H], control);
            if let Some(h) = heading {
                r = r.labelled_by(h);
            }
            hit.control(r.id);
            r.labelled_by(name)
        })
    });
    // A field the search leaves out did nothing.
    shown.unwrap_or_else(|| {
        ui.interact(
            egui::Rect::NOTHING,
            ui.scope_id().with(("searched_out", label)),
            egui::Sense::hover(),
        )
    })
}

/// A two-column form for windows: labels at least [`LABEL_W`] wide, the
/// controls after them, rows [`ROW_H`] tall. Lay it out as any grid:
/// `theme::form(egui::Grid::new("…")).show(ui, …)`, each row ended with
/// `ui.end_row()`.
pub fn form(grid: egui::Grid) -> egui::Grid {
    grid.num_columns(2)
        .min_col_width(LABEL_W)
        .min_row_height(ROW_H)
        .spacing([12.0, 6.0])
}

/// Room for a text box that shares its row with a button labelled
/// `text` (already translated): the row's width less the button's, measured
/// in the language in use, so a longer wording never pushes the row wider
/// than its panel.
pub fn width_beside_button(ui: &egui::Ui, text: &str) -> f32 {
    let galley = egui::WidgetText::from(text).into_galley(
        ui,
        Some(egui::TextWrapMode::Extend),
        f32::INFINITY,
        egui::TextStyle::Button,
    );
    let s = ui.spacing();
    let button = galley.size().x + 2.0 * s.button_padding.x;
    (ui.available_width() - button - s.item_spacing.x).max(60.0)
}

/// A sheet's outline (the pointer of a tour card draws its sides in it).
pub fn sheet_edge() -> Color32 {
    hairline_strong()
}

/// Where a run of steps is: a short bar for the current one, dots for the
/// rest.
pub fn step_dots(ui: &mut egui::Ui, current: usize, of: usize) {
    const DOT: f32 = 6.0;
    const BAR: f32 = 18.0;
    const GAP: f32 = 5.0;
    let w = BAR + (of.saturating_sub(1)) as f32 * (DOT + GAP);
    let (rect, _) = ui.allocate_exact_size(egui::vec2(w, DOT), egui::Sense::hover());
    let mut x = rect.left();
    for i in 0..of {
        let dw = if i == current { BAR } else { DOT };
        let r = egui::Rect::from_min_size(egui::pos2(x, rect.top()), egui::vec2(dw, DOT));
        let c = if i == current {
            text()
        } else {
            muted().gamma_multiply(0.5)
        };
        ui.painter().rect_filled(r, DOT / 2.0, c);
        x += dw + GAP;
    }
}

/// A card inside a panel (a tip): Hangar White (Black Box at night).
pub fn card(ui: &mut egui::Ui, body: impl FnOnce(&mut egui::Ui)) {
    Surface::card()
        .inner_margin(egui::Margin::same(10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            body(ui);
        });
}

/// A card that says something's status ("Check before printing"): a soft
/// wash of the status colour, its icon and `eyebrow` in the colour, the
/// body in ink.
pub fn status_card(
    ui: &mut egui::Ui,
    status: Status,
    eyebrow_text: &str,
    body: impl FnOnce(&mut egui::Ui),
) {
    Surface::wash(status.wash())
        .inner_margin(egui::Margin::same(10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                status_icon(ui, status);
                ui.label(Text::eyebrow(eyebrow_text).color(status.color()));
            });
            body(ui);
        });
}

/// A status's icon, in its colour, the size of a small word.
pub fn status_icon(ui: &mut egui::Ui, status: Status) -> egui::Response {
    let (r, resp) = ui.allocate_exact_size(egui::Vec2::splat(14.0), egui::Sense::hover());
    let icon = crate::icons::for_status(status);
    crate::icons::paint(ui.painter(), r, icon, status.color());
    resp
}

/// A progress bar on a track that shows in both looks: the quiet button
/// ink (a text field's well is the panel's own white by day, and so made
/// the empty part vanish).
pub fn progress(ui: &mut egui::Ui, bar: egui::ProgressBar) -> egui::Response {
    ui.scope(|ui| {
        ui.visuals_mut().extreme_bg_color = button();
        ui.add(bar)
    })
    .inner
}

/// The key of a key/value row ("Height"): the words' type in the muted
/// ink, as written.
pub fn key(ui: &mut egui::Ui, text: &str) -> egui::Response {
    name_label(ui, text, &crate::settings_search::Hit::default(), false)
}

/// [`key`] with the letters a settings search matched marked. A row's
/// name: where it is wider than the row (a narrow panel), it wraps rather
/// than run past the panel's edge.
pub fn key_marked(
    ui: &mut egui::Ui,
    text: &str,
    hit: &crate::settings_search::Hit,
) -> egui::Response {
    name_label(ui, text, hit, true)
}

fn name_label(
    ui: &mut egui::Ui,
    text: &str,
    hit: &crate::settings_search::Hit,
    wrap: bool,
) -> egui::Response {
    let label = egui::Label::new(hit.text(ui, tr(text), soft_text()));
    ui.add(if wrap { label.wrap() } else { label })
}

/// Names a choice that repeats from row to row by its row and its own
/// words: "Mirror" and "X" make "Mirror X".
pub fn in_row(r: egui::Response, row: &str, own: &str) -> egui::Response {
    // A control a settings search left out has no node to name (one made
    // here would be a control nowhere).
    if r.rect == egui::Rect::NOTHING {
        return r;
    }
    r.accessible_name(format!("{} {}", tr(row), tr(own)))
}

/// A ring around the control that has the keyboard, once Tab or an arrow
/// key has moved there (a click shows where it went already).
pub fn focus_ring(ctx: &egui::Context) {
    // A mouse press hides the ring until the keyboard moves the focus
    // again, also when it lands on the control that already has it.
    let by_mouse = egui::Id::unique("focus by mouse");
    let (pressed, keyed) = ctx.input(|i| {
        let keyed = i.events.iter().any(|e| {
            matches!(
                e,
                egui::Event::Key {
                    key: egui::Key::Tab
                        | egui::Key::ArrowUp
                        | egui::Key::ArrowDown
                        | egui::Key::ArrowLeft
                        | egui::Key::ArrowRight,
                    pressed: true,
                    ..
                }
            )
        });
        (i.pointer.any_pressed(), keyed)
    });
    if keyed || pressed {
        ctx.data_mut(|d| d.insert_temp(by_mouse, pressed && !keyed));
    }
    let Some(id) = ring_on(ctx) else { return };
    let Some(r) = ctx.read_response(id) else {
        return;
    };
    ctx.layer_painter(egui::LayerId::new(
        egui::Order::Foreground,
        egui::Id::unique("focus ring"),
    ))
    // The brand's focus ring: 2 pt in the type colour, 3 pt out.
    .rect_stroke(
        r.rect.expand(3.0),
        radius::CONTROL + 3,
        Stroke::new(2.0, focus()),
        egui::StrokeKind::Outside,
    );
}

/// Scrolls a control the keyboard moves to into view, as a panel too
/// long for the window would otherwise keep it out of sight.
struct FollowFocus {
    shown: Option<egui::Id>,
}

impl egui::plugin::Plugin for FollowFocus {
    fn debug_name(&self) -> &'static str {
        "follow_focus"
    }

    fn input_hook(&mut self, ctx: &egui::Context, input: &mut egui::RawInput) {
        let now = ctx.memory(|m| Some((m.focused()?, m.focused_via()?)));
        let Some((id, via)) = now else {
            self.shown = None;
            return;
        };
        if self.shown != Some(id) && via != egui::FocusDirection::None {
            // The same request screen readers make; the control's own
            // scroll area answers it as the control is drawn.
            input.events.push(egui::Event::AccessKitActionRequest(
                egui::accesskit::ActionRequest {
                    action: egui::accesskit::Action::ScrollIntoView,
                    target_tree: egui::accesskit::TreeId::ROOT,
                    target_node: id.accesskit_id(),
                    data: None,
                },
            ));
            ctx.request_repaint();
        }
        self.shown = Some(id);
    }
}

/// Keep the control the keyboard is on in view.
pub fn follow_focus(ctx: &egui::Context) {
    ctx.add_plugin(FollowFocus { shown: None });
}

/// The control the keyboard ring is around: one the keyboard moved to,
/// with no mouse press since.
pub fn ring_on(ctx: &egui::Context) -> Option<egui::Id> {
    let by_mouse = ctx.data(|d| d.get_temp::<bool>(egui::Id::unique("focus by mouse")));
    let (id, via) = ctx.memory(|m| Some((m.focused()?, m.focused_via()?)))?;
    (via != egui::FocusDirection::None && by_mouse != Some(true)).then_some(id)
}

/// `1h 02m 03s`.
pub fn duration(secs: f64) -> String {
    let s = secs.max(0.0).round() as u64;
    let two = |n: u64| format!("{n:02}");
    if s >= 3600 {
        crate::i18n::trf(
            "{}h {}m {}s",
            &[&(s / 3600), &two(s / 60 % 60), &two(s % 60)],
        )
    } else {
        crate::i18n::trf("{}m {}s", &[&(s / 60), &two(s % 60)])
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn duration_format() {
        assert_eq!(super::duration(4745.0), "1h 19m 05s");
        assert_eq!(super::duration(65.4), "1m 05s");
    }
}
