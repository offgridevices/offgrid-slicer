#!/bin/sh
# Install OffGrid Slicer on a Mac, from this folder, and open it.
# Usage: make install            (or: sh scripts/install.sh, from this folder)
#        make install CHECK=1    also check formatting, clippy and every test
#
# Steps: which Mac this is; Apple's command line tools; the project's own
# Rust in .tools/rust (fetched from the official Rust site the first time,
# after you say yes, and checked against the fingerprint in
# scripts/rustup-checksums.txt); the libraries the app uses (downloaded
# once, each checked against Cargo.lock); the app is built, put into
# Applications and opened. If a step fails, it stops there, shows what went
# wrong and saves it, with how to copy it (the clipboard is left alone).
#
# Nothing else is installed or changed: Homebrew, and any Rust you already
# have, are left alone and not used.
#
# Switches, for testing this script:
#   OFFGRID_SLICER_YES=1          answer yes to every question
#   OFFGRID_SLICER_TOOLS_DIR=dir  keep the project's Rust in dir, not .tools
#   OFFGRID_SLICER_APPS_DIR=dir   install into dir, not /Applications
#   OFFGRID_SLICER_NO_OPEN=1      do not open the app at the end
#   OFFGRID_SLICER_OPEN=program   stands in for /usr/bin/open
#   OFFGRID_SLICER_MIN_FREE_GB=n  free space needed for a first build (8)
#   OFFGRID_SLICER_XCODE_SELECT=program   stands in for xcode-select
#   OFFGRID_SLICER_INSTALL_LOCK=file      mark the run in file, not in the
#                                 settings folder's "installing"
set -u

cd "$(dirname "$0")/.." || exit 1
root=$(pwd)
. "$root/scripts/install-lib.sh"
# While this runs, an AI app's connection does not open the app (which
# would stop the install at "Installing into Applications").
install_lock "${OFFGRID_SLICER_INSTALL_LOCK:-$HOME/Library/Application Support/OffGrid Slicer/installing}"
logs="$root/target/install"
mkdir -p "$logs"
app_name="OffGrid Slicer.app"
built="$root/target/release/$app_name"
check=${CHECK:-0}
case "$check" in 1 | yes | true) check=1 ;; *) check=0 ;; esac
steps=7
[ "$check" = 1 ] && steps=8

if [ -t 1 ]; then
  bold=$(printf '\033[1m'); red=$(printf '\033[31m'); green=$(printf '\033[32m'); dim=$(printf '\033[2m'); off=$(printf '\033[0m')
else
  bold=""; red=""; green=""; dim=""; off=""
fi
n=0

step() {
  n=$((n + 1))
  printf '\n%s[%s/%s] %s%s\n' "$bold" "$n" "$steps" "$1" "$off"
}

ok() {
  printf '%s✓%s %s\n' "$green" "$off" "$1"
}

# fail STEP_NAME LOG_FILE: show the error, save it, say how to copy it, stop.
fail() {
  name=$1; log=$2
  report="$logs/error.txt"
  {
    echo "make install stopped at: $name"
    echo "Folder: $root"
    echo "When: $(date)"
    echo
    if [ -f "$log" ]; then
      # The lines that say what is wrong, with a little around them; all of
      # it when nothing matches.
      if grep -nE '^(error|warning)(\[|:)|^test .* FAILED|panicked at|^thread .* panicked|^---- .* stdout ----|^Diff in |FAILED|^failures:' "$log" >/dev/null; then
        grep -E -A12 '^(error|warning)(\[|:)|^thread .* panicked|panicked at|^---- .* stdout ----|^Diff in ' "$log" | head -150
        grep -E '^test .* FAILED|test result: FAILED' "$log" | head -40
      else
        tail -60 "$log"
      fi
    fi
  } > "$report"
  printf '\n%s%s✗ make install stopped at: %s%s\n' "$bold" "$red" "$name" "$off"
  printf '%s------------------------------- copy from here -------------------------------%s\n' "$dim" "$off"
  cat "$report"
  printf '%s-------------------------------- copy to here --------------------------------%s\n' "$dim" "$off"
  how_to_copy "$report"
  printf 'Full output: %s\n' "$log"
  exit 1
}

