#!/usr/bin/env bash
# Builds libtinyhlds_ffi.so for arm64 Android and copies it to src/main/jniLibs/arm64-v8a,
# where the Gradle build packs it and the JNI shim links it.
#
#   ANDROID_NDK_HOME  Android NDK root (required). The linker is its clang for API 26,
#                     the module's minSdk, as in scripts/xbuild.sh.
#
# The library is built with --profile release-ffi so a panic unwinds to the C ABI's
# catch_unwind instead of aborting the app. Idempotent: cargo rebuilds only what changed.
set -euo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT="$(cd "$HERE/../.." && pwd)"
TARGET=aarch64-linux-android
API=26
PROFILE=release-ffi
export PATH="$HOME/.cargo/bin:$PATH"

if [ -z "${ANDROID_NDK_HOME:-}" ]; then
  echo "build_rust.sh: ANDROID_NDK_HOME is unset; point it at an Android NDK (r26 or newer)" >&2
  exit 1
fi
case "$(uname -s)" in
  Linux) HOST=linux-x86_64 ;;
  Darwin) HOST=darwin-x86_64 ;; # the NDK ships universal binaries under this name
  *) echo "build_rust.sh: unsupported host $(uname -s)" >&2; exit 1 ;;
esac
BIN="$ANDROID_NDK_HOME/toolchains/llvm/prebuilt/$HOST/bin"
CLANG="$BIN/$TARGET$API-clang"
if [ ! -x "$CLANG" ]; then
  echo "build_rust.sh: no $CLANG; is ANDROID_NDK_HOME an NDK root?" >&2
  exit 1
fi

export CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER="$CLANG"
export CC_aarch64_linux_android="$CLANG"
export AR_aarch64_linux_android="$BIN/llvm-ar"

cd "$ROOT"
# Only the cdylib. The soname lets the shim's DT_NEEDED name the file, not the build
# path; 16 KB pages keep it loadable on Android 15 devices with 16 KB pages.
cargo rustc -p tinyhlds-ffi --lib --crate-type cdylib --profile "$PROFILE" --target "$TARGET" -- \
  -C link-arg=-Wl,-soname,libtinyhlds_ffi.so \
  -C link-arg=-Wl,-z,max-page-size=16384

OUT="$HERE/src/main/jniLibs/arm64-v8a"
mkdir -p "$OUT"
cp "target/$TARGET/$PROFILE/libtinyhlds_ffi.so" "$OUT/"
echo "build_rust.sh: $OUT/libtinyhlds_ffi.so ($(wc -c <"$OUT/libtinyhlds_ffi.so") bytes)"
