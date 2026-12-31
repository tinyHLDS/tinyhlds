//! The two map classes beside the player: player_weaponstrip (CStripWeapons), which takes the items
//! of the player who uses it, all or those that its keys do not keep, and monster_hevsuit_dead
//! (CDeadHEV), a corpse in the HEV suit.

use crate::questions;
use gs_hooks::surface::EngineApi;
use gs_studio::Model;

use crate::actors::Actors;
use crate::combat::damage::is_player;
use crate::consts::{
    ATTN_NORM, CHAN_WEAPON, DAMAGE_NO, DAMAGE_YES, DEAD_DEAD, DMG_BLAST, DMG_CLUB, DMG_CRUSH,
    DMG_FALL, DMG_SONIC, EF_NODRAW, EF_NOINTERP, MOVETYPE_NONE, MOVETYPE_TOSS, PITCH_NORM,
    RENDER_NORMAL, RENDER_TRANS_TEXTURE, SOLID_BBOX, SOLID_NOT, VOL_NORM,
};
use crate::entity::GameState;
use crate::factory::Keys;
use crate::kind::Kind;
use crate::player::anim::{lookup_sequence, reset_sequence_info, Anim};
use crate::trigger::last_value;
use crate::weapons::inventory::{remove_all_items, remove_player_item_ex};

/// EF_BRIGHTFIELD.
const EF_BRIGHTFIELD: i32 = 1 << 0;
/// The poses of a dead HEV suit, CDeadHEV::m_szPoses.
const POSES: [&str; 4] = ["deadback", "deadsitting", "deadstomach", "deadtable"];

/// The keys of a player_weaponstrip that keep a slot, and the slot. The last one is
/// ALL_OTHER_ITEMS.
const KEEP_KEYS: [(&str, usize); 6] = [
    ("primary", 1),
    ("secondary", 2),
    ("knife", 3),
    ("grenade", 4),
    ("bomb", 5),
    ("items", ALL_OTHER_ITEMS),
];
const ALL_OTHER_ITEMS: usize = 6;

/// What the keys of a player_weaponstrip say (CStripWeapons).
#[derive(Debug, Default)]
pub(crate) struct Strip {
    /// m_bitsIgnoreSlots: a bit for each slot to keep.
    keep: u32,
    /// m_iszSpecialItem: the item that goes in any case.
    special: Option<String>,
}

/// The spawn of a player_weaponstrip.
pub(crate) fn player_weaponstrip_spawn(
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    keys: &Keys,
) -> bool {
    game.set_kind(ent, Kind::PlayerWeaponStrip);
    let mut strip = Strip {
        keep: 0,
        special: last_value(keys, "special").map(str::to_string),
    };
    for (key, value) in keys {
        let slot = KEEP_KEYS.iter().find(|(name, _)| name == key);
        if let Some((_, slot)) = slot.filter(|_| crate::entvars::atoi(value) > 0) {
            strip.keep |= 1 << slot;
        }
    }
    if strip.keep != 0 || strip.special.is_some() {
        game.strips.insert(ent, strip);
    }
    if let Some(v) = eng.ent_mut(ent) {
        v.solid = SOLID_NOT;
    }
    true
}

/// Without keys a player activator loses all its items but the suit. With them the special item
/// goes first, then the slots that no key keeps. In training the missing activator falls back to
/// player 1. Of the slot table only one question is left: whether the special item is a grenade.
pub(crate) fn strip_use(
    game: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    ent: u16,
    activator: Option<u16>,
) {
    let activator = activator
        .filter(|&a| is_player(eng, actors, a))
        .or_else(|| (!actors.rules.is_deathmatch()).then_some(1))
        .filter(|&a| is_player(eng, actors, a));
    let Some(activator) = activator else {
        return;
    };
    let Some(Strip { keep, special }) = game.strips.get(&ent) else {
        remove_all_items(game, actors, eng, activator, false);
        return;
    };
    let keep = *keep;
    if let Some(name) = special.clone() {
        let grenade = ["hegrenade", "flashbang", "smokegrenade"]
            .iter()
            .any(|kind| name.eq_ignore_ascii_case(&format!("weapon_{kind}")));
        remove_player_item_ex(game, actors, eng, activator, &name, grenade);
    }
    for slot in (1..=ALL_OTHER_ITEMS).filter(|slot| keep & (1 << slot) == 0) {
        if slot == ALL_OTHER_ITEMS {
            for name in [
                "item_longjump",
                "item_assaultsuit",
                "item_kevlar",
                "item_thighpack",
                "weapon_shield",
            ] {
                remove_player_item_ex(game, actors, eng, activator, name, false);
            }
            continue;
        }
        let mut next = (actors.players.get(&activator)).and_then(|p| p.items[slot]);
        while let Some(item) = next {
            next = game.weapons.get(item).and_then(|w| w.next);
            let name = eng.ent(item).map_or(String::new(), |v| v.classname.clone());
            let grenade = game
                .weapons
                .get(item)
                .is_some_and(|w| questions::item_slot(actors.hooks, eng, game, item, w.id) == 4);
            remove_player_item_ex(game, actors, eng, activator, &name, grenade);
        }
    }
}