# stop_with STEP_NAME LOG_FILE MESSAGE...: fail with these lines as the error.
stop_with() {
  name=$1; log=$2; shift 2
  printf '%s\n' "$@" > "$log"
  fail "$name" "$log"
}

# run STEP_NAME LOG_FILE COMMAND...: run quietly into the log; fail on error.
run() {
  name=$1; log=$2; shift 2
  if "$@" > "$log" 2>&1; then
    ok "$name"
  else
    fail "$name" "$log"
  fi
}

# ask QUESTION: yes or no from the person at the keyboard. No keyboard (a
# script or an agent running this) means no, unless OFFGRID_SLICER_YES=1.
ask() {
  if [ "${OFFGRID_SLICER_YES:-}" = 1 ]; then
    printf '%s yes (OFFGRID_SLICER_YES=1)\n' "$1"
    return 0
  fi
  if ! { : < /dev/tty; } 2>/dev/null; then
    printf '%s\n(No keyboard to answer: run make install yourself in Terminal, or set OFFGRID_SLICER_YES=1.)\n' "$1"
    return 1
  fi
  printf '%s [y/N] ' "$1"
  read -r answer < /dev/tty || return 1
  case "$answer" in y | Y | yes | Yes | YES) return 0 ;; *) return 1 ;; esac
}

# ---------------------------------------------------------------------------
step "Looking at this Mac"
case "$(uname -m)" in
  arm64) platform=aarch64-apple-darwin; chip="Apple Silicon" ;;
  x86_64)
    if [ "$(sysctl -n sysctl.proc_translated 2>/dev/null)" = 1 ]; then
      # Terminal runs under Rosetta on an Apple Silicon Mac: build for the
      # Mac's own chip anyway.
      platform=aarch64-apple-darwin; chip="Apple Silicon (Terminal runs under Rosetta)"
    else
      platform=x86_64-apple-darwin; chip="Intel"
    fi ;;
  *) stop_with "Looking at this Mac" "$logs/1-mac.log" \
       "This Mac's processor ($(uname -m)) is not one OffGrid Slicer is built for." ;;
esac
macos=$(sw_vers -productVersion 2>/dev/null || echo 0)
major=${macos%%.*}
if [ "$major" -lt 13 ] 2>/dev/null; then
  stop_with "Looking at this Mac" "$logs/1-mac.log" \
    "This Mac runs macOS $macos. OffGrid Slicer needs macOS 13 (Ventura) or newer." \
    "Update macOS in System Settings > General > Software Update, then run make install again."
fi
tools=${OFFGRID_SLICER_TOOLS_DIR:-$root/.tools}
first_build=0
[ -x "$tools/rust/cargo/bin/cargo" ] && [ -f "$built/Contents/MacOS/offgrid-slicer" ] || first_build=1
need_gb=2
[ "$first_build" = 1 ] && need_gb=${OFFGRID_SLICER_MIN_FREE_GB:-8}
free_gb=$(df -Pk "$root" | awk 'NR==2 {printf "%d", $4 / 1048576}')
ok "macOS $macos on $chip, $free_gb GB free"
if [ "$free_gb" -lt "$need_gb" ]; then
  stop_with "Looking at this Mac" "$logs/1-mac.log" \
    "Building OffGrid Slicer needs about $need_gb GB of free space; this Mac has $free_gb GB." \
    "Free some space (System Settings > General > Storage), then run make install again."
fi

# ---------------------------------------------------------------------------
step "Checking Apple's command line tools"
xcode_select=${OFFGRID_SLICER_XCODE_SELECT:-/usr/bin/xcode-select}
if "$xcode_select" -p > "$logs/2-apple.log" 2>&1 && /usr/bin/xcrun --find clang >> "$logs/2-apple.log" 2>&1; then
  ok "Apple's command line tools are there"
