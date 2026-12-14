//! Sending to printers of other makes over the network (NanoDLP, Mango OS,
//! Photonic3D, Nova3D, Creality Halot, MKS, older Elegoo Wi-Fi, OctoPrint,
//! Klipper): the make,
//! address and API key (kept in the preferences), finding them on the network, a connection check and
//! sending the sliced plate in the printer's own file format. A sent file is
//! put on the printer; the print is started on the printer.

use crate::i18n::tr;
use std::net::{SocketAddr, ToSocketAddrs};
use std::path::Path;
use std::time::Duration;

use eframe::egui;
use rs_printer::others::{self, Brand};
use serde::{Deserialize, Serialize};

use crate::app::App;
use crate::icons::Icon;
use crate::jobs::{Job, take_done};
use crate::ui_kit::tokens::color;
use crate::ui_kit::tokens::size;
use crate::ui_kit::{Button, Select, Text, TextField};
use crate::{rows, theme};

/// Longest a check may take.
const CHECK_TIMEOUT: Duration = Duration::from_secs(8);
/// Longest finding printers may take.
const FIND_TIMEOUT: Duration = Duration::from_secs(5);
/// Longest a file may take to send.
const SEND_TIMEOUT: Duration = Duration::from_secs(900);

/// Which printer to send to.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Login {
    /// The make, by [`Brand::key`]; empty for none.
    pub brand: String,
    /// IP address or name, optionally with `:port`.
    pub address: String,
    /// For OctoPrint and Klipper; empty when the printer asks for none.
    pub api_key: String,
}

impl Login {
    fn brand(&self) -> Option<Brand> {
        Brand::from_key(&self.brand)
    }
}

/// The printer's socket address (looked up if it is a name).
fn resolve(brand: Brand, address: &str) -> Result<SocketAddr, String> {
    let a = address.trim();
    if a.is_empty() {
        return Err(tr("Enter the printer's IP address").to_string());
    }
    let found = if a.contains(':') {
        a.to_socket_addrs()
    } else {
        (a, brand.default_port()).to_socket_addrs()
    };
    found
        .ok()
        .and_then(|mut it| it.next())
        .ok_or_else(|| crate::i18n::trf("Could not find {} on the network", &[&a]))
}

/// What a finished job tells.
pub(crate) enum Done {
    /// A check or send: what happened, or why it failed.
    Said(Result<String, String>),
    /// Printers found on the network.
    Found(Vec<others::Found>),
}

#[derive(Default)]
pub struct NetUi {
    pub(crate) job: Option<Job<Done>>,
    /// The file being sent (none while checking or finding), for the
    /// print journal.
    sending: Option<String>,
    /// The last check or send: what happened and whether it failed.
    pub status: Option<(String, bool)>,
    /// Printers the last search found.
    pub found: Vec<others::Found>,
}

impl NetUi {
    pub fn busy(&self) -> bool {
        self.job.is_some()
    }
}

/// A printer of another make is set up to send to.
pub fn ready(app: &App) -> bool {
    let l = &app.settings.prefs.network_printer;
    l.brand().is_some() && !l.address.trim().is_empty()
}

/// Look for printers of these makes on the network.
pub fn find(app: &mut App) {
    if app.net.busy() {
        return;
    }
    app.net.status = None;
    app.net.job = Some(Job::spawn("Looking for printers", &app.ctx, move |_| {
        Done::Found(others::discover(FIND_TIMEOUT))
    }));
}

/// Ask the printer what it is.
pub fn check(app: &mut App) {
    if app.net.busy() {
        return;
    }
    let login = app.settings.prefs.network_printer.clone();
    app.net.status = None;
    app.net.job = Some(Job::spawn("Checking the printer", &app.ctx, move |_| {
        Done::Said((|| {
            let brand = login
                .brand()
                .ok_or_else(|| tr("Choose the printer's make").to_string())?;
            let addr = resolve(brand, &login.address)?;
            others::check(brand, addr, &login.api_key, CHECK_TIMEOUT)
                .map(|v| crate::i18n::trf("Connected: {}", &[&v]))
                .map_err(|e| crate::i18n::trf("Could not reach the printer: {}", &[&e]))
        })())
    }));
}

/// Make the printer's file from the sliced plate and send it.
pub fn send(app: &mut App) {
    if app.net.busy() {
        return;
    }
    let Some(s) = &app.sliced else { return };
    let goo = s.goo.clone();
    let format = crate::print_files::format_of(&app.printer);
    let name = format!("{}.{}", crate::panels::print_stem(app), format.ending);
    let printer = app.printer.clone();
    let login = app.settings.prefs.network_printer.clone();
    app.net.status = None;
    app.net.sending = Some(name.clone());
    let job = Job::spawn("Sending to the printer", &app.ctx, move |ctl| {
        Done::Said((|| {
            let brand = login
                .brand()
                .ok_or_else(|| tr("Choose the printer's make").to_string())?;
            let addr = resolve(brand, &login.address)?;
            let data =
                crate::print_files::bytes_as(format, Path::new(&name), &goo, &printer, &|f| {
                    ctl.set_progress(f * 0.5);
                })?;
            let report = |f| ctl.set_progress(0.5 + f * 0.5);
            let progress = rs_printer::http::Progress::new(&report, ctl.cancel_flag());
            others::upload(
                brand,
                addr,
                &login.api_key,
                &name,
                &data,
                &progress,
                SEND_TIMEOUT,
            )
            .map(|()| crate::i18n::trf("Sent {}. Start it on the printer.", &[&name]))
            .map_err(|e| match e {
                rs_printer::Error::Cancelled => crate::i18n::trf("Stopped sending {}", &[&name]),
                e => crate::i18n::trf("Could not send {}: {}", &[&name, &e]),
            })
        })())
    });
    // A send stopped halfway would leave part of a file on the printer.
    app.net.job = Some(job.finish_even_if_dropped());
}

