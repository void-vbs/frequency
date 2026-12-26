# For release builds: panic messages carry source paths, and those would publish
# the name of the Windows account. Call it after CARGO_HOME is set.
function Hide-LocalPaths([string]$root) {
    $cargo = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { "$HOME\.cargo" }
    $rustup = if ($env:RUSTUP_HOME) { $env:RUSTUP_HOME } else { "$HOME\.rustup" }
    $flags = "--remap-path-prefix=$cargo=cargo", "--remap-path-prefix=$rustup=rustup", "--remap-path-prefix=$root=frequency"
    $env:CARGO_ENCODED_RUSTFLAGS = $flags -join [char]0x1f
}

# Development environment for this machine. Dot-source it: . .\scripts\env.ps1
# Override FREQUENCY_DEVTOOLS when the tools live somewhere else.
$tools = if ($env:FREQUENCY_DEVTOOLS) { $env:FREQUENCY_DEVTOOLS } else { 'D:\DevTools' }
# On any other machine, keep the tools and variables it already has.
if (-not (Test-Path $tools)) { return }
$env:ANDROID_HOME = "$tools\Android\Sdk"
$env:ANDROID_SDK_ROOT = $env:ANDROID_HOME
$env:ANDROID_NDK_HOME = "$env:ANDROID_HOME\ndk\28.2.13676358"
$env:GRADLE_USER_HOME = "$tools\gradle-home"
$env:npm_config_cache = "$tools\npm-cache"
$env:Path = "$tools\cargo-tools\bin;$env:ANDROID_HOME\platform-tools;$env:Path"
# Keeps the cargo registry off C:. rustup still finds its toolchains by itself.
if (-not $env:CARGO_HOME) { $env:CARGO_HOME = "$tools\cargo-home" }
