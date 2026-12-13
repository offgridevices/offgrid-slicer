//! The pop-up of a file on the printer or a past print, with a stand-in
//! printer: lists and pictures come from fakes at a documentation address,
//! and nothing here talks to a real printer, starts, stops or deletes.

use std::sync::Arc;

use eframe::egui::{Key, Modifiers, Pos2};
use serde_json::json;

use crate::app::Screen;
use crate::printer_details::{Item, List};
use crate::printer_thumbs::{Source, Thumbs};
use crate::printer_ui::Control;
use crate::ui_tests::Harness;

/// A documentation address (RFC 5737): nothing answers there.
const IP: &str = "192.0.2.1";
const GHOSTS: &str = "/local//Ghosts.goo";

/// The start of a GOO file as the printer's web server hands it out:
/// sliced by Example Slicer on 30 Sep 2026, 1114 layers of 0.05 mm, and a
/// green big preview.
fn ghosts_head() -> Vec<u8> {
    use rs_formats::goo::v3::*;
    let printer = rs_core::PrinterProfile::elegoo_saturn_4_ultra();
    let mut resin = rs_core::ResinProfile::elegoo_saturn_4_ultra_default();
    resin.normal.layer_height_um = 50.0;
    let file = GooV3File {
        header: HeaderV3::from_profiles(
            "Example Slicer",
            "8.0.0",
            "2026-09-30T20:59:07.699Z",
            &printer,
            &resin,
        ),
        small_preview: vec![0; SMALL_PREVIEW_LEN],
        big_preview: [0x07, 0xE0].repeat(BIG_PREVIEW_LEN / 2),
        params: ParamsV3::from_profiles(
            &printer,
            &resin,
            PrintTotals {
                layer_count: 1114,
                print_time_s: 11_655,
                volume_mm3: 9_910.9,
            },
        ),
        layers: Vec::new(),
    };
    file.to_bytes()[..HEAD_LEN].to_vec()
}

/// A `w` x `h` BMP of one colour, as the printer's history pictures are.
fn bmp(w: i32, h: i32) -> Vec<u8> {
    let px = (w * h) as usize;
    let mut b = Vec::new();
    b.extend_from_slice(b"BM");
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
        b.extend_from_slice(&[255, 0, 0, 255]);
    }
    b
}

fn task(
    id: &str,
    file: &str,
    status: i64,
    begin: i64,
    end: i64,
    more: serde_json::Value,
) -> rs_printer::HistoryDetail {
    let mut v = json!({
        "TaskId": id,
        "TaskName": format!("/media/mmcblk0p3/{file}"),
        "TaskStatus": status,
        "BeginTime": begin,
        "EndTime": end,
        "Thumbnail": format!("http://{IP}:3030/media/mmcblk0p1/history_image/{id}.bmp"),
        "SliceInformation": {
            "layer_height": 0.05000000074505806, "total_layer_numbers": 1114,
            "print_time": 11655, "volume": 9.91, "normal_layer_exposure_time": 2500,
            "bottom_layer_numbers": 5, "bottom_layer_exposure_time": 40000,
            "transition_layer_numbers": 3, "machine_name": "Elegoo Saturn 4 Ultra",
            "resin_name": "", "profile_name": ""
        }
    });
    for (k, x) in more.as_object().unwrap() {
        v[k] = x.clone();
    }
    rs_printer::HistoryDetail::parse(&v)
}

