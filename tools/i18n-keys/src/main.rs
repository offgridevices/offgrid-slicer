//! Lists every English label OffGrid Slicer can show, for translators.
//!
//! Usage, from the repository root:
//!
//! ```text
//! cargo run -p i18n-keys            # rewrite apps/offgrid-slicer/lang/keys.txt
//! cargo run -p i18n-keys -- --check # fail if keys.txt is out of date
//! ```
//!
//! `keys.txt` has one label per line, with newline, tab and backslash written
//! as `\n`, `\t` and `\\`, as in the language files. A label is:
//!
//! * any string passed to `tr()` or `trf()`;
//! * any other string literal in the app that reads as wording (starts with a
//!   capital letter or has a space);
//! * the names other crates give the app to show (the strings their
//!   `pub fn name(self)` / `pub fn label(self)` return), less names a parser
//!   reads back from files;
//! * the print file formats' names (`rs-formats`' `print_file::FORMATS`).
//!
//! Test code, the agent tools (which stay in English for AI agents), the font
//! loader (font and file names), internal graphics names and failure checks
//! are left out.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

const APP: &str = "apps/offgrid-slicer/src";
const OUT: &str = "apps/offgrid-slicer/lang/keys.txt";
const FORMATS: &str = "crates/rs-formats/src/print_file.rs";
/// Files with no wording: tests (the component gallery is one), the
/// translation machinery, the entry point, and the font loader (font
/// names, file names and log reasons).
const SKIP_FILES: [&str; 5] = [
    "ui_tests.rs",
    "gallery.rs",
    "i18n.rs",
    "main.rs",
    "fonts.rs",
];

/// Calls whose string argument is a name, path or check, never shown.
const NOT_SHOWN_CALLS: &[&str] = &[
    "include_str!",
    "env!",
    "concat!",
    "Path::new",
    "join",
    "var_os",
    "var",
    "extension",
    "value",
    "string",
    "builtin",
    "unreachable!",
    "replace",
    "starts_with",
    "ends_with",
    "get",
    "contains",
    "split",
    "id_salt",
    "from_id_salt",
    "Select::new",
    "make_persistent_id",
    "Id::new",
    "Id::unique",
    "from_hash_of",
    "load_texture",
    "name",
    "Grid::new",
    "with_extension",
    "add_filter",
    "ext",
    "expect",
    "assert!",
    "assert_eq!",
    "assert_ne!",
    "debug_assert!",
    "panic!",
    "trace!",
    "debug!",
    "info!",
    "warn!",
    "error!",
    "from_str",
    "env_dir",
];

/// Calls whose later string argument is a note for the explain guard
/// (`ui_kit::audit`): what kind of control it is, or why it needs no card.
const GUARD_CALLS: &[&str] = &["setting", "not_a_setting"];

/// File extensions that mark a literal as a file name, not wording.
const FILE_EXTENSIONS: [&str; 10] = [
    "rs", "json", "txt", "png", "goo", "stl", "obj", "3mf", "ini", "app",
];

fn main() -> ExitCode {
    let check = std::env::args().skip(1).any(|a| a == "--check");
    let root = repo_root();
    let text = match keys_file(&root) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("i18n-keys: {e}");
            return ExitCode::FAILURE;
        }
    };
    let out = root.join(OUT);
    let count = text.lines().count();
    if check {
        let current = fs::read_to_string(&out).unwrap_or_default();
        if unix_lines(&current) == text {
            println!("{OUT} is up to date ({count} labels)");
            return ExitCode::SUCCESS;
        }
        eprintln!("{OUT} is out of date: run `cargo run -p i18n-keys`");
        return ExitCode::FAILURE;
    }
    if let Err(e) = fs::write(&out, text) {
        eprintln!("i18n-keys: cannot write {}: {e}", out.display());
        return ExitCode::FAILURE;
    }
    println!("{count} labels written to {OUT}");
    ExitCode::SUCCESS
}

