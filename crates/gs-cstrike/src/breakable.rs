//! func_breakable: its spawn, its Use, its TakeDamage and Die, the sounds of each, and the
//! TE_BREAKMODEL that shows its pieces.

use gs_hooks::surface::{AlertType, EngineApi, EntField, EntVars, MsgDest, TraceResult};
use gs_proto::text::Text as _;

use crate::combat::blood::{ricochet, sparks};

use crate::actors::Actors;
use crate::bots::events::event;
use crate::consts::{
    ATTN_NORM, CHAN_BODY, CHAN_VOICE, DAMAGE_NO, DAMAGE_YES, DEAD_DEAD, DEAD_NO, DMG_CLUB,
    DMG_CRUSH, DMG_POISON, DMG_SLASH, EF_NODRAW, FL_CLIENT, FL_ONGROUND, FL_WORLDBRUSH,
    MOVETYPE_PUSH, PITCH_NORM, RENDER_NORMAL, SF_NORESPAWN, SOLID_BSP, SOLID_NOT, SVC_TEMPENTITY,
    TE_BREAKMODEL,
};
use crate::decal::coord;
use crate::entity::GameState;
use crate::entvars::atoi;
use crate::explode;
use crate::factory::{self, Keys};
use crate::fire;
use crate::kind::{Kind, UseType};
use crate::movers::bmodel_origin;
use crate::pathtrack::unit;
use crate::plus;
use crate::trigger::{self, last_value};

/// SF_BREAK_TRIGGER_ONLY: only a trigger breaks it.
const SF_BREAK_TRIGGER_ONLY: i32 = 1 << 0;
/// SF_BREAK_TOUCH: a player who runs into it fast enough breaks it.
const SF_BREAK_TOUCH: i32 = 1 << 1;
/// SF_BREAK_PRESSURE: a player who stands on it breaks it.
const SF_BREAK_PRESSURE: i32 = 1 << 2;
/// SF_BREAK_CROWBAR: a client's crowbar breaks it at once.
const SF_BREAK_CROWBAR: i32 = 1 << 8;

/// The BREAK_* flags of TE_BREAKMODEL.
const BREAK_GLASS: u8 = 0x01;
const BREAK_METAL: u8 = 0x02;
const BREAK_FLESH: u8 = 0x04;
const BREAK_WOOD: u8 = 0x08;
const BREAK_CONCRETE: u8 = 0x40;

/// CBreakable::m_pszSpawnObjects (32 entries). Index 0 is no object, and a `spawnobject` key
/// outside 1 to 31 leaves the breakable without one.
const SPAWN_OBJECTS: [&str; 32] = [
    "",
    "item_battery",
    "item_healthkit",
    "weapon_9mmhandgun",
    "ammo_9mmclip",
    "weapon_9mmAR",
    "ammo_9mmAR",
    "ammo_ARgrenades",
    "weapon_shotgun",
    "ammo_buckshot",
    "weapon_crossbow",
    "ammo_crossbow",
    "weapon_357",
    "ammo_357",
    "weapon_rpg",
    "ammo_rpgclip",
    "ammo_gaussclip",
    "weapon_handgrenade",
    "weapon_tripmine",
    "weapon_satchel",
    "weapon_snark",
    "weapon_hornetgun",
    "weapon_usp",
    "weapon_glock18",
    "weapon_awp",
    "weapon_mp5n",
    "weapon_m249",
    "weapon_m3",
    "weapon_m4a1",
    "weapon_tmp",
    "weapon_g3sg1",
    "weapon_flashbang",
];

/// The sound lists of the materials.
const WOOD_SOUNDS: [&str; 3] = ["debris/wood1.wav", "debris/wood2.wav", "debris/wood3.wav"];
const FLESH_SOUNDS: [&str; 6] = [
    "debris/flesh1.wav",
    "debris/flesh2.wav",
    "debris/flesh3.wav",
    "debris/flesh5.wav",
    "debris/flesh6.wav",
    "debris/flesh7.wav",
];
const METAL_SOUNDS: [&str; 3] = [
    "debris/metal1.wav",
    "debris/metal2.wav",
    "debris/metal3.wav",
];
const CONCRETE_SOUNDS: [&str; 3] = [
    "debris/concrete1.wav",
    "debris/concrete2.wav",
    "debris/concrete3.wav",
];
/// The metal samples in the order DamageSound has them.
const METAL_DAMAGE_SOUNDS: [&str; 3] = [
    "debris/metal1.wav",
    "debris/metal3.wav",
    "debris/metal2.wav",
];
const GLASS_SOUNDS: [&str; 3] = [
    "debris/glass1.wav",
    "debris/glass2.wav",
    "debris/glass3.wav",
];

/// Materials. The default of a breakable with no `material` key is glass: its entity is zeroed when
/// it is made.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Material {
    Glass,
    Wood,
    Metal,
    Flesh,
    CinderBlock,
    CeilingTile,
    Computer,
    UnbreakableGlass,
    Rocks,
    None,
}

impl Material {
    /// The `material` key, CBreakable::KeyValue: a value outside the enum is wood.
    pub(crate) fn from_key(value: i32) -> Material {
        match value {
            0 => Material::Glass,
            1 => Material::Wood,
            2 => Material::Metal,
            3 => Material::Flesh,
            4 => Material::CinderBlock,
            5 => Material::CeilingTile,
            6 => Material::Computer,
            7 => Material::UnbreakableGlass,
            8 => Material::Rocks,
            9 => Material::None,
            _ => Material::Wood,
        }
    }

