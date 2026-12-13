//! Time-lapse recordings on ELEGOO SDCP V3 printers (Saturn 4 Ultra).
//!
//! With its time-lapse setting on, the printer films each print and keeps
//! the video on its own storage, about [`KEEPS_ABOUT`] of them, replacing
//! the oldest one by one. No command lists the videos: each print-history
//! record (Cmd 321) names its own, `TimeLapseVideoUrl` (a path such as
//! `/media/mmcblk0p2/local_439128608.mp4`), with `TimeLapseVideoStatus`
//! 1 when the file is there. The printer's web server on port 3030 (the
//! one that serves the history pictures) hands the file out, and honours
//! `Range: bytes=N-`, so a cut download resumes where it stopped.
//!
//! Observed on the Saturn 4 Ultra, firmware V1.5.2: a suffix range
//! (`bytes=-N`) is answered with the whole file labelled 206, so every
//! answer's `Content-Range` is checked against what was asked for.
//!
//! Reading only: nothing here deletes, starts or changes anything on the
//! printer, and only paths the printer listed as videos are fetched.

use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use crate::{Error, HistoryDetail, Result};

/// How many videos the printer keeps before it replaces the oldest
/// (ELEGOO's Saturn 4 series FAQ).
pub const KEEPS_ABOUT: usize = 20;

/// `TimeLapseVideoStatus` values (SDCP V3.0.0, Cmd 321).
pub mod video_status {
    /// No video was made.
    pub const NONE: i64 = 0;
    /// The video is on the printer.
    pub const READY: i64 = 1;
    /// The video was deleted.
    pub const DELETED: i64 = 2;
    /// The printer is still making it.
    pub const MAKING: i64 = 3;
    /// Making it failed.
    pub const FAILED: i64 = 4;
}

/// One time-lapse video on the printer, from a print-history record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Recording {
    pub task_id: String,
    /// The print file's name, without the printer's storage path.
    pub print_file: String,
    /// The video's path on the printer's web server.
    pub video_path: String,
    /// The print's picture (an HTTP BMP on port 3030), if any.
    pub thumbnail: Option<String>,
    /// The printer's clock at the start and end (see [`HistoryDetail`]).
    pub begin_time: Option<i64>,
    pub end_time: Option<i64>,
}

impl Recording {
    /// The recordings in `history`, in its order (the printer's, newest
    /// first): only videos the printer says are there, at a path that is a
    /// video on its storage.
    pub fn from_history(history: &[HistoryDetail]) -> Vec<Recording> {
        history
            .iter()
            .filter_map(|h| {
                let status = h.raw.get("TimeLapseVideoStatus").and_then(as_int)?;
                let path = h.raw.get("TimeLapseVideoUrl")?.as_str()?.trim();
                (status == video_status::READY && is_video_path(path)).then(|| Recording {
                    task_id: h.task_id.clone(),
                    print_file: h.file_name().to_string(),
                    video_path: path.to_string(),
                    thumbnail: h.thumbnail.clone(),
                    begin_time: h.begin_time,
                    end_time: h.end_time,
                })
            })
            .collect()
    }

    /// How many prints in `history` the printer is still filming or
    /// making a video of.
    pub fn being_made(history: &[HistoryDetail]) -> usize {
        history
            .iter()
            .filter(|h| {
                h.raw.get("TimeLapseVideoStatus").and_then(as_int) == Some(video_status::MAKING)
            })
            .count()
    }

    /// The video's own name on the printer, without `.mp4`
    /// (`local_439128608`).
    pub fn video_name(&self) -> &str {
        let file = self.video_path.rsplit('/').next().unwrap_or_default();
        file.strip_suffix(".mp4")
            .or_else(|| file.strip_suffix(".MP4"))
            .unwrap_or(file)
    }

    /// The name to save it under: the print file's name without its
    /// ending, then `when` (a date, as the caller writes it) or else the
    /// printer's number for the video, so two prints of one file never
    /// share a name. Characters a Mac or Windows folder refuses become
    /// `-`.
    pub fn save_name(&self, when: Option<&str>) -> String {
        let stem = match self.print_file.rsplit_once('.') {
            Some((s, _)) if !s.is_empty() => s,
            _ => self.print_file.as_str(),
        };
        let number = self.video_name().trim_start_matches("local_");
        let tag = when.filter(|w| !w.trim().is_empty()).unwrap_or(number);
        let stem = if stem.trim().is_empty() {
            "Recording"
        } else {
            stem
        };
        format!("{} {}.mp4", clean_name(stem), clean_name(tag))
    }
}