/// The repository root: two folders above this package.
fn repo_root() -> PathBuf {
    let here = Path::new(env!("CARGO_MANIFEST_DIR"));
    here.ancestors()
        .nth(2)
        .map_or_else(|| here.to_path_buf(), Path::to_path_buf)
}

/// The whole of `keys.txt`, sorted, one escaped label per line.
fn keys_file(root: &Path) -> Result<String, String> {
    let mut keys = app_keys(root)?;
    keys.extend(crate_names(root)?);
    keys.extend(format_names(root)?);
    Ok(keys
        .into_iter()
        .filter(|k| !k.trim().is_empty())
        .map(|k| escape(&k) + "\n")
        .collect())
}

/// A file's text with Windows line endings read as plain ones, as the Rust
/// compiler reads them (git may check text out with them on Windows).
fn read(path: &Path) -> Result<String, String> {
    fs::read_to_string(path)
        .map(|t| unix_lines(&t))
        .map_err(|e| format!("cannot read {}: {e}", path.display()))
}

fn unix_lines(text: &str) -> String {
    text.replace("\r\n", "\n")
}

/// Every `.rs` file under `dir`, sorted, hidden folders and files left out.
fn rust_files(dir: &Path) -> Result<Vec<PathBuf>, String> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let entries = fs::read_dir(&d).map_err(|e| format!("cannot list {}: {e}", d.display()))?;
        for entry in entries {
            let path = entry.map_err(|e| e.to_string())?.path();
            let hidden = path
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with('.'));
            if hidden {
                continue;
            }
            if path.is_dir() {
                stack.push(path);
            } else if path.extension().is_some_and(|e| e == "rs") {
                out.push(path);
            }
        }
    }
    out.sort();
    Ok(out)
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Whether the char before `i` is not a word character (or there is none).
fn starts_word(s: &[char], i: usize) -> bool {
    i == 0 || !is_word(s[i - 1])
}

fn starts_with_at(s: &[char], i: usize, pat: &str) -> bool {
    (i..).zip(pat.chars()).all(|(j, p)| s.get(j) == Some(&p))
}

fn skip_space(s: &[char], mut i: usize) -> usize {
    while i < s.len() && s[i].is_whitespace() {
        i += 1;
    }
    i
}

/// The body of a string literal whose opening quote is at `open`: the index
/// of its closing quote, or `None` if it never closes.
fn string_end(s: &[char], open: usize) -> Option<usize> {
    let mut i = open + 1;
    while i < s.len() {
        match s[i] {
            '"' => return Some(i),
            '\\' if i + 1 < s.len() => i += 2,
            '\\' => return None,
            _ => i += 1,
        }
    }
    None
}

fn text(s: &[char], from: usize, to: usize) -> String {
    s[from..to].iter().collect()
}

/// The value a Rust string literal's body stands for.
fn unescape(body: &str) -> String {
    let s: Vec<char> = body.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < s.len() {
        if s[i] != '\\' || i + 1 >= s.len() {
            out.push(s[i]);
            i += 1;
            continue;
        }
        match s[i + 1] {
            'n' => {
                out.push('\n');
                i += 2;
            }
            't' => {
                out.push('\t');
                i += 2;
            }
            'u' if s.get(i + 2) == Some(&'{') => {
                let close = (i + 3..s.len()).find(|&j| s[j] == '}');
                let code = close
                    .and_then(|c| u32::from_str_radix(&text(&s, i + 3, c), 16).ok())
                    .and_then(char::from_u32);
                match (close, code) {
                    (Some(c), Some(ch)) => {
                        out.push(ch);
                        i = c + 1;
                    }
                    _ => {
                        out.push('u');
                        i += 2;
                    }
                }
            }
            '\n' => {
                i += 2;
                while i < s.len() && matches!(s[i], ' ' | '\t' | '\n') {
                    i += 1;
                }
            }
            c => {
                out.push(c);
                i += 2;
            }
        }
    }
    out
}

