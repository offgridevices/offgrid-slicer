//! Network links to other resin printer brands: NanoDLP, Mango OS,
//! Photonic3D, Nova3D, Creality Halot and MKS, older ELEGOO Wi-Fi printers
//! (SDCP V1, see [`crate::sdcp_v1`]), and printers run by OctoPrint or
//! Klipper (Moonraker).
//!
//! For each brand: [`check`] that an address is that kind of printer, and
//! [`upload`] a print file to it. [`discover`] finds NanoDLP, Mango OS,
//! Photonic3D and Nova3D printers by SSDP, Halot printers by their UDP
//! broadcast and older ELEGOO printers by SDCP's; MKS, OctoPrint and Klipper printers can only be added by
//! address. OctoPrint and Klipper take an API key (`X-Api-Key`); the other
//! brands have no login.
//!
//! **Prints are never started from here.** Uploads only put the file on the
//! printer; nothing in this module sends a start, pause, resume or stop
//! command, and no upload sets a "print after upload" option. Prints are
//! started on the printer.
//!
//! | Brand | Port | Check | Upload |
//! |---|---|---|---|
//! | NanoDLP | 80 | `GET /json/db/machine.json` | `POST /plate/add` (form), then the plate list grows by one |
//! | Mango OS | 8080 | `GET /api/db` | `POST /api/file` (form) |
//! | Photonic3D | 9091 | `GET /services/settings/hostInformation` | `POST /services/printables/uploadPrintableFile/<name>` (raw), then listed |
//! | Nova3D | 8081 | `GET /setting/printerInfo` | `POST /file/upload/<name>` (raw) |
//! | Creality Halot | 18188 | WebSocket `VERSION_CHECK` | WebSocket `START_FILE`, `START_DATA`, 1 MiB qCompress packets, `CHECK_DATA` |
//! | MKS | 80 | `GET /upload` answers 500 or 409 | `POST /upload?X-Filename=<name>` (raw) |
//! | ELEGOO SDCP V1 | 3000 (UDP) | `M99999` answers protocol V1 | the printer fetches it ([`crate::sdcp_v1`]) |
//! | OctoPrint | 80 | `GET /api/version` | `POST /api/files/local` (form, `select` and `print` false) |
//! | Klipper (Moonraker) | 80 | `GET /server/info` | `POST /server/files/upload` (form, `root` gcodes, `print` false) |

use std::collections::HashSet;
use std::fmt::Display;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::error::{Error, Result};
use crate::http::Progress;
use crate::http::{self, Multipart, Request, Response};
use crate::ws::{self, Message, WsReader, WsWriter};
use rs_core::hash::{hex, md5};

/// A printer brand this module talks to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Brand {
    NanoDlp,
    MangoOs,
    Photonic,
    Nova3d,
    CrealityHalot,
    Mks,
    ElegooV1,
    OctoPrint,
    Klipper,
}

impl Brand {
    pub const ALL: [Brand; 9] = [
        Brand::NanoDlp,
        Brand::MangoOs,
        Brand::Photonic,
        Brand::Nova3d,
        Brand::CrealityHalot,
        Brand::Mks,
        Brand::ElegooV1,
        Brand::OctoPrint,
        Brand::Klipper,
    ];

    /// The name people know the brand by.
    pub fn name(self) -> &'static str {
        match self {
            Brand::NanoDlp => "NanoDLP",
            Brand::MangoOs => "Mango OS",
            Brand::Photonic => "Photonic3D",
            Brand::Nova3d => "Nova3D",
            Brand::CrealityHalot => "Creality Halot",
            Brand::Mks => "MKS",
            Brand::ElegooV1 => "Elegoo (older Wi-Fi)",
            Brand::OctoPrint => "OctoPrint",
            Brand::Klipper => "Klipper",
        }
    }

    /// The port the printer's link listens on.
    pub fn default_port(self) -> u16 {
        match self {
            // Mainsail and Fluidd serve Moonraker on the web port.
            Brand::NanoDlp | Brand::Mks | Brand::OctoPrint | Brand::Klipper => 80,
            Brand::MangoOs => 8080,
            Brand::Photonic => 9091,
            Brand::Nova3d => 8081,
            Brand::CrealityHalot => HALOT_PORT,
            Brand::ElegooV1 => crate::SDCP_DISCOVERY_PORT,
        }
    }

    /// A stable id for settings files.
    pub fn key(self) -> &'static str {
        match self {
            Brand::NanoDlp => "nanodlp",
            Brand::MangoOs => "mangoos",
            Brand::Photonic => "photonic",
            Brand::Nova3d => "nova3d",
            Brand::CrealityHalot => "halot",
            Brand::Mks => "mks",
            Brand::ElegooV1 => "elegoo_v1",
            Brand::OctoPrint => "octoprint",
            Brand::Klipper => "klipper",
        }
    }

    /// The printer takes an API key.
    pub fn has_api_key(self) -> bool {
        matches!(self, Brand::OctoPrint | Brand::Klipper)
    }

    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|b| b.key() == key)
    }
}

/// A printer [`discover`] found and confirmed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub brand: Brand,
    /// Where its link listens (the brand's port, or the one it announced).
    pub addr: SocketAddr,
    pub name: String,
}

/// Halot control WebSocket port.
const HALOT_PORT: u16 = 18188;
/// Halot discovery port (UDP).
const HALOT_DISCOVERY_PORT: u16 = 45454;
/// Halot upload packet size, before compression.
const HALOT_CHUNK: usize = 1024 * 1024;
/// Extra time the Halot takes to commit the file before acking the last
/// packet.
const HALOT_FINALIZE: Duration = Duration::from_secs(60);
/// Slowest transfer rate we wait for, in bytes per millisecond (100 kB/s).
const MIN_BYTES_PER_MS: u64 = 100;
/// SSDP multicast group.
const SSDP_ADDR: SocketAddr = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(239, 255, 255, 250)), 1900);
/// The SSDP search: every device and service.
const M_SEARCH: &[u8] = b"M-SEARCH * HTTP/1.1\r\nHOST: 239.255.255.250:1900\r\n\
    MAN: \"ssdp:discover\"\r\nMX: 2\r\nST: ssdp:all\r\n\r\n";
/// How long [`discover`] gives each answer to confirm what it is.
const CONFIRM_TIMEOUT: Duration = Duration::from_secs(3);

/// Ask the printer at `addr` what it is. Fails unless it answers like a
/// `brand` printer; otherwise returns its name (or a description when it
/// does not report one). `api_key` is sent to brands that take one
/// ([`Brand::has_api_key`]) when it is not empty.
pub fn check(brand: Brand, addr: SocketAddr, api_key: &str, timeout: Duration) -> Result<String> {
    let found = match brand {
        Brand::NanoDlp => get_json(addr, "/json/db/machine.json", timeout).and_then(|v| {
            v.get("Name")
                .and_then(Value::as_str)
                .map(|n| named(n, brand))
                .ok_or_else(|| Error::Protocol("no machine name".into()))
        }),
        Brand::MangoOs => get_json(addr, "/api/db", timeout).and_then(|v| {
            if v.get("status").and_then(Value::as_str) != Some("ok") {
                return Err(Error::Protocol("its database did not answer \"ok\"".into()));
            }
            let name = v.pointer("/payload/config/name").and_then(Value::as_str);
            Ok(named(name.unwrap_or_default(), brand))
        }),
        Brand::Photonic => {
            get_json(addr, "/services/settings/hostInformation", timeout).and_then(|v| {
                v.get("deviceName")
                    .and_then(Value::as_str)
                    .map(|n| named(n, brand))
                    .ok_or_else(|| Error::Protocol("no device name".into()))
            })
        }
        Brand::Nova3d => get_json(addr, "/setting/printerInfo", timeout).and_then(|v| {
            if v.get("error").is_some() || v.is_null() {
                return Err(Error::Protocol("it answered with an error".into()));
            }
            Ok(nova_name(&v))
        }),
        Brand::CrealityHalot => halot_version(addr, timeout),
        Brand::Mks => {
            // MKS boards refuse a GET on their upload address with 500 or
            // 409; anything else is some other web server.
            let r = http::send(addr, &Request::get("/upload"), timeout)?;
            match r.status {
                500 | 409 => Ok(brand.name().to_string()),
                status => Err(Error::Protocol(format!(
                    "GET /upload answered {status}, not 500 or 409"
                ))),
            }
        }
        Brand::ElegooV1 => elegoo_v1(addr, timeout).map(|p| p.name),
        Brand::OctoPrint => {
            let req = keyed(Request::get("/api/version"), api_key);
            ok_keyed(http::send(addr, &req, timeout)?)?
                .json()
                .and_then(|v| {
                    v.get("text")
                        .and_then(Value::as_str)
                        .filter(|t| t.contains("OctoPrint"))
                        .map(str::to_string)
                        .ok_or_else(|| Error::Protocol("no OctoPrint version".into()))
                })
        }
        Brand::Klipper => {
            let req = keyed(Request::get("/server/info"), api_key);
            ok_keyed(http::send(addr, &req, timeout)?)?
                .json()
                .and_then(|v| {
                    v.pointer("/result/moonraker_version")
                        .and_then(Value::as_str)
                        .map(|m| format!("Klipper (Moonraker {m})"))
                        .ok_or_else(|| Error::Protocol("no Moonraker version".into()))
                })
        }
    };
    found.map_err(|e| match e {
        Error::Http {
            status: 401 | 403, ..
        } => e,
        Error::Http { .. } | Error::Protocol(_) => not_a(brand, e),
        e => e,
    })
}

