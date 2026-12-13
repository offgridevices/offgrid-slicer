//! How long the window takes to draw a frame while a person works on a
//! big, sliced plate: turning and panning the view, dragging the layer
//! slider and a setting, and scrolling the panel. A frame must fit in a
//! 60-a-second screen's 16.7 ms; the probe prints each case's times.

use std::time::{Duration, Instant};

use eframe::egui::{self, Event, Modifiers, PointerButton, Pos2, Vec2};

use crate::ui_tests::Harness;

/// The middle, the 95th percentile and the slowest of `times`.
fn spread(times: &mut [Duration]) -> (f64, f64, f64) {
    times.sort();
    let ms = |d: Duration| d.as_secs_f64() * 1000.0;
    let n = times.len();
    (
        ms(times[n / 2]),
        ms(times[(n * 95 / 100).min(n - 1)]),
        ms(times[n - 1]),
    )
}

/// Time each of `frames` frames, each made by `event(i)`.
fn time_frames(
    h: &mut Harness,
    frames: usize,
    mut event: impl FnMut(&mut Harness, usize) -> Vec<Event>,
) -> Vec<Duration> {
    let mut out = Vec::with_capacity(frames);
    for i in 0..frames {
        let ev = event(h, i);
        let t = Instant::now();
        h.step(ev);
        out.push(t.elapsed());
    }
    out
}

/// A plate of many round models, supported and sliced.
fn big_plate() -> Harness {
    let mut h = Harness::new();
    for _ in 0..24 {
        // Round models, 18 000 triangles each, standing on the plate.
        h.add_mesh(rs_mesh::shapes::sphere(7.0, 96));
    }
    h.settle();
    crate::panels::arrange_plate(&mut h.app);
    h.settle();
    // Supported, as a real plate is before slicing.
    let ids: Vec<u64> = h.app.scene.objects.iter().map(|o| o.id).collect();
    let ctx = h.ctx.clone();
    crate::supports::start_auto(&mut h.app, &ctx, &ids);
    h.settle();
    h
}

fn report(what: &str, times: &mut [Duration]) -> (f64, f64, f64) {
    let (mid, p95, max) = spread(times);
    eprintln!("frame time {what}: middle {mid:.2} ms, 95% {p95:.2} ms, slowest {max:.2} ms");
    (mid, p95, max)
}

