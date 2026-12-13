//! The number fields, one kind for the whole app. A value changes when it
//! is dragged sideways (right raises it, left lowers it), typed, stepped
//! with the arrow keys or set by an agent. Dragging up or down never
//! changes it: a hand moving down the panel can no longer nudge a setting
//! it passes over. A drag's way is decided from its first few points, and
//! a mostly-upright one leaves the value alone to the end. The mouse wheel
//! over a field scrolls the panel, as it does anywhere else.
//!
//! Its digits all take the width of the widest one ([`figures`]), shown and
//! while typed, so a number changing under a drag does not jiggle and
//! numbers in a column line up digit by digit. SF Pro's own tabular figures
//! are an OpenType feature egui cannot switch on.
//!
//! It is drawn as egui's `DragValue` is (its button and text box, its
//! class, its id, its agent actions), so it looks and answers agents the
//! same; only the drag and the figures are its own.

use std::ops::RangeInclusive;

use eframe::egui::{
    self, Atom, Atoms, Button, Color32, CursorIcon, FontId, Key, Modifiers, Response, Sense,
    TextEdit, TextWrapMode, Ui, Vec2, Widget, WidgetInfo,
    class::HasClasses as _,
    emath::{self, Numeric},
    text::{LayoutJob, TextFormat},
};

/// How far a drag moves, in points, before its way is decided.
const DECIDE_PTS: f32 = 4.0;

/// Which way a drag on a field goes.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Way {
    /// Not yet far enough to tell: how far it has come.
    Deciding(Vec2),
    /// Mostly sideways: sideways movement changes the value.
    Sideways,
    /// Mostly up or down: nothing changes the value.
    Upright,
}

impl Way {
    /// The sideways movement, of this frame's movement `d`, that changes the
    /// value. Deciding on sideways counts all the sideways movement so far,
    /// so none of the hand's movement is lost.
    fn step(&mut self, d: Vec2) -> f32 {
        match *self {
            Way::Deciding(so_far) => {
                let so_far = so_far + d;
                if so_far.length() < DECIDE_PTS {
                    *self = Way::Deciding(so_far);
                    0.0
                } else if so_far.x.abs() > so_far.y.abs() {
                    *self = Way::Sideways;
                    so_far.x
                } else {
                    *self = Way::Upright;
                    0.0
                }
            }
            Way::Sideways => d.x,
            Way::Upright => 0.0,
        }
    }
}

/// What has been typed into a field being edited, kept between frames (it
/// may not be a number yet, e.g. `"1."`), with the value it was typed
/// over: when something else changes the value, the typing is stale.
#[derive(Clone, Default)]
struct Typing {
    text: String,
    value: f64,
}

type Parser<'a> = Box<dyn 'a + Fn(&str) -> Option<f64>>;
type Formatter<'a> = Box<dyn 'a + Fn(f64, RangeInclusive<usize>) -> String>;

/// A number field.
#[must_use = "a field draws only when added"]
pub struct NumberField<'a> {
    get_set: Box<dyn 'a + FnMut(Option<f64>) -> f64>,
    speed: f64,
    range: RangeInclusive<f64>,
    clamp_existing_to_range: bool,
    prefix: String,
    suffix: String,
    max_decimals: Option<usize>,
    parser: Option<Parser<'a>>,
    formatter: Option<Formatter<'a>>,
}

impl<'a> NumberField<'a> {
    /// A field for `value`. Whole numbers step by one, a quarter per point
    /// dragged.
    pub fn new<N: Numeric>(value: &'a mut N) -> Self {
        let n = Self {
            get_set: Box::new(move |set| {
                if let Some(v) = set {
                    *value = N::from_f64(v);
                }
                value.to_f64()
            }),
            speed: 1.0,
            range: f64::NEG_INFINITY..=f64::INFINITY,
            clamp_existing_to_range: true,
            prefix: String::new(),
            suffix: String::new(),
            max_decimals: None,
            parser: None,
            formatter: None,
        };
        if N::INTEGRAL {
            n.max_decimals(0).range(N::MIN..=N::MAX).speed(0.25)
        } else {
            n
        }
    }

    /// How much the value changes per point dragged sideways (a tenth of it
    /// with Shift held).
    pub fn speed(mut self, speed: impl Into<f64>) -> Self {
        self.speed = speed.into();
        self
    }

    /// The values a drag, the arrow keys or typing may reach.
    pub fn range<N: Numeric>(mut self, range: RangeInclusive<N>) -> Self {
        self.range = range.start().to_f64()..=range.end().to_f64();
        self
    }

    /// Whether a value already outside the range is pulled into it (yes
    /// unless told; a value that came with a file may stay until changed).
    pub fn clamp_existing_to_range(mut self, clamp: bool) -> Self {
        self.clamp_existing_to_range = clamp;
        self
    }

