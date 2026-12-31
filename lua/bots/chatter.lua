--- What the bots say to each other, and what a teammate does when it hears that.
---
--- A statement waits in the list of its bot until it is its turn: in each team only one bot
--- speaks. When all of it has been spoken, each bot of the team hears its meme. The sounds and
--- the messages are in voice.rs.

local bots = ...

local cx, me, body, host, answer = bots.cx, bots.me, bots.body, bots.host, bots.answer
local Mind = bots.Mind
local minds = bots.minds
local f32 = bots.f32
local unsaid = ffi.cast("const Unsaid *", bots.unsaid)
local min = math.min
local random_float = host.random_float

local MAX_CLIENTS = 32
local GAP = f32(0.1)
--- What IntervalTimer and CountdownTimer hold when nobody started them. A question whether less
--- than some seconds have passed counts from there, so the first seconds of a map count as just
--- after it.
local NEVER = -1

--- BotChatterInterface::VerbosityType, as voice.rs counts them.
local MINIMAL, OFF = 1, 3

--- BotStatementType
local VISIBLE_ENEMIES, MY_INTENTION, CRITICAL_EVENT = 1, 3, 4
local REQUEST_HELP, REQUEST_INFORMATION, MY_PLAN, INFORMATION = 5, 6, 7, 8
local EMOTE, ACKNOWLEDGE, ENEMIES_REMAINING, FRIENDLY_FIRE, KILLED_FRIEND = 9, 10, 11, 12, 13

--- The types of which a bot may say the same again.
local is_never_redundant = {
    [MY_PLAN] = true,
    [REQUEST_HELP] = true,
    [CRITICAL_EVENT] = true,
    [ACKNOWLEDGE] = true,
}

--- BotStatement::ContextType: the parts of a statement that are no phrases. The numbers of
--- phrases are positive.
local CURRENT_ENEMY_COUNT, REMAINING_ENEMY_COUNT, ACCUMULATE_ENEMIES_DELAY = -1, -2, -3

--- The kinds of memes: the classes that derive from BotMeme.
local HELP, SITE_IS_CLEAR, SITE_IS_PLANTED, BOMB_MOVES, BOMB_IS_LOOSE = 1, 2, 3, 4, 5
local FOLLOW, DEFEND_HERE, WHERE_IS_BOMB, REQUEST_REPORT = 6, 7, 8, 9
local HOSTAGE_BEING_TAKEN, WARN_SNIPER = 10, 11

--- The number of each phrase by its name, 0 for one that BotChatter.db does not have.
local phrases = setmetatable({}, {
    __index = function(known, name)
        local phrase = host.find_phrase(cx, name)
        known[name] = phrase
        return phrase
    end,
})
local ENEMIES_LEFT = {
    [0] = "NoEnemiesLeft",
    "OneEnemyLeft",
    "TwoEnemiesLeft",
    "ThreeEnemiesLeft",
}

--- m_radioSilenceInterval: when somebody of each team last said something.
local radio_silence = { NEVER, NEVER }
--- m_encourageTimer, which all bots share.
local encourage_timer = NEVER

local function break_radio_silence()
    if me.team == bots.CT or me.team == bots.TERRORIST then
        radio_silence[me.team] = me.time
    end
end

local function radio_silence_duration()
    if me.team ~= bots.CT and me.team ~= bots.TERRORIST then
        return 0
    end
    local since = radio_silence[me.team]
    return since > 0 and me.time - since or f32(99999.9)
end

bots.break_radio_silence = break_radio_silence

-- The statements.

--- The statements that nobody needs any more. The next ones take their tables.
local spare, spare_count = {}, 0

local function new_statement(type, lifetime)
    local say
    if spare_count > 0 then
        say = spare[spare_count]
        spare_count = spare_count - 1
    else
        say = { 0, 0, 0, 0 }
    end
    say.type = type
    say.timestamp, say.start = me.time, me.time
    say.expire = f32(me.time + lifetime)
    -- Who it is about, and where that is. `where` is a place that it names, which counts when
    -- `place` is not set.
    say.subject, say.place, say.where = 0, 0, 0
    say.needs_combat = false
    -- How many parts there are, and which one is spoken now, 0 for none yet.
    say.count, say.index = 0, 0
    say.is_speaking, say.speak_timestamp, say.next_time = false, 0, 0
    -- What the teammates hear: the meme, and what it is about.
    say.meme, say.about = 0, 0
    say.x, say.y, say.z = 0, 0, 0
    return say
