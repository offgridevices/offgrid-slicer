//! Prusa SL1 / SL1S link: the printer's OctoPrint-style web API, as
//! PrusaSlicer's "SL1Host" uses it. Check that the address is a Prusa SLA
//! printer, and put a print file in its storage. Uploads always ask the
//! printer *not* to start printing; prints are started on the printer.
//!
//! The printer accepts either an API key (`X-Api-Key`) or a user name and
//! password (HTTP digest), whichever is chosen in its Settings → Network →
//! Login credentials.

use std::net::SocketAddr;
use std::time::Duration;

use crate::error::{Error, Result};
use crate::http::Progress;
use crate::http::{self, Request, Response};
use rs_core::hash::{hex, md5};

/// The printer's web port.
pub const PORT: u16 = 80;

/// How the printer wants callers to log in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Auth {
    ApiKey(String),
    Digest { user: String, password: String },
}

/// What a check found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Version {
    /// The printer's own description, e.g. `Prusa SLA SL1S 1.8.1`.
    pub text: String,
}

/// Ask the printer what it is. Fails unless it says it is a Prusa SLA
/// printer.
pub fn check(addr: SocketAddr, auth: &Auth, timeout: Duration) -> Result<Version> {
    let r = send(
        addr,
        auth,
        Request::get("/api/version"),
        timeout,
        &Progress::none(),
    )?;
    let v = ok(r)?.json()?;
    if v.get("api").is_none() {
        return Err(Error::Protocol("no \"api\" in the version reply".into()));
    }
    let text = v
        .get("text")
        .and_then(|t| t.as_str())
        .unwrap_or_default()
        .to_string();
    if !text.starts_with("Prusa SLA") {
        return Err(Error::Protocol(format!(
            "this is not a Prusa SL1 or SL1S (it says {text:?})"
        )));
    }
    Ok(Version { text })
}

/// Put `bytes` in the printer's storage as `name`, without printing it.
pub fn upload(
    addr: SocketAddr,
    auth: &Auth,
    name: &str,
    bytes: &[u8],
    progress: &Progress<'_>,
    timeout: Duration,
) -> Result<()> {
    let name: String = name
        .chars()
        .filter(|c| !matches!(c, '"' | '\\' | '/' | '\r' | '\n') && !c.is_control())
        .collect();
    if name.is_empty() {
        return Err(Error::InvalidInput("the file needs a name".into()));
    }
    let mut boundary = [0u8; 12];
    crate::random::fill(&mut boundary)?;
    let boundary = format!("OffGridSlicer{}", hex(&boundary));
    let body = form(&boundary, &name, bytes);
    let req = Request::post(
        "/api/files/local",
        format!("multipart/form-data; boundary={boundary}"),
        &body,
    );
    ok(send(addr, auth, req, timeout, progress)?).map(|_| ())
}

/// The upload form: `print` (always `false`), `path` (the top folder) and
/// the file.
fn form(boundary: &str, name: &str, bytes: &[u8]) -> Vec<u8> {
    let mut b = Vec::with_capacity(bytes.len() + 512);
    let field = |b: &mut Vec<u8>, key: &str, value: &str| {
        b.extend_from_slice(
            format!(
                "--{boundary}\r\nContent-Disposition: form-data; name=\"{key}\"\r\n\r\n{value}\r\n"
            )
            .as_bytes(),
        );
    };
    field(&mut b, "print", "false");
    field(&mut b, "path", "");
    b.extend_from_slice(
        format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{name}\"\r\n\
             Content-Type: application/octet-stream\r\n\r\n"
        )
        .as_bytes(),
    );
    b.extend_from_slice(bytes);
    b.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    b
}

fn ok(r: Response) -> Result<Response> {
    match r.status {
        200..=299 => Ok(r),
        401 | 403 => Err(Error::Http {
            status: r.status,
            body: "the printer refused the login: check the API key or user name and password"
                .into(),
        }),
        status => Err(Error::Http {
            status,
            body: r.text(),
        }),
    }
}

