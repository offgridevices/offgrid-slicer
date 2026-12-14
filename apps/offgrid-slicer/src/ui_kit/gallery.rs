//! The component gallery: every component in its states, dark and light,
//! drawn into `apps/offgrid-slicer/tests/gallery/*.png` and compared with
//! the pictures committed there, so a change to a token or a component
//! shows up as a picture that changed.
//!
//! The words are set in the bundled Archivo, so a macOS update to SF Pro
//! (or another machine's fonts) cannot move the pictures. With
//! `RS_UI_PICTURES` set, the same gallery in the Mac's own SF Pro is saved
//! there too, for the eye; it is not compared.
//!
//! After an intended change, regenerate the pictures on purpose, and say
//! in the pull request that they changed:
//!
//! ```text
//! UPDATE_GOLDENS=1 cargo test -p offgrid-slicer gallery
//! ```
//!
//! A picture that differs is saved beside its golden as `<name>.new.png`,
//! with `<name>.diff.png` marking the pixels that moved in red.

use super::{
    Button, Checkbox, Chip, Keycap, Look, MoreMenu, NumberField, Radio, SearchField, Select,
    StatusDot, Text, TextField,
};
use crate::icons::{self, Icon};
use crate::theme;
use crate::ui_kit::segmented;
use crate::ui_kit::tokens::color;
use crate::ui_kit::tokens::color::Status;
use crate::ui_kit::tokens::size;
use crate::ui_tests::Harness;
use eframe::egui;

/// The part of the window the gallery is drawn in, in points (pictures
/// are taken at one pixel per point).
const AREA: egui::Vec2 = egui::vec2(1000.0, 690.0);
/// Each column's width, and the gap round and between them.
const COLUMN: f32 = 300.0;
const GAP: f32 = 24.0;

/// A channel may differ by this much (anti-aliasing and GPU rounding)...
const CHANNEL_SLACK: u8 = 16;
/// ...and this share of the pixels may differ by more.
const PIXEL_SLACK: f64 = 0.0005;

