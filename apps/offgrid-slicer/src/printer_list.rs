//! The printer list: every printer the app knows, to search and pick from.
//! Each shows the maker's own product photo (our drawing when there is
//! none), its exact name, its screen, build volume and print file, how far
//! it is supported, and a link to the maker's page. Using one does what
//! picking it in the printer profile list does, and can also switch to
//! resin settings for it: the ones last used with it, else the maker's
//! recommended ones. Agents get the same list,
//! in the same order, from `find_printers`, and pick with `choose_printer`.

use eframe::egui;
use rs_core::PrinterProfile;
use rs_core::profiles::{self, PHROZEN_REVO_14K, PHROZEN_REVO_16K, PHROZEN_REVO_16K_MAX};

use crate::app::App;
use crate::i18n::{tr, trf};
use crate::icons::Icon;
use crate::settings_ui::ProfileRef;
use crate::ui_kit::tokens::color;
use crate::ui_kit::tokens::radius;
use crate::ui_kit::{Button, Checkbox, SearchField, StatusDot, Surface, Text};

/// The window's state.
pub struct PrinterList {
    pub open: bool,
    /// What is typed in its search box.
    pub query: String,
    /// Also switch to resin settings for the printer picked: the ones last
    /// used with it, else the maker's recommended ones when the app has
    /// them.
    pub makers_resin: bool,
}

impl Default for PrinterList {
    fn default() -> Self {
        Self {
            open: false,
            query: String::new(),
            makers_resin: true,
        }
    }
}

/// How far the app supports a printer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    /// Printed on: its files are known to work.
    Ready,
    /// Set up from the maker's published facts, not yet printed on.
    Untested,
    /// Listed, but the app cannot make its files yet: why.
    NotYet(&'static str),
    /// One of the user's own printer profiles.
    Yours,
}

impl Status {
    /// As the list shows it.
    pub fn text(self) -> &'static str {
        match self {
            Self::Ready => "Ready",
            Self::Untested => "Untested",
            Self::NotYet(_) => "Not supported yet",
            Self::Yours => "Your printer",
        }
    }

    /// As agents get it.
    pub fn id(self) -> &'static str {
        match self {
            Self::Ready => "ready",
            Self::Untested => "untested",
            Self::NotYet(_) => "not_supported_yet",
            Self::Yours => "yours",
        }
    }

    /// What it means, in a sentence.
    pub fn meaning(self) -> &'static str {
        match self {
            Self::Ready => "Printed on: its files are known to work",
            Self::Untested => "Set up from the maker's published facts; not printed on yet",
            Self::NotYet(why) => why,
            Self::Yours => "A printer profile you saved",
        }
    }

    fn tone(self) -> color::Status {
        match self {
            Self::Ready => color::Status::Ok,
            Self::Untested | Self::Yours => color::Status::Working,
            Self::NotYet(_) => color::Status::Attention,
        }
    }
}

/// The facts a printer's entry shows.
#[derive(Debug, Clone, PartialEq)]
pub struct Facts {
    pub pixels: [u32; 2],
    pub pixel_um: [f64; 2],
    pub volume_mm: [f64; 3],
    /// The print file, as its extension (".prz").
    pub file: String,
}

impl Facts {
    fn of(p: &PrinterProfile) -> Self {
        let file = rs_formats::print_file::ending(p).trim_start_matches('.');
        Self {
            pixels: [p.resolution_x, p.resolution_y],
            pixel_um: [p.pixel_size_x_mm() * 1000.0, p.pixel_size_y_mm() * 1000.0],
            volume_mm: [p.size_x_mm, p.size_y_mm, p.size_z_mm],
            file: format!(".{file}"),
        }
    }

    /// One line: "15104 × 6230 px · 20 × 26 µm · 302.4 × 162 × 300 mm · .prz".
    pub fn line(&self) -> String {
        let n = |v: f64| {
            let s = format!("{v:.2}");
            s.trim_end_matches('0').trim_end_matches('.').to_owned()
        };
        format!(
            "{} × {} px · {} × {} µm · {} × {} × {} mm · {}",
            self.pixels[0],
            self.pixels[1],
            n(self.pixel_um[0]),
            n(self.pixel_um[1]),
            n(self.volume_mm[0]),
            n(self.volume_mm[1]),
            n(self.volume_mm[2]),
            self.file
        )
    }
}

