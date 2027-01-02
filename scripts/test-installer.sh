#!/bin/sh
# make test-installer: try site/install.sh, end to end, against a pretend
# web site on 127.0.0.1, installing only into a test folder (never
# Applications, never the Trash, never your settings folder). Quick: it
# builds a small stand-in app (a few lines of C) instead of OffGrid Slicer.
#
# With OFFGRID_SLICER_REAL=1 and target/dist from make release, it also
# installs the real release once into the test folder (without opening it).
#
# Needs only what a Mac with Apple's command line tools has: sh, curl,
# python3 (for the pretend web site, standard library only), cc.
set -u
cd "$(dirname "$0")/.." || exit 1
root=$(pwd)
installer="$root/site/install.sh"

T=$(mktemp -d "${TMPDIR:-/tmp}/offgrid-installer-test.XXXXXX")
server_pid=""
finish() {
  if [ -n "$server_pid" ]; then
    kill "$server_pid" 2>/dev/null
    wait "$server_pid" 2>/dev/null
  fi
  chmod -R u+w "$T" 2>/dev/null
  if [ -n "${OFFGRID_TEST_KEEP:-}" ]; then
    echo "Kept the test folder: $T"
  else
    rm -rf "$T"
  fi
}
trap finish EXIT
trap 'exit 130' INT

pass=0; failed=0
check() { # check NAME CONDITION...
  name=$1; shift
  n_check=$(( ${n_check:-0} + 1 ))
  cp "$T/out.txt" "$T/log-$n_check.txt" 2>/dev/null
  if "$@"; then
    pass=$((pass + 1)); printf '  ok    %s\n' "$name"
  else
    failed=$((failed + 1)); printf '  FAIL  %s\n' "$name"
    printf '        (last output: %s)\n' "$T/out.txt"
    sed 's/^/        | /' "$T/out.txt" | tail -15
  fi
}
has() { grep -qF -- "$1" "$T/out.txt"; }
version_of() { /usr/libexec/PlistBuddy -c "Print :CFBundleVersion" "$1/OffGrid Slicer.app/Contents/Info.plist" 2>/dev/null; }
no_leftovers() { [ -z "$(ls -A "$T/tmp")" ] && [ -z "$(find "$1" -maxdepth 1 \( -name '.OffGrid*' -o -name '*(replaced*' \) 2>/dev/null)" ]; }

# ---------------------------------------------------------------------------
echo "Making stand-in apps"
printf '#include <stdlib.h>\n#include <unistd.h>\nint main(int c, char **v) { sleep(c > 1 ? atoi(v[1]) : 0); return 0; }\n' > "$T/fake.c"
cc -arch arm64 -arch x86_64 -o "$T/fake" "$T/fake.c" || { echo "cc failed"; exit 1; }

make_app() { # make_app DIR VERSION [BUNDLE_ID]
  app="$1/OffGrid Slicer.app"
  mkdir -p "$app/Contents/MacOS"
  cp "$T/fake" "$app/Contents/MacOS/offgrid-slicer"
  cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleIdentifier</key><string>${3:-local.offgrid-slicer}</string>
  <key>CFBundleName</key><string>OffGrid Slicer</string>
  <key>CFBundleShortVersionString</key><string>$2</string>
  <key>CFBundleVersion</key><string>$2</string>
  <key>CFBundleExecutable</key><string>offgrid-slicer</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>LSMinimumSystemVersion</key><string>13.0</string>
</dict></plist>
PLIST
  /usr/bin/codesign --force --sign - "$app" 2>/dev/null
}

pack() { # pack SITE_DIR VERSION CHIPS
  make_app "$T/build-$2" "$2"
  sh "$root/scripts/package-macos.sh" "$T/build-$2/OffGrid Slicer.app" "$1" "$3" > /dev/null || exit 1
  cp "$installer" "$1/install.sh"
}

