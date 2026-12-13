//! Live camera section of the printer screen.
//!
//! The feed only runs while the printer screen is drawn and the user has
//! switched the camera on. The owner calls [`CameraView::ui`] while the
//! screen is shown and [`CameraView::poll`] every frame; `poll` stops the
//! feed once `ui` has not been called for [`HIDDEN_AFTER`]. Stopping a
//! feed waits for the printer to acknowledge (seconds when it is slow), so
//! feeds are always dropped on a helper thread, never on the UI thread.

use crate::i18n::tr;
use std::collections::VecDeque;
use std::net::IpAddr;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::{Duration, Instant};

use eframe::egui;
use rs_camera::{CameraFeed, CameraOptions, FeedState, FeedStatus};

use crate::icons::Icon;
use crate::theme;
use crate::ui_kit::{Button, Text};

/// Scale frames down to this width in the decoder; plenty for a side panel
/// and keeps the colour conversion and texture upload cheap.
const MAX_WIDTH: u32 = 960;
/// The screen counts as left when `ui` was not called for this long.
const HIDDEN_AFTER: Duration = Duration::from_secs(1);
/// Frame rate is measured over this much recent history.
const FPS_WINDOW: Duration = Duration::from_secs(2);
/// Tallest the picture may be drawn.
const MAX_PICTURE_HEIGHT: f32 = 720.0;
/// How long app exit waits for the camera to be switched off.
const EXIT_WAIT: Duration = Duration::from_secs(3);

/// Decoded frame rate, measured from the feed's frame indices so frames
/// replaced in the mailbox before the UI took them still count.
#[derive(Debug, Default)]
pub struct FpsMeter {
    samples: VecDeque<(Instant, u64)>,
}

impl FpsMeter {
    pub fn push(&mut self, at: Instant, index: u64) {
        if self.samples.back().is_some_and(|&(_, i)| index < i) {
            // A new stream started counting again.
            self.samples.clear();
        }
        self.samples.push_back((at, index));
        while self.samples.len() > 2
            && self
                .samples
                .front()
                .is_some_and(|&(t, _)| at.saturating_duration_since(t) > FPS_WINDOW)
        {
            self.samples.pop_front();
        }
    }

    /// Frames per second over the window, once there is enough history.
    pub fn fps(&self) -> Option<f64> {
        let (&(t0, i0), &(t1, i1)) = (self.samples.front()?, self.samples.back()?);
        let secs = t1.saturating_duration_since(t0).as_secs_f64();
        (secs >= 0.25 && i1 > i0).then(|| (i1 - i0) as f64 / secs)
    }

    pub fn clear(&mut self) {
        self.samples.clear();
    }
}

/// Largest size with the picture's aspect ratio that fits `max_w` x `max_h`.
pub fn fit_size(width: u32, height: u32, max_w: f32, max_h: f32) -> egui::Vec2 {
    if width == 0 || height == 0 || max_w <= 0.0 || max_h <= 0.0 {
        return egui::Vec2::ZERO;
    }
    let (w, h) = (width as f32, height as f32);
    let scale = (max_w / w).min(max_h / h);
    egui::vec2(w * scale, h * scale)
}

/// Has the camera section stopped being drawn? True once `ui` missed at
/// least one whole pass and was last called more than [`HIDDEN_AFTER`] ago.
/// Requiring both keeps an idle window (no repaints for a while) from
/// counting as a left screen.
pub fn screen_left(last_shown: Option<(Instant, u64)>, now: Instant, pass: u64) -> bool {
    last_shown.is_none_or(|(at, shown_pass)| {
        shown_pass + 1 < pass && now.saturating_duration_since(at) > HIDDEN_AFTER
    })
}

/// One line describing the feed for the user.
pub fn status_text(
    status: &FeedStatus,
    frame_size: Option<(u32, u32)>,
    fps: Option<f64>,
) -> String {
    let mut parts = vec![match &status.state {
        FeedState::Starting => "Connecting".to_string(),
        FeedState::Streaming => "Live".to_string(),
        FeedState::Failed(why) => return crate::i18n::trf("Camera failed: {}", &[&why]),
        FeedState::Stopped => "Stopped".to_string(),
    }];
    if let Some((w, h)) = frame_size.or(status.coded_size) {
        parts.push(format!("{w}x{h}"));
    }
    if let Some(f) = fps {
        parts.push(format!("{f:.1} fps"));
    }
    if status.url.is_some() && !status.camera_turned_on {
        parts.push("shared stream".into());
    }
    parts.join(" · ")
}

