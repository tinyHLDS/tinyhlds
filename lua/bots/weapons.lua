--- The weapons of a bot: what it holds, when it reloads and when it screws the silencer on.

local bots = ...

local cx, me, body, host, answer = bots.cx, bots.me, bots.body, bots.host, bots.answer
local Mind = bots.Mind
local f32 = bots.f32

local WEAPON_HEGRENADE, WEAPON_USP, WEAPON_AWP, WEAPON_M249 = 4, 16, 18, 20
local WEAPON_M4A1, WEAPON_KNIFE = 22, 29

-- The constants that are floats in the original.
local LOW_SKILL, SILENCER_SKILL, RELOAD_RATIO = f32(0.4), f32(0.7), f32(0.6)

function Mind:is_using_sniper_rifle()
    return me.weapon_class == bots.CLASS_SNIPER_RIFLE
end

function Mind:is_using_awp()
    return me.weapon == WEAPON_AWP
end

function Mind:is_using_shotgun()
    return me.weapon_class == bots.CLASS_SHOTGUN
end

function Mind:is_using_machinegun()
    return me.weapon == WEAPON_M249
end

function Mind:is_using_scope()
    return me.fov < 90
end

function Mind:is_using_knife()
    return me.weapon == WEAPON_KNIFE
end

function Mind:is_using_pistol()
    return me.weapon_class == bots.CLASS_PISTOL
end

function Mind:is_using_grenade()
    return me.weapon_class == bots.CLASS_GRENADE and me.weapon ~= bots.WEAPON_C4
end
bots.WEAPON_C4 = 6

function Mind:is_using_he_grenade()
    return me.weapon == WEAPON_HEGRENADE
end

--- Returns false when the bot has none that it would throw.
function Mind:equip_grenade(no_smoke)
    -- snipers don't use grenades
    if me.is_sniper then
        return false
    end
    return self:is_using_grenade() or (me.has_grenade and host.equip_grenade(cx, no_smoke))
end

function Mind:reload_check()
    -- don't bother to reload if there are no enemies left
    if me.enemies_remaining == 0 or self.state == bots.DEFUSE or me.is_weapon_reloading then
        return
    end
    local is_empty = me.weapon_clip == 0 and me.weapon ~= 0
    local is_fighting = me.skill > 0.5 and body.is_attacking
    if is_empty then
        -- if we are fighting with a primary weapon, switch to our pistol instead of reloading
        if is_fighting and not self:is_using_pistol() and not me.pistol_empty then
            host.equip_pistol(cx)
            return
        end
    elseif is_fighting or not (self:since_enemy() > 3 and me.ammo_ratio <= RELOAD_RATIO) then
        return
    end
    -- don't reload the AWP until it is totally out of ammo
    if me.weapon == WEAPON_AWP and not is_empty then
        return
    end
    self:reload()
    -- move to cover to reload if there are enemies nearby
    -- avoid enemies while reloading (above 0.75 skill always hide to reload)
    if
        self:nearby_enemy_count() ~= 0
        and self.state ~= bots.HIDE
        and host.random_float(cx, 0, 100) < f32(25 + 100 * me.skill)
        and self:since_enemy() < 5
    then
        self:retreat_to_reload()
    end
end

--- The FIXES side: a skilled bot always wants the silencer.
function Mind:silencer_check()
    if me.weapon ~= WEAPON_M4A1 and me.weapon ~= WEAPON_USP then
        return
    end
    if
        self.state == bots.DEFUSE
        or me.is_weapon_reloading
        or body.is_attacking
        or self:since_enemy() < 3.5
    then
        return
    end
    -- don't touch the silencer if there are enemies nearby
    if self:nearby_enemy_count() ~= 0 then
        return
    end
    if me.next_secondary_attack >= me.time then
        return
    end
    local wants = me.prefers_silencer or me.skill > SILENCER_SKILL
    if me.is_silencer_on ~= wants and not me.has_shield then
        self:print(me.is_silencer_on and "Unequipping silencer!\n" or "Equipping silencer!\n")
        host.weapon_secondary_attack(cx)
    end
end

--- Look at the target; the grenade goes when the bot looks there, or in three seconds.
function Mind:throw_grenade(x, y, z)
    if self:is_using_grenade() and not self.is_waiting_to_toss then
        self:set_look_at(x, y, z, bots.PRIORITY_UNINTERRUPTABLE, 3, false, 1)
        self.is_waiting_to_toss = true
        self.toss_timer = bots.start_timer(3)
    end
end

--- The changes of weapon in CCSBot::Update.
function Mind:update_weapons()
    if
        self:is_end_of_safe_time()
        and self:is_using_grenade()
        and (self:is_well_past_safe() or not self:is_using_he_grenade())
        and not self.is_waiting_to_toss
    then
        if host.grenade_toss_target(cx, self.path_index, self.path_length) then
            self:throw_grenade(answer.x, answer.y, answer.z)
        end
    end
    if self:is_using_grenade() then
        local do_toss = self.is_waiting_to_toss
            and (bots.is_elapsed(self.toss_timer) or self.look_state == bots.LOOK_AT)
        if do_toss then
            self:clear_primary_attack()
            self.is_waiting_to_toss = false
        else
            self:primary_attack()
        end
    else
        self.is_waiting_to_toss = false
    end
    -- bots with low skill cannot switch weapons underwater
    if me.water_level == 3 and me.skill > LOW_SKILL and not me.fires_under_water then
        host.equip_best_weapon(cx, true)
    end
    if self.state == bots.HUNT and self:is_well_past_safe() and self:is_using_grenade() then
        host.equip_best_weapon(cx, true)
    end
    if not self:is_safe() then
        -- check if our weapon is totally out of ammo
        if not self:is_using_grenade() and me.is_out_of_ammo then
            host.equip_best_weapon(cx, false)
        end
        -- or if we no longer feel "safe", equip our weapon
        if self:is_using_knife() and self.state ~= bots.ESCAPE_FROM_BOMB then
            host.equip_best_weapon(cx, false)
        end
    end
    -- if we switched to our pistol during combat, switch back to our primary weapon
    if
        self:is_using_pistol()
        and not me.is_weapon_reloading
        and not me.primary_empty
        and self:since_enemy() > 5
    then
        host.equip_best_weapon(cx, false)
    end
    self:reload_check()
    self:silencer_check()
end
