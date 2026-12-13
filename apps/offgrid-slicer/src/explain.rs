//! Hover cards that show what a setting does: its name, one plain sentence
//! and, where words alone do not explain it, a small looping animation of
//! the setting on real geometry. The animation sweeps the one setting
//! between two values (easing, with a pause at each end) on a small piece of
//! a model and supports made by the real support builder, drawn by the
//! app's own 3-D renderer into a picture of its own.
//!
//! [`on_hover`] adds the card to any control; [`field`] makes a whole
//! [`theme::field`] row show it. The renderer comes from the 3-D view
//! ([`provide`], once per frame); without a GPU the card shows its words.
//!
//! Cheap by design: a picture is drawn only while a card is open, at most
//! 30 times a second and only when the frame shown changes (not during the
//! pauses); each setting's meshes are built once per step of its sweep and
//! kept.

use std::collections::HashMap;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

use eframe::egui;
use eframe::egui_wgpu;
use rs_hollow::InfillType;
use rs_mesh::{Bvh, Mat4, Mesh, Vec3};
use rs_scene::SupportSettings;
use rs_supports::{AutoSupportOptions, BuildOptions, GroundPrint, SupportPreset};

use crate::i18n::tr;
use crate::theme;
use crate::viewport::{Camera, DrawItem, FrameSettings, ViewEffects, Viewport};

/// The animation's size in points; its picture is twice that in pixels.
/// The card round it is about 300 wide.
pub const CARD_W: f32 = 288.0;
pub const CARD_H: f32 = 206.0;
/// Picture size in pixels (a multiple of 64 wide, so tests can read it).
const PICTURE: [u32; 2] = [576, 412];
/// Seconds at each end of a sweep, and moving between them.
const HOLD_S: f64 = 0.8;
const MOVE_S: f64 = 1.6;
/// Seconds each state of an on/off or a choice shows.
const STATE_S: f64 = 1.6;
/// Frames a second at most.
const FPS: f64 = 30.0;
/// Seconds a turning scene takes to turn there and back, and its steps.
const TURN_S: f64 = 7.0;
const TURN_STEPS: usize = 36;

/// A setting a card explains.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Topic {
    ContactDiameter,
    TipLength,
    ContactDepth,
    BreakPoint,
    FootBreakPoint,
    ShaftDiameter,
    BaseDiameter,
    AdaptiveBase,
    /// The Light / Medium / Heavy support types.
    SupportType,
    Spacing,
    OverhangAngle,
    SupportIslands,
    SnapToGrid,
    CloserUnderFlat,
    LayerHeight,
    ExposureTime,
    BottomExposure,
    BottomLayers,
    LiftDistance,
    LiftSpeed,
    // Supports and rafts.
    GridSpacing,
    RaftShape,
    RaftThickness,
    RaftFlare,
    RaftGrow,
    RaftWidth,
    RaftDepth,
    RaftSize,
    RaftPixelSpacing,
    RaftPixelSize,
    RaftWallWidth,
    RaftWallHeight,
    RaftBarWidth,
    SupportsOnRaft,
    // Resin and printer motion.
    LightIntensity,
    TransitionLayers,
    Lift2Distance,
    Lift2Speed,
    RetractSpeed,
    Retract2Distance,
    Retract2Speed,
    // Image quality.
    AntiAliasing,
    Blur,
    // Hollowing and drain holes.
    WallThickness,
    Infill,
    /// The infill types, each on its own toggle.
    InfillPillars,
    InfillLattice,
    InfillDense,
    StrutSpacing,
    InfillDensity,
    DrainHoleDiameter,
    // Placing models.
    ModelLift,
    ArrangeSpacing,
    // Bracing between supports.
    BracePreset,
    BracePattern,
    BraceBottom,
    BraceMiddle,
    BraceTop,
    BottomSteps,
    TopSteps,
    StepHeight,
    StartHeight,
    ThickestBrace,
    LongestReach,
    DiagonalNeighbours,
    /// A setting with words and no picture: nothing about it shows in 3-D.
    CutAcross,
    CutTilt,
    AddAlignmentPegs,
    PegShape,
    PegLength,
    TipChamfer,
    PegSize,
    PegsOnTheSecondPart,
    XyCompensation,
    GreyCompensation,
    RimGreyLevel,
    HdAntiAliasing,
    BlurOutwardOnly,
    GreyOffset,
    InsidePattern,
    InsideOutlineWall,
    InsideLight,
    InsideWallSpacing,
    InsideWallThickness,
    BraceTallSupports,
    BraceSupportsTallerThan,
    BranchShortSupportsOntoTallerOnes,
    BranchReach,
    BranchesPerSupport,
    BraceBranches,
    GrowBranchesIntoTrees,
    LeanSupportsAroundTheModel,
    LeanAtMost,
    OnlySupportsThatStandOnThePlate,
    DrainHoleSizes,
    PastTheWall,
    SquareHoles,
    HoleSquare,
    HoleWidth,
    HoleDepth,
    Position,
    Rotation,
    Scale,
    Uniform,
    Copies,
    TurnModelsToFitMore,
    PositionLift,
    KeepTriangles,
    Aggressiveness,
    IslandTipSpacing,
    SkipIslandsSmallerThan,
    SizeSupportsByLoad,
    MoreTipsUnderHeavyIslands,
    ExtraTipSpacing,
    SteadyingTipsOnSteepUndersides,
    SteadyingSpacing,
    NumberOfDrainHoles,
    PlugGap,
    OutlineRow,
    OutlineSpacing,
    SecondRow,
    SecondRowFurtherIn,
    FillTheInside,
    InsideSpacing,
    GapInsideTheOutline,
    WiderApartHigherUp,
    HeavierWhereItStarts,
    DrawnSpacing,
    MirrorSupports,
    Words(Words),
    /// A words-only card from a row's name and its hint (the print
    /// settings window's rows, whose hints were already plain sentences).
    Hint(&'static str, &'static str),
}

/// Where a card's setting lives, for tests that find its control.
#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Home {
    /// The Supports panel (Prepare), with a model and supports.
    Supports,
    /// The Raft section of the Supports panel.
    Raft,
    /// The resin and printer settings window.
    Settings,
    /// The Prepare panel's object sections.
    Prepare,
    /// The automatic supports' settings, some shown only with their switch
    /// on.
    Automatic,
}

/// How a card's animation moves its setting.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Sweep {
    /// From `lo` to `hi` and back in `steps` steps, shown in `unit`.
    Range {
        lo: f64,
        hi: f64,
        steps: usize,
        unit: Unit,
    },
    /// Off, then on.
    Toggle,
    /// The three support types in turn.
    Types,
    /// The raft shapes in turn.
    RaftShapes,
    /// These values in turn (anti-aliasing levels).
    Levels { values: &'static [f64], unit: Unit },
    /// The scene turning slowly to and fro in `steps` steps (the infill
    /// struts inside a cut-open block), named `name` (`None`: the strut
    /// spacing and density shown).
    Turn {
        steps: usize,
        name: Option<&'static str>,
    },
    /// These choices in turn, by name (English, for [`tr`]).
    Named(&'static [&'static str]),
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Unit {
    Mm,
    Degrees,
    Microns,
    Percent,
    Seconds,
    MmPerMin,
    /// A count of layers.
    Layers,
    /// Anti-aliasing: 1 is off, else "x2", "x4"…
    Times,
    Pixels,
    /// A plain count (steps).
    Count,
    /// An area, mm² (as the settings show it).
    SquareMm,
    /// A factor, "2.0×".
    Factor,
}

impl Topic {
    /// The print settings window's rows whose card has a picture: each
    /// one's title and sentence are its row's label and hint, so the row
    /// finds it by them.
    pub const WINDOW: [Self; 11] = [
        Self::XyCompensation,
        Self::GreyCompensation,
        Self::RimGreyLevel,
        Self::HdAntiAliasing,
        Self::BlurOutwardOnly,
        Self::GreyOffset,
        Self::InsidePattern,
        Self::InsideOutlineWall,
        Self::InsideLight,
        Self::InsideWallSpacing,
        Self::InsideWallThickness,
    ];

    #[cfg(test)]
    pub const ALL: [Self; 129] = [
        Self::ContactDiameter,
        Self::TipLength,
        Self::ContactDepth,
        Self::BreakPoint,
        Self::FootBreakPoint,
        Self::ShaftDiameter,
        Self::BaseDiameter,
        Self::AdaptiveBase,
        Self::SupportType,
        Self::Spacing,
        Self::OverhangAngle,
        Self::SupportIslands,
        Self::SnapToGrid,
        Self::CloserUnderFlat,
        Self::LayerHeight,
        Self::ExposureTime,
        Self::BottomExposure,
        Self::BottomLayers,
        Self::LiftDistance,
        Self::LiftSpeed,
        Self::GridSpacing,
        Self::RaftShape,
        Self::RaftThickness,
        Self::RaftFlare,
        Self::RaftGrow,
        Self::RaftWidth,
        Self::RaftDepth,
        Self::RaftSize,
        Self::RaftPixelSpacing,
        Self::RaftPixelSize,
        Self::RaftWallWidth,
        Self::RaftWallHeight,
        Self::RaftBarWidth,
        Self::SupportsOnRaft,
        Self::LightIntensity,
        Self::TransitionLayers,
        Self::Lift2Distance,
        Self::Lift2Speed,
        Self::RetractSpeed,
        Self::Retract2Distance,
        Self::Retract2Speed,
        Self::AntiAliasing,
        Self::Blur,
        Self::WallThickness,
        Self::Infill,
        Self::InfillPillars,
        Self::InfillLattice,
        Self::InfillDense,
        Self::StrutSpacing,
        Self::InfillDensity,
        Self::DrainHoleDiameter,
        Self::ModelLift,
        Self::ArrangeSpacing,
        Self::BracePreset,
        Self::BracePattern,
        Self::BraceBottom,
        Self::BraceMiddle,
        Self::BraceTop,
        Self::BottomSteps,
        Self::TopSteps,
        Self::StepHeight,
        Self::StartHeight,
        Self::ThickestBrace,
        Self::LongestReach,
        Self::DiagonalNeighbours,
        Self::CutAcross,
        Self::CutTilt,
        Self::AddAlignmentPegs,
        Self::PegShape,
        Self::PegLength,
        Self::TipChamfer,
        Self::PegSize,
        Self::PegsOnTheSecondPart,
        Self::XyCompensation,
        Self::GreyCompensation,
        Self::RimGreyLevel,
        Self::HdAntiAliasing,
        Self::BlurOutwardOnly,
        Self::GreyOffset,
        Self::InsidePattern,
        Self::InsideOutlineWall,
        Self::InsideLight,
        Self::InsideWallSpacing,
        Self::InsideWallThickness,
        Self::BraceTallSupports,
        Self::BraceSupportsTallerThan,
        Self::BranchShortSupportsOntoTallerOnes,
        Self::BranchReach,
        Self::BranchesPerSupport,
        Self::BraceBranches,
        Self::GrowBranchesIntoTrees,
        Self::LeanSupportsAroundTheModel,
        Self::LeanAtMost,
        Self::OnlySupportsThatStandOnThePlate,
        Self::DrainHoleSizes,
        Self::PastTheWall,
        Self::SquareHoles,
        Self::HoleSquare,
        Self::HoleWidth,
        Self::HoleDepth,
        Self::Position,
        Self::Rotation,
        Self::Scale,
        Self::Uniform,
        Self::Copies,
        Self::TurnModelsToFitMore,
        Self::PositionLift,
        Self::KeepTriangles,
        Self::Aggressiveness,
        Self::IslandTipSpacing,
        Self::SkipIslandsSmallerThan,
        Self::SizeSupportsByLoad,
        Self::MoreTipsUnderHeavyIslands,
        Self::ExtraTipSpacing,
        Self::SteadyingTipsOnSteepUndersides,
        Self::SteadyingSpacing,
        Self::NumberOfDrainHoles,
        Self::PlugGap,
        Self::OutlineRow,
        Self::OutlineSpacing,
        Self::SecondRow,
        Self::SecondRowFurtherIn,
        Self::FillTheInside,
        Self::InsideSpacing,
        Self::GapInsideTheOutline,
        Self::WiderApartHigherUp,
        Self::HeavierWhereItStarts,
        Self::DrawnSpacing,
        Self::MirrorSupports,
    ];

    /// Every card, the words-only ones too (tests).
    #[cfg(test)]
    pub fn every() -> Vec<Self> {
        let mut all = Self::ALL.to_vec();
        all.extend(Words::ALL.iter().map(|w| Self::Words(*w)));
        all
    }

