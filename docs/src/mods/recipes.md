# Recipes

Short scripts to copy and change. Each is a whole plugin: save it as
`addons/th/scripting/NAME/NAME.lua` ([Set up](setup.md)).

## Double jump

<!-- example: doublejump | expect: jumped in the air -->
```lua
local ready = {}
hl.on_player_pre_think(function(player)
  if hl.on_floor(player) then
    ready[player] = true
    return
  end
  local pressed = bit.band(hl.get(player, "button"), bit.bnot(hl.get(player, "oldbuttons")))
  if ready[player] and bit.band(pressed, hl.BUTTON.JUMP) ~= 0 then
    ready[player] = false
    local x, y = hl.get(player, "velocity")
    hl.set_velocity(player, x, y, 300)
    hl.log(player .. " jumped in the air")
  end
end)
```

## Faster and lighter players

<!-- example: faster | expect: runs faster -->
```lua
hl.on_post_reset_max_speed(function(player)
  hl.set(player, "maxspeed", hl.get(player, "maxspeed") * 1.2)
  hl.set(player, "gravity", 0.7)   -- 1 is normal
  hl.log(player .. " runs faster")
end)
```

## Spawn protection with a glow

<!-- example: protect | expect: is protected;can be hurt again -->
```lua
local safe = {}
hl.on_post_player_spawn(function(player)
  if hl.get(player, "deadflag") ~= 0 then return end
  safe[player] = true
  hl.set(player, "renderfx", hl.RENDERFX.GLOWSHELL)
  hl.set(player, "rendercolor", 0, 255, 0)
  hl.set(player, "renderamt", 10)
  hl.log(player .. " is protected")
  hl.every{ delay = 2, count = 1, player = player, run = function()
    safe[player] = nil
    hl.set(player, "renderfx", hl.RENDERFX.NONE)
    hl.log(player .. " can be hurt again")
  end }
end)
hl.on_take_damage(function(victim)
  if safe[victim] then return hl.BLOCK, false end
end)
```

## A stronger gun with a laser

<!-- example: laser | expect: fired a laser -->
```lua
hl.on_fire_bullets3(function(player)
  local gun = hl.weapon(player)
  if gun and hl.classname(gun) == "weapon_usp" then hl.set_arg("damage", 100) end
end)
hl.on_post_fire_bullets3(function(player)
  local aim = hl.aim(player)
  if not aim then return end
  hl.fx.beam(player, { aim.x, aim.y, aim.z }, { color = { 255, 0, 0 }, width = 1, life = 0.2 })
  hl.log(player .. " fired a laser")
end)
```

## Forbid a weapon

<!-- example: noawp | expect: may not have an AWP -->
```lua
local function refuse(player)
  hl.center_print(player, "No AWP on this server")
  hl.log(player .. " may not have an AWP")
  return hl.BLOCK, false
end
hl.on_can_have_player_item(function(player, item)
  if hl.classname(item) == "weapon_awp" then return refuse(player) end
end)
local AWP = hl.weapon_info("awp").id
hl.on_buy_weapon_by_weapon_id(function(player, weapon)
  if weapon == AWP then
    refuse(player)
    return hl.BLOCK
  end
end)
```

## Kills in a row

<!-- addon-example: streak | expect: in a row -->
```lua
local streak = {}
hl.on_precache(function() hl.precache_sound("misc/talk.wav") end)
hl.on_post_player_killed(function(victim, killer)
  streak[victim] = 0
  if killer == victim or hl.classname(killer) ~= "player" then return end
  local kills = (streak[killer] or 0) + 1
  streak[killer] = kills
  hl.hud(killer, kills .. " in a row", { y = 0.3, color = { 255, 200, 0 }, hold = 2 })
  hl.screen.fade(killer, { color = { 0, 80, 255 }, alpha = 60, seconds = 0.3 })
  hl.sound(killer, "misc/talk.wav", { to = killer })
  hl.log(killer .. " has " .. kills .. " in a row")
end)
```

## A health kit that the dead leave behind

