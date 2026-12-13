//! The icon pack: one SVG file per icon in `apps/offgrid-slicer/icons/`,
//! built into the app and drawn as vector shapes, so icons are sharp at any
//! size. They are one colour ([`color::icon`]), status icons their
//! status's, brightening to the words' ink under the pointer and taking
//! the selection ink on a chosen button. `docs/icons.md` is the guideline
//! every icon follows.
//!
//! To change an icon, edit its file. To add one, add `<name>.svg` to the
//! folder and one line to the table in [`icon_pack!`] below.

mod svg;

use std::sync::OnceLock;

use eframe::egui::{self, Color32, Pos2, Rect, Shape, Stroke, pos2, vec2};

use crate::i18n::tr;
use crate::ui_kit::segmented;
use crate::ui_kit::tokens::color;
use crate::ui_kit::tokens::motion;
use crate::ui_kit::tokens::radius;

/// The table of icons: `Variant = "file name without .svg"`. The files are
/// read when the app is built, so a missing file stops the build with its
/// name.
macro_rules! icon_pack {
    ($($variant:ident = $file:literal,)*) => {
        /// An icon of the pack.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum Icon {
            $($variant,)*
        }

        impl Icon {
            /// Every icon, in the table's order.
            pub const ALL: &[Icon] = &[$(Icon::$variant,)*];

            /// Its file's name, without `.svg`.
            pub fn file_name(self) -> &'static str {
                match self {
                    $(Icon::$variant => $file,)*
                }
            }

            /// Its file's text.
            pub fn source(self) -> &'static str {
                match self {
                    $(Icon::$variant => include_str!(concat!("../icons/", $file, ".svg")),)*
                }
            }
        }
    };
}

icon_pack! {
    // Tools of the left strip.
    Select = "select",
    Move = "move",
    Rotate = "rotate",
    Scale = "scale",
    LayFlat = "lay-flat",
    DrainHole = "drain-hole",
    Mirror = "mirror",
    Measure = "measure",
    SupportAdd = "support-add",
    SupportRemove = "support-remove",
    Paint = "paint",
    Objects = "objects",
    Fit = "fit",
    MoreTools = "more-tools",
    Gear = "gear",
    Home = "home",
    Sidebar = "sidebar",
    // Top bar.
    Printer = "printer",
    Import = "import",
    Library = "library",
    // Supports.
    SupportLight = "support-light",
    SupportMedium = "support-medium",
    SupportHeavy = "support-heavy",
    AutoSupports = "auto-supports",
    Auto = "auto",
    Islands = "islands",
    Brace = "brace",
    Branch = "branch",
    Grid = "grid",
    SupportTypes = "support-types",
    Raft = "raft",
    Tag = "tag",
    // Models.
    Model = "model",
    Orient = "orient",
    Arrange = "arrange",
    Hollow = "hollow",
    Cut = "cut",
    Split = "split",
    Repair = "repair",
    Shapes = "shapes",
    Text = "text",
    Duplicate = "duplicate",
    Group = "group",
    Plate = "plate",
    Simplify = "simplify",
    // Slice and export.
    PrepareAll = "prepare-all",
    Slice = "slice",
    Export = "export",
    SaveFile = "save-file",
    SendToPrinter = "send-to-printer",
    ExportModels = "export-models",
    Save = "save",
    // Layer preview.
    Layers = "layers",
    Play = "play",
    Pause = "pause",
    Stop = "stop",
    ResetView = "reset-view",
    Projection = "projection",
    FlipView = "flip-view",
    TurnAround = "turn-around",
    Speed = "speed",
    Simulator = "simulator",
    ImageQuality = "image-quality",
    // Printer.
    Camera = "camera",
    PrinterFiles = "printer-files",
    History = "history",
    Storage = "storage",
    Temperature = "temperature",
    UvLight = "uv-light",
    Resin = "resin",
    Exposure = "exposure",
    Usb = "usb",
    Wifi = "wifi",
    Cloud = "cloud",
    Lift = "lift",
    Timer = "timer",
    // Files.
    Folder = "folder",
    ChooseFolder = "folder-open",
    File = "file",
    Batch = "batch",
    Journal = "journal",
    // Everyday.
    Settings = "settings",
    Undo = "undo",
    Redo = "redo",
    Delete = "delete",
    Add = "add",
    Remove = "remove",
    Close = "close",
    Edit = "edit",
    Copy = "copy",
    Paste = "paste",
    Refresh = "refresh",
    Search = "search",
    Filter = "filter",
    Eye = "eye",
    EyeOff = "eye-off",
    Lock = "lock",
    Unlock = "unlock",
    User = "user",
    Keyboard = "keyboard",
    Help = "help",
    Tour = "tour",
    Info = "info",
    Warning = "warning",
    Error = "error",
    Check = "check",
    Quit = "quit",
    Globe = "globe",
}

