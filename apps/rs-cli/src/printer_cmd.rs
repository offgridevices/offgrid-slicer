//! `rs printers | status | files | history | upload | start | pause | resume | stop`
//!
//! `run` takes the arguments after the program name, starting with the
//! subcommand.

use std::net::IpAddr;
use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use rs_printer::{
    DOCUMENTED_CHUNK, Protocol, SdcpClient, SdcpOptions, SendRate, UploadPhase, UploadSource,
    discover, error_reason_hint,
};

pub const USAGE: &str = "\
Printer commands:
  rs printers                       Find printers on this network
  rs status  IP                     Show what the printer is doing
  rs files   IP [/usb/]             List files on the printer (internal storage by default)
  rs history IP                     Show past prints
  rs upload  IP FILE.goo [--as NAME] [--chunk-mib N]
                                    Send a sliced file to the printer, under a
                                    name not yet used there. --chunk-mib sends
                                    bigger pieces than the documented 1 MiB
                                    (falls back to 1 MiB if refused)
  rs start   IP NAME [--layer N] --confirm   Start printing a file on the printer
  rs pause   IP --confirm           Pause the current print
  rs resume  IP --confirm           Resume a paused print
  rs stop    IP --confirm           Stop the current print";

/// Run one printer subcommand.
pub fn run(args: &[&str]) -> Result<(), String> {
    let confirmed = args.contains(&"--confirm");
    let args: Vec<&str> = args.iter().copied().filter(|a| *a != "--confirm").collect();
    match args.as_slice() {
        ["printers"] => printers(),
        ["status", ip] => status(parse_ip(ip)?),
        ["files", ip] => files(parse_ip(ip)?, "/local/"),
        ["files", ip, path] => files(parse_ip(ip)?, path),
        ["history", ip] => history(parse_ip(ip)?),
        ["upload", ip, file, flags @ ..] => {
            let (mut name, mut chunk_mib) = (None, None);
            let mut it = flags.iter();
            while let Some(flag) = it.next() {
                match (*flag, it.next()) {
                    ("--as", Some(n)) => name = Some(*n),
                    ("--chunk-mib", Some(n)) => {
                        let mib: usize = n
                            .parse()
                            .ok()
                            .filter(|m| (1..=64).contains(m))
                            .ok_or_else(|| format!("--chunk-mib wants 1 to 64, not {n:?}"))?;
                        chunk_mib = Some(mib);
                    }
                    _ => return Err(USAGE.to_string()),
                }
            }
            upload(parse_ip(ip)?, Path::new(file), name, chunk_mib)
        }
        ["start", ip, name] => control(parse_ip(ip)?, confirmed, Action::Start(name, 0)),
        ["start", ip, name, "--layer", n] => {
            let layer = n
                .parse()
                .map_err(|_| format!("--layer wants a whole number, not {n:?}"))?;
            control(parse_ip(ip)?, confirmed, Action::Start(name, layer))
        }
        ["pause", ip] => control(parse_ip(ip)?, confirmed, Action::Pause),
        ["resume", ip] => control(parse_ip(ip)?, confirmed, Action::Resume),
        ["stop", ip] => control(parse_ip(ip)?, confirmed, Action::Stop),
        _ => Err(USAGE.to_string()),
    }
}

fn parse_ip(text: &str) -> Result<IpAddr, String> {
    text.parse()
        .map_err(|_| format!("{text:?} is not an IP address (find it with: rs printers)"))
}

fn connect(ip: IpAddr) -> Result<SdcpClient, String> {
    SdcpClient::connect(ip).map_err(|e| format!("cannot reach the printer at {ip}: {e}"))
}

fn printers() -> Result<(), String> {
    println!("Looking for printers for 3 seconds...");
    let found = discover(Duration::from_secs(3));
    if found.is_empty() {
        return Err(
            "No printers found. Check that the printer is on and on the same Wi-Fi \
                    network as this computer."
                .into(),
        );
    }
    for p in &found {
        let protocol = match p.protocol {
            Protocol::SdcpV3 => "SDCP V3 (supported)",
            Protocol::SdcpV1 => "SDCP V1 (upload only, from the app)",
            Protocol::Elegoo5 => "ELEGOO HTTP (read-only)",
            Protocol::Unknown => "unknown protocol",
        };
        let name = if p.name.is_empty() {
            "printer"
        } else {
            &p.name
        };
        println!(
            "{:<15}  {} — {} {}  firmware {}  {}  [{}]",
            p.ip.to_string(),
            name,
            p.brand_name,
            p.machine_name,
            if p.firmware_version.is_empty() {
                "?"
            } else {
                &p.firmware_version
            },
            protocol,
            p.mainboard_id
        );
    }
    Ok(())
}

