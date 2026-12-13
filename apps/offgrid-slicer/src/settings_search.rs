//! Searching the Prepare panel's settings: the box at the top of the
//! panel keeps, letter by letter, only the settings whose name fits, in
//! their own boxes and in their own order, opens the folds that hold
//! them, shows settings that a switch above them hides, and marks the
//! letters that matched. Clearing it shows the panel as it was.
//!
//! The panel itself is the only list of its settings: nothing here names
//! them. While a search runs, the theme's rows and boxes ask
//! [`row`] and [`level`] whether to draw, so a setting is found exactly
//! as it is drawn. A box draws its rows first and its title and frame
//! only once something in it matched (see `theme::searched_box`), so a box
//! with no match leaves nothing behind: no space, no picture and no
//! control for agents.
//!
//! Matching, the same for people and agents ([`Query`]):
//! - letters are compared in lower case and without accents ("é" is "e",
//!   "ß" is "ss", "ё" is "е");
//! - each word typed must match a word of the name, in any order; one or
//!   two letters match only the start of a word ("ra" finds "Raft", not
//!   "Arrange"), three or more anywhere in a word too (German joins words:
//!   "spitze" finds "Stützenspitze");
//! - a name is matched as shown, in English, and by its synonyms
//!   ([`synonyms`], translated as any label);
//! - a box whose title matches shows all of its settings;
//! - only when nothing matches exactly, words of four letters or more may
//!   have one letter wrong, missing, extra or swapped (two from eight
//!   letters), and the panel says it shows close matches.

use std::cell::{Cell, RefCell};
use std::ops::Range;

use eframe::egui::{self, Color32, FontId, Key, KeyboardShortcut, Modifiers};

use crate::app::App;
use crate::i18n::tr;
use crate::theme;
use crate::ui_kit::segmented;
use crate::ui_kit::tokens::color;
use crate::ui_kit::tokens::size;
use crate::ui_kit::tokens::space;
use crate::ui_kit::{Button, SearchField, Text};

// ===== Matching =============================================================

/// Text as matched: lower case, without accents, with where each of its
/// letters came from in the text as shown.
struct Folded {
    chars: Vec<char>,
    /// For each letter, the byte range of the letter it came from.
    from: Vec<Range<usize>>,
}

/// A letter without its accent, in lower case (one letter may become
/// two: "ß" is "ss", "æ" is "ae").
fn fold_char(c: char, out: &mut Vec<char>) {
    let base = match c {
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' | 'ă' | 'ą' => 'a',
        'À' | 'Á' | 'Â' | 'Ã' | 'Ä' | 'Å' | 'Ā' | 'Ă' | 'Ą' => 'a',
        'ç' | 'ć' | 'č' | 'Ç' | 'Ć' | 'Č' => 'c',
        'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ę' | 'ě' => 'e',
        'È' | 'É' | 'Ê' | 'Ë' | 'Ē' | 'Ę' | 'Ě' => 'e',
        'ì' | 'í' | 'î' | 'ï' | 'Ì' | 'Í' | 'Î' | 'Ï' => 'i',
        'ñ' | 'ń' | 'Ñ' | 'Ń' => 'n',
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'ō' | 'Ò' | 'Ó' | 'Ô' | 'Õ' | 'Ö' | 'Ø' | 'Ō' => {
            'o'
        }
        'ù' | 'ú' | 'û' | 'ü' | 'Ù' | 'Ú' | 'Û' | 'Ü' => 'u',
        'ý' | 'ÿ' | 'Ý' => 'y',
        'ł' | 'Ł' => 'l',
        'ś' | 'š' | 'Ś' | 'Š' => 's',
        'ź' | 'ż' | 'ž' | 'Ź' | 'Ż' | 'Ž' => 'z',
        'ё' | 'Ё' => 'е',
        'ß' => {
            out.extend(['s', 's']);
            return;
        }
        'æ' | 'Æ' => {
            out.extend(['a', 'e']);
            return;
        }
        'œ' | 'Œ' => {
            out.extend(['o', 'e']);
            return;
        }
        // Typographic apostrophes and dashes match the plain ones.
        '’' | '‘' => '\'',
        '–' | '—' => '-',
        c => {
            out.extend(c.to_lowercase());
            return;
        }
    };
    out.push(base);
}

impl Folded {
    fn new(text: &str) -> Self {
        let mut chars = Vec::with_capacity(text.len());
        let mut from = Vec::with_capacity(text.len());
        for (i, c) in text.char_indices() {
            let n = chars.len();
            fold_char(c, &mut chars);
            for _ in n..chars.len() {
                from.push(i..i + c.len_utf8());
            }
        }
        Self { chars, from }
    }

    /// Where each word starts: a letter or digit after anything else.
    fn word_starts(&self) -> Vec<usize> {
        let mut starts = Vec::new();
        let mut was_word = false;
        for (i, c) in self.chars.iter().enumerate() {
            let word = c.is_alphanumeric();
            if word && !was_word {
                starts.push(i);
            }
            was_word = word;
        }
        starts
    }

    /// The byte range, in the text as shown, of letters `r`.
    fn shown(&self, r: Range<usize>) -> Range<usize> {
        self.from[r.start].start..self.from[r.end - 1].end
    }