    /// Unbreakable glass is not.
    fn is_breakable(self) -> bool {
        self != Material::UnbreakableGlass
    }
}

/// The material CBreakable::KeyValue leaves in the inherited field: each `material` key writes it
/// again, so the last one stays, and without a key it is the zero of the fresh object, glass.
/// CPushable has the same field even when SF_PUSH_BREAKABLE is clear, so both spawns use this.
pub(crate) fn material_from_keys(keys: &Keys) -> Material {
    last_value(keys, "material").map_or(Material::Glass, |v| Material::from_key(atoi(v)))
}

/// The state of a breakable that its functions read after the spawn.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Breakable {
    material: Material,
    /// `explosion` "directed": the pieces fly along the attack direction.
    directed: bool,
    /// m_angle: the yaw the map gave it, which Spawn zeroes and Use restores.
    angle: f32,
    /// m_flHealth: the health the map gave it, which Restart puts back.
    health: f32,
    /// m_idShard: the model index of the gib, or 0 for none.
    shard_model: u32,
    /// m_iszSpawnObject: the class Die creates, if the map gave one.
    spawn_object: Option<&'static str>,
    /// m_pfnTouch is BreakTouch, not null.
    touch: bool,
    /// m_pfnThink is Die: a player stands on it, and it is about to break.
    giving_way: bool,
}

/// The keys are read here: the last one of a name counts, and a `spawnobject` outside the
/// table changes nothing. The entity's own keys (the model, the
/// takedamage and render keys) are applied before this.
pub(crate) fn func_breakable_spawn(
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    keys: &Keys,
) -> bool {
    let material = material_from_keys(keys);
    let directed =
        last_value(keys, "explosion").is_some_and(|v| v.eq_ignore_ascii_case("directed"));
    let spawn_object = keys
        .iter()
        .rev()
        .filter(|(k, _)| k == "spawnobject")
        .filter_map(|(_, v)| usize::try_from(atoi(v)).ok())
        .find(|object| (1..SPAWN_OBJECTS.len()).contains(object))
        .map(|object| SPAWN_OBJECTS[object]);
    let gib_model = last_value(keys, "gibmodel");
    let shard_model = precache(eng, material, gib_model, spawn_object);

    let trigger_only = eng
        .ent(ent)
        .is_some_and(|v| v.spawnflags & SF_BREAK_TRIGGER_ONLY != 0);
    let model = eng.ent(ent).map(|v| v.model.clone()).unwrap_or_default();
    let angle = eng.ent(ent).map_or(0.0, |v| v.angles[1]);
    let health = eng.ent(ent).map_or(0.0, |v| v.health);
    if let Some(v) = eng.ent_mut(ent) {
        v.takedamage = if trigger_only { DAMAGE_NO } else { DAMAGE_YES };
        v.solid = SOLID_BSP;
        v.movetype = MOVETYPE_PUSH;
        v.angles[1] = 0.0;
        // The glass that can take decals is told to the client by its class.
        if material == Material::Glass {
            v.playerclass = 1;
        }
        // Unbreakable glass that is not a plain render blocks every trace.
        if !material.is_breakable() && v.rendermode != RENDER_NORMAL {
            v.flags |= FL_WORLDBRUSH;
        }
    }
    eng.set_model(ent, &model);
    // `explodemagnitude` sets pev->impulse.
    if let Some(magnitude) = last_value(keys, "explodemagnitude").map(atoi) {
        if let Some(v) = eng.ent_mut(ent) {
            v.impulse = magnitude;
        }
    }
    state.set_kind(ent, Kind::Breakable);
    state.breakables.insert(
        ent,
        Breakable {
            material,
            directed,
            angle,
            health,
            shard_model,
            spawn_object,
            touch: !trigger_only,
            giving_way: false,
        },
    );
    state.delays.insert(ent, trigger::delay_fields(keys));
    true
}

/// The callers that precache go through the list in its order.
pub(crate) fn material_sounds(material: Material) -> &'static [&'static str] {
    match material {
        Material::Glass | Material::Computer | Material::UnbreakableGlass => &GLASS_SOUNDS,
        Material::Wood => &WOOD_SOUNDS,
        Material::Metal => &METAL_SOUNDS,
        Material::Flesh => &FLESH_SOUNDS,
        Material::CinderBlock | Material::Rocks => &CONCRETE_SOUNDS,
        Material::CeilingTile | Material::None => &[],
    }
}

/// One of the material's sounds. A material with none draws nothing.
pub(crate) fn material_sound_random(
    eng: &mut dyn EngineApi,
    ent: u16,
    material: Material,
    volume: f32,
) {
    let sounds = material_sounds(material);
    if !sounds.is_empty() {
        let pick = eng.random_long(0, sounds.len() as i32 - 1) as usize;
        eng.emit_sound(ent, CHAN_BODY, sounds[pick], volume, 1.0, 0, PITCH_NORM);
    }
}

