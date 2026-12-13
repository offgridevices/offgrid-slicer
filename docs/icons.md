# Icons in OffGrid Slicer

One guideline for every icon the app has and every icon it will get. The
icons themselves are the SVG files in `apps/offgrid-slicer/icons/`; their
colour is `theme::icon` in `apps/offgrid-slicer/src/ui_kit/tokens/color.rs`, and
`Icon::ink` in `apps/offgrid-slicer/src/icons.rs` picks it.

Why it exists: the owner found the old icons hard to tell apart and some of
them (the check mark, Repair) poorly drawn, and wanted "my eyes can go to
icons faster" when scrolling. So every icon follows the same drawing
rules. Later the calmer look (2026-12-10) made them one quiet colour, so
the words lead and the icons help the eye find a tool. Then the owner
found the icons "still look like the old ones" and had every one redrawn
(2026-12-10) in the OffGrid brand's icon family (the brand set's 24 grid,
round caps and joins, no fill, solid dots for marked points; where the
brand set has a glyph for the same meaning the app uses it), with thinner
lines than the brand's 2: the owner chose 1.25 after seeing 2, 1.5 and
1.25 side by side at real size.

## 1. Grid and size

- Every icon is drawn on a **24 × 24** grid (`viewBox="0 0 24 24"`).
- Keep the drawing inside the **live area, 2 to 22** on both axes. Only an
  arrowhead or a badge may reach 1 or 23.
- Fill the live area to one of these **keyline shapes**, so icons look the
  same size side by side:

  | Shape of the subject | Box |
  |---|---|
  | round (a ball, a dial) | circle Ø 18, centred on 12, 12 |
  | square (a model, a box, a plate seen from above) | 17 × 17 at 3.5, 3.5 |
  | tall (a support, a bottle, a printer) | 14 × 19 |
  | wide (a plate, a layer stack) | 19 × 14 |

- The app shows icons at **16** (beside a label, in menus), **18–22** (tool
  strip, tool buttons) and **48** (empty states, the sheet). Design for 16
  first: if it reads at 16 it reads everywhere.

## 2. Line

- **Stroke 1.25** (`stroke-width="1.25"`), round caps, round joins, no
  fill. At 20 px that is about 1 px: light, so the words lead. (The brand's
  own set uses 2; the owner chose the thinner line for the app.)
- **Corners:** boxes `rx="2"`; a small part `rx="1"`. No sharp outer
  corners except where the thing is sharp (the tip of a support, an
  arrowhead, a blade).
- **Angles:** diagonals at 45° wherever the subject allows.
- **Arrowheads:** open, two strokes at 90°, each 3.5 long.
- **Marked points** (a contact point, a dot of a list) are solid dots,
  `r="1.2"` to `r="1.6"`, `fill="currentColor" stroke="none"`.
- **Dashes** mean "hidden or inside" (the inside of a hollowed model, a cut
  plane): `stroke-dasharray="2 2.5"` or dots `"0.01 3"` with round caps.

## 3. Detail that reads at 16 px

- **Gaps:** two strokes running side by side keep at least **2 units of
  clear space** between their edges (4 between their centre lines), or they
  blur into one at 16 px.
- **At most five strokes or shapes** per icon, solid dots included. If an
  idea needs more,
  simplify the idea: a second model, for instance, may be drawn as a
  partial outline behind the first.
- **No feature smaller than 3 units** (a notch, a tooth, a gap in a ring).
- **No soft fills.** Areas are outlines only. Full-strength fills are kept
  for small solid marks: dots and the automatic spark.
- **Optical balance:** triangles and arrows sit 0.5 to 1 unit right or down
  of the true centre so they look centred; circles are drawn 1 unit larger
  than squares beside them.
- Snap points to **0.5** units. Keep lines that should be crisp at 16 px
  (horizontal and vertical ones) on whole or half units.

## 4. The shared language

The same thing is drawn the same way in every icon, so icons can be read
like words.

