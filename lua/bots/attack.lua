--- How a bot fights: whom it attacks, where it aims, when it shoots and how it dodges.
---
--- The attack is not one of `bots.states`. It runs instead of the state that the bot has, and
--- the bot goes on with that state afterwards.

local bots = ...

local cx, me, body, host, answer = bots.cx, bots.me, bots.body, bots.host, bots.answer
local Mind = bots.Mind
local f32 = bots.f32
local band = bit.band
local abs, max, min, sqrt = math.abs, math.max, math.min, math.sqrt
local sin, cos, atan = math.sin, math.cos, math.atan
local random_float = host.random_float

local HIGH = bots.PRIORITY_HIGH
local HALF_HUMAN_WIDTH = bots.HALF_HUMAN_WIDTH

--- A bit of `visible_enemy_parts`: VisiblePartType.
local CHEST, HEAD, LEFT_SIDE, RIGHT_SIDE = 1, 2, 4, 8

--- DodgeStateType
local STEADY_ON, SLIDE_LEFT, SLIDE_RIGHT, JUMP = 0, 1, 2, 3

local WEAPON_HEGRENADE, WEAPON_C4, WEAPON_SMOKEGRENADE, WEAPON_FLASHBANG = 4, 6, 9, 25

-- The constants that are floats in the original.
local COMMAND_INTERVAL = f32(1 / 30)
local FOCUS, TO_RADIANS, HALF_TURN = f32(0.1), f32(math.pi / 180), 0.0055555557
local SPRAY_SKILL, STAND_SKILL = f32(0.8), f32(0.66)
local THIRD, HUMAN_DELAY = f32(33.3), f32(0.1)
local SCOPE_TIME, GLIMPSE, LOST_TIME = f32(0.2), f32(0.1), f32(0.4)
local PISTOL_RANGE = f32(999999.9)

-- The enemy of the bot.

function Mind:set_enemy(enemy)
    if body.enemy ~= enemy then
        body.enemy = enemy
        self.enemy_acquire_timestamp = me.time
    end
end

function Mind:ignore_enemies(duration)
    self.ignore_enemies_timer = bots.start_timer(duration)
end

--- Whether the bot noticed that its enemy died.
function Mind:is_aware_of_death()
    local enemy, died = body.enemy, self.enemy_death_timestamp
    if died == 0 or enemy == 0 then
        return died ~= 0
    end
    return not host.is_player_alive(cx, enemy) and me.time - died > 1 - me.skill
end

--- How many more enemies than friends are near, 0 for a bot that is not outnumbered.
local function outnumbered_count(mind)
    return max(mind:nearby_enemy_count() - 1 - mind:nearby_friend_count(), 0)
end

-- The aim.

--- Picks how far from its target the bot aims next. An `accuracy` of 1 hits.
local function set_aim_offset(mind, accuracy)
    -- if our accuracy is less than perfect, it will improve as we "focus in" while not rotating
    -- our view
    if accuracy < 1 then
        -- if we moved our view, reset our "focus" mechanism
        if mind:is_view_moving(100) then
            mind.aim_spread_timestamp = me.time
        end
        -- focusTime is the time it takes for a bot to "focus in" for very good aim, from 2 to 5
        -- seconds
        local focus_time = max(5 * (1 - accuracy), 2)
        local focus = min((me.time - mind.aim_spread_timestamp) / focus_time, 0.75)
        accuracy = f32(max(accuracy, focus))
    end
    if me.is_watched then
        mind:print(string.format("Accuracy = %4.3f\n", accuracy))
    end
    -- aim error increases with distance, such that actual crosshair error stays about the same
    local x, y, z = mind.enemy_x - me.x, mind.enemy_y - me.y, mind.enemy_z - me.z
    local range = sqrt(x * x + y * y + z * z)
    local spread = f32(range * (me.fov / 90) * 0.1)
    spread = f32(spread * (1 - accuracy))
    mind.aim_goal_x = f32(random_float(cx, -spread, spread))
    mind.aim_goal_y = f32(random_float(cx, -spread, spread))
    mind.aim_goal_z = f32(random_float(cx, -spread, spread))
    -- define time when aim offset will automatically be updated
    mind.aim_offset_timestamp = f32(me.time + random_float(cx, 0.25, 1))