/// A connected, idle Saturn 4 Ultra with two files and three past prints,
/// newest first as the printer lists them; its pictures come from a
/// stand-in web server that notes every request.
fn stand_in(h: &mut Harness) -> Arc<std::sync::Mutex<Vec<Source>>> {
    let asked = Arc::new(std::sync::Mutex::new(Vec::new()));
    let noted = asked.clone();
    let head = ghosts_head();
    let p = &mut h.app.printer_ui;
    p.thumbs = Thumbs::with_fetch(Arc::new(move |ip, source| {
        assert_eq!(ip.to_string(), IP);
        noted.lock().unwrap().push(source.clone());
        match source {
            Source::FileHead(p) if p == "/media/mmcblk0p3/Ghosts.goo" => Some(head.clone()),
            Source::Url(u) if u.ends_with("/t3.bmp") => Some(bmp(4, 3)),
            _ => None,
        }
    }));
    p.selected = Some(IP.parse().unwrap());
    p.thumbs.for_printer(p.selected);
    p.details.for_printer(p.selected);
    p.connected = true;
    p.last_event = Some(std::time::Instant::now());
    p.status = Some(rs_printer::PrinterStatus::parse(
        &json!({ "CurrentStatus": [0] }),
    ));
    p.files = [GHOSTS, "/local//ring.ctb"]
        .map(|n| rs_printer::FileEntry::parse(&json!({ "name": n, "type": 1 })))
        .to_vec();
    p.history = vec![
        task(
            "t3",
            "Ghosts.goo",
            1,
            1_790_801_989,
            1_790_811_468,
            json!({
                "AlreadyPrintLayer": 1114, "TimeLapseVideoUrl": "/media/mmcblk0p2/local_1.mp4"
            }),
        ),
        task(
            "t2",
            "whistle.goo",
            2,
            590_000,
            590_000,
            json!({
                "AlreadyPrintLayer": 0, "ErrorStatusReason": 8
            }),
        ),
        // The printer's clock was not set: no dates, only how long.
        task(
            "t1",
            "Ghosts.goo",
            3,
            588_857,
            590_057,
            json!({ "AlreadyPrintLayer": 120 }),
        ),
    ];
    h.app.screen = Screen::Printer;
    h.step(Vec::new());
    asked
}

