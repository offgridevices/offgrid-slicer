//! Batch: turn many model files into print files in one go. Each file goes
//! through the same steps as by hand — import, optional scale, turn and
//! lift, hollowing, auto-orient and automatic supports with the current
//! settings, drain holes, slice — and its print file (or, if asked, a
//! project or the model with its supports) is written to the chosen folder.
//! The results list each file's print time, resin, cost and height with
//! their totals, and can be saved as a report.

use crate::i18n::tr;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};

use eframe::egui;
use rs_scene::ObjectKind;

use crate::app::App;
use crate::icons::Icon;
use crate::theme;
use crate::ui_kit::segmented;
use crate::ui_kit::tokens::color;
use crate::ui_kit::tokens::size;
use crate::ui_kit::tokens::text;
use crate::ui_kit::{Button, Checkbox, Text, TextField};

pub struct BatchUi {
    pub open: bool,
    files: Vec<PathBuf>,
    out_dir: Option<PathBuf>,
    orient: bool,
    support: bool,
    /// Size of every model, percent.
    pub(crate) scale_pct: f64,
    /// Turn every model by this much about X, Y and Z, degrees.
    pub(crate) turn_deg: [f64; 3],
    /// Raise every model this far off the plate (0: leave it).
    pub(crate) lift_mm: f64,
    /// Hollow each model with the current settings and add drain holes.
    hollow: bool,
    /// Repair each model as it is imported, whatever the Repair on import
    /// preference says.
    repair: bool,
    /// Written before and after each print file's name.
    prefix: String,
    suffix: String,
    /// Write no file for a model the print checks find problems with.
    skip_problems: bool,
    /// What is written for each model.
    pub output: Output,
    /// Write a report of the run into the output folder.
    pub report: bool,
    run: Option<Run>,
    /// Results of the last finished run.
    pub results: Vec<Done>,
    /// The report written after the last run.
    pub report_path: Option<PathBuf>,
}

/// What a batch writes for each model.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Output {
    /// The printer's print file, sliced.
    PrintFile,
    /// A project (.rsproj), to open and check later.
    Project,
    /// The model with its supports, raft and drain holes (.stl).
    Models,
}

impl Output {
    pub const ALL: [Self; 3] = [Self::PrintFile, Self::Project, Self::Models];

    pub fn label(self) -> &'static str {
        match self {
            Self::PrintFile => "Print file",
            Self::Project => "Project",
            Self::Models => "Model with supports (STL)",
        }
    }
}

/// One file's result.
#[derive(Debug, Clone)]
pub struct Done {
    /// The model file.
    pub file: PathBuf,
    /// The file written, or why none was.
    pub result: Result<PathBuf, String>,
    /// What the print checks said.
    pub problems: Vec<String>,
    /// What printing it takes (print files) and how tall it is.
    pub stats: Option<Stats>,
}

/// What printing a written file takes.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Stats {
    /// 0 when not sliced (projects and models).
    pub print_time_s: u32,
    pub resin_ml: f64,
    /// Resin cost in `currency` (0 without a price in the resin profile).
    pub cost: f64,
    pub currency: String,
    pub height_mm: f64,
}

impl Stats {
    /// Sums of several files' (the currency of the first priced one).
    pub fn total<'a>(all: impl IntoIterator<Item = &'a Stats>) -> Stats {
        all.into_iter().fold(Stats::default(), |mut t, s| {
            t.print_time_s += s.print_time_s;
            t.resin_ml += s.resin_ml;
            t.cost += s.cost;
            if t.currency.is_empty() && s.cost > 0.0 {
                t.currency.clone_from(&s.currency);
            }
            t.height_mm = t.height_mm.max(s.height_mm);
            t
        })
    }

    /// `1h 02m 03s · 9.64 ml · 0.45 EUR · 40.00 mm`, leaving out what is
    /// not known; `height` false leaves out the height (totals).
    pub fn text(&self, height: bool) -> String {
        let mut parts = Vec::new();
        if self.print_time_s > 0 {
            parts.push(theme::duration(f64::from(self.print_time_s)));
        }
        if self.resin_ml > 0.0 {
            parts.push(format!("{:.2} ml", self.resin_ml));
        }
        if self.cost > 0.0 {
            parts.push(
                format!("{:.2} {}", self.cost, self.currency)
                    .trim()
                    .to_string(),
            );
        }
        if height && self.height_mm > 0.0 {
            parts.push(format!("{:.2} mm", self.height_mm));
        }
        parts.join(" · ")
    }
}