/// The sounds of the breakage come in the original's order, then the sounds of the material list,
/// then the gib model, then what the spawnobject needs. Returns the gib's model index, 0 for none.
fn precache(
    eng: &mut dyn EngineApi,
    material: Material,
    gib: Option<&str>,
    spawn_object: Option<&str>,
) -> u32 {
    let (default_gib, own_sounds): (Option<&str>, &[&str]) = match material {
        Material::Wood => (
            Some("models/woodgibs.mdl"),
            &["debris/bustcrate1.wav", "debris/bustcrate2.wav"],
        ),
        Material::Flesh => (
            Some("models/fleshgibs.mdl"),
            &["debris/bustflesh1.wav", "debris/bustflesh2.wav"],
        ),
        Material::Computer => (
            Some("models/computergibs.mdl"),
            &[
                "buttons/spark5.wav",
                "buttons/spark6.wav",
                "debris/bustmetal1.wav",
                "debris/bustmetal2.wav",
            ],
        ),
        Material::Glass | Material::UnbreakableGlass => (
            Some("models/glassgibs.mdl"),
            &["debris/bustglass1.wav", "debris/bustglass2.wav"],
        ),
        Material::Metal => (
            Some("models/metalplategibs.mdl"),
            &["debris/bustmetal1.wav", "debris/bustmetal2.wav"],
        ),
        Material::CinderBlock => (
            Some("models/cindergibs.mdl"),
            &["debris/bustconcrete1.wav", "debris/bustconcrete2.wav"],
        ),
        Material::Rocks => (
            Some("models/rockgibs.mdl"),
            &["debris/bustconcrete1.wav", "debris/bustconcrete2.wav"],
        ),
        Material::CeilingTile => (Some("models/ceilinggibs.mdl"), &["debris/bustceiling.wav"]),
        Material::None => (None, &[]),
    };
    for sound in own_sounds.iter().chain(material_sounds(material)) {
        eng.precache_sound(sound);
    }
    let shard = gib
        .or(default_gib)
        .map_or(0, |model| eng.precache_model(model));
    if let Some(object) = spawn_object {
        precache_spawn_object(eng, object);
    }
    shard
}

/// UTIL_PrecacheOther of a spawnobject. It takes an edict and frees it. The health kit is the only
/// class of the table that W_Precache has not precached already.
fn precache_spawn_object(eng: &mut dyn EngineApi, object: &str) {
    let Some(e) = factory::create_named(eng, object) else {
        let text = format!("NULL Ent in UTIL_PrecacheOther classname `{object}`\n");
        eng.alert_message(AlertType::Console, &text.raw());
        return;
    };
    if object == "item_healthkit" {
        crate::items::precache_healthkit(eng);
    }
    eng.remove_entity(e);
}

/// The breakable is broken in the direction of its angle.
pub(crate) fn breakable_use(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
) {
    let Some(breakable) = state.breakables.get(&ent) else {
        return;
    };
    if !breakable.material.is_breakable() {
        return;
    }
    let angle = breakable.angle;
    if let Some(v) = eng.ent_mut(ent) {
        v.angles[1] = angle;
    }
    let angles = eng.ent(ent).map_or([0.0; 3], |v| v.angles);
    state.attack_dir = crate::make_vectors(angles)[0];
    die(state, actors, eng, ent);
}

/// A grenade breaks one that is not drawn as a plain brush, whatever it is made of. A player
/// breaks one by running into it or, after its delay, by standing on it, as its flags allow.
pub(crate) fn break_touch(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    other: u16,
) {
    let Some(breakable) = state.breakables.get(&ent) else {
        return;
    };
    if !breakable.touch {
        return;
    }
    let angle = breakable.angle;
    let is_player = crate::questions::asked_player(actors.hooks, eng, other);
    if !is_player || !breakable.material.is_breakable() {
        let plain = eng.ent(ent).is_none_or(|v| v.rendermode == RENDER_NORMAL);
        let grenade = eng.ent(other).is_some_and(|v| v.classname == "grenade");
        if plain || !grenade {
            return;
        }
        let Some(v) = eng.ent_mut(ent) else {
            return;
        };
        v.angles[1] = angle;
        state.attack_dir = crate::make_vectors(v.angles)[0];
        die(state, actors, eng, ent);
    }

    let Some((flags, health)) = eng.ent(ent).map(|v| (v.spawnflags, v.health)) else {
        return;
    };
    let Some(velocity) = eng.ent(other).map(|v| v.velocity) else {
        return;
    };
    if flags & SF_BREAK_TOUCH != 0 {
        let damage = (crate::toggle::length_f64(velocity) * f64::from(0.01_f32)) as f32;
        if damage >= health {
            set_touch(state, ent, false);
            crate::combat::multidamage::take_damage(
                state, actors, eng, ent, other, other, damage, DMG_CRUSH,
            );
            crate::combat::multidamage::take_damage(
                state,
                actors,
                eng,
                other,
                ent,
                ent,
                damage / 4.0,
                DMG_SLASH,
            );
        }
    }

    let top = eng.ent(ent).map_or(0.0, |v| f64::from(v.maxs[2]) - 2.0);
    let stands = eng
        .ent(other)
        .is_some_and(|v| f64::from(v.absmin[2]) >= top);
    if flags & SF_BREAK_PRESSURE != 0 && stands {
        damage_sound(state, eng, ent);
        if let Some(breakable) = state.breakables.get_mut(&ent) {
            breakable.giving_way = true;
            breakable.touch = false;
        }
        state.removing.remove(&ent);
        think_after_delay(state, eng, ent);
    }
}

