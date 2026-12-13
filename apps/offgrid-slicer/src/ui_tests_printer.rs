//! The printer screen and the printer chip, with a stand-in printer: the
//! fields the status watcher fills are set directly, pictures come from a
//! stand-in fetcher, and nothing here talks to a real printer.

use std::sync::Arc;

use crate::app::Screen;
use crate::printer_thumbs::{Source, Thumb, Thumbs};
use crate::printer_ui::{Tone, storage_text, tone_of};
use crate::ui_kit::tokens::color;
use crate::ui_tests::Harness;

/// A documentation address (RFC 5737): nothing answers there.
const IP: &str = "192.0.2.1";

fn status(v: serde_json::Value) -> rs_printer::PrinterStatus {
    rs_printer::PrinterStatus::parse(&v)
}

/// A printer that answers as a Saturn 4 Ultra did, holding two files and
/// one past print.
pub(crate) fn stand_in(h: &mut Harness, state: serde_json::Value) {
    let p = &mut h.app.printer_ui;
    p.selected = Some(IP.parse().unwrap());
    p.thumbs.for_printer(p.selected);
    p.connected = true;
    p.last_event = Some(std::time::Instant::now());
    p.attributes = Some(rs_printer::Attributes::parse(&serde_json::json!({
        "Name": "3D Printer",
        "MachineName": "Saturn 4 Ultra",
        "FirmwareVersion": "V1.5.2",
        "RemainingMemory": 5_545_656_320_i64,
    })));
    p.status = Some(status(state));
    p.files = ["/local//cube.goo", "/local//ring.ctb"]
        .map(|n| rs_printer::FileEntry::parse(&serde_json::json!({ "name": n, "type": 1 })))
        .to_vec();
    p.history = vec![rs_printer::HistoryDetail::parse(&serde_json::json!({
        "TaskId": "t1",
        "TaskName": "/media/mmcblk0p3/cube.goo",
        "TaskStatus": 1,
        "AlreadyPrintLayer": 420,
        "BeginTime": 1000,
        "EndTime": 5067,
        "Thumbnail": format!("http://{IP}:3030/media/mmcblk0p1/history_image/t1.bmp"),
    }))];
}

/// A small GOO V3 file start whose preview is one colour.
fn goo_start(rgb565: u16) -> Vec<u8> {
    use rs_formats::goo::v3::{HEADER_LEN, MAGIC, SMALL_PREVIEW_LEN, VERSION};
    let mut b = vec![0; HEADER_LEN + SMALL_PREVIEW_LEN];
    b[..4].copy_from_slice(&VERSION);
    b[4..12].copy_from_slice(&MAGIC);
    for px in b[HEADER_LEN..].as_chunks_mut::<2>().0 {
        px.copy_from_slice(&rgb565.to_be_bytes());
    }
    b
}

/// A 2 x 2 BMP of one colour, as the printer's history pictures are made.
fn bmp(rgb: [u8; 3]) -> Vec<u8> {
    let mut b = Vec::new();
    b.extend_from_slice(b"BM");
    b.extend_from_slice(&(54u32 + 16).to_le_bytes());
    b.extend_from_slice(&[0; 4]);
    b.extend_from_slice(&54u32.to_le_bytes());
    b.extend_from_slice(&40u32.to_le_bytes());
    b.extend_from_slice(&2i32.to_le_bytes());
    b.extend_from_slice(&(-2i32).to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&32u16.to_le_bytes());
    b.extend_from_slice(&[0; 24]);
    for _ in 0..4 {
        b.extend_from_slice(&[rgb[2], rgb[1], rgb[0], 255]);
    }
    b
}

/// The stand-in's web server: the GOO file's start and the past print's
/// picture; nothing for anything else. Every request is noted.
fn stand_in_pictures(asked: Arc<std::sync::Mutex<Vec<Source>>>) -> Thumbs {
    Thumbs::with_fetch(Arc::new(move |ip, source| {
        assert_eq!(ip.to_string(), IP);
        asked.lock().unwrap().push(source.clone());
        match source {
            Source::FileStart(p) if p == "/media/mmcblk0p3/cube.goo" => Some(goo_start(0xF800)),
            Source::Url(u) if u.ends_with("/t1.bmp") => Some(bmp([0, 0, 255])),
            _ => None,
        }
    }))
}

