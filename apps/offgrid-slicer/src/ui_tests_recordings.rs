//! The printer screen's Recordings, with a stand-in printer: its history
//! is set here and its videos come from a small web server on this
//! computer that answers as the Saturn 4 Ultra's does (byte ranges, 404
//! for a video it no longer has). Nothing here talks to a real printer,
//! and nothing is deleted, started or changed on one. Every check is made
//! both by mouse and through the agent tools.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::json;

use crate::app::Screen;
use crate::printer_thumbs::Thumbs;
use crate::ui_tests::Harness;

const PROPELLER: &str = "/media/mmcblk0p2/local_439128608.mp4";
const COVER: &str = "/media/mmcblk0p2/local_846647706.mp4";
const BIG: &str = "/media/mmcblk0p2/local_317225704.mp4";

/// The byte at `i` of every stand-in video, besides its movie header.
fn byte(i: u64) -> u8 {
    (i % 251) as u8
}

/// A movie header saying 6 seconds.
fn mvhd() -> Vec<u8> {
    let mut b = b"\0\0\0\x6cmvhd\0\0\0\0".to_vec();
    b.extend_from_slice(&[0; 8]);
    b.extend_from_slice(&1000u32.to_be_bytes());
    b.extend_from_slice(&6000u32.to_be_bytes());
    b
}

fn video_byte(size: u64, i: u64) -> u8 {
    let h = mvhd();
    let at = size - 300;
    if i >= at && i < at + h.len() as u64 {
        h[(i - at) as usize]
    } else {
        byte(i)
    }
}

/// The stand-in printer's web server.
struct Server {
    port: u16,
    /// Each GET: path and Range.
    gets: Arc<Mutex<Vec<(String, String)>>>,
    /// Hand out `BIG` slowly (so a download of it can be cancelled).
    slow: Arc<AtomicBool>,
}

fn serve(videos: HashMap<&'static str, u64>) -> Server {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let gets = Arc::new(Mutex::new(Vec::new()));
    let slow = Arc::new(AtomicBool::new(true));
    let (g, s) = (gets.clone(), slow.clone());
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let (videos, g, s) = (videos.clone(), g.clone(), s.clone());
            std::thread::spawn(move || answer(stream, &videos, &g, &s));
        }
    });
    Server { port, gets, slow }
}

fn answer(
    mut stream: TcpStream,
    videos: &HashMap<&'static str, u64>,
    gets: &Mutex<Vec<(String, String)>>,
    slow: &AtomicBool,
) {
    let mut head = Vec::new();
    let mut b = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        if stream.read(&mut b).unwrap_or(0) == 0 {
            return;
        }
        head.push(b[0]);
    }
    let head = String::from_utf8_lossy(&head).into_owned();
    let path = head.split(' ').nth(1).unwrap_or_default().to_string();
    let range = head
        .lines()
        .find_map(|l| l.strip_prefix("Range: bytes="))
        .unwrap_or_default()
        .to_string();
    gets.lock().unwrap().push((path.clone(), range.clone()));
    let Some(&size) = videos.get(path.as_str()) else {
        let _ =
            stream.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 10\r\n\r\nNot Found\n");
        return;
    };
    let (a, z) = range.split_once('-').unwrap_or(("0", ""));
    let from: u64 = a.parse().unwrap_or(0);
    if from >= size {
        let _ = write!(
            stream,
            "HTTP/1.1 416 Range Not Satisfiable\r\nContent-Length: 0\r\nContent-Range: bytes */{size}\r\n\r\n"
        );
        return;
    }
    let to = z.parse().map_or(size - 1, |z: u64| z.min(size - 1));
    let _ = write!(
        stream,
        "HTTP/1.1 206 Partial Content\r\nContent-Type: video/mp4\r\nContent-Length: {}\r\nContent-Range: bytes {from}-{to}/{size}\r\n\r\n",
        to + 1 - from
    );
    let mut at = from;
    while at <= to {
        let end = (at + 16 * 1024).min(to + 1);
        let piece: Vec<u8> = (at..end).map(|i| video_byte(size, i)).collect();
        if stream.write_all(&piece).is_err() {
            return;
        }
        at = end;
        if path == BIG && slow.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(15));
        }
    }
}

