//! Minimal blocking HTTP/1.1 client: one request per connection
//! (`Connection: close`), a hard deadline over the whole exchange, and
//! `Content-Length`, chunked or read-to-close bodies.

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::time::{Duration, Instant};

use crate::error::{Error, Result};

/// How far a transfer has got, and whether to stop it: `report` hears the
/// share sent, 0.0 to 1.0; once `cancel` is set the transfer stops at its
/// next step with [`Error::Cancelled`].
pub struct Progress<'a> {
    report: &'a dyn Fn(f64),
    cancel: Option<&'a std::sync::atomic::AtomicBool>,
}

impl<'a> Progress<'a> {
    pub fn new(report: &'a dyn Fn(f64), cancel: &'a std::sync::atomic::AtomicBool) -> Self {
        Self {
            report,
            cancel: Some(cancel),
        }
    }

    /// Reports only; cannot be stopped.
    pub fn report(report: &'a dyn Fn(f64)) -> Self {
        Self {
            report,
            cancel: None,
        }
    }

    /// Neither reports nor stops.
    pub fn none() -> Progress<'static> {
        Progress {
            report: &|_| {},
            cancel: None,
        }
    }

    /// Report `share`, or stop if cancelled.
    pub fn at(&self, share: f64) -> Result<()> {
        if self
            .cancel
            .is_some_and(|c| c.load(std::sync::atomic::Ordering::SeqCst))
        {
            return Err(Error::Cancelled);
        }
        (self.report)(share);
        Ok(())
    }
}

/// Largest response body we accept. Printer replies are small JSON documents.
const MAX_RESPONSE: usize = 16 * 1024 * 1024;

/// A received HTTP response.
#[derive(Debug, Clone)]
pub struct Response {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Response {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    pub fn is_success(&self) -> bool {
        (200..300).contains(&self.status)
    }

    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }

    pub fn json(&self) -> Result<serde_json::Value> {
        serde_json::from_slice(&self.body)
            .map_err(|e| Error::Protocol(format!("HTTP body is not JSON ({e}): {}", self.text())))
    }
}

/// An HTTP request to send.
pub struct Request<'a> {
    pub method: &'a str,
    pub path: &'a str,
    pub headers: Vec<(&'a str, String)>,
    /// Content type, and the body as pieces sent one after another (so a
    /// large file part needs no copy into one buffer).
    pub body: Option<(String, Vec<&'a [u8]>)>,
}

impl<'a> Request<'a> {
    pub fn get(path: &'a str) -> Self {
        Self {
            method: "GET",
            path,
            headers: Vec::new(),
            body: None,
        }
    }

    pub fn post(path: &'a str, content_type: String, body: &'a [u8]) -> Self {
        Self::post_parts(path, content_type, vec![body])
    }

    /// A POST whose body is `parts`, one after another.
    pub fn post_parts(path: &'a str, content_type: String, parts: Vec<&'a [u8]>) -> Self {
        Self {
            method: "POST",
            path,
            headers: Vec::new(),
            body: Some((content_type, parts)),
        }
    }

    fn body_len(&self) -> usize {
        self.body
            .as_ref()
            .map_or(0, |(_, parts)| parts.iter().map(|p| p.len()).sum())
    }
}

/// Where one request's time went.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Timing {
    /// Opening the connection.
    pub connect: Duration,
    /// Handing the request to the network, until the last byte is written.
    pub send: Duration,
    /// From the last byte written to the whole reply: the far end's own
    /// time plus the bytes still on their way.
    pub wait: Duration,
}

impl std::ops::AddAssign for Timing {
    fn add_assign(&mut self, o: Self) {
        self.connect += o.connect;
        self.send += o.send;
        self.wait += o.wait;
    }
}

/// Send `req` to `addr` and read the whole response, all within `timeout`.
pub fn send(addr: SocketAddr, req: &Request<'_>, timeout: Duration) -> Result<Response> {
    send_with_progress(addr, req, timeout, &Progress::none())
}

/// [`send`], calling `progress` with the share of the body sent so far
/// (0.0 to 1.0) as it goes out.
pub fn send_with_progress(
    addr: SocketAddr,
    req: &Request<'_>,
    timeout: Duration,
    progress: &Progress<'_>,
) -> Result<Response> {
    send_timed(addr, req, timeout, progress).map(|(r, _)| r)
}

