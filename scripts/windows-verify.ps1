# Fails unless every given Windows file carries a valid Authenticode signature of the publisher (chain checked by
# Windows) with a timestamp. Runs on Windows: pwsh scripts/windows-verify.ps1 <file>...
#
# WINDOWS_PUBLISHER (default "Codext GmbH") must be the signer's organization.
param([Parameter(Mandatory = $true, ValueFromRemainingArguments = $true)][string[]]$Files)
$ErrorActionPreference = 'Stop'

$publisher = if ($env:WINDOWS_PUBLISHER) { $env:WINDOWS_PUBLISHER } else { 'Codext GmbH' }
$kits = Join-Path ${env:ProgramFiles(x86)} 'Windows Kits\10\bin'
$signtool = Get-ChildItem -Path $kits -Recurse -Filter signtool.exe -ErrorAction SilentlyContinue |
  Where-Object { $_.Directory.Name -in @('x64', 'arm64') } | Sort-Object FullName -Descending | Select-Object -First 1

$failed = 0
foreach ($file in $Files) {
  if (-not (Test-Path -LiteralPath $file -PathType Leaf)) { Write-Host "::error::$file does not exist"; $failed++; continue }
  $name = Split-Path -Leaf $file
  $sig = Get-AuthenticodeSignature -LiteralPath $file
  if ($sig.Status -ne 'Valid') { Write-Host "::error::${name}: signature is $($sig.Status) ($($sig.StatusMessage))"; $failed++; continue }
  $subject = $sig.SignerCertificate.Subject
  if ($subject -notmatch "(^|, )(CN|O)=`"?$([regex]::Escape($publisher))`"?(,|$)") {
    Write-Host "::error::${name} is signed by `"$subject`", not by $publisher"; $failed++; continue
  }
  if (-not $sig.TimeStamperCertificate) { Write-Host "::error::${name} has no timestamp: its signature would end with the certificate"; $failed++; continue }
  if ($signtool) {
    $out = & $signtool.FullName verify /pa /tw $file 2>&1
    if ($LASTEXITCODE -ne 0) { Write-Host ($out -join "`n"); Write-Host "::error::signtool rejects $name"; $failed++; continue }
  }
  $issuer = $sig.SignerCertificate.Issuer -replace '^CN=([^,]+).*', '$1'
  Write-Host "  valid: $name signed by $($sig.SignerCertificate.GetNameInfo('SimpleName', $false)) (issuer $issuer, timestamp by $($sig.TimeStamperCertificate.GetNameInfo('SimpleName', $false)))"
}
if (-not $signtool) { Write-Host "::warning::signtool not found, checked with Get-AuthenticodeSignature only" }
if ($failed -gt 0) { exit 1 }