/// Every component the kit has so far, in its states. Hover and pressed
/// states need the pointer and come with each component's own batch.
fn draw(ui: &mut egui::Ui) {
    let full = egui::Rect::from_min_size(egui::Pos2::ZERO, AREA);
    ui.painter().rect_filled(full, 0.0, color::panel());
    let column = |k: usize| {
        let x = GAP + k as f32 * (COLUMN + GAP);
        egui::Rect::from_min_size(egui::pos2(x, GAP), egui::vec2(COLUMN, AREA.y - 2.0 * GAP))
    };
    let in_column = |ui: &mut egui::Ui, k: usize, body: &mut dyn FnMut(&mut egui::Ui)| {
        let builder = egui::UiBuilder::new()
            .max_rect(column(k))
            .layout(egui::Layout::top_down(egui::Align::Min));
        ui.scope_builder(builder, |ui| {
            ui.set_width(COLUMN);
            body(ui)
        });
    };

    in_column(ui, 0, &mut |ui| {
        theme::section_title(ui, "Buttons", None);
        Button::new("Prepare everything")
            .icon(Icon::PrepareAll)
            .attention()
            .wide()
            .show(ui);
        Button::new("Prepare everything")
            .icon(Icon::PrepareAll)
            .attention()
            .wide()
            .enabled(false)
            .show(ui);
        Button::new("Export slices to file")
            .icon(Icon::Export)
            .primary()
            .wide()
            .show(ui);
        Button::new("Export slices to file")
            .icon(Icon::Export)
            .primary()
            .wide()
            .enabled(false)
            .show(ui);
        ui.horizontal(|ui| {
            Button::new("Next").attention().tall().show(ui);
            Button::new("Next").primary().tall().show(ui);
            Button::new("Back").tall().show(ui);
            Button::new("Skip").look(Look::Ghost).tall().show(ui);
        });
        ui.horizontal(|ui| {
            Button::new("Duplicate")
                .icon(Icon::Duplicate)
                .searched()
                .show(ui);
            Button::new("Delete")
                .icon(Icon::Delete)
                .enabled(false)
                .searched()
                .show(ui);
        });
        ui.horizontal(|ui| {
            Button::icon_only(Icon::Undo).look(Look::Plain).show(ui);
            icons::button(ui, Icon::Select, true, 28.0, "Select");
            icons::button(ui, Icon::Move, false, 28.0, "Move");
        });
        theme::group_title(ui, "Keys");
        ui.horizontal(|ui| {
            Keycap::show(ui, "Cmd+L");
            theme::key(ui, "Tab");
        });
        theme::group_title(ui, "Lists");
        ui.horizontal(|ui| {
            Select::new("gallery select")
                .width(150.0)
                .selected_text("Elegoo Saturn 4 Ultra")
                .show(ui, |_| {});
            MoreMenu::new("More…").show(ui, |_| {});
        });
        ui.horizontal(|ui| {
            Button::words("Saturn 4 Ultra")
                .look(Look::Item)
                .selected(true)
                .show(ui);
            Button::words("Mars 5").look(Look::Item).show(ui);
        });
        ui.horizontal(|ui| {
            Radio::words(true, "Mine").show(ui);
            Radio::words(false, "Guest").show(ui);
            Button::new("Copy")
                .icon(Icon::Copy)
                .look(Look::Plain)
                .show(ui);
        });
        theme::group_title(ui, "Words");
        ui.label(Text::page_title("bracket_v2.goo"));
        ui.horizontal(|ui| {
            ui.label(Text::figure("42%"));
            ui.label(Text::value("1 h 20 m"));
        });
        ui.horizontal(|ui| {
            Chip::show(ui, Status::Problem.color(), "Recording time-lapse");
            Chip::show(ui, Status::Working.color(), "Exposing");
        });
    });

    in_column(ui, 1, &mut |ui| {
        theme::section_title(ui, "Choices", Some(Icon::SupportTypes));
        segmented::segments(ui, |ui| {
            ui.horizontal(|ui| {
                let w = ((ui.available_width() - size::TRACK_PAD) / 2.0).max(60.0);
                segmented::step_tab(ui, true, icons::atom(Icon::Model), "1  Prepare", w);
                segmented::step_tab(ui, false, icons::atom(Icon::Slice), "2  Preview", w);
            })
        });
        let words = ["Light", "Medium", "Heavy"];
        crate::rows::segmented(ui, words.len(), |ui, k| {
            segmented::toggle(ui, k == 1, words[k]);
        });
        let tools = [(Icon::Select, "Select"), (Icon::SupportAdd, "Add")];
        crate::rows::segmented(ui, tools.len(), |ui, k| {
            segmented::toggle_icon(ui, k == 0, icons::atom(tools[k].0), tools[k].1);
        });
        let (mut on, mut off) = (true, false);
        Checkbox::new(&mut on, "Keep supports placed by hand")
            .searched()
            .show(ui);
        Checkbox::new(&mut off, "Only where painted")
            .searched()
            .show(ui);
        theme::group_title(ui, "Status");
        ui.horizontal(|ui| {
            for s in Status::ALL {
                StatusDot::show(ui, s.color());
            }
        });
        for s in Status::ALL {
            theme::status_card(ui, s, "Tip", |ui| {
                ui.label("Supports are placed where the model would sag.");
            });
        }
    });

    in_column(ui, 2, &mut |ui| {
        theme::section(ui, "Print summary", |ui| {
            theme::row(ui, "Layers", "580");
            theme::row(ui, "Height", "29.00 mm");
            let mut x = 12.5f64;
            theme::field(
                ui,
                None,
                "X",
                NumberField::new(&mut x).suffix(" mm").max_decimals(2),
            );
            theme::field_row(ui, "Number of copies", |ui, _| {
                let mut n = 4u32;
                ui.add(NumberField::new(&mut n));
            });
        });
        theme::fold(ui, "More automatic settings", false, |ui| {
            theme::row(ui, "Lean at most", "35°");
        });
        theme::fold(ui, "Bracing and plate grid", true, |ui| {
            theme::row(ui, "Grid", "Off");
        });
        theme::progress(ui, egui::ProgressBar::new(0.4).text("Slicing 40%"));
        theme::step_dots(ui, 1, 4);
        super::NeedScale::show(ui);
        theme::card(ui, |ui| {
            ui.label(Text::eyebrow("Tip"));
            ui.label(Text::title("Elegoo Saturn 4 Ultra"));
            ui.label("ABS-Like V3 Black 50 µm");
        });
        theme::group_title(ui, "Fields");
        let mut query = String::from("saturn");
        SearchField::new(&mut query, "Search printers").show(ui);
        ui.horizontal(|ui| {
            let (mut name, mut key) = (String::new(), String::from("secret"));
            let w = (ui.available_width() - ui.spacing().item_spacing.x) / 2.0;
            TextField::new(&mut name).hint("Name").width(w).show(ui);
            TextField::new(&mut key).password().width(w).show(ui);
        });
    });
}

