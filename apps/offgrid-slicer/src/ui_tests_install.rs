//! `make install` (scripts/install.sh) as a person meets it: the
//! clipboard stays theirs when a step fails, "is the app open?" means the
//! app itself is running, not anything that mentions its path, and the
//! run is marked (for AI apps' connections) only while it runs.

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

/// The project folder.
fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// A new empty folder for one test.
fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("rs-install-{name}-{}", std::process::id()));
    std::fs::remove_dir_all(&dir).ok();
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn write_program(path: &Path, text: &str) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::write(path, text).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

/// A step that fails says how to copy the error and leaves the clipboard
/// alone: a stand-in pbcopy notes any use.
#[test]
fn a_failed_install_leaves_the_clipboard_alone() {
    let dir = folder("clipboard");
    // The scripts in a project folder of their own, so the run's logs
    // land there.
    std::fs::create_dir_all(dir.join("project/scripts")).unwrap();
    for f in ["install.sh", "install-lib.sh"] {
        std::fs::copy(
            root().join("scripts").join(f),
            dir.join("project/scripts").join(f),
        )
        .unwrap();
    }
    let bin = dir.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let used = dir.join("pbcopy-used");
    write_program(
        &bin.join("pbcopy"),
        &format!("#!/bin/sh\ncat > '{}'\n", used.display()),
    );
    // Apple's tools "missing", noting the install's mark while it runs.
    let lock = dir.join("installing");
    let seen = dir.join("lock-seen");
    let xcode = bin.join("xcode-select");
    write_program(
        &xcode,
        &format!(
            "#!/bin/sh\ncat '{}' > '{}'\nexit 1\n",
            lock.display(),
            seen.display()
        ),
    );
    let out = Command::new("/bin/sh")
        .arg(dir.join("project/scripts/install.sh"))
        .env(
            "PATH",
            format!("{}:/usr/bin:/bin:/usr/sbin:/sbin", bin.display()),
        )
        // The run stops at its second step.
        .env("OFFGRID_SLICER_XCODE_SELECT", &xcode)
        .env("OFFGRID_SLICER_INSTALL_LOCK", &lock)
        .env("OFFGRID_SLICER_YES", "1")
        .env("OFFGRID_SLICER_TOOLS_DIR", dir.join("tools"))
        .env("OFFGRID_SLICER_MIN_FREE_GB", "0")
        .env("OFFGRID_SLICER_NO_OPEN", "1")
        .stdin(Stdio::null())
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(!out.status.success(), "{text}");
    assert!(
        text.contains("make install stopped at: Checking Apple's command line tools"),
        "{text}"
    );
    let report = dir.join("project/target/install/error.txt");
    assert!(report.exists());
    assert!(
        text.contains(&format!("pbcopy < \"{}\"", report.display())),
        "says how to copy it: {text}"
    );
    assert!(!used.exists(), "the clipboard was written to");
    // Marked while it ran (its process number), unmarked when it stopped.
    let mark = std::fs::read_to_string(&seen).unwrap();
    assert!(mark.trim().parse::<u32>().is_ok(), "marked: {mark:?}");
    assert!(!lock.exists(), "the mark outlived the install");
    assert!(!text.contains("on your clipboard"), "{text}");
    std::fs::remove_dir_all(&dir).ok();
}

/// A download that could not be made is a failure (so the install says the
/// Mac may be offline), with curl's words for the log and no file left.
#[test]
fn a_download_that_fails_is_a_failure() {
    let dir = folder("download");
    let file = dir.join("file");
    // Nothing answers on this computer's port 1.
    let out = Command::new("/bin/sh")
        .args(["-uc", ". \"$1\" && download \"$2\" \"$3\"", "sh"])
        .arg(root().join("scripts/install-lib.sh"))
        .arg("https://127.0.0.1:1/file")
        .arg(&file)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(7), "{said}");
    assert!(said.contains("curl: (7)"), "{said}");
    assert!(!file.exists());
    std::fs::remove_dir_all(&dir).ok();
}