    /// Where its control is (tests).
    #[cfg(test)]
    pub fn home(self) -> Home {
        match self {
            Self::LayerHeight
            | Self::ExposureTime
            | Self::BottomExposure
            | Self::BottomLayers
            | Self::LiftDistance
            | Self::LiftSpeed
            | Self::LightIntensity
            | Self::TransitionLayers
            | Self::Lift2Distance
            | Self::Lift2Speed
            | Self::RetractSpeed
            | Self::Retract2Distance
            | Self::Retract2Speed
            | Self::AntiAliasing
            | Self::Blur => Home::Settings,
            Self::RaftShape
            | Self::RaftThickness
            | Self::RaftFlare
            | Self::RaftGrow
            | Self::RaftWidth
            | Self::RaftDepth
            | Self::RaftSize
            | Self::RaftPixelSpacing
            | Self::RaftPixelSize
            | Self::RaftWallWidth
            | Self::RaftWallHeight
            | Self::RaftBarWidth
            | Self::SupportsOnRaft => Home::Raft,
            Self::WallThickness
            | Self::Infill
            | Self::InfillPillars
            | Self::InfillLattice
            | Self::InfillDense
            | Self::StrutSpacing
            | Self::InfillDensity
            | Self::DrainHoleDiameter
            | Self::ModelLift
            | Self::ArrangeSpacing
            | Self::CutAcross
            | Self::CutTilt
            | Self::AddAlignmentPegs
            | Self::PegShape
            | Self::PegLength
            | Self::TipChamfer
            | Self::PegSize
            | Self::PegsOnTheSecondPart
            | Self::Position
            | Self::Rotation
            | Self::Scale
            | Self::Uniform
            | Self::Copies
            | Self::TurnModelsToFitMore
            | Self::PositionLift
            | Self::KeepTriangles
            | Self::Aggressiveness
            | Self::NumberOfDrainHoles
            | Self::PlugGap => Home::Prepare,
            Self::XyCompensation
            | Self::GreyCompensation
            | Self::RimGreyLevel
            | Self::HdAntiAliasing
            | Self::BlurOutwardOnly
            | Self::GreyOffset
            | Self::InsidePattern
            | Self::InsideOutlineWall
            | Self::InsideLight
            | Self::InsideWallSpacing
            | Self::InsideWallThickness => Home::Settings,
            Self::BraceTallSupports
            | Self::BraceSupportsTallerThan
            | Self::BranchShortSupportsOntoTallerOnes
            | Self::BranchReach
            | Self::BranchesPerSupport
            | Self::BraceBranches
            | Self::GrowBranchesIntoTrees
            | Self::LeanSupportsAroundTheModel
            | Self::LeanAtMost
            | Self::OnlySupportsThatStandOnThePlate
            | Self::IslandTipSpacing
            | Self::SkipIslandsSmallerThan
            | Self::SizeSupportsByLoad
            | Self::MoreTipsUnderHeavyIslands
            | Self::ExtraTipSpacing
            | Self::SteadyingTipsOnSteepUndersides
            | Self::SteadyingSpacing
            | Self::OutlineRow
            | Self::OutlineSpacing
            | Self::SecondRow
            | Self::SecondRowFurtherIn
            | Self::FillTheInside
            | Self::InsideSpacing
            | Self::GapInsideTheOutline
            | Self::WiderApartHigherUp
            | Self::HeavierWhereItStarts
            | Self::DrawnSpacing
            | Self::MirrorSupports => Home::Automatic,
            Self::DrainHoleSizes
            | Self::PastTheWall
            | Self::SquareHoles
            | Self::HoleSquare
            | Self::HoleWidth
            | Self::HoleDepth => Home::Prepare,
            _ => Home::Supports,
        }
    }

