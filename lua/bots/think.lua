--- What Rust calls: a bot spawned, a thirtieth of a second passed, or it ran into something.

local bots = ...

local cx, me, body, host, answer = bots.cx, bots.me, bots.body, bots.host, bots.answer
local Mind = bots.Mind
local f32 = bots.f32
local states = bots.states
local band, rshift = bit.band, bit.rshift
local sqrt = math.sqrt
local random_float = host.random_float

local AVOID_TIME = f32(0.33)
local CROUCH_DELAY, STAND_UP_TIME, JUMP_CROUCH_TIME = f32(0.05), f32(0.6), 0.75
--- How long a bot looks at what it breaks.
local BREAK_TIME = f32(0.2)
local FOLLOW_TEAMWORK, HIGH_TEAMWORK = f32(0.4), f32(0.85)
local FOLLOW_RANGE = 300
--- How near an enemy must be for a bot that only defends itself, or that hides with a knife.
local SELF_DEFENSE_RANGE, KNIFE_ATTACK_RANGE = 750, 250
--- How much longer a bot with a defuse kit stays at the bomb.
local KIT_TIME = f32(0.66)

--- The mind that Rust calls. Before it does anything, all bots get the statements that their
--- events made in the meantime.
local function wake()
    if me.has_unsaid then
        bots.say_unsaid()
    end
    return bots.mind()
end

--- Where the bot is: the first part of CCSBot::Update after `bot_stop`.
local function notice_place(mind)
    mind:stuck_check()
    -- if our current 'noise' was heard a long time ago, forget it
    if me.noise_timestamp > 0 and me.time - me.noise_timestamp > 20 then
        host.forget_noise(cx)
    end
    -- where are we
    local area = mind.current_area
    if area == 0 or not host.area_contains(cx, area) then
        area = host.area_at(cx, me.x, me.y, me.z)
        mind.current_area = area
    end
    -- track the last known area we were in
    if area ~= 0 and area ~= body.last_known_area then
        body.last_known_area = area
        mind.area_attributes = host.area_attributes(cx, area)
        -- assume that we "clear" an area of enemies when we enter it
        host.clear_area(cx, area)
    end
    -- keep track of where we last were, so we know when to look for approach points again
    local x = mind.approach_x - me.x
    local y = mind.approach_y - me.y
    local z = mind.approach_z - me.z
    if x * x + y * y + z * z > 50 * 50 then
        host.find_approach_points(cx)
        mind.approach_x, mind.approach_y, mind.approach_z = me.x, me.y, me.z
    end
end

--- Holds the jump crouch for as long as it helps.
local function update_jump_crouch(mind)
    if not mind.is_jump_crouching then
        return
    end
    local elapsed = f32(me.time - mind.jump_crouch_timestamp)
    if elapsed > CROUCH_DELAY and elapsed < STAND_UP_TIME then
        mind:crouch()
    end
    if elapsed >= STAND_UP_TIME then
        mind:stand_up()
    end
    if elapsed > JUMP_CROUCH_TIME then
        mind.is_jump_crouching = false
    end
end

--- flee if the bomb is ready to blow and we aren't defusing it or attacking and we know where the
--- bomb is (aggressive players wait until its almost too late).
local function attend_ticking_bomb(mind)
    if
        not me.is_bomb_planted
        or not me.knows_planted_bomb
        or mind.state == bots.ESCAPE_FROM_BOMB
        or mind.state == bots.DEFUSE
        or body.is_attacking
    then
        return
    end
    local gonna_blow_time = f32(8 - 2 * me.aggression)
    -- if we have a defuse kit, can wait longer
    if me.has_defuser then
        gonna_blow_time = f32(gonna_blow_time * KIT_TIME)
    end
    if me.bomb_time_left < gonna_blow_time then
        mind:escape_from_bomb()
    end
end

--- What the scenario interrupts.
local function attend_scenario(mind)
    if me.scenario == bots.DEFUSE_BOMB then
        attend_ticking_bomb(mind)
    elseif me.scenario == bots.RESCUE_HOSTAGES then
        if me.team == bots.CT then
            mind:update_escort_count()
            return
        end
        -- Terrorists have imperfect information on status of hostages
        local gone = host.validate_hostages(cx)
        if gone ~= 0 then
            if gone == 1 then
                host.notice_taken_hostage(cx)
            else
                mind:hostages_taken()
            end
            mind:idle()
        end
    end
end

--- Whether the player `ent` is less than `range` from the bot.
local function is_near(ent, range)
    return host.position_of(cx, ent)
        and bots.are_near(answer.x, answer.y, answer.z, me.x, me.y, me.z, range)
