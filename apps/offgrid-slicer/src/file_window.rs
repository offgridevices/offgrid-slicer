//! File windows: open, save and choose a folder. Each one slides down from
//! the app's window as a sheet and answers later, while the app keeps
//! drawing. A file window that waits for its answer inside the window
//! system's event handler crashes the app on macOS.
//!
//! One file window is open at a time. [`ask`] runs a step with the chosen
//! paths once they come; a panel that keeps its own state holds a
//! [`FileWindow`] and calls [`FileWindow::answer`] each frame instead.
//!
//! An agent cannot use the system's file windows: when its own click asks
//! for one, the app waits for the agent to name the paths instead
//! ([`agent_answer`]), with a card a person can cancel it from.

use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, Wake, Waker};

use eframe::egui;
use rfd::{AsyncFileDialog, FileHandle};

use crate::app::App;
use crate::ui_kit::Button;

/// What the window asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pick {
    File,
    Files,
    Folder,
    Save,
}

/// Set while a file window is open.
static OPEN: AtomicBool = AtomicBool::new(false);

/// The file window an agent was asked: what it picks, and its answer once
/// given (empty when cancelled).
#[derive(Default)]
struct ForAgent {
    pick: Option<Pick>,
    given: Option<Vec<PathBuf>>,
}

static FOR_AGENT: Mutex<ForAgent> = Mutex::new(ForAgent {
    pick: None,
    given: None,
});

fn for_agent() -> std::sync::MutexGuard<'static, ForAgent> {
    FOR_AGENT.lock().unwrap_or_else(|e| e.into_inner())
}

/// A system file window is open (only a person can answer it).
pub fn is_open() -> bool {
    OPEN.load(Ordering::SeqCst) && waiting_for_agent().is_none()
}

/// The file window waiting for an agent's answer, by what it picks.
pub fn waiting_for_agent() -> Option<Pick> {
    let a = for_agent();
    a.pick.filter(|_| a.given.is_none())
}

/// What an agent names for the file window waiting for it; an empty list
/// cancels it. Paths to open must exist; a path to save to must not, in a
/// folder that does.
pub fn agent_answer(paths: Vec<PathBuf>) -> Result<(), String> {
    let mut a = for_agent();
    let Some(pick) = a.pick.filter(|_| a.given.is_none()) else {
        return Err(r"no file window is waiting for an answer".into());
    };
    let bad = |p: &PathBuf| match pick {
        Pick::File | Pick::Files => (!p.is_file()).then(|| format!("no file at {}", p.display())),
        Pick::Folder => (!p.is_dir()).then(|| format!("no folder at {}", p.display())),
        Pick::Save if p.exists() => {
            Some(format!("{} already exists; name a new file", p.display()))
        }
        Pick::Save => (!p
            .parent()
            .is_some_and(|d| d.as_os_str().is_empty() || d.is_dir()))
        .then(|| format!("no folder for {}", p.display())),
    };
    if let Some(e) = paths.iter().find_map(bad) {
        return Err(e);
    }
    if paths.len() > 1 && pick != Pick::Files {
        return Err(r"this file window takes one path".into());
    }
    a.given = Some(paths);
    Ok(())
}

type Answer = Pin<Box<dyn Future<Output = Vec<PathBuf>>>>;

/// An open file window.
pub struct FileWindow {
    /// The system's window; None while an agent answers instead.
    answer: Option<Answer>,
}

impl FileWindow {
    /// Open the window, unless another one is open: the system's, or, when
    /// an agent's input asked for it, one the agent answers.
    pub fn open(dialog: AsyncFileDialog, pick: Pick) -> Option<Self> {
        if OPEN.swap(true, Ordering::SeqCst) {
            return None;
        }
        if crate::agent::input_from_agent() {
            *for_agent() = ForAgent {
                pick: Some(pick),
                given: None,
            };
            return Some(Self { answer: None });
        }
        fn one(h: Option<FileHandle>) -> Vec<PathBuf> {
            h.map(|h| vec![h.path().to_path_buf()]).unwrap_or_default()
        }
        // The window opens when its future is made, not when first polled.
        let answer: Answer = match pick {
            Pick::File => {
                let f = dialog.pick_file();
                Box::pin(async move { one(f.await) })
            }
            Pick::Files => {
                let f = dialog.pick_files();
                Box::pin(async move {
                    f.await
                        .unwrap_or_default()
                        .iter()
                        .map(|h| h.path().to_path_buf())
                        .collect()
                })
            }
            Pick::Folder => {
                let f = dialog.pick_folder();
                Box::pin(async move { one(f.await) })
            }
            Pick::Save => {
                let f = dialog.save_file();
                Box::pin(async move { one(f.await) })
            }
        };
        Some(Self {
            answer: Some(answer),
        })
    }

    /// The chosen paths once the window has closed (none if cancelled).
    /// Until then the app is redrawn when the answer comes.
    pub fn answer(&mut self, ctx: &egui::Context) -> Option<Vec<PathBuf>> {
        let Some(answer) = &mut self.answer else {
            return for_agent().given.take();
        };
        let waker = Waker::from(Arc::new(Redraw(ctx.clone())));
        match answer.as_mut().poll(&mut Context::from_waker(&waker)) {
            Poll::Ready(paths) => Some(paths),
            Poll::Pending => None,
        }
    }
}

impl Drop for FileWindow {
    fn drop(&mut self) {
        if self.answer.is_none() {
            *for_agent() = ForAgent::default();
        }
        OPEN.store(false, Ordering::SeqCst);
    }
}

struct Redraw(egui::Context);

impl Wake for Redraw {
    fn wake(self: Arc<Self>) {
        self.0.request_repaint();
    }
}

type Then = Box<dyn FnOnce(&mut App, &egui::Context, Vec<PathBuf>)>;

/// The app's open file window and what to do with its answer.
#[derive(Default)]
pub struct Waiting(Option<(FileWindow, Then)>);

/// Open a file window; `then` gets the chosen paths (at least one) and is
/// not run if the window is cancelled.
pub fn ask(
    waiting: &mut Waiting,
    dialog: AsyncFileDialog,
    pick: Pick,
    then: impl FnOnce(&mut App, &egui::Context, Vec<PathBuf>) + 'static,
) {
    if let Some(w) = FileWindow::open(dialog, pick) {
        waiting.0 = Some((w, Box::new(then)));
    }
}

/// While an agent is to answer a file window: a card saying so, from which
/// a person can cancel it (each frame).
pub fn agent_card(ctx: &egui::Context) {
    let Some(pick) = waiting_for_agent() else {
        return;
    };
    let what = match pick {
        Pick::File | Pick::Files => "The assistant is choosing a file to open",
        Pick::Folder => "The assistant is choosing a folder",
        Pick::Save => "The assistant is choosing where to save",
    };
    egui::Window::new(crate::i18n::tr("File window"))
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_TOP, [0.0, 80.0])
        .show(ctx, |ui| {
            ui.label(crate::i18n::tr(what));
            if Button::new("Cancel").show(ui).clicked() {
                for_agent().given = Some(Vec::new());
            }
        });
    // Its answer comes from another thread's request: look again soon.
    ctx.request_repaint_after(std::time::Duration::from_millis(100));
}

/// Take the answer of the app's file window, if it has come (each frame).
pub fn poll(app: &mut App, ctx: &egui::Context) {
    let Some((w, _)) = &mut app.file_window.0 else {
        return;
    };
    let Some(paths) = w.answer(ctx) else { return };
    let Some((_, then)) = app.file_window.0.take() else {
        return;
    };
    if !paths.is_empty() {
        then(app, ctx, paths);
    }
}