impl Default for BatchUi {
    fn default() -> Self {
        Self {
            open: false,
            files: Vec::new(),
            out_dir: None,
            orient: false,
            support: false,
            scale_pct: 100.0,
            turn_deg: [0.0; 3],
            lift_mm: 0.0,
            hollow: false,
            repair: false,
            prefix: String::new(),
            suffix: String::new(),
            skip_problems: false,
            output: Output::PrintFile,
            report: false,
            run: None,
            results: Vec::new(),
            report_path: None,
        }
    }
}

struct Run {
    queue: VecDeque<PathBuf>,
    total: usize,
    out_dir: PathBuf,
    current: Option<(PathBuf, Stage)>,
    cancel: bool,
    /// When it started (seconds since 1970).
    started: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stage {
    Importing,
    Hollowing,
    Preparing,
    Slicing,
}

impl Stage {
    fn label(self) -> &'static str {
        match self {
            Self::Importing => "importing",
            Self::Hollowing => "hollowing",
            Self::Preparing => "orienting and supporting",
            Self::Slicing => "slicing",
        }
    }
}

pub fn is_running(app: &App) -> bool {
    app.batch.run.is_some()
}

/// A running batch repairs the models it imports.
pub fn repairs(app: &App) -> bool {
    app.batch.repair && is_running(app)
}

/// `dir/name`, or `dir/stem-2.ext`, `-3`, … if that file exists.
pub fn free_path(dir: &Path, name: &str) -> PathBuf {
    dir.join(rs_printer::free_name(name, |n| dir.join(n).exists()))
}

fn the_model(app: &App) -> Option<u64> {
    app.scene
        .objects
        .iter()
        .find(|o| o.kind == ObjectKind::Model)
        .map(|o| o.id)
}

/// Advance the running batch. Call every frame after the other jobs.
pub fn poll(app: &mut App, ctx: &egui::Context) {
    let Some(run) = &app.batch.run else { return };
    ctx.request_repaint_after(std::time::Duration::from_millis(100));
    let busy = app.import_job.is_some()
        || app.work_job.is_some()
        || app.slice_job.is_some()
        || app.orient.then_support.is_some();
    if busy {
        return;
    }
    let current = run.current.clone();
    match current {
        None => start_next(app, ctx),
        Some((file, Stage::Importing)) => {
            let Some(id) = the_model(app) else {
                let why = app
                    .message
                    .as_ref()
                    .map_or_else(|| "nothing was imported".into(), |m| m.0.clone());
                finish_file(app, ctx, file, Err(why), Vec::new(), None);
                return;
            };
            app.clear_selection();
            app.click_select(id, false);
            place(app, id);
            if app.batch.hollow {
                crate::panels::start_hollow(app, ctx, id);
                set_stage(app, Stage::Hollowing);
            } else {
                prepare(app, ctx, id);
            }
        }
        Some((_, Stage::Hollowing)) => {
            if let Some(id) = the_model(app) {
                prepare(app, ctx, id);
            }
        }
        Some((file, Stage::Preparing)) => {
            // Drain holes at the lowest points of the cavity as it now
            // stands.
            if let Some(id) = the_model(app)
                && app
                    .scene
                    .object(id)
                    .is_some_and(|o| o.hollow_inner.is_some())
            {
                crate::panels::auto_drain_holes(app, id);
            }
            if app.batch.output == Output::PrintFile {
                match crate::panels::start_slice(app, ctx) {
                    Ok(()) => set_stage(app, Stage::Slicing),
                    Err(why) => finish_file(app, ctx, file, Err(why), Vec::new(), None),
                }
            } else {
                let out_dir = app.batch.run.as_ref().map(|r| r.out_dir.clone());
                let path = free_path(&out_dir.unwrap_or_default(), &file_name(app));
                let result = write_other(app, &path).map(|()| path);
                let stats = Stats {
                    height_mm: height(app),
                    ..Default::default()
                };
                finish_file(app, ctx, file, result, Vec::new(), Some(stats));
            }
        }
        Some((file, Stage::Slicing)) => {
            let out_dir = run.out_dir.clone();
            crate::support_filters::ensure_checked(app);
            let problems = crate::panels::export_checks(app);
            let sliced = app.sliced.as_ref().filter(|s| s.version == app.version);
            let stats = sliced.map(|s| Stats {
                print_time_s: s.print_time_s,
                resin_ml: s.volume_mm3 / 1000.0,
                cost: s.resin_cost,
                currency: s.currency.clone(),
                height_mm: s.layers.last().map_or(0.0, |l| l.top_z_mm),
            });
            let result = match sliced {
                Some(_) if app.batch.skip_problems && !problems.is_empty() => {
                    Err(crate::i18n::tr("not written: the print checks found problems").to_string())
                }
                Some(s) => {
                    let path = free_path(&out_dir, &file_name(app));
                    crate::print_files::write(&app.printer, &path, &s.goo, &|_| {})
                        .map(|()| path.clone())
                }
                None => Err(app
                    .message
                    .as_ref()
                    .map_or_else(|| "slicing gave no result".into(), |m| m.0.clone())),
            };
            finish_file(app, ctx, file, result, problems, stats);
        }
    }
}

