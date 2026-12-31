# A plugin others add to

A base plugin offers functions with `hl.provide` and fires events with `hl.event`; small
plugins take them with `hl.use` and `hl.on_event`. These two whole plugins show it. Copy
each file to its place under `addons/th/`.

`zombie` turns players into zombies (an admin starts one with `th_infect <name>`, a hit of
a zombie turns a human, a new round makes everyone human) and keeps the list of extra
items that `th_items` shows. It has no win rules; a whole game is the `zombie` mod of
[Ready mods](examples.md), which these two do not go with.

`zombie/plugin.toml`:

<!-- addon-file: scripting/zombie/plugin.toml -->
```toml
provides = ["zombie"]
```

`zombie/zombie.lua`:

<!-- addon-file: scripting/zombie/zombie.lua -->
```lua
-- A base plugin. Humans and zombies; a zombie's hit turns a human; other plugins add
-- items that players buy with ammo packs.
hl.plugin{ name = "Zombie base", version = "1.0", author = "you" }

local cfg = hl.config{
  start_packs = { default = 10, min = 0, help = "Ammo packs of a player who joins." },
  infect_packs = { default = 2, min = 0, help = "Ammo packs for each human turned." },
  health = { default = 2000, min = 1, help = "The health of a zombie." },
}
local MAX_ITEMS, MAX_NAME = 64, 40
local SIDES = { human = true, zombie = true, any = true }

-- hl.shared keeps this when the plugin is reloaded. An item's id stays with its name.
local state = hl.shared.zombie or { packs = {}, infected = {}, ids = {}, count = 0 }
local function keep() hl.shared.zombie = state end

local items = {} -- id -> { name, cost, team, owner }

local function running(plugin)
  local info = hl.plugin_info(plugin)
  return info ~= nil and info.status == "running"
end

local function is_player(player)
  return type(player) == "number" and player % 1 == 0 and player >= 1
    and player <= hl.max_clients() and hl.classname(player) == "player"
end

local function alive(player)
  return is_player(player) and hl.get(player, "deadflag") == 0
end

local function packs(player)
  return state.packs[player] or cfg.start_packs
end

local function is_zombie(player)
  return state.infected[player] == true
end

local function infect(player)
  if not alive(player) or is_zombie(player) then return false end
  state.infected[player] = true
  keep()
  hl.set_team(player, "t")
  hl.strip_weapons(player, false)
  hl.give_item(player, "weapon_knife")
  hl.set_health(player, cfg.health)
  hl.center_print(player, "You are a zombie!")
  return true
end

local function cure(player)
  if not alive(player) or not is_zombie(player) then return false end
  state.infected[player] = nil
  keep()
  hl.set_team(player, "ct")
  hl.set_health(player, 100)
  hl.give_item(player, "weapon_usp")
  hl.center_print(player, "You are human again.")
  return true
end

local function register_extra_item(name, cost, team)
  team = team or "any"
  assert(type(name) == "string" and #name > 0 and #name <= MAX_NAME,
    "register_extra_item: a name of 1 to 40 bytes is expected")
  assert(type(cost) == "number" and cost >= 0 and cost % 1 == 0,
    "register_extra_item: the cost is a whole number from 0")
  assert(SIDES[team], "register_extra_item: the team is human, zombie or any")
  local owner = hl.caller() or "zombie"
  local id = state.ids[name]
  if not id then
    assert(state.count < MAX_ITEMS, "register_extra_item: too many items")
    id = state.count + 1
    state.ids[name], state.count = id, id
    keep()
  end
  local old = items[id]
  assert(not old or old.owner == owner or not running(old.owner),
    "register_extra_item: another plugin has an item of this name")
  items[id] = { name = name, cost = cost, team = team, owner = owner }
  return id
end

hl.provide("zombie", {
  register_extra_item = register_extra_item,
  is_zombie = is_zombie,
  infect = infect,
  cure = cure,
})

local selected = hl.event("zombie:extra_item_selected", { stop = true })
local loaded = hl.event("zombie:loaded")

local function fits(player, item)
  return item.team == "any" or (item.team == "zombie") == is_zombie(player)
end

local function buy(player, id)
  local item = items[id]
  if not item or not running(item.owner) or not alive(player) or not fits(player, item) then
    return
  end
  if packs(player) < item.cost then
    return hl.chat(player, "You do not have enough ammo packs.")
  end
  local _, stopped = selected:fire(player, id)
  if stopped then return end
  state.packs[player] = packs(player) - item.cost
  keep()
end

hl.command{ name = "th_items", places = { "console", "chat" }, help = "The extra items.",
  run = function(player)
    if player == 0 then return end
    local entries = {}
    for id = 1, MAX_ITEMS do
      local item = items[id]
      -- An item of a plugin that is unloaded or paused is not offered.
      if item and running(item.owner) then
        entries[#entries + 1] = { text = item.name .. " (" .. item.cost .. ")", id = id,
          enabled = alive(player) and fits(player, item) }
      end
    end
    if #entries == 0 then return hl.chat(player, "There are no extra items.") end
    hl.menu{ title = "Extra items, you have " .. packs(player) .. " ammo packs", items = entries,
      on_select = function(chooser, entry) buy(chooser, entry.id) end }:show(player, 30)
  end }

hl.command{ name = "th_infect", right = "slay", args_min = 1, usage = "<name>",
  places = { "console", "chat", "server" }, help = "Turn a player into a zombie.",
  run = function(admin, args)
    local targets, why = hl.find_target(admin, args[1], { alive = true, bots = true })
    if not targets then return hl.reply(admin, why or "") end
    infect(targets[1])
  end }

hl.on_take_damage(function(victim, _, attacker)
  if is_zombie(attacker) and not is_zombie(victim) and infect(victim) then
    state.packs[attacker] = packs(attacker) + cfg.infect_packs
    keep()
    return hl.BLOCK, false
  end
end)

-- A zombie takes up its knife and no other weapon.
hl.on_can_have_player_item(function(player, item)
  if is_zombie(player) and hl.classname(item) ~= "weapon_knife" then
    return hl.BLOCK, false
  end
end)

local function everyone_human()
  for player in pairs(state.infected) do
    if is_player(player) then hl.set_team(player, "ct") end
  end
  state.infected = {}
  keep()
end

hl.on_restart_round(everyone_human)
hl.on_map_end(everyone_human)

hl.on_client_disconnect(function(player)
  state.packs[player], state.infected[player] = nil, nil
  keep()
end)

-- Told after a start, a reload and a map change: item plugins register (again).
hl.on_configs_loaded(function() loaded:fire() end)
```