end

--- Wiggles the aim error based on the skill of the bot.
local function update_aim_offset(mind)
    if me.time >= mind.aim_offset_timestamp then
        set_aim_offset(mind, me.skill)
    end
    -- move current offset towards goal offset
    local x, y, z = mind.aim_offset_x, mind.aim_offset_y, mind.aim_offset_z
    mind.aim_offset_x = f32(x + FOCUS * (mind.aim_goal_x - x))
    mind.aim_offset_y = f32(y + FOCUS * (mind.aim_goal_y - y))
    mind.aim_offset_z = f32(z + FOCUS * (mind.aim_goal_z - z))
end

--- Whether the bot aims at the chest although it could hit the head. Bots with low skill do it
--- always, and the others with a weapon that sprays or that kills with any hit.
local function aims_at_chest(mind)
    return mind:is_using_awp()
        or mind:is_using_shotgun()
        or mind:is_using_machinegun()
        or me.skill < SPRAY_SKILL
        or (me.is_recoil_high and not mind:is_using_pistol() and not mind:is_using_sniper_rifle())
end

--- Where the bot aims at an enemy that it sees. The height is not rounded yet.
local function visible_target(mind)
    local enemy = body.enemy
    host.position_of(cx, enemy)
    local x, y, z = answer.x, answer.y, answer.z
    if me.skill > 0.5 then
        -- aim ahead of a moving enemy
        host.velocity_of(cx, enemy)
        x = f32((answer.x - me.velocity_x) * COMMAND_INTERVAL * 3 + x)
        y = f32((answer.y - me.velocity_y) * COMMAND_INTERVAL * 3 + y)
        z = f32((answer.z - me.velocity_z) * COMMAND_INTERVAL * 3 + z)
    end
    -- how far the feet are below the origin: `origin.z - GetFeetZ()`, never rounded in between
    local feet = body.crouching and 18 or 36
    local parts = mind.visible_enemy_parts
    if band(parts, CHEST) ~= 0 and aims_at_chest(mind) then
        -- No headshots
        return x, y, z - feet * 0.25
    elseif band(parts, HEAD) ~= 0 then
        return x, y, z
    elseif band(parts, CHEST) ~= 0 then
        return x, y, z - feet * 0.5
    end
    local side = HALF_HUMAN_WIDTH
    if band(parts, LEFT_SIDE) == 0 then
        if band(parts, RIGHT_SIDE) == 0 then
            -- must see feet
            return x, y, z - (feet + feet)
        end
        side = -side
    end
    host.position_of(cx, enemy)
    local to_x, to_y = answer.x - me.x, answer.y - me.y
    local distance = sqrt(to_x * to_x + to_y * to_y)
    if distance > 0 then
        to_x, to_y = to_x / distance, to_y / distance
    else
        to_x, to_y = 1, 0
    end
    return x - side * to_y, y + side * to_x, z - feet * 0.5
end

--- The part of CCSBot::Upkeep for a bot that aims at its enemy. The bot looks where it aims and
--- nowhere else.
function Mind:aim()
    update_aim_offset(self)
    if body.enemy == 0 or not host.position_of(cx, body.enemy) then
        return
    end
    local x, y, z
    if self.is_enemy_visible then
        x, y, z = visible_target(self)
    else
        x, y, z = self.enemy_x, self.enemy_y, self.enemy_z
    end
    -- add in aim error
    x, y, z = x + self.aim_offset_x, y + self.aim_offset_y, z + self.aim_offset_z
    self.aim_x, self.aim_y, self.aim_z = f32(x), f32(y), f32(z)
    host.vec_to_angles(cx, x - me.x, y - me.y, z - me.z)
    self.look_yaw = answer.y
    self.look_pitch = f32(360 - answer.x)
