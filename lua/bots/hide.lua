--- HideState: a bot on its way to a place to hide, and how it waits there.

local bots = ...

local cx, me, body, host, answer = bots.cx, bots.me, bots.body, bots.host, bots.answer
local Mind = bots.Mind
local f32, is_near = bots.f32, bots.are_near
local random_float = host.random_float

local hide = bots.states[bots.HIDE]
hide.name = "Hide"

--- Return true if we are hiding and at our hiding spot
function Mind:is_at_hiding_spot()
    return self.state == bots.HIDE and self.is_at_spot
end

--- Starts the state with the place that the bot hides at, if there is a way to it.
--- Returns false when there is none.
local function go_and_hide(mind, x, y, z, area)
    mind.hide_x, mind.hide_y, mind.hide_z = x, y, z
    -- build a path to our new hiding spot
    if not mind:compute_path(area or host.area_at(cx, x, y, z), true, x, y, z, bots.FASTEST_ROUTE) then
        mind:print("Can't pathfind to hiding spot\n")
        return false
    end
    mind:set_state(bots.HIDE)
    return true
end

--- Where the search for a hiding spot begins: an area and a point in it.
local function search_from(area)
    if area ~= 0 and host.area_center(cx, area) then
        return area, answer.x, answer.y, answer.z
    end
    return body.last_known_area, me.x, me.y, me.z
end

--- What the state remembers of the order to hide.
local function remember_order(mind, area, duration, range, holds)
    mind.hide_area, mind.hide_range = area, range
    mind.hide_duration = f32(duration)
    mind.hide_holds = holds or false
end

--- Move to a hiding spot and wait for `duration` seconds, -1 for a long time.
--- If `area` is 0, hide from where we are.
function Mind:hide(area, duration, range, holds)
    self:destroy_path()
    local source, x, y, z = search_from(area or 0)
    if source == 0 then
        self:print("Hide from area is NULL.\n")
        self:idle()
        return
    end
    range = range or 750
    remember_order(self, source, duration or -1, range, holds)
    -- search around source area for a good hiding spot
    if host.nearby_hiding_spot(cx, x, y, z, source, range, false) then
        x, y, z = answer.x, answer.y, answer.z
    else
        self:print("No available hiding spots.\n")
        -- hide at our current position
        x, y, z = me.x, me.y, me.z
    end
    if not go_and_hide(self, x, y, z) then
        self:idle()
    end
end

--- Move to the given hiding place
function Mind:hide_at(x, y, z, duration, holds)
    local area = host.nearest_area_to(cx, x, y, z)
    if area == 0 then
        self:print("Hiding spot off nav mesh\n")
        self:idle()
        return
    end
    self:destroy_path()
    remember_order(self, area, duration or -1, 750, holds)
    if not go_and_hide(self, x, y, z, area) then
        self:idle()
    end
end

--- Try to hide nearby. Return true if hiding, false if can't hide here.
function Mind:try_to_hide(area, duration, range, holds, nearest)
    local source, x, y, z = search_from(area or 0)
    if source == 0 then
        self:print("Hide from area is NULL.\n")
        return false
    end
    remember_order(self, source, duration, range, holds)
    if not host.nearby_hiding_spot(cx, x, y, z, source, range, nearest) then
        self:print("No available hiding spots.\n")
        return false
    end
    return go_and_hide(self, answer.x, answer.y, answer.z)
end

--- Begin moving to a nearby hidey-hole.
--- NOTE: Do not forget this state may include a very long "move-to" time to get to our hidey
--- spot!
function hide.enter(mind)
    mind.is_at_spot = false
    -- if duration is "infinite", set it to a reasonably long time to prevent infinite camping
    if mind.hide_duration < 0 then
        mind.hide_duration = f32(random_float(cx, 30, 60))
    end
    -- decide whether to "ambush" or not - never set to false so as not to override external
    -- setting
    if random_float(cx, 0, 100) < 50 then
        mind.hide_holds = true
    end
    -- if we are holding position, decide for how long
    mind.hold_time = mind.hide_holds and f32(random_float(cx, 3, 10)) or 0
    mind.heard_enemy = false
    mind.hide_retries = 0
    if body.leader ~= 0 and host.position_of(cx, body.leader) then
        mind.anchor_x, mind.anchor_y, mind.anchor_z = answer.x, answer.y, answer.z
    end
end

--- The bot has waited long enough: a guard goes to another place, and others choose again.
local function stop_waiting(mind)
    if mind.task == bots.TASK_GUARD_LOOSE_BOMB then
        -- if we're guarding the loose bomb, continue to guard it but pick a new spot
        mind:hide(me.loose_bomb_area)
        return
    elseif mind.task == bots.TASK_GUARD_BOMB_ZONE then
        -- if we're guarding a bombsite, continue to guard it but pick a new spot
        local zone = host.nearest_zone(cx)
        local area = zone >= 0 and host.random_area_in_zone(cx, zone) or 0
        if area ~= 0 then
            mind:hide(area)
            return
        end
    elseif mind.task == bots.TASK_GUARD_HOSTAGE_RESCUE_ZONE and mind:guard_random_zone() then
        -- if we're guarding a rescue zone, continue to guard this or another rescue zone
        mind.task = bots.TASK_GUARD_HOSTAGE_RESCUE_ZONE
        mind:print("Continuing to guard hostage rescue zones\n")
        mind:set_disposition(bots.OPPORTUNITY_FIRE)
        mind:guarding_hostage_escape_zone(true)
        return
    end
    mind:idle()
