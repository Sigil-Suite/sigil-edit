# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# Builds the Sigil Edit installer, SigilEdit-<version>-x64-setup.exe, around
# an sigiledit.exe with Inno Setup 6 (ci/windows/sigiledit.iss), and prints
# its path. The version, identity and file name come from
# tools/installer-meta. Run it from anywhere; it runs cargo in the repository.
# -Version builds it with that version in place of the one in Cargo.toml:
# the install check builds an older installer that way, to upgrade from.
#
#   ./ci/windows/build-installer.ps1 -Exe <sigiledit.exe> -Icon <sigiledit.ico> `
#       -OutputDir <folder> [-Iscc <ISCC.exe>] [-Version <version>]

param(
    [Parameter(Mandatory)] [string] $Exe,
    [Parameter(Mandatory)] [string] $Icon,
    [Parameter(Mandatory)] [string] $OutputDir,
    [string] $Iscc,
    [string] $Version
)

$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true

$script = Join-Path $PSScriptRoot 'sigiledit.iss'
if (-not $Iscc) {
    $Iscc = & (Join-Path $PSScriptRoot 'find-iscc.ps1') | Select-Object -First 1
}
$Exe = (Resolve-Path -LiteralPath $Exe).Path
$Icon = (Resolve-Path -LiteralPath $Icon).Path
New-Item -ItemType Directory -Force -Path $OutputDir | Out-Null
$OutputDir = (Resolve-Path -LiteralPath $OutputDir).Path

$defines = & (Join-Path $PSScriptRoot 'installer-meta.ps1') -Version $Version
$defines['ExeFile'] = $Exe
$defines['IconFile'] = $Icon
$defines['OutputDir'] = $OutputDir

$arguments = @('/Q') + ($defines.GetEnumerator() | ForEach-Object { "/D$($_.Key)=$($_.Value)" }) + @($script)
& $Iscc @arguments
if ($LASTEXITCODE -ne 0) {
    Write-Error "ISCC.exe failed with exit code $LASTEXITCODE"
    exit 1
}

$installer = Join-Path $OutputDir "$($defines['OutputBaseFilename']).exe"
if (-not (Test-Path -LiteralPath $installer -PathType Leaf)) {
    Write-Error "ISCC.exe did not write $installer"
    exit 1
}
Write-Output $installer
