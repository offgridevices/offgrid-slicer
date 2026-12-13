//! A small RTSP 1.0 client (RFC 2326) for one H.264 video stream, with RTP
//! and RTCP interleaved on the RTSP TCP connection (§10.12): one socket, no
//! firewall or NAT trouble, no UDP port bookkeeping.
//!
//! `OPTIONS` → `DESCRIBE` → `SETUP` (`RTP/AVP/TCP;interleaved=0-1`) →
//! `PLAY`, then `GET_PARAMETER` (or `OPTIONS`) as keepalive, `TEARDOWN` on
//! close.

use std::io::{self, Read, Write};
use std::net::{IpAddr, SocketAddr, TcpStream, ToSocketAddrs, UdpSocket};
use std::time::{Duration, Instant};

use crate::error::{Error, Result};
use crate::sdp::{self, H264Track};

const USER_AGENT: &str = "OffGridSlicer/0.1";
/// Largest RTSP header block or body we accept.
const MAX_MESSAGE: usize = 256 * 1024;
/// How long one socket read may block before the caller gets control back.
const POLL: Duration = Duration::from_millis(200);

/// `rtsp://[user:pass@]host[:port]/path`, split for connecting.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RtspUrl {
    pub host: String,
    pub port: u16,
    /// The URL without credentials, as sent in request lines.
    pub url: String,
}

pub fn parse_url(url: &str) -> Result<RtspUrl> {
    let bad = || Error::Protocol(format!("{url:?} is not an rtsp:// URL"));
    let scheme_end = url.find("://").ok_or_else(bad)?;
    if !url[..scheme_end].eq_ignore_ascii_case("rtsp") {
        return Err(bad());
    }
    let rest = &url[scheme_end + 3..];
    let (authority, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
    let hostport = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    let (host, port) = if let Some(v6) = hostport.strip_prefix('[') {
        let (h, tail) = v6.split_once(']').ok_or_else(bad)?;
        (h, tail.strip_prefix(':'))
    } else {
        match hostport.rsplit_once(':') {
            Some((h, p)) => (h, Some(p)),
            None => (hostport, None),
        }
    };
    if host.is_empty() {
        return Err(bad());
    }
    let port = match port {
        Some(p) => p.parse().map_err(|_| bad())?,
        None => 554,
    };
    Ok(RtspUrl {
        host: host.to_string(),
        port,
        url: format!("rtsp://{hostport}{path}"),
    })
}

/// Resolve a media `a=control` against the base URL (RFC 2326 §C.1.1).
pub fn resolve_control(base: &str, control: Option<&str>) -> String {
    match control {
        None | Some("" | "*") => base.to_string(),
        Some(c) if c.contains("://") => c.to_string(),
        Some(c) if base.ends_with('/') => format!("{base}{c}"),
        Some(c) => format!("{base}/{c}"),
    }
}

/// An RTSP response.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Response {
    pub status: u16,
    pub reason: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Response {
    /// First header with this name (case-insensitive).
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    pub fn cseq(&self) -> Option<u32> {
        self.header("CSeq")?.trim().parse().ok()
    }
}

/// One item read from the connection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Item {
    /// `$` channel, then `len` payload bytes at `start` of the parsed buffer.
    Interleaved {
        channel: u8,
        start: usize,
        len: usize,
    },
    Response(Response),
    /// A request from the server, or a stray byte: nothing to act on.
    Skip,
}

