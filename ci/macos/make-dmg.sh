#!/usr/bin/env bash
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# Builds the `.dmg` that delivers the app: a compressed disk image named
# "Sigil Edit" holding `Sigil Edit.app` and a link to /Applications to drag
# it onto. The file is named by macos-bundle,
# `SigilEdit-<version>-macos-universal.dmg`, with the version from
# Cargo.toml. Uses only hdiutil and ditto, which ship with macOS. Prints the
# `.dmg`'s path last. Run from the repository root.
#
#   ci/macos/make-dmg.sh <app> <out-dir>

set -euo pipefail

if [[ $# -ne 2 ]]; then
  echo "usage: $0 <app> <out-dir>" >&2
  exit 2
fi
app=$1
out=$2

name=$(cargo run --quiet --locked -p macos-bundle -- dmg-name Cargo.toml)
dmg="$out/$name"
mkdir -p "$out"
if [[ -e $dmg ]]; then
  echo "##[error]$dmg already exists" >&2
  exit 1
fi

stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT

# ditto keeps the bundle's signature, extended attributes and stapled ticket.
ditto "$app" "$stage/$(basename "$app")"
ln -s /Applications "$stage/Applications"

hdiutil create -volname "Sigil Edit" -srcfolder "$stage" -fs HFS+ -format UDZO "$dmg" > /dev/null
echo "$dmg"
