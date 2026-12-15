#!/usr/bin/env bash
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# Checks the `.dmg` as a user receives it, signed or not: mounts it
# read-only, and checks that it holds `Sigil Edit.app` and a link to
# /Applications, that the app's executable is universal (arm64 and x86_64)
# and executable, that the agent bridge, sigiledit-mcp, is beside it,
# universal and executable, and starts: run once from the mounted image, it
# answers an MCP initialize with a JSON-RPC reply, or with an error while
# agent access is off (bug 1055), that its Info.plist is valid and names the
# bundle id, and that its icon and its Instructions for Use are there. Then checks the window's layout: that the image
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
work=$(mktemp -d)
attached=false
cleanup() {
  if $attached; then
    hdiutil detach "$mount" -quiet || hdiutil detach "$mount" -force -quiet || true
  fi
  rmdir "$mount" 2> /dev/null || true
  rm -rf "$work"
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

# The agent bridge (bug 1055), beside the app's executable, which it
# starts headless when nothing listens.
bridge="$app/Contents/MacOS/sigiledit-mcp"
[[ -f $bridge && -x $bridge ]] || fail "Contents/MacOS/sigiledit-mcp, the agent bridge, is missing or not executable"
bridge_archs=$(lipo -archs "$bridge" | tr ' ' '\n' | sort | tr '\n' ' ')
[[ $bridge_archs == "arm64 x86_64 " ]] || fail "sigiledit-mcp holds '$bridge_archs', not arm64 and x86_64"
# One MCP initialize on its input, which then ends, and its first line of
# output, within 60 seconds: macOS has no `timeout`, so perl's alarm ends
# it. Agent access is off on the agent, so the expected answer is an
# error; a reply passes too. Either must be JSON-RPC, for id 1. `exec {
# $ARGV[0] } @ARGV` runs the path as it is: `exec @ARGV` with one argument
# splits it at spaces, and the app is "Sigil Edit.app" (run 20261214.10).
initialize='{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"smoke-bundle","version":"1"}}}'
reply="$work/initialize-reply.json"
perl -e 'alarm shift; exec { $ARGV[0] } @ARGV or die "could not start $ARGV[0]: $!"' 60 "$bridge" \
  <<< "$initialize" 2> "$work/bridge-stderr.txt" | head -n 1 > "$reply" || true
[[ -s $reply ]] || fail "sigiledit-mcp answered nothing to an MCP initialize within 60 seconds: $(cat "$work/bridge-stderr.txt")"
[[ $(plutil -extract jsonrpc raw -o - "$reply" 2> /dev/null) == 2.0 ]] ||
  fail "sigiledit-mcp's answer to an MCP initialize is not JSON-RPC 2.0: $(cat "$reply")"
[[ $(plutil -extract id raw -o - "$reply" 2> /dev/null) == 1 ]] ||
  fail "sigiledit-mcp's answer to an MCP initialize is not for its id: $(cat "$reply")"
if plutil -extract error xml1 -o /dev/null "$reply" > /dev/null 2>&1; then
  bridge_answer="an error, as while agent access is off"
else
  bridge_answer="a reply"
fi
echo "sigiledit-mcp answered an MCP initialize with $bridge_answer"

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

echo "$(basename "$dmg"): Sigil Edit $version, $archs, with the agent bridge and an Applications link, laid out over its background"