/// Drop a feed on a helper thread (dropping waits for the teardown).
fn stop_in_background(feed: CameraFeed) -> Receiver<()> {
    let (tx, rx) = std::sync::mpsc::channel();
    let spawned = std::thread::Builder::new()
        .name("camera-stop".into())
        .spawn(move || {
            drop(feed);
            let _ = tx.send(());
        });
    if let Err(e) = spawned {
        // The feed went down with the closure; nothing else to clean up.
        log::error!("could not start the camera stop thread: {e}");
    }
    rx
}

/// `rgba` (`w` × `h`) turned clockwise by `turns` quarter turns, with its
/// new width and height.
pub fn turn(w: u32, h: u32, rgba: &[u8], turns: u8) -> (u32, u32, Vec<u8>) {
    let (wu, hu) = (w as usize, h as usize);
    let turns = turns % 4;
    if turns == 0 || rgba.len() != wu * hu * 4 {
        return (w, h, rgba.to_vec());
    }
    let (nw, nh) = if turns == 2 { (wu, hu) } else { (hu, wu) };
    let mut out = vec![0; rgba.len()];
    for y in 0..hu {
        for x in 0..wu {
            let (nx, ny) = match turns {
                1 => (hu - 1 - y, x),
                2 => (wu - 1 - x, hu - 1 - y),
                _ => (y, wu - 1 - x),
            };
            let (from, to) = ((y * wu + x) * 4, (ny * nw + nx) * 4);
            out[to..to + 4].copy_from_slice(&rgba[from..from + 4]);
        }
    }
    (nw as u32, nh as u32, out)
}

#[derive(Default)]
pub struct CameraView {
    /// Quarter turns clockwise the picture is shown with (kept in the
    /// preferences by the app).
    pub turns: u8,
    /// The user's Start/Stop toggle.
    wanted: bool,
    /// Stopped while a file is sent to the printer; it starts again after.
    paused_for_send: bool,
    feed: Option<(IpAddr, CameraFeed)>,
    texture: Option<egui::TextureHandle>,
    frame_size: Option<(u32, u32)>,
    fps: FpsMeter,
    /// Why the last feed ended, shown until the next start.
    failure: Option<String>,
    /// When, and in which egui pass, `ui` last drew the section.
    last_shown: Option<(Instant, u64)>,
    /// Signals when the previous feed has finished stopping. A new feed
    /// waits for it, so the old feed switching the camera off cannot cut
    /// off the new one.
    stopping: Option<Receiver<()>>,
    /// A still picture standing in for the stream (tests).
    #[cfg(test)]
    still: Option<(u32, u32)>,
    /// Behave as on a computer without the live camera (tests).
    #[cfg(test)]
    pub pretend_unavailable: bool,
}

/// What the camera section says where the live camera isn't offered.
const NOT_HERE: &str = "The live camera isn't on Windows yet";

impl CameraView {
    /// Whether this computer can show the live camera (not Windows yet:
    /// it has no H.264 decoder here). Without it the camera's buttons are
    /// greyed out and the section says so.
    pub fn available(&self) -> bool {
        #[cfg(test)]
        if self.pretend_unavailable {
            return false;
        }
        rs_camera::available()
    }

    fn start(&mut self, ctx: &egui::Context, ip: IpAddr) {
        let repaint = ctx.clone();
        let opts = CameraOptions {
            max_width: Some(MAX_WIDTH),
            on_update: Some(Arc::new(move || repaint.request_repaint())),
            ..Default::default()
        };
        self.fps.clear();
        self.failure = None;
        match CameraFeed::start(ip, opts) {
            Ok(feed) => self.feed = Some((ip, feed)),
            Err(e) => {
                self.failure = Some(crate::i18n::trf("Could not start the camera: {}", &[&e]));
                self.wanted = false;
            }
        }
    }