/// Send `req` logged in as `auth`. With a password, the printer's digest
/// challenge is fetched first with a small request, so a large upload is
/// sent once.
fn send(
    addr: SocketAddr,
    auth: &Auth,
    mut req: Request<'_>,
    timeout: Duration,
    progress: &Progress<'_>,
) -> Result<Response> {
    match auth {
        Auth::ApiKey(key) => req.headers.push(("X-Api-Key", key.clone())),
        Auth::Digest { user, password } => {
            let probe = http::send(addr, &Request::get("/api/version"), timeout)?;
            if probe.status == 401 {
                let challenge = probe
                    .header("www-authenticate")
                    .and_then(Challenge::parse)
                    .ok_or_else(|| {
                        Error::Protocol("the printer asked for a login it did not describe".into())
                    })?;
                let mut cnonce = [0u8; 8];
                crate::random::fill(&mut cnonce)?;
                let header = challenge.answer(user, password, req.method, req.path, &hex(&cnonce));
                req.headers.push(("Authorization", header));
            }
        }
    }
    http::send_with_progress(addr, &req, timeout, progress)
}

/// A `WWW-Authenticate: Digest …` challenge.
#[derive(Debug, Default, PartialEq)]
struct Challenge {
    realm: String,
    nonce: String,
    opaque: Option<String>,
    /// Whether `qop=auth` is offered.
    qop_auth: bool,
}

impl Challenge {
    fn parse(header: &str) -> Option<Self> {
        let rest = header.trim().strip_prefix("Digest")?.trim_start();
        let mut c = Challenge::default();
        for (k, v) in params(rest) {
            match k.to_ascii_lowercase().as_str() {
                "realm" => c.realm = v,
                "nonce" => c.nonce = v,
                "opaque" => c.opaque = Some(v),
                "qop" => c.qop_auth = v.split(',').any(|q| q.trim() == "auth"),
                "algorithm" if !v.eq_ignore_ascii_case("MD5") => return None,
                _ => {}
            }
        }
        (!c.nonce.is_empty()).then_some(c)
    }

    /// The `Authorization` header value (RFC 7616, MD5).
    fn answer(&self, user: &str, password: &str, method: &str, uri: &str, cnonce: &str) -> String {
        let h = |s: String| hex(&md5(s.as_bytes()));
        let ha1 = h(format!("{user}:{}:{password}", self.realm));
        let ha2 = h(format!("{method}:{uri}"));
        let nc = "00000001";
        let mut out = format!(
            "Digest username=\"{user}\", realm=\"{}\", nonce=\"{}\", uri=\"{uri}\", algorithm=MD5",
            self.realm, self.nonce
        );
        let response = if self.qop_auth {
            out.push_str(&format!(", qop=auth, nc={nc}, cnonce=\"{cnonce}\""));
            h(format!("{ha1}:{}:{nc}:{cnonce}:auth:{ha2}", self.nonce))
        } else {
            h(format!("{ha1}:{}:{ha2}", self.nonce))
        };
        out.push_str(&format!(", response=\"{response}\""));
        if let Some(o) = &self.opaque {
            out.push_str(&format!(", opaque=\"{o}\""));
        }
        out
    }
}

