//! The window's controls as an agent sees them: every button, field,
//! checkbox, slider and text egui reports to accessibility tools, with its
//! name, value, state and place, in the order a person reads the window.

use std::collections::HashMap;

use eframe::egui::accesskit::{self, Action, NodeId, Role, Toggled, TreeUpdate};
use serde_json::{Value, json};

/// One control or text in the window.
#[derive(Debug, Clone, PartialEq)]
pub struct Control {
    /// What agents name it by: made from its window, role and name (and
    /// which of that name it is), so it stays this control's while the
    /// window changes around it. egui's own numbers go by place: a note
    /// shown above a field would hand its number to the field below.
    pub id: u64,
    /// egui's number for it now, which input for it is sent to.
    pub node: u64,
    pub role: Role,
    pub name: String,
    pub value: Option<String>,
    pub number: Option<f64>,
    /// A number's lowest and highest allowed value.
    pub range: Option<[f64; 2]>,
    pub checked: Option<bool>,
    /// A folded section's header: whether it is open.
    pub expanded: Option<bool>,
    /// The control's tip (shown when the mouse rests on it).
    pub tip: Option<String>,
    /// The keys that do the same, as a menu row shows them ("Cmd+S").
    pub shortcut: Option<String>,
    pub enabled: bool,
    /// Has the keyboard (typing and Space or Enter go to it).
    pub focused: bool,
    /// Window points: left, top, right, bottom.
    pub rect: [f32; 4],
    pub click: bool,
    pub focus: bool,
    pub set_value: bool,
    /// In an open menu, which sits above the rest of the window.
    pub in_menu: bool,
    /// The title of the app window it is in, outside the main one.
    pub window: Option<String>,
}

/// Where a node sits: in a menu, in one of the app's windows.
#[derive(Debug, Clone, Default)]
struct Scope {
    in_menu: bool,
    window: Option<String>,
}

impl Control {
    /// Something a person can act on, not plain text.
    pub fn is_interactive(&self) -> bool {
        self.click || self.focus || self.set_value
    }

    pub fn center(&self) -> [f32; 2] {
        [
            (self.rect[0] + self.rect[2]) / 2.0,
            (self.rect[1] + self.rect[3]) / 2.0,
        ]
    }

    /// What an agent is told about it.
    pub fn to_json(&self) -> Value {
        let mut v = json!({
            "id": self.id,
            "role": role_name(self.role),
            "name": self.name,
        });
        let o = v.as_object_mut().expect("object");
        if let Some(x) = &self.value {
            o.insert("value".into(), json!(x));
        }
        if let Some(x) = self.number {
            o.insert("number".into(), json!(short(x)));
        }
        if let Some([lo, hi]) = self.range {
            o.insert("min".into(), json!(short(lo)));
            o.insert("max".into(), json!(short(hi)));
        }
        if let Some(x) = self.checked {
            o.insert("checked".into(), json!(x));
        }
        if let Some(x) = self.expanded {
            o.insert("expanded".into(), json!(x));
        }
        if let Some(x) = &self.tip {
            o.insert("tip".into(), json!(x));
        }
        if let Some(x) = &self.shortcut {
            o.insert("shortcut".into(), json!(x));
        }
        if !self.enabled {
            o.insert("enabled".into(), json!(false));
        }
        if self.focused {
            o.insert("focused".into(), json!(true));
        }
        if self.in_menu {
            o.insert("in_menu".into(), json!(true));
        }
        if let Some(w) = &self.window {
            o.insert("window".into(), json!(w));
        }
        let r = self.rect.map(|x| x.round());
        o.insert("rect".into(), json!(r));
        v
    }
}

/// A number as an agent reads it: to a millionth, without the last-digit
/// noise of arithmetic (2000, not 1999.9999999999998) and without a
/// minus on zero; very large and very small ones in full.
pub fn short(x: f64) -> f64 {
    if !x.is_finite() || x.abs() >= 1e9 || (x != 0.0 && x.abs() < 1e-6) {
        return x;
    }
    (x * 1e6).round() / 1e6 + 0.0
}