else
  echo "OffGrid Slicer is built with Apple's command line tools (the compiler and"
  echo "linker). They are missing. Apple installs them in its own window, from"
  echo "Apple, in a few minutes; nothing else is installed."
  if ask "Open Apple's installer now?"; then
    "$xcode_select" --install >> "$logs/2-apple.log" 2>&1 || true
    stop_with "Checking Apple's command line tools" "$logs/2-apple.log" \
      "Apple's installer is open: click Install and wait for it to finish." \
      "Then run make install again."
  fi
  stop_with "Checking Apple's command line tools" "$logs/2-apple.log" \
    "Apple's command line tools are needed and were not installed." \
    "Install them with: xcode-select --install   then run make install again."
fi

# ---------------------------------------------------------------------------
step "Checking the project's own Rust"
export RUSTUP_HOME="$tools/rust/rustup"
export CARGO_HOME="$tools/rust/cargo"
export PATH="$CARGO_HOME/bin:$PATH"
if [ ! -x "$CARGO_HOME/bin/rustup" ]; then
  others=""
  command -v brew >/dev/null 2>&1 && brew list --formula rust >/dev/null 2>&1 && others="$others Homebrew's Rust,"
  [ -x "$HOME/.cargo/bin/rustup" ] && others="$others your own rustup,"
  echo "OffGrid Slicer is written in Rust. The project keeps its own copy of Rust"
  echo "in $tools (about 1.5 GB), so nothing on the Mac is changed."
  if [ -n "$others" ]; then
    echo "Already on this Mac:${others%,}. They are left alone and not used."
  fi
  echo "It comes from the official Rust site, static.rust-lang.org, and the"
  echo "download is checked against the fingerprint saved in this project."
  if ! ask "Download Rust into the project now?"; then
    stop_with "Checking the project's own Rust" "$logs/3-rust.log" \
      "Rust is needed to build OffGrid Slicer and was not downloaded." \
      "Run make install again and answer y to download it."
  fi
  sums="$root/scripts/rustup-checksums.txt"
  version=$(awk '$1 == "version" {print $2}' "$sums")
  want=$(awk -v p="$platform" '$1 == p && $2 == "rustup-init" {print $3}' "$sums")
  [ -n "$version" ] && [ -n "$want" ] || stop_with "Checking the project's own Rust" "$logs/3-rust.log" \
    "scripts/rustup-checksums.txt has no fingerprint for $platform."
  mkdir -p "$tools/download"
  init="$tools/download/rustup-init"
  rm -f "$init"
  url="https://static.rust-lang.org/rustup/archive/$version/$platform/rustup-init"
  printf 'Downloading %s\n' "$url"
  if ! /usr/bin/curl --proto '=https' --tlsv1.2 -fSL --retry 2 -o "$init" "$url" > "$logs/3-rust.log" 2>&1; then
    rm -f "$init"
    fail "Downloading Rust (is the Mac online?)" "$logs/3-rust.log"
  fi
  got=$(/usr/bin/shasum -a 256 "$init" | awk '{print $1}')
  if [ "$got" != "$want" ]; then
    rm -f "$init"
    stop_with "Checking the Rust download" "$logs/3-rust.log" \
      "The downloaded Rust installer is not the expected file, so it was deleted and not run." \
      "Expected fingerprint: $want" "Downloaded file:      $got" \
      "Try again later; if it keeps happening, do not install, and ask for help."
  fi
  ok "Rust installer $version downloaded and its fingerprint matches"
  chmod +x "$init"
  if ! "$init" -y --no-modify-path --profile minimal --default-toolchain none >> "$logs/3-rust.log" 2>&1; then
    rm -f "$init"
    fail "Setting up the project's own Rust" "$logs/3-rust.log"
  fi
  rm -f "$init"
fi
# The version rust-toolchain.toml names (rustup checks each download
# against Rust's release list).
if ! { rustup toolchain install && cargo --version; } > "$logs/3-rust.log" 2>&1; then
  fail "Setting up the project's own Rust" "$logs/3-rust.log"
fi
ok "$(tail -1 "$logs/3-rust.log")"