/// [`send_with_progress`], also saying where the time went.
pub fn send_timed(
    addr: SocketAddr,
    req: &Request<'_>,
    timeout: Duration,
    progress: &Progress<'_>,
) -> Result<(Response, Timing)> {
    let start = Instant::now();
    let deadline = start + timeout;
    let mut stream = TcpStream::connect_timeout(&addr, timeout)?;
    stream.set_nodelay(true).ok();
    let connected = Instant::now();

    let mut head = format!(
        "{} {} HTTP/1.1\r\nHost: {}\r\nConnection: close\r\nAccept: */*\r\nUser-Agent: OffGridSlicer\r\n",
        req.method, req.path, addr
    );
    for (k, v) in &req.headers {
        head.push_str(&format!("{k}: {v}\r\n"));
    }
    if let Some((content_type, _)) = &req.body {
        head.push_str(&format!(
            "Content-Type: {content_type}\r\nContent-Length: {}\r\n",
            req.body_len()
        ));
    }
    head.push_str("\r\n");
    write_all(&mut stream, head.as_bytes(), deadline)?;
    if let Some((_, parts)) = &req.body {
        // In slices, so progress moves smoothly on large uploads.
        let total = req.body_len().max(1) as f64;
        let mut sent = 0;
        for slice in parts.iter().flat_map(|p| p.chunks(256 * 1024)) {
            write_all(&mut stream, slice, deadline)?;
            sent += slice.len();
            progress.at(sent as f64 / total)?;
        }
    }
    stream.flush()?;
    let written = Instant::now();
    let timing = |done: Instant| Timing {
        connect: connected - start,
        send: written - connected,
        wait: done - written,
    };

    let mut raw = Vec::with_capacity(4096);
    let mut buf = [0u8; 16 * 1024];
    loop {
        if let Some(response) = parse_response(&raw, false)? {
            return Ok((response, timing(Instant::now())));
        }
        set_read_deadline(&stream, deadline)?;
        match stream.read(&mut buf) {
            Ok(0) => {
                return parse_response(&raw, true)?
                    .map(|r| (r, timing(Instant::now())))
                    .ok_or_else(|| Error::Protocol("connection closed mid-response".into()));
            }
            Ok(n) => {
                raw.extend_from_slice(&buf[..n]);
                if raw.len() > MAX_RESPONSE {
                    return Err(Error::Protocol("HTTP response too large".into()));
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return Err(timeout_or(e, "waiting for HTTP response")),
        }
    }
}

fn timeout_or(e: std::io::Error, what: &str) -> Error {
    match e.kind() {
        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut => {
            Error::Timeout(what.to_string())
        }
        _ => Error::Io(e),
    }
}

fn remaining(deadline: Instant) -> Result<Duration> {
    let left = deadline.saturating_duration_since(Instant::now());
    if left.is_zero() {
        Err(Error::Timeout("HTTP request".into()))
    } else {
        Ok(left)
    }
}

fn set_read_deadline(stream: &TcpStream, deadline: Instant) -> Result<()> {
    stream.set_read_timeout(Some(remaining(deadline)?))?;
    Ok(())
}

fn write_all(stream: &mut TcpStream, mut data: &[u8], deadline: Instant) -> Result<()> {
    while !data.is_empty() {
        stream.set_write_timeout(Some(remaining(deadline)?))?;
        match stream.write(data) {
            Ok(0) => return Err(Error::Disconnected),
            Ok(n) => data = &data[n..],
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return Err(timeout_or(e, "sending HTTP request")),
        }
    }
    Ok(())
}

/// Parse a response from `raw`. Returns `Ok(None)` while more bytes are
/// needed; `closed` says the peer has closed, so a body without a length is
/// complete.
pub(crate) fn parse_response(raw: &[u8], closed: bool) -> Result<Option<Response>> {
    let Some(head_end) = find(raw, b"\r\n\r\n") else {
        if raw.len() > 64 * 1024 {
            return Err(Error::Protocol("HTTP header too large".into()));
        }
        return Ok(None);
    };
    let head = std::str::from_utf8(&raw[..head_end])
        .map_err(|_| Error::Protocol("HTTP header is not UTF-8".into()))?;
    let mut lines = head.split("\r\n");
    let status_line = lines.next().unwrap_or_default();
    let mut parts = status_line.splitn(3, ' ');
    let version = parts.next().unwrap_or_default();
    if !version.starts_with("HTTP/1.") {
        return Err(Error::Protocol(format!("bad status line {status_line:?}")));
    }
    let status: u16 = parts
        .next()
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| Error::Protocol(format!("bad status line {status_line:?}")))?;
    let headers: Vec<(String, String)> = lines
        .filter_map(|l| l.split_once(':'))
        .map(|(k, v)| (k.trim().to_string(), v.trim().to_string()))
        .collect();
    let header = |name: &str| {
        headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    };
    let body = &raw[head_end + 4..];
    let chunked =
        header("transfer-encoding").is_some_and(|v| v.to_ascii_lowercase().contains("chunked"));
    let body = if chunked {
        match decode_chunked(body)? {
            Some(b) => b,
            None if closed => return Err(Error::Protocol("truncated chunked body".into())),
            None => return Ok(None),
        }
    } else if let Some(len) = header("content-length") {
        let len: usize = len
            .parse()
            .map_err(|_| Error::Protocol(format!("bad Content-Length {len:?}")))?;
        if len > MAX_RESPONSE {
            return Err(Error::Protocol("HTTP response too large".into()));
        }
        if body.len() < len {
            if closed {
                return Err(Error::Protocol("truncated HTTP body".into()));
            }
            return Ok(None);
        }
        body[..len].to_vec()
    } else if status == 204 || status == 304 || (100..200).contains(&status) {
        Vec::new()
    } else if closed {
        body.to_vec()
    } else {
        return Ok(None);
    };
    Ok(Some(Response {
        status,
        headers,
        body,
    }))
}

/// Decode a chunked body; `Ok(None)` if incomplete.
fn decode_chunked(mut data: &[u8]) -> Result<Option<Vec<u8>>> {
    let mut out = Vec::new();
    loop {
        let Some(line_end) = find(data, b"\r\n") else {
            return Ok(None);
        };
        let line = std::str::from_utf8(&data[..line_end])
            .map_err(|_| Error::Protocol("bad chunk header".into()))?;
        let size_text = line.split(';').next().unwrap_or_default().trim();
        let size = usize::from_str_radix(size_text, 16)
            .map_err(|_| Error::Protocol(format!("bad chunk size {size_text:?}")))?;
        data = &data[line_end + 2..];
        if size == 0 {
            return Ok(Some(out));
        }
        if size > MAX_RESPONSE || out.len() + size > MAX_RESPONSE {
            return Err(Error::Protocol("HTTP response too large".into()));
        }
        if data.len() < size + 2 {
            return Ok(None);
        }
        out.extend_from_slice(&data[..size]);
        data = &data[size + 2..];
    }
}

pub(crate) fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

/// Builder for a `multipart/form-data` body.
pub struct Multipart {
    boundary: String,
    body: Vec<u8>,
}

impl Multipart {
    pub fn new() -> Result<Self> {
        let mut r = [0u8; 12];
        crate::random::fill(&mut r)?;
        Ok(Self {
            boundary: format!("----OffGridSlicer{}", rs_core::hash::hex(&r)),
            body: Vec::new(),
        })
    }

    pub fn text(&mut self, name: &str, value: &str) {
        self.body.extend_from_slice(
            format!(
                "--{}\r\nContent-Disposition: form-data; name=\"{}\"\r\n\r\n{}\r\n",
                self.boundary,
                escape(name),
                value
            )
            .as_bytes(),
        );
    }

    pub fn file(&mut self, name: &str, filename: &str, data: &[u8]) {
        self.body.extend_from_slice(
            format!(
                "--{}\r\nContent-Disposition: form-data; name=\"{}\"; filename=\"{}\"\r\nContent-Type: application/octet-stream\r\n\r\n",
                self.boundary,
                escape(name),
                escape(filename)
            )
            .as_bytes(),
        );
        self.body.extend_from_slice(data);
        self.body.extend_from_slice(b"\r\n");
    }

    /// End the form with a file part whose bytes the caller sends itself,
    /// between the two returned pieces: `(content_type, before, after)`.
    /// The body is `before`, the file's bytes, then `after`.
    pub fn finish_around_file(mut self, name: &str, filename: &str) -> (String, Vec<u8>, Vec<u8>) {
        self.file(name, filename, &[]);
        // `file` ended the part with CRLF: that CRLF goes after the bytes.
        self.body.truncate(self.body.len() - 2);
        let after = format!("\r\n--{}--\r\n", self.boundary).into_bytes();
        (
            format!("multipart/form-data; boundary={}", self.boundary),
            self.body,
            after,
        )
    }

    /// Returns `(content_type, body)`.
    pub fn finish(mut self) -> (String, Vec<u8>) {
        self.body
            .extend_from_slice(format!("--{}--\r\n", self.boundary).as_bytes());
        (
            format!("multipart/form-data; boundary={}", self.boundary),
            self.body,
        )
    }
}

fn escape(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('"', "%22")
        .replace(['\r', '\n'], " ")
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_cancelled_transfer_stops_at_its_next_step() {
        use std::cell::Cell;
        use std::sync::atomic::{AtomicBool, Ordering};
        let heard = Cell::new(0.0);
        let cancel = AtomicBool::new(false);
        let report = |f| heard.set(f);
        let p = Progress::new(&report, &cancel);
        p.at(0.25).unwrap();
        assert_eq!(heard.get(), 0.25);
        cancel.store(true, Ordering::SeqCst);
        assert!(matches!(p.at(0.5), Err(Error::Cancelled)));
        assert_eq!(heard.get(), 0.25);
        Progress::none().at(1.0).unwrap();
    }

    use super::*;

    #[test]
    fn parses_content_length_body() {
        let raw = b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\nX-A: b\r\n\r\nhello extra";
        let r = parse_response(raw, false).unwrap().unwrap();
        assert_eq!(r.status, 200);
        assert_eq!(r.body, b"hello");
        assert_eq!(r.header("x-a"), Some("b"));
        assert!(
            parse_response(b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nhel", false)
                .unwrap()
                .is_none()
        );
        assert!(parse_response(b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nhel", true).is_err());
    }

    #[test]
    fn parses_chunked_body() {
        let raw = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n4\r\nWiki\r\n5;x=y\r\npedia\r\n0\r\n\r\n";
        let r = parse_response(raw, false).unwrap().unwrap();
        assert_eq!(r.body, b"Wikipedia");
        let partial = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n4\r\nWi";
        assert!(parse_response(partial, false).unwrap().is_none());
    }

    #[test]
    fn body_until_close() {
        let raw = b"HTTP/1.0 200 OK\r\n\r\n{\"a\":1}";
        assert!(parse_response(raw, false).unwrap().is_none());
        let r = parse_response(raw, true).unwrap().unwrap();
        assert_eq!(r.json().unwrap()["a"], 1);
    }

    #[test]
    fn rejects_garbage() {
        assert!(parse_response(b"SSH-2.0-x\r\n\r\n", false).is_err());
    }

    #[test]
    fn multipart_layout() {
        let mut m = Multipart::new().unwrap();
        m.text("Check", "1");
        m.file("File", "a.goo", b"\x00\x01");
        let (ct, body) = m.finish();
        let boundary = ct.split("boundary=").nth(1).unwrap();
        let text = String::from_utf8_lossy(&body);
        assert!(text.starts_with(&format!("--{boundary}\r\n")));
        assert!(text.contains("name=\"Check\"\r\n\r\n1\r\n"));
        assert!(text.contains("name=\"File\"; filename=\"a.goo\""));
        assert!(text.ends_with(&format!("--{boundary}--\r\n")));
    }

    /// A file sent around the form is byte for byte the form with it inside.
    #[test]
    fn file_around_the_form_matches_the_whole_form() {
        let mut a = Multipart::new().unwrap();
        let mut b = Multipart {
            boundary: a.boundary.clone(),
            body: Vec::new(),
        };
        a.text("Offset", "0");
        a.file("File", "a.goo", b"\x00\x01\x02");
        let (ct_a, whole) = a.finish();
        b.text("Offset", "0");
        let (ct_b, before, after) = b.finish_around_file("File", "a.goo");
        assert_eq!(ct_a, ct_b);
        assert_eq!([&before[..], b"\x00\x01\x02", &after[..]].concat(), whole);
    }
}
