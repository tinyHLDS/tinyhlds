--- How a bot follows its path to the end.

local bots = ...

local cx, me, body, host, answer = bots.cx, bots.me, bots.body, bots.host, bots.answer
local Mind = bots.Mind
local feet_z = bots.feet_z
local band = bit.band
local min, sqrt = math.min, math.sqrt
local closest_point = host.closest_point

local NAV_CROUCH, NAV_JUMP = 1, 2
local JUMP_CROUCH_HEIGHT = bots.JUMP_CROUCH_HEIGHT
--- How far ahead a bot looks along its path.
local LOOK_AHEAD = 500

--- PathResult
local PROGRESSING, END_OF_PATH, PATH_FAILURE = 0, 1, 2
bots.PROGRESSING = PROGRESSING

-- m_path: node `i` of slot `s` is at `s * 256 + i`.
local paths = ffi.cast("const Paths *", bots.paths)
local path_x = ffi.cast("const float *", paths.x)
local path_y = ffi.cast("const float *", paths.y)
local path_z = ffi.cast("const float *", paths.z)
local path_area = ffi.cast("const int32_t *", paths.area)
local path_attributes = ffi.cast("const int32_t *", paths.attributes)
local path_ladder = ffi.cast("const int32_t *", paths.ladder)
local path_how = ffi.cast("const int32_t *", paths.how)

--- The place of the bot's first node in the columns.
local function first_node()
    return me.slot * 256
end

function Mind:path_area(i)
    return path_area[first_node() + i]
end

function Mind:path_attributes(i)
    return path_attributes[first_node() + i]
end

--- The end of the path, for a bot that has one.
function Mind:path_end()
    local last = first_node() + self.path_length - 1
    return path_x[last], path_y[last], path_z[last]
end

--- Return estimated distance left to travel along path
function Mind:path_distance_remaining()
    if self.path_length == 0 then
        return -1
    end
    local distance, x, y, z = 0
    for i = min(self.path_index, self.path_length - 1), self.path_length - 1 do
        host.area_center(cx, self:path_area(i))
        if x then
            distance = distance + bots.length(answer.x - x, answer.y - y, answer.z - z)
        end
        x, y, z = answer.x, answer.y, answer.z
    end
    return distance
end

function Mind:destroy_path()
    self.path_length, self.ladder = 0, 0
end

function Mind:set_path_index(index)
    index = min(index, self.path_length - 1)
    self.path_index = index
    self.area_entered_timestamp = me.time
    local node = first_node() + index
    if path_ladder[node] ~= 0 then
        self:setup_ladder(path_ladder[node], path_how[node])
        return
    end
    -- get our "encounter spots" for this leg of the path
    if index >= 2 then
        host.set_encounter(cx, path_area[node - 2], path_area[node - 1], path_area[node])
    else
        body.encounter_area = 0
    end
    self.ladder = 0
end

--- Finds the way to an area, or to a point in it. The search is in Rust. Returns false when
--- there is none, or when the bot looked for one a moment ago.
function Mind:compute_path(area, has_goal, x, y, z, route)
    -- Throttle re-pathing
    if not bots.is_elapsed(self.repath_timer) then
        return false
    end
    -- randomize to distribute CPU load
    self.repath_timer = bots.start_timer(host.random_float(cx, 0.4, 0.6))
    self:destroy_path()
    local is_fastest = route == bots.FASTEST_ROUTE
    local found = host.compute_path(cx, area, has_goal, x, y, z, is_fastest)
    if found == 0 then
        return false
    elseif found == 3 then
        self:print("Error building path\n")
        return false
    end
    self.path_index, self.path_length = 1, answer.count
    self.area_entered_timestamp = me.time
    body.encounter_area = 0
    self.goal_x, self.goal_y, self.goal_z = answer.x, answer.y, answer.z
    local node = first_node() + 1
    if found == 2 and path_ladder[node] ~= 0 then
        self:setup_ladder(path_ladder[node], path_how[node])
    end
    return true
end

--- Whether the bot goes up to a place where it has to jump.
local function is_near_jump(mind)
    local index = mind.path_index
    if index == 0 or index >= mind.path_length then
        return false
    end
    local node = first_node() + index
    return band(path_attributes[node - 1], NAV_JUMP) ~= 0 and path_z[node] - path_z[node - 1] > 0
