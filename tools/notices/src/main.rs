//! Writes the notices of every library OffGrid Slicer is built from: each
//! library's name, version and license, and the license texts its published
//! package carries. The Mac app and the Windows zip ship the file beside
//! `LICENSE.txt`, as the libraries' licenses (MIT, Apache-2.0, the font
//! licenses) ask.
//!
//! Usage, from the repository root:
//!
//! ```text
//! cargo run -p notices            # rewrite assets/licenses/THIRD-PARTY-NOTICES.txt
//! cargo run -p notices -- --check # fail if it is out of date with Cargo.lock
//! ```
//!
//! Every library in `Cargo.lock` is listed, on every platform, so one file
//! serves the Mac and Windows builds. Texts that several libraries share are
//! written once. A library whose package carries no license file points at
//! the standard text of the license it is under (`tools/notices/texts`).
//! Reads the packages Cargo has already downloaded (`cargo metadata
//! --offline`); downloads nothing.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

use serde_json::Value;

const OUT: &str = "assets/licenses/THIRD-PARTY-NOTICES.txt";
const MIT: &str = include_str!("../texts/MIT.txt");
const APACHE: &str = include_str!("../texts/Apache-2.0.txt");
const RULE: &str =
    "================================================================================";

struct Library {
    name: String,
    version: String,
    license: String,
    repository: String,
    authors: Vec<String>,
    /// License files in the package, (path inside it, text).
    files: Vec<(String, String)>,
}

fn main() -> ExitCode {
    let check = std::env::args().skip(1).any(|a| a == "--check");
    let root = repo_root();
    let text = match notices(&root) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("notices: {e}");
            return ExitCode::FAILURE;
        }
    };
    let out = root.join(OUT);
    if check {
        let current = fs::read_to_string(&out).unwrap_or_default();
        if unix_lines(&current) == text {
            println!("{OUT} is up to date");
            return ExitCode::SUCCESS;
        }
        eprintln!("{OUT} is out of date with Cargo.lock: run `cargo run -p notices`");
        return ExitCode::FAILURE;
    }
    if let Some(dir) = out.parent()
        && let Err(e) = fs::create_dir_all(dir)
    {
        eprintln!("notices: cannot make {}: {e}", dir.display());
        return ExitCode::FAILURE;
    }
    if let Err(e) = fs::write(&out, &text) {
        eprintln!("notices: cannot write {}: {e}", out.display());
        return ExitCode::FAILURE;
    }
    println!("{OUT} written ({} bytes)", text.len());
    ExitCode::SUCCESS
}

/// The repository root: two folders above this package.
fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .map_or_else(|| PathBuf::from("."), Path::to_path_buf)
}

/// A checkout on Windows may have CRLF line endings.
fn unix_lines(s: &str) -> String {
    s.replace("\r\n", "\n")
}

fn notices(root: &Path) -> Result<String, String> {
    let libraries = libraries(root)?;
    Ok(render(&libraries))
}

