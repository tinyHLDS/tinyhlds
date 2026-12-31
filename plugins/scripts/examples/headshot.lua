-- Only headshots hurt: every other hit of a bullet or a knife does no damage.
local HITGROUP_HEAD = 1

hl.on_trace_attack(function(victim, attacker, damage, x, y, z, hitgroup, bits)
  if hl.classname(victim) == "player" and hitgroup ~= HITGROUP_HEAD then
    return hl.BLOCK
  end
end)