fn as_int(v: &serde_json::Value) -> Option<i64> {
    v.as_i64()
        .or_else(|| v.as_str().and_then(|s| s.parse().ok()))
}

/// A file name with no folder separators, colons, control characters or
/// leading dots (which would hide it).
fn clean_name(s: &str) -> String {
    let out: String = s
        .trim()
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '-',
            c if c.is_control() => '-',
            c => c,
        })
        .collect();
    out.trim_start_matches('.').to_string()
}

/// True for a path the printer could have named as a video: on its
/// storage (`/media/`), ending `.mp4`, with nothing that would reach
/// elsewhere (`..`, a query, spaces or control characters).
pub fn is_video_path(path: &str) -> bool {
    path.starts_with("/media/")
        && path.to_ascii_lowercase().ends_with(".mp4")
        && !path.split('/').any(|part| part == "..")
        && path
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '_' | '-' | '.'))
}

/// What can be known of a video before downloading it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VideoFacts {
    pub size: u64,
    /// Seconds, from the video's own index (`mvhd`), when it could be read.
    pub length_s: Option<f64>,
}

/// How much of the start or end is read to find the video's length.
const INDEX_READ: u64 = 64 * 1024;

/// The size of the video at `path`, and its length, from two small reads
/// (its first byte, for the size, then its end, where the printer puts the
/// index; then its start for a video indexed there).
pub fn video_facts(ip: std::net::IpAddr, path: &str, opts: &DownloadOptions) -> Result<VideoFacts> {
    let (addr, timeout) = (SocketAddr::new(ip, opts.port), opts.idle_timeout);
    if !is_video_path(path) {
        return Err(Error::InvalidInput(format!("not a printer video: {path}")));
    }
    let (head, _) = open_range(addr, path, 0, Some(0), timeout)?;
    let size = match (head.status, head.range) {
        (206, Some(r)) => r.total,
        (200, _) => head
            .length
            .ok_or_else(|| Error::Protocol("no size for the video".into()))?,
        (416, Some(r)) => r.total,
        (status, _) => {
            return Err(Error::Http {
                status,
                body: path.to_string(),
            });
        }
    };
    let mut length_s = None;
    if size > 0 {
        let from = size.saturating_sub(INDEX_READ);
        let tail = read_range(addr, path, from, size - 1, timeout)?;
        length_s = mp4_length_s(&tail);
        if length_s.is_none() && from > 0 {
            let start = read_range(addr, path, 0, INDEX_READ.min(size) - 1, timeout)?;
            length_s = mp4_length_s(&start);
        }
    }
    Ok(VideoFacts { size, length_s })
}

/// The bytes `from..=to` of `path`, checked to be exactly those.
fn read_range(
    addr: SocketAddr,
    path: &str,
    from: u64,
    to: u64,
    timeout: Duration,
) -> Result<Vec<u8>> {
    let (head, mut body) = open_range(addr, path, from, Some(to), timeout)?;
    match head.range {
        Some(r) if head.status == 206 && r.start == from => {}
        _ => {
            return Err(Error::Protocol(format!(
                "asked for bytes {from}-{to}, got status {} {:?}",
                head.status, head.range
            )));
        }
    }
    let want = to - from + 1;
    let mut out = Vec::with_capacity(want as usize);
    body.read_to(&mut out, want)?;
    Ok(out)
}

/// A video's length in seconds from its movie header (`mvhd`) found in
/// `bytes` (a piece of an MP4 file).
pub fn mp4_length_s(bytes: &[u8]) -> Option<f64> {
    let at = bytes.windows(4).position(|w| w == b"mvhd")?;
    let b = &bytes[at + 4..];
    let be32 = |i: usize| Some(u32::from_be_bytes(b.get(i..i + 4)?.try_into().ok()?));
    let be64 = |i: usize| Some(u64::from_be_bytes(b.get(i..i + 8)?.try_into().ok()?));
    let (scale, length) = match b.first()? {
        0 => (be32(12)?, u64::from(be32(16)?)),
        1 => (be32(20)?, be64(24)?),
        _ => return None,
    };
    (scale > 0 && length > 0).then(|| length as f64 / f64::from(scale))
}

