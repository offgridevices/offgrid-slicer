//! Control heights and widths, in points.

/// Every row's least height; every control (button, field, drop-down,
/// segment) is this tall.
pub const ROW_H: f32 = 28.0;
/// A panel's main buttons.
pub const MAIN_H: f32 = 32.0;
/// The steps at the top of the side panel (Prepare, Preview) are tabs
/// this tall: a little taller than a row, as they say where you are.
pub const STEP_TAB_H: f32 = 32.0;
/// From a track's edge to the choices on it.
pub const TRACK_PAD: f32 = 2.0;
/// A progress bar inside a section (a download, the printer's storage).
pub const THIN_BAR: f32 = 6.0;
/// The width of a field's control, so a panel's fields line up.
pub const VALUE_W: f32 = 92.0;
/// The label column of a [`form`](crate::theme::form).
pub const LABEL_W: f32 = 120.0;
