//! AI agents use the app the way a person does. An agent reads the window's
//! controls (the same list screen readers get), clicks, types, drags and
//! presses keys (delivered to the window as mouse and keyboard input), sees
//! the window and the 3-D scene, and asks for the few things a person does
//! in the system's own file windows (open, export, save to a path).
//!
//! Requests come over a socket that only this user can open (see
//! [`socket`]); `offgrid-slicer mcp` relays them for AI apps (see [`mcp`]).
//! Each request is answered on the app's own thread between frames, and
//! once what it did has been drawn.

pub mod mcp;
mod printers;
mod recordings;
mod socket;
pub mod tools;
mod transport;
pub mod tree;

use std::collections::VecDeque;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use eframe::egui::{self, Event, Modifiers};
use serde_json::Value;

use crate::app::App;

/// The answer to a request the app had when it closed: what was asked
/// may itself have closed it (as "Don't save" on quitting does).
pub const CLOSED: &str = "the app closed before answering; what was asked may have closed it. \
The next call opens it again";

/// A tool's answer: what it found or did, or why it could not.
pub type Reply = Result<Value, String>;

/// One request from an agent.
pub struct Request {
    pub method: String,
    pub params: Value,
    pub reply: Sender<Reply>,
    /// The frame from which it is taken up: one whole frame after it
    /// came, so it sees the window as it is now, not as last drawn.
    pub from_frame: Option<u64>,
}

/// Input for one frame.
pub struct Batch {
    pub events: Vec<Event>,
    pub modifiers: Modifiers,
}

/// What the socket thread and the window's frames share.
#[derive(Default)]
pub struct Shared {
    pub tree: tree::Tree,
    /// Frames drawn since the start.
    pub frames: u64,
    /// Agent input still to deliver, one batch per frame.
    pub input: VecDeque<Batch>,
    pub requests: VecDeque<Request>,
    /// Keys the agent's last input held down.
    held: Modifiers,
    /// The window's picture once a screenshot asked for comes.
    pub picture: Option<Arc<egui::ColorImage>>,
}

/// Gives a waiting request's answer once there is one.
pub type Check = Box<dyn FnMut(&mut App, &egui::Context) -> Option<Reply>>;

/// How often a waiting request is looked at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pace {
    /// Every frame, with frames kept coming: input on its way to the window.
    Frames,
    /// A few times a second: background work, which redraws when done.
    Poll,
}

/// Frames requests wait at most for the first control list.
const HOLD_FRAMES: u32 = 30;

/// How often a `Pace::Poll` request is looked at.
const POLL: Duration = Duration::from_millis(250);

/// A request waiting for frames, a job or a picture.
pub struct Waiter {
    pub reply: Sender<Reply>,
    pub deadline: Instant,
    pub pace: Pace,
    pub check: Check,
    /// For `Pace::Frames`: the timeout counts from the last frame drawn, so
    /// a slow app (a heavy plate, a busy computer) is waited for and only
    /// one that stopped drawing times out; `cap` bounds the whole wait.
    timeout: Duration,
    last_frame: u64,
    cap: Instant,
}

/// A `Pace::Frames` wait that keeps seeing frames ends after at most this
/// many of its timeouts.
const FRAMES_CAP: u32 = 12;

/// Where agents reach this copy of the app, as found when it started.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Listening {
    /// Not started (tests).
    #[default]
    Off,
    /// In the settings folder, as usual.
    At(std::path::PathBuf),
    /// At a short name in the temporary folder: the settings folder's
    /// path is too long for a socket.
    Short(std::path::PathBuf),
    /// Another copy of the app already answers there.
    Elsewhere,
    /// Agents cannot connect; why.
    Failed(String),
}

/// The agent side of the app.
#[derive(Default)]
pub struct Agent {
    pub shared: Arc<Mutex<Shared>>,
    pub listening: Listening,
    waiting: Vec<Waiter>,
    /// The control list is made (egui builds it only when asked).
    tree_on: bool,
    /// Frames requests have waited for the first control list.
    held: u32,
    /// When an agent last asked or was answered.
    last: Option<Instant>,
}

