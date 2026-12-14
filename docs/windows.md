# OffGrid Slicer on Windows

What works on Windows, how it's checked, and what is still untested.
Windows 10 or 11, 64-bit, on Intel or AMD.

## How it's checked

`.github/workflows/windows.yml` runs on a real Windows PC (Blacksmith's
2-vCPU Windows Server runner), only when started by hand (Actions ›
Windows › Run workflow). It checks what only Windows can prove:

1. builds the app (release);
2. opens the built app in a scratch settings folder and checks, through its
   agent connection, that it answers, loads a 20 mm cube and gives a
   screenshot (`scripts/smoke-windows.ps1`);
3. packs the zip people would download (`scripts/package-windows.ps1`);
4. serves that zip from a pretend web site on the same PC and checks that
   the installer installs it, updates over it, refuses a download with the
   wrong fingerprint, and uninstalls it (`scripts/test-installer-windows.ps1`);
5. runs the libraries' tests and clippy;
6. if "Windows app tests" is ticked, the app's Windows-only tests: updating,
   the Windows fonts, the camera message.

The app's 600-odd window tests run on the Mac only: CI's PC has no graphics
card, so every frame there is drawn by Windows' software renderer
("Microsoft Basic Render Driver"), correctly but far too slowly for all of
them.

A run stops at 60 minutes (at most 120 of Blacksmith's free minutes). Each
step has its own time limit, and the builds are kept for the next run even
when a step fails or runs out of time, so a first, cold run that stops
part-way is carried on by the next one. The zip, the screenshot, the app's
log and the test output are kept on the run's page for 14 days.

From a Mac, `make check-windows` checks that the code compiles for Windows
(no Windows needed).

## Building and packing on a Windows PC

In the repository folder, in Command Prompt:

| Command | What it does |
|---|---|
| `make install` | Build, install for you in `%LOCALAPPDATA%\Programs\OffGrid Slicer`, add it to the Start menu, open it |
| `make build` | Build only (`target\release\offgrid-slicer.exe`) |
| `make package` | Build, then pack `target\dist\download\v<version>\OffGrid-Slicer-windows-x86_64.zip` with its SHA-256 and its line for the version list |
| `make check` | Formatting, clippy and every test |
| `make uninstall` | Remove the installed app (your settings stay) |

The zip holds one folder, `OffGrid Slicer`, laid out as an installed app:
`offgrid-slicer.exe` (with its icon, name and version inside),
`offgrid-slicer.ico`, `fonts\`, `version.txt`, `LICENSE.txt` and
`THIRD-PARTY-NOTICES.txt` (see [install.md](install.md#licence)), `install.ps1` (the
installer the app updates itself with) and `uninstall.ps1` (what Settings ›
Apps › Installed apps runs).

## The one-line installer

```
powershell -ExecutionPolicy Bypass -c "irm https://offgridevices.com/slicer/install.ps1 | iex"
```

`site/install.ps1` is the Windows twin of `site/install.sh`. It checks the
PC, reads the newest release's `latest.json`, downloads the zip and refuses
it unless its size and SHA-256 match, installs it for this user (no
administrator needed), adds the Start menu and Installed apps entries, and
opens the app. If anything fails, the old copy is put back.

Each release carries it as `install.ps1` (with the release's own address
written in by `publish-github.sh`), where
offgridevices.com/slicer/install.ps1 sends people, as it does for
`install.sh`. Until a release has a Windows zip, it says that version
isn't available for Windows yet. Adding the Windows zip to the releases
waits for a decision.

It stays plain ASCII with no byte-order mark: `irm` reads a GitHub download
without knowing its encoding. `make test-installer` on a Mac checks that.
The Windows workflow runs it on Windows, both as a file and as the pasted
one line (`irm … | iex`, options as `OFFGRID_SLICER_*` settings).

## What is the same as on a Mac

Everything a person or an agent can do in the window: models, supports,
hollowing, slicing, Wi-Fi printers (finding them, sending, Now printing,
history), USB sticks (saving and ejecting) and USB printers on COM ports,
settings, the problems card, the agent connection (`docs/agents.md`: a port
on 127.0.0.1 with a key in `%APPDATA%\OffGrid Slicer\agent.json`), and
updates from inside the app. Settings live in `%APPDATA%\OffGrid Slicer`,
logs in `%LOCALAPPDATA%\OffGrid Slicer\Logs`. Words are set in Segoe UI
Variable (Windows 11) or Segoe UI (Windows 10).

## What is different on Windows

- **The printer's live camera** isn't there yet: its buttons are greyed out
  and the camera section says "The live camera isn't on Windows yet". It
  needs an H.264 video decoder on Windows (a later decision).
- **SpaceMouse** and **graphics-tablet pen pressure** are Mac-only.
- **The printer-screen list** (showing layers on a USB printer's screen)
  shows "Screen 1" to "Screen 4" without sizes.
- **Desktop notifications** are Mac-only; the status line and Pushover still
  tell.

## Still untested on Windows

These have only been compile-checked or run on CI's PC, never on a real
Windows PC with a person at it:

- a real graphics card, high-DPI screens and window scaling;
- a Wi-Fi printer on the network (Windows Firewall asks the first time) and
  a USB printer on a COM port;
- saving to and ejecting a USB stick;
- double-clicking a model to open it, and "Open with";
- the Update button end to end against a published release (the parts are
  tested: the update check, and the installer run that waits, replaces the
  app and opens it again);
- ARM Windows PCs.
