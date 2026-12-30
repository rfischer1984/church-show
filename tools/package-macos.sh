#!/bin/zsh
# Builds dist/Church Show.app and dist/Church-Show-<version>.dmg.
#
# The app is self-contained: every Church Show program is inside it, and they
# only link macOS system frameworks. libmpv sits in Contents/Frameworks and is
# loaded at run time. Double-clicking runs the launcher
# (Contents/MacOS/ChurchShow); the command-line tools are next to it.
#
# INTEL=1 builds the app for Intel Macs instead, into dist/intel/Church Show.app and
# dist/Church-Show-<version>-intel.dmg. It isn't added to the release file yet.
#
# Signed with a Developer ID certificate and notarized when this Mac is set up for it (see below). Otherwise the
# first launch on other Macs needs
# right-click → Open, or: xattr -dr com.apple.quarantine "/Applications/Church Show.app"
set -euo pipefail
cd "${0:A:h}/.."

VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
# "alpha" / "beta" from the newest CHANGELOG heading ("## 0.1.0 alpha — date"); empty for a final release.
RELEASE=$(sed -n "s/^## $VERSION \([a-z]*\).*/\1/p" CHANGELOG.md | head -1)
LABEL="$VERSION${RELEASE:+ $RELEASE}"
DIST=dist
# NATIVE_TEST=1: "Church Show Native Test.app" — the native workspace, beside the regular app.
NATIVE_TEST=${NATIVE_TEST:-}
if [[ -n "$NATIVE_TEST" ]]; then
  NAME="Church Show Native Test"
  BUNDLE_ID="org.churchshow.ChurchShowNativeTest"
  FEATURES=(--features native-workspace)
else
  NAME="Church Show"
  BUNDLE_ID="org.churchshow.ChurchShow"
  # Church Show is the native workspace (since 0.28.0).
  FEATURES=(--features native-workspace)
fi
# The app is for Apple silicon, or for Intel Macs with INTEL=1.
INTEL=${INTEL:-}
if [[ -n "$INTEL" ]]; then
  TARGET=x86_64-apple-darwin; VENDOR=macos-x64; APPDIR="$DIST/intel"
else
  TARGET=aarch64-apple-darwin; VENDOR=macos-arm64; APPDIR="$DIST"
fi
# This Mac's own kind builds in target/release, the other in target/<target>/release.
BUILD=(); BIN=target/release
if [[ "$TARGET" != "$(rustc -vV | sed -n 's/^host: //p')" ]]; then
  BUILD=(--target "$TARGET"); BIN="target/$TARGET/release"
fi
APP="$APPDIR/$NAME.app"
export MACOSX_DEPLOYMENT_TARGET=12.0

# Who signs it. A Developer ID certificate shows the developer's name, and Apple can notarize the app, so it
# opens on other Macs without a warning. An Apple Development certificate has the Apple account's email in its
# name, which anyone with the app can read, so it's only for builds that stay on this Mac: a release stops here.
# The same certificate every time also makes a Keychain "Always Allow" (the sync sign-in) last across updates.
# SIGN_IDENTITY=- signs ad-hoc (no name).
identity() { security find-identity -v -p codesigning 2>/dev/null | sed -nE "s/.*\"($1: .*)\"/\1/p" | head -1; }
SIGN=${SIGN_IDENTITY:-$(identity "Developer ID Application")}
if [[ -z "$SIGN" && -n "${REQUIRE_SERVERS:-}" ]]; then
  echo "error: a release needs a Developer ID Application certificate. Make one in Xcode: Settings, Accounts, Manage Certificates, +. SIGN_IDENTITY=- signs without a name instead." >&2
  exit 1
fi
SIGN=${SIGN:-$(identity "Apple Development")}
SIGN=${SIGN:--}
# Apple only notarizes signatures with its own time stamp.
STAMP=--timestamp=none
[[ "$SIGN" == "Developer ID Application:"* ]] && STAMP=--timestamp

source tools/servers.sh
echo "==> building $NAME $LABEL${INTEL:+ for Intel Macs}"
cargo build --release --bins "${FEATURES[@]}" "${BUILD[@]}"
cargo build --release --example makeicon

echo "==> assembling $APP"
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp docs/THIRD_PARTY.md "$APP/Contents/Resources/"
cp "$BIN/launcher" "$APP/Contents/MacOS/ChurchShow"
# The launcher opens the native workspace when this marker is there.
if [[ -n "$NATIVE_TEST" ]]; then touch "$APP/Contents/Resources/native-workspace"; fi
for b in present; do
  cp "$BIN/$b" "$APP/Contents/MacOS/$b"