end

-- The trigger.

function Mind:is_surprised()
    return me.time - self.surprise_timestamp < 5
end

local function surprise_delay(mind)
    return mind:is_surprised() and mind.surprise_delay or 0
end

local function clear_surprise_delay(mind)
    mind.surprise_delay, mind.surprise_timestamp = 0, 0
end

--- Whether the bot looks at its target, and how far the target is. From a distance the view has
--- to be more exact.
local function is_on_target(mind)
    local x, y = mind.aim_x - me.x, mind.aim_y - me.y
    local range = f32(sqrt(x * x + y * y))
    if range > 0 then
        x, y = f32(x / range), f32(y / range)
    else
        x, y = 1, 0
    end
    local yaw = f32(body.yaw * TO_RADIANS)
    local on_target = f32(f32(cos(yaw)) * x + f32(sin(yaw)) * y)
    -- aim more precisely with a sniper rifle
    -- because rifles' bullets spray, dont have to be very precise
    local half_size = mind:is_using_sniper_rifle() and HALF_HUMAN_WIDTH or 2 * HALF_HUMAN_WIDTH
    return on_target > f32(cos(f32(atan(f32(half_size / range))))), range
end

--- Pulls the trigger, or stabs when the enemy is near enough.
local function strike(mind, range)
    if not mind:is_using_knife() then
        mind:primary_attack()
    elseif range < 75 then
        -- if we are using a knife, only swing it if we're close
        -- since we've given ourselves away - run!
        mind:force_run(5)
        -- if our prey is facing away, backstab him!
        if not host.is_facing_me(cx, body.enemy) or random_float(cx, 0, 100) < THIRD then
            -- randomly choose primary and secondary attacks with knife
            mind:secondary_attack()
        else
            mind:primary_attack()
        end
    end
end

--- When the bot shoots again.
local function next_shot(mind, range)
    local delay = 0
    if mind:is_using_pistol() then
        -- high-skill bots fire their pistols quickly at close range
        if me.skill > 0.75 and range < PISTOL_RANGE then
            mind.is_rapid_firing = true
        else
            delay = random_float(cx, 0.15, 0.4)
        end
    elseif me.skill >= 0.5 and range >= 400 and not mind:is_using_machinegun() then
        -- if very close, fire full auto; otherwise fire short bursts for accuracy
        if not mind:is_using_sniper_rifle() and range > 800 then
            delay = random_float(cx, 0.3, 0.7)
        else
            delay = random_float(cx, 0.15, 0.5)
        end
    end
    -- subtract system latency
    return f32(f32(delay) - HUMAN_DELAY + me.time)
end

--- Fires at the enemy when the bot is ready, sees it and aims at it.
function Mind:fire_at_enemy()
    local enemy = body.enemy
    if enemy == 0 then
        self.is_rapid_firing = false
        return
    end
    -- if we are using a sniper rifle, stand still to shoot
    if self:is_using_sniper_rifle() and not self:is_not_moving() then
        return
    end
    local since = me.time - self.enemy_acquire_timestamp
    if
        me.time <= self.fire_weapon_timestamp
        or since < me.attack_delay
        or since < surprise_delay(self)
    then
        return
    end
    clear_surprise_delay(self)
    if
        (body.is_threat_shielded and host.is_facing_me(cx, enemy))
        or me.is_weapon_reloading
        or (me.weapon_clip == 0 and me.weapon ~= 0)
        or not self.is_enemy_visible
    then
        return
    end
    local is_aimed, range = is_on_target(self)
    if not is_aimed then
        return
    end
    -- if friendly fire is on, don't fire if a teammate is blocking our line of fire
    if not host.allows_friendly_fire(cx) or not host.is_friend_in_line_of_fire(cx) then
        strike(self, range)
    end
    self.fire_weapon_timestamp = next_shot(self, range)
