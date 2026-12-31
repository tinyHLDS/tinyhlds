--- The questions about the round that more than one state asks, and the small answers to them.

local bots = ...

local cx, me, body, host, answer = bots.cx, bots.me, bots.body, bots.host, bots.answer
local Mind = bots.Mind

--- Return true if we are actively pursuing the scenario
function Mind:is_doing_scenario()
    return host.is_doing_scenario(cx)
end

--- Return true if we noticed the bomb on the ground or on the radar (for T's only)
function Mind:notice_loose_bomb()
    return me.scenario == bots.DEFUSE_BOMB and me.loose_bomb ~= 0
end

--- Return true if can see the bomb lying on the ground. `answer` then has its place.
function Mind:can_see_loose_bomb()
    if not self:notice_loose_bomb() then
        return false
    end
    return host.position_of(cx, me.loose_bomb)
        and host.is_visible(cx, answer.x, answer.y, answer.z, true)
end

--- Return true if can see the planted bomb
function Mind:can_see_planted_bomb()
    return me.scenario == bots.DEFUSE_BOMB
        and me.knows_bomb_planted
        and host.bomb_position(cx)
        and host.is_visible(cx, answer.x, answer.y, answer.z, true)
end

--- Pick a random zone and hide near it
function Mind:guard_random_zone(range)
    local area = bots.random_area_near_zone()
    if area == 0 then
        return false
    end
    self:hide(area, -1, range or 500)
    return true
end

--- An area in a random zone, or 0.
function bots.random_area_near_zone()
    local zone = host.random_zone(cx)
    return zone < 0 and 0 or host.random_area_in_zone(cx, zone)
end
