//! Log files, so a problem can be read about later and fixed.
//!
//! The app writes what it does to one file a day (UTC) in
//! `~/Library/Logs/OffGrid Slicer`: `app-YYYY-MM-DD.log` for the app and
//! `mcp-YYYY-MM-DD.log` for the server AI apps start. Files older than
//! [`KEEP_DAYS`] are removed when the app opens and when the day changes;
//! nothing else in the folder is touched. Settings › Logs chooses how much
//! is written ([`Detail`]); the agent reads the files with `read_log`.
//!
//! Each line is written straight to the file, so a crash loses nothing
//! before it, and a crash itself is written with its backtrace. Text
//! typed into fields is never written (it may be a password or a key).

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use eframe::egui;
use serde::{Deserialize, Serialize};

use crate::app::App;
use crate::i18n::tr;
use crate::theme;

/// Log files are kept this many days.
pub const KEEP_DAYS: u64 = 30;

/// Longest message written; longer ones are cut, saying how long they were.
const MAX_MESSAGE: usize = 8_000;

/// How much the app writes to its log files.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Detail {
    /// Nothing.
    Off,
    /// Problems, and each main step: imports, slicing, exports, printers.
    Normal,
    /// Everything: also each click, key, setting changed and agent call.
    #[default]
    Everything,
}

impl Detail {
    pub const ALL: [Self; 3] = [Self::Off, Self::Normal, Self::Everything];

    pub fn name(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Normal => "Normal",
            Self::Everything => "Everything",
        }
    }

    fn code(self) -> u8 {
        self as u8
    }

    fn from_code(c: u8) -> Self {
        match c {
            0 => Self::Off,
            1 => Self::Normal,
            _ => Self::Everything,
        }
    }
}

/// The folder log files are in.
pub fn dir() -> Option<PathBuf> {
    if cfg!(target_os = "macos") {
        return Some(rs_core::profiles::home_dir()?.join("Library/Logs/OffGrid Slicer"));
    }
    if cfg!(windows) {
        let local = rs_core::profiles::env_dir("LOCALAPPDATA")?;
        return Some(local.join(rs_core::profiles::APP_FOLDER).join("Logs"));
    }
    rs_core::profiles::config_dir().map(|d| d.join("logs"))
}

/// The log folder's name on macOS before the app was renamed (Resin
/// Slicer), the same as the old settings folder's. Elsewhere the logs sit
/// in the settings folder, which `rs_core::profiles::carry_over` copies.
const OLD_FOLDER: &str = rs_core::profiles::OLD_APP_FOLDER;

/// Move the old log folder to `dir`, once: only when `dir` does not exist
/// yet and the old one, beside it, does. A plain rename on the same disk,
/// so nothing is copied and nothing lost. What happened, for the log.
fn carry_over_old(dir: &Path) -> Option<String> {
    if !cfg!(target_os = "macos") || std::fs::symlink_metadata(dir).is_ok() {
        return None;
    }
    let old = dir.with_file_name(OLD_FOLDER);
    if !std::fs::symlink_metadata(&old).is_ok_and(|m| m.is_dir()) {
        return None;
    }
    Some(match std::fs::rename(&old, dir) {
        Ok(()) => format!("moved the old logs from {}", old.display()),
        Err(e) => format!("the old logs stay in {}: {e}", old.display()),
    })
}

/// Which program writes a log file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    App,
    Mcp,
}

impl Kind {
    fn prefix(self) -> &'static str {
        match self {
            Self::App => "app",
            Self::Mcp => "mcp",
        }
    }
}

/// `YYYY-MM-DD` (UTC) of a time.
fn day_of(t: SystemTime) -> String {
    let secs = t.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs()) as i64;
    rs_engine::iso_utc(secs, 0)[..10].to_string()
}

/// The log file of `kind` for `day`.
fn file_name(kind: Kind, day: &str) -> String {
    format!("{}-{day}.log", kind.prefix())
}

