//! After an export: show the file in Finder, or open it in another app the
//! user picked once (a layer checker, a mesh repair tool…). macOS `open`
//! does the launching, on Windows File Explorer or the chosen program
//! itself.

use crate::i18n::tr;
use std::path::{Path, PathBuf};

use eframe::egui;

use crate::app::App;
use crate::theme;
use crate::ui_kit::{Button, Checkbox, Text};

/// The macOS launcher, by absolute path so nothing on PATH can stand in.
#[cfg(not(windows))]
const OPEN: &str = "/usr/bin/open";

/// The program that shows files, folders and web pages: macOS `open`, or
/// on Windows File Explorer from the Windows folder.
fn opener() -> PathBuf {
    #[cfg(windows)]
    {
        rs_core::profiles::env_dir("SystemRoot")
            .unwrap_or_else(|| PathBuf::from(r"C:\Windows"))
            .join("explorer.exe")
    }
    #[cfg(not(windows))]
    PathBuf::from(OPEN)
}

/// "Show in Finder", or what Windows calls it.
pub fn reveal_label() -> &'static str {
    if cfg!(windows) {
        "Show in Explorer"
    } else {
        "Show in Finder"
    }
}

/// What to do with an exported file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Hand<'a> {
    /// Select it in a Finder window.
    Reveal,
    /// Open it in this application bundle.
    OpenIn(&'a Path),
}

/// The program and arguments for `hand` on `file`.
#[cfg(windows)]
pub fn command(hand: &Hand, file: &Path) -> (PathBuf, Vec<std::ffi::OsString>) {
    match hand {
        // Explorer reads "/select," and the path as two words.
        Hand::Reveal => (
            opener(),
            vec!["/select,".into(), file.as_os_str().to_owned()],
        ),
        Hand::OpenIn(program) => (program.to_path_buf(), vec![file.as_os_str().to_owned()]),
    }
}

/// The program and arguments for `hand` on `file`.
#[cfg(not(windows))]
pub fn command(hand: &Hand, file: &Path) -> (PathBuf, Vec<std::ffi::OsString>) {
    let mut args: Vec<std::ffi::OsString> = Vec::new();
    match hand {
        Hand::Reveal => args.push("-R".into()),
        Hand::OpenIn(app) => {
            args.push("-a".into());
            args.push(app.as_os_str().to_owned());
        }
    }
    // Everything after this is a file, even if its name starts with "-".
    args.push("--".into());
    args.push(file.as_os_str().to_owned());
    (opener(), args)
}

/// Select `file` in a Finder window (File Explorer on Windows).
pub fn reveal_file(file: &Path) -> Result<(), String> {
    run(&Hand::Reveal, file)
}

/// Open a folder in Finder (File Explorer on Windows).
pub fn open_folder(dir: &Path) -> Result<(), String> {
    let mut args: Vec<std::ffi::OsString> = Vec::new();
    if !cfg!(windows) {
        args.push("--".into());
    }
    args.push(dir.as_os_str().to_owned());
    launch(&opener(), &args)
}

fn run(hand: &Hand, file: &Path) -> Result<(), String> {
    let (program, args) = command(hand, file);
    launch(&program, &args)
}

fn launch(program: &Path, args: &[std::ffi::OsString]) -> Result<(), String> {
    let mut command = std::process::Command::new(program);
    command
        .args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    // Windows: the chosen program runs until it is closed, and Explorer
    // answers 1 even when it worked, so only starting counts.
    if cfg!(windows) {
        return command
            .spawn()
            .map(|_| ())
            .map_err(|e| crate::i18n::trf("Could not run open: {}", &[&e]));
    }
    let status = command
        .status()
        .map_err(|e| crate::i18n::trf("Could not run open: {}", &[&e]))?;
    if status.success() {
        Ok(())
    } else {
        Err(crate::i18n::trf("open stopped with {}", &[&status]))
    }
}

