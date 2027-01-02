#!/bin/sh
# Build the desktop app and wrap it as "OffGrid Slicer.app" in target/release.
# Usage: scripts/bundle-macos.sh   (run from the repository root)
#
# make release uses these switches to wrap a program it built itself (both
# Mac chips joined in one file) somewhere else:
#   OFFGRID_SLICER_BINARY=file  wrap this program; build nothing
#   OFFGRID_SLICER_APP_OUT=dir  make the app here, not in target/release
#   OFFGRID_SLICER_INSTALLER=f  put installer f in Contents/Resources/install.sh
#                               (a release: its Update button runs it)
#   OFFGRID_SLICER_RELEASE=x    this build's own release name (CFBundleVersion),
#                               e.g. 0.1.0-57 for release run 57;
#                               the plain version from Cargo.toml by default
set -eu
. ./scripts/rust-env.sh
binary=${OFFGRID_SLICER_BINARY:-}
if [ -z "$binary" ]; then
  cargo build --offline --locked --release -p offgrid-slicer
  binary=target/release/offgrid-slicer
fi
app=${OFFGRID_SLICER_APP_OUT:-"target/release/OffGrid Slicer.app"}
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
mkdir -p "$app/Contents/MacOS"
# A new file rather than one copied over in place: macOS keeps a running
# file's signature in memory and kills a launch whose bytes no longer match.
rm -f "$app/Contents/MacOS/offgrid-slicer"
cp "$binary" "$app/Contents/MacOS/offgrid-slicer"
# The brand's type, Archivo, the app's one font, and its licence (SIL Open
# Font License, which allows sharing it with the app), from assets/fonts, or
# from the OffGrid brand folder when BRAND names one. The app reads them
# from Contents/Resources/fonts at start and uses its built-in fonts when
# it is not there.
brand_fonts=assets/fonts
if [ -n "${BRAND:-}" ] && [ -f "$BRAND/motion/kit/fonts/Archivo[wdth,wght].ttf" ]; then
  brand_fonts="$BRAND/motion/kit/fonts"
fi
fonts="$app/Contents/Resources/fonts"
rm -rf "$fonts"
if [ -f "$brand_fonts/Archivo[wdth,wght].ttf" ]; then
  mkdir -p "$fonts"
  for f in "$brand_fonts"/Archivo*.ttf "$brand_fonts"/OFL-Archivo.txt; do
    cp "$f" "$fonts/"
  done
else
  echo "Note: the OffGrid font was not found in $brand_fonts, so the app uses its built-in fonts."
fi
# The app's license (GPL-3.0-or-later) and the notices of the libraries it
# is built from (assets/licenses, made by `cargo run -p notices`), which
# their licenses ask every copy to carry.
mkdir -p "$app/Contents/Resources"
cp LICENSE "$app/Contents/Resources/LICENSE.txt"
cp assets/licenses/THIRD-PARTY-NOTICES.txt "$app/Contents/Resources/THIRD-PARTY-NOTICES.txt"
# The app's icon, from the pictures in assets/icon/AppIcon.iconset (one
# per size, the two smallest drawn simpler so they stay clear), made into
# an .icns with macOS's own iconutil. Without it the app has the plain icon.
# The plain 16 and 32 px pictures stay out: iconutil stores those two in an
# old format that macOS 27 draws shrunk on a grey tile (on screens that
# are not Retina). Without them macOS scales the others down.
icon_set="assets/icon/AppIcon.iconset"
mkdir -p "$app/Contents/Resources"
make_icon() {
  icon_tmp=$(mktemp -d) || return 1
  mkdir "$icon_tmp/AppIcon.iconset" &&
    cp "$icon_set"/*.png "$icon_tmp/AppIcon.iconset/" &&
    rm "$icon_tmp/AppIcon.iconset/icon_16x16.png" "$icon_tmp/AppIcon.iconset/icon_32x32.png" &&
    /usr/bin/iconutil -c icns "$icon_tmp/AppIcon.iconset" -o "$app/Contents/Resources/AppIcon.icns"
  icon_made=$?
  rm -rf "$icon_tmp"
  return $icon_made
}
icon_key=""
if make_icon; then
  icon_key="<key>CFBundleIconFile</key><string>AppIcon</string>"
fi
cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>OffGrid Slicer</string>
  <key>CFBundleDisplayName</key><string>OffGrid Slicer</string>
  <key>CFBundleIdentifier</key><string>local.offgrid-slicer</string>
  <key>CFBundleVersion</key><string>${OFFGRID_SLICER_RELEASE:-$version}</string>
  <key>CFBundleShortVersionString</key><string>${version}</string>
  <key>CFBundleExecutable</key><string>offgrid-slicer</string>
  ${icon_key}
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>LSMinimumSystemVersion</key><string>13.0</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSLocalNetworkUsageDescription</key><string>OffGrid Slicer finds your printer on the local network and sends print files to it.</string>
  <key>CFBundleDocumentTypes</key>
  <array>
    <dict>
      <key>CFBundleTypeName</key><string>3D model or project</string>
      <key>CFBundleTypeRole</key><string>Editor</string>
      <key>CFBundleTypeExtensions</key><array><string>stl</string><string>obj</string><string>3mf</string><string>rsproj</string></array>
    </dict>
  </array>
</dict>
</plist>
PLIST
if [ -n "${OFFGRID_SLICER_INSTALLER:-}" ]; then
  cp "$OFFGRID_SLICER_INSTALLER" "$app/Contents/Resources/install.sh"
else
  rm -f "$app/Contents/Resources/install.sh"
fi
# Seal the bundle with a local ad-hoc signature (no certificate, nothing
# sent anywhere): macOS refuses to launch a bundle whose binary is signed
# but whose bundle is not.
/usr/bin/codesign --force --sign - "$app"
echo "Built: $app"