/// Whether `name` is one of the app's log files (`app-` or `mcp-`, a date,
/// `.log`): only those are ever removed.
fn is_log_file(name: &str) -> bool {
    let Some(rest) = name
        .strip_prefix("app-")
        .or_else(|| name.strip_prefix("mcp-"))
        .and_then(|r| r.strip_suffix(".log"))
    else {
        return false;
    };
    rest.len() == 10
        && rest.char_indices().all(|(i, c)| match i {
            4 | 7 => c == '-',
            _ => c.is_ascii_digit(),
        })
}

/// Remove the log files in `dir` last written more than [`KEEP_DAYS`]
/// before `now`; returns how many went.
pub fn prune(dir: &Path, now: SystemTime) -> usize {
    let Some(cutoff) = now.checked_sub(Duration::from_secs(KEEP_DAYS * 86_400)) else {
        return 0;
    };
    let mut removed = 0;
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = entry.file_name();
        if !is_log_file(&name.to_string_lossy()) {
            continue;
        }
        let old = entry
            .metadata()
            .and_then(|m| m.modified())
            .is_ok_and(|t| t < cutoff);
        if old && std::fs::remove_file(entry.path()).is_ok() {
            removed += 1;
        }
    }
    removed
}

/// The open log file and the day it is for.
struct Sink {
    kind: Kind,
    dir: PathBuf,
    day: String,
    file: Option<File>,
}

impl Sink {
    fn write(&mut self, now: SystemTime, line: &str) {
        let day = day_of(now);
        if self.file.is_none() || day != self.day {
            if self.file.is_some() {
                prune(&self.dir, now);
            }
            self.day = day;
            self.file = std::fs::create_dir_all(&self.dir).ok().and_then(|()| {
                OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(self.dir.join(file_name(self.kind, &self.day)))
                    .ok()
            });
        }
        if let Some(f) = &mut self.file {
            // One write per line: lines from two threads never mix.
            let _ = f.write_all(line.as_bytes());
        }
    }
}

static DETAIL: AtomicU8 = AtomicU8::new(2);
static SINK: Mutex<Option<Sink>> = Mutex::new(None);

/// Whether a message from `target` at `level` is written at `detail`. The
/// app's own code writes all it says at Everything and its main steps at
/// Normal; the libraries under it only their warnings (and, at
/// Everything, their notes).
fn wanted(detail: Detail, target: &str, level: log::Level) -> bool {
    let ours = target.starts_with("offgrid_slicer") || target.starts_with("rs_");
    match (detail, ours) {
        (Detail::Off, _) => false,
        (Detail::Normal, true) => level <= log::Level::Info,
        (Detail::Normal, false) => level <= log::Level::Warn,
        (Detail::Everything, true) => true,
        (Detail::Everything, false) => level <= log::Level::Info,
    }
}

struct Logger;

impl log::Log for Logger {
    fn enabled(&self, m: &log::Metadata) -> bool {
        wanted(detail(), m.target(), m.level())
    }

    fn log(&self, record: &log::Record) {
        if !self.enabled(record.metadata()) {
            return;
        }
        let now = SystemTime::now();
        let line = format_line(now, record);
        if let Some(sink) = SINK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .as_mut()
        {
            sink.write(now, &line);
        }
    }

    fn flush(&self) {}
}

fn format_line(now: SystemTime, record: &log::Record) -> String {
    let since = now.duration_since(UNIX_EPOCH).unwrap_or_default();
    let stamp = rs_engine::iso_utc(since.as_secs() as i64, since.subsec_millis());
    let thread = std::thread::current();
    let mut message = record.args().to_string();
    cut(&mut message);
    format!(
        "{stamp} {:<5} [{}] {}: {message}\n",
        record.level(),
        thread.name().unwrap_or("-"),
        record.target(),
    )
}

/// Cut `s` to [`MAX_MESSAGE`] bytes at a character boundary.
fn cut(s: &mut String) {
    if s.len() <= MAX_MESSAGE {
        return;
    }
    let total = s.len();
    let mut end = MAX_MESSAGE;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    s.truncate(end);
    s.push_str(&format!(" … (cut; {total} bytes in all)"));
}

/// How much is written now.
pub fn detail() -> Detail {
    Detail::from_code(DETAIL.load(Ordering::Relaxed))
}

