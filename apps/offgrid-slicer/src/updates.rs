//! Help › About OffGrid Slicer, and updates. Two kinds of build:
//!
//! - **A release** (`make release`, published on GitHub, installed with the
//!   one-line installer): once a day it reads the newest release's
//!   `latest.json` and, when there is a newer one, shows "Update to the
//!   latest version" at the right of the title bar. A click closes the app
//!   (asking about unsaved work as usual); as it exits it starts the
//!   installer bundled inside it (`Contents/Resources/install.sh`; on
//!   Windows `install.ps1` beside the program), which waits for it to end,
//!   puts the new version in its place and opens it. If that fails, the
//!   old version opens again and says why.
//! - **A build made on this Mac from its source folder** (`make install`):
//!   "an update" is newer source there: the check compares the commit this
//!   build came from with the folder's latest one, and "Rebuild now" runs
//!   the same build script that made this app. Nothing goes online.

use crate::i18n::tr;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use eframe::egui;

use crate::app::App;
use crate::jobs::{Job, take_done};
use crate::ui_kit::{Button, Text};

/// The commit this build came from ("unknown" without git).
pub const BUILD_COMMIT: &str = env!("RS_BUILD_COMMIT");
/// When that commit was made (ISO 8601), or empty.
const BUILD_COMMIT_TIME: &str = env!("RS_BUILD_COMMIT_TIME");
/// The source had changes not yet committed when it was built.
const BUILD_CHANGED: &str = env!("RS_BUILD_CHANGED");
/// The folder it was built from.
const SOURCE_DIR: &str = env!("RS_SOURCE_DIR");
const VERSION: &str = env!("CARGO_PKG_VERSION");
/// The script that builds the app, relative to the source folder.
#[cfg(not(windows))]
const BUILD_SCRIPT: &str = "scripts/bundle-macos.sh";
#[cfg(windows)]
const BUILD_SCRIPT: &str = "scripts/install-windows.ps1";
/// The system git, by absolute path so nothing on PATH stands in. Windows
/// has no system git: Git for Windows puts `git` on PATH.
#[cfg(not(windows))]
const GIT: &str = "/usr/bin/git";
#[cfg(windows)]
const GIT: &str = "git";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    UpToDate,
    /// The source folder has this many commits past this build, the
    /// latest with this subject.
    Newer {
        commits: usize,
        latest: String,
    },
    /// Could not tell, and why.
    Unknown(String),
}

fn git(dir: &Path, args: &[&str]) -> Result<String, String> {
    let out = Command::new(GIT)
        .arg("-C")
        .arg(dir)
        .args(args)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| crate::i18n::trf("could not run git: {}", &[&e]))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    }
}

/// How the source in `dir` compares with the build from commit `built`.
pub fn check(dir: &Path, built: &str) -> Status {
    if built == "unknown" || built.is_empty() {
        return Status::Unknown("this build does not know which source it came from".into());
    }
    if !dir.join(BUILD_SCRIPT).is_file() {
        return Status::Unknown(crate::i18n::trf(
            "the source folder {} is not there",
            &[&dir.display()],
        ));
    }
    let range = format!("{built}..HEAD");
    let count = match git(dir, &["rev-list", "--count", &range]) {
        Ok(n) => n,
        Err(e) => {
            return Status::Unknown(crate::i18n::trf(
                "the source folder could not be read: {}",
                &[&e],
            ));
        }
    };
    match count.parse::<usize>() {
        Ok(0) => Status::UpToDate,
        Ok(commits) => Status::Newer {
            commits,
            latest: git(dir, &["log", "-1", "--format=%s"]).unwrap_or_default(),
        },
        Err(_) => Status::Unknown(crate::i18n::trf(
            "git answered {}",
            &[&format!("{count:?}")],
        )),
    }
}

/// Run the build script in `dir`; the last lines of its output on failure.
fn rebuild_in(dir: &Path) -> Result<(), String> {
    #[cfg(not(windows))]
    let mut command = {
        let mut c = Command::new("/bin/sh");
        c.arg(BUILD_SCRIPT);
        c
    };
    // Builds only: the installed copy is this running app, which the
    // installer will not replace while it is open.
    #[cfg(windows)]
    let mut command = {
        let mut c = Command::new("powershell.exe");
        c.args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
            .arg(BUILD_SCRIPT)
            .arg("-BuildOnly");
        c
    };
    let out = command
        .current_dir(dir)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| crate::i18n::trf("could not run the build: {}", &[&e]))?;
    if out.status.success() {
        return Ok(());
    }
    let text = String::from_utf8_lossy(&out.stderr);
    let tail: Vec<&str> = text.lines().rev().take(6).collect();
    Err(tail.into_iter().rev().collect::<Vec<_>>().join("\n"))
}

/// Set by `make release` (scripts/release-macos.sh): this build's release
/// name (`0.1.0-57`) and the GitHub Releases address it is published at.
/// A build from the source folder has neither.
const RELEASE_NAME: Option<&str> = option_env!("OFFGRID_SLICER_RELEASE");
const RELEASES_URL: Option<&str> = option_env!("OFFGRID_SLICER_RELEASES_URL");
/// How often the automatic check looks, at most.
const DAY_S: u64 = 24 * 60 * 60;

/// A release build: its own name and where releases are published.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Releases {
    /// This build's release name, e.g. `0.1.0-57`.
    pub this: String,
    /// e.g. `https://github.com/offgridevices/offgrid-slicer/releases`.
    pub url: String,
}

impl Releases {
    /// This build, when it is a release.
    pub fn of_this_build() -> Option<Self> {
        let (this, url) = (RELEASE_NAME?.trim(), RELEASES_URL?.trim());
        (!this.is_empty() && !url.is_empty()).then(|| Self {
            this: this.into(),
            url: url.trim_end_matches('/').into(),
        })
    }
}

/// What the newest release says, next to this one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Online {
    UpToDate {
        newest: String,
    },
    Newer {
        version: String,
    },
    /// Could not tell, and why.
    Unknown(String),
}

/// A release name as numbers: `0.1.0-57` is ([0, 1, 0], 57); without a
/// build number it is 0. None for anything else.
fn release_key(name: &str) -> Option<(Vec<u64>, u64)> {
    let name = name.trim().trim_start_matches('v');
    let (version, build) = match name.split_once('-') {
        Some((v, b)) => (v, b.parse().ok()?),
        None => (name, 0),
    };
    let parts: Option<Vec<u64>> = version.split('.').map(|p| p.parse().ok()).collect();
    let parts = parts.filter(|p| !p.is_empty())?;
    Some((parts, build))
}