/// Run `program_running` from scripts/install-lib.sh.
fn program_running(exe: &Path) -> bool {
    Command::new("/bin/sh")
        .arg("-c")
        .arg(". \"$1\" && program_running \"$2\"")
        .arg("sh")
        .arg(root().join("scripts/install-lib.sh"))
        .arg(exe)
        .status()
        .unwrap()
        .success()
}

/// Wait (a few seconds at most) until `program_running(exe)` is `want`.
fn becomes(exe: &Path, want: bool) -> bool {
    let t0 = Instant::now();
    while t0.elapsed() < Duration::from_secs(5) {
        if program_running(exe) == want {
            return true;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    false
}

fn stop(mut c: Child) {
    c.kill().ok();
    c.wait().ok();
}

/// A program that shows in the process list as `name` (its first word),
/// as the app does when opened. (macOS stops a copy of a system program,
/// so a waiting program takes the name instead.)
fn run_as(name: &Path) -> Child {
    Command::new("/bin/bash")
        .arg("-c")
        .arg("exec -a \"$0\" /bin/sleep 30")
        .arg(name)
        .spawn()
        .unwrap()
}

/// The app is open when its own program runs (with or without
/// arguments); a shell whose command line names the path (one waiting on
/// the install, say) is not the app.
#[test]
fn the_app_is_open_only_when_its_own_program_runs() {
    let dir = folder("running");
    let macos = dir.join("Off Grid.app/Contents/MacOS");
    let exe = macos.join("offgrid-slicer");
    assert!(!program_running(&exe), "nothing runs it yet");

    // Only mentions the path, as a waiting shell did.
    let mention = Command::new("/bin/sh")
        .arg("-c")
        .arg(format!("sleep 30; ls '{}'", exe.display()))
        .spawn()
        .unwrap();
    // A program whose path starts the same but is another one.
    let longer = run_as(&macos.join("offgrid-slicer-old"));
    std::thread::sleep(Duration::from_millis(300));
    assert!(!program_running(&exe), "a mention is not the app");

    let app = run_as(&exe);
    assert!(becomes(&exe, true), "the app runs");
    stop(app);
    assert!(becomes(&exe, false), "the app quit");
    stop(mention);
    stop(longer);
    std::fs::remove_dir_all(&dir).ok();
}

/// The app make install opens sees none of the developer's shell
/// settings (RAYON_NUM_THREADS from .tools/env.sh would slice on 3
/// threads; OFFGRID_* and CARGO_* are the build's), as when Finder opens
/// it: a stand-in for `open` notes what it was handed.
#[test]
fn the_opened_app_gets_a_clean_environment() {
    let dir = folder("open-clean");
    let seen = dir.join("env.txt");
    let open = dir.join("open");
    write_program(
        &open,
        &format!(
            "#!/bin/sh\n/usr/bin/env > '{}'\nprintf 'app=%s\\n' \"$1\" >> '{}'\n",
            seen.display(),
            seen.display()
        ),
    );
    let app = "/Applications/OffGrid Slicer.app";
    let ok = Command::new("/bin/sh")
        .arg("-c")
        .arg(". \"$1\" && open_clean \"$2\"")
        .arg("sh")
        .arg(root().join("scripts/install-lib.sh"))
        .arg(app)
        .env("RAYON_NUM_THREADS", "3")
        .env("OFFGRID_SLICER_TOOLS_DIR", dir.join("tools"))
        .env("CARGO_TARGET_DIR", dir.join("target"))
        .env("OFFGRID_SLICER_OPEN", &open)
        .status()
        .unwrap()
        .success();
    assert!(ok, "open_clean failed");
    let env = std::fs::read_to_string(&seen).unwrap();
    for leak in ["RAYON_NUM_THREADS", "OFFGRID_", "CARGO_"] {
        assert!(
            !env.lines().any(|l| l.starts_with(leak)),
            "{leak} reached the app:\n{env}"
        );
    }
    assert!(env.lines().any(|l| l.starts_with("HOME=")), "{env}");
    assert!(env.contains(&format!("app={app}\n")), "{env}");
    std::fs::remove_dir_all(&dir).ok();
}