/// Change how much is written (from Settings, at once).
pub fn set_detail(d: Detail) {
    DETAIL.store(d.code(), Ordering::Relaxed);
    log::info!("log detail now {}", d.name());
}

/// Start writing logs for `kind` at `detail`: remove old files, catch
/// crashes, and write what is running. Called once, first thing.
pub fn start(kind: Kind, detail: Detail) {
    DETAIL.store(detail.code(), Ordering::Relaxed);
    let Some(dir) = dir() else {
        return;
    };
    let carried = carry_over_old(&dir);
    let removed = prune(&dir, SystemTime::now());
    *SINK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(Sink {
        kind,
        dir,
        day: String::new(),
        file: None,
    });
    if log::set_logger(&Logger).is_err() {
        return;
    }
    log::set_max_level(log::LevelFilter::Trace);
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        log::error!(
            target: "offgrid_slicer::crash",
            "the app crashed: {info}\n{}",
            std::backtrace::Backtrace::force_capture()
        );
        previous(info);
    }));
    log::info!(
        "OffGrid Slicer {} ({}) started as {:?}: {}, {} CPU cores, log detail {}; {removed} old log files removed",
        env!("CARGO_PKG_VERSION"),
        crate::updates::BUILD_COMMIT,
        kind,
        system_version(),
        std::thread::available_parallelism().map_or(0, |n| n.get()),
        detail.name(),
    );
    if let Some(note) = carried {
        log::info!("{note}");
    }
}

/// The system and its version: "macOS 26.1", "Windows 10.0.26100", or
/// the system's name and "unknown".
pub fn system_version() -> String {
    if cfg!(windows) {
        // `ver` prints "Microsoft Windows [Version 10.0.26100.1234]".
        let out = std::process::Command::new("cmd")
            .args(["/d", "/c", "ver"])
            .stdin(std::process::Stdio::null())
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
            .unwrap_or_default();
        let version = out
            .split("Version ")
            .nth(1)
            .and_then(|r| r.split(']').next())
            .unwrap_or("unknown");
        return format!("Windows {version}");
    }
    if !cfg!(target_os = "macos") {
        return format!("{} unknown", std::env::consts::OS);
    }
    format!("macOS {}", macos_version())
}

/// The Mac's system version ("26.1"), or "unknown".
fn macos_version() -> String {
    let plist = std::fs::read_to_string("/System/Library/CoreServices/SystemVersion.plist")
        .unwrap_or_default();
    plist
        .split("<key>ProductVersion</key>")
        .nth(1)
        .and_then(|r| r.split("<string>").nth(1))
        .and_then(|r| r.split("</string>").next())
        .unwrap_or("unknown")
        .to_string()
}

/// What was last written about the window, so each thing is written once.
#[derive(Default)]
struct Seen {
    message: Option<(String, bool)>,
    editing: Option<String>,
}

static SEEN: Mutex<Option<Seen>> = Mutex::new(None);

/// After each frame: write the clicks, keys and settings changed in it,
/// and any new message shown in the status bar.
pub fn after_frame(ctx: &egui::Context, message: &Option<(String, bool)>, chosen: Detail) {
    // Settings may change under it (another user's settings opened).
    if chosen != detail() {
        set_detail(chosen);
    }
    let d = detail();
    if d == Detail::Off {
        return;
    }
    let mut seen = SEEN
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let seen = seen.get_or_insert_with(Seen::default);
    if seen.message != *message {
        match message {
            Some((text, true)) => log::warn!("shown: {text}"),
            Some((text, false)) => log::info!("shown: {text}"),
            None => {}
        }
        seen.message = message.clone();
    }
    if d != Detail::Everything {
        return;
    }
    ctx.output(|o| {
        for e in &o.events {
            widget_event(e, &mut seen.editing);
        }
    });
    let typing = ctx.egui_wants_keyboard_input();
    ctx.input(|i| {
        for e in &i.events {
            match e {
                egui::Event::Key {
                    key,
                    pressed: true,
                    repeat: false,
                    modifiers,
                    ..
                } if !typing || modifiers.command || modifiers.ctrl => {
                    log::debug!("key {}", key_name(*modifiers, *key));
                }
                egui::Event::PointerButton {
                    pos,
                    button,
                    pressed: true,
                    modifiers,
                } => {
                    log::debug!(
                        "{button:?} mouse button at ({:.0}, {:.0}){}",
                        pos.x,
                        pos.y,
                        if modifiers.is_none() {
                            String::new()
                        } else {
                            format!(" with {}", modifier_names(*modifiers))
                        }
                    );
                }
                _ => {}
            }
        }
        for f in &i.raw.dropped_files {
            log::info!("file dropped on the window: {:?}", f.path());
        }
    });
}

