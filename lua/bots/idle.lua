--- IdleState: a bot that chooses what to do next.

local bots = ...

local cx, me, body, host, answer = bots.cx, bots.me, bots.body, bots.host, bots.answer
local f32 = bots.f32
local random_float = host.random_float
local random_area_near_zone = bots.random_area_near_zone

--- How often a sniper of the defending and of the attacking side looks for a place to hide.
local DEFENSE_SNIPER_CAMP_CHANCE, OFFENSE_SNIPER_CAMP_CHANCE = 75, 10
--- Skill above which a bot runs with its knife in the safe time.
local KNIFE_SKILL = f32(0.33)
local SNIPER_HIDE_RANGE = 2000
local RESCUER_HUNT_CHANCE = f32(33.3)
--- How long into the round a bot still goes to any zone, and not to the closest one.
local EARLY_TIME = 20
--- The way of `host.travel_distance` that only counts the length.
local SHORTEST_PATH = 2

local idle = bots.states[bots.IDLE]
idle.name = "Idle"

function idle.enter(mind)
    mind:destroy_path()
    mind:set_enemy(0)
    -- lurking death
    if mind:is_using_knife() and mind:is_well_past_safe() and not mind:is_hurrying() then
        mind:walk()
    end
    -- Since Idle assigns tasks, we assume that coming back to Idle means our task is complete
    mind.task = bots.TASK_SEEK_AND_DESTROY
    mind:set_disposition(bots.ENGAGE_AND_INVESTIGATE)
end

--- The chance of something that the morale of the bot decides: the lower, the more likely.
local function wants_to_guard()
    return random_float(cx, 0, 100) < f32(-34 * me.morale)
end

--- A sniper of the attacking side sometimes hides where it is.
local function snipe_here(mind)
    if
        me.friends_remaining > 0
        and me.is_sniper
        and random_float(cx, 0, 100) < OFFENSE_SNIPER_CAMP_CHANCE
    then
        mind.task = bots.TASK_MOVE_TO_SNIPER_SPOT
        mind:hide(body.last_known_area, random_float(cx, 10, 30), SNIPER_HIDE_RANGE)
        mind:set_disposition(bots.OPPORTUNITY_FIRE)
        mind:print("Sniping!\n")
        return true
    end
    return false
end

--- Whether a sniper of the defending side looks for a place to hide.
local function wants_to_snipe()
    return me.is_sniper and random_float(cx, 0, 100) <= DEFENSE_SNIPER_CAMP_CHANCE
end

--- Goes to an area to guard what is there. Returns false without an area.
local function guard_area(mind, task, area, range)
    if area == 0 then
        return false
    end
    mind.task = task
    mind:hide(area, -1, range)
    mind:set_disposition(bots.OPPORTUNITY_FIRE)
    return true
end

--- A sniper of the defending side goes to a place near a zone.
local function snipe_at_zone(mind, name)
    if not wants_to_snipe() then
        return false
    end
    local area = random_area_near_zone()
    if area ~= 0 then
        mind:print("Sniping near ", name, "\n")
    end
    return guard_area(mind, bots.TASK_MOVE_TO_SNIPER_SPOT, area, SNIPER_HIDE_RANGE)
end

--- Goes to a random point in a zone. Returns false when there is none.
local function go_into_zone(mind, zone, task, runs)
    if zone < 0 or not host.random_position_in_zone(cx, zone) then
        return false
    end
    mind.task = task
    if runs then
        mind:run()
    end
    mind:move_to(answer.x, answer.y, answer.z)
    return true
end

--- Runs to an escape zone, in the first seconds of the round to any of them.
local function run_to_escape_zone(mind, task)
    -- if early in round, pick a random zone, otherwise pick closest zone
    local is_early = me.round_time < EARLY_TIME
    local zone = is_early and host.random_zone(cx) or host.closest_zone(cx, false)
    return go_into_zone(mind, zone, task, true)
end

