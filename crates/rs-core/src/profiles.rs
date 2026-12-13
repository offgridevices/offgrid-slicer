//! Printer and resin profiles on disk: built-in list, JSON save/load,
//! validation and the per-user configuration folder.
//!
//! Files are pretty-printed JSON of [`PrinterProfile`] / [`ResinProfile`].
//! Missing fields take default values (so files written by older versions
//! keep loading); unknown fields are rejected, which also stops a printer
//! file from being loaded as a resin and vice versa. Every load and save
//! validates the profile, so a file on disk is always usable for slicing.

use std::fmt;
use std::path::{Path, PathBuf};

use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::limits::{self as lim, Limit};
use crate::printer::PrinterProfile;
use crate::resin::{ResinProfile, StageSettings, fixture_abs_like_v3_black_50um};

/// Name of the application's folder inside the platform configuration folder.
pub const APP_FOLDER: &str = "OffGrid Slicer";
/// The folder's name before the app was renamed (Resin Slicer). Its
/// contents are copied over once by [`carry_over`] and it is left as it was.
pub const OLD_APP_FOLDER: &str = "Resin Slicer";
/// The iCloud Drive library folder's name before the rename. A library kept
/// there stays there (other Macs sync it).
pub const OLD_ICLOUD_LIBRARY: &str = "Resin Slicer Library";

/// What [`carry_over`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CarriedOver {
    /// Nothing: the new folder exists already, or there is no old one.
    Nothing,
    /// The old folder's files were copied into the new one (count).
    Copied(usize),
}

/// Copy everything in `old` into `new`, once: only when `new` does not
/// exist yet and `old` is a folder. Files and folders are copied; anything
/// else (the agent socket, links) is left out. The copy goes into a
/// temporary folder beside `new` first and is renamed into place in one
/// step, so a failed copy leaves no half-filled `new`. `old` is never
/// changed.
pub fn carry_over(old: &Path, new: &Path) -> std::io::Result<CarriedOver> {
    if std::fs::symlink_metadata(new).is_ok() || !std::fs::metadata(old).is_ok_and(|m| m.is_dir()) {
        return Ok(CarriedOver::Nothing);
    }
    let name = new
        .file_name()
        .map_or_else(Default::default, |n| n.to_string_lossy().into_owned());
    let temp = new.with_file_name(format!(".{name}.carrying-{}", std::process::id()));
    let copied = copy_tree(old, &temp).and_then(|n| {
        std::fs::rename(&temp, new)?;
        Ok(n)
    });
    match copied {
        Ok(n) => Ok(CarriedOver::Copied(n)),
        Err(e) => {
            let _ = std::fs::remove_dir_all(&temp);
            // Another copy of the app carried it over at the same moment.
            if std::fs::symlink_metadata(new).is_ok() {
                return Ok(CarriedOver::Nothing);
            }
            Err(e)
        }
    }
}

/// Copy the files and folders under `from` into a new folder `to`; the
/// number of files copied.
fn copy_tree(from: &Path, to: &Path) -> std::io::Result<usize> {
    std::fs::create_dir(to)?;
    let mut files = 0;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        let target = to.join(entry.file_name());
        if kind.is_dir() {
            files += copy_tree(&entry.path(), &target)?;
        } else if kind.is_file() {
            std::fs::copy(entry.path(), &target)?;
            files += 1;
        }
    }
    Ok(files)
}

