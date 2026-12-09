#!/usr/bin/env bash
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# Signs `Sigil Edit.app` or the `.dmg` with the Developer ID Application
# certificate, notarizes it with notarytool, and staples the ticket to it.
# The app is signed with the hardened runtime and a secure timestamp.
#
#   ci/macos/sign-and-notarize.sh <app-or-dmg>
#
# Runs only in the signed runs (nightly and manual runs of `main`), which
# map these into its environment (ci/templates/macos-package.yml):
#
#   CERT_P12_PATH            the secure file sigil-developer-id.p12
#   NOTARY_KEY_PATH          the secure file sigil-notary-key.p8
#   APPLE_CERT_PASSWORD      the .p12's password (secret)
#   APPLE_TEAM_ID            the team of the certificate
#   APPLE_NOTARY_KEY_ID      the App Store Connect API key's id
#   APPLE_NOTARY_ISSUER_ID   the API key's issuer id
#
# The certificate goes into a temporary keychain, deleted on exit, that only
# codesign may use, with Apple's Developer ID G2 intermediate certificate,
# without which macOS cannot trust the certificate. A .p12 exported from
# Keychain Access may hold the intermediate already (ours does); if not, the
# public copy downloaded from Apple, checked against its SHA-256, is added.
# No secret is printed: this script never runs with
# `set -x`, never echoes a variable above, and sends the output of every
# `security` command that could show key material to /dev/null. It prints
# what it signs, the notarization's submission id and status, and, if
# notarization fails, Apple's log of why, none of which is secret.

set -euo pipefail

