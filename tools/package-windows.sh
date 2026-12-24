#!/bin/zsh
# Builds a Windows x64 Church Show from this Mac (cross-compiled, not tested here):
#   dist/windows/Church-Show-<version>-windows-x64.zip
#     Church Show.exe, WebView2Loader.dll, libmpv-2.dll, cs_listen.dll, Church Show.ico, README.txt,
#     CHANGELOG.md, THIRD_PARTY.md
# Needs: rustup target x86_64-pc-windows-gnu, cargo-zigbuild, and Zig 0.13 in
# ~/.local/share/zig-macos-aarch64-0.13.0 (or zig on PATH).
# tools/package.sh runs this for every release.
set -euo pipefail
cd "${0:A:h}/.."
export PATH="$HOME/.local/share/zig-macos-aarch64-0.13.0:$PATH"

VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
RELEASE=$(sed -n "s/^## $VERSION \([a-z]*\).*/\1/p" CHANGELOG.md | head -1)
NAME="Church-Show-$VERSION${RELEASE:+-$RELEASE}-windows-x64"
OUT="dist/windows/$NAME"

source tools/servers.sh
echo "==> building $NAME"
cargo zigbuild --release --target x86_64-pc-windows-gnu --features native-workspace --bin present
cargo build --release --example makeicon

rm -rf "$OUT" "dist/windows/$NAME.zip"
mkdir -p "$OUT"
cp target/x86_64-pc-windows-gnu/release/present.exe "$OUT/Church Show.exe"
# The workspace window (WebView2) needs Microsoft's loader next to the .exe in this
# build; it's redistributable and ships with the webview2-com-sys crate.
cp "$(ls -d ~/.cargo/registry/src/*/webview2-com-sys-*/x64 | tail -1)/WebView2Loader.dll" "$OUT/"
cp CHANGELOG.md docs/THIRD_PARTY.md "$OUT/"
# libmpv (LGPL) plays the videos Media Foundation can't; see vendor/libmpv/README.md.
ditto -x -k vendor/libmpv/windows-x64/libmpv-2.zip "$OUT/"
# Listen's speech engine (whisper.cpp, MIT); see vendor/whisper/README.md.
cp vendor/whisper/windows-x64/cs_listen.dll "$OUT/"

echo "==> icon"
ICONS=$(mktemp -d)
for sz in 16 24 32 48 64 128 256; do target/release/examples/makeicon "$ICONS/$sz.png" $sz; done
# A .ico file is a small header plus PNG images (supported since Windows Vista).
python3 - "$ICONS" "$OUT/Church Show.ico" <<'PY'
import struct, sys
d, out = sys.argv[1], sys.argv[2]
sizes = [16, 24, 32, 48, 64, 128, 256]
pngs = [open(f"{d}/{s}.png", "rb").read() for s in sizes]
head = struct.pack("<HHH", 0, 1, len(sizes))
off = 6 + 16 * len(sizes)
entries = b""
for s, p in zip(sizes, pngs):
    entries += struct.pack("<BBBBHHII", s % 256, s % 256, 0, 0, 1, 32, len(p), off)
    off += len(p)
open(out, "wb").write(head + entries + b"".join(pngs))
PY
rm -rf "$ICONS"

cat > "$OUT/README.txt" <<TXT
Church Show $VERSION${RELEASE:+ $RELEASE} for Windows (64-bit, Intel/AMD)

Choose ONE way to use Church Show:
- Recommended: Church-Show-$VERSION-alpha-windows-x64-Setup.exe. It installs the
  app and shortcuts, and installs Microsoft WebView2 if needed (internet needed
  only when that runtime is missing).
- Alternative: Church-Show-$VERSION-alpha-windows-x64.msi. Microsoft WebView2
  must already be installed. This installs the same app as Setup.exe.
- Portable: extract this whole folder and run "Church Show.exe". Keep
  WebView2Loader.dll, libmpv-2.dll and cs_listen.dll next to it. The portable copy does not create an uninstaller.

Installed copies can be removed in Windows Settings -> Apps -> Church Show ->
Uninstall. Projects, presentations, media,
Bibles and settings are retained. You do not need to run both installers.

Needs:
- Windows 10 or 11 with the Microsoft Edge WebView2 Runtime (already part of
  Windows 11 and up-to-date Windows 10).
- For NDI screens: NDI Tools or the NDI Runtime from https://ndi.video/tools/
- For the phone/mobile app announcement: Apple's Bonjour (comes with iTunes).
  Everything else works without it.

File -> Save and Save As save the whole project as .finn. Individual presentations
remain .bcog files for importing and drag-and-drop. Extract the entire ZIP before
running the app; do not copy only the EXE.

Where things are kept:
- Presentations: Documents\\Church Show Library (changeable in Settings)
- Settings: %APPDATA%\\Church Show
- Log file: %LOCALAPPDATA%\\Church Show\\Logs\\present.log (Help -> Show Log Files)

This build is unsigned, so Windows SmartScreen may say "Windows protected your PC"
the first time: choose "More info" -> "Run anyway".

"Church Show.ico" is the app icon, for shortcuts you make yourself.
TXT

(cd dist/windows && /usr/bin/ditto -c -k --norsrc --noextattr --noqtn --keepParent "$NAME" "$NAME.zip")
du -sh "$OUT/Church Show.exe" "dist/windows/$NAME.zip"
echo "done: dist/windows/$NAME.zip"