    /// The card's heading: the setting's own label (English, for [`tr`]).
    pub fn title(self) -> &'static str {
        match self {
            Self::ContactDiameter => "Contact diameter",
            Self::TipLength => "Tip length",
            Self::ContactDepth => "Contact depth",
            Self::BreakPoint => "Break point",
            Self::FootBreakPoint => "Foot break point",
            Self::ShaftDiameter => "Shaft diameter",
            Self::BaseDiameter => "Base diameter",
            Self::AdaptiveBase => "Adaptive base",
            Self::SupportType => "Support type",
            Self::Spacing => "Spacing",
            Self::OverhangAngle => "Support overhangs flatter than",
            Self::SupportIslands => "Support islands",
            Self::SnapToGrid => "Snap automatic supports to the grid",
            Self::CloserUnderFlat => "Closer supports under large flat overhangs",
            Self::LayerHeight => "Layer height",
            Self::ExposureTime => "Exposure time",
            Self::BottomExposure => "Bottom exposure time",
            Self::BottomLayers => "Bottom layers",
            Self::LiftDistance => "Lift distance",
            Self::LiftSpeed => "Lift speed",
            Self::GridSpacing => "Plate grid spacing",
            Self::RaftShape => "Shape",
            Self::RaftThickness => "Thickness",
            Self::RaftFlare => "Edge flare",
            Self::RaftGrow => "Grow outline",
            Self::RaftWidth => "Width",
            Self::RaftDepth => "Depth",
            Self::RaftSize => "Size",
            Self::RaftPixelSpacing => "Pixel spacing",
            Self::RaftPixelSize => "Pixel size",
            Self::RaftWallWidth => "Wall width",
            Self::RaftWallHeight => "Wall height",
            Self::RaftBarWidth => "Bar width",
            Self::SupportsOnRaft => "Supports stand on the raft",
            Self::LightIntensity => "Light intensity",
            Self::TransitionLayers => "Transition layers",
            Self::Lift2Distance => "Lift 2 distance",
            Self::Lift2Speed => "Lift 2 speed",
            Self::RetractSpeed => "Retract speed",
            Self::Retract2Distance => "Retract 2 distance",
            Self::Retract2Speed => "Retract 2 speed",
            Self::AntiAliasing => "Anti-aliasing",
            Self::Blur => "Blur",
            Self::WallThickness => "Wall thickness",
            Self::Infill => "Infill (struts inside)",
            Self::StrutSpacing => "Strut spacing",
            Self::InfillDensity => "Density",
            Self::InfillPillars => "Pillars",
            Self::InfillLattice => "Lattice",
            Self::InfillDense => "Dense lattice",
            Self::DrainHoleDiameter => "Drain hole diameter",
            Self::ModelLift => "Lift",
            Self::ArrangeSpacing => "Spacing",
            Self::BracePreset => "Preset",
            Self::BracePattern => "Pattern",
            Self::BraceBottom => "Bottom",
            Self::BraceMiddle => "Middle",
            Self::BraceTop => "Top",
            Self::BottomSteps => "Bottom steps",
            Self::TopSteps => "Top steps",
            Self::StepHeight => "Step height",
            Self::StartHeight => "Start height",
            Self::ThickestBrace => "Thickest brace",
            Self::LongestReach => "Longest reach",
            Self::DiagonalNeighbours => "Diagonal neighbours",
            Self::CutAcross => "Cut across",
            Self::CutTilt => "Tilt",
            Self::AddAlignmentPegs => "Add alignment pegs",
            Self::PegShape => "Peg shape",
            Self::PegLength => "Peg length",
            Self::TipChamfer => "Tip chamfer",
            Self::PegSize => "Peg size",
            Self::PegsOnTheSecondPart => "Pegs on the second part",
            Self::XyCompensation => "XY compensation",
            Self::GreyCompensation => "Grey compensation",
            Self::RimGreyLevel => "Rim grey level",
            Self::HdAntiAliasing => "HD anti-aliasing",
            Self::BlurOutwardOnly => "Dilate",
            Self::GreyOffset => "Grey offset",
            Self::InsidePattern => "Inside",
            Self::InsideOutlineWall => "Wall",
            Self::InsideLight => "Inside light",
            Self::InsideWallSpacing => "Inside spacing",
            Self::InsideWallThickness => "Inside wall",
            Self::BraceTallSupports => "Brace tall supports",
            Self::BraceSupportsTallerThan => "Brace supports taller than",
            Self::BranchShortSupportsOntoTallerOnes => "Branch short supports onto taller ones",
            Self::BranchReach => "Branch reach",
            Self::BranchesPerSupport => "Branches per support",
            Self::BraceBranches => "Brace branches to a second support",
            Self::GrowBranchesIntoTrees => "Grow branches into trees",
            Self::LeanSupportsAroundTheModel => "Lean supports around the model",
            Self::LeanAtMost => "Lean at most",
            Self::OnlySupportsThatStandOnThePlate => "Only supports that stand on the plate",
            Self::DrainHoleSizes => "Drain holes",
            Self::PastTheWall => "Past the wall",
            Self::SquareHoles => "Square holes",
            Self::HoleSquare => "Square",
            Self::HoleWidth => "Width",
            Self::HoleDepth => "Depth",
            Self::Position => "Position",
            Self::Rotation => "Rotation",
            Self::Scale => "Scale",
            Self::Uniform => "Uniform",
            Self::Copies => "Number of copies",
            Self::TurnModelsToFitMore => "Turn models to fit more",
            Self::PositionLift => "Lift",
            Self::KeepTriangles => "Keep",
            Self::Aggressiveness => "Aggressiveness",
            Self::IslandTipSpacing => "Island tip spacing",
            Self::SkipIslandsSmallerThan => "Skip islands smaller than",
            Self::SizeSupportsByLoad => "Size supports by load",
            Self::MoreTipsUnderHeavyIslands => "More tips under heavy islands",
            Self::ExtraTipSpacing => "Extra tip spacing",
            Self::SteadyingTipsOnSteepUndersides => "Steadying tips on steep undersides",
            Self::SteadyingSpacing => "Steadying spacing",
            Self::NumberOfDrainHoles => "Number of drain holes",
            Self::PlugGap => "Plug gap",
            Self::OutlineRow => "Outline row",
            Self::OutlineSpacing => "Outline spacing",
            Self::SecondRow => "Second row",
            Self::SecondRowFurtherIn => "Second row further in",
            Self::FillTheInside => "Fill the inside",
            Self::InsideSpacing => "Inside spacing",
            Self::GapInsideTheOutline => "Gap inside the outline",
            Self::WiderApartHigherUp => "Wider apart higher up",
            Self::HeavierWhereItStarts => "Heavier where it starts",
            Self::DrawnSpacing => "Spacing of drawn supports",
            Self::MirrorSupports => "Mirror",
            Self::Words(w) => w.title(),
            Self::Hint(title, _) => title,
        }
    }

    /// What changes in the print and when to raise or lower it, in plain
    /// words (English, for [`tr`]). Values named come from the app's own
    /// presets.
    pub fn sentence(self) -> &'static str {
        match self {
            Self::ContactDiameter => {
                "How wide the tip is where it touches the model. Wider holds better but leaves a \
                 bigger mark. The support types use 0.3 mm (Light) to 1 mm (Heavy)."
            }
            Self::TipLength => {
                "How long the narrow tip is before the support gets thick. A longer tip keeps \
                 the thick part away from the model; a shorter one is stiffer."
            }
            Self::ContactDepth => {
                "How deep the tip sinks into the model. Deeper holds better but leaves a bigger \
                 mark. Raise it if the print comes off its supports."
            }
            Self::BreakPoint => {
                "Adds a small ball of this size where the tip touches the model, so the \
                 support snaps off there. 0 leaves it out."
            }
            Self::FootBreakPoint => {
                "The same ball for a support that stands on the model, where its foot touches \
                 the model. 0 leaves it out."
            }
            Self::ShaftDiameter => {
                "How thick the support is. Thicker supports are stiffer and carry heavy parts; \
                 thinner ones use less resin. The support types use 1 mm (Light) to 3 mm (Heavy)."
            }
            Self::BaseDiameter => {
                "How wide the disc is that the support stands on. Wider sticks to the build \
                 plate better: raise it if supports come off the plate. The support types use \
                 6 mm (Light) to 12 mm (Heavy)."
            }
            Self::AdaptiveBase => {
                "Trims a support's base where it would touch a model standing on the build \
                 plate, keeping it 1 mm away so the two do not fuse."
            }
            Self::SupportType => {
                "Ready-made support sizes. Light leaves the smallest marks on small, light \
                 parts; Heavy holds big, heavy parts; Medium is in between."
            }
            Self::Spacing => {
                "How far apart the tips stand under an overhang. Closer tips hold better but \
                 leave more marks. The support types use 4 mm (Light) to 2.5 mm (Heavy)."
            }
            Self::OverhangAngle => {
                "Surfaces that face down and are flatter than this angle get supports. Raise it \
                 to support steeper surfaces too; lower it for fewer supports."
            }
            Self::SupportIslands => {
                "An island is a part that starts in mid-air, such as a hanging point. Without a \
                 support of its own it has nothing to print onto and fails."
            }
            Self::SnapToGrid => {
                "Automatic supports that reach the build plate stand on the points of the plate \
                 grid, one to a point, so their bases line up in tidy rows."
            }
            Self::CloserUnderFlat => {
                "Large flat areas pull hardest when each layer peels off the film. This puts \
                 their tips closer together."
            }
            Self::LayerHeight => {
                "How thick each layer is. Thinner layers show finer detail and smoother curves \
                 but take longer to print."
            }
            Self::ExposureTime => {
                "How long the light cures each layer. Too short and layers come out weak or \
                 missing; too long and fine detail swells. Start from the resin maker's value."
            }
            Self::BottomExposure => {
                "How long the light cures the first layers, so the print sticks to the build \
                 plate. Raise it if prints come off the plate."
            }
            Self::BottomLayers => {
                "How many layers at the start get the bottom exposure time. A few are enough to \
                 hold the print on the plate."
            }
            Self::LiftDistance => {
                "How far the build plate rises after each layer to peel it off the film. Raise \
                 it if layers stay stuck to the film."
            }
            Self::LiftSpeed => {
                "How fast the build plate rises after each layer. Slower is gentler on the print \
                 and its supports; faster prints sooner."
            }
            Self::GridSpacing => {
                "How far apart the points of the plate grid are. Snapped automatic supports stand \
                 on them, and Add support grid puts one at each under a flat underside."
            }
            Self::RaftShape => {
                "The form of the raft. Outline with wall follows the model's footprint with a \
                 low wall round it; the others are plain shapes, pads or bars."
            }
            Self::RaftThickness => {
                "How thick the raft is. A thicker raft is stiffer and easier to get off the \
                 plate; a thinner one uses less resin and prints faster."
            }
            Self::RaftFlare => {
                "How far the raft's edge slopes out, in percent of its thickness. A gentler \
                 slope is easier to get a scraper under; 0 gives a straight edge."
            }
            Self::RaftGrow => {
                "How far the raft reaches round the model's footprint: 100 % follows the \
                 footprint itself, more reaches further out. Larger holds better on the plate."
            }
            Self::RaftWidth => {
                "How wide the raft is, in percent of the model's width. Raise it so the raft \
                 reaches past the outer supports."
            }
            Self::RaftDepth => {
                "How deep the raft is front to back, in percent of the model's depth. Raise it \
                 so the raft reaches past the outer supports."
            }
            Self::RaftSize => {
                "How large the raft is, in percent of the model's footprint. Larger holds \
                 better on the plate; smaller uses less resin."
            }
            Self::RaftPixelSpacing => {
                "How far apart the pads of a pixel raft are. Closer pads hold better; wider \
                 spacing uses less resin and lets resin drain between them."
            }
            Self::RaftPixelSize => {
                "How large each pad of a pixel raft is, in percent of the pad spacing. Larger \
                 pads join into one solid raft; smaller ones leave gaps between them."
            }
            Self::RaftWallWidth => {
                "How thick the low wall round the raft is. A thicker wall makes the raft \
                 stiffer, so it bends less while it is pried off."
            }
            Self::RaftWallHeight => {
                "How tall the low wall round the raft is. A taller wall makes the raft stiffer \
                 and gives a scraper an edge to push against."
            }
            Self::RaftBarWidth => {
                "How wide the bars of a grid or web raft are. Wider bars hold better; narrower \
                 ones use less resin."
            }
            Self::SupportsOnRaft => {
                "The raft takes the place of each support's own base pad, so the supports stand \
                 straight on the raft. Off, every support keeps its pad on top of the raft."
            }
            Self::LightIntensity => {
                "How strong the light is, in percent of full power. Less light cures each \
                 layer less, as a shorter exposure does."
            }
            Self::TransitionLayers => {
                "Layers after the bottom layers whose exposure steps down from the bottom \
                 exposure to the normal one, so the print does not change all at once."
            }
            Self::Lift2Distance => {
                "The second part of a two-stage lift: the build plate rises this much further, \
                 after the first, slow part has peeled the layer off the film."
            }
            Self::Lift2Speed => {
                "How fast the second part of a two-stage lift goes. Once the layer is off the \
                 film it can go faster without harm."
            }
            Self::RetractSpeed => {
                "How fast the build plate comes back down after each layer. Too fast pushes the \
                 resin and the film; slower is gentler."
            }
            Self::Retract2Distance => {
                "The last part of the way down in a two-stage retract, which goes at its own \
                 speed, usually slower, so the plate settles gently on the resin."
            }
            Self::Retract2Speed => {
                "How fast the last part of the way down goes in a two-stage retract. Slower \
                 lets the resin flow out from under the plate."
            }
            Self::AntiAliasing => {
                "Smooths the stair steps of sloped edges by lighting the edge pixels in grey, so \
                 they cure part of the way. A higher level gives smoother steps."
            }
            Self::Blur => {
                "Softens each layer's edges over this many pixels, smoothing small steps. Too \
                 much rounds off fine detail; 0 is off."
            }
            Self::WallThickness => {
                "How thick the wall of a hollowed model is. Thicker walls are stronger; thinner \
                 ones use less resin. Most prints are fine at 2 to 3 mm."
            }
            Self::StrutSpacing => {
                "How far apart the struts inside the hollow are. Closer struts brace the walls \
                 better, for a little more resin."
            }
            Self::InfillDensity => {
                "How much of the hollow the struts fill, which sets how thick each strut is. \
                 More is stronger, and heavier."
            }
            Self::Infill => {
                "Fills a hollowed model with thin struts that brace its walls, so large, thin \
                 walls do not cave in while printing. From the left, at the same spacing and \
                 density: pillars, lattice, dense lattice."
            }
            Self::InfillPillars => {
                "Upright columns only. Resin drains past them easily, but they brace \
                 the walls only up and down."
            }
            Self::InfillLattice => {
                "Beams up, across and front to back, crossing on a grid. Braces the \
                 walls in every direction."
            }
            Self::InfillDense => {
                "The lattice at half the spacing, twice the beams but each \
                 thinner, for the same resin. Braces large walls more evenly."
            }
            Self::DrainHoleDiameter => {
                "How wide each drain hole is. A hollow model needs holes so the liquid resin \
                 inside can drain out and be washed out; wider drains faster."
            }
            Self::ModelLift => {
                "How high the model stands above the build plate on its supports. Higher gives \
                 room for stronger supports and keeps the model clear of the raft."
            }
            Self::ArrangeSpacing => {
                "How far apart Arrange places the models on the plate. More room makes them \
                 easier to reach and to tell apart after printing."
            }
            Self::BracePreset => {
                "Ready-made bracing: Default, Strong (crossed braces from the plate up), Tall model and Small model. Pick one, then change any setting under it."
            }
            Self::BracePattern => {
                "How each step between two supports is braced. Single: one diagonal, turning each step. Crossed: an X, strongest, uses more resin. Mix: single low down, crossed at the top."
            }
            Self::BraceBottom => {
                "How the bottom steps are braced: one diagonal (single) or an X (crossed)."
            }
            Self::BraceMiddle => {
                "How the steps between the bottom and the top are braced: one diagonal (single) or an X (crossed)."
            }
            Self::BraceTop => {
                "How the top steps, just under the model, are braced: one diagonal (single) or an X (crossed). Crossed here stops the model swaying."
            }
            Self::BottomSteps => {
                "How many steps from the bottom up are braced in the bottom pattern."
            }
            Self::TopSteps => "How many steps under the model are braced in the top pattern.",
            Self::StepHeight => {
                "How high each brace climbs. Shorter steps give more braces: stiffer supports, more resin. Supports find their neighbours on a grid this size too."
            }
            Self::StartHeight => {
                "How high over the build plate the lowest brace starts. Raise it to keep the braces clear of the raft."
            }
            Self::ThickestBrace => {
                "How thick a brace may be, and never thicker than the supports' tips. Thicker is stiffer, but harder to break off."
            }
            Self::LongestReach => "Supports further apart than this are not braced together.",
            Self::DiagonalNeighbours => {
                "Also brace supports to their neighbours on the diagonal: on every other one, or on all. Stiffer against twisting; more resin."
            }
            Self::CutAcross => {
                "Which way the cut goes: across the X, Y or Z axis. Z cuts the model into a top and a bottom."
            }
            Self::CutTilt => "Tilts the cutting plane about the other two axes, for a slanted cut.",
            Self::AddAlignmentPegs => {
                "A peg on one part and a matching socket in the other, so the parts line up when glued"
            }
            Self::PegShape => "Round or square pegs. Square ones also stop the parts turning.",
            Self::PegLength => "How far the peg stands out of the cut face",
            Self::TipChamfer => "A bevel around the peg's tip so it finds its socket",
            Self::PegSize => "How thick the pegs are, across.",
            Self::PegsOnTheSecondPart => {
                "Put the pegs on the part above the plane and the sockets in the one below"
            }
            Self::XyCompensation => {
                "Grow (positive) or shrink (negative) every outline. The bottom value is the elephant-foot compensation; transition layers blend between the two"
            }
            Self::GreyCompensation => "Dim the trimmed rim instead of switching it off",
            Self::RimGreyLevel => "With grey compensation on: light level of the trimmed rim",
            Self::HdAntiAliasing => {
                "Grey from how much of each edge pixel the model covers, instead of ramps along stair steps"
            }
            Self::BlurOutwardOnly => {
                "Keep pixels the model fills fully lit: the blur only adds grey outside the edge, so thin parts do not get thinner"
            }
            Self::GreyOffset => {
                "Lowest light level of any lit pixel, so faint edge pixels still cure"
            }
            Self::InsidePattern => {
                "What the light does inside the model, away from every surface. The outside and a skin under the top and over the bottom always print solid."
            }
            Self::InsideOutlineWall => "Solid kept inside every outline",
            Self::InsideLight => "Light inside, as a share of full light",
            Self::InsideWallSpacing => "Distance between the inside walls (one repeat of a gyroid)",
            Self::InsideWallThickness => "Thickness of the inside walls",
            Self::BraceTallSupports => {
                "Supports from the plate taller than this get cross braces to their neighbours"
            }
            Self::BraceSupportsTallerThan => {
                "Supports from the plate taller than this get cross braces to their neighbours"
            }
            Self::BranchShortSupportsOntoTallerOnes => {
                "Fewer supports reach the plate; short ones stand on a neighbour's shaft"
            }
            Self::BranchReach => {
                "How far a short support may reach sideways to stand on a taller neighbour."
            }
            Self::BranchesPerSupport => {
                "How many short supports may branch off one taller support."
            }
            Self::BraceBranches => {
                "Each branch is also joined to a second neighbour, so it stands steadier."
            }
            Self::GrowBranchesIntoTrees => {
                "A support carrying branches may stand on a neighbour in turn, \
                     and each trunk thickens to carry what stands on it: fewer \
                     supports reach the plate, for a little more resin"
            }
            Self::LeanSupportsAroundTheModel => {
                "A support that would stand on the model leans past it to the plate \
                 instead, so the model's surface stays clean (automatic and painted-area \
                 supports)"
            }
            Self::LeanAtMost => "How far from upright a support may lean to get round the model.",
            Self::OnlySupportsThatStandOnThePlate => {
                "Leaves out any support that would start on the model, so none marks its \
             surface; with Lean supports around the model, more of them reach the plate"
            }
            Self::DrainHoleSizes => {
                "Ready-made drain hole sizes: Light, Medium and Heavy set the hole's diameter, small to large."
            }
            Self::PastTheWall => {
                "How far a drain hole reaches past the wall into the hollow, so that it surely opens into it."
            }
            Self::SquareHoles => "Drain holes are cut square instead of round.",
            Self::HoleSquare => "This drain hole is cut square instead of round.",
            Self::HoleWidth => "How wide this drain hole is.",
            Self::HoleDepth => "How deep this drain hole goes into the model.",
            Self::Position => {
                "Where the model stands on the build plate, measured from the plate's middle: X across, Y front to back."
            }
            Self::Rotation => {
                "How far the model is turned about each axis, in degrees: X and Y tip it over, Z turns it on the plate."
            }
            Self::Scale => {
                "How big the model is, as a share of its size in the file it came from: 100 % is that size."
            }
            Self::Uniform => {
                "On: the model grows or shrinks the same way in every direction, keeping its shape. Off: each axis scales on its own."
            }
            Self::Copies => {
                "How many copies of the selection Make copies adds. The plate is arranged after, so they all fit."
            }
            Self::TurnModelsToFitMore => {
                "Arranging may turn models on the plate so that more of them fit."
            }
            Self::PositionLift => {
                "How high the model's lowest point is over the build plate. Raise on supports, under Orientation, sets it for you."
            }
            Self::KeepTriangles => {
                "How many triangles the simplified model keeps. Fewer makes a smaller file, with less detail."
            }
            Self::Aggressiveness => {
                "Higher works faster; lower keeps the shape a little better. 7 suits most models."
            }
            Self::IslandTipSpacing => "How far apart the tips under one island are.",
            Self::SkipIslandsSmallerThan => {
                "Islands smaller than this get no support of their own."
            }
            Self::SizeSupportsByLoad => {
                "Heavier supports where they hold more: islands by their size, \
                 overhangs by how much model stands over them"
            }
            Self::MoreTipsUnderHeavyIslands => {
                "An island's own tip holds it as it starts; once the part growing from it \
                 weighs enough, more tips go under it"
            }
            Self::ExtraTipSpacing => "How far apart the extra tips under a heavy island are.",
            Self::SteadyingTipsOnSteepUndersides => {
                "A few ultra-light tips on undersides too steep to need support, \
                 so tall parts leaning out over them do not sway"
            }
            Self::SteadyingSpacing => "How far apart the steadying tips are.",
            Self::NumberOfDrainHoles => {
                "How many holes Add drain holes automatically puts in each hollow model."
            }
            Self::PlugGap => "Room around each plug in its hole, per side: more for a looser fit",
            Self::OutlineRow => "A row of supports along the edge of each painted area",
            Self::OutlineSpacing => "How far apart the supports along a painted area's edge are.",
            Self::SecondRow => "Another outline row further in",
            Self::SecondRowFurtherIn => {
                "How far inside the first outline row the second one stands."
            }
            Self::FillTheInside => "Supports also fill the painted area inside its outline.",
            Self::InsideSpacing => "How far apart the supports filling a painted area are.",
            Self::GapInsideTheOutline => {
                "Room kept free between the outline row and the supports filling the inside."
            }
            Self::WiderApartHigherUp => {
                "At the top of an area supports are this many times as far apart as at its bottom"
            }
            Self::HeavierWhereItStarts => {
                "Outline supports this far up from an area's lowest point get the Where it starts style"
            }
            Self::DrawnSpacing => "How far apart the supports are along a line you draw.",
            Self::MirrorSupports => {
                "Each support you add also gets a twin on the other side of the model's middle: left–right or front–back. Off adds one at a time."
            }
            Self::Words(w) => w.sentence(),
            Self::Hint(_, sentence) => sentence,
        }
    }

    /// The animation, if the setting needs one (`None`: words only).
    /// The names a card's animation shows in turn, if it shows names
    /// (tests: each is translated).
    #[cfg(test)]
    pub fn sweep_names(self) -> &'static [&'static str] {
        match self.sweep() {
            Some(Sweep::Named(names)) => names,
            _ => &[],
        }
    }

    fn sweep(self) -> Option<Sweep> {
        let range = |lo, hi, steps, unit| Sweep::Range {
            lo,
            hi,
            steps,
            unit,
        };
        // Where a sweep names a support type's value, it is that type's.
        let light = SupportPreset::Light.settings();
        let heavy = SupportPreset::Heavy.settings();
        let tip = |s: &SupportSettings| s.tip.clone().unwrap_or_default();
        let base = |s: &SupportSettings| s.base.clone().unwrap_or_default();
        let named = |names| Sweep::Named(names);
        Some(match self {
            Self::Words(_) | Self::Hint(..) => return None,
            Self::MirrorSupports => Sweep::Named(&["Off", "Left-right", "Front-back"]),
            Self::DrawnSpacing => range(1.0, 4.0, 3, Unit::Mm),
            Self::HeavierWhereItStarts => range(0.0, 60.0, 3, Unit::Percent),
            Self::WiderApartHigherUp => range(1.0, 2.5, 3, Unit::Factor),
            Self::GapInsideTheOutline => range(0.0, 4.0, 4, Unit::Mm),
            Self::InsideSpacing => range(1.5, 4.0, 5, Unit::Mm),
            Self::FillTheInside => Sweep::Toggle,
            Self::SecondRowFurtherIn => range(1.0, 3.0, 4, Unit::Mm),
            Self::SecondRow => Sweep::Toggle,
            Self::OutlineSpacing => range(1.5, 4.0, 5, Unit::Mm),
            Self::OutlineRow => Sweep::Toggle,
            Self::PlugGap => range(0.05, 0.45, 4, Unit::Mm),
            Self::NumberOfDrainHoles => range(1.0, 4.0, 3, Unit::Count),
            Self::SteadyingSpacing => range(4.0, 10.0, 3, Unit::Mm),
            Self::SteadyingTipsOnSteepUndersides => Sweep::Toggle,
            Self::ExtraTipSpacing => range(1.0, 3.0, 4, Unit::Mm),
            Self::MoreTipsUnderHeavyIslands => Sweep::Toggle,
            Self::SizeSupportsByLoad => Sweep::Toggle,
            Self::SkipIslandsSmallerThan => range(0.0, 3.0, 3, Unit::SquareMm),
            Self::IslandTipSpacing => range(1.0, 4.0, 3, Unit::Mm),
            Self::Aggressiveness => range(2.0, 10.0, 4, Unit::Count),
            Self::KeepTriangles => range(60.0, 1500.0, 5, Unit::Count),
            Self::PositionLift => range(3.0, 10.0, 7, Unit::Mm),
            Self::TurnModelsToFitMore => Sweep::Toggle,
            Self::Copies => range(1.0, 6.0, 5, Unit::Count),
            Self::Uniform => Sweep::Toggle,
            Self::Scale => range(50.0, 150.0, 4, Unit::Percent),
            Self::Rotation => range(0.0, 90.0, 6, Unit::Degrees),
            Self::Position => range(-20.0, 20.0, 4, Unit::Mm),
            Self::HoleDepth => range(2.5, 7.0, 5, Unit::Mm),
            Self::HoleWidth => range(1.5, 8.0, 5, Unit::Mm),
            Self::HoleSquare => Sweep::Toggle,
            Self::SquareHoles => Sweep::Toggle,
            Self::PastTheWall => range(0.5, 4.0, 5, Unit::Mm),
            Self::DrainHoleSizes => Sweep::Named(&["Light", "Medium", "Heavy"]),
            Self::OnlySupportsThatStandOnThePlate => Sweep::Toggle,
            Self::LeanAtMost => range(10.0, 45.0, 5, Unit::Degrees),
            Self::LeanSupportsAroundTheModel => Sweep::Toggle,
            Self::GrowBranchesIntoTrees => Sweep::Toggle,
            Self::BraceBranches => Sweep::Toggle,
            Self::BranchesPerSupport => range(1.0, 3.0, 2, Unit::Count),
            Self::BranchReach => range(2.0, 10.0, 4, Unit::Mm),
            Self::BranchShortSupportsOntoTallerOnes => Sweep::Toggle,
            Self::BraceSupportsTallerThan => range(6.0, 24.0, 3, Unit::Mm),
            Self::BraceTallSupports => Sweep::Toggle,
            Self::PegsOnTheSecondPart => Sweep::Toggle,
            Self::XyCompensation => range(-0.1, 0.1, 4, Unit::Mm),
            Self::GreyCompensation => Sweep::Toggle,
            Self::RimGreyLevel => range(0.0, 80.0, 4, Unit::Percent),
            Self::HdAntiAliasing => Sweep::Toggle,
            Self::BlurOutwardOnly => Sweep::Toggle,
            Self::GreyOffset => range(0.0, 60.0, 3, Unit::Percent),
            Self::InsidePattern => Sweep::Named(&[
                "Solid",
                "Dimmed",
                "Grid walls",
                "Diagonal walls",
                "Lattice",
                "Gyroid",
            ]),
            Self::InsideOutlineWall => range(500.0, 3000.0, 5, Unit::Microns),
            Self::InsideLight => range(10.0, 90.0, 4, Unit::Percent),
            Self::InsideWallSpacing => range(3000.0, 9000.0, 4, Unit::Microns),
            Self::InsideWallThickness => range(400.0, 1600.0, 4, Unit::Microns),
            Self::PegSize => range(2.0, 5.0, 3, Unit::Mm),
            Self::TipChamfer => range(0.0, 1.2, 4, Unit::Mm),
            Self::PegLength => range(1.0, 5.0, 4, Unit::Mm),
            Self::PegShape => Sweep::Named(&["Square", "Round"]),
            Self::AddAlignmentPegs => Sweep::Toggle,
            Self::CutTilt => range(0.0, 30.0, 6, Unit::Degrees),
            Self::CutAcross => Sweep::Named(&["X", "Y", "Z"]),
            Self::BracePreset => named(&["Default", "Strong", "Tall model", "Small model"]),
            Self::BracePattern => named(&["Mix", "Single", "Crossed"]),
            Self::BraceBottom | Self::BraceMiddle | Self::BraceTop => named(&["Single", "Crossed"]),
            Self::BottomSteps | Self::TopSteps => range(1.0, 3.0, 2, Unit::Count),
            Self::StepHeight => range(5.0, 10.0, 5, Unit::Mm),
            Self::StartHeight => range(0.0, 10.0, 10, Unit::Mm),
            Self::ThickestBrace => range(0.3, 1.5, 6, Unit::Mm),
            Self::LongestReach => range(4.0, 9.0, 5, Unit::Mm),
            Self::DiagonalNeighbours => named(&["None", "Every other", "All"]),
            Self::ContactDiameter => range(
                tip(&light).point_diameter,
                tip(&heavy).point_diameter,
                24,
                Unit::Mm,
            ),
            Self::TipLength => range(1.0, tip(&heavy).length, 24, Unit::Mm),
            Self::ContactDepth => range(0.05, 1.0, 24, Unit::Mm),
            Self::BreakPoint | Self::FootBreakPoint => range(0.0, 1.5, 24, Unit::Mm),
            Self::ShaftDiameter => range(tip(&light).diameter, tip(&heavy).diameter, 24, Unit::Mm),
            Self::BaseDiameter => range(base(&light).diameter, base(&heavy).diameter, 24, Unit::Mm),
            Self::AdaptiveBase
            | Self::SupportIslands
            | Self::SnapToGrid
            | Self::CloserUnderFlat => Sweep::Toggle,
            Self::SupportType => Sweep::Types,
            Self::Spacing => {
                let a = |p| AutoSupportOptions::for_preset(p).spacing_mm;
                range(a(SupportPreset::Heavy), 5.0, 5, Unit::Mm)
            }
            Self::OverhangAngle => range(20.0, 70.0, 5, Unit::Degrees),
            Self::LayerHeight => range(20.0, 100.0, 8, Unit::Microns),
            Self::ExposureTime => range(1.0, 5.0, 8, Unit::Seconds),
            Self::BottomExposure => range(10.0, 60.0, 5, Unit::Seconds),
            Self::BottomLayers => range(2.0, 10.0, 8, Unit::Layers),
            Self::LiftDistance | Self::Lift2Distance => range(2.0, 10.0, 8, Unit::Mm),
            Self::LiftSpeed | Self::RetractSpeed | Self::Retract2Speed => {
                range(30.0, 300.0, 9, Unit::MmPerMin)
            }
            Self::Lift2Speed => range(60.0, 600.0, 9, Unit::MmPerMin),
            Self::Retract2Distance => range(1.0, 5.0, 8, Unit::Mm),
            Self::LightIntensity => range(30.0, 100.0, 7, Unit::Percent),
            Self::TransitionLayers => range(0.0, 8.0, 8, Unit::Layers),
            Self::GridSpacing => range(2.0, 8.0, 6, Unit::Mm),
            Self::RaftShape => Sweep::RaftShapes,
            Self::RaftThickness => range(0.3, 3.0, 9, Unit::Mm),
            Self::RaftFlare => range(0.0, 200.0, 8, Unit::Percent),
            Self::RaftGrow => range(100.0, 300.0, 8, Unit::Percent),
            Self::RaftWidth | Self::RaftDepth => range(60.0, 200.0, 7, Unit::Percent),
            Self::RaftSize => range(80.0, 200.0, 6, Unit::Percent),
            Self::RaftPixelSpacing => range(0.6, 2.0, 7, Unit::Mm),
            Self::RaftPixelSize => range(20.0, 100.0, 5, Unit::Percent),
            Self::RaftWallWidth => range(0.3, 3.0, 9, Unit::Mm),
            Self::RaftWallHeight => range(0.0, 3.0, 6, Unit::Mm),
            Self::RaftBarWidth => range(0.5, 3.0, 5, Unit::Mm),
            Self::SupportsOnRaft => Sweep::Toggle,
            Self::StrutSpacing => range(3.0, 7.0, 4, Unit::Mm),
            Self::InfillDensity => range(10.0, 40.0, 3, Unit::Percent),
            Self::Infill => Sweep::Turn {
                steps: TURN_STEPS,
                name: None,
            },
            Self::InfillPillars | Self::InfillLattice | Self::InfillDense => Sweep::Turn {
                steps: TURN_STEPS,
                name: Some(self.title()),
            },
            Self::AntiAliasing => Sweep::Levels {
                values: &[1.0, 2.0, 4.0, 8.0],
                unit: Unit::Times,
            },
            Self::Blur => range(0.0, 4.0, 4, Unit::Pixels),
            Self::WallThickness => range(1.0, 4.0, 6, Unit::Mm),
            Self::DrainHoleDiameter => range(1.0, 6.0, 10, Unit::Mm),
            Self::ModelLift => range(3.0, 10.0, 7, Unit::Mm),
            Self::ArrangeSpacing => range(1.0, 10.0, 9, Unit::Mm),
        })
    }
}

