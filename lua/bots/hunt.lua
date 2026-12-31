--- HuntState: a bot that walks from one place of the map to the next.

local bots = ...

local cx, me, body, host, answer = bots.cx, bots.me, bots.body, bots.host, bots.answer

local hunt = bots.states[bots.HUNT]
hunt.name = "Hunt"

function hunt.enter(mind)
    mind:walk_or_run()
    mind:stand_up()
    mind:set_disposition(bots.ENGAGE_AND_INVESTIGATE)
    mind.task = bots.TASK_SEEK_AND_DESTROY
    mind:destroy_path()
end

--- Goes to guard the bomb that ticks. Returns false when the bot does not know its place.
local function guard_ticking_bomb(mind)
    if mind:rogue() or not me.knows_bomb_planted or not host.bomb_position(cx) then
        return false
    end
    mind.task = bots.TASK_GUARD_TICKING_BOMB
    mind:hide(host.area_at(cx, answer.x, answer.y, answer.z))
    return true
end

--- The hostages, for a Terrorist.
local function attend_hostages(mind)
    if host.are_hostages_being_rescued(cx) and mind:guard_random_zone() then
        mind.task = bots.TASK_GUARD_HOSTAGE_RESCUE_ZONE
        mind:print("Trying to beat them to an escape zone!\n")
        mind:set_disposition(bots.OPPORTUNITY_FIRE)
        mind:guarding_hostage_escape_zone(true)
        return true
    end
    -- if safe time is up, and we stumble across a hostage, guard it
    local area = not mind:rogue() and not mind:is_safe() and mind:guard_visible_hostage()
    if area then
        mind:guarding_hostages(host.place_of_area(cx, area), true)
        return true
    end
    return false
end

--- What the scenario wants of a bot that hunts. Returns true when the bot has something
--- else to do now.
local function attend_scenario(mind)
    if me.scenario == bots.DEFUSE_BOMB then
        if me.team == bots.TERRORIST then
            -- if we have the bomb and it's time to plant, or we happen to be in a bombsite and
            -- it seems safe, do it
            if
                me.has_c4
                and (me.is_time_to_plant or (mind:is_at_bombsite() and mind:since_enemy() > 3))
            then
                mind:idle()
                return true
            end
            -- if we notice the bomb lying on the ground, go get it
            if mind:notice_loose_bomb() then
                mind:fetch_bomb()
                return true
            end
            -- if bomb has been planted, and we hear it, move to a hiding spot near the bomb and
            -- guard it
            return guard_ticking_bomb(mind)
        else
            local is_rogue = mind:rogue()
            if not is_rogue and mind:can_see_loose_bomb() then
                -- if we are near the loose bomb and can see it, hide nearby and guard it
                mind.task = bots.TASK_GUARD_LOOSE_BOMB
                local area = me.loose_bomb_area
                mind:hide(area)
                if area ~= 0 then
                    mind:announce_plan("GoingToGuardLooseBomb", host.place_of_area(cx, area))
                end
                return true
            elseif me.is_bomb_planted and (not is_rogue or me.bomb_defuser == 0) then
                -- rogues will defuse a bomb, but not guard the defuser
                -- search for the planted bomb to defuse
                mind:idle()
                return true
            end
        end
    elseif me.scenario == bots.RESCUE_HOSTAGES and me.team == bots.TERRORIST then
        return attend_hostages(mind)
    end
    return false
end

function hunt.update(mind)
    -- if we've been hunting for a long time, drop into Idle for a moment to select something
    -- else to do
    if me.time - mind.state_timestamp > 30 then
        -- stop being a rogue and do the scenario, since there must not be many enemies left
        mind:print("Giving up hunting, and being a rogue\n")
        host.stop_rogue(cx)
        mind:idle()
        return
    end
    if attend_scenario(mind) then
        return
    end
    -- listen for enemy noises
    if mind:should_investigate_noise() then
        mind:investigate_noise()
        return
    end
    mind:update_look_around()

    -- if we have reached our destination area, pick a new one
    -- if our path fails, pick a new one
    if body.last_known_area == mind.hunt_area or mind:follow_path(true) ~= bots.PROGRESSING then
        -- The area that was cleared longest ago, which the original looks for first, never counts.
        local which = host.random_long(cx, 0, host.area_count(cx) - 1)
        mind.hunt_area = host.area_by_index(cx, which)
        if mind.hunt_area ~= 0 then
            -- create a new path to a far away area of the map
            mind:compute_path(mind.hunt_area, false, 0, 0, 0, bots.SAFEST_ROUTE)
        end
    end
end
