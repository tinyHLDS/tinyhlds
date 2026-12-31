--- How a bot walks towards a point, jumps over a step, and notices that it is stuck.

local bots = ...

local cx, me, body, host, answer = bots.cx, bots.me, bots.body, bots.host, bots.answer
local Mind = bots.Mind
local f32 = bots.f32
local band = bit.band
local sqrt = math.sqrt
local ground_at = host.ground_at

local NAV_NO_JUMP = 8
local HALF_HUMAN_HEIGHT, STEP_HEIGHT = bots.HALF_HUMAN_HEIGHT, bots.STEP_HEIGHT
--- JumpHeight
local JUMP_HEIGHT = f32(41.8)
--- The least steep ground that a bot jumps down to while it runs.
local FLAT = f32(0.9)
--- g_flBotFullThinkInterval
local THINK_INTERVAL = f32(0.1)
--- MAX_VEL_SAMPLES
local SAMPLES = 5

--- Not rounded, as in the comparisons of the original.
function bots.feet_z()
    return me.z - (body.crouching and 18 or 36)
end

--- Not ported: the bell that a watched bot rings in debug mode.
function Mind:reset_stuck_monitor()
    self.is_stuck = false
    self.stuck_timestamp, self.stuck_jump_timestamp = 0, 0
    self.velocity_index, self.velocity_count = 0, 0
    self.area_entered_timestamp = me.time
end

--- Notes how fast the bot was since the last think. Returns whether it goes nowhere.
local function is_too_slow(mind)
    local x, y, z = me.x - mind.last_x, f32(me.y - mind.last_y), f32(me.z - mind.last_z)
    -- if we are jumping, ignore Z
    if mind:is_jumping() then
        z = 0
    end
    -- cannot be Length2D, or will break ladder movement (they are only Z)
    local distance = sqrt(x * x + y * y + z * z)
    local velocities, index = mind.velocities, mind.velocity_index + 1
    velocities[index] = f32(distance / THINK_INTERVAL)
    mind.velocity_index = index == SAMPLES and 0 or index
    if mind.velocity_count < SAMPLES then
        mind.velocity_count = mind.velocity_count + 1
        return false
    end
    local average = 0
    for i = 1, SAMPLES do
        average = average + velocities[i]
    end
    -- cannot make this velocity too high, or bots will get "stuck" when going down ladders
    return f32(average / SAMPLES) < (mind.ladder ~= 0 and 10 or 20)
end

function Mind:stuck_check()
    if self.is_stuck then
        -- we are stuck - see if we have moved far enough to be considered unstuck
        local x, y, z = me.x - self.stuck_x, me.y - self.stuck_y, me.z - self.stuck_z
        if x * x + y * y + z * z > 75 * 75 then
            self:reset_stuck_monitor()
            self:print("UN-STUCK\n")
        end
    elseif is_too_slow(self) then
        -- we are stuck - note when and where we initially become stuck
        self.stuck_timestamp = me.time
        self.stuck_x, self.stuck_y, self.stuck_z = me.x, me.y, me.z
        self.stuck_jump_timestamp = f32(me.time + host.random_float(cx, 0, 0.5))
        self:print("STUCK\n")
        self.is_stuck = true
    end
    self.last_x, self.last_y, self.last_z = me.x, me.y, me.z
end

--- Jumps over a step up, or over a hole, unless the bot does already.
local function jump_at(mind, ground, only_down, must)
    if mind.is_jump_crouching then
        return false
    end
    local rise = ground - bots.feet_z()
    if rise > STEP_HEIGHT and not only_down then
        must = true
    elseif mind.ladder ~= 0 or rise >= -JUMP_HEIGHT then
        return false
    end
    if not mind:jump(must) then
        return false
    end
    mind.is_jump_crouching = true
    mind:stand_up()
    mind.jump_crouch_timestamp = me.time
    return true
end

--- Looks `range` ahead along a direction for ground to jump at.
local function jump_ahead(mind, x, y, z, range, only_down, must)
    local ahead_x = f32(me.x + range * x)
    local ahead_y = f32(me.y + range * y)
    local ahead_z = f32(me.z + range * z + HALF_HUMAN_HEIGHT)
    if not ground_at(cx, ahead_x, ahead_y, ahead_z) then
        return false
    end
    -- the floor to land on at full speed has to be flat
    if range == 80 and answer.normal_z <= FLAT then
        return false
    end
    return jump_at(mind, answer.z, only_down, must)
end

