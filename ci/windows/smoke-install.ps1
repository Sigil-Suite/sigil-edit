# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# Installs the Sigil Edit installer silently, checks that sigiledit.exe, the
# Start menu shortcut and the Apps and features entry (with its icon and
# uninstaller) are there, then uninstalls it and checks that they are gone.
# Fails if any check does, and leaves nothing installed. -Check chooses
# which install:
#
#   PerUser (the default): with no /CURRENTUSER or /ALLUSERS, into
#     -InstallDir; the install must be per user (the entry under HKCU).
#   Upgrade: -OlderInstaller (built from the same script with a lower
#     version) per user into -InstallDir, then -Installer over it with no
#     switch and no /DIR. sigiledit.exe must be in the same folder, with
#     one Apps and features entry, per user, showing -Installer's version.
#   AllUsers: with /ALLUSERS and no /DIR. sigiledit.exe must be under
#     Program Files, the shortcut in the all-users Start menu, and the
#     entry under HKLM.
#
# With -VerifySigned, a signing run's check: the installed sigiledit.exe
# and uninstaller, unins000.exe, must pass verify-signatures.ps1, one signer
# for both, before it uninstalls. The uninstaller exists only once
# installed, so this is where it is checked.
#
#   ./ci/windows/smoke-install.ps1 -Installer <setup.exe> -InstallDir <folder>
#   ./ci/windows/smoke-install.ps1 -Check Upgrade -Installer <setup.exe> `
#       -OlderInstaller <old-setup.exe> -InstallDir <folder>
#   ./ci/windows/smoke-install.ps1 -Check AllUsers -Installer <setup.exe>
#   ./ci/windows/smoke-install.ps1 -Installer <setup.exe> -InstallDir <folder> -VerifySigned
#
# With -CleanUpOnly it only removes what an earlier, failed run left: it
# uninstalls what is in -InstallDir and in Program Files\Sigil Edit, then
# removes those folders, and any entry or shortcut of the app that still
# points into one of them. The AllUsers check and the clean-up need an
# administrator, as the pipeline's agents are.

param(
    [ValidateSet('PerUser', 'Upgrade', 'AllUsers')] [string] $Check = 'PerUser',
    [string] $Installer,
    [string] $OlderInstaller,
    [string] $InstallDir,
    [switch] $VerifySigned,
    [switch] $CleanUpOnly
)

$ErrorActionPreference = 'Stop'

$meta = & (Join-Path $PSScriptRoot 'installer-meta.ps1')
$keyName = "$($meta.AppId)_is1"
$allUsersDir = Join-Path $env:ProgramFiles $meta.AppName

# Where each install mode puts its Apps and features entry and its Start
# menu shortcut. A 64-bit install writes HKLM's 64-bit view, which a 64-bit
# PowerShell reads as HKLM:\SOFTWARE.
$uninstallRoots = [ordered]@{
    CurrentUser = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall'
    AllUsers    = 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall'
    AllUsers32  = 'HKLM:\SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall'
}
$programsFolders = @{ CurrentUser = 'Programs'; AllUsers = 'CommonPrograms' }

function Get-UninstallKey([string] $Scope) {
    Join-Path $uninstallRoots[$Scope] $keyName
}

function Get-Shortcut([string] $Scope) {
    Join-Path ([Environment]::GetFolderPath($programsFolders[$Scope])) "$($meta.AppName).lnk"
}

# The scopes that hold an Apps and features entry for the app id.
function Get-EntryScopes {
    @($uninstallRoots.Keys | Where-Object { Test-Path -LiteralPath (Get-UninstallKey $_) })
}

function Invoke-Silently([string] $Program, [string[]] $Arguments) {
    $process = Start-Process -FilePath $Program -ArgumentList $Arguments -Wait -PassThru
    if ($process.ExitCode -ne 0) {
        throw "$(Split-Path -Leaf $Program) exited with code $($process.ExitCode)"
    }
}

function Install([string] $Setup, [string[]] $Arguments) {
    Invoke-Silently (Resolve-Path -LiteralPath $Setup).Path (
        @('/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART', '/SP-') + $Arguments
    )
}

