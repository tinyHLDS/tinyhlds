# Messages and the game log

`hl.on_message(name, options, handler)` hears a message before the server sends it
to players, from the game, the engine or a script. The handler reads the values
(`msg:args()`, `msg:get(i)`), changes one (`msg:set(i, value)`) or stops the
message (`msg:stop()`). The values have the types the game writes: `msg:type(i)`
says byte, char, short, long, coord, angle, string or entity, and `bytes` for a
message the server cannot read. A send to everybody is one call. The options pick
the calls: `player`, `alive`, `dead`, `bots = false`, `once`,
`where = { [2] = value or function }`, `block = true` to stop without a handler,
and `after = true` to hear it once sent, when nothing can change it.

`hl.on_log` does the same for a line of the game log. `line.args` holds its parts,
those in quotes and those between them, and `line.players` the players it names.
Both return a handle with `stop()` and `start()`.

`hl.block_message(name, "once")` or `"always"` stops a message until you pass nil.
`hl.kill(player, { silent = true })` kills without a line in the players' kill
list. `hl.send_message` takes the bytes or the list of values, and an error says
what has the wrong size or type. Inside a listener, a send reaches no listener
unless you pass `{ listen = true }`. With `{ listen = false }` it also passes
`hl.block_message`. To send only near a place, pass
`{ reach = "pvs", origin = { x, y, z } }` (or `"pas"`, `"broadcast"`,
`"unreliable"`).

<!-- example: messages | expect: saw a kill by ;the log says killed -->
```lua
hl.on_message("DeathMsg", { once = true }, function(msg)
  local killer, victim = msg:get(1), msg:get(2)
  hl.log("saw a kill by " .. killer .. " of " .. victim)
end)

hl.on_log({ where = { [2] = "killed" }, once = true }, function(line)
  hl.log("the log says " .. line.args[2] .. ": " .. line.players[1].name)
end)
```
