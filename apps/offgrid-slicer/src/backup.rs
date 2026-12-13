//! Settings backup: the preferences, support presets and the user's own
//! printer and resin profiles in one file, to keep or carry to another Mac
//! (kept local, with no online account).
//! Restoring adds to what is there and never overwrites a profile or preset
//! that differs: those come back under a new name.

use std::path::{Path, PathBuf};

use rs_core::profiles;
use rs_core::{PrinterProfile, ResinProfile};
use serde::{Deserialize, Serialize};

use crate::settings_ui::{Preferences, ProfileRef, write_atomic};
use crate::support_presets::Preset;

/// What the file says it is, so another JSON file is not taken for one.
const FORMAT: &str = "offgrid-slicer-settings-backup";
/// What backups made before the app was renamed (Resin Slicer) say.
const OLD_FORMAT: &str = "resin-slicer-settings-backup";
const VERSION: u32 = 1;
/// File extension (Finder shows it; the open dialog filters on it).
pub const EXTENSION: &str = "rsbackup";

/// One profile file: its name in the profiles folder and its JSON.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProfileFile {
    pub file: String,
    pub profile: serde_json::Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Backup {
    pub format: String,
    pub version: u32,
    pub preferences: Preferences,
    pub support_presets: Vec<Preset>,
    pub printers: Vec<ProfileFile>,
    pub resins: Vec<ProfileFile>,
}

/// What a restore did, for the message.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Restored {
    pub printers: usize,
    pub resins: usize,
    pub presets: usize,
    /// Profiles or presets that came back under a new name.
    pub renamed: usize,
}

impl Restored {
    pub fn message(&self) -> String {
        let mut s = crate::i18n::trf(
            "Restored your preferences, {} printer and {} resin profile(s) and {} support preset(s)",
            &[&self.printers, &self.resins, &self.presets],
        );
        if self.renamed > 0 {
            s += &crate::i18n::trf(
                "; {} differed from yours and were added under new names",
                &[&self.renamed],
            );
        }
        s
    }
}

/// `file` in `folder`, or the first of "name 2.json", "name 3.json"… that
/// is not taken.
pub fn free_name(folder: &Path, file: &str) -> String {
    if !folder.join(file).exists() {
        return file.to_string();
    }
    let (stem, ext) = file.rsplit_once('.').unwrap_or((file, "json"));
    (2..)
        .map(|n| format!("{stem} {n}.{ext}"))
        .find(|f| !folder.join(f).exists())
        .expect("an unused name")
}

fn profile_files<T>(
    folder: &Path,
    load: impl Fn(&Path) -> Result<T, profiles::ProfileError>,
    json: impl Fn(&T) -> String,
) -> Result<Vec<ProfileFile>, String> {
    let mut out = Vec::new();
    for (path, r) in profiles::load_all(folder, load) {
        // Files that do not load are left out rather than carried broken.
        let Ok(p) = r else { continue };
        let file = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let profile = serde_json::from_str(&json(&p)).map_err(|e| e.to_string())?;
        out.push(ProfileFile { file, profile });
    }
    Ok(out)
}

/// Everything worth keeping from the configuration folder `dir`, with the
/// preferences as they are now in the app.
pub fn collect(dir: &Path, prefs: &Preferences) -> Result<Backup, String> {
    Ok(Backup {
        format: FORMAT.into(),
        version: VERSION,
        preferences: prefs.clone(),
        support_presets: crate::support_presets::load(&crate::support_presets::file_in(dir))?,
        printers: profile_files(
            &dir.join("printers"),
            PrinterProfile::load,
            PrinterProfile::to_json,
        )?,
        resins: profile_files(
            &dir.join("resins"),
            ResinProfile::load,
            ResinProfile::to_json,
        )?,
    })
}

pub fn write(path: &Path, b: &Backup) -> Result<(), String> {
    let text = serde_json::to_string_pretty(b).map_err(|e| e.to_string())? + "\n";
    write_atomic(path, text.as_bytes())
}

/// Only a plain `*.json` file name: nothing in a backup may reach outside
/// the profiles folder.
fn check_name(file: &str) -> Result<(), String> {
    let plain = Path::new(file).file_name().is_some_and(|n| n == file);
    if plain && file.ends_with(".json") {
        Ok(())
    } else {
        Err(crate::i18n::trf(
            "\"{}\" is not a profile file name",
            &[&file],
        ))
    }
}

/// Read a backup, checking it is one and that every profile in it is valid.
pub fn read(path: &Path) -> Result<Backup, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let b: Backup = serde_json::from_str(&text)
        .map_err(|e| crate::i18n::trf("{} is not a settings backup: {}", &[&path.display(), &e]))?;
    if b.format != FORMAT && b.format != OLD_FORMAT {
        return Err(crate::i18n::trf(
            "{} is not a settings backup",
            &[&path.display()],
        ));
    }
    if b.version > VERSION {
        return Err(crate::i18n::trf(
            "{} comes from a newer version of OffGrid Slicer",
            &[&path.display()],
        ));
    }
    check(&b)?;
    Ok(b)
}

