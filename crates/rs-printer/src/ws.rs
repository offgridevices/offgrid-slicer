//! Blocking RFC 6455 WebSocket client: handshake with key/accept check,
//! masked client frames, fragmented messages, ping/pong and close.
//!
//! The connection is split into a [`WsReader`] (owned by one reader thread)
//! and a [`WsWriter`] (shared behind a mutex).

use std::io::{self, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpStream};
use std::time::{Duration, Instant};

use crate::error::{Error, Result};
use crate::http::find;
use rs_core::hash::{base64, sha1};

const GUID: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";
/// Largest message we buffer. SDCP messages are a few KiB.
const MAX_MESSAGE: usize = 8 * 1024 * 1024;

pub(crate) const OP_CONTINUATION: u8 = 0x0;
pub(crate) const OP_TEXT: u8 = 0x1;
pub(crate) const OP_BINARY: u8 = 0x2;
pub(crate) const OP_CLOSE: u8 = 0x8;
pub(crate) const OP_PING: u8 = 0x9;
pub(crate) const OP_PONG: u8 = 0xA;

/// A complete message from the server.
#[derive(Debug, Clone, PartialEq)]
pub enum Message {
    Text(String),
    Binary(Vec<u8>),
    Ping(Vec<u8>),
    Pong(Vec<u8>),
    Close(Option<u16>),
}

/// One decoded frame.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Frame {
    pub fin: bool,
    pub opcode: u8,
    pub payload: Vec<u8>,
}

/// Encode one frame. Clients must pass a mask.
pub(crate) fn encode_frame(opcode: u8, payload: &[u8], mask: Option<[u8; 4]>) -> Vec<u8> {
    let mut out = Vec::with_capacity(payload.len() + 14);
    out.push(0x80 | opcode);
    let mask_bit = if mask.is_some() { 0x80 } else { 0 };
    match payload.len() {
        n if n < 126 => out.push(mask_bit | n as u8),
        n if n <= 0xFFFF => {
            out.push(mask_bit | 126);
            out.extend_from_slice(&(n as u16).to_be_bytes());
        }
        n => {
            out.push(mask_bit | 127);
            out.extend_from_slice(&(n as u64).to_be_bytes());
        }
    }
    match mask {
        Some(key) => {
            out.extend_from_slice(&key);
            out.extend(payload.iter().enumerate().map(|(i, b)| b ^ key[i % 4]));
        }
        None => out.extend_from_slice(payload),
    }
    out
}

/// Decode one frame from the front of `buf`. `Ok(None)` means more bytes are
/// needed; on success also returns how many bytes were used.
pub(crate) fn decode_frame(buf: &[u8]) -> Result<Option<(Frame, usize)>> {
    if buf.len() < 2 {
        return Ok(None);
    }
    let fin = buf[0] & 0x80 != 0;
    if buf[0] & 0x70 != 0 {
        return Err(Error::Protocol("WebSocket frame uses reserved bits".into()));
    }
    let opcode = buf[0] & 0x0F;
    let masked = buf[1] & 0x80 != 0;
    let mut pos = 2;
    let len = match buf[1] & 0x7F {
        126 => {
            if buf.len() < 4 {
                return Ok(None);
            }
            pos = 4;
            usize::from(u16::from_be_bytes([buf[2], buf[3]]))
        }
        127 => {
            if buf.len() < 10 {
                return Ok(None);
            }
            pos = 10;
            let n = u64::from_be_bytes(buf[2..10].try_into().expect("8 bytes"));
            usize::try_from(n)
                .ok()
                .filter(|n| *n <= MAX_MESSAGE)
                .ok_or_else(|| Error::Protocol("WebSocket frame too large".into()))?
        }
        n => usize::from(n),
    };
    if len > MAX_MESSAGE {
        return Err(Error::Protocol("WebSocket frame too large".into()));
    }
    let key = if masked {
        if buf.len() < pos + 4 {
            return Ok(None);
        }
        let k = [buf[pos], buf[pos + 1], buf[pos + 2], buf[pos + 3]];
        pos += 4;
        Some(k)
    } else {
        None
    };
    if buf.len() < pos + len {
        return Ok(None);
    }
    let mut payload = buf[pos..pos + len].to_vec();
    if let Some(k) = key {
        for (i, b) in payload.iter_mut().enumerate() {
            *b ^= k[i % 4];
        }
    }
    if opcode >= 0x8 && (!fin || len > 125) {
        return Err(Error::Protocol("bad WebSocket control frame".into()));
    }
    Ok(Some((
        Frame {
            fin,
            opcode,
            payload,
        },
        pos + len,
    )))
}

/// Expected `Sec-WebSocket-Accept` for a key.
pub(crate) fn accept_for(key: &str) -> String {
    base64(&sha1(format!("{key}{GUID}").as_bytes()))
}

/// Reading half of a connection.
pub struct WsReader {
    stream: TcpStream,
    buf: Vec<u8>,
    partial: Option<(u8, Vec<u8>)>,
}

/// Writing half of a connection.
pub struct WsWriter {
    stream: TcpStream,
    closed: bool,
}

