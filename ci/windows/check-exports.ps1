# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# Checks that sigiledit.exe exports the two variables that ask the NVIDIA
# and AMD drivers for the high-performance GPU (crates/sigiledit/src/
# gpu_hint.rs), NvOptimusEnablement and AmdPowerXpressRequestHighPerformance,
# each with the value 1. Fails if either is missing or is not 1. The names
# and their addresses come from `dumpbin /EXPORTS`, found with vswhere in
# Visual Studio's C++ tools, which the windows-latest agents have; the
# values are read from the file through its section table.
#
#   ./ci/windows/check-exports.ps1 -Exe <sigiledit.exe>

param(
    [Parameter(Mandatory)] [string] $Exe
)

$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true

$expected = [ordered]@{
    NvOptimusEnablement                  = 1
    AmdPowerXpressRequestHighPerformance = 1
}

$Exe = (Resolve-Path -LiteralPath $Exe).Path

$vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio\Installer\vswhere.exe'
if (-not (Test-Path -LiteralPath $vswhere -PathType Leaf)) {
    Write-Error "vswhere.exe is not installed at ${vswhere}: install Visual Studio's C++ build tools, or use an agent that has them."
    exit 1
}
$dumpbin = & $vswhere -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 `
    -find 'VC\Tools\MSVC\**\bin\Hostx64\x64\dumpbin.exe' | Select-Object -First 1
if (-not $dumpbin) {
    Write-Error 'dumpbin.exe was not found: install the MSVC x64 build tools, or use an agent that has them.'
    exit 1
}

# `dumpbin /EXPORTS` lists each export as `ordinal hint RVA name`.
$exports = @{}
foreach ($line in (& $dumpbin /NOLOGO /EXPORTS $Exe)) {
    if ($line -match '^\s*\d+\s+[0-9A-Fa-f]+\s+([0-9A-Fa-f]{8})\s+(\S+)') {
        $exports[$Matches[2]] = [Convert]::ToUInt32($Matches[1], 16)
    }
}

# Maps a relative virtual address to its offset in the file, through the
# PE section table, or returns $null if no section holds bytes for it.
$bytes = [IO.File]::ReadAllBytes($Exe)
$peOffset = [BitConverter]::ToInt32($bytes, 0x3C)
$sectionCount = [BitConverter]::ToUInt16($bytes, $peOffset + 6)
$optionalHeaderSize = [BitConverter]::ToUInt16($bytes, $peOffset + 20)
$sectionTable = $peOffset + 24 + $optionalHeaderSize
function Get-FileOffset([uint32] $Rva) {
    for ($i = 0; $i -lt $sectionCount; $i++) {
        $section = $sectionTable + 40 * $i
        $address = [BitConverter]::ToUInt32($bytes, $section + 12)
        $rawSize = [BitConverter]::ToUInt32($bytes, $section + 16)
        $rawPointer = [BitConverter]::ToUInt32($bytes, $section + 20)
        if ($Rva -ge $address -and $Rva + 4 -le $address + $rawSize) {
            return $rawPointer + ($Rva - $address)
        }
    }
    return $null
}

$failures = @()
foreach ($name in $expected.Keys) {
    if (-not $exports.ContainsKey($name)) {
        $failures += "$(Split-Path -Leaf $Exe) does not export $name"
        continue
    }
    $offset = Get-FileOffset $exports[$name]
    if ($null -eq $offset) {
        $failures += "$name is exported at RVA 0x$('{0:X8}' -f $exports[$name]), which no section of the file holds: it is not $($expected[$name])"
        continue
    }
    $value = [BitConverter]::ToInt32($bytes, $offset)
    if ($value -ne $expected[$name]) {
        $failures += "$name is $value, not $($expected[$name])"
    } else {
        Write-Output "$name = $value"
    }
}

if ($failures.Count -gt 0) {
    foreach ($failure in $failures) {
        Write-Output "##[error]$failure"
    }
    Write-Error "The GPU request exports check failed: $($failures.Count) problems"
    exit 1
}
Write-Output "$(Split-Path -Leaf $Exe) asks for the high-performance GPU"
