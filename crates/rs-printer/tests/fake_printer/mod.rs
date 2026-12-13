//! In-process fake SDCP V3 printer on 127.0.0.1 with ephemeral ports:
//! UDP discovery responder, WebSocket server and HTTP upload endpoint.
//! Its WebSocket framing and multipart parsing are written independently of
//! the client's.

#![allow(dead_code)]

pub mod link;

use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use rs_core::hash::{base64, hex, md5, sha1};
use rs_printer::{SdcpOptions, cmd};
use serde_json::{Value, json};

pub const BOARD: &str = "fakeboard0001";
pub const CONN_ID: &str = "0123456789abcdef0123456789abcdef";

#[derive(Clone)]
pub struct FakeConfig {
    /// Send junk (unknown request ids, non-JSON, binary, fragmented and
    /// unknown-topic messages, server pings) around every reply.
    pub noise: bool,
    /// Report an MD5 failure after every upload.
    pub corrupt_md5: bool,
    /// Commands the fake never answers.
    pub silent: Vec<u16>,
    /// Ack returned for start-print.
    pub start_ack: i64,
    /// How long the post-upload check takes.
    pub check_delay: Duration,
    /// Answer HTTP with chunked transfer encoding.
    pub chunked_http: bool,
    /// How long the printer takes over each upload chunk once it has it
    /// (writing it to storage), before it answers.
    pub chunk_delay: Duration,
    /// Refuse upload chunks bigger than this (error -4), as a printer
    /// that takes only the documented 1 MiB might.
    pub max_chunk: Option<usize>,
    /// Drop the connection, unanswered, on these upload requests (counted
    /// from 1), as a lost Wi-Fi packet burst might.
    pub drop_requests: Vec<usize>,
    /// Take these upload requests (counted from 1) but lose the reply.
    pub lose_replies: Vec<usize>,
}