--- Each of these gives a bot something to do for its scenario. Returns false if it can hunt.

--- The bomb ticks: a Terrorist guards it, or looks for it first.
local function guard_planted_bomb(mind)
    local site = me.planted_site
    if site < 0 then
        -- ask our teammates where the bomb is
        mind:request_bomb_location()
        -- we don't know where the bomb is - search the bombsites
        return go_into_zone(mind, host.next_site_to_search(cx), bots.TASK_FIND_TICKING_BOMB)
    end
    if not host.zone_center(cx, site) then
        return false
    end
    -- guard the bomb
    mind.task = bots.TASK_GUARD_TICKING_BOMB
    local x, y, z = answer.x, answer.y, answer.z
    if host.random_hiding_spot(cx, x, y, z) then
        mind:hide_at(answer.x, answer.y, answer.z)
    else
        mind:hide(host.nearest_area_to(cx, x, y, z))
    end
    return true
end

local function defuse_bomb_terrorist(mind)
    if me.knows_bomb_planted then
        return guard_planted_bomb(mind)
    end
    if me.has_c4 then
        -- if we're at a bomb site, plant the bomb
        if mind:is_at_bombsite() then
            mind:plant_bomb()
            mind:planting_the_bomb(mind:place())
            return true
        end
        -- move to the closest bomb site
        return me.is_time_to_plant
            and go_into_zone(mind, host.closest_zone(cx, false), bots.TASK_PLANT_BOMB, true)
    end
    -- at the start of the round, we may decide to defend "initial encounter" areas
    -- where we will first meet the enemy rush
    if snipe_here(mind) then
        return true
    end
    -- if bomb is on the ground, fetch it, or guard it if we are a rogue
    if mind:notice_loose_bomb() then
        mind:fetch_bomb()
        return true
    end
    -- The original asks for the planted bomb, which this bot does not know of. The question may
    -- draw a random number.
    mind:rogue()
    return false
end

--- The place of the bomb is known: defuse it, or guard it for who does.
local function attend_known_bomb(mind)
    local area = host.area_at(cx, answer.x, answer.y, answer.z)
    if me.bomb_defuser ~= 0 then
        -- rogues hunt
        if mind:rogue() then
            return false
        end
        -- someone is already defusing the bomb, guard them
        mind.task = bots.TASK_GUARD_BOMB_DEFUSER
        mind:hide(area)
    elseif mind:is_doing_scenario() then
        -- move to the bomb and defuse it
        mind.task = bots.TASK_DEFUSE_BOMB
        mind:set_disposition(bots.OPPORTUNITY_FIRE)
        host.bomb_position(cx)
        mind:move_to(answer.x, answer.y, answer.z)
    else
        -- we're not allowed to defuse, guard the bomb zone
        mind.task = bots.TASK_GUARD_BOMB_ZONE
        mind:hide(area)
        mind:set_disposition(bots.OPPORTUNITY_FIRE)
    end
    return true
end

--- We know which bombsite, but not exactly where the bomb is: go there.
local function attend_known_site(mind)
    if not host.zone_center(cx, me.planted_site) then
        return false
    end
    local x, y, z = answer.x, answer.y, answer.z
    if mind:is_doing_scenario() then
        mind.task = bots.TASK_DEFUSE_BOMB
        mind:move_to(x, y, z)
    else
        -- we're not allowed to defuse, guard the bomb zone
        mind.task = bots.TASK_GUARD_BOMB_ZONE
        mind:hide(host.area_at(cx, x, y, z))
    end
    mind:set_disposition(bots.OPPORTUNITY_FIRE)
    return true
end

