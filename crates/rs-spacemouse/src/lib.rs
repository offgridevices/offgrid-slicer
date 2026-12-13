//! 3D mouse input. The 3Dconnexion driver for macOS, when installed, is
//! loaded at run time and reports the cap's six axes and its buttons; the
//! latest state is kept here for the app to read each frame. Without the
//! driver nothing is loaded and the state stays at rest.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicI32, AtomicU32, Ordering};

#[cfg(target_os = "macos")]
mod driver;

/// The cap's position: `[x, y, z, rx, ry, rz]` as the driver reports them
/// (about ±350 at full deflection), and the buttons held, one bit each.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct State {
    pub axes: [i16; 6],
    pub buttons: u32,
}

/// Whether the 3D mouse can be used.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    /// The 3Dconnexion driver is not installed (or this is not a Mac).
    NoDriver,
    /// The driver is loaded and this app is registered with it.
    Ready,
    /// The driver is there but refused the app; the text says how.
    Failed(String),
}

static AXES: [AtomicI32; 6] = [const { AtomicI32::new(0) }; 6];
static BUTTONS: AtomicU32 = AtomicU32::new(0);
static WAKE: OnceLock<Box<dyn Fn() + Send + Sync>> = OnceLock::new();
static STATUS: OnceLock<Status> = OnceLock::new();

/// Connect to the driver once; later calls give the first answer.
/// `wake` is called when the cap moves or a button changes, from the
/// driver's thread, to ask for a redraw.
pub fn start(app_name: &str, wake: Box<dyn Fn() + Send + Sync>) -> Status {
    STATUS
        .get_or_init(|| {
            let _ = WAKE.set(wake);
            connect(app_name)
        })
        .clone()
}

#[cfg(target_os = "macos")]
fn connect(app_name: &str) -> Status {
    driver::connect(app_name)
}

#[cfg(not(target_os = "macos"))]
fn connect(_app_name: &str) -> Status {
    Status::NoDriver
}

/// The latest state.
pub fn state() -> State {
    let mut axes = [0i16; 6];
    for (a, v) in axes.iter_mut().zip(&AXES) {
        *a = v.load(Ordering::Relaxed) as i16;
    }
    State {
        axes,
        buttons: BUTTONS.load(Ordering::Relaxed),
    }
}

/// Record a new cap position (from the driver, or from tests).
pub fn set_axes(axes: [i16; 6]) {
    for (v, a) in AXES.iter().zip(axes) {
        v.store(i32::from(a), Ordering::Relaxed);
    }
    wake();
}

/// Record which buttons are held (from the driver, or from tests).
pub fn set_buttons(buttons: u32) {
    BUTTONS.store(buttons, Ordering::Relaxed);
    wake();
}

fn wake() {
    if let Some(w) = WAKE.get() {
        w();
    }
}

/// Tests share the one stored state, so they take turns.
#[cfg(test)]
pub(crate) static TEST_TURN: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_latest_state_is_kept() {
        let _turn = TEST_TURN.lock().unwrap();
        set_axes([1, -2, 3, -4, 5, -6]);
        set_buttons(0b10);
        assert_eq!(
            state(),
            State {
                axes: [1, -2, 3, -4, 5, -6],
                buttons: 2
            }
        );
        set_axes([0; 6]);
        set_buttons(0);
        assert_eq!(state(), State::default());
    }
}