/// `name` numbered: `n` 1 is `name` itself, then `stem (2).mp4`, …
pub fn numbered(name: &str, n: u32) -> String {
    if n <= 1 {
        return name.to_string();
    }
    match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => format!("{stem} ({n}).{ext}"),
        _ => format!("{name} ({n})"),
    }
}

/// A file in `dir` already holding this video: `name` or one of its
/// numbered copies, of exactly `size` bytes.
pub fn already_saved(dir: &Path, name: &str, size: u64) -> Option<PathBuf> {
    for n in 1..=99 {
        let p = dir.join(numbered(name, n));
        match fs::metadata(&p) {
            Ok(m) if m.is_file() && m.len() == size => return Some(p),
            Ok(_) => {}
            // A gap ends the numbered copies (the first is `name` itself).
            Err(_) if n > 1 => return None,
            Err(_) => {}
        }
    }
    None
}

/// Where a download of `name` into `dir` gathers until it is whole: a
/// hidden file beside it, kept when a download is cancelled or cut, so the
/// next try resumes.
pub fn part_path(dir: &Path, name: &str) -> PathBuf {
    dir.join(format!(".{name}.part"))
}

/// Download settings.
#[derive(Debug, Clone)]
pub struct DownloadOptions {
    /// The printer's web server port.
    pub port: u16,
    /// Longest wait for the connection or for the next bytes.
    pub idle_timeout: Duration,
    /// How often a cut connection is resumed before giving up.
    pub attempts: u32,
    /// The pause before resuming.
    pub retry_pause: Duration,
}

impl Default for DownloadOptions {
    fn default() -> Self {
        Self {
            port: 3030,
            idle_timeout: Duration::from_secs(15),
            attempts: 4,
            retry_pause: Duration::from_secs(1),
        }
    }
}

/// Download the video at `path` into `dir` as `name`: into its hidden
/// part file first (resumed when one is there), then given its name,
/// numbered when a file of that name is already there (never overwritten).
/// `progress` hears the bytes so far and the whole. A cut connection is
/// resumed up to `opts.attempts` times. Cancelled or failed, the part file
/// stays for the next try. Answers with the saved file.
pub fn download(
    ip: std::net::IpAddr,
    path: &str,
    dir: &Path,
    name: &str,
    opts: &DownloadOptions,
    progress: &dyn Fn(u64, u64),
    cancel: &AtomicBool,
) -> Result<PathBuf> {
    if !is_video_path(path) {
        return Err(Error::InvalidInput(format!("not a printer video: {path}")));
    }
    if name.is_empty() || name.contains(['/', '\\']) || name.starts_with('.') {
        return Err(Error::InvalidInput(format!("not a file name: {name:?}")));
    }
    let addr = SocketAddr::new(ip, opts.port);
    fs::create_dir_all(dir)?;
    let part = part_path(dir, name);
    let mut tries = 0;
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(Error::Cancelled);
        }
        match fetch_into(addr, path, &part, opts, progress, cancel) {
            Ok(()) => return place(&part, dir, name),
            Err(e) if resumable(&e) && tries + 1 < opts.attempts.max(1) => {
                tries += 1;
                log::info!("recording download cut ({e}); resuming, try {}", tries + 1);
                let until = Instant::now() + opts.retry_pause;
                while Instant::now() < until {
                    if cancel.load(Ordering::Relaxed) {
                        return Err(Error::Cancelled);
                    }
                    std::thread::sleep(Duration::from_millis(20));
                }
            }
            Err(e) => return Err(e),
        }
    }
}

/// A cut or stalled connection, worth resuming.
fn resumable(e: &Error) -> bool {
    matches!(e, Error::Io(_) | Error::Timeout(_) | Error::Disconnected)
}

