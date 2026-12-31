#!/usr/bin/env bash
# Rebuild the committed test maps (testdata/maps/*.bsp) from their .map sources.
#
# Compiler: seedee/SDHLT at the pinned commit below, built from source with the
# Linux Makefile (sdHLCSG, sdHLBSP, sdHLVIS, sdHLRAD). Nothing Valve-made is
# involved: the textures come from make_testwad.py and the maps from
# make_testmaps.py.
#
# Usage: scripts/build_testmap.sh
#   SDHLT_SRC=<dir>  use an existing checkout at SDHLT_SHA instead of downloading
#   WORK=<dir>       build directory (default: a fresh mktemp directory)
#
# Exits non-zero if the compiler does not build or a map is not BSP30.
set -euo pipefail

HERE="$(cd "$(dirname "$0")" && pwd)"
REPO="$(cd "$HERE/.." && pwd)"
SDHLT_SHA="d51cb01d0a70d1c7c4b3df3c53dc566a5e7e7011"  # v1.3.1
WORK="${WORK:-$(mktemp -d)}"
SRC="${SDHLT_SRC:-$WORK/sdhlt-src}"
TOOLS="$SRC/src/sdhlt"
BIN="$TOOLS/bin"
MAPS="$REPO/testdata/maps"
WADS="$REPO/testdata/wads"

if [ -z "${SDHLT_SRC:-}" ]; then
    mkdir -p "$SRC"
    curl -fsSL "https://codeload.github.com/seedee/SDHLT/tar.gz/$SDHLT_SHA" \
        | tar xz -C "$SRC" --strip-components=1
fi

if [ ! -x "$BIN/sdHLCSG" ] || [ ! -x "$BIN/sdHLBSP" ] || [ ! -x "$BIN/sdHLVIS" ] || [ ! -x "$BIN/sdHLRAD" ]; then
    make -C "$TOOLS" -j"$(nproc)" sdHLCSG sdHLBSP sdHLVIS sdHLRAD > "$WORK/tools-build.log" 2>&1 \
        || { echo "SDHLT did not build; see $WORK/tools-build.log" >&2; exit 1; }
fi

mkdir -p "$MAPS" "$WADS"
python3 -I "$HERE/make_testwad.py" "$WADS/testmap.wad"

for name in testroom wedge watertest laddertest training_round2; do
    dir="$WORK/$name"
    rm -rf "$dir"
    mkdir -p "$dir"
    cp "$WADS/testmap.wad" "$dir/"
    python3 -I "$HERE/make_testmaps.py" "$dir" testmap.wad > /dev/null
    (
        cd "$dir"
        "$BIN/sdHLCSG" "$name" > csg.out 2>&1
        "$BIN/sdHLBSP" "$name" > bsp.out 2>&1
        "$BIN/sdHLVIS" "$name" > vis.out 2>&1
        "$BIN/sdHLRAD" "$name" > rad.out 2>&1
    )
    python3 -I "$HERE/check_bsp.py" "$dir/$name.bsp" > "$dir/check.txt"
    cp "$dir/$name.bsp" "$dir/$name.map" "$MAPS/"
    echo "built: $MAPS/$name.bsp"
done
echo "work directory: $WORK"