fn status(ip: IpAddr) -> Result<(), String> {
    let client = connect(ip)?;
    let p = client.printer();
    println!(
        "printer        {} ({} {}), firmware {}, {}",
        p.name, p.brand_name, p.machine_name, p.firmware_version, p.protocol_version
    );
    match client.attributes() {
        Ok(a) => {
            if let Some(r) = &a.resolution {
                println!("screen         {r} px");
            }
            if let Some(size) = &a.xyz_size {
                println!("build volume   {size} mm");
            }
            if let Some(free) = a.remaining_memory {
                println!("free storage   {:.1} MB", free as f64 / 1e6);
            }
            match (
                a.camera_status,
                a.video_streams_connected,
                a.max_video_streams,
            ) {
                (Some(0), ..) => println!("camera         not connected"),
                (_, Some(used), Some(max)) => {
                    println!("camera         {used} of {max} stream slots in use")
                }
                _ => {}
            }
        }
        Err(e) => println!("attributes     unavailable ({e})"),
    }
    let s = client.status().map_err(|e| e.to_string())?;
    let states: Vec<String> = s.current.iter().map(|m| m.label()).collect();
    println!("state          {}", states.join(", "));
    if let Some(t) = s.uv_led_temp_c {
        println!("UV LED         {t:.1} °C");
    }
    if let Some(t) = s.box_temp_c {
        println!("enclosure      {t:.1} °C");
    }
    if let Some(info) = &s.print {
        let stage = info.state.map_or("?".to_string(), |st| st.label());
        let file = info.filename.as_deref().unwrap_or("-");
        println!("print          {stage}: {file}");
        if let (Some(cur), Some(total)) = (info.current_layer, info.total_layers) {
            let pct = info.progress_percent().unwrap_or(0);
            println!("layers         {cur} / {total} ({pct}%)");
        }
        if s.is_printing()
            && let Some(ms) = info.remaining_ms()
        {
            println!("time left      {}", duration_text(ms / 1000));
        }
        if let Some(code) = info.error_number.filter(|c| *c != 0) {
            println!("error          {code}");
        }
    }
    Ok(())
}

fn files(ip: IpAddr, path: &str) -> Result<(), String> {
    let client = connect(ip)?;
    let files = client.file_list(path).map_err(|e| e.to_string())?;
    if files.is_empty() {
        println!("No files in {path}");
    }
    for f in &files {
        if f.is_folder {
            println!("{:>12}  {}/", "folder", f.name);
        } else {
            let size = f
                .used_size
                .map_or("-".to_string(), |b| format!("{:.1} MB", b as f64 / 1e6));
            println!("{size:>12}  {}", f.name);
        }
    }
    Ok(())
}

fn history(ip: IpAddr) -> Result<(), String> {
    let client = connect(ip)?;
    let ids = client.history().map_err(|e| e.to_string())?;
    if ids.is_empty() {
        println!("No past prints.");
        return Ok(());
    }
    let mut details = Vec::new();
    for batch in ids.chunks(20) {
        details.extend(client.history_details(batch).map_err(|e| e.to_string())?);
    }
    println!("{} past prints:", details.len());
    for d in &details {
        let outcome = match d.status {
            Some(rs_printer::TaskStatus::Completed) => "done".to_string(),
            Some(rs_printer::TaskStatus::Failed) => {
                let reason = d
                    .error_reason
                    .map(|c| error_reason_hint(c).map_or(format!("code {c}"), String::from))
                    .unwrap_or_default();
                format!("failed {reason}").trim().to_string()
            }
            Some(rs_printer::TaskStatus::Stopped) => "stopped".to_string(),
            Some(rs_printer::TaskStatus::Other) | None => "-".to_string(),
            Some(rs_printer::TaskStatus::Unknown(n)) => format!("status {n}"),
        };
        let took = match (d.begin_time, d.end_time) {
            (Some(b), Some(e)) if e >= b => duration_text(e - b),
            _ => "-".into(),
        };
        let layers = d.layers_printed.map_or("-".into(), |l| l.to_string());
        println!(
            "  {:<40} {:<10} {:>9}  {:>6} layers",
            d.file_name(),
            outcome,
            took,
            layers
        );
    }
    Ok(())
}

