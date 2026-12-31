-- Deathmatch. This file is the core: settings, menus, spawning. equip, spawn_preset, misc,
-- stripper, protection, ffa, tickets, itemmode and stop_respawn are its other parts.
--
-- A Lua version of CSDM by David "BAILOPAN" Anderson, KWo and their contributors.
-- License: GNU GPL version 2 or later, see LICENSE in this folder.
hl.plugin{ name = "Deathmatch", version = "1.0 -tinyhlds-", author = "th" }

local VERSION = "1.0 -tinyhlds-"
local config = hl.config{
  enabled = { default = false, help = "Run CSDM. Its settings are in configs/plugins/deathmatch/settings.toml." },
}
hl.cvar{ name = "csdm_version", default = VERSION, help = "The CSDM version." }
local active_cvar = hl.cvar{ name = "csdm_active", default = 0, help = "Whether CSDM runs." }

local cfg = require("cfg")()
local dm = {
  cfg = cfg,
  -- [settings]
  settings = { enabled = true, strip_weapons = false, weapons_stay = 0, spawnmode = "preset",
    remove_bomb = false, spawn_wait_time = 0.7, say_respawn = true },
  ffa = false,
  styles = {},        -- spawn styles by name
  main_items = {},    -- what the plugins add to the CSDM Menu
  setting_items = {}, -- and to the CSDM Settings Menu
}
local settings = dm.settings
local on = false
local hooks = {}

function dm.active() return on end
function dm.on(name, fn)
  hooks[name] = hooks[name] or {}
  table.insert(hooks[name], fn)
end
-- True when one of the handlers said so (PLUGIN_HANDLED).
function dm.fire(name, ...)
  local handled = false
  for _, fn in ipairs(hooks[name] or {}) do
    if fn(...) == true then handled = true end
  end
  return handled
end

function dm.say(player, text)
  if player == 0 then hl.log(text) else hl.chat(player, text) end
end

function dm.bool(value) return value == true or (tonumber(value) or 0) ~= 0 end

-- Fields, not hl.player_info: that costs a large part of a frame's time.
local TEAMS = { "t", "ct" }
function dm.team(player)
  -- One still connecting has a userid and no body yet, which hl.get refuses.
  if not hl.userid(player) then return end
  local ok, team = pcall(hl.get, player, "player_team")
  if ok then return TEAMS[team] end
end

function dm.bot(player) return bit.band(hl.get(player, "flags"), 8192) ~= 0 end -- FL_FAKECLIENT

function dm.alive(player)
  return hl.get(player, "deadflag") == 0 and hl.get(player, "health") > 0
end

function dm.yes(flag) return flag and "enabled" or "disabled" end

-- An item of a menu that runs when picked.
function dm.item(text, run, enabled)
  return { text = text, enabled = enabled, on_select = function(player) run(player) end }
end

function dm.menu(player, title, items, spec)
  spec = spec or {}
  spec.title, spec.items = title, items
  hl.menu(spec):show(player)
end

-- csdm_force_drop: the weapon is dropped as by the player and its box removed at once.
function dm.force_drop(player, class)
  hl.fake_command(player, "drop", class)
  for _, box in ipairs(hl.find{ class = "weaponbox", owner = player }) do
    for _, item in ipairs(hl.find{ owner = box }) do
      if hl.get(item, "classname") == class then
        hl.call_class(box, "think", 0, true)
        break
      end
    end
  end
end

-- A console command of CSDM: right is the admin flag it asks for.
function dm.command(name, right, help, run, places)
  hl.command{ name = name, right = right, help = help, places = places or { "console", "server" },
    run = function(player, args)
      run(player, args)
      return true
    end }
end

