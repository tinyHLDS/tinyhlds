# Actions and data

An action makes something happen: give a weapon, respawn a player, end the
round, show a text. Use one inside an event or a timer. The
[API reference](../lua/index.md) lists them all.

<!-- example: bonus | expect: gave a bonus -->
```lua
hl.on_post_give_default_items(function(player)
  hl.give_money(player, 500)
  hl.give_item(player, "weapon_hegrenade")
  hl.log("gave a bonus to player " .. player)
end)
```

`give_default_items` is the moment when the game hands a living player the
starting weapons.

Many actions happen a moment later, when the game is ready for them (at the
latest in the same server tick). If the game then refuses one, for example
because the player has died, the log says so.

## Timers

`hl.timer(seconds, fn)` calls `fn` once, later. With a third argument `true` it
calls it again and again, until `hl.cancel_timer`.

<!-- example: announce | expect: announced 2 -->
```lua
local times = 0
local timer
timer = hl.timer(2, function()
  times = times + 1
  hl.chat_all("Have fun!")
  hl.log("announced " .. times)
  if times == 2 then hl.cancel_timer(timer) end
end, true)
```

## Server settings

A script can act when a setting of the server changes.

<!-- example: setting | console: mp_startmoney 1000 | expect: start money is now 1000 -->
```lua
hl.add_cvar_listener("mp_startmoney", function(name, old, new)
  hl.log("start money is now " .. new)
end)
```

## Data by name

`hl.get(number, name)` reads something about a player, a weapon or any other
thing in the map, and `hl.set(number, name, value)` writes it. The names are in
the reference; those marked `ro` cannot be written.

<!-- example: stats | expect: frags and -->
```lua
hl.on_post_player_killed(function(victim, killer)
  if hl.classname(killer) ~= "player" then return end
  local frags = hl.get(killer, "frags")
  local money = hl.get(killer, "money")
  hl.log("player " .. killer .. " has " .. frags .. " frags and $" .. money)
end)
```

A weapon is a number too. This fills the gun a player holds, after the round
starts:

<!-- example: clip | expect: filled the gun -->
```lua
hl.on_post_player_spawn(function(player)
  hl.timer(1, function()
    if hl.classname(player) ~= "player" then return end
    local gun = hl.get(player, "active_item")   -- nil when there is none
    if gun and hl.get(gun, "clip") >= 0 then
      hl.set(gun, "clip", 30)
      hl.log("filled the gun of player " .. player)
    end
  end)
end)
```

The game rules have their own two calls:

<!-- example: rules | expect: rounds won by CT -->
```lua
hl.on_post_on_round_freeze_end(function()
  hl.log("rounds won by CT: " .. hl.rules_get("ct_wins"))
end)
```

A vector, such as `velocity` or `origin`, reads and writes as three numbers. A
value that names a thing is its number, or `nil` for none.

The values of players, weapons and rules are copied at the start of each frame
and after the queued actions. So a read can be one tick old, and a player or a
weapon made this instant cannot be read before the next copy. What an event
hands you as an argument is always fresh, and a read after your own write gives
the new value.

A write to an entity works at once. A write to a player, a weapon or the rules is taken with
the queued actions and wins over a change the game made in between; if the player or weapon is
gone by then, nothing happens. A write with a wrong name, type or range is an error and changes
nothing.