end

--- Crouches where the areas just ahead ask for it, and stands up where they do not.
local function update_crouch(mind, behind)
    local first = first_node()
    -- if we are in a crouch area, crouch, unless the next area is a jump area
    for node = first + behind, first + mind.path_length - 1 do
        local attributes = path_attributes[node]
        if band(attributes, NAV_JUMP) ~= 0 then
            break
        end
        closest_point(cx, path_area[node], me.x, me.y, me.z)
        local x, y = answer.x - me.x, answer.y - me.y
        if x * x + y * y > 50 * 50 then
            break
        end
        if band(attributes, NAV_CROUCH) ~= 0 then
            mind:crouch()
            return
        end
    end
    if not mind:is_jumping() then
        mind:stand_up()
    end
end

--- The yaw towards a point `LOOK_AHEAD` units along the path, or where the path changes.
--- The original rounds only the way to that point, so the sums before it stay doubles.
local function look_ahead_yaw(mind)
    local first, index, length = first_node(), mind.path_index, mind.path_length
    if index == 0 then
        return host.vec_to_yaw(cx, path_x[first + 1], path_y[first + 1])
    end
    local node, last = first + index, first + length - 1
    if index >= length then
        return host.vec_to_yaw(cx, path_x[last] - me.x, path_y[last] - me.y)
    end
    local x, y = path_x[node] - me.x, path_y[node] - me.y
    if
        path_ladder[node] ~= 0
        or is_near_jump(mind)
        or x * x + y * y >= LOOK_AHEAD * LOOK_AHEAD
    then
        return host.vec_to_yaw(cx, x, y)
    end
    local along = sqrt(x * x + y * y)
    -- if we get to the end, the last node is the place to look at
    x, y = path_x[last], path_y[last]
    for next = node + 1, last do
        local from_x, from_y = path_x[next - 1], path_y[next - 1]
        local delta_x, delta_y = path_x[next] - from_x, path_y[next] - from_y
        local segment = sqrt(delta_x * delta_x + delta_y * delta_y)
        if along + segment >= LOOK_AHEAD then
            -- interpolate between points to keep look ahead point at fixed distance
            local t = (LOOK_AHEAD - along) / (segment + along)
            if t <= 0 then
                x, y = from_x, from_y
            elseif t >= 1 then
                x, y = path_x[next], path_y[next]
            else
                x, y = from_x + t * delta_x, from_y + t * delta_y
            end
            break
        end
        -- if we need to look at a ladder or a jump, do not look past it
        if path_ladder[next] ~= 0 or band(path_attributes[next], NAV_JUMP) ~= 0 then
            x, y = path_x[next], path_y[next]
            break
        end
        along = along + segment
    end
    return host.vec_to_yaw(cx, x - me.x, y - me.y)
end

local function is_friend_in_the_way(mind)
    if bots.is_elapsed(mind.friend_timer) then
        mind.friend_timer = bots.start_timer(0.5)
        mind.is_friend_in_the_way =
            host.is_friend_in_the_way(cx, mind.goal_x, mind.goal_y, mind.goal_z)
    end
    return mind.is_friend_in_the_way
end

--- Waits behind a friend who is in the way, but not forever.
local function be_polite(mind)
    -- dont avoid friends if we are attacking
    if not body.is_attacking and is_friend_in_the_way(mind) then
        if not mind.is_waiting_behind_friend then
            mind.is_waiting_behind_friend = true
            mind.polite_timer = bots.start_timer(5 - 3 * me.aggression)
        elseif bots.is_elapsed(mind.polite_timer) then
            -- tired of waiting for our friend - repath
            mind.is_waiting_behind_friend = false
            mind:reset_stuck_monitor()
            mind:destroy_path()
        end
    elseif mind.is_waiting_behind_friend then
        -- we're done waiting for our friend
        mind.is_waiting_behind_friend = false
        mind:reset_stuck_monitor()
    end
end

--- Whether the path is too high above the bot to get back to it.
local function is_below_path(mind)
    local feet = feet_z()
    if mind.goal_z - feet <= JUMP_CROUCH_HEIGHT then
        return false
    end
    local x, y = me.x - mind.goal_x, me.y - mind.goal_y
    if x * x + y * y >= 75 * 75 then
        return false
    end
    local index = mind.path_index
    return index >= mind.path_length - 1
        or path_z[first_node() + index + 1] - feet > JUMP_CROUCH_HEIGHT
