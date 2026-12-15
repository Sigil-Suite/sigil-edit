#!/usr/bin/env bash
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# Builds the unsigned app bundle from the release builds of the targets
# given: joins them into one universal `sigiledit`, and the agent bridge
# into one universal `sigiledit-mcp` (bug 1055), with `lipo`, checks that
# each holds both Apple Silicon and Intel, generates the `.icns` from
# assets/icon/sigiledit-icon.svg with icon-gen and the Instructions for Use
# from docs/ifu with ifu, and assembles `<out-dir>/app/Sigil Edit.app` with
# macos-bundle, the bridge beside `sigiledit` in Contents/MacOS and the IFU
# in its Resources. Signing comes after, so it covers
# the IFU too. Prints the bundle's path
# last. Run from the repository root, after `cargo build --release` for each
# target.
#
#   ci/macos/build-universal.sh <out-dir> <target>...

set -euo pipefail

if [[ $# -lt 2 ]]; then
  echo "usage: $0 <out-dir> <target>..." >&2
  exit 2
fi
out=$1
shift

mkdir -p "$out/universal" "$out/app"

# Joins the release builds of `$1` for every target into one universal
# binary in $out/universal, and checks that it holds both architectures,
# and nothing else (1.2).
universal() {
  local name=$1 target binary archs
  local binaries=()
  for target in "${targets[@]}"; do
    binary="target/$target/release/$name"
    if [[ ! -f $binary ]]; then
      echo "##[error]No release build of $name for $target at $binary" >&2
      exit 1
    fi
    binaries+=("$binary")
  done
  lipo -create "${binaries[@]}" -output "$out/universal/$name"
  archs=$(lipo -archs "$out/universal/$name" | tr ' ' '\n' | sort | tr '\n' ' ')
  if [[ $archs != "arm64 x86_64 " ]]; then
    echo "##[error]The universal $name holds '$archs', not arm64 and x86_64" >&2
    exit 1
  fi
  echo "Universal $name: $archs"
}

targets=("$@")
universal sigiledit
universal sigiledit-mcp

cargo run --quiet --locked -p icon-gen -- assets/icon/sigiledit-icon.svg "$out/icon" > /dev/null

mkdir -p "$out/ifu"
cargo run --quiet --locked -p ifu -- html "$out/ifu/SigilEdit-IFU.html" > /dev/null

cargo run --quiet --locked -p macos-bundle -- \
  bundle Cargo.toml "$out/app" "$out/universal/sigiledit" "$out/universal/sigiledit-mcp" \
  "$out/icon/sigiledit.icns" "$out/ifu/SigilEdit-IFU.html"
