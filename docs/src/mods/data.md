# Keeping and fetching data

These calls work for plugins in `addons/th/scripting`. The server never waits for a disk
or a database while a map runs.

## Values kept across restarts

`hl.store(name)` holds named values: text, numbers, booleans and tables. Open it at the
top of the script. `set` returns at once, `get` sees the new value at once, and the value
is on disk within about a second. A kill of the server loses at most that last second.

<!-- addon-example: visits | expect: maps played: 1 -->
```lua
local seen = hl.store("visits")
hl.on_map_start(function()
  local maps = (seen:get("maps") or 0) + 1
  seen:set("maps", maps)
  hl.log("maps played: " .. maps)
end)
```

`get(key)` gives the value and the time it was last set. `set(key, nil)` and `remove(key)`
take it away, `touch(key)` makes it new, `prune(age)` removes what was not set for `age`
seconds, and `keys(start)` lists the keys that begin with `start`. A value set with
`set(key, value, true)` is never pruned. Plugins that open the same name share the values.

## Files and JSON

`hl.file` reads and writes inside `addons/th/data/<plugin>`. A path with `..`, an absolute
path and a link that leads out are refused. `scripting:` and `configs:` before a path read
the plugin's own folder and the configs.

At map load a call gives its result at once. While the game runs, give a function as the
last argument: it is called later with the result, or with `nil` and the error. Handles
from `hl.file.open` are for map load only. A file opened with `"w"` takes its name when it
is closed. When a write to it failed, the old file stays.

<!-- addon-example: notes | console: remember | expect: maps: 0;noted -->
```lua
local state = { maps = hl.json.array(), last = hl.json.null }
assert(hl.file.write("state.json", hl.json.encode(state)))
local back = hl.json.decode(hl.file.read("state.json"))
hl.log("maps: " .. #back.maps)
hl.command{ name = "remember", places = { "server" }, run = function()
  hl.file.append("notes.txt", "remember\n", function(ok, err)
    hl.log(ok and "noted" or err)
  end)
end }
```

`hl.json.decode` gives Lua tables. A JSON `null` is `hl.json.null`, and `hl.json.array()`
makes a table that is written as a list even when it is empty.

## Databases

Name the databases in `configs/databases.toml`. A SQLite file is in `addons/th/data`; a
MySQL server is spoken to without TLS, so keep it on the same computer or a trusted
network.

<!-- addon-file: configs/databases.toml -->
```toml
[stats]
type = "sqlite"
file = "stats.db"

[admins]
type = "sqlite"
file = "admins.db"
```

`db:query(sql, values, done)` returns at once; `done(result, err)` is called on a later
frame. Put `?` in the query and the values in the list. Never join text of a player into
the query. `result.rows` holds the rows, by column name and by number; a NULL field is
absent. `result.affected` and `result.insert_id` tell what a write did.
`db:transaction({ "sql", { "sql", values } }, done)` does all queries or none.
`db:escape(text)` is for the rare text that cannot be a value. Queries of one database run
in the order they were made, also over a map change.

<!-- addon-example: kills | console: count | expect: o'Hara has 1 -->
```lua
local db = hl.database("stats")
db:query("create table if not exists kills (name text primary key, n integer)")
hl.command{ name = "count", places = { "server" }, run = function()
  db:query("insert into kills values (?, 1) on conflict(name) do update set n = n + 1",
    { "o'Hara" })
  db:query("select name, n from kills", function(result, err)
    if not result then return hl.log(err) end
    for _, row in ipairs(result.rows) do hl.log(row.name .. " has " .. row.n) end
  end)
end }
```

## Admins from a database

This is a whole plugin. It reads a table of admins at every map start and on the command
`reload_admins`. The entries of `admins.toml` still count. When a query fails, the last
list stays. A row has one of `steam_id`, `ip` and `player_name`, a `password` as in
`admins.toml` or NULL, and `can` with rights between commas.

<!-- addon-example: db_admins | console: reload_admins | expect: admins from the database: 0 -->
```lua
local db = hl.database("admins")
db:query([[create table if not exists admins (
  steam_id text, ip text, player_name text, password text, can text)]])

local function load()
  db:query("select steam_id, ip, player_name, password, can from admins", function(result, err)
    if not result then return hl.log("admins: " .. err) end
    local list = {}
    for _, row in ipairs(result.rows) do
      local can = {}
      for right in (row.can or ""):gmatch("[^,%s]+") do can[#can + 1] = right end
      list[#list + 1] = { steam_id = row.steam_id, ip = row.ip, player_name = row.player_name,
        password = row.password, can = can }
    end
    hl.set_admin_source(list, { with_file = true })
    hl.log("admins from the database: " .. #list)
  end)
end

hl.on_map_start(load)
hl.command{ name = "reload_admins", right = "cvar", run = load }
```

## Statistics and ranks

`hl.stats()` counts shots, hits, damage, kills, deaths, headshots, team kills, plants,
explosions and defusals. Nothing is counted unless a plugin calls it while it loads.
All plugins share the numbers.

<!-- example: ranks | expect: counted a hit -->
```lua
local stats = hl.stats{ key = "steamid" }

stats.on("damage", function(attacker, victim, damage, weapon, hitplace, team_attack)
  hl.log("counted a hit of " .. damage .. " on player " .. victim)
end)

stats.on("death", function(killer, victim, weapon, hitplace, team_kill)
  if killer ~= victim and hitplace == 1 then
    local round = stats.get(killer, "round")
    hl.chat(0, "Headshot! " .. round.headshots .. " this round.")
  end
end)

-- The best three, at each new round.
hl.on_post_restart_round(function()
  for _, r in ipairs(stats.top(3)) do
    hl.chat(0, r.place .. ". " .. r.name .. ": " .. r.stats.kills .. " kills")
  end
end)
```

- `stats.get(player, scope, weapon)` gives the numbers of a life, a `round` (the default),
  a `map` or the saved `rank`. `body` in them counts hits by body part.
- `stats.victim(player, victim)` and `stats.attacker(player, attacker)` give what two
  players did to each other since the spawn; 0 is all of them.
- A shot is a bullet weapon or shotgun that fires, or a swing of the knife. All pellets
  of one shot that reach a player are one hit. Damage is the health a player really
  lost. Damage to oneself, by the world or by the bomb is no hit, and a death by the
  bomb is not counted.
- Only a thrown HE grenade counts as `grenade`. Damage from another thing that a
  plugin or the map made counts for the attacker, but for no weapon.
- Events: `damage`, `death`, `grenade`, `planting`, `planted`, `exploded`, `defusing`
  and `defused`. The `kill` command gives a `death` with no `damage`.
- `stats.custom_weapon(name)` gives a number for a weapon of your own.
  `stats.weapon_shot` and `stats.weapon_damage` count for it what the server does not
  see itself.
- `stats.map_objectives()` says whether the map has a bomb site, hostages, a VIP or an
  escape zone.

Ranks are saved in `addons/th/data/.stats` and written by a thread of their own, so they
are kept over a restart, and over a crash a second later. Only a plugin in `addons/th`
has them. The options are `key` (`steamid`, `name` or `ip`; a player without a valid id
goes by name), `bots` (counted and ranked when true), `max_entries` (3500),
`keep_days` (0: for ever) and `formula`, a function that gets a record's numbers and
gives its score. The default is kills minus deaths minus team kills.
The ranking is kept in memory. The formula runs over every saved record once, as the
plugin loads, and after that only over a record that changed.
