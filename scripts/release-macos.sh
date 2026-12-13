#!/bin/sh
# make release: build OffGrid Slicer for other people's Macs and pack it
# in target/dist, laid out as GitHub Releases serves it (see
# scripts/package-macos.sh). Nothing is uploaded: the build server publishes
# with scripts/publish-github.sh.
#
# One app for both kinds of Mac (Apple silicon and Intel) when Rust's
# Intel-Mac library is here (rustup target add x86_64-apple-darwin, about
# 30 MB, once); otherwise an Apple silicon app, and it says so.
#
# This is a full release build: it takes a while.
# Each build is named <Cargo.toml version>-<build number> (the build
# server sets OFFGRID_SLICER_RELEASE); a local build is just the version.
set -eu
cd "$(dirname "$0")/.."
. ./scripts/rust-env.sh

host=$(rustc -vV | sed -n 's/^host: //p')
if [ "$host" != aarch64-apple-darwin ]; then
  echo "make release runs on an Apple silicon Mac (this one is $host)." >&2
  exit 1
fi
intel=0
if rustup target list --installed 2>/dev/null | grep -qx x86_64-apple-darwin; then
  intel=1
fi

# What the app knows about itself as a release (apps/offgrid-slicer/src/
# updates.rs): its own name, and where releases are published, so it can
# look once a day for a newer one and update itself. The build server sets
# OFFGRID_SLICER_RELEASE (0.1.0-57) and GITHUB_REPOSITORY; a release built
# here is just the version, from this repository's public home.
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
OFFGRID_SLICER_RELEASE=${OFFGRID_SLICER_RELEASE:-$version}
OFFGRID_SLICER_RELEASES_URL=${OFFGRID_SLICER_RELEASES_URL:-https://github.com/${GITHUB_REPOSITORY:-offgridevices/offgrid-slicer}/releases}
case "$OFFGRID_SLICER_RELEASES_URL" in
  https://*) ;;
  *) echo "OFFGRID_SLICER_RELEASES_URL must start with https://" >&2; exit 1 ;;
esac
export OFFGRID_SLICER_RELEASE OFFGRID_SLICER_RELEASES_URL
echo "Release $OFFGRID_SLICER_RELEASE, updates from $OFFGRID_SLICER_RELEASES_URL"
echo "[1/4] Building for Apple silicon"
cargo build --offline --locked --release -p offgrid-slicer
if [ "$intel" = 1 ]; then
  echo "[2/4] Building for Intel Macs"
  cargo build --offline --locked --release -p offgrid-slicer --target x86_64-apple-darwin
else
  echo "[2/4] Intel Macs: skipped (Rust's x86_64-apple-darwin library is not here)."
  echo "      The app will run on Apple silicon Macs only."
fi

echo "[3/4] Making the app"
work=target/dist/work
rm -rf "$work"
mkdir -p "$work"
if [ "$intel" = 1 ]; then
  /usr/bin/lipo -create -output "$work/offgrid-slicer" \
    target/release/offgrid-slicer target/x86_64-apple-darwin/release/offgrid-slicer
  chips=universal
else
  cp target/release/offgrid-slicer "$work/offgrid-slicer"
  chips=arm64
fi
# The build keeps line-level debug notes in the program (for our own crash
# reports); the copy people download goes without them. The full program
# stays in target/dist/work for reading a crash report later.
cp "$work/offgrid-slicer" "$work/offgrid-slicer.full"
/usr/bin/strip -S "$work/offgrid-slicer"
# The installer goes inside the app, for its Update button, with this
# release's address written in.
sed "s#^RELEASES=\".*\"\$#RELEASES=\"$OFFGRID_SLICER_RELEASES_URL\"#" site/install.sh > "$work/install.sh"
grep -qx "RELEASES=\"$OFFGRID_SLICER_RELEASES_URL\"" "$work/install.sh"
sh -n "$work/install.sh"
OFFGRID_SLICER_BINARY="$work/offgrid-slicer" \
  OFFGRID_SLICER_APP_OUT="$work/OffGrid Slicer.app" \
  OFFGRID_SLICER_INSTALLER="$work/install.sh" \
  sh scripts/bundle-macos.sh

# ---- Apple signing goes here, later -----------------------------------------
# Today the app is sealed ad hoc by bundle-macos.sh (no Apple account). With
# an Apple Developer ID (USD 99 a year), this is where it is signed and
# notarized, before it is zipped:
#   codesign --force --options runtime --timestamp \
#     --sign "Developer ID Application: <name> (<team id>)" "$work/OffGrid Slicer.app"
#   ditto -c -k --keepParent "$work/OffGrid Slicer.app" "$work/notarize.zip"
#   xcrun notarytool submit "$work/notarize.zip" --keychain-profile offgrid --wait
#   xcrun stapler staple "$work/OffGrid Slicer.app"
# The installer and the web page need no change for it.
# ------------------------------------------------------------------------------

echo "[4/4] Packing it for download"
sh scripts/package-macos.sh "$work/OffGrid Slicer.app" target/dist "$chips"
echo "Not uploaded anywhere. To try the installer against it: make test-installer"