fn set_touch(state: &mut GameState, ent: u16, touch: bool) {
    if let Some(breakable) = state.breakables.get_mut(&ent) {
        breakable.touch = touch;
    }
}

/// `pev->nextthink = pev->ltime + m_flDelay`, where a delay of 0 becomes 0.1 for good.
fn think_after_delay(state: &mut GameState, eng: &mut dyn EngineApi, ent: u16) {
    let delay = match state.delays.get_mut(&ent) {
        Some(d) => {
            if d.delay == 0.0 {
                d.delay = 0.1;
            }
            d.delay
        }
        None => 0.1,
    };
    if let Some(v) = eng.ent_mut(ent) {
        v.nextthink = v.ltime + delay;
    }
}

impl Breakable {
    /// Whether damage can break it.
    pub(crate) fn is_breakable(&self) -> bool {
        self.material.is_breakable()
    }
}

/// The think of a breakable: Die, once a player stood on it.
pub(crate) fn breakable_think(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
) {
    if state.breakables.get(&ent).is_some_and(|b| b.giving_way) {
        die(state, actors, eng, ent);
    }
}

/// The breakable is solid and drawn again, with its map health and its damage back on
/// unless only a trigger breaks it. Its yaw is read back into m_angle and zeroed, as Spawn
/// does. What a breakable of the same spawnobject dropped and nobody took goes 0.1 seconds on.
pub(crate) fn breakable_restart(state: &mut GameState, eng: &mut dyn EngineApi, ent: u16) {
    let Some(breakable) = state.breakables.get_mut(&ent) else {
        return;
    };
    let trigger_only = eng
        .ent(ent)
        .is_some_and(|v| v.spawnflags & SF_BREAK_TRIGGER_ONLY != 0);
    if let Some(v) = eng.ent_mut(ent) {
        v.solid = SOLID_BSP;
        v.movetype = MOVETYPE_PUSH;
        v.deadflag = DEAD_NO;
        v.takedamage = if trigger_only { DAMAGE_NO } else { DAMAGE_YES };
        v.health = breakable.health;
        v.effects &= !EF_NODRAW;
        breakable.angle = v.angles[1];
        v.angles[1] = 0.0;
    }
    breakable.touch = !trigger_only;
    let (material, spawn_object) = (breakable.material, breakable.spawn_object);
    let model = eng.ent(ent).map(|v| v.model.clone()).unwrap_or_default();
    eng.set_model(ent, &model);
    let rendered = eng.ent(ent).is_some_and(|v| v.rendermode != RENDER_NORMAL);
    if !material.is_breakable() && rendered {
        if let Some(v) = eng.ent_mut(ent) {
            v.flags |= FL_WORLDBRUSH;
        }
    }
    let Some(object) = spawn_object else {
        return;
    };
    let at = eng.time() + 0.1;
    let mut last = None;
    while let Some(e) = eng.find_entity_by_string(last, EntField::ClassName, object) {
        last = Some(e);
        let owner = eng.ent(e).and_then(|v| v.owner);
        if owner
            .and_then(|o| eng.ent(o))
            .is_some_and(|o| o.classname == "func_breakable")
        {
            fire::remove_later(state, eng, e, at);
        }
    }
}

/// The inflictor is the entity that hit it and the attacker the one that fired. Returns whether it
/// is still standing, as the original TRUE or FALSE.
#[allow(clippy::too_many_arguments)]
pub(crate) fn take_damage(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    inflictor: u16,
    attacker: u16,
    damage: f32,
    bits: i32,
) -> bool {
    let Some(breakable) = state.breakables.get(&ent) else {
        return false;
    };
    let material = breakable.material;
    let Some(v) = eng.ent(ent) else {
        return false;
    };
    // Everything stays on the x87 stack until the attack direction and the health are stored.
    let mid = bmodel_origin(v);
    let trigger_crowbar = v.spawnflags & SF_BREAK_CROWBAR != 0;
    let health = v.health;
    let inflictor_origin = eng.ent(inflictor).map_or([0.0; 3], |i| i.origin);
    let mut damage = f64::from(damage);
    // A client's crowbar on a crowbar-sensitive breakable breaks it at once.
    if attacker == inflictor
        && eng.ent(attacker).is_some_and(|a| a.flags & FL_CLIENT != 0)
        && trigger_crowbar
        && bits & DMG_CLUB != 0
    {
        damage = f64::from(health);
    }
    if !material.is_breakable() {
        return false;
    }
    // Breakables take double from the crowbar and a tenth of poison.
    if bits & DMG_CLUB != 0 {
        damage *= 2.0;
    }
    if bits & DMG_POISON != 0 {
        damage *= f64::from(0.1_f32);
    }
    state.attack_dir = unit([0, 1, 2].map(|i| f64::from(inflictor_origin[i]) - mid[i]));
    let remaining = plus(health, -damage);
    if let Some(v) = eng.ent_mut(ent) {
        v.health = remaining;
    }
    if remaining <= 0.0 {
        die(state, actors, eng, ent);
        think_after_delay(state, eng, ent);
        return false;
    }
    // A shard noise each time it is hit, unless this hit broke it.
    damage_sound(state, eng, ent);
    true
}

