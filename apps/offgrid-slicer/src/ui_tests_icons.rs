//! The icon pack: every file reads and draws, the folder and the table
//! agree, a broken file does no harm, and pictures of the pack and of the
//! buttons that use it.

use eframe::egui::{self, Color32, Pos2, Rect, Vec2, pos2, vec2};

use crate::app::Screen;
use crate::icons::{self, Icon};
use crate::ui_kit::tokens::color;
use crate::ui_tests::Harness;

/// The shapes one frame paints with `draw` (the frame's own background
/// left out), with their bounds.
fn shapes_of(draw: impl Fn(&egui::Painter)) -> Vec<Rect> {
    let ctx = egui::Context::default();
    let run = |paint: bool| {
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            if paint {
                draw(ui.painter());
            }
        });
        // Only the shapes are looked at: the font atlas is not uploaded.
        out.textures_delta.clear();
        out.shapes
    };
    let before = run(false).len();
    let shapes = run(true);
    shapes[before..]
        .iter()
        .map(|s| s.shape.visual_bounding_rect())
        .collect()
}

#[test]
fn icon_pack_every_file_reads_and_draws_inside_its_box() {
    assert!(icons::problems().is_empty(), "{:?}", icons::problems());
    let rect = Rect::from_min_size(pos2(100.0, 100.0), Vec2::splat(24.0));
    for &icon in Icon::ALL {
        assert!(
            icons::skipped(icon).is_empty(),
            "{}.svg has parts that are not drawn: {:?}",
            icon.file_name(),
            icons::skipped(icon)
        );
        for size in [16.0, 24.0, 48.0] {
            let rect = Rect::from_min_size(rect.min, Vec2::splat(size));
            let shapes = shapes_of(|p| icons::paint(p, rect, icon, Color32::WHITE));
            assert!(!shapes.is_empty(), "{icon:?} draws nothing");
            // Inside its box, give or take the edge smoothing.
            let room = rect.expand(1.0);
            for b in &shapes {
                assert!(
                    room.contains_rect(*b),
                    "{}.svg at {size}: {b:?} leaves {rect:?}",
                    icon.file_name()
                );
            }
        }
    }
}

#[test]
fn icon_pack_folder_matches_the_table() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("icons");
    let mut files: Vec<String> = std::fs::read_dir(&dir)
        .expect("icons folder")
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .filter_map(|n| n.strip_suffix(".svg").map(str::to_string))
        .collect();
    files.sort();
    let mut table: Vec<String> = Icon::ALL
        .iter()
        .map(|i| i.file_name().to_string())
        .collect();
    table.sort();
    // A file without a line in the table would never be drawn.
    assert_eq!(files, table, "icons/*.svg and the table in icons.rs differ");
    assert!(
        dir.join("README.md").is_file(),
        "the folder says how to change icons"
    );
    // Every file says what it is and has the pack's 24 × 24 grid.
    for &icon in Icon::ALL {
        let src = icon.source();
        assert!(
            src.contains(r#"viewBox="0 0 24 24""#),
            "{}.svg is not on the 24 grid",
            icon.file_name()
        );
    }
}

#[test]
fn icon_pack_broken_file_draws_a_placeholder() {
    let rect = Rect::from_min_size(Pos2::ZERO, Vec2::splat(24.0));
    for bad in [
        "",
        "<svg viewBox='0 0 24 24'><path d='M1 1L2'/></svg>",
        "<svg viewBox='0 0 24 24'></svg>",
        "<svg viewBox='0 0 24 24'><g>",
    ] {
        let shapes = shapes_of(|p| icons::paint_source(p, rect, bad, Color32::WHITE));
        assert!(!shapes.is_empty(), "{bad:?} shows nothing");
        assert!(shapes.iter().all(|b| rect.expand(1.0).contains_rect(*b)));
    }
}

/// Save the part `r` of a picture `px` (the harness's screen size),
/// enlarged `k` times, as `<name>.png` in `RS_UI_PICTURES`.
pub(crate) fn save_crop(px: &[[u8; 4]], width: usize, r: Rect, k: usize, name: &str) {
    let Ok(dir) = std::env::var("RS_UI_PICTURES") else {
        return;
    };
    let (x0, y0) = (r.min.x.max(0.0) as usize, r.min.y.max(0.0) as usize);
    let (w, h) = (r.width() as usize, r.height() as usize);
    let mut out = Vec::with_capacity(w * h * k * k * 4);
    for y in 0..h * k {
        for x in 0..w * k {
            let p = px[(y0 + y / k) * width + x0 + x / k];
            out.extend_from_slice(&p);
        }
    }
    let png = rs_camera::png::encode_rgba((w * k) as u32, (h * k) as u32, &out);
    std::fs::write(std::path::Path::new(&dir).join(format!("{name}.png")), png).unwrap();
}

