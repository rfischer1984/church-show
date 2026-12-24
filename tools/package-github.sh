#!/bin/zsh
# Builds the installers for the GitHub Releases page into dist/github/:
#   Church-Show-<version>-mac.dmg and Church-Show-<version>-windows-Setup.exe
# They don't check for updates, and have different names from the installers for an update server.
set -euo pipefail
cd "${0:A:h}/.."
export NO_SERVERS=1
unset REQUIRE_SERVERS
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
MAC="dist/Church-Show-$VERSION-alpha.dmg"
WIN="dist/windows/Church-Show-$VERSION-alpha-windows-x64"
for f in "$MAC" "$WIN-Setup.exe"; do
  [[ ! -e "$f" ]] || { echo "error: $f is already there, and this build would replace it. Move it somewhere else, then try again." >&2; exit 1; }
done
SIGN_IDENTITY=${SIGN_IDENTITY:--} zsh tools/package-macos.sh
zsh tools/package-windows-installers.sh

# Stop if the update server's address still got into either app.
if [[ -f tools/release-servers.sh ]]; then
  HOST=$(source tools/release-servers.sh; echo "${${CHURCH_SHOW_UPDATE_SERVER#*://}%%/*}")
  if [[ -n "$HOST" ]] && grep -raqF "$HOST" "dist/Church Show.app" "$WIN"; then
    echo "error: these installers have the update server's address in them. Don't put them on GitHub." >&2
    exit 1
  fi
fi
mkdir -p dist/github
mv "$MAC" "dist/github/Church-Show-$VERSION-mac.dmg"
mv "$WIN-Setup.exe" "dist/github/Church-Show-$VERSION-windows-Setup.exe"
echo "done, ready for the Releases page:"
ls -lh dist/github/*"$VERSION"*