end

local function discard(say)
    spare_count = spare_count + 1
    spare[spare_count] = say
end

--- The phrase with this name, if there is one.
local function append(say, name)
    local phrase = phrases[name]
    if phrase ~= 0 then
        say.count = say.count + 1
        say[say.count] = phrase
    end
end

--- A part that depends on what is so when it is spoken.
local function append_context(say, context)
    say.count = say.count + 1
    say[say.count] = context
end

local function append_place(say, place)
    if host.is_place_phrase(cx, place) then
        say.where = place
        say.count = say.count + 1
        say[say.count] = place
    end
end

local function attach(say, meme, about, x, y, z)
    say.meme, say.about = meme, about or 0
    say.x, say.y, say.z = x or 0, y or 0, z or 0
end

--- Return true if this statement is "important" and not personality chatter
local function is_important(say)
    for i = 1, say.count do
        -- phrases with enemy counts are important
        if say[i] == CURRENT_ENEMY_COUNT or say[i] > 0 and host.is_phrase_important(cx, say[i]) then
            return true
        end
    end
    return false
end

local function place_of(say)
    return say.place ~= 0 and say.place or say.where
end

--- Return true if this statement is essentially the same as the given one
local function is_redundant(say, other)
    if is_never_redundant[say.type] or say.type ~= other.type then
        return false
    end
    local place, subject = place_of(say), say.subject
    local other_place, other_subject = place_of(other), other.subject
    if place == 0 and other_place == 0 and subject == 0 and other_subject == 0 then
        -- neither has place or subject, so they are the same
        return true
    end
    return place ~= 0 and place == other_place or subject ~= 0 and subject == other_subject
end

--- Return true if this statement is no longer appropriate to say
local function is_obsolete(say)
    -- if the round is over, the only things we should say are emotes
    return me.knows_round_over and say.type ~= EMOTE or me.time > say.expire
end

--- Possibly change what were going to say base on what teammate is saying
local function convert(say, other)
    if say.type ~= MY_PLAN or other.type ~= MY_PLAN then
        return
    end
    local me_too = phrases.AgreeWithPlan
    -- don't reconvert
    if say[1] == me_too or say[1] ~= other[1] then
        return
    end
    if say.place == other.place then
        -- same plan at the same place - convert to "me too"
        say[1] = me_too
        say.start = f32(me.time + random_float(cx, 0.5, 1))
    else
        -- same plan at different place - wait a bit to allow others to respond "me too"
        say.start = f32(me.time + random_float(cx, 3, 4))
    end
end

--- Takes the statement at `at` out of the list.
local function remove(mind, at)
    local list = mind.statements
    local say = list[at]
    for i = at, mind.statement_count do
        list[i] = list[i + 1]
    end
    mind.statement_count = mind.statement_count - 1
    discard(say)
end

--- Register a statement for speaking. `slot` is the bot of the mind, if it is not the one that
--- thinks now.
local function add(mind, say, slot)
    local verbosity = host.verbosity(cx)
    if
        verbosity == OFF
        -- if we only want mission-critical radio chatter, ignore non-important phrases
        or verbosity == MINIMAL and not is_important(say)
        or not host.is_player_alive(cx, slot or me.slot)
        or say.count == 0
    then
        discard(say)
        return
    end
    -- don't add statements that are redundant with something we're already waiting to say
    local list, count = mind.statements, mind.statement_count
    for i = 1, count do
        if is_redundant(say, list[i]) then
            mind:print("I tried to say something I'm already saying.\n")
            discard(say)
            return
        end
    end
    -- keep statements in order of start time
    local at = 1
    while at <= count and list[at].start <= say.start do
        at = at + 1
    end
    for i = count, at, -1 do
        list[i + 1] = list[i]
    end
    list[at] = say
    mind.statement_count = count + 1