/// [`short`] as text: very large and very small numbers as powers of
/// ten ("1e300"), not hundreds of digits.
pub fn short_text(x: f64) -> String {
    if x.is_finite() && x != 0.0 && (x.abs() >= 1e9 || x.abs() < 1e-6) {
        format!("{x:e}")
    } else {
        short(x).to_string()
    }
}

/// Role names agents read: lower case, words joined by `_`.
pub fn role_name(r: Role) -> String {
    let s = format!("{r:?}");
    let mut out = String::with_capacity(s.len() + 4);
    for (i, c) in s.chars().enumerate() {
        if c.is_uppercase() && i > 0 {
            out.push('_');
        }
        out.extend(c.to_lowercase());
    }
    out
}

/// The latest tree, kept across updates (an update may carry only the
/// nodes that changed).
#[derive(Default)]
pub struct Tree {
    nodes: HashMap<NodeId, accesskit::Node>,
    root: Option<NodeId>,
    focus: Option<NodeId>,
}

impl Tree {
    /// The window has sent its control list at least once.
    pub fn ready(&self) -> bool {
        self.root.is_some()
    }

    pub fn apply(&mut self, update: &TreeUpdate) {
        if let Some(t) = &update.tree {
            self.root = Some(t.root);
        }
        self.focus = Some(update.focus);
        for (id, node) in &update.nodes {
            self.nodes.insert(*id, node.clone());
        }
        // Drop nodes no longer reachable from the root.
        let reachable: std::collections::HashSet<NodeId> = self.walk().into_iter().collect();
        self.nodes.retain(|id, _| reachable.contains(id));
    }

    /// Node ids from the root, depth first (reading order).
    fn walk(&self) -> Vec<NodeId> {
        self.walk_scoped().into_iter().map(|(id, _)| id).collect()
    }

    /// Node ids in reading order, each with where it sits.
    fn walk_scoped(&self) -> Vec<(NodeId, Scope)> {
        let mut out = Vec::new();
        let Some(root) = self.root else { return out };
        let mut stack = vec![(root, Scope::default())];
        while let Some((id, scope)) = stack.pop() {
            let Some(n) = self.nodes.get(&id) else {
                continue;
            };
            let mut below = scope.clone();
            below.in_menu |= n.role() == Role::Menu;
            // The root is the main window; the others are the app's own.
            if n.role() == Role::Window && Some(id) != self.root {
                below.window = Some(n.label().unwrap_or_default().trim().to_string());
            }
            out.push((id, scope));
            stack.extend(n.children().iter().rev().map(|c| (*c, below.clone())));
        }
        out
    }

    /// Nodes a person can act on, in reading order, each with whether it
    /// is in a menu: not scroll bars, nor the strip along a window's title
    /// that moves the window.
    #[cfg(test)]
    fn actionable(&self) -> Vec<(NodeId, Scope)> {
        let mut parent = HashMap::new();
        for (id, n) in &self.nodes {
            for c in n.children() {
                parent.insert(*c, *id);
            }
        }
        // egui's own strip along a window's title, which moves the window
        // when dragged: at the top of the window, inside it. The window's
        // name and buttons are named.
        let title_strip = |id: &NodeId, n: &accesskit::Node| {
            let mut at = *id;
            while let Some(p) = parent.get(&at) {
                at = *p;
                let Some(w) = self.nodes.get(p) else { break };
                if w.role() == Role::Window {
                    let top = |n: &accesskit::Node| n.bounds().map(|b| b.y0.round());
                    return n.role() == Role::Unknown && top(n) == top(w);
                }
            }
            false
        };
        self.walk_scoped()
            .into_iter()
            .filter(|(id, _)| {
                self.nodes.get(id).is_some_and(|n| {
                    (n.supports_action(Action::Click) || n.supports_action(Action::Focus))
                        && n.role() != Role::ScrollBar
                        && !title_strip(id, n)
                })
            })
            .collect()
    }