    /// Stop the running feed (if any) without blocking the UI.
    fn stop_feed(&mut self) {
        if let Some((_, feed)) = self.feed.take() {
            self.stopping = Some(stop_in_background(feed));
        }
        self.fps.clear();
    }

    /// Is a previous feed still being torn down?
    fn still_stopping(&mut self) -> bool {
        let busy = self
            .stopping
            .as_ref()
            .is_some_and(|rx| matches!(rx.try_recv(), Err(TryRecvError::Empty)));
        if !busy {
            self.stopping = None;
        }
        busy
    }

    /// Pause the camera while `sending` a file to the printer (its video
    /// and the file share the printer's Wi-Fi), and let it start again
    /// once the file has gone. Call every frame.
    pub fn pause_while(&mut self, sending: bool) {
        if sending && self.wanted && !self.paused_for_send {
            self.paused_for_send = true;
            self.stop_feed();
        } else if !sending && self.paused_for_send {
            // `ui` starts it again: the toggle is still on.
            self.paused_for_send = false;
        }
    }

    /// Stop everything; for app exit. Waits briefly so the printer's camera
    /// is usually switched off before the process ends.
    /// What the camera section shows, for agents: `None` while it is off
    /// and has nothing to report.
    pub fn state(&self) -> Option<serde_json::Value> {
        if !self.available() {
            return Some(serde_json::json!({
                "on": false,
                "live": false,
                "available": false,
                "why": NOT_HERE,
            }));
        }
        if !self.wanted && self.failure.is_none() {
            return None;
        }
        let mut v = serde_json::json!({
            "on": self.wanted,
            "live": self.live() && self.frame_size.is_some(),
        });
        if self.paused_for_send {
            v["paused_while_sending"] = serde_json::json!(true);
        }
        if let Some((w, h)) = self.frame_size {
            v["picture"] = serde_json::json!([w, h]);
        }
        if let Some(fps) = self.fps.fps() {
            v["frames_per_s"] = serde_json::json!((fps * 10.0).round() / 10.0);
        }
        if let Some(f) = &self.failure {
            v["stopped_because"] = serde_json::json!(f);
        }
        Some(v)
    }

    pub fn shutdown(&mut self) {
        self.wanted = false;
        let deadline = std::time::Instant::now() + EXIT_WAIT;
        // A feed stopped just before (Stop camera, then quit) is still
        // switching the camera off: wait for it as for the running one.
        let stopping = self.stopping.take();
        let running = self.feed.take().map(|(_, feed)| stop_in_background(feed));
        for rx in stopping.into_iter().chain(running) {
            let left = deadline.saturating_duration_since(std::time::Instant::now());
            let _ = rx.recv_timeout(left);
        }
    }

    /// Call every frame, whether or not the printer screen is shown.
    /// `printer` is the currently selected printer.
    pub fn poll(&mut self, ctx: &egui::Context, printer: Option<IpAddr>) {
        self.stop_if_printer_changed(printer);
        if self.feed.is_none() {
            return;
        }
        if screen_left(self.last_shown, Instant::now(), ctx.cumulative_pass_nr()) {
            // The printer screen was left; the toggle stays as it was.
            self.stop_feed();
        } else {
            // Come back to decide even if no frame arrives to wake the UI.
            ctx.request_repaint_after(HIDDEN_AFTER);
        }
    }

    fn stop_if_printer_changed(&mut self, printer: Option<IpAddr>) {
        if self
            .feed
            .as_ref()
            .is_some_and(|(ip, _)| Some(*ip) != printer)
        {
            // Another printer was chosen: do not carry the camera over.
            self.wanted = false;
            self.stop_feed();
        }
    }

    /// Switch the camera on, as Start camera does (the Now printing view
    /// does so by itself when a print starts).
    pub fn switch_on(&mut self) {
        self.wanted = self.available();
    }

    /// Whether the person (or the Now printing view) wants the camera on.
    pub fn is_on(&self) -> bool {
        self.wanted
    }

    /// The camera section of the printer screen.
    pub fn ui(&mut self, ui: &mut egui::Ui, printer: IpAddr) {
        self.update(ui.ctx(), printer);
        theme::section(ui, "Camera", |ui| {
            // Wrapped: in a narrow panel "Turn picture" goes under.
            ui.horizontal_wrapped(|ui| self.buttons(ui));
            self.picture(ui, egui::vec2(ui.available_width(), MAX_PICTURE_HEIGHT));
        });
        self.after_drawing();
    }