/// An environment variable that names a folder, when it is set and not empty.
pub fn env_dir(name: &str) -> Option<PathBuf> {
    std::env::var_os(name)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

/// The user's home folder: `HOME`, or on Windows `USERPROFILE` (Windows
/// does not set `HOME`; Git Bash does, so `USERPROFILE` comes first there).
pub fn home_dir() -> Option<PathBuf> {
    if cfg!(windows) {
        return env_dir("USERPROFILE").or_else(|| env_dir("HOME"));
    }
    env_dir("HOME")
}

/// Per-user configuration folder:
/// `~/Library/Application Support/OffGrid Slicer` on macOS,
/// `%APPDATA%\OffGrid Slicer` on Windows (only that user can open it),
/// `$XDG_CONFIG_HOME/OffGrid Slicer` (or `~/.config/OffGrid Slicer`) elsewhere.
/// `None` when the home folder is unknown.
pub fn config_dir() -> Option<PathBuf> {
    if cfg!(windows) {
        return env_dir("APPDATA").map(|d| d.join(APP_FOLDER));
    }
    let home = home_dir();
    if cfg!(target_os = "macos") {
        return home.map(|h| h.join("Library/Application Support").join(APP_FOLDER));
    }
    std::env::var_os("XDG_CONFIG_HOME")
        .filter(|d| !d.is_empty())
        .map(PathBuf::from)
        .or_else(|| home.map(|h| h.join(".config")))
        .map(|d| d.join(APP_FOLDER))
}

/// Folder holding the user's printer profiles (`<config>/printers`).
pub fn printers_dir() -> Option<PathBuf> {
    config_dir().map(|d| d.join("printers"))
}

/// Folder holding the user's resin profiles (`<config>/resins`).
pub fn resins_dir() -> Option<PathBuf> {
    config_dir().map(|d| d.join("resins"))
}

/// Built-in printers. The Elegoo ones read GOO V3 files (the Jupiter 2 GOO
/// V5, the first Mars Chitu `.cbddlp`, the Mars 2, C and Pro family classic
/// CTB) and share the
/// Saturn 4 Ultra's settings model; tilt-release printers are the ones
/// whose GOO files take tilt settings. The Prusa SL1 and SL1S (model codes `SL1`, `SL1S`)
/// read Prusa's own archive instead; their screens are from Prusa's
/// published specifications (47.25 µm and 50 µm pixels, upright). The
/// Creality Halot printers read `.cxdlp`; their screens follow Creality's
/// published sizes (the Mage's image is mirrored left to right). The
/// Longer Orange printers read `.lgs` files, their images mirrored left to
/// right.
pub fn builtin_printers() -> Vec<PrinterProfile> {
    let p = PrinterProfile::from_pixel_pitch;
    vec![
        PrinterProfile::elegoo_saturn_4_ultra(),
        p(
            "Elegoo Saturn 4 Ultra 16K",
            "esat4u16k",
            [15120, 6230],
            [211.68, 118.37, 220.0],
            [false, true],
            true,
        ),
        p(
            "Elegoo Saturn 4",
            "esat4",
            [11520, 5120],
            [218.88, 122.88, 220.0],
            [false, true],
            false,
        ),
        p(
            "Elegoo Saturn 3 Ultra",
            "esat3u",
            [11520, 5120],
            [218.88, 122.88, 260.0],
            [true, false],
            false,
        ),
        p(
            "Elegoo Saturn 3",
            "esat3",
            [11520, 5120],
            [218.88, 122.88, 249.7],
            [true, false],
            false,
        ),
        p(
            "Elegoo Jupiter SE",
            "ejupse",
            [5448, 3064],
            [277.848, 156.264, 300.0],
            [true, false],
            false,
        ),
        p(
            "Elegoo Mars 5 Ultra",
            "em5u",
            [8520, 4320],
            [153.36, 77.76, 165.0],
            [false, true],
            true,
        ),
        p(
            "Elegoo Mars 5",
            "em5",
            [4098, 2560],
            [143.43, 89.6, 150.0],
            [false, true],
            false,
        ),
        p(
            "Elegoo Mars 4 Ultra",
            "em4u",
            [8520, 4320],
            [153.36, 77.76, 165.0],
            [true, false],
            false,
        ),
        p(
            "Elegoo Mars 4",
            "em4msla",
            [8520, 4320],
            [153.36, 77.76, 175.0],
            [true, false],
            false,
        ),
        p(
            "Elegoo Mars 4 Max",
            "em4m",
            [5760, 3600],
            [195.84, 122.4, 150.0],
            [true, false],
            false,
        ),
        p(
            "Elegoo Mars 4 DLP",
            "em4",
            [2560, 1440],
            [132.8, 74.7, 150.0],
            [true, false],
            false,
        ),
        p(
            "Elegoo Jupiter 2",
            "ejup2",
            [15120, 6230],
            [302.4, 161.98, 300.0],
            [true, false],
            false,
        )
        .reading("goo5"),
        p(
            "Elegoo Mars",
            "emrs",
            [2560, 1440],
            [120.96, 68.04, 155.0],
            [false, false],
            false,
        )
        .reading("cbddlp"),
        // The computer drives it over USB (Print over USB) or it prints
        // from a CWS file.
        p(
            "Wanhao D7",
            "wd7",
            [2560, 1440],
            [120.96, 68.04, 180.0],
            [false, false],
            false,
        )
        .reading("cws"),
        p(
            "Wanhao D8",
            "wd8",
            [2560, 1600],
            [192.0, 120.0, 180.0],
            [false, false],
            false,
        )
        .reading("wh"),
        p(
            "Elegoo Mars 2",
            "emrs2",
            [2560, 1620],
            [130.56, 82.62, 150.0],
            [false, false],
            false,
        )
        .reading("ctb"),
        p(
            "Elegoo Mars 2 Pro",
            "emrs2p",
            [2560, 1620],
            [130.56, 82.62, 160.0],
            [false, false],
            false,
        )
        .reading("ctb"),
        p(
            "Elegoo Mars C",
            "emrsc",
            [2560, 1440],
            [120.96, 68.04, 150.0],
            [false, false],
            false,
        )
        .reading("ctb"),
        p(
            "Elegoo Mars Pro",
            "emrsp",
            [2560, 1440],
            [120.96, 68.04, 150.0],
            [false, false],
            false,
        )
        .reading("ctb"),
        p(
            "Elegoo Mars Pro FHD",
            "emrsp-fhd",
            [1920, 1080],
            [120.96, 68.04, 150.0],
            [false, false],
            false,
        )
        .reading("ctb"),
        p(
            "Elegoo Mars RGB V2",
            "emrs-screen",
            [2560, 1440],
            [120.96, 68.04, 155.0],
            [false, false],
            false,
        )
        .reading("ctb3"),
        p(
            "Elegoo Mars (mono)",
            "emrs-fhd",
            [1920, 1080],
            [120.96, 68.04, 155.0],
            [false, false],
            false,
        )
        .reading("cbddlp"),
        p(
            "Prusa SL1",
            "SL1",
            [1440, 2560],
            [68.04, 120.96, 150.0],
            [true, false],
            true,
        )
        .reading("sl1"),
        p(
            "Prusa SL1S Speed",
            "SL1S",
            [1620, 2560],
            [81.0, 128.0, 150.0],
            [true, false],
            true,
        )
        .reading("sl1s"),
        p(
            "Creality Halot One",
            "CL-60",
            [1620, 2560],
            [81.0, 128.0, 160.0],
            [false, false],
            false,
        )
        .reading("cxdlp"),
        p(
            "Creality Halot One Pro",
            "CL-70",
            [2560, 2400],
            [130.56, 122.4, 160.0],
            [false, false],
            false,
        )
        .reading("cxdlp"),
        p(
            "Creality Halot One Plus",
            "CL-79",
            [4320, 2560],
            [172.8, 102.4, 160.0],
            [false, false],
            false,
        )
        .reading("cxdlp"),
        p(
            "Creality Halot Sky",
            "CL-89",
            [3840, 2400],
            [192.0, 120.0, 200.0],
            [false, false],
            false,
        )
        .reading("cxdlp"),
        p(
            "Creality Halot Lite",
            "CL-89L",
            [3840, 2400],
            [192.0, 120.0, 200.0],
            [false, false],
            false,
        )
        .reading("cxdlp"),
        p(
            "Creality Halot Sky Plus",
            "CL-92",
            [5760, 3600],
            [198.14, 123.84, 210.0],
            [false, false],
            false,
        )
        .reading("cxdlp"),
        p(
            "Creality Halot Ray",
            "CL925",
            [5760, 3600],
            [198.14, 123.84, 210.0],
            [false, false],
            false,
        )
        .reading("cxdlp"),
        p(
            "Creality Halot Mage",
            "CL-103L",
            [7680, 4320],
            [228.096, 128.304, 230.0],
            [true, false],
            false,
        )
        .reading("cxdlpv4"),
        p(
            "Creality Halot Mage Pro",
            "CL-103",
            [7680, 4320],
            [228.096, 128.304, 230.0],
            [true, false],
            false,
        )
        .reading("cxdlpv4"),
        p(
            "Creality Halot Max",
            "CL-133",
            [3840, 2160],
            [293.76, 165.24, 300.0],
            [false, false],
            false,
        )
        .reading("cxdlp"),
        p(
            "Longer Orange 10",
            "lgs10",
            [480, 854],
            [55.44, 98.64, 140.0],
            [true, false],
            false,
        )
        .reading("lgs"),
        p(
            "Longer Orange 30",
            "lgs30",
            [1440, 2560],
            [68.04, 120.96, 170.0],
            [true, false],
            false,
        )
        .reading("lgs30"),
        p(
            "Longer Orange 120",
            "lgs120",
            [1440, 2560],
            [68.04, 120.96, 150.0],
            [true, false],
            false,
        )
        .reading("lgs120"),
        p(
            "Anycubic Photon Mono M7 Pro",
            "pwsz",
            [13312, 5120],
            [223.642, 126.976, 230.0],
            [true, false],
            false,
        )
        .reading("pwsz"),
        p(
            "Anycubic Photon Mono M7",
            "pm7",
            [13312, 5120],
            [223.642, 126.976, 230.0],
            [true, false],
            false,
        )
        .reading("pm7"),
        p(
            "Anycubic Photon Mono M7 Max",
            "pm7m",
            [6480, 3600],
            [298.08, 165.6, 300.0],
            [true, false],
            false,
        )
        .reading("pm7m"),
        p(
            "Anycubic Photon Mono 4 Ultra",
            "pm4u",
            [9024, 5120],
            [153.408, 87.04, 165.0],
            [true, false],
            false,
        )
        .reading("pm4u"),
        p(
            "Anycubic Photon P1",
            "pp1",
            [13312, 5120],
            [223.642, 126.976, 230.0],
            [true, false],
            false,
        )
        .reading("pp1"),
        p(
            "Anycubic Photon P1 Max",
            "pp1m",
            [11520, 8640],
            [285.696, 214.272, 300.0],
            [true, false],
            false,
        )
        .reading("pp1m"),
        p(
            "Anet N4",
            "n4",
            [1440, 2560],
            [68.04, 120.96, 135.0],
            [true, false],
            false,
        )
        .reading("n4"),
        p(
            "Anet N7",
            "n7",
            [2560, 1600],
            [192.0, 120.0, 300.0],
            [true, false],
            false,
        )
        .reading("n7"),
        p(
            "Uniformation GKone",
            "jxs",
            [4920, 2880],
            [221.4, 129.6, 245.0],
            [false, true],
            false,
        )
        .reading("jxs"),
        p(
            "Emake3D Galaxy 1",
            "qdt",
            [8000, 4000],
            [400.0, 200.0, 400.0],
            [true, false],
            false,
        )
        .reading("qdt"),
        // Phrozen's Revo printers read `.prz`; their screens are Phrozen's
        // published sizes (pixels and millimetres, or pixels × pixel size
        // for the plain Revo), their images mirrored left to right. They are
        // reached by USB stick, or as set up under Other network printers.
        phrozen(p(
            PHROZEN_REVO_16K_MAX,
            "psmarev16kmax",
            [15104, 6230],
            [302.4, 161.98, 300.0],
            [true, false],
            false,
        )),
        phrozen(p(
            PHROZEN_REVO_16K,
            "psmarev16k",
            [15120, 6230],
            [211.68, 118.37, 235.0],
            [true, false],
            false,
        )),
        phrozen(p(
            PHROZEN_REVO_14K,
            "psmarev",
            [13320, 5120],
            [223.776, 126.976, 235.0],
            [true, false],
            false,
        )),
    ]
}

/// The Phrozen Sonic Mighty Revo 16K MAX's name: its full name is one
/// letter past what a print file holds, so Phrozen's own short form.
pub const PHROZEN_REVO_16K_MAX: &str = "Phrozen Sonic Mighty Revo MAX";
/// The Phrozen Sonic Mighty Revo 16K's name.
pub const PHROZEN_REVO_16K: &str = "Phrozen Sonic Mighty Revo 16K";
/// The plain Phrozen Sonic Mighty Revo's name: Phrozen sells it as the
/// "Sonic Mighty Revo 14K".
pub const PHROZEN_REVO_14K: &str = "Phrozen Sonic Mighty Revo 14K";

/// A Phrozen printer: it reads `.prz`, and is not sent files by Elegoo's
/// protocol.
fn phrozen(p: PrinterProfile) -> PrinterProfile {
    PrinterProfile {
        network: crate::printer::Network::Other,
        ..p.reading("prz")
    }
}

/// Built-in resin profiles: for the Saturn 4 Ultra, a default profile, an
/// "Elegoo ABS-Like V3 Black" sample profile and Elegoo's recommended settings for its ABS-Like
/// Resin 3.0 Black; for each Phrozen Revo, Phrozen's. A maker's own
/// settings are `official`: the printer's recommended starting point.
pub fn builtin_resins() -> Vec<ResinProfile> {
    vec![
        ResinProfile::elegoo_saturn_4_ultra_default(),
        fixture_abs_like_v3_black_50um(),
        ResinProfile::elegoo_abs_like_3_black_saturn_4_ultra(),
        // Phrozen's own settings for each Revo (phrozen3d.com, resin
        // profile pages for each printer).
        ResinProfile::phrozen_aqua_8k_gray(
            PHROZEN_REVO_16K_MAX,
            (8, 16.0),
            10,
            0.9,
            3.0,
            "Phrozen: bottom 16 ± 2 s, normal 0.9 ± 0.1 s",
        ),
        ResinProfile::phrozen_aqua_8k_gray(
            PHROZEN_REVO_16K,
            (6, 20.0),
            6,
            1.7,
            3.0,
            "Phrozen: bottom 20 ± 5 s, normal 1.7 ± 0.5 s",
        ),
        ResinProfile::phrozen_aqua_8k_gray(
            PHROZEN_REVO_14K,
            (6, 35.0),
            6,
            2.0,
            3.0,
            "Phrozen: bottom 35 ± 5 s, normal 2 ± 0.3 s, rest 3 ± 1 s",
        ),
    ]
}

/// One out-of-range or inconsistent setting.
#[derive(Debug, Clone, PartialEq)]
pub struct FieldError {
    /// Field path as in the JSON file, e.g. `normal.exposure_s`.
    pub field: String,
    /// What is wrong and what is allowed.
    pub message: String,
}

impl fmt::Display for FieldError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.field, self.message)
    }
}

