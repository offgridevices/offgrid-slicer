//! The typeface words are set in, and loading it: the Mac's own SF Pro,
//! else its Helvetica Neue; on Windows its own Segoe UI Variable (Windows
//! 11), else Segoe UI (Windows 10); else the bundled Archivo
//! (`Typeface`). The system's fonts are read where it keeps them, never
//! copied or bundled.
//! The families the theme sets words in (`theme::semibold` and the rest)
//! are filled here. Nothing in this file is shown as wording: its strings
//! are font names, file names and reasons for the log, so the label scan
//! (`tools/i18n-keys`) leaves it out.

use super::text::{display_family, semibold, value_family};
use eframe::egui;

/// The brand's type, Archivo: the app's name, and every word where the
/// Mac's own fonts cannot be read ([`Typeface`]); read at start from the app's `Contents/Resources/fonts`
/// folder (on Windows the `fonts` folder beside the program), or from the
/// folder `RS_BRAND_FONTS` names when the app runs outside its bundle.
/// Without it egui's own fonts stand in.
fn archivo_file() -> &'static std::path::Path {
    std::path::Path::new("Archivo[wdth,wght].ttf")
}
/// The Mac's own font of key symbols (⌘ ⇧ ⌥ ⌃ ⌫), which Archivo has not:
/// the words' last fallback, so menus can show keys as a Mac does.
const MAC_KEY_SYMBOLS: &str = "/System/Library/Fonts/Apple Symbols.ttf";

/// The words' typeface's cap height, a share of the type size (as `f32`
/// bits; 0 until a font is read), read from the font when it loads:
/// words in capitals are centred on it.
static CAP_HEIGHT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// How tall a capital letter of the words' typeface stands at `size`
/// points.
pub fn cap_height(size: f32) -> f32 {
    let share = f32::from_bits(CAP_HEIGHT.load(std::sync::atomic::Ordering::Relaxed));
    size * if share > 0.0 { share } else { 0.7 }
}

/// The typeface words are set in: the first of these that can be read.
/// The Mac's own fonts are read where macOS keeps them and never copied
/// or bundled; Archivo comes with the app; egui's own font stands in when
/// none can be read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Typeface {
    /// The Mac's system font (`SFNS.ttf`).
    SfPro,
    /// The Mac's Helvetica Neue (`HelveticaNeue.ttc`).
    HelveticaNeue,
    /// Windows 11's system font (`SegUIVar.ttf`).
    SegoeUiVariable,
    /// Windows 10's system font (`segoeui.ttf`, `seguisb.ttf`).
    SegoeUi,
    /// The brand's Archivo, bundled with the app.
    Archivo,
    /// egui's own font.
    Builtin,
}

impl Typeface {
    /// Its name, as `get_state` and the log give it.
    pub fn name(self) -> &'static str {
        match self {
            Self::SfPro => "SF Pro",
            Self::HelveticaNeue => "Helvetica Neue",
            Self::SegoeUiVariable => "Segoe UI Variable",
            Self::SegoeUi => "Segoe UI",
            Self::Archivo => "Archivo",
            Self::Builtin => "egui",
        }
    }
}

/// Where the system keeps its own fonts: macOS in /System/Library/Fonts,
/// Windows in its Fonts folder.
pub fn system_fonts() -> std::path::PathBuf {
    if cfg!(windows) {
        rs_core::profiles::env_dir("SystemRoot")
            .unwrap_or_else(|| r"C:\Windows".into())
            .join("Fonts")
    } else {
        "/System/Library/Fonts".into()
    }
}

/// The system's typefaces, in the order they are tried.
fn system_typefaces() -> [(Typeface, ReadFaces); 2] {
    if cfg!(windows) {
        [
            (Typeface::SegoeUiVariable, segoe_ui_variable),
            (Typeface::SegoeUi, segoe_ui),
        ]
    } else {
        [
            (Typeface::SfPro, sf_pro),
            (Typeface::HelveticaNeue, helvetica_neue),
        ]
    }
}

