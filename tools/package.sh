#!/bin/zsh
# Packages a release for every platform, then the release file for the sync server:
#   dist/windows/…-Setup.exe (and .msi, .zip), dist/Church-Show-<version>-alpha.dmg,
#   dist/Church-Show-<version>-release.tar, for the update server's admin page
set -euo pipefail
cd "${0:A:h}/.."
export REQUIRE_SERVERS=1
zsh tools/package-windows-installers.sh
tools/package-macos.sh
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
tar tf "dist/Church-Show-$VERSION-release.tar" | grep -q 'Setup.exe$' || { echo "error: the release file has no Windows installer" >&2; exit 1; }
