#!/usr/bin/env bash
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# Builds the `.dmg` that delivers the app: a compressed disk image named
# "Sigil Edit" holding `Sigil Edit.app` and a link to /Applications to drag
# it onto, laid out as an install window. The file is named by
# macos-bundle, `SigilEdit-<version>-macos-universal.dmg`, with the version
# from Cargo.toml. Prints the `.dmg`'s path last. Run from the repository
# root.
#
# The layout is written by the build, not by Finder: tools/dmg-layout
# renders the background picture from assets/dmg/background.svg at 1× and
# 2× and writes the window's `.DS_Store`; tiffutil joins the two pictures
# into one TIFF, as Finder needs for a sharp background on a Retina screen;
# the app's own `.icns` becomes the volume's icon, `.VolumeIcon.icns`. The
# image is built writable, the volume's custom-icon flag set and the layout
# hidden on it, and then converted to a compressed, read-only image. No
# AppleScript, no Finder and no signed-in user: only hdiutil, ditto,
# tiffutil, SetFile and chflags, which ship with macOS and its command line
# tools, and cargo.
#
#   ci/macos/make-dmg.sh <app> <out-dir>

set -euo pipefail
# A command that fails is named: a quiet one (hdiutil -quiet) otherwise ends
# the script with no message (run 20261214.10).
trap 'echo "##[error]make-dmg.sh line $LINENO: $BASH_COMMAND failed" >&2' ERR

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

work=$(mktemp -d)
stage="$work/stage"
rw="$work/rw.dmg"
mount="$work/mount"
attached=false
cleanup() {
  if $attached; then
    hdiutil detach "$mount" -quiet || hdiutil detach "$mount" -force -quiet || true
  fi
  rm -rf "$work"
}
trap cleanup EXIT
mkdir "$stage" "$mount"

# ditto keeps the bundle's signature, extended attributes and stapled ticket.
ditto "$app" "$stage/$(basename "$app")"
ln -s /Applications "$stage/Applications"

# The layout: .background/background.png and background@2x.png, and
# .DS_Store, whose background is .background/background.tiff.
cargo run --quiet --locked -p dmg-layout -- stage \
  assets/dmg/background.svg crates/sigiledit/ui/fonts/IBMPlexSans-SemiBold.ttf "$stage" > /dev/null
tiffutil -cathidpicheck "$stage/.background/background.png" "$stage/.background/background@2x.png" \
  -out "$stage/.background/background.tiff" > /dev/null
rm "$stage/.background/background.png" "$stage/.background/background@2x.png"

# The volume's icon is the app's: the .icns tools/icon-gen made for the
# bundle.
icon=$(plutil -extract CFBundleIconFile raw -o - "$app/Contents/Info.plist")
cp "$app/Contents/Resources/$icon.icns" "$stage/.VolumeIcon.icns"

# hdiutil on the hosted agents now and then fails at once with "Resource
# busy" (run 20261213.8): something holds the image for a moment. Each
# hdiutil call that makes an image is tried up to four times, waiting a
# little longer each time, and the last failure ends the script.
hdiutil_retry() {
  local try
  for try in 1 2 3; do
    if hdiutil "$@"; then
      return 0
    fi
    echo "hdiutil $1 failed (try $try of 4); trying again in $((try * 10)) s" >&2
    sleep $((try * 10))
  done
  hdiutil "$@"
}

hdiutil_retry create -ov -volname "Sigil Edit" -srcfolder "$stage" -fs HFS+ -format UDRW "$rw" > /dev/null

# -nobrowse keeps Finder away from the volume, and the mount point is ours,
# so an image left mounted at /Volumes/Sigil Edit cannot be in the way.
hdiutil attach "$rw" -readwrite -nobrowse -noautoopen -mountpoint "$mount" > /dev/null
attached=true
# The custom-icon flag tells Finder to show .VolumeIcon.icns for the volume.
SetFile -a C "$mount"
chflags hidden "$mount/.background" "$mount/.VolumeIcon.icns" "$mount/.DS_Store"
# Anything macOS wrote while the volume was mounted.
rm -rf "$mount/.fseventsd" "$mount/.Trashes"
# Detaching can meet "Resource busy" too: tried as the calls above are,
# forced on the later tries.
detach_retry() {
  local try
  for try in 1 2 3; do
    if hdiutil detach "$mount" -quiet || hdiutil detach "$mount" -force -quiet; then
      return 0
    fi
    echo "hdiutil detach failed (try $try of 4); trying again in $((try * 10)) s" >&2
    sleep $((try * 10))
  done
  hdiutil detach "$mount" -force
}
detach_retry
attached=false

hdiutil_retry convert "$rw" -ov -format UDZO -o "$dmg" > /dev/null
echo "$dmg"
