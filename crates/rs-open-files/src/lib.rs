//! Files macOS asks the app to open: a model double-clicked in Finder,
//! chosen with Open With, or dropped on the app's Dock icon. macOS sends
//! these as an "open documents" event, not on the command line, both when
//! it launches the app for them and while the app is running. The paths
//! are queued here for the app to take each frame.
//!
//! On Windows and Linux a double-clicked file (or "Open with") starts the
//! app with the file's path on the command line; those paths are queued
//! the same way at start.
//!
//! Quitting asked from outside the window (Cmd+Q in the app menu, Quit in
//! the Dock, AppleScript, logging out) is held here too, so the app can ask
//! about unsaved work first: see [`own_quit`] and [`quit_asked`].

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};

#[cfg(target_os = "macos")]
mod apple_events;

static QUEUE: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());
static QUIT: AtomicBool = AtomicBool::new(false);
static WAKE: OnceLock<Box<dyn Fn() + Send + Sync>> = OnceLock::new();

/// Start listening. Call on the main thread before the app's event loop
/// starts, so the files the app was launched for are caught too.
pub fn listen() {
    #[cfg(target_os = "macos")]
    apple_events::install();
    #[cfg(not(target_os = "macos"))]
    arrived(
        std::env::args_os()
            .skip(1)
            .map(PathBuf::from)
            .filter(|p| p.is_file())
            .collect(),
    );
}

/// Call `wake` (to ask for a redraw) whenever files arrive. Set once.
pub fn set_wake(wake: Box<dyn Fn() + Send + Sync>) {
    let _ = WAKE.set(wake);
}

/// The files asked for since the last call, in the order they came.
pub fn take() -> Vec<PathBuf> {
    std::mem::take(&mut *QUEUE.lock().unwrap_or_else(|e| e.into_inner()))
}

/// Take over quitting: from now on the app menu's Quit, and a quit asked
/// by the Dock, AppleScript or logging out, only set [`quit_asked`]; the
/// app then closes its window when it is ready. Call on the main thread
/// once the app menu exists (when the app's window is made).
pub fn own_quit() {
    #[cfg(target_os = "macos")]
    apple_events::own_quit();
}

/// Name the app `name` in its menu (macOS names it by its file otherwise:
/// "Quit offgrid-slicer"). Call on the main thread once the menu exists.
pub fn name_menu(name: &str) {
    #[cfg(target_os = "macos")]
    apple_events::name_menu(name);
    #[cfg(not(target_os = "macos"))]
    let _ = name;
}

/// Quitting was asked since the last call.
pub fn quit_asked() -> bool {
    QUIT.swap(false, Ordering::SeqCst)
}

#[cfg(any(target_os = "macos", test))]
fn asked_to_quit() {
    QUIT.store(true, Ordering::SeqCst);
    if let Some(wake) = WAKE.get() {
        wake();
    }
}

fn arrived(paths: Vec<PathBuf>) {
    if paths.is_empty() {
        return;
    }
    QUEUE
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .extend(paths);
    if let Some(wake) = WAKE.get() {
        wake();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_are_handed_over_once_in_order() {
        arrived(vec!["a.stl".into()]);
        arrived(Vec::new());
        arrived(vec!["b.3mf".into(), "c.obj".into()]);
        let got: Vec<PathBuf> = take();
        assert_eq!(got, ["a.stl", "b.3mf", "c.obj"].map(PathBuf::from));
        assert!(take().is_empty());
    }

    #[test]
    fn a_quit_request_is_reported_once() {
        assert!(!quit_asked());
        asked_to_quit();
        assert!(quit_asked());
        assert!(!quit_asked());
    }
}
