--- Where a bot looks: straight ahead, at a spot for a while, or along a ladder.

local bots = ...

local cx, me, body, host, answer = bots.cx, bots.me, bots.body, bots.host, bots.answer
local Mind = bots.Mind
local f32, normalize_angle = bots.f32, bots.normalize_angle
local band = bit.band
local abs = math.abs
local bot_cos, bot_sin = host.bot_cos, host.bot_sin
local random_float = host.random_float

local LOW, MEDIUM, HIGH = bots.PRIORITY_LOW, bots.PRIORITY_MEDIUM, bots.PRIORITY_HIGH
local HALF_HUMAN_HEIGHT = bots.HALF_HUMAN_HEIGHT

--- LookAtSpotState
local NOT_LOOKING, LOOK_TOWARDS, LOOK_AT = 0, 1, 2
bots.NOT_LOOKING, bots.LOOK_AT = NOT_LOOKING, LOOK_AT

--- LadderTraversalState
local APPROACH_ASCENDING, APPROACH_DESCENDING = 0, 1
local FACE_ASCENDING, FACE_DESCENDING = 2, 3
local MOUNT_ASCENDING, MOUNT_DESCENDING = 4, 5
local ASCEND, DESCEND = 6, 7
bots.APPROACH_ASCENDING, bots.APPROACH_DESCENDING = APPROACH_ASCENDING, APPROACH_DESCENDING
bots.FACE_ASCENDING, bots.FACE_DESCENDING = FACE_ASCENDING, FACE_DESCENDING
bots.MOUNT_ASCENDING, bots.MOUNT_DESCENDING = MOUNT_ASCENDING, MOUNT_DESCENDING
bots.ASCEND, bots.DESCEND = ASCEND, DESCEND
bots.DISMOUNT_ASCENDING, bots.DISMOUNT_DESCENDING, bots.MOVE_TO_DESTINATION = 8, 9, 10

local FL_FROZEN = 4096

--- g_flBotCommandInterval
local COMMAND_INTERVAL = f32(1 / 30)

-- A bot with a spot to look at.

--- Without a `duration` the bot looks there for as long as it can. A spot with a higher priority stays.
function Mind:set_look_at(x, y, z, priority, duration, clear_if_close, tolerance)
    if self.look_state ~= NOT_LOOKING then
        if self.look_priority > priority then
            return
        end
        -- if already looking at this spot, just extend the time
        if bots.are_close(x, y, z, self.look_x, self.look_y, self.look_z, 10) then
            self.look_duration = duration or -1
            if self.look_priority < priority then
                self.look_priority = priority
            end
            self.look_tolerance = tolerance or 5
            self.look_clear_if_close = clear_if_close or false
            return
        end
    end
    self.look_x, self.look_y, self.look_z = x, y, z
    self.look_state = LOOK_TOWARDS
    self.look_duration = duration or -1
    self.look_priority = priority
    self.look_tolerance = tolerance or 5
    self.look_clear_if_close = clear_if_close or false
end

function Mind:clear_look_at()
    self.look_state = NOT_LOOKING
end

function Mind:is_looking_at_spot(priority)
    return self.look_state ~= NOT_LOOKING and self.look_priority >= priority
end

function Mind:is_view_moving(threshold)
    return abs(self.look_yaw_velocity) >= threshold or abs(self.look_pitch_velocity) >= threshold
end

function Mind:inhibit_look_around(duration)
    self.inhibit_look_around_timestamp = f32(me.time + f32(duration))
end

--- And the angles that CBasePlayer::IsLookingAtPosition wants, which are the same ones.
local function update_look_at(mind)
    local dx, dy, dz = mind.look_x - me.eye_x, mind.look_y - me.eye_y, mind.look_z - me.eye_z
    host.vec_to_angles(cx, dx, dy, dz)
    mind.look_yaw = answer.y
    mind.look_pitch = f32(360 - answer.x)
end

--- After `update_look_at`.
local function is_looking_at(mind, tolerance)
    local delta_yaw = f32(normalize_angle(mind.look_yaw - body.yaw))
    local delta_pitch = f32(normalize_angle(mind.look_pitch - body.pitch))
    return abs(delta_yaw) < tolerance and abs(delta_pitch) < tolerance
end

--- For any point, with the tolerance that the original has by default.
function bots.is_looking_at_position(x, y, z)
    host.vec_to_angles(cx, f32(x - me.eye_x), f32(y - me.eye_y), f32(z - me.eye_z))
    local delta_yaw = f32(normalize_angle(answer.y - body.yaw))
    local delta_pitch = f32(normalize_angle(f32(360 - answer.x) - body.pitch))
    return abs(delta_yaw) < 20 and abs(delta_pitch) < 20
end

--- A turn towards the middle of the ladder. Like the original, it is not rounded.
local function stay_on_ladder_line(mind)
    local facing = bots.angle_to_direction(body.yaw)
    if facing == 0 then
        return mind.ladder_top_x - me.x
    elseif facing == 1 then
        return mind.ladder_top_y - me.y
    elseif facing == 2 then
        return me.x - mind.ladder_top_x
    end
    return me.y - mind.ladder_top_y
