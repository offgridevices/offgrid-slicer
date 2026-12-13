//! Small pictures of the files on the printer and of past prints.
//!
//! Where they come from (seen on a Saturn 4 Ultra, firmware V1.5.2):
//! - each print-history entry names a picture on the printer's web server
//!   (`Thumbnail`, a 400 x 300 BMP);
//! - a GOO file starts with its own small preview, which the web server hands
//!   out on its own when asked for just the first bytes (an HTTP range);
//! - a file this app sent keeps the preview it was sent with.
//!
//! Pictures load on one background thread, one at a time, with timeouts,
//! and stay in memory while the app runs. Nothing blocks the window; a row
//! shows a plain square until its picture arrives or when there is none.

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

use eframe::egui;

/// Side of a stored picture, in pixels.
pub const SIDE: usize = 96;
/// How long one picture may take to arrive.
const TIMEOUT: Duration = Duration::from_secs(5);
/// The printer's web server (the one uploads go to).
const HTTP_PORT: u16 = 3030;
/// The bytes a GOO V3 file needs for its small preview.
const GOO_PREVIEW_END: usize =
    rs_formats::goo::v3::HEADER_LEN + rs_formats::goo::v3::SMALL_PREVIEW_LEN;

/// Where to look for one picture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    /// The start of a print file on the printer's web server (its path
    /// there, such as `/media/mmcblk0p3/part.goo`).
    FileStart(String),
    /// A picture the printer named by its full address.
    Url(String),
    /// More of a GOO file's start: its header, big preview and print
    /// settings, for the file's pop-up.
    FileHead(String),
}

/// A square RGBA picture, [`SIDE`] pixels across.
pub type Pixels = Vec<u8>;

/// Fetch the bytes `source` names from the printer at `ip`.
/// `None` when there is nothing to be had (no answer, an error, a timeout).
pub type Fetch = Arc<dyn Fn(IpAddr, &Source) -> Option<Vec<u8>> + Send + Sync>;

/// One picture's state.
#[derive(Clone)]
pub enum Thumb {
    Loading,
    Ready(egui::TextureHandle),
    /// None to be had (or it could not be read).
    Missing,
}

struct Request {
    key: String,
    ip: IpAddr,
    sources: Vec<Source>,
}

/// The pictures of one printer, by key (a file's path or a task id).
pub struct Thumbs {
    shown: HashMap<String, Thumb>,
    printer: Option<IpAddr>,
    /// Pictures are asked for only while the printer is connected.
    online: bool,
    to_worker: Option<Sender<Request>>,
    from_worker: Option<Receiver<(IpAddr, String, Option<Pixels>)>>,
    fetch: Fetch,
}

impl Default for Thumbs {
    fn default() -> Self {
        Self::with_fetch(default_fetch())
    }
}

#[cfg(not(test))]
fn default_fetch() -> Fetch {
    Arc::new(fetch_from_printer)
}

/// Tests never reach a network: without a stand-in, there are no pictures.
#[cfg(test)]
fn default_fetch() -> Fetch {
    Arc::new(|_, _| None)
}

impl Thumbs {
    pub fn with_fetch(fetch: Fetch) -> Self {
        Self {
            shown: HashMap::new(),
            printer: None,
            online: false,
            to_worker: None,
            from_worker: None,
            fetch,
        }
    }

    /// Forget every picture when the printer changes.
    pub fn for_printer(&mut self, ip: Option<IpAddr>) {
        if self.printer != ip {
            self.shown.clear();
            self.printer = ip;
        }
    }

    pub fn set_online(&mut self, online: bool) {
        self.online = online;
    }

    /// Try again later for pictures that were not to be had (after the
    /// file list or history is read again).
    pub fn retry_missing(&mut self) {
        self.shown.retain(|_, t| !matches!(t, Thumb::Missing));
    }

    /// Keep `pixels` as the picture for `key` (a preview the app already has).
    /// How this printer's pictures are fetched (a stand-in in tests), for
    /// the bigger pictures of the file and print pop-up.
    pub fn fetch(&self) -> Fetch {
        self.fetch.clone()
    }

    pub fn put(&mut self, ctx: &egui::Context, key: &str, pixels: &[u8]) {
        let t = texture(ctx, key, pixels);
        self.shown.insert(key.to_string(), t);
    }

