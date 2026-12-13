//! Support tags: name a group of supports to select, hide or show it
//! together (Cmd+T). A support may carry several
//! tags; they are saved with the project.

use crate::i18n::tr;
use std::collections::{BTreeMap, BTreeSet};

use eframe::egui;
use rs_scene::ParametricSupport;
use serde_json::Value;

use crate::app::App;
use crate::ui_kit::{Button, TextField};
use crate::{rows, theme};

/// Field of a support's extra data that holds its tag names.
const KEY: &str = "rsTags";

pub fn tags_of(s: &ParametricSupport) -> Vec<String> {
    match s.extra.get(KEY) {
        Some(Value::Array(a)) => a
            .iter()
            .filter_map(|v| v.as_str().map(str::to_owned))
            .collect(),
        _ => Vec::new(),
    }
}

fn set_tags(s: &mut ParametricSupport, tags: &BTreeSet<String>) {
    if tags.is_empty() {
        s.extra.remove(KEY);
    } else {
        s.extra.insert(
            KEY.into(),
            Value::Array(tags.iter().cloned().map(Value::String).collect()),
        );
    }
}

/// Every tag in use, with how many supports carry it.
pub fn all_tags(supports: &[ParametricSupport]) -> BTreeMap<String, usize> {
    let mut n = BTreeMap::new();
    for s in supports {
        for t in tags_of(s) {
            *n.entry(t).or_default() += 1;
        }
    }
    n
}

/// Add `tag` to the supports whose ids are in `ids`; returns how many
/// gained it.
pub fn tag(supports: &mut [ParametricSupport], ids: &BTreeSet<String>, tag: &str) -> usize {
    let mut n = 0;
    for s in supports.iter_mut().filter(|s| ids.contains(&s.id)) {
        let mut t: BTreeSet<String> = tags_of(s).into_iter().collect();
        if t.insert(tag.to_owned()) {
            set_tags(s, &t);
            n += 1;
        }
    }
    n
}

/// Take `tag` off the supports whose ids are in `ids`.
pub fn untag(supports: &mut [ParametricSupport], ids: &BTreeSet<String>, tag: &str) {
    for s in supports.iter_mut().filter(|s| ids.contains(&s.id)) {
        let mut t: BTreeSet<String> = tags_of(s).into_iter().collect();
        if t.remove(tag) {
            set_tags(s, &t);
        }
    }
}

/// Take `tag` off every support.
pub fn untag_all(supports: &mut [ParametricSupport], tag: &str) {
    for s in supports.iter_mut() {
        let mut t: BTreeSet<String> = tags_of(s).into_iter().collect();
        if t.remove(tag) {
            set_tags(s, &t);
        }
    }
}

/// Call the tag `old` `new` on every support (joining `new` where it is
/// already in use).
pub fn rename_tag(supports: &mut [ParametricSupport], old: &str, new: &str) {
    for s in supports.iter_mut() {
        let mut t: BTreeSet<String> = tags_of(s).into_iter().collect();
        if t.remove(old) {
            t.insert(new.to_owned());
            set_tags(s, &t);
        }
    }
}

/// True when one of the support's tags is hidden.
pub fn hidden(app: &App, s: &ParametricSupport) -> bool {
    let h = &app.supports.edit.hidden_tags;
    !h.is_empty() && tags_of(s).iter().any(|t| h.contains(t))
}

