//! The live feed: one background thread that (optionally) turns the
//! printer's camera on over SDCP, plays its RTSP stream, decodes it in
//! hardware and leaves the newest RGBA frame in a one-slot mailbox for the
//! UI to take. Stopping tears the RTSP session down and turns the camera
//! off again if this feed turned it on.

use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use rs_printer::SdcpClient;

use crate::decode::{self, Decoder};
use crate::error::{Error, Result};
use crate::h264::Depacketizer;
use crate::rtsp::{self, Packet, RtspSession};

/// Settings for a [`CameraFeed`].
#[derive(Clone)]
pub struct CameraOptions {
    /// Scale frames (in the hardware decoder) to at most this width.
    /// `None` keeps the camera's size.
    pub max_width: Option<u32>,
    /// Connect timeout and wait for each RTSP reply.
    pub timeout: Duration,
    /// Give up when no frame was decoded for this long.
    pub stall_timeout: Duration,
    /// Called (on the feed thread) after each new frame and when the feed
    /// stops or fails, e.g. to request a UI repaint. Keep it cheap.
    pub on_update: Option<Arc<dyn Fn() + Send + Sync>>,
}

impl Default for CameraOptions {
    fn default() -> Self {
        Self {
            max_width: None,
            timeout: Duration::from_secs(5),
            stall_timeout: Duration::from_secs(10),
            on_update: None,
        }
    }
}

/// One decoded camera picture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    pub width: u32,
    pub height: u32,
    /// 8-bit RGBA, `width * height * 4` bytes, rows top to bottom.
    pub rgba: Vec<u8>,
    /// Counts decoded frames from 1.
    pub index: u64,
    /// RTP timestamp (90 kHz camera clock).
    pub rtp_timestamp: u32,
    /// When the first network packet of this picture arrived.
    pub received: Instant,
    /// When the RGBA frame was ready.
    pub decoded: Instant,
    /// Capture time by the printer's clock, from RTCP sender reports. Only
    /// comparable with this computer's clock if both are NTP-synchronised.
    pub capture_time: Option<SystemTime>,
}

impl Frame {
    /// Time from the first packet's arrival to the finished RGBA frame
    /// (network reassembly + decode + colour conversion).
    pub fn pipeline_latency(&self) -> Duration {
        self.decoded.saturating_duration_since(self.received)
    }
}

/// Lifecycle of a feed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FeedState {
    /// Turning the camera on and opening the stream.
    Starting,
    /// Frames are arriving.
    Streaming,
    /// Stopped by an error; the text says why. Start a new feed to retry.
    Failed(String),
    /// Stopped by [`CameraFeed::stop`] (or drop).
    Stopped,
}

/// A snapshot of the feed's state and counters.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FeedStatus {
    pub state: FeedState,
    /// RTSP URL being played.
    pub url: Option<String>,
    /// This feed switched the camera on over SDCP and will switch it off
    /// when it stops. `false` when playing a URL, or when the printer had
    /// no free stream slot and the feed joined the running stream.
    pub camera_turned_on: bool,
    /// How RTP arrives (TCP interleaved or UDP).
    pub transport: Option<rtsp::TransportKind>,
    /// Stream size as encoded (frames may be scaled down).
    pub coded_size: Option<(u32, u32)>,
    /// Whether VideoToolbox reports the hardware decoder in use.
    pub hardware_decoder: Option<bool>,
    pub frames_decoded: u64,
    /// Frames replaced before anyone took them.
    pub frames_skipped: u64,
    pub decode_errors: u64,
    pub rtp_packets: u64,
    pub lost_packets: u64,
    /// Pictures dropped as damaged or undecodable (waiting for a key frame).
    pub dropped_pictures: u64,
}

impl FeedStatus {
    fn new() -> Self {
        Self {
            state: FeedState::Starting,
            url: None,
            camera_turned_on: false,
            transport: None,
            coded_size: None,
            hardware_decoder: None,
            frames_decoded: 0,
            frames_skipped: 0,
            decode_errors: 0,
            rtp_packets: 0,
            lost_packets: 0,
            dropped_pictures: 0,
        }
    }
}