fn escape(k: &str) -> String {
    k.replace('\\', "\\\\")
        .replace('\n', "\\n")
        .replace('\t', "\\t")
}

/// The file's code: without its test module, comment and attribute lines,
/// and with raw strings emptied.
fn code_of(path: &Path) -> Result<Vec<char>, String> {
    let mut s = read(path)?;
    if let Some(at) = test_module(&s) {
        s.truncate(at);
    }
    let kept: Vec<&str> = s
        .split('\n')
        .filter(|l| {
            let t = l.trim_start();
            !(t.starts_with("//") || t.starts_with("#["))
        })
        .collect();
    let s: Vec<char> = kept.join("\n").chars().collect();
    Ok(empty_plain_raw(&empty_hashed_raw(&s)))
}

/// Where `#[cfg(test)]` followed by `mod tests` starts, if anywhere.
fn test_module(s: &str) -> Option<usize> {
    let mut from = 0;
    while let Some(off) = s[from..].find("#[cfg(test)]") {
        let at = from + off;
        let rest = s[at + "#[cfg(test)]".len()..].trim_start();
        if rest.starts_with("mod tests") {
            return Some(at);
        }
        from = at + 1;
    }
    None
}

/// `r#"…"#` (any number of `#`) becomes `""`.
fn empty_hashed_raw(s: &[char]) -> Vec<char> {
    let mut out = Vec::with_capacity(s.len());
    let mut i = 0;
    while i < s.len() {
        if s[i] == 'r' && starts_word(s, i) && s.get(i + 1) == Some(&'#') {
            let mut hashes = 0;
            while s.get(i + 1 + hashes) == Some(&'#') {
                hashes += 1;
            }
            let open = i + 1 + hashes;
            if s.get(open) == Some(&'"') {
                let close = (open + 1..s.len())
                    .find(|&j| s[j] == '"' && (1..=hashes).all(|h| s.get(j + h) == Some(&'#')));
                if let Some(c) = close {
                    out.extend(['"', '"']);
                    i = c + 1 + hashes;
                    continue;
                }
            }
        }
        out.push(s[i]);
        i += 1;
    }
    out
}

/// `r"…"` becomes `""`.
fn empty_plain_raw(s: &[char]) -> Vec<char> {
    let mut out = Vec::with_capacity(s.len());
    let mut i = 0;
    while i < s.len() {
        if s[i] == 'r'
            && starts_word(s, i)
            && s.get(i + 1) == Some(&'"')
            && let Some(off) = s[i + 2..].iter().position(|&c| c == '"')
        {
            out.extend(['"', '"']);
            i = i + 2 + off + 1;
            continue;
        }
        out.push(s[i]);
        i += 1;
    }
    out
}

/// A string literal found in code, with whether it was a `tr`/`trf` (or a
/// kit `hint`) argument.
struct Literal {
    start: usize,
    end: usize,
    body: String,
    translated: bool,
}

/// Every string literal, left to right, each starting where no word
/// character or `#` comes just before it.
fn literals(s: &[char]) -> Vec<Literal> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < s.len() {
        let free = i == 0 || !(is_word(s[i - 1]) || s[i - 1] == '#');
        if free {
            // `.hint(` is the kit text box's hint, which it translates.
            let call = ["tr(", "trf(", "hint("]
                .into_iter()
                .find(|p| starts_with_at(s, i, p));
            let quote = call.map(|p| skip_space(s, i + p.len()));
            if let Some(q) = quote.filter(|&q| s.get(q) == Some(&'"'))
                && let Some(c) = string_end(s, q)
            {
                out.push(Literal {
                    start: i,
                    end: c + 1,
                    body: text(s, q + 1, c),
                    translated: true,
                });
                i = c + 1;
                continue;
            }
            if s[i] == '"'
                && let Some(c) = string_end(s, i)
            {
                out.push(Literal {
                    start: i,
                    end: c + 1,
                    body: text(s, i + 1, c),
                    translated: false,
                });
                i = c + 1;
                continue;
            }
        }
        i += 1;
    }
    out
}