    fn has_at(&self, at: usize, word: &[char]) -> bool {
        self.chars.get(at..at + word.len()) == Some(word)
    }
}

/// What was typed, ready to match.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Query {
    words: Vec<Vec<char>>,
}

/// How a name matched.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum How {
    /// The words as shown, in the language in use.
    Name,
    /// The English name (the language in use is another).
    English,
    /// One of the name's synonyms.
    Synonym,
    /// The title of the box it is in (or, for a box, its own title).
    Box,
}

impl How {
    pub fn name(self) -> &'static str {
        match self {
            How::Name => "name",
            How::English => "english",
            How::Synonym => "synonym",
            How::Box => "box",
        }
    }
}

impl Query {
    pub fn new(text: &str) -> Self {
        let f = Folded::new(text);
        let words = f
            .chars
            .split(|c| !c.is_alphanumeric())
            .filter(|w| !w.is_empty())
            .map(<[char]>::to_vec)
            .collect();
        Self { words }
    }

    pub fn is_empty(&self) -> bool {
        self.words.is_empty()
    }

    /// Where each typed word matches `text` (byte ranges of the text as
    /// shown, every place each word matches), or `None` when a word
    /// matches nowhere. `close`: allow typos (see the module notes).
    pub fn find(&self, text: &str, close: bool) -> Option<Vec<Range<usize>>> {
        if self.words.is_empty() {
            return None;
        }
        let f = Folded::new(text);
        let starts = f.word_starts();
        let mut out = Vec::new();
        for w in &self.words {
            let n = out.len();
            for &s in &starts {
                if f.has_at(s, w) {
                    out.push(f.shown(s..s + w.len()));
                }
            }
            if out.len() == n && w.len() >= 3 {
                for s in 0..f.chars.len() {
                    if f.has_at(s, w) {
                        out.push(f.shown(s..s + w.len()));
                    }
                }
            }
            if out.len() == n && close {
                out.extend(close_matches(&f, &starts, w));
            }
            if out.len() == n {
                return None;
            }
        }
        out.sort_by_key(|r| r.start);
        Some(out)
    }

    /// Whether `text` matches (see [`Query::find`]).
    pub fn matches(&self, text: &str, close: bool) -> bool {
        self.find(text, close).is_some()
    }
}

/// The starts of words in `f` that `w` matches with a typo or two.
fn close_matches(f: &Folded, starts: &[usize], w: &[char]) -> Vec<Range<usize>> {
    if w.len() < 4 {
        return Vec::new();
    }
    let most = if w.len() >= 8 { 2 } else { 1 };
    let mut out = Vec::new();
    for &s in starts {
        let end = f.chars[s..]
            .iter()
            .position(|c| !c.is_alphanumeric())
            .map_or(f.chars.len(), |e| s + e);
        let word = &f.chars[s..end];
        // The word's start as long as what was typed, give or take the
        // letters a typo adds or drops.
        let best = (w.len().saturating_sub(most)..=w.len() + most)
            .filter(|&l| l > 0 && l <= word.len())
            .filter(|&l| edits(&word[..l], w) <= most)
            .max();
        if let Some(l) = best {
            out.push(f.shown(s..s + l));
        }
    }
    out
}

/// Letters to change, add, drop or swap (two side by side) to turn `a`
/// into `b`.
fn edits(a: &[char], b: &[char]) -> usize {
    let (n, m) = (a.len(), b.len());
    let mut d = vec![vec![0usize; m + 1]; n + 1];
    for (i, row) in d.iter_mut().enumerate() {
        row[0] = i;
    }
    for (j, cell) in d[0].iter_mut().enumerate() {
        *cell = j;
    }
    for i in 1..=n {
        for j in 1..=m {
            let cost = usize::from(a[i - 1] != b[j - 1]);
            d[i][j] = (d[i - 1][j] + 1)
                .min(d[i][j - 1] + 1)
                .min(d[i - 1][j - 1] + cost);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                d[i][j] = d[i][j].min(d[i - 2][j - 2] + 1);
            }
        }
    }
    d[n][m]
}

/// Other words people use for a setting, by its English name: each list
/// is a label like any other, so every language has its own.
pub fn synonyms(english: &str) -> Option<&'static str> {
    Some(match english {
        "Raft" => "base, brim, pad, foundation",
        "Exposure time" | "Bottom exposure" | "Bottom exposure time" => "cure, curing, light time",
        "Bottom layers" => "burn-in, first layers, base layers",
        "Lift distance" | "Lift" => "peel, retract",
        "Contact diameter" => "tip size, touch point",
        "Shaft diameter" => "trunk, pillar",
        "Hollow and drain holes" | "Hollow" => "shell, empty, infill",
        "Drain holes" => "vent, hole",
        "Image" => "anti-aliasing, AA, smoothing, blur",
        "Layer height" => "resolution, thickness",
        "Bracing and plate grid" => "cross bars, braces, grid",
        "Spacing" => "gap, distance",
        "Orientation" => "tilt, angle, rotate",
        "Position" => "move, place",
        "Scale" => "size, resize",
        "Rotation" => "turn, angle",
        _ => return None,
    })
}

// ===== The search while the panel is drawn ==================================