/// A network printer's web page, from the address typed for it: a name or
/// IP address with an optional port. Anything else (a path, a login, a
/// space) is refused rather than handed to the browser.
pub fn web_page(address: &str) -> Option<String> {
    let a = address.trim();
    let plain = |c: char| c.is_ascii_alphanumeric() || ".-:[]".contains(c);
    (!a.is_empty() && !a.starts_with('-') && a.chars().all(plain)).then(|| format!("http://{a}/"))
}

/// Open the web page of the printer at `address` in the browser.
pub fn open_web_page(app: &mut App, address: &str) {
    let Some(url) = web_page(address) else {
        app.message = Some((tr("Enter the printer's IP address first").into(), true));
        return;
    };
    open_url(app, &url);
}

/// Open `url`, one of the app's own (a maker's product page), in the
/// browser, and say so.
pub fn open_url(app: &mut App, url: &str) {
    let url = url.to_owned();
    let args: Vec<std::ffi::OsString> = if cfg!(windows) {
        vec![url.clone().into()]
    } else {
        vec!["-u".into(), url.clone().into()]
    };
    let opened = if cfg!(test) {
        Ok(())
    } else {
        launch(&opener(), &args)
    };
    app.message = Some(match opened {
        Ok(()) => (crate::i18n::trf("Opened {} in the browser", &[&url]), false),
        Err(e) => (e, true),
    });
}

/// The button for it, named after its `section` for agents.
pub fn web_page_button(app: &mut App, ui: &mut egui::Ui, section: &str, address: &str) {
    let r = Button::new("Open the printer's web page")
        .enabled(web_page(address).is_some())
        .show(ui);
    if theme::in_row(r, section, "Open the printer's web page")
        .on_hover_text(tr("Opens the printer's own page in the browser"))
        .clicked()
    {
        open_web_page(app, address);
    }
}

/// Show the settings folder (profiles, presets, preferences, recovery
/// copy) in Finder: Help › Show settings folder.
pub fn reveal_settings(app: &mut App) {
    let Some(dir) = app.settings.dir().map(Path::to_path_buf) else {
        app.message = Some((
            tr("This Mac has no settings folder for OffGrid Slicer").into(),
            true,
        ));
        return;
    };
    if let Err(e) = run(&Hand::Reveal, &dir) {
        app.message = Some((e, true));
    }
}

/// The application's name without ".app", for its button.
pub fn app_name(app: &Path) -> String {
    app.file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| app.display().to_string())
}

/// Remember the file an export just wrote, for the buttons below, and
/// open it in the chosen app when asked to after every export.
pub fn note_export(app: &mut App, path: &Path) {
    app.last_export = Some(path.to_path_buf());
    if let Some(tool) = after_export(app) {
        // The export itself succeeded; a launch failure is only reported.
        if let Err(e) = run(&Hand::OpenIn(&tool), path) {
            app.message = Some((e, true));
        }
    }
}

/// The app every export opens in, if that is switched on.
pub fn after_export(app: &App) -> Option<PathBuf> {
    let p = &app.settings.prefs;
    p.external_app.clone().filter(|_| p.open_after_export)
}

/// "Show in Finder · Open in …" under the export buttons, once something
/// has been exported this session.
pub fn row(app: &mut App, ui: &mut egui::Ui) {
    let Some(file) = app.last_export.clone() else {
        return;
    };
    let name = file
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    ui.label(Text::muted(crate::i18n::trf("Last export: {}", &[&name])));
    let mut result = None;
    ui.horizontal_wrapped(|ui| {
        if Button::new(reveal_label()).show(ui).clicked() {
            result = Some(run(&Hand::Reveal, &file));
        }
        let chosen = app.settings.prefs.external_app.clone();
        if let Some(tool) = &chosen
            && Button::words(crate::i18n::trf("Open in {}", &[&app_name(tool)]))
                .show(ui)
                .on_hover_text(tool.display().to_string())
                .clicked()
        {
            result = Some(run(&Hand::OpenIn(tool), &file));
        }
        let label = if chosen.is_some() {
            "Other app…"
        } else {
            "Open with…"
        };
        if Button::new(label).show(ui).clicked() {
            pick_app(app, file.clone());
        }
    });
    if let Some(tool) = app.settings.prefs.external_app.clone()
        && Checkbox::words(
            &mut app.settings.prefs.open_after_export,
            crate::i18n::trf("Open in {} after every export", &[&app_name(&tool)]),
        )
        .show(ui)
        .changed()
    {
        app.settings.mark_prefs();
    }
    if let Some(Err(e)) = result {
        app.message = Some((e, true));
    }
}