/// Parse the next item at the start of `buf`. `Ok(None)` means more bytes
/// are needed; otherwise returns the item and how many bytes it used.
pub fn parse_item(buf: &[u8]) -> Result<Option<(Item, usize)>> {
    let Some(&first) = buf.first() else {
        return Ok(None);
    };
    if first == b'$' {
        if buf.len() < 4 {
            return Ok(None);
        }
        let len = usize::from(u16::from_be_bytes([buf[2], buf[3]]));
        if buf.len() < 4 + len {
            return Ok(None);
        }
        let item = Item::Interleaved {
            channel: buf[1],
            start: 4,
            len,
        };
        return Ok(Some((item, 4 + len)));
    }
    if !first.is_ascii_alphabetic() {
        return Ok(Some((Item::Skip, 1)));
    }
    let Some(head_end) = find_head_end(buf) else {
        if buf.len() > MAX_MESSAGE {
            return Err(Error::Protocol("RTSP header block too large".into()));
        }
        return Ok(None);
    };
    let head = String::from_utf8_lossy(&buf[..head_end.0]);
    let mut lines = head.lines();
    let start_line = lines.next().unwrap_or_default().trim();
    let mut headers: Vec<(String, String)> = Vec::new();
    for line in lines {
        if line.starts_with([' ', '\t']) {
            if let Some((_, v)) = headers.last_mut() {
                v.push(' ');
                v.push_str(line.trim());
            }
        } else if let Some((k, v)) = line.split_once(':') {
            headers.push((k.trim().to_string(), v.trim().to_string()));
        }
    }
    let content_length = headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("Content-Length"))
        .map(|(_, v)| {
            v.parse::<usize>()
                .map_err(|_| Error::Protocol(format!("bad Content-Length {v:?}")))
        })
        .transpose()?
        .unwrap_or(0);
    if content_length > MAX_MESSAGE {
        return Err(Error::Protocol(format!(
            "RTSP body of {content_length} bytes is too large"
        )));
    }
    let total = head_end.1 + content_length;
    if buf.len() < total {
        return Ok(None);
    }
    let Some(status_line) = start_line.strip_prefix("RTSP/") else {
        // A request from the server (e.g. ANNOUNCE); we do not act on them.
        return Ok(Some((Item::Skip, total)));
    };
    let mut parts = status_line.splitn(3, ' ');
    let _version = parts.next();
    let status = parts
        .next()
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| Error::Protocol(format!("bad RTSP status line {start_line:?}")))?;
    let reason = parts.next().unwrap_or_default().to_string();
    let body = buf[head_end.1..total].to_vec();
    Ok(Some((
        Item::Response(Response {
            status,
            reason,
            headers,
            body,
        }),
        total,
    )))
}

/// `(end of headers, start of body)`: after `\r\n\r\n`, or `\n\n`.
fn find_head_end(buf: &[u8]) -> Option<(usize, usize)> {
    let limit = buf.len().min(MAX_MESSAGE);
    (0..limit).find_map(|i| {
        if buf[i..].starts_with(b"\r\n\r\n") {
            Some((i, i + 4))
        } else if buf[i..].starts_with(b"\n\n") {
            Some((i, i + 2))
        } else {
            None
        }
    })
}

/// `Session: 12345678;timeout=60` → `("12345678", Some(60 s))`.
pub fn parse_session(value: &str) -> (String, Option<Duration>) {
    let mut parts = value.split(';');
    let id = parts.next().unwrap_or_default().trim().to_string();
    let timeout = parts.find_map(|p| {
        let (k, v) = p.split_once('=')?;
        k.trim()
            .eq_ignore_ascii_case("timeout")
            .then(|| v.trim().parse().ok().map(Duration::from_secs))?
    });
    (id, timeout)
}

/// `interleaved=a-b` from a `Transport` header.
pub fn parse_interleaved(transport: &str) -> Option<(u8, u8)> {
    transport.split(';').find_map(|p| {
        let v = p.trim().strip_prefix("interleaved=")?;
        let (a, b) = v.split_once('-').unwrap_or((v, ""));
        let a: u8 = a.trim().parse().ok()?;
        Some((a, b.trim().parse().unwrap_or(a.wrapping_add(1))))
    })
}

/// `server_port=a-b` from a `Transport` header.
pub fn parse_server_ports(transport: &str) -> Option<(u16, u16)> {
    transport.split(';').find_map(|p| {
        let v = p.trim().strip_prefix("server_port=")?;
        let (a, b) = v.split_once('-').unwrap_or((v, ""));
        let a: u16 = a.trim().parse().ok()?;
        Some((a, b.trim().parse().unwrap_or(a.wrapping_add(1))))
    })
}

/// Bind an even UDP port for RTP and the next one for RTCP.
fn bind_udp_pair(local: IpAddr) -> Result<(UdpSocket, UdpSocket)> {
    for _ in 0..64 {
        let rtp = UdpSocket::bind((local, 0))?;
        let port = rtp.local_addr()?.port();
        if port % 2 == 0
            && port < u16::MAX
            && let Ok(rtcp) = UdpSocket::bind((local, port + 1))
        {
            return Ok((rtp, rtcp));
        }
    }
    Err(Error::Protocol("no free pair of UDP ports".into()))
}