/// A 32 x 24 history picture.
fn bmp() -> Vec<u8> {
    let (w, h) = (32i32, 24i32);
    let px = (w * h) as usize;
    let mut b = b"BM".to_vec();
    b.extend_from_slice(&(54 + 4 * px as u32).to_le_bytes());
    b.extend_from_slice(&[0; 4]);
    b.extend_from_slice(&54u32.to_le_bytes());
    b.extend_from_slice(&40u32.to_le_bytes());
    b.extend_from_slice(&w.to_le_bytes());
    b.extend_from_slice(&(-h).to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&32u16.to_le_bytes());
    b.extend_from_slice(&[0; 24]);
    for _ in 0..px {
        b.extend_from_slice(&[60, 140, 220, 255]);
    }
    b
}

fn task(id: &str, file: &str, status: i64, video: &str) -> rs_printer::HistoryDetail {
    rs_printer::HistoryDetail::parse(&json!({
        "TaskId": id,
        "TaskName": format!("/media/mmcblk0p3/{file}"),
        "TaskStatus": 1,
        "BeginTime": 439_128, "EndTime": 451_628,
        "Thumbnail": format!("http://127.0.0.1:3030/media/mmcblk0p1/history_image/{id}.bmp"),
        "TimeLapseVideoStatus": status,
        "TimeLapseVideoUrl": video,
    }))
}

