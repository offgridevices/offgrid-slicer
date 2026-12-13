//! Read-only support for ELEGOO's HTTP REST stack ("elegoo5", port 8080):
//! mDNS discovery, `/info` and `/status`. Upload and print control on this
//! stack are not implemented; the Saturn 4 Ultra speaks SDCP V3.
//!
//! mDNS uses a one-shot query from an ephemeral port (RFC 6762 §5.1), so
//! responders answer by unicast and we never need to bind port 5353.

use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::error::{Error, Result};
use crate::http::{self, Request};
use crate::types::{DiscoveredPrinter, Protocol, int, text};

/// HTTP port of the elegoo5 stack.
pub const HTTP_PORT: u16 = 8080;
const MDNS: SocketAddr = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(224, 0, 0, 251)), 5353);
const QUERY_NAME: &str = "_http._tcp.elegoo.local";

/// `GET /info`.
#[derive(Debug, Clone, PartialEq)]
pub struct Elegoo5Info {
    pub id: String,
    pub name: String,
    pub has_camera: bool,
    pub raw: Value,
}

/// `GET /status`.
#[derive(Debug, Clone, PartialEq)]
pub struct Elegoo5Status {
    /// 0 idle, 1 printing, 2 transferring, 3 exposure test, 4 self-check, 5 copying.
    pub current_status: Option<i64>,
    pub print_status: Option<i64>,
    pub current_layer: Option<i64>,
    pub total_layers: Option<i64>,
    pub filename: Option<String>,
    /// Seconds on this stack.
    pub current_ticks_s: Option<i64>,
    pub left_ticks_s: Option<i64>,
    pub raw: Value,
}

/// Fetch `/info` from `ip:port`.
pub fn info(addr: SocketAddr, timeout: Duration) -> Result<Elegoo5Info> {
    let resp = http::send(addr, &Request::get("/info"), timeout)?;
    if !resp.is_success() {
        return Err(Error::Http {
            status: resp.status,
            body: resp.text(),
        });
    }
    let raw = resp.json()?;
    if raw.get("success") != Some(&Value::Bool(true)) {
        return Err(Error::Protocol(format!(
            "/info did not report success: {raw}"
        )));
    }
    Ok(Elegoo5Info {
        id: text(&raw, "id").unwrap_or_default(),
        name: text(&raw, "name").unwrap_or_default(),
        has_camera: raw.get("camera").is_some_and(|v| match v {
            Value::Bool(b) => *b,
            Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.0),
            _ => false,
        }),
        raw,
    })
}

/// Fetch `/status` from `ip:port`.
pub fn status(addr: SocketAddr, timeout: Duration) -> Result<Elegoo5Status> {
    let resp = http::send(addr, &Request::get("/status"), timeout)?;
    if !resp.is_success() {
        return Err(Error::Http {
            status: resp.status,
            body: resp.text(),
        });
    }
    let raw = resp.json()?;
    let s = raw.get("status").cloned().unwrap_or(Value::Null);
    let p = s.get("PrintInfo").cloned().unwrap_or(Value::Null);
    Ok(Elegoo5Status {
        current_status: int(&s, "CurrentStatus"),
        print_status: int(&p, "Status"),
        current_layer: int(&p, "CurrentLayer"),
        total_layers: int(&p, "TotalLayer"),
        filename: text(&p, "Filename"),
        current_ticks_s: int(&p, "CurrentTicks"),
        left_ticks_s: int(&p, "LeftTicks"),
        raw,
    })
}

/// Look for elegoo5 printers with mDNS, confirming each with `/info`.
pub fn discover(timeout: Duration) -> Vec<DiscoveredPrinter> {
    let ips = mdns_candidates(timeout).unwrap_or_default();
    let handles: Vec<_> = ips
        .into_iter()
        .map(|ip| {
            std::thread::spawn(move || {
                let addr = SocketAddr::new(IpAddr::V4(ip), HTTP_PORT);
                info(addr, Duration::from_secs(3))
                    .ok()
                    .map(|i| DiscoveredPrinter {
                        ip: IpAddr::V4(ip),
                        protocol: Protocol::Elegoo5,
                        id: i.id.clone(),
                        name: i.name.clone(),
                        machine_name: String::new(),
                        brand_name: "ELEGOO".into(),
                        mainboard_ip: ip.to_string(),
                        mainboard_id: i.id,
                        protocol_version: String::new(),
                        firmware_version: String::new(),
                        raw: i.raw,
                    })
            })
        })
        .collect();
    handles
        .into_iter()
        .filter_map(|h| h.join().ok().flatten())
        .collect()
}

fn mdns_candidates(timeout: Duration) -> Result<Vec<Ipv4Addr>> {
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))?;
    socket.set_multicast_ttl_v4(255).ok();
    let query = mdns_query(QUERY_NAME);
    let deadline = Instant::now() + timeout;
    let resend_at = Instant::now() + timeout / 2;
    let mut resent = false;
    let _ = socket.send_to(&query, MDNS);
    let mut found = Vec::new();
    let mut buf = vec![0u8; 9000];
    loop {
        let now = Instant::now();
        if now >= deadline {
            break;
        }
        if !resent && now >= resend_at {
            let _ = socket.send_to(&query, MDNS);
            resent = true;
        }
        let until = if resent { deadline } else { resend_at };
        socket.set_read_timeout(Some(
            until
                .saturating_duration_since(now)
                .max(Duration::from_millis(1)),
        ))?;
        let Ok((n, _)) = socket.recv_from(&mut buf) else {
            continue;
        };
        for (name, ip) in parse_a_records(&buf[..n]) {
            if name.to_ascii_lowercase().contains("elegoo.local") && !found.contains(&ip) {
                found.push(ip);
            }
        }
    }
    Ok(found)
}

