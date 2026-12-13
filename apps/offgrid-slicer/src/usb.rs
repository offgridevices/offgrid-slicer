//! Export straight to a USB drive: plugged-in drives are listed under the
//! export button, the print file is written to the drive's top folder, and
//! the drive can be ejected from here, ready to carry to the printer.
//! macOS: drives under `/Volumes`, asked about and ejected with `diskutil`.
//! Windows: removable drive letters, ejected the way File Explorer does.
//!
//! A Mango Drive (a USB drive that also joins the printer to Wi-Fi) is
//! recognised by its `.mango_drive` file: its Wi-Fi state is shown, and its
//! Wi-Fi network is set by writing `wifi.txt` (the network's name, then its
//! password) to the drive.

use crate::i18n::tr;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::{Duration, Instant};

use eframe::egui;
use serde::Deserialize;

use crate::app::App;
use crate::theme;
use crate::ui_kit::{Button, Text, TextField};

/// Where macOS mounts drives.
#[cfg(not(windows))]
const VOLUMES: &str = "/Volumes";
/// The disk tool, by absolute path so nothing on PATH can stand in.
#[cfg(not(windows))]
const DISKUTIL: &str = "/usr/sbin/diskutil";
/// How often the drives are looked for.
const EVERY: Duration = Duration::from_secs(1);

#[derive(Default)]
pub struct Usb {
    /// Mounted drives that can be ejected, by name.
    pub drives: Vec<(String, PathBuf)>,
    /// What each mounted folder was found to be (ejectable or not), so
    /// the disk tool is asked once per drive.
    known: HashMap<PathBuf, bool>,
    /// Folders the disk tool is being asked about, in the background:
    /// it takes a tenth of a second or more per drive, too long to wait
    /// for while drawing.
    asking: HashMap<PathBuf, Receiver<bool>>,
    last_look: Option<Instant>,
    /// The drive last written to, offered for ejecting.
    pub written: Option<(String, PathBuf)>,
    ejecting: Option<(String, Receiver<Result<(), String>>)>,
    /// Mango Drives among `drives`, by folder.
    pub mango: HashMap<PathBuf, MangoDrive>,
    /// The Wi-Fi form for a Mango Drive, while open.
    pub wifi: Option<WifiForm>,
    /// Drives are looked for here instead of `/Volumes`, all taken as
    /// drives one can unplug.
    #[cfg(test)]
    pub volumes: Option<PathBuf>,
}

/// What a Mango Drive says about itself (its `.mango_drive` file).
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct MangoDrive {
    pub version: String,
    #[serde(rename = "wifiConnected")]
    pub wifi_connected: bool,
    #[serde(rename = "wifiSSID")]
    pub wifi_ssid: String,
    #[serde(rename = "wifiIP")]
    pub wifi_ip: String,
}

/// The file that marks a Mango Drive.
const MANGO_FILE: &str = ".mango_drive";
/// The file a Mango Drive takes its Wi-Fi network from.
const MANGO_WIFI: &str = "wifi.txt";
/// Largest marker file read.
const MANGO_MAX: u64 = 64 * 1024;

/// The Mango Drive at `dir`, if it is one; an unreadable marker still
/// makes it one, with nothing known about its Wi-Fi.
pub fn mango_drive(dir: &Path) -> Option<MangoDrive> {
    let path = dir.join(MANGO_FILE);
    let meta = std::fs::metadata(&path).ok()?;
    if !meta.is_file() {
        return None;
    }
    if meta.len() > MANGO_MAX {
        return Some(MangoDrive::default());
    }
    let text = std::fs::read(&path).unwrap_or_default();
    Some(serde_json::from_slice(&text).unwrap_or_default())
}

/// The Wi-Fi network to give a Mango Drive.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WifiForm {
    pub drive: String,
    pub dir: PathBuf,
    pub network: String,
    pub password: String,
}

/// The contents of `wifi.txt`: the network's name, then its password.
fn wifi_file(network: &str, password: &str) -> String {
    format!("{}\n{password}", network.trim())
}

