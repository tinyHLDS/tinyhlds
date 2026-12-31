//! The functions that the minds call: the world, the weapons, and the searches that are too
//! heavy for a script.
//!
//! None of them raises a Lua error or unwinds. What has no answer gives 0 or false, and so does
//! a number that names nothing: each one that a script passes is looked up first.

use gs_proto::text::Text as _;
use std::any::Any;
use std::borrow::Cow;
use std::collections::BTreeMap;
use std::ffi::{c_char, CStr};
use std::panic::{catch_unwind, AssertUnwindSafe};

use gs_bsp::mathlib::vector_angles;
use gs_hooks::surface::{CvarRef, EngineApi, TraceResult};
use gs_hooks::CombatHooks;
use gs_nav::{
    bot_cos as cosine, bot_sin as sine, simple_ground_height, AreaId, LadderId, Place, Vec3,
    BENEATH_LIMIT, HALF_HUMAN_HEIGHT, IGNORE_GLASS, IGNORE_MONSTERS,
};

use super::events::Noise;
use super::gamestate::{self, HostageNews, Knowledge};
use super::layout::host;
use super::path::{self, NewPath, Trip};
use super::profile::BotProfile;
use super::senses::{team_number, Answer, Body, Ladder, Paths, Senses};
use super::sight;
use super::tasks::{self, Way};
use super::voice::{self, Unsaid, Verbosity};
use super::zones::{Level, Zone};
use super::{body, radio, util, BotManager};
use crate::actors::Actors;
use crate::buy;
use crate::client_commands::dev_print;
use crate::entity::GameState;
use crate::hostage::vec_to_yaw as yaw_of;
use crate::multiplay::{is_dormant, Rules};
use crate::player::join::JoinCtx;
use crate::player::{Ids, Player, Team};
use crate::rules::is_free_for_all;
use crate::weapons::alias::WeaponClass;
use crate::weapons::base::secondary_attack;
use crate::weapons::select;

/// What the scripts of a level see, and what their functions work with.
pub(super) struct Context {
    pub(super) senses: Senses,
    pub(super) body: Body,
    pub(super) answer: Answer,
    pub(super) ladder: Ladder,
    pub(super) paths: Paths,
    pub(super) unsaid: Unsaid,
    /// The bot that thinks.
    ent: u16,
    /// The think decides, and does not only move the head.
    full: bool,
    game: Option<Borrowed>,
    /// A panic in one of the functions. It goes on when the mind has returned, because it
    /// must not cross the frames of LuaJIT.
    pub(super) panic: Option<Box<dyn Any + Send>>,
}

/// The game, for as long as one mind runs.
struct Borrowed {
    state: *mut GameState,
    players: *mut BTreeMap<u16, Player>,
    rules: *mut Rules,
    ids: *const Ids,
    hooks: *const CombatHooks,
    eng: *mut dyn EngineApi,
}

/// The game, as one function of the mind uses it.
pub(super) struct World<'a> {
    pub(super) state: &'a mut GameState,
    pub(super) actors: Actors<'a>,
    pub(super) eng: &'a mut dyn EngineApi,
}

impl Borrowed {
    fn world(&mut self) -> World<'_> {
        // SAFETY: the pointers come from the references that `Runtime::call` holds while the
        // mind runs, and it does not use them in that time. One function runs at a time.
        unsafe {
            World {
                state: &mut *self.state,
                actors: Actors {
                    players: &mut *self.players,
                    rules: &mut *self.rules,
                    ids: &*self.ids,
                    hooks: &*self.hooks,
                },
                eng: &mut *self.eng,
            }
        }
    }
}

impl Context {
    /// A context for a level. It is too big for the stack.
    pub(super) fn boxed() -> Box<Context> {
        let mut memory = Box::<Context>::new_uninit();
        // SAFETY: each field is written once, or is a number for which zero is a value.
        unsafe {
            let context = memory.as_mut_ptr();
            context.write_bytes(0, 1);
            (&raw mut (*context).game).write(None);
            (&raw mut (*context).panic).write(None);
            memory.assume_init()
        }
    }

