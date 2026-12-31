--- MoveToState: a bot on its way to one point.

local bots = ...

local cx, me, body, host, answer = bots.cx, bots.me, bots.body, bots.host, bots.answer
local f32, is_near = bots.f32, bots.are_near

local move_to = bots.states[bots.MOVE_TO]
move_to.name = "MoveTo"

--- How far above its feet a bot looks at a hostage: HumanHeight * 0.75.
local HOSTAGE_HEIGHT = 54
--- How close to a hostage a bot uses it: MAX_PLAYER_USE_RADIUS with a bit shaved off.
local USE_RANGE = 64 - 14

--- if we need to find the bomb, get there as quick as we can
local ROUTES = {
    [bots.TASK_FIND_TICKING_BOMB] = bots.FASTEST_ROUTE,
    [bots.TASK_DEFUSE_BOMB] = bots.FASTEST_ROUTE,
    [bots.TASK_MOVE_TO_LAST_KNOWN_ENEMY_POSITION] = bots.FASTEST_ROUTE,
}

--- build path to, or nearly to, goal position
local function find_way(mind, route)
    local x, y, z = mind.move_x, mind.move_y, mind.move_z
    return mind:compute_path(host.area_at(cx, x, y, z), true, x, y, z, route)
end

function move_to.enter(mind)
    mind:walk_or_run()
    find_way(mind, ROUTES[mind.task] or bots.SAFEST_ROUTE)
    mind.has_told_plan, mind.has_asked_for_cover = false, false
end

--- A bot that looks for the bomb. Returns true when it can choose something else to do.
--- NOTE: This task is used by both CT and T's to find the bomb
local function search_for_bomb(mind)
    -- the bomb is not planted - give up this task
    -- we know where the bomb is planted, stop searching
    if not me.knows_bomb_planted or me.planted_site >= 0 then
        return true
    end
    -- check off bombsites that we explore or happen to stumble into
    for zone = 0, host.zone_count(cx) - 1 do
        -- don't re-check zones
        if not host.is_site_clear(cx, zone) and host.is_in_zone(cx, zone) then
            -- note this bombsite is clear, and find another zone to check
            host.clear_site(cx, zone)
            if me.team == bots.CT then
                -- tell teammates this zone is clear
                mind:bombsite_clear(zone)
            end
            return true
        end
    end
    return false
end

--- A Counter-Terrorist whose bomb is planted. Returns true when it can choose something else.
local function attend_planted_bomb(mind)
    if mind.task == bots.TASK_DEFUSE_BOMB then
        -- if we are trying to defuse the bomb, and someone has started defusing, guard them
        -- instead
        if me.bomb_defuser == 0 or not mind:can_see_planted_bomb() then
            return false
        end
        mind:say("CoveringFriend")
    end
    -- we need to find the bomb
    return true
end

--- A Terrorist on its way to plant the bomb tells its friends.
local function tell_of_plant(mind)
    if me.friends_remaining == 0 or mind.has_asked_for_cover then
        return
    end
    -- if we are about to plant, tell our team
    if mind:is_at_bombsite() and mind:path_distance_remaining() < 50 then
        mind:planting_the_bomb(mind:place())
        mind.has_asked_for_cover = true
    end
    -- if we are going to plant, tell our team, once we are underway
    if not mind.has_told_plan and me.time - mind.state_timestamp > 2 then
        mind:going_to_plant_the_bomb(host.place_at(cx, mind.move_x, mind.move_y, mind.move_z))
        mind.has_told_plan = true
    end
end

--- Randomly moves just a bit, to avoid infinite use loops from bad hostage placement.
local function move_a_bit(mind)
    local way = host.random_long(cx, 0, 3)
    if way == 0 then
        mind:move_forward()
    elseif way == 1 then
        mind:strafe_right()
    elseif way == 2 then
        mind:move_backward()
    else
        mind:strafe_left()
    end
end

