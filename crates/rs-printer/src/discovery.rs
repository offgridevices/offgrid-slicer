//! Finding printers on the LAN.
//!
//! SDCP printers answer the 6-byte ASCII datagram `M99999` sent to UDP port
//! 3000 with a JSON description. We send it to every IPv4 broadcast address
//! we can find (from `ifconfig` / `ip`, since std has no interface list) and
//! to 255.255.255.255, re-sending once a second until the timeout.

use std::collections::HashSet;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};
use std::process::Command;
use std::time::{Duration, Instant};

use crate::error::{Error, Result};
use crate::types::DiscoveredPrinter;

/// Default SDCP discovery port.
pub const SDCP_DISCOVERY_PORT: u16 = 3000;
const PROBE: &[u8] = b"M99999";

/// Settings for [`discover_with`].
#[derive(Debug, Clone)]
pub struct DiscoveryOptions {
    pub timeout: Duration,
    /// UDP port printers listen on (3000).
    pub port: u16,
    /// Where to send the probe. Empty means every broadcast address.
    pub targets: Vec<IpAddr>,
    /// Also look for ELEGOO HTTP-stack printers over mDNS.
    pub mdns: bool,
}

impl Default for DiscoveryOptions {
    fn default() -> Self {
        Self {
            timeout: Duration::from_secs(3),
            port: SDCP_DISCOVERY_PORT,
            targets: Vec::new(),
            mdns: true,
        }
    }
}

/// Find printers on every local network, waiting `timeout`.
pub fn discover(timeout: Duration) -> Vec<DiscoveredPrinter> {
    discover_with(&DiscoveryOptions {
        timeout,
        ..DiscoveryOptions::default()
    })
}

/// Find printers with explicit settings. Network errors are not fatal: a
/// failure on one interface leaves the others working.
pub fn discover_with(opts: &DiscoveryOptions) -> Vec<DiscoveredPrinter> {
    let mdns = opts.mdns.then(|| {
        let timeout = opts.timeout;
        std::thread::spawn(move || crate::elegoo5::discover(timeout))
    });
    let targets: Vec<IpAddr> = if opts.targets.is_empty() {
        let mut t: Vec<IpAddr> = broadcast_addresses().into_iter().map(IpAddr::V4).collect();
        t.push(IpAddr::V4(Ipv4Addr::BROADCAST));
        t
    } else {
        opts.targets.clone()
    };
    let mut found = sdcp_query(&targets, opts.port, opts.timeout, false).unwrap_or_default();
    if let Some(handle) = mdns
        && let Ok(more) = handle.join()
    {
        for p in more {
            if !found.iter().any(|f| f.ip == p.ip) {
                found.push(p);
            }
        }
    }
    found
}

/// Ask one printer directly (unicast) for its description.
pub fn probe(ip: IpAddr, timeout: Duration) -> Result<DiscoveredPrinter> {
    probe_addr(SocketAddr::new(ip, SDCP_DISCOVERY_PORT), timeout)
}

/// [`probe`] with an explicit port.
pub fn probe_addr(addr: SocketAddr, timeout: Duration) -> Result<DiscoveredPrinter> {
    sdcp_query(&[addr.ip()], addr.port(), timeout, true)?
        .into_iter()
        .next()
        .ok_or_else(|| {
            Error::Timeout(format!(
                "no discovery reply from {addr} (is the printer on and on this network?)"
            ))
        })
}