end

--- if we are momentarily hiding while following someone, check to see if he has moved on
local function has_leader_moved(mind)
    local leader = body.leader
    if leader == 0 or not host.velocity_of(cx, leader) then
        return false
    end
    -- leader is running, stay with him
    local x, y, z = answer.x, answer.y, answer.z
    if x * x + y * y + z * z > 200 * 200 then
        return true
    end
    -- if leader has moved, stay with him
    host.position_of(cx, leader)
    x, y, z = mind.anchor_x - answer.x, mind.anchor_y - answer.y, mind.anchor_z - answer.z
    return x * x + y * y + z * z > 250 * 250
end

--- Whether a Counter-Terrorist has something better to do for the bomb than to hide.
local function attend_bomb(mind)
    local task = mind.task
    if task == bots.TASK_HOLD_POSITION then
        -- if we are just holding position (due to a radio order) and the bomb has just planted,
        -- go defuse it
        return me.is_bomb_planted and me.bomb_plant_time > mind.state_timestamp
    elseif task == bots.TASK_GUARD_BOMB_DEFUSER then
        -- if we are guarding the defuser and he dies/gives up, stop hiding (to choose another
        -- defuser)
        return me.bomb_defuser == 0
    elseif task == bots.TASK_GUARD_LOOSE_BOMB then
        -- if we are guarding the loose bomb and it is picked up, stop hiding
        if me.loose_bomb == 0 then
            mind:they_picked_up_the_bomb()
            return true
        end
    elseif task == bots.TASK_GUARD_BOMB_ZONE then
        -- if we are guarding a bombsite and the bomb is dropped and we hear about it, stop
        -- guarding
        -- if we are guarding (bombsite, initial encounter, etc) and the bomb is planted, go
        -- defuse it
        return me.knows_loose_bomb or (me.is_bomb_planted and mind:is_doing_scenario())
    end
    return false
end

--- What the scenario wants of a bot that hides. Returns true when it does something else.
local function attend_scenario(mind)
    if me.scenario == bots.DEFUSE_BOMB then
        if me.team == bots.CT then
            if attend_bomb(mind) then
                mind:idle()
                return true
            end
        elseif me.bomb_defuser ~= 0 and host.position_of(cx, me.bomb_defuser) then
            -- if we are near the ticking bomb and someone starts defusing it, attack!
            local x, y, z = answer.x, answer.y, answer.z
            if is_near(x, y, z, me.x, me.y, me.z, 2000) then
                -- if we are nearby, attack, otherwise move to the bomb (which will cause us to
                -- attack when we see defuser)
                if mind:can_see_planted_bomb() then
                    mind:attack(me.bomb_defuser)
                else
                    mind:move_to(x, y, z)
                    mind:inhibit_look_around(10)
                end
                return true
            end
        end
    elseif me.scenario == bots.RESCUE_HOSTAGES then
        if mind.task == bots.TASK_GUARD_HOSTAGES then
            -- if we're guarding the hostages and they all die or are taken, do something else
            if host.are_hostages_being_rescued(cx) or host.are_hostages_gone(cx) then
                mind:idle()
                return true
            end
        elseif mind.task == bots.TASK_GUARD_HOSTAGE_RESCUE_ZONE then
            -- if we stumble across a hostage, guard it
            return mind:guard_visible_hostage() ~= nil
        end
    end
    return false
end

--- encourage the human player
local function encourage_human(mind)
    if me.team ~= bots.CT or mind:is_doing_scenario() or mind:nearby_enemy_count() ~= 0 then
        return
    end
    if mind.task == bots.TASK_GUARD_BOMB_ZONE and me.is_bomb_planted then
        if me.bomb_time_left > 30 then
            mind:encourage("BombsiteSecure", random_float(cx, 10, 15))
        elseif me.bomb_time_left > 11 then
            mind:encourage("WaitingForHumanToDefuseBomb", random_float(cx, 5, 8))
        else
            mind:encourage("WaitingForHumanToDefuseBombPanic", random_float(cx, 3, 4))
        end
    elseif mind.task == bots.TASK_GUARD_HOSTAGES and host.nearest_visible_hostage(cx) then
        mind:encourage("WaitingForHumanToRescueHostages", random_float(cx, 10, 15))
    end
end