fn modifier_names(m: egui::Modifiers) -> String {
    let mut names = Vec::new();
    for (on, name) in [
        (m.command || m.mac_cmd, "Cmd"),
        (m.ctrl && !m.command, "Ctrl"),
        (m.alt, "Option"),
        (m.shift, "Shift"),
    ] {
        if on {
            names.push(name);
        }
    }
    names.join("+")
}

fn key_name(m: egui::Modifiers, key: egui::Key) -> String {
    if m.is_none() {
        key.name().to_string()
    } else {
        format!("{}+{}", modifier_names(m), key.name())
    }
}

/// One control's event. Values of text fields are never written.
fn widget_event(e: &egui::output::OutputEvent, editing: &mut Option<String>) {
    use egui::Role as R;
    use egui::output::OutputEvent as E;
    let info = e.widget_info();
    let label = info.label.as_deref().unwrap_or("");
    let text_field = info.current_text_value.is_some()
        || matches!(
            info.role,
            R::TextInput | R::MultilineTextInput | R::PasswordInput | R::SearchInput
        );
    let role = egui::role_description(info.role);
    match e {
        E::Clicked(_) | E::DoubleClicked(_) | E::TripleClicked(_) => {
            let how = match e {
                E::DoubleClicked(_) => "double-clicked",
                E::TripleClicked(_) => "triple-clicked",
                _ => "clicked",
            };
            let state = info.selected.map_or(String::new(), |s| {
                format!(" (now {})", if s { "on" } else { "off" })
            });
            log::debug!("{how} {role} {label:?}{state}");
        }
        E::ValueChanged(_) if text_field => {
            // Once per field, not per letter, and never what was typed.
            if editing.as_deref() != Some(label) {
                log::debug!("typing in text field {label:?}");
                *editing = Some(label.to_string());
            }
        }
        E::ValueChanged(_) => {
            let value = info.value.map_or(String::new(), |v| format!(" to {v}"));
            log::debug!("changed {role} {label:?}{value}");
        }
        E::FocusGained(_) if !text_field => *editing = None,
        _ => {}
    }
}

/// The Logs part of the Settings menu: a dot on how much is written.
pub fn menu(app: &mut App, ui: &mut egui::Ui) {
    use crate::menus;
    let what = crate::i18n::trf(
        "What the app writes down as it works, kept {} days, to find and fix problems later",
        &[&KEEP_DAYS],
    );
    menus::sub(ui, "Logs", |ui| {
        for d in Detail::ALL {
            let r = menus::radio(ui, app.settings.prefs.logs == d, tr(d.name())).on_hover_text(
                tr(match d {
                    Detail::Off => "Write nothing",
                    Detail::Normal => "Problems and each main step",
                    Detail::Everything => {
                        "Also each click, key, setting and agent call (never text typed into fields)"
                    }
                }),
            );
            if theme::in_row(r, "Logs", d.name()).clicked() {
                app.settings.prefs.logs = d;
                set_detail(d);
                app.settings.mark_prefs();
            }
        }
        menus::separator(ui);
        if menus::item(ui, "Show log files")
            .on_hover_text(tr("The log folder, in Finder"))
            .clicked()
        {
            reveal(app);
        }
    })
    .on_hover_text(what);
}

/// Show the log folder in Finder.
pub fn reveal(app: &mut App) {
    let Some(dir) = dir() else {
        app.message = Some((tr("This Mac has no folder for log files").into(), true));
        return;
    };
    let _ = std::fs::create_dir_all(&dir);
    if let Err(e) = crate::external::open_folder(&dir) {
        app.message = Some((e, true));
    }
}

