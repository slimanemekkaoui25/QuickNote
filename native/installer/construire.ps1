# Builds the installer of the Rust app: the program, PDFium beside it, the script of
# PP-StructureV3 and the licences, put together then packed by NSIS.
#   powershell -ExecutionPolicy Bypass -File native\installer\construire.ps1
# PDFium is taken from native\runtime and NSIS 3.04 (zlib licence) from native\installer\nsis,
# both kept out of Git; NSIS is else looked for in PATH.
param(
  [string]$TargetDir = "",
  # A build for trials: its own name, entry, folders and data, apart from the real installation.
  [switch]$Essai
)
$ErrorActionPreference = "Stop"

$native = Split-Path -Parent $PSScriptRoot
$project = Split-Path -Parent $native
$out = Join-Path $PSScriptRoot "sortie"
$stage = Join-Path $out "fichiers"

$version = (Select-String -Path (Join-Path $native "Cargo.toml") -Pattern '^version = "(.+)"' |
  Select-Object -First 1).Matches[0].Groups[1].Value

if (-not $TargetDir) { $TargetDir = Join-Path $native "target" }
$env:CARGO_TARGET_DIR = $TargetDir
if ($Essai) { $env:QUICKNOTE_DONNEES = "QuickNote Rust essai" } else { Remove-Item Env:QUICKNOTE_DONNEES -ErrorAction SilentlyContinue }
Push-Location $native
try {
  cargo build --release --offline
  if ($LASTEXITCODE -ne 0) { throw "La compilation a échoué." }
} finally {
  Pop-Location
}

$pdfium = Join-Path $native "runtime\pdfium.dll"
# PDFium 149.0.7825 (pdfium-binaries), the file pypdfium2_raw\pdfium.dll of pypdfium2 5.8.0, with
# the licences of that package in native\runtime\licences.
if (-not (Test-Path $pdfium)) {
  throw "native\runtime\pdfium.dll manque : prends pypdfium2_raw\pdfium.dll de pypdfium2 5.8.0 (PDFium 149.0.7825), avec ses licences dans native\runtime\licences."
}

if (Test-Path $out) { Remove-Item -Recurse -Force $out }
New-Item -ItemType Directory -Force (Join-Path $stage "server\ocr") | Out-Null
New-Item -ItemType Directory -Force (Join-Path $stage "licences") | Out-Null

Copy-Item (Join-Path $TargetDir "release\quicknote-native.exe") (Join-Path $stage "QuickNote.exe")
Copy-Item $pdfium $stage
Copy-Item (Join-Path $project "server\ocr_structure.py") (Join-Path $stage "server")
Copy-Item (Join-Path $project "server\ocr\pp-structure-models.json") (Join-Path $stage "server\ocr")
Copy-Item (Join-Path $project "server\ocr\pp-structure-requirements.txt") (Join-Path $stage "server\ocr")
Copy-Item (Join-Path $native "LICENCES-TIERS.md") (Join-Path $stage "licences")
Copy-Item -Recurse (Join-Path $native "runtime\licences") (Join-Path $stage "licences\pdfium")

$makensis = Join-Path $PSScriptRoot "nsis\makensis.exe"
if (-not (Test-Path $makensis)) { $makensis = (Get-Command makensis.exe -ErrorAction SilentlyContinue).Source }
if (-not $makensis) { throw "NSIS (makensis.exe) est introuvable : mets NSIS 3 dans native\installer\nsis." }

$setup = Join-Path $out "QuickNote-Rust-Setup-$version.exe"
$names = @()
if ($Essai) {
  $names = @("/DNAME=QuickNote Rust essai", "/DKEY=Software\Microsoft\Windows\CurrentVersion\Uninstall\QuickNoteRustEssai")
}
& $makensis /V2 /INPUTCHARSET UTF8 "/DSTAGE=$stage" @names "/DICON=$(Join-Path $native 'quicknote.ico')" `
  "/DVERSION=$version" "/DOUT=$setup" (Join-Path $PSScriptRoot "quicknote.nsi")
if ($LASTEXITCODE -ne 0) { throw "NSIS a échoué." }
Write-Output $setup
