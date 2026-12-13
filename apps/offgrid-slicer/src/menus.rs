//! Menu rows: every entry of every menu and pop-out in the app is drawn by
//! [`Item`], so they all line up the same way:
//!
//! ```text
//! | mark | label ...................... key |
//! ```
//!
//! - the mark column holds a tick (a setting that is on), a dot (the
//!   chosen one of a few) or, in a menu of tools alone (More tools), the
//!   tool's icon as the strip shows it, and stays empty otherwise, so
//!   every label in a menu starts at the same left edge. Menus of words
//!   have no icons: the words say it;
//! - the shortcut sits on the right in Archivo 11, in the muted ink and
//!   the Mac's key symbols (⌘ ⇧ ⌥), its end lined up with every other
//!   shortcut's (a submenu's arrow takes its place);
//! - every row is [`ROW_H`] tall and its highlight (a soft wash, the
//!   same under the pointer and the arrow keys) fills the row, with
//!   corners that follow the menu's own.
//!
//! A row is named by its label alone: an agent finds "Save project",
//! whatever key the person has given it.

use eframe::egui::{self, Color32, Rect, Sense, pos2, vec2};

use crate::icons::{self, Icon};
use crate::ui_kit::Keycap;
use crate::ui_kit::tokens::color;
use crate::ui_kit::tokens::radius;
use crate::ui_kit::tokens::text;

/// A menu row's height: room to aim at, as the side panel's rows.
pub const ROW_H: f32 = 32.0;
/// The mark column's width (an icon's size).
pub const MARK_W: f32 = 16.0;
/// From the row's left edge to the mark, and from the key to its right.
pub const PAD: f32 = 6.0;
/// Between the mark and the label.
pub const MARK_GAP: f32 = 8.0;
/// The least room between a label and its shortcut.
pub const KEY_GAP: f32 = 28.0;
/// A submenu's arrow.
const ARROW_W: f32 = 8.0;

/// What sits in a row's mark column.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    None,
    Icon(Icon),
    /// A setting that is on (a tick) or off (nothing).
    Check(bool),
    /// One of a few choices: the chosen one has a dot.
    Radio(bool),
    /// An option of a drop-down: the chosen one has a tick.
    Option(bool),
}

/// One menu row; [`Item::show`] draws it.
#[must_use = "show it with Item::show"]
pub struct Item {
    mark: Mark,
    text: String,
    key: String,
    enabled: bool,
    arrow: bool,
    open: bool,
    chosen: bool,
    /// No mark column: for a menu none of whose rows has a mark (the app
    /// menu's File, Edit, View and Help), whose words start at the edge.
    bare: bool,
}