--- The direction of a point with a length of 1, and the cosine and the sine of the view.
local function towards(x, y)
    local cosine, sine = host.bot_cos(cx, body.yaw), host.bot_sin(cx, body.yaw)
    local to_x, to_y = x - me.x, y - me.y
    local distance = sqrt(to_x * to_x + to_y * to_y)
    if distance > 0 then
        to_x, to_y = to_x / distance, to_y / distance
    else
        to_x, to_y = 1, 0
    end
    return to_x, to_y, cosine, sine
end

--- Moves in the direction of a point, jumping up to ledges and over holes.
function Mind:move_towards(x, y)
    local allows_jump = body.last_known_area == 0 or band(self.area_attributes, NAV_NO_JUMP) == 0
    if allows_jump and not me.is_on_ladder and not self.is_jump_crouching then
        local to_x, to_y = x - me.x, y - me.y
        local to_z, distance = 0, sqrt(to_x * to_x + to_y * to_y)
        if distance > 0 then
            to_x, to_y = f32(to_x / distance), f32(to_y / distance)
        else
            to_z = 1
        end
        -- look far ahead to allow us to smoothly jump over gaps, ledges, etc
        -- only jump if ground is flat at lookahead spot to avoid jumping up/down hills
        local _ = (body.running and jump_ahead(self, to_x, to_y, to_z, 80, true, false))
            -- look up ahead a bit for steps up and holes
            or jump_ahead(self, to_x, to_y, to_z, 30, false, false)
            -- about to fall down, so jump with everything we have
            or jump_ahead(self, to_x, to_y, to_z, 10, true, true)
    end

    local to_x, to_y, cosine, sine = towards(x, y)
    local ahead, side = to_x * cosine + to_y * sine, to_x * -sine
    if ahead > 0.25 or ahead < -0.25 then
        if ahead > 0 then
            self:move_forward()
        else
            self:move_backward()
        end
        -- The call rounds what the original still needs after it.
        to_y, side = f32(to_y), f32(side)
    end
    local left = side + to_y * cosine
    -- if we are avoiding someone via strafing, don't override
    if self.avoid ~= 0 then
        return
    end
    if left >= 0.25 then
        self:strafe_left()
    elseif left <= -0.25 then
        self:strafe_right()
    end
end

function Mind:strafe_away_from(x, y)
    local to_x, to_y, cosine, sine = towards(x, y)
    local ahead, left = to_x * cosine + to_y * sine, to_x * -sine + to_y * cosine
    if ahead > 0.5 or ahead < -0.5 then
        if ahead > 0 then
            self:move_backward()
        else
            self:move_forward()
        end
        left = f32(left)
    end
    if left >= 0.5 then
        self:strafe_right()
    elseif left <= -0.5 then
        self:strafe_left()
    end
end

--- What a bot that wiggles does for each NavRelativeDirType.
local WIGGLES = {
    [0] = Mind.move_forward,
    Mind.strafe_right,
    Mind.move_backward,
    Mind.strafe_left,
}

--- For getting un-stuck: moves in a random direction, and jumps now and then.
function Mind:wiggle()
    if body.crouching then
        self:reset_stuck_monitor()
        return
    end
    if me.time >= self.wiggle_timestamp then
        self.wiggle_direction = host.random_long(cx, 0, 3)
        self.wiggle_timestamp = f32(host.random_float(cx, 0.5, 1.5) + me.time)
    end
    WIGGLES[self.wiggle_direction](self)
    if me.time >= self.stuck_jump_timestamp and self:jump(false) then
        self.stuck_jump_timestamp = f32(host.random_float(cx, 1, 2) + me.time)
    end
end

--- Returns false while the bot walks back to the mesh.
function Mind:stay_on_mesh()
    if self.current_area ~= 0 then
        return true
    end
    local area = body.last_known_area
    if area == 0 then
        area = host.nearest_area(cx)
        self:print("Started off the nav mesh - moving to closest nav area...\n")
    else
        self:print("Getting out of NULL area...\n")
    end
    if area ~= 0 then
        host.closest_point(cx, area, me.x, me.y, me.z)
        local x, y = answer.x, answer.y
        local to_x, to_y, to_z = x - me.x, y - me.y, answer.z - me.z
        local distance = sqrt(to_x * to_x + to_y * to_y + to_z * to_z)
        if distance > 0 then
            -- move a bit into the area
            x, y = f32(x + 5 * (to_x / distance)), f32(y + 5 * (to_y / distance))
        end
        self:move_towards(x, y)
    end
    -- if we're stuck, try to get un-stuck
    if self.is_stuck then
        self:wiggle()
    end
    return false
end