    /// Words before the number; with the suffix, the field's name.
    pub fn prefix(mut self, prefix: impl Into<String>) -> Self {
        self.prefix = prefix.into();
        self
    }

    /// Words after the number, such as its unit.
    pub fn suffix(mut self, suffix: impl Into<String>) -> Self {
        self.suffix = suffix.into();
        self
    }

    pub fn max_decimals(mut self, n: usize) -> Self {
        self.max_decimals = Some(n);
        self
    }

    pub fn custom_parser(mut self, parser: impl 'a + Fn(&str) -> Option<f64>) -> Self {
        self.parser = Some(Box::new(parser));
        self
    }

    pub fn custom_formatter(
        mut self,
        formatter: impl 'a + Fn(f64, RangeInclusive<usize>) -> String,
    ) -> Self {
        self.formatter = Some(Box::new(formatter));
        self
    }
}

impl Widget for NumberField<'_> {
    fn ui(self, ui: &mut Ui) -> Response {
        let r = self.draw(ui);
        super::audit::setting(&r, "number field");
        r
    }
}

impl NumberField<'_> {
    fn draw(self, ui: &mut Ui) -> Response {
        let Self {
            mut get_set,
            speed,
            range,
            clamp_existing_to_range,
            prefix,
            suffix,
            max_decimals,
            parser,
            formatter,
        } = self;
        let parse = |text: &str| match &parser {
            Some(p) => p(text),
            None => default_parse(text),
        };
        let clamp = |v: f64| clamp_to(v, &range);

        // The prefix and suffix are the value's visible name.
        let name = {
            let parts: Vec<&str> = [prefix.trim(), suffix.trim()]
                .into_iter()
                .filter(|p| !p.is_empty())
                .collect();
            (!parts.is_empty()).then(|| parts.join(" "))
        };

        // The same id whether shown or typed in: the one egui gives the next
        // widget on this `ui`.
        let id = ui.next_auto_id();
        let way_id = id.with("number_way");
        let focus_id = id.with("number_focus");
        let slow = ui.input(|i| i.modifiers.shift_only()) && ui.ctx().is_being_dragged(id);
        let typing = ui.is_enabled()
            && ui.memory_mut(|m| {
                m.interested_in_focus(id, ui.layer_id());
                m.has_focus(id)
            });
        // Whether it was being typed in last frame: typing starts or ends.
        let was_typing = ui.data_mut(|d| {
            let was = d.get_temp::<bool>(focus_id) == Some(true);
            d.insert_temp(focus_id, typing);
            was
        });
        let gained = typing && !was_typing;
        let lost = !typing && was_typing;
        if gained {
            ui.data_mut(|d| d.remove::<Typing>(id));
        }

        let old = get_set(None);
        let mut value = old;
        let aim = f64::from(ui.input(|i| i.aim_radius()));
        let auto_decimals = (aim / speed.abs()).log10().ceil().clamp(0.0, 15.0) as usize;
        let auto_decimals = auto_decimals + usize::from(slow);
        let max_decimals = max_decimals.unwrap_or(auto_decimals + 2);
        let auto_decimals = auto_decimals.min(max_decimals);

        // Up and Down step it while typing (Left and Right move the caret);
        // agents step it or set it.
        let steps = ui.input_mut(|i| {
            use egui::accesskit::Action;
            let mut n = 0.0;
            if typing {
                n += i.count_and_consume_key(Modifiers::NONE, Key::ArrowUp) as f64
                    - i.count_and_consume_key(Modifiers::NONE, Key::ArrowDown) as f64;
            }
            n + i.num_accesskit_action_requests(id, Action::Increment) as f64
                - i.num_accesskit_action_requests(id, Action::Decrement) as f64
        });
        ui.input(|i| {
            use egui::accesskit::{Action, ActionData};
            for r in i.accesskit_action_requests(id, Action::SetValue) {
                if let Some(ActionData::NumericValue(v)) = r.data {
                    value = v;
                }
            }
        });
        if clamp_existing_to_range {
            value = clamp(value);
        }
        if steps != 0.0 {
            value = emath::round_to_decimals(value + speed * steps, auto_decimals);
        }
        if old != value {
            get_set(Some(value));
            ui.data_mut(|d| d.remove::<Typing>(id));
        }

        let shown = match &formatter {
            _ if super::standing_in() => super::BLANK.to_string(),
            Some(f) => f(value, auto_decimals..=max_decimals),
            None => ui
                .style()
                .number_formatter
                .format(value, auto_decimals..=max_decimals),
        };
        let font = ui
            .style()
            .override_font_id
            .clone()
            .unwrap_or_else(|| ui.style().drag_value_text_style.resolve(ui.style()));
        let ink = ui
            .visuals()
            .override_text_color
            .unwrap_or(Color32::PLACEHOLDER);
        let valign = ui.text_valign();
        let classes = egui::class::Classes::default().with_class(egui::DragValue::CLASS);
        let min_size = ui.spacing().interact_size;

        // Typing ended last frame: take what was typed (Esc leaves the value).
        if lost {
            let typed = ui.data_mut(|d| d.remove_temp::<Typing>(id));
            let cancelled = ui.input(|i| i.key_pressed(Key::Escape));
            if !cancelled
                && let Some(t) = typed.filter(|t| t.value == old)
                && let Some(v) = parse(&t.text)
            {
                get_set(Some(clamp(v)));
            }
        }

        let mut response = if typing {
            let mut text = ui
                .data_mut(|d| d.remove_temp::<Typing>(id))
                .filter(|t| t.value == old)
                .map_or_else(|| shown.clone(), |t| t.text);
            let mut layouter = |ui: &Ui, buf: &dyn egui::TextBuffer, wrap: f32| {
                let mut job = figures(ui.ctx(), buf.as_str(), font.clone(), ink, valign);
                job.wrap.max_width = wrap;
                ui.ctx().fonts_mut(|f| f.layout_job(job))
            };
            let mut edit = TextEdit::singleline(&mut text)
                .clip_text(false)
                .align(ui.layout().align2())
                .min_size(min_size)
                .id(id)
                .desired_width(0.0)
                .layouter(&mut layouter);
            *edit.classes_mut() = classes;
            let mut r = ui.add(edit);
            if gained {
                super::select_all(ui.ctx(), r.id, &text);
            }
            // Each key typed counts at once (as egui's field does by default).
            if r.changed()
                && let Some(v) = parse(&text)
            {
                get_set(Some(clamp(v)));
            }
            // Typing changes the field only when the value changes (below).
            r.flags.remove(egui::response::Flags::CHANGED);
            let typed = Typing {
                text,
                value: get_set(None),
            };
            ui.data_mut(|d| d.insert_temp(id, typed));
            r
        } else {
            let mut atoms = Atoms::default();
            if !prefix.is_empty() {
                atoms.push_right(Atom::from(prefix.clone()));
            }
            atoms.push_right(Atom::from(egui::WidgetText::from(figures(
                ui.ctx(),
                &shown,
                font.clone(),
                ink,
                valign,
            ))));
            if !suffix.is_empty() {
                atoms.push_right(Atom::from(suffix.clone()));
            }
            let mut button = Button::new(atoms)
                .wrap_mode(TextWrapMode::Extend)
                .sense(Sense::click_and_drag())
                .gap(0.0)
                .min_size(min_size);
            *button.classes_mut() = classes;
            let r = ui.add(button);
            if ui.input(|i| i.pointer.any_pressed() || i.pointer.any_released()) {
                // A press or a release starts a drag afresh.
                ui.data_mut(|d| {
                    d.remove::<f64>(id);
                    d.remove::<Way>(way_id);
                });
            }
            if r.clicked() {
                ui.data_mut(|d| d.remove::<Typing>(id));
                ui.memory_mut(|m| m.request_focus(id));
                super::select_all(ui.ctx(), r.id, &shown);
            } else if r.dragged() {
                let mut way = ui
                    .data(|d| d.get_temp::<Way>(way_id))
                    .unwrap_or(Way::Deciding(Vec2::ZERO));
                let sideways = way.step(r.drag_delta());
                ui.data_mut(|d| d.insert_temp(way_id, way));
                let speed = if slow { speed / 10.0 } else { speed };
                let change = f64::from(sideways) * speed;
                if change != 0.0 {
                    // The unrounded value the drag has reached, so slow
                    // movement adds up.
                    let precise = ui.data(|d| d.get_temp::<f64>(id)).unwrap_or(value) + change;
                    let aim = aim * speed;
                    let near = emath::smart_aim::best_in_range_f64(precise - aim, precise + aim);
                    get_set(Some(clamp(emath::round_to_decimals(near, auto_decimals))));
                    ui.data_mut(|d| d.insert_temp(id, precise));
                }
            } else {
                ui.data_mut(|d| d.remove::<Way>(way_id));
            }
            r
        };
        // A left-right arrow, also at either end of the range, says which way
        // to drag.
        if response.dragged() || (response.hovered() && !response.has_focus()) {
            ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal);
        }

        if get_set(None) != old {
            response.mark_changed();
        }
        response.widget_info(|| WidgetInfo::drag_value(ui.is_enabled(), value));
        ui.ctx().accesskit_node_builder(response.id, |b| {
            use egui::accesskit::Action;
            if range.start().is_finite() {
                b.set_min_numeric_value(*range.start());
            }
            if range.end().is_finite() {
                b.set_max_numeric_value(*range.end());
            }
            b.set_numeric_value_step(speed);
            b.add_action(Action::SetValue);
            if value < *range.end() {
                b.add_action(Action::Increment);
            }
            if value > *range.start() {
                b.add_action(Action::Decrement);
            }
            b.clear_label();
            if let Some(name) = &name {
                b.set_label(name.clone());
            }
            // The value as words while shown (typing shows its own).
            if !typing {
                b.set_value(format!("{prefix}{shown}{suffix}"));
            }
        });
        response
    }
}