struct Shared {
    stop: AtomicBool,
    status: Mutex<FeedStatus>,
    frame: Mutex<Option<Frame>>,
    frame_ready: Condvar,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// A running camera feed. Poll [`latest`](Self::latest) for frames;
/// dropping it (or [`stop`](Self::stop)) ends the stream.
pub struct CameraFeed {
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

enum Source {
    Printer(IpAddr),
    Url(String),
}

impl CameraFeed {
    /// Connect to the SDCP V3 printer at `ip`, turn its camera on and play
    /// the stream. The camera is turned off again when the feed stops.
    pub fn start(ip: IpAddr, opts: CameraOptions) -> Result<Self> {
        decode::supported()?;
        Self::spawn(Source::Printer(ip), opts)
    }

    /// Play an RTSP URL directly (the caller manages the camera's power).
    pub fn open_url(url: &str, opts: CameraOptions) -> Result<Self> {
        decode::supported()?;
        rtsp::parse_url(url)?;
        Self::spawn(Source::Url(url.to_string()), opts)
    }

    fn spawn(source: Source, opts: CameraOptions) -> Result<Self> {
        log::info!(
            "camera feed starting from {}",
            match &source {
                Source::Printer(ip) => ip.to_string(),
                Source::Url(url) => url.clone(),
            }
        );
        let shared = Arc::new(Shared {
            stop: AtomicBool::new(false),
            status: Mutex::new(FeedStatus::new()),
            frame: Mutex::new(None),
            frame_ready: Condvar::new(),
        });
        let thread = {
            let shared = shared.clone();
            std::thread::Builder::new()
                .name("camera-feed".into())
                .spawn(move || run(&source, &opts, &shared))?
        };
        Ok(Self {
            shared,
            thread: Some(thread),
        })
    }

    /// Take the newest frame not yet taken, if any. Never blocks.
    pub fn latest(&self) -> Option<Frame> {
        lock(&self.shared.frame).take()
    }

