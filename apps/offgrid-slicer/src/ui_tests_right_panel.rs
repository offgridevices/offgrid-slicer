//! The right panel, section by section, in both looks: pictures for a
//! person to check (`RS_UI_PICTURES`), taken as the panel scrolls from
//! top to bottom in each of its states.

use eframe::egui::{self, Event, Pos2, Vec2};
use serde_json::json;

use crate::ui_tests::{Harness, SCREEN};

/// The right panel's columns in a picture (points = pixels at 1×): the
/// panel is a quarter of the window, 360 points, at the window's right.
const PANEL_X: std::ops::Range<usize> = 1072..1440;

fn scroll(h: &mut Harness, dy: f32) {
    let at = Pos2::new(1260.0, 600.0);
    h.step(vec![
        Event::PointerMoved(at),
        Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: Vec2::new(0.0, dy),
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Unknown,
            modifiers: egui::Modifiers::NONE,
        },
    ]);
    // The pointer leaves, so no row shows its hover; smooth scrolling
    // comes to rest.
    h.step(vec![Event::PointerMoved(Pos2::new(600.0, 450.0))]);
    for _ in 0..40 {
        h.step(Vec::new());
    }
    h.settle();
}

/// The panel's columns of the last frame, or `None` without a GPU.
fn panel_pixels(h: &Harness) -> Option<Vec<[u8; 4]>> {
    let px = h.picture("right-panel-frame")?;
    let px = &px;
    let w = SCREEN.x as usize;
    Some(
        (0..SCREEN.y as usize)
            .flat_map(|y| PANEL_X.map(move |x| px[y * w + x]))
            .collect(),
    )
}

/// The panel scrolled from its top to its foot, the views side by side,
/// saved as `<name>.png` in `dir`.
fn strip(h: &mut Harness, dir: &std::path::Path, name: &str) {
    scroll(h, 20_000.0);
    let mut shots: Vec<Vec<[u8; 4]>> = Vec::new();
    for _ in 0..16 {
        let Some(px) = panel_pixels(h) else {
            return;
        };
        if shots.last() == Some(&px) {
            break;
        }
        shots.push(px);
        // A wheel step moves the panel a short way: eight of them, about
        // the panel's scrolling height less some overlap.
        for _ in 0..8 {
            scroll(h, -160.0);
        }
    }
    let (pw, ph) = (PANEL_X.len(), SCREEN.y as usize);
    let gap = 12;
    let w = shots.len() * (pw + gap) - gap;
    let mut img =
        image::RgbaImage::from_pixel(w as u32, ph as u32, image::Rgba([255, 0, 255, 255]));
    for (k, shot) in shots.iter().enumerate() {
        for y in 0..ph {
            for x in 0..pw {
                img.put_pixel(
                    (k * (pw + gap) + x) as u32,
                    y as u32,
                    image::Rgba(shot[y * pw + x]),
                );
            }
        }
    }
    img.save(dir.join(format!("{name}.png"))).unwrap();
}