fn typeface_id() -> egui::Id {
    egui::Id::unique("theme typeface")
}

/// The typeface `ctx` sets words in (see [`install`]).
pub fn typeface(ctx: &egui::Context) -> Typeface {
    ctx.data(|d| d.get_temp(typeface_id()))
        .unwrap_or(Typeface::Builtin)
}

fn set_fonts(ctx: &egui::Context, (defs, face, _): (egui::FontDefinitions, Typeface, Vec<String>)) {
    ctx.set_fonts(defs);
    ctx.data_mut(|d| d.insert_temp(typeface_id(), face));
}

fn font_folder() -> Option<std::path::PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    let beside = dir.join("fonts");
    if beside.join(archivo_file()).is_file() {
        return Some(beside);
    }
    let bundle = dir.parent()?.join("Resources").join("fonts");
    if bundle.join(archivo_file()).is_file() {
        return Some(bundle);
    }
    std::env::var_os("RS_BRAND_FONTS").map(std::path::PathBuf::from)
}

/// The repository's `assets/fonts`, where tests find Archivo.
#[cfg(test)]
fn repo_fonts() -> std::path::PathBuf {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/fonts");
    assert!(
        dir.join(archivo_file()).is_file(),
        "no brand fonts in {dir:?}"
    );
    dir
}

/// Archivo from the repository, and never the Mac's own fonts, for tests
/// that measure the type: what they see must not change with macOS or
/// differ on another OS (egui's own fonts stand in otherwise).
#[cfg(test)]
pub fn install_brand_fonts(ctx: &egui::Context) {
    set_fonts(ctx, fonts(Some(&repo_fonts()), None));
}

/// The fonts the app sets words in on this Mac, for pictures meant for
/// the eye (never for a golden picture: see [`install_brand_fonts`]).
#[cfg(test)]
pub fn install_system_fonts(ctx: &egui::Context) {
    set_fonts(ctx, fonts(Some(&repo_fonts()), Some(&system_fonts())));
}

/// The weights words are set in: (font key, family, weight).
fn weights() -> [(&'static str, egui::FontFamily, f32); 3] {
    [
        ("words", egui::FontFamily::Proportional, 400.0),
        ("words-value", value_family(), 500.0),
        ("words-semibold", semibold(), 600.0),
    ]
}

/// `path` as a font, with the reason when it cannot be one.
fn read_font(path: &std::path::Path) -> Result<std::sync::Arc<Vec<u8>>, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    skrifa::raw::FileRef::new(&bytes)
        .map_err(|e| format!("{}: not a font ({e})", path.display()))?;
    Ok(std::sync::Arc::new(bytes))
}

/// The index of the face named `full` (its full name) in the font file
/// `bytes`.
fn face_named(bytes: &[u8], full: &str) -> Option<u32> {
    use skrifa::MetadataProvider;
    let count = skrifa::raw::FileRef::new(bytes).ok()?.fonts().count();
    (0..count as u32).find(|&i| {
        skrifa::FontRef::from_index(bytes, i).is_ok_and(|f| {
            f.localized_strings(skrifa::string::StringId::FULL_NAME)
                .english_or_first()
                .is_some_and(|n| n.to_string() == full)
        })
    })
}

/// A face's cap height as a share of its size.
fn cap_share(bytes: &[u8], index: u32) -> Option<f32> {
    use skrifa::MetadataProvider;
    let f = skrifa::FontRef::from_index(bytes, index).ok()?;
    let m = f.metrics(
        skrifa::instance::Size::unscaled(),
        skrifa::instance::LocationRef::default(),
    );
    m.cap_height
        .filter(|_| m.units_per_em > 0)
        .map(|cap| cap / f32::from(m.units_per_em))
}

/// One face of the Mac's own fonts for each weight words are set in, at
/// font keys `words`, `words-value` and `words-semibold`: (font data per
/// key, its cap height share), or why it cannot be used.
type Faces = (Vec<egui::epaint::text::FontData>, Option<f32>);