if [[ $# -ne 1 ]]; then
  echo "usage: $0 <app-or-dmg>" >&2
  exit 2
fi
target=$1

for name in CERT_P12_PATH NOTARY_KEY_PATH APPLE_CERT_PASSWORD APPLE_TEAM_ID \
  APPLE_NOTARY_KEY_ID APPLE_NOTARY_ISSUER_ID; do
  if [[ -z ${!name:-} ]]; then
    echo "##[error]$name is not set" >&2
    exit 1
  fi
done

work=$(mktemp -d)
keychain="$work/sigil-signing.keychain-db"
# The keychain's own password: random, used only by this run.
keychain_password=$(uuidgen)
# The user's keychain search list, restored on exit.
original_keychains=()
while IFS= read -r line; do
  line=${line#"${line%%[![:space:]]*}"}
  line=${line#\"}
  line=${line%\"}
  if [[ -n $line ]]; then
    original_keychains+=("$line")
  fi
done < <(security list-keychains -d user)

cleanup() {
  if [[ ${#original_keychains[@]} -gt 0 ]]; then
    security list-keychains -d user -s "${original_keychains[@]}" > /dev/null 2>&1 || true
  fi
  security delete-keychain "$keychain" > /dev/null 2>&1 || true
  rm -rf "$work"
}
trap cleanup EXIT

echo "Setting up a temporary keychain"
security create-keychain -p "$keychain_password" "$keychain"
security set-keychain-settings -lut 3600 "$keychain"
security unlock-keychain -p "$keychain_password" "$keychain"
security import "$CERT_P12_PATH" -k "$keychain" -f pkcs12 -P "$APPLE_CERT_PASSWORD" \
  -T /usr/bin/codesign > /dev/null
# Lets codesign use the key without a prompt. Its output lists the key's
# attributes, so it is not printed.
if ! security set-key-partition-list -S apple-tool:,apple:,codesign: -s \
  -k "$keychain_password" "$keychain" > /dev/null 2>&1; then
  echo "##[error]Could not let codesign use the imported key" >&2
  exit 1
fi
# Apple's Developer ID Certification Authority (G2), which issues Developer
# ID certificates, valid to 2031-09-17. The hash is that of the certificate
# as https://www.apple.com/certificateauthority/ serves it.
intermediate_url=https://www.apple.com/certificateauthority/DeveloperIDG2CA.cer
intermediate_sha256=f16cd3c54c7f83cea4bf1a3e6a0819c8aaa8e4a1528fd144715f350643d2df3a
intermediate="$work/DeveloperIDG2CA.cer"
curl -sSfL --retry 3 -o "$intermediate" "$intermediate_url"
if [[ $(shasum -a 256 "$intermediate" | awk '{ print $1 }') != "$intermediate_sha256" ]]; then
  echo "##[error]The Developer ID G2 intermediate from $intermediate_url is not the expected certificate" >&2
  exit 1
fi
# `add-certificates` fails when the .p12 brought the intermediate with it,
# saying it is "already in" the keychain; that is no error here.
if ! added=$(security add-certificates -k "$keychain" "$intermediate" 2>&1); then
  case $added in
    *"already in"*) echo "The .p12 holds the Developer ID G2 intermediate already" ;;
    *)
      echo "$added" >&2
      echo "##[error]Could not add the Developer ID G2 intermediate to the keychain" >&2
      exit 1
      ;;
  esac
fi
# The `+` form expands an empty list to nothing under `set -u` in the bash
# 3.2 that ships with macOS.
security list-keychains -d user -s "$keychain" \
  ${original_keychains[@]+"${original_keychains[@]}"} > /dev/null

# The Developer ID Application identity of the team, by its SHA-1 hash, so
# that the certificate's name need not be printed or typed.
identity=$(security find-identity -v -p codesigning "$keychain" \
  | grep "Developer ID Application: .*($APPLE_TEAM_ID)\"" \
  | awk '{ print $2 }' \
  | head -n 1 || true)
if [[ -z $identity ]]; then
  # Why, without the certificate's name or the team: how many code-signing
  # identities the keychain holds, how many are valid, how many are Developer
  # ID Application identities, how many are the team's, and macOS's reasons
  # for those it does not trust.
  all=$(security find-identity -p codesigning "$keychain" 2> /dev/null || true)
  matching=$(sed -n '/Matching identities/,/identities found/p' <<< "$all")
  echo "Code-signing identities in the keychain: $(grep -Eo '[0-9]+ identities found' <<< "$all" | head -n 1 | awk '{ print $1 }')"
  echo "Valid: $(grep -Eo '[0-9]+ valid identities found' <<< "$all" | head -n 1 | awk '{ print $1 }')"
  echo "Developer ID Application: $(grep -c 'Developer ID Application: ' <<< "$matching" || true)"
  echo "Of the team in APPLE_TEAM_ID: $(grep -cF "($APPLE_TEAM_ID)\"" <<< "$matching" || true)"
  echo "Reasons macOS gives: $(grep -Eo 'CSSMERR_[A-Z_]+' <<< "$matching" | sort -u | tr '\n' ' ')"
  echo "##[error]sigil-developer-id.p12 holds no valid Developer ID Application identity for the team" >&2
  exit 1
fi
echo "Found the Developer ID Application identity"

case $target in
  *.app)
    echo "Signing $(basename "$target") with the hardened runtime"
    codesign --force --options runtime --timestamp --keychain "$keychain" \
      --sign "$identity" "$target"
    # notarytool takes a zip, a .dmg or a .pkg, not a folder.
    submission="$work/$(basename "$target" .app).zip"
    ditto -c -k --keepParent "$target" "$submission"
    ;;
  *.dmg)
    echo "Signing $(basename "$target")"
    codesign --force --timestamp --keychain "$keychain" --sign "$identity" "$target"
    submission=$target
    ;;
  *)
    echo "##[error]$target is neither an .app nor a .dmg" >&2
    exit 1
    ;;
esac

echo "Submitting $(basename "$target") for notarization and waiting for the result"
result="$work/notarization.json"
# The submission's result goes to a file, and only its id and status are
# printed.
xcrun notarytool submit "$submission" \
  --key "$NOTARY_KEY_PATH" \
  --key-id "$APPLE_NOTARY_KEY_ID" \
  --issuer "$APPLE_NOTARY_ISSUER_ID" \
  --wait --timeout 1h --output-format json > "$result" || true
id=$(plutil -extract id raw -o - "$result" 2> /dev/null || true)
status=$(plutil -extract status raw -o - "$result" 2> /dev/null || true)
echo "Notarization submission ${id:-(none)}: ${status:-(no status)}"
if [[ $status != "Accepted" ]]; then
  if [[ -n $id ]]; then
    # Apple's log of the problems: paths and reasons, nothing secret.
    xcrun notarytool log "$id" \
      --key "$NOTARY_KEY_PATH" \
      --key-id "$APPLE_NOTARY_KEY_ID" \
      --issuer "$APPLE_NOTARY_ISSUER_ID" || true
  fi
  echo "##[error]Notarization of $(basename "$target") was not accepted" >&2
  exit 1
fi

echo "Stapling the ticket to $(basename "$target")"
xcrun stapler staple "$target"