/// From `diskutil info -plist`: a drive one can unplug (USB stick, card),
/// not a disk image.
#[cfg(any(not(windows), test))]
pub fn is_ejectable(plist: &str) -> bool {
    let value = |key: &str| {
        let at = plist.find(&format!("<key>{key}</key>"))?;
        let rest = plist[at..].split_once("</key>")?.1.trim_start();
        Some(rest.split_once('>')?.0.to_owned() + ">")
    };
    let string = |key: &str| {
        let at = plist.find(&format!("<key>{key}</key>"))?;
        let rest = plist[at..].split_once("<string>")?.1;
        Some(rest.split_once("</string>")?.0.to_owned())
    };
    value("Ejectable").as_deref() == Some("<true/>")
        && value("WritableVolume").as_deref() != Some("<false/>")
        && string("BusProtocol").as_deref() != Some("Disk Image")
}

/// Ask the disk tool about `path` on a thread of its own: the answer
/// comes on the receiver.
#[cfg(not(windows))]
fn probe_later(path: &Path) -> Receiver<bool> {
    let (tx, rx) = channel();
    let path = path.to_path_buf();
    std::thread::spawn(move || {
        let _ = tx.send(probe(&path));
    });
    rx
}

/// An answer that is there already.
#[cfg(test)]
fn answered(yes: bool) -> Receiver<bool> {
    let (tx, rx) = channel();
    let _ = tx.send(yes);
    rx
}

#[cfg(not(windows))]
fn probe(path: &Path) -> bool {
    std::process::Command::new(DISKUTIL)
        .arg("info")
        .arg("-plist")
        .arg(path)
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()
        .filter(|o| o.status.success())
        .is_some_and(|o| is_ejectable(&String::from_utf8_lossy(&o.stdout)))
}

impl Usb {
    /// Look in `dir` (at most once a second, unless `force`) for drives,
    /// asking `ejectable` about each folder not seen before; a folder is
    /// a drive once its answer has come (a later look takes it). The
    /// start-up disk is a link there and is skipped.
    #[cfg(any(not(windows), test))]
    pub fn look(&mut self, dir: &Path, ejectable: impl Fn(&Path) -> Receiver<bool>, force: bool) {
        if !self.due(force) {
            return;
        }
        let mut found = Vec::new();
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            let is_dir = e.file_type().is_ok_and(|t| t.is_dir());
            if name.starts_with('.') || !is_dir {
                continue;
            }
            found.push((name, e.path()));
        }
        self.settle(found, ejectable);
    }

    /// Windows: the removable drive letters (all of them can be unplugged).
    #[cfg(windows)]
    fn look_at_drives(&mut self, force: bool) {
        if self.due(force) {
            self.settle(rs_windows::removable_drives(), |_| {
                let (tx, rx) = channel();
                let _ = tx.send(true);
                rx
            });
        }
    }

    /// Time for another look (at most once a second, unless `force`).
    fn due(&mut self, force: bool) -> bool {
        if !force && self.last_look.is_some_and(|t| t.elapsed() < EVERY) {
            return false;
        }
        self.last_look = Some(Instant::now());
        true
    }

    /// Keep the `found` drives one can unplug, asking `ejectable` about
    /// each not seen before.
    fn settle(
        &mut self,
        mut found: Vec<(String, PathBuf)>,
        ejectable: impl Fn(&Path) -> Receiver<bool>,
    ) {
        let mounted = |p: &PathBuf| found.iter().any(|f| &f.1 == p);
        self.known.retain(|p, _| mounted(p));
        self.asking.retain(|p, _| mounted(p));
        for (_, p) in &found {
            if !self.known.contains_key(p) && !self.asking.contains_key(p) {
                self.asking.insert(p.clone(), ejectable(p));
            }
        }
        // The answers that have come; a question that can no longer be
        // answered counts as no.
        let known = &mut self.known;
        self.asking.retain(|p, rx| match rx.try_recv() {
            Ok(yes) => {
                known.insert(p.clone(), yes);
                false
            }
            Err(TryRecvError::Empty) => true,
            Err(TryRecvError::Disconnected) => {
                known.insert(p.clone(), false);
                false
            }
        });
        found.retain(|(_, p)| self.known.get(p) == Some(&true));
        found.sort();
        self.mango = found
            .iter()
            .filter_map(|(_, p)| Some((p.clone(), mango_drive(p)?)))
            .collect();
        self.drives = found;
        if let Some((_, p)) = &self.written
            && !self.drives.iter().any(|d| &d.1 == p)
        {
            self.written = None;
        }
    }
}

