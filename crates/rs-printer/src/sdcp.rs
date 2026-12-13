//! SDCP V3.0.0 client: JSON over a WebSocket on port 3030, file upload by
//! HTTP multipart POST to the same port.
//!
//! One reader thread owns the socket's read half. It answers pings, sends a
//! text `ping` heartbeat, caches status/attribute pushes, forwards events to
//! subscribers and hands command responses to the waiting caller by
//! `RequestID`. Responses nobody waits for (another client's, or late ones)
//! and messages it cannot parse are ignored.

use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::net::{IpAddr, SocketAddr};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};

use crate::discovery::{SDCP_DISCOVERY_PORT, probe_addr};
use crate::error::{Error, Result};
use crate::http::{self, Multipart, Progress, Request};
use crate::types::{
    Attributes, DiscoveredPrinter, FileEntry, HistoryDetail, MachineState, PrinterStatus, Protocol,
    int, start_print_ack_meaning, text,
};
use crate::ws::{self, Message, WsReader, WsWriter};
use rs_core::hash::{Md5, hex};

/// SDCP command numbers.
pub mod cmd {
    pub const STATUS: u16 = 0;
    pub const ATTRIBUTES: u16 = 1;
    pub const START_PRINT: u16 = 128;
    pub const PAUSE: u16 = 129;
    pub const STOP: u16 = 130;
    pub const RESUME: u16 = 131;
    pub const STOP_FILE_TRANSFER: u16 = 255;
    pub const FILE_LIST: u16 = 258;
    pub const DELETE_FILES: u16 = 259;
    pub const HISTORY: u16 = 320;
    pub const HISTORY_DETAILS: u16 = 321;
    pub const VIDEO_STREAM: u16 = 386;
}

/// The upload chunk size the SDCP V3 document gives ("each packet being
/// 1MB").
pub const DOCUMENTED_CHUNK: usize = 1024 * 1024;

/// Tries per chunk when the network fails in the middle of one.
const CHUNK_TRIES: usize = 3;

/// Ports, sizes and timeouts. The defaults match the printer; tests point
/// the ports at a fake.
#[derive(Debug, Clone)]
pub struct SdcpOptions {
    pub discovery_port: u16,
    pub ws_port: u16,
    pub http_port: u16,
    pub connect_timeout: Duration,
    /// How long to wait for a command's response.
    pub request_timeout: Duration,
    /// Upload chunk size: [`DOCUMENTED_CHUNK`] (1 MiB) by default. A
    /// larger size is not in the SDCP V3 document; if the printer refuses
    /// the first chunk at that size, the upload starts again at 1 MiB.
    pub chunk_size: usize,
    /// Timeout for one 1 MiB chunk's HTTP request (longer for bigger chunks).
    pub chunk_timeout: Duration,
    /// How long to wait for the printer to check an uploaded file.
    pub file_check_timeout: Duration,
    /// Interval of the text `ping` heartbeat.
    pub heartbeat: Duration,
}

impl Default for SdcpOptions {
    fn default() -> Self {
        Self {
            discovery_port: SDCP_DISCOVERY_PORT,
            ws_port: 3030,
            http_port: 3030,
            connect_timeout: Duration::from_secs(5),
            request_timeout: Duration::from_secs(5),
            chunk_size: DOCUMENTED_CHUNK,
            chunk_timeout: Duration::from_secs(60),
            file_check_timeout: Duration::from_secs(300),
            heartbeat: Duration::from_secs(10),
        }
    }
}

/// Something the printer pushed.
#[derive(Debug, Clone, PartialEq)]
pub enum SdcpEvent {
    Status(PrinterStatus),
    Attributes(Attributes),
    /// `sdcp/error`: `code` 1 = MD5 check failed, 2 = unknown format.
    Error {
        code: Option<i64>,
        raw: Value,
    },
    Notice(Value),
    Disconnected,
}