impl Item {
    /// A row with these (already translated) words.
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            mark: Mark::None,
            text: text.into(),
            key: String::new(),
            enabled: true,
            arrow: false,
            open: false,
            chosen: false,
            bare: false,
        }
    }

    /// The words' left edge from the row's.
    fn words_x(&self) -> f32 {
        if self.bare {
            PAD + MARK_GAP / 2.0
        } else {
            PAD + MARK_W + MARK_GAP
        }
    }

    /// A tool's icon in the mark column, for a menu of tools alone (as
    /// the strip draws them); menus of words have none.
    pub fn icon(mut self, icon: Icon) -> Self {
        self.mark = Mark::Icon(icon);
        self
    }

    pub fn mark(mut self, mark: Mark) -> Self {
        self.mark = mark;
        self
    }

    /// The shortcut shown on the right ("Cmd+S").
    pub fn key(mut self, key: impl Into<String>) -> Self {
        self.key = key.into();
        self
    }

    /// The one in use (a tool): its row stays lit, and it says it is
    /// chosen to screen readers and agents.
    pub fn chosen(mut self, chosen: bool) -> Self {
        self.chosen = chosen;
        self
    }

    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    /// The width the row needs for its words and key.
    fn width(&self, ui: &egui::Ui) -> f32 {
        let font = font(ui);
        let words = ui
            .painter()
            .layout_no_wrap(self.text.clone(), font.clone(), Color32::WHITE)
            .size()
            .x;
        let right = if self.arrow {
            ARROW_W
        } else if self.key.is_empty() {
            0.0
        } else {
            ui.painter()
                .layout_no_wrap(
                    Keycap::label(ui, &self.key),
                    text::key_font(),
                    Color32::WHITE,
                )
                .size()
                .x
        };
        let gap = if right > 0.0 { KEY_GAP } else { 0.0 };
        self.words_x() + words + gap + right + PAD
    }

    /// Draw the row: as wide as the menu (the menu is as wide as its
    /// widest row).
    pub fn show(self, ui: &mut egui::Ui) -> egui::Response {
        let width = self.width(ui);
        // A disabled row is still a button to screen readers and agents
        // (one that says it is off), as egui's own disabled buttons are.
        let (rect, resp) = ui
            .add_enabled_ui(self.enabled, |ui| {
                ui.allocate_at_least(vec2(width, ROW_H), Sense::click())
            })
            .inner;
        let rect = Rect::from_min_size(rect.min, vec2(rect.width().max(width), ROW_H));
        let enabled = self.enabled;
        let text = self.text.clone();
        resp.widget_info(|| match self.mark {
            Mark::Check(on) => egui::WidgetInfo::selected(egui::Role::CheckBox, enabled, on, &text),
            Mark::Radio(on) => {
                egui::WidgetInfo::selected(egui::Role::RadioButton, enabled, on, &text)
            }
            // As egui's own selectable rows say it.
            Mark::Option(on) => egui::WidgetInfo::selected(egui::Role::Button, enabled, on, &text),
            _ if self.chosen => {
                egui::WidgetInfo::selected(egui::Role::Button, enabled, true, &text)
            }
            _ => egui::WidgetInfo::labeled(egui::Role::Button, enabled, &text),
        });
        if !self.key.is_empty() {
            // Agents and screen readers hear the keys too.
            let key = self.key.clone();
            ui.ctx()
                .accesskit_node_builder(resp.id, |n| n.set_keyboard_shortcut(key));
        }
        #[cfg(test)]
        marks::note(ui, &self);
        if ui.is_rect_visible(rect) {
            self.paint(ui, rect, &resp);
        }
        resp
    }

    fn paint(&self, ui: &egui::Ui, rect: Rect, resp: &egui::Response) {
        let p = ui.painter();
        let lit = self.enabled && (resp.hovered() || resp.has_focus() || self.open || self.chosen);
        if lit {
            let fill = if resp.is_pointer_button_down_on() {
                ui.visuals().widgets.active.weak_bg_fill
            } else {
                color::row_hover()
            };
            p.rect_filled(rect, ITEM_RADIUS, fill);
        }
        let alpha = if self.enabled {
            1.0
        } else {
            ui.visuals().disabled_alpha
        };
        let ink = color::text().gamma_multiply(alpha);
        let quiet = color::muted().gamma_multiply(alpha);
        let y = rect.center().y;
        let mark = Rect::from_center_size(
            pos2(rect.left() + PAD + MARK_W / 2.0, y),
            egui::Vec2::splat(MARK_W),
        );
        match self.mark {
            Mark::None | Mark::Check(false) | Mark::Radio(false) | Mark::Option(false) => {}
            Mark::Icon(icon) => {
                let ink = if lit {
                    icon.ink_hovered(1.0)
                } else {
                    icon.ink()
                };
                icons::paint(p, mark, icon, ink.gamma_multiply(alpha))
            }
            Mark::Check(true) | Mark::Option(true) => tick(p, mark.shrink(2.0), ink),
            Mark::Radio(true) => {
                p.circle_filled(mark.center(), 3.5, ink);
            }
        }
        let font = font(ui);
        let words = p.layout_no_wrap(self.text.clone(), font.clone(), ink);
        let x = rect.left() + self.words_x();
        // Words too long for the room are cut at the row's end, never
        // drawn over the key.
        p.with_clip_rect(rect.intersect(p.clip_rect())).galley(
            pos2(x, y - words.size().y / 2.0),
            words,
            ink,
        );
        let right = rect.right() - PAD;
        if self.arrow {
            let r = Rect::from_center_size(pos2(right - ARROW_W / 2.0, y), vec2(ARROW_W, ARROW_W));
            p.add(egui::containers::menu::SubMenuButton::arrow_shape(r, quiet));
        } else if !self.key.is_empty() {
            let key = p.layout_no_wrap(Keycap::label(ui, &self.key), text::key_font(), quiet);
            p.galley(
                pos2(right - key.size().x, y - key.size().y / 2.0),
                key,
                quiet,
            );
        }
    }
}

/// The corner of a row's highlight: the menu's corner less its margin, so
/// the two curves run side by side.
pub const ITEM_RADIUS: u8 = radius::CARD - MENU_MARGIN as u8;
/// From a menu's edge to its rows.
pub const MENU_MARGIN: i8 = 4;