    /// Take the feed's news and start or stop it as wanted. Call it on
    /// every pass that draws the camera, before [`Self::buttons`] and
    /// [`Self::picture`], and [`Self::after_drawing`] after them.
    pub fn update(&mut self, ctx: &egui::Context, printer: IpAddr) {
        self.last_shown = Some((Instant::now(), ctx.cumulative_pass_nr()));
        self.stop_if_printer_changed(Some(printer));

        // Take the feed's news: a new frame, or that it ended.
        let mut ended = None;
        let mut fresh = None;
        if let Some((_, feed)) = &self.feed {
            if let Some(frame) = feed.latest() {
                self.fps.push(frame.decoded, frame.index);
                fresh = Some(turn(frame.width, frame.height, &frame.rgba, self.turns));
            }
            let status = feed.status();
            match &status.state {
                FeedState::Failed(why) => ended = Some(Some(why.clone())),
                FeedState::Stopped => ended = Some(None),
                _ => {}
            }
        }
        if let Some((w, h, rgba)) = fresh {
            self.show_frame(ctx, w, h, &rgba);
        }
        if let Some(why) = ended {
            self.wanted = false;
            self.stop_feed();
            self.failure = why.map(|w| crate::i18n::trf("Camera failed: {}", &[&w]));
        }

        #[cfg(test)]
        if self.still.is_some() {
            // A still stands in for the printer's stream: nothing starts.
            return;
        }
        if self.waiting_for_previous() {
            ctx.request_repaint_after(Duration::from_millis(100));
        } else if self.wanted && self.feed.is_none() && !self.paused_for_send {
            self.start(ctx, printer);
        }
    }

    /// A previous feed is still closing while a new one is wanted.
    fn waiting_for_previous(&mut self) -> bool {
        self.wanted && self.feed.is_none() && self.still_stopping()
    }

