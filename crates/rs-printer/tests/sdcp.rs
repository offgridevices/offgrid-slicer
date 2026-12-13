//! End-to-end tests against the in-process fake printer.

mod fake_printer;

use std::net::{SocketAddr, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use fake_printer::{BOARD, FakeConfig, FakePrinter};
use rs_core::hash::{hex, md5};
use rs_printer::{
    DiscoveryOptions, Error, MachineState, PrintState, Protocol, SdcpClient, StatusWatcher,
    TaskStatus, UploadPhase, UploadSource, WatchEvent, cmd, discover_with, probe_addr,
};

const MIB: usize = 1024 * 1024;

fn connect(fake: &FakePrinter) -> SdcpClient {
    SdcpClient::connect_with(fake.ip(), fake.options()).expect("connect to fake")
}

fn pattern(len: usize) -> Vec<u8> {
    (0..len)
        .map(|i| (i.wrapping_mul(31) ^ (i >> 9)) as u8)
        .collect()
}

fn no_cancel() -> AtomicBool {
    AtomicBool::new(false)
}

#[test]
fn probe_and_discover_ignore_garbage_datagrams() {
    let fake = FakePrinter::start(FakeConfig {
        noise: true,
        ..FakeConfig::default()
    });
    let addr = SocketAddr::new(fake.ip(), fake.udp_port);
    let p = probe_addr(addr, Duration::from_secs(2)).unwrap();
    assert_eq!(p.protocol, Protocol::SdcpV3);
    assert_eq!(p.mainboard_id, BOARD);
    assert_eq!(p.machine_name, "Saturn 4 Ultra");
    assert_eq!(p.firmware_version, "V9.9.9");
    assert_eq!(p.ip, fake.ip());

    let found = discover_with(&DiscoveryOptions {
        timeout: Duration::from_millis(600),
        port: fake.udp_port,
        targets: vec![fake.ip()],
        mdns: false,
    });
    assert_eq!(found.len(), 1, "duplicates are merged: {found:?}");
}

#[test]
fn probe_times_out_when_nobody_answers() {
    let silent = UdpSocket::bind("127.0.0.1:0").unwrap();
    let start = Instant::now();
    let r = probe_addr(silent.local_addr().unwrap(), Duration::from_millis(300));
    assert!(matches!(r, Err(Error::Timeout(_))), "{r:?}");
    assert!(start.elapsed() < Duration::from_secs(2));
}

#[test]
fn status_and_attributes() {
    let fake = FakePrinter::start(FakeConfig::default());
    let client = connect(&fake);
    let s = client.status().unwrap();
    assert_eq!(s.machine(), MachineState::Idle);
    assert_eq!(s.uv_led_temp_c, Some(31.5));
    let p = s.print.as_ref().unwrap();
    assert_eq!(p.state, Some(PrintState::Complete));
    assert_eq!(p.progress_percent(), Some(25));
    assert_eq!(p.filename.as_deref(), Some("benchy.goo"));
    assert_eq!(
        s.raw["FirmwareOnlyField"]["nested"], true,
        "unknown fields kept"
    );
    assert_eq!(client.last_status(), Some(s));

    let a = client.attributes().unwrap();
    assert_eq!(a.resolution.as_deref(), Some("11520x5120"));
    assert_eq!(a.supported_file_types, ["goo", "ctb"]);
    assert_eq!(a.remaining_memory, Some(123456789));
    assert_eq!(a.raw["SomethingNew"], 5);
}

#[test]
fn file_list_history_and_delete() {
    let fake = FakePrinter::start(FakeConfig::default());
    let client = connect(&fake);
    let files = client.file_list("/local/").unwrap();
    assert_eq!(files.len(), 2);
    assert_eq!(files[0].file_name(), "benchy.goo");
    assert_eq!(files[0].used_size, Some(1234));
    assert!(files[1].is_folder);
    assert_eq!(
        fake.commands(cmd::FILE_LIST),
        [serde_json::json!({"Url": "/local/"})]
    );

    let ids = client.history().unwrap();
    assert_eq!(ids, ["task-1", "task-2"]);
    let details = client.history_details(&ids).unwrap();
    assert_eq!(details.len(), 2);
    assert_eq!(details[0].file_name(), "task-1.goo");
    assert_eq!(details[0].status, Some(TaskStatus::Completed));
    assert_eq!(
        details[0].end_time,
        Some(1700003600),
        "string numbers accepted"
    );
    assert_eq!(details[0].thumbnail, None);
    assert!(client.history_details(&[]).unwrap().is_empty());

    let failed = client
        .delete_files(&["/local/benchy.goo", "/local/missing.goo"], &[])
        .unwrap();
    assert_eq!(failed, ["/local/missing.goo"]);
    assert_eq!(client.file_list("/local/").unwrap().len(), 1);
}

#[test]
fn noise_and_unknown_messages_are_ignored() {
    let fake = FakePrinter::start(FakeConfig {
        noise: true,
        ..FakeConfig::default()
    });
    let client = connect(&fake);
    for _ in 0..3 {
        assert_eq!(client.status().unwrap().machine(), MachineState::Idle);
        assert_eq!(client.file_list("/local/").unwrap().len(), 2);
    }
    assert!(client.is_connected());
    assert!(
        fake.state.lock().unwrap().pongs_from_client >= 1,
        "server pings are answered"
    );
}

#[test]
fn unanswered_command_times_out_without_breaking_the_session() {
    let fake = FakePrinter::start(FakeConfig {
        silent: vec![cmd::HISTORY],
        ..FakeConfig::default()
    });
    let mut opts = fake.options();
    opts.request_timeout = Duration::from_millis(300);
    let client = SdcpClient::connect_with(fake.ip(), opts).unwrap();
    let start = Instant::now();
    assert!(matches!(client.history(), Err(Error::Timeout(_))));
    assert!(start.elapsed() < Duration::from_secs(2));
    assert!(client.status().is_ok());
}

#[test]
fn heartbeat_pings_are_sent() {
    let fake = FakePrinter::start(FakeConfig::default());
    let mut opts = fake.options();
    opts.heartbeat = Duration::from_millis(100);
    let client = SdcpClient::connect_with(fake.ip(), opts).unwrap();
    std::thread::sleep(Duration::from_millis(700));
    assert!(fake.state.lock().unwrap().pings >= 2);
    assert!(client.status().is_ok(), "\"pong\" replies are harmless");
}

#[test]
fn a_printer_that_goes_silent_counts_as_gone() {
    let fake = FakePrinter::start(FakeConfig::default());
    let mut opts = fake.options();
    opts.heartbeat = Duration::from_millis(100);
    let client = SdcpClient::connect_with(fake.ip(), opts).unwrap();
    std::thread::sleep(Duration::from_millis(400));
    assert!(client.is_connected(), "a printer that answers stays");
    fake.state.lock().unwrap().deaf = true;
    let deadline = Instant::now() + Duration::from_secs(3);
    while client.is_connected() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(
        !client.is_connected(),
        "silence for three heartbeats ends it"
    );
}

#[test]
fn a_silent_printer_that_never_answered_pings_counts_as_gone_after_a_missed_command() {
    let fake = FakePrinter::start(FakeConfig::default());
    fake.state.lock().unwrap().deaf = true;
    let mut opts = fake.options();
    opts.heartbeat = Duration::from_millis(100);
    opts.request_timeout = Duration::from_millis(200);
    let client = SdcpClient::connect_with(fake.ip(), opts).unwrap();
    std::thread::sleep(Duration::from_millis(500));
    assert!(client.is_connected(), "no pings answered is not enough");
    assert!(matches!(client.status(), Err(Error::Timeout(_))));
    let deadline = Instant::now() + Duration::from_secs(3);
    while client.is_connected() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(!client.is_connected());
}

#[test]
fn disconnect_is_reported() {
    let fake = FakePrinter::start(FakeConfig::default());
    let client = connect(&fake);
    let events = client.subscribe();
    fake.kick_clients();
    let deadline = Instant::now() + Duration::from_secs(3);
    while client.is_connected() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(!client.is_connected());
    assert!(matches!(client.status(), Err(Error::Disconnected)));
    assert!(
        events
            .try_iter()
            .any(|e| e == rs_printer::SdcpEvent::Disconnected)
    );
}

#[test]
fn upload_small_file() {
    let fake = FakePrinter::start(FakeConfig {
        chunked_http: true,
        ..FakeConfig::default()
    });
    let client = connect(&fake);
    let data = pattern(1000);
    let mut phases = Vec::new();
    let report = client
        .upload(
            UploadSource::Bytes(&data),
            "small.goo",
            &mut |p| {
                if phases.last() != Some(&p.phase) {
                    phases.push(p.phase)
                }
            },
            &no_cancel(),
        )
        .unwrap();
    assert_eq!(report.md5, hex(&md5(&data)));
    assert_eq!((report.size, report.chunks), (1000, 1));
    assert!(report.listed);
    assert_eq!(
        phases,
        [
            UploadPhase::Hashing,
            UploadPhase::Sending,
            UploadPhase::Checking
        ]
    );
    let s = fake.state.lock().unwrap();
    assert_eq!(s.stored["small.goo"], data);
    let c = &s.chunks[0];
    assert_eq!(
        c.field_order,
        ["S-File-MD5", "Check", "Offset", "Uuid", "TotalSize", "File"]
    );
    assert_eq!((c.check.as_str(), c.offset, c.total), ("1", 0, 1000));
    assert_eq!(c.uuid, report.uuid);
    assert_eq!(c.md5, report.md5);
}

/// A name already in internal storage gets the next free number, so an
/// upload never replaces a file on the printer.
#[test]
fn free_names_skip_files_on_the_printer() {
    let fake = FakePrinter::start(FakeConfig::default());
    let client = connect(&fake);
    assert_eq!(client.free_name("cat.goo").unwrap(), "cat.goo");
    assert_eq!(client.free_name("benchy.goo").unwrap(), "benchy-2.goo");
    let name = client.free_name("benchy.goo").unwrap();
    client
        .upload(
            UploadSource::Bytes(&pattern(10)),
            &name,
            &mut |_| {},
            &no_cancel(),
        )
        .unwrap();
    assert_eq!(client.free_name("benchy.goo").unwrap(), "benchy-3.goo");
    assert_eq!(
        fake.state.lock().unwrap().stored.len(),
        1,
        "benchy.goo untouched"
    );
    assert_eq!(rs_printer::free_name("notes", |n| n == "notes"), "notes-2");
    assert_eq!(rs_printer::free_name(".goo", |n| n == ".goo"), ".goo-2");
}

#[test]
fn upload_exact_mib_multiple_sends_no_empty_chunk() {
    let fake = FakePrinter::start(FakeConfig::default());
    let client = connect(&fake);
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"));
    let path = dir.join("rs-printer-exact-2mib.goo");
    let data = pattern(2 * MIB);
    std::fs::write(&path, &data).unwrap();
    let report = client
        .upload(
            UploadSource::File(&path),
            "exact.goo",
            &mut |_| {},
            &no_cancel(),
        )
        .unwrap();
    std::fs::remove_file(&path).ok();
    assert_eq!(report.chunks, 2);
    let s = fake.state.lock().unwrap();
    let got: Vec<(u64, usize)> = s.chunks.iter().map(|c| (c.offset, c.len)).collect();
    assert_eq!(got, [(0, MIB), (MIB as u64, MIB)]);
    assert_eq!(s.stored["exact.goo"], data);
}

#[test]
fn upload_uneven_size_from_file() {
    let fake = FakePrinter::start(FakeConfig::default());
    let client = connect(&fake);
    let data = pattern(2 * MIB + 17);
    let report = client
        .upload(
            UploadSource::Bytes(&data),
            "uneven.goo",
            &mut |_| {},
            &no_cancel(),
        )
        .unwrap();
    assert_eq!(report.chunks, 3);
    let s = fake.state.lock().unwrap();
    assert_eq!(s.chunks.last().unwrap().len, 17);
    assert_eq!(s.stored["uneven.goo"], data);
}

#[test]
fn empty_file_is_refused_before_sending() {
    let fake = FakePrinter::start(FakeConfig::default());
    let client = connect(&fake);
    let r = client.upload(
        UploadSource::Bytes(&[]),
        "empty.goo",
        &mut |_| {},
        &no_cancel(),
    );
    assert!(matches!(r, Err(Error::InvalidInput(_))), "{r:?}");
    assert!(fake.state.lock().unwrap().chunks.is_empty());
    let bad_name = client.upload(
        UploadSource::Bytes(b"x"),
        "../x.goo",
        &mut |_| {},
        &no_cancel(),
    );
    assert!(matches!(bad_name, Err(Error::InvalidInput(_))));
}

#[test]
fn md5_failure_reported_by_printer() {
    let fake = FakePrinter::start(FakeConfig {
        corrupt_md5: true,
        ..FakeConfig::default()
    });
    let client = connect(&fake);
    let r = client.upload(
        UploadSource::Bytes(&pattern(5000)),
        "bad.goo",
        &mut |_| {},
        &no_cancel(),
    );
    match r {
        Err(Error::FileCheck { code: Some(1), .. }) => {}
        other => panic!("expected MD5 check failure, got {other:?}"),
    }
}

#[test]
fn cancel_mid_upload() {
    let fake = FakePrinter::start(FakeConfig::default());
    let client = connect(&fake);
    let cancel = AtomicBool::new(false);
    let data = pattern(3 * MIB + 100);
    let r = client.upload(
        UploadSource::Bytes(&data),
        "cancel.goo",
        &mut |p| {
            if p.phase == UploadPhase::Sending {
                cancel.store(true, Ordering::SeqCst);
            }
        },
        &cancel,
    );
    assert!(matches!(r, Err(Error::Cancelled)), "{r:?}");
    // Stopped inside the first chunk: the printer never got all of it.
    let s = fake.state.lock().unwrap();
    assert!(s.chunks.len() <= 1, "{} chunks", s.chunks.len());
    assert!(!s.stored.contains_key("cancel.goo"));
    drop(s);
    let stop = fake.commands(cmd::STOP_FILE_TRANSFER);
    assert_eq!(stop.len(), 1, "{stop:?}");
    assert_eq!(stop[0]["FileName"], "cancel.goo");
    assert_eq!(stop[0]["Uuid"].as_str().map(str::len), Some(36));
}

#[test]
fn print_control_commands() {
    let fake = FakePrinter::start(FakeConfig::default());
    let client = connect(&fake);
    client.start_print("benchy.goo", 0).unwrap();
    client.pause().unwrap();
    client.resume().unwrap();
    client.stop().unwrap();
    assert_eq!(
        fake.commands(cmd::START_PRINT),
        [serde_json::json!({"Filename": "benchy.goo", "StartLayer": 0})]
    );
    for c in [cmd::PAUSE, cmd::RESUME, cmd::STOP] {
        assert_eq!(fake.commands(c).len(), 1);
    }
    assert!(client.status().unwrap().is_printing());

    let refusing = FakePrinter::start(FakeConfig {
        start_ack: 2,
        ..FakeConfig::default()
    });
    let client = connect(&refusing);
    match client.start_print("nope.goo", 0) {
        Err(Error::Rejected {
            cmd: 128,
            ack: 2,
            meaning: Some(m),
        }) => assert_eq!(m, "file not found"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn camera_is_switched_off_on_drop() {
    let fake = FakePrinter::start(FakeConfig::default());
    let client = connect(&fake);
    let url = client.set_camera(true).unwrap();
    assert_eq!(url.as_deref(), Some("rtsp://127.0.0.1:554/video"));
    assert!(fake.state.lock().unwrap().camera_on);
    drop(client);
    assert!(!fake.state.lock().unwrap().camera_on);
    let enables: Vec<_> = fake
        .commands(cmd::VIDEO_STREAM)
        .iter()
        .map(|d| d["Enable"].clone())
        .collect();
    assert_eq!(enables, [1, 0]);
}

#[test]
fn watcher_streams_status() {
    let fake = FakePrinter::start(FakeConfig::default());
    let (watcher, events) =
        StatusWatcher::spawn(fake.ip(), fake.options(), Duration::from_millis(100)).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    let (mut connected, mut statuses, mut attributes) = (false, 0, false);
    while Instant::now() < deadline && !(connected && statuses >= 2 && attributes) {
        match events.recv_timeout(Duration::from_millis(200)) {
            Ok(WatchEvent::Connected(p)) => connected = p.mainboard_id == BOARD,
            Ok(WatchEvent::Status(_)) => statuses += 1,
            Ok(WatchEvent::Attributes(_)) => attributes = true,
            _ => {}
        }
    }
    assert!(connected && statuses >= 2 && attributes);

    fake.kick_clients();
    let deadline = Instant::now() + Duration::from_secs(8);
    let (mut lost, mut back) = (false, false);
    while Instant::now() < deadline && !back {
        match events.recv_timeout(Duration::from_millis(200)) {
            Ok(WatchEvent::Disconnected(_)) => lost = true,
            Ok(WatchEvent::Connected(_)) if lost => back = true,
            _ => {}
        }
    }
    assert!(
        lost && back,
        "watcher reconnects (lost={lost}, back={back})"
    );
    let start = Instant::now();
    watcher.stop();
    assert!(start.elapsed() < Duration::from_secs(3));
}

#[test]
fn watcher_reports_unreachable_printer() {
    let silent = UdpSocket::bind("127.0.0.1:0").unwrap();
    let mut opts = rs_printer::SdcpOptions {
        discovery_port: silent.local_addr().unwrap().port(),
        ..rs_printer::SdcpOptions::default()
    };
    opts.connect_timeout = Duration::from_millis(200);
    let (watcher, events) = StatusWatcher::spawn(
        "127.0.0.1".parse().unwrap(),
        opts,
        Duration::from_millis(100),
    )
    .unwrap();
    assert!(matches!(
        events.recv_timeout(Duration::from_secs(3)),
        Ok(WatchEvent::Disconnected(_))
    ));
    drop(watcher);
}

/// The next status the watcher reports that `pick` accepts, within a few
/// seconds.
fn wait_status(
    events: &std::sync::mpsc::Receiver<WatchEvent>,
    mut pick: impl FnMut(&rs_printer::PrinterStatus) -> bool,
) -> rs_printer::PrinterStatus {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        match events.recv_timeout(left) {
            Ok(WatchEvent::Status(s)) if pick(&s) => return s,
            Ok(_) => {}
            Err(e) => panic!("no such status: {e}"),
        }
    }
}

/// A print scripted on the fake goes through its stages with its layers
/// advancing, pauses, resumes and stops on the client's commands, and the
/// stopped print is in the history with its time-lapse.
#[test]
fn scripted_print_pauses_resumes_and_stops() {
    let fake = FakePrinter::start(FakeConfig::default());
    {
        let mut s = fake.state.lock().unwrap();
        s.time_lapse = true;
        s.settle = Duration::from_millis(150);
    }
    let (watcher, events) =
        StatusWatcher::spawn(fake.ip(), fake.options(), Duration::from_secs(5)).unwrap();
    let state = |s: &rs_printer::PrinterStatus| s.print.as_ref().and_then(|p| p.state);
    wait_status(&events, |_| true);

    fake.start_scripted_print("part.goo", "task-live", 400, 3_600_000);
    let s = wait_status(&events, |s| state(s) == Some(PrintState::Homing));
    assert!(s.is_printing());
    assert_eq!(s.time_lapse_on, Some(true));
    for layer in [1, 2, 3] {
        fake.set_print(|p| {
            p.state = 3;
            p.layer = layer;
            p.ticks = layer * 9_000;
        });
        let s = wait_status(&events, |s| {
            s.print.as_ref().and_then(|p| p.current_layer) == Some(layer)
        });
        let p = s.print.unwrap();
        assert_eq!(p.state, Some(PrintState::Exposing));
        assert_eq!(p.total_layers, Some(400));
        assert_eq!(p.filename.as_deref(), Some("part.goo"));
        assert_eq!(p.remaining_ms(), Some(3_600_000 - layer * 9_000));
    }

    let client = connect(&fake);
    client.pause().unwrap();
    wait_status(&events, |s| state(s) == Some(PrintState::Pausing));
    let s = wait_status(&events, |s| state(s) == Some(PrintState::Paused));
    assert!(
        s.is_printing(),
        "a paused print is still the printer's print"
    );
    client.resume().unwrap();
    wait_status(&events, |s| state(s) == Some(PrintState::Exposing));
    client.stop().unwrap();
    wait_status(&events, |s| state(s) == Some(PrintState::Stopping));
    let s = wait_status(&events, |s| state(s) == Some(PrintState::Stopped));
    assert!(!s.is_printing());
    assert_eq!(fake.commands(cmd::PAUSE).len(), 1);
    assert_eq!(fake.commands(cmd::RESUME).len(), 1);
    assert_eq!(fake.commands(cmd::STOP).len(), 1);

    let ids = client.history().unwrap();
    assert_eq!(ids[0], "task-live", "the newest print comes first: {ids:?}");
    let h = &client.history_details(&ids[..1]).unwrap()[0];
    assert_eq!(h.status, Some(TaskStatus::Stopped));
    assert_eq!(h.layers_printed, Some(3));
    assert_eq!(h.file_name(), "part.goo");
    assert_eq!(h.raw["TimeLapseVideoStatus"], 1);
    client.close();
    watcher.stop_in_background();
}

/// A scripted print that runs to its end completes, and its history
/// record says so.
#[test]
fn scripted_print_finishes() {
    let fake = FakePrinter::start(FakeConfig::default());
    let (watcher, events) =
        StatusWatcher::spawn(fake.ip(), fake.options(), Duration::from_secs(5)).unwrap();
    wait_status(&events, |_| true);
    fake.start_scripted_print("part.goo", "task-done", 10, 60_000);
    wait_status(&events, |s| s.is_printing());
    fake.finish_print();
    let s = wait_status(&events, |s| !s.is_printing());
    let p = s.print.unwrap();
    assert_eq!(p.state, Some(PrintState::Complete));
    assert_eq!(p.current_layer, Some(10));
    let client = connect(&fake);
    let h = &client.history_details(&["task-done".to_string()]).unwrap()[0];
    assert_eq!(h.status, Some(TaskStatus::Completed));
    assert_eq!(h.end_time.zip(h.begin_time).map(|(e, b)| e - b), Some(60));
    client.close();
    watcher.stop_in_background();
}
