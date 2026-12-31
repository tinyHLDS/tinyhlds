#!/usr/bin/env bash
# Gives broken packets and broken files to every reader of outside input.
#   scripts/fuzz.sh SECONDS [TARGET...]      each target runs SECONDS, three at a time
# Needs `rustup toolchain install nightly` and `cargo install cargo-fuzz`.
# It starts from fuzz/corpus (committed) and fuzz/recorded (ignored: real packets and game files).
# New inputs go to target/fuzz, so the committed corpus stays small. A finding is in
# fuzz/artifacts: make it small with `cargo +nightly fuzz tmin TARGET FILE`, and write a test.
# SANITIZER=address looks for bad memory use too, and is about four times slower.
set -euo pipefail
cd "$(dirname "$0")/.."
seconds=${1:?usage: scripts/fuzz.sh SECONDS [TARGET...]}
shift
work=target/fuzz
mkdir -p "$work/bin" "$work/logs"
CARGO_BUILD_JOBS=${CARGO_BUILD_JOBS:-3} cargo +nightly fuzz build --sanitizer "${SANITIZER:-none}"
targets=("$@")
((${#targets[@]})) || mapfile -t targets < <(cargo +nightly fuzz list)
# A copy, so that a build during the run changes nothing.
build=$(cargo metadata --no-deps --format-version 1 --manifest-path fuzz/Cargo.toml |
  python3 -c 'import json, sys; print(json.load(sys.stdin)["target_directory"])')
host=$(rustc +nightly -vV | sed -n 's/^host: //p')
for target in "${targets[@]}"; do
  cp -f "$build/$host/release/$target" "$work/bin/"
done

run() {
  local target=$1 log=$work/logs/$1.log folders=("$work/$1") folder tmp status=0
  mkdir -p "${folders[0]}" "fuzz/artifacts/$target"
  for folder in "fuzz/corpus/$target" "fuzz/recorded/$target"; do
    [ ! -d "$folder" ] || folders+=("$folder")
  done
  # The folders that a target writes into belong in memory.
  tmp=$(mktemp -d -p "$([ -w /dev/shm ] && echo /dev/shm || echo "$work")")
  TMPDIR=$tmp ASAN_OPTIONS=detect_leaks=0 "$work/bin/$target" "${folders[@]}" \
    -artifact_prefix="fuzz/artifacts/$target/" -rss_limit_mb=1024 -timeout=20 -max_len=131072 \
    -max_total_time="$seconds" -print_final_stats=1 >"$log" 2>&1 || status=$?
  rm -rf "$tmp"
  if ((status == 0)); then
    echo "ok       $target: $(grep -oP 'number_of_executed_units: *\K.*' "$log") inputs"
  else
    echo "FINDING  $target: $(grep -m1 -A1 -E 'panicked at|ERROR: ' "$log" | tail -1), see $log"
  fi
  return "$status"
}
export -f run
export seconds work
# xargs ends with 123 when a target has a finding.
printf '%s\n' "${targets[@]}" | xargs -P 3 -I{} bash -c 'run "$1" || exit 1' _ {}