impl Sweep {
    /// How many different frames the animation has.
    fn frames(self) -> usize {
        match self {
            Self::Range { steps, .. } => steps + 1,
            Self::Toggle => 2,
            Self::Types => SupportPreset::ALL.len(),
            Self::RaftShapes => rs_supports::RaftShape::ALL.len(),
            Self::Levels { values, .. } => values.len(),
            Self::Turn { steps, .. } => steps + 1,
            Self::Named(names) => names.len(),
        }
    }

    /// The frame to show `t` seconds after the card opened: the sweep's
    /// low end first, easing to the high end and back with a pause at each.
    fn frame_at(self, t: f64) -> usize {
        match self {
            Self::Range { steps, .. } => {
                let period = 2.0 * (HOLD_S + MOVE_S);
                let t = t.rem_euclid(period);
                let ease = |x: f64| {
                    let x = x.clamp(0.0, 1.0);
                    x * x * (3.0 - 2.0 * x)
                };
                let f = if t < HOLD_S {
                    0.0
                } else if t < HOLD_S + MOVE_S {
                    ease((t - HOLD_S) / MOVE_S)
                } else if t < 2.0 * HOLD_S + MOVE_S {
                    1.0
                } else {
                    1.0 - ease((t - 2.0 * HOLD_S - MOVE_S) / MOVE_S)
                };
                (f * steps as f64).round() as usize
            }
            Self::Toggle
            | Self::Types
            | Self::RaftShapes
            | Self::Levels { .. }
            | Self::Named(_) => (t / STATE_S) as usize % self.frames(),
            Self::Turn { steps, .. } => {
                // Smoothly to and fro, slowing at each end.
                let phase = (1.0 - (std::f64::consts::TAU * t / TURN_S).cos()) / 2.0;
                (phase * steps as f64).round() as usize
            }
        }
    }

