<#
.SYNOPSIS
  LOCAL DEV SIDELOAD TESTING ONLY - NEVER upload a self-signed .msix to Microsoft Partner Center
  or distribute it to end users (other PCs will reject self-signed MSIX packages).

.DESCRIPTION
  Creates or reuses a local self-signed code-signing certificate in Cert:\CurrentUser\My,
  builds a test DeskBridge MSIX matching that Subject CN, signs it with signtool.exe, and prints
  the commands to trust, sideload-install, test deskbridge:// deep links, and uninstall locally.
#>
[CmdletBinding()]
param()

$ErrorActionPreference = "Stop"

$scriptDir = Split-Path -Parent $MyInvocation.MyCommand.Path
$desktopDir = Split-Path -Parent $scriptDir
$releaseDir = Join-Path $desktopDir "release"
New-Item -ItemType Directory -Force -Path $releaseDir | Out-Null

$subject = "CN=DeskBridge Local Dev Test"
$cerPath = Join-Path $releaseDir "deskbridge-dev-test.cer"

# 1. Create or reuse a local self-signed Code Signing certificate
$cert = Get-ChildItem Cert:\CurrentUser\My -CodeSigningCert |
  Where-Object { $_.Subject -eq $subject -and $_.NotAfter -gt (Get-Date).AddDays(7) } |
  Sort-Object NotAfter -Descending |
  Select-Object -First 1

if (-not $cert) {
  Write-Host "Creating self-signed dev certificate ($subject) in Cert:\CurrentUser\My..."
  $cert = New-SelfSignedCertificate `
    -Type Custom `
    -Subject $subject `
    -KeyUsage DigitalSignature `
    -FriendlyName "DeskBridge Local Dev MSIX Test" `
    -CertStoreLocation "Cert:\CurrentUser\My" `
    -TextExtension @("2.5.29.37={text}1.3.6.1.5.5.7.3.3", "2.5.29.19={text}")
}

Export-Certificate -Cert $cert -FilePath $cerPath -Force | Out-Null
Write-Host "Using dev cert Thumbprint=$($cert.Thumbprint) exported to $cerPath"

# 2. Build unsigned MSIX with matching local dev Publisher CN
node (Join-Path $scriptDir "build-msix.mjs") "--publisher=$subject" --skip-upload-bundle
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

$cargoToml = Get-Content (Join-Path $desktopDir "Cargo.toml") -Raw
if ($cargoToml -notmatch '(?m)^version\s*=\s*"([^"]+)"') {
  throw "Unable to parse version from desktop/Cargo.toml"
}
$version = ($Matches[1] -split '[-+]')[0]
$builtMsixPath = Join-Path $releaseDir "DeskBridge-$version-win-x64.msix"
$msixPath = Join-Path $releaseDir "DeskBridge-$version-win-x64-dev-selfsigned.msix"
if (-not (Test-Path $builtMsixPath)) {
  throw "Expected MSIX file not found: $builtMsixPath"
}
Move-Item -Path $builtMsixPath -Destination $msixPath -Force

# 3. Locate newest Windows SDK signtool.exe and sign the local dev MSIX
$signtool = Get-ChildItem "C:\Program Files (x86)\Windows Kits\10\bin\*\x64\signtool.exe" -ErrorAction SilentlyContinue |
  Sort-Object FullName -Descending |
  Select-Object -First 1

if (-not $signtool) {
  throw "signtool.exe not found under C:\Program Files (x86)\Windows Kits\10\bin\*\x64\"
}

Write-Host "Signing local dev MSIX with $($signtool.FullName)..."
& $signtool.FullName sign /sha1 $cert.Thumbprint /fd SHA256 $msixPath
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

if (Test-Path "HKCU:\Software\Classes\deskbridge") {
  Write-Host "NOTE: HKCU:\Software\Classes\deskbridge currently exists (from NSIS/Portable) and takes precedence over MSIX protocol handlers during testing." -ForegroundColor Yellow
}

Write-Host ""
Write-Host "=== LOCAL DEV SIDELOAD TEST READY (DO NOT UPLOAD THIS FILE TO PARTNER CENTER) ===" -ForegroundColor Yellow
Write-Host "1) Trust the dev cert once (run in an elevated Administrator PowerShell):"
Write-Host "   Import-Certificate -FilePath `"$cerPath`" -CertStoreLocation Cert:\LocalMachine\TrustedPeople"
Write-Host ""
Write-Host "2) Install & test the packaged app + deskbridge:// protocol:"
Write-Host "   Add-AppxPackage -ForceUpdateFromAnyVersion -Path `"$msixPath`""
Write-Host "   Start-Process `"deskbridge://join/123456`""
Write-Host ""
Write-Host "3) Uninstall when done:"
Write-Host "   Get-AppxPackage *KabronKline.DeskBridgeSupport* | Remove-AppxPackage"