end

--- A human near the bot that it can follow, or 0.
local function human_to_follow()
    local leader = body.human_friend
    -- count how many bots are already following this player
    if
        leader == 0
        or not host.is_auto_follow_allowed(cx, leader)
        or host.follow_count(cx, leader) >= 2
        or not host.position_of(cx, leader)
    then
        return 0
    end
    local x, y, z = answer.x, answer.y, answer.z
    if not bots.are_near(x, y, z, me.x, me.y, me.z, FOLLOW_RANGE) then
        return 0
    end
    local area = host.area_at(cx, x, y, z)
    if area == 0 or f32(host.travel_distance(cx, area, bots.FASTEST_ROUTE)) >= FOLLOW_RANGE then
        return 0
    end
    return leader
end

--- Thinks about following a human. If we were just following someone, don't auto-follow again for a
--- short while to give us a chance to do something else.
local function consider_following(mind)
    if
        me.round_time <= 5
        or me.teamwork <= FOLLOW_TEAMWORK
        or me.time <= mind.allow_auto_follow_time
        or mind:is_busy()
        or body.leader ~= 0
        or (me.knows_bomb_planted and me.planted_site == host.nearest_zone(cx) and me.planted_site >= 0)
    then
        return
    end
    -- chance of following is proportional to teamwork attribute
    if me.teamwork > host.random_float(cx, 0, 1) then
        local leader = human_to_follow()
        if leader ~= 0 then
            mind:follow(leader)
            if me.is_watched then
                host.print_about(cx, "Auto-Following %s\n", leader)
            end
            mind:say("FollowingSir", 10)
        end
    else
        -- we decided not to follow, don't re-check for a duration
        mind.allow_auto_follow_time = f32(me.time + 15 + (1 - me.teamwork) * 30)
    end
end

--- Whether the bot goes on with the player it follows.
local function reconsider_following(mind)
    -- if we are following someone, make sure they are still alive
    if not host.is_player_alive(cx, body.leader) then
        mind:stop_following()
    end
    -- decide whether to continue following them
    if
        me.teamwork < HIGH_TEAMWORK
        and me.time - mind.follow_timestamp > 15 + 40 * me.teamwork
    then
        -- we are bored of following our leader
        mind:stop_following()
        mind:print("Stopping following - bored\n")
    end
end

--- A bot with a low morale sometimes stops to wait for the enemy.
local function consider_waiting(mind)
    if
        me.morale < 0
        and mind:is_safe()
        and mind:safe_time_remaining() < 2
        and mind.state == bots.HUNT
        and me.morale * -40 > host.random_float(cx, 0, 100)
        and (me.is_on_offense or not me.is_defense_rushing)
    then
        mind:set_disposition(bots.OPPORTUNITY_FIRE)
        mind:hide(body.last_known_area, host.random_float(cx, 3, 15))
        mind:say("WaitingHere")
    end
end

--- Whether the bot's disposition lets it attack `threat`.
local function wants_to_attack(mind, threat)
    local disposition = mind:current_disposition()
    if disposition == bots.IGNORE_ENEMIES then
        return false
    elseif disposition ~= bots.SELF_DEFENSE or host.is_looking_at_me(cx, threat) then
        return true
    end
    -- attack if enemy very close
    return is_near(threat, SELF_DEFENSE_RANGE)
end

--- The bot became conscious of the enemy `threat`.
local function face(mind, threat)
    host.note_threat(cx)
    if mind:is_using_grenade() then
        if host.position_of(cx, threat) then
            mind:throw_grenade(answer.x, answer.y, answer.z)
        end
    elseif not wants_to_attack(mind, threat) then
        -- dont attack, but keep track of nearby enemies
        mind:set_enemy(threat)
        mind.is_enemy_visible = true
    elseif threat ~= body.enemy or not body.is_attacking then
        -- if hiding with a knife, wait until threat is close
        if
            not (mind:is_using_knife() and mind.state == bots.HIDE)
            or is_near(threat, KNIFE_ATTACK_RANGE)
        then
            mind:attack(threat)
        end
    end
    -- if we aren't attacking but we are being attacked, retaliate
    if
        not body.is_attacking
        and mind:current_disposition() ~= bots.IGNORE_ENEMIES
        and f32(me.time - body.attacked_timestamp) < 1
    then
        -- we may not be attacking our attacker, but at least we're not just taking it
        mind:attack(threat)
        mind:print("Ouch! Retaliating!\n")
    end
end

