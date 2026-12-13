#!/bin/sh
# Publish the release in target/dist (from make release) on this
# repository's GitHub Releases page, where the one-line installer and the
# website get it. The build server runs this after each build of main.
#
#   GH_TOKEN=... GITHUB_REPOSITORY=owner/repo sh scripts/publish-github.sh
#   DRY_RUN=1 GITHUB_REPOSITORY=owner/repo sh scripts/publish-github.sh
#
# The release is tagged v<name> (v0.1.0-57) and holds the zip, its
# fingerprint, manifest.json, latest.json, install.sh and install.ps1 (the
# Windows one; until a release has a Windows zip it says Windows isn't
# available yet). It is made as a
# draft with every file, and only then published and marked "latest", so
# releases/latest never points at a release still missing a file.
# Needs gh (GitHub's own command; already on GitHub's build machines).
set -eu
cd "$(dirname "$0")/.."

repo=${GITHUB_REPOSITORY:?GITHUB_REPOSITORY (owner/repo) is not set}
case "$repo" in
  */*) ;;
  *) echo "GITHUB_REPOSITORY must look like owner/repo, not: $repo" >&2; exit 2 ;;
esac
[ -f target/dist/version.txt ] || { echo "No target/dist/version.txt: run make release first." >&2; exit 1; }
version=$(cat target/dist/version.txt)
tag="v$version"
dir="target/dist/download/$tag"
[ -f "$dir/latest.json" ] || { echo "No $dir/latest.json" >&2; exit 1; }

# The installer, with this repository's releases address written in, so
# a fork or a moved repository installs its own builds.
out=target/dist/publish
mkdir -p "$out"
releases="https://github.com/$repo/releases"
sed "s#^RELEASES=\".*\"\$#RELEASES=\"$releases\"#" site/install.sh > "$out/install.sh"
grep -qx "RELEASES=\"$releases\"" "$out/install.sh" || { echo "Could not write the releases address into install.sh" >&2; exit 1; }
sh -n "$out/install.sh"
# The same for Windows: its line is   $releases = '<address>'
sed "s#^\\( *\\\$releases = \\)'[^']*'\$#\\1'$releases'#" site/install.ps1 > "$out/install.ps1"
grep -qx " *\\\$releases = '$releases'" "$out/install.ps1" || { echo "Could not write the releases address into install.ps1" >&2; exit 1; }

set -- "$dir"/*.zip "$dir"/*.zip.sha256 "$dir/manifest.json" "$dir/latest.json" "$out/install.sh" "$out/install.ps1"
commit=$(git rev-parse --short HEAD 2>/dev/null || echo unknown)
notes="OffGrid Slicer $version, built from $commit on main.

Install or update on a Mac (macOS 13 or newer):

    curl -fsSL https://offgridevices.com/slicer/install.sh | sh

Or download OffGrid-Slicer-macos-*.zip below; its SHA-256 is in the .sha256 file."

if [ "${DRY_RUN:-}" = 1 ]; then
  echo "Would make release $tag on $repo (a draft first) with:"
  for f in "$@"; do echo "  $f"; done
  echo "then publish it and mark it latest."
  exit 0
fi
command -v gh >/dev/null || { echo "The gh command is not here." >&2; exit 1; }
gh release create "$tag" "$@" --repo "$repo" --draft \
  --title "OffGrid Slicer $version" --notes "$notes" \
  ${GITHUB_SHA:+--target "$GITHUB_SHA"}
gh release edit "$tag" --repo "$repo" --draft=false --latest
echo "Published OffGrid Slicer $version: $releases/tag/$tag"
