--- What a bot does about the noises of enemies: it looks there, or goes there.

local bots = ...

local cx, me, body, host, answer = bots.cx, bots.me, bots.body, bots.host, bots.answer
local Mind = bots.Mind
local f32, length = bots.f32, bots.length
local random_float = host.random_float
local abs = math.abs

local MEDIUM, HIGH = bots.PRIORITY_MEDIUM, bots.PRIORITY_HIGH
local HALF_HUMAN_HEIGHT = bots.HALF_HUMAN_HEIGHT
local FRIEND_FACTOR = f32(0.05)

--- A bot cannot "hear" a noise until its reaction time has elapsed.
local function is_noise_heard()
    return me.noise_timestamp > 0 and me.time - me.noise_timestamp >= me.reaction_time
end

--- How far a bot is from a point.
local function distance_to(x, y, z)
    return length(x - me.x, y - me.y, z - me.z)
end

--- Listens for enemy noises, and determines if the bot should react to them. Returns how far the
--- noise is if the bot should move to investigate.
function Mind:should_investigate_noise()
    if me.is_noise_checked then
        return nil
    end
    -- don't investigate noises during safe time
    if not self:is_well_past_safe() then
        return nil
    end
    if self:current_disposition() ~= bots.ENGAGE_AND_INVESTIGATE then
        return nil
    end
    if not is_noise_heard() or me.time - me.noise_check_timestamp < 0.25 then
        return nil
    end
    host.note_noise_check(cx, me.time, false)
    local distance = distance_to(me.noise_x, me.noise_y, me.noise_z)
    -- a noise of another storey
    if abs(me.noise_z - me.z) > 120 then
        local travel = host.travel_distance(cx, me.noise_area, bots.SAFEST_ROUTE)
        host.note_noise_check(cx, me.time, true)
        if travel < 0 or travel > 1500 then
            return nil
        end
        if distance <= travel then
            distance = f32(travel)
        end
    end
    -- if we are hiding, only react to noises very nearby, depending on how aggressive we are
    if self:is_at_hiding_spot() and distance > 100 + 400 * me.aggression then
        return nil
    end
    -- chance of investigating is inversely proportional to distance
    local chance = f32(1 - distance / 2000)
    -- if we have lots of friends, presumably one of them is closer and will check it out
    if me.friends_remaining >= 3 then
        chance = f32(chance - math.min(FRIEND_FACTOR * me.friends_remaining, 0.5))
    end
    return random_float(cx, 0, 1) <= chance and distance or nil
end

--- Whether the bot hears nearby threatening enemy gunfire, at most `range` away.
function Mind:can_hear_gunfire(range)
    -- only attend to noise if it just happened
    if me.time - me.noise_timestamp > 0.5 or me.noise_priority < HIGH then
        return false
    end
    local x, y, z = me.x - me.noise_x, me.y - me.noise_y, me.z - me.noise_z
    local distance = x * x + y * y + z * z
    if range and distance > range * range then
        return false
    end
    -- if we dont have line of sight, it's not threatening (cant get shot)
    if not host.can_see_noise(cx) then
        return false
    end
    if body.is_attacking and body.enemy ~= 0 and host.position_of(cx, body.enemy) then
        -- gunfire is only threatening if it is closer than our current enemy
        x, y, z = me.x - answer.x, me.y - answer.y, me.z - answer.z
        return distance <= x * x + y * y + z * z - 100 * 100
    end
    return true
end

--- Whether the bot saw an enemy nearby a short while ago.
local function is_threat_near(mind)
    if mind:since_enemy() >= 5 then
        return false
    end
    local x, y, z = me.x - mind.enemy_x, me.y - mind.enemy_y, me.z - mind.enemy_z
    return x * x + y * y + z * z < 750 * 750
end

--- Returns true if the bot decided to look towards the most recent noise.
function Mind:update_look_at_noise()
    if not is_noise_heard() or me.time - me.noise_timestamp > 0.5 then
        return false
    end
    local is_hiding = self:is_at_hiding_spot()
    local x, y, z = me.noise_x, me.noise_y, me.noise_z
    -- if line of sight is blocked, bend it
    if not (not is_hiding and is_threat_near(self)) and not host.can_see_noise(cx) then
        if not host.bend_to_noise(cx) then
            return false
        end
        x, y, z = answer.x, answer.y, answer.z
    end
    -- it's always important to look at enemy noises, because they come from ... enemies!
    local priority = me.noise_priority == HIGH and HIGH or MEDIUM
    -- look longer if we're hiding
    local low, high = 1, 2
    if is_hiding then
        low, high = 2, 5
        -- if there is only one enemy left, look for a long time
        if me.enemies_remaining == 1 then
            low, high = 5, 15
        end
    end
    local duration = f32(random_float(cx, low, high))
    self:set_look_at(x, y, f32(z + HALF_HUMAN_HEIGHT), priority, duration, true)
    return true
end

-- The state of a bot that goes to a noise.

local investigate = bots.states[bots.INVESTIGATE_NOISE]
investigate.name = "InvestigateNoise"

function Mind:investigate_noise()
    self:set_state(bots.INVESTIGATE_NOISE)
end

--- Move towards currently heard noise. The original reads a null pointer when there is no noise at
--- all, which no way here leads to.
local function attend_noise(mind)
    if not is_noise_heard() then
        return
    end
    -- remember where the noise we heard was
    local x, y, z = me.noise_x, me.noise_y, me.noise_z
    mind.check_noise_x, mind.check_noise_y, mind.check_noise_z = x, y, z
    -- tell our teammates (unless the noise is obvious, like gunfire)
    if
        mind:is_well_past_safe()
        and mind:has_not_seen_enemy_for_long()
        and me.noise_priority ~= HIGH
    then
        mind:heard_noise(x, y, z)
    end
    -- figure out how to get to the noise
    mind:print("Attending to noise...\n")
    mind:compute_path(me.noise_area, true, x, y, z, bots.SAFEST_ROUTE)
    -- consume the noise
    host.forget_noise(cx)
end

function investigate.enter(mind)
    attend_noise(mind)
end

function investigate.update(mind)
    local x, y, z = mind.check_noise_x, mind.check_noise_y, mind.check_noise_z
    local new_distance = mind:should_investigate_noise()
    if new_distance then
        local dx, dy, dz = x - me.x, y - me.y, z - me.z
        local much_closer = new_distance + 100
        if dx * dx + dy * dy + dz * dz > much_closer * much_closer then
            -- new sound is closer
            attend_noise(mind)
            x, y, z = mind.check_noise_x, mind.check_noise_y, mind.check_noise_z
        end
    end
    -- if the pathfind fails, give up
    if mind.path_length == 0 then
        mind:idle()
        return
    end
    mind:update_look_around()

    local distance = distance_to(x, y, z)
    -- if we dont have many friends left, or we are alone, and we are near noise source, sneak
    -- quietly
    local is_sneaking = mind:is_using_knife() or distance < 1500 and me.friends_remaining <= 2
    if is_sneaking and not mind:is_hurrying() then
        mind:walk()
    else
        mind:run()
    end
    -- if we can see the noise position and we're close enough to it and looking at it, we don't
    -- need to actually move there (it's checked enough)
    if
        distance < 200
        and bots.is_looking_at_position(x, y, z)
        and host.is_visible(cx, x, y, z, false)
    then
        mind:print("Noise location is clear.\n")
        mind:idle()
        return
    end
    -- move towards noise
    if mind:follow_path(true) ~= bots.PROGRESSING then
        mind:idle()
    end
end

function investigate.exit(mind)
    -- reset to run mode in case we were sneaking about
    mind:run()
end