/// Put `bytes` on the printer as `name`, without printing it. `progress`
/// gets the share sent so far, 0.0 to 1.0. `timeout` bounds each exchange;
/// the file transfer also gets time for 100 kB/s. `api_key` is as for
/// [`check`].
pub fn upload(
    brand: Brand,
    addr: SocketAddr,
    api_key: &str,
    name: &str,
    bytes: &[u8],
    progress: &Progress<'_>,
    timeout: Duration,
) -> Result<()> {
    let name = clean_name(name)?;
    if bytes.is_empty() {
        return Err(Error::InvalidInput(
            "refusing to upload an empty file".into(),
        ));
    }
    match brand {
        Brand::NanoDlp => nanodlp_upload(addr, &name, bytes, None, progress, timeout),
        Brand::MangoOs => mango_upload(addr, &name, bytes, progress, timeout),
        Brand::Photonic => photonic_upload(addr, &name, bytes, progress, timeout),
        Brand::Nova3d => nova_upload(addr, &name, bytes, progress, timeout),
        Brand::CrealityHalot => halot_upload(addr, &name, bytes, progress, timeout),
        Brand::Mks => mks_upload(addr, &name, bytes, progress, timeout),
        Brand::ElegooV1 => {
            let p = elegoo_v1(addr, timeout)?;
            crate::sdcp_v1::upload(
                addr,
                &p.mainboard_id,
                &p.id,
                &name,
                bytes,
                progress,
                transfer_timeout(timeout, bytes.len()),
            )
        }
        Brand::OctoPrint | Brand::Klipper => {
            host_upload(brand, addr, api_key, &name, bytes, progress, timeout)
        }
    }
}

/// The resin profiles on a NanoDLP printer, as `(ProfileID, Title)`.
pub fn nanodlp_profiles(addr: SocketAddr, timeout: Duration) -> Result<Vec<(i64, String)>> {
    let v = get_json(addr, "/json/db/profiles.json", timeout)?;
    let list = v
        .as_array()
        .ok_or_else(|| Error::Protocol("the profile list is not a list".into()))?;
    Ok(list
        .iter()
        .filter_map(|p| {
            let id = p.get("ProfileID")?.as_i64()?;
            let title = p.get("Title").and_then(Value::as_str).unwrap_or_default();
            Some((id, title.to_string()))
        })
        .collect())
}

/// [`upload`] to NanoDLP with a chosen resin profile. With `None` the
/// `ProfileID` field is left out and the printer uses its own choice.
pub fn upload_nanodlp(
    addr: SocketAddr,
    name: &str,
    bytes: &[u8],
    profile: Option<i64>,
    progress: &Progress<'_>,
    timeout: Duration,
) -> Result<()> {
    let name = clean_name(name)?;
    if bytes.is_empty() {
        return Err(Error::InvalidInput(
            "refusing to upload an empty file".into(),
        ));
    }
    nanodlp_upload(addr, &name, bytes, profile, progress, timeout)
}

/// Find printers of every brand except MKS, waiting `timeout` for answers
/// and up to 3 s more to confirm each one.
pub fn discover(timeout: Duration) -> Vec<Found> {
    let ssdp = std::thread::spawn(move || ssdp_search(SSDP_ADDR, timeout));
    let sdcp = std::thread::spawn(move || {
        crate::discover_with(&crate::DiscoveryOptions {
            timeout,
            mdns: false,
            ..Default::default()
        })
    });
    let halot = std::thread::spawn(move || {
        let mut targets: Vec<IpAddr> = crate::broadcast_addresses()
            .into_iter()
            .map(IpAddr::V4)
            .collect();
        targets.push(IpAddr::V4(Ipv4Addr::BROADCAST));
        halot_udp(&targets, HALOT_DISCOVERY_PORT, timeout)
    });
    let mut candidates: Vec<(Brand, SocketAddr, Option<String>)> = ssdp
        .join()
        .unwrap_or_default()
        .into_iter()
        .map(|(brand, addr)| (brand, addr, None))
        .collect();
    for p in sdcp.join().unwrap_or_default() {
        if p.protocol == crate::Protocol::SdcpV1 {
            let addr = SocketAddr::new(p.ip, crate::SDCP_DISCOVERY_PORT);
            let name = Some(p.name).filter(|n| !n.trim().is_empty());
            candidates.push((Brand::ElegooV1, addr, name));
        }
    }
    for reply in halot.join().unwrap_or_default() {
        let addr = SocketAddr::new(reply.ip, HALOT_PORT);
        candidates.push((
            Brand::CrealityHalot,
            addr,
            Some(halot_model_name(&reply.model)),
        ));
    }
    let checks: Vec<_> = candidates
        .into_iter()
        .map(|(brand, addr, name)| {
            std::thread::spawn(move || {
                let description = check(brand, addr, "", CONFIRM_TIMEOUT).ok()?;
                Some(Found {
                    brand,
                    addr,
                    name: name.unwrap_or(description),
                })
            })
        })
        .collect();
    let mut found: Vec<Found> = Vec::new();
    for f in checks.into_iter().filter_map(|c| c.join().ok().flatten()) {
        if !found.iter().any(|g| g.addr.ip() == f.addr.ip()) {
            found.push(f);
        }
    }
    found
}

// ---------------------------------------------------------------- HTTP brands

fn nanodlp_upload(
    addr: SocketAddr,
    name: &str,
    bytes: &[u8],
    profile: Option<i64>,
    progress: &Progress<'_>,
    timeout: Duration,
) -> Result<()> {
    let before = nanodlp_plate_count(addr, timeout)?;
    let mut form = Multipart::new()?;
    form.file("ZipFile", name, bytes);
    form.text("Path", name);
    if let Some(id) = profile {
        form.text("ProfileID", &id.to_string());
    }
    let (content_type, body) = form.finish();
    let req = Request::post("/plate/add", content_type, &body);
    let r = http::send_with_progress(addr, &req, transfer_timeout(timeout, body.len()), progress)?;
    // The printer answers with a redirect to its plate list.
    if !(200..400).contains(&r.status) {
        return Err(http_error(r));
    }
    if nanodlp_plate_count(addr, timeout)? != before + 1 {
        return Err(Error::Upload(format!(
            "the printer did not add {name} as a plate"
        )));
    }
    Ok(())
}

fn nanodlp_plate_count(addr: SocketAddr, timeout: Duration) -> Result<usize> {
    get_json(addr, "/json/db/plates.json", timeout)?
        .as_array()
        .map(Vec::len)
        .ok_or_else(|| Error::Protocol("the plate list is not a list".into()))
}

