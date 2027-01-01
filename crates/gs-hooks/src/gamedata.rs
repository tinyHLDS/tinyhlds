//! The data of an entity that plugins read and write by name.
//!
//! `gamedata.toml` lists every field once: its type, whether it can be written, its
//! range and what else a write does. Native, C and Lua plugins share these rows and
//! the check in [`set`], so no write leaves the engine with a value that stops it.
//!
//! An entity field is read and written in the engine at once. The data of a player, a
//! weapon and the rules lives in the game, which the hooks hold: plugins read a
//! [`Snapshot`] that the server copies at the start of a frame and again after the queued
//! actions, so a read can be one tick old. A write is checked, shows in the snapshot at
//! once and is queued as [`Action::SetData`]. It wins over a write of the game in between.

/// The ids of [`PLAYER`] rows start here.
pub const PLAYER_BASE: usize = 1000;
/// The ids of [`WEAPON`] rows start here.
pub const WEAPON_BASE: usize = 2000;

/// The most players a server has.
pub const MAX_CLIENTS: usize = 32;

/// One row of the player, weapon and rules groups of `gamedata.toml`. A bool is an `Int`.
pub struct Data {
    pub name: &'static str,
    pub kind: Kind,
    pub read_only: Option<&'static str>,
    pub min: f64,
    pub max: f64,
}

/// The values of one player or weapon, in the order of its group. Each is one word, so
/// that the copy of a frame stays small: a number is its bits.
#[derive(Clone, Debug, Default)]
pub struct Subject {
    pub live: bool,
    /// The userid of a player, the serial of a weapon: who the values belong to.
    pub identity: i32,
    pub values: Vec<u32>,
    /// The texts of the text rows; such a row's word is its place here.
    pub texts: Vec<String>,
}

/// The game's plain values as plugins read them. The server fills it, and only with
/// plugins loaded.
#[derive(Clone, Debug, Default)]
pub struct Snapshot {
    /// By entity number.
    pub players: Vec<Subject>,
    /// By entity number.
    pub weapons: Vec<Subject>,
    /// Empty before the first copy of a map.
    pub rules: Vec<u32>,
    /// What hostages, armoury items, weapon boxes and the planted bomb hold, by entity:
    /// named numbers, for reading. `set_thing` writes them.
    pub things: std::collections::BTreeMap<u16, Vec<(&'static str, f64)>>,
    /// The weapon classes a script changed, by weapon id: clip, max_ammo, slot, position,
    /// flags and weight, for reading. `set_item_info` writes them.
    pub items: Vec<(u8, [i32; 6])>,
    /// One bit for each player in the game with values here, by entity number: see
    /// [`Snapshot::seat`].
    pub seated: u64,
}

impl Snapshot {
    /// Notes whether entity `e` is a player whose values are here. The server calls it after
    /// each change of `players`, and [`Snapshot::unseat`] when another player takes a slot.
    pub fn seat(&mut self, e: usize) {
        if !(1..=MAX_CLIENTS).contains(&e) {
            return;
        }
        let here = self
            .players
            .get(e)
            .is_some_and(|s| s.live && s.identity > 0 && !s.values.is_empty());
        self.seated = self.seated & !(1 << e) | u64::from(here) << e;
    }

    /// The values of entity `e` are not those of who has its slot now.
    pub fn unseat(&mut self, e: usize) {
        if e <= MAX_CLIENTS {
            self.seated &= !(1 << e);
        }
    }

    /// Forgets every subject and keeps the buffers, before a copy.
    pub fn clear(&mut self) {
        self.things.clear();
        self.items.clear();
        self.seated = 0;
        for s in self.players.iter_mut().chain(&mut self.weapons) {
            s.live = false;
        }
        self.rules.clear();
    }