end

--- No statement has the type REPORT_ROUND_END, which would stay.
function Mind:reset_chatter()
    for i = 1, self.statement_count do
        discard(self.statements[i])
        self.statements[i] = nil
    end
    self.statement_count = 0
    self.sees_enemies, self.has_reported_enemies = false, false
    self.has_requested_bomb_location = false
    break_radio_silence()
    self.need_backup_timestamp, self.scared_timestamp, self.plan_timestamp = NEVER, NEVER, NEVER
    self.loose_bomb_timer, self.heard_noise_timer = NEVER, NEVER
    self.escorting_timer, self.warn_sniper_timer = NEVER, NEVER
    encourage_timer = NEVER
end

-- What a bot hears. Each function runs as the bot that hears it, and gets the slot of the
-- teammate that spoke, the meme, and where that teammate is.

--- The travel distance to the area next to a point, which is below 0 if there is no way.
local function travel_distance_to(x, y, z)
    return host.travel_distance(cx, host.nearest_area_to(cx, x, y, z), bots.FASTEST_ROUTE)
end

--- The teammate at a point needs help. Without `max_range` every way is short enough.
local function respond_to_help_request(mind, place, max_range, x, y, z)
    if mind:rogue() or mind:is_busy() then
        return
    end
    -- if we are too far away, ignore
    if max_range then
        local distance = travel_distance_to(x, y, z)
        if distance < 0 or distance > max_range then
            return
        end
    end
    if place == 0 then
        -- if we have no "place" identifier, go directly to them
        -- if we are already there, ignore
        if bots.are_near(x, y, z, me.x, me.y, me.z, 750) then
            return
        end
    else
        -- if we are already there, ignore
        if mind:place() == place then
            return
        end
        -- go to where help is needed
        if host.random_spot_at_place(cx, place) then
            x, y, z = answer.x, answer.y, answer.z
        end
    end
    mind:move_to(x, y, z)
    mind:say("OnMyWay")
end

--- Goes back to the start of the scenario, and says so.
local function rethink(mind)
    mind:idle()
    mind:affirmative()
end

local hear = {
    [HELP] = function(mind, _, say, x, y, z)
        respond_to_help_request(mind, say.about, 3000, x, y, z)
    end,
    [SITE_IS_CLEAR] = function(mind, _, say)
        host.clear_site(cx, say.about)
        -- if we were heading to the just-cleared bombsite, pick another one to search
        if mind.task == bots.TASK_FIND_TICKING_BOMB then
            rethink(mind)
        end
    end,
    [SITE_IS_PLANTED] = function(mind, _, say)
        host.mark_site_as_planted(cx, say.about)
        -- if the bomb was planted, we will head to that bombsite
        if mind.task == bots.TASK_FIND_TICKING_BOMB then
            rethink(mind)
        end
    end,
    [BOMB_MOVES] = function(mind, _, say, x, y, z)
        host.update_bomber(cx, say.x, say.y, say.z)
        -- if we are hunting and see no enemies, respond
        if not mind:rogue() and mind.state == bots.HUNT and mind:nearby_enemy_count() == 0 then
            respond_to_help_request(mind, host.place_at(cx, say.x, say.y, say.z), nil, x, y, z)
        end
    end,
    [BOMB_IS_LOOSE] = function(mind, _, say)
        host.notice_loose_bomb(cx, say.x, say.y, say.z)
        if mind.task == bots.TASK_GUARD_BOMB_ZONE then
            rethink(mind)
        end
    end,
    [FOLLOW] = function(mind, sender, _, x, y, z)
        if mind:rogue() or mind:is_busy() then
            return
        end
        local distance = f32(travel_distance_to(x, y, z))
        if distance < 0 or distance > 1000 then
            return
        end
        mind:follow(sender)
        mind:say("CoveringFriend")
    end,
    [DEFEND_HERE] = function(mind, _, say)
        if mind:rogue() or mind:is_busy() then
            return
        end
        if host.place_at(cx, say.x, say.y, say.z) ~= 0 then
            -- pick a random hiding spot in this place
            if host.random_hiding_spot(cx, say.x, say.y, say.z) then
                mind.task = bots.TASK_HOLD_POSITION
                mind:hide_at(answer.x, answer.y, answer.z)
                return
            end
        end
        -- hide nearby
        mind.task = bots.TASK_HOLD_POSITION
        mind:hide(host.nearest_area_to(cx, say.x, say.y, say.z))
        mind:say("Affirmative")
    end,
    [WHERE_IS_BOMB] = function(mind)
        if me.planted_site >= 0 then
            mind:found_planted_bomb(me.planted_site)
        end
    end,
    [REQUEST_REPORT] = function(mind)
        mind:report_in()
    end,
    [HOSTAGE_BEING_TAKEN] = function(mind)
        host.notice_taken_hostage(cx)
        if not mind:is_busy() then
            mind:idle()
            mind:say("Affirmative")
        end
    end,
    [WARN_SNIPER] = function(mind)
        mind.warn_sniper_timer = bots.start_timer(60)
    end,
}

