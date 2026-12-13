# Third-party Rust packages

Proposed 2026-12-04. Checked against the RustSec advisory database (commit 7720381, 2026-12-05): **0 known advisories** affect the versions used (every listed advisory is for an older version). Cargo verifies every download against the crates.io checksum recorded in Cargo.lock.

## Chosen directly

| Package | Why |
|---|---|
| eframe 0.38 (egui, wgpu, winit) | Window, controls, and GPU 3D view through Metal |
| rfd 0.18 | Native macOS open/save dialogs |
| rayon 1.12 | Spreading slicing and support work across CPU cores |
| serde 1 + serde_json 1 | Printer messages (JSON over WebSocket), settings, project files, glTF models |
| miniz_oxide 0.9 | Unzipping 3MF models and projects; zlib for print files and Creality Halot uploads (pure Rust) |
| skrifa 0.49 | Letter outlines for 3-D text. Already in the app as eframe's font reader (same version and features), so nothing new is downloaded or built |
| objc2-video-toolbox, objc2-core-media, objc2-core-video 0.3.2 | Live printer camera: Apple's built-in hardware H.264 decoder (VideoToolbox), so viewing costs little CPU. Bindings from the objc2 project (same maintainers as the objc2 crates already used), no build scripts, minimal features, macOS only |
| objc2, objc2-foundation (0.6.5, 0.3.2) | Opening models from Finder (double-click, Open With, the Dock icon): macOS sends these as an "open documents" event. objc2-foundation also gives the time zone, so a resin profile proven by a print carries the local date. Already part of the windowing library at these versions, so nothing new is downloaded; minimal features, macOS only |
| objc2-app-kit 0.3.2 | Pen pressure from a graphics tablet when drawing supports: macOS puts it on the current mouse event, which the windowing library does not pass on. Already part of the windowing library at this version with these features (NSApplication, NSEvent), so nothing new is downloaded or built; added 2026-12-06. macOS only |
| rustix 1.1.6 | Printing over USB: setting up the printer's serial port (speed, 8 data bits, flow control) through a safe API, so the app has no unsafe code for it. Only its file, terminal and (for tests) pseudo-terminal parts are switched on. Unix only |
| core-graphics 0.23.2 | Printing over USB: listing the displays with their sizes, to pick the printer's screen. Already part of the windowing library at this version, so nothing new is downloaded. macOS only |
| log 0.4.35 | Messages for the app's log files (Settings › Logs), from the app and its printer and camera parts; the app writes the files itself. Already in the app through the windowing library at this version, so nothing new is downloaded; only its `std` part is switched on; added 2026-12-06 |
| getrandom 0.4.3 | Random numbers from the operating system (printer connection IDs, the agent key on Windows). Replaces reading `/dev/urandom`, which Windows does not have. No optional parts switched on; added 2026-12-08 |
| windows-sys 0.61.2 | Windows only: Microsoft's own bindings to Windows' functions, used in one small file (`crates/rs-windows/src/win.rs`) for USB serial ports, removable drives, keeping the PC awake during a USB print and the time zone. Already part of the windowing library on Windows at this version, so nothing new is downloaded; only those six areas are switched on; added 2026-12-08 |
| embed-resource 3.0.12 | Windows builds only, at build time (nothing of it is in the app): puts the icon, name and version inside `offgrid-slicer.exe` with Microsoft's resource compiler, so File Explorer, the taskbar and Alt+Tab show them. Brings toml, vswhom (finds the C++ build tools) and winreg (on windows-sys, already here); added 2026-12-13 |

## Everything they pull in on Apple Silicon Macs (158 packages)