done
# libmpv (LGPL) plays the videos Apple's player can't: MKV, WebM, AVI, WMV, MPEG, OGG.
# Church Show loads it at run time from Contents/Frameworks; see vendor/libmpv/README.md.
mkdir -p "$APP/Contents/Frameworks"
cp vendor/libmpv/$VENDOR/*.dylib "$APP/Contents/Frameworks/"
# Listen's speech engine (whisper.cpp, MIT); see vendor/whisper/README.md. Links only macOS itself.
# There isn't one for Intel Macs.
[[ -n "$INTEL" ]] || cp vendor/whisper/macos-arm64/libcs_listen.dylib "$APP/Contents/Frameworks/"

# Icon
ICONSET=$(mktemp -d)/ChurchShow.iconset
mkdir -p "$ICONSET"
for sz in 16 32 128 256 512; do
  target/release/examples/makeicon "$ICONSET/icon_${sz}x${sz}.png" $sz
  target/release/examples/makeicon "$ICONSET/icon_${sz}x${sz}@2x.png" $((sz * 2))
done
iconutil -c icns "$ICONSET" -o "$APP/Contents/Resources/ChurchShow.icns"
# .bcog document icon (same logo on a page)
DOCSET=$(mktemp -d)/bcog.iconset
mkdir -p "$DOCSET"
for sz in 16 32 128 256 512; do
  target/release/examples/makeicon "$DOCSET/icon_${sz}x${sz}.png" $sz --doc
  target/release/examples/makeicon "$DOCSET/icon_${sz}x${sz}@2x.png" $((sz * 2)) --doc
done
iconutil -c icns "$DOCSET" -o "$APP/Contents/Resources/bcog.icns"
rm -rf "${ICONSET:h}"

cat > "$APP/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>$NAME</string>
  <key>CFBundleDisplayName</key><string>$NAME</string>
  <key>NSAppleEventsUsageDescription</key><string>Church Show uses PowerPoint or Keynote to make pictures of the slides you import.</string>
  <key>NSAppDataUsageDescription</key><string>Church Show gives PowerPoint or Keynote a temporary copy of the presentation you choose to import.</string>
  <key>CFBundleIdentifier</key><string>$BUNDLE_ID</string>
  <key>CFBundleExecutable</key><string>ChurchShow</string>
  <key>CFBundleIconFile</key><string>ChurchShow</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>UTExportedTypeDeclarations</key>
  <array><dict>
    <key>UTTypeIdentifier</key><string>org.churchshow.finn</string>
    <key>UTTypeDescription</key><string>Church Show Project</string>
    <key>UTTypeConformsTo</key><array><string>public.data</string><string>public.content</string></array>
    <key>UTTypeIconFile</key><string>bcog</string>
    <key>UTTypeTagSpecification</key><dict><key>public.filename-extension</key><array><string>finn</string></array></dict>
  </dict><dict>
    <key>UTTypeIdentifier</key><string>org.churchshow.bcog</string>
    <key>UTTypeDescription</key><string>Church Show Presentation</string>
    <key>UTTypeConformsTo</key><array><string>public.data</string><string>public.content</string></array>
    <key>UTTypeIconFile</key><string>bcog</string>
    <key>UTTypeTagSpecification</key><dict><key>public.filename-extension</key><array><string>bcog</string></array></dict>
  </dict></array>
  <key>CFBundleDocumentTypes</key>
  <array><dict>
    <key>CFBundleTypeName</key><string>Church Show Presentation</string>
    <key>CFBundleTypeRole</key><string>Editor</string>
    <key>CFBundleTypeIconFile</key><string>bcog</string>
    <key>LSHandlerRank</key><string>$([[ -n "$NATIVE_TEST" ]] && echo Alternate || echo Owner)</string>
    <key>LSItemContentTypes</key><array><string>org.churchshow.finn</string><string>org.churchshow.bcog</string></array>
  </dict></array>
  <key>CFBundleShortVersionString</key><string>$VERSION</string>
  <key>CFBundleVersion</key><string>$VERSION</string>
  <key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
  <key>LSMinimumSystemVersion</key><string>$MACOSX_DEPLOYMENT_TARGET</string>
  <key>LSApplicationCategoryType</key><string>public.app-category.productivity</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSMicrophoneUsageDescription</key><string>Listen hears the microphone or input you pick in Settings → Listen. The sound stays on this Mac.</string>
  <key>NSAudioCaptureUsageDescription</key><string>Listen hears what this Mac plays when you pick Computer sound in Settings → Listen. The sound stays on this Mac.</string>
  <key>NSLocalNetworkUsageDescription</key>
  <string>Church Show finds your church's sync server on your local network, and serves the phone remote and stage display to devices on it.</string>
  <key>NSHumanReadableCopyright</key><string>Church Show</string>
</dict>
</plist>
PLIST

echo "==> checking it's self-contained"
# Every program and library is for the kind of Mac this app is for.
for f in "$APP"/Contents/MacOS/* "$APP"/Contents/Frameworks/*.dylib; do
  [[ "$(lipo -archs "$f")" == *"${${TARGET%%-*}/aarch64/arm64}"* ]] || { echo "error: $f isn't for $TARGET" >&2; exit 1; }
done
for f in "$APP"/Contents/MacOS/*; do
  if otool -L "$f" | tail -n +2 | awk '{print $1}' | grep -vE '^(/usr/lib/|/System/Library/)'; then
    echo "error: $f links a non-system library" >&2; exit 1
  fi
done
# The bundled libmpv libraries may only link each other (@rpath, found beside them) or the system.
for f in "$APP"/Contents/Frameworks/*.dylib; do
  if otool -L "$f" | tail -n +2 | awk '{print $1}' | grep -vE '^(/usr/lib/|/System/Library/|@rpath/)'; then
    echo "error: $f links a library outside the app" >&2; exit 1
  fi
  [[ $(basename "$f") == libcs_listen.dylib ]] && continue
  otool -l "$f" | grep -q '@loader_path' || { echo "error: $f can't find the libraries beside it" >&2; exit 1; }
done

echo "==> signing ($([[ "$SIGN" == "-" ]] && echo ad-hoc || echo "$SIGN"))"
# The entitlement lets present load NDI Tools' libndi (another developer's signature).
ENT=tools/entitlements.plist
for f in "$APP"/Contents/Frameworks/*.dylib; do codesign --force --sign "$SIGN" $STAMP "$f"; done
# The launcher is the app's main program: signing it checks the programs beside it, so it's signed last, with the app.
for f in "$APP"/Contents/MacOS/*; do
  [[ "$(basename "$f")" == ChurchShow ]] && continue
  codesign --force --sign "$SIGN" --options runtime --entitlements "$ENT" $STAMP "$f"
done
codesign --force --sign "$SIGN" --options runtime --entitlements "$ENT" $STAMP "$APP"
codesign --verify --deep --strict "$APP"

echo "==> disk image"
DMG="$DIST/${NAME// /-}-$VERSION${RELEASE:+-$RELEASE}${INTEL:+-intel}.dmg"
STAGE=$(mktemp -d)
cp -R "$APP" "$STAGE/"
ln -s /Applications "$STAGE/Applications"
rm -f "$DMG"
hdiutil create -quiet -volname "$NAME $LABEL" -srcfolder "$STAGE" -format UDZO "$DMG"
rm -rf "$STAGE"

# Notarizing: Apple checks the disk image, and its approval is attached to it. The sign-in for it is kept in the
# Keychain under this name: xcrun notarytool store-credentials church-show
NOTARY=${NOTARY_PROFILE:-church-show}
if [[ "$SIGN" == "Developer ID Application:"* ]]; then
  codesign --force --sign "$SIGN" --timestamp "$DMG"
  if xcrun notarytool history --keychain-profile "$NOTARY" >/dev/null 2>&1; then
    echo "==> notarizing (Apple usually takes a few minutes)"
    xcrun notarytool submit "$DMG" --keychain-profile "$NOTARY" --wait | tee "$DIST/notary.log"
    grep -q 'status: Accepted' "$DIST/notary.log" || { echo "error: Apple didn't notarize it; see dist/notary.log" >&2; exit 1; }
    xcrun stapler staple "$DMG"
  else
    echo "note: not notarized, so macOS warns the first time it's opened. Set it up with: xcrun notarytool store-credentials $NOTARY" >&2
  fi
fi

du -sh "$APP" "$DMG"
echo "done: $APP"
echo "      $DMG"

# A build without an update server has no release file to make.
[[ -z "$INTEL" && -n "${CHURCH_SHOW_UPDATE_SERVER:-}" ]] || exit 0
echo "==> release file"
bash tools/make-release.sh "$VERSION"
