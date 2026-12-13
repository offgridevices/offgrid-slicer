//! SDCP V1.0.0, the older ELEGOO Wi-Fi link (Saturn 3 Ultra, Mars 4 Ultra
//! …): put a print file on the printer. **Prints are never started here**:
//! the start-print command (128) is never sent.
//!
//! In V1 the printer is the MQTT *client* and fetches the file itself. For
//! the length of one transfer [`upload`] runs, each on a port the system
//! picks:
//!
//! - a minimal MQTT 3.1.1 broker for the one printer (CONNECT, SUBSCRIBE,
//!   PUBLISH at QoS 0 and 1, PINGREQ, DISCONNECT), and
//! - an HTTP server that hands out that one file (GET and HEAD only).
//!
//! Only the printer's own address may connect to either, and both close
//! when the transfer ends. The exchange:
//!
//! 1. UDP `M66666 <broker port>` to the printer's port 3000; the printer
//!    connects with its mainboard ID as the client ID.
//! 2. Cmd 256 on `/sdcp/request/<mainboard ID>`: file name, MD5, size and
//!    `http://${ipaddr}:<port>/<name>` (the printer fills in the address it
//!    reached the broker on), no compression, clean cache, check the file.
//!    The printer answers on `/sdcp/response/<id>` with an `Ack`.
//! 3. The printer downloads the file and reports on `/sdcp/status/<id>`:
//!    `FileTransferInfo.Status` 0 downloading, 1 checking, 2 done, 3 download
//!    error, 4 check error, 5 cancelled.
//! 4. Cmd 64 ends the session.

use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, Shutdown, SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::error::{Error, Result};
use crate::http::Progress;
use rs_core::hash::{hex, md5};

/// Commands.
pub const START_FILE_TRANSFER: u16 = 256;
pub const DISCONNECT: u16 = 64;

/// How long the printer has to connect back.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
/// How long to wait after the printer connects before sending.
const SETTLE: Duration = Duration::from_millis(500);
/// How long the printer has to answer a command.
const ANSWER_TIMEOUT: Duration = Duration::from_secs(10);
/// How often idle loops look at their stop flag.
const POLL: Duration = Duration::from_millis(50);
/// Largest MQTT packet taken from the printer.
const MAX_PACKET: usize = 1 << 20;
/// Largest HTTP request head taken from the printer.
const MAX_HEAD: usize = 8 * 1024;

/// What an `Ack` to Cmd 256 means.
fn transfer_ack(ack: i64) -> Option<&'static str> {
    Some(match ack {
        1 => "the printer is busy",
        2 => "the printer does not read this file format",
        3 => "not enough space on the printer",
        4 => "the printer could not find the file's MD5",
        5 => "no transfer is under way",
        6 => "the printer is checking a file",
        _ => return None,
    })
}

/// Put `bytes` on the printer whose SDCP port is `addr` (its port 3000) as
/// `name`. `mainboard_id` and `id` come from its discovery reply.
/// `progress` hears the share sent, 0.0 to 1.0; `timeout` bounds the
/// whole transfer.
pub fn upload(
    addr: SocketAddr,
    mainboard_id: &str,
    id: &str,
    name: &str,
    bytes: &[u8],
    progress: &Progress<'_>,
    timeout: Duration,
) -> Result<()> {
    if bytes.is_empty() {
        return Err(Error::InvalidInput(
            "refusing to upload an empty file".into(),
        ));
    }
    let local: IpAddr = if addr.ip().is_loopback() {
        Ipv4Addr::LOCALHOST.into()
    } else {
        Ipv4Addr::UNSPECIFIED.into()
    };
    let broker = TcpListener::bind((local, 0))?;
    let files = TcpListener::bind((local, 0))?;
    let udp = UdpSocket::bind((local, 0))?;
    udp.send_to(
        format!("M66666 {}", broker.local_addr()?.port()).as_bytes(),
        addr,
    )?;
    let stream = accept_from(&broker, addr.ip(), CONNECT_TIMEOUT, &AtomicBool::new(false))?
        .ok_or_else(|| {
            Error::Timeout(
                "the printer did not connect back; check that this Mac lets the app accept \
                 incoming connections"
                    .into(),
            )
        })?;
    drop(broker);
    let session = Session::start(stream, mainboard_id)?;
    let path = format!("/{}", encode(name));
    let url = format!("http://${{ipaddr}}:{}{path}", files.local_addr()?.port());
    let stop = AtomicBool::new(false);
    let sent = AtomicUsize::new(0);
    let deadline = Instant::now() + timeout;
    let result = std::thread::scope(|s| {
        s.spawn(|| serve_file(&files, addr.ip(), &path, bytes, &sent, &stop));
        std::thread::sleep(SETTLE);
        let r = (|| {
            session.publish(
                id,
                mainboard_id,
                START_FILE_TRANSFER,
                json!({
                    "Filename": name,
                    "MD5": hex(&md5(bytes)),
                    "FileSize": bytes.len(),
                    "URL": url,
                    "Compress": 0,
                    "CleanCache": 1,
                    "Check": 1,
                }),
            )?;
            session.follow_transfer(bytes.len(), &sent, progress, deadline)
        })();
        // End the session either way.
        let _ = session.publish(id, mainboard_id, DISCONNECT, Value::Null);
        stop.store(true, Ordering::Relaxed);
        r
    });
    session.close();
    result
}

