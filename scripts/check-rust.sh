#!/usr/bin/env bash
# SPDX-License-Identifier: MIT OR Apache-2.0
# SPDX-FileCopyrightText: The consent-server contributors
# The checks of the Rust code.
#
#   scripts/check-rust.sh lint     format and clippy
#   scripts/check-rust.sh          everything CI runs: lint, documentation,
#                                  tests, the oldest supported Rust, and
#                                  cargo-deny
#
# Needs cargo-nextest and cargo-deny (scripts/tools.sh) for the second form.
set -euo pipefail
cd "$(dirname "$0")/.."

cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
case "${1:-}" in
  lint) exit 0 ;;
  "") ;;
  *) echo "usage: scripts/check-rust.sh [lint]" >&2; exit 2 ;;
esac

RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --locked
cargo nextest run --workspace --locked --no-fail-fast
# cargo-nextest runs no documentation tests.
cargo test --workspace --locked --doc

# Each crate builds with the Rust its manifest names, and with nothing newer
# than it by accident.
for manifest in crates/*/Cargo.toml; do
  oldest="$(sed -n 's/^rust-version = "\(.*\)"$/\1/p' "$manifest")"
  [ -n "$oldest" ] || { echo "check-rust: $manifest names no rust-version" >&2; exit 1; }
  rustup toolchain install "$oldest" --profile minimal --no-self-update
  cargo "+$oldest" check -p "$(basename "$(dirname "$manifest")")" --locked
done

# The tests start a server that also checks itself. Nobody gets that part with an installation.
cargo build -p consent-server --bin consent-server --locked
if grep -qa CONSENT_SERVER_TEST_WITNESS "${CARGO_TARGET_DIR:-target}/debug/consent-server"; then
  echo "check-rust: the server without its feature \"witness\" has the witness all the same" >&2
  exit 1
fi

cargo-deny --all-features check
echo "check-rust: ok"
