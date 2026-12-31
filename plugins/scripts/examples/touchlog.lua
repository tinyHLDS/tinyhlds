-- Counts touches per entity class, the same as plugins/example-touchlog. A touch counts
-- under the class of the entity that was touched. `say /touchstats` answers with one
-- chat line per class: "<class> <count>", in name order.

local counts = {}

hl.on_touch(function(touched, other)
  local class = hl.classname(touched)
  counts[class] = (counts[class] or 0) + 1
end)

hl.on_command("touchstats", function(ent, args)
  local classes = {}
  for class in pairs(counts) do
    classes[#classes + 1] = class
  end
  table.sort(classes)
  for _, class in ipairs(classes) do
    hl.say(ent, class .. " " .. counts[class])
  end
  return true
end)