/// Why a profile could not be loaded, saved or used.
#[derive(Debug)]
pub enum ProfileError {
    Io {
        path: PathBuf,
        error: std::io::Error,
    },
    /// The file is not valid JSON for this kind of profile.
    Parse {
        path: PathBuf,
        line: usize,
        column: usize,
        message: String,
    },
    /// The values are out of range or inconsistent.
    Invalid(Vec<FieldError>),
}

impl fmt::Display for ProfileError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io { path, error } => write!(f, "{}: {error}", path.display()),
            Self::Parse {
                path,
                line,
                column,
                message,
            } => write!(f, "{}:{line}:{column}: {message}", path.display()),
            Self::Invalid(errors) => {
                write!(f, "invalid profile:")?;
                for e in errors {
                    write!(f, "\n  {e}")?;
                }
                Ok(())
            }
        }
    }
}

impl std::error::Error for ProfileError {}

/// Collects range problems with consistent wording.
struct Checker {
    errors: Vec<FieldError>,
}

impl Checker {
    fn new() -> Self {
        Self { errors: Vec::new() }
    }

    fn fail(&mut self, field: &str, message: String) {
        self.errors.push(FieldError {
            field: field.into(),
            message,
        });
    }

    /// `v` must be finite and within `limit`.
    fn range(&mut self, field: &str, v: f64, limit: Limit, unit: &str) {
        if !limit.contains(v) {
            let (lo, hi) = (limit.min, limit.max);
            self.fail(
                field,
                format!("{v} {unit} is out of range (allowed {lo} to {hi} {unit})"),
            );
        }
    }