| Thing | Drawing |
|---|---|
| a **model** | a cube seen from above-front, slope 1:2: a hexagon with a Y inside (`M12 3.5l8 4v9l-8 4l-8 -4v-9z` and `M4 7.5l8 4l8 -4M12 11.5v9`), scaled into the keyline box |
| the **build plate** | a flat slab at 45° along the bottom: `M3 19.5l3.5-3.5H21l-3.5 3.5z` |
| a **support** | one outline: a pointed tip, a cone, a shaft 5 wide and a foot flaring at 45° (`M12 3L9.5 6.5V18.5L7 21H17L14.5 18.5V6.5z`). Light is the bare support; medium has one band across the shaft, heavy two |
| **layers** | stacked flat diamonds, 4 units apart |
| **adding** | a plus badge at the bottom right, in a 7 × 7 corner (centre 18, 18) |
| **taking away** | a minus badge in the same corner |
| **automatic** | a solid four-point spark (filled, no stroke) at the top right, about 7 wide (`M19 1c.5 2.6 1 3 3.5 3.5-2.5.5-3 .9-3.5 3.5-.5-2.6-1-3-3.5-3.5 2.5-.5 3-.9 3.5-3.5z`); a stroked spark that small turns into a plus |
| **light** (UV, exposure) | short rays, 2 long, round caps, around a centre |
| **the printer** | an open hood holding the build plate on a rod, over a wider, lower base |
| **a file** | a page with a folded corner: `M6 3.5h8.5L18 7v13.5H6z` |
| **a check** | the brand's tick: `M5 12.5l4.5 4.5L19 7.5` |
| **the vat film** | one straight line across the bottom |
| a **solid dot** | a filled circle of radius 1.2 to 1.6; anything smaller vanishes at 16 px |

## 5. Colour

Icons of the interface are **one colour**, a step quieter than the words:

| | Day | Night |
|---|---|---|
| At rest (`theme::icon`) | Ink 2 `#4A4844` | Sand `#C9C4BA` |
| Under the pointer (`theme::icon_hover`) | the words' ink, Black Box | the words' ink, Hangar White |
| On a chosen button (`theme::on_selected`) | Hangar White on Black Box | Black Box on Hangar White |
| Before a card's title (`theme::title_icon`) | the labels' muted ink, Ink 3 `#5E5B55` | the labels' muted ink `#9A968E` (Dim is under 4.5:1 on a window's Graphite) |

- **Status icons** (check, info, warning, error) keep their status's colour,
  as they always sit beside the status word.
- The **3-D view's colours** (axes, supports, overhangs, the measure and
  the handles) are their own; this section is about the interface.
- Orange (Recorder Orange) is never an icon colour: it stays for the one
  thing to look at now.
- Every value passes 4.5:1 on every ground an icon sits on, the hover
  fills included; `ui_tests_colour.rs` checks them.

### Where icons go

Icons stay where they name a tool or an action: the tool strip and its
More tools pop-out, the view buttons, tool buttons such as Select, Add and
Remove or Move and Rotate, and the buttons that do something. Menus of
words (the app menu, right-click menus, settings menus) have none: the
words say it.

## 6. States

- **Idle:** the icon in its colour on no fill.
- **Under the pointer:** the hover fill fades in behind it; the icon keeps
  its colour (it still reads at 3:1 or more over the fill).
- **Chosen:** the button is Black Box (Hangar White at night) and the icon
  turns to the selection ink; its colour comes back when it is not chosen.
- **Off (disabled):** the whole button at 40 % opacity, never a grey
  repaint.

## 7. Making or changing an icon

1. Draw it on the 24 grid by the rules above, in a text editor or any
   drawing app that saves plain SVG. Keep the attributes the pack uses:

   ```
   <svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.25" stroke-linecap="round" stroke-linejoin="round">…</svg>
   ```

2. Put drafts in a folder and look at them at real size, by day and at
   night, with the sheet test:

   ```
   RS_UI_PICTURES=<out> RS_ICON_SHEET_DIR=<drafts> RS_ICON_SHEET_NAME=drafts \
     cargo test --offline -p offgrid-slicer icon_pack_sheet_picture
   ```

   A `colours.txt` in the drafts folder (`name day-hex night-hex` per line)
   tries colours; without it a draft named after a pack icon takes that
   icon's colour.
3. Check it at 16 px first. Then check it beside its neighbours in the
   strip or panel where it is used.
4. Put the file in `apps/offgrid-slicer/icons/` and add its line to
   `icon_pack!` in `icons.rs`.

What an icon file may use is listed in `apps/offgrid-slicer/icons/README.md`.
