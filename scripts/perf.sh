#!/usr/bin/env bash
# Load run: starts the release tinyhlds with --stats on a free port of this computer, drives N
# clients with `probe swarm` for SECONDS and prints one summary row.
#
# Usage: scripts/perf.sh N SECONDS [tinyhlds options...]
#   e.g. scripts/perf.sh 32 60 --send-workers 1
#
# Env:
#   TINYHLDS_PERF_GAME   the cstrike folder with the game files (needed)
#   TINYHLDS_PERF_MAP    map (default de_dust2)
#   TINYHLDS_PERF_OUT    folder for logs (default target/perf/<stamp>)
#   TINYHLDS_PERF_SERVER server binary (default target/release/tinyhlds), to compare two builds
#   TINYHLDS_PERF_FEATURES extra cargo features of the build
#   TINYHLDS_PERF_SWARM_ARGS extra arguments for `probe swarm`, split on spaces, e.g.
#                        "--fire" so every client fires (probe swarm --help: tools/probe/src/main.rs)
#
# Output: a header line and one tab-separated row:
#   clients, cpu_pct (of one core, over the swarm window), cpu_us_per_frame,
#   peak_rss_mb, tick p99 and net, sim, snapshot, send p99 (microseconds), limiter
#   (the phase with the largest p99).
#
# CPU comes from /proc/PID/stat (utime+stime). RSS is VmRSS, sampled once a second.
# Tinyhlds frames: the server's tick count from its exit line, scaled to the swarm window
# (the ticker runs at a fixed rate). The server runs for SECONDS+2 and stops itself,
# so its exit line is printed; the trap stops it if the script stops early.
set -euo pipefail
cd "$(dirname "$0")/.."
ROOT=$(pwd)
export PATH="$HOME/.cargo/bin:$PATH"

n=${1:?usage: scripts/perf.sh N SECONDS}
secs=${2:?usage: scripts/perf.sh N SECONDS}
# Options after SECONDS go to the server as given.
server_opts=("${@:3}")
case "$n$secs" in *[!0-9]*) echo "perf.sh: N and SECONDS must be whole numbers" >&2; exit 2 ;; esac
if [ "$n" -lt 1 ] || [ "$n" -gt 253 ]; then
	echo "perf.sh: N must be 1 to 253" >&2
	exit 2
fi
game=${TINYHLDS_PERF_GAME:?set it to the cstrike folder with the game files}
map=${TINYHLDS_PERF_MAP:-de_dust2}
lst="$game/delta.lst"
if [ ! -f "$lst" ]; then
	echo "perf.sh: no delta.lst in $game" >&2
	exit 2
fi

features=${TINYHLDS_PERF_FEATURES:-}
cargo build --release -q ${features:+--features "$features"} -p tinyhlds -p probe
server_bin=${TINYHLDS_PERF_SERVER:-$ROOT/target/release/tinyhlds}
probe_bin="$ROOT/target/release/probe"
run=${TINYHLDS_PERF_OUT:-$ROOT/target/perf/$(date +%Y%m%d-%H%M%S)-n$n-s$secs}
mkdir -p "$run"
clk=$(getconf CLK_TCK)

server_pid=""
sampler_pid=""
cleanup() {
	# Explicit ifs: a trailing `[ ] && ...` would make the EXIT status 1.
	if [ -n "$sampler_pid" ]; then
		kill "$sampler_pid" 2>/dev/null || true
		wait "$sampler_pid" 2>/dev/null || true
	fi
	if [ -n "$server_pid" ]; then
		kill "$server_pid" 2>/dev/null || true
		wait "$server_pid" 2>/dev/null || true
	fi
	return 0
}
trap cleanup EXIT
trap 'exit 130' INT TERM

now_ns() { date +%s%N; }