/// The log files there are, newest first.
pub fn files(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| is_log_file(n))
        .collect();
    // Newest day first; the app's file before the server's on the same day.
    names.sort_by(|a, b| b[4..].cmp(&a[4..]).then(a.cmp(b)));
    names
}

/// How much of the end of a log file [`recent_problems`] reads at most.
const TAIL_BYTES: u64 = 512 * 1024;

/// Longest line [`recent_problems`] gives; longer ones are cut.
const TAIL_LINE: usize = 600;

/// Today's app log and its last `n` warning and error lines, read from
/// its end only (for the problem report). No path on a Mac without a log
/// folder; no lines when the file is not there.
pub fn recent_problems(n: usize) -> (Option<PathBuf>, Vec<String>) {
    let Some(dir) = dir() else {
        return (None, Vec::new());
    };
    let path = dir.join(file_name(Kind::App, &day_of(SystemTime::now())));
    let lines = problem_lines(&path, n);
    (Some(path), lines)
}

/// The last `n` WARN and ERROR lines of the end of the file at `path`.
fn problem_lines(path: &Path, n: usize) -> Vec<String> {
    use std::io::{Read, Seek, SeekFrom};
    let Ok(mut f) = File::open(path) else {
        return Vec::new();
    };
    let len = f.metadata().map_or(0, |m| m.len());
    let start = len.saturating_sub(TAIL_BYTES);
    let mut bytes = Vec::new();
    if f.seek(SeekFrom::Start(start)).is_err() || f.read_to_end(&mut bytes).is_err() {
        return Vec::new();
    }
    let text = String::from_utf8_lossy(&bytes);
    let mut lines: Vec<&str> = text.lines().collect();
    // Begun part way through the file: its first line is cut.
    if start > 0 && !lines.is_empty() {
        lines.remove(0);
    }
    let wanted: Vec<String> = lines
        .into_iter()
        .filter(|l| matches!(l.split_whitespace().nth(1), Some(r"WARN" | r"ERROR")))
        .map(|l| {
            let mut l = l.to_string();
            if l.len() > TAIL_LINE {
                let mut end = TAIL_LINE;
                while !l.is_char_boundary(end) {
                    end -= 1;
                }
                l.truncate(end);
                l.push_str(" …");
            }
            l
        })
        .collect();
    wanted[wanted.len().saturating_sub(n)..].to_vec()
}

