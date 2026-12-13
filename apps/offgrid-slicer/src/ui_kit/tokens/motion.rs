//! How long things change, in seconds (brand motion tokens `state` and
//! `swap`), and fading by them. No springs and no bounces.
//!
//! Only colour and opacity move, never the layout: hover fills fade over
//! [`STATE`], a fold's content, a new step's panel, menus and
//! tooltips over [`SWAP`]. Settings › Reduce motion, or the Mac's
//! own setting, turns it all off ([`set_motion`]).
//!

use eframe::egui;
use std::sync::atomic::{AtomicBool, Ordering};

/// A hover fill fading in or out (linear).
pub const STATE: f32 = 0.12;
/// Content that appears in place: a fold's body, a step's panel, a
/// menu or a tooltip (ease-out).
pub const SWAP: f32 = 0.12;

static MAC_REDUCES_MOTION: AtomicBool = AtomicBool::new(false);

/// Things fade in and out in this window: unless Settings › Reduce motion
/// or the Mac's own Reduce motion is on. The window's style keeps it, as
/// egui's own fades (menus, tooltips, windows) read it there.
pub fn motion(ctx: &egui::Context) -> bool {
    ctx.global_style().animation_time > 0.0
}

/// Let things move when `wanted` (Settings › Reduce motion off) and the
/// Mac does not ask for less motion.
pub fn set_motion(ctx: &egui::Context, wanted: bool) {
    let on = wanted && !MAC_REDUCES_MOTION.load(Ordering::Relaxed);
    if motion(ctx) != on {
        ctx.all_styles_mut(|s| s.animation_time = if on { SWAP } else { 0.0 });
    }
}

/// Ask the Mac once whether it wants less motion (System Settings ›
/// Accessibility › Display › Reduce motion), in the background.
pub(crate) fn read_mac_motion(ctx: &egui::Context) {
    #[cfg(all(target_os = "macos", not(test)))]
    {
        static ASKED: std::sync::Once = std::sync::Once::new();
        let ctx = ctx.clone();
        ASKED.call_once(|| {
            std::thread::spawn(move || {
                let out = std::process::Command::new("/usr/bin/defaults")
                    .args(["read", "com.apple.universalaccess", "reduceMotion"])
                    .output();
                let reduce = out.is_ok_and(|o| String::from_utf8_lossy(&o.stdout).trim() == "1");
                MAC_REDUCES_MOTION.store(reduce, Ordering::Relaxed);
                ctx.request_repaint();
            });
        });
    }
    #[cfg(not(all(target_os = "macos", not(test))))]
    let _ = ctx;
}

/// 0 to 1 as `on` turns true (back as it turns false), over
/// [`STATE`], linear: for a hover fill.
pub fn fade(ctx: &egui::Context, id: egui::Id, on: bool) -> f32 {
    let time = if motion(ctx) { STATE } else { 0.0 };
    ctx.animate_bool_with_time(id, on, time)
}

/// How far in (0 to 1) content shown for `key` under `id` has faded,
/// over [`SWAP`] since `key` last changed: a new step's panel. The
/// first `key` ever shown is in at once (nothing animates on first paint).
pub fn swap_in(ui: &mut egui::Ui, id: egui::Id, key: impl std::hash::Hash + std::fmt::Debug) {
    let key = id.with(key);
    let now = ui.input(|i| i.time);
    let since = ui.ctx().data_mut(|d| {
        let (shown, at) = d.get_temp_mut_or_insert_with(id, || (key, f64::NEG_INFINITY));
        if *shown != key {
            *shown = key;
            *at = now;
        }
        now - *at
    });
    if !motion(ui.ctx()) {
        return;
    }
    let t = (since as f32 / SWAP).clamp(0.0, 1.0);
    if t < 1.0 {
        ui.multiply_opacity(egui::emath::easing::cubic_out(t));
        ui.ctx().request_repaint();
    }
}
