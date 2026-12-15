# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# Builds the Sigil Edit installer, SigilEdit-<version>-x64-setup.exe, around
# an sigiledit.exe and the agent bridge sigiledit-mcp.exe (bug 1055), which
# it installs beside it, with Inno Setup 6 (ci/windows/sigiledit.iss), and
# prints its path. The version, identity and file name come from
# tools/installer-meta. The Instructions for Use go in beside the app, as one
# HTML file that tools/ifu renders from docs/ifu (story 1052). Run it from
# anywhere; it runs cargo in the repository.
# -Version builds it with that version in place of the one in Cargo.toml:
# the install check builds an older installer that way, to upgrade from.
# -SignTool signs the installer and its uninstaller with that command as
# Inno Setup builds them (see sigiledit.iss), in Inno Setup's form, as
# prepare-sign-tool.ps1 prints it; without it, neither is signed. An empty
# or blank -SignTool fails the build.
#
#   ./ci/windows/build-installer.ps1 -Exe <sigiledit.exe> -BridgeExe <sigiledit-mcp.exe> `
#       -Icon <sigiledit.ico> -OutputDir <folder> [-Iscc <ISCC.exe>] [-Version <version>] [-SignTool <command>]

param(
    [Parameter(Mandatory)] [string] $Exe,
    [Parameter(Mandatory)] [string] $BridgeExe,
    [Parameter(Mandatory)] [string] $Icon,
    [Parameter(Mandatory)] [string] $OutputDir,
    [string] $Iscc,
    [string] $Version,
    [string] $SignTool
)

$ErrorActionPreference = 'Stop'

# -SignTool given but empty or blank (the pipeline's SIGN_TOOL not set) is
# a signing run without its sign tool: fail rather than build unsigned, or
# hand ISCC a sign command of spaces.
if ($PSBoundParameters.ContainsKey('SignTool') -and [string]::IsNullOrWhiteSpace($SignTool)) {
    Write-Host '##[error]-SignTool is empty or blank: signing was asked for, but no sign tool is set (prepare-sign-tool.ps1 sets SIGN_TOOL). The installer is not built unsigned in its place.'
    exit 1
}

$PSNativeCommandUseErrorActionPreference = $true

$script = Join-Path $PSScriptRoot 'sigiledit.iss'
if (-not $Iscc) {
    $Iscc = & (Join-Path $PSScriptRoot 'find-iscc.ps1') | Select-Object -First 1
}
$Exe = (Resolve-Path -LiteralPath $Exe).Path
$BridgeExe = (Resolve-Path -LiteralPath $BridgeExe).Path
$Icon = (Resolve-Path -LiteralPath $Icon).Path
New-Item -ItemType Directory -Force -Path $OutputDir | Out-Null
$OutputDir = (Resolve-Path -LiteralPath $OutputDir).Path

$defines = & (Join-Path $PSScriptRoot 'installer-meta.ps1') -Version $Version
$defines['ExeFile'] = $Exe
$defines['BridgeFile'] = $BridgeExe
$defines['IconFile'] = $Icon
$defines['OutputDir'] = $OutputDir

# The Instructions for Use, rendered into a folder of their own beside the
# installer's, so that the output folder holds the installer alone.
$ifuDir = Join-Path ([System.IO.Path]::GetTempPath()) "sigiledit-ifu-$PID"
New-Item -ItemType Directory -Force -Path $ifuDir | Out-Null
$ifu = Join-Path $ifuDir 'SigilEdit-IFU.html'
Push-Location (Resolve-Path (Join-Path $PSScriptRoot '..\..')).Path
try {
    & cargo run --quiet --locked -p ifu -- html $ifu | Out-Null
} finally {
    Pop-Location
}
if (-not (Test-Path -LiteralPath $ifu -PathType Leaf)) {
    Write-Error "tools/ifu did not write $ifu"
    exit 1
}
$defines['IfuFile'] = $ifu

# ISCC takes a sign tool as /S<name>=<command>; the script names it.
if ($SignTool) {
    $defines['SignToolName'] = 'artifactsigning'
}
# Quiet (/Q) unless signing: then ISCC prints each sign command it runs
# and what it said, so a failed signing shows why.
# @(...) around the whole if: an if gives a one-item array back as a lone
# string, and a string plus the defines would be one string, which splatting
# hands ISCC a character at a time ("more than one script filename").
$options = @(if ($SignTool) { "/Sartifactsigning=$SignTool" } else { '/Q' })
[string[]] $arguments = $options + @($defines.GetEnumerator() | ForEach-Object { "/D$($_.Key)=$($_.Value)" }) + @($script)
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
# The size goes to the host, not the output, which is the installer's path.
Write-Host ('{0}: {1:N0} bytes' -f (Split-Path -Leaf $installer), (Get-Item -LiteralPath $installer).Length)
Write-Output $installer
