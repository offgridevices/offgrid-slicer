//! `rs camera IP OUT.png [--width W] [--seconds N]`
//!
//! Turns the printer's camera on, saves one frame as PNG, optionally keeps
//! watching for N seconds and reports frame rate and latency, then turns
//! the camera off again.

use std::net::IpAddr;
use std::path::Path;
use std::time::{Duration, Instant, SystemTime};

use rs_camera::rtsp::TransportKind;
use rs_camera::{CameraFeed, CameraOptions, FeedState, Frame, png};

pub const USAGE: &str = "\
Camera:
  rs camera IP OUT.png [--width W] [--seconds N]
                                    Turn the printer's camera on, save one picture,
                                    optionally watch N seconds and report the frame
                                    rate, then turn the camera off. IP may also be
                                    an rtsp:// address. --width shrinks the picture.";

pub fn run(args: &[&str]) -> Result<(), String> {
    let (target, out, rest) = match args {
        [target, out, rest @ ..] => (*target, Path::new(out), rest),
        _ => return Err(USAGE.to_string()),
    };
    let mut opts = CameraOptions::default();
    let mut seconds = 0u64;
    let mut rest = rest.iter();
    while let Some(flag) = rest.next() {
        let value = rest.next().ok_or_else(|| USAGE.to_string())?;
        let number = value
            .parse::<u32>()
            .map_err(|_| format!("{flag} wants a whole number, not {value:?}"))?;
        match *flag {
            "--width" => opts.max_width = Some(number),
            "--seconds" => seconds = u64::from(number),
            _ => return Err(USAGE.to_string()),
        }
    }
    if out.exists() {
        return Err(format!("{} already exists", out.display()));
    }

    let started = Instant::now();
    let feed = if target.starts_with("rtsp://") {
        CameraFeed::open_url(target, opts)
    } else {
        let ip: IpAddr = target
            .parse()
            .map_err(|_| format!("{target:?} is not an IP address (find it with: rs printers)"))?;
        println!("turning the camera on at {ip} ...");
        CameraFeed::start(ip, opts)
    }
    .map_err(|e| e.to_string())?;

    let Some(first) = feed.wait_frame(Duration::from_secs(20)) else {
        let status = feed.stop();
        return Err(match status.state {
            FeedState::Failed(e) => format!("no picture from the camera: {e}"),
            _ => "no picture from the camera within 20 s".to_string(),
        });
    };
    let status = feed.status();
    println!(
        "stream         {}",
        status.url.as_deref().unwrap_or("(unknown)")
    );
    println!(
        "transport      {}",
        match status.transport {
            Some(TransportKind::TcpInterleaved) => "RTP over the RTSP connection (TCP)".to_string(),
            Some(TransportKind::Udp { client_port }) => format!(
                "RTP over UDP, local ports {client_port}-{}",
                client_port + 1
            ),
            None => "(unknown)".to_string(),
        }
    );
    if !status.camera_turned_on && !target.starts_with("rtsp://") {
        println!(
            "note           the printer had no free camera stream; joined the one already running"
        );
    }
    if let Some((w, h)) = status.coded_size {
        println!("camera size    {w} x {h}");
    }
    println!(
        "decoder        {}",
        match status.hardware_decoder {
            Some(true) => "VideoToolbox, hardware",
            Some(false) => "VideoToolbox, software",
            None => "VideoToolbox",
        }
    );
    println!(
        "first picture  {:.2} s after start",
        started.elapsed().as_secs_f64()
    );
    let png = png::encode_rgba(first.width, first.height, &first.rgba);
    std::fs::write(out, &png).map_err(|e| format!("cannot write {}: {e}", out.display()))?;
    println!(
        "wrote          {} ({} x {}, {} KiB)",
        out.display(),
        first.width,
        first.height,
        png.len() / 1024
    );

    if seconds > 0 {
        measure(&feed, Duration::from_secs(seconds));
    }

    let status = feed.stop();
    match status.state {
        FeedState::Failed(e) => Err(format!("camera feed ended with an error: {e}")),
        _ if status.camera_turned_on => {
            println!("stopped; stream closed and the camera switched off again");
            Ok(())
        }
        _ => {
            println!("stopped; stream closed (camera left as it was)");
            Ok(())
        }
    }
}

fn measure(feed: &CameraFeed, span: Duration) {
    println!("watching for {} s ...", span.as_secs());
    let start = Instant::now();
    let before = feed.status();
    let mut frames: Vec<Frame> = Vec::new();
    let mut sender_latency = Vec::new();
    while start.elapsed() < span {
        let Some(f) = feed.wait_frame(span.saturating_sub(start.elapsed())) else {
            break;
        };
        if let Some(Ok(d)) = f.capture_time.map(|t| SystemTime::now().duration_since(t)) {
            sender_latency.push(d);
        }
        // Keep only what the statistics need, not the pixels.
        frames.push(Frame {
            rgba: Vec::new(),
            ..f
        });
    }
    let elapsed = start.elapsed().as_secs_f64();
    let after = feed.status();
    let decoded = after.frames_decoded - before.frames_decoded;
    println!(
        "frames         {} decoded in {elapsed:.1} s = {:.1} fps ({} taken here)",
        decoded,
        decoded as f64 / elapsed,
        frames.len()
    );
    let mut lat: Vec<Duration> = frames.iter().map(Frame::pipeline_latency).collect();
    lat.sort();
    if !lat.is_empty() {
        println!(
            "pipeline       median {:.1} ms, max {:.1} ms (first packet -> RGBA frame)",
            ms(lat[lat.len() / 2]),
            ms(lat[lat.len() - 1])
        );
    }
    sender_latency.sort();
    // The printer's clock may be unset (the Saturn 4 Ultra's says 1970).
    if sender_latency
        .get(sender_latency.len() / 2)
        .is_some_and(|d| *d < Duration::from_secs(60))
    {
        println!(
            "by printer clock  median {:.0} ms (capture -> RGBA; only meaningful if both clocks are synced)",
            ms(sender_latency[sender_latency.len() / 2])
        );
    }
    println!(
        "network        {} RTP packets, {} lost, {} pictures dropped, {} decode errors, {} frames not taken",
        after.rtp_packets - before.rtp_packets,
        after.lost_packets - before.lost_packets,
        after.dropped_pictures - before.dropped_pictures,
        after.decode_errors - before.decode_errors,
        after.frames_skipped - before.frames_skipped,
    );
}

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1000.0
}
