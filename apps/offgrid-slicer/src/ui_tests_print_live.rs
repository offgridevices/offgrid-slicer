//! The printer screen while a print runs (the Now printing view) and the
//! print history. The history's list is checked with the stand-in
//! printer of `ui_tests_printer`; the view is driven end to end against
//! the fake SDCP printer of `rs-printer`'s tests (WebSocket on 127.0.0.1),
//! whose print the test scripts: stages, layers, pause, resume, stop and
//! finish. Nothing here talks to a real printer.

use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui;
use serde_json::json;

use crate::app::Screen;
use crate::fake_printer::{FakeConfig, FakePrinter};
use crate::print_live::{Command, why_not};
use crate::printer_thumbs::{Source, Thumbs};
use crate::printer_ui::{FIRST_ROWS, THUMB};
use crate::ui_tests::Harness;
use crate::ui_tests_printer::stand_in;

/// A history record shaped as a Saturn 4 Ultra (firmware V1.5.2) sends it.
pub(crate) fn record(
    i: usize,
    status: i64,
    begin: i64,
    secs: i64,
    video: bool,
) -> serde_json::Value {
    let id = format!("{i:08x}-2330-11b2-b579-34a6ef373fb1");
    json!({
        "AlreadyPrintLayer": 420, "BeginTime": begin, "EndTime": begin + secs,
        "CurrentLayerTalVolume": 0, "ErrorStatusReason": 0, "MD5": "7c4a",
        "SliceInformation": {"total_layer_numbers": 420, "print_time": 2255, "layer_height": 0.05},
        "TaskId": id, "TaskName": format!("/media/mmcblk0p3/part {i}.goo"),
        "TaskStatus": status,
        "Thumbnail": format!("http://192.0.2.1:3030/media/mmcblk0p1/history_image/{id}.bmp"),
        "TimeLapseVideoStatus": if video { 1 } else { 0 },
        "TimeLapseVideoUrl": if video { format!("/media/mmcblk0p2/local_{begin}.mp4") } else { String::new() },
    })
}

/// The stand-in printer with `n` past prints, on the printer screen.
fn with_history(n: usize) -> Harness {
    let mut h = Harness::new();
    stand_in(&mut h, json!({ "CurrentStatus": [0] }));
    h.app.printer_ui.history = (0..n)
        .map(|i| rs_printer::HistoryDetail::parse(&record(i, 1, 1000 * i as i64, 4067, i % 2 == 0)))
        .collect();
    h.app.printer_ui.history_read = true;
    h.app.screen = Screen::Printer;
    h.settle();
    h
}

/// Where each past print's name is painted, and the clip it is painted in.
/// (The Recordings section under it lists the prints with a video too.)
fn history_names(h: &Harness) -> Vec<(String, egui::Rect, egui::Rect)> {
    let texts = h.texts();
    let recordings = texts
        .iter()
        .find(|(t, ..)| t == "Recordings")
        .map_or(f32::INFINITY, |(_, r, _)| r.top());
    texts
        .into_iter()
        .filter(|(t, r, _)| t.starts_with("part ") && t.ends_with(".goo") && r.top() < recordings)
        .collect()
}

// ----- The print history (the faults found, one test each) ----------------

/// Fault 1: the list was a scroll box inside the panel's scroll, given
/// only the room left in sight: a row or two. Now its rows stand in the
/// panel itself, the newest six, each wholly in the panel's clip.
#[test]
fn history_shows_its_rows_not_a_squeezed_box() {
    let mut h = with_history(28);
    h.reveal("Show all 28 past prints");
    let names = history_names(&h);
    assert_eq!(names.len(), FIRST_ROWS, "{names:?}");
    for (t, r, clip) in &names {
        assert!(
            clip.height() > 300.0,
            "{t} is painted in a box {} pt tall",
            clip.height()
        );
        assert!(clip.contains_rect(*r), "{t} is cut off: {r:?} in {clip:?}");
    }
    // All of them, by mouse.
    h.click("Show all 28 past prints");
    h.reveal("Show fewer");
    assert!(
        h.has("part 27.goo"),
        "the oldest print is listed once all are shown"
    );
    h.click("Show fewer");
    assert!(!h.has("part 27.goo"));
}