/// Whether the code just before a literal passes it somewhere it is never
/// shown (a path, an id, a check, a log line…).
fn not_shown(pre: &[char]) -> bool {
    let mut end = pre.len();
    while end > 0 && pre[end - 1].is_whitespace() {
        end -= 1;
    }
    let before_space = &pre[..end];
    if before_space.last() == Some(&'(') {
        let call = &before_space[..end - 1];
        for name in NOT_SHOWN_CALLS {
            let n: Vec<char> = name.chars().collect();
            if call.ends_with(&n) && starts_word(call, call.len() - n.len()) {
                return true;
            }
        }
        if call.ends_with(&['S', 'o', 'm', 'e']) {
            let mut k = call.len() - 4;
            while k > 0 && call[k - 1].is_whitespace() {
                k -= 1;
            }
            if call[..k].ends_with(&['l', 'a', 'b', 'e', 'l', ':']) {
                return true;
            }
        }
    }
    // An `args([` list still open.
    for k in 0..pre.len() {
        if starts_with_at(pre, k, "args(") && starts_word(pre, k) {
            let b = skip_space(pre, k + "args(".len());
            if pre.get(b) == Some(&'[') && !pre[b + 1..].contains(&']') {
                return true;
            }
        }
    }
    false
}

/// Whether a literal is a later argument of a guard call (`GUARD_CALLS`),
/// looking back from it to the call's open bracket over `pre`.
fn guard_note(pre: &[char]) -> bool {
    let mut end = pre.len();
    while end > 0 && pre[end - 1].is_whitespace() {
        end -= 1;
    }
    if end == 0 || pre[end - 1] != ',' {
        return false;
    }
    let mut depth = 0;
    for k in (0..end).rev() {
        match pre[k] {
            ')' | ']' => depth += 1,
            '(' | '[' if depth > 0 => depth -= 1,
            '(' => {
                let call = &pre[..k];
                return GUARD_CALLS.iter().any(|name| {
                    let n: Vec<char> = name.chars().collect();
                    call.ends_with(&n) && starts_word(call, call.len() - n.len())
                });
            }
            ';' | '{' | '}' => break,
            _ => {}
        }
    }
    false
}

/// Whether a literal without spaces reads as a path, file or code name.
fn looks_like_name(lit: &str) -> bool {
    if lit.contains(['/', '\\', '_']) || lit.contains("::") || lit.starts_with('.') {
        return true;
    }
    let s: Vec<char> = lit.chars().collect();
    for (i, _) in s.iter().enumerate().filter(|&(_, &c)| c == '.') {
        for ext in FILE_EXTENSIONS {
            let after = i + 1 + ext.chars().count();
            if starts_with_at(&s, i + 1, ext) && s.get(after).is_none_or(|&c| !is_word(c)) {
                return true;
            }
        }
    }
    false
}

fn has_two_letters(lit: &str) -> bool {
    lit.chars()
        .collect::<Vec<_>>()
        .windows(2)
        .any(|w| w[0].is_ascii_alphabetic() && w[1].is_ascii_alphabetic())
}

/// Labels in the app's own code.
fn app_keys(root: &Path) -> Result<BTreeSet<String>, String> {
    let mut keys = BTreeSet::new();
    for path in rust_files(&root.join(APP))? {
        // What the agent tools say is for AI agents and stays in English.
        let inside = path.strip_prefix(root).unwrap_or(&path);
        if inside.components().any(|c| c.as_os_str() == "agent") {
            continue;
        }
        // Test files (ui_tests.rs and each area's ui_tests_*.rs) show nothing.
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if SKIP_FILES.contains(&name) || name.starts_with("ui_tests") {
            continue;
        }
        let s = code_of(&path)?;
        for lit in literals(&s) {
            let value = unescape(&lit.body);
            if lit.translated {
                keys.insert(value);
                continue;
            }
            if wording(&s, &lit, &value) {
                keys.insert(value);
            }
        }
    }
    Ok(keys)
}