    fn show_frame(&mut self, ctx: &egui::Context, w: u32, h: u32, rgba: &[u8]) {
        let image = egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], rgba);
        match &mut self.texture {
            Some(t) => t.set(image, egui::TextureOptions::LINEAR),
            None => {
                self.texture =
                    Some(ctx.load_texture("printer camera", image, egui::TextureOptions::LINEAR));
            }
        }
        self.frame_size = Some((w, h));
    }

    /// Start or Stop camera, then Turn picture.
    pub fn buttons(&mut self, ui: &mut egui::Ui) {
        self.draw_buttons(ui, false);
    }

    /// The same buttons as icons only, named as the worded ones (by
    /// their tips and for agents), for a narrow place.
    pub fn small_buttons(&mut self, ui: &mut egui::Ui) {
        self.draw_buttons(ui, true);
    }

    fn draw_buttons(&mut self, ui: &mut egui::Ui, small: bool) {
        let can = self.available();
        let (label, icon) = if self.wanted {
            ("Stop camera", Icon::Stop)
        } else {
            ("Start camera", Icon::Camera)
        };
        let toggle = if small {
            Button::icon_only(icon)
                .square()
                .enabled(can)
                .show(ui)
                .on_hover_text(tr(label))
                .accessible_name(tr(label))
        } else {
            Button::new(label).icon(icon).enabled(can).show(ui)
        }
        .on_disabled_hover_text(tr(NOT_HERE));
        if toggle.clicked() {
            // Starting happens in `update` on the next pass, once any
            // previous feed has finished stopping.
            self.wanted = !self.wanted;
            if !self.wanted {
                self.stop_feed();
            }
            ui.ctx().request_repaint();
        }
        let tip = tr("Turns the camera picture a quarter turn clockwise");
        let turn = if small {
            Button::icon_only(Icon::Rotate)
                .square()
                .enabled(can)
                .show(ui)
                .on_hover_text(tip)
                .accessible_name(tr("Turn picture"))
        } else {
            Button::new("Turn picture")
                .icon(Icon::Rotate)
                .enabled(can)
                .show(ui)
                .on_hover_text(tip)
        };
        if turn.clicked() {
            self.turns = (self.turns + 1) % 4;
        }
    }

    /// The feed's line ("Live · 1280x720 · 15.0 fps") and its picture, as
    /// large as fits `max`; what the camera is doing while it has none.
    pub fn picture(&mut self, ui: &mut egui::Ui, max: egui::Vec2) {
        if !self.available() {
            ui.label(Text::muted(tr(NOT_HERE)));
            return;
        }
        if let Some(line) = self.status_line() {
            ui.label(Text::muted(line));
        }
        if self.live() {
            if let (Some(tex), Some((w, h))) = (&self.texture, self.frame_size) {
                let size = fit_size(w, h, max.x, max.y);
                ui.image((tex.id(), size));
            } else {
                ui.spinner();
            }
        } else if self.paused_for_send && self.wanted {
            ui.label(Text::muted(tr("Camera paused while sending")));
        } else if self.stopping.is_some() && self.wanted {
            ui.label(Text::muted(tr("Closing the previous stream...")));
        } else if let Some(why) = &self.failure {
            ui.label(Text::error(why));
        }
    }

    /// The picture's texture and size while the camera is live.
    pub fn frame(&self) -> Option<(egui::TextureId, (u32, u32))> {
        if !self.live() {
            return None;
        }
        Some((self.texture.as_ref()?.id(), self.frame_size?))
    }

    /// A feed is running (or, in tests, a still stands in for one).
    fn live(&self) -> bool {
        #[cfg(test)]
        if self.still.is_some() {
            return self.wanted;
        }
        self.feed.is_some()
    }

    /// The feed's state in a line, while it runs; why it stopped after.
    pub fn status_line(&self) -> Option<String> {
        #[cfg(test)]
        if self.still.is_some() && self.wanted {
            let (w, h) = self.frame_size.unwrap_or_default();
            return Some(format!("Live · {w}x{h} · 15.0 fps"));
        }
        let (_, feed) = self.feed.as_ref()?;
        Some(status_text(&feed.status(), self.frame_size, self.fps.fps()))
    }

    /// The camera is off while a file goes to the printer, and comes back
    /// on by itself after.
    pub fn paused_for_send(&self) -> bool {
        self.paused_for_send && self.wanted
    }

    /// Why the last feed ended, until the next start.
    pub fn failure(&self) -> Option<&str> {
        self.failure.as_deref()
    }

    /// Free the picture's memory while the camera is off.
    pub fn after_drawing(&mut self) {
        // A test's still is kept while the camera is off, for when it
        // comes on.
        #[cfg(test)]
        if self.still.is_some() {
            return;
        }
        if !self.live() {
            self.texture = None;
            self.frame_size = None;
        }
    }

    /// Stand in for the printer's stream with one still picture (tests
    /// and their pictures: no printer streams there).
    #[cfg(test)]
    pub fn use_still(&mut self, ctx: &egui::Context, w: u32, h: u32, rgba: Vec<u8>) {
        let (w, h, rgba) = turn(w, h, &rgba, self.turns);
        self.show_frame(ctx, w, h, &rgba);
        self.still = Some((w, h));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pictures_turn_by_quarter_turns() {
        // 2 × 1: a red pixel left of a blue one.
        let (r, b) = ([255, 0, 0, 255], [0, 0, 255, 255]);
        let px = [r, b].concat();
        let (w, h, once) = turn(2, 1, &px, 1);
        assert_eq!((w, h), (1, 2));
        assert_eq!(once, [r, b].concat(), "clockwise: left goes to the top");
        let (_, _, half) = turn(2, 1, &px, 2);
        assert_eq!(half, [b, r].concat());
        let (_, _, back) = turn(2, 1, &px, 3);
        assert_eq!(back, [b, r].concat());
        assert_eq!(turn(2, 1, &px, 4), (2, 1, px));
    }

    #[test]
    fn fps_from_indices() {
        let mut m = FpsMeter::default();
        let t0 = Instant::now();
        assert_eq!(m.fps(), None);
        m.push(t0, 10);
        assert_eq!(m.fps(), None);
        // The UI only saw every third frame; the rate still counts all.
        m.push(t0 + Duration::from_millis(500), 25);
        m.push(t0 + Duration::from_millis(1000), 40);
        let fps = m.fps().unwrap();
        assert!((fps - 30.0).abs() < 1e-9, "{fps}");
    }

    #[test]
    fn fps_window_forgets_old_samples() {
        let mut m = FpsMeter::default();
        let t0 = Instant::now();
        m.push(t0, 1);
        m.push(t0 + Duration::from_secs(1), 2);
        // A long gap: old samples drop out of the window.
        for k in 0..=10u64 {
            m.push(
                t0 + Duration::from_secs(10) + Duration::from_millis(100 * k),
                100 + 2 * k,
            );
        }
        let fps = m.fps().unwrap();
        assert!((fps - 20.0).abs() < 1e-9, "{fps}");
    }

    #[test]
    fn fps_resets_when_indices_restart() {
        let mut m = FpsMeter::default();
        let t0 = Instant::now();
        m.push(t0, 500);
        m.push(t0 + Duration::from_secs(1), 1);
        assert_eq!(m.fps(), None);
    }

    /// On while a file goes: paused, and on again (still wanted) after it.
    /// Off: nothing to pause or bring back.
    #[test]
    fn the_camera_pauses_for_a_send_and_comes_back() {
        let mut v = CameraView {
            wanted: true,
            ..CameraView::default()
        };
        v.pause_while(true);
        assert!(v.paused_for_send);
        assert_eq!(v.state().unwrap()["paused_while_sending"], true);
        v.pause_while(true);
        assert!(v.paused_for_send, "stays paused while the file goes");
        v.pause_while(false);
        assert!(
            !v.paused_for_send && v.wanted,
            "starts again on the next pass"
        );
        assert!(v.state().unwrap().get("paused_while_sending").is_none());

        let mut off = CameraView::default();
        off.pause_while(true);
        off.pause_while(false);
        assert!(!off.paused_for_send && !off.wanted);
        assert!(off.state().is_none());
    }

    #[test]
    fn leaving_the_screen() {
        let t0 = Instant::now();
        let later = t0 + Duration::from_secs(2);
        assert!(screen_left(None, t0, 5));
        // Drawn in the previous pass: still shown, however long ago.
        assert!(!screen_left(Some((t0, 4)), later, 5));
        // Missed passes but recently drawn: not yet.
        assert!(!screen_left(
            Some((t0, 1)),
            t0 + Duration::from_millis(500),
            5
        ));
        // Missed passes for over a second: left.
        assert!(screen_left(Some((t0, 1)), later, 5));
    }

    #[test]
    fn fit_keeps_aspect_and_width() {
        let s = fit_size(1920, 1080, 300.0, 10_000.0);
        assert!((s.x - 300.0).abs() < 1e-3 && (s.y - 168.75).abs() < 1e-3);
        // A tall limit wins over the width.
        let s = fit_size(1000, 1000, 300.0, 100.0);
        assert!((s.x - 100.0).abs() < 1e-3 && (s.y - 100.0).abs() < 1e-3);
        assert_eq!(fit_size(0, 10, 300.0, 300.0), egui::Vec2::ZERO);
        assert_eq!(fit_size(10, 10, 0.0, 300.0), egui::Vec2::ZERO);
    }

    fn status(state: FeedState) -> FeedStatus {
        FeedStatus {
            state,
            url: Some("rtsp://192.0.2.1:554/video".into()),
            camera_turned_on: true,
            transport: None,
            coded_size: Some((1920, 1080)),
            hardware_decoder: None,
            frames_decoded: 0,
            frames_skipped: 0,
            decode_errors: 0,
            rtp_packets: 0,
            lost_packets: 0,
            dropped_pictures: 0,
        }
    }

    #[test]
    fn status_line() {
        let s = status(FeedState::Streaming);
        assert_eq!(
            status_text(&s, Some((960, 540)), Some(15.04)),
            "Live · 960x540 · 15.0 fps"
        );
        assert_eq!(status_text(&s, None, None), "Live · 1920x1080");
        let mut shared = status(FeedState::Starting);
        shared.camera_turned_on = false;
        assert_eq!(
            status_text(&shared, None, None),
            "Connecting · 1920x1080 · shared stream"
        );
        let failed = status(FeedState::Failed("no route".into()));
        assert_eq!(
            status_text(&failed, None, Some(3.0)),
            "Camera failed: no route"
        );
    }
}
