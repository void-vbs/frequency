#!/bin/bash
# Builds dist/ for Linux: .deb, AppImage and .tar.gz, for this processor.
#
# Build on the oldest system to support, since the programs need its C library or
# a newer one: Ubuntu 22.04 for the releases. It needs Rust, Node.js and
#   libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev libpulse-dev
#   patchelf file xdg-utils gstreamer1.0-plugins-base gstreamer1.0-plugins-good
set -euo pipefail
root=$(cd "$(dirname "$0")/.." && pwd)
cd "$root/desktop"

# Panic messages carry source paths, which would publish the name of the user.
cargo=${CARGO_HOME:-$HOME/.cargo} rustup=${RUSTUP_HOME:-$HOME/.rustup}
sep=$'\x1f'
export CARGO_ENCODED_RUSTFLAGS="--remap-path-prefix=$cargo=cargo${sep}--remap-path-prefix=$rustup=rustup${sep}--remap-path-prefix=$root=frequency"
# linuxdeploy is an AppImage itself; this way it needs no FUSE. Ours is stripped already.
export APPIMAGE_EXTRACT_AND_RUN=1 NO_STRIP=1

[ -x node_modules/.bin/tauri ] || npm ci --no-audit --no-fund
node node_modules/@tauri-apps/cli/tauri.js build --bundles deb,appimage -- --locked

version=$(node -p 'require("./src-tauri/tauri.conf.json").version')
case $(uname -m) in
    x86_64) arch=x86_64 deb=amd64 ;;
    aarch64) arch=aarch64 deb=arm64 ;;
    *) echo "unknown processor" >&2; exit 1 ;;
esac
built=${CARGO_TARGET_DIR:-$root/target}/release
dist=$root/dist
mkdir -p "$dist"
cp "$built/bundle/appimage/Frequency_${version}_$deb.AppImage" "$dist/Frequency-$version-$arch.AppImage"
cp "$built/bundle/deb/Frequency_${version}_$deb.deb" "$dist/Frequency-$version-$deb.deb"

# The same files as the .deb, for other distributions.
name=Frequency-$version-linux-$arch
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir -p "$work/$name"
cp "$built/frequency" "$root/LICENSE" "$work/$name/"
cp src-tauri/icons/icon.png "$work/$name/frequency.png"
cp src-tauri/linux/frequency.desktop "$work/$name/frequency.desktop"
tar -C "$work" --owner=0 --group=0 --numeric-owner --sort=name -czf "$dist/$name.tar.gz" "$name"

cd "$dist"
sha256sum "Frequency-$version-$arch.AppImage" "Frequency-$version-$deb.deb" "$name.tar.gz"