/// Open `ws://addr{path}`. `host` is sent in the `Host` header.
pub fn connect(addr: SocketAddr, path: &str, timeout: Duration) -> Result<(WsReader, WsWriter)> {
    let deadline = Instant::now() + timeout;
    let mut stream = TcpStream::connect_timeout(&addr, timeout)?;
    stream.set_nodelay(true).ok();
    let mut key_bytes = [0u8; 16];
    crate::random::fill(&mut key_bytes)?;
    let key = base64(&key_bytes);
    let request = format!(
        "GET {path} HTTP/1.1\r\nHost: {addr}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\
         Sec-WebSocket-Key: {key}\r\nSec-WebSocket-Version: 13\r\nUser-Agent: OffGridSlicer\r\n\r\n"
    );
    stream.set_write_timeout(Some(timeout))?;
    stream.write_all(request.as_bytes())?;

    let mut raw = Vec::new();
    let mut chunk = [0u8; 4096];
    let head_end = loop {
        if let Some(end) = find(&raw, b"\r\n\r\n") {
            break end;
        }
        if raw.len() > 16 * 1024 {
            return Err(Error::Protocol(
                "WebSocket handshake reply too large".into(),
            ));
        }
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(Error::Timeout("WebSocket handshake".into()));
        }
        stream.set_read_timeout(Some(left))?;
        match stream.read(&mut chunk) {
            Ok(0) => return Err(Error::Protocol("connection closed during handshake".into())),
            Ok(n) => raw.extend_from_slice(&chunk[..n]),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                ) =>
            {
                return Err(Error::Timeout("WebSocket handshake".into()));
            }
            Err(e) => return Err(e.into()),
        }
    };
    let head = String::from_utf8_lossy(&raw[..head_end]).into_owned();
    let mut lines = head.split("\r\n");
    let status = lines.next().unwrap_or_default();
    if status.split(' ').nth(1) != Some("101") {
        return Err(Error::Protocol(format!(
            "WebSocket upgrade refused: {status:?}"
        )));
    }
    let accept = lines
        .filter_map(|l| l.split_once(':'))
        .find(|(k, _)| k.trim().eq_ignore_ascii_case("sec-websocket-accept"))
        .map(|(_, v)| v.trim().to_string());
    if accept.as_deref() != Some(accept_for(&key).as_str()) {
        return Err(Error::Protocol(
            "WebSocket handshake: Sec-WebSocket-Accept does not match our key".into(),
        ));
    }
    let leftover = raw[head_end + 4..].to_vec();
    let read_half = stream.try_clone()?;
    Ok((
        WsReader {
            stream: read_half,
            buf: leftover,
            partial: None,
        },
        WsWriter {
            stream,
            closed: false,
        },
    ))
}

impl WsReader {
    /// Wait up to `wait` for the next complete message. `Ok(None)` means
    /// nothing complete arrived in time (partial data is kept).
    pub fn poll(&mut self, wait: Duration) -> Result<Option<Message>> {
        let deadline = Instant::now() + wait;
        let mut chunk = [0u8; 16 * 1024];
        loop {
            if let Some(m) = self.take_message()? {
                return Ok(Some(m));
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Ok(None);
            }
            self.stream.set_read_timeout(Some(left))?;
            match self.stream.read(&mut chunk) {
                Ok(0) => return Err(Error::Disconnected),
                Ok(n) => {
                    self.buf.extend_from_slice(&chunk[..n]);
                    if self.buf.len() > MAX_MESSAGE + 16 {
                        return Err(Error::Protocol("WebSocket message too large".into()));
                    }
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                    ) =>
                {
                    return Ok(None);
                }
                Err(e) => return Err(e.into()),
            }
        }
    }

    fn take_message(&mut self) -> Result<Option<Message>> {
        loop {
            let Some((frame, used)) = decode_frame(&self.buf)? else {
                return Ok(None);
            };
            self.buf.drain(..used);
            match frame.opcode {
                OP_PING => return Ok(Some(Message::Ping(frame.payload))),
                OP_PONG => return Ok(Some(Message::Pong(frame.payload))),
                OP_CLOSE => {
                    let code = (frame.payload.len() >= 2)
                        .then(|| u16::from_be_bytes([frame.payload[0], frame.payload[1]]));
                    return Ok(Some(Message::Close(code)));
                }
                OP_TEXT | OP_BINARY => {
                    if self.partial.is_some() {
                        return Err(Error::Protocol(
                            "new WebSocket message before the previous one finished".into(),
                        ));
                    }
                    if frame.fin {
                        return finish(frame.opcode, frame.payload).map(Some);
                    }
                    self.partial = Some((frame.opcode, frame.payload));
                }
                OP_CONTINUATION => {
                    let Some((opcode, mut data)) = self.partial.take() else {
                        return Err(Error::Protocol("unexpected continuation frame".into()));
                    };
                    data.extend_from_slice(&frame.payload);
                    if data.len() > MAX_MESSAGE {
                        return Err(Error::Protocol("WebSocket message too large".into()));
                    }
                    if frame.fin {
                        return finish(opcode, data).map(Some);
                    }
                    self.partial = Some((opcode, data));
                }
                other => {
                    return Err(Error::Protocol(format!(
                        "unknown WebSocket opcode {other:#x}"
                    )));
                }
            }
        }
    }
}