/// Whether release `other` is newer than `this` (false when either is not
/// a release name).
pub fn is_newer(other: &str, this: &str) -> bool {
    match (release_key(other), release_key(this)) {
        (Some(a), Some(b)) => a > b,
        _ => false,
    }
}

/// This computer's line in `latest.json`.
fn platform_key() -> &'static str {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("windows", "aarch64") => "windows-arm64",
        ("windows", _) => "windows-x86_64",
        (_, "x86_64") => "macos-x86_64",
        _ => "macos-arm64",
    }
}

/// What `latest.json` (its text) says next to release `this`, for the
/// kind of Mac `platform` (`macos-arm64`).
pub fn read_latest(text: &str, this: &str, platform: &str) -> Online {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(text) else {
        return Online::Unknown(tr("the newest version's list could not be read").into());
    };
    let Some(newest) = v.get("version").and_then(|x| x.as_str()) else {
        return Online::Unknown(tr("the newest version's list could not be read").into());
    };
    if !is_newer(newest, this) {
        return Online::UpToDate {
            newest: newest.into(),
        };
    }
    if v.pointer(&format!("/files/{platform}/file")).is_none() {
        return Online::Unknown(if platform.starts_with("windows") {
            crate::i18n::trf(
                "OffGrid Slicer {} is out, but not for this PC yet",
                &[&newest],
            )
        } else {
            crate::i18n::trf(
                "OffGrid Slicer {} is out, but not for this kind of Mac yet",
                &[&newest],
            )
        });
    }
    Online::Newer {
        version: newest.into(),
    }
}

/// The system's own curl, by absolute path so nothing on PATH stands in:
/// macOS has it in /usr/bin, Windows (10 from 2018 on, and 11) in
/// System32.
#[cfg(target_os = "macos")]
fn curl() -> Command {
    Command::new("/usr/bin/curl")
}
#[cfg(windows)]
fn curl() -> Command {
    use std::os::windows::process::CommandExt;
    let root = rs_core::profiles::env_dir("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
    let mut c = Command::new(root.join("System32").join("curl.exe"));
    // No console window flashes up beside the app.
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    c.creation_flags(CREATE_NO_WINDOW);
    c
}

/// The body at `url`, read with the system's curl: https only (plain http
/// only from this computer, for tests), at most 20 seconds. A failure that
/// may pass ([`may_pass`]) is tried once more, a second later. (Not with
/// curl's own `--retry`: with it, the curl of macOS 27.3 ends as if all
/// went well when every try failed.)
#[cfg(any(target_os = "macos", windows))]
fn fetch(url: &str) -> Result<String, String> {
    let mut got = fetch_once(url)?;
    if matches!(&got, Err((code, stderr)) if may_pass(*code, stderr)) {
        std::thread::sleep(std::time::Duration::from_secs(1));
        got = fetch_once(url)?;
    }
    got.map_err(|(code, stderr)| curl_failure(code, &stderr))
}

/// What curl gave for `url`: the body, or its exit code and what it said
/// (the outer error: curl could not be run).
#[cfg(any(target_os = "macos", windows))]
#[allow(clippy::type_complexity)]
fn fetch_once(url: &str) -> Result<Result<String, (Option<i32>, String)>, String> {
    let local = url.starts_with("http://127.0.0.1:");
    let mut c = curl();
    c.args(["-fsSL", "--max-time", "20"]);
    if !local {
        c.args(["--proto", "=https", "--proto-redir", "=https", "--tlsv1.2"]);
    }
    let out = c
        .arg(url)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| crate::i18n::trf("could not run curl: {}", &[&e]))?;
    Ok(if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
        Err((out.status.code(), stderr))
    })
}

/// Whether a failed `curl` is worth another try: the ones its own
/// `--retry` tries again. The name not found, too slow, or a server busy
/// or down for now; not a page that is not there (404).
#[cfg_attr(not(any(target_os = "macos", windows)), allow(dead_code))]
fn may_pass(code: Option<i32>, stderr: &str) -> bool {
    match code {
        Some(5 | 6 | 28) => true,
        Some(22) => matches!(
            http_status(stderr),
            Some("408" | "429" | "500" | "502" | "503" | "504" | "522" | "524")
        ),
        _ => false,
    }
}

/// The HTTP status a failed `curl` names ("… returned error: 404").
#[cfg_attr(not(any(target_os = "macos", windows)), allow(dead_code))]
fn http_status(stderr: &str) -> Option<&str> {
    stderr
        .rsplit(|c: char| !c.is_ascii_digit())
        .find(|w| w.len() == 3)
}

/// What a failed `curl` means, in plain words.
#[cfg_attr(not(any(target_os = "macos", windows)), allow(dead_code))]
fn curl_failure(code: Option<i32>, stderr: &str) -> String {
    match code {
        // Couldn't resolve, couldn't connect, timed out, network down.
        Some(5 | 6 | 7 | 28 | 55 | 56) => {
            tr("this computer isn't online, or GitHub can't be reached").into()
        }
        // An HTTP error: the address answered, but without the list.
        Some(22) => {
            let status = http_status(stderr).unwrap_or("?");
            crate::i18n::trf("GitHub has no newest version to give (HTTP {})", &[&status])
        }
        // Certificate or TLS trouble.
        Some(35 | 51 | 58 | 60) => tr("the connection to GitHub couldn't be made secure").into(),
        _ => crate::i18n::trf(
            "no answer from GitHub ({})",
            &[&stderr.trim().trim_start_matches("curl: ")],
        ),
    }
}

/// The one line that installs the newest release by hand: the way out
/// when an update from inside the app can't work.
#[cfg(not(windows))]
pub const INSTALL_COMMAND: &str = "curl -fsSL https://offgridevices.com/slicer/install.sh | sh";
/// The one line that installs the newest release by hand, in PowerShell
/// (the policy is bypassed for that one run only).
#[cfg(windows)]
pub const INSTALL_COMMAND: &str = r#"powershell -ExecutionPolicy Bypass -c "irm https://offgridevices.com/slicer/install.ps1 | iex""#;

