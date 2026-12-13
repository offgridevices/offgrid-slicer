//! Letters typed with no field to type into: a word, not shortcuts.
//!
//! Every letter is a one-key shortcut (P prepares everything, S picks the
//! scale tool, A arranges, L lays flat, …), so "supports" typed while no
//! field has the keyboard would run eight of them. Here, a letter pressed
//! on its own is held back for [`BURST_S`]: when no other letter follows
//! in that time it runs as its shortcut; when one does, the letters are a
//! word and none of them runs. On the Prepare step the word goes to the
//! settings search, every letter of it, and the search has the keyboard
//! from then on. Letters that keep coming that fast after a word belong to
//! it too. Keys an agent presses are meant: they act at once.

use eframe::egui::{self, Event, Key, Modifiers};

use crate::app::{App, Screen};

/// Two letters this close together (seconds) are typing; a letter on its
/// own runs as its shortcut this long after it was pressed.
pub const BURST_S: f64 = 0.3;

/// A letter held back, and when the last letter of a word came.
#[derive(Default)]
pub struct Typing {
    held: Option<Held>,
    word_at: Option<f64>,
}

struct Held {
    at: f64,
    key: Key,
    physical_key: Option<Key>,
    modifiers: Modifiers,
    /// What it typed (its text event): the start of a word if one follows.
    text: String,
}

/// A letter key going down, without Cmd, Control or Option.
fn letter(e: &Event) -> bool {
    matches!(e, Event::Key { key, pressed: true, repeat: false, modifiers, .. }
        if !modifiers.command && !modifiers.ctrl && !modifiers.alt && is_letter(*key))
}

fn is_letter(key: Key) -> bool {
    let name = key.name();
    name.len() == 1 && name.as_bytes()[0].is_ascii_alphabetic()
}

/// Before the shortcuts are read, each frame no field has the keyboard:
/// hold a lone letter back, give back one that stood alone long enough,
/// and take letters that are typing out of the input (see the module's
/// notes).
pub fn intercept(app: &mut App, ctx: &egui::Context) {
    if crate::agent::input_from_agent() {
        return;
    }
    let (now, letters, text) = ctx.input(|i| {
        let text: String = i
            .events
            .iter()
            .filter_map(|e| match e {
                Event::Text(t) => Some(t.as_str()),
                _ => None,
            })
            .collect();
        let letters: Vec<Event> = i.events.iter().filter(|e| letter(e)).cloned().collect();
        (i.time, letters, text)
    });
    let typing = &mut app.typing;
    let in_word = typing.word_at.is_some_and(|at| now - at < BURST_S);
    if letters.is_empty() {
        // A letter that stood alone long enough: its shortcut runs now.
        if let Some(h) = typing.held.take_if(|h| now - h.at >= BURST_S) {
            ctx.input_mut(|i| {
                i.events.insert(
                    0,
                    Event::Key {
                        key: h.key,
                        physical_key: h.physical_key,
                        pressed: true,
                        repeat: false,
                        modifiers: h.modifiers,
                    },
                );
            });
        } else if let Some(h) = &typing.held {
            let left = (BURST_S - (now - h.at)).max(0.0);
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(left));
        }
        return;
    }
    // No letter of this frame runs a shortcut now: it is held, or typed.
    ctx.input_mut(|i| {
        i.events
            .retain(|e| !letter(e) && !matches!(e, Event::Text(_)))
    });
    let held = typing.held.take();
    if let (
        [
            Event::Key {
                key,
                physical_key,
                modifiers,
                ..
            },
        ],
        None,
        false,
    ) = (letters.as_slice(), &held, in_word)
    {
        typing.held = Some(Held {
            at: now,
            key: *key,
            physical_key: *physical_key,
            modifiers: *modifiers,
            text,
        });
        ctx.request_repaint_after(std::time::Duration::from_secs_f64(BURST_S));
        return;
    }
    // Typing: a held letter starts the word, this frame's letters go on.
    let mut word = held.map(|h| h.text).unwrap_or_default();
    word.push_str(&text);
    typing.word_at = Some(now);
    if app.screen == Screen::Prepare {
        app.search.type_in(&word);
    }
}

/// A field has the keyboard, or a pop-up or a key being chosen does: a
/// letter held back is not run later.
pub fn drop_held(app: &mut App) {
    app.typing.held = None;
}

/// Whether a P is held back, about to prepare everything.
pub fn p_waiting(app: &App) -> bool {
    app.typing.held.as_ref().is_some_and(|h| h.key == Key::P)
}