--- The bombsite that the bot searches next: the closest one, unless all of them are far.
local function site_to_search()
    local closest, shortest = -1, f32(9999999.9)
    for zone = 0, host.zone_count(cx) - 1 do
        -- don't check bombsites that have been cleared
        if host.zone_area(cx, zone) ~= 0 and not host.is_site_clear(cx, zone) then
            host.zone_center(cx, zone)
            local area = host.nearest_area_to(cx, answer.x, answer.y, answer.z)
            -- Travel time is the shortest path, as the original asks for it.
            local distance = host.travel_distance(cx, area, SHORTEST_PATH)
            if distance >= 0 and distance < shortest then
                closest, shortest = zone, f32(distance)
            end
        end
    end
    -- if the closest is far, pick one at random, so not all of us go to the same one
    if closest >= 0 and shortest <= 2000 then
        return closest
    end
    return host.next_site_to_search(cx)
end

local function look_for_planted_bomb(mind)
    if host.bomb_position(cx) then
        return attend_known_bomb(mind)
    elseif me.planted_site >= 0 then
        return attend_known_site(mind)
    end
    return go_into_zone(mind, site_to_search(), bots.TASK_FIND_TICKING_BOMB)
end

--- A sniper of the defending side goes near the loose bomb, or else near a bombsite.
local function snipe_for_bomb(mind)
    if not me.knows_loose_bomb then
        return snipe_at_zone(mind, "bombsite")
    elseif not wants_to_snipe() then
        return false
    end
    local area = 0
    if host.bomb_position(cx) then
        area = host.nearest_area_to(cx, answer.x, answer.y, answer.z)
    end
    if area ~= 0 then
        mind:print("Sniping near loose bomb\n")
    end
    return guard_area(mind, bots.TASK_MOVE_TO_SNIPER_SPOT, area, SNIPER_HIDE_RANGE)
end

local function defuse_bomb_ct(mind)
    if me.knows_bomb_planted and look_for_planted_bomb(mind) then
        return true
    end
    if snipe_for_bomb(mind) then
        return true
    end
    -- rogues just hunt, unless they want to snipe
    -- if the whole team has decided to rush, hunt
    -- if we know the bomb is dropped, hunt for enemies and the loose bomb
    if mind:rogue() or me.is_defense_rushing or me.knows_loose_bomb then
        return false
    end
    -- the lower our morale gets, the more we want to camp the bomb zones
    -- only decide to camp at the start of the round, or if we haven't seen anything for a long
    -- time
    if not (mind:is_safe() or mind:has_not_seen_enemy_for_long()) or not wants_to_guard() then
        return false
    end
    local area = random_area_near_zone()
    if area == 0 then
        return false
    end
    mind:print("I'm guarding a bombsite\n")
    mind:announce_plan("GoingToDefendBombsite", host.place_of_area(cx, area))
    return guard_area(mind, bots.TASK_GUARD_BOMB_ZONE, area, 500 + 100 * (me.morale + 3))
end

--- A bot of the defending side sometimes guards an escape zone.
local function guard_escape_zone(mind, task)
    -- the lower our morale gets, the more we want to camp the escape zones
    if not wants_to_guard() then
        return false
    end
    local area = random_area_near_zone()
    if area ~= 0 then
        mind:print("I'm guarding an escape zone\n")
    end
    return guard_area(mind, task, area, 750 + 250 * (me.morale + 3))
end

local function escort_vip_terrorist(mind)
    if snipe_at_zone(mind, "escape zone") then
        return true
    end
    -- rogues just hunt, unless they want to snipe
    -- if the whole team has decided to rush, hunt
    return not (mind:rogue() or me.is_defense_rushing)
        and guard_escape_zone(mind, bots.TASK_GUARD_VIP_ESCAPE_ZONE)
end

local function escort_vip_ct(mind)
    if me.is_vip then
        if not run_to_escape_zone(mind, bots.TASK_VIP_ESCAPE) then
            return false
        end
        -- tell team to follow
        if me.friends_remaining ~= 0 and host.radio_message_interval(cx, bots.RADIO_FOLLOW_ME) > 30 then
            host.send_radio_message(cx, bots.RADIO_FOLLOW_ME)
        end
        return true
    end
    return snipe_here(mind)
end

