--- BuyState: what a bot buys when the round starts.

local bots = ...

local cx, me, host = bots.cx, bots.me, bots.host
local Mind = bots.Mind
local f32 = bots.f32
local band = bit.band
local random_float, random_long = host.random_float, host.random_long

local PISTOL_SLOT = 2
local WEAPON_USP, WEAPON_GLOCK18, WEAPON_SHIELDGUN = 16, 17, 99
local BUY_INTERVAL = f32(0.2)
local A_THIRD = f32(33.3)
--- BOT_HARD
local HARD = 2

local SHOTGUN, SMG = bots.CLASS_SHOTGUN, bots.CLASS_SUB_MACHINE_GUN
local RIFLE, SNIPER, MACHINE_GUN = bots.CLASS_RIFLE, bots.CLASS_SNIPER_RIFLE, bots.CLASS_MACHINE_GUN

local function gun(class, preferred, alias)
    return { class = class, preferred = preferred, alias = alias }
end

--- primaryWeaponBuyInfoT, and primaryWeaponBuyInfoCT. More challenging bots prefer some of them.
local PRIMARY = {
    {
        gun(SHOTGUN, false, "m3"),
        gun(SHOTGUN, false, "xm1014"),
        gun(SMG, false, "mac10"),
        gun(SMG, false, "mp5"),
        gun(SMG, false, "ump45"),
        gun(SMG, false, "p90"),
        gun(RIFLE, true, "galil"),
        gun(RIFLE, true, "ak47"),
        gun(SNIPER, false, "scout"),
        gun(RIFLE, true, "sg552"),
        gun(SNIPER, true, "awp"),
        gun(SNIPER, true, "g3sg1"),
        gun(MACHINE_GUN, false, "m249"),
    },
    {
        gun(SHOTGUN, false, "m3"),
        gun(SHOTGUN, false, "xm1014"),
        gun(SMG, false, "tmp"),
        gun(SMG, false, "mp5"),
        gun(SMG, false, "ump45"),
        gun(SMG, false, "p90"),
        gun(RIFLE, true, "famas"),
        gun(SNIPER, false, "scout"),
        gun(RIFLE, true, "m4a1"),
        gun(RIFLE, false, "aug"),
        gun(SNIPER, true, "sg550"),
        gun(SNIPER, true, "awp"),
        gun(MACHINE_GUN, false, "m249"),
    },
}

--- secondaryWeaponBuyInfoT, and secondaryWeaponBuyInfoCT.
local PISTOLS = { { "p228", "deagle", "elites" }, { "p228", "deagle", "fn57" } }

--- WeaponIDToAlias, and GetWeaponType: a weapon in none of the tables above is allowed whatever the
--- cvars say.
local ALIASES = {
    [0] = "none", "p228", "???", "scout", "hegren", "xm1014", "c4", "mac10", "aug", "sgren",
    "elites", "fn57", "ump45", "sg550", "galil", "famas", "usp", "glock", "awp", "mp5", "m249",
    "m3", "m4a1", "tmp", "g3sg1", "flash", "deagle", "sg552", "ak47", "knife", "p90",
}
local CLASSES = { p228 = bots.CLASS_PISTOL, deagle = bots.CLASS_PISTOL }
CLASSES.elites, CLASSES.fn57 = bots.CLASS_PISTOL, bots.CLASS_PISTOL
for _, guns in ipairs(PRIMARY) do
    for _, weapon in ipairs(guns) do
        CLASSES[weapon.alias] = weapon.class
    end
end

--- Whether a chance of `percent` in a hundred comes true.
local function chance(percent)
    return random_float(cx, 0, 100) < percent
end

--- Whether the bot goes for another pistol than the one its team starts with.
local function wants_pistol()
    local pistol = host.weapon_in_slot(cx, PISTOL_SLOT)
    if pistol == 0 then
        -- we dont have a pistol - buy one
        return true
    end
    if pistol ~= (me.team == bots.CT and WEAPON_USP or WEAPON_GLOCK18) then
        return false
    end
    -- if everything other than pistols is disallowed, or we're low on cash, buy a pistol
    if host.allows_only_pistols(cx) or me.account < 1000 then
        return chance(75)
    end
    return chance(A_THIRD)
end

local buy = bots.states[bots.BUY]
buy.name = "Buy"

function buy.enter(mind)
    mind.buy_retries, mind.preference_retries, mind.preference_index = 0, 0, 0
    mind.done_buying, mind.is_initial_delay = false, true
    -- this will force us to stop holding live grenade
    host.equip_best_weapon(cx, false)

    mind.buys_defuse_kit, mind.buys_shield = false, false
    if me.team == bots.CT then
        -- CT's sometimes buy defuse kits in the bomb scenario
        if me.scenario == bots.DEFUSE_BOMB then
            mind.buys_defuse_kit = chance(50)
        end
        -- determine if we want a tactical shield
        if not me.has_primary and host.allows_shield(cx) and me.account > 2500 then
            mind.buys_shield = chance(me.account < 4000 and A_THIRD or 10)
        end
    end
    mind.buys_grenade = host.allows(cx, bots.CLASS_GRENADE) and chance(A_THIRD)
    mind.buys_pistol = host.allows(cx, bots.CLASS_PISTOL) and wants_pistol()
end