    /// Controls a person can act on that an agent cannot name: no name,
    /// or a field named only by its unit. Each as its role, rect and the
    /// text inside it.
    #[cfg(test)]
    pub fn unnamed(&self) -> Vec<String> {
        self.actionable()
            .into_iter()
            .filter_map(|(id, _)| {
                let n = self.nodes.get(&id)?;
                let name = self.name(n);
                let named = if holds_value(n.role()) {
                    says_what(&name)
                } else {
                    !name.is_empty() || n.value().is_some()
                };
                if named {
                    return None;
                }
                let r = n.bounds().map(|b| [b.x0, b.y0, b.x1, b.y1].map(f64::round));
                let inside: Vec<String> = self
                    .below(id)
                    .iter()
                    .filter_map(|c| self.nodes.get(c))
                    .filter_map(|c| c.label().or(c.value()).map(str::to_string))
                    .take(3)
                    .collect();
                Some(format!(
                    "{} {name:?} at {r:?} holding {inside:?}",
                    role_name(n.role())
                ))
            })
            .collect()
    }

    /// Names that leave an agent unsure which control is meant: more than
    /// one in the open menu (which [`find`] looks in first), or, with none
    /// there, more than one in one window (an agent names the window when
    /// a name is in several). A slider and number box showing one setting
    /// count once. Each with its window and roles.
    #[cfg(test)]
    pub fn shared_names(&self) -> Vec<String> {
        type Place = (Option<String>, String);
        let mut seen: std::collections::BTreeMap<Place, Vec<(&accesskit::Node, bool)>> =
            Default::default();
        for (id, scope) in self.actionable() {
            let Some(n) = self.nodes.get(&id) else {
                continue;
            };
            // egui names every panel's edge "Resize panel"; agents drag
            // it by its place.
            if n.role() == Role::Splitter {
                continue;
            }
            let name = self.name(n);
            if !name.is_empty() {
                seen.entry((scope.window, name))
                    .or_default()
                    .push((n, scope.in_menu));
            }
        }
        seen.into_iter()
            .filter_map(|((window, name), all)| {
                let menu: Vec<_> = all.iter().filter(|(_, m)| *m).collect();
                let clash: Vec<&accesskit::Node> = if menu.is_empty() {
                    all.iter().map(|(n, _)| *n).collect()
                } else {
                    menu.iter().map(|(n, _)| *n).collect()
                };
                let one_setting = clash.iter().all(|n| holds_value(n.role()))
                    && clash
                        .windows(2)
                        .all(|w| w[0].numeric_value() == w[1].numeric_value());
                (clash.len() > 1 && !one_setting).then(|| {
                    let roles: Vec<String> = clash.iter().map(|n| role_name(n.role())).collect();
                    let place = window
                        .as_deref()
                        .map_or_else(String::new, |w| format!(" in {w}"));
                    format!("{name:?}{place} × {} ({})", roles.len(), roles.join(", "))
                })
            })
            .collect()
    }

    /// Nodes under `id`, depth first.
    #[cfg(test)]
    fn below(&self, id: NodeId) -> Vec<NodeId> {
        let mut out = Vec::new();
        let mut stack: Vec<NodeId> = self
            .nodes
            .get(&id)
            .map(|n| n.children().iter().rev().copied().collect())
            .unwrap_or_default();
        while let Some(c) = stack.pop() {
            out.push(c);
            if let Some(n) = self.nodes.get(&c) {
                stack.extend(n.children().iter().rev().copied());
            }
        }
        out
    }

    /// Every named or valued node, in reading order.
    pub fn controls(&self) -> Vec<Control> {
        let mut seen: HashMap<u64, u64> = HashMap::new();
        self.walk_scoped()
            .into_iter()
            .filter_map(|(id, scope)| {
                let n = self.nodes.get(&id)?;
                let mut c = control(id, n, self.name(n))?;
                c.focused = self.focus == Some(id) && Some(id) != self.root;
                c.in_menu = scope.in_menu;
                c.window = scope.window;
                let kind = stable_id(&c, 0);
                let k = seen.entry(kind).or_default();
                c.id = stable_id(&c, *k);
                *k += 1;
                Some(c)
            })
            .collect()
    }