--- A bot on its way to a hostage. Returns true when it has another state now.
local function approach_hostage(mind)
    -- Since CT's have a radar, they can directly look at the actual hostage state
    -- check if someone else collected our hostage, or the hostage died or was rescued
    local hostage = mind.goal_entity
    if not hostage or not host.is_hostage_free(cx, hostage) or not host.position_of(cx, hostage) then
        mind:idle()
        return true
    end
    -- if our hostage has moved, repath
    local x, y, z = answer.x, answer.y, answer.z
    local dx, dy, dz = x - mind.move_x, y - mind.move_y, z - mind.move_z
    if dx * dx + dy * dy + dz * dz > 75 * 75 then
        mind.move_x, mind.move_y, mind.move_z = x, y, z
        find_way(mind, bots.SAFEST_ROUTE)
    end
    -- IsUsingLadder: a ladder on the path, whatever its state
    if mind.ladder ~= 0 then
        return false
    end
    z = f32(z + HOSTAGE_HEIGHT)
    -- look at the hostage as we approach
    if not is_near(x, y, z, me.x, me.y, me.z, 100) then
        return false
    end
    mind:set_look_at(x, y, z, bots.PRIORITY_LOW, 0.5)
    move_a_bit(mind)
    -- check if we are close enough to the hostage to talk to him
    if is_near(x, y, z, me.x, me.y, me.z, USE_RANGE) then
        mind:use_entity(hostage)
        return true
    end
    return false
end

--- What the scenario wants of a bot on its way. Returns true when it has another state now.
local function attend_scenario(mind)
    if me.scenario == bots.DEFUSE_BOMB then
        local is_done = false
        if mind.task == bots.TASK_FIND_TICKING_BOMB then
            is_done = search_for_bomb(mind)
        elseif me.team == bots.CT and me.knows_bomb_planted then
            is_done = attend_planted_bomb(mind)
        elseif me.team ~= bots.CT and mind.task == bots.TASK_PLANT_BOMB then
            tell_of_plant(mind)
        end
        if is_done then
            mind:idle()
        end
        return is_done
    elseif me.scenario == bots.RESCUE_HOSTAGES then
        if mind.task == bots.TASK_COLLECT_HOSTAGES then
            return approach_hostage(mind)
        elseif mind.task == bots.TASK_RESCUE_HOSTAGES and body.escort_count == 0 then
            -- lost our hostages - go get 'em
            mind:idle()
            return true
        end
    end
    return false
end

--- Whether the planted bomb is near enough to defuse it.
local function is_at_bomb()
    return host.bomb_position(cx)
        and is_near(answer.x, answer.y, answer.z, me.x, me.y, bots.feet_z(), 100)
end

--- Move to a potentially far away position.
function move_to.update(mind)
    -- assume that we are paying attention and close enough to know our enemy died
    if mind.task == bots.TASK_MOVE_TO_LAST_KNOWN_ENEMY_POSITION then
        if not host.is_player_alive(cx, body.chased) then
            mind:print("The enemy I was chasing was killed - giving up.\n")
            mind:idle()
            return
        end
    end
    -- look around
    mind:update_look_around()
    if attend_scenario(mind) then
        return
    end
    if mind:follow_path(true) ~= bots.PROGRESSING then
        -- reached destination
        if mind.task == bots.TASK_PLANT_BOMB and mind:is_at_bombsite() and me.has_c4 then
            -- if we are at bombsite with the bomb, plant it
            mind:plant_bomb()
        elseif mind.task == bots.TASK_DEFUSE_BOMB and not me.is_weapon_reloading and is_at_bomb() then
            -- if we are near the bomb, defuse it (if we are reloading, don't try to defuse until
            -- we finish)
            mind:defuse_bomb()
        else
            if
                mind.task == bots.TASK_MOVE_TO_LAST_KNOWN_ENEMY_POSITION
                and host.is_player_alive(cx, body.chased)
            then
                mind:say("LostEnemy")
            end
            -- default behavior when destination is reached
            mind:idle()
        end
    end
end

function move_to.exit(mind)
    -- reset to run in case we were walking near our goal position
    mind:run()
    mind:set_disposition(bots.ENGAGE_AND_INVESTIGATE)
end
