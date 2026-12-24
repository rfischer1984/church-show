#!/bin/zsh
# Builds portable EXE + ZIP, native MSI, and an EXE containing that same MSI.
# Dependencies are private to .build-tools; existing user settings are untouched.
set -euo pipefail
cd "${0:A:h}/.."
if [[ "${1:-}" != "--skip-app-build" ]]; then zsh tools/package-windows.sh; fi
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
TOOLS="$PWD/.build-tools"
mkdir -p "$TOOLS/downloads"
if [[ ! -x "$TOOLS/msitools/bin/wixl" ]]; then
  if [[ ! -x "$TOOLS/bin/micromamba" ]]; then
    curl -fL --retry 2 https://micro.mamba.pm/api/micromamba/osx-arm64/latest -o "$TOOLS/downloads/micromamba.tar.bz2"
    tar -xjf "$TOOLS/downloads/micromamba.tar.bz2" -C "$TOOLS" bin/micromamba
  fi
  MAMBA_ROOT_PREFIX="$TOOLS/mamba" "$TOOLS/bin/micromamba" create -y -p "$TOOLS/msitools" -c conda-forge msitools llvm-tools
fi
if [[ ! -x "$TOOLS/msitools/bin/llvm-rc" ]]; then
  MAMBA_ROOT_PREFIX="$TOOLS/mamba" "$TOOLS/bin/micromamba" install -y -p "$TOOLS/msitools" -c conda-forge llvm-tools
fi
if [[ ! -s "$TOOLS/downloads/MicrosoftEdgeWebview2Setup.exe" ]]; then
  curl -fL --retry 2 'https://go.microsoft.com/fwlink/p/?LinkId=2124703' -o "$TOOLS/downloads/MicrosoftEdgeWebview2Setup.exe"
fi
python3 tools/windows/build-installers.py --version "$VERSION" --payload "dist/windows/Church-Show-$VERSION-alpha-windows-x64"

python3 tools/windows/verify-installers.py --version "$VERSION"