/// Write the plate as a project or a model file at `path`.
fn write_other(app: &mut App, path: &Path) -> Result<(), String> {
    match app.batch.output {
        Output::Project => {
            rs_scene::save_plates(&app.all_plates(), path).map_err(|e| e.to_string())
        }
        _ => {
            app.clear_selection();
            crate::model_ops::write_models(app, path, false).map(|_| ())
        }
    }
}

/// The top of the models on the plate, mm.
fn height(app: &App) -> f64 {
    let b = app.scene.bounds();
    if b.max.z.is_finite() {
        b.max.z.max(0.0)
    } else {
        0.0
    }
}

/// Scale, turn and lift a freshly imported model as asked.
fn place(app: &mut App, id: u64) {
    let b = &app.batch;
    let (k, turn, lift) = (b.scale_pct / 100.0, b.turn_deg, b.lift_mm);
    let Some(p) = app.placements.get_mut(&id) else {
        return;
    };
    if (k - 1.0).abs() > 1e-9 && k > 0.0 {
        for s in &mut p.scale {
            *s *= k;
        }
    }
    for (r, t) in p.rot.iter_mut().zip(turn) {
        *r += t;
    }
    if lift > 0.0 {
        p.pos[2] = lift;
    }
    app.apply_placement(id);
}

/// Orient and support as asked, or go straight on.
fn prepare(app: &mut App, ctx: &egui::Context, id: u64) {
    let (orient, support) = (app.batch.orient, app.batch.support);
    if orient && support {
        app.orient.on_supports = true;
        app.orient.lift_mm = app.orient.lift_mm.max(1.0);
        app.orient.then_support = Some(id);
        crate::panels::start_orient(app, ctx, id);
    } else if orient {
        crate::panels::start_orient(app, ctx, id);
    } else if support {
        crate::supports::start_auto(app, ctx, &[id]);
    }
    set_stage(app, Stage::Preparing);
}

/// The print file's name: the model's, between the chosen prefix and
/// suffix.
fn file_name(app: &App) -> String {
    let stem = crate::panels::print_stem(app);
    let clean = |s: &str| -> String {
        s.chars()
            .filter(|c| !matches!(c, '/' | '\\' | ':') && !c.is_control())
            .collect()
    };
    let ending = match app.batch.output {
        Output::PrintFile => crate::print_files::ending(&app.printer).to_string(),
        Output::Project => "rsproj".into(),
        Output::Models => "stl".into(),
    };
    format!(
        "{}{stem}{}.{ending}",
        clean(&app.batch.prefix),
        clean(&app.batch.suffix),
    )
}

fn set_stage(app: &mut App, stage: Stage) {
    if let Some(run) = &mut app.batch.run
        && let Some(c) = &mut run.current
    {
        c.1 = stage;
    }
}

fn finish_file(
    app: &mut App,
    ctx: &egui::Context,
    file: PathBuf,
    result: Result<PathBuf, String>,
    problems: Vec<String>,
    stats: Option<Stats>,
) {
    // Nothing printed, nothing to count.
    let stats = stats.filter(|_| result.is_ok());
    app.batch.results.push(Done {
        file,
        result,
        problems,
        stats,
    });
    if let Some(run) = &mut app.batch.run {
        run.current = None;
    }
    start_next(app, ctx);
}

fn start_next(app: &mut App, ctx: &egui::Context) {
    let Some(run) = &mut app.batch.run else {
        return;
    };
    let next = if run.cancel {
        None
    } else {
        run.queue.pop_front()
    };
    let Some(file) = next else {
        let ok = app
            .batch
            .results
            .iter()
            .filter(|r| r.result.is_ok())
            .count();
        let failed = app.batch.results.len() - ok;
        let (out_dir, started) = (run.out_dir.clone(), run.started);
        app.batch.run = None;
        let mut m = crate::i18n::trf(
            "Batch finished: {} file(s) written, {} failed",
            &[&ok, &failed],
        );
        let mut error = failed > 0;
        if app.batch.report {
            let path = free_path(&out_dir, "batch-report.txt");
            match std::fs::write(&path, report(app, started, now())) {
                Ok(()) => app.batch.report_path = Some(path),
                Err(e) => {
                    m = crate::i18n::trf("{}; the report could not be written: {}", &[&m, &e]);
                    error = true;
                }
            }
        }
        app.message = Some((m, error));
        return;
    };
    run.current = Some((file.clone(), Stage::Importing));
    app.clear_plate();
    app.message = None;
    app.import_models(ctx, vec![file]);
}

