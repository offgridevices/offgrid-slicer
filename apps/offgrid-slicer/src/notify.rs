//! "Tell me when a print finishes": when the connected printer's print
//! ends (finished, stopped or otherwise) or the printer reports an error,
//! the app says so in its status line and, if allowed, as a desktop
//! notification and a Pushover message to the user's phone.

use eframe::egui;
use rs_printer::{PrintState, PrinterStatus};
use serde::{Deserialize, Serialize};

use crate::app::App;
use crate::i18n::{tr, trf};
use crate::jobs::{Job, take_done};
use crate::theme;
use crate::ui_kit::tokens::color;
use crate::ui_kit::{Button, Checkbox, Text, TextField};

/// Pushover's message address.
const PUSHOVER_URL: &str = "https://api.pushover.net/1/messages.json";
/// The system's curl, by absolute path so nothing on PATH stands in
/// (Windows 10 and 11 have it in System32).
fn curl() -> std::path::PathBuf {
    if cfg!(windows) {
        rs_core::profiles::env_dir("SystemRoot")
            .unwrap_or_else(|| r"C:\Windows".into())
            .join(r"System32\curl.exe")
    } else {
        "/usr/bin/curl".into()
    }
}

/// Pushover messages to the user's phone (keys from pushover.net).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Pushover {
    pub enabled: bool,
    pub user_key: String,
    pub api_token: String,
}

impl Pushover {
    fn ready(&self) -> bool {
        !self.user_key.trim().is_empty() && !self.api_token.trim().is_empty()
    }
}

/// The last Pushover test: sending, and what came of it.
#[derive(Default)]
pub struct NotifyUi {
    test: Option<Job<Result<(), String>>>,
    pub status: Option<(String, bool)>,
}

/// curl's settings for one message, given on its standard input so the
/// keys do not show in the list of running programs. Each value is quoted
/// as curl's settings files quote, on one line.
fn curl_settings(p: &Pushover, message: &str) -> String {
    let q = |s: &str| {
        let one_line: String = s
            .chars()
            .map(|c| if c.is_control() { ' ' } else { c })
            .collect();
        format!(
            "\"{}\"",
            one_line.replace('\\', "\\\\").replace('"', "\\\"")
        )
    };
    [
        ("token", p.api_token.as_str()),
        ("user", p.user_key.as_str()),
        ("title", "OffGrid Slicer"),
        ("message", message),
    ]
    .iter()
    .map(|(k, v)| format!("form-string = {}\n", q(&format!("{k}={}", v.trim()))))
    .collect()
}

/// Send `message` with Pushover (waits for the answer: run it off the
/// app's thread).
fn push(p: &Pushover, message: &str) -> Result<(), String> {
    if cfg!(test) {
        return Ok(());
    }
    use std::io::Write;
    let mut child = std::process::Command::new(curl())
        .args([
            "--silent",
            "--show-error",
            "--fail-with-body",
            "--max-time",
            "20",
        ])
        .args(["--proto", "=https", "--config", "-", PUSHOVER_URL])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| trf("Could not run curl: {}", &[&e]))?;
    if let Some(mut input) = child.stdin.take() {
        input
            .write_all(curl_settings(p, message).as_bytes())
            .map_err(|e| e.to_string())?;
    }
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(())
    } else {
        let said = String::from_utf8_lossy(if out.stdout.is_empty() {
            &out.stderr
        } else {
            &out.stdout
        });
        Err(trf("Pushover refused the message: {}", &[&said.trim()]))
    }
}

/// Send `message` in the background, if Pushover is on; failures are
/// only noted in the status line.
fn push_later(app: &App, message: &str) {
    let p = app.settings.prefs.pushover.clone();
    if !(p.enabled && p.ready()) {
        return;
    }
    let message = message.to_string();
    std::thread::spawn(move || {
        if let Err(e) = push(&p, &message) {
            log::warn!("could not send the Pushover message: {e}");
        }
    });
}

/// What to say when the print `prev` showed has ended in `now`; None while
/// it goes on, or when there was none.
pub fn ended(prev: Option<&PrinterStatus>, now: &PrinterStatus) -> Option<String> {
    let prev = prev.filter(|p| p.is_printing())?;
    if now.is_printing() {
        return None;
    }
    let file = prev
        .print
        .as_ref()
        .and_then(|p| p.filename.clone())
        .unwrap_or_else(|| tr("The print").to_string());
    let state = now.print.as_ref().and_then(|p| p.state);
    Some(match state {
        Some(PrintState::Complete) => trf("{} has finished printing", &[&file]),
        Some(PrintState::Stopped) => trf("{} was stopped", &[&file]),
        _ => trf("{} is no longer printing", &[&file]),
    })
}

/// AppleScript showing its two arguments as a notification's title and
/// text. The text is passed as arguments, never put into the script.
const SCRIPT: [&str; 3] = [
    r"on run argv",
    r"display notification (item 2 of argv) with title (item 1 of argv)",
    r"end run",
];