/// "To update by hand, …" with the command, for the end of a message.
fn by_hand() -> String {
    if cfg!(windows) {
        crate::i18n::trf(
            "To update by hand, paste this into PowerShell: {}",
            &[&INSTALL_COMMAND],
        )
    } else {
        crate::i18n::trf(
            "To update by hand, paste this into Terminal: {}",
            &[&INSTALL_COMMAND],
        )
    }
}

#[cfg(not(any(target_os = "macos", windows)))]
fn fetch(_url: &str) -> Result<String, String> {
    Err(tr("updates from inside the app are not on this computer yet").into())
}

/// Look up the newest release.
pub fn check_online(r: &Releases) -> Online {
    match fetch(&format!("{}/latest/download/latest.json", r.url)) {
        Ok(text) => read_latest(&text, &r.this, platform_key()),
        Err(e) => Online::Unknown(e),
    }
}

fn now_s() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub struct UpdatesUi {
    pub open: bool,
    /// The check came from the start of the app (only news is shown).
    quiet: bool,
    check: Option<Job<Status>>,
    status: Option<Status>,
    rebuild: Option<Job<Result<(), String>>>,
    /// The last rebuild's result.
    rebuilt: Option<Result<(), String>>,
    /// A release build: where it looks for newer releases. None for a
    /// build from the source folder.
    pub releases: Option<Releases>,
    online_check: Option<Job<Online>>,
    /// The online check came from the app itself (launch or the daily
    /// look), not from a person or an agent asking.
    online_quiet: bool,
    pub online: Option<Online>,
    /// A newer release, by its name: the title bar's Update button shows.
    pub available: Option<String>,
    /// Update button clicked: start the installer as the app exits.
    pub install_on_exit: bool,
    /// Where the running app is (its `.app` folder), if it runs from one.
    pub this_app: Option<PathBuf>,
    /// What opens the app again after the installer (`open`).
    pub opener: PathBuf,
    /// Where the installer's words go (`update.log` in the log folder).
    pub log: Option<PathBuf>,
}

impl Default for UpdatesUi {
    fn default() -> Self {
        Self {
            open: false,
            quiet: false,
            check: None,
            status: None,
            rebuild: None,
            rebuilt: None,
            releases: Releases::of_this_build(),
            online_check: None,
            online_quiet: false,
            online: None,
            available: None,
            install_on_exit: false,
            this_app: this_app(),
            opener: default_opener(),
            log: update_log(),
        }
    }
}

/// What an installed app is called: the `.app` on a Mac; on Windows the
/// folder its program is in (`%LOCALAPPDATA%\Programs\OffGrid Slicer`).
#[cfg(not(windows))]
pub const APP_FOLDER_NAME: &str = "OffGrid Slicer.app";
#[cfg(windows)]
pub const APP_FOLDER_NAME: &str = "OffGrid Slicer";

/// Where an installed app keeps the installer it updates itself with.
pub fn bundled_installer(app: &Path) -> PathBuf {
    if cfg!(windows) {
        app.join("install.ps1")
    } else {
        app.join("Contents/Resources/install.sh")
    }
}

/// What opens the app again after an update: `open` on a Mac; on Windows
/// the program itself (the new one is put where the old one was).
fn default_opener() -> PathBuf {
    if cfg!(windows) {
        std::env::current_exe().unwrap_or_default()
    } else {
        PathBuf::from("/usr/bin/open")
    }
}

/// Where the running app is: the `.app` folder its program is in; on
/// Windows the folder of the program.
fn this_app() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    if cfg!(windows) {
        return exe.parent().map(Path::to_path_buf);
    }
    let app = exe.parent()?.parent()?.parent()?;
    (app.extension()? == "app").then(|| app.to_path_buf())
}

/// Why this copy cannot update itself, if it cannot.
fn cannot_update(app_path: Option<&Path>) -> Option<String> {
    let Some(path) = app_path else {
        return Some(tr("it isn't running from its app in a folder").into());
    };
    if path.file_name() != Some(std::ffi::OsStr::new(APP_FOLDER_NAME)) {
        return Some(if cfg!(windows) {
            crate::i18n::trf(
                "its folder was renamed ({}): name it OffGrid Slicer again",
                &[&path.display()],
            )
        } else {
            crate::i18n::trf(
                "it was renamed ({}): name it OffGrid Slicer.app again",
                &[&path.display()],
            )
        });
    }
    if !bundled_installer(path).is_file() {
        return Some(
            tr("its installer is missing: download it again from offgridevices.com/slicer").into(),
        );
    }
    None
}

/// The Update button: close the app (asking about unsaved work as usual)
/// and, as it exits, start the installer. Says why when this copy cannot
/// update itself.
pub fn install_update(app: &mut App, ctx: &egui::Context) -> Result<String, String> {
    let Some(next) = app.updates.available.clone() else {
        return Err(tr("there is no newer version to install").into());
    };
    if let Some(why) = cannot_update(app.updates.this_app.as_deref()) {
        let text = format!(
            "{} {}",
            crate::i18n::trf("This copy can't update itself: {}.", &[&why]),
            by_hand()
        );
        app.message = Some((text.clone(), true));
        return Err(text);
    }
    app.updates.install_on_exit = true;
    app.message = Some((
        crate::i18n::trf(
            "Closing to update to {}: OffGrid Slicer opens again in a moment",
            &[&next],
        ),
        false,
    ));
    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    Ok(next)
}

/// The quit question's Stay: the update waits for the next click.
pub fn update_put_off(app: &mut App) {
    app.updates.install_on_exit = false;
}

/// The log of the last update, in the log folder.
fn update_log() -> Option<PathBuf> {
    crate::logs::dir().map(|d| d.join("update.log"))
}

/// As the app exits after the Update button: start the installer.
pub fn on_exit(app: &mut App) {
    if !app.updates.install_on_exit {
        return;
    }
    let (Some(r), Some(next), Some(path), Some(log)) = (
        app.updates.releases.clone(),
        app.updates.available.clone(),
        app.updates.this_app.clone(),
        app.updates.log.clone(),
    ) else {
        return;
    };
    let opener = app.updates.opener.clone();
    match start_installer(&path, &r.url, &next, &log, &opener) {
        Ok(()) => log::info!("update to {next}: the installer is running"),
        Err(e) => log::error!("update to {next}: {e}"),
    }
}