/// Frames until the open pop-up's picture is read.
fn wait_for_picture(h: &mut Harness) {
    let t0 = std::time::Instant::now();
    while h.app.printer_ui.details.loading() {
        assert!(
            t0.elapsed().as_secs() < crate::ui_tests::HANG_SECS,
            "the picture never arrived"
        );
        h.step(Vec::new());
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    h.step(Vec::new());
    h.step(Vec::new());
}

fn open(h: &Harness) -> Option<Item> {
    h.app.printer_ui.details.open.clone()
}

fn item(list: List, key: &str) -> Option<Item> {
    Some(Item {
        list,
        key: key.into(),
    })
}

/// A click on a file's picture opens its pop-up with the file's biggest
/// picture and every fact; Esc, × and a click outside each close it.
#[test]
fn a_file_opens_big_with_every_fact_and_closes_three_ways() {
    let mut h = Harness::new();
    let asked = stand_in(&mut h);
    h.click_near("Details of Ghosts.goo", "Refresh the file list");
    assert_eq!(open(&h), item(List::Files, GHOSTS));
    wait_for_picture(&mut h);
    assert_eq!(h.app.printer_ui.details.picture_size(), Some([290, 290]));
    // Saved when `RS_UI_PICTURES` names a folder, to compare with the design.
    for dark in [true, false] {
        h.mac_dark(dark);
        h.picture(&format!(
            "printer-file-{}",
            if dark { "night" } else { "day" }
        ));
    }
    assert!(
        asked
            .lock()
            .unwrap()
            .contains(&Source::FileHead("/media/mmcblk0p3/Ghosts.goo".into()))
    );
    for fact in [
        "Sliced with: Example Slicer 8.0.0",
        "Kept in: Printer memory",
        "Layers: 1114 × 0.05 mm",
        "Height: 55.7 mm",
        "Print time: 3h 14m 15s",
        "Resin: 9.9 ml",
        "Times: 2",
        "Last outcome: Completed",
    ] {
        assert!(h.has(fact), "{fact:?} not in {:?}", h.labels());
    }
    assert!(
        h.labels()
            .iter()
            .any(|l| l.starts_with("Sliced: 2026-09-30 "))
    );
    assert!(h.has("On the printer · 1 of 2"), "{:?}", h.labels());
    let view = h.app.printer_ui.details_view().unwrap();
    assert!(
        view.under
            .is_some_and(|(label, _)| label == "Resin profile")
    );

    h.key(Modifiers::NONE, Key::Escape);
    assert_eq!(open(&h), None);

    h.click_near("Details of Ghosts.goo", "Refresh the file list");
    assert!(open(&h).is_some());
    h.click("Close");
    assert_eq!(open(&h), None);

    h.click_near("Details of Ghosts.goo", "Refresh the file list");
    assert!(open(&h).is_some());
    // Outside the pop-up, on the dimmed screen behind it.
    h.click_at(Pos2::new(6.0, 300.0));
    assert_eq!(open(&h), None);
}

/// Arrows step through the past prints, stopping at the ends; the plate's
/// own keys rest meanwhile.
#[test]
fn arrows_step_through_past_prints_and_the_plate_keys_rest() {
    let mut h = Harness::new();
    let block = h.add_block([10.0, 10.0, 10.0]);
    stand_in(&mut h);
    h.click("whistle.goo");
    assert_eq!(open(&h), item(List::History, "t2"));
    assert!(h.has("Past print · 2 of 3"), "{:?}", h.labels());
    assert!(
        h.has("Reason: model detached (release failed)"),
        "{:?}",
        h.labels()
    );
    assert!(h.has("Failed"));
    // The printer has no picture of this one: a plain place says so.
    wait_for_picture(&mut h);
    assert_eq!(h.app.printer_ui.details.picture_size(), None);
    for dark in [true, false] {
        h.mac_dark(dark);
        h.picture(&format!(
            "printer-past-print-{}",
            if dark { "night" } else { "day" }
        ));
    }

    h.key(Modifiers::NONE, Key::ArrowRight);
    assert_eq!(open(&h), item(List::History, "t1"));
    // A printer clock that was not set gives no dates, only how long.
    assert!(h.has("Took: 20m 00s"), "{:?}", h.labels());
    assert!(!h.labels().iter().any(|l| l.starts_with("Started:")));
    h.key(Modifiers::NONE, Key::ArrowDown);
    assert_eq!(open(&h), item(List::History, "t1"), "stays at the end");
    h.key(Modifiers::NONE, Key::ArrowLeft);
    h.key(Modifiers::NONE, Key::ArrowUp);
    assert_eq!(open(&h), item(List::History, "t3"));
    h.key(Modifiers::NONE, Key::ArrowLeft);
    assert_eq!(open(&h), item(List::History, "t3"), "stays at the start");
    wait_for_picture(&mut h);
    assert_eq!(h.app.printer_ui.details.picture_size(), Some([4, 3]));
    for fact in [
        "Took: 2h 37m 59s",
        "Layers printed: 1114 / 1114",
        "Time-lapse video: On the printer",
        "Layer height: 0.05 mm",
        "Expected time: 3h 14m 15s",
        "Exposure: 2.5 s",
        "Bottom layers: 5 × 40 s",
        "Printer: Elegoo Saturn 4 Ultra",
    ] {
        assert!(h.has(fact), "{fact:?} not in {:?}", h.labels());
    }
    assert!(
        h.labels()
            .iter()
            .any(|l| l.starts_with("Started: 2026-09-"))
    );

    // Delete would remove the chosen model; with the pop-up open it rests.
    h.key(Modifiers::NONE, Key::Delete);
    assert!(
        h.app.scene.objects.iter().any(|o| o.id == block),
        "the model is still there"
    );

    // The past print's file is on the printer: its pop-up is a click away.
    h.click("Show the file");
    assert_eq!(open(&h), item(List::Files, GHOSTS));
}

/// Print… and Delete… in the pop-up only ask; the pop-up waits behind the
/// question and comes back when it is cancelled.
#[test]
fn print_and_delete_in_the_pop_up_still_ask_first() {
    let mut h = Harness::new();
    stand_in(&mut h);
    h.click_near("Details of Ghosts.goo", "Refresh the file list");
    wait_for_picture(&mut h);

    h.click("Delete…");
    assert_eq!(
        h.app.printer_ui.confirm,
        Some(Control::Delete(GHOSTS.into()))
    );
    assert!(h.has("Delete \"Ghosts.goo\" from the printer? This cannot be undone."));
    assert!(!h.has("Print…"), "the pop-up waits behind the question");
    h.click("Cancel");
    assert_eq!(h.app.printer_ui.confirm, None);
    assert_eq!(open(&h), item(List::Files, GHOSTS));
    assert!(h.app.printer_ui.files.iter().any(|f| f.name == GHOSTS));

    h.click("Print…");
    assert_eq!(
        h.app.printer_ui.confirm,
        Some(Control::Start(GHOSTS.into()))
    );
    h.click("Cancel");
    assert_eq!(h.app.printer_ui.confirm, None);

    // From a past print, its file is printed again, after asking.
    h.key(Modifiers::NONE, Key::Escape);
    h.app.printer_ui.details.open = item(List::History, "t3");
    h.step(Vec::new());
    h.click("Print again…");
    assert_eq!(
        h.app.printer_ui.confirm,
        Some(Control::Start(GHOSTS.into()))
    );
    h.click("Cancel");

    // While printing, Print… is off and says why.
    h.app.printer_ui.status = Some(rs_printer::PrinterStatus::parse(&json!({
        "CurrentStatus": [1],
        "PrintInfo": { "Status": 3, "Filename": "whistle.goo" }
    })));
    h.step(Vec::new());
    let view = h.app.printer_ui.details_view().unwrap();
    assert!(matches!(view.print, Some(Err(_))), "{:?}", view.print);
}

/// Agents open the same pop-up and read the same facts, without a click.
#[test]
fn agents_open_a_file_or_past_print_and_read_its_facts() {
    let mut h = Harness::new();
    stand_in(&mut h);
    let r = h.agent_ok(
        "printer_details",
        json!({"list": "history", "name": "Ghosts.goo"}),
    );
    assert_eq!(
        open(&h),
        item(List::History, "t3"),
        "the latest print of it"
    );
    assert_eq!(r["outcome"], "Completed");
    assert_eq!(r["picture"], json!({"width": 4, "height": 3}));
    assert_eq!(r["place"], "Past print · 1 of 3");
    let facts = r["facts"].as_array().unwrap();
    assert!(
        facts.contains(&json!({"group": "This print", "label": "Took", "value": "2h 37m 59s"}))
    );
    // The same fact on screen.
    assert!(h.has("Took: 2h 37m 59s"));
    assert_eq!(r["print"]["enabled"], true);
    // The answer names the button, as it is on screen.
    assert_eq!(r["print"]["button"], "Print again…");
    assert!(h.has("Print again…"));

    let r = h.agent_ok("printer_details", json!({"item": 1}));
    assert_eq!(r["path"], GHOSTS);
    assert_eq!(r["picture"], json!({"width": 290, "height": 290}));
    assert!(r["facts"].as_array().unwrap().contains(
        &json!({"group": "How it prints", "label": "Layers", "value": "1114 × 0.05 mm"})
    ));
    assert_eq!(r["delete"]["enabled"], true);
    assert_eq!(r["delete"]["button"], "Delete…");
    assert_eq!(r["print"]["button"], "Print…");
    // Nothing was asked for, let alone done.
    assert_eq!(h.app.printer_ui.confirm, None);

    let state = h.agent_ok("get_state", json!({}));
    assert_eq!(state["network_printer"]["details_open"]["path"], GHOSTS);
    let r = h.agent_ok("printer_details", json!({}));
    assert_eq!(r["path"], GHOSTS, "reads the open one");

    h.agent_ok("printer_details", json!({"close": true}));
    assert_eq!(open(&h), None);
    assert!(
        h.agent("printer_details", json!({"name": "nothing.goo"}))
            .is_err()
    );
}
