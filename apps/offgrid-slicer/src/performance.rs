//! Settings › Performance: how much the 3-D view draws (quality and eco
//! mode), whether frames wait for the screen, and which graphics card the
//! app asks for. Kept in the preferences; the graphics card takes effect
//! the next time the app opens, everything else at once.

use eframe::egui;
use eframe::{egui_wgpu, wgpu};

use crate::app::App;
use crate::i18n::tr;
use crate::settings_ui::Preferences;
use crate::theme;

/// How much shading the 3-D view draws: Low / Medium / High profiles.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Quality {
    Low,
    Medium,
    High,
}

impl Quality {
    const ALL: [Self; 3] = [Self::Low, Self::Medium, Self::High];

    fn name(self) -> &'static str {
        match self {
            Self::Low => "Low",
            Self::Medium => "Medium",
            Self::High => "High",
        }
    }

    /// The view effects it turns on: shadows, ambient occlusion.
    fn effects(self) -> (bool, bool) {
        match self {
            Self::Low => (false, false),
            Self::Medium => (true, false),
            Self::High => (true, true),
        }
    }

    /// The profile the effects chosen in the View menu match, if any.
    pub fn of(p: &Preferences) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|q| q.effects() == (p.view_shadows, p.view_ambient_occlusion))
    }

    fn apply(self, p: &mut Preferences) {
        (p.view_shadows, p.view_ambient_occlusion) = self.effects();
    }
}

/// The graphics card the app asks for when it opens.
pub fn power_preference(p: &Preferences) -> wgpu::PowerPreference {
    match p.graphics_card.as_str() {
        "low_power" => wgpu::PowerPreference::LowPower,
        "high_performance" => wgpu::PowerPreference::HighPerformance,
        _ => wgpu::PowerPreference::default(),
    }
}

/// How frames are shown: waiting for the screen, or as soon as drawn.
pub fn surface(p: &Preferences) -> egui_wgpu::SurfaceConfig {
    egui_wgpu::SurfaceConfig {
        present_mode: if p.unlimited_frames {
            wgpu::PresentMode::AutoNoVsync
        } else {
            wgpu::PresentMode::AutoVsync
        },
        ..egui_wgpu::SurfaceConfig::HIGH_THROUGHPUT
    }
}

/// The window's graphics set up from the saved preferences.
pub fn wgpu_options(p: &Preferences) -> egui_wgpu::WgpuConfiguration {
    let mut setup = egui_wgpu::WgpuSetupCreateNew::without_display_handle();
    setup.power_preference = power_preference(p);
    egui_wgpu::WgpuConfiguration {
        surface: surface(p),
        wgpu_setup: egui_wgpu::WgpuSetup::CreateNew(setup),
        ..Default::default()
    }
}

/// The 3-D view's pixels per point: at most one in eco mode, so a sharp
/// (Retina) screen draws a quarter of the pixels.
pub fn view_pixels_per_point(p: &Preferences, ppp: f32) -> f32 {
    if p.eco_mode { ppp.min(1.0) } else { ppp }
}

/// Each frame: show frames as the preferences ask.
pub fn frame(app: &App, frame: &mut eframe::Frame) {
    frame.set_wgpu_surface_config(surface(&app.settings.prefs));
}

/// The Performance part of the Settings menu: menu rows, a dot on the
/// chosen quality and graphics card.
pub fn menu(app: &mut App, ui: &mut egui::Ui) {
    use crate::menus;
    menus::sub(ui, "Performance", |ui| {
        let mut changed = false;
        let p = &mut app.settings.prefs;
        let now = Quality::of(p);
        menus::note(ui, "3-D view quality");
        for q in Quality::ALL {
            let r = menus::radio(ui, now == Some(q), tr(q.name())).on_hover_text(tr(
                "Low: no shadows. Medium: shadows. High: shadows and shading in creases.",
            ));
            if theme::in_row(r, "3-D view quality", q.name()).clicked() {
                q.apply(p);
                changed = true;
            }
        }
        menus::separator(ui);
        changed |= menus::check(ui, &mut p.eco_mode, "Eco mode")
            .on_hover_text(tr(
                "Draws the 3-D view with fewer pixels on sharp screens, for less heat and battery use",
            ))
            .changed();
        changed |= menus::check(ui, &mut p.unlimited_frames, "Unlimited frame rate")
            .on_hover_text(tr(
                "Show each frame as soon as it is drawn instead of waiting for the screen; \
                 smoother on some computers, but uses more power",
            ))
            .changed();
        menus::separator(ui);
        menus::note(ui, "Graphics card");
        for (key, name) in [
            ("", "Automatic"),
            ("low_power", "Power saving"),
            ("high_performance", "Fastest"),
        ] {
            let r = menus::radio(ui, p.graphics_card == key, tr(name))
                .on_hover_text(tr("Used the next time the app opens"));
            if theme::in_row(r, "Graphics card", name).clicked() {
                p.graphics_card = key.into();
                changed = true;
            }
        }
        if let Some(gpu) = &app.gpu_name {
            menus::note(ui, &crate::i18n::trf("In use: {}", &[gpu]));
        }
        menus::separator(ui);
        if menus::item(ui, "Reset performance settings").clicked() {
            let d = Preferences::default();
            let p = &mut app.settings.prefs;
            (p.view_shadows, p.view_ambient_occlusion, p.view_vignette) =
                (d.view_shadows, d.view_ambient_occlusion, d.view_vignette);
            (p.eco_mode, p.unlimited_frames, p.graphics_card) =
                (d.eco_mode, d.unlimited_frames, d.graphics_card);
            changed = true;
        }
        if changed {
            app.settings.mark_prefs();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quality_profiles_set_the_view_effects() {
        let mut p = Preferences::default();
        assert_eq!(Quality::of(&p), Some(Quality::High));
        Quality::Low.apply(&mut p);
        assert!(!p.view_shadows && !p.view_ambient_occlusion);
        assert_eq!(Quality::of(&p), Some(Quality::Low));
        p.view_ambient_occlusion = true;
        assert_eq!(Quality::of(&p), None);
    }

    #[test]
    fn eco_mode_caps_the_view_at_one_pixel_per_point() {
        let mut p = Preferences::default();
        assert_eq!(view_pixels_per_point(&p, 2.0), 2.0);
        p.eco_mode = true;
        assert_eq!(view_pixels_per_point(&p, 2.0), 1.0);
        assert_eq!(view_pixels_per_point(&p, 0.5), 0.5);
        assert_eq!(surface(&p).present_mode, wgpu::PresentMode::AutoVsync);
        p.unlimited_frames = true;
        assert_eq!(surface(&p).present_mode, wgpu::PresentMode::AutoNoVsync);
        p.graphics_card = "low_power".into();
        assert_eq!(power_preference(&p), wgpu::PowerPreference::LowPower);
    }
}