```
accesskit v0.25.2
adler2 v2.0.1
ahash v0.8.15
arrayvec v0.7.9
autocfg v1.5.1
bit-set v0.10.0
bit-vec v0.9.1
bitflags v1.3.2
bitflags v2.13.2
block2 v0.5.1
block2 v0.6.2
bytemuck v1.25.2
bytemuck_derive v1.12.1
byteorder-lite v0.1.0
cfg-if v1.0.5
cfg_aliases v0.2.2
codespan-reporting v0.13.1
color v0.3.3
core-foundation v0.9.4
core-foundation-sys v0.8.7
core-graphics v0.23.2
core-graphics-types v0.1.3
crc32fast v1.5.6
crossbeam-deque v0.8.8
crossbeam-epoch v0.9.21
crossbeam-utils v0.8.23
cursor-icon v1.2.0
dispatch v0.2.0
dispatch2 v0.3.1
document-features v0.2.12
dpi v0.1.2
ecolor v0.38.0
eframe v0.38.0
egui v0.38.0
egui-wgpu v0.38.0
egui-winit v0.38.0
either v1.19.0
emath v0.38.0
epaint v0.38.0
epaint_default_fonts v0.38.0
equivalent v1.0.3
errno v0.3.15
euclid v0.22.14
fdeflate v0.3.7
fearless_simd v1.3.0
fearless_simd_macros v0.1.0
flate2 v1.1.11
foldhash v0.2.0
font-types v0.12.7
foreign-types v0.5.0
foreign-types-macros v0.2.4
foreign-types-shared v0.3.1
getrandom v0.4.3
guillotiere v0.7.0
half v2.7.1
harfrust v0.15.0
hashbrown v0.17.2
image v0.25.10
indexmap v2.14.2
itertools v0.15.0
itoa v1.0.19
kurbo v0.13.1
libc v0.2.191
libloading v0.8.9
libm v0.2.16
linebender_resource_handle v0.1.1
litrs v1.1.0
lock_api v0.4.14
log v0.4.35
memchr v2.8.3
miniz_oxide v0.8.9
miniz_oxide v0.9.1
moxcms v0.8.1
naga v30.0.2
naga-types v30.0.2
nohash-hasher v0.2.0
num-traits v0.2.19
objc-sys v0.3.5
objc2 v0.5.3
objc2 v0.6.5
objc2-app-kit v0.2.2
objc2-app-kit v0.3.2
objc2-core-foundation v0.3.2
objc2-core-graphics v0.3.2
objc2-core-media v0.3.2
objc2-core-video v0.3.2
objc2-encode v4.1.0
objc2-foundation v0.2.2
objc2-foundation v0.3.2
objc2-metal v0.3.2
objc2-quartz-core v0.3.2
objc2-uniform-type-identifiers v0.3.2
objc2-video-toolbox v0.3.2
once_cell v1.21.4
parking_lot v0.12.5
parking_lot_core v0.9.12
peniko v0.6.1
pin-project-lite v0.2.19
png v0.18.1
pollster v1.0.3
polycool v0.4.0
proc-macro2 v1.0.107
profiling v1.0.18
pxfm v0.1.30
quote v1.0.47
raw-window-handle v0.6.2
raw-window-metal v1.1.0
rayon v1.12.0
rayon-core v1.13.0
read-fonts v0.46.0
rfd v0.18.0
rustc-hash v1.1.0
rustc-hash v2.1.4
rustix v1.1.6
scopeguard v1.2.0
self_cell v1.3.0
serde v1.0.229
serde_core v1.0.229
serde_derive v1.0.229
serde_json v1.0.154
simd-adler32 v0.3.10
skrifa v0.49.0
smallvec v1.16.6
smol_str v0.2.2
stable_deref_trait v1.2.1
static_assertions v1.1.0
syn v2.0.119
syn v3.0.10
synstructure v0.14.0
thiserror v2.0.21
thiserror-impl v2.0.21
tracing v0.1.44
tracing-core v0.1.36
type-map v0.5.1
unicode-general-category v1.1.0
unicode-ident v1.0.27
unicode-properties v0.1.5
unicode-segmentation v1.13.3
unicode-width v0.2.3
uuid v1.29.3
vello_common v0.4.0
vello_cpu v0.4.0
version_check v0.9.5
web-time v1.1.0
wgpu v30.0.2
wgpu-core v30.0.2
wgpu-core-deps-apple v30.0.2
wgpu-hal v30.0.2
wgpu-naga-bridge v30.0.2
wgpu-types v30.0.2
winit v0.30.13
yoke v0.8.4
yoke-derive v0.8.4
zerocopy v0.8.66
zerocopy-derive v0.8.66
zerofrom v0.1.8
zerofrom-derive v0.1.8
zmij v1.0.23
```