# Runs the uninstaller in $Dir, if one is installed there, and waits for the
# folder and the entry to go: Inno Setup's uninstaller finishes in a copy of
# itself.
function Uninstall([string] $Dir, [string] $Scope) {
    $uninstaller = Join-Path $Dir 'unins000.exe'
    if (Test-Path -LiteralPath $uninstaller -PathType Leaf) {
        Invoke-Silently $uninstaller @('/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART')
        $deadline = (Get-Date).AddMinutes(2)
        while (((Test-Path -LiteralPath $Dir) -or (Test-Path -LiteralPath (Get-UninstallKey $Scope))) -and
            (Get-Date) -lt $deadline) {
            Start-Sleep -Seconds 1
        }
    }
}

# What is wrong with an install in $Dir for $Scope, showing $Version.
function Test-Installed([string] $Dir, [string] $Scope, [string] $Version) {
    $exe = Join-Path $Dir $meta.ExeName
    if (-not (Test-Path -LiteralPath $exe -PathType Leaf)) {
        "$($meta.ExeName) is not installed in $Dir"
    }
    $shortcut = Get-Shortcut $Scope
    if (-not (Test-Path -LiteralPath $shortcut -PathType Leaf)) {
        "no Start menu shortcut $shortcut"
    }
    # The Instructions for Use beside the app (story 1052): this version's,
    # and no older version's left by an upgrade.
    if ($Version -and -not (Test-Path -LiteralPath (Join-Path $Dir "SigilEdit-IFU-$Version.html") -PathType Leaf)) {
        "the Instructions for Use, SigilEdit-IFU-$Version.html, are not installed in $Dir"
    }
    $ifus = @(Get-ChildItem -LiteralPath $Dir -Filter 'SigilEdit-IFU-*.html' -File -ErrorAction SilentlyContinue)
    if ($ifus.Count -ne 1) {
        "expected one Instructions for Use file in $Dir; found $($ifus.Count): $(($ifus | ForEach-Object Name) -join ', ')"
    } elseif ((Get-Content -LiteralPath $ifus[0].FullName -TotalCount 1) -ne '<!DOCTYPE html>') {
        "$($ifus[0].Name) is not the HTML file of the Instructions for Use"
    }
    $scopes = @(Get-EntryScopes)
    if ($scopes.Count -ne 1 -or $scopes[0] -ne $Scope) {
        "expected one Apps and features entry for $($meta.AppId), in $($uninstallRoots[$Scope]); found $($scopes.Count): $($scopes -join ', ')"
    }
    $entry = Get-ItemProperty -LiteralPath (Get-UninstallKey $Scope) -ErrorAction SilentlyContinue
    if (-not $entry) {
        "no Apps and features entry in $($uninstallRoots[$Scope])"
    } else {
        if ($entry.DisplayName -ne $meta.AppName) {
            "the Apps and features entry is named $($entry.DisplayName)"
        }
        if ($entry.Publisher -ne $meta.Publisher) {
            "the Apps and features publisher is $($entry.Publisher)"
        }
        if ($Version -and $entry.DisplayVersion -ne $Version) {
            "the Apps and features entry shows version $($entry.DisplayVersion), not $Version"
        }
        if (-not $entry.DisplayIcon -or -not (Test-Path -LiteralPath $entry.DisplayIcon -PathType Leaf)) {
            "the Apps and features icon $($entry.DisplayIcon) is missing"
        }
        if (-not $entry.UninstallString) {
            'the Apps and features entry has no uninstaller'
        }
    }
}

# What is left of an install in $Dir for $Scope after uninstalling it.
function Test-Removed([string] $Dir, [string] $Scope) {
    if (Test-Path -LiteralPath (Join-Path $Dir $meta.ExeName)) {
        "$($meta.ExeName) is still there after uninstalling"
    }
    if (Test-Path -LiteralPath (Get-Shortcut $Scope)) {
        'the Start menu shortcut is still there after uninstalling'
    }
    $scopes = @(Get-EntryScopes)
    if ($scopes.Count -gt 0) {
        "an Apps and features entry is still there after uninstalling, in $($scopes -join ', ')"
    }
    if (Test-Path -LiteralPath $Dir) {
        "$Dir is still there after uninstalling"
    }
}