/// Wait for a connection from `from` until `timeout` or `stop`; others are
/// closed at once.
fn accept_from(
    listener: &TcpListener,
    from: IpAddr,
    timeout: Duration,
    stop: &AtomicBool,
) -> Result<Option<TcpStream>> {
    listener.set_nonblocking(true)?;
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline && !stop.load(Ordering::Relaxed) {
        match listener.accept() {
            Ok((s, peer)) if peer.ip() == from => {
                s.set_nonblocking(false)?;
                return Ok(Some(s));
            }
            Ok((s, _)) => drop(s),
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => std::thread::sleep(POLL),
            Err(e) => return Err(e.into()),
        }
    }
    Ok(None)
}

// ------------------------------------------------------------------ MQTT

/// The printer's MQTT connection: a reader thread answers SUBSCRIBE,
/// PINGREQ and QoS 1 PUBLISH and passes each published message on.
struct Session {
    writer: Arc<Mutex<TcpStream>>,
    messages: Receiver<(String, Value)>,
    reader: Option<std::thread::JoinHandle<()>>,
}

impl Session {
    /// Take the printer's CONNECT (its client ID must be `mainboard_id`)
    /// and accept it.
    fn start(mut stream: TcpStream, mainboard_id: &str) -> Result<Self> {
        stream.set_read_timeout(Some(ANSWER_TIMEOUT))?;
        let (kind, body) = read_packet(&mut stream)?;
        if kind >> 4 != 1 {
            return Err(Error::Protocol(format!(
                "expected MQTT CONNECT, got packet type {}",
                kind >> 4
            )));
        }
        let client = connect_client_id(&body)?;
        if !mainboard_id.is_empty() && client != mainboard_id {
            // Return code 2: identifier rejected.
            let _ = stream.write_all(&[0x20, 2, 0, 2]);
            return Err(Error::Protocol(format!(
                "a client named {client:?} connected, not the printer {mainboard_id:?}"
            )));
        }
        stream.write_all(&[0x20, 2, 0, 0])?;
        stream.set_read_timeout(Some(POLL * 4))?;
        let writer = Arc::new(Mutex::new(stream.try_clone()?));
        let (tx, messages) = mpsc::channel();
        let w = Arc::clone(&writer);
        let reader = std::thread::spawn(move || read_loop(stream, &w, &tx));
        Ok(Self {
            writer,
            messages,
            reader: Some(reader),
        })
    }