--- All bots of the team hear the meme of `say`, also the dead ones.
local function transmit(say)
    local sender, x, y, z = me.slot, me.x, me.y, me.z
    for slot = 1, MAX_CLIENTS do
        local mind = minds[slot]
        if mind and slot ~= sender and host.is_fellow_bot(cx, slot, mind.id) then
            if host.act_as(cx, slot) then
                hear[say.meme](mind, sender, say, x, y, z)
            end
            host.act_as(cx, sender)
        end
    end
end

-- How a bot speaks.

--- The phrase that a part of a statement stands for now, or 0.
local function phrase_of(mind, say, part)
    if part > 0 then
        return part
    elseif part == CURRENT_ENEMY_COUNT then
        local enemies = mind:nearby_enemy_count()
        -- if we are outnumbered, ask for help
        if enemies - 1 > mind:nearby_friend_count() then
            attach(say, HELP)
            return phrases.Help
        elseif enemies > 1 then
            host.set_phrase_count(cx, phrases.EnemySpotted, enemies)
            return phrases.EnemySpotted
        end
    elseif part == REMAINING_ENEMY_COUNT then
        -- dont report if there are lots of enemies left
        local name = ENEMIES_LEFT[me.enemies_remaining]
        return name and phrases[name] or 0
    end
    return 0
end

--- Says the next part, once the last one is over. Returns false at the end. Nothing uses the parts
--- SHORT_DELAY and LONG_DELAY of the original.
local function go_on(mind, say)
    -- if all of our teammates are dead, the only non-redundant statements are emotes
    if me.friends_remaining == 0 and say.type ~= EMOTE then
        return false
    end
    if not say.is_speaking then
        say.is_speaking, say.speak_timestamp = true, me.time
    end
    if say.index > 0 and say[say.index] == ACCUMULATE_ENEMIES_DELAY then
        -- report if we see a lot of enemies, or if enough time has passed
        if mind:nearby_enemy_count() > 3 or me.time - say.speak_timestamp > 2 then
            say.next_time = 0
        end
    end
    if me.time <= say.next_time then
        return true
    end
    say.index = say.index + 1
    if say.index > say.count then
        if say.meme ~= 0 then
            transmit(say)
        end
        return false
    end
    local part = say[say.index]
    if part == ACCUMULATE_ENEMIES_DELAY then
        -- wait until test becomes true
        say.next_time = 100000000
        return true
    end
    local phrase = phrase_of(mind, say, part)
    if phrase == 0 then
        -- skip directly to the next phrase
        say.next_time = 0
        return true
    end
    local duration = host.speak(cx, phrase, say.place)
    if answer.count ~= 0 then
        break_radio_silence()
    end
    say.next_time = f32(me.time + duration + GAP)
    return true
end