/// Fault 2: rows were drawn 49 pt apart while the list counted on 44, so
/// the last ones could not be reached. Every row is now one height.
#[test]
fn history_rows_are_one_height() {
    let mut h = with_history(28);
    h.click("Show all 28 past prints");
    // Only rows in sight are painted: scroll down the list (odd rows have
    // no video, so their names are only in the history) and measure the
    // gap between each row and the next.
    let number = |t: &str| t[5..t.len() - 4].parse::<usize>().unwrap();
    let mut tops = std::collections::BTreeMap::new();
    for i in [1, 7, 13, 19, 25, 27] {
        h.reveal(&format!("part {i}.goo"));
        let names = history_names(&h);
        for w in names.windows(2) {
            if number(&w[1].0) == number(&w[0].0) + 1 {
                tops.insert(number(&w[0].0), w[1].1.top() - w[0].1.top());
            }
        }
    }
    assert_eq!(tops.len(), 27, "every row was measured: {tops:?}");
    let tops: Vec<f32> = tops.into_values().collect();
    let gap = THUMB + h.ctx.global_style().spacing.item_spacing.y;
    for d in &tops {
        assert!(
            (d - gap).abs() < 0.5,
            "rows {d} pt apart, not {gap}: {tops:?}"
        );
    }
}

/// Fault 4: an empty list and one still being read looked the same:
/// blank. Each now says which it is.
#[test]
fn empty_history_says_so() {
    let mut h = with_history(0);
    assert!(h.texts().iter().any(|(t, ..)| t == "No past prints yet"));
    h.app.printer_ui.history_read = false;
    h.settle();
    assert!(
        h.texts()
            .iter()
            .any(|(t, ..)| t == "Reading the print history…")
    );
}

// ----- The fake printer ---------------------------------------------------

/// A one-colour camera still (the fake printer streams nothing).
fn still(h: &mut Harness) {
    let (w, hh) = (320u32, 180u32);
    let mut rgba = Vec::with_capacity((w * hh * 4) as usize);
    for y in 0..hh {
        for x in 0..w {
            rgba.extend_from_slice(&[(x * 255 / w) as u8, (y * 255 / hh) as u8, 90, 255]);
        }
    }
    let ctx = h.ctx.clone();
    h.app.printer_ui.camera.use_still(&ctx, w, hh, rgba);
}