# ---------------------------------------------------------------------------
step "Getting the libraries OffGrid Slicer uses"
if cargo fetch --locked --offline > "$logs/4-fetch.log" 2>&1; then
  ok "Already here"
else
  echo "Downloading them once from crates.io (Rust's official library site);"
  echo "each is checked against the fingerprint in Cargo.lock."
  run "Libraries downloaded and checked" "$logs/4-fetch.log" cargo fetch --locked
fi

# ---------------------------------------------------------------------------
if [ "$check" = 1 ]; then
  step "Checking the code (formatting, clippy, every test: a few minutes)"
  run "Code formatting" "$logs/5-format.log" cargo fmt --all --check
  run "No mistakes found by clippy" "$logs/5-clippy.log" \
    cargo clippy --offline --locked --workspace --all-targets -- -D warnings
  run "All tests pass" "$logs/5-tests.log" cargo test --offline --locked --workspace --no-fail-fast
  grep -E '^test result:' "$logs/5-tests.log" | awk '{p+=$4} END {printf "  %d tests passed\n", p}'
fi

# ---------------------------------------------------------------------------
if [ "$first_build" = 1 ]; then
  step "Building the app (the first time takes 5 to 15 minutes)"
else
  step "Building the app"
fi
run "App built" "$logs/6-build.log" sh scripts/bundle-macos.sh
if [ ! -d "$built/Contents/Resources/fonts" ]; then
  printf '  Note: the fonts were not found, so the app uses its built-in fonts.\n'
fi

# ---------------------------------------------------------------------------
step "Installing into Applications"
dest_dir=${OFFGRID_SLICER_APPS_DIR:-/Applications}
if [ ! -w "$dest_dir" ]; then
  dest_dir="$HOME/Applications"
  mkdir -p "$dest_dir"
fi
dest="$dest_dir/$app_name"
if program_running "$dest/Contents/MacOS/offgrid-slicer"; then
  stop_with "Installing into Applications" "$logs/7-install.log" \
    "OffGrid Slicer is open from $dest." \
    "Quit it (OffGrid Slicer > Quit, or Cmd+Q), then run make install again."
fi
# The app before it was renamed. It goes to the Trash (so it can be put
# back) once the new one is installed; it must not be open then.
old_app="$dest_dir/Resin Slicer.app"
if program_running "$old_app/Contents/MacOS/resin-slicer"; then
  stop_with "Installing into Applications" "$logs/7-install.log" \
    "Resin Slicer (the app's old name) is open from $old_app." \
    "Quit it (Cmd+Q), then run make install again."
fi
# Copy beside, then swap, so a failed copy leaves the old app working.
{
  rm -rf "$dest.new" &&
  /usr/bin/ditto "$built" "$dest.new" &&
  rm -rf "$dest" &&
  mv "$dest.new" "$dest" &&
  /usr/bin/codesign --verify --deep "$dest"
} > "$logs/7-install.log" 2>&1 || fail "Installing into Applications" "$logs/7-install.log"
ok "Installed: $dest"
if [ -d "$old_app" ]; then
  if /usr/bin/trash "$old_app" > "$logs/7-old-app.log" 2>&1; then
    ok "Moved the old Resin Slicer app to the Trash (your settings and projects carry over)"
  else
    printf '  Note: the old Resin Slicer app is still in %s; you can drag it to the Trash.\n' "$dest_dir"
  fi
fi

# ---------------------------------------------------------------------------
step "Opening OffGrid Slicer"
if [ -n "${OFFGRID_SLICER_NO_OPEN:-}" ]; then
  echo "Not opened (OFFGRID_SLICER_NO_OPEN is set)."
else
  run "OffGrid Slicer opened" "$logs/8-open.log" open_clean "$dest"
fi

printf '\n%s%s✓ Done.%s OffGrid Slicer is in %s' "$bold" "$green" "$off" "$dest_dir"
if [ -z "${OFFGRID_SLICER_NO_OPEN:-}" ]; then printf ' and open now'; fi
printf '.\n'
printf 'If something goes wrong while you use it: Help > Show log files.\n'