--- The statement that a bot of the team speaks now, or else the next one, and whose it is.
local function active_statement()
    -- keep track of statement waiting longest to be spoken - it is next
    local earliest, owner
    local early_time = f32(999999999.9)
    for slot = 1, MAX_CLIENTS do
        local mind = minds[slot]
        if mind and mind.statement_count > 0 and host.is_fellow_bot(cx, slot, mind.id) then
            local list = mind.statements
            for i = 1, mind.statement_count do
                local say = list[i]
                if say.is_speaking then
                    return say, mind
                end
                if say.start < early_time then
                    early_time, earliest, owner = say.timestamp, say, mind
                end
            end
        end
    end
    -- make sure it is time to start this statement
    if earliest and earliest.start <= me.time then
        return earliest, owner
    end
end

--- Track nearby enemy count and report enemy activity
local function report_enemies(mind)
    local enemies = mind:nearby_enemy_count()
    if enemies == 0 then
        mind.sees_enemies, mind.has_reported_enemies = false, false
    else
        mind.sees_enemies = true
    end
    if mind.sees_enemies and not mind.has_reported_enemies then
        mind.has_reported_enemies = true
        -- request backup if we're outnumbered
        if enemies - 1 > mind:nearby_friend_count() and mind:need_backup() then
            return
        end
        mind:enemy_spotted()
    end
end

--- Nobody talks to friends that do not exist or that are all here.
local function should_speak(mind)
    return me.friends_remaining ~= 0 and mind:nearby_friend_count() ~= me.friends_remaining
end

--- Process ongoing chatter for this bot, which is alive: a dead one has nothing to say.
function Mind:update_chatter()
    report_enemies(self)
    -- ask team to report in if we havent heard anything in awhile
    if should_speak(self) and me.enemies_remaining > 0 and radio_silence_duration() > 30 then
        self:request_report()
    end
    -- speak if it is our turn
    local say, owner = active_statement()
    if owner == self and not go_on(self, say) then
        for i = 1, self.statement_count do
            if self.statements[i] == say then
                remove(self, i)
                break
            end
        end
    end
    if self.statement_count == 0 then
        return
    end
    -- Remove redundant statements (ie: our teammates already said them)
    say, owner = active_statement()
    if owner == self then
        say = nil
    end
    local at = 1
    while at <= self.statement_count do
        local mine = self.statements[at]
        local is_over = false
        -- BotStatement::IsValid
        if mine.needs_combat and not body.is_attacking then
            is_over = true
        elseif not mine.is_speaking then
            -- don't interrupt ourselves
            if is_obsolete(mine) then
                self:print("Statement obsolete - removing.\n")
                is_over = true
            elseif say then
                -- convert what we're about to say based on what our teammate is currently saying
                convert(mine, say)
                if is_redundant(mine, say) then
                    self:print("Teammate said what I was going to say - shutting up.\n")
                    is_over = true
                end
            end
        end
        if is_over then
            remove(self, at)
        else
            at = at + 1
        end
    end
end

--- Invoked when we die
function Mind:end_chatter()
    if self.statement_count > 0 and self.statements[1].is_speaking then
        -- we've died mid-sentance - emit a gargle of pain
        if host.verbosity(cx) <= MINIMAL and host.cry(cx) then
            break_radio_silence()
        end
    end
    self:reset_chatter()
end

function Mind:nearby_friend_count()
    return min(me.friends_remaining, body.nearby_friends)
end

-- What a bot says.

--- Say the given phrase
function Mind:say(name, lifetime, delay)
    local say = new_statement(MY_INTENTION, lifetime or 3)
    append(say, name)
    if delay and delay > 0 then
        say.start = f32(me.time + delay)
    end
    add(self, say)
end

--- Report enemy sightings
function Mind:enemy_spotted()
    -- NOTE: This could be a few seconds out of date (enemy is in an adjacent place)
    local say = new_statement(VISIBLE_ENEMIES, 10)
    -- where are the enemies
    append_place(say, body.enemy_place)
    -- how many are there
    append_context(say, ACCUMULATE_ENEMIES_DELAY)
    append_context(say, CURRENT_ENEMY_COUNT)
    say.needs_combat = true
    add(self, say)