/// It is dead and not drawn, plays the breaking sound, tells the bot manager, shows the pieces,
/// lets go of what stands on it, fires its targets, and creates its spawnobject and its explosion
/// when it has an explosion magnitude. The bots return at once for an entity that is no player, so
/// the EVENT_BREAK_* events reach the plugins' chain and the hostages only.
fn die(state: &mut GameState, actors: &mut Actors<'_>, eng: &mut dyn EngineApi, ent: u16) {
    let Some(breakable) = state.breakables.get(&ent) else {
        return;
    };
    let material = breakable.material;
    let directed = breakable.directed;
    let shard = breakable.shard_model;
    let spawn_object = breakable.spawn_object;
    if let Some(v) = eng.ent_mut(ent) {
        v.takedamage = DAMAGE_NO;
        v.deadflag = DEAD_DEAD;
        v.effects = EF_NODRAW;
    }

    let mut pitch = 95 + eng.random_long(0, 29);
    if pitch > 97 && pitch < 103 {
        pitch = PITCH_NORM;
    }
    let health = eng.ent(ent).map_or(0.0, |v| v.health);
    // the game fixes: the draw, the quotient and the sum stay in an x87 register, so the volume is
    // rounded once (de_dust2 T frame 5470, bustmetal2 3f67b4be).
    let fvol = ((eng.random_float(0.85, 1.0) + f64::from(health.abs()) / 100.0) as f32).min(1.0);

    let (sample, flag, told) = match material {
        Material::CeilingTile => (Some("debris/bustceiling.wav"), 0, None),
        Material::UnbreakableGlass | Material::None => (None, 0, None),
        other => {
            let (pair, flag, told) = match other {
                Material::Glass => (
                    ["debris/bustglass1.wav", "debris/bustglass2.wav"],
                    BREAK_GLASS,
                    event::BREAK_GLASS,
                ),
                Material::Wood => (
                    ["debris/bustcrate1.wav", "debris/bustcrate2.wav"],
                    BREAK_WOOD,
                    event::BREAK_WOOD,
                ),
                Material::Metal | Material::Computer => (
                    ["debris/bustmetal1.wav", "debris/bustmetal2.wav"],
                    BREAK_METAL,
                    event::BREAK_METAL,
                ),
                Material::Flesh => (
                    ["debris/bustflesh1.wav", "debris/bustflesh2.wav"],
                    BREAK_FLESH,
                    event::BREAK_FLESH,
                ),
                _ => (
                    ["debris/bustconcrete1.wav", "debris/bustconcrete2.wav"],
                    BREAK_CONCRETE,
                    event::BREAK_CONCRETE,
                ),
            };
            let pick = eng.random_long(0, 1) as usize;
            (Some(pair[pick]), flag, Some(told))
        }
    };
    if let Some(sample) = sample {
        eng.emit_sound(ent, CHAN_VOICE, sample, fvol, ATTN_NORM, 0, pitch);
    }
    if let Some(told) = told {
        let origin = eng.ent(ent).map_or([0.0; 3], |v| v.origin);
        let hooks = actors.hooks;
        hooks.bot_manager_on_event.dispatch(
            &mut (),
            eng,
            told,
            Some(ent),
            None,
            |_, eng, _, _, _| crate::hostage::hostile_noise(state, actors, eng, origin, 1100.0),
        );
    }

    let Some(v) = eng.ent(ent) else {
        return;
    };
    let velocity = if directed {
        [
            state.attack_dir[0] * 200.0,
            state.attack_dir[1] * 200.0,
            state.attack_dir[2] * 200.0,
        ]
    } else {
        [0.0; 3]
    };
    let spot = [
        v.origin[0] + (v.mins[0] + v.maxs[0]) * 0.5,
        v.origin[1] + (v.mins[1] + v.maxs[1]) * 0.5,
        v.origin[2] + (v.mins[2] + v.maxs[2]) * 0.5,
    ];
    let size = v.size;
    let absmin = v.absmin;
    let absmax = v.absmax;
    let angles = v.angles;
    let impulse = v.impulse;

    let mut body = vec![TE_BREAKMODEL];
    for p in [spot, size, velocity] {
        for c in p {
            body.extend(coord(c));
        }
    }
    body.push(10); // randomization
    body.extend((shard as u16).to_le_bytes());
    body.push(0); // the number of shards: the client decides
    body.push(25); // the duration: 2.5 seconds
    body.push(flag);
    eng.message(MsgDest::Pvs(spot), SVC_TEMPENTITY, &body);

    drop_what_stands_on(state, actors, eng, absmin, absmax);
    crate::bots::before_brush_change(state, actors, eng, ent);
    if let Some(v) = eng.ent_mut(ent) {
        v.solid = SOLID_NOT;
    }
    fire::use_targets(state, actors, eng, ent, None, UseType::Toggle);
    if let Some(breakable) = state.breakables.get_mut(&ent) {
        breakable.giving_way = false;
    }
    state.removing.remove(&ent);
    let ltime = eng.ent(ent).map_or(0.0, |v| v.ltime);
    if let Some(v) = eng.ent_mut(ent) {
        v.nextthink = ltime + 0.1;
    }

    if let Some(object) = spawn_object {
        let origin = eng
            .ent(ent)
            .map_or([0.0; 3], |v| bmodel_origin(v).map(|c| c as f32));
        create_spawn_object(actors.hooks, state, eng, ent, object, origin, angles);
    }
    if impulse > 0 {
        let center = [
            (absmin[0] + absmax[0]) * 0.5,
            (absmin[1] + absmax[1]) * 0.5,
            (absmin[2] + absmax[2]) * 0.5,
        ];
        let center = crate::questions::center(actors.hooks, eng, ent, center);
        explode::explosion_create(state, actors, eng, center, angles, ent, impulse, true);
    }
}

