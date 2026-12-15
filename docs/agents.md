# Letting an AI use OffGrid Slicer

An AI assistant can use OffGrid Slicer the way you do. It sees the plate, the
models and their supports, clicks the same buttons, types in the same fields,
drags in the 3-D view and presses the same shortcuts. Anything you can do with
the mouse and keyboard, it can do too, and you watch it happen in the window.

## Connecting an AI app

The app includes an MCP server, the standard way AI apps connect to tools. AI
apps start it with this command:

```
"/path/to/OffGrid Slicer.app/Contents/MacOS/offgrid-slicer" mcp
```

On Windows the program is
`%LOCALAPPDATA%\Programs\OffGrid Slicer\offgrid-slicer.exe` (the same `mcp`
argument). If OffGrid Slicer is not running, the command opens it on the
first tool call (starting the AI app alone does not open it). While
`make install` is replacing the app, it is not opened: the tool call says
so, and works again a minute later, once the install has finished.

- **Claude Code:** run this once, with the real path to the app:

  ```bash
  claude mcp add offgrid-slicer -- "/path/to/OffGrid Slicer.app/Contents/MacOS/offgrid-slicer" mcp
  ```

- **Claude Desktop and other MCP apps:** add a server named `offgrid-slicer`, with
  the command above as its command and `mcp` as its argument.

Then ask, for example: "Open ~/Models/bust.stl in OffGrid Slicer, support it and
export a print file to the Desktop."

## What the AI can do

