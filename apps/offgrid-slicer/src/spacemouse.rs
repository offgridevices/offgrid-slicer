//! Moving the 3-D view with a 3D mouse: push the cap sideways or up and
//! down to slide the view, pull or push it to zoom, twist it to turn round
//! the model and tilt it to look from higher or lower. The first button
//! fits the view to the models, the second looks from the top.

use eframe::egui;
use rs_spacemouse::Status;
use serde::{Deserialize, Serialize};

use crate::app::App;
use crate::i18n::tr;

/// What the driver reports at full deflection.
const FULL: f64 = 350.0;
/// Deflection ignored, as a share of full, so a cap at rest stays still.
const DEAD: f64 = 0.04;
/// At full deflection and speed 1: screen points slid, zoom steps and
/// drag points turned per second.
const PAN_PER_S: f64 = 900.0;
const ZOOM_PER_S: f64 = 1500.0;
const TURN_PER_S: f64 = 350.0;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Prefs {
    pub on: bool,
    /// 1 is the usual speed.
    pub speed: f64,
    pub reverse_move: bool,
    pub reverse_zoom: bool,
    pub reverse_turn: bool,
}

impl Default for Prefs {
    fn default() -> Self {
        Self {
            on: true,
            speed: 1.0,
            reverse_move: false,
            reverse_zoom: false,
            reverse_turn: false,
        }
    }
}

/// The view change for one frame.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Motion {
    /// Like dragging with the mouse, in screen points (right, down).
    pub pan: [f64; 2],
    /// Zoom steps, toward the model when positive.
    pub zoom: f64,
    /// Like an orbit drag, in screen points (right, down).
    pub orbit: [f64; 2],
}

impl Motion {
    pub fn is_still(&self) -> bool {
        *self == Self::default()
    }
}

fn amount(v: i16) -> f64 {
    let x = (f64::from(v) / FULL).clamp(-1.5, 1.5);
    if x.abs() < DEAD { 0.0 } else { x }
}

/// The view change from the cap's axes over `dt` seconds. The driver's
/// axes are x to the right, y toward the user, z down, then the turns
/// about them (rz: twisting the cap).
pub fn motion(axes: [i16; 6], dt: f64, p: &Prefs) -> Motion {
    let [x, y, z, rx, _ry, rz] = axes.map(amount);
    let k = p.speed.clamp(0.1, 5.0) * dt;
    let sign = |reverse: bool| if reverse { -1.0 } else { 1.0 };
    let (m, zm, t) = (
        sign(p.reverse_move),
        sign(p.reverse_zoom),
        sign(p.reverse_turn),
    );
    Motion {
        pan: [x * PAN_PER_S * k * m, z * PAN_PER_S * k * m],
        zoom: y * ZOOM_PER_S * k * zm,
        orbit: [rz * TURN_PER_S * k * t, -rx * TURN_PER_S * k * t],
    }
}

/// What the app knows of the 3D mouse.
#[derive(Default)]
pub struct SpaceMouse {
    /// `None` until the driver has been tried (at launch).
    pub status: Option<Status>,
    held: u32,
}

/// Connect to the driver (at launch).
pub fn start(app: &mut App, ctx: &egui::Context) {
    let ctx = ctx.clone();
    let name = std::env::current_exe()
        .ok()
        .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
        .unwrap_or_else(|| "offgrid-slicer".into());
    app.space_mouse.status = Some(rs_spacemouse::start(
        &name,
        Box::new(move || ctx.request_repaint()),
    ));
}

/// Move the view by the cap's position and act on button presses.
pub fn frame(app: &mut App, ctx: &egui::Context) {
    if app.space_mouse.status != Some(Status::Ready) || !app.settings.prefs.space_mouse.on {
        return;
    }
    let s = rs_spacemouse::state();
    let pressed = s.buttons & !app.space_mouse.held;
    app.space_mouse.held = s.buttons;
    if pressed & 1 != 0 {
        app.fit_view();
    }
    let dt = f64::from(ctx.input(|i| i.stable_dt)).min(0.1);
    let m = motion(s.axes, dt, &app.settings.prefs.space_mouse);
    let height = app.view_rect.map_or(600.0, |r| f64::from(r.height()));
    let Some(vp) = &mut app.viewport else { return };
    if pressed & 2 != 0 {
        vp.camera.set_view(0.0, 89.0);
    }
    if m.is_still() {
        return;
    }
    vp.camera.pan(m.pan[0], m.pan[1], height);
    vp.camera.zoom(m.zoom);
    vp.camera.orbit(m.orbit[0], m.orbit[1]);
    // Keep moving while the cap is held.
    ctx.request_repaint();
}

/// The 3D mouse submenu of the Settings menu.
pub fn menu(app: &mut App, ui: &mut egui::Ui) {
    use crate::menus;
    menus::sub(ui, "3D mouse", |ui| {
        let (text, ok) = match &app.space_mouse.status {
            Some(Status::Ready) => (tr("Connected to the 3Dconnexion driver").to_string(), true),
            Some(Status::Failed(why)) => (why.clone(), false),
            _ => (
                tr("No 3Dconnexion driver: install it from 3dconnexion.com, then open the app again")
                    .to_string(),
                false,
            ),
        };
        let mark = if ok {
            menus::Mark::Icon(crate::icons::Icon::Check)
        } else {
            menus::Mark::None
        };
        // What the app knows of the driver: words, not a choice.
        menus::Item::new(text).mark(mark).enabled(false).show(ui);
        menus::separator(ui);
        let p = &mut app.settings.prefs.space_mouse;
        let mut changed = menus::check(ui, &mut p.on, "Move the view with the 3D mouse").changed();
        menus::field(ui, "Speed", |ui, _| {
            // Named itself, not by the label: the slider's number box takes
            // its name from the slider.
            changed |= ui
                .add(
                    egui::Slider::new(&mut p.speed, 0.2..=3.0)
                        .fixed_decimals(1)
                        .custom_parser(crate::limits::parse),
                )
                .accessible_name(tr("Speed"))
                .changed();
        });
        changed |= menus::check(ui, &mut p.reverse_move, "Reverse sliding").changed();
        changed |= menus::check(ui, &mut p.reverse_zoom, "Reverse zoom").changed();
        changed |= menus::check(ui, &mut p.reverse_turn, "Reverse turning").changed();
        menus::separator(ui);
        menus::note(ui, "Button 1 fits the view, button 2 looks from the top");
        if changed {
            app.settings.mark_prefs();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_deflections_are_ignored_and_full_ones_scale_with_time() {
        let p = Prefs::default();
        assert!(motion([10, -12, 8, 5, 0, -9], 0.016, &p).is_still());
        let m = motion([350, 0, 0, 0, 0, 0], 0.5, &p);
        assert!((m.pan[0] - 450.0).abs() < 1e-9 && m.pan[1] == 0.0);
        let m = motion([0, 350, 0, 0, 0, -350], 1.0, &p);
        assert!((m.zoom - 1500.0).abs() < 1e-9);
        assert!((m.orbit[0] + 350.0).abs() < 1e-9);
        let r = Prefs {
            reverse_zoom: true,
            speed: 2.0,
            ..p
        };
        assert!((motion([0, 350, 0, 0, 0, 0], 1.0, &r).zoom + 3000.0).abs() < 1e-9);
    }
}
