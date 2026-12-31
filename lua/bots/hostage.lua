--- The hostages: how a bot finds, takes and guards them, and the state in which it uses one.

local bots = ...

local cx, me, body, host, answer = bots.cx, bots.me, bots.body, bots.host, bots.answer
local Mind = bots.Mind
local f32, is_elapsed, start_timer = bots.f32, bots.is_elapsed, bots.start_timer

local use_entity = bots.states[bots.USE_ENTITY]
use_entity.name = "UseEntity"

--- Goes to hide near a free hostage that the bot sees, to guard it. Returns the area that
--- it guards, or nil without a hostage.
function Mind:guard_visible_hostage()
    if not host.nearest_visible_hostage(cx) then
        return nil
    end
    local area = host.nearest_area_to(cx, answer.x, answer.y, answer.z)
    if area == 0 then
        return nil
    end
    -- we see a free hostage, guard it
    self.task = bots.TASK_GUARD_HOSTAGES
    self:hide(area)
    self:print("I'm guarding hostages I found\n")
    -- don't chatter here - he'll tell us when he's in his hiding spot
    return area
end

--- Remembers how many hostages follow us, once a second.
function Mind:update_escort_count()
    if body.escort_count == 0 or me.time - self.escort_timestamp < 1 then
        return
    end
    self.escort_timestamp = me.time
    -- recount the hostages in case we lost some
    body.escort_count = host.count_hostages(cx)
end

--- if we get too far ahead of the hostages we are escorting, wait for them
function Mind:wait_for_hostages()
    if
        self.task ~= bots.TASK_RESCUE_HOSTAGES
        or not is_elapsed(self.inhibit_wait_timer)
        or not (host.farthest_hostage(cx) > 500)
    then
        return
    end
    if not self.is_waiting_for_hostage then
        -- just started waiting
        self.is_waiting_for_hostage = true
        self.wait_timer = start_timer(10)
    elseif is_elapsed(self.wait_timer) then
        -- give up waiting for awhile
        self.is_waiting_for_hostage = false
        self.inhibit_wait_timer = start_timer(3)
    else
        -- keep waiting
        self:reset_stuck_monitor()
        self:clear_movement()
    end
end

function Mind:use_entity(entity)
    self.goal_entity = entity
    self:set_state(bots.USE_ENTITY)
end

--- Use the Entity. The state's limit of five seconds never ends it, because the original subtracts
--- the wrong way.
function use_entity.update(mind)
    if not host.position_of(cx, mind.goal_entity) then
        mind:idle()
        return
    end
    -- look at the entity
    local x, y, z = answer.x, answer.y, f32(answer.z + bots.HALF_HUMAN_HEIGHT)
    mind:set_look_at(x, y, z, bots.PRIORITY_HIGH)
    -- if we are looking at the entity, "use" it and exit
    if bots.is_looking_at_position(x, y, z) then
        if
            me.scenario == bots.RESCUE_HOSTAGES
            and me.team == bots.CT
            and mind.task == bots.TASK_COLLECT_HOSTAGES
        then
            -- we are collecting a hostage, assume we were successful - the update check will
            -- correct us if we weren't
            body.escort_count = body.escort_count + 1
        end
        mind:use_environment()
        mind:idle()
    end
end

function use_entity.exit(mind)
    mind:clear_look_at()
    mind:reset_stuck_monitor()
end
