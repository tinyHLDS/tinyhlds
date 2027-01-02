//! The actions of plugins ([`gs_hooks::actions`]) on the game's own functions.
//!
//! [`begin`] runs what needs only the engine; [`run`] has the game's state and runs the
//! queued ones, through the same functions and hooks as the game's own calls.

use crate::weapons::info::{
    check_field, fields, item_of_class, write_weapon, write_weapon_as, FIELDS,
};
use gs_hooks::actions::{Action, Begin, Reply};
use gs_hooks::surface::{EngineApi, EntField, EntVars, GameDll, MsgDest};
use gs_proto::text::Text as _;

use crate::combat::multidamage;
use crate::decal::{self, Decal};
use crate::kind::UseType;
use crate::maprules::{self, TextParms};
use crate::multiplay::{cleanup, end::event, WinStatus};
use crate::player::hud::{self, text_msg_body, HUD_PRINTCENTER, HUD_PRINTTALK};
use crate::player::money::{self, RewardType};
use crate::player::usermsg::Msg;
use crate::player::{death, spawn, ArmorType, Joining, Menu, Team, FL_FAKECLIENT, FL_FROZEN};
use crate::questions;
use crate::weapons::{self, WeaponId};
use crate::{bomb, cmd_token, combat, entvars, explode, factory, fire, gib, grenade, weaponbox};
use crate::{Actors, Game, GameState};

/// The menu text one ShowMenu message carries; a longer one goes in pieces.
const MENU_CHUNK: usize = 175;
// The channel, attenuation and pitch of an ordinary sound.
const CHAN_AUTO: i32 = 0;
const ATTN_NORM: f32 = 0.8;
const PITCH_NORM: i32 = 100;

/// The id of the user message `name`, which the game registered at its start.
fn message_id(eng: &mut dyn EngineApi, name: &str) -> u8 {
    eng.reg_user_msg(name, -1)
}

/// The most bytes of a line: a user message takes 192, and the destination, "%s" and the
/// two NULs are 5 of them.
const MAX_LINE: usize = 187;

/// A TextMsg of one line, cut at a character boundary, whose format is the text alone, so
/// the client reads no percent sign or token of it.
fn line_body(dest: u8, text: &str) -> Vec<u8> {
    let text = gs_proto::text::cut_whole(text, MAX_LINE);
    text_msg_body(dest, "%s", &[text])
}

/// One chat line.
fn chat(eng: &mut dyn EngineApi, dest: MsgDest, text: &str) {
    let body = line_body(HUD_PRINTTALK, text);
    let id = message_id(eng, "TextMsg");
    eng.message(dest, id, &body);
}

fn done() -> Result<Begin, String> {
    Ok(Begin::Done(Reply::None))
}

fn queue(action: Action) -> Result<Begin, String> {
    Ok(Begin::Queue(action, Reply::None))
}

/// The events of [`Action::CallClass`] that are steps of the weapon a player holds.
const ITEM_EVENTS: [&str; 9] = [
    "primary_attack",
    "secondary_attack",
    "reload",
    "idle",
    "deploy",
    "holster",
    "retire",
    "play_empty_sound",
    "reset_empty_sound",
];

/// The events of [`Action::CallClass`] that are questions an object answers about itself.
const QUESTIONS: [&str; 8] = [
    "is_alive",
    "is_player",
    "is_bot",
    "is_net_client",
    "is_bsp_model",
    "classify",
    "center",
    "eye_position",
];

/// Asks `ent` one of [`QUESTIONS`] through its chain, with the game's own answer under the
/// listeners. The script's post handler gets the answer, so it is not returned here.
fn ask(state: &GameState, actors: &Actors, eng: &mut dyn EngineApi, ent: u16, question: &str) {
    let own_class = if actors.players.contains_key(&ent) {
        questions::CLASS_PLAYER
    } else if eng
        .ent(ent)
        .is_some_and(|v| matches!(v.classname.as_str(), "hostage_entity" | "monster_scientist"))
    {
        questions::CLASS_HUMAN_PASSIVE
    } else if crate::vehicle::is_vehicle(state, ent) {
        questions::CLASS_VEHICLE
    } else {
        0
    };
    let hooks = actors.hooks;
    let v = eng.ent(ent).map(|v| {
        let middle = [0, 1, 2].map(|i| (v.absmin[i] + v.absmax[i]) * 0.5);
        let eyes = [0, 1, 2].map(|i| v.origin[i] + v.view_ofs[i]);
        (middle, eyes)
    });
    let Some((middle, eyes)) = v else {
        return;
    };
    match question {
        "is_alive" => {
            questions::asked_alive(hooks, eng, ent);
        }
        "is_player" => {
            questions::asked_player(hooks, eng, ent);
        }
        "is_bot" => {
            let own = actors.players.get(&ent).is_some_and(|p| p.bot.is_some());
            questions::is_bot(hooks, eng, ent, own);
        }
        "is_net_client" => {
            questions::is_net_client(hooks, eng, ent);
        }
        "is_bsp_model" => {
            questions::bsp_model(hooks, eng, ent);
        }
        "classify" => {
            questions::classify(hooks, eng, ent, own_class);
        }
        "center" => {
            questions::center(hooks, eng, ent, middle);
        }
        _ => {
            questions::eye_position(hooks, eng, ent, eyes);
        }
    }
}

/// Whether `class` is something a player can be given.
fn item_class(class: &str) -> Result<(), String> {
    let kind = ["weapon_", "item_", "ammo_"];
    if kind.iter().any(|p| class.starts_with(p)) && factory::handles_class(class) {
        Ok(())
    } else {
        Err(format!("there is no item {class}"))
    }
}