/// A setting the search found, as the panel shows it.
#[derive(Clone, Debug)]
pub struct Found {
    /// Its name as shown.
    pub name: String,
    /// Its English name.
    pub english: String,
    pub how: How,
    /// The titles of the boxes it is in, outermost first, as shown.
    pub boxes: Vec<String>,
    /// Where it is, in window points.
    pub rect: egui::Rect,
    /// The control the keyboard goes to (Enter in the search box).
    pub control: Option<egui::Id>,
}

/// One box or fold being drawn.
struct Level {
    /// Its title matched (or an outer one did): all of it shows.
    all: bool,
    /// Something in it matched.
    matched: bool,
    title: Option<String>,
}

struct Scope {
    query: Query,
    close: bool,
    levels: Vec<Level>,
    /// Inside a row being drawn: what it holds draws as it is.
    in_row: u32,
    found: Vec<Found>,
}

thread_local! {
    static SCOPE: RefCell<Option<Scope>> = const { RefCell::new(None) };
}

/// Whether `ui` is part of a search's panel and not a row's own parts
/// (popups and menus a setting opens draw as they are).
fn filtering(ui: &egui::Ui) -> bool {
    ui.layer_id().order == egui::Order::Background
        && SCOPE.with_borrow(|s| s.as_ref().is_some_and(|s| s.in_row == 0))
}

/// Whether a search runs on the panel being drawn.
pub fn active(ui: &egui::Ui) -> bool {
    filtering(ui)
}

/// How a name matches the search: as shown (with where), in English, by
/// a synonym. `None`: it does not.
fn match_name(q: &Query, close: bool, english: &str) -> Option<(How, Vec<Range<usize>>)> {
    let shown = tr(english);
    if let Some(r) = q.find(shown, close) {
        return Some((How::Name, r));
    }
    if shown != english && q.matches(english, close) {
        return Some((How::English, Vec::new()));
    }
    let syn = synonyms(english)?;
    (q.matches(syn, close) || q.matches(tr(syn), close)).then(|| (How::Synonym, Vec::new()))
}

/// A row's name as the search sees it: where its letters matched, and
/// whether it is one of the search's finds.
#[derive(Default)]
pub struct Hit {
    ranges: Vec<Range<usize>>,
    found: bool,
    control: Cell<Option<egui::Id>>,
    /// A box title's place in the finds, to note where it was drawn.
    index: Option<usize>,
}

impl Hit {
    /// `shown`'s words for a label in `color`, the matched letters marked.
    pub fn text(&self, ui: &egui::Ui, shown: &str, color: Color32) -> egui::WidgetText {
        if !self.found {
            return Text::tinted(shown, color).into();
        }
        self.styled(shown, egui::TextStyle::Body.resolve(ui.style()), color)
    }

    /// [`Hit::text`] in `font`.
    pub fn styled(&self, shown: &str, font: FontId, color: Color32) -> egui::WidgetText {
        if !self.found {
            return Text::body(shown).font(font).color(color).into();
        }
        // A find reads in the text's own ink, not the labels' grey.
        let plain = egui::TextFormat::simple(font, color::text());
        mark(shown, &self.ranges, plain).into()
    }

    /// The control that the keyboard goes to for this row.
    pub fn control(&self, id: egui::Id) {
        if self.control.get().is_none() {
            self.control.set(Some(id));
        }
    }

    /// Where a box's title was drawn (it is drawn after what it holds).
    pub fn drawn(&self, rect: egui::Rect) {
        if let Some(i) = self.index {
            SCOPE.with_borrow_mut(|s| {
                if let Some(f) = s.as_mut().and_then(|s| s.found.get_mut(i)) {
                    f.rect = rect;
                }
            });
        }
    }
}

/// `text` in `plain` with the letters in `ranges` (byte ranges of `text`)
/// on the search's mark.
fn mark(text: &str, ranges: &[Range<usize>], plain: egui::TextFormat) -> egui::text::LayoutJob {
    let marked = egui::TextFormat {
        background: color::search_mark(),
        ..plain.clone()
    };
    let mut job = egui::text::LayoutJob::default();
    let mut add = |piece: &str, f: &egui::TextFormat| {
        if !piece.is_empty() {
            job.append(piece, 0.0, f.clone());
        }
    };
    let mut at = 0;
    for r in ranges {
        // Overlapping words: mark on from where the last one ended.
        let start = r.start.max(at);
        if r.end <= start {
            continue;
        }
        add(&text[at..start], &plain);
        add(&text[start..r.end], &marked);
        at = r.end;
    }
    add(&text[at..], &plain);
    job
}

/// Draw a setting's row, named `english` (its label before translation),
/// if the search shows it: its name matches, or its box's title did.
/// `draw` gets the row's [`Hit`] to mark its name. With no search, the
/// row draws as it is. `None`: the row is not shown.
pub fn row<R>(
    ui: &mut egui::Ui,
    english: &str,
    draw: impl FnOnce(&mut egui::Ui, &Hit) -> R,
) -> Option<R> {
    if !filtering(ui) {
        return Some(draw(ui, &Hit::default()));
    }
    let (hit, how) = row_hit(english)?;
    let r = in_row(|| ui.scope(|ui| draw(ui, &hit)));
    row_shown(ui, english, how, &hit, r.response.rect);
    Some(r.inner)
}

