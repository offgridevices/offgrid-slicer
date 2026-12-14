#!/bin/sh
# Publish the release in target/dist (from make release) on this
# repository's GitHub Releases page, where the one-line installer and the
# website get it. The build server runs this at the end of each release run.
#
#   GH_TOKEN=... GITHUB_REPOSITORY=owner/repo sh scripts/publish-github.sh
#   DRY_RUN=1 GITHUB_REPOSITORY=owner/repo sh scripts/publish-github.sh
#
# The release is tagged v<name> (v0.1.0-57) and holds the Mac zip and,
# when the Windows build's files are beside it (windows.json, from
# package-windows.ps1), the Windows zip, each with its fingerprint;
# manifest.json and latest.json listing them all; install.sh and
# install.ps1. It is made as a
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

# The version list: the Macs' lines (package-macos.sh), and the Windows
# line when there is one, each on one line, so install.sh still reads it
# with sed and install.ps1 as JSON.
win="$dir/windows.json"
if [ -f "$win" ]; then
  add=$(sed 's/[[:space:]]*$//' "$win")
  case "$add" in
    *'"windows-'*'"sha256"'*) ;;
    *) echo "$win isn't a version list line: $add" >&2; exit 1 ;;
  esac
  for f in manifest.json latest.json; do
    awk -v add="$add" '
      $0 == "  }" && !done { print prev ","; print add; prev = $0; done = 1; next }
      NR > 1 { print prev }
      { prev = $0 }
      END { print prev }' "$dir/$f" > "$out/$f"
    grep -q '"windows-' "$out/$f" || { echo "Could not add the Windows line to $f" >&2; exit 1; }
  done
else
  echo "Note: no Windows build beside this release ($win), so it has the Macs' downloads only." >&2
  cp "$dir/manifest.json" "$dir/latest.json" "$out/"
fi

set -- "$dir"/*.zip "$dir"/*.zip.sha256 "$out/manifest.json" "$out/latest.json" "$out/install.sh" "$out/install.ps1"
commit=$(git rev-parse --short HEAD 2>/dev/null || echo unknown)
notes="OffGrid Slicer $version, built from $commit on main.

Install or update on a Mac (macOS 13 or newer), in Terminal:

    curl -fsSL https://offgridevices.com/slicer/install.sh | sh

Install or update on Windows 10 or 11 (64-bit), in PowerShell:

    powershell -ExecutionPolicy Bypass -c \"irm https://offgridevices.com/slicer/install.ps1 | iex\"

Or download a zip below; each one's SHA-256 is in its .sha256 file."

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