/// A DNS query packet for one PTR question.
pub(crate) fn mdns_query(name: &str) -> Vec<u8> {
    let mut p = vec![0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0];
    for label in name.split('.').filter(|l| !l.is_empty()) {
        p.push(label.len() as u8);
        p.extend_from_slice(label.as_bytes());
    }
    p.push(0);
    p.extend_from_slice(&12u16.to_be_bytes()); // PTR
    p.extend_from_slice(&1u16.to_be_bytes()); // IN
    p
}

/// All A records (name, address) in the answer, authority and additional
/// sections of a DNS message. Malformed packets yield what parsed so far.
pub(crate) fn parse_a_records(p: &[u8]) -> Vec<(String, Ipv4Addr)> {
    let mut out = Vec::new();
    if p.len() < 12 {
        return out;
    }
    let count = |i: usize| usize::from(u16::from_be_bytes([p[i], p[i + 1]]));
    let (qd, records) = (count(4), count(6) + count(8) + count(10));
    let mut pos = 12;
    for _ in 0..qd {
        let Some((_, next)) = read_name(p, pos) else {
            return out;
        };
        pos = next + 4;
    }
    for _ in 0..records {
        let Some((name, next)) = read_name(p, pos) else {
            return out;
        };
        if p.len() < next + 10 {
            return out;
        }
        let rtype = u16::from_be_bytes([p[next], p[next + 1]]);
        let len = usize::from(u16::from_be_bytes([p[next + 8], p[next + 9]]));
        let data = next + 10;
        if p.len() < data + len {
            return out;
        }
        if rtype == 1 && len == 4 {
            out.push((
                name,
                Ipv4Addr::new(p[data], p[data + 1], p[data + 2], p[data + 3]),
            ));
        }
        pos = data + len;
    }
    out
}

/// Read a possibly compressed name; returns it and the offset after it.
fn read_name(p: &[u8], mut pos: usize) -> Option<(String, usize)> {
    let mut labels: Vec<String> = Vec::new();
    let mut end = None;
    for _ in 0..128 {
        let len = *p.get(pos)?;
        match len {
            0 => {
                return Some((labels.join("."), end.unwrap_or(pos + 1)));
            }
            l if l & 0xC0 == 0xC0 => {
                let target = usize::from(u16::from_be_bytes([l & 0x3F, *p.get(pos + 1)?]));
                end.get_or_insert(pos + 2);
                pos = target;
            }
            l if l & 0xC0 == 0 => {
                let l = usize::from(l);
                labels.push(String::from_utf8_lossy(p.get(pos + 1..pos + 1 + l)?).into_owned());
                pos += 1 + l;
            }
            _ => return None,
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn query_packet() {
        let q = mdns_query("_http._tcp.elegoo.local");
        assert_eq!(&q[..12], &[0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0]);
        assert_eq!(&q[12..18], b"\x05_http");
        assert_eq!(&q[q.len() - 5..], &[0, 0, 12, 0, 1]);
    }

    #[test]
    fn a_records_with_compression() {
        // Header: 0 questions, 1 answer (PTR), 0 authority, 1 additional (A).
        let mut p = vec![0, 0, 0x84, 0, 0, 0, 0, 1, 0, 0, 0, 1];
        // Answer: _http._tcp.elegoo.local PTR -> printer.elegoo.local
        let name_at = p.len();
        p.extend_from_slice(b"\x05_http\x04_tcp\x06elegoo\x05local\x00");
        p.extend_from_slice(&[0, 12, 0, 1, 0, 0, 0, 120]);
        let rdata = b"\x07printer\xC0";
        let elegoo_at = name_at + 11; // "\x06elegoo..."
        p.extend_from_slice(&((rdata.len() + 1) as u16).to_be_bytes());
        p.extend_from_slice(rdata);
        p.push(elegoo_at as u8);
        // Additional: printer.elegoo.local A 192.168.1.50 (name points at rdata).
        let printer_at = p.len() - rdata.len() - 1;
        p.extend_from_slice(&[0xC0, printer_at as u8]);
        p.extend_from_slice(&[0, 1, 0x80, 1, 0, 0, 0, 120, 0, 4, 192, 168, 1, 50]);
        assert_eq!(
            parse_a_records(&p),
            [(
                "printer.elegoo.local".to_string(),
                Ipv4Addr::new(192, 168, 1, 50)
            )]
        );
        // Truncation and pointer loops never panic.
        for cut in 0..p.len() {
            let _ = parse_a_records(&p[..cut]);
        }
        let looped = [0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0xC0, 12];
        assert!(parse_a_records(&looped).is_empty());
    }
}