end

-- The attack.

--- Whether two points are more than `range` apart: Vector::IsLengthGreaterThan.
local function are_far(ax, ay, az, bx, by, bz, range)
    local x, y, z = ax - bx, ay - by, az - bz
    return x * x + y * y + z * z > range * range
end

--- Whether the bot crouches for the whole fight: snipers and bots far from the enemy like to.
local function wants_to_crouch(mind)
    local enemy = body.enemy
    if enemy == 0 then
        return false
    end
    local chance = 50
    if not mind:is_using_sniper_rifle() then
        host.position_of(cx, enemy)
        if not are_far(me.x, me.y, me.z, answer.x, answer.y, answer.z, 750) then
            chance = f32(20 * (1 - me.aggression))
        end
    end
    -- make sure we can see if we crouch
    return random_float(cx, 0, 100) < chance and host.sees_when_crouched(cx, enemy)
end

local function enter(mind)
    local enemy = body.enemy
    -- Attack state does not save and restore the path
    mind:push_posture()
    mind:destroy_path()
    -- if we are using a knife, try to sneak up on our enemy from behind
    if enemy ~= 0 and mind:is_using_knife() and not host.is_facing_me(cx, enemy) then
        mind:walk()
    else
        mind:run()
    end
    -- GetOffLadder does nothing: the path that had the ladder is gone
    mind:reset_stuck_monitor()
    mind.attack_repath_timer = -1
    mind.has_seen_enemy = mind.is_enemy_visible
    mind.next_dodge_timestamp, mind.is_first_dodge = 0, true
    mind.is_enemy_hidden, mind.reacquire_timestamp = false, 0
    mind.pinned_down_timestamp = f32(me.time + random_float(cx, 7, 10))
    mind.shield_toggle_timestamp = f32(me.time + random_float(cx, 2, 10))
    mind.keeps_shield_down = false
    -- if we encountered someone while escaping, grab our weapon and fight!
    if mind.state == bots.ESCAPE_FROM_BOMB then
        host.equip_best_weapon(cx, false)
    end
    if mind:is_using_knife() then
        -- can't crouch and hold with a knife
        mind.crouch_and_hold = false
        mind:stand_up()
    else
        -- decide whether to crouch where we are, or run and gun (if we havent already)
        if not mind.crouch_and_hold then
            mind.crouch_and_hold = wants_to_crouch(mind)
        end
        if mind.crouch_and_hold then
            mind:crouch()
            mind:print("Crouch and hold attack!\n")
        end
    end
    mind.scope_timestamp, mind.did_ambush_check = 0, false
    -- tendency to dodge is proportional to skill
    local dodge_chance = f32(80 * me.skill)
    -- high skill bots always dodge if outnumbered
    if me.skill > 0.5 and outnumbered_count(mind) > 0 then
        dodge_chance = 100
    elseif mind:is_using_knife() then
        dodge_chance = 2 * dodge_chance
    end
    mind.dodges = random_float(cx, 0, 100) < dodge_chance
    -- decide whether we might bail out of this fight
    mind.is_coward = random_float(cx, 0, 100) > 100 * me.aggression
end

local function exit(mind)
    mind:print("AttackState:OnExit()\n")
    mind.crouch_and_hold = false
    -- clear any noises we heard during battle
    host.forget_noise(cx)
    mind:reset_stuck_monitor()
    -- resume our original posture
    mind:pop_posture()
    -- put shield away
    if me.is_shield_drawn then
        mind:secondary_attack()
    end
    mind.is_rapid_firing = false
    clear_surprise_delay(mind)
end