`antidote/plugin.toml`:

<!-- addon-file: scripting/antidote/plugin.toml -->
```toml
needs = ["zombie"]
```

`antidote/antidote.lua`:

<!-- addon-file: scripting/antidote/antidote.lua -->
```lua
hl.plugin{ name = "Antidote", version = "1.0", author = "you" }

local zp = hl.use("zombie")
local antidote

local function register()
  antidote = zp.register_extra_item("Antidote", 5, "zombie")
end
register()
hl.on_event("zombie:loaded", register)

hl.on_event("zombie:extra_item_selected", function(player, item)
  if item ~= antidote then return end
  if not zp.cure(player) then return hl.BLOCK end -- not cured, so not paid
end, { priority = -10 })
```

## The description file

A plugin that offers a library can ship `<library>.d.lua` beside its script, with
[LuaCATS](https://luals.github.io/wiki/annotations/) comments: what each function takes and
gives, and the events. The server never runs a `.d.lua` file, and a change to one reloads
nothing. With `developer 1`, loading the plugin logs one warning when the file and the
library name different functions; a function counts when a line starts
`function <library>.name(`.

`zombie/zombie.d.lua`:

<!-- addon-file: scripting/zombie/zombie.d.lua -->
```lua
---@meta
-- What the library "zombie" offers. The server does not run this file.

---@class zombie
local zombie = {}

---Add an item to the th_items menu. The same name gives the same id again.
---@param name string 1 to 40 bytes
---@param cost integer ammo packs
---@param team "human"|"zombie"|"any"? who may buy it; any when left out
---@return integer id
function zombie.register_extra_item(name, cost, team) end

---@param player integer
---@return boolean
function zombie.is_zombie(player) end

---Turn a human into a zombie. False when the player is dead or one already.
---@param player integer
---@return boolean done
function zombie.infect(player) end

---Make a zombie human again. False when the player is dead or no zombie.
---@param player integer
---@return boolean done
function zombie.cure(player) end

-- Events, heard with hl.on_event:
--   "zombie:loaded" ()  register your items again.
--   "zombie:extra_item_selected" (player: integer, item: integer)  before the packs are
--     paid. return hl.BLOCK and nothing is paid. Give the item with a priority below 0,
--     so that a plugin that forbids it (priority 0 or higher) is asked first.

---@overload fun(name: "zombie"): zombie
function hl.use(name, options) end
```

The last two lines of the file give `hl.use("zombie")` its type. To see it in your editor,
add `addons/th` and the folder of `hl.d.lua` to the `.luarc.json` of the folder you write
in:

```json
{ "workspace.library": ["path/to/addons/th", "path/to/plugins/scripts/types"] }
```

Then `local zp = hl.use("zombie")` completes the functions of `zp` and checks their
arguments.
