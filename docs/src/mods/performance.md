# Errors and speed

## Errors

A mistake in a script does not stop the server. The log names the script, the
line and the mistake, and the next call of the script runs as usual.

<!-- example: oops | error: attempt to index -->
```lua
local broken = true
hl.on_post_player_spawn(function(player)
  if broken then
    broken = false
    local t
    t.x = 1   -- a mistake: t is nil
  end
end)
```

A call that cannot work raises a Lua error at once. Use `pcall` to go on:

<!-- example: careful | expect: could not read -->
```lua
hl.on_post_player_spawn(function(player)
  local ok, problem = pcall(hl.get, 999, "health")
  if not ok then hl.log("could not read: " .. problem) end
end)
```

A script gets the base, `table`, `string`, `math` and `bit` libraries. It has no
`io`, `os`, `require` or `load`: it cannot touch your files or your machine.

## Speed

A server tick is short, so each call into a script has 5 ms. A call that takes
longer is stopped, the script is paused, and the log names it. There is no
console command to resume it: fix the script and restart the server.

- Events such as `on_player_pre_think` and `on_start_frame` run many times a
  second. Do little in them; a timer of one second is often enough.
- Look a data name up once with `hl.field` and keep the number.
- Do not loop over all entities of the map in a frequent event.
- A server with no script pays nothing. With any script loaded the server copies
  the game's data for reading, about 40 microseconds a copy with 32 players.

<!-- example: fast | expect: low health -->
```lua
local health = hl.field("health")
hl.timer(1, function()
  for player = 1, hl.max_clients() do
    if hl.classname(player) == "player" and hl.get(player, health) < 100 then
      hl.log("low health: player " .. player)
    end
  end
end, true)
```