fn mango_upload(
    addr: SocketAddr,
    name: &str,
    bytes: &[u8],
    progress: &Progress<'_>,
    timeout: Duration,
) -> Result<()> {
    let mut form = Multipart::new()?;
    form.file("uploadfile", name, bytes);
    form.text("name", stem(name));
    let (content_type, body) = form.finish();
    let req = Request::post("/api/file", content_type, &body);
    let r = ok(http::send_with_progress(
        addr,
        &req,
        transfer_timeout(timeout, body.len()),
        progress,
    )?)?;
    let v = r.json()?;
    let registered = v.get("status").and_then(Value::as_str) == Some("ok")
        && v.pointer("/payload/id").is_some_and(|id| !id.is_null());
    if !registered {
        return Err(Error::Upload(format!(
            "the printer did not register {name}: {}",
            r.text()
        )));
    }
    Ok(())
}

fn photonic_upload(
    addr: SocketAddr,
    name: &str,
    bytes: &[u8],
    progress: &Progress<'_>,
    timeout: Duration,
) -> Result<()> {
    let path = format!("/services/printables/uploadPrintableFile/{}", encode(name));
    let req = Request::post(&path, "application/octet-stream".into(), bytes);
    ok(http::send_with_progress(
        addr,
        &req,
        transfer_timeout(timeout, bytes.len()),
        progress,
    )?)?;
    let list = get_json(addr, "/services/printables/list", timeout)?;
    let listed = list.as_array().is_some_and(|l| {
        l.iter()
            .any(|p| p.get("name").and_then(Value::as_str) == Some(stem(name)))
    });
    if !listed {
        return Err(Error::Upload(format!(
            "the printer did not list {name} after the upload"
        )));
    }
    Ok(())
}

fn nova_upload(
    addr: SocketAddr,
    name: &str,
    bytes: &[u8],
    progress: &Progress<'_>,
    timeout: Duration,
) -> Result<()> {
    let path = format!("/file/upload/{}", encode(name));
    let req = Request::post(&path, "application/octet-stream".into(), bytes);
    let r = ok(http::send_with_progress(
        addr,
        &req,
        transfer_timeout(timeout, bytes.len()),
        progress,
    )?)?;
    if !truthy(&r.json()?) {
        return Err(Error::Upload(format!(
            "the printer did not take {name}: {}",
            r.text()
        )));
    }
    Ok(())
}

fn mks_upload(
    addr: SocketAddr,
    name: &str,
    bytes: &[u8],
    progress: &Progress<'_>,
    timeout: Duration,
) -> Result<()> {
    let path = format!("/upload?X-Filename={}", encode(name));
    // MKS boards ignore the content type.
    let req = Request::post(&path, "application/json".into(), bytes);
    ok(http::send_with_progress(
        addr,
        &req,
        transfer_timeout(timeout, bytes.len()),
        progress,
    )?)
    .map(|_| ())
}

// ------------------------------------------------------ ELEGOO SDCP V1

/// The SDCP printer at `addr`, if it speaks V1; its name is the printer's
/// own, else its model's.
fn elegoo_v1(addr: SocketAddr, timeout: Duration) -> Result<crate::DiscoveredPrinter> {
    let mut p = crate::probe_addr(addr, timeout).map_err(|e| match e {
        Error::Timeout(_) => Error::Protocol("no answer to M99999".into()),
        e => e,
    })?;
    if p.protocol != crate::Protocol::SdcpV1 {
        // An ELEGOO printer, but not this link's: say which to use.
        return Err(Error::InvalidInput(format!(
            "this Elegoo printer uses the newer Wi-Fi link (SDCP {}): connect to it under \
             Printers on this network",
            p.protocol_version
        )));
    }
    if p.name.trim().is_empty() {
        p.name = named(&p.machine_name, Brand::ElegooV1);
    }
    Ok(p)
}

// ------------------------------------------------- OctoPrint and Klipper

/// Put the file in OctoPrint's or Moonraker's storage. Both are asked
/// outright not to select or print it.
fn host_upload(
    brand: Brand,
    addr: SocketAddr,
    api_key: &str,
    name: &str,
    bytes: &[u8],
    progress: &Progress<'_>,
    timeout: Duration,
) -> Result<()> {
    let mut form = Multipart::new()?;
    let path = if brand == Brand::Klipper {
        form.text("root", "gcodes");
        "/server/files/upload"
    } else {
        form.text("select", "false");
        "/api/files/local"
    };
    form.text("print", "false");
    form.file("file", name, bytes);
    let (content_type, body) = form.finish();
    let req = keyed(Request::post(path, content_type, &body), api_key);
    ok_keyed(http::send_with_progress(
        addr,
        &req,
        transfer_timeout(timeout, body.len()),
        progress,
    )?)?;
    Ok(())
}

/// `req` with the API key, when there is one.
fn keyed<'a>(mut req: Request<'a>, api_key: &str) -> Request<'a> {
    let key = api_key.trim();
    if !key.is_empty() {
        req.headers.push(("X-Api-Key", key.to_string()));
    }
    req
}

/// [`ok`] for printers that take an API key: a refused login says so.
fn ok_keyed(r: Response) -> Result<Response> {
    match r.status {
        401 | 403 => Err(Error::Http {
            status: r.status,
            body: "the printer refused the API key: check it in the printer's settings".into(),
        }),
        _ => ok(r),
    }
}

fn get_json(addr: SocketAddr, path: &str, timeout: Duration) -> Result<Value> {
    ok(http::send(addr, &Request::get(path), timeout)?)?.json()
}

fn ok(r: Response) -> Result<Response> {
    if r.is_success() {
        Ok(r)
    } else {
        Err(http_error(r))
    }
}

fn http_error(r: Response) -> Error {
    let mut body = r.text();
    if body.len() > 300 {
        let cut = (0..=300)
            .rev()
            .find(|i| body.is_char_boundary(*i))
            .unwrap_or(0);
        body.truncate(cut);
        body.push('…');
    }
    match r.status {
        401 | 403 => Error::Http {
            status: r.status,
            body: "the printer asks for a login, which this link does not support".into(),
        },
        status => Error::Http { status, body },
    }
}

fn not_a(brand: Brand, why: impl Display) -> Error {
    Error::Protocol(format!(
        "it does not answer as {} printers do ({why})",
        brand.name()
    ))
}

/// The printer's own name, or the brand's when it gave none.
fn named(name: &str, brand: Brand) -> String {
    let name = name.trim();
    if name.is_empty() {
        brand.name().to_string()
    } else {
        name.to_string()
    }
}

/// Nova3D's printer info: a bare name, or an object holding one.
fn nova_name(v: &Value) -> String {
    let name = match v {
        Value::String(s) => Some(s.as_str()),
        Value::Object(o) => ["name", "printerName", "machineName", "deviceName", "model"]
            .iter()
            .find_map(|k| o.get(*k).and_then(Value::as_str)),
        _ => None,
    };
    named(name.unwrap_or_default(), Brand::Nova3d)
}

/// Time for one upload exchange: `timeout`, plus the transfer at 100 kB/s.
fn transfer_timeout(timeout: Duration, len: usize) -> Duration {
    timeout + Duration::from_millis(len as u64 / MIN_BYTES_PER_MS)
}

/// A file name safe in paths, form fields and JSON.
fn clean_name(name: &str) -> Result<String> {
    let name: String = name
        .chars()
        .filter(|c| !matches!(c, '"' | '\\' | '/') && !c.is_control())
        .collect();
    let name = name.trim();
    if name.is_empty() {
        return Err(Error::InvalidInput("the file needs a name".into()));
    }
    Ok(name.to_string())
}

/// `name` without its extension.
fn stem(name: &str) -> &str {
    match name.rsplit_once('.') {
        Some((stem, _)) if !stem.is_empty() => stem,
        _ => name,
    }
}

/// Percent-encode everything but RFC 3986's unreserved characters.
fn encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// JavaScript truthiness, which is what Nova3D's reply was judged by.
fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(_) | Value::Object(_) => true,
    }
}

// ---------------------------------------------------------------- Halot

/// One control WebSocket to a Halot: JSON text messages with a `cmd`,
/// binary messages carrying file data.
struct HalotLink {
    reader: WsReader,
    writer: WsWriter,
}

impl HalotLink {
    fn open(addr: SocketAddr, timeout: Duration) -> Result<Self> {
        let (reader, writer) = ws::connect(addr, "/", timeout)?;
        Ok(Self { reader, writer })
    }

    fn send(&mut self, message: &Value) -> Result<()> {
        self.writer.send_text(&message.to_string())
    }