# "state cputicks" for a pid, or fails once the process is gone. A zombie keeps its
# final utime and stime until it is reaped, so the server's last CPU reading is taken
# after it exits.
cpu_now() {
	local line
	line=$(cat "/proc/$1/stat" 2>/dev/null) || return 1
	line=${line##*) }
	# shellcheck disable=SC2086
	set -- $line
	echo "$1 $((${12} + ${13}))"
}

rss_kb() {
	awk '/^VmRSS:/ { print $2 }' "/proc/$1/status" 2>/dev/null
}

# Extracts one key from the server's exit line.
field() {
	echo "$exit_line" | tr ' ' '\n' | grep "^$1=" | cut -d= -f2
}

port=$(python3 -c 'import socket; s = socket.socket(socket.AF_INET, socket.SOCK_DGRAM); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1])')
t_launch=$(now_ns)
# Options after SECONDS override these. Loopback only: without +ip the server listens on
# every address, and a test server must not.
"$server_bin" --game "$game" +ip 127.0.0.1 -port "$port" --stats --run-for "$((secs + 2))" \
	+maxplayers 32 +sv_maxupdaterate 100 "${server_opts[@]}" +map "$map" >"$run/server.log" 2>&1 &
server_pid=$!

for _ in $(seq 1 300); do
	grep -q "listening for queries" "$run/server.log" 2>/dev/null && break
	if ! kill -0 "$server_pid" 2>/dev/null; then
		echo "perf.sh: server exited before listening, see $run/server.log" >&2
		exit 1
	fi
	sleep 0.1
done

# Once a second: CPU ticks and RSS, until the server exits (or the sampler is stopped).
printf 't_ms\tcpu_ticks\trss_kb\n' >"$run/samples.tsv"
(
	while state_cpu=$(cpu_now "$server_pid"); do
		case "$state_cpu" in Z*) break ;; esac
		rss=$(rss_kb "$server_pid")
		printf '%s\t%s\t%s\n' "$(($(now_ns) / 1000000))" "${state_cpu#* }" "${rss:-0}" >>"$run/samples.tsv"
		sleep 1
	done
) &
sampler_pid=$!

cpu_a=$(cpu_now "$server_pid" | cut -d' ' -f2)
t_a=$(now_ns)
set +e
read -r -a swarm_args <<<"${TINYHLDS_PERF_SWARM_ARGS:-}"
"$probe_bin" swarm "$n" --server "127.0.0.1:$port" --seconds "$secs" \
	--delta-lst "$lst" "${swarm_args[@]}" >"$run/swarm.txt" 2>&1
swarm_rc=$?
set -e
t_b=$(now_ns)
cpu_b=$(cpu_now "$server_pid" | cut -d' ' -f2)

server_rc=0
# The server stops itself at --run-for. Bash reaps finished children on its own, so
# its CPU is read only while it runs: cpu_b is the window end, before this wait.
wait "$server_pid" || server_rc=$?
t_z=$(now_ns)
server_pid=""
wait "$sampler_pid" 2>/dev/null || true
sampler_pid=""

exit_line=$(grep "stats at exit" "$run/server.log" | tail -1 || true)
if [ -z "$exit_line" ]; then
	echo "perf.sh: no exit stats in $run/server.log" >&2
	exit 1
fi
ticks=$(field ticks)

peak_kb=$(awk -F'\t' 'NR > 1 && $3 + 0 > m { m = $3 + 0 } END { print m + 0 }' "$run/samples.tsv")
awk -v a="$cpu_a" -v b="$cpu_b" -v ta="$t_a" -v tb="$t_b" -v tz="$t_z" \
	-v tl="$t_launch" -v clk="$clk" -v ticks="$ticks" -v n="$n" -v peak="$peak_kb" \
	-v tick99="$(field tick_p99_us)" -v net99="$(field net_p99_us)" \
	-v sim99="$(field sim_p99_us)" -v snap99="$(field snapshot_p99_us)" \
	-v send99="$(field send_p99_us)" '
BEGIN {
	win = (tb - ta) / 1e9
	life = (tz - tl) / 1e9
	cpu_us = (b - a) * 1e6 / clk
	frames = ticks * win / life
	printf "clients\tcpu_pct_one_core\tcpu_us_per_frame\tpeak_rss_mb\ttick_p99_us\tnet_p99_us\tsim_p99_us\tsnapshot_p99_us\tsend_p99_us\tlimiter\n"
	best = "net"; bestv = net99 + 0
	if (sim99 + 0 > bestv) { best = "sim"; bestv = sim99 + 0 }
	if (snap99 + 0 > bestv) { best = "snapshot"; bestv = snap99 + 0 }
	if (send99 + 0 > bestv) { best = "send"; bestv = send99 + 0 }
	printf "%d\t%.1f\t%.1f\t%.1f\t%s\t%s\t%s\t%s\t%s\t%s\n", n, (b - a) / clk / win * 100, \
		(frames > 0 ? cpu_us / frames : 0), peak / 1024, tick99, net99, sim99, snap99, send99, best
}'

if [ "$swarm_rc" -ne 0 ]; then
	echo "perf.sh: swarm failed (exit $swarm_rc), see $run/swarm.txt" >&2
	cat "$run/swarm.txt" >&2
	exit 1
fi
if [ "$server_rc" -ne 0 ]; then
	echo "perf.sh: server exited $server_rc, see $run/server.log" >&2
	exit 1
fi
