# Some of make install's decisions, apart from the rest so tests can run
# them (sourced by scripts/install.sh).

# program_running EXE: whether a process is running the program at EXE,
# its command being that path, alone or with arguments. A process whose
# command line only mentions the path (a shell waiting on the install, a
# search for the path) is not one.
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

# how_to_copy REPORT: how to copy the saved error, for the person to do if
# they want to. The clipboard is theirs: make install never writes to it.
how_to_copy() {
  printf 'To copy it for Claude, select the lines between the two markers, or run:\n'
  printf '  pbcopy < "%s"\n' "$1"
}

# install_lock FILE: mark, while this script runs, that make install is
# replacing the app: its process number in FILE. `offgrid-slicer mcp`
# (an AI app's connection) then does not open the app meanwhile, which
# would stop the install. The mark goes when the script ends, however it
# ends; one left by a forced stop names no running install and is ignored.
install_lock() {
  lock_file=$1
  mkdir -p "$(dirname "$lock_file")" && printf '%s\n' "$$" > "$lock_file"
  trap install_unlock EXIT
  trap 'exit 130' INT
  trap 'exit 143' TERM
}

# install_unlock: take the mark away, if it is still this script's.
install_unlock() {
  if [ "$(cat "$lock_file" 2>/dev/null)" = "$$" ]; then
    rm -f "$lock_file"
  fi
}

# open_clean APP: open APP as Finder does, with none of this shell's
# settings. A developer's shell carries its own (RAYON_NUM_THREADS from
# .tools/env.sh, OFFGRID_*, CARGO_*), and `open` hands them on to the app,
# which would then run differently from how people start it (on 3 threads,
# say). Only what every Mac login has is kept. OFFGRID_SLICER_OPEN names a
# program to use in place of /usr/bin/open (for tests).
open_clean() {
  env -i HOME="$HOME" USER="${USER:-}" LOGNAME="${LOGNAME:-}" \
    SHELL="${SHELL:-/bin/zsh}" TMPDIR="${TMPDIR:-/tmp/}" \
    PATH=/usr/bin:/bin:/usr/sbin:/sbin \
    "${OFFGRID_SLICER_OPEN:-/usr/bin/open}" "$@"
}