--- decide if we want to camp the hostages
local function wants_to_camp_hostages(mind)
    if mind:is_safe() then
        return true
    elseif host.were_hostages_taken(cx) or host.are_hostages_being_rescued(cx) then
        return false
    end
    -- later in the round, the chance of camping the hostages is lower
    -- One rounding: IdleState::OnUpdate at 0x11a7c5 keeps the elapsed time on the x87 stack.
    local elapsed = me.time - me.round_start
    return random_float(cx, 0, 100) > f32(100 * (elapsed - me.safe_time) / 120)
end

--- The area of a random free hostage, if the bot wants to camp there, or 0.
local function hostage_area(camps)
    if host.random_free_hostage(cx) and camps then
        return host.nearest_area_to(cx, answer.x, answer.y, answer.z)
    end
    return 0
end

local function rescue_hostages_terrorist(mind)
    local camps = wants_to_camp_hostages(mind)
    if wants_to_snipe() then
        local task = bots.TASK_MOVE_TO_SNIPER_SPOT
        local area = hostage_area(camps)
        if area ~= 0 then
            mind:print("Sniping near hostages\n")
            return guard_area(mind, task, area, SNIPER_HIDE_RANGE)
        elseif mind:guard_random_zone(SNIPER_HIDE_RANGE) then
            -- camp the escape zone(s)
            mind.task = task
            mind:print("Sniping near a rescue zone\n")
            mind:set_disposition(bots.OPPORTUNITY_FIRE)
            return true
        end
    end
    -- if safe time is up, and we stumble across a hostage, guard it
    if not mind:is_safe() and not mind:rogue() and mind:guard_visible_hostage() then
        return true
    end
    -- decide if we want to hunt, or guard
    -- rogues just hunt, unless they want to snipe
    -- if the whole team has decided to rush, hunt
    if
        me.friends_remaining > 0
        and (
            mind:rogue()
            or me.is_defense_rushing
            or random_float(cx, 0, 100) < f32(70 + 25 * me.morale)
        )
    then
        return false
    end
    -- decide whether to camp the hostages or the escape zones
    local area = hostage_area(camps)
    if area ~= 0 then
        mind:print("I'm guarding hostages\n")
        guard_area(mind, bots.TASK_GUARD_HOSTAGES, area, 750 + 250 * (me.morale + 3))
        if random_float(cx, 0, 100) < 50 then
            mind:guarding_hostages(host.place_of_area(cx, area), true)
        end
        return true
    end
    if mind:guard_random_zone() then
        mind.task = bots.TASK_GUARD_HOSTAGE_RESCUE_ZONE
        mind:print("I'm guarding a rescue zone\n")
        mind:set_disposition(bots.OPPORTUNITY_FIRE)
        mind:guarding_hostage_escape_zone(true)
        return true
    end
    return false
end

--- Goes to the rescue zone with the hostages that follow.
local function rescue(mind, zone, text)
    if zone < 0 or not host.random_position_in_zone(cx, zone) then
        return false
    end
    mind.task = bots.TASK_RESCUE_HOSTAGES
    mind:run()
    mind:set_disposition(bots.SELF_DEFENSE)
    mind:move_to(answer.x, answer.y, answer.z)
    mind:print(text)
    return true
end

--- Whether it is further to the hostage than to the rescue zone.
local function is_zone_closer(zone, x, y, z)
    local to_zone = f32(host.travel_distance(cx, host.zone_area(cx, zone), bots.FASTEST_ROUTE))
    local area = host.nearest_area_to(cx, x, y, z)
    local to_hostage = f32(host.travel_distance(cx, area, bots.FASTEST_ROUTE))
    return to_hostage < 0 or to_zone < to_hostage
end