/// The probe: frame times of each way of working on a big plate.
#[test]
#[ignore = "probe: frame times, run alone with --ignored --nocapture"]
fn frame_times_on_a_big_plate() {
    let mut h = big_plate();
    let view = h.app.view_rect.expect("3-D view");
    let c = view.center();
    // Turning the view in Prepare.
    h.step(vec![Event::PointerMoved(c)]);
    h.step(vec![Event::PointerButton {
        pos: c,
        button: PointerButton::Primary,
        pressed: true,
        modifiers: Modifiers::NONE,
    }]);
    let mut t = time_frames(&mut h, 120, |_, i| {
        let a = i as f32 * 0.05;
        vec![Event::PointerMoved(
            c + Vec2::new(a.cos() * 80.0, a.sin() * 40.0),
        )]
    });
    h.step(vec![Event::PointerButton {
        pos: c,
        button: PointerButton::Primary,
        pressed: false,
        modifiers: Modifiers::NONE,
    }]);
    report("turning the view, Prepare", &mut t);
    // Scrolling the panel.
    let panel = Pos2::new(h.screen.x - 150.0, h.screen.y / 2.0);
    let mut t = time_frames(&mut h, 120, |_, i| {
        let dy = if (i / 30) % 2 == 0 { -40.0 } else { 40.0 };
        vec![
            Event::PointerMoved(panel),
            Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: Vec2::new(0.0, dy),
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Unknown,
                modifiers: Modifiers::NONE,
            },
        ]
    });
    report("scrolling the panel", &mut t);
    // Sliced: the Preview step.
    h.click("2  Preview");
    h.settle();
    let mut t = time_frames(&mut h, 120, |h, i| {
        h.app.layer = (i * 7) % 900;
        Vec::new()
    });
    report("dragging the layer slider", &mut t);
    // What each new layer cost the window before its pixels were made in
    // the background: decoding the layer and laying out its pixels.
    let s = h.app.sliced.as_ref().expect("sliced");
    let mut t: Vec<Duration> = (0..60)
        .map(|k| {
            let i = (k * 7) % s.layers.len();
            let t0 = Instant::now();
            let rects = crate::pixel_layer::lit_rects(s.encoded(i).unwrap(), s.grid.width).unwrap();
            let mesh = crate::pixel_layer::rect_mesh(&rects, &s.grid, s.layers[i].top_z_mm);
            std::hint::black_box(mesh);
            t0.elapsed()
        })
        .collect();
    report("one layer's pixels, made in the window (before)", &mut t);
    // Panning the sliced plate (right-drag).
    h.step(vec![Event::PointerMoved(c)]);
    h.step(vec![Event::PointerButton {
        pos: c,
        button: PointerButton::Secondary,
        pressed: true,
        modifiers: Modifiers::NONE,
    }]);
    let mut t = time_frames(&mut h, 120, |_, i| {
        let a = i as f32 * 0.05;
        vec![Event::PointerMoved(
            c + Vec2::new(a.sin() * 120.0, a.cos() * 60.0),
        )]
    });
    h.step(vec![Event::PointerButton {
        pos: c,
        button: PointerButton::Secondary,
        pressed: false,
        modifiers: Modifiers::NONE,
    }]);
    report("panning the sliced plate", &mut t);
    // Doing nothing: the cost of a frame that changes nothing.
    let mut t = time_frames(&mut h, 120, |_, _| Vec::new());
    report("idle, Preview", &mut t);
}

/// The probe for every plate drawn at once: turning the view over 1, 2
/// and 4 big plates, all in view, after their supports are drawn.
#[test]
#[ignore = "probe: frame times, run alone with --ignored --nocapture"]
fn frame_times_with_several_plates() {
    let mut h = big_plate();
    let ctx = h.ctx.clone();
    for n in 1..=4 {
        if n > 1 {
            // Another plate like the first.
            crate::plates::add(&mut h.app);
            for _ in 0..24 {
                h.add_mesh(rs_mesh::shapes::sphere(7.0, 96));
            }
            h.settle();
            crate::panels::arrange_plate(&mut h.app);
            h.settle();
            let ids: Vec<u64> = h.app.scene.objects.iter().map(|o| o.id).collect();
            crate::supports::start_auto(&mut h.app, &ctx, &ids);
            h.settle();
            crate::all_plates::activate(&mut h.app, 0);
        }
        if n == 3 {
            continue;
        }
        crate::all_plates::fit_all(&mut h.app);
        h.settle();
        while crate::all_plates::looks_pending(&h.app) {
            std::thread::sleep(Duration::from_millis(5));
            h.step(Vec::new());
        }
        let view = h.app.view_rect.expect("3-D view");
        let c = view.center();
        h.step(vec![Event::PointerMoved(c)]);
        h.step(vec![Event::PointerButton {
            pos: c,
            button: PointerButton::Primary,
            pressed: true,
            modifiers: Modifiers::NONE,
        }]);
        let mut t = time_frames(&mut h, 120, |_, i| {
            let a = i as f32 * 0.05;
            vec![Event::PointerMoved(
                c + Vec2::new(a.cos() * 80.0, a.sin() * 40.0),
            )]
        });
        h.step(vec![Event::PointerButton {
            pos: c,
            button: PointerButton::Primary,
            pressed: false,
            modifiers: Modifiers::NONE,
        }]);
        // Every frame drawn by the graphics card before the clock stops.
        let _ = h.picture("plates");
        report(&format!("turning the view over {n} plate(s)"), &mut t);
    }
}
