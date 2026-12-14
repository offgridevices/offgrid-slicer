//! Sending to a Prusa SL1 / SL1S over the network: the printer's address
//! and login (kept in the preferences), a connection check, and sending the
//! sliced plate. A sent file is put in the printer's storage; the print is
//! started on the printer.

use crate::i18n::tr;
use std::net::{SocketAddr, ToSocketAddrs};
use std::path::Path;
use std::time::Duration;

use eframe::egui;
use rs_printer::prusa::{self, Auth};
use serde::{Deserialize, Serialize};

use crate::app::App;
use crate::icons::Icon;
use crate::jobs::{Job, take_done};
use crate::ui_kit::segmented;
use crate::ui_kit::tokens::color;
use crate::ui_kit::tokens::size;
use crate::ui_kit::{Button, Text, TextField};
use crate::{rows, theme};

/// Longest a check may take.
const CHECK_TIMEOUT: Duration = Duration::from_secs(8);
/// Longest a file may take to send.
const SEND_TIMEOUT: Duration = Duration::from_secs(600);

/// Where the printer is and how to log in to it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Login {
    /// IP address or name, optionally with `:port`.
    pub address: String,
    /// Log in with a user name and password rather than an API key.
    pub use_password: bool,
    pub api_key: String,
    pub user: String,
    pub password: String,
}

impl Default for Login {
    fn default() -> Self {
        Self {
            address: String::new(),
            use_password: true,
            api_key: String::new(),
            // The user name Prusa printers use for their web login.
            user: "maker".into(),
            password: String::new(),
        }
    }
}

impl Login {
    fn auth(&self) -> Auth {
        if self.use_password {
            Auth::Digest {
                user: self.user.trim().into(),
                password: self.password.clone(),
            }
        } else {
            Auth::ApiKey(self.api_key.trim().into())
        }
    }
}

/// The printer's socket address (looked up if it is a name).
fn resolve(address: &str) -> Result<SocketAddr, String> {
    let a = address.trim();
    if a.is_empty() {
        return Err(crate::i18n::tr("Enter the printer's IP address").to_string());
    }
    let found = if a.contains(':') {
        a.to_socket_addrs()
    } else {
        (a, prusa::PORT).to_socket_addrs()
    };
    found
        .ok()
        .and_then(|mut it| it.next())
        .ok_or_else(|| crate::i18n::trf("Could not find {} on the network", &[&a]))
}

#[derive(Default)]
pub struct PrusaUi {
    pub(crate) job: Option<Job<Result<String, String>>>,
    /// The file being sent (none while checking), for the print journal.
    sending: Option<String>,
    /// The last check or send: what happened and whether it failed.
    pub status: Option<(String, bool)>,
}

impl PrusaUi {
    pub fn busy(&self) -> bool {
        self.job.is_some()
    }
}

/// The chosen printer is a Prusa SL1 or SL1S.
pub fn chosen(app: &App) -> bool {
    matches!(
        crate::print_files::format_of(&app.printer).id,
        "sl1" | "sl1s"
    )
}

/// Ask the printer what it is.
pub fn check(app: &mut App) {
    if app.prusa.busy() {
        return;
    }
    let login = app.settings.prefs.prusa.clone();
    app.prusa.status = None;
    app.prusa.job = Some(Job::spawn("Checking the printer", &app.ctx, move |_| {
        let addr = resolve(&login.address)?;
        prusa::check(addr, &login.auth(), CHECK_TIMEOUT)
            .map(|v| crate::i18n::trf("Connected: {}", &[&v.text]))
            .map_err(|e| crate::i18n::trf("Could not reach the printer: {}", &[&e]))
    }));
}

/// Make the printer's file from the sliced plate and send it.
pub fn send(app: &mut App) {
    let Some(s) = &app.sliced else { return };
    if app.prusa.busy() {
        return;
    }
    let goo = s.goo.clone();
    let name = crate::panels::print_name(app);
    let login = app.settings.prefs.prusa.clone();
    let printer = app.printer.clone();
    app.prusa.status = None;
    app.prusa.sending = Some(name.clone());
    let job = Job::spawn("Sending to the printer", &app.ctx, move |ctl| {
        let addr = resolve(&login.address)?;
        let data = crate::print_files::bytes(&printer, Path::new(&name), &goo, &|f| {
            ctl.set_progress(f * 0.5);
        })?;
        let report = |f| ctl.set_progress(0.5 + f * 0.5);
        let progress = rs_printer::http::Progress::new(&report, ctl.cancel_flag());
        prusa::upload(addr, &login.auth(), &name, &data, &progress, SEND_TIMEOUT)
            .map(|()| {
                crate::i18n::trf("Sent {}. Start it from the printer's Print menu.", &[&name])
            })
            .map_err(|e| match e {
                rs_printer::Error::Cancelled => crate::i18n::trf("Stopped sending {}", &[&name]),
                e => crate::i18n::trf("Could not send {}: {}", &[&name, &e]),
            })
    });
    // A send stopped halfway would leave part of a file on the printer.
    app.prusa.job = Some(job.finish_even_if_dropped());
}

