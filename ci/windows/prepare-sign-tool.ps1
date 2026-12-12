# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# Prepares the sign tool that Inno Setup signs the installer and its
# uninstaller with (build-installer.ps1 -SignTool, ci/windows/sigiledit.iss):
# the Windows SDK's signtool.exe with the Azure Artifact Signing dlib, which
# signs with the account and certificate profile that sign sigiledit.exe
# (ci/templates/artifact-signing.yml), with the same digest and timestamp
# service. Runs only on a signing run, in ci/templates/windows-installer.yml.
#
# It finds the newest x64 signtool.exe of a Windows SDK 10.0.22621 or later
# (older ones lack /dlib) and checks that it takes /dlib; downloads the NuGet
# package Microsoft.ArtifactSigning.Client of the version pinned below,
# checks it against the pinned SHA-512 and unpacks it into -OutputDir;
# writes metadata.json there with the endpoint, account and certificate
# profile; and prints the sign command, in Inno Setup's form: $f where the
# file goes and $q for each quote. In a pipeline it also sets the variable
# SIGN_TOOL to the command. Any of these that fails stops the script with a
# message saying which.
#
# The dlib signs in with DefaultAzureCredential, which reads the sign-in
# token from the file AZURE_FEDERATED_TOKEN_FILE names when it signs (set
# by ci/templates/artifact-signing-session.yml); metadata.json allows it
# that credential and no other, as artifact-signing.yml allows its task.
# Nothing here reads or prints the token: the command and metadata.json
# hold paths and the account's names, none of them secret.
#
#   ./ci/windows/prepare-sign-tool.ps1 -OutputDir <folder> -Endpoint <url> `
#       -Account <account> -CertificateProfile <certificate profile>

param(
    [Parameter(Mandatory)] [string] $OutputDir,
    [Parameter(Mandatory)] [string] $Endpoint,
    [Parameter(Mandatory)] [string] $Account,
    [Parameter(Mandatory)] [string] $CertificateProfile
)

$ErrorActionPreference = 'Stop'

# The dlib's package, pinned: its version and the SHA-512 NuGet's catalog
# gives for it (base64). Upgrade both together.
$package = 'Microsoft.ArtifactSigning.Client'
$version = '1.0.151'
$sha512 = 'BvPApD/Bxbzj2uf8qBYJ0wPoZYvAySHfrsIMZ2JkMQXy7NdTbQ81Gs71A0n/tOYOIWk3xpKY3YVZ1VtH0jcZhQ=='
# The first Windows SDK whose signtool.exe takes /dlib.
$minimumSdk = [version]'10.0.22621.0'

foreach ($required in @{ Endpoint = $Endpoint; Account = $Account; CertificateProfile = $CertificateProfile }.GetEnumerator()) {
    if ([string]::IsNullOrWhiteSpace($required.Value)) {
        throw "-$($required.Key) is empty: the variable group sigil-signing-windows must set ARTIFACT_SIGNING_ENDPOINT, ARTIFACT_SIGNING_ACCOUNT and ARTIFACT_SIGNING_PROFILE"
    }
}

# signtool.exe, from the newest SDK that has one.
$kits = Join-Path ${env:ProgramFiles(x86)} 'Windows Kits\10\bin'
$sdks = @(Get-ChildItem -LiteralPath $kits -Directory -ErrorAction SilentlyContinue |
        Where-Object { ($_.Name -as [version]) -and [version]$_.Name -ge $minimumSdk } |
        Sort-Object { [version]$_.Name } -Descending)
$signtool = $sdks | ForEach-Object { Join-Path $_.FullName 'x64\signtool.exe' } |
    Where-Object { Test-Path -LiteralPath $_ -PathType Leaf } | Select-Object -First 1
if (-not $signtool) {
    $found = @(Get-ChildItem -LiteralPath $kits -Directory -ErrorAction SilentlyContinue | ForEach-Object Name)
    throw "No x64 signtool.exe of a Windows SDK $minimumSdk or later in ${kits} (SDKs there: $(if ($found) { $found -join ', ' } else { 'none' })): install one, or use an agent that has it"
}
$usage = (& $signtool sign /? 2>&1) -join "`n"
if ($usage -notmatch '/dlib') {
    throw "$signtool does not take /dlib: Artifact Signing needs the signtool.exe of Windows SDK $minimumSdk or later"
}
Write-Host "signtool: $signtool"

# The dlib, from its NuGet package.
New-Item -ItemType Directory -Force -Path $OutputDir | Out-Null
$OutputDir = (Resolve-Path -LiteralPath $OutputDir).Path
$id = $package.ToLowerInvariant()
$nupkg = Join-Path $OutputDir "$id.$version.nupkg"
$url = "https://api.nuget.org/v3-flatcontainer/$id/$version/$id.$version.nupkg"
try {
    Invoke-WebRequest -Uri $url -OutFile $nupkg -MaximumRetryCount 3 -RetryIntervalSec 5
} catch {
    throw "Could not download $package $version from ${url}: $_"
}
$actual = [Convert]::ToBase64String([Security.Cryptography.SHA512]::HashData([IO.File]::ReadAllBytes($nupkg)))
if ($actual -ne $sha512) {
    throw "$package $version from $url has SHA-512 $actual, not the pinned $sha512"
}
$client = Join-Path $OutputDir 'client'
Remove-Item -LiteralPath $client -Recurse -Force -ErrorAction SilentlyContinue
Add-Type -AssemblyName System.IO.Compression.FileSystem
[IO.Compression.ZipFile]::ExtractToDirectory($nupkg, $client)
$dlib = Join-Path $client 'bin\x64\Azure.CodeSigning.Dlib.dll'
if (-not (Test-Path -LiteralPath $dlib -PathType Leaf)) {
    throw "$package $version has no bin\x64\Azure.CodeSigning.Dlib.dll: its layout changed, so check it before pinning it"
}
Write-Host "dlib: $package $version, $dlib"

# What the dlib signs with, and how it signs in: as a workload identity
# only, from the token file.
$metadata = Join-Path $OutputDir 'metadata.json'
[ordered]@{
    Endpoint               = $Endpoint
    CodeSigningAccountName = $Account
    CertificateProfileName = $CertificateProfile
    ExcludeCredentials     = @(
        'EnvironmentCredential',
        'ManagedIdentityCredential',
        'SharedTokenCacheCredential',
        'VisualStudioCredential',
        'VisualStudioCodeCredential',
        'AzureCliCredential',
        'AzurePowerShellCredential',
        'AzureDeveloperCliCredential',
        'InteractiveBrowserCredential'
    )
} | ConvertTo-Json | Set-Content -LiteralPath $metadata -Encoding utf8NoBOM

# The digest and timestamp service are those of artifact-signing.yml.
$command = '$q' + $signtool + '$q sign /v /fd SHA256 /tr http://timestamp.acs.microsoft.com /td SHA256' +
    ' /dlib $q' + $dlib + '$q /dmdf $q' + $metadata + '$q $f'
Write-Output $command
if ($env:TF_BUILD) {
    Write-Output "##vso[task.setvariable variable=SIGN_TOOL]$command"
}
