//! First-run setup: four short steps over the window the first time the
//! app opens (and from Help › Welcome and setup).
//!
//! 1. Welcome: what the app is.
//! 2. Printer and resin: the two choices every print starts from.
//! 3. Network: says why the app looks for the printer on the network and
//!    what macOS's "accept incoming network connections?" question means,
//!    *before* anything opens a network socket. Only "Look for my printer"
//!    starts the search, so macOS asks right then, over this card.
//! 4. First print: bring in a model, press P, check and print.
//!
//! The window is brought to the front while the setup shows, so any
//! question macOS asks lands over the app that asked it.

use crate::i18n::tr;
use eframe::egui;

use crate::app::App;
use crate::theme;
use crate::ui_kit::tokens::color;
use crate::ui_kit::tokens::space;
use crate::ui_kit::tokens::text;
use crate::ui_kit::{Button, Keycap, Look, Surface, Text};

/// The setup's steps, in order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Welcome,
    Printer,
    Network,
    FirstPrint,
}

const STEPS: [Step; 4] = [
    Step::Welcome,
    Step::Printer,
    Step::Network,
    Step::FirstPrint,
];

impl Step {
    fn index(self) -> usize {
        STEPS.iter().position(|s| *s == self).unwrap_or(0)
    }

    /// Its name for agents (`get_state`'s `setup.step`).
    pub fn name(self) -> &'static str {
        match self {
            Step::Welcome => "welcome",
            Step::Printer => "printer_and_resin",
            Step::Network => "network",
            Step::FirstPrint => "first_print",
        }
    }
}

/// The setup's window title, as agents name it.
pub const WINDOW: &str = "Set up OffGrid Slicer";

/// Width of the setup's card, inside its margins.
const WIDTH: f32 = 400.0;

#[derive(Default)]
pub struct Onboarding {
    /// The step showing, while the setup runs.
    pub step: Option<Step>,
    /// The network step started a search this time.
    searched: bool,
    /// Frames still to ask the system to bring the window to the front
    /// (it is not shown yet on the very first frame).
    raise: u8,
    /// The app's icon, for the welcome.
    icon: Option<egui::TextureHandle>,
    /// A list (a picker's) was open last frame: Escape closed it.
    list_was_open: bool,
}

/// At launch: start the setup on a first run; returns whether to look for
/// the printer now, which is only once the person has said so. People
/// from before the setup asked (the tour already seen) answered macOS long
/// ago and keep the search.
pub fn at_launch(app: &mut App) -> bool {
    let p = &mut app.settings.prefs;
    if p.tour_seen && p.network_search.is_none() {
        p.network_search = Some(true);
        app.settings.mark_prefs();
    }
    if !app.settings.prefs.tour_seen {
        start(app);
    }
    app.settings.prefs.network_search == Some(true)
}

/// Show the setup from its first step.
pub fn start(app: &mut App) {
    app.onboarding.step = Some(Step::Welcome);
    app.onboarding.searched = false;
    app.onboarding.raise = 3;
    app.tour.step = None;
}

/// Whether the setup is showing (the app's shortcuts wait meanwhile).
pub fn showing(app: &App) -> bool {
    app.onboarding.step.is_some()
}

/// The setup for agents: the step, and on the network step whether the
/// search runs and what it found.
pub fn state(app: &App) -> Option<serde_json::Value> {
    let step = app.onboarding.step?;
    let mut v = serde_json::json!({
        "step": step.name(),
        "number": step.index() + 1,
        "of": STEPS.len(),
        "window": WINDOW,
    });
    if step == Step::Network {
        v["searching"] = app.printer_ui.is_discovering().into();
        v["searched"] = app.onboarding.searched.into();
        v["found"] = app
            .printer_ui
            .discovered
            .iter()
            .map(|p| format!("{} {}", p.name, p.ip))
            .collect::<Vec<_>>()
            .into();
    }
    Some(v)
}

fn finish(app: &mut App) {
    app.onboarding.step = None;
    // Skipped before the network step: nothing looks by itself until the
    // person turns it on (Settings › Look for printers at start, or Find
    // printers in the Printer panel).
    if app.settings.prefs.network_search.is_none() {
        app.settings.prefs.network_search = Some(false);
    }
    app.settings.prefs.tour_seen = true;
    app.settings.mark_prefs();
}

/// What a button (or Enter or Escape) asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Act {
    Go(Step),
    Skip,
    Search,
    UsbOnly,
    Tour,
    OpenModel,
}