impl Icon {
    /// Its colour at rest: a status icon in its status, every other the
    /// interface's one icon colour ([`color::icon`]).
    pub fn ink(self) -> Color32 {
        use color::Status as S;
        match self {
            Icon::Check => S::Ok.color(),
            Icon::Warning => S::Attention.color(),
            Icon::Error => S::Problem.color(),
            Icon::Info => S::Working.color(),
            _ => color::icon(),
        }
    }

    /// Its colour on a button `hover` of the way under the pointer (0 to
    /// 1, as the hover fill fades): it brightens to the words' ink.
    pub fn ink_hovered(self, hover: f32) -> Color32 {
        let rest = self.ink();
        if rest == color::icon() {
            rest.lerp_to_gamma(color::icon_hover(), hover)
        } else {
            rest
        }
    }
}

/// The icon before a section's or a fold's title (its English title), so
/// the eye finds the section while scrolling; `None` for titles without
/// one.
pub fn for_section(title: &str) -> Option<Icon> {
    use Icon::*;
    Some(match title {
        "Start" => Import,
        "Object" | "Object details" => Model,
        "Position" => Move,
        "Rotation" => Rotate,
        "Scale" => Scale,
        "Orientation" => Orient,
        "Hollow and drain holes" => Hollow,
        "Drain holes" => DrainHole,
        "Repair" => Repair,
        "Cut and split" => Cut,
        "Suction cups" => Hollow,
        "Simplify (low detail)" => Simplify,
        "Objects" => Objects,
        "Plate" => Plate,
        "Place and orient" => Move,
        "Arrange" => Arrange,
        "Supports by hand" => SupportAdd,
        "Check and repair" => Repair,
        "Slice" => Slice,
        "Supports" => SupportMedium,
        "Support type" => SupportTypes,
        "Automatic supports" => AutoSupports,
        "New support" => SupportAdd,
        "Bracing and plate grid" => Brace,
        "Paint supports" => Paint,
        "Islands" => Islands,
        "Tags" => Tag,
        "Show and select" => Filter,
        "Raft" => Raft,
        "Print summary" => Slice,
        "Layers" => Layers,
        "Export" => Export,
        "Export folder" => Folder,
        "Printer" | "Connected printer" => Printer,
        "Printer and resin" | "Resin" => Resin,
        "Camera" => Camera,
        "Files on the printer" => PrinterFiles,
        "Print history" => History,
        "Recordings" => Camera,
        "Printers on this network" => Wifi,
        "Print over USB" => Usb,
        "Sending" => SendToPrinter,
        "Main settings" => Settings,
        "Layers and exposure" => Exposure,
        "Lift and retract" => Lift,
        "Waits" => Timer,
        "Image quality" => ImageQuality,
        _ => return None,
    })
}

/// A section heading's icon, beside its title (16 points, in the title
/// icons' quiet colour).
pub fn heading_icon(ui: &mut egui::Ui, icon: Icon) {
    let (rect, _) = ui.allocate_exact_size(egui::Vec2::splat(ATOM_SIZE), egui::Sense::hover());
    paint(ui.painter(), rect, icon, color::title_icon());
}

/// The icon that goes with a status.
pub fn for_status(s: color::Status) -> Icon {
    match s {
        color::Status::Ok => Icon::Check,
        color::Status::Working => Icon::Info,
        color::Status::Attention => Icon::Warning,
        color::Status::Problem => Icon::Error,
    }
}