/// Pick up a finished check or send.
pub fn poll(app: &mut App) {
    if let Some(r) = take_done(&mut app.prusa.job) {
        let sent = app.prusa.sending.take();
        if let (Ok(_), Some(name)) = (&r, sent) {
            crate::journal::record(app, &name, "Prusa");
        }
        let shown = match r {
            Ok(m) => (m, false),
            Err(e) => (e, true),
        };
        app.message = Some(shown.clone());
        app.prusa.status = Some(shown);
    }
}

/// The send button on the Export panel.
pub fn send_button(app: &mut App, ui: &mut egui::Ui, fresh: bool) {
    let ready = !app.settings.prefs.prusa.address.trim().is_empty();
    if Button::new("Send to Prusa printer")
        .icon(Icon::SendToPrinter)
        .attention()
        .wide()
        .enabled(fresh && ready && !app.prusa.busy())
        .show(ui)
        .clicked()
    {
        send(app);
    }
    if app.prusa.busy() {
        progress(app, ui);
    } else if !ready {
        ui.label(Text::muted(tr(
            "Set the printer's address in the 3D Printer tab.",
        )));
    }
}

fn progress(app: &App, ui: &mut egui::Ui) {
    if let Some(j) = &app.prusa.job {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label(&j.label);
            // Only a send can be stopped part way; checks end on their own.
            if app.prusa.sending.is_some()
                && Button::new("Stop sending")
                    .icon(Icon::Stop)
                    .show(ui)
                    .clicked()
            {
                j.cancel();
            }
        });
    }
}

/// The Prusa section of the 3D Printer tab.
pub fn section(app: &mut App, ui: &mut egui::Ui) {
    let mut changed = false;
    theme::section(ui, "Prusa SL1 / SL1S", |ui| {
        let login = &mut app.settings.prefs.prusa;
        theme::field_row(ui, "IP address", |ui, name| {
            changed |= TextField::new(&mut login.address)
                .size([rows::wide_w(ui), size::ROW_H])
                .show(ui)
                .labelled_by(name)
                .changed();
        });
        ui.label(Text::muted(tr(
            "Log in as the printer's Settings › Network › Login credentials say:",
        )));
        let ways = [(true, "User name and password"), (false, "API key")];
        rows::segmented(ui, ways.len(), |ui, k| {
            let (password, name) = ways[k];
            if segmented::toggle(ui, login.use_password == password, name).clicked()
                && login.use_password != password
            {
                login.use_password = password;
                changed = true;
            }
        });
        if login.use_password {
            theme::field_row(ui, "User name", |ui, name| {
                changed |= TextField::new(&mut login.user)
                    .size([rows::wide_w(ui), size::ROW_H])
                    .show(ui)
                    .labelled_by(name)
                    .changed();
            });
            theme::field_row(ui, "Password", |ui, name| {
                changed |= TextField::new(&mut login.password)
                    .password()
                    .size([rows::wide_w(ui), size::ROW_H])
                    .show(ui)
                    .labelled_by(name)
                    .changed();
            });
        } else {
            theme::field_row(ui, "API key", |ui, name| {
                changed |= TextField::new(&mut login.api_key)
                    .password()
                    .size([rows::wide_w(ui), size::ROW_H])
                    .show(ui)
                    .labelled_by(name)
                    .changed();
            });
        }
        rows::note(ui, "Kept in this app's settings file on this Mac.");
        // Buttons that wrap where the panel is narrow.
        ui.horizontal_wrapped(|ui| {
            if Button::new("Check connection")
                .icon(Icon::Check)
                .enabled(!app.prusa.busy())
                .show(ui)
                .clicked()
            {
                check(app);
            }
            let address = app.settings.prefs.prusa.address.clone();
            crate::external::web_page_button(app, ui, "Prusa SL1 / SL1S", &address);
        });
        progress(app, ui);
        if let Some((text, failed)) = &app.prusa.status {
            let colour = if *failed { color::error() } else { color::ok() };
            ui.label(Text::tinted(text, colour));
        }
    });
    if changed {
        app.settings.mark_prefs();
    }
}