/// [`row`] for one widget, drawn straight into `ui` (no scope of its
/// own), so a wrapping row ([`wrapped`]) can move it whole to its next
/// line as egui does with any widget.
fn widget_row(
    ui: &mut egui::Ui,
    english: &str,
    draw: impl FnOnce(&mut egui::Ui, &Hit) -> egui::Response,
) -> Option<egui::Response> {
    if !filtering(ui) {
        return Some(draw(ui, &Hit::default()));
    }
    let (hit, how) = row_hit(english)?;
    let r = in_row(|| draw(ui, &hit));
    row_shown(ui, english, how, &hit, r.rect);
    Some(r)
}

/// Whether a search shows the row `english`: its [`Hit`] and how it was
/// found, or `None` when it is left out.
fn row_hit(english: &str) -> Option<(Hit, How)> {
    let (matched, all) = SCOPE.with_borrow(|s| {
        let s = s.as_ref().expect("searching");
        let all = s.levels.last().is_some_and(|l| l.all);
        (match_name(&s.query, s.close, english), all)
    });
    if matched.is_none() && !all {
        return None;
    }
    // Every row shown is a find: by its own name, or as part of a box
    // whose title matched.
    let how = matched.as_ref().map_or(How::Box, |m| m.0);
    let hit = Hit {
        found: matched.is_some(),
        ranges: matched.map(|m| m.1).unwrap_or_default(),
        control: Cell::new(None),
        index: None,
    };
    Some((hit, how))
}

/// Run `draw` as a searched row's inside.
fn in_row<R>(draw: impl FnOnce() -> R) -> R {
    SCOPE.with_borrow_mut(|s| s.as_mut().expect("searching").in_row += 1);
    let r = draw();
    SCOPE.with_borrow_mut(|s| s.as_mut().expect("searching").in_row -= 1);
    r
}

/// A searched row drawn at `rect`: noted among the finds, marked when
/// its own name matched.
fn row_shown(ui: &egui::Ui, english: &str, how: How, hit: &Hit, rect: egui::Rect) {
    shown(english, how, rect, hit.control.get());
    if hit.found {
        mark_row(ui, rect);
    }
}

/// Note a shown row `english` among the finds (its boxes have something
/// in them now).
fn shown(english: &str, how: How, rect: egui::Rect, control: Option<egui::Id>) {
    SCOPE.with_borrow_mut(|s| {
        let s = s.as_mut().expect("searching");
        for l in &mut s.levels {
            l.matched = true;
        }
        let boxes = s.levels.iter().filter_map(|l| l.title.clone()).collect();
        s.found.push(Found {
            name: tr(english).to_string(),
            english: english.to_string(),
            how,
            boxes,
            rect,
            control,
        });
    });
}

/// A find's mark at the panel's edge, beside its row.
fn mark_row(ui: &egui::Ui, rect: egui::Rect) {
    let x = ui.clip_rect().left().max(rect.left() - 6.0);
    ui.painter().vline(
        x,
        rect.y_range().shrink(3.0),
        egui::Stroke::new(2.0, color::ACCENT),
    );
}

/// Any one control named `english` (an icon button, a toggle, a menu),
/// as a searched [`row`]: shown if its name matches, its name not marked.
/// The keyboard and agents reach it.
pub fn control(
    ui: &mut egui::Ui,
    english: &str,
    draw: impl FnOnce(&mut egui::Ui) -> egui::Response,
) -> egui::Response {
    row(ui, english, |ui, hit| {
        let r = draw(ui);
        hit.control(r.id);
        r
    })
    .unwrap_or_else(|| left_out(ui, english))
}

/// A menu button named `english` holding `items`: as [`control`], also
/// shown (and found under the item's name) when one of its items matches,
/// as "export" finds the menu with "Export preset…" in it.
pub fn menu(
    ui: &mut egui::Ui,
    english: &str,
    items: &[&str],
    draw: impl FnOnce(&mut egui::Ui) -> egui::Response,
) -> egui::Response {
    let name = std::iter::once(english)
        .chain(items.iter().copied())
        .find(|n| shows(ui, n))
        .unwrap_or(english);
    control(ui, name, draw)
}

/// Choices side by side in equal columns ([`rows::segmented`]), named
/// `names`: in a search, all of them when any one matches (they are one
/// control), each that matched a find that reaches its own choice.
pub fn segmented(
    ui: &mut egui::Ui,
    names: &[&str],
    mut each: impl FnMut(&mut egui::Ui, usize) -> egui::Response,
) {
    if !filtering(ui) {
        crate::rows::segmented(ui, names.len(), |ui, k| {
            each(ui, k);
        });
        return;
    }
    let (hits, all) = SCOPE.with_borrow(|s| {
        let s = s.as_ref().expect("searching");
        let all = s.levels.last().is_some_and(|l| l.all);
        let hits: Vec<Option<How>> = names
            .iter()
            .map(|n| match_name(&s.query, s.close, n).map(|m| m.0))
            .collect();
        (hits, all)
    });
    let any = hits.iter().any(Option::is_some);
    if !any && !all {
        return;
    }
    let mut ids = vec![None; names.len()];
    SCOPE.with_borrow_mut(|s| s.as_mut().expect("searching").in_row += 1);
    let r = ui.scope(|ui| {
        crate::rows::segmented(ui, names.len(), |ui, k| ids[k] = Some(each(ui, k).id));
    });
    SCOPE.with_borrow_mut(|s| s.as_mut().expect("searching").in_row -= 1);
    for (k, name) in names.iter().enumerate() {
        if any && hits[k].is_none() {
            continue;
        }
        shown(name, hits[k].unwrap_or(How::Box), r.response.rect, ids[k]);
    }
    if any {
        mark_row(ui, r.response.rect);
    }
}