/// `text` laid out with every digit as wide as the font's widest: each
/// digit sits centred in a cell of that width, other characters as they
/// are. In `ink` (`PLACEHOLDER` takes the widget's own colour).
pub fn figures(
    ctx: &egui::Context,
    text: &str,
    font: FontId,
    ink: Color32,
    valign: egui::Align,
) -> LayoutJob {
    let widths: [f32; 10] = ctx
        .fonts_mut(|f| std::array::from_fn(|d| f.glyph_width(&font, char::from(b'0' + d as u8))));
    let cell = widths.iter().copied().fold(0.0, f32::max);
    let format = TextFormat {
        font_id: font,
        color: ink,
        valign,
        ..Default::default()
    };
    let mut job = LayoutJob::default();
    // Half a digit's spare room goes before it, half after (carried to the
    // next character, or to an empty last section). Each character is its
    // own section, so its room is its own.
    let mut carried = 0.0;
    let mut buf = [0; 4];
    for c in text.chars() {
        let mut leading = carried;
        carried = 0.0;
        if let Some(d) = c.to_digit(10) {
            let spare = cell - widths[d as usize];
            leading += spare / 2.0;
            carried = spare / 2.0;
        }
        job.append(c.encode_utf8(&mut buf), leading, format.clone());
    }
    if carried > 0.0 {
        job.append("", carried, format);
    }
    job
}