/// The values that a call on the engine refuses before the engine sees them.
fn check_call(eng: &dyn EngineApi, call: &Action) -> Result<(), String> {
    let slot = |n: i32, least: i32| match u16::try_from(n) {
        Ok(s) if i32::from(s) >= least && s <= eng.max_clients() => Ok(()),
        _ => Err(format!("there is no slot {n}")),
    };
    let buffer = |name: &str| match name {
        "serverinfo" | "localinfo" | "userinfo" => Ok(()),
        _ => Err("buffer: serverinfo, localinfo or userinfo is expected".to_string()),
    };
    match call {
        Action::DropClient { slot: n, .. } | Action::UpdateUserInfo { slot: n } => slot(*n, 1),
        Action::EmitSound2 { receiver, .. } => slot(*receiver, 0),
        Action::CheckChallenge { address, .. } => {
            let ip = address.split_once(':').map_or(address.as_str(), |a| a.0);
            (ip.parse::<std::net::Ipv4Addr>().map(drop))
                .map_err(|_| format!("{address} is not an address"))
        }
        Action::AddResource {
            kind,
            name,
            flags,
            index,
            ..
        } => {
            let fits = (0..=7).contains(kind)
                && (0..=255).contains(flags)
                && (0..4096).contains(index)
                && !name.is_empty();
            (fits.then_some(())).ok_or_else(|| "add_resource: a bad field".to_string())
        }
        // The message has 10 bits for the event.
        Action::PlayReliableEvent { event, .. } if !(1..1024).contains(event) => {
            Err(format!("there is no event {event}"))
        }
        Action::SetInfoValue { buffer: b, .. }
        | Action::InfoBuffer { buffer: b, .. }
        | Action::InfoBufferSize { buffer: b } => buffer(b),
        Action::PlaybackEvent { event, .. } if !(1..1024).contains(event) => {
            Err(format!("there is no event {event}"))
        }
        _ => Ok(()),
    }
}

/// The entvars keys a script does not give an object: the engine takes them as they
/// are, as an index, a shape or a kind of the object.
const GUARDED_KEYS: [&str; 14] = [
    "classname",
    "globalname",
    "modelindex",
    "viewmodel",
    "weaponmodel",
    "flags",
    "solid",
    "movetype",
    "deadflag",
    "weapons",
    "mins",
    "maxs",
    "absmin",
    "absmax",
];

/// `set_key`: one map setting, for now and for the spawn of the object.
fn set_key(eng: &mut dyn EngineApi, ent: u16, key: &str, value: &str) -> Result<(), String> {
    if ent >= 1 && ent <= eng.max_clients() {
        return Err("a player has no map settings".to_string());
    }
    if key.is_empty() || key.raw().len() > 63 || value.raw().len() > 255 {
        return Err("a key of 1 to 63 bytes and a value of at most 255 are expected".to_string());
    }
    let is = |name: &str| key.eq_ignore_ascii_case(name);
    // The world keeps its place and shape: only its own settings and its title.
    if GUARDED_KEYS.iter().any(|k| is(k))
        || (ent == 0 && entvars::is_entvars_key(key) && !is("message"))
    {
        return Err(format!("{key} is not set this way"));
    }
    if is("model") && !value.is_empty() && eng.model_index(value) == 0 {
        return Err(format!("the model {value} is not precached"));
    }
    if !entvars::apply(eng, ent, key, value) {
        factory::key_value(eng, ent, key, value);
    } else if is("origin") {
        if let Some(origin) = eng.ent(ent).map(|v| v.origin) {
            eng.set_origin(ent, origin);
        }
    }
    if let (Some(taps), Some(serial)) = (eng.taps(), eng.serial(ent)) {
        taps.add_key(ent, serial, key, value);
    }
    Ok(())
}

/// Where the class that an object was made with is kept until its spawn. No script's key
/// has a byte of 0.
const MADE_AS: &str = "\0made as";

/// `set_class`. The names of a player and of the world are what the game knows them by.
fn set_class(eng: &mut dyn EngineApi, ent: u16, class: &str) -> Result<(), String> {
    if ent <= eng.max_clients() {
        return Err("a player and the world keep their class".to_string());
    }
    if class.is_empty() || class.len() > 63 || class.chars().any(char::is_control) {
        return Err("a class name of 1 to 63 bytes is expected".to_string());
    }
    if ["player", "worldspawn"].contains(&class) {
        return Err(format!("{class} is not given to an object"));
    }
    let v = eng.ent_mut(ent).ok_or(GONE)?;
    v.classname = class.to_string();
    Ok(())
}

