//! Sending a file to the network printer: the progress bar gives the speed
//! and the time left, agents read the same, and the camera pauses while
//! the file goes. The printer is a stand-in at a documentation address and
//! the send a stand-in job: nothing is sent and no camera starts.

use std::time::Duration;

use serde_json::json;

use rs_printer::UploadPhase;

use crate::app::Screen;
use crate::jobs::Job;
use crate::printer_ui::{SendProgress, UploadState};
use crate::ui_tests::Harness;
use crate::ui_tests_printer::stand_in;

/// A send of a 150 MB file, 12.3 MB in, at 0.25 MB/s.
fn sending(h: &mut Harness) {
    let ctx = h.ctx.clone();
    let job = Job::spawn("Sending test.goo", &ctx, |ctl| {
        while !ctl.cancel_flag().load(std::sync::atomic::Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(5));
        }
        Err("cancelled".to_string())
    });
    h.app.printer_ui.upload = Some(UploadState::stand_in(
        job,
        SendProgress {
            phase: UploadPhase::Sending,
            done: 12_300_000,
            total: 150_000_000,
            bytes_per_s: Some(250_000.0),
            left: Some(Duration::from_secs(552)),
        },
    ));
}

/// A few frames: `settle` would wait for the send, which runs until cancelled.
fn frames(h: &mut Harness) {
    for _ in 0..4 {
        h.step(Vec::new());
    }
}

fn painted(h: &Harness, text: &str) -> bool {
    h.texts().iter().any(|(t, _, _)| t.contains(text))
}

#[test]
fn the_send_bar_gives_speed_and_time_left_and_the_camera_pauses() {
    let mut h = Harness::new();
    stand_in(&mut h, json!({ "CurrentStatus": [2] }));
    h.app.screen = Screen::Printer;
    sending(&mut h);
    h.step(Vec::new());
    let bar = "12.3 of 150.0 MB · 0.25 MB/s · 9m 12s left";
    assert!(painted(&h, bar), "{:?}", h.texts());

    // Agents read the same.
    let state = h.agent_ok("get_state", json!({}));
    let s = &state["network_printer"]["sending"];
    assert_eq!(s["phase"], "sending");
    assert_eq!(s["sent_bytes"], 12_300_000);
    assert_eq!(s["total_bytes"], 150_000_000);
    assert_eq!(s["mb_per_s"], 0.25);
    assert_eq!(s["seconds_left"], 552);
    assert_eq!(s["text"], bar);

    // Where there is no live camera (Windows, for now) there is nothing
    // to pause: see without_the_live_camera_the_section_says_so.
    let camera = h.app.printer_ui.camera.available();
    if camera {
        // Turned on while the file goes, by mouse: the camera waits, and says
        // why, instead of taking the printer's Wi-Fi.
        h.click("Start camera");
        frames(&mut h);
        assert!(
            painted(&h, "Camera paused while sending"),
            "{:?}",
            h.texts()
        );
        assert!(h.has("Stop camera"));
        let state = h.agent_ok("get_state", json!({}));
        assert_eq!(state["camera"]["paused_while_sending"], true);
        assert_eq!(state["camera"]["live"], false);
        h.picture("send-progress-camera-paused");

        // Turned off again, then the send ends (Cancel, by agent click): the
        // camera stays off, as asked.
        h.click("Stop camera");
        frames(&mut h);
    }
    h.agent_ok("click", json!({ "name": "Cancel" }));
    for _ in 0..200 {
        h.step(Vec::new());
        if h.app.printer_ui.upload.is_none() {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(h.app.printer_ui.upload.is_none(), "the send ended");
    let state = h.agent_ok("get_state", json!({}));
    assert!(state["network_printer"]["sending"].is_null());
    if camera {
        assert!(state["camera"].is_null(), "{}", state["camera"]);
    }
    assert!(!painted(&h, "Camera paused while sending"));
}

/// Before there is a second's worth to go on, the bar gives the megabytes
/// only.
#[test]
fn no_speed_until_there_is_enough_to_go_on() {
    let mut h = Harness::new();
    stand_in(&mut h, json!({ "CurrentStatus": [2] }));
    h.app.screen = Screen::Printer;
    sending(&mut h);
    if let Some(u) = &h.app.printer_ui.upload {
        let mut p = u.progress.lock().unwrap();
        p.bytes_per_s = None;
        p.left = None;
    }
    h.step(Vec::new());
    assert!(painted(&h, "12.3 / 150.0 MB"), "{:?}", h.texts());
    let state = h.agent_ok("get_state", json!({}));
    assert!(state["network_printer"]["sending"]["mb_per_s"].is_null());
    if let Some(u) = &h.app.printer_ui.upload {
        u.job.cancel();
    }
}

/// Where the live camera isn't offered (Windows, for now), the camera's
/// buttons are greyed out and the section says so plainly, by mouse and
/// for agents; a click on Start camera turns nothing on.
#[test]
fn without_the_live_camera_the_section_says_so() {
    let mut h = Harness::new();
    h.app.printer_ui.camera.pretend_unavailable = true;
    stand_in(&mut h, json!({ "CurrentStatus": [0] }));
    h.app.screen = Screen::Printer;
    frames(&mut h);
    let words = "The live camera isn't on Windows yet";
    assert!(painted(&h, words), "{:?}", h.texts());
    h.click("Start camera");
    frames(&mut h);
    assert!(!h.app.printer_ui.camera.is_on(), "a greyed-out button");
    h.app.printer_ui.camera.switch_on();
    assert!(!h.app.printer_ui.camera.is_on(), "nor by itself");
    let state = h.agent_ok("get_state", json!({}));
    assert_eq!(state["camera"]["available"], false);
    assert_eq!(state["camera"]["why"], words);
    assert!(
        h.agent("click", json!({ "name": "Start camera" })).is_err()
            || !h.app.printer_ui.camera.is_on()
    );
    h.picture("camera-not-here");
}