/// Send one small packet from each socket to the camera's ports, so
/// stateful firewalls on this computer let the stream in (as ffmpeg does):
/// an RTP header with no payload, and an empty RTCP receiver report.
fn punch(
    rtp: &UdpSocket,
    server_rtp: Option<SocketAddr>,
    rtcp: &UdpSocket,
    server_rtcp: Option<SocketAddr>,
) {
    if let Some(to) = server_rtp {
        let _ = rtp.send_to(&[0x80, 0, 0, 0, 0, 0, 0, 0, b'R', b'S', b'L', b'C'], to);
    }
    if let Some(to) = server_rtcp {
        let _ = rtcp.send_to(&EMPTY_RECEIVER_REPORT, to);
    }
}

/// RTCP receiver report with no report blocks (RFC 3550 §6.4.2), from
/// SSRC "RSLC".
pub const EMPTY_RECEIVER_REPORT: [u8; 8] = [0x80, 201, 0, 1, b'R', b'S', b'L', b'C'];

fn is_timeout(e: &io::Error) -> bool {
    matches!(
        e.kind(),
        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
    )
}

/// Something received after `PLAY`.
#[derive(Debug, PartialEq, Eq)]
pub enum Packet<'a> {
    Rtp(&'a [u8]),
    Rtcp(&'a [u8]),
    /// Nothing arrived within the poll interval.
    Idle,
}

/// The socket plus a receive buffer that frames `$` packets and responses.
struct Wire {
    stream: TcpStream,
    buf: Vec<u8>,
    start: usize,
    end: usize,
}

enum Incoming {
    Data {
        channel: u8,
        start: usize,
        len: usize,
    },
    Response(Response),
    Idle,
}

impl Wire {
    fn next(&mut self) -> Result<Incoming> {
        loop {
            match parse_item(&self.buf[self.start..self.end])? {
                Some((
                    Item::Interleaved {
                        channel,
                        start,
                        len,
                    },
                    used,
                )) => {
                    let start = self.start + start;
                    self.start += used;
                    return Ok(Incoming::Data {
                        channel,
                        start,
                        len,
                    });
                }
                Some((Item::Response(r), used)) => {
                    self.start += used;
                    return Ok(Incoming::Response(r));
                }
                Some((Item::Skip, used)) => {
                    self.start += used;
                    continue;
                }
                None => {}
            }
            // Need more bytes: make room at the end, then read.
            if self.start == self.end {
                self.start = 0;
                self.end = 0;
            } else if self.end == self.buf.len() && self.start > 0 {
                self.buf.copy_within(self.start..self.end, 0);
                self.end -= self.start;
                self.start = 0;
            }
            if self.end == self.buf.len() {
                if self.buf.len() >= 2 * MAX_MESSAGE {
                    return Err(Error::Protocol("RTSP message too large".into()));
                }
                self.buf.resize(self.buf.len() * 2, 0);
            }
            match self.stream.read(&mut self.buf[self.end..]) {
                Ok(0) => return Err(Error::Disconnected),
                Ok(n) => self.end += n,
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                    ) =>
                {
                    return Ok(Incoming::Idle);
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(e) => return Err(e.into()),
            }
        }
    }
}

/// How RTP reaches us.
enum Transport {
    /// `$`-framed on the RTSP connection.
    Interleaved { rtp: u8, rtcp: u8 },
    /// Separate sockets; only packets from the camera's address are used.
    Udp {
        rtp: UdpSocket,
        rtcp: UdpSocket,
        server: IpAddr,
        server_rtp: Option<SocketAddr>,
        server_rtcp: Option<SocketAddr>,
        buf: Vec<u8>,
    },
}

/// The transport a session ended up with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransportKind {
    TcpInterleaved,
    /// RTP on this local UDP port, RTCP on the next.
    Udp {
        client_port: u16,
    },
}