/// Whether a literal outside `tr()` reads as wording the app shows.
fn wording(s: &[char], lit: &Literal, value: &str) -> bool {
    let line_start = s[..lit.start]
        .iter()
        .rposition(|&c| c == '\n')
        .map_or(0, |p| p + 1);
    // As written, a last line with no newline after it drops its last char.
    let line_end = s[lit.end..]
        .iter()
        .position(|&c| c == '\n')
        .map_or(s.len().saturating_sub(1), |p| lit.end + p);
    if line_start <= line_end && text(s, line_start, line_end).contains("assert") {
        return false;
    }
    if value.contains(['{', '}']) || !has_two_letters(value) {
        return false;
    }
    if not_shown(&s[lit.start.saturating_sub(40)..lit.start])
        || guard_note(&s[lit.start.saturating_sub(400)..lit.start])
    {
        return false;
    }
    if looks_like_name(value) && !value.contains(' ') {
        return false;
    }
    if ["http", "/", "~", "-", "."]
        .iter()
        .any(|p| value.starts_with(p))
    {
        return false;
    }
    value.chars().next().is_some_and(char::is_uppercase) || value.trim().contains(' ')
}

/// Strings returned by `pub fn name(self)` / `pub fn label(self)` in the
/// other crates, less those a `fn parse` reads back (names saved in files,
/// not wording).
fn crate_names(root: &Path) -> Result<BTreeSet<String>, String> {
    let mut keys = BTreeSet::new();
    let crates = fs::read_dir(root.join("crates")).map_err(|e| e.to_string())?;
    let mut dirs: Vec<PathBuf> = crates
        .filter_map(Result::ok)
        .map(|e| e.path().join("src"))
        .filter(|p| p.is_dir())
        .collect();
    dirs.sort();
    for dir in dirs {
        for path in rust_files(&dir)? {
            let s = code_of(&path)?;
            let saved = saved_names(&s);
            for (from, to) in name_fns(&s) {
                for body in returned_strings(&s[from..to]) {
                    if !saved.contains(&body) {
                        keys.insert(unescape(&body));
                    }
                }
            }
        }
    }
    Ok(keys)
}

/// String literals followed by `=>`: names a parser matches on.
fn saved_names(s: &[char]) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let mut i = 0;
    while i < s.len() {
        if s[i] == '"'
            && let Some(c) = string_end(s, i)
        {
            let arrow = skip_space(s, c + 1);
            if starts_with_at(s, arrow, "=>") {
                out.insert(text(s, i + 1, c));
                i = arrow + 2;
                continue;
            }
        }
        i += 1;
    }
    out
}

/// The bodies of every `pub fn name(self)` / `pub fn label(self)`: from just
/// after the opening brace to just after the matching closing brace.
fn name_fns(s: &[char]) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < s.len() {
        let head = ["pub fn name(self)", "pub fn label(self)"]
            .into_iter()
            .find(|p| starts_with_at(s, i, p));
        let Some(head) = head else {
            i += 1;
            continue;
        };
        let after = i + head.chars().count();
        let Some(off) = s[after..].iter().position(|&c| c == '{') else {
            i += 1;
            continue;
        };
        let from = after + off + 1;
        let (mut depth, mut j) = (1usize, from);
        while depth > 0 && j < s.len() {
            match s[j] {
                '{' => depth += 1,
                '}' => depth -= 1,
                _ => {}
            }
            j += 1;
        }
        out.push((from, j));
        i = from;
    }
    out
}