# good: 0.0.1 then 0.0.2 (latest), universal.
pack "$T/good" 0.0.1 universal
pack "$T/good" 0.0.2 universal
# badsum: a wrong fingerprint in the list.
pack "$T/badsum" 0.0.2 universal
sed -i '' 's/"sha256": "[0-9a-f]\{8\}/"sha256": "00000000/' "$T/badsum/latest/download/latest.json"
# short: the zip on the server is cut in half.
pack "$T/short" 0.0.2 universal
z=$(ls "$T"/short/download/v0.0.2/*.zip)
head -c $(( $(wc -c < "$z") / 2 )) "$z" > "$z.half" && mv "$z.half" "$z"
# armonly: an Apple silicon only release.
pack "$T/armonly" 0.0.2 arm64

# ---------------------------------------------------------------------------
# The pretend GitHub Releases: files from $T, and under /cut/ the same files, but
# a .zip is sent only half way before the connection closes. Under /busy/
# each is there only the second time it is asked for.
cat > "$T/server.py" <<'PY'
import http.server, os, sys
root = sys.argv[1]
class H(http.server.SimpleHTTPRequestHandler):
    def __init__(self, *a, **k):
        super().__init__(*a, directory=root, **k)
    def log_message(self, *a):
        pass
    def do_GET(self):
        if self.path.startswith('/busy/'):
            # Every file is refused once, as by a server busy for now.
            with open(os.path.join(root, 'busy'), 'a+') as f:
                f.seek(0)
                first = self.path not in f.read().split()
                f.write(self.path + '\n')
            if first:
                return self.send_error(503)
            self.path = self.path[len('/busy'):]
        if self.path.startswith('/cut/') and self.path.endswith('.zip'):
            p = os.path.join(root, self.path[len('/cut/'):].lstrip('/'))
            data = open(p, 'rb').read()
            self.send_response(200)
            self.send_header('Content-Length', str(len(data)))
            self.end_headers()
            self.wfile.write(data[: len(data) // 2])
            self.wfile.flush()
            self.close_connection = True
            return
        if self.path.startswith('/cut/'):
            self.path = self.path[len('/cut'):]
        return super().do_GET()
s = http.server.ThreadingHTTPServer(('127.0.0.1', 0), H)
print(s.server_address[1], flush=True)
s.serve_forever()
PY
python3 -I "$T/server.py" "$T" > "$T/port" 2>"$T/server.err" &
server_pid=$!
i=0
while [ ! -s "$T/port" ] && [ $i -lt 50 ]; do sleep 0.1; i=$((i + 1)); done
port=$(cat "$T/port")
[ -n "$port" ] || { echo "The pretend web site didn't start:"; cat "$T/server.err"; exit 1; }
url="http://127.0.0.1:$port"
echo "Pretend web site at $url"

mkdir -p "$T/tmp" "$T/trash"
printf '#!/bin/sh\nmv "$1" "%s/"\n' "$T/trash" > "$T/trash.sh"
printf '#!/bin/sh\necho "$@" >> "%s/opened"\n' "$T" > "$T/open.sh"
chmod +x "$T/trash.sh" "$T/open.sh"

# run SITE ARGS...: the installer as the one-line command runs it (curl
# piped into sh), with the test switches; output in $T/out.txt.
SHELL_TO_USE=sh
run() {
  site=$1; shift
  curl -fsS "$url/$site/install.sh" | env TMPDIR="$T/tmp" OFFGRID_SLICER_NO_TTY=1 \
    OFFGRID_SLICER_INSTALL_LOCK="$T/lock" OFFGRID_SLICER_TRASH="$T/trash.sh" \
    OFFGRID_SLICER_OPEN="$T/open.sh" \
    "$SHELL_TO_USE" -s -- --base-url "$url/$site" "$@" > "$T/out.txt" 2>&1
}

echo
echo "Fresh install and re-install"
run good --prefix "$T/apps" --version 0.0.1; code=$?
check "fresh install of 0.0.1 succeeds" [ $code = 0 ]
check "0.0.1 is in the test folder" [ "$(version_of "$T/apps")" = 0.0.1 ]
check "it was opened" grep -q "OffGrid Slicer.app" "$T/opened"
check "its seal is intact" /usr/bin/codesign --verify --deep --strict "$T/apps/OffGrid Slicer.app"
check "no temporary files or half copies left" no_leftovers "$T/apps"
check "the install mark is gone" [ ! -e "$T/lock" ]

run good --prefix "$T/apps" --version 0.0.1; code=$?
check "same version again, no keyboard: refused" [ $code = 1 ]
check "  says nothing changed" has "Nothing was changed"
check "  0.0.1 still there" [ "$(version_of "$T/apps")" = 0.0.1 ]

run good --prefix "$T/apps"; code=$?
check "newer version without --yes: refused" [ $code = 1 ]
check "  asks to replace 0.0.1 with 0.0.2" has "Replace OffGrid Slicer 0.0.1"

run good --prefix "$T/apps" --yes --no-open; code=$?
check "newer version with --yes: installed" [ $code = 0 ] && [ "$(version_of "$T/apps")" = 0.0.2 ]
check "  the old copy went to the (test) Trash, by a plain name" [ -d "$T/trash/OffGrid Slicer 0.0.1 (replaced).app" ]
check "  no leftovers" no_leftovers "$T/apps"

( OFFGRID_SLICER_TRASH=/usr/bin/false run good --prefix "$T/apps" --yes --no-open ); code=$?
check "Trash not available: installed, and the old copy stays by a plain name" [ $code = 0 ] && has "drag it to the Trash" && [ -d "$T/apps/OffGrid Slicer 0.0.2 (replaced).app" ]
rm -rf "$T/apps/OffGrid Slicer 0.0.2 (replaced).app"

# Stopped (as by Ctrl+C) while the new app is being copied in: a ditto
# that leaves a partial copy and then stops the installer.
mkdir -p "$T/stopbin"
cat > "$T/stopbin/ditto" <<'SH'
#!/bin/sh
case "$1" in -*) exec /usr/bin/ditto "$@" ;; esac
mkdir -p "$2/Contents" && : > "$2/Contents/partial"
kill -TERM "$PPID"
sleep 1
exit 1
SH
chmod +x "$T/stopbin/ditto"
( PATH="$T/stopbin:$PATH" run good --prefix "$T/apps" --yes --no-open --version 0.0.1 ); code=$?
check "stopped while copying: stops" [ $code != 0 ]
check "  no partial copy left in the folder" no_leftovers "$T/apps"
check "  the old version is still there and works" [ "$(version_of "$T/apps")" = 0.0.2 ] && /usr/bin/codesign --verify --deep --strict "$T/apps/OffGrid Slicer.app"

run good --prefix "$T/apps" --yes --no-open; code=$?
check "re-install of the same version with --yes" [ $code = 0 ] && [ "$(version_of "$T/apps")" = 0.0.2 ]

run good --prefix "$T/apps" --yes --no-open --version 0.0.1; code=$?
check "--version 0.0.1 goes back to 0.0.1" [ $code = 0 ] && [ "$(version_of "$T/apps")" = 0.0.1 ]

run good --prefix "$T/apps" --version 9.9.9; code=$?
check "--version 9.9.9: refused" [ $code = 1 ]
check "  says there is no such version" has "no OffGrid Slicer version 9.9.9"

echo
echo "Never replaces another app"
make_app "$T/other" 1.0 com.example.other
before=$(shasum "$T/other/OffGrid Slicer.app/Contents/Info.plist")
run good --prefix "$T/other" --yes --no-open; code=$?
check "an app of the same name that isn't ours: refused, even with --yes" [ $code = 1 ] && has "isn't OffGrid Slicer"
check "  it is untouched" [ "$(shasum "$T/other/OffGrid Slicer.app/Contents/Info.plist")" = "$before" ]
mkdir -p "$T/filedest" && echo "my notes" > "$T/filedest/OffGrid Slicer.app"
run good --prefix "$T/filedest" --yes --no-open; code=$?
check "a plain file of that name: refused and untouched" [ $code = 1 ] && [ "$(cat "$T/filedest/OffGrid Slicer.app")" = "my notes" ]

"$T/apps/OffGrid Slicer.app/Contents/MacOS/offgrid-slicer" 30 &
running=$!
sleep 0.3
run good --prefix "$T/apps" --yes --no-open; code=$?
kill "$running" 2>/dev/null; wait "$running" 2>/dev/null
check "OffGrid Slicer open: asks to quit it first, nothing changed" [ $code = 1 ] && has "Quit it" && [ "$(version_of "$T/apps")" = 0.0.1 ]

"$T/apps/OffGrid Slicer.app/Contents/MacOS/offgrid-slicer" 2 &
running=$!
sleep 0.3
run good --prefix "$T/apps" --yes --no-open --wait-for "$running"; code=$?
wait "$running" 2>/dev/null
check "--wait-for: waits for the app to quit, then updates it (the in-app Update)" [ $code = 0 ] && has "Waiting for OffGrid Slicer to quit" && [ "$(version_of "$T/apps")" = 0.0.2 ]

echo
echo "Bad downloads"
run badsum --prefix "$T/apps-bad" --no-open; code=$?
check "wrong fingerprint: refused" [ $code = 1 ] && has "fingerprint is wrong"
check "  nothing installed, nothing left over" [ ! -e "$T/apps-bad/OffGrid Slicer.app" ] && no_leftovers "$T/apps-bad"
run short --prefix "$T/apps-bad" --no-open; code=$?
check "half a file on the server: refused" [ $code = 1 ]
check "  says it was cut off" has "cut off"
check "  nothing installed, nothing left over" [ ! -e "$T/apps-bad/OffGrid Slicer.app" ] && no_leftovers "$T/apps-bad"
curl -fsS "$url/good/install.sh" | env TMPDIR="$T/tmp" OFFGRID_SLICER_NO_TTY=1 sh -s -- \
  --base-url "$url/cut/good" --prefix "$T/apps-bad" --no-open > "$T/out.txt" 2>&1; code=$?
check "connection closed half way: refused" [ $code = 1 ]
check "  says it was cut off" has "cut off before the end"
check "  nothing installed, nothing left over" [ ! -e "$T/apps-bad/OffGrid Slicer.app" ] && no_leftovers "$T/apps-bad"
env TMPDIR="$T/tmp" sh "$installer" --base-url "http://127.0.0.1:1" --prefix "$T/apps-bad" > "$T/out.txt" 2>&1; code=$?
check "site unreachable: refused" [ $code = 1 ]
check "  says so plainly" has "Couldn't reach 127.0.0.1:1"
check "  says to check the Mac is online" has "Check this Mac is online"
check "  with nothing from the tools themselves" sh -c '! grep -qE "^(cat|grep):" "$1"' _ "$T/out.txt"
env TMPDIR="$T/tmp" OFFGRID_SLICER_NO_TTY=1 sh "$installer" --base-url "$url/busy/good" --prefix "$T/apps-busy" --no-open > "$T/out.txt" 2>&1; code=$?
check "server busy at first: tried again, and installed" [ $code = 0 ]
check "  each file was asked for twice" [ "$(sort "$T/busy" | uniq -c | awk '$1 != 2' | wc -l | tr -d ' ')" = 0 ]
env TMPDIR="$T/tmp" sh "$installer" --base-url "http://example.com" --prefix "$T/apps-bad" > "$T/out.txt" 2>&1; code=$?
check "plain http to another computer: refused" [ $code = 1 ] && has "must start with https://"
half=$(( $(wc -c < "$installer") / 2 ))
head -c "$half" "$installer" | env TMPDIR="$T/tmp" sh -s -- --base-url "$url/good" --prefix "$T/apps-half" --no-open > "$T/out.txt" 2>&1
check "half of the script arrives: nothing runs, nothing installed" [ ! -e "$T/apps-half" ] && ! has "OffGrid Slicer installer"

echo
echo "Where it goes, and which Macs"
mkdir -p "$T/locked" && chmod 555 "$T/locked"
run good --prefix "$T/locked" --no-open; code=$?
check "--prefix not writable: says so" [ $code = 1 ] && has "Can't write into"
( OFFGRID_SLICER_SYSTEM_APPS="$T/locked" OFFGRID_SLICER_USER_APPS="$T/home/Applications" run good --no-open ); code=$?
check "Applications not writable: goes in ~/Applications" [ $code = 0 ] && [ "$(version_of "$T/home/Applications")" = 0.0.2 ]
( OFFGRID_SLICER_ARCH=x86_64 run good --prefix "$T/apps-intel" --no-open ); code=$?
check "Intel Mac, universal release: installs" [ $code = 0 ] && has "with Intel"
( OFFGRID_SLICER_ARCH=x86_64 run armonly --prefix "$T/apps-intel2" --no-open ); code=$?
check "Intel Mac, Apple-silicon-only release: says not yet" [ $code = 1 ] && has "isn't available for Intel Macs"
( OFFGRID_SLICER_MACOS=12.7 run good --prefix "$T/apps-old" --no-open ); code=$?
check "macOS 12: says it needs 13" [ $code = 1 ] && has "needs macOS 13.0"
( OFFGRID_SLICER_OS=Linux run good --prefix "$T/apps-linux" --no-open ); code=$?
check "Linux: says it's for Macs" [ $code = 1 ] && has "for Macs"

echo
echo "Other shells"
( SHELL_TO_USE=dash run good --prefix "$T/apps-dash" --no-open ); code=$?
check "runs under dash (strict POSIX sh)" [ $code = 0 ] && [ "$(version_of "$T/apps-dash")" = 0.0.2 ]
( SHELL_TO_USE=bash run good --prefix "$T/apps-bash" --no-open ); code=$?
check "runs under bash" [ $code = 0 ] && [ "$(version_of "$T/apps-bash")" = 0.0.2 ]
( SHELL_TO_USE=zsh run good --prefix "$T/apps-zsh" --no-open ); code=$?
check "runs under zsh" [ $code = 0 ] && [ "$(version_of "$T/apps-zsh")" = 0.0.2 ]

echo
echo "The Windows one-line installer (site/install.ps1; run on Windows by the Windows workflow)"
ps1="$root/site/install.ps1"
mac_releases=$(sed -n 's/^RELEASES="\(.*\)"$/\1/p' "$installer")
check "it names the same releases as install.sh" grep -qx " *\\\$releases = '$mac_releases'" "$ps1"
# irm reads a GitHub download without knowing its text encoding: only
# plain ASCII arrives intact.
check "it is plain ASCII, so irm | iex reads it intact" sh -c '! LC_ALL=C grep -q "[^ -~	]" "$1"' _ "$ps1"
check "it has no byte-order mark or Windows line endings" sh -c '[ "$(head -c 1 "$1")" = "#" ] && ! grep -q "$(printf "\r")" "$1"' _ "$ps1"
check "everything runs from its last line (a cut-short download runs nothing)" sh -c 'tail -n 1 "$1" | grep -q "^Install-OffGridSlicer "' _ "$ps1"
pub="$T/publish"
mkdir -p "$pub/scripts" "$pub/site" "$pub/target/dist/download/v9.9.9-1"
cp "$root/scripts/publish-github.sh" "$pub/scripts/"
cp "$installer" "$ps1" "$pub/site/"
echo 9.9.9-1 > "$pub/target/dist/version.txt"
for f in latest.json manifest.json x.zip x.zip.sha256; do : > "$pub/target/dist/download/v9.9.9-1/$f"; done
( cd "$pub" && DRY_RUN=1 GITHUB_REPOSITORY=someone/fork sh scripts/publish-github.sh ) > "$T/out.txt" 2>&1; code=$?
check "a release carries it too, with the release's own address" [ $code = 0 ] && has "publish/install.ps1" \
  && grep -qx " *\\\$releases = 'https://github.com/someone/fork/releases'" "$pub/target/dist/publish/install.ps1" \
  && [ "$(grep -vc releases "$pub/target/dist/publish/install.ps1")" = "$(grep -vc releases "$ps1")" ]

echo
echo "A release with the Windows build beside it (publish-github.sh)"
pack "$T/withwin" 0.0.3 universal
pub2="$T/publish2"
mkdir -p "$pub2/scripts" "$pub2/site" "$pub2/target"
cp "$root/scripts/publish-github.sh" "$pub2/scripts/"
cp "$installer" "$ps1" "$pub2/site/"
cp -R "$T/withwin" "$pub2/target/dist"
d2="$pub2/target/dist/download/v0.0.3"
printf 'fake' > "$d2/OffGrid-Slicer-windows-x86_64.zip"
printf '%s  OffGrid-Slicer-windows-x86_64.zip\n' "$(printf fake | shasum -a 256 | cut -d' ' -f1)" > "$d2/OffGrid-Slicer-windows-x86_64.zip.sha256"
# As package-windows.ps1 writes it: one line, Windows line ending.
printf '    "windows-x86_64": {"file": "OffGrid-Slicer-windows-x86_64.zip", "sha256": "%s", "size": 4}\r\n' \
  "$(printf fake | shasum -a 256 | cut -d' ' -f1)" > "$d2/windows.json"
( cd "$pub2" && DRY_RUN=1 GITHUB_REPOSITORY=someone/fork sh scripts/publish-github.sh ) > "$T/out.txt" 2>&1; code=$?
p2="$pub2/target/dist/publish"
check "it publishes both zips and their fingerprints" [ $code = 0 ] && has "OffGrid-Slicer-macos-universal.zip" \
  && has "OffGrid-Slicer-windows-x86_64.zip.sha256" && has "publish/latest.json" && has "publish/manifest.json"
check "  its version list is still JSON, with both Macs and Windows" python3 -I -c '
import json, sys
for f in sys.argv[1:]:
    files = json.load(open(f))["files"]
    assert sorted(files) == ["macos-arm64", "macos-x86_64", "windows-x86_64"], files
    assert files["windows-x86_64"]["size"] == 4
' "$p2/latest.json" "$p2/manifest.json"
check "  each download on one line, as install.sh reads it" [ "$(grep -c '"macos-arm64": {.*"sha256"' "$p2/latest.json")" = 1 ] \
  && ! grep -q "$(printf '\r')" "$p2/latest.json"
check "  the build's own files are left as they were" sh -c '! grep -q windows "$1"' _ "$d2/latest.json"

if [ "${OFFGRID_SLICER_REAL:-}" = 1 ]; then
  echo
  echo "The real release from target/dist"
  if [ -f "$root/target/dist/latest/download/latest.json" ]; then
    mkdir -p "$T/real"
    cp -R "$root/target/dist/latest" "$root/target/dist/download" "$T/real/"
    cp "$installer" "$T/real/install.sh"
    run real --prefix "$T/apps-real" --no-open; code=$?
    v=$(cat "$root/target/dist/version.txt")
    check "the real app installs into the test folder" [ $code = 0 ] && [ "$(version_of "$T/apps-real")" = "$v" ]
    check "  its seal is intact" /usr/bin/codesign --verify --deep --strict "$T/apps-real/OffGrid Slicer.app"
    check "  it has its fonts and icon" [ -f "$T/apps-real/OffGrid Slicer.app/Contents/Resources/AppIcon.icns" ]
    check "  its icon has no pictures macOS draws on a grey tile" sh -c '! LC_ALL=C grep -aqE "ic0[45]" "$1"' _ "$T/apps-real/OffGrid Slicer.app/Contents/Resources/AppIcon.icns"
    check "  it carries its license and the libraries' notices" cmp -s "$root/LICENSE" "$T/apps-real/OffGrid Slicer.app/Contents/Resources/LICENSE.txt" \
      && cmp -s "$root/assets/licenses/THIRD-PARTY-NOTICES.txt" "$T/apps-real/OffGrid Slicer.app/Contents/Resources/THIRD-PARTY-NOTICES.txt"
    check "  it carries the installer its Update button runs" sh -n "$T/apps-real/OffGrid Slicer.app/Contents/Resources/install.sh"
    check "  it knows where its updates come from" grep -aqE "https://github.com/[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+/releases" "$T/apps-real/OffGrid Slicer.app/Contents/MacOS/offgrid-slicer"
    sed 's/^/  | /' "$T/out.txt"
  else
    echo "  skipped: no target/dist/latest/download/latest.json (run make release first)"
  fi
fi

echo
echo "$pass passed, $failed failed"
[ "$failed" = 0 ]