/// Fetch the rest of the video into `part`, from what it already holds.
fn fetch_into(
    addr: SocketAddr,
    path: &str,
    part: &Path,
    opts: &DownloadOptions,
    progress: &dyn Fn(u64, u64),
    cancel: &AtomicBool,
) -> Result<()> {
    let have = fs::metadata(part).map(|m| m.len()).unwrap_or(0);
    let (head, mut body) = open_range(addr, path, have, None, opts.idle_timeout)?;
    let (mut file, mut done, total) = match (head.status, head.range) {
        (206, Some(r)) if r.start == have => (
            OpenOptions::new().append(true).create(true).open(part)?,
            have,
            r.total,
        ),
        // The whole file again (no resume, or a range not honoured).
        (200, _) | (206, Some(ByteRange { start: 0, .. })) => {
            let total = match head.range {
                Some(r) => r.total,
                None => head
                    .length
                    .ok_or_else(|| Error::Protocol("no size for the video".into()))?,
            };
            (File::create(part)?, 0, total)
        }
        (416, Some(r)) if r.total == have => {
            progress(have, have);
            return Ok(());
        }
        // Holds more than the video: start again.
        (416, Some(_)) => {
            fs::remove_file(part)?;
            return Err(Error::Disconnected);
        }
        (status, _) => {
            return Err(Error::Http {
                status,
                body: if status == 404 {
                    "the video is no longer on the printer".into()
                } else {
                    path.to_string()
                },
            });
        }
    };
    progress(done, total);
    let mut buf = vec![0u8; 64 * 1024];
    while done < total {
        if cancel.load(Ordering::Relaxed) {
            file.flush()?;
            return Err(Error::Cancelled);
        }
        let want = buf.len().min((total - done) as usize);
        let n = body.read(&mut buf[..want])?;
        if n == 0 {
            file.flush()?;
            return Err(Error::Disconnected);
        }
        file.write_all(&buf[..n])?;
        done += n as u64;
        progress(done, total);
    }
    file.flush()?;
    file.sync_data()?;
    Ok(())
}

/// Give the whole part file its name in `dir`, numbered past any file
/// already there. The name is first claimed by creating it empty, which
/// fails if a file of that name exists, even one made a moment ago; the
/// part file then replaces only that empty claim, so nothing of the
/// person's is overwritten.
///
/// Not a hard link: on a Mac, a hard link in a protected folder (Documents,
/// Desktop) is checked as Full Disk Access, and without it the call can
/// wait for ever; USB drives (exFAT) and many network shares have none.
fn place(part: &Path, dir: &Path, name: &str) -> Result<PathBuf> {
    for n in 1..=999 {
        let to = dir.join(numbered(name, n));
        match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&to)
        {
            Ok(claim) => {
                drop(claim);
                return match fs::rename(part, &to) {
                    Ok(()) => Ok(to),
                    Err(e) => {
                        let _ = fs::remove_file(&to);
                        Err(e.into())
                    }
                };
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e.into()),
        }
    }
    Err(Error::InvalidInput(format!(
        "too many files named like {name}"
    )))
}

/// A `Content-Range: bytes start-end/total`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ByteRange {
    start: u64,
    total: u64,
}

/// A response's status line and the headers used here.
#[derive(Debug)]
struct Head {
    status: u16,
    length: Option<u64>,
    range: Option<ByteRange>,
}

/// A response body being read: what came with the head, then the socket.
struct Body {
    early: Vec<u8>,
    stream: TcpStream,
}

impl Body {
    fn read(&mut self, buf: &mut [u8]) -> Result<usize> {
        if !self.early.is_empty() {
            let n = buf.len().min(self.early.len());
            buf[..n].copy_from_slice(&self.early[..n]);
            self.early.drain(..n);
            return Ok(n);
        }
        loop {
            match self.stream.read(buf) {
                Ok(n) => return Ok(n),
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(e) => return Err(timeout_or(e)),
            }
        }
    }

    /// Read exactly `want` bytes into `out`.
    fn read_to(&mut self, out: &mut Vec<u8>, want: u64) -> Result<()> {
        let mut buf = [0u8; 16 * 1024];
        while (out.len() as u64) < want {
            let room = ((want - out.len() as u64) as usize).min(buf.len());
            let n = self.read(&mut buf[..room])?;
            if n == 0 {
                return Err(Error::Disconnected);
            }
            out.extend_from_slice(&buf[..n]);
        }
        Ok(())
    }
}

fn timeout_or(e: std::io::Error) -> Error {
    match e.kind() {
        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut => {
            Error::Timeout("waiting for the video".into())
        }
        _ => Error::Io(e),
    }
}