    /// Wait until `deadline` for a message `want` accepts; others are
    /// dropped (the printer also pushes status reports).
    fn wait(
        &mut self,
        deadline: Instant,
        what: &str,
        mut want: impl FnMut(&Value) -> bool,
    ) -> Result<Value> {
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(Error::Timeout(format!("waiting for {what}")));
            }
            match self.reader.poll(left)? {
                Some(Message::Text(text)) => {
                    if let Ok(v) = serde_json::from_str::<Value>(&text)
                        && want(&v)
                    {
                        return Ok(v);
                    }
                }
                Some(Message::Ping(p)) => self.writer.send_pong(&p)?,
                Some(Message::Close(_)) => return Err(Error::Disconnected),
                _ => {}
            }
        }
    }

    /// Send `{cmd}` (plus `extra` fields) and wait for the reply echoing it.
    fn request(&mut self, cmd: &str, extra: Value, timeout: Duration) -> Result<Value> {
        let mut message = json!({ "cmd": cmd });
        if let (Some(m), Value::Object(extra)) = (message.as_object_mut(), extra) {
            m.extend(extra);
        }
        self.send(&message)?;
        self.wait(Instant::now() + timeout, cmd, |m| is_cmd(m, cmd))
    }
}

impl Drop for HalotLink {
    fn drop(&mut self) {
        self.writer.close();
    }
}

fn is_cmd(m: &Value, cmd: &str) -> bool {
    m.get("cmd").and_then(Value::as_str) == Some(cmd)
}

fn halot_version(addr: SocketAddr, timeout: Duration) -> Result<String> {
    let mut link = HalotLink::open(addr, timeout)?;
    link.send(&json!({ "cmd": "VERSION_CHECK" }))?;
    let reply = link.wait(Instant::now() + timeout, "the version check", |m| {
        m.get("version").is_some()
    })?;
    let version = match &reply["version"] {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    };
    Ok(format!("Creality Halot, firmware {version}"))
}

fn halot_upload(
    addr: SocketAddr,
    name: &str,
    bytes: &[u8],
    progress: &Progress<'_>,
    timeout: Duration,
) -> Result<()> {
    // The firmware discards a file whose name has a space in it.
    let remote = name.split_whitespace().collect::<Vec<_>>().join("_");
    let mut link = HalotLink::open(addr, timeout)?;

    // START_FILE is refused unless the printer is idle; say why up front.
    let status = link.request("GET_PRINT_STATUS", json!({}), timeout)?;
    let state = status["printStatus"].as_str().unwrap_or_default();
    if state != "PRINT_GENERAL" {
        return Err(Error::Upload(format!(
            "the printer is not idle ({state}); clear the last print on the printer first"
        )));
    }
    // A transfer left half done makes START_FILE answer with the old file.
    let _ = link.request("CANCEL_FILE", json!({}), timeout);

    // The size must be a string: the firmware reads a JSON number as empty.
    let size = bytes.len().to_string();
    let reply = link.request(
        "START_FILE",
        json!({ "filename": remote, "size": size, "md5": hex(&md5(bytes)) }),
        timeout,
    )?;
    if js_number(&reply["errorcode"]) != Some(0.0) {
        return Err(Error::Upload(format!(
            "the printer refused the file (errorcode {}); it takes files only when idle",
            reply["errorcode"]
        )));
    }
    let echoed = match &reply["size"] {
        Value::String(s) => *s == size,
        Value::Number(n) => n.as_u64() == Some(bytes.len() as u64),
        _ => false,
    };
    if !echoed {
        return Err(Error::Upload(format!(
            "the printer did not register the file size ({})",
            reply["size"]
        )));
    }

    let sent = halot_stream(&mut link, bytes, progress, timeout);
    if sent.is_err() {
        // Drop the half-written file so the next upload starts clean.
        let _ = link.request("CANCEL_FILE", json!({}), timeout);
    }
    sent
}

/// `START_DATA`, then the file in 1 MiB qCompress packets, each acked with
/// the total received so far before the next goes; then the printer's file
/// check.
fn halot_stream(
    link: &mut HalotLink,
    bytes: &[u8],
    progress: &Progress<'_>,
    timeout: Duration,
) -> Result<()> {
    link.send(&json!({ "cmd": "START_DATA" }))?;
    let total = bytes.len();
    let mut file_check: Option<Value> = None;
    let mut offset = 0;
    while offset < total {
        let end = (offset + HALOT_CHUNK).min(total);
        let packet = qcompress(&bytes[offset..end]);
        // The last ack only comes once the file is committed to flash.
        let finalize = if end == total {
            HALOT_FINALIZE
        } else {
            Duration::ZERO
        };
        let wait = transfer_timeout(timeout, packet.len()) + finalize;
        link.writer.send_binary(&packet)?;
        let ack = link.wait(Instant::now() + wait, "the printer's receipt", |m| {
            if is_file_check(m) {
                file_check = Some(m.clone());
                return false;
            }
            is_cmd(m, "START_DATA") && received(m).is_some_and(|r| r >= end as u64)
        })?;
        if received(&ack) != Some(end as u64) {
            return Err(Error::Upload(format!(
                "the printer acknowledged {} bytes instead of {end}",
                ack["received"]
            )));
        }
        progress.at(end as f64 / total as f64)?;
        offset = end;
    }
    // The printer pushes `{checkstate}` once the file is kept. Its absence
    // is tolerated: the final ack already confirmed every byte.
    let file_check = file_check.or_else(|| {
        link.wait(Instant::now() + timeout, "the file check", is_file_check)
            .ok()
    });
    match file_check {
        Some(c) if js_number(&c["checkstate"]) != Some(1.0) => Err(Error::Upload(format!(
            "the printer discarded the received file (checkstate {})",
            c["checkstate"]
        ))),
        _ => Ok(()),
    }
}

fn is_file_check(m: &Value) -> bool {
    is_cmd(m, "CHECK_DATA") && m.get("checkstate").is_some()
}

/// The cumulative byte count in a `START_DATA` ack.
fn received(m: &Value) -> Option<u64> {
    match m.get("received")? {
        Value::String(s) => s.trim().parse().ok(),
        Value::Number(n) => n.as_u64(),
        _ => None,
    }
}

/// A number the way JavaScript's `Number()` reads it (the printer sends
/// numbers as strings).
fn js_number(v: &Value) -> Option<f64> {
    match v {
        Value::Null => Some(0.0),
        Value::Bool(b) => Some(f64::from(u8::from(*b))),
        Value::Number(n) => n.as_f64(),
        Value::String(s) if s.trim().is_empty() => Some(0.0),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    }
}

/// Qt `qCompress` format: the uncompressed length as a big-endian u32, then
/// a zlib stream.
fn qcompress(data: &[u8]) -> Vec<u8> {
    let zlib = miniz_oxide::deflate::compress_to_vec_zlib(data, 6);
    let mut out = Vec::with_capacity(4 + zlib.len());
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(&zlib);
    out
}

// ---------------------------------------------------------------- discovery

/// One Halot discovery answer.
#[derive(Debug, Clone, PartialEq, Eq)]
struct HalotReply {
    ip: IpAddr,
    id: String,
    model: String,
}

/// `"20001\t<id>\t<model>\t…"` → `(id, model)`.
fn parse_halot_reply(text: &str) -> Option<(String, String)> {
    let mut fields = text.split('\t');
    if fields.next()? != "20001" {
        return None;
    }
    let id = fields.next().unwrap_or_default().trim().to_string();
    let model = fields.next().unwrap_or_default().trim().to_string();
    Some((id, model))
}

fn halot_model_name(model: &str) -> String {
    match model {
        "R012" => "Halot X1 Max".into(),
        "R013" => "Halot X1 Neo".into(),
        "" => "Halot".into(),
        other => format!("Halot {other}"),
    }
}