-- The server pauses a plugin that is over its time three frames in a row. Reading an object
-- inside the hook of a spawn costs a large part of that time, and a round's restart spawns
-- everybody in one frame: the hooks only queue, and one piece is done every other frame. A
-- piece that found nothing to do says false, and the next comes at once. A timer of a
-- moment runs in the next frame.
local queue, first, last = {}, 1, 0
-- One chain of drains at a time: a piece may queue another while it runs.
local draining = false
local function drain()
  local done
  repeat
    local fn = queue[first]
    queue[first], first = nil, first + 1
    local ok, result = pcall(fn)
    if not ok then hl.log_error(tostring(result)) end
    done = not ok or result ~= false
  until done or first > last
  draining = first <= last
  if draining then
    hl.timer(0.001, function() hl.timer(0.001, drain) end)
  end
end
function dm.later(fn)
  last = last + 1
  queue[last] = fn
  if not draining then
    draining = true
    hl.timer(0.001, drain)
  end
end

---------------------------------------------------------------------------------------------
-- Respawning (the module)

local pending = {}  -- userid -> token of a respawn under way
local real = {}     -- userid -> the next spawn is a respawn of ours
local waiting = {}  -- userid -> joining or changing team; when first seen dead with a model
local token = 0

local function respawn(player)
  local userid = hl.userid(player)
  if not userid or pending[userid] then return end
  token = token + 1
  local mine = token
  pending[userid] = mine
  hl.timer(math.max(0.1, settings.spawn_wait_time), function()
    dm.later(function()
      if pending[userid] ~= mine then return end
      pending[userid] = nil
      if not on or hl.userid(player) ~= userid then return end
      if dm.team(player) and hl.get(player, "deadflag") ~= 0 then
        real[userid] = true
        hl.respawn(player)
      end
    end)
  end)
end
dm.respawn = respawn

local function block_respawn(player)
  local userid = hl.userid(player)
  if userid then pending[userid], waiting[userid] = nil, 0 end
end

-- One who has just joined or changed team comes to life two seconds after choosing.
hl.timer(0.5, function()
  if not on then return end
  for _, player in ipairs(hl.players()) do
    local userid = hl.userid(player)
    local since = userid and waiting[userid]
    if since then
      local menu = dm.team(player) and hl.get(player, "menu")
      if menu and menu ~= 1 and menu ~= 3 and hl.get(player, "deadflag") ~= 0 then
        if since == 0 then
          waiting[userid] = hl.time()
        elseif hl.time() - since > 2 then
          waiting[userid] = nil
          respawn(player)
        end
      end
    end
  end
end, true)

hl.on_show_vgui_menu(function(player, menu)
  -- The menus of looks: a new team was chosen.
  if on and (menu == 26 or menu == 27) then block_respawn(player) end
end)

hl.on_message("ShowMenu", function(msg)
  local text = msg:get(4)
  if on and (text == "#Terrorist_Select" or text == "#CT_Select") then block_respawn(msg.player) end
end)

hl.on_player_killed(function(victim, killer)
  if not on or not dm.team(victim) then return end
  local by = killer >= 1 and killer <= hl.max_clients() and killer or 0
  dm.fire("pre_death", by, victim)
  if not dm.fire("post_death", by, victim) then respawn(victim) end
end)