    /// Lends the game to the mind of the bot `ent`. Returns false when that is no bot.
    pub(super) fn enter(
        &mut self,
        state: &mut GameState,
        actors: &mut Actors<'_>,
        eng: &mut dyn EngineApi,
        ent: u16,
        full: bool,
    ) -> bool {
        (self.ent, self.full) = (ent, full);
        let eng: *mut (dyn EngineApi + '_) = eng;
        self.game = Some(Borrowed {
            state,
            players: actors.players,
            rules: actors.rules,
            ids: actors.ids,
            hooks: actors.hooks,
            // SAFETY: only the lifetime changes, and `leave` ends the loan in time.
            eng: unsafe {
                std::mem::transmute::<*mut (dyn EngineApi + '_), *mut dyn EngineApi>(eng)
            },
        });
        if !self.load_body(ent) {
            self.leave();
            return false;
        }
        self.sense();
        true
    }

    /// Runs a function of the scripts. After a panic none of them has an answer any more.
    fn guard<T: Default>(&mut self, function: impl FnOnce(&mut Context) -> T) -> T {
        let result = catch_unwind(AssertUnwindSafe(|| function(self)));
        result.unwrap_or_else(|panic| {
            self.game = None;
            self.panic = Some(panic);
            T::default()
        })
    }

    /// Copies the body of the bot `ent` to where the scripts see it.
    fn load_body(&mut self, ent: u16) -> bool {
        let Some(game) = &mut self.game else {
            return false;
        };
        let World { actors, eng, .. } = game.world();
        let Some(bot) = actors.players.get(&ent).and_then(|p| p.bot.as_ref()) else {
            return false;
        };
        self.body = bot.body;
        if let Some(v) = eng.ent(ent) {
            [self.body.pitch, self.body.yaw, self.body.roll] = v.v_angle;
        }
        true
    }

    /// Gives the body back to the bot.
    pub(super) fn keep_body(&mut self) {
        let Some(game) = &mut self.game else { return };
        let World { actors, eng, .. } = game.world();
        if let Some(v) = eng.ent_mut(self.ent) {
            v.v_angle = [self.body.pitch, self.body.yaw, self.body.roll];
        }
        let player = actors.players.get_mut(&self.ent);
        if let Some(bot) = player.and_then(|p| p.bot.as_mut()) {
            bot.body = self.body;
        }
    }

    /// Ends the loan of `enter`.
    pub(super) fn leave(&mut self) {
        self.game = None;
    }

    /// Reads the senses again, after something changed them.
    fn sense(&mut self) {
        if let Some(game) = &mut self.game {
            self.senses.fill(&game.world(), self.ent, self.full);
        }
    }

    fn answer_point(&mut self, [x, y, z]: Vec3) {
        (self.answer.x, self.answer.y, self.answer.z) = (x, y, z);
    }

    /// Answers with a point, if there is one.
    fn answer_some(&mut self, point: Option<Vec3>) -> bool {
        if let Some(point) = point {
            self.answer_point(point);
        }
        point.is_some()
    }

    /// The area that a mind names by its number, if the mesh has it. 0 is none.
    fn area(&mut self, number: i32) -> Option<AreaId> {
        let id = AreaId::from_number(number as u32)?;
        self.ask(|bots, _| bots.map.nav.get(id).map(|_| id))
    }

    /// m_lastKnownArea.
    fn last_area(&mut self) -> Option<AreaId> {
        self.area(self.body.last_known_area)
    }

    /// Runs something that changes what the bot carries, and then reads the senses again.
    fn change(&mut self, work: impl FnOnce(&mut World<'_>, u16)) {
        if let Some(game) = &mut self.game {
            work(&mut game.world(), self.ent);
        }
        self.sense();
    }

    /// Where the gun of the bot is, and where it points with the kick of the last shots. `Body`
    /// has the angles of this think, and the entity still those of the last.
    fn aim(&mut self) -> Option<(Vec3, Vec3)> {
        let eng = self.game.as_mut()?.world().eng;
        let [x, y, z] = eng.ent(self.ent)?.punchangle;
        let (body, me) = (&self.body, &self.senses);
        let [forward, ..] = crate::make_vectors([x + body.pitch, y + body.yaw, z + body.roll]);
        Some(([me.eye_x, me.eye_y, me.eye_z], forward))
    }

    /// What a bullet of the bot would hit first, through glass: the trace of
    /// IsFriendInLineOfFire and ComputeWeaponSightRange.
    fn trace_shot(&mut self) -> Option<TraceResult> {
        let (gun, forward) = self.aim()?;
        let end = along(gun, forward, 10000.0);
        let eng = self.game.as_mut()?.world().eng;
        Some(eng.trace_line(gun, end, IGNORE_GLASS, Some(self.ent)))
    }

    /// Changes the noise that the bot noted.
    fn change_noise(&mut self, change: impl FnOnce(&mut Noise)) {
        let Some(game) = &mut self.game else { return };
        if let Some(listener) = game.world().state.bots.listeners.get_mut(&self.ent) {
            change(&mut listener.noise);
        }
    }

    /// Asks the manager of the bots, with the engine for its cvars.
    fn ask<T: Default>(&mut self, question: impl FnOnce(&BotManager, &World<'_>) -> T) -> T {
        let world = self.game.as_mut().map(Borrowed::world);
        world.map_or_else(T::default, |world| question(&world.state.bots, &world))
    }

    /// Reads or changes what the bot knows about the round.
    fn learn<T: Default>(&mut self, lesson: impl FnOnce(&mut Knowledge) -> T) -> T {
        let Some(game) = &mut self.game else {
            return T::default();
        };
        let knows = game.world().state.bots.knowledge.get_mut(&self.ent);
        let result = knows.map_or_else(T::default, lesson);
        self.sense();
        result
    }

    /// A zone by its index.
    fn zone<T>(&mut self, index: i32, question: impl FnOnce(&Zone) -> T) -> Option<T> {
        self.ask(|bots, _| bots.map.zones.get(index as usize).map(question))
    }

    /// Asks the profile of the bot.
    fn profile<T: Default>(&mut self, question: impl FnOnce(&BotProfile) -> T) -> T {
        let ent = self.ent;
        self.ask(|_, world| {
            let bot = world.actors.players.get(&ent).and_then(|p| p.bot.as_ref());
            bot.map_or_else(T::default, |bot| question(&bot.profile))
        })
    }
}

/// `team_number` of the Terrorists.
const TERRORISTS: i32 = 1;

/// The point `range` from `start`, rounded once.
fn along(start: Vec3, dir: Vec3, range: f64) -> Vec3 {
    [0, 1, 2].map(|i| (f64::from(start[i]) + range * f64::from(dir[i])) as f32)
}

/// The entity that a mind names by its number. 0 is the world.
fn entity(number: i32) -> Option<u16> {
    u16::try_from(number).ok()
}

/// A text that a script passes, if it is not nil.
///
/// # Safety
/// The script passes a Lua string, which ends with a zero and lives until the call returns.
unsafe fn passed_text<'a>(text: *const c_char) -> Option<Cow<'a, str>> {
    (!text.is_null()).then(|| gs_proto::text::decode(unsafe { CStr::from_ptr(text) }.to_bytes()))
}

fn number(area: Option<AreaId>) -> i32 {
    area.map_or(0, |area| area.number() as i32)
}

host! {
    /// The functions, at the same place in Rust and in Lua.
    struct Host for Context;

    /// PrintIfWatched: the name of the bot and `text`, if anybody asked for it.
    fn print(cx, text: *const c_char) {
        // SAFETY: it comes from a script.
        let Some(text) = (unsafe { passed_text(text) }) else { return };
        let Some(game) = &mut cx.game else { return };
        let World { actors, eng, .. } = game.world();
        if let Some(player) = actors.players.get(&cx.ent) {
            body::print_if_watched(eng, &player.netname, &text);
        }
    }

    /// `print` with the name of a player in place of the `%s`.
    fn print_about(cx, text: *const c_char, player: i32) {
        // SAFETY: it comes from a script.
        let Some(text) = (unsafe { passed_text(text) }) else { return };
        let (Some(game), Some(player)) = (&mut cx.game, entity(player)) else { return };
        let World { actors, eng, .. } = game.world();
        let players = (actors.players.get(&cx.ent), actors.players.get(&player));
        if let (Some(me), Some(player)) = players {
            body::print_if_watched(eng, &me.netname, &text.replace("%s", &player.netname));
        }
    }

    /// RANDOM_LONG.
    fn random_long(cx, low: i32, high: i32) -> i32 {
        cx.game.as_mut().map_or(low, |game| game.world().eng.random_long(low, high))
    }

    /// RANDOM_FLOAT.
    fn random_float(cx, low: f32, high: f32) -> f64 {
        let world = cx.game.as_mut().map(Borrowed::world);
        world.map_or(low.into(), |world| world.eng.random_float(low, high))
    }

    /// IsRogue.
    fn is_rogue(cx) -> bool {
        let Some(game) = &mut cx.game else { return false };
        let World { state, eng, .. } = game.world();
        state.bots.is_rogue(eng, cx.ent)
    }

    fn stop_rogue(cx) {
        let Some(game) = &mut cx.game else { return };
        game.world().state.bots.stop_rogue(cx.ent);
    }

    /// BotCOS.
    fn bot_cos(_cx, angle: f32) -> f32 {
        cosine(angle)
    }

    /// BotSIN.
    fn bot_sin(_cx, angle: f32) -> f32 {
        sine(angle)
    }

    /// UTIL_VecToAngles, to the answer: x is the pitch and y the yaw.
    fn vec_to_angles(cx, x: f32, y: f32, z: f32) {
        cx.answer_point(vector_angles([x, y, z]));
    }

    /// UTIL_VecToYaw.
    fn vec_to_yaw(_cx, x: f32, y: f32) -> f32 {
        yaw_of([x, y, 0.0])
    }

    // What the bot sees.

    fn weapon_sight_range(cx) -> f32 {
        let gun = [cx.senses.eye_x, cx.senses.eye_y, cx.senses.eye_z];
        cx.trace_shot().map_or(0.0, |shot| path::distance(gun, shot.end_pos) as f32)
    }

    /// Notes the hiding spots on the way that the bot sees.
    fn check_encounter_spots(cx) {
        let Some(game) = &mut cx.game else { return };
        path::check_encounter_spots(&mut game.world(), (cx.ent, &cx.senses), &cx.body);
    }

    /// Picks a hiding spot to glance at.
    fn pick_encounter_spot(cx) -> bool {
        let Some(game) = &mut cx.game else { return false };
        let spot = path::pick_encounter_spot(&mut game.world(), (cx.ent, &cx.senses), &cx.body);
        cx.answer_some(spot)
    }

    /// Finds the places from where somebody can come.
    fn find_approach_points(cx) {
        let area = cx.last_area();
        let Some(game) = &mut cx.game else { return };
        let eye = [cx.senses.x, cx.senses.y, cx.senses.z];
        path::find_approach_points(&mut game.world(), cx.ent, eye, area);
    }

    /// ClearApproachPoints.
    fn clear_approach_points(cx) {
        let Some(game) = &mut cx.game else { return };
        path::clear_approach_points(&mut game.world(), cx.ent);
    }

    fn approach_count(cx) -> i32 {
        let Some(game) = &mut cx.game else { return 0 };
        path::approach_points(&mut game.world(), cx.ent).len() as i32
    }

    fn approach_point(cx, i: i32) {
        let Some(game) = &mut cx.game else { return };
        let point = path::approach_points(&mut game.world(), cx.ent).get(i as usize).copied();
        cx.answer_some(point);
    }

    /// The origin of an entity. False, with the answer unchanged, when there is none.
    fn position_of(cx, ent: i32) -> bool {
        let origin = cx.ask(|_, world| world.eng.ent(entity(ent)?).map(|v| v.origin));
        cx.answer_some(origin)
    }

    /// The velocity of an entity. False, with the answer unchanged, when there is none.
    fn velocity_of(cx, ent: i32) -> bool {
        let velocity = cx.ask(|_, world| world.eng.ent(entity(ent)?).map(|v| v.velocity));
        cx.answer_some(velocity)
    }

    /// Whether a point is in sight: IsVisible, with CHECK_FOV or all around the bot.
    fn is_visible(cx, x: f32, y: f32, z: f32, check_fov: bool) -> bool {
        let Some(game) = &mut cx.game else { return false };
        let world = game.world();
        let smokes = &world.state.bots.smokes;
        path::is_visible(world.eng, smokes, (cx.ent, &cx.senses), [x, y, z], check_fov)
    }

    // The other players.

    fn is_player_alive(cx, ent: i32) -> bool {
        let Some(world) = cx.game.as_mut().map(Borrowed::world) else { return false };
        let Some(ent) = entity(ent).filter(|ent| world.actors.players.contains_key(ent)) else {
            return false;
        };
        crate::questions::asked_alive(world.actors.hooks, world.eng, ent)
    }

    /// UpdateReactionQueue and GetRecognizedEnemy: the enemy that the bot is conscious of, or 0.
    fn look_for_enemies(cx) -> i32 {
        let Some(game) = &mut cx.game else { return 0 };
        let threat = sight::look(&mut game.world(), (cx.ent, &cx.senses), &mut cx.body);
        threat.map_or(0, i32::from)
    }

    /// IsPlayerFacingMe.
    fn is_facing_me(cx, other: i32) -> bool {
        let (Some(game), Some(other)) = (&mut cx.game, entity(other)) else { return false };
        sight::is_facing_me(game.world().eng, &cx.senses, other)
    }

    /// Whether the bot sees any part of a player: IsVisible with CHECK_FOV.
    fn is_player_visible(cx, other: i32) -> bool {
        let (Some(game), Some(other)) = (&mut cx.game, entity(other)) else { return false };
        let world = game.world();
        let smokes = &world.state.bots.smokes;
        path::is_player_visible(world.eng, smokes, (cx.ent, &cx.senses), other)
    }

    /// Whether the bot would still see a player from its origin when it crouched.
    fn sees_when_crouched(cx, other: i32) -> bool {
        let (Some(game), Some(other)) = (&mut cx.game, entity(other)) else { return false };
        let world = game.world();
        let (hooks, eng) = (world.actors.hooks, world.eng);
        let Some(eyes) = eng.ent(other).map(|v| [0, 1, 2].map(|i| v.origin[i] + v.view_ofs[i]))
        else {
            return false;
        };
        let eyes = crate::questions::eye_position(hooks, eng, other, eyes);
        let lower = if cx.body.crouching { 0.0 } else { 20.0 };
        let from = [cx.senses.x, cx.senses.y, cx.senses.z - lower];
        let flags = IGNORE_MONSTERS | IGNORE_GLASS;
        eng.trace_line(from, eyes, flags, Some(cx.ent)).fraction == 1.0
    }

    fn is_friend_in_line_of_fire(cx) -> bool {
        // BotRelationship: nobody is a teammate in free for all
        if cx.ask(|_, world| world.eng.cvar_get_float(CvarRef::Name("mp_freeforall")) != 0.0) {
            return false;
        }
        let Some(shot) = cx.trace_shot() else { return false };
        let team = cx.senses.team;
        let Some(world) = cx.game.as_mut().map(Borrowed::world) else { return false };
        let player = crate::questions::asked_player(world.actors.hooks, world.eng, shot.hit);
        let victim = world.actors.players.get(&shot.hit).filter(|_| player);
        let Some(its) = victim.map(team_number) else { return false };
        crate::questions::asked_alive(world.actors.hooks, world.eng, shot.hit) && its == team
    }

    // The beams of `bot_traceview`.

    /// Where the next shot goes, in the color of the team.
    fn draw_line_of_fire(cx) {
        let Some((gun, forward)) = cx.aim() else { return };
        let color = if cx.senses.team == TERRORISTS { [255, 0, 0] } else { [0, 50, 255] };
        let Some(game) = &mut cx.game else { return };
        let World { state, eng, .. } = game.world();
        let ends = [gun, along(gun, forward, 2000.0)];
        util::draw_beam_points(eng, state.hostage_beam_sprite, ends, 1, color);
    }

    fn draw_approach_points(cx) {
        let Some(game) = &mut cx.game else { return };
        path::draw_approach_points(&mut game.world(), cx.ent);
    }

    fn draw_encounter(cx) {
        let Some(game) = &mut cx.game else { return };
        path::draw_encounter(&mut game.world(), &cx.body);
    }

    /// The path with the node `index` that the bot goes to, and the goal that the feelers
    /// adjusted.
    fn draw_path(cx, index: i32, x: f32, y: f32, z: f32) {
        let (Some(game), Ok(index)) = (&mut cx.game, usize::try_from(index)) else { return };
        path::draw_path(&mut game.world(), (cx.ent, &cx.senses), &cx.body, index, [x, y, z]);
    }

    /// AllowFriendlyFireDamage.
    fn allows_friendly_fire(cx) -> bool {
        cx.ask(|_, world| world.eng.cvar_get_float(CvarRef::Name("mp_friendlyfire")) != 0.0)
    }

    /// IsPlayerLookingAtMe.
    fn is_looking_at_me(cx, other: i32) -> bool {
        let (Some(game), Some(other)) = (&mut cx.game, entity(other)) else { return false };
        let world = game.world();
        let smokes = &world.state.bots.smokes;
        sight::is_looking_at_me(world.actors.hooks, world.eng, smokes, (cx.ent, &cx.senses), other)
    }

    /// The parts of a player that the bot sees all around it, as bits of VisiblePartType.
    fn visible_parts(cx, other: i32) -> i32 {
        let (Some(game), Some(other)) = (&mut cx.game, entity(other)) else { return 0 };
        let world = game.world();
        let smokes = &world.state.bots.smokes;
        let me = (cx.ent, &cx.senses);
        path::visible_parts(world.eng, smokes, me, other, false).0.into()
    }

    /// The bot knows of an enemy: AdjustSafeTime, and SetLastSeenEnemyTimestamp of the manager.
    fn note_threat(cx) {
        let Some(game) = &mut cx.game else { return };
        let world = game.world();
        world.state.bots.last_seen_enemy_timestamp = cx.senses.time;
        let player = world.actors.players.get_mut(&cx.ent);
        if let Some(bot) = player.and_then(|player| player.bot.as_mut()) {
            bot.adjust_safe_time(cx.senses.round_time);
            cx.senses.safe_time = bot.safe_time;
        }
    }

    // The noises of enemies.

    fn forget_noise(cx) {
        cx.senses.noise_timestamp = 0.0;
        cx.change_noise(|noise| noise.timestamp = 0.0);
    }

    /// Sets m_noiseCheckTimestamp and m_isNoiseTravelRangeChecked.
    fn note_noise_check(cx, time: f32, is_range_checked: bool) {
        cx.senses.noise_check_timestamp = time;
        cx.senses.is_noise_checked = is_range_checked;
        cx.change_noise(|noise| {
            noise.check_timestamp = time;
            noise.is_range_checked = is_range_checked;
        });
    }

    /// Whether the bot could see where it thinks that the noise came from. No smoke counts here.
    fn can_see_noise(cx) -> bool {
        let Some(game) = &mut cx.game else { return false };
        let me = &cx.senses;
        let spot = [me.noise_x, me.noise_y, me.noise_z + HALF_HUMAN_HEIGHT];
        let flags = IGNORE_MONSTERS | IGNORE_GLASS;
        let eyes = [me.eye_x, me.eye_y, me.eye_z];
        game.world().eng.trace_line(eyes, spot, flags, Some(cx.ent)).fraction == 1.0
    }

    /// Where to look for a noise that the bot can not see: a place on the way to the approach
    /// point that is nearest to the noise.
    fn bend_to_noise(cx) -> bool {
        let Some(game) = &mut cx.game else { return false };
        let me = &cx.senses;
        let (origin, noise) = ([me.x, me.y, me.z], [me.noise_x, me.noise_y, me.noise_z]);
        let spot = path::bend_to_approach_point(&mut game.world(), cx.ent, origin, noise);
        cx.answer_some(spot)
    }

    // The radio.

    /// Sets m_lastRadioCommand to EVENT_INVALID.
    fn forget_order(cx) {
        cx.senses.order = 0;
        let Some(game) = &mut cx.game else { return };
        if let Some(listener) = game.world().state.bots.listeners.get_mut(&cx.ent) {
            listener.order = None;
        }
    }

    /// `event` is a RADIO_ number of the scripts.
    fn send_radio_message(cx, event: i32) {
        cx.change(|world, ent| radio::send_radio_message(world, ent, event));
    }

    /// GetRadioMessageInterval of a message of the bot's own team.
    fn radio_message_interval(cx, event: i32) -> f32 {
        let ent = cx.ent;
        cx.ask(|bots, world| {
            let team = world.actors.players.get(&ent).and_then(|player| player.team);
            let now = world.eng.time();
            team.map_or(0.0, |team| bots.radio_message_interval(now, event as usize, team))
        })
    }

    // What the bots say to each other.

    /// The number of a phrase, or 0.
    fn find_phrase(cx, name: *const c_char) -> i32 {
        // SAFETY: it comes from a script.
        let Some(name) = (unsafe { passed_text(name) }) else { return 0 };
        cx.ask(|bots, _| bots.phrases.phrase(&name.raw()) as i32)
    }

    fn is_phrase_important(cx, phrase: i32) -> bool {
        cx.ask(|bots, _| bots.phrases.is_important(phrase as Place))
    }

    /// Whether BotChatter.db has a phrase for this place: GetPlace of the phrases.
    fn is_place_phrase(cx, place: i32) -> bool {
        place != 0 && cx.ask(|bots, _| bots.phrases.place_name(place as Place).is_some())
    }

    /// SetCountCriteria.
    fn set_phrase_count(cx, phrase: i32, count: i32) {
        let Some(game) = &mut cx.game else { return };
        game.world().state.bots.phrases.set_count(phrase as Place, count);
    }

    /// GetVerbosity: a CHATTER_ number of the scripts.
    fn verbosity(cx) -> i32 {
        cx.ask(|bots, world| Verbosity::of(bots, world.eng) as i32)
    }

    /// Says a phrase, and returns how long that takes.
    /// `answer.count` is 1 if anybody heard it.
    fn speak(cx, phrase: i32, place: i32) -> f32 {
        let mut said = (0.0, false);
        cx.change(|world, ent| {
            said = voice::speak(world, ent, phrase as Place, place as Place);
        });
        cx.answer.count = said.1.into();
        said.0
    }

    /// The bot dies in the middle of a sentence.
    fn cry(cx) -> bool {
        let Some(game) = &mut cx.game else { return false };
        voice::cry(&mut game.world(), cx.ent)
    }

    fn update_voice_feedback(cx) {
        let Some(game) = &mut cx.game else { return };
        voice::update_voice_feedback(&mut game.world(), cx.ent);
    }

    /// Copies the next line that waits for its statement to `bots.unsaid`.
    fn next_unsaid(cx) -> bool {
        let Some(game) = &mut cx.game else { return false };
        let next = game.world().state.bots.unsaid.pop_front();
        if let Some(next) = next {
            cx.unsaid = next;
        }
        next.is_some()
    }

    /// Whether the bot with the number `id` is still in `slot`, and on the bot's side.
    fn is_fellow_bot(cx, slot: i32, id: i32) -> bool {
        let ent = cx.ent;
        cx.ask(|_, world| {
            let (Some(slot), players) = (entity(slot), &*world.actors.players) else { return false };
            let (Some(me), Some(player)) = (players.get(&ent), players.get(&slot)) else {
                return false;
            };
            // BotRelationship: in a free-for-all the bot is not even its own friend.
            let is_friend = player.team == me.team && !is_free_for_all(world.eng);
            player.bot.as_ref().is_some_and(|bot| bot.id as i32 == id)
                && is_friend
                && !is_dormant(world.eng, slot)
                && !player.netname.is_empty()
        })
    }

    /// From here on all functions and `bots.me` are those of the bot in `slot`, for what a
    /// teammate tells it. False when there is no bot.
    fn act_as(cx, slot: i32) -> bool {
        cx.keep_body();
        let Some(slot) = entity(slot).filter(|&slot| cx.load_body(slot)) else { return false };
        cx.ent = slot;
        cx.sense();
        true
    }

    /// GetPlace of the mesh.
    fn place_at(cx, x: f32, y: f32, z: f32) -> i32 {
        let Some(game) = &mut cx.game else { return 0 };
        let World { state, eng, .. } = game.world();
        state.bots.place_at(eng, [x, y, z]) as i32
    }

    fn place_of_area(cx, id: i32) -> i32 {
        let Some(area) = cx.area(id) else { return 0 };
        cx.ask(|bots, _| bots.map.nav[area].place as i32)
    }

    fn random_spot_at_place(cx, place: i32) -> bool {
        let Some(game) = &mut cx.game else { return false };
        let spot = voice::random_spot_at_place(&mut game.world(), place as Place);
        cx.answer_some(spot)
    }

    /// CBasePlayer::IsAutoFollowAllowed.
    fn is_auto_follow_allowed(cx, player: i32) -> bool {
        cx.ask(|_, world| {
            let player = entity(player).and_then(|ent| world.actors.players.get(&ent));
            player.is_some_and(|player| world.eng.time() > player.allow_auto_follow_time)
        })
    }

    /// CBasePlayer::AllowAutoFollow with 0, and InhibitAutoFollow with a time.
    fn allow_auto_follow_from(cx, player: i32, time: f32) {
        let Some(game) = &mut cx.game else { return };
        let world = game.world();
        let player = entity(player).and_then(|ent| world.actors.players.get_mut(&ent));
        if let Some(player) = player {
            player.allow_auto_follow_time = time;
        }
    }

    /// Notes that the bomb is not at the site closest to the player. Returns false if there is none.
    fn clear_site_near(cx, player: i32) -> bool {
        let site = cx.ask(|bots, world| {
            let pos = world.eng.ent(entity(player)?)?.origin;
            bots.map.closest_zone(pos).map(|zone| zone.index.into())
        });
        if let Some(site) = site {
            cx.learn(|knows| knows.clear_site(site));
        }
        site.is_some()
    }

    /// GetBotFollowCount.
    fn follow_count(cx, leader: i32) -> i32 {
        let Some(mut world) = cx.game.as_mut().map(Borrowed::world) else { return 0 };
        entity(leader).map_or(0, |leader| tasks::follow_count(&mut world, leader))
    }

    /// Whether the bot does the scenario: `bot_defer_to_human` is off, or no living human plays in
    /// its team.
    fn is_doing_scenario(cx) -> bool {
        let team = cx.senses.team;
        cx.ask(|_, world| {
            // if we are deferring to humans, and there is a live human on our team, don't do the
            // scenario
            if world.state.bots.cvar(world.eng, |c| c.defer_to_human) <= 0.0 {
                return true;
            }
            let mut players = util::in_game(world.eng, world.actors.players);
            !players.any(|(ent, player)| {
                player.bot.is_none() && team_number(player) == team && util::is_alive(world.eng, ent)
            })
        })
    }

    /// HasRoundInfinite(SCENARIO_BLOCK_BOMB): the round does not end when the bomb blows.
    fn does_round_outlast_bomb(cx) -> bool {
        use crate::multiplay::team::scenario::BOMB;
        cx.ask(|_, world| world.actors.rules.has_round_infinite(world.eng, BOMB))
    }

    /// Whether another player is at a spot, and the bot sees it there.
    fn is_spot_taken(cx, x: f32, y: f32, z: f32) -> bool {
        const CLOSE_RANGE: f32 = 75.0;
        let Some(game) = &mut cx.game else { return false };
        let world = game.world();
        match tasks::closest_living_player(&world, [x, y, z]) {
            Some((other, range)) if other != cx.ent && range < CLOSE_RANGE => {
                let smokes = &world.state.bots.smokes;
                path::is_player_visible(world.eng, smokes, (cx.ent, &cx.senses), other)
            }
            _ => false,
        }
    }

    /// An area near the leader to walk to, or 0.
    fn follow_area(cx, leader: i32, range: f32, any: bool) -> i32 {
        let Some(game) = &mut cx.game else { return 0 };
        let world = &mut game.world();
        number(entity(leader).and_then(|it| tasks::follow_area(world, &cx.senses, it, range, any)))
    }

    // The bomb and the hostages, as the bot knows them (CSGameState).

    /// GetBombPosition.
    fn bomb_position(cx) -> bool {
        let ent = cx.ent;
        let pos = cx.ask(|bots, _| bots.knowledge(ent)?.bomb_position());
        cx.answer_some(pos)
    }

    /// The bot sees the loose bomb: UpdateLooseBomb.
    fn notice_loose_bomb(cx, x: f32, y: f32, z: f32) {
        cx.learn(|knows| knows.update_loose_bomb([x, y, z]));
    }

    /// The part of SpottedBomber that is not chatter.
    fn notice_bomber(cx, x: f32, y: f32, z: f32) -> bool {
        cx.learn(|knows| knows.spot_bomber([x, y, z]))
    }

    /// The part of TheyPickedUpTheBomb that is not chatter.
    fn picked_up_the_bomb(cx) -> bool {
        let me = [cx.senses.x, cx.senses.y, cx.senses.z];
        cx.learn(|knows| knows.miss_the_bomb(me))
    }

    /// UpdateBomber: a teammate said where the bomber is.
    fn update_bomber(cx, x: f32, y: f32, z: f32) {
        cx.learn(|knows| knows.update_bomber([x, y, z]));
    }

    fn mark_site_as_planted(cx, zone: i32) {
        cx.learn(|knows| knows.mark_site_as_planted(zone));
    }

    fn next_site_to_search(cx) -> i32 {
        cx.learn(|knows| knows.next_site_to_search().into())
    }

    fn is_site_clear(cx, zone: i32) -> bool {
        let ent = cx.ent;
        cx.ask(|bots, _| bots.knowledge(ent).is_some_and(|it| it.is_site_clear(zone)))
    }

    fn clear_site(cx, zone: i32) {
        cx.learn(|knows| knows.clear_site(zone));
    }

    /// CSGameState::Reset.
    fn forget_round(cx) {
        cx.change(|world, ent| {
            let GameState { bots, hostages, .. } = &mut *world.state;
            if let Some(knows) = bots.knowledge.get_mut(&ent) {
                knows.reset(world.actors.hooks, world.eng, &bots.map, hostages);
            }
        });
    }

    /// ValidateHostagePositions: 1 when a hostage is gone and 2 when all are.
    fn validate_hostages(cx) -> i32 {
        let Some(game) = &mut cx.game else { return 0 };
        match gamestate::validate_hostages(&mut game.world(), (cx.ent, &cx.senses)) {
            HostageNews::None => 0,
            HostageNews::Gone => 1,
            HostageNews::AllGone => 2,
        }
    }

    /// HostageWasTaken.
    fn notice_taken_hostage(cx) {
        cx.learn(|knows| knows.were_some_taken = true);
    }

    fn were_hostages_taken(cx) -> bool {
        cx.learn(|knows| knows.were_some_taken)
    }

    fn are_hostages_being_rescued(cx) -> bool {
        let (ent, team) = (cx.ent, cx.senses.team);
        let Some(world) = cx.game.as_mut().map(Borrowed::world) else { return false };
        let GameState { bots, hostages, .. } = &mut *world.state;
        let knows = bots.knowledge(ent);
        knows.is_some_and(|knows| {
            knows.are_all_being_rescued(world.actors.hooks, &mut *world.eng, hostages, team)
        })
    }

    fn are_hostages_gone(cx) -> bool {
        let (ent, team) = (cx.ent, cx.senses.team);
        let Some(world) = cx.game.as_mut().map(Borrowed::world) else { return false };
        let knows = world.state.bots.knowledge(ent);
        knows.is_some_and(|knows| knows.are_all_gone(world.actors.hooks, world.eng, team))
    }

    /// GetNearestFreeHostage from the area the bot was in last, or 0.
    fn nearest_free_hostage(cx) -> i32 {
        let Some(start) = cx.last_area() else { return 0 };
        let Some(game) = &mut cx.game else { return 0 };
        let found = gamestate::nearest_free_hostage(&mut game.world(), (cx.ent, &cx.senses), start);
        found.map_or(0, i32::from)
    }

    /// GetRandomFreeHostagePosition.
    fn random_free_hostage(cx) -> bool {
        let Some(game) = &mut cx.game else { return false };
        let pos = gamestate::random_free_hostage(&mut game.world(), (cx.ent, &cx.senses));
        cx.answer_some(pos)
    }

    /// GetNearestVisibleFreeHostage, as its origin.
    fn nearest_visible_hostage(cx) -> bool {
        let Some(game) = &mut cx.game else { return false };
        let found = gamestate::nearest_visible_hostage(&mut game.world(), (cx.ent, &cx.senses));
        cx.answer_some(found.map(|(_, origin)| origin))
    }

    /// Whether a hostage lives and follows nobody.
    fn is_hostage_free(cx, ent: i32) -> bool {
        let Some(world) = cx.game.as_mut().map(Borrowed::world) else { return false };
        let hostages = &world.state.hostages;
        let Some(ent) = entity(ent).filter(|ent| hostages.contains_key(ent)) else { return false };
        gamestate::asked_alive(world.actors.hooks, world.eng, ent)
            && gamestate::leader_of(hostages, ent).is_none()
    }

    /// How many living hostages follow the bot.
    fn count_hostages(cx) -> i32 {
        let ent = cx.ent;
        let Some(mut world) = cx.game.as_mut().map(Borrowed::world) else { return 0 };
        tasks::escort_count(&mut world, ent)
    }

    /// GetRangeToFarthestEscortedHostage.
    fn farthest_hostage(cx) -> f32 {
        let Some(game) = &mut cx.game else { return -1.0 };
        tasks::farthest_escorted(&mut game.world(), (cx.ent, &cx.senses))
    }

    // The weapons and the shop.

    fn equip_best_weapon(cx, must: bool) {
        cx.change(|world, ent| {
            let World { state, actors, eng } = world;
            body::equip_best_weapon(state, actors.players, actors.rules, *eng, ent, must, actors.hooks);
        });
    }

    fn equip_pistol(cx) {
        cx.change(|world, ent| {
            let World { state, actors, eng } = world;
            body::equip_pistol(state, actors.players, actors.rules, *eng, ent, actors.hooks);
        });
    }

    fn equip_knife(cx) {
        cx.change(|world, ent| {
            let World { state, actors, eng } = world;
            body::equip_knife(state, actors.players, actors.rules, *eng, ent, actors.hooks);
        });
    }

    /// SelectItem("weapon_c4").
    fn select_c4(cx) {
        cx.change(|world, ent| {
            let World { state, actors, eng } = world;
            select::select_item(state, actors.players, actors.rules, *eng, ent, "weapon_c4", actors.hooks);
        });
    }

    /// The end of CCSBot::EquipGrenade
    fn equip_grenade(cx, no_smoke: bool) -> bool {
        let mut did = false;
        cx.change(|world, ent| {
            let World { state, actors, eng } = world;
            did = body::equip_grenade(state, actors.players, actors.rules, *eng, ent, no_smoke, actors.hooks);
        });
        did
    }

    /// The SecondaryAttack of the weapon in the bot's hands.
    fn weapon_secondary_attack(cx) {
        cx.change(|world, ent| {
            let World { state, actors, eng } = world;
            if let Some(item) = actors.players.get(&ent).and_then(|p| p.active) {
                secondary_attack(state, actors, *eng, ent, item);
            }
        });
    }

    /// The first weapon in a slot, or 0.
    fn weapon_in_slot(cx, slot: i32) -> i32 {
        let ent = cx.ent;
        cx.ask(|_, world| {
            let player = world.actors.players.get(&ent)?;
            let item = (*player.items.get(slot as usize)?)?;
            Some(world.state.weapons.get(item)?.id as i32)
        })
        .unwrap_or(0)
    }

    /// Whether the bot may have a gun of a WeaponClass.
    fn allows(cx, class: i32) -> bool {
        cx.ask(|bots, world| {
            let class = WeaponClass::from_number(class);
            class.is_some_and(|class| bots.allows_class(world.eng, class))
        })
    }

    fn allows_shield(cx) -> bool {
        cx.ask(|bots, world| bots.cvar(world.eng, |c| c.allow_shield) != 0.0)
    }

    fn allows_only_pistols(cx) -> bool {
        cx.ask(|bots, world| bots.allows_only_pistols(world.eng))
    }

    fn preference_count(cx) -> i32 {
        cx.profile(|profile| profile.weapon_preference.len() as i32)
    }

    fn preference(cx, i: i32) -> i32 {
        cx.profile(|profile| profile.weapon_preference.get(i as usize).copied().unwrap_or(0))
    }

    fn has_pistol_preference(cx) -> bool {
        cx.profile(BotProfile::has_pistol_preference)
    }

    /// GetDifficultyLevel: BotDifficultyType.
    fn difficulty(cx) -> i32 {
        cx.ask(|bots, world| {
            let cvars = bots.cvars.as_ref();
            cvars.map_or(0, |cvars| cvars.difficulty_level(world.eng) as i32)
        })
    }

    /// `ClientCommand(alias)` of a buy command.
    fn buy(cx, alias: *const c_char) {
        // SAFETY: it comes from a script.
        let Some(alias) = (unsafe { passed_text(alias) }) else { return };
        cx.change(|world, ent| {
            let World { state, actors, eng } = world;
            let join = JoinCtx {
                spawns: &[],
                name: "",
                hooks: actors.hooks,
                skip_menu: false,
            };
            let Actors { players, rules, ids, .. } = actors;
            buy::commands::command(state, players, rules, ids, *eng, &join, ent, &alias, actors.hooks);
        });
    }

    fn is_team_all_bots(cx) -> bool {
        let team = cx.senses.team;
        cx.ask(|_, world| {
            let players = util::in_game(world.eng, world.actors.players);
            let mut team = players.filter(|(_, player)| team_number(player) == team).peekable();
            team.peek().is_some() && team.all(|(_, player)| player.bot.is_some())
        })
    }

    /// The warning of BuyState::OnUpdate, for a developer.
    fn spawned_outside_buy_zone(cx) {
        let Some(game) = &mut cx.game else { return };
        let World { actors, eng, .. } = game.world();
        let ct = actors
            .players
            .get(&cx.ent)
            .is_some_and(|p| p.team == Some(Team::CounterTerrorist));
        let team = if ct { "CT" } else { "Terrorist" };
        let [x, y, z] = [cx.senses.x, cx.senses.y, cx.senses.z].map(|c| c as i32);
        dev_print(
            eng,
            format_args!("{team} bot spawned outside of a buy zone ({x}, {y}, {z})\n"),
        );
    }

    // What the bot ran into.

    /// GetPlayerPriority of a player, or -1 for anything else.
    fn priority(cx, ent: i32) -> i32 {
        let (Some(ent), Some(world)) = (entity(ent), cx.game.as_mut().map(Borrowed::world)) else {
            return -1;
        };
        if !crate::questions::asked_player(world.actors.hooks, world.eng, ent) {
            return -1;
        }
        let Some(player) = world.actors.players.get(&ent) else {
            return -1;
        };
        if !crate::questions::asked_bot(world.actors.hooks, world.eng, ent, player) {
            return 0;
        }
        world.state.bots.player_priority(world.eng, player) as i32
    }

    /// IsBot of the player `ent`, as a death asks it of the killer.
    fn is_player_bot(cx, ent: i32) -> bool {
        let (Some(ent), Some(world)) = (entity(ent), cx.game.as_mut().map(Borrowed::world)) else {
            return false;
        };
        let Some(player) = world.actors.players.get(&ent) else {
            return false;
        };
        crate::questions::asked_bot(world.actors.hooks, world.eng, ent, player)
    }

    /// The part of CCSBot::BotTouch, for something to break: whether it breaks and is in the way to
    /// a goal, with its center.
    fn is_breakable_in_the_way(cx, ent: i32, x: f32, y: f32, z: f32, has_path: bool) -> bool {
        let start = [cx.senses.x, cx.senses.y, cx.senses.z];
        let center = cx.ask(|_, world| {
            let ent = entity(ent)?;
            let v = world.eng.ent(ent)?;
            if v.takedamage != crate::consts::DAMAGE_YES || v.classname != "func_breakable" {
                return None;
            }
            if !world.state.breakables.get(&ent)?.is_breakable() {
                return None;
            }
            let is_in_the_way =
                !has_path || path::is_intersecting_box(start, [x, y, z], v.absmin, v.absmax);
            let middle = |i: usize| ((f64::from(v.absmax[i]) + f64::from(v.absmin[i])) / 2.0) as f32;
            is_in_the_way.then(|| [middle(0), middle(1), middle(2)])
        });
        cx.answer_some(center)
    }

    // The mesh.

    /// GetID: the number of an area in the `.nav` file, or 0.
    fn area_id(cx, id: i32) -> i32 {
        let area = cx.area(id);
        cx.ask(|bots, _| area.map_or(0, |area| bots.map.nav[area].id as i32))
    }

    fn area_contains(cx, id: i32) -> bool {
        let pos = [cx.senses.x, cx.senses.y, cx.senses.z];
        let area = cx.area(id);
        cx.ask(|bots, _| area.is_some_and(|area| bots.map.nav.contains(area, pos)))
    }

    /// GetNavArea at a point, or 0.
    fn area_at(cx, x: f32, y: f32, z: f32) -> i32 {
        cx.ask(|bots, _| number(bots.map.nav.area_at([x, y, z], BENEATH_LIMIT)))
    }

    /// GetNearestNavArea to the bot, or 0.
    fn nearest_area(cx) -> i32 {
        let pos = [cx.senses.x, cx.senses.y, cx.senses.z];
        let Some(game) = &mut cx.game else { return 0 };
        let World { state, eng, .. } = game.world();
        let phrases = &state.bots.phrases;
        number(state.bots.map.nav.nearest_area(pos, false, &mut Level::of(eng, phrases)))
    }

    fn area_count(cx) -> i32 {
        cx.ask(|bots, _| bots.map.nav.area_count() as i32)
    }

    /// The area at a place of TheNavAreaList, or 0.
    fn area_by_index(cx, i: i32) -> i32 {
        cx.ask(|bots, _| number(bots.map.nav.areas().nth(i as usize).map(|(id, _)| id)))
    }

    fn area_attributes(cx, id: i32) -> i32 {
        let area = cx.area(id);
        cx.ask(|bots, _| area.map_or(0, |area| bots.map.nav[area].attributes.into()))
    }

    /// SetClearedTimestamp: the team of the bot has somebody in the area now.
    fn clear_area(cx, id: i32) {
        let (now, team) = (cx.senses.time, usize::from(cx.senses.team == 2));
        let Some(area) = cx.area(id) else { return };
        let Some(game) = &mut cx.game else { return };
        let cleared = &mut game.world().state.bots.map.cleared;
        let index = area.number() as usize;
        if cleared.len() <= index {
            cleared.resize(index + 1, [0.0; 2]);
        }
        cleared[index][team] = now;
    }

    /// GetClosestPointOnArea to a point.
    fn closest_point(cx, id: i32, x: f32, y: f32, z: f32) {
        let area = cx.area(id);
        let point = cx.ask(|bots, _| Some(bots.map.nav[area?].closest_point([x, y, z])));
        cx.answer_some(point);
    }

    fn ground_at(cx, x: f32, y: f32, z: f32) -> bool {
        let area = cx.last_area();
        let Some(game) = &mut cx.game else { return false };
        let ground = path::ground_at(&mut game.world(), area, [x, y, z]);
        let Some((height, normal)) = ground else { return false };
        (cx.answer.z, cx.answer.normal_z) = (height, normal[2]);
        true
    }

    /// GetSimpleGroundHeight.
    fn simple_ground_at(cx, x: f32, y: f32, z: f32) -> bool {
        let Some(game) = &mut cx.game else { return false };
        let World { state, eng, .. } = game.world();
        let mut level = Level::of(eng, &state.bots.phrases);
        let Some((height, _)) = simple_ground_height(&mut level, [x, y, z]) else { return false };
        cx.answer.z = height;
        true
    }

    /// GetSpotEncounter of an area for a way through it, to `Body`.
    fn set_encounter(cx, from: i32, through: i32, to: i32) {
        let (from, through, to) = (cx.area(from), cx.area(through), cx.area(to));
        let index = cx.ask(|bots, _| {
            let area = &bots.map.nav[through?];
            let found = area.spot_encounter(from?, to?)?;
            area.encounters.iter().position(|e| std::ptr::eq(e, found))
        });
        cx.body.encounter_area = index.map_or(0, |_| number(through));
        cx.body.encounter_index = index.map_or(0, |index| index as i32);
    }

    /// GetNearestNavArea to a point, or 0.
    fn nearest_area_to(cx, x: f32, y: f32, z: f32) -> i32 {
        let Some(game) = &mut cx.game else { return 0 };
        let World { state, eng, .. } = game.world();
        let level = &mut Level::of(eng, &state.bots.phrases);
        number(state.bots.map.nav.nearest_area([x, y, z], false, level))
    }

    /// GetCenter of an area.
    fn area_center(cx, id: i32) -> bool {
        let area = cx.area(id);
        let center = cx.ask(|bots, _| Some(bots.map.nav[area?].center));
        cx.answer_some(center)
    }

    /// NavAreaTravelDistance from the area the bot was in last, or -1. `way` is a RouteType, or
    /// 2 for ShortestPathCost.
    fn travel_distance(cx, goal: i32, way: i32) -> f64 {
        let (Some(start), Some(goal)) = (cx.last_area(), cx.area(goal)) else { return -1.0 };
        let way = match way {
            0 | 1 => Way::Own(Trip::new(way == 0, &cx.body)),
            _ => Way::Shortest,
        };
        let Some(game) = &mut cx.game else { return -1.0 };
        tasks::travel_distance(&mut game.world(), (cx.ent, &cx.senses), (start, goal), way)
    }

    /// One of the areas farthest away from a point, or 0.
    fn far_away_area(cx, x: f32, y: f32, z: f32) -> i32 {
        let Some(game) = &mut cx.game else { return 0 };
        number(tasks::far_away_area(&mut game.world(), [x, y, z]))
    }

    // The zones, by their index. -1 is none.

    fn zone_count(cx) -> i32 {
        cx.ask(|bots, _| bots.map.zones.len() as i32)
    }

    fn zone_center(cx, zone: i32) -> bool {
        let center = cx.zone(zone, |zone| zone.center);
        cx.answer_some(center)
    }

    /// The first area in a zone, or 0.
    fn zone_area(cx, zone: i32) -> i32 {
        number(cx.zone(zone, |zone| zone.areas.first().copied()).flatten())
    }

    /// Whether the bot is in a zone.
    fn is_in_zone(cx, zone: i32) -> bool {
        let me = [cx.senses.x, cx.senses.y, cx.senses.z];
        cx.zone(zone, |zone| zone.extent.contains(me)).unwrap_or(false)
    }

    /// GetRandomZone.
    fn random_zone(cx) -> i32 {
        let Some(game) = &mut cx.game else { return -1 };
        let World { state, eng, .. } = game.world();
        state.bots.map.random_zone(eng).map_or(-1, |zone| zone.index.into())
    }

    /// The zone with the shortest way from the area the bot was in last.
    fn closest_zone(cx, is_fastest: bool) -> i32 {
        let Some(area) = cx.last_area() else { return -1 };
        let Some(game) = &mut cx.game else { return -1 };
        let trip = Trip::new(is_fastest, &cx.body);
        let zone = path::closest_zone(&mut game.world(), (cx.ent, &cx.senses), area, trip);
        zone.map_or(-1, i32::from)
    }

    /// The zone closest to the bot as the crow flies.
    fn nearest_zone(cx) -> i32 {
        let me = [cx.senses.x, cx.senses.y, cx.senses.z];
        cx.ask(|bots, _| bots.map.closest_zone(me).map(|zone| zone.index.into())).unwrap_or(-1)
    }

    /// GetRandomPositionInZone.
    fn random_position_in_zone(cx, zone: i32) -> bool {
        let Some(game) = &mut cx.game else { return false };
        let World { state, eng, .. } = game.world();
        let map = &state.bots.map;
        let zone = map.zones.get(zone as usize);
        let pos = zone.and_then(|zone| map.random_position_in_zone(eng, zone));
        cx.answer_some(pos)
    }

    /// GetRandomAreaInZone, or 0.
    fn random_area_in_zone(cx, zone: i32) -> i32 {
        let Some(game) = &mut cx.game else { return 0 };
        let World { state, eng, .. } = game.world();
        let map = &state.bots.map;
        let zone = map.zones.get(zone as usize);
        number(zone.and_then(|zone| map.random_area_in_zone(eng, zone)))
    }

    // Where to hide.

    /// FindNearbyHidingSpot around a point and its area.
    fn nearby_hiding_spot(
        cx, x: f32, y: f32, z: f32, area: i32, range: f32, nearest: bool,
    ) -> bool {
        let Some(area) = cx.area(area) else { return false };
        let Some(game) = &mut cx.game else { return false };
        let (world, from) = (&mut game.world(), ([x, y, z], area));
        let spot = tasks::nearby_hiding_spot(world, (cx.ent, &cx.senses), from, range, nearest);
        cx.answer_some(spot)
    }

    /// FindNearbyRetreatSpot.
    fn retreat_spot(cx, range: f32) -> bool {
        let Some(start) = cx.last_area() else { return false };
        let Some(game) = &mut cx.game else { return false };
        let spot = tasks::retreat_spot(&mut game.world(), (cx.ent, &cx.senses), start, range);
        cx.answer_some(spot)
    }

    /// FindRandomHidingSpot in the place around a point, if it has a name.
    fn random_hiding_spot(cx, x: f32, y: f32, z: f32) -> bool {
        let Some(game) = &mut cx.game else { return false };
        let spot = tasks::random_hiding_spot(&mut game.world(), (cx.ent, &cx.senses), [x, y, z]);
        cx.answer_some(spot)
    }

    /// The yaw in which the bot sees furthest.
    fn open_yaw(cx) -> f32 {
        let Some(game) = &mut cx.game else { return 0.0 };
        tasks::open_yaw(&mut game.world(), (cx.ent, &cx.senses))
    }

    // The path.

    /// The search and the path of CCSBot::ComputePath. Returns a `BotPath` as a number, 0 for
    /// no way, with the length in the answer and where the bot goes first.
    fn compute_path(
        cx, goal_area: i32, has_goal: bool, x: f32, y: f32, z: f32, is_fastest: bool,
    ) -> i32 {
        let (start, goal_area) = (cx.last_area(), cx.area(goal_area));
        let goal = has_goal.then_some([x, y, z]);
        let trip = Trip::new(is_fastest, &cx.body);
        let Some(game) = &mut cx.game else { return 0 };
        let NewPath { found, length, goal } = path::compute(
            &mut game.world(),
            (cx.ent, &cx.senses),
            start,
            (goal_area, goal),
            trip,
            &mut cx.paths,
        );
        cx.answer.count = length;
        cx.answer_point(goal);
        found
    }

    /// Returns the node behind the bot, or -1, with the next one and the goal in the answer.
    fn find_path_point(cx, range: f32, index: i32, x: f32, y: f32, z: f32) -> i32 {
        // The path of a bot has at most `MAX_PATH_LENGTH` nodes.
        let (Ok(index), mut goal) = (u16::try_from(index), [x, y, z]) else { return -1 };
        let mut index = usize::from(index);
        let Some(game) = &mut cx.game else { return -1 };
        let behind = path::find_path_point(
            &mut game.world(),
            (cx.ent, &cx.senses),
            &cx.body,
            &mut index,
            range,
            &mut goal,
        );
        cx.answer.count = index as i32;
        cx.answer_point(goal);
        behind
    }

    /// FindGrenadeTossPathTarget: the spot in the answer.
    fn grenade_toss_target(cx, index: i32, length: i32) -> bool {
        let Some(game) = &mut cx.game else { return false };
        let world = game.world();
        let spot = path::grenade_toss_target(world.actors.hooks, world.eng, (cx.ent, &cx.senses), &cx.paths, index, length);
        cx.answer_some(spot)
    }

    /// FeelerReflexAdjustment of a goal.
    fn avoid_obstacles(cx, angle: f32, x: f32, y: f32, z: f32) {
        let (area, mut goal) = (cx.last_area(), [x, y, z]);
        let Some(game) = &mut cx.game else { return };
        path::avoid_obstacles(&mut game.world(), &cx.senses, &cx.body, area, angle, &mut goal);
        cx.answer_point(goal);
    }

    fn is_friend_in_the_way(cx, x: f32, y: f32, z: f32) -> bool {
        let Some(game) = &mut cx.game else { return false };
        path::is_friend_in_the_way(&mut game.world(), (cx.ent, &cx.senses), [x, y, z])
    }

    /// Copies a ladder to `bots.ladder`.
    fn read_ladder(cx, id: i32) {
        let ladder = cx.ask(|bots, _| {
            let id = LadderId::from_number(id as u32)?;
            Some(Ladder::of(bots.map.nav.ladder(id)?))
        });
        cx.ladder = ladder.unwrap_or_default();
    }

    /// A trace that goes through monsters and the ladder of `read_ladder`.
    fn trace_past_ladder(cx, x: f32, y: f32, z: f32, to_x: f32, to_y: f32, to_z: f32) -> f32 {
        let Some(game) = &mut cx.game else { return 1.0 };
        let ladder = entity(cx.ladder.entity);
        let eng = game.world().eng;
        let (from, to) = ([x, y, z], [to_x, to_y, to_z]);
        eng.trace_line(from, to, IGNORE_MONSTERS, ladder).fraction
    }
}
