# World and objects

## Objects and handles

An object is a number. A number is used again for the next object, so keep a
handle when you keep an object for later: `hl.ref(ent)`. Every call takes a
handle too, and so do the return values of hooks and the writer methods of
messages. A call with the handle of an object that is gone is an error, and
`hl.valid(handle)` is false. A plain number cannot be checked.

`hl.find` searches by `class`, `model`, `targetname`, `owner`, `target`, `near`
with `radius`, `box`, and `after`. `hl.each` is the same as a loop.

<!-- example: search | expect: spawn points found -->
```lua
hl.timer(3, function()
  local spots = hl.find{ class = "info_player_deathmatch" }
  if #spots > 0 then
    hl.log("spawn points found: " .. #spots)
  end
end)
```

## Your own objects

`hl.create(class, spec)` makes an object. `spec` can have `keys` (as a map gives
them), `fields` (as `hl.set` writes them), `model`, `size`, `origin`, `angles`,
`velocity`, and the functions `touch`, `think`, `blocked` and `use`. The object
appears at the end of the frame. Its fields are written again after that, so
they replace the values of its class. The functions end with the object.
`hl.on_object` sets them for any object. `hl.BLOCK` from one stops what the game
would do. `hl.call_think`, `hl.call_touch` and `hl.call_use` call them now.

<!-- example: beacon | expect: the beacon thinks -->
```lua
hl.timer(3, function()
  local beacon = hl.create("info_target", {
    origin = { 0, 0, 0 },
    think = function(self)
      hl.log("the beacon thinks")
      hl.remove_entity(self)
    end,
  })
  hl.set(beacon, "nextthink", hl.global("time") + 1)
end)
```

## Map objects at map load

`hl.on_key_value` sees each setting of each map object. To change one, write
your value with `hl.set_key` and return `hl.BLOCK`. `hl.on_spawn` runs before an
object appears. `return hl.BLOCK, false` stops it.

<!-- example: title | expect: the map object was seen -->
```lua
local seen = false
hl.on_spawn(function(ent)
  if not seen and hl.get(ent, "classname") == "func_bomb_target" then
    seen = true
    hl.set_key(ent, "targetname", "site")
  end
end)
hl.timer(3, function()
  if #hl.find{ targetname = "site" } > 0 then hl.log("the map object was seen") end
end)
```

`hl.set_class(ent, name)` gives an object of yours a class name of its own, which
`hl.find` and the filters by class then see.

<!-- example: flagname | expect: found 1 flag -->
```lua
hl.on_map_start(function()
  hl.timer(1, function()
    local flag = hl.create_entity("info_target")
    hl.set_class(flag, "my_flag")
    hl.log("found " .. #hl.find{ class = "my_flag" } .. " flag")
  end)
end)
```

## Traces and places

`hl.trace(from, to, options)` is the trace of the game. The options are `hull`,
`ignore`, `monsters`, `glass` and `model`. The result has `hit`, `fraction`,
`pos`, `normal`, `hitgroup` and more. Also: `hl.point_contents`,
`hl.visible`, `hl.in_view_cone`, `hl.in_world`, `hl.drop_to_floor`,
`hl.walk_move`, `hl.distance` and `hl.velocity_by_aim`.

`hl.on_trace(filter, fn)` sees every trace, the game's and yours, and may change
its result. `hl.trace_toss`, `hl.trace_texture`, `hl.bone_position` and
`hl.attachment` ask about one object. `hl.set_collide(a, b, false)` lets two
objects pass through each other.

<!-- example: clear | expect: a clear line -->
```lua
local once = false
hl.on_trace({ kind = "line" }, function(t)
  if not once and t.fraction == 1 then
    once = true
    hl.log("a clear line")
  end
end)
hl.timer(2, function() hl.trace({ 0, 0, 0 }, { 0, 0, 1 }) end)
```

## What one player is told

`hl.on_add_to_full_pack(filter, fn)` runs for each object each time a player is
told about it. The handler changes `state` for that player only, or hides the
object with `return hl.BLOCK`. `hl.on_client_data` is the same for what a player
is told about itself, and `hl.on_create_baseline` for a map's first values. Read
and write the fields inside the handler; keep numbers, not the table. Always
give a filter: the handler runs many times in each frame.

<!-- example: ghost | send: sendents | expect: a player sees it -->
```lua
local said = false
hl.on_add_to_full_pack({ class = "func_breakable" }, function(player, ent, state)
  state.rendermode, state.renderamt = 2, 80   -- see-through, for this player
  if not said then
    said = true
    hl.log("a player sees it")
  end
end)
```

## What a player sees and hears

`hl.set_lights(pattern, player)`, `hl.crosshair`, `hl.decal`,
`hl.set_view(player, "third_person")`, `hl.attach_view`, `hl.playback_event` and
`hl.set_speak`. A player argument of the first and the third is for that player
only; without it the change is for everybody. Glow is the fields `renderfx`,
`rendercolor` and `renderamt`; everybody sees it.

<!-- example: dusk | expect: the lights are low -->
```lua
hl.timer(3, function()
  hl.set_lights("f")
  hl.log("the lights are low")
end)
```

## The command of a player

In `hl.on_cmd_start`, `hl.cmd(player)` reads the command and
`hl.set_cmd(player, field, value)` changes it before the move.

<!-- example: walk | expect: a command was read -->
```lua
local read = false
hl.on_cmd_start(function(player)
  local cmd = hl.cmd(player)
  if cmd and not read then
    read = true
    if cmd.impulse == 201 then hl.set_cmd(player, "impulse", 0) end
    hl.log("a command was read")
  end
end)
```
