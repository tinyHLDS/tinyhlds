-- Change the map, or start a vote on maps, from a menu. The choice runs the admin command,
-- so rights are checked again.

hl.plugin{ name = "Map menus", version = "1.0", author = "th" }

local cfg = hl.config{
  maps = { default = {}, type = "list", help = "Maps of the menus; empty: the map cycle." },
}

local MAX_VOTE = 4

local function maps()
  local out, seen = {}, {}
  local function add(map)
    if not seen[map] and hl.is_map_valid(map) then
      seen[map] = true
      out[#out + 1] = map
    end
  end
  if #cfg.maps > 0 then
    for _, map in ipairs(cfg.maps) do add(map) end
  else
    for _, entry in ipairs(hl.map_cycle()) do add(entry.map) end
  end
  return out
end

hl.command{ name = "th_mapmenu", right = "map", places = { "chat", "console" },
  help = "Change the map from a menu.", run = function(admin)
    local items = {}
    for _, map in ipairs(maps()) do
      items[#items + 1] = { text = map, right = "map",
        on_select = function(by) hl.fake_command(by, "th_map", map) end }
    end
    hl.menu{ title = hl.t(admin, "change"), items = items }:show(admin, 30)
    return true
  end }

local function vote_menu(admin, picked, page)
  local items = { { text = hl.t(admin, "start", #picked), right = "vote",
    on_select = function(by)
      if #picked == 0 then return vote_menu(by, picked) end
      hl.fake_command(by, "th_votemap", unpack(picked))
    end } }
  for _, map in ipairs(maps()) do
    local marked
    for i, other in ipairs(picked) do
      if other == map then marked = i end
    end
    items[#items + 1] = { text = marked and map .. " *" or map, right = "vote",
      on_select = function(by, _, index)
        if marked then
          table.remove(picked, marked)
        elseif #picked < MAX_VOTE then
          picked[#picked + 1] = map
        end
        vote_menu(by, picked, math.ceil(index / 7))
      end }
  end
  hl.menu{ title = hl.t(admin, "vote"), items = items }:show(admin, 60, page)
end

hl.command{ name = "th_votemapmenu", right = "vote", places = { "chat", "console" },
  help = "Vote on maps chosen from a menu.", run = function(admin)
    vote_menu(admin, {})
    return true
  end }