end

--- How close the bot is to the end of its path: whether it is there, and whether it almost is.
local function check_end(mind, allows_speed_change)
    local last = first_node() + mind.path_length - 1
    local x = path_x[last] - me.x
    local y = path_y[last] - me.y
    local z = path_z[last] - feet_z()
    local distance = x * x + y * y + z * z
    -- walk as we get close to the goal position to ensure we hit it
    if distance < 200 * 200 and allows_speed_change and not body.crouching then
        mind:walk()
    end
    return distance < 20 * 20, distance < 50 * 50
end

--- Moves along the path. Returns a PathResult.
function Mind:follow_path(allows_speed_change)
    if self.path_length == 0 then
        return PATH_FAILURE
    end
    if me.bot_walk ~= 0 then
        self:walk()
    end
    -- If we are navigating a ladder, it overrides all other path movement until complete
    if self:update_ladder() then
        return PROGRESSING
    end
    -- ladder failure can destroy the path
    if self.path_length == 0 then
        return PATH_FAILURE
    end
    -- we are not supposed to be on a ladder - if we are, jump off
    if me.is_on_ladder then
        self:jump(true)
    end

    local is_near_end = false
    if self.path_index >= self.path_length - 1 then
        local is_there
        is_there, is_near_end = check_end(self, allows_speed_change)
        if is_there then
            self:destroy_path()
            if allows_speed_change then
                self:run()
            end
            return END_OF_PATH
        end
    end

    -- To keep us moving smoothly, we will move towards a point farther ahead of us down the path.
    local x, y, z = self.goal_x, self.goal_y, self.goal_z
    local behind = host.find_path_point(cx, 300, self.path_index, x, y, z)
    local index = answer.count
    x, y, z = answer.x, answer.y, answer.z
    self.goal_x, self.goal_y, self.goal_z = x, y, z
    if behind < 0 then
        behind = 0
    end

    -- if goal position is near to us, we must be about to go around a corner - so look ahead!
    if
        self.path_index < self.path_length - 1 and bots.are_near(x, y, z, me.x, me.y, me.z, 100)
    then
        self:clear_look_at()
        self:inhibit_look_around(0.5)
    end
    -- if we moved to a new node on the path, setup movement
    if index > self.path_index then
        self:set_path_index(index)
    end
    if self.ladder == 0 then
        update_crouch(self, behind)
    end

    -- compute our forward facing angle
    x, y, z = self.goal_x, self.goal_y, self.goal_z
    self.forward_angle = host.vec_to_yaw(cx, x - me.x, y - me.y)
    self.look_ahead_angle = look_ahead_yaw(self)

    -- adjust the goal to dodge obstacles, unless the bot is on its way to a jump
    local adjusted_x, adjusted_y, adjusted_z = x, y, z
    if not is_near_end and not is_near_jump(self) and not self:is_jumping() then
        host.avoid_obstacles(cx, self.forward_angle, x, y, z)
        adjusted_x, adjusted_y, adjusted_z = answer.x, answer.y, answer.z
    end
    -- draw debug visualization
    if me.bot_traceview == 10 then
        host.draw_path(cx, self.path_index, adjusted_x, adjusted_y, adjusted_z)
    end

    be_polite(self)
    -- if we have not given up on our friend, or got tired of waiting, go on
    if not self.is_waiting_behind_friend or bots.is_elapsed(self.polite_timer) then
        self:move_towards(adjusted_x, adjusted_y)
        -- if we're stuck, try to get un-stuck
        if self.is_stuck and not self:is_jumping() then
            self:wiggle()
        end
    end

    -- if our goal is high above us, we must have fallen
    local did_fall = is_below_path(self)
    if did_fall or me.time - self.area_entered_timestamp > 5 then
        if did_fall then
            self:print("I fell off!\n")
        end
        if not me.is_watched then
            -- nobody reads why
        elseif self.path_index < self.path_length - 1 then
            local area = host.area_id(cx, self:path_area(self.path_index))
            self:print("Giving up trying to get to area #", area, "\n")
        else
            self:print("Giving up trying to get to end of path\n")
        end
        self:run()
        self:stand_up()
        self:destroy_path()
        return PATH_FAILURE
    end
    return PROGRESSING
end
