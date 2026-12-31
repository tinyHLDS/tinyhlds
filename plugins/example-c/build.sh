#!/usr/bin/env bash
# Builds the C example plugin, hello.so, against include/tinyhlds_plugin.h.
# Usage: plugins/example-c/build.sh [OUT_DIR]   (default: target/example-c)
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
root="$(cd "$here/../.." && pwd)"
out="${1:-$root/target/example-c}"
mkdir -p "$out"
cc -shared -fPIC -O2 -I "$root/include" -o "$out/hello.so" "$here/hello.c"
echo "$out/hello.so"