fn upload(
    ip: IpAddr,
    file: &Path,
    name: Option<&str>,
    chunk_mib: Option<usize>,
) -> Result<(), String> {
    let name = match name {
        Some(n) => n.to_string(),
        None => file
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or_else(|| format!("{} has no usable file name", file.display()))?
            .to_string(),
    };
    let mut opts = SdcpOptions::default();
    if let Some(mib) = chunk_mib {
        opts.chunk_size = mib * DOCUMENTED_CHUNK;
    }
    let client = SdcpClient::connect_with(ip, opts)
        .map_err(|e| format!("cannot reach the printer at {ip}: {e}"))?;
    // Never replace a file already on the printer.
    let name = client
        .free_name(&name)
        .map_err(|e| format!("cannot read the printer's files to pick a free name: {e}"))?;
    let start = Instant::now();
    let mut last_pct = u64::MAX;
    let mut rate = SendRate::new();
    let report = client
        .upload(
            UploadSource::File(file),
            &name,
            &mut |p| {
                let pct = p.done * 100 / p.total.max(1);
                match p.phase {
                    UploadPhase::Sending => {
                        rate.push(Instant::now(), p.done);
                        if pct != last_pct {
                            last_pct = pct;
                            let speed = rate
                                .bytes_per_s()
                                .map(|r| format!(", {:.2} MB/s", r / 1e6))
                                .unwrap_or_default();
                            let left = rate
                                .time_left(p.total)
                                .map(|l| format!(", {} s left", l.as_secs()))
                                .unwrap_or_default();
                            eprint!("\rsending {name}: {pct}%{speed}{left}      ");
                        }
                    }
                    UploadPhase::Checking => {
                        eprintln!("\rsent; the printer is checking the file...")
                    }
                    _ => {}
                }
            },
            &AtomicBool::new(false),
        )
        .map_err(|e| format!("\nupload failed: {e}"))?;
    println!(
        "uploaded {} ({:.1} MB, {} chunks of {} KiB, MD5 {}) in {:.1} s (sending {:.1} s at {:.2} MB/s, check {:.1} s){}",
        report.name,
        report.size as f64 / 1e6,
        report.chunks,
        report.chunk_size / 1024,
        report.md5,
        start.elapsed().as_secs_f64(),
        report.send_time.as_secs_f64(),
        report.size as f64 / 1e6 / report.send_time.as_secs_f64().max(1e-6),
        report.check_time.as_secs_f64(),
        if report.listed {
            ""
        } else {
            "; not yet in the file list"
        }
    );
    let n = report.chunks.max(1) as f64;
    println!(
        "per chunk on average: connecting {:.0} ms, writing {:.0} ms, waiting for the printer's reply {:.0} ms; {} chunks sent again",
        report.timing.connect.as_secs_f64() * 1e3 / n,
        report.timing.send.as_secs_f64() * 1e3 / n,
        report.timing.wait.as_secs_f64() * 1e3 / n,
        report.retries,
    );
    Ok(())
}

enum Action<'a> {
    Start(&'a str, u32),
    Pause,
    Resume,
    Stop,
}

fn control(ip: IpAddr, confirmed: bool, action: Action<'_>) -> Result<(), String> {
    let what = match &action {
        Action::Start(name, 0) => format!("start printing {name}"),
        Action::Start(name, layer) => format!("start printing {name} from layer {layer}"),
        Action::Pause => "pause the print".into(),
        Action::Resume => "resume the print".into(),
        Action::Stop => "stop the print".into(),
    };
    if !confirmed {
        return Err(format!(
            "This will {what} on the printer at {ip}. Add --confirm to go ahead."
        ));
    }
    let client = connect(ip)?;
    let result = match action {
        Action::Start(name, layer) => client.start_print(name, layer),
        Action::Pause => client.pause(),
        Action::Resume => client.resume(),
        Action::Stop => client.stop(),
    };
    result.map_err(|e| e.to_string())?;
    println!("Done: {what}.");
    Ok(())
}

fn duration_text(secs: i64) -> String {
    let secs = secs.max(0);
    let (h, m, s) = (secs / 3600, secs / 60 % 60, secs % 60);
    if h > 0 {
        format!("{h} h {m:02} min")
    } else {
        format!("{m} min {s:02} s")
    }
}