/// A playing RTSP session.
pub struct RtspSession {
    wire: Wire,
    cseq: u32,
    session: Option<String>,
    /// URL that `PLAY`, keepalives and `TEARDOWN` address.
    control: String,
    keepalive_method: &'static str,
    keepalive_every: Duration,
    last_keepalive: Instant,
    last_tcp_poll: Instant,
    transport: Transport,
    track: H264Track,
}

impl RtspSession {
    /// Connect and set up the stream at `url`; on return the camera is
    /// sending video. `timeout` bounds the connect and each response.
    ///
    /// RTP over the RTSP connection is asked for first. Servers that do
    /// not grant it get a second `SETUP` for UDP (the ELEGOO Saturn 4
    /// Ultra's server answers the TCP request with a UDP session to
    /// made-up ports, and only parses `RTP/AVP/UDP;...;client_port=`).
    pub fn open(url: &str, timeout: Duration) -> Result<Self> {
        let parsed = parse_url(url)?;
        let addr = (parsed.host.as_str(), parsed.port)
            .to_socket_addrs()?
            .next()
            .ok_or_else(|| Error::Protocol(format!("cannot resolve {}", parsed.host)))?;
        let stream = TcpStream::connect_timeout(&addr, timeout)?;
        stream.set_nodelay(true)?;
        stream.set_read_timeout(Some(POLL))?;
        stream.set_write_timeout(Some(timeout))?;
        let mut s = Self {
            wire: Wire {
                stream,
                buf: vec![0; 128 * 1024],
                start: 0,
                end: 0,
            },
            cseq: 0,
            session: None,
            control: parsed.url.clone(),
            keepalive_method: "OPTIONS",
            keepalive_every: Duration::from_secs(30),
            last_keepalive: Instant::now(),
            last_tcp_poll: Instant::now(),
            transport: Transport::Interleaved { rtp: 0, rtcp: 1 },
            track: H264Track {
                control: None,
                payload_type: 96,
                clock_rate: 90_000,
                packetization_mode: 1,
                sps: None,
                pps: None,
            },
        };
        let base = parsed.url;

        let options = s.call("OPTIONS", &base, &[], timeout)?;
        if options
            .header("Public")
            .is_some_and(|p| p.split(',').any(|m| m.trim() == "GET_PARAMETER"))
        {
            s.keepalive_method = "GET_PARAMETER";
        }

        let describe = s.call("DESCRIBE", &base, &[("Accept", "application/sdp")], timeout)?;
        let sdp_text = String::from_utf8_lossy(&describe.body);
        let sd = sdp::parse(&sdp_text)?;
        let track = sd.video.ok_or_else(|| {
            Error::Protocol(format!(
                "camera offers no H.264 video (found: {})",
                if sd.skipped.is_empty() {
                    "nothing".to_string()
                } else {
                    sd.skipped.join(", ")
                }
            ))
        })?;
        let content_base = describe
            .header("Content-Base")
            .or_else(|| describe.header("Content-Location"))
            .unwrap_or(&base)
            .to_string();
        s.control = resolve_control(&content_base, sd.control.as_deref());
        let track_url = resolve_control(&content_base, track.control.as_deref());
        s.track = track;

        s.transport = s.setup(&track_url, timeout)?;
        if let Transport::Udp {
            rtp,
            rtcp,
            server_rtp,
            server_rtcp,
            ..
        } = &s.transport
        {
            punch(rtp, *server_rtp, rtcp, *server_rtcp);
        }

        let control = s.control.clone();
        s.call("PLAY", &control, &[("Range", "npt=0.000-")], timeout)?;
        if matches!(s.transport, Transport::Udp { .. }) {
            // RTP arrives on UDP; the RTSP socket is only polled.
            s.wire.stream.set_nonblocking(true)?;
        }
        s.last_keepalive = Instant::now();
        Ok(s)
    }