/// The gallery's pixels, `AREA` from the window's top left, in the light
/// or dark look; `None` without a GPU.
fn render(h: &mut Harness, name: &str, dark: bool) -> Option<Vec<u8>> {
    h.mac_dark(dark);
    let px = h.picture_of(name, draw)?;
    let width = crate::ui_tests::SCREEN.x as usize;
    let (w, rows) = (AREA.x as usize, AREA.y as usize);
    Some(
        px.chunks_exact(width)
            .take(rows)
            .flat_map(|row| row[..w].iter().flatten().copied())
            .collect(),
    )
}

fn folder() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/gallery")
}

fn png(rgba: &[u8]) -> Vec<u8> {
    rs_camera::png::encode_rgba(AREA.x as u32, AREA.y as u32, rgba)
}

/// How many pixels differ by more than [`CHANNEL_SLACK`] in a channel,
/// and a picture of them: those pixels red, the rest the golden faded.
fn compare(golden: &[u8], now: &[u8]) -> (usize, Vec<u8>) {
    let mut moved = 0;
    let mut diff = Vec::with_capacity(now.len());
    for (g, n) in golden.as_chunks::<4>().0.iter().zip(now.as_chunks::<4>().0) {
        if g.iter().zip(n).any(|(a, b)| a.abs_diff(*b) > CHANNEL_SLACK) {
            moved += 1;
            diff.extend_from_slice(&[255, 0, 0, 255]);
        } else {
            diff.extend(g[..3].iter().map(|c| c / 4 + 160));
            diff.push(255);
        }
    }
    (moved, diff)
}

#[test]
fn gallery_matches_goldens() {
    let mut h = Harness::new();
    let update = std::env::var_os("UPDATE_GOLDENS").is_some();
    let dir = folder();
    let mut failures = Vec::new();
    for (look, dark) in [("dark", true), ("light", false)] {
        crate::ui_kit::tokens::fonts::install_brand_fonts(&h.ctx);
        let name = format!("gallery-{look}");
        let Some(now) = render(&mut h, &name, dark) else {
            eprintln!("no GPU: the gallery is not drawn");
            return;
        };
        // For the eye: the same gallery in the Mac's own typeface.
        if std::env::var_os("RS_UI_PICTURES").is_some() {
            crate::ui_kit::tokens::fonts::install_system_fonts(&h.ctx);
            render(&mut h, &format!("gallery-sf-pro-{look}"), dark);
        }
        crate::ui_kit::tokens::fonts::install_brand_fonts(&h.ctx);
        let golden_path = dir.join(format!("{name}.png"));
        let new_path = dir.join(format!("{name}.new.png"));
        let diff_path = dir.join(format!("{name}.diff.png"));
        if update {
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(&golden_path, png(&now)).unwrap();
            let _ = std::fs::remove_file(&new_path);
            let _ = std::fs::remove_file(&diff_path);
            continue;
        }
        let golden = image::open(&golden_path)
            .unwrap_or_else(|e| {
                panic!(
                    "{}: {e}; run UPDATE_GOLDENS=1 cargo test -p offgrid-slicer gallery",
                    golden_path.display()
                )
            })
            .to_rgba8();
        assert_eq!(
            (golden.width(), golden.height()),
            (AREA.x as u32, AREA.y as u32),
            "{name}: the golden is another size; regenerate it"
        );
        let (moved, diff) = compare(golden.as_raw(), &now);
        let allowed = (PIXEL_SLACK * (AREA.x * AREA.y) as f64) as usize;
        if moved > allowed {
            std::fs::write(&new_path, png(&now)).unwrap();
            std::fs::write(&diff_path, png(&diff)).unwrap();
            failures.push(format!(
                "{name}: {moved} pixels differ (at most {allowed}); see {}",
                diff_path.display()
            ));
        } else {
            let _ = std::fs::remove_file(&new_path);
            let _ = std::fs::remove_file(&diff_path);
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn compare_counts_only_pixels_past_the_slack() {
    let golden = [10, 10, 10, 255, 200, 200, 200, 255];
    let near = [10 + CHANNEL_SLACK, 10, 10, 255, 200, 200, 200, 255];
    assert_eq!(compare(&golden, &near).0, 0);
    let far = [10, 10, 10, 255, 200, 200, 200 - CHANNEL_SLACK - 1, 255];
    let (moved, diff) = compare(&golden, &far);
    assert_eq!(moved, 1);
    assert_eq!(&diff[4..8], &[255, 0, 0, 255]);
}