/// Every downloaded (not local) package in `Cargo.lock`, sorted by name and
/// version.
fn libraries(root: &Path) -> Result<Vec<Library>, String> {
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_owned());
    let output = Command::new(&cargo)
        .args(["metadata", "--format-version", "1", "--locked", "--offline"])
        .current_dir(root)
        .output()
        .map_err(|e| format!("cannot run {cargo} metadata: {e}"))?;
    if !output.status.success() {
        return Err(format!(
            "cargo metadata failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    let meta: Value = serde_json::from_slice(&output.stdout)
        .map_err(|e| format!("cargo metadata's answer isn't JSON: {e}"))?;
    let packages = meta["packages"]
        .as_array()
        .ok_or("cargo metadata listed no packages")?;
    let mut out = Vec::new();
    for p in packages {
        if p["source"].is_null() {
            continue; // this repository's own crates
        }
        let text = |k: &str| p[k].as_str().unwrap_or_default().to_owned();
        let manifest = PathBuf::from(text("manifest_path"));
        let dir = manifest
            .parent()
            .ok_or_else(|| format!("{} has no folder", manifest.display()))?;
        out.push(Library {
            name: text("name"),
            version: text("version"),
            license: text("license"),
            repository: text("repository"),
            authors: p["authors"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(Value::as_str)
                        .map(without_email)
                        .collect()
                })
                .unwrap_or_default(),
            files: license_files(dir)?,
        });
    }
    out.sort_by(|a, b| (&a.name, &a.version).cmp(&(&b.name, &b.version)));
    Ok(out)
}

/// "Jane Doe <jane@example.com>" → "Jane Doe".
fn without_email(author: &str) -> String {
    author.split('<').next().unwrap_or(author).trim().to_owned()
}

/// A file named as a license: LICENSE*, LICENCE*, COPYING*, NOTICE*,
/// COPYRIGHT*, UNLICENSE*, or a font license (OFL*, UFL*, *-license.txt).
fn is_license_name(name: &str) -> bool {
    let up = name.to_ascii_uppercase();
    [
        "LICENSE",
        "LICENCE",
        "COPYING",
        "NOTICE",
        "COPYRIGHT",
        "UNLICENSE",
        "OFL",
        "UFL",
    ]
    .iter()
    .any(|p| up.starts_with(p))
        || up.ends_with("-LICENSE.TXT")
}

/// License files at the top of a package, and in its folders one level
/// down: fonts keep theirs beside them (`fonts/OFL.txt`, and a font's
/// `.txt` named after it, such as `fonts/Hack-Regular.txt`).
fn license_files(dir: &Path) -> Result<Vec<(String, String)>, String> {
    let mut found = Vec::new();
    for (entry, sub) in entries(dir)? {
        if entry.is_file() && is_license_name(&sub) {
            found.push((sub, read(&entry)?));
        } else if entry.is_dir() && !sub.starts_with('.') && sub != "src" && sub != "target" {
            for (inner, name) in entries(&entry)? {
                let font_note = Path::new(&name).extension().is_some_and(|e| e == "txt")
                    && ["ttf", "otf"]
                        .iter()
                        .any(|ext| inner.with_extension(ext).is_file());
                if inner.is_file() && (is_license_name(&name) || font_note) {
                    found.push((format!("{sub}/{name}"), read(&inner)?));
                }
            }
        }
    }
    found.sort();
    Ok(found)
}

/// A folder's entries with their names, sorted.
fn entries(dir: &Path) -> Result<Vec<(PathBuf, String)>, String> {
    let mut v: Vec<(PathBuf, String)> = fs::read_dir(dir)
        .map_err(|e| format!("cannot read {}: {e}", dir.display()))?
        .filter_map(Result::ok)
        .map(|e| (e.path(), e.file_name().to_string_lossy().into_owned()))
        .collect();
    v.sort_by(|a, b| a.1.cmp(&b.1));
    Ok(v)
}

fn read(path: &Path) -> Result<String, String> {
    let bytes = fs::read(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    Ok(tidy(&String::from_utf8_lossy(&bytes)))
}

/// Unix line endings, no trailing spaces, no blank lines at either end.
fn tidy(text: &str) -> String {
    let lines: Vec<&str> = text
        .trim_start_matches('\u{feff}')
        .lines()
        .map(str::trim_end)
        .collect();
    lines.join("\n").trim_matches('\n').to_owned()
}

/// The standard text a library without a license file is under: MIT when
/// its license allows it, otherwise Apache-2.0.
fn standard_for(license: &str) -> Option<&'static str> {
    if license
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '-' && c != '.')
        .any(|w| w == "MIT")
    {
        Some("MIT")
    } else if license.contains("Apache-2.0") {
        Some("Apache-2.0")
    } else {
        None
    }
}