    fn setup(&mut self, track_url: &str, timeout: Duration) -> Result<Transport> {
        let tcp = self.call(
            "SETUP",
            track_url,
            &[("Transport", "RTP/AVP/TCP;unicast;interleaved=0-1")],
            timeout,
        );
        match tcp {
            Ok(r) => {
                self.take_session(&r)?;
                let transport = r.header("Transport").unwrap_or_default();
                if let Some((rtp, rtcp)) = parse_interleaved(transport)
                    && transport.to_ascii_uppercase().contains("TCP")
                {
                    return Ok(Transport::Interleaved { rtp, rtcp });
                }
                // Granted something else: drop that session, ask for UDP.
                let control = self.control.clone();
                let _ = self.call("TEARDOWN", &control, &[], timeout);
                self.session = None;
            }
            // Unsupported transport, or a server that cannot parse it.
            Err(Error::Rtsp {
                status: 400 | 461 | 501,
                ..
            }) => {}
            Err(e) => return Err(e),
        }

        let server = self.wire.stream.peer_addr()?.ip();
        let (rtp, rtcp) = bind_udp_pair(self.wire.stream.local_addr()?.ip())?;
        let port = rtp.local_addr()?.port();
        let header = format!("RTP/AVP/UDP;unicast;client_port={port}-{}", port + 1);
        let r = self.call("SETUP", track_url, &[("Transport", &header)], timeout)?;
        self.take_session(&r)?;
        let server_ports = r.header("Transport").and_then(parse_server_ports);
        rtp.set_read_timeout(Some(POLL))?;
        rtcp.set_nonblocking(true)?;
        Ok(Transport::Udp {
            rtp,
            rtcp,
            server,
            server_rtp: server_ports.map(|(p, _)| SocketAddr::new(server, p)),
            server_rtcp: server_ports.map(|(_, c)| SocketAddr::new(server, c)),
            buf: vec![0; 64 * 1024],
        })
    }

    fn take_session(&mut self, setup: &Response) -> Result<()> {
        let (id, timeout) = parse_session(
            setup
                .header("Session")
                .ok_or_else(|| Error::Protocol("SETUP reply has no Session".into()))?,
        );
        self.session = Some(id);
        if let Some(t) = timeout {
            self.keepalive_every = (t / 2).clamp(Duration::from_secs(5), Duration::from_secs(30));
        }
        Ok(())
    }

    /// The video stream's description from `DESCRIBE`.
    pub fn track(&self) -> &H264Track {
        &self.track
    }

    pub fn transport(&self) -> TransportKind {
        match &self.transport {
            Transport::Interleaved { .. } => TransportKind::TcpInterleaved,
            Transport::Udp { rtp, .. } => TransportKind::Udp {
                client_port: rtp.local_addr().map_or(0, |a| a.port()),
            },
        }
    }

