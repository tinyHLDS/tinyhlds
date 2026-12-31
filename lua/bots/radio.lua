--- How a bot obeys a human of its team that uses the radio.

local bots = ...

local cx, me, body, host = bots.cx, bots.me, bots.body, bots.host
local Mind = bots.Mind
local f32 = bots.f32

--- The radio part of GameEventType, counted from EVENT_START_RADIO_1.
local COVER_ME, HOLD_THIS_POSITION, REGROUP_TEAM, FOLLOW_ME, TAKING_FIRE = 1, 3, 4, 5, 6
local GO_GO_GO, TEAM_FALL_BACK, STICK_TOGETHER_TEAM = 8, 9, 10
local STORM_THE_FRONT, REPORT_IN_TEAM = 12, 13
local ENEMY_SPOTTED, NEED_BACKUP, SECTOR_CLEAR, GET_OUT_OF_THERE, ENEMY_DOWN = 16, 17, 18, 21, 23
bots.RADIO_FOLLOW_ME = FOLLOW_ME

--- How long no bot follows a human on its own after an order to go elsewhere.
local INHIBIT_AUTO_FOLLOW = 60

--- The messages that are no commands, out of those that reach a bot. The rest gets an "affirmative" or a "negative".
local is_report = {
    [ENEMY_SPOTTED] = true,
    [SECTOR_CLEAR] = true,
    [REPORT_IN_TEAM] = true,
    [ENEMY_DOWN] = true,
}

local function inhibit_auto_follow()
    host.allow_auto_follow_from(cx, me.order_subject, f32(me.time + INHIBIT_AUTO_FOLLOW))
end

--- Returns whether the bot does not follow anybody yet.
local function follow(mind)
    if body.leader ~= 0 then
        return false
    end
    mind:follow(me.order_subject)
    host.allow_auto_follow_from(cx, me.order_subject, 0)
    return true
end

local function help(mind)
    if follow(mind) then
        mind:say("OnMyWay")
    end
end

local function charge(mind)
    mind:stop_following()
    mind:hunt()
    inhibit_auto_follow()
    return true
end

--- What the bot does for each message. A function returns true if the bot says "affirmative".
local obey = {
    [REPORT_IN_TEAM] = function(mind)
        mind:report_in()
    end,
    [FOLLOW_ME] = follow,
    [COVER_ME] = follow,
    [STICK_TOGETHER_TEAM] = follow,
    [REGROUP_TEAM] = follow,
    [ENEMY_SPOTTED] = help,
    [NEED_BACKUP] = help,
    [TAKING_FIRE] = help,
    [TEAM_FALL_BACK] = function(mind)
        return mind:try_to_retreat()
    end,
    [HOLD_THIS_POSITION] = function(mind)
        -- find the leader's area
        mind.task = bots.TASK_HOLD_POSITION
        mind:stop_following()
        inhibit_auto_follow()
        mind:hide(host.nearest_area_to(cx, me.order_x, me.order_y, me.order_z))
        return true
    end,
    [GO_GO_GO] = charge,
    [STORM_THE_FRONT] = charge,
    [GET_OUT_OF_THERE] = function(mind)
        if not me.is_bomb_planted then
            return false
        end
        mind:escape_from_bomb()
        inhibit_auto_follow()
        return true
    end,
    [SECTOR_CLEAR] = function(mind)
        -- if this is a defusal scenario, and the bomb is planted, and a human player cleared a
        -- bombsite, check it off our list too
        if
            me.scenario ~= bots.DEFUSE_BOMB
            or me.team ~= bots.CT
            or not me.is_bomb_planted
            or not host.clear_site_near(cx, me.order_subject)
        then
            return false
        end
        -- if we are huting for the planted bomb, re-select bombsite
        if mind.task == bots.TASK_FIND_TICKING_BOMB then
            mind:idle()
        end
        return true
    end,
}

--- Respond to radio commands from HUMAN players. Only for a bot that has an order.
function Mind:respond_to_radio_commands()
    -- reset radio silence interval
    bots.break_radio_silence()
    local order = me.order
    -- if we are doing something important, ignore the radio unless it is a "report in" request -
    -- we can do that while we continue to do other things
    if order ~= REPORT_IN_TEAM and self:is_busy() then
        host.forget_order(cx)
        return
    end
    -- wait for reaction time before responding
    -- delay needs to be long enough for the radio message we're responding to to finish
    local respond_time = f32(1 + 2 * me.reaction_time)
    if self:rogue() then
        respond_time = f32(respond_time + 2)
    end
    if me.time - me.order_time < respond_time then
        return
    end
    -- rogues won't follow commands, unless already following the player
    if body.leader == 0 and self:rogue() then
        if not is_report[order] then
            self:negative()
        end
        host.forget_order(cx)
        return
    end
    -- The bot keeps a message that it ignores, and a message of a player that left.
    if me.order_subject == 0 or not obey[order] then
        return
    end
    if obey[order](self) then
        self:affirmative()
        -- if we agreed to follow a new command, put away our grenade
        if not is_report[order] and self:is_using_grenade() then
            host.equip_best_weapon(cx, false)
        end
    end
    host.forget_order(cx)
end