pub(crate) fn set_controller(
    model: &Model,
    controller: &mut [u8; 4],
    blending: &mut [u8; 2],
    index: usize,
    value: f32,
) {
    model.set_controller(controller, blending, index, value);
}

pub(crate) fn init_bone_controllers(eng: &mut dyn EngineApi, ent: u16) {
    let model = eng.ent(ent).and_then(|v| eng.studio_model(v.modelindex));
    if let (Some(model), Some(v)) = (model, eng.ent_mut(ent)) {
        for i in 0..4 {
            set_controller(&model, &mut v.controller, &mut v.blending, i, 0.0);
        }
    }
}

/// The `pose` key picks the sequence. A pose with no sequence in the model gets the first one and
/// the bright field; a pose out of the table, which the original reads past its end, gets the same.
/// The corpse removes itself half a second after it spawns.
pub(crate) fn monster_hevsuit_dead_spawn(
    hooks: &gs_hooks::CombatHooks,
    game: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    keys: &Keys,
) -> bool {
    let pose = last_value(keys, "pose").map_or(0, crate::entvars::atoi);
    game.set_kind(ent, Kind::MonsterHevSuitDead);
    eng.precache_model("models/player.mdl");
    eng.set_model(ent, "models/player.mdl");
    let model = eng.ent(ent).and_then(|v| eng.studio_model(v.modelindex));
    let sequence = usize::try_from(pose)
        .ok()
        .and_then(|i| POSES.get(i))
        .map_or(-1, |label| lookup_sequence(model.as_deref(), label));
    if let Some(v) = eng.ent_mut(ent) {
        v.effects = 0;
        v.yaw_speed = 8.0;
        v.sequence = 0;
        v.body = 1;
        v.sequence = sequence;
        if v.sequence == -1 {
            v.sequence = 0;
            v.effects = EF_BRIGHTFIELD;
        }
        v.health = 8.0;
    }
    // MonsterInitDead.
    init_bone_controllers(eng, ent);
    if let Some(v) = eng.ent_mut(ent) {
        v.solid = SOLID_BBOX;
        v.movetype = MOVETYPE_TOSS;
        v.frame = 0.0;
    }
    reset_sequence_info(hooks, eng, &mut Anim::default(), ent);
    if let Some(v) = eng.ent_mut(ent) {
        v.framerate = 0.0;
        v.max_health = v.health;
        v.deadflag = DEAD_DEAD;
    }
    eng.set_size(ent, [0.0; 3], [0.0; 3]);
    let origin = eng.ent(ent).map_or([0.0; 3], |v| v.origin);
    eng.set_origin(ent, origin);
    let now = eng.time();
    if let Some(v) = eng.ent_mut(ent) {
        // BecomeDead.
        v.takedamage = DAMAGE_YES;
        v.health = v.max_health / 2.0;
        v.max_health = 5.0;
        v.movetype = MOVETYPE_TOSS;
        v.nextthink = now + 0.5;
    }
    true
}

/// The GIB_ALWAYS Killed arm for CDeadHEV. A dead HEV suit changes only its attack direction until
/// crush, fall, blast, sonic, or club damage accumulates enough to gib it. The suit is human, so
/// the gib branch has the CBaseMonster human-gib behaviour.
#[allow(clippy::too_many_arguments)] // TakeDamage has the engine's full argument list.
pub(crate) fn dead_hev_suit_take_damage(
    hooks: &gs_hooks::CombatHooks,
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    victim: u16,
    inflictor: u16,
    _attacker: u16,
    damage: f32,
    bits: i32,
) -> bool {
    if eng.ent(victim).is_none_or(|v| v.takedamage == DAMAGE_NO) {
        return false;
    }
    if let Some(dir) = crate::combat::damage::attack_dir(hooks, eng, victim, inflictor) {
        state.attack_dir = dir;
    }
    const DMG_GIB_CORPSE: i32 = DMG_CRUSH | DMG_FALL | DMG_BLAST | DMG_SONIC | DMG_CLUB;
    if bits & DMG_GIB_CORPSE == 0 {
        return true;
    }
    let health = eng.ent(victim).map_or(0.0, |v| v.health);
    if health <= damage {
        if let Some(v) = eng.ent_mut(victim) {
            v.health = -50.0;
        }
        dead_hev_suit_killed(hooks, state, eng, victim);
        return false;
    }
    if let Some(v) = eng.ent_mut(victim) {
        // `0.1` is a double in the original.
        v.health = (f64::from(health) - f64::from(damage) * 0.1) as f32;
    }
    true
}

