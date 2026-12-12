# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# Starts sigiledit.exe once with each renderer SLINT_BACKEND can pick,
# winit-femtovg, winit-skia and winit-software, and with SLINT_BACKEND
# unset (the default: Skia on Direct3D 12, unless the starts before found
# no GPU that offers it or Skia did not start, then femtovg), and checks
# that each run starts, stays up for -Seconds and closes cleanly when its
# window is closed. Fails if a run exits early, exits with an error, does
# not close, prints that Slint could not use the renderer asked for, or
# leaves the note of what it found other than expected.
#
# The first unset run starts with no note: it must keep, once it has looked
# at the adapters, that no GPU offers Direct3D 12 (or, with -Gpu, on a
# machine with one, that one does). A second unset run then starts with
# that note, in the same %LOCALAPPDATA%, and must keep it. Another starts
# with a note of a Skia trial that never drew a frame, as a Skia that
# failed or crashed when its window showed leaves it: it must start with
# femtovg and keep that Skia failed.
#
# Each run has its own empty %APPDATA% and %LOCALAPPDATA%, so it never reads
# or writes the agent user's settings or recovery file, with a settings file
# that has accepted the "Not for clinical use" statement for the app's major
# version, so the workspace window opens.
#
# The pipeline's agents have no GPU. The first unset run has no note of an
# earlier look at the adapters, so it uses Skia on Direct3D 12, which draws
# on WARP there, and the second, femtovg.
# femtovg finds no OpenGL 2.0 driver there, and Slint falls back to another
# renderer it has when it opens the window, without a message, while
# winit-skia runs on WARP or on the CPU. So this shows that
# the app starts and stays up with each setting, not which renderer drew
# it, nor how well: that is measured on a machine with a GPU.
#
#   ./ci/windows/smoke-renderers.ps1 -Exe <sigiledit.exe> [-Seconds 10] [-Gpu]

param(
    [Parameter(Mandatory)] [string] $Exe,
    [int] $Seconds = 10,
    # The machine has a GPU that offers Direct3D 12, unlike the agents.
    [switch] $Gpu
)

$ErrorActionPreference = 'Stop'

$Exe = (Resolve-Path -LiteralPath $Exe).Path
$version = (& (Join-Path $PSScriptRoot 'installer-meta.ps1')).Version
$major = [int]($version -split '\.')[0]

# What Slint prints when it cannot use the backend or renderer it was asked
# for (i-slint-backend-selector and i-slint-backend-winit 1.19).
$fallbackMessages = @(
    'Could not load rendering backend',
    'unrecognized renderer',
    'failed to find a suitable renderer',
    'Could not initialize backend'
)

$work = Join-Path ([IO.Path]::GetTempPath()) "sigiledit-renderers-$PID"
$saved = @{}
foreach ($name in 'SLINT_BACKEND', 'APPDATA', 'LOCALAPPDATA') {
    $saved[$name] = [Environment]::GetEnvironmentVariable($name)
}

# What the unset runs keep once they have looked at the adapters.
$found = if ($Gpu) { 'gpu' } else { 'no gpu' }

$failures = @()
try {
    $runs = @(
        @{ Backend = 'winit-femtovg' },
        @{ Backend = 'winit-skia' },
        @{ Backend = 'winit-software' },
        @{ Backend = ''; Name = 'default'; Expect = $found },
        @{
            Backend = ''; Name = 'default'
            Label = 'SLINT_BACKEND unset, again, with the note the first unset run kept'
            Expect = $found
        },
        @{
            Backend = ''; Name = 'default-after-a-failed-skia'
            Label = 'SLINT_BACKEND unset, after a Skia trial that drew no frame'
            Note = 'trying skia 1000'; Expect = 'skia failed'
        }
    )
    foreach ($case in $runs) {
        $backend = $case.Backend
        $label = if ($case.Label) { $case.Label } elseif ($backend) { "SLINT_BACKEND=$backend" } else { 'SLINT_BACKEND unset' }
        $run = Join-Path $work ($(if ($case.Name) { $case.Name } else { $backend }))
        $appData = Join-Path $run 'Roaming'
        $localAppData = Join-Path $run 'Local'
        $note = Join-Path $localAppData 'SigilEdit\direct3d-12-gpu.txt'
        New-Item -ItemType Directory -Force -Path (Join-Path $appData 'SigilEdit'), (Join-Path $localAppData 'SigilEdit') | Out-Null
        if ($case.Note) {
            [IO.File]::WriteAllText($note, $case.Note)
        }
        Set-Content -LiteralPath (Join-Path $appData 'SigilEdit\settings.json') -Encoding utf8NoBOM `
            -Value "{ `"accepted_major`": $major }"
        $stdout = Join-Path $run 'stdout.txt'
        $stderr = Join-Path $run 'stderr.txt'

        # The started process inherits this one's environment.
        [Environment]::SetEnvironmentVariable('SLINT_BACKEND', $(if ($backend) { $backend } else { $null }))
        [Environment]::SetEnvironmentVariable('APPDATA', $appData)
        [Environment]::SetEnvironmentVariable('LOCALAPPDATA', $localAppData)
        $process = Start-Process -FilePath $Exe -PassThru `
            -RedirectStandardOutput $stdout -RedirectStandardError $stderr
        # Holds the process's handle, without which ExitCode is empty once
        # it has exited.
        $null = $process.Handle

        $runFailures = @()
        if ($process.WaitForExit($Seconds * 1000)) {
            $runFailures += "it exited after less than $Seconds s, with code $($process.ExitCode)"
        } else {
            $process.Refresh()
            if (-not $process.CloseMainWindow()) {
                $runFailures += 'it has no main window to close'
            }
            if (-not $process.WaitForExit(30000)) {
                $runFailures += 'it did not exit within 30 s of its window being closed'
                $process.Kill($true)
                $process.WaitForExit()
            } elseif ($process.ExitCode -ne 0) {
                $runFailures += "it exited with code $($process.ExitCode) when its window was closed"
            }
        }
        $process.Dispose()

        if ($case.Expect) {
            $kept = if (Test-Path -LiteralPath $note) { ([IO.File]::ReadAllText($note)).Trim() } else { '(no note)' }
            # A state with a time after it (skia failed <secs>) is matched by
            # its words.
            if ($kept -ne $case.Expect -and $kept -notlike "$($case.Expect) *") {
                $runFailures += "its note of Direct3D 12 reads '$kept', not '$($case.Expect)'"
            }
        }

        $errorText = if (Test-Path -LiteralPath $stderr) { Get-Content -LiteralPath $stderr -Raw } else { '' }
        foreach ($message in $fallbackMessages) {
            if ($errorText -and $errorText.Contains($message)) {
                $runFailures += "Slint could not use the renderer: $message"
            }
        }
        if ($errorText) {
            Write-Output "$label, standard error:"
            Write-Output $errorText
        }
        if ($runFailures.Count -gt 0) {
            $failures += @($runFailures | ForEach-Object { "${label}: $_" })
        } else {
            Write-Output "${label}: started, stayed up for $Seconds s and closed cleanly"
        }
    }
} finally {
    foreach ($name in $saved.Keys) {
        [Environment]::SetEnvironmentVariable($name, $saved[$name])
    }
    Remove-Item -LiteralPath $work -Recurse -Force -ErrorAction SilentlyContinue
}

if ($failures.Count -gt 0) {
    foreach ($failure in $failures) {
        Write-Output "##[error]$failure"
    }
    Write-Error "The renderer smoke test failed: $($failures.Count) problems"
    exit 1
}
