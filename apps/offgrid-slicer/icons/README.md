# Icons

Every icon in OffGrid Slicer is one file in this folder. The file's name says
which icon it is: `play.svg` is the Play button, `support-heavy.svg` is the
Heavy support type, and so on.

## Change an icon

1. Open the file in any drawing app that saves SVG (Figma, Illustrator,
   Inkscape, or a text editor), or replace it with a new SVG file.
2. Keep the same file name.
3. Keep the drawing on a 24 × 24 square (`viewBox="0 0 24 24"`).
4. Draw with simple lines and shapes. The app picks the colour: each icon
   takes its group's colour (see [the icon guide](../../../docs/icons.md)),
   so the colour you pick in the file does not matter.
5. Rebuild the app:

   ```
   make install
   ```

   You can also ask your agent to do this for you.

If a file can't be read, the app shows a small crossed box in its place
and keeps working. The log says which file it was.

## Add an icon

Add the new file here, then ask your agent to add it to the app (it is one
line in the list in `src/icons.rs`).

## Style

The icons follow the OffGrid icon set: a 24 × 24 grid, thin lines (1.25
wide) with round ends and corners, no filled areas, small solid dots for
marked points, and boxes with 2 rounded corners. The full rules (sizes,
detail at small sizes, the colour of each group) are in
[the icon guide](../../../docs/icons.md).

## What an icon file may use

Shapes: `path`, `line`, `polyline`, `polygon`, `rect` (with rounded
corners), `circle` and `ellipse`, grouped with `g`. Groups and shapes may be
moved, scaled or turned with `transform`. Lines may be dashed
(`stroke-dasharray`). Text, pictures and colour gradients are not drawn.
