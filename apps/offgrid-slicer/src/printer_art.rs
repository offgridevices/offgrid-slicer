//! Our own drawings of resin printers, shown wherever the app has no maker's
//! photo of a printer: one per printer the app knows the look of, and a
//! generic one for every other printer.
//!
//! Each drawing is hand-placed SVG (`assets/printers/drawn/*.svg`, written
//! by `tools/printer-art/draw.py`), built in as PNGs at three sizes
//! (`render.py`): 320, 640 and 960 pixels square, so a picture is sharp
//! from the 52-point printer card to the 320-point details on any screen.
//! Nothing in a drawing depends on the theme: its rim and shadow read on
//! light and dark cards alike.

use eframe::egui::{self, Rect};

/// One drawing: which printers it shows, and its pictures.
pub struct Drawing {
    /// Its file name in `assets/printers/drawn`, without `@2x.png`.
    pub key: &'static str,
    /// The printer codes it is a drawing of (the generic one has none).
    pub codes: &'static [&'static str],
    /// The PNGs at 1×, 2× and 3× of [`BASE_PX`].
    pub pngs: [&'static [u8]; 3],
}

/// The 1× picture's width and height in pixels.
pub const BASE_PX: u32 = 320;

macro_rules! drawing {
    ($key:literal, [$($code:literal),*]) => {
        Drawing {
            key: $key,
            codes: &[$($code),*],
            pngs: [
                include_bytes!(concat!("../../../assets/printers/drawn/", $key, "@1x.png")),
                include_bytes!(concat!("../../../assets/printers/drawn/", $key, "@2x.png")),
                include_bytes!(concat!("../../../assets/printers/drawn/", $key, "@3x.png")),
            ],
        }
    };
}

/// The printers drawn one by one. The Saturn 4 Ultra 16K looks just like
/// the Saturn 4 Ultra, so it shares its drawing.
pub const DRAWINGS: &[Drawing] = &[
    drawing!("saturn-4-ultra", ["esat4u", "esat4u16k"]),
    drawing!("mighty-revo-16k-max", ["psmarev16kmax"]),
    drawing!("mighty-revo-16k", ["psmarev16k"]),
    drawing!("mighty-revo-14k", ["psmarev"]),
    drawing!("mighty-8k", ["psmi8k"]),
];

/// The drawing for any other printer: a resin printer of no make.
pub const GENERIC: Drawing = drawing!("generic", []);

/// The drawing of printer `code`: its own, else the generic one.
pub fn of(code: &str) -> &'static Drawing {
    DRAWINGS
        .iter()
        .find(|d| d.codes.contains(&code))
        .unwrap_or(&GENERIC)
}

/// Draw printer `code` inside `rect` (a square reads best), from the
/// smallest picture that is at least as sharp as the screen needs.
pub fn paint(ui: &egui::Ui, rect: Rect, code: &str) {
    let d = of(code);
    let need = rect.width().max(rect.height()) * ui.ctx().pixels_per_point();
    let scale = (1..=3).find(|k| need <= (BASE_PX * k) as f32).unwrap_or(3);
    if let Some(t) = texture(ui.ctx(), d, scale) {
        egui::Image::new((t.id(), rect.size())).paint_at(ui, rect);
    }
}

/// The picture of `d` at `scale` (1 to 3) as a texture, read once; with
/// mipmaps, so it stays smooth drawn smaller.
fn texture(ctx: &egui::Context, d: &Drawing, scale: u32) -> Option<egui::TextureHandle> {
    let id = egui::Id::unique(("printer_drawing", d.key, scale));
    if let Some(t) = ctx.data(|m| m.get_temp::<egui::TextureHandle>(id)) {
        return Some(t);
    }
    let bytes = d.pngs[(scale - 1) as usize];
    let img = image::load_from_memory_with_format(bytes, image::ImageFormat::Png)
        .ok()?
        .to_rgba8();
    let size = [img.width() as usize, img.height() as usize];
    let pixels = egui::ColorImage::from_rgba_unmultiplied(size, img.as_raw());
    let t = ctx.load_texture(
        format!("printer_drawing_{}@{scale}x", d.key),
        pixels,
        egui::TextureOptions::LINEAR.with_mipmap_mode(Some(egui::TextureFilter::Linear)),
    );
    ctx.data_mut(|m| m.insert_temp(id, t.clone()));
    Some(t)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Where the drawings are.
    fn folder() -> std::path::PathBuf {
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/printers/drawn")
    }

    #[test]
    fn every_drawing_has_its_source_and_three_sharp_sizes() {
        for d in DRAWINGS.iter().chain([&GENERIC]) {
            let svg = std::fs::read_to_string(folder().join(format!("{}.svg", d.key))).unwrap();
            assert!(svg.starts_with("<svg"), "{}", d.key);
            for (k, bytes) in d.pngs.iter().enumerate() {
                let img =
                    image::load_from_memory_with_format(bytes, image::ImageFormat::Png).unwrap();
                let px = BASE_PX * (k as u32 + 1);
                assert_eq!(
                    (img.width(), img.height()),
                    (px, px),
                    "{} @{}x",
                    d.key,
                    k + 1
                );
                // A drawing on a clear ground: the corners show the card.
                assert_eq!(img.to_rgba8().get_pixel(0, 0)[3], 0, "{}", d.key);
            }
        }
    }

    #[test]
    fn each_printer_finds_its_own_drawing_else_the_generic_one() {
        assert_eq!(of("esat4u").key, "saturn-4-ultra");
        assert_eq!(of("esat4u16k").key, "saturn-4-ultra");
        assert_eq!(of("psmi8k").key, "mighty-8k");
        assert_eq!(of("esat4").key, "generic");
        assert_eq!(of("").key, "generic");
        // No printer in two drawings.
        let mut codes: Vec<&str> = DRAWINGS
            .iter()
            .flat_map(|d| d.codes.iter().copied())
            .collect();
        let n = codes.len();
        codes.sort_unstable();
        codes.dedup();
        assert_eq!(codes.len(), n);
    }
}
