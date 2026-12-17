# Prepares a version to publish: builds the installer, then writes beside it the sheet that names
# it, signed with the private key. Nothing is put online: the two files of native\installer\sortie
# are then added to a GitHub release of the project, which must be the latest one.
#   powershell -ExecutionPolicy Bypass -File native\installer\publier.ps1
param(
  [string]$Key = (Join-Path $env:USERPROFILE "QuickNote-cle-signature\cle-privee.bin"),
  [string]$TargetDir = "",
  # Only to sign again an installer already built, as the tests do.
  [string]$Setup = "",
  # A build for trials, apart from the real installation (see construire.ps1).
  [switch]$Essai
)
$ErrorActionPreference = "Stop"

if (-not (Test-Path $Key)) { throw "La clé privée est introuvable : $Key. Crée-la avec cle.ps1." }
if (-not $Setup) {
  $Setup = (& (Join-Path $PSScriptRoot "construire.ps1") -TargetDir $TargetDir -Essai:$Essai | Select-Object -Last 1)
}
$Setup = (Resolve-Path $Setup).Path
$name = Split-Path -Leaf $Setup
if ($name -notmatch '^QuickNote-Rust-Setup-(\d+\.\d+\.\d+)\.exe$') { throw "Nom d'installateur inattendu : $name" }
$version = $Matches[1]

$bytes = [System.IO.File]::ReadAllBytes($Setup)
$sha = [System.Security.Cryptography.SHA256]::Create()
$hash = -join ($sha.ComputeHash($bytes) | ForEach-Object { $_.ToString("x2") })
$sheet = '{"version":"' + $version + '","file":"' + $name + '","size":' + $bytes.Length + ',"sha256":"' + $hash + '"}'

$cng = [System.Security.Cryptography.CngKey]::Import([System.IO.File]::ReadAllBytes($Key),
  [System.Security.Cryptography.CngKeyBlobFormat]::EccPrivateBlob)
$signer = New-Object System.Security.Cryptography.ECDsaCng($cng)
try {
  $signer.HashAlgorithm = [System.Security.Cryptography.CngAlgorithm]::Sha256
  $signature = $signer.SignData([System.Text.Encoding]::UTF8.GetBytes($sheet))
} finally {
  $signer.Dispose()
  $cng.Dispose()
}
$envelope = @{ sheet = $sheet; signature = [Convert]::ToBase64String($signature) } | ConvertTo-Json -Compress
$out = Join-Path (Split-Path -Parent $Setup) "quicknote-mise-a-jour.json"
[System.IO.File]::WriteAllText($out, $envelope, (New-Object System.Text.UTF8Encoding($false)))
Write-Output $Setup
Write-Output $out