/// [`row`] for a control drawn as it is (a check box or button not
/// drawn by the theme): shown if its name matches, its name not marked.
pub fn item<R>(
    ui: &mut egui::Ui,
    english: &str,
    draw: impl FnOnce(&mut egui::Ui) -> R,
) -> Option<R> {
    row(ui, english, |ui, _| draw(ui))
}

/// What a control the search leaves out answers: never clicked or
/// changed, and nowhere.
fn left_out(ui: &egui::Ui, english: &str) -> egui::Response {
    ui.interact(
        egui::Rect::NOTHING,
        ui.scope_id().with(("searched_out", english)),
        egui::Sense::hover(),
    )
}

/// One widget named `english`, as a searched [`row`] drawn straight into
/// `ui` (a kit button): `draw` gets the row's [`Hit`] to mark its words.
/// Left out by a search, it answers as never clicked.
pub fn widget(
    ui: &mut egui::Ui,
    english: &str,
    draw: impl FnOnce(&mut egui::Ui, &Hit) -> egui::Response,
) -> egui::Response {
    widget_row(ui, english, draw).unwrap_or_else(|| left_out(ui, english))
}

/// A choice ([`segmented::toggle`]) named `english`, as a searched [`row`].
pub fn toggle(
    ui: &mut egui::Ui,
    on: bool,
    icon: Option<crate::icons::Icon>,
    english: &str,
) -> egui::Response {
    widget_row(ui, english, |ui, hit| {
        let r = match icon {
            Some(icon) => crate::icons::toggle(ui, on, icon, english),
            None => segmented::toggle(ui, on, english),
        };
        hit.control(r.id);
        r
    })
    .unwrap_or_else(|| left_out(ui, english))
}

/// Controls side by side, wrapping onto more lines (`horizontal_wrapped`):
/// in a search, only those that show, and no line at all when none do.
pub fn wrapped(ui: &mut egui::Ui, body: impl FnOnce(&mut egui::Ui)) {
    // A control that does not fit goes whole to the next row; without
    // this egui squeezes its words into what is left of the row, one
    // letter a line. Text meant to flow asks for `.wrap()` itself.
    let body = |ui: &mut egui::Ui| {
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
        body(ui);
    };
    if !filtering(ui) {
        ui.horizontal_wrapped(body);
        return;
    }
    // One row high to start, as `horizontal_wrapped` is: its controls
    // centre in that row, and further rows grow below it.
    let room = ui.available_rect_before_wrap();
    let first_row = egui::Rect::from_min_size(
        room.min,
        egui::vec2(room.width(), ui.spacing().interact_size.y),
    );
    let mut line = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(first_row)
            .layout(egui::Layout::left_to_right(egui::Align::Center).with_main_wrap(true)),
    );
    body(&mut line);
    let r = line.min_rect();
    if r.width() > 0.5 && r.height() > 0.5 {
        ui.allocate_rect(r, egui::Sense::hover());
    }
}

/// Settings greyed out unless `enabled` (`add_enabled_ui`): in a search,
/// only those that show, and no room at all when none do.
pub fn enabled<R>(ui: &mut egui::Ui, enabled: bool, body: impl FnOnce(&mut egui::Ui) -> R) -> R {
    if !filtering(ui) {
        return ui.add_enabled_ui(enabled, body).inner;
    }
    let mut group = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(ui.available_rect_before_wrap())
            .layout(*ui.layout()),
    );
    if !enabled {
        group.disable();
    }
    let r = body(&mut group);
    let rect = group.min_rect();
    if rect.width() > 0.5 && rect.height() > 0.5 {
        ui.allocate_rect(rect, egui::Sense::hover());
    }
    r
}

/// Draw controls that belong with the setting named `english` (choices
/// that set it, a button for it): shown whenever that setting shows, not
/// a find of their own.
pub fn along<R>(
    ui: &mut egui::Ui,
    english: &str,
    draw: impl FnOnce(&mut egui::Ui) -> R,
) -> Option<R> {
    if !filtering(ui) {
        return Some(draw(ui));
    }
    let show = SCOPE.with_borrow(|s| {
        let s = s.as_ref().expect("searching");
        s.levels.last().is_some_and(|l| l.all) || match_name(&s.query, s.close, english).is_some()
    });
    if !show {
        return None;
    }
    SCOPE.with_borrow_mut(|s| s.as_mut().expect("searching").in_row += 1);
    let r = draw(ui);
    SCOPE.with_borrow_mut(|s| s.as_mut().expect("searching").in_row -= 1);
    Some(r)
}

/// Draw the parts of a box that are not settings (notes, pictures,
/// spacing): only when its whole box shows (no search, or its title
/// matched).
pub fn extra<R>(ui: &mut egui::Ui, draw: impl FnOnce(&mut egui::Ui) -> R) -> Option<R> {
    if !filtering(ui) {
        return Some(draw(ui));
    }
    let all = SCOPE.with_borrow(|s| {
        s.as_ref()
            .is_some_and(|s| s.levels.last().is_some_and(|l| l.all))
    });
    all.then(|| draw(ui))
}

