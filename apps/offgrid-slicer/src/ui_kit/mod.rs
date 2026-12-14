//! The design system: the tokens every screen is drawn with and, batch by
//! batch, the components built on them (see the gallery test).
//!
//! The only place that may build egui's own widgets (`clippy.toml` bans
//! them elsewhere): every other screen draws with these components.

#![allow(clippy::disallowed_types, clippy::disallowed_methods)]

pub mod audit;
mod badge;
mod button;
mod field;
#[cfg(test)]
mod gallery;
mod number;
mod overlay;
mod scale;
pub mod segmented;
mod select;
mod stand_in;
mod surface;
mod toggle;
pub mod tokens;
mod words;

pub use badge::{Chip, Keycap, StatusDot};
use button::filled;
pub use button::{Button, ButtonType, Look};
pub use field::{SearchField, TextField, cursor_at_end, select_all};
pub use number::NumberField;
pub use overlay::{HoverCard, Tooltip};
pub use scale::NeedScale;
pub use select::{MoreMenu, Select};
pub use stand_in::{BLANK, stand_in, standing_in};
pub use surface::Surface;
pub use toggle::{Checkbox, Radio};
pub use words::Text;