end

--- Warn of an enemy sniper
function Mind:spotted_sniper()
    if not bots.is_elapsed(self.warn_sniper_timer) or me.friends_remaining == 0 then
        return
    end
    local say = new_statement(INFORMATION, 10)
    append(say, "SniperWarning")
    attach(say, WARN_SNIPER)
    add(self, say)
end

--- Request enemy activity report
function Mind:request_report()
    local say = new_statement(REQUEST_INFORMATION, 10)
    append(say, "RequestReport")
    attach(say, REQUEST_REPORT)
    add(self, say)
end

--- What the bot does, for its report. Most of it is a statement of its own.
local function report_task(mind, say)
    local task = mind.task
    if task == bots.TASK_PLANT_BOMB then
        mind:going_to_plant_the_bomb(0)
    elseif task == bots.TASK_DEFUSE_BOMB then
        mind:say("DefusingBomb")
    elseif task == bots.TASK_GUARD_LOOSE_BOMB then
        if me.loose_bomb ~= 0 and host.position_of(cx, me.loose_bomb) then
            append(say, "GuardingLooseBomb")
            attach(say, BOMB_IS_LOOSE, 0, answer.x, answer.y, answer.z)
        end
    elseif task == bots.TASK_GUARD_HOSTAGES then
        mind:guarding_hostages(0, not mind:is_at_hiding_spot())
    elseif task == bots.TASK_GUARD_HOSTAGE_RESCUE_ZONE then
        mind:guarding_hostage_escape_zone(not mind:is_at_hiding_spot())
    elseif task == bots.TASK_RESCUE_HOSTAGES then
        mind:escorting_hostages()
    end
end

--- Report our situtation
function Mind:report_in()
    local say = new_statement(INFORMATION, 10)
    -- where are we
    local place = self:place()
    append_place(say, place)
    report_task(self, say)
    -- what do we see
    if body.is_attacking then
        if self:nearby_enemy_count() - 1 > self:nearby_friend_count() then
            -- in trouble in a firefight
            append(say, "Help")
            attach(say, HELP, place)
        else
            -- battling enemies
            append(say, "InCombat")
        end
        add(self, say)
        return
    end
    -- not in combat, start our report a little later
    say.start = f32(me.time + 2)
    -- The original compares the time of the death itself, not how long ago that was.
    local died = self.enemy_death_timestamp
    if died < 10 and died >= self:since_enemy() + 0.5 then
        append(say, "EnemyDown")
    elseif self:since_enemy() < 10 then
        append(say, "EnemySpotted")
    else
        append(say, "Clear")
    end
    add(self, say)
end

--- Asks the friends to come here.
local function request_help(mind, phrase, needs_combat)
    local place = mind:place()
    local say = new_statement(REQUEST_HELP, 10)
    append_place(say, place)
    append(say, phrase)
    attach(say, HELP, place)
    say.needs_combat = needs_combat
    add(mind, say)
end

function Mind:need_backup()
    if me.time - self.need_backup_timestamp < 10 then
        return false
    end
    self.need_backup_timestamp = me.time
    if me.friends_remaining == 0 then
        -- we're all alone...
        self:scared()
    else
        request_help(self, "Help", false)
    end
    return true
end

function Mind:pinned_down()
    -- this is a form of "need backup"
    if me.time - self.need_backup_timestamp >= 10 then
        self.need_backup_timestamp = me.time
        request_help(self, "PinnedDown", true)
    end
end

function Mind:heard_noise(x, y, z)
    if me.is_round_over or not bots.is_elapsed(self.heard_noise_timer) then
        return
    end
    -- throttle frequency
    self.heard_noise_timer = bots.start_timer(20)
    -- make rare, since many teammates may try to say this
    if random_float(cx, 0, 100) < 33 then
        local say = new_statement(INFORMATION, 5)
        append(say, "HeardNoise")
        say.place = host.place_at(cx, x, y, z)
        add(self, say)
    end
end