--- Keeps an eye on the enemy that the bot has.
local function watch_enemy(mind)
    local enemy = body.enemy
    if enemy == 0 then
        mind.is_enemy_visible = false
        return
    end
    if mind:is_aware_of_death() then
        -- we have noticed that our enemy has died
        body.enemy, mind.is_enemy_visible = 0, false
        return
    end
    -- note we're not checking FOV - once we've acquired an enemy (which does check FOV), assume
    -- we know roughly where he is
    mind.visible_enemy_parts = host.visible_parts(cx, enemy)
    mind.is_enemy_visible = mind.visible_enemy_parts ~= 0
    if mind.is_enemy_visible then
        mind:see_enemy()
    end
    if host.is_player_alive(cx, enemy) then
        mind.enemy_death_timestamp = 0
    elseif mind.enemy_death_timestamp == 0 then
        -- note time of death (to allow bots to overshoot for a time)
        mind.enemy_death_timestamp = me.time
    end
end

--- Enemy acquisition.
local function look_for_enemies(mind)
    local threat = host.look_for_enemies(cx)
    if threat ~= 0 then
        face(mind, threat)
    end
    watch_enemy(mind)
    -- if we have seen an enemy recently, keep an eye on him if we can
    mind.is_aiming = body.enemy ~= 0 and mind:since_enemy() < 3
    -- Hack to fire while retreating
    if mind:current_disposition() == bots.IGNORE_ENEMIES then
        mind:fire_at_enemy()
    end
end

--- What `bot_traceview` draws. The other values draw only for the player of a listen server who
--- watches the bot.
local function draw_debug_view()
    if me.bot_traceview == 101 then
        if not host.is_friend_in_line_of_fire(cx) then
            host.draw_line_of_fire(cx)
        end
    elseif me.bot_traceview == 3 then
        host.draw_approach_points(cx)
    elseif me.bot_traceview == 5 then
        host.draw_encounter(cx)
    end
end

--- Ten times a second, after ResetCommand. Dead bots do not get here. The learning of a map is in
--- the server. `bot_show_nav` draws nothing on a dedicated server.
local function update(mind)
    mind:update_chatter()
    host.update_voice_feedback(cx)
    draw_debug_view()
    if me.bot_stop ~= 0 then
        return
    end
    notice_place(mind)
    -- if we're blind, retreat!
    if me.is_blind then
        if not mind:is_at_hiding_spot() then
            -- m_blindMoveDir: RIGHT, BACKWARD, LEFT, or else (UP, DOWN) a crouch
            local dir = body.blind_move_dir
            if dir == 0 then
                mind:move_forward()
            elseif dir == 1 then
                mind:strafe_right()
            elseif dir == 2 then
                mind:move_backward()
            elseif dir == 3 then
                mind:strafe_left()
            else
                mind:crouch()
            end
        end
        if body.blind_fire then
            mind:primary_attack()
        end
        return
    end
    look_for_enemies(mind)
    mind:update_weapons()
    if me.order ~= 0 then
        mind:respond_to_radio_commands()
    end

    -- make way
    if
        mind.avoid ~= 0
        and me.time - mind.avoid_timestamp < AVOID_TIME
        and host.position_of(cx, mind.avoid)
    then
        mind:strafe_away_from(answer.x, answer.y)
    else
        mind.avoid = 0
    end
    update_jump_crouch(mind)

    -- if we're using a sniper rifle and are no longer attacking, stop looking thru scope
    if
        not mind:is_at_hiding_spot()
        and not body.is_attacking
        and mind:is_using_sniper_rifle()
        and mind:is_using_scope()
    then
        mind:secondary_attack()
    end
    -- A blind bot does not get here.
    mind:update_peripheral_vision()
    if body.bomber ~= 0 and host.position_of(cx, body.bomber) then
        mind:spotted_bomber(body.bomber, answer.x, answer.y, answer.z)
    end
    if body.sees_sniper and bots.is_elapsed(mind.saw_sniper_timer) then
        mind:spotted_sniper()
        mind.saw_sniper_timer = bots.start_timer(20)
    end
    if mind:can_see_loose_bomb() then
        mind:spotted_loose_bomb(answer.x, answer.y, answer.z)
    end
    attend_scenario(mind)
    consider_following(mind)
    if body.leader ~= 0 then
        reconsider_following(mind)
    else
        consider_waiting(mind)
    end
    if body.is_attacking then
        mind:update_attack()
    else
        states[mind.state].update(mind)
    end

    if mind.is_waiting_to_toss then
        mind:reset_stuck_monitor()
        mind:clear_movement()
    end

    -- don't move while reloading unless we see an enemy
    if me.in_reload and not mind.is_enemy_visible then
        mind:reset_stuck_monitor()
        mind:clear_movement()
    end
    if not body.is_attacking then
        mind:wait_for_hostages()
    end
    -- remember our prior safe time status
    mind.was_safe = mind:is_safe()