impl Agent {
    pub fn lock(&self) -> MutexGuard<'_, Shared> {
        self.shared.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Hand a request to the app (from any thread); the answer comes on
    /// the returned channel.
    pub fn submit(shared: &Mutex<Shared>, method: &str, params: Value) -> Receiver<Reply> {
        let (reply, rx) = channel();
        let mut s = shared.lock().unwrap_or_else(|e| e.into_inner());
        s.requests.push_back(Request {
            method: method.to_string(),
            params,
            reply,
            from_frame: None,
        });
        rx
    }

    /// Requests in hand, input still to deliver or a request waiting on
    /// frames: frames should keep coming.
    pub fn has_work(&self) -> bool {
        if self.waiting.iter().any(|w| w.pace == Pace::Frames) {
            return true;
        }
        let s = self.lock();
        !s.requests.is_empty() || !s.input.is_empty()
    }

    /// Queue input, one batch per frame; the frame count once all of it
    /// has been delivered and its effect drawn.
    pub fn send_input(&self, batches: Vec<Batch>) -> u64 {
        let mut s = self.lock();
        s.input.extend(batches);
        s.frames + s.input.len() as u64 + 2
    }

    pub fn frames(&self) -> u64 {
        self.lock().frames
    }

    /// Answer once `check` gives an answer, or with `timeout`'s message
    /// when it has not by then.
    pub fn wait(&mut self, reply: Sender<Reply>, timeout: Duration, pace: Pace, check: Check) {
        let now = Instant::now();
        let last_frame = self.frames();
        self.waiting.push(Waiter {
            reply,
            deadline: now + timeout,
            pace,
            check,
            timeout,
            last_frame,
            cap: now + timeout * FRAMES_CAP,
        });
    }
}

/// How long the status bar says an agent is at work after its last request.
const SHOW_AT_WORK: Duration = Duration::from_secs(8);

impl Agent {
    /// An agent has asked something in the last few seconds.
    pub fn at_work(&self) -> bool {
        self.last.is_some_and(|t| t.elapsed() < SHOW_AT_WORK)
    }

    /// Pictures for the website: as if no agent had asked anything.
    #[cfg(test)]
    pub fn forget_at_work(&mut self) {
        self.last = None;
    }
}

thread_local! {
    /// Set for a frame whose input came from an agent.
    static AGENT_INPUT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// This frame's input came from an agent (so a file window it opens is
/// answered by the agent, not shown to the person).
pub fn input_from_agent() -> bool {
    AGENT_INPUT.with(std::cell::Cell::get)
}

/// Feeds agent input into frames and keeps the control list current.
struct Hook(Arc<Mutex<Shared>>);

impl egui::plugin::Plugin for Hook {
    fn debug_name(&self) -> &'static str {
        "agent"
    }

    fn input_hook(&mut self, ctx: &egui::Context, input: &mut egui::RawInput) {
        let mut s = self.0.lock().unwrap_or_else(|e| e.into_inner());
        // Keys held for agent input, let go once it is delivered.
        let batch = s.input.pop_front();
        let held = batch.as_ref().map_or(Modifiers::NONE, |b| b.modifiers);
        if held != s.held {
            input.events.push(Event::ModifiersChanged(held));
            s.held = held;
        }
        AGENT_INPUT.with(|f| f.set(batch.as_ref().is_some_and(|b| !b.events.is_empty())));
        if let Some(b) = batch {
            input.events.extend(b.events);
        }
        if !s.input.is_empty() {
            ctx.request_repaint();
        }
    }

    fn output_hook(&mut self, _ctx: &egui::Context, output: &mut egui::FullOutput) {
        let mut s = self.0.lock().unwrap_or_else(|e| e.into_inner());
        s.frames += 1;
        if let Some(u) = &output.platform_output.accesskit_update {
            s.tree.apply(u);
        }
    }
}

/// Connect the agent side to the window's frames.
pub fn install(ctx: &egui::Context, agent: &Agent) {
    ctx.add_plugin(Hook(agent.shared.clone()));
}

/// Install, and take requests from agents on this user's socket.
pub fn start(app: &mut App, ctx: &egui::Context) {
    install(ctx, &app.agent);
    app.agent.listening = socket::listen(app.agent.shared.clone(), ctx.clone());
    crate::app::report_agent_connection(app);
}