fn sdcp_query(
    targets: &[IpAddr],
    port: u16,
    timeout: Duration,
    first_only: bool,
) -> Result<Vec<DiscoveredPrinter>> {
    let bind: SocketAddr = if targets.iter().all(|t| t.is_loopback()) {
        (Ipv4Addr::LOCALHOST, 0).into()
    } else {
        (Ipv4Addr::UNSPECIFIED, 0).into()
    };
    let socket = UdpSocket::bind(bind)?;
    socket.set_broadcast(true)?;
    let deadline = Instant::now() + timeout;
    let mut found: Vec<DiscoveredPrinter> = Vec::new();
    let mut seen = HashSet::new();
    let mut next_send = Instant::now();
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let now = Instant::now();
        if now >= deadline {
            break;
        }
        if now >= next_send {
            for t in targets {
                // Some destinations fail (macOS refuses 255.255.255.255
                // without a bound interface); keep going with the rest.
                let _ = socket.send_to(PROBE, SocketAddr::new(*t, port));
            }
            next_send = now + Duration::from_secs(1);
        }
        let wait = deadline
            .min(next_send)
            .saturating_duration_since(Instant::now());
        socket.set_read_timeout(Some(wait.max(Duration::from_millis(1))))?;
        let (n, from) = match socket.recv_from(&mut buf) {
            Ok(r) => r,
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::WouldBlock
                        | std::io::ErrorKind::TimedOut
                        | std::io::ErrorKind::Interrupted
                        | std::io::ErrorKind::ConnectionReset
                        | std::io::ErrorKind::ConnectionRefused
                ) =>
            {
                continue;
            }
            Err(e) => return Err(e.into()),
        };
        // Our own probe looped back, or anything that is not JSON: ignore.
        let Ok(value) = serde_json::from_slice::<serde_json::Value>(&buf[..n]) else {
            continue;
        };
        let Some(printer) = DiscoveredPrinter::from_sdcp_reply(from.ip(), value) else {
            continue;
        };
        let key = if printer.mainboard_id.is_empty() {
            from.ip().to_string()
        } else {
            printer.mainboard_id.clone()
        };
        if seen.insert(key) {
            found.push(printer);
            if first_only {
                break;
            }
        }
    }
    Ok(found)
}

/// IPv4 broadcast addresses of this machine's interfaces (loopback and
/// point-to-point links excluded). Best effort: empty if neither `ifconfig`
/// nor `ip` is available.
pub fn broadcast_addresses() -> Vec<Ipv4Addr> {
    for program in ["/sbin/ifconfig", "/usr/sbin/ifconfig", "ifconfig"] {
        if let Ok(out) = Command::new(program).arg("-a").output()
            && out.status.success()
        {
            let found = parse_ifconfig(&String::from_utf8_lossy(&out.stdout));
            if !found.is_empty() {
                return found;
            }
        }
    }
    for program in ["/sbin/ip", "/usr/sbin/ip", "/bin/ip", "ip"] {
        if let Ok(out) = Command::new(program)
            .args(["-o", "-4", "addr", "show"])
            .output()
            && out.status.success()
        {
            return parse_ip_addr(&String::from_utf8_lossy(&out.stdout));
        }
    }
    Vec::new()
}

/// Parse `ifconfig` output (macOS and Linux net-tools formats).
pub(crate) fn parse_ifconfig(text: &str) -> Vec<Ipv4Addr> {
    let mut out = Vec::new();
    for line in text.lines() {
        let tokens: Vec<&str> = line
            .split_whitespace()
            .flat_map(|t| t.split(':'))
            .filter(|t| !t.is_empty())
            .collect();
        let Some(pos) = tokens.iter().position(|t| *t == "inet") else {
            continue;
        };
        // Old net-tools prints "inet addr:10.0.0.5".
        let pos = if tokens.get(pos + 1) == Some(&"addr") {
            pos + 1
        } else {
            pos
        };
        let Some(ip) = tokens.get(pos + 1).and_then(|t| t.parse::<Ipv4Addr>().ok()) else {
            continue;
        };
        if ip.is_loopback() || tokens.contains(&"-->") {
            continue;
        }
        let value_after = |key: &str| {
            tokens
                .iter()
                .position(|t| t.eq_ignore_ascii_case(key))
                .and_then(|i| tokens.get(i + 1))
                .copied()
        };
        let broadcast = value_after("broadcast")
            .or_else(|| value_after("Bcast"))
            .and_then(|t| t.parse::<Ipv4Addr>().ok())
            .or_else(|| {
                let mask = parse_mask(value_after("netmask").or_else(|| value_after("Mask"))?)?;
                (mask != u32::MAX).then(|| Ipv4Addr::from(u32::from(ip) | !mask))
            });
        if let Some(b) = broadcast
            && !out.contains(&b)
        {
            out.push(b);
        }
    }
    out
}

