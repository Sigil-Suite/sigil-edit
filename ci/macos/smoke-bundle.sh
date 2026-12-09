#!/usr/bin/env bash
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# Checks the `.dmg` as a user receives it, signed or not: mounts it
# read-only, and checks that it holds `Sigil Edit.app` and a link to
# /Applications, that the app's executable is universal (arm64 and x86_64)
# and executable, that its Info.plist is valid and names the bundle id, and
# that its icon is there. Detaches the image on exit.
#
#   ci/macos/smoke-bundle.sh <dmg>

set -euo pipefail

if [[ $# -ne 1 ]]; then
  echo "usage: $0 <dmg>" >&2
  exit 2
fi
dmg=$1

mount=$(mktemp -d)
attached=false
cleanup() {
  if $attached; then
    hdiutil detach "$mount" -quiet || hdiutil detach "$mount" -force -quiet || true
  fi
  rmdir "$mount" 2> /dev/null || true
}
trap cleanup EXIT

hdiutil attach "$dmg" -nobrowse -readonly -noautoopen -mountpoint "$mount" > /dev/null
attached=true

fail() {
  echo "##[error]$1" >&2
  exit 1
}

app="$mount/Sigil Edit.app"
[[ -d $app ]] || fail "The .dmg holds no Sigil Edit.app"
[[ -L "$mount/Applications" ]] || fail "The .dmg holds no Applications link"
[[ $(readlink "$mount/Applications") == /Applications ]] ||
  fail "The Applications link does not point to /Applications"

executable="$app/Contents/MacOS/sigiledit"
[[ -x $executable ]] || fail "Contents/MacOS/sigiledit is missing or not executable"
archs=$(lipo -archs "$executable" | tr ' ' '\n' | sort | tr '\n' ' ')
[[ $archs == "arm64 x86_64 " ]] || fail "sigiledit holds '$archs', not arm64 and x86_64"

plist="$app/Contents/Info.plist"
plutil -lint "$plist" > /dev/null || fail "Info.plist is not a valid property list"
id=$(plutil -extract CFBundleIdentifier raw -o - "$plist")
[[ $id == com.sigil-suite.sigiledit ]] || fail "The bundle id is '$id'"
icon=$(plutil -extract CFBundleIconFile raw -o - "$plist")
[[ -f "$app/Contents/Resources/$icon.icns" ]] || fail "Contents/Resources/$icon.icns is missing"

version=$(plutil -extract CFBundleShortVersionString raw -o - "$plist")
echo "$(basename "$dmg"): Sigil Edit $version, $archs, with an Applications link"