    /// Send command `cmd` to the printer.
    fn publish(&self, id: &str, mainboard_id: &str, cmd: u16, data: Value) -> Result<()> {
        let mut rid = [0u8; 8];
        crate::random::fill(&mut rid)?;
        let ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis());
        let payload = json!({
            "Id": id,
            "Data": {
                "Cmd": cmd,
                "Data": data,
                "RequestID": hex(&rid),
                "MainboardID": mainboard_id,
                "TimeStamp": ms,
                "From": 0,
            }
        });
        let packet = publish_packet(
            &format!("/sdcp/request/{mainboard_id}"),
            payload.to_string().as_bytes(),
        );
        let mut w = self.writer.lock().map_err(|_| Error::Disconnected)?;
        w.write_all(&packet)?;
        Ok(())
    }

    /// Wait for the printer to take the transfer, fetch the whole file and
    /// report it done.
    fn follow_transfer(
        &self,
        size: usize,
        sent: &AtomicUsize,
        progress: &Progress<'_>,
        deadline: Instant,
    ) -> Result<()> {
        let answer_by = Instant::now() + ANSWER_TIMEOUT;
        let mut accepted = false;
        loop {
            let now = Instant::now();
            let limit = if accepted {
                deadline
            } else {
                answer_by.min(deadline)
            };
            if now >= limit {
                return Err(Error::Timeout(if accepted {
                    "the printer did not finish fetching the file".into()
                } else {
                    "the printer did not answer the transfer request".into()
                }));
            }
            progress.at(sent.load(Ordering::Relaxed) as f64 / size as f64)?;
            let (topic, msg) = match self.messages.recv_timeout(POLL * 4) {
                Ok(m) => m,
                Err(RecvTimeoutError::Timeout) => continue,
                Err(RecvTimeoutError::Disconnected) => return Err(Error::Disconnected),
            };
            let data = &msg["Data"];
            if topic.contains("/sdcp/response/")
                && data["Cmd"].as_u64() == Some(u64::from(START_FILE_TRANSFER))
            {
                let ack = data["Data"]["Ack"].as_i64().unwrap_or(-1);
                if ack != 0 {
                    return Err(Error::Rejected {
                        cmd: START_FILE_TRANSFER,
                        ack,
                        meaning: transfer_ack(ack),
                    });
                }
                accepted = true;
            } else if topic.contains("/sdcp/status/") {
                let info = &data["Status"]["FileTransferInfo"];
                // A "done" only counts once the whole file went out, so a
                // report about an earlier transfer is not taken for this one.
                match info["Status"].as_i64() {
                    Some(2) if sent.load(Ordering::Relaxed) >= size => {
                        progress.at(1.0)?;
                        return Ok(());
                    }
                    Some(3) => {
                        return Err(Error::Upload(
                            "the printer could not download the file".into(),
                        ));
                    }
                    Some(4) => {
                        return Err(Error::FileCheck {
                            code: None,
                            detail: "the printer's check of the file failed".into(),
                        });
                    }
                    Some(5) => return Err(Error::Cancelled),
                    _ => {}
                }
            }
        }
    }

    fn close(mut self) {
        if let Ok(w) = self.writer.lock() {
            let _ = w.shutdown(Shutdown::Both);
        }
        if let Some(r) = self.reader.take() {
            let _ = r.join();
        }
    }
}

/// Read packets until the printer disconnects or the socket closes.
fn read_loop(mut stream: TcpStream, writer: &Mutex<TcpStream>, tx: &Sender<(String, Value)>) {
    let reply = |b: &[u8]| {
        writer
            .lock()
            .map(|mut w| w.write_all(b).is_ok())
            .unwrap_or(false)
    };
    loop {
        let (kind, body) = match read_packet(&mut stream) {
            Ok(p) => p,
            Err(Error::Timeout(_)) => continue,
            Err(_) => return,
        };
        let ok = match kind >> 4 {
            // PUBLISH
            3 => {
                let qos = (kind >> 1) & 3;
                let Some((topic, rest)) = mqtt_string(&body) else {
                    return;
                };
                let (id, payload) = match qos {
                    0 => (None, rest),
                    1 if rest.len() >= 2 => (Some([rest[0], rest[1]]), &rest[2..]),
                    // QoS 2 is not taken.
                    _ => return,
                };
                if let Ok(v) = serde_json::from_slice(payload) {
                    let _ = tx.send((topic, v));
                }
                id.is_none_or(|[a, b]| reply(&[0x40, 2, a, b]))
            }
            // SUBSCRIBE: every topic granted at QoS 0.
            8 if body.len() >= 2 => {
                let mut granted = 0;
                let mut rest = &body[2..];
                while let Some((_, after)) = mqtt_string(rest) {
                    granted += 1;
                    rest = after.get(1..).unwrap_or_default();
                }
                let mut ack = vec![0x90];
                put_length(&mut ack, 2 + granted);
                ack.extend_from_slice(&body[..2]);
                ack.resize(ack.len() + granted, 0);
                reply(&ack)
            }
            // PINGREQ
            12 => reply(&[0xD0, 0]),
            // DISCONNECT
            14 => return,
            _ => true,
        };
        if !ok {
            return;
        }
    }
}