fn parse_mask(text: &str) -> Option<u32> {
    if let Some(hex) = text.strip_prefix("0x") {
        u32::from_str_radix(hex, 16).ok()
    } else {
        text.parse::<Ipv4Addr>().ok().map(u32::from)
    }
}

/// Parse `ip -o -4 addr show` output.
pub(crate) fn parse_ip_addr(text: &str) -> Vec<Ipv4Addr> {
    let mut out = Vec::new();
    for line in text.lines() {
        let tokens: Vec<&str> = line.split_whitespace().collect();
        let brd = tokens
            .iter()
            .position(|t| *t == "brd")
            .and_then(|i| tokens.get(i + 1))
            .and_then(|t| t.parse::<Ipv4Addr>().ok());
        let cidr = tokens
            .iter()
            .position(|t| *t == "inet")
            .and_then(|i| tokens.get(i + 1))
            .and_then(|t| t.split_once('/'))
            .and_then(|(ip, bits)| Some((ip.parse::<Ipv4Addr>().ok()?, bits.parse::<u32>().ok()?)));
        let broadcast = brd.or_else(|| {
            let (ip, bits) = cidr?;
            if ip.is_loopback() || bits >= 31 {
                return None;
            }
            let mask = u32::MAX.checked_shl(32 - bits).unwrap_or(0);
            Some(Ipv4Addr::from(u32::from(ip) | !mask))
        });
        if let Some(b) = broadcast
            && !out.contains(&b)
        {
            out.push(b);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_macos_ifconfig() {
        let text = "lo0: flags=8049<UP,LOOPBACK> mtu 16384\n\tinet 127.0.0.1 netmask 0xff000000\n\
            en0: flags=8863<UP,BROADCAST> mtu 1500\n\tinet 192.168.1.14 netmask 0xffffff00 broadcast 192.168.1.255\n\
            en6: flags=8863<UP> mtu 1500\n\tinet 169.254.26.96 netmask 0xffff0000\n\
            utun8: flags=8051<UP,POINTOPOINT> mtu 1280\n\tinet 100.101.7.42 --> 100.101.7.42 netmask 0xffffffff\n";
        assert_eq!(
            parse_ifconfig(text),
            [
                Ipv4Addr::new(192, 168, 1, 255),
                Ipv4Addr::new(169, 254, 255, 255)
            ]
        );
    }

    #[test]
    fn parses_linux_ifconfig_styles() {
        let new_style = "eth0: flags=4163<UP>  mtu 1500\n        inet 10.1.2.3  netmask 255.255.0.0  broadcast 10.1.255.255\n";
        assert_eq!(parse_ifconfig(new_style), [Ipv4Addr::new(10, 1, 255, 255)]);
        let old_style = "eth0 Link encap:Ethernet\n          inet addr:10.0.0.5  Bcast:10.0.0.255  Mask:255.255.255.0\n";
        assert_eq!(parse_ifconfig(old_style), [Ipv4Addr::new(10, 0, 0, 255)]);
    }

    #[test]
    fn parses_ip_addr() {
        let text = "1: lo    inet 127.0.0.1/8 scope host lo\n\
            2: wlan0    inet 192.168.0.7/24 brd 192.168.0.255 scope global wlan0\n\
            3: eth1    inet 172.16.4.9/20 scope global eth1\n";
        assert_eq!(
            parse_ip_addr(text),
            [
                Ipv4Addr::new(192, 168, 0, 255),
                Ipv4Addr::new(172, 16, 15, 255)
            ]
        );
    }
}
