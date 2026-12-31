--- The legs and the hands of a bot: the buttons and speeds of its next command.

local bots = ...

local me, body = bots.me, bots.body
local Mind = bots.Mind
local f32 = bots.f32
local band, bor, bnot, bxor = bit.band, bit.bor, bit.bnot, bit.bxor

local IN_ATTACK, IN_JUMP, IN_FORWARD, IN_BACK = 1, 2, 8, 16
local IN_USE, IN_MOVELEFT, IN_MOVERIGHT = 32, 512, 1024
local IN_ATTACK2, IN_RELOAD = 2048, 8192

local FL_ONGROUND = 512

-- GetMoveSpeed
local WALK_SPEED = f32(0.4)
local JUMP_INTERVAL, JUMP_SANITY_INTERVAL = f32(0.9), f32(0.3)

--- MAX_POSTURE_STACK
local POSTURES = 8
local postures = ffi.cast("int32_t *", body.postures)

local function move_speed()
    if body.running or body.crouching then
        return me.max_speed
    end
    return f32(WALK_SPEED * me.max_speed)
end

--- The same as CBot::ClearMovement.
function Mind:clear_movement()
    body.forward_speed, body.strafe_speed, body.vertical_speed = 0, 0, 0
    body.buttons = 0
end

function Mind:move_forward()
    body.forward_speed = move_speed()
    body.buttons = band(bor(body.buttons, IN_FORWARD), bnot(IN_BACK))
end

function Mind:move_backward()
    body.forward_speed = -move_speed()
    body.buttons = band(bor(body.buttons, IN_BACK), bnot(IN_FORWARD))
end

function Mind:strafe_left()
    body.strafe_speed = -move_speed()
    body.buttons = band(bor(body.buttons, IN_MOVELEFT), bnot(IN_MOVERIGHT))
end

function Mind:strafe_right()
    body.strafe_speed = move_speed()
    body.buttons = band(bor(body.buttons, IN_MOVERIGHT), bnot(IN_MOVELEFT))
end

function Mind:is_jumping()
    local since = me.time - body.jump_timestamp
    -- if long time after last jump, we can't be jumping
    if since > 3 then
        return false
    end
    -- a little after our jump, we're jumping until we hit the ground
    return since < 1 or band(me.flags, FL_ONGROUND) == 0
end

--- Returns whether the bot jumps. The time since the last jump is a float difference in the
--- source; here it is a double. The float one is exact when the jump is at most half the time
--- ago, which holds for the limits of 0.9 and 0.3 s once the map has run two seconds.
function Mind:jump(must)
    -- prevent jumping if we're crouched, unless we're in a crouchjump area - jump wins
    if body.last_known_area ~= 0 and band(self.area_attributes, 3) == 1 then
        return false
    end
    if self:is_jumping() or body.crouching then
        return false
    end
    local since = me.time - body.jump_timestamp
    if (not must and since < JUMP_INTERVAL) or since < JUMP_SANITY_INTERVAL then
        return false
    end
    body.buttons = bor(body.buttons, IN_JUMP)
    body.jump_timestamp = me.time
    return true
end

function Mind:crouch()
    body.crouching = true
end

function Mind:stand_up()
    body.crouching = false
end

function Mind:run()
    body.running = true
end

--- The bot runs for `duration` seconds, whatever wants it to walk.
function Mind:force_run(duration)
    self:run()
    self.must_run_timer = bots.start_timer(duration)
end

function Mind:walk()
    -- must run
    body.running = not bots.is_elapsed(self.must_run_timer)
end

function Mind:use_environment()
    body.buttons = bor(body.buttons, IN_USE)
end

function Mind:primary_attack()
    body.buttons = bor(body.buttons, IN_ATTACK)
end

function Mind:clear_primary_attack()
    body.buttons = band(body.buttons, bnot(IN_ATTACK))
end

function Mind:toggle_primary_attack()
    body.buttons = bxor(body.buttons, IN_ATTACK)
end

function Mind:secondary_attack()
    body.buttons = bor(body.buttons, IN_ATTACK2)
end

function Mind:reload()
    body.buttons = bor(body.buttons, IN_RELOAD)
end

function Mind:push_posture()
    local count = body.posture_count
    if count == POSTURES then
        self:print("PushPostureContext() overflow error!\n")
        return
    end
    postures[count] = (body.running and 1 or 0) + (body.crouching and 2 or 0)
    body.posture_count = count + 1
end

function Mind:pop_posture()
    local count = body.posture_count
    if count == 0 then
        self:print("PopPostureContext() underflow error!\n")
        body.running, body.crouching = true, false
        return
    end
    local posture = postures[count - 1]
    body.posture_count = count - 1
    body.running, body.crouching = band(posture, 1) ~= 0, band(posture, 2) ~= 0
end

function Mind:is_not_moving()
    local x, y, z = me.velocity_x, me.velocity_y, me.velocity_z
    return x * x + y * y + z * z < 10 * 10
end