/// Send `GET path` for bytes `from` to `to` (to the end when `None`) and
/// read the response head; the body is left to read. Every read waits at
/// most `timeout`.
fn open_range(
    addr: SocketAddr,
    path: &str,
    from: u64,
    to: Option<u64>,
    timeout: Duration,
) -> Result<(Head, Body)> {
    let mut stream = TcpStream::connect_timeout(&addr, timeout)?;
    stream.set_nodelay(true).ok();
    stream.set_read_timeout(Some(timeout))?;
    stream.set_write_timeout(Some(timeout))?;
    let range = match to {
        Some(to) => format!("bytes={from}-{to}"),
        None => format!("bytes={from}-"),
    };
    let request = format!(
        "GET {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\nAccept: */*\r\nRange: {range}\r\nUser-Agent: OffGridSlicer\r\n\r\n"
    );
    stream.write_all(request.as_bytes()).map_err(timeout_or)?;
    let mut raw = Vec::with_capacity(1024);
    let mut buf = [0u8; 4096];
    let end = loop {
        if let Some(end) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
            break end;
        }
        if raw.len() > 64 * 1024 {
            return Err(Error::Protocol("HTTP header too large".into()));
        }
        match stream.read(&mut buf) {
            Ok(0) => return Err(Error::Disconnected),
            Ok(n) => raw.extend_from_slice(&buf[..n]),
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return Err(timeout_or(e)),
        }
    };
    let head = parse_head(&raw[..end])?;
    let early = raw[end + 4..].to_vec();
    Ok((head, Body { early, stream }))
}

fn parse_head(raw: &[u8]) -> Result<Head> {
    let text =
        std::str::from_utf8(raw).map_err(|_| Error::Protocol("HTTP header is not UTF-8".into()))?;
    let mut lines = text.split("\r\n");
    let status_line = lines.next().unwrap_or_default();
    let status = status_line
        .strip_prefix("HTTP/1.")
        .and_then(|s| s.split(' ').nth(1))
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| Error::Protocol(format!("bad status line {status_line:?}")))?;
    let mut head = Head {
        status,
        length: None,
        range: None,
    };
    for line in lines {
        let Some((k, v)) = line.split_once(':') else {
            continue;
        };
        let v = v.trim();
        if k.trim().eq_ignore_ascii_case("content-length") {
            head.length = v.parse().ok();
        } else if k.trim().eq_ignore_ascii_case("content-range") {
            head.range = parse_content_range(v);
        } else if k.trim().eq_ignore_ascii_case("transfer-encoding")
            && v.to_ascii_lowercase().contains("chunked")
        {
            return Err(Error::Protocol("a chunked video is not expected".into()));
        }
    }
    Ok(head)
}