/// One printer in the list.
#[derive(Debug, Clone)]
pub struct Entry {
    /// The maker, as it writes its name ("Phrozen").
    pub brand: String,
    /// The model, as the maker writes it ("Sonic Mighty Revo 16K MAX").
    pub model: String,
    /// Other names people use for it.
    pub aliases: &'static [&'static str],
    pub status: Status,
    /// The maker's page for it.
    pub product_page: Option<&'static str>,
    pub facts: Facts,
    /// What using it picks; none while it is not supported.
    pub profile: Option<(ProfileRef, PrinterProfile)>,
    /// Its photo, by printer code (see [`PHOTOS`]).
    pub code: String,
}

impl Entry {
    /// Maker and model: "Phrozen Sonic Mighty Revo 16K MAX".
    pub fn name(&self) -> String {
        if self.brand.is_empty() {
            self.model.clone()
        } else {
            format!("{} {}", self.brand, self.model)
        }
    }

    /// Whether it is the printer `p` is set up as.
    pub fn is(&self, p: &PrinterProfile) -> bool {
        self.profile.as_ref().is_some_and(|(_, q)| q.name == p.name)
    }

    /// Whether the app has the maker's photo of it.
    pub fn has_photo(&self) -> bool {
        photo_bytes(&self.code).is_some()
    }

    /// Whether every word of `query` is in its names, ignoring case and
    /// spaces ("revo max", "16k", "mighty", "prz").
    fn matches(&self, query: &str) -> bool {
        let squash = |s: &str| {
            s.chars()
                .filter(|c| !c.is_whitespace())
                .flat_map(char::to_lowercase)
                .collect::<String>()
        };
        let mut names = vec![self.name(), self.facts.file.clone()];
        names.extend(self.aliases.iter().map(|a| (*a).to_owned()));
        if let Some((_, p)) = &self.profile {
            names.push(p.name.clone());
        }
        let hay = names
            .iter()
            .map(|n| squash(n))
            .collect::<Vec<_>>()
            .join("|");
        query.split_whitespace().all(|w| hay.contains(&squash(w)))
    }
}

/// What the app knows of a built-in printer beyond its profile.
struct Known {
    profile: &'static str,
    brand: &'static str,
    model: &'static str,
    aliases: &'static [&'static str],
    page: &'static str,
    ready: bool,
}

/// The printers whose maker's names and pages are recorded; any other
/// built-in is listed under the first word of its profile's name. Names
/// are raw strings: makers' names, never translated.
const KNOWN: [Known; 4] = [
    Known {
        profile: r"Elegoo Saturn 4 Ultra",
        brand: r"Elegoo",
        model: r"Saturn 4 Ultra",
        aliases: &[r"S4U", r"Saturn 4 Ultra 12K"],
        page: "https://www.elegoo.com/products/saturn-4-ultra-12k-10inch-monochrome-lcd-resin-3d-printer",
        ready: true,
    },
    Known {
        profile: PHROZEN_REVO_16K_MAX,
        brand: r"Phrozen",
        model: r"Sonic Mighty Revo 16K MAX",
        aliases: &[r"Revo MAX", r"Mighty Revo MAX"],
        page: "https://phrozen3d.com/en/products/sonic-mighty-revo-max",
        ready: false,
    },
    Known {
        profile: PHROZEN_REVO_16K,
        brand: r"Phrozen",
        model: r"Sonic Mighty Revo 16K",
        aliases: &[r"Sonic Mighty 16K", r"Mighty 16K"],
        page: "https://phrozen3d.com/en/products/sonic-mighty-16k-printer",
        ready: false,
    },
    Known {
        profile: PHROZEN_REVO_14K,
        brand: r"Phrozen",
        model: r"Sonic Mighty Revo 14K",
        aliases: &[r"Sonic Mighty Revo", r"Revo 14K"],
        page: "https://phrozen3d.com/en/products/sonic-mighty-revo",
        ready: false,
    },
];

/// Why the Sonic Mighty 8K is listed but cannot be used.
const ENCRYPTED: &str = "It reads only an encrypted print file the app cannot write yet; Phrozen says newer firmware also reads .prz, which is still to be tried on a real printer";

