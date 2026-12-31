--- The mind of a bot: what it remembers, and the small questions that every other file asks.
---
--- Rust calls `bots.spawn`, `bots.think` and `bots.touch` for one bot at a time. Before each
--- call it fills `bots.me` (what the bot knows, see senses.rs) and `bots.body` (what it does).
--- `bots.host` has the functions of host.rs, each of which gets `bots.cx` first.
---
--- Numbers here are doubles and those of the original are floats, so what the original keeps in a
--- float goes through `f32` before it is kept.

local bots = ...

local bit, math = bit, math
local band = bit.band
local sqrt, abs, min = math.sqrt, math.abs, math.min

ffi.cdef(bots.cdef)

-- The scripts branch a lot. With its own settings LuaJIT compiles almost every mix of branches
-- as a trace of its own, and at 1000 traces it throws all of them away and starts again.
-- A trace takes about 4 KB, and most of them are for mixes that hardly ever come back. A mix has
-- to come 200 times (at most 254 is possible), and 2000 traces are the most memory they get. More
-- traces gave no speed.
if jit.opt then
    jit.opt.start("hotloop=200", "hotexit=200", "maxtrace=2000", "maxmcode=16384")
end

-- Not the light userdata itself: LuaJIT does not compile a call that gets one.
local cx = ffi.cast("void *", bots.context)
local me = ffi.cast("const Senses *", bots.senses)
local body = ffi.cast("Body *", bots.body)
local functions = ffi.cast("const Host *", bots.host)
local host = {}
for name in bots.host_names:gmatch("%S+") do
    host[name] = functions[name]
end

bots.cx, bots.me, bots.body, bots.host = cx, me, body, host
local answer = ffi.cast("const Answer *", bots.answer)
bots.answer = answer
bots.ladder = ffi.cast("const Ladder *", bots.ladder)

-- The constants of the original that more than one file needs.

--- HalfHumanWidth, HalfHumanHeight, StepHeight and JumpCrouchHeight
bots.HALF_HUMAN_WIDTH = 16
bots.HALF_HUMAN_HEIGHT = 36
bots.STEP_HEIGHT = 18
bots.JUMP_CROUCH_HEIGHT = 58

--- TeamName
bots.TERRORIST, bots.CT = 1, 2

--- GameScenarioType
bots.DEATHMATCH, bots.DEFUSE_BOMB, bots.RESCUE_HOSTAGES = 0, 1, 2
bots.ESCORT_VIP, bots.ESCAPE = 3, 4

--- WeaponClassType
bots.CLASS_PISTOL, bots.CLASS_GRENADE, bots.CLASS_SUB_MACHINE_GUN = 2, 3, 4
bots.CLASS_SHOTGUN, bots.CLASS_MACHINE_GUN, bots.CLASS_RIFLE = 5, 6, 7
bots.CLASS_SNIPER_RIFLE = 8

--- CUnifiedSignals
bots.SIGNAL_BUY, bots.SIGNAL_BOMB = 1, 2

--- RouteType
bots.FASTEST_ROUTE, bots.SAFEST_ROUTE = 0, 1

--- PriorityType
bots.PRIORITY_LOW, bots.PRIORITY_MEDIUM, bots.PRIORITY_HIGH = 0, 1, 2
bots.PRIORITY_UNINTERRUPTABLE = 3

--- DispositionType
local ENGAGE_AND_INVESTIGATE, OPPORTUNITY_FIRE, SELF_DEFENSE, IGNORE_ENEMIES = 0, 1, 2, 3
bots.ENGAGE_AND_INVESTIGATE, bots.OPPORTUNITY_FIRE = ENGAGE_AND_INVESTIGATE, OPPORTUNITY_FIRE
bots.SELF_DEFENSE, bots.IGNORE_ENEMIES = SELF_DEFENSE, IGNORE_ENEMIES

--- TaskType
for number, name in ipairs({
    "SEEK_AND_DESTROY",
    "PLANT_BOMB",
    "FIND_TICKING_BOMB",
    "DEFUSE_BOMB",
    "GUARD_TICKING_BOMB",
    "GUARD_BOMB_DEFUSER",
    "GUARD_LOOSE_BOMB",
    "GUARD_BOMB_ZONE",
    "ESCAPE_FROM_BOMB",
    "HOLD_POSITION",
    "FOLLOW",
    "VIP_ESCAPE",
    "GUARD_VIP_ESCAPE_ZONE",
    "COLLECT_HOSTAGES",
    "RESCUE_HOSTAGES",
    "GUARD_HOSTAGES",
    "GUARD_HOSTAGE_RESCUE_ZONE",
    "MOVE_TO_LAST_KNOWN_ENEMY_POSITION",
    "MOVE_TO_SNIPER_SPOT",
    "SNIPING",
}) do
    bots["TASK_" .. name] = number - 1
