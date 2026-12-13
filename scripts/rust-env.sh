# Source this from the repository root to use the project's own Rust in
# .tools/rust (nothing is installed globally); scripts/install.sh sets it up
# on a fresh Mac. A copy without .tools (a git worktree) keeps whatever
# Rust the calling shell already set up.
RS_TOOLS="$(pwd)/.tools"
if [ -d "$RS_TOOLS/rust/cargo/bin" ]; then
  export RUSTUP_HOME="$RS_TOOLS/rust/rustup"
  export CARGO_HOME="$RS_TOOLS/rust/cargo"
  export PATH="$CARGO_HOME/bin:$PATH"
fi