/// Draw the setup's card, if it shows.
pub fn show(app: &mut App, ctx: &egui::Context) {
    let Some(step) = app.onboarding.step else {
        return;
    };
    if app.onboarding.raise > 0 {
        app.onboarding.raise -= 1;
        ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        ctx.request_repaint();
    }
    let searching = step == Step::Network && app.onboarding.searched;
    let id = egui::Id::unique("first-run setup");
    let mut area = egui::Modal::default_area(id)
        .accessible_name(tr(WINDOW))
        .role(egui::accesskit::Role::Window);
    if searching {
        // macOS puts its question near the top of the screen: keep the
        // card's words clear of it.
        area = area.anchor(egui::Align2::CENTER_BOTTOM, egui::vec2(0.0, -64.0));
    }
    let mut act = None;
    egui::Modal::new(id)
        .area(area)
        .backdrop_color(color::scrim())
        .frame(Surface::sheet().inner_margin(egui::Margin::symmetric(24, 20)))
        .show(ctx, |ui| {
            ui.set_width(WIDTH);
            ui.spacing_mut().item_spacing.y = 12.0;
            header(ui, step);
            act = match step {
                Step::Welcome => welcome(app, ui),
                Step::Printer => printer(app, ui),
                Step::Network => network(app, ui),
                Step::FirstPrint => first_print(ui),
            };
        });
    // Enter is the step's main button and Escape skips, unless a list is
    // or was just open (the key closes it) or a button has the keyboard
    // (Enter presses that one).
    let list_open = egui::Popup::is_any_open(ctx);
    let list_was_open = std::mem::replace(&mut app.onboarding.list_was_open, list_open);
    if act.is_none() && !list_open && !list_was_open {
        let (enter, esc) = ctx.input(|i| {
            (
                i.key_pressed(egui::Key::Enter),
                i.key_pressed(egui::Key::Escape),
            )
        });
        let focused = ctx.memory(|m| m.focused().is_some());
        if esc {
            act = Some(Act::Skip);
        } else if enter && !focused {
            act = main_act(app, step);
        }
    }
    let Some(act) = act else { return };
    match act {
        Act::Go(s) => app.onboarding.step = Some(s),
        Act::Skip => finish(app),
        Act::Search => {
            app.settings.prefs.network_search = Some(true);
            app.settings.mark_prefs();
            app.onboarding.searched = true;
            // In front before the search, so macOS's question is over it.
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            app.printer_ui.discover(ctx);
        }
        Act::UsbOnly => {
            app.settings.prefs.network_search = Some(false);
            app.settings.mark_prefs();
            app.onboarding.step = Some(Step::FirstPrint);
        }
        Act::Tour => {
            finish(app);
            crate::tour::start(app);
        }
        Act::OpenModel => {
            finish(app);
            app.import_dialog();
        }
    }
}

/// The main button's act on each step, for Enter.
fn main_act(app: &App, step: Step) -> Option<Act> {
    Some(match step {
        Step::Welcome => Act::Go(Step::Printer),
        Step::Printer => Act::Go(Step::Network),
        Step::Network if !app.onboarding.searched => Act::Search,
        Step::Network => Act::Go(Step::FirstPrint),
        Step::FirstPrint => Act::OpenModel,
    })
}

/// "SET UP · STEP 2 OF 4" and the step's dots.
fn header(ui: &mut egui::Ui, step: Step) {
    ui.horizontal(|ui| {
        let n = step.index();
        ui.label(Text::eyebrow(&crate::i18n::trf(
            "Set up · step {} of {}",
            &[&(n + 1), &STEPS.len()],
        )));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            theme::step_dots(ui, n, STEPS.len());
        });
    });
}

fn title(ui: &mut egui::Ui, text: &str) {
    ui.label(Text::ink(tr(text)).family(text::semibold()).size(22.0));
}

fn body(ui: &mut egui::Ui, text: &str) {
    ui.label(Text::soft(text));
}

/// The buttons along the card's foot: `left` at the left, `right` at the
/// right with the main one last.
fn foot(ui: &mut egui::Ui, left: &[(Look, &str, Act)], right: &[(Look, &str, Act)]) -> Option<Act> {
    let mut act = None;
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        for (kind, text, a) in left {
            if Button::new(text).look(*kind).tall().show(ui).clicked() {
                act = Some(*a);
            }
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            for (kind, text, a) in right.iter().rev() {
                if Button::new(text).look(*kind).tall().show(ui).clicked() {
                    act = Some(*a);
                }
            }
        });
    });
    act
}

fn welcome(app: &mut App, ui: &mut egui::Ui) -> Option<Act> {
    ui.horizontal(|ui| {
        let icon = app.onboarding.icon.get_or_insert_with(|| {
            let img = crate::app_icon::window_icon().map_or_else(
                || egui::ColorImage::new([1, 1], vec![color::ACCENT]),
                |i| {
                    egui::ColorImage::from_rgba_unmultiplied(
                        [i.width as usize, i.height as usize],
                        &i.rgba,
                    )
                },
            );
            ui.ctx()
                .load_texture("setup: app icon", img, egui::TextureOptions::LINEAR)
        });
        ui.add(egui::Image::new((icon.id(), egui::vec2(48.0, 48.0))).alt_text("OffGrid Slicer"));
        ui.add_space(4.0);
        title(ui, "Welcome to OffGrid Slicer");
    });
    body(
        ui,
        tr(
            "It gets your models ready for your resin printer and sends them to it. \
            Three quick steps, about a minute, and you are ready to print.",
        ),
    );
    foot(
        ui,
        &[(Look::Ghost, "Skip setup", Act::Skip)],
        &[(Look::Attention, "Get started", Act::Go(Step::Printer))],
    )
}

