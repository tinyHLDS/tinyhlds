--- How a bot goes to a ladder, up or down it, and off again.

local bots = ...

local cx, me, body, host, answer = bots.cx, bots.me, bots.body, bots.host, bots.answer
local Mind, ladder = bots.Mind, bots.ladder
local f32, feet_z = bots.f32, bots.feet_z
local band = bit.band
local abs, sqrt = math.abs, math.sqrt

local HALF_HUMAN_WIDTH, HALF_HUMAN_HEIGHT = bots.HALF_HUMAN_WIDTH, bots.HALF_HUMAN_HEIGHT
local NAV_CROUCH = 1
--- GO_LADDER_UP
local GO_LADDER_UP = 4
--- NavRelativeDirType
local FORWARD, RIGHT, LEFT = 0, 1, 3
local DISMOUNT_TIME = f32(0.4)

--- DirectionToVector2D of each NavDirType
local DIRECTION_X = { [0] = 0, 1, 0, -1 }
local DIRECTION_Y = { [0] = -1, 0, 1, 0 }

--- Starts towards the ladder of the node that the bot goes to. The mind keeps what it needs
--- of the ladder.
function Mind:setup_ladder(id, how)
    if self.path_index < 1 or self.path_length == 0 then
        return
    end
    host.read_ladder(cx, id)
    body.encounter_area = 0
    self.area_entered_timestamp = me.time
    self.ladder, self.ladder_timestamp = id, me.time
    local direction = ladder.direction
    self.ladder_direction = direction
    self.ladder_top_x, self.ladder_top_y, self.ladder_top_z = ladder.top_x, ladder.top_y, ladder.top_z
    self.ladder_bottom_x, self.ladder_bottom_y = ladder.bottom_x, ladder.bottom_y
    self.ladder_bottom_z = ladder.bottom_z
    self.ladder_forward, self.ladder_left = ladder.top_forward, ladder.top_left
    self.ladder_right, self.ladder_behind = ladder.top_right, ladder.top_behind

    local x, y = DIRECTION_X[direction], DIRECTION_Y[direction]
    local ahead = bots.DIRECTION_ANGLE[direction]
    local behind = bots.DIRECTION_ANGLE[band(direction + 2, 3)]
    if how == GO_LADDER_UP then
        self.ladder_state, self.ladder_faces_in = bots.APPROACH_ASCENDING, true
        self:print("APPROACH_ASCENDING_LADDER\n")
        self.goal_x = f32(self.ladder_bottom_x + 2 * HALF_HUMAN_WIDTH * x)
        self.goal_y = f32(self.ladder_bottom_y + 2 * HALF_HUMAN_WIDTH * y)
        self.goal_z = self.ladder_bottom_z
        self.look_ahead_angle = behind
        return
    end
    -- try to mount ladder "face out" first
    local top_x, top_y, top_z = self.ladder_top_x, self.ladder_top_y, self.ladder_top_z
    self.goal_x = f32(top_x - 2 * HALF_HUMAN_WIDTH * x)
    self.goal_y = f32(top_y - 2 * HALF_HUMAN_WIDTH * y)
    self.goal_z = top_z
    self.ladder_state = bots.APPROACH_DESCENDING
    -- The source traces from the top to the goal. The original build of cs.so (SetupLadderMovement)
    -- loads the goal for the end of the trace before it moves the goal, so the trace has no length
    -- and the bot nearly always faces out.
    if host.trace_past_ladder(cx, top_x, top_y, top_z, top_x, top_y, top_z) == 1 then
        self:print("APPROACH_DESCENDING_LADDER (face out)\n")
        self.ladder_faces_in = false
        self.look_ahead_angle = ahead
    else
        self:print("APPROACH_DESCENDING_LADDER (face in)\n")
        self.ladder_faces_in = true
        self.look_ahead_angle = behind
        self.goal_x = f32(top_x + HALF_HUMAN_WIDTH * x)
        self.goal_y = f32(top_y + HALF_HUMAN_WIDTH * y)
    end
end

--- The height at which the way up or down ends: the end of the ladder, or what is in front.
local function find_ladder_end(mind, is_up)
    host.read_ladder(cx, mind.ladder)
    local x, y, to_x, to_y, to_z = mind.ladder_top_x, mind.ladder_top_y, 0, 0, 0
    if is_up then
        to_x, to_y, to_z = x, y, mind.ladder_top_z
        x, y = mind.ladder_bottom_x, mind.ladder_bottom_y
    else
        to_x, to_y, to_z = mind.ladder_bottom_x, mind.ladder_bottom_y, mind.ladder_bottom_z
    end
    local fraction = host.trace_past_ladder(cx, x, y, me.z, to_x, to_y, to_z)
    mind.ladder_end_z = fraction == 1 and to_z or f32(me.z + fraction * (to_z - me.z))