/// The Batch window (File > Batch…).
pub fn window(app: &mut App, ctx: &egui::Context) {
    if !app.batch.open {
        return;
    }
    let mut open = true;
    egui::Window::new(tr("Batch"))
        .open(&mut open)
        .collapsible(false)
        .default_pos(crate::layout::WINDOW_POS)
        .default_width(420.0)
        .show(ctx, |ui| {
            if let Some(run) = &mut app.batch.run {
                let done = run.total - run.queue.len() - usize::from(run.current.is_some());
                if let Some((f, stage)) = &run.current {
                    ui.label(crate::i18n::trf(
                        "File {} of {}: {} — {}",
                        &[
                            &(done + 1),
                            &run.total,
                            &f.file_name()
                                .map_or_else(String::new, |n| n.to_string_lossy().into_owned()),
                            &tr(stage.label()),
                        ],
                    ));
                }
                theme::progress(
                    ui,
                    egui::ProgressBar::new(done as f32 / run.total.max(1) as f32)
                        .fill(color::progress_fill()),
                );
                if run.cancel {
                    ui.label(Text::muted(tr("Stopping after this file…")));
                } else if Button::new("Stop after this file")
                    .icon(Icon::Stop)
                    .show(ui)
                    .clicked()
                {
                    run.cancel = true;
                }
            } else {
                setup(app, ui);
            }
            results(app, ui);
        });
    // Closing the window does not stop a running batch.
    app.batch.open = open || is_running(app);
}

