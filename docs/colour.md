# Color and motion in OffGrid Slicer

A proposal, made for this app at the owner's request: "add color in our tasteful
way, so it's friendly and not overwhelming". The values live in
`apps/offgrid-slicer/src/ui_kit/tokens/color.rs`; this page says why they are what they are. The
last section is written so it can be lifted into the brand repo.

## Where this comes from

**Linear** (public sources: linear.app, the blog posts "How we redesigned the
Linear UI" and "Behind the latest design refresh", the March 2024 changelog,
the docs, public screenshots):

- Surfaces are neutral and quiet. Themes are generated from three inputs (a base
  color, one accent and a contrast level) in LCH, so hues of the same lightness
  look equally light. The 2024 redesign limited how much of the accent ("blue in
  our case") reached the chrome; the later refresh moved the greys warmer and
  dimmed the sidebar "a few notches" so the work stands out, not the navigation.
- Color lives in small marks, not in surfaces: status icons (a grey dashed ring
  for backlog, a yellow half circle for started, a filled violet check for done,
  as seen in public screenshots), an urgent priority in orange, label dots and
  project icons in their own colors. Text stays neutral. Their docs describe the
  due-date icon turning orange within a week and red when due, the SLA icon
  stepping gray, yellow, orange and red: color that rises with urgency.
- Fewer, smaller icons; colored backgrounds behind team icons were removed.
- Selection and hover are fills of the neutral ink, not hues.
- Motion is short and quiet: color fades on hover, menus and tooltips appear
  without travel, nothing bounces. (Linear publishes no durations; the values
  below are the brand's own.)

**The OffGrid brand** (offgrid-brand, `current/handoff`): warm neutrals, Black
Box for the default action and for selection, Recorder Orange for the one thing to
look at, Oxide for faults, Lamp Amber for the lit lamp. Its rule "there are no
status colors" is set aside here at the owner's request; everything else
stands. Motion tokens: state 120 ms linear, panel 240 ms, swap 160 ms, all off
under reduced motion, and no layout shift in apps.

The new hues come from the brand's own history and temperature:

- **Moss** `#6E9B6E` and **Moss Ink** `#3E5F3E` were the brand's status green until
  v5 ("connected, on-air, good signal"). At night the words take Moss a step
  lighter, `#7AA87A`, so they also read on their own card.
- **Lamp Amber** `#FFB020` is the brand's lamp; its darker **Lamp Ink** makes it
  readable as words on light.
- **Clay** is the orange family (`#FF5100`) dropped to a quiet earth tone.
- **Signal** (a calm blue) and **Heather** (a soft indigo) are the only cool
  hues: low chroma, chosen to sit beside warm greys the way Linear's indigo sits
  beside its greys, and to stay apart from the warm hues in hue, not only
  lightness.

## The rules

1. **Color is a hint, never the only signal.** Every colored mark sits beside
   a word or a glyph that says the same thing.
2. **Color lives in small marks:** icons, status dots, a status word, the
   eyebrow of a card. Surfaces stay neutral; body text stays ink.
3. **Orange stays special.** Recorder Orange is still only the one attention
   button per screen (and the active mark in the 3-D view). No icon or status
   uses it.
4. **Chosen controls are Black Box** (Hangar White at night), icons included: a
   chosen tab, toggle or tool shows its icon in the selection ink. **Chosen models and supports are blue** (see Selection below): in the
   3-D view and in the rows and counts that stand for them.
5. **Words and icons in color pass 4.5:1** on every ground they sit on, the
   hover fills included. Interface icons are one quiet colour
   (`docs/icons.md`); status icons keep their status's.

## The palette

Contrast is WCAG 2 against Raised (`#FFFFFF`, panels) and Hangar White
(`#F2EFEA`, bars and cards) by day, and against Raised at night (`#1C1C1B`) and
Black Box (`#111111`) at night. The tests in `ui_tests_colour.rs` compute these.

### Status

| Role | Name | Day | Night | Day contrast (raised / ground) | Night contrast (raised / ground) | Used for | Not for |
|---|---|---|---|---|---|---|---|
| `status.ok` | Moss | `#3E5F3E` | `#7AA87A` | 7.2 / 6.3 | 6.3 / 6.9 | ready printers, "No problems found", done messages, connected | decoration, buttons |
| `status.working` | Signal | `#3A6491` | `#8CABD6` | 6.2 / 5.4 | 7.2 / 8.0 | a printer at work, a job in progress | selection, links |
| `status.attention` | Lamp | `#8A5A00` | `#FFB020` | 5.9 / 5.2 | 9.3 / 10.3 | something to check: warnings, the "Check before printing" card, a paused print, "Not saved yet" | errors, the one orange button |
| `status.problem` | Oxide | `#A3221A` | `#E8574C` | 7.5 / 6.5 | 4.8 / 5.3 | faults, failures, offline printers, delete | warnings that can wait |

A status card (the "Check before printing" card) is a soft wash of its status
color (8 % by day, 12 % at night) over the panel, with the status icon and
eyebrow in the color and the sentences in ink. A card over the 3-D view (the
problems card, "Not saved yet") keeps the window's own background: only its
status icon is in the color, its words in ink.

### Icon tints, by what the tool works on

| Role | Name | Day | Night | Day contrast (raised / ground) | Night contrast (raised / ground) | Icons |
|---|---|---|---|---|---|---|
| `tint.geometry` | Heather | `#5E56A0` | `#ABA3E0` | 6.3 / 5.5 | 7.4 / 8.1 | select, move, rotate, scale, lay flat, mirror, drain holes, hollow, cut, orient, arrange, shapes, text, plates |
| `tint.supports` | Moss | `#43744A` | `#8CC092` | 5.5 / 4.8 | 8.2 / 9.1 | add, remove and paint supports, support types, auto supports, islands, braces, branches |
| `tint.output` | Clay | `#A84E22` | `#EB966A` | 5.6 / 4.9 | 7.4 / 8.2 | prepare all, slice, export, save print file, send to printer, layers, play, simulator |
| `tint.printer` | Lamp | `#8F6205` | `#F0B445` | 5.4 / 4.7 | 9.2 / 10.2 | printer, camera, printer files, storage, temperature, UV light, resin, USB, Wi-Fi |
| `tint.view` | Signal | `#3F6494` | `#93B1D8` | 6.1 / 5.3 | 7.7 / 8.6 | measure, fit view, object list, show and hide, more tools, reset view |
| `tint.files` | Ink-3 | `#5E5B55` | `#9A968E` | 6.8 / 5.9 | 5.8 / 6.4 | import, library, folders, files, save, settings, keyboard, journal, history, help |

Everyday actions (undo, redo, copy, paste, close, add, remove, edit, refresh,
search) stay in plain ink. Status icons take their status: check in Moss,
warning in Lamp, error in Oxide, info in Signal.

### Selection

The owner found a selected model, an unselected one and a selected support
hard to tell apart when selection was only a darker or lighter grey: "It's got
to have a clear color, like a different blue, green, or something". What is
chosen is now blue, the one hue nothing else in the 3-D view uses for a whole
part.

| Role | Name | Day | Night | Used for |
|---|---|---|---|---|
| `select.model` | Azure | renderer `#55C2FF`, on screen about `#449BCC` | renderer `#66CCFF`, on screen about `#52A3CC` | a selected model; its row in the Objects list (`#449BCC` / `#52A3CC`, name in Black Box, 6.1:1 / 6.7:1) |
| `select.support` | Royal | renderer `#2E50FF`, on screen about `#2540CC` | renderer `#406CFF`, on screen about `#3356CC` | selected supports; the dot beside the count of selected supports |
| `select.hover` | Royal wash | Sand 40 % of the way to Royal | the same, so it is lighter than the dark night supports | the support under the pointer while picking or removing supports |

- **Two blues, one meaning.** Azure is light and leans to cyan, Royal is deep and
  leans violet, so a selected support still shows against a selected model.
  Unselected models and supports keep their warm greys.
- **Apart from every other mark in the view:** out of bounds and supports
  through a model are Oxide red, a selected support's handles and the measure
  line are Recorder Orange, the support tools' icons are Moss green. None of
  them is Azure or Royal.
- **Painted support areas** are Signal blue on the model's faces. While the
  paint tool is chosen the model is drawn in its plain grey, so the paint is
  the only blue on it.
- **The renderer shades** the colours it is given: a lit face shows about
  80 % of them, so the renderer values are stronger than the panel inks, which
  are what a lit face shows. `ui_tests_selection.rs` measures each state on
  screen, in both looks.
- **Light and dark follow the Mac**, live when it switches (light when the Mac
  does not say); there is no setting for it.

### Panel boxes and the printer card

The Prepare and Preview panels set each section in a box, so what can be
changed reads apart from what is only reported.

| Role | Day | Night | Used for |
|---|---|---|---|
| `box.settings` | Raised white `#FFFFFF`, outlined in ink at 28 % | Raised `#1C1C1B`, outlined in Hangar White at 24 % | a box of settings and actions, title in ink |
| `box.information` | Hangar White `#F2EFEA`, no outline | Black Box `#111111`, no outline | a box of facts to read (plate, object details, resin, print summary), title in muted ink |

The printer drawings (`assets/printers/drawn`, see `printer_art.rs`) use
no tokens: they show each printer in its own colours, with a mid-grey rim
and a soft black shadow that read on light and dark cards alike.

### The 3-D view

| Role | Day | Night | Used for |
|---|---|---|---|
| `view.active` | Recorder Orange `#FF5100` | the same | the one active mark: a support's handles, the measure line, the cut plane |
| `view.info` | Signal `#5585CC` | the same | painted support areas (the move tool's Z axis shares it) |
| `view.fault` | Oxide on dark `#E8574C` | the same | islands, overhangs, supports through a model |
| `view.ok` | Moss `#6E9B6E` | the same | the move tool's Y axis |

## Motion

One set of values, in `ui_kit/tokens/motion.rs`:

| Motion | Value | Used by |
|---|---|---|
| State | 120 ms, linear | hover fills of tool and icon buttons |
| Swap | 160 ms, ease-out | a fold's content and arrow, a new step's panel, menus (the printer chip), tooltips, windows |

- Only color and opacity move. Nothing slides, grows or bounces, so the layout
  never shifts: a fold's content takes its place at once and fades in.
- Nothing moves that the person did not cause, except progress.
- **Settings › Reduce motion** turns all of it off. It is on by itself when the
  Mac's Accessibility › Display › Reduce motion is on.

## For the brand repo

> **Product color (apps).** Apps may carry a small, fixed set of hues beside
> the brand's neutrals, as hints that always sit beside a word or glyph.
> Status: ok Moss (`#3E5F3E` light, `#7AA87A` dark), working Signal
> (`#3A6491`, `#8CABD6`), attention Lamp (`#8A5A00` as words on light, Lamp
> Amber `#FFB020` on dark), problem Oxide (`#A3221A`, `#E8574C`). Icon tints by
> kind: Heather for shaping models (`#5E56A0`, `#ABA3E0`), Moss for supports
> (`#43744A`, `#8CC092`), Clay for slicing and print files (`#A84E22`,
> `#EB966A`), Lamp for the printer (`#8F6205`, `#F0B445`), Signal for the view
> (`#3F6494`, `#93B1D8`), and Ink-3 for files and settings. Color stays in marks (icons,
> dots, a status word, a card's eyebrow); surfaces and body text stay neutral;
> a status card is its color at 8 % (12 % on dark). Selected controls stay
> Black Box with their icon in the selection ink; selected objects in a 3-D
> view are blue (Azure for models, Royal for their supports), with their rows
> in the same blue. Recorder Orange keeps its one job.
> Every colored word and icon passes 4.5:1 on its ground, in both themes.
