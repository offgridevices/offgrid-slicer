//! The spacing scale (points): every gap in the panels is one of these,
//! and the margins built from them.

/// Between the lines of one item: a row's name over its facts.
pub const XXS: f32 = 2.0;
pub const XS: f32 = 4.0;
pub const S: f32 = 8.0;
pub const M: f32 = 12.0;
pub const L: f32 = 16.0;
pub const XL: f32 = 24.0;

/// The side panel's right margin (the scroll bar's lane) and the status
/// bar's words from the window's edges.
pub const PANEL_MARGIN: i8 = 12;
/// Between one section and the next.
pub const SECTION_GAP: f32 = L;
/// Inside a pop-out card or a menu, from its edges.
pub const BOX_MARGIN: i8 = 10;
/// The gap between the 3-D view's panel and the ground's edges round it
/// (under the title bar, the bar's own room under its tabs).
pub const VIEW_INSET: i8 = 8;
