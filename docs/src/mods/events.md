# Events

An event is a step of the game that your script can watch or change. Each has
two forms:

- `hl.on_NAME(fn)` runs **before** the game does the step. You can change it or
  stop it.
- `hl.on_post_NAME(fn)` runs **after** it. You can only watch.

Set your events up at the top level of the file, not inside another event.

## Change a value

`hl.set_arg(name, value)` changes what the game is about to do. The names are
in the [API reference](../lua/index.md). This halves all damage:

<!-- example: half | expect: damage halved -->
```lua
hl.on_take_damage(function(victim, inflictor, attacker, damage, bits)
  hl.set_arg("damage", damage / 2)
  hl.log("damage halved for player " .. victim)
end)
```

## Stop a step

Return `hl.BLOCK` and the game skips the step. A step that answers something
(the reference shows it after `->`) needs your answer as a second value. This
removes fall damage ([all kinds](../lua/constants.md#hldmg)):

<!-- example: nofall | expect: no fall damage -->
```lua
hl.on_take_damage(function(victim, inflictor, attacker, damage, bits)
  if bit.band(bits, hl.DMG.FALL) ~= 0 then
    hl.log("no fall damage for player " .. victim)
    return hl.BLOCK, false
  end
end)
```

## Replace the answer

Return `hl.OVERRIDE` and a value: the step still runs, but the game uses your
answer. The number 9 means that a dead player drops no gun.

<!-- example: nodrop | expect: no gun dropped -->
```lua
hl.on_dead_player_weapons(function(player)
  hl.log("no gun dropped by player " .. player)
  return hl.OVERRIDE, 9
end)
```

## One class of object

`hl.on_class(class, event, fn)` runs `fn` only when the event happens to an
object of that class, and `hl.on_player_event(event, fn)` does the same for
every player, bots too. Other classes never reach your script. The handler takes
the arguments of the event's `hl.on_NAME` and can change, stop and replace in the
same way. With `{ post = true }` before `fn` it runs after the step. The answer
is a handle: `handle:stop()` and `handle:start()`.

<!-- example: byclass | expect: a player was hurt -->
```lua
local handle
handle = hl.on_class("player", "take_damage", function(victim)
  hl.log("a player was hurt: " .. victim)
  handle:stop()
end)
```

The events:

- objects: `spawn`, `use`, `touch`, `think`, `blocked`, `key_value`,
  `take_damage`, `trace_attack`, `killed`
- players: `precache`, `take_health`, `add_points`, `add_points_to_team`, `respawn`, `jump`,
  `duck`, `pre_think`, `post_think`, `impulse_commands`, `update_client_data`,
  `add_player_item`, `remove_player_item`, `give_ammo`, `reset_max_speed`, `blind`
- weapons and items (the class is the weapon's, such as `weapon_ak47`):
  `add_to_player`, `add_duplicate`, `attach_to_player`, `deploy`, `holster`,
  `drop`, `can_deploy`, `can_holster`, `can_drop`, `max_speed`, `pre_frame`,
  `post_frame`, `primary_attack`, `secondary_attack`, `reload`, `idle`, `retire`,
  `play_empty_sound`, `reset_empty_sound`, `send_anim`, `extract_ammo`,
  `extract_clip_ammo`, `default_deploy`, `default_reload`,
  `default_shotgun_reload`, `kick_back`
- any object the step is about: `restart` (a map entity put back for a new round),
  `blood_color`, `trace_bleed`, `object_caps`, `get_next_target`, `get_delay`,
  `on_controls`, `body_target`, `is_in_world`; and `item_update_client_data` of an item.
  `respawn` is also the respawn of an item, a weapon or ammo that was taken.
- ammo, slot and use of a weapon or item: `primary_ammo_index`,
  `secondary_ammo_index`, `item_slot`, `add_weapon`, `is_usable`,
  `should_weapon_idle`, `is_weapon`; and `on_touching_weapon` (player, weaponbox).
- more about any object: `activate`, `set_object_collision_box` (items, weapons and
  weapon boxes), `classify`, `is_triggered`, `is_moving`, `is_bsp_model`,
  `has_target`, `is_net_client`, `team_id`, `ear_position`, `fvec_visible`,
  `get_gun_position`, `should_fade_on_death`, `is_alive`, `is_player`, `is_bot`,
  `center`, `eye_position`.

Some of these are questions: the handler's answer is the one the server uses.
Answer with
`return hl.OVERRIDE, -1` for no blood (247 is red, 195 yellow). `object_caps` is a
set of flags, `get_next_target` an entity (0 for none), `get_delay` seconds,
`body_target` a vector and `on_controls` and `is_in_world` true or false.
`classify` is a number (2 a player, 3 a hostage, 14 a vehicle, 0 none), `team_id`
a team name, and `center`, `eye_position`, `ear_position` and `get_gun_position`
are vectors.

The game does not ask `is_alive`, `is_player`, `is_bot`, `center` and
`eye_position` in every place that looks at these values. Damage, the knife,
explosions, flashes, the death notice and the hostages ask them.

<!-- example: questions | expect: a round restart asks what can be used -->
```lua
local told = false
hl.on_object_caps(function(ent)
  if not told then
    told = true
    hl.log("a round restart asks what can be used")
  end
end)
```

A `trace_attack` handler can also change `end_pos_x`, `end_pos_y` and
`end_pos_z`, the place where the shot hit.

`hl.call_class(ent, event, other, hooks)` runs an event of an object now:
`think`, `touch`, `use` (`other` is what touches or uses), and for the weapon a
player holds `primary_attack`, `secondary_attack`, `reload`, `idle`, `deploy`,
`holster`, `retire`, `play_empty_sound` and `reset_empty_sound`. With `hooks`
false, no script's event runs for this call.

<!-- example: callclass | expect: the lamp thinks -->
```lua
hl.timer(4, function()
  local lamp = hl.create("info_target", {
    think = function() hl.log("the lamp thinks") end,
  })
  hl.timer(1, function() hl.call_class(lamp, "think", 0, true) end)
end)
```

`hl.call_class` also asks an object a question: `is_alive`, `is_player`,
`is_bot`, `is_net_client`, `is_bsp_model`, `classify`, `center` or
`eye_position`, with `hooks` true. The question runs through every handler at the
queue's point of this tick, and a post handler gets the answer:

<!-- example: askclass | expect: the target lives: false -->
```lua
local asked
hl.on_post_is_alive(function(ent, alive)
  if ent == asked then
    asked = nil
    hl.log("the target lives: " .. tostring(alive))
  end
end)
hl.timer(2, function()
  asked = hl.create("info_target")
  hl.call_class(asked, "is_alive", 0, true)
end)
```

The call returns nothing: the answer is not there at once. The handlers that may
change it belong to the game, which is in use while your script runs, so it can
ask them only after your handler ended. To read the plain values at once, without
those handlers, read the object's data, such as `health` and `deadflag`.

## The numbers of a weapon

`hl.item_info(class, field)` reads `clip`, `max_ammo`, `slot`, `position`,
`flags` or `weight` of a weapon class, and `hl.set_item_info(class, field,
value)` changes it until the map changes. The clients get the new weapon list.
Some notes:

- Weapons that share ammunition share the limit: set `max_ammo` on each of them.
- The slot cannot change while a weapon of that class exists.
- A client predicts the clip with its own number until the server corrects it.

<!-- example: iteminfo | expect: the ak47 carries 120 -->
```lua
hl.timer(2, function()
  hl.set_item_info("weapon_ak47", "max_ammo", 120)
  hl.timer(1, function()
    hl.log("the ak47 carries " .. hl.item_info("weapon_ak47", "max_ammo"))
  end)
end)
```

## Chat commands and menus

`hl.on_command(name, fn)` answers a command that a player types in the console.
Return `true` to say that you handled it.

<!-- example: clock | send: clock | expect: told the time to player -->
```lua
hl.on_command("clock", function(player, args)
  hl.chat(player, "The server is " .. math.floor(hl.time()) .. " seconds into the map.")
  hl.log("told the time to player " .. player)
  return true
end)
```

`hl.show_menu(player, keys, seconds, text)` shows a menu. `keys` has one bit for
each number that may be picked: 1 for "1", 2 for "2", 3 for both.

<!-- example: menu | send: heal;menuselect 1 | expect: healed player -->
```lua
hl.on_command("heal", function(player)
  hl.show_menu(player, 3, 10, "1. Full health\n2. Cancel")
  return true
end)

hl.on_menu_select(function(player, key)
  if key == 1 and hl.get(player, "deadflag") == 0 then
    hl.set(player, "health", 100)
  end
  if key == 1 then hl.log("healed player " .. player) end
end)
```