/// One icon of a sheet: its name, its file's text and its colour by day
/// and at night (`None`: the words' ink).
struct SheetIcon {
    name: String,
    source: String,
    ink: Option<[Color32; 2]>,
}

/// The pack as it is, each icon in its own colour.
fn pack_sheet() -> Vec<SheetIcon> {
    Icon::ALL
        .iter()
        .map(|&icon| {
            let mut both = [Color32::BLACK; 2];
            for (k, light) in [true, false].into_iter().enumerate() {
                crate::theme::show_look(&egui::Context::default(), light);
                both[k] = icon.ink();
            }
            let ink = Some(both);
            SheetIcon {
                name: icon.file_name().to_string(),
                source: icon.source().to_string(),
                ink,
            }
        })
        .collect()
}

/// The icons in a folder (`RS_ICON_SHEET_DIR`): every `<name>.svg`, in
/// the colours `colours.txt` gives (lines `name day-hex night-hex`), else
/// in the pack's colour of the icon of that name, else in ink.
fn folder_sheet(dir: &std::path::Path) -> Vec<SheetIcon> {
    let hex = |h: &str| {
        let v = u32::from_str_radix(h.trim_start_matches('#'), 16).ok()?;
        Some(Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8))
    };
    let mut colours = std::collections::HashMap::new();
    if let Ok(t) = std::fs::read_to_string(dir.join("colours.txt")) {
        for line in t.lines() {
            let w: Vec<&str> = line.split_whitespace().collect();
            if let [name, day, night] = w[..]
                && let (Some(d), Some(n)) = (hex(day), hex(night))
            {
                colours.insert(name.to_string(), [d, n]);
            }
        }
    }
    let pack = pack_sheet();
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .map(|r| {
            r.filter_map(|e| e.ok()?.file_name().into_string().ok())
                .filter_map(|n| n.strip_suffix(".svg").map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    names
        .into_iter()
        .map(|name| SheetIcon {
            source: std::fs::read_to_string(dir.join(format!("{name}.svg"))).unwrap_or_default(),
            ink: colours
                .get(&name)
                .copied()
                .or_else(|| pack.iter().find(|p| p.name == name).and_then(|p| p.ink)),
            name,
        })
        .collect()
}

/// A picture of `icons` for a person to judge at real size, saved as
/// `<name>.png` in `RS_UI_PICTURES`: by day on the left, at night on the
/// right; each icon large (48), at the strip's size (22), beside a label
/// (16) and on a chosen button (22), then its name.
fn sheet_picture(icons: &[SheetIcon], name: &str) {
    let Some(vp) = crate::viewport::headless_viewport() else {
        return;
    };
    let ctx = egui::Context::default();
    let cols = 6usize;
    let (cell_w, cell_h) = (150.0f32, 92.0f32);
    // Each half a multiple of 32 px wide: the picture is read back in
    // rows a multiple of 64 px.
    let half = ((cols as f32 * cell_w + 20.0) / 32.0).ceil() * 32.0;
    let rows = icons.len().div_ceil(cols).max(1);
    let (w, h) = (
        (2.0 * half) as usize,
        (rows as f32 * cell_h + 20.0) as usize,
    );
    let raw = egui::RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(w as f32, h as f32))),
        ..Default::default()
    };
    let draw = |ui: &mut egui::Ui| {
        let p = ui.painter();
        for (side, light) in [true, false].into_iter().enumerate() {
            crate::theme::show_look(ui.ctx(), light);
            let x0 = side as f32 * half;
            let ground = Rect::from_min_size(pos2(x0, 0.0), vec2(half, h as f32));
            p.rect_filled(ground, 0.0, color::panel());
            for (n, icon) in icons.iter().enumerate() {
                let (col, row) = (n % cols, n / cols);
                let at = pos2(x0 + 10.0 + col as f32 * cell_w, 10.0 + row as f32 * cell_h);
                let ink = icon.ink.map_or(color::text(), |c| c[side]);
                let src = &icon.source;
                icons::paint_source(p, Rect::from_min_size(at, Vec2::splat(48.0)), src, ink);
                let mut x = at.x + 54.0;
                for s in [22.0, 16.0] {
                    let r = Rect::from_min_size(pos2(x, at.y + 48.0 - s), Vec2::splat(s));
                    icons::paint_source(p, r, src, ink);
                    x += s + 6.0;
                }
                // On a chosen button.
                let chip = Rect::from_min_size(pos2(x, at.y + 48.0 - 30.0), Vec2::splat(30.0));
                p.rect_filled(chip, 6.0, color::selected());
                icons::paint_source(p, chip.shrink(4.0), src, color::on_selected());
                p.text(
                    at + vec2(0.0, 54.0),
                    egui::Align2::LEFT_TOP,
                    &icon.name,
                    egui::FontId::proportional(12.0),
                    color::muted(),
                );
            }
        }
        crate::theme::show_look(ui.ctx(), true);
    };
    // Twice, so the fonts are ready.
    let mut first = ctx.run_ui(raw.clone(), draw);
    vp.apply_ui_textures(&first.textures_delta);
    first.textures_delta.clear();
    let mut out = ctx.run_ui(raw, draw);
    vp.apply_ui_textures(&out.textures_delta);
    out.textures_delta.clear();
    let px = vp.paint_ui(&ctx, out.shapes, 1.0, [w as u32, h as u32]);
    save_crop(
        &px,
        w,
        Rect::from_min_size(Pos2::ZERO, vec2(w as f32, h as f32)),
        1,
        name,
    );
}

