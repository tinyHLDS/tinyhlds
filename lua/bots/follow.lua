--- FollowState: a bot that stays with a player.

local bots = ...

local cx, me, body, host, answer = bots.cx, bots.me, bots.body, bots.host, bots.answer
local Mind = bots.Mind
local f32, is_elapsed, start_timer = bots.f32, bots.is_elapsed, bots.start_timer
local random_float = host.random_float

local NO_LEADER, STOPPED, WALKING, RUNNING = 0, 1, 2, 3

local follow = bots.states[bots.FOLLOW]
follow.name = "Follow"

function Mind:follow(leader)
    if leader == 0 or me.bot_freeze ~= 0 then
        return
    end
    -- note when we began following
    if body.leader ~= leader then
        self.follow_timestamp = me.time
    end
    body.leader = leader
    self:continue_following()
end

--- Continue following our leader after finishing what we were doing
function Mind:continue_following()
    self.task = bots.TASK_FOLLOW
    -- The state goes on with its leader after StopFollowing.
    self.leader = body.leader
    self:set_state(bots.FOLLOW)
end

function Mind:stop_following()
    body.leader = 0
    self.allow_auto_follow_time = f32(me.time + 10)
end

--- Starts the timer that makes the bot walk about when it stood for a while.
local function start_idle_timer(mind)
    mind.idle_time = f32(random_float(cx, 2, 5))
    mind.idle_timer = start_timer(mind.idle_time)
end

function follow.enter(mind)
    mind:stand_up()
    mind:run()
    mind:destroy_path()
    mind.saw_leader_timestamp = 0
    -- set re-pathing frequency
    mind.follow_repath_timer = -1
    mind.is_sneaking = false
    mind.is_at_walk_speed = false
    mind.leader_motion = NO_LEADER
    start_idle_timer(mind)
end

--- Determine the leader's motion state by tracking his speed
local function compute_leader_motion(mind, speed)
    local motion = mind.leader_motion
    -- walk = 130, run = 250
    if speed > 140 then
        motion = RUNNING
        mind.is_at_walk_speed = false
    elseif speed > 10 then
        -- track when began to walk
        if not mind.is_at_walk_speed then
            mind.walk_timestamp = me.time
            mind.is_at_walk_speed = true
        end
        if me.time - mind.walk_timestamp > 0.25 then
            motion = WALKING
        end
    else
        motion = STOPPED
        mind.is_at_walk_speed = false
    end
    -- track time spent in this motion state
    if motion ~= mind.leader_motion then
        mind.leader_motion = motion
        mind.leader_motion_timestamp = me.time
        mind.leader_wait_time = f32(random_float(cx, 1, 3))
    end
end

--- determine whether we should sneak or not
local function update_sneaking(mind, x, y, z)
    -- track whether we can see the leader
    local is_visible = host.is_visible(cx, x, y, z, false)
    if is_visible then
        mind.saw_leader_timestamp = me.time
    end
    local dx, dy, dz = x - me.x, y - me.y, z - me.z
    if dx * dx + dy * dy + dz * dz > 750 * 750 then
        -- far away from leader - run to catch up
        mind.is_sneaking = false
    elseif is_visible then
        -- if we see leader walking and we are nearby, walk
        -- if we are sneaking and our leader starts running, stop sneaking
        if mind.leader_motion == WALKING then
            mind.is_sneaking = true
        elseif mind.leader_motion == RUNNING then
            mind.is_sneaking = false
        end
    end
    -- if we haven't seen the leader for a long time, run
    if me.time - mind.saw_leader_timestamp > 20 then
        mind.is_sneaking = false
    end
    if mind.is_sneaking then
        mind:walk()
    else
        mind:run()
    end
end

--- if the leader has stopped, hide nearby. Returns true when the bot does.
local function hide_near_leader(mind, x, y, z)
    if
        mind.path_length ~= 0
        or mind.leader_motion ~= STOPPED
        or me.time - mind.leader_motion_timestamp <= mind.leader_wait_time
    then
        return false
    end
    -- throttle how often this check occurs
    mind.leader_wait_time = f32(mind.leader_wait_time + random_float(cx, 1, 3))
    -- the leader has stopped - if we are close to him, take up a hiding spot
    if bots.are_near(x, y, z, me.x, me.y, me.z, 250) and mind:try_to_hide(0, -1, 250, false, true) then
        mind:reset_stuck_monitor()
        return true
    end
    return false
end

--- Follow our leader
function follow.update(mind)
    local leader = mind.leader
    -- if we lost our leader, give up
    if not host.is_player_alive(cx, leader) then
        mind:idle()
        return
    end
    -- if we are carrying the bomb and at a bombsite, plant
    if me.has_c4 and mind:is_at_bombsite() then
        mind:plant_bomb()
        mind:planting_the_bomb(mind:place())
        return
    end
    -- look around
    mind:update_look_around()
    -- if we are moving, we are not idle
    if not mind:is_not_moving() then
        start_idle_timer(mind)
    end
    -- compute the leader's speed
    if not host.velocity_of(cx, leader) then
        mind:idle()
        return
    end
    local speed = bots.length(answer.x, answer.y, 0)
    compute_leader_motion(mind, speed)
    host.position_of(cx, leader)
    local x, y, z = answer.x, answer.y, answer.z
    update_sneaking(mind, x, y, z)
    if hide_near_leader(mind, x, y, z) then
        return
    end
    local repath = false
    -- if we have been idle for awhile, move
    local is_bored = is_elapsed(mind.idle_timer)
    if is_bored then
        repath = true
        -- always walk when we move such a short distance
        mind.is_sneaking = true
    end
    -- if our leader has moved, repath (don't repath if leading is stopping)
    if speed > 100 and mind.leader_motion ~= STOPPED then
        repath = true
    end
    -- move along our path
    if mind:follow_path(false) ~= bots.PROGRESSING then
        mind:destroy_path()
    end
    -- recompute our path if necessary
    if not repath or not is_elapsed(mind.follow_repath_timer) then
        return
    end
    -- recompute our path to keep us near our leader
    mind:reset_stuck_monitor()
    -- move to one of the collected areas: if we are idle, pick a random area
    local target = host.follow_area(cx, leader, speed > 200 and 600 or 400, is_bored)
    if target == 0 then
        return
    end
    if me.is_watched then
        local why = is_bored and "Bored. Repathing to a new nearby area"
            or "Repathing to stay with leader."
        mind:print(string.format("%4.1f: %s\n", me.time, why))
    end
    if not mind:compute_path(target, false, 0, 0, 0, bots.FASTEST_ROUTE) then
        mind:print("Pathfind to leader failed.\n")
    end
    -- throttle how often we repath
    mind.follow_repath_timer = start_timer(0.5)
    mind.idle_timer = start_timer(mind.idle_time)
end