    /// The picture for `key`, asking for it from `sources` the first time
    /// while the printer is connected. With no sources, the row has no
    /// picture.
    pub fn get(&mut self, key: &str, sources: impl FnOnce() -> Vec<Source>) -> Option<&Thumb> {
        if !self.shown.contains_key(key) && self.online {
            let sources = sources();
            let state = match self.printer {
                Some(ip) if !sources.is_empty() => {
                    self.ask(Request {
                        key: key.to_string(),
                        ip,
                        sources,
                    });
                    Thumb::Loading
                }
                _ => Thumb::Missing,
            };
            self.shown.insert(key.to_string(), state);
        }
        self.shown.get(key)
    }

    /// Whether any picture is still on its way.
    pub fn loading(&self) -> bool {
        self.shown.values().any(|t| matches!(t, Thumb::Loading))
    }

    fn ask(&mut self, req: Request) {
        if self.to_worker.is_none() {
            let (tx, rx) = channel::<Request>();
            let (back, from) = channel();
            let fetch = self.fetch.clone();
            let spawned = std::thread::Builder::new()
                .name("printer pictures".into())
                .spawn(move || {
                    while let Ok(r) = rx.recv() {
                        let px = r.sources.iter().find_map(|s| load(&fetch, r.ip, s));
                        if back.send((r.ip, r.key, px)).is_err() {
                            break;
                        }
                    }
                });
            if spawned.is_err() {
                return;
            }
            self.to_worker = Some(tx);
            self.from_worker = Some(from);
        }
        if let Some(tx) = &self.to_worker
            && tx.send(req).is_err()
        {
            self.to_worker = None;
            self.from_worker = None;
        }
    }

