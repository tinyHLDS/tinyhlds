//! The players, weapons and rules that plugins read and write by name
//! ([`gs_hooks::gamedata`]): the copy of the values, and the queued write with what the
//! game tells the clients about it. It is a child of `multiplay` to reach the fields of
//! the rules.

use super::{Rules, WinStatus};
use crate::player::{hud, money, ArmorType, Player};
use crate::weapons::base::Weapon;
use crate::weapons::info::ItemInfo;
use crate::{buy, thighpack, Game, GameState, Msg};
use gs_hooks::actions::Value;
use gs_hooks::gamedata::{
    check_data, unpack, Data, Rule, Snapshot, FIELDS, PLAYER, PLAYER_BASE, RULES, RULES_BASE,
    WEAPON, WEAPON_BASE,
};
use gs_hooks::surface::{CvarRef, EngineApi, MovementVersion, MsgDest};

/// A field of the game as a value of the snapshot.
trait Cell {
    fn cell(&self, out: &mut u32);
}

/// A written value back into a field of the game.
trait Store {
    fn store(&mut self, x: &Value);
}

macro_rules! numbers {
    ($($t:ty)*) => {$(
        impl Cell for $t {
            fn cell(&self, out: &mut u32) {
                *out = *self as i32 as u32;
            }
        }
        impl Store for $t {
            fn store(&mut self, x: &Value) {
                if let Value::Int(n) = *x {
                    *self = n as $t;
                }
            }
        }
    )*};
}
numbers!(i32 u8 u16 u32 usize);

impl Cell for bool {
    fn cell(&self, out: &mut u32) {
        *out = u32::from(*self);
    }
}

impl Store for bool {
    fn store(&mut self, x: &Value) {
        if let Value::Int(n) = *x {
            *self = n != 0;
        }
    }
}

impl Cell for f32 {
    fn cell(&self, out: &mut u32) {
        *out = self.to_bits();
    }
}

impl Store for f32 {
    fn store(&mut self, x: &Value) {
        if let Value::Num(n) = *x {
            *self = n;
        }
    }
}

/// An entity that may not be there: 0 for none.
impl Cell for Option<u16> {
    fn cell(&self, out: &mut u32) {
        *out = self.map_or(0, u32::from);
    }
}

impl Cell for ArmorType {
    fn cell(&self, out: &mut u32) {
        *out = *self as i32 as u32;
    }
}

impl Store for ArmorType {
    fn store(&mut self, x: &Value) {
        *self = match x {
            Value::Int(1) => ArmorType::Vest,
            Value::Int(2) => ArmorType::VestHelm,
            _ => ArmorType::None,
        };
    }
}

impl Cell for WinStatus {
    fn cell(&self, out: &mut u32) {
        *out = *self as i32 as u32;
    }
}

/// Puts `value` at `k` of the texts. No allocation once the string has its size.
fn text(texts: &mut Vec<String>, k: usize, value: impl AsRef<[u8]>) {
    if texts.len() <= k {
        texts.resize_with(k + 1, String::new);
    }
    texts[k].clear();
    texts[k].push_str(&gs_proto::text::decode(value.as_ref()));
}

include!(concat!(env!("OUT_DIR"), "/gamedata_game.rs"));

fn ammo_slot(game: &Game, name: &str) -> Option<usize> {
    usize::try_from(game.state.registry.ammo_index(Some(name))).ok()
}

