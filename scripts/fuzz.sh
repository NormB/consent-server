#!/usr/bin/env bash
# SPDX-License-Identifier: MIT OR Apache-2.0
# SPDX-FileCopyrightText: The consent-server contributors
# Runs the fuzz targets in fuzz/. Needs cargo-fuzz; rustup fetches the
# nightly that fuzz/rust-toolchain.toml names.
#
#   scripts/fuzz.sh list                 the targets, one on each line
#   scripts/fuzz.sh run TARGET SECONDS   run one from its seeds
#
# fuzz/seeds/<target>/ is only read. What libFuzzer adds goes to
# fuzz/corpus/<target>/, and an input that crashes the target to
# fuzz/artifacts/<target>/; git ignores both.
set -euo pipefail
fuzz="$(cd "$(dirname "$0")/.." && pwd)/fuzz"

usage() {
  echo "usage: scripts/fuzz.sh list | run TARGET SECONDS" >&2
  exit 2
}

# cargo runs in fuzz/, so that its rust-toolchain.toml counts.
cd "$fuzz"
case "${1:-}" in
  list)
    cargo fuzz list
    ;;
  run)
    [ "$#" = 3 ] || usage
    target="$2" seconds="$3"
    # libFuzzer reads 0 as "no limit".
    [[ "$seconds" =~ ^[1-9][0-9]*$ ]] || usage
    [ -d "seeds/$target" ] || { echo "fuzz.sh: no seeds for a target '$target'" >&2; exit 2; }
    mkdir -p "corpus/$target"
    # Without --target, cargo fuzz takes the platform it was built for itself,
    # which for a static program has no sanitizer.
    host="$(rustc -vV | sed -n 's/^host: //p')"
    # An input that takes 10 seconds or 1 GB is a finding.
    cargo fuzz run --fuzz-dir "$fuzz" --target "$host" "$target" "corpus/$target" "seeds/$target" -- \
      -max_total_time="$seconds" -timeout=10 -rss_limit_mb=1024 -print_final_stats=1
    ;;
  *) usage ;;
esac
