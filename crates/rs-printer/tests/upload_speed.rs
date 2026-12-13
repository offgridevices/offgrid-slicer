//! Upload over a slow, Wi-Fi-like link to the fake printer: the bytes and
//! the MD5 must arrive exactly, and (ignored by default, run by hand) a
//! speed table for a 150 MB file.
//!
//! `cargo test -p rs-printer --test upload_speed -- --ignored --nocapture`
//! prints the table; `OFFGRID_BENCH_MB` changes the file size.

mod fake_printer;

use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use fake_printer::link::{Link, LinkConfig};
use fake_printer::{FakeConfig, FakePrinter};
use rs_core::hash::{hex, md5};
use rs_printer::{SdcpClient, SdcpOptions, UploadReport, UploadSource};

const MIB: usize = 1024 * 1024;

fn pattern(len: usize) -> Vec<u8> {
    (0..len)
        .map(|i| (i.wrapping_mul(31) ^ (i >> 9) ^ (i >> 17)) as u8)
        .collect()
}

/// Upload `data` through `link` to a fake printer set up by `fake`, with
/// `tune` applied to the client's options.
fn send(
    data: &[u8],
    link: LinkConfig,
    fake: FakeConfig,
    tune: impl FnOnce(&mut SdcpOptions),
) -> (FakePrinter, Link, UploadReport, Duration) {
    let fake = FakePrinter::start(fake);
    let link = Link::start(fake.http_port, link);
    let mut opts = SdcpOptions {
        http_port: link.port,
        file_check_timeout: Duration::from_secs(60),
        ..fake.options()
    };
    tune(&mut opts);
    let client = SdcpClient::connect_with(fake.ip(), opts).expect("connect to fake");
    let start = Instant::now();
    let report = client
        .upload(
            UploadSource::Bytes(data),
            "speed.goo",
            &mut |_| {},
            &AtomicBool::new(false),
        )
        .expect("upload");
    let took = start.elapsed();
    client.close();
    (fake, link, report, took)
}

/// Exactly the file's bytes reach the printer, in order, with the whole
/// file's MD5, through a link that delays and paces them.
#[test]
fn the_printer_gets_exactly_the_same_bytes_and_md5() {
    let data = pattern(5 * MIB + 12_345);
    let link = LinkConfig {
        rate: 40e6,
        rtt: Duration::from_millis(8),
    };
    let (fake, carried, report, _) = send(&data, link, FakeConfig::default(), |_| {});
    let s = fake.state.lock().unwrap();
    assert_eq!(s.stored["speed.goo"], data, "stored bytes differ");
    assert_eq!(report.md5, hex(&md5(&data)));
    assert!(s.chunks.iter().all(|c| c.md5 == report.md5));
    // Offsets follow on without gaps or overlaps.
    let mut next = 0;
    for c in &s.chunks {
        assert_eq!(c.offset, next);
        next += c.len as u64;
    }
    assert_eq!(next, data.len() as u64);
    // Nothing sent twice: only the multipart framing comes on top.
    let overhead = *carried.carried.lock().unwrap() - data.len() as u64;
    assert!(
        overhead < 1_000 * s.chunks.len() as u64,
        "{overhead} bytes over the file"
    );
}

fn fast_link() -> LinkConfig {
    LinkConfig {
        rate: 200e6,
        rtt: Duration::from_millis(2),
    }
}

/// A request cut off before the printer took it is sent again.
#[test]
fn a_cut_off_chunk_is_sent_again() {
    let data = pattern(3 * MIB + 7);
    let fake = FakeConfig {
        drop_requests: vec![2],
        ..FakeConfig::default()
    };
    let (fake, _, report, _) = send(&data, fast_link(), fake, |_| {});
    assert_eq!(report.retries, 1);
    let s = fake.state.lock().unwrap();
    assert_eq!(s.stored["speed.goo"], data);
    assert_eq!(s.upload_requests, 5);
}

/// The printer took a chunk but its reply was lost: sending it again gets
/// "offset mismatch", and the upload goes on with the next chunk.
#[test]
fn a_chunk_the_printer_already_has_is_not_sent_twice() {
    let data = pattern(3 * MIB + 7);
    let fake = FakeConfig {
        lose_replies: vec![2],
        ..FakeConfig::default()
    };
    let (fake, _, report, _) = send(&data, fast_link(), fake, |_| {});
    assert_eq!(report.retries, 1);
    let s = fake.state.lock().unwrap();
    assert_eq!(s.stored["speed.goo"], data);
    let offsets: Vec<u64> = s.chunks.iter().map(|c| c.offset).collect();
    let m = MIB as u64;
    assert_eq!(offsets, [0, m, m, 2 * m, 3 * m]);
}

