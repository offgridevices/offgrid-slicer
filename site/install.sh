#!/bin/sh
# OffGrid Slicer installer for the Mac.
#
#   curl --proto '=https' --tlsv1.2 -fsSL https://offgridevices.com/slicer/install.sh | sh
#
# What it does, in order:
#   1. Checks this is a Mac it can install on (macOS 13 or newer).
#   2. Reads the version list (latest.json) of the newest release on
#      GitHub, where every build of OffGrid Slicer is published.
#   3. Downloads the app, and refuses it unless its SHA-256 fingerprint
#      matches the one in the version list.
#   4. Puts "OffGrid Slicer.app" in /Applications (or in your own
#      Applications folder, ~/Applications, if /Applications isn't
#      writable). It never replaces any other app. An older OffGrid Slicer
#      is replaced only after you say yes (or with --yes), and goes to the
#      Trash, so it can be put back.
#   5. Opens OffGrid Slicer.
# Your settings and projects are never touched. Nothing needs an
# administrator password, and nothing else is installed.
#
# Options (after "sh -s --" when piping, e.g. ... | sh -s -- --yes):
#   --yes, -y          replace an older OffGrid Slicer without asking
#   --prefix DIR       install into DIR instead of Applications
#   --version X        install version X instead of the newest
#   --no-open          don't open the app at the end
#   --wait-for PID     wait (up to 2 minutes) for process PID to end before
#                      replacing the app: OffGrid Slicer's own "Update"
#                      button starts this script and then quits
#   --base-url URL     download from these releases instead of the
#                      project's on GitHub (https only; plain http only on
#                      this computer, for testing)
#   --help, -h         show this
#
# Everything is inside main(), which runs on the very last line: if the
# download of this script is cut short, nothing at all runs.

set -u

SITE="https://offgridevices.com/slicer"
# Where every build is published (GitHub Releases). The release build
# writes the repository's own address here when it publishes this script.
RELEASES="https://github.com/offgridevices/offgrid-slicer/releases"
APP_NAME="OffGrid Slicer.app"
APP_ID="local.offgrid-slicer"
EXE="offgrid-slicer"
STEPS=5

say() { printf '%s\n' "$*"; }

setup_colours() {
  if [ -t 1 ]; then
    B=$(printf '\033[1m'); R=$(printf '\033[31m'); G=$(printf '\033[32m'); D=$(printf '\033[2m'); O=$(printf '\033[0m')
  else
    B=""; R=""; G=""; D=""; O=""
  fi
}

step() {
  N=$((N + 1))
  printf '\n%s[%s/%s] %s%s\n' "$B" "$N" "$STEPS" "$1" "$O"
}

ok() { printf '%s✓%s %s\n' "$G" "$O" "$1"; }

# stop LINE...: say what went wrong and what to try, then stop. Nothing
# half-installed is left behind (the temporary folder goes on exit).
stop() {
  printf '\n%s%s✗ OffGrid Slicer was not installed.%s\n' "$B" "$R" "$O" >&2
  for line in "$@"; do
    printf '  %s\n' "$line" >&2
  done
  printf '\n  %sYou can also download the app from %s%s\n' "$D" "$SITE" "$O" >&2
  exit 1
}

usage() {
  say "Usage: curl -fsSL $SITE/install.sh | sh -s -- [options]"
  say ""
  say "  --yes, -y        replace an older OffGrid Slicer without asking"
  say "  --prefix DIR     install into DIR instead of Applications"
  say "  --version X      install version X instead of the newest"
  say "  --no-open        don't open the app at the end"
  say "  --wait-for PID   wait for process PID (the app updating itself) to end first"
  say "  --base-url URL   download from these releases instead of ${RELEASES#*://}"
  say "  --help, -h       show this"
}