/// The first step of an action ([`gs_hooks::actions::BeginFn`]). The arguments already
/// passed [`Action::check`].
pub fn begin(eng: &mut dyn EngineApi, action: Action) -> Result<Begin, String> {
    match &action {
        Action::DropClient { .. }
        | Action::UpdateUserInfo { .. }
        | Action::FilterUser { .. }
        | Action::CheckChallenge { .. }
        | Action::SetMovevars { .. }
        | Action::SetPause { .. }
        | Action::Secure { .. }
        | Action::BuildNumber { .. }
        | Action::ClientFallback { .. }
        | Action::SoundIndex { .. }
        | Action::ConsistencyFile { .. }
        | Action::AddResource { .. }
        | Action::StartSound { .. }
        | Action::EmitSound2 { .. }
        | Action::PlayReliableEvent { .. }
        | Action::StripUnprintable { .. }
        | Action::RemoveCommand { .. }
        | Action::CommandMatches { .. }
        | Action::NextCommand { .. }
        | Action::NextCvar { .. }
        | Action::SetInfoValue { .. }
        | Action::InfoBuffer { .. }
        | Action::PlaybackEvent { .. }
        | Action::InfoBufferSize { .. } => {
            check_call(eng, &action)?;
            Ok(Begin::Done(eng.engine_call(&action)?))
        }
        Action::SetData { field, bits, .. } => {
            crate::multiplay::data::check(*field, *bits)?;
            queue(action)
        }
        Action::RadiusDamage { damage, .. } | Action::AddMultiDamage { damage, .. }
            if *damage < 0.0 =>
        {
            Err("damage: 0 or more is expected".to_string())
        }
        Action::SetHealth { ent, health } => {
            if *health < 1.0 {
                return Err("a health of 1 or more is expected; use kill".to_string());
            }
            let v = eng.ent_mut(*ent).ok_or("the entity is gone")?;
            v.health = *health;
            done()
        }
        Action::ChatAll { text } => {
            chat(eng, MsgDest::All, text);
            done()
        }
        Action::GiveItem { item, .. } => {
            item_class(item)?;
            queue(action)
        }
        Action::CreateEntity { classname } => {
            if matches!(classname.as_str(), "worldspawn" | "player")
                || !factory::handles_class(classname)
            {
                return Err(format!("no {classname} can be created"));
            }
            let (used, most) = eng.entity_count();
            if used >= most {
                return Err("there is no free entity".to_string());
            }
            let ent = factory::create_named(eng, classname).ok_or("no entity was made")?;
            // Kept until its spawn, which takes it: a new name does not change how it spawns.
            if let (Some(taps), Some(serial)) = (eng.taps(), eng.serial(ent)) {
                taps.add_key(ent, serial, MADE_AS, classname);
            }
            Ok(Begin::Queue(
                Action::SpawnEntity { ent },
                Reply::Int(ent.into()),
            ))
        }
        Action::FindEntity {
            start,
            field,
            value,
        } => {
            let field = match field.as_str() {
                "classname" => EntField::ClassName,
                "targetname" => EntField::TargetName,
                "target" => EntField::Target,
                _ => return Err("field: classname, targetname or target is expected".to_string()),
            };
            let start = (*start != 0).then_some(*start);
            let found = eng.find_entity_by_string(start, field, value);
            Ok(Begin::Done(Reply::Int(found.map_or(0, i32::from))))
        }
        Action::CmdArgc { line } => {
            let line = line.raw();
            let count =
                std::iter::successors(cmd_token(&line, 0), |t| cmd_token(&line, t.1)).count();
            Ok(Begin::Done(Reply::Int(count as i32)))
        }
        Action::CmdArgv { line, index } => {
            let line = line.raw();
            let mut tokens = std::iter::successors(cmd_token(&line, 0), |t| cmd_token(&line, t.1));
            let found = usize::try_from(*index).ok().and_then(|i| tokens.nth(i));
            Ok(Begin::Done(Reply::Text(
                found.map_or_else(String::new, |t| t.0),
            )))
        }
        Action::SpawnRandomGibs { count, .. } if !(1..=64).contains(count) => {
            Err("count: 1 to 64 gibs are expected".to_string())
        }
        Action::RestartOther { classname } | Action::RemoveOther { classname }
            if matches!(classname.as_str(), "worldspawn" | "player") =>
        {
            Err(format!("{classname} cannot be restarted or removed"))
        }
        Action::Decal { decal, .. }
            if usize::try_from(*decal).map_or(true, |d| d >= Decal::ALL.len()) =>
        {
            Err(format!("there is no decal {decal}"))
        }
        Action::CreateWeaponBox { model, life, .. } => {
            if *life < 0.0 {
                return Err("life: 0 or more seconds are expected".to_string());
            }
            if eng.model_index(model) == 0 {
                return Err(format!("the model {model} is not precached"));
            }
            queue(action)
        }
        Action::SpawnGrenade { weapon, time, .. } => {
            grenade_id(weapon)?;
            if *time < 0.0 {
                return Err("time: 0 or more seconds are expected".to_string());
            }
            queue(action)
        }
        Action::RemoveEntity { ent } | Action::SpawnEntity { ent } => {
            if *ent <= eng.max_clients() {
                return Err("a player is not removed or spawned this way".to_string());
            }
            queue(action)
        }
        Action::ChatOne { player, text } => {
            chat(eng, MsgDest::One(*player), text);
            done()
        }
        Action::CenterPrint { player, text } => {
            let body = line_body(HUD_PRINTCENTER, text);
            let id = message_id(eng, "TextMsg");
            eng.message(MsgDest::One(*player), id, &body);
            done()
        }
        Action::PlaySound { ent, sample } => {
            eng.emit_sound(*ent, CHAN_AUTO, sample, 1.0, ATTN_NORM, 0, PITCH_NORM);
            done()
        }
        Action::EndRound { winner } if !matches!(winner.as_str(), "ct" | "t" | "draw") => {
            Err("winner: ct, t or draw is expected".to_string())
        }
        Action::ChatTeam { team, .. } if !matches!(team.as_str(), "ct" | "t") => {
            Err("team: ct or t is expected".to_string())
        }
        Action::RestartRound { delay } if *delay < 0.0 => {
            Err("delay: 0 or more is expected".to_string())
        }
        Action::SetRoundTime { seconds } if !(0..=3600).contains(seconds) => {
            Err("seconds: 0 to 3600 is expected".to_string())
        }
        Action::HudText { channel, .. } if !(1..=4).contains(channel) => {
            Err("channel: 1 to 4 is expected".to_string())
        }
        Action::HudText { color, .. } if color.iter().any(|c| !(0.0..=255.0).contains(c)) => {
            Err("color: 0 to 255 is expected".to_string())
        }
        Action::ShowMenu { keys, seconds, .. }
            if !(0..=0x3ff).contains(keys) || !(-1..=127).contains(seconds) =>
        {
            Err("keys: 0 to 1023 and seconds: -1 to 127 are expected".to_string())
        }
        Action::SetKey { ent, key, value } => {
            set_key(eng, *ent, key, value)?;
            done()
        }
        Action::SetClass { ent, class } => {
            set_class(eng, *ent, class)?;
            done()
        }
        Action::SetSize { ent, mins, maxs } => {
            if (0..3).any(|i| mins[i] > maxs[i]) {
                return Err("mins cannot pass maxs".to_string());
            }
            eng.set_size(*ent, *mins, *maxs);
            done()
        }
        Action::CallThink { ent } | Action::CallUse { ent, .. } => {
            if *ent <= eng.max_clients() {
                return Err("a player does not think or take a use this way".to_string());
            }
            queue(action)
        }
        Action::CallTouch { .. } => queue(action),
        Action::ItemInfo { class, field } => {
            let info = item_of_class(class).ok_or_else(|| format!("there is no item {class}"))?;
            let at = FIELDS.iter().position(|f| f == field);
            let at = at.ok_or_else(|| format!("an item has no field {field:?}"))?;
            let changed = eng.plugin_data().and_then(|d| {
                let row = d.items.iter().find(|(id, _)| *id == info.id as u8);
                row.map(|(_, values)| values[at])
            });
            let value = changed.unwrap_or_else(|| fields(&info)[at]);
            Ok(Begin::Done(Reply::Int(value)))
        }
        Action::SetItemInfo {
            class,
            field,
            value,
        } => {
            item_of_class(class).ok_or_else(|| format!("there is no item {class}"))?;
            check_field(field, *value)?;
            queue(action)
        }
        Action::SetWeaponHud { class, list, .. } => {
            item_of_class(class).ok_or_else(|| format!("there is no item {class}"))?;
            let plain = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'/');
            if list.len() > 63 || !list.bytes().all(plain) {
                return Err(format!(
                    "{list:?} is not a name of at most 63 letters, digits, _, - and /"
                ));
            }
            queue(action)
        }
        Action::CallClass {
            ent, event, hooks, ..
        } => {
            let event = event.as_str();
            let question = QUESTIONS.contains(&event);
            let step = ITEM_EVENTS.contains(&event);
            if !matches!(event, "think" | "touch" | "use") && !step && !question {
                return Err(format!("no event {event:?} can be called"));
            }
            if question && !*hooks {
                return Err(format!(
                    "{event:?} is answered to the hooks, so it needs them"
                ));
            }
            if matches!(event, "think" | "use") && *ent <= eng.max_clients() {
                return Err("a player does not think or take a use this way".to_string());
            }
            queue(action)
        }
        Action::SetOrigin { ent, origin } => {
            eng.set_origin(*ent, *origin);
            done()
        }
        Action::SetVelocity { ent, velocity } => {
            eng.ent_mut(*ent).ok_or(GONE)?.velocity = *velocity;
            done()
        }
        Action::SetAngles { ent, angles } => {
            let player = *ent <= eng.max_clients();
            let v = eng.ent_mut(*ent).ok_or(GONE)?;
            v.angles = *angles;
            if player {
                // A client takes the angles of its view from v_angle with fixangle set.
                (v.v_angle, v.fixangle) = (*angles, 1);
            }
            done()
        }
        Action::Freeze { player, frozen } => {
            let v = eng.ent_mut(*player).ok_or(GONE)?;
            v.flags = if *frozen {
                v.flags | FL_FROZEN
            } else {
                v.flags & !FL_FROZEN
            };
            done()
        }
        Action::SetModel { ent, model } => {
            if *ent <= eng.max_clients() {
                return Err("a player's looks are set with set_player_model".to_string());
            }
            if eng.model_index(model) == 0 {
                return Err(format!("the model {model} is not precached"));
            }
            eng.set_model(*ent, model);
            done()
        }
        Action::SetAmmo { count, .. } | Action::SetClip { count, .. }
            if !(0..=255).contains(count) =>
        {
            Err("count: 0 to 255 is expected".to_string())
        }
        Action::SetArmor { armor, .. } if !(0..=999).contains(armor) => {
            Err("armor: 0 to 999 is expected".to_string())
        }
        Action::SetMoney { amount, .. } if *amount < 0 => {
            Err("amount: 0 or more is expected".to_string())
        }
        Action::Damage { damage, .. } if *damage < 0.0 => {
            Err("damage: 0 or more is expected".to_string())
        }
        Action::SetTeam { team, .. } if !matches!(team.as_str(), "ct" | "t" | "spectator") => {
            Err("team: ct, t or spectator is expected".to_string())
        }
        Action::CreateBot { team, .. } if !matches!(team.as_str(), "ct" | "t") => {
            Err("team: ct or t is expected".to_string())
        }
        Action::CreateBot { name, .. } if name.trim().is_empty() => {
            Err("name: a name is expected".to_string())
        }
        // The queued action has the slot in the place of the name, which the engine keeps.
        Action::CreateBot { name, team } => {
            let slot = (eng.create_fake_client(name)).ok_or("there is no free slot")?;
            let (name, team) = (slot.to_string(), team.clone());
            let joins = Action::CreateBot { name, team };
            Ok(Begin::Queue(joins, Reply::Int(slot.into())))
        }
        Action::MoveBot { buttons, .. } if !(0..=0xffff).contains(buttons) => {
            Err("buttons: 0 to 65535 is expected".to_string())
        }
        Action::MoveBot { .. } => queue(action),
        Action::SetPlayerModel { model, .. }
            if model.is_empty() || !model.bytes().all(|c| c.is_ascii_alphanumeric()) =>
        {
            Err(format!("{model:?} is no model name"))
        }
        Action::EndRound { .. }
        | Action::ChatTeam { .. }
        | Action::RestartRound { .. }
        | Action::SetRoundTime { .. }
        | Action::HudText { .. }
        | Action::ShowMenu { .. }
        | Action::StripWeapons { .. }
        | Action::SetAmmo { .. }
        | Action::SetClip { .. }
        | Action::SetMoney { .. }
        | Action::GiveMoney { .. }
        | Action::SetArmor { .. }
        | Action::SetTeam { .. }
        | Action::Respawn { .. }
        | Action::Damage { .. }
        | Action::SetPlayerModel { .. }
        | Action::Kill { .. }
        | Action::RadiusDamage { .. }
        | Action::ClearMultiDamage {}
        | Action::AddMultiDamage { .. }
        | Action::ApplyMultiDamage { .. }
        | Action::PlantBomb { .. }
        | Action::SpawnHeadGib { .. }
        | Action::SpawnRandomGibs { .. }
        | Action::RestartOther { .. }
        | Action::ResetEntities {}
        | Action::RemoveOther { .. }
        | Action::Decal { .. }
        | Action::SetThing { .. } => queue(action),
    }
}