/// A fresh folder for one test's downloads.
fn folder(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("offgrid-ui-rec-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    d
}

/// A connected, idle Saturn 4 Ultra with time-lapse on: two videos ready,
/// one whose making failed and one still being made; downloads go to
/// `dir`.
fn stand_in(h: &mut Harness, dir: &Path) -> Server {
    let server = serve(HashMap::from([
        (PROPELLER, 300_000),
        (COVER, 450_000),
        (BIG, 2_000_000),
    ]));
    h.app.settings.prefs.recordings_dir = Some(dir.to_path_buf());
    let p = &mut h.app.printer_ui;
    p.thumbs = Thumbs::with_fetch(Arc::new(|_, _| Some(bmp())));
    p.recordings.opts.port = server.port;
    p.recordings.opts.retry_pause = Duration::from_millis(10);
    p.selected = Some("127.0.0.1".parse().unwrap());
    p.thumbs.for_printer(p.selected);
    p.details.for_printer(p.selected);
    p.connected = true;
    p.last_event = Some(Instant::now());
    p.status = Some(rs_printer::PrinterStatus::parse(
        &json!({ "CurrentStatus": [0], "TimeLapseStatus": 1 }),
    ));
    p.history = vec![
        task("t5", "propeller.goo", 1, PROPELLER),
        task("t4", "Cover.goo", 1, COVER),
        task("t3", "Cover.goo", 4, "/media/mmcblk0p2/local_7538500.mp4"),
        task("t2", "beta whistle.goo", 3, ""),
        task("t1", "propellers v2.3.goo", 1, BIG),
    ];
    p.history_read = true;
    h.app.screen = Screen::Printer;
    h.settle();
    server
}

/// Frames until `done`, or fail saying `what`.
fn until(h: &mut Harness, what: &str, done: impl Fn(&Harness) -> bool) {
    let t0 = Instant::now();
    while !done(h) {
        assert!(
            t0.elapsed().as_secs() < 60,
            "{what} never happened: {:?} {}",
            h.app.printer_ui.message,
            crate::recordings::json(&h.app.printer_ui)
        );
        h.step(Vec::new());
        std::thread::sleep(Duration::from_millis(5));
    }
    h.step(Vec::new());
}

/// The file `path` is the stand-in video of `size` bytes.
fn is_video(path: &Path, size: u64) {
    let data = std::fs::read(path).unwrap();
    assert_eq!(data.len() as u64, size, "{}", path.display());
    assert!(
        data.iter()
            .enumerate()
            .all(|(i, b)| *b == video_byte(size, i as u64))
    );
}

/// At the smallest window, nothing on the connected printer's screen
/// (its Camera and Recordings included) runs past the panel's edge, and
/// no button's words wrap: rows of buttons wrap instead. Overlaps are
/// not judged here: the rows of the screen's two lists (files, print
/// history) scroll in lists of their own, and the places they report lag
/// the panel's scrolling (the panel-wide test judges overlaps).
#[test]
fn at_the_smallest_window_the_recordings_fit() {
    let mut h = Harness::new();
    h.screen = eframe::egui::vec2(crate::layout::MIN_WINDOW[0], crate::layout::MIN_WINDOW[1]);
    let dir = folder("narrow");
    let _server = stand_in(&mut h, &dir);
    assert!(h.has("Download all recordings"), "{:?}", h.labels());
    let mut faults = crate::ui_tests_panel_frame::panel_faults(&mut h);
    faults.retain(|f| !f.starts_with("overlap"));
    assert!(faults.is_empty(), "{}", faults.join("\n"));
    // Each recording's date and its size and length keep one line: where
    // the row is too narrow for them beside its button, the button goes
    // under them.
    for (name, button) in [
        ("propeller.goo", "Download propeller 439128608.mp4"),
        ("Cover.goo", "Download Cover 846647706.mp4"),
        (
            "propellers v2.3.goo",
            "Download propellers v2.3 317225704.mp4",
        ),
    ] {
        h.reveal(button);
        let b = h.find(button).expect("its button");
        // Its name: the nearest above the button or level with it (the
        // print history above has the same names).
        let named = h
            .texts()
            .into_iter()
            .filter(|(t, r, _)| t == name && r.top() <= b.top() + 1.0)
            .map(|(_, r, _)| r)
            .max_by(|a, c| a.top().total_cmp(&c.top()))
            .expect("the recording's name");
        let facts: Vec<_> = h
            .galleys()
            .into_iter()
            .filter(|(pos, g, _)| {
                let r = g.rect.translate(pos.to_vec2());
                (g.text() == "date unknown" || g.text().contains(" MB · "))
                    && r.top() > named.top()
                    && r.top() < named.bottom() + 60.0
            })
            .collect();
        assert_eq!(facts.len(), 2, "{name}: {:?}", h.texts());
        for (_, g, _) in &facts {
            assert_eq!(g.rows.len(), 1, "{name}: {:?} wraps", g.text());
        }
        assert!(b.right() <= named.left() + 240.0, "{name}: {b:?}");
    }
    h.reveal("Download all recordings");
    for dark in [true, false] {
        h.mac_dark(dark);
        h.picture(&format!(
            "printer-recordings-smallest-window-{}",
            if dark { "dark" } else { "light" }
        ));
    }
}

/// The list shows each video the printer has, with its date (unknown on
/// this printer's clock), length and size, and the note that the printer
/// keeps only about 20; Download saves one into the folder and its row
/// then offers Show in Finder.
#[test]
fn recordings_list_and_download_by_mouse() {
    let mut h = Harness::new();
    let dir = folder("mouse");
    let _server = stand_in(&mut h, &dir);
    for said in [
        "Recordings",
        "propeller.goo",
        // The date on its own line under the name, so it never wraps.
        "date unknown",
        "0.3 MB · 0m 06s",
        "0.5 MB · 0m 06s",
        "2.0 MB · 0m 06s",
        crate::recordings::KEEPS,
        "Videos still being made on the printer: 1",
        "Download all recordings",
        "Change the recordings folder",
    ] {
        assert!(h.has(said), "{said:?} not in {:?}", h.labels());
    }
    // The video whose making failed is not offered.
    assert!(!h.has("Download Cover 7538500.mp4"));
    assert!(!h.has(crate::recordings::TIME_LAPSE_OFF));
    // The whole section in sight, for the pictures.
    h.reveal("Download propellers v2.3 317225704.mp4");
    for dark in [true, false] {
        h.mac_dark(dark);
        h.picture(&format!(
            "printer-recordings-{}",
            if dark { "night" } else { "day" }
        ));
    }

    h.click("Download propeller 439128608.mp4");
    h.settle();
    let saved = dir.join("propeller 439128608.mp4");
    is_video(&saved, 300_000);
    assert!(
        h.has("Show propeller 439128608.mp4 in Finder"),
        "{:?}",
        h.labels()
    );
    assert!(!dir.join(".propeller 439128608.mp4.part").exists());
    h.click("Show propeller 439128608.mp4 in Finder");
    h.reveal("Download propellers v2.3 317225704.mp4");
    for dark in [true, false] {
        h.mac_dark(dark);
        h.picture(&format!(
            "printer-recordings-saved-{}",
            if dark { "night" } else { "day" }
        ));
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Download all skips what is already in the folder (same name and size),
/// never overwrites another file of the same name, and shows one progress
/// for them all.
#[test]
fn download_all_skips_saved_and_numbers_a_name_clash() {
    let mut h = Harness::new();
    let dir = folder("all");
    std::fs::create_dir_all(&dir).unwrap();
    // A file of the person's own with the cover's name.
    std::fs::write(dir.join("Cover 846647706.mp4"), b"mine").unwrap();
    let server = stand_in(&mut h, &dir);
    server.slow.store(false, Ordering::Relaxed);
    h.click("Download propeller 439128608.mp4");
    h.settle();
    let said = |h: &Harness| h.app.printer_ui.message.clone().unwrap_or_default().0;
    assert!(
        said(&h).starts_with("1 recording downloaded to "),
        "{}",
        said(&h)
    );
    let before = server.gets.lock().unwrap().len();
    h.click("Download all recordings");
    until(&mut h, "a progress bar", |h| {
        h.app.printer_ui.recordings.batch.is_none() || h.has("Cancel the download")
    });
    h.settle();
    assert!(
        said(&h).starts_with("2 recordings downloaded to "),
        "{}",
        said(&h)
    );
    is_video(&dir.join("Cover 846647706 (2).mp4"), 450_000);
    is_video(&dir.join("propellers v2.3 317225704.mp4"), 2_000_000);
    assert_eq!(
        std::fs::read(dir.join("Cover 846647706.mp4")).unwrap(),
        b"mine"
    );
    // The propeller was not fetched again.
    let fetched: Vec<String> = server.gets.lock().unwrap()[before..]
        .iter()
        .map(|g| g.0.clone())
        .collect();
    assert!(!fetched.iter().any(|p| p == PROPELLER), "{fetched:?}");
    // Again: nothing left to fetch.
    h.click("Download all recordings");
    h.settle();
    assert_eq!(
        h.app.printer_ui.message.as_ref().map(|m| m.0.as_str()),
        Some("Every recording is already downloaded.")
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// Cancel stops a download and keeps what came, hidden; the row's Resume
/// then carries on from there.
#[test]
fn cancel_keeps_the_part_and_download_resumes() {
    let mut h = Harness::new();
    let dir = folder("cancel");
    let server = stand_in(&mut h, &dir);
    let part = dir.join(".propellers v2.3 317225704.mp4.part");
    // Once in each look, for its picture: cancelled each time, and the
    // second start carries on from the first's part.
    for dark in [true, false] {
        h.mac_dark(dark);
        let had = std::fs::metadata(&part).map_or(0, |m| m.len());
        // After a cancel the button says Resume: it carries on.
        h.click(if had == 0 {
            "Download propellers v2.3 317225704.mp4"
        } else {
            "Resume propellers v2.3 317225704.mp4"
        });
        until(&mut h, "some bytes", |_| {
            std::fs::metadata(&part).is_ok_and(|m| m.len() > had + 100_000)
        });
        assert!(h.has("Cancel the download"), "{:?}", h.labels());
        // One video: the noun follows the whole.
        assert!(
            h.labels().iter().any(|l| l.starts_with("0 of 1 video · ")),
            "{:?}",
            h.labels()
        );
        h.picture(&format!(
            "printer-recordings-downloading-{}",
            if dark { "night" } else { "day" }
        ));
        h.click("Cancel downloading propellers v2.3 317225704.mp4");
        h.settle();
        let kept = std::fs::metadata(&part).unwrap().len();
        assert!(kept > had && kept < 2_000_000, "{kept}");
        assert!(!dir.join("propellers v2.3 317225704.mp4").exists());
        assert!(
            h.has("Resume propellers v2.3 317225704.mp4"),
            "{:?}",
            h.labels()
        );
        assert!(!h.has("Download propellers v2.3 317225704.mp4"));
        h.picture(&format!(
            "printer-recordings-resume-{}",
            if dark { "night" } else { "day" }
        ));
    }
    let kept = std::fs::metadata(&part).unwrap().len();
    let v = h.agent_ok("list_recordings", json!({}));
    let row = &v["recordings"][2];
    assert_eq!(row["state"], "partly_downloaded", "{row}");
    assert_eq!(row["kept_bytes"], kept);
    server.slow.store(false, Ordering::Relaxed);
    h.click("Resume propellers v2.3 317225704.mp4");
    h.settle();
    is_video(&dir.join("propellers v2.3 317225704.mp4"), 2_000_000);
    assert!(!part.exists());
    let ranges: Vec<String> = server
        .gets
        .lock()
        .unwrap()
        .iter()
        .filter(|g| g.0 == BIG && g.1.ends_with('-'))
        .map(|g| g.1.clone())
        .collect();
    assert_eq!(ranges.len(), 3, "{ranges:?}");
    assert_eq!(ranges[0], "0-");
    let last = server.gets.lock().unwrap().last().cloned().unwrap();
    assert_eq!(last, (BIG.to_string(), format!("{kept}-")));
    let _ = std::fs::remove_dir_all(&dir);
}

/// A video the printer has replaced fails plainly, with Retry.
#[test]
fn a_video_gone_from_the_printer_offers_retry() {
    let mut h = Harness::new();
    let dir = folder("gone");
    let _server = stand_in(&mut h, &dir);
    h.app.printer_ui.history.insert(
        0,
        task("t6", "Ghosts.goo", 1, "/media/mmcblk0p2/local_9.mp4"),
    );
    h.settle();
    h.click("Download Ghosts 9.mp4");
    h.settle();
    assert!(h.has("Retry Ghosts 9.mp4"), "{:?}", h.labels());
    let v = h.agent_ok("list_recordings", json!({}));
    let ghost = &v["recordings"][0];
    assert_eq!(ghost["state"], "failed");
    assert!(
        ghost["error"]
            .as_str()
            .unwrap()
            .contains("no longer on the printer")
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// With the time-lapse setting off the section says how to turn it on; a
/// Phrozen printer's says where its videos are.
#[test]
fn time_lapse_off_and_phrozen_say_so() {
    let mut h = Harness::new();
    let dir = folder("notes");
    let _server = stand_in(&mut h, &dir);
    h.app.printer_ui.status = Some(rs_printer::PrinterStatus::parse(
        &json!({ "CurrentStatus": [0], "TimeLapseStatus": 0 }),
    ));
    h.settle();
    assert!(h.has(crate::recordings::TIME_LAPSE_OFF), "{:?}", h.labels());
    let v = h.agent_ok("list_recordings", json!({}));
    assert_eq!(v["time_lapse_on"], false);
    assert_eq!(v["time_lapse_note"], crate::recordings::TIME_LAPSE_OFF);

    let mut h = Harness::new();
    h.agent_ok(
        "choose_printer",
        json!({"name": "Phrozen Sonic Mighty Revo 16K"}),
    );
    h.app.screen = Screen::Printer;
    h.settle();
    assert!(h.has(crate::recordings::PHROZEN_GO), "{:?}", h.labels());
    h.reveal(crate::recordings::PHROZEN_GO);
    for dark in [true, false] {
        h.mac_dark(dark);
        h.picture(&format!(
            "printer-recordings-phrozen-{}",
            if dark { "night" } else { "day" }
        ));
    }
    let v = h.agent_ok("list_recordings", json!({}));
    assert_eq!(v["note"], crate::recordings::PHROZEN_GO);
    let _ = std::fs::remove_dir_all(&dir);
}

/// The agent tools list the same recordings and download them as the
/// buttons do: by item, by name, all, into a folder they set.
#[test]
fn agents_list_and_download_recordings() {
    let mut h = Harness::new();
    let dir = folder("agent");
    let server = stand_in(&mut h, &dir);
    server.slow.store(false, Ordering::Relaxed);
    let v = h.agent_ok("list_recordings", json!({}));
    let rows = v["recordings"].as_array().unwrap();
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0]["print_file"], "propeller.goo");
    assert_eq!(rows[0]["saves_as"], "propeller 439128608.mp4");
    assert_eq!(rows[0]["size_bytes"], 300_000);
    assert_eq!(rows[0]["length_s"], 6.0);
    assert_eq!(rows[0]["date"], serde_json::Value::Null);
    assert_eq!(rows[0]["state"], "on_printer");
    assert_eq!(v["printer_keeps_about"], 20);
    assert_eq!(v["still_being_made"], 1);
    assert_eq!(v["time_lapse_on"], true);
    assert_eq!(v["folder"], dir.display().to_string());
    // Every row the screen shows, and only those.
    for r in rows {
        let name = r["saves_as"].as_str().unwrap();
        assert!(h.has(&format!("Download {name}")), "{name}");
    }

    let elsewhere = folder("agent-elsewhere");
    let v = h.agent_ok(
        "download_recording",
        json!({"item": 2, "folder": elsewhere.display().to_string()}),
    );
    assert_eq!(v["saved"][0]["task_id"], "t4");
    is_video(&elsewhere.join("Cover 846647706.mp4"), 450_000);
    assert_eq!(
        h.app.settings.prefs.recordings_dir.as_deref(),
        Some(elsewhere.as_path())
    );
    assert!(
        h.has("Show Cover 846647706.mp4 in Finder"),
        "{:?}",
        h.labels()
    );

    let v = h.agent_ok("download_recording", json!({"name": "PROPELLER.goo"}));
    assert_eq!(v["saved"][0]["task_id"], "t5");
    let v = h.agent_ok("download_recording", json!({"all": true}));
    // Only the one not saved yet came.
    assert_eq!(v["saved"].as_array().unwrap().len(), 1);
    assert_eq!(v["saved"][0]["task_id"], "t1");
    let v = h.agent_ok("list_recordings", json!({}));
    assert!(
        v["recordings"]
            .as_array()
            .unwrap()
            .iter()
            .all(|r| r["state"] == "downloaded")
    );
    let e = h
        .agent("download_recording", json!({"name": "nope"}))
        .unwrap_err();
    assert!(e.contains("list_recordings"), "{e}");
    let e = h
        .agent("download_recording", json!({"folder": "relative/x"}))
        .unwrap_err();
    assert!(e.contains("full path"), "{e}");

    // Cancel through the agent, then carry on.
    server.slow.store(true, Ordering::Relaxed);
    std::fs::remove_file(elsewhere.join("propellers v2.3 317225704.mp4")).unwrap();
    h.settle();
    let v = h.agent_ok("download_recording", json!({"item": 3, "wait": false}));
    assert!(v["download"].is_object(), "{v}");
    until(&mut h, "some bytes", |_| {
        std::fs::metadata(elsewhere.join(".propellers v2.3 317225704.mp4.part"))
            .is_ok_and(|m| m.len() > 50_000)
    });
    assert_eq!(
        h.agent_ok("download_recording", json!({"cancel": true}))["cancelled"],
        true
    );
    h.settle();
    let row = h.agent_ok("list_recordings", json!({}))["recordings"][2].clone();
    assert_eq!(row["state"], "partly_downloaded", "{row}");
    assert!(row["kept_bytes"].as_u64().unwrap() > 50_000, "{row}");
    assert!(h.has("Resume propellers v2.3 317225704.mp4"));
    // The agent's download carries on, as the row's Resume does.
    server.slow.store(false, Ordering::Relaxed);
    let v = h.agent_ok("download_recording", json!({"item": 3}));
    assert_eq!(v["saved"][0]["task_id"], "t1", "{v}");
    is_video(&elsewhere.join("propellers v2.3 317225704.mp4"), 2_000_000);
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&elsewhere);
}

/// Right after the app starts the printer is chosen but its history not
/// yet read: the agent waits for it rather than answer "no recordings",
/// and says so if the printer still has not answered.
#[test]
fn agents_are_told_when_the_printer_has_not_answered_yet() {
    let mut h = Harness::new();
    let dir = folder("connecting");
    let _server = stand_in(&mut h, &dir);
    let history = std::mem::take(&mut h.app.printer_ui.history);
    h.app.printer_ui.history_read = false;
    h.settle();
    let t = Instant::now();
    let v = h.agent_ok("list_recordings", json!({}));
    assert!(t.elapsed() >= Duration::from_millis(300), "it waited");
    assert_eq!(v["recordings"].as_array().unwrap().len(), 0);
    assert!(
        v["connecting"].as_str().unwrap().contains("call again"),
        "{v}"
    );
    // Once the history has come, the list is whole and nothing is said.
    h.app.printer_ui.history = history;
    h.app.printer_ui.history_read = true;
    h.app.printer_ui.recordings.history_changed();
    let v = h.agent_ok("list_recordings", json!({}));
    assert_eq!(v["recordings"].as_array().unwrap().len(), 3, "{v}");
    assert!(v.get("connecting").is_none(), "{v}");
}