--- The bot is there, and gets ready.
local function settle_down(mind)
    mind.is_at_spot = true
    -- make sure our approach points are valid, since we'll be watching them
    host.find_approach_points(cx)
    -- ready our weapon and prepare to attack
    host.equip_best_weapon(cx, true)
    mind:set_disposition(bots.OPPORTUNITY_FIRE)
    -- if we are a sniper, update our task
    if mind.task == bots.TASK_MOVE_TO_SNIPER_SPOT then
        mind.task = bots.TASK_SNIPING
    end
    -- determine which way to look
    mind.look_ahead_angle = host.open_yaw(cx)
end

--- The way to the hiding spot failed, so the bot looks for another one.
local function hide_elsewhere(mind)
    mind:print("Can't get to my hiding spot - finding another...\n")
    local x, y, z = mind.hide_x, mind.hide_y, mind.hide_z
    -- search from hiding spot, since we know it was valid
    if host.nearby_hiding_spot(cx, x, y, z, mind.hide_area, mind.hide_range, false) then
        x, y, z = answer.x, answer.y, answer.z
    else
        mind:print("No available hiding spots - hiding where I'm at.\n")
        -- hide where we are
        x, y, z = me.x, me.y, f32(bots.feet_z())
    end
    mind.hide_x, mind.hide_y, mind.hide_z = x, y, z
    -- build a path to our new hiding spot
    if not mind:compute_path(host.area_at(cx, x, y, z), true, x, y, z, bots.FASTEST_ROUTE) then
        mind:print("Can't pathfind to hiding spot\n")
        mind:idle()
    end
end

local function walk_to_spot(mind)
    local x, y, z = mind.hide_x, mind.hide_y, mind.hide_z
    -- if a Player is using this hiding spot, give up
    if host.is_spot_taken(cx, x, y, z) then
        mind:print("Someone's in my hiding spot - picking another...\n")
        mind.hide_retries = mind.hide_retries + 1
        if mind.hide_retries > 3 then
            mind:print("Can't find a free hiding spot, giving up.\n")
            mind:idle()
            return
        end
        -- pick another hiding spot near where we were planning on hiding
        mind:hide(host.area_at(cx, x, y, z))
        return
    end
    local to_x, to_y, to_z = x - me.x, y - me.y, z - bots.feet_z()
    local distance = math.sqrt(to_x * to_x + to_y * to_y + to_z * to_z)
    if distance < 200 then
        mind:crouch()
    end
    -- Crouch before it makes the original round the distance:
    if f32(distance) < 20 then
        settle_down(mind)
    end
    -- move to hiding spot
    if mind:follow_path(true) ~= bots.PROGRESSING and not mind.is_at_spot then
        -- we couldn't get to our hiding spot - pick another
        hide_elsewhere(mind)
    end
end

--- Listens for enemies. Returns true when the bot leaves its spot to look for one.
local function listen(mind)
    -- only investigate noises if we are initiating attacks, and we aren't a "settled in" sniper
    if
        me.is_sniper and mind.is_at_spot
        or mind:current_disposition() ~= bots.ENGAGE_AND_INVESTIGATE
    then
        return false
    end
    -- if we are holding position, and have heard the enemy nearby, investigate after our hold
    -- time is up
    if
        mind.hide_holds
        and mind.heard_enemy
        and me.time - mind.first_heard_enemy_time > mind.hold_time
    then
        mind:investigate_noise()
        return true
    end
    if not mind:should_investigate_noise() then
        return false
    end
    if not (mind.is_at_spot and mind.hide_holds) then
        mind:investigate_noise()
        return true
    end
    if not mind.heard_enemy then
        -- first time we heard the enemy
        mind.heard_enemy = true
        mind.first_heard_enemy_time = me.time
        if me.is_watched then
            -- The original writes it this way: `%f2.1`.
            local text = "Heard enemy, holding position for %f2.1 seconds...\n"
            mind:print(text:format(mind.hold_time))
        end
    end
    return false
end

function hide.update(mind)
    -- wait until finished reloading to leave hide state
    if not me.is_weapon_reloading then
        if me.time - mind.state_timestamp > mind.hide_duration then
            stop_waiting(mind)
            return
        end
        if has_leader_moved(mind) then
            mind:follow(body.leader)
            return
        end
        if attend_scenario(mind) or listen(mind) then
            return
        end
    end
    -- look around
    mind:update_look_around()
    if not mind.is_at_spot then
        walk_to_spot(mind)
        return
    end
    -- if we are at our hiding spot, crouch and wait
    mind:crouch()
    -- if we have a shield, hide behind it
    if me.has_shield and not me.is_shield_drawn then
        mind:secondary_attack()
    end
    -- while sitting at our hiding spot, if we are being attacked but can't see our attacker, move
    -- somewhere else
    if not mind.is_enemy_visible and f32(me.time - body.attacked_timestamp) < 1 then
        mind:idle()
        return
    end
    encourage_human(mind)
end

function hide.exit(mind)
    mind.hide_holds = false
    mind:stand_up()
    mind:reset_stuck_monitor()
    mind:clear_look_at()
    host.clear_approach_points(cx)
    -- if we have a shield, put it away
    if me.has_shield and me.is_shield_drawn then
        mind:secondary_attack()
    end
end