/// The icon of a support type.
pub fn for_preset(p: rs_supports::SupportPreset) -> Icon {
    use rs_supports::SupportPreset as P;
    match p {
        P::Light => Icon::SupportLight,
        P::Medium => Icon::SupportMedium,
        P::Heavy => Icon::SupportHeavy,
    }
}

/// Every icon read once; `None` for a file that could not be read (its
/// problem is logged).
fn pack() -> &'static [Result<svg::Graphic, String>] {
    static PACK: OnceLock<Vec<Result<svg::Graphic, String>>> = OnceLock::new();
    PACK.get_or_init(|| {
        Icon::ALL
            .iter()
            .map(|&icon| {
                let read = read(icon.source());
                if let Err(e) = &read {
                    log::warn!("icon {}.svg is not drawn: {e}", icon.file_name());
                }
                read
            })
            .collect()
    })
}

/// An icon file, read; an error says why it cannot be drawn.
fn read(source: &str) -> Result<svg::Graphic, String> {
    let g = svg::parse(source)?;
    if g.items.is_empty() {
        return Err(r"it draws nothing".into());
    }
    Ok(g)
}

/// Icons that cannot be drawn, and why.
#[cfg(test)]
pub fn problems() -> Vec<(Icon, String)> {
    Icon::ALL
        .iter()
        .zip(pack())
        .filter_map(|(&i, g)| g.as_ref().err().map(|e| (i, e.clone())))
        .collect()
}

/// Draw an icon file's text as [`paint`] draws a pack icon.
#[cfg(test)]
pub fn paint_source(p: &egui::Painter, rect: Rect, source: &str, color: Color32) {
    match read(source) {
        Ok(g) => draw(p, rect, &g, color),
        Err(_) => placeholder(p, rect, color),
    }
}

/// Elements of `icon`'s file that are not drawn.
#[cfg(test)]
pub fn skipped(icon: Icon) -> Vec<String> {
    pack()[icon as usize]
        .as_ref()
        .map(|g| g.skipped.clone())
        .unwrap_or_default()
}

/// Draw `icon` into `rect` (centred, as large as fits) in `color`.
pub fn paint(p: &egui::Painter, rect: Rect, icon: Icon, color: Color32) {
    match &pack()[icon as usize] {
        Ok(g) => draw(p, rect, g, color),
        Err(_) => placeholder(p, rect, color),
    }
}

/// What an icon that cannot be read shows: a small crossed box.
fn placeholder(p: &egui::Painter, rect: Rect, color: Color32) {
    let side = rect.width().min(rect.height()) * 0.5;
    let r = Rect::from_center_size(rect.center(), egui::Vec2::splat(side));
    let s = Stroke::new((side * 0.12).max(1.0), color);
    p.rect_stroke(r, 1.0, s, egui::StrokeKind::Middle);
    p.line_segment([r.left_top(), r.right_bottom()], s);
}

/// Draw a read icon file into `rect`.
fn draw(p: &egui::Painter, rect: Rect, g: &svg::Graphic, color: Color32) {
    let [vx, vy, vw, vh] = g.view;
    let s = (rect.width() / vw).min(rect.height() / vh);
    let origin = rect.center() - vec2(vw, vh) * s / 2.0 - vec2(vx, vy) * s;
    let at = |[x, y]: [f32; 2]| origin + vec2(x, y) * s;
    for item in &g.items {
        let color = if item.opacity < 1.0 {
            color.gamma_multiply(item.opacity)
        } else {
            color
        };
        if item.fill {
            for sp in &item.subpaths {
                let pts: Vec<Pos2> = sp.points.iter().map(|&q| at(q)).collect();
                fill(p, dedup(pts, false), color);
            }
        }
        if let Some(line) = &item.stroke {
            // Thinner than a pixel fades instead of breaking up.
            let w = line.width * s;
            let (w, color) = if w < 1.0 {
                (1.0, color.gamma_multiply(w.max(0.0)))
            } else {
                (w, color)
            };
            let stroke = Stroke::new(w, color);
            for sp in &item.subpaths {
                let pts: Vec<Pos2> = sp.points.iter().map(|&q| at(q)).collect();
                outline(p, dedup(pts, sp.closed), sp.closed, line.cap, stroke);
            }
        }
    }
}