end

--- The bot is off the ladder, or near its end: on to the area it leads to.
local function leave_at_bottom(mind)
    mind.ladder_state = bots.MOVE_TO_DESTINATION
    local x, y = mind.ladder_bottom_x, mind.ladder_bottom_y
    host.closest_point(cx, mind:path_area(mind.path_index), x, y, mind.ladder_bottom_z)
    local direction = mind.ladder_direction
    mind.goal_x = f32(answer.x + HALF_HUMAN_WIDTH * DIRECTION_X[direction])
    mind.goal_y = f32(answer.y + HALF_HUMAN_WIDTH * DIRECTION_Y[direction])
    mind.goal_z = answer.z
    mind:print("MOVE_TO_DESTINATION\n")
end

--- Whether the bot, on its way down, is already at the foot of the ladder.
local function has_fallen(mind)
    if feet_z() > mind.ladder_bottom_z + HALF_HUMAN_HEIGHT then
        return false
    end
    mind:print("Fell from ladder.\n")
    leave_at_bottom(mind)
    return true
end

--- How far the goal is, how far along the ladder's direction, and how far beside it.
local function from_goal(mind)
    local x, y = me.x - mind.goal_x, me.y - mind.goal_y
    local dir_x, dir_y = DIRECTION_X[mind.ladder_direction], DIRECTION_Y[mind.ladder_direction]
    return sqrt(x * x + y * y), x * dir_x + y * dir_y, abs(y * dir_x - x * dir_y)
end

--- What UpdateLadderMovement does in each LadderTraversalState. Each returns false when the
--- ladder is behind the bot, or when it lost it.
local steps = {}

steps[bots.APPROACH_ASCENDING] = function(mind)
    local distance, ahead, beside = from_goal(mind)
    -- make sure we are centered on the ladder before climbing it
    local approached = ahead < 0 and beside < 10 and distance < 25
    -- small radius will just slow them down a little for more accuracy in hitting their spot
    if distance < 50 then
        mind:walk()
        mind:stand_up()
    end
    -- if we fall off the ladder, or grabbed it early, notice
    if me.is_on_ladder then
        mind.ladder_state = bots.ASCEND
        mind:print("ASCEND_LADDER\n")
        find_ladder_end(mind, true)
    elseif approached then
        mind.ladder_state = bots.FACE_ASCENDING
        mind:print("FACE_ASCENDING_LADDER\n")
    else
        mind:move_towards(mind.goal_x, mind.goal_y)
    end
    return true
end

steps[bots.APPROACH_DESCENDING] = function(mind)
    if has_fallen(mind) then
        return true
    end
    local distance, ahead, beside = from_goal(mind)
    local approached = ahead > 0 and beside < 10 and distance < 25
    -- if approaching ladder from the side or "ahead", walk
    if mind.ladder_behind ~= body.last_known_area and not body.crouching and distance < 150 then
        mind:walk()
    end
    if me.is_on_ladder then
        -- we slipped onto the ladder - climb it
        mind.ladder_state = bots.DESCEND
        mind:run()
        mind:print("DESCEND_LADDER\n")
        find_ladder_end(mind, false)
    elseif approached then
        mind.ladder_state = bots.FACE_DESCENDING
        mind:print("FACE_DESCENDING_LADDER\n")
    else
        mind:move_towards(mind.goal_x, mind.goal_y)
    end
    return true
end

--- Whether the bot looks at a point, up to 5 degrees to a side.
--- UTIL_VecToAngles: unlike UTIL_VecToYaw, the yaw keeps its fraction.
local function is_facing(x, y, z)
    host.vec_to_angles(cx, f32(x - me.x), f32(y - me.y), f32(z - me.z))
    return abs(bots.normalize_angle(body.yaw - answer.y)) < 5
end

steps[bots.FACE_ASCENDING] = function(mind)
    if is_facing(mind.ladder_bottom_x, mind.ladder_bottom_y, mind.ladder_bottom_z) then
        -- point towards ladder
        mind:run()
        mind:reset_stuck_monitor()
        mind.ladder_state = bots.MOUNT_ASCENDING
        mind:print("MOUNT_ASCENDING_LADDER\n")
    end
    return true
end

steps[bots.FACE_DESCENDING] = function(mind)
    if is_facing(mind.ladder_top_x, mind.ladder_top_y, mind.ladder_top_z) then
        mind.ladder_state = bots.MOUNT_DESCENDING
        mind:reset_stuck_monitor()
        mind:print("MOUNT_DESCENDING_LADDER\n")
    end
    return true
end

