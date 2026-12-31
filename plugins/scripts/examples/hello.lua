-- /hellolua: answers the player with a chat line that counts the player's uses this map.
-- The same behaviour as plugins/example-hello, except two differences: the command is
-- /hellolua, so that both can be loaded at once, and the script API
-- has no edict serial, so an edict that is freed and reused keeps its count until the
-- next map. The native plugin keys its counts by edict and serial and does not.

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
