//! Updates from inside the app, both ways: a release finds a newer one on
//! (a pretend) GitHub and shows "Update to the latest version"; a click, or
//! an agent's install_update, closes the app to update it. A build from the
//! source folder never goes online. Pictures with RS_UI_PICTURES.

use serde_json::json;

use crate::ui_tests::Harness;
use crate::updates::{Releases, latest_json, serve};

fn now_s() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs()
}

/// A release build `this`, whose releases are at `url`, running from a
/// pretend installed app that can update itself. It has just looked, so
/// it doesn't look again by itself until a test says.
fn release(this: &str, url: String) -> Harness {
    let mut h = Harness::new();
    h.app.settings.prefs.last_update_check = Some(now_s());
    h.app.updates.releases = Some(Releases {
        this: this.into(),
        url,
    });
    let dir = std::env::temp_dir().join(format!(
        "rs-update-ui-{}-{}",
        std::process::id(),
        this.replace('.', "_")
    ));
    let app = dir.join(crate::updates::APP_FOLDER_NAME);
    let script = crate::updates::bundled_installer(&app);
    std::fs::create_dir_all(script.parent().unwrap()).unwrap();
    std::fs::write(script, "exit 0\n").unwrap();
    h.app.updates.this_app = Some(app);
    h
}

/// Let the online check finish.
fn after_check(h: &mut Harness) {
    for _ in 0..400 {
        h.step(Vec::new());
        if !crate::updates::checking_online(&h.app) {
            h.settle();
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    panic!("the update check never finished");
}

#[cfg(any(target_os = "macos", windows))]
#[test]
fn a_release_finds_a_newer_one_at_launch_and_the_button_updates_it() {
    let mut h = release("0.1.0-57", serve(200, &latest_json("0.1.0-58")));
    assert!(!h.has("Update to the latest version"));
    h.app.settings.prefs.last_update_check = None;
    let ctx = h.ctx.clone();
    crate::updates::check_at_launch(&mut h.app, &ctx);
    after_check(&mut h);
    assert_eq!(h.app.updates.available.as_deref(), Some("0.1.0-58"));
    assert!(h.app.settings.prefs.last_update_check.is_some());
    assert!(h.has("Update to the latest version"), "{:?}", h.labels());
    h.picture("update-button-1-shown");

    h.click("Update to the latest version");
    h.step(Vec::new());
    assert!(h.app.updates.install_on_exit);
    assert!(h.window_closes(), "the app closes to be updated");
    assert!(
        h.app
            .message
            .as_ref()
            .is_some_and(|m| m.0.contains("Closing to update to 0.1.0-58")),
        "{:?}",
        h.app.message
    );
    h.picture("update-button-2-clicked");
}

/// With unsaved work, quitting asks first; Cancel puts the update off.
#[test]
fn cancelling_for_unsaved_work_puts_the_update_off() {
    let mut h = release("0.1.0-57", "https://example.com/releases".into());
    h.add_tee();
    h.app.updates.available = Some("0.1.0-58".into());
    h.settle();
    h.click("Update to the latest version");
    assert!(h.app.updates.install_on_exit);
    // The close the button asked for comes back as a close request, which
    // the quit question holds while there is unsaved work.
    assert!(!h.close_window(), "unsaved work: the app asks first");
    h.settle();
    h.click("Cancel");
    h.settle();
    assert!(
        !h.app.updates.install_on_exit,
        "Cancel: no update this time"
    );
    assert!(h.has("Update to the latest version"), "the button stays");
}

#[cfg(any(target_os = "macos", windows))]
#[test]
fn up_to_date_shows_no_button_and_about_says_so() {
    let mut h = release("0.1.0-58", serve(200, &latest_json("0.1.0-58")));
    h.app.settings.prefs.last_update_check = None;
    let ctx = h.ctx.clone();
    crate::updates::check_at_launch(&mut h.app, &ctx);
    after_check(&mut h);
    assert_eq!(h.app.updates.available, None);
    assert!(!h.has("Update to the latest version"));
    h.app.updates.open = true;
    h.settle();
    assert!(h.has("This is the newest version."), "{:?}", h.labels());
    assert!(h.has("Release 0.1.0-58"), "{:?}", h.labels());
    // About's own button looks again.
    h.click("Check for updates");
    after_check(&mut h);
    assert!(h.has("This is the newest version."));
}

#[cfg(any(target_os = "macos", windows))]
#[test]
fn about_offers_the_same_update_and_says_when_it_cannot_check() {
    let mut h = release("0.1.0-57", serve(200, &latest_json("0.1.0-58")));
    h.app.updates.open = true;
    h.settle();
    h.click("Check for updates");
    after_check(&mut h);
    assert!(h.has("OffGrid Slicer 0.1.0-58 is out."), "{:?}", h.labels());
    h.picture("update-about");
    h.click("Update and reopen");
    assert!(h.app.updates.install_on_exit);

    let mut h = release("0.1.0-57", serve(404, "Not Found"));
    h.app.updates.open = true;
    h.settle();
    h.click("Check for updates");
    after_check(&mut h);
    assert!(
        h.labels().iter().any(|l| l.starts_with("Could not check:")),
        "{:?}",
        h.labels()
    );
    assert!(!h.has("Update to the latest version"));
}

#[test]
fn a_copy_that_cannot_update_itself_says_why() {
    let mut h = release("0.1.0-57", "https://example.com/releases".into());
    h.app.updates.this_app = None;
    h.app.updates.available = Some("0.1.0-58".into());
    h.settle();
    h.click("Update to the latest version");
    assert!(!h.app.updates.install_on_exit);
    assert!(
        h.app.message.as_ref().is_some_and(|m| m.1
            && m.0.contains("can't update itself")
            && m.0.contains(crate::updates::INSTALL_COMMAND)),
        "{:?}",
        h.app.message
    );
}

/// The daily look: once a day while switched on, never when off.
#[cfg(any(target_os = "macos", windows))]
#[test]
fn the_automatic_look_is_daily_and_can_be_turned_off() {
    let mut h = release("0.1.0-58", serve(200, &latest_json("0.1.0-58")));
    let now = now_s();
    h.app.settings.prefs.last_update_check = Some(now - 60);
    h.step(Vec::new());
    assert!(
        !crate::updates::checking_online(&h.app),
        "looked a minute ago"
    );
    // Settings › Check for updates automatically, off: no look even a
    // day later.
    h.click("Settings");
    h.click("Check for updates automatically");
    h.settle();
    assert!(!h.app.settings.prefs.check_updates);
    h.app.settings.prefs.last_update_check = Some(now - 2 * 24 * 3600);
    h.step(Vec::new());
    assert!(!crate::updates::checking_online(&h.app));
    // On again: a day has passed, so it looks.
    h.click("Settings");
    h.click("Check for updates automatically");
    h.step(Vec::new());
    assert!(h.app.settings.prefs.check_updates);
    assert!(crate::updates::checking_online(&h.app), "a day has passed");
    after_check(&mut h);
}

/// A build from the source folder: no switch in Settings, no button, and
/// its check is the source folder's.
#[test]
fn a_source_build_never_goes_online() {
    let mut h = Harness::new();
    h.app.updates.releases = None;
    h.click("Settings");
    h.settle();
    assert!(!h.has("Check for updates automatically"));
    assert!(!h.has("Update to the latest version"));
    let state = h.agent_ok("check_for_updates", json!({"check": false}));
    assert_eq!(state["kind"], "source");
    let err = h.agent("check_for_updates", json!({"automatic": false}));
    assert!(err.is_err(), "{err:?}");
    let err = h.agent("install_update", json!({}));
    assert!(err.is_err(), "{err:?}");
}

#[cfg(any(target_os = "macos", windows))]
#[test]
fn agents_check_switch_and_install_updates() {
    let mut h = release("0.1.0-57", serve(200, &latest_json("0.1.0-58")));
    let state = h.agent_ok("check_for_updates", json!({}));
    assert_eq!(state["kind"], "release");
    assert_eq!(state["this_version"], "0.1.0-57");
    assert_eq!(state["newest"], "0.1.0-58");
    assert_eq!(state["update_available"], "0.1.0-58");
    assert_eq!(state["can_update_itself"], true);
    h.settle();
    assert!(h.has("Update to the latest version"));

    let state = h.agent_ok(
        "check_for_updates",
        json!({"automatic": false, "check": false}),
    );
    assert_eq!(state["automatic"], false);
    assert!(!h.app.settings.prefs.check_updates);

    let done = h.agent_ok("install_update", json!({}));
    assert_eq!(done["closing"], true);
    assert_eq!(done["version"], "0.1.0-58");
    assert!(h.app.updates.install_on_exit);
}

/// An address on this computer where nothing answers: as if offline.
fn nobody_there() -> String {
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    drop(l);
    format!("http://127.0.0.1:{port}/releases")
}

/// Offline, or the releases not there (a private repository answers 404):
/// the daily look says nothing and shows no button.
#[cfg(any(target_os = "macos", windows))]
#[test]
fn offline_or_no_releases_means_no_button_and_no_message() {
    for url in [nobody_there(), serve(404, "Not Found")] {
        let mut h = release("0.1.0-57", url);
        h.app.settings.prefs.last_update_check = None;
        let ctx = h.ctx.clone();
        crate::updates::check_at_launch(&mut h.app, &ctx);
        after_check(&mut h);
        assert_eq!(h.app.updates.available, None);
        assert!(!h.has("Update to the latest version"));
        assert_eq!(h.app.message, None, "no message for a quiet look");
        // Asked for, it says why in plain words, with the way by hand.
        h.app.updates.open = true;
        h.settle();
        h.click("Check for updates");
        after_check(&mut h);
        let labels = h.labels().join(" | ");
        assert!(
            labels.contains("Could not check: this computer isn't online")
                || labels
                    .contains("Could not check: GitHub has no newest version to give (HTTP 404)"),
            "{labels}"
        );
        assert!(!labels.contains("curl:"), "{labels}");
        assert!(labels.contains(crate::updates::INSTALL_COMMAND), "{labels}");
    }
}

/// Wait for `path` to have something in it.
#[cfg(unix)]
fn wait_for(path: &std::path::Path) -> String {
    for _ in 0..400 {
        if let Ok(t) = std::fs::read_to_string(path)
            && !t.is_empty()
        {
            return t;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    panic!("{} never appeared", path.display());
}

/// From the click to the next launch: the app closes, its installer runs
/// with --yes and the rest, the app is opened again, and the next launch
/// says how it went (with the way by hand when it failed).
#[cfg(target_os = "macos")]
#[test]
fn a_click_runs_the_installer_and_the_next_launch_says_how_it_went() {
    for works in [true, false] {
        let url = serve(200, &latest_json("0.1.0-58"));
        let mut h = release("0.1.0-57", url.clone());
        let dir =
            std::env::temp_dir().join(format!("rs-update-click-{}-{works}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let app = dir.join("Applications/OffGrid Slicer.app");
        std::fs::create_dir_all(app.join("Contents/Resources")).unwrap();
        let tail = if works {
            "echo Done.\n"
        } else {
            "echo '✗ OffGrid Slicer was not installed.'\necho \"  The download didn't match its checksum.\"\nexit 4\n"
        };
        std::fs::write(
            app.join("Contents/Resources/install.sh"),
            format!("echo \"$@\" > \"{}/args\"\n{tail}", dir.display()),
        )
        .unwrap();
        let opener = dir.join("open.sh");
        std::fs::write(
            &opener,
            format!("echo \"$1\" > \"{}/opened\"\n", dir.display()),
        )
        .unwrap();
        assert!(
            std::process::Command::new("/bin/chmod")
                .arg("+x")
                .arg(&opener)
                .status()
                .unwrap()
                .success()
        );
        let log = dir.join("logs/update.log");
        h.app.updates.this_app = Some(app.clone());
        h.app.updates.opener = opener;
        h.app.updates.log = Some(log.clone());
        h.app.updates.available = Some("0.1.0-58".into());
        h.settle();

        h.click("Update to the latest version");
        h.step(Vec::new());
        assert!(h.window_closes());
        crate::updates::on_exit(&mut h.app);
        let opened = wait_for(&dir.join("opened"));
        assert_eq!(opened.trim(), app.display().to_string());
        let args = std::fs::read_to_string(dir.join("args")).unwrap();
        assert_eq!(
            args.trim(),
            format!(
                "--yes --no-open --wait-for {} --prefix {} --base-url {url}",
                std::process::id(),
                dir.join("Applications").display()
            )
        );

        // The next launch.
        let mut next = release("0.1.0-58", url);
        next.app.updates.log = Some(log.clone());
        let ctx = next.ctx.clone();
        crate::updates::check_at_launch(&mut next.app, &ctx);
        let (text, problem) = next.app.message.clone().expect("a message");
        if works {
            assert_eq!(text, "Updated to OffGrid Slicer 0.1.0-58");
            assert!(!problem);
        } else {
            assert!(problem);
            assert!(
                text.starts_with("The update to 0.1.0-58 didn't finish, so this version stayed: The download didn't match its checksum. To update by hand"),
                "{text}"
            );
            assert!(text.contains(crate::updates::INSTALL_COMMAND), "{text}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// Pictures of the button and of About's offer, in both looks.
#[test]
fn update_button_in_both_looks() {
    for (dark, look) in [(false, "light"), (true, "dark")] {
        let mut h = release("0.1.0-57", "https://example.com/releases".into());
        h.mac_dark(dark);
        h.add_tee();
        h.app.selected = None;
        h.app.updates.available = Some("0.1.0-58".into());
        h.settle();
        assert!(h.has("Update to the latest version"), "{:?}", h.labels());
        h.picture(&format!("update-button-{look}-1-shown"));
        h.app.updates.online = Some(crate::updates::Online::Newer {
            version: "0.1.0-58".into(),
        });
        h.app.updates.open = true;
        h.settle();
        assert!(h.has("Update and reopen"), "{:?}", h.labels());
        h.picture(&format!("update-button-{look}-2-about"));
    }
}