    fn range_u32(&mut self, field: &str, v: u32, limit: Limit) {
        if !limit.contains(f64::from(v)) {
            let (lo, hi) = (limit.min, limit.max);
            self.fail(field, format!("{v} is out of range (allowed {lo} to {hi})"));
        }
    }

    fn text(&mut self, field: &str, v: &str, max_bytes: usize, required: bool) {
        if required && v.trim().is_empty() {
            self.fail(field, "must not be empty".into());
        }
        if v.len() > max_bytes {
            self.fail(
                field,
                format!(
                    "is too long for the print file: use at most {max_bytes} letters \
                     (an accented letter or a symbol counts as two to four)"
                ),
            );
        }
    }

    fn finish(self) -> Result<(), ProfileError> {
        if self.errors.is_empty() {
            Ok(())
        } else {
            Err(ProfileError::Invalid(self.errors))
        }
    }
}

impl PrinterProfile {
    /// Check that the profile can be sliced for and written to a GOO file.
    pub fn validate(&self) -> Result<(), ProfileError> {
        let mut c = Checker::new();
        c.text("name", &self.name, 32, true);
        // GOO stores the resolution as 16-bit numbers.
        c.range_u32("resolution_x", self.resolution_x, lim::RESOLUTION_PX);
        c.range_u32("resolution_y", self.resolution_y, lim::RESOLUTION_PX);
        c.range("size_x_mm", self.size_x_mm, lim::PRINTER_SIZE_MM, "mm");
        c.range("size_y_mm", self.size_y_mm, lim::PRINTER_SIZE_MM, "mm");
        c.range("size_z_mm", self.size_z_mm, lim::PRINTER_SIZE_MM, "mm");
        if self.resolution_x > 0 && self.resolution_y > 0 {
            for (field, um) in [
                ("size_x_mm", self.pixel_size_x_mm() * 1000.0),
                ("size_y_mm", self.pixel_size_y_mm() * 1000.0),
            ] {
                if um.is_finite() && !lim::PIXEL_UM.contains(um) {
                    c.fail(
                        field,
                        format!(
                            "gives a pixel size of {um:.3} µm; expected 1 to 1000 µm \
                             (is the size in millimetres?)"
                        ),
                    );
                }
            }
        }
        if self.rotate_image {
            c.fail(
                "rotate_image",
                "rotated screens are not supported (GOO printers use unrotated images)".into(),
            );
        }
        if self.lcd_mask.enabled
            && let Err(e) = self.lcd_mask.validate()
        {
            c.fail("lcd_mask", e);
        }
        c.finish()
    }
}