/// Run frames until `ready`, for at most 20 seconds.
fn wait(h: &mut Harness, what: &str, mut ready: impl FnMut(&Harness) -> bool) {
    let t0 = Instant::now();
    loop {
        h.step(Vec::new());
        if ready(h) {
            h.step(Vec::new());
            return;
        }
        assert!(
            t0.elapsed() < Duration::from_secs(20),
            "waited too long for {what}"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// The app on the printer screen, connected to a fake printer with its
/// time-lapse on, its pictures answered by `pictures`.
fn on_fake(
    pictures: impl Fn(&Source) -> Option<Vec<u8>> + Send + Sync + 'static,
) -> (Harness, FakePrinter) {
    let fake = FakePrinter::start(FakeConfig::default());
    {
        let mut s = fake.state.lock().unwrap();
        s.time_lapse = true;
        s.settle = Duration::from_millis(200);
    }
    let mut h = Harness::new();
    let p = &mut h.app.printer_ui;
    p.sdcp = fake.options();
    p.thumbs = Thumbs::with_fetch(Arc::new(move |_, s| pictures(s)));
    still(&mut h);
    h.app.printer_ui.select(fake.ip());
    h.app.screen = Screen::Printer;
    wait(&mut h, "the fake printer", |h| {
        let p = &h.app.printer_ui;
        p.connected && p.status.is_some() && p.history_read
    });
    (h, fake)
}

fn painted(h: &Harness, words: &str) -> bool {
    h.texts().iter().any(|(t, ..)| t == words)
}

fn stage(h: &Harness) -> Option<rs_printer::PrintState> {
    h.app.printer_ui.status.as_ref()?.print.as_ref()?.state
}

/// Layers 1 to `n`, exposing, as the printer reports them.
fn expose_to(h: &mut Harness, fake: &FakePrinter, n: i64) {
    for layer in 1..=n {
        fake.set_print(|p| {
            p.state = 3;
            p.layer = layer;
            p.ticks = layer * 9_000;
        });
    }
    wait(h, "the layers", |h| {
        h.app
            .printer_ui
            .status
            .as_ref()
            .and_then(|s| s.print.as_ref()?.current_layer)
            == Some(n)
    });
}

/// Fault 3: the history was read only on connecting or Refresh, so the
/// print that just ended was missing. It is read again when a print ends.
#[test]
fn history_is_read_again_when_a_print_ends() {
    let (mut h, fake) = on_fake(|_| None);
    assert_eq!(h.app.printer_ui.history[0].task_id, "task-1");
    fake.start_scripted_print("cube.goo", "task-new", 10, 60_000);
    wait(&mut h, "the print", |h| {
        crate::print_live::printing(&h.app.printer_ui)
    });
    fake.finish_print();
    wait(&mut h, "the new history", |h| {
        h.app.printer_ui.history.first().map(|x| x.task_id.as_str()) == Some("task-new")
    });
    h.reveal("Refresh the print history");
    assert!(h.has("cube.goo"), "the finished print is listed");
}

/// The view follows a print the printer reports: its stage, layer N of
/// M, percent, time gone and left, the time-lapse badge; the camera
/// starts by itself, and the 3-D view gives way to it.
#[test]
fn now_printing_follows_a_scripted_print() {
    let (mut h, fake) = on_fake(|_| None);
    assert!(h.has("3-D view"));
    assert!(!painted(&h, "Now printing"));
    assert!(!h.app.printer_ui.camera.is_on());

    fake.start_scripted_print("cube.goo", "task-live", 400, 3_600_000);
    wait(&mut h, "homing", |h| {
        stage(h) == Some(rs_printer::PrintState::Homing)
    });
    assert!(painted(&h, "Now printing"));
    assert!(painted(&h, "cube.goo"));
    assert!(painted(&h, "Homing"));
    assert!(painted(&h, "Recording time-lapse"));
    assert!(!h.has("3-D view"), "the view takes the 3-D view's place");
    // Where there is no live camera (Windows, for now) it says so instead.
    let camera = h.app.printer_ui.camera.available();
    if camera {
        assert!(
            h.app.printer_ui.camera.is_on(),
            "the camera starts by itself"
        );
        assert!(h.has("Stop camera"));
    } else {
        assert!(!h.app.printer_ui.camera.is_on());
        assert!(painted(&h, "The live camera isn't on Windows yet"));
    }

    expose_to(&mut h, &fake, 100);
    assert!(painted(&h, "Exposing"));
    assert!(painted(&h, "100 of 400"));
    assert!(painted(&h, "25%"));
    assert!(painted(&h, &crate::theme::duration(900.0)), "time gone");
    assert!(painted(&h, &crate::theme::duration(2700.0)), "time left");

    // Stop camera keeps it off for the rest of the print.
    if camera {
        h.click("Stop camera");
    }
    expose_to(&mut h, &fake, 101);
    assert!(!h.app.printer_ui.camera.is_on());
    assert!(h.has("Start camera"));

    // Its state for an agent is the same.
    let v = h.agent_ok("print_control", json!({}));
    assert_eq!(v["file"], "cube.goo");
    assert_eq!(v["stage"], "Exposing");
    assert_eq!(v["layer"], 101);
    assert_eq!(v["total_layers"], 400);
    assert_eq!(v["percent"], 25);
    assert_eq!(v["elapsed_s"], 909);
    assert_eq!(v["left_s"], 3600 - 909);
    assert_eq!(v["recording_time_lapse"], true);
    assert_eq!(v["controls"]["pause"]["enabled"], true);
    assert_eq!(v["controls"]["resume"]["enabled"], false);
    let state = h.agent_ok("get_state", json!({}));
    assert_eq!(
        state["network_printer"]["now_printing"]["stage"],
        "Exposing"
    );
}

/// Pause, Resume and Stop by mouse: each says while it waits and what
/// came of it; Stop asks first; the summary links the time-lapse; Done
/// brings the 3-D view back.
#[test]
fn pause_resume_and_stop_by_mouse() {
    let (mut h, fake) = on_fake(|_| None);
    fake.start_scripted_print("cube.goo", "task-live", 400, 3_600_000);
    expose_to(&mut h, &fake, 3);
    assert!(why_not(&h.app.printer_ui, Command::Resume).is_some());

    h.click("Pause");
    assert!(
        h.has("Pausing…") || h.app.printer_ui.live.pending().is_none(),
        "the button says it waits"
    );
    wait(&mut h, "paused", |h| {
        h.app.printer_ui.live.pending().is_none()
    });
    assert!(
        painted(&h, "Paused at layer 3."),
        "{:?}",
        h.app.printer_ui.live.note
    );
    assert!(painted(&h, "Paused"));
    assert_eq!(fake.commands(rs_printer::cmd::PAUSE).len(), 1);
    assert!(why_not(&h.app.printer_ui, Command::Pause).is_some());

    h.click("Resume");
    wait(&mut h, "resumed", |h| {
        h.app.printer_ui.live.pending().is_none()
    });
    assert!(painted(&h, "Resumed."));

    // Stop asks, and Cancel sends nothing.
    h.click("Stop");
    assert!(painted(&h, "Stop this print? It can't be resumed."));
    h.click("Cancel");
    assert!(fake.commands(rs_printer::cmd::STOP).is_empty());
    h.click("Stop");
    h.click("Stop print");
    wait(&mut h, "stopped", |h| h.app.printer_ui.live.ended.is_some());
    assert_eq!(fake.commands(rs_printer::cmd::STOP).len(), 1);
    assert!(painted(&h, "Print stopped"));
    assert!(painted(&h, "Stopped · 27 s"));
    assert!(painted(&h, "At layer 3 of 400."));
    wait(&mut h, "its time-lapse", |h| {
        h.has("See its time-lapse in Recordings")
    });
    h.click("See its time-lapse in Recordings");
    assert!(
        h.app.printer_ui.recordings.reveal.is_none(),
        "Recordings scrolled to it"
    );
    h.click("Done");
    assert!(h.has("3-D view"), "the screen is back to normal");
    assert!(!painted(&h, "Print stopped"));
}

/// A print that runs to its end says "Finished" and how long it took.
#[test]
fn a_finished_print_says_how_long_it_took() {
    let (mut h, fake) = on_fake(|_| None);
    fake.start_scripted_print("cube.goo", "task-done", 10, 8_040_000);
    expose_to(&mut h, &fake, 5);
    fake.finish_print();
    wait(&mut h, "the end", |h| h.app.printer_ui.live.ended.is_some());
    assert!(painted(&h, "Print finished"));
    assert!(painted(&h, "Finished · 2 h 14 m"));
    let v = h.agent_ok("print_control", json!({}));
    assert_eq!(v["ended"]["outcome"], "finished");
    assert_eq!(v["ended"]["took_s"], 8040.0);
    h.agent_ok("print_control", json!({"action": "done"}));
    h.settle();
    assert!(h.has("3-D view"));
}

/// The same through the agent's tool: pause and resume answer once the
/// printer has done it; stop is refused without confirm.
#[test]
fn agent_pauses_resumes_and_stops() {
    let (mut h, fake) = on_fake(|_| None);
    fake.start_scripted_print("cube.goo", "task-live", 400, 3_600_000);
    expose_to(&mut h, &fake, 7);
    let v = h.agent_ok("print_control", json!({"action": "pause"}));
    assert_eq!(v["stage"], "Paused", "{v}");
    assert_eq!(v["last_command"]["said"], "Paused at layer 7.");
    let r = h.agent("print_control", json!({"action": "pause"}));
    assert!(r.is_err(), "pausing a paused print is refused: {r:?}");
    let v = h.agent_ok("print_control", json!({"action": "resume"}));
    assert_eq!(v["stage"], "Exposing");
    let r = h.agent("print_control", json!({"action": "stop"}));
    assert!(
        r.as_ref().is_err_and(|e| e.contains("confirm")),
        "stop without confirm: {r:?}"
    );
    assert!(fake.commands(rs_printer::cmd::STOP).is_empty());
    let v = h.agent_ok("print_control", json!({"action": "stop", "confirm": true}));
    assert_eq!(v["ended"]["outcome"], "stopped", "{v}");
    assert_eq!(fake.commands(rs_printer::cmd::STOP).len(), 1);
    // And by the agent's own clicks, as a person: the buttons are named.
    assert!(h.has("Done"));
}

/// The printer says no: the button's note says so in the fault colour.
#[test]
fn a_refused_command_says_so() {
    let fake_silent = FakeConfig {
        silent: vec![rs_printer::cmd::PAUSE],
        ..FakeConfig::default()
    };
    let fake = FakePrinter::start(fake_silent);
    let mut h = Harness::new();
    h.app.printer_ui.sdcp = fake.options();
    h.app.printer_ui.thumbs = Thumbs::with_fetch(Arc::new(|_, _| None));
    still(&mut h);
    h.app.printer_ui.select(fake.ip());
    h.app.screen = Screen::Printer;
    wait(&mut h, "connected", |h| h.app.printer_ui.connected);
    fake.start_scripted_print("cube.goo", "t", 10, 60_000);
    expose_to(&mut h, &fake, 1);
    h.click("Pause");
    wait(&mut h, "the refusal", |h| {
        h.app.printer_ui.live.pending().is_none()
    });
    let (said, failed) = h.app.printer_ui.live.note.clone().unwrap();
    assert!(
        failed && said.starts_with("The printer did not pause"),
        "{said}"
    );
}

/// At the smallest window the view's words are not cut off: the picture
/// and the camera stand one over the other, and the file's name is
/// shortened with an ellipsis instead of running under the stage.
#[test]
fn now_printing_fits_the_smallest_window() {
    let (mut h, fake) = on_fake(|_| None);
    fake.start_scripted_print(
        "a print file with a very long name that cannot fit.goo",
        "t",
        2106,
        18_168_037,
    );
    // A long print well under way: the longest times and layer counts.
    fake.set_print(|p| {
        p.state = 3;
        p.layer = 812;
        p.ticks = 7_004_000;
    });
    wait(&mut h, "exposing", |h| {
        stage(h) == Some(rs_printer::PrintState::Exposing)
    });
    // The camera on, with its buttons and line under it.
    still(&mut h);
    h.screen = egui::vec2(crate::layout::MIN_WINDOW[0], crate::layout::MIN_WINDOW[1]);
    h.settle();
    h.settle();
    let view = h.app.printer_ui.live.rect.expect("the view is drawn");
    for (t, r, clip) in h.texts() {
        if !view.contains_rect(r) {
            continue;
        }
        let shown = r.intersect(clip);
        assert!(
            shown.width() >= r.width() - 0.5 || r.bottom() > clip.bottom() || r.top() < clip.top(),
            "{t:?} is cut off at the side: {r:?} in {clip:?}"
        );
    }
    // The pictures shrink so the figures and the buttons stay in sight,
    // without scrolling.
    // A fact that does not fit moves to the next line whole, one line
    // tall, not squeezed into a column of letters.
    let line = crate::ui_kit::tokens::text::BODY_SIZE * 1.6;
    for word in ["Layer", "Time gone", "Time left"] {
        let (_, r, _) = h
            .texts()
            .into_iter()
            .find(|(t, r, _)| t == word && view.contains_rect(*r))
            .unwrap_or_else(|| panic!("{word} is in the view"));
        assert!(r.height() < line, "{word} is squeezed: {r:?}");
    }
    for word in ["Layer", "Pause", "Stop"] {
        let (_, r, clip) = h
            .texts()
            .into_iter()
            .find(|(t, r, _)| t == word && view.contains_rect(*r))
            .unwrap_or_else(|| panic!("{word} is in the view"));
        assert!(
            clip.contains_rect(r),
            "{word} is out of sight at the smallest window: {r:?} in {clip:?}"
        );
    }
}

/// Pictures of every state of the view, dark and light, for a person to
/// look at: saved in `RS_UI_PICTURES`. `RS_LIVE_REAL` names a folder with
/// a real print file's start (`head.bin`) and camera frame (`camera.bmp`)
/// to show in place of the stand-ins.
#[test]
#[ignore = "pictures for a person: RS_UI_PICTURES=<folder> cargo test now_printing_pictures -- --ignored"]
fn now_printing_pictures() {
    let real = std::env::var("RS_LIVE_REAL")
        .ok()
        .map(std::path::PathBuf::from);
    let head = real
        .as_ref()
        .and_then(|d| std::fs::read(d.join("head.bin")).ok());
    let camera = real
        .as_ref()
        .and_then(|d| std::fs::read(d.join("camera.bmp")).ok())
        .and_then(|b| crate::printer_thumbs::bmp_rgba(&b));
    for dark in [true, false] {
        let look = if dark { "dark" } else { "light" };
        let head = head.clone();
        let (mut h, fake) = on_fake(move |s| match s {
            Source::FileHead(p) if p.ends_with("bracket_v2.goo") => head.clone(),
            _ => None,
        });
        if let Some((w, hh, rgba)) = &camera {
            let ctx = h.ctx.clone();
            h.app
                .printer_ui
                .camera
                .use_still(&ctx, *w as u32, *hh as u32, rgba.clone());
        }
        h.mac_dark(dark);
        let shot = |h: &mut Harness, name: &str| {
            h.settle();
            h.settle();
            h.picture(&format!("{name}-{look}"));
        };
        fake.start_scripted_print("bracket_v2.goo", "task-live", 2106, 18_168_037);
        wait(&mut h, "homing", |h| stage(h).is_some());
        wait(&mut h, "the picture", |h| {
            crate::print_live::json(&h.app.printer_ui).is_some_and(|v| v["picture"] != "reading")
        });
        shot(&mut h, "1-homing");
        fake.set_print(|p| {
            p.state = 3;
            p.layer = 812;
            p.ticks = 7_004_000;
        });
        wait(&mut h, "exposing", |h| {
            stage(h) == Some(rs_printer::PrintState::Exposing)
        });
        shot(&mut h, "2-exposing");
        h.click("Pause");
        shot(&mut h, "3-pausing");
        wait(&mut h, "paused", |h| {
            h.app.printer_ui.live.pending().is_none()
        });
        shot(&mut h, "4-paused");
        h.click("Stop");
        shot(&mut h, "5-stop-asks");
        h.click("Cancel");
        h.click("Resume");
        wait(&mut h, "resumed", |h| {
            h.app.printer_ui.live.pending().is_none()
        });
        shot(&mut h, "6-resumed");
        // The smallest window.
        h.screen = egui::vec2(crate::layout::MIN_WINDOW[0], crate::layout::MIN_WINDOW[1]);
        shot(&mut h, "7-smallest-window");
        h.screen = crate::ui_tests::SCREEN;
        h.click("Stop");
        h.click("Stop print");
        wait(&mut h, "stopped", |h| h.app.printer_ui.live.ended.is_some());
        wait(&mut h, "its time-lapse", |h| {
            h.has("See its time-lapse in Recordings")
        });
        shot(&mut h, "8-stopped");
        h.click("Done");
        fake.start_scripted_print("bracket_v2.goo", "task-2", 2106, 8_040_000);
        wait(&mut h, "printing", |h| {
            crate::print_live::printing(&h.app.printer_ui)
        });
        fake.finish_print();
        wait(&mut h, "finished", |h| {
            h.app.printer_ui.live.ended.is_some()
        });
        wait(&mut h, "its time-lapse", |h| {
            h.has("See its time-lapse in Recordings")
        });
        shot(&mut h, "9-finished");
        h.click("Done");
        h.reveal("Refresh the print history");
        shot(&mut h, "10-history");
    }
    // The history's list with many past prints, before and after.
    for dark in [true, false] {
        let look = if dark { "dark" } else { "light" };
        let mut h = with_history(28);
        h.mac_dark(dark);
        h.reveal("Show all 28 past prints");
        h.settle();
        h.picture(&format!("11-history-28-{look}"));
    }
}