/// Reads one of the Mac's typefaces from its fonts folder.
type ReadFaces = fn(&std::path::Path) -> Result<Faces, String>;

/// SF Pro: one variable font, at the weights words take and the optical
/// size of text (its smallest).
fn sf_pro(dir: &std::path::Path) -> Result<Faces, String> {
    variable_font(dir, "SFNS.ttf", None)
}

/// Segoe UI Variable: one variable font, at the weights words take and
/// its "Text" optical size (10.5), the one Windows sets its own words in.
fn segoe_ui_variable(dir: &std::path::Path) -> Result<Faces, String> {
    variable_font(dir, "SegUIVar.ttf", Some(10.5))
}

/// Segoe UI: its regular face for words and values, its semibold for
/// buttons and headings (it has no medium).
fn segoe_ui(dir: &std::path::Path) -> Result<Faces, String> {
    use egui::epaint::text::FontData;
    let regular = read_font(&dir.join("segoeui.ttf"))?;
    let semibold = read_font(&dir.join("seguisb.ttf"))?;
    let faces = vec![
        FontData::from_blob(regular.clone(), 0),
        FontData::from_blob(regular.clone(), 0),
        FontData::from_blob(semibold, 0),
    ];
    Ok((faces, cap_share(&regular, 0)))
}

/// A variable font `file` with a weight axis, at the weights words take;
/// at optical size `opsz` where it has that axis (kept inside its range),
/// or its smallest when `opsz` is None.
fn variable_font(dir: &std::path::Path, file: &str, opsz: Option<f32>) -> Result<Faces, String> {
    use egui::epaint::text::{FontData, FontTweak, VariationCoords};
    use skrifa::MetadataProvider;
    let bytes = read_font(&dir.join(file))?;
    let font = skrifa::FontRef::from_index(&bytes, 0).map_err(|e| format!("{file}: {e}"))?;
    let axis = |tag: &[u8; 4]| {
        font.axes()
            .iter()
            .find(|a| a.tag() == skrifa::Tag::new(tag))
    };
    if axis(b"wght").is_none() {
        return Err(format!("{file} has no weight axis"));
    }
    let opsz = axis(b"opsz").map(|a| match opsz {
        Some(o) => o.clamp(a.min_value(), a.max_value()),
        None => a.min_value(),
    });
    let faces = weights()
        .iter()
        .map(|&(_, _, weight)| {
            let coords = match opsz {
                Some(o) => VariationCoords::new([(b"wght", weight), (b"opsz", o)]),
                None => VariationCoords::new([(b"wght", weight)]),
            };
            FontData::from_blob(bytes.clone(), 0).tweak(FontTweak {
                coords,
                ..Default::default()
            })
        })
        .collect();
    Ok((faces, cap_share(&bytes, 0)))
}

/// Helvetica Neue: its regular face for words, its medium for values,
/// buttons and headings (it has no semibold, and its bold is too heavy
/// for a button).
fn helvetica_neue(dir: &std::path::Path) -> Result<Faces, String> {
    use egui::epaint::text::FontData;
    let bytes = read_font(&dir.join("HelveticaNeue.ttc"))?;
    let face = |name: &str| {
        face_named(&bytes, name).ok_or_else(|| format!("HelveticaNeue.ttc has no face {name:?}"))
    };
    let (regular, medium) = (face("Helvetica Neue")?, face("Helvetica Neue Medium")?);
    let faces = [regular, medium, medium]
        .into_iter()
        .map(|i| FontData::from_blob(bytes.clone(), i))
        .collect();
    Ok((faces, cap_share(&bytes, regular)))
}

