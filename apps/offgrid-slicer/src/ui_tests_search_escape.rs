//! Esc in the windows with a search box (Printer list, Model library,
//! Print journal): the first clears what was typed, the next closes the
//! window, by key or by an agent's key, even with the box being typed in.
//! With nothing typed one Esc closes it. Only the window: the model stays
//! selected.

use eframe::egui::{Key, Modifiers};
use serde_json::json;

use crate::app::App;
use crate::ui_tests::Harness;

/// One window with a search box: how to open it, whether it is open, its
/// search, and how to click into the box.
struct Window {
    name: &'static str,
    open: fn(&mut Harness),
    is_open: fn(&App) -> bool,
    query: fn(&App) -> &str,
    click_box: fn(&mut Harness),
}

fn windows() -> [Window; 3] {
    [
        Window {
            name: "Printer list",
            open: |h| h.app.printer_list.open = true,
            is_open: |a| a.printer_list.open,
            query: |a| &a.printer_list.query,
            click_box: |h| h.click("Search printers"),
        },
        Window {
            name: "Model library",
            open: |h| {
                let dir =
                    std::env::temp_dir().join(format!("rs-escape-library-{}", std::process::id()));
                std::fs::create_dir_all(&dir).unwrap();
                h.app.settings.prefs.library_dir = Some(dir);
                h.app.library.open = true;
            },
            is_open: |a| a.library.open,
            query: |a| a.library.filter(),
            click_box: |h| h.click("Search models"),
        },
        Window {
            name: "Print journal",
            open: |h| h.app.journal.open = true,
            is_open: |a| a.journal.open,
            query: |a| &a.journal.find,
            click_box: |h| h.click("Find in the journal"),
        },
    ]
}

#[test]
fn escape_clears_the_search_then_closes_the_window() {
    for w in windows() {
        let mut h = Harness::new();
        h.add_tee();
        h.settle();
        let selected = h.app.selected;
        assert!(selected.is_some());

        // Typing in the box: the first Esc clears it, the box still ready.
        (w.open)(&mut h);
        h.settle();
        (w.click_box)(&mut h);
        h.settle();
        assert!(h.ctx.text_edit_focused(), "{}: box not focused", w.name);
        h.type_text("zz");
        h.settle();
        assert_eq!((w.query)(&h.app), "zz", "{}", w.name);
        h.key(Modifiers::NONE, Key::Escape);
        h.settle();
        assert_eq!((w.query)(&h.app), "", "{}: Esc clears the search", w.name);
        assert!((w.is_open)(&h.app), "{}: still open", w.name);
        assert!(h.ctx.text_edit_focused(), "{}: box still ready", w.name);
        // The next closes it, and only it.
        h.key(Modifiers::NONE, Key::Escape);
        h.settle();
        assert!(!(w.is_open)(&h.app), "{}: Esc closes it", w.name);
        assert_eq!(
            h.app.selected, selected,
            "{}: the model stays selected",
            w.name
        );

        // An agent's Esc does the same, with the box being typed in.
        (w.open)(&mut h);
        h.settle();
        (w.click_box)(&mut h);
        h.type_text("zz");
        h.settle();
        h.agent_ok("press_key", json!({ "keys": "escape" }));
        h.settle();
        assert_eq!((w.query)(&h.app), "", "{}", w.name);
        assert!((w.is_open)(&h.app), "{}", w.name);
        h.agent_ok("press_key", json!({ "keys": "escape" }));
        h.settle();
        assert!(!(w.is_open)(&h.app), "{}: an agent's Esc closes it", w.name);

        // Nothing typed: one Esc closes it, the box focused or not.
        (w.open)(&mut h);
        h.settle();
        (w.click_box)(&mut h);
        h.settle();
        h.key(Modifiers::NONE, Key::Escape);
        h.settle();
        assert!(
            !(w.is_open)(&h.app),
            "{}: one Esc with nothing typed",
            w.name
        );
        (w.open)(&mut h);
        h.settle();
        h.key(Modifiers::NONE, Key::Escape);
        h.settle();
        assert!(!(w.is_open)(&h.app), "{}: one Esc, box not focused", w.name);
        assert_eq!(
            h.app.selected, selected,
            "{}: the model stays selected",
            w.name
        );
    }
}
