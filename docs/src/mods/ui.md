# Panels, marks and screens

What a mode of your own shows its players, made from what every Counter-Strike
1.6 client can draw. All functions: [Panels, marks and screens](../lua/ui.md).

| You want | Use |
| --- | --- |
| health of a building, charge, a list of players | `hl.ui.panel` |
| your own round time, score, money | `hl.ui.timer`, `hl.ui.score`, `hl.ui.money` |
| an arrow over an objective, a call for a medic | `hl.ui.marker` |
| to choose a class or an item | `hl.ui.screen`, or `hl.menu` for a plain list |
| a page of HTML with buttons | [`hl.web`](web.md) |
| other icons for a weapon | `hl.set_weapon_hud` |

A server cannot give clients new windows, other fonts or smooth animation.

## A panel

Name the lines once, then set values. A panel is sent only when its text
changes, at most ten times a second.

<!-- example: medicpanel | expect: the charge is 40 -->
```lua
local panel = hl.ui.panel {
  x = 0.02, y = 0.6, color = { 120, 200, 255 },
  lines = {
    "Medic",
    { "charge", kind = "bar", label = "Charge", value = 0 },
    { "next", kind = "time", label = "Next wave" },
  },
}
local charge = 0
hl.timer(1, function()
  charge = math.min(100, charge + 20)
  for _, p in ipairs(hl.players()) do panel:set(p, "charge", charge) end
  if charge == 40 then
    panel:set(0, "next", 30)
    hl.log("the charge is 40")
  end
end, true)
```

A client shows four texts at the same time, those of `hl.hud` and of other
plugins included. Put what belongs together in one panel.

## The HUD of the game

`hl.ui.timer`, `money`, `score`, `team_score`, `objective` and `status` change
what the screen shows, not the game. The game sends its own values again when
they change. [`hl.block_message`](../lua/messages.md#block_message) keeps those
away and lets yours through. `hl.ui.hide` hides parts.

<!-- example: waveclock | expect: the clock shows the wave -->
```lua
hl.block_message("RoundTime", "always")
hl.on_post_player_spawn(function(player)
  hl.ui.timer(player, 45)
  hl.ui.hide(player, { "money" })
  hl.log("the clock shows the wave")
end)
```

## Marks in the world

`to` says who sees a mark: a player, a list, a team or a function.

<!-- example: medicmark | send: say "/medic" | expect: a medic is called -->
```lua
hl.on_client_command(function(player, line)
  if line ~= 'say "/medic"' then return end
  local team = hl.get(player, "player_team")
  local mark = hl.ui.marker {
    at = player,
    sprite = "sprites/ledglow.spr",
    color = { 255, 60, 60 },
    to = function(p) return p ~= player and hl.get(p, "player_team") == team end,
  }
  hl.timer(5, function() mark:remove() end)
  hl.log("a medic is called")
  return hl.BLOCK, true
end)
```

With `through_walls = true` it is seen behind walls too. This costs a trace and
an object for each player who sees it: use it for a few objectives.

`hl.show_only(ent, who)` does the same for any object of your own, such as the
preview of a building that only its builder sees.

## A screen to choose from

The player looks at models, and the mouse moves a cursor. The first mouse button
chooses, the second leaves.

<!-- example: classes | send: say "/class" | expect: a screen is open -->
```lua
local classes = hl.ui.screen {
  title = "Choose a class",
  items = {
    { model = "models/player/leet/leet.mdl", text = "Scout: fast, 100 health", speed = 320 },
    { model = "models/player/arctic/arctic.mdl", text = "Heavy: slow, 200 health", speed = 200 },
  },
  on_select = function(player, item)
    hl.set(player, "maxspeed", item.speed)
  end,
}

hl.on_client_command(function(player, line)
  if line ~= 'say "/class"' then return end
  if classes:show(player) then hl.log("a screen is open") end
  return hl.BLOCK, true
end)
```

- The cursor moves when the server has heard of the mouse, so it lags by the
  ping.
- A player at a screen stands still and cannot shoot, but can be hurt.
- The title and the text below take two of the four texts of a client.
- Load other models first: [`hl.on_precache`](plugin-folder.md).
- Give `camera = { origin = ..., angles = ... }` for a place you built for it.

## Other icons for a weapon

`hl.set_weapon_hud(player, class, list)` gives one player the icons, ammo sign
and crosshair of `sprites/<list>.txt` for a weapon. An AK-47 that looks like an
M4 on the HUD:

<!-- example: riflehud | expect: another icon -->
```lua
hl.on_post_player_spawn(function(player)
  hl.set_weapon_hud(player, "weapon_ak47", "weapon_m4a1")
  hl.log("another icon")
end)
```

For your own pictures, write a file like the `sprites/weapon_*.txt` of the game,
for example `sprites/mymod/rifle.txt`. Load it and its sprites with
`hl.precache_generic` in `hl.on_precache`, so that players download them, and
name the list `mymod/rifle`.

Try it with a real client: what it draws is decided there. The client counts the
shots of a clip itself, so its numbers are those of the original weapon.