/// Pick up a finished job.
pub fn poll(app: &mut App) {
    let done = take_done(&mut app.net.job);
    let sent = if done.is_some() {
        app.net.sending.take()
    } else {
        None
    };
    match done {
        Some(Done::Said(r)) => {
            if let (Ok(_), Some(name)) = (&r, sent) {
                let place = app.settings.prefs.network_printer.address.clone();
                crate::journal::record(app, &name, &place);
            }
            let shown = match r {
                Ok(m) => (m, false),
                Err(e) => (e, true),
            };
            app.message = Some(shown.clone());
            app.net.status = Some(shown);
        }
        Some(Done::Found(found)) => {
            app.net.status = found
                .is_empty()
                .then(|| (tr("No printer of these makes answered").to_string(), true));
            app.net.found = found;
        }
        None => {}
    }
}

/// The send button on the Export panel, for a printer of another make.
pub fn send_button(app: &mut App, ui: &mut egui::Ui, fresh: bool) {
    let Some(brand) = app.settings.prefs.network_printer.brand() else {
        return;
    };
    let text = crate::i18n::trf("Send to {} printer", &[&tr(brand.name())]);
    if Button::words(text.as_str())
        .icon(Icon::SendToPrinter)
        .attention()
        .wide()
        .enabled(fresh && ready(app) && !app.net.busy())
        .show(ui)
        .clicked()
    {
        send(app);
    }
    progress(app, ui);
}

fn progress(app: &App, ui: &mut egui::Ui) {
    if let Some(j) = &app.net.job {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label(&j.label);
            // Only a send can be stopped part way; checks end on their own.
            if app.net.sending.is_some()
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

/// The section of the 3D Printer tab for printers of other makes.
pub fn section(app: &mut App, ui: &mut egui::Ui) {
    let mut changed = false;
    theme::section(ui, "Other network printers", |ui| {
        ui.label(Text::muted(tr(
            "NanoDLP, Mango OS, Photonic3D, Nova3D, Creality Halot, MKS, older Elegoo \
                 Wi-Fi, OctoPrint and Klipper printers: sliced plates are sent in the chosen \
                 printer's file format.",
        )));
        let login = &mut app.settings.prefs.network_printer;
        let shown = login
            .brand()
            .map_or_else(|| tr("None").to_string(), |b| tr(b.name()).to_string());
        theme::field_row(ui, "Make", |ui, name| {
            Select::new("network printer make")
                .width(rows::wide_w(ui))
                .selected_text(shown)
                .show(ui, |ui| {
                    changed |=
                        crate::menus::option_value(ui, &mut login.brand, String::new(), tr("None"))
                            .changed();
                    for b in Brand::ALL {
                        changed |= crate::menus::option_value(
                            ui,
                            &mut login.brand,
                            b.key().to_string(),
                            tr(b.name()),
                        )
                        .changed();
                    }
                })
                .response
                .labelled_by(name);
        });
        theme::field_row(ui, "IP address", |ui, _| {
            changed |= TextField::new(&mut login.address)
                .size([rows::wide_w(ui), size::ROW_H])
                .show(ui)
                .accessible_name(tr("Network printer IP address"))
                .changed();
        });
        if login.brand().is_some_and(Brand::has_api_key) {
            theme::field_row(ui, "API key", |ui, _| {
                changed |= TextField::new(&mut login.api_key)
                    .password()
                    .size([rows::wide_w(ui), size::ROW_H])
                    .show(ui)
                    .accessible_name(tr("Network printer API key"))
                    .on_hover_text(tr(
                        "From the printer's web page; leave empty if it asks for none",
                    ))
                    .changed();
            });
            rows::note(ui, "Kept in this app's settings file on this Mac.");
        }
        // Three buttons that wrap where the words are long (German).
        ui.horizontal_wrapped(|ui| {
            let busy = app.net.busy();
            if Button::new("Find on the network")
                .icon(Icon::Search)
                .enabled(!busy)
                .show(ui)
                .clicked()
            {
                find(app);
            }
            if Button::new("Check this printer")
                .icon(Icon::Check)
                .enabled(!busy && app.settings.prefs.network_printer.brand().is_some())
                .show(ui)
                .clicked()
            {
                check(app);
            }
            let address = app.settings.prefs.network_printer.address.clone();
            crate::external::web_page_button(app, ui, "Other network printers", &address);
        });
        let mut chosen = None;
        for f in &app.net.found {
            let text = format!("{} · {} · {}", tr(f.brand.name()), f.name, f.addr.ip());
            if Button::words(text)
                .show(ui)
                .on_hover_text(tr("Send to this printer"))
                .clicked()
            {
                chosen = Some((f.brand, f.addr));
            }
        }
        if let Some((brand, addr)) = chosen {
            let login = &mut app.settings.prefs.network_printer;
            login.brand = brand.key().into();
            login.address = if addr.port() == brand.default_port() {
                addr.ip().to_string()
            } else {
                addr.to_string()
            };
            changed = true;
        }
        progress(app, ui);
        if let Some((text, failed)) = &app.net.status {
            let colour = if *failed { color::error() } else { color::ok() };
            ui.label(Text::tinted(text, colour));
        }
    });
    if changed {
        app.settings.mark_prefs();
    }
}
