# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# Verifies the Authenticode signature of each file given: it must be valid,
# have a signer certificate issued by Microsoft (Azure Artifact Signing's
# certificate authority) and carry a timestamp. Fails if any file does not.
# Prints each file's status and the signer's subject and issuer, which are
# public parts of the signature; nothing secret.
#
#   ./ci/windows/verify-signatures.ps1 <file> [<file> ...]

param(
    [Parameter(Mandatory, ValueFromRemainingArguments)] [string[]] $Files
)

$ErrorActionPreference = 'Stop'

$failed = 0
foreach ($file in $Files) {
    $signature = Get-AuthenticodeSignature -LiteralPath $file
    $problems = @()
    if ($signature.Status -ne 'Valid') {
        $problems += "status is $($signature.Status): $($signature.StatusMessage)"
    }
    if (-not $signature.SignerCertificate) {
        $problems += 'no signer certificate'
    } elseif ($signature.SignerCertificate.Issuer -notmatch 'Microsoft') {
        $problems += "the signer certificate is not issued through Azure Artifact Signing ($($signature.SignerCertificate.Issuer))"
    }
    if (-not $signature.TimeStamperCertificate) {
        $problems += 'no timestamp'
    }

    $name = Split-Path -Leaf $file
    if ($problems.Count -eq 0) {
        Write-Output "${name}: Valid, signed by $($signature.SignerCertificate.Subject), issued by $($signature.SignerCertificate.Issuer), timestamped"
    } else {
        $failed++
        Write-Output "##[error]${name}: $($problems -join '; ')"
    }
}

if ($failed -gt 0) {
    Write-Error "$failed of $($Files.Count) files are not validly signed"
    exit 1
}