/// `pts` without points repeating the one before (or, when `closed`, the
/// first).
fn dedup(mut pts: Vec<Pos2>, closed: bool) -> Vec<Pos2> {
    pts.dedup_by(|a, b| a.distance_sq(*b) < 1e-6);
    if closed && pts.len() > 1 && pts[0].distance_sq(pts[pts.len() - 1]) < 1e-6 {
        pts.pop();
    }
    pts
}

fn outline(p: &egui::Painter, pts: Vec<Pos2>, closed: bool, cap: svg::Cap, stroke: Stroke) {
    let r = stroke.width / 2.0;
    match pts.len() {
        0 => {}
        // A dot: a zero-length line with round or square ends.
        1 => match cap {
            svg::Cap::Round => {
                p.circle_filled(pts[0], r, stroke.color);
            }
            svg::Cap::Square => {
                p.rect_filled(
                    Rect::from_center_size(pts[0], egui::Vec2::splat(stroke.width)),
                    0.0,
                    stroke.color,
                );
            }
            svg::Cap::Butt => {}
        },
        _ if closed => {
            p.add(Shape::closed_line(pts, stroke));
        }
        n => {
            if cap != svg::Cap::Butt {
                end_cap(p, pts[0], pts[1], cap, stroke);
                end_cap(p, pts[n - 1], pts[n - 2], cap, stroke);
            }
            p.add(Shape::line(pts, stroke));
        }
    }
}

/// The round or square end of a line at `end`, coming from `from`. It
/// starts just inside the line so no seam shows, and covers no more of it
/// than that (half-clear colours do not darken there).
fn end_cap(p: &egui::Painter, end: Pos2, from: Pos2, cap: svg::Cap, stroke: Stroke) {
    let r = stroke.width / 2.0;
    let d = (end - from).normalized();
    let n = vec2(-d.y, d.x);
    let back = end - d * (0.4f32).min((end - from).length() / 2.0);
    let pts: Vec<Pos2> = match cap {
        svg::Cap::Round => {
            let k = ((r * 2.0) as usize).clamp(4, 16);
            std::iter::once(back + n * r)
                .chain((0..=k).map(|i| {
                    let a = std::f32::consts::PI * i as f32 / k as f32;
                    end + n * r * a.cos() + d * r * a.sin()
                }))
                .chain(std::iter::once(back - n * r))
                .collect()
        }
        _ => vec![
            back + n * r,
            end + n * r + d * r,
            end - n * r + d * r,
            back - n * r,
        ],
    };
    p.add(Shape::convex_polygon(pts, stroke.color, Stroke::NONE));
}

/// Fill a closed outline.
fn fill(p: &egui::Painter, pts: Vec<Pos2>, color: Color32) {
    if pts.len() < 3 {
        return;
    }
    if convex(&pts) {
        p.add(Shape::convex_polygon(pts, color, Stroke::NONE));
        return;
    }
    let mut mesh = egui::Mesh::default();
    for q in &pts {
        mesh.colored_vertex(*q, color);
    }
    for [a, b, c] in triangles(&pts) {
        mesh.add_triangle(a, b, c);
    }
    p.add(Shape::mesh(mesh));
    // A hairline around it smooths the mesh's hard edge.
    p.add(Shape::closed_line(pts, Stroke::new(0.6, color)));
}

fn cross(o: Pos2, a: Pos2, b: Pos2) -> f32 {
    (a - o).x * (b - o).y - (a - o).y * (b - o).x
}

fn convex(pts: &[Pos2]) -> bool {
    let n = pts.len();
    let mut sign = 0.0f32;
    for i in 0..n {
        let c = cross(pts[i], pts[(i + 1) % n], pts[(i + 2) % n]);
        if c.abs() > 1e-4 {
            if sign != 0.0 && c.signum() != sign {
                return false;
            }
            sign = c.signum();
        }
    }
    true
}