cleanup() {
  if [ -n "${TMP:-}" ] && [ -d "$TMP" ]; then
    rm -rf "$TMP"
  fi
  # Stopped (Ctrl+C, closed window) while copying the new app in: take the
  # partial copy away, and put an old copy moved aside back in place.
  if [ -n "${STAGING:-}" ] && [ -e "$STAGING" ]; then
    rm -rf "$STAGING"
  fi
  if [ -n "${ASIDE:-}" ] && [ -d "$ASIDE" ] && [ -n "${DEST:-}" ] && [ ! -e "$DEST" ]; then
    mv "$ASIDE" "$DEST"
  fi
  if [ -n "${LOCK:-}" ] && [ "$(cat "$LOCK" 2>/dev/null)" = "$$" ]; then
    rm -f "$LOCK"
  fi
}

# ask QUESTION: yes or no from the person at the keyboard. The script
# itself arrives on standard input (curl ... | sh), so the answer is read
# from the terminal. No terminal (another program running this) means no.
ask() {
  if [ "$YES" = 1 ]; then
    say "$1 yes (--yes)"
    return 0
  fi
  if [ -n "${OFFGRID_SLICER_NO_TTY:-}" ] || ! { : </dev/tty; } 2>/dev/null; then
    say "$1"
    say "(No keyboard to answer here, so: no.)"
    return 1
  fi
  printf '%s [y/N] ' "$1"
  read -r answer </dev/tty || return 1
  case "$answer" in y | Y | yes | Yes | YES) return 0 ;; *) return 1 ;; esac
}

need() {
  command -v "$1" >/dev/null 2>&1
}

# version_at_least HAVE WANT: whether version HAVE >= WANT (numbers only).
version_at_least() {
  have_major=$(echo "$1" | cut -d. -f1); have_minor=$(echo "$1." | cut -d. -f2)
  want_major=$(echo "$2" | cut -d. -f1); want_minor=$(echo "$2." | cut -d. -f2)
  [ "${have_major:-0}" -gt "${want_major:-0}" ] && return 0
  [ "${have_major:-0}" -lt "${want_major:-0}" ] && return 1
  [ "${have_minor:-0}" -ge "${want_minor:-0}" ]
}

# json_field TEXT KEY: the value of "KEY": "..." or "KEY": 123 in TEXT
# (one line of the version list, which keeps each entry on one line).
json_field() {
  printf '%s\n' "$1" | sed -n "s/.*\"$2\": *\"\\{0,1\\}\\([^\",}]*\\)\"\\{0,1\\}.*/\\1/p" | head -1
}

# fetch URL FILE [progress]: download over HTTPS, trying up to three times
# more when the failure may pass: the name not found, too slow, or a server
# busy or down for now (what curl's own --retry tries again; not used, as
# with it the curl of macOS 27.3 ends as if all went well when every try
# failed).
fetch() {
  if [ "${3:-}" = progress ] && [ -t 2 ]; then
    show="--progress-bar"
  else
    show="-sS"
  fi
  more=3
  while :; do
    http=$(curl --proto "$PROTO" --proto-redir "$PROTO" --tlsv1.2 -fL $show \
      --connect-timeout 20 -w '%{http_code}' -o "$2" "$1")
    ended=$?
    [ "$ended" = 0 ] && return 0
    case "$ended $http" in
      "5 "* | "6 "* | "28 "*) ;;
      "22 408" | "22 429" | "22 500" | "22 502" | "22 503" | "22 504" | "22 522" | "22 524") ;;
      *) return "$ended" ;;
    esac
    [ "$more" -gt 0 ] || return "$ended"
    more=$((more - 1))
    sleep 2
  done
}

# plist_value APP KEY: a value from an app's Info.plist, empty if none.
plist_value() {
  /usr/libexec/PlistBuddy -c "Print :$2" "$1/Contents/Info.plist" 2>/dev/null || true
}

# program_running EXE: whether a process runs the program at EXE.
program_running() {
  ps -axww -o command= 2>/dev/null | {
    while IFS= read -r line; do
      case $line in
        "$1" | "$1 "*) exit 0 ;;
      esac
    done
    exit 1
  }
}

