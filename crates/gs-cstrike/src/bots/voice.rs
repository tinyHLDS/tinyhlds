//! How the bots speak: the sounds and messages of what `lua/bots/chatter.lua` decides to say.

use std::collections::BTreeMap;

use gs_hooks::surface::{EngineApi, MsgDest};
use gs_nav::{Place, Vec3};

use super::host::World;
use super::layout::shared;
use super::{radio, BotManager};
use crate::player::radio::{is_heard_by, radio as say_on_radio, Voice};
use crate::player::{Ids, Msg, Player};
use crate::FL_DORMANT;

/// BotChatterInterface::VerbosityType, as the scripts read it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Verbosity {
    Normal,
    Minimal,
    Radio,
    Off,
}

impl Verbosity {
    pub(super) fn of(bots: &BotManager, eng: &dyn EngineApi) -> Verbosity {
        match bots.cvar_string(eng, |c| c.chatter).bytes().next() {
            Some(b'm' | b'M') => Verbosity::Minimal,
            Some(b'r' | b'R') => Verbosity::Radio,
            Some(b'o' | b'O') => Verbosity::Off,
            _ => Verbosity::Normal,
        }
    }
}

/// What a bot wants to say about something that happened while no mind ran. The scripts make
/// the statement before the next mind does anything.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Line {
    FriendlyFire = 1,
    Blinded,
    WonRoundQuickly,
    LastManStanding,
    WonRound,
    BarelyDefused,
    FoundPlantedBomb,
    TheyPickedUpTheBomb,
}

shared! {
    /// A `Line`, who says it, and when.
    struct Unsaid {
        slot: i32,
        id: i32,
        line: i32,
        time: f32,
        /// When the bot begins to speak.
        start: f32,
        /// The bombsite that the line is about.
        zone: i32,
        /// Where the bot stood.
        x: f32,
        y: f32,
        z: f32,
    }
}

impl Unsaid {
    /// The bot `ent` wants to say `line` now.
    pub(super) fn new(
        eng: &dyn EngineApi,
        (ent, player): (u16, &Player),
        line: Line,
    ) -> Option<Unsaid> {
        let (id, [x, y, z]) = (player.bot.as_ref()?.id, eng.ent(ent)?.origin);
        Some(Unsaid {
            slot: ent.into(),
            id: id as i32,
            line: line as i32,
            time: eng.time(),
            start: eng.time(),
            zone: -1,
            x,
            y,
            z,
        })
    }

    /// The same, but it begins at `start`.
    pub(super) fn from(self, start: f32) -> Unsaid {
        Unsaid { start, ..self }
    }

    /// The same, about a bombsite.
    pub(super) fn about(self, zone: u8) -> Unsaid {
        Unsaid {
            zone: zone.into(),
            ..self
        }
    }
}

/// The bot `ent` says `phrase`, which is about `place`. Returns how long that takes: also when a
/// place is not said again because somebody named it just before. The second value is whether
/// anybody heard something.
pub(super) fn speak(world: &mut World<'_>, ent: u16, phrase: Place, place: Place) -> (f32, bool) {
    const RADIO_DURATION: f32 = 2.0;
    let World { state, actors, eng } = world;
    let uses_radio = Verbosity::of(&state.bots, *eng) == Verbosity::Radio;
    let phrases = &mut state.bots.phrases;
    let event = phrases.radio_event(phrase) as i32;
    let Some((bank, pitch)) = actors
        .players
        .get(&ent)
        .and_then(|player| player.bot.as_ref())
        .map(|bot| (bot.profile.voice_bank, bot.profile.voice_pitch))
    else {
        return (0.0, false);
    };
    if !uses_radio {
        let sound = phrases.speakable(phrase, bank, place);
        let sound = sound.map(|sound| (sound.file.clone(), sound.duration));
        let duration = sound.as_ref().map_or(0.0, |&(_, duration)| duration);
        // don't repeat the place if someone just mentioned it not too long ago
        if !phrases.may_name(eng.time(), phrase) {
            return (duration, false);
        }
        if let Some((file, _)) = sound {
            let voice = Voice {
                pitch,
                shows_icon: false,
            };
            let (hooks, players, ids) = (actors.hooks, &*actors.players, actors.ids);
            say_on_radio(hooks, state, players, ids, *eng, ent, (&file, None), voice);
            start_voice_feedback(*eng, actors.ids, actors.players, ent, duration + 1.0);
            return (duration, true);
        }
    }
    if event == 0 {
        return (0.0, false);
    }
    radio::send_radio_message(world, ent, event);
    (RADIO_DURATION, true)
}

