#!/usr/bin/env bash
# Build the tinyhlds binary for every cross target in docs/src/contributing/building.md,
# run the ones that have a runner, and print a table. Idempotent: cargo rebuilds
# only what changed.
#
# Tools come from the environment, never from paths in the repo:
#   QEMU_AARCH64      qemu-aarch64; unset = skip the aarch64 run
#   QEMU_ARM          qemu-arm; unset = skip the armv7 run
#   ANDROID_NDK_HOME  Android NDK root; unset = skip the android build
# A target whose tool is unset prints SKIP and is not a failure.
#
# Scripts and databases compile C, so a musl target needs a C compiler for it. With the
# musl-gcc of musl's own sources: set CC_<target> to it, put links named musl-ar and
# musl-strip beside it, and set TARGET_LD="<musl-gcc> -Wl,--unresolved-symbols=ignore-all"
# (the host's libgcc wants a glibc symbol in the unused luajit program).
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"
export PATH="$HOME/.cargo/bin:$PATH"

VERSION="$(sed -n 's/^version = "\(.*\)"$/\1/p' crates/tinyhlds/Cargo.toml | head -n 1)"
EXPECTED="tinyhlds $VERSION"

X86=x86_64-unknown-linux-musl
A64=aarch64-unknown-linux-musl
ARM=armv7-unknown-linux-musleabihf
AND=aarch64-linux-android
IOS=aarch64-apple-ios

ROWS=()
FAILED=0

log() { echo "[xbuild] $*"; }

add_row() { # target built ran
  ROWS+=("$(printf '%-34s %-6s %s' "$1" "$2" "$3")")
  if [ "$2" = no ] || [ "$3" = no ]; then FAILED=1; fi
}

build_bin() { # triple
  cargo build --release --target "$1" -p tinyhlds --bin tinyhlds
}

# check_version <label> <exe> [runner words...]: run "<runner> <exe> +ip 127.0.0.1 --version" and compare.
check_version() {
  local label="$1" exe="$2" out
  shift 2
  if out="$("$@" "$exe" +ip 127.0.0.1 --version 2>&1)" && [ "$out" = "$EXPECTED" ]; then
    log "$label ran: $out"
    return 0
  fi
  log "$label FAILED: --version printed '$out', want '$EXPECTED'"
  return 1
}

# x86_64 musl: the host runs it, no emulator.
built=no; ran=no
if build_bin "$X86"; then
  built=yes
  if check_version "$X86" "target/$X86/release/tinyhlds"; then ran=yes; fi
fi
add_row "$X86" "$built" "$ran"

# aarch64 musl: under qemu-aarch64 when QEMU_AARCH64 is set.
built=no; ran=skip
if build_bin "$A64"; then
  built=yes
  if [ -z "${QEMU_AARCH64:-}" ]; then
    log "SKIP run $A64: QEMU_AARCH64 is unset"
  else
    ran=no
    if check_version "$A64" "target/$A64/release/tinyhlds" "$QEMU_AARCH64"; then ran=yes; fi
  fi
fi
add_row "$A64" "$built" "$ran"

# armv7 musl: under qemu-arm when QEMU_ARM is set.
built=no; ran=skip
if build_bin "$ARM"; then
  built=yes
  if [ -z "${QEMU_ARM:-}" ]; then
    log "SKIP run $ARM: QEMU_ARM is unset"
  else
    ran=no
    if check_version "$ARM" "target/$ARM/release/tinyhlds" "$QEMU_ARM"; then ran=yes; fi
  fi
fi
add_row "$ARM" "$built" "$ran"

# Android: the NDK clang wrapper is the linker. No emulator here, so no run.
built=no; ran=skip
if [ -z "${ANDROID_NDK_HOME:-}" ]; then
  log "SKIP build $AND: ANDROID_NDK_HOME is unset"
  built=skip
elif (
  export CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER="$ANDROID_NDK_HOME/toolchains/llvm/prebuilt/linux-x86_64/bin/aarch64-linux-android28-clang"
  build_bin "$AND"
); then
  built=yes
  log "SKIP run $AND: no emulator in this script"
fi
if [ "$built" = no ]; then ran=no; fi
add_row "$AND" "$built" "$ran"

# iOS: staticlib only, so no Apple linker or SDK is needed. No simulator here, so no run.
built=no; ran=skip
if cargo rustc --release --target "$IOS" -p tinyhlds-ffi --lib --crate-type staticlib; then
  built=yes
  log "SKIP run $IOS: no simulator in this script"
fi
add_row "$IOS" "$built" "$ran"

echo
printf '%-34s %-6s %s\n' "target" "built" "ran"
for row in "${ROWS[@]}"; do
  echo "$row"
done
echo
log "artifacts:"
for f in \
  "target/$X86/release/tinyhlds" \
  "target/$A64/release/tinyhlds" \
  "target/$ARM/release/tinyhlds" \
  "target/$AND/release/tinyhlds" \
  "target/$IOS/release/libtinyhlds_ffi.a"; do
  if [ -f "$f" ]; then
    printf '  %10s bytes  %s\n' "$(stat -c %s "$f")" "$f"
  fi
done

exit "$FAILED"