/// Every printer, built-in ones by maker, then the user's own: the
/// list's order. `user` are the user's printer profiles (file, values).
pub fn entries(user: &[(String, PrinterProfile)]) -> Vec<Entry> {
    let mut out: Vec<Entry> = profiles::builtin_printers()
        .into_iter()
        .map(|p| {
            let known = KNOWN.iter().find(|k| k.profile == p.name);
            let (brand, model) = match known {
                Some(k) => (k.brand.to_owned(), k.model.to_owned()),
                None => match p.name.split_once(' ') {
                    Some((b, m)) => (b.to_owned(), m.to_owned()),
                    None => (String::new(), p.name.clone()),
                },
            };
            Entry {
                brand,
                model,
                aliases: known.map_or(&[], |k| k.aliases),
                status: if known.is_some_and(|k| k.ready) {
                    Status::Ready
                } else {
                    Status::Untested
                },
                product_page: known.map(|k| k.page),
                facts: Facts::of(&p),
                code: p.model_code.clone(),
                profile: Some((ProfileRef::Builtin(p.name.clone()), p)),
            }
        })
        .collect();
    // Phrozen's Sonic Mighty 8K: its facts from Phrozen's product page.
    out.push(Entry {
        brand: r"Phrozen".into(),
        model: r"Sonic Mighty 8K".into(),
        aliases: &[r"Mighty 8K"],
        status: Status::NotYet(ENCRYPTED),
        product_page: Some("https://phrozen3d.com/en/products/sonic-mighty-8k"),
        facts: Facts {
            pixels: [7680, 4320],
            pixel_um: [28.0, 28.0],
            volume_mm: [218.0, 123.0, 235.0],
            file: ".ctb".into(),
        },
        profile: None,
        code: "psmi8k".into(),
    });
    // By maker (alphabetically), each maker's printers as listed.
    out.sort_by_key(|e| e.brand.to_lowercase());
    out.extend(user.iter().map(|(file, p)| Entry {
        brand: String::new(),
        model: p.name.clone(),
        aliases: &[],
        status: Status::Yours,
        product_page: None,
        facts: Facts::of(p),
        code: p.model_code.clone(),
        profile: Some((ProfileRef::User(file.clone()), p.clone())),
    }));
    out
}

/// The entries matching `query` (all for an empty one), in list order.
pub fn search<'a>(all: &'a [Entry], query: &str) -> Vec<&'a Entry> {
    all.iter().filter(|e| e.matches(query)).collect()
}

/// The list as the app has it now.
pub fn all(app: &App) -> Vec<Entry> {
    entries(&crate::settings_ui::user_printers(app))
}

// ----- Photos -----------------------------------------------------------------

/// Product photos built into the app, by printer code (240 × 240 PNG).
/// None ship today: every printer gets its drawing.
pub(crate) const PHOTOS: &[(&str, &[u8])] = &[];

fn photo_bytes(code: &str) -> Option<&'static [u8]> {
    PHOTOS.iter().find(|(c, _)| *c == code).map(|(_, b)| *b)
}

/// The photo of printer `code` as a texture, read once.
fn photo(ctx: &egui::Context, code: &str) -> Option<egui::TextureHandle> {
    let bytes = photo_bytes(code)?;
    let id = egui::Id::unique(("printer_photo", code));
    if let Some(t) = ctx.data(|d| d.get_temp::<egui::TextureHandle>(id)) {
        return Some(t);
    }
    let img = image::load_from_memory_with_format(bytes, image::ImageFormat::Png)
        .ok()?
        .to_rgba8();
    let size = [img.width() as usize, img.height() as usize];
    let pixels = egui::ColorImage::from_rgba_unmultiplied(size, img.as_raw());
    let t = ctx.load_texture(
        format!("printer_photo_{code}"),
        pixels,
        egui::TextureOptions::LINEAR,
    );
    ctx.data_mut(|d| d.insert_temp(id, t.clone()));
    Some(t)
}

/// A printer's picture in `rect`: the maker's photo of printer `code`
/// when the app has one, else our drawing of it (or of a resin printer,
/// for one the app has no drawing of).
pub fn picture(ui: &egui::Ui, rect: egui::Rect, code: &str) {
    match photo(ui.ctx(), code) {
        Some(t) => {
            // A photo on white: a light tile by night too, so it never
            // looks cut out.
            ui.painter()
                .rect_filled(rect, radius::INNER, egui::Color32::WHITE);
            egui::Image::new((t.id(), rect.size()))
                .corner_radius(radius::INNER)
                .paint_at(ui, rect);
        }
        None => crate::printer_art::paint(ui, rect, code),
    }
}

// ----- Using one --------------------------------------------------------------