/// Fills `out` with the game's values. No allocation once the buffers have their sizes.
/// The named numbers of the entities that are no player or weapon.
fn copy_things(state: &crate::entity::GameState, out: &mut Snapshot) {
    let ent = |e: Option<u16>| f64::from(e.unwrap_or(0));
    for (&e, h) in &state.hostages {
        let target = ent(h.target.filter(|_| h.follow));
        let values = vec![
            ("follow", target),
            ("id", h.index.into()),
            ("next_use", h.next_change.into()),
        ];
        out.things.insert(e, values);
    }
    for (&e, a) in &state.armouries {
        let values = vec![("item", a.item.into()), ("count", a.count.into())];
        out.things.insert(e, values);
    }
    for (&e, b) in &state.weaponboxes {
        out.things.insert(e, vec![("weapon", ent(b.first_item()))]);
    }
    for (&e, g) in &state.grenades {
        if let Some(c4) = &g.c4 {
            let values = vec![
                ("explode_time", c4.blow.into()),
                ("defuser", ent(c4.defuser)),
            ];
            out.things.insert(e, values);
        }
    }
}

/// `set_thing`: false when `ent` has no such value.
pub(crate) fn set_thing(
    state: &mut crate::entity::GameState,
    ent: u16,
    field: &str,
    value: f32,
) -> bool {
    let player = (1.0..=32.0).contains(&value).then_some(value as u16);
    if let Some(h) = state.hostages.get_mut(&ent) {
        match field {
            "follow" => (h.follow, h.target) = (player.is_some(), player),
            "next_use" => h.next_change = value,
            _ => return false,
        }
    } else if let Some(a) = state.armouries.get_mut(&ent) {
        match field {
            "item" if (0.0..=18.0).contains(&value) => a.item = value as i32,
            "count" if (0.0..=999.0).contains(&value) => a.count = value as i32,
            _ => return false,
        }
    } else if let Some(c4) = state.grenades.get_mut(&ent).and_then(|g| g.c4.as_mut()) {
        match field {
            "explode_time" => c4.blow = value,
            "defuser" => c4.defuser = player,
            _ => return false,
        }
    } else {
        return false;
    }
    true
}

pub(crate) fn copy(game: &Game, eng: &dyn EngineApi, out: &mut Snapshot) {
    out.clear();
    out.items
        .extend(crate::weapons::info::changed_fields(&game.state.registry));
    copy_things(&game.state, out);
    // The slot of each ammo name, looked up once a copy.
    let slots = PLAYER_AMMO.map(|a| ammo_slot(game, a.1));
    for (&ent, p) in &game.players {
        let userid = eng.player_userid(ent);
        let values = Snapshot::subject(&mut out.players, ent, userid, PLAYER.len());
        let ammo = slots.map(|s| s.and_then(|s| p.ammo.get(s).copied()).unwrap_or(0));
        copy_player(p, &ammo, &mut values.texts, &mut values.values);
    }
    for (ent, w) in game.state.weapons.iter() {
        let Some(serial) = eng.serial(ent) else {
            continue;
        };
        let Some(info) = game.state.registry.info(w.id) else {
            continue;
        };
        let values = Snapshot::subject(&mut out.weapons, ent, serial as i32, WEAPON.len());
        copy_weapon(w, &info, &mut values.values);
    }
    out.rules.resize(RULES.len(), 0);
    copy_rules(&game.rules, &game.state, eng, &mut out.rules);
}

/// The value of the bits of [`Action::SetData`](gs_hooks::actions::Action::SetData),
/// checked again: a plugin can run that action itself.
fn value(row: &Data, bits: i32) -> Result<Value, String> {
    check_data(row, unpack(row, bits as u32))
}

/// Why [`Action::SetData`](gs_hooks::actions::Action::SetData) cannot write `bits` to
/// `field`. A plugin can run that action itself, so the row's checks hold here too.
pub(crate) fn check(field: i32, bits: i32) -> Result<(), String> {
    let none = || format!("there is no field {field}");
    let id = usize::try_from(field).map_err(|_| none())?;
    let row = if id >= RULES_BASE {
        RULES.get(id - RULES_BASE)
    } else if id >= WEAPON_BASE {
        WEAPON.get(id - WEAPON_BASE)
    } else if id >= PLAYER_BASE {
        PLAYER.get(id - PLAYER_BASE)
    } else {
        // The entity field whose write tells the clients the score.
        let score = FIELDS.get(id).is_some_and(|f| f.rule == Rule::Score);
        return if score { Ok(()) } else { Err(none()) };
    };
    value(row.ok_or_else(none)?, bits).map(drop)
}