/// Start the bundled installer, apart from this app so it outlives it:
/// it waits for this process to end, replaces `app_path` with release
/// `next` from `url`, and either way `opener` opens the app again (the
/// new one, or the old one when the update failed). What it says goes to
/// `log`, whose first line names the version.
pub fn start_installer(
    app_path: &Path,
    url: &str,
    next: &str,
    log: &Path,
    opener: &Path,
) -> Result<(), String> {
    let folder = app_path
        .parent()
        .ok_or_else(|| tr("the app has no folder").to_string())?;
    if let Some(dir) = log.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    // A copy beside the log: the installer moves this app (and the script
    // inside it) aside while it runs.
    let script = log.with_file_name(if cfg!(windows) {
        "update-install.ps1"
    } else {
        "update-install.sh"
    });
    std::fs::copy(bundled_installer(app_path), &script)
        .map_err(|e| crate::i18n::trf("could not copy the installer: {}", &[&e]))?;
    let mut c = installer_command(&script, folder, url, log, app_path, next, opener)?;
    c.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|e| crate::i18n::trf("could not start the installer: {}", &[&e]))
}

/// The command that runs the installer `script` apart from this app: it
/// writes "Updating to `next`" to `log`, runs the installer with its
/// answers given (yes, don't open, wait for this process, install into
/// `folder`, releases at `url`) and its words into `log`, adds "update
/// failed" when it fails, and either way `opener` opens the app again.
#[cfg(not(windows))]
fn installer_command(
    script: &Path,
    folder: &Path,
    url: &str,
    log: &Path,
    app_path: &Path,
    next: &str,
    opener: &Path,
) -> Result<Command, String> {
    const RUN: &str = r#"echo "Updating to $7" > "$5"
/bin/sh "$1" --yes --no-open --wait-for "$2" --prefix "$3" --base-url "$4" >> "$5" 2>&1
s=$?
[ "$s" = 0 ] || echo "update failed ($s)" >> "$5"
"$8" "$6""#;
    let mut c = Command::new("/bin/sh");
    c.arg("-c")
        .arg(RUN)
        .arg("offgrid-slicer-update")
        .arg(script)
        .arg(std::process::id().to_string())
        .arg(folder)
        .arg(url)
        .arg(log)
        .arg(app_path)
        .arg(next)
        .arg(opener);
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        // Its own process group: closing the app doesn't stop it.
        c.process_group(0);
    }
    Ok(c)
}

/// On Windows: the same, by a small PowerShell script written beside the
/// log; the log is UTF-8 without a byte-order mark, as `last_update`
/// reads it. `opener` is started with no arguments (the program itself).
#[cfg(windows)]
fn installer_command(
    script: &Path,
    folder: &Path,
    url: &str,
    log: &Path,
    app_path: &Path,
    next: &str,
    opener: &Path,
) -> Result<Command, String> {
    use std::os::windows::process::CommandExt;
    const RUN: &str = r#"param([string]$Script, [string]$WaitFor, [string]$Prefix, [string]$BaseUrl,
    [string]$Log, [string]$App, [string]$Next, [string]$Opener)
$utf8 = New-Object System.Text.UTF8Encoding($false)
[System.IO.File]::WriteAllText($Log, "Updating to $Next`r`n", $utf8)
$words = & powershell.exe -NoProfile -ExecutionPolicy Bypass -File $Script -Yes -NoOpen -WaitFor $WaitFor -Prefix $Prefix -BaseUrl $BaseUrl 2>&1 | Out-String
$s = $LASTEXITCODE
[System.IO.File]::AppendAllText($Log, $words, $utf8)
if ($s -ne 0) { [System.IO.File]::AppendAllText($Log, "update failed ($s)`r`n", $utf8) }
Start-Process -FilePath $Opener -WorkingDirectory $App
"#;
    let run = log.with_file_name("update-run.ps1");
    std::fs::write(&run, RUN)
        .map_err(|e| crate::i18n::trf("could not copy the installer: {}", &[&e]))?;
    let root = rs_core::profiles::env_dir("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
    let mut c = Command::new(
        root.join(r"System32\WindowsPowerShell\v1.0")
            .join("powershell.exe"),
    );
    c.args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
        .arg(&run)
        .arg("-Script")
        .arg(script)
        .arg("-WaitFor")
        .arg(std::process::id().to_string())
        .arg("-Prefix")
        .arg(folder)
        .arg("-BaseUrl")
        .arg(url)
        .arg("-Log")
        .arg(log)
        .arg("-App")
        .arg(app_path)
        .arg("-Next")
        .arg(next)
        .arg("-Opener")
        .arg(opener);
    // No window, and its own process group: closing the app doesn't stop it.
    const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    c.creation_flags(CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW);
    Ok(c)
}

/// What the last update's log says, once: Ok(version) when it worked,
/// Err((version, reason)) when it didn't. The log is then kept as
/// `update-last.log`.
fn last_update(log: &Path) -> Option<Result<String, (String, String)>> {
    let text = std::fs::read_to_string(log).ok()?;
    let _ = std::fs::rename(log, log.with_file_name("update-last.log"));
    let version = text
        .lines()
        .next()?
        .strip_prefix("Updating to ")?
        .trim()
        .to_string();
    if !text.lines().any(|l| l.starts_with("update failed")) {
        return Some(Ok(version));
    }
    // The installer's own words after its ✗ line say what went wrong.
    let why = text
        .lines()
        .skip_while(|l| !l.contains("was not installed"))
        .nth(1)
        .map(|l| l.trim().trim_end_matches('.').to_string())
        .filter(|l| !l.is_empty())
        .unwrap_or_else(|| tr("see update-last.log in the log folder").into());
    Some(Err((version, why)))
}

/// At launch, after an update: say how it went.
fn report_last_update(app: &mut App) {
    let Some(log) = app.updates.log.clone() else {
        return;
    };
    match last_update(&log) {
        Some(Ok(v)) => {
            app.message = Some((
                crate::i18n::trf("Updated to OffGrid Slicer {}", &[&v]),
                false,
            ));
        }
        Some(Err((v, why))) => {
            app.message = Some((
                format!(
                    "{} {}",
                    crate::i18n::trf(
                        "The update to {} didn't finish, so this version stayed: {}.",
                        &[&v, &why],
                    ),
                    by_hand()
                ),
                true,
            ));
        }
        None => {}
    }
}