/// Triangles covering a simple polygon (ear clipping).
fn triangles(pts: &[Pos2]) -> Vec<[u32; 3]> {
    let area: f32 = (0..pts.len())
        .map(|i| {
            let (a, b) = (pts[i], pts[(i + 1) % pts.len()]);
            a.x * b.y - b.x * a.y
        })
        .sum();
    let turn = area.signum();
    let mut left: Vec<usize> = (0..pts.len()).collect();
    let mut out = Vec::new();
    while left.len() > 3 {
        let n = left.len();
        let ear = (0..n).find(|&i| {
            let (a, b, c) = (left[(i + n - 1) % n], left[i], left[(i + 1) % n]);
            cross(pts[a], pts[b], pts[c]) * turn > 0.0
                && !left.iter().any(|&j| {
                    j != a && j != b && j != c && {
                        let q = pts[j];
                        cross(pts[a], pts[b], q) * turn >= 0.0
                            && cross(pts[b], pts[c], q) * turn >= 0.0
                            && cross(pts[c], pts[a], q) * turn >= 0.0
                    }
                })
        });
        // A self-crossing outline has no ear left: fill what is left as a fan.
        let i = ear.unwrap_or(1);
        out.push([
            left[(i + n - 1) % n] as u32,
            left[i] as u32,
            left[(i + 1) % n] as u32,
        ]);
        left.remove(i);
    }
    if left.len() == 3 {
        out.push([left[0] as u32, left[1] as u32, left[2] as u32]);
    }
    out
}

/// An icon to go before a label inside any egui button or menu item:
/// `Button::new("Export").icon(Icon::Export).show(ui)`. On a button in
/// the plain ink it takes the icon colour ([`Icon::ink`]), brightening to
/// the words' ink under the pointer; on a chosen or filled button (other
/// ink, or a colour the button sets) the words' colour.
pub fn atom(icon: Icon) -> egui::Atom<'static> {
    egui::Atom::paint(egui::Vec2::splat(ATOM_SIZE), move |ui, args| {
        let words = args.fallback_text_color;
        let plain = ui.visuals().override_text_color.is_none() && words == color::text();
        let color = if !plain {
            words
        } else if on_hovered_widget(ui, args.rect) {
            icon.ink_hovered(1.0)
        } else {
            icon.ink()
        };
        paint(ui.painter(), args.rect, icon, color);
    })
}

/// Whether `rect` lies in the widget under the pointer: an atom is told
/// its own rect, not its button's.
fn on_hovered_widget(ui: &egui::Ui, rect: Rect) -> bool {
    let ctx = ui.ctx();
    let hovered: Vec<egui::Id> = ctx.interaction_snapshot(|s| s.hovered.iter().copied().collect());
    hovered.into_iter().any(|id| {
        ctx.read_response(id)
            .is_some_and(|r| r.rect.contains_rect(rect))
    })
}

/// The size of an icon beside a label, in points.
pub const ATOM_SIZE: f32 = 16.0;

/// Chosen buttons are Black Box (Hangar White at night), as the brand
/// marks selection; orange is kept for the one thing to look at. The hover
/// fill fades in and out ([`motion::fade`]).
fn fill_for(ui: &egui::Ui, resp: &egui::Response, on: bool, idle: Color32) -> Color32 {
    let t = hover(ui, resp);
    if on {
        color::selected()
    } else {
        // A ghost button (no fill of its own) gets the soft row wash; a
        // quiet one climbs to the quiet hover step.
        let hover = if idle == color::header() {
            color::row_hover()
        } else {
            color::button_hover()
        };
        idle.lerp_to_gamma(hover, t)
    }
}

/// How far the pointer's hover has faded in on `resp` (0 to 1).
fn hover(ui: &egui::Ui, resp: &egui::Response) -> f32 {
    motion::fade(ui.ctx(), resp.id.with("hover"), resp.hovered())
}

