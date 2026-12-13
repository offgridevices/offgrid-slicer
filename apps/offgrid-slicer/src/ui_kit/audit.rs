//! Every setting explains itself: each setting control the kit draws (a
//! number field, a check box, a choice on a track, a drop-down list, a
//! slider) notes itself here as it is drawn; a hover card
//! (`explain::on_hover`) notes the control it explains; and a control
//! that is not a setting (a view switch, a tool, a search box) says so
//! with [`not_a_setting`] and why. The test `every_setting_has_a_card`
//! opens every panel and window and fails, naming the control, on a
//! setting with no card. So a new setting cannot slip in unexplained.
//!
//! Outside tests these do nothing.

use eframe::egui;

/// A setting control drawn this frame (tests): what kind, and where.
#[cfg(test)]
#[derive(Clone, Debug)]
pub struct Drawn {
    pub kind: &'static str,
    pub rect: egui::Rect,
}

#[cfg(test)]
#[derive(Clone, Default)]
struct Notes {
    pass: u64,
    settings: Vec<Drawn>,
    covered: Vec<egui::Rect>,
}

#[cfg(test)]
fn key() -> egui::Id {
    egui::Id::unique("settings audit")
}

#[cfg(test)]
fn note(ctx: &egui::Context, add: impl FnOnce(&mut Notes)) {
    let pass = ctx.cumulative_pass_nr();
    ctx.data_mut(|d| {
        let n = d.get_temp_mut_or_default::<Notes>(key());
        if n.pass != pass {
            *n = Notes {
                pass,
                ..Notes::default()
            };
        }
        add(n);
    });
}

thread_local! {
    /// The words of the cards over the rows being drawn, innermost last.
    static WORDS: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// While `draw` runs, every setting control drawn takes `words` as its
/// description: a card over a whole row (`explain::row`) is read by
/// screen readers and agents on each control in it.
pub fn describing<R>(words: String, draw: impl FnOnce() -> R) -> R {
    WORDS.with_borrow_mut(|w| w.push(words));
    let r = draw();
    WORDS.with_borrow_mut(|w| w.pop());
    r
}

/// A setting control of `kind` was drawn (the kit's components).
pub(crate) fn setting(r: &egui::Response, kind: &'static str) {
    if r.rect != egui::Rect::NOTHING
        && let Some(words) = WORDS.with_borrow(|w| w.last().cloned())
    {
        r.ctx
            .accesskit_node_builder(r.id, |n| n.set_description(words));
    }
    #[cfg(test)]
    if r.rect.is_positive() {
        let rect = r.rect;
        note(&r.ctx, |n| n.settings.push(Drawn { kind, rect }));
    }
    #[cfg(not(test))]
    let _ = (r, kind);
}

/// `r` has a hover card that explains it (`explain::on_hover`).
pub fn explained(r: &egui::Response) {
    #[cfg(test)]
    {
        let rect = r.rect;
        note(&r.ctx, |n| n.covered.push(rect));
    }
    #[cfg(not(test))]
    let _ = r;
}

/// `r` is drawn with a setting's control but changes no setting (a view
/// switch, a tool, which item a list edits): it needs no card, for the
/// reason `why`.
pub fn not_a_setting(r: egui::Response, why: &'static str) -> egui::Response {
    let _ = why;
    explained(&r);
    r
}

/// The settings drawn last frame that nothing explains (tests).
#[cfg(test)]
pub fn unexplained(ctx: &egui::Context) -> Vec<Drawn> {
    let last = ctx.cumulative_pass_nr().saturating_sub(1);
    let Some(n) = ctx
        .data(|d| d.get_temp::<Notes>(key()))
        .filter(|n| n.pass >= last)
    else {
        return Vec::new();
    };
    n.settings
        .into_iter()
        .filter(|s| {
            let area = s.rect.area();
            !n.covered
                .iter()
                .any(|c| c.intersect(s.rect).area() >= 0.5 * area)
        })
        .collect()
}

/// How many settings were drawn last frame (tests).
#[cfg(test)]
pub fn drawn(ctx: &egui::Context) -> usize {
    let last = ctx.cumulative_pass_nr().saturating_sub(1);
    ctx.data(|d| d.get_temp::<Notes>(key()))
        .filter(|n| n.pass >= last)
        .map_or(0, |n| n.settings.len())
}