end

--- The bot spawned: CCSBot::SpawnBot, from ResetValues on.
function bots.spawn()
    local mind = wake()
    mind:reset()
    mind:idle()
    mind:set_state(bots.BUY)
end

--- A thirtieth of a second passed: CBot::BotThink. Every third time is `full`: 1, or 2 while the
--- map is learned, when there is no upkeep.
function bots.think(full)
    local mind = wake()
    if full ~= 2 then
        mind:upkeep()
    end
    if full ~= 0 then
        mind:clear_movement()
        update(mind)
    end
end

--- The bot is about to die.
function bots.killed()
    wake():end_chatter()
end

-- The events that change what a bot does: CCSBot::OnEvent.

--- A Terrorist planted the bomb, and this bot is alive.
function bots.bomb_planted()
    local mind = wake()
    -- if we're a CT, forget what we're doing and go after the bomb
    if me.team == bots.CT then
        mind:idle()
    end
    -- if we are following someone, stop following
    if body.leader ~= 0 then
        mind:stop_following()
        mind:idle()
    end
end

--- An enemy took a hostage, and this Terrorist is alive and heard it.
function bots.hostage_used()
    local mind = wake()
    mind:hostages_being_taken()
    -- if we see a free hostage, or already guard an escape zone, stay
    if
        not host.nearest_visible_hostage(cx)
        and mind.task ~= bots.TASK_GUARD_HOSTAGE_RESCUE_ZONE
        and mind:guard_random_zone()
    then
        mind.task = bots.TASK_GUARD_HOSTAGE_RESCUE_ZONE
        mind:set_disposition(bots.OPPORTUNITY_FIRE)
        mind:print("Trying to beat them to an escape zone!\n")
    end
end

--- The bits of `news` in `bots.player_died`, as events.rs packs them.
local DIED_FRIEND, DIED_BY_FRIEND = 0x10000, 0x20000
local KNIFE_AMBUSH_CHANCE = 50

--- Whether the bot sees where the victim of `news` is.
local function sees_victim(news, check_fov)
    return host.position_of(cx, band(news, 0xff))
        and host.is_visible(cx, answer.x, answer.y, answer.z, check_fov)
end

--- If we just saw a nearby friend die, and we haven't yet acquired an enemy automatically
--- acquire our dead friend's killer. Returns true when the bot goes after the killer.
local function avenge(mind, news, killer)
    if body.is_attacking then
        return false
    end
    local disposition = mind:current_disposition()
    if disposition ~= bots.ENGAGE_AND_INVESTIGATE and disposition ~= bots.OPPORTUNITY_FIRE then
        return false
    end
    -- check that attacker is an enemy (for friendly fire, etc)
    if killer == 0 or band(news, DIED_BY_FRIEND) ~= 0 then
        return false
    end
    -- check if we saw our friend die - dont check FOV - assume we're aware of our surroundings
    -- in combat; snipers stay put
    if me.is_sniper or not sees_victim(news, false) then
        return false
    end
    -- people are dying - we should hurry
    mind.hurry_timer = bots.start_timer(random_float(cx, 10, 15))
    -- if we're hiding with only our knife, be a little more cautious
    if
        mind.state ~= bots.HIDE
        or not mind:is_using_knife()
        or random_float(cx, 0, 100) < KNIFE_AMBUSH_CHANCE
    then
        mind:print("Attacking our friend's killer!\n")
        mind:attack(killer)
        return true
    end
    return false
end

--- Somebody died, and this bot is alive. `news` has the victim, the killer and what they
--- are to the bot.
function bots.player_died(news)
    local mind = wake()
    local killer = band(rshift(news, 8), 0xff)
    local is_friend = band(news, DIED_FRIEND) ~= 0
    if is_friend and avenge(mind, news, killer) then
        return
    end
    if is_friend then
        -- chastise friendly fire from humans
        if killer ~= 0 and not host.is_player_bot(cx, killer) and band(news, DIED_BY_FRIEND) ~= 0 then
            if killer ~= me.slot then
                mind:killed_friend()
            end
        end
        if mind.state == bots.HUNT then
            mind:print("Rethinking hunt due to teammate death\n")
            mind:idle()
        elseif body.is_attacking then
            mind:rethink_attack()
        end
        return
    end
    -- an enemy was killed
    -- only chatter about enemy kills if we see them occur, and they were the last one we see
    if killer == 0 or band(news, DIED_BY_FRIEND) == 0 or mind:nearby_enemy_count() > 1 then
        return
    end
    -- report if number of enemies left is few
    mind:report_enemies_remaining()
    -- congratulate teammates on their kills
    if sees_victim(news, true) and killer ~= me.slot then
        local delay = f32(random_float(cx, 2, 3))
        if not host.is_player_bot(cx, killer) then
            mind:say("NiceShotSir", 3, delay)
        elseif random_float(cx, 0, 100) < 40 then
            mind:say("NiceShot", 3, delay)
        end
    end
