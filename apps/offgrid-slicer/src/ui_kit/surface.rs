//! Surfaces by role: every frame's fill, outline and corners come from
//! here, so a card, a sheet or a pop-out looks the same wherever it is and
//! changes in one place. Margins are the caller's (they follow the
//! content), set on the frame given back.

use eframe::egui::{Color32, Frame, Margin, Stroke, Style};

use super::tokens::{color, radius, space};

/// Surfaces by role.
pub struct Surface;

impl Surface {
    /// Nothing to see: room round the content only.
    pub fn plain() -> Frame {
        Frame::new()
    }

    /// The window's ground (the title bar, the status bar, the panels).
    pub fn bar() -> Frame {
        Frame::new().fill(color::bar())
    }

    /// The side panel: on the ground, its boxes raised on it,
    /// [`space::VIEW_INSET`] from the 3-D view's panel and the status bar,
    /// and starting at the title bar's foot, level with the 3-D view (the
    /// bar's own room under its tabs is the gap). On the right
    /// [`space::PANEL_MARGIN`], room for the scroll bar, which sits in that
    /// margin (`layout::scroll_in_margin`).
    pub fn side_panel() -> Frame {
        Self::bar().inner_margin(Margin {
            left: space::VIEW_INSET,
            right: space::PANEL_MARGIN,
            top: 0,
            bottom: space::VIEW_INSET,
        })
    }

    /// A floating window, with a card's corners (the theme's window look).
    pub fn window(style: &Style) -> Frame {
        Frame::window(style)
    }

    /// A pop-out: a menu, a hover card, a drop-down's list.
    pub fn popup(style: &Style) -> Frame {
        Frame::popup(style)
    }

    /// A sheet over the window (the first-run setup, the tour's cards): a
    /// pop-out's fill and outline, with a card's corners.
    pub fn sheet() -> Frame {
        Frame::new()
            .fill(color::popout())
            .stroke(Stroke::new(1.0, color::hairline_strong()))
            .corner_radius(radius::CARD)
    }

    /// A card inside a panel (a tip): Hangar White (Black Box at night).
    pub fn card() -> Frame {
        Frame::new()
            .fill(color::faint())
            .corner_radius(radius::INNER)
    }

    /// A card washed in a status's or a part's colour (`wash`, already
    /// faded).
    pub fn wash(wash: Color32) -> Frame {
        Frame::new().fill(wash).corner_radius(radius::INNER)
    }

    /// A tile in a button's fill (a choice in the setup).
    pub fn tile() -> Frame {
        Frame::new()
            .fill(color::button())
            .corner_radius(radius::INNER)
    }

    /// A pill in a button's fill (a step's number).
    pub fn pill() -> Frame {
        Frame::new()
            .fill(color::button())
            .corner_radius(radius::PILL)
    }

    /// Outlined by a hairline, with inner corners (a box in a list).
    pub fn outlined() -> Frame {
        Frame::new()
            .stroke(Stroke::new(1.0, color::hairline()))
            .corner_radius(radius::INNER)
    }

    /// Outlined by a hairline, with a card's corners.
    pub fn outlined_card() -> Frame {
        Frame::new()
            .corner_radius(radius::CARD)
            .stroke(Stroke::new(1.0, color::hairline()))
    }

    /// A key cap: `Cmd+Z`.
    pub fn keycap() -> Frame {
        Frame::new()
            .fill(color::button())
            .stroke(Stroke::new(1.0, color::hairline_strong()))
            .corner_radius(radius::BADGE)
    }
}