/// One packet: its first byte and its body. A read timeout before the
/// first byte is [`Error::Timeout`]; one in the middle is an error.
fn read_packet(s: &mut TcpStream) -> Result<(u8, Vec<u8>)> {
    let mut first = [0u8; 1];
    match s.read(&mut first) {
        Ok(0) => return Err(Error::Disconnected),
        Ok(_) => {}
        Err(e)
            if matches!(
                e.kind(),
                std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
            ) =>
        {
            return Err(Error::Timeout("MQTT packet".into()));
        }
        Err(e) => return Err(e.into()),
    }
    s.set_read_timeout(Some(ANSWER_TIMEOUT))?;
    let mut len = 0usize;
    for shift in [0, 7, 14, 21] {
        let mut b = [0u8; 1];
        s.read_exact(&mut b)?;
        len |= usize::from(b[0] & 0x7F) << shift;
        if b[0] & 0x80 == 0 {
            break;
        }
        if shift == 21 {
            return Err(Error::Protocol("MQTT length longer than 4 bytes".into()));
        }
    }
    if len > MAX_PACKET {
        return Err(Error::Protocol(format!("MQTT packet of {len} bytes")));
    }
    let mut body = vec![0u8; len];
    s.read_exact(&mut body)?;
    s.set_read_timeout(Some(POLL * 4))?;
    Ok((first[0], body))
}

/// The client ID in a CONNECT body.
fn connect_client_id(body: &[u8]) -> Result<String> {
    let bad = || Error::Protocol("malformed MQTT CONNECT".into());
    let (_protocol, rest) = mqtt_string(body).ok_or_else(bad)?;
    // Level, flags, keep-alive.
    let rest = rest.get(4..).ok_or_else(bad)?;
    let (client, _) = mqtt_string(rest).ok_or_else(bad)?;
    Ok(client)
}

/// A length-prefixed MQTT string and what follows it.
fn mqtt_string(b: &[u8]) -> Option<(String, &[u8])> {
    let len = usize::from(u16::from_be_bytes([*b.first()?, *b.get(1)?]));
    let s = b.get(2..2 + len)?;
    Some((String::from_utf8_lossy(s).into_owned(), &b[2 + len..]))
}

fn put_length(out: &mut Vec<u8>, mut n: usize) {
    loop {
        let b = (n & 0x7F) as u8;
        n >>= 7;
        if n == 0 {
            out.push(b);
            return;
        }
        out.push(b | 0x80);
    }
}

/// A QoS 0 PUBLISH of `payload` on `topic`.
fn publish_packet(topic: &str, payload: &[u8]) -> Vec<u8> {
    let mut p = vec![0x30];
    put_length(&mut p, 2 + topic.len() + payload.len());
    p.extend_from_slice(&(topic.len() as u16).to_be_bytes());
    p.extend_from_slice(topic.as_bytes());
    p.extend_from_slice(payload);
    p
}

// ------------------------------------------------------------------ HTTP

/// Hand `bytes` out at `path` to `from` until `stop`; count what went out
/// in `sent`.
fn serve_file(
    listener: &TcpListener,
    from: IpAddr,
    path: &str,
    bytes: &[u8],
    sent: &AtomicUsize,
    stop: &AtomicBool,
) {
    while !stop.load(Ordering::Relaxed) {
        match accept_from(listener, from, POLL * 4, stop) {
            Ok(Some(s)) => {
                let _ = answer(s, path, bytes, sent, stop);
            }
            Ok(None) => {}
            Err(_) => return,
        }
    }
}