/// What to upload.
#[derive(Debug, Clone, Copy)]
pub enum UploadSource<'a> {
    File(&'a Path),
    Bytes(&'a [u8]),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UploadPhase {
    Hashing,
    Sending,
    /// Waiting for the printer to verify the file.
    Checking,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UploadProgress {
    pub phase: UploadPhase,
    pub done: u64,
    pub total: u64,
}

/// Result of a finished upload.
#[derive(Debug, Clone, PartialEq)]
pub struct UploadReport {
    pub name: String,
    pub size: u64,
    /// Lowercase hex MD5 of the whole file.
    pub md5: String,
    pub uuid: String,
    pub chunks: usize,
    /// The chunk size the file went in (after any fall-back to 1 MiB).
    pub chunk_size: usize,
    /// Chunks sent again after the network failed in the middle of one.
    pub retries: usize,
    /// Where the sending time went, all chunks together: opening
    /// connections, writing the bytes, and waiting for the printer's reply
    /// after the last byte of each chunk.
    pub timing: http::Timing,
    /// Time spent sending chunks.
    pub send_time: Duration,
    /// Time spent waiting for the printer's file check.
    pub check_time: Duration,
    /// Whether the file then showed up in the `/local/` listing.
    pub listed: bool,
}

#[derive(Default)]
struct Cache {
    status: Option<PrinterStatus>,
    status_seq: u64,
    attributes: Option<Attributes>,
    attributes_seq: u64,
    errors: Vec<(u64, Option<i64>, Value)>,
    error_seq: u64,
}

struct Shared {
    pending: Mutex<HashMap<String, Sender<Value>>>,
    cache: Mutex<Cache>,
    changed: Condvar,
    subscribers: Mutex<Vec<Sender<SdcpEvent>>>,
    connected: AtomicBool,
    /// A request went unanswered since the printer last said anything.
    unanswered: AtomicBool,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// A connection to one SDCP V3 printer.
pub struct SdcpClient {
    printer: DiscoveredPrinter,
    opts: SdcpOptions,
    writer: Arc<Mutex<WsWriter>>,
    shared: Arc<Shared>,
    reader: Option<JoinHandle<()>>,
    camera_on: AtomicBool,
}

impl SdcpClient {
    /// Ask the printer at `ip` who it is, then connect with default settings.
    pub fn connect(ip: IpAddr) -> Result<Self> {
        Self::connect_with(ip, SdcpOptions::default())
    }

    /// [`connect`](Self::connect) with explicit settings.
    pub fn connect_with(ip: IpAddr, opts: SdcpOptions) -> Result<Self> {
        let printer = probe_addr(
            SocketAddr::new(ip, opts.discovery_port),
            opts.connect_timeout,
        )?;
        Self::connect_to(&printer, opts)
    }

    /// Connect to a printer found by discovery.
    pub fn connect_to(printer: &DiscoveredPrinter, opts: SdcpOptions) -> Result<Self> {
        if printer.protocol != Protocol::SdcpV3 {
            return Err(Error::InvalidInput(format!(
                "printer at {} speaks {:?} ({}), not SDCP V3",
                printer.ip, printer.protocol, printer.protocol_version
            )));
        }
        if printer.mainboard_id.is_empty() {
            return Err(Error::Protocol("discovery reply has no MainboardID".into()));
        }
        let (reader, writer) = ws::connect(
            SocketAddr::new(printer.ip, opts.ws_port),
            "/websocket",
            opts.connect_timeout,
        )?;
        let writer = Arc::new(Mutex::new(writer));
        let shared = Arc::new(Shared {
            pending: Mutex::new(HashMap::new()),
            cache: Mutex::new(Cache::default()),
            changed: Condvar::new(),
            subscribers: Mutex::new(Vec::new()),
            connected: AtomicBool::new(true),
            unanswered: AtomicBool::new(false),
        });
        log::info!(
            "connected to printer {:?} ({} {}) at {}",
            printer.name,
            printer.brand_name,
            printer.machine_name,
            printer.ip
        );
        let handle = {
            let (writer, shared, heartbeat) = (writer.clone(), shared.clone(), opts.heartbeat);
            std::thread::Builder::new()
                .name("sdcp-reader".into())
                .spawn(move || reader_loop(reader, writer, shared, heartbeat))?
        };
        Ok(Self {
            printer: printer.clone(),
            opts,
            writer,
            shared,
            reader: Some(handle),
            camera_on: AtomicBool::new(false),
        })
    }

    pub fn printer(&self) -> &DiscoveredPrinter {
        &self.printer
    }

    pub fn options(&self) -> &SdcpOptions {
        &self.opts
    }

    pub fn is_connected(&self) -> bool {
        self.shared.connected.load(Ordering::SeqCst)
    }

    /// Receive every push from now on. Drop the receiver to unsubscribe.
    pub fn subscribe(&self) -> Receiver<SdcpEvent> {
        let (tx, rx) = mpsc::channel();
        lock(&self.shared.subscribers).push(tx);
        rx
    }

    /// Most recent status push, without asking the printer.
    pub fn last_status(&self) -> Option<PrinterStatus> {
        lock(&self.shared.cache).status.clone()
    }

    /// Send a command and return the response's inner `Data` object, after
    /// checking that `Ack` (if present) is 0.
    pub fn command(&self, cmd: u16, data: Value) -> Result<Value> {
        let inner = self.request(cmd, data)?;
        match int(&inner, "Ack") {
            Some(0) | None => Ok(inner),
            Some(ack) => Err(Error::Rejected {
                cmd,
                ack,
                meaning: ack_meaning(cmd, ack),
            }),
        }
    }

    /// Send a command and return the response's inner `Data` object as is.
    pub fn request(&self, cmd: u16, data: Value) -> Result<Value> {
        if !self.is_connected() {
            return Err(Error::Disconnected);
        }
        let request_id = hex(&{
            let mut b = [0u8; 16];
            crate::random::fill(&mut b)?;
            b
        });
        let envelope = json!({
            "Id": if self.printer.id.is_empty() { &self.printer.mainboard_id } else { &self.printer.id },
            "Data": {
                "Cmd": cmd,
                "Data": data,
                "RequestID": request_id,
                "MainboardID": self.printer.mainboard_id,
                "TimeStamp": SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs()),
                "From": 0,
            },
            "Topic": format!("sdcp/request/{}", self.printer.mainboard_id),
        });
        let (tx, rx) = mpsc::channel();
        lock(&self.shared.pending).insert(request_id.clone(), tx);
        log::debug!("to printer: command {cmd} {data}");
        let sent = lock(&self.writer).send_text(&envelope.to_string());
        if let Err(e) = sent {
            lock(&self.shared.pending).remove(&request_id);
            log::warn!("could not send command {cmd} to the printer: {e}");
            return Err(e);
        }
        let reply = rx.recv_timeout(self.opts.request_timeout);
        lock(&self.shared.pending).remove(&request_id);
        match reply {
            Ok(data) => {
                log::trace!("from printer: answer to command {cmd}: {data}");
                Ok(data.get("Data").cloned().unwrap_or(Value::Null))
            }
            Err(RecvTimeoutError::Timeout) => {
                // If the printer stays silent, the reader counts it as gone.
                self.shared.unanswered.store(true, Ordering::SeqCst);
                log::warn!(
                    "the printer did not answer command {cmd} within {:?}",
                    self.opts.request_timeout
                );
                Err(Error::Timeout(format!(
                    "no response to command {cmd} within {:?}",
                    self.opts.request_timeout
                )))
            }
            Err(RecvTimeoutError::Disconnected) => Err(Error::Disconnected),
        }
    }

    /// Ask for and return a fresh status report (Cmd 0).
    pub fn status(&self) -> Result<PrinterStatus> {
        let seq = lock(&self.shared.cache).status_seq;
        self.command(cmd::STATUS, json!({}))?;
        self.wait_cache(|c| (c.status_seq > seq).then(|| c.status.clone()).flatten())
            .ok_or_else(|| Error::Timeout("printer acknowledged but sent no status".into()))
    }

    /// Ask for and return the printer's attributes (Cmd 1).
    pub fn attributes(&self) -> Result<Attributes> {
        let seq = lock(&self.shared.cache).attributes_seq;
        self.command(cmd::ATTRIBUTES, json!({}))?;
        self.wait_cache(|c| {
            (c.attributes_seq > seq)
                .then(|| c.attributes.clone())
                .flatten()
        })
        .ok_or_else(|| Error::Timeout("printer acknowledged but sent no attributes".into()))
    }

    /// List a folder: `"/local/"` for internal storage, `"/usb/"` for USB.
    pub fn file_list(&self, path: &str) -> Result<Vec<FileEntry>> {
        let inner = self.command(cmd::FILE_LIST, json!({ "Url": path }))?;
        // With no USB stick, firmware V1.5.2 lists placeholder entries with
        // empty names; they are not files.
        Ok(array(&inner, "FileList")
            .map(FileEntry::parse)
            .filter(|f| !f.name.trim_matches('/').is_empty())
            .collect())
    }

    /// `name`, or the first `stem-2.ext`, `stem-3.ext`… not yet in internal
    /// storage: uploading under it replaces nothing there.
    pub fn free_name(&self, name: &str) -> Result<String> {
        let files = self.file_list("/local/")?;
        Ok(crate::free_name(name, |n| {
            files.iter().any(|f| f.file_name() == n)
        }))
    }

    /// Delete files and folders (paths as the listing reports them).
    /// Returns the paths the printer could not delete.
    pub fn delete_files(&self, files: &[&str], folders: &[&str]) -> Result<Vec<String>> {
        let inner = self.request(
            cmd::DELETE_FILES,
            json!({ "FileList": files, "FolderList": folders }),
        )?;
        let failed: Vec<String> = array(&inner, "ErrData")
            .filter_map(|v| v.as_str().map(String::from))
            .collect();
        match int(&inner, "Ack") {
            Some(0) | None => Ok(failed),
            Some(_) if !failed.is_empty() => Ok(failed),
            Some(ack) => Err(Error::Rejected {
                cmd: cmd::DELETE_FILES,
                ack,
                meaning: None,
            }),
        }
    }

    /// Task ids of past prints (Cmd 320).
    pub fn history(&self) -> Result<Vec<String>> {
        let inner = self.command(cmd::HISTORY, json!({}))?;
        Ok(array(&inner, "HistoryData")
            .filter_map(|v| match v {
                Value::String(s) => Some(s.clone()),
                Value::Number(n) => Some(n.to_string()),
                _ => None,
            })
            .collect())
    }

    /// Details of past prints (Cmd 321).
    pub fn history_details(&self, task_ids: &[String]) -> Result<Vec<HistoryDetail>> {
        if task_ids.is_empty() {
            return Ok(Vec::new());
        }
        let inner = self.command(cmd::HISTORY_DETAILS, json!({ "Id": task_ids }))?;
        Ok(array(&inner, "HistoryDetailList")
            .map(HistoryDetail::parse)
            .collect())
    }

    /// Start printing a file already on the printer (Cmd 128).
    pub fn start_print(&self, filename: &str, start_layer: u32) -> Result<()> {
        self.command(
            cmd::START_PRINT,
            json!({ "Filename": filename, "StartLayer": start_layer }),
        )
        .map(drop)
    }

    pub fn pause(&self) -> Result<()> {
        self.command(cmd::PAUSE, json!({})).map(drop)
    }

    pub fn resume(&self) -> Result<()> {
        self.command(cmd::RESUME, json!({})).map(drop)
    }

    pub fn stop(&self) -> Result<()> {
        self.command(cmd::STOP, json!({})).map(drop)
    }

    /// Turn the camera stream on (returns its RTSP URL) or off. A stream
    /// left on is turned off when the client is dropped.
    pub fn set_camera(&self, enable: bool) -> Result<Option<String>> {
        log::info!(
            "turning the printer's camera {}",
            if enable { "on" } else { "off" }
        );
        if enable {
            // Counted as on before asking: a reply that comes late (or not
            // at all) may still have turned it on, and closing turns it off.
            self.camera_on.store(true, Ordering::SeqCst);
        }
        let inner = match self.command(cmd::VIDEO_STREAM, json!({ "Enable": i32::from(enable) })) {
            Ok(inner) => inner,
            Err(e) => {
                if enable && matches!(e, Error::Rejected { .. }) {
                    // The printer said no: the camera did not come on.
                    self.camera_on.store(false, Ordering::SeqCst);
                }
                return Err(e);
            }
        };
        self.camera_on.store(enable, Ordering::SeqCst);
        Ok(text(&inner, "VideoUrl").filter(|u| !u.is_empty()))
    }

    /// Tell the printer to abandon an upload (Cmd 255).
    pub fn cancel_upload(&self, uuid: &str, filename: &str) -> Result<()> {
        self.command(
            cmd::STOP_FILE_TRANSFER,
            json!({ "Uuid": uuid, "FileName": filename }),
        )
        .map(drop)
    }

    /// Upload a file as `name` in chunks (1 MiB unless the options say
    /// otherwise), then wait until the printer has checked it. `progress` is
    /// called as the bytes go out; setting `cancel` stops within the chunk
    /// being sent and tells the printer to drop the partial file. A chunk
    /// cut off by the network is sent again (up to three times); the
    /// printer's MD5 check of the whole file catches anything that still
    /// went wrong.
    pub fn upload(
        &self,
        source: UploadSource<'_>,
        name: &str,
        progress: &mut dyn FnMut(UploadProgress),
        cancel: &AtomicBool,
    ) -> Result<UploadReport> {
        validate_name(name)?;
        let mut data = Data::open(source)?;
        let total = data.len();
        if total == 0 {
            return Err(Error::InvalidInput(
                "refusing to upload an empty file".into(),
            ));
        }
        let error_seq = lock(&self.shared.cache).error_seq;

        // Every chunk carries the whole file's MD5, so it comes first: one
        // pass over the file.
        let mut md5 = Md5::new();
        let mut buf = Vec::new();
        let mut done = 0u64;
        while done < total {
            if cancel.load(Ordering::SeqCst) {
                return Err(Error::Cancelled);
            }
            let n = (total - done).min(8 * DOCUMENTED_CHUNK as u64) as usize;
            md5.update(data.chunk(done, n, &mut buf)?);
            done += n as u64;
            progress(UploadProgress {
                phase: UploadPhase::Hashing,
                done,
                total,
            });
        }
        let md5 = hex(&md5.finalize());

        let progress = std::cell::RefCell::new(progress);
        let mut chunk = self.opts.chunk_size.max(1);
        let send_start = Instant::now();
        let (uuid, chunks, retries, timing) = loop {
            let uuid = crate::random::uuid_v4()?;
            let job = Transfer {
                name,
                md5: &md5,
                uuid: &uuid,
                total,
                chunk,
            };
            match self.send_chunks(&job, &mut data, &mut buf, &progress, cancel) {
                Ok((chunks, retries, timing)) => break (uuid, chunks, retries, timing),
                // A size beyond the document, refused at once: start again
                // at the documented size.
                Err((0, _, e)) if chunk > DOCUMENTED_CHUNK && !matches!(e, Error::Cancelled) => {
                    log::warn!(
                        "printer refused a {} MiB chunk ({e}); sending in 1 MiB chunks",
                        chunk / DOCUMENTED_CHUNK
                    );
                    let _ = self.cancel_upload(&uuid, name);
                    chunk = DOCUMENTED_CHUNK;
                }
                Err((_, started, e)) => {
                    // Bytes went out: the printer may hold part of the file.
                    if started {
                        let _ = self.cancel_upload(&uuid, name);
                    }
                    return Err(e);
                }
            }
        };
        let send_time = send_start.elapsed();
        log::info!(
            "sent {:.1} MB in {chunks} chunks of {} KiB in {:.1} s ({:.2} MB/s): connecting {:.1} s, \
             writing {:.1} s, waiting for the printer's replies {:.1} s, {retries} chunks sent again",
            total as f64 / 1e6,
            chunk / 1024,
            send_time.as_secs_f64(),
            total as f64 / 1e6 / send_time.as_secs_f64().max(1e-6),
            timing.connect.as_secs_f64(),
            timing.send.as_secs_f64(),
            timing.wait.as_secs_f64(),
        );

        let check_start = Instant::now();
        (progress.borrow_mut())(UploadProgress {
            phase: UploadPhase::Checking,
            done: total,
            total,
        });
        let listed = self.wait_file_check(name, error_seq, cancel)?;
        Ok(UploadReport {
            name: name.to_string(),
            size: total,
            md5,
            uuid,
            chunks,
            chunk_size: chunk,
            retries,
            timing,
            send_time,
            check_time: check_start.elapsed(),
            listed,
        })
    }

    /// Send every chunk of `job`, one after another (the printer takes them
    /// only in order and closes the connection after each). Returns the
    /// chunk count, the chunks sent again and the time spent; an error comes
    /// with the number of chunks the printer had accepted and whether any
    /// request had begun.
    fn send_chunks(
        &self,
        job: &Transfer<'_>,
        data: &mut Data<'_>,
        buf: &mut Vec<u8>,
        progress: &std::cell::RefCell<&mut dyn FnMut(UploadProgress)>,
        cancel: &AtomicBool,
    ) -> std::result::Result<(usize, usize, http::Timing), (usize, bool, Error)> {
        let addr = SocketAddr::new(self.printer.ip, self.opts.http_port);
        let plan = chunk_plan(job.total, job.chunk as u64);
        let timeout = self.opts.chunk_timeout * job.chunk.div_ceil(DOCUMENTED_CHUNK) as u32;
        let mut timing = http::Timing::default();
        let mut retries = 0;
        let mut index = 0;
        // Tries left for the chunk at `index`, and whether an earlier try of
        // it was cut off (so the printer may have it already).
        let mut tries = CHUNK_TRIES;
        let mut cut_off = false;
        while index < plan.len() {
            let (offset, len) = plan[index];
            if cancel.load(Ordering::SeqCst) {
                return Err((index, index > 0 || retries > 0, Error::Cancelled));
            }
            let bytes = data
                .chunk(offset, len as usize, buf)
                .map_err(|e| (index, index > 0 || retries > 0, e))?;
            let report = |share: f64| {
                (progress.borrow_mut())(UploadProgress {
                    phase: UploadPhase::Sending,
                    done: offset + (share * len as f64) as u64,
                    total: job.total,
                });
            };
            let sent = send_chunk(
                addr,
                job,
                offset,
                bytes,
                timeout,
                &Progress::new(&report, cancel),
            );
            match sent {
                Ok(t) => {
                    log::debug!(
                        "chunk {}/{} at {offset}: connect {:?}, write {:?}, reply {:?}",
                        index + 1,
                        plan.len(),
                        t.connect,
                        t.send,
                        t.wait
                    );
                    timing += t;
                    index += 1;
                    tries = CHUNK_TRIES;
                    cut_off = false;
                }
                Err(ChunkError::Network(Error::Cancelled)) => {
                    return Err((index, true, Error::Cancelled));
                }
                Err(ChunkError::Network(e)) if tries > 1 => {
                    log::warn!(
                        "chunk {} at {offset} was cut off ({e}); sending it again",
                        index + 1
                    );
                    tries -= 1;
                    retries += 1;
                    cut_off = true;
                    std::thread::sleep(Duration::from_millis(500 * (CHUNK_TRIES - tries) as u64));
                }
                // The cut-off try did reach the printer: it is further on.
                // Go on with the next chunk, whose own reply settles it.
                Err(ChunkError::Refused(codes, _)) if cut_off && codes.contains(&-2) => {
                    log::info!("the printer already had chunk {} at {offset}", index + 1);
                    index += 1;
                    tries = CHUNK_TRIES;
                    cut_off = false;
                }
                Err(ChunkError::Network(e) | ChunkError::Refused(_, e)) => {
                    return Err((index, true, e));
                }
            }
        }
        Ok((plan.len(), retries, timing))
    }

    /// Wait until the printer is no longer receiving or checking the file.
    /// Returns whether the file is in the `/local/` listing.
    fn wait_file_check(&self, name: &str, error_seq: u64, cancel: &AtomicBool) -> Result<bool> {
        let start = Instant::now();
        let mut seen_busy = false;
        let is_listed = || {
            self.file_list("/local/")
                .map(|files| files.iter().any(|f| f.file_name() == name))
                .unwrap_or(false)
        };
        loop {
            self.check_upload_errors(error_seq)?;
            if cancel.load(Ordering::SeqCst) {
                return Err(Error::Cancelled);
            }
            if start.elapsed() > self.opts.file_check_timeout {
                return Err(Error::Timeout(
                    "printer did not finish checking the uploaded file".into(),
                ));
            }
            match self.status() {
                Ok(s)
                    if s.current.iter().any(|m| {
                        matches!(
                            m,
                            MachineState::FileTransferring | MachineState::CheckingFile
                        )
                    }) =>
                {
                    seen_busy = true;
                }
                Ok(_) => {
                    // The check may not have begun yet if we never saw the
                    // busy state; the listing settles that.
                    let listed = is_listed();
                    if seen_busy || listed || start.elapsed() > Duration::from_secs(15) {
                        self.check_upload_errors(error_seq)?;
                        return Ok(listed);
                    }
                }
                Err(Error::Disconnected) => return Err(Error::Disconnected),
                Err(_) => {}
            }
            std::thread::sleep(Duration::from_millis(250));
        }
    }

    fn check_upload_errors(&self, since: u64) -> Result<()> {
        let cache = lock(&self.shared.cache);
        match cache.errors.iter().find(|(seq, _, _)| *seq > since) {
            Some((_, code, raw)) => Err(Error::FileCheck {
                code: *code,
                detail: raw.to_string(),
            }),
            None => Ok(()),
        }
    }

    fn wait_cache<T>(&self, mut pick: impl FnMut(&Cache) -> Option<T>) -> Option<T> {
        let deadline = Instant::now() + self.opts.request_timeout;
        let mut cache = lock(&self.shared.cache);
        loop {
            if let Some(v) = pick(&cache) {
                return Some(v);
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() || !self.is_connected() {
                return None;
            }
            cache = self
                .shared
                .changed
                .wait_timeout(cache, left)
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
    }

    /// Close the connection (also happens on drop).
    pub fn close(mut self) {
        self.shutdown();
    }

    fn shutdown(&mut self) {
        log::debug!("closing the connection to printer {}", self.printer.ip);
        if self.camera_on.swap(false, Ordering::SeqCst) && self.is_connected() {
            let _ = self.request(cmd::VIDEO_STREAM, json!({ "Enable": 0 }));
        }
        lock(&self.writer).close();
        if let Some(h) = self.reader.take() {
            let _ = h.join();
        }
    }
}

impl Drop for SdcpClient {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn array<'a>(v: &'a Value, key: &str) -> impl Iterator<Item = &'a Value> {
    v.get(key)
        .and_then(Value::as_array)
        .map(|a| a.iter())
        .into_iter()
        .flatten()
}

fn ack_meaning(cmd: u16, ack: i64) -> Option<&'static str> {
    match cmd {
        cmd::START_PRINT => start_print_ack_meaning(ack),
        cmd::VIDEO_STREAM => match ack {
            1 => Some("too many camera streams open"),
            2 => Some("printer has no camera"),
            _ => None,
        },
        cmd::STOP_FILE_TRANSFER => match ack {
            1 => Some("no file transfer in progress"),
            2 => Some("printer is already checking the file"),
            3 => Some("file not found"),
            _ => None,
        },
        _ => None,
    }
}

/// `(offset, length)` of each chunk. No empty chunk, even when `total` is an
/// exact multiple of `chunk`; nothing at all for an empty file.
pub fn chunk_plan(total: u64, chunk: u64) -> Vec<(u64, u64)> {
    let chunk = chunk.max(1);
    (0..total.div_ceil(chunk))
        .map(|i| {
            let offset = i * chunk;
            (offset, chunk.min(total - offset))
        })
        .collect()
}

fn validate_name(name: &str) -> Result<()> {
    if name.is_empty()
        || name == "."
        || name == ".."
        || name.len() > 200
        || name
            .chars()
            .any(|c| c == '/' || c == '\\' || c == '"' || c.is_control())
    {
        return Err(Error::InvalidInput(format!(
            "{name:?} is not a usable file name on the printer"
        )));
    }
    Ok(())
}

/// One upload in progress: what every chunk of it carries.
struct Transfer<'a> {
    name: &'a str,
    md5: &'a str,
    uuid: &'a str,
    total: u64,
    chunk: usize,
}

enum ChunkError {
    /// The request did not complete (or was cancelled).
    Network(Error),
    /// The printer answered with a refusal; its error codes.
    Refused(Vec<i64>, Error),
}

/// POST one chunk, the form's fields and the chunk's bytes sent without
/// first copying them into one body.
fn send_chunk(
    addr: SocketAddr,
    job: &Transfer<'_>,
    offset: u64,
    bytes: &[u8],
    timeout: Duration,
    progress: &Progress<'_>,
) -> std::result::Result<http::Timing, ChunkError> {
    let mut form = Multipart::new().map_err(ChunkError::Network)?;
    form.text("S-File-MD5", job.md5);
    form.text("Check", "1");
    form.text("Offset", &offset.to_string());
    form.text("Uuid", job.uuid);
    form.text("TotalSize", &job.total.to_string());
    let (content_type, before, after) = form.finish_around_file("File", job.name);
    let req = Request::post_parts(
        "/uploadFile/upload",
        content_type,
        vec![&before, bytes, &after],
    );
    let (resp, timing) =
        http::send_timed(addr, &req, timeout, progress).map_err(ChunkError::Network)?;
    check_chunk_reply(&resp).map_err(|e| ChunkError::Refused(refusal_codes(&resp), e))?;
    Ok(timing)
}

/// The error codes in a refused chunk's reply (`messages[].message`).
fn refusal_codes(resp: &http::Response) -> Vec<i64> {
    let Ok(body) = resp.json() else {
        return Vec::new();
    };
    array(&body, "messages")
        .filter_map(|m| {
            let msg = m.get("message")?;
            msg.as_i64().or_else(|| msg.as_str()?.parse().ok())
        })
        .collect()
}

fn check_chunk_reply(resp: &http::Response) -> Result<()> {
    if !resp.is_success() {
        return Err(Error::Http {
            status: resp.status,
            body: resp.text(),
        });
    }
    let body = resp.json()?;
    if body.get("success") == Some(&Value::Bool(true)) {
        return Ok(());
    }
    let detail = match body.get("messages") {
        Some(Value::Array(items)) => items
            .iter()
            .map(|m| match (m.get("field"), m.get("message")) {
                (_, Some(msg)) => {
                    let code = msg.as_i64().or_else(|| msg.as_str()?.parse().ok());
                    let meaning = match code {
                        Some(-1) => "illegal offset",
                        Some(-2) => "offset mismatch",
                        Some(-3) => "printer could not open the file",
                        Some(-4) => "unknown error",
                        _ => "",
                    };
                    format!("{msg} {meaning}").trim().to_string()
                }
                _ => m.to_string(),
            })
            .collect::<Vec<_>>()
            .join("; "),
        _ => body.to_string(),
    };
    Err(Error::Upload(detail))
}

/// Random-access reader over a file or a byte slice.
enum Data<'a> {
    File(File, u64),
    Bytes(&'a [u8]),
}

impl<'a> Data<'a> {
    fn open(source: UploadSource<'a>) -> Result<Self> {
        Ok(match source {
            UploadSource::File(path) => {
                let f = File::open(path)?;
                let len = f.metadata()?.len();
                Data::File(f, len)
            }
            UploadSource::Bytes(b) => Data::Bytes(b),
        })
    }

    fn len(&self) -> u64 {
        match self {
            Data::File(_, len) => *len,
            Data::Bytes(b) => b.len() as u64,
        }
    }

    /// The `len` bytes at `offset`: straight from the bytes, or read from
    /// the file into `buf`. A file that has shrunk meanwhile is an error.
    fn chunk<'b>(&'b mut self, offset: u64, len: usize, buf: &'b mut Vec<u8>) -> Result<&'b [u8]> {
        let changed = || Error::InvalidInput("file changed size while uploading".into());
        match self {
            Data::File(f, _) => {
                buf.resize(len, 0);
                f.seek(SeekFrom::Start(offset))?;
                f.read_exact(buf).map_err(|e| match e.kind() {
                    std::io::ErrorKind::UnexpectedEof => changed(),
                    _ => e.into(),
                })?;
                Ok(&buf[..])
            }
            Data::Bytes(b) => {
                let start = offset as usize;
                b.get(start..start + len).ok_or_else(changed)
            }
        }
    }
}

fn reader_loop(
    mut reader: WsReader,
    writer: Arc<Mutex<WsWriter>>,
    shared: Arc<Shared>,
    heartbeat: Duration,
) {
    let mut last_ping = Instant::now();
    // When the printer last said anything, and whether it answers pings.
    let mut last_heard = Instant::now();
    let mut answers_pings = false;
    loop {
        let polled = reader.poll(Duration::from_millis(250));
        if let Ok(Some(_)) = &polled {
            last_heard = Instant::now();
            shared.unanswered.store(false, Ordering::SeqCst);
        }
        match polled {
            Ok(Some(Message::Text(t))) => {
                answers_pings |= t == "pong";
                handle_text(&shared, &t)
            }
            Ok(Some(Message::Binary(b))) => {
                if let Ok(t) = std::str::from_utf8(&b) {
                    handle_text(&shared, t);
                }
            }
            Ok(Some(Message::Ping(p))) => {
                let _ = lock(&writer).send_pong(&p);
            }
            Ok(Some(Message::Pong(_))) | Ok(None) => {}
            Ok(Some(Message::Close(_))) => {
                log::info!("the printer closed the connection");
                break;
            }
            Err(e) => {
                log::warn!("lost the connection to the printer: {e}");
                break;
            }
        }
        // A printer that lost power or its network often sends nothing to
        // close the connection. One that stops answering pings, or a
        // command, for three heartbeats is taken as gone, so the watcher
        // reconnects instead of showing old news as live.
        let silent = last_heard.elapsed();
        if !heartbeat.is_zero()
            && silent >= heartbeat * 3
            && (answers_pings || shared.unanswered.load(Ordering::SeqCst))
        {
            log::warn!("the printer has said nothing for {silent:?}; taking it as gone");
            break;
        }
        if last_ping.elapsed() >= heartbeat {
            last_ping = Instant::now();
            if lock(&writer).send_text("ping").is_err() {
                break;
            }
        }
    }
    shared.connected.store(false, Ordering::SeqCst);
    lock(&writer).close();
    lock(&shared.pending).clear();
    {
        let _cache = lock(&shared.cache);
        shared.changed.notify_all();
    }
    broadcast(&shared, SdcpEvent::Disconnected);
}

fn broadcast(shared: &Shared, event: SdcpEvent) {
    lock(&shared.subscribers).retain(|s| s.send(event.clone()).is_ok());
}

fn handle_text(shared: &Shared, text_msg: &str) {
    let Ok(msg) = serde_json::from_str::<Value>(text_msg) else {
        return; // "pong" and anything else that is not JSON
    };
    let topic = msg.get("Topic").and_then(Value::as_str).unwrap_or_default();
    let kind = topic.split('/').nth(1).unwrap_or_default();
    if let Some(status) = msg.get("Status").filter(|s| s.is_object()) {
        let status = PrinterStatus::parse(status);
        {
            let mut cache = lock(&shared.cache);
            if cache.status.as_ref() != Some(&status) {
                log::debug!("printer status now {status:?}");
            }
            cache.status = Some(status.clone());
            cache.status_seq += 1;
            shared.changed.notify_all();
        }
        broadcast(shared, SdcpEvent::Status(status));
    } else if let Some(attrs) = msg.get("Attributes").filter(|a| a.is_object()) {
        let attrs = Attributes::parse(attrs);
        {
            let mut cache = lock(&shared.cache);
            cache.attributes = Some(attrs.clone());
            cache.attributes_seq += 1;
            shared.changed.notify_all();
        }
        broadcast(shared, SdcpEvent::Attributes(attrs));
    } else if kind == "error" {
        let data = msg.get("Data").cloned().unwrap_or(Value::Null);
        let code = data
            .get("Data")
            .and_then(|d| int(d, "ErrorCode"))
            .or_else(|| int(&data, "ErrorCode"));
        {
            let mut cache = lock(&shared.cache);
            cache.error_seq += 1;
            let seq = cache.error_seq;
            cache.errors.push((seq, code, data.clone()));
            if cache.errors.len() > 32 {
                cache.errors.remove(0);
            }
            shared.changed.notify_all();
        }
        log::warn!("the printer reported error {code:?}: {data}");
        broadcast(shared, SdcpEvent::Error { code, raw: data });
    } else if kind == "notice" {
        broadcast(
            shared,
            SdcpEvent::Notice(msg.get("Data").cloned().unwrap_or(msg)),
        );
    } else if let Some(data) = msg.get("Data") {
        let Some(id) = data.get("RequestID").and_then(Value::as_str) else {
            return;
        };
        // Unknown ids (another client's request, or one we gave up on) are
        // ignored rather than treated as errors.
        if let Some(tx) = lock(&shared.pending).remove(id) {
            let _ = tx.send(data.clone());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chunk_plan_edges() {
        const MIB: u64 = 1024 * 1024;
        assert!(chunk_plan(0, MIB).is_empty());
        assert_eq!(chunk_plan(1, MIB), [(0, 1)]);
        assert_eq!(chunk_plan(MIB, MIB), [(0, MIB)]);
        assert_eq!(chunk_plan(2 * MIB, MIB), [(0, MIB), (MIB, MIB)]);
        assert_eq!(
            chunk_plan(2 * MIB + 5, MIB),
            [(0, MIB), (MIB, MIB), (2 * MIB, 5)]
        );
        // 70 MiB exactly: 70 chunks, the last at 69 MiB, no empty 71st.
        let p = chunk_plan(73_400_320, MIB);
        assert_eq!(p.len(), 70);
        assert_eq!(p[69], (72_351_744, MIB));
    }

    #[test]
    fn names_are_checked() {
        assert!(validate_name("offgrid-slicer-test.goo").is_ok());
        for bad in ["", "..", "a/b.goo", "a\\b", "x\ny", "q\"uote"] {
            assert!(validate_name(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn chunk_reply_errors() {
        let ok = http::Response {
            status: 200,
            headers: vec![],
            body: br#"{"success":true,"code":"000000","messages":null,"data":{}}"#.to_vec(),
        };
        assert!(check_chunk_reply(&ok).is_ok());
        let bad = http::Response {
            body: br#"{"success":false,"code":"111111","messages":[{"field":"common_field","message":-2}],"data":{}}"#.to_vec(),
            ..ok.clone()
        };
        let e = check_chunk_reply(&bad).unwrap_err().to_string();
        assert!(e.contains("offset mismatch"), "{e}");
        let garbage = http::Response {
            body: b"<html>".to_vec(),
            ..ok.clone()
        };
        assert!(check_chunk_reply(&garbage).is_err());
        let http_err = http::Response { status: 500, ..ok };
        assert!(matches!(
            check_chunk_reply(&http_err),
            Err(Error::Http { status: 500, .. })
        ));
    }

    #[test]
    fn routing_ignores_unknown_and_malformed() {
        let shared = Shared {
            pending: Mutex::new(HashMap::new()),
            cache: Mutex::new(Cache::default()),
            changed: Condvar::new(),
            subscribers: Mutex::new(Vec::new()),
            connected: AtomicBool::new(true),
            unanswered: AtomicBool::new(false),
        };
        let (tx, rx) = mpsc::channel();
        lock(&shared.pending).insert("mine".into(), tx);
        for junk in [
            "pong",
            "{",
            "[]",
            "null",
            r#"{"Topic":"sdcp/response/x","Data":{"RequestID":"someone-else","Data":{"Ack":0}}}"#,
            r#"{"Topic":"sdcp/whatever/x","Data":7}"#,
            r#"{"Topic":"sdcp/response/x","Data":{"RequestID":5}}"#,
            r#"{"Status":"not an object"}"#,
        ] {
            handle_text(&shared, junk);
        }
        assert!(rx.try_recv().is_err());
        handle_text(
            &shared,
            r#"{"Topic":"sdcp/response/x","Data":{"RequestID":"mine","Cmd":0,"Data":{"Ack":0}}}"#,
        );
        assert_eq!(rx.try_recv().unwrap()["Data"]["Ack"], 0);
        handle_text(
            &shared,
            r#"{"Topic":"sdcp/error/x","Data":{"Data":{"ErrorCode":"1"}}}"#,
        );
        assert_eq!(lock(&shared.cache).errors[0].1, Some(1));
    }
}