/// Whether a row named `english` shows: no search, or it matches, or its
/// box shows whole. (A row drawn through [`row`] finds this out itself.)
pub fn shows(ui: &egui::Ui, english: &str) -> bool {
    !filtering(ui)
        || SCOPE.with_borrow(|s| {
            let s = s.as_ref().expect("searching");
            s.levels.last().is_some_and(|l| l.all)
                || match_name(&s.query, s.close, english).is_some()
        })
}

/// Whether to draw what only a search shows (the settings a switch
/// hides while it is off).
pub fn shows_hidden(ui: &egui::Ui) -> bool {
    filtering(ui)
}

/// Draw the inside of a box or fold titled `title` (English, or `None`
/// for a box without a title) in a search: whether anything in it
/// matched, and its title's [`Hit`]. With no search, `body` draws as it
/// is and the box counts as matched.
pub fn level(
    ui: &mut egui::Ui,
    title: Option<&str>,
    body: impl FnOnce(&mut egui::Ui),
) -> (bool, Hit) {
    if !filtering(ui) {
        body(ui);
        return (true, Hit::default());
    }
    let (matched, all) = SCOPE.with_borrow(|s| {
        let s = s.as_ref().expect("searching");
        let all = s.levels.last().is_some_and(|l| l.all);
        let m = title.and_then(|t| match_name(&s.query, s.close, t));
        (m, all)
    });
    let title_found = matched.is_some();
    let index = SCOPE.with_borrow_mut(|s| {
        let s = s.as_mut().expect("searching");
        let boxes: Vec<String> = s.levels.iter().filter_map(|l| l.title.clone()).collect();
        s.levels.push(Level {
            all: all || title_found,
            matched: title_found,
            title: title.map(|t| tr(t).to_string()),
        });
        // A matching box is a find of its own, before what it holds.
        let (Some((how, _)), Some(t)) = (&matched, title) else {
            return None;
        };
        s.found.push(Found {
            name: tr(t).to_string(),
            english: t.to_string(),
            how: if *how == How::Name { How::Box } else { *how },
            boxes,
            rect: egui::Rect::NOTHING,
            control: None,
        });
        Some(s.found.len() - 1)
    });
    body(ui);
    let any = SCOPE.with_borrow_mut(|s| {
        let s = s.as_mut().expect("searching");
        let l = s.levels.pop().expect("level");
        if l.matched
            && let Some(up) = s.levels.last_mut()
        {
            up.matched = true;
        }
        l.matched
    });
    let hit = Hit {
        found: title_found,
        ranges: matched.map(|m| m.1).unwrap_or_default(),
        control: Cell::new(None),
        index,
    };
    (any, hit)
}

// ===== The search box =======================================================

/// The search box's state, app-wide.
#[derive(Default)]
pub struct SearchUi {
    /// What is typed.
    pub text: String,
    /// The finds of the panel's last drawing, in the panel's order.
    pub found: Vec<Found>,
    /// The last drawing found nothing exactly and shows close matches.
    pub close: bool,
    /// The part of the panel in sight, when the finds were drawn.
    pub in_sight: Option<egui::Rect>,
    /// The find Up and Down are on (an index into `found`).
    pub current: Option<usize>,
    /// Bring the current find into view on the next drawing.
    scroll: bool,
    /// Put the keyboard in the search box on the next drawing.
    pub focus_box: bool,
    /// The same, with the cursor after what is typed.
    focus_end: bool,
    /// Put the keyboard on this control on the next drawing.
    focus_control: Option<egui::Id>,
    /// The query whose finds `found` holds, and whether exact matches
    /// were tried for it.
    looked_for: Option<(String, usize)>,
}

impl SearchUi {
    pub fn searching(&self) -> bool {
        !Query::new(&self.text).is_empty()
    }

    /// Set what is typed (as typing it would), keeping the current find
    /// only if the text is the same.
    pub fn set(&mut self, text: &str) {
        if self.text != text {
            self.text = text.to_string();
            self.current = None;
        }
    }

    /// Letters typed with no field to type into (`typing`): they go on
    /// what is in the box, which takes the keyboard with the cursor at the
    /// end, for the rest of the word.
    pub fn type_in(&mut self, text: &str) {
        let mut now = std::mem::take(&mut self.text);
        now.push_str(text);
        self.set(&now);
        self.focus_end = true;
    }
}

/// The search box's accessible name: what agents call it.
pub const BOX_NAME: &str = "Search settings";

fn box_id() -> egui::Id {
    egui::Id::unique("settings search box")
}

/// Cmd+F, from anywhere: the Prepare step's search box.
pub fn shortcut(app: &mut App, ctx: &egui::Context) {
    let f = KeyboardShortcut::new(Modifiers::COMMAND, Key::F);
    if ctx.input_mut(|i| i.consume_shortcut(&f)) {
        app.screen = crate::app::Screen::Prepare;
        app.search.focus_box = true;
    }
}

