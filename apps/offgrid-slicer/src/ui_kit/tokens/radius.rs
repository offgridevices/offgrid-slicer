//! Corner radii (token `geometry.radius`): one for every control, one for
//! what sits inside a control (a chosen segment on its track, nested by
//! the track's [`super::size::TRACK_PAD`]), one for cards and windows.

/// Buttons, inputs, selects, tabs, segmented tracks.
pub const CONTROL: u8 = 8;
/// Cards, panels and windows.
pub const CARD: u8 = 14;
/// Anything inside a control or a row: a segment on its track, a
/// row's hover wash.
pub const INNER: u8 = 6;
/// Keyboard keys and badges.
pub const BADGE: u8 = 4;
/// A round-ended pill (a step's number in the setup).
pub const PILL: u8 = 11;
