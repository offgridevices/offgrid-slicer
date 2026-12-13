//! The language the app speaks. Labels are written in English in the code
//! and passed through [`tr`], which gives the chosen language's wording from
//! `lang/<code>.txt`; anything not translated stays in English.
//!
//! Sentences with numbers or names in them go through [`trf`]: the English
//! is written with `{}` where each value goes, and the translation puts the
//! same number of `{}` in its own word order.
//!
//! A language file holds one `English<TAB>Translation` pair per line, with
//! `\n`, `\t` and `\\` written as escapes. Lines starting with `#` are notes.
//!
//! `cargo run -p i18n-keys` (tools/i18n-keys) lists every English label the app can show in
//! `lang/keys.txt`; each language file pairs those labels.

use std::cell::Cell;
use std::collections::HashMap;
use std::sync::OnceLock;

/// The languages offered: code, name in that language, the file.
pub const LANGUAGES: &[(&str, &str, &str)] = &[
    ("en", "English", ""),
    ("de", "Deutsch", include_str!("../lang/de.txt")),
    ("es", "Español", include_str!("../lang/es.txt")),
    ("fr", "Français", include_str!("../lang/fr.txt")),
    ("it", "Italiano", include_str!("../lang/it.txt")),
    ("pt", "Português", include_str!("../lang/pt.txt")),
    ("ru", "Русский", include_str!("../lang/ru.txt")),
];

thread_local! {
    /// Index into [`LANGUAGES`] of the language in use on this thread.
    static CURRENT: Cell<usize> = const { Cell::new(0) };
}

/// Use the language with `code` (English if unknown). Set once per frame
/// from the preferences.
pub fn set(code: &str) {
    let i = LANGUAGES.iter().position(|l| l.0 == code).unwrap_or(0);
    CURRENT.with(|c| c.set(i));
}

/// The language in use on this thread, to carry into a worker thread with
/// [`use_index`] so its messages come out in the same language.
pub fn current() -> usize {
    CURRENT.with(Cell::get)
}

/// Use the language at `i` in [`LANGUAGES`] on this thread.
pub fn use_index(i: usize) {
    CURRENT.with(|c| c.set(i.min(LANGUAGES.len() - 1)));
}

/// `english`, with a `{}` for each of `args`, in the language in use with
/// the values put in. A translation with the wrong number of places is not
/// used.
pub fn trf(english: &str, args: &[&dyn std::fmt::Display]) -> String {
    let places = |s: &str| s.matches("{}").count();
    let t = tr(english);
    let template = if places(t) == args.len() { t } else { english };
    let mut out = String::with_capacity(template.len() + 16 * args.len());
    let mut pieces = template.split("{}");
    out.push_str(pieces.next().unwrap_or_default());
    for (piece, arg) in pieces.zip(args) {
        use std::fmt::Write;
        let _ = write!(out, "{arg}");
        out.push_str(piece);
    }
    out
}

/// `english` in the language in use.
pub fn tr(english: &str) -> &str {
    let i = CURRENT.with(Cell::get);
    if i == 0 {
        return english;
    }
    tables()[i].get(english).copied().unwrap_or(english)
}

/// Whether the language in use has its own words for `english` (which may
/// be the same word, as German "Position").
#[cfg(test)]
pub fn has(english: &str) -> bool {
    let i = CURRENT.with(Cell::get);
    i == 0 || tables()[i].contains_key(english)
}

fn tables() -> &'static [HashMap<&'static str, &'static str>] {
    static TABLES: OnceLock<Vec<HashMap<&'static str, &'static str>>> = OnceLock::new();
    TABLES.get_or_init(|| LANGUAGES.iter().map(|l| parse(l.2)).collect())
}

/// The pairs of a language file. Escaped text is unescaped once and kept
/// for the life of the app (the files are small and parsed once).
fn parse(text: &'static str) -> HashMap<&'static str, &'static str> {
    let keep = |s: &'static str| -> &'static str {
        if s.contains('\\') {
            Box::leak(unescape(s).into_boxed_str())
        } else {
            s
        }
    };
    text.lines()
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .filter_map(|l| l.split_once('\t'))
        .filter(|(_, to)| !to.trim().is_empty())
        .map(|(from, to)| (keep(from), keep(to)))
        .collect()
}

fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some(other) => out.push(other),
            None => out.push('\\'),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn english_passes_through_and_others_translate_or_fall_back() {
        set("en");
        assert_eq!(tr("Export slices"), "Export slices");
        set("de");
        assert_eq!(tr("no such label, kept as is"), "no such label, kept as is");
        set("xx");
        assert_eq!(CURRENT.with(Cell::get), 0, "unknown codes mean English");
    }

    #[test]
    fn values_go_into_the_translated_sentence() {
        set("en");
        assert_eq!(trf("Removed {} support(s)", &[&3]), "Removed 3 support(s)");
        assert_eq!(trf("{} of {}", &[&"a", &2.5]), "a of 2.5");
        set("de");
        let german = tr("Removed {} support(s)");
        assert_ne!(german, "Removed {} support(s)");
        assert_eq!(
            trf("Removed {} support(s)", &[&3]),
            german.replace("{}", "3")
        );
        set("en");
    }

    #[test]
    fn files_unescape_and_skip_notes() {
        let t = parse("# note\nA\\nB\tX\\tY\nEmpty\t\nPlain\tSimple\n");
        assert_eq!(t.get("A\nB"), Some(&"X\tY"));
        assert_eq!(t.get("Plain"), Some(&"Simple"));
        assert!(!t.contains_key("Empty") && t.len() == 2);
    }

    /// Every language file parses and pairs exactly the labels the app
    /// uses (`lang/keys.txt`, from `cargo run -p i18n-keys`): none missing,
    /// none stale, and each translation has as many `{}` places as its
    /// English.
    #[test]
    fn language_files_translate_every_label_the_app_uses() {
        let keys: std::collections::HashSet<&str> =
            include_str!("../lang/keys.txt").lines().collect();
        for (code, _, text) in &LANGUAGES[1..] {
            let mut seen = std::collections::HashSet::new();
            for line in text
                .lines()
                .filter(|l| !l.is_empty() && !l.starts_with('#'))
            {
                let (from, to) = line
                    .split_once('\t')
                    .unwrap_or_else(|| panic!("{code}: no tab in {line:?}"));
                assert!(keys.contains(from), "{code}: {from:?} is not a label");
                assert_eq!(
                    from.matches("{}").count(),
                    to.matches("{}").count(),
                    "{code}: places differ in {from:?}"
                );
                seen.insert(from);
            }
            let missing: Vec<_> = keys.iter().filter(|k| !seen.contains(*k)).collect();
            assert!(missing.is_empty(), "{code}: no translation for {missing:?}");
        }
    }
}