    /// Take finished pictures; call every frame.
    pub fn poll(&mut self, ctx: &egui::Context) {
        let Some(rx) = &self.from_worker else { return };
        let mut done = Vec::new();
        while let Ok(d) = rx.try_recv() {
            done.push(d);
        }
        for (ip, key, px) in done {
            // A picture from a printer no longer shown is dropped.
            if Some(ip) != self.printer || !self.shown.contains_key(&key) {
                continue;
            }
            let t = match px {
                Some(px) => texture(ctx, &key, &px),
                None => Thumb::Missing,
            };
            self.shown.insert(key, t);
        }
        if self.loading() {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
    }
}

fn texture(ctx: &egui::Context, key: &str, pixels: &[u8]) -> Thumb {
    if pixels.len() != SIDE * SIDE * 4 {
        return Thumb::Missing;
    }
    let img = egui::ColorImage::from_rgba_unmultiplied([SIDE, SIDE], pixels);
    Thumb::Ready(ctx.load_texture(
        format!("printer picture {key}"),
        img,
        egui::TextureOptions::LINEAR,
    ))
}

/// Fetch and decode one picture.
fn load(fetch: &Fetch, ip: IpAddr, source: &Source) -> Option<Pixels> {
    let bytes = fetch(ip, source)?;
    match source {
        Source::FileStart(_) | Source::FileHead(_) => goo_preview(&bytes),
        Source::Url(_) => bmp(&bytes),
    }
}

/// The small preview at the start of a GOO V3 file, as a square picture.
pub fn goo_preview(bytes: &[u8]) -> Option<Pixels> {
    use rs_formats::goo::v3::{HEADER_LEN, MAGIC, SMALL_PREVIEW_SIDE, VERSION, rgb565_to_rgb};
    if bytes.len() < GOO_PREVIEW_END || bytes[..4] != VERSION || bytes[4..12] != MAGIC {
        return None;
    }
    let rgb = rgb565_to_rgb(&bytes[HEADER_LEN..GOO_PREVIEW_END]);
    let rgba: Vec<u8> = rgb
        .as_chunks::<3>()
        .0
        .iter()
        .flat_map(|p| [p[0], p[1], p[2], 255])
        .collect();
    Some(square(SMALL_PREVIEW_SIDE, SMALL_PREVIEW_SIDE, &rgba))
}

/// A BMP picture (24 or 32 bits a pixel, uncompressed), cut to its middle
/// square and made [`SIDE`] pixels across.
pub fn bmp(b: &[u8]) -> Option<Pixels> {
    let (w, h, rgba) = bmp_rgba(b)?;
    Some(square(w, h, &rgba))
}

/// A BMP picture whole: its width, height and RGBA pixels.
pub fn bmp_rgba(b: &[u8]) -> Option<(usize, usize, Vec<u8>)> {
    let u16_at = |o: usize| b.get(o..o + 2).map(|s| u16::from_le_bytes([s[0], s[1]]));
    let u32_at = |o: usize| {
        b.get(o..o + 4)
            .map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
    };
    // "BM", read as a little-endian number.
    if u16_at(0) != Some(0x4D42) {
        return None;
    }
    let data = u32_at(10)? as usize;
    let w = u32_at(18)? as i32;
    let h = u32_at(22)? as i32;
    let bits = u16_at(28)?;
    let compression = u32_at(30)?;
    // 0: plain; 3: bit fields, which these printers use for plain BGRA.
    if !matches!(compression, 0 | 3) || !matches!(bits, 24 | 32) {
        return None;
    }
    let (w, top_down, h) = (w as usize, h < 0, h.unsigned_abs() as usize);
    if w == 0 || h == 0 || w > 4096 || h > 4096 {
        return None;
    }
    let bytes_pp = usize::from(bits / 8);
    let stride = (w * bytes_pp).div_ceil(4) * 4;
    let pixels = b.get(data..data.checked_add(stride * h)?)?;
    let mut rgba = Vec::with_capacity(w * h * 4);
    for y in 0..h {
        let row = if top_down { y } else { h - 1 - y };
        let line = &pixels[row * stride..row * stride + w * bytes_pp];
        for px in line.chunks_exact(bytes_pp) {
            rgba.extend_from_slice(&[px[2], px[1], px[0], 255]);
        }
    }
    Some((w, h, rgba))
}

/// The middle square of an RGBA picture, resized to [`SIDE`] by averaging.
fn square(w: usize, h: usize, rgba: &[u8]) -> Pixels {
    let side = w.min(h);
    let (x0, y0) = ((w - side) / 2, (h - side) / 2);
    let mut out = Vec::with_capacity(SIDE * SIDE * 4);
    for ty in 0..SIDE {
        let (sy0, sy1) = (
            ty * side / SIDE,
            ((ty + 1) * side / SIDE).max(ty * side / SIDE + 1),
        );
        for tx in 0..SIDE {
            let (sx0, sx1) = (
                tx * side / SIDE,
                ((tx + 1) * side / SIDE).max(tx * side / SIDE + 1),
            );
            let mut sum = [0u32; 4];
            let mut n = 0;
            for sy in sy0..sy1.min(side) {
                for sx in sx0..sx1.min(side) {
                    let i = ((y0 + sy) * w + x0 + sx) * 4;
                    for (c, s) in sum.iter_mut().enumerate() {
                        *s += u32::from(rgba[i + c]);
                    }
                    n += 1;
                }
            }
            let n = n.max(1);
            out.extend(sum.map(|s| (s / n) as u8));
        }
    }
    out
}

/// Bytes from the printer's web server. Only the printer itself is asked:
/// an address naming any other machine is refused.
#[cfg_attr(test, allow(dead_code))]
fn fetch_from_printer(ip: IpAddr, source: &Source) -> Option<Vec<u8>> {
    use rs_printer::http::{Request, send};
    let (path, end) = match source {
        Source::FileStart(path) => (encode_path(path), Some(GOO_PREVIEW_END)),
        Source::FileHead(path) => (encode_path(path), Some(rs_formats::goo::v3::HEAD_LEN)),
        Source::Url(url) => (path_on_printer(url, ip)?, None),
    };
    let mut req = Request::get(&path);
    if let Some(end) = end {
        req.headers.push(("range", format!("bytes=0-{}", end - 1)));
    }
    let r = send((ip, HTTP_PORT).into(), &req, TIMEOUT).ok()?;
    r.is_success().then_some(r.body)
}

/// The path of `url` when it names the printer at `ip` on its web server.
pub fn path_on_printer(url: &str, ip: IpAddr) -> Option<String> {
    let rest = url.strip_prefix("http://")?;
    let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
    let ours = host.rsplit_once(':').is_some_and(|(h, port)| {
        port.parse::<u16>() == Ok(HTTP_PORT) && h.parse::<IpAddr>() == Ok(ip)
    });
    if !ours {
        return None;
    }
    Some(encode_path(&format!("/{path}")))
}

/// A path with the characters URLs cannot hold written as `%XX`.
pub fn encode_path(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    for b in path.bytes() {
        if b.is_ascii_alphanumeric() || "/-._~".as_bytes().contains(&b) {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// Where the printer's web server keeps the files listed under `/local/`,
/// learnt from the history (which names the full path of every print); on
/// a printer with no history, the folder a Saturn 4 Ultra (firmware V1.5.2)
/// was seen to use.
pub fn local_folder<'a>(
    history_paths: impl Iterator<Item = &'a str>,
    is_local: impl Fn(&str) -> bool,
) -> String {
    history_paths
        .filter_map(|p| p.rsplit_once('/'))
        .find(|(dir, name)| dir.starts_with("/media/") && is_local(name))
        .map_or_else(
            || "/media/mmcblk0p3/".to_string(),
            |(dir, _)| format!("{dir}/"),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bmp_file(w: i32, h: i32, bits: u16, px: impl Fn(usize, usize) -> [u8; 3]) -> Vec<u8> {
        let bpp = usize::from(bits / 8);
        let (wu, hu) = (w as usize, h.unsigned_abs() as usize);
        let stride = (wu * bpp).div_ceil(4) * 4;
        let mut b = Vec::new();
        b.extend_from_slice(b"BM");
        b.extend_from_slice(&((54 + stride * hu) as u32).to_le_bytes());
        b.extend_from_slice(&[0; 4]);
        b.extend_from_slice(&54u32.to_le_bytes());
        b.extend_from_slice(&40u32.to_le_bytes());
        b.extend_from_slice(&w.to_le_bytes());
        b.extend_from_slice(&h.to_le_bytes());
        b.extend_from_slice(&1u16.to_le_bytes());
        b.extend_from_slice(&bits.to_le_bytes());
        b.extend_from_slice(&[0; 24]);
        for y in 0..hu {
            let mut line = Vec::new();
            for x in 0..wu {
                let [r, g, bl] = px(x, y);
                line.extend_from_slice(&[bl, g, r]);
                if bpp == 4 {
                    line.push(255);
                }
            }
            line.resize(stride, 0);
            b.extend_from_slice(&line);
        }
        b
    }

    #[test]
    fn bmp_pictures_are_cut_square() {
        // As the printer sends them: 400 x 300, top-down, 32 bits, with the
        // picture in the middle and black at the sides.
        let file = bmp_file(400, -300, 32, |x, _| {
            if (50..350).contains(&x) {
                [200, 100, 50]
            } else {
                [0, 0, 0]
            }
        });
        let px = bmp(&file).unwrap();
        assert_eq!(px.len(), SIDE * SIDE * 4);
        assert_eq!(&px[..4], &[200, 100, 50, 255]);
        // Bottom-up rows, 24 bits: the first row in the file is the bottom.
        let file = bmp_file(
            4,
            4,
            24,
            |_, y| if y == 0 { [255, 0, 0] } else { [0, 0, 255] },
        );
        let px = bmp(&file).unwrap();
        assert_eq!(&px[..4], &[0, 0, 255, 255]);
        assert_eq!(&px[px.len() - 4..], &[255, 0, 0, 255]);
    }

    #[test]
    fn bad_pictures_are_refused() {
        assert!(bmp(b"").is_none());
        assert!(bmp(b"BM not really").is_none());
        let mut cut = bmp_file(8, 8, 32, |_, _| [1, 2, 3]);
        cut.truncate(100);
        assert!(bmp(&cut).is_none());
        assert!(goo_preview(b"V3.0").is_none());
        assert!(goo_preview(&vec![0; GOO_PREVIEW_END]).is_none());
    }

    #[test]
    fn only_the_printer_itself_is_asked() {
        let ip: IpAddr = "192.0.2.1".parse().unwrap();
        assert_eq!(
            path_on_printer("http://192.0.2.1:3030/media/h/a b.bmp", ip).unwrap(),
            "/media/h/a%20b.bmp"
        );
        assert!(path_on_printer("http://192.0.2.9:3030/x.bmp", ip).is_none());
        assert!(path_on_printer("http://192.0.2.1/x.bmp", ip).is_none());
        assert!(path_on_printer("https://192.0.2.1:3030/x.bmp", ip).is_none());
        assert!(path_on_printer("http://evil.example:3030/x.bmp", ip).is_none());
    }

    #[test]
    fn local_files_folder_comes_from_the_history() {
        let paths = ["/media/usb/x.goo", "/media/mmcblk0p9/a.goo"];
        assert_eq!(
            local_folder(paths.into_iter(), |n| n == "a.goo"),
            "/media/mmcblk0p9/"
        );
        assert_eq!(
            local_folder(std::iter::empty(), |_| true),
            "/media/mmcblk0p3/"
        );
    }
}