/// Write the sliced plate to the top folder of drive `dir`.
pub fn save_to(app: &mut App, name: &str, dir: &Path) {
    let path = crate::batch::free_path(dir, &crate::panels::print_name(app));
    crate::panels::write_slices(app, &path);
    if app.last_export.as_deref() == Some(path.as_path()) {
        app.usb.written = Some((name.to_owned(), dir.to_path_buf()));
        app.message = Some((
            crate::i18n::trf(
                "Saved {} to {}",
                &[
                    &path
                        .file_name()
                        .map_or_else(String::new, |n| n.to_string_lossy().into_owned()),
                    &name,
                ],
            ),
            false,
        ));
    }
}

#[cfg(windows)]
fn eject(app: &mut App, name: String, dir: PathBuf) {
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let _ = tx.send(eject_windows(&dir));
    });
    app.usb.ejecting = Some((name, rx));
    app.usb.written = None;
}

/// Eject a drive as File Explorer's Eject does, then wait for it to go.
#[cfg(windows)]
fn eject_windows(root: &Path) -> Result<(), String> {
    // Only a drive letter goes into the command, never a name.
    let letter = root
        .to_str()
        .and_then(|r| r.chars().next())
        .filter(char::is_ascii_alphabetic)
        .ok_or_else(|| format!("not a drive: {}", root.display()))?;
    let script = format!(
        "(New-Object -ComObject Shell.Application).Namespace(17).ParseName('{letter}:').InvokeVerb('Eject')"
    );
    std::process::Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", &script])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map_err(|e| e.to_string())?;
    let until = Instant::now() + Duration::from_secs(5);
    while Instant::now() < until {
        if !root.exists() {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    Err(crate::i18n::tr("it is in use; close what is using it and try again").to_string())
}

#[cfg(not(windows))]
fn eject(app: &mut App, name: String, dir: PathBuf) {
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let r = std::process::Command::new(DISKUTIL)
            .arg("eject")
            .arg(&dir)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
        let _ = tx.send(match r {
            Ok(s) if s.success() => Ok(()),
            Ok(_) => Err(
                crate::i18n::tr("it is in use; close what is using it and try again").to_string(),
            ),
            Err(e) => Err(e.to_string()),
        });
    });
    app.usb.ejecting = Some((name, rx));
    app.usb.written = None;
}

/// Look for drives: in `/Volumes` (Windows: the drive letters), or where a
/// test says.
fn look_now(app: &mut App, force: bool) {
    #[cfg(test)]
    if let Some(dir) = app.usb.volumes.clone() {
        app.usb.look(&dir, |_| answered(true), force);
        return;
    }
    #[cfg(windows)]
    app.usb.look_at_drives(force);
    #[cfg(not(windows))]
    app.usb.look(Path::new(VOLUMES), probe_later, force);
}

/// Write the Wi-Fi form's network to its Mango Drive.
fn save_wifi(app: &mut App) {
    let Some(f) = app.usb.wifi.take() else { return };
    let r = crate::settings_ui::write_atomic(
        &f.dir.join(MANGO_WIFI),
        wifi_file(&f.network, &f.password).as_bytes(),
    );
    app.message = Some(match r {
        Ok(()) => (
            crate::i18n::trf(
                "Saved the Wi-Fi network to {}: eject it and plug it into the printer",
                &[&f.drive],
            ),
            false,
        ),
        Err(e) => (
            crate::i18n::trf(
                "Could not save the Wi-Fi network to {}: {}",
                &[&f.drive, &e],
            ),
            true,
        ),
    });
    if app.message.as_ref().is_some_and(|m| !m.1) {
        app.usb.written = Some((f.drive, f.dir));
    }
}