fn grenade_id(weapon: &str) -> Result<WeaponId, String> {
    match weapon {
        "weapon_hegrenade" => Ok(WeaponId::HeGrenade),
        "weapon_flashbang" => Ok(WeaponId::Flashbang),
        "weapon_smokegrenade" => Ok(WeaponId::SmokeGrenade),
        _ => Err(format!("{weapon} is no grenade")),
    }
}

/// Whether entity `ent` has spawned: through the factory, or set up in place, as gibs and
/// thrown grenades are. A model alone does not tell: a plugin may set one on an entity
/// that it made, before the queue spawns it.
fn spawned(state: &GameState, eng: &dyn EngineApi, ent: u16) -> bool {
    let serial = eng.serial(ent).map(|s| s.wrapping_add(1));
    serial.is_some() && serial == state.spawned.get(usize::from(ent)).copied()
        || eng
            .ent(ent)
            .is_some_and(|v| v.solid != 0 || v.movetype != 0)
}

/// A weapon that a player holds is destroyed as the game destroys an item, before its entity is
/// removed: the next best weapon comes out if it was in hand, and a grenade or the C4 takes its
/// ammo along, as when the engine frees one.
fn take_from_holder(
    game: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    e: u16,
) {
    let Some((id, ammo, Some(owner))) =
        game.weapons.get(e).map(|w| (w.id, w.primary_ammo, w.owner))
    else {
        return;
    };
    let Some(player) = actors.players.get_mut(&owner) else {
        return;
    };
    let (rules, hooks) = (&*actors.rules, actors.hooks);
    if player.active == Some(e) {
        weapons::base::retire_weapon(game, eng, rules, owner, player, e, hooks);
    }
    weapons::inventory::destroy_item(game, eng, rules, owner, player, e, hooks);
    if weapons::base::is_grenade(id) || id == WeaponId::C4 {
        let count = usize::try_from(ammo)
            .ok()
            .and_then(|i| player.ammo.get_mut(i));
        if let Some(count) = count {
            *count = 0;
        }
    }
}