/// egui's fonts with the words' typeface in front (words and labels at
/// 400, values and numbers at 500, buttons and headings at 600): the
/// Mac's SF Pro from `system`, else its Helvetica Neue, else Archivo from
/// `brand`; Archivo stays behind them for any letter they lack, and sets
/// the app's name (wide, 800) whatever the words are in. Also gives the
/// typeface chosen and why the ones before it were passed over. egui's
/// own monospace stays for its own use only: nothing in the app is set in
/// it (`ui_tests_polish::no_words_in_monospace`).
fn fonts(
    brand: Option<&std::path::Path>,
    system: Option<&std::path::Path>,
) -> (egui::FontDefinitions, Typeface, Vec<String>) {
    use egui::epaint::text::{FontData, FontTweak, VariationCoords};
    let mut defs = egui::FontDefinitions::default();
    let mut notes = Vec::new();
    let base = defs.families[&egui::FontFamily::Proportional].clone();
    for family in [semibold(), value_family(), display_family()] {
        defs.families.insert(family, base.clone());
    }
    let add = |defs: &mut egui::FontDefinitions, key: &str, family, data: FontData| {
        defs.font_data.insert(key.into(), data.into());
        defs.families
            .entry(family)
            .or_default()
            .insert(0, key.into());
    };
    let mut face = Typeface::Builtin;
    let mut cap = None;
    // Archivo is one variable font: its width and weight are chosen per
    // family, as the brand's product type sets them.
    match brand.map(|d| read_font(&d.join(archivo_file()))) {
        Some(Ok(archivo)) => {
            face = Typeface::Archivo;
            cap = cap_share(&archivo, 0);
            let wide = [("archivo-display", display_family(), 125.0, 800.0)];
            let words = weights().map(|(key, family, weight)| (key, family, 100.0, weight));
            for (key, family, width, weight) in words.into_iter().chain(wide) {
                let key = key.replace("words", "archivo");
                let tweak = FontTweak {
                    coords: VariationCoords::new([(b"wdth", width), (b"wght", weight)]),
                    ..Default::default()
                };
                add(
                    &mut defs,
                    &key,
                    family,
                    FontData::from_blob(archivo.clone(), 0).tweak(tweak),
                );
            }
        }
        Some(Err(e)) => notes.push(format!("Archivo not used: {e}")),
        None => {}
    }
    if let Some(dir) = system {
        for (typeface, read) in system_typefaces() {
            match read(dir) {
                Ok((faces, share)) => {
                    for ((key, family, _), data) in weights().into_iter().zip(faces) {
                        add(&mut defs, key, family, data);
                    }
                    face = typeface;
                    cap = share.or(cap);
                    break;
                }
                Err(e) => notes.push(format!("{} not used: {e}", typeface.name())),
            }
        }
    }
    if let Some(share) = cap {
        CAP_HEIGHT.store(share.to_bits(), std::sync::atomic::Ordering::Relaxed);
    }
    if let Ok(symbols) = std::fs::read(MAC_KEY_SYMBOLS) {
        let data = FontData::from_owned(symbols);
        defs.font_data.insert("mac-key-symbols".into(), data.into());
        for family in [egui::FontFamily::Proportional, value_family(), semibold()] {
            defs.families
                .entry(family)
                .or_default()
                .push("mac-key-symbols".into());
        }
    }
    (defs, face, notes)
}

/// Set the window's words in the first typeface that can be read (see
/// [`Typeface`]), and log which one and why the ones before it were
/// passed over.
pub fn install(ctx: &egui::Context) {
    let chosen = fonts(font_folder().as_deref(), Some(&system_fonts()));
    for note in &chosen.2 {
        log::info!("{note}");
    }
    log::info!("words set in {}", chosen.1.name());
    set_fonts(ctx, chosen);
}