    /// The row of `list` for entity `e`, live, with `len` values to fill.
    pub fn subject(list: &mut Vec<Subject>, e: u16, identity: i32, len: usize) -> &mut Subject {
        let i = usize::from(e);
        if list.len() <= i {
            list.resize_with(i + 1, Subject::default);
        }
        let s = &mut list[i];
        (s.live, s.identity) = (true, identity);
        s.values.resize(len, 0);
        s
    }
}

/// Who an id of a player or weapon row belongs to now.
fn identity(eng: &dyn EngineApi, e: u16, player: bool) -> Option<i32> {
    if player {
        Some(eng.player_userid(e))
    } else {
        eng.serial(e).map(|s| s as i32)
    }
}

/// The group and row of an id of a player or weapon row.
fn data_row(id: usize) -> Option<(bool, usize, &'static Data)> {
    if id >= WEAPON_BASE {
        let i = id - WEAPON_BASE;
        WEAPON.get(i).map(|d| (false, i, d))
    } else {
        let i = id.checked_sub(PLAYER_BASE)?;
        PLAYER.get(i).map(|d| (true, i, d))
    }
}

/// The name and kind of the row `id` of an entity, a player or a weapon.
pub fn describe(id: usize) -> Option<(&'static str, Kind)> {
    match data_row(id) {
        Some((_, _, d)) => Some((d.name, d.kind)),
        None => FIELDS.get(id).map(|f| (f.name, f.kind)),
    }
}

const NO_DATA: &str = "the server has no game data now";

/// The subject of player or weapon row `id` at entity `e`, with who it is.
fn subject(
    eng: &dyn EngineApi,
    e: u16,
    id: usize,
) -> Result<(&Subject, usize, &'static Data), String> {
    let (player, i, row) = data_row(id).ok_or_else(|| format!("there is no field {id}"))?;
    let data = eng.plugin_data().ok_or(NO_DATA)?;
    let list = if player { &data.players } else { &data.weapons };
    let gone = || {
        let what = if player { "player" } else { "weapon" };
        format!("there is no {what} {e}")
    };
    let s = list
        .get(usize::from(e))
        .filter(|s| s.live)
        .ok_or_else(gone)?;
    if identity(eng, e, player) != Some(s.identity) {
        return Err(gone());
    }
    Ok((s, i, row))
}

/// The value of a word of the snapshot.
pub fn unpack(row: &Data, bits: u32) -> Value {
    match row.kind {
        Kind::Num => Value::Num(f32::from_bits(bits)),
        _ => Value::Int(bits as i32),
    }
}

/// The word of a number or an int.
fn pack(value: &Value) -> u32 {
    match value {
        Value::Num(x) => x.to_bits(),
        Value::Int(x) => *x as u32,
        _ => 0,
    }
}

/// Why a value does not fit a player, weapon or rules row, or the value in its type.
pub fn check_data(row: &Data, value: Value) -> Result<Value, String> {
    let name = row.name;
    if let Some(why) = row.read_only {
        return Err(format!("{name} is read only: {why}"));
    }
    let (value, x) = match (row.kind, value) {
        (Kind::Num, Value::Int(n)) => (Value::Num(n as f32), f64::from(n)),
        (Kind::Num, Value::Num(n)) => (Value::Num(n), f64::from(n)),
        (Kind::Int, Value::Int(n)) => (Value::Int(n), f64::from(n)),
        _ => return Err(format!("{name}: the value has the wrong type")),
    };
    // A NaN is in no range.
    if !(row.min..=row.max).contains(&x) {
        return Err(format!("{name}: the value is out of range"));
    }
    Ok(value)
}

/// The queued write of a checked value. A number goes as its bits.
fn queued(e: u16, identity: i32, id: usize, value: &Value) -> Action {
    Action::SetData {
        ent: e,
        identity,
        field: id as i32,
        bits: pack(value) as i32,
    }
}

/// The id of [`Action::SetData`] for the rules row 0; the world is its subject.
pub const RULES_BASE: usize = 3000;

/// The value `id` of the rules.
pub fn rules_get(eng: &dyn EngineApi, id: usize) -> Result<Value, String> {
    if id >= RULES.len() {
        return Err(format!("there is no rules value {id}"));
    }
    let data = eng.plugin_data().ok_or(NO_DATA)?;
    let bits = data.rules.get(id).ok_or(NO_DATA)?;
    Ok(unpack(&RULES[id], *bits))
}

/// Writes the value `id` of the rules. The caller runs the action.
pub fn rules_set(eng: &mut dyn EngineApi, id: usize, value: Value) -> Result<Action, String> {
    let row = RULES
        .get(id)
        .ok_or_else(|| format!("there is no rules value {id}"))?;
    let value = check_data(row, value)?;
    let slot = eng.plugin_data_mut().and_then(|d| d.rules.get_mut(id));
    *slot.ok_or(NO_DATA)? = pack(&value);
    Ok(queued(0, 0, RULES_BASE + id, &value))
}

use std::sync::OnceLock;

use crate::actions::{Action, Value, MAX_TEXT};
use crate::surface::{EngineApi, EntVars};

/// The largest size of a number or of a vector component.
const MAX_NUMBER: f64 = 1.0e9;

// The values of common/const.h that the rules below look at.
const SOLID_BSP: u8 = 4;
const MOVETYPE_PUSH: u8 = 7;
const MOVETYPE_PUSHSTEP: u8 = 13;
/// Walk: the physics moves only a player by it and panics on any other entity with it.
const MOVETYPE_WALK: i32 = 3;
/// The movetypes a write may set: every one SV_Physics takes, less the two pushers,
/// and walk for a player.
const MOVETYPES: [i32; 10] = [0, 3, 4, 5, 6, 8, 9, 10, 11, 12];

/// The type of a field. An entity is an `Int`, -1 for none.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Num,
    Int,
    Vec3,
    Text,
    Ent,
}