/// Look for a newer release now (a person or an agent asking: shown as
/// work in progress), or quietly (the app's own daily look).
pub fn start_online_check(app: &mut App, ctx: &egui::Context, quiet: bool) {
    let Some(r) = app.updates.releases.clone() else {
        return;
    };
    if app.updates.online_check.is_some() {
        return;
    }
    app.updates.online_quiet = quiet;
    app.settings.prefs.last_update_check = Some(now_s());
    app.settings.mark_prefs();
    let work = move |_: &crate::jobs::JobCtl| check_online(&r);
    app.updates.online_check = Some(if quiet {
        Job::spawn_untracked("Checking for updates", ctx, work)
    } else {
        Job::spawn("Checking for updates", ctx, work)
    });
}

/// The automatic check is on and a day has passed since the last look.
fn due(app: &App) -> bool {
    let p = &app.settings.prefs;
    app.updates.releases.is_some()
        && p.check_updates
        && app.updates.online_check.is_none()
        && p.last_update_check
            .is_none_or(|t| now_s().saturating_sub(t) >= DAY_S)
}

/// Looking for a newer release.
pub fn checking_online(app: &App) -> bool {
    app.updates.online_check.is_some()
}

fn source() -> PathBuf {
    PathBuf::from(SOURCE_DIR)
}

fn start_check(app: &mut App, ctx: &egui::Context, quiet: bool) {
    if app.updates.check.is_some() {
        return;
    }
    app.updates.quiet = quiet;
    let work = |_: &crate::jobs::JobCtl| check(&source(), BUILD_COMMIT);
    // Nobody waits on the quiet check at launch, and it can stall for as
    // long as macOS waits to be allowed into the source folder: it must
    // not keep the app busy.
    app.updates.check = Some(if quiet {
        Job::spawn_untracked("Checking for updates", ctx, work)
    } else {
        Job::spawn("Checking for updates", ctx, work)
    });
}

/// "Version 0.1.0 · build 1a2b3c4 (5 Dec 2026)".
pub fn build_text() -> String {
    let short: String = BUILD_COMMIT.chars().take(7).collect();
    let date = BUILD_COMMIT_TIME.get(..10).unwrap_or("");
    let mut s = crate::i18n::trf("Version {} · build {}", &[&VERSION, &short]);
    if !date.is_empty() {
        s += &crate::i18n::trf(" ({})", &[&date]);
    }
    if BUILD_CHANGED == "1" {
        s += " with changes not yet committed";
    }
    s
}

/// Looking for a newer version.
pub fn checking(app: &App) -> bool {
    app.updates.check.is_some()
}

/// A rebuild is running. (The quiet check at launch is not work anyone
/// waits on.)
pub fn rebuilding(app: &App) -> bool {
    app.updates.rebuild.is_some()
}

/// At launch: check quietly, and say so only if there is something newer.
/// A release says how the last update went and looks online once a day;
/// a build from the source folder looks there.
pub fn check_at_launch(app: &mut App, ctx: &egui::Context) {
    if app.updates.releases.is_some() {
        report_last_update(app);
        if due(app) {
            start_online_check(app, ctx, true);
        }
    } else {
        start_check(app, ctx, true);
    }
}

/// Every frame: finished jobs and the window.
pub fn frame(app: &mut App, ctx: &egui::Context) {
    if let Some(online) = take_done(&mut app.updates.online_check) {
        app.updates.available = match &online {
            Online::Newer { version } => Some(version.clone()),
            Online::UpToDate { .. } => None,
            Online::Unknown(_) => app.updates.available.take(),
        };
        if let (false, Online::Unknown(why)) = (app.updates.online_quiet, &online) {
            app.message = Some((crate::i18n::trf("Could not check: {}", &[&why]), true));
        }
        app.updates.online = Some(online);
    }
    // Left open for days, it still looks once a day.
    if due(app) {
        start_online_check(app, ctx, true);
    }
    if let Some(status) = take_done(&mut app.updates.check) {
        if app.updates.quiet
            && let Status::Newer { commits, .. } = &status
        {
            app.message = Some((
                crate::i18n::trf(
                    "A newer OffGrid Slicer is ready to build ({} change(s)): Help › About OffGrid Slicer",
                    &[&commits],
                ),
                false,
            ));
        }
        app.updates.status = Some(status);
    }
    if let Some(r) = take_done(&mut app.updates.rebuild) {
        app.message = Some(match &r {
            Ok(()) => (
                "Rebuilt: quit OffGrid Slicer and open it again to use the new version".into(),
                false,
            ),
            Err(_) => (
                "The rebuild stopped: see Help › About OffGrid Slicer".into(),
                true,
            ),
        });
        app.updates.rebuilt = Some(r);
    }
    window(app, ctx);
}

fn window(app: &mut App, ctx: &egui::Context) {
    if !app.updates.open {
        return;
    }
    let mut open = true;
    let mut check_now = false;
    let mut rebuild_now = false;
    egui::Window::new(tr("About OffGrid Slicer"))
        .open(&mut open)
        .pivot(egui::Align2::CENTER_CENTER)
        .default_pos(ctx.content_rect().center())
        .resizable(false)
        .collapsible(false)
        .show(ctx, |ui| {
            ui.set_width(380.0);
            ui.heading(tr("OffGrid Slicer"));
            ui.label(build_text());
            if let Some(r) = &app.updates.releases {
                ui.label(crate::i18n::trf("Release {}", &[&r.this]));
                ui.label(Text::muted(tr(
                    "Works offline. It goes online only to your printer, and once a day to see whether a newer version is out (Settings › Check for updates automatically).",
                )));
                ui.separator();
                release_section(app, ui, ctx);
                return;
            }
            ui.label(Text::muted(tr(
                "Works offline. It talks only to your printer on your own network.",
            )));
            ui.label(Text::muted(crate::i18n::trf(
                "Built from {}",
                &[&SOURCE_DIR],
            )));
            ui.separator();
            let busy = checking(app) || rebuilding(app);
            ui.horizontal(|ui| {
                check_now = Button::new("Check for updates")
                    .enabled(!busy)
                    .show(ui)
                    .clicked();
                if app.updates.check.is_some() {
                    ui.spinner();
                }
            });
            match &app.updates.status {
                Some(Status::UpToDate) => {
                    ui.label(tr("This is the newest version in the source folder."));
                }
                Some(Status::Newer { commits, latest }) => {
                    ui.label(crate::i18n::trf(
                        "The source folder has {} change(s) newer than this version",
                        &[&commits],
                    ));
                    if !latest.is_empty() {
                        ui.label(Text::muted(crate::i18n::trf("Latest: {}", &[&latest])));
                    }
                    ui.horizontal(|ui| {
                        rebuild_now = Button::new("Rebuild now")
                            .enabled(!busy)
                            .show(ui)
                            .on_hover_text(crate::i18n::trf(
                                "Runs {} in the source folder",
                                &[&BUILD_SCRIPT],
                            ))
                            .clicked();
                        if app.updates.rebuild.is_some() {
                            ui.spinner();
                            ui.label(tr("Building… this takes a few minutes"));
                        }
                    });
                }
                Some(Status::Unknown(why)) => {
                    ui.label(Text::warn(crate::i18n::trf("Could not check: {}", &[&why])));
                }
                None => {}
            }
            if let Some(Err(e)) = &app.updates.rebuilt {
                ui.label(Text::warn(tr("The rebuild stopped:")));
                ui.label(Text::body(e).small());
            }
        });
    app.updates.open = open;
    if check_now {
        start_check(app, ctx, false);
    }
    if rebuild_now {
        app.updates.rebuilt = None;
        app.updates.rebuild = Some(Job::spawn("Rebuilding OffGrid Slicer", ctx, |_| {
            rebuild_in(&source())
        }));
    }
}

