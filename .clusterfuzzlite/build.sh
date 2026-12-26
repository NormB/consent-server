#!/bin/bash -eu
# SPDX-License-Identifier: MIT OR Apache-2.0
# SPDX-FileCopyrightText: The consent-server contributors
# Builds every fuzz target for ClusterFuzzLite. It runs inside the builder
# image, which sets $SRC, $OUT and the sanitizer flags.
cd "$SRC/consent-server/fuzz"

# The image sets RUSTUP_TOOLCHAIN to its own nightly, which overrides
# fuzz/rust-toolchain.toml; use the one that file names.
RUSTUP_TOOLCHAIN="$(sed -n 's/^channel = "\(.*\)"$/\1/p' rust-toolchain.toml)"
export RUSTUP_TOOLCHAIN

cargo fuzz build -O --debug-assertions
release="$SRC/consent-server/fuzz/target/$(rustc -vV | sed -n 's|^host: ||p')/release"

# The targets come from fuzz/Cargo.toml.
built=0
for target in $(cargo fuzz list); do
  cp "$release/$target" "$OUT/"
  zip -j -q "$OUT/${target}_seed_corpus.zip" seeds/"$target"/*
  built=$((built + 1))
done
if [ "$built" -eq 0 ]; then
  echo "build.sh: cargo fuzz list gave no targets" >&2
  exit 1
fi
echo "build.sh: built $built fuzz targets"