/// egui's reading of a typed number: spaces anywhere are ignored and the
/// minus sign (U+2212) is a minus.
fn default_parse(text: &str) -> Option<f64> {
    text.chars()
        .filter(|c| !c.is_whitespace())
        .map(|c| if c == '−' { '-' } else { c })
        .collect::<String>()
        .parse()
        .ok()
}

/// `v` kept to `range`, either way round, with -0 and the ends exact.
fn clamp_to(v: f64, range: &RangeInclusive<f64>) -> f64 {
    let (mut lo, mut hi) = (*range.start(), *range.end());
    if lo.total_cmp(&hi).is_gt() {
        (lo, hi) = (hi, lo);
    }
    if v.total_cmp(&lo).is_le() {
        lo
    } else if v.total_cmp(&hi).is_ge() {
        hi
    } else {
        v
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_drag_is_decided_from_its_first_points() {
        let mut w = Way::Deciding(Vec2::ZERO);
        assert_eq!(w.step(Vec2::new(1.0, 1.0)), 0.0);
        assert_eq!(w.step(Vec2::new(2.0, -1.0)), 0.0);
        // 4 points out, mostly sideways: all the sideways movement counts.
        assert_eq!(w.step(Vec2::new(1.5, 0.5)), 4.5);
        assert_eq!(w, Way::Sideways);
        // From then on only sideways movement counts.
        assert_eq!(w.step(Vec2::new(-2.0, 30.0)), -2.0);

        let mut up = Way::Deciding(Vec2::ZERO);
        assert_eq!(up.step(Vec2::new(3.0, 3.0)), 0.0);
        assert_eq!(up, Way::Upright, "45 degrees is not sideways");
        assert_eq!(up.step(Vec2::new(50.0, 0.0)), 0.0);
    }

    #[test]
    fn every_digit_takes_one_cell() {
        let ctx = egui::Context::default();
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            let font = FontId::proportional(13.0);
            let width = |s: &str| {
                let job = figures(
                    ui.ctx(),
                    s,
                    font.clone(),
                    Color32::WHITE,
                    egui::Align::Center,
                );
                ui.ctx().fonts_mut(|f| f.layout_job(job)).size().x
            };
            let ones = width("1111");
            assert!(
                (ones - width("8888")).abs() < 0.01,
                "{ones} vs {}",
                width("8888")
            );
            assert!((width("10.5") - width("98.0")).abs() < 0.01);
            assert!(width("1111") > width("1"), "the cells add up");
        });
        out.textures_delta.clear();
    }

    #[test]
    fn typed_numbers_read_as_egui_reads_them() {
        assert_eq!(default_parse(" 1 234.5 "), Some(1234.5));
        assert_eq!(default_parse("−1.5"), Some(-1.5));
        assert_eq!(clamp_to(-0.0, &(0.0..=1.0)).to_bits(), 0.0f64.to_bits());
        assert_eq!(clamp_to(5.0, &(10.0..=1.0)), 5.0);
        assert_eq!(clamp_to(25.0, &(-1.0..=15.0)), 15.0);
    }
}
