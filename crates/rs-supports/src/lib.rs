//! Support and raft meshes for resin printing.
//!
//! Supports are the scene's parametric supports
//! ([`rs_scene::ParametricSupport`], world coordinates, plate at z = 0):
//! a contact tip, a shaft and either a plate base or a foot on the model,
//! plus branches (base on another support's shaft) and braces (tip and base
//! on two supports). [`SupportBuilder`] resolves them together and turns
//! each into closed, outward-wound meshes; parts of a support may overlap,
//! which the slicer's non-zero fill handles.
//!
//! Placing supports: by hand ([`support_at`], [`mini_support_at`],
//! [`support_on_support`]), automatically ([`auto_supports`], optionally
//! parented into trees, [`auto_parent`]), on a grid ([`support_grid`]),
//! over a painted area ([`area_supports`]) and braced together
//! ([`brace_supports`]); editing one ([`make_vertical`], [`make_straight`],
//! [`make_pillar`], [`recalculate`]); islands for display
//! ([`find_islands`]).
//!
//! The geometry is exact down to facet counts, joins, radius clamps and
//! tip and foot blending, so the same inputs always slice to the same
//! layers.

mod auto;
#[cfg(test)]
mod bench_islands;
mod bracing;
mod branch;
mod budget;
mod build;
mod edge;
mod edit;
mod fill;
mod grid;
mod ground;
mod hull;
mod layers;
mod limits;
mod overload;
mod params;
mod place;
mod preset;
pub mod quality;
mod raft;
mod relocate;
mod route;
pub mod samples;
mod shape;
mod size;
mod stack;
mod thin;
mod trace;

pub use auto::{
    AutoSupportError, AutoSupportOptions, AutoSupportResult, FLAT_SHARE, LoadSizing,
    STANDS_FLAT_MM2, STANDS_FLAT_SHARE, SecondaryOptions, SecondarySize, SteadyingOptions,
    auto_supports, auto_supports_among, auto_supports_checked, steadying_settings, wants_lift,
};
pub use bracing::{BraceDiagonals, BracePattern, BracingOptions, brace_supports};
pub use branch::{ParentingOptions, ParentingReport, assign_ids, auto_parent, support_on_support};
pub use budget::LoadBudget;
pub use build::{
    BuildCache, BuildOptions, BuiltSupport, CachedBuild, RaftBase, SupportAxis, SupportBuilder,
    build_support_mesh, plate_footprints, support_axis,
};
pub use edit::{
    BEND_LENGTH_MM, MIN_JOIN_GAP_MM, make_pillar, make_straight, make_vertical, move_base_join,
    move_tip_join, recalculate,
};
pub use fill::{
    AreaPattern, AreaRole, AreaStyles, AreaSupportOptions, AreaSupportResult, SupportGridOptions,
    area_supports, inline_supports, support_grid,
};
pub use grid::{GridOptions, GridReport, stand_on_grid};
pub use ground::GroundPrint;
pub use layers::{Island, IslandOptions, IslandPrecision, find_islands, find_islands_until};
pub use limits::{Bound, Limits, ShapeField, TIP_WIDTH_PER_LENGTH, widest_tip_shown};
pub use params::{BaseShape, MidShape, TipShape};
pub use place::{
    AXIS_STEP_MM, Contact, DEFAULT_MAX_LEAN_DEG, MAX_MINI_LENGTH_MM, MIN_MINI_LENGTH_MM,
    body_points, mini_support_at, passes_through, route_to_plate, support_fits,
};
pub use preset::{SupportPreset, support_at};
pub use quality::{Quality, QualityOptions, ShortIsland, TipLoad, Uncovered, Unheld, assess};
pub use raft::{RaftError, RaftInput, RaftShape, build_raft};
pub use relocate::nearest_base_with_room;
pub use route::{Route, RouteConfig, RouteRefusal, Routed, lean_limited, route_support};
pub use stack::{SAME_PLACE_MM, Stack, same_place, stacked_on};
pub use thin::{Shortfall, Thinning};
