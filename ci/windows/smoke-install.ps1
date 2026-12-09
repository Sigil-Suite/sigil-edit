# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# Installs the Sigil Edit installer silently, as the current user, into
# -InstallDir; checks that sigiledit.exe, the Start menu shortcut and the
# Apps and features entry (with its icon and uninstaller) are there; then
# uninstalls it and checks that they are gone. Fails if any check does.
#
#   ./ci/windows/smoke-install.ps1 -Installer <setup.exe> -InstallDir <folder>
#
# With -CleanUpOnly it only uninstalls what an earlier, failed run left in
# -InstallDir, and removes the folder.

param(
    [string] $Installer,
    [Parameter(Mandatory)] [string] $InstallDir,
    [switch] $CleanUpOnly
)

$ErrorActionPreference = 'Stop'

$uninstaller = Join-Path $InstallDir 'unins000.exe'

function Invoke-Silently([string] $Program, [string[]] $Arguments) {
    $process = Start-Process -FilePath $Program -ArgumentList $Arguments -Wait -PassThru
    if ($process.ExitCode -ne 0) {
        throw "$(Split-Path -Leaf $Program) exited with code $($process.ExitCode)"
    }
}

# Runs the uninstaller, if one is installed, and waits for the files to go:
# Inno Setup's uninstaller finishes in a copy of itself.
function Uninstall {
    if (Test-Path -LiteralPath $uninstaller -PathType Leaf) {
        Invoke-Silently $uninstaller @('/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART')
        $deadline = (Get-Date).AddMinutes(2)
        while ((Test-Path -LiteralPath $InstallDir) -and (Get-Date) -lt $deadline) {
            Start-Sleep -Seconds 1
        }
    }
}

if ($CleanUpOnly) {
    if (Test-Path -LiteralPath $InstallDir) {
        Uninstall
        Remove-Item -LiteralPath $InstallDir -Recurse -Force -ErrorAction SilentlyContinue
    }
    exit 0
}

$meta = & (Join-Path $PSScriptRoot 'installer-meta.ps1')
$uninstallKey = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\$($meta.AppId)_is1"
$shortcut = Join-Path ([Environment]::GetFolderPath('Programs')) "$($meta.AppName).lnk"
$exe = Join-Path $InstallDir $meta.ExeName

if (-not $Installer) {
    throw 'Give -Installer'
}

$failures = @()
try {
    Invoke-Silently (Resolve-Path -LiteralPath $Installer).Path @(
        '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART', '/SP-', "/DIR=`"$InstallDir`""
    )

    if (-not (Test-Path -LiteralPath $exe -PathType Leaf)) {
        $failures += "$($meta.ExeName) is not installed in $InstallDir"
    }
    if (-not (Test-Path -LiteralPath $shortcut -PathType Leaf)) {
        $failures += "no Start menu shortcut $shortcut"
    }
    $entry = Get-ItemProperty -LiteralPath $uninstallKey -ErrorAction SilentlyContinue
    if (-not $entry) {
        $failures += 'no Apps and features entry'
    } else {
        if ($entry.DisplayName -ne $meta.AppName) {
            $failures += "the Apps and features entry is named $($entry.DisplayName)"
        }
        if ($entry.Publisher -ne $meta.Publisher) {
            $failures += "the Apps and features publisher is $($entry.Publisher)"
        }
        if (-not $entry.DisplayIcon -or -not (Test-Path -LiteralPath $entry.DisplayIcon -PathType Leaf)) {
            $failures += "the Apps and features icon $($entry.DisplayIcon) is missing"
        }
        if (-not $entry.UninstallString) {
            $failures += 'the Apps and features entry has no uninstaller'
        }
    }
} finally {
    Uninstall
}

if (Test-Path -LiteralPath $exe) {
    $failures += "$($meta.ExeName) is still there after uninstalling"
}
if (Test-Path -LiteralPath $shortcut) {
    $failures += 'the Start menu shortcut is still there after uninstalling'
}
if (Test-Path -LiteralPath $uninstallKey) {
    $failures += 'the Apps and features entry is still there after uninstalling'
}
if (Test-Path -LiteralPath $InstallDir) {
    $failures += "$InstallDir is still there after uninstalling"
}

if ($failures.Count -gt 0) {
    foreach ($failure in $failures) {
        Write-Output "##[error]$failure"
    }
    Write-Error "The install check failed: $($failures.Count) problems"
    exit 1
}
Write-Output "Installed, checked and uninstalled $(Split-Path -Leaf $Installer)"
