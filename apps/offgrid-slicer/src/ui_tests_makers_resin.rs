//! The maker's recommended resin settings (Elegoo's ABS-Like Resin 3.0
//! Black for the Saturn 4 Ultra): offered as the starting point beside the
//! resin picker, used only when asked, by mouse and through the agent
//! tools, and never offered over the person's own profile or over changes
//! not yet saved.

use serde_json::json;

use crate::settings_ui::ProfileRef;
use crate::ui_tests::Harness;

const ELEGOO: &str = "Elegoo ABS-Like Resin 3.0 Black 50 µm, Elegoo Saturn 4 Ultra";
const USE: &str = "Use the maker's settings";

/// The printer card's menu, with the printer and resin pickers.
fn open_pickers(h: &mut Harness) {
    if !h.has("Resin profile") {
        h.agent_ok("click", json!({"name": "Printer and resin details"}));
        h.settle();
    }
    assert!(h.has("Resin profile"), "{:?}", h.labels());
}

/// A person starting on the Saturn 4 Ultra with a built-in profile is
/// offered Elegoo's settings; nothing changes until they take them, and
/// then the resin is Elegoo's, the offer gone.
#[test]
fn the_makers_resin_is_offered_and_used_only_when_asked() {
    let mut h = Harness::new();
    h.settle();
    assert_eq!(h.app.printer.name, "Elegoo Saturn 4 Ultra");
    let (resin, sel) = (h.app.resin.clone(), h.app.settings.resin_selected().clone());
    assert!(matches!(sel, ProfileRef::Builtin(_)), "{sel:?}");
    open_pickers(&mut h);
    assert!(h.has(USE), "{:?}", h.labels());
    assert!(
        h.labels().iter().any(|l| l.contains("The maker recommends")
            && l.contains("Elegoo ABS-Like Resin 3.0 Black 50 µm")),
        "{:?}",
        h.labels()
    );
    // Offered, not used.
    assert_eq!(h.app.resin, resin);
    assert_eq!(h.app.settings.resin_selected(), &sel);
    let state = h.agent_ok("get_state", json!({}));
    let rec = &state["resin_recommended"];
    assert_eq!(rec["resin"], ELEGOO);
    assert_eq!(rec["in_use"], false);
    assert!(
        rec["note"]
            .as_str()
            .unwrap()
            .contains("wiki.elegoo.com/en/resin-settings"),
        "{rec}"
    );
    h.reveal(USE);
    for dark in [true, false] {
        h.mac_dark(dark);
        h.picture(&format!(
            "makers-resin-offer-{}",
            if dark { "dark" } else { "light" }
        ));
    }

    h.click(USE);
    h.settle();
    assert_eq!(h.app.resin.identity(), ELEGOO);
    assert_eq!(
        (h.app.resin.bottom.exposure_s, h.app.resin.normal.exposure_s),
        (32.5, 2.75)
    );
    assert_eq!(
        h.app.settings.resin_selected(),
        &ProfileRef::Builtin(ELEGOO.into())
    );
    open_pickers(&mut h);
    assert!(!h.has(USE), "offered while in use: {:?}", h.labels());
    let state = h.agent_ok("get_state", json!({}));
    assert_eq!(state["resin"], ELEGOO);
    assert_eq!(state["resin_recommended"]["in_use"], true);
}

/// An agent takes the offer as a person does: by the button's name.
#[test]
fn agents_take_the_makers_resin_by_its_button() {
    let mut h = Harness::new();
    h.settle();
    open_pickers(&mut h);
    h.agent_ok("click", json!({"name": USE}));
    h.settle();
    assert_eq!(h.app.resin.identity(), ELEGOO);
    assert_eq!(
        h.agent_ok("get_state", json!({}))["resin_recommended"]["in_use"],
        true
    );
}

/// Changes to the resin not yet saved, and the person's own profile, are
/// never offered over: no button, and the resin stays as it is.
#[test]
fn the_makers_resin_is_never_offered_over_changes_or_ones_own_profile() {
    let dir = std::env::temp_dir().join(format!("rs-makers-{}", std::process::id()));
    std::fs::remove_dir_all(&dir).ok();
    std::fs::create_dir_all(&dir).unwrap();
    let mut h = Harness::new();
    h.app.settings = crate::settings_ui::SettingsUi::new(Some(dir.clone()));
    crate::settings_ui::startup(&mut h.app);
    h.settle();

    // A change not yet saved.
    h.app.resin.normal.exposure_s += 0.5;
    let changed = h.app.resin.clone();
    open_pickers(&mut h);
    assert!(!h.has(USE), "offered over a change: {:?}", h.labels());
    assert_eq!(h.app.resin, changed);
    h.app.resin.normal.exposure_s -= 0.5;
    h.settle();

    // The person's own profile.
    h.click("Settings");
    h.click("Print settings…");
    h.step(Vec::new());
    h.agent_ok("click", json!({"name": "Advanced"}));
    h.agent_ok("click", json!({"name": "Name"}));
    h.agent_ok(
        "set_value",
        json!({"name": "Resin name", "window": "Print settings", "value": "Tough"}),
    );
    h.click("Save as…");
    let mine = "Elegoo Tough Black 50 µm, Elegoo Saturn 4 Ultra";
    h.click(&format!("Save as {mine}"));
    h.app.settings.open = false;
    h.settle();
    assert!(matches!(
        h.app.settings.resin_selected(),
        ProfileRef::User(_)
    ));
    let own = h.app.resin.clone();
    open_pickers(&mut h);
    assert!(!h.has(USE), "offered over one's own: {:?}", h.labels());
    assert_eq!(h.app.resin, own);
    // Still named for agents, not in use.
    let state = h.agent_ok("get_state", json!({}));
    assert_eq!(state["resin"], mine);
    assert_eq!(state["resin_recommended"]["in_use"], false);
    std::fs::remove_dir_all(&dir).ok();
}