/// The Mango Drive Wi-Fi window, while open.
pub fn wifi_window(app: &mut App, ctx: &egui::Context) {
    let Some(f) = &mut app.usb.wifi else { return };
    let mut open = true;
    let (mut save, mut cancel) = (false, false);
    egui::Window::new(crate::i18n::trf("Wi-Fi for {}", &[&f.drive]))
        .default_pos(crate::layout::WINDOW_POS)
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .show(ctx, |ui| {
            ui.label(Text::muted(tr(
                "The Mango Drive joins the printer to this Wi-Fi network once it is \
                     plugged into the printer.",
            )));
            theme::form(egui::Grid::new("mango wifi")).show(ui, |ui| {
                ui.label(Text::muted(tr("Network name")));
                TextField::new(&mut f.network)
                    .width(200.0)
                    .show(ui)
                    .accessible_name(tr("Wi-Fi network name"));
                ui.end_row();
                ui.label(Text::muted(tr("Password")));
                TextField::new(&mut f.password)
                    .password()
                    .width(200.0)
                    .show(ui)
                    .accessible_name(tr("Wi-Fi password"));
                ui.end_row();
            });
            ui.label(Text::help(tr(
                "Written to the drive only, in wifi.txt; this app does not keep it.",
            )));
            ui.horizontal(|ui| {
                cancel = Button::new("Cancel").show(ui).clicked();
                save = Button::new("Save to the drive")
                    .enabled(!f.network.trim().is_empty())
                    .show(ui)
                    .clicked();
            });
        });
    if save {
        save_wifi(app);
    } else if cancel || !open {
        app.usb.wifi = None;
    }
}

/// A Mango Drive's Wi-Fi state, and its Wi-Fi button.
fn mango_row(app: &mut App, ui: &mut egui::Ui, name: &str, dir: &Path) {
    let Some(m) = app.usb.mango.get(dir) else {
        return;
    };
    let wifi = if m.wifi_connected {
        crate::i18n::trf("Wi-Fi: {} ({})", &[&m.wifi_ssid, &m.wifi_ip])
    } else {
        tr("Wi-Fi: not connected").to_string()
    };
    let what = if m.version.is_empty() {
        tr("Mango Drive").to_string()
    } else {
        crate::i18n::trf("Mango Drive {}", &[&m.version])
    };
    ui.label(Text::help(format!("{what} · {wifi}")));
    let text = if m.wifi_connected {
        crate::i18n::trf("Change the Wi-Fi of {}…", &[&name])
    } else {
        crate::i18n::trf("Set up the Wi-Fi of {}…", &[&name])
    };
    if Button::words(text).show(ui).clicked() {
        app.usb.wifi = Some(WifiForm {
            drive: name.to_string(),
            dir: dir.to_path_buf(),
            network: m.wifi_ssid.clone(),
            password: String::new(),
        });
    }
}