#[cfg(test)]
mod tests {
    /// The brand's fonts are optional: without them, or with a file that
    /// is no font, egui's own fonts stand in and every family the theme
    /// names still exists.
    #[test]
    fn fonts_fall_back_when_missing_or_broken() {
        let dir = std::env::temp_dir().join(format!("rs-brand-fonts-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(super::archivo_file()), b"not a font").unwrap();
        std::fs::write(dir.join("SFNS.ttf"), b"not a font").unwrap();
        for (defs, face, _) in [
            super::fonts(None, None),
            super::fonts(Some(&dir), None),
            super::fonts(None, Some(&dir)),
        ] {
            assert!(!defs.font_data.contains_key("archivo"));
            assert!(!defs.font_data.contains_key("words"));
            assert!(!defs.families[&super::semibold()].is_empty());
            assert_eq!(face, super::Typeface::Builtin);
        }
        // Why each of the system's fonts was passed over is kept, for the log.
        let (_, _, notes) = super::fonts(None, Some(&dir));
        for (note, (face, _)) in notes.iter().zip(super::system_typefaces()) {
            assert!(
                note.starts_with(&format!("{} not used:", face.name())),
                "{note}"
            );
        }
        assert_eq!(notes.len(), 2);
        if cfg!(target_os = "macos") {
            assert!(notes[0].contains("not a font"), "{}", notes[0]);
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    /// Without the Mac's fonts, words are in the bundled Archivo, at every
    /// weight; tests always get Archivo, whatever the Mac has.
    #[test]
    fn archivo_without_the_macs_fonts() {
        let (defs, face, notes) = super::fonts(Some(&super::repo_fonts()), None);
        assert_eq!(face, super::Typeface::Archivo);
        assert!(notes.is_empty());
        for (key, family, _) in super::weights() {
            let key = key.replace("words", "archivo");
            assert_eq!(defs.families[&family][0], key);
        }
        assert_eq!(
            defs.families[&super::display_family()][0],
            "archivo-display"
        );
    }

    /// On a Mac, words are in its own SF Pro, read where macOS keeps it,
    /// with Archivo behind it and still setting the app's name.
    #[test]
    fn sf_pro_first_on_a_mac() {
        let dir = super::system_fonts();
        if !dir.join("SFNS.ttf").is_file() {
            return;
        }
        let (defs, face, _) = super::fonts(Some(&super::repo_fonts()), Some(&dir));
        assert_eq!(face, super::Typeface::SfPro);
        for (key, family, _) in super::weights() {
            assert_eq!(defs.families[&family][0], key);
            assert_eq!(defs.families[&family][1], key.replace("words", "archivo"));
        }
        assert_eq!(
            defs.families[&super::display_family()][0],
            "archivo-display"
        );
    }

    /// Helvetica Neue's faces are found by name in its collection.
    #[test]
    fn helvetica_neue_by_name() {
        let dir = super::system_fonts();
        if !dir.join("HelveticaNeue.ttc").is_file() {
            return;
        }
        let (faces, cap) = super::helvetica_neue(&dir).expect("Helvetica Neue");
        assert_eq!(faces.len(), 3);
        assert!(cap.is_some_and(|c| (0.6..0.8).contains(&c)));
    }

    /// On Windows 11, words are in its own Segoe UI Variable; on Windows
    /// 10 in Segoe UI; Archivo stays behind either and sets the app's name.
    #[cfg(windows)]
    #[test]
    fn segoe_first_on_windows() {
        let dir = super::system_fonts();
        let (defs, face, notes) = super::fonts(Some(&super::repo_fonts()), Some(&dir));
        let expected = if dir.join("SegUIVar.ttf").is_file() {
            super::Typeface::SegoeUiVariable
        } else {
            super::Typeface::SegoeUi
        };
        assert_eq!(face, expected, "{notes:?}");
        for (key, family, _) in super::weights() {
            assert_eq!(defs.families[&family][0], key);
            assert_eq!(defs.families[&family][1], key.replace("words", "archivo"));
        }
        assert_eq!(
            defs.families[&super::display_family()][0],
            "archivo-display"
        );
        let (faces, cap) = super::segoe_ui(&dir).expect("Segoe UI");
        assert_eq!(faces.len(), 3);
        assert!(cap.is_some_and(|c| (0.6..0.8).contains(&c)));
    }
}