/// `key=value` and `key="quoted, value"` pairs separated by commas.
fn params(s: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut chars = s.chars().peekable();
    loop {
        while chars.peek().is_some_and(|c| *c == ',' || c.is_whitespace()) {
            chars.next();
        }
        let key: String = chars.by_ref().take_while(|c| *c != '=').collect();
        if key.is_empty() {
            return out;
        }
        let mut value = String::new();
        if chars.peek() == Some(&'"') {
            chars.next();
            while let Some(c) = chars.next() {
                match c {
                    '\\' => value.extend(chars.next()),
                    '"' => break,
                    c => value.push(c),
                }
            }
        } else {
            while let Some(c) = chars.peek().copied().filter(|c| *c != ',') {
                value.push(c);
                chars.next();
            }
        }
        out.push((key.trim().to_string(), value.trim().to_string()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    /// RFC 2617's worked example.
    #[test]
    fn digest_answer_matches_the_rfc_example() {
        let c = Challenge::parse(
            "Digest realm=\"testrealm@host.com\", qop=\"auth,auth-int\", \
             nonce=\"dcd98b7102dd2f0e8b11d0f600bfb0c093\", opaque=\"5ccc069c403ebaf9f0171e9517f40e41\"",
        )
        .unwrap();
        assert!(c.qop_auth);
        let a = c.answer(
            "Mufasa",
            "Circle Of Life",
            "GET",
            "/dir/index.html",
            "0a4f113b",
        );
        assert!(
            a.contains("response=\"6629fae49393a05397450978507c4ef1\""),
            "{a}"
        );
        assert!(a.contains("opaque=\"5ccc069c403ebaf9f0171e9517f40e41\""));
    }

    /// A stand-in printer: answers each connection with `replies` in turn
    /// and hands back what it was sent.
    fn printer(replies: Vec<String>) -> (SocketAddr, std::thread::JoinHandle<Vec<String>>) {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = l.local_addr().unwrap();
        let t = std::thread::spawn(move || {
            let mut seen = Vec::new();
            for reply in replies {
                let (mut s, _) = l.accept().unwrap();
                let mut raw = Vec::new();
                let mut buf = [0u8; 65536];
                // Read the head, then as much body as it announces.
                loop {
                    let n = s.read(&mut buf).unwrap();
                    raw.extend_from_slice(&buf[..n]);
                    let text = String::from_utf8_lossy(&raw).to_string();
                    if let Some(end) = text.find("\r\n\r\n") {
                        let len = text[..end]
                            .lines()
                            .find_map(|l| l.strip_prefix("Content-Length: "))
                            .map_or(0, |v| v.trim().parse::<usize>().unwrap());
                        if raw.len() >= end + 4 + len {
                            break;
                        }
                    }
                }
                seen.push(String::from_utf8_lossy(&raw).to_string());
                s.write_all(reply.as_bytes()).unwrap();
            }
            seen
        });
        (addr, t)
    }

    fn reply(status: &str, extra: &str, body: &str) -> String {
        format!(
            "HTTP/1.1 {status}\r\n{extra}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
    }

    #[test]
    fn check_and_upload_with_an_api_key_never_print() {
        let (addr, t) = printer(vec![
            reply(
                "200 OK",
                "",
                r#"{"api":"0.1","server":"1.8.1","text":"Prusa SLA SL1S 1.8.1"}"#,
            ),
            reply("201 Created", "", "{}"),
        ]);
        let auth = Auth::ApiKey("k3y".into());
        let v = check(addr, &auth, Duration::from_secs(5)).unwrap();
        assert_eq!(v.text, "Prusa SLA SL1S 1.8.1");
        upload(
            addr,
            &auth,
            "cat.sl1s",
            b"ZIPDATA",
            &Progress::none(),
            Duration::from_secs(5),
        )
        .unwrap();
        let seen = t.join().unwrap();
        assert!(seen[0].starts_with("GET /api/version") && seen[0].contains("X-Api-Key: k3y"));
        let up = &seen[1];
        assert!(up.starts_with("POST /api/files/local") && up.contains("X-Api-Key: k3y"));
        assert!(up.contains("name=\"print\"\r\n\r\nfalse\r\n"));
        assert!(up.contains("filename=\"cat.sl1s\"") && up.contains("ZIPDATA"));
    }

    #[test]
    fn a_password_login_answers_the_challenge_and_other_printers_are_refused() {
        let challenge =
            "WWW-Authenticate: Digest realm=\"Printer API\", nonce=\"abc\", qop=\"auth\"\r\n";
        let (addr, t) = printer(vec![
            reply("401 Unauthorized", challenge, ""),
            reply("200 OK", "", r#"{"api":"2.0","text":"OctoPrint 1.9"}"#),
        ]);
        let auth = Auth::Digest {
            user: "maker".into(),
            password: "pw".into(),
        };
        let e = check(addr, &auth, Duration::from_secs(5)).unwrap_err();
        assert!(e.to_string().contains("not a Prusa SL1"), "{e}");
        let seen = t.join().unwrap();
        assert!(!seen[0].contains("Authorization"));
        assert!(
            seen[1].contains("Authorization: Digest username=\"maker\", realm=\"Printer API\"")
        );
        assert!(seen[1].contains("qop=auth, nc=00000001"));
    }
}