    /// The setting's value at frame `k` (ranges only).
    fn value(self, k: usize) -> f64 {
        match self {
            Self::Range { lo, hi, steps, .. } => {
                lo + (hi - lo) * k.min(steps) as f64 / steps as f64
            }
            Self::Levels { values, .. } => values[k.min(values.len() - 1)],
            Self::Toggle | Self::Types | Self::RaftShapes | Self::Turn { .. } | Self::Named(_) => {
                k as f64
            }
        }
    }

    /// The value at frame `k` as the corner of the card shows it.
    fn label(self, k: usize) -> String {
        let v = self.value(k);
        match self {
            Self::Range { unit, .. } | Self::Levels { unit, .. } => match unit {
                Unit::Mm => crate::units::len(v, 2),
                Unit::Degrees => format!("{v:.0}\u{b0}"),
                Unit::Microns => format!("{v:.0} µm"),
                Unit::Percent => format!("{v:.0} %"),
                Unit::Seconds => format!("{v:.1} s"),
                Unit::MmPerMin => format!("{v:.0} mm/min"),
                Unit::Layers => crate::i18n::trf("{} layers", &[&format!("{v:.0}")]),
                Unit::Times if v <= 1.0 => tr("Off").to_string(),
                Unit::Times => format!("x{v:.0}"),
                Unit::Pixels => format!("{v:.0} px"),
                Unit::Count => format!("{v:.0}"),
                Unit::SquareMm => format!("{v:.1} mm²"),
                Unit::Factor => format!("{v:.1}×"),
            },
            Self::Named(names) => tr(names[k % names.len()]).to_string(),
            Self::Toggle => tr(if k == 0 { "Off" } else { "On" }).to_string(),
            Self::Types => tr(SupportPreset::ALL[k % 3].name()).to_string(),
            Self::RaftShapes => {
                let shapes = rs_supports::RaftShape::ALL;
                tr(shapes[k % shapes.len()].label()).to_string()
            }
            Self::Turn {
                name: Some(name), ..
            } => tr(name).to_string(),
            Self::Turn { name: None, .. } => {
                let f = rs_hollow::InfillSettings::default();
                format!(
                    "{} · {:.0} %",
                    crate::units::len(f.interval_mm, 0),
                    f.density * 100.0
                )
            }
        }
    }
}

// ===== Showing a card =========================================================

/// Show `topic`'s card when `response` is hovered (after the usual hover
/// delay), and give agents its sentence as the control's description.
///
/// The card opens round the control ([`Place`]), inside the room between
/// the title bar and the status bar, whether the control is on or dimmed.
/// It reacts to nothing, so the pointer passes through it, and it closes
/// once the pointer leaves the control.
pub fn on_hover(response: egui::Response, topic: Topic) -> egui::Response {
    on_hover_off(response, topic, None)
}

/// [`on_hover`] for a control that is off (dimmed) for the reason `off`
/// (English, "On only when Z lift and retract is on"), which the card and
/// the description add; `None` while it is on.
pub fn on_hover_off(response: egui::Response, topic: Topic, off: Option<&str>) -> egui::Response {
    describe_off(&response, topic, off);
    crate::ui_kit::audit::explained(&response);
    let ctx = response.ctx.clone();
    #[cfg(test)]
    note_explained(&ctx, topic, &response);
    let id = HoverCard::id(&ctx, response.id);
    let place = Place {
        anchor: response.rect,
        room: room(&ctx).shrink(ROOM_MARGIN),
    };
    let whole = ctx.data(|d| d.get_temp::<Whole>(id)).map(|w| w.0);
    let (align, picture) = place.choose(whole);
    // On or dimmed alike: a dimmed setting is still worth explaining.
    let shown = HoverCard::show(&response, align, |ui| card(ui, topic, picture, off));
    if let Some(shown) = shown {
        // The card's size with its whole picture, for its place next frame.
        let lost = shown
            .inner
            .map_or(0.0, |drawn| CARD_H + PICTURE_GAP - drawn);
        let whole = shown.response.rect.size() + egui::vec2(0.0, lost);
        ctx.data_mut(|d| d.insert_temp(id, Whole(whole)));
    }
    response
}

/// The room hover cards open in: the window between the title bar and the
/// status bar, right of the left sidebar where it stands beside the 3-D
/// view, as the app last laid it out ([`set_room`]).
fn room(ctx: &egui::Context) -> egui::Rect {
    ctx.data(|d| d.get_temp::<egui::Rect>(room_key()))
        .unwrap_or_else(|| ctx.content_rect())
}

/// Tell the cards their room (each frame, once the title bar, the status
/// bar and the left sidebar have taken theirs).
pub fn set_room(ctx: &egui::Context, room: egui::Rect) {
    ctx.data_mut(|d| d.insert_temp(room_key(), room));
}

fn room_key() -> egui::Id {
    egui::Id::unique("explain cards room")
}

/// A control given a card (tests): its topic, where it is laid out, the
/// part of it in sight, and whether it is in a window (not a side panel).
#[cfg(test)]
pub type ExplainedControl = (Topic, egui::Rect, egui::Rect, bool);

/// The controls given a card this frame (tests).
#[cfg(test)]
#[derive(Clone, Default)]
struct Explained {
    pass: u64,
    controls: Vec<ExplainedControl>,
}

#[cfg(test)]
fn explained_key() -> egui::Id {
    egui::Id::unique("explained controls")
}

#[cfg(test)]
fn note_explained(ctx: &egui::Context, topic: Topic, r: &egui::Response) {
    let pass = ctx.cumulative_pass_nr();
    let window = r.layer_id.order != egui::Order::Background;
    ctx.data_mut(|d| {
        let e = d.get_temp_mut_or_default::<Explained>(explained_key());
        if e.pass != pass {
            *e = Explained {
                pass,
                controls: Vec::new(),
            };
        }
        e.controls.push((topic, r.rect, r.interact_rect, window));
    });
}

/// The controls given a card in the last frame drawn (tests); the part in
/// sight is empty when a control is scrolled out of sight.
#[cfg(test)]
pub fn explained(ctx: &egui::Context) -> Vec<ExplainedControl> {
    // Only the last frame's: a frame with no card noted none.
    let last = ctx.cumulative_pass_nr().saturating_sub(1);
    ctx.data(|d| d.get_temp::<Explained>(explained_key()))
        .filter(|e| e.pass >= last)
        .map(|e| e.controls)
        .unwrap_or_default()
}

/// A card's size with its whole picture, as it was last shown.
#[derive(Clone, Copy)]
struct Whole(egui::Vec2);

/// The gap egui leaves between a hover card and its control.
const TIP_GAP: f32 = 4.0;

/// A card keeps this far from the title bar, the status bar and the
/// window's sides.
const ROOM_MARGIN: f32 = 8.0;

/// The space between a card's words and its picture.
const PICTURE_GAP: f32 = 4.0;

/// A picture shrunk lower than this is left out: the words say it all.
const LEAST_PICTURE_H: f32 = 72.0;

/// The places a card may open round its control, in order: below it,
/// above it, then beside it (a side panel's cards open over the 3-D view,
/// a window's beside the window).
const PLACES: [egui::RectAlign; 10] = [
    egui::RectAlign::BOTTOM_START,
    egui::RectAlign::BOTTOM_END,
    egui::RectAlign::TOP_START,
    egui::RectAlign::TOP_END,
    egui::RectAlign::LEFT_START,
    egui::RectAlign::LEFT_END,
    egui::RectAlign::LEFT,
    egui::RectAlign::RIGHT_START,
    egui::RectAlign::RIGHT_END,
    egui::RectAlign::RIGHT,
];

/// Where a card opens.
struct Place {
    /// The hovered control.
    anchor: egui::Rect,
    /// The room a card must stay inside.
    room: egui::Rect,
}

impl Place {
    /// Where the card opens round its control and how tall its picture
    /// is, given its size with the whole picture (`None` before it was
    /// first laid out): the first of [`PLACES`] where the whole card fits;
    /// with none, below or above, wherever there is more room, the picture
    /// as tall as fits there. Never over the control.
    fn choose(&self, whole: Option<egui::Vec2>) -> (egui::RectAlign, f32) {
        let Some(whole) = whole else {
            return (egui::RectAlign::BOTTOM_START, CARD_H);
        };
        let fits = |a: &egui::RectAlign, size| {
            self.room
                .contains_rect(a.align_rect(&self.anchor, size, TIP_GAP))
        };
        if let Some(a) = PLACES.iter().find(|a| fits(a, whole)) {
            return (*a, CARD_H);
        }
        let below = self.room.bottom() - self.anchor.bottom() - TIP_GAP;
        let above = self.anchor.top() - TIP_GAP - self.room.top();
        let tall = below.max(above);
        let picture = CARD_H - (whole.y - tall);
        let size = egui::vec2(whole.x, tall.min(whole.y));
        let ends = if below >= above {
            [egui::RectAlign::BOTTOM_START, egui::RectAlign::BOTTOM_END]
        } else {
            [egui::RectAlign::TOP_START, egui::RectAlign::TOP_END]
        };
        let align = ends.into_iter().find(|a| fits(a, size)).unwrap_or(ends[0]);
        (align, picture)
    }
}

/// Give agents and screen readers `topic`'s sentence as the description of
/// a control that shows its card through another one (a field beside its
/// label).
pub fn describe(response: &egui::Response, topic: Topic) {
    describe_off(response, topic, None);
}

