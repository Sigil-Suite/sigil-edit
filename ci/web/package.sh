#!/usr/bin/env bash
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# Packages the web build (requirement 1.3) as one folder of static files,
# ready to serve from any static host: `index.html` (the editor's canvas
# and the unsupported-browser page), `start.js`, `support.js` and
# `unsupported.js`, which decide which of the two shows, the JavaScript
# glue `wasm-bindgen` writes (`sigiledit.js` and its `snippets`), the
# WebAssembly (`sigiledit_bg.wasm`), and the favicon, web app icons and
# manifest `icon-gen web` generates from the one icon source, and the
# Instructions for Use as one self-contained HTML file, `ifu.html`, which
# Help › Instructions for Use opens in a new tab (`tools/ifu`). There is no
# server code. The folder is emptied first. Needs the
# wasm32-unknown-unknown target and `wasm-bindgen` at the version of
# `wasm-bindgen` in Cargo.lock. Run from the repository root.
#
# With --test-hook, the build has the smoke test's hook (the
# `web-test-hook` feature); the published build never does.
#
#   ci/web/package.sh <out-dir> [--test-hook]

set -euo pipefail

if [[ $# -lt 1 || $# -gt 2 || ($# -eq 2 && $2 != --test-hook) ]]; then
  echo "usage: $0 <out-dir> [--test-hook]" >&2
  exit 2
fi
out=$1
features=()
if [[ $# -eq 2 ]]; then
  features=(--features web-test-hook)
fi

target=wasm32-unknown-unknown
# The library as a `cdylib` for the browser; the desktop builds keep it an
# `rlib` (crates/sigiledit/Cargo.toml).
cargo rustc --release --locked -p sigiledit --lib --target "$target" \
  --crate-type cdylib "${features[@]}"

wasm=target/$target/release/sigiledit.wasm
rm -rf "$out"
mkdir -p "$out"
wasm-bindgen --target web --no-typescript --out-name sigiledit --out-dir "$out" "$wasm"
cp crates/sigiledit/web/index.html crates/sigiledit/web/start.js \
  crates/sigiledit/web/support.js crates/sigiledit/web/unsupported.js "$out/"
cargo run --quiet --release --locked -p icon-gen -- web assets/icon/sigiledit-icon.svg "$out" >/dev/null
cargo run --quiet --release --locked -p ifu -- html "$out/ifu.html" >/dev/null
if [[ ! -s $out/ifu.html ]]; then
  echo "##[error]the web build has no Instructions for Use (ifu.html)" >&2
  exit 1
fi

# Static files only: HTML, JavaScript, WebAssembly, icons and the manifest.
unexpected=$(find "$out" -type f ! \( -name '*.html' -o -name '*.js' -o -name '*.wasm' \
  -o -name '*.png' -o -name '*.ico' -o -name '*.webmanifest' \) -print)
if [[ -n $unexpected ]]; then
  echo "##[error]the web build holds files that are not static web files: $unexpected" >&2
  exit 1
fi
echo "$out"
