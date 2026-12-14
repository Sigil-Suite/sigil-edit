#!/usr/bin/env bash
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# Checks the `.dmg` as a user receives it, signed or not: mounts it
# read-only, and checks that it holds `Sigil Edit.app` and a link to
# /Applications, that the app's executable is universal (arm64 and x86_64)
# and executable, that its Info.plist is valid and names the bundle id, and
# that its icon and its Instructions for Use are there. Then checks the window's layout: that the image
# holds the background picture and the volume icon, that the volume has the
# custom-icon flag, and that its `.DS_Store` names the background and gives
# the positions of the app and the Applications link (read with
# tools/dmg-layout, so run from the repository root). Detaches the image on
# exit.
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
ifu="$app/Contents/Resources/SigilEdit-IFU-$version.html"
[[ -s $ifu ]] || fail "Contents/Resources/SigilEdit-IFU-$version.html, the Instructions for Use, is missing"
[[ $(head -n 1 "$ifu") == '<!DOCTYPE html>' ]] ||
  fail "SigilEdit-IFU-$version.html is not the HTML file of the Instructions for Use"

[[ -f "$mount/.background/background.tiff" ]] || fail "The .dmg holds no .background/background.tiff"
[[ -f "$mount/.VolumeIcon.icns" ]] || fail "The .dmg holds no .VolumeIcon.icns"
[[ $(GetFileInfo -aC "$mount") == 1 ]] || fail "The volume does not have the custom-icon flag"
[[ -f "$mount/.DS_Store" ]] || fail "The .dmg holds no .DS_Store"
layout=$(cargo run --quiet --locked -p dmg-layout -- inspect "$mount/.DS_Store") ||
  fail "The .DS_Store could not be read"
grep -qx 'background .background/background.tiff' <<< "$layout" ||
  fail "The .DS_Store does not name .background/background.tiff as the background"
grep -qx 'background-volume Sigil Edit' <<< "$layout" ||
  fail "The .DS_Store's background is not on the volume Sigil Edit"
grep -qE '^position Sigil Edit\.app [0-9]+ [0-9]+$' <<< "$layout" ||
  fail "The .DS_Store gives no position for Sigil Edit.app"
grep -qE '^position Applications [0-9]+ [0-9]+$' <<< "$layout" ||
  fail "The .DS_Store gives no position for Applications"

echo "$(basename "$dmg"): Sigil Edit $version, $archs, with an Applications link, laid out over its background"