/// Send `"10001\t<our port>"` to `targets` on `port` once a second; Halots
/// answer to the sender's address on that port.
fn halot_udp(targets: &[IpAddr], port: u16, timeout: Duration) -> Vec<HalotReply> {
    let mut found = Vec::new();
    let Ok(socket) = udp_socket(targets) else {
        return found;
    };
    let Ok(local) = socket.local_addr() else {
        return found;
    };
    let request = format!("10001\t{}", local.port());
    let mut seen = HashSet::new();
    let mut buf = [0u8; 2048];
    udp_loop(
        &socket,
        timeout,
        Duration::from_secs(1),
        |socket| {
            for t in targets {
                let _ = socket.send_to(request.as_bytes(), SocketAddr::new(*t, port));
            }
        },
        &mut buf,
        |data, from| {
            if let Some((id, model)) = parse_halot_reply(&String::from_utf8_lossy(data))
                && seen.insert(from.ip())
            {
                found.push(HalotReply {
                    ip: from.ip(),
                    id,
                    model,
                });
            }
        },
    );
    found
}

/// Send an SSDP `ssdp:all` search to `target` (the multicast group, or one
/// address) twice, and collect printers among the answers.
fn ssdp_search(target: SocketAddr, timeout: Duration) -> Vec<(Brand, SocketAddr)> {
    let mut found = Vec::new();
    let Ok(socket) = udp_socket(&[target.ip()]) else {
        return found;
    };
    let _ = socket.set_multicast_ttl_v4(2);
    let mut sends = 0;
    let mut buf = vec![0u8; 8192];
    udp_loop(
        &socket,
        timeout,
        Duration::from_secs(1),
        |socket| {
            if sends < 2 {
                sends += 1;
                let _ = socket.send_to(M_SEARCH, target);
            }
        },
        &mut buf,
        |data, from| {
            if let Some(hit) = ssdp_match(&String::from_utf8_lossy(data), from.ip())
                && !found.contains(&hit)
            {
                found.push(hit);
            }
        },
    );
    found
}

/// A UDP socket for talking to `targets`: loopback only in tests.
fn udp_socket(targets: &[IpAddr]) -> std::io::Result<UdpSocket> {
    let bind: SocketAddr = if targets.iter().all(IpAddr::is_loopback) {
        (Ipv4Addr::LOCALHOST, 0).into()
    } else {
        (Ipv4Addr::UNSPECIFIED, 0).into()
    };
    let socket = UdpSocket::bind(bind)?;
    socket.set_broadcast(true)?;
    Ok(socket)
}

/// Until `timeout`: call `send` every `every`, and `receive` with each
/// datagram. Socket errors end the loop early.
fn udp_loop(
    socket: &UdpSocket,
    timeout: Duration,
    every: Duration,
    mut send: impl FnMut(&UdpSocket),
    buf: &mut [u8],
    mut receive: impl FnMut(&[u8], SocketAddr),
) {
    let deadline = Instant::now() + timeout;
    let mut next_send = Instant::now();
    loop {
        let now = Instant::now();
        if now >= deadline {
            return;
        }
        if now >= next_send {
            send(socket);
            next_send = now + every;
        }
        let wait = deadline
            .min(next_send)
            .saturating_duration_since(Instant::now());
        if socket
            .set_read_timeout(Some(wait.max(Duration::from_millis(1))))
            .is_err()
        {
            return;
        }
        match socket.recv_from(buf) {
            Ok((n, from)) => receive(&buf[..n], from),
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::WouldBlock
                        | std::io::ErrorKind::TimedOut
                        | std::io::ErrorKind::Interrupted
                        | std::io::ErrorKind::ConnectionReset
                        | std::io::ErrorKind::ConnectionRefused
                ) => {}
            Err(_) => return,
        }
    }
}

/// Which printer an SSDP answer from `from` announces, and where its link
/// listens. Matches the headers: `SERVER` containing
/// `mangoOS`, `nanodlp` (any case) or `RKDLNALib`, or `ST` containing
/// `3DPrinterHost`.
fn ssdp_match(text: &str, from: IpAddr) -> Option<(Brand, SocketAddr)> {
    let mut lines = text.split("\r\n").flat_map(|l| l.split('\n'));
    if !lines.next()?.starts_with("HTTP/1.") {
        return None;
    }
    let headers: Vec<(String, &str)> = lines
        .filter_map(|l| l.split_once(':'))
        .map(|(k, v)| (k.trim().to_ascii_uppercase(), v.trim()))
        .collect();
    let header = |name: &str| {
        headers
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| *v)
            .unwrap_or_default()
    };
    let server = header("SERVER");
    let brand = if server.contains("mangoOS") {
        Brand::MangoOs
    } else if server.to_ascii_lowercase().contains("nanodlp") {
        Brand::NanoDlp
    } else if header("ST").contains("3DPrinterHost") {
        Brand::Photonic
    } else if server.contains("RKDLNALib") {
        Brand::Nova3d
    } else {
        return None;
    };
    let (ip, port) = location_host(header("LOCATION")).unwrap_or((from, None));
    // NanoDLP is reached on the port it announces; the others on their own.
    let port = match brand {
        Brand::NanoDlp => port.unwrap_or(brand.default_port()),
        _ => brand.default_port(),
    };
    Some((brand, SocketAddr::new(ip, port)))
}

