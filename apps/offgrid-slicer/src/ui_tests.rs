//! Whole-app tests without a window: the real `App::ui` runs on an egui
//! context fed with synthetic mouse and keyboard events, and widgets are
//! found by their labels in egui's accessibility tree.

use eframe::egui::{self, Event, Key, Modifiers, PointerButton, Pos2, RawInput, Rect, Vec2};

use crate::app::App;
use crate::ui_kit::tokens::color;
use crate::ui_kit::tokens::space;

pub(crate) const SCREEN: Vec2 = Vec2::new(1440.0, 900.0);

/// How long a test waits for the app before calling it stuck. It catches
/// hangs, not slowness: the whole suite runs at once, so on a busy Mac a
/// normal slice can take minutes.
pub(crate) const HANG_SECS: u64 = 600;

/// The file window an agent answers is one per process, as in the app,
/// and shows a card on every open window. Tests that open one, and tests
/// that check every control on screen, take turns.
static FILE_WINDOW: std::sync::Mutex<()> = std::sync::Mutex::new(());

pub fn file_window_turn() -> std::sync::MutexGuard<'static, ()> {
    FILE_WINDOW.lock().unwrap_or_else(|e| e.into_inner())
}

pub struct Harness {
    pub ctx: egui::Context,
    pub app: App,
    frame: eframe::Frame,
    /// Labelled widgets of the last frame: (label, rect).
    pub widgets: Vec<(String, Rect)>,
    /// Where the last frame's controls were: fields to type in or drag,
    /// sliders and buttons.
    pub controls: Vec<Rect>,
    modifiers: Modifiers,
    /// The keys the window last said were held: as a real window, it
    /// says so only when they change (agent input holds keys of its own).
    sent_modifiers: Option<Modifiers>,
    /// What the last frame painted, for [`Harness::picture`].
    shapes: Vec<egui::epaint::ClippedShape>,
    pixels_per_point: f32,
    /// Window size in points; pictures are taken at `SCREEN`.
    pub screen: egui::Vec2,
    /// A frame since the last [`Harness::close_window`] closed the window.
    closed: bool,
    /// The Mac's light or dark mode, as the window hears it (`None`: the
    /// Mac does not say).
    mac_look: Option<egui::Theme>,
    /// The app pinned the window light or dark. As on a Mac, a pinned
    /// window no longer hears the Mac switch: it keeps reporting what it
    /// heard last.
    window_pinned: bool,
    /// The Mac's mode as the window last heard it.
    heard_look: Option<egui::Theme>,
    /// Text the app put on the clipboard, oldest first.
    pub clipboard: Vec<String>,
    /// The pointer's look the last frame asked for.
    pub cursor: egui::CursorIcon,
}

impl Harness {
    pub fn new() -> Self {
        Self::in_folder(None)
    }

    /// A harness whose settings live in `dir` (`None`: nowhere, as
    /// [`Harness::new`]), as the app's do in its settings folder.
    pub fn in_folder(dir: Option<std::path::PathBuf>) -> Self {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        crate::theme::install(&ctx);
        let mut app = App::bare(
            crate::viewport::headless_viewport(),
            crate::settings_ui::SettingsUi::new(dir),
        );
        // Tests see each frame as it settles: nothing fades (the colour
        // tests turn motion back on to check it).
        app.settings.prefs.reduce_motion = true;
        crate::agent::install(&ctx, &app.agent);
        let mut h = Self {
            ctx,
            app,
            frame: eframe::Frame::_new_kittest(),
            widgets: Vec::new(),
            controls: Vec::new(),
            modifiers: Modifiers::NONE,
            sent_modifiers: None,
            shapes: Vec::new(),
            pixels_per_point: 1.0,
            screen: SCREEN,
            closed: false,
            mac_look: None,
            window_pinned: false,
            heard_look: None,
            clipboard: Vec::new(),
            cursor: egui::CursorIcon::Default,
        };
        h.step(Vec::new());
        h.step(Vec::new());
        h
    }

    /// Set the Mac to dark mode (`true`) or light mode, as System
    /// Settings does, and let the window follow it.
    pub fn mac_dark(&mut self, dark: bool) {
        self.mac_look = Some(if dark {
            egui::Theme::Dark
        } else {
            egui::Theme::Light
        });
        self.settle();
    }

    /// The app pinned the window light or dark, so it no longer hears the
    /// Mac switch.
    pub fn window_pinned(&self) -> bool {
        self.window_pinned
    }

    /// One frame with these input events.
    pub fn step(&mut self, events: Vec<Event>) {
        self.step_with(events, Vec::new());
    }

    /// Ask to close the window, as its close button or Cmd+Q does; whether
    /// the window then closes.
    pub fn close_window(&mut self) -> bool {
        self.closed = false;
        self.step_with(Vec::new(), vec![egui::ViewportEvent::Close]);
        self.closed
    }

    /// A frame since the last [`Harness::close_window`] closed the window
    /// (or let its close go through).
    pub fn window_closes(&self) -> bool {
        self.closed
    }

    fn step_with(&mut self, mut events: Vec<Event>, window: Vec<egui::ViewportEvent>) {
        if self.sent_modifiers != Some(self.modifiers) {
            events.insert(0, Event::ModifiersChanged(self.modifiers));
            self.sent_modifiers = Some(self.modifiers);
        }
        if !self.window_pinned {
            self.heard_look = self.mac_look;
        }
        let mut raw = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, self.screen)),
            events,
            system_theme: self.heard_look,
            ..Default::default()
        };
        let close_asked = window.contains(&egui::ViewportEvent::Close);
        raw.viewports
            .entry(egui::ViewportId::ROOT)
            .or_default()
            .events = window;
        let (app, frame) = (&mut self.app, &mut self.frame);
        let mut out = self.ctx.run_ui(raw, |ui| eframe::App::ui(app, ui, frame));
        let commands = out
            .viewport_output
            .remove(&egui::ViewportId::ROOT)
            .map(|v| v.commands)
            .unwrap_or_default();
        use egui::ViewportCommand as C;
        for c in &commands {
            if let C::SetTheme(t) = c {
                self.window_pinned = *t != egui::SystemTheme::SystemDefault;
            }
        }
        self.closed |=
            commands.contains(&C::Close) || (close_asked && !commands.contains(&C::CancelClose));
        if let Some(vp) = &self.app.viewport {
            vp.apply_ui_textures(&out.textures_delta);
        }
        out.textures_delta.clear();
        for c in &out.platform_output.commands {
            if let egui::OutputCommand::CopyText(t) = c {
                self.clipboard.push(t.clone());
            }
        }
        self.cursor = out.platform_output.cursor_icon;
        self.shapes = std::mem::take(&mut out.shapes);
        self.cursor = out.platform_output.cursor_icon;
        self.pixels_per_point = out.pixels_per_point;
        self.widgets.clear();
        self.controls.clear();
        if let Some(update) = out.platform_output.accesskit_update {
            for (_, node) in &update.nodes {
                use egui::accesskit::Role;
                if let (
                    Role::SpinButton
                    | Role::TextInput
                    | Role::MultilineTextInput
                    | Role::Slider
                    | Role::Button,
                    Some(b),
                ) = (node.role(), node.bounds())
                {
                    self.controls.push(Rect::from_min_max(
                        Pos2::new(b.x0 as f32, b.y0 as f32),
                        Pos2::new(b.x1 as f32, b.y1 as f32),
                    ));
                }
                let (Some(label), Some(b)) = (node.label().or(node.value()), node.bounds()) else {
                    continue;
                };
                let r = Rect::from_min_max(
                    Pos2::new(b.x0 as f32, b.y0 as f32),
                    Pos2::new(b.x1 as f32, b.y1 as f32),
                );
                self.widgets.push((label.to_string(), r));
            }
        }
    }

    /// The last frame as the window shows it (RGBA rows, `SCREEN` size),
    /// also saved as `<name>.png` in the `RS_UI_PICTURES` folder when that
    /// is set. `None` without a GPU.
    pub fn picture(&self, name: &str) -> Option<Vec<[u8; 4]>> {
        let vp = self.app.viewport.as_ref()?;
        let (w, h) = (SCREEN.x as usize, SCREEN.y as usize);
        // Read-back rows must be a multiple of 64 pixels wide.
        let padded = w.div_ceil(64) * 64;
        let all = vp.paint_ui(
            &self.ctx,
            self.shapes.clone(),
            self.pixels_per_point,
            [padded as u32, h as u32],
        );
        let px: Vec<[u8; 4]> = all
            .chunks_exact(padded)
            .flat_map(|row| row[..w].iter().copied())
            .collect();
        if let Ok(dir) = std::env::var("RS_UI_PICTURES") {
            let rgba: Vec<u8> = px.iter().flatten().copied().collect();
            let png = rs_camera::png::encode_rgba(w as u32, h as u32, &rgba);
            std::fs::write(std::path::Path::new(&dir).join(format!("{name}.png")), png).unwrap();
        }
        Some(px)
    }

    /// A picture of what `draw` paints in a frame of its own, in place
    /// of the app (two frames, so fonts it sets are in use), or `None`
    /// without a GPU.
    pub fn picture_of(
        &mut self,
        name: &str,
        mut draw: impl FnMut(&mut egui::Ui),
    ) -> Option<Vec<[u8; 4]>> {
        for _ in 0..2 {
            let raw = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, SCREEN)),
                ..Default::default()
            };
            let mut out = self.ctx.run_ui(raw, &mut draw);
            if let Some(vp) = self.app.viewport.as_ref() {
                vp.apply_ui_textures(&out.textures_delta);
            }
            out.textures_delta.clear();
            self.shapes = out.shapes;
        }
        self.picture(name)
    }

    /// Every piece of text the last frame painted, labels or not (such as
    /// the readings drawn over the 3-D view): its words, where they stand
    /// and the clip they were painted in (what lies outside the clip is
    /// cut off).
    pub fn texts(&self) -> Vec<(String, Rect, Rect)> {
        self.galleys()
            .into_iter()
            .map(|(pos, g, clip)| (g.text().to_owned(), g.rect.translate(pos.to_vec2()), clip))
            .collect()
    }

    /// Every block of words the last frame drew: where its galley sits,
    /// the galley, and the clip it was drawn in.
    pub fn galleys(&self) -> Vec<(Pos2, std::sync::Arc<egui::Galley>, Rect)> {
        fn walk(
            shape: &egui::Shape,
            clip: Rect,
            out: &mut Vec<(Pos2, std::sync::Arc<egui::Galley>, Rect)>,
        ) {
            match shape {
                egui::Shape::Text(t) => out.push((t.pos, t.galley.clone(), clip)),
                egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, clip, out)),
                _ => {}
            }
        }
        let mut out = Vec::new();
        for c in &self.shapes {
            walk(&c.shape, c.clip_rect, &mut out);
        }
        out
    }

    /// Words the last frame drew in a monospace font, fields, buttons and
    /// readings over the 3-D view included: the app sets every word and
    /// number in Archivo, so there should be none.
    pub fn monospace_texts(&self) -> Vec<String> {
        self.galleys()
            .into_iter()
            .filter(|(_, g, _)| {
                g.job
                    .sections
                    .iter()
                    .any(|s| s.format.font_id.family == egui::FontFamily::Monospace)
            })
            .map(|(_, g, _)| g.text().to_owned())
            .collect()
    }

    /// The named pictures the last frame painted (textures the app
    /// loaded, such as `printer_photo_esat4u`), each with where.
    pub fn painted_textures(&self) -> Vec<(String, Rect)> {
        let tex = self.ctx.tex_manager();
        let tex = tex.read();
        self.shapes
            .iter()
            .filter_map(|c| match &c.shape {
                egui::Shape::Rect(r) => {
                    let b = r.brush.as_ref()?;
                    let meta = tex.meta(b.fill_texture_id)?;
                    Some((meta.name.clone(), r.rect))
                }
                _ => None,
            })
            .collect()
    }

    /// The filled rectangles the last frame painted, with their fill.
    pub fn filled_rects(&self) -> Vec<(Rect, egui::Color32)> {
        self.shapes
            .iter()
            .filter_map(|c| match &c.shape {
                egui::Shape::Rect(r) if r.fill.a() > 0 => Some((r.rect, r.fill)),
                _ => None,
            })
            .collect()
    }

    /// The filled rectangles with rounded corners the last frame painted
    /// (boxes, cards, buttons), each with the clip it was drawn in.
    pub fn rounded_rects(&self) -> Vec<(Rect, Rect)> {
        fn walk(shape: &egui::Shape, clip: Rect, out: &mut Vec<(Rect, Rect)>) {
            match shape {
                egui::Shape::Rect(r) if r.fill.a() > 0 && r.corner_radius.nw > 0 => {
                    out.push((r.rect, clip));
                }
                egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, clip, out)),
                _ => {}
            }
        }
        let mut out = Vec::new();
        for c in &self.shapes {
            walk(&c.shape, c.clip_rect, &mut out);
        }
        out
    }

    /// How many pixels of the last frame have this colour (±6 per channel).
    pub fn count_color(&self, px: &[[u8; 4]], c: egui::Color32) -> usize {
        px.iter()
            .filter(|p| (0..3).all(|i| p[i].abs_diff([c.r(), c.g(), c.b()][i]) <= 6))
            .count()
    }

    /// Run frames until background jobs are done.
    pub fn settle(&mut self) {
        let t0 = std::time::Instant::now();
        loop {
            self.step(Vec::new());
            // Also the check for supports through the model, which runs
            // a moment after the supports change and may add to the panel.
            if crate::agent::tools::running(&self.app).is_empty()
                && !crate::updates::checking(&self.app)
                && !crate::support_filters::pending(&self.app)
            {
                self.step(Vec::new());
                return;
            }
            assert!(
                t0.elapsed().as_secs() < HANG_SECS,
                "jobs still running: {:?}",
                crate::agent::tools::running(&self.app)
            );
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    pub fn find(&self, label: &str) -> Option<Rect> {
        self.widgets
            .iter()
            .find(|(l, _)| l == label)
            .map(|(_, r)| *r)
    }

    /// The widget labelled `label` closest to the one labelled `anchor`.
    pub fn find_near(&self, label: &str, anchor: &str) -> Option<Rect> {
        let a = self.find(anchor)?.center();
        self.widgets
            .iter()
            .filter(|(l, _)| l == label)
            .map(|(_, r)| *r)
            .min_by(|p, q| p.center().distance(a).total_cmp(&q.center().distance(a)))
    }

    pub fn click_near(&mut self, label: &str, anchor: &str) {
        self.reveal(anchor);
        let r = self
            .find_near(label, anchor)
            .unwrap_or_else(|| panic!("no {label:?} near {anchor:?}; have {:?}", self.labels()));
        self.click_at(r.center());
    }

    /// Where a world point appears in the 3-D view.
    pub fn project(&self, p: rs_mesh::Vec3) -> Pos2 {
        let rect = self.app.view_rect.expect("3-D view drawn");
        let vp = self.app.viewport.as_ref().expect("viewport");
        let aspect = f64::from(rect.width()) / f64::from(rect.height());
        let m = vp.camera.view_proj(aspect);
        let c = [0, 1, 3].map(|r| m.0[r][0] * p.x + m.0[r][1] * p.y + m.0[r][2] * p.z + m.0[r][3]);
        let (x, y) = (c[0] / c[2], c[1] / c[2]);
        Pos2::new(
            rect.left() + ((x + 1.0) / 2.0) as f32 * rect.width(),
            rect.top() + ((1.0 - y) / 2.0) as f32 * rect.height(),
        )
    }

    pub fn has(&self, label: &str) -> bool {
        self.find(label).is_some()
    }

    /// Labels on screen, for failure messages.
    pub fn labels(&self) -> Vec<&str> {
        self.widgets.iter().map(|(l, _)| l.as_str()).collect()
    }

    pub fn click_at(&mut self, pos: Pos2) {
        let m = self.modifiers;
        self.step(vec![Event::PointerMoved(pos)]);
        self.step(vec![Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed: true,
            modifiers: m,
        }]);
        self.step(vec![Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed: false,
            modifiers: m,
        }]);
        self.step(Vec::new());
    }

    /// Scroll the panel under `label` until the widget is on screen.
    pub fn reveal(&mut self, label: &str) {
        for _ in 0..60 {
            let Some(r) = self.find(label) else { return };
            let on_back = self
                .ctx
                .layer_id_at(r.center())
                .is_none_or(|l| l.order == egui::Order::Background);
            // The side panel (no window over it) scrolls under the printer
            // chip, the steps and (on Prepare) the settings search, down
            // to the footer.
            let header = [
                "Printer and resin details",
                "1  Prepare",
                "2  Preview",
                crate::settings_search::BOX_NAME,
                "Clear search",
            ]
            .map(crate::i18n::tr);
            let search_bottom = self
                .find(crate::i18n::tr(crate::settings_search::BOX_NAME))
                .map(|b| b.bottom());
            let in_title_bar = r.top() >= 0.0 && r.bottom() <= crate::app::TITLE_BAR_HEIGHT;
            let panel = self.app.tour.steps_rect.filter(|s| {
                on_back && !in_title_bar && !header.contains(&label) && r.left() >= s.left() - 2.0
            });
            // The status bar starts under the 3-D view's panel and the
            // gap round it.
            let inset = if self.app.hide_panels {
                0.0
            } else {
                f32::from(space::VIEW_INSET)
            };
            let footer = self
                .app
                .view_rect
                .map_or(SCREEN.y - 48.0, |v| v.bottom() + inset);
            // The status bar's own controls are in sight under the view.
            let in_status_bar = r.top() >= footer && r.bottom() <= SCREEN.y;
            let (above, below) = match panel {
                Some(s) => (
                    r.top() < search_bottom.map_or(s.bottom(), |b| b.max(s.bottom())),
                    r.bottom() > footer,
                ),
                // Windows scroll like the panel; the bars stay put.
                None => (
                    false,
                    r.bottom() > footer && r.top() >= 60.0 && !in_status_bar,
                ),
            };
            if !above && !below {
                // Let smooth scrolling come to rest before clicking; then
                // it is there, unless something above it (a background
                // result) has moved it meanwhile.
                for _ in 0..40 {
                    self.step(Vec::new());
                }
                if self.find(label) == Some(r) {
                    return;
                }
                continue;
            }
            // Far off, in long steps (the Prepare panel with every
            // section open is long); near, in short ones.
            let far = match panel {
                Some(s) if above => s.bottom() - r.top(),
                _ => r.bottom() - footer,
            };
            let step = far.clamp(60.0, 400.0);
            let dy = if below { -step } else { step };
            let at = Pos2::new(r.center().x, SCREEN.y / 2.0);
            self.step(vec![
                Event::PointerMoved(at),
                Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: Vec2::new(0.0, dy),
                    phase: egui::TouchPhase::Move,
                    source: egui::MouseWheelSource::Unknown,
                    modifiers: Modifiers::NONE,
                },
            ]);
            self.step(Vec::new());
        }
        panic!(
            "could not scroll {label:?} into view: at {:?}, steps at {:?}, view {:?}",
            self.find(label),
            self.app.tour.steps_rect,
            self.app.view_rect
        );
    }

    /// Open the menu `name` (File, Edit, View, Help) from the "Resin
    /// Slicer" menu, as a person would; other names are clicked as they are.
    pub fn menu(&mut self, name: &str) {
        if crate::app::opened_by(name) == Some("OffGrid Slicer") && !self.has(name) {
            self.click("OffGrid Slicer");
        }
        self.click(name);
    }

    /// Click the widget labelled `label`.
    pub fn click(&mut self, label: &str) {
        self.reveal(label);
        let r = self
            .find(label)
            .unwrap_or_else(|| panic!("no {label:?} on screen; have {:?}", self.labels()));
        self.click_at(r.center());
    }

    /// Hold `modifiers` down (Shift, Option…) for the frames that follow,
    /// as a person keeps a key down through a drag; `Modifiers::NONE` lets go.
    pub fn hold(&mut self, modifiers: Modifiers) {
        self.modifiers = modifiers;
    }

    pub fn key(&mut self, modifiers: Modifiers, key: Key) {
        self.modifiers = modifiers;
        self.step(vec![Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        }]);
        self.step(vec![Event::Key {
            key,
            physical_key: None,
            pressed: false,
            repeat: false,
            modifiers,
        }]);
        self.modifiers = Modifiers::NONE;
        self.step(Vec::new());
        // A person's next key comes later than typing would (`typing`):
        // a letter is a shortcut of its own, and a P has started.
        let letter = key.name().len() == 1 && key.name().as_bytes()[0].is_ascii_alphabetic();
        if letter && !modifiers.command && !modifiers.ctrl && !modifiers.alt {
            let frames = (crate::typing::BURST_S * 60.0).ceil() as usize + 2;
            for _ in 0..frames {
                self.step(Vec::new());
            }
        }
    }

    /// Letters pressed one after another as fast as typing, with their
    /// text, as a person types a word with no field to type into.
    pub fn type_word(&mut self, word: &str) {
        for c in word.chars() {
            let key = Key::from_name(&c.to_ascii_uppercase().to_string()).expect("a letter");
            self.step(vec![
                Event::Key {
                    key,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: Modifiers::NONE,
                },
                Event::Text(c.to_string()),
            ]);
            self.step(vec![Event::Key {
                key,
                physical_key: None,
                pressed: false,
                repeat: false,
                modifiers: Modifiers::NONE,
            }]);
        }
    }

    pub fn type_text(&mut self, text: &str) {
        self.step(vec![Event::Text(text.into())]);
    }

    /// Ask the app as an agent does, running frames until it answers.
    pub fn agent(&mut self, method: &str, params: serde_json::Value) -> crate::agent::Reply {
        let rx = crate::agent::Agent::submit(&self.app.agent.shared, method, params);
        let t0 = std::time::Instant::now();
        loop {
            self.step(Vec::new());
            if let Ok(r) = rx.try_recv() {
                return r;
            }
            assert!(t0.elapsed().as_secs() < HANG_SECS, "no answer to {method}");
            if !crate::agent::tools::running(&self.app).is_empty() {
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        }
    }

    /// `agent`, which must succeed.
    pub fn agent_ok(&mut self, method: &str, params: serde_json::Value) -> serde_json::Value {
        self.agent(method, params)
            .unwrap_or_else(|e| panic!("{method} failed: {e}"))
    }

    /// Put a model on the plate and select it.
    pub fn add_block(&mut self, size: [f64; 3]) -> u64 {
        let mesh = rs_mesh::cuboid(
            rs_mesh::Vec3::ZERO,
            rs_mesh::Vec3::new(size[0], size[1], size[2]),
        );
        self.add_mesh(mesh)
    }

    /// A T: a 30 × 10 mm slab on a 6 mm column, with overhangs to support.
    pub fn add_tee(&mut self) -> u64 {
        let v = rs_mesh::Vec3::new;
        let a = rs_mesh::cuboid(v(-3.0, -3.0, 0.0), v(3.0, 3.0, 10.0));
        let b = rs_mesh::cuboid(v(-15.0, -5.0, 10.0), v(15.0, 5.0, 13.0));
        let n = a.positions.len() as u32;
        let mut pos = a.positions;
        pos.extend(b.positions);
        let mut tri = a.triangles;
        tri.extend(b.triangles.iter().map(|t| t.map(|i| i + n)));
        self.add_mesh(rs_mesh::Mesh::new(pos, tri))
    }

    /// Put a mesh on the plate and select it.
    /// Wait for the suction-cup check of the current scene (it starts once
    /// the scene has been still for a moment).
    pub fn check_cups(&mut self) -> usize {
        let t0 = std::time::Instant::now();
        while !crate::model_ops::cups_checked(&self.app) {
            assert!(
                t0.elapsed().as_secs() < crate::ui_tests::HANG_SECS,
                "suction check never finished"
            );
            std::thread::sleep(std::time::Duration::from_millis(20));
            self.step(Vec::new());
        }
        crate::model_ops::current_cups(&self.app).len()
    }

    /// The camera at the starting angle, close on the models, at once
    /// (Home glides, and frames the whole plate).
    pub fn look_at_models(&mut self) {
        if let Some(vp) = &mut self.app.viewport {
            let start = crate::viewport::Camera::default();
            vp.camera.set_view(start.yaw, start.pitch);
        }
        self.app.fit_view();
    }

    pub fn add_mesh(&mut self, mesh: rs_mesh::Mesh) -> u64 {
        let id = self.app.add_mesh("block", mesh, None);
        self.app.clear_selection();
        self.app.click_select(id, false);
        self.step(Vec::new());
        id
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{Screen, Tool};

    fn supports_json(h: &Harness) -> String {
        serde_json::to_string(&h.app.scene.supports).unwrap()
    }

    /// Click in the plate strip (it sits at the bottom of the 3-D view,
    /// where `click` would try to scroll).
    fn plate_button(h: &mut Harness, label: &str) {
        let r = h
            .find(label)
            .unwrap_or_else(|| panic!("no {label:?}; have {:?}", h.labels()));
        h.click_at(r.center());
    }

    fn models_on(h: &Harness) -> Vec<String> {
        h.app
            .scene
            .objects
            .iter()
            .filter(|o| o.kind == rs_scene::ObjectKind::Model)
            .map(|o| o.name.clone())
            .collect()
    }

    /// "+" in the plate strip makes an empty plate; each plate keeps its
    /// own models, ids stay unique, and Cmd+Z takes the new plate away.
    #[test]
    fn plates_keep_their_own_models() {
        let mut h = Harness::new();
        let a = h.add_block([10.0, 10.0, 5.0]);
        h.app.scene.objects[0].name = "first".into();
        h.step(Vec::new());
        assert!(h.has("Plates") && h.has("1"), "{:?}", h.labels());
        plate_button(&mut h, "New plate");
        assert_eq!((h.app.plates.count(), h.app.plates.current), (2, 1));
        assert!(h.app.scene.objects.is_empty());
        let b = h.add_block([10.0, 10.0, 5.0]);
        assert_ne!(a, b);
        h.picture("plates");
        plate_button(&mut h, "1");
        assert_eq!(h.app.plates.current, 0);
        assert_eq!(models_on(&h), ["first"]);
        plate_button(&mut h, "2");
        assert_eq!(h.app.scene.objects[0].id, b);
        // Undo the block, then the new plate.
        h.key(Modifiers::COMMAND, Key::Z);
        h.key(Modifiers::COMMAND, Key::Z);
        assert_eq!((h.app.plates.count(), h.app.plates.current), (1, 0));
        assert_eq!(models_on(&h), ["first"]);
    }

    /// Arrange sends models that do not fit to new plates (arranged there
    /// too); one too big for the printer stays, with a note.
    #[test]
    fn arrange_overflows_onto_new_plates() {
        let mut h = Harness::new();
        for _ in 0..9 {
            h.add_block([60.0, 50.0, 5.0]);
        }
        crate::panels::arrange_plate(&mut h.app);
        assert!(h.app.plates.count() >= 2, "{:?}", h.app.message);
        assert_eq!(h.app.plates.current, 0);
        let (px, py) = (h.app.printer.size_x_mm / 2.0, h.app.printer.size_y_mm / 2.0);
        let on_plate = |o: &rs_scene::SceneObject| {
            let b = o.world_bounds();
            b.min.x >= -px && b.max.x <= px && b.min.y >= -py && b.max.y <= py
        };
        assert!(h.app.scene.objects.iter().all(on_plate));
        let mut total = h.app.scene.objects.len();
        for (_, p) in h.app.plates.parked() {
            assert!(p.scene.objects.iter().all(on_plate));
            total += p.scene.objects.len();
        }
        assert_eq!(total, 9);
        let msg = h.app.message.clone().unwrap();
        assert!(!msg.1 && msg.0.contains("went to plate"), "{msg:?}");

        let plates = h.app.plates.count();
        h.add_block([400.0, 20.0, 5.0]);
        crate::panels::arrange_plate(&mut h.app);
        assert_eq!(h.app.plates.count(), plates);
        let msg = h.app.message.clone().unwrap();
        assert!(
            msg.1 && msg.0.contains("1 object(s) are too big"),
            "{msg:?}"
        );
        assert_eq!(
            h.app.scene.objects.iter().filter(|o| !on_plate(o)).count(),
            1
        );
    }

    /// "Export all plates" writes one print file per plate with models,
    /// numbered, and comes back to the plate it started on.
    #[test]
    fn every_plate_exports_to_its_own_file() {
        let mut h = Harness::new();
        h.add_block([10.0, 10.0, 2.0]);
        crate::plates::add(&mut h.app);
        h.add_block([10.0, 10.0, 3.0]);
        crate::plates::add(&mut h.app);
        crate::plates::switch(&mut h.app, 0);
        h.click("2  Preview");
        h.settle();
        assert!(h.has("Export all 3 plates…"), "{:?}", h.labels());
        let dir = std::env::temp_dir().join(format!("rs-plates-export-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        crate::plates::export_all(&mut h.app, dir.clone());
        // Up to 30 s: under a full parallel test run 10 s was not always
        // enough.
        for _ in 0..6000 {
            if h.app.plate_export.is_none() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
            h.step(Vec::new());
        }
        assert!(h.app.plate_export.is_none());
        assert_eq!(h.app.plates.current, 0);
        let mut names: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        // The third plate is empty: no file.
        assert_eq!(names, ["block-plate1.goo", "block-plate2.goo"]);
        let msg = h.app.message.clone().unwrap();
        assert!(
            !msg.1 && msg.0.starts_with("Exported 2 plate(s)"),
            "{msg:?}"
        );
        let size = |n: &str| std::fs::metadata(dir.join(n)).unwrap().len();
        assert!(size("block-plate1.goo") > 0 && size("block-plate2.goo") > 0);
        std::fs::remove_dir_all(&dir).ok();
    }

    /// The selection moves to a new plate with its supports; the project
    /// saves every plate and opens them all again.
    #[test]
    fn selection_moves_to_a_new_plate_and_projects_keep_plates() {
        let mut h = Harness::new();
        h.add_block([10.0, 10.0, 5.0]);
        let b = h.add_block([12.0, 12.0, 5.0]);
        h.app.scene.supports.push(rs_scene::ParametricSupport {
            id: "s".into(),
            object_id_tip: Some(crate::supports::obj_key(b)),
            ..Default::default()
        });
        h.app.clear_selection();
        h.app.click_select(b, false);
        assert_eq!(
            crate::plates::move_selection(&mut h.app, crate::plates::Dest::New).map(|m| m.plate),
            Ok(1)
        );
        // The new plate is live, with the model and its support on it.
        assert_eq!(h.app.plates.current, 1);
        assert_eq!(h.app.scene.objects.len(), 1);
        assert_eq!(h.app.scene.objects[0].id, b);
        assert_eq!(h.app.scene.supports.len(), 1);
        assert!(h.app.placements.contains_key(&b));
        let (_, parked) = h.app.plates.parked().next().unwrap();
        assert_eq!(parked.scene.objects.len(), 1);
        assert!(parked.scene.supports.is_empty());

        let dir = std::env::temp_dir().join(format!("rs-plates-ui-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("two.rsproj");
        rs_scene::save_plates(&h.app.all_plates(), &path).unwrap();
        h.app.new_scene();
        assert_eq!(h.app.plates.count(), 1);
        h.app.open_project(&path);
        assert_eq!(h.app.plates.count(), 2);
        assert_eq!(h.app.scene.objects.len(), 1);
        h.step(Vec::new());
        h.step(Vec::new());
        plate_button(&mut h, "2");
        assert_eq!(h.app.scene.objects[0].id, b);
        assert_eq!(h.app.scene.supports.len(), 1);
        std::fs::remove_dir_all(&dir).ok();
    }

    /// Opening a project while there are models on the plates asks where its
    /// models go; each answer puts them there as one undo step with ids of
    /// their own, a kept answer is not asked again, and agents say it.
    #[test]
    fn projects_are_added_to_the_plates_where_asked() {
        use crate::project_import::ProjectInto;
        let dir = std::env::temp_dir().join(format!("rs-add-project-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut h = Harness::new();
        // Asked each time (a new tab is the default answer).
        h.app.settings.prefs.project_into = ProjectInto::Ask;
        let ctx = h.ctx.clone();
        let support = |id: &str, on: u64| rs_scene::ParametricSupport {
            id: id.into(),
            object_id_tip: Some(crate::supports::obj_key(on)),
            ..Default::default()
        };
        // A project of two plates, a block on each, one with a support.
        let a = h.add_block([10.0, 10.0, 10.0]);
        h.app.scene.supports.push(support("rs1", a));
        crate::plates::add(&mut h.app);
        h.add_block([5.0, 5.0, 5.0]);
        let path = dir.join("two.rsproj");
        rs_scene::save_plates(&h.app.all_plates(), &path).unwrap();
        let stl = dir.join("cube.stl");
        let cube = rs_mesh::cuboid(rs_mesh::Vec3::ZERO, rs_mesh::Vec3::new(4.0, 4.0, 4.0));
        rs_mesh::io::stl::write_stl_binary(&cube, &mut std::fs::File::create(&stl).unwrap())
            .unwrap();

        // Ours: a tee, whose support has the same id as the project's.
        h.app.new_scene();
        let mine = h.add_tee();
        h.app.scene.supports.push(support("rs1", mine));
        h.step(Vec::new());
        let ids = |h: &Harness| -> Vec<u64> {
            let mut v: Vec<u64> = h.app.scene.objects.iter().map(|o| o.id).collect();
            v.extend(
                h.app
                    .plates
                    .parked()
                    .flat_map(|(_, p)| p.scene.objects.iter().map(|o| o.id)),
            );
            v
        };

        // Onto the plates here: its first plate onto ours, a new one for
        // its second.
        h.app.open_paths(&ctx, vec![path.clone()]);
        assert!(
            h.app.project_import.asking,
            "{:?} {}",
            h.app.message,
            h.app.scene.objects.len()
        );
        h.step(Vec::new());
        h.step(Vec::new());
        assert!(h.has("Add a project"), "{:?}", h.labels());
        h.click("Onto the plates here");
        h.step(Vec::new());
        assert!(!h.has("Add a project"));
        assert_eq!(h.app.plates.count(), 2);
        assert_eq!(h.app.scene.objects.len(), 2, "{:?}", h.app.message);
        let all = ids(&h);
        assert_eq!(all.len(), 3);
        assert_eq!(
            all.iter().collect::<std::collections::BTreeSet<_>>().len(),
            3
        );
        let added = h
            .app
            .scene
            .objects
            .iter()
            .find(|o| o.id != mine)
            .unwrap()
            .id;
        let s = &h.app.scene.supports;
        assert_eq!(s.len(), 2);
        assert_ne!(s[0].id, s[1].id, "support ids stay apart");
        assert!(
            s.iter()
                .any(|s| s.object_id_tip == Some(crate::supports::obj_key(added)))
        );
        assert!(h.app.placements.contains_key(&added));
        let msg = h.app.message.clone().unwrap().0;
        assert!(msg.contains("2 model(s) from two.rsproj"), "{msg}");
        // One undo step takes it all back.
        h.app.undo();
        assert_eq!((h.app.plates.count(), ids(&h)), (1, vec![mine]));

        // Onto new plates, remembered: not asked the next time.
        h.app.open_paths(&ctx, vec![path.clone()]);
        h.step(Vec::new());
        h.click("Remember my choice (Settings changes it)");
        h.click("Onto new plates");
        h.step(Vec::new());
        assert_eq!(h.app.plates.count(), 3);
        assert_eq!(h.app.plates.current, 0);
        assert_eq!(h.app.scene.objects.len(), 1);
        assert_eq!(h.app.settings.prefs.project_into, ProjectInto::NewPlates);
        h.app.open_paths(&ctx, vec![path.clone()]);
        h.step(Vec::new());
        assert!(!h.has("Add a project"));
        assert_eq!(h.app.plates.count(), 5);
        assert_eq!(ids(&h).len(), 5);

        // Cancelled: the project stays out, a model opened with it loads.
        h.app.settings.prefs.project_into = ProjectInto::Ask;
        h.app.open_paths(&ctx, vec![path.clone(), stl.clone()]);
        h.step(Vec::new());
        assert!(h.has("Add a project"));
        h.click("Cancel");
        h.settle();
        assert_eq!(h.app.plates.count(), 5);
        assert_eq!(h.app.scene.objects.len(), 2, "the cube came in");

        // Agents say where it goes, or are told to.
        let e = h
            .agent("open_files", serde_json::json!({"paths": [path]}))
            .unwrap_err();
        assert!(e.contains("projects"), "{e}");
        h.agent_ok(
            "open_files",
            serde_json::json!({"paths": [path], "projects": "replace"}),
        );
        assert_eq!(h.app.plates.count(), 2);
        assert_eq!(h.app.scene.objects.len(), 1);
        std::fs::remove_dir_all(&dir).ok();
    }

    /// A reopened project keeps its drain holes on their model (they move
    /// with it), each model's own raft and the raft settings.
    #[test]
    fn projects_bring_back_holes_and_rafts() {
        let mut h = Harness::new();
        let a = h.add_block([20.0, 20.0, 10.0]);
        let b = h.add_block([10.0, 10.0, 10.0]);
        let v = rs_mesh::Vec3::new;
        let world = h.app.scene.object(a).unwrap().world_bounds();
        let c = world.center();
        let hole_mesh = rs_mesh::cuboid(v(c.x - 1.0, c.y - 1.0, 0.0), v(c.x + 1.0, c.y + 1.0, 3.0));
        let hole = crate::model_ops::attach_hole(&mut h.app, a, "Hole", &hole_mesh).unwrap();
        h.app.supports.raft.size = 3.5;
        let mut own = h.app.supports.raft.clone();
        own.size = 1.25;
        h.app.scene.rafts.insert(b, own.clone());
        h.app.changed();
        h.step(Vec::new());

        let dir = std::env::temp_dir().join(format!("rs-holes-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("holes.rsproj");
        h.agent_ok("save_project", serde_json::json!({"path": path}));
        h.app.new_scene();
        h.app.supports.raft.size = 9.0;
        assert!(h.app.scene.attached.is_empty());
        h.app.open_project(&path);
        h.step(Vec::new());
        assert_eq!(h.app.scene.attached.get(&hole), Some(&a));
        assert!(
            !h.app.placements.contains_key(&hole),
            "holes have no place of their own"
        );
        assert_eq!(h.app.scene.rafts.get(&b), Some(&own));
        assert_eq!(h.app.supports.raft.size, 3.5);
        assert!(
            h.app.scene.raft.is_none(),
            "the live raft settings are the app's"
        );
        // The hole is where it was, and follows its model.
        let at = |h: &Harness| h.app.scene.object(hole).unwrap().world_bounds().center();
        assert!((at(&h) - v(c.x, c.y, 1.5)).length() < 1e-6, "{:?}", at(&h));
        let pos = h.app.placements[&a].pos;
        h.agent_ok(
            "set_model_placement",
            serde_json::json!({"id": a, "position": [pos[0] + 7.0, pos[1], pos[2]]}),
        );
        assert!(
            (at(&h) - v(c.x + 7.0, c.y, 1.5)).length() < 1e-6,
            "{:?}",
            at(&h)
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    /// With "Lift imported models" on (Settings menu), a new model starts
    /// at the supports lift height; off, it sits on the plate.
    #[test]
    fn imported_models_can_start_lifted_for_supports() {
        let mut h = Harness::new();
        h.add_block([10.0, 10.0, 5.0]);
        assert!(h.app.scene.objects[0].world_bounds().min.z.abs() < 1e-6);
        h.click("Settings");
        h.click("Opening files");
        h.click(&format!(
            "Lift imported models {:.1} mm for supports",
            h.app.orient.lift_mm
        ));
        assert!(h.app.settings.prefs.lift_on_import);
        let b = h.add_block([10.0, 10.0, 5.0]);
        let z = h.app.scene.object(b).unwrap().world_bounds().min.z;
        assert!((z - h.app.orient.lift_mm).abs() < 1e-6, "{z}");
    }

    /// The model library lists the folder's models with thumbnails and
    /// sizes; clicking one adds it to the plate.
    #[test]
    fn library_lists_models_and_adds_one_on_click() {
        let dir = std::env::temp_dir().join(format!("rs-library-ui-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("set")).unwrap();
        let v = rs_mesh::Vec3::new;
        let write = |name: &str, size: [f64; 3]| {
            let m = rs_mesh::cuboid(v(0.0, 0.0, 0.0), v(size[0], size[1], size[2]));
            std::fs::write(
                dir.join(name),
                rs_mesh::io::stl::stl_binary_bytes(&m).unwrap(),
            )
            .unwrap();
        };
        write("gear.stl", [20.0, 20.0, 5.0]);
        write("set/tower.stl", [8.0, 8.0, 40.0]);
        let mut h = Harness::new();
        h.app.settings.prefs.library_dir = Some(dir.clone());
        h.menu("File");
        h.click("Model library…");
        for _ in 0..400 {
            if !crate::library::busy(&h.app) && h.has("gear") {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
            h.step(Vec::new());
        }
        assert!(h.has("gear") && h.has("tower"), "{:?}", h.labels());
        assert!(h.has("8 × 8 × 40 mm"));
        assert!(h.has("2 of 2 model(s)"));
        h.settle();
        h.picture("library");
        // The thumbnail sits just above the name.
        let name = h.find("gear").unwrap();
        h.click_at(name.center_top() - egui::vec2(0.0, 30.0));
        for _ in 0..400 {
            if h.app.import_job.is_none() && !h.app.scene.objects.is_empty() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
            h.step(Vec::new());
        }
        assert_eq!(h.app.scene.objects.len(), 1);
        assert_eq!(h.app.scene.objects[0].name, "gear");
        std::fs::remove_dir_all(&dir).ok();
    }

    /// Help > Guided tour steps through the cards (each opening its step of
    /// the work), Back goes back, and Done remembers the tour was seen.
    #[test]
    fn guided_tour_walks_through_the_steps() {
        let mut h = Harness::new();
        h.add_block([10.0, 10.0, 5.0]);
        assert!(!h.app.settings.prefs.tour_seen);
        h.menu("Help");
        h.click("Guided tour");
        h.settle();
        assert!(h.has("Bring in models"), "{:?}", h.labels());
        // Each card points at a part that is on screen.
        let parts = &h.app.tour;
        for r in [
            parts.import_rect,
            parts.tools_rect,
            parts.chip_rect,
            parts.steps_rect,
        ] {
            assert!(r.is_some_and(|r| r.is_positive()), "{r:?}");
        }
        h.click("Next");
        h.click("Back");
        assert_eq!(h.app.tour.step, Some(0));
        let mut screens = Vec::new();
        for _ in 0..3 {
            h.click("Next");
            screens.push(h.app.screen);
            if h.app.tour.step == Some(2) {
                h.picture("tour");
            }
        }
        assert!(screens.contains(&Screen::Prepare));
        assert!(h.has("Done"));
        h.click("Done");
        assert_eq!(h.app.tour.step, None);
        assert!(h.app.settings.prefs.tour_seen);
        assert!(!h.has("Skip the tour"));
        // By keys: the arrows move between cards, Escape ends the tour.
        // The dimmed window takes clicks meanwhile, and the app's keys wait.
        crate::tour::start(&mut h.app);
        h.settle();
        h.key(egui::Modifiers::NONE, egui::Key::ArrowRight);
        assert_eq!(h.app.tour.step, Some(1));
        h.key(egui::Modifiers::NONE, egui::Key::ArrowLeft);
        assert_eq!(h.app.tour.step, Some(0));
        h.key(egui::Modifiers::NONE, egui::Key::A);
        assert_eq!(h.app.tour.step, Some(0));
        let s = h.agent_ok("get_state", serde_json::json!({}));
        assert_eq!(s["tour"]["card"], 1, "{s}");
        h.key(egui::Modifiers::NONE, egui::Key::Escape);
        assert_eq!(h.app.tour.step, None);
        assert!(!h.has("Skip the tour"));
    }

    /// New models land in free space on the plate, never on top of others,
    /// and a model with no room left goes beside the plate with a note.
    #[test]
    fn new_models_go_beside_the_others() {
        let mut h = Harness::new();
        for _ in 0..6 {
            h.add_block([40.0, 30.0, 10.0]);
        }
        let boxes: Vec<rs_mesh::Aabb> = h
            .app
            .scene
            .objects
            .iter()
            .map(|o| o.mesh.transformed(&o.transform).bounds())
            .collect();
        let (px, py) = (h.app.printer.size_x_mm / 2.0, h.app.printer.size_y_mm / 2.0);
        for (i, a) in boxes.iter().enumerate() {
            assert!(
                a.min.x >= -px && a.max.x <= px && a.min.y >= -py && a.max.y <= py,
                "{a:?}"
            );
            for b in &boxes[i + 1..] {
                let apart = a.max.x + 2.9 < b.min.x
                    || b.max.x + 2.9 < a.min.x
                    || a.max.y + 2.9 < b.min.y
                    || b.max.y + 2.9 < a.min.y;
                assert!(apart, "{a:?} overlaps {b:?}");
            }
        }
        assert!(h.app.message.as_ref().is_none_or(|m| !m.1));
        // Far too big to fit beside them.
        h.add_block([200.0, 120.0, 10.0]);
        let big = h.app.scene.objects.last().unwrap();
        let bb = big.mesh.transformed(&big.transform).bounds();
        assert!(boxes.iter().all(|a| bb.min.x > a.max.x), "{bb:?}");
        assert!(
            h.app
                .message
                .as_ref()
                .is_some_and(|m| m.1 && m.0.contains("No room"))
        );
    }

    /// Automatic supports on the selected model, through the Supports tab.
    fn support_tee(h: &mut Harness) {
        h.add_tee();
        h.click("1  Prepare");
        assert_eq!(h.app.screen, Screen::Prepare);
        h.click("Selected model");
        h.settle();
        assert!(
            h.app.scene.supports.len() >= 4,
            "{} supports",
            h.app.scene.supports.len()
        );
    }

    /// Automatic supports under a shelf that hangs over a neighbouring
    /// model lean around it to the plate, or stand on that model and say
    /// so, instead of running through it.
    #[test]
    fn automatic_supports_fit_around_neighbouring_models() {
        let mut h = Harness::new();
        let v = rs_mesh::Vec3::new;
        let place = |m: &rs_mesh::Mesh| {
            let b = m.bounds();
            let mut p = crate::app::Placement::for_mesh(m);
            p.pos = [b.center().x, b.center().y, b.min.z];
            p
        };
        let block = rs_mesh::cuboid(v(-8.0, -5.0, 0.0), v(4.0, 5.0, 10.0));
        let b = h.app.add_mesh("block", block.clone(), Some(place(&block)));
        let mut shelf = rs_mesh::cuboid(v(-20.0, -5.0, 0.0), v(-16.0, 5.0, 20.0));
        shelf.append(&rs_mesh::cuboid(v(-20.0, -5.0, 20.0), v(10.0, 5.0, 22.0)));
        h.app.add_mesh("shelf", shelf.clone(), Some(place(&shelf)));
        h.step(Vec::new());
        h.click("1  Prepare");
        h.click("Selected model");
        h.settle();
        let key = crate::supports::obj_key(b);
        let over: Vec<_> = h
            .app
            .scene
            .supports
            .iter()
            .filter(|s| s.tip[0] > -7.0 && s.tip[0] < 3.0 && s.tip[2] > 19.0)
            .collect();
        assert!(!over.is_empty(), "{:?}", h.app.scene.supports);
        let mut leaned = 0;
        for s in &over {
            if s.parent_base_id.is_some() {
                // A branch, standing on another support.
                continue;
            }
            if s.base_on_model {
                assert!((s.base[2] - 10.0).abs() < 0.5, "{s:?}");
                assert_eq!(s.object_id_base.as_deref(), Some(key.as_str()), "{s:?}");
            } else {
                // On the plate, its base disc clear of the block.
                let r = s.settings.as_ref().unwrap().base.as_ref().unwrap().diameter / 2.0;
                let clear =
                    s.base[0] + r < -8.0 || s.base[0] - r > 4.0 || s.base[1].abs() - r > 5.0;
                assert!(s.base[2] == 0.0 && clear, "{s:?}");
                leaned += 1;
            }
        }
        assert!(leaned > 0, "none leaned around the block");
        let inside = crate::support_filters::find_inside(&mut h.app);
        let through: Vec<_> = h
            .app
            .scene
            .supports
            .iter()
            .filter(|s| inside.contains(&s.id))
            .collect();
        assert!(inside.is_empty(), "{through:#?}");
        // Leaning off: all of them stand on the block.
        h.click("Lean supports around the model");
        h.click("Selected model");
        h.settle();
        let over: Vec<_> = h
            .app
            .scene
            .supports
            .iter()
            .filter(|s| s.tip[0] > -7.0 && s.tip[0] < 3.0 && s.tip[2] > 19.0)
            .collect();
        assert!(!over.is_empty());
        for s in over {
            assert!(s.base_on_model && (s.base[2] - 10.0).abs() < 0.5, "{s:?}");
            assert_eq!(s.object_id_base.as_deref(), Some(key.as_str()), "{s:?}");
        }
        assert!(crate::support_filters::find_inside(&mut h.app).is_empty());
    }

    /// What a person sees in the plate strip and the support list (tags,
    /// hidden supports) an agent reads in get_state and get_supports.
    #[test]
    fn agents_see_plates_tags_and_hidden_supports() {
        use serde_json::json;
        let mut h = Harness::new();
        support_tee(&mut h);
        let state = h.agent_ok("get_state", json!({}));
        assert!(state.get("plates").is_none(), "one plate: no list");
        crate::plates::add(&mut h.app);
        h.step(Vec::new());
        let state = h.agent_ok("get_state", json!({}));
        assert_eq!(state["plates"][0]["models"], 1, "{state}");
        assert_eq!(state["plates"][1]["current"], true, "{state}");
        crate::plates::switch(&mut h.app, 0);
        h.step(Vec::new());
        let id = h.app.scene.supports[0].id.clone();
        crate::support_tags::tag(&mut h.app.scene.supports, &[id.clone()].into(), "front");
        h.app.supports.edit.hidden_ids.insert(id.clone());
        let listed = h.agent_ok("get_supports", json!({"limit": 1}));
        let first = &listed["supports"][0];
        assert_eq!(first["id"], json!(id));
        assert_eq!(first["tags"], json!(["front"]), "{first}");
        assert_eq!(first["hidden"], true, "{first}");
    }

    /// The raft's shape menu swaps the raft built under the model, and
    /// each shape shows its own settings.
    #[test]
    fn raft_shapes_from_the_menu() {
        let mut h = Harness::new();
        support_tee(&mut h);
        let raft_bounds = |h: &mut Harness| {
            h.settle();
            let b = h.app.supports.built.as_ref().expect("built");
            assert_eq!(b.rafts.len(), 1, "{:?}", b.notes);
            b.rafts[0].1.bounds()
        };
        // The web between the feet by default.
        let web = raft_bounds(&mut h);
        assert_eq!(h.app.supports.raft.kind, "triangle");
        assert!(!h.has("Wall height"));
        for (label, kind) in [
            ("Grid", "grid"),
            ("Outline with wall", "vectorielWall"),
            ("Pixels", "pixelate"),
        ] {
            let shown = rs_supports::RaftShape::parse(&h.app.supports.raft.kind)
                .unwrap()
                .label();
            h.click(shown);
            h.click(label);
            assert_eq!(h.app.supports.raft.kind, kind);
            let b = raft_bounds(&mut h);
            assert!(b.min.z.abs() < 1e-4 && b.max.z > 0.2, "{kind} {b:?}");
            assert!(b.max.x - b.min.x > 5.0, "{kind} {b:?}");
        }
        assert!(h.has("Pixel spacing") && !h.has("Wall height"));
        assert_ne!(web, raft_bounds(&mut h));
        // One undo step back to the wall.
        h.key(Modifiers::COMMAND, Key::Z);
        assert_eq!(h.app.supports.raft.kind, "vectorielWall");
        assert!(
            h.app.history().iter().any(|(s, _)| s == "Change the raft"),
            "{:?}",
            h.app.history()
        );
    }

    /// Islands: precision and smallest size are kept, and an island that
    /// already has a support is not marked again.
    #[test]
    fn islands_skip_supported_and_keep_settings() {
        let mut h = Harness::new();
        let v = rs_mesh::Vec3::new;
        let mut m = rs_mesh::cuboid(v(0.0, 0.0, 0.0), v(2.0, 2.0, 10.0));
        m.append(&rs_mesh::cuboid(v(5.0, 0.0, 6.0), v(9.0, 3.0, 8.0)));
        h.add_mesh(m);
        h.click("1  Prepare");
        h.click("Islands");
        h.click("Precision Fine");
        assert_eq!(h.app.settings.prefs.island_precision, "Fine");
        h.click("Find islands");
        let found = |h: &Harness| h.app.supports.edit.islands.as_ref().map(|i| i.found.len());
        assert_eq!(found(&h), Some(1));
        h.click("Support 1 island(s)");
        assert_eq!(h.app.scene.supports.len(), 1);
        h.click("Find islands");
        assert_eq!(found(&h), Some(0));
        let msg = h.app.message.clone().unwrap().0;
        assert!(msg.contains("1 already have a support"), "{msg}");
        h.click("Skip islands that have a support");
        h.click("Find islands");
        assert_eq!(found(&h), Some(1));
        // Islands smaller than the floor are left out.
        h.app.settings.prefs.island_min_area_mm2 = 20.0;
        h.click("Find islands");
        assert_eq!(found(&h), Some(0));
    }

    /// Islands only, with heavier island supports.
    #[test]
    fn more_automatic_settings_islands_only() {
        use rs_supports::SupportPreset;
        let mut h = Harness::new();
        let v = rs_mesh::Vec3::new;
        let mut m = rs_mesh::cuboid(v(0.0, 0.0, 0.0), v(4.0, 4.0, 10.0));
        m.append(&rs_mesh::cuboid(v(2.0, 0.0, 15.0), v(12.0, 4.0, 17.0)));
        h.add_mesh(m);
        h.click("1  Prepare");
        h.click("More automatic settings");
        h.click("Support overhangs");
        // The extra tips are off by default, the steadying tips (with
        // their own sizes) on: off, for island tips alone.
        assert!(!h.app.supports.auto.secondary && h.app.supports.auto.steadying);
        h.click("Steadying tips on steep undersides");
        h.click("Island supports Heavy");
        let a = &h.app.supports.auto;
        assert!(!a.overhangs && !a.secondary && !a.steadying);
        assert_eq!(
            h.app.supports.auto.island_preset,
            Some(SupportPreset::Heavy)
        );
        h.click("Selected model");
        h.settle();
        let heavy = SupportPreset::Heavy.settings();
        let s = &h.app.scene.supports;
        assert!(!s.is_empty());
        assert!(
            s.iter().all(|s| s.settings.as_ref() == Some(&heavy)),
            "{s:?}"
        );
        // With overhangs back on, the slab's underside gets more.
        let islands = s.len();
        h.click("Support overhangs");
        h.click("Selected model");
        h.settle();
        assert!(h.app.scene.supports.len() > islands);
    }

    /// Supports sized by load: a thin shelf gets light ones, a tall block
    /// heavy ones.
    #[test]
    fn automatic_supports_sized_by_load() {
        use rs_supports::SupportPreset;
        let mut h = Harness::new();
        let v = rs_mesh::Vec3::new;
        let mut m = rs_mesh::cuboid(v(0.0, 0.0, 0.0), v(4.0, 4.0, 10.0));
        m.append(&rs_mesh::cuboid(v(4.0, 0.0, 10.0), v(20.0, 4.0, 11.0)));
        m.append(&rs_mesh::cuboid(v(-16.0, 0.0, 10.0), v(0.0, 4.0, 60.0)));
        h.add_mesh(m);
        h.click("1  Prepare");
        h.click("More automatic settings");
        h.click("Size supports by load");
        h.step(Vec::new());
        h.click("Medium load Light");
        assert!(h.app.supports.auto.by_load);
        assert_eq!(
            h.app.supports.auto.load_presets,
            [
                SupportPreset::Light,
                SupportPreset::Light,
                SupportPreset::Heavy
            ]
        );
        // The single island style gives way to sizing.
        assert!(!h.has("Island supports"));
        h.click("Selected model");
        h.settle();
        let o = h.app.scene.objects.first().unwrap();
        let b = o.mesh.bounds_transformed(&o.transform);
        let (light, heavy) = (
            SupportPreset::Light.settings(),
            SupportPreset::Heavy.settings(),
        );
        // Tips from the model's left: under the block, then the shelf.
        let mid = b.min.x + 16.0;
        // Tips only: not braces, nor steadying tips (with a size of their
        // own).
        // (Compared by their tips: a tip branching onto a column has a
        // foot of its own length.)
        let tip = |s: &rs_scene::ParametricSupport| s.settings.as_ref().and_then(|x| x.tip.clone());
        let steady = rs_supports::steadying_settings().tip;
        let s: Vec<_> = h
            .app
            .scene
            .supports
            .iter()
            .filter(|s| s.parent_tip_id.is_none() && tip(s) != steady)
            .collect();
        let block: Vec<_> = s.iter().filter(|s| s.tip[0] < mid - 1.0).collect();
        let shelf: Vec<_> = s.iter().filter(|s| s.tip[0] > mid + 5.0).collect();
        assert!(!block.is_empty() && !shelf.is_empty(), "{s:?}");
        assert!(block.iter().all(|s| tip(s) == heavy.tip));
        assert!(shelf.iter().all(|s| tip(s) == light.tip));
    }

    /// Supports through the model are found as you edit: red in the view,
    /// listed for agents and in the checks before export, until accepted.
    #[test]
    fn supports_through_the_model_are_found_while_editing() {
        let mut h = Harness::new();
        h.add_tee();
        h.click("1  Prepare");
        h.click("Selected model");
        h.settle();
        assert!(h.app.supports.edit.inside.is_empty());
        assert!(crate::support_filters::checked_now(&h.app));
        // A support from the top of the slab straight down through the column.
        let mut bad = h.app.scene.supports[0].clone();
        bad.id = "through".into();
        bad.tip = [0.0, 0.0, 13.0];
        bad.tip_normal = [0.0, 0.0, 1.0];
        bad.base = [0.0, 0.0, 0.0];
        bad.base_on_model = false;
        bad.parent_tip_id = None;
        bad.parent_base_id = None;
        h.app.scene.supports.push(bad);
        h.app.changed();
        assert!(crate::support_filters::pending(&h.app));
        h.settle();
        let ids: Vec<&str> = h
            .app
            .supports
            .edit
            .inside
            .iter()
            .map(String::as_str)
            .collect();
        assert_eq!(ids, ["through"]);
        let state = h.agent_ok("get_state", serde_json::json!({}));
        assert_eq!(
            state["supports_through_model"],
            serde_json::json!({"ids": ["through"], "up_to_date": true})
        );
        let checks = crate::panels::export_checks(&mut h.app);
        assert!(
            checks
                .iter()
                .any(|c| c.starts_with("1 support(s) pass through a model")),
            "{checks:?}"
        );
        // Accepted, it no longer counts.
        h.app.supports.edit.selected = ["through".to_string()].into();
        h.click("Show and select");
        h.step(Vec::new());
        h.click("Accept passing through the model");
        h.settle();
        assert!(h.app.supports.edit.inside.is_empty());
        assert!(crate::panels::export_checks(&mut h.app).is_empty());
        // Off, nothing is checked as the scene changes.
        h.click("Check while editing");
        assert!(!h.app.supports.edit.live.on);
        h.app.changed();
        assert!(!crate::support_filters::pending(&h.app));
    }

    /// More tips under a heavy island and steadying tips on its steep
    /// sides, turned on in the panel.
    #[test]
    fn heavy_islands_and_steep_undersides_get_more_tips() {
        let mut h = Harness::new();
        // An upside-down pyramid hanging 10 mm up (sides 60° from
        // horizontal), beside a post that keeps the model's foot on the plate.
        let s = 10.0 * 30f64.to_radians().tan();
        let mut pos = vec![[0.0f32, 0.0, 10.0]];
        for (x, y) in [(-s, -s), (s, -s), (s, s), (-s, s)] {
            pos.push([x as f32, y as f32, 20.0]);
        }
        let mut tri = vec![[1, 2, 3], [1, 3, 4]];
        for k in 1..=4u32 {
            tri.push([0, k % 4 + 1, k]);
        }
        let mut m = rs_mesh::Mesh::new(pos, tri);
        let v = rs_mesh::Vec3::new;
        m.append(&rs_mesh::cuboid(v(20.0, 0.0, 0.0), v(24.0, 4.0, 20.0)));
        h.add_mesh(m);
        h.click("1  Prepare");
        h.click("More automatic settings");
        // The extra tips are off by default, the steadying tips on: both
        // off first, to compare.
        assert!(!h.app.supports.auto.secondary && h.app.supports.auto.steadying);
        h.click("Steadying tips on steep undersides");
        h.step(Vec::new());
        assert!(!h.app.supports.auto.secondary && !h.app.supports.auto.steadying);
        h.click("Selected model");
        h.settle();
        let alone = h.app.scene.supports.len();
        h.click("More tips under heavy islands");
        h.step(Vec::new());
        h.click("Secondary size Large");
        h.agent_ok(
            "set_value",
            serde_json::json!({"name": "Extra tip spacing", "value": 1.5}),
        );
        assert_eq!(h.app.supports.auto.secondary_opts.sizes[2].spacing_mm, 1.5);
        h.click("Steadying tips on steep undersides");
        h.step(Vec::new());
        assert!(h.app.supports.auto.secondary && h.app.supports.auto.steadying);
        h.click("Selected model");
        h.settle();
        // Steadying tips by their tips' size (one branching onto a column
        // has a foot of its own length).
        let ultra = rs_supports::steadying_settings().tip;
        let all = &h.app.scene.supports;
        let steady = all
            .iter()
            .filter(|s| s.settings.as_ref().and_then(|x| x.tip.clone()) == ultra)
            .count();
        assert!(steady >= 2, "{all:?}");
        // More tips in all, the extra island tips named in the notes (they
        // count against the load the part's overhang tips carry, so they
        // may stand in for some of those).
        assert!(all.len() > alone, "{} {alone}", all.len());
        let notes = &h.app.supports.auto_notes.other;
        assert!(notes.iter().any(|n| n.contains("grows heavy")), "{notes:?}");
    }

    /// A model can have a raft of its own: the Raft controls then set
    /// that model's, the plate's stays, and switching it off goes back.
    #[test]
    fn a_model_gets_its_own_raft() {
        use serde_json::json;
        let mut h = Harness::new();
        let a = h.add_block([10.0, 10.0, 10.0]);
        let b = h.add_block([10.0, 10.0, 10.0]);
        h.agent_ok("click", json!({"name": "1  Prepare"}));
        if !h.app.supports.raft.enabled {
            h.agent_ok("click", json!({"name": "Raft under supported models"}));
        }
        let plate = h.app.supports.raft.clone();
        h.app.click_select(a, false);
        h.agent_ok("click", json!({"name": "Own raft for the selected model"}));
        assert_eq!(h.app.scene.rafts.get(&a), Some(&plate));
        assert!(h.has("Raft under this model"), "{:?}", h.labels());
        h.agent_ok("set_value", json!({"name": "Thickness", "value": 2.5}));
        assert_eq!(h.app.scene.rafts[&a].size, 2.5);
        assert_eq!(h.app.supports.raft, plate, "the plate's raft stays");
        // The other model edits the plate's raft, and leaves a's alone.
        h.app.click_select(b, false);
        h.step(Vec::new());
        assert!(h.has("Raft under supported models"));
        h.agent_ok("set_value", json!({"name": "Thickness", "value": 0.7}));
        assert_eq!(h.app.supports.raft.size, 0.7);
        assert_eq!(h.app.scene.rafts[&a].size, 2.5);
        // Off again: a takes the plate's raft.
        h.app.click_select(a, false);
        h.step(Vec::new());
        h.agent_ok("click", json!({"name": "Own raft for the selected model"}));
        assert!(h.app.scene.rafts.is_empty());
        h.agent_ok("press_key", json!({"keys": "cmd+z"}));
        assert_eq!(h.app.scene.rafts[&a].size, 2.5);
    }

    /// Hollowing, drain-hole and raft settings are remembered between
    /// launches; values edited out of range in the file are ignored.
    #[test]
    fn hollow_and_raft_settings_are_remembered() {
        let dir = std::env::temp_dir().join(format!("rs-remember-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(&dir).unwrap();
        let mut h = Harness::new();
        h.app.settings = crate::settings_ui::SettingsUi::new(Some(dir.clone()));
        crate::settings_ui::startup(&mut h.app);
        h.app.hollow.wall_mm = 3.5;
        h.app.hollow.drain_diameter_mm = 4.25;
        h.app.hollow.infill = true;
        h.app.hollow.infill_settings.kind = rs_hollow::InfillType::Lattice;
        h.app.supports.raft.size = 2.75;
        h.step(Vec::new());
        crate::settings_ui::clean_exit(&mut h.app);

        let mut next = Harness::new();
        next.app.settings = crate::settings_ui::SettingsUi::new(Some(dir.clone()));
        crate::settings_ui::startup(&mut next.app);
        let hl = &next.app.hollow;
        assert_eq!(
            (hl.wall_mm, hl.drain_diameter_mm, hl.infill),
            (3.5, 4.25, true)
        );
        assert_eq!(hl.infill_settings.kind, rs_hollow::InfillType::Lattice);
        assert_eq!(next.app.supports.raft.size, 2.75);

        // A wall of -1 written by hand is ignored.
        let mut bad = crate::panels::HollowPrefs::of(&next.app.hollow);
        bad.wall_mm = -1.0;
        bad.apply(&mut next.app.hollow);
        assert_eq!(next.app.hollow.wall_mm, 3.5);
        std::fs::remove_dir_all(&dir).ok();
    }

    /// Painted-area support settings (pattern, spacing, rows, each part's
    /// shape and tag) are remembered between launches.
    #[test]
    fn painted_area_settings_are_remembered() {
        use crate::support_tools::{AreaPrefs, AreaStyle};
        let dir = std::env::temp_dir().join(format!("rs-remember-area-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(&dir).unwrap();
        let mut h = Harness::new();
        h.app.settings = crate::settings_ui::SettingsUi::new(Some(dir.clone()));
        crate::settings_ui::startup(&mut h.app);
        let e = &mut h.app.supports.edit;
        e.area.pattern = rs_supports::AreaPattern::Concentric;
        e.area.spacing_mm = 3.25;
        e.area.second_row_mm = Some(1.5);
        e.area_brace = true;
        e.area_parts[2].style = AreaStyle::Preset(rs_supports::SupportPreset::Light);
        e.area_parts[2].tag = "inside".into();
        e.area_parts[0].style = AreaStyle::Mine("Fine tips".into());
        h.step(Vec::new());
        crate::settings_ui::clean_exit(&mut h.app);

        let mut next = Harness::new();
        next.app.settings = crate::settings_ui::SettingsUi::new(Some(dir.clone()));
        crate::settings_ui::startup(&mut next.app);
        let e = &next.app.supports.edit;
        assert_eq!(e.area.pattern, rs_supports::AreaPattern::Concentric);
        assert_eq!(
            (e.area.spacing_mm, e.area.second_row_mm, e.area_brace),
            (3.25, Some(1.5), true)
        );
        assert_eq!(
            e.area_parts[2].style,
            AreaStyle::Preset(rs_supports::SupportPreset::Light)
        );
        assert_eq!(e.area_parts[2].tag, "inside");
        assert_eq!(e.area_parts[0].style, AreaStyle::Mine("Fine tips".into()));

        // A spacing of 0 written by hand is ignored.
        let mut bad = AreaPrefs::of(&next.app.supports.edit);
        bad.spacing_mm = 0.0;
        bad.apply(&mut next.app.supports.edit);
        assert_eq!(next.app.supports.edit.area.spacing_mm, 3.25);
        std::fs::remove_dir_all(&dir).ok();
    }

    /// The support tools' settings (painting, drawing, pen pressure, the
    /// support grid, bracing) are remembered between launches.
    #[test]
    fn support_tool_settings_are_remembered() {
        use crate::support_tools::{PaintMode, PressureMode, ToolPrefs};
        let dir = std::env::temp_dir().join(format!("rs-remember-tools-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(&dir).unwrap();
        let mut h = Harness::new();
        h.app.settings = crate::settings_ui::SettingsUi::new(Some(dir.clone()));
        crate::settings_ui::startup(&mut h.app);
        let e = &mut h.app.supports.edit;
        e.brush_mm = 2.5;
        e.paint_mode = PaintMode::Smooth;
        e.crease_deg = 40.0;
        e.draw_gap_mm = 3.0;
        e.pressure = PressureMode::Size;
        e.heavy_above = 80.0;
        e.grid_overhang_deg = 30.0;
        e.bracing.step_mm = 8.0;
        e.bracing.top_steps = 3;
        e.bracing.middle_pattern = rs_supports::BracePattern::Single;
        e.bracing.diagonals = rs_supports::BraceDiagonals::Double;
        let want = ToolPrefs::of(e);
        h.step(Vec::new());
        crate::settings_ui::clean_exit(&mut h.app);

        let mut next = Harness::new();
        next.app.settings = crate::settings_ui::SettingsUi::new(Some(dir.clone()));
        crate::settings_ui::startup(&mut next.app);
        let e = &next.app.supports.edit;
        assert_eq!(ToolPrefs::of(e), want);
        assert_eq!(
            (e.paint_mode, e.pressure),
            (PaintMode::Smooth, PressureMode::Size)
        );
        assert_eq!(e.bracing.diagonals, rs_supports::BraceDiagonals::Double);

        // Values edited out of range by hand are ignored.
        let mut bad = want.clone();
        bad.grid_overhang_deg = 100.0;
        bad.brace_top_steps = 0;
        bad.paint_mode = "Spray".into();
        bad.apply(&mut next.app.supports.edit);
        assert_eq!(ToolPrefs::of(&next.app.supports.edit), want);
        std::fs::remove_dir_all(&dir).ok();
    }

    /// Models left a while on plates never saved as a project get one
    /// reminder to save them; a saved project gets none, and Settings >
    /// Remind me to save > Off turns it off.
    #[test]
    fn unsaved_plates_get_one_reminder() {
        use serde_json::json;
        let text = "These plates have never been saved as a project. Save them to keep them.";
        let mut h = Harness::new();
        h.add_block([10.0, 10.0, 10.0]);
        h.settle();
        assert!(!h.has(text));
        let ago = |m: u64| {
            std::time::Instant::now()
                .checked_sub(std::time::Duration::from_secs(m * 60))
                .unwrap()
        };
        h.app.settings.unsaved_since = Some(ago(6));
        h.settle();
        assert!(h.has(text));
        h.click("Not now");
        h.app.settings.unsaved_since = Some(ago(60));
        h.settle();
        assert!(!h.has(text), "only once");

        // Saved as a project: no reminder.
        let dir = std::env::temp_dir().join(format!("rs-remind-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut saved = Harness::new();
        saved.add_block([10.0, 10.0, 10.0]);
        saved.agent_ok("save_project", json!({"path": dir.join("p.rsproj")}));
        saved.app.settings.unsaved_since = Some(ago(60));
        saved.settle();
        assert!(!saved.has(text));
        std::fs::remove_dir_all(&dir).ok();

        // Turned off by agents through the Settings menu.
        let mut off = Harness::new();
        off.agent_ok("click", json!({"name": "Settings"}));
        off.agent_ok("click", json!({"name": "Remind me to save"}));
        off.agent_ok("click", json!({"name": "Off"}));
        assert_eq!(off.app.settings.prefs.remind_save_minutes, 0);
        off.add_block([10.0, 10.0, 10.0]);
        off.app.settings.unsaved_since = Some(ago(60));
        off.settle();
        assert!(!off.has(text));
    }

    /// Opening a project with a newer autosaved version beside it, or one
    /// that cannot be read, offers that version; opened, Save puts it in
    /// the project.
    #[test]
    fn newer_autosaves_are_offered_on_open() {
        use serde_json::json;
        let dir = std::env::temp_dir().join(format!("rs-versions-ui-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(&dir).unwrap();
        let project = dir.join("plate.rsproj");
        let mut h = Harness::new();
        h.add_block([10.0, 10.0, 10.0]);
        h.agent_ok("save_project", json!({"path": project}));
        h.add_block([5.0, 5.0, 5.0]);
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs() as i64;
        crate::versions::write(&h.app.all_plates(), &project, now).unwrap();
        // The project as saved an hour before its version.
        std::fs::File::options()
            .write(true)
            .open(&project)
            .unwrap()
            .set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(3600))
            .unwrap();

        let open = |path: &std::path::Path| {
            let mut h = Harness::new();
            h.agent_ok("open_files", json!({"paths": [path]}));
            h.agent_ok("wait_until_idle", json!({}));
            h.settle();
            h
        };
        let mut next = open(&project);
        assert_eq!(next.app.scene.objects.len(), 1);
        assert!(next.has(
            "plate.rsproj has an autosave from less than a minute ago, newer than the project as saved."
        ));
        next.click("Open the autosave");
        assert_eq!(next.app.scene.objects.len(), 2);
        assert_eq!(next.app.project_path.as_deref(), Some(project.as_path()));
        assert!(crate::quit::unsaved(&next.app));
        next.agent_ok("press_key", json!({"keys": "cmd+s"}));
        let again = open(&project);
        assert_eq!(again.app.scene.objects.len(), 2);
        assert!(!again.has("Open the autosave"), "saved after its version");

        // A project that cannot be read offers its newest version.
        std::fs::write(&project, b"not a project").unwrap();
        let mut broken = open(&project);
        assert!(broken.has(
            "plate.rsproj could not be opened. Its autosave from less than a minute ago can be."
        ));
        broken.click("Open the autosave");
        assert_eq!(broken.app.scene.objects.len(), 2);
        // A version opened on its own is not offered versions.
        let version = crate::versions::list(&project).pop().unwrap();
        let own = open(&version);
        assert!(!own.has("Open the autosave"));
        std::fs::remove_dir_all(&dir).ok();
    }

    /// A change to a printer with a smaller plate asks about the models
    /// now outside it: Leave them, or Move them to new plates (one undo
    /// step); "Remember my choice" makes that the setting.
    #[test]
    fn models_outside_a_new_printers_plate() {
        use serde_json::json;
        let small = rs_core::profiles::builtin_printers()
            .into_iter()
            .find(|p| p.name == "Creality Halot One")
            .unwrap();
        let big = rs_core::PrinterProfile::elegoo_saturn_4_ultra();
        let mut h = Harness::new();
        let far = h.add_block([20.0, 20.0, 5.0]);
        h.add_block([10.0, 10.0, 5.0]);
        h.app.placements.get_mut(&far).unwrap().pos[0] = 90.0;
        h.app.apply_placement(far);
        let resin = h.app.resin.clone();
        crate::settings_ui::use_profiles(&mut h.app, small.clone(), resin.clone());
        h.settle();
        assert!(h.has("1 model(s) do not fit on the Creality Halot One's plate."));
        h.click("Move them to new plates");
        assert!(!h.has("Leave them"));
        assert_eq!(h.app.plates.count(), 2);
        assert_eq!(h.app.plates.current, 0);
        assert_eq!(h.app.scene.objects.len(), 1);
        assert!(crate::edit::outside_plate(&h.app).is_empty());
        let m = h.app.message.clone().unwrap();
        assert!(
            m.0.contains("Moved 1 model(s) outside the plate onto 1 new plate(s)"),
            "{m:?}"
        );
        h.app.undo();
        assert_eq!(h.app.plates.count(), 1);
        assert_eq!(h.app.scene.objects.len(), 2);

        // Left, and remembered: not asked again.
        crate::settings_ui::use_profiles(&mut h.app, big.clone(), resin.clone());
        crate::settings_ui::use_profiles(&mut h.app, small.clone(), resin.clone());
        h.settle();
        h.agent_ok("click", json!({"name": "Remember my choice"}));
        h.click("Leave them");
        assert_eq!(h.app.plates.count(), 1);
        assert_eq!(
            h.app.settings.prefs.outside_after_printer,
            crate::settings_ui::OutsideAfterPrinter::Leave
        );
        crate::settings_ui::use_profiles(&mut h.app, big.clone(), resin.clone());
        crate::settings_ui::use_profiles(&mut h.app, small.clone(), resin.clone());
        h.settle();
        assert!(!h.has("Leave them"));
        assert_eq!(crate::edit::outside_plate(&h.app), vec![far]);

        // Set to Move, it moves without asking.
        h.app.settings.prefs.outside_after_printer = crate::settings_ui::OutsideAfterPrinter::Move;
        crate::settings_ui::use_profiles(&mut h.app, big, resin.clone());
        crate::settings_ui::use_profiles(&mut h.app, small, resin);
        h.settle();
        assert!(!h.has("Leave them"));
        assert_eq!(h.app.plates.count(), 2);
    }

    /// At start the app offers what was on the plates when it last closed:
    /// the project, when it was saved as it was, else a copy of the plates.
    /// "Don't ask when the app starts" with Reopen reopens them from then
    /// on, with Start empty turns the offer off; models opened meanwhile
    /// take its place.
    #[test]
    fn the_last_plates_are_offered_at_start() {
        use serde_json::json;
        let dir = std::env::temp_dir().join(format!("rs-last-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(&dir).unwrap();
        let start = |dir: &std::path::Path| {
            let mut h = Harness::new();
            h.app.settings = crate::settings_ui::SettingsUi::new(Some(dir.to_path_buf()));
            h.settle();
            h
        };
        // Unsaved plates: a copy is offered and reopened.
        let mut h = start(&dir);
        assert!(!h.has("Reopen"));
        h.add_block([10.0, 10.0, 10.0]);
        crate::settings_ui::clean_exit(&mut h.app);
        let mut next = start(&dir);
        assert!(next.has(
            "The plates as they were when OffGrid Slicer last closed, less than a minute ago."
        ));
        next.click("Reopen");
        assert_eq!(next.app.scene.objects.len(), 1);
        assert!(next.app.project_path.is_none());
        assert!(!next.has("Reopen"));

        // A saved project as it is: the project itself is offered.
        let project = dir.join("plate.rsproj");
        next.agent_ok("save_project", json!({"path": project}));
        crate::settings_ui::clean_exit(&mut next.app);
        assert!(!dir.join("last-session.rsproj").exists());
        let mut third = start(&dir);
        assert!(third.has("plate.rsproj was open when OffGrid Slicer last closed."));
        third.click("Reopen");
        assert_eq!(third.app.project_path.as_deref(), Some(project.as_path()));

        // Models opened meanwhile take the offer's place.
        crate::settings_ui::clean_exit(&mut third.app);
        let mut fourth = start(&dir);
        assert!(fourth.has("Reopen"));
        fourth.add_block([5.0, 5.0, 5.0]);
        fourth.settle();
        assert!(!fourth.has("Reopen"));
        crate::settings_ui::clean_exit(&mut fourth.app);

        // "Don't ask" with Reopen: reopened at every start from then on,
        // with no question.
        let mut fifth = start(&dir);
        fifth.agent_ok("click", json!({"name": "Don't ask when the app starts"}));
        fifth.click("Reopen");
        assert_eq!(fifth.app.scene.objects.len(), 1);
        assert!(fifth.app.settings.prefs.reopen_last);
        assert!(fifth.app.settings.prefs.reopen_without_asking);
        fifth.add_block([6.0, 6.0, 6.0]);
        crate::settings_ui::clean_exit(&mut fifth.app);
        let mut sixth = start(&dir);
        assert!(!sixth.has("Reopen"));
        assert_eq!(sixth.app.scene.objects.len(), 2, "both blocks came back");
        // Its setting turns the question back on.
        sixth.app.settings.prefs.reopen_without_asking = false;
        sixth.app.settings.mark_prefs();
        crate::settings_ui::clean_exit(&mut sixth.app);

        // "Don't ask" with Start empty: not offered again, the plates
        // start empty; the plates are still kept at each exit, so they
        // are not lost.
        let mut seventh = start(&dir);
        seventh.agent_ok("click", json!({"name": "Don't ask when the app starts"}));
        seventh.click("Start empty");
        assert!(seventh.app.scene.objects.is_empty());
        assert!(!seventh.app.settings.prefs.reopen_last);
        seventh.add_block([5.0, 5.0, 5.0]);
        crate::settings_ui::clean_exit(&mut seventh.app);
        assert!(dir.join("last-session.rsproj").exists());
        let eighth = start(&dir);
        assert!(!eighth.has("Reopen"));
        assert!(eighth.app.scene.objects.is_empty());
        std::fs::remove_dir_all(&dir).ok();
    }

    /// Save (Cmd+S) keeps a lite project lite, and a full one full.
    #[test]
    fn save_keeps_a_lite_project_lite() {
        use serde_json::json;
        let dir = std::env::temp_dir().join(format!("rs-lite-save-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(&dir).unwrap();
        let model = dir.join("a.stl");
        let block = rs_mesh::cuboid(rs_mesh::Vec3::ZERO, rs_mesh::Vec3::new(10.0, 10.0, 10.0));
        std::fs::write(&model, rs_mesh::io::stl::stl_binary_bytes(&block).unwrap()).unwrap();
        let project = dir.join("plate.rsproj");
        let mut h = Harness::new();
        h.agent_ok("open_files", json!({"paths": [model]}));
        h.agent_ok("wait_until_idle", json!({}));
        h.agent_ok("save_project", json!({"path": project, "lite": true}));
        let saved = |h: &Harness| h.app.message.clone().unwrap().0;
        assert!(saved(&h).contains("leaving 1 model(s)"), "{}", saved(&h));
        h.agent_ok("press_key", json!({"keys": "cmd+s"}));
        assert!(saved(&h).contains("leaving 1 model(s)"), "{}", saved(&h));

        // Opened again, it is still lite.
        let mut next = Harness::new();
        next.agent_ok("open_files", json!({"paths": [project]}));
        next.agent_ok("wait_until_idle", json!({}));
        next.agent_ok("press_key", json!({"keys": "cmd+s"}));
        assert!(
            saved(&next).contains("leaving 1 model(s)"),
            "{}",
            saved(&next)
        );

        // Saved as a full project, Save keeps it full.
        let full = dir.join("full.rsproj");
        next.agent_ok("save_project", json!({"path": full}));
        next.agent_ok("press_key", json!({"keys": "cmd+s"}));
        assert!(!saved(&next).contains("leaving"), "{}", saved(&next));
        let mut third = Harness::new();
        third.agent_ok("open_files", json!({"paths": [full]}));
        third.agent_ok("wait_until_idle", json!({}));
        assert!(!third.app.project_lite);
        std::fs::remove_dir_all(&dir).ok();
    }

    /// A lite project (Option+Cmd+S) leaves models that are still as their
    /// files have them in those files; a model changed in the app is kept
    /// in the project. It opens again from the files, beside it or where
    /// they were, and says when a file changed since.
    #[test]
    fn lite_projects_leave_models_in_their_files() {
        use serde_json::json;
        let dir = std::env::temp_dir().join(format!("rs-lite-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(dir.join("models")).unwrap();
        let block =
            |x: f64| rs_mesh::cuboid(rs_mesh::Vec3::ZERO, rs_mesh::Vec3::new(x, 10.0, 10.0));
        let write = |name: &str, x: f64| {
            let path = dir.join("models").join(name);
            std::fs::write(
                &path,
                rs_mesh::io::stl::stl_binary_bytes(&block(x)).unwrap(),
            )
            .unwrap();
            path
        };
        let (a, b) = (write("a.stl", 10.0), write("b.stl", 20.0));
        let mut h = Harness::new();
        h.agent_ok("open_files", json!({"paths": [a, b]}));
        h.agent_ok("wait_until_idle", json!({}));
        let ids: Vec<u64> = h.app.scene.objects.iter().map(|o| o.id).collect();
        assert_eq!(ids.len(), 2);
        // The second changed in the app: kept in the project.
        let o = h.app.scene.object_mut(ids[1]).unwrap();
        o.mesh = std::sync::Arc::new(block(25.0));
        let project = dir.join("plate.rsproj");
        h.agent_ok("save_project", json!({"path": project, "lite": true}));
        let m = h.app.message.clone().unwrap().0;
        assert!(m.contains("leaving 1 model(s)"), "{m}");
        let full = dir.join("full.rsproj");
        h.agent_ok("save_project", json!({"path": full}));
        let size = |p: &std::path::Path| std::fs::metadata(p).unwrap().len();
        assert!(
            size(&project) < size(&full),
            "{} {}",
            size(&project),
            size(&full)
        );
        let e = h
            .agent(
                "save_project",
                json!({"path": dir.join("x.rsproj"), "lite": true, "selection": true}),
            )
            .unwrap_err();
        assert!(e.contains("lite or selection"), "{e}");

        let width = |h: &Harness, k: usize| {
            let o = &h.app.scene.objects[k];
            o.mesh.bounds().size().x
        };
        let mut next = Harness::new();
        next.agent_ok("open_files", json!({"paths": [project]}));
        next.agent_ok("wait_until_idle", json!({}));
        assert_eq!(next.app.scene.objects.len(), 2, "{:?}", next.app.message);
        assert!((width(&next, 0) - 10.0).abs() < 1e-6);
        assert!((width(&next, 1) - 25.0).abs() < 1e-6);
        // Still linked: saved over itself it stays lite, as File › Save
        // keeps it, and leaves the model in its file.
        next.agent_ok("save_project", json!({"path": project, "overwrite": true}));
        let m = next.app.message.clone().unwrap().0;
        assert!(m.contains("leaving 1 model(s)"), "{m}");
        // Turned after opening, it stays linked and opens where it was
        // left; loading its file again keeps it there too.
        let world = |h: &Harness, k: usize| {
            let o = &h.app.scene.objects[k];
            o.mesh.bounds_transformed(&o.transform)
        };
        let same = |a: rs_mesh::Aabb, b: rs_mesh::Aabb| {
            (a.min - b.min).length() < 1e-6 && (a.max - b.max).length() < 1e-6
        };
        let first = next.app.scene.objects[0].id;
        next.app.placements.get_mut(&first).unwrap().rot = [0.0, 30.0, 90.0];
        next.app.apply_placement(first);
        let turned = dir.join("turned.rsproj");
        next.agent_ok("save_project", json!({"path": turned, "lite": true}));
        let m = next.app.message.clone().unwrap().0;
        assert!(m.contains("leaving 1 model(s)"), "{m}");
        let mut again = Harness::new();
        again.agent_ok("open_files", json!({"paths": [turned]}));
        again.agent_ok("wait_until_idle", json!({}));
        assert!(
            same(world(&again, 0), world(&next, 0)),
            "{:?} {:?}",
            world(&again, 0),
            world(&next, 0)
        );
        let at = world(&again, 0);
        let id = again.app.scene.objects[0].id;
        crate::watch::reload(&mut again.app, id).unwrap();
        assert!(same(world(&again, 0), at), "{:?} {at:?}", world(&again, 0));

        // The folder moved as a whole: the files are found beside it.
        let moved = std::env::temp_dir().join(format!("rs-lite-moved-{}", std::process::id()));
        std::fs::remove_dir_all(&moved).ok();
        std::fs::rename(&dir, &moved).unwrap();
        std::fs::write(
            moved.join("models").join("a.stl"),
            rs_mesh::io::stl::stl_binary_bytes(&block(12.0)).unwrap(),
        )
        .unwrap();
        let mut third = Harness::new();
        third.agent_ok("open_files", json!({"paths": [moved.join("plate.rsproj")]}));
        third.agent_ok("wait_until_idle", json!({}));
        assert!(
            (width(&third, 0) - 12.0).abs() < 1e-6,
            "{:?}",
            third.app.message
        );
        let m = third.app.message.clone().unwrap().0;
        assert!(
            m.contains("a.stl changed since the project was saved"),
            "{m}"
        );

        // Without its file it says which is missing.
        std::fs::remove_file(moved.join("models").join("a.stl")).unwrap();
        let mut fourth = Harness::new();
        fourth.agent_ok("open_files", json!({"paths": [moved.join("plate.rsproj")]}));
        fourth.agent_ok("wait_until_idle", json!({}));
        let m = fourth.app.message.clone().unwrap();
        assert!(m.1 && m.0.contains("a.stl is missing"), "{m:?}");
        std::fs::remove_dir_all(&moved).ok();
    }

    /// Settings > Reset all preferences, once confirmed, puts preferences
    /// back as installed, keeping the printer and resin, recent files and
    /// connections, and a copy of the old ones beside them.
    #[test]
    fn preferences_reset_to_installed_with_a_copy() {
        use serde_json::json;
        let dir = std::env::temp_dir().join(format!("rs-reset-prefs-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(&dir).unwrap();
        let mut h = Harness::new();
        h.app.settings = crate::settings_ui::SettingsUi::new(Some(dir.clone()));
        let fresh = crate::settings_ui::Preferences::default();
        {
            let p = &mut h.app.settings.prefs;
            p.inches = !fresh.inches;
            p.arrange_spacing_mm = fresh.arrange_spacing_mm + 3.0;
            p.shortcuts.insert("undo".into(), "Cmd+U".into());
            p.recent_files = vec!["/nowhere/a.rsproj".into()];
            p.network_printer.address = "192.0.2.7".into();
        }
        let before = h.app.settings.prefs.clone();
        h.agent_ok("click", json!({"name": "Settings"}));
        h.agent_ok("click", json!({"name": "Reset all preferences…"}));
        // Cancel changes nothing.
        h.agent_ok("click", json!({"name": "Cancel"}));
        assert_eq!(h.app.settings.prefs, before);
        h.agent_ok("click", json!({"name": "Settings"}));
        h.agent_ok("click", json!({"name": "Reset all preferences…"}));
        h.agent_ok("click", json!({"name": "Reset"}));
        let p = &h.app.settings.prefs;
        assert_eq!(
            (p.inches, p.arrange_spacing_mm),
            (fresh.inches, fresh.arrange_spacing_mm)
        );
        assert!(p.shortcuts.is_empty());
        assert_eq!(p.recent_files, before.recent_files);
        assert_eq!(p.network_printer, before.network_printer);
        assert_eq!(p.printer, before.printer);
        // Saved now, and the old ones kept in a copy.
        let saved = crate::settings_ui::Preferences::load(&dir).0;
        assert_eq!(&saved, p);
        let copy: crate::settings_ui::Preferences =
            serde_json::from_slice(&std::fs::read(dir.join("preferences-backup.json")).unwrap())
                .unwrap();
        assert_eq!(copy, before);
        // A second reset never writes over the first copy.
        crate::settings_ui::reset_preferences(&mut h.app).unwrap();
        assert!(dir.join("preferences-backup-2.json").exists());
        std::fs::remove_dir_all(&dir).ok();
    }

    /// The selected models alone save as a project of their own, with
    /// their holes, supports and rafts; the open project stays as it is.
    #[test]
    fn selection_saves_as_its_own_project() {
        use serde_json::json;
        let mut h = Harness::new();
        let a = h.add_block([10.0, 10.0, 10.0]);
        let b = h.add_block([8.0, 8.0, 8.0]);
        let c = h.app.scene.object(a).unwrap().world_bounds().center();
        let v = rs_mesh::Vec3::new;
        let hole = crate::model_ops::attach_hole(
            &mut h.app,
            a,
            "Hole",
            &rs_mesh::cuboid(v(c.x - 1.0, c.y - 1.0, 0.0), v(c.x + 1.0, c.y + 1.0, 3.0)),
        )
        .unwrap();
        h.app.scene.rafts.insert(a, h.app.supports.raft.clone());
        h.app.scene.rafts.insert(b, h.app.supports.raft.clone());
        let owner = |s: &rs_scene::ParametricSupport| s.object_id_tip.clone().unwrap();
        let ka = crate::supports::obj_key(a);
        let support = |id: &str, on: u64, parent: Option<&str>| rs_scene::ParametricSupport {
            id: id.into(),
            object_id_tip: Some(crate::supports::obj_key(on)),
            parent_base_id: parent.map(Into::into),
            ..Default::default()
        };
        // The last stands on a support of the model left out.
        h.app.scene.supports = vec![
            support("a1", a, None),
            support("b1", b, None),
            support("a2", a, Some("b1")),
        ];

        let dir = std::env::temp_dir().join(format!("rs-selection-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("a.rsproj");
        h.app.click_select(a, false);
        h.agent_ok("save_project", json!({"path": path, "selection": true}));
        let back = rs_scene::load_plates(&path).unwrap();
        assert_eq!(back.len(), 1);
        let ids: Vec<u64> = back[0].objects.iter().map(|o| o.id).collect();
        assert_eq!(ids, [a, hole]);
        assert_eq!(back[0].attached.get(&hole), Some(&a));
        let kept: Vec<&str> = back[0].supports.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(kept, ["a1"]);
        assert!(back[0].supports.iter().all(|s| owner(s) == ka));
        assert_eq!(back[0].rafts.keys().copied().collect::<Vec<_>>(), [a]);
        // The open project is untouched and still unsaved.
        assert_eq!(h.app.scene.objects.len(), 3);
        assert!(h.app.project_path.is_none());
        // Nothing selected: nothing written.
        h.app.click_select(a, false);
        h.app.selected = None;
        h.app.extra_selected.clear();
        let none = dir.join("none.rsproj");
        h.agent("save_project", json!({"path": none, "selection": true}))
            .expect_err("nothing selected");
        assert!(!none.exists());
        std::fs::remove_dir_all(&dir).ok();
    }

    /// Models, plates and support tags are renamed where their names
    /// show, by keyboard, mouse or an agent, one undo step each.
    #[test]
    fn models_plates_and_tags_are_renamed() {
        use crate::rename::{Target, apply};
        use serde_json::json;
        let mut h = Harness::new();
        let id = h.add_block([10.0, 10.0, 10.0]);
        let old = h.app.scene.object(id).unwrap().name.clone();
        // F2, a new name, Enter.
        h.agent_ok("press_key", json!({"keys": "f2"}));
        assert!(h.app.renaming.is_some());
        h.agent_ok("set_value", json!({"name": "New name", "value": "Gear"}));
        h.agent_ok("press_key", json!({"keys": "return"}));
        assert!(h.app.renaming.is_none());
        assert_eq!(h.app.scene.object(id).unwrap().name, "Gear");
        assert_eq!(h.app.history().last().unwrap().0, "Rename Gear");
        // Escape leaves the name alone; so does an empty one.
        h.agent_ok("click", json!({"name": "Gear", "double": true}));
        h.agent_ok("set_value", json!({"name": "New name", "value": "Cog"}));
        h.agent_ok("press_key", json!({"keys": "escape"}));
        assert!(h.app.renaming.is_none());
        assert_eq!(h.app.scene.object(id).unwrap().name, "Gear");
        assert!(!apply(&mut h.app, &Target::Model(id), "  "));
        h.agent_ok("press_key", json!({"keys": "cmd+z"}));
        assert_eq!(h.app.scene.object(id).unwrap().name, old);

        // A plate, from its menu; its name names its print file.
        h.agent_ok("click", json!({"name": "New plate"}));
        h.agent_ok("click", json!({"name": "1", "button": "right"}));
        h.agent_ok("click", json!({"name": "Rename this plate"}));
        h.agent_ok("set_value", json!({"name": "New name", "value": "Minis"}));
        h.agent_ok("press_key", json!({"keys": "return"}));
        let first = |h: &Harness| match &h.app.plates.slots[0] {
            Some(p) => p.scene.name.clone(),
            None => h.app.scene.name.clone(),
        };
        assert_eq!(first(&h).as_deref(), Some("Minis"));
        assert_eq!(h.app.history().last().unwrap().0, "Rename a plate");
        h.agent_ok("click", json!({"name": "1 \u{b7} Minis"}));
        assert_eq!(crate::panels::print_stem(&h.app), "Minis");
        assert!(apply(&mut h.app, &Target::Plate(0), ""));
        assert_eq!(first(&h), None);

        // A support tag, joining another of the new name.
        let s = |sid: &str, tag: &str| {
            let mut s = rs_scene::ParametricSupport {
                id: sid.into(),
                ..Default::default()
            };
            crate::support_tags::tag(std::slice::from_mut(&mut s), &[sid.to_string()].into(), tag);
            s
        };
        h.app.scene.supports = vec![s("a", "front"), s("b", "back")];
        h.app.supports.edit.hidden_tags.insert("front".into());
        assert!(apply(&mut h.app, &Target::Tag("front".into()), "back"));
        let tags = crate::support_tags::all_tags(&h.app.scene.supports);
        assert_eq!(
            tags.into_iter().collect::<Vec<_>>(),
            [("back".to_string(), 2)]
        );
        assert!(h.app.supports.edit.hidden_tags.contains("back"));
        assert!(!apply(&mut h.app, &Target::Tag("front".into()), "x"));
    }

    /// Rerunning automatic supports keeps the ones placed by hand (and
    /// spaces new tips from them) unless told not to.
    #[test]
    fn automatic_supports_keep_hand_placed_ones() {
        use serde_json::json;
        let mut h = Harness::new();
        h.add_tee();
        h.agent_ok("click", json!({"name": "1  Prepare"}));
        h.agent_ok("click", json!({"name": "Selected model"}));
        h.settle();
        let first = h.app.scene.supports.clone();
        assert!(first.len() > 2 && first.iter().all(|s| s.auto));
        let listed = h.agent_ok("get_supports", json!({}));
        assert_eq!(listed["supports"][0]["auto"], json!(true));
        // One placed by hand.
        let hand = first[0].id.clone();
        h.app.scene.supports[0].auto = false;
        h.agent_ok("click", json!({"name": "Selected model"}));
        h.settle();
        let s = &h.app.scene.supports;
        let kept = s.iter().find(|s| s.id == hand).expect("kept");
        assert_eq!(kept.tip, first[0].tip);
        assert!(!kept.auto);
        let near = |a: [f64; 3], b: [f64; 3]| {
            (0..3).map(|k| (a[k] - b[k]).powi(2)).sum::<f64>().sqrt() < 0.5
        };
        assert!(
            s.iter().filter(|o| near(o.tip, kept.tip)).count() == 1,
            "no new tip on top of the kept one"
        );
        assert!(s.iter().filter(|o| o.id != hand).all(|o| o.auto));
        // Off: everything is replaced.
        h.agent_ok("click", json!({"name": "Keep supports placed by hand"}));
        assert!(!h.app.supports.keep_hand_placed);
        h.agent_ok("click", json!({"name": "Selected model"}));
        h.settle();
        let s = &h.app.scene.supports;
        assert!(s.iter().all(|s| s.id != hand && s.auto));
    }

    #[test]
    fn supports_on_a_grid_with_break_points() {
        use serde_json::json;
        let mut h = Harness::new();
        // A T: a post under a slab 10 mm up.
        h.add_tee();
        h.agent_ok("click", json!({"name": "1  Prepare"}));
        h.agent_ok("set_value", json!({"name": "Break point", "value": 0.4}));
        h.agent_ok("click", json!({"name": "Bracing and plate grid"}));
        // On by default.
        assert!(h.app.supports.auto.snap_grid);
        h.agent_ok(
            "set_value",
            json!({"name": "Plate grid spacing", "value": 4}),
        );
        let a = &h.app.supports.auto;
        assert!(a.snap_grid && a.grid_mm == 4.0);
        assert_eq!(
            h.app.supports.settings.tip.as_ref().map(|t| t.break_point),
            Some(0.4)
        );
        h.agent_ok("click", json!({"name": "Selected model"}));
        h.settle();
        let s = &h.app.scene.supports;
        assert!(!s.is_empty());
        // The grid runs through the middle of the model's footprint: most
        // feet on the plate sit on one of its points.
        let o = &h.app.scene.objects[0];
        let c = o.mesh.bounds_transformed(&o.transform).center();
        let on = |x: f64| (x / 4.0 - (x / 4.0).round()).abs() < 1e-6;
        let feet: Vec<_> = s
            .iter()
            .filter(|s| !s.base_on_model && s.parent_tip_id.is_none())
            .collect();
        let snapped = feet
            .iter()
            .filter(|s| on(s.base[0] - c.x) && on(s.base[1] - c.y))
            .count();
        assert!(snapped * 2 >= feet.len(), "{snapped} of {}", feet.len());
        assert!(s.iter().all(|s| {
            s.settings
                .as_ref()
                .and_then(|x| x.tip.as_ref())
                .map(|t| t.break_point)
                == Some(0.4)
        }));
    }

    #[test]
    fn closer_tips_under_flat_overhangs_and_braced_tall_supports() {
        use serde_json::json;
        let mut h = Harness::new();
        // A post 25 mm tall under a 30 × 30 mm slab: a large flat
        // underside high above the plate.
        let v = rs_mesh::Vec3::new;
        let mut m = rs_mesh::cuboid(v(-2.0, -2.0, 0.0), v(2.0, 2.0, 25.0));
        m.append(&rs_mesh::cuboid(v(-15.0, -15.0, 25.0), v(15.0, 15.0, 27.0)));
        h.add_mesh(m);
        h.agent_ok("click", json!({"name": "1  Prepare"}));
        h.agent_ok("click", json!({"name": "Selected model"}));
        h.settle();
        let tips = |h: &Harness| {
            h.app
                .scene
                .supports
                .iter()
                .filter(|s| s.parent_tip_id.is_none())
                .count()
        };
        let plain = tips(&h);
        h.agent_ok(
            "click",
            json!({"name": "Closer supports under large flat overhangs"}),
        );
        // Bracing is on by default.
        assert!(h.app.supports.auto.brace_tall);
        h.agent_ok(
            "set_value",
            json!({"name": "Brace supports taller than", "value": 15}),
        );
        let a = &h.app.supports.auto;
        assert!(a.reinforce && a.brace_tall && a.brace_above_mm == 15.0);
        // The settings apply live: the automatic supports are placed
        // again without another click.
        h.settle();
        let s = &h.app.scene.supports;
        let braces = s
            .iter()
            .filter(|s| s.parent_tip_id.is_some() && s.parent_base_id.is_some())
            .count();
        assert!(braces > 0, "{} supports", s.len());
        assert!(tips(&h) > plain, "{plain} -> {}", tips(&h));
    }

    #[test]
    fn add_shapes_and_text_from_the_file_menu() {
        let mut h = Harness::new();
        h.menu("File");
        h.click("Add shape or text…");
        assert!(h.app.add_shape.open);
        h.click("Sphere");
        h.click("Add to the plate");
        h.click("Text");
        assert!(
            h.has("Letter height") && h.has("Base plate"),
            "{:?}",
            h.labels()
        );
        h.click("Add to the plate");
        let names: Vec<&str> = h
            .app
            .scene
            .objects
            .iter()
            .map(|o| o.name.as_str())
            .collect();
        assert_eq!(names, ["Sphere", "Text"]);
        // Side by side, not on top of each other.
        let b: Vec<_> = h
            .app
            .scene
            .objects
            .iter()
            .map(|o| o.world_mesh().bounds())
            .collect();
        assert!(
            b[0].max.x < b[1].min.x
                || b[1].max.x < b[0].min.x
                || b[0].max.y < b[1].min.y
                || b[1].max.y < b[0].min.y,
            "{b:?}"
        );
        // One undo removes the text.
        h.key(Modifiers::COMMAND, Key::Z);
        assert_eq!(h.app.scene.objects.len(), 1);
    }

    #[test]
    fn shapes_and_text_can_be_changed_after_adding() {
        use serde_json::json;
        let mut h = Harness::new();
        h.menu("File");
        h.click("Add shape or text…");
        h.agent_ok("set_value", json!({"name": "Width", "value": 30}));
        h.click("Add to the plate");
        let id = h.app.scene.objects[0].id;
        let at = |h: &Harness| {
            let b = h.app.scene.object(id).unwrap().world_mesh().bounds();
            ([b.center().x, b.center().y], b.size().x)
        };
        let (place, width) = at(&h);
        assert!((width - 30.0).abs() < 1e-6, "{width}");

        // Shift+F2 on the selected cube: the window opens on its settings.
        h.key(Modifiers::SHIFT, Key::F2);
        assert!(
            h.has("Edit shape or text") && h.has("Update the model"),
            "{:?}",
            h.labels()
        );
        h.click("Sphere");
        h.agent_ok("set_value", json!({"name": "Diameter", "value": 12}));
        h.click("Update the model");
        let o = h.app.scene.object(id).unwrap();
        assert_eq!((h.app.scene.objects.len(), o.name.as_str()), (1, "Sphere"));
        assert_eq!(o.shape.as_ref().unwrap().kind, rs_scene::ShapeKind::Sphere);
        // Where the cube stood.
        let (now, width) = at(&h);
        assert!((width - 12.0).abs() < 0.1, "{width}");
        assert!((now[0] - place[0]).abs() < 1e-6 && (now[1] - place[1]).abs() < 1e-6);

        // Saved with the project, and still editable once read back.
        let bytes = rs_scene::plates_to_project_bytes(std::slice::from_ref(&h.app.scene)).unwrap();
        let back = rs_scene::plates_from_project_bytes(&bytes).unwrap();
        assert_eq!(back[0].objects[0].shape, h.app.scene.objects[0].shape);

        // One undo puts the cube back.
        h.key(Modifiers::COMMAND, Key::Z);
        let o = h.app.scene.object(id).unwrap();
        assert_eq!(o.name, "Cube");
        assert!((at(&h).1 - 30.0).abs() < 1e-6);
        // A model loaded from a file is not one to edit here.
        h.app.scene.object_mut(id).unwrap().shape = None;
        h.key(Modifiers::SHIFT, Key::F2);
        let (m, warn) = h.app.message.clone().unwrap();
        assert!(warn && m.contains("Only shapes and text"), "{m}");
    }

    #[test]
    fn file_menu_opens_batch() {
        let mut h = Harness::new();
        h.menu("File");
        assert!(h.has("Batch…"), "{:?}", h.labels());
        h.click("Batch…");
        assert!(h.app.batch.open);
        assert!(
            h.has("Add models…") && h.has("Output folder…"),
            "{:?}",
            h.labels()
        );
    }

    #[test]
    fn view_menu_skeleton_section_and_saved_views() {
        let mut h = Harness::new();
        h.add_block([20.0, 20.0, 20.0]);
        h.menu("View");
        h.click("Skeleton view");
        assert!(h.app.skeleton);

        h.menu("View");
        h.click("Section view");
        assert!(h.app.clip.on);
        assert!(h.has("Section"), "{:?}", h.labels());
        h.click("Section X");
        assert_eq!(h.app.clip.axis, 0);
        h.click_near("Close", "Section");
        assert!(!h.app.clip.on);

        h.menu("View");
        h.click("Actual size");
        assert!(h.app.actual_size);

        // Save view 1 from the menu, move the camera, recall with Option+1.
        let before = h.app.viewport.as_ref().unwrap().camera;
        h.menu("View");
        h.click("Saved views");
        h.click("Save as view 1");
        assert!(h.app.settings.prefs.saved_views[0].is_some());
        h.app.viewport.as_mut().unwrap().camera.yaw += 70.0;
        h.key(Modifiers::ALT, Key::Num1);
        let after = h.app.viewport.as_ref().unwrap().camera;
        assert!((after.yaw - before.yaw).abs() < 1e-9 && after.pitch == before.pitch);
    }

    /// The section view keeps a band between a bottom and a top cut, or
    /// with Invert everything outside it; clicks only reach what shows.
    #[test]
    fn section_view_bottom_cut_and_invert() {
        use serde_json::json;
        let mut h = Harness::new();
        let id = h.add_block([20.0, 20.0, 20.0]);
        let c = h.app.scene.object(id).unwrap().world_bounds().center();
        let v = rs_mesh::Vec3::new;
        let down = v(0.0, 0.0, -1.0);
        let from_above = v(c.x, c.y, 50.0);
        h.key(Modifiers::NONE, Key::PageDown);
        assert!(h.app.clip.on && h.app.clip.from_mm == f64::NEG_INFINITY);
        h.agent_ok("set_value", json!({"name": "Section", "value": 15}));
        h.agent_ok("set_value", json!({"name": "Section bottom", "value": 5}));
        assert_eq!((h.app.clip.from_mm, h.app.clip.at_mm), (5.0, 15.0));
        // Only the inside of the band shows: the ray meets no face there.
        assert!(h.app.pick(from_above, down).is_none());
        h.agent_ok("click", json!({"name": "Invert section"}));
        assert!(h.app.clip.invert);
        // Inverted: the top face shows again.
        let (hit, p, _) = h.app.pick(from_above, down).expect("top face");
        assert_eq!(hit, id);
        assert!((p.z - 20.0).abs() < 1e-6, "{p:?}");
        // Option+PgUp raises the bottom cut; the top cut never goes under it.
        h.key(Modifiers::ALT, Key::PageUp);
        assert_eq!(h.app.clip.from_mm, 6.0);
        h.agent_ok("set_value", json!({"name": "Section", "value": 3}));
        assert_eq!((h.app.clip.from_mm, h.app.clip.at_mm), (3.0, 3.0));
        // Down to the bottom: no bottom cut. A new axis starts without one.
        h.agent_ok("set_value", json!({"name": "Section bottom", "value": 0}));
        assert_eq!(h.app.clip.from_mm, f64::NEG_INFINITY);
        h.agent_ok("set_value", json!({"name": "Section bottom", "value": 2}));
        h.agent_ok("click", json!({"name": "Section X"}));
        assert_eq!(h.app.clip.from_mm, f64::NEG_INFINITY);
    }

    /// The section view's cut across Z shows the pixels the printer lights
    /// there, sliced in the background as the cut moves.
    #[test]
    fn section_view_shows_the_printed_pixels() {
        use serde_json::json;
        let mut h = Harness::new();
        let id = h.add_block([12.0, 8.0, 6.0]);
        let o = h.app.scene.object(id).unwrap().world_bounds();
        h.key(Modifiers::NONE, Key::PageDown);
        h.agent_ok("set_value", json!({"name": "Section", "value": 2}));
        h.agent_ok("click", json!({"name": "Section pixels"}));
        assert!(h.app.pixel_perfect);
        h.agent_ok("wait_until_idle", json!({}));
        h.settle();
        let m = h.app.section_pixels.mesh_at(2.0).expect("pixels at 2 mm");
        let (lo, hi) = (m.bounds().min, m.bounds().max);
        for (a, b) in [
            (lo.x, o.min.x),
            (hi.x, o.max.x),
            (lo.y, o.min.y),
            (hi.y, o.max.y),
        ] {
            assert!((a - b).abs() < 0.05, "{a} vs {b}");
        }
        assert!((lo.z - 2.0).abs() < 0.02, "{}", lo.z);
        let drawn = |h: &mut Harness| {
            h.app
                .draw_items()
                .into_iter()
                .any(|d| d.color == color::LAYER_PIXELS)
        };
        assert!(drawn(&mut h));
        // Moved up: sliced again there.
        h.agent_ok("set_value", json!({"name": "Section", "value": 4}));
        h.agent_ok("wait_until_idle", json!({}));
        h.settle();
        let m = h.app.section_pixels.mesh_at(4.0).expect("pixels at 4 mm");
        assert!((m.bounds().min.z - 4.0).abs() < 0.02);
        // Off: not drawn, and nothing more is sliced.
        h.agent_ok("set_value", json!({"name": "Section", "value": 3}));
        h.agent_ok("click", json!({"name": "Section pixels"}));
        h.settle();
        assert!(!drawn(&mut h));
        assert!(crate::jobs::running(&h.ctx).is_empty());
    }

    #[test]
    fn keyboard_shortcuts() {
        let mut h = Harness::new();
        let id = h.add_block([10.0, 10.0, 10.0]);
        h.key(Modifiers::NONE, Key::Space);
        assert!(h.app.skeleton);
        let hide = Modifiers::CTRL | Modifiers::MAC_CMD | Modifiers::COMMAND;
        h.key(hide, Key::S);
        assert!(h.app.hide_panels);
        h.key(hide, Key::S);
        assert!(!h.app.hide_panels);

        // Views: 1 = top; Cmd+2 is a support weight, not a view.
        h.key(Modifiers::NONE, Key::Num1);
        let pitch = h.app.viewport.as_ref().unwrap().camera.pitch;
        assert_eq!(pitch, 89.0);
        h.key(Modifiers::COMMAND, Key::Num2);
        assert_eq!(h.app.viewport.as_ref().unwrap().camera.pitch, 89.0);
        // Cmd+Option+2 saves, Option+2 recalls.
        h.key(Modifiers::COMMAND | Modifiers::ALT, Key::Num2);
        assert!(h.app.settings.prefs.saved_views[1].is_some());
        h.key(Modifiers::NONE, Key::Num3);
        assert_eq!(h.app.viewport.as_ref().unwrap().camera.pitch, 0.0);
        h.key(Modifiers::ALT, Key::Num2);
        assert_eq!(h.app.viewport.as_ref().unwrap().camera.pitch, 89.0);

        // Zoom.
        let d = h.app.viewport.as_ref().unwrap().camera.distance;
        h.key(Modifiers::COMMAND, Key::Equals);
        assert!(h.app.viewport.as_ref().unwrap().camera.distance < d);

        // Section view.
        h.key(Modifiers::NONE, Key::PageDown);
        assert!(h.app.clip.on);
        let at = h.app.clip.at_mm;
        h.key(Modifiers::NONE, Key::PageDown);
        assert!(h.app.clip.at_mm < at);
        h.key(Modifiers::NONE, Key::Home);
        assert!(!h.app.clip.on);

        // Duplicate in place (Option+Shift+D) and beside (Option+D).
        h.app.clear_selection();
        h.app.click_select(id, false);
        h.key(Modifiers::ALT | Modifiers::SHIFT, Key::D);
        assert_eq!(h.app.scene.objects.len(), 2);
        h.key(Modifiers::ALT, Key::D);
        assert_eq!(h.app.scene.objects.len(), 3);

        // New plate, then undo brings it back.
        h.key(Modifiers::COMMAND, Key::N);
        assert!(h.app.scene.objects.is_empty());
        h.key(Modifiers::COMMAND, Key::Z);
        assert_eq!(h.app.scene.objects.len(), 3);

        // Screens.
        h.key(Modifiers::ALT, Key::T);
        assert_eq!(h.app.screen, Screen::Prepare);
        // Option+T put the cursor in the tag name field; Esc leaves it.
        assert!(h.ctx.text_edit_focused());
        h.key(Modifiers::NONE, Key::Escape);
        h.key(Modifiers::COMMAND, Key::P);
        assert_eq!(h.app.screen, Screen::Preview);
    }

    #[test]
    fn change_a_keyboard_shortcut() {
        use crate::keymap::Action;
        let mut h = Harness::new();
        h.add_block([10.0, 10.0, 10.0]);
        h.app.keymap.open = true;
        h.settle();
        assert!(h.has("Move tool") && !h.has("Press keys…"));
        // Click Undo's key, then press Cmd+U.
        h.click_near("Cmd+Z", "Undo");
        assert_eq!(h.app.keymap.capture, Some(Action::Undo));
        assert!(h.has("Press keys…"));
        h.key(Modifiers::COMMAND, Key::U);
        assert_eq!(h.app.keymap.capture, None);
        h.app.keymap.open = false;
        let id = h.app.scene.objects[0].id;
        h.app.click_select(id, false);
        h.key(Modifiers::ALT, Key::D);
        assert_eq!(h.app.scene.objects.len(), 2);
        h.key(Modifiers::COMMAND, Key::Z);
        assert_eq!(h.app.scene.objects.len(), 2, "Cmd+Z does nothing now");
        h.key(Modifiers::COMMAND, Key::U);
        assert_eq!(h.app.scene.objects.len(), 1, "Cmd+U undoes");
        // Move tool to G.
        h.app.keymap.capture = Some(Action::Move);
        h.key(Modifiers::NONE, Key::G);
        assert_eq!(h.app.keymap.capture, None);
        assert_eq!(
            h.app
                .settings
                .prefs
                .shortcuts
                .get("move")
                .map(String::as_str),
            Some("G")
        );
        h.app.keymap.open = false;
        h.key(Modifiers::NONE, Key::T);
        assert_eq!(h.app.tool, Tool::Select, "T does nothing now");
        h.key(Modifiers::NONE, Key::G);
        assert_eq!(h.app.tool, Tool::Move);
        h.key(Modifiers::NONE, Key::R);
        assert_eq!(h.app.tool, Tool::Rotate, "other keys unchanged");
        // Esc while waiting keeps the key.
        h.app.keymap.capture = Some(Action::Rotate);
        h.key(Modifiers::NONE, Key::Escape);
        assert_eq!(
            crate::keymap::binding(&h.app.settings.prefs.shortcuts, Action::Rotate)
                .map(|c| c.text()),
            Some("R".into())
        );
    }

    #[test]
    fn model_sizes_in_inches() {
        let mut h = Harness::new();
        h.add_block([25.4, 12.7, 50.8]);
        h.settle();
        assert!(h.has("25.40 × 12.70 × 50.80 mm"), "{:?}", h.labels());
        h.app.settings.prefs.inches = true;
        h.settle();
        assert!(h.has("1.000 × 0.500 × 2.000 in"), "{:?}", h.labels());
        // The size field shows and takes inches; the model keeps mm.
        let id = h.app.scene.objects[0].id;
        let before = h.app.placements[&id].scale[0];
        assert!(h.labels().iter().any(|l| l.ends_with(" in")));
        assert_eq!(h.app.placements[&id].scale[0], before);
    }

    #[test]
    fn repair_from_the_panel() {
        let mut h = Harness::new();
        let mut m = rs_mesh::cuboid(rs_mesh::Vec3::ZERO, rs_mesh::Vec3::new(10.0, 10.0, 10.0));
        m.triangles.pop();
        let id = h.add_mesh(m);
        let open = |h: &Harness| rs_mesh::analyze(&h.app.scene.object(id).unwrap().mesh).open_edges;
        assert!(open(&h) > 0);
        h.click("Repair");
        // The button, not the card of the same name.
        h.click_near("Check and repair", "Repair settings");
        h.settle();
        assert_eq!(open(&h), 0);
        let note = h.app.model_ops.repair_note.clone().expect("a note");
        assert!(!note.2, "{note:?}");
    }

    /// Repair settings: loose specks go only when asked, the choice is
    /// remembered, and repairing on import closes an open model as it
    /// comes in.
    #[test]
    fn repair_settings_small_pieces_and_on_import() {
        let mut h = Harness::new();
        let mut m = rs_mesh::cuboid(rs_mesh::Vec3::ZERO, rs_mesh::Vec3::new(10.0, 10.0, 10.0));
        let speck = rs_mesh::cuboid(
            rs_mesh::Vec3::new(20.0, 0.0, 0.0),
            rs_mesh::Vec3::new(20.5, 0.5, 0.5),
        );
        let n = m.positions.len() as u32;
        m.positions.extend(speck.positions);
        m.triangles
            .extend(speck.triangles.iter().map(|t| t.map(|i| i + n)));
        let id = h.add_mesh(m);
        let triangles = |h: &Harness| h.app.scene.object(id).unwrap().mesh.triangles.len();
        h.click("Repair");
        h.click_near("Check and repair", "Repair settings");
        h.settle();
        assert_eq!(triangles(&h), 24, "the speck stays unless asked");
        h.click("Repair settings");
        h.click("Remove loose pieces under");
        assert!(h.app.settings.prefs.repair.remove_small);
        h.click_near("Check and repair", "Repair settings");
        h.settle();
        assert_eq!(triangles(&h), 12);
        let note = h.app.model_ops.repair_note.clone().unwrap().1;
        assert!(note.contains("1 small loose piece removed"), "{note}");
        h.app.undo();
        assert_eq!(triangles(&h), 24);

        // Repair on import.
        h.click("Repair models as they are imported");
        let dir = std::env::temp_dir().join(format!("rs-repair-import-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("open.stl");
        let mut open = rs_mesh::cuboid(rs_mesh::Vec3::ZERO, rs_mesh::Vec3::new(5.0, 5.0, 5.0));
        open.triangles.pop();
        let mut bytes = Vec::new();
        rs_mesh::io::stl::write_stl_binary(&open, &mut bytes).unwrap();
        std::fs::write(&path, bytes).unwrap();
        let ctx = h.ctx.clone();
        h.app.import_models(&ctx, vec![path]);
        h.settle();
        let imported = h
            .app
            .scene
            .objects
            .iter()
            .find(|o| o.name == "open")
            .expect("imported");
        assert_eq!(rs_mesh::analyze(&imported.mesh).open_edges, 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A model's file saved again: the app offers to reload it, and the
    /// new shape takes the old one's place (one undo brings it back).
    #[test]
    fn reload_a_model_when_its_file_changes() {
        let mut h = Harness::new();
        let dir = std::env::temp_dir().join(format!("rs-reload-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("part.stl");
        let write = |size: f64| {
            let m = rs_mesh::cuboid(rs_mesh::Vec3::ZERO, rs_mesh::Vec3::new(size, size, size));
            let mut bytes = Vec::new();
            rs_mesh::io::stl::write_stl_binary(&m, &mut bytes).unwrap();
            std::fs::write(&path, bytes).unwrap();
        };
        write(5.0);
        let ctx = h.ctx.clone();
        h.app.import_models(&ctx, vec![path.clone()]);
        h.settle();
        let id = h
            .app
            .scene
            .objects
            .iter()
            .find(|o| o.name == "part")
            .unwrap()
            .id;
        h.app.placements.get_mut(&id).unwrap().pos[0] = 12.0;
        h.app.apply_placement(id);
        let size = |h: &Harness| h.app.scene.object(id).unwrap().world_bounds().size().x;
        assert!((size(&h) - 5.0).abs() < 1e-4);

        write(8.0);
        h.app.watch.look(|_| true, true);
        assert_eq!(h.app.watch.changed, [id]);
        h.step(Vec::new());
        h.step(Vec::new());
        assert!(h.has("Model file changed"), "{:?}", h.labels());
        for _ in 0..20 {
            h.step(Vec::new());
        }
        h.picture("reload_notice");
        h.click("Reload");
        assert!((size(&h) - 8.0).abs() < 1e-4);
        assert_eq!(h.app.placements[&id].pos[0], 12.0, "it stays where it was");
        assert!(!h.has("Model file changed"));
        h.app.undo();
        assert!((size(&h) - 5.0).abs() < 1e-4);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Models saved as GLB come back the same size and place; a ZIP of
    /// models imports each.
    #[test]
    fn glb_export_and_zip_import() {
        let mut h = Harness::new();
        h.add_block([12.0, 8.0, 5.0]);
        let dir = std::env::temp_dir().join(format!("rs-glb-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let glb = dir.join("plate.glb");
        assert_eq!(
            crate::model_ops::write_models(&mut h.app, &glb, true),
            Ok(1)
        );
        let want = h.app.scene.objects[0].world_bounds();
        let mut z = rs_mesh::zip::ZipWriter::new();
        z.add("one.glb", &std::fs::read(&glb).unwrap(), false)
            .unwrap();
        z.add("two.glb", &std::fs::read(&glb).unwrap(), false)
            .unwrap();
        let zip = dir.join("pack.zip");
        std::fs::write(&zip, z.finish().unwrap()).unwrap();

        let mut h = Harness::new();
        let ctx = h.ctx.clone();
        h.app.import_models(&ctx, vec![glb, zip]);
        h.settle();
        assert_eq!(h.app.scene.objects.len(), 3);
        for o in &h.app.scene.objects {
            let s = o.world_bounds().size();
            assert!((s - want.size()).length() < 1e-3, "{} {s:?}", o.name);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn save_to_a_usb_drive() {
        let dir = std::env::temp_dir().join(format!("rs-usb-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut h = Harness::new();
        h.add_block([10.0, 10.0, 4.0]);
        h.click("2  Preview");
        h.settle();
        crate::usb::save_to(&mut h.app, "STICK", &dir);
        let file = dir.join(crate::panels::print_name(&h.app));
        assert!(file.exists(), "{:?}", h.app.message);
        assert_eq!(h.app.usb.written, Some(("STICK".to_string(), dir.clone())));
        assert!(h.app.message.as_ref().unwrap().0.starts_with("Saved"));
        // Again: a second file beside the first, not over it.
        crate::usb::save_to(&mut h.app, "STICK", &dir);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 2);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A Mango Drive shows its Wi-Fi under the export buttons, and an
    /// agent sets its network as a person does: the drive gets wifi.txt
    /// and the app keeps no copy of the password.
    #[test]
    fn a_mango_drive_takes_a_wifi_network() {
        use serde_json::json;
        let vols = std::env::temp_dir().join(format!("rs-mango-vols-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&vols);
        let drive = vols.join("MANGO");
        std::fs::create_dir_all(&drive).unwrap();
        std::fs::write(
            drive.join(".mango_drive"),
            r#"{"version":"2.0","wifiConnected":false}"#,
        )
        .unwrap();
        let mut h = Harness::new();
        h.app.usb.volumes = Some(vols.clone());
        h.add_block([6.0, 6.0, 2.0]);
        h.agent_ok("click", json!({"name": "2  Preview"}));
        h.agent_ok("wait_until_idle", json!({}));
        assert!(h.has("Mango Drive 2.0 · Wi-Fi: not connected"));
        h.agent_ok("click", json!({"name": "Set up the Wi-Fi of MANGO…"}));
        h.agent_ok(
            "set_value",
            json!({"name": "Wi-Fi network name", "value": "Workshop"}),
        );
        h.agent_ok(
            "set_value",
            json!({"name": "Wi-Fi password", "value": "test-only-value"}),
        );
        h.agent_ok("click", json!({"name": "Save to the drive"}));
        assert_eq!(
            std::fs::read_to_string(drive.join("wifi.txt")).unwrap(),
            "Workshop\ntest-only-value"
        );
        assert!(
            h.app.usb.wifi.is_none(),
            "the form and its password are gone"
        );
        let said = h.app.message.clone().unwrap();
        assert!(
            !said.1 && said.0.contains("plug it into the printer"),
            "{said:?}"
        );
        assert_eq!(
            h.app.usb.written.as_ref().map(|w| w.0.as_str()),
            Some("MANGO")
        );
        std::fs::remove_dir_all(&vols).unwrap();
    }

    /// With an export folder set, "Save to" writes there without asking,
    /// and a second save keeps the first file.
    #[test]
    fn save_to_the_export_folder_keeps_files() {
        use serde_json::json;
        let dir = std::env::temp_dir().join(format!("rs-export-dir-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut h = Harness::new();
        h.add_block([6.0, 6.0, 2.0]);
        h.agent_ok("click", json!({"name": "2  Preview"}));
        h.agent_ok("wait_until_idle", json!({}));
        h.agent_ok("click", json!({"name": "Export folder"}));
        h.agent_ok(
            "set_value",
            json!({"name": "Folder", "value": dir.display().to_string()}),
        );
        assert_eq!(
            h.app.settings.prefs.export_dir.as_deref(),
            Some(dir.as_path())
        );
        let button = format!("Save to {}", dir.file_name().unwrap().to_string_lossy());
        h.agent_ok("click", json!({"name": button}));
        h.agent_ok("wait_until_idle", json!({}));
        h.agent_ok("click", json!({"name": button}));
        h.agent_ok("wait_until_idle", json!({}));
        let mut names: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        let stem = crate::panels::print_stem(&h.app);
        assert_eq!(names, [format!("{stem} (2).goo"), format!("{stem}.goo")]);
        h.agent_ok("click", json!({"name": "Ask every time"}));
        assert!(h.app.settings.prefs.export_dir.is_none());
        assert!(!h.has(&button));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn halot_longer_makerbase_uvj_and_anycubic_zip_files() {
        use serde_json::json;
        let dir = std::env::temp_dir().join(format!("rs-cxdlp-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut h = Harness::new();
        h.app.printer = rs_core::profiles::builtin_printers()
            .into_iter()
            .find(|p| p.name == "Creality Halot One")
            .unwrap();
        h.add_block([6.0, 6.0, 1.0]);
        h.agent_ok("click", json!({"name": "2  Preview"}));
        h.agent_ok("wait_until_idle", json!({}));
        h.agent_ok("click", json!({"name": "Export folder"}));
        h.agent_ok(
            "set_value",
            json!({"name": "Folder", "value": dir.display().to_string()}),
        );
        let button = format!("Save to {}", dir.file_name().unwrap().to_string_lossy());
        h.agent_ok("click", json!({"name": button}));
        h.agent_ok("wait_until_idle", json!({}));
        let file = dir.join(format!("{}.cxdlp", crate::panels::print_stem(&h.app)));
        let data = std::fs::read(&file).unwrap_or_else(|e| panic!("{e}: {:?}", h.app.message));
        assert_eq!(&data[4..13], b"CXSW3DV2\0");
        assert_eq!(&data[15..19], &6u32.to_be_bytes(), "model code length");
        assert_eq!(&data[19..25], b"CL-60\0");
        let (body, sum) = data.split_at(data.len() - 4);
        assert_eq!(rs_formats::creality::crc(body).to_be_bytes(), sum);

        // A Longer Orange 10 gets its .lgs the same way.
        h.app.printer = rs_core::profiles::builtin_printers()
            .into_iter()
            .find(|p| p.name == "Longer Orange 10")
            .unwrap();
        h.app.changed();
        h.agent_ok("click", json!({"name": "2  Preview"}));
        h.agent_ok("wait_until_idle", json!({}));
        h.agent_ok("click", json!({"name": button}));
        h.agent_ok("wait_until_idle", json!({}));
        let file = dir.join(format!("{}.lgs", crate::panels::print_stem(&h.app)));
        let data = std::fs::read(&file).unwrap_or_else(|e| panic!("{e}: {:?}", h.app.message));
        assert_eq!(&data[..8], b"Longer3D");

        // So does an Anet N4 its .n4.
        h.app.printer = rs_core::profiles::builtin_printers()
            .into_iter()
            .find(|p| p.name == "Anet N4")
            .unwrap();
        h.app.changed();
        h.agent_ok("click", json!({"name": "2  Preview"}));
        h.agent_ok("wait_until_idle", json!({}));
        h.agent_ok("click", json!({"name": button}));
        h.agent_ok("wait_until_idle", json!({}));
        let file = dir.join(format!("{}.n4", crate::panels::print_stem(&h.app)));
        let data = std::fs::read(&file).unwrap_or_else(|e| panic!("{e}: {:?}", h.app.message));
        assert_eq!(&data[..6], b"\0\0\0\x02\0\x33", "version \"3\"");
        assert_eq!(&data[data.len() - 4..], &[0; 4]);

        // And a Uniformation GKone its .jxs zip.
        h.app.printer = rs_core::profiles::builtin_printers()
            .into_iter()
            .find(|p| p.name == "Uniformation GKone")
            .unwrap();
        h.app.changed();
        h.agent_ok("click", json!({"name": "2  Preview"}));
        h.agent_ok("wait_until_idle", json!({}));
        h.agent_ok("click", json!({"name": button}));
        h.agent_ok("wait_until_idle", json!({}));
        let file = dir.join(format!("{}.jxs", crate::panels::print_stem(&h.app)));
        let data = std::fs::read(&file).unwrap_or_else(|e| panic!("{e}: {:?}", h.app.message));
        let zip = rs_mesh::zip::ZipArchive::parse(&data).unwrap();
        assert!(zip.find("control.json").is_some() && zip.find("00000.png").is_some());

        // Any printer can be set to write Makerbase, UVJ, Vlare, Klipper,
        // Voxeldance, FlashForge, Emake3D or open OSLA files instead.
        for (id, at, start) in [
            ("mdlp", 0, &b"\0\0\0\x07MKSDLP\0"[..]),
            ("gr1", 0, b"\0\0\0\x07MKSDLP\0"),
            ("gr1v2", 0, b"V2\0\x07MKSDLP\0"),
            ("gr1v21", 0, b"V2\0\x07MKSDLP\0"),
            ("mdlpv2", 0, b"V2\0\x07MKSDLP\0"),
            ("mdlpv21", 0, b"V2.1\x07MKSDLP\0"),
            ("uvj", 0, b"PK"),
            ("osf", 4, b"\0\x04\x02"),
            ("csr", 4, b"\0\x04\x02"),
            ("klipper", 0, b"PK"),
            ("vdt", 0, b"PK"),
            ("vda", 0, b"PK"),
            ("svgx", 0, b"DLP-II 1.1\n"),
            ("qdt", 0, b"JieHe,"),
            ("osla", 0, b"OSLATiCo"),
            ("wh", 0, b"PK"),
            ("fhd", 0, b"G21;\nG91;"),
            ("wow", 0, b"G21;\nG91;"),
        ] {
            h.app.printer.file_format = id.into();
            h.app.changed();
            h.agent_ok("click", json!({"name": "2  Preview"}));
            h.agent_ok("wait_until_idle", json!({}));
            h.agent_ok("click", json!({"name": button}));
            h.agent_ok("wait_until_idle", json!({}));
            let ending = crate::print_files::format_of(&h.app.printer).ending;
            let file = dir.join(format!("{}.{ending}", crate::panels::print_stem(&h.app)));
            let data = std::fs::read(&file).unwrap_or_else(|e| panic!("{e}: {:?}", h.app.message));
            assert!(data[at..].starts_with(start), "{id}");
            // Formats sharing an ending would not overwrite it.
            std::fs::remove_file(&file).unwrap();
        }

        // Halot Mage printers get CXDLP version 4.
        h.app.printer = rs_core::profiles::builtin_printers()
            .into_iter()
            .find(|p| p.name == "Creality Halot Mage")
            .unwrap();
        h.app.changed();
        h.agent_ok("click", json!({"name": "2  Preview"}));
        h.agent_ok("wait_until_idle", json!({}));
        h.agent_ok("click", json!({"name": button}));
        h.agent_ok("wait_until_idle", json!({}));
        let file = dir.join(format!("{}.cxdlpv4", crate::panels::print_stem(&h.app)));
        let data = std::fs::read(&file).unwrap_or_else(|e| panic!("{e}: {:?}", h.app.message));
        assert!(data.starts_with(b"\0\0\0\x09CXSW3DV2\0\0\x04"));

        // Anycubic's newest printers get their zip files.
        h.app.printer = rs_core::profiles::builtin_printers()
            .into_iter()
            .find(|p| p.name == "Anycubic Photon Mono M7 Pro")
            .unwrap();
        h.app.changed();
        h.agent_ok("click", json!({"name": "2  Preview"}));
        h.agent_ok("wait_until_idle", json!({}));
        h.agent_ok("click", json!({"name": button}));
        h.agent_ok("wait_until_idle", json!({}));
        let file = dir.join(format!("{}.pwsz", crate::panels::print_stem(&h.app)));
        let data = std::fs::read(&file).unwrap_or_else(|e| panic!("{e}: {:?}", h.app.message));
        let z = rs_mesh::zip::ZipArchive::parse(&data).unwrap();
        assert!(z.find("anycubic_photon_resins.pwsp").is_some());
        assert!(z.find("layer_images/layer_0.pw0Img").is_some());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn resin_settings_from_an_exported_file() {
        let _turn = file_window_turn();
        let dir = std::env::temp_dir().join(format!("rs-resin-file-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut h = Harness::new();
        h.add_block([10.0, 10.0, 3.0]);
        h.app.resin.normal.exposure_s = 3.1;
        h.app.resin.bottom_layer_count = 5;
        h.click("2  Preview");
        h.settle();
        let file = dir.join("a.goo");
        crate::panels::write_slices(&mut h.app, &file);
        let made_with = h.app.resin.clone();
        h.app.resin.normal.exposure_s = 9.0;
        h.app.resin.bottom_layer_count = 1;
        let back = crate::settings_ui::resin_from_file(&file, &h.app.resin).unwrap();
        assert_eq!(back.normal.exposure_s, 3.1);
        assert_eq!(back.bottom_layer_count, 5);
        assert_eq!(back.bottom.exposure_s, made_with.bottom.exposure_s);
        assert_eq!(back.name, h.app.resin.name, "the name stays");
        std::fs::write(dir.join("b.goo"), b"nope").unwrap();
        assert!(crate::settings_ui::resin_from_file(&dir.join("b.goo"), &back).is_err());
        // The same settings from a CTB file, picked by an agent in the
        // file window from the Resin profile tab.
        let goo = rs_formats::goo::GooV3File::parse(&std::fs::read(&file).unwrap()).unwrap();
        let ctb = dir.join("a.ctb");
        std::fs::write(&ctb, rs_formats::chitu::ctb(&goo, 3, &|_| {}).unwrap()).unwrap();
        h.app.resin.normal.exposure_s = 9.0;
        h.app.resin.bottom_layer_count = 1;
        use serde_json::json;
        h.click("Settings");
        h.click("Print settings…");
        h.agent_ok("click", json!({"name": "Resin settings"}));
        let said = h.agent_ok("click", json!({"name": "Take settings from a print file…"}));
        assert_eq!(said["file_window"]["wants"], "one existing file", "{said}");
        h.agent_ok("answer_file_window", json!({"paths": [ctb]}));
        assert_eq!(h.app.resin.normal.exposure_s, 3.1);
        assert_eq!(h.app.resin.bottom_layer_count, 5);
        let said = h.app.settings.status.clone().unwrap();
        assert!(
            !said.1 && said.0.starts_with("Took the resin settings"),
            "{said:?}"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A model can be left solid inside while Print settings hollow the
    /// rest, by pointer and by an agent, as one undo step each.
    #[test]
    fn models_left_solid_inside_while_slicing() {
        use serde_json::json;
        let mut h = Harness::new();
        let id = h.add_block([20.0, 20.0, 10.0]);
        h.app.settings.prefs.effects.interior = rs_core::InteriorMode::Grid;
        let slice = |h: &mut Harness| {
            h.app.changed();
            let ctx = h.ctx.clone();
            crate::panels::start_slice(&mut h.app, &ctx).expect("slices");
            h.agent_ok("wait_until_idle", json!({}));
            h.settle();
            let s = h.app.sliced.as_ref().expect("sliced");
            assert_eq!(s.version, h.app.version);
            s.volume_mm3
        };
        let hollow = slice(&mut h);
        h.click("Hollow and drain holes");
        h.click("Hollow inside while slicing");
        assert!(!h.app.scene.object(id).unwrap().interior);
        let solid = slice(&mut h);
        assert!(hollow < solid * 0.8, "{hollow} vs {solid}");
        let models = h.agent_ok("get_state", json!({}))["models"].clone();
        assert_eq!(models[0]["solid_inside"], json!(true), "{models}");
        let step = h.app.history().last().unwrap().0.clone();
        assert!(step.starts_with("Hollow inside while slicing:"), "{step}");
        h.app.undo();
        assert!(h.app.scene.object(id).unwrap().interior);
        h.agent_ok("click", json!({"name": "Hollow inside while slicing"}));
        assert!(!h.app.scene.object(id).unwrap().interior);
        h.agent_ok("click", json!({"name": "Hollow inside while slicing"}));
        assert!(h.app.scene.object(id).unwrap().interior);
    }

    #[test]
    fn keep_solid_ball_placed_by_clicking_the_model() {
        let mut h = Harness::new();
        let id = h.add_block([20.0, 20.0, 20.0]);
        h.click("Hollow and drain holes");
        h.click("Keep solid");
        assert_eq!(h.app.tool, Tool::Blocker);
        // Click the middle of the block's top face in the 3-D view.
        let o = h.app.scene.object(id).unwrap();
        let bb = o.mesh.bounds_transformed(&o.transform);
        let (lo, hi) = (bb.min, bb.max);
        let top = rs_mesh::Vec3::new((lo.x + hi.x) / 2.0, (lo.y + hi.y) / 2.0, hi.z);
        let p = h.project(top);
        h.click_at(p);
        assert_eq!(
            h.app.scene.object(id).unwrap().hollow_blockers.len(),
            1,
            "click at {p:?}"
        );
        // Shift+click takes it away again.
        h.modifiers = Modifiers::SHIFT;
        h.click_at(p);
        h.modifiers = Modifiers::NONE;
        assert!(h.app.scene.object(id).unwrap().hollow_blockers.is_empty());
        // A drag across the top paints a row of solid regions, spaced.
        let y = (lo.y + hi.y) / 2.0;
        let a = h.project(rs_mesh::Vec3::new(lo.x + 3.0, y, hi.z));
        let b = h.project(rs_mesh::Vec3::new(hi.x - 3.0, y, hi.z));
        drag_from_to(&mut h, a, b);
        let n = h.app.scene.object(id).unwrap().hollow_blockers.len();
        assert!((4..=10).contains(&n), "{n} painted");
        // Shift+drag over half of it erases that half.
        h.modifiers = Modifiers::SHIFT;
        drag_from_to(&mut h, a, a + (b - a) * 0.4);
        h.modifiers = Modifiers::NONE;
        let left = h.app.scene.object(id).unwrap().hollow_blockers.len();
        assert!(left > 0 && left < n, "{left} of {n} left");
        h.click("Hollow");
        h.settle();
        assert!(h.app.scene.object(id).unwrap().hollow_inner.is_some());
    }

    /// A cube-shaped solid area, a dense lattice infill, then automatic
    /// drain holes at the pocket's floor: spaced apart, out through a side
    /// as the block stands on the plate (which would close a hole through
    /// the floor, HOLLOW-5), one undo step.
    #[test]
    fn hollow_options_and_automatic_drain_holes() {
        let mut h = Harness::new();
        let id = h.add_block([24.0, 24.0, 24.0]);
        h.click("Hollow and drain holes");
        h.click_near("Cube", "Keep solid");
        assert_eq!(h.app.hollow.blocker_shape, rs_hollow::BlockerShape::Cube);
        h.click("Infill (struts inside)");
        h.click("Dense lattice");
        assert!(h.app.hollow.infill);
        assert_eq!(
            h.app.hollow.settings().infill.unwrap().kind,
            rs_hollow::InfillType::Lattice2x
        );
        h.app.hollow.infill = false;
        h.click("Hollow");
        h.settle();
        assert!(h.app.scene.object(id).unwrap().hollow_inner.is_some());
        h.click("Add drain holes automatically");
        let holes: Vec<rs_mesh::Aabb> = h
            .app
            .scene
            .objects
            .iter()
            .filter(|o| o.kind == rs_scene::ObjectKind::Hole)
            .map(|o| o.world_bounds())
            .collect();
        assert_eq!(holes.len(), 3, "{:?}", h.app.message);
        for (k, a) in holes.iter().enumerate() {
            assert!(a.min.z > 0.5 && a.max.z < 6.0, "low through a side: {a:?}");
            for b in &holes[k + 1..] {
                let (ca, cb) = (a.center(), b.center());
                assert!(((ca.x - cb.x).powi(2) + (ca.y - cb.y).powi(2)).sqrt() >= 4.9);
            }
        }
        h.key(Modifiers::COMMAND, Key::Z);
        assert!(
            h.app
                .scene
                .objects
                .iter()
                .all(|o| o.kind != rs_scene::ObjectKind::Hole)
        );
    }

    #[test]
    fn support_weight_buttons_and_tags() {
        let mut h = Harness::new();
        support_tee(&mut h);
        let all: std::collections::BTreeSet<String> =
            h.app.scene.supports.iter().map(|s| s.id.clone()).collect();
        h.app.supports.edit.selected = all.clone();
        h.step(Vec::new());
        h.picture("supports-selected");

        // Make Heavy, then Light, then Heavy again: same as the first time.
        let start = supports_json(&h);
        h.click("Selected supports More…");
        h.click("Make Heavy");
        let heavy = supports_json(&h);
        assert!(heavy != start, "Heavy changed nothing");
        h.click("Selected supports More…");
        h.click("Make Light");
        assert!(supports_json(&h) != heavy, "Light changed nothing");
        h.click("Selected supports More…");
        h.click("Make Heavy");
        assert!(supports_json(&h) == heavy, "Heavy twice differs");

        // Option+T opens Tags with the name field focused.
        h.key(Modifiers::ALT, Key::T);
        h.type_text("chin");
        h.step(Vec::new());
        h.click("Tag selected");
        let tags = crate::support_tags::all_tags(&h.app.scene.supports);
        assert_eq!(tags.get("chin"), Some(&all.len()), "{tags:?}");
        let row = format!("chin ({})", all.len());
        assert!(h.has(&row));
        h.click("Hide chin");
        assert!(h.app.supports.edit.hidden_tags.contains("chin"));
        h.click("Show chin");
        assert!(h.app.supports.edit.hidden_tags.is_empty());
        h.app.supports.edit.selected.clear();
        h.step(Vec::new());
        h.click("Select chin");
        assert_eq!(h.app.supports.edit.selected, all);
        h.click("Remove chin");
        assert!(crate::support_tags::all_tags(&h.app.scene.supports).is_empty());
    }

    #[test]
    fn option_shift_p_branches_the_selected_supports() {
        let mut h = Harness::new();
        // Placed off the plate grid and without branching: on the grid
        // every tip under the tee's bar branches off a column already,
        // leaving none to branch.
        h.add_tee();
        h.click("1  Prepare");
        h.app.supports.auto.snap_grid = false;
        h.app.supports.auto.branches = false;
        h.click("Selected model");
        h.settle();
        let branched = |h: &Harness| {
            h.app
                .scene
                .supports
                .iter()
                .filter(|s| s.parent_base_id.is_some())
                .count()
        };
        let before = branched(&h);
        let all: std::collections::BTreeSet<String> =
            h.app.scene.supports.iter().map(|s| s.id.clone()).collect();
        // One support alone has nothing to branch off.
        h.app.supports.edit.selected = all.iter().take(1).cloned().collect();
        h.step(Vec::new());
        h.key(Modifiers::ALT | Modifiers::SHIFT, Key::P);
        assert_eq!(branched(&h), before);
        assert!(
            h.app.message.as_ref().is_some_and(|m| m.1),
            "{:?}",
            h.app.message
        );
        h.app.supports.edit.selected = all;
        h.step(Vec::new());
        // Branch is in the selection's More… menu.
        h.click("Selected supports More…");
        assert!(h.has("Branch"), "{:?}", h.labels());
        // Shut again by its own button (Escape would drop the selection).
        h.click("Selected supports More…");
        h.key(Modifiers::ALT | Modifiers::SHIFT, Key::P);
        let after = branched(&h);
        assert!(after > before, "{before} -> {after}: {:?}", h.app.message);
        // Each branch stands on a support that still exists, and undo restores.
        let ids: std::collections::HashSet<&String> =
            h.app.scene.supports.iter().map(|s| &s.id).collect();
        assert!(
            h.app
                .scene
                .supports
                .iter()
                .filter_map(|s| s.parent_base_id.as_ref())
                .all(|p| ids.contains(p))
        );
        h.key(Modifiers::COMMAND, Key::Z);
        assert_eq!(branched(&h), before);
    }

    #[test]
    fn cmd_4_gives_the_selection_the_first_saved_preset() {
        let mut h = Harness::new();
        support_tee(&mut h);
        let mut shape = rs_supports::SupportPreset::Heavy.settings();
        shape.tip = shape.tip.map(|mut t| {
            t.diameter = 0.77;
            t
        });
        h.app.support_presets.loaded = true;
        let mut values = crate::support_presets::Values::builtin(rs_supports::SupportPreset::Heavy);
        values.shape = shape.clone();
        h.app.support_presets.saved = vec![crate::support_presets::Preset {
            name: "Chunky".into(),
            values,
        }];
        let all: std::collections::BTreeSet<String> =
            h.app.scene.supports.iter().map(|s| s.id.clone()).collect();
        h.app.supports.edit.selected = all;
        h.step(Vec::new());
        // The saved preset is offered in the selection's More… menu.
        h.click("Selected supports More…");
        assert!(h.has("Make Chunky"), "{:?}", h.labels());
        h.click("Selected supports More…");
        h.key(Modifiers::COMMAND, Key::Num4);
        assert!(
            h.app
                .scene
                .supports
                .iter()
                .all(|s| s.settings.as_ref() == Some(&shape))
        );
        // No second saved preset: Cmd+5 says so and changes nothing.
        let before = supports_json(&h);
        h.key(Modifiers::COMMAND, Key::Num5);
        assert_eq!(supports_json(&h), before);
        assert!(
            h.app.message.as_ref().is_some_and(|m| m.1),
            "{:?}",
            h.app.message
        );
    }

    #[test]
    fn models_export_with_supports_or_as_loaded() {
        let mut h = Harness::new();
        support_tee(&mut h);
        let id = h.app.selected.expect("tee selected");
        let alone = h.app.scene.object(id).unwrap().mesh.triangles.len() as u32;
        let dir = std::env::temp_dir().join(format!("rs-export-ui-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let count = |name: &str, original: bool, h: &mut Harness| {
            let path = dir.join(name);
            let n = crate::model_ops::write_models(&mut h.app, &path, original).unwrap();
            let bytes = std::fs::read(&path).unwrap();
            (n, u32::from_le_bytes(bytes[80..84].try_into().unwrap()))
        };
        let (objects, tris) = count("with.stl", false, &mut h);
        assert_eq!(objects, 2, "the model and its supports");
        assert!(tris > alone * 2, "{tris} vs {alone}");
        assert_eq!(count("original.stl", true, &mut h), (1, alone));
        std::fs::remove_dir_all(&dir).ok();
    }

    /// Exported models have their drain holes cut in, as slicing cuts
    /// them: the file is watertight and the hollow opens to the outside.
    /// "As loaded" keeps the solid model.
    #[test]
    fn exported_models_have_their_drain_holes() {
        let mut h = Harness::new();
        // Round, as most prints are (a flat hollow wall can lie on the
        // hollowing grid, where its inner surface has sub-micrometre faces).
        let ball = rs_mesh::shapes::sphere(12.0, 64);
        let solid = ball.signed_volume();
        h.add_mesh(ball);
        h.app.fit_view();
        h.step(Vec::new());
        h.click("Hollow and drain holes");
        h.click("Hollow");
        h.settle();
        // A hole in the side facing the view, placed with the tool.
        h.agent_ok("click", serde_json::json!({ "name": "Place drain holes" }));
        let b = h.app.scene.objects[0].world_bounds();
        let c = b.center();
        let q = h.agent_ok(
            "point_on_screen",
            serde_json::json!({ "x": c.x, "y": b.min.y, "z": c.z }),
        );
        h.agent_ok("click", serde_json::json!({ "x": q["x"], "y": q["y"] }));
        assert!(
            h.app
                .scene
                .objects
                .iter()
                .any(|o| o.kind == rs_scene::ObjectKind::Hole),
            "{:?}",
            h.app.message
        );
        let dir = std::env::temp_dir().join(format!("rs-export-holes-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let read = |name: &str| {
            let mut all = rs_mesh::Mesh::default();
            for o in rs_mesh::load_model(dir.join(name)).unwrap() {
                all.append(&o.mesh);
            }
            rs_mesh::analyze(&all)
        };
        let path = dir.join("holes.stl");
        h.agent_ok("export_models", serde_json::json!({ "path": path }));
        let cut = read("holes.stl");
        assert!(cut.is_clean(), "{cut:?}");
        // Outside and hollow joined through the holes: one shell.
        assert_eq!(cut.components, 1, "{cut:?}");
        assert!(cut.signed_volume < solid * 0.6, "{cut:?}");
        let path = dir.join("loaded.stl");
        h.agent_ok(
            "export_models",
            serde_json::json!({ "path": path, "original": true }),
        );
        let loaded = read("loaded.stl");
        assert_eq!(loaded.components, 1);
        assert!((loaded.signed_volume - solid).abs() < 1e-3, "{loaded:?}");
        std::fs::remove_dir_all(&dir).ok();
    }

    /// A hollowed box with automatic drain holes exports sealed. Its holes
    /// sit at the pocket's corners, where their ends cross walls of many
    /// tiny faces; a few edges there may be shared by four triangles (see
    /// `rs_mesh::subtract`), which leaves the file sealed and slicing the same.
    #[test]
    fn box_with_automatic_drain_holes_exports_clean() {
        let mut h = Harness::new();
        h.add_block([24.0, 24.0, 24.0]);
        h.click("Hollow and drain holes");
        h.click("Hollow");
        h.settle();
        h.click("Add drain holes automatically");
        let dir = std::env::temp_dir().join(format!("rs-export-box-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("box.stl");
        h.agent_ok("export_models", serde_json::json!({ "path": path }));
        let mut all = rs_mesh::Mesh::default();
        for o in rs_mesh::load_model(&path).unwrap() {
            all.append(&o.mesh);
        }
        let r = rs_mesh::analyze(&all);
        assert_eq!(r.open_edges, 0, "{r:?}");
        assert_eq!(r.degenerate_triangles, 0, "{r:?}");
        assert_eq!(r.duplicate_triangles, 0, "{r:?}");
        assert_eq!(r.inconsistent_edges, 0, "{r:?}");
        assert!(r.non_manifold_edges <= 16, "{r:?}");
        assert_eq!(r.components, 1, "{r:?}");
        assert!(r.signed_volume < 24.0f64.powi(3) * 0.6, "{r:?}");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn resin_slow_section_switch() {
        let mut h = Harness::new();
        h.app.resin.lift_retract_enabled = true;
        h.app.resin.two_stage_motion = false;
        h.click("Settings");
        h.click("Resin settings…");
        // Below the main settings, in the window's own scrolled list.
        h.agent_ok("click", serde_json::json!({ "name": "Advanced" }));
        h.agent_ok("click", serde_json::json!({ "name": "Lift and retract" }));
        // Scroll the window's own list down to the switch.
        let at = h.find("Main settings").unwrap().center();
        for _ in 0..4 {
            h.step(vec![
                Event::PointerMoved(at),
                Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: Vec2::new(0.0, -200.0),
                    phase: egui::TouchPhase::Move,
                    source: egui::MouseWheelSource::Unknown,
                    modifiers: Modifiers::NONE,
                },
            ]);
        }
        h.settle();
        h.picture("slow-section-before");
        h.agent_ok("click", serde_json::json!({ "name": "Slow section" }));
        assert_eq!(
            h.app.resin.slow_section,
            Some(rs_core::SlowSection::default()),
            "{:?}",
            h.labels()
        );
        assert!(
            h.has("Up to") && h.has("Light-off delay"),
            "{:?}",
            h.labels()
        );
        // Two-stage motion hides it: it is used only with one-stage
        // moves.
        h.app.resin.two_stage_motion = true;
        h.step(Vec::new());
        assert!(!h.has("Slow section"));
    }

    #[test]
    fn resin_changes_by_height() {
        let mut h = Harness::new();
        h.click("Settings");
        h.click("Resin settings…");
        // Below the main settings, in the window's own scrolled list.
        h.agent_ok("click", serde_json::json!({ "name": "Advanced" }));
        h.agent_ok("click", serde_json::json!({ "name": "Changes by height" }));
        let at = h.find("Main settings").unwrap().center();
        for _ in 0..4 {
            h.step(vec![
                Event::PointerMoved(at),
                Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: Vec2::new(0.0, -200.0),
                    phase: egui::TouchPhase::Move,
                    source: egui::MouseWheelSource::Unknown,
                    modifiers: Modifiers::NONE,
                },
            ]);
        }
        h.settle();
        h.click("Add a change by height");
        h.click("Add a change by height");
        let r = &h.app.resin.height_ranges;
        assert_eq!(r.len(), 2, "{:?}", h.labels());
        assert_eq!((r[0].from_mm, r[1].from_mm), (10.0, 20.0));
        assert_eq!(r[0].exposure_s, h.app.resin.normal.exposure_s);
        // The change's own Remove (the panel behind has others).
        h.click_near("Remove", "Add a change by height");
        assert_eq!(h.app.resin.height_ranges.len(), 1);

        // Any other normal-layer setting can change from there up too.
        use rs_core::RangeSetting as S;
        use serde_json::json;
        h.click("Also change…");
        h.click("Rest after lift");
        let rest = h.app.resin.normal.wait_after_lift_s;
        let changes = &h.app.resin.height_ranges[0].changes;
        assert_eq!(
            changes.get(&S::RestAfterLift),
            Some(&rest),
            "{:?}",
            h.labels()
        );
        h.agent_ok(
            "set_value",
            json!({"name": "Rest after lift", "value": 4.5}),
        );
        let changes = &h.app.resin.height_ranges[0].changes;
        assert_eq!(changes.get(&S::RestAfterLift), Some(&4.5));
        h.click("Stop changing Rest after lift");
        assert!(h.app.resin.height_ranges[0].changes.is_empty());
    }

    #[test]
    fn a_typed_printer_address_is_read_and_a_wrong_one_is_shown_in_full() {
        use crate::printer_ui::parse_ip;
        let ip: std::net::IpAddr = "192.168.1.239".parse().unwrap();
        assert_eq!(parse_ip(" 192.168.1.239 "), Some(ip));
        assert_eq!(parse_ip("192.168.1. 239"), Some(ip));
        assert_eq!(parse_ip("http://192.168.1.239/"), Some(ip));
        // The address typed again after the one already in the box.
        let doubled = "192.168.1192.168.1.239";
        assert_eq!(parse_ip(doubled), None);

        let mut h = Harness::new();
        h.app.screen = Screen::Printer;
        // The box is wide enough to show the longest address whole.
        h.app.printer_ui.ip_text = "255.255.255.255".into();
        h.step(Vec::new());
        let (_, text, clip) = h
            .texts()
            .into_iter()
            .find(|(t, _, _)| t == "255.255.255.255")
            .expect("the address box");
        assert!(clip.contains_rect(text), "{text:?} cut by {clip:?}");

        h.app.printer_ui.ip_text = doubled.into();
        h.step(Vec::new());
        h.click("Connect");
        let (said, error) = h.app.printer_ui.message.clone().expect("a message");
        assert!(error && said.contains(doubled), "{said}");
        assert!(h.app.printer_ui.selected.is_none());
        // Typing in the box clears the complaint.
        let (_, at, _) = h
            .texts()
            .into_iter()
            .find(|(t, _, _)| t == doubled)
            .expect("the address box");
        h.click_at(at.center());
        h.type_text("1");
        assert!(h.app.printer_ui.message.is_none());
        // The click selected the whole address: the key replaced it.
        assert_eq!(h.app.printer_ui.ip_text, "1");

        // The reported case: the box holds the address in use, and it is
        // clicked and typed again. It then holds the address once.
        h.app.printer_ui.ip_text = "192.168.1.239".into();
        h.ctx.memory_mut(|m| m.stop_text_input());
        h.step(Vec::new());
        let (_, at, _) = h
            .texts()
            .into_iter()
            .find(|(t, _, _)| t == "192.168.1.239")
            .expect("the address box");
        h.click_at(at.center());
        h.type_text("192.168.1.239");
        assert_eq!(h.app.printer_ui.ip_text, "192.168.1.239");
    }

    #[test]
    fn a_file_just_sent_can_be_started_after_asking() {
        use crate::printer_ui::Control;
        let mut h = Harness::new();
        // A documentation address (RFC 5737): nothing here talks to it.
        h.app.printer_ui.selected = Some("192.0.2.1".parse().unwrap());
        h.app.printer_ui.status = Some(rs_printer::PrinterStatus::parse(
            &serde_json::json!({ "CurrentStatus": [0] }),
        ));
        h.app.printer_ui.just_sent = Some("part.goo".into());
        h.app.screen = Screen::Printer;
        h.step(Vec::new());
        // Not listed yet: the button waits.
        h.click("Start printing it…");
        assert!(h.app.printer_ui.confirm.is_none());
        h.app.printer_ui.files = vec![rs_printer::FileEntry::parse(
            &serde_json::json!({ "name": "/local/part.goo", "type": 1 }),
        )];
        h.step(Vec::new());
        h.click("Start printing it…");
        // Only the confirmation opens; nothing is sent.
        assert_eq!(
            h.app.printer_ui.confirm,
            Some(Control::Start("/local/part.goo".into()))
        );
        assert!(h.app.printer_ui.just_sent.is_none());
    }

    #[test]
    fn settings_mask_and_anti_aliasing() {
        let mut h = Harness::new();
        h.click("Settings");
        h.click("Resin settings…");
        assert!(h.app.settings.open);
        h.click("Printer settings");
        h.click("Screen mask");
        h.agent_ok("click", serde_json::json!({ "name": "Use the mask" }));
        assert!(h.app.printer.lcd_mask.enabled);
        assert!(
            h.has("The brightest area gets 100 % of its light"),
            "{:?}",
            h.labels()
        );

        h.click("Image quality settings");
        h.click("x8");
        assert_eq!(
            h.app.settings.prefs.effects.anti_aliasing,
            rs_core::AntiAliasing::X8
        );
        h.click("Use HD");
        assert!(h.app.settings.prefs.effects.hd_anti_aliasing);
        h.picture("settings-image-quality");
        // The window opens clear of the menu bar.
        let menu = h.find("OffGrid Slicer").unwrap();
        let title = h.find("Print settings").unwrap();
        assert!(title.top() > menu.bottom(), "{title:?} vs {menu:?}");
    }

    /// A printer reading SL1 files gets a Vat tilt group: the tilt speed and
    /// the large-layer share, set by pointer or agent; other printers none.
    #[test]
    fn sl1_vat_tilt_in_printer_settings() {
        use serde_json::json;
        let mut h = Harness::new();
        h.click("Settings");
        h.click("Resin settings…");
        h.click("Printer settings");
        assert!(!h.has("Vat tilt"));
        h.app.printer.file_format = "sl1".into();
        h.step(Vec::new());
        // Scroll the window's own list down to the group.
        let at = h.find("Print file").unwrap().center();
        h.step(vec![
            Event::PointerMoved(at),
            Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: Vec2::new(0.0, -200.0),
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Unknown,
                modifiers: Modifiers::NONE,
            },
        ]);
        h.settle();
        h.click("Vat tilt");
        // And on to the opened group.
        let at = h.find("Print file").unwrap().center();
        h.step(vec![
            Event::PointerMoved(at),
            Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: Vec2::new(0.0, -200.0),
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Unknown,
                modifiers: Modifiers::NONE,
            },
        ]);
        h.settle();
        h.click("Slow tilt");
        h.agent_ok("set_value", json!({"name": "Slow tilt above", "value": 35}));
        assert_eq!(
            h.app.printer.sl1_tilt,
            rs_core::Sl1Tilt {
                speed: rs_core::TiltSpeed::Slow,
                area_fill_pct: 35.0
            }
        );
        h.agent_ok("click", json!({"name": "High viscosity tilt"}));
        assert_eq!(
            h.app.printer.sl1_tilt.speed,
            rs_core::TiltSpeed::HighViscosity
        );
        // Several bottom layers: the Export step says how an SL1 does them.
        h.app.resin.bottom_layer_count = 4;
        h.app.resin.transition_layer_count = 3;
        let said = crate::panels::export_checks(&mut h.app);
        assert!(
            said.iter()
                .any(|s| s.contains("fades to the normal one over 6 layers")),
            "{said:?}"
        );
    }

    /// The inside patterns are picked and sized from Image quality, by
    /// pointer and by an agent alike.
    #[test]
    fn hollow_inside_patterns_from_settings() {
        use serde_json::json;
        let mut h = Harness::new();
        h.click("Settings");
        h.click("Resin settings…");
        h.click("Image quality settings");
        h.click("Lattice");
        assert_eq!(
            h.app.settings.prefs.effects.interior,
            rs_core::InteriorMode::Lattice
        );
        h.agent_ok("click", json!({"name": "Gyroid"}));
        h.agent_ok("set_value", json!({"name": "Inside spacing", "value": 4}));
        h.agent_ok("set_value", json!({"name": "Inside wall", "value": 0.6}));
        let e = &h.app.settings.prefs.effects;
        assert_eq!(e.interior, rs_core::InteriorMode::Gyroid);
        assert_eq!((e.infill_pitch_um, e.infill_line_um), (4000, 600));
        h.click("Diagonal walls");
        assert_eq!(
            h.app.settings.prefs.effects.interior,
            rs_core::InteriorMode::Diagonal
        );
        h.click("Solid");
        assert!(!h.has("Inside spacing"));
    }

    /// A printer reading CWS files gets a G-code section: an agent fills it
    /// from the built-in G-code and changes the start; a GOO printer has none.
    #[test]
    fn printer_gcode_templates_are_edited() {
        let mut h = Harness::new();
        h.click("Settings");
        h.click("Resin settings…");
        h.click("Printer settings");
        assert!(!h.has("G-code"), "a GOO printer writes no G-code");
        h.app.printer.file_format = "cws".into();
        h.step(Vec::new());
        // Scroll the window's own list down to the group.
        let at = h.find("Print file").unwrap().center();
        h.step(vec![
            Event::PointerMoved(at),
            Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: Vec2::new(0.0, -200.0),
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Unknown,
                modifiers: Modifiers::NONE,
            },
        ]);
        h.settle();
        h.click("G-code");
        h.agent_ok(
            "click",
            serde_json::json!({ "name": "Start from the built-in G-code" }),
        );
        let t = &h.app.printer.gcode;
        assert!(t.layer.contains("[[exposureTime]]") && t.start.contains("G28"));
        h.agent_ok(
            "set_value",
            serde_json::json!({ "name": "G-code Start", "value": "G28 ; home first" }),
        );
        assert_eq!(h.app.printer.gcode.start, "G28 ; home first");
        h.picture("printer-gcode");
        h.agent_ok(
            "click",
            serde_json::json!({ "name": "Use the built-in G-code" }),
        );
        assert!(h.app.printer.gcode.is_empty());
    }

    /// Settings can be backed up and restored from the Settings menu, and a
    /// profile can be shared as a file from the print settings window.
    #[test]
    fn settings_backup_and_profile_sharing_are_offered() {
        let mut h = Harness::new();
        h.click("Settings");
        assert!(h.has("Back up settings…") && h.has("Restore settings…"));
        h.click("Print settings…");
        h.step(Vec::new());
        assert!(h.has("Export…") && h.has("Import…"), "{:?}", h.labels());
    }

    /// An agent sets up a printer of another make (here a stand-in Mango OS
    /// printer on this computer), slices for an Anycubic Photon Mono X and
    /// sends the plate, all through the controls a person uses. Nothing is
    /// printed: the file is only put on the printer.
    #[test]
    fn agent_sends_to_a_printer_of_another_make() {
        use serde_json::json;
        use std::io::{BufRead, BufReader, Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let (tx, rx) = std::sync::mpsc::channel::<(String, Vec<u8>)>();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { break };
                let mut r = BufReader::new(stream.try_clone().unwrap());
                let mut line = String::new();
                r.read_line(&mut line).unwrap();
                let mut len = 0usize;
                loop {
                    let mut h = String::new();
                    r.read_line(&mut h).unwrap();
                    if h.trim().is_empty() {
                        break;
                    }
                    if let Some(v) = h.to_ascii_lowercase().strip_prefix("content-length:") {
                        len = v.trim().parse().unwrap();
                    }
                }
                let mut body = vec![0; len];
                r.read_exact(&mut body).unwrap();
                let reply = if line.starts_with("POST /api/file") {
                    r#"{"status":"ok","payload":{"id":7}}"#
                } else {
                    r#"{"status":"ok","payload":{"config":{"name":"Bench printer"}}}"#
                };
                let _ = write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}",
                    reply.len()
                );
                let _ = tx.send((line, body));
            }
        });
        let mut h = Harness::new();
        h.add_tee();
        h.app.printer.file_format = "pwmx".into();
        h.agent_ok("click", json!({"name": "3D Printer"}));
        h.agent_ok("click", json!({"name": "Make"}));
        h.agent_ok("click", json!({"name": "Mango OS"}));
        h.agent_ok(
            "set_value",
            json!({"name": "Network printer IP address", "value": addr.to_string()}),
        );
        assert_eq!(h.app.settings.prefs.network_printer.brand, "mangoos");
        h.agent_ok(
            "click",
            json!({"name": "Other network printers Open the printer's web page"}),
        );
        let said = &h.app.message.as_ref().unwrap().0;
        assert_eq!(*said, format!("Opened http://{addr}/ in the browser"));
        h.agent_ok("click", json!({"name": "Check this printer"}));
        h.agent_ok("wait_until_idle", json!({}));
        let (checked, _) = rx.recv().unwrap();
        assert!(checked.starts_with("GET /api/db"), "{checked}");
        let said = &h.app.net.status.as_ref().unwrap().0;
        assert!(said.contains("Bench printer"), "{said}");

        h.agent_ok("click", json!({"name": "2  Preview"}));
        h.agent_ok("wait_until_idle", json!({}));
        h.agent_ok("click", json!({"name": "Send to Mango OS printer"}));
        h.agent_ok("wait_until_idle", json!({}));
        let (sent, body) = rx.recv().unwrap();
        assert!(sent.starts_with("POST /api/file"), "{sent}");
        let at = body.windows(8).position(|w| w == b"ANYCUBIC");
        assert!(at.is_some(), "no Photon file in the upload");
        let said = &h.app.net.status.as_ref().unwrap();
        assert!(!said.1 && said.0.contains(".pwmx"), "{said:?}");
        let noted = &h.app.journal.entries[0];
        assert!(noted.file.ends_with(".pwmx") && noted.place == addr.to_string());
    }

    /// How files reach the printer is the printer profile's choice, not the
    /// file format's: an Elegoo printer reading CTB files still sends over
    /// Elegoo's protocol, and a GOO printer can opt out of it.
    #[test]
    fn the_printer_profile_picks_how_files_are_sent() {
        use serde_json::json;
        let mut h = Harness::new();
        h.add_tee();
        h.app.printer.file_format = "ctb".into();
        h.agent_ok("click", json!({"name": "2  Preview"}));
        h.agent_ok("wait_until_idle", json!({}));
        assert!(!h.has("Send wirelessly to 3D printer"));
        h.click("Settings");
        h.click("Print settings…");
        h.step(Vec::new());
        h.click("Printer settings");
        h.click("By its print file");
        h.click("Elegoo (SDCP)");
        assert_eq!(h.app.printer.network, rs_core::Network::Elegoo);
        h.key(egui::Modifiers::NONE, egui::Key::Escape);
        h.agent_ok("click", json!({"name": "2  Preview"}));
        h.agent_ok("wait_until_idle", json!({}));
        assert!(h.has("Send wirelessly to 3D printer"));

        h.app.printer.file_format = "goo".into();
        h.app.printer.network = rs_core::Network::Other;
        h.step(Vec::new());
        assert!(!h.has("Send wirelessly to 3D printer"));
        let p = rs_core::PrinterProfile::from_json(
            std::path::Path::new("bench.json"),
            r#"{"resolution_x":10,"resolution_y":10,"size_x_mm":1,"size_y_mm":1,
                "size_z_mm":1,"network":"elegoo"}"#,
        )
        .unwrap();
        assert_eq!(p.network, rs_core::Network::Elegoo);
    }

    /// A resin profile is named by what it is and the printer it is for,
    /// never by a typed name; once a print proves it, its settings stay as
    /// they are until unlocked, and the Export step warns when it is used
    /// on another printer or changed for a print.
    #[test]
    fn resin_profiles_are_named_by_resin_and_printer_and_proven_ones_stay() {
        use serde_json::json;
        let dir = std::env::temp_dir().join(format!("rs-proven-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(&dir).unwrap();
        let mut h = Harness::new();
        h.app.settings = crate::settings_ui::SettingsUi::new(Some(dir.clone()));
        crate::settings_ui::startup(&mut h.app);
        h.click("Settings");
        h.click("Print settings…");
        h.step(Vec::new());
        h.agent_ok("click", json!({"name": "Advanced"}));
        h.agent_ok("click", json!({"name": "Name"}));
        h.agent_ok(
            "set_value",
            json!({"name": "Resin name", "window": "Print settings", "value": "Tough"}),
        );
        h.click("Save as…");
        let name = "Elegoo Tough Black 50 µm, Elegoo Saturn 4 Ultra";
        h.click(&format!("Save as {name}"));
        let file = dir
            .join("resins")
            .join(rs_core::profiles::file_name_for(name));
        let saved = rs_core::ResinProfile::load(&file).unwrap();
        assert_eq!(saved.printer, "Elegoo Saturn 4 Ultra");
        assert!(saved.proven.is_none());

        h.click("Mark as proven");
        assert!(rs_core::ResinProfile::load(&file).unwrap().proven.is_some());
        assert!(
            h.labels()
                .iter()
                .any(|l| l.starts_with("Proven by a good print on")),
            "{:?}",
            h.labels()
        );
        let state = h.agent_ok("get_state", json!({}));
        assert_eq!(state["resin"], name);
        assert!(state["resin_proven"]["on"].is_string(), "{state}");

        // Changed for a print: Save leaves the proven file alone, and the
        // Export step says so; Save as cannot replace it either.
        let exposure = h.app.resin.normal.exposure_s;
        h.app.resin.normal.exposure_s = exposure + 1.0;
        h.step(Vec::new());
        h.click("Save");
        assert_eq!(
            rs_core::ResinProfile::load(&file)
                .unwrap()
                .normal
                .exposure_s,
            exposure
        );
        let warned = |h: &mut Harness, what: &str| {
            crate::panels::export_checks(&mut h.app)
                .iter()
                .any(|w| w.contains(what))
        };
        assert!(warned(&mut h, "proven settings"));
        h.click("Save as…");
        assert!(h.has(&format!(
            "{name} is proven by a good print: unlock it before replacing it"
        )));
        h.click("Cancel");
        h.click("Back to your saved values");

        // Used on another printer, the Export step warns.
        h.app.printer.name = "Elegoo Mars 5".into();
        assert!(warned(
            &mut h,
            "is set up for the Elegoo Saturn 4 Ultra, not the Elegoo Mars 5"
        ));
        h.app.printer.name = "Elegoo Saturn 4 Ultra".into();
        assert!(crate::panels::export_checks(&mut h.app).is_empty());

        h.click("Unlock…");
        h.click("Unlock");
        assert!(rs_core::ResinProfile::load(&file).unwrap().proven.is_none());
        std::fs::remove_dir_all(&dir).ok();
    }

    /// A plate that cannot be sliced (here an invalid resin profile) is
    /// tried once: the Export step says why and the app is idle, rather
    /// than slicing again every frame. A change slices again.
    #[test]
    fn a_failed_slice_waits_for_a_change() {
        use serde_json::json;
        let mut h = Harness::new();
        h.add_block([6.0, 6.0, 2.0]);
        let lift = h.app.resin.normal.lift_mm;
        h.app.resin.normal.lift_mm = lift + 1.0;
        h.app.changed();
        h.agent_ok("click", json!({"name": "2  Preview"}));
        let s = h.agent_ok("wait_until_idle", json!({}));
        assert!(s.get("busy").is_none(), "{s}");
        let said = h.app.message.clone().unwrap();
        assert!(said.1 && said.0.contains("lift_speed_mm_min"), "{said:?}");
        for _ in 0..5 {
            h.step(Vec::new());
            assert!(h.app.slice_job.is_none(), "not tried again on its own");
        }
        h.app.resin.normal.lift_mm = lift;
        h.app.changed();
        h.agent_ok("wait_until_idle", json!({}));
        h.settle();
        assert!(h.app.sliced.is_some(), "{:?}", h.app.message);
    }

    /// Printing over USB, as an agent does it: the port, speed and printer
    /// screen are picked from their lists, the test image goes on and off,
    /// and the plate prints after the confirmation on a stand-in printer (a
    /// pseudo-terminal answering `ok`). A pause holds before the next
    /// layer; every layer is shown on the printer's screen, which is dark
    /// at the end.
    #[cfg(unix)]
    #[test]
    fn printing_over_usb_by_agent() {
        use serde_json::json;
        let (path, stand_in) = usb_stand_in();
        let mut h = Harness::new();
        h.app.printer = rs_core::profiles::builtin_printers()
            .into_iter()
            .find(|p| p.model_code == "wd7")
            .unwrap();
        // Quick layers: no waits, fast moves.
        // Quick layers: no waits, short fast moves.
        let r = &mut h.app.resin;
        r.bottom_layer_count = 1;
        r.transition_layer_count = 0;
        r.two_stage_motion = false;
        for st in [&mut r.bottom, &mut r.normal] {
            st.exposure_s = 0.01;
            st.light_off_delay_s = 0.0;
            st.wait_before_lift_s = 0.0;
            st.wait_after_lift_s = 0.0;
            st.wait_after_retract_s = 0.0;
            st.lift_mm = 0.1;
            st.lift2_mm = 0.0;
            st.retract2_mm = 0.0;
            st.lift_speed_mm_min = 10_000.0;
            st.retract_speed_mm_min = 10_000.0;
            st.balance_retract();
        }
        h.app.usb_print.extra_ports = vec![rs_printer::serial::PortInfo {
            path: path.clone(),
            name: "stand-in printer".into(),
        }];
        h.agent_ok("click", json!({"name": "3D Printer"}));
        h.agent_ok("click", json!({"name": "USB port"}));
        h.agent_ok("click", json!({"name": "stand-in printer"}));
        h.agent_ok("click", json!({"name": "Speed"}));
        h.agent_ok("click", json!({"name": "57600 baud"}));
        let screen = crate::usb_print::screen_labels()[0].clone();
        h.agent_ok("click", json!({"name": "Printer screen"}));
        h.agent_ok("click", json!({"name": screen}));
        let link = h.app.settings.prefs.usb.clone();
        assert_eq!(link.port, path.to_string_lossy());
        assert_eq!((link.speed, link.screen), (57_600, Some(0)));
        h.agent_ok("click", json!({"name": "Show a test image on it"}));
        assert_eq!(
            h.app.usb_print.showing,
            Some(crate::usb_print::Showing::Test)
        );
        h.agent_ok("click", json!({"name": "Hide the test image"}));
        assert_eq!(h.app.usb_print.showing, None);

        h.add_block([6.0, 6.0, 0.4]);
        h.agent_ok("click", json!({"name": "2  Preview"}));
        h.agent_ok("wait_until_idle", json!({}));
        let layers = h
            .app
            .sliced
            .as_ref()
            .unwrap_or_else(|| panic!("{:?}", h.app.message))
            .layers
            .len();
        h.agent_ok("click", json!({"name": "Print over USB…"}));
        assert!(h.has("Start printing"), "asks first");
        assert!(!crate::usb_print::printing(&h.app));
        h.agent_ok("click", json!({"name": "Start printing"}));
        assert!(crate::usb_print::printing(&h.app));
        h.agent_ok("click", json!({"name": "Pause"}));
        let mut paused_seen = false;
        let t0 = std::time::Instant::now();
        while crate::usb_print::printing(&h.app) {
            assert!(t0.elapsed().as_secs() < HANG_SECS, "the print did not end");
            h.step(Vec::new());
            let s = h.agent_ok("get_state", json!({}));
            if s["usb_print"]["doing"] == "Paused" && !paused_seen {
                paused_seen = true;
                assert_eq!(s["usb_print"]["layer"], 0, "held before the first layer");
                h.agent_ok("click", json!({"name": "Resume"}));
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(paused_seen);
        let said = h.app.usb_print.status.clone().unwrap();
        assert!(
            !said.1 && said.0.contains("has finished printing"),
            "{said:?}"
        );
        let got = stand_in.join().unwrap();
        assert!(got.iter().any(|l| l.starts_with("G28")), "{got:?}");
        let uv_on = got
            .iter()
            .filter(|l| l.starts_with("M106 S") && l != &"M106 S0")
            .count();
        assert_eq!(uv_on, layers, "one exposure per layer");
        assert!(
            got.iter().all(|l| !l.contains(';')),
            "comments are not sent"
        );

        // Stopping: paused before the first layer, then stopped after the
        // confirmation; the printer's stop G-code runs.
        let (path, stand_in) = usb_stand_in();
        h.app.settings.prefs.usb.port = path.to_string_lossy().into_owned();
        h.agent_ok("click", json!({"name": "2  Preview"}));
        h.agent_ok("click", json!({"name": "Print over USB…"}));
        h.agent_ok("click", json!({"name": "Start printing"}));
        h.agent_ok("click", json!({"name": "Pause"}));
        h.agent_ok("click", json!({"name": "Stop…"}));
        assert!(crate::usb_print::printing(&h.app), "asks first");
        h.agent_ok("click", json!({"name": "Stop printing"}));
        let t0 = std::time::Instant::now();
        while crate::usb_print::printing(&h.app) {
            assert!(
                t0.elapsed().as_secs() < 60,
                "the stop did not end the print"
            );
            h.step(Vec::new());
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let said = h.app.usb_print.status.clone().unwrap();
        assert!(!said.1 && said.0.contains("was stopped"), "{said:?}");
        let got = stand_in.join().unwrap();
        assert!(got.ends_with(&["M18".to_string()]), "{got:?}");
        assert!(
            !got.iter()
                .any(|l| l.starts_with("M106 S") && l != "M106 S0"),
            "no exposure: {got:?}"
        );
    }

    /// A pseudo-terminal standing in for a USB printer: its device path,
    /// and the lines it was sent (answering each `ok`), once the app has
    /// closed the port.
    #[cfg(unix)]
    fn usb_stand_in() -> (std::path::PathBuf, std::thread::JoinHandle<Vec<String>>) {
        use rustix::pty::{OpenptFlags, grantpt, openpt, ptsname, unlockpt};
        use std::io::{Read, Write};
        let master = openpt(OpenptFlags::RDWR | OpenptFlags::NOCTTY).unwrap();
        grantpt(&master).unwrap();
        unlockpt(&master).unwrap();
        let path = ptsname(&master, Vec::new()).unwrap();
        let path = std::path::PathBuf::from(path.to_str().unwrap());
        let mut printer = std::fs::File::from(master);
        let stand_in = std::thread::spawn(move || {
            let (mut got, mut partial) = (Vec::<String>::new(), Vec::new());
            let start = std::time::Instant::now();
            let mut buf = [0u8; 256];
            while start.elapsed().as_secs() < 120 {
                match printer.read(&mut buf) {
                    Ok(n) if n > 0 => partial.extend_from_slice(&buf[..n]),
                    // Not open yet, or closed after the print.
                    _ if got.is_empty() => {
                        std::thread::sleep(std::time::Duration::from_millis(20));
                        continue;
                    }
                    _ => break,
                }
                while let Some(end) = partial.iter().position(|&b| b == b'\n') {
                    let line: Vec<u8> = partial.drain(..=end).collect();
                    got.push(String::from_utf8_lossy(&line).trim().to_string());
                    printer.write_all(b"ok\r\n").unwrap();
                }
            }
            got
        });
        (path, stand_in)
    }

    /// Klipper and OctoPrint printers take an API key: its field shows only
    /// for them, is filled by an agent like any other, and goes with the
    /// check (here to a stand-in Moonraker on this computer).
    #[test]
    fn klipper_and_octoprint_printers_take_an_api_key() {
        use serde_json::json;
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let (mut s, _) = listener.accept().unwrap();
            let mut head = Vec::new();
            let mut b = [0u8; 1];
            while !head.ends_with(b"\r\n\r\n") && s.read(&mut b).unwrap() == 1 {
                head.push(b[0]);
            }
            let reply = r#"{"result":{"moonraker_version":"v0.9.3"}}"#;
            let _ = write!(
                s,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}",
                reply.len()
            );
            String::from_utf8_lossy(&head).into_owned()
        });
        let mut h = Harness::new();
        h.agent_ok("click", json!({"name": "3D Printer"}));
        h.agent_ok("click", json!({"name": "Make"}));
        h.agent_ok("click", json!({"name": "Mango OS"}));
        assert!(!h.has("Network printer API key"), "Mango OS has no login");
        assert!(!h.has("Nova3D"), "the list closed after the pick");
        h.agent_ok("click", json!({"name": "Make"}));
        h.agent_ok("click", json!({"name": "Klipper"}));
        assert!(h.has("Network printer API key"));
        h.agent_ok(
            "set_value",
            json!({"name": "Network printer IP address", "value": addr.to_string()}),
        );
        h.agent_ok(
            "set_value",
            json!({"name": "Network printer API key", "value": "abc123"}),
        );
        let login = &h.app.settings.prefs.network_printer;
        assert_eq!(
            (login.brand.as_str(), login.api_key.as_str()),
            ("klipper", "abc123")
        );
        h.agent_ok("click", json!({"name": "Check this printer"}));
        h.agent_ok("wait_until_idle", json!({}));
        let head = server.join().unwrap();
        assert!(head.starts_with("GET /server/info") && head.contains("X-Api-Key: abc123"));
        let said = &h.app.net.status.as_ref().unwrap();
        assert!(!said.1 && said.0.contains("Moonraker v0.9.3"), "{said:?}");
    }

    /// The end of a print is told in the status line; the desktop
    /// notification is switched off and on from the 3D Printer tab by mouse
    /// and by an agent.
    #[test]
    fn print_finished_alerts_are_shown_and_can_be_switched_off() {
        use serde_json::json;
        let mut h = Harness::new();
        h.click("3D Printer");
        assert!(h.app.settings.prefs.notify_print_done);
        h.click("Notify me when a print finishes");
        assert!(!h.app.settings.prefs.notify_print_done);
        h.agent_ok("click", json!({"name": "Notify me when a print finishes"}));
        assert!(h.app.settings.prefs.notify_print_done);
        h.app.printer_ui.ended = Some(("bracket.goo has finished printing".into(), false));
        h.step(Vec::new());
        assert_eq!(
            h.app.message.as_ref().map(|m| m.0.as_str()),
            Some("bracket.goo has finished printing")
        );
        assert!(h.app.printer_ui.ended.is_none());

        // Pushover: keys entered, then a test message (not really sent in
        // tests).
        h.agent_ok(
            "click",
            json!({"name": "Also send to my phone with Pushover"}),
        );
        let early = h.agent("click", json!({"name": "Send a test message"}));
        assert!(early.is_err(), "needs both keys first: {early:?}");
        h.agent_ok(
            "set_value",
            json!({"name": "Pushover user key", "value": "uKey"}),
        );
        h.agent_ok(
            "set_value",
            json!({"name": "Pushover API token", "value": "aTok"}),
        );
        h.agent_ok("click", json!({"name": "Send a test message"}));
        h.agent_ok("wait_until_idle", json!({}));
        h.step(Vec::new());
        let p = &h.app.settings.prefs.pushover;
        assert!(p.enabled && p.user_key == "uKey" && p.api_token == "aTok");
        assert_eq!(
            h.app.notify.status,
            Some(("Sent a test message to Pushover".into(), false))
        );
    }

    /// 3D Printer › Print over USB › Control the printer, by an agent:
    /// connect, home, move, the light, cleaning the vat (stopped by hand
    /// and on time), stirring, the levelling guide and the console; the
    /// light is turned off on disconnecting.
    #[cfg(unix)]
    #[test]
    fn controlling_a_usb_printer_by_agent() {
        use rustix::pty::{OpenptFlags, grantpt, openpt, ptsname, unlockpt};
        use serde_json::json;
        use std::io::{BufRead, Write};
        use std::time::{Duration, Instant};
        let master = openpt(OpenptFlags::RDWR | OpenptFlags::NOCTTY).unwrap();
        grantpt(&master).unwrap();
        unlockpt(&master).unwrap();
        let path =
            std::path::PathBuf::from(ptsname(&master, Vec::new()).unwrap().to_str().unwrap());
        let printer = std::fs::File::from(master);
        let stand_in = std::thread::spawn(move || {
            let mut r = std::io::BufReader::new(printer.try_clone().unwrap());
            let mut w = printer;
            let mut got = Vec::new();
            let mut line = String::new();
            while r.read_line(&mut line).is_ok_and(|n| n > 0) {
                let l = line.trim().to_string();
                let reply: &[u8] = if l == "M115" {
                    b"FIRMWARE_NAME:Stand-in\nok\n"
                } else {
                    b"ok\n"
                };
                if w.write_all(reply).is_err() {
                    break;
                }
                got.push(l);
                line.clear();
            }
            got
        });
        let mut h = Harness::new();
        h.app.usb_print.extra_ports = vec![rs_printer::serial::PortInfo {
            path: path.clone(),
            name: "stand-in printer".into(),
        }];
        h.agent_ok("click", json!({"name": "3D Printer"}));
        h.agent_ok("click", json!({"name": "USB port"}));
        h.agent_ok("click", json!({"name": "stand-in printer"}));
        let screen = crate::usb_print::screen_labels()[0].clone();
        h.agent_ok("click", json!({"name": "Printer screen"}));
        h.agent_ok("click", json!({"name": screen}));
        h.agent_ok("click", json!({"name": "Connect to the USB printer"}));
        let until = |h: &mut Harness, what: &str, done: &dyn Fn(&serde_json::Value) -> bool| {
            let start = Instant::now();
            loop {
                h.step(Vec::new());
                let s = crate::usb_control::state(&h.app).unwrap_or_default();
                if done(&s) {
                    // The state can change after the frame was drawn:
                    // draw once more so the window shows it.
                    h.step(Vec::new());
                    return s;
                }
                assert!(
                    start.elapsed() < Duration::from_secs(15),
                    "{what}: {s} {:?}",
                    h.app.usb_control.status
                );
                std::thread::sleep(Duration::from_millis(20));
            }
        };
        let idle = |s: &serde_json::Value| s["ready"] == true && s["busy"] == false;
        until(&mut h, "connected", &idle);
        assert!(h.has("Connected"));
        for b in ["Home", "Up 10 mm", "Down 0.1 mm", "Light on"] {
            h.agent_ok("click", json!({"name": b}));
            until(&mut h, b, &idle);
        }
        assert!(h.app.usb_control.light_on);
        h.agent_ok("click", json!({"name": "Light off"}));
        until(&mut h, "light off", &idle);
        assert!(!h.app.usb_control.light_on);

        h.agent_ok("click", json!({"name": "15 s"}));
        assert_eq!(
            h.app.usb_print.showing,
            Some(crate::usb_print::Showing::Clean)
        );
        let s = until(&mut h, "cleaning", &idle);
        assert!(s["cleaning_s_left"].as_f64().unwrap() > 10.0, "{s}");
        h.agent_ok("click", json!({"name": "Stop cleaning"}));
        assert_eq!(h.app.usb_print.showing, None);
        until(&mut h, "stopped", &idle);
        // A cleaning that has run its time ends by itself.
        h.agent_ok("click", json!({"name": "30 s"}));
        h.app.usb_control.cleaning = Some((Instant::now(), 30));
        let s = until(&mut h, "ended", &|s| {
            idle(s) && s["cleaning_s_left"].is_null()
        });
        assert_eq!(s["light_on"], false);
        assert_eq!(h.app.usb_print.showing, None);

        h.agent_ok("click", json!({"name": "Stir the resin"}));
        until(&mut h, "stirred", &idle);
        h.agent_ok("click", json!({"name": "Level the platform…"}));
        h.agent_ok("click", json!({"name": "Next"}));
        until(&mut h, "levelled", &idle);
        h.agent_ok("click", json!({"name": "Done"}));
        assert_eq!(h.app.usb_control.level_step, None);

        h.agent_ok(
            "set_value",
            json!({"name": "G-code to send", "value": "M115"}),
        );
        h.agent_ok("click", json!({"name": "Send"}));
        let s = until(&mut h, "console", &idle);
        let console: Vec<&str> = s["console"]
            .as_array()
            .unwrap()
            .iter()
            .map(|l| l.as_str().unwrap())
            .collect();
        assert!(
            console.ends_with(&["> M115", "< FIRMWARE_NAME:Stand-in", "< ok"]),
            "{console:?}"
        );

        h.agent_ok("click", json!({"name": "Light on"}));
        h.agent_ok("click", json!({"name": "Disconnect the USB printer"}));
        assert!(!crate::usb_control::connected(&h.app));
        let got = stand_in.join().unwrap();
        let up = format!("G1 Z10 F{}", 600);
        let mut want: Vec<&str> = vec![
            "G28 Z",
            "G91",
            &up,
            "G90",
            "G91",
            "G1 Z-0.1 F600",
            "G90",
            "M106 S255",
            "M106 S0",
            "M106 S255",
            "M106 S0",
            "M106 S255",
            "M106 S0",
            "G91",
        ];
        for _ in 0..4 {
            want.extend(["G1 Z5 F600", "G1 Z-5 F600"]);
        }
        want.extend(["G90", "G28 Z", "M115", "M106 S255", "M106 S0"]);
        assert_eq!(got, want);
    }

    /// Settings › Printer › Screen mask, measured by an agent: spots and
    /// the mask on the printer's screen, readings from a (stand-in) Mango
    /// UV sensor filling one area after another, and the mask saved as a
    /// picture the size of the printer's screen.
    #[cfg(unix)]
    #[test]
    fn measuring_the_screen_mask_by_agent() {
        let _turn = file_window_turn();
        use rustix::pty::{OpenptFlags, grantpt, openpt, ptsname, unlockpt};
        use serde_json::json;
        use std::io::{BufRead, Write};
        use std::time::{Duration, Instant};
        let master = openpt(OpenptFlags::RDWR | OpenptFlags::NOCTTY).unwrap();
        grantpt(&master).unwrap();
        unlockpt(&master).unwrap();
        let path =
            std::path::PathBuf::from(ptsname(&master, Vec::new()).unwrap().to_str().unwrap());
        let sensor = std::fs::File::from(master);
        let (send, readings) = std::sync::mpsc::channel::<&'static [u8]>();
        let stand_in = std::thread::spawn(move || {
            let mut r = std::io::BufReader::new(sensor.try_clone().unwrap());
            let mut w = sensor;
            let mut heard = Vec::new();
            let mut line = String::new();
            while r.read_line(&mut line).is_ok_and(|n| n > 0) {
                heard.push(line.trim().to_string());
                match line.trim() {
                    "whois" => w.write_all(b"MangoUVSensor\r\n").unwrap(),
                    "begin" => {
                        for bytes in readings.iter() {
                            w.write_all(bytes).unwrap();
                        }
                    }
                    "end" => break,
                    _ => {}
                }
                line.clear();
            }
            heard
        });
        let mut h = Harness::new();
        h.app.usb_print.extra_ports = vec![rs_printer::serial::PortInfo {
            path: path.clone(),
            name: "stand-in sensor".into(),
        }];
        h.app.mask_measure.look_for = Some(Duration::from_secs(3));
        h.agent_ok("click", json!({"name": "3D Printer"}));
        let screen = crate::usb_print::screen_labels()[0].clone();
        h.agent_ok("click", json!({"name": "Printer screen"}));
        h.agent_ok("click", json!({"name": screen}));
        h.agent_ok("click", json!({"name": "1  Prepare"}));
        h.click("Settings");
        h.click("Resin settings…");
        h.click("Printer settings");
        h.click("Screen mask");
        h.agent_ok("set_value", json!({"name": "Mask columns", "value": 2}));
        h.agent_ok("set_value", json!({"name": "Mask rows", "value": 1}));

        h.agent_ok(
            "click",
            json!({"name": "Show measuring spots on the printer's screen"}),
        );
        assert_eq!(
            h.app.usb_print.showing,
            Some(crate::usb_print::Showing::Spots)
        );
        let state = h.agent_ok("get_state", json!({}));
        assert_eq!(
            state["mask_measuring"]["printer_screen"], "spots",
            "{state}"
        );
        h.agent_ok(
            "click",
            json!({"name": "Show the mask on the printer's screen"}),
        );
        assert_eq!(
            h.app.usb_print.showing,
            Some(crate::usb_print::Showing::Mask)
        );
        h.agent_ok("click", json!({"name": "Hide the mask"}));
        assert_eq!(h.app.usb_print.showing, None);

        h.agent_ok("click", json!({"name": "Read with a Mango UV sensor"}));
        let until = |h: &mut Harness, what: &str, done: &dyn Fn(&App) -> bool| {
            let start = Instant::now();
            while !done(&h.app) {
                assert!(start.elapsed() < Duration::from_secs(10), "{what}");
                std::thread::sleep(Duration::from_millis(20));
                h.step(Vec::new());
            }
        };
        until(&mut h, "found", &|a| {
            crate::mask_measure::state(a).is_some_and(|s| s["sensor"] != "looking")
        });
        assert!(h.has("Area being measured: row 1 column 1"));
        send.send(b"click\r\nlevel:80\r\n").unwrap();
        until(&mut h, "first", &|a| a.mask_measure.cell == 1);
        send.send(b"level:120\r\n").unwrap();
        until(&mut h, "second", &|a| {
            a.printer.lcd_mask.readings[1] == 120.0
        });
        assert_eq!(h.app.printer.lcd_mask.readings, [80.0, 120.0]);
        assert_eq!(h.app.mask_measure.cell, 1, "the last area stays chosen");
        h.step(Vec::new());
        assert!(h.has("Area being measured: row 1 column 2"));
        assert!(
            h.has("Row 1 column 2: 120. Every area is measured: Save the printer to keep them.")
        );
        h.agent_ok("click", json!({"name": "Stop reading the sensor"}));
        drop(send);
        let heard = stand_in.join().unwrap();
        assert_eq!(heard.last().map(String::as_str), Some("end"), "{heard:?}");
        assert!(heard.contains(&"begin".to_string()));

        // A person picks an area by clicking its reading.
        h.agent_ok("click", json!({"name": "Reading, row 1 column 1"}));
        assert_eq!(h.app.mask_measure.cell, 0);
        h.agent_ok("click", json!({"name": "Next area"}));
        assert_eq!(h.app.mask_measure.cell, 1);

        let dir = std::env::temp_dir().join(format!("rs-mask-save-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let png = dir.join("mask.png");
        h.agent_ok("click", json!({"name": "Save the mask image…"}));
        h.agent_ok("answer_file_window", json!({"paths": [png]}));
        let img = image::open(&png).unwrap().to_luma8();
        let p = &h.app.printer;
        assert_eq!(img.dimensions(), (p.resolution_x, p.resolution_y));
        // The dimmer left keeps all its light; the right is dimmed to two thirds.
        let (w, y) = (img.width(), img.height() / 2);
        assert_eq!(img.get_pixel(0, y).0[0], 255);
        assert_eq!(img.get_pixel(w - 1, y).0[0], 170);

        h.agent_ok(
            "click",
            json!({"name": "Fill every area with this reading"}),
        );
        assert_eq!(h.app.printer.lcd_mask.readings, [120.0, 120.0]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Settings › Printer › Screen mask: an agent clicks "Load from a mask
    /// image…", answers the file window with a PNG, and the readings follow
    /// the image. A person can cancel a file window waiting for an agent.
    #[test]
    fn a_mask_image_is_loaded_through_the_agent_file_window() {
        let _turn = file_window_turn();
        use serde_json::json;
        let dir = std::env::temp_dir().join(format!("rs-mask-image-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let png = dir.join("mask.png");
        // Left half white, right half half grey, 4 × 2 pixels.
        let grey = [255u8, 255, 128, 128, 255, 255, 128, 128];
        std::fs::write(&png, rs_formats::png::encode_grey(4, 2, &grey, 6)).unwrap();
        let mut h = Harness::new();
        h.click("Settings");
        h.click("Resin settings…");
        h.click("Printer settings");
        h.click("Screen mask");
        h.agent_ok("set_value", json!({"name": "Mask columns", "value": 2}));
        h.agent_ok("set_value", json!({"name": "Mask rows", "value": 1}));
        let said = h.agent_ok("click", json!({"name": "Load from a mask image…"}));
        assert_eq!(said["file_window"]["wants"], "one existing file", "{said}");
        assert!(h.has("The assistant is choosing a file to open"));
        let missing = h
            .agent(
                "answer_file_window",
                json!({"paths": [dir.join("none.png")]}),
            )
            .unwrap_err();
        assert!(missing.contains("no file"), "{missing}");
        h.agent_ok("answer_file_window", json!({"paths": [png]}));
        let m = &h.app.printer.lcd_mask;
        assert!(m.enabled);
        let f = m.cell_factors();
        assert!(
            (f[0] - 1.0).abs() < 1e-9 && (f[1] - 128.0 / 255.0).abs() < 1e-9,
            "{f:?}"
        );
        assert!(crate::file_window::waiting_for_agent().is_none());

        // A person cancels one the agent left open.
        h.agent_ok("click", json!({"name": "Load from a mask image…"}));
        h.click("Cancel");
        h.step(Vec::new());
        assert!(crate::file_window::waiting_for_agent().is_none());
        assert!(!crate::file_window::is_open());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Supports › Adaptive base, by mouse and by an agent: new supports
    /// carry it, and their bases are trimmed where the model stands on the
    /// plate.
    #[test]
    fn adaptive_bases_are_switched_on_for_new_supports() {
        use serde_json::json;
        let mut h = Harness::new();
        h.add_tee();
        h.agent_ok("click", json!({"name": "1  Prepare"}));
        h.click("Adaptive base");
        assert!(h.app.supports.settings.adaptive_base);
        h.agent_ok("click", json!({"name": "Adaptive base"}));
        assert!(!h.app.supports.settings.adaptive_base);
        h.agent_ok("click", json!({"name": "Adaptive base"}));
        h.agent_ok("click", json!({"name": "Selected model"}));
        h.agent_ok("wait_until_idle", json!({}));
        let s = &h.app.scene.supports;
        assert!(!s.is_empty());
        assert!(
            s.iter()
                .all(|s| s.settings.as_ref().is_some_and(|t| t.adaptive_base))
        );
        // The tee's column stands on the plate: no support mesh reaches
        // into it near the plate.
        let meshes = crate::supports::slice_meshes(&mut h.app);
        let fused = meshes
            .iter()
            .flat_map(|m| m.positions.iter())
            .filter(|p| p[2] < 0.4 && p[0].abs() < 3.0 && p[1].abs() < 3.0)
            .count();
        assert!(
            !meshes.is_empty() && fused == 0,
            "{fused} base points inside the column"
        );
    }

    /// The print journal lists a print; a person or an agent rates it,
    /// notes the real time and a comment, takes its settings back into use
    /// and deletes it.
    #[test]
    fn print_journal_entries_are_rated_and_reused() {
        use serde_json::json;
        let mut h = Harness::new();
        h.add_tee();
        h.agent_ok("click", json!({"name": "2  Preview"}));
        h.agent_ok("wait_until_idle", json!({}));
        let printer = h.app.printer.name.clone();
        crate::journal::record(&mut h.app, "tee.goo", "/prints");
        let row = format!("tee.goo {}", h.app.journal.entries[0].date());
        h.menu("File");
        h.click("Print journal…");
        h.step(Vec::new());
        assert!(h.has("tee.goo"), "{:?}", h.labels());
        h.click(&format!("{row} 4 of 5 stars"));
        assert_eq!(h.app.journal.entries[0].rating, 4);
        h.agent_ok("click", json!({"name": format!("{row} 4 of 5 stars")}));
        assert_eq!(
            h.app.journal.entries[0].rating, 0,
            "clicking again clears it"
        );
        h.agent_ok("click", json!({"name": format!("{row} 5 of 5 stars")}));
        h.agent_ok(
            "set_value",
            json!({"name": format!("{row} Comment"), "value": "Crisp edges"}),
        );
        h.agent_ok(
            "set_value",
            json!({"name": format!("{row} Real print time"), "value": 95}),
        );
        let e = &h.app.journal.entries[0];
        assert_eq!(
            (e.rating, e.comment.as_str(), e.real_minutes),
            (5, "Crisp edges", 95)
        );
        // The plate as printed, and how it went.
        assert_eq!(e.plate.models.len(), 1, "{:?}", e.plate);
        assert!(!e.plate.fingerprint.is_empty());
        let print = e.plate.models[0].fingerprint.clone();
        assert_eq!(print.len(), 16);
        assert!(!h.has(&format!("{row} Supports broke or let go")));
        h.agent_ok("click", json!({"name": format!("{row} Failed")}));
        h.agent_ok(
            "click",
            json!({"name": format!("{row} Supports broke or let go")}),
        );
        let state = h.agent_ok("get_state", json!({}));
        let got = &state["print_journal"]["entries"][0];
        assert_eq!(
            (
                got["row"].as_str(),
                got["outcome"].as_str(),
                got["cause"].as_str()
            ),
            (Some(row.as_str()), Some("failed"), Some("supports_let_go")),
            "{got}"
        );
        assert_eq!(got["models"][0]["fingerprint"], json!(print));
        h.picture("print-journal");
        h.agent_ok("click", json!({"name": format!("{row} Printed fine")}));
        let e = &h.app.journal.entries[0];
        assert_eq!(
            (e.outcome, e.cause),
            (
                crate::journal::Outcome::Fine,
                crate::journal::Cause::NotSaid
            )
        );
        h.app.printer.name = "Something else".into();
        h.agent_ok(
            "click",
            json!({"name": format!("{row} Use this printer and resin")}),
        );
        assert_eq!(h.app.printer.name, printer);
        h.agent_ok("click", json!({"name": format!("{row} Delete entry")}));
        assert!(h.app.journal.entries.is_empty());
    }

    /// Attach: a block's side clicked, then the top of another block; the
    /// side ends up lying on that top, at the clicked point. One undo step.
    #[test]
    fn attach_a_model_onto_another() {
        use rs_mesh::Vec3;
        let mut h = Harness::new();
        let base = h.add_block([30.0, 30.0, 10.0]);
        let part = h.add_block([4.0, 6.0, 8.0]);
        h.click("Attach onto a model…");
        assert_eq!(h.app.tool, Tool::Attach);
        let b = h.app.scene.object(part).unwrap().world_bounds();
        // The middle of the part's +X side.
        let side = Vec3::new(
            b.max.x,
            (b.min.y + b.max.y) / 2.0,
            (b.min.z + b.max.z) / 2.0,
        );
        crate::attach::click(&mut h.app, part, side, Vec3::new(1.0, 0.0, 0.0));
        let top = h.app.scene.object(base).unwrap().world_bounds();
        let target = Vec3::new(top.min.x + 8.0, top.min.y + 9.0, top.max.z);
        let undo_before = h.app.history().len();
        crate::attach::click(&mut h.app, base, target, Vec3::new(0.0, 0.0, 1.0));
        h.step(Vec::new());
        assert_eq!(h.app.tool, Tool::Select);
        let now = h.app.scene.object(part).unwrap().world_bounds();
        // The 4 mm side is now its height, standing on the top at the point.
        assert!((now.min.z - top.max.z).abs() < 1e-6, "{now:?}");
        assert!((now.size().z - 4.0).abs() < 1e-6, "{now:?}");
        let c = now.center();
        assert!(
            (c.x - target.x).abs() < 1e-6 && (c.y - target.y).abs() < 1e-6,
            "{now:?}"
        );
        assert_eq!(h.app.history().len(), undo_before + 1);
        h.app.undo();
        let back = h.app.scene.object(part).unwrap().world_bounds();
        assert!((back.min.z - b.min.z).abs() < 1e-6 && (back.max.x - b.max.x).abs() < 1e-6);
    }

    /// Any model can be cut out of the others as a hole, by the Object
    /// panel (agent) or the right-click menu, and made a model again.
    #[test]
    fn a_model_becomes_a_hole_and_back() {
        let mut h = Harness::new();
        let _body = h.add_block([20.0, 20.0, 10.0]);
        let cutter = h.add_block([4.0, 4.0, 30.0]);
        h.agent_ok("click", serde_json::json!({ "name": "Cut out as a hole" }));
        h.step(Vec::new());
        let kind = |h: &Harness| h.app.scene.object(cutter).unwrap().kind;
        assert_eq!(kind(&h), rs_scene::ObjectKind::Hole);
        let steps = h.app.history();
        assert!(
            steps.iter().any(|(name, _)| name == "Make block 2 a hole"),
            "{steps:?}"
        );
        // Still selected, so the panel can turn it back.
        assert!(h.has("Cut out as a hole"), "{:?}", h.labels());
        h.click("Cut out as a hole");
        h.step(Vec::new());
        assert_eq!(kind(&h), rs_scene::ObjectKind::Model);
        h.app.undo();
        h.step(Vec::new());
        assert_eq!(kind(&h), rs_scene::ObjectKind::Hole);
    }

    /// Settings › Performance: a person clicks the quality and an agent
    /// turns on eco mode and picks the graphics card, all kept in the
    /// preferences.
    #[test]
    fn performance_settings_by_mouse_and_by_agent() {
        let mut h = Harness::new();
        h.click("Settings");
        h.click("Performance");
        h.settle();
        h.picture("performance");
        h.click("3-D view quality Low");
        h.settle();
        let p = &h.app.settings.prefs;
        assert!(!p.view_shadows && !p.view_ambient_occlusion);
        // The agent opens the menu and picks, as a person does; the menu
        // closes after each pick.
        for pick in ["Eco mode", "Graphics card Power saving"] {
            for name in ["Settings", "Performance", pick] {
                h.agent_ok("click", serde_json::json!({ "name": name }));
            }
            assert!(!h.has(pick), "the menu closed after {pick}");
        }
        h.settle();
        let p = &h.app.settings.prefs;
        assert!(p.eco_mode);
        assert_eq!(p.graphics_card, "low_power");
        h.click("Settings");
        h.click("Performance");
        h.click("Reset performance settings");
        h.settle();
        let p = &h.app.settings.prefs;
        assert!(!p.eco_mode && p.graphics_card.is_empty() && p.view_shadows);
    }

    /// Settings › Logs: a person picks how much is written, an agent does
    /// the same and reads the log; both are kept in the preferences.
    #[test]
    fn agents_read_settings_and_model_health() {
        let mut h = Harness::new();
        let v = h.agent_ok("get_settings", serde_json::json!({}));
        assert_eq!(v["printer"]["resolution_x"], 11520);
        assert_eq!(v["resin"]["normal"]["layer_height_um"], 50.0);
        let v = h.agent_ok("get_settings", serde_json::json!({"which": "resin"}));
        assert!(v.get("printer").is_none() && v.get("resin").is_some());

        // A box with one face missing: open, with one loop of 4 edges.
        let mut open = rs_mesh::cuboid(
            rs_mesh::Vec3::new(0.0, 0.0, 0.0),
            rs_mesh::Vec3::new(10.0, 10.0, 10.0),
        );
        open.triangles.truncate(10);
        let id = h.add_mesh(open);
        let v = h.agent_ok("check_model", serde_json::json!({"id": id}));
        assert_eq!(v["watertight"], false, "{v}");
        assert_eq!(v["open_edges"], 4, "{v}");
        assert_eq!(v["open_edge_loops"], 1, "{v}");
        let e = h
            .agent("check_model", serde_json::json!({"id": 999_999}))
            .unwrap_err();
        assert!(e.contains("no model"), "{e}");
        // The camera says nothing while it is off.
        assert!(
            h.agent_ok("get_state", serde_json::json!({}))
                .get("camera")
                .is_none()
        );
    }

    #[test]
    fn agents_learn_where_files_that_are_not_models_went() {
        let dir = std::env::temp_dir().join(format!("rs-open-other-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let png = dir.join("logo.png");
        image::GrayImage::from_pixel(8, 8, image::Luma([255]))
            .save(&png)
            .unwrap();
        let mut h = Harness::new();
        let v = h.agent_ok("open_files", serde_json::json!({"paths": [png]}));
        assert_eq!(v["added"], serde_json::json!([]));
        let went = v["not_models"][0]["opened_as"].as_str().unwrap();
        assert!(went.contains("Add shape or text"), "{v}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn log_detail_by_mouse_and_by_agent() {
        let mut h = Harness::new();
        assert_eq!(h.app.settings.prefs.logs, crate::logs::Detail::Everything);
        h.click("Settings");
        h.click("Logs");
        h.settle();
        h.click("Logs Normal");
        h.settle();
        assert_eq!(h.app.settings.prefs.logs, crate::logs::Detail::Normal);
        for name in ["Settings", "Logs", "Logs Everything"] {
            h.agent_ok("click", serde_json::json!({ "name": name }));
        }
        h.settle();
        assert_eq!(h.app.settings.prefs.logs, crate::logs::Detail::Everything);
        let r = h.agent_ok("read_log", serde_json::json!({ "lines": 5 }));
        assert_eq!(r["detail"], "Everything", "{r}");
        assert!(r["files"].is_array() && r["lines"].is_array(), "{r}");
        assert!(
            h.agent("read_log", serde_json::json!({ "file": "../x" }))
                .is_err()
        );
    }

    /// Help › About shows the build and checks the source folder for a
    /// newer version.
    #[test]
    fn about_shows_the_build_and_checks_for_updates() {
        let mut h = Harness::new();
        h.menu("Help");
        h.click("About OffGrid Slicer");
        h.step(Vec::new());
        assert!(h.has(&crate::updates::build_text()), "{:?}", h.labels());
        h.click("Check for updates");
        h.settle();
        h.picture("about");
        assert!(
            h.labels().iter().any(|l| l.contains("newest version")
                || l.contains("newer than this version")
                || l.starts_with("Could not check")),
            "{:?}",
            h.labels()
        );
    }

    /// A model too big for the printer fits after one click, and Reset
    /// scale brings back its own size.
    #[test]
    fn fit_to_build_volume_and_reset_scale() {
        let mut h = Harness::new();
        let id = h.add_block([400.0, 50.0, 20.0]);
        h.click("Fit to build volume");
        let o = h.app.scene.object(id).unwrap();
        let b = o.mesh.transformed(&o.transform).bounds();
        let s = b.size();
        let px = h.app.printer.size_x_mm;
        assert!(s.x <= px && s.x > px * 0.95, "{s:?} for {px}");
        assert!((s.x / s.y - 8.0).abs() < 1e-6, "kept its shape: {s:?}");
        assert!(b.center().x.abs() < 1e-6 && b.center().y.abs() < 1e-6);
        h.click("Reset scale");
        let o = h.app.scene.object(id).unwrap();
        let s = o.mesh.transformed(&o.transform).bounds().size();
        assert!((s.x - 400.0).abs() < 1e-6, "{s:?}");
        assert_eq!(
            crate::panels::fit_factor([10.0, 0.0, 10.0], [100.0, 50.0, 200.0]),
            9.8
        );
    }

    /// Two models, one with supports, group into one model in place; the
    /// supports stay; one undo brings both back.
    #[test]
    fn group_keeps_shape_and_supports() {
        let mut h = Harness::new();
        support_tee(&mut h);
        let n_supports = h.app.scene.supports.len();
        h.click("1  Prepare");
        h.add_block([10.0, 10.0, 10.0]);
        let models = |h: &Harness| {
            h.app
                .scene
                .objects
                .iter()
                .filter(|o| o.kind == rs_scene::ObjectKind::Model)
                .count()
        };
        let world = |h: &Harness| {
            let mut m = rs_mesh::Mesh::default();
            for o in &h.app.scene.objects {
                if o.kind == rs_scene::ObjectKind::Model {
                    m.append(&o.world_mesh());
                }
            }
            m.bounds()
        };
        let before = world(&h);
        h.app.select_all();
        h.step(Vec::new());
        h.click("Object More…");
        h.click("Group");
        assert_eq!(models(&h), 1);
        let after = world(&h);
        assert!(
            (before.min - after.min).length() < 1e-6 && (before.max - after.max).length() < 1e-6
        );
        assert_eq!(h.app.scene.supports.len(), n_supports);
        let group = h.app.selected.unwrap();
        let key = crate::supports::obj_key(group);
        assert!(
            h.app
                .scene
                .supports
                .iter()
                .all(|s| s.object_id_tip.as_deref() == Some(key.as_str()))
        );
        h.key(Modifiers::COMMAND, Key::Z);
        assert_eq!(models(&h), 2);
    }

    /// Measure two points on a block's top face, split a model made of two
    /// pieces into parts (one undo step), and switch each view effect from
    /// the View menu.
    #[test]
    fn measure_split_and_view_effects() {
        let mut h = Harness::new();
        let block = h.add_block([20.0, 10.0, 6.0]);
        h.app.fit_view();
        h.step(Vec::new());
        h.app.tool = Tool::Measure;
        h.step(Vec::new());
        let b = h.app.scene.object(block).unwrap().world_bounds();
        let v = rs_mesh::Vec3::new;
        let y = (b.min.y + b.max.y) / 2.0;
        let left = h.project(v(b.min.x + 2.0, y, b.max.z));
        let right = h.project(v(b.max.x - 2.0, y, b.max.z));
        h.click_at(left);
        h.click_at(right);
        assert_eq!(h.app.measure.len(), 2);
        let d = h.app.measure[1] - h.app.measure[0];
        assert!((d.length() - 16.0).abs() < 0.5, "measured {d:?}");
        assert!(d.z.abs() < 0.05, "both points on the top face: {d:?}");
        // The length drawn on the view, in Archivo.
        h.step(Vec::new());
        assert!(
            h.texts().iter().any(|t| t.0.starts_with("16")),
            "no reading: {:?}",
            h.texts()
        );
        assert!(h.monospace_texts().is_empty(), "{:?}", h.monospace_texts());
        h.key(Modifiers::NONE, Key::Escape);
        h.app.tool = Tool::Select;
        h.step(Vec::new());

        let models = |h: &Harness| {
            h.app
                .scene
                .objects
                .iter()
                .filter(|o| o.kind == rs_scene::ObjectKind::Model)
                .count()
        };
        let a = rs_mesh::cuboid(v(0.0, 0.0, 0.0), v(5.0, 5.0, 5.0));
        let c = rs_mesh::cuboid(v(15.0, 0.0, 0.0), v(20.0, 5.0, 5.0));
        let n = a.positions.len() as u32;
        let mut pos = a.positions;
        pos.extend(c.positions);
        let mut tri = a.triangles;
        tri.extend(c.triangles.iter().map(|t| t.map(|i| i + n)));
        h.add_mesh(rs_mesh::Mesh::new(pos, tri));
        assert_eq!(models(&h), 2);
        h.click("Cut and split");
        h.click("Split into parts");
        h.settle();
        assert_eq!(models(&h), 3, "{:?}", h.app.message);
        let msg = h.app.message.clone().map(|m| m.0).unwrap_or_default();
        assert!(msg.ends_with("into 2 parts"), "{msg}");
        h.key(Modifiers::COMMAND, Key::Z);
        assert_eq!(models(&h), 2, "one undo step");

        h.app.fit_view();
        h.step(Vec::new());
        let effects = |h: &Harness| {
            let p = &h.app.settings.prefs;
            [p.view_shadows, p.view_ambient_occlusion, p.view_vignette]
        };
        let before = effects(&h);
        let plain = h.picture("effects-before");
        for name in ["Shadows", "Ambient occlusion", "Vignette"] {
            if !h.has(name) {
                h.menu("View");
            }
            h.click(name);
        }
        assert_eq!(effects(&h), before.map(|on| !on), "each click switches one");
        h.key(Modifiers::NONE, Key::Escape);
        for _ in 0..5 {
            h.step(Vec::new());
        }
        assert!(!h.has("Vignette"), "the View menu closed");
        if let (Some(off), Some(on)) = (plain, h.picture("effects-after")) {
            let changed = off.iter().zip(&on).filter(|(a, b)| a != b).count();
            assert!(changed > 10_000, "effects changed only {changed} pixels");
        }
    }

    /// Make copies adds that many, arranged apart, with the spacing set
    /// on the Plate panel.
    #[test]
    fn make_copies_arranges_them_apart() {
        let mut h = Harness::new();
        h.app.settings.prefs.arrange_spacing_mm = 8.0;
        h.add_block([20.0, 20.0, 5.0]);
        h.app.copies = 3;
        h.click("Make copies");
        let boxes: Vec<rs_mesh::Aabb> = h
            .app
            .scene
            .objects
            .iter()
            .map(|o| o.mesh.transformed(&o.transform).bounds())
            .collect();
        assert_eq!(boxes.len(), 4);
        assert_eq!(h.app.selection().len(), 3, "the copies are selected");
        for (i, a) in boxes.iter().enumerate() {
            for b in &boxes[i + 1..] {
                let gap = (b.min.x - a.max.x)
                    .max(a.min.x - b.max.x)
                    .max(b.min.y - a.max.y)
                    .max(a.min.y - b.max.y);
                assert!(gap >= 7.9, "gap {gap}");
            }
        }
        h.key(Modifiers::COMMAND, Key::Z);
        assert_eq!(h.app.scene.objects.len(), 1, "one undo step");
    }

    /// A block lifted off the plate with nothing under it is reported as
    /// printing in mid-air; with automatic supports it is not. A hollow
    /// model without a drain hole is reported too.
    #[test]
    fn export_checks_find_mid_air_and_sealed_hollows() {
        let mut h = Harness::new();
        let id = h.add_block([10.0, 10.0, 4.0]);
        let mut p = h.app.placements[&id];
        p.pos[2] = 5.0;
        h.app.placements.insert(id, p);
        h.app.apply_placement(id);
        h.app.changed();
        h.click("2  Preview");
        h.settle();
        let checks = crate::panels::export_checks(&mut h.app);
        assert!(
            checks
                .iter()
                .any(|c| c.contains("mid-air") && c.contains("5.0")),
            "{checks:?}"
        );
        assert!(
            h.labels().iter().any(|l| l.contains("mid-air")),
            "{:?}",
            h.labels()
        );
        h.click("1  Prepare");
        h.click("Selected model");
        h.settle();
        h.click("2  Preview");
        h.settle();
        let checks = crate::panels::export_checks(&mut h.app);
        assert!(checks.iter().all(|c| !c.contains("mid-air")), "{checks:?}");
        let inner = h.app.scene.object(id).unwrap().mesh.clone();
        h.app.scene.object_mut(id).unwrap().hollow_inner = Some(inner);
        let checks = crate::panels::export_checks(&mut h.app);
        assert!(
            checks.iter().any(|c| c.contains("no drain hole")),
            "{checks:?}"
        );
    }

    /// A drain hole that stops short of the hollow inside drains nothing:
    /// the Export step says resin stays trapped, until a hole reaches in.
    #[test]
    fn a_drain_hole_must_reach_the_hollow_inside() {
        let mut h = Harness::new();
        let id = h.add_block([24.0, 24.0, 24.0]);
        h.click("Hollow and drain holes");
        h.click("Hollow");
        h.settle();
        assert!(h.app.scene.object(id).unwrap().hollow_inner.is_some());
        let b = h.app.scene.object(id).unwrap().world_bounds();
        let c = b.center();
        let trapped = |h: &mut Harness| {
            h.check_cups();
            crate::panels::export_checks(&mut h.app)
                .into_iter()
                .filter(|c| c.contains("trap"))
                .collect::<Vec<_>>()
        };
        // No hole at all: said once.
        assert_eq!(
            trapped(&mut h).len(),
            1,
            "{:?}",
            crate::panels::export_checks(&mut h.app)
        );
        // A hole 0.5 mm deep in a thicker wall.
        let side = rs_mesh::Vec3::new(b.max.x, c.y, c.z);
        crate::panels::add_drain_hole_deep(&mut h.app, id, side, rs_mesh::Vec3::X, 0.5);
        let said = trapped(&mut h);
        assert!(said.len() == 1 && said[0].contains("reaches"), "{said:?}");
        // An agent reads the same.
        let state = h.agent_ok("get_state", serde_json::json!({}));
        assert!(
            state["print_problems"].to_string().contains("reaches"),
            "{state}"
        );
        // Through the wall: drained.
        h.key(Modifiers::COMMAND, Key::Z);
        crate::panels::add_drain_hole(&mut h.app, id, side, rs_mesh::Vec3::X);
        assert!(
            trapped(&mut h).is_empty(),
            "{:?}",
            crate::panels::export_checks(&mut h.app)
        );
    }

    /// The hole finder: a drain hole that stops in the wall is named in the
    /// Export checks and in its model's hole list, for people and agents,
    /// and one click deepens it into the hollow inside.
    #[test]
    fn the_hole_finder_names_a_hole_that_stops_in_the_wall_and_fixes_it() {
        let mut h = Harness::new();
        let id = h.add_block([24.0, 24.0, 24.0]);
        h.click("Hollow and drain holes");
        h.click("Hollow");
        h.settle();
        let b = h.app.scene.object(id).unwrap().world_bounds();
        let side = rs_mesh::Vec3::new(b.max.x, b.center().y, b.center().z);
        crate::panels::add_drain_hole_deep(&mut h.app, id, side, rs_mesh::Vec3::X, 0.5);
        h.check_cups();
        let problems = crate::model_ops::current_hole_problems(&h.app).to_vec();
        let [(hole, model, rs_hollow::HoleReach::Short { short_mm })] = problems[..] else {
            panic!("{problems:?}");
        };
        assert_eq!(model, id);
        // The wall is the hollowing's wall thickness; the hole goes 0.5 mm in.
        let wall = h.app.hollow.wall_mm;
        assert!(
            (short_mm - (wall - 0.5)).abs() < 0.05,
            "{short_mm} vs wall {wall}"
        );
        let name = h.app.scene.object(hole).unwrap().name.clone();
        let checks = crate::panels::export_checks(&mut h.app);
        assert!(
            checks
                .iter()
                .any(|c| c.contains("drain nothing") && c.contains(&name)),
            "{checks:?}"
        );
        // An agent reads where it goes.
        let state = h.agent_ok("get_state", serde_json::json!({}));
        let entry = state["models"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["id"] == hole)
            .cloned()
            .unwrap();
        assert_eq!(
            entry["drain_hole"]["problem"]["kind"], "short_of_hollow",
            "{entry}"
        );
        // The list is open on the problem, with its fix.
        h.app.click_select(id, false);
        h.step(Vec::new());
        assert!(
            h.has("Each drain hole (1, 1 not draining)"),
            "{:?}",
            h.labels()
        );
        assert!(
            h.labels()
                .iter()
                .any(|l| l.contains("short of the hollow inside")),
            "{:?}",
            h.labels()
        );
        h.click("Make hole 1 reach the hollow");
        h.check_cups();
        assert!(
            crate::model_ops::current_hole_problems(&h.app).is_empty(),
            "{:?}",
            crate::panels::export_checks(&mut h.app)
        );
        assert!(
            !crate::panels::export_checks(&mut h.app)
                .iter()
                .any(|c| c.contains("trap") || c.contains("drain nothing")),
            "{:?}",
            crate::panels::export_checks(&mut h.app)
        );
        // One undo step puts the short hole back.
        h.key(Modifiers::COMMAND, Key::Z);
        h.check_cups();
        assert_eq!(crate::model_ops::current_hole_problems(&h.app).len(), 1);
    }

    /// The history names each step and jumps straight to any of them,
    /// back and forward.
    #[test]
    fn history_names_steps_and_jumps() {
        let mut h = Harness::new();
        h.add_block([10.0, 10.0, 10.0]);
        let b = h.add_block([5.0, 5.0, 5.0]);
        h.app.click_select(b, false);
        h.step(Vec::new());
        h.click("Centre");
        h.click("Delete");
        let names: Vec<String> = h.app.history().into_iter().map(|(n, _)| n).collect();
        assert_eq!(names.first().map(String::as_str), Some("Start"));
        assert!(names.iter().any(|n| n == "Move block 2"), "{names:?}");
        assert!(names.last().unwrap().starts_with("Delete"), "{names:?}");
        h.menu("Edit");
        h.click("History…");
        h.key(Modifiers::NONE, Key::Escape);
        assert!(h.has("Start"), "{:?}", h.labels());
        h.click("Start");
        assert_eq!(h.app.scene.objects.len(), 2, "back to the start");
        let last = h.app.history().last().unwrap().0.clone();
        h.click(&last);
        assert_eq!(h.app.scene.objects.len(), 1, "forward to after the delete");
        assert_eq!(
            crate::history::describe(&rs_scene::Scene::new(), &h.app.scene),
            "Add block"
        );
    }

    /// Details count the mesh's faces and find its holes; the note is kept
    /// with the object.
    #[test]
    fn object_details_and_notes() {
        let mut h = Harness::new();
        let mut open = rs_mesh::cuboid(rs_mesh::Vec3::ZERO, rs_mesh::Vec3::new(8.0, 8.0, 8.0));
        open.triangles.pop();
        let b10 = h.app.add_mesh("part 10", open, None);
        let b2 = h.add_block([4.0, 4.0, 4.0]);
        h.app.scene.object_mut(b2).unwrap().name = "part 2".into();
        h.app.click_select(b10, false);
        h.step(Vec::new());
        h.click("Object details");
        h.step(Vec::new());
        assert!(
            h.has("11") && h.has("1 hole(s) in the surface"),
            "{:?}",
            h.labels()
        );
        h.reveal("Note");
        let note = h.find("Note").expect("note label");
        h.click_at(note.right_center() + egui::vec2(60.0, 0.0));
        h.type_text("sand the base");
        h.step(Vec::new());
        assert_eq!(h.app.scene.object(b10).unwrap().note, "sand the base");
    }

    /// Supports group by weight for showing and selecting; a support
    /// pushed through the T's slab is found, automatic ones are not.
    #[test]
    fn support_filters_and_through_the_model() {
        let mut h = Harness::new();
        support_tee(&mut h);
        assert!(crate::support_filters::find_inside(&mut h.app).is_empty());
        let n = h.app.scene.supports.len();
        let medium = crate::support_filters::ids_in(&h.app, crate::support_filters::Group::Medium);
        assert_eq!(medium.len(), n, "automatic supports use the medium preset");
        h.click("Show and select");
        h.step(Vec::new());
        h.click("Show Medium");
        assert!(
            h.app
                .supports
                .edit
                .hidden_groups
                .contains(&crate::support_filters::Group::Medium)
        );
        assert!(
            h.app
                .scene
                .supports
                .iter()
                .all(|s| crate::support_filters::hidden(&h.app, s))
        );
        h.click("Show all");
        assert!(
            h.app
                .scene
                .supports
                .iter()
                .all(|s| !crate::support_filters::hidden(&h.app, s))
        );
        // A support from the top of the slab straight down through the column.
        let mut bad = h.app.scene.supports[0].clone();
        bad.id = "through".into();
        bad.tip = [0.0, 0.0, 13.0];
        bad.tip_normal = [0.0, 0.0, 1.0];
        bad.base = [0.0, 0.0, 0.0];
        bad.base_on_model = false;
        bad.parent_tip_id = None;
        bad.parent_base_id = None;
        h.app.scene.supports.push(bad);
        h.app.changed();
        h.click("Find supports through the model");
        assert_eq!(
            h.app
                .supports
                .edit
                .selected
                .iter()
                .map(String::as_str)
                .collect::<Vec<_>>(),
            ["through"]
        );
        assert!(
            h.app
                .message
                .as_ref()
                .is_some_and(|m| m.0.starts_with("1 support"))
        );
        h.click("Hide selected");
        let hidden: Vec<&str> = h
            .app
            .scene
            .supports
            .iter()
            .filter(|s| crate::support_filters::hidden(&h.app, s))
            .map(|s| s.id.as_str())
            .collect();
        assert_eq!(hidden, ["through"]);
        // Accept it: the check passes it from now on, also after undo-able
        // copies are made of it with Alt+D.
        h.click("Show all");
        h.app.supports.edit.selected = ["through".to_string()].into();
        h.step(Vec::new());
        h.agent_ok(
            "click",
            serde_json::json!({ "name": "Accept passing through the model" }),
        );
        assert!(crate::support_filters::find_inside(&mut h.app).is_empty());
        let before = h.app.scene.supports.len();
        h.key(Modifiers::ALT, Key::D);
        assert_eq!(h.app.scene.supports.len(), before + 1);
        let copy = h.app.scene.supports.last().unwrap().clone();
        assert_ne!(copy.id, "through");
        assert_eq!(copy.tip, [0.0, 0.0, 13.0]);
        assert!(crate::support_filters::collision_accepted(&copy));
        assert!(h.app.supports.edit.selected.contains(&copy.id));
        h.app.undo();
        assert_eq!(h.app.scene.supports.len(), before);
    }

    fn drag_from_to(h: &mut Harness, a: Pos2, b: Pos2) {
        h.step(vec![Event::PointerMoved(a)]);
        h.step(vec![Event::PointerButton {
            pos: a,
            button: PointerButton::Primary,
            pressed: true,
            modifiers: Modifiers::NONE,
        }]);
        for k in 1..=8 {
            h.step(vec![Event::PointerMoved(a + (b - a) * (k as f32 / 8.0))]);
        }
        h.step(vec![Event::PointerButton {
            pos: b,
            button: PointerButton::Primary,
            pressed: false,
            modifiers: Modifiers::NONE,
        }]);
        h.step(Vec::new());
    }

    /// With the select tool, a selected support's base and tip drag to new
    /// places; one undo brings each back.
    #[test]
    fn support_tip_and_base_drag() {
        let mut h = Harness::new();
        support_tee(&mut h);
        h.look_at_models();
        // The ordinary select tool, on the Supports step.
        assert!(h.app.picks_supports());
        let plate: Vec<usize> = (0..h.app.scene.supports.len())
            .filter(|&i| {
                let s = &h.app.scene.supports[i];
                !s.base_on_model && s.parent_base_id.is_none()
            })
            .collect();
        let (i, j) = (plate[0], plate[plate.len() - 1]);
        crate::support_tools::click(&mut h.app, Some(i), false);
        h.step(Vec::new());
        let v = |a: [f64; 3]| rs_mesh::Vec3::new(a[0], a[1], a[2]);
        let s0 = h.app.scene.supports[i].clone();
        // Base: 30 points to the side.
        let b = h.project(v(s0.base));
        drag_from_to(&mut h, b, b + egui::vec2(30.0, 0.0));
        let s1 = h.app.scene.supports[i].clone();
        assert_eq!(s1.id, s0.id);
        assert!(
            (s1.base[0] - s0.base[0]).abs() + (s1.base[1] - s0.base[1]).abs() > 1.0,
            "{:?} -> {:?}",
            s0.base,
            s1.base
        );
        assert_eq!(s1.tip, s0.tip, "the tip stays");
        h.key(Modifiers::COMMAND, Key::Z);
        assert_eq!(h.app.scene.supports[i].base, s0.base);
        // Tip: onto where another support touches the underside, seen
        // from below.
        if let Some(vp) = &mut h.app.viewport {
            let yaw = vp.camera.yaw;
            vp.camera.set_view(yaw, -35.0);
        }
        h.step(Vec::new());
        let target = h.app.scene.supports[j].tip;
        let t = h.project(v(s0.tip));
        let to = h.project(v(target));
        drag_from_to(&mut h, t, to);
        let s2 = &h.app.scene.supports[i];
        let moved = ((s2.tip[0] - target[0]).powi(2) + (s2.tip[1] - target[1]).powi(2)).sqrt();
        assert!(moved < 1.0, "tip {:?} near {target:?}", s2.tip);
        assert!(h.app.supports.edit.dragging.is_none());
    }

    /// A selected support's two bends drag like its ends, found and moved
    /// by an agent the way a person does it.
    #[test]
    fn support_bends_drag() {
        use serde_json::json;
        let mut h = Harness::new();
        support_tee(&mut h);
        h.look_at_models();
        h.agent_ok("click", json!({"name": "Select tool"}));
        let i = (0..h.app.scene.supports.len())
            .find(|&i| {
                let s = &h.app.scene.supports[i];
                !s.base_on_model
                    && !s.mini
                    && s.parent_base_id.is_none()
                    && s.parent_tip_id.is_none()
            })
            .expect("a support on the plate");
        let id = h.app.scene.supports[i].id.clone();
        h.agent_ok("select", json!({"supports": [id]}));
        let point = |h: &mut Harness, key: &str| -> [f64; 3] {
            let all = h.agent_ok("get_supports", json!({}));
            let s = all["supports"]
                .as_array()
                .unwrap()
                .iter()
                .find(|s| s["id"] == json!(id))
                .unwrap()
                .clone();
            [0, 1, 2].map(|k| s[key][k].as_f64().unwrap_or_else(|| panic!("{key}: {s}")))
        };
        let screen = |h: &mut Harness, p: [f64; 3]| {
            let q = h.agent_ok("point_on_screen", json!({"x": p[0], "y": p[1], "z": p[2]}));
            [q["x"].as_f64().unwrap(), q["y"].as_f64().unwrap()]
        };
        let (tip, base) = (point(&mut h, "tip"), point(&mut h, "base"));

        // The tip bend, 2 mm sideways: the cone leans there; the ends stay.
        let j = point(&mut h, "tip_join");
        let (from, to) = (screen(&mut h, j), screen(&mut h, [j[0] + 2.0, j[1], j[2]]));
        h.agent_ok("drag", json!({"from": from, "to": to}));
        let now = point(&mut h, "tip_join");
        assert!((now[0] - j[0] - 2.0).abs() < 0.4, "{j:?} -> {now:?}");
        assert_eq!((point(&mut h, "tip"), point(&mut h, "base")), (tip, base));
        assert!(!h.app.scene.supports[i].auto);

        // The base bend, 2 mm up; it does not go sideways.
        let b = point(&mut h, "base_join");
        let (from, to) = (screen(&mut h, b), screen(&mut h, [b[0], b[1], b[2] + 2.0]));
        h.agent_ok("drag", json!({"from": from, "to": to}));
        let now = point(&mut h, "base_join");
        assert!((now[2] - b[2] - 2.0).abs() < 0.3, "{b:?} -> {now:?}");
        assert!((now[0] - b[0]).abs() < 1e-6 && (now[1] - b[1]).abs() < 1e-6);

        // Each drag is one undo step.
        h.agent_ok("press_key", json!({"keys": "cmd+z"}));
        h.agent_ok("press_key", json!({"keys": "cmd+z"}));
        assert_eq!(point(&mut h, "tip_join"), j);
    }

    fn right_click_at(h: &mut Harness, pos: Pos2) {
        // A menu still open from the last right-click can cover `pos`
        // (one that opens upwards has its corner there): close it first,
        // as a person would before right-clicking again.
        egui::Popup::close_all(&h.ctx);
        h.step(vec![Event::PointerMoved(pos)]);
        for pressed in [true, false] {
            h.step(vec![Event::PointerButton {
                pos,
                button: PointerButton::Secondary,
                pressed,
                modifiers: Modifiers::NONE,
            }]);
        }
        h.step(Vec::new());
    }

    /// Right-click a support on the Supports step: it is selected and can
    /// be made heavy from the menu.
    #[test]
    fn right_click_a_support_restyles_it() {
        let mut h = Harness::new();
        support_tee(&mut h);
        h.look_at_models();
        h.step(Vec::new());
        let view = h.app.view_rect.unwrap();
        let aspect = f64::from(view.width() / view.height());
        let candidates: Vec<(usize, [f64; 2])> = h
            .app
            .scene
            .supports
            .iter()
            .enumerate()
            .filter_map(|(i, s)| {
                let mid = rs_mesh::Vec3::new(
                    (s.tip[0] + s.base[0]) / 2.0,
                    (s.tip[1] + s.base[1]) / 2.0,
                    (s.tip[2] + s.base[2]) / 2.0,
                );
                Some((i, h.app.viewport.as_ref()?.camera.project(mid, aspect)?))
            })
            .collect();
        let (i, at) = candidates
            .into_iter()
            .find_map(|(i, [x, y])| {
                let (o, dir) = h.app.viewport.as_ref()?.camera.ray([x, y], aspect);
                (crate::supports::pick(&mut h.app, o, dir)?.0 == i).then(|| {
                    let p = Pos2::new(
                        view.left() + (x as f32 + 1.0) / 2.0 * view.width(),
                        view.top() + (1.0 - y as f32) / 2.0 * view.height(),
                    );
                    (i, p)
                })
            })
            .expect("a support in view");
        right_click_at(&mut h, at);
        assert!(h.has("Make heavy"), "{:?}", h.labels());
        let mixed = crate::menus::marks::mixed();
        assert!(
            mixed.is_empty(),
            "the support menu: icons on some rows only: {mixed:?}"
        );
        let id = h.app.scene.supports[i].id.clone();
        assert!(h.app.supports.edit.selected.contains(&id));
        h.click("Make heavy");
        h.settle();
        assert!(
            h.app.message.as_ref().is_none_or(|m| !m.1),
            "{:?}",
            h.app.message
        );
        // Its settings copy from the menu and paste onto another support.
        right_click_at(&mut h, at);
        h.click("Copy settings");
        let heavy = h.app.scene.supports[i].settings.clone();
        assert_eq!(h.app.copied.support, heavy);
        let j = (0..h.app.scene.supports.len())
            .find(|&j| h.app.scene.supports[j].settings != heavy)
            .expect("another support");
        crate::support_tools::click(&mut h.app, Some(j), false);
        crate::support_tools::reshape(&mut h.app, crate::support_tools::Reshape::Paste);
        assert_eq!(h.app.scene.supports[j].settings, heavy);
        right_click_at(&mut h, at);
        assert!(h.has("Paste settings"), "{:?}", h.labels());

        // Tags from the menu: onto an existing tag, off again, or a new one.
        let other = h.app.scene.supports[j].id.clone();
        crate::support_tags::tag(&mut h.app.scene.supports, &[other].into(), "under the arm");
        right_click_at(&mut h, at);
        let tags = |h: &Harness| crate::support_tags::tags_of(&h.app.scene.supports[i]);
        // The menu's, not the Supports panel's section of that name.
        h.click_near("Tags", "Copy settings");
        h.click("Add to \"under the arm\"");
        assert_eq!(tags(&h), ["under the arm"]);
        right_click_at(&mut h, at);
        h.click_near("Tags", "Copy settings");
        h.click("Take off \"under the arm\"");
        assert!(tags(&h).is_empty());
        right_click_at(&mut h, at);
        h.click_near("Tags", "Copy settings");
        // Its key, Option+T, beside it (Cmd+T opens a new tab).
        h.click("New tag…");
        h.step(Vec::new());
        assert!(h.has("Tag selected"), "{:?}", h.labels());
        // Straight, as Option+S: the tip points at the base.
        right_click_at(&mut h, at);
        h.click("Straight");
        h.settle();
        assert!(h.app.scene.supports[i].straight);
    }

    /// A drain hole's size and depth copy onto another hole, or onto all of
    /// the model's holes; one undo brings them back.
    #[test]
    fn copy_and_paste_hole_settings() {
        let mut h = Harness::new();
        let id = h.add_block([20.0, 20.0, 20.0]);
        let b = h.app.scene.object(id).unwrap().world_bounds();
        let side = |y: f64| rs_mesh::Vec3::new(b.max.x, y, b.center().z);
        h.app.hollow.drain_diameter_mm = 2.0;
        crate::panels::add_drain_hole_deep(&mut h.app, id, side(-5.0), rs_mesh::Vec3::X, 3.0);
        crate::panels::add_drain_hole_deep(&mut h.app, id, side(0.0), rs_mesh::Vec3::X, 3.0);
        h.app.hollow.drain_diameter_mm = 5.0;
        crate::panels::add_drain_hole_deep(&mut h.app, id, side(5.0), rs_mesh::Vec3::X, 6.0);
        let holes: Vec<u64> = h.app.children_of(id);
        assert_eq!(holes.len(), 3);
        let of = |h: &Harness, k: u64| {
            crate::copy_settings::hole_settings(&h.app.scene.object(k).unwrap().mesh).unwrap()
        };
        crate::copy_settings::copy_hole(&mut h.app, holes[2]);
        crate::copy_settings::paste_hole(&mut h.app, holes[0], false);
        assert!((of(&h, holes[0]).diameter_mm - 5.0).abs() < 1e-4);
        assert!((of(&h, holes[0]).depth_mm - 6.0).abs() < 1e-4);
        assert!(
            (of(&h, holes[1]).diameter_mm - 2.0).abs() < 1e-4,
            "only that one"
        );
        crate::copy_settings::paste_hole(&mut h.app, holes[0], true);
        assert!((of(&h, holes[1]).diameter_mm - 5.0).abs() < 1e-4);
        h.app.undo();
        h.app.undo();
        assert!((of(&h, holes[0]).diameter_mm - 2.0).abs() < 1e-4);
    }

    /// Right-click a model: its menu deletes it. Right-click empty space:
    /// that menu selects everything.
    #[test]
    fn right_click_menus_act_on_what_is_under_the_pointer() {
        let mut h = Harness::new();
        let a = h.add_block([30.0, 30.0, 30.0]);
        h.look_at_models();
        h.app.clear_selection();
        h.step(Vec::new());
        let view = h.app.view_rect.unwrap();
        let on_model = h
            .app
            .viewport
            .as_ref()
            .and_then(|vp| {
                vp.camera.project(
                    rs_mesh::Vec3::new(0.0, 0.0, 15.0),
                    f64::from(view.width() / view.height()),
                )
            })
            .map(|[x, y]| {
                Pos2::new(
                    view.left() + (x as f32 + 1.0) / 2.0 * view.width(),
                    view.top() + (1.0 - y as f32) / 2.0 * view.height(),
                )
            })
            .unwrap();
        right_click_at(&mut h, on_model);
        assert!(h.app.is_selected(a), "the model is selected");
        assert!(h.has("Auto-orient") && h.has("Delete"), "{:?}", h.labels());
        let mixed = crate::menus::marks::mixed();
        assert!(
            mixed.is_empty(),
            "the model menu: icons on some rows only: {mixed:?}"
        );
        h.click("Delete");
        assert!(h.app.scene.object(a).is_none());
        h.key(Modifiers::COMMAND, Key::Z);
        right_click_at(&mut h, view.left_top() + egui::vec2(20.0, 20.0));
        assert!(h.has("Select all"), "{:?}", h.labels());
        let mixed = crate::menus::marks::mixed();
        assert!(
            mixed.is_empty(),
            "the empty space's menu: icons on some rows only: {mixed:?}"
        );
        h.click("Select all");
        assert!(h.app.is_selected(a));

        // The view turns over, as the part hangs in the printer, and back
        // (also the 9 key); orthographic from the same menu.
        let empty = view.left_top() + egui::vec2(20.0, 20.0);
        let camera = |h: &Harness| h.app.viewport.as_ref().unwrap().camera;
        right_click_at(&mut h, empty);
        h.click("Upside down");
        h.step(Vec::new());
        assert!(h.app.flip_view && camera(&h).upside_down);
        right_click_at(&mut h, empty);
        assert!(h.has("Right side up"), "{:?}", h.labels());
        h.click("Orthographic");
        assert!(camera(&h).ortho);
        h.key(Modifiers::NONE, Key::Num9);
        h.step(Vec::new());
        assert!(!h.app.flip_view && !camera(&h).upside_down);
    }

    /// Parts made to fit together go back where their files put them:
    /// across the plate as in the files, the higher one still higher; one
    /// undo puts them back where they were arranged.
    #[test]
    fn parts_go_back_to_their_file_positions() {
        let mut h = Harness::new();
        let v = rs_mesh::Vec3::new;
        let a = h.add_mesh(rs_mesh::cuboid(v(30.0, 20.0, 10.0), v(40.0, 30.0, 20.0)));
        let b = h.add_mesh(rs_mesh::cuboid(v(40.0, 20.0, 15.0), v(50.0, 30.0, 25.0)));
        let bounds = |h: &Harness, id| h.app.scene.object(id).unwrap().world_bounds();
        let arranged = (bounds(&h, a), bounds(&h, b));
        assert!(arranged.0.min.z.abs() < 1e-6 && arranged.1.min.z.abs() < 1e-6);
        h.app.select_all();
        h.step(Vec::new());
        h.agent_ok("click", serde_json::json!({"name": "File position"}));
        let (ba, bb) = (bounds(&h, a), bounds(&h, b));
        let near = |p: rs_mesh::Vec3, q: rs_mesh::Vec3| (p - q).length() < 1e-6;
        assert!(near(ba.min, v(30.0, 20.0, 0.0)), "{ba:?}");
        assert!(near(bb.min, v(40.0, 20.0, 5.0)), "{bb:?}");
        h.app.undo();
        assert_eq!((bounds(&h, a), bounds(&h, b)), arranged);
    }

    /// The Start panel's tip steps on, hides, and comes back from Help.
    #[test]
    fn tips_step_hide_and_come_back() {
        let mut h = Harness::new();
        let first = crate::tips::current(&h.app);
        assert!(h.has(first), "{:?}", h.labels());
        h.picture("tips");
        h.click("Next tip");
        let second = crate::tips::current(&h.app);
        assert_ne!(first, second);
        assert!(h.has(second));
        h.click("Hide tips");
        h.step(Vec::new());
        assert!(!h.has(second) && !h.app.settings.prefs.show_tips);
        h.menu("Help");
        h.click("Show tips");
        h.key(Modifiers::NONE, Key::Escape);
        assert!(h.app.settings.prefs.show_tips);
        assert!(h.has(second), "{:?}", h.labels());
        // Launches move on to the next tip, and wrap round.
        for _ in 0..crate::tips::TIPS.len() {
            crate::tips::at_launch(&mut h.app);
        }
        assert_eq!(crate::tips::current(&h.app), second);
    }

    /// Settings from a layer up: added at the layer slider, shown there,
    /// and taken from another resin.
    #[test]
    fn settings_change_from_a_layer_up() {
        use serde_json::json;
        let mut h = Harness::new();
        h.app.resin = rs_core::resin::fixture_abs_like_v3_black_50um();
        h.add_block([10.0, 10.0, 6.0]);
        h.click("2  Preview");
        h.settle();
        let n = h.app.sliced.as_ref().expect("sliced").layers.len();
        let first = h.app.resin.first_ranged_layer() as usize;
        assert!(n > first + 20, "{n} layers");
        // Bottom and transition layers keep their own settings.
        h.app.layer = 0;
        h.step(Vec::new());
        let add = json!({"name": "Change settings from this layer up"});
        assert!(h.agent("click", add.clone()).is_err());
        // Higher up: a change from that layer, the same as before at first.
        h.app.layer = first + 10;
        h.step(Vec::new());
        let bottom = h.app.sliced.as_ref().unwrap().layers[first + 9].top_z_mm;
        h.agent_ok("click", add.clone());
        let normal = h.app.resin.normal.clone();
        let r = &h.app.resin.height_ranges;
        assert_eq!(r.len(), 1);
        assert!(
            (r[0].from_mm - bottom).abs() < 1e-9,
            "{} {bottom}",
            r[0].from_mm
        );
        assert_eq!(
            (r[0].layer_height_um, r[0].exposure_s),
            (normal.layer_height_um, normal.exposure_s)
        );
        assert!(r[0].changes.is_empty());
        let from = r[0].from_mm;
        let state = h.agent_ok("get_state", json!({}));
        assert_eq!(state["height_ranges"][0]["from_mm"], json!(from));
        // It is shown in the resin settings, to be edited; the same layer
        // again adds no second one.
        assert!(h.app.settings.open);
        assert!(h.has("Use a resin's settings…"), "{:?}", h.labels());
        // Sliced again, the preview stays at that layer.
        h.settle();
        assert_eq!(h.app.layer, first + 10);
        h.agent_ok("click", add);
        assert_eq!(h.app.resin.height_ranges.len(), 1);
        // Another resin's settings from there up.
        let other = rs_core::ResinProfile::elegoo_saturn_4_ultra_default();
        assert_ne!(other.normal.exposure_s, normal.exposure_s);
        h.click("Use a resin's settings…");
        h.click(&other.identity());
        let r = &h.app.resin.height_ranges[0];
        assert_eq!(
            (r.layer_height_um, r.exposure_s),
            (other.normal.layer_height_um, other.normal.exposure_s)
        );
        for (k, v) in &r.changes {
            assert_eq!(*v, k.value(&other.normal), "{k:?}");
        }
        // Sliced again, the layer says which settings it is printed with.
        h.settle();
        h.app.layer = first + 15;
        h.step(Vec::new());
        assert!(
            h.labels().iter().any(|l| l.starts_with("Settings from")),
            "{:?}",
            h.labels()
        );
    }

    #[test]
    fn shift_cmd_a_selects_only_models_on_the_plate() {
        let mut h = Harness::new();
        let on = h.add_block([10.0, 10.0, 10.0]);
        let off = h.add_block([10.0, 10.0, 10.0]);
        let o = h.app.scene.object_mut(off).unwrap();
        o.transform = rs_mesh::Mat4::translation(rs_mesh::Vec3::new(500.0, 0.0, 0.0)) * o.transform;
        h.app.changed();
        h.step(Vec::new());
        assert_eq!(crate::edit::outside_plate(&h.app), vec![off]);
        h.key(Modifiers::COMMAND | Modifiers::SHIFT, Key::A);
        assert_eq!(h.app.selection(), vec![on]);
        h.key(Modifiers::COMMAND, Key::A);
        assert_eq!(h.app.selection().len(), 2);
    }

    #[test]
    fn m_then_x_mirrors_the_selection() {
        let mut h = Harness::new();
        // An L shape, so a mirror changes where its vertices are.
        let v = rs_mesh::Vec3::new;
        let mut m = rs_mesh::cuboid(v(0.0, 0.0, 0.0), v(20.0, 5.0, 5.0));
        m.append(&rs_mesh::cuboid(v(0.0, 0.0, 0.0), v(5.0, 15.0, 5.0)));
        let id = h.add_mesh(m);
        // Which side of its middle the short arm is on, along X and Y.
        let side = |h: &Harness| {
            let w = h.app.scene.object(id).unwrap().world_mesh();
            let c = w.bounds().center();
            let n = w.positions.len() as f64;
            let mean = |k: usize| w.positions.iter().map(|p| f64::from(p[k])).sum::<f64>() / n;
            (mean(0) > c.x, mean(1) > c.y)
        };
        let start = side(&h);
        // X does nothing outside the Mirror tool.
        h.key(Modifiers::NONE, Key::X);
        assert_eq!(side(&h), start);
        h.key(Modifiers::NONE, Key::M);
        assert_eq!(h.app.tool, Tool::Mirror);
        h.key(Modifiers::NONE, Key::X);
        assert_eq!(side(&h), (!start.0, start.1));
        h.key(Modifiers::NONE, Key::Y);
        assert_eq!(side(&h), (!start.0, !start.1));
    }

    /// Thousands of supports draw as a few dozen merged groups (the 3-D
    /// view has room for a few thousand draws); a hovered one is drawn on
    /// its own in its colour and nothing is drawn twice.
    #[test]
    fn many_supports_draw_in_merged_groups() {
        let mut h = Harness::new();
        let a = h.add_block([200.0, 100.0, 5.0]);
        for k in 0..3000 {
            let (x, y) = ((k % 100) as f64 * 2.0, (k / 100) as f64 * 3.0);
            h.app.scene.supports.push(rs_scene::ParametricSupport {
                id: format!("rs{k}"),
                object_id_tip: Some(crate::supports::obj_key(a)),
                tip: [x, y, 15.0],
                tip_normal: [0.0, 0.0, -1.0],
                base: [x, y, 0.0],
                ..Default::default()
            });
        }
        h.app.changed();
        let supports = |h: &mut Harness, color| {
            h.app
                .draw_items()
                .into_iter()
                .filter(|i| i.color == color)
                .map(|i| i.mesh.triangles.len())
                .collect::<Vec<_>>()
        };
        let plain = supports(&mut h, color::support());
        assert_eq!(plain.len(), 3000_usize.div_ceil(crate::supports::GROUP));
        let all: usize = plain.iter().sum();
        assert!(all > 0);
        h.app.tool = crate::app::Tool::SelectSupport;
        h.app.supports.hovered = Some(70);
        let plain = supports(&mut h, color::support());
        let hover = supports(&mut h, color::support_hover());
        assert_eq!(hover.len(), 1);
        assert_eq!(plain.iter().sum::<usize>() + hover[0], all);
    }

    #[test]
    fn bank_card_for_scale_lies_beside_the_models() {
        let mut h = Harness::new();
        let id = h.add_block([20.0, 20.0, 10.0]);
        let n = h.app.draw_items().len();
        h.menu("View");
        h.click("Bank card for scale");
        assert!(h.app.scale_card);
        let items = h.app.draw_items();
        assert_eq!(items.len(), n + 1);
        let card = &items[0];
        assert_eq!(card.color, color::SCALE_CARD);
        let b = card.mesh.bounds_transformed(&card.transform);
        assert!(
            (b.max.x - b.min.x - 85.6).abs() < 1e-3 && (b.max.y - b.min.y - 53.98).abs() < 1e-3
        );
        assert!(b.min.z.abs() < 1e-9);
        let o = h.app.scene.object(id).unwrap();
        let m = o.mesh.bounds_transformed(&o.transform);
        assert!(b.max.y < m.min.y, "card {b:?} under model {m:?}");
    }

    #[test]
    fn camera_and_layer_keys() {
        let mut h = Harness::new();
        h.add_block([10.0, 10.0, 3.0]);
        let cam = |h: &Harness| {
            let c = h.app.viewport.as_ref().unwrap().camera;
            (c.yaw, c.pitch)
        };
        let home = cam(&h);
        h.key(Modifiers::SHIFT, Key::ArrowLeft);
        h.key(Modifiers::ALT, Key::ArrowUp);
        h.key(Modifiers::ALT, Key::ArrowUp);
        assert_eq!(cam(&h), (home.0 + 15.0, home.1 + 30.0));
        h.key(Modifiers::SHIFT, Key::ArrowRight);
        h.key(Modifiers::SHIFT, Key::ArrowRight);
        assert_eq!(cam(&h).0, home.0 - 15.0);
        h.key(Modifiers::ALT, Key::H);
        // Home glides there over a few frames.
        for _ in 0..40 {
            h.step(Vec::new());
        }
        assert_eq!(cam(&h), home);

        // Cmd+L before slicing says why; after, it puts the cursor in the
        // layer field, and typing a number goes there.
        h.key(Modifiers::COMMAND, Key::L);
        assert!(
            h.app.message.as_ref().is_some_and(|m| m.1),
            "{:?}",
            h.app.message
        );
        h.click("2  Preview");
        h.settle();
        h.app.screen = Screen::Prepare;
        h.step(Vec::new());
        // Option+Up turns the camera rather than stepping a layer.
        let layer = h.app.layer;
        h.key(Modifiers::ALT, Key::ArrowUp);
        assert_eq!(h.app.layer, layer);
        h.key(Modifiers::COMMAND, Key::L);
        h.step(Vec::new());
        assert_eq!(h.app.screen, Screen::Preview);
        assert!(h.ctx.text_edit_focused(), "layer field not focused");
        h.key(Modifiers::COMMAND, Key::A);
        h.type_text("5");
        h.key(Modifiers::NONE, Key::Enter);
        assert_eq!(h.app.layer, 4);
    }

    /// Once slices are written, the Export view offers to show the file in
    /// Finder or open it in another app (not clicked here: it would launch).
    #[test]
    fn an_exported_file_can_be_shown_or_opened_elsewhere() {
        let mut h = Harness::new();
        h.add_block([10.0, 10.0, 3.0]);
        h.click("2  Preview");
        h.settle();
        assert!(!h.has("Show in Finder"));
        let dir = std::env::temp_dir().join(format!("rs-external-ui-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("block.goo");
        crate::panels::write_slices(&mut h.app, &file);
        h.step(Vec::new());
        assert!(std::fs::metadata(&file).unwrap().len() > 0);
        assert_eq!(h.app.last_export.as_deref(), Some(file.as_path()));
        assert!(h.has("Last export: block.goo"));
        assert!(h.has("Show in Finder") && h.has("Open with…"));
        h.app.settings.prefs.external_app = Some("/Applications/ResinViewer.app".into());
        h.step(Vec::new());
        assert!(h.has("Open in ResinViewer") && h.has("Other app…"));
        std::fs::remove_dir_all(&dir).ok();
    }

    /// A Prusa SL1 prints from its own archive: Export names the file for
    /// it and writes it in the background, and any printer's slices can be
    /// written as a zip of layer images.
    #[test]
    fn prusa_and_layer_image_files_are_written() {
        let mut h = Harness::new();
        h.app.printer = rs_core::profiles::builtin_printers()
            .into_iter()
            .find(|p| p.model_code == "SL1")
            .unwrap();
        h.add_block([10.0, 10.0, 3.0]);
        h.click("2  Preview");
        h.settle();
        let layers = h.app.sliced.as_ref().unwrap().layers.len();
        let name = crate::panels::print_name(&h.app);
        assert!(name.ends_with(".sl1"), "{name}");
        let dir = std::env::temp_dir().join(format!("rs-prusa-ui-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let sl1 = dir.join(&name);
        let images = dir.join("block.zip");
        for file in [&sl1, &images] {
            crate::panels::write_slices(&mut h.app, file);
            h.settle();
            let shown = format!("Exported {}", file.display());
            assert_eq!(
                h.app.message.as_ref().map(|m| m.0.as_str()),
                Some(shown.as_str())
            );
        }
        let data = std::fs::read(&sl1).unwrap();
        let z = rs_mesh::zip::ZipArchive::parse(&data).unwrap();
        let config = String::from_utf8(z.read("config.ini").unwrap()).unwrap();
        assert!(config.contains("printerModel = SL1\n"), "{config}");
        assert!(config.contains(&format!("numFast = {layers}\n")));
        let pngs = z
            .entries()
            .iter()
            .filter(|e| e.name.ends_with(".png"))
            .count();
        assert_eq!(pngs, layers + 1, "layers and a thumbnail");
        let data = std::fs::read(&images).unwrap();
        let z = rs_mesh::zip::ZipArchive::parse(&data).unwrap();
        assert!(z.read("settings.ini").is_ok() && z.read("layers/00001.png").is_ok());
        std::fs::remove_dir_all(&dir).ok();
    }

    /// With the 3D mouse driver ready (stood in for here), the cap slides,
    /// zooms and turns the view, button 2 looks from the top, and turning
    /// it off in Settings stops it.
    #[test]
    fn a_3d_mouse_moves_the_view() {
        let mut h = Harness::new();
        h.add_block([10.0, 10.0, 5.0]);
        h.app.space_mouse.status = Some(rs_spacemouse::Status::Ready);
        let cam = |h: &Harness| h.app.viewport.as_ref().unwrap().camera;
        let before = cam(&h);
        rs_spacemouse::set_axes([350, 0, 0, 0, 0, 0]);
        h.step(Vec::new());
        h.step(Vec::new());
        let slid = cam(&h);
        assert!((slid.target - before.target).length() > 1e-3, "no slide");
        assert_eq!((slid.yaw, slid.distance), (before.yaw, before.distance));
        rs_spacemouse::set_axes([0, 350, 0, 0, 0, 350]);
        h.step(Vec::new());
        let turned = cam(&h);
        assert!(turned.distance < slid.distance, "no zoom in");
        assert!(turned.yaw != slid.yaw, "no turn");
        rs_spacemouse::set_axes([0; 6]);
        h.step(Vec::new());
        let still = cam(&h);
        h.step(Vec::new());
        assert_eq!(cam(&h).target, still.target, "moves at rest");
        rs_spacemouse::set_buttons(2);
        h.step(Vec::new());
        rs_spacemouse::set_buttons(0);
        assert_eq!(cam(&h).pitch, 89.0);
        h.click("Settings");
        h.click("3D mouse");
        assert!(h.has("Connected to the 3Dconnexion driver"));
        h.click("Move the view with the 3D mouse");
        assert!(!h.app.settings.prefs.space_mouse.on);
        let off = cam(&h);
        rs_spacemouse::set_axes([350, 0, 0, 0, 0, 0]);
        h.step(Vec::new());
        rs_spacemouse::set_axes([0; 6]);
        assert_eq!(cam(&h).target, off.target, "moved while off");
    }

    /// The main screens in German: nothing on them is still in English (a
    /// label or message that has German wording but was shown without it),
    /// and nothing runs past the window's right edge (a longer wording must
    /// not push a panel wider than the window).
    #[test]
    fn the_main_screens_show_no_english_in_german() {
        use crate::i18n::tr;
        let mut h = Harness::new();
        h.app.settings.prefs.language = "de".into();
        h.step(Vec::new());
        h.add_tee();
        h.settle();
        let templates: Vec<Vec<&str>> = include_str!("../lang/keys.txt")
            .lines()
            .filter(|k| k.contains("{}") && !k.contains('\\') && tr(k) != *k)
            .map(|k| k.split("{}").collect())
            .filter(|p: &Vec<&str>| p.iter().map(|x| x.trim().len()).sum::<usize>() >= 4)
            .collect();
        let fills = |pieces: &[&str], text: &str| {
            let (first, rest) = pieces.split_first().unwrap();
            let Some(mut left) = text.strip_prefix(first) else {
                return false;
            };
            for (i, piece) in rest.iter().enumerate() {
                if i + 1 == rest.len() {
                    return left.ends_with(piece) && left.len() > piece.len();
                }
                match left.find(piece) {
                    Some(at) if at > 0 => left = &left[at + piece.len()..],
                    _ => return false,
                }
            }
            true
        };
        let mut found = Vec::new();
        let mut look = |h: &mut Harness, screen: &str| {
            h.step(Vec::new());
            h.step(Vec::new());
            for (label, r) in &h.widgets {
                // egui's own name for a window's fold button, never drawn.
                let fold_button = matches!(label.as_str(), "Hide" | "Show") && r.width() < 24.0;
                if fold_button {
                    continue;
                }
                if tr(label) != label.as_str() || templates.iter().any(|t| fills(t, label)) {
                    found.push(format!("{screen}: English {label:?}"));
                }
                if r.max.x > h.screen.x + 1.0 {
                    found.push(format!("{screen}: past the window's edge {label:?}"));
                }
            }
        };
        look(&mut h, "Prepare");
        h.click(tr("Hollow and drain holes"));
        look(&mut h, "Hollow");
        h.click(tr("1  Prepare"));
        h.settle();
        look(&mut h, "Supports");
        h.click(tr("Selected model"));
        h.settle();
        look(&mut h, "Supported");
        h.click(tr("2  Preview"));
        h.settle();
        look(&mut h, "Export");
        h.click(tr("Settings"));
        look(&mut h, "Settings menu");
        h.key(Modifiers::NONE, Key::Escape);
        h.menu(tr("File"));
        look(&mut h, "File menu");
        h.key(Modifiers::NONE, Key::Escape);
        h.app.screen = Screen::Printer;
        look(&mut h, "3D Printer");
        found.dedup();
        assert!(found.is_empty(), "{found:#?}");
    }

    /// Every label in every language, and every symbol in the app's text,
    /// is in the app's fonts: a missing character shows as an empty box.
    #[test]
    fn every_label_can_be_drawn() {
        let h = Harness::new();
        let mut texts: Vec<String> = include_str!("../lang/keys.txt")
            .lines()
            .map(String::from)
            .collect();
        for (_, name, file) in crate::i18n::LANGUAGES {
            texts.push((*name).into());
            texts.extend(
                file.lines()
                    .filter_map(|l| l.split_once('\t'))
                    .map(|(_, t)| t.to_string()),
            );
        }
        // Symbols drawn from the code itself (inside string literals).
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut files = Vec::new();
        let mut dirs = vec![src];
        while let Some(dir) = dirs.pop() {
            for entry in std::fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    dirs.push(path);
                } else if path.extension().is_some_and(|e| e == "rs") {
                    files.push(path);
                }
            }
        }
        for path in files {
            // Test files hold sample file names and other data, not labels.
            if path
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("ui_tests"))
            {
                continue;
            }
            for line in std::fs::read_to_string(&path).unwrap().lines() {
                let code = line.trim_start();
                if code.starts_with("//") {
                    continue;
                }
                for (k, part) in code.split('"').enumerate() {
                    if k % 2 == 1 && !part.is_ascii() {
                        texts.push(part.to_string());
                    }
                }
            }
        }
        let font = egui::FontId::proportional(14.0);
        let mut missing = std::collections::BTreeMap::new();
        h.ctx.fonts_mut(|f| {
            for t in &texts {
                for c in t.chars().filter(|c| !c.is_ascii()) {
                    if !f.has_glyph(&font, c) {
                        missing.entry(c).or_insert_with(|| t.clone());
                    }
                }
            }
        });
        assert!(missing.is_empty(), "no glyph for: {missing:?}");
    }

    /// Settings › Language switches the app's wording, and back to English.
    #[test]
    fn the_language_menu_switches_the_wording() {
        let mut h = Harness::new();
        assert!(h.has("1  Prepare"));
        h.click("Settings");
        h.click("Language");
        h.click("Deutsch");
        h.step(Vec::new());
        assert_eq!(h.app.settings.prefs.language, "de");
        let tab = crate::i18n::tr("1  Prepare");
        assert_ne!(tab, "1  Prepare", "no German for the first step tab");
        assert!(h.has(tab) && !h.has("1  Prepare"), "{:?}", h.labels());
        h.click(crate::i18n::tr("Settings"));
        h.click(crate::i18n::tr("Language"));
        h.click("English");
        h.step(Vec::new());
        assert!(h.has("1  Prepare"));
    }

    /// A Prusa SL1 on the network (a stand-in on this Mac): the 3D Printer
    /// tab checks it with the API key, and Export sends the SL1 file to its
    /// storage, asking it not to print.
    #[test]
    fn a_prusa_printer_is_checked_and_sent_the_file() {
        use std::io::{Read, Write};
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let mut seen = Vec::new();
            for body in [r#"{"api":"0.1","text":"Prusa SLA SL1 1.8.1"}"#, "{}"] {
                let (mut s, _) = l.accept().unwrap();
                let mut raw = Vec::new();
                let mut buf = vec![0u8; 1 << 16];
                loop {
                    let n = s.read(&mut buf).unwrap();
                    raw.extend_from_slice(&buf[..n]);
                    let text = String::from_utf8_lossy(&raw).into_owned();
                    if let Some(end) = text.find("\r\n\r\n") {
                        let len = text[..end]
                            .lines()
                            .find_map(|l| l.strip_prefix("Content-Length: "))
                            .map_or(0, |v| v.trim().parse::<usize>().unwrap());
                        if raw.len() >= end + 4 + len {
                            break;
                        }
                    }
                }
                seen.push(raw);
                let reply = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                s.write_all(reply.as_bytes()).unwrap();
            }
            seen
        });
        let mut h = Harness::new();
        h.app.printer = rs_core::profiles::builtin_printers()
            .into_iter()
            .find(|p| p.model_code == "SL1")
            .unwrap();
        h.app.settings.prefs.prusa = crate::prusa_link::Login {
            address: format!("127.0.0.1:{port}"),
            use_password: false,
            api_key: "k3y".into(),
            ..Default::default()
        };
        h.app.screen = Screen::Printer;
        h.step(Vec::new());
        assert!(h.has("Prusa SL1 / SL1S"));
        h.click("Check connection");
        h.settle();
        assert!(
            h.has("Connected: Prusa SLA SL1 1.8.1"),
            "{:?}",
            h.app.message
        );
        h.add_block([10.0, 10.0, 3.0]);
        h.click("2  Preview");
        h.settle();
        h.click("Send to Prusa printer");
        h.settle();
        let name = crate::panels::print_name(&h.app);
        let said = h.app.message.clone().unwrap();
        assert!(
            !said.1 && said.0.starts_with(&format!("Sent {name}")),
            "{said:?}"
        );
        let seen = server.join().unwrap();
        let up = &seen[1];
        let head = String::from_utf8_lossy(&up[..200]);
        assert!(head.starts_with("POST /api/files/local"), "{head}");
        let text = String::from_utf8_lossy(up);
        assert!(text.contains("X-Api-Key: k3y"));
        assert!(text.contains("name=\"print\"\r\n\r\nfalse\r\n"));
        assert!(text.contains(&format!("filename=\"{name}\"")) && text.contains("config.ini"));
    }

    /// Closed UV sphere.
    fn ball(r: f32, rings: u32, segments: u32) -> rs_mesh::Mesh {
        let mut p = vec![[0.0, 0.0, r]];
        for i in 1..rings {
            let th = std::f32::consts::PI * i as f32 / rings as f32;
            for j in 0..segments {
                let ph = std::f32::consts::TAU * j as f32 / segments as f32;
                p.push([
                    r * th.sin() * ph.cos(),
                    r * th.sin() * ph.sin(),
                    r * th.cos(),
                ]);
            }
        }
        p.push([0.0, 0.0, -r]);
        let last = p.len() as u32 - 1;
        let at = |i: u32, j: u32| 1 + (i - 1) * segments + j % segments;
        let mut t = Vec::new();
        for j in 0..segments {
            t.push([0, at(1, j), at(1, j + 1)]);
            t.push([last, at(rings - 1, j + 1), at(rings - 1, j)]);
        }
        for i in 1..rings - 1 {
            for j in 0..segments {
                t.push([at(i, j), at(i + 1, j), at(i + 1, j + 1)]);
                t.push([at(i, j), at(i + 1, j + 1), at(i, j + 1)]);
            }
        }
        rs_mesh::Mesh::new(p, t)
    }

    #[test]
    fn simplify_preview_export_replace_and_undo() {
        let mut h = Harness::new();
        let id = h.add_mesh(ball(10.0, 40, 60));
        let tris = |h: &Harness| h.app.scene.object(id).unwrap().mesh.triangles.len();
        let before = tris(&h);
        h.click("Simplify (low detail)");
        h.app.low_detail.target = 500;
        h.click("Preview");
        h.settle();
        let after = h
            .app
            .low_detail
            .preview
            .as_ref()
            .expect("preview")
            .mesh
            .triangles
            .len();
        assert!(after <= 500 && after > 300, "{before} → {after}");
        assert!(h.has("Replace model"), "{:?}", h.labels());
        // The view shows the simplified mesh and its wireframe.
        assert!(h.app.low_detail.shown_mesh(id).is_some() && h.app.low_detail.wire().is_some());
        if let Some(px) = h.picture("low-detail-preview") {
            assert!(h.count_color(&px, color::panel()) > 50_000);
        }
        h.click("Show the original");
        assert!(h.app.low_detail.shown_mesh(id).is_none());
        h.click("Show the original");

        let dir = std::env::temp_dir().join(format!("rs-lowdetail-ui-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        h.app.low_detail.texture = 512;
        let ctx = h.ctx.clone();
        crate::low_detail::export_to(&mut h.app, &ctx, dir.join("ball.obj"));
        h.settle();
        for f in ["ball.obj", "ball.mtl", "ball_normal.png"] {
            assert!(dir.join(f).is_file(), "{f} {:?}", h.app.low_detail.note);
        }
        let obj = rs_mesh::load_model(dir.join("ball.obj")).unwrap();
        assert_eq!(obj[0].mesh.triangles.len(), after);

        h.click("Replace model");
        assert_eq!(tris(&h), after);
        assert!(h.app.low_detail.preview.is_none());
        h.key(Modifiers::COMMAND, Key::Z);
        assert_eq!(tris(&h), before);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn painted_area_on_a_grid_braced_in_one_undo() {
        let mut h = Harness::new();
        let id = h.add_tee();
        h.click("1  Prepare");
        h.click("Paint supports");
        h.click("Paint");
        h.click("Whole face");
        h.click("Grid");
        h.click("Brace them");
        assert_eq!(
            h.app.supports.edit.area.pattern,
            rs_supports::AreaPattern::Grid
        );
        assert!(h.app.supports.edit.area_brace);
        let o = h.app.scene.object(id).unwrap();
        let b = o.mesh.bounds_transformed(&o.transform);
        let cam = &mut h.app.viewport.as_mut().unwrap().camera;
        cam.set_view(20.0, -30.0);
        cam.target = b.center();
        cam.distance = 90.0;
        h.step(Vec::new());
        let under = rs_mesh::Vec3::new(b.min.x + 4.0, (b.min.y + b.max.y) / 2.0, b.min.z + 10.0);
        let p = h.project(under);
        h.click_at(p);
        h.click("Support painted area");
        h.settle();
        let is_brace = |s: &rs_scene::ParametricSupport| {
            s.parent_tip_id.is_some() && s.parent_base_id.is_some()
        };
        let (braces, posts): (Vec<_>, Vec<_>) =
            h.app.scene.supports.iter().partition(|s| is_brace(s));
        assert!(
            posts.len() >= 10 && !braces.is_empty(),
            "{:?}",
            h.app.message
        );
        // Inside the border row they stand on the 2 mm grid: x -12..12 by
        // y -2..2 on the 30 x 10 mm underside (the row takes the crossings
        // within 1.8 mm of the edge).
        let on = |v: f64| (v / 2.0 - (v / 2.0).round()).abs() < 1e-6;
        let inner: Vec<_> = posts
            .iter()
            .filter(|s| s.tip[0].abs() < 13.0 && s.tip[1].abs() < 3.0)
            .collect();
        assert!(inner.len() >= 30, "{}", inner.len());
        assert!(inner.iter().all(|s| on(s.tip[0]) && on(s.tip[1])));
        h.key(Modifiers::COMMAND, Key::Z);
        assert!(h.app.scene.supports.is_empty());
    }

    #[test]
    fn painted_area_rows_heavier_start_and_tags() {
        use serde_json::json;
        let mut h = Harness::new();
        let id = h.add_tee();
        h.click("1  Prepare");
        h.click("Paint supports");
        h.click("Paint");
        h.click("Whole face");
        // Agents set the same controls by name.
        h.agent_ok(
            "set_value",
            json!({"name": "Set in from the edge", "value": 1.0}),
        );
        h.click("Second row");
        h.agent_ok(
            "set_value",
            json!({"name": "Second row further in", "value": 1.5}),
        );
        h.agent_ok(
            "set_value",
            json!({"name": "Heavier where it starts", "value": 100}),
        );
        h.agent_ok(
            "set_value",
            json!({"name": "Wider apart higher up", "value": 2.0}),
        );
        h.click("Fill the inside");
        let a = h.app.supports.edit.area;
        assert_eq!(
            (
                a.outline_inset_mm,
                a.second_row_mm,
                a.start_share,
                a.height_spread,
                a.inside
            ),
            (1.0, Some(1.5), 1.0, 2.0, false)
        );
        h.click("Style and tag of each part");
        h.step(Vec::new());
        h.step(Vec::new());
        // The start style is Heavy unless changed; tag that part.
        assert!(h.has("Heavy"), "{:?}", h.labels());
        h.agent_ok(
            "type_text",
            json!({"name": "Where it starts", "text": "first layer"}),
        );
        assert_eq!(h.app.supports.edit.area_parts[1].tag, "first layer");

        let o = h.app.scene.object(id).unwrap();
        let b = o.mesh.bounds_transformed(&o.transform);
        let cam = &mut h.app.viewport.as_mut().unwrap().camera;
        cam.set_view(20.0, -30.0);
        cam.target = b.center();
        cam.distance = 90.0;
        h.step(Vec::new());
        let under = rs_mesh::Vec3::new(b.min.x + 4.0, (b.min.y + b.max.y) / 2.0, b.min.z + 10.0);
        let p = h.project(under);
        h.click_at(p);
        h.click("Support painted area");
        h.settle();
        let all = &h.app.scene.supports;
        assert!(all.len() >= 20, "{:?}", h.app.message);
        // A flat underside starts all at once: every support is the
        // heavier start kind, tagged, in two rows set in from the edge.
        let heavy = rs_supports::SupportPreset::Heavy.settings();
        for s in all {
            assert_eq!(s.settings.as_ref(), Some(&heavy));
            assert_eq!(crate::support_tags::tags_of(s), ["first layer"]);
        }
        assert_eq!(crate::support_tags::all_tags(all)["first layer"], all.len());
        h.key(Modifiers::COMMAND, Key::Z);
        assert!(h.app.scene.supports.is_empty());
    }

    #[test]
    fn whole_face_paint_supports_an_underside() {
        let mut h = Harness::new();
        let id = h.add_tee();
        h.click("1  Prepare");
        h.click("Paint supports");
        h.click("Paint");
        assert_eq!(h.app.tool, Tool::PaintSupport);
        h.click("Whole face");
        assert_eq!(
            h.app.supports.edit.paint_mode,
            crate::support_tools::PaintMode::Face
        );
        // Look up at the slab's underside and click it beside the column.
        let o = h.app.scene.object(id).unwrap();
        let b = o.mesh.bounds_transformed(&o.transform);
        let cam = &mut h.app.viewport.as_mut().unwrap().camera;
        cam.set_view(20.0, -30.0);
        cam.target = b.center();
        cam.distance = 90.0;
        h.step(Vec::new());
        let under = rs_mesh::Vec3::new(b.min.x + 4.0, (b.min.y + b.max.y) / 2.0, b.min.z + 10.0);
        let p = h.project(under);
        h.click_at(p);
        // The whole underside except under the column: its two triangles.
        assert!(h.has("Painted triangles"), "{:?}", h.labels());
        if let Some(px) = h.picture("paint-whole-face") {
            // The painted underside shows from below (the plate must not
            // hide it).
            let paint = px
                .iter()
                .filter(|p| p[2] > 80 && u16::from(p[2]) > u16::from(p[0]) + 40)
                .count();
            assert!(paint > 2_000, "{paint}");
        }
        h.click("Support painted area");
        h.settle();
        let tips: Vec<f64> = h.app.scene.supports.iter().map(|s| s.tip[2]).collect();
        assert!(tips.len() >= 10, "{} supports", tips.len());
        assert!(
            tips.iter().all(|z| (z - (b.min.z + 10.0)).abs() < 0.5),
            "{tips:?}"
        );
    }

    #[test]
    fn option_click_branches_off_the_nearest_support() {
        let mut h = Harness::new();
        let id = h.add_tee();
        h.click("1  Prepare");
        h.app.tool = Tool::AddSupport;
        let o = h.app.scene.object(id).unwrap();
        let b = o.mesh.bounds_transformed(&o.transform);
        let cam = &mut h.app.viewport.as_mut().unwrap().camera;
        cam.set_view(20.0, -30.0);
        cam.target = b.center();
        cam.distance = 90.0;
        h.step(Vec::new());
        let under =
            |dx: f64| rs_mesh::Vec3::new(b.min.x + dx, (b.min.y + b.max.y) / 2.0, b.min.z + 10.0);
        // A plain click: a support down to the plate.
        let p = h.project(under(2.0));
        h.click_at(p);
        assert_eq!(h.app.scene.supports.len(), 1, "{:?}", h.app.message);
        assert!(h.app.supports.edit.selected.is_empty());
        // Option+click beside it, nothing selected: a branch off that one.
        h.modifiers = Modifiers::ALT;
        let p = h.project(under(5.0));
        h.click_at(p);
        assert_eq!(h.app.scene.supports.len(), 2, "{:?}", h.app.message);
        let first = h.app.scene.supports[0].id.clone();
        assert_eq!(
            h.app.scene.supports[1].parent_base_id.as_ref(),
            Some(&first)
        );
        // Control+Option+click asks for a mini (none fits here: the plate,
        // not the model, is below).
        h.modifiers = Modifiers::ALT | Modifiers::CTRL;
        let p = h.project(under(8.0));
        h.click_at(p);
        h.modifiers = Modifiers::NONE;
        assert_eq!(h.app.scene.supports.len(), 2);
        assert!(
            h.app.message.as_ref().is_some_and(|m| m.0.contains("mini")),
            "{:?}",
            h.app.message
        );
    }

    #[test]
    fn mirrored_and_drawn_supports_undo_as_one_step() {
        let mut h = Harness::new();
        let id = h.add_tee();
        h.click("1  Prepare");
        h.app.tool = Tool::AddSupport;
        h.settle();
        assert!(h.has("Draw by dragging") && h.has("Left-right"));
        let o = h.app.scene.object(id).unwrap();
        let b = o.mesh.bounds_transformed(&o.transform);
        let cx = (b.min.x + b.max.x) / 2.0;
        let cam = &mut h.app.viewport.as_mut().unwrap().camera;
        cam.set_view(20.0, -30.0);
        cam.target = b.center();
        cam.distance = 90.0;
        h.step(Vec::new());
        let under =
            |dx: f64| rs_mesh::Vec3::new(b.min.x + dx, (b.min.y + b.max.y) / 2.0, b.min.z + 10.0);

        // Mirror left-right: a click adds a support and its twin.
        h.click("Left-right");
        let p = h.project(under(3.0));
        h.click_at(p);
        assert_eq!(h.app.scene.supports.len(), 2, "{:?}", h.app.message);
        let (a, t) = (h.app.scene.supports[0].tip, h.app.scene.supports[1].tip);
        assert!((a[0] + t[0] - 2.0 * cx).abs() < 0.2, "{a:?} {t:?}");
        assert!((a[2] - t[2]).abs() < 0.2, "{a:?} {t:?}");
        h.app.undo();
        assert!(h.app.scene.supports.is_empty(), "one undo takes both");
        h.click("Off");
        // Drawing is off out of the box; its checkbox turns it on.
        assert!(!h.app.supports.edit.draw);
        h.click("Draw by dragging");
        assert!(h.app.supports.edit.draw);

        // A drag along the wing's underside draws a row, 1 mm apart.
        let (from, to) = (h.project(under(2.0)), h.project(under(10.0)));
        drag_from_to(&mut h, from, to);
        let n = h.app.scene.supports.len();
        assert!((6..=10).contains(&n), "{n} supports: {:?}", h.app.message);
        let tips: Vec<rs_mesh::Vec3> = h
            .app
            .scene
            .supports
            .iter()
            .map(|s| rs_mesh::Vec3::new(s.tip[0], s.tip[1], s.tip[2]))
            .collect();
        for (i, p) in tips.iter().enumerate() {
            for q in &tips[i + 1..] {
                assert!((*p - *q).length() > 0.9, "{p:?} {q:?}");
            }
        }
        assert!(h.app.supports.edit.stroke.is_none());
        h.picture("drawn-supports");
        // Over the same line again: room is kept from those already there.
        drag_from_to(&mut h, from, to);
        assert_eq!(h.app.scene.supports.len(), n);
        // The row undoes as one step; the empty second drag left none.
        h.app.undo();
        assert!(h.app.scene.supports.is_empty());
        // A drag off the model still turns the view.
        let yaw = h.app.viewport.as_ref().unwrap().camera.yaw;
        let view = h.app.view_rect.expect("3-D view");
        let at = |dx: f32| Pos2::new(view.left() + dx, view.top() + 90.0);
        drag_from_to(&mut h, at(20.0), at(120.0));
        assert!(h.app.scene.supports.is_empty());
        assert_ne!(h.app.viewport.as_ref().unwrap().camera.yaw, yaw);
    }

    /// Out of the box, with the add tool, a drag that starts on the model
    /// turns the view and adds nothing. A click on a surface facing up adds
    /// nothing either: a support can't stand under it, and the pointer
    /// line is red there, green under an overhang, where a click still
    /// adds one down to the plate.
    #[test]
    fn add_tool_drag_turns_view_and_up_faces_refuse() {
        let mut h = Harness::new();
        let id = h.add_tee();
        h.click("1  Prepare");
        h.app.tool = Tool::AddSupport;
        h.settle();
        assert!(!h.app.supports.edit.draw, "drawing is off out of the box");
        let o = h.app.scene.object(id).unwrap();
        let b = o.mesh.bounds_transformed(&o.transform);
        let view = |h: &mut Harness, pitch: f64| {
            let cam = &mut h.app.viewport.as_mut().unwrap().camera;
            cam.set_view(20.0, pitch);
            cam.target = b.center();
            cam.distance = 90.0;
            h.step(Vec::new());
        };
        let under =
            |dx: f64| rs_mesh::Vec3::new(b.min.x + dx, (b.min.y + b.max.y) / 2.0, b.min.z + 10.0);
        let aim = |h: &mut Harness, p: Pos2| {
            h.step(vec![Event::PointerMoved(p)]);
            h.step(Vec::new());
            h.app
                .supports
                .edit
                .aim
                .expect("the pointer is on the model")
        };

        // Under the wing: the pointer line says yes.
        view(&mut h, -30.0);
        let p = h.project(under(5.0));
        let (_, n) = aim(&mut h, p);
        assert!(crate::support_tools::faces_down(n), "{n:?}");
        // A drag along the underside turns the view; no supports.
        let yaw = h.app.viewport.as_ref().unwrap().camera.yaw;
        let (from, to) = (h.project(under(2.0)), h.project(under(10.0)));
        drag_from_to(&mut h, from, to);
        assert!(h.app.scene.supports.is_empty(), "{:?}", h.app.message);
        assert_ne!(h.app.viewport.as_ref().unwrap().camera.yaw, yaw);
        assert!(h.app.supports.edit.stroke.is_none());

        // On top, facing up: the pointer line says no, and a click adds
        // nothing and says why.
        view(&mut h, 45.0);
        let top = rs_mesh::Vec3::new(
            (b.min.x + b.max.x) / 2.0,
            (b.min.y + b.max.y) / 2.0,
            b.max.z,
        );
        let p = h.project(top);
        let (_, n) = aim(&mut h, p);
        assert!(n.z > 0.9 && !crate::support_tools::faces_down(n), "{n:?}");
        let steps = h.app.history().len();
        h.click_at(p);
        assert!(h.app.scene.supports.is_empty());
        assert!(
            h.app
                .message
                .as_ref()
                .is_some_and(|m| m.1 && m.0.contains("faces up")),
            "{:?}",
            h.app.message
        );
        assert_eq!(
            h.app.history().len(),
            steps,
            "a refused click is no undo step"
        );

        // Back under the wing, a click adds one standing on the plate.
        view(&mut h, -30.0);
        let p = h.project(under(5.0));
        h.click_at(p);
        assert_eq!(h.app.scene.supports.len(), 1, "{:?}", h.app.message);
        let s = &h.app.scene.supports[0];
        assert!(!s.base_on_model && s.base[2].abs() < 1e-6, "{s:?}");
        // Off the model the pointer line goes.
        aim_gone(&mut h);
    }

    fn aim_gone(h: &mut Harness) {
        h.step(vec![Event::PointerMoved(Pos2::new(60.0, 120.0))]);
        h.step(Vec::new());
        assert!(h.app.supports.edit.aim.is_none());
    }

    /// Drawing was on out of the box before; a saved "on" from then must not
    /// take the left drag from the camera again.
    #[test]
    fn old_saved_drawing_setting_is_dropped() {
        let old: crate::support_tools::ToolPrefs =
            serde_json::from_str(r#"{"draw": true, "draw_gap_mm": 2.0}"#).unwrap();
        let mut e = crate::support_tools::EditState::default();
        old.apply(&mut e);
        assert!(!e.draw);
        assert_eq!(e.draw_gap_mm, 2.0);
        let new: crate::support_tools::ToolPrefs =
            serde_json::from_str(r#"{"draw_by_drag": true}"#).unwrap();
        new.apply(&mut e);
        assert!(e.draw);
    }

    /// Drawing supports with a pen: pressing harder spreads them out or
    /// (by support size) gives light, medium or heavy ones, pressing harder
    /// where one was just drawn makes it heavier, and Shift+drag removes.
    #[test]
    fn pen_pressure_shapes_drawn_supports() {
        use rs_supports::SupportPreset;
        let mut h = Harness::new();
        let id = h.add_tee();
        h.click("1  Prepare");
        h.app.tool = Tool::AddSupport;
        h.settle();
        h.click("Draw by dragging");
        assert!(h.app.supports.edit.draw);
        assert!(h.has("Pen pressure Spacing") && h.has("Pen pressure Support size"));
        let o = h.app.scene.object(id).unwrap();
        let b = o.mesh.bounds_transformed(&o.transform);
        let cam = &mut h.app.viewport.as_mut().unwrap().camera;
        cam.set_view(20.0, -30.0);
        cam.target = b.center();
        cam.distance = 90.0;
        h.step(Vec::new());
        let under =
            |dx: f64| rs_mesh::Vec3::new(b.min.x + dx, (b.min.y + b.max.y) / 2.0, b.min.z + 10.0);
        // A pen stroke through `path`, each point with its force.
        let pen = |h: &mut Harness, path: &[(Pos2, f32)]| {
            let touch = |pos, phase, force| Event::Touch {
                device_id: egui::TouchDeviceId(0),
                id: egui::TouchId(0),
                phase,
                pos,
                force: Some(force),
            };
            let (a, fa) = path[0];
            h.step(vec![Event::PointerMoved(a)]);
            h.step(vec![
                Event::PointerButton {
                    pos: a,
                    button: PointerButton::Primary,
                    pressed: true,
                    modifiers: h.modifiers,
                },
                touch(a, egui::TouchPhase::Start, fa),
            ]);
            for &(q, f) in &path[1..] {
                h.step(vec![
                    Event::PointerMoved(q),
                    touch(q, egui::TouchPhase::Move, f),
                ]);
            }
            let (z, fz) = path[path.len() - 1];
            h.step(vec![
                Event::PointerButton {
                    pos: z,
                    button: PointerButton::Primary,
                    pressed: false,
                    modifiers: h.modifiers,
                },
                touch(z, egui::TouchPhase::End, fz),
            ]);
            h.step(Vec::new());
        };
        let (from, to) = (h.project(under(2.0)), h.project(under(10.0)));
        let line = |force: f32| -> Vec<(Pos2, f32)> {
            (0..=8)
                .map(|k| (from + (to - from) * (k as f32 / 8.0), force))
                .collect()
        };
        let tips = |h: &Harness| -> Vec<rs_mesh::Vec3> {
            h.app
                .scene
                .supports
                .iter()
                .map(|s| rs_mesh::Vec3::new(s.tip[0], s.tip[1], s.tip[2]))
                .collect()
        };
        let point = |s: &rs_scene::ParametricSupport| {
            s.settings
                .as_ref()
                .and_then(|t| t.tip.as_ref())
                .map(|t| t.point_diameter)
        };

        // Spacing: pressing fully doubles the 1 mm spacing.
        pen(&mut h, &line(1.0));
        let t = tips(&h);
        assert!((3..=5).contains(&t.len()), "{} supports", t.len());
        for (i, p) in t.iter().enumerate() {
            for q in &t[i + 1..] {
                assert!((*p - *q).length() > 1.9, "{p:?} {q:?}");
            }
        }
        h.app.undo();
        assert!(h.app.scene.supports.is_empty());

        // Support size: a light touch draws light supports; pressing hard
        // at the end makes the last one heavy.
        h.click("Pen pressure Support size");
        let shape = h.app.supports.settings.clone();
        assert!(h.has("Light below") && h.has("Heavy above"));
        let mut path = line(0.1);
        path.extend([(to, 0.5), (to, 0.9)]);
        pen(&mut h, &path);
        let n = h.app.scene.supports.len();
        assert!((6..=10).contains(&n), "{n} supports: {:?}", h.app.message);
        let light = SupportPreset::Light.settings().tip.unwrap().point_diameter;
        let heavy = SupportPreset::Heavy.settings().tip.unwrap().point_diameter;
        let sizes: Vec<Option<f64>> = h.app.scene.supports.iter().map(point).collect();
        assert_eq!(
            sizes.iter().filter(|&&d| d == Some(light)).count(),
            n - 1,
            "{sizes:?}"
        );
        let last = h
            .app
            .scene
            .supports
            .iter()
            .max_by(|a, b| {
                let d = |s: &rs_scene::ParametricSupport| {
                    (rs_mesh::Vec3::new(s.tip[0], s.tip[1], s.tip[2]) - under(10.0)).length()
                };
                d(b).total_cmp(&d(a))
            })
            .unwrap();
        assert_eq!(point(last), Some(heavy), "{sizes:?}");
        // Agents read the same sizes from the support list.
        let listed = h.agent_ok("get_supports", serde_json::json!({}));
        let listed: Vec<f64> = listed["supports"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| s["contact_diameter"].as_f64().unwrap())
            .collect();
        let near = |a: f64, b: f64| (a - b).abs() < 1e-3;
        assert_eq!(listed.iter().filter(|&&d| near(d, light)).count(), n - 1);
        assert!(listed.iter().any(|&d| near(d, heavy)), "{listed:?}");
        // The current shape settings are left as they were.
        assert_eq!(h.app.supports.settings, shape);
        h.picture("pen-drawn-supports");

        // A mouse counts as half pressure: medium supports.
        h.app.undo();
        drag_from_to(&mut h, from, to);
        let medium = SupportPreset::Medium.settings().tip.unwrap().point_diameter;
        assert!(!h.app.scene.supports.is_empty());
        assert!(
            h.app
                .scene
                .supports
                .iter()
                .all(|s| point(s) == Some(medium))
        );

        // Shift+drag over them removes them, as one undo step.
        let before = h.app.scene.supports.len();
        h.modifiers = Modifiers::SHIFT;
        drag_from_to(&mut h, from, to);
        h.modifiers = Modifiers::NONE;
        assert!(h.app.scene.supports.is_empty(), "{:?}", h.app.message);
        assert!(
            h.app
                .message
                .as_ref()
                .is_some_and(|m| m.0.contains("Removed"))
        );
        h.app.undo();
        assert_eq!(h.app.scene.supports.len(), before);
    }

    #[test]
    fn fill_line_between_two_supports() {
        let mut h = Harness::new();
        let id = h.add_tee();
        h.click("1  Prepare");
        let o = h.app.scene.object(id).unwrap();
        let b = o.mesh.bounds_transformed(&o.transform);
        let y = (b.min.y + b.max.y) / 2.0;
        // Two supports under the slab's left wing, 6 mm apart, their 9 mm
        // discs clear of the stem.
        for x in [0.5, 6.5] {
            let route = crate::supports::add_at(
                &mut h.app,
                id,
                rs_mesh::Vec3::new(b.min.x + x, y, b.min.z + 10.0),
                -rs_mesh::Vec3::Z,
            );
            assert_eq!(route, Ok(rs_supports::Route::Plate));
        }
        h.app.supports.edit.selected = h.app.scene.supports.iter().map(|s| s.id.clone()).collect();
        h.step(Vec::new());
        h.click("Selected supports More…");
        h.click("Fill line");
        // 6 mm at the 2 mm spacing: 2 between.
        assert_eq!(h.app.scene.supports.len(), 4, "{:?}", h.app.message);
        assert!(
            h.app.scene.supports[2..]
                .iter()
                .all(|s| (s.tip[2] - (b.min.z + 10.0)).abs() < 1e-6)
        );
    }

    #[test]
    fn supports_added_on_the_tee_follow_the_click_rules() {
        let mut h = Harness::new();
        let id = h.add_tee();
        h.click("1  Prepare");
        let o = h.app.scene.object(id).unwrap();
        let b = o.mesh.bounds_transformed(&o.transform);
        let y = (b.min.y + b.max.y) / 2.0;
        let v = rs_mesh::Vec3::new;
        let axis = |s: &rs_scene::ParametricSupport| {
            rs_supports::support_axis(s, &rs_supports::BuildOptions::default())
        };

        // The slab's end faces sideways: the tip leans 60° from down (the
        // most it may), out from the end, and the shaft drops to the plate.
        let end = v(b.min.x, y, b.min.z + 11.5);
        let route = crate::supports::add_at(&mut h.app, id, end, -rs_mesh::Vec3::X);
        assert_eq!(route, Ok(rs_supports::Route::Plate));
        let s = h.app.scene.supports.last().unwrap().clone();
        let lean = v(s.tip_normal[0], s.tip_normal[1], s.tip_normal[2]);
        assert!((lean.z + 0.5).abs() < 1e-9 && lean.x < -0.86, "{lean:?}");
        let a = axis(&s);
        assert!(a.tip_join.x < end.x - 2.5, "{a:?}");
        assert!((a.base.x - a.tip_join.x).abs() < 1e-9 && a.base.z == 0.0);

        // Right beside the column the tip's cone runs into it, and no other
        // way has room for the tip: it becomes a mini onto the column.
        let column_x = b.min.x + 12.0;
        let tip = v(column_x - 0.5, y, b.min.z + 10.0);
        let route = crate::supports::add_at(&mut h.app, id, tip, -rs_mesh::Vec3::Z);
        assert_eq!(route, Ok(rs_supports::Route::Mini));
        let s = h.app.scene.supports.last().unwrap().clone();
        assert!(s.mini && s.base_on_model);
        assert!(
            (s.base[0] - column_x).abs() < 1e-6 && s.base[2] < tip.z,
            "{s:?}"
        );

        // On the plate, the column's foot is too low for a support.
        let before = h.app.scene.supports.len();
        let foot = v(b.min.x + 15.0, y, b.min.z);
        let route = crate::supports::add_at(&mut h.app, id, foot, -rs_mesh::Vec3::Z);
        assert_eq!(route, Err(rs_supports::RouteRefusal::TipTooLow));
        assert_eq!(h.app.scene.supports.len(), before);

        // Each added support is one undo step.
        h.app.undo();
        assert_eq!(h.app.scene.supports.len(), before - 1);
    }

    #[test]
    fn bracing_presets_and_settings_shape_the_braces() {
        let mut h = Harness::new();
        support_tee(&mut h);
        let plain = h.app.scene.supports.len();
        h.click("Bracing and plate grid");
        h.click("Brace selected model");
        let braces = |h: &Harness| {
            h.app
                .scene
                .supports
                .iter()
                .filter(|s| s.parent_tip_id.is_some() && s.parent_base_id.is_some())
                .count()
        };
        let default = braces(&h);
        assert!(default > 0, "{plain} supports, no braces");
        h.picture("bracing-default");
        h.click("Remove braces");
        assert_eq!(braces(&h), 0);

        // Crossed braces at every step: more of them, and the panel shows
        // the Strong preset when its values are chosen.
        h.click_near("Crossed", "Pattern");
        h.click("Brace selected model");
        let crossed = braces(&h);
        assert!(crossed > default, "{default} → {crossed}");
        h.click("Remove braces");
        h.click("Strong");
        assert_eq!(
            h.app.supports.edit.bracing,
            crate::support_tools::bracing_presets()[1].1
        );
        h.click("Default");
        assert_eq!(
            h.app.supports.edit.bracing,
            rs_supports::BracingOptions::default()
        );
    }

    #[test]
    fn cut_with_alignment_pegs() {
        let mut h = Harness::new();
        h.add_block([20.0, 20.0, 20.0]);
        h.click("Cut and split");
        h.click("Add alignment pegs");
        h.click("Cut");
        let msg = h.app.message.clone().map(|m| m.0).unwrap_or_default();
        assert!(msg.contains("with 1 alignment peg"), "{msg}");
        let models: Vec<_> = h
            .app
            .scene
            .objects
            .iter()
            .filter(|o| o.kind == rs_scene::ObjectKind::Model)
            .collect();
        assert_eq!(models.len(), 2);
        let bottom = models.iter().find(|o| o.name.ends_with("bottom")).unwrap();
        let top = models.iter().find(|o| o.name.ends_with("top")).unwrap();
        // The peg stands 3 mm out of the bottom part's cut face...
        let b = bottom.world_bounds();
        assert!((b.max.z - 13.0).abs() < 1e-3, "{b:?}");
        // ...and the top part has a socket 0.2 mm wider each side.
        let sockets: Vec<_> = h
            .app
            .children_of(top.id)
            .into_iter()
            .filter_map(|c| h.app.scene.object(c))
            .filter(|c| c.kind == rs_scene::ObjectKind::Hole)
            .map(|c| c.world_bounds())
            .collect();
        assert_eq!(sockets.len(), 1);
        let s = sockets[0];
        assert!((s.size().x - 3.4).abs() < 1e-3 && s.min.z < 10.0 && (s.max.z - 13.2).abs() < 1e-3);
        // A cut without pegs adds none.
        let mut h = Harness::new();
        h.add_block([20.0, 20.0, 20.0]);
        h.click("Cut and split");
        h.click("Cut");
        assert!(
            h.app
                .scene
                .objects
                .iter()
                .all(|o| o.kind != rs_scene::ObjectKind::Hole)
        );
        assert!(h.app.message.clone().unwrap().0.ends_with("into 2 parts"));
    }

    /// An agent sets the peg's length and tip and puts it on the top part:
    /// the peg hangs out of the top part's face into a socket below.
    #[test]
    fn swapped_long_pegs_with_a_chamfer() {
        use serde_json::json;
        let mut h = Harness::new();
        h.add_block([20.0, 20.0, 20.0]);
        h.agent_ok("click", json!({"name": "Cut and split"}));
        h.agent_ok("click", json!({"name": "Add alignment pegs"}));
        h.agent_ok("set_value", json!({"name": "Peg length", "value": 5}));
        h.agent_ok("set_value", json!({"name": "Tip chamfer", "value": 0.5}));
        h.agent_ok("click", json!({"name": "Pegs on the second part"}));
        let c = &h.app.model_ops.cut;
        assert!(c.pegs_swapped && c.peg_len_mm == 5.0 && c.peg_chamfer_mm == 0.5);
        h.agent_ok("click", json!({"name": "Cut"}));
        let part = |h: &Harness, end: &str| {
            h.app
                .scene
                .objects
                .iter()
                .find(|o| o.kind == rs_scene::ObjectKind::Model && o.name.ends_with(end))
                .map(|o| (o.id, o.world_bounds()))
                .unwrap()
        };
        let (bottom, b) = part(&h, "bottom");
        let (_, t) = part(&h, "top");
        assert!((b.max.z - 10.0).abs() < 1e-3, "{b:?}");
        assert!((t.min.z - 5.0).abs() < 1e-3, "{t:?}");
        // The peg's tip is 0.5 mm narrower each side.
        let top = h
            .app
            .scene
            .objects
            .iter()
            .find(|o| o.name.ends_with("top"))
            .unwrap();
        let tip: Vec<_> = top
            .mesh
            .positions
            .iter()
            .map(|p| {
                top.transform.transform_point(rs_mesh::Vec3::new(
                    f64::from(p[0]),
                    f64::from(p[1]),
                    f64::from(p[2]),
                ))
            })
            .filter(|p| (p.z - 5.0).abs() < 1e-3)
            .collect();
        let wide = tip
            .iter()
            .map(|p| (p.x - t.center().x).abs())
            .fold(0.0, f64::max);
        assert!((wide - 1.0).abs() < 1e-3, "{wide}");
        let sockets: Vec<_> = h
            .app
            .children_of(bottom)
            .into_iter()
            .filter_map(|c| h.app.scene.object(c))
            .filter(|c| c.kind == rs_scene::ObjectKind::Hole)
            .map(|c| c.world_bounds())
            .collect();
        assert_eq!(sockets.len(), 1);
        let s = sockets[0];
        assert!(
            (s.min.z - 4.8).abs() < 1e-3 && (s.max.z - 10.5).abs() < 1e-3,
            "{s:?}"
        );
    }

    /// A cut tilted 30° about X with a round peg: the parts and the peg
    /// together hold the block's volume, the cut face slopes, and the
    /// socket goes into the top part.
    #[test]
    fn tilted_cut_with_a_round_peg() {
        let mut h = Harness::new();
        h.add_block([20.0, 20.0, 20.0]);
        h.click("Cut and split");
        h.app.model_ops.cut.tilt_deg = [30.0, 0.0];
        h.app.model_ops.cut.preview = true;
        h.step(Vec::new());
        let n = h.app.model_ops.cut.normal();
        let s = 30f64.to_radians().sin_cos();
        assert!(
            (n - rs_mesh::Vec3::new(0.0, -s.0, s.1)).length() < 1e-9,
            "{n:?}"
        );
        h.click("Add alignment pegs");
        h.click("Round");
        h.look_at_models();
        h.step(Vec::new());
        h.picture("tilted_cut_plane");
        h.click("Cut");
        let msg = h.app.message.clone().map(|m| m.0).unwrap_or_default();
        assert!(msg.contains("with 1 alignment peg"), "{msg}");
        let models: Vec<_> = h
            .app
            .scene
            .objects
            .iter()
            .filter(|o| o.kind == rs_scene::ObjectKind::Model)
            .collect();
        assert_eq!(models.len(), 2);
        let volume: f64 = models
            .iter()
            .map(|o| o.mesh.signed_volume() * o.transform.det3())
            .sum();
        // Peg: radius 1.5 mm, 1.5 mm into its part and 3 mm out of it.
        let peg = std::f64::consts::PI * 1.5 * 1.5 * 4.5;
        assert!((volume - 8000.0 - peg).abs() < 1.0, "{volume}");
        let top = models.iter().find(|o| o.name.ends_with("top")).unwrap();
        let b = top.world_bounds();
        // The sloping face: the top part reaches lower at the front.
        assert!(b.min.z < 10.0 - 5.0, "{b:?}");
        let holes = h
            .app
            .children_of(top.id)
            .into_iter()
            .filter(|c| {
                h.app
                    .scene
                    .object(*c)
                    .is_some_and(|o| o.kind == rs_scene::ObjectKind::Hole)
            })
            .count();
        assert_eq!(holes, 1);
    }

    #[test]
    fn plugs_for_drain_holes() {
        let mut h = Harness::new();
        let id = h.add_block([20.0, 20.0, 20.0]);
        // A 3 mm hole 3 mm into the side of the solid block.
        let side = h.app.scene.object(id).unwrap().world_bounds();
        let at = rs_mesh::Vec3::new(side.max.x, side.center().y, side.center().z);
        crate::panels::add_drain_hole_deep(&mut h.app, id, at, rs_mesh::Vec3::X, 3.0);
        h.step(Vec::new());
        h.click("Hollow and drain holes");
        h.click("Make 1 plug(s)");
        let plug = h
            .app
            .scene
            .objects
            .iter()
            .find(|o| o.name == "Plug 1")
            .unwrap_or_else(|| panic!("{:?}", h.app.message));
        let b = plug.world_bounds();
        // Standing on the plate beside the block, 3 mm long, 0.2 mm narrower.
        assert!(
            b.min.z.abs() < 1e-3 && (b.size().z - 3.0).abs() < 1e-3,
            "{b:?}"
        );
        assert!(
            (b.size().x - 2.8).abs() < 1e-3 && b.min.x > side.max.x,
            "{b:?}"
        );
        // A looser fit: a wider gap, set as the field is.
        h.agent_ok(
            "set_value",
            serde_json::json!({"name": "Plug gap", "value": 0.3}),
        );
        assert_eq!(h.app.settings.prefs.plug_gap_mm, 0.3);
        h.click("Make 1 plug(s)");
        let plug = h.app.scene.objects.iter().find(|o| o.name == "Plug 2");
        let b = plug.expect("a second plug").world_bounds();
        assert!((b.size().x - 2.4).abs() < 1e-3, "{b:?}");
    }

    /// Drain holes cut into the model itself ("bake holes"): the hole
    /// objects go, the model loses their volume, and one undo puts them
    /// back.
    #[test]
    fn drain_holes_cut_in_for_good() {
        let mut h = Harness::new();
        let id = h.add_block([20.0, 20.0, 20.0]);
        let side = h.app.scene.object(id).unwrap().world_bounds();
        let at = rs_mesh::Vec3::new(side.max.x, side.center().y, side.center().z);
        crate::panels::add_drain_hole_deep(&mut h.app, id, at, rs_mesh::Vec3::X, 3.0);
        h.step(Vec::new());
        let volume = |h: &Harness| h.app.scene.object(id).unwrap().mesh.signed_volume();
        let holes = |h: &Harness| crate::model_ops::drain_holes(&h.app, id).len();
        assert_eq!(holes(&h), 1);
        h.click("Hollow and drain holes");
        h.click("Cut holes into the model");
        assert_eq!(holes(&h), 0, "{:?}", h.app.message);
        assert!(
            h.app
                .scene
                .objects
                .iter()
                .all(|o| o.kind != rs_scene::ObjectKind::Hole)
        );
        // A 3 mm hole, 3 mm deep.
        let cut = 8000.0 - volume(&h);
        assert!(
            (cut - std::f64::consts::PI * 1.5 * 1.5 * 3.0).abs() < 0.3,
            "{cut}"
        );
        h.app.undo();
        assert_eq!(holes(&h), 1);
        assert!((volume(&h) - 8000.0).abs() < 1e-6);
    }

    /// Each drain hole's width, depth and shape, changed in place from the
    /// hole section, one undo step each.
    #[test]
    fn each_drain_hole_changes_in_place() {
        use crate::copy_settings::hole_settings;
        let mut h = Harness::new();
        let id = h.add_block([20.0, 20.0, 20.0]);
        let side = h.app.scene.object(id).unwrap().world_bounds();
        for y in [-4.0, 4.0] {
            let at = rs_mesh::Vec3::new(side.max.x, side.center().y + y, side.center().z);
            crate::panels::add_drain_hole_deep(&mut h.app, id, at, rs_mesh::Vec3::X, 3.0);
        }
        h.step(Vec::new());
        // On a model scaled up, sizes are as printed.
        h.agent_ok(
            "set_model_placement",
            serde_json::json!({"id": id, "scale": [2.0, 2.0, 2.0]}),
        );
        let holes = h.app.children_of(id);
        let of = |h: &Harness, k: usize| {
            hole_settings(&h.app.scene.object(holes[k]).unwrap().world_mesh()).unwrap()
        };
        let (first, second) = (of(&h, 0), of(&h, 1));
        let made = h.app.hollow.drain_diameter_mm;
        assert!((first.diameter_mm - 2.0 * made).abs() < 1e-4, "{first:?}");
        h.click("Hollow and drain holes");
        h.click("Each drain hole (2)");
        h.agent_ok(
            "set_value",
            serde_json::json!({"name": "Hole 1 Width", "value": 4.0}),
        );
        assert!(
            (of(&h, 0).diameter_mm - 4.0).abs() < 1e-4,
            "{:?}",
            of(&h, 0)
        );
        assert!((of(&h, 0).depth_mm - first.depth_mm).abs() < 1e-4);
        assert_eq!(of(&h, 1), second);
        h.agent_ok(
            "set_value",
            serde_json::json!({"name": "Hole 2 Depth", "value": 5.0}),
        );
        assert!((of(&h, 1).depth_mm - 5.0).abs() < 1e-4, "{:?}", of(&h, 1));
        // As an agent ticks it, by its name.
        h.agent_ok("click", serde_json::json!({"name": "Hole 2 Square"}));
        assert_eq!(of(&h, 1).sides, 4);
        // Still where it was, pointing the same way.
        let axis = |h: &Harness, k: usize| {
            rs_hollow::hole_axis(&h.app.scene.object(holes[k]).unwrap().world_mesh()).unwrap()
        };
        assert!((axis(&h, 1).start.y - axis(&h, 0).start.y - 16.0).abs() < 1e-3);
        h.app.undo();
        assert_eq!(of(&h, 1).sides, second.sides);
        h.app.undo();
        assert!((of(&h, 1).depth_mm - second.depth_mm).abs() < 1e-4);
        h.app.undo();
        assert!((of(&h, 0).diameter_mm - first.diameter_mm).abs() < 1e-4);
    }

    /// With the drain hole tool, dragging a hole slides it over its model,
    /// turning square to each face it reaches, one undo step per drag.
    #[test]
    fn drain_holes_drag_along_the_surface() {
        use crate::copy_settings::hole_settings;
        use rs_mesh::Vec3;
        let mut h = Harness::new();
        let id = h.add_block([20.0, 20.0, 20.0]);
        let b = h.app.scene.object(id).unwrap().world_bounds();
        let c = b.center();
        let low = Vec3::new(b.max.x, c.y, c.z - 4.0);
        crate::panels::add_drain_hole_deep(&mut h.app, id, low, Vec3::X, 3.0);
        let hole = h.app.children_of(id)[0];
        let world = |h: &Harness| h.app.scene.object(hole).unwrap().world_mesh();
        // Where the hole enters the model, and which way it goes in.
        let entry = |h: &Harness| {
            let a = rs_hollow::hole_axis(&world(h)).unwrap();
            let w = (a.end - a.start).normalized();
            (a.start + w * rs_hollow::HOLE_OUTSIDE_MARGIN_MM, w)
        };
        let size = hole_settings(&world(&h)).unwrap();
        h.click("Hollow and drain holes");
        h.click("Place drain holes");
        let cam = &mut h.app.viewport.as_mut().unwrap().camera;
        cam.set_view(60.0, 30.0);
        cam.target = c;
        cam.distance = 90.0;
        h.step(Vec::new());
        let near = |p: Vec3, q: Vec3| (p - q).length() < 0.3;

        // Up the same face.
        let high = Vec3::new(b.max.x, c.y, c.z + 4.0);
        let (from, to) = (h.project(low), h.project(high));
        drag_from_to(&mut h, from, to);
        let (at, inward) = entry(&h);
        assert!(near(at, high), "{at:?}");
        assert!(near(inward, -Vec3::X), "{inward:?}");
        assert_eq!(hole_settings(&world(&h)), Some(size));
        // Moved, not another one placed.
        assert_eq!(h.app.children_of(id), vec![hole]);

        // Over the edge onto the top: it turns to go straight down.
        let top = Vec3::new(c.x + 5.0, c.y, b.max.z);
        let (from, to) = (h.project(high), h.project(top));
        drag_from_to(&mut h, from, to);
        let (at, inward) = entry(&h);
        assert!(near(at, top), "{at:?}");
        assert!(near(inward, -Vec3::Z), "{inward:?}");

        h.app.undo();
        assert!(near(entry(&h).0, high));
        h.app.undo();
        assert!(near(entry(&h).0, low));
    }

    /// Agents read each drain hole's size and entry point and move it as a
    /// person does: a drag from its entry point with the drain hole tool.
    #[test]
    fn agents_see_and_drag_drain_holes() {
        use serde_json::json;
        let mut h = Harness::new();
        let id = h.add_block([20.0, 20.0, 20.0]);
        let b = h.app.scene.object(id).unwrap().world_bounds();
        let c = b.center();
        let low = rs_mesh::Vec3::new(b.max.x, c.y, c.z - 4.0);
        crate::panels::add_drain_hole_deep(&mut h.app, id, low, rs_mesh::Vec3::X, 3.0);
        // One on the far side, out of sight.
        let far = rs_mesh::Vec3::new(b.min.x, c.y, c.z);
        crate::panels::add_drain_hole_deep(&mut h.app, id, far, -rs_mesh::Vec3::X, 3.0);
        let cam = &mut h.app.viewport.as_mut().unwrap().camera;
        cam.set_view(60.0, 30.0);
        cam.target = c;
        cam.distance = 90.0;
        h.agent_ok("click", json!({"name": "Hollow and drain holes"}));
        h.agent_ok("click", json!({"name": "Place drain holes"}));
        let hole = |h: &mut Harness| {
            let st = h.agent_ok("get_state", json!({}));
            st["models"]
                .as_array()
                .unwrap()
                .iter()
                .find(|m| m["kind"] == "hole" && m["drain_hole"]["inward"][0] == json!(-1.0))
                .map(|m| m["drain_hole"].clone())
                .expect("the hole is listed")
        };
        let st = h.agent_ok("get_state", json!({}));
        let hidden = st["models"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["kind"] == "hole" && m["drain_hole"]["inward"][0] == json!(1.0))
            .expect("the far hole is listed");
        assert!(
            hidden["drain_hole"]["entry_on_screen"].is_null(),
            "{hidden}"
        );
        let d = hole(&mut h);
        assert_eq!(d["diameter_mm"], json!(3.0), "{d}");
        assert_eq!(d["depth_mm"], json!(3.0), "{d}");
        assert_eq!(d["square"], json!(false));
        assert_eq!(d["inward"], json!([-1.0, 0.0, 0.0]));
        assert_eq!(d["entry_mm"], json!([b.max.x, c.y, c.z - 4.0]));
        let to = h.agent_ok(
            "point_on_screen",
            json!({"x": b.max.x, "y": c.y, "z": c.z + 4.0}),
        );
        h.agent_ok(
            "drag",
            json!({"from": d["entry_on_screen"], "to": [to["x"], to["y"]]}),
        );
        let e = hole(&mut h)["entry_mm"].clone();
        let z = e[2].as_f64().unwrap();
        assert!((z - (c.z + 4.0)).abs() < 0.3, "{e}");
    }

    #[test]
    fn zero_toggles_the_orthographic_view() {
        let mut h = Harness::new();
        h.add_block([20.0, 20.0, 40.0]);
        h.key(Modifiers::NONE, Key::Num0);
        assert!(h.app.viewport.as_ref().unwrap().camera.ortho);
        h.key(Modifiers::NONE, Key::Num3);
        h.picture("ortho-front");
        h.key(Modifiers::NONE, Key::Num0);
        assert!(!h.app.viewport.as_ref().unwrap().camera.ortho);
    }

    #[test]
    fn panels_follow_the_window_size() {
        let mut h = Harness::new();
        h.add_block([10.0, 10.0, 10.0]);
        let panel_w = |h: &Harness| h.screen.x - h.app.view_rect.unwrap().right();
        // Drag the panel's edge 100 points wider.
        let edge = Pos2::new(SCREEN.x - panel_w(&h) + 2.0, 400.0);
        let to = edge - egui::vec2(100.0, 0.0);
        let press = |pos, pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        h.step(vec![Event::PointerMoved(edge)]);
        h.step(vec![press(edge, true)]);
        for i in 1..=10 {
            h.step(vec![Event::PointerMoved(
                edge - egui::vec2(10.0 * i as f32, 0.0),
            )]);
        }
        h.step(vec![press(to, false)]);
        h.step(vec![Event::PointerMoved(Pos2::new(600.0, 400.0))]);
        h.step(Vec::new());
        let wide = panel_w(&h);
        assert!(wide > 440.0, "dragged to {wide}");
        // A small window: the panel narrows with it and the view keeps room.
        h.screen = egui::vec2(700.0, 560.0);
        h.step(Vec::new());
        h.step(Vec::new());
        let small = panel_w(&h);
        assert!(small < wide, "{small} vs {wide}");
        assert!(
            h.app.view_rect.unwrap().width() >= 300.0,
            "{:?}",
            h.app.view_rect
        );
        // Back to the large window: the panel grows back.
        h.screen = SCREEN;
        h.step(Vec::new());
        h.step(Vec::new());
        assert!(
            (panel_w(&h) - wide).abs() < 2.0,
            "{} vs {wide}",
            panel_w(&h)
        );
    }

    #[test]
    fn a_cup_high_on_a_solid_model_is_vented_by_one_click() {
        let mut h = Harness::new();
        // An open box on top of a solid block standing on the plate: the
        // cup is 15 mm up, so it must be vented through a wall.
        let v = rs_mesh::Vec3::new;
        let mut m = rs_mesh::cuboid(v(0.0, 0.0, 0.0), v(20.0, 20.0, 17.0));
        for (a, b) in [
            (v(0.0, 0.0, 17.0), v(2.0, 20.0, 25.0)),
            (v(18.0, 0.0, 17.0), v(20.0, 20.0, 25.0)),
            (v(2.0, 0.0, 17.0), v(18.0, 2.0, 25.0)),
            (v(2.0, 18.0, 17.0), v(18.0, 20.0, 25.0)),
        ] {
            m.append(&rs_mesh::cuboid(a, b));
        }
        h.add_mesh(m);
        assert_eq!(h.check_cups(), 1);
        h.click("Add drain hole to cup 1");
        assert_eq!(h.check_cups(), 0, "{:?}", h.app.message);
    }

    #[test]
    fn auto_orient_reports_the_area_needing_supports() {
        let mut h = Harness::new();
        let id = h.add_tee();
        h.click("Orientation");
        h.click("Auto-orient");
        h.settle();
        let msg = h.app.message.clone().map(|m| m.0).unwrap_or_default();
        assert!(
            msg.starts_with("Oriented (standard): overhangs")
                && msg.contains("orientations compared"),
            "{msg}"
        );
        // The T no longer stands as loaded (slab up on its column).
        let rot = h.app.placements[&id].rot;
        assert!(rot.iter().any(|a| a.abs() > 1.0), "{rot:?}");
        h.picture("auto-orient");
    }

    #[test]
    fn other_orient_goals_try_supports_and_report_them() {
        let mut h = Harness::new();
        h.add_tee();
        h.app.orient.preset = rs_orient::Preset::MinimiseSupports;
        h.click("Orientation");
        h.click("Auto-orient");
        h.settle();
        let msg = h.app.message.clone().map(|m| m.0).unwrap_or_default();
        assert!(
            msg.starts_with("Oriented: about") && msg.contains("tried with supports"),
            "{msg}"
        );
    }

    #[test]
    fn touching_models_are_warned_about_until_moved_apart() {
        let mut h = Harness::new();
        let a = h.add_block([10.0, 10.0, 5.0]);
        let b = h.add_block([10.0, 10.0, 5.0]);
        let at = |h: &mut Harness, id: u64, x: f64, y: f64| {
            let p = h.app.placements.get_mut(&id).unwrap();
            p.pos[0] = x;
            p.pos[1] = y;
            h.app.apply_placement(id);
        };
        at(&mut h, a, 0.0, 0.0);
        at(&mut h, b, 5.0, 0.0);
        assert_eq!(crate::edit::overlapping(&mut h.app), [(a, b)]);
        assert!(
            crate::edit::plate_warnings(&mut h.app)
                .iter()
                .any(|w| w.text.contains("may touch"))
        );
        at(&mut h, b, 12.0, 0.0);
        assert!(crate::edit::overlapping(&mut h.app).is_empty());
        // Turned 45° off the corner: the boxes overlap, the blocks do not.
        h.app.placements.get_mut(&b).unwrap().rot[2] = 45.0;
        at(&mut h, b, 11.0, 8.0);
        let (ba, bb) = (
            h.app.scene.object(a).unwrap().world_bounds(),
            h.app.scene.object(b).unwrap().world_bounds(),
        );
        assert!(bb.min.x < ba.max.x && bb.min.y < ba.max.y, "{ba:?} {bb:?}");
        assert!(crate::edit::overlapping(&mut h.app).is_empty());
    }

    #[test]
    fn prepare_everything_orients_supports_and_arranges() {
        let mut h = Harness::new();
        let a = h.add_tee();
        let b = h.add_tee();
        let kept = h.add_block([8.0, 8.0, 8.0]);
        // The block already has a hand-placed support: it is left alone.
        let o = h.app.scene.object(kept).unwrap();
        let bb = o.mesh.bounds_transformed(&o.transform);
        // (On its side: its underside is on the plate, too low for one.
        // High enough that the support's disc stays clear of the block.)
        let route = crate::supports::add_at(
            &mut h.app,
            kept,
            rs_mesh::Vec3::new(bb.min.x, bb.min.y + 4.0, bb.min.z + 7.5),
            -rs_mesh::Vec3::X,
        );
        assert!(route.is_ok(), "{route:?} at {bb:?}");
        let hand: Vec<String> = h.app.scene.supports.iter().map(|s| s.id.clone()).collect();
        h.click("Prepare everything");
        h.settle();
        assert!(!crate::magic::running(&h.app));
        let msg = h.app.message.clone().map(|m| m.0).unwrap_or_default();
        assert!(
            msg.contains("Oriented and supported 3 models") && msg.contains("arranged"),
            "{msg}"
        );
        let of = |id: u64| {
            let key = crate::supports::obj_key(id);
            h.app
                .scene
                .supports
                .iter()
                .filter(|s| s.object_id_tip.as_deref() == Some(key.as_str()))
                .count()
        };
        assert!(of(a) > 0 && of(b) > 0, "{} {}", of(a), of(b));
        // P starts the hand-supported block over too: its own support
        // replaced by automatic ones.
        assert!(of(kept) > 0);
        assert!(!h.app.scene.supports.iter().any(|s| hand.contains(&s.id)));
        h.picture("prepare-everything");
        for id in [a, b] {
            assert!(h.app.placements[&id].pos[2] >= 1.0, "raised on supports");
        }
        // Arranged with room for each model's supports and raft too.
        assert!(crate::edit::overlapping(&mut h.app).is_empty());
        let built = crate::supports::built(&mut h.app);
        let (supports, rafts) = (built.supports.clone(), built.rafts.clone());
        let outline = |id: u64| {
            let o = h.app.scene.object(id).unwrap();
            let mut pts =
                rs_orient::arrange::ArrangeItem::from_meshes(&[(&o.mesh, &o.transform)]).points;
            for (s, m) in h.app.scene.supports.iter().zip(&supports) {
                if crate::supports::object_of(s) == Some(id) {
                    pts.extend(
                        m.positions
                            .iter()
                            .map(|p| [f64::from(p[0]), f64::from(p[1])]),
                    );
                }
            }
            for (_, m) in rafts.iter().filter(|r| r.0 == id) {
                pts.extend(
                    m.positions
                        .iter()
                        .map(|p| [f64::from(p[0]), f64::from(p[1])]),
                );
            }
            rs_orient::arrange::convex_hull(&pts)
        };
        let (oa, ob, ok) = (outline(a), outline(b), outline(kept));
        for (x, y) in [(&oa, &ob), (&oa, &ok), (&ob, &ok)] {
            assert!(!rs_orient::arrange::hulls_overlap(x, y), "{msg}");
        }
        // Arranged: the models (tilted now) keep apart.
        let bvhs: Vec<rs_mesh::Bvh> = [a, b, kept]
            .iter()
            .map(|&id| rs_mesh::Bvh::build(&h.app.scene.object(id).unwrap().world_mesh()))
            .collect();
        for i in 0..3 {
            for j in i + 1..3 {
                assert!(
                    bvhs[i].closest_pair(&bvhs[j], 0.5).is_none(),
                    "{i} and {j} touch: {msg}"
                );
            }
        }
    }

    #[test]
    fn supports_inside_a_hollow_model_hold_up_its_ceiling() {
        let mut h = Harness::new();
        let v = rs_mesh::Vec3::new;
        let id = h.add_block([30.0, 30.0, 20.0]);
        // A cavity 26 x 26 mm, its ceiling 2 mm under the top.
        let mut cavity = rs_mesh::cuboid(v(2.0, 2.0, 2.0), v(28.0, 28.0, 18.0));
        for t in &mut cavity.triangles {
            t.swap(1, 2);
        }
        h.app.scene.object_mut(id).unwrap().hollow_inner = Some(std::sync::Arc::new(cavity));
        h.app.placements.get_mut(&id).unwrap().pos[2] = 5.0;
        h.app.apply_placement(id);
        h.app.changed();
        h.click("1  Prepare");
        h.settle();
        let o = h.app.scene.object(id).unwrap();
        let b = o.mesh.bounds_transformed(&o.transform);
        let ceiling = b.min.z + 18.0;
        let inside = |h: &Harness| {
            h.app
                .scene
                .supports
                .iter()
                .filter(|s| (s.tip[2] - ceiling).abs() < 1.0)
                .count()
        };
        h.click("Selected model");
        h.settle();
        assert!(!h.app.scene.supports.is_empty());
        assert_eq!(inside(&h), 0, "off by default");

        h.click("More automatic settings");
        h.click("Support inside hollow models");
        assert!(h.app.supports.auto.interior);
        h.click("Selected model");
        h.settle();
        let n = inside(&h);
        assert!(n >= 4, "{n} supports under the cavity ceiling");
        for s in h
            .app
            .scene
            .supports
            .iter()
            .filter(|s| (s.tip[2] - ceiling).abs() < 1.0)
        {
            assert!(s.base_on_model, "stands on the cavity floor");
            assert!((s.base[2] - (b.min.z + 2.0)).abs() < 1.0, "{:?}", s.base);
        }
        // Standing in the cavity is not passing through the model.
        let through = crate::support_filters::find_inside(&mut h.app);
        assert!(through.is_empty(), "{through:?}");
    }

    /// Supports standing in a hollow model's cavity are marked as such
    /// ("in fill"), and Show and select can hide or select just them.
    #[test]
    fn supports_inside_a_hollow_model_form_their_own_group() {
        use crate::support_filters::{Group, hidden, ids_in};
        let mut h = Harness::new();
        let v = rs_mesh::Vec3::new;
        let id = h.add_block([30.0, 30.0, 20.0]);
        let mut cavity = rs_mesh::cuboid(v(2.0, 2.0, 2.0), v(28.0, 28.0, 18.0));
        for t in &mut cavity.triangles {
            t.swap(1, 2);
        }
        h.app.scene.object_mut(id).unwrap().hollow_inner = Some(std::sync::Arc::new(cavity));
        h.app.placements.get_mut(&id).unwrap().pos[2] = 5.0;
        h.app.apply_placement(id);
        h.app.changed();
        h.click("1  Prepare");
        h.settle();
        h.click("More automatic settings");
        h.click("Support inside hollow models");
        h.click("Selected model");
        h.settle();
        let o = h.app.scene.object(id).unwrap();
        let ceiling = o.mesh.bounds_transformed(&o.transform).min.z + 18.0;
        let (inner, outer): (Vec<_>, Vec<_>) = h
            .app
            .scene
            .supports
            .iter()
            .partition(|s| (s.tip[2] - ceiling).abs() < 1.0);
        assert!(
            inner.len() >= 4 && !outer.is_empty(),
            "{} inside, {} outside; interior {}; message {:?}; tips {:?}",
            inner.len(),
            outer.len(),
            h.app.supports.auto.interior,
            h.app.message,
            h.app
                .scene
                .supports
                .iter()
                .map(|s| s.tip[2])
                .collect::<Vec<_>>()
        );
        assert!(inner.iter().all(|s| s.in_fill));
        assert!(outer.iter().all(|s| !s.in_fill));
        let cavity_ids: std::collections::BTreeSet<String> =
            inner.iter().map(|s| s.id.clone()).collect();
        assert_eq!(ids_in(&h.app, Group::Cavity), cavity_ids);
        // Agents see which supports stand in the cavity.
        let listed = h.agent_ok("get_supports", serde_json::json!({"limit": 1000}));
        let flagged: std::collections::BTreeSet<String> = listed["supports"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|s| s["in_hollow"] == serde_json::json!(true))
            .map(|s| s["id"].as_str().unwrap().to_string())
            .collect();
        assert_eq!(flagged, cavity_ids);

        h.click("Show and select");
        h.step(Vec::new());
        h.click("Select Inside hollow models");
        assert_eq!(h.app.supports.edit.selected, cavity_ids);
        h.click("Show Inside hollow models");
        for s in &h.app.scene.supports {
            assert_eq!(hidden(&h.app, s), s.in_fill, "{}", s.id);
        }
        h.click("Show all");

        // Kept through a project save and reopen.
        let dir = std::env::temp_dir().join(format!("rs-infill-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("hollow.rsproj");
        rs_scene::save_plates(std::slice::from_ref(&h.app.scene), &path).unwrap();
        let mut again = Harness::new();
        again.app.open_project(&path);
        assert_eq!(ids_in(&again.app, Group::Cavity), cavity_ids);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Supports lean around the model to the plate unless that is turned
    /// off, which stands more of them on the model.
    #[test]
    fn supports_lean_around_the_model_unless_turned_off() {
        let mut h = Harness::new();
        // A slab 20 mm up with a low step under half of it.
        let v = rs_mesh::Vec3::new;
        let mut m = rs_mesh::cuboid(v(-10.0, -10.0, 20.0), v(10.0, 10.0, 22.0));
        m.append(&rs_mesh::cuboid(v(0.0, -10.0, 0.0), v(10.0, 10.0, 4.0)));
        h.add_mesh(m);
        h.click("1  Prepare");
        let on_model = |h: &Harness| {
            h.app
                .scene
                .supports
                .iter()
                // Standing on the model, not branching off a column.
                .filter(|s| s.base_on_model && s.parent_base_id.is_none())
                .count()
        };
        assert_eq!(
            h.app.supports.auto.max_lean(),
            Some(rs_supports::DEFAULT_MAX_LEAN_DEG)
        );
        // Tips, not braces (there are as many either way).
        let tips = |h: &Harness| {
            h.app
                .scene
                .supports
                .iter()
                .filter(|s| s.parent_tip_id.is_none())
                .count()
        };
        h.click("Selected model");
        h.settle();
        let leaning = on_model(&h);
        let total = tips(&h);
        h.picture("supports-lean");

        h.click("Lean supports around the model");
        assert_eq!(h.app.supports.auto.max_lean(), None);
        h.click("Selected model");
        h.settle();
        assert_eq!(tips(&h), total);
        let standing = on_model(&h);
        assert!(
            leaning < standing,
            "on the step {leaning} leaning, {standing} not"
        );
    }

    /// Supports standing on a model, not the plate, are a group of their
    /// own: selected together and deleted, the plate's stay.
    #[test]
    fn supports_standing_on_a_model_form_their_own_group() {
        use crate::support_filters::{Group, ids_in};
        let mut h = Harness::new();
        // A slab 20 mm up with a low step under half of it.
        let v = rs_mesh::Vec3::new;
        let mut m = rs_mesh::cuboid(v(-10.0, -10.0, 20.0), v(10.0, 10.0, 22.0));
        m.append(&rs_mesh::cuboid(v(0.0, -10.0, 0.0), v(10.0, 10.0, 4.0)));
        h.add_mesh(m);
        h.click("1  Prepare");
        // Leaning off, so some stand on the model.
        h.click("Lean supports around the model");
        h.click("Selected model");
        h.settle();
        let on_model: std::collections::BTreeSet<String> = h
            .app
            .scene
            .supports
            .iter()
            .filter(|s| s.base_on_model)
            .map(|s| s.id.clone())
            .collect();
        let total = h.app.scene.supports.len();
        assert!(!on_model.is_empty() && on_model.len() < total);
        assert_eq!(ids_in(&h.app, Group::OnModel), on_model);

        h.click("Show and select");
        h.step(Vec::new());
        h.click("Select Standing on a model");
        assert_eq!(h.app.supports.edit.selected, on_model);
        h.key(Modifiers::NONE, Key::Delete);
        assert_eq!(h.app.scene.supports.len(), total - on_model.len());
        assert!(h.app.scene.supports.iter().all(|s| !s.base_on_model));
    }

    /// Press, move through `points` and release (a mouse drag).
    fn drag_through(h: &mut Harness, points: &[Pos2]) {
        let m = h.modifiers;
        h.step(vec![Event::PointerMoved(points[0])]);
        h.step(vec![Event::PointerButton {
            pos: points[0],
            button: PointerButton::Primary,
            pressed: true,
            modifiers: m,
        }]);
        for &p in &points[1..] {
            h.step(vec![Event::PointerMoved(p)]);
        }
        let last = *points.last().unwrap();
        h.step(vec![Event::PointerButton {
            pos: last,
            button: PointerButton::Primary,
            pressed: false,
            modifiers: m,
        }]);
        h.step(Vec::new());
    }

    #[test]
    fn lasso_mirror_and_paint_all() {
        let mut h = Harness::new();
        let id = h.add_tee();
        h.click("1  Prepare");
        h.click("Paint supports");
        h.click("Paint");
        h.click("Lasso");
        let o = h.app.scene.object(id).unwrap();
        let b = o.mesh.bounds_transformed(&o.transform);
        let cam = &mut h.app.viewport.as_mut().unwrap().camera;
        cam.set_view(0.0, -60.0);
        cam.target = b.center();
        cam.distance = 90.0;
        h.step(Vec::new());
        // A loop round the whole slab, seen from below: its underside
        // shows, its top does not.
        let z = b.min.z + 10.0;
        let corners = [
            (b.min.x - 2.0, b.min.y - 2.0),
            (b.max.x + 2.0, b.min.y - 2.0),
            (b.max.x + 2.0, b.max.y + 2.0),
            (b.min.x - 2.0, b.max.y + 2.0),
        ];
        let mut loop_pts = Vec::new();
        for k in 0..=8 {
            let (ax, ay) = corners[(k / 2) % 4];
            let (bx, by) = corners[(k / 2 + 1) % 4];
            let t = if k % 2 == 0 { 0.0 } else { 0.5 };
            loop_pts.push(h.project(rs_mesh::Vec3::new(
                ax + (bx - ax) * t,
                ay + (by - ay) * t,
                z,
            )));
        }
        drag_through(&mut h, &loop_pts);
        let msg = h.app.message.clone().expect("a message").0;
        assert!(
            msg.starts_with("Painted ") && !msg.starts_with("Painted 0"),
            "{msg}"
        );
        let paint = |h: &Harness| {
            let p = h.app.supports.edit.paint.as_ref().unwrap();
            p.triangles.clone()
        };
        let o = h.app.scene.object(id).unwrap();
        let world = o.world_mesh();
        let eye = h.app.viewport.as_ref().unwrap().camera.eye();
        let facing = |t: &u32| {
            let v = world.triangle(*t as usize);
            let c = (v[0] + v[1] + v[2]) * (1.0 / 3.0);
            (v[1] - v[0]).cross(v[2] - v[0]).dot(eye - c) > 0.0
        };
        let slab_bottom = |t: &u32| {
            let v = world.triangle(*t as usize);
            v.iter().all(|p| (p.z - z).abs() < 1e-3) && (v[1] - v[0]).cross(v[2] - v[0]).z < 0.0
        };
        let lassoed = paint(&h);
        assert!(lassoed.iter().all(facing), "a face turned away was painted");
        assert_eq!(lassoed.iter().filter(|t| slab_bottom(t)).count(), 2);
        h.picture("paint-lasso");
        h.click("Mirror");
        assert!(paint(&h).len() >= lassoed.len());
        h.click("Paint all");
        assert_eq!(paint(&h).len(), world.triangles.len());
        h.click("Clear paint");
        assert!(paint(&h).is_empty());
    }

    /// The move tool's Z arrow lifts the selection and its X arrow moves it
    /// along X only (one undo each); the view cube turns the camera; Cmd+
    /// arrows slide it; wireframe and scene info come from the View menu.
    #[test]
    fn view_cube_move_arrows_pan_wireframe_and_scene_info() {
        let mut h = Harness::new();
        let id = h.add_block([10.0, 10.0, 10.0]);
        h.look_at_models();
        h.app.tool = Tool::Move;
        h.step(Vec::new());
        let view = h.app.view_rect.unwrap();
        let arrow = |h: &Harness, axis| {
            let g = crate::view_tools::grips(&h.app, view)
                .into_iter()
                .find(|a| a.axis == axis)
                .unwrap();
            (g.points[0], g.points[1], g.per_unit)
        };
        let pos = |h: &Harness| h.app.placements[&id].pos;

        let z = arrow(&h, 2);
        let grab = z.0 + (z.1 - z.0) * 0.6;
        drag_from_to(&mut h, grab, grab + (z.1 - z.0).normalized() * 40.0);
        let lifted = pos(&h);
        let want = 40.0 / f64::from(z.2);
        assert!(
            (lifted[2] - want).abs() < 0.2 * want,
            "{lifted:?} vs {want}"
        );
        assert_eq!((lifted[0], lifted[1]), (0.0, 0.0));
        // Down past the plate stops on it.
        let z = arrow(&h, 2);
        let grab = z.0 + (z.1 - z.0) * 0.6;
        drag_from_to(&mut h, grab, grab - (z.1 - z.0).normalized() * 400.0);
        assert_eq!(pos(&h)[2], 0.0);
        h.app.undo();
        assert_eq!(pos(&h), lifted);
        h.app.undo();
        assert_eq!(pos(&h), [0.0; 3]);

        let x = arrow(&h, 0);
        let grab = x.0 + (x.1 - x.0) * 0.6;
        drag_from_to(&mut h, grab, grab + (x.1 - x.0).normalized() * 30.0);
        let moved = pos(&h);
        let want = 30.0 / f64::from(x.2);
        assert!((moved[0] - want).abs() < 0.5, "{moved:?} vs {want}");
        assert_eq!((moved[1], moved[2]), (0.0, 0.0));

        // The arrows and the cube show in the picture.
        h.step(vec![Event::PointerMoved(
            view.left_bottom() + Vec2::new(300.0, -60.0),
        )]);
        if let Some(px) = h.picture("view_tools") {
            for c in color::AXES {
                assert!(h.count_color(&px, c) > 40, "arrow {c:?}");
            }
            assert!(h.count_color(&px, color::view_pad()) > 400, "the view pad");
        }

        // Cmd+arrows slide the view and back.
        let target = |h: &Harness| h.app.viewport.as_ref().unwrap().camera.target;
        let t0 = target(&h);
        h.key(Modifiers::COMMAND, Key::ArrowLeft);
        assert!((target(&h) - t0).length() > 1.0);
        h.key(Modifiers::COMMAND, Key::ArrowRight);
        assert!((target(&h) - t0).length() < 1e-6);

        // The view pad: click its Z ball to glide to look from above.
        let c = crate::view_tools::cube_center(view);
        let on_top = (0..40)
            .map(|dy| c - Vec2::new(0.0, dy as f32))
            .find(|&p| {
                let cam = &h.app.viewport.as_ref().unwrap().camera;
                crate::view_tools::cube_spot_at(cam, view, p).is_some_and(|s| s.dir == [0, 0, 1])
            })
            .expect("the Z ball shows");
        let selected = h.app.selection();
        h.click_at(on_top);
        while h.app.camera_move.is_some() {
            std::thread::sleep(std::time::Duration::from_millis(10));
            h.step(Vec::new());
        }
        assert_eq!(h.app.viewport.as_ref().unwrap().camera.pitch, 89.0);
        assert_eq!(
            h.app.selection(),
            selected,
            "the click is the cube's, not the plate's"
        );

        h.menu("View");
        h.click("Wireframe");
        assert!(h.app.draw_items().iter().any(|i| i.lines));
        if !h.has("Scene info") {
            h.menu("View");
        }
        h.click("Scene info");
        assert!(h.app.scene_info);
        let info = crate::view_tools::scene_info(&mut h.app);
        assert_eq!(info[0], "1 model");
        assert_eq!(info[1], "12 triangles");
        assert_eq!(info[2], "Models 1.00 ml");
        assert_eq!(info[4], "10.0 × 10.0 × 10.0 mm");
        h.look_at_models();
        h.step(Vec::new());
        h.picture("view_tools_wire_info");
    }

    /// Everything a person can act on has a name an agent can use (the
    /// name a screen reader reads too), on every screen, in the menus and
    /// in the windows.
    /// A PNG picture becomes a lithophane (darker thicker) or a relief
    /// (lighter higher): a closed slab as wide as asked, its thickness
    /// following the picture. Opening a PNG starts there.
    #[test]
    fn pictures_become_lithophanes_and_reliefs() {
        let dir = std::env::temp_dir().join(format!("rs-picture-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("fade.png");
        // Black on the left to white on the right, 41 × 21 pixels.
        image::GrayImage::from_fn(41, 21, |x, _| image::Luma([(x * 255 / 40) as u8]))
            .save(&file)
            .unwrap();
        let mut h = Harness::new();
        crate::add_shape::start_picture(&mut h.app, file.clone());
        h.step(Vec::new());
        h.step(Vec::new());
        assert!(
            h.has("Picture file") && h.has("fade.png"),
            "{:?}",
            h.labels()
        );
        h.click("Add to the plate");
        let o = &h.app.scene.objects[0];
        assert_eq!(o.name, "fade");
        let r = rs_mesh::analyze(&o.mesh);
        assert!(r.is_clean(), "{r:?}");
        let b = o.mesh.bounds();
        assert!((b.max.x - b.min.x - 100.0).abs() < 1e-3, "{b:?}");
        assert!((b.max.y - b.min.y - 50.0).abs() < 1e-3, "{b:?}");
        assert!((b.max.z - 3.2).abs() < 1e-3, "{b:?}");
        // Thickest where the picture is dark, on the left.
        let thick_at = |m: &rs_mesh::Mesh, left: bool| {
            m.positions
                .iter()
                .filter(|p| (f64::from(p[0]) < b.min.x + 1.0) == left)
                .map(|p| f64::from(p[2]))
                .fold(0.0, f64::max)
        };
        assert!(thick_at(&o.mesh, true) > 3.1);
        assert!(thick_at(&o.mesh, false) > 3.0);
        let lithophane = o.mesh.signed_volume();
        let id = o.id;
        // As a relief instead: the same slab, the light side high.
        crate::add_shape::start_edit(&mut h.app, id);
        h.step(Vec::new());
        h.click("Lighter (relief)");
        h.click("Update the model");
        let m = &h.app.scene.object(id).unwrap().mesh;
        let right_edge = m
            .positions
            .iter()
            .filter(|p| f64::from(p[0]) > b.max.x - 0.1)
            .map(|p| f64::from(p[2]))
            .fold(0.0, f64::max);
        let left_edge = m
            .positions
            .iter()
            .filter(|p| f64::from(p[0]) < b.min.x + 0.1)
            .map(|p| f64::from(p[2]))
            .fold(0.0, f64::max);
        assert!((right_edge - 3.2).abs() < 1e-3 && (left_edge - 0.8).abs() < 1e-3);
        assert!((m.signed_volume() - lithophane).abs() < 0.02 * lithophane);
        // Not a picture: a message, nothing added.
        let bad = dir.join("bad.png");
        std::fs::write(&bad, b"not a picture").unwrap();
        crate::add_shape::start_picture(&mut h.app, bad);
        h.step(Vec::new());
        h.click("Add to the plate");
        assert_eq!(h.app.scene.objects.len(), 1);
        assert!(
            h.labels().iter().any(|l| l.contains("not a PNG picture")),
            "{:?}",
            h.labels()
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    /// Text from the Add shape or text window goes onto a model where it is
    /// clicked: raised, it becomes part of the model; cut in, a hole that
    /// moves with it. Each is one undo step; Escape ends stamping.
    #[test]
    fn text_is_stamped_onto_models() {
        use serde_json::json;
        let mut h = Harness::new();
        let id = h.add_block([30.0, 30.0, 10.0]);
        h.app.fit_view();
        crate::add_shape::start_add(&mut h.app);
        let r = &mut h.app.add_shape.recipe;
        r.kind = rs_scene::ShapeKind::Text;
        r.text = "HI".into();
        r.letter_mm = 8.0;
        r.depth_mm = 1.0;
        r.base_mm = 3.0;
        h.step(Vec::new());
        // A point on the model's top, a quarter of the way out on the side
        // farthest right on screen: clear of the window on the left.
        let top = |h: &mut Harness| {
            let b = h.app.scene.object(id).unwrap().world_bounds();
            let (c, s) = (b.center(), b.max - b.min);
            let q = [(1.0, 0.0), (-1.0, 0.0), (0.0, 1.0), (0.0, -1.0)]
                .map(|(dx, dy)| {
                    h.agent_ok(
                        "point_on_screen",
                        json!({ "x": c.x + dx * s.x / 4.0, "y": c.y + dy * s.y / 4.0, "z": b.max.z }),
                    )
                })
                .into_iter()
                .max_by(|a, b| a["x"].as_f64().unwrap().total_cmp(&b["x"].as_f64().unwrap()))
                .unwrap();
            (q, b)
        };
        let models = h.app.scene.objects.len();

        h.agent_ok("click", json!({ "name": "Raised" }));
        assert_eq!(h.app.tool, Tool::Stamp);
        let (q, before) = top(&mut h);
        h.agent_ok("click", json!({ "x": q["x"], "y": q["y"] }));
        let after = h.app.scene.object(id).unwrap().world_bounds();
        // One millimetre out of the top; no base plate; the same model.
        assert!((after.max.z - before.max.z - 1.0).abs() < 1e-3, "{after:?}");
        assert_eq!(after.min.z, 0.0);
        assert_eq!(h.app.scene.objects.len(), models);
        assert!(h.app.scene.object(id).unwrap().shape.is_none());
        h.app.undo();
        assert_eq!(h.app.scene.object(id).unwrap().world_bounds(), before);

        h.agent_ok("click", json!({ "name": "Cut in" }));
        let (q, _) = top(&mut h);
        h.agent_ok("click", json!({ "x": q["x"], "y": q["y"] }));
        let hole = h
            .app
            .scene
            .objects
            .iter()
            .find(|o| o.kind == rs_scene::ObjectKind::Hole)
            .expect("a hole");
        assert_eq!(h.app.scene.attached.get(&hole.id), Some(&id));
        let b = hole.world_bounds();
        assert!(
            (b.min.z - 9.0).abs() < 1e-3 && (b.max.z - 10.5).abs() < 1e-3,
            "{b:?}"
        );
        assert!(b.max.x - b.min.x > 8.0, "{b:?}");
        assert_eq!(h.app.scene.object(id).unwrap().world_bounds(), before);

        h.key(Modifiers::NONE, Key::Escape);
        assert_eq!(h.app.tool, Tool::Select);
    }

    /// The rotate tool's rings turn the selection about one plate axis
    /// (Shift: 15° steps) and the scale tool's handles stretch it along one
    /// of its own axes; one undo takes each drag back.
    #[test]
    fn rotate_rings_and_scale_handles() {
        let mut h = Harness::new();
        let id = h.add_block([10.0, 10.0, 10.0]);
        h.look_at_models();
        h.app.tool = Tool::Rotate;
        h.step(Vec::new());
        let view = h.app.view_rect.unwrap();
        let grip = |h: &Harness, axis| {
            crate::view_tools::grips(&h.app, view)
                .into_iter()
                .find(|g| g.axis == axis)
                .unwrap()
        };
        let pl = |h: &Harness| h.app.placements[&id];
        let before = pl(&h);

        // The X ring: grab the piece furthest from the centre on screen and
        // drag along it.
        let ring = grip(&h, 0);
        assert!(ring.points.len() > 10);
        let k = (0..ring.points.len() - 1)
            .max_by(|&a, &b| {
                let len = |k: usize| (ring.points[k + 1] - ring.points[k]).length();
                len(a).total_cmp(&len(b))
            })
            .unwrap();
        let (a, b) = (ring.points[k], ring.points[k + 1]);
        let grab = a + (b - a) * 0.5;
        h.modifiers = Modifiers::SHIFT;
        drag_from_to(&mut h, grab, grab + (b - a).normalized() * 120.0);
        h.modifiers = Modifiers::NONE;
        let turned = pl(&h);
        assert!(turned.rot[0].abs() > 1.0, "{:?}", turned.rot);
        assert!(
            (turned.rot[0] / 15.0 - (turned.rot[0] / 15.0).round()).abs() < 1e-6,
            "{:?}",
            turned.rot
        );
        assert!(
            turned.rot[1].abs() < 1e-6 && turned.rot[2].abs() < 1e-6,
            "{:?}",
            turned.rot
        );
        h.app.undo();
        assert_eq!(pl(&h), before);

        // The Y handle of the scale tool stretches along Y only.
        h.app.uniform_scale = false;
        h.app.tool = Tool::Scale;
        h.step(Vec::new());
        let y = grip(&h, 1);
        let (from, to) = (y.points[0], y.points[1]);
        let grab = from + (to - from) * 0.8;
        drag_from_to(
            &mut h,
            grab,
            grab + (to - from).normalized() * (y.per_unit * 0.5),
        );
        let s = pl(&h).scale;
        assert!((s[1] - 1.5).abs() < 0.1, "{s:?}");
        assert_eq!((s[0], s[2]), (1.0, 1.0));
        h.app.undo();
        assert_eq!(pl(&h), before);
    }

    /// A arranges the plate from any screen.
    #[test]
    fn a_arranges_the_plate_on_every_screen() {
        for screen in [Screen::Prepare, Screen::Prepare, Screen::Preview] {
            let mut h = Harness::new();
            let a = h.add_block([20.0, 20.0, 10.0]);
            let b = h.add_block([20.0, 20.0, 10.0]);
            // Both on the same spot: overlapping.
            let pos = h.app.placements[&a].pos;
            h.app.placements.get_mut(&b).unwrap().pos = pos;
            h.app.apply_placement(b);
            assert!(!crate::edit::overlapping(&mut h.app).is_empty());
            h.app.screen = screen;
            h.app.clear_selection();
            h.step(Vec::new());
            h.key(Modifiers::NONE, Key::A);
            assert!(
                crate::edit::overlapping(&mut h.app).is_empty(),
                "{screen:?}: {:?}",
                h.app.message
            );
            assert_eq!(h.app.screen, screen);
        }
    }

    /// A long model that fits the printer only tilted (a 10-inch rack
    /// panel, 254 mm long, on a 219 × 123 mm plate) is tilted to fit, with
    /// a note to support it; one too big for any way round is reported.
    #[test]
    fn arrange_tilts_a_model_that_only_fits_tilted() {
        let mut h = Harness::new();
        let id = h.add_block([44.45, 254.0, 103.0]);
        assert_eq!(crate::edit::outside_plate(&h.app), vec![id]);
        h.key(Modifiers::NONE, Key::A);
        let msg = h.app.message.clone().map(|m| m.0).unwrap_or_default();
        assert!(crate::edit::outside_plate(&h.app).is_empty(), "{msg}");
        assert!(msg.contains("Tilted block to fit"), "{msg}");
        let rot = h.app.placements[&id].rot;
        assert!(rot[0].abs() > 1.0 || rot[1].abs() > 1.0, "{rot:?}");
        h.picture("arrange-tilted-rack-panel");
        // One undo takes it back.
        h.app.undo();
        assert_eq!(crate::edit::outside_plate(&h.app), vec![id]);

        let mut h = Harness::new();
        h.add_block([400.0, 40.0, 40.0]);
        h.key(Modifiers::NONE, Key::A);
        let msg = h.app.message.clone().map(|m| m.0).unwrap_or_default();
        assert!(msg.contains("too big for the printer"), "{msg}");
    }

    /// P prepares everything (orient, support, arrange) and goes on to
    /// slice it, ready to export or send.
    #[test]
    fn p_prepares_and_slices_everything() {
        let mut h = Harness::new();
        let a = h.add_tee();
        let b = h.add_tee();
        h.app.clear_selection();
        h.step(Vec::new());
        h.key(Modifiers::NONE, Key::P);
        assert!(crate::magic::running(&h.app));
        h.settle();
        assert!(!crate::magic::running(&h.app));
        assert_eq!(h.app.screen, Screen::Preview);
        for id in [a, b] {
            assert!(crate::panels::has_supports(&h.app, id));
        }
        assert!(crate::edit::overlapping(&mut h.app).is_empty());
        // The export step slices as it opens.
        h.settle();
        let sliced = h.app.sliced.as_ref().expect("sliced");
        assert!(!sliced.layers.is_empty());
        assert_eq!(h.app.slice_for, h.app.version);
    }

    /// A model that fits the plate flat only nearer its edge than the
    /// arrange margin (210 × 115 mm on a 219 × 123 mm plate), or only
    /// across its diagonal (a 240 mm bar), stays flat: arranging puts it
    /// there instead of standing it up on supports.
    #[test]
    fn arrange_leaves_flat_a_model_that_fits_flat_near_the_edge() {
        for size in [[210.0, 115.0, 60.0], [240.0, 6.0, 6.0]] {
            let mut h = Harness::new();
            let id = h.add_block(size);
            h.app.clear_selection();
            h.step(Vec::new());
            h.key(Modifiers::NONE, Key::A);
            let msg = h.app.message.clone().map(|m| m.0).unwrap_or_default();
            assert!(crate::edit::outside_plate(&h.app).is_empty(), "{msg}");
            assert!(!msg.contains("Tilted"), "{size:?}: {msg}");
            let rot = h.app.placements[&id].rot;
            assert!(
                rot[0].abs() < 1e-6 && rot[1].abs() < 1e-6,
                "{size:?}: {rot:?}"
            );
            let b = h.app.scene.object(id).unwrap().world_bounds();
            assert!(
                (b.max.z - b.min.z - size[2]).abs() < 1e-3,
                "{size:?}: {b:?}"
            );
        }
    }

    /// A model taller than the printer every way round, whose footprint
    /// fits the plate, is reported too big, not just "arranged".
    #[test]
    fn arrange_says_a_model_too_tall_for_the_printer_is_too_big() {
        let mut h = Harness::new();
        let id = h.add_block([40.0, 40.0, 400.0]);
        h.app.clear_selection();
        h.step(Vec::new());
        h.key(Modifiers::NONE, Key::A);
        let (msg, warn) = h.app.message.clone().unwrap_or_default();
        assert_eq!(crate::edit::outside_plate(&h.app), vec![id]);
        assert!(warn && msg.contains("too big for the printer"), "{msg}");
    }

    /// A big model that fits only up to the plate's edge keeps the plate;
    /// a small one that no longer fits beside it goes to the next plate,
    /// not the other way round.
    #[test]
    fn arrange_keeps_the_big_model_on_the_plate() {
        let mut h = Harness::new();
        let big = h.add_block([214.0, 118.0, 20.0]);
        let small = h.add_block([20.0, 20.0, 20.0]);
        h.app.clear_selection();
        h.step(Vec::new());
        h.key(Modifiers::NONE, Key::A);
        let msg = h.app.message.clone().map(|m| m.0).unwrap_or_default();
        assert_eq!(h.app.plates.count(), 2, "{msg}");
        assert!(h.app.scene.object(big).is_some(), "{msg}");
        assert!(h.app.scene.object(small).is_none(), "{msg}");
        assert!(crate::edit::outside_plate(&h.app).is_empty(), "{msg}");
    }

    /// Prepare everything on a 120 mm ball, on a plate 123 mm deep:
    /// supports and raft stay on the plate, nothing is called too big, and
    /// it goes on to slice.
    #[test]
    fn prepare_everything_keeps_a_big_models_raft_on_the_plate() {
        let mut h = Harness::new();
        h.add_mesh(rs_mesh::shapes::sphere(60.0, 64));
        h.app.clear_selection();
        h.step(Vec::new());
        h.key(Modifiers::NONE, Key::P);
        h.settle();
        let msg = h.app.message.clone().map(|m| m.0).unwrap_or_default();
        assert!(!msg.contains("too big"), "{msg}");
        assert!(!crate::edit::outside_now(&mut h.app).supports, "{msg}");
        assert!(crate::edit::outside_plate(&h.app).is_empty(), "{msg}");
        assert_eq!(h.app.screen, Screen::Preview, "{msg}");
        h.picture("prepare-everything-ball");
    }

    /// Dragging a move arrow or a rotate ring shows how far it has gone,
    /// and the grips are drawn with arrowheads.
    #[test]
    fn grip_drags_show_how_far_they_went() {
        let mut h = Harness::new();
        let id = h.add_block([10.0, 10.0, 10.0]);
        h.look_at_models();
        h.app.tool = Tool::Move;
        h.step(Vec::new());
        let view = h.app.view_rect.unwrap();
        let grip = |h: &Harness, axis| {
            crate::view_tools::grips(&h.app, view)
                .into_iter()
                .find(|g| g.axis == axis)
                .unwrap()
        };
        h.picture("move-arrows");
        let x = grip(&h, 0);
        let (from, to) = (x.points[0], x.points[1]);
        let grab = from + (to - from) * 0.7;
        let pos0 = h.app.placements[&id].pos;
        // Press, move 10 mm along the arrow and look before letting go.
        let end = grab + (to - from).normalized() * (x.per_unit * 10.0);
        h.step(vec![Event::PointerMoved(grab)]);
        h.step(vec![Event::PointerButton {
            pos: grab,
            button: PointerButton::Primary,
            pressed: true,
            modifiers: Modifiers::NONE,
        }]);
        for k in 1..=8 {
            h.step(vec![Event::PointerMoved(
                grab + (end - grab) * (k as f32 / 8.0),
            )]);
        }
        let amount = h.app.axis_drag.as_ref().expect("dragging").amount;
        assert!((amount - 10.0).abs() < 0.5, "{amount}");
        h.picture("move-arrow-dragging");
        // The reading is in Archivo.
        assert!(h.monospace_texts().is_empty(), "{:?}", h.monospace_texts());
        h.step(vec![Event::PointerButton {
            pos: end,
            button: PointerButton::Primary,
            pressed: false,
            modifiers: Modifiers::NONE,
        }]);
        h.step(Vec::new());
        assert!(h.app.axis_drag.is_none());
        let moved = h.app.placements[&id].pos[0] - pos0[0];
        assert!((moved - amount).abs() < 1e-6, "{moved} {amount}");

        h.app.tool = Tool::Rotate;
        h.step(Vec::new());
        h.picture("rotate-rings");
        let ring = grip(&h, 2);
        let k = (0..ring.points.len() - 1)
            .max_by(|&a, &b| {
                let len = |k: usize| (ring.points[k + 1] - ring.points[k]).length();
                len(a).total_cmp(&len(b))
            })
            .unwrap();
        let (a, b) = (ring.points[k], ring.points[k + 1]);
        let grab = a + (b - a) * 0.5;
        h.step(vec![Event::PointerMoved(grab)]);
        h.step(vec![Event::PointerButton {
            pos: grab,
            button: PointerButton::Primary,
            pressed: true,
            modifiers: Modifiers::NONE,
        }]);
        for k in 1..=8 {
            h.step(vec![Event::PointerMoved(
                grab + (b - a).normalized() * (5.0 * k as f32),
            )]);
        }
        let amount = h.app.axis_drag.as_ref().expect("turning").amount;
        assert!(amount.abs() > 1.0, "{amount}");
        let rot = h.app.placements[&id].rot[2];
        assert!((rot - amount).abs() < 1e-6, "{rot} {amount}");
        h.picture("rotate-ring-dragging");
        h.step(vec![Event::PointerButton {
            pos: grab,
            button: PointerButton::Primary,
            pressed: false,
            modifiers: Modifiers::NONE,
        }]);
        h.step(Vec::new());
    }

    /// On the Supports step the ordinary select tool picks supports: a
    /// click on one selects it, Delete removes it (one undo brings it
    /// back), and a click on the model picks the model.
    #[test]
    fn the_select_tool_picks_supports_on_the_supports_step() {
        let mut h = Harness::new();
        support_tee(&mut h);
        h.look_at_models();
        assert_eq!(h.app.tool, Tool::Select);
        h.app.clear_selection();
        h.step(Vec::new());
        assert!(h.app.picks_supports());
        let v = |a: [f64; 3]| rs_mesh::Vec3::new(a[0], a[1], a[2]);
        let n = h.app.scene.supports.len();
        // A support standing on the plate, with nothing standing on it,
        // clicked halfway up its shaft.
        let s = h
            .app
            .scene
            .supports
            .iter()
            .find(|s| !s.base_on_model && s.parent_base_id.is_none())
            .unwrap()
            .clone();
        let h_on_it = h
            .app
            .scene
            .supports
            .iter()
            .filter(|x| {
                x.parent_tip_id.as_ref() == Some(&s.id) || x.parent_base_id.as_ref() == Some(&s.id)
            })
            .count();
        let mid = (v(s.base) + v(s.tip)) * 0.5;
        h.click_at(h.project(mid));
        assert!(
            h.app.supports.edit.selected.contains(&s.id),
            "{:?}",
            h.app.supports.edit.selected
        );
        h.key(Modifiers::NONE, Key::Backspace);
        // With those standing on it.
        let on_it = h_on_it;
        assert_eq!(h.app.scene.supports.len(), n - 1 - on_it);
        assert!(h.app.scene.supports.iter().all(|x| x.id != s.id));
        h.key(Modifiers::COMMAND, Key::Z);
        assert_eq!(h.app.scene.supports.len(), n);
        // The top of the tee's slab is model, not support.
        let id = h.app.scene.objects[0].id;
        let top = h.app.scene.object(id).unwrap().world_bounds().max.z;
        h.click_at(h.project(rs_mesh::Vec3::new(0.0, 0.0, top)));
        assert!(h.app.supports.edit.selected.is_empty());
        assert!(h.app.is_selected(id));
        // The toolbar has one select tool, not a second one for supports.
        assert!(!h.has("Select supports"), "{:?}", h.labels());
    }

    #[test]
    fn every_control_has_a_name() {
        let mut h = Harness::new();
        let id = h.add_tee();
        // Each unnamed control, with the first place it showed.
        let mut problems = std::collections::BTreeMap::new();
        let mut look = |h: &mut Harness, place: &str| {
            h.step(Vec::new());
            h.step(Vec::new());
            let tree = &h.app.agent.lock().tree;
            for u in tree.unnamed() {
                problems.entry(u).or_insert_with(|| place.to_string());
            }
            for s in tree.shared_names() {
                problems
                    .entry(format!("shared name {s}"))
                    .or_insert_with(|| place.to_string());
            }
        };
        let folds = [
            "Orientation",
            "Cut and split",
            "Repair",
            "Simplify (low detail)",
            "Islands",
            "More automatic settings",
            "Bracing and plate grid",
            "Paint supports",
            "Show and select",
            "Tags",
        ];
        let open_folds = |h: &mut Harness| {
            for f in folds {
                if h.has(f) {
                    h.click(f);
                }
            }
        };
        // A printer holding two files, so each file's buttons show. A
        // documentation address (RFC 5737): nothing here talks to it.
        h.app.printer_ui.selected = Some("192.0.2.1".parse().unwrap());
        h.app.printer_ui.status = Some(rs_printer::PrinterStatus::parse(
            &serde_json::json!({ "CurrentStatus": [0] }),
        ));
        h.app.printer_ui.files = ["/local/a.goo", "/local/b.goo"]
            .map(|n| rs_printer::FileEntry::parse(&serde_json::json!({ "name": n, "type": 1 })))
            .to_vec();
        for tab in ["1  Prepare", "1  Prepare", "2  Preview", "3D Printer"] {
            h.click(tab);
            if h.app.screen == Screen::Prepare && h.app.scene.supports.is_empty() {
                h.click("Selected model");
            }
            h.settle();
            let name = tab.split_once("  ").map_or(tab, |(_, t)| t).to_string();
            look(&mut h, &name);
            open_folds(&mut h);
            look(&mut h, &format!("{name} (folds open)"));
            for menu in ["File", "Edit", "View", "Settings", "Help"] {
                h.menu(menu);
                look(&mut h, &format!("{name} › {menu}"));
                // Escape closes the menu and clears the selection.
                h.key(Modifiers::NONE, Key::Escape);
                h.app.click_select(id, false);
            }
        }
        h.click("1  Prepare");
        let at = h.project(h.app.scene.object(id).unwrap().world_bounds().center());
        right_click_at(&mut h, at);
        look(&mut h, "model's right-click menu");
        h.key(Modifiers::NONE, Key::Escape);
        h.app.click_select(id, false);
        type Opens = fn(&mut App);
        let windows: [(&str, Opens); 8] = [
            ("Print settings", |a| a.settings.open = true),
            ("Batch", |a| a.batch.open = true),
            ("Add shape", |a| a.add_shape.open = true),
            ("History", |a| a.show_history = true),
            ("Keyboard shortcuts", |a| a.keymap.open = true),
            ("Library", |a| a.library.open = true),
            ("About", |a| a.updates.open = true),
            ("Users", |a| a.users.open = true),
        ];
        for (name, open) in windows {
            open(&mut h.app);
            h.step(Vec::new());
            look(&mut h, name);
            h.app.settings.open = false;
            h.app.batch.open = false;
            h.app.add_shape.open = false;
            h.app.show_history = false;
            h.app.keymap.open = false;
            h.app.library.open = false;
            h.app.updates.open = false;
            h.app.users.open = false;
        }
        // Each print-settings tab.
        h.app.settings.open = true;
        h.step(Vec::new());
        for tab in [
            "Printer settings",
            "Resin settings",
            "Image quality settings",
        ] {
            h.click(tab);
            look(&mut h, &format!("Print settings › {tab}"));
        }
        h.app.settings.open = false;
        // Each tool's options, with the model selected, on both model screens.
        for screen in ["1  Prepare", "1  Prepare"] {
            h.click(screen);
            let tools: Vec<String> = h
                .labels()
                .into_iter()
                .filter(|l| l.ends_with(" tool"))
                .map(str::to_string)
                .collect();
            assert!(tools.len() > 3, "{screen}: {:?}", h.labels());
            for tool in tools {
                h.app.click_select(id, false);
                h.click(&tool);
                look(&mut h, &tool);
                h.key(Modifiers::NONE, Key::Escape);
            }
        }
        // Questions and notices.
        h.click("3D Printer");
        h.app.printer_ui.confirm = Some(crate::printer_ui::Control::Delete("/local/a.goo".into()));
        look(&mut h, "printer's confirm question");
        h.app.printer_ui.confirm = None;
        h.click("1  Prepare");
        h.app.settings.prefs.watch_files = true;
        h.app.watch.remember(
            id,
            "/nonexistent/tee.stl".into(),
            String::new(),
            0,
            rs_mesh::Mat4::IDENTITY,
        );
        h.app.watch.changed.push(id);
        look(&mut h, "model file changed");
        h.app.watch = Default::default();
        assert!(!h.close_window());
        look(&mut h, "quit question");
        h.click("Cancel");
        // Two plates.
        plate_button(&mut h, "New plate");
        look(&mut h, "two plates");
        let problems: Vec<String> = problems
            .into_iter()
            .map(|(u, place)| format!("{place}: {u}"))
            .collect();
        assert!(
            problems.is_empty(),
            "{} unnamed:\n{}",
            problems.len(),
            problems.join("\n")
        );
    }

    /// Closing with plate changes no project holds asks first; Cancel keeps
    /// working, Don't save closes, Save project… saves and closes.
    #[test]
    fn closing_with_unsaved_changes_asks_first() {
        let ask = "Save changes before closing?";
        let mut h = Harness::new();
        assert!(h.close_window(), "an empty plate closes at once");

        let mut h = Harness::new();
        h.add_tee();
        assert!(!h.close_window());
        h.step(Vec::new());
        assert!(h.has(ask), "{:?}", h.labels());
        h.click("Cancel");
        assert!(!h.has(ask) && !h.window_closes());
        assert!(!h.close_window());
        h.step(Vec::new());
        h.click("Don't save");
        assert!(h.window_closes());

        // Saved: closes at once; changed again: Save project… saves there.
        let path = std::env::temp_dir().join(format!("rs-quit-{}.rsproj", std::process::id()));
        let mut h = Harness::new();
        let id = h.add_tee();
        h.app.save_project_to(path.clone());
        assert!(h.close_window(), "{:?}", h.app.message);
        h.app.placements.get_mut(&id).unwrap().pos[0] += 5.0;
        h.app.changed();
        assert!(!h.close_window());
        h.step(Vec::new());
        let before = std::fs::metadata(&path).unwrap().modified().unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        h.click("Save project…");
        h.step(Vec::new());
        assert!(h.window_closes());
        assert!(std::fs::metadata(&path).unwrap().modified().unwrap() > before);
        let _ = std::fs::remove_file(&path);
    }

    /// A window that opens without a frame drawn since (as the question on
    /// quitting does while the app is hidden) is seen by the next request.
    #[test]
    fn agent_sees_a_window_that_opened_since_the_last_frame() {
        let mut h = Harness::new();
        h.app.keymap.open = true;
        let found = h.agent_ok(
            "get_controls",
            serde_json::json!({"text": "Keyboard shortcuts", "role": "window", "all": true}),
        );
        assert!(!found["controls"].as_array().unwrap().is_empty(), "{found}");
    }

    /// An agent lays a model on a side by clicking that face, and measures
    /// between two points and reads the result, as a person does.
    #[test]
    fn agent_lays_flat_and_measures() {
        use serde_json::json;
        let mut h = Harness::new();
        let id = h.add_block([20.0, 10.0, 6.0]);
        h.app.fit_view();
        h.step(Vec::new());
        let screen = |h: &mut Harness, p: [f64; 3]| {
            let q = h.agent_ok("point_on_screen", json!({"x": p[0], "y": p[1], "z": p[2]}));
            json!({"x": q["x"], "y": q["y"]})
        };
        let bounds = |h: &mut Harness| {
            let s = h.agent_ok("get_state", json!({}));
            let b = s["models"][0]["bounds_mm"].clone();
            let f = |i: usize, j: usize| b[i][j].as_f64().unwrap();
            [f(0, 0), f(0, 1), f(0, 2), f(1, 0), f(1, 1), f(1, 2)]
        };

        // Lay flat: the tool, then the face that should rest on the plate
        // (the front, 20 × 6 mm), leaving the block 10 mm tall.
        let b = bounds(&mut h);
        h.agent_ok("click", json!({"name": "Lay flat tool"}));
        // What the tool asks for is read out with the 3-D view.
        let view = h.agent_ok("get_controls", json!({"text": "3-D view"}));
        let tip = view["controls"][0]["tip"].as_str().unwrap_or_default();
        assert!(tip.contains("Click the face"), "{view}");
        let front = screen(&mut h, [(b[0] + b[3]) / 2.0, b[1], (b[2] + b[5]) / 2.0]);
        h.agent_ok("click", front);
        let b = bounds(&mut h);
        assert!((b[5] - b[2] - 10.0).abs() < 0.05, "height {}", b[5] - b[2]);
        assert!(b[2].abs() < 0.05, "on the plate: {b:?}");

        // Measure across the top, 16 mm apart.
        h.agent_ok("click", json!({"name": "More tools"}));
        h.agent_ok("click", json!({"name": "Measure tool"}));
        let y = (b[1] + b[4]) / 2.0;
        let left = screen(&mut h, [b[0] + 2.0, y, b[5]]);
        let right = screen(&mut h, [b[3] - 2.0, y, b[5]]);
        h.agent_ok("click", left);
        h.agent_ok("click", right);
        let s = h.agent_ok("get_state", json!({}));
        let d = s["measure"]["distance_mm"].as_f64().expect("a measurement");
        assert!((d - 16.0).abs() < 0.5, "{s}");
        // Screen readers hear it as the 3-D view's value.
        let view = h.agent_ok("get_controls", json!({"text": "3-D view"}));
        let value = view["controls"][0]["value"].as_str().unwrap_or_default();
        let said = value
            .split_whitespace()
            .next()
            .and_then(|n| n.parse::<f64>().ok());
        assert!(said.is_some_and(|n| (n - 16.0).abs() < 0.5), "{view}");

        // A model off the plate: the warning written over the view is in
        // the plate's state and read out with the view.
        h.agent_ok("press_key", json!({"keys": "escape"}));
        h.agent_ok(
            "set_model_placement",
            json!({"id": id, "position": [400.0, 0.0, 0.0]}),
        );
        let s = h.agent_ok("get_state", json!({}));
        let warned = s["warnings"].to_string();
        assert!(warned.contains("outside the printable area"), "{s}");
        let view = h.agent_ok("get_controls", json!({"text": "3-D view"}));
        let tip = view["controls"][0]["tip"].as_str().unwrap_or_default();
        assert!(tip.contains("outside the printable area"), "{view}");
    }

    /// An agent prepares, supports, slices and exports a model through the
    /// agent tools alone: seeing the plate, clicking, typing, pressing keys,
    /// dragging and scrolling as a person does, and the file steps a person
    /// does in the system's file windows.
    #[test]
    fn agent_prepares_slices_and_exports_a_model() {
        use serde_json::json;
        let dir = std::env::temp_dir().join(format!("rs-agent-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut h = Harness::new();
        let id = h.add_tee();

        // Seeing the plate, and what is under a point of the 3-D view.
        let s = h.agent_ok("get_state", json!({}));
        assert_eq!(s["screen"], "prepare");
        let m = &s["models"][0];
        assert_eq!(m["id"], id);
        assert_eq!(m["size_mm"], json!([30.0, 10.0, 13.0]));
        let on = m["on_screen"].as_array().expect("model on screen").clone();
        let hit = h.agent_ok("what_is_at", json!({"x": on[0], "y": on[1]}));
        assert_eq!(hit["model"], id, "{hit}");
        let q = h.agent_ok("point_on_screen", json!({"x": 0.0, "y": 0.0, "z": 0.0}));
        assert_eq!(q["in_view"], true, "{q}");

        // Moving it as the Object panel does, then undoing with the keyboard.
        h.agent_ok(
            "set_model_placement",
            json!({"id": id, "position": [10.0, 5.0, 0.0], "rotation": [0.0, 0.0, 90.0]}),
        );
        assert_eq!(h.app.placements[&id].rot, [0.0, 0.0, 90.0]);
        h.agent_ok("press_key", json!({"keys": "cmd+z"}));
        assert_eq!(h.app.placements[&id].rot, [0.0, 0.0, 0.0]);

        // A number field set by its name, as typing in it would.
        let set = h.agent_ok("set_value", json!({"name": "Position X", "value": 12}));
        assert_eq!(set["control"]["number"], 12.0, "{set}");
        assert_eq!(h.app.placements[&id].pos[0], 12.0);

        // Typing into a text field: the model's note.
        h.agent_ok(
            "type_text",
            json!({"name": "Note", "text": "for the agent"}),
        );
        assert_eq!(h.app.scene.object(id).unwrap().note, "for the agent");
        h.agent_ok("press_key", json!({"keys": "escape"}));
        h.app.click_select(id, false);

        // Turning and zooming the view with the mouse.
        let view = h.app.view_rect.unwrap();
        let before = h.app.viewport.as_ref().unwrap().camera;
        let c = view.center();
        h.agent_ok("drag", json!({"from": [c.x, c.y + 150.0], "to": [c.x + 120.0, c.y + 150.0], "button": "right"}));
        let turned = h.app.viewport.as_ref().unwrap().camera;
        assert!(
            (turned.yaw - before.yaw).abs() > 1.0 || (turned.target - before.target).length() > 0.1,
            "drag moved nothing: {before:?} → {turned:?}"
        );
        h.agent_ok("scroll", json!({"x": c.x, "y": c.y, "dy": 120.0}));
        let zoomed = h.app.viewport.as_ref().unwrap().camera;
        assert!(zoomed.distance < turned.distance, "{turned:?} → {zoomed:?}");

        // Clicking by name: the Supports step, then automatic supports.
        h.agent_ok("click", json!({"name": "Supports"}));
        assert_eq!(h.app.screen, Screen::Prepare);
        h.agent_ok("click", json!({"name": "replace this model's supports"}));
        h.agent_ok("wait_until_idle", json!({}));
        let sup = h.agent_ok("get_supports", json!({"model": id}));
        let n = sup["total"].as_u64().unwrap();
        assert!(n > 0, "{sup}");
        assert!(
            sup["supports"]
                .as_array()
                .unwrap()
                .iter()
                .all(|s| s["model"] == id)
        );
        let first = sup["supports"][0]["id"].clone();
        h.agent_ok("select", json!({"supports": [first.clone()]}));
        assert!(
            h.app
                .supports
                .edit
                .selected
                .contains(first.as_str().unwrap())
        );

        // Moving a support as a person does: select it, then drag its base
        // along the plate, finding both ends on screen.
        let on_plate = sup["supports"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["base"][2].as_f64().unwrap().abs() < 0.01)
            .expect("a support standing on the plate")
            .clone();
        h.agent_ok("click", json!({"name": "Select tool"}));
        h.agent_ok("select", json!({"supports": [on_plate["id"].clone()]}));
        let base: Vec<f64> = (0..3)
            .map(|i| on_plate["base"][i].as_f64().unwrap())
            .collect();
        let at = |h: &mut Harness, x: f64| {
            let q = h.agent_ok("point_on_screen", json!({"x": x, "y": base[1], "z": 0.0}));
            [q["x"].as_f64().unwrap(), q["y"].as_f64().unwrap()]
        };
        let (from, to) = (at(&mut h, base[0]), at(&mut h, base[0] + 3.0));
        h.agent_ok("drag", json!({"from": from, "to": to}));
        let moved = h.agent_ok("get_supports", json!({"model": id}));
        let now = moved["supports"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["id"] == on_plate["id"])
            .expect("the support is still there")
            .clone();
        let dx = now["base"][0].as_f64().unwrap() - base[0];
        assert!((dx - 3.0).abs() < 0.3, "moved {dx} mm: {now}");
        h.agent_ok("press_key", json!({"keys": "cmd+z"}));

        // Clicking by position: the Preview step.
        let tab = h.agent_ok("get_controls", json!({"text": "Preview", "role": "button"}));
        let r = tab["controls"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["name"] == "2  Preview")
            .expect("Export tab")["rect"]
            .clone();
        let (cx, cy) = (
            (r[0].as_f64().unwrap() + r[2].as_f64().unwrap()) / 2.0,
            (r[1].as_f64().unwrap() + r[3].as_f64().unwrap()) / 2.0,
        );
        h.agent_ok("click", json!({"x": cx, "y": cy}));
        assert_eq!(h.app.screen, Screen::Preview);
        let s = h.agent_ok("wait_until_idle", json!({}));
        assert!(s.get("busy").is_none(), "{s}");
        let s = h.agent_ok("get_state", json!({}));
        assert_eq!(s["sliced"]["up_to_date"], true, "{s}");
        assert!(s["sliced"]["layers"].as_u64().unwrap() > 100, "{s}");
        let img = h.agent_ok("get_layer_image", json!({"layer": 5}));
        assert!(
            img["width"].as_u64().unwrap() > 0 && img["png_base64"].as_str().unwrap().len() > 100
        );

        // Files where a person would use the system's file windows.
        let goo = dir.join("tee.goo");
        h.agent_ok("export_print_file", json!({"path": goo}));
        assert!(std::fs::metadata(&goo).unwrap().len() > 1000);
        let again = h.agent("export_print_file", json!({"path": goo}));
        assert!(again.unwrap_err().contains("already there"));
        h.agent_ok("export_print_file", json!({"path": goo, "overwrite": true}));
        // An ending the app does not write is refused, not mislabelled.
        let stl = dir.join("tee.stl");
        let e = h
            .agent("export_print_file", json!({"path": stl}))
            .unwrap_err();
        assert!(e.contains("Print files end in .goo"), "{e}");
        assert!(!stl.exists());
        // Other makes' formats, made from the same slices.
        for (ending, starts) in [
            ("pwmx", &b"ANYCUBIC"[..]),
            ("pm4n", &b"ANYCUBIC"[..]),
            ("cbddlp", &[0x19, 0x00, 0xFD, 0x12][..]),
            ("ctb", &[0x86, 0x00, 0xFD, 0x12, 2, 0][..]),
            ("prz", &[0x56, 0x33, 0x2E, 0x30][..]),
            ("cws", &b"PK"[..]),
            ("nanodlp", &b"PK"[..]),
        ] {
            let path = dir.join(format!("tee.{ending}"));
            h.agent_ok("export_print_file", json!({"path": path}));
            let bytes = std::fs::read(&path).unwrap();
            assert!(bytes.starts_with(starts), "{ending}: {:02x?}", &bytes[..8]);
        }
        let stl = dir.join("tee.stl");
        h.agent_ok("export_models", json!({"path": stl}));
        let opened = h.agent_ok("open_files", json!({"paths": [stl]}));
        assert_eq!(opened["added"].as_array().unwrap().len(), 1, "{opened}");
        let project = dir.join("plate.rsproj");
        h.agent_ok("save_project", json!({"path": project}));
        assert!(project.is_file());

        // Mistakes come back as plain reasons.
        let e = h
            .agent("click", json!({"name": "no such button"}))
            .unwrap_err();
        assert!(e.contains("no control named"), "{e}");
        let e = h
            .agent("set_value", json!({"name": "2  Preview", "value": 3}))
            .unwrap_err();
        assert!(e.contains("takes no value"), "{e}");
        let e = h.agent("teleport", json!({})).unwrap_err();
        assert!(e.contains("no tool"), "{e}");
        // A control inside a folded section: the answer names the closed
        // sections, and they say they are closed.
        h.agent_ok("click", json!({"name": "1  Prepare"}));
        h.agent_ok("select", json!({"models": [id]}));
        let e = h
            .agent("click", json!({"name": "Auto-orient"}))
            .unwrap_err();
        assert!(
            e.contains("closed section") && e.contains("Orientation"),
            "{e}"
        );
        let folds = h.agent_ok("get_controls", json!({"text": "Orientation"}));
        assert!(
            folds["controls"]
                .as_array()
                .unwrap()
                .iter()
                .any(|c| c["role"] == "disclosure_triangle" && c["expanded"] == false),
            "{folds}"
        );
        h.agent_ok("click", json!({"name": "Orientation"}));
        h.agent_ok("click", json!({"name": "Auto-orient"}));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Tab reaches every control a person can focus, on each screen and in
    /// the main windows, keeping each in sight and never losing its place.
    #[test]
    fn tab_reaches_every_control_everywhere() {
        let _turn = file_window_turn();
        let mut h = Harness::new();
        let id = h.add_tee();
        let mut problems = Vec::new();
        let mut walk = |h: &mut Harness, place: &str| {
            // Background work shows a Cancel button only while it runs:
            // walk a settled screen.
            h.agent_ok("wait_until_idle", serde_json::json!({}));
            h.step(Vec::new());
            h.step(Vec::new());
            let want: std::collections::BTreeSet<String> = h
                .app
                .agent
                .lock()
                .tree
                .controls()
                .into_iter()
                .filter(|c| c.focus && c.enabled && !c.name.is_empty())
                .map(|c| c.name)
                .collect();
            let window = h.ctx.content_rect();
            let mut seen = std::collections::BTreeSet::new();
            let mut first = None;
            // Tab alone switches Prepare and Preview while no control has
            // the keyboard: Shift+Tab gives it to one first.
            h.key(Modifiers::SHIFT, Key::Tab);
            for _ in 0..want.len() * 2 + 20 {
                h.key(Modifiers::NONE, Key::Tab);
                // A long way to scroll takes a few frames.
                for _ in 0..3 {
                    h.step(Vec::new());
                }
                let Some(fid) = h.ctx.memory(|m| m.focused()) else {
                    problems.push(format!("{place}: the keyboard got lost after {seen:?}"));
                    break;
                };
                if first == Some(fid) {
                    break;
                }
                first.get_or_insert(fid);
                let c = h
                    .app
                    .agent
                    .lock()
                    .tree
                    .controls()
                    .into_iter()
                    .find(|c| c.focused);
                let name = c.map(|c| c.name).unwrap_or_default();
                if let Some(r) = h.ctx.read_response(fid)
                    && !window.contains_rect(r.rect.shrink(1.0))
                    && name != "3-D view"
                {
                    problems.push(format!("{place}: {name:?} out of sight at {:?}", r.rect));
                }
                seen.insert(name);
            }
            for w in want.difference(&seen) {
                problems.push(format!("{place}: Tab never reaches {w:?}"));
            }
            h.key(Modifiers::NONE, Key::Escape);
            seen
        };
        let _ = walk(&mut h, "Prepare, nothing selected");
        h.app.click_select(id, false);
        let _ = walk(&mut h, "Prepare, model selected");
        h.click("1  Prepare");
        h.app.click_select(id, false);
        h.step(Vec::new());
        h.click("Selected model");
        h.settle();
        let _ = walk(&mut h, "Supports");
        let folds = [
            "More automatic settings",
            "Islands",
            "Bracing and plate grid",
            "Paint supports",
            "Show and select",
            "Tags",
        ];
        h.app.click_select(id, false);
        h.step(Vec::new());
        for f in folds {
            h.click(f);
        }
        let _ = walk(&mut h, "Supports, sections open");
        h.click("1  Prepare");
        h.app.click_select(id, false);
        h.step(Vec::new());
        for f in [
            "Orientation",
            "Hollow and drain holes",
            "Repair",
            "Cut and split",
            "Simplify (low detail)",
        ] {
            h.click(f);
        }
        let _ = walk(&mut h, "Prepare, sections open");
        h.click("2  Preview");
        h.settle();
        let _ = walk(&mut h, "Export");
        h.click("3D Printer");
        h.settle();
        let _ = walk(&mut h, "3D Printer");
        h.click("1  Prepare");
        for tab in [
            "Printer settings",
            "Resin settings",
            "Image quality settings",
        ] {
            h.app.settings.open = true;
            // A window is measured on its first frame and shown on the next.
            h.step(Vec::new());
            h.step(Vec::new());
            h.click(tab);
            let _ = walk(&mut h, &format!("Print settings › {tab}"));
        }
        h.app.settings.open = false;
        type Opens = fn(&mut App);
        let windows: [(&str, Opens); 7] = [
            ("Batch", |a| a.batch.open = true),
            ("Add shape", |a| a.add_shape.open = true),
            ("History", |a| a.show_history = true),
            ("Keyboard shortcuts", |a| a.keymap.open = true),
            ("Library", |a| a.library.open = true),
            ("About", |a| a.updates.open = true),
            ("Users", |a| a.users.open = true),
        ];
        for (name, open) in windows {
            open(&mut h.app);
            let seen = walk(&mut h, name);
            assert!(seen.len() > 3, "{name}: {seen:?}");
            h.app.batch.open = false;
            h.app.add_shape.open = false;
            h.app.show_history = false;
            h.app.keymap.open = false;
            h.app.library.open = false;
            h.app.updates.open = false;
            h.app.users.open = false;
        }
        // Questions: their buttons are reached too.
        h.app.printer_ui.selected = Some("192.0.2.1".parse().unwrap());
        h.click("3D Printer");
        h.app.printer_ui.confirm = Some(crate::printer_ui::Control::Delete("/local/a.goo".into()));
        let _ = walk(&mut h, "printer's confirm question");
        h.app.printer_ui.confirm = None;
        h.app.printer_ui.selected = None;
        h.click("1  Prepare");
        assert!(!h.close_window());
        let seen = walk(&mut h, "quit question");
        assert!(seen.contains("Don't save"), "{seen:?}");
        assert!(problems.is_empty(), "{}", problems.join("\n"));
    }

    /// With the keyboard alone: Tab moves through the controls in reading
    /// order and Enter works the one that has the keyboard.
    #[test]
    fn keyboard_reaches_and_works_the_controls() {
        let mut h = Harness::new();
        h.add_tee();
        let focused = |h: &Harness| {
            h.app
                .agent
                .lock()
                .tree
                .controls()
                .into_iter()
                .find(|c| c.focused)
                .map(|c| c.name)
        };
        let mut seen = Vec::new();
        // Tab alone switches Prepare and Preview while no control has the
        // keyboard: Shift+Tab gives it to the last one, then Tab goes on.
        h.key(Modifiers::SHIFT, Key::Tab);
        for _ in 0..120 {
            h.key(Modifiers::NONE, Key::Tab);
            seen.push(focused(&h).unwrap_or_default());
            if seen.last().is_some_and(|n| n == "1  Prepare") {
                break;
            }
        }
        assert_eq!(
            seen.last().map(String::as_str),
            Some("1  Prepare"),
            "{seen:?}"
        );
        assert!(!seen.iter().any(|n| n == "Title bar"), "{seen:?}");
        // Reached by Tab: the focus ring shows.
        assert!(crate::theme::ring_on(&h.ctx).is_some());
        h.key(Modifiers::NONE, Key::Enter);
        assert_eq!(h.app.screen, Screen::Prepare, "{seen:?}");
        // The keyboard stays on the tab, and Shift+Tab goes back one.
        assert_eq!(focused(&h).as_deref(), Some("1  Prepare"));
        h.key(Modifiers::SHIFT, Key::Tab);
        assert_eq!(focused(&h).as_deref(), Some("Printer and resin details"));
        assert!(crate::theme::ring_on(&h.ctx).is_some());
        h.key(Modifiers::NONE, Key::Tab);
        assert_eq!(focused(&h).as_deref(), Some("1  Prepare"));
        // Every control in the panel, also below the window's edge: the
        // panel scrolls to show each one.
        h.click("1  Prepare");
        let window = h.ctx.content_rect();
        let mut panel = Vec::new();
        for _ in 0..120 {
            h.key(Modifiers::NONE, Key::Tab);
            let name = focused(&h).unwrap_or_default();
            let at = h
                .ctx
                .memory(|m| m.focused())
                .and_then(|id| h.ctx.read_response(id));
            let at = at.map(|r| r.rect).expect("a control has the keyboard");
            assert!(
                window.contains_rect(at),
                "{name:?} at {at:?} is out of sight"
            );
            if name == "Next: Supports" {
                break;
            }
            panel.push(name);
        }
        for name in ["Orientation", "Repair", "Arrange", "Resin settings…"] {
            assert!(
                panel.iter().any(|n| n == name),
                "Tab missed {name:?}: {panel:?}"
            );
        }
        h.key(Modifiers::NONE, Key::Enter);
        assert_eq!(h.app.screen, Screen::Prepare);
        // Clicked with the mouse, even the control that has the keyboard:
        // no ring.
        h.click("1  Prepare");
        assert_eq!(crate::theme::ring_on(&h.ctx), None);
        h.key(Modifiers::SHIFT, Key::Tab);
        assert!(crate::theme::ring_on(&h.ctx).is_some());
    }

    /// Type `text` as a keyboard does: each letter is a key press and
    /// the text it makes.
    fn type_keys(h: &mut Harness, text: &str) {
        for c in text.chars() {
            let key = Key::from_name(&c.to_uppercase().to_string())
                .or_else(|| (c == ' ').then_some(Key::Space));
            let ev = |pressed| Event::Key {
                key: key.unwrap(),
                physical_key: None,
                pressed,
                repeat: false,
                modifiers: Modifiers::NONE,
            };
            let mut down = Vec::new();
            if key.is_some() {
                down.push(ev(true));
            }
            down.push(Event::Text(c.to_string()));
            h.step(down);
            if key.is_some() {
                h.step(vec![ev(false)]);
            }
        }
        h.step(Vec::new());
    }

    /// Two blocks on the same spot, neither selected: A would arrange
    /// them and P would prepare them.
    fn overlapping_pair(h: &mut Harness) -> u64 {
        let a = h.add_block([20.0, 20.0, 10.0]);
        let b = h.add_block([20.0, 20.0, 10.0]);
        let pos = h.app.placements[&a].pos;
        h.app.placements.get_mut(&b).unwrap().pos = pos;
        h.app.apply_placement(b);
        h.step(Vec::new());
        a
    }

    /// Nothing a single-letter key does happened.
    #[track_caller]
    fn no_shortcut_ran(h: &mut Harness, screen: Screen, models: usize, field: &str) {
        assert!(!crate::magic::running(&h.app), "{field}: P prepared");
        assert!(
            !crate::edit::overlapping(&mut h.app).is_empty(),
            "{field}: A arranged"
        );
        assert_eq!(h.app.tool, Tool::Select, "{field}: a tool key");
        assert!(!h.app.skeleton, "{field}: Space");
        assert_eq!(h.app.screen, screen, "{field}");
        assert_eq!(h.app.scene.objects.len(), models, "{field}");
        assert!(
            h.app.scene.objects.iter().all(|o| o.visible),
            "{field}: V hid"
        );
    }

    /// Letters typed into a field go into it: P does not prepare, A does
    /// not arrange, and no other one-letter shortcut fires.
    #[test]
    fn letters_typed_into_fields_are_not_shortcuts() {
        const WORDS: &str = "pa ptrsmfv";
        // The object's note.
        let mut h = Harness::new();
        let a = overlapping_pair(&mut h);
        h.app.click_select(a, false);
        h.step(Vec::new());
        h.click("Object details");
        h.reveal("Note");
        let note = h.find("Note").expect("note label");
        h.click_at(note.right_center() + egui::vec2(60.0, 0.0));
        assert!(h.ctx.text_edit_focused(), "note not focused");
        type_keys(&mut h, WORDS);
        assert_eq!(h.app.scene.object(a).unwrap().note, WORDS);
        no_shortcut_ran(&mut h, Screen::Prepare, 2, "note");

        // A number field: the arrange spacing, clicked to type in.
        let mut h = Harness::new();
        overlapping_pair(&mut h);
        h.app.clear_selection();
        h.step(Vec::new());
        // Arrange is a fold in Place and orient, shut at first, below the
        // controls standing in for a selection; its Spacing, not the
        // automatic supports'.
        h.reveal("Arrange");
        h.click("Arrange");
        h.reveal("Turn models to fit more");
        let row = h.find_near("Spacing", "Turn models to fit more").unwrap();
        let field = h
            .widgets
            .iter()
            .filter(|(l, r)| l.ends_with(" mm") && (r.center().y - row.center().y).abs() < 4.0)
            .map(|(_, r)| *r)
            .next()
            .unwrap_or_else(|| panic!("no spacing field: {:?}", h.labels()));
        h.click_at(field.center());
        assert!(h.ctx.text_edit_focused(), "spacing not focused");
        type_keys(&mut h, "pa1");
        no_shortcut_ran(&mut h, Screen::Prepare, 2, "spacing");

        // The tag name (Option+T puts the cursor there).
        let mut h = Harness::new();
        overlapping_pair(&mut h);
        h.app.clear_selection();
        h.key(Modifiers::ALT, Key::T);
        type_keys(&mut h, WORDS);
        assert_eq!(h.app.supports.edit.tag_name, WORDS);
        no_shortcut_ran(&mut h, Screen::Prepare, 2, "tag name");

        // The library's search box.
        let dir = std::env::temp_dir().join(format!("rs-keys-library-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut h = Harness::new();
        overlapping_pair(&mut h);
        h.app.clear_selection();
        h.app.settings.prefs.library_dir = Some(dir.clone());
        h.app.library.open = true;
        h.settle();
        h.click("Search models");
        assert!(h.ctx.text_edit_focused(), "search not focused");
        type_keys(&mut h, WORDS);
        assert!(h.has(WORDS), "search box: {:?}", h.labels());
        no_shortcut_ran(&mut h, Screen::Prepare, 2, "library search");
        let _ = std::fs::remove_dir_all(&dir);

        // A model's new name (F2), then Enter: keys work again after.
        let mut h = Harness::new();
        let a = overlapping_pair(&mut h);
        h.app.click_select(a, false);
        h.key(Modifiers::NONE, Key::F2);
        assert!(h.app.renaming.is_some());
        h.key(Modifiers::COMMAND, Key::A);
        type_keys(&mut h, WORDS);
        h.app.clear_selection();
        no_shortcut_ran(&mut h, Screen::Prepare, 2, "rename");
        h.key(Modifiers::NONE, Key::Enter);
        assert!(h.app.renaming.is_none());
        assert_eq!(h.app.scene.object(a).unwrap().name, WORDS);
        h.key(Modifiers::NONE, Key::T);
        assert_eq!(h.app.tool, Tool::Move, "T after renaming");
    }

    /// In the Keyboard shortcuts window, P pressed for a new key is the
    /// new key: it does not also prepare the plate.
    #[test]
    fn p_chosen_as_a_new_key_does_not_prepare() {
        use crate::keymap::Action;
        let mut h = Harness::new();
        overlapping_pair(&mut h);
        h.app.clear_selection();
        h.app.keymap.open = true;
        h.settle();
        h.app.keymap.capture = Some(Action::Move);
        h.step(Vec::new());
        assert!(h.has("Press keys…"));
        type_keys(&mut h, "p");
        assert_eq!(h.app.keymap.capture, None);
        no_shortcut_ran(&mut h, Screen::Prepare, 2, "shortcut editor");
        let keys = &h.app.settings.prefs.shortcuts;
        assert_eq!(
            crate::keymap::binding(keys, Action::Move).map(|c| c.text()),
            Some("P".into())
        );
        assert_eq!(crate::keymap::binding(keys, Action::PrepareAll), None);
        let msg = h.app.message.clone().map(|m| m.0).unwrap_or_default();
        assert!(msg.contains("Prepare everything"), "{msg}");
    }

    fn message(h: &Harness) -> String {
        h.app.message.clone().map(|m| m.0).unwrap_or_default()
    }

    /// P with nothing to prepare says so instead of doing nothing.
    #[test]
    fn p_with_nothing_to_prepare_says_so() {
        let mut h = Harness::new();
        h.key(Modifiers::NONE, Key::P);
        assert!(!crate::magic::running(&h.app));
        assert!(!message(&h).is_empty(), "P on an empty plate said nothing");
        assert_eq!(h.app.screen, Screen::Prepare);
        // Only hidden models: nothing to prepare either.
        let mut h = Harness::new();
        let id = h.add_block([10.0, 10.0, 10.0]);
        h.app.scene.object_mut(id).unwrap().visible = false;
        h.app.message = None;
        h.step(Vec::new());
        h.key(Modifiers::NONE, Key::P);
        assert!(!crate::magic::running(&h.app));
        assert!(
            !message(&h).is_empty(),
            "P with only hidden models said nothing"
        );
    }

    /// P pressed again while it runs changes nothing; P on a plate with
    /// every model supported does it all again, supports re-made.
    #[test]
    fn p_twice_and_with_every_model_supported() {
        let mut h = Harness::new();
        let a = h.add_tee();
        let b = h.add_tee();
        h.app.clear_selection();
        h.key(Modifiers::NONE, Key::P);
        assert!(crate::magic::running(&h.app));
        h.key(Modifiers::NONE, Key::P);
        h.settle();
        let msg = message(&h);
        assert!(msg.contains("Oriented and supported 2 models"), "{msg}");
        assert_eq!(h.app.screen, Screen::Preview);
        h.settle();
        let supports = h.app.scene.supports.len();
        // Again, with every model supported: re-made from scratch.
        h.app.screen = Screen::Prepare;
        h.step(Vec::new());
        h.key(Modifiers::NONE, Key::P);
        h.settle();
        let msg = message(&h);
        assert!(msg.contains("Oriented and supported 2 models"), "{msg}");
        assert_eq!(h.app.scene.supports.len(), supports, "the same again");
        for id in [a, b] {
            assert!(crate::panels::has_supports(&h.app, id));
        }
        assert_eq!(h.app.screen, Screen::Preview);
    }

    /// P on the Export step while a slice runs: the plate is sliced once
    /// at the end, not after every model, and the slice is of the plate
    /// as prepared.
    #[test]
    fn p_while_slicing_slices_once_at_the_end() {
        let mut h = Harness::new();
        h.add_tee();
        h.add_tee();
        h.add_tee();
        h.app.clear_selection();
        h.app.screen = Screen::Preview;
        h.step(Vec::new());
        assert!(h.app.slice_job.is_some(), "the Export step slices");
        h.key(Modifiers::NONE, Key::P);
        assert!(crate::magic::running(&h.app));
        // The plate versions of the slices started while it runs (the last
        // may start in the frame it ends).
        let mut started = Vec::new();
        let mut was = h.app.slice_for;
        let t0 = std::time::Instant::now();
        while crate::magic::running(&h.app) {
            h.step(Vec::new());
            if h.app.slice_for != was {
                started.push(h.app.slice_for);
                was = h.app.slice_for;
            }
            assert!(t0.elapsed().as_secs() < HANG_SECS, "P never finished");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        h.settle();
        assert_eq!(h.app.slice_for, h.app.version);
        assert!(
            h.app
                .sliced
                .as_ref()
                .is_some_and(|s| s.version == h.app.version)
        );
        let msg = message(&h);
        assert!(
            started.iter().all(|&v| v == h.app.version),
            "slices of a half-prepared plate: {started:?}, prepared {}",
            h.app.version
        );
        assert!(msg.contains("Oriented and supported 3 models"), "{msg}");
    }

    /// A model too big for the printer (a 400 mm bar, which orienting
    /// stands on end): P stays put and says why.
    #[test]
    fn p_with_a_model_too_big_stays_and_says_why() {
        let mut h = Harness::new();
        h.add_tee();
        let bar = h.add_block([400.0, 30.0, 30.0]);
        h.app.clear_selection();
        h.key(Modifiers::NONE, Key::P);
        h.settle();
        let msg = message(&h);
        assert_ne!(h.app.screen, Screen::Preview, "{msg}");
        assert_eq!(crate::edit::outside_plate(&h.app), vec![bar]);
        assert!(msg.contains("do not fit the printer"), "{msg}");
        assert!(h.app.message.as_ref().is_some_and(|m| m.1), "not a warning");
        h.picture("p-too-big");
    }

    /// Hidden models are left alone by P, and not sliced.
    #[test]
    fn p_leaves_hidden_models_alone() {
        let mut h = Harness::new();
        let shown = h.add_tee();
        let hidden = h.add_tee();
        h.app.scene.object_mut(hidden).unwrap().visible = false;
        let before = h.app.placements[&hidden];
        h.app.clear_selection();
        h.step(Vec::new());
        h.key(Modifiers::NONE, Key::P);
        h.settle();
        h.settle();
        assert!(crate::panels::has_supports(&h.app, shown));
        assert!(!crate::panels::has_supports(&h.app, hidden));
        assert_eq!(h.app.placements[&hidden], before);
        assert_eq!(h.app.screen, Screen::Preview);
        let sliced = h.app.sliced.as_ref().expect("sliced");
        assert_eq!(sliced.version, h.app.version);
    }

    /// Space presses the button the keyboard is on, as Enter does,
    /// instead of switching the skeleton view.
    #[test]
    fn space_presses_the_focused_button() {
        let mut h = Harness::new();
        h.add_tee();
        let focused = |h: &Harness| {
            h.app
                .agent
                .lock()
                .tree
                .controls()
                .into_iter()
                .find(|c| c.focused)
                .map(|c| c.name)
        };
        h.key(Modifiers::SHIFT, Key::Tab);
        for _ in 0..120 {
            h.key(Modifiers::NONE, Key::Tab);
            if focused(&h).as_deref() == Some("1  Prepare") {
                break;
            }
        }
        assert_eq!(focused(&h).as_deref(), Some("1  Prepare"));
        h.key(Modifiers::NONE, Key::Space);
        assert_eq!(h.app.screen, Screen::Prepare, "Space did not press it");
        assert!(!h.app.skeleton, "Space switched the skeleton view instead");
        // A button clicked with the mouse: Space is the skeleton view.
        h.click("1  Prepare");
        h.key(Modifiers::NONE, Key::Space);
        assert!(h.app.skeleton);
        assert_eq!(h.app.screen, Screen::Prepare);
    }

    /// Arrange and Prepare everything are in the Edit menu too.
    #[test]
    fn edit_menu_arranges_the_plate() {
        let mut h = Harness::new();
        overlapping_pair(&mut h);
        h.app.clear_selection();
        h.menu("Edit");
        h.click_near("Arrange all objects", "New plate");
        assert!(
            crate::edit::overlapping(&mut h.app).is_empty(),
            "{:?}",
            h.app.message
        );
    }

    /// Where agents connect shows in `get_state`; a short path in the
    /// temporary folder, or no connection at all, also shows in the
    /// status line, not only in the log.
    #[test]
    fn the_agent_connection_is_reported() {
        use crate::agent::Listening;
        let mut h = Harness::new();
        let path = std::path::PathBuf::from("/tmp/offgrid-slicer-0123456789abcdef.sock");
        h.app.agent.listening = Listening::Short(path.clone());
        crate::app::report_agent_connection(&mut h.app);
        h.step(Vec::new());
        assert!(
            h.has("AI assistants connect through the temporary folder: the settings folder's path is too long"),
            "{:?}",
            h.app.message
        );
        assert_eq!(h.app.message.as_ref().map(|m| m.1), Some(false));
        let s = h.agent_ok("get_state", serde_json::json!({}));
        assert_eq!(
            s["connection"]["path"],
            path.to_string_lossy().as_ref(),
            "{s}"
        );
        assert_eq!(s["connection"]["short_path"], true);
        h.app.agent.listening = Listening::Failed("path must be shorter than SUN_LEN".into());
        crate::app::report_agent_connection(&mut h.app);
        h.step(Vec::new());
        assert!(h.has("AI assistants cannot connect: path must be shorter than SUN_LEN"));
        assert_eq!(h.app.message.as_ref().map(|m| m.1), Some(true));
        // The usual place says nothing in the status line.
        h.app.message = None;
        h.app.agent.listening = Listening::At("/x/agent.sock".into());
        crate::app::report_agent_connection(&mut h.app);
        assert!(h.app.message.is_none());
    }
}