# to_trash PATH: put PATH in the Trash (macOS 14 and later have
# /usr/bin/trash); otherwise move it to a dated folder in ~/.Trash.
to_trash() {
  if [ -n "${OFFGRID_SLICER_TRASH:-}" ]; then
    "$OFFGRID_SLICER_TRASH" "$1"
  elif [ -x /usr/bin/trash ]; then
    /usr/bin/trash "$1"
  else
    bin="$HOME/.Trash/OffGrid Slicer $(date +%Y-%m-%d-%H%M%S)"
    mkdir -p "$bin" && mv "$1" "$bin/"
  fi
}

main() {
  setup_colours
  N=0
  YES=0
  PREFIX=""
  WANT_VERSION=""
  WAIT_PID=""
  OPEN=1
  BASE="${OFFGRID_SLICER_BASE_URL:-$RELEASES}"
  TMP=""
  STAGING=""
  ASIDE=""
  DEST=""
  LOCK=""

  while [ $# -gt 0 ]; do
    case "$1" in
      -y | --yes) YES=1 ;;
      --prefix) [ $# -ge 2 ] || stop "--prefix needs a folder after it."; PREFIX=$2; shift ;;
      --prefix=*) PREFIX=${1#--prefix=} ;;
      --version) [ $# -ge 2 ] || stop "--version needs a version after it, like --version 0.1.0."; WANT_VERSION=$2; shift ;;
      --version=*) WANT_VERSION=${1#--version=} ;;
      --no-open) OPEN=0 ;;
      --wait-for) [ $# -ge 2 ] || stop "--wait-for needs a process number after it."; WAIT_PID=$2; shift ;;
      --wait-for=*) WAIT_PID=${1#--wait-for=} ;;
      --base-url) [ $# -ge 2 ] || stop "--base-url needs an address after it."; BASE=$2; shift ;;
      --base-url=*) BASE=${1#--base-url=} ;;
      -h | --help) usage; exit 0 ;;
      *) stop "Unknown option: $1" "Run with --help to see the options." ;;
    esac
    shift
  done
  BASE=${BASE%/}

  # HTTPS always, so nobody on the network can swap the files; plain HTTP
  # only for a test server on this same computer.
  case "$BASE" in
    https://*) PROTO="=https" ;;
    http://127.0.0.1:* | http://127.0.0.1/* | http://127.0.0.1 | http://localhost:* | http://localhost/* | http://localhost)
      PROTO="=http" ;;
    *) stop "The download address must start with https:// (got: $BASE)." ;;
  esac
  case "$WAIT_PID" in
    *[!0-9]*) stop "--wait-for needs a process number, not: $WAIT_PID" ;;
  esac
  case "$WANT_VERSION" in
    *[!0-9A-Za-z.+-]*) stop "That doesn't look like a version: $WANT_VERSION" ;;
  esac

  trap cleanup EXIT
  trap 'exit 130' INT
  trap 'exit 143' TERM

  say "${B}OffGrid Slicer installer${O}"

  # -------------------------------------------------------------------------
  step "Checking this computer"
  os=${OFFGRID_SLICER_OS:-$(uname -s)}
  case "$os" in
    Darwin) ;;
    Linux) stop "This installer is for Macs. OffGrid Slicer isn't available for Linux." ;;
    MINGW* | MSYS* | CYGWIN* | Windows*)
      stop "This installer is for Macs. On Windows, use the Windows command on $SITE" \
        "(Windows support is coming)." ;;
    *) stop "This installer is for Macs; this computer says it is: $os" ;;
  esac
  arch=${OFFGRID_SLICER_ARCH:-$(uname -m)}
  # A Terminal running under Rosetta on Apple silicon says x86_64; the Mac
  # underneath is still Apple silicon.
  if [ "$arch" = x86_64 ] && [ -z "${OFFGRID_SLICER_ARCH:-}" ] &&
    [ "$(sysctl -n sysctl.proc_translated 2>/dev/null)" = 1 ]; then
    arch=arm64
  fi
  case "$arch" in
    arm64) kind="Apple silicon" ;;
    x86_64) kind="Intel" ;;
    *) stop "This Mac's chip ($arch) isn't one OffGrid Slicer is built for." ;;
  esac
  macos=${OFFGRID_SLICER_MACOS:-$(sw_vers -productVersion 2>/dev/null || echo 0)}
  for tool in curl shasum ditto mktemp; do
    if ! need "$tool"; then
      stop "This Mac is missing '$tool', which every Mac normally has." \
        "Download the app from the page instead."
    fi
  done
  ok "A Mac with $kind, macOS $macos"

  TMP=$(mktemp -d "${TMPDIR:-/tmp}/offgrid-slicer-install.XXXXXX") ||
    stop "Couldn't make a temporary folder to download into." \
      "Check there is free space on this Mac, then try again."

  # -------------------------------------------------------------------------
  step "Finding the newest version"
  # GitHub's addresses: releases/latest/download/<file> is the newest
  # release's file, releases/download/<tag>/<file> one release's.
  WANT_VERSION=${WANT_VERSION#v}
  if [ -n "$WANT_VERSION" ]; then
    list_url="$BASE/download/v$WANT_VERSION/manifest.json"
  else
    list_url="$BASE/latest/download/latest.json"
  fi
  if ! fetch "$list_url" "$TMP/list.json" 2>"$TMP/list.err"; then
    if [ -n "$WANT_VERSION" ] && grep -qE 'error:? 404' "$TMP/list.err"; then
      stop "There is no OffGrid Slicer version $WANT_VERSION." \
        "Leave out --version to get the newest one."
    fi
    host=${BASE#*://}
    stop "Couldn't reach ${host%%/*} to find the newest version." \
      "Check this Mac is online, then run the command again." \
      "(curl said: $(tail -1 "$TMP/list.err"))"
  fi
  list=$(cat "$TMP/list.json")
  version=$(json_field "$list" version)
  minimum=$(json_field "$list" minimum_macos)
  entry=$(grep "\"macos-$arch\"" "$TMP/list.json" | head -1)
  if [ -z "$version" ]; then
    stop "The version list from ${BASE#*://} couldn't be read." "Try again in a few minutes."
  fi
  if [ -z "$entry" ]; then
    stop "OffGrid Slicer $version isn't available for $kind Macs yet."
  fi
  file=$(json_field "$entry" file)
  sha=$(json_field "$entry" sha256)
  size=$(json_field "$entry" size)
  case "$sha" in
    *[!0-9a-f]* | "") stop "The version list has no proper fingerprint for this Mac's download." "Try again later." ;;
  esac
  [ ${#sha} -eq 64 ] || stop "The version list has no proper fingerprint for this Mac's download." "Try again later."
  # The file is a name in this release, or a full https:// address.
  # Either way the fingerprint above decides whether it is accepted.
  case "$file" in
    https://*) file_url=$file; file_rest=${file#https://} ;;
    *) file_url="$BASE/download/v$version/$file"; file_rest=$file ;;
  esac
  case "$file_rest" in
    "" | /* | *..* | *[!0-9A-Za-z./_+-]*) stop "The version list names an odd download file: $file" ;;
  esac
  case "$size" in
    "" | *[!0-9]*) stop "The version list has no download size for this Mac." ;;
  esac
  if [ -n "$minimum" ] && ! version_at_least "$macos" "$minimum"; then
    stop "OffGrid Slicer needs macOS $minimum or newer; this Mac has macOS $macos." \
      "Update macOS in System Settings > General > Software Update."
  fi
  mb=$(( (size + 524288) / 1048576 ))
  [ "$mb" = 0 ] && mb="under 1"
  ok "OffGrid Slicer $version ($mb MB)"

  # -------------------------------------------------------------------------
  step "Downloading and checking it"
  zip="$TMP/download.zip"
  if ! fetch "$file_url" "$zip" progress 2>"$TMP/download.err"; then
    rm -f "$zip"
    if grep -qE '\(18\)|transfer closed|[Pp]artial file' "$TMP/download.err"; then
      stop "The download was cut off before the end." \
        "Check this Mac's connection, then run the command again."
    fi
    stop "The download didn't work." \
      "Check this Mac is online, then run the command again." \
      "(curl said: $(tail -1 "$TMP/download.err"))"
  fi
  got_size=$(wc -c <"$zip" | tr -d ' ')
  if [ "$got_size" != "$size" ]; then
    rm -f "$zip"
    stop "The download was cut off: $got_size of $size bytes arrived." \
      "Check this Mac's connection, then run the command again."
  fi
  got_sha=$(shasum -a 256 "$zip" | cut -d' ' -f1)
  if [ "$got_sha" != "$sha" ]; then
    rm -f "$zip"
    stop "The download's fingerprint is wrong, so it was thrown away unopened." \
      "It may have been damaged on the way, or changed by someone." \
      "  expected: $sha" \
      "  got:      $got_sha" \
      "Try again in a few minutes. If it happens again, please tell us."
  fi
  ok "Fingerprint matches (SHA-256 ${sha%"${sha#????????????}"}…)"
  if ! ditto -x -k "$zip" "$TMP/unpacked" 2>"$TMP/unzip.err"; then
    stop "The download couldn't be unpacked." "(ditto said: $(tail -1 "$TMP/unzip.err"))"
  fi
  new="$TMP/unpacked/$APP_NAME"
  if [ ! -x "$new/Contents/MacOS/$EXE" ] || [ "$(plist_value "$new" CFBundleIdentifier)" != "$APP_ID" ]; then
    stop "The download doesn't hold OffGrid Slicer as expected." "Please tell us; try again later."
  fi
  if ! codesign --verify --deep --strict "$new" 2>"$TMP/sign.err"; then
    stop "The app in the download isn't sealed properly (its signature check failed)." \
      "(codesign said: $(tail -1 "$TMP/sign.err"))"
  fi
  ok "Unpacked and checked"

  # -------------------------------------------------------------------------
  step "Putting it in Applications"
  if [ -n "$PREFIX" ]; then
    dest_dir=$PREFIX
    if ! mkdir -p "$dest_dir" 2>/dev/null || [ ! -w "$dest_dir" ]; then
      stop "Can't write into $dest_dir." "Pick a folder you can write to, or leave out --prefix."
    fi
  else
    dest_dir=${OFFGRID_SLICER_SYSTEM_APPS:-/Applications}
    if [ ! -w "$dest_dir" ]; then
      say "  $dest_dir isn't writable for you, so it goes in your own Applications folder."
      dest_dir=${OFFGRID_SLICER_USER_APPS:-$HOME/Applications}
      if ! mkdir -p "$dest_dir" 2>/dev/null || [ ! -w "$dest_dir" ]; then
        stop "Can't write into $dest_dir either." \
          "Download the app from the page and drag it where you like."
      fi
    fi
  fi
  dest="$dest_dir/$APP_NAME"
  old_version=""

  if [ -e "$dest" ] || [ -L "$dest" ]; then
    if [ -L "$dest" ] || [ ! -d "$dest" ] || [ "$(plist_value "$dest" CFBundleIdentifier)" != "$APP_ID" ]; then
      stop "There is already something called \"$APP_NAME\" in $dest_dir that isn't OffGrid Slicer." \
        "Nothing was changed. Rename or move it, then run the command again."
    fi
    old_version=$(plist_value "$dest" CFBundleVersion)
    if [ "$old_version" = "$version" ]; then
      question="OffGrid Slicer $version is already in $dest_dir. Install it again?"
    else
      question="Replace OffGrid Slicer ${old_version:-(unknown version)} in $dest_dir with $version?"
    fi
    if ! ask "$question"; then
      stop "You kept the OffGrid Slicer you have. Nothing was changed." \
        "To replace it without being asked, add --yes:" \
        "  curl -fsSL $SITE/install.sh | sh -s -- --yes"
    fi
    if [ -n "$WAIT_PID" ] && kill -0 "$WAIT_PID" 2>/dev/null; then
      say "  Waiting for OffGrid Slicer to quit..."
      waited=0
      while kill -0 "$WAIT_PID" 2>/dev/null && [ "$waited" -lt 120 ]; do
        sleep 1
        waited=$((waited + 1))
      done
    fi
    if program_running "$dest/Contents/MacOS/$EXE"; then
      stop "OffGrid Slicer is open. Quit it (OffGrid Slicer > Quit, or Cmd+Q)," \
        "then run the command again. Nothing was changed."
    fi
  fi

  # While this runs, an AI app connected to OffGrid Slicer doesn't open it
  # (which would get in the way of replacing it). Only if it has been used.
  support="$HOME/Library/Application Support/OffGrid Slicer"
  if [ -n "${OFFGRID_SLICER_INSTALL_LOCK:-}" ]; then
    LOCK=$OFFGRID_SLICER_INSTALL_LOCK
  elif [ -d "$support" ]; then
    LOCK="$support/installing"
  fi
  [ -n "$LOCK" ] && printf '%s\n' "$$" >"$LOCK" 2>/dev/null

  # Copy in beside it first, then swap: a failed copy leaves the old app
  # working, and a failed swap puts the old one back.
  staging="$dest_dir/.OffGrid Slicer.installing.$$"
  # The old copy gets a plain name, so it is easy to find in the Trash.
  aside="$dest_dir/OffGrid Slicer ${old_version:-old} (replaced).app"
  [ -e "$aside" ] && aside="$dest_dir/OffGrid Slicer ${old_version:-old} (replaced $$).app"
  if [ -e "$staging" ] || [ -e "$aside" ]; then
    stop "A leftover folder from another install is in the way: $staging" \
      "Run the command again."
  fi
  STAGING=$staging
  if ! ditto "$new" "$staging" 2>"$TMP/copy.err"; then
    rm -rf "$staging"
    stop "Couldn't copy the app into $dest_dir." "(ditto said: $(tail -1 "$TMP/copy.err"))" \
      "Check there is free space, then run the command again."
  fi
  had_old=0
  if [ -d "$dest" ]; then
    mv "$dest" "$aside" || { rm -rf "$staging"; stop "Couldn't move the old OffGrid Slicer aside. Nothing was changed."; }
    had_old=1
    ASIDE=$aside
    DEST=$dest
  fi
  if ! mv "$staging" "$dest"; then
    rm -rf "$staging"
    [ "$had_old" = 1 ] && mv "$aside" "$dest"
    stop "Couldn't put the new app in place. Your old OffGrid Slicer is unchanged."
  fi
  # The new app is in place: nothing for cleanup to undo any more.
  STAGING=""
  ASIDE=""
  ok "Installed: $dest"
  if [ "$had_old" = 1 ]; then
    if to_trash "$aside" >/dev/null 2>&1; then
      ok "The previous copy went to the Trash (your settings and projects stay)"
    else
      say "  Note: the previous copy is still in $dest_dir, named"
      say "  \"${aside##*/}\". You can drag it to the Trash."
    fi
  fi

  # -------------------------------------------------------------------------
  step "Opening OffGrid Slicer"
  if [ "$OPEN" = 0 ]; then
    say "Not opened (--no-open)."
  elif env -i HOME="$HOME" USER="${USER:-}" LOGNAME="${LOGNAME:-}" \
    SHELL="${SHELL:-/bin/zsh}" TMPDIR="${TMPDIR:-/tmp/}" \
    PATH=/usr/bin:/bin:/usr/sbin:/sbin \
    "${OFFGRID_SLICER_OPEN:-/usr/bin/open}" "$dest" >/dev/null 2>"$TMP/open.err"; then
    ok "Opened"
  else
    say "  It's installed, but didn't open by itself. Open it from $dest_dir."
  fi

  printf '\n%s%s✓ Done.%s OffGrid Slicer %s is in %s.\n' "$B" "$G" "$O" "$version" "$dest_dir"
  say "To remove it later, drag it from $dest_dir to the Trash."
}

main "$@"