impl ResinProfile {
    /// Check every setting against the range a printer can execute.
    pub fn validate(&self) -> Result<(), ProfileError> {
        let mut c = Checker::new();
        // The GOO header's profile name field is 32 bytes; longer names are
        // shortened there, which is harmless, so only the currency is checked.
        c.text("currency", &self.currency, 8, false);
        c.range_u32(
            "bottom_layer_count",
            self.bottom_layer_count,
            lim::LAYER_COUNT,
        );
        c.range_u32(
            "transition_layer_count",
            self.transition_layer_count,
            lim::LAYER_COUNT,
        );
        check_stage(&mut c, "bottom", &self.bottom);
        check_stage(&mut c, "normal", &self.normal);
        if self.normal.exposure_s <= 0.0 {
            c.fail("normal.exposure_s", "must be more than 0 s".into());
        }
        // Each range as the normal layers it makes, its changes included.
        for (i, r) in self.height_ranges.iter().enumerate() {
            let at = format!("height_ranges[{i}]");
            c.range(
                &format!("{at}.from_mm"),
                r.from_mm,
                lim::FROM_HEIGHT_MM,
                "mm",
            );
            if r.exposure_s < lim::RANGE_EXPOSURE_S.min {
                c.fail(
                    &format!("{at}.exposure_s"),
                    format!("must be at least {} s", lim::RANGE_EXPOSURE_S.min),
                );
            }
            check_stage(&mut c, &at, &r.stage(&self.normal));
        }
        c.range("price", self.price, lim::PRICE, "");
        c.range("price_unit_ml", self.price_unit_ml, lim::BOTTLE_ML, "ml");
        for (field, v) in [
            ("shrink_x_pct", self.shrink_x_pct),
            ("shrink_y_pct", self.shrink_y_pct),
            ("shrink_z_pct", self.shrink_z_pct),
        ] {
            c.range(field, v, lim::SHRINK_PCT, "%");
        }
        c.finish()
    }
}

fn check_stage(c: &mut Checker, stage: &str, s: &StageSettings) {
    let f = |name: &str| format!("{stage}.{name}");
    c.range(
        &f("layer_height_um"),
        s.layer_height_um,
        lim::LAYER_HEIGHT_UM,
        "µm",
    );
    c.range(&f("exposure_s"), s.exposure_s, lim::EXPOSURE_S, "s");
    for (name, v) in [
        ("light_off_delay_s", s.light_off_delay_s),
        ("wait_before_lift_s", s.wait_before_lift_s),
        ("wait_after_lift_s", s.wait_after_lift_s),
        ("wait_after_retract_s", s.wait_after_retract_s),
    ] {
        c.range(&f(name), v, lim::WAIT_S, "s");
    }
    for (dist, speed, d, v) in [
        (
            "lift_mm",
            "lift_speed_mm_min",
            s.lift_mm,
            s.lift_speed_mm_min,
        ),
        (
            "lift2_mm",
            "lift2_speed_mm_min",
            s.lift2_mm,
            s.lift2_speed_mm_min,
        ),
        (
            "retract_mm",
            "retract_speed_mm_min",
            s.retract_mm,
            s.retract_speed_mm_min,
        ),
        (
            "retract2_mm",
            "retract2_speed_mm_min",
            s.retract2_mm,
            s.retract2_speed_mm_min,
        ),
    ] {
        c.range(&f(dist), d, lim::MOVE_MM, "mm");
        c.range(&f(speed), v, lim::SPEED_MM_MIN, "mm/min");
        if d > 0.0 && v <= 0.0 {
            c.fail(
                &f(speed),
                format!("must be more than 0 mm/min because {} is {d} mm", f(dist)),
            );
        }
    }
    let (up, down) = (s.total_lift_mm(), s.total_retract_mm());
    if (up - down).abs() > 1e-6 {
        c.fail(
            &f("retract_mm"),
            format!(
                "lift moves add up to {up} mm but retract moves to {down} mm; they must be \
                 equal (set retract_mm to {} mm)",
                (up - s.retract2_mm).max(0.0)
            ),
        );
    }
    c.range(&f("pwm_percent"), s.pwm_percent, lim::LIGHT_PCT, "%");
    c.range(
        &f("xy_compensation_mm"),
        s.xy_compensation_mm,
        lim::XY_COMPENSATION_MM,
        "mm",
    );
    c.range(
        &f("compensation_grey_pct"),
        s.compensation_grey_pct,
        lim::GREY_PCT,
        "%",
    );
}

fn to_json<T: Serialize>(value: &T) -> String {
    let mut s = serde_json::to_string_pretty(value).expect("profiles always serialise");
    s.push('\n');
    s
}

fn from_json<T: DeserializeOwned>(path: &Path, text: &str) -> Result<T, ProfileError> {
    serde_json::from_str(text).map_err(|e| ProfileError::Parse {
        path: path.to_path_buf(),
        line: e.line(),
        column: e.column(),
        message: e.to_string(),
    })
}

/// Write `text` next to `path` and rename it into place, so a crash never
/// leaves a half-written profile. Creates missing parent folders.
fn write_atomic(path: &Path, text: &str) -> Result<(), ProfileError> {
    let io = |error| ProfileError::Io {
        path: path.to_path_buf(),
        error,
    };
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir).map_err(io)?;
    }
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    std::fs::write(&tmp, text).map_err(io)?;
    std::fs::rename(&tmp, path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        io(e)
    })
}