/// The words' font in a row.
fn font(ui: &egui::Ui) -> egui::FontId {
    egui::TextStyle::Body.resolve(ui.style())
}

/// A tick in `r`, drawn as two strokes.
fn tick(p: &egui::Painter, r: Rect, ink: Color32) {
    let pts = [
        pos2(r.left() + r.width() * 0.12, r.top() + r.height() * 0.55),
        pos2(r.left() + r.width() * 0.40, r.top() + r.height() * 0.82),
        pos2(r.left() + r.width() * 0.90, r.top() + r.height() * 0.20),
    ];
    p.add(egui::Shape::line(pts.to_vec(), egui::Stroke::new(1.8, ink)));
}

/// A plain row; whether it was clicked.
pub fn item(ui: &mut egui::Ui, text: &str) -> egui::Response {
    Item::new(crate::i18n::tr(text)).show(ui)
}

/// An option of a drop-down (a `ComboBox`): a menu row, the chosen one
/// ticked.
pub fn option(ui: &mut egui::Ui, on: bool, text: impl Into<String>) -> egui::Response {
    Item::new(text).mark(Mark::Option(on)).show(ui)
}

/// [`option`] for `value`: a click makes it `current` (the response is
/// `changed` when that changed it).
pub fn option_value<V: PartialEq>(
    ui: &mut egui::Ui,
    current: &mut V,
    value: V,
    text: impl Into<String>,
) -> egui::Response {
    let mut r = option(ui, *current == value, text);
    if r.clicked() && *current != value {
        *current = value;
        r.mark_changed();
    }
    r
}

/// A setting that is on or off: a tick when on; a click turns it over.
/// The response is `changed` when it did.
pub fn check(ui: &mut egui::Ui, value: &mut bool, text: &str) -> egui::Response {
    check_key(ui, value, text, "")
}

/// [`check`] with its shortcut on the right.
pub fn check_key(ui: &mut egui::Ui, value: &mut bool, text: &str, key: &str) -> egui::Response {
    let mut r = Item::new(crate::i18n::tr(text))
        .mark(Mark::Check(*value))
        .key(key)
        .show(ui);
    if r.clicked() {
        *value = !*value;
        r.mark_changed();
    }
    r
}

/// One of a few choices: a dot on the chosen one.
pub fn radio(ui: &mut egui::Ui, on: bool, text: impl Into<String>) -> egui::Response {
    Item::new(text).mark(Mark::Radio(on)).show(ui)
}

/// A row that opens a submenu beside it when pointed at or clicked.
pub fn sub<R>(
    ui: &mut egui::Ui,
    text: &str,
    content: impl FnOnce(&mut egui::Ui) -> R,
) -> egui::Response {
    sub_as(ui, false, text, content)
}

/// [`sub`] in a menu of submenus alone, none with a mark: its words start
/// at the row's edge rather than after an empty mark column.
pub fn sub_bare<R>(
    ui: &mut egui::Ui,
    text: &str,
    content: impl FnOnce(&mut egui::Ui) -> R,
) -> egui::Response {
    sub_as(ui, true, text, content)
}

fn sub_as<R>(
    ui: &mut egui::Ui,
    bare: bool,
    text: &str,
    content: impl FnOnce(&mut egui::Ui) -> R,
) -> egui::Response {
    let id = ui.next_auto_id();
    let sub_id = egui::containers::menu::SubMenu::id_from_widget_id(id);
    let open =
        egui::containers::menu::MenuState::from_ui(ui, |state, _| state.open_item == Some(sub_id));
    let mut it = Item::new(crate::i18n::tr(text));
    it.arrow = true;
    it.open = open;
    it.bare = bare;
    let resp = it.show(ui);
    egui::containers::menu::SubMenu::new()
        .config(menu_config())
        .show(ui, &resp, |ui| {
            style(ui.style_mut());
            content(ui)
        });
    resp
}

/// Words that say something in a menu (not a choice): in the label
/// column, in the muted ink.
pub fn note(ui: &mut egui::Ui, text: &str) -> egui::Response {
    let font = font(ui);
    let galley =
        ui.painter()
            .layout_no_wrap(crate::i18n::tr(text).to_owned(), font, color::muted());
    let width = PAD + MARK_W + MARK_GAP + galley.size().x + PAD;
    let (rect, resp) = ui.allocate_at_least(vec2(width, ROW_H), Sense::hover());
    let at = pos2(
        rect.left() + PAD + MARK_W + MARK_GAP,
        rect.center().y - galley.size().y / 2.0,
    );
    ui.painter().galley(at, galley, color::muted());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, crate::i18n::tr(text)));
    resp
}

