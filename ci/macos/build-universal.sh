#!/usr/bin/env bash
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# Builds the unsigned app bundle from the release builds of the targets
# given: joins them into one universal `sigiledit` with `lipo`, checks that
# it holds both Apple Silicon and Intel, generates the `.icns` from
# assets/icon/sigiledit-icon.svg with icon-gen and the Instructions for Use
# from docs/ifu with ifu, and assembles `<out-dir>/app/Sigil Edit.app` with
# macos-bundle, the IFU in its Resources. Signing comes after, so it covers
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

binaries=()
for target in "$@"; do
  binary="target/$target/release/sigiledit"
  if [[ ! -f $binary ]]; then
    echo "##[error]No release build for $target at $binary" >&2
    exit 1
  fi
  binaries+=("$binary")
done

mkdir -p "$out/universal" "$out/app"
universal="$out/universal/sigiledit"
lipo -create "${binaries[@]}" -output "$universal"

# Both architectures, and nothing else (1.2).
archs=$(lipo -archs "$universal" | tr ' ' '\n' | sort | tr '\n' ' ')
if [[ $archs != "arm64 x86_64 " ]]; then
  echo "##[error]The universal binary holds '$archs', not arm64 and x86_64" >&2
  exit 1
fi
echo "Universal binary: $archs"

cargo run --quiet --locked -p icon-gen -- assets/icon/sigiledit-icon.svg "$out/icon" > /dev/null

mkdir -p "$out/ifu"
cargo run --quiet --locked -p ifu -- html "$out/ifu/SigilEdit-IFU.html" > /dev/null

cargo run --quiet --locked -p macos-bundle -- \
  bundle Cargo.toml "$out/app" "$universal" "$out/icon/sigiledit.icns" "$out/ifu/SigilEdit-IFU.html"