/// [`describe`] with the reason a dimmed control is off.
fn describe_off(response: &egui::Response, topic: Topic, off: Option<&str>) {
    // A control a settings search left out has no node to describe (one
    // made here would be a nameless control).
    if response.rect == egui::Rect::NOTHING {
        return;
    }
    let mut text = format!("{} {}", tr(topic.title()), tr(topic.sentence()));
    if let Some(off) = off {
        text = format!("{text} {}.", tr(off));
    }
    response
        .ctx
        .accesskit_node_builder(response.id, |n| n.set_description(text));
}

/// Draw a row of controls with `topic`'s card over all of it: the card
/// opens anywhere on the row, and every setting control in it carries the
/// card's words for screen readers and agents.
pub fn row<R>(ui: &mut egui::Ui, topic: Topic, draw: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let words = format!("{} {}", tr(topic.title()), tr(topic.sentence()));
    let r = crate::ui_kit::audit::describing(words, || ui.scope(draw));
    if r.response.rect.is_positive() {
        on_hover(r.response, topic);
    }
    r.inner
}

/// [`row`] for one of the words-only cards.
pub fn words<R>(ui: &mut egui::Ui, w: Words, draw: impl FnOnce(&mut egui::Ui) -> R) -> R {
    row(ui, Topic::Words(w), draw)
}

/// A [`theme::field`] row whose card shows over the label or the value.
pub fn field(
    ui: &mut egui::Ui,
    topic: Topic,
    label: &str,
    control: impl egui::Widget,
) -> egui::Response {
    // Left out by a settings search: nothing drawn, not even a gap.
    if !crate::settings_search::shows(ui, label) {
        return theme::field(ui, None, label, control);
    }
    let row = ui.scope(|ui| theme::field(ui, None, label, control));
    describe(&row.inner, topic);
    on_hover(row.response, topic);
    row.inner
}

/// The card: heading, sentence, why the setting is off (`off`, while it
/// is dimmed) and the animation, its picture `picture` tall at most (left
/// out below [`LEAST_PICTURE_H`]). Gives back how much of the card's height
/// the picture took (with the gap over it), when the card has an
/// animation.
fn card(ui: &mut egui::Ui, topic: Topic, picture: f32, off: Option<&str>) -> Option<f32> {
    ui.set_width(CARD_W);
    ui.label(
        Text::body(tr(topic.title()))
            .font(egui::FontId::new(text::CARD_TITLE_SIZE, text::semibold())),
    );
    ui.label(Text::soft(tr(topic.sentence())).size(text::HELP_SIZE));
    if let Some(off) = off {
        ui.label(
            Text::ink(format!("{}.", tr(off)))
                .font(egui::FontId::new(text::HELP_SIZE, text::semibold())),
        );
    }
    topic.sweep()?;
    let shared = ui.ctx().data(|d| d.get_temp::<Shared>(key()))?;
    let tall = picture.min(CARD_H);
    if tall < LEAST_PICTURE_H {
        return Some(0.0);
    }
    let now = ui.input(|i| i.time);
    let pass = ui.ctx().cumulative_pass_nr();
    let shown = shared
        .0
        .lock()
        .ok()
        .and_then(|mut ex| ex.frame(topic, now, pass));
    let Some((texture, label)) = shown else {
        // Its scene may still be in the making: look again shortly.
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_secs_f64(0.1));
        return Some(0.0);
    };
    ui.add_space(PICTURE_GAP);
    let (row, _) = ui.allocate_exact_size(egui::vec2(CARD_W, tall), egui::Sense::hover());
    // A smaller picture keeps its shape, in the middle of the card.
    let rect = egui::Rect::from_center_size(row.center(), egui::vec2(CARD_W * tall / CARD_H, tall));
    let uv = egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0));
    // The picture in a frame with the inner corner, as anything inside a
    // card.
    let corner = radius::INNER;
    ui.painter().add(
        egui::epaint::RectShape::filled(rect, corner, egui::Color32::WHITE)
            .with_texture(texture, uv),
    );
    ui.painter().rect_stroke(
        rect,
        corner,
        egui::Stroke::new(1.0, color::hairline()),
        egui::StrokeKind::Inside,
    );
    // The value shown, in the top right corner, as a dark pill in the
    // values' type, the same over the picture in both looks.
    let (back_fill, edge, ink) = color::value_chip();
    let galley = ui.painter().layout_no_wrap(
        label,
        egui::FontId::new(text::LABEL_SIZE, text::value_family()),
        ink,
    );
    let at = rect.right_top() + egui::vec2(-14.0 - galley.size().x, 10.0);
    let back = egui::Rect::from_min_size(at, galley.size()).expand2(egui::vec2(8.0, 3.0));
    ui.painter()
        .rect_filled(back, back.height() / 2.0, back_fill);
    ui.painter().rect_stroke(
        back,
        back.height() / 2.0,
        egui::Stroke::new(1.0, edge),
        egui::StrokeKind::Inside,
    );
    ui.painter().galley(at, galley, ink);
    ui.ctx()
        .request_repaint_after(std::time::Duration::from_secs_f64(1.0 / FPS));
    Some(PICTURE_GAP + tall)
}

// ===== The renderer behind the cards ==========================================

/// Where the renderer is kept in the egui context.
fn key() -> egui::Id {
    egui::Id::unique("explain cards")
}

/// The cards' renderer, kept in the egui context.
#[derive(Clone)]
struct Shared(Arc<Mutex<Explainer>>);

/// Give the cards a renderer on the 3-D view's GPU (call once a frame;
/// only the first call does anything, and its view is made when the first
/// card with an animation opens).
pub fn provide(ctx: &egui::Context, view: Option<&Viewport>) {
    let Some(view) = view else { return };
    let id = key();
    if ctx.data(|d| d.get_temp::<Shared>(id).is_some()) {
        return;
    }
    let ex = Explainer::new(Some(view.render_state().clone()));
    ctx.data_mut(|d| d.insert_temp(id, Shared(Arc::new(Mutex::new(ex)))));
}

/// How many pictures the cards have drawn so far (for tests: nothing is
/// drawn while no card is open).
#[cfg(test)]
pub fn pictures_drawn(ctx: &egui::Context) -> u64 {
    ctx.data(|d| d.get_temp::<Shared>(key()))
        .and_then(|s| s.0.lock().ok().map(|e| e.drawn))
        .unwrap_or(0)
}

/// The picture the open card shows, RGBA rows of [`PICTURE`] (tests).
#[cfg(test)]
pub fn last_picture(ctx: &egui::Context) -> Option<Vec<[u8; 4]>> {
    let s = ctx.data(|d| d.get_temp::<Shared>(key()))?;
    let ex = s.0.lock().ok()?;
    Some(ex.view.as_ref()?.read_pixels())
}

/// The value label of the frame the open card shows (tests).
#[cfg(test)]
pub fn last_label(ctx: &egui::Context) -> Option<String> {
    let s = ctx.data(|d| d.get_temp::<Shared>(key()))?;
    let ex = s.0.lock().ok()?;
    let (topic, k, _) = ex.last?;
    Some(topic.sweep()?.label(k))
}

/// One frame of a topic's animation drawn on its own (tests: pictures of
/// every frame), `None` without a GPU or animation.
#[cfg(test)]
pub fn still(topic: Topic, frame: usize) -> Option<(Vec<[u8; 4]>, String)> {
    let sweep = topic.sweep()?;
    let mut ex = Explainer::new(None);
    ex.view = Some(crate::viewport::headless_viewport()?);
    let k = frame.min(sweep.frames() - 1);
    ex.draw(topic, k)?;
    Some((ex.view.as_ref()?.read_pixels(), sweep.label(k)))
}

/// The frames of a topic's animation (tests).
#[cfg(test)]
pub fn frames(topic: Topic) -> usize {
    topic.sweep().map_or(0, Sweep::frames)
}

#[cfg(test)]
pub const PICTURE_SIZE: [u32; 2] = PICTURE;

struct Explainer {
    render_state: Option<egui_wgpu::RenderState>,
    /// Made when the first card with an animation opens.
    view: Option<Viewport>,
    /// The view's picture, once drawn.
    texture: Option<egui::TextureId>,
    scenes: HashMap<(Topic, usize), Arc<Scene>>,
    /// The card open: its topic, when it opened and the last pass it
    /// showed in.
    open: Option<(Topic, f64, u64)>,
    /// What the picture shows: topic, frame, light look.
    last: Option<(Topic, usize, bool)>,
    /// When the picture was last drawn.
    drawn_at: f64,
    /// Pictures drawn so far.
    drawn: u64,
}

impl Explainer {
    fn new(render_state: Option<egui_wgpu::RenderState>) -> Self {
        Self {
            render_state,
            view: None,
            texture: None,
            scenes: HashMap::new(),
            open: None,
            last: None,
            drawn_at: f64::NEG_INFINITY,
            drawn: 0,
        }
    }

    /// The picture to show for `topic`'s card at `now`, and its value.
    fn frame(&mut self, topic: Topic, now: f64, pass: u64) -> Option<(egui::TextureId, String)> {
        let sweep = topic.sweep()?;
        // A scene still being made (on a thread of its own): words only
        // for now.
        if !ready(topic) {
            return None;
        }
        // A card shown again, or another one, starts from the beginning.
        let start = match self.open {
            Some((t, start, last)) if t == topic && pass <= last + 1 => start,
            _ => now,
        };
        self.open = Some((topic, start, pass));
        let k = sweep.frame_at(now - start);
        let want = (topic, k, color::light());
        let due = now - self.drawn_at >= 1.0 / FPS - 1e-6;
        if self.last != Some(want) && (due || self.last.is_none_or(|l| l.0 != topic)) {
            if self.view.is_none() {
                self.view = Some(Viewport::new(self.render_state.as_ref()?));
            }
            self.draw(topic, k)?;
            self.drawn_at = now;
        }
        let shown = self.last?;
        Some((self.texture?, sweep.label(shown.1)))
    }

    /// Draw frame `k` of `topic` into the picture.
    fn draw(&mut self, topic: Topic, k: usize) -> Option<()> {
        let scene = self
            .scenes
            .entry((topic, k))
            .or_insert_with(|| Arc::new(scene(topic, k)))
            .clone();
        let view = self.view.as_mut()?;
        view.camera = scene.camera;
        let items: Vec<DrawItem> = scene
            .parts
            .iter()
            .map(|(mesh, look)| DrawItem {
                mesh: mesh.clone(),
                transform: Mat4::IDENTITY,
                color: look.color(),
                unlit: false,
                ignore_clip: true,
                lines: false,
                tint_overhangs: *look == Look::Model,
                casts_shadow: false,
                marks_outside: false,
            })
            .collect();
        let fs = FrameSettings {
            clip_at: f64::INFINITY,
            clip_from: f64::NEG_INFINITY,
            clip_axis: 2,
            clip_invert: false,
            outside: None,
            other_plates: Vec::new(),
            overhang_tint: scene.overhangs.is_some(),
            overhang_deg: scene.overhangs.unwrap_or(45.0),
            plate: [PLATE_MM, PLATE_MM, 0.0],
            background: color::view_bg(),
            overhang_color: color::OVERHANG,
            plate_color: color::plate(),
            grid_color: color::plate_grid(),
            effects: ViewEffects {
                shadows: false,
                ambient_occlusion: true,
                vignette: false,
                shadow_color: color::plate_shadow(),
            },
        };
        self.texture = Some(view.render(PICTURE, &items, &fs));
        self.last = Some((topic, k, color::light()));
        self.drawn += 1;
        Some(())
    }
}

// ===== The scenes ==============================================================

/// The plate drawn under the scenes, mm square.
const PLATE_MM: f64 = 60.0;

/// How a part of a scene is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Look {
    Model,
    /// The model see-through (as in skeleton view), so what goes into it
    /// shows.
    Glass,
    Support,
    /// The part the card is about (a raft, the bottom layers).
    Mark,
    /// Between [`Look::Mark`] (0) and [`Look::Model`] (255).
    Blend(u8),
    /// The vat's clear film.
    Film,
    /// The printer's build plate.
    Metal,
    /// Inside a hole.
    Hole,
}

impl Look {
    fn color(self) -> [f32; 4] {
        match self {
            Self::Mark => color::EXPLAIN_MARK,
            Self::Blend(t) => {
                let (a, b, t) = (
                    color::EXPLAIN_MARK,
                    color::explain_model(),
                    t as f32 / 255.0,
                );
                [0, 1, 2, 3].map(|i| a[i] + (b[i] - a[i]) * t)
            }
            Self::Film => color::EXPLAIN_FILM,
            Self::Metal => color::explain_metal(),
            Self::Hole => color::EXPLAIN_HOLE,
            Self::Model => color::explain_model(),
            Self::Glass => {
                let [r, g, b, _] = color::explain_model();
                // Stronger than the skeleton view's, so the model still reads as
                // a solid in the small picture while the tip shows through.
                [r, g, b, 0.5]
            }
            Self::Support => color::support(),
        }
    }
}