/// The About window's part for a release: check now, what was found,
/// and the same update as the title bar's button.
fn release_section(app: &mut App, ui: &mut egui::Ui, ctx: &egui::Context) {
    let busy = checking_online(app);
    let mut look = false;
    ui.horizontal(|ui| {
        look = Button::new("Check for updates")
            .enabled(!busy)
            .show(ui)
            .clicked();
        if busy {
            ui.spinner();
        }
    });
    if look {
        start_online_check(app, ctx, false);
    }
    match app.updates.online.clone() {
        Some(Online::UpToDate { .. }) => {
            ui.label(tr("This is the newest version."));
        }
        Some(Online::Newer { version }) => {
            ui.label(crate::i18n::trf("OffGrid Slicer {} is out.", &[&version]));
            if Button::new("Update and reopen")
                .primary()
                .show(ui)
                .on_hover_text(tr(
                    "OffGrid Slicer closes, puts the new version in its place and opens it again",
                ))
                .clicked()
            {
                let _ = install_update(app, ctx);
            }
        }
        Some(Online::Unknown(why)) => {
            ui.label(Text::warn(crate::i18n::trf("Could not check: {}", &[&why])));
            ui.label(Text::muted(by_hand()));
        }
        None => {}
    }
}

/// The Settings menu's switch for the daily look (releases only: a build
/// from the source folder never goes online).
pub fn menu(app: &mut App, ui: &mut egui::Ui) {
    if app.updates.releases.is_none() {
        return;
    }
    if crate::menus::check(
        ui,
        &mut app.settings.prefs.check_updates,
        "Check for updates automatically",
    )
    .on_hover_text(tr(
        "Once a day, OffGrid Slicer reads the newest version's number from GitHub. Nothing about you or your prints is sent.",
    ))
    .changed()
    {
        app.settings.mark_prefs();
    }
}

/// For agents: the update state, as the About window and the title bar
/// show it.
pub fn state(app: &App) -> serde_json::Value {
    use serde_json::json;
    match &app.updates.releases {
        Some(r) => json!({
            "kind": "release",
            "this_version": r.this,
            "automatic": app.settings.prefs.check_updates,
            "last_checked_unix_s": app.settings.prefs.last_update_check,
            "checking": checking_online(app),
            "newest": match &app.updates.online {
                Some(Online::UpToDate { newest }) => Some(newest.clone()),
                Some(Online::Newer { version }) => Some(version.clone()),
                _ => None,
            },
            "update_available": app.updates.available,
            "could_not_check": match &app.updates.online {
                Some(Online::Unknown(why)) => Some(why.clone()),
                _ => None,
            },
            "can_update_itself": cannot_update(app.updates.this_app.as_deref()).is_none(),
            "why_not": cannot_update(app.updates.this_app.as_deref()),
        }),
        None => json!({
            "kind": "source",
            "this_version": build_text(),
            "source_folder": SOURCE_DIR,
            "checking": checking(app),
            "newer_source": match &app.updates.status {
                Some(Status::Newer { commits, latest }) => json!({"commits": commits, "latest": latest}),
                _ => serde_json::Value::Null,
            },
            "up_to_date": matches!(app.updates.status, Some(Status::UpToDate)),
            "could_not_check": match &app.updates.status {
                Some(Status::Unknown(why)) => Some(why.clone()),
                _ => None,
            },
        }),
    }
}

/// For agents: check now, as the About window's Check for updates does.
pub fn check_now(app: &mut App, ctx: &egui::Context) {
    if app.updates.releases.is_some() {
        start_online_check(app, ctx, false);
    } else {
        start_check(app, ctx, false);
    }
}

/// For tests: a pretend GitHub Releases on this computer that answers
/// every request with `body` (status `status`); its releases address.
#[cfg(test)]
pub fn serve(status: u16, body: &str) -> String {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().unwrap().port();
    let body = body.to_string();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut s) = stream else { continue };
            let mut buf = [0u8; 4096];
            let _ = s.read(&mut buf);
            let _ = write!(
                s,
                "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
        }
    });
    format!("http://127.0.0.1:{port}/releases")
}