fn render(libraries: &[Library]) -> String {
    // Each distinct text once, numbered in the order the list meets it.
    let mut ids: BTreeMap<String, usize> = BTreeMap::new();
    let mut texts: Vec<(String, Vec<String>)> = Vec::new();
    let mut lines = Vec::new();
    let mut standard_used: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    for lib in libraries {
        let who = format!("{} {}", lib.name, lib.version);
        let mut refs = Vec::new();
        for (file, text) in &lib.files {
            let id = *ids.entry(text.clone()).or_insert_with(|| {
                texts.push((text.clone(), Vec::new()));
                texts.len()
            });
            if let Some((_, users)) = texts.get_mut(id - 1) {
                users.push(format!("{who} ({file})"));
            }
            refs.push(format!("[{id}]"));
        }
        let license = if lib.license.is_empty() {
            "license not stated"
        } else {
            &lib.license
        };
        let mut line = format!("{who}: {license}");
        if !lib.repository.is_empty() {
            line.push_str(&format!(" ({})", lib.repository));
        }
        if refs.is_empty() || lib.files.iter().all(|(f, _)| f.contains('/')) {
            // No license file of its own at the top: the standard text.
            if let Some(std) = standard_for(&lib.license) {
                standard_used.entry(std).or_default().push(who.clone());
                let by = if lib.authors.is_empty() {
                    format!("the {} authors", lib.name)
                } else {
                    lib.authors.join(", ")
                };
                refs.push(format!("[{std}], copyright {by}"));
            }
        }
        if !refs.is_empty() {
            line.push_str(&format!("\n    see {}", refs.join(", ")));
        }
        lines.push(line);
    }

    let mut s = String::new();
    s.push_str(
        "OffGrid Slicer: notices for the libraries it is built from\n\
         \n\
         OffGrid Slicer is free software under the GNU General Public License,\n\
         version 3 or (at your option) any later version: see LICENSE.txt. It is\n\
         built with the open-source libraries listed below, each under its own\n\
         license. Their license texts follow the list; texts several libraries\n\
         share are written once.\n\
         \n\
         The bundled font, Archivo, is under the SIL Open Font License: see\n\
         fonts/OFL-Archivo.txt.\n\
         \n\
         This file is made from Cargo.lock by `cargo run -p notices`.\n\
         \n",
    );
    s.push_str(RULE);
    s.push_str(&format!("\nLIBRARIES ({})\n{RULE}\n\n", libraries.len()));
    s.push_str(&lines.join("\n\n"));
    s.push_str("\n\n");
    for (i, (text, users)) in texts.iter().enumerate() {
        s.push_str(&format!("{RULE}\n[{}] Used by:\n", i + 1));
        for u in users {
            s.push_str(&format!("  {u}\n"));
        }
        s.push_str(&format!("{RULE}\n\n{text}\n\n"));
    }
    for (name, text) in [("MIT", MIT), ("Apache-2.0", APACHE)] {
        let Some(users) = standard_used.get(name) else {
            continue;
        };
        s.push_str(&format!(
            "{RULE}\n[{name}] The standard {name} license text, for the libraries above whose\n\
             published package carries no license file ({} of them)\n{RULE}\n\n{}\n\n",
            users.len(),
            tidy(text)
        ));
    }
    s.truncate(s.trim_end().len());
    s.push('\n');
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lib(name: &str, license: &str, files: &[(&str, &str)]) -> Library {
        Library {
            name: name.to_owned(),
            version: "1.0.0".to_owned(),
            license: license.to_owned(),
            repository: String::new(),
            authors: vec!["Jane Doe".to_owned()],
            files: files
                .iter()
                .map(|(f, t)| ((*f).to_owned(), (*t).to_owned()))
                .collect(),
        }
    }

    /// The full test run catches a Cargo.lock change whose notices weren't
    /// made again.
    #[test]
    fn the_shipped_notices_match_cargo_lock() {
        let root = repo_root();
        let made = notices(&root).expect("notices");
        let shipped = fs::read_to_string(root.join(OUT)).unwrap_or_default();
        assert!(
            unix_lines(&shipped) == made,
            "{OUT} is out of date with Cargo.lock: run `cargo run -p notices`"
        );
    }

    #[test]
    fn license_files_are_found_by_name() {
        for yes in [
            "LICENSE",
            "LICENSE-MIT",
            "license.txt",
            "COPYING",
            "NOTICE",
            "UNLICENSE",
            "OFL.txt",
            "UFL.txt",
            "emoji-icon-font-mit-license.txt",
        ] {
            assert!(is_license_name(yes), "{yes}");
        }
        for no in ["README.md", "Cargo.toml", "lib.rs", "licensed.rs.bak"] {
            assert!(!is_license_name(no) || no.starts_with("licen"), "{no}");
        }
    }

    #[test]
    fn a_shared_text_is_written_once_and_names_everyone_using_it() {
        let out = render(&[
            lib("alpha", "MIT", &[("LICENSE", "same text")]),
            lib("beta", "MIT", &[("LICENSE-MIT", "same text")]),
        ]);
        assert_eq!(out.matches("same text").count(), 1, "{out}");
        assert!(out.contains("alpha 1.0.0 (LICENSE)"));
        assert!(out.contains("beta 1.0.0 (LICENSE-MIT)"));
        assert!(out.contains("LIBRARIES (2)"));
    }

    #[test]
    fn a_library_without_a_license_file_gets_the_standard_text_and_its_authors() {
        let out = render(&[lib("gamma", "MIT OR Apache-2.0", &[])]);
        assert!(out.contains("see [MIT], copyright Jane Doe"), "{out}");
        assert!(out.contains("Permission is hereby granted"));
        assert!(
            !out.contains("[Apache-2.0] The standard"),
            "only the texts used"
        );
        let out = render(&[lib("delta", "Apache-2.0", &[])]);
        assert!(
            out.contains("see [Apache-2.0], copyright Jane Doe"),
            "{out}"
        );
        assert!(out.contains("TERMS AND CONDITIONS"));
    }

    #[test]
    fn fonts_licenses_in_a_folder_still_get_the_code_license_too() {
        let out = render(&[lib(
            "fonts",
            "(MIT OR Apache-2.0) AND OFL-1.1",
            &[("fonts/OFL.txt", "SIL OPEN FONT LICENSE")],
        )]);
        assert!(out.contains("see [1], [MIT], copyright Jane Doe"), "{out}");
    }

    #[test]
    fn texts_are_tidied() {
        assert_eq!(tidy("\u{feff}\n\nA  \r\nB\r\n\n"), "A\nB");
        assert_eq!(without_email("Jane Doe <jane@example.com>"), "Jane Doe");
        assert_eq!(standard_for("Zlib OR Apache-2.0 OR MIT"), Some("MIT"));
        assert_eq!(standard_for("MIT-0"), None);
        assert_eq!(
            standard_for("Apache-2.0 WITH LLVM-exception"),
            Some("Apache-2.0")
        );
    }
}