/// The `CBaseMonster::Killed` path that a dead HEV suit reaches with `GIB_ALWAYS`. It clears
/// the old weapon channel, then CBaseMonster::CallGibMonster either makes the human gibs or
/// starts the ordinary entity fade when an administrator disables them.
fn dead_hev_suit_killed(
    hooks: &gs_hooks::CombatHooks,
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
) {
    eng.emit_sound(
        ent,
        CHAN_WEAPON,
        "common/null.wav",
        VOL_NORM,
        ATTN_NORM,
        0,
        PITCH_NORM,
    );
    if let Some(v) = eng.ent_mut(ent) {
        v.solid = SOLID_NOT;
        v.takedamage = DAMAGE_NO;
    }
    if crate::shooter::violence_hgibs(eng) {
        if let Some(v) = eng.ent_mut(ent) {
            v.effects = EF_NODRAW;
        }
        eng.emit_sound(
            ent,
            CHAN_WEAPON,
            "common/bodysplat.wav",
            VOL_NORM,
            ATTN_NORM,
            0,
            PITCH_NORM,
        );
        crate::gib::gib_monster(hooks, state, eng, ent);
        let now = eng.time();
        if let Some(v) = eng.ent_mut(ent) {
            // CBaseMonster::GibMonster makes a non-player remove itself at this time.
            v.nextthink = now;
        }
    } else {
        dead_hev_suit_fade(state, eng, ent);
    }
    if let Some(v) = eng.ent_mut(ent) {
        v.deadflag = DEAD_DEAD;
    }
}

/// CBaseMonster::FadeMonster followed by SUB_StartFadeOut. The class's regular think dispatch
/// advances the fade below.
fn dead_hev_suit_fade(state: &mut GameState, eng: &mut dyn EngineApi, ent: u16) {
    let now = eng.time();
    if let Some(v) = eng.ent_mut(ent) {
        v.framerate = 0.0;
        v.velocity = [0.0; 3];
        v.movetype = MOVETYPE_NONE;
        v.avelocity = [0.0; 3];
        v.animtime = now;
        v.effects |= EF_NOINTERP;
        if v.rendermode == RENDER_NORMAL {
            v.renderamt = 255.0;
            v.rendermode = RENDER_TRANS_TEXTURE;
        }
        v.solid = SOLID_NOT;
        v.nextthink = now + 0.1;
        // SetThink(SUB_FadeOut) takes the place of a think that was there.
        state.removing.remove(&ent);
        state.dead_hev_fades.insert(ent);
    }
}

/// CBaseEntity::SUB_FadeOut for a CDeadHEV. Once alpha reaches zero the following think is
/// SUB_Remove, which `Game::think_entity` dispatches from `state.removing`.
pub(crate) fn dead_hev_suit_think(state: &mut GameState, eng: &mut dyn EngineApi, ent: u16) {
    if !state.dead_hev_fades.contains(&ent) {
        crate::fire::sub_remove(state, eng, ent);
        return;
    }
    let now = eng.time();
    if eng.ent(ent).is_some_and(|v| v.renderamt > 7.0) {
        if let Some(v) = eng.ent_mut(ent) {
            v.renderamt -= 7.0;
            v.nextthink = now + 0.1;
        }
    } else if let Some(v) = eng.ent_mut(ent) {
        v.renderamt = 0.0;
        v.nextthink = now + 0.2;
        state.dead_hev_fades.remove(&ent);
        state.removing.insert(ent);
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use gs_studio::Model;

    use super::set_controller;

    /// A studio model with one bone controller of `index`, `ty`, `start` and `end`.
    pub(crate) fn one_controller_model(index: i32, ty: i32, start: f32, end: f32) -> Model {
        let mut bytes = vec![0_u8; 268];
        bytes[0..4].copy_from_slice(&0x5453_4449_i32.to_le_bytes());
        bytes[4..8].copy_from_slice(&10_i32.to_le_bytes());
        bytes[148..152].copy_from_slice(&1_i32.to_le_bytes());
        bytes[152..156].copy_from_slice(&244_i32.to_le_bytes());
        bytes[172..176].copy_from_slice(&1_i32.to_le_bytes());
        bytes[248..252].copy_from_slice(&ty.to_le_bytes());
        bytes[252..256].copy_from_slice(&start.to_le_bytes());
        bytes[256..260].copy_from_slice(&end.to_le_bytes());
        bytes[264..268].copy_from_slice(&index.to_le_bytes());
        Model::parse(&bytes).expect("one controller model")
    }

    /// `SetBoneController(4, 0)` writes just past controller[3], into blending[0].
    #[test]
    fn controller_four_sets_the_first_blend_byte() {
        let model = one_controller_model(4, 0, -1.0, 1.0);
        let mut controller = [0; 4];
        let mut blending = [0; 2];

        set_controller(&model, &mut controller, &mut blending, 4, 0.0);

        assert_eq!(controller, [0; 4]);
        assert_eq!(blending, [127, 0]);
    }

    /// The byte of a controller is cut before it is rounded: 255 * 7.7647057 / 90 is 21.9999995.
    #[test]
    fn a_controller_is_cut_before_it_is_rounded() {
        let model = one_controller_model(0, 0, -45.0, 45.0);
        let mut controller = [0; 4];
        set_controller(&model, &mut controller, &mut [0; 2], 0, -37.235_294);
        assert_eq!(controller[0], 21);
    }
}