    /// Wait up to the poll interval for the next packet. Sends the
    /// keepalive when due; keepalive replies are consumed here.
    pub fn next_packet(&mut self) -> Result<Packet<'_>> {
        if self.last_keepalive.elapsed() >= self.keepalive_every {
            self.last_keepalive = Instant::now();
            let control = self.control.clone();
            self.send(self.keepalive_method, &control, &[])?;
        }
        if let Transport::Interleaved { rtp, rtcp } = self.transport {
            return self.next_interleaved(rtp, rtcp);
        }
        // UDP: glance at the RTSP connection now and then (keepalive
        // answers, or the camera closing it), then wait for a packet.
        if self.last_tcp_poll.elapsed() >= POLL {
            self.last_tcp_poll = Instant::now();
            while let Some(r) = match self.wire.next()? {
                Incoming::Response(r) => Some(r),
                Incoming::Data { .. } => None,
                Incoming::Idle => None,
            } {
                self.check_keepalive_reply(r)?;
            }
        }
        let Transport::Udp {
            rtp,
            rtcp,
            server,
            buf,
            ..
        } = &mut self.transport
        else {
            return Ok(Packet::Idle);
        };
        match rtcp.recv_from(buf) {
            Ok((n, from)) if from.ip() == *server => return Ok(Packet::Rtcp(&buf[..n])),
            Ok(_) => {}
            Err(e) if is_timeout(&e) => {}
            Err(e) => return Err(e.into()),
        }
        match rtp.recv_from(buf) {
            Ok((n, from)) if from.ip() == *server => Ok(Packet::Rtp(&buf[..n])),
            Ok(_) => Ok(Packet::Idle),
            Err(e) if is_timeout(&e) => Ok(Packet::Idle),
            Err(e) => Err(e.into()),
        }
    }

    fn next_interleaved(&mut self, rtp: u8, rtcp: u8) -> Result<Packet<'_>> {
        loop {
            match self.wire.next()? {
                Incoming::Data {
                    channel,
                    start,
                    len,
                } => {
                    if channel == rtp {
                        return Ok(Packet::Rtp(&self.wire.buf[start..start + len]));
                    }
                    if channel == rtcp {
                        return Ok(Packet::Rtcp(&self.wire.buf[start..start + len]));
                    }
                }
                Incoming::Response(r) => self.check_keepalive_reply(r)?,
                Incoming::Idle => return Ok(Packet::Idle),
            }
        }
    }

    /// A failed keepalive (454 Session Not Found) means the session is
    /// gone; other answers are harmless.
    fn check_keepalive_reply(&self, r: Response) -> Result<()> {
        if r.status == 454 {
            return Err(Error::Rtsp {
                method: self.keepalive_method,
                status: r.status,
                reason: r.reason,
            });
        }
        Ok(())
    }

    /// Send an RTCP packet to the camera.
    pub fn send_rtcp(&mut self, packet: &[u8]) -> Result<()> {
        match &self.transport {
            Transport::Interleaved { rtcp, .. } => {
                let len = u16::try_from(packet.len())
                    .map_err(|_| Error::Protocol("RTCP packet too large".into()))?;
                let mut frame = Vec::with_capacity(4 + packet.len());
                frame.extend_from_slice(&[b'$', *rtcp]);
                frame.extend_from_slice(&len.to_be_bytes());
                frame.extend_from_slice(packet);
                self.wire.stream.write_all(&frame)?;
            }
            Transport::Udp {
                rtcp,
                server_rtcp: Some(to),
                ..
            } => {
                rtcp.send_to(packet, to)?;
            }
            Transport::Udp { .. } => {}
        }
        Ok(())
    }

    /// End the session: `TEARDOWN`, wait briefly for the answer, close.
    pub fn teardown(mut self, wait: Duration) {
        let _ = self.wire.stream.set_nonblocking(false);
        let control = self.control.clone();
        if let Ok(cseq) = self.send("TEARDOWN", &control, &[]) {
            let _ = self.await_response("TEARDOWN", cseq, wait);
        }
        let _ = self.wire.stream.shutdown(std::net::Shutdown::Both);
    }

    fn send(&mut self, method: &str, url: &str, headers: &[(&str, &str)]) -> Result<u32> {
        self.cseq += 1;
        let mut req = format!(
            "{method} {url} RTSP/1.0\r\nCSeq: {}\r\nUser-Agent: {USER_AGENT}\r\n",
            self.cseq
        );
        if let Some(id) = &self.session {
            req.push_str(&format!("Session: {id}\r\n"));
        }
        for (k, v) in headers {
            req.push_str(&format!("{k}: {v}\r\n"));
        }
        req.push_str("\r\n");
        self.wire.stream.write_all(req.as_bytes())?;
        Ok(self.cseq)
    }

    /// Send a request and wait for its successful response.
    fn call(
        &mut self,
        method: &'static str,
        url: &str,
        headers: &[(&str, &str)],
        timeout: Duration,
    ) -> Result<Response> {
        let cseq = self.send(method, url, headers)?;
        let r = self.await_response(method, cseq, timeout)?;
        if (200..300).contains(&r.status) {
            Ok(r)
        } else {
            Err(Error::Rtsp {
                method,
                status: r.status,
                reason: r.reason,
            })
        }
    }

    fn await_response(&mut self, method: &str, cseq: u32, timeout: Duration) -> Result<Response> {
        let deadline = Instant::now() + timeout;
        loop {
            match self.wire.next()? {
                Incoming::Response(r) if r.cseq().is_none_or(|c| c == cseq) => return Ok(r),
                Incoming::Response(_) | Incoming::Data { .. } => {}
                Incoming::Idle => {
                    if Instant::now() >= deadline {
                        return Err(Error::Timeout(format!(
                            "no answer to {method} within {timeout:?}"
                        )));
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_urls() {
        let u = parse_url("rtsp://192.168.1.50:554/video").unwrap();
        assert_eq!((u.host.as_str(), u.port), ("192.168.1.50", 554));
        assert_eq!(u.url, "rtsp://192.168.1.50:554/video");
        let u = parse_url("RTSP://user:pw@cam/live/1").unwrap();
        assert_eq!(
            (u.host.as_str(), u.port, u.url.as_str()),
            ("cam", 554, "rtsp://cam/live/1")
        );
        let u = parse_url("rtsp://[fe80::1]:8554").unwrap();
        assert_eq!((u.host.as_str(), u.port), ("fe80::1", 8554));
        assert!(parse_url("http://cam/video").is_err());
        assert!(parse_url("rtsp://cam:x/").is_err());
        assert!(parse_url("rtsp:///video").is_err());
    }

    #[test]
    fn resolves_control_urls() {
        let base = "rtsp://h/video";
        assert_eq!(resolve_control(base, None), base);
        assert_eq!(resolve_control(base, Some("*")), base);
        assert_eq!(
            resolve_control(base, Some("track1")),
            "rtsp://h/video/track1"
        );
        assert_eq!(
            resolve_control("rtsp://h/video/", Some("trackID=0")),
            "rtsp://h/video/trackID=0"
        );
        assert_eq!(resolve_control(base, Some("rtsp://h/x")), "rtsp://h/x");
    }

    #[test]
    fn parses_a_response_with_body_in_pieces() {
        let msg = b"RTSP/1.0 200 OK\r\nCSeq: 2\r\nContent-Type: application/sdp\r\nContent-Base: rtsp://h/video/\r\nX-Long: a\r\n b\r\nContent-Length: 5\r\n\r\nv=0\r\n$";
        for cut in 0..msg.len() - 1 {
            assert_eq!(parse_item(&msg[..cut]).unwrap(), None, "cut {cut}");
        }
        let (item, used) = parse_item(msg).unwrap().unwrap();
        assert_eq!(used, msg.len() - 1);
        let Item::Response(r) = item else {
            panic!("not a response")
        };
        assert_eq!(
            (r.status, r.reason.as_str(), r.cseq()),
            (200, "OK", Some(2))
        );
        assert_eq!(r.header("content-base"), Some("rtsp://h/video/"));
        assert_eq!(r.header("X-Long"), Some("a b"));
        assert_eq!(r.body, b"v=0\r\n");
    }

    #[test]
    fn parses_interleaved_frames_server_requests_and_junk() {
        let data = [b'$', 1, 0, 3, 9, 8, 7, b'$'];
        assert_eq!(
            parse_item(&data).unwrap(),
            Some((
                Item::Interleaved {
                    channel: 1,
                    start: 4,
                    len: 3
                },
                7
            ))
        );
        assert_eq!(parse_item(&data[..6]).unwrap(), None);
        assert_eq!(parse_item(b"\r\n").unwrap(), Some((Item::Skip, 1)));
        let req = b"ANNOUNCE rtsp://h/ RTSP/1.0\nCSeq: 1\nContent-Length: 2\n\nab";
        assert_eq!(parse_item(req).unwrap(), Some((Item::Skip, req.len())));
        assert!(parse_item(b"RTSP/1.0 OK\r\n\r\n").is_err());
        assert!(parse_item(b"RTSP/1.0 200 OK\r\nContent-Length: x\r\n\r\n").is_err());
    }

    #[test]
    fn parses_session_and_transport_headers() {
        assert_eq!(
            parse_session("6B8B4567;timeout=60"),
            ("6B8B4567".to_string(), Some(Duration::from_secs(60)))
        );
        assert_eq!(parse_session(" abc "), ("abc".to_string(), None));
        assert_eq!(
            parse_interleaved("RTP/AVP/TCP;unicast;interleaved=2-3;ssrc=1"),
            Some((2, 3))
        );
        assert_eq!(parse_interleaved("RTP/AVP/TCP;interleaved=4"), Some((4, 5)));
        assert_eq!(
            parse_interleaved("RTP/AVP;unicast;client_port=5000-5001"),
            None
        );
        // As sent by the Saturn 4 Ultra (V1.5.2) in answer to a TCP request.
        let elegoo = "RTP/AVP;unicast;client_port=-2036856832--2036856831;server_port=55532-55533";
        assert_eq!(parse_interleaved(elegoo), None);
        assert_eq!(parse_server_ports(elegoo), Some((55532, 55533)));
        assert_eq!(parse_server_ports("RTP/AVP;unicast"), None);
    }
}