fn setup(app: &mut App, ui: &mut egui::Ui) {
    ui.label(Text::help(tr(
        "Each model is placed alone on the plate and sliced with the current printer, \
             resin and support settings. The plate is cleared first.",
    )));
    ui.horizontal(|ui| {
        if Button::new("Add models…")
            .icon(Icon::Add)
            .show(ui)
            .clicked()
        {
            crate::file_window::ask(
                &mut app.file_window,
                rfd::AsyncFileDialog::new()
                    .set_title(tr("Models to batch"))
                    .add_filter("3D models", rs_mesh::io::IMPORT_EXTENSIONS),
                crate::file_window::Pick::Files,
                |app, _, files| {
                    for f in files {
                        if !app.batch.files.contains(&f) {
                            app.batch.files.push(f);
                        }
                    }
                },
            );
        }
        if !app.batch.files.is_empty()
            && Button::new("Clear list")
                .icon(Icon::Delete)
                .show(ui)
                .clicked()
        {
            app.batch.files.clear();
        }
    });
    let mut remove = None;
    egui::ScrollArea::vertical()
        .max_height(160.0)
        .id_salt("batch files")
        .show(ui, |ui| {
            for (i, f) in app.batch.files.iter().enumerate() {
                ui.horizontal(|ui| {
                    let file = f
                        .file_name()
                        .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
                    if theme::in_row(Button::words("×").show(ui), "Remove", &file).clicked() {
                        remove = Some(i);
                    }
                    ui.label(file);
                });
            }
        });
    if let Some(i) = remove {
        app.batch.files.remove(i);
    }
    ui.horizontal(|ui| {
        if Button::new("Output folder…")
            .icon(Icon::ChooseFolder)
            .show(ui)
            .clicked()
        {
            crate::file_window::ask(
                &mut app.file_window,
                rfd::AsyncFileDialog::new().set_title(tr("Write the files to")),
                crate::file_window::Pick::Folder,
                |app, _, mut d| app.batch.out_dir = Some(d.remove(0)),
            );
        }
        ui.label(
            app.batch
                .out_dir
                .as_ref()
                .map_or_else(|| "none chosen".into(), |d| d.display().to_string()),
        );
    });
    let b = &mut app.batch;
    let label = |ui: &mut egui::Ui, text: &str| ui.label(Text::muted(tr(text))).id;
    theme::form(egui::Grid::new("batch placing")).show(ui, |ui| {
        let name = label(ui, "Scale");
        let r = ui.add_sized(
            [size::VALUE_W, size::ROW_H],
            crate::limits::Field::new(&mut b.scale_pct, crate::limits::BATCH_SCALE_PCT)
                .speed(0.5)
                .suffix(" %"),
        );
        crate::explain::on_hover(
            r,
            crate::explain::Topic::Words(crate::explain::Words::BatchScale),
        )
        .labelled_by(name);
        ui.end_row();
        label(ui, "Turn");
        ui.add_enabled_ui(!b.orient, |ui| {
            ui.horizontal(|ui| {
                for (r, axis) in b.turn_deg.iter_mut().zip(["X", "Y", "Z"]) {
                    let r = ui.add(
                        crate::limits::Field::new(r, crate::limits::TURN_DEG)
                            .turn()
                            .speed(1.0)
                            .prefix(format!("{axis} "))
                            .suffix("°"),
                    );
                    crate::explain::on_hover(
                        r,
                        crate::explain::Topic::Words(crate::explain::Words::BatchTurn),
                    )
                    .accessible_name(crate::i18n::trf("Turn {}", &[&axis]));
                }
            });
        });
        ui.end_row();
        let name = label(ui, "Lift");
        let r = ui
            .add_enabled_ui(!b.orient, |ui| {
                ui.add_sized(
                    [size::VALUE_W, size::ROW_H],
                    crate::limits::Field::new(&mut b.lift_mm, crate::limits::LIFT_MM)
                        .speed(0.1)
                        .suffix(" mm"),
                )
            })
            .inner;
        let r = crate::explain::on_hover(
            r,
            crate::explain::Topic::Words(crate::explain::Words::BatchLift),
        );
        r.labelled_by(name);
        ui.end_row();
    });
    if b.orient {
        ui.label(Text::help(tr("Auto-orient chooses the turn and lift.")));
    }
    crate::explain::on_hover(
        Checkbox::new(&mut b.repair, "Repair each model").show(ui),
        crate::explain::Topic::Words(crate::explain::Words::RepairEachModel),
    );
    crate::explain::on_hover(
        Checkbox::new(&mut b.hollow, "Hollow, with drain holes").show(ui),
        crate::explain::Topic::Words(crate::explain::Words::HollowWithDrainHoles),
    );
    crate::explain::on_hover(
        Checkbox::new(&mut b.orient, "Auto-orient").show(ui),
        crate::explain::Topic::Words(crate::explain::Words::AutoOrient),
    );
    crate::explain::on_hover(
        Checkbox::new(&mut b.support, "Automatic supports").show(ui),
        crate::explain::Topic::Words(crate::explain::Words::AutomaticSupports),
    );
    crate::explain::on_hover(
        Checkbox::new(&mut b.skip_problems, "Skip models with print problems").show(ui),
        crate::explain::Topic::Words(crate::explain::Words::SkipModelsWithPrintProblems),
    );
    theme::form(egui::Grid::new("batch output")).show(ui, |ui| {
        label(ui, "Write");
        ui.horizontal_wrapped(|ui| {
            for o in Output::ALL {
                let r = segmented::toggle(ui, b.output == o, tr(o.label()));
                if crate::explain::on_hover(
                    r,
                    crate::explain::Topic::Words(crate::explain::Words::BatchWrite),
                )
                .clicked()
                {
                    b.output = o;
                }
            }
        });
        ui.end_row();
        label(ui, "File names");
        ui.horizontal(|ui| {
            TextField::new(&mut b.prefix)
                .hint("before")
                .width(70.0)
                .show(ui)
                .accessible_name(tr("Text before the name"));
            ui.label(Text::muted(tr("name")));
            TextField::new(&mut b.suffix)
                .hint("after")
                .width(70.0)
                .show(ui)
                .accessible_name(tr("Text after the name"));
        });
        ui.end_row();
    });
    crate::explain::on_hover(
        Checkbox::new(&mut b.report, "Write a report").show(ui),
        crate::explain::Topic::Words(crate::explain::Words::WriteAReport),
    );
    let ready = !app.batch.files.is_empty() && app.batch.out_dir.is_some();
    if Button::new("Start")
        .icon(Icon::Play)
        .primary()
        .wide()
        .enabled(ready)
        .show(ui)
        .clicked()
    {
        start(app);
    }
}

/// Begin a run over the listed files.
pub fn start(app: &mut App) {
    let Some(out_dir) = app.batch.out_dir.clone() else {
        return;
    };
    if app.batch.files.is_empty() || is_running(app) {
        return;
    }
    app.batch.results.clear();
    app.batch.report_path = None;
    app.batch.run = Some(Run {
        queue: app.batch.files.iter().cloned().collect(),
        total: app.batch.files.len(),
        out_dir,
        current: None,
        cancel: false,
        started: now(),
    });
}

fn results(app: &App, ui: &mut egui::Ui) {
    if app.batch.results.is_empty() {
        return;
    }
    ui.separator();
    for d in &app.batch.results {
        let name = short(&d.file);
        match &d.result {
            Ok(p) => {
                ui.label(Text::ok(format!("{name} › {}", short(p))));
                if let Some(s) = d
                    .stats
                    .as_ref()
                    .map(|s| s.text(true))
                    .filter(|t| !t.is_empty())
                {
                    ui.label(Text::help(format!("    {s}")));
                }
            }
            Err(e) => {
                ui.label(Text::error(format!("{name}: {e}")));
            }
        }
        for p in &d.problems {
            ui.label(Text::warn(format!("    {p}")).size(text::HELP_SIZE));
        }
    }
    let total = Stats::total(app.batch.results.iter().filter_map(|d| d.stats.as_ref())).text(false);
    if !total.is_empty() {
        ui.label(Text::strong(crate::i18n::trf("Total: {}", &[&total])));
    }
    if let Some(p) = &app.batch.report_path {
        ui.label(Text::help(crate::i18n::trf("Report: {}", &[&p.display()])));
    }
}