/// The address and port in an `http://host[:port]/…` URL, when the host is
/// an IP address.
fn location_host(url: &str) -> Option<(IpAddr, Option<u16>)> {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let authority = rest.split(['/', '?', '#']).next()?;
    let authority = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    if let Some(v6) = authority.strip_prefix('[') {
        let (ip, after) = v6.split_once(']')?;
        let port = after.strip_prefix(':').and_then(|p| p.parse().ok());
        return Some((ip.parse().ok()?, port));
    }
    let (host, port) = match authority.split_once(':') {
        Some((h, p)) => (h, p.parse().ok()),
        None => (authority, None),
    };
    Some((host.parse().ok()?, port))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ws::{OP_BINARY, OP_CLOSE, OP_TEXT, accept_for, decode_frame, encode_frame};
    use std::cell::Cell;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::thread::JoinHandle;

    const T: Duration = Duration::from_secs(5);

    /// A stand-in HTTP printer: answers each connection with `replies` in
    /// turn and hands back the raw requests.
    fn printer(replies: Vec<String>) -> (SocketAddr, JoinHandle<Vec<Vec<u8>>>) {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = l.local_addr().unwrap();
        let t = std::thread::spawn(move || {
            let mut seen = Vec::new();
            for reply in replies {
                let (mut s, _) = l.accept().unwrap();
                s.set_read_timeout(Some(T)).unwrap();
                let mut raw = Vec::new();
                let mut buf = [0u8; 65536];
                loop {
                    let n = s.read(&mut buf).unwrap();
                    raw.extend_from_slice(&buf[..n]);
                    if let Some(end) = http::find(&raw, b"\r\n\r\n") {
                        let head = String::from_utf8_lossy(&raw[..end]).to_string();
                        let len = head
                            .lines()
                            .find_map(|l| l.strip_prefix("Content-Length: "))
                            .map_or(0, |v| v.trim().parse::<usize>().unwrap());
                        if raw.len() >= end + 4 + len {
                            break;
                        }
                    }
                }
                seen.push(raw);
                s.write_all(reply.as_bytes()).unwrap();
            }
            seen
        });
        (addr, t)
    }

    fn reply(status: &str, body: &str) -> String {
        format!(
            "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
    }

    fn text(raw: &[u8]) -> String {
        String::from_utf8_lossy(raw).into_owned()
    }

    fn body(raw: &[u8]) -> &[u8] {
        &raw[http::find(raw, b"\r\n\r\n").unwrap() + 4..]
    }

    /// Records the last progress value.
    fn last_progress() -> Cell<f64> {
        Cell::new(-1.0)
    }

    fn assert_refused(e: Error, brand: Brand) {
        let msg = e.to_string();
        assert!(
            msg.contains(&format!("does not answer as {} printers do", brand.name())),
            "{msg}"
        );
    }

    #[test]
    fn brand_keys_are_stable_and_unique() {
        for b in Brand::ALL {
            assert_eq!(Brand::from_key(b.key()), Some(b));
        }
        let keys: HashSet<_> = Brand::ALL.iter().map(|b| b.key()).collect();
        assert_eq!(keys.len(), Brand::ALL.len());
        assert_eq!(Brand::from_key("nanodlp"), Some(Brand::NanoDlp));
        assert_eq!(Brand::from_key("octoprint"), Some(Brand::OctoPrint));
        assert_eq!(Brand::from_key("ctb"), None);
        assert_eq!(Brand::CrealityHalot.default_port(), 18188);
        assert_eq!(Brand::Photonic.default_port(), 9091);
    }

    #[test]
    fn nanodlp_check_and_upload() {
        let (addr, t) = printer(vec![
            reply("200 OK", r#"{"Name":"Lab DLP","ProjectorWidth":1920}"#),
            reply("200 OK", "<html>router</html>"),
            reply("200 OK", r#"[{"PlateID":4}]"#),
            "HTTP/1.1 302 Found\r\nLocation: /plates\r\nContent-Length: 0\r\n\r\n".into(),
            reply("200 OK", r#"[{"PlateID":5},{"PlateID":4}]"#),
        ]);
        assert_eq!(check(Brand::NanoDlp, addr, "", T).unwrap(), "Lab DLP");
        assert_refused(
            check(Brand::NanoDlp, addr, "", T).unwrap_err(),
            Brand::NanoDlp,
        );
        let p = last_progress();
        upload(
            Brand::NanoDlp,
            addr,
            "",
            "cat.zip",
            b"ZIPDATA",
            &Progress::report(&|f| p.set(f)),
            T,
        )
        .unwrap();
        assert_eq!(p.get(), 1.0);
        let seen = t.join().unwrap();
        assert!(text(&seen[0]).starts_with("GET /json/db/machine.json HTTP/1.1"));
        assert!(text(&seen[2]).starts_with("GET /json/db/plates.json "));
        let up = text(&seen[3]);
        assert!(up.starts_with("POST /plate/add HTTP/1.1"), "{up}");
        assert!(up.contains("Content-Type: multipart/form-data; boundary="));
        assert!(up.contains("name=\"ZipFile\"; filename=\"cat.zip\""));
        assert!(up.contains("\r\n\r\nZIPDATA\r\n"));
        assert!(up.contains("name=\"Path\"\r\n\r\ncat.zip\r\n"));
        assert!(!up.contains("ProfileID"));
        assert!(text(&seen[4]).starts_with("GET /json/db/plates.json "));
    }

    #[test]
    fn nanodlp_upload_with_a_profile_fails_when_no_plate_appears() {
        let (addr, t) = printer(vec![
            reply("200 OK", r#"[{"ProfileID":3,"Title":"Grey"}]"#),
            reply("200 OK", "[]"),
            reply("303 See Other", ""),
            reply("200 OK", "[]"),
        ]);
        assert_eq!(
            nanodlp_profiles(addr, T).unwrap(),
            [(3, "Grey".to_string())]
        );
        let e = upload_nanodlp(addr, "cat.zip", b"Z", Some(3), &Progress::none(), T).unwrap_err();
        assert!(e.to_string().contains("did not add cat.zip"), "{e}");
        let seen = t.join().unwrap();
        assert!(text(&seen[2]).contains("name=\"ProfileID\"\r\n\r\n3\r\n"));
    }

    #[test]
    fn mango_check_and_upload() {
        let (addr, t) = printer(vec![
            reply(
                "200 OK",
                r#"{"status":"ok","payload":{"config":{"name":"Mango 1"}}}"#,
            ),
            reply("200 OK", r#"{"status":"error"}"#),
            reply("200 OK", r#"{"status":"ok","payload":{"id":7}}"#),
            reply("200 OK", r#"{"status":"error","payload":{}}"#),
        ]);
        assert_eq!(check(Brand::MangoOs, addr, "", T).unwrap(), "Mango 1");
        assert_refused(
            check(Brand::MangoOs, addr, "", T).unwrap_err(),
            Brand::MangoOs,
        );
        upload(
            Brand::MangoOs,
            addr,
            "",
            "cat.zip",
            b"ZIPDATA",
            &Progress::none(),
            T,
        )
        .unwrap();
        let e = upload(
            Brand::MangoOs,
            addr,
            "",
            "dog.zip",
            b"Z",
            &Progress::none(),
            T,
        )
        .unwrap_err();
        assert!(e.to_string().contains("did not register dog.zip"), "{e}");
        let seen = t.join().unwrap();
        assert!(text(&seen[0]).starts_with("GET /api/db HTTP/1.1"));
        let up = text(&seen[2]);
        assert!(up.starts_with("POST /api/file HTTP/1.1"), "{up}");
        assert!(up.contains("name=\"uploadfile\"; filename=\"cat.zip\""));
        assert!(up.contains("\r\n\r\nZIPDATA\r\n"));
        assert!(up.contains("name=\"name\"\r\n\r\ncat\r\n"));
    }

    #[test]
    fn photonic_check_and_upload() {
        let (addr, t) = printer(vec![
            reply("200 OK", r#"{"deviceName":"Photon Lab"}"#),
            reply("404 Not Found", "nope"),
            reply("200 OK", ""),
            reply("200 OK", r#"[{"name":"my cat","extension":"zip"}]"#),
        ]);
        assert_eq!(check(Brand::Photonic, addr, "", T).unwrap(), "Photon Lab");
        assert_refused(
            check(Brand::Photonic, addr, "", T).unwrap_err(),
            Brand::Photonic,
        );
        upload(
            Brand::Photonic,
            addr,
            "",
            "my cat.zip",
            b"\x00RAW\xff",
            &Progress::none(),
            T,
        )
        .unwrap();
        let seen = t.join().unwrap();
        assert!(text(&seen[0]).starts_with("GET /services/settings/hostInformation "));
        let up = text(&seen[2]);
        assert!(
            up.starts_with("POST /services/printables/uploadPrintableFile/my%20cat.zip HTTP/1.1"),
            "{up}"
        );
        assert!(up.contains("Content-Type: application/octet-stream\r\n"));
        assert_eq!(body(&seen[2]), b"\x00RAW\xff");
        assert!(text(&seen[3]).starts_with("GET /services/printables/list "));
    }

    #[test]
    fn nova_check_and_upload() {
        let (addr, t) = printer(vec![
            reply("200 OK", r#"{"name":"Bene4"}"#),
            reply("500 Internal Server Error", "boom"),
            reply("200 OK", "true"),
            reply("200 OK", "false"),
        ]);
        assert_eq!(check(Brand::Nova3d, addr, "", T).unwrap(), "Bene4");
        assert_refused(
            check(Brand::Nova3d, addr, "", T).unwrap_err(),
            Brand::Nova3d,
        );
        upload(
            Brand::Nova3d,
            addr,
            "",
            "cat.cws",
            b"CWS",
            &Progress::none(),
            T,
        )
        .unwrap();
        let e = upload(
            Brand::Nova3d,
            addr,
            "",
            "cat.cws",
            b"CWS",
            &Progress::none(),
            T,
        )
        .unwrap_err();
        assert!(e.to_string().contains("did not take cat.cws"), "{e}");
        let seen = t.join().unwrap();
        assert!(text(&seen[0]).starts_with("GET /setting/printerInfo "));
        let up = text(&seen[2]);
        assert!(up.starts_with("POST /file/upload/cat.cws HTTP/1.1"), "{up}");
        assert_eq!(body(&seen[2]), b"CWS");
    }

    #[test]
    fn mks_check_and_upload() {
        let (addr, t) = printer(vec![
            reply("500 Internal Server Error", ""),
            reply("200 OK", "<html>"),
            reply("200 OK", ""),
        ]);
        assert_eq!(check(Brand::Mks, addr, "", T).unwrap(), "MKS");
        assert_refused(check(Brand::Mks, addr, "", T).unwrap_err(), Brand::Mks);
        upload(
            Brand::Mks,
            addr,
            "",
            "my cat.gcode",
            b"G28\n",
            &Progress::none(),
            T,
        )
        .unwrap();
        let seen = t.join().unwrap();
        assert!(text(&seen[0]).starts_with("GET /upload HTTP/1.1"));
        let up = text(&seen[2]);
        assert!(
            up.starts_with("POST /upload?X-Filename=my%20cat.gcode HTTP/1.1"),
            "{up}"
        );
        assert!(up.contains("Content-Type: application/json\r\n"));
        assert_eq!(body(&seen[2]), b"G28\n");
    }

    #[test]
    fn octoprint_and_klipper_take_the_file_with_an_api_key_and_never_print() {
        let (addr, t) = printer(vec![
            reply(
                "200 OK",
                r#"{"api":"0.1","server":"1.9.3","text":"OctoPrint 1.9.3"}"#,
            ),
            reply("403 Forbidden", "Invalid API key"),
            reply("201 Created", r#"{"done":true}"#),
            reply(
                "415 Unsupported Media Type",
                "Could not upload the file, invalid type",
            ),
            reply("200 OK", r#"{"result":{"moonraker_version":"v0.8.0"}}"#),
            reply("200 OK", "<html>"),
            reply("201 Created", r#"{"result":{"action":"create_file"}}"#),
        ]);
        let o = Brand::OctoPrint;
        assert_eq!(check(o, addr, " k3y ", T).unwrap(), "OctoPrint 1.9.3");
        let e = check(o, addr, "wrong", T).unwrap_err().to_string();
        assert!(e.contains("refused the API key"), "{e}");
        upload(o, addr, "k3y", "cat.goo", b"GOO", &Progress::none(), T).unwrap();
        let e = upload(o, addr, "k3y", "cat.goo", b"GOO", &Progress::none(), T)
            .unwrap_err()
            .to_string();
        assert!(e.contains("invalid type"), "the server's own reason: {e}");
        let k = Brand::Klipper;
        assert_eq!(check(k, addr, "", T).unwrap(), "Klipper (Moonraker v0.8.0)");
        assert_refused(check(k, addr, "", T).unwrap_err(), k);
        upload(k, addr, "", "cat.goo", b"GOO", &Progress::none(), T).unwrap();
        let seen: Vec<String> = t.join().unwrap().iter().map(|r| text(r)).collect();
        assert!(seen[0].starts_with("GET /api/version HTTP/1.1"));
        assert!(seen[0].contains("X-Api-Key: k3y\r\n"), "trimmed key");
        let up = &seen[2];
        assert!(up.starts_with("POST /api/files/local HTTP/1.1") && up.contains("X-Api-Key: k3y"));
        for field in ["select", "print"] {
            assert!(
                up.contains(&format!("name=\"{field}\"\r\n\r\nfalse\r\n")),
                "{up}"
            );
        }
        assert!(up.contains("filename=\"cat.goo\"") && up.contains("\r\n\r\nGOO\r\n"));
        assert!(seen[4].starts_with("GET /server/info HTTP/1.1"));
        assert!(!seen[4].contains("X-Api-Key"), "no key, no header");
        let up = &seen[6];
        assert!(up.starts_with("POST /server/files/upload HTTP/1.1"));
        assert!(up.contains("name=\"root\"\r\n\r\ngcodes\r\n"));
        assert!(up.contains("name=\"print\"\r\n\r\nfalse\r\n"));
        for r in &seen {
            assert!(!r.contains("/printer/print/start") && !r.contains("/api/job"));
        }
    }

    #[test]
    fn names_are_cleaned_and_empty_files_refused() {
        assert_eq!(clean_name(" a/b\"c.zip ").unwrap(), "abc.zip");
        assert!(clean_name("/\n").is_err());
        let addr: SocketAddr = "127.0.0.1:9".parse().unwrap();
        assert!(matches!(
            upload(Brand::Mks, addr, "", "a.zip", b"", &Progress::none(), T),
            Err(Error::InvalidInput(_))
        ));
        assert_eq!(stem("a.b.zip"), "a.b");
        assert_eq!(stem(".hidden"), ".hidden");
        assert_eq!(encode("a b/é"), "a%20b%2F%C3%A9");
    }

    /// What a fake Halot saw: text commands and the reassembled file.
    struct HalotLog {
        commands: Vec<Value>,
        file: Vec<u8>,
        packets: usize,
    }

    /// A stand-in Halot on one WebSocket, reporting `status` and acking
    /// uploads the way the firmware does.
    fn halot_printer(status: &'static str) -> (SocketAddr, JoinHandle<HalotLog>) {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = l.local_addr().unwrap();
        let t = std::thread::spawn(move || {
            let (mut s, _) = l.accept().unwrap();
            s.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
            let mut buf = Vec::new();
            let mut chunk = vec![0u8; 1 << 16];
            let end = loop {
                if let Some(end) = http::find(&buf, b"\r\n\r\n") {
                    break end;
                }
                let n = s.read(&mut chunk).unwrap();
                buf.extend_from_slice(&chunk[..n]);
            };
            let head = text(&buf[..end]);
            assert!(head.starts_with("GET / HTTP/1.1"), "{head}");
            let key = head
                .lines()
                .find_map(|l| l.strip_prefix("Sec-WebSocket-Key: "))
                .unwrap()
                .trim()
                .to_string();
            buf.drain(..end + 4);
            write!(
                s,
                "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\
                 Sec-WebSocket-Accept: {}\r\n\r\n",
                accept_for(&key)
            )
            .unwrap();
            let send = |s: &mut std::net::TcpStream, v: Value| {
                s.write_all(&encode_frame(OP_TEXT, v.to_string().as_bytes(), None))
                    .unwrap();
            };
            let mut log = HalotLog {
                commands: Vec::new(),
                file: Vec::new(),
                packets: 0,
            };
            let mut size = 0usize;
            loop {
                let frame = loop {
                    if let Some((f, used)) = decode_frame(&buf).unwrap() {
                        buf.drain(..used);
                        break f;
                    }
                    match s.read(&mut chunk) {
                        Ok(0) | Err(_) => return log,
                        Ok(n) => buf.extend_from_slice(&chunk[..n]),
                    }
                };
                match frame.opcode {
                    OP_TEXT => {
                        let v: Value = serde_json::from_slice(&frame.payload).unwrap();
                        log.commands.push(v.clone());
                        match v["cmd"].as_str().unwrap() {
                            "VERSION_CHECK" => {
                                send(&mut s, json!({"cmd":"VERSION_CHECK","version":"1.4.2"}))
                            }
                            "GET_PRINT_STATUS" => send(
                                &mut s,
                                json!({"cmd":"GET_PRINT_STATUS","printStatus":status,"curSliceLayer":""}),
                            ),
                            "CANCEL_FILE" => {
                                send(&mut s, json!({"cmd":"CANCEL_FILE","status":"CMD_SUCCES"}))
                            }
                            "START_FILE" => {
                                size = v["size"].as_str().unwrap().parse().unwrap();
                                send(
                                    &mut s,
                                    json!({"cmd":"START_FILE","errorcode":"0","size":v["size"]}),
                                );
                            }
                            _ => {}
                        }
                    }
                    OP_BINARY => {
                        let p = &frame.payload;
                        let len = u32::from_be_bytes(p[..4].try_into().unwrap()) as usize;
                        let data = miniz_oxide::inflate::decompress_to_vec_zlib(&p[4..]).unwrap();
                        assert_eq!(data.len(), len);
                        log.file.extend_from_slice(&data);
                        log.packets += 1;
                        // A pushed status report in between, as the X1 Max does.
                        send(&mut s, json!({"cmd":"REPORT_PRINT_STATUS"}));
                        send(
                            &mut s,
                            json!({"cmd":"START_DATA","received":log.file.len().to_string()}),
                        );
                        if log.file.len() == size {
                            send(&mut s, json!({"cmd":"CHECK_DATA","checkstate":"1"}));
                        }
                    }
                    OP_CLOSE => return log,
                    _ => {}
                }
            }
        });
        (addr, t)
    }

    fn cmds(log: &HalotLog) -> Vec<&str> {
        log.commands
            .iter()
            .map(|c| c["cmd"].as_str().unwrap())
            .collect()
    }

    #[test]
    fn halot_check() {
        let (addr, t) = halot_printer("PRINT_GENERAL");
        assert_eq!(
            check(Brand::CrealityHalot, addr, "", T).unwrap(),
            "Creality Halot, firmware 1.4.2"
        );
        assert_eq!(cmds(&t.join().unwrap()), ["VERSION_CHECK"]);
        // A plain web server is not a Halot.
        let (addr, t) = printer(vec![reply("404 Not Found", "")]);
        assert_refused(
            check(Brand::CrealityHalot, addr, "", T).unwrap_err(),
            Brand::CrealityHalot,
        );
        t.join().unwrap();
    }

    #[test]
    fn halot_upload_sends_qcompress_packets_and_never_prints() {
        let (addr, t) = halot_printer("PRINT_GENERAL");
        // 2.5 MiB of varied bytes: three packets, the last one short.
        let mut x = 0x1234_5678u32;
        let file: Vec<u8> = (0..HALOT_CHUNK * 5 / 2)
            .map(|i| {
                x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                if i % 3 == 0 { (x >> 24) as u8 } else { b'a' }
            })
            .collect();
        let p = last_progress();
        upload(
            Brand::CrealityHalot,
            addr,
            "",
            "my  cat.ctb",
            &file,
            &Progress::report(&|f| p.set(f)),
            T,
        )
        .unwrap();
        assert_eq!(p.get(), 1.0);
        let log = t.join().unwrap();
        assert_eq!(
            cmds(&log),
            [
                "GET_PRINT_STATUS",
                "CANCEL_FILE",
                "START_FILE",
                "START_DATA"
            ]
        );
        let start = &log.commands[2];
        assert_eq!(start["filename"], "my_cat.ctb");
        assert_eq!(start["size"], file.len().to_string());
        assert_eq!(start["md5"], hex(&md5(&file)));
        assert_eq!(log.packets, 3);
        assert!(log.file == file, "reassembled file differs");
    }

    #[test]
    fn halot_upload_refuses_a_busy_printer() {
        let (addr, t) = halot_printer("PRINT_PROCESSING");
        let e = upload(
            Brand::CrealityHalot,
            addr,
            "",
            "cat.ctb",
            b"x",
            &Progress::none(),
            T,
        )
        .unwrap_err();
        assert!(e.to_string().contains("not idle (PRINT_PROCESSING)"), "{e}");
        assert_eq!(cmds(&t.join().unwrap()), ["GET_PRINT_STATUS"]);
    }

    #[test]
    fn qcompress_layout() {
        let q = qcompress(b"hello hello hello");
        assert_eq!(&q[..4], &[0, 0, 0, 17]);
        assert_eq!(
            miniz_oxide::inflate::decompress_to_vec_zlib(&q[4..]).unwrap(),
            b"hello hello hello"
        );
    }

    #[test]
    fn js_numbers() {
        assert_eq!(js_number(&json!("0")), Some(0.0));
        assert_eq!(js_number(&json!(1)), Some(1.0));
        assert_eq!(js_number(&json!("1")), Some(1.0));
        assert_eq!(js_number(&json!("x")), None);
        assert_eq!(js_number(&Value::Null), Some(0.0));
    }

    #[test]
    fn ssdp_headers_pick_the_brand() {
        let from: IpAddr = "10.0.0.9".parse().unwrap();
        let answer =
            |extra: &str| format!("HTTP/1.1 200 OK\r\nCACHE-CONTROL: max-age=1800\r\n{extra}\r\n");
        let hit = |extra: &str| ssdp_match(&answer(extra), from);
        assert_eq!(
            hit(
                "Server: Linux/4.9 UPnP/1.0 NanoDLP/1.0\r\nLocation: http://10.0.0.7:8080/device.xml\r\n"
            ),
            Some((Brand::NanoDlp, "10.0.0.7:8080".parse().unwrap()))
        );
        assert_eq!(
            hit("SERVER: NanoDLP\r\nLOCATION: http://10.0.0.7/device.xml\r\n"),
            Some((Brand::NanoDlp, "10.0.0.7:80".parse().unwrap()))
        );
        assert_eq!(
            hit("SERVER: Go/1 UPnP/1.1 mangoOS/2.0\r\nLOCATION: http://10.0.0.5:8080/\r\n"),
            Some((Brand::MangoOs, "10.0.0.5:8080".parse().unwrap()))
        );
        assert_eq!(
            hit(
                "ST: urn:schemas-upnp-org:device:3DPrinterHost:1\r\nLOCATION: http://10.0.0.6:9091/x\r\n"
            ),
            Some((Brand::Photonic, "10.0.0.6:9091".parse().unwrap()))
        );
        assert_eq!(
            hit(
                "SERVER: Linux UPnP/1.0 RKDLNALib/1.0\r\nLOCATION: http://10.0.0.4:49152/d.xml\r\n"
            ),
            Some((Brand::Nova3d, "10.0.0.4:8081".parse().unwrap()))
        );
        // No usable location: the sender's address.
        assert_eq!(
            hit("SERVER: nanodlp\r\nLOCATION: http://printer.local/\r\n"),
            Some((Brand::NanoDlp, "10.0.0.9:80".parse().unwrap()))
        );
        // mangoOS is matched case-sensitively.
        assert_eq!(
            hit("SERVER: MANGOOS\r\nLOCATION: http://10.0.0.5/\r\n"),
            None
        );
        assert_eq!(
            hit("SERVER: Linux UPnP/1.0 Sonos/70\r\nLOCATION: http://10.0.0.3/\r\n"),
            None
        );
        assert_eq!(
            ssdp_match("M-SEARCH * HTTP/1.1\r\nST: 3DPrinterHost\r\n\r\n", from),
            None
        );
    }

    #[test]
    fn ssdp_search_sends_m_search_and_reads_answers() {
        let responder = UdpSocket::bind("127.0.0.1:0").unwrap();
        responder.set_read_timeout(Some(T)).unwrap();
        let target = responder.local_addr().unwrap();
        let t = std::thread::spawn(move || {
            let mut buf = [0u8; 2048];
            let (n, from) = responder.recv_from(&mut buf).unwrap();
            let request = text(&buf[..n]);
            let answer = "HTTP/1.1 200 OK\r\nSERVER: NanoDLP\r\nLOCATION: http://127.0.0.1:8085/d.xml\r\n\
                          ST: upnp:rootdevice\r\nUSN: uuid:1\r\n\r\n";
            responder.send_to(answer.as_bytes(), from).unwrap();
            responder.send_to(answer.as_bytes(), from).unwrap();
            request
        });
        let found = ssdp_search(target, Duration::from_millis(600));
        assert_eq!(found, [(Brand::NanoDlp, "127.0.0.1:8085".parse().unwrap())]);
        let request = t.join().unwrap();
        assert!(request.starts_with("M-SEARCH * HTTP/1.1\r\n"), "{request}");
        assert!(
            request.contains("MAN: \"ssdp:discover\"\r\n") && request.contains("ST: ssdp:all\r\n")
        );
    }

    #[test]
    fn halot_discovery_request_and_reply() {
        assert_eq!(
            parse_halot_reply("20001\tCX123\tR013\t1.0"),
            Some(("CX123".into(), "R013".into()))
        );
        assert_eq!(parse_halot_reply("10001\t5555"), None);
        assert_eq!(halot_model_name("R012"), "Halot X1 Max");
        assert_eq!(halot_model_name("R099"), "Halot R099");

        let fake = UdpSocket::bind("127.0.0.1:0").unwrap();
        fake.set_read_timeout(Some(T)).unwrap();
        let port = fake.local_addr().unwrap().port();
        let t = std::thread::spawn(move || {
            let mut buf = [0u8; 256];
            let (n, from) = fake.recv_from(&mut buf).unwrap();
            let request = text(&buf[..n]);
            let reply_port: u16 = request.split('\t').nth(1).unwrap().parse().unwrap();
            fake.send_to(b"20001\tCX9\tR013\tx", ("127.0.0.1", reply_port))
                .unwrap();
            (request, from.port(), reply_port)
        });
        let found = halot_udp(
            &["127.0.0.1".parse().unwrap()],
            port,
            Duration::from_millis(600),
        );
        let (request, from_port, reply_port) = t.join().unwrap();
        assert!(request.starts_with("10001\t"));
        assert_eq!(from_port, reply_port, "the reply port is our own port");
        assert_eq!(
            found,
            [HalotReply {
                ip: "127.0.0.1".parse().unwrap(),
                id: "CX9".into(),
                model: "R013".into()
            }]
        );
    }

    #[test]
    fn location_hosts() {
        assert_eq!(
            location_host("http://192.168.1.2:8080/a"),
            Some(("192.168.1.2".parse().unwrap(), Some(8080)))
        );
        assert_eq!(
            location_host("http://[fe80::1]:80/"),
            Some(("fe80::1".parse().unwrap(), Some(80)))
        );
        assert_eq!(location_host("http://host.local/"), None);
    }
}