--- Enter the Attack state.
function Mind:attack(victim)
    -- zombies never attack
    if victim == 0 or me.bot_zombie ~= 0 then
        return
    end
    -- If mimicing the player, don't attack state
    if me.bot_mimic ~= 0 then
        return
    end
    -- cannot attack if we are reloading
    if me.is_weapon_reloading then
        return
    end
    -- change enemy
    self:set_enemy(victim)
    -- Do not "re-enter" the attack state if we are already attacking
    if body.is_attacking then
        return
    end
    -- if we are currently hiding, increase our chances of crouching and holding position
    self.crouch_and_hold = self:is_at_hiding_spot() and random_float(cx, 0, 100) < 60
    if me.is_watched then
        local text = "ATTACK BEGIN (reaction time = %g (+ update time), surprise time = %g, "
            .. "attack delay = %g)\n"
        self:print(text:format(me.reaction_time, self.surprise_delay, me.attack_delay))
    end
    body.is_attacking = true
    enter(self)
    -- cheat a bit and give the bot the initial location of its victim
    if host.position_of(cx, victim) then
        self.enemy_x, self.enemy_y, self.enemy_z = answer.x, answer.y, answer.z
    end
    body.last_saw_enemy = me.time
    self.aim_spread_timestamp = me.time
    -- compute the angle difference between where are looking, and where we need to look
    host.vec_to_angles(cx, self.enemy_x - me.x, self.enemy_y - me.y, self.enemy_z - me.z)
    local turn = abs(self.look_yaw - answer.y)
    while turn > 180 do
        turn = turn - 360
    end
    -- immediately aim at enemy - accuracy penalty depending on how far we must turn to aim
    -- accuracy is halved if we have to turn 180 degrees
    turn = f32(abs(turn) * HALF_TURN)
    set_aim_offset(self, f32(me.skill / (1 + turn)))
    -- define time when aim offset will automatically be updated
    -- longer time the more we had to turn (surprise)
    self.aim_offset_timestamp = f32(me.time + random_float(cx, f32(0.25 + turn), 1.5))
end

--- Exit the Attack state
function Mind:stop_attacking()
    self:print("ATTACK END\n")
    exit(self)
    body.is_attacking = false
    -- if we are following someone, go to the Idle state after the attack to decide whether we
    -- still want to follow
    if body.leader ~= 0 then
        self:idle()
    end
end

--- When we are done attacking, this is invoked
local function give_up(mind)
    if mind.task == bots.TASK_SNIPING then
        -- stay in our hiding spot
        mind:hide(body.last_known_area, -1, 50)
    else
        mind:stop_attacking()
    end
end

--- Leaves the fight for a spot that no enemy sees, and waits there for `duration` seconds.
local function slip_away(mind, ignore_time, duration, holds)
    local x, y, z = answer.x, answer.y, answer.z
    -- ignore enemies for a second to give us time to hide
    -- reaching our hiding spot clears our disposition
    mind:ignore_enemies(ignore_time)
    mind:run()
    mind:stand_up()
    mind:hide_at(x, y, z, duration, holds)
end

--- Returns false if there is no safe spot near.
function Mind:try_to_retreat()
    if not host.retreat_spot(cx, 1000) then
        return false
    end
    local x, y, z = answer.x, answer.y, answer.z
    local duration = random_float(cx, 3, 15)
    self:ignore_enemies(10)
    self:stand_up()
    self:run()
    self:hide_at(x, y, z, duration)
    self:print("Retreating to a safe spot!\n")
    return true
end

--- Runs to a spot nearby to reload there, the end of CCSBot::ReloadCheck.
function Mind:retreat_to_reload()
    self:print("Retreating to a safe spot to reload!\n")
    if host.retreat_spot(cx, 1000) then
        slip_away(self, 10, 0)
    end
end

