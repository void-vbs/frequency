# Builds dist\Frequency-Setup-<version>-x64.exe. Installs nothing.
$ErrorActionPreference = 'Stop'
. "$PSScriptRoot\env.ps1"
$root = (Resolve-Path "$PSScriptRoot\..").Path

function Invoke-Checked([string]$program, [string[]]$arguments) {
    & $program @arguments
    if ($LASTEXITCODE -ne 0) { throw "$program failed with code $LASTEXITCODE" }
}

& "$PSScriptRoot\fetch-vbcable.ps1"
Hide-LocalPaths $root
Push-Location "$root\desktop"
try {
    Invoke-Checked 'npm.cmd' @('ci', '--no-audit', '--no-fund')
    Invoke-Checked 'npm.cmd' @('run', 'build')
} finally {
    Pop-Location
    $env:CARGO_ENCODED_RUSTFLAGS = $null
}

$version = (Get-Content -Raw "$root\desktop\src-tauri\tauri.conf.json" | ConvertFrom-Json).version
$built = "$root\target\release\bundle\nsis\Frequency_${version}_x64-setup.exe"
New-Item -ItemType Directory -Force "$root\dist" | Out-Null
$out = "$root\dist\Frequency-Setup-$version-x64.exe"
Copy-Item -Force $built $out
Get-FileHash $out | Format-List Path, Hash
