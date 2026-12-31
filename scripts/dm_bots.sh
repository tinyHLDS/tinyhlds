#!/usr/bin/env bash
# 32 bots play deathmatch from addons/th on de_dust2, and what came of it is printed:
# script errors, crashes, kills and respawns per minute, the longest time a bot stayed
# dead, the entity count and the server's frame time.
#
# Usage: scripts/dm_bots.sh [SECONDS of game time, 600] [game folder]
# The game folder is cstrike with de_dust2 and the bots' files; else that of
# TINYHLDS_DE_DUST2. TINYHLDS_BIN runs that server in place of a release build.
# DM_MODE picks what runs: teams (the default), ffa (deathmatch free-for-all, on a server
# that punishes team kills and balances teams) or baseline (no deathmatch plugin, but the
# game's own settings for respawning, to compare the frame time with).
set -euo pipefail

secs=${1:-600}
case "$secs" in ''|*[!0-9]*) echo "dm_bots.sh: SECONDS must be a whole number" >&2; exit 2 ;; esac
mode=${DM_MODE:-teams}
case "$mode" in teams|ffa|baseline) ;; *) echo "dm_bots.sh: DM_MODE is teams, ffa or baseline" >&2; exit 2 ;; esac
game=${2:-}
if [ -z "$game" ] && [ -n "${TINYHLDS_DE_DUST2:-}" ]; then
	game=$(dirname "$(dirname "$TINYHLDS_DE_DUST2")")
fi
[ -f "$game/maps/de_dust2.bsp" ] || { echo "dm_bots.sh: no game folder with de_dust2" >&2; exit 2; }
game=$(cd "$game" && pwd)
repo=$(cd "$(dirname "$0")/.." && pwd)

bin=${TINYHLDS_BIN:-}
if [ -z "$bin" ]; then
	cargo=$(command -v cargo || echo "$HOME/.cargo/bin/cargo")
	(cd "$repo" && "$cargo" build --release -q -p tinyhlds)
	bin=${CARGO_TARGET_DIR:-$repo/target}/release/tinyhlds
fi