/// What a write does or checks besides the range of the row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rule {
    None,
    /// The entity is linked at its new place (pfnSetOrigin).
    Origin,
    /// The hull is set and linked (pfnSetSize); mins stay at or under maxs.
    Size,
    /// A precached model (pfnSetModel); not for a player.
    Model,
    /// A precached model, or none.
    Viewmodel,
    /// A player's client also takes the angles of its view.
    Angles,
    /// The entity is linked again; a map brush keeps its solid.
    Solid,
    /// A movetype the physics knows; a map brush or a pusher keeps its own.
    Movetype,
    /// 1 or more, so that dying stays the game's step.
    Health,
    /// A player's new score is told to the clients.
    Score,
}

/// One row of `gamedata.toml`.
pub struct Field {
    pub name: &'static str,
    pub kind: Kind,
    /// Why the field cannot be written.
    pub read_only: Option<&'static str>,
    pub min: f64,
    pub max: f64,
    /// The only bits a write may change.
    pub mask: Option<i32>,
    pub rule: Rule,
    get: fn(&EntVars) -> Value,
    /// The text of a text row, borrowed.
    text: fn(&EntVars) -> Option<&str>,
    put: fn(&mut EntVars, Value),
}

/// The integer types of the entvars as plugins see them: a 32-bit int.
trait IntField {
    fn to_int(&self) -> i32;
    fn put(&mut self, x: i32);
}

macro_rules! int_field {
    ($($t:ty),*) => {$(
        impl IntField for $t {
            fn to_int(&self) -> i32 {
                *self as i32
            }
            // The row's range keeps a narrow field's value in its type.
            fn put(&mut self, x: i32) {
                *self = x as $t;
            }
        }
    )*};
}

int_field!(i32, u32, u16, u8);

include!(concat!(env!("OUT_DIR"), "/gamedata_gen.rs"));

fn wrong_type(id: usize) -> String {
    format!("{} has another type", FIELDS[id].name)
}

fn row(id: usize) -> Result<&'static Field, String> {
    FIELDS
        .get(id)
        .ok_or_else(|| format!("there is no field {id}"))
}

fn vars(eng: &dyn EngineApi, e: u16) -> Result<&EntVars, String> {
    eng.ent(e).ok_or_else(|| format!("there is no entity {e}"))
}

/// Field `id` of entity `e`.
pub fn get(eng: &dyn EngineApi, e: u16, id: usize) -> Result<Value, String> {
    if id >= PLAYER_BASE {
        let (s, i, row) = subject(eng, e, id)?;
        let bits = s.values.get(i);
        let bits = bits.ok_or_else(|| format!("{}: {NO_DATA}", row.name))?;
        if row.kind == Kind::Text {
            let text = s.texts.get(*bits as usize);
            let text = text.ok_or_else(|| format!("{}: {NO_DATA}", row.name))?;
            return Ok(Value::Text(text.clone()));
        }
        return Ok(unpack(row, *bits));
    }
    let field = row(id)?;
    Ok((field.get)(vars(eng, e)?))
}

/// The words of player or weapon row `id` of the live subject at `e`, without a message
/// for what is missing.
fn quick(eng: &dyn EngineApi, e: u16, id: usize) -> Option<(&Subject, u32)> {
    let data = eng.plugin_data()?;
    let (list, i) = match id.checked_sub(WEAPON_BASE) {
        Some(i) => (&data.weapons, i),
        None => (&data.players, id - PLAYER_BASE),
    };
    let s = list.get(usize::from(e)).filter(|s| s.live)?;
    let same = identity(eng, e, id < WEAPON_BASE) == Some(s.identity);
    same.then_some((s, *s.values.get(i)?))
}