/// Answer one request on `s`, then close it.
fn answer(
    mut s: TcpStream,
    path: &str,
    bytes: &[u8],
    sent: &AtomicUsize,
    stop: &AtomicBool,
) -> Result<()> {
    s.set_read_timeout(Some(ANSWER_TIMEOUT))?;
    s.set_write_timeout(Some(ANSWER_TIMEOUT))?;
    let mut head = Vec::new();
    let mut b = [0u8; 1024];
    while crate::http::find(&head, b"\r\n\r\n").is_none() {
        let n = s.read(&mut b)?;
        if n == 0 || head.len() > MAX_HEAD {
            return Ok(());
        }
        head.extend_from_slice(&b[..n]);
    }
    let line = String::from_utf8_lossy(&head);
    let mut words = line.split_whitespace();
    let (method, target) = (words.next().unwrap_or(""), words.next().unwrap_or(""));
    let status = match (method, decode(target) == decode(path)) {
        ("GET" | "HEAD", true) => "200 OK",
        ("GET" | "HEAD", false) => "404 Not Found",
        _ => "400 Bad Request",
    };
    let len = if status.starts_with("200") {
        bytes.len()
    } else {
        0
    };
    s.write_all(
        format!(
            "HTTP/1.1 {status}\r\nContent-Type: application/octet-stream\r\n\
             Content-Length: {len}\r\nConnection: close\r\n\r\n"
        )
        .as_bytes(),
    )?;
    if method == "GET" && len > 0 {
        let mut done = 0;
        for chunk in bytes.chunks(32 * 1024) {
            if stop.load(Ordering::Relaxed) {
                return Ok(());
            }
            s.write_all(chunk)?;
            done += chunk.len();
            sent.fetch_max(done, Ordering::Relaxed);
        }
    }
    s.flush()?;
    let _ = s.shutdown(Shutdown::Write);
    Ok(())
}

/// A URL path with its `%XX` escapes undone.
fn decode(path: &str) -> Vec<u8> {
    let b = path.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = b
            .get(i + 1..i + 3)
            .and_then(|h| std::str::from_utf8(h).ok());
        match (b[i], hex.and_then(|h| u8::from_str_radix(h, 16).ok())) {
            (b'%', Some(v)) => {
                out.push(v);
                i += 3;
            }
            (c, _) => {
                out.push(c);
                i += 1;
            }
        }
    }
    out
}

