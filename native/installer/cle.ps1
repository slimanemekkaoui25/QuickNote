# Makes the key that signs the updates, once. The private half stays in a folder outside the
# project and is never shown; the public half is what native\src\update.rs carries.
#   powershell -ExecutionPolicy Bypass -File native\installer\cle.ps1
# Keep a copy of the private key somewhere safe: lost, the installed apps cannot be updated any more;
# stolen, anyone could send them a program.
param(
  [string]$Folder = (Join-Path $env:USERPROFILE "QuickNote-cle-signature")
)
$ErrorActionPreference = "Stop"

$private = Join-Path $Folder "cle-privee.bin"
$public = Join-Path $Folder "cle-publique.txt"
if (Test-Path $private) { throw "Une clé existe déjà dans $Folder : je ne la remplace pas." }
New-Item -ItemType Directory -Force $Folder | Out-Null

$creation = New-Object System.Security.Cryptography.CngKeyCreationParameters
$creation.ExportPolicy = [System.Security.Cryptography.CngExportPolicies]::AllowPlaintextExport
# No name: the key lives only in memory, and Windows keeps no copy of it. ($null would become "",
# a key stored under an empty name.)
$key = [System.Security.Cryptography.CngKey]::Create([System.Security.Cryptography.CngAlgorithm]::ECDsaP256, [NullString]::Value, $creation)
if (-not $key.IsEphemeral) { $key.Delete(); throw "Windows a gardé la clé : rien n'est écrit." }
try {
  [System.IO.File]::WriteAllBytes($private, $key.Export([System.Security.Cryptography.CngKeyBlobFormat]::EccPrivateBlob))
  $blob = $key.Export([System.Security.Cryptography.CngKeyBlobFormat]::EccPublicBlob)
  [System.IO.File]::WriteAllText($public, [Convert]::ToBase64String($blob))
} finally {
  $key.Dispose()
}
# Only this account may read the private key.
& icacls $private /inheritance:r /grant:r "$($env:USERNAME):(R,W)" | Out-Null
Write-Output "Clé créée dans $Folder. Clé publique : $public"