end

local cell = ffi.new("float[1]")

--- The float nearest to `x`.
local function f32(x)
    cell[0] = x
    return cell[0]
end
bots.f32 = f32

--- The length of a vector, as the float that Vector::Length returns.
function bots.length(x, y, z)
    return f32(sqrt(x * x + y * y + z * z))
end

function bots.normalize_angle(angle)
    while angle < -180 do
        angle = angle + 360
    end
    while angle > 180 do
        angle = angle - 360
    end
    return angle
end

--- The NavDirType that a yaw comes closest to.
function bots.angle_to_direction(angle)
    while angle < 0 do
        angle = angle + 360
    end
    while angle > 360 do
        angle = angle - 360
    end
    if angle < 45 or angle > 315 then
        return 1
    elseif angle >= 45 and angle < 135 then
        return 2
    elseif angle >= 135 and angle < 225 then
        return 3
    end
    return 0
end

function bots.are_close(ax, ay, az, bx, by, bz, tolerance)
    return abs(ax - bx) < tolerance and abs(ay - by) < tolerance and abs(az - bz) < tolerance
end

--- Whether two points are less than `range` apart: Vector::IsLengthLessThan. The original
--- does not round the differences, here and in the other distances.
function bots.are_near(ax, ay, az, bx, by, bz, range)
    local x, y, z = ax - bx, ay - by, az - bz
    return x * x + y * y + z * z < range * range
end

local Mind = {}
Mind.__index = Mind
bots.Mind = Mind

--- The mind of each slot. A new bot in a slot starts a new one.
local minds = {}
bots.minds = minds

--- A CountdownTimer that nobody started, and how to start one.
local NEVER = -1

--- The mind of the bot that Rust calls for.
function bots.mind()
    local mind = minds[me.slot]
    if mind == nil or mind.id ~= me.id then
        -- What CCSBot::ResetValues leaves alone, and memory is zero to begin with.
        mind = setmetatable({
            id = me.id,
            state = 1,
            look_ahead_angle = 0,
            forward_angle = 0,
            look_x = 0,
            look_y = 0,
            look_z = 0,
            look_duration = 0,
            look_priority = 0,
            look_tolerance = 0,
            look_clear_if_close = false,
            look_timestamp = 0,
            polite_timer = NEVER,
            ignore_enemies_timer = NEVER,
            toss_timer = NEVER,
            goal_x = 0,
            goal_y = 0,
            goal_z = 0,
            stuck_x = 0,
            stuck_y = 0,
            stuck_z = 0,
            ladder_state = 0,
            ladder_dismount = 0,
            ladder_faces_in = false,
            ladder_end_z = 0,
            ladder_timestamp = 0,
            ladder_dismount_timestamp = 0,
            wiggle_direction = 0,
            enemy_x = 0,
            enemy_y = 0,
            enemy_z = 0,
            check_noise_x = 0,
            check_noise_y = 0,
            check_noise_z = 0,
            velocities = { 0, 0, 0, 0, 0 },
            aim_x = 0,
            aim_y = 0,
            aim_z = 0,
            aim_offset_x = 0,
            aim_offset_y = 0,
            aim_offset_z = 0,
            aim_goal_x = 0,
            aim_goal_y = 0,
            aim_goal_z = 0,
            goal_entity = 0,
            retreat_timer = NEVER,
            dodge_state = 0,
            statements = {},
            statement_count = 0,
        }, Mind)
        minds[me.slot] = mind
    end
    return mind
end