fn read(path: &Path) -> Result<String, ProfileError> {
    std::fs::read_to_string(path).map_err(|error| ProfileError::Io {
        path: path.to_path_buf(),
        error,
    })
}

impl PrinterProfile {
    pub fn to_json(&self) -> String {
        to_json(self)
    }

    /// Parse and validate a printer profile; `origin` names the source in
    /// errors. Other fields may be left out, but not the screen and build
    /// size: a printer without them would quietly get another's.
    pub fn from_json(origin: &Path, text: &str) -> Result<Self, ProfileError> {
        let p: Self = from_json(origin, text)?;
        let given: serde_json::Value = from_json(origin, text)?;
        let missing: Vec<&str> = Self::REQUIRED
            .iter()
            .copied()
            .filter(|k| given.get(k).is_none())
            .collect();
        if !missing.is_empty() {
            return Err(ProfileError::Parse {
                path: origin.to_path_buf(),
                line: 1,
                column: 1,
                message: format!(
                    "a printer profile must give {}; missing: {}",
                    Self::REQUIRED.join(", "),
                    missing.join(", ")
                ),
            });
        }
        p.validate()?;
        Ok(p)
    }

    /// Fields every printer profile file must give.
    pub const REQUIRED: [&str; 5] = [
        "resolution_x",
        "resolution_y",
        "size_x_mm",
        "size_y_mm",
        "size_z_mm",
    ];

    pub fn load(path: &Path) -> Result<Self, ProfileError> {
        Self::from_json(path, &read(path)?)
    }

    /// Validate, then write the profile as JSON.
    pub fn save(&self, path: &Path) -> Result<(), ProfileError> {
        self.validate()?;
        write_atomic(path, &self.to_json())
    }
}

impl ResinProfile {
    pub fn to_json(&self) -> String {
        to_json(self)
    }

    /// Parse and validate a resin profile; `origin` names the source in errors.
    pub fn from_json(origin: &Path, text: &str) -> Result<Self, ProfileError> {
        let r: Self = from_json(origin, text)?;
        r.validate()?;
        Ok(r)
    }

    pub fn load(path: &Path) -> Result<Self, ProfileError> {
        Self::from_json(path, &read(path)?)
    }

    /// Validate, then write the profile as JSON.
    pub fn save(&self, path: &Path) -> Result<(), ProfileError> {
        self.validate()?;
        write_atomic(path, &self.to_json())
    }
}

/// A file name for a profile called `name`: letters, digits, spaces, `-`,
/// `_` and `.` are kept, anything else becomes `_`; `.json` is appended.
pub fn file_name_for(name: &str) -> String {
    let mut s: String = name
        .trim()
        .chars()
        .map(|ch| {
            if ch.is_alphanumeric() || matches!(ch, ' ' | '-' | '_' | '.') {
                ch
            } else {
                '_'
            }
        })
        .collect();
    let s_trim = s.trim_start_matches('.');
    if s_trim.is_empty() {
        s = "profile".into();
    } else {
        s = s_trim.to_string();
    }
    s.push_str(".json");
    s
}