/// `bytes 0-1023/7281211`, or `bytes */7281211` (whose start reads as the
/// whole).
fn parse_content_range(v: &str) -> Option<ByteRange> {
    let rest = v.strip_prefix("bytes")?.trim();
    let (span, total) = rest.split_once('/')?;
    let total = total.trim().parse().ok()?;
    let start = match span.trim() {
        "*" => total,
        s => s.split_once('-')?.0.trim().parse().ok()?,
    };
    Some(ByteRange { start, total })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn record(status: i64, url: &str) -> HistoryDetail {
        HistoryDetail::parse(&json!({
            "TaskId": format!("t{status}{}", url.len()),
            "TaskName": "/media/mmcblk0p3/Cover v2.goo",
            "TimeLapseVideoStatus": status,
            "TimeLapseVideoUrl": url,
            "BeginTime": 846_647, "EndTime": 862_300,
        }))
    }

    #[test]
    fn only_videos_on_the_printer_are_listed() {
        let h = [
            record(1, "/media/mmcblk0p2/local_846647706.mp4"),
            record(4, "/media/mmcblk0p2/local_7538500.mp4"),
            record(0, ""),
            record(3, "/media/mmcblk0p2/local_9.mp4"),
            record(1, "/media/../etc/passwd.mp4"),
            record(1, "http://elsewhere/x.mp4"),
        ];
        let r = Recording::from_history(&h);
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].print_file, "Cover v2.goo");
        assert_eq!(r[0].video_name(), "local_846647706");
        assert_eq!(Recording::being_made(&h), 1);
    }

    #[test]
    fn names_are_safe_and_distinct() {
        let r = &Recording::from_history(&[record(1, "/media/mmcblk0p2/local_846647706.mp4")])[0];
        assert_eq!(r.save_name(None), "Cover v2 846647706.mp4");
        assert_eq!(
            r.save_name(Some("2026-09-30 21.06")),
            "Cover v2 2026-09-30 21.06.mp4"
        );
        assert_eq!(r.save_name(Some("12:30")), "Cover v2 12-30.mp4");
        let mut odd = r.clone();
        odd.print_file = "../.hidden/a:b.goo".into();
        assert_eq!(odd.save_name(None), "-.hidden-a-b 846647706.mp4");
        assert_eq!(numbered("a b.mp4", 1), "a b.mp4");
        assert_eq!(numbered("a b.mp4", 3), "a b (3).mp4");
    }

    #[test]
    fn video_paths_stay_on_the_printer_storage() {
        assert!(is_video_path("/media/mmcblk0p2/local_1.mp4"));
        assert!(!is_video_path("/media/mmcblk0p2/local_1.mp4?x=1"));
        assert!(!is_video_path("/media/mmcblk0p2/../../x.mp4"));
        assert!(!is_video_path("/local/x.mp4"));
        assert!(!is_video_path("/media/a b.mp4"));
        assert!(!is_video_path("/media/x.goo"));
    }

    #[test]
    fn content_ranges_parse() {
        assert_eq!(
            parse_content_range("bytes 0-1023/7281211"),
            Some(ByteRange {
                start: 0,
                total: 7_281_211
            })
        );
        assert_eq!(
            parse_content_range("bytes */7281211"),
            Some(ByteRange {
                start: 7_281_211,
                total: 7_281_211
            })
        );
        assert_eq!(parse_content_range("items 1-2/3"), None);
    }

    /// The length from a movie header, both versions.
    #[test]
    fn mp4_length_from_mvhd() {
        let mut v0 = b"....moov\0\0\0\x6cmvhd\0\0\0\0".to_vec();
        v0.extend_from_slice(&[0; 8]);
        v0.extend_from_slice(&1000u32.to_be_bytes());
        v0.extend_from_slice(&5933u32.to_be_bytes());
        assert_eq!(mp4_length_s(&v0), Some(5.933));
        let mut v1 = b"mvhd\x01\0\0\0".to_vec();
        v1.extend_from_slice(&[0; 16]);
        v1.extend_from_slice(&30u32.to_be_bytes());
        v1.extend_from_slice(&180u64.to_be_bytes());
        assert_eq!(mp4_length_s(&v1), Some(6.0));
        assert_eq!(mp4_length_s(b"mvhd\0\0"), None);
        assert_eq!(mp4_length_s(b"nothing here"), None);
    }

    #[test]
    fn saved_copies_are_found_by_size() {
        let dir = std::env::temp_dir().join(format!("rec-saved-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("a.mp4"), b"12345").unwrap();
        fs::write(dir.join("a (2).mp4"), b"123").unwrap();
        assert_eq!(already_saved(&dir, "a.mp4", 3), Some(dir.join("a (2).mp4")));
        assert_eq!(already_saved(&dir, "a.mp4", 5), Some(dir.join("a.mp4")));
        assert_eq!(already_saved(&dir, "a.mp4", 9), None);
        assert_eq!(already_saved(&dir, "b.mp4", 5), None);
        fs::write(part_path(&dir, "c.mp4"), b"1").unwrap();
        let placed = place(&part_path(&dir, "c.mp4"), &dir, "a.mp4").unwrap();
        assert_eq!(placed, dir.join("a (3).mp4"));
        assert_eq!(fs::read(&placed).unwrap(), b"1");
        assert!(!part_path(&dir, "c.mp4").exists());
        assert_eq!(fs::read(dir.join("a.mp4")).unwrap(), b"12345");
        // Even an empty file of the name is the person's, not replaced.
        fs::write(dir.join("a (4).mp4"), b"").unwrap();
        fs::write(part_path(&dir, "d.mp4"), b"22").unwrap();
        let placed = place(&part_path(&dir, "d.mp4"), &dir, "a.mp4").unwrap();
        assert_eq!(placed, dir.join("a (5).mp4"));
        assert_eq!(fs::read(dir.join("a (4).mp4")).unwrap(), b"");
        // A part file that has gone: an error, and no empty claim left.
        assert!(place(&part_path(&dir, "e.mp4"), &dir, "b.mp4").is_err());
        assert!(!dir.join("b.mp4").exists());
        fs::remove_dir_all(&dir).unwrap();
    }
}