--- Tries the next weapon that the profile asks for. Returns false when the bot should buy
--- anything else instead.
local function buy_preferred(mind)
    -- need to retry because sometimes first buy fails??
    if mind.preference_retries >= 2 then
        -- try to buy next preferred weapon
        mind.preference_index = mind.preference_index + 1
        mind.preference_retries = 0
        return true
    end
    local id = host.preference(cx, mind.preference_index)
    -- don't buy it again if we still have one from last round
    if (me.weapon ~= 0 and me.weapon == id) or (me.has_shield and id == WEAPON_SHIELDGUN) then
        mind.preference_index = 9999
        return true
    end
    local alias, is_allowed
    if id == WEAPON_SHIELDGUN then
        alias, is_allowed = "shield", host.allows_shield(cx)
    else
        alias = ALIASES[id]
        local class = CLASSES[alias]
        is_allowed = class == nil or host.allows(cx, class)
    end
    if is_allowed then
        host.buy(cx, alias)
        if me.is_watched then
            host.print(cx, "Tried to buy preferred weapon " .. alias .. ".\n")
        end
    end
    mind.preference_retries = mind.preference_retries + 1
    return is_allowed
end

--- Buys a shield, or any primary weapon that is allowed.
local function buy_primary(mind)
    if mind.buys_shield then
        host.buy(cx, "shield")
        mind:print("Tried to buy a shield.\n")
        return
    end
    -- dont choose sniper rifles as often
    local wants_sniper = chance(50)
    local stock, preferred = {}, {}
    for _, weapon in ipairs(PRIMARY[me.team == bots.TERRORIST and 1 or 2]) do
        if host.allows(cx, weapon.class) and (weapon.class ~= SNIPER or wants_sniper) then
            stock[#stock + 1] = weapon
            if weapon.preferred then
                preferred[#preferred + 1] = weapon
            end
        end
    end
    if #stock == 0 then
        return
    end
    -- on hard difficulty levels, bots try to buy preferred weapons on the first pass
    if mind.buy_retries == 0 and host.difficulty(cx) >= HARD and #preferred > 0 then
        stock = preferred
    end
    local weapon = stock[random_long(cx, 0, #stock - 1) + 1]
    host.buy(cx, weapon.alias)
    if me.is_watched then
        host.print(cx, "Tried to buy " .. weapon.alias .. ".\n")
    end
end

--- Buys what goes with the weapon.
local function buy_equipment(mind)
    if me.has_primary then
        host.buy(cx, "primammo")
    end
    -- buy armor last, to make sure we bought a weapon first
    host.buy(cx, "vesthelm")
    host.buy(cx, "vest")

    if host.allows(cx, bots.CLASS_PISTOL) then
        if mind.buys_pistol then
            -- pistols - if we have no preferred pistol, buy at random
            if not host.has_pistol_preference(cx) then
                local which = random_long(cx, 0, 2)
                host.buy(cx, PISTOLS[me.team == bots.TERRORIST and 1 or 2][which + 1])
            end
            -- only buy one pistol
            mind.buys_pistol = false
        end
        host.buy(cx, "secammo")
    end

    -- buy a grenade if we wish, and we don't already have one
    if mind.buys_grenade and not me.has_grenade then
        -- only allow Flashbangs if everyone on the team is a bot
        -- (dont want to blind our friendly humans)
        local all_bots = host.is_team_all_bots(cx)
        local roll = random_float(cx, 0, 100)
        if roll < 10 then
            host.buy(cx, "sgren")
        elseif all_bots and roll < 35 then
            host.buy(cx, "flash")
        else
            host.buy(cx, "hegren")
        end
    end
    if mind.buys_defuse_kit then
        host.buy(cx, "defuser")
    end
    mind.done_buying = true
end

function buy.update(mind)
    if not me.has_mesh then
        return
    end
    local since = me.time - mind.state_timestamp
    -- apparently we cant buy things in the first few seconds, so wait a bit
    if mind.is_initial_delay then
        if since < 2 then
            return
        end
        mind.is_initial_delay = false
    end
    if mind.done_buying then
        if me.is_freeze_period then
            -- make sure we're locked and loaded
            host.equip_best_weapon(cx, true)
            mind:reload()
            mind:reset_stuck_monitor()
            return
        end
        mind:idle()
        return
    end
    -- is the bot spawned outside of a buy zone?
    if band(me.signal_state, bots.SIGNAL_BUY) == 0 then
        mind.done_buying = true
        host.spawned_outside_buy_zone(cx)
        return
    end
    if since <= BUY_INTERVAL then
        return
    end
    mind.state_timestamp = me.time
    local has_preference = mind.preference_index < host.preference_count(cx)
    if has_preference and buy_preferred(mind) then
        return
    end
    -- if we have no preferred primary weapon (or everything we want is disallowed), buy at random
    if not me.has_primary then
        buy_primary(mind)
    end
    -- If we now have a weapon, or have tried for too long, we're done
    local is_done = me.has_primary
    if not is_done then
        is_done = mind.buy_retries > 5
        mind.buy_retries = mind.buy_retries + 1
    end
    if is_done then
        buy_equipment(mind)
    end
end

function buy.exit(mind)
    mind:reset_stuck_monitor()
    host.equip_best_weapon(cx, false)
end