fn short(p: &Path) -> String {
    p.file_name()
        .map_or_else(String::new, |n| n.to_string_lossy().into_owned())
}

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

/// "YYYY-MM-DD HH:MM UTC".
fn when(secs: i64) -> String {
    let iso = rs_engine::iso_utc(secs, 0);
    format!("{} {} UTC", &iso[..10], &iso[11..16])
}

/// The run's report: when, with what, each file and the totals.
pub fn report(app: &App, started: i64, ended: i64) -> String {
    use crate::i18n::trf;
    let mut out = vec![
        tr("OffGrid Slicer batch report").to_string(),
        trf("Started: {}", &[&when(started)]),
        trf("Finished: {}", &[&when(ended)]),
        trf("Printer: {}", &[&app.printer.name]),
        trf("Resin: {}", &[&app.resin.name]),
        String::new(),
    ];
    for d in &app.batch.results {
        let name = short(&d.file);
        out.push(match &d.result {
            Ok(p) => {
                let stats = d.stats.as_ref().map(|s| s.text(true)).unwrap_or_default();
                if stats.is_empty() {
                    format!("{name} › {}", short(p))
                } else {
                    format!("{name} › {} · {stats}", short(p))
                }
            }
            Err(e) => trf("{}: not written: {}", &[&name, e]),
        });
        out.extend(d.problems.iter().map(|p| format!("    {p}")));
    }
    let ok = app
        .batch
        .results
        .iter()
        .filter(|r| r.result.is_ok())
        .count();
    let failed = app.batch.results.len() - ok;
    out.push(String::new());
    out.push(trf("{} file(s) written, {} failed", &[&ok, &failed]));
    let total = Stats::total(app.batch.results.iter().filter_map(|d| d.stats.as_ref())).text(false);
    if !total.is_empty() {
        out.push(trf("Total: {}", &[&total]));
    }
    out.join("\n") + "\n"
}

/// The batch for agents (get_state): the run and its results.
pub fn state(app: &App) -> Option<serde_json::Value> {
    use serde_json::json;
    let b = &app.batch;
    if b.run.is_none() && b.results.is_empty() {
        return None;
    }
    let files: Vec<serde_json::Value> = b
        .results
        .iter()
        .map(|d| {
            let mut v = json!({"file": d.file});
            match &d.result {
                Ok(p) => v["written"] = json!(p),
                Err(e) => v["error"] = json!(e),
            }
            if !d.problems.is_empty() {
                v["problems"] = json!(d.problems);
            }
            if let Some(s) = &d.stats {
                v["stats"] = stats_json(s);
            }
            v
        })
        .collect();
    let mut v = json!({
        "running": b.run.is_some(),
        "results": files,
        "total": stats_json(&Stats::total(b.results.iter().filter_map(|d| d.stats.as_ref()))),
    });
    if let Some(p) = &b.report_path {
        v["report"] = json!(p);
    }
    Some(v)
}