/// The whole pack, by day and at night, in its colours (`icon_sheet`).
/// With `RS_ICON_SHEET_DIR` set, the icons in that folder instead, named
/// after `RS_ICON_SHEET_NAME` (default `icon_candidates`): how drafts are
/// judged before they join the pack.
#[test]
fn icon_pack_sheet_picture() {
    if std::env::var("RS_UI_PICTURES").is_err() {
        return;
    }
    match std::env::var("RS_ICON_SHEET_DIR") {
        Ok(dir) => {
            let name = std::env::var("RS_ICON_SHEET_NAME")
                .unwrap_or_else(|_| "icon_candidates".to_string());
            sheet_picture(&folder_sheet(std::path::Path::new(&dir)), &name);
        }
        Err(_) => sheet_picture(&pack_sheet(), "icon_sheet"),
    }
}

#[test]
fn icon_pack_on_the_tool_strip_toolbar_and_support_types() {
    let mut h = Harness::new();
    h.add_block([20.0, 20.0, 10.0]);
    h.app.screen = Screen::Prepare;
    h.settle();
    // Each support type is a button with its own icon; choosing one works.
    for name in ["Light", "Medium", "Heavy"] {
        assert!(h.has(name), "no {name:?}; have {:?}", h.labels());
    }
    h.click("Heavy");
    assert_eq!(h.app.supports.preset, rs_supports::SupportPreset::Heavy);
    h.click("Light");
    assert_eq!(h.app.supports.preset, rs_supports::SupportPreset::Light);
    // The pictures, light and dark.
    icon_pictures(&mut h, "");
    h.mac_dark(true);
    icon_pictures(&mut h, "_dark");
}

/// The tool strip, toolbar, support types and menus, saved as pictures
/// named with `sfx` when `RS_UI_PICTURES` asks for them.
fn icon_pictures(h: &mut Harness, sfx: &str) {
    let Some(px) = h.picture(&format!("icons_supports{sfx}")) else {
        return;
    };
    let width = h.screen.x as usize;
    save_crop(
        &px,
        width,
        Rect::from_min_size(pos2(0.0, 30.0), vec2(900.0, 40.0)),
        2,
        &format!("icons_toolbar{sfx}"),
    );
    save_crop(
        &px,
        width,
        Rect::from_min_size(pos2(0.0, 30.0), vec2(56.0, 600.0)),
        2,
        &format!("icons_strip{sfx}"),
    );
    if let Some(r) = h.find("Light") {
        let r = Rect::from_min_size(r.min - vec2(120.0, 30.0), vec2(420.0, 80.0));
        save_crop(&px, width, r, 2, &format!("icons_support_types{sfx}"));
    }
    // Menu items carry icons too.
    for menu in ["File", "Edit"] {
        h.menu(menu);
        if let Some(px) = h.picture(&format!("icons_menu_{menu}{sfx}")) {
            let crop = Rect::from_min_size(pos2(60.0, 20.0), vec2(420.0, 640.0));
            save_crop(&px, width, crop, 2, &format!("icons_menu_{menu}_crop{sfx}"));
        }
        h.key(egui::Modifiers::NONE, egui::Key::Escape);
    }
    // The strip opens under the pointer and shows names beside the icons.
    let strip = Pos2::new(20.0, 200.0);
    h.step(vec![egui::Event::PointerMoved(strip)]);
    for _ in 0..20 {
        h.step(Vec::new());
    }
    if let Some(px) = h.picture(&format!("icons_strip_open{sfx}")) {
        save_crop(
            &px,
            width,
            Rect::from_min_size(Pos2::ZERO, vec2(240.0, 600.0)),
            2,
            &format!("icons_strip_open_crop{sfx}"),
        );
    }
}