/// The part of BotChatterInterface::OnDeath, that makes the sound: the bot died in the middle of a
/// sentence. Returns false when there is no such phrase.
pub(super) fn cry(world: &mut World<'_>, ent: u16) -> bool {
    let World { state, actors, eng } = world;
    let phrases = &mut state.bots.phrases;
    let pain = phrases.phrase(b"pain");
    let player = actors.players.get(&ent);
    let Some(bot) = player.and_then(|p| p.bot.as_ref()).filter(|_| pain != 0) else {
        return false;
    };
    let sound = phrases.speakable_as_before(pain, bot.profile.voice_bank);
    let file = sound.map_or_else(String::new, |sound| sound.file.clone());
    let voice = Voice {
        pitch: bot.profile.voice_pitch,
        shows_icon: true,
    };
    let (hooks, players, ids) = (actors.hooks, &*actors.players, actors.ids);
    say_on_radio(hooks, state, players, ids, *eng, ent, (&file, None), voice);
    true
}

/// The icon of somebody who speaks, at the clients that hear the bot.
fn start_voice_feedback(
    eng: &mut dyn EngineApi,
    ids: &Ids,
    players: &mut BTreeMap<u16, Player>,
    ent: u16,
    duration: f32,
) {
    let now = eng.time();
    if let Some(bot) = players.get_mut(&ent).and_then(|p| p.bot.as_mut()) {
        (bot.voice_start, bot.voice_end) = (now, duration + now);
    }
    for &dest in players.keys() {
        if is_heard_by(players, eng, ent, dest) {
            let body = [1, ent as u8];
            eng.message(MsgDest::One(dest), ids.get(Msg::BotVoice), &body);
        }
    }
}

/// The end of the icon, once the voice is silent.
pub(super) fn update_voice_feedback(world: &mut World<'_>, ent: u16) {
    let now = world.eng.time();
    let players = &mut *world.actors.players;
    let Some(bot) = players.get(&ent).and_then(|p| p.bot.as_ref()) else {
        return;
    };
    let is_over = bot.voice_end <= now || now < bot.voice_start;
    if bot.voice_end != 0.0 && is_over {
        end_voice_feedback(world.eng, world.actors.ids, players, ent);
    }
}

/// Each spawn for a round and each death of a bot ends its voice, whether it speaks or not.
pub(crate) fn end_voice_feedback(
    eng: &mut dyn EngineApi,
    ids: &Ids,
    players: &mut BTreeMap<u16, Player>,
    ent: u16,
) {
    if let Some(bot) = players.get_mut(&ent).and_then(|p| p.bot.as_mut()) {
        bot.voice_end = 0.0;
        send_voice_end(eng, ids, ent);
    }
}

/// The bot `ent` left the server, after all of the rules' work and in the intermission too. The
/// caller drops the player.
pub(crate) fn bot_left(eng: &mut dyn EngineApi, ids: &Ids, ent: u16) {
    send_voice_end(eng, ids, ent);
    if let Some(v) = eng.ent_mut(ent) {
        v.flags = FL_DORMANT;
    }
}

/// The message to all that the bot `ent` is silent.
fn send_voice_end(eng: &mut dyn EngineApi, ids: &Ids, ent: u16) {
    eng.message(MsgDest::All, ids.get(Msg::BotVoice), &[0, ent as u8]);
}

/// The original draws one of the areas of the place, and then only ever finds the first.
pub(super) fn random_spot_at_place(world: &mut World<'_>, place: Place) -> Option<Vec3> {
    let nav = &world.state.bots.map.nav;
    let mut areas = nav.areas().filter(|(_, area)| area.place == place);
    let first = areas.next()?.1.center;
    let last = areas.count() as i32;
    (world.eng.random_long(0, last) == 0).then_some(first)
}