fn finish(opcode: u8, data: Vec<u8>) -> Result<Message> {
    if opcode == OP_TEXT {
        String::from_utf8(data)
            .map(Message::Text)
            .map_err(|_| Error::Protocol("WebSocket text message is not UTF-8".into()))
    } else {
        Ok(Message::Binary(data))
    }
}

impl WsWriter {
    pub fn send_text(&mut self, text: &str) -> Result<()> {
        self.send(OP_TEXT, text.as_bytes())
    }

    pub fn send_binary(&mut self, data: &[u8]) -> Result<()> {
        self.send(OP_BINARY, data)
    }

    pub fn send_pong(&mut self, payload: &[u8]) -> Result<()> {
        self.send(OP_PONG, payload)
    }

    /// Send a normal-closure close frame (once) and shut the socket down,
    /// which also wakes the reader.
    pub fn close(&mut self) {
        if !self.closed {
            self.closed = true;
            let _ = self.send_raw(OP_CLOSE, &1000u16.to_be_bytes());
            let _ = self.stream.shutdown(Shutdown::Both);
        }
    }

    fn send(&mut self, opcode: u8, payload: &[u8]) -> Result<()> {
        if self.closed {
            return Err(Error::Disconnected);
        }
        self.send_raw(opcode, payload)
    }

    fn send_raw(&mut self, opcode: u8, payload: &[u8]) -> Result<()> {
        let mut mask = [0u8; 4];
        crate::random::fill(&mut mask)?;
        let frame = encode_frame(opcode, payload, Some(mask));
        self.stream
            .set_write_timeout(Some(Duration::from_secs(5)))?;
        self.stream.write_all(&frame).map_err(|e| match e.kind() {
            io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut => {
                Error::Timeout("sending WebSocket frame".into())
            }
            _ => Error::Io(e),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rfc6455_examples() {
        // §5.7: unmasked "Hello".
        let unmasked = [0x81, 0x05, 0x48, 0x65, 0x6c, 0x6c, 0x6f];
        assert_eq!(encode_frame(OP_TEXT, b"Hello", None), unmasked);
        let (f, used) = decode_frame(&unmasked).unwrap().unwrap();
        assert_eq!(
            (f.fin, f.opcode, f.payload.as_slice(), used),
            (true, OP_TEXT, &b"Hello"[..], 7)
        );
        // §5.7: masked "Hello".
        let masked = [
            0x81, 0x85, 0x37, 0xfa, 0x21, 0x3d, 0x7f, 0x9f, 0x4d, 0x51, 0x58,
        ];
        assert_eq!(
            encode_frame(OP_TEXT, b"Hello", Some([0x37, 0xfa, 0x21, 0x3d])),
            masked
        );
        assert_eq!(decode_frame(&masked).unwrap().unwrap().0.payload, b"Hello");
        // §5.7: fragmented "Hel" + "lo".
        let first = [0x01, 0x03, 0x48, 0x65, 0x6c];
        let (f, _) = decode_frame(&first).unwrap().unwrap();
        assert!(!f.fin);
        assert_eq!(f.opcode, OP_TEXT);
        // §5.7: 256-byte and 64 KiB binary lengths.
        let big = encode_frame(OP_BINARY, &[0u8; 256], None);
        assert_eq!(&big[..4], &[0x82, 0x7E, 0x01, 0x00]);
        let huge = encode_frame(OP_BINARY, &vec![0u8; 65536], None);
        assert_eq!(
            &huge[..10],
            &[0x82, 0x7F, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00]
        );
        assert_eq!(decode_frame(&huge).unwrap().unwrap().1, huge.len());
    }

    #[test]
    fn partial_frames_wait_for_more() {
        let frame = encode_frame(OP_TEXT, &[b'x'; 300], None);
        for cut in [0, 1, 2, 3, 100, frame.len() - 1] {
            assert!(decode_frame(&frame[..cut]).unwrap().is_none(), "cut {cut}");
        }
    }

    #[test]
    fn rejects_bad_frames() {
        assert!(decode_frame(&[0xC1, 0x00]).is_err()); // RSV1
        assert!(decode_frame(&[0x09, 0x00]).is_err()); // fragmented ping
        let mut long_ping = vec![0x89, 0x7E, 0x00, 0x80];
        long_ping.extend_from_slice(&[0u8; 128]);
        assert!(decode_frame(&long_ping).is_err());
        let mut too_big = vec![0x82, 0x7F];
        too_big.extend_from_slice(&u64::MAX.to_be_bytes());
        assert!(decode_frame(&too_big).is_err());
    }

    #[test]
    fn accept_key() {
        assert_eq!(
            accept_for("dGhlIHNhbXBsZSBub25jZQ=="),
            "s3pPLMBiTxaQ9kYGzzhZRbK+xOo="
        );
    }
}
