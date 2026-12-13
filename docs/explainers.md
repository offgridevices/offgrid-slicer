# Explainer cards

Hover a setting and, after a moment, a card opens with the setting's name,
one plain sentence and, where it helps, a small looping animation of the
setting at work. The animation sweeps the one setting between two values
on real geometry (supports from the support builder, rafts from the raft
builder), drawn by the app's own 3-D renderer. The tip-length card was the
first and is the model for the rest. The code is `apps/offgrid-slicer/src/explain.rs`
(with the newer scenes in `explain/more.rs`,
`explain/infill.rs` and `explain/bracing.rs`); agents read each card's
sentence as the control's description.

The part a card is about is drawn in amber (`theme::EXPLAIN_MARK`): the
raft, the bottom layers, the gap under the print, the struts inside.

## Cards with an animation

| Where | Setting | What the animation shows |
|---|---|---|
| Support type | Light / Medium / Heavy | the three support types in turn |
| Support type | Contact diameter | the tip's touch point widening |
| Support type | Tip length | the narrow tip growing longer |
| Support type | Contact depth | the tip sinking into the model (model see-through) |
| Support type | Break point | a small ball appearing where the tip meets the model |
| Support type | Foot break point | the same ball at a foot that stands on the model |
| Support type | Shaft diameter | the shaft thickening |
| Support type | Base diameter | the base pad widening |
| Support type | Adaptive base | the base trimmed clear of a model on the plate |
| Automatic supports | Spacing | tips spreading apart under a flat underside |
| Automatic supports | Support overhangs flatter than | more of the ball turning red and getting supports |
| Automatic supports | Support islands | a hanging point getting its own support |
| Bracing and plate grid | Snap automatic supports to the grid | feet lining up in rows |
| Bracing and plate grid | Plate grid spacing | the grid's rows spreading apart |
| Automatic supports | Closer supports under large flat overhangs | more tips under a flat underside |
| Raft | Shape | every raft shape in turn, under the same supported ball |
| Raft | Thickness | the raft growing thicker |
| Raft | Edge flare | the raft's edge sloping further out |
| Raft | Grow outline | an outline raft reaching further round the footprint |
| Raft | Width, Depth | a rectangle raft growing wider, deeper |
| Raft | Size | a disc raft growing |
| Raft | Pixel spacing | pixel pads spreading apart |
| Raft | Pixel size | pixel pads growing until they join |
| Raft | Wall width, Wall height | the low wall round the raft thickening, rising |
| Raft | Bar width | a grid raft's bars widening |
| Raft | Supports stand on the raft | supports' own base pads going away |
| Orientation | Lift | the ball rising on its supports, the height marked |
| Prepare the plate | Spacing | four brackets packed further apart by the app's own arranger |
| Prepare the plate | Number of copies | one to six brackets packed on a plate by the arranger |
| Prepare the plate | Turn models to fit more | a dozen brackets asked for on a narrow plate: 5 fit unturned, 7 turned |
| Position, Rotation, Scale | Position | an L-shaped bracket sliding across the plate, the distance from the middle marked |
| Position, Rotation, Scale | Rotation | the bracket turning on the plate |
| Position, Rotation, Scale | Scale, Uniform | the bracket growing; with Uniform off only one axis grows |
| Position, Rotation, Scale | Lift | the ball rising on its supports, as Orientation's Lift |
| Low detail | Keep triangles, Aggressiveness | the ball made lighter by the app's own simplifier (`rs_mesh::simplify`) |
| Hollow and drain holes | Wall thickness | a hollow block cut open, its walls thickening |
| Hollow and drain holes | Infill (struts inside) | pillars, lattice and dense lattice side by side, each a cut-open block turning slowly |
| Hollow and drain holes | Pillars / Lattice / Dense lattice | that type alone, larger, turning so its struts show from several sides |
| Hollow and drain holes | Drain hole diameter | a hole in the block's top widening |
| Hollow and drain holes | Strut spacing, Density | the cut-open block hollowed for real (rs_hollow), its struts closer together, thicker |
| Hollow and drain holes | Drain holes (Light, Medium, Heavy) | the hole the app cuts (`rs_hollow::drain_hole`), marked, through the cut-open block's top, at each size |
| Hollow and drain holes | Past the wall, Square holes; a hole's Width, Depth, Square | that hole reaching further in, going square, widening, deepening |
| Hollow and drain holes | Number of drain holes | the holes the app's planner (`rs_hollow::plan_drain_holes`) puts in the raised hollow block's floor |
| Hollow and drain holes | Plug gap | the plug the app makes (`rs_hollow::hole_plug`) set in its hole, the gap round it widening |
| Cut | Cut across X, Y, Z; Tilt | a ball cut for real (`rs_mesh::planar_cut`), its halves pulled apart along the plane |
| Cut | Add alignment pegs, Peg shape, Peg length, Tip chamfer, Peg size, Pegs on the second part | the app's own pegs and sockets (`pegs_and_sockets`) on the cut faces, changing |
| Automatic supports | Brace tall supports, Brace supports taller than | a lifted ball on real automatic supports, their braces marked |
| Automatic supports | Branch short supports onto taller ones, Branch reach, Branches per support, Brace branches, Grow branches into trees | the same ball, the supports standing on other supports marked |
| Automatic supports | Lean supports around the model, Lean at most | a mushroom (wide top, stem, low base): the supports over the base leaning out to the plate, marked |
| Automatic supports | Only supports that stand on the plate | the same mushroom: the supports standing on its base, marked, go |
| Automatic supports | Island tip spacing, Skip islands smaller than, Size supports by load | a bar with posts hanging from it, thin to wide (each post's end an island): more tips under the wide one, the thin ones losing theirs, supports sized by island |
| Automatic supports | More tips under heavy islands, Extra tip spacing | a cone hanging point down from a bar: extra tips on its steep sides, marked |
| Automatic supports | Steadying tips on steep undersides, Steadying spacing | a tall slab leaning out over the plate: ultra-light steadying tips under it, marked |
| Paint supports | Outline row, Outline spacing, Second row, Second row further in, Fill the inside, Inside spacing, Gap inside the outline, Wider apart higher up, Heavier where it starts | a tilted plate with its underside painted, supported by the app's own area supports (`rs_supports::area_supports`): outline Medium, where it starts Heavy, inside Light, the part a card is about marked |
| Supports by hand | Spacing of drawn supports | a row drawn under a plate, one support every gap |
| Supports by hand | Mirror | a support and its twin across the model's middle, left–right or front–back |
| Bracing | Preset | nine supports under a plate, braced as Default, Strong, Tall model and Small model in turn |
| Bracing | Pattern | Mix, Single and Crossed braces in turn |
| Bracing | Bottom, Middle, Top | that band of braces going from single to crossed |
| Bracing | Bottom steps, Top steps | one, two and three crossed steps at that end |
| Bracing | Step height | the braces' rungs moving further apart |
| Bracing | Start height | the first rung rising off the plate |
| Bracing | Thickest brace | the braces getting thicker |
| Bracing | Longest reach | supports too far apart getting no brace, then braced as the reach grows |
| Bracing | Diagonal neighbours | braces added to the corner neighbours: none, every other, all |
| Resin › Main settings | Layer height | the stair steps on a curved edge growing |
| Resin › Main settings | Exposure time | fine pins breaking off when too short; everything swelling and a slot closing when too long |
| Resin › Main settings | Bottom exposure time | the first layers letting go of the plate when too short, spreading into a foot when too long |
| Resin › Main settings | Bottom layers | more of the first layers marked |
| Resin › Layers and exposure | Light intensity | as exposure time: too little light, too much |
| Resin › Layers and exposure | Transition layers | the step from bottom to normal layers spread over more layers |
| Resin › Lift and retract | Lift distance, Lift 2 distance | the gap between print and vat film growing |
| Resin › Lift and retract | Lift speed, Lift 2 speed | the film pulled up harder the faster the plate rises |
| Resin › Lift and retract | Retract speed, Retract 2 speed | the film pushed down harder the faster the plate comes back |
| Resin › Lift and retract | Retract 2 distance | the slow last part of the way down |
| Image quality | Anti-aliasing | a small disc's layer as pixels, each a column as tall as it is lit, drawn by the slicer's own renderer: stair steps (off) to grey ramps (x8), grey pixels marked |
| Image quality | Blur, Dilate | the same disc softened over more pixels; with Dilate the fully lit pixels stay fully lit |
| Image quality | HD anti-aliasing, Grey offset | grey from pixel coverage instead of stair-step ramps; the faintest grey raised |
| Image quality | Inside, Wall, Inside light, Inside spacing, Inside wall | a 16 mm square layer: solid, dimmed, grid, diagonal, lattice and gyroid walls in turn; the solid rim, the dimming, the walls' spacing and thickness changing |
| Resin › Size compensation | XY compensation, Grey compensation, Rim grey level | the disc's outline shrinking and growing; the trimmed rim switched off or dimmed, and how much |

## Cards with words only

Every other setting (the Prepare and Supports panels, the print settings
window, Add shape and Batch) has a card with its name and one plain
sentence, but no animation: a wait, a switch
that only picks a mode, a number that is bookkeeping, or a setting whose
change the model itself shows in the 3-D view as you move it (cut
position, brush size). The sentences are in
`apps/offgrid-slicer/src/explain/words.rs`, many taken from the settings'
old hover hints. Where a row holds several controls (Position X and Y,
Scale, a drain hole's width and depth), one card covers the row
(`explain::row`), and each control in it carries the card's words for
agents. In the print settings window a row's card is made from its own
hint, which was already one plain sentence (`Topic::Hint`); its label
opens it, and so does each field and switch on the row.

## Every setting has a card: the test

Each setting control the kit draws (check box, round choice, choice
button, drop-down list, number field, slider) notes itself in test
builds (`ui_kit/audit.rs`), and a card notes the control it explains.
The test `every_setting_has_a_card` opens the Prepare panel and every
Supports tool with every fold open and the switches that show more
settings on, and fails, naming each one, on a setting no card covers;
`every_window_setting_has_a_card` does the same for the print settings
window (resin, printer, image quality), Add shape (every kind) and
Batch, and checks that the cards made from hints are translated. A
control that changes no setting (a tool button, a view switch such as
Show supports, a plate tab) says so with `audit::not_a_setting(r, why)`,
and why.

## Still to come

- More animations where a change shows in 3-D: keep solid (shape and
  size), hollowing precision and smallest pocket (each needs the slow real
  hollowing, as the infill cards do), keep clear of existing supports.
- Mirror X and Y (printer settings) stay words only: they set a flag in
  the print file telling the printer to flip its screen; the image the
  slicer makes and the print come out the same.
- Shrink X, Y and Z stay words only: a shrink of a percent or two does
  not show at true size.
- The Changes by height and Slow section rows reuse the main settings'
  names; they could show the same cards.

## The infill cards

The four infill cards are made from the app's own hollowing
(`rs_hollow`), not drawn by hand: a 24 mm cube hollowed with the default
wall, strut spacing (5 mm) and density (20 %), the same for all three
types, so the cards compare like with like. The front wall is cut away so
the struts show, drawn in amber; the card turns the block to and fro
rather than sweeping a setting. Each type's block is hollowed once, on a
thread of its own, the first time a card needs it, and
kept for the rest of the session; nothing is worked out until an infill
card is first hovered. The code is `apps/offgrid-slicer/src/explain/infill.rs`.