/// `name` as a URL path segment.
fn encode(name: &str) -> String {
    name.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const T: Duration = Duration::from_secs(10);

    /// The next packet, however long the broker takes.
    fn next(s: &mut TcpStream) -> (u8, Vec<u8>) {
        loop {
            match read_packet(s) {
                Ok(p) => return p,
                Err(Error::Timeout(_)) => {}
                Err(e) => panic!("{e}"),
            }
        }
    }

    fn read_publish(s: &mut TcpStream) -> (String, Value) {
        loop {
            let (kind, body) = next(s);
            if kind >> 4 == 3 {
                let (topic, payload) = mqtt_string(&body).unwrap();
                return (topic, serde_json::from_slice(payload).unwrap());
            }
        }
    }

    fn connect_packet(client: &str) -> Vec<u8> {
        let mut body = vec![0, 4];
        body.extend_from_slice(b"MQTT");
        body.extend_from_slice(&[4, 2, 0, 60]);
        body.extend_from_slice(&(client.len() as u16).to_be_bytes());
        body.extend_from_slice(client.as_bytes());
        let mut p = vec![0x10];
        put_length(&mut p, body.len());
        p.extend(body);
        p
    }

    /// A stand-in V1 printer: connects back when asked, takes the transfer,
    /// downloads the file over HTTP and reports it done. Hands back every
    /// command it was sent and the bytes it downloaded.
    fn printer(udp: UdpSocket, ack: i64) -> std::thread::JoinHandle<(Vec<Value>, Vec<u8>)> {
        std::thread::spawn(move || {
            let mut buf = [0u8; 64];
            udp.set_read_timeout(Some(T)).unwrap();
            // Answer "who are you" until asked to connect.
            let port: u16 = loop {
                let (n, from) = udp.recv_from(&mut buf).unwrap();
                let ask = std::str::from_utf8(&buf[..n]).unwrap().to_string();
                if ask == "M99999" {
                    let reply = json!({"Id": "id9", "Data": {"Attributes": {
                        "Name": "Bench Mars", "MachineName": "Mars 4 Ultra",
                        "MainboardID": "mb1", "ProtocolVersion": "V1.0.0"}}});
                    udp.send_to(reply.to_string().as_bytes(), from).unwrap();
                    continue;
                }
                break ask.strip_prefix("M66666 ").unwrap().parse().unwrap();
            };
            let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
            s.set_read_timeout(Some(T)).unwrap();
            s.write_all(&connect_packet("mb1")).unwrap();
            assert_eq!(next(&mut s), (0x20, vec![0, 0]), "CONNACK");
            // SUBSCRIBE /sdcp/request/mb1, packet 7, QoS 0.
            let topic = b"/sdcp/request/mb1";
            let mut sub = vec![0x82];
            put_length(&mut sub, 2 + 2 + topic.len() + 1);
            sub.extend_from_slice(&[0, 7, 0, topic.len() as u8]);
            sub.extend_from_slice(topic);
            sub.push(0);
            s.write_all(&sub).unwrap();
            assert_eq!(next(&mut s), (0x90, vec![0, 7, 0]), "SUBACK");
            s.write_all(&[0xC0, 0]).unwrap();
            assert_eq!(next(&mut s), (0xD0, vec![]), "PINGRESP");

            let mut commands = Vec::new();
            let (topic, start) = read_publish(&mut s);
            assert_eq!(topic, "/sdcp/request/mb1");
            commands.push(start.clone());
            let respond = |s: &mut TcpStream, topic: &str, v: Value| {
                s.write_all(&publish_packet(topic, v.to_string().as_bytes()))
                    .unwrap();
            };
            respond(
                &mut s,
                "/sdcp/response/mb1",
                json!({"Data": {"Cmd": 256, "Data": {"Ack": ack}}}),
            );
            let mut got = Vec::new();
            if ack == 0 {
                // An old "done" before the download must not end it.
                respond(
                    &mut s,
                    "/sdcp/status/mb1",
                    json!({"Data": {"Status": {"FileTransferInfo": {"Status": 2}}}}),
                );
                let url = start["Data"]["Data"]["URL"].as_str().unwrap();
                let rest = url.strip_prefix("http://${ipaddr}:").unwrap();
                let (port, path) = rest.split_once('/').unwrap();
                let mut h =
                    TcpStream::connect(("127.0.0.1", port.parse::<u16>().unwrap())).unwrap();
                write!(h, "GET /{path} HTTP/1.1\r\nHost: x\r\n\r\n").unwrap();
                h.read_to_end(&mut got).unwrap();
                let body = crate::http::find(&got, b"\r\n\r\n").unwrap() + 4;
                assert!(got.starts_with(b"HTTP/1.1 200 OK"));
                got.drain(..body);
                respond(
                    &mut s,
                    "/sdcp/status/mb1",
                    json!({"Data": {"Status": {"FileTransferInfo": {"Status": 2}}}}),
                );
            }
            let (_, end) = read_publish(&mut s);
            commands.push(end);
            (commands, got)
        })
    }

    #[test]
    fn the_printer_fetches_the_file_and_no_print_is_started() {
        let udp = UdpSocket::bind("127.0.0.1:0").unwrap();
        let addr = udp.local_addr().unwrap();
        let stand_in = printer(udp, 0);
        let file = b"GOO file bytes".repeat(5000);
        let last = Mutex::new(0.0);
        upload(
            addr,
            "mb1",
            "id9",
            "my part.goo",
            &file,
            &Progress::report(&|f| *last.lock().unwrap() = f),
            T,
        )
        .unwrap();
        assert_eq!(*last.lock().unwrap(), 1.0);
        let (commands, got) = stand_in.join().unwrap();
        assert_eq!(got, file);
        let start = &commands[0];
        assert_eq!(start["Id"], "id9");
        let d = &start["Data"];
        assert_eq!(
            (d["Cmd"].as_u64(), d["MainboardID"].as_str()),
            (Some(256), Some("mb1"))
        );
        assert_eq!(d["Data"]["Filename"], "my part.goo");
        assert_eq!(d["Data"]["MD5"], hex(&md5(&file)));
        assert_eq!(d["Data"]["FileSize"], file.len());
        assert!(
            d["Data"]["URL"]
                .as_str()
                .unwrap()
                .ends_with("/my%20part.goo")
        );
        assert_eq!(d["RequestID"].as_str().unwrap().len(), 16);
        assert_eq!(commands[1]["Data"]["Cmd"], 64, "the session ends");
        assert!(commands.iter().all(|c| c["Data"]["Cmd"] != 128));
    }

    #[test]
    fn older_elegoo_printers_are_checked_and_sent_to_as_a_make() {
        use crate::others::{Brand, check, upload};
        let udp = UdpSocket::bind("127.0.0.1:0").unwrap();
        let addr = udp.local_addr().unwrap();
        let stand_in = printer(udp, 0);
        assert_eq!(check(Brand::ElegooV1, addr, "", T).unwrap(), "Bench Mars");
        upload(
            Brand::ElegooV1,
            addr,
            "",
            "a.goo",
            b"GOO",
            &Progress::none(),
            T,
        )
        .unwrap();
        let (commands, got) = stand_in.join().unwrap();
        assert_eq!(got, b"GOO");
        assert_eq!(
            commands[0]["Id"], "id9",
            "the ids come from the printer's answer"
        );
        assert_eq!(commands[0]["Data"]["MainboardID"], "mb1");
    }

    #[test]
    fn a_newer_elegoo_printer_is_pointed_to_its_own_link() {
        let udp = UdpSocket::bind("127.0.0.1:0").unwrap();
        let addr = udp.local_addr().unwrap();
        let stand_in = std::thread::spawn(move || {
            let mut buf = [0u8; 64];
            let (_, from) = udp.recv_from(&mut buf).unwrap();
            let reply =
                json!({"Id": "x", "Data": {"MainboardID": "mb3", "ProtocolVersion": "V3.0.0"}});
            udp.send_to(reply.to_string().as_bytes(), from).unwrap();
        });
        let e = crate::others::check(crate::others::Brand::ElegooV1, addr, "", T).unwrap_err();
        assert!(
            e.to_string()
                .starts_with("this Elegoo printer uses the newer Wi-Fi link"),
            "{e}"
        );
        stand_in.join().unwrap();
    }

    #[test]
    fn a_refused_transfer_says_why() {
        let udp = UdpSocket::bind("127.0.0.1:0").unwrap();
        let addr = udp.local_addr().unwrap();
        let stand_in = printer(udp, 3);
        let e = upload(addr, "mb1", "id9", "a.goo", b"x", &Progress::none(), T).unwrap_err();
        assert!(e.to_string().contains("not enough space"), "{e}");
        let (commands, _) = stand_in.join().unwrap();
        assert_eq!(commands[1]["Data"]["Cmd"], 64);
    }

    #[test]
    fn only_the_file_is_served() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let (stop, sent) = (AtomicBool::new(false), AtomicUsize::new(0));
        std::thread::scope(|s| {
            s.spawn(|| {
                serve_file(
                    &listener,
                    Ipv4Addr::LOCALHOST.into(),
                    "/a.goo",
                    b"abc",
                    &sent,
                    &stop,
                )
            });
            let ask = |req: &str| {
                let mut h = TcpStream::connect(("127.0.0.1", port)).unwrap();
                h.write_all(req.as_bytes()).unwrap();
                let mut out = String::new();
                h.read_to_string(&mut out).unwrap();
                out
            };
            assert!(ask("GET /../etc/passwd HTTP/1.1\r\n\r\n").starts_with("HTTP/1.1 404"));
            assert!(ask("POST /a.goo HTTP/1.1\r\n\r\n").starts_with("HTTP/1.1 400"));
            let head = ask("HEAD /a.goo HTTP/1.1\r\n\r\n");
            assert!(head.contains("Content-Length: 3") && !head.ends_with("abc"));
            assert!(ask("GET /a.goo HTTP/1.1\r\n\r\n").ends_with("\r\n\r\nabc"));
            assert!(ask("GET /a%2Egoo HTTP/1.1\r\n\r\n").starts_with("HTTP/1.1 200"));
            stop.store(true, Ordering::Relaxed);
        });
        assert_eq!(sent.load(Ordering::Relaxed), 3);
        assert_eq!(encode("a b/é.goo"), "a%20b%2F%C3%A9.goo");
        assert_eq!(decode(&encode("a b/é.goo")), "a b/é.goo".as_bytes());
    }
}