# A game folder of its own: links to the real one, with a fresh addons/th.
run=$(mktemp -d)
trap 'rm -rf "$run"' EXIT
mkdir "$run/cstrike"
for f in "$(dirname "$game")"/*; do
	[ "$(basename "$f")" = "$(basename "$game")" ] || ln -s "$f" "$run/"
done
for f in "$game"/*; do
	case "$(basename "$f")" in addons|logs|qconsole.log) ;; *) ln -s "$f" "$run/cstrike/" ;; esac
done
th=$run/cstrike/addons/th
mkdir -p "$th"
cp -r "$repo"/plugins/th/. "$th/"
mkdir -p "$th/configs/plugins" "$th/scripting/zz_dmreport"
echo 'enabled = true' >"$th/configs/plugins/deathmatch.toml"
balance=0
[ "$mode" != ffa ] || balance=1
cat >"$th/configs/cvars.toml" <<EOF
mp_timelimit = 0
mp_limitteams = $balance
mp_autoteambalance = $balance
mp_tkpunish = $balance
mp_autokick = $balance
bot_join_after_player = 0
bot_auto_vacate = 0
bot_quota_mode = "normal"
bot_quota = 32
EOF
if [ "$mode" != baseline ]; then
	if [ "$mode" = ffa ]; then
		perl -0pi -e 's/(\n\[ffa\]\n.*?\nenabled = )false/${1}true/s' "$th/configs/plugins/deathmatch/settings.toml"
	fi
else
	rm -r "$th/scripting/deathmatch"
	cat >>"$th/configs/cvars.toml" <<EOF
mp_forcerespawn = 1.5
mp_round_infinite = 1
mp_freezetime = 0
mp_buytime = 0
mp_respawn_immunitytime = 2
mp_respawn_immunity_force_unset = 2
mp_free_armor = 2
mp_item_staytime = 10
mp_nadedrops = 0
mp_kill_filled_spawn = 0
mp_refill_bpammo_weapons = 3
mp_give_player_c4 = 0
mp_t_default_weapons_primary = "ak47"
mp_ct_default_weapons_primary = "m4a1"
mp_t_default_grenades = "hegrenade"
mp_ct_default_grenades = "hegrenade"
bot_deathmatch = 1
EOF
fi

cat >"$th/scripting/zz_dmreport/zz_dmreport.lua" <<EOF
hl.plugin{ name = "Deathmatch report", version = "1.0", author = "th" }
local LENGTH = $secs
EOF
cat >>"$th/scripting/zz_dmreport/zz_dmreport.lua" <<'EOF'
local start, minute, done
local kills, respawns, longest, most, overlapping = 0, 0, 0, 0, 0
local total = { kills = 0, respawns = 0 }
local died = {} -- player -> when
-- What a game of teams would do about kills inside a team: none of it may happen in
-- free-for-all.
local team_kills, penalised, punished, left, changed = 0, 0, 0, 0, 0
local score, team, born = {}, {}, {} -- player -> frags, team, when it appeared

hl.on_client_disconnect(function(player)
  if start and not done then left = left + 1 end
  score[player], team[player] = nil, nil
end)
hl.on_post_player_killed(function(victim, killer)
  if start and not done then
    if killer == victim and born[victim] and hl.time() - born[victim] < 0.1 then
      punished = punished + 1
    end
    if killer ~= victim and killer >= 1 and killer <= hl.max_clients()
      and hl.get(killer, "player_team") == hl.get(victim, "player_team") then
      team_kills = team_kills + 1
      if hl.get(killer, "frags") < (score[killer] or 0) then penalised = penalised + 1 end
    end
    for p = 1, hl.max_clients() do
      if hl.userid(p) then score[p] = hl.get(p, "frags") end
    end
    kills = kills + 1
    died[victim] = hl.time()
  end
end)
hl.on_post_player_spawn(function(player)
  local info = hl.player_info(player)
  local now = info and info.team
  born[player] = hl.time()
  if start and not done and team[player] and now and team[player] ~= now then
    changed = changed + 1
  end
  team[player] = now or team[player]
  local since = died[player]
  info = since and info
  if not info or not info.alive then return end
  died[player] = nil
  respawns = respawns + 1
  longest = math.max(longest, hl.time() - since)
end)

-- Pairs of living players inside one another.
local function overlaps()
  local alive, n = hl.players{ alive = true }, 0
  for i, p in ipairs(alive) do
    local x, y, z = hl.get(p, "origin")
    for j = i + 1, #alive do
      local a, b, c = hl.get(alive[j], "origin")
      if math.abs(a - x) < 30 and math.abs(b - y) < 30 and math.abs(c - z) < 60 then n = n + 1 end
    end
  end
  return n, #alive
end

local function line()
  local used = hl.entity_count()
  local inside, alive = overlaps()
  most = math.max(most, used)
  overlapping = math.max(overlapping, inside)
  total.kills, total.respawns = total.kills + kills, total.respawns + respawns
  hl.log(string.format("DM minute %d: players=%d alive=%d kills=%d respawns=%d entities=%d "
    .. "weaponboxes=%d grenades=%d overlapping=%d", minute, #hl.players(), alive, kills, respawns,
    used, #hl.find{ class = "weaponbox" }, #hl.find{ class = "grenade" }, inside))
  kills, respawns = 0, 0
end

hl.timer(1, function()
  if done then return end
  if not start then
    -- The count begins when the bots are all in.
    if #hl.players() >= 32 or hl.time() > 60 then start, minute = hl.time(), 1 end
    return
  end
  local passed = hl.time() - start
  if passed >= minute * 60 or passed >= LENGTH then
    line()
    minute = minute + 1
  end
  if passed >= LENGTH then
    done = true
    for _, since in pairs(died) do longest = math.max(longest, hl.time() - since) end
    hl.log(string.format("DM total: game_seconds=%.0f kills=%d respawns=%d kills_per_minute=%.1f "
      .. "respawns_per_minute=%.1f longest_dead_seconds=%.1f most_entities=%d most_overlapping=%d",
      passed, total.kills, total.respawns, total.kills * 60 / passed,
      total.respawns * 60 / passed, longest, most, overlapping))
    hl.log(string.format("DM teams: team_kills=%d penalised=%d punished=%d left=%d "
      .. "team_changes=%d", team_kills, penalised, punished, left, changed))
    hl.server_command("quit")
  end
end, true)
EOF

log=$run/server.log
status=0
# A port of its own: -port 0 is the game's 27015, which another server may hold.
timeout $((secs + 180)) "$bin" --game "$run/cstrike" +ip 127.0.0.1 -port $((28000 + RANDOM % 4000)) --stats \
	+maxplayers 32 +map de_dust2 \
	</dev/null >"$log" 2>&1 || status=$?

errors=$(grep -cE 'tinyhlds: script .* error|over budget: .*paused|paused after [0-9]+ frames' "$log" || true)
panics=$(grep -c "panicked at" "$log" || true)
crashed=no
[ "$status" = 0 ] && [ "$panics" = 0 ] || crashed="yes (exit $status)"

grep -o 'DM .*' "$log" || true
echo "script errors: $errors"
grep -E 'tinyhlds: script .* error|paused after|panicked at' "$log" | head -20 || true
echo "over-budget warnings: $(grep -c 'over budget' "$log" || true)"
grep -o 'plugin .* over budget: [0-9]* us in a frame, budget [0-9]* us' "$log" |
	awk '{ n[$2]++; if ($5 + 0 > max[$2]) max[$2] = $5 } END { for (p in n) print "  " p ": " n[p] ", worst " max[p] " us" }' || true
echo "crashes: $crashed"
stats=$(grep "stats at exit" "$log" | tail -1 || true)
field() { echo "$stats" | tr ' ' '\n' | grep "^$1=" | cut -d= -f2; }
if [ -n "$stats" ]; then
	echo "frames: $(field ticks), frame time us: mean $(field tick_mean_us), p99 $(field tick_p99_us), worst $(field tick_max_us)"
fi

# A run that did not reach its end fails.
if ! grep -q 'DM total:' "$log" || [ "$crashed" != no ] || [ "$errors" != 0 ]; then
	tail -20 "$log"
	exit 1
fi