/// Runs the queued write of `field`. Nothing happens when `ent` is no longer `identity`.
pub(crate) fn apply(
    game: &mut Game,
    eng: &mut dyn EngineApi,
    ent: u16,
    identity: i32,
    field: i32,
    bits: i32,
) -> Result<(), String> {
    let wrote = write(game, eng, ent, identity, field, bits);
    if !matches!(wrote, Ok(true)) {
        restore(game, eng, ent, field);
    }
    wrote.map(drop)
}

/// A refused write is still in the plugins' copy of the data: takes the game's value again.
fn restore(game: &Game, eng: &mut dyn EngineApi, ent: u16, field: i32) {
    let Ok(id) = usize::try_from(field) else {
        return;
    };
    if !(PLAYER_BASE..RULES_BASE).contains(&id) || eng.plugin_data().is_none() {
        return;
    }
    let mut real = Snapshot::default();
    copy(game, eng, &mut real);
    let Some(data) = eng.plugin_data_mut() else {
        return;
    };
    let (list, mut real, i) = if id >= WEAPON_BASE {
        (&mut data.weapons, real.weapons, id - WEAPON_BASE)
    } else {
        (&mut data.players, real.players, id - PLAYER_BASE)
    };
    let e = usize::from(ent);
    let Some(slot) = list.get_mut(e) else {
        return;
    };
    let real = real.get_mut(e).map(std::mem::take).unwrap_or_default();
    match (slot.values.get_mut(i), real.values.get(i)) {
        (Some(value), Some(&now)) if real.live && real.identity == slot.identity => *value = now,
        _ => *slot = real,
    }
    if id < WEAPON_BASE {
        data.seat(e);
    }
}

fn write(
    game: &mut Game,
    eng: &mut dyn EngineApi,
    ent: u16,
    identity: i32,
    field: i32,
    bits: i32,
) -> Result<bool, String> {
    let none = || format!("there is no field {field}");
    let id = usize::try_from(field).map_err(|_| none())?;
    if id >= RULES_BASE {
        let row = RULES.get(id - RULES_BASE).ok_or_else(none)?;
        let x = value(row, bits)?;
        rules_write(game, eng, id - RULES_BASE, row.name, &x);
    } else if id >= WEAPON_BASE {
        let row = WEAPON.get(id - WEAPON_BASE).ok_or_else(none)?;
        let x = value(row, bits)?;
        if eng.serial(ent).map(|s| s as i32) != Some(identity) {
            return Ok(false);
        }
        if let Some(w) = game.state.weapons.get_mut(ent) {
            // A weapon without a clip keeps none (WEAPON_NOCLIP).
            if row.name != "clip" || w.clip != crate::weapons::base::WEAPON_NOCLIP {
                store_weapon(w, id - WEAPON_BASE, &x);
            } else {
                return Ok(false);
            }
        }
    } else if eng.player_userid(ent) != identity {
        return Ok(false);
    } else if id >= PLAYER_BASE {
        let row = PLAYER.get(id - PLAYER_BASE).ok_or_else(none)?;
        let x = value(row, bits)?;
        player_write(game, eng, ent, id - PLAYER_BASE, row.name, &x)?;
    } else if game.players.contains_key(&ent) {
        // The new frags of a player, which the entity field holds already.
        score(game, eng, ent);
    }
    Ok(true)
}

fn score(game: &Game, eng: &mut dyn EngineApi, ent: u16) {
    let Some(team) = game.players.get(&ent).map(Player::team_index) else {
        return;
    };
    let (frags, deaths) = hud::frags_and_deaths(eng, &game.players, ent);
    let team = u16::from(team);
    hud::score_info(eng, &game.ids, MsgDest::All, ent, frags, deaths, team);
}