/// Fails unless `ent` is a player of the game that is alive.
fn alive(game: &Game, eng: &dyn EngineApi, ent: u16) -> Result<(), String> {
    let dead = eng
        .ent(ent)
        .is_none_or(|v| v.deadflag != 0 || v.health <= 0.0);
    if dead || !game.players.contains_key(&ent) {
        Err(format!("player {ent} is not alive"))
    } else {
        Ok(())
    }
}

const GONE: &str = "the entity or player is gone";

/// Closes the plugin menu of `player` for its menuselect at server time `now`. False when
/// its `seconds` have run out, the game has shown the player a menu of its own since, or
/// the player has none.
pub fn take_plugin_menu(game: &mut Game, player: u16, now: f32) -> bool {
    match game.players.get_mut(&player) {
        Some(p) if p.menu == Menu::Plugin && now < p.plugin_menu_until => {
            p.menu = Menu::Off;
            true
        }
        _ => false,
    }
}

/// The team change of a plugin: the balance's own switch between the two teams, and the
/// `jointeam 6` of a client to the spectators.
pub(crate) fn set_team(
    game: &mut Game,
    eng: &mut dyn EngineApi,
    ent: u16,
    team: &str,
) -> Result<(), String> {
    let want = match team {
        "ct" => Some(Team::CounterTerrorist),
        "t" => Some(Team::Terrorist),
        _ => None,
    };
    let player = game.players.get(&ent).ok_or(GONE)?;
    let (now, spectator) = (player.team, player.spectator);
    if now == want && (want.is_some() || spectator) {
        return Ok(());
    }
    let Some(_) = want else {
        game.client_command(eng, ent, "jointeam 6");
        game.fire_round_end(eng);
        return match game.players.get(&ent).and_then(|p| p.team) {
            None => Ok(()),
            Some(_) => Err("the game refused the spectator".to_string()),
        };
    };
    if now.is_none() {
        return Err(format!("player {ent} is in no team"));
    }
    let hooks = crate::combat_of(&mut game.combat_hooks);
    game.rules.switch_team(
        eng,
        &game.ids,
        &mut game.state.bots,
        &mut game.players,
        ent,
        hooks,
    );
    game.fire_round_end(eng);
    Ok(())
}

