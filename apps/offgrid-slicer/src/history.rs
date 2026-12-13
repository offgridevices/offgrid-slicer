//! Edit › History: every undo step by name, newest last; clicking one goes
//! straight to the plate as it was after that step. Names come from
//! comparing the plate before and after a step, so every undoable action
//! gets one.

use crate::i18n::tr;
use eframe::egui;
use rs_scene::{ObjectKind, Scene};

use crate::app::App;
use crate::ui_kit::{Button, Look, Text};

/// Plain words for what changed from `a` to `b`.
/// A step that changed nothing in the scene.
pub const NO_CHANGE: &str = "No change";

pub fn describe(a: &Scene, b: &Scene) -> String {
    let models = |s: &Scene| -> Vec<u64> {
        s.objects
            .iter()
            .filter(|o| o.kind == ObjectKind::Model)
            .map(|o| o.id)
            .collect()
    };
    let (ma, mb) = (models(a), models(b));
    let kind_of = |s: &Scene, id: u64| s.object(id).map(|o| o.kind);
    if let Some(o) = b
        .objects
        .iter()
        .find(|o| kind_of(a, o.id).is_some_and(|k| k != o.kind))
    {
        return if o.kind == ObjectKind::Hole {
            crate::i18n::trf("Make {} a hole", &[&o.name])
        } else {
            crate::i18n::trf("Make {} a model", &[&o.name])
        };
    }
    let name = |s: &Scene, id: u64| s.object(id).map_or_else(String::new, |o| o.name.clone());
    let added: Vec<u64> = mb.iter().copied().filter(|id| !ma.contains(id)).collect();
    let removed: Vec<u64> = ma.iter().copied().filter(|id| !mb.contains(id)).collect();
    let several = |verb: &str, ids: &[u64], s: &Scene| match ids {
        [one] => format!("{verb} {}", name(s, *one)),
        _ => format!("{verb} {} models", ids.len()),
    };
    match (added.is_empty(), removed.is_empty()) {
        (false, true) => return several("Add", &added, b),
        (true, false) => return several("Delete", &removed, a),
        (false, false) if added.len() == 1 => {
            return crate::i18n::trf("Combine into {}", &[&name(b, added[0])]);
        }
        (false, false) => return crate::i18n::trf("Replace with {} models", &[&added.len()]),
        (true, true) => {}
    }
    let (sa, sb) = (a.supports.len(), b.supports.len());
    if sb > sa {
        return crate::i18n::trf("Add {} support(s)", &[&(sb - sa)]);
    }
    if sb < sa {
        return crate::i18n::trf("Remove {} support(s)", &[&(sa - sb)]);
    }
    if a.supports != b.supports {
        return "Edit supports".into();
    }
    let both: Vec<(&rs_scene::SceneObject, &rs_scene::SceneObject)> = b
        .objects
        .iter()
        .filter_map(|o| a.object(o.id).map(|p| (p, o)))
        .collect();
    let changed =
        |f: &dyn Fn(&rs_scene::SceneObject, &rs_scene::SceneObject) -> bool| -> Vec<String> {
            both.iter()
                .filter(|(p, o)| o.kind == ObjectKind::Model && f(p, o))
                .map(|(_, o)| o.name.clone())
                .collect()
        };
    let list = |verb: &str, names: Vec<String>| match names.as_slice() {
        [one] => Some(format!("{verb} {one}")),
        [] => None,
        many => Some(format!("{verb} {} models", many.len())),
    };
    let holes = |s: &Scene| {
        s.objects
            .iter()
            .filter(|o| o.kind == ObjectKind::Hole)
            .count()
    };
    let (ha, hb) = (holes(a), holes(b));
    if hb != ha {
        return if hb > ha {
            crate::i18n::trf("Add {} drain hole(s)", &[&(hb - ha)])
        } else {
            crate::i18n::trf("Remove {} drain hole(s)", &[&(ha - hb)])
        };
    }
    if let Some(s) = list(
        "Change the shape of",
        changed(&|p, o| !std::sync::Arc::ptr_eq(&p.mesh, &o.mesh)),
    )
    .or_else(|| {
        list(
            "Hollow",
            changed(&|p, o| p.hollow_inner.is_none() && o.hollow_inner.is_some()),
        )
    })
    .or_else(|| {
        list(
            "Fill in",
            changed(&|p, o| p.hollow_inner.is_some() && o.hollow_inner.is_none()),
        )
    })
    .or_else(|| {
        list(
            "Change the solid areas of",
            changed(&|p, o| p.hollow_blockers != o.hollow_blockers),
        )
    })
    .or_else(|| {
        list(
            "Hollow inside while slicing:",
            changed(&|p, o| p.interior != o.interior),
        )
    })
    .or_else(|| list("Move", changed(&|p, o| p.transform != o.transform)))
    .or_else(|| list("Show or hide", changed(&|p, o| p.visible != o.visible)))
    .or_else(|| list("Rename", changed(&|p, o| p.name != o.name)))
    .or_else(|| list("Note on", changed(&|p, o| p.note != o.note)))
    {
        return s;
    }
    let order = |s: &Scene| s.objects.iter().map(|o| o.id).collect::<Vec<_>>();
    if order(a) != order(b) {
        return "Reorder the list".into();
    }
    // Comparing whole scenes would compare every mesh point by point; the
    // checks above already cover objects, supports and order.
    if a.printer != b.printer || a.resin != b.resin {
        return "Change printer or resin".into();
    }
    NO_CHANGE.into()
}

/// The history window.
pub fn window(app: &mut App, ctx: &egui::Context) {
    if !app.show_history {
        return;
    }
    let mut open = true;
    let mut jump = 0isize;
    let entries = app.history();
    egui::Window::new(tr("History"))
        .default_pos(crate::layout::WINDOW_POS)
        .open(&mut open)
        .default_width(240.0)
        .resizable(true)
        .collapsible(false)
        .show(ctx, |ui| {
            if entries.len() <= 1 {
                ui.label(Text::muted(tr("Nothing to undo yet")));
                return;
            }
            egui::ScrollArea::vertical()
                .max_height(360.0)
                .show(ui, |ui| {
                    for (label, steps) in &entries {
                        let text = match steps.cmp(&0) {
                            std::cmp::Ordering::Equal => Text::ink(tr(label)).strong(),
                            std::cmp::Ordering::Greater => Text::muted(tr(label)),
                            std::cmp::Ordering::Less => Text::body(tr(label)),
                        };
                        if Button::words(text)
                            .look(Look::Item)
                            .selected(*steps == 0)
                            .show(ui)
                            .on_hover_text(tr("Go to the plate as it was after this"))
                            .clicked()
                        {
                            jump = *steps;
                        }
                    }
                });
            ui.label(Text::help(tr(
                "Grey steps were undone; click one to redo up to it.",
            )));
        });
    app.show_history = open;
    app.jump_history(jump);
}