/// The last chunk's reply lost: the printer has the whole file and checks it.
#[test]
fn a_lost_reply_to_the_last_chunk_still_finishes() {
    let data = pattern(2 * MIB + 7);
    let fake = FakeConfig {
        lose_replies: vec![3],
        ..FakeConfig::default()
    };
    let (fake, _, report, _) = send(&data, fast_link(), fake, |_| {});
    assert!(report.listed);
    assert_eq!(fake.state.lock().unwrap().stored["speed.goo"], data);
}

/// A printer that takes only 1 MiB chunks refuses a bigger first chunk;
/// the upload starts again at 1 MiB and arrives whole.
#[test]
fn bigger_chunks_fall_back_to_the_documented_size() {
    let data = pattern(5 * MIB + 3);
    let fake = FakeConfig {
        max_chunk: Some(MIB),
        ..FakeConfig::default()
    };
    let (fake, _, report, _) = send(&data, fast_link(), fake, |o| o.chunk_size = 4 * MIB);
    assert_eq!((report.chunk_size, report.chunks), (MIB, 6));
    let s = fake.state.lock().unwrap();
    assert_eq!(s.stored["speed.goo"], data);
    // One refused 4 MiB try, then six 1 MiB chunks under a new id.
    assert_eq!(s.chunks.len(), 7);
    assert_ne!(s.chunks[0].uuid, s.chunks[1].uuid);
    drop(s);
    assert_eq!(fake.commands(rs_printer::cmd::STOP_FILE_TRANSFER).len(), 1);
}

/// A printer that takes them gets bigger chunks.
#[test]
fn bigger_chunks_when_the_printer_takes_them() {
    let data = pattern(9 * MIB);
    let (fake, _, report, _) = send(&data, fast_link(), FakeConfig::default(), |o| {
        o.chunk_size = 4 * MIB
    });
    assert_eq!((report.chunk_size, report.chunks), (4 * MIB, 3));
    assert_eq!(fake.state.lock().unwrap().stored["speed.goo"], data);
}

#[derive(Clone, Copy)]
struct Scenario {
    name: &'static str,
    link: LinkConfig,
    /// The printer's own time per chunk.
    chunk_delay: Duration,
}

/// Seconds for one upload of `mb` megabytes.
fn time_one(data: &[u8], s: Scenario, chunk: usize) -> f64 {
    let fake = FakeConfig {
        chunk_delay: s.chunk_delay,
        check_delay: Duration::ZERO,
        ..FakeConfig::default()
    };
    let (fake, _, report, _) = send(data, s.link, fake, |o| o.chunk_size = chunk);
    assert_eq!(
        fake.state.lock().unwrap().stored["speed.goo"].len(),
        data.len()
    );
    report.send_time.as_secs_f64()
}

#[test]
#[ignore = "takes minutes; run by hand for the speed table"]
fn upload_speed_table() {
    let mb: usize = std::env::var("OFFGRID_BENCH_MB")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(150);
    let data = pattern(mb * 1_000_000);
    let wifi = |mbit: f64, rtt_ms: u64| LinkConfig {
        rate: mbit * 1e6 / 8.0,
        rtt: Duration::from_millis(rtt_ms),
    };
    let all = [
        Scenario {
            name: "healthy Wi-Fi: 24 Mbit/s, 10 ms, printer 20 ms a chunk",
            link: wifi(24.0, 10),
            chunk_delay: Duration::from_millis(20),
        },
        // Two ways to get the 4 s a MiB seen on the Saturn 4 Ultra:
        Scenario {
            name: "slow printer: 24 Mbit/s, 10 ms, printer 3.5 s a chunk",
            link: wifi(24.0, 10),
            chunk_delay: Duration::from_millis(3500),
        },
        Scenario {
            name: "slow Wi-Fi: 2.1 Mbit/s, 10 ms, printer 20 ms a chunk",
            link: wifi(2.1, 10),
            chunk_delay: Duration::from_millis(20),
        },
    ];
    let pick: Vec<usize> = std::env::var("OFFGRID_BENCH_SCENARIOS")
        .ok()
        .map(|v| v.split(',').filter_map(|c| c.parse().ok()).collect())
        .unwrap_or_else(|| vec![1, 2, 3]);
    let scenarios = pick
        .iter()
        .filter_map(|&k| all.get(k.checked_sub(1)?).copied());
    let chunks: Vec<usize> = std::env::var("OFFGRID_BENCH_CHUNKS_MIB")
        .ok()
        .map(|v| v.split(',').filter_map(|c| c.parse().ok()).collect())
        .unwrap_or_else(|| vec![1, 4, 8]);
    println!("\n{mb} MB upload, seconds spent sending (MB/s):");
    for s in scenarios {
        for &c in &chunks {
            let t = time_one(&data, s, c * MIB);
            println!(
                "  {:<56} {:>2} MiB chunks: {:>6.1} s ({:.2} MB/s)",
                s.name,
                c,
                t,
                mb as f64 / t
            );
        }
    }
}
