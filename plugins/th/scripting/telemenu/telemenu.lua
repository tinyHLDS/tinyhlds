-- Teleports players to a place an admin has saved.

hl.plugin{ name = "Teleport menu", version = "1.0", author = "th" }

local saved = {} -- by the admin's userid
local DUCKED = 16384

hl.on_map_start(function() saved = {} end)

local function blocked(at, target)
  if hl.trace(at, at, { hull = "human", ignore = target }).start_solid then return true end
  for _, p in ipairs(hl.players{ alive = true }) do
    if p ~= target then
      local x, y, z = hl.get(p, "origin")
      if math.abs(x - at[1]) < 33 and math.abs(y - at[2]) < 33 and math.abs(z - at[3]) < 73 then
        return true
      end
    end
  end
  return false
end

local STEPS = { { 0, 0, 0 }, { 40, 0, 0 }, { -40, 0, 0 }, { 0, 40, 0 }, { 0, -40, 0 },
  { 0, 0, 74 } }

-- The saved place, or one next to it that is free.
local function free_place(at, target)
  for _, step in ipairs(STEPS) do
    local to = { at[1] + step[1], at[2] + step[2], at[3] + step[3] }
    if not blocked(to, target) then return to end
  end
end

local function show(admin, target, userid)
  local info = hl.userid(target) == userid and hl.player_info(target)
  if not info then return end
  local mine = hl.userid(admin)
  local items = {
    { text = hl.t(admin, "save"), right = "slay", on_select = function(by)
      local x, y, z = hl.get(by, "origin")
      -- A crouched admin saves the place where a standing player fits.
      if bit.band(hl.get(by, "flags"), DUCKED) ~= 0 then z = z + 18 end
      saved[mine] = { x, y, z }
      show(by, target, userid)
    end },
    { text = hl.t(admin, "send", info.name), right = "slay", disabled = not saved[mine],
      on_select = function(by)
        local found, why = hl.find_target(by, "#" .. userid, { alive = true })
        if not found then return hl.reply(by, why) end
        local player = found[1]
        local place = saved[mine] and free_place(saved[mine], player)
        if not place then return hl.reply(by, hl.t(by, "no_room")) end
        hl.set_origin(player, unpack(place))
        hl.set_velocity(player, 0, 0, 0)
        local name = hl.player_info(player).name
        hl.log_admin(by, 'teleport "%s" to %d %d %d', name, unpack(place))
        hl.show_activity(by, "teleported", name)
        show(by, player, userid)
      end },
  }
  hl.menu{ title = hl.t(admin, "title", info.name), items = items }:show(admin, 60)
end

hl.command{ name = "th_teleportmenu", right = "slay", places = { "chat", "console" },
  help = "Teleport players from a menu.", run = function(admin)
    hl.player_menu{ title = hl.t(admin, "who"), players = { alive = true },
      on_select = function(by, target) show(by, target, hl.userid(target)) end }:show(admin, 30)
    return true
  end }