steps[bots.MOUNT_ASCENDING] = function(mind)
    if me.is_on_ladder then
        mind.ladder_state = bots.ASCEND
        mind:print("ASCEND_LADDER\n")
        find_ladder_end(mind, true)
    end
    -- move toward ladder mount point
    mind:move_forward()
    return true
end

steps[bots.MOUNT_DESCENDING] = function(mind)
    if has_fallen(mind) then
        return true
    end
    if me.is_on_ladder then
        mind.ladder_state = bots.DESCEND
        mind:print("DESCEND_LADDER\n")
        find_ladder_end(mind, false)
    end
    mind:move_forward()
    return true
end

steps[bots.ASCEND] = function(mind)
    -- run, so we can make our dismount jump to the side, if necessary
    mind:run()
    -- if our destination area requires us to crouch, do it
    if band(mind:path_attributes(mind.path_index), NAV_CROUCH) ~= 0 then
        mind:crouch()
    end
    if feet_z() >= mind.ladder_end_z then
        -- we reached the end - dismount
        mind.ladder_state = bots.DISMOUNT_ASCENDING
        mind:print("DISMOUNT_ASCENDING_LADDER\n")
        local area = mind:path_area(mind.path_index)
        if area == mind.ladder_forward then
            mind.ladder_dismount = FORWARD
        elseif area == mind.ladder_left then
            mind.ladder_dismount = LEFT
        elseif area == mind.ladder_right then
            mind.ladder_dismount = RIGHT
        end
        mind.ladder_dismount_timestamp = me.time
    elseif not me.is_on_ladder then
        -- we fall off the ladder, repath
        mind:destroy_path()
        return false
    end
    -- move up ladder
    mind:move_forward()
    return true
end

steps[bots.DESCEND] = function(mind)
    mind:run()
    if not me.is_on_ladder or feet_z() <= mind.ladder_end_z + HALF_HUMAN_HEIGHT then
        -- we reached the bottom, or we fell off
        leave_at_bottom(mind)
    end
    -- move down ladder
    mind:move_forward()
    return true
end

steps[bots.DISMOUNT_ASCENDING] = function(mind)
    if me.time - mind.ladder_dismount_timestamp >= DISMOUNT_TIME then
        mind.ladder_state = bots.MOVE_TO_DESTINATION
        host.closest_point(cx, mind:path_area(mind.path_index), me.x, me.y, me.z)
        mind.goal_x, mind.goal_y, mind.goal_z = answer.x, answer.y, answer.z
        mind:print("MOVE_TO_DESTINATION\n")
    end
    -- We should already be facing the dismount point
    local way, faces_in = mind.ladder_dismount, mind.ladder_faces_in
    if way == FORWARD then
        if faces_in then
            mind:move_forward()
        else
            mind:move_backward()
        end
    elseif (way == LEFT) == faces_in then
        mind:strafe_left()
    else
        mind:strafe_right()
    end
    return true
end

steps[bots.MOVE_TO_DESTINATION] = function(mind)
    if host.area_contains(cx, mind:path_area(mind.path_index)) then
        -- successfully traversed ladder and reached destination area
        -- exit ladder state machine
        mind:print("Ladder traversed.\n")
        mind.ladder = 0
        -- incrememnt path index to next step beyond this ladder
        mind:set_path_index(mind.path_index + 1)
        return false
    end
    mind:move_towards(mind.goal_x, mind.goal_y)
    return true
end

--- Returns true while the bot is busy with a ladder.
function Mind:update_ladder()
    if self.ladder == 0 then
        return false
    end
    local state = self.ladder_state
    local is_mounting = state == bots.MOUNT_ASCENDING or state == bots.MOUNT_DESCENDING
    local is_facing_it = state == bots.FACE_ASCENDING or state == bots.FACE_DESCENDING

    local gives_up = false
    if me.time - self.ladder_timestamp > 10 then
        self:print("Ladder timeout!\n")
        gives_up = true
    elseif self.is_stuck and not is_mounting and not is_facing_it then
        self:print("Giving up ladder - stuck\n")
        gives_up = true
    end
    if gives_up then
        -- jump off ladder and give up
        self:jump(true)
        self:wiggle()
        self:reset_stuck_monitor()
        self:destroy_path()
        self:run()
        return false
    end
    self:reset_stuck_monitor()

    -- check if somehow we totally missed the ladder
    if is_mounting or state == bots.ASCEND or state == bots.DESCEND then
        local x, y = self.ladder_top_x - me.x, self.ladder_top_y - me.y
        if x * x + y * y > 200 * 200 then
            self:print("Missed ladder\n")
            self:jump(true)
            self:destroy_path()
            self:run()
            return false
        end
    end
    self.area_entered_timestamp = me.time
    return steps[state](self)
end