/// Which players [`EngineApi::players`] lists.
pub struct Players {
    /// Alive or not. One without data of the game is not alive.
    pub alive: Option<bool>,
    /// The number of the team.
    pub team: Option<i32>,
    /// Also those who have no data of the game yet.
    pub connecting: bool,
}

/// What [`EngineApi::players`] does. Generic, so that an engine's own reads need no
/// call each.
pub(crate) fn players(
    eng: &(impl EngineApi + ?Sized),
    ask: &Players,
    out: &mut [u8; MAX_CLIENTS],
) -> usize {
    let Some(mut seated) = eng.seated().filter(|_| !ask.connecting) else {
        return players_by_slot(eng, ask, out);
    };
    let data = eng.plugin_data().map_or(&[][..], |data| &data.players);
    let mut count = 0;
    while seated != 0 {
        let p = seated.trailing_zeros() as u16;
        seated &= seated - 1;
        if ask.alive.is_some_and(|alive| lives(eng, p) != alive) {
            continue;
        }
        if ask.team.is_some() && data.get(usize::from(p)).and_then(team_of) != ask.team {
            continue;
        }
        out[count] = p as u8;
        count += 1;
    }
    #[cfg(debug_assertions)]
    {
        let mut slow = [0; MAX_CLIENTS];
        let same = players_by_slot(eng, ask, &mut slow);
        debug_assert_eq!(
            out[..count],
            slow[..same],
            "the noted players are those there"
        );
    }
    count
}

fn lives(eng: &(impl EngineApi + ?Sized), p: u16) -> bool {
    eng.ent(p)
        .is_some_and(|v| v.health > 0.0 && v.deadflag == 0)
}

fn team_of(s: &Subject) -> Option<i32> {
    static TEAM: OnceLock<Option<usize>> = OnceLock::new();
    let team = *TEAM.get_or_init(|| PLAYER.iter().position(|row| row.name == "player_team"));
    s.values.get(team?).map(|bits| *bits as i32)
}

/// [`players`] for an engine that does not note who is there, and with the connecting ones.
fn players_by_slot(
    eng: &(impl EngineApi + ?Sized),
    ask: &Players,
    out: &mut [u8; MAX_CLIENTS],
) -> usize {
    let data = eng.plugin_data().map_or(&[][..], |data| &data.players);
    let mut count = 0;
    let mut slots = eng.max_clients().min(MAX_CLIENTS as u16);
    if !ask.connecting {
        // No player above these has data of the game.
        slots = slots.min(data.len().saturating_sub(1) as u16);
    }
    for p in 1..=slots {
        let subject = data.get(usize::from(p)).filter(|s| s.live);
        if subject.is_none() && !ask.connecting {
            continue;
        }
        let userid = eng.player_userid(p);
        let subject = subject.filter(|s| s.identity == userid && !s.values.is_empty());
        if userid <= 0 || subject.is_none() && !ask.connecting {
            continue;
        }
        if let Some(alive) = ask.alive {
            if (subject.is_some() && lives(eng, p)) != alive {
                continue;
            }
        }
        if ask.team.is_some() && subject.and_then(team_of) != ask.team {
            continue;
        }
        out[count] = p as u8;
        count += 1;
    }
    count
}

/// What a write that [`put_number`] or [`put_vector`] took still needs.
pub enum Put {
    Done,
    /// The game takes the value from this action, which is checked.
    Queue(Action),
}

/// The row of a write that is no more than a value: it runs nothing of the engine and
/// nothing of a plugin, and has only its range to check.
fn plain_row(e: u16, id: usize) -> Option<&'static Field> {
    let plain =
        |f: &&Field| e != 0 && f.rule == Rule::None && f.read_only.is_none() && f.mask.is_none();
    FIELDS.get(id).filter(plain)
}