| Kind | Tools |
|---|---|
| See | `get_state` (the open project tab, plate, models, supports, slicing result, a print over USB in progress, the USB printer controls, screen-mask measuring, running tasks, the network printer's state and free storage, the printer camera, the 3-D view's angle (`view_angle`), heights where the slice starts in mid-air, what the Preview step warns would spoil the print, the typeface words are set in (`font`: SF Pro or Helvetica Neue on a Mac, Segoe UI Variable or Segoe UI on Windows, else Archivo)), `get_settings` (every printer and resin value), `check_model` (a model's mesh health), `get_controls` (every button and field on screen), `screenshot`, `get_layer_image`, `get_supports`, `what_is_at`, `point_on_screen` |
| Act like a person | `click`, `set_value`, `type_text`, `press_key`, `scroll`, `drag`, `hover`, `select`, `set_model_placement`, `move_support` |
| Files | `open_files`, `export_print_file`, `export_models`, `save_project` (in place of the system's file windows, which an AI cannot use) |
| Tabs | `tabs` (list the project tabs, open, add, rename, move and close them) |
| Sidebar | `set_sidebar` (slide the left sidebar open or away and set its width; `get_state`'s `sidebar` says whether it is open, its width, the widths it can take and whether the window is wide enough for it beside the 3-D view (`fits`; narrower than 900 points it shows only over the view)) |
| Plates | `plates` (list the plates of the open project, make one the current plate, go to the next or previous, frame all of them in the view), `move_to_plate` (move models to another plate or a new one) |
| Support presets | `support_presets` (list, pick, reset, save, update, rename, duplicate, delete, show, export and import support presets) |
| Wait | `wait_until_idle` |
| Find a setting | `search_settings` (the same as typing in "Search settings") |
| Printers | `find_printers` (search the printer list, as its search box does), `choose_printer` (use one, as its Use this printer button does) |
| Printing now | `print_control` (the Now printing view: what prints, its stage, layer, percent and times; Pause, Resume, and Stop with `confirm: true`; Done) |
| Printer recordings | `list_recordings` (the time-lapse videos the network printer keeps, as the printer screen's Recordings section lists them), `download_recording` (Download, Download all, Cancel and Change… of that section) |
| Find problems | `get_state`'s `problems` (the problems card), `get_problem_report` (the report a problem's Copy button copies), `read_log` (the app's log files: what it did, what failed, crashes with their backtrace) |
| Mend problems | `repair_print_problems` (the Repair buttons under the Preview step's "Check before printing"), `print_check_brief` (the brief its "Copy for AI" button copies) |
| Updates | `check_for_updates` (Help › About's Check for updates, and Settings › Check for updates automatically), `install_update` (the title bar's Update to the latest version button) |

"Search settings", at the top of the Prepare panel, shows only the
settings whose names match what is typed: "ra" shows the raft settings,
with the folds they are in opened and any setting behind a switch shown
with its switch. Each letter narrows the list. Names match as shown, in
English, and by common other words ("brim" finds Raft, "cure" finds
Exposure). A box whose title matches shows whole. With no exact match it
shows close matches for a typo, and says so. Matches are marked and can
be changed where they are. Cmd+F puts the cursor in the box (and
selects what is there), the up and down arrows move between matches,
Enter puts the cursor in the current one, and Esc clears the search,
which brings the panel back exactly as it was. A set of choices (the
support tools Select, Add and Remove) shows whole when one of them
matches, and a menu shows when one of its items does ("export" finds
"Preset actions"). The resin's settings are not searched yet (the empty
state has "Open Print settings").
`search_settings` with `query` types it for you (an empty query clears)
and returns `found`: each setting's `name` (as shown), `english`,
`boxes` (the boxes it is in), `matched` (`name`, `english`, `synonym`,
`box`, or `close` for a typo), `on_screen`, and its `control` (`id`,
`name`, `role`) for `set_value` or `click`; `close` is true when only close
matches were found, and `note` says when nothing was. `get_state` has the same as
`settings_search` while a search is shown.

The printer list (Printer list…, beside the printer profile list in
Settings, in the printer card's menu and in the first-run setup) shows
every printer the app knows, by maker, then your own printer profiles.
Each has our own drawing of that printer (the Saturn 4 Ultra and 16K, the Mighty Revo
16K MAX, 16K and 14K and the Mighty 8K) or of a resin printer of no make;
`find_printers` says which in each printer's `picture`. Its exact name, screen, pixel size, build volume and print
file, a status (Ready: printed on; Untested: set up from the maker's
published facts; Not supported yet, with why) and a Product page button.
Typing narrows it: every word must be in the printer's name, another name
of it or its file type, ignoring case and spaces ("revo max", "16k",
"prz"). Use this printer picks its printer profile and, unless unticked,
resin settings for it: the resin profile last used with that printer
(so going back to a printer brings back its resin exactly), else the
maker's recommended settings for it when the app has them (Elegoo's
ABS-Like Resin 3.0 Black for the Saturn 4 Ultra, Phrozen's Aqua 8K Resin
Gray for each Phrozen Revo); with neither, the resin stays.
While a built-in resin profile other than the maker's is in use,
unchanged, the printer and resin pickers also offer the maker's settings
("The maker recommends … for this printer." and Use the maker's
settings); your own profiles and changes not yet saved are never offered
over. `get_state`'s `resin_recommended` names them (`resin`, `in_use`,
and `note`: the maker's ranges, where they are from and what is not the
maker's), null when the app has none for the printer.
`find_printers` with `query` returns the same matches in the same order,
each with `name`, `brand`, `model`, `aliases`, `status` (and `reason`),
`pixels`, `pixel_um`, `build_volume_mm`, `file`, `profile`,
`product_page`, `picture` and `in_use`. `choose_printer` with `name` (any
of its names, any case) and `use_recommended_resin` (default true) uses
it; a printer not supported yet is refused with the reason.

A printer connected over the network that is not the printer chosen (its
screen, said by the printer, is another, or it does not take the chosen
printer's file type) cannot be sent to: a print file made for one does
not print right on the other. The printer card says "Connected: …" with
"Not the printer chosen: sending to it is blocked" under it (its details
say why, with Switch back to … at the top); the Export
box shows Send greyed out, why, and Switch back to … (a printer profile
that fits the connected printer, one used before first, with the resin
last used with it). `get_state`'s `network_printer` then has
`not_the_printer_chosen`: `connected`, `chosen`, `why` and
`switch_back_to` (click "Switch back to …", or `choose_printer` with that
name). A send asked for any other way is refused too.

### Now printing

While the network printer prints, the printer screen's big area (where the
3-D view is on the other screens) shows the print instead: the file's name
and its stage (Homing, Lowering, Exposing, Lifting, Pausing, Paused,
Stopping, Finishing), a big picture of what is printing (the printer's
own: a GOO file's 290 x 290 preview, which for a file sliced here is this
app's render, else the picture of its last print), the printer's live
camera, "Recording time-lapse" while the printer films it, the percent
done, layer N of M, the time gone and left, a progress bar, and Pause,
Resume and Stop. The camera starts by itself once a print; Stop camera
keeps it off for the rest of that print. On Windows the live camera isn't
offered yet: its buttons are greyed out, the camera section says "The live
camera isn't on Windows yet", and `get_state`'s `camera` is
`{"available": false, "why": …}`. Each button can be pressed only
when it applies (Pause while it exposes, lifts, lowers or homes; Resume
while it is paused; Stop until it ends), says why not when greyed, and
while the printer works on it shows "Pausing…", "Resuming…" or
"Stopping…", then what came of it ("Paused at layer 254.", or what the
printer said). Pause and Resume go at once; Stop asks "Stop this print?
It can't be resumed." (Stop print or Cancel). When the print ends the
view says "Finished · 2 h 14 m" or "Stopped" (with the layer it got to),
offers "See its time-lapse in Recordings" once the printer has made it,
and Done; after five minutes it goes back to the 3-D view by itself. The
side panel's Status then leaves the print and the camera to the view.

`get_state`'s `network_printer.now_printing` and `print_control` (action
`status`, the default) answer what the view shows: `file`, `stage`,
`layer`, `total_layers`, `percent`, `elapsed_s`, `left_s`,
`recording_time_lapse`, `camera_on`, `picture` (`shown`, `reading` or
`none`), `connected`, `controls` (`pause`, `resume`, `stop`: `enabled`,
or `why` not), `waiting_for` (a command the printer has not finished)
and `last_command` (`said`, `failed`). After a print ends, `ended`
(`outcome`: `finished`, `stopped` or `ended`; `took_s`, `layer`,
`total_layers`, `time_lapse`: `{ready: path}`, `"being_made"` or null)
until Done. With nothing printing, `print_control` answers
`printing: false`. `print_control` with `pause` or `resume` acts as the
button and answers once the printer has paused or resumed (or said no,
as an error). `stop` is refused unless `confirm` is true, which stands
for the person's yes to the question on screen; it answers once the print
has ended. `done` closes the summary. Clicking the buttons by name works
too, as for a person.

While a file goes to the network printer, the printer screen's Sending
section shows a progress bar reading "12.3 of 150.0 MB · 0.25 MB/s ·
9m 10s left" (speed over the last ten seconds) and Cancel.
`get_state`'s `network_printer.sending` gives the same: `phase`
(`preparing`, `sending`, `printer_checking`), `sent_bytes`,
`total_bytes`, `mb_per_s`, `seconds_left` and the bar's `text`. The file
goes in the documented 1 MiB pieces, one after another: the printer
takes them only in order and closes the connection after each. A piece
cut off by the network is sent again, up to three times; the printer's
MD5 check of the whole file catches anything else. The live camera
pauses while a file is sent (its video shares the printer's Wi-Fi) and
says "Camera paused while sending"; `get_state`'s `camera` has
`paused_while_sending: true` until it comes back on by itself.

### Printer recordings

With its time-lapse setting on, an ELEGOO SDCP printer (the Saturn 4
Ultra) films each print and keeps the video on its own storage: about 20
of them, replacing the oldest by itself. The printer screen's Recordings
section lists them in the printer's history order (newest first): the
print's picture and name, the date under it ("date unknown" when the
printer's clock gave none it can be trusted on), then the size and
length. Each row has Download (Resume after a cancel, Retry after a
failure, Cancel while it comes in, Show in Finder once saved). Download
all fetches every video not in the folder yet, skipping those already
there with the same name and size, with one progress bar and Cancel for
them all. Videos go to ~/Movies/OffGrid Slicer unless another folder is
picked with Change… (kept for next time). A download gathers in a hidden
`.name.mp4.part` file beside it and gets its name only when whole. A cut
connection resumes by itself, and a cancelled or failed one carries on
from there next time. A file of the same name is never replaced: the
video is saved as `name (2).mp4`. Nothing on the printer is deleted,
started or changed. With time-lapse off, the section says how to turn it
on. For a Phrozen printer it says that Phrozen keeps its videos in the
Phrozen GO app, which this app cannot reach.

`list_recordings` answers, once the history and the videos' sizes are
read (just after the app starts, it waits while the app looks for the
printer, then up to 15 seconds for the printer to answer, and says
`connecting` if it has not, as the list may then be incomplete), with
`printer`, `folder`, `time_lapse_on`, `printer_keeps_about`,
`still_being_made` and `recordings`. Each recording has `item`,
`print_file`, `task_id`, `saves_as`, `date` (null when unknown),
`length_s`, `size_bytes`, `state` and `on_printer_at`. The state is
`on_printer`, `partly_downloaded` (with `kept_bytes`, what its part file
keeps; Resume carries on), `waiting`, `downloading` (with `done_bytes`
and `total_bytes`), `downloaded` (with `saved_as`) or `failed` (with
`error`). The answer also has `download` while one runs, `note` for a
Phrozen printer and `time_lapse_note` when time-lapse is off.
`download_recording` takes `all: true`, a `name` (print file, `saves_as`
or task id, any case) or an `item`. `folder` (a full path) sets the
recordings folder first, `cancel: true` stops the running download, and
`wait` defaults to true. Waiting, it answers when the download ends, with
`saved`, `failed`, `not_downloaded` and `already_in_folder`.

Escape closes Print settings however it was opened, by mouse, keyboard or
`click`; a field being typed in or an open list takes the key first.

Errors and the plate's warnings (a model, or supports or a raft, outside
the printable area, models that may touch, suction cups) show on one card in the lower right
corner of the 3-D view, newest first. `get_state` lists them as
`problems`: each with its `kind` (`error`, `outside`, `touching` or
`suction_cups`), `status` (`problem` or `attention`), `text`, `when` (UTC),
and the names of its buttons. "Copy problem report" copies a detailed
report of the newest (the app version, macOS, screen, tool, printer and
resin profile names, each model, the slicing state, and the last warning
and error lines of today's log with its path); "Copy problem report 2" the
next, and so on. Just after a copy, that button's value is "Copied".
"Close problem" (and "Close problem 2" and so on) closes one: an error
until it happens again, a warning until it changes. Past three, the rest
are behind "N more" (`on_screen` is false for them).
`get_problem_report` gives the same report as text, `item` counting from
0, newest first.

The first time the app opens it shows its setup over the window, in the
window "Set up OffGrid Slicer" (Help > Welcome and setup shows it again).
`get_state` has it as `setup`: `step` (`welcome`, `printer_and_resin`,
`network`, `first_print`), `number` and `of`; on the network step also
`searching`, `searched` and `found` (each printer's name and address).
Its buttons are clicked by name in that window: "Get started", "Skip
setup", "Continue", "Back", "Look for my printer", "Use a USB stick
only", "Show me around", "Done" and "Open a model…"; the printer and resin
pickers are there as in the Prepare panel. "Look for my printer" makes
macOS ask the person whether the app may accept incoming network
connections (needed to send prints over Wi-Fi): ask the person before you
click it, and let them answer macOS's window themselves. The app's
keyboard shortcuts wait while the setup shows; Enter is the step's main
button and Escape skips the setup. Nothing looks for printers on the
network until the person has said yes there, or turned on Settings >
Look for printers at start.

Models left a while on plates never saved as a project (Settings >
Remind me to save) bring up a card in the lower left corner of the 3-D
view. Its buttons "Save project…", "Save lite project…" and "Not now" are
in the window "Not saved yet". When a model's file is saved again by
another program, a card in the same corner (under that one when both
show) lists each such model with "Reload" and "Ignore", in the window
"Model file changed".

`open_files` opens every file it can: a file that cannot be opened is
listed in its answer's `failed` (with a plain `reason` and a technical
`detail`) and named on the problems card, and the others come in. What a
reader read past (broken triangles left out, a cut-off file, an unknown
3MF unit read as millimeters, a file read by its contents rather than its
extension) is in `notes`. Files opened while an import runs are imported
after it (`queued`). An OBJ comes in as one model; the parts of a 3MF or glTF keep where the file puts them. A
project that cannot be opened leaves the plates as they were.

`save_project` with `lite` saves a lite project (File > Save lite
project…, Option+Cmd+S): models still as their files have them stay in
those files, and the project only points at them. Keep the files with the
project; it finds them where they were or beside it as they were.

Controls are found by the name a screen reader would read, such as
"2  Preview", "Position X" or "Mirror X", or by their place in the window.
Each name is used only once in a window. Where a check box or choice and
the number beside it share one label (such as "Join points closer than"),
`set_value` and `type_text` reach the field that takes a value, and a
control that is not greyed out comes before one that is. An id from
`get_controls` is made from the control's window, role and name, so it
keeps naming that control while sections open and notes come and go
around it; once the control is gone, a call with its id is refused with
"read get_controls again". (Of controls that share a name, or have none,
the id also counts which one it is.) A number field in `get_controls`
gives its lowest and highest allowed value as `min` and `max`. A menu
row is named by its words alone ("Save project", "Skeleton view"); the
keys that do the same, as the row shows them on its right, are its
`shortcut` ("Cmd+S"). A setting's `tip` holds the words of the card a
person sees on hovering it: the setting's name and one plain sentence on
what it does. Every setting has one: the Prepare and Supports panels,
the print settings window, Add shape and Batch (the tests
`every_setting_has_a_card` and `every_window_setting_has_a_card` keep it
so); where one card covers a row of fields (Position X and Y, Scale, a
printer's Resolution X and Y), each field's `tip` carries it.
`set_value` keeps to them as typing does: a value outside is set to the
nearest limit and the reply says so in `limited`; text is read as typing
it would be (a decimal comma too: "1,5" is 1.5), and text that is not a
number is refused. A turn is never cut: 450° is a full turn and a
quarter, so it becomes 90° (turns have no limit).
`set_model_placement` keeps to the same limits. Arguments of the wrong
type (text for a number, a number below a tool's minimum, a choice it
does not offer) are refused with what the tool takes, never taken as the
default. `save_project` saves only to a path ending in .rsproj. When a
name appears in two
windows, such as "Scale" in the main window and in Batch, the AI says which
window it means. While a menu is open, its items come first.

All of a project's plates show in the 3-D view at once: the current plate
as usual, the others beside it, dimmed. Everything else (selection,
supports, P, slicing, export, `get_state`) is about the current plate only.
`plates` lists them (number, name, models, supports, which is current, and
`drawn_at_mm`: where each one's middle is drawn from the current plate's),
`open`s one (`plate`, from 1), goes to the `next` or `previous` one, and
`show_all` frames every plate in the view: then `wait_until_idle` (the
view glides there, and the other plates' supports are drawn in the
background) and `screenshot`. A
person does the same by clicking a plate, a model on it or its label, or
with `]` and `[`, and Shift+F to see them all.

`move_to_plate` moves models to another plate (`plate`: its number, or
`"new"`; `models`: their ids, default the selection). They take their
supports, raft and holes along and keep their place, each set aside to the
nearest free spot where it would land on a model there or past the edge;
with no room for one, nothing moves and the error says so. That plate
becomes the current one with them selected, in one undo step. All plates
share the project's printer and resin settings. A person does the same by
dragging them onto that plate with the Move tool, from the model's
right-click Move to plate, with Shift+N (the next plate, or a new one
after the last), or by Cut on one plate and Paste on the other.

Each tab across the top of the window is a whole project: its plates,
models, supports, slices, undo steps and file. `tabs` lists them (number,
name, which is open, unsaved changes, project file) and opens, adds (at
most 8), renames, moves and closes them; closing a tab with unsaved
changes is refused unless `discard` is true, so the AI saves first with
`save_project`. `save_project` saves the open tab's project. `open_files`
opens a project in a tab of its own while the open tab has models
(`"projects": "new_tab"`), and models onto the open tab.

Support presets name every support setting at once: the support type,
the shape of new supports and the automatic-support settings. Light,
Medium and Heavy are built in and stay as they are; the person's own
presets are kept on this Mac, in `support-presets.json` in the settings
folder, and every tab shares them. `support_presets` does what the
"Support preset" box in Prepare does: without `action` it lists them,
with `in_use` (the preset the settings came from, or null) and
`modified` (the settings differ from it); `pick`, `reset`, `save_new`,
`update`, `rename` (`name` to `new_name`), `duplicate`, `delete`, `show`
(a preset's values), `export` (the person's presets to a `.json` file at
`path`, to share) and `import` (one comes in as "name (imported)" when the
person has a different one of that name). Picking a preset changes the
settings for new and automatic supports; supports on the plate stay.
`get_state` has the same `support_preset` (`in_use`, `modified`). In the
window, the box has "Preset" (the list, whose items are named "Preset
Light", "Preset Minis" and so on), "Reset support settings" and "Update preset" when
the settings were changed, "Save as new preset…" and "Preset actions"
(Duplicate…, Rename…, Delete…, Import presets…, Export preset…); a name
is typed in "Preset name" and confirmed with "Save preset", "Save copy"
or "Rename preset", and a deletion with "Delete preset". Import and
export there open a file window, answered with `answer_file_window`.

Two automatic-support settings limit where supports go, and presets keep
them (in `show`'s `values.auto`: `plate_only`, `painted_only`; presets
saved before them load with both off). Click their checkboxes in
Automatic supports by name. "Only supports that stand on the plate"
leaves out every support that would start on the model, and anything
standing on it. "Only where painted" keeps only supports whose tip is on
the area painted with Paint supports; a model with nothing painted gets
none. Either way, what was left out is listed under "left unsupported"
in the panel, naming the model and the setting.
The app remembers the settings and preset between launches, and a saved
project keeps them: opening it puts them back.

The right panel starts with the printer card (the printer's picture, as
in the printer list,
its name, the resin and the connected printer's state; clicking "Printer
and resin details" opens the printer and resin pickers), then the two
steps: "1  Prepare" (models and their supports) and "2  Preview" (slices
when it opens, then exports or sends). Each panel is a column of boxes:
white boxes hold settings, grey boxes hold facts to read ("Object
details", "Resin", "Print summary").

The Prepare panel reads in the order of the work, top to bottom:
"Prepare everything" (the whole step in one click), "Objects" (the list,
with the plate's height and print time under it), "Place and orient"
(position, rotation, scale, orientation, "Arrange", cutting, simplifying
and the object's details), "Hollow and drain holes", then the supports:
"Supports" (preset, type and shape), "Automatic supports", "Supports by
hand" (Select, Add and Remove, painting, islands, selected supports, tags,
what shows), "Bracing and plate grid" and "Raft"; then "Check and repair" (the
mesh repair, "Check supports", suction cups, build notes) and "Slice"
(the resin and "Next: Preview").

Changing an automatic-supports setting places the automatic supports
already on the plate again with it, once the pointer is up (supports
placed or changed by hand stay while "Keep supports placed by hand" is
on); one undo step undoes the change. "Bracing and plate grid" holds the
plate grid: points every "Plate grid spacing" mm from the plate's middle.
Automatic supports stand on them while "Snap automatic supports to the
grid" is on, and "Add support grid" puts a support at each one under a
flat underside of the selected model, in place of the grid it put there
before; a change to the spacing moves both at once. While snapping is on,
or the grid's controls are under the pointer or being edited, the grid
shows as lines on the plate in the 3-D view.

The "OffGrid Slicer" menu at the top left holds File, Edit, View and Help.
The left strip has "3D Printer", "Import", "Library", the tools, "More
tools" (which opens "Mirror tool", "Measure tool" and "Drain hole tool";
M still chooses Mirror) and, at its bottom, "Settings" (preferences,
language, backups, Print settings). A click on a name that is inside one
of these pop-outs fails with a note naming the button that opens it.

The Objects list in Prepare shows a small picture and the name of each
object: a click selects (with `"modifiers": ["shift"]` it adds), a double
click renames, "Hide <name>" and "Show <name>" hide and show it, and
"Sort A–Z" orders the list. The selected model's name also heads the
Object box; F2 or a double-click there renames it. "Home view" (or `press_key` `"alt+h"`) brings the camera
back to the starting angle, framing the plate and every model on it.

The quickest way through a plate is the shortcut a person would use. P
and Tab are the two ways to slice, and agents use them the same way:

- `press_key` `"p"` (or clicking "Prepare everything") starts over with the
  recommended settings: the support settings go back to the support preset
  in use (its built-in values when none is), the raft to the default one
  for every model, the hollowing settings to their defaults (every model
  solid again, its drain holes gone), and every model is oriented,
  supported afresh and arranged, then sliced on the Preview step. The
  printer and resin profiles, unsaved resin edits included, stay: they are
  the person's material. All of it is one undo step (`cmd+z` brings back
  the person's settings and plate), and the last message starts "Reset to
  recommended settings · Cmd+Z to undo". P on an empty plate, or while
  another task runs, only says why in the last message.
- `press_key` `"tab"` (or clicking "Next: Preview") slices with the
  settings exactly as they are, changing none of them, and shows Preview;
  a plate whose slice is current switches at once. Tab works from a
  number or text field just typed into too, keeping what was typed, so
  "type a raft thickness, press Tab" slices with that raft.

`"a"` arranges the plate from any step, tilting a model without supports
that fits the printer only tilted. `wait_until_idle` waits for any of them
to finish; `get_state` then shows the slice and anything the Preview step
warns about.

Tab switches between the Prepare and Preview steps (`press_key` `"tab"`,
as a person presses it; clicking "1  Prepare" or "2  Preview" does the
same). It does so while no window or menu is open, and no button has the
keyboard (a button Shift+Tab gave the keyboard to keeps Tab for moving to
the next control; Esc lets go of it). Opening Preview slices the plate when it
changed since its last slice, or was never sliced, with the same slicing
and progress as P; an unchanged plate keeps its slice at once. Changed
means anything the slicer reads: the models, supports and rafts, and the
printer, resin and image settings, whichever control, tool or window
changed them. Prepare is
for editing: nothing slices there. A slice still running when you go back
to Prepare goes on while the plate stays as it was (Preview then has it at
once) and is dropped as soon as the plate changes. `get_state`'s
`slice_state` says where it stands: `current`, `slicing`, `out_of_date`
(the plate or a setting changed since: Preview slices it again), `not_sliced`, `failed`
or `cancelled`. An out-of-date slice is never shown as the print: Preview
shows the whole model, without the layer bar, until the new slice is in.

The Preview step slices the plate whenever it changes, also with the side
panels hidden. Undo and redo back to a plate as it was sliced or saved
keep that slice and count as saved again (unless the printer, resin or
image settings changed since), and switching to another plate and back
keeps a plate's slice. A slice cancelled from the status bar is not an
error: the step offers "Slice again" (and slices again when it is opened
again), and `export_print_file` says so until then.

Everything is undoable (`undo`, or `press_key` with `cmd+z`; redo with
`undo` and `redo: true`, `cmd+shift+z` or, as on Windows, `ctrl+y`):
every change to the plates and every Prepare setting, by any control,
window or tool: the support, raft and hollowing settings, arranging, the
island check, repair and keeping hand-placed supports. A setting is a step
once it is made (a drag, or typing into a field, is one step when it
ends); everything P does is one step, each automatic step (auto-orient,
automatic supports, arranging) one. Selecting is no step, and a change
after an undo clears what there was to redo. Edit › Undo and Redo name the
step ("Undo Raft thickness"), as `undo` answers do; `undo` also says
whether the plate's slice is current again.

A plate where a model, a support or a raft reaches outside the printable
area (past an edge of the plate, or above the build height) is not sliced:
not by P, the Preview step, Export all plates or Batch, and
`export_print_file` refuses it with the reason. `get_state` then has
`outside`: the `models` (ids) outside, those `too_big` for the printer,
`supports_or_raft` (true when they reach past), the `sides` passed and
`not_sliced_because` (what to do); each such model is marked `"outside": true`.
The 3-D view marks the same sides red, and the problems card lists them.

Everything on the plate can be moved. Models move with
`set_model_placement` or by dragging the grips of the Move, Rotate and
Scale tools (T, R and S): Move's arrows (one axis each) and its square
(over the plate, X and Y together), Rotate's rings (about one axis;
Shift for 15° steps), Scale's handles (one axis, or all with Uniform on)
and its middle box (all axes). With one of these tools in hand,
`get_state` lists the `grips`, each with its `name` ("Move arrow X",
"Move square XY", "Rotate ring Z", "Scale handle Y", "Scale box (all
axes)") and the window point `at` to `drag` it from; `what_is_at` there
says `grip`. A drag that starts anywhere else, on a model too, turns the
view (right or middle drag pans, scroll zooms), as with no tool, and a
click on a model selects it; a click on a support selects the support and
puts the tool down (back to Select), so a support never ignores a click.
While a tool other than Select is in hand, a chip at the top left of the
3-D view names it ("Scale tool · Esc for Select"), and Skeleton view
(Space) has one too ("Skeleton view · Space to turn off"); clicking a chip
ends its mode, as Esc and Space do. Skeleton view ends by itself on the
other step. Letters and Space typed into a field are typed, never a tool
or a view; nor does a one-key shortcut act while something is dragged.
A one-letter shortcut a person presses with no field to type into runs
0.3 s after the key, when no other letter followed: letters that come
faster (two within 0.3 s) are a word, none of them runs, and the whole
word goes to the settings search. Keys pressed with `press_key` act at
once. `set_model_placement` with `"reset": true`
puts a model back as it was opened (its place, turn and size), as the
Object box's "Reset model" button (and the model's right-click menu) does
for every selected model; it is one undo step. "Reset rotation" and
"Reset scale" undo just the turn or the size.

The view pad (top right of the 3-D view: an X, Y and Z ball, a ring for
each opposite side) turns the view whatever tool is in hand: a click on a
ball or ring glides to look from that side, a drag on the pad turns the
view (with Shift held it snaps, when let go, to the nearest side, edge or
corner), a double-click or "Home view" goes home, "Turn around" (key 7)
looks from the opposite side and "Perspective or flat" (key 0) switches
the lens; none of them changes a model. All 26 ways of looking are
buttons to `click` by name: "Look from the top" (bottom, front, back,
left, right; keys 1 to 6), "Look from top front" for an edge and "Look
from top front right" for a corner. `get_state`'s `view_angle` gives the
camera's `yaw` and `pitch`, `perspective`, `upside_down` and
`looking_from`, the name of the one it looks from (or null). A support's tip or base moves
as it does for you: on the Prepare step the AI uses the Select tool,
clicks the support (or selects it with `select`), and drags that end;
Delete removes the selected supports; `get_supports` and `point_on_screen` show it
where the end is on screen. Dragging the tip moves where the support
touches the model: it slides over the surface, and the support is placed
there again the way a new one would be, leaning around the model to the
plate. Dragging the base moves it over the plate (or onto a model surface
below), keeping its shaft out of the model. With Option held, dragging
an end bends the support instead (the tip's angle, the base's height).
`move_support` does the same by world point: `tip` [x, y, z] goes to the
nearest model surface, `base` [x, y] onto the plate or [x, y, z] onto a
model. Each move is one undo step, and the answer has a `warning` when
the new place is poor, such as a surface facing up.
Supports are drawn the same way: with "Add supports", a `drag` across a
model draws a row, and Shift (`"modifiers": ["shift"]`) removes them
instead. `drag` takes a `pressure` from 0 to 1 to draw as a pen pressing
that hard, for "Pen pressure" (spacing, or light, medium and heavy
supports); without it a drag counts as a mouse, half pressure.
`get_supports` gives each support's `contact_diameter`, the size of its
tip, which tells light supports from heavy ones.
The shape fields under "Support type" ("Contact diameter", "Tip length",
"Contact depth", "Break point", "Foot break point", "Shaft diameter",
"Base diameter", "Adaptive base") change supports on the plate at once, as
`set_value` sets them: the selected supports; with none selected, every
support on the selected model(s); with no model selected either, every
support on the plate (and new ones in each case). Only the field changed
goes to each support; its other values stay. Each change that moves a
support is one undo step (one per drag or typed value).
A value past a field's limits is set to the limit (the control's minimum
and maximum): contact diameter up to the shaft diameter,
shaft diameter 0.3 mm up to the base diameter (at most 30 mm), tip length
1 to 15 mm, contact depth 0 to 10 mm, break points 0 to 3 mm, base
diameter up to 30 mm. A thinner shaft pulls the contact down with it, a
thinner base the shaft. Each support stops at its own limits, and the
status message says how many stopped lower.
Picking the type already shown ("Medium" again) puts its built-in values
back in the fields and on the supports they reach; with supports
selected, picking a type gives it to them. Select all and then a type gives every support that type.

Automatic supports also check how well they hold each model, and
"Check supports" (under the automatic supports) checks again after
supports are moved, added or removed by hand. `get_state`'s
`support_check` gives the result while `fresh` (until the plate
changes): for each model, `sound`, the places needing support with no
tip in reach (`out_of_reach`, the first 20, and `out_of_reach_count`),
islands longer than the tips under them hold (`islands_short_of_tips`;
one tip holds about 1.9 mm, two about 6.5 mm), and the peel's pull on
the tips (`peak_peel_n` on a whole layer, `peak_held_peel_n` on the
parts tips hold rather than the plate; `worst_tip_load.ratio` is the pull over what
the tips under a part hold, above 1 a tip may tear; `overloaded_layers`
counts layers past 1). A part the film pulls on that no tip holds at
all is in `unheld_parts` (`at_mm`, `area_mm2`, `pull_n`; lowest first),
not in the ratio: it comes off the supports, and the problems say
"nothing holds up N part(s) of it". The pull is an estimate for comparing layouts
(19 kPa of film pull, 5 MPa per mm² of tip contact), not a measurement
of any printer. Its `problems` show in the Supports panel and in the
Preview step's `print_problems`. Parts left in mid-air are found by
slicing, as before.
Where the check finds a part pulled harder than its tips hold (a gear
or ring of a mechanism printed in place, turned on its side, starts in
mid-air on a single tip), automatic supports add tips on that part's
undersides, steep ones too, until its tips hold twice the pull, then
check again; the notes say "N more tips under parts the film pulled
harder than their tips held". Those tips stand on the plate, or on the
same piece of the model: never on another piece across a gap, which
would join two moving parts. A part with no room for one keeps the
warning, which says "a part at N mm may tear off its supports … turn the
model, or add supports under it by hand".

Fewer supports where they are not needed: automatic placement rates every
tip by how much the model needs it, from 0 to 100 %: how close to what the
support check allows the model would come without it (a spot needing a tip
left that far from the next one, as a share of the most the check allows;
or the load on the part's other tips, as a share of what they are planned
to carry). An island's lowest point is always 100 %. "Keep tips needed
above" (0 % by default, which keeps every tip) leaves out the tips needed
less, lowest first, as long as no spot ends up further from a tip, and no
part's tips carry more, than that share of what the check allows (and
never worse than with every tip); islands' lowest points always stay, and
the support check must still pass, or every tip is kept. It is an undo
step and places automatic supports again. Under it, the panel says how
many tips were left out and how many were kept back and why. "Colour
supports by need" (a view option, off by default) colours each automatic
support from the plain support colour (needed little) to amber (needed
most), with the key beside it. `set_value` and `click` reach both by name;
`get_supports` gives each automatic support's `need_pct`, and
`get_state`'s `support_density` gives `keep_needed_above_pct`,
`colour_by_need` and, after a placement with a threshold, `last_placement`
(`above_pct`, `needed_less`, `left_out`, `kept_closest_to_a_spot`,
`kept_so_the_rest_hold`, `why_kept`).

"Check before printing" in the Preview step has a Repair button under
each problem it can mend, and "Repair all" when there are several:
"Remove copied supports" (supports standing exactly on another, which
look like one and print twice), "Fix supports through the model" (each
is routed again from its tip as a click there would route it; one with
no clear way down is removed) and "Add drain holes to the pockets"
(closed pockets and suction cups get a drain hole each). A repair is one
undo step. It says what it did, selects the supports it routed again and
outlines the removed ones on the model for a few seconds. A plate not
sliced because models, supports or a raft reach past its edge shows
"Arrange the plate (A)" under "Not sliced" when arranging would make
everything fit (a dry run of the arrange decides; it is never offered
when it would not help); it arranges the plate in one undo step, and the
plate is then sliced. When P is stopped before arranging, its message
ends "Press A to arrange it".
`repair_print_problems` does the same (`fixes`: `copied_supports`,
`through_model`, `pockets`, `arrange`; default every one that applies);
`get_state`'s `print_fixes` lists the problems that have one, with the
button's name. Deleting a support also deletes copies stacked exactly on
it, and the support tools add nothing where a support already stands.
"Copy for AI", under the checks, copies a brief for an AI assistant:
each problem as the card says it, which have a one-click fix (with its
`fixes` id), the settings behind them (printer and resin profiles,
layer height, bottom layers, raft, support preset, Inside), each
model's size and supports, and the tools that mend them. It names the
project and models only, never a file path. `print_check_brief` gives
the same text.

Each exported or sent print goes in the print journal (File › Print
journal…), kept on this computer only. An entry records the plate as
printed: each model's `fingerprint` (of the mesh as loaded), the
direction that faced the plate (`down`), its supports and how many stand
on the model, the support check's verdict when it was fresh, and the
support settings in use. `get_state`'s `print_journal` lists the newest
ten entries once the journal was opened or a print exported. To say how
a print went, open the journal and click the entry's controls by name:
its `row` then "Printed fine", "Partly failed" or "Failed", and for a
failure what went wrong ("Came off the plate", "Supports broke or let
go", "Stuck to the film", "The model cracked or split", "Something
else"); clicking a chosen one again clears it.

The resin settings open with Settings › Resin settings…, Cmd+R, or
"Resin settings…" on the Prepare panel (the Print settings window on its
"Resin settings" tab). "Layer height", "Exposure time", "Bottom exposure
time" and "Bottom layers" come first; `set_value` with
`"window": "Print settings"` changes them. "Advanced" opens the rest, such
as "Normal layers Exposure" or "Bottom layers Lift distance". The line
under "Resin profile" says where the values come from (the built-in
profile, your saved profile, or the print file or project they were taken
from) and how many were changed, and the button beside it ("Back to the
built-in values", "Back to the values from part.goo" and so on) undoes the
changes. `get_settings` with `"which": "resin"` reads every value.

Settings can change from a height up (a finer layer height for detail,
another exposure, a gentler lift, or another resin's settings). On the Preview step, with the layer shown,
"Change settings from this layer up" adds a change there and opens it
under "Changes by height" in the resin settings, where "Use a resin's
settings…" takes another resin's. `get_state` shows the resin's
`height_ranges`.

On the Preview step the view shows the print up to one layer. "Layer
bar" is the tall slider on the right edge of the 3-D view: its top is the
last layer and its bottom the first, and it shows the layer's number and
height beside its handle. `set_value` on "Layer bar" (from 1) moves it as
a person's drag does; a `drag` along it, or scrolling over it, works too.
The up and down arrow keys step one layer (Shift: 5), Page Up and Page
Down ten (Shift: 50), Home goes to the last layer and End to the first.
Under the bar, "Play" steps through the layers as they print ("Pause"
holds them; moving the bar stops playing there, so setting "Layer bar" to
1 ends at the first layer), "Speed 1×" goes to 2×, 4×, 8× and back, and
"Reset" brings back the whole sliced model. In the panel's Layers section,
"Layer" takes a typed layer number (Cmd+L puts the cursor there), and
"Print simulator" shows the print upside down in the printer. `get_state`
gives `current_layer` (from 0) and `get_layer_image` a layer's picture.

Drain holes are listed in `get_state` with the model they belong to
(`attached_to`) and a `drain_hole` entry: where the hole goes in
(`entry_mm`, and `entry_on_screen` when it is in sight), which way
(`inward`), `diameter_mm`, `depth_mm` and `square`. A hole in a hollowed
model that does not open its hollow inside also has a `problem`: `kind`
`short_of_hollow` (with `short_mm`, how much deeper it must go),
`misses_model` or `away_from_hollow`, and the `message` people see. The
Export checks list those holes too, and "Make hole 1 reach the hollow"
(and so on) deepens a short one. Under "Hollow and drain holes", "Each drain hole"
has "Hole 1 Width", "Hole 1 Depth" and "Hole 1 Square" (and so on) for
`set_value` and `click`. With "Place drain holes" on, a `drag` from a hole's
`entry_on_screen` slides it over its model. "Cut holes into the model"
makes them part of the model for good. "Remove hole 1" (and so on) removes
one hole. Clicking a hole on its selected model picks it (`picked` is true
in its `drain_hole`), and Delete then removes only that hole.

"Add drain holes automatically" replaces the model's drain holes with new
ones "Automatic hole diameter" wide, where they open into the vat: through
the floor of a model raised on supports, through a side when the model
stands on the plate. A hollowed model in `get_state` has `hollow`
(`cavity_mm3`, `wall_mm`, `infill`, and `walls_hold`, false while a new
size is being hollowed again) and `keep_solid`, the areas its hollowing
keeps solid (`center_mm`, `size_mm` across, `shape`). They undo, copy and
save with the model. `suction_cups` lists each pocket that traps resin:
`cup` (from 1), `model`, `largest_area_mm2` at `largest_at_mm`, `from_mm`,
`to_mm`, `closed`, and (for the first 10) `vent_button`, the button that
drills a drain hole into it ("Add drain hole to cup 1"; "Add drain holes to all 3 cups" does
them all).

With "Infill (struts inside)" on, the toggles "Pillars", "Lattice" and
"Dense lattice" pick the kind of strut (`click`). A person who hovers one
sees a card with that kind of strut turning inside a cut-open block; in
`get_controls` each toggle's `tip` carries the card's words, which say how
the three differ, and the "Infill (struts inside)" switch's `tip` says the
card shows all three side by side. A `screenshot` while the pointer rests
on one (`hover`) shows the card itself.

## Safety

- Only your user account can connect, and nothing outside your computer can
  reach the app. On a Mac it listens on `agent.sock` in its settings folder,
  which only you can open. When that folder's path is too long for a socket
  (more than 103 bytes), it listens at `offgrid-slicer-<number>.sock` in your
  own temporary folder instead. `offgrid-slicer mcp` finds it there, the
  status line says so, and `get_state.connection` gives the path with
  `short_path: true`. On Windows it listens on a port of 127.0.0.1
  only, and writes the port with a new random key to `agent.json` in its
  settings folder (`%APPDATA%\OffGrid Slicer`, which only you can read); a
  connection without the key is closed.
- Starting or stopping a print asks for confirmation in a window (Pause
  and Resume do not: they can be undone). An AI can answer that window as
  you can, and `print_control` stops a print only with `confirm: true`, so
  tell it whether it may print or stop.
- The AI cannot replace a file that is already there unless it asks to
  overwrite it.
- A file window that you opened yourself waits for you to answer; the AI is
  told so and cannot answer it.

## Updates

A release (installed from offgridevices.com/slicer) looks once a day on
GitHub for a newer release, while Settings › Check for updates
automatically is on. When there is one, "Update to the latest version"
shows at the right end of the title bar, and Help › About OffGrid Slicer
says so with an "Update and reopen" button. Either closes the app (asking
about unsaved changes first, as quitting does); as it exits, the installer
inside the app waits for it to end, puts the new release in its place and
opens it. If that fails, the old version opens again and says why. A
build made from the source folder never goes online: its check compares
with that folder.

`check_for_updates` looks now (or with `check: false` only reports) and
answers `kind` (release or source), `this_version`, and for a release
`automatic`, `last_checked_unix_s`, `newest`, `update_available`,
`could_not_check`, `can_update_itself` and `why_not`. `automatic` turns the
daily look on or off. `install_update` is the button: it answers
`closing: true` with the version, and the app (and this connection) then
closes.