/// Every name safe and every profile valid, before anything is written.
fn check(b: &Backup) -> Result<(), String> {
    for f in b.printers.iter().chain(&b.resins) {
        check_name(&f.file)?;
    }
    for p in &b.printers {
        PrinterProfile::from_json(Path::new(&p.file), &p.profile.to_string())
            .map_err(|e| e.to_string())?;
    }
    for r in &b.resins {
        ResinProfile::from_json(Path::new(&r.file), &r.profile.to_string())
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// What restoring one kind of profile did.
struct ProfilesRestored {
    added: usize,
    renamed: usize,
    /// File names in the backup → the names they have here now.
    names: Vec<(String, String)>,
}

/// Write `files` into `folder`: a profile already there (under any name)
/// is left alone, and one whose name is taken by a different profile gets a
/// free name.
fn restore_profiles<T: PartialEq>(
    folder: &Path,
    files: &[ProfileFile],
    parse: impl Fn(&Path, &str) -> Result<T, profiles::ProfileError>,
    load: impl Fn(&Path) -> Result<T, profiles::ProfileError>,
    save: impl Fn(&T, &Path) -> Result<(), profiles::ProfileError>,
) -> Result<ProfilesRestored, String> {
    let mut have: Vec<(String, T)> = profiles::load_all(folder, load)
        .into_iter()
        .filter_map(|(path, r)| {
            let name = path.file_name()?.to_string_lossy().into_owned();
            Some((name, r.ok()?))
        })
        .collect();
    let (mut added, mut renamed, mut names) = (0, 0, Vec::new());
    for f in files {
        check_name(&f.file)?;
        let p = parse(Path::new(&f.file), &f.profile.to_string()).map_err(|e| e.to_string())?;
        if let Some((there, _)) = have.iter().find(|(_, q)| q == &p) {
            if there != &f.file {
                names.push((f.file.clone(), there.clone()));
            }
            continue;
        }
        let name = free_name(folder, &f.file);
        if name != f.file {
            renamed += 1;
            names.push((f.file.clone(), name.clone()));
        }
        save(&p, &folder.join(&name)).map_err(|e| e.to_string())?;
        have.push((name, p));
        added += 1;
    }
    Ok(ProfilesRestored {
        added,
        renamed,
        names,
    })
}

/// Put a backup into the configuration folder `dir` and return the
/// preferences to use: the backup's, keeping this Mac's own file paths
/// (recent files, the library folder, the app exports open in, saved
/// views and the clean-exit time).
pub fn restore(
    dir: &Path,
    b: &Backup,
    here: &Preferences,
) -> Result<(Preferences, Restored), String> {
    check(b)?;
    let mut done = Restored::default();
    let printers = restore_profiles(
        &dir.join("printers"),
        &b.printers,
        PrinterProfile::from_json,
        PrinterProfile::load,
        PrinterProfile::save,
    )?;
    let resins = restore_profiles(
        &dir.join("resins"),
        &b.resins,
        ResinProfile::from_json,
        ResinProfile::load,
        ResinProfile::save,
    )?;
    done.printers = printers.added;
    done.resins = resins.added;
    done.renamed += printers.renamed + resins.renamed;

    // Support presets: add the ones not here; a different one with the
    // same name comes in as "name (restored)".
    let presets_file = crate::support_presets::file_in(dir);
    let mut presets = crate::support_presets::load(&presets_file)?;
    let (added, renamed) =
        crate::support_presets::merge(&mut presets, &b.support_presets, "restored");
    done.presets += added.len();
    done.renamed += renamed;
    crate::support_presets::save(&presets_file, &presets)?;

    let mut prefs = b.preferences.clone();
    prefs.recent_files = here.recent_files.clone();
    prefs.library_dir = here.library_dir.clone();
    prefs.external_app = here.external_app.clone();
    prefs.saved_views = here.saved_views;
    prefs.last_clean_exit = here.last_clean_exit;
    prefs.last_project = here.last_project.clone();
    let rename = |r: &mut Option<ProfileRef>, names: &[(String, String)]| {
        if let Some(ProfileRef::User(f)) = r
            && let Some((_, new)) = names.iter().find(|(old, _)| old == f)
        {
            *f = new.clone();
        }
    };
    rename(&mut prefs.printer, &printers.names);
    rename(&mut prefs.resin, &resins.names);
    for r in prefs.resin_by_printer.values_mut() {
        let mut one = Some(r.clone());
        rename(&mut one, &resins.names);
        if let Some(new) = one {
            *r = new;
        }
    }
    Ok((prefs, done))
}

/// Where a backup is offered by default: iCloud Drive when it is set up
/// (so another Mac signed in to it sees the file), else Documents.
pub fn default_folder() -> Option<PathBuf> {
    let home = rs_core::profiles::home_dir()?;
    crate::library::icloud_drive(&home).or_else(|| Some(home.join("Documents")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("rs-backup-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn resin(name: &str, exposure: f64) -> ResinProfile {
        let mut r = rs_core::resin::fixture_abs_like_v3_black_50um();
        r.name = name.into();
        r.normal.exposure_s = exposure;
        r
    }

    /// A backup carries profiles, presets and preferences to another
    /// folder; what is already there and different is kept, and the copy
    /// from the backup comes in beside it under a new name.
    #[test]
    fn backup_round_trips_without_overwriting() {
        let home = scratch("home");
        resin("Mine", 2.5)
            .save(&home.join("resins/Mine.json"))
            .unwrap();
        let mut printer = PrinterProfile::elegoo_saturn_4_ultra();
        printer.name = "My Saturn".into();
        printer.save(&home.join("printers/My Saturn.json")).unwrap();
        std::fs::write(home.join("resins/broken.json"), "{").unwrap();
        let preset = crate::support_presets::Preset {
            name: "Minis".into(),
            values: crate::support_presets::Values::builtin(rs_supports::SupportPreset::Medium),
        };
        crate::support_presets::save(
            &crate::support_presets::file_in(&home),
            std::slice::from_ref(&preset),
        )
        .unwrap();
        let prefs = Preferences {
            resin: Some(ProfileRef::User("Mine.json".into())),
            view_vignette: true,
            ..Preferences::default()
        };
        let file = home.join(format!("all.{EXTENSION}"));
        write(&file, &collect(&home, &prefs).unwrap()).unwrap();
        let b = read(&file).unwrap();
        assert_eq!(b.resins.len(), 1, "the broken file is left out");
        assert_eq!(b.printers.len(), 1);

        // Another Mac: its own different "Mine", its own recent files.
        let other = scratch("other");
        resin("Mine", 4.0)
            .save(&other.join("resins/Mine.json"))
            .unwrap();
        let here = Preferences {
            recent_files: vec![PathBuf::from("/tmp/x/model.stl")],
            ..Preferences::default()
        };
        let (got, done) = restore(&other, &b, &here).unwrap();
        assert_eq!(
            (done.printers, done.resins, done.presets, done.renamed),
            (1, 1, 1, 1)
        );
        assert!(done.message().contains("new names"));
        let theirs = ResinProfile::load(&other.join("resins/Mine.json")).unwrap();
        assert!(
            (theirs.normal.exposure_s - 4.0).abs() < 1e-9,
            "not overwritten"
        );
        let ours = ResinProfile::load(&other.join("resins/Mine 2.json")).unwrap();
        assert!((ours.normal.exposure_s - 2.5).abs() < 1e-9);
        assert_eq!(got.resin, Some(ProfileRef::User("Mine 2.json".into())));
        assert!(got.view_vignette);
        assert_eq!(got.recent_files, here.recent_files, "this Mac's paths kept");
        assert!(other.join("printers/My Saturn.json").exists());

        // Restoring the same backup again adds nothing.
        let (_, again) = restore(&other, &b, &got).unwrap();
        assert_eq!(again, Restored::default());
    }

    #[test]
    fn other_files_and_unsafe_names_are_refused() {
        let d = scratch("refuse");
        let json = d.join("x.rsbackup");
        std::fs::write(&json, "{\"hello\": 1}").unwrap();
        assert!(read(&json).unwrap_err().contains("not a settings backup"));
        let mut b = collect(&d, &Preferences::default()).unwrap();
        b.resins.push(ProfileFile {
            file: "../escape.json".into(),
            profile: serde_json::from_str(&resin("x", 2.0).to_json()).unwrap(),
        });
        assert!(restore(&d, &b, &Preferences::default()).is_err());
        assert!(!d.join("escape.json").exists());
    }

    #[test]
    fn backups_from_before_the_rename_still_read() {
        let d = scratch("old-name");
        let mut b = collect(&d, &Preferences::default()).unwrap();
        b.format = OLD_FORMAT.into();
        let file = d.join("old.rsbackup");
        write(&file, &b).unwrap();
        assert_eq!(read(&file).unwrap().format, OLD_FORMAT);
        assert_eq!(collect(&d, &Preferences::default()).unwrap().format, FORMAT);
    }

    #[test]
    fn free_names_count_up() {
        let d = scratch("free");
        assert_eq!(free_name(&d, "a.json"), "a.json");
        std::fs::write(d.join("a.json"), "").unwrap();
        std::fs::write(d.join("a 2.json"), "").unwrap();
        assert_eq!(free_name(&d, "a.json"), "a 3.json");
    }
}
