//! The first-run setup: when it shows, that nothing looks on the network
//! before the person says so, and that a person (mouse and keys) and an
//! agent can each go through it.

use eframe::egui::{Key, Modifiers};
use serde_json::json;

use crate::onboarding::{self, Step};
use crate::ui_tests::Harness;

fn step(h: &Harness) -> Option<Step> {
    h.app.onboarding.step
}

/// A first run shows the setup and does not look for printers; someone
/// who used the app before the setup (tour seen) keeps the search at
/// launch and sees no setup; a "USB stick only" answer is kept.
#[test]
fn launch_waits_for_a_yes_before_looking_on_the_network() {
    let mut h = Harness::new();
    assert!(
        !onboarding::at_launch(&mut h.app),
        "a first run must not search"
    );
    assert_eq!(step(&h), Some(Step::Welcome));
    assert_eq!(h.app.settings.prefs.network_search, None);

    let mut h = Harness::new();
    h.app.settings.prefs.tour_seen = true;
    assert!(
        onboarding::at_launch(&mut h.app),
        "earlier users keep the search"
    );
    assert_eq!(step(&h), None);
    assert_eq!(h.app.settings.prefs.network_search, Some(true));

    let mut h = Harness::new();
    h.app.settings.prefs.tour_seen = true;
    h.app.settings.prefs.network_search = Some(false);
    assert!(!onboarding::at_launch(&mut h.app));
    assert_eq!(step(&h), None);
}

/// By mouse: Get started, the printer and resin pickers, the network step
/// (which explains macOS's question before anything searches), USB only,
/// then Show me around starts the tour and the setup is remembered.
#[test]
fn setup_by_mouse_ends_in_the_tour() {
    let mut h = Harness::new();
    onboarding::start(&mut h.app);
    // Measured on its first frame, shown on the next.
    h.settle();
    assert!(h.has("Welcome to OffGrid Slicer"), "{:?}", h.labels());
    // The app's shortcuts wait while the setup shows: P does nothing.
    h.add_block([10.0, 10.0, 5.0]);
    h.key(Modifiers::NONE, Key::P);
    assert!(!crate::magic::running(&h.app));
    h.click("Get started");
    assert_eq!(step(&h), Some(Step::Printer));
    assert!(
        h.has("Your printer and resin") && h.has("Resin profile"),
        "{:?}",
        h.labels()
    );
    h.click("Back");
    assert_eq!(step(&h), Some(Step::Welcome));
    h.click("Get started");
    h.click("Continue");
    assert_eq!(step(&h), Some(Step::Network));
    assert!(h.has("Allow") && h.has("Don't allow"), "{:?}", h.labels());
    assert!(
        !h.app.printer_ui.is_discovering(),
        "nothing searches before a yes"
    );
    h.click("Use a USB stick only");
    assert_eq!(step(&h), Some(Step::FirstPrint));
    assert_eq!(h.app.settings.prefs.network_search, Some(false));
    assert!(h.has("Press P"), "{:?}", h.labels());
    h.click("Show me around");
    assert_eq!(step(&h), None);
    assert_eq!(h.app.tour.step, Some(0));
    assert!(h.app.settings.prefs.tour_seen);
    // Help › Welcome and setup brings it back.
    h.key(Modifiers::NONE, Key::Escape);
    h.menu("Help");
    h.click("Welcome and setup");
    h.settle();
    assert_eq!(step(&h), Some(Step::Welcome));
}