/// Where agents connect, for `get_state`.
pub fn connection(app: &App) -> Value {
    match &app.agent.listening {
        Listening::Off => Value::Null,
        Listening::At(p) => serde_json::json!({"path": p}),
        Listening::Short(p) => serde_json::json!({
            "path": p,
            "short_path": true,
            "why": "the settings folder's path is too long for a socket",
        }),
        Listening::Elsewhere => serde_json::json!({"elsewhere": true}),
        Listening::Failed(why) => serde_json::json!({"error": why}),
    }
}

/// Before each frame, also while the window is hidden: keep frames coming
/// while an agent waits on them.
/// An agent's request is in hand or waiting for its answer.
pub fn waiting(app: &App) -> bool {
    app.agent.has_work() || !app.agent.waiting.is_empty()
}

pub fn keep_drawing(app: &App, ctx: &egui::Context) {
    if waiting(app) {
        ctx.send_viewport_cmd(egui::ViewportCommand::RequestPaintWhileHidden);
    }
}

/// Each frame: start new requests and answer waiting ones.
pub fn serve(app: &mut App, ctx: &egui::Context) {
    let (requests, ready): (Vec<Request>, bool) = {
        let mut s = app.agent.lock();
        // A window that was not drawing (hidden, or idle since something
        // changed) shows the control list of its last frame: take each
        // request up only once a whole frame has been drawn after it came.
        let now = s.frames;
        let mut due = Vec::new();
        let mut later = VecDeque::new();
        for mut r in s.requests.drain(..) {
            let from = *r.from_frame.get_or_insert(now + 2);
            if now >= from {
                due.push(r);
            } else {
                later.push_back(r);
            }
        }
        if !later.is_empty() {
            ctx.request_repaint();
        }
        s.requests = later;
        (due, s.tree.ready())
    };
    // egui makes the control list only once asked, and it reaches us a
    // frame or two later: hold requests until it has (a few frames at
    // most), so the first one after the app opens sees the controls.
    if !requests.is_empty() && !ready && app.agent.held < HOLD_FRAMES {
        if !app.agent.tree_on {
            ctx.enable_accesskit();
            app.agent.tree_on = true;
        }
        app.agent.held += 1;
        let mut s = app.agent.lock();
        for r in requests.into_iter().rev() {
            s.requests.push_front(r);
        }
        ctx.request_repaint();
        return;
    }
    if !requests.is_empty() || !app.agent.waiting.is_empty() {
        app.agent.last = Some(Instant::now());
        ctx.request_repaint_after(SHOW_AT_WORK);
    }
    for r in requests {
        log::debug!("agent asks {} {}", r.method, r.params);
        match tools::call(app, ctx, &r.method, &r.params) {
            tools::Step::Done(answer) => {
                log_answer(&r.method, &answer);
                let _ = r.reply.send(answer);
            }
            tools::Step::Wait(timeout, pace, check) => {
                log::debug!("agent's {} waits for the app", r.method);
                app.agent.wait(r.reply, timeout, pace, check)
            }
        }
    }
    let waiting = std::mem::take(&mut app.agent.waiting);
    let now = Instant::now();
    let frames = app.agent.frames();
    for mut w in waiting {
        if matches!(w.pace, Pace::Frames) && frames > w.last_frame {
            w.last_frame = frames;
            w.deadline = (now + w.timeout).min(w.cap);
        }
        if let Some(answer) = (w.check)(app, ctx) {
            log_answer("waiting call", &answer);
            let _ = w.reply.send(answer);
        } else if now >= w.deadline {
            log::warn!("an agent call timed out waiting for the app");
            let _ = w.reply.send(Err(
                "timed out; the app is still working (call wait_until_idle or get_state)".into(),
            ));
        } else {
            app.agent.waiting.push(w);
        }
    }
    if app.agent.has_work() {
        ctx.request_repaint();
    } else if !app.agent.waiting.is_empty() {
        ctx.request_repaint_after(POLL);
    }
}

/// Write an answer to the agent in the log: failures always, the rest in
/// full at Everything.
fn log_answer(method: &str, answer: &Result<serde_json::Value, String>) {
    match answer {
        Ok(v) => log::trace!("agent's {method} answered {v}"),
        Err(e) => log::warn!("agent's {method} failed: {e}"),
    }
}