/// The string literals that follow a `=>` in a match.
fn returned_strings(s: &[char]) -> Vec<String> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < s.len() {
        if starts_with_at(s, i, "=>") {
            let q = skip_space(s, i + 2);
            if s.get(q) == Some(&'"')
                && let Some(c) = string_end(s, q)
            {
                out.push(text(s, q + 1, c));
                i = c + 1;
                continue;
            }
        }
        i += 1;
    }
    out
}

/// The print file formats' names, the second string of each `f("…", "…"`
/// in `print_file::FORMATS`, shown in the printer settings.
fn format_names(root: &Path) -> Result<BTreeSet<String>, String> {
    let s = code_of(&root.join(FORMATS))?;
    let mut out = BTreeSet::new();
    let mut i = 0;
    while i < s.len() {
        if starts_with_at(&s, i, "f(") && starts_word(&s, i) {
            let q1 = skip_space(&s, i + 2);
            let first_end = (s.get(q1) == Some(&'"'))
                .then(|| {
                    s[q1 + 1..]
                        .iter()
                        .position(|&c| c == '"')
                        .map(|p| q1 + 1 + p)
                })
                .flatten();
            if let Some(e1) = first_end
                && s.get(e1 + 1) == Some(&',')
            {
                let q2 = skip_space(&s, e1 + 2);
                if s.get(q2) == Some(&'"')
                    && let Some(c) = string_end(&s, q2)
                {
                    out.insert(unescape(&text(&s, q2 + 1, c)));
                    i = c + 1;
                    continue;
                }
            }
        }
        i += 1;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// keys.txt must list exactly what the app shows today: run
    /// `cargo run -p i18n-keys` after adding or changing a label.
    #[test]
    fn keys_txt_is_up_to_date() {
        let root = repo_root();
        let fresh = keys_file(&root).expect("labels listed");
        let current = fs::read_to_string(root.join(OUT)).expect("keys.txt read");
        assert!(
            unix_lines(&current) == fresh,
            "{OUT} is out of date: run `cargo run -p i18n-keys`"
        );
    }

    /// On Windows git may check files out with Windows line endings.
    #[test]
    fn windows_line_endings_read_as_plain() {
        assert_eq!(unix_lines("a\r\nb\n\r\n"), "a\nb\n\n");
    }

    fn chars(s: &str) -> Vec<char> {
        s.chars().collect()
    }

    #[test]
    fn unescape_reads_rust_escapes() {
        assert_eq!(
            unescape(r#"a\nb\tc\\d\u{2014}\"e"#),
            "a\nb\tc\\d\u{2014}\"e"
        );
        assert_eq!(unescape("one \\\n    two"), "one two");
    }

    #[test]
    fn literals_skip_raw_strings_and_find_tr_calls() {
        let s = empty_plain_raw(&empty_hashed_raw(&chars(
            r###"let a = r#"Not "this""#; tr("Shown"); x = "Free text";"###,
        )));
        let found: Vec<(String, bool)> = literals(&s)
            .into_iter()
            .map(|l| (l.body, l.translated))
            .collect();
        assert_eq!(
            found,
            [
                (String::new(), false),
                ("Shown".to_string(), true),
                ("Free text".to_string(), false)
            ]
        );
    }

    #[test]
    fn names_paths_and_checks_are_not_wording() {
        assert!(not_shown(&chars("Path::new(")));
        assert!(not_shown(&chars("x.expect(  ")));
        assert!(not_shown(&chars("label: Some(")));
        assert!(not_shown(&chars(".args([\"-a\", ")));
        assert!(!not_shown(&chars("widget(")));
        assert!(guard_note(&chars("audit::setting(&r, ")));
        assert!(guard_note(&chars(
            "audit::not_a_setting(\n    f(a, b).show(ui),\n    "
        )));
        assert!(!guard_note(&chars("Button::new(x, ")));
        assert!(!guard_note(&chars("audit::setting(r); f(x, ")));
        assert!(looks_like_name("model.stl"));
        assert!(looks_like_name("rs_core::x"));
        assert!(!looks_like_name("Save"));
    }
}