--- Decides whether the bot has had enough: it is pinned down, or there are too many enemies.
local function consider_retreat(mind)
    if not bots.is_elapsed(mind.retreat_timer) then
        return
    end
    -- If we've been fighting this battle for awhile, we're "pinned down" and need to do something
    -- else. If we are outnumbered, retreat.
    local count = outnumbered_count(mind)
    local is_pinned_down = me.time > mind.pinned_down_timestamp
    if
        is_pinned_down
        or (count > 0 and mind.is_coward)
        or (count >= 2 and me.aggression < 1)
    then
        -- tell our teammates our plight
        if is_pinned_down then
            mind:pinned_down()
        else
            mind:scared()
        end
        mind.retreat_timer = bots.start_timer(random_float(cx, 3, 15))
        if not mind:try_to_retreat() then
            mind:print("I want to retreat, but no safe spots nearby!\n")
        elseif mind:is_using_sniper_rifle() then
            -- if we are a sniper, equip our pistol so we can fire while retreating
            host.equip_pistol(cx)
        end
    end
end

--- Charges the enemy with the knife.
local function fight_with_knife(mind, enemy)
    -- can't crouch and hold with a knife
    mind.crouch_and_hold = false
    mind:stand_up()
    -- if we are using a knife and our prey is looking towards us, run at him
    if host.is_facing_me(cx, enemy) then
        mind:force_run(5)
        mind.hurry_timer = bots.start_timer(10)
    else
        mind:walk()
    end
    -- slash our victim
    mind:fire_at_enemy()
    -- if our victim has moved, repath
    host.position_of(cx, enemy)
    local x, y, z = answer.x, answer.y, answer.z
    local must_repath = mind.path_length == 0
    if not must_repath then
        local end_x, end_y, end_z = mind:path_end()
        must_repath = are_far(end_x, end_y, end_z, x, y, z, 100)
    end
    if must_repath and bots.is_elapsed(mind.attack_repath_timer) then
        local area = host.nearest_area_to(cx, x, y, z)
        mind:compute_path(area, true, x, y, z, bots.FASTEST_ROUTE)
        mind.attack_repath_timer = bots.start_timer(0.5)
    end
    -- move towards victim
    if mind:follow_path(false) ~= bots.PROGRESSING then
        mind:destroy_path()
    end
end

--- Raises the shield when the enemy could shoot, and puts it away to shoot,
local function handle_shield(mind, enemy)
    local wants = mind.is_enemy_visible
        and not mind.keeps_shield_down
        and not body.is_threat_reloading
        and not me.in_reload
        and host.is_looking_at_me(cx, enemy)
    if me.is_shield_drawn ~= wants then
        mind:secondary_attack()
    end
    if me.time > mind.shield_toggle_timestamp then
        mind.shield_toggle_timestamp = f32(me.time + random_float(cx, 0.5, 2))
        -- toggle shield force open
        mind.keeps_shield_down = not mind.keeps_shield_down
    end
end

--- Takes the pistol when the enemy is too near for a sniper rifle or too far for a shotgun,
local function check_range(mind, enemy)
    local is_sniper = mind:is_using_sniper_rifle()
    if not is_sniper and not mind:is_using_shotgun() then
        return
    end
    host.position_of(cx, enemy)
    local x, y, z = answer.x, answer.y, answer.z
    if is_sniper and bots.are_near(x, y, z, me.x, me.y, me.z, 310) then
        host.equip_pistol(cx)
    elseif not is_sniper and are_far(x, y, z, me.x, me.y, me.z, 1000) then
        host.equip_pistol(cx)
    end
end

--- Looks through the scope. Returns whether the bot waits for it.
local function waits_for_scope(mind)
    -- for Scouts and AWPs, we need to wait for zoom to resume
    if me.resumes_zoom then
        mind.scope_timestamp = me.time
        return true
    end
    local x, y, z = mind.aim_x - me.x, mind.aim_y - me.y, mind.aim_z - me.z
    local range = f32(sqrt(x * x + y * y + z * z))
    -- dont adjust zoom level if we're already zoomed in - just fire
    if mind:zoom_level() == 0 and mind:adjust_zoom(range) then
        mind.scope_timestamp = me.time
    end
    -- force us to wait until zoomed in before firing
    return me.time - mind.scope_timestamp < f32(SCOPE_TIME + me.reaction_time)