fn stats_json(s: &Stats) -> serde_json::Value {
    let r = |x: f64| (x * 1000.0).round() / 1000.0;
    serde_json::json!({
        "print_time_s": s.print_time_s,
        "resin_ml": r(s.resin_ml),
        "cost": r(s.cost),
        "currency": s.currency,
        "height_mm": r(s.height_mm),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A real run with no window: two good models (one oriented and
    /// supported) and one broken file.
    #[test]
    fn batch_writes_a_print_file_per_model() {
        let dir = std::env::temp_dir().join(format!("rs-batch-run-{}", std::process::id()));
        let out = dir.join("out");
        std::fs::create_dir_all(&out).unwrap();
        let write = |name: &str, max: [f64; 3]| {
            let mesh = rs_mesh::cuboid(
                rs_mesh::Vec3::ZERO,
                rs_mesh::Vec3::new(max[0], max[1], max[2]),
            );
            let p = dir.join(name);
            std::fs::write(&p, rs_mesh::io::stl::stl_binary_bytes(&mesh).unwrap()).unwrap();
            p
        };
        let a = write("block.stl", [10.0, 8.0, 3.0]);
        let b = write("tower.stl", [6.0, 6.0, 12.0]);
        let bad = dir.join("broken.stl");
        std::fs::write(&bad, b"not a model").unwrap();

        let ctx = egui::Context::default();
        let mut app = App::bare(None, crate::settings_ui::SettingsUi::new(None));
        app.batch.files = vec![a.clone(), bad.clone(), b.clone()];
        app.batch.out_dir = Some(out.clone());
        app.batch.orient = true;
        app.batch.support = true;
        start(&mut app);
        let t0 = std::time::Instant::now();
        while is_running(&app) {
            assert!(
                t0.elapsed().as_secs() < crate::ui_tests::HANG_SECS,
                "batch did not finish"
            );
            app.poll_jobs(&ctx);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let r = &app.batch.results;
        assert_eq!(r.len(), 3, "{r:?}");
        assert_eq!(r[0].file, a);
        let goo_a = r[0].result.as_ref().expect("block sliced");
        assert!(r[1].result.is_err() && r[1].stats.is_none(), "{r:?}");
        let goo_b = r[2].result.as_ref().expect("tower sliced");
        // Each print's time, resin and height, and their totals.
        let (sa, sb) = (r[0].stats.clone().unwrap(), r[2].stats.clone().unwrap());
        assert!(sa.print_time_s > 0 && sa.resin_ml > 0.0, "{sa:?}");
        // Oriented onto supports, each stands at least its own height.
        assert!(sa.height_mm >= 3.0 && sb.height_mm >= 12.0, "{sa:?} {sb:?}");
        let t = Stats::total([&sa, &sb]);
        assert_eq!(t.print_time_s, sa.print_time_s + sb.print_time_s);
        assert!((t.resin_ml - sa.resin_ml - sb.resin_ml).abs() < 1e-9);
        assert_ne!(goo_a, goo_b);
        let layers = |g: &PathBuf| {
            assert_eq!(g.parent(), Some(out.as_path()));
            let f = rs_formats::goo::GooV3File::parse(&std::fs::read(g).unwrap()).unwrap();
            f.check_layers(2).unwrap();
            f.layers.len()
        };
        // 50 µm layers: the 3 mm block, and the 12 mm tower lifted at least
        // 1 mm onto supports (taller still if it was turned).
        let (na, nb) = (layers(goo_a), layers(goo_b));
        assert!(na >= 60, "block: {na} layers");
        assert!(nb >= 260, "tower: {nb} layers");
        // Oriented and supported: the tower is on supports.
        assert!(!app.scene.supports.is_empty());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    fn run_to_end(app: &mut App) {
        let ctx = egui::Context::default();
        start(app);
        let t0 = std::time::Instant::now();
        while is_running(app) {
            assert!(
                t0.elapsed().as_secs() < crate::ui_tests::HANG_SECS,
                "batch did not finish"
            );
            app.poll_jobs(&ctx);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    /// Scale, turn, lift, hollow with drain holes, named files; then the
    /// print checks keeping a floating model from being written.
    #[test]
    fn batch_places_hollows_names_and_checks() {
        let dir = std::env::temp_dir().join(format!("rs-batch-more-{}", std::process::id()));
        let out = dir.join("out");
        std::fs::create_dir_all(&out).unwrap();
        let cube = rs_mesh::cuboid(rs_mesh::Vec3::ZERO, rs_mesh::Vec3::new(20.0, 20.0, 12.0));
        let file = dir.join("cube.stl");
        std::fs::write(&file, rs_mesh::io::stl::stl_binary_bytes(&cube).unwrap()).unwrap();

        let mut app = App::bare(None, crate::settings_ui::SettingsUi::new(None));
        app.batch.files = vec![file.clone()];
        app.batch.out_dir = Some(out.clone());
        app.batch.scale_pct = 150.0;
        app.batch.turn_deg = [0.0, 0.0, 30.0];
        app.batch.hollow = true;
        app.batch.prefix = "A-".into();
        app.batch.suffix = "-v2".into();
        run_to_end(&mut app);
        let r = &app.batch.results[0].result;
        assert_eq!(r.as_ref().unwrap(), &out.join("A-cube-v2.goo"));
        let id = the_model(&app).unwrap();
        let p = app.placements[&id];
        assert!((p.scale[0] - 1.5).abs() < 1e-9, "{p:?}");
        assert!((p.rot[2] - 30.0).abs() < 1e-9, "{p:?}");
        assert!(app.scene.object(id).unwrap().hollow_inner.is_some());
        let holes = app
            .children_of(id)
            .iter()
            .filter(|c| app.scene.object(**c).unwrap().kind == ObjectKind::Hole)
            .count();
        assert!(holes > 0, "drain holes added");

        // Lifted with no supports: it would start in mid-air.
        app.batch.hollow = false;
        app.batch.lift_mm = 4.0;
        app.batch.skip_problems = true;
        run_to_end(&mut app);
        let Done {
            result: r,
            problems,
            ..
        } = &app.batch.results[0];
        assert!(r.is_err(), "{r:?}");
        assert!(
            problems.iter().any(|p| p.contains("mid-air")),
            "{problems:?}"
        );
        assert!(!out.join("A-cube-v2-2.goo").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Asked to, a batch repairs each model as it comes in, though
    /// Repair on import is off; without it the hole stays.
    #[test]
    fn batch_repairs_models_when_asked() {
        let dir = std::env::temp_dir().join(format!("rs-batch-repair-{}", std::process::id()));
        let out = dir.join("out");
        std::fs::create_dir_all(&out).unwrap();
        let mut open = rs_mesh::cuboid(rs_mesh::Vec3::ZERO, rs_mesh::Vec3::new(10.0, 10.0, 10.0));
        open.triangles.pop();
        let file = dir.join("open.stl");
        std::fs::write(&file, rs_mesh::io::stl::stl_binary_bytes(&open).unwrap()).unwrap();
        let mut app = App::bare(None, crate::settings_ui::SettingsUi::new(None));
        app.settings.prefs.repair.on_import = false;
        app.batch.files = vec![file];
        app.batch.out_dir = Some(out);
        app.batch.output = Output::Models;
        let closed = |app: &App| {
            let id = the_model(app).unwrap();
            rs_mesh::repair::analyze(&app.scene.object(id).unwrap().mesh).is_closed()
        };
        run_to_end(&mut app);
        assert!(!closed(&app));
        app.batch.repair = true;
        run_to_end(&mut app);
        assert!(app.batch.results[0].result.is_ok());
        assert!(closed(&app));
        assert!(!repairs(&app), "only while it runs");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Projects, or models with their supports, instead of print files;
    /// and a report of each run in the output folder.
    #[test]
    fn batch_writes_projects_models_and_a_report() {
        let dir = std::env::temp_dir().join(format!("rs-batch-out-{}", std::process::id()));
        let out = dir.join("out");
        std::fs::create_dir_all(&out).unwrap();
        let cube = rs_mesh::cuboid(rs_mesh::Vec3::ZERO, rs_mesh::Vec3::new(10.0, 10.0, 10.0));
        let file = dir.join("cube.stl");
        std::fs::write(&file, rs_mesh::io::stl::stl_binary_bytes(&cube).unwrap()).unwrap();
        let mut app = App::bare(None, crate::settings_ui::SettingsUi::new(None));
        app.batch.files = vec![file.clone()];
        app.batch.out_dir = Some(out.clone());
        app.batch.report = true;

        app.batch.output = Output::Project;
        run_to_end(&mut app);
        let d = &app.batch.results[0];
        let project = d.result.clone().unwrap();
        assert_eq!(project, out.join("cube.rsproj"));
        let plates = rs_scene::load_plates(&project).unwrap();
        assert_eq!(plates[0].objects.len(), 1);
        let s = d.stats.clone().unwrap();
        assert_eq!((s.print_time_s, s.resin_ml), (0, 0.0), "not sliced");
        assert!((s.height_mm - 10.0).abs() < 1e-6, "{s:?}");
        let report = app.batch.report_path.clone().unwrap();
        assert_eq!(report, out.join("batch-report.txt"));
        let text = std::fs::read_to_string(&report).unwrap();
        assert!(text.contains("cube.stl › cube.rsproj · 10.00 mm"), "{text}");
        assert!(text.contains("1 file(s) written, 0 failed"), "{text}");
        assert!(state(&app).unwrap()["results"][0]["written"].is_string());

        // Lifted onto automatic supports, written with them.
        app.batch.output = Output::Models;
        app.batch.lift_mm = 3.0;
        app.batch.support = true;
        run_to_end(&mut app);
        let stl = app.batch.results[0].result.clone().unwrap();
        assert_eq!(stl, out.join("cube.stl"));
        let mesh = rs_mesh::load_model(&stl).unwrap();
        let triangles: usize = mesh.iter().map(|o| o.mesh.triangles.len()).sum();
        assert!(triangles > 12, "the supports come too: {triangles}");
        assert_eq!(app.batch.report_path, Some(out.join("batch-report-2.txt")));

        // Print files: the report has their time and resin, and totals.
        app.batch.output = Output::PrintFile;
        run_to_end(&mut app);
        let text = std::fs::read_to_string(app.batch.report_path.as_ref().unwrap()).unwrap();
        assert!(text.contains(" ml") && text.contains("Total: "), "{text}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn free_path_numbers_taken_names() {
        let dir = std::env::temp_dir().join(format!("rs-batch-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(free_path(&dir, "cat.goo"), dir.join("cat.goo"));
        std::fs::write(dir.join("cat.goo"), b"x").unwrap();
        assert_eq!(free_path(&dir, "cat.goo"), dir.join("cat-2.goo"));
        std::fs::write(dir.join("cat-2.goo"), b"x").unwrap();
        assert_eq!(free_path(&dir, "cat.goo"), dir.join("cat-3.goo"));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
