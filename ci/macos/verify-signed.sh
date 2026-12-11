#!/usr/bin/env bash
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# Verifies the signed app and `.dmg` as Gatekeeper will: each must pass
# `codesign --verify --strict`, `spctl --assess` and `stapler validate`.
# Runs every check, then fails if any did not pass. Prints each tool's
# report: the signing authority and notarization status, public parts of the
# signature; nothing secret.
#
#   ci/macos/verify-signed.sh <app> <dmg>

set -uo pipefail

if [[ $# -ne 2 ]]; then
  echo "usage: $0 <app> <dmg>" >&2
  exit 2
fi
app=$1
dmg=$2

failed=0
check() {
  local what=$1
  shift
  echo "== $what"
  if ! "$@"; then
    echo "##[error]Failed: $what" >&2
    failed=$((failed + 1))
  fi
}

check "codesign --verify --strict (app)" codesign --verify --strict --deep --verbose=2 "$app"
check "spctl --assess (app)" spctl --assess --type execute --verbose=4 "$app"
check "stapler validate (app)" xcrun stapler validate "$app"
check "codesign --verify --strict (dmg)" codesign --verify --strict --verbose=2 "$dmg"
check "spctl --assess (dmg)" spctl --assess --type open --context context:primary-signature --verbose=4 "$dmg"
check "stapler validate (dmg)" xcrun stapler validate "$dmg"

if [[ $failed -gt 0 ]]; then
  echo "##[error]$failed signature checks failed" >&2
  exit 1
fi
echo "Signed, notarized and stapled"