/// [`set`] of a row that is one number and has no rule. None leaves everything as it was,
/// for [`set`] to do or to refuse.
pub fn put_number(eng: &mut dyn EngineApi, e: u16, id: usize, n: f64) -> Option<Put> {
    let whole = |n: f64| Some(n as i32).filter(|&i| f64::from(i) == n);
    if id >= PLAYER_BASE {
        let (_, i, row) = data_row(id)?;
        if row.read_only.is_some() {
            return None;
        }
        let bits = match row.kind {
            Kind::Num => (n as f32).to_bits(),
            Kind::Int => whole(n)? as u32,
            _ => return None,
        };
        let x = if row.kind == Kind::Num {
            f64::from(n as f32)
        } else {
            n
        };
        if !(row.min..=row.max).contains(&x) {
            return None;
        }
        let identity = quick(eng, e, id)?.0.identity;
        let data = eng.plugin_data_mut()?;
        let list = if id >= WEAPON_BASE {
            &mut data.weapons
        } else {
            &mut data.players
        };
        *list.get_mut(usize::from(e))?.values.get_mut(i)? = bits;
        return Some(Put::Queue(Action::SetData {
            ent: e,
            identity,
            field: id as i32,
            bits: bits as i32,
        }));
    }
    let field = plain_row(e, id)?;
    let value = match field.kind {
        Kind::Num => {
            let x = n as f32;
            let fits = x.is_finite() && (field.min..=field.max).contains(&f64::from(x));
            fits.then_some(Value::Num(x))?
        }
        Kind::Int => {
            let x = whole(n)?;
            let ranged = field.min > -MAX_NUMBER || field.max < MAX_NUMBER;
            (!ranged || (field.min..=field.max).contains(&n)).then_some(Value::Int(x))?
        }
        _ => return None,
    };
    (field.put)(eng.ent_mut(e)?, value);
    Some(Put::Done)
}

/// [`put_number`] of a row that is a vector.
pub fn put_vector(eng: &mut dyn EngineApi, e: u16, id: usize, v: [f32; 3]) -> Option<()> {
    let field = plain_row(e, id).filter(|f| f.kind == Kind::Vec3)?;
    let fits = |c: f32| c.is_finite() && (field.min..=field.max).contains(&f64::from(c));
    if !v.into_iter().all(fits) {
        return None;
    }
    (field.put)(eng.ent_mut(e)?, Value::Vec3(v));
    Some(())
}

/// [`get`] of a row that is one number, None for whatever else [`get`] answers.
pub fn get_number(eng: &dyn EngineApi, e: u16, id: usize) -> Option<f64> {
    if id < PLAYER_BASE {
        return match (FIELDS.get(id)?.get)(eng.ent(e)?) {
            Value::Num(n) => Some(f64::from(n)),
            Value::Int(n) => Some(f64::from(n)),
            _ => None,
        };
    }
    let (_, _, row) = data_row(id)?;
    let (_, bits) = quick(eng, e, id)?;
    match row.kind {
        Kind::Num => Some(f64::from(f32::from_bits(bits))),
        Kind::Text => None,
        _ => Some(f64::from(bits as i32)),
    }
}

/// [`get`] of a row that is a vector.
pub fn get_vector(eng: &dyn EngineApi, e: u16, id: usize) -> Option<[f32; 3]> {
    match (FIELDS.get(id)?.get)(eng.ent(e)?) {
        Value::Vec3(v) => Some(v),
        _ => None,
    }
}

/// [`get`] of a row that is a text, borrowed.
pub fn get_text(eng: &dyn EngineApi, e: u16, id: usize) -> Option<&str> {
    if id < PLAYER_BASE {
        return (FIELDS.get(id)?.text)(eng.ent(e)?);
    }
    let (_, _, row) = data_row(id)?;
    let (s, bits) = quick(eng, e, id)?;
    if row.kind != Kind::Text {
        return None;
    }
    s.texts.get(bits as usize).map(String::as_str)
}