/// One frame's geometry and camera.
struct Scene {
    parts: Vec<(Arc<Mesh>, Look)>,
    camera: Camera,
    /// Down-facing faces flatter than this many degrees are tinted.
    overhangs: Option<f64>,
}

/// A camera on `target` from `distance` mm, `yaw`/`pitch` in degrees.
fn look(target: Vec3, distance: f64, yaw: f64, pitch: f64) -> Camera {
    Camera {
        target,
        yaw,
        pitch,
        distance,
        fov_deg: 30.0,
        ortho: false,
        upside_down: false,
    }
}

/// The ball the support scenes hold up: Ø12 mm, its lowest point 8 mm up.
const BALL_R: f64 = 6.0;
const BALL_Z: f64 = 14.0;

fn ball() -> Mesh {
    let mut m = rs_mesh::shapes::sphere(BALL_R, 96);
    m.transform(&Mat4::translation(Vec3::new(0.0, 0.0, BALL_Z - BALL_R)));
    m
}

/// Where the support scenes' tip touches the ball: 35° round from its
/// lowest point, toward +X, and the surface's normal there.
fn ball_tip() -> (Vec3, Vec3) {
    let a = 35f64.to_radians();
    let n = Vec3::new(a.sin(), 0.0, -a.cos());
    (Vec3::new(0.0, 0.0, BALL_Z) + n * BALL_R, n)
}

fn arr(v: Vec3) -> [f64; 3] {
    [v.x, v.y, v.z]
}

/// A support on `model` at `tip` (normal `n`) dropped straight down from
/// its tip (a click may route one around the model; the pictures keep it
/// simple), built by the support builder, and where its base stands.
fn support(
    model: &Mesh,
    tip: Vec3,
    n: Vec3,
    settings: SupportSettings,
    options: &BuildOptions,
) -> (Mesh, Vec3) {
    let bvh = Bvh::build(model);
    let s = rs_supports::support_at(arr(tip), arr(n), None, settings, model, &bvh);
    let [x, y, z] = s.base;
    (
        rs_supports::build_support_mesh(&s, options),
        Vec3::new(x, y, z),
    )
}

/// Supports for `model` from automatic supports with `opts`, built with
/// `options`, as one mesh, and where those standing on the plate stand.
fn auto_supports(
    model: &Mesh,
    opts: &AutoSupportOptions,
    options: &BuildOptions,
) -> (Mesh, Vec<(Vec3, f64)>) {
    let bvh = Bvh::build(model);
    let cancel = AtomicBool::new(false);
    let mut out = Mesh::default();
    let mut feet = Vec::new();
    if let Ok(r) = rs_supports::auto_supports(model, &bvh, None, opts, &|_| {}, &cancel) {
        let all = rs_supports::SupportBuilder::new(&r.supports, options);
        for k in 0..r.supports.len() {
            out.append(&all.support_mesh(k));
        }
        feet = all.plate_footprints();
    }
    (out, feet)
}

/// Supports for `model` from automatic supports with `opts`, as one mesh.
fn auto(model: &Mesh, opts: &AutoSupportOptions) -> Mesh {
    auto_supports(model, opts, &BuildOptions::default()).0
}

fn slab(min: [f64; 3], max: [f64; 3]) -> Mesh {
    rs_mesh::cuboid(
        Vec3::new(min[0], min[1], min[2]),
        Vec3::new(max[0], max[1], max[2]),
    )
}

/// Frame `k` of `topic`'s animation.
fn scene(topic: Topic, k: usize) -> Scene {
    let Some(sweep) = topic.sweep() else {
        return Scene {
            parts: Vec::new(),
            camera: Camera::default(),
            overhangs: None,
        };
    };
    let v = sweep.value(k);
    let on = k > 0;
    let mut settings = SupportPreset::Medium.settings();
    let model = ball();
    let (tip, n) = ball_tip();
    let opts = BuildOptions::default();
    // A support on the ball with `settings`, the ball solid or see-through.
    let on_ball = |settings: SupportSettings, glass: bool, camera: Camera| {
        let (s, _) = support(&model, tip, n, settings, &opts);
        Scene {
            parts: vec![
                (
                    Arc::new(model.clone()),
                    if glass { Look::Glass } else { Look::Model },
                ),
                (Arc::new(s), Look::Support),
            ],
            camera,
            overhangs: None,
        }
    };
    // Side views look along the cut, at the support's axis.
    let side =
        |along: f64, distance: f64, pitch: f64| look(tip + n * along, distance, 180.0, pitch);
    match topic {
        Topic::ContactDiameter => {
            if let Some(t) = settings.tip.as_mut() {
                t.point_diameter = v;
            }
            on_ball(settings, false, side(0.5, 6.0, -15.0))
        }
        Topic::TipLength => {
            if let Some(t) = settings.tip.as_mut() {
                t.length = v;
            }
            on_ball(settings, false, side(2.2, 17.0, -6.0))
        }
        Topic::ContactDepth => {
            if let Some(t) = settings.tip.as_mut() {
                t.penetration = v;
            }
            on_ball(settings, true, side(0.3, 7.0, -4.0))
        }
        Topic::BreakPoint => {
            if let Some(t) = settings.tip.as_mut() {
                t.break_point = v;
            }
            on_ball(settings, true, side(0.4, 7.0, -4.0))
        }
        Topic::FootBreakPoint => {
            // The ball over a step of the model: the support stands on it.
            if let Some(t) = settings.base_tip.as_mut() {
                t.break_point = v;
            }
            let mut m = model.clone();
            m.append(&slab([-8.0, -6.0, 0.0], [10.0, 6.0, 3.0]));
            let (s, foot) = support(&m, tip, n, settings, &opts);
            Scene {
                parts: vec![(Arc::new(m), Look::Glass), (Arc::new(s), Look::Support)],
                camera: look(foot + Vec3::new(0.0, 0.0, 0.5), 7.0, 180.0, 6.0),
                overhangs: None,
            }
        }
        Topic::ShaftDiameter => {
            if let Some(t) = settings.tip.as_mut() {
                t.diameter = v;
            }
            if let Some(t) = settings.base_tip.as_mut() {
                t.diameter = v;
            }
            if let Some(b) = settings.base.as_mut() {
                b.join_diameter = v;
            }
            on_ball(
                settings,
                false,
                look(Vec3::new(4.0, 0.0, 7.0), 34.0, 165.0, 8.0),
            )
        }
        Topic::BaseDiameter => {
            if let Some(b) = settings.base.as_mut() {
                b.diameter = v;
            }
            let base = Vec3::new(tip.x + n.x * 3.0, 0.0, 0.0);
            on_ball(
                settings,
                false,
                look(base + Vec3::new(0.0, 0.0, 2.0), 30.0, 160.0, 32.0),
            )
        }
        Topic::AdaptiveBase => {
            // A model standing on the plate with a ledge out over the
            // support, whose Ø9 base would reach into it.
            let mut m = slab([2.5, -5.0, 0.0], [12.0, 5.0, 12.0]);
            m.append(&slab([-5.0, -5.0, 10.0], [2.5, 5.0, 12.0]));
            settings.adaptive_base = on;
            let options = BuildOptions {
                ground: Some(Arc::new(GroundPrint::new(&m))),
                ..BuildOptions::default()
            };
            let (s, _) = support(&m, Vec3::new(0.0, 0.0, 10.0), -Vec3::Z, settings, &options);
            Scene {
                parts: vec![(Arc::new(m), Look::Glass), (Arc::new(s), Look::Support)],
                camera: look(Vec3::new(1.0, 0.0, 1.5), 26.0, 200.0, 60.0),
                overhangs: None,
            }
        }
        Topic::SupportType => on_ball(
            SupportPreset::ALL[k % 3].settings(),
            false,
            look(Vec3::new(4.0, 0.0, 7.0), 34.0, 165.0, 8.0),
        ),
        Topic::Spacing | Topic::CloserUnderFlat => {
            // A flat underside.
            let m = slab([-10.0, -7.0, 7.0], [10.0, 7.0, 9.0]);
            let mut o = AutoSupportOptions::for_preset(SupportPreset::Medium);
            if topic == Topic::Spacing {
                o.spacing_mm = v;
                o.flat_share = None;
            } else if on {
                o.flat_share = Some(REINFORCE_SHARE);
            }
            Scene {
                parts: vec![
                    (Arc::new(auto(&m, &o)), Look::Support),
                    (Arc::new(m), Look::Model),
                ],
                camera: look(Vec3::new(0.0, 0.0, 4.0), 44.0, 165.0, 14.0),
                overhangs: None,
            }
        }
        Topic::OverhangAngle => {
            let mut o = AutoSupportOptions::for_preset(SupportPreset::Medium);
            o.overhang_angle_deg = v;
            Scene {
                parts: vec![
                    (Arc::new(auto(&model, &o)), Look::Support),
                    (Arc::new(model.clone()), Look::Model),
                ],
                camera: look(Vec3::new(0.0, 0.0, 9.0), 40.0, 165.0, 4.0),
                overhangs: Some(v),
            }
        }
        Topic::SupportIslands => {
            // A slab with a steep point hanging from it: the point starts
            // in mid-air, its sides are too steep to count as overhangs.
            let mut m = slab([-9.0, -6.0, 13.0], [9.0, 6.0, 15.0]);
            let mut cone = rs_mesh::shapes::frustum(2.0, 0.0, 8.0, 48, 0.0);
            cone.mirror(Vec3::new(0.0, 0.0, 0.0), Vec3::Z);
            cone.transform(&Mat4::translation(Vec3::new(0.0, 0.0, 13.0)));
            m.append(&cone);
            let mut o = AutoSupportOptions::for_preset(SupportPreset::Medium);
            o.support_islands = on;
            o.support_overhangs = false;
            Scene {
                parts: vec![
                    (Arc::new(auto(&m, &o)), Look::Support),
                    (Arc::new(m), Look::Model),
                ],
                camera: look(Vec3::new(0.0, 0.0, 7.0), 40.0, 165.0, 10.0),
                overhangs: None,
            }
        }
        Topic::SnapToGrid => {
            let mut o = AutoSupportOptions::for_preset(SupportPreset::Medium);
            o.grid_mm = on.then_some(GRID_MM);
            Scene {
                parts: vec![
                    (Arc::new(auto(&model, &o)), Look::Support),
                    (Arc::new(model.clone()), Look::Model),
                ],
                camera: look(Vec3::new(0.0, 0.0, 3.0), 42.0, 165.0, 65.0),
                overhangs: None,
            }
        }
        Topic::LayerHeight => {
            // The edge of a Ø4 mm ball, where the steps show.
            let c = Vec3::new(0.0, 0.0, 10.0);
            let m = layered_ball(2.0, c, v / 1000.0);
            let a = 45f64.to_radians();
            Scene {
                parts: vec![(Arc::new(m), Look::Model)],
                camera: look(
                    c + Vec3::new(2.0 * a.cos(), 0.0, 2.0 * a.sin()),
                    3.5,
                    180.0,
                    0.0,
                ),
                overhangs: None,
            }
        }
        Topic::GridSpacing => {
            let mut o = AutoSupportOptions::for_preset(SupportPreset::Medium);
            o.grid_mm = Some(v);
            Scene {
                parts: vec![
                    (Arc::new(auto(&model, &o)), Look::Support),
                    (Arc::new(model.clone()), Look::Model),
                ],
                camera: look(Vec3::new(0.0, 0.0, 3.0), 42.0, 165.0, 65.0),
                overhangs: None,
            }
        }
        Topic::Infill => infill::trio(k, sweep.frames() - 1),
        Topic::InfillPillars => infill::one(InfillType::Pillars, k, sweep.frames() - 1),
        Topic::InfillLattice => infill::one(InfillType::Lattice, k, sweep.frames() - 1),
        Topic::InfillDense => infill::one(InfillType::Lattice2x, k, sweep.frames() - 1),
        Topic::StrutSpacing => infill::swept(v, rs_hollow::DEFAULT_INFILL_DENSITY),
        Topic::InfillDensity => infill::swept(rs_hollow::DEFAULT_INFILL_INTERVAL_MM, v / 100.0),
        Topic::BracePreset => bracing::scene(&bracing::options(bracing::Part::Preset, k, v)),
        Topic::BracePattern => bracing::scene(&bracing::options(bracing::Part::Pattern, k, v)),
        Topic::BraceBottom => bracing::scene(&bracing::options(bracing::Part::Bottom, k, v)),
        Topic::BraceMiddle => bracing::scene(&bracing::options(bracing::Part::Middle, k, v)),
        Topic::BraceTop => bracing::scene(&bracing::options(bracing::Part::Top, k, v)),
        Topic::BottomSteps => bracing::scene(&bracing::options(bracing::Part::BottomSteps, k, v)),
        Topic::TopSteps => bracing::scene(&bracing::options(bracing::Part::TopSteps, k, v)),
        Topic::StepHeight => bracing::scene(&bracing::options(bracing::Part::StepHeight, k, v)),
        Topic::StartHeight => bracing::scene(&bracing::options(bracing::Part::StartHeight, k, v)),
        Topic::ThickestBrace => bracing::scene(&bracing::options(bracing::Part::Thickest, k, v)),
        Topic::LongestReach => bracing::scene(&bracing::options(bracing::Part::Reach, k, v)),
        Topic::DiagonalNeighbours => {
            bracing::scene(&bracing::options(bracing::Part::Diagonals, k, v))
        }
        Topic::CutAcross => cut::scene(&cut::settings(cut::Part::Across, k, v)),
        Topic::CutTilt => cut::scene(&cut::settings(cut::Part::Tilt, k, v)),
        Topic::AddAlignmentPegs => cut::scene(&cut::settings(cut::Part::Pegs, k, v)),
        Topic::PegShape => cut::scene(&cut::settings(cut::Part::Shape, k, v)),
        Topic::PegLength => cut::scene(&cut::settings(cut::Part::Length, k, v)),
        Topic::TipChamfer => cut::scene(&cut::settings(cut::Part::Chamfer, k, v)),
        Topic::PegSize => cut::scene(&cut::settings(cut::Part::Size, k, v)),
        Topic::PegsOnTheSecondPart => cut::scene(&cut::settings(cut::Part::Swapped, k, v)),
        Topic::XyCompensation => raster::scene(raster::Part::XyCompensation, k, v),
        Topic::GreyCompensation => raster::scene(raster::Part::GreyCompensation, k, v),
        Topic::RimGreyLevel => raster::scene(raster::Part::RimGrey, k, v),
        Topic::HdAntiAliasing => raster::scene(raster::Part::Hd, k, v),
        Topic::BlurOutwardOnly => raster::scene(raster::Part::Dilate, k, v),
        Topic::GreyOffset => raster::scene(raster::Part::GreyOffset, k, v),
        Topic::InsidePattern => raster::scene(raster::Part::Inside, k, v),
        Topic::InsideOutlineWall => raster::scene(raster::Part::InsideOutline, k, v),
        Topic::InsideLight => raster::scene(raster::Part::InsideLight, k, v),
        Topic::InsideWallSpacing => raster::scene(raster::Part::InsideSpacing, k, v),
        Topic::InsideWallThickness => raster::scene(raster::Part::InsideWall, k, v),
        Topic::BraceTallSupports => auto::scene(auto::Part::Brace, k, v),
        Topic::BraceSupportsTallerThan => auto::scene(auto::Part::BraceAbove, k, v),
        Topic::BranchShortSupportsOntoTallerOnes => auto::scene(auto::Part::Branch, k, v),
        Topic::BranchReach => auto::scene(auto::Part::BranchReach, k, v),
        Topic::BranchesPerSupport => auto::scene(auto::Part::BranchesPer, k, v),
        Topic::BraceBranches => auto::scene(auto::Part::BranchSecond, k, v),
        Topic::GrowBranchesIntoTrees => auto::scene(auto::Part::Trees, k, v),
        Topic::LeanSupportsAroundTheModel => auto::scene(auto::Part::Lean, k, v),
        Topic::LeanAtMost => auto::scene(auto::Part::LeanAtMost, k, v),
        Topic::OnlySupportsThatStandOnThePlate => auto::scene(auto::Part::PlateOnly, k, v),
        Topic::DrainHoleSizes => more::drain_hole(
            [
                rs_hollow::HOLE_DIAMETER_LIGHT_MM,
                rs_hollow::HOLE_DIAMETER_MEDIUM_MM,
                rs_hollow::HOLE_DIAMETER_HEAVY_MM,
            ][k % 3],
            2.0,
            32,
        ),
        Topic::PastTheWall => more::drain_hole(4.0, v, 32),
        Topic::SquareHoles => more::drain_hole(4.0, 2.0, if k > 0 { 4 } else { 32 }),
        Topic::HoleSquare => more::drain_hole(4.0, 2.0, if k > 0 { 4 } else { 32 }),
        Topic::HoleWidth => more::drain_hole(v, 2.0, 32),
        Topic::HoleDepth => more::drain_hole(4.0, v - 2.0, 32),
        Topic::Position => object::position(v),
        Topic::Rotation => object::rotation(v),
        Topic::Scale => object::scaled([v / 100.0; 3]),
        Topic::Uniform => object::scaled(if k > 0 { [1.5; 3] } else { [1.5, 1.0, 1.0] }),
        Topic::Copies => object::packed(v as usize, 3.0, true).0,
        Topic::TurnModelsToFitMore => object::turned(k > 0).0,
        Topic::PositionLift => more::lifted(v),
        Topic::KeepTriangles => object::simplified(v as usize, 7.0),
        Topic::Aggressiveness => object::simplified(300, v),
        Topic::IslandTipSpacing => auto::scene(auto::Part::IslandSpacing, k, v),
        Topic::SkipIslandsSmallerThan => auto::scene(auto::Part::SkipSmall, k, v),
        Topic::SizeSupportsByLoad => auto::scene(auto::Part::ByLoad, k, v),
        Topic::MoreTipsUnderHeavyIslands => auto::scene(auto::Part::MoreTips, k, v),
        Topic::ExtraTipSpacing => auto::scene(auto::Part::ExtraSpacing, k, v),
        Topic::SteadyingTipsOnSteepUndersides => auto::scene(auto::Part::Steadying, k, v),
        Topic::SteadyingSpacing => auto::scene(auto::Part::SteadySpacing, k, v),
        Topic::NumberOfDrainHoles => more::planned_holes(v as u32),
        Topic::PlugGap => more::plugged(v),
        Topic::OutlineRow => area::scene(area::Part::Outline, k, v),
        Topic::OutlineSpacing => area::scene(area::Part::OutlineSpacing, k, v),
        Topic::SecondRow => area::scene(area::Part::SecondRow, k, v),
        Topic::SecondRowFurtherIn => area::scene(area::Part::SecondRowIn, k, v),
        Topic::FillTheInside => area::scene(area::Part::Inside, k, v),
        Topic::InsideSpacing => area::scene(area::Part::InsideSpacing, k, v),
        Topic::GapInsideTheOutline => area::scene(area::Part::InsideGap, k, v),
        Topic::WiderApartHigherUp => area::scene(area::Part::WiderHigher, k, v),
        Topic::HeavierWhereItStarts => area::scene(area::Part::HeavierStart, k, v),
        Topic::DrawnSpacing => area::drawn(v),
        Topic::MirrorSupports => area::mirrored([None, Some(0), Some(1)][k % 3]),
        _ => more::scene(topic, sweep, k),
    }
}

