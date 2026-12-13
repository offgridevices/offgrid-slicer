#!/bin/sh
# Zip a built "OffGrid Slicer.app" for download, with its fingerprint and
# the small version list the installer and the website read.
# Usage: scripts/package-macos.sh APP OUT_DIR CHIPS
#   APP      the built app, e.g. "target/dist/work/OffGrid Slicer.app"
#   OUT_DIR  where the files go, laid out as GitHub Releases serves them
#            (https://github.com/<owner>/<repo>/releases/...):
#              OUT_DIR/download/v<name>/OffGrid-Slicer-macos-<chips>.zip
#              OUT_DIR/download/v<name>/OffGrid-Slicer-macos-<chips>.zip.sha256
#              OUT_DIR/download/v<name>/manifest.json   this release's list
#              OUT_DIR/download/v<name>/latest.json     the same, for releases/latest
#              OUT_DIR/latest/download/latest.json      what releases/latest gives
#              OUT_DIR/version.txt                      <name>, for the build server
#   CHIPS    universal (Apple silicon and Intel in one app), arm64 or x86_64
#
# <name> is the build's release name (CFBundleVersion: 0.1.0-57 for the
# 57th build of main); the GitHub release is tagged v<name>. The zip's
# name has no version in it, so .../releases/latest/download/
# OffGrid-Slicer-macos-universal.zip is always the newest.
#
# make release calls this after building; the installer's tests call it on
# a small stand-in app. It builds nothing and sends nothing anywhere.
#
# latest.json keeps each kind of Mac on one line ("macos-arm64": {...}),
# so the installer can read it with sed alone (no extra tools on a fresh
# Mac). Keep that shape if this file changes.
set -eu

if [ $# -ne 3 ]; then
  echo "Usage: scripts/package-macos.sh APP OUT_DIR universal|arm64|x86_64" >&2
  exit 2
fi
app=$1; out=$2; chips=$3
case "$chips" in
  universal) kinds="arm64 x86_64" ;;
  arm64 | x86_64) kinds=$chips ;;
  *) echo "CHIPS must be universal, arm64 or x86_64, not: $chips" >&2; exit 2 ;;
esac
plist="$app/Contents/Info.plist"
[ -f "$plist" ] || { echo "No app at: $app" >&2; exit 1; }

read_plist() {
  /usr/libexec/PlistBuddy -c "Print :$1" "$plist"
}
# The build's own release name (0.1.0-57 for a build of main), which the
# installer and the app's update check compare.
version=$(read_plist CFBundleVersion)
minimum=$(read_plist LSMinimumSystemVersion)
case "$version" in
  *[!0-9A-Za-z.+-]* | "") echo "Odd version in the app: '$version'" >&2; exit 1 ;;
esac

# The app must be whole and sealed before it is zipped.
/usr/bin/codesign --verify --deep --strict "$app"

# The program must hold the chips the name promises.
have=$(/usr/bin/lipo -archs "$app/Contents/MacOS/offgrid-slicer")
for k in $kinds; do
  case " $have " in
    *" $k "*) ;;
    *) echo "The app's program is for '$have', not $k as asked." >&2; exit 1 ;;
  esac
done

dir="$out/download/v$version"
name="OffGrid-Slicer-macos-$chips.zip"
mkdir -p "$dir" "$out/latest/download"
rm -f "$dir/$name" "$dir/$name.sha256"
# ditto zips an app the way Finder does: links, permissions and the
# signature survive, and the zip holds "OffGrid Slicer.app" at its top.
/usr/bin/ditto -c -k --sequesterRsrc --keepParent "$app" "$dir/$name"
sha=$(/usr/bin/shasum -a 256 "$dir/$name" | cut -d' ' -f1)
size=$(stat -f %z "$dir/$name")
printf '%s  %s\n' "$sha" "$name" > "$dir/$name.sha256"

commit=$(git rev-parse --short HEAD 2>/dev/null || echo unknown)
released=$(date -u +%Y-%m-%d)
{
  printf '{\n'
  printf '  "name": "OffGrid Slicer",\n'
  printf '  "version": "%s",\n' "$version"
  printf '  "tag": "v%s",\n' "$version"
  printf '  "released": "%s",\n' "$released"
  printf '  "commit": "%s",\n' "$commit"
  printf '  "minimum_macos": "%s",\n' "$minimum"
  printf '  "files": {\n'
  last=$(echo "$kinds" | awk '{print $NF}')
  for k in $kinds; do
    comma=,
    [ "$k" = "$last" ] && comma=
    printf '    "macos-%s": {"file": "%s", "sha256": "%s", "size": %s, "chips": "%s"}%s\n' \
      "$k" "$name" "$sha" "$size" "$chips" "$comma"
  done
  printf '  }\n'
  printf '}\n'
} > "$dir/manifest.json"
cp "$dir/manifest.json" "$dir/latest.json"
cp "$dir/manifest.json" "$out/latest/download/latest.json"
printf '%s\n' "$version" > "$out/version.txt"

echo "Packed OffGrid Slicer $version ($chips), $(( (size + 524288) / 1048576 )) MB:"
echo "  $dir/$name"
echo "  SHA-256 $sha"