    /// A node's name: what the labels it points to say, else its own.
    fn name(&self, n: &accesskit::Node) -> String {
        let by: Vec<&str> = n
            .labelled_by()
            .iter()
            .filter_map(|id| self.nodes.get(id))
            .filter_map(|l| l.label().or(l.value()))
            .map(str::trim)
            .collect();
        if by.is_empty() {
            n.label().unwrap_or_default().trim().to_string()
        } else {
            by.join(" ")
        }
    }
}

/// Roles that hold a value a person sets.
#[cfg(test)]
pub fn holds_value(r: Role) -> bool {
    matches!(
        r,
        Role::SpinButton
            | Role::Slider
            | Role::TextInput
            | Role::MultilineTextInput
            | Role::ComboBox
    )
}

/// A field's name says what it is, not only its unit ("mm", "%").
#[cfg(test)]
fn says_what(name: &str) -> bool {
    name.split(|c: char| !c.is_alphabetic())
        .any(|w| w.chars().count() >= 2 && !["mm", "in", "px", "ms", "ml"].contains(&w))
}

/// An agent's id for `c`, the `nth` control of its window, role and
/// name: whole numbers up to 2^53, which every JSON reader keeps exactly.
fn stable_id(c: &Control, nth: u64) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (&c.window, role_name(c.role), &c.name, nth).hash(&mut h);
    h.finish() & ((1 << 53) - 1)
}

fn control(id: NodeId, n: &accesskit::Node, name: String) -> Option<Control> {
    let value = n.value().map(str::to_string);
    let number = n.numeric_value();
    if name.is_empty() && value.is_none() && number.is_none() {
        return None;
    }
    let tip = n.description().map(str::to_string).filter(|t| *t != name);
    let b = n.bounds()?;
    Some(Control {
        id: id.0,
        node: id.0,
        role: n.role(),
        name,
        value,
        number,
        range: n
            .min_numeric_value()
            .zip(n.max_numeric_value())
            .map(|(a, b)| [a, b]),
        checked: n.toggled().map(|t| t == Toggled::True),
        expanded: n.is_expanded(),
        tip,
        shortcut: n.keyboard_shortcut().map(str::to_string),
        enabled: !n.is_disabled(),
        focused: false,
        rect: [b.x0 as f32, b.y0 as f32, b.x1 as f32, b.y1 as f32],
        click: n.supports_action(Action::Click),
        focus: n.supports_action(Action::Focus),
        set_value: n.supports_action(Action::SetValue),
        in_menu: false,
        window: None,
    })
}