/// Use `e`, and the maker's resin settings for it when asked and the app
/// has them: what was used, for a message.
pub fn use_entry(app: &mut App, e: &Entry, makers_resin: bool) -> Result<UsedPrinter, String> {
    let Some((sel, values)) = e.profile.clone() else {
        return Err(trf(
            "{} is not supported yet: {}",
            &[&e.name(), &tr(e.status.meaning())],
        ));
    };
    let name = values.name.clone();
    // The resin in use goes with the printer in use, to come back to.
    crate::settings_ui::remember_resin(app);
    crate::settings_ui::use_printer(app, sel, values);
    let resin = if makers_resin {
        crate::settings_ui::use_last_resin(app, &name)
            .or_else(|| crate::settings_ui::use_makers_resin(app, &name))
    } else {
        None
    };
    Ok(UsedPrinter {
        printer: e.name(),
        resin,
    })
}

/// What [`use_entry`] used.
pub struct UsedPrinter {
    pub printer: String,
    /// The maker's resin settings, when they were used too.
    pub resin: Option<String>,
}

impl UsedPrinter {
    pub fn message(&self) -> String {
        match &self.resin {
            Some(r) => trf("Using the {}, with {}", &[&self.printer, r]),
            None => trf("Using the {}", &[&self.printer]),
        }
    }
}

// ----- The window ---------------------------------------------------------------

/// The button that opens the list (beside the printer profile list).
pub fn open_button(app: &mut App, ui: &mut egui::Ui) {
    if Button::new("Printer list…")
        .icon(Icon::Search)
        .show(ui)
        .on_hover_text(tr(
            "Every printer the app knows, with the maker's photo, to search and pick from",
        ))
        .clicked()
    {
        app.printer_list.open = true;
    }
}

const PICTURE: f32 = 72.0;

/// The window (Printer list…).
pub fn window(app: &mut App, ctx: &egui::Context) {
    if !app.printer_list.open {
        return;
    }
    let search_box = egui::Id::unique("printer_list_search");
    if crate::app::search_window_escape(ctx, &mut app.printer_list.query, search_box) {
        app.printer_list.open = false;
        return;
    }
    let all = all(app);
    let mut open = true;
    let mut used: Option<Entry> = None;
    let mut page: Option<&'static str> = None;
    let centre = ctx.content_rect().center();
    egui::Window::new(tr("Printer list"))
        .open(&mut open)
        .pivot(egui::Align2::CENTER_CENTER)
        .default_pos(centre)
        .default_size([600.0, 560.0])
        .resizable(true)
        .collapsible(false)
        .show(ctx, |ui| {
            let list = &mut app.printer_list;
            SearchField::new(&mut list.query, "Search printers")
                .id(search_box)
                .show(ui);
            Checkbox::new(&mut list.makers_resin, "Also switch to resin settings for this printer: the ones last used with it, else the maker's recommended ones").show(ui);
            ui.add_space(6.0);
            let found = search(&all, &list.query);
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    if found.is_empty() {
                        ui.label(
                            Text::muted(trf("No printer matches “{}”", &[&list.query.trim()])),
                        );
                    }
                    let mut brand: Option<&str> = None;
                    for e in found {
                        if brand != Some(e.brand.as_str()) {
                            brand = Some(e.brand.as_str());
                            ui.add_space(6.0);
                            let heading = if e.brand.is_empty() {
                                tr("Your printers")
                            } else {
                                &e.brand
                            };
                            ui.label(Text::title(heading));
                        }
                        match card(ui, e, e.is(&app.printer)) {
                            Some(Act::Use) => used = Some(e.clone()),
                            Some(Act::Page(url)) => page = Some(url),
                            None => {}
                        }
                    }
                });
        });
    if let Some(url) = page {
        crate::external::open_url(app, url);
    }
    if let Some(e) = used {
        let makers_resin = app.printer_list.makers_resin;
        match use_entry(app, &e, makers_resin) {
            Ok(u) => {
                app.message = Some((u.message(), false));
                open = false;
            }
            Err(m) => app.message = Some((m, true)),
        }
    }
    app.printer_list.open = open;
}

