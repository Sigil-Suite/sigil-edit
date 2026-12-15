#!/usr/bin/env bash
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# Verifies the signed app and `.dmg` as Gatekeeper will: each must pass
# `codesign --verify --strict`, `spctl --assess` and `stapler validate`.
# The agent bridge in the app, Contents/MacOS/sigiledit-mcp, must pass
# `codesign --verify --strict` on its own and carry the hardened runtime.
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
bridge="$app/Contents/MacOS/sigiledit-mcp"
check "codesign --verify --strict (bridge)" codesign --verify --strict --verbose=2 "$bridge"
# `codesign -d` prints the flags, `runtime` among them, on stderr. Its whole
# report is read before it is matched: `grep -q` in a pipe stops reading at
# the match, codesign then dies of SIGPIPE writing the rest, and pipefail
# fails the check on a bridge that has the runtime (run 20261214.5).
bridge_runtime() {
  local report flags
  report=$(codesign -d --verbose=2 "$bridge" 2>&1) || {
    echo "$report"
    return 1
  }
  flags=$(grep -m 1 'flags=' <<< "$report")
  echo "$flags"
  [[ $flags == *runtime* ]]
}
check "hardened runtime (bridge)" bridge_runtime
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