/// The search of CBreakable::Die: everything on the ground in the 8 units over
/// the box, at most 256 of them, is on the ground no more.
fn drop_what_stands_on(
    state: &GameState,
    actors: &Actors<'_>,
    eng: &mut dyn EngineApi,
    absmin: [f32; 3],
    absmax: [f32; 3],
) {
    let mins = [absmin[0], absmin[1], absmax[2]];
    let maxs = [absmax[0], absmax[1], absmax[2] + 8.0];
    let mut left = 256;
    for e in state.with_game_data(actors.players) {
        let Some(v) = eng.ent_mut(e) else {
            continue;
        };
        if v.flags & FL_ONGROUND == 0 || !intersects(v, mins, maxs) {
            continue;
        }
        v.flags &= !FL_ONGROUND;
        v.groundentity = None;
        left -= 1;
        if left == 0 {
            break;
        }
    }
}

pub(crate) fn intersects(v: &EntVars, mins: [f32; 3], maxs: [f32; 3]) -> bool {
    !(0..3).any(|k| mins[k] > v.absmax[k] || maxs[k] < v.absmin[k])
}

/// For the spawnobject of Die, the one class name that comes from the map: an entity where
/// the breakable was, that does not come back once it is taken. A class the game does not
/// have makes none.
fn create_spawn_object(
    hooks: &gs_hooks::CombatHooks,
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    owner: u16,
    object: &str,
    origin: [f32; 3],
    angles: [f32; 3],
) {
    let Some(e) = factory::create_named(eng, object) else {
        eng.alert_message(AlertType::Console, b"NULL Ent in Create!\n");
        return;
    };
    if let Some(v) = eng.ent_mut(e) {
        v.owner = Some(owner);
        v.origin = origin;
        v.angles = angles;
    }
    let keys = [("classname".to_string(), object.to_string())];
    // `create_named` has asked for the constructor.
    if !factory::spawn_as(hooks, state, eng, e, &keys, Some(object)) {
        fire::util_remove(state, eng, e);
    }
    if let Some(v) = eng.ent_mut(e) {
        v.spawnflags |= SF_NORESPAWN;
    }
}

/// A computer sounds like glass.
fn damage_sound(state: &mut GameState, eng: &mut dyn EngineApi, ent: u16) {
    let Some(breakable) = state.breakables.get(&ent) else {
        return;
    };
    let material = breakable.material;
    let pitch = if eng.random_long(0, 2) != 0 {
        PITCH_NORM
    } else {
        95 + eng.random_long(0, 34)
    };
    let fvol = eng.random_float(0.75, 1.0) as f32;
    let list = match material {
        Material::Metal => &METAL_DAMAGE_SOUNDS,
        other => material_sounds(other),
    };
    if !list.is_empty() {
        let pick = eng.random_long(0, list.len() as i32 - 1) as usize;
        eng.emit_sound(ent, CHAN_VOICE, list[pick], fvol, ATTN_NORM, 0, pitch);
    }
}