    /// Wait up to `timeout` for a new frame. Returns early with `None` if
    /// the feed fails or stops.
    pub fn wait_frame(&self, timeout: Duration) -> Option<Frame> {
        let deadline = Instant::now() + timeout;
        let mut slot = lock(&self.shared.frame);
        loop {
            if let Some(f) = slot.take() {
                return Some(f);
            }
            let finished = matches!(
                lock(&self.shared.status).state,
                FeedState::Failed(_) | FeedState::Stopped
            );
            let left = deadline.saturating_duration_since(Instant::now());
            if finished || left.is_zero() {
                return None;
            }
            slot = self
                .shared
                .frame_ready
                .wait_timeout(slot, left)
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
    }

    pub fn status(&self) -> FeedStatus {
        lock(&self.shared.status).clone()
    }

    /// Stop the stream and wait for the teardown (normally well under a
    /// second; up to the SDCP request timeout if the printer is slow to
    /// acknowledge turning the camera off).
    pub fn stop(mut self) -> FeedStatus {
        self.shutdown();
        self.status()
    }

    fn shutdown(&mut self) {
        self.shared.stop.store(true, Ordering::SeqCst);
        if let Some(t) = self.thread.take() {
            log::debug!("camera feed stopping");
            let _ = t.join();
        }
    }
}

impl Drop for CameraFeed {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn run(source: &Source, opts: &CameraOptions, shared: &Shared) {
    let mut printer: Option<SdcpClient> = None;
    let result = stream(source, opts, shared, &mut printer);
    let mut outcome = result.map_err(|e| e.to_string());
    if let Some(client) = printer.take() {
        // We turned the camera on, so turn it off (also frees the printer's
        // limited stream slot). `close` would retry it, so report it here.
        if let Err(e) = client.set_camera(false) {
            outcome = outcome.and(Err(format!("could not turn the camera off: {e}")));
        }
        client.close();
    }
    match &outcome {
        Ok(()) => log::info!("camera feed stopped"),
        Err(e) => log::warn!("camera feed failed: {e}"),
    }
    lock(&shared.status).state = match outcome {
        Ok(()) => FeedState::Stopped,
        Err(e) => FeedState::Failed(e),
    };
    shared.frame_ready.notify_all();
    if let Some(cb) = &opts.on_update {
        cb();
    }
}

fn stream(
    source: &Source,
    opts: &CameraOptions,
    shared: &Shared,
    printer: &mut Option<SdcpClient>,
) -> Result<()> {
    let stopped = || shared.stop.load(Ordering::SeqCst);
    let mut slots_full = false;
    let url = match source {
        Source::Url(url) => url.clone(),
        Source::Printer(ip) => {
            let client = SdcpClient::connect(*ip)?;
            match client.set_camera(true) {
                Ok(url) => {
                    // From here on the camera is ours to switch off, even
                    // if the reply has no usable URL.
                    *printer = Some(client);
                    lock(&shared.status).camera_turned_on = true;
                    url.ok_or_else(|| {
                        Error::Protocol(
                            "printer turned the camera on but sent no stream URL".into(),
                        )
                    })?
                }
                Err(e @ (rs_printer::Error::Timeout(_) | rs_printer::Error::Disconnected)) => {
                    // The camera may have come on without the reply
                    // arriving: keep the client, so it is turned off.
                    *printer = Some(client);
                    return Err(e.into());
                }
                Err(rs_printer::Error::Rejected { ack: 1, .. }) => {
                    // Every stream slot is taken (some clients never give
                    // theirs back), but the printer keeps
                    // serving the running stream. Join it without taking
                    // ownership: this camera is not ours to switch off.
                    // Path observed on the Saturn 4 Ultra, firmware V1.5.2.
                    slots_full = true;
                    format!("rtsp://{}/video", SocketAddr::new(*ip, 554))
                }
                Err(e) => return Err(e.into()),
            }
        }
    };
    lock(&shared.status).url = Some(url.clone());
    if stopped() {
        return Ok(());
    }

    let mut session = open_with_retry(&url, opts, &stopped).map_err(|e| {
        if slots_full {
            Error::Protocol(format!(
                "the printer has no free camera stream (all in use by other apps), \
                 and joining the running stream failed: {e}"
            ))
        } else {
            e
        }
    })?;
    lock(&shared.status).transport = Some(session.transport());
    let track = session.track().clone();
    let mut depack = Depacketizer::new(track.payload_type);
    depack.set_parameter_sets(track.sps, track.pps);

    let mut decoder: Option<(u64, Decoder)> = None;
    let mut fatal: Option<Error> = None;
    let mut consecutive_errors = 0u32;
    let mut index = 0u64;
    let mut last_progress = Instant::now();
    let mut sender_clock: Option<(SystemTime, u32)> = None;
    let mut last_rr = Instant::now() - Duration::from_secs(10);

    let result = loop {
        if stopped() {
            break Ok(());
        }
        let packet = match session.next_packet() {
            Ok(p) => p,
            Err(e) => break Err(e),
        };
        match packet {
            Packet::Rtp(data) => {
                depack.push(data, Instant::now(), |au| {
                    if fatal.is_some() {
                        return;
                    }
                    let Some((sps, pps)) = au.parameter_sets else {
                        return; // no SPS/PPS yet: cannot decode
                    };
                    if decoder
                        .as_ref()
                        .is_none_or(|(g, _)| *g != au.parameters_generation)
                    {
                        decoder = None; // tear the old session down first
                        match Decoder::new(sps, pps, opts.max_width) {
                            Ok(d) => {
                                let mut st = lock(&shared.status);
                                st.coded_size = Some(d.coded_size());
                                st.hardware_decoder = d.hardware();
                                drop(st);
                                decoder = Some((au.parameters_generation, d));
                            }
                            Err(e) => {
                                fatal = Some(e);
                                return;
                            }
                        }
                    }
                    let Some((_, d)) = decoder.as_mut() else {
                        return;
                    };
                    match d.decode(au.avcc) {
                        Ok(Some(img)) => {
                            consecutive_errors = 0;
                            index += 1;
                            last_progress = Instant::now();
                            let frame = Frame {
                                width: img.width,
                                height: img.height,
                                rgba: img.rgba,
                                index,
                                rtp_timestamp: au.timestamp,
                                received: au.first_packet,
                                decoded: last_progress,
                                capture_time: sender_clock.map(|(at, rtp)| {
                                    let ticks = au.timestamp.wrapping_sub(rtp) as i32;
                                    // H.264 RTP runs at 90 kHz (RFC 6184); the
                                    // Saturn 4 Ultra's SDP says 9000 by mistake.
                                    let offset = Duration::from_micros(
                                        u64::from(ticks.unsigned_abs()) * 1_000_000 / 90_000,
                                    );
                                    if ticks >= 0 { at + offset } else { at - offset }
                                }),
                            };
                            let replaced = lock(&shared.frame).replace(frame).is_some();
                            shared.frame_ready.notify_all();
                            let mut st = lock(&shared.status);
                            st.state = FeedState::Streaming;
                            st.frames_decoded = index;
                            st.frames_skipped += u64::from(replaced);
                            drop(st);
                            if let Some(cb) = &opts.on_update {
                                cb();
                            }
                        }
                        Ok(None) => {}
                        Err(e) => {
                            consecutive_errors += 1;
                            lock(&shared.status).decode_errors += 1;
                            if consecutive_errors >= 30 {
                                fatal = Some(e);
                            }
                        }
                    }
                });
                if let Some(e) = fatal.take() {
                    break Err(e);
                }
            }
            Packet::Rtcp(data) => {
                if let Some(sr) = sender_report(data) {
                    sender_clock = Some(sr);
                    // Answer with an empty receiver report,
                    // at most once a second.
                    if last_rr.elapsed() >= Duration::from_secs(1) {
                        last_rr = Instant::now();
                        if let Err(e) = session.send_rtcp(&rtsp::EMPTY_RECEIVER_REPORT) {
                            break Err(e);
                        }
                    }
                }
            }
            Packet::Idle => {}
        }
        if last_progress.elapsed() >= opts.stall_timeout {
            break Err(Error::Timeout(format!(
                "no picture from the camera for {} s",
                opts.stall_timeout.as_secs()
            )));
        }
        let s = depack.stats();
        let mut st = lock(&shared.status);
        st.rtp_packets = s.packets;
        st.lost_packets = s.lost_packets;
        st.dropped_pictures = s.dropped_pictures;
    };
    session.teardown(Duration::from_secs(1));
    result
}

/// The camera's RTSP server may need a moment after being switched on.
fn open_with_retry(
    url: &str,
    opts: &CameraOptions,
    stopped: &dyn Fn() -> bool,
) -> Result<RtspSession> {
    let deadline = Instant::now() + opts.timeout;
    loop {
        match RtspSession::open(url, opts.timeout) {
            Ok(s) => return Ok(s),
            Err(Error::Io(_) | Error::Disconnected | Error::Rtsp { status: 503, .. })
                if Instant::now() < deadline && !stopped() =>
            {
                std::thread::sleep(Duration::from_millis(500));
            }
            Err(e) => return Err(e),
        }
    }
}

/// RTCP sender report (RFC 3550 §6.4.1) → (NTP wall time, RTP timestamp).
/// Takes the first packet of a compound RTCP packet.
fn sender_report(data: &[u8]) -> Option<(SystemTime, u32)> {
    if data.len() < 20 || data[0] >> 6 != 2 || data[1] != 200 {
        return None;
    }
    let secs = u32::from_be_bytes(data[8..12].try_into().ok()?);
    let frac = u32::from_be_bytes(data[12..16].try_into().ok()?);
    let rtp = u32::from_be_bytes(data[16..20].try_into().ok()?);
    const NTP_TO_UNIX: u64 = 2_208_988_800;
    let unix = u64::from(secs).checked_sub(NTP_TO_UNIX)?;
    let nanos = (u64::from(frac) * 1_000_000_000) >> 32;
    Some((
        UNIX_EPOCH + Duration::from_secs(unix) + Duration::from_nanos(nanos),
        rtp,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_rtcp_sender_reports() {
        let mut sr = vec![0x80, 200, 0, 6, 0, 0, 0, 1];
        sr.extend_from_slice(&(2_208_988_800u32 + 10).to_be_bytes());
        sr.extend_from_slice(&0x8000_0000u32.to_be_bytes());
        sr.extend_from_slice(&90_000u32.to_be_bytes());
        sr.extend_from_slice(&[0; 8]);
        let (t, rtp) = sender_report(&sr).unwrap();
        assert_eq!(rtp, 90_000);
        assert_eq!(
            t.duration_since(UNIX_EPOCH).unwrap(),
            Duration::from_millis(10_500)
        );
        sr[1] = 201;
        assert_eq!(sender_report(&sr), None);
        assert_eq!(sender_report(&sr[..10]), None);
    }
}