fn player_write(
    game: &mut Game,
    eng: &mut dyn EngineApi,
    ent: u16,
    i: usize,
    name: &str,
    x: &Value,
) -> Result<(), String> {
    if !game.players.contains_key(&ent) {
        return Ok(());
    }
    let (n, on) = match *x {
        Value::Int(n) => (n, n != 0),
        _ => (0, false),
    };
    if name == "player_team" {
        let team = ["t", "ct", "spectator"].get((n - 1) as usize);
        let team = team.ok_or("player_team: the value is out of range")?;
        return crate::actions::set_team(game, eng, ent, team);
    }
    if let Some(ammo) = name.strip_prefix("ammo_") {
        let slot = PLAYER_AMMO.iter().find(|a| a.0 == ammo);
        let slot = slot.and_then(|a| ammo_slot(game, a.1));
        if let Some(have) = slot.and_then(|s| game.players.get_mut(&ent)?.ammo.get_mut(s)) {
            Store::store(have, x);
        }
        return Ok(());
    }
    let hooks = crate::combat_of(&mut game.combat_hooks);
    let (ids, players) = (&game.ids, &mut game.players);
    let Some(p) = players.get_mut(&ent) else {
        return Ok(());
    };
    match name {
        "money" => {
            let add = n.saturating_sub(p.account);
            let reward = money::RewardType::None;
            money::add_account(p, eng, ids, ent, add, reward, true, hooks);
        }
        "respawn_at" => {
            let at = match *x {
                Value::Num(at) => at,
                _ => 0.0,
            };
            p.respawn_at = (at > 0.0).then_some(at);
        }
        "has_defuser" => {
            if on {
                buy::commands::give_defuser(p, eng, ids, ent);
            } else {
                thighpack::remove_defuser(eng, players, ids, ent);
                if let Some(p) = players.get(&ent) {
                    buy::commands::send_item_status(eng, ids, ent, p);
                }
            }
            crate::rules::broadcast_score(eng, ids, ent, players, hooks);
        }
        _ => {
            store_player(p, i, x);
            match name {
                "deaths" => score(game, eng, ent),
                "armor_type" => {
                    let helmet = u8::from(p.kevlar == ArmorType::VestHelm);
                    let kind = ids.get(Msg::ArmorType);
                    eng.message(MsgDest::One(ent), kind, &[helmet]);
                }
                "has_nightvision" => buy::commands::send_item_status(eng, ids, ent, p),
                "zoom_fov" => {
                    if let Some(v) = eng.ent_mut(ent) {
                        v.fov = p.hud.fov as f32;
                    }
                }
                _ => {}
            }
        }
    }
    Ok(())
}

/// The row suffix and the ammo name of each ammo row, in the order of the `ammo[i]` rows.
const PLAYER_AMMO: [(&str, &str); 14] = [
    ("338magnum", "338Magnum"),
    ("762nato", "762Nato"),
    ("556natobox", "556NatoBox"),
    ("556nato", "556Nato"),
    ("buckshot", "buckshot"),
    ("45acp", "45acp"),
    ("57mm", "57mm"),
    ("50ae", "50AE"),
    ("357sig", "357SIG"),
    ("9mm", "9mm"),
    ("flashbang", "Flashbang"),
    ("hegrenade", "HEGrenade"),
    ("smokegrenade", "SmokeGrenade"),
    ("c4", "C4"),
];

fn rules_write(game: &mut Game, eng: &mut dyn EngineApi, i: usize, name: &str, x: &Value) {
    store_rules(&mut game.rules, i, x);
    match name {
        "ct_wins" | "t_wins" => game.rules.update_team_scores(eng, &game.ids),
        "round_time_seconds" => {
            game.rules
                .sync_round_timer_for_all(eng, &game.ids, &mut game.players, &game.state);
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests;