/// Where programs are installed.
fn apps_folder() -> PathBuf {
    if cfg!(windows) {
        rs_core::profiles::env_dir("ProgramFiles")
            .unwrap_or_else(|| PathBuf::from(r"C:\Program Files"))
    } else {
        PathBuf::from("/Applications")
    }
}

/// Choose the app exports open in, then open `file` in it.
fn pick_app(app: &mut App, file: PathBuf) {
    crate::file_window::ask(
        &mut app.file_window,
        rfd::AsyncFileDialog::new()
            .set_title(tr("Open exported files with"))
            .set_directory(apps_folder())
            .add_filter("Applications", &[if cfg!(windows) { "exe" } else { "app" }]),
        crate::file_window::Pick::File,
        move |app, _, mut p| {
            let tool = p.remove(0);
            if let Err(e) = run(&Hand::OpenIn(&tool), &file) {
                app.message = Some((e, true));
            }
            app.settings.prefs.external_app = Some(tool);
            app.settings.mark_prefs();
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(not(windows))]
    fn strings(args: &[std::ffi::OsString]) -> Vec<String> {
        args.iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect()
    }

    #[test]
    fn web_pages_open_only_for_plain_addresses() {
        assert_eq!(
            web_page(" 192.168.1.5 ").as_deref(),
            Some("http://192.168.1.5/")
        );
        assert_eq!(
            web_page("printer.local:8080").as_deref(),
            Some("http://printer.local:8080/")
        );
        assert_eq!(web_page("[fe80::1]").as_deref(), Some("http://[fe80::1]/"));
        for bad in [
            "",
            "a b",
            "user@host",
            "host/path",
            "-a",
            "file:///etc",
            "x?y",
        ] {
            assert_eq!(web_page(bad), None, "{bad}");
        }
    }

    #[cfg(not(windows))]
    #[test]
    fn reveal_and_open_in_build_safe_commands() {
        let file = Path::new("/tmp/me/-odd name.goo");
        let (p, a) = command(&Hand::Reveal, file);
        assert_eq!(p, Path::new("/usr/bin/open"));
        assert_eq!(strings(&a), ["-R", "--", "/tmp/me/-odd name.goo"]);
        let tool = Path::new("/Applications/LayerCheck.app");
        let (_, a) = command(&Hand::OpenIn(tool), file);
        assert_eq!(
            strings(&a),
            [
                "-a",
                "/Applications/LayerCheck.app",
                "--",
                "/tmp/me/-odd name.goo"
            ]
        );
        assert_eq!(app_name(tool), "LayerCheck");
    }

    #[test]
    fn opening_after_export_needs_an_app_and_the_switch() {
        let mut app = App::bare(None, crate::settings_ui::SettingsUi::new(None));
        assert_eq!(after_export(&app), None);
        app.settings.prefs.open_after_export = true;
        assert_eq!(after_export(&app), None, "no app chosen yet");
        let tool = PathBuf::from("/Applications/LayerCheck.app");
        app.settings.prefs.external_app = Some(tool.clone());
        assert_eq!(after_export(&app), Some(tool));
        app.settings.prefs.open_after_export = false;
        assert_eq!(after_export(&app), None);
    }

    /// The real launcher, on a file that is not there: it refuses without
    /// opening anything, and the refusal comes back as an error.
    #[test]
    fn a_missing_file_is_reported_not_opened() {
        let missing = std::env::temp_dir().join(format!("rs-missing-{}.goo", std::process::id()));
        assert!(run(&Hand::Reveal, &missing).is_err());
    }
}