/// Every `*.json` file in `dir`, sorted by file name, with its load result.
/// A missing folder gives an empty list.
pub fn load_all<T>(
    dir: &Path,
    load: impl Fn(&Path) -> Result<T, ProfileError>,
) -> Vec<(PathBuf, Result<T, ProfileError>)> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut paths: Vec<PathBuf> = entries
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|e| e == "json") && p.is_file())
        .collect();
    paths.sort();
    paths
        .into_iter()
        .map(|p| {
            let r = load(&p);
            (p, r)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let d =
            std::env::temp_dir().join(format!("rs-core-profiles-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn the_old_folder_is_copied_once_and_kept() {
        let root = scratch("carry");
        let old = root.join(OLD_APP_FOLDER);
        let new = root.join(APP_FOLDER);
        std::fs::create_dir_all(old.join("resins")).unwrap();
        std::fs::write(old.join("preferences.json"), "{}").unwrap();
        std::fs::write(old.join("resins/a.json"), "a").unwrap();
        #[cfg(unix)]
        let _sock = std::os::unix::net::UnixListener::bind(old.join("agent.sock")).unwrap();

        assert_eq!(carry_over(&old, &new).unwrap(), CarriedOver::Copied(2));
        assert_eq!(
            std::fs::read_to_string(new.join("resins/a.json")).unwrap(),
            "a"
        );
        assert!(!new.join("agent.sock").exists());
        // The old folder is left as it was.
        assert_eq!(
            std::fs::read_to_string(old.join("preferences.json")).unwrap(),
            "{}"
        );
        // No temporary folder is left beside it.
        let left: Vec<_> = std::fs::read_dir(&root)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(left.len(), 2, "{left:?}");

        // Once the new folder exists it is never touched again.
        std::fs::write(new.join("preferences.json"), "mine").unwrap();
        std::fs::write(old.join("preferences.json"), "older").unwrap();
        assert_eq!(carry_over(&old, &new).unwrap(), CarriedOver::Nothing);
        assert_eq!(
            std::fs::read_to_string(new.join("preferences.json")).unwrap(),
            "mine"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn no_old_folder_or_a_failed_copy_changes_nothing() {
        let root = scratch("carry-none");
        std::fs::create_dir_all(&root).unwrap();
        let new = root.join(APP_FOLDER);
        assert_eq!(
            carry_over(&root.join(OLD_APP_FOLDER), &new).unwrap(),
            CarriedOver::Nothing
        );
        assert!(!new.exists());
        // A file where the old folder should be is not a folder to copy.
        std::fs::write(root.join(OLD_APP_FOLDER), "x").unwrap();
        assert_eq!(
            carry_over(&root.join(OLD_APP_FOLDER), &new).unwrap(),
            CarriedOver::Nothing
        );
        // A copy that cannot be made (the new folder's parent is missing)
        // fails, leaves the old folder, and leaves no new or temporary one.
        let old = root.join("old");
        std::fs::create_dir_all(&old).unwrap();
        std::fs::write(old.join("p.json"), "p").unwrap();
        let unreachable = root.join("missing/OffGrid Slicer");
        assert!(carry_over(&old, &unreachable).is_err());
        assert!(!unreachable.exists());
        assert_eq!(std::fs::read_to_string(old.join("p.json")).unwrap(), "p");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn builtins_are_valid() {
        for p in builtin_printers() {
            p.validate().unwrap_or_else(|e| panic!("{}: {e}", p.name));
        }
        for r in builtin_resins() {
            r.validate().unwrap_or_else(|e| panic!("{}: {e}", r.name));
        }
        let prusa = builtin_printers();
        let sl1 = prusa.iter().find(|p| p.model_code == "SL1").unwrap();
        assert!((sl1.pixel_size_x_mm() - 0.04725).abs() < 1e-9);
        let p = &builtin_printers()[1];
        assert!((p.pixel_size_x_mm() - 0.014).abs() < 1e-9);
        assert!((p.pixel_size_y_mm() - 0.019).abs() < 1e-9);
    }

    /// Elegoo's recommended ABS-Like Resin 3.0 Black settings for the
    /// Saturn 4 Ultra, as Elegoo publishes them: the middle of each range,
    /// the ranges and the source in the note, the tilt printer's own
    /// release; the layer counts, not Elegoo's, are said to be so. The
    /// owner's own profile stays as it was.
    #[test]
    fn elegoo_abs_like_3_black_is_elegoos_settings() {
        let resins = builtin_resins();
        let makers: Vec<_> = resins
            .iter()
            .filter(|r| r.official && r.printer == "Elegoo Saturn 4 Ultra")
            .collect();
        assert_eq!(makers.len(), 1, "one recommended starting point");
        let r = makers[0];
        assert_eq!(
            r.identity(),
            "Elegoo ABS-Like Resin 3.0 Black 50 µm, Elegoo Saturn 4 Ultra"
        );
        assert_eq!((r.bottom.exposure_s, r.normal.exposure_s), (32.5, 2.75));
        assert_eq!((r.bottom_layer_count, r.transition_layer_count), (4, 6));
        for s in [&r.bottom, &r.normal] {
            assert_eq!(s.layer_height_um, 50.0);
            assert_eq!(s.wait_after_retract_s, 1.0);
        }
        assert!(!r.lift_retract_enabled, "the tilt printer's own release");
        for said in [
            "Elegoo recommended",
            "wiki.elegoo.com/en/resin-settings",
            "bottom 30–35 s",
            "normal 2.5–3 s",
            "layer 0.05 mm",
            "rest after retract 1 s",
            "4 bottom and 6 transition layers are not from Elegoo",
        ] {
            assert!(r.comment.contains(said), "{said:?} not in {:?}", r.comment);
        }
        r.validate().unwrap();
        // The owner's own profile is unchanged and stays a profile of its own.
        let own = fixture_abs_like_v3_black_50um();
        assert!(resins.contains(&own) && !own.official);
        assert_ne!(own.identity(), r.identity());
    }

    /// The Phrozen Revo printers and Phrozen's Aqua 8K Gray settings for
    /// each, as Phrozen publishes them.
    #[test]
    fn phrozen_revo_printers_and_settings_are_phrozens() {
        let printers = builtin_printers();
        let find = |name: &str| printers.iter().find(|p| p.name == name).unwrap();
        // (name, pixels, pixel size µm, height mm)
        for (name, px, um, z) in [
            (PHROZEN_REVO_16K_MAX, [15104, 6230], [20.02, 26.0], 300.0),
            (PHROZEN_REVO_16K, [15120, 6230], [14.0, 19.0], 235.0),
            (PHROZEN_REVO_14K, [13320, 5120], [16.8, 24.8], 235.0),
        ] {
            let p = find(name);
            assert_eq!(p.file_format, "prz", "{name}");
            assert_eq!([p.resolution_x, p.resolution_y], px, "{name}");
            assert!(
                (p.pixel_size_x_mm() * 1000.0 - um[0]).abs() < 0.01,
                "{name}"
            );
            assert!(
                (p.pixel_size_y_mm() * 1000.0 - um[1]).abs() < 0.01,
                "{name}"
            );
            assert_eq!(p.size_z_mm, z, "{name}");
            assert!(p.mirror_x && !p.mirror_y && !p.rotate_image && !p.tilt_release);
            assert!(!p.network.is_elegoo(&p.file_format), "{name}");
        }
        // (printer, bottom layers, bottom s, transition, normal s)
        let resins = builtin_resins();
        for (name, bottom, bottom_s, transition, normal_s) in [
            (PHROZEN_REVO_16K_MAX, 8, 16.0, 10, 0.9),
            (PHROZEN_REVO_16K, 6, 20.0, 6, 1.7),
            (PHROZEN_REVO_14K, 6, 35.0, 6, 2.0),
        ] {
            let r = resins.iter().find(|r| r.printer == name).unwrap();
            assert_eq!(
                r.identity(),
                format!("Phrozen Aqua 8K Resin Gray 50 µm, {name}")
            );
            assert!(r.official && r.comment.starts_with("Phrozen: "));
            assert_eq!(
                (
                    r.bottom_layer_count,
                    r.bottom.exposure_s,
                    r.transition_layer_count
                ),
                (bottom, bottom_s, transition)
            );
            assert_eq!(r.normal.exposure_s, normal_s);
            for s in [&r.bottom, &r.normal] {
                assert_eq!(s.layer_height_um, 50.0);
                assert_eq!((s.lift_mm, s.lift_speed_mm_min), (8.0, 60.0));
                assert_eq!((s.retract_mm, s.retract_speed_mm_min), (8.0, 150.0));
                assert_eq!((s.lift2_mm, s.retract2_mm), (0.0, 0.0));
                assert_eq!(s.wait_after_retract_s, 3.0);
                assert_eq!(s.wait_before_lift_s + s.wait_after_lift_s, 0.0);
            }
            assert!(!r.wait_mode_is_light_off_delay);
        }
    }

    #[test]
    fn json_round_trip_and_partial_files() {
        let r = fixture_abs_like_v3_black_50um();
        let back = ResinProfile::from_json(Path::new("x"), &r.to_json()).unwrap();
        assert_eq!(back, r);
        let p = PrinterProfile::custom(
            "Elegoo Mars 4",
            [8520, 4320],
            [18.0, 18.0],
            175.0,
            [true, false],
        );
        assert_eq!((p.size_x_mm, p.size_y_mm), (153.36, 77.76));
        assert_eq!(
            PrinterProfile::from_json(Path::new("x"), &p.to_json()).unwrap(),
            p
        );
        // Missing fields fall back to the defaults.
        let r = ResinProfile::from_json(
            Path::new("x"),
            r#"{"name": "Fast", "normal": {"exposure_s": 1.8}}"#,
        )
        .unwrap();
        assert_eq!(r.name, "Fast");
        assert_eq!(r.normal.exposure_s, 1.8);
        assert_eq!(r.normal.layer_height_um, 50.0);
        assert_eq!(r.bottom.exposure_s, 25.0);
        assert_eq!(r.shrink_z_pct, 100.0);
    }

    #[test]
    fn helpful_errors() {
        // A printer file is not a resin.
        let p = PrinterProfile::elegoo_saturn_4_ultra().to_json();
        let e = ResinProfile::from_json(Path::new("p.json"), &p).unwrap_err();
        assert!(e.to_string().contains("unknown field `model_code`"), "{e}");
        let e = ResinProfile::from_json(Path::new("r.json"), "{\n \"price\": \"x\"}").unwrap_err();
        assert!(matches!(e, ProfileError::Parse { line: 2, .. }), "{e}");
        // A printer without its screen and build size is not given another's.
        let e = PrinterProfile::from_json(
            Path::new("p.json"),
            r#"{"name": "Mine", "resolution_x": 8520, "size_x_mm": 153.36}"#,
        )
        .unwrap_err();
        let e = e.to_string();
        assert!(
            e.contains("missing: resolution_y, size_y_mm, size_z_mm"),
            "{e}"
        );

        let mut r = fixture_abs_like_v3_black_50um();
        r.normal.exposure_s = 0.0;
        r.bottom.pwm_percent = 150.0;
        r.normal.lift_mm = 5.0;
        r.currency = "DOLLARS!!".into();
        let Err(ProfileError::Invalid(errs)) = r.validate() else {
            panic!("should fail")
        };
        let fields: Vec<&str> = errs.iter().map(|e| e.field.as_str()).collect();
        assert!(fields.contains(&"normal.exposure_s"), "{fields:?}");
        assert!(fields.contains(&"bottom.pwm_percent"), "{fields:?}");
        assert!(fields.contains(&"normal.lift_speed_mm_min"), "{fields:?}");
        assert!(fields.contains(&"normal.retract_mm"), "{fields:?}");
        assert!(fields.contains(&"currency"), "{fields:?}");
        let msg = ProfileError::Invalid(errs).to_string();
        assert!(
            msg.contains("150 % is out of range (allowed 1 to 100 %)"),
            "{msg}"
        );

        let mut p = PrinterProfile::elegoo_saturn_4_ultra();
        p.resolution_x = 70_000;
        p.size_y_mm = 122_880.0;
        let Err(ProfileError::Invalid(errs)) = p.validate() else {
            panic!("should fail")
        };
        assert_eq!(errs.len(), 3, "{errs:?}");
    }

    #[test]
    fn save_load_and_list() {
        let dir = scratch("list");
        let r = fixture_abs_like_v3_black_50um();
        let path = dir.join(file_name_for(&r.header_name()));
        assert!(path.ends_with("Elegoo ABS-Like V3 Black 50um.json"));
        r.save(&path).unwrap();
        assert_eq!(ResinProfile::load(&path).unwrap(), r);
        std::fs::write(dir.join("broken.json"), "{").unwrap();
        let all = load_all(&dir, ResinProfile::load);
        assert_eq!(all.len(), 2);
        for (p, r) in &all {
            assert_eq!(r.is_ok(), p == &path, "{p:?}");
        }
        // Invalid profiles are not written.
        let mut bad = r.clone();
        bad.normal.layer_height_um = 0.0;
        assert!(bad.save(&dir.join("bad.json")).is_err());
        assert!(!dir.join("bad.json").exists());
        assert!(load_all(&dir.join("missing"), ResinProfile::load).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn config_dir_on_macos() {
        if cfg!(target_os = "macos") && std::env::var_os("HOME").is_some() {
            let d = config_dir().unwrap();
            assert!(
                d.ends_with("Library/Application Support/OffGrid Slicer"),
                "{d:?}"
            );
            assert_eq!(resins_dir().unwrap(), d.join("resins"));
        }
    }
}