end

--- The angle of each direction: DirectionToAngle
local DIRECTION_ANGLE = { [0] = 270, 0, 90, 180 }
bots.DIRECTION_ANGLE = DIRECTION_ANGLE

--- The part of UpdateLookAngles for a bot on its way to, or on, a ladder.
local function ladder_angles(mind, yaw, pitch)
    local state = mind.ladder_state
    local going_down = state == APPROACH_DESCENDING
        or state == FACE_DESCENDING
        or state == MOUNT_DESCENDING
        or state == DESCEND
    local ladder_pitch = going_down and 60 or -60
    if state <= FACE_DESCENDING then
        yaw = host.vec_to_yaw(cx, mind.ladder_top_x - me.x, mind.ladder_top_y - me.y)
        if state <= APPROACH_DESCENDING then
            local x = mind.goal_x - me.x
            local y = mind.goal_y - me.y
            local z = mind.goal_z - me.z
            if x * x + y * y + z * z >= 100 * 100 then
                return yaw, pitch
            end
        end
        return yaw, ladder_pitch
    end
    local facing = mind.ladder_direction
    if mind.ladder_faces_in then
        facing = band(facing + 2, 3)
    end
    yaw = DIRECTION_ANGLE[facing]
    if state <= DESCEND then
        return yaw + stay_on_ladder_line(mind), ladder_pitch
    elseif state <= bots.DISMOUNT_DESCENDING then
        return yaw, pitch
    end
    return mind.look_yaw, pitch
end

local MOST_GAIN = f32(COMMAND_INTERVAL * 3000)

--- What a spring with a damper adds to the speed of the view: at most 3000 degrees a second faster
--- each second. The original has that limit as a rounded constant.
local function gain(acceleration)
    if acceleration > 3000 then
        return MOST_GAIN
    elseif acceleration < -3000 then
        return -MOST_GAIN
    end
    return COMMAND_INTERVAL * acceleration
end

--- Moves the view towards where the bot wants to look. Nothing else turns the head. The original
--- keeps the difference and the new speed in a register, so neither is rounded before the view uses
--- it.
local function update_look_angles(mind)
    if me.bot_mimic > 0 then
        return
    end
    -- springs are stiffer when attacking, so we can track and move between targets better
    local stiffness, damping = 200, 25
    if body.is_attacking then
        stiffness, damping = 300, 30
    end
    local yaw, pitch = mind.look_yaw, mind.look_pitch
    if mind.ladder ~= 0 then
        yaw, pitch = ladder_angles(mind, yaw, pitch)
    end

    local difference = normalize_angle(yaw - body.yaw)
    if difference < 1 and difference > -1 then
        -- if almost at target angle, snap to it
        mind.look_yaw_velocity = 0
        body.yaw = yaw
    else
        local velocity = mind.look_yaw_velocity
        velocity = velocity + gain(stiffness * difference - damping * velocity)
        mind.look_yaw_velocity = f32(velocity)
        body.yaw = body.yaw + COMMAND_INTERVAL * velocity
    end

    -- double the stiffness since pitch is only +/- 90 and yaw is +/- 180
    -- A level look is 360 degrees as often as 0. The sum with 0.1875 rounds the pitch to a
    -- multiple of 2^-55, as an x87 register does when the reference takes it from 360.
    difference = pitch - body.pitch
    if difference > 180 then
        difference = pitch - 360 - (body.pitch + 0.1875 - 0.1875)
    end
    difference = normalize_angle(difference)
    local velocity = mind.look_pitch_velocity
    velocity = velocity + gain(2 * stiffness * difference - damping * velocity)
    mind.look_pitch_velocity = f32(velocity)
    body.pitch = body.pitch + COMMAND_INTERVAL * velocity

    -- limit range - avoid gimbal lock
    if body.pitch < -89 then
        body.pitch = -89
    elseif body.pitch > 89 then
        body.pitch = 89
    end
    body.roll = 0
end

--- The part of CCSBot::Upkeep for a bot that aims at nobody.
local function look_around(self)
    if self.look_clear_if_close then
        -- dont look at spots just in front of our face - it causes erratic view rotation
        local x, y, z = self.look_x - me.x, self.look_y - me.y, self.look_z - me.z
        if x * x + y * y + z * z < 100 * 100 then
            self.look_state = NOT_LOOKING
        end
    end
    local state = self.look_state
    if state == NOT_LOOKING then
        self.look_yaw, self.look_pitch = self.look_ahead_angle, 0
    elseif state == LOOK_TOWARDS then
        update_look_at(self)
        if is_looking_at(self, self.look_tolerance) then
            self.look_state = LOOK_AT
            self.look_timestamp = me.time
        end
    else
        update_look_at(self)
        if self.look_duration >= 0 and me.time - self.look_timestamp > self.look_duration then
            self.look_state = NOT_LOOKING
            self.look_duration = 0
        end
    end

    -- have view "drift" very slowly, so view looks "alive"
    local drift = 2
    if self:is_using_sniper_rifle() and self:is_using_scope() then
        drift = 0.5
    end
    self.look_yaw = f32(self.look_yaw + drift * bot_cos(cx, 33 * me.time))
    self.look_pitch = f32(self.look_pitch + drift * bot_sin(cx, 13 * me.time))
