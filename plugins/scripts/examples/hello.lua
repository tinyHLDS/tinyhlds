-- /hellolua: answers the player with a chat line that counts the player's uses this map.
-- The count belongs to the player's number, so whoever takes a freed number goes on from its
-- count until the next map.

local uses = {}

hl.on_map_start(function()
  uses = {}
end)

hl.on_command("hellolua", function(ent, args)
  local n = (uses[ent] or 0) + 1
  uses[ent] = n
  hl.say(ent, "hello, that is your " .. n .. " use of /hellolua this map")
  return true
end)
