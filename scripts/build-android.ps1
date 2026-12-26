# Builds dist\Frequency-<version>.apk.
#
# A release build needs android\keystore.properties (or the file named by
# FREQUENCY_KEYSTORE_PROPERTIES) with storeFile, storePassword, keyAlias and
# keyPassword; storeFile is relative to that file. Without it, or with -DebugBuild,
# the result is Frequency-<version>-debug.apk, only for testing.
param([switch]$DebugBuild)
$ErrorActionPreference = 'Stop'
. "$PSScriptRoot\env.ps1"
$root = (Resolve-Path "$PSScriptRoot\..").Path

function Invoke-Checked([string]$program, [string[]]$arguments) {
    & $program @arguments
    if ($LASTEXITCODE -ne 0) { throw "$program failed with code $LASTEXITCODE" }
}

$keystore = if ($env:FREQUENCY_KEYSTORE_PROPERTIES) { $env:FREQUENCY_KEYSTORE_PROPERTIES } else { "$root\android\keystore.properties" }
$release = -not $DebugBuild -and (Test-Path $keystore)
if (-not $release) { Write-Warning 'No release key: building a debug APK.' }

Push-Location $root
Hide-LocalPaths $root
try {
    Invoke-Checked 'cargo' @('ndk', '-t', 'arm64-v8a', '-t', 'armeabi-v7a', '-t', 'x86_64', '-P', '26',
        '-o', 'android/app/src/main/jniLibs', 'build', '--release', '--locked', '-p', 'frequency-android')
    Push-Location android
    try {
        $task = if ($release) { ':app:assembleRelease' } else { ':app:assembleDebug' }
        Invoke-Checked '.\gradlew.bat' @($task, '--console=plain')
    } finally {
        Pop-Location
    }
} finally {
    Pop-Location
    $env:CARGO_ENCODED_RUSTFLAGS = $null
}

$version = [regex]::Match((Get-Content -Raw "$root\android\app\build.gradle.kts"), 'versionName = "([^"]+)"').Groups[1].Value
$kind = if ($release) { 'release' } else { 'debug' }
$suffix = if ($release) { '' } else { '-debug' }
New-Item -ItemType Directory -Force "$root\dist" | Out-Null
$out = "$root\dist\Frequency-$version$suffix.apk"
Copy-Item -Force "$root\android\app\build\outputs\apk\$kind\app-$kind.apk" $out
Invoke-Checked "$env:ANDROID_HOME\build-tools\36.0.0\apksigner.bat" @('verify', '--print-certs', $out)
Get-FileHash $out | Format-List Path, Hash