/// "Save to <drive>" buttons and "Eject", under the export buttons.
pub fn row(app: &mut App, ui: &mut egui::Ui, fresh: bool) {
    look_now(app, false);
    ui.ctx().request_repaint_after(EVERY);
    if let Some((name, rx)) = &app.usb.ejecting
        && let Ok(r) = rx.try_recv()
    {
        app.message = Some(match r {
            Ok(()) => (crate::i18n::trf("{} can be unplugged now", &[&name]), false),
            Err(e) => (
                crate::i18n::trf("Could not eject {}: {}", &[&name, &e]),
                true,
            ),
        });
        app.usb.ejecting = None;
        look_now(app, true);
    }
    let drives = app.usb.drives.clone();
    for (name, dir) in drives {
        if Button::words(crate::i18n::trf("Save to {}", &[&name]))
            .enabled(fresh)
            .show(ui)
            .on_hover_text(crate::i18n::trf(
                "Write the print file to {}",
                &[&dir.display()],
            ))
            .clicked()
        {
            save_to(app, &name, &dir);
        }
        mango_row(app, ui, &name, &dir);
    }
    if let Some((name, dir)) = app.usb.written.clone()
        && Button::words(crate::i18n::trf("Eject {}", &[&name]))
            .show(ui)
            .on_hover_text(tr("Make the drive safe to unplug"))
            .clicked()
    {
        eject(app, name, dir);
    }
    if let Some((name, _)) = &app.usb.ejecting {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label(Text::muted(crate::i18n::trf("Ejecting {}…", &[&name])));
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const STICK: &str = "<dict>\n\t<key>BusProtocol</key>\n\t<string>USB</string>\n\
        \t<key>Ejectable</key>\n\t<true/>\n\t<key>WritableVolume</key>\n\t<true/>\n</dict>";

    #[test]
    fn only_drives_one_can_unplug_and_write_to() {
        assert!(is_ejectable(STICK));
        assert!(!is_ejectable(&STICK.replace(
            "<true/>\n\t<key>Writable",
            "<false/>\n\t<key>Writable"
        )));
        assert!(!is_ejectable(&STICK.replace("USB", "Disk Image")));
        assert!(!is_ejectable(&STICK.replace(
            "<key>WritableVolume</key>\n\t<true/>",
            "<key>WritableVolume</key>\n\t<false/>"
        )));
        assert!(!is_ejectable(""));
    }

    #[test]
    fn mango_drives_say_their_wifi_and_take_a_network() {
        let dir = std::env::temp_dir().join(format!("rs-mango-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(mango_drive(&dir), None, "a plain drive");
        std::fs::write(
            dir.join(MANGO_FILE),
            r#"{"version":"1.2","wifiConnected":true,"wifiSSID":"Shop","wifiIP":"10.0.0.7","extra":1}"#,
        )
        .unwrap();
        let m = mango_drive(&dir).unwrap();
        assert_eq!(
            (
                m.version.as_str(),
                m.wifi_connected,
                m.wifi_ssid.as_str(),
                m.wifi_ip.as_str()
            ),
            ("1.2", true, "Shop", "10.0.0.7")
        );
        std::fs::write(dir.join(MANGO_FILE), b"not json").unwrap();
        assert_eq!(mango_drive(&dir), Some(MangoDrive::default()), "still one");
        assert_eq!(wifi_file(" Shop 5G ", "p a\\ss"), "Shop 5G\np a\\ss");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn drives_are_found_and_forgotten() {
        let dir = std::env::temp_dir().join(format!("rs-volumes-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("STICK")).unwrap();
        std::fs::create_dir_all(dir.join("Internal")).unwrap();
        std::fs::create_dir_all(dir.join(".hidden")).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink("/", dir.join("Macintosh HD")).unwrap();
        let asked = std::cell::Cell::new(0);
        let ejectable = |p: &Path| {
            asked.set(asked.get() + 1);
            answered(p.ends_with("STICK"))
        };
        let mut u = Usb::default();
        u.look(&dir, ejectable, true);
        assert_eq!(u.drives, [("STICK".to_string(), dir.join("STICK"))]);
        assert_eq!(asked.get(), 2, "the two folders, once each");
        u.look(&dir, ejectable, true);
        assert_eq!(asked.get(), 2, "not asked again");
        u.written = Some(("STICK".into(), dir.join("STICK")));
        std::fs::remove_dir_all(dir.join("STICK")).unwrap();
        u.look(&dir, ejectable, true);
        assert!(u.drives.is_empty() && u.written.is_none());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The disk tool is slow: looking never waits for its answer. A
    /// folder is a drive once the answer has come, at a later look, and
    /// is asked about once meanwhile.
    #[test]
    fn looking_never_waits_for_the_disk_tool() {
        let dir = std::env::temp_dir().join(format!("rs-volumes-wait-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("STICK")).unwrap();
        let (tx, rx) = channel();
        let pending = std::cell::RefCell::new(Some(rx));
        let asked = std::cell::Cell::new(0);
        let ejectable = |_: &Path| {
            asked.set(asked.get() + 1);
            pending
                .borrow_mut()
                .take()
                .unwrap_or_else(|| answered(false))
        };
        let mut u = Usb::default();
        let t = Instant::now();
        u.look(&dir, ejectable, true);
        assert!(
            t.elapsed() < Duration::from_millis(50),
            "waited for an answer"
        );
        assert!(u.drives.is_empty(), "a drive before its answer");
        u.look(&dir, ejectable, true);
        assert!(u.drives.is_empty(), "still no answer");
        tx.send(true).unwrap();
        u.look(&dir, ejectable, true);
        assert_eq!(u.drives, [("STICK".to_string(), dir.join("STICK"))]);
        assert_eq!(asked.get(), 1, "asked once");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