/// The menus' look: no outlines on their rows, the menu's margin.
pub fn style(s: &mut egui::Style) {
    egui::containers::menu::menu_style(s);
    s.spacing.item_spacing.y = 0.0;
    s.spacing.menu_margin = egui::Margin::same(MENU_MARGIN);
}

/// The config every menu of the app opens its submenus with.
pub fn menu_config() -> egui::containers::menu::MenuConfig {
    egui::containers::menu::MenuConfig::new().style(style)
}

/// A pop-up menu under or beside `button`, in the menus' look.
pub fn popup(button: &egui::Response) -> egui::Popup<'_> {
    egui::Popup::menu(button).style(style).info(
        egui::UiStackInfo::new(egui::UiKind::Menu).with_tag_value(
            egui::containers::menu::MenuConfig::MENU_CONFIG_TAG,
            menu_config(),
        ),
    )
}

/// A right-click menu on `resp`, in the menus' look.
pub fn context_menu(resp: &egui::Response, content: impl FnOnce(&mut egui::Ui)) {
    egui::Popup::context_menu(resp)
        .style(style)
        .info(egui::UiStackInfo::new(egui::UiKind::Menu).with_tag_value(
            egui::containers::menu::MenuConfig::MENU_CONFIG_TAG,
            menu_config(),
        ))
        .show(content);
}

/// A thin line between groups of rows, running to the menu's edges.
pub fn separator(ui: &mut egui::Ui) {
    let (rect, _) = ui.allocate_at_least(vec2(0.0, 9.0), Sense::hover());
    // Through the menu's margin to its edges.
    let margin = f32::from(MENU_MARGIN);
    ui.painter()
        .with_clip_rect(rect.expand2(vec2(margin, 0.0)))
        .hline(
            (rect.left() - margin)..=(rect.right() + margin),
            rect.center().y,
            egui::Stroke::new(1.0, color::hairline()),
        );
}

/// A setting with its own control in a menu (a number to type): its
/// label in the label column, the control after it. `body` gets the
/// label's id, to name the control by.
pub fn field(ui: &mut egui::Ui, text: &str, body: impl FnOnce(&mut egui::Ui, egui::Id)) {
    ui.horizontal(|ui| {
        ui.set_min_height(ROW_H);
        ui.add_space(PAD + MARK_W + MARK_GAP);
        let name = ui.label(crate::i18n::tr(text));
        body(ui, name.id);
    });
}

/// A button in a panel that opens a menu under it, in the menus' look.
pub fn button<R>(
    ui: &mut egui::Ui,
    text: impl Into<egui::WidgetText>,
    content: impl FnOnce(&mut egui::Ui) -> R,
) -> egui::Response {
    egui::containers::menu::MenuButton::new(text.into())
        .config(menu_config())
        .ui(ui, content)
        .0
}

/// Which rows of each menu drawn this frame have an icon, so tests can
/// hold every menu to one rule: icons on all its plain rows or on none
/// (a tick or a dot is a state, not an icon).
#[cfg(test)]
pub mod marks {
    use std::cell::RefCell;
    use std::collections::HashMap;

    /// A menu's rows with an icon, and its plain rows without one.
    #[derive(Clone, Debug, Default)]
    pub struct Rows {
        pub icon: Vec<String>,
        pub plain: Vec<String>,
    }

    thread_local! {
        static SEEN: RefCell<(u64, HashMap<eframe::egui::LayerId, Rows>)> =
            RefCell::new((u64::MAX, HashMap::new()));
    }

    pub(super) fn note(ui: &eframe::egui::Ui, item: &super::Item) {
        if item.bare {
            return;
        }
        let frame = ui.ctx().cumulative_pass_nr();
        SEEN.with_borrow_mut(|(at, seen)| {
            if *at != frame {
                *at = frame;
                seen.clear();
            }
            let rows = seen.entry(ui.layer_id()).or_default();
            match item.mark {
                super::Mark::Icon(_) => rows.icon.push(item.text.clone()),
                super::Mark::None => rows.plain.push(item.text.clone()),
                _ => {}
            }
        });
    }

    /// The menus drawn in the last pass whose plain rows mix icons and
    /// none.
    pub fn mixed() -> Vec<Rows> {
        SEEN.with_borrow(|(_, seen)| {
            seen.values()
                .filter(|r| !r.icon.is_empty() && !r.plain.is_empty())
                .cloned()
                .collect()
        })
    }
}