end

local COS_45 = f32(0.7071)

--- Looks to where the enemy that hurt the bot may be, and is stunned for a moment.
local function panic(mind, enemy)
    -- perp, across the view, is (-dir_y, dir_x)
    local dir_x, dir_y = host.bot_cos(cx, body.yaw), host.bot_sin(cx, body.yaw)
    local x, y
    if me.skill >= 0.5 then
        host.position_of(cx, enemy)
        local to_x, to_y = answer.x - me.x, answer.y - me.y
        local distance = sqrt(to_x * to_x + to_y * to_y)
        if distance > 0 then
            to_x, to_y = to_x / distance, f32(to_y / distance)
        else
            to_x, to_y = 1, 0
        end
        local along = f32(to_x * dir_x + to_y * dir_y)
        local shift = random_float(cx, -75, 75)
        -- the published build rounds this product, but not where the bot looks ahead
        local ahead = f32(dir_x * 100)
        if along > COS_45 then
            x = me.x + dir_x * 100 - dir_y * shift
            y = me.y + dir_y * 100 + dir_x * shift
        elseif along < -COS_45 then
            x = me.x - ahead - dir_y * shift
            y = me.y - dir_y * 100 + dir_x * shift
        elseif to_y * dir_x - to_x * dir_y > 0 then
            x = me.x - dir_y * 100 + dir_x * shift
            y = me.y + ahead + dir_y * shift
        else
            x = me.x + dir_y * 100 + dir_x * shift
            y = me.y - ahead + dir_y * shift
        end
    else
        local side = random_float(cx, -200, 200) * 2
        x = me.x - dir_x * 200 - dir_y * side
        y = me.y - dir_y * 200 + dir_x * side
    end
    local z = f32(me.z + random_float(cx, -50, 50))
    mind.surprise_delay = f32(random_float(cx, f32(0.1), f32(0.2)))
    mind.surprise_timestamp = me.time
    mind:set_look_at(f32(x), f32(y), z, bots.PRIORITY_HIGH, 0, false, 5)
    mind:print("Aaaah!\n")
end

--- The end of CCSBot::TakeDamage, at the first hit of `attacker` in this frame.
function bots.hurt(attacker)
    local mind = wake()
    -- being hurt by an enemy we can't see causes panic
    if mind:is_surprised() or host.is_player_visible(cx, attacker) then
        return
    end
    -- a bot that fights an enemy in sight keeps its head more often, the more skill it has
    if body.is_attacking and mind.is_enemy_visible then
        local dullness = f32(1 - me.skill)
        if not (dullness * dullness * 50 > random_float(cx, 0, 100)) then
            return
        end
    end
    panic(mind, attacker)
end

--- The enemy of this bot fires or reloads, while the bot holds its knife.
function bots.rush()
    wake():force_run(5)
end

--- Something blocks the way: a player that the bot lets pass, or a thing that it breaks unless it
--- is busy with an enemy.
function bots.touch(other)
    local mind = wake()
    local priority = host.priority(cx, other)
    if priority >= 0 then
        -- if we are defusing a bomb, don't move
        if mind.state == bots.DEFUSE then
            return
        end
        -- if we were to move out of the way of a less important player, we would both jitter
        if host.priority(cx, me.slot) < priority then
            return
        end
        if mind.avoid ~= 0 and host.priority(cx, mind.avoid) < priority then
            return
        end
        mind.avoid, mind.avoid_timestamp = other, me.time
        return
    end
    if body.is_attacking then
        return
    end
    local x, y, z = mind.goal_x, mind.goal_y, f32(mind.goal_z + bots.HALF_HUMAN_HEIGHT)
    if host.is_breakable_in_the_way(cx, other, x, y, z, mind.path_length ~= 0) then
        mind:set_look_at(answer.x, answer.y, answer.z, bots.PRIORITY_HIGH, BREAK_TIME)
        if mind:is_using_grenade() then
            host.equip_best_weapon(cx, false)
            return
        end
        mind:primary_attack()
    end
end
