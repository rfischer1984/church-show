#!/usr/bin/env bash
# Makes the release file to drop on the update server's admin page (<server>/admin):
# the Mac disk image and, when it's been built, the Windows installer for the same version,
# signed with the release key and packed into dist/Church-Show-<version>-release.tar.
#   tools/make-release.sh [--mac | --windows] [version]     (default: the version in Cargo.toml)
# --mac or --windows packs only that one, into dist/Church-Show-<version>-<mac|windows>-release.tar:
# for when the other was built on another computer and is already published (the server
# refuses a whole file if any installer in it is already up).
set -euo pipefail
cd "$(dirname "$0")/.."
ONLY=
case "${1:-}" in
  --mac | --windows) ONLY=${1#--}; shift ;;
esac
VERSION=${1:-$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)}
# The sync server's release tool, which signs with the key in
# ~/Library/Application Support/Suite Sync. Rebuilt from its source each time (quick when
# nothing changed), so a release never uses an old one. Set SUITE_SYNC to use another.
SYNC_SRC="${SYNC_SRC:-$HOME/Documents/church-show-sync}"
if [[ -z "${SUITE_SYNC:-}" ]]; then
  SUITE_SYNC="$HOME/Library/Caches/SuiteSyncBuild/go/suite-sync"
  if [[ -d "$SYNC_SRC" ]] && command -v go >/dev/null; then
    (cd "$SYNC_SRC" && go build -trimpath -o "$SUITE_SYNC" ./cmd/suite-sync)
  elif [[ -x "$SUITE_SYNC" ]]; then
    echo "note: using the release tool built earlier; rebuilding it needs Go and $SYNC_SRC" >&2
  fi
fi
if [[ ! -x "$SUITE_SYNC" ]]; then
  echo "note: no release file made; the sync server's release tool needs Go and its source in $SYNC_SRC, or set SUITE_SYNC" >&2
  exit 0
fi
MAC="dist/Church-Show-$VERSION-alpha.dmg"
WIN="dist/windows/Church-Show-$VERSION-alpha-windows-x64-Setup.exe"
case "$ONLY" in
  mac) WANT=("$MAC") ;;
  windows) WANT=("$WIN") ;;
  *) WANT=("$MAC" "$WIN") ;;
esac
FILES=()
for f in "${WANT[@]}"; do
  [[ -f "$f" ]] && FILES+=("$f")
done
if [[ ${#FILES[@]} -eq 0 ]]; then
  echo "error: no ${ONLY:+$ONLY }installer for $VERSION in dist/" >&2
  exit 1
fi
# The release notes: this version's section of the changelog.
NOTES=$(mktemp)
awk -v v="$VERSION" '/^## /{ if (on) exit; if ($2 == v) on = 1 } on' CHANGELOG.md > "$NOTES"
OUT="dist/Church-Show-$VERSION${ONLY:+-$ONLY}-release.tar"
"$SUITE_SYNC" release bundle churchshow "$VERSION" "${FILES[@]}" --notes "$NOTES" --out "$OUT"
rm -f "$NOTES"
