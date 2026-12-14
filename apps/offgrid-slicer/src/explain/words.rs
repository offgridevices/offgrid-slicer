//! The cards with words and no picture: settings whose change does not
//! show in 3-D (a wait, a price, how supports are found), each with its
//! own label as the title and a plain sentence. Many sentences were the
//! controls' tooltips before they had cards, already translated.

macro_rules! words {
    ($($name:ident: $title:literal => $sentence:literal,)*) => {
        /// A words-only card (see the module's note).
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum Words {
            $($name,)*
        }

        impl Words {
            #[cfg(test)]
            pub const ALL: &[Words] = &[$(Words::$name,)*];

            /// The control's own label (English, for `tr`).
            pub fn title(self) -> &'static str {
                match self {
                    $(Words::$name => $title,)*
                }
            }

            /// What it does, in plain words (English, for `tr`).
            pub fn sentence(self) -> &'static str {
                match self {
                    $(Words::$name => $sentence,)*
                }
            }
        }
    };
}

words! {
    SupportOverhangs: "Support overhangs" => "Off: only islands get supports",
    SupportInsideHollowModels: "Support inside hollow models" => "Hold up wide ceilings inside a hollowed model's cavity too; \
                 those supports stand on the cavity floor",
    KeepTipsNeededAbove: "Keep tips needed above" => "Every automatic tip is rated by how much the model needs it. \
             Raise this to leave out the tips needed less: fewer supports and marks. Islands, spots with no other tip close enough \
             and tips the part needs to hold on always stay, and the support check must still pass. 0 % keeps every tip",
    ResinHoldsOnSupports: "Resin holds on supports" => "How well this resin holds on its supports. Tough resins bend rather than snap, \
             so each tip counts as holding more and fewer can do; flexible ones hold less. Kept with the resin profile",
    OnlyWherePainted: "Only where painted" => "Automatic supports only where you painted with Paint supports; \
                 a model with nothing painted gets none",
    KeepSupportsPlacedByHand: "Keep supports placed by hand" => "Automatic supports replace only those placed automatically, \
             and space their tips from the ones you placed or changed",
    DrawByDragging: "Draw by dragging" => "Drag across the model to add a row of supports. While on, a drag that starts on the model draws instead of turning the view",
    KeepClearOfExistingSupports: "Keep clear of existing supports" => "Drawn supports keep the spacing from supports already there too",
    BraceThem: "Brace them" => "Join each new support to its neighbours, with the Bracing settings",
    CutOutAsAHole: "Cut out as a hole" => "Slicing cuts this object out of every model it overlaps, \
                     like a drain hole of any shape",
    PrecisionFromTheWall: "Precision from the wall" => "A finer grid follows the shape more closely but takes longer",
    PrintSimulator: "Print simulator" => "See the print inside the printer, upside down as it really prints",
    RepairEachModel: "Repair each model" => "Close holes and fix flipped or stray faces as each model is imported, \
             with the Repair settings",
    HollowWithDrainHoles: "Hollow, with drain holes" => "Uses the hollowing settings of the Prepare panel",
    AutomaticSupports: "Automatic supports" => "Uses the Supports panel's automatic settings: islands, branches, \
             bracing and the raft",
    SkipModelsWithPrintProblems: "Skip models with print problems" => "No file for a model the print checks warn about (islands, \
             trapped resin, outside the build area); the list says why",
    WriteAReport: "Write a report" => "Each file's print time, resin, cost and height, and the totals, in the output folder",
    Size: "Size" => "The model's size along each axis. Type the size you want and the model is scaled to it.",
    Goal: "Goal" => "What automatic orientation looks for: fewest supports, the fastest print, the fewest support marks on the surface, or a balance of all three.",
    RaiseOnSupports: "Raise on supports" => "Automatic orientation lifts the model off the plate onto supports, by Lift. Off: it rests on the plate.",
    HollowInsideWhileSlicing: "Hollow inside while slicing" => "Dim or hollow this model inside as it is sliced, as Inside in Print settings says. Off keeps it solid.",
    HollowPrecision: "Precision" => "The size of the grid the hollowing works on. Smaller follows the shape more closely but takes longer.",
    SmallestPocket: "Smallest pocket" => "Hollow spaces smaller than this are left solid: too small to be worth hollowing and draining.",
    AutomaticHoleDiameter: "Automatic hole diameter" => "How wide the holes are that Add drain holes automatically makes.",
    SolidShape: "Solid shape" => "The shape kept solid where you click with Keep solid: a ball, a cube or a cylinder.",
    SolidSize: "Solid size" => "How big the shape is that Keep solid keeps solid where you click.",
    JoinPoints: "Join points closer than" => "Close cracks where two edges should meet",
    RemoveLoosePieces: "Remove loose pieces under" => "Specks and fragments apart from the model (the largest piece always stays)",
    RemoveEmptyFaces: "Remove empty and doubled faces" => "Repair takes out faces with no area and faces that lie twice on the same spot.",
    TurnInsideOutFaces: "Turn inside-out faces" => "Repair turns faces that point into the model the right way out, so its inside and outside are clear.",
    CloseHoles: "Close holes" => "Repair closes gaps in the model's surface, so it is watertight and slices cleanly.",
    RemoveHiddenPieces: "Remove hidden inner pieces" => "Pieces wholly inside the model, which can never be seen or printed \
                     (a hollow's cavity and anything in it stay)",
    RepairOnImport: "Repair models as they are imported" => "Every model is repaired with these settings as it is opened, before you see it.",
    CutPosition: "Cut position" => "Where along the axis the model is cut.",
    FitGap: "Fit gap" => "Room around the peg in its socket, on each side",
    NormalMapTexture: "Texture" => "How big the normal map picture is, in pixels. Bigger keeps finer surface detail.",
    NormalMapBorder: "Border" => "Pixels repeated around each patch so smoothing does not show seams",
    NormalMapSpacing: "Spacing" => "Empty pixels between patches",
    SupportPreset: "Preset" => "Support shape and automatic settings, saved under a name",
    MediumIslandsFrom: "Medium islands from" => "Islands at least this large (by area) get the medium load's support type.",
    LargeIslandsFrom: "Large islands from" => "Islands at least this large (by area) get the large load's support type.",
    MediumOverhangsFrom: "Medium overhangs from" => "An overhang support holding at least this much model (by volume) gets the medium load's type.",
    LargeOverhangsFrom: "Large overhangs from" => "An overhang support holding at least this much model (by volume) gets the large load's type.",
    LoadSupports: "Load" => "The support type for each load: what a support holds, small, medium or large, picks Light, Medium or Heavy.",
    IslandSupports: "Island supports" => "The support type under islands, the parts that start in mid-air. Automatic: small islands get the next lighter tips, the rest the same as the others. Or always Light, Medium or Heavy.",
    UseThisSize: "Use this size" => "Islands whose part grows to this size get extra tips under them.",
    WeighedWithin: "Weighed within" => "How far up from where an island starts its part is weighed, to judge how heavy it gets.",
    WeighingAtLeast: "Weighing at least" => "An island's part at least this big (by volume) gets this size's extra tips.",
    ExtraTipsUpTo: "Extra tips on undersides up to" => "Extra tips go only where the underside is no steeper than this.",
    OnPatchesFrom: "On patches from" => "Steadying tips go only on steep undersides at least this large.",
    SteadyingUpTo: "Steadying undersides up to" => "Steadying tips go on undersides no steeper than this.",
    RoomNeededBelow: "Room needed below" => "Overhangs with less air below than this bridge on their own.",
    DetectionStep: "Detection step" => "How finely the model is searched, layer by layer, for islands and overhangs. Smaller finds more but takes longer.",
    HoldSurfacesFlatterThan: "Hold surfaces flatter than" => "Grid supports go under surfaces flatter than this; steeper ones are left alone.",
    OwnRaft: "Own raft for the selected model" => "Give this model a raft unlike the others'; off, it takes the plate's",
    RaftUnder: "Raft" => "A thin plate printed first on the build plate, which the supports stand on. It sticks well and holds them steady.",
    NewSupport: "New support" => "What a click on the model adds: a support down to the plate, a mini one onto the surface just below, or a branch off a support's shaft.",
    PenPressure: "Pen pressure" => "What a tablet pen's pressure changes as you draw: nothing, the spacing (harder is further apart), or the size (harder is heavier).",
    LightBelow: "Light below" => "With pen pressure on size: pressing more lightly than this draws Light supports.",
    HeavyAbove: "Heavy above" => "With pen pressure on size: pressing harder than this draws Heavy supports.",
    StopWhereTheSurfaceTurns: "Stop where the surface turns" => "A drawn row of supports stops where the surface bends more sharply than this.",
    PaintWith: "Paint with" => "How painting marks the model: a round brush where you drag, a whole flat face, a smooth area up to its sharp edges, or a loop you draw round it.",
    BrushSize: "Brush size" => "How wide the brush paints.",
    FaceAngle: "Face angle" => "With Whole face, neighbouring triangles turned less than this from the one clicked are painted too.",
    StopAtEdges: "Stop at edges sharper than" => "With Smooth area, painting spreads until it meets an edge sharper than this.",
    IslandPrecision: "Precision" => "How finely Find islands looks: Quick may miss islands under half a millimetre, Normal finds them down to about 0.2 mm, Fine down to about 0.1 mm but slower.",
    SmallestIsland: "Smallest island" => "Find islands leaves out islands smaller than this.",
    SkipSupportedIslands: "Skip islands that have a support" => "Find islands leaves out islands that already have a support under them.",
    SetInFromTheEdge: "Set in from the edge" => "How far inside the painted edge the outline row stands.",
    FillPattern: "Fill" => "How the inside of a painted area is filled: spread evenly with the lowest points first, on a square grid, or in rings inside the outline.",
    AreaStyle: "Style" => "The support type each part of a painted area gets: the outline, where the area starts, and the inside.",
    PrinterProfile: "Printer profile" => "Which printer you print on: its screen, size and how it takes print files. Choose yours from the list or add it.",
    UseTheMask: "Use the mask" => "Even out a screen that lights some areas more than others, from the readings below.",
    MaskGrid: "Grid" => "How many columns and rows of areas the screen was measured in.",
    ShapeKind: "Shape" => "What to add: a simple shape, raised text, or a picture made into a relief.",
    ShapeWidth: "Width" => "How wide the shape is, left to right.",
    ShapeDepth: "Depth" => "How deep the shape is, front to back.",
    ShapeHeight: "Height" => "How tall the shape is.",
    ShapeDiameter: "Diameter" => "How wide the round shape is, across.",
    BaseSide: "Base side" => "How long each side of the pyramid's square base is.",
    OuterDiameter: "Outer diameter" => "How wide the ring is, across its outside.",
    RingThickness: "Thickness" => "How thick the ring's band is.",
    LetterHeight: "Letter height" => "How tall the capital letters are.",
    RaisedBy: "Raised by" => "How far the letters stand up from the base plate.",
    BasePlate: "Base plate" => "How thick the plate under the letters is; 0 leaves the letters on their own.",
    Font: "Font" => "The typeface of the text: a plain one, a fixed-width one, or a font file of your own.",
    PictureFile: "Picture file" => "The picture made into a relief, as a PNG file.",
    PictureWidth: "Width" => "How wide the relief is; its height follows the picture's shape.",
    Thinnest: "Thinnest" => "How thick the relief is where it is thinnest.",
    Relief: "Relief" => "How much thicker the relief gets from its thinnest to its thickest parts.",
    ThickerWhere: "Thicker where" => "Which parts of the picture stand out: darker parts, for a lithophane that shows the picture against a lamp, or lighter parts, for a relief.",
    BatchScale: "Scale" => "Every model in the batch is scaled by this much.",
    BatchTurn: "Turn" => "Every model is turned by this much about each axis, in degrees.",
    BatchLift: "Lift" => "How high every model is lifted off the plate onto supports. 0 leaves the model where it lands.",
    AutoOrient: "Auto-orient" => "Each model is turned and lifted to print best, instead of by Turn and Lift.",
    BatchWrite: "Write" => "What the batch makes from each model: a print file sliced for your printer, a project to open and check later, or the model with its supports as an STL file.",
    MaskReading: "Reading" => "How bright this area of the screen measured, in the meter's own units. Brighter areas are dimmed to match the dimmest.",
}