fn printer(app: &mut App, ui: &mut egui::Ui) -> Option<Act> {
    title(ui, "Your printer and resin");
    body(
        ui,
        tr("Exposure, lift and the file type all come from these two. \
            You can change them any time in the Prepare panel."),
    );
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = 6.0;
        crate::settings_ui::printer_and_resin(app, ui);
    });
    foot(
        ui,
        &[(Look::Ghost, "Back", Act::Go(Step::Welcome))],
        &[(Look::Primary, "Continue", Act::Go(Step::Network))],
    )
}

/// One of macOS's answers and what it means here.
fn answer(ui: &mut egui::Ui, name: &str, meaning: &str) {
    const NAME_W: f32 = 92.0;
    ui.horizontal_top(|ui| {
        ui.allocate_ui_with_layout(
            egui::vec2(NAME_W, 16.0),
            egui::Layout::left_to_right(egui::Align::Min),
            |ui| {
                ui.set_min_width(NAME_W);
                ui.label(Text::eyebrow(name).color(color::text()));
            },
        );
        ui.allocate_ui_with_layout(
            egui::vec2(ui.available_width(), 0.0),
            egui::Layout::top_down(egui::Align::Min),
            |ui| ui.label(Text::soft(tr(meaning))),
        );
    });
}

fn network(app: &mut App, ui: &mut egui::Ui) -> Option<Act> {
    if !app.onboarding.searched {
        title(ui, "Find your printer on Wi-Fi");
        body(
            ui,
            tr("OffGrid Slicer can look for your printer on your network, \
                so you can send prints to it without a USB stick."),
        );
        Surface::tile()
            .inner_margin(egui::Margin::symmetric(14, 12))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = 8.0;
                ui.label(Text::ink(tr(
                    "Next, macOS asks whether OffGrid Slicer may accept incoming \
                     network connections. Your printer needs this to take a file \
                     from your Mac.",
                )));
                answer(ui, "Allow", "Finds your printer and sends prints over Wi-Fi.");
                answer(
                    ui,
                    "Don't allow",
                    "Everything else still works. Save prints to a USB stick and plug it into the printer.",
                );
            });
        ui.label(Text::help(tr(
            "You can change your answer later in System Settings › Network › Firewall.",
        )));
        return foot(
            ui,
            &[(Look::Quiet, "Use a USB stick only", Act::UsbOnly)],
            &[(Look::Primary, "Look for my printer", Act::Search)],
        );
    }
    if app.printer_ui.is_discovering() {
        title(ui, "Looking for your printer…");
        ui.add(
            egui::ProgressBar::new(0.0)
                .animate(true)
                .desired_height(4.0),
        );
        body(
            ui,
            tr(
                "If macOS asks now, choose Allow to send prints over Wi-Fi, \
                or Deny to use a USB stick.",
            ),
        );
    } else if let Some(p) = app.printer_ui.discovered.first() {
        title(ui, "Found your printer");
        body(
            ui,
            &crate::i18n::trf(
                "{} at {}. Prints can go to it over Wi-Fi.",
                &[&p.name, &p.ip],
            ),
        );
    } else {
        title(ui, "No printer found yet");
        body(
            ui,
            tr(
                "Check it is on and on the same Wi-Fi as this Mac. Find printers \
                in the Printer panel looks again, or save prints to a USB stick.",
            ),
        );
    }
    foot(
        ui,
        &[],
        &[(Look::Primary, "Continue", Act::Go(Step::FirstPrint))],
    )
}

/// A numbered line of the first print's steps.
fn numbered(ui: &mut egui::Ui, n: usize, head: &str, add: impl FnOnce(&mut egui::Ui)) {
    ui.horizontal_top(|ui| {
        Surface::pill()
            .inner_margin(egui::Margin::symmetric(7, 2))
            .show(ui, |ui| {
                ui.label(Text::key(n.to_string()));
            });
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = space::XXS;
            ui.label(Text::title(tr(head)));
            add(ui);
        });
    });
}

fn first_print(ui: &mut egui::Ui) -> Option<Act> {
    title(ui, "Make your first print");
    let soft = |ui: &mut egui::Ui, text: &str| {
        ui.label(Text::soft(tr(text)));
    };
    numbered(ui, 1, "Bring in a model", |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            soft(ui, "Drop an STL, OBJ or 3MF on the window, or press");
            Keycap::show(ui, "Cmd+O");
        });
    });
    numbered(ui, 2, "Press P", |ui| {
        soft(
            ui,
            "It turns, supports, arranges and slices everything in one go.",
        );
    });
    numbered(ui, 3, "Check and print", |ui| {
        soft(
            ui,
            "Look through the layers in Preview, then send it to the printer or save it to a USB stick.",
        );
    });
    foot(
        ui,
        &[(Look::Ghost, "Show me around", Act::Tour)],
        &[
            (Look::Quiet, "Done", Act::Skip),
            (Look::Primary, "Open a model…", Act::OpenModel),
        ],
    )
}