hl.on_post_player_spawn(function(player)
  if not on then return end
  local userid = hl.userid(player)
  if not userid then return end
  local fake = not real[userid]
  dm.later(function()
    if not on or hl.userid(player) ~= userid then return false end
    local team = dm.team(player)
    if not team or not dm.alive(player) then return false end
    real[userid], waiting[userid], pending[userid] = nil, nil, nil
    if fake and dm.fire("block_spawn", player) then return end
    local style = dm.styles[settings.spawnmode]
    if style then style(player) end
    -- A piece of its own: the weapons come a few frames later, with what the game hands
    -- out on the player by then.
    dm.later(function()
      if not on or hl.userid(player) ~= userid or not dm.alive(player) then return false end
      if hl.get(player, "owns_shield") == 0 then
        local drop = {}
        if settings.strip_weapons then drop[#drop + 1] = team == "t" and "weapon_glock18" or "weapon_usp" end
        if team == "t" and settings.remove_bomb then drop[#drop + 1] = "weapon_c4" end
        for _, class in ipairs(drop) do
          if hl.find_by_owner(class, player) then dm.force_drop(player, class) end
        end
      end
      dm.fire("post_spawn", player, { userid = userid, team = team, bot = dm.bot(player) })
    end)
  end)
end)

---------------------------------------------------------------------------------------------
-- Dropped weapons (csdm_main)

local function remove_box(owner, box)
  if not hl.valid(box) then return end
  local class = hl.get(box, "classname")
  if class == "weapon_shield" then
    dm.fire("remove_weapon", owner, box)
    hl.remove_entity(box)
  elseif class == "weaponbox" then
    dm.fire("remove_weapon", owner, box)
    -- A box kills itself and what it holds when it thinks.
    hl.call_class(box, "think", 0, true)
  end
end

local function dropped(owner, box, model)
  if not on or dm.fire("handle_drop", owner, box) then return end
  local stay = settings.weapons_stay
  if stay > 20 or stay < 0 then return end
  local now = (settings.strip_weapons and (model == "models/w_usp.mdl" or model == "models/w_glock18.mdl"))
    or (settings.remove_bomb and model == "models/w_backpack.mdl")
  if now or stay == 0 then return remove_box(owner, box) end
  hl.timer(stay, function() remove_box(owner, box) end)
end

hl.on_post_weaponbox_set_model(function(box, model)
  if not on then return end
  local ref = hl.ref(box)
  hl.timer(0.2, function() dm.later(function()
    if not hl.valid(ref) then return false end
    local owner = hl.get(ref, "owner")
    if owner and owner >= 1 and owner <= hl.max_clients() then dropped(owner, ref, model) end
  end) end)
end)

hl.on_post_drop_shield(function(player)
  if not on then return end
  hl.timer(0.2, function()
    for _, shield in ipairs(hl.find{ class = "weapon_shield", owner = player }) do
      dropped(player, hl.ref(shield), "models/w_shield.mdl")
    end
  end)
end)

---------------------------------------------------------------------------------------------
-- State

local saved, written = {}, {} -- the server's own settings and what CSDM set them to

local function cvars()
  local out = { mp_forcerespawn = 0, mp_respawn_immunitytime = 0 }
  if dm.ffa then
    out.mp_friendlyfire, out.mp_freeforall, out.bot_deathmatch = 1, 1, 1
  end
  return out
end

function dm.apply()
  local wanted = on and cvars() or {}
  for name, value in pairs(saved) do
    if wanted[name] == nil then
      hl.set_cvar(name, value)
      saved[name], written[name] = nil, nil
    end
  end
  for name, value in pairs(wanted) do
    local now = hl.get_cvar(name)
    if now then
      -- A value that is not the one written here was set anew, by the configs of a new map
      -- or by an admin: that is the server's own now.
      if saved[name] == nil or now ~= written[name] then saved[name] = now end
      hl.set_cvar(name, value)
      written[name] = hl.get_cvar(name)
    end
  end
end

local function set_active(value)
  if value == on then return dm.apply() end
  on = value
  active_cvar:set(on and 1 or 0)
  if not on then pending, real, waiting = {}, {}, {} end
  dm.fire("state_change", on)
  dm.apply()
end

local function update() set_active(config.enabled and settings.enabled) end

cfg.hook("settings", function(action, t)
  if action == "reload" then
    settings.enabled, settings.strip_weapons, settings.weapons_stay = true, false, 0
    settings.spawnmode, settings.remove_bomb, settings.spawn_wait_time = "preset", false, 0.7
  elseif action == "read" then
    for _, key in ipairs{ "enabled", "strip_weapons", "remove_bomb" } do
      if t[key] ~= nil then settings[key] = dm.bool(t[key]) end
    end
    if t.weapons_stay then settings.weapons_stay = tonumber(t.weapons_stay) or 0 end
    if t.spawnmode then settings.spawnmode = tostring(t.spawnmode):lower() end
    if t.spawn_wait_time then settings.spawn_wait_time = tonumber(t.spawn_wait_time) or 0.7 end
  end
end)

local function load(file, done)
  cfg.load(file or "settings", function(ok)
    update()
    if ok then dm.fire("config_loaded") end
    if done then done(ok) end
  end)
end

---------------------------------------------------------------------------------------------
-- Menus and commands (csdm_main)

local settings_menu, main_settings

local function allowed(player, right)
  if hl.has_right(player, right) then return true end
  dm.say(player, "You do not have access to this menu option.")
end

local function set_enabled(player, value)
  settings.enabled = value
  update()
  dm.say(player, "CSDM " .. dm.yes(value) .. ".")
  if value and not config.enabled then dm.say(player, "CSDM is off in deathmatch.toml (enabled = false).") end
  cfg.write(player, "settings", "enabled", value and "1" or "0")
  dm.say(player, "CSDM - the map will be reloaded to affect the change of this setting.")
  hl.log("CSDM " .. dm.yes(value))
  local map = hl.map_name()
  hl.timer(3, function() hl.server_command("changelevel", map) end)
end

local function reload(player, file)
  if file then file = file:gsub("\\", "/"):gsub("^csdm/", ""):gsub("%.toml$", "") end
  if file == "" or (file and file:find("..", 1, true)) then file = nil end
  local userid = player > 0 and hl.userid(player)
  load(file, function(ok)
    if player > 0 and hl.userid(player) ~= userid then return end
    if ok then
      dm.say(player, "[CSDM] Config file (" .. (file or "settings") .. ".toml) reloaded.")
    else
      dm.say(player, "[CSDM] Unable to find config file.")
    end
  end)
end

local function toggle(player, key, label, log)
  settings[key] = not settings[key]
  dm.say(player, label .. " " .. dm.yes(settings[key]))
  hl.log("CSDM " .. log .. " " .. dm.yes(settings[key]))
  cfg.write(player, "settings", key, settings[key] and "1" or "0")
end

main_settings = function(player)
  if player == 0 or not allowed(player, "menu") then return end
  local function item(text, run)
    return dm.item(text, function(by)
      if not allowed(by, "map") then return end
      run(by)
      main_settings(by)
    end)
  end
  dm.menu(player, "CSDM Main Settings Menu", {
    item("Strip Weapons " .. (settings.strip_weapons and "Enabled" or "Disabled"), function(by)
      toggle(by, "strip_weapons", "Strip Weapons", "strip weapons")
    end),
    item("Removing Bombs " .. (settings.remove_bomb and "Enabled" or "Disabled"), function(by)
      toggle(by, "remove_bomb", "Removing Bomb", "removing bomb")
      dm.say(by, "CSDM - changing this setting will affect the game after changelevel command")
    end),
    item("Preset Spawn Mode " .. (settings.spawnmode == "preset" and "Enabled" or "Disabled"), function(by)
      settings.spawnmode = settings.spawnmode == "preset" and "none" or "preset"
      dm.say(by, "Spawn style set to " .. settings.spawnmode)
      hl.log("CSDM spawn mode set to " .. settings.spawnmode)
      cfg.write(by, "settings", "spawnmode", settings.spawnmode)
    end),
    dm.item("Back", function(by) settings_menu(by) end),
  })
end

settings_menu = function(player)
  if player == 0 or not allowed(player, "menu") then return end
  local items = { dm.item("CSDM Main Settings", main_settings) }
  for _, entry in ipairs(dm.setting_items) do
    local text = type(entry.text) == "function" and entry.text() or entry.text
    items[#items + 1] = dm.item(text, function(by)
      if allowed(by, entry.right) then entry.run(by) end
    end)
  end
  dm.menu(player, "CSDM Settings Menu", items)
end
dm.settings_menu = settings_menu

function dm.main_menu(player)
  if player == 0 or not allowed(player, "menu") then return end
  local items = {
    dm.item(settings.enabled and "CSDM Enabled" or "CSDM Disabled", function(by)
      if allowed(by, "map") then set_enabled(by, not settings.enabled) end
    end),
    dm.item("CSDM Settings", settings_menu),
    dm.item("Reload Config", function(by)
      if allowed(by, "map") then reload(by) end
    end),
  }
  for _, entry in ipairs(dm.main_items) do
    items[#items + 1] = dm.item(entry.text, function(by)
      if allowed(by, entry.right) then entry.run(by) end
    end)
  end
  dm.menu(player, "CSDM Menu", items)
end

dm.command("csdm_enable", "map", "Enables CSDM", function(player) set_enabled(player, true) end)
dm.command("csdm_disable", "map", "Disables CSDM", function(player) set_enabled(player, false) end)
dm.command("csdm_ctrl", "map", "Turns CSDM on or off", function(player) set_enabled(player, not settings.enabled) end)
dm.command("csdm_reload", "map", "Reloads CSDM Config", function(player, args) reload(player, args[1]) end)
dm.command("csdm_menu", "menu", "CSDM Menu", dm.main_menu, { "console" })
dm.command("csdm_st_menu", "menu", "CSDM Settings Menu", settings_menu, { "console" })
dm.command("csdm_mst_menu", "menu", "CSDM Main Settings Menu", main_settings, { "console" })
dm.command("csdm_cache", "map", "Shows cache information", function(player)
  local live = 0
  for _ in pairs(pending) do live = live + 1 end
  hl.reply(player, "[CSDM] Live tasks: " .. live)
end)

---------------------------------------------------------------------------------------------
-- The other parts. Each section of settings.toml says what of it is on.
for _, name in ipairs{ "equip", "spawn_preset", "misc", "stripper", "protection", "ffa", "tickets",
  "itemmode", "stop_respawn" } do
  require(name)(dm)
end
-- A script has one handler of an event.
hl.on_precache(function() dm.fire("precache") end)

hl.on_client_command(function(player, line)
  local word, text = line:match("^%s*(%S+)%s*(.-)%s*$")
  if not word then return end
  word = word:lower()
  if word == "csdm" or word == "csdm_version" then
    hl.reply(player, "[CSDM] Version " .. VERSION)
    return hl.BLOCK, true
  end
  if not on then return end
  local said
  if word == "say" or word == "say_team" then
    said = (text:match('^"(.*)"$') or text):lower()
  end
  if word == "say" and (said == "respawn" or said == "/respawn") then
    if not settings.say_respawn then
      dm.say(player, "[CSDM] This command is disabled!")
    elseif dm.team(player) and not dm.alive(player) then
      respawn(player)
    end
    return hl.BLOCK, true
  end
  for _, fn in ipairs(hooks.command or {}) do
    if fn(player, word, said) then return hl.BLOCK, true end
  end
end)

hl.on_client_put_in_server(function(player)
  local userid = hl.userid(player)
  if not userid then return end
  pending[userid], real[userid], waiting[userid] = nil, nil, 0
  dm.fire("connect", player)
  if not dm.bot(player) then
    hl.timer(10, function()
      if not on or hl.userid(player) ~= userid then return end
      hl.chat(player, "[CSDM] This server is running CSDM " .. VERSION)
    end)
  end
end)

hl.on_client_disconnect(function(player)
  local userid = hl.userid(player)
  dm.fire("disconnect", player)
  if userid then pending[userid], real[userid], waiting[userid] = nil, nil, nil end
end)

hl.on_restart_round(function()
  if on then hl.timer(0.1, function() dm.fire("round_restart") end) end
end)

hl.on_configs_loaded(function()
  pending, real, waiting = {}, {}, {}
  dm.fire("map_start")
  -- A map that loads: the map's own values are the server's.
  on = false
  active_cvar:set(0)
  load()
end)

hl.on_config_changed(update)

-- Unloaded, reloaded, paused or with the server stopping: the game is the server's again.
hl.on_plugin_end(function() set_active(false) end)
hl.on_plugin_pause(function() set_active(false) end)
hl.on_plugin_unpause(update)