/// Runs a queued action. What it names may have gone since it was queued, so it is
/// checked again.
pub(crate) fn run(game: &mut Game, eng: &mut dyn EngineApi, action: &Action) -> Result<(), String> {
    action.check(eng)?;
    if let Action::GiveItem { player, .. }
    | Action::Kill { player }
    | Action::StripWeapons { player, .. }
    | Action::PlantBomb { owner: player, .. } = action
    {
        alive(game, eng, *player)?;
    }
    // The grenade may be a dead player's, not that of one who has left.
    if let Action::SpawnGrenade { owner, .. } = action {
        if !game.players.contains_key(owner) {
            return Err(GONE.to_string());
        }
    }
    if let Action::Damage { victim, .. } = action {
        if *victim <= eng.max_clients() {
            alive(game, eng, *victim)?;
        }
    }
    if let Action::SetTeam { player, team } = action {
        return set_team(game, eng, *player, team);
    }
    if let Action::CreateBot { name, team } = action {
        let slot = name.parse().map_err(|_| GONE)?;
        let waits = |v: &EntVars| v.flags & FL_FAKECLIENT != 0 && !v.netname.is_empty();
        if game.players.contains_key(&slot) || !eng.ent(slot).is_some_and(waits) {
            return Err(GONE.to_string());
        }
        let team = match team.as_str() {
            "ct" => Team::CounterTerrorist,
            _ => Team::Terrorist,
        };
        return game.seat_scripted(eng, slot, team);
    }
    let (state, mut actors) = game.split();
    let hooks = actors.hooks;
    match action {
        &Action::MoveBot {
            player,
            pitch,
            yaw,
            forward,
            side,
            up,
            buttons,
        } => {
            let bot = state.bots.scripted.get_mut(&player);
            let cmd = &mut bot.ok_or("only a player of create_bot is moved")?.cmd;
            cmd.viewangles = [pitch.clamp(-89.0, 89.0), yaw, 0.0];
            (cmd.forwardmove, cmd.sidemove, cmd.upmove) = (forward, side, up);
            cmd.buttons = buttons as u16;
        }
        Action::GiveItem { player, item } => {
            weapons::inventory::give_named_item(
                state,
                eng,
                actors.ids,
                actors.rules,
                actors.players,
                *player,
                item,
                hooks,
            );
        }
        Action::Kill { player } => {
            combat::killed::kill(state, &mut actors, eng, *player);
        }
        Action::SetThing { ent, field, value } => {
            if !crate::multiplay::data::set_thing(state, *ent, field, *value) {
                return Err(format!(
                    "entity {ent} has no value {field} that takes {value}"
                ));
            }
        }
        Action::SpawnEntity { ent } => {
            if spawned(state, eng, *ent) {
                return Err(format!("entity {ent} has spawned already"));
            }
            let name = eng.ent(*ent).map_or(String::new(), |v| v.classname.clone());
            let mut keys = eng
                .taps()
                .map_or_else(Vec::new, |taps| taps.take_keys(*ent, eng.serial(*ent)));
            let made = keys.iter().position(|(key, _)| key == MADE_AS);
            let class = made.map_or_else(|| name.clone(), |i| keys.remove(i).1);
            let renamed = class != name;
            if let (true, Some(v)) = (renamed, eng.ent_mut(*ent)) {
                v.classname.clone_from(&class);
            }
            keys.insert(0, ("classname".to_string(), class));
            if !factory::spawn(hooks, state, eng, *ent, &keys) {
                fire::util_remove(state, eng, *ent);
                return Err(format!("entity {ent} did not spawn"));
            }
            if let (true, Some(v)) = (renamed, eng.ent_mut(*ent)) {
                v.classname = name;
            }
        }
        // The engine runs these two itself, so that the think and touch hooks see them.
        Action::CallThink { .. } | Action::CallTouch { .. } => {}
        Action::CallClass {
            ent,
            event,
            other,
            hooks,
        } => match event.as_str() {
            // The engine runs these two, as above.
            "think" | "touch" => {}
            "use" => {
                let by = Some(*other).filter(|&a| a != 0);
                let toggle = UseType::Toggle;
                match hooks {
                    true => fire::use_entity(state, &mut actors, eng, *ent, by, by, toggle),
                    false => fire::use_entity_port(state, &mut actors, eng, *ent, by, by, toggle),
                }
            }
            question if QUESTIONS.contains(&question) => ask(state, &actors, eng, *ent, question),
            step => crate::weapons::base::call_item(state, &mut actors, eng, *ent, step, *hooks)?,
        },
        // Read at the first step.
        Action::ItemInfo { .. } => {}
        Action::SetItemInfo {
            class,
            field,
            value,
        } => {
            let id = item_of_class(class).ok_or(GONE)?.id;
            // A player's inventory and a weapon box keep a weapon in the list of its slot.
            if field == "slot" && state.weapons.iter().any(|(_, w)| w.id == id) {
                return Err(format!("the slot of {class} is fixed while one exists"));
            }
            state.registry.change(id, field, *value)?;
            if let Some(info) = state.registry.info(id) {
                let kind = actors.ids.get(Msg::WeaponList);
                write_weapon(eng, MsgDest::All, kind, &state.registry, &info);
            }
        }
        Action::SetWeaponHud {
            player,
            class,
            list,
        } => {
            let id = item_of_class(class).ok_or(GONE)?.id;
            if let Some(info) = state.registry.info(id) {
                let kind = actors.ids.get(Msg::WeaponList);
                let name = if list.is_empty() { info.name } else { list };
                let to = MsgDest::One(*player);
                write_weapon_as(eng, to, kind, &state.registry, &info, name);
            }
        }
        Action::CallUse { ent, activator } => {
            let by = Some(*activator).filter(|&a| a != 0);
            fire::use_entity(state, &mut actors, eng, *ent, by, by, UseType::Toggle);
        }
        Action::RemoveEntity { ent } => {
            take_from_holder(state, &mut actors, eng, *ent);
            fire::util_remove(state, eng, *ent);
        }
        Action::RadiusDamage {
            origin,
            inflictor,
            attacker,
            damage,
            bits,
        } => explode::radius_damage(
            state,
            &mut actors,
            eng,
            *origin,
            *inflictor,
            *attacker,
            *damage,
            *bits,
        ),
        Action::ClearMultiDamage {} => multidamage::clear(state, eng, hooks),
        Action::AddMultiDamage {
            inflictor,
            victim,
            damage,
            bits,
        } => multidamage::add(state, &mut actors, eng, *inflictor, *victim, *damage, *bits),
        Action::ApplyMultiDamage {
            inflictor,
            attacker,
        } => multidamage::apply(state, &mut actors, eng, *inflictor, *attacker),
        Action::PlantBomb {
            owner,
            origin,
            angles,
        } => {
            let timer = actors.rules.c4_timer;
            let target = actors.players.get(owner).and_then(|p| p.cur_bomb_target);
            bomb::shoot_satchel_charge(state, eng, *owner, *origin, *angles, timer, target, hooks);
        }
        Action::SpawnHeadGib { victim } => {
            gib::spawn_head_gib(hooks, state, eng, *victim);
        }
        Action::SpawnRandomGibs { victim, count } => {
            gib::spawn_random_gibs(hooks, state, eng, *victim, *count);
        }
        Action::RestartOther { classname } => {
            cleanup::restart_other(state, &mut actors, eng, classname);
        }
        Action::ResetEntities {} => cleanup::reset_entities(state, &mut actors, eng),
        Action::RemoveOther { classname } => {
            let mut at = None;
            while let Some(e) = eng.find_entity_by_string(at, EntField::ClassName, classname) {
                at = Some(e);
                take_from_holder(state, &mut actors, eng, e);
            }
            cleanup::remove_other(state, eng, classname);
        }
        Action::Decal { start, end, decal } => {
            let tr = eng.trace_line(*start, *end, 0, None);
            let decal = usize::try_from(*decal).ok().and_then(|d| Decal::ALL.get(d));
            if let Some(&decal) = decal {
                decal::decal_trace(actors.hooks, state, eng, &tr, decal);
            }
        }
        Action::CreateWeaponBox {
            player,
            item,
            model,
            origin,
            angles,
            velocity,
            life,
            pack_ammo,
        } => {
            if state.weapons.get(*item).and_then(|w| w.owner) != Some(*player) {
                return Err(format!("entity {item} is no weapon of player {player}"));
            }
            weaponbox::create_weapon_box(
                state,
                eng,
                actors.rules,
                actors.players,
                Some(*player),
                *item,
                model,
                *origin,
                *angles,
                *velocity,
                *life,
                *pack_ammo,
                hooks,
            );
        }
        Action::SpawnGrenade {
            weapon,
            owner,
            origin,
            velocity,
            time,
        } => {
            let id = grenade_id(weapon)?;
            let event = state.weapon_precache[id as usize].events[0];
            let team = actors.players.get(owner).map_or(0, |p| p.team_index());
            let (o, s, v, t) = (*owner, *origin, *velocity, *time);
            match id {
                WeaponId::HeGrenade => {
                    grenade::shoot_timed2(state, eng, o, s, v, t, event, team, hooks)
                }
                WeaponId::SmokeGrenade => {
                    grenade::shoot_smoke(state, eng, o, s, v, t, event, hooks)
                }
                _ => grenade::shoot_timed(state, eng, o, s, v, t, hooks),
            };
        }
        Action::StripWeapons {
            player,
            remove_suit,
        } => weapons::inventory::remove_all_items(state, &mut actors, eng, *player, *remove_suit),
        Action::SetAmmo {
            player,
            ammo,
            count,
        } => {
            let index = state.registry.ammo_index(Some(ammo));
            let p = actors.players.get_mut(player).ok_or(GONE)?;
            let slot = usize::try_from(index).ok().filter(|&i| i > 0);
            let slot = slot.and_then(|i| p.ammo.get_mut(i));
            *slot.ok_or_else(|| format!("there is no ammo {ammo}"))? = *count;
        }
        Action::SetClip {
            player,
            weapon,
            count,
        } => {
            let mut at = None;
            let held = loop {
                at = eng.find_entity_by_string(at, EntField::ClassName, weapon);
                let Some(e) = at else {
                    break None;
                };
                if state.weapons.get(e).and_then(|w| w.owner) == Some(*player) {
                    break Some(e);
                }
            };
            let w = held.and_then(|e| state.weapons.get_mut(e));
            let w = w.ok_or_else(|| format!("player {player} has no {weapon}"))?;
            if w.clip == weapons::base::WEAPON_NOCLIP {
                return Err(format!("{weapon} has no clip"));
            }
            w.clip = *count;
        }
        Action::SetMoney { player, amount } | Action::GiveMoney { player, amount } => {
            let p = actors.players.get_mut(player).ok_or(GONE)?;
            let add = if matches!(action, Action::SetMoney { .. }) {
                amount.saturating_sub(p.account)
            } else {
                *amount
            };
            money::add_account(
                p,
                eng,
                actors.ids,
                *player,
                add,
                RewardType::None,
                true,
                hooks,
            );
        }
        Action::SetArmor {
            player,
            armor,
            helmet,
        } => {
            let p = actors.players.get_mut(player).ok_or(GONE)?;
            p.kevlar = match (*armor, *helmet) {
                (0, _) => ArmorType::None,
                (_, false) => ArmorType::Vest,
                (_, true) => ArmorType::VestHelm,
            };
            let helmet = u8::from(p.kevlar == ArmorType::VestHelm);
            eng.ent_mut(*player).ok_or(GONE)?.armorvalue = *armor as f32;
            let kind = actors.ids.get(Msg::ArmorType);
            eng.message(MsgDest::One(*player), kind, &[helmet]);
        }
        Action::Respawn { player } => {
            let p = actors.players.get(player).ok_or(GONE)?;
            if p.team.is_none() {
                return Err(format!("player {player} is in no team"));
            }
            // The game spawns no player that has its appearance menu open.
            if p.menu == Menu::ChooseAppearance || p.joining != Joining::Joined {
                return Err(format!("player {player} is still joining"));
            }
            let v = eng.ent(*player).ok_or(GONE)?;
            if v.deadflag == 0 && v.health > 0.0 {
                return Err(format!("player {player} is alive; respawn is for the dead"));
            }
            spawn::round_respawn(
                eng,
                actors.ids,
                *player,
                actors.players,
                state,
                actors.rules,
                hooks,
            );
        }
        Action::Damage {
            victim,
            inflictor,
            attacker,
            damage,
            bits,
        } => {
            multidamage::take_damage(
                state,
                &mut actors,
                eng,
                *victim,
                *inflictor,
                *attacker,
                *damage,
                *bits,
            );
        }
        Action::SetPlayerModel { player, model } => {
            death::set_client_user_info_model(eng, *player, "", Some(model), hooks);
        }
        Action::EndRound { winner } => {
            if actors.rules.restart_round_time != 0.0 {
                return Err("the round has already ended".to_string());
            }
            let (status, event) = match winner.as_str() {
                "ct" => (WinStatus::Cts, event::CTS_WIN),
                "t" => (WinStatus::Terrorists, event::TERRORISTS_WIN),
                _ => (WinStatus::Draw, event::END_DRAW),
            };
            actors
                .rules
                .round_end(eng, actors.ids, actors.players, hooks, status, event);
        }
        Action::RestartRound { delay } => {
            actors.rules.restart_round_time = eng.time() + delay;
        }
        Action::SetRoundTime { seconds } => {
            actors.rules.set_time_left(eng.time(), *seconds);
            actors
                .rules
                .sync_round_timer_for_all(eng, actors.ids, actors.players, state);
        }
        Action::ChatTeam { team, text } => {
            let team = match team.as_str() {
                "ct" => Team::CounterTerrorist,
                _ => Team::Terrorist,
            };
            for (&ent, p) in actors.players.iter() {
                if p.team == Some(team) {
                    chat(eng, MsgDest::One(ent), text);
                }
            }
        }
        Action::HudText {
            player,
            channel,
            x,
            y,
            color,
            hold,
            text,
        } => {
            let color1 = [color[0] as u8, color[1] as u8, color[2] as u8, 0];
            let parms = TextParms {
                channel: *channel,
                x: *x,
                y: *y,
                color1,
                color2: color1,
                hold: *hold,
                ..TextParms::default()
            };
            maprules::hud_message(actors.hooks, eng, actors.players, *player, &parms, text);
        }
        Action::ShowMenu {
            player,
            keys,
            seconds,
            text,
        } => {
            // The plugin takes the slot keys: the game's own menu is no longer open.
            let shown = actors.players.get_mut(player).ok_or(GONE)?;
            shown.menu = Menu::Plugin;
            // The client closes it after `seconds`; 0 and -1 leave it open.
            shown.plugin_menu_until = match *seconds {
                s if s > 0 => eng.time() + s as f32,
                _ => f32::INFINITY,
            };
            let mut rest = text.as_str();
            loop {
                let cut = gs_proto::text::cut_whole(rest, MENU_CHUNK).len();
                let (now, after) = rest.split_at(cut);
                let more = u8::from(!after.is_empty());
                hud::show_menu(hooks, eng, actors.ids, *player, *keys, *seconds, more, now);
                rest = after;
                if more == 0 {
                    break;
                }
            }
        }
        Action::SetData {
            ent,
            identity,
            field,
            bits,
        } => crate::multiplay::data::apply(game, eng, *ent, *identity, *field, *bits)?,
        Action::ChatOne { .. }
        | Action::CenterPrint { .. }
        | Action::PlaySound { .. }
        | Action::SetTeam { .. }
        | Action::SetOrigin { .. }
        | Action::SetVelocity { .. }
        | Action::SetAngles { .. }
        | Action::Freeze { .. }
        | Action::SetModel { .. }
        | Action::SetHealth { .. }
        | Action::ChatAll { .. }
        | Action::CreateEntity { .. }
        | Action::FindEntity { .. }
        | Action::CmdArgc { .. }
        | Action::CreateBot { .. }
        | Action::CmdArgv { .. }
        | Action::DropClient { .. }
        | Action::UpdateUserInfo { .. }
        | Action::FilterUser { .. }
        | Action::CheckChallenge { .. }
        | Action::SetMovevars { .. }
        | Action::SetPause { .. }
        | Action::Secure { .. }
        | Action::BuildNumber { .. }
        | Action::ClientFallback { .. }
        | Action::SoundIndex { .. }
        | Action::ConsistencyFile { .. }
        | Action::AddResource { .. }
        | Action::StartSound { .. }
        | Action::EmitSound2 { .. }
        | Action::PlayReliableEvent { .. }
        | Action::StripUnprintable { .. }
        | Action::RemoveCommand { .. }
        | Action::CommandMatches { .. }
        | Action::NextCommand { .. }
        | Action::NextCvar { .. }
        | Action::SetInfoValue { .. }
        | Action::InfoBuffer { .. }
        | Action::SetKey { .. }
        | Action::SetClass { .. }
        | Action::SetSize { .. }
        | Action::PlaybackEvent { .. }
        | Action::InfoBufferSize { .. } => {
            begin(eng, action.clone())?;
        }
    }
    game.fire_round_end(eng);
    Ok(())
}