end

--- The enemy is out of sight for `unseen` seconds. Returns whether the bot left the fight.
local function lose_sight(mind, unseen)
    -- attend to nearby enemy gunfire
    if unseen > 0.5 and mind:can_hear_gunfire() then
        -- give up the attack, since we didn't want it in the first place
        give_up(mind)
        -- The end of the attack forgets the noise, and then there is nothing to look at.
        if me.noise_timestamp > 0 then
            mind:set_look_at(me.noise_x, me.noise_y, me.noise_z, HIGH, 0)
        end
        mind:print("Checking nearby threatening enemy gunfire!\n")
        return true
    end
    -- check if we have lost track of our enemy during combat
    if unseen > 0.25 then
        mind.is_enemy_hidden = true
    end
    if unseen <= GLIMPSE then
        return false
    end
    if mind:current_disposition() ~= bots.ENGAGE_AND_INVESTIGATE then
        -- give up the attack, since we didn't want it in the first place
        give_up(mind)
        return true
    end
    -- decide whether we should hide and "ambush" our enemy
    if mind.has_seen_enemy and not mind.did_ambush_check then
        if random_float(cx, 0, 100) < THIRD then
            -- hide in ambush nearby
            local duration = random_float(cx, 3, 15)
            if host.retreat_spot(cx, 200) then
                slip_away(mind, 1, duration, true)
                return true
            end
        end
        -- don't check again
        mind.did_ambush_check = true
    end
    return false
end

--- Goes after an enemy that the bot has not seen for long. Returns whether it left the fight.
local function chase(mind, enemy, unseen)
    -- if we haven't seen our enemy for a long time, chase after them
    local chase_time = f32(2 + 2 * (1 - me.aggression))
    if mind:is_using_sniper_rifle() then
        -- if we are sniping, be very patient
        chase_time = f32(chase_time + 3)
    elseif body.crouching then
        -- if we are crouching, be a little patient
        chase_time = f32(chase_time + 1)
    end
    -- if we can't see the enemy, and have either seen him but currently lost sight of him,
    -- or haven't yet seen him, chase after him (unless we are a sniper)
    if unseen <= chase_time and mind.has_seen_enemy then
        return false
    end
    if mind.task == bots.TASK_SNIPING then
        -- snipers don't chase their prey - they wait for their prey to come to them
        give_up(mind)
    else
        -- move to last known position of enemy
        mind:go_after_enemy(enemy)
    end
    return true
end

--- Moves to where the bot last saw its enemy, until `enemy` is dead.
function Mind:go_after_enemy(enemy)
    self.task, body.chased = bots.TASK_MOVE_TO_LAST_KNOWN_ENEMY_POSITION, enemy
    self:move_to(self.enemy_x, self.enemy_y, self.enemy_z)
end

--- The enemy that hurt the bot last, or 0 if it is dead.
local function living_attacker()
    local attacker = body.attacker
    return attacker ~= 0 and host.is_player_alive(cx, attacker) and attacker or 0
end

--- Picks the next way to dodge, which is another one each time.
local function pick_dodge(mind)
    local next
    repeat
        -- high-skill bots may jump when first engaging the enemy (if they are moving)
        local can_jump = mind.is_first_dodge
            and me.skill > 0.5
            and random_float(cx, 0, 100) < THIRD
            and not mind:is_not_moving()
        next = host.random_long(cx, 0, can_jump and JUMP or SLIDE_RIGHT)
    until mind.is_first_dodge or next ~= mind.dodge_state
    mind.dodge_state = next
    mind.next_dodge_timestamp = f32(me.time + random_float(cx, 0.3, 1))
    mind.is_first_dodge = false
end