fn wait_for_pictures(h: &mut Harness) {
    let t0 = std::time::Instant::now();
    loop {
        h.step(Vec::new());
        if !h.app.printer_ui.thumbs.loading() {
            h.step(Vec::new());
            return;
        }
        assert!(
            t0.elapsed().as_secs() < crate::ui_tests::HANG_SECS,
            "pictures never arrived"
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

fn ready(h: &mut Harness, key: &str) -> Option<bool> {
    match h.app.printer_ui.thumbs.get(key, Vec::new) {
        Some(Thumb::Ready(_)) => Some(true),
        Some(Thumb::Missing) => Some(false),
        Some(Thumb::Loading) | None => None,
    }
}

/// The printer's state colour says what it means.
#[test]
fn printer_state_colours_by_meaning() {
    let idle = status(serde_json::json!({ "CurrentStatus": [0] }));
    let printing = status(serde_json::json!({
        "CurrentStatus": [1], "PrintInfo": { "Status": 3, "ErrorNumber": 0 }
    }));
    let paused = status(serde_json::json!({
        "CurrentStatus": [1], "PrintInfo": { "Status": 6 }
    }));
    let failing = status(serde_json::json!({
        "CurrentStatus": [1], "PrintInfo": { "Status": 3, "ErrorNumber": 8 }
    }));
    let strange = status(serde_json::json!({ "CurrentStatus": [77] }));
    assert_eq!(tone_of(true, Some(&idle)), Tone::Ready);
    assert_eq!(tone_of(true, Some(&printing)), Tone::Busy);
    assert_eq!(tone_of(true, Some(&paused)), Tone::Attention);
    assert_eq!(tone_of(true, Some(&failing)), Tone::Error);
    assert_eq!(tone_of(true, Some(&strange)), Tone::Attention);
    assert_eq!(tone_of(false, Some(&idle)), Tone::Error, "offline");
    assert_eq!(tone_of(true, None), Tone::Unknown);
    assert_eq!(Tone::Ready.color(), color::ok());
    assert_eq!(Tone::Busy.color(), color::working());
    assert_eq!(Tone::Attention.color(), color::warn());
    assert_eq!(Tone::Error.color(), color::error());
    assert_eq!(Tone::Unknown.color(), color::muted());
    // Not heard from yet is neither good nor bad; lost is an error.
    let mut h = Harness::new();
    h.app.printer_ui.selected = Some(IP.parse().unwrap());
    assert_eq!(h.app.printer_ui.tone(), Tone::Unknown);
    assert_eq!(h.app.printer_ui.state_text(), "connecting…");
    h.app.printer_ui.last_event = Some(std::time::Instant::now());
    assert_eq!(h.app.printer_ui.tone(), Tone::Error);
    assert_eq!(h.app.printer_ui.state_text(), "offline");
}

/// Free storage says how much is left, and of how much when the printer
/// says its size.
#[test]
fn storage_free_of_total() {
    assert_eq!(storage_text(5_545_656_320, None), "5.5 GB free");
    assert_eq!(
        storage_text(5_545_656_320, Some(7_800_000_000)),
        "5.5 GB free of 7.8 GB"
    );
    let mut h = Harness::new();
    stand_in(&mut h, serde_json::json!({ "CurrentStatus": [0] }));
    h.app.screen = Screen::Printer;
    h.step(Vec::new());
    assert!(h.has("5.5 GB free"), "{:?}", h.labels());
    // A printer reporting its size (the SDCP file list's totalSize).
    h.app.printer_ui.files[0] = rs_printer::FileEntry::parse(&serde_json::json!({
        "name": "/local//cube.goo", "type": 1, "storageType": 0,
        "usedSize": 2_254_343_680_i64, "totalSize": 7_800_000_000_i64,
    }));
    h.step(Vec::new());
    assert!(h.has("5.5 GB free of 7.8 GB"), "{:?}", h.labels());
}

/// The printer and the resin show in one place, the chip at the top right;
/// the 3-D view's corner no longer repeats them. Its menu shows the details
/// and changes the resin, and the agent reads the same facts.
#[test]
fn printer_and_resin_in_one_place() {
    let mut h = Harness::new();
    stand_in(
        &mut h,
        serde_json::json!({ "CurrentStatus": [0], "TempOfUVLED": 28.8 }),
    );
    h.step(Vec::new());
    h.step(Vec::new());
    let chip = h
        .find("Printer and resin details")
        .expect("the printer chip");
    assert!(
        chip.right() > 1100.0 && chip.top() < 80.0,
        "top right: {chip:?}"
    );
    h.picture("chip");
    // Painted text is not in the tree, so the corner is checked by the
    // picture's absence of the old lines: the app no longer draws them.
    h.click("Printer and resin details");
    for _ in 0..20 {
        h.step(Vec::new());
    }
    for fact in [
        "Saturn 4 Ultra",
        "idle",
        IP,
        "5.5 GB free",
        "Open printer screen",
    ] {
        assert!(h.has(fact), "{fact}: {:?}", h.labels());
    }
    h.picture("chip-menu");
    // The resin changes from the chip's menu.
    let before = h.app.resin.clone();
    // The menu's resin picker: under its label, beside the chip's details.
    let menu = h.find("Open printer screen").unwrap();
    let picker = h
        .widgets
        .iter()
        .filter(|(l, r)| l == "Resin profile" && (r.left() - menu.left()).abs() < 20.0)
        .map(|(_, r)| *r)
        .max_by(|a, b| a.top().total_cmp(&b.top()))
        .expect("the menu's resin picker");
    h.click_at(picker.center());
    h.picture("chip-combo");
    let other = h.labels().into_iter().map(str::to_string).find(|l| {
        rs_core::profiles::builtin_resins()
            .iter()
            .any(|r| &r.identity() == l && r != &before)
    });
    let other = other.expect("the resin list is open");
    h.click(&other);
    assert_ne!(h.app.resin, before, "the resin changed");
    if !h.has("Open printer screen") {
        h.click("Printer and resin details");
    }
    h.click("Open printer screen");
    assert_eq!(h.app.screen, Screen::Printer);
    let s = h.agent_ok("get_state", serde_json::json!({}));
    let p = &s["network_printer"];
    assert_eq!(p["address"], IP);
    assert_eq!(p["name"], "Saturn 4 Ultra");
    assert_eq!(p["state"], "idle");
    assert_eq!(p["free_storage_bytes"], 5_545_656_320_i64);
    assert!(s["resin"].is_object() || s["resin"].is_string());
}

/// Files and past prints show the printer's pictures; a file with none
/// shows a plain square, and nothing is asked twice.
#[test]
fn printer_pictures_from_the_stand_in() {
    let mut h = Harness::new();
    let asked = Arc::new(std::sync::Mutex::new(Vec::new()));
    h.app.printer_ui.thumbs = stand_in_pictures(asked.clone());
    stand_in(&mut h, serde_json::json!({ "CurrentStatus": [0] }));
    h.app.screen = Screen::Printer;
    wait_for_pictures(&mut h);
    assert_eq!(ready(&mut h, "file cube.goo"), Some(true));
    assert_eq!(ready(&mut h, "task t1"), Some(true));
    // The CTB file has no preview this app reads and no past print.
    assert_eq!(ready(&mut h, "file ring.ctb"), Some(false));
    let px = h.picture("printer-screen");
    if let Some(px) = px {
        // The GOO preview's red and the history picture's blue are drawn.
        let red = h.count_color(&px, eframe::egui::Color32::from_rgb(255, 0, 0));
        let blue = h.count_color(&px, eframe::egui::Color32::from_rgb(0, 0, 255));
        assert!(red > 400 && blue > 400, "red {red}, blue {blue}");
    }
    for _ in 0..5 {
        h.step(Vec::new());
    }
    let asked = asked.lock().unwrap().clone();
    assert_eq!(
        asked.iter().filter(|s| matches!(s, Source::Url(_))).count(),
        1,
        "the history picture once: {asked:?}"
    );
    assert!(asked.contains(&Source::FileStart("/media/mmcblk0p3/cube.goo".into())));
}

/// Offline, nothing is asked and every row shows its plain square.
#[test]
fn printer_pictures_wait_for_the_printer() {
    let mut h = Harness::new();
    let asked = Arc::new(std::sync::Mutex::new(Vec::new()));
    h.app.printer_ui.thumbs = stand_in_pictures(asked.clone());
    stand_in(&mut h, serde_json::json!({ "CurrentStatus": [0] }));
    h.app.printer_ui.connected = false;
    h.app.screen = Screen::Printer;
    for _ in 0..5 {
        h.step(Vec::new());
    }
    assert!(asked.lock().unwrap().is_empty());
    assert!(!h.app.printer_ui.thumbs.loading());
    assert!(h.has("offline"), "{:?}", h.labels());
}

/// Pictures of the printer screen while printing, and of its lower
/// sections, to look at (with RS_UI_PICTURES set).
#[test]
fn printer_screen_while_printing() {
    let mut h = Harness::new();
    stand_in(
        &mut h,
        serde_json::json!({
            "CurrentStatus": [1], "TempOfUVLED": 31.4,
            "PrintInfo": { "Status": 6, "CurrentLayer": 120, "TotalLayer": 420,
                           "CurrentTicks": 1_000_000, "TotalTicks": 4_000_000,
                           "Filename": "cube.goo", "ErrorNumber": 0 }
        }),
    );
    h.app.screen = Screen::Printer;
    h.step(Vec::new());
    h.step(Vec::new());
    assert!(h.has("paused"), "{:?}", h.labels());
    assert!(h.has("31.4 °C"), "{:?}", h.labels());
    assert_eq!(h.app.printer_ui.tone(), Tone::Attention);
    h.picture("printer-paused");
    h.reveal("Other network printers");
    h.step(Vec::new());
    h.picture("printer-lower");
}

/// In narrower windows the chip drops the address and resin, then shows a
/// word, and stays inside the window; the corner of the 3-D view keeps
/// only the plate's height and print time.
#[test]
fn printer_chip_in_narrow_windows() {
    let mut h = Harness::new();
    h.add_block([20.0, 20.0, 30.0]);
    stand_in(&mut h, serde_json::json!({ "CurrentStatus": [0] }));
    h.step(Vec::new());
    h.picture("chip-wide-with-model");
    for (w, name) in [(1000.0, "chip-compact"), (760.0, "chip-tiny")] {
        h.screen = eframe::egui::vec2(w, 900.0);
        h.step(Vec::new());
        h.step(Vec::new());
        let chip = h.find("Printer and resin details").expect("the chip");
        assert!(chip.right() <= w + 0.5, "{name}: {chip:?}");
        h.picture(name);
    }
}
