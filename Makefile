# OffGrid Slicer on a Mac. Every target uses the project's own Rust in .tools
# (make install sets it up the first time). On Windows, make.cmd takes the
# same words: make install.

.PHONY: help install check check-windows test build run release test-installer

# Optional: an OffGrid brand folder to take the fonts from instead of
# assets/fonts (same fonts; for trying new ones before they are copied).
BRAND ?=
export BRAND

# make install CHECK=1 also checks formatting, clippy and every test first.
CHECK ?= 0
export CHECK

help:
	@echo "make install          build the app, put it in Applications and open it"
	@echo "make install CHECK=1  the same, after formatting, clippy and every test"
	@echo "make check            formatting, clippy and every test, without building the app"
	@echo "make check-windows    clippy for Windows, from this Mac (no Windows needed)"
	@echo "make build            build target/release/OffGrid Slicer.app"
	@echo "make run              build and open the app from target/release"
	@echo "make release          build the app for other Macs and pack it in target/dist (uploads nothing)"
	@echo "make test-installer   try site/install.sh against a pretend web site on this Mac"

install:
	@sh scripts/install.sh

check:
	@. ./scripts/rust-env.sh && cargo fmt --all --check && \
	  cargo clippy --offline --locked --workspace --all-targets -- -D warnings && \
	  cargo test --offline --locked --workspace

# Every crate as Windows would build it, without linking. Needs Rust's
# Windows library once: rustup target add x86_64-pc-windows-msvc (about
# 30 MB).
WIN := --target x86_64-pc-windows-msvc --offline --locked
check-windows:
	@. ./scripts/rust-env.sh && \
	  cargo clippy $(WIN) --workspace --exclude rs-cli --exclude rs-orient --all-targets --no-default-features -- -D warnings && \
	  cargo clippy $(WIN) -p rs-orient --no-default-features --all-targets -- -D warnings && \
	  cargo clippy $(WIN) -p rs-cli --bins -- -D warnings

test:
	@. ./scripts/rust-env.sh && cargo test --offline --locked --workspace

build:
	@sh scripts/bundle-macos.sh

run: build
	@open "target/release/OffGrid Slicer.app"

# The app for other people's Macs, zipped with its fingerprint and the
# version list, in target/dist as the web site serves them. Uploads
# nothing. A full release build: it takes a while.
release:
	@sh scripts/release-macos.sh

# The one-line installer (site/install.sh) against a pretend web site on
# 127.0.0.1, installing into a test folder, never Applications. Quick; it
# builds nothing (a small stand-in app), and with target/dist from make
# release it also installs the real app once, into the test folder.
test-installer:
	@sh scripts/test-installer.sh
