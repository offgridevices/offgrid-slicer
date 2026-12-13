//! The app's icon: the half-printed cube on Recorder Orange.
//!
//! The pictures live in `assets/icon`: `app-icon.svg` is the drawing for
//! 64 px and up, `app-icon-32.svg` and `app-icon-16.svg` are simpler
//! drawings for the two smallest sizes, and `AppIcon.iconset` holds every
//! size macOS asks for, which `scripts/bundle-macos.sh` turns into the
//! bundle's `AppIcon.icns` with `iconutil`. `app.ico` is the Windows icon.
//!
//! The window takes `app-512.png`, built into the program, so the Dock
//! shows the icon even when the app runs outside its bundle.

use eframe::egui::IconData;

/// The 512 px icon, as the window and the Dock show it.
const PNG: &[u8] = include_bytes!("../../../assets/icon/app-512.png");

/// The window's icon, or `None` (the system's plain icon) if the built-in
/// picture cannot be read.
pub fn window_icon() -> Option<IconData> {
    let img = image::load_from_memory_with_format(PNG, image::ImageFormat::Png).ok()?;
    let rgba = img.to_rgba8();
    let (width, height) = rgba.dimensions();
    Some(IconData {
        rgba: rgba.into_raw(),
        width,
        height,
    })
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    fn icon_dir() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/icon")
    }

    #[test]
    fn window_icon_is_512_square_with_see_through_corners() {
        let icon = super::window_icon().expect("the built-in icon reads");
        assert_eq!((icon.width, icon.height), (512, 512));
        assert_eq!(icon.rgba.len(), 512 * 512 * 4);
        // The rounded tile sits inside a clear margin, as macOS icons do.
        assert_eq!(icon.rgba[3], 0, "the top-left corner is see-through");
        let mid = (256 * 512 + 256) * 4;
        assert_eq!(icon.rgba[mid + 3], 255, "the middle is solid");
    }

    /// Every file `iconutil` needs for the bundle's icon is there, at the
    /// size its name says, with see-through corners.
    #[test]
    fn bundle_icon_files_exist_at_the_right_sizes() {
        let set = icon_dir().join("AppIcon.iconset");
        let mut want = Vec::new();
        for s in [16u32, 32, 128, 256, 512] {
            want.push((format!("icon_{s}x{s}.png"), s));
            want.push((format!("icon_{s}x{s}@2x.png"), s * 2));
        }
        for (name, px) in &want {
            let path = set.join(name);
            let img = image::open(&path)
                .unwrap_or_else(|e| panic!("{} cannot be read: {e}", path.display()))
                .to_rgba8();
            assert_eq!(img.dimensions(), (*px, *px), "{name} is the wrong size");
            assert_eq!(img.get_pixel(0, 0)[3], 0, "{name} has a solid corner");
        }
        // Nothing else in the folder: iconutil refuses names it does not know.
        let mut have: Vec<String> = std::fs::read_dir(&set)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|n| !n.starts_with('.'))
            .collect();
        have.sort();
        let mut names: Vec<String> = want.into_iter().map(|(n, _)| n).collect();
        names.sort();
        assert_eq!(have, names);
    }

    /// The Windows icon holds 16, 32, 48 and 256 px pictures.
    #[test]
    fn windows_icon_has_its_four_sizes() {
        let d = std::fs::read(icon_dir().join("app.ico")).unwrap();
        assert_eq!(&d[..4], &[0, 0, 1, 0], "an icon file");
        let n = u16::from_le_bytes([d[4], d[5]]) as usize;
        let sizes: Vec<u32> = (0..n)
            .map(|i| match d[6 + 16 * i] {
                0 => 256,
                s => s as u32,
            })
            .collect();
        assert_eq!(sizes, [16, 32, 48, 256]);
    }

    /// The drawings the pictures were made from are kept beside them.
    #[test]
    fn icon_drawings_are_kept() {
        for name in ["app-icon.svg", "app-icon-32.svg", "app-icon-16.svg"] {
            let svg = std::fs::read_to_string(icon_dir().join(name)).unwrap();
            assert!(svg.contains("<svg"), "{name} is a drawing");
        }
    }
}
