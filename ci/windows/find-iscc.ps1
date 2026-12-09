# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# Finds Inno Setup 6's compiler, ISCC.exe, which the windows-latest agents
# have preinstalled. Prints its path and, in a pipeline, sets the variable
# ISCC to it. Fails if Inno Setup 6 is not installed.

$ErrorActionPreference = 'Stop'

$candidates = @(
    (Join-Path ${env:ProgramFiles(x86)} 'Inno Setup 6\ISCC.exe'),
    (Join-Path $env:ProgramFiles 'Inno Setup 6\ISCC.exe')
)
$iscc = $candidates | Where-Object { $_ -and (Test-Path -LiteralPath $_ -PathType Leaf) } | Select-Object -First 1
if (-not $iscc) {
    Write-Error ("Inno Setup 6 is not installed: no ISCC.exe in " + ($candidates -join ' or ') +
        ". Install it from https://jrsoftware.org/isdl.php, or use an agent that has it.")
    exit 1
}

Write-Output $iscc
if ($env:TF_BUILD) {
    Write-Output "##vso[task.setvariable variable=ISCC]$iscc"
}
