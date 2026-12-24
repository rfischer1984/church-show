#!/usr/bin/env bash
# Builds Listen's speech engine (cs_listen.c over whisper.cpp) into vendor/whisper/ for both systems:
#   macos-arm64/libcs_listen.dylib  (Metal and Accelerate)
#   windows-x64/cs_listen.dll       (zig, AVX2/FMA/F16C, needs only the Windows C runtime)
# Run it only to update the engine; the app builds just copy the results (see vendor/whisper/README.md).
# Needs cmake, Xcode's clang and Zig 0.13 in ~/.local/share/zig-macos-aarch64-0.13.0.
#   WHISPER_SRC=<whisper.cpp source folder> bash tools/listen-engine/build.sh
set -euo pipefail
cd "$(dirname "$0")/../.."
W=${WHISPER_SRC:-$(ls -d ~/.cargo/registry/src/*/whisper-rs-sys-0.15.0/whisper.cpp | tail -1)}
B=$(mktemp -d)
ZIG="$HOME/.local/share/zig-macos-aarch64-0.13.0/zig"
for t in cc c++ ar ranlib; do
  case $t in cc|c++) printf '#!/bin/sh\nexec "%s" %s -target x86_64-windows-gnu "$@"\n' "$ZIG" $t ;; *) printf '#!/bin/sh\nexec "%s" %s "$@"\n' "$ZIG" $t ;; esac > "$B/z$t"
  chmod +x "$B/z$t"
done
COMMON=(-DCMAKE_BUILD_TYPE=Release -DBUILD_SHARED_LIBS=OFF -DGGML_OPENMP=OFF -DGGML_NATIVE=OFF
  -DWHISPER_BUILD_EXAMPLES=OFF -DWHISPER_BUILD_TESTS=OFF -DWHISPER_BUILD_SERVER=OFF)

# Mac
cmake -S "$W" -B "$B/mac" "${COMMON[@]}" -DCMAKE_OSX_ARCHITECTURES=arm64 -DCMAKE_OSX_DEPLOYMENT_TARGET=12.0 \
  -DGGML_METAL=ON -DGGML_METAL_EMBED_LIBRARY=ON -DGGML_BLAS=ON -DGGML_BLAS_VENDOR=Apple >/dev/null
cmake --build "$B/mac" -j 10 >/dev/null
clang -dynamiclib -O2 -arch arm64 -mmacosx-version-min=12.0 -o vendor/whisper/macos-arm64/libcs_listen.dylib \
  tools/listen-engine/cs_listen.c -I"$W/include" -I"$W/ggml/include" -Wl,-all_load \
  "$B/mac/src/libwhisper.a" "$B/mac/ggml/src/libggml-base.a" "$B/mac/ggml/src/libggml-cpu.a" "$B/mac/ggml/src/libggml.a" \
  "$B/mac/ggml/src/ggml-blas/libggml-blas.a" "$B/mac/ggml/src/ggml-metal/libggml-metal.a" \
  -lc++ -framework Metal -framework Foundation -framework Accelerate -framework MetalKit -install_name @rpath/libcs_listen.dylib
codesign -f -s - vendor/whisper/macos-arm64/libcs_listen.dylib

# Windows (cross-built with zig)
cmake -S "$W" -B "$B/win" -G "Unix Makefiles" "${COMMON[@]}" -DCMAKE_SYSTEM_NAME=Windows -DCMAKE_SYSTEM_PROCESSOR=x86_64 \
  -DCMAKE_C_COMPILER="$B/zcc" -DCMAKE_CXX_COMPILER="$B/zc++" -DCMAKE_AR="$B/zar" -DCMAKE_RANLIB="$B/zranlib" \
  -DGGML_AVX=ON -DGGML_AVX2=ON -DGGML_FMA=ON -DGGML_F16C=ON >/dev/null
cmake --build "$B/win" -j 10 >/dev/null
"$ZIG" c++ -target x86_64-windows-gnu -shared -O2 -o vendor/whisper/windows-x64/cs_listen.dll tools/listen-engine/cs_listen.c \
  -I"$W/include" -I"$W/ggml/include" -Wl,--whole-archive "$B/win/src/libwhisper.a" "$B/win/ggml/src/ggml.a" \
  "$B/win/ggml/src/ggml-cpu.a" "$B/win/ggml/src/ggml-base.a" -Wl,--no-whole-archive -static
rm -f vendor/whisper/windows-x64/cs_listen.lib vendor/whisper/windows-x64/cs_listen.pdb
shasum -a 256 vendor/whisper/macos-arm64/libcs_listen.dylib vendor/whisper/windows-x64/cs_listen.dll
echo "Update the checksums in vendor/whisper/README.md."