/// How an agent names a control: its id, or its name (exact, then
/// ignoring case, then contained, then in its tip), the `nth` match
/// counting from 0. `window` keeps to one of the app's windows ("main" for
/// the main one); a name in several windows needs it. Of controls with
/// one name, those not greyed out come first, and with `wants_value` those
/// that take a value (a check box and the number beside it share a
/// label).
pub fn find<'a>(
    controls: &'a [Control],
    id: Option<u64>,
    name: Option<&str>,
    window: Option<&str>,
    nth: usize,
    wants_value: bool,
) -> Result<&'a Control, String> {
    if let Some(id) = id {
        return controls
            .iter()
            .find(|c| c.id == id)
            .ok_or_else(|| format!("no control with id {id} on screen (read get_controls again)"));
    }
    let Some(name) = name else {
        return Err("give the control's id or name".into());
    };
    if name.trim().is_empty() {
        return Err("the name is empty: give the control's name or id".into());
    }
    let in_window = |c: &Control| match window.map(str::to_lowercase) {
        None => true,
        Some(w) if w == "main" => c.window.is_none(),
        Some(w) => c
            .window
            .as_ref()
            .is_some_and(|t| t.to_lowercase().contains(&w)),
    };
    let lower = name.to_lowercase();
    let tests: [&dyn Fn(&Control) -> bool; 4] = [
        &|c| c.name == name,
        &|c| c.name.to_lowercase() == lower,
        &|c| c.name.to_lowercase().contains(&lower),
        &|c| {
            c.tip
                .as_ref()
                .is_some_and(|t| t.to_lowercase().contains(&lower))
        },
    ];
    for test in tests {
        // Prefer controls a person can act on over plain text, then those
        // in an open menu (it is on top, and a click elsewhere closes it),
        // then the shortest name ("Prepare" finds the "1  Prepare" step
        // before "Prepare everything").
        let rank = |c: &Control| (!c.is_interactive(), !c.in_menu, c.name.len());
        let mut hits: Vec<&Control> = controls
            .iter()
            .filter(|c| in_window(c) && test(c))
            .collect();
        hits.sort_by_key(|c| {
            let (text, outside_menu, len) = rank(c);
            (
                text,
                wants_value && !c.set_value,
                !c.enabled,
                outside_menu,
                len,
            )
        });
        // The best matches in more than one window: say which.
        if let Some(best) = hits.iter().map(|c| rank(c)).min() {
            let mut places: Vec<&str> = hits
                .iter()
                .filter(|c| rank(c) == best)
                .map(|c| c.window.as_deref().unwrap_or("main"))
                .collect();
            places.sort_unstable();
            places.dedup();
            if places.len() > 1 {
                return Err(format!(
                    "{name:?} is in more than one window ({}); give window",
                    places.join(", ")
                ));
            }
        }
        if let Some(c) = hits.get(nth) {
            return Ok(c);
        }
        if !hits.is_empty() {
            return Err(format!(
                "only {} control(s) named {name:?}; nth counts from 0",
                hits.len()
            ));
        }
    }
    let place = window.map_or_else(String::new, |w| format!(" in window {w:?}"));
    // It may be in a section that is folded shut.
    let closed: Vec<&str> = controls
        .iter()
        .filter(|c| c.expanded == Some(false) && in_window(c))
        .map(|c| c.name.as_str())
        .collect();
    let folded = if closed.is_empty() {
        String::new()
    } else {
        format!(
            "; it may be in a closed section, which a click opens: {}",
            closed.join(", ")
        )
    };
    let behind = crate::app::opened_by(name).map_or_else(String::new, |b| {
        format!("; it is inside {b:?}, which a click opens")
    });
    Err(format!(
        "no control named {name:?}{place}{behind}{folded}; get_controls lists what is there"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finding_prefers_the_open_menu_and_asks_which_window() {
        let at = |id: u64, name: &str, window: Option<&str>, in_menu: bool| Control {
            id,
            node: id,
            role: Role::Button,
            name: name.into(),
            value: None,
            number: None,
            range: None,
            checked: None,
            expanded: None,
            tip: None,
            shortcut: None,
            enabled: true,
            focused: false,
            rect: [0.0; 4],
            click: true,
            focus: true,
            set_value: false,
            in_menu,
            window: window.map(str::to_string),
        };
        let all = [
            at(1, "Delete", None, false),
            at(2, "Delete", None, true),
            at(3, "Scale", None, false),
            at(4, "Scale", Some("Batch"), false),
        ];
        let id = |r: Result<&Control, String>| r.map(|c| c.id);
        // The menu is on top: its item is the one meant.
        assert_eq!(id(find(&all, None, Some("Delete"), None, 0, false)), Ok(2));
        // A name in two windows needs the window.
        let e = id(find(&all, None, Some("Scale"), None, 0, false)).unwrap_err();
        assert!(e.contains("Batch") && e.contains("main"), "{e}");
        assert_eq!(
            id(find(&all, None, Some("scale"), Some("batch"), 0, false)),
            Ok(4)
        );
        assert_eq!(
            id(find(&all, None, Some("Scale"), Some("main"), 0, false)),
            Ok(3)
        );
        assert!(find(&all, None, Some("Delete"), Some("Batch"), 0, false).is_err());
    }

    #[test]
    fn role_names_read_as_words() {
        assert_eq!(role_name(Role::Button), "button");
        assert_eq!(role_name(Role::CheckBox), "check_box");
        assert_eq!(role_name(Role::TextInput), "text_input");
    }
}