/// The search box, at the top of the Prepare panel: the box itself, with
/// a clear button inside it and the count of finds after it.
pub fn bar(app: &mut App, ui: &mut egui::Ui) {
    let s = &mut app.search;
    let id = box_id();
    let had_focus = ui.memory(|m| m.has_focus(id));
    // Keys the box answers before it draws (it would take Enter and Esc).
    if had_focus {
        let (up, down, enter, esc) = ui.input_mut(|i| {
            (
                i.consume_key(Modifiers::NONE, Key::ArrowUp),
                i.consume_key(Modifiers::NONE, Key::ArrowDown),
                i.consume_key(Modifiers::NONE, Key::Enter),
                i.consume_key(Modifiers::NONE, Key::Escape),
            )
        });
        let n = s.found.len();
        if n > 0 && (up || down) {
            s.current = Some(match (s.current, down) {
                (None, true) => 0,
                (None, false) => n - 1,
                (Some(c), true) => (c + 1) % n,
                (Some(c), false) => (c + n - 1) % n,
            });
            s.scroll = true;
        }
        if enter && n > 0 {
            let c = s.current.unwrap_or(0).min(n - 1);
            s.current = Some(c);
            s.scroll = true;
            s.focus_control = s.found[c].control;
        }
        if esc {
            if s.text.is_empty() {
                ui.memory_mut(|m| m.surrender_focus(id));
            } else {
                s.set("");
            }
        }
    }
    let count = s.searching().then(|| {
        if s.found.is_empty() {
            String::new()
        } else {
            crate::i18n::trf("{} found", &[&s.found.len()])
        }
    });
    let mut cleared = false;
    let r = ui
        .horizontal(|ui| {
            ui.set_min_height(size::ROW_H);
            let count_w = count.as_ref().map_or(0.0, |c| {
                let g = ui.painter().layout_no_wrap(
                    c.clone(),
                    egui::TextStyle::Body.resolve(ui.style()),
                    color::muted(),
                );
                g.size().x + ui.spacing().item_spacing.x
            });
            let w = (ui.available_width() - count_w).max(80.0);
            let found = SearchField::new(&mut s.text, BOX_NAME)
                .id(id)
                // Up, Down and Esc are the search's (egui would move or
                // drop the keyboard).
                .owns_keys()
                .width(w)
                .clear_help("Clear the search (Esc)")
                .show(ui);
            cleared = found.cleared;
            let r = found
                .response
                .on_hover_text(tr("Type to show only the settings that match (Cmd+F)"));
            if let Some(c) = &count {
                ui.label(Text::muted(c));
            }
            r
        })
        .inner;
    if cleared {
        s.set("");
        s.focus_box = true;
    }
    if r.changed() {
        s.current = None;
    }
    if std::mem::take(&mut s.focus_end) {
        r.request_focus();
        crate::ui_kit::cursor_at_end(ui.ctx(), id, &s.text);
    }
    if std::mem::take(&mut s.focus_box) {
        r.request_focus();
        // Cmd+F again picks what is typed, to type over it.
        crate::ui_kit::select_all(ui.ctx(), id, &s.text);
    }
    // The rows start a gap below the box, outside the scrolling, so a row
    // scrolled up is cut at a clean edge, not right under the box.
    ui.add_space((space::M - ui.spacing().item_spacing.y).max(0.0));
}

/// Draw the Prepare panel through `panel`, searched when something is
/// typed in the box; then the empty state, and keep the finds.
pub fn panel(app: &mut App, ui: &mut egui::Ui, panel: impl FnOnce(&mut App, &mut egui::Ui)) {
    let query = Query::new(&app.search.text);
    if query.is_empty() {
        app.search.found.clear();
        app.search.close = false;
        app.search.looked_for = None;
        app.search.current = None;
        panel(app, ui);
        return;
    }
    // Close matches only when the exact search found nothing (kept for
    // this text and language until either changes).
    let key = (app.search.text.clone(), crate::i18n::current());
    let close = app.search.looked_for.as_ref() == Some(&key) && app.search.close;
    SCOPE.with_borrow_mut(|s| {
        *s = Some(Scope {
            query: query.clone(),
            close,
            levels: Vec::new(),
            in_row: 0,
            found: Vec::new(),
        });
    });
    // `SCOPE` is cleared even if the panel panics, so the next frame does
    // not draw as if searching.
    struct Clear;
    impl Drop for Clear {
        fn drop(&mut self) {
            SCOPE.with_borrow_mut(|s| *s = None);
        }
    }
    let guard = Clear;
    panel(app, ui);
    let found = SCOPE
        .with_borrow_mut(|s| s.take().map(|s| s.found))
        .unwrap_or_default();
    drop(guard);
    let s = &mut app.search;
    s.in_sight = Some(ui.clip_rect());
    s.found = found;
    s.close = close || s.found.is_empty();
    s.looked_for = Some(key);
    if s.found.is_empty() && !close {
        // Nothing exact: look again at once for close matches, so the
        // empty state never flashes.
        ui.ctx().request_discard("settings_search_close");
    }
    if let Some(c) = s.current {
        if c >= s.found.len() {
            s.current = None;
        } else {
            let f = &s.found[c];
            if f.rect.is_positive() {
                ui.painter().rect_stroke(
                    f.rect.expand(3.0),
                    4,
                    egui::Stroke::new(1.5, color::ACCENT),
                    egui::StrokeKind::Outside,
                );
                if std::mem::take(&mut s.scroll) {
                    ui.scroll_to_rect(f.rect, Some(egui::Align::Center));
                }
            }
        }
    }
    if let Some(id) = s.focus_control.take() {
        ui.memory_mut(|m| m.request_focus(id));
    }
    if s.close && !s.found.is_empty() {
        crate::rows::note(
            ui,
            &crate::i18n::trf(
                "No exact match. Showing close matches for '{}'.",
                &[&s.text.trim()],
            ),
        );
    }
    if s.found.is_empty() {
        empty_state(app, ui);
    }
}

