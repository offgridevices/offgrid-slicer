//! Whether the printer connected over the network is the printer the print
//! settings are for. A print file made for another printer cannot print
//! right on it (another screen, another file type), so sending is blocked
//! while they differ, the printer card says so, and one click switches
//! back to a printer profile that fits the connected printer.

use rs_core::PrinterProfile;
use rs_printer::Attributes;

use crate::app::App;
use eframe::egui;

use crate::i18n::{tr, trf};
use crate::printer_list::Entry;
use crate::ui_kit::Text;

/// How the connected printer and a printer profile go together.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fit {
    Same,
    Other,
    /// The printer has not said enough to tell.
    Unknown,
}

/// Whether `p` is for the printer that described itself as `a`: its file
/// type must be one the printer takes and its screen the printer's screen.
/// Printers that do not give their screen are told by their model name,
/// and only for the app's own printer profiles (one of the user's may have
/// any name).
pub fn fit(a: &Attributes, p: &PrinterProfile) -> Fit {
    let ending = crate::print_files::format_of(p).ending;
    let types = &a.supported_file_types;
    if !types.is_empty() && !types.iter().any(|t| t.eq_ignore_ascii_case(ending)) {
        return Fit::Other;
    }
    if let Some(screen) = a.resolution.as_deref().and_then(pixels) {
        let mine = (p.resolution_x, p.resolution_y);
        return if screen == mine || screen == (mine.1, mine.0) {
            Fit::Same
        } else {
            Fit::Other
        };
    }
    let machine = squash(&a.machine_name);
    let builtin = rs_core::profiles::builtin_printers()
        .iter()
        .any(|b| b.name == p.name);
    if machine.is_empty() || !builtin {
        return Fit::Unknown;
    }
    let mine = squash(&p.name);
    if mine.ends_with(&machine) || machine.ends_with(&mine) {
        Fit::Same
    } else {
        Fit::Other
    }
}

/// "11520x5120" as (11520, 5120).
fn pixels(s: &str) -> Option<(u32, u32)> {
    let (x, y) = s.trim().split_once(['x', 'X', '×'])?;
    Some((x.trim().parse().ok()?, y.trim().parse().ok()?))
}

/// Lower case letters and digits only: "Saturn 4 Ultra" as "saturn4ultra".
fn squash(s: &str) -> String {
    s.chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

/// The connected printer is not the printer chosen.
#[derive(Debug, Clone)]
pub struct Mismatch {
    /// The connected printer's name, as it gives it.
    pub connected: String,
    /// The printer profile chosen.
    pub chosen: String,
    /// A printer the app knows that fits the connected printer, to switch
    /// back to: one used before first.
    pub back: Option<Entry>,
}

impl Mismatch {
    /// Why sending is blocked, in a sentence.
    pub fn why(&self) -> String {
        trf(
            "The connected printer is the {}, but these print settings are for the {}. A print file made for one does not print right on the other.",
            &[&self.connected, &self.chosen],
        )
    }
}

/// The mismatch, when a printer is connected that is not the printer
/// chosen.
pub fn mismatch(app: &App) -> Option<Mismatch> {
    let a = app.printer_ui.attributes.as_ref()?;
    app.printer_ui.selected?;
    if fit(a, &app.printer) != Fit::Other {
        return None;
    }
    let connected = app.printer_ui.printer_name()?;
    let used = &app.settings.prefs.resin_by_printer;
    let mut fitting: Vec<Entry> = crate::printer_list::all(app)
        .into_iter()
        .filter(|e| {
            e.profile
                .as_ref()
                .is_some_and(|(_, p)| fit(a, p) == Fit::Same)
        })
        .collect();
    // One used before first, then the list's order.
    fitting.sort_by_key(|e| {
        let name = e.profile.as_ref().map(|(_, p)| p.name.as_str());
        !name.is_some_and(|n| used.contains_key(n))
    });
    Some(Mismatch {
        connected,
        chosen: app.printer.name.clone(),
        back: fitting.into_iter().next(),
    })
}

/// Switch back to …, the one main action while the printers differ (or,
/// when the app knows no printer profile for the connected printer, where
/// to choose one): true once it switched.
pub fn switch_back_button(app: &mut App, ui: &mut egui::Ui, m: &Mismatch) -> bool {
    let Some(back) = &m.back else {
        ui.add(
            egui::Label::new(Text::muted(tr(
                "Choose a printer profile for the connected printer in the printer list",
            )))
            .wrap(),
        );
        return false;
    };
    let text = trf("Switch back to {}", &[&back.name()]);
    if !crate::ui_kit::Button::words(text.as_str())
        .icon(crate::icons::Icon::Printer)
        .attention()
        .wide()
        .show(ui)
        .on_hover_text(tr(
            "Use the printer profile for the connected printer, with the resin last used with it",
        ))
        .clicked()
    {
        return false;
    }
    match crate::printer_list::use_entry(app, back, true) {
        Ok(used) => app.message = Some((used.message(), false)),
        Err(e) => app.message = Some((e, true)),
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use rs_core::profiles::{PHROZEN_REVO_16K, builtin_printers};

    fn printer(name: &str) -> PrinterProfile {
        builtin_printers()
            .into_iter()
            .find(|p| p.name == name)
            .unwrap_or_else(|| panic!("{name}"))
    }

    fn saturn(more: serde_json::Value) -> Attributes {
        let mut raw = serde_json::json!({ "MachineName": "Saturn 4 Ultra" });
        raw.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        Attributes::parse(&raw)
    }

    #[test]
    fn the_connected_printer_is_told_by_its_screen_and_file_types() {
        let full = saturn(serde_json::json!({
            "Resolution": "11520x5120", "SupportFileType": ["goo", "ctb"],
        }));
        let s4u = printer("Elegoo Saturn 4 Ultra");
        assert_eq!(fit(&full, &s4u), Fit::Same);
        // The 16K: same maker, same file type, another screen.
        assert_eq!(
            fit(&full, &printer("Elegoo Saturn 4 Ultra 16K")),
            Fit::Other
        );
        // A Revo: a file type the Saturn does not take.
        assert_eq!(fit(&full, &printer(PHROZEN_REVO_16K)), Fit::Other);
        // The user's own copy of the Saturn, under any name, fits.
        let mine = PrinterProfile {
            name: "My resin printer".into(),
            ..s4u.clone()
        };
        assert_eq!(fit(&full, &mine), Fit::Same);
    }

    #[test]
    fn without_its_screen_the_printer_is_told_by_its_model_name() {
        let bare = saturn(serde_json::json!({}));
        let s4u = printer("Elegoo Saturn 4 Ultra");
        assert_eq!(fit(&bare, &s4u), Fit::Same);
        assert_eq!(fit(&bare, &printer(PHROZEN_REVO_16K)), Fit::Other);
        assert_eq!(
            fit(&bare, &printer("Elegoo Saturn 4 Ultra 16K")),
            Fit::Other
        );
        // One of the user's own profiles: no telling by name.
        let mine = PrinterProfile {
            name: "My resin printer".into(),
            ..s4u
        };
        assert_eq!(fit(&bare, &mine), Fit::Unknown);
        // Nothing said at all.
        assert_eq!(
            fit(&Attributes::parse(&serde_json::json!({})), &mine),
            Fit::Unknown
        );
    }

    #[test]
    fn screens_are_read_either_way_round() {
        assert_eq!(pixels("11520x5120"), Some((11520, 5120)));
        assert_eq!(pixels(" 15120 × 6230 "), Some((15120, 6230)));
        assert_eq!(pixels("unknown"), None);
    }
}