--- The parts that Rust keeps are in body.rs.
function Mind:reset()
    self:reset_chatter()
    self.avoid, self.avoid_timestamp = 0, 0
    self.hurry_timer = NEVER
    self.is_stuck = false
    self.stuck_timestamp, self.wiggle_timestamp, self.stuck_jump_timestamp = 0, 0, 0
    self.path_length, self.path_index = 0, 0
    self.area_entered_timestamp = 0
    self.current_area = 0
    body.last_known_area, self.area_attributes = 0, 0
    self.friend_timer = NEVER
    self.is_friend_in_the_way, self.is_waiting_behind_friend = false, false
    self.disposition = ENGAGE_AND_INVESTIGATE
    self.is_waiting_to_toss = false
    self.was_safe = true
    body.enemy, self.is_enemy_visible = 0, false
    body.last_saw_enemy, self.enemy_death_timestamp = 0, 0
    self.enemy_acquire_timestamp, self.visible_enemy_parts = 0, 0
    body.attacker = 0
    self.is_aiming, self.is_rapid_firing = false, false
    self.fire_weapon_timestamp = 0
    self.aim_offset_timestamp, self.aim_spread_timestamp = 0, 0
    self.surprise_delay, self.surprise_timestamp = 0, 0
    body.nearby_enemies, body.nearby_friends = 0, 0
    body.human_friend, body.bomber, body.sees_sniper = 0, 0, false
    self.saw_sniper_timer = NEVER
    body.enemy_place = 0
    body.leader = 0
    self.allow_auto_follow_time = 0
    self.look_around_timestamp, self.inhibit_look_around_timestamp = 0, 0
    self.look_pitch, self.look_pitch_velocity = 0, 0
    self.look_yaw, self.look_yaw_velocity = 0, 0
    self.look_state = bots.NOT_LOOKING
    body.encounter_area = 0
    self.spot_check_timestamp, self.peripheral_timestamp = 0, 0
    self.velocity_index, self.velocity_count = 0, 0
    self.last_x, self.last_y, self.last_z = me.x, me.y, me.z
    body.escort_count, self.escort_timestamp = 0, 0
    body.attacked_timestamp = 0
    host.forget_noise(cx)
    host.forget_order(cx)
    host.note_noise_check(cx, 0, false)
    self.is_waiting_for_hostage = false
    self.wait_timer, self.inhibit_wait_timer = NEVER, NEVER
    self.state_timestamp = 0
    self.task = bots.TASK_SEEK_AND_DESTROY
    self.approach_x, self.approach_y, self.approach_z = 0, 0, 0
    self.is_jump_crouching, self.is_jump_crouched = false, false
    self.jump_crouch_timestamp = 0
    self.must_run_timer = NEVER
    self.repath_timer = NEVER
    self.ladder = 0
    self.hunt_area = 0
    self:stop_attacking()
end

--- Says something about this bot, if `bot_debug` asks for it.
--- Prints the parts joined, and joins them only for a watched bot: no string per think.
function Mind:print(...)
    if me.is_watched then
        host.print(cx, table.concat({ ... }))
    end
end

--- `ends` is the timer's timestamp. A timer that never ran is over.
function bots.is_elapsed(ends)
    return me.time > ends
end

--- The timestamp of a timer that ends in `duration` seconds.
function bots.start_timer(duration)
    return f32(me.time + f32(duration))
end

-- The round, and how the bot feels about it.

function Mind:is_safe()
    return me.round_time < me.safe_time
end

function Mind:is_well_past_safe()
    return me.round_time > 1.25 * me.safe_time
end

function Mind:is_end_of_safe_time()
    return self.was_safe and not self:is_safe()
end

--- The time since the bot last saw an enemy.
function Mind:since_enemy()
    return me.time - body.last_saw_enemy
end

--- The bot sees its enemy now, and remembers where.
function Mind:see_enemy()
    if host.position_of(cx, body.enemy) then
        self.enemy_x, self.enemy_y, self.enemy_z = answer.x, answer.y, answer.z
        body.last_saw_enemy = me.time
    end
end

--- The most enemies that the bot saw lately.
function Mind:nearby_enemy_count()
    return min(me.enemies_remaining, body.nearby_enemies)
end

function Mind:safe_time_remaining()
    return me.safe_time - me.round_time
end

function Mind:has_not_seen_enemy_for_long()
    return self:since_enemy() > 30
end

function Mind:is_hurrying()
    if not bots.is_elapsed(self.hurry_timer) then
        return true
    elseif me.scenario == bots.DEFUSE_BOMB then
        -- if the bomb has been planted, we are in a hurry, CT or T (they could be defusing it!)
        return me.is_bomb_planted
    end
    -- if we are a T and hostages are being rescued, we are in a hurry
    return me.scenario == bots.RESCUE_HOSTAGES
        and me.team == bots.TERRORIST
        and host.are_hostages_being_rescued(cx)
end

--- CCSBot::IsRogue, which the events ask too.
function Mind:rogue()
    return host.is_rogue(cx)
end

function Mind:set_disposition(disposition)
    self.disposition = disposition
    if disposition ~= IGNORE_ENEMIES then
        self.ignore_enemies_timer = NEVER
    end
end

function Mind:current_disposition()
    if not bots.is_elapsed(self.ignore_enemies_timer) then
        return IGNORE_ENEMIES
    end
    return self.disposition
end

--- Where the bot is, as its team calls it, or 0.
function Mind:place()
    return host.place_of_area(cx, body.last_known_area)
end

--- Whether the bot stands in a bomb zone.
function Mind:is_at_bombsite()
    return band(me.signal_state, bots.SIGNAL_BOMB) ~= 0
end
