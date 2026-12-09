# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# Returns the installer's definitions from tools/installer-meta as an
# ordered hashtable: Version, AppId, AppName, Publisher, ExeName and
# OutputBaseFilename, with the version from the workspace's Cargo.toml, or
# -Version in its place (for the older installer the install check upgrades
# from).
#
#   ./ci/windows/installer-meta.ps1 [-Version <version>]

param(
    [string] $Version
)

$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true

$repo = (Resolve-Path (Join-Path $PSScriptRoot '..\..')).Path
Push-Location $repo
try {
    $arguments = @('Cargo.toml')
    if ($Version) {
        $arguments += $Version
    }
    $lines = & cargo run --quiet --locked -p installer-meta -- @arguments
} finally {
    Pop-Location
}

$defines = [ordered]@{}
foreach ($line in $lines) {
    $name, $value = $line -split '=', 2
    $defines[$name] = $value
}
foreach ($name in 'Version', 'AppId', 'AppName', 'Publisher', 'ExeName', 'OutputBaseFilename') {
    if (-not $defines[$name]) {
        throw "installer-meta gave no $name"
    }
}
$defines