impl Default for FakeConfig {
    fn default() -> Self {
        Self {
            noise: false,
            corrupt_md5: false,
            silent: Vec::new(),
            start_ack: 0,
            check_delay: Duration::from_millis(200),
            chunked_http: false,
            chunk_delay: Duration::ZERO,
            max_chunk: None,
            drop_requests: Vec::new(),
            lose_replies: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Chunk {
    pub uuid: String,
    pub offset: u64,
    pub len: usize,
    pub total: u64,
    pub md5: String,
    pub check: String,
    pub filename: String,
    pub field_order: Vec<String>,
}

/// A video on the fake's storage. Its bytes are made from their offsets,
/// so a big one needs no memory.
#[derive(Debug, Clone, Default)]
pub struct FakeVideo {
    pub size: u64,
    /// A movie header (`mvhd`) giving this length in seconds, near the end.
    pub length_s: Option<f64>,
    /// Close the connection once, after sending this many bytes of a body.
    pub cut_after: Option<u64>,
}

impl FakeVideo {
    /// Where its movie header starts.
    fn mvhd_at(&self) -> u64 {
        self.size.saturating_sub(300)
    }

    fn mvhd(&self) -> Option<Vec<u8>> {
        let secs = self.length_s?;
        let mut b = b"\0\0\0\x6cmvhd\0\0\0\0".to_vec();
        b.extend_from_slice(&[0; 8]);
        b.extend_from_slice(&1000u32.to_be_bytes());
        b.extend_from_slice(&((secs * 1000.0).round() as u32).to_be_bytes());
        Some(b)
    }

    /// Its byte at `i`.
    pub fn byte_at(&self, i: u64) -> u8 {
        if let Some(h) = self.mvhd() {
            let at = self.mvhd_at();
            if i >= at && i < at + h.len() as u64 {
                return h[(i - at) as usize];
            }
        }
        video_byte(i)
    }
}

/// The pattern videos are made of.
pub fn video_byte(i: u64) -> u8 {
    ((i.wrapping_mul(31) ^ (i >> 9)) % 251) as u8
}

/// A print the test scripts: the `PrintInfo` a Saturn 4 Ultra reports.
#[derive(Debug, Clone, PartialEq)]
pub struct FakePrint {
    /// `PrintInfo.Status`: 1 homing, 2 lowering, 3 exposing, 4 lifting,
    /// 5 pausing, 6 paused, 7 stopping, 8 stopped, 9 complete.
    pub state: i64,
    pub layer: i64,
    pub total: i64,
    /// Milliseconds gone and in all.
    pub ticks: i64,
    pub total_ticks: i64,
    pub file: String,
    pub task: String,
}

impl FakePrint {
    fn active(&self) -> bool {
        !matches!(self.state, 0 | 7 | 8 | 9)
    }

    /// The history record a Saturn 4 Ultra keeps of it once it ended
    /// (`TaskStatus` 1 completed, 3 stopped), with its time-lapse video.
    fn record(&self, task_status: i64, video: bool) -> Value {
        let begin = 600_000;
        json!({
            "TaskId": self.task, "TaskName": format!("/media/mmcblk0p3/{}", self.file),
            "BeginTime": begin, "EndTime": begin + self.ticks / 1000, "TaskStatus": task_status,
            "AlreadyPrintLayer": self.layer, "MD5": "abc", "ErrorStatusReason": 0,
            "Thumbnail": format!("http://127.0.0.1:3030/media/mmcblk0p1/history_image/{}.bmp", self.task),
            "SliceInformation": {"total_layer_numbers": self.total, "print_time": self.total_ticks / 1000},
            "TimeLapseVideoStatus": if video { 1 } else { 0 },
            "TimeLapseVideoUrl": if video { format!("/media/mmcblk0p2/local_{begin}.mp4") } else { String::new() },
        })
    }
}

#[derive(Default)]
pub struct FakeState {
    pub machine: i64,
    pub files: Vec<(String, u64)>,
    pub stored: HashMap<String, Vec<u8>>,
    pub partial: HashMap<String, Vec<u8>>,
    pub chunks: Vec<Chunk>,
    /// Upload requests seen, answered or not.
    pub upload_requests: usize,
    pub commands: Vec<(u16, Value)>,
    pub camera_on: bool,
    pub pings: usize,
    pub pongs_from_client: usize,
    /// Answer nothing at all, as a printer that lost power without
    /// closing the connection.
    pub deaf: bool,
    /// Time-lapse videos its web server hands out, by path.
    pub videos: HashMap<String, FakeVideo>,
    /// Every GET to the web server: path and `Range` header.
    pub gets: Vec<(String, Option<String>)>,
    /// A print the test scripts, reported in every status; `None`: the
    /// fixed report (`benchy.goo` at layer 50 of 200).
    pub print: Option<FakePrint>,
    /// The time-lapse setting (`TimeLapseStatus`).
    pub time_lapse: bool,
    /// History records the scripted prints left, newest first, listed
    /// before the two built-in ones (`task-1`, `task-2`).
    pub history: Vec<Value>,
    /// How long Pause and Stop take on the fake before the print is
    /// paused or stopped (it reports pausing or stopping meanwhile).
    pub settle: Duration,
    clients: Vec<Arc<Mutex<TcpStream>>>,
}

pub struct FakePrinter {
    pub udp_port: u16,
    pub ws_port: u16,
    pub http_port: u16,
    pub state: Arc<Mutex<FakeState>>,
    stop: Arc<AtomicBool>,
}

impl Drop for FakePrinter {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        self.kick_clients();
    }
}

impl FakePrinter {
    pub fn start(config: FakeConfig) -> Self {
        let state = Arc::new(Mutex::new(FakeState {
            files: vec![
                ("/local/benchy.goo".into(), 1234),
                ("/local/old prints".into(), 0),
            ],
            ..FakeState::default()
        }));
        let stop = Arc::new(AtomicBool::new(false));
        let config = Arc::new(config);

        let udp = UdpSocket::bind("127.0.0.1:0").unwrap();
        let udp_port = udp.local_addr().unwrap().port();
        {
            let (stop, config) = (stop.clone(), config.clone());
            thread::spawn(move || udp_loop(udp, &stop, &config));
        }

        let ws = TcpListener::bind("127.0.0.1:0").unwrap();
        let ws_port = ws.local_addr().unwrap().port();
        {
            let (stop, state, config) = (stop.clone(), state.clone(), config.clone());
            thread::spawn(move || {
                accept_loop(ws, &stop, move |s| {
                    let (state, config) = (state.clone(), config.clone());
                    thread::spawn(move || ws_conn(s, &state, &config));
                })
            });
        }

        let http = TcpListener::bind("127.0.0.1:0").unwrap();
        let http_port = http.local_addr().unwrap().port();
        {
            let (stop, state, config) = (stop.clone(), state.clone(), config.clone());
            thread::spawn(move || {
                accept_loop(http, &stop, move |s| {
                    let (state, config) = (state.clone(), config.clone());
                    thread::spawn(move || http_conn(s, &state, &config));
                })
            });
        }

        Self {
            udp_port,
            ws_port,
            http_port,
            state,
            stop,
        }
    }

    pub fn options(&self) -> SdcpOptions {
        SdcpOptions {
            discovery_port: self.udp_port,
            ws_port: self.ws_port,
            http_port: self.http_port,
            connect_timeout: Duration::from_secs(2),
            request_timeout: Duration::from_secs(2),
            file_check_timeout: Duration::from_secs(10),
            ..SdcpOptions::default()
        }
    }

    pub fn ip(&self) -> std::net::IpAddr {
        "127.0.0.1".parse().unwrap()
    }

    /// Put a video on the fake's storage, at `path`.
    pub fn add_video(&self, path: &str, video: FakeVideo) {
        lock(&self.state).videos.insert(path.into(), video);
    }

    /// The `Range` headers of the GETs so far.
    pub fn ranges(&self) -> Vec<Option<String>> {
        lock(&self.state).gets.iter().map(|g| g.1.clone()).collect()
    }

    /// Drop every WebSocket connection.
    pub fn kick_clients(&self) {
        for c in lock(&self.state).clients.drain(..) {
            let _ = lock(&c).shutdown(Shutdown::Both);
        }
    }

    /// Start a scripted print of `file` (homing, layer 0 of `total`),
    /// as the printer's own screen would, and tell every client.
    pub fn start_scripted_print(&self, file: &str, task: &str, total: i64, total_ticks: i64) {
        {
            let mut s = lock(&self.state);
            s.machine = 1;
            s.print = Some(FakePrint {
                state: 1,
                layer: 0,
                total,
                ticks: 0,
                total_ticks,
                file: file.into(),
                task: task.into(),
            });
        }
        self.push_status();
    }

    /// Change the scripted print and tell every client.
    pub fn set_print(&self, change: impl FnOnce(&mut FakePrint)) {
        {
            let mut s = lock(&self.state);
            let p = s.print.as_mut().expect("a scripted print");
            change(p);
            s.machine = i64::from(p.active());
        }
        self.push_status();
    }

    /// The scripted print completes; its history record is kept, with
    /// a time-lapse video when the setting is on.
    pub fn finish_print(&self) {
        {
            let mut s = lock(&self.state);
            let video = s.time_lapse;
            let p = s.print.as_mut().expect("a scripted print");
            p.state = 9;
            p.layer = p.total;
            p.ticks = p.total_ticks;
            let record = p.record(1, video);
            s.machine = 0;
            s.history.insert(0, record);
        }
        self.push_status();
    }

    /// Send every client the status now (the printer pushes one on each
    /// change).
    pub fn push_status(&self) {
        push_all(&self.state);
    }

    pub fn commands(&self, which: u16) -> Vec<Value> {
        lock(&self.state)
            .commands
            .iter()
            .filter(|(c, _)| *c == which)
            .map(|(_, d)| d.clone())
            .collect()
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn accept_loop(listener: TcpListener, stop: &AtomicBool, mut on_conn: impl FnMut(TcpStream)) {
    listener.set_nonblocking(true).unwrap();
    while !stop.load(Ordering::SeqCst) {
        match listener.accept() {
            Ok((s, _)) => {
                s.set_nonblocking(false).unwrap();
                on_conn(s);
            }
            Err(_) => thread::sleep(Duration::from_millis(5)),
        }
    }
}

fn udp_loop(udp: UdpSocket, stop: &AtomicBool, config: &FakeConfig) {
    udp.set_read_timeout(Some(Duration::from_millis(50)))
        .unwrap();
    let mut buf = [0u8; 1500];
    while !stop.load(Ordering::SeqCst) {
        let Ok((n, from)) = udp.recv_from(&mut buf) else {
            continue;
        };
        if &buf[..n] != b"M99999" {
            continue;
        }
        if config.noise {
            udp.send_to(b"not json at all", from).unwrap();
            udp.send_to(br#"{"Id":"x","Data":{}}"#, from).unwrap();
        }
        let reply = json!({
            "Id": CONN_ID,
            "Data": {
                "Name": "Fake Saturn", "MachineName": "Saturn 4 Ultra", "BrandName": "ELEGOO",
                "MainboardIP": "127.0.0.1", "MainboardID": BOARD,
                "ProtocolVersion": "V3.0.0", "FirmwareVersion": "V9.9.9"
            }
        });
        udp.send_to(reply.to_string().as_bytes(), from).unwrap();
    }
}

// ---- WebSocket server ----

fn server_frame(opcode: u8, fin: bool, payload: &[u8]) -> Vec<u8> {
    let mut out = vec![if fin { 0x80 } else { 0 } | opcode];
    if payload.len() < 126 {
        out.push(payload.len() as u8);
    } else if payload.len() < 65536 {
        out.push(126);
        out.extend_from_slice(&(payload.len() as u16).to_be_bytes());
    } else {
        out.push(127);
        out.extend_from_slice(&(payload.len() as u64).to_be_bytes());
    }
    out.extend_from_slice(payload);
    out
}

/// Parse one masked client frame: (opcode, payload, bytes used).
fn client_frame(buf: &[u8]) -> Option<(u8, Vec<u8>, usize)> {
    if buf.len() < 2 {
        return None;
    }
    let opcode = buf[0] & 0x0F;
    assert!(buf[1] & 0x80 != 0, "client frames must be masked");
    let (len, mut pos) = match buf[1] & 0x7F {
        126 => (
            usize::from(u16::from_be_bytes([*buf.get(2)?, *buf.get(3)?])),
            4,
        ),
        127 => (
            u64::from_be_bytes(buf.get(2..10)?.try_into().unwrap()) as usize,
            10,
        ),
        n => (usize::from(n), 2),
    };
    let key: [u8; 4] = buf.get(pos..pos + 4)?.try_into().unwrap();
    pos += 4;
    let data = buf.get(pos..pos + len)?;
    let payload = data
        .iter()
        .enumerate()
        .map(|(i, b)| b ^ key[i % 4])
        .collect();
    Some((opcode, payload, pos + len))
}

fn send(conn: &Mutex<TcpStream>, bytes: &[u8]) {
    let _ = lock(conn).write_all(bytes);
}

fn send_json(conn: &Mutex<TcpStream>, v: &Value) {
    send(conn, &server_frame(1, true, v.to_string().as_bytes()));
}

fn status_push(s: &FakeState) -> Value {
    let machine = s.machine;
    let info = match &s.print {
        Some(p) => json!({"Status": p.state, "CurrentLayer": p.layer, "TotalLayer": p.total,
                          "CurrentTicks": p.ticks, "TotalTicks": p.total_ticks,
                          "Filename": p.file, "ErrorNumber": 0, "TaskId": p.task}),
        None => json!({"Status": if machine == 1 { 3 } else { 9 }, "CurrentLayer": 50,
                       "TotalLayer": 200, "CurrentTicks": 1000, "TotalTicks": 5000,
                       "Filename": "benchy.goo", "ErrorNumber": 0, "TaskId": "task-1"}),
    };
    json!({
        "Status": {
            "CurrentStatus": [machine], "PreviousStatus": 0, "PrintScreen": 0, "ReleaseFilm": 0,
            "TempOfUVLED": 31.5, "TimeLapseStatus": i64::from(s.time_lapse), "TempOfBox": 24,
            "TempTargetBox": 0, "FirmwareOnlyField": {"nested": true}, "PrintInfo": info
        },
        "MainboardID": BOARD, "TimeStamp": 1, "Topic": format!("sdcp/status/{BOARD}")
    })
}

/// Pause, Resume or Stop on a scripted print: Pause and Stop report
/// pausing or stopping first, then paused or stopped once `settle` has
/// passed; a stopped print is kept in the history.
fn control_print(state: &Arc<Mutex<FakeState>>, cmd_no: u16) {
    let (now, then) = match cmd_no {
        cmd::PAUSE => (5, Some(6)),
        cmd::RESUME => (3, None),
        _ => (7, Some(8)),
    };
    let settle = {
        let mut s = lock(state);
        let Some(p) = s.print.as_mut() else { return };
        p.state = now;
        s.settle
    };
    push_all(state);
    let Some(then) = then else { return };
    let state = state.clone();
    thread::spawn(move || {
        thread::sleep(settle);
        {
            let mut s = lock(&state);
            let video = s.time_lapse;
            let Some(p) = s.print.as_mut() else { return };
            p.state = then;
            if then == 8 {
                let record = p.record(3, video);
                s.machine = 0;
                s.history.insert(0, record);
            }
        }
        push_all(&state);
    });
}

/// Send every client the status now.
fn push_all(state: &Mutex<FakeState>) {
    let push = status_push(&lock(state));
    broadcast(state, &push);
}

fn broadcast(state: &Mutex<FakeState>, v: &Value) {
    let clients = lock(state).clients.clone();
    for c in clients {
        send_json(&c, v);
    }
}

fn ws_conn(stream: TcpStream, state: &Arc<Mutex<FakeState>>, config: &FakeConfig) {
    let mut stream = stream;
    let mut buf = Vec::new();
    let mut tmp = [0u8; 65536];
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
        let Ok(n) = stream.read(&mut tmp) else { return };
        if n == 0 {
            return;
        }
        buf.extend_from_slice(&tmp[..n]);
    }
    let head = String::from_utf8_lossy(&buf).into_owned();
    assert!(head.starts_with("GET /websocket HTTP/1.1\r\n"), "{head}");
    assert!(head.contains("Sec-WebSocket-Version: 13"));
    let key = head
        .lines()
        .find_map(|l| l.strip_prefix("Sec-WebSocket-Key: "))
        .expect("key")
        .trim()
        .to_string();
    let accept = base64(&sha1(
        format!("{key}258EAFA5-E914-47DA-95CA-C5AB0DC85B11").as_bytes(),
    ));
    // Listed before the reply, so a client that sees the upgrade is
    // already one `kick_clients` reaches.
    let conn = Arc::new(Mutex::new(stream.try_clone().unwrap()));
    lock(state).clients.push(conn.clone());
    stream
        .write_all(
            format!(
                "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n\r\n"
            )
            .as_bytes(),
        )
        .unwrap();
    buf.clear();
    stream
        .set_read_timeout(Some(Duration::from_millis(100)))
        .unwrap();
    loop {
        while let Some((opcode, payload, used)) = client_frame(&buf) {
            buf.drain(..used);
            match opcode {
                1 if lock(state).deaf => {}
                1 => {
                    let text = String::from_utf8(payload).unwrap();
                    if text == "ping" {
                        lock(state).pings += 1;
                        send(&conn, &server_frame(1, true, b"pong"));
                    } else {
                        handle_request(&text, &conn, state, config);
                    }
                }
                8 => {
                    send(&conn, &server_frame(8, true, &1000u16.to_be_bytes()));
                    return;
                }
                0xA => lock(state).pongs_from_client += 1,
                other => panic!("unexpected client opcode {other}"),
            }
        }
        match stream.read(&mut tmp) {
            Ok(0) => return,
            Ok(n) => buf.extend_from_slice(&tmp[..n]),
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) => {}
            Err(_) => return,
        }
    }
}

fn handle_request(
    text: &str,
    conn: &Mutex<TcpStream>,
    state: &Arc<Mutex<FakeState>>,
    config: &FakeConfig,
) {
    let msg: Value = serde_json::from_str(text).expect("client sends JSON");
    assert_eq!(msg["Topic"], format!("sdcp/request/{BOARD}"));
    assert_eq!(msg["Id"], CONN_ID);
    let data = &msg["Data"];
    assert_eq!(data["From"], 0);
    assert_eq!(data["MainboardID"], BOARD);
    let cmd_no = data["Cmd"].as_u64().unwrap() as u16;
    let rid = data["RequestID"].as_str().unwrap().to_string();
    let args = data["Data"].clone();
    lock(state).commands.push((cmd_no, args.clone()));
    if config.silent.contains(&cmd_no) {
        return;
    }
    if config.noise {
        send(conn, &server_frame(1, true, b"this is not json"));
        send(conn, &server_frame(2, true, b"\x00\xffbinary junk"));
        send(conn, &server_frame(9, true, b"are you there"));
        send_json(
            conn,
            &json!({"Topic": format!("sdcp/response/{BOARD}"),
                    "Data": {"Cmd": cmd_no, "RequestID": "not-yours", "Data": {"Ack": 3}}}),
        );
        send_json(
            conn,
            &json!({"Topic": "sdcp/mystery/x", "Data": {"Cmd": 9999}}),
        );
        send_json(
            conn,
            &json!({"Topic": format!("sdcp/notice/{BOARD}"), "Data": {"Data": {"Message": "hi"}}}),
        );
        // A fragmented unknown-id message: text + continuation + continuation.
        let frag = json!({"Topic": format!("sdcp/response/{BOARD}"),
                          "Data": {"RequestID": "fragmented", "Data": {"Ack": 0}}})
        .to_string();
        let (a, rest) = frag.as_bytes().split_at(10);
        let (b, c) = rest.split_at(10);
        send(conn, &server_frame(1, false, a));
        send(conn, &server_frame(0, false, b));
        send(conn, &server_frame(0, true, c));
    }
    let reply = |inner: Value| {
        send_json(
            conn,
            &json!({
                "Id": CONN_ID,
                "Data": {"Cmd": cmd_no, "Data": inner, "RequestID": rid,
                         "MainboardID": BOARD, "TimeStamp": 1},
                "Topic": format!("sdcp/response/{BOARD}"),
            }),
        )
    };
    match cmd_no {
        cmd::STATUS => {
            reply(json!({"Ack": 0}));
            let push = status_push(&lock(state));
            send_json(conn, &push);
        }
        cmd::ATTRIBUTES => {
            reply(json!({"Ack": 0}));
            send_json(
                conn,
                &json!({"Attributes": {
                    "Name": "Fake Saturn", "MachineName": "Saturn 4 Ultra", "BrandName": "ELEGOO",
                    "ProtocolVersion": "V3.0.0", "FirmwareVersion": "V9.9.9",
                    "Resolution": "11520x5120", "XYZsize": "218.88x122.88x220",
                    "MainboardIP": "127.0.0.1", "MainboardID": BOARD, "RemainingMemory": 123456789,
                    "CameraStatus": 1, "MaximumVideoStreamAllowed": 1,
                    "SupportFileType": ["goo", "ctb"], "Capabilities": ["FILE_TRANSFER", "PRINT_CONTROL"],
                    "SomethingNew": 5},
                    "MainboardID": BOARD, "TimeStamp": 1, "Topic": format!("sdcp/attributes/{BOARD}")}),
            );
        }
        cmd::START_PRINT => {
            reply(json!({"Ack": config.start_ack}));
            if config.start_ack == 0 {
                lock(state).machine = 1;
            }
        }
        cmd::PAUSE | cmd::RESUME | cmd::STOP => {
            reply(json!({"Ack": 0}));
            control_print(state, cmd_no);
        }
        cmd::STOP_FILE_TRANSFER => {
            let uuid = args["Uuid"].as_str().unwrap_or_default().to_string();
            let mut s = lock(state);
            s.partial.remove(&uuid);
            s.machine = 0;
            drop(s);
            reply(json!({"Ack": 0}));
        }
        cmd::FILE_LIST => {
            let files: Vec<Value> = lock(state)
                .files
                .iter()
                .map(|(name, size)| {
                    let folder = !name.contains('.');
                    json!({"name": name, "usedSize": size, "totalSize": 0, "storageType": 0,
                           "type": if folder { 0 } else { 1 }})
                })
                .collect();
            let mut files = files;
            // Like firmware V1.5.2 without a USB stick: empty placeholders.
            files.push(json!({"name": "", "type": 0}));
            reply(json!({"Ack": 0, "FileList": files}));
        }
        cmd::DELETE_FILES => {
            let mut missing = Vec::new();
            let mut s = lock(state);
            for f in args["FileList"].as_array().unwrap() {
                let f = f.as_str().unwrap();
                let before = s.files.len();
                s.files.retain(|(n, _)| n != f);
                if s.files.len() == before {
                    missing.push(f.to_string());
                }
            }
            drop(s);
            if missing.is_empty() {
                reply(json!({"Ack": 0}));
            } else {
                reply(json!({"Ack": 1, "ErrData": missing}));
            }
        }
        cmd::HISTORY => {
            let mut ids: Vec<Value> = lock(state)
                .history
                .iter()
                .map(|r| r["TaskId"].clone())
                .collect();
            ids.extend([json!("task-1"), json!("task-2")]);
            reply(json!({"Ack": 0, "HistoryData": ids}));
        }
        cmd::HISTORY_DETAILS => {
            let list: Vec<Value> = args["Id"]
                .as_array()
                .unwrap()
                .iter()
                .map(|id| {
                    if let Some(r) = lock(state).history.iter().find(|r| r["TaskId"] == *id) {
                        return r.clone();
                    }
                    json!({"TaskId": id, "TaskName": format!("/media/mmcblk0p3/{}.goo", id.as_str().unwrap()),
                           "BeginTime": 1700000000, "EndTime": "1700003600", "TaskStatus": 1,
                           "AlreadyPrintLayer": 200, "MD5": "abc", "Thumbnail": "",
                           "SliceInformation": {}, "ErrorStatusReason": 0, "Extra": [1, 2]})
                })
                .collect();
            reply(json!({"Ack": 0, "HistoryDetailList": list}));
        }
        cmd::VIDEO_STREAM => {
            let on = args["Enable"] == 1;
            lock(state).camera_on = on;
            reply(if on {
                json!({"Ack": 0, "VideoUrl": "rtsp://127.0.0.1:554/video"})
            } else {
                json!({"Ack": 0})
            });
        }
        _ => reply(json!({"Ack": 0})),
    }
}

// ---- HTTP upload endpoint ----

fn http_conn(mut stream: TcpStream, state: &Arc<Mutex<FakeState>>, config: &FakeConfig) {
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let mut buf = Vec::new();
    let mut tmp = [0u8; 65536];
    let head_end = loop {
        if let Some(p) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break p;
        }
        match stream.read(&mut tmp) {
            Ok(0) | Err(_) => return,
            Ok(n) => buf.extend_from_slice(&tmp[..n]),
        }
    };
    let head = String::from_utf8_lossy(&buf[..head_end]).into_owned();
    let header = |name: &str| {
        head.lines().find_map(|l| {
            let (k, v) = l.split_once(':')?;
            k.eq_ignore_ascii_case(name).then(|| v.trim().to_string())
        })
    };
    if head.starts_with("GET ") {
        return serve_video(stream, &head, header("range"), state);
    }
    let len: usize = header("content-length")
        .unwrap_or_default()
        .parse()
        .unwrap_or(0);
    while buf.len() < head_end + 4 + len {
        match stream.read(&mut tmp) {
            Ok(0) | Err(_) => return,
            Ok(n) => buf.extend_from_slice(&tmp[..n]),
        }
    }
    let body = &buf[head_end + 4..head_end + 4 + len];
    assert!(
        head.starts_with("POST /uploadFile/upload HTTP/1.1"),
        "{head}"
    );
    let boundary = header("content-type")
        .and_then(|ct| ct.split("boundary=").nth(1).map(String::from))
        .expect("boundary");
    let parts = parse_multipart(body, &boundary);
    let field = |n: &str| {
        parts
            .iter()
            .find(|p| p.0 == n)
            .map(|p| String::from_utf8_lossy(&p.2).into_owned())
            .unwrap_or_default()
    };
    let file = parts.iter().find(|p| p.0 == "File").expect("File part");
    let chunk = Chunk {
        uuid: field("Uuid"),
        offset: field("Offset").parse().unwrap(),
        len: file.2.len(),
        total: field("TotalSize").parse().unwrap(),
        md5: field("S-File-MD5"),
        check: field("Check"),
        filename: file.1.clone(),
        field_order: parts.iter().map(|p| p.0.clone()).collect(),
    };
    let mut s = lock(state);
    s.upload_requests += 1;
    if config.drop_requests.contains(&s.upload_requests) {
        drop(s);
        let _ = stream.shutdown(Shutdown::Both);
        return;
    }
    s.chunks.push(chunk.clone());
    let have = s.partial.get(&chunk.uuid).map_or(0, Vec::len) as u64;
    let too_big = config.max_chunk.is_some_and(|m| chunk.len > m);
    let reply = if too_big {
        json!({"success": false, "code": "111111",
               "messages": [{"field": "common_field", "message": -4}], "data": {}})
    } else if have != chunk.offset {
        json!({"success": false, "code": "111111",
               "messages": [{"field": "common_field", "message": -2}], "data": {}})
    } else {
        s.machine = 2;
        let data = s.partial.entry(chunk.uuid.clone()).or_default();
        data.extend_from_slice(&file.2);
        if data.len() as u64 == chunk.total {
            let data = s.partial.remove(&chunk.uuid).unwrap();
            let (state, config, chunk) = (state.clone(), config.clone(), chunk.clone());
            thread::spawn(move || finish_upload(&state, &config, &chunk, data));
        }
        json!({"success": true, "code": "000000", "messages": null, "data": {}})
    };
    let lose = config.lose_replies.contains(&s.upload_requests);
    drop(s);
    thread::sleep(config.chunk_delay);
    if lose {
        let _ = stream.shutdown(Shutdown::Both);
        return;
    }
    let body = reply.to_string();
    let response = if config.chunked_http {
        let (a, b) = body.split_at(body.len() / 2);
        format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n{:x}\r\n{a}\r\n{:x}\r\n{b}\r\n0\r\n\r\n",
            a.len(),
            b.len()
        )
    } else {
        format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
    };
    let _ = stream.write_all(response.as_bytes());
}

/// Hand out a video as the Saturn 4 Ultra's web server does (firmware
/// V1.5.2): `bytes=N-` and `bytes=N-M` honoured, a suffix range
/// (`bytes=-N`) answered with the whole file labelled 206, past the end
/// 416.
fn serve_video(
    mut stream: TcpStream,
    head: &str,
    range: Option<String>,
    state: &Arc<Mutex<FakeState>>,
) {
    let path = head.split(' ').nth(1).unwrap_or_default().to_string();
    let video = {
        let mut s = lock(state);
        s.gets.push((path.clone(), range.clone()));
        let v = s.videos.get(&path).cloned();
        if let Some(v) = s.videos.get_mut(&path) {
            v.cut_after = None;
        }
        v
    };
    let Some(v) = video else {
        let _ =
            stream.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 10\r\n\r\nNot Found\n");
        return;
    };
    let size = v.size;
    let asked = range
        .as_deref()
        .and_then(|r| r.strip_prefix("bytes="))
        .and_then(|r| r.split_once('-'));
    let (status, from, to) = match asked {
        None => (200, 0, size.saturating_sub(1)),
        Some(("", _)) => (206, 0, size.saturating_sub(1)),
        Some((a, b)) => {
            let a: u64 = a.parse().unwrap();
            if a >= size {
                let _ = stream.write_all(
                    format!(
                        "HTTP/1.1 416 Requested Range Not Satisfiable\r\nContent-Length: 0\r\nContent-Range: bytes */{size}\r\n\r\n"
                    )
                    .as_bytes(),
                );
                return;
            }
            let b = b.parse().map_or(size - 1, |b: u64| b.min(size - 1));
            (206, a, b)
        }
    };
    let len = to + 1 - from;
    let mut out = format!(
        "HTTP/1.1 {status} {}\r\nContent-Type: video/mp4\r\nEtag: \"315532800.{size}\"\r\nContent-Length: {len}\r\n",
        if status == 200 {
            "OK"
        } else {
            "Partial Content"
        }
    );
    if status == 206 {
        out.push_str(&format!("Content-Range: bytes {from}-{to}/{size}\r\n"));
    }
    out.push_str("\r\n");
    if stream.write_all(out.as_bytes()).is_err() {
        return;
    }
    let mut sent = 0u64;
    let mut buf = vec![0u8; 64 * 1024];
    while sent < len {
        let mut n = buf.len().min((len - sent) as usize);
        if let Some(cut) = v.cut_after {
            if sent >= cut {
                let _ = stream.shutdown(Shutdown::Both);
                return;
            }
            n = n.min((cut - sent) as usize);
        }
        for (k, b) in buf[..n].iter_mut().enumerate() {
            *b = v.byte_at(from + sent + k as u64);
        }
        if stream.write_all(&buf[..n]).is_err() {
            return;
        }
        sent += n as u64;
    }
}

fn finish_upload(state: &Mutex<FakeState>, config: &FakeConfig, chunk: &Chunk, data: Vec<u8>) {
    lock(state).machine = 8;
    push_all(state);
    thread::sleep(config.check_delay);
    let ok = !config.corrupt_md5 && hex(&md5(&data)) == chunk.md5;
    let mut s = lock(state);
    s.machine = 0;
    if ok {
        let name = format!("/local//{}", chunk.filename); // as firmware V1.5.2 lists it
        s.files.retain(|(n, _)| *n != name);
        s.files.push((name, data.len() as u64));
        s.stored.insert(chunk.filename.clone(), data);
    }
    drop(s);
    if !ok {
        broadcast(
            state,
            &json!({"Topic": format!("sdcp/error/{BOARD}"), "Data": {"Data": {"ErrorCode": "1"}}}),
        );
    }
    push_all(state);
}

/// Returns (name, filename, data) per part.
fn parse_multipart(body: &[u8], boundary: &str) -> Vec<(String, String, Vec<u8>)> {
    let delim = format!("--{boundary}");
    let d = delim.as_bytes();
    let mut positions = Vec::new();
    let mut i = 0;
    while i + d.len() <= body.len() {
        if &body[i..i + d.len()] == d {
            positions.push(i);
            i += d.len();
        } else {
            i += 1;
        }
    }
    let mut parts = Vec::new();
    for w in positions.windows(2) {
        let part = &body[w[0] + d.len() + 2..w[1] - 2]; // skip CRLF after delimiter and before next
        let split = part.windows(4).position(|x| x == b"\r\n\r\n").unwrap();
        let headers = String::from_utf8_lossy(&part[..split]).into_owned();
        let get = |key: &str| {
            headers
                .split(';')
                .find_map(|s| s.trim().strip_prefix(&format!("{key}=\"")))
                .map(|s| {
                    s.trim_end_matches('"')
                        .split('"')
                        .next()
                        .unwrap()
                        .to_string()
                })
                .unwrap_or_default()
        };
        parts.push((get("name"), get("filename"), part[split + 4..].to_vec()));
    }
    assert!(body.ends_with(format!("--{boundary}--\r\n").as_bytes()));
    parts
}