/// For tests: a `latest.json` naming release `version` for both kinds of
/// Mac and for Windows on Intel/AMD.
#[cfg(test)]
pub fn latest_json(version: &str) -> String {
    format!(
        r#"{{"name": "OffGrid Slicer", "version": "{version}", "tag": "v{version}", "files": {{
    "macos-arm64": {{"file": "OffGrid-Slicer-macos-universal.zip", "sha256": "00", "size": 1, "chips": "universal"}},
    "macos-x86_64": {{"file": "OffGrid-Slicer-macos-universal.zip", "sha256": "00", "size": 1, "chips": "universal"}},
    "windows-x86_64": {{"file": "OffGrid-Slicer-windows-x86_64.zip", "sha256": "00", "size": 1}}
}}}}"#
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn curl_failures_read_as_plain_words() {
        assert_eq!(
            curl_failure(Some(6), "curl: (6) Could not resolve host: github.com"),
            "this computer isn't online, or GitHub can't be reached"
        );
        assert_eq!(
            curl_failure(Some(22), "curl: (22) The requested URL returned error: 404"),
            "GitHub has no newest version to give (HTTP 404)"
        );
        assert_eq!(
            curl_failure(Some(60), "curl: (60) SSL certificate problem"),
            "the connection to GitHub couldn't be made secure"
        );
        assert_eq!(
            curl_failure(Some(99), "curl: (99) odd"),
            "no answer from GitHub ((99) odd)"
        );
    }

    #[test]
    fn release_names_compare_by_version_then_build() {
        assert!(is_newer("0.1.0-58", "0.1.0-57"));
        assert!(is_newer("0.1.0-100", "0.1.0-99"), "numbers, not letters");
        assert!(is_newer("0.2.0-1", "0.1.0-99"));
        assert!(
            is_newer("0.1.0-1", "0.1.0"),
            "a build of main is past the plain version"
        );
        assert!(is_newer("v0.1.1", "0.1.0-5"));
        assert!(!is_newer("0.1.0-57", "0.1.0-57"));
        assert!(!is_newer("0.1.0-56", "0.1.0-57"));
        assert!(!is_newer("nonsense", "0.1.0-57"));
        assert!(!is_newer("0.1.0-58", ""));
    }

    #[test]
    fn latest_json_is_read_for_this_kind_of_mac() {
        let text = latest_json("0.1.0-58");
        assert_eq!(
            read_latest(&text, "0.1.0-57", "macos-arm64"),
            Online::Newer {
                version: "0.1.0-58".into()
            }
        );
        assert_eq!(
            read_latest(&text, "0.1.0-58", "macos-arm64"),
            Online::UpToDate {
                newest: "0.1.0-58".into()
            }
        );
        assert_eq!(
            read_latest(&text, "0.1.0-57", "windows-x86_64"),
            Online::Newer {
                version: "0.1.0-58".into()
            }
        );
        assert!(matches!(
            read_latest(&text, "0.1.0-57", "macos-riscv"),
            Online::Unknown(_)
        ));
        match read_latest(&text, "0.1.0-57", "windows-arm64") {
            Online::Unknown(why) => assert!(why.contains("this PC"), "{why}"),
            other => panic!("{other:?}"),
        }
        assert!(matches!(
            read_latest("<html>", "0.1.0-57", "macos-arm64"),
            Online::Unknown(_)
        ));
        assert!(matches!(
            read_latest("{}", "0.1.0-57", "macos-arm64"),
            Online::Unknown(_)
        ));
    }

    #[cfg(any(target_os = "macos", windows))]
    #[test]
    fn the_newest_release_is_looked_up_online() {
        let r = Releases {
            this: "0.1.0-57".into(),
            url: serve(200, &latest_json("0.1.0-58")),
        };
        assert_eq!(
            check_online(&r),
            Online::Newer {
                version: "0.1.0-58".into()
            }
        );
        let gone = Releases {
            this: "0.1.0-57".into(),
            url: serve(404, "Not Found"),
        };
        assert!(matches!(check_online(&gone), Online::Unknown(_)));
        // Anything but https is refused, except from this computer.
        assert!(fetch("http://example.com/latest.json").is_err());
    }

    /// A server busy for now is asked once more, a page that is not there
    /// is not, and a request that failed every time is an error.
    #[cfg(any(target_os = "macos", windows))]
    #[test]
    fn only_failures_that_may_pass_are_tried_again() {
        use std::io::{Read, Write};
        use std::sync::Arc;
        use std::sync::atomic::{AtomicUsize, Ordering};
        // Answers with each status in turn, then goes on with the last;
        // counts what it was asked.
        let server = |statuses: &'static [u16]| {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
            let port = listener.local_addr().unwrap().port();
            let asked = Arc::new(AtomicUsize::new(0));
            let count = asked.clone();
            std::thread::spawn(move || {
                for mut s in listener.incoming().flatten() {
                    let n = count.fetch_add(1, Ordering::SeqCst);
                    let status = statuses[n.min(statuses.len() - 1)];
                    let _ = s.read(&mut [0u8; 4096]);
                    let _ = write!(
                        s,
                        "HTTP/1.1 {status} X\r\nContent-Length: 4\r\nConnection: close\r\n\r\nlist"
                    );
                }
            });
            (format!("http://127.0.0.1:{port}/x"), asked)
        };
        for (statuses, ok, asks) in [
            (&[200][..], true, 1),
            (&[503, 200], true, 2),
            (&[503], false, 2),
            (&[404], false, 1),
        ] {
            let (url, asked) = server(statuses);
            let got = fetch(&url);
            assert_eq!(got.is_ok(), ok, "{statuses:?}: {got:?}");
            assert_eq!(asked.load(Ordering::SeqCst), asks, "{statuses:?}");
        }
        assert!(may_pass(Some(6), "curl: (6) Could not resolve host"));
        assert!(may_pass(Some(28), "curl: (28) Operation timed out"));
        assert!(!may_pass(Some(7), "curl: (7) Failed to connect"));
        assert!(!may_pass(Some(60), "curl: (60) SSL certificate problem"));
    }

    /// A pretend installed app in a folder of its own, with `installer` as
    /// its bundled installer.
    fn fake_app(name: &str, installer: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("rs-update-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let app = d.join(APP_FOLDER_NAME);
        let script = bundled_installer(&app);
        std::fs::create_dir_all(script.parent().unwrap()).unwrap();
        std::fs::write(script, installer).unwrap();
        app
    }

    #[test]
    fn only_a_whole_app_named_as_installed_can_update_itself() {
        assert!(cannot_update(None).is_some());
        let app = fake_app("whole", "exit 0\n");
        assert_eq!(cannot_update(Some(&app)), None);
        std::fs::remove_file(bundled_installer(&app)).unwrap();
        assert!(cannot_update(Some(&app)).unwrap().contains("installer"));
        let renamed = app.with_file_name("My Slicer.app");
        assert!(cannot_update(Some(&renamed)).unwrap().contains("renamed"));
        let _ = std::fs::remove_dir_all(app.parent().unwrap());
    }

    /// Wait for `path` to exist (the installer runs apart from the test).
    fn wait_for(path: &Path) -> String {
        for _ in 0..800 {
            if let Ok(t) = std::fs::read_to_string(path)
                && !t.is_empty()
            {
                return t;
            }
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
        panic!("{} never appeared", path.display());
    }

    /// The Update button's installer run: the bundled installer gets
    /// --yes, --no-open, this process to wait for, the app's folder and the
    /// releases address; then the app is opened again, whether the
    /// installer worked or not, and the next launch reads how it went.
    #[cfg(unix)]
    #[test]
    fn the_installer_runs_apart_and_the_app_opens_again() {
        for (works, name) in [(true, "works"), (false, "fails")] {
            let installer = if works {
                "echo \"$@\" > \"$(dirname \"$0\")/args\"\necho Done.\n"
            } else {
                "echo \"$@\" > \"$(dirname \"$0\")/args\"\necho '✗ OffGrid Slicer was not installed.'\necho \"  Couldn't reach github.com to find the newest version.\"\nexit 3\n"
            };
            let app = fake_app(name, installer);
            let dir = app.parent().unwrap().to_path_buf();
            let opener = dir.join("open.sh");
            std::fs::write(
                &opener,
                format!("echo \"$1\" > \"{}/opened\"\n", dir.display()),
            )
            .unwrap();
            let status = Command::new("/bin/chmod")
                .arg("+x")
                .arg(&opener)
                .status()
                .unwrap();
            assert!(status.success());
            let log = dir.join("logs/update.log");
            start_installer(
                &app,
                "https://example.com/releases",
                "0.1.0-58",
                &log,
                &opener,
            )
            .unwrap();
            let opened = wait_for(&dir.join("opened"));
            assert_eq!(opened.trim(), app.display().to_string(), "{name}");
            let args = std::fs::read_to_string(dir.join("logs/args")).unwrap();
            let pid = std::process::id().to_string();
            assert!(args.contains("--yes --no-open"), "{args}");
            assert!(args.contains(&format!("--wait-for {pid}")), "{args}");
            assert!(
                args.contains(&format!("--prefix {}", dir.display())),
                "{args}"
            );
            assert!(
                args.contains("--base-url https://example.com/releases"),
                "{args}"
            );
            match last_update(&log) {
                Some(Ok(v)) => assert!(works && v == "0.1.0-58"),
                Some(Err((v, why))) => {
                    assert!(!works && v == "0.1.0-58");
                    assert!(why.contains("Couldn't reach github.com"), "{why}");
                }
                None => panic!("no update log"),
            }
            // Read once: kept as update-last.log, not reported again.
            assert!(last_update(&log).is_none());
            assert!(dir.join("logs/update-last.log").is_file());
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    fn run(dir: &Path, args: &[&str]) -> String {
        git(dir, args).unwrap_or_else(|e| panic!("git {args:?}: {e}"))
    }

    /// The same on Windows: the bundled install.ps1 gets -Yes, -NoOpen,
    /// this process to wait for, the app's folder and the releases
    /// address; then the opener starts, whether it worked or not.
    #[cfg(windows)]
    #[test]
    fn the_installer_runs_apart_and_the_app_opens_again_on_windows() {
        for (works, name) in [(true, "works"), (false, "fails")] {
            let installer = if works {
                "Set-Content -LiteralPath (Join-Path $PSScriptRoot 'args') -Value ($args -join ' ')\nWrite-Output 'Done.'\n"
            } else {
                "Set-Content -LiteralPath (Join-Path $PSScriptRoot 'args') -Value ($args -join ' ')\nWrite-Output 'x OffGrid Slicer was not installed.'\nWrite-Output \"  Couldn't reach github.com to find the newest version.\"\nexit 3\n"
            };
            let app = fake_app(name, installer);
            let dir = app.parent().unwrap().to_path_buf();
            let opener = dir.join("open.cmd");
            std::fs::write(
                &opener,
                format!("@echo opened> \"{}\\opened\"\r\n", dir.display()),
            )
            .unwrap();
            let log = dir.join("logs").join("update.log");
            start_installer(
                &app,
                "https://example.com/releases",
                "0.1.0-58",
                &log,
                &opener,
            )
            .unwrap();
            let opened = wait_for(&dir.join("opened"));
            assert_eq!(opened.trim(), "opened", "{name}");
            let args = std::fs::read_to_string(dir.join("logs").join("args")).unwrap();
            let pid = std::process::id().to_string();
            assert!(args.contains("-Yes -NoOpen"), "{args}");
            assert!(args.contains(&format!("-WaitFor {pid}")), "{args}");
            assert!(
                args.contains(&format!("-Prefix {}", dir.display())),
                "{args}"
            );
            assert!(
                args.contains("-BaseUrl https://example.com/releases"),
                "{args}"
            );
            match last_update(&log) {
                Some(Ok(v)) => assert!(works && v == "0.1.0-58", "{name}: {v}"),
                Some(Err((v, why))) => {
                    assert!(!works && v == "0.1.0-58", "{name}: {v}");
                    assert!(why.contains("Couldn't reach github.com"), "{why}");
                }
                None => panic!("{name}: no log"),
            }
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    /// A source folder with two commits: a build from the first sees one
    /// newer change, a build from the second is up to date.
    #[test]
    fn newer_source_is_found() {
        let d = std::env::temp_dir().join(format!("rs-updates-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("scripts")).unwrap();
        std::fs::write(d.join(BUILD_SCRIPT), "exit 0\n").unwrap();
        run(&d, &["init", "-q"]);
        let commit = |msg: &str| {
            run(
                &d,
                &[
                    "-c",
                    "user.name=t",
                    "-c",
                    "user.email=t@t",
                    "commit",
                    "-q",
                    "--allow-empty",
                    "-m",
                    msg,
                ],
            );
            run(&d, &["rev-parse", "HEAD"])
        };
        run(&d, &["add", "."]);
        let first = commit("first");
        let second = commit("Faster supports");
        assert_eq!(
            check(&d, &first),
            Status::Newer {
                commits: 1,
                latest: "Faster supports".into()
            }
        );
        assert_eq!(check(&d, &second), Status::UpToDate);
        assert!(matches!(check(&d, "unknown"), Status::Unknown(_)));
        assert!(matches!(check(&d, "0123456789abcdef"), Status::Unknown(_)));
        assert!(matches!(
            check(&d.join("missing"), &second),
            Status::Unknown(_)
        ));
        // The stand-in build scripts are shell scripts.
        #[cfg(not(windows))]
        {
            assert_eq!(rebuild_in(&d), Ok(()));
            std::fs::write(d.join(BUILD_SCRIPT), "echo broke >&2\nexit 3\n").unwrap();
            assert_eq!(rebuild_in(&d), Err("broke".into()));
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn the_build_knows_its_source() {
        assert_eq!(BUILD_COMMIT.len(), 40, "{BUILD_COMMIT}");
        assert!(source().join(BUILD_SCRIPT).is_file());
        assert!(build_text().starts_with("Version "));
    }
}