/// A computer sparks where the
/// bullet ended and unbreakable glass ricochets there, each after a gate draw. CPushable
/// inherits this, including when it is not breakable; its material is in its own row. The base
/// CBaseDelay::TraceAttack is the caller's (combat/trace_attack.rs).
pub(crate) fn trace_attack(
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    tr: &TraceResult,
) {
    let material = state
        .breakables
        .get(&ent)
        .map(|breakable| breakable.material)
        .or_else(|| state.pushables.get(&ent).map(|pushable| pushable.material));
    let Some(material) = material else {
        return;
    };
    if eng.random_long(0, 1) == 0 {
        return;
    }
    match material {
        Material::Computer => {
            sparks(eng, tr.end_pos);
            let volume = eng.random_float(0.7, 1.0) as f32;
            let sample = if eng.random_long(0, 1) == 0 {
                "buttons/spark5.wav"
            } else {
                "buttons/spark6.wav"
            };
            eng.emit_sound(ent, CHAN_VOICE, sample, volume, ATTN_NORM, 0, PITCH_NORM);
        }
        Material::UnbreakableGlass => {
            let scale = eng.random_float(0.5, 1.5) as f32;
            ricochet(eng, tr.end_pos, scale);
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::consts::DMG_BLAST;
    use crate::double::Double;
    use gs_engine::random::EngineRandom;

    #[test]
    fn a_material_key_outside_the_enum_is_wood() {
        assert_eq!(Material::from_key(9), Material::None);
        assert_eq!(Material::from_key(10), Material::Wood);
        assert_eq!(Material::from_key(-1), Material::Wood);
    }

    /// CBreakable::KeyValue writes the field at every `material` key, so the last one of the map
    /// stays.
    #[test]
    fn a_breakable_keeps_its_last_material_key() {
        assert_eq!(
            material_from_keys(&pairs(&[("material", "6"), ("material", "2")])),
            Material::Metal
        );
    }

    /// The object starts as zeroed memory and matGlass is 0.
    #[test]
    fn a_breakable_without_a_material_key_is_glass() {
        assert_eq!(material_from_keys(&pairs(&[])), Material::Glass);
    }

    fn pairs(list: &[(&str, &str)]) -> Vec<(String, String)> {
        list.iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    /// BreakTouch damages through the virtual TakeDamage, so the hook runs.
    #[test]
    fn a_touch_that_breaks_a_crate_runs_the_take_damage_chain() {
        let mut eng = Double::new(16);
        let mut state = GameState::default();
        wood_crate(&mut eng, &mut state);
        state.breakables.get_mut(&9).expect("a breakable").touch = true;
        eng.ent_mut(9).expect("an edict").spawnflags = SF_BREAK_TOUCH;
        let player = eng.ent_mut(1).expect("an edict");
        player.classname = "player".into();
        player.flags |= crate::consts::FL_CLIENT;
        player.velocity = [2000.0, 0.0, 0.0];
        let mut tables = crate::actors::Tables::with_players(&[]);
        tables
            .hooks
            .take_damage
            .on_pre(128, |_, _, _| gs_hooks::Status::Supercede(false));

        break_touch(&mut state, &mut tables.actors(), &mut eng, 9, 1);

        assert_eq!(eng.ent(9).expect("an edict").deadflag, 0);
    }

    fn wood_crate(eng: &mut Double, state: &mut GameState) {
        let v = eng.ent_mut(9).expect("an edict");
        v.classname = "func_breakable".into();
        // The engine's KeyValue of `health` sets the entvars the spawn reads.
        v.health = 10.0;
        func_breakable_spawn(
            state,
            eng,
            9,
            &pairs(&[("material", "1"), ("health", "10"), ("origin", "0 0 0")]),
        );
    }

    /// Die tells TheBots of the break, so the plugins' chain of CBotManager::OnEvent sees
    /// EVENT_BREAK_WOOD (19) with the crate.
    #[test]
    fn a_broken_crate_is_told_to_the_bot_manager() {
        let mut eng = Double::new(16);
        let mut state = GameState::default();
        wood_crate(&mut eng, &mut state);
        let mut tables = crate::actors::Tables::with_players(&[]);
        let log = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let seen = log.clone();
        tables
            .hooks
            .bot_manager_on_event
            .on_pre(128, move |_, _, a| {
                seen.lock()
                    .expect("the log")
                    .push((a.event, a.entity, a.other));
                gs_hooks::Status::Ignored
            });

        take_damage(
            &mut state,
            &mut tables.actors(),
            &mut eng,
            9,
            0,
            0,
            25.0,
            DMG_BLAST,
        );

        assert_eq!(*log.lock().expect("the log"), [(19, Some(9), None)]);
    }

    #[test]
    fn a_wood_crate_breaks_when_its_damage_reaches_its_health() {
        let mut eng = Double::new(16);
        let mut state = GameState::default();
        wood_crate(&mut eng, &mut state);
        eng.sounds.clear();
        eng.sent.clear();

        take_damage(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            9,
            0,
            0,
            25.0,
            DMG_BLAST,
        );

        let e = eng.ent(9).expect("an edict");
        assert_eq!(e.deadflag, DEAD_DEAD);
        assert_eq!(e.takedamage, DAMAGE_NO);
        assert_eq!(e.effects & EF_NODRAW, EF_NODRAW);
        assert!(!eng.sounds.is_empty(), "the break plays a sound");
        let (_, msg_type, body) = eng
            .sent
            .iter()
            .find(|(_, t, _)| *t == SVC_TEMPENTITY)
            .expect("a temporary entity");
        assert_eq!(*msg_type, SVC_TEMPENTITY);
        assert_eq!(body[0], TE_BREAKMODEL);
    }

    /// A spark spawned before a computer is hit shares the engine stream, in the original's order:
    /// env_spark's Spawn draws RANDOM_FLOAT(0, 1.5); then CBreakable::TraceAttack draws
    /// RANDOM_LONG(0, 1), and when that is non-zero, a computer's RANDOM_FLOAT(0.7, 1.0) and
    /// RANDOM_LONG(0, 1).
    #[test]
    fn a_breakable_hit_sees_the_stream_after_the_spark_spawn() {
        let mut eng = Double::new(16);
        let mut state = GameState::default();
        wood_crate(&mut eng, &mut state);
        state.breakables.get_mut(&9).expect("a breakable").material = Material::Computer;
        let spark = pairs(&[("classname", "env_spark"), ("origin", "1 2 3")]);
        assert!(crate::spark::env_spark_spawn(
            &mut state, &mut eng, 1, &spark
        ));

        let mut original = EngineRandom::from_idum(-1);
        let first = original.random_float(0.0, 1.5);
        assert_eq!(
            eng.ent(1).expect("an edict").nextthink,
            crate::plus(0.1, first)
        );

        eng.sounds.clear();
        let tr = TraceResult {
            end_pos: [1.0, 2.0, 3.0],
            ..TraceResult::default()
        };
        trace_attack(&mut state, &mut eng, 9, &tr);
        if original.random_long(0, 1) == 0 {
            assert!(eng.sounds.is_empty(), "no spark without the gate");
        } else {
            let volume = original.random_float(0.7, 1.0);
            let pick = original.random_long(0, 1);
            let (_, _, sample, got, ..) = eng.sounds.last().expect("a spark sound");
            assert_eq!(*got, volume as f32);
            let want = if pick == 0 {
                "buttons/spark5.wav"
            } else {
                "buttons/spark6.wav"
            };
            assert_eq!(sample.as_str(), want);
        }
    }

    /// The unbreakable-glass arm makes the gate draw and then its ricochet scale draw. A gate miss
    /// takes only the former; a hit must take both.
    #[test]
    fn an_unbreakable_glass_ricochet_draws_its_scale() {
        let mut eng = Double::new(16);
        let mut state = GameState::default();
        wood_crate(&mut eng, &mut state);
        state.breakables.get_mut(&9).expect("a breakable").material = Material::UnbreakableGlass;
        let tr = TraceResult {
            end_pos: [1.0, 2.0, 3.0],
            ..TraceResult::default()
        };

        for _ in 0..16 {
            let before = eng.draws;
            trace_attack(&mut state, &mut eng, 9, &tr);
            match eng.draws - before {
                1 => continue,
                2 => return,
                draws => panic!("the glass arm made {draws} draws"),
            }
        }
        panic!("the random gate never reached the ricochet scale draw");
    }

    /// CBreakable::Use breaks along UTIL_MakeVectors' v_forward, the engine's float AngleVectors.
    #[test]
    fn a_used_breakable_breaks_along_the_engine_forward() {
        let mut eng = Double::new(16);
        let mut state = GameState::default();
        wood_crate(&mut eng, &mut state);
        state.breakables.get_mut(&9).expect("a breakable").angle = 0.0685;
        eng.ent_mut(9).expect("an edict").angles = [-56.345, 0.0, 0.0];

        breakable_use(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            9,
        );

        assert_eq!(
            state.attack_dir.map(f32::to_bits),
            [0x3f0ddf6c, 0x3a2dafd9, 0x3f55177d]
        );
    }

    /// CleanUpMap's restart of every kept entity.
    fn restart_map(state: &mut GameState, eng: &mut Double) {
        crate::multiplay::cleanup::clean_up_map(
            state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            eng,
            0,
        );
    }

    #[test]
    fn a_broken_breakable_is_solid_drawn_and_breakable_again_after_the_round_restart() {
        let mut eng = Double::new(16);
        let mut state = GameState::default();
        wood_crate(&mut eng, &mut state);
        take_damage(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            9,
            0,
            0,
            25.0,
            DMG_BLAST,
        );
        assert_eq!(eng.ent(9).expect("an edict").effects & EF_NODRAW, EF_NODRAW);

        restart_map(&mut state, &mut eng);

        let e = eng.ent(9).expect("an edict");
        assert_eq!(e.solid, SOLID_BSP);
        assert_eq!(e.deadflag, DEAD_NO);
        assert_eq!(e.effects & EF_NODRAW, 0);
        assert_eq!(e.health, 10.0, "the map health is back");
        assert_eq!(e.takedamage, DAMAGE_YES);
        take_damage(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            9,
            0,
            0,
            3.0,
            DMG_BLAST,
        );
        assert_eq!(eng.ent(9).expect("an edict").health, 7.0);
    }

    #[test]
    fn a_trigger_only_breakable_takes_no_damage_after_the_round_restart() {
        let mut eng = Double::new(16);
        let mut state = GameState::default();
        eng.ent_mut(10).expect("an edict").classname = "func_breakable".into();
        let v = eng.ent_mut(10).expect("an edict");
        v.spawnflags = SF_BREAK_TRIGGER_ONLY;
        v.health = 10.0;
        let keys = pairs(&[("material", "1"), ("health", "10"), ("origin", "0 0 0")]);
        func_breakable_spawn(&mut state, &mut eng, 10, &keys);
        take_damage(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            10,
            0,
            0,
            25.0,
            DMG_BLAST,
        );

        restart_map(&mut state, &mut eng);

        let e = eng.ent(10).expect("an edict");
        assert_eq!(e.takedamage, DAMAGE_NO);
        assert_eq!(e.effects & EF_NODRAW, 0);
    }

    /// The middle of the box, the direction and the damage stay unrounded until the attack
    /// direction and the health are stored.
    #[test]
    fn a_hit_rounds_the_direction_and_the_health_once() {
        let mut eng = Double::new(16);
        let mut state = GameState::default();
        wood_crate(&mut eng, &mut state);
        let v = eng.ent_mut(9).expect("an edict");
        v.absmin = [-24.36, -247.41, 139.32];
        v.size = [48.61, 80.41, 77.67];
        v.health = 17.86;
        eng.ent_mut(3).expect("an edict").origin = [-61.5, 75.25, 71.75];
        take_damage(
            &mut state,
            &mut crate::actors::Tables::with_players(&[]).actors(),
            &mut eng,
            9,
            3,
            0,
            28.76,
            DMG_CLUB | DMG_POISON,
        );
        assert_eq!(
            state.attack_dir.map(f32::to_bits),
            [0xbe4c_44ed, 0x3f6a_c003, 0xbeb0_de20]
        );
        let health = eng.ent(9).expect("an edict").health;
        assert_eq!(health.to_bits(), 0x4141_ba5f);
    }
}
