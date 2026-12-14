# OffGrid Slicer

A free, open-source resin (MSLA) slicer for Mac and Windows, written in Rust: open a
model, add supports, hollow it, slice it and send it to the printer.

## Get the folder

On GitHub, press **Code**, then **Download ZIP**, and unzip it (on
Windows: right-click the zip, **Properties**, tick **Unblock**, **OK**,
then **Extract All**).

## Install or update on a Mac

Open Terminal, go to the folder (type `cd `, drag the folder onto the
window, press Return), then run:

```bash
make install
```

The first time:

- If macOS offers to install "command line developer tools", click
  **Install**, wait, then run `make install` again. They come from Apple.
- It asks before downloading Rust (about 1.5 GB) into the folder's own
  `.tools` folder. Answer `y`. Nothing else on the Mac is installed or
  changed; Homebrew is not needed.
- The first build takes 5 to 15 minutes. Later ones are quicker.

Then the app is in Applications and opens. To update, get the newer folder
and run `make install` again (quit OffGrid Slicer first). If a step fails, it
stops and shows what went wrong, with how to copy it: paste it to Claude to
fix it. You can also ask Claude to run `make install` for you.

## Install or update on Windows

Open the folder in File Explorer, click the address bar, type `cmd` and
press Enter. In the window that opens, run:

```bat
make install
```

(Or double-click `install.cmd`. In PowerShell, type `.\make install`.)

The first time:

- It asks before installing Microsoft's free C++ build tools (3 to 6 GB),
  which Rust needs on Windows. Answer `y`, and allow the installer when
  Windows asks.
- It asks before downloading Rust (about 1.5 GB) into the folder's own
  `.tools` folder. Answer `y`.
- The first build takes 10 to 30 minutes.
- It asks whether to add OffGrid Slicer to the desktop and to "Open with"
  for 3D models.
- When the app first looks for printers, Windows asks whether it may use
  your network: allow **Private networks**.

Then OffGrid Slicer is in the Start menu and opens. To remove it, run
`make uninstall` (your settings stay). `make package` packs the zip for
other PCs. What works on Windows, and what is still untested, is in
[docs/windows.md](docs/windows.md).

## Other commands

| Command | What it does |
|---|---|
| `make install` | Build, put the app in Applications and open it |
| `make install CHECK=1` | The same, after formatting, clippy and every test |
| `make check-windows` | Clippy for Windows, from a Mac |
| `make run` | Build the app and open it from the project folder, without installing |
| `make build` | Build the app into `target/release/OffGrid Slicer.app` |
| `make check` | Formatting, clippy and every test, without building the app |
| `make test` | Every test |

The `rs` command-line tool slices, inspects and sends print files without
the app: `. scripts/rust-env.sh`, then `cargo run --release --bin rs` with
no arguments lists its commands. Commands never overwrite an existing file.

## Guides

- [Adding a printer](docs/printers.md)
- [Letting an AI assistant use the app](docs/agents.md)
- [Third-party libraries and why each is used](docs/dependencies.md)
- [How installing works](docs/install.md)

## Project layout

| Folder | What it holds |
|---|---|
| `apps/offgrid-slicer` | The desktop app |
| `apps/rs-cli` | The `rs` command-line tool |
| `crates/rs-core` | Printer and resin profiles, layer planning, exposure and motion rules |
| `crates/rs-formats` | Print file readers and writers (GOO, CTB, PWMX, SL1 and others) |
| `crates/rs-mesh` | Models: repair, cutting, simple shapes |
| `crates/rs-scene` | The plate's objects and supports, and project files |
| `crates/rs-supports`, `crates/rs-orient` | Automatic supports, orientation and arranging |
| `crates/rs-hollow` | Hollowing, infill, drain holes and suction cups |
| `crates/rs-slice`, `crates/rs-raster`, `crates/rs-engine` | Slicing: models to layer outlines to layer images to a print file |
| `crates/rs-printer`, `crates/rs-camera` | Finding printers, sending files, print status, the printer camera |
| `crates/rs-open-files`, `crates/rs-spacemouse` | Files opened from Finder, 3D mouse input |
| `tools/` | Helpers for the translations and the printer drawings |

## License

OffGrid Slicer is free software: you can redistribute it and/or modify it
under the terms of the GNU General Public License as published by the Free
Software Foundation, either version 3 of the License, or (at your option)
any later version. It is distributed in the hope that it will be useful,
but without any warranty; see [LICENSE](LICENSE) for the full text.

The bundled font, Archivo, is under the SIL Open Font License
([assets/fonts/OFL-Archivo.txt](assets/fonts/OFL-Archivo.txt)). The Rust
libraries the app uses keep their own licenses (MIT, Apache-2.0 and
similar; see [docs/dependencies.md](docs/dependencies.md)).