/// The last `lines` lines of a log file (today's app log by default) that
/// contain `contains`, for the agent's `read_log`.
pub fn read(
    dir: &Path,
    file: Option<&str>,
    lines: usize,
    contains: Option<&str>,
) -> Result<serde_json::Value, String> {
    let all = files(dir);
    let name = match file {
        Some(f) if is_log_file(f) => f.to_string(),
        Some(f) => return Err(format!("{f:?} is not a log file; files lists them")),
        None => file_name(Kind::App, &day_of(SystemTime::now())),
    };
    let text = std::fs::read_to_string(dir.join(&name)).unwrap_or_default();
    let matching: Vec<&str> = text
        .lines()
        .filter(|l| contains.is_none_or(|c| l.contains(c)))
        .collect();
    let shown = &matching[matching.len().saturating_sub(lines)..];
    Ok(serde_json::json!({
        "folder": dir,
        "file": name,
        "matching_lines": matching.len(),
        "lines": shown,
        "files": all,
        "detail": detail().name(),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_logs_move_over_once() {
        if !cfg!(target_os = "macos") {
            return;
        }
        let root = std::env::temp_dir().join(format!("offgrid-logs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let old = root.join(OLD_FOLDER);
        let new = root.join("OffGrid Slicer");
        std::fs::create_dir_all(&old).unwrap();
        std::fs::write(old.join("app-2026-12-08.log"), "old").unwrap();
        assert!(carry_over_old(&new).unwrap().starts_with("moved"));
        assert_eq!(
            std::fs::read_to_string(new.join("app-2026-12-08.log")).unwrap(),
            "old"
        );
        assert!(!old.exists());
        // With the new folder there, a later old one is left alone.
        std::fs::create_dir_all(&old).unwrap();
        assert_eq!(carry_over_old(&new), None);
        assert!(old.exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn only_the_apps_dated_log_files_count() {
        assert!(is_log_file("app-2026-12-06.log"));
        assert!(is_log_file("mcp-2026-12-06.log"));
        assert!(!is_log_file("app-2026-12-6.log"));
        assert!(!is_log_file("notes-2026-12-06.log"));
        assert!(!is_log_file("app-2026-12-06.txt"));
        assert_eq!(file_name(Kind::Mcp, "2026-12-06"), "mcp-2026-12-06.log");
    }

    #[test]
    fn files_older_than_thirty_days_are_removed_and_nothing_else() {
        let dir = std::env::temp_dir().join(format!("rs-logs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for n in ["app-2026-10-01.log", "app-2026-12-01.log", "mine.log"] {
            std::fs::write(dir.join(n), "x\n").unwrap();
        }
        let now = SystemTime::now();
        let old = now - Duration::from_secs((KEEP_DAYS + 1) * 86_400);
        for n in ["app-2026-10-01.log", "mine.log"] {
            File::options()
                .write(true)
                .open(dir.join(n))
                .unwrap()
                .set_modified(old)
                .unwrap();
        }
        assert_eq!(prune(&dir, now), 1);
        assert!(!dir.join("app-2026-10-01.log").exists());
        assert!(dir.join("app-2026-12-01.log").exists());
        assert!(dir.join("mine.log").exists(), "someone else's file stays");
        assert_eq!(files(&dir), vec!["app-2026-12-01.log"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_app_says_more_than_its_libraries() {
        use log::Level::*;
        assert!(wanted(Detail::Everything, "offgrid_slicer::jobs", Trace));
        assert!(wanted(Detail::Everything, "rs_printer::sdcp", Debug));
        assert!(!wanted(Detail::Everything, "wgpu_core::device", Debug));
        assert!(wanted(Detail::Normal, "offgrid_slicer::jobs", Info));
        assert!(!wanted(Detail::Normal, "offgrid_slicer::logs", Debug));
        assert!(wanted(Detail::Normal, "wgpu_core::device", Warn));
        assert!(!wanted(Detail::Off, "offgrid_slicer::crash", Error));
    }

    #[test]
    fn long_messages_are_cut_at_a_character() {
        let mut s = "é".repeat(MAX_MESSAGE);
        cut(&mut s);
        assert!(s.len() < MAX_MESSAGE + 60);
        assert!(
            s.ends_with(&format!("; {} bytes in all)", MAX_MESSAGE * 2)),
            "{s}"
        );
    }

    #[test]
    fn the_last_warnings_and_errors_are_found() {
        let dir = std::env::temp_dir().join(format!("rs-logs-problems-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("app-2026-12-01.log");
        let long = "x".repeat(2 * TAIL_LINE);
        std::fs::write(
            &path,
            format!(
                "t1 INFO  [main] a: fine\nt2 WARN  [main] a: one\nt3 ERROR [main] a: two\n\
                 t4 DEBUG [main] a: WARN in words\nt5 ERROR [main] a: {long}\n"
            ),
        )
        .unwrap();
        let got = problem_lines(&path, 2);
        assert_eq!(got.len(), 2, "{got:?}");
        assert_eq!(got[0], "t3 ERROR [main] a: two");
        assert!(got[1].ends_with(" …") && got[1].len() < TAIL_LINE + 8);
        assert!(problem_lines(&dir.join("none.log"), 5).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn reading_gives_the_last_matching_lines() {
        let dir = std::env::temp_dir().join(format!("rs-logs-read-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("app-2026-12-01.log"), "a 1\nb 2\na 3\na 4\n").unwrap();
        let r = read(&dir, Some("app-2026-12-01.log"), 2, Some("a ")).unwrap();
        assert_eq!(r["matching_lines"], 3);
        assert_eq!(r["lines"], serde_json::json!(["a 3", "a 4"]));
        assert!(read(&dir, Some("../secret"), 2, None).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