/// What the panel shows when nothing matches.
fn empty_state(app: &mut App, ui: &mut egui::Ui) {
    let text = app.search.text.trim().to_string();
    theme::info(ui, "No settings found", |ui| {
        ui.label(Text::ink(crate::i18n::trf(
            "No settings match '{}'.",
            &[&text],
        )));
        if app.selected.is_none() {
            ui.label(Text::muted(tr(
                "A model's own settings show when it is selected.",
            )));
        }
        ui.label(Text::muted(tr(
            "The resin's settings are in Print settings (Cmd+R).",
        )));
        if Button::new("Open Print settings")
            .icon(crate::icons::Icon::Resin)
            .show(ui)
            .clicked()
        {
            crate::settings_ui::open_resin_settings(app);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(q: &str, text: &str) -> Option<Vec<&'static str>> {
        let text: &'static str = Box::leak(text.to_string().into_boxed_str());
        Query::new(q)
            .find(text, false)
            .map(|rs| rs.into_iter().map(|r| &text[r]).collect())
    }

    #[test]
    fn short_words_match_only_word_starts() {
        assert_eq!(found("ra", "Raft"), Some(vec!["Ra"]));
        assert_eq!(found("ra", "Arrange all objects"), None);
        assert_eq!(
            found("ra", "Own raft for the selected model"),
            Some(vec!["ra"])
        );
        assert_eq!(found("r", "Shaft diameter"), None);
    }

    #[test]
    fn longer_words_match_inside_words() {
        assert_eq!(found("ran", "Arrange all objects"), Some(vec!["ran"]));
        assert_eq!(found("spitze", "Stützenspitze"), Some(vec!["spitze"]));
    }

    #[test]
    fn every_word_must_match_in_any_order() {
        assert_eq!(found("tip len", "Tip length"), Some(vec!["Tip", "len"]));
        assert_eq!(
            found("length tip", "Tip length"),
            Some(vec!["Tip", "length"])
        );
        assert_eq!(found("tip width", "Tip length"), None);
    }

    #[test]
    fn accents_and_case_do_not_matter() {
        assert_eq!(
            found("elevation", "Élévation du modèle"),
            Some(vec!["Élévation"])
        );
        assert_eq!(found("STÜTZ", "Stützen"), Some(vec!["Stütz"]));
        assert_eq!(found("stutz", "Stützen"), Some(vec!["Stütz"]));
        assert_eq!(found("strasse", "Straße"), Some(vec!["Straße"]));
        assert_eq!(found("подъем", "Подъём"), Some(vec!["Подъём"]));
        assert_eq!(found("сло", "Высота слоя"), Some(vec!["сло"]));
    }

    #[test]
    fn typos_only_when_asked_and_long_enough() {
        let q = Query::new("exposre");
        assert!(q.find("Exposure time", false).is_none());
        let r = q.find("Exposure time", true).expect("close match");
        assert_eq!(&"Exposure time"[r[0].clone()], "Exposure");
        // Swapped letters.
        assert!(Query::new("thikcness").matches("Thickness", true));
        // Short words never guess.
        assert!(!Query::new("rat").matches("Raft", true));
        assert!(!Query::new("zzzz").matches("Raft", true));
    }

    #[test]
    fn empty_and_punctuation_are_no_query() {
        assert!(Query::new("").is_empty());
        assert!(Query::new("  ,. ").is_empty());
        assert_eq!(found("tip-len", "Tip length"), Some(vec!["Tip", "len"]));
    }

    #[test]
    fn synonyms_find_their_setting() {
        assert_eq!(
            match_name(&Query::new("brim"), false, "Raft").map(|m| m.0),
            Some(How::Synonym)
        );
        assert_eq!(
            match_name(&Query::new("raf"), false, "Raft").map(|m| m.0),
            Some(How::Name)
        );
        assert!(match_name(&Query::new("brim"), false, "Thickness").is_none());
    }

    #[test]
    fn marks_split_the_text_where_it_matched() {
        let plain = egui::TextFormat::simple(FontId::proportional(13.0), Color32::WHITE);
        let parts = |job: &egui::text::LayoutJob| -> Vec<String> {
            job.sections
                .iter()
                .map(|s| job.text[s.byte_range.start.0..s.byte_range.end.0].to_owned())
                .collect()
        };
        let job = mark("Raft under raft", &[0..2, 11..13], plain.clone());
        assert_eq!(parts(&job), ["Ra", "ft under ", "ra", "ft"]);
        assert_eq!(job.sections[0].format.background, color::search_mark());
        // A letter the search folds ("ß" found by "ss") is marked as
        // written.
        let q = Query::new("stra");
        let ranges = q.find("Straße breit", false).expect("matches");
        let job = mark("Straße breit", &ranges, plain);
        assert_eq!(parts(&job), ["Stra", "ße breit"]);
    }
}