/// Whether `topic`'s scenes can be drawn now (the infill blocks are made
/// on a thread of their own first).
fn ready(topic: Topic) -> bool {
    match topic {
        Topic::Infill => infill::ready(&infill::TYPES),
        Topic::InfillPillars => infill::ready(&[InfillType::Pillars]),
        Topic::InfillLattice => infill::ready(&[InfillType::Lattice]),
        Topic::InfillDense => infill::ready(&[InfillType::Lattice2x]),
        Topic::StrutSpacing | Topic::InfillDensity => {
            let Some(sweep) = topic.sweep() else {
                return true;
            };
            let values: Vec<(f64, f64)> = (0..sweep.frames())
                .map(|k| match topic {
                    Topic::StrutSpacing => (sweep.value(k), rs_hollow::DEFAULT_INFILL_DENSITY),
                    _ => (
                        rs_hollow::DEFAULT_INFILL_INTERVAL_MM,
                        sweep.value(k) / 100.0,
                    ),
                })
                .collect();
            infill::swept_ready(&values)
        }
        _ => true,
    }
}

/// Whether `topic`'s animation turns the scene, showing one value
/// throughout (tests).
#[cfg(test)]
pub fn turns(topic: Topic) -> bool {
    matches!(topic.sweep(), Some(Sweep::Turn { .. }))
}

mod area;
mod auto;
mod bracing;
mod cut;
mod infill;
mod more;
mod object;
mod raster;
mod words;

pub use words::Words;

use crate::supports::{GRID_MM, REINFORCE_SHARE};
use crate::ui_kit::tokens::color;
use crate::ui_kit::tokens::radius;
use crate::ui_kit::tokens::text;
use crate::ui_kit::{HoverCard, Text};

/// A ball of radius `r` centred on `c` as printed in layers `h` mm thick:
/// a stack of discs, each as wide as the ball at its middle.
fn layered_ball(r: f64, c: Vec3, h: f64) -> Mesh {
    let mut m = Mesh::default();
    let n = (2.0 * r / h).ceil() as usize;
    for i in 0..n {
        let z0 = -r + i as f64 * h;
        let mid = (z0 + h / 2.0).clamp(-r, r);
        let w = (r * r - mid * mid).max(0.0).sqrt();
        if w <= 1e-3 {
            continue;
        }
        let mut disc = rs_mesh::shapes::frustum(w, w, h, 96, 0.0);
        disc.transform(&Mat4::translation(c + Vec3::new(0.0, 0.0, z0)));
        m.append(&disc);
    }
    m
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A card 310 by 300 points with its whole picture.
    const WHOLE: egui::Vec2 = egui::vec2(310.0, 300.0);

    fn place(anchor: egui::Rect, room: egui::Rect) -> Place {
        Place { anchor, room }
    }

    /// Where it lands and how tall its picture is, checked: inside the
    /// room and never over its control.
    fn land(p: &Place) -> (egui::RectAlign, f32, egui::Rect) {
        let (align, picture) = p.choose(Some(WHOLE));
        let size = egui::vec2(WHOLE.x, WHOLE.y - (CARD_H - picture));
        let card = align.align_rect(&p.anchor, size, TIP_GAP);
        assert!(p.room.contains_rect(card), "{card:?} not in {:?}", p.room);
        assert!(!card.intersects(p.anchor), "{card:?} over {:?}", p.anchor);
        (align, picture, card)
    }

    fn rect(x: f32, y: f32, w: f32, h: f32) -> egui::Rect {
        egui::Rect::from_min_size(egui::pos2(x, y), egui::vec2(w, h))
    }

    /// Below first, then above, then beside; where none has room for the
    /// whole card, the picture shrinks below or above, wherever there is
    /// more room, and goes when too small to read.
    #[test]
    fn cards_open_below_then_above_then_beside_then_smaller() {
        let room = rect(8.0, 40.0, 1424.0, 820.0);
        // Room below.
        let (a, pic, _) = land(&place(rect(1100.0, 200.0, 300.0, 26.0), room));
        assert_eq!((a, pic), (egui::RectAlign::BOTTOM_START, CARD_H));
        // Near the foot: above.
        let (a, pic, _) = land(&place(rect(1100.0, 700.0, 300.0, 26.0), room));
        assert!(a == egui::RectAlign::TOP_START || a == egui::RectAlign::TOP_END);
        assert_eq!(pic, CARD_H);
        // A short room with space at the side: beside.
        let short = rect(8.0, 40.0, 1424.0, 400.0);
        let (a, pic, card) = land(&place(rect(1100.0, 220.0, 300.0, 26.0), short));
        assert!(
            card.right() <= 1100.0,
            "{a:?} {card:?}: beside, on the left"
        );
        assert_eq!(pic, CARD_H);
        // No side room either: smaller, where there is more room.
        let small = rect(8.0, 40.0, 624.0, 400.0);
        let (a, pic, card) = land(&place(rect(320.0, 160.0, 300.0, 26.0), small));
        assert!(pic < CARD_H && pic > 0.0, "{pic}");
        assert!(
            card.top() >= 186.0,
            "{a:?} {card:?}: below, the larger side"
        );
        let (_, pic, card) = land(&place(rect(320.0, 330.0, 300.0, 26.0), small));
        assert!(pic < CARD_H, "{pic}");
        assert!(card.bottom() <= 330.0, "{card:?}: above, the larger side");
        // Before the card was first laid out: below, whole.
        let p = place(rect(320.0, 160.0, 300.0, 26.0), small);
        assert_eq!(p.choose(None), (egui::RectAlign::BOTTOM_START, CARD_H));
    }
}
