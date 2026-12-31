#!/usr/bin/env bash
# Runs every check a change must pass before it is merged, and stops at the first failure.
#
# Usage: scripts/check_all.sh
set -euo pipefail
cd "$(dirname "$0")/.."
export PATH="$HOME/.cargo/bin:$PATH"

step() {
	echo "[check_all] $*" >&2
	"$@"
}

step python3 scripts/check_docs.py
step cargo fmt --all --check
step cargo clippy --workspace --all-targets -- -D warnings
step cargo test --workspace --no-fail-fast
echo "[check_all] ok" >&2