/// The ink of words on a button: on the chosen fill, or the plain text
/// colour.
fn ink_for(on: bool) -> Color32 {
    if on {
        color::on_selected()
    } else {
        color::text()
    }
}

/// The colour of `icon` on the button `resp`: the selection ink when
/// chosen, else the icon colour, brightening under the pointer.
fn icon_ink(ui: &egui::Ui, resp: &egui::Response, icon: Icon, on: bool) -> Color32 {
    if on {
        color::on_selected()
    } else {
        icon.ink_hovered(hover(ui, resp))
    }
}

/// The corner of a button, the brand's control corner.
const CORNER: f32 = radius::CONTROL as f32;

/// Square tool button with an icon; `on` shows it chosen.
pub fn button(ui: &mut egui::Ui, icon: Icon, on: bool, size: f32, tooltip: &str) -> egui::Response {
    let name = tr(tooltip);
    button_tip(ui, icon, on, size, tooltip, name)
}

/// [`button`] named `name`, with its own tooltip `tip` (a key cap, say).
pub fn button_tip(
    ui: &mut egui::Ui,
    icon: Icon,
    on: bool,
    size: f32,
    name: &str,
    tip: impl Into<egui::WidgetText>,
) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(egui::Vec2::splat(size), egui::Sense::click());
    ui.painter()
        .rect_filled(rect, CORNER, fill_for(ui, &resp, on, color::header()));
    paint(
        ui.painter(),
        rect.shrink(size * 0.2),
        icon,
        icon_ink(ui, &resp, icon, on),
    );
    let (name, enabled) = (tr(name), ui.is_enabled());
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, enabled, on, name));
    resp.on_hover_text(tip)
}

/// A left-strip button at `rect`: the icon in the square at its left and,
/// when the strip is open (`rect` wider than tall), the tool's `name` and
/// its shortcut `key` beside it, clipped to `rect`.
pub fn strip_row(
    ui: &mut egui::Ui,
    rect: Rect,
    id: egui::Id,
    icon: Icon,
    on: bool,
    name: &str,
    key: &str,
) -> egui::Response {
    let resp = ui.interact(rect, id, egui::Sense::click());
    let enabled = ui.is_enabled();
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, enabled, on, name));
    let painter = ui.painter().with_clip_rect(rect);
    painter.rect_filled(rect, CORNER, fill_for(ui, &resp, on, color::header()));
    let side = rect.height();
    let square = Rect::from_min_size(rect.min, egui::Vec2::splat(side));
    paint(
        &painter,
        square.shrink(side * 0.2),
        icon,
        icon_ink(ui, &resp, icon, on),
    );
    if rect.width() > side + 8.0 {
        let font = egui::TextStyle::Body.resolve(ui.style());
        let y = rect.center().y;
        let x = square.right() + 2.0;
        let room = rect.right() - 8.0 - x;
        let whole = painter.layout_no_wrap(name.to_owned(), font.clone(), ink_for(on));
        let key = painter.layout_no_wrap(
            key.to_owned(),
            font.clone(),
            if on { ink_for(on) } else { color::muted() },
        );
        // The key only once the row is wide enough to show it apart.
        let key_fits = key.size().x > 0.0 && whole.size().x + 12.0 + key.size().x <= room;
        // A name too long for the row ends in "…", never past its edge.
        let name = if whole.size().x <= room {
            whole
        } else {
            let mut job =
                egui::text::LayoutJob::simple_singleline(name.to_owned(), font, ink_for(on));
            job.wrap = egui::text::TextWrapping::truncate_at_width(room.max(0.0));
            painter.layout_job(job)
        };
        painter.galley(pos2(x, y - name.size().y / 2.0), name, ink_for(on));
        if key_fits {
            let at = pos2(rect.right() - 8.0 - key.size().x, y - key.size().y / 2.0);
            painter.galley(at, key, ink_for(on));
        }
    }
    resp
}

/// [`segmented::toggle`] with an icon before its label.
pub fn toggle(ui: &mut egui::Ui, on: bool, icon: Icon, text: &str) -> egui::Response {
    segmented::toggle_icon(ui, on, atom(icon), text)
}
