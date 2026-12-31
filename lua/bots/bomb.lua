--- The states for the bomb: to plant it, to defuse it, to run from it and to fetch it.

local bots = ...

local cx, me, body, host, answer = bots.cx, bots.me, bots.body, bots.host, bots.answer
local Mind = bots.Mind
local f32 = bots.f32

local plant, defuse = bots.states[bots.PLANT_BOMB], bots.states[bots.DEFUSE]
local escape, fetch = bots.states[bots.ESCAPE_FROM_BOMB], bots.states[bots.FETCH_BOMB]
plant.name, defuse.name = "PlantBomb", "DefuseBomb"
escape.name, fetch.name = "EscapeFromBomb", "FetchBomb"

function Mind:escape_from_bomb()
    self.task = bots.TASK_ESCAPE_FROM_BOMB
    self:set_state(bots.ESCAPE_FROM_BOMB)
end

--- The task is the caller's.
function Mind:plant_bomb()
    self.task = bots.TASK_PLANT_BOMB
    self:set_state(bots.PLANT_BOMB)
end

--- Plant the bomb.
function plant.enter(mind)
    mind:crouch()
    mind:set_disposition(bots.SELF_DEFENSE)
    -- look at the floor
    local x = f32(me.x + 10 * host.bot_cos(cx, body.yaw))
    local y = f32(me.y + 10 * host.bot_sin(cx, body.yaw))
    mind:set_look_at(x, y, f32(bots.feet_z()), bots.PRIORITY_HIGH)
end

--- Plant the bomb.
function plant.update(mind)
    if me.weapon == bots.WEAPON_C4 then
        -- if we're holding the bomb, push its button
        mind:primary_attack()
    else
        -- change to the bomb
        host.select_c4(cx)
    end
    -- if we no longer have the C4, we've successfully planted
    if not me.has_c4 then
        -- move to a hiding spot and watch the bomb
        mind.task = bots.TASK_GUARD_TICKING_BOMB
        mind:hide()
    end
    -- if we time out, it's because we slipped into a non-plantable area
    if me.time - mind.state_timestamp > 5 then
        mind:idle()
    end
end

function plant.exit(mind)
    -- equip our rifle (in case we were interrupted while holding C4)
    host.equip_best_weapon(cx, false)
    mind:stand_up()
    mind:reset_stuck_monitor()
    mind:set_disposition(bots.ENGAGE_AND_INVESTIGATE)
    mind:clear_look_at()
end

--- Begin defusing the bomb
function defuse.enter(mind)
    mind:crouch()
    mind:set_disposition(bots.SELF_DEFENSE)
    mind:say("DefusingBomb")
end

--- Defuse the bomb
function defuse.update(mind)
    if not host.bomb_position(cx) then
        mind:print("In Defuse state, but don't know where the bomb is!\n")
        mind:idle()
        return
    end
    -- look at the bomb
    mind:set_look_at(answer.x, answer.y, answer.z, bots.PRIORITY_HIGH)
    -- defuse...
    mind:use_environment()
    if me.time - mind.state_timestamp > 1 then
        -- if we missed starting the defuse, give up
        if me.bomb_defuser == 0 then
            mind:print("Failed to start defuse, giving up\n")
            mind:idle()
            return
        elseif me.bomb_defuser ~= me.slot then
            -- if someone else got the defuse, give up
            mind:print("Someone else started defusing, giving up\n")
            mind:idle()
            return
        end
    end
    -- if bomb has been defused, give up
    if not me.is_bomb_planted then
        -- The round goes on, so the bot starts over.
        if host.does_round_outlast_bomb(cx) then
            host.forget_round(cx)
            mind:hunt()
        else
            mind:idle()
        end
    end
end

function defuse.exit(mind)
    mind:stand_up()
    mind:reset_stuck_monitor()
    mind.task = bots.TASK_SEEK_AND_DESTROY
    mind:set_disposition(bots.ENGAGE_AND_INVESTIGATE)
    mind:clear_look_at()
end

--- Escape from the bomb.
function escape.enter(mind)
    mind:stand_up()
    mind:run()
    mind:destroy_path()
    host.equip_knife(cx)
end

--- Escape from the bomb.
function escape.update(mind)
    -- if we don't know where the bomb is, we shouldn't be in this state
    if not host.bomb_position(cx) then
        mind:idle()
        return
    end
    local x, y, z = answer.x, answer.y, answer.z
    -- grab our knife to move quickly
    host.equip_knife(cx)
    -- look around
    mind:update_look_around()
    if mind:follow_path(true) ~= bots.PROGRESSING then
        -- we have no path, or reached the end of one - create a new path far away from the bomb
        local area = host.far_away_area(cx, x, y, z)
        -- if this fails, we'll try again next time
        mind:compute_path(area, false, 0, 0, 0, bots.FASTEST_ROUTE)
    end
end

--- Escape from the bomb.
function escape.exit()
    host.equip_best_weapon(cx, false)
end

--- Move to the bomb on the floor and pick it up
function fetch.enter(mind)
    mind:destroy_path()
end

--- Move to the bomb on the floor and pick it up
function fetch.update(mind)
    if me.has_c4 then
        mind:print("I picked up the bomb\n")
        mind:idle()
        return
    end
    if me.loose_bomb == 0 or not host.position_of(cx, me.loose_bomb) then
        -- someone picked up the bomb
        mind:print("Bomb not loose\n")
        mind:idle()
        return
    end
    if mind.path_length == 0 then
        -- build a path to the bomb
        local x, y, z = answer.x, answer.y, answer.z
        local area = host.area_at(cx, x, y, z)
        if not mind:compute_path(area, true, x, y, z, bots.SAFEST_ROUTE) then
            mind:print("Fetch bomb pathfind failed\n")
            -- go Hunt instead of Idle to prevent continuous re-pathing
            mind:hunt()
        end
    end
    -- look around
    mind:update_look_around()
    if mind:follow_path(true) ~= bots.PROGRESSING then
        mind:idle()
    end
end