/// "Tags" section of the Supports panel.
pub fn panel(app: &mut App, ui: &mut egui::Ui) {
    let tags = all_tags(&app.scene.supports);
    let open = app.supports.edit.focus_tag_name;
    theme::fold(ui, "Tags", open, |ui| {
        let n = app.supports.edit.selected.len();
        // The name box and its button are one row.
        crate::settings_search::row(ui, "Tag selected", |ui, _| {
            ui.horizontal(|ui| {
                let width = theme::width_beside_button(ui, tr("Tag selected"));
                let r = TextField::new(&mut app.supports.edit.tag_name)
                    .hint("Tag name")
                    .width(width)
                    .show(ui)
                    .accessible_name(tr("Tag name"));
                if app.supports.edit.focus_tag_name {
                    r.request_focus();
                    app.supports.edit.focus_tag_name = false;
                }
                let name = app.supports.edit.tag_name.trim().to_string();
                let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                let key = crate::keymap::key_text(
                    &app.settings.prefs.shortcuts,
                    crate::keymap::Action::Tag,
                );
                let button = Button::new("Tag selected")
                    .enabled(n > 0 && !name.is_empty())
                    .searched()
                    .show(ui);
                let button = if key.is_empty() {
                    button
                } else {
                    button.on_hover_text(key)
                };
                if (button.clicked() || enter) && n > 0 && !name.is_empty() {
                    app.checkpoint();
                    let ids = app.supports.edit.selected.clone();
                    let k = tag(&mut app.scene.supports, &ids, &name);
                    app.changed();
                    app.supports.edit.tag_name.clear();
                    app.message = Some((
                        crate::i18n::trf("Tagged {} support(s) \"{}\"", &[&k, &name]),
                        false,
                    ));
                }
            })
        });
        if n == 0 {
            rows::note(ui, "Select supports first, then name them.");
        }
        let mut rename = None;
        // The tags themselves: shown with the whole fold.
        crate::settings_search::extra(ui, |ui| {
            for (t, count) in &tags {
                ui.horizontal(|ui| {
                    let target = crate::rename::Target::Tag(t.clone());
                    if crate::rename::field(ui, app, &target, 140.0) {
                        return;
                    }
                    let shown = !app.supports.edit.hidden_tags.contains(t);
                    if ui
                        .add(egui::Label::new(format!("{t} ({count})")).sense(egui::Sense::click()))
                        .on_hover_text(tr("Double-click to rename"))
                        .double_clicked()
                    {
                        rename = Some(target.clone());
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if theme::in_row(Button::new("Rename").show(ui), "Rename", t).clicked() {
                            rename = Some(target.clone());
                        }
                        if theme::in_row(Button::new("Remove").show(ui), "Remove", t)
                            .on_hover_text(tr("Take the tag off; the supports stay"))
                            .clicked()
                        {
                            app.checkpoint();
                            untag_all(&mut app.scene.supports, t);
                            app.supports.edit.hidden_tags.remove(t);
                            app.changed();
                        }
                        let verb = if shown { "Hide" } else { "Show" };
                        if theme::in_row(Button::new(verb).show(ui), verb, t).clicked() {
                            if shown {
                                app.supports.edit.hidden_tags.insert(t.clone());
                            } else {
                                app.supports.edit.hidden_tags.remove(t);
                            }
                        }
                        if theme::in_row(Button::new("Select").show(ui), "Select", t).clicked() {
                            app.supports.edit.selected = app
                                .scene
                                .supports
                                .iter()
                                .filter(|s| tags_of(s).contains(t))
                                .map(|s| s.id.clone())
                                .collect();
                        }
                    });
                });
            }
        });
        if let Some(target) = rename {
            crate::rename::start(app, target);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn support(id: &str) -> ParametricSupport {
        ParametricSupport {
            id: id.into(),
            ..Default::default()
        }
    }

    #[test]
    fn tags_add_list_and_remove() {
        let mut s = vec![support("a"), support("b"), support("c")];
        let ids: BTreeSet<String> = ["a".to_string(), "b".to_string()].into();
        assert_eq!(tag(&mut s, &ids, "chin"), 2);
        assert_eq!(tag(&mut s, &ids, "chin"), 0);
        let one: BTreeSet<String> = ["b".to_string()].into();
        tag(&mut s, &one, "ear");
        assert_eq!(tags_of(&s[1]), vec!["chin".to_string(), "ear".to_string()]);
        let all = all_tags(&s);
        assert_eq!(all.get("chin"), Some(&2));
        assert_eq!(all.get("ear"), Some(&1));
        // Saved with the support.
        let json = serde_json::to_string(&s[1]).unwrap();
        let back: ParametricSupport = serde_json::from_str(&json).unwrap();
        assert_eq!(tags_of(&back), tags_of(&s[1]));
        untag_all(&mut s, "chin");
        assert!(tags_of(&s[0]).is_empty() && !s[0].extra.contains_key(KEY));
        assert_eq!(tags_of(&s[1]), vec!["ear".to_string()]);
    }
}