An object without a `model` is an invisible zone: use `touch` the same way.

<!-- addon-example: medkit | expect: left a health kit -->
```lua
local MODEL, SOUND = "models/w_medkit.mdl", "items/smallmedkit1.wav"
hl.on_precache(function()
  hl.precache_model(MODEL)
  hl.precache_sound(SOUND)
end)
local function touch(kit, player)
  if hl.classname(player) ~= "player" then return end
  local health = hl.get(player, "health")
  if health <= 0 or health >= 100 then return end
  hl.set_health(player, math.min(100, health + 25))
  hl.sound(player, SOUND)
  hl.remove_entity(kit)
end
hl.on_post_player_killed(function(victim)
  hl.create("info_target", {
    model = MODEL,
    size = { { -16, -16, 0 }, { 16, 16, 16 } },
    origin = { hl.origin(victim) },
    fields = { solid = hl.SOLID.TRIGGER, movetype = hl.MOVE.TOSS },
    touch = touch,
  })
  hl.log(victim .. " left a health kit")
end)
```

## Count down

`hl.run` starts a function that can wait. The server goes on meanwhile.

<!-- example: countdown | expect: the count is over -->
```lua
hl.on_post_restart_round(function()
  hl.run(function()
    for left = 3, 1, -1 do
      hl.hud(0, tostring(left), { y = 0.4 })
      hl.wait(1)
    end
    hl.hud(0, "Go!", { y = 0.4 })
    hl.log("the count is over")
  end)
end)
```

## A bot of your own

It walks to a bomb site each time it spawns.

<!-- example: walker | expect: steps to the bomb site;came closer -->
```lua
local bot, points, at

hl.timer(2, function() bot = hl.create_bot("Walker", "ct") end)

hl.on_post_player_spawn(function(player)
  if player ~= bot then return end
  points, at = hl.path(bot, hl.find{ class = "func_bomb_target" }[1]), 1
  if points then hl.log(#points .. " steps to the bomb site") end
end)

hl.on_start_frame(function()
  local point = points and points[at]
  if not point or hl.get(bot, "deadflag") ~= 0 then return end
  local x, y = hl.origin(bot)
  local dx, dy = point[1] - x, point[2] - y
  if dx * dx + dy * dy < 30 * 30 then
    at = at + 1
    hl.log("the bot came closer")
  end
  local buttons = hl.BUTTON.FORWARD
  if point.jump then buttons = buttons + hl.BUTTON.JUMP end
  if point.crouch then buttons = buttons + hl.BUTTON.DUCK end
  hl.move_bot(bot, 0, math.deg(math.atan2(dy, dx)), 250, 0, 0, buttons)
end)
```

## A vote

<!-- addon-example: vote | console: vote_friendlyfire | expect: 0 of 0 want it -->
```lua
local function vote(question, done)
  local yes, all = 0, 0
  local menu = hl.menu{
    title = question,
    items = { { text = "Yes" }, { text = "No" } },
    on_select = function(player, item, index)
      all = all + 1
      if index == 1 then yes = yes + 1 end
    end,
  }
  for _, player in ipairs(hl.players{ bot = false }) do menu:show(player, 5) end
  hl.timer(5, function() done(yes, all) end)
end

hl.command{ name = "vote_friendlyfire", right = "vote", run = function()
  vote("Friendly fire?", function(yes, all)
    hl.chat_all(yes .. " of " .. all .. " want it")
    hl.log(yes .. " of " .. all .. " want it")
    if yes * 2 > all then hl.set_cvar("mp_friendlyfire", 1) end
  end)
end }
```

## Ask a web server

The owner allows the host first: [Connections](network.md#connections).

<!-- addon-example: news | expect: no news: the network is off -->
```lua
hl.run(function()
  local answer, err = hl.await(function(done)
    return hl.http.get("https://example.org/news.json", done)
  end)
  if not answer then return hl.log("no news: " .. err) end
  local news = hl.json.decode(answer.body)
  hl.chat_all(news.title)
end)
```
