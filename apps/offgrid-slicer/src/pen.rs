//! How hard a pen presses, from 0 to 1, for drawing supports by pressure.
//!
//! Pens that report as touches (and agents, through the drag tool) send a
//! force with each touch event. On macOS a graphics tablet's pen instead
//! moves the mouse, and the pressure is on the system's current event,
//! which the windowing library does not pass on: it is read from there.
//! A mouse has no pressure: callers take it as half, as browsers report a
//! pressed mouse button.

use eframe::egui;

/// The pen's pressure this frame, if a pen is pressing.
pub fn pressure(ctx: &egui::Context) -> Option<f32> {
    touch(ctx).or_else(tablet)
}

/// The latest force of a touch still down this frame.
fn touch(ctx: &egui::Context) -> Option<f32> {
    ctx.input(|i| {
        i.events.iter().rev().find_map(|e| match e {
            egui::Event::Touch {
                phase: egui::TouchPhase::Start | egui::TouchPhase::Move,
                force: Some(f),
                ..
            } => Some(f.clamp(0.0, 1.0)),
            _ => None,
        })
    })
}

#[cfg(target_os = "macos")]
fn tablet() -> Option<f32> {
    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSApplication, NSEventSubtype, NSEventType};
    let mtm = MainThreadMarker::new()?;
    let event = NSApplication::sharedApplication(mtm).currentEvent()?;
    let kind = event.r#type();
    // Only mouse and tablet events have a subtype and a pressure (asking
    // others raises an exception).
    let from_pen = if kind == NSEventType::TabletPoint {
        true
    } else if kind == NSEventType::LeftMouseDown || kind == NSEventType::LeftMouseDragged {
        event.subtype() == NSEventSubtype::TabletPoint
    } else {
        false
    };
    from_pen.then(|| event.pressure().clamp(0.0, 1.0))
}

#[cfg(not(target_os = "macos"))]
fn tablet() -> Option<f32> {
    None
}