end

--- Thirty times a second, for a view that moves smoothly.
function Mind:upkeep()
    if self.is_rapid_firing then
        self:toggle_primary_attack()
    end
    if self.is_aiming then
        self:aim()
    else
        look_around(self)
    end
    -- Don't update view angles at frozen state
    if band(me.flags, FL_FROZEN) == 0 then
        update_look_angles(self)
    end
end

-- Looking around while the bot walks or waits.

--- Remembers the hiding spots along the way that the bot sees without looking at them.
function Mind:update_peripheral_vision()
    if me.time - self.peripheral_timestamp < bots.PERIPHERAL_INTERVAL then
        return
    end
    self.peripheral_timestamp = me.time
    if body.encounter_area ~= 0 then
        host.check_encounter_spots(cx)
    end
end
bots.PERIPHERAL_INTERVAL = f32(0.29)

--- Zooms for a target that is `range` away. Returns whether the zoom changes.
function Mind:adjust_zoom(range)
    local wanted = 0
    if self:is_using_sniper_rifle() and range > 300 then
        wanted = range < 1500 and 1 or 2
    end
    if self:zoom_level() == wanted then
        return false
    end
    self:secondary_attack()
    return true
end

--- 0 is no zoom, 1 a low and 2 a high one.
function Mind:zoom_level()
    if me.fov > 60 then
        return 0
    end
    return me.fov > 25 and 1 or 2
end

--- What a sniper does about its scope while it stands.
local function watch_through_scope(mind)
    -- low skill bots don't pre-zoom
    if me.skill <= bots.PRE_ZOOM_SKILL then
        return
    end
    if not mind:is_view_moving(1) then
        mind:adjust_zoom(host.weapon_sight_range(cx))
    elseif mind:zoom_level() ~= 0 then
        mind:secondary_attack()
    end
end
bots.PRE_ZOOM_SKILL = f32(0.4)

--- Looks at one of the places from where somebody could come.
local function watch_approach_points(mind)
    if body.last_known_area == 0 or me.time < mind.look_around_timestamp then
        return
    end
    -- if we're sniping, switch look-at spots less often
    local low, high = 1, 2
    if mind:is_using_sniper_rifle() then
        low, high = 5, 10
    end
    mind.look_around_timestamp = f32(me.time + random_float(cx, low, high))
    local count = host.approach_count(cx)
    if count == 0 then
        mind:clear_look_at()
        return
    end
    host.approach_point(cx, host.random_long(cx, 0, count - 1))
    -- don't look at the floor, look roughly at chest level
    mind:set_look_at(answer.x, answer.y, f32(answer.z + HALF_HUMAN_HEIGHT), LOW, -1)
end

function Mind:update_look_around()
    if me.time < self.inhibit_look_around_timestamp then
        return
    end
    -- Unless we can hear them moving, in which case look towards the noise
    if not self.is_enemy_visible and self:can_hear_gunfire(1000) then
        local z = f32(me.noise_z + HALF_HUMAN_HEIGHT)
        self:set_look_at(me.noise_x, me.noise_y, z, HIGH, 0.25)
        self:inhibit_look_around(random_float(cx, 2, 4))
        return
    end
    -- If we recently saw an enemy, look towards where we last saw them
    if not self:is_looking_at_spot(MEDIUM) and self:since_enemy() < 0.25 then
        self:clear_look_at()
        local x, y, z = self.enemy_x, self.enemy_y, self.enemy_z
        -- find enemy position on the ground
        if host.simple_ground_at(cx, x, y, z) then
            z = f32(answer.z + HALF_HUMAN_HEIGHT)
            self:set_look_at(x, y, z, MEDIUM, f32(random_float(cx, 2, 3)), true)
            return
        end
    end
    -- Look at nearby enemy noises
    if self:update_look_at_noise() then
        return
    end
    if self:is_not_moving() then
        if self:is_using_sniper_rifle() then
            watch_through_scope(self)
        end
        watch_approach_points(self)
        return
    end
    -- Glance at "encouter spots" as we move past them
    if body.encounter_area == 0 or self:is_safe() or self:is_looking_at_spot(LOW) then
        return
    end
    -- allow a short time to look where we're going
    if me.time < self.spot_check_timestamp then
        return
    end
    -- lower skills have exponentially longer delays a double in the original, and the published
    -- build rounds it once, over the call
    local asleep = 1 - me.skill
    asleep = asleep * asleep
    asleep = f32(asleep * asleep)
    self.spot_check_timestamp = f32(me.time + asleep * random_float(cx, 10, 30))
    if host.pick_encounter_spot(cx) then
        -- glance at the spot for minimum time
        self:set_look_at(answer.x, answer.y, answer.z, LOW, 0, true, 10)
    end
end