/// Every state of the right panel, by day and by night. `RS_PANEL_FONT`
/// picks the type: `archivo` (the bundled font, as tests measure it) or
/// `system` (the app's own choice on this Mac, SF Pro first); egui's own
/// font otherwise.
#[test]
fn right_panel_pictures() {
    let Ok(dir) = std::env::var("RS_UI_PICTURES") else {
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    let tag = std::env::var("RS_PANEL_TAG").unwrap_or_else(|_| "panel".into());
    for (dark, look) in [(true, "dark"), (false, "light")] {
        let mut h = Harness::new();
        if h.app.viewport.is_none() {
            return;
        }
        match std::env::var("RS_PANEL_FONT").as_deref() {
            Ok("archivo") => crate::ui_kit::tokens::fonts::install_brand_fonts(&h.ctx),
            Ok("system") => crate::ui_kit::tokens::fonts::install_system_fonts(&h.ctx),
            _ => {}
        }
        h.mac_dark(dark);
        h.click("1  Prepare");
        h.settle();
        strip(&mut h, &dir, &format!("{tag}-{look}-1-empty"));

        let id = h.add_tee();
        h.click("Selected model");
        h.settle();
        assert!(h.app.scene.supports.len() >= 4, "no supports");
        h.agent_ok("select", json!({"models": [id], "supports": []}));
        h.look_at_models();
        h.settle();
        strip(&mut h, &dir, &format!("{tag}-{look}-2-model"));

        let some: Vec<String> = h
            .app
            .scene
            .supports
            .iter()
            .step_by(2)
            .map(|s| s.id.clone())
            .collect();
        h.agent_ok("select", json!({"supports": some}));
        h.settle();
        strip(&mut h, &dir, &format!("{tag}-{look}-3-supports-selected"));

        h.click("2  Preview");
        h.settle();
        let t0 = std::time::Instant::now();
        while h.app.slice_job.is_some() && t0.elapsed().as_secs() < 120 {
            std::thread::sleep(std::time::Duration::from_millis(20));
            h.step(Vec::new());
        }
        h.settle();
        strip(&mut h, &dir, &format!("{tag}-{look}-4-preview"));
    }
}

/// The face whose full name is `full` ("Avenir Next Demi Bold": its
/// family, then its style unless "Regular") in a font collection.
fn face_index(bytes: &[u8], full: &str) -> Option<u32> {
    faces(bytes)
        .iter()
        .position(|(family, style)| {
            let name = if style == "Regular" {
                family.clone()
            } else {
                format!("{family} {style}")
            };
            name == full
        })
        .map(|k| k as u32)
}

/// Every face's (family, style) names in a font file.
fn faces(bytes: &[u8]) -> Vec<(String, String)> {
    use skrifa::MetadataProvider;
    let Ok(file) = skrifa::raw::FileRef::new(bytes) else {
        return Vec::new();
    };
    file.fonts()
        .flatten()
        .map(|f| {
            let name = |id| {
                f.localized_strings(id)
                    .english_or_first()
                    .map(|n| n.to_string())
                    .unwrap_or_default()
            };
            (
                name(skrifa::string::StringId::FAMILY_NAME),
                name(skrifa::string::StringId::SUBFAMILY_NAME),
            )
        })
        .collect()
}

/// Archivo beside fonts already on the Mac (not bundled), set as the
/// panel sets its words, by night over day: a picture for the person to
/// choose from (`RS_FONT_PICTURE`: the folder for it).
#[test]
fn font_comparison_picture() {
    use egui::epaint::text::{FontData, FontTweak, VariationCoords};
    let Ok(out) = std::env::var("RS_FONT_PICTURE") else {
        return;
    };
    let archivo = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../assets/fonts/Archivo[wdth,wght].ttf");
    let var = |w: f32| VariationCoords::new([(b"wght", w)]);
    let arch = |wd: f32, w: f32| VariationCoords::new([(b"wdth", wd), (b"wght", w)]);
    // (shown name, file, (regular face, coords), (semibold face, coords))
    type Face = (Option<&'static str>, VariationCoords);
    let fonts: [(&str, std::path::PathBuf, Face, Face); 4] = [
        (
            "Archivo (now)",
            archivo,
            (None, arch(100.0, 400.0)),
            (None, arch(100.0, 600.0)),
        ),
        (
            "SF Pro (the Mac's own)",
            "/System/Library/Fonts/SFNS.ttf".into(),
            (None, var(400.0)),
            (None, var(590.0)),
        ),
        (
            "Helvetica Neue",
            "/System/Library/Fonts/HelveticaNeue.ttc".into(),
            (Some("Helvetica Neue"), VariationCoords::default()),
            (Some("Helvetica Neue Medium"), VariationCoords::default()),
        ),
        (
            "Avenir Next",
            "/System/Library/Fonts/Avenir Next.ttc".into(),
            (Some("Avenir Next"), VariationCoords::default()),
            (Some("Avenir Next Demi Bold"), VariationCoords::default()),
        ),
    ];
    let mut defs = egui::FontDefinitions::default();
    let mut names = Vec::new();
    for (k, (shown, file, regular, semi)) in fonts.iter().enumerate() {
        let Ok(bytes) = std::fs::read(file) else {
            continue;
        };
        let bytes = std::sync::Arc::new(bytes);
        for (suffix, (style, coords)) in [("r", regular), ("s", semi)] {
            let index = match style {
                Some(s) => face_index(&bytes, s)
                    .unwrap_or_else(|| panic!("{s} in {file:?}: {:?}", faces(&bytes))),
                None => 0,
            };
            let key = format!("f{k}{suffix}");
            let tweak = FontTweak {
                coords: coords.clone(),
                ..Default::default()
            };
            let data = FontData::from_blob(bytes.clone(), index).tweak(tweak);
            defs.font_data.insert(key.clone(), data.into());
            defs.families
                .insert(egui::FontFamily::Name(key.clone().into()), vec![key]);
        }
        names.push((k, *shown));
    }
    let mut h = Harness::new();
    if h.app.viewport.is_none() {
        return;
    }
    let col = SCREEN.x / names.len() as f32;
    h.picture_of("font-comparison", |ui| {
        ui.ctx().set_fonts(defs.clone());
        egui::CentralPanel::default()
            .frame(crate::ui_kit::Surface::plain())
            .show(ui, |ui| {
                for (look, top, bg, ink, soft, quiet, line, field) in [
                    (
                        "night",
                        0.0,
                        egui::Color32::from_rgb(0x0A, 0x0A, 0x0A),
                        egui::Color32::from_rgb(0xF2, 0xEF, 0xEA),
                        egui::Color32::from_rgb(0xC9, 0xC4, 0xBA),
                        egui::Color32::from_rgb(0x9A, 0x96, 0x8E),
                        egui::Color32::from_rgba_unmultiplied(0xF2, 0xEF, 0xEA, 20),
                        egui::Color32::from_rgb(0x1C, 0x1C, 0x1B),
                    ),
                    (
                        "day",
                        SCREEN.y / 2.0,
                        egui::Color32::from_rgb(0xF2, 0xEF, 0xEA),
                        egui::Color32::from_rgb(0x11, 0x11, 0x11),
                        egui::Color32::from_rgb(0x4A, 0x48, 0x44),
                        egui::Color32::from_rgb(0x6E, 0x6A, 0x63),
                        egui::Color32::from_rgba_unmultiplied(0x11, 0x11, 0x11, 20),
                        egui::Color32::WHITE,
                    ),
                ] {
                    let band = egui::Rect::from_min_size(
                        egui::pos2(0.0, top),
                        egui::vec2(SCREEN.x, SCREEN.y / 2.0),
                    );
                    ui.painter().rect_filled(band, 0.0, bg);
                    for (n, (k, shown)) in names.iter().enumerate() {
                        let r = family_font(*k, false);
                        let s = family_font(*k, true);
                        let p = ui.painter();
                        let x = n as f32 * col + 28.0;
                        let w = col - 56.0;
                        let mut y = top + 28.0;
                        p.text(
                            egui::pos2(x, y),
                            egui::Align2::LEFT_TOP,
                            format!("{} · {look}", shown),
                            egui::FontId::new(11.0, r.clone()),
                            quiet,
                        );
                        y += 30.0;
                        p.text(
                            egui::pos2(x, y),
                            egui::Align2::LEFT_TOP,
                            "Supports",
                            egui::FontId::new(14.0, s.clone()),
                            ink,
                        );
                        y += 28.0;
                        p.text(
                            egui::pos2(x, y),
                            egui::Align2::LEFT_TOP,
                            "Support type",
                            egui::FontId::new(12.0, s.clone()),
                            quiet,
                        );
                        y += 24.0;
                        for (key, value) in [
                            ("Contact diameter", "0.60 mm"),
                            ("Layer height", "0.050 mm"),
                            ("Bottom exposure", "32.5 s"),
                            ("Print time", "about 41m 47s"),
                        ] {
                            p.text(
                                egui::pos2(x, y + 14.0),
                                egui::Align2::LEFT_CENTER,
                                key,
                                egui::FontId::new(13.0, r.clone()),
                                soft,
                            );
                            let f = egui::Rect::from_min_size(
                                egui::pos2(x + w - 110.0, y),
                                egui::vec2(110.0, 28.0),
                            );
                            p.rect(
                                f,
                                8.0,
                                field,
                                egui::Stroke::new(1.0, line),
                                egui::StrokeKind::Inside,
                            );
                            p.text(
                                egui::pos2(f.right() - 10.0, f.center().y),
                                egui::Align2::RIGHT_CENTER,
                                value,
                                egui::FontId::new(13.0, s.clone()),
                                ink,
                            );
                            y += 32.0;
                        }
                        y += 12.0;
                        let b = egui::Rect::from_min_size(egui::pos2(x, y), egui::vec2(w, 32.0));
                        p.rect_filled(b, 8.0, egui::Color32::from_rgb(0xFF, 0x4F, 0x00));
                        p.text(
                            b.center(),
                            egui::Align2::CENTER_CENTER,
                            "Prepare everything",
                            egui::FontId::new(13.0, s.clone()),
                            egui::Color32::WHITE,
                        );
                        y += 48.0;
                        p.text(
                            egui::pos2(x, y),
                            egui::Align2::LEFT_TOP,
                            "Orients, supports, arranges and slices\nevery model. 0123456789",
                            egui::FontId::new(12.0, r.clone()),
                            quiet,
                        );
                    }
                }
            });
    });
    let src = std::env::var("RS_UI_PICTURES").ok();
    if let Some(src) = src {
        let _ = std::fs::copy(
            std::path::Path::new(&src).join("font-comparison.png"),
            std::path::Path::new(&out).join("font-comparison.png"),
        );
    }
}

/// The font family of column `k`'s regular or semibold face.
fn family_font(k: usize, semi: bool) -> egui::FontFamily {
    egui::FontFamily::Name(format!("f{k}{}", if semi { "s" } else { "r" }).into())
}