local function rescue_hostages_ct(mind)
    if body.escort_count == 0 then
        if snipe_here(mind) then
            return true
        end
        -- rogues just hunt, and so does a bot now and then
        if
            me.friends_remaining > 0
            and (mind:rogue() or random_float(cx, 0, 100) < RESCUER_HUNT_CHANCE)
        then
            return false
        end
    end
    -- look for free hostages - CT's have radar so they know where hostages are at all times
    local hostage = host.nearest_free_hostage(cx)
    local x, y, z
    if hostage ~= 0 and not host.position_of(cx, hostage) then
        hostage = 0
    elseif hostage ~= 0 then
        x, y, z = answer.x, answer.y, answer.z
    end
    -- if we are not allowed to do the scenario, guard the hostages to clear the area for the
    -- human(s)
    if not mind:is_doing_scenario() then
        local area = hostage ~= 0 and host.nearest_area_to(cx, x, y, z) or 0
        if area == 0 then
            return false
        end
        mind.task = bots.TASK_GUARD_HOSTAGES
        mind:hide(area)
        mind:print("I'm securing the hostages for a human to rescue\n")
        return true
    end
    -- if we are escorting hostages, see how far away the rescue zone is
    local zone = -1
    if body.escort_count > 0 then
        zone = host.closest_zone(cx, true)
    end
    if hostage ~= 0 and (zone < 0 or not is_zone_closer(zone, x, y, z)) then
        -- go get him
        mind.task = bots.TASK_COLLECT_HOSTAGES
        mind:run()
        mind.goal_entity = hostage
        -- reset wait for hostage patience timers
        mind.is_waiting_for_hostage, mind.inhibit_wait_timer = false, -1
        mind:move_to(x, y, z)
        mind:print("I'm collecting hostages\n")
        return true
    end
    -- no more free hostages, or they are too far: rescue the ones we have
    if not rescue(mind, zone, "I'm rescuing hostages\n") then
        return false
    end
    mind:escorting_hostages()
    return true
end

local function escape_terrorist(mind)
    return run_to_escape_zone(mind, mind.task) or snipe_here(mind)
end

local function escape_ct(mind)
    if snipe_at_zone(mind, "escape zone") then
        return true
    end
    if mind:rogue() or me.is_defense_rushing then
        return false
    end
    return guard_escape_zone(mind, mind.task) or snipe_here(mind)
end

local for_terrorist = {
    [bots.DEATHMATCH] = snipe_here,
    [bots.DEFUSE_BOMB] = defuse_bomb_terrorist,
    [bots.RESCUE_HOSTAGES] = rescue_hostages_terrorist,
    [bots.ESCORT_VIP] = escort_vip_terrorist,
    [bots.ESCAPE] = escape_terrorist,
}
local for_ct = {
    [bots.DEATHMATCH] = snipe_here,
    [bots.DEFUSE_BOMB] = defuse_bomb_ct,
    [bots.RESCUE_HOSTAGES] = rescue_hostages_ct,
    [bots.ESCORT_VIP] = escort_vip_ct,
    [bots.ESCAPE] = escape_ct,
}

function idle.update(mind)
    -- all other states assume GetLastKnownArea() is valid, ensure that it is
    if body.last_known_area == 0 and not mind:stay_on_mesh() then
        return
    end
    -- zombies never leave the Idle state
    if me.bot_zombie > 0 then
        mind:reset_stuck_monitor()
        return
    end
    -- if we are in the early "safe" time, grab a knife or grenade
    if mind:is_safe() and not mind:equip_grenade(false) and me.skill > KNIFE_SKILL then
        host.equip_knife(cx)
    end
    -- if round is over, hunt
    if me.knows_round_over then
        -- if we are escorting hostages, try to get to the rescue zone
        local text = "Trying to rescue hostages at the end of the round\n"
        if body.escort_count == 0 or not rescue(mind, host.closest_zone(cx, true), text) then
            mind:hunt()
        end
        return
    end
    -- if we were following someone, continue following them
    if body.leader ~= 0 then
        mind:continue_following()
        return
    end
    local for_team = me.team == bots.TERRORIST and for_terrorist or for_ct
    if not for_team[me.scenario](mind) then
        -- if we have nothing special to do, go hunting for enemies
        mind:hunt()
    end
end