/// The value in the field's type, or why the row refuses it for entity `e`.
fn checked(
    eng: &mut dyn EngineApi,
    e: u16,
    field: &Field,
    value: Value,
) -> Result<Value, &'static str> {
    let fits = |x: f64| x.is_finite() && x >= field.min && x <= field.max;
    const RANGE: &str = "the value is out of range";
    let value = match (field.kind, value) {
        (Kind::Num, Value::Int(n)) => Value::Num(n as f32),
        (Kind::Num, v @ Value::Num(_))
        | (Kind::Int | Kind::Ent, v @ Value::Int(_))
        | (Kind::Vec3, v @ Value::Vec3(_))
        | (Kind::Text, v @ Value::Text(_)) => v,
        _ => return Err("the value has the wrong type"),
    };
    let old = eng.ent(e).ok_or("the entity is gone")?;
    match &value {
        Value::Num(x) if !fits(f64::from(*x)) => return Err(RANGE),
        Value::Vec3(x) if !x.iter().all(|&c| fits(f64::from(c))) => return Err(RANGE),
        Value::Int(x) if field.kind == Kind::Ent => {
            let none = *x == -1;
            if !none && u16::try_from(*x).map_or(true, |x| eng.ent(x).is_none()) {
                return Err("there is no such entity");
            }
        }
        Value::Int(x) => {
            // Any int fits a row without a range of its own.
            let ranged = field.min > -MAX_NUMBER || field.max < MAX_NUMBER;
            if ranged && !fits(f64::from(*x)) {
                return Err(RANGE);
            }
            if let Some(mask) = field.mask {
                let Value::Int(now) = (field.get)(old) else {
                    return Err("the value has the wrong type");
                };
                if (now ^ *x) & !mask != 0 {
                    return Err("only some bits of this field can be changed");
                }
            }
        }
        Value::Text(x) if x.len() > MAX_TEXT || x.contains('\0') => {
            return Err("a text of at most 1024 bytes with no NUL is expected")
        }
        _ => {}
    }
    let player = e <= eng.max_clients();
    let brush = old.solid == SOLID_BSP
        || old.movetype == MOVETYPE_PUSH
        || old.movetype == MOVETYPE_PUSHSTEP;
    match (field.rule, &value) {
        (Rule::Size, Value::Vec3(x)) => {
            let ordered = if field.name == "mins" {
                x.iter().zip(old.maxs).all(|(&min, max)| min <= max)
            } else {
                x.iter().zip(old.mins).all(|(&max, min)| min <= max)
            };
            if !ordered {
                return Err("mins cannot pass maxs");
            }
        }
        (Rule::Model, Value::Text(x)) => {
            if player {
                return Err("a player's looks are set with set_player_model");
            }
            if eng.model_index(x) == 0 {
                return Err("the model is not precached");
            }
        }
        (Rule::Viewmodel, Value::Text(x)) if !x.is_empty() && eng.model_index(x) == 0 => {
            return Err("the model is not precached")
        }
        (Rule::Solid, _) if brush => return Err("a map brush keeps its solid"),
        (Rule::Movetype, Value::Int(x)) => {
            if brush {
                return Err("a map brush keeps its movetype");
            }
            if !MOVETYPES.contains(x) {
                return Err("movetype: 0, 3 to 6 or 8 to 12 is expected");
            }
            if *x == MOVETYPE_WALK && !player {
                return Err("only a player walks");
            }
        }
        _ => {}
    }
    Ok(value)
}

/// Writes field `id` of entity `e`: an entity field at once, the data of a player or a
/// weapon by the action it answers, which the caller runs. The world cannot be written.
pub fn set(
    eng: &mut dyn EngineApi,
    e: u16,
    id: usize,
    value: Value,
) -> Result<Option<Action>, String> {
    if id >= PLAYER_BASE {
        let (s, i, row) = subject(eng, e, id)?;
        let identity = s.identity;
        let value = check_data(row, value)?;
        let data = eng.plugin_data_mut().ok_or(NO_DATA)?;
        let list = if id >= WEAPON_BASE {
            &mut data.weapons
        } else {
            &mut data.players
        };
        let slot = list
            .get_mut(usize::from(e))
            .and_then(|s| s.values.get_mut(i));
        *slot.ok_or(NO_DATA)? = pack(&value);
        return Ok(Some(queued(e, identity, id, &value)));
    }
    let field = row(id)?;
    let name = field.name;
    if let Some(why) = field.read_only {
        return Err(format!("{name} is read only: {why}"));
    }
    if e == 0 {
        return Err("the world cannot be changed".to_string());
    }
    vars(eng, e)?;
    let value = checked(eng, e, field, value).map_err(|why| format!("{name}: {why}"))?;
    match (field.rule, value) {
        (Rule::Origin, Value::Vec3(x)) => eng.set_origin(e, x),
        (Rule::Model, Value::Text(x)) => eng.set_model(e, &x),
        (rule, value) => {
            let player = e <= eng.max_clients();
            let v = eng.ent_mut(e).ok_or("the entity is gone")?;
            (field.put)(v, value);
            match rule {
                Rule::Size => {
                    let (mins, maxs) = (v.mins, v.maxs);
                    eng.set_size(e, mins, maxs);
                }
                Rule::Solid => {
                    let origin = v.origin;
                    eng.set_origin(e, origin);
                }
                // A client takes the angles of its view from v_angle with fixangle set.
                Rule::Angles if player => (v.v_angle, v.fixangle) = (v.angles, 1),
                // The scoreboard of every client takes the new frags.
                Rule::Score if player => {
                    let identity = eng.player_userid(e);
                    return Ok(Some(queued(e, identity, id, &Value::Int(0))));
                }
                _ => {}
            }
        }
    }
    Ok(None)
}