/// Show a desktop notification (macOS; not yet on Windows, where the
/// status line and Pushover still tell), without waiting for it.
fn desktop(title: &str, text: &str) {
    if cfg!(test) || !cfg!(target_os = "macos") {
        return;
    }
    let mut c = std::process::Command::new("/usr/bin/osascript");
    for line in SCRIPT {
        c.arg("-e").arg(line);
    }
    c.arg(title)
        .arg(text)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    if let Ok(mut child) = c.spawn() {
        // Reap it in the background so it leaves no zombie.
        std::thread::spawn(move || child.wait());
    }
}

/// Each frame: tell about a print that ended, and take the test's answer.
pub fn frame(app: &mut App) {
    if let Some(r) = take_done(&mut app.notify.test) {
        app.notify.status = Some(match r {
            Ok(()) => (tr("Sent a test message to Pushover").to_string(), false),
            Err(e) => (e, true),
        });
    }
    let Some((text, failed)) = app.printer_ui.ended.take() else {
        return;
    };
    if app.settings.prefs.notify_print_done {
        desktop("OffGrid Slicer", &text);
        push_later(app, &text);
    }
    app.message = Some((text, failed));
}

/// Send a test message with the keys entered.
fn test(app: &mut App) {
    if app.notify.test.is_some() {
        return;
    }
    let p = app.settings.prefs.pushover.clone();
    app.notify.status = None;
    app.notify.test = Some(Job::spawn("Sending a test message", &app.ctx, move |_| {
        push(&p, tr("Test message from OffGrid Slicer"))
    }));
}

/// The Notifications section of the 3D Printer tab.
pub fn setting(app: &mut App, ui: &mut egui::Ui) {
    theme::section(ui, "Notifications", |ui| section_body(app, ui));
}

fn section_body(app: &mut App, ui: &mut egui::Ui) {
    if Checkbox::new(
        &mut app.settings.prefs.notify_print_done,
        "Notify me when a print finishes",
    )
    .show(ui)
    .on_hover_text(tr(
        "Shows a desktop notification when the connected printer's print ends",
    ))
    .changed()
    {
        app.settings.mark_prefs();
    }
    let mut changed = false;
    let busy = app.notify.test.is_some();
    let p = &mut app.settings.prefs.pushover;
    changed |= Checkbox::new(&mut p.enabled, "Also send to my phone with Pushover")
        .show(ui)
        .on_hover_text(tr(
            "Sends the same message to the Pushover app; the keys come from pushover.net",
        ))
        .changed();
    let mut send_test = false;
    if p.enabled {
        for (label, value) in [
            ("Pushover user key", &mut p.user_key),
            ("Pushover API token", &mut p.api_token),
        ] {
            ui.horizontal(|ui| {
                ui.label(tr(label));
                changed |= TextField::new(value)
                    .password()
                    .width(200.0)
                    .show(ui)
                    .accessible_name(tr(label))
                    .changed();
            });
        }
        ui.label(Text::help(tr(
            "Kept in this app's settings file on this Mac.",
        )));
        send_test = Button::new("Send a test message")
            .enabled(p.ready() && !busy)
            .show(ui)
            .clicked();
    }
    if busy {
        ui.spinner();
    }
    if let Some((text, failed)) = &app.notify.status {
        let colour = if *failed { color::error() } else { color::ok() };
        ui.label(Text::tinted(text, colour));
    }
    if changed {
        app.settings.mark_prefs();
    }
    if send_test {
        test(app);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn status(machine: i64, print: i64) -> PrinterStatus {
        PrinterStatus::parse(&json!({
            "CurrentStatus": [machine],
            "PrintInfo": {"Status": print, "Filename": "bracket.goo"}
        }))
    }

    #[test]
    fn pushover_keys_go_to_curl_quoted_on_its_input() {
        let p = Pushover {
            enabled: true,
            user_key: " u\"1\\ ".into(),
            api_token: "t2".into(),
        };
        let s = curl_settings(&p, "a.goo\nhas finished");
        assert_eq!(
            s,
            "form-string = \"token=t2\"\n\
             form-string = \"user=u\\\"1\\\\\"\n\
             form-string = \"title=OffGrid Slicer\"\n\
             form-string = \"message=a.goo has finished\"\n"
        );
    }

    #[test]
    fn the_end_of_a_print_is_told_once() {
        let printing = status(1, 3);
        assert!(printing.is_printing());
        assert_eq!(ended(None, &printing), None);
        assert_eq!(ended(Some(&printing), &printing), None);
        assert_eq!(
            ended(Some(&printing), &status(0, 9)).as_deref(),
            Some("bracket.goo has finished printing")
        );
        assert_eq!(
            ended(Some(&printing), &status(0, 8)).as_deref(),
            Some("bracket.goo was stopped")
        );
        let idle = status(0, 0);
        assert_eq!(
            ended(Some(&idle), &status(0, 9)),
            None,
            "nothing was printing"
        );
    }
}