--- Moves about so that the enemy misses.
local function dodge(mind, enemy)
    host.position_of(cx, enemy)
    local x, y = answer.x - me.x, answer.y - me.y
    local range = sqrt(x * x + y * y)
    -- move towards (or away from) enemy if we are using a knife, behind a corner, or we aren't
    -- very skilled
    if me.skill < STAND_SKILL or not mind.is_enemy_visible then
        if range > me.combat_range + 125 then
            mind:move_forward()
            -- The call rounds it.
            range = f32(range)
        elseif range < me.combat_range - 125 then
            mind:move_backward()
            range = f32(range)
        end
    end
    -- don't dodge if enemy is facing away
    if range > 2000 or not host.is_facing_me(cx, enemy) then
        mind.dodge_state, mind.next_dodge_timestamp = STEADY_ON, 0
    elseif me.time >= mind.next_dodge_timestamp then
        pick_dodge(mind)
    end
    local state = mind.dodge_state
    if state == SLIDE_LEFT then
        mind:strafe_left()
    elseif state == SLIDE_RIGHT then
        mind:strafe_right()
    elseif state == JUMP and mind.is_enemy_visible then
        mind:jump(false)
    end
end

--- Perform attack behavior. A bot that retreats still does the rest this time, and its enemy
--- is the one it had, although the new state may have forgotten it.
function Mind:update_attack()
    -- can't be stuck while attacking
    self:reset_stuck_monitor()
    self.is_rapid_firing = false
    local weapon = me.weapon
    if
        weapon == WEAPON_C4
        or weapon == WEAPON_HEGRENADE
        or weapon == WEAPON_FLASHBANG
        or weapon == WEAPON_SMOKEGRENADE
    then
        host.equip_best_weapon(cx, false)
    end
    local enemy = body.enemy
    if enemy == 0 then
        give_up(self)
        return
    end
    -- keep track of whether we have seen our enemy at least once yet
    self.has_seen_enemy = self.has_seen_enemy or self.is_enemy_visible
    consider_retreat(self)
    if self:is_using_knife() then
        fight_with_knife(self, enemy)
        return
    end
    if me.has_shield then
        handle_shield(self, enemy)
    end
    check_range(self, enemy)
    if self:is_using_sniper_rifle() and waits_for_scope(self) then
        return
    end
    -- see if we "notice" that our prey is dead
    if self:is_aware_of_death() then
        give_up(self)
        return
    end
    local is_visible, unseen = self.is_enemy_visible, f32(self:since_enemy())
    if is_visible then
        -- we can see the enemy again - reset our ambush check
        self.did_ambush_check = false
        -- if the enemy is coming out of hiding, we need time to react
        if self.is_enemy_hidden then
            self.reacquire_timestamp = f32(me.time + me.reaction_time)
            self.is_enemy_hidden = false
        end
    elseif lose_sight(self, unseen) or chase(self, enemy, unseen) then
        return
    elseif f32(me.time - body.attacked_timestamp) < 3 then
        -- if we can't see our enemy at the moment, and were shot by a different visible enemy,
        -- engage them instead
        local attacker = living_attacker()
        if attacker ~= 0 and attacker ~= body.enemy then
            if host.is_player_visible(cx, attacker) then
                self:attack(attacker)
                self:print("Switching targets to retaliate against new attacker!\n")
            end
            return
        end
    end
    if me.time > self.reacquire_timestamp then
        self:fire_at_enemy()
    end
    if self.dodges and not self:is_using_sniper_rifle() and not self.crouch_and_hold then
        dodge(self, enemy)
    end
end

--- A teammate died while the bot attacks.
function Mind:rethink_attack()
    if self:since_enemy() > LOST_TIME then
        self:print("Rethinking my attack due to teammate death\n")
        -- allow us to sneak past windows, doors, etc
        self:ignore_enemies(1)
        -- move to last known position of enemy - this could cause us to flank if
        -- the danger has changed due to our teammate's recent death
        self:go_after_enemy(body.enemy)
    end
end