function Mind:report_enemies_remaining()
    -- only report if we killed the last enemy in the area
    if self:nearby_enemy_count() > 1 then
        return
    end
    local say = new_statement(ENEMIES_REMAINING, 5)
    append_context(say, REMAINING_ENEMY_COUNT)
    say.start = f32(me.time + random_float(cx, 2, 4))
    add(self, say)
end

local function acknowledge(mind, phrase)
    local say = new_statement(ACKNOWLEDGE, 3)
    append(say, phrase)
    add(mind, say)
end

function Mind:affirmative()
    acknowledge(self, "Affirmative")
end

function Mind:negative()
    acknowledge(self, "Negative")
end

--- Whether the bot may tell a plan, at most once in `interval` seconds.
local function may_tell_plan(mind, interval)
    if me.is_round_over or me.time - mind.plan_timestamp < interval then
        return false
    end
    mind.plan_timestamp = me.time
    return true
end

function Mind:going_to_plant_the_bomb(place)
    if not may_tell_plan(self, 10) then
        return
    end
    local say = new_statement(CRITICAL_EVENT, 10)
    append(say, "GoingToPlantBomb")
    say.place = place
    attach(say, FOLLOW)
    add(self, say)
end

function Mind:planting_the_bomb(place)
    if me.is_round_over then
        return
    end
    local say = new_statement(CRITICAL_EVENT, 10)
    append(say, "PlantingBomb")
    say.place = place
    attach(say, DEFEND_HERE, 0, me.x, me.y, me.z)
    add(self, say)
end

--- The statement of TheyPickedUpTheBomb by a bot that stood at a point.
local function bomb_is_gone(x, y, z)
    local say = new_statement(INFORMATION, 10)
    append(say, "TheyPickedUpTheBomb")
    attach(say, BOMB_MOVES, 0, x, y, z)
    return say
end

function Mind:they_picked_up_the_bomb()
    -- if we already know the bomb is not loose, this is old news
    if not me.is_round_over and host.picked_up_the_bomb(cx) then
        add(self, bomb_is_gone(me.x, me.y, me.z))
    end
end

function Mind:spotted_bomber(bomber, x, y, z)
    -- if we knew where the bomber was, this is old news
    if not host.notice_bomber(cx, x, y, z) then
        return
    end
    local say = new_statement(INFORMATION, 10)
    -- where is the bomber
    append_place(say, host.place_at(cx, x, y, z))
    append(say, "SpottedBomber")
    say.subject = bomber
    attach(say, BOMB_MOVES, 0, x, y, z)
    add(self, say)
end

function Mind:spotted_loose_bomb(x, y, z)
    -- if we already know the bomb is loose, this is old news
    if me.is_round_over or me.knows_loose_bomb then
        return
    end
    host.notice_loose_bomb(cx, x, y, z)
    if not bots.is_elapsed(self.loose_bomb_timer) then
        return
    end
    -- throttle frequency
    self.loose_bomb_timer = bots.start_timer(10)
    local say = new_statement(INFORMATION, 10)
    -- where is the bomb
    append_place(say, host.place_at(cx, x, y, z))
    append(say, "SpottedLooseBomb")
    attach(say, BOMB_IS_LOOSE, 0, x, y, z)
    add(self, say)
end

function Mind:request_bomb_location()
    -- only ask once per round
    if self.has_requested_bomb_location then
        return
    end
    self.has_requested_bomb_location = true
    local say = new_statement(REQUEST_INFORMATION, 10)
    append(say, "WhereIsTheBomb")
    attach(say, WHERE_IS_BOMB)
    add(self, say)
end

--- The place of the middle of a bombsite.
local function place_of_site(zone)
    if not host.zone_center(cx, zone) then
        return 0
    end
    return host.place_at(cx, answer.x, answer.y, answer.z)
end

function Mind:bombsite_clear(zone)
    local say = new_statement(INFORMATION, 10)
    append_place(say, place_of_site(zone))
    append(say, "BombsiteClear")
    attach(say, SITE_IS_CLEAR, zone)
    add(self, say)
end

local function planted_bomb(zone)
    local say = new_statement(INFORMATION, 3)
    append(say, "PlantedBombPlace")
    say.place = place_of_site(zone)
    attach(say, SITE_IS_PLANTED, zone)
    return say
