//! Downloading time-lapse videos from a stand-in printer's web server:
//! big files streamed to disk, cut connections resumed, cancelling, name
//! clashes and videos gone from the printer. Nothing here talks to a real
//! printer.

mod fake_printer;

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use fake_printer::{FakeConfig, FakePrinter, FakeVideo, video_byte};
use rs_printer::Error;
use rs_printer::recordings::{DownloadOptions, already_saved, download, part_path, video_facts};

const VIDEO: &str = "/media/mmcblk0p2/local_439128608.mp4";

fn options(p: &FakePrinter) -> DownloadOptions {
    DownloadOptions {
        port: p.http_port,
        idle_timeout: Duration::from_secs(5),
        attempts: 4,
        retry_pause: Duration::from_millis(10),
    }
}

/// A fresh, empty folder for one test.
fn folder(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("offgrid-rec-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&d);
    d
}

/// The file at `path` is the fake's video of `size` bytes, read in pieces.
fn is_the_video(path: &Path, size: u64) {
    let mut f = fs::File::open(path).unwrap();
    assert_eq!(f.metadata().unwrap().len(), size);
    let mut buf = vec![0u8; 1 << 20];
    let mut at = 0u64;
    loop {
        let n = f.read(&mut buf).unwrap();
        if n == 0 {
            break;
        }
        for (k, b) in buf[..n].iter().enumerate() {
            assert_eq!(*b, video_byte(at + k as u64), "byte {}", at + k as u64);
        }
        at += n as u64;
    }
}

/// The size and length are read from two small pieces, never a suffix
/// range (which the printer answers with the whole file).
#[test]
fn facts_come_from_two_small_reads() {
    let p = FakePrinter::start(FakeConfig::default());
    let v = FakeVideo {
        size: 7_281_211,
        length_s: Some(5.933),
        cut_after: None,
    };
    p.add_video(VIDEO, v);
    let f = video_facts(p.ip(), VIDEO, &options(&p)).unwrap();
    assert_eq!(f.size, 7_281_211);
    assert_eq!(f.length_s, Some(5.933));
    let ranges = p.ranges();
    assert_eq!(ranges[0].as_deref(), Some("bytes=0-0"));
    assert!(
        ranges.iter().flatten().all(|r| !r.starts_with("bytes=-")),
        "{ranges:?}"
    );
    // No index anywhere: the length is unknown, the size still known.
    p.add_video(
        "/media/mmcblk0p2/local_2.mp4",
        FakeVideo {
            size: 200_000,
            ..Default::default()
        },
    );
    let f = video_facts(p.ip(), "/media/mmcblk0p2/local_2.mp4", &options(&p)).unwrap();
    assert_eq!((f.size, f.length_s), (200_000, None));
}

/// A big video goes straight to disk in pieces, with steady progress, and
/// is given its name only once whole.
#[test]
fn a_big_video_streams_to_disk() {
    let p = FakePrinter::start(FakeConfig::default());
    let size = 160 * 1024 * 1024 + 12_345;
    p.add_video(
        VIDEO,
        FakeVideo {
            size,
            ..Default::default()
        },
    );
    let dir = folder("big");
    let calls = AtomicU64::new(0);
    let last = AtomicU64::new(0);
    let saved = download(
        p.ip(),
        VIDEO,
        &dir,
        "propeller 439128608.mp4",
        &options(&p),
        &|done, total| {
            assert_eq!(total, size);
            assert!(done >= last.load(Ordering::Relaxed));
            last.store(done, Ordering::Relaxed);
            calls.fetch_add(1, Ordering::Relaxed);
            // Not named yet while it comes.
            if done < total {
                assert!(!dir.join("propeller 439128608.mp4").exists());
            }
        },
        &AtomicBool::new(false),
    )
    .unwrap();
    assert_eq!(saved, dir.join("propeller 439128608.mp4"));
    assert!(calls.load(Ordering::Relaxed) > 100);
    is_the_video(&saved, size);
    assert!(!part_path(&dir, "propeller 439128608.mp4").exists());
    fs::remove_dir_all(&dir).unwrap();
}

/// A connection cut halfway is resumed from where it stopped, by itself.
#[test]
fn a_cut_connection_resumes_by_itself() {
    let p = FakePrinter::start(FakeConfig::default());
    let size = 9_000_000;
    p.add_video(
        VIDEO,
        FakeVideo {
            size,
            length_s: None,
            cut_after: Some(3_000_000),
        },
    );
    let dir = folder("cut");
    let saved = download(
        p.ip(),
        VIDEO,
        &dir,
        "a.mp4",
        &options(&p),
        &|_, _| {},
        &AtomicBool::new(false),
    )
    .unwrap();
    is_the_video(&saved, size);
    assert_eq!(
        p.ranges(),
        [
            Some("bytes=0-".to_string()),
            Some("bytes=3000000-".to_string())
        ]
    );
    fs::remove_dir_all(&dir).unwrap();
}

/// Given up after a cut, the part file stays hidden beside it, and the
/// next try (Retry) carries on from it.
#[test]
fn a_failed_download_is_retried_from_where_it_stopped() {
    let p = FakePrinter::start(FakeConfig::default());
    let size = 5_000_000;
    p.add_video(
        VIDEO,
        FakeVideo {
            size,
            length_s: None,
            cut_after: Some(2_000_000),
        },
    );
    let dir = folder("retry");
    let once = DownloadOptions {
        attempts: 1,
        ..options(&p)
    };
    let e = download(
        p.ip(),
        VIDEO,
        &dir,
        "a.mp4",
        &once,
        &|_, _| {},
        &AtomicBool::new(false),
    )
    .unwrap_err();
    assert!(matches!(e, Error::Disconnected | Error::Io(_)), "{e}");
    let part = part_path(&dir, "a.mp4");
    assert_eq!(part.file_name().unwrap(), ".a.mp4.part");
    assert_eq!(fs::metadata(&part).unwrap().len(), 2_000_000);
    assert!(!dir.join("a.mp4").exists());
    let saved = download(
        p.ip(),
        VIDEO,
        &dir,
        "a.mp4",
        &once,
        &|_, _| {},
        &AtomicBool::new(false),
    )
    .unwrap();
    is_the_video(&saved, size);
    assert!(!part.exists());
    assert_eq!(p.ranges()[1].as_deref(), Some("bytes=2000000-"));
    fs::remove_dir_all(&dir).unwrap();
}

/// Cancel stops at once and keeps what came, for a later resume.
#[test]
fn cancel_keeps_the_part_for_later() {
    let p = FakePrinter::start(FakeConfig::default());
    let size = 20_000_000;
    p.add_video(
        VIDEO,
        FakeVideo {
            size,
            ..Default::default()
        },
    );
    let dir = folder("cancel");
    let stop = AtomicBool::new(false);
    let e = download(
        p.ip(),
        VIDEO,
        &dir,
        "a.mp4",
        &options(&p),
        &|done, _| {
            if done >= 1_000_000 {
                stop.store(true, Ordering::Relaxed);
            }
        },
        &stop,
    )
    .unwrap_err();
    assert!(matches!(e, Error::Cancelled), "{e}");
    let kept = fs::metadata(part_path(&dir, "a.mp4")).unwrap().len();
    assert!((1_000_000..size).contains(&kept), "{kept}");
    let saved = download(
        p.ip(),
        VIDEO,
        &dir,
        "a.mp4",
        &options(&p),
        &|_, _| {},
        &AtomicBool::new(false),
    )
    .unwrap();
    is_the_video(&saved, size);
    assert_eq!(p.ranges()[1], Some(format!("bytes={kept}-")));
    fs::remove_dir_all(&dir).unwrap();
}

/// A file of the same name is never overwritten: the video gets a number.
/// Already saved, it is recognised by name and size.
#[test]
fn a_name_clash_gets_a_number() {
    let p = FakePrinter::start(FakeConfig::default());
    p.add_video(
        VIDEO,
        FakeVideo {
            size: 300_000,
            ..Default::default()
        },
    );
    let dir = folder("clash");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("a.mp4"), b"the user's own file").unwrap();
    let saved = download(
        p.ip(),
        VIDEO,
        &dir,
        "a.mp4",
        &options(&p),
        &|_, _| {},
        &AtomicBool::new(false),
    )
    .unwrap();
    assert_eq!(saved, dir.join("a (2).mp4"));
    assert_eq!(fs::read(dir.join("a.mp4")).unwrap(), b"the user's own file");
    is_the_video(&saved, 300_000);
    assert_eq!(already_saved(&dir, "a.mp4", 300_000), Some(saved));
    fs::remove_dir_all(&dir).unwrap();
}

/// A video the printer has replaced answers 404: a plain error, nothing
/// left behind. A path that is not a printer video is never asked for.
#[test]
fn a_video_gone_from_the_printer_is_a_plain_error() {
    let p = FakePrinter::start(FakeConfig::default());
    let dir = folder("gone");
    let e = download(
        p.ip(),
        VIDEO,
        &dir,
        "a.mp4",
        &options(&p),
        &|_, _| {},
        &AtomicBool::new(false),
    )
    .unwrap_err();
    assert!(matches!(e, Error::Http { status: 404, .. }), "{e}");
    assert!(e.to_string().contains("no longer on the printer"), "{e}");
    assert!(!part_path(&dir, "a.mp4").exists() && !dir.join("a.mp4").exists());
    for bad in ["/local/x.goo", "/media/../etc/x.mp4"] {
        let e = download(
            p.ip(),
            bad,
            &dir,
            "a.mp4",
            &options(&p),
            &|_, _| {},
            &AtomicBool::new(false),
        )
        .unwrap_err();
        assert!(matches!(e, Error::InvalidInput(_)), "{e}");
    }
    assert_eq!(p.ranges().len(), 1);
    let _ = fs::remove_dir_all(&dir);
}
