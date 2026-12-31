-- Reserved slots: the last places of the server are kept for those with the right.

hl.plugin{ name = "Reserved slots", version = "1.0", author = "th" }

local cfg = hl.config{
  reservation = { default = 0, min = 0, max = 31, help = "Reserved slots." },
  hideslots = { default = false, help = "Do not show the reserved slots in server lists." },
}
local reservation = hl.cvar{ name = "th_reservation", default = cfg.reservation, min = 0,
  max = 31, protected = true, help = "Reserved slots." }
local hideslots = hl.cvar{ name = "th_hideslots", default = cfg.hideslots and 1 or 0, min = 0,
  max = 1, help = "Do not show the reserved slots in server lists." }

-- Whoever holds one of these is never put out.
local KEEP = { "slots", "immunity", "kick", "ban", "rcon", "config" }

local shown = false
local function show()
  local reserved, hide = reservation:number(), hideslots:number() ~= 0
  if reserved > 0 and hide then
    shown = hl.set_cvar("sv_visiblemaxplayers", math.max(1, hl.max_clients() - reserved))
  elseif shown then
    hl.set_cvar("sv_visiblemaxplayers", -1)
    shown = false
  end
end

hl.on_configs_loaded(show)
hl.add_cvar_listener("th_reservation", show)
hl.add_cvar_listener("th_hideslots", show)

hl.on_post_client_connect(function(player)
  if reservation:number() <= 0 then return end
  local info = hl.player_info(player)
  if not info then return end
  local userid = info.userid
  -- At the next frame: the client is complete then.
  hl.timer(0, function()
    local now = hl.player_info(player)
    if not now or now.userid ~= userid or now.bot then return end
    if #hl.players{ connecting = true } <= hl.max_clients() - reservation:number() then return end
    for _, right in ipairs(KEEP) do
      if hl.has_right(player, right) then return end
    end
    hl.log_admin(0, 'refuse "%s": the slot is reserved', now.name)
    hl.drop_client(player, hl.t(player, "reserved"))
  end)
end)