end

function Mind:found_planted_bomb(zone)
    add(self, planted_bomb(zone))
end

function Mind:scared()
    if me.time - self.scared_timestamp < 10 then
        return
    end
    self.scared_timestamp = me.time
    local say = new_statement(EMOTE, 1)
    append(say, "ScaredEmote")
    say.needs_combat = true
    add(self, say)
end

function Mind:announce_plan(phrase, place)
    if me.is_round_over then
        return
    end
    local say = new_statement(MY_PLAN, 10)
    append(say, phrase)
    say.place = place
    -- wait at least a short time after round start
    say.start = f32(me.round_start + random_float(cx, 2, 3))
    add(self, say)
end

--- The bot goes there (`is_plan`), or it guards them already.
function Mind:guarding_hostages(place, is_plan)
    if not may_tell_plan(self, 20) then
        return
    elseif is_plan then
        self:announce_plan("GoingToGuardHostages", place)
    else
        self:say("GuardingHostages")
    end
end

function Mind:guarding_hostage_escape_zone(is_plan)
    if not may_tell_plan(self, 20) then
        return
    elseif is_plan then
        self:announce_plan("GoingToGuardHostageEscapeZone", 0)
    else
        self:say("GuardingHostageEscapeZone")
    end
end

function Mind:hostages_being_taken()
    if me.is_round_over then
        return
    end
    local say = new_statement(INFORMATION, 3)
    append(say, "HostagesBeingTaken")
    attach(say, HOSTAGE_BEING_TAKEN)
    add(self, say)
end

function Mind:hostages_taken()
    if me.is_round_over then
        return
    end
    local say = new_statement(INFORMATION, 3)
    append(say, "HostagesTaken")
    add(self, say)
end

function Mind:escorting_hostages()
    if me.is_round_over or not bots.is_elapsed(self.escorting_timer) then
        return
    end
    -- throttle frequency
    self.escorting_timer = bots.start_timer(10)
    local say = new_statement(MY_PLAN, 5)
    append(say, "EscortingHostages")
    add(self, say)
end

--- Says the phrase, unless a bot did something like it in the last `interval` seconds.
function Mind:encourage(phrase, interval)
    if bots.is_elapsed(encourage_timer) then
        self:say(phrase)
        encourage_timer = bots.start_timer(interval)
    end
end

function Mind:killed_friend()
    local say = new_statement(KILLED_FRIEND, 2)
    append(say, "KilledFriend")
    -- give them time to react
    say.start = f32(me.time + random_float(cx, 0.5, 1))
    add(self, say)
end

-- What happened while no mind ran.

--- The statement with one phrase.
local function simple(type, lifetime, phrase)
    return function()
        local say = new_statement(type, lifetime)
        append(say, phrase)
        return say
    end
end

--- The statement of each `Line` of voice.rs.
local statement_of = {
    simple(FRIENDLY_FIRE, 1, "FriendlyFire"),
    simple(MY_INTENTION, 1, "Blinded"),
    simple(EMOTE, 15, "WonRoundQuickly"),
    simple(EMOTE, 15, "LastManStanding"),
    simple(EMOTE, 15, "WonRound"),
    simple(MY_INTENTION, 3, "BarelyDefused"),
    function()
        return planted_bomb(unsaid.zone)
    end,
    function()
        return bomb_is_gone(unsaid.x, unsaid.y, unsaid.z)
    end,
}

--- Makes the statements of the lines that wait in voice.rs, for all bots. Each call of Rust
--- begins with it, so that a bot says everything in the order in which it happened.
function bots.say_unsaid()
    while host.next_unsaid(cx) do
        local mind = minds[unsaid.slot]
        if mind and mind.id == unsaid.id then
            local say = statement_of[unsaid.line]()
            say.expire = f32(unsaid.time + (say.expire - say.timestamp))
            say.timestamp, say.start = unsaid.time, unsaid.start
            add(mind, say, unsaid.slot)
        end
    end
end