/// By keyboard: Enter is each step's main button and Escape skips;
/// skipped before the network step, nothing searches by itself later.
#[test]
fn setup_by_keyboard() {
    let mut h = Harness::new();
    onboarding::start(&mut h.app);
    h.step(Vec::new());
    h.key(Modifiers::NONE, Key::Enter);
    assert_eq!(step(&h), Some(Step::Printer));
    h.key(Modifiers::NONE, Key::Enter);
    assert_eq!(step(&h), Some(Step::Network));
    h.key(Modifiers::NONE, Key::Escape);
    assert_eq!(step(&h), None);
    assert!(h.app.settings.prefs.tour_seen);
    assert_eq!(h.app.settings.prefs.network_search, Some(false));
    assert!(
        !onboarding::at_launch(&mut h.app),
        "skipped: no search at launch"
    );
    // Settings › Look for printers at start turns it on.
    h.menu("Settings");
    h.click("Look for printers at start");
    assert_eq!(h.app.settings.prefs.network_search, Some(true));
}

/// Tab switches Prepare and Preview only when nothing else wants the
/// keyboard: in the setup and the tour it moves between their buttons and
/// leaves the screen alone.
#[test]
fn tab_stays_in_setup_and_tour() {
    let mut h = Harness::new();
    onboarding::start(&mut h.app);
    h.settle();
    let screen = h.app.screen;
    h.key(Modifiers::NONE, Key::Tab);
    assert_eq!(h.app.screen, screen, "Tab switched under the setup");
    assert_eq!(step(&h), Some(Step::Welcome));
    h.click("Skip setup");
    crate::tour::start(&mut h.app);
    h.settle();
    let screen = h.app.screen;
    h.key(Modifiers::NONE, Key::Tab);
    assert_eq!(h.app.screen, screen, "Tab switched under the tour");
    assert!(crate::tour::showing(&h.app));
}

/// As an agent: the setup is in `get_state`, its buttons are named in its
/// own window and work by `click`.
#[test]
fn setup_by_agent() {
    let mut h = Harness::new();
    onboarding::start(&mut h.app);
    h.step(Vec::new());
    let s = h.agent_ok("get_state", json!({}));
    assert_eq!(s["setup"]["step"], "welcome", "{s}");
    assert_eq!(s["setup"]["window"], onboarding::WINDOW);
    let c = h.agent_ok("get_controls", json!({}));
    assert!(c.to_string().contains(onboarding::WINDOW), "{c}");
    let click = |h: &mut Harness, name: &str| {
        h.agent_ok("click", json!({"name": name, "window": onboarding::WINDOW}));
    };
    click(&mut h, "Get started");
    click(&mut h, "Continue");
    let s = h.agent_ok("get_state", json!({}));
    assert_eq!(s["setup"]["step"], "network", "{s}");
    assert_eq!(s["setup"]["searching"], false);
    click(&mut h, "Use a USB stick only");
    click(&mut h, "Done");
    let s = h.agent_ok("get_state", json!({}));
    assert!(s.get("setup").is_none(), "{s}");
    assert!(h.app.settings.prefs.tour_seen);
}

/// Pictures of each setup step and each tour card, both looks, as
/// `setup-<look>-<n>` and `tour-<look>-<n>` in the `RS_UI_PICTURES` folder.
#[test]
fn setup_and_tour_pictures() {
    if std::env::var("RS_UI_PICTURES").is_err() {
        return;
    }
    for dark in [false, true] {
        let look = if dark { "dark" } else { "light" };
        let mut h = Harness::new();
        h.mac_dark(dark);
        h.add_tee();
        h.settle();
        h.picture(&format!("plain-{look}"));
        eprintln!(
            "rects {look}: import {:?} steps {:?} view {:?}",
            h.app.tour.import_rect, h.app.tour.steps_rect, h.app.view_rect
        );
        onboarding::start(&mut h.app);
        for (n, next) in ["Get started", "Continue", "Use a USB stick only", "Done"]
            .iter()
            .enumerate()
        {
            h.settle();
            h.picture(&format!("setup-{look}-{}", n + 1));
            h.click(next);
        }
        crate::tour::start(&mut h.app);
        for n in 1..=10 {
            h.settle();
            h.picture(&format!("tour-{look}-{n}"));
            if h.has("Done") {
                break;
            }
            h.click("Next");
        }
    }
}