/// What a card's buttons asked for.
enum Act {
    Use,
    Page(&'static str),
}

/// One printer's card: its picture, name, facts and status, and its
/// buttons.
fn card(ui: &mut egui::Ui, e: &Entry, in_use: bool) -> Option<Act> {
    let mut act = None;
    let name = e.name();
    Surface::outlined()
        .inner_margin(egui::Margin::same(8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let (rect, _) =
                    ui.allocate_exact_size(egui::Vec2::splat(PICTURE), egui::Sense::hover());
                picture(ui, rect, &e.code);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 3.0;
                    ui.label(Text::title(&name));
                    ui.label(Text::muted(e.facts.line()));
                    ui.horizontal(|ui| {
                        StatusDot::show(ui, e.status.tone().color());
                        ui.label(Text::muted(tr(e.status.text())))
                            .on_hover_text(tr(e.status.meaning()));
                    });
                    if let Status::NotYet(why) = e.status {
                        ui.label(Text::help(tr(why)));
                    }
                    ui.horizontal(|ui| {
                        if in_use {
                            Button::new("In use")
                                .enabled(false)
                                .show(ui)
                                .accessible_name(trf("{} is in use", &[&name]));
                        } else if e.profile.is_some()
                            && Button::new("Use this printer")
                                .show(ui)
                                .accessible_name(trf("Use {}", &[&name]))
                                .clicked()
                        {
                            act = Some(Act::Use);
                        }
                        if let Some(url) = e.product_page
                            && Button::new("Product page")
                                .icon(Icon::Globe)
                                .show(ui)
                                .accessible_name(trf("Product page of {}", &[&name]))
                                .on_hover_text(url)
                                .clicked()
                        {
                            act = Some(Act::Page(url));
                        }
                    });
                });
            });
        });
    act
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(query: &str) -> Vec<String> {
        let all = entries(&[]);
        search(&all, query).iter().map(|e| e.name()).collect()
    }

    #[test]
    fn searches_find_printers_by_any_of_their_names() {
        assert_eq!(names("revo max"), ["Phrozen Sonic Mighty Revo 16K MAX"]);
        assert_eq!(names("REVOMAX"), ["Phrozen Sonic Mighty Revo 16K MAX"]);
        let k16 = names("16k");
        for n in [
            "Elegoo Saturn 4 Ultra 16K",
            "Phrozen Sonic Mighty Revo 16K MAX",
            "Phrozen Sonic Mighty Revo 16K",
        ] {
            assert!(k16.iter().any(|k| k == n), "{n}: {k16:?}");
        }
        assert_eq!(
            names("prz"),
            [
                "Phrozen Sonic Mighty Revo 16K MAX",
                "Phrozen Sonic Mighty Revo 16K",
                "Phrozen Sonic Mighty Revo 14K",
            ]
        );
        assert_eq!(names("mighty 8k"), ["Phrozen Sonic Mighty 8K"]);
        assert!(names("zzqx").is_empty());
        assert_eq!(names("").len(), entries(&[]).len());
    }

    #[test]
    fn every_printer_is_listed_once_and_grouped_by_maker() {
        let all = entries(&[]);
        assert_eq!(all.len(), profiles::builtin_printers().len() + 1);
        let mut seen = std::collections::HashSet::new();
        for e in &all {
            assert!(seen.insert(e.name()), "twice: {}", e.name());
            assert!(!e.brand.is_empty(), "{}", e.name());
        }
        // Each maker's printers together.
        let brands: Vec<&str> = all.iter().map(|e| e.brand.as_str()).collect();
        let mut runs = brands.clone();
        runs.dedup();
        let mut unique = runs.clone();
        unique.sort_unstable();
        unique.dedup();
        assert_eq!(runs.len(), unique.len(), "{runs:?}");
        // Only the 8K cannot be used, and it says why.
        for e in &all {
            assert_eq!(e.profile.is_none(), matches!(e.status, Status::NotYet(_)));
        }
        let ready: Vec<String> = all
            .iter()
            .filter(|e| e.status == Status::Ready)
            .map(Entry::name)
            .collect();
        assert_eq!(ready, ["Elegoo Saturn 4 Ultra"]);
    }

    #[test]
    fn product_pages_are_the_makers_own() {
        for e in entries(&[]) {
            if let Some(url) = e.product_page {
                let maker = match e.brand.as_str() {
                    "Elegoo" => "https://www.elegoo.com/",
                    "Phrozen" => "https://phrozen3d.com/",
                    b => panic!("{b}: {url}"),
                };
                assert!(url.starts_with(maker), "{url}");
            }
        }
    }

    #[test]
    fn facts_read_as_one_line() {
        let all = entries(&[]);
        let max = all
            .iter()
            .find(|e| e.model == "Sonic Mighty Revo 16K MAX")
            .unwrap();
        assert_eq!(
            max.facts.line(),
            "15104 × 6230 px · 20.02 × 26 µm · 302.4 × 161.98 × 300 mm · .prz"
        );
    }
}
