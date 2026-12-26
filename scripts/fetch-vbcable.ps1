# Downloads the official VB-CABLE package and unpacks it, unmodified, where the
# installer picks it up. It is never committed. VB-CABLE is donationware by
# VB-Audio: https://www.vb-cable.com
param([switch]$Force)
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'

$url = 'https://download.vb-audio.com/Download_CABLE/VBCABLE_Driver_Pack46.zip'
$sha256 = 'BC44E8974191A5A2427D6C979E2DAB08DBB09925F3F435DFA2F0BA3E45B6EB90'
$target = Join-Path $PSScriptRoot '..\desktop\src-tauri\vendor\vbcable'
$setup = Join-Path $target 'VBCABLE_Setup_x64.exe'

function Test-Signature([string]$file, [string[]]$signers) {
    $signature = Get-AuthenticodeSignature -LiteralPath $file
    if ($signature.Status -ne 'Valid' -or -not ($signers | Where-Object { $signature.SignerCertificate.Subject -like "*$_*" })) {
        throw "$file is not signed by $($signers -join ' or ') ($($signature.Status))."
    }
}

function Test-Package([string]$folder) {
    foreach ($name in 'VBCABLE_Setup.exe', 'VBCABLE_Setup_x64.exe', 'VBCABLE_ControlPanel.exe') {
        Test-Signature (Join-Path $folder $name) 'CN=BUREL VINCENT'
    }
    # Where VB-CABLE is installed, Windows reports the driver's catalog, signed by
    # Microsoft, instead of the author's own signature.
    Test-Signature (Join-Path $folder 'vbaudio_cable64_win10.sys') 'CN=BUREL VINCENT', 'O=Microsoft Corporation'
    Test-Signature (Join-Path $folder 'vbaudio_cable64_win10.cat') 'O=Microsoft Corporation'
}

if ((Test-Path $setup) -and -not $Force) {
    Test-Package $target
    Write-Host 'VB-CABLE is already here and its signatures are valid.'
    return
}

$work = Join-Path $PSScriptRoot '..\target\vbcable'
if (Test-Path $work) { Remove-Item -Recurse -Force $work }
New-Item -ItemType Directory -Force "$work\files" | Out-Null
$zip = Join-Path $work 'pack.zip'
Invoke-WebRequest -Uri $url -OutFile $zip -UseBasicParsing
$found = (Get-FileHash -Algorithm SHA256 $zip).Hash
if ($found -ne $sha256) {
    throw "The package changed: SHA-256 is $found. Check it by hand on https://vb-audio.com/Cable/ and update this script."
}
Expand-Archive -Path $zip -DestinationPath "$work\files"
Test-Package "$work\files"

New-Item -ItemType Directory -Force $target | Out-Null
Copy-Item "$work\files\*" $target -Recurse -Force
Write-Host 'VB-CABLE downloaded and verified.'
