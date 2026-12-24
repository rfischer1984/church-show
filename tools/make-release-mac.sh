#!/usr/bin/env bash
# The Mac half of a release whose Windows installer was built and published from a Windows PC
# (tools\windows\package-windows.ps1). Builds the Mac app and disk image, then packs only the
# disk image into dist/Church-Show-<version>-mac-release.tar, ready for the admin page.
#   bash tools/make-release-mac.sh                  build, then make the release file
#   bash tools/make-release-mac.sh --skip-build     the .dmg is already built: just the release file
set -euo pipefail
cd "$(dirname "$0")/.."
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
export REQUIRE_SERVERS=1
if [[ "${1:-}" != "--skip-build" ]]; then
  # It also makes the usual combined release file; this script's one is the one to publish.
  zsh tools/package-macos.sh
fi
bash tools/make-release.sh --mac "$VERSION"
echo
source tools/release-servers.sh
echo "Publish this one on $CHURCH_SHOW_UPDATE_SERVER/admin:"
echo "  dist/Church-Show-$VERSION-mac-release.tar"