# Whether $Path is $Dir or inside it.
function Test-Within([string] $Path, [string] $Dir) {
    if (-not $Path) {
        return $false
    }
    $Path = [IO.Path]::GetFullPath($Path.Trim('"')).TrimEnd('\', '/')
    $Dir = [IO.Path]::GetFullPath($Dir).TrimEnd('\', '/')
    $Path -ieq $Dir -or $Path.StartsWith("$Dir\", [StringComparison]::OrdinalIgnoreCase)
}

if ($CleanUpOnly) {
    $dirs = [ordered]@{ AllUsers = $allUsersDir }
    if ($InstallDir) {
        $dirs['CurrentUser'] = $InstallDir
    }
    foreach ($dirScope in $dirs.Keys) {
        $dir = $dirs[$dirScope]
        if (Test-Path -LiteralPath $dir) {
            try {
                Uninstall $dir $dirScope
            } catch {
                Write-Output "##[warning]could not uninstall from ${dir}: $_"
            }
        }
        Remove-Item -LiteralPath $dir -Recurse -Force -ErrorAction SilentlyContinue
        foreach ($scope in $uninstallRoots.Keys) {
            $key = Get-UninstallKey $scope
            $entry = Get-ItemProperty -LiteralPath $key -ErrorAction SilentlyContinue
            if ($entry -and (Test-Within $entry.InstallLocation $dir)) {
                Remove-Item -LiteralPath $key -Recurse -Force -ErrorAction SilentlyContinue
            }
        }
        $shell = New-Object -ComObject WScript.Shell
        foreach ($scope in $programsFolders.Keys) {
            $shortcut = Get-Shortcut $scope
            if ((Test-Path -LiteralPath $shortcut) -and
                (Test-Within $shell.CreateShortcut($shortcut).TargetPath $dir)) {
                Remove-Item -LiteralPath $shortcut -Force -ErrorAction SilentlyContinue
            }
        }
    }
    exit 0
}

if (-not $Installer) {
    throw 'Give -Installer'
}
switch ($Check) {
    'PerUser' { $scope = 'CurrentUser'; $dir = $InstallDir }
    'Upgrade' { $scope = 'CurrentUser'; $dir = $InstallDir }
    'AllUsers' { $scope = 'AllUsers'; $dir = $allUsersDir }
}
if (-not $dir) {
    throw "Give -InstallDir for the $Check check"
}
if ($Check -eq 'Upgrade' -and -not $OlderInstaller) {
    throw 'Give -OlderInstaller for the Upgrade check'
}

$failures = @()
$before = @(Get-EntryScopes)
if ($before.Count -gt 0) {
    $failures += "Sigil Edit is already installed ($($before -join ', ')): run with -CleanUpOnly first"
} else {
    try {
        switch ($Check) {
            'PerUser' {
                # No /CURRENTUSER: a silent install with neither switch is
                # per user.
                Install $Installer @("/DIR=`"$dir`"")
            }
            'Upgrade' {
                Install $OlderInstaller @('/CURRENTUSER', "/DIR=`"$dir`"")
                $failures += @(@(Test-Installed $dir $scope '') | ForEach-Object { "the older install: $_" })
                # No switch and no /DIR: the upgrade must find the earlier
                # mode and folder itself.
                Install $Installer @()
            }
            'AllUsers' {
                Install $Installer @('/ALLUSERS')
            }
        }
        $failures += @(Test-Installed $dir $scope $meta.Version)
        if ($VerifySigned) {
            # In a process of its own, which prints what it found, so its
            # failure is counted here rather than ending this script.
            $installed = @((Join-Path $dir $meta.ExeName), (Join-Path $dir 'unins000.exe'))
            & (Get-Process -Id $PID).Path -NoProfile -File (Join-Path $PSScriptRoot 'verify-signatures.ps1') @installed
            if ($LASTEXITCODE -ne 0) {
                $failures += 'the installed sigiledit.exe and unins000.exe are not both validly signed, by one signer'
            }
        }
    } finally {
        Uninstall $dir $scope
    }
    $failures += @(Test-Removed $dir $scope)
}

if ($failures.Count -gt 0) {
    foreach ($failure in $failures) {
        Write-Output "##[error]$failure"
    }
    Write-Error "The $Check install check failed: $($failures.Count) problems"
    exit 1
}
Write-Output "$Check`: installed, checked and uninstalled $(Split-Path -Leaf $Installer)"
