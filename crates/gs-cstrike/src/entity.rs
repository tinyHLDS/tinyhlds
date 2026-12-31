//! Stored references to entities, checked against the edict serial like EHANDLE,
//! and the game's tables of map entities.
//!
//! Follows EHANDLE. A stored reference is an `EntRef`: the edict number plus the serial the slot
//! had when the reference was taken. A free bumps the serial, so a reference to a removed entity
//! reads as gone even after its slot is reused.

use std::collections::{BTreeMap, BTreeSet};

use gs_hooks::surface::EngineApi;

use crate::breakable::Breakable;
use crate::consts::{MOVETYPE_PUSHSTEP, SOLID_BSP};
use crate::explode::EnvExplosion;
use crate::kind::{Kind, UseType};
use crate::light::Light;
use crate::point::MapInfo;
use crate::pushable::Pushable;
use crate::spawnpoints::SpawnPoint;
use crate::world::WorldInfo;

/// An edict number and the serial it had when the reference was taken.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EntRef {
    id: u16,
    serial: u32,
}

impl EntRef {
    /// A reference to edict `id` as it is now. None for a free slot.
    pub fn new(eng: &dyn EngineApi, id: u16) -> Option<EntRef> {
        eng.serial(id).map(|serial| EntRef { id, serial })
    }

    /// The edict number, if the slot is still the entity this reference was taken from.
    /// None when the slot is free or its serial has changed.
    /// The entity number, which another entity may have taken since.
    pub(crate) fn number(self) -> u16 {
        self.id
    }

    pub fn get(self, eng: &dyn EngineApi) -> Option<u16> {
        (eng.serial(self.id)? == self.serial).then_some(self.id)
    }
}

/// CBaseDelay's `delay` and `killtarget` keys. Only the classes that fire with a delay keep one.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct DelayFields {
    /// `delay` in seconds: a fire waits this long. 0 fires at once.
    pub(crate) delay: f32,
    /// `killtarget`: the targetname whose entities are removed when the fire runs.
    pub(crate) killtarget: Option<String>,
}

/// A DelayedUse entity: the USE_TYPE it fires with and its killtarget. Its targets are its own
/// `target` key.
#[derive(Debug, PartialEq)]
pub(crate) struct PendingUse {
    pub(crate) use_type: UseType,
    pub(crate) killtarget: Option<String>,
    /// The activator, as a reference (m_hActivator is an EHANDLE).
    pub(crate) activator: Option<EntRef>,
}

/// trigger_auto's keys and state. Its trigger type is read by Think.
#[derive(Debug, PartialEq)]
pub(crate) struct AutoTrigger {
    /// `globalstate`, if the map set one.
    pub(crate) globalstate: Option<String>,
    pub(crate) trigger_type: UseType,
}

/// `GLOBALESTATE`. Values outside the named enum remain observable after an `env_global`
/// `initialstate` cast, so the table retains them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum GlobalState {
    #[default]
    Off,
    On,
    Dead,
    Other(i32),
}

impl GlobalState {
    pub(crate) fn from_i32(state: i32) -> Self {
        match state {
            0 => Self::Off,
            1 => Self::On,
            2 => Self::Dead,
            state => Self::Other(state),
        }
    }
}

/// One `globalentity_t`.
#[derive(Clone, Debug, PartialEq, Eq)]
struct GlobalEntity {
    name: String,
    level_name: String,
    state: GlobalState,
}

/// `gGlobalState`, the global-state table that maps global names to their map and state.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct GlobalStateTable {
    /// The last one added comes first, as in `m_pList`.
    entities: Vec<GlobalEntity>,
}

impl GlobalStateTable {
    fn find(&self, globalname: &str) -> Option<&GlobalEntity> {
        self.entities.iter().find(|e| e.name == globalname)
    }

    pub(crate) fn entity_in_table(&self, globalname: &str) -> bool {
        self.find(globalname).is_some()
    }

    /// The text it prints. original reads past its three names for another state.
    pub(crate) fn dump_globals(&self) -> String {
        let mut text = "-- Globals --\n".to_string();
        for e in &self.entities {
            text += &format!("{}: {} ({:?})\n", e.name, e.level_name, e.state);
        }
        text
    }

    pub(crate) fn entity_from_table(&self, globalname: &str) -> Option<(&str, GlobalState)> {
        self.find(globalname)
            .map(|entity| (entity.level_name.as_str(), entity.state))
    }

    pub(crate) fn entity_add(&mut self, globalname: &str, map_name: &str, state: GlobalState) {
        self.entities.insert(
            0,
            GlobalEntity {
                name: globalname.to_string(),
                level_name: map_name.to_string(),
                state,
            },
        );
    }

    pub(crate) fn entity_set_state(&mut self, globalname: &str, state: GlobalState) {
        if let Some(entity) = self.entities.iter_mut().find(|e| e.name == globalname) {
            entity.state = state;
        }
    }

    pub(crate) fn entity_get_state(&self, globalname: &str) -> GlobalState {
        self.find(globalname)
            .map_or(GlobalState::Off, |entity| entity.state)
    }
}

/// A multi_manager's targets and its run. The clone of a threaded manager is one of these too.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct MultiManager {
    /// Each target name and its delay, sorted by delay.
    pub(crate) targets: Vec<(String, f32)>,
    /// The next target to fire (m_index).
    pub(crate) index: usize,
    /// The time the run began (m_startTime).
    pub(crate) start_time: f32,
    /// The activator of the run (m_hActivator).
    pub(crate) activator: Option<EntRef>,
    /// Set while a run is going. Use is off then (SetUse(nullptr)).
    pub(crate) busy: bool,
}

/// What a trigger_multiple does when it is touched next (and its think). `None` is no think.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum MultiThink {
    #[default]
    None,
    /// MultiWaitOver: the wait has passed, so the trigger can fire again.
    WaitOver,
    /// SUB_Remove: a trigger with a wait of -1 or less removes itself.
    Remove,
}

/// A trigger_multiple's fields. Its master is a toggle row and its delay a delay row, as for the
/// other classes.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct MultiTrigger {
    /// m_flWait, with the 0 of the map replaced by 0.2.
    pub(crate) wait: f32,
    /// `noise`: the sound played on each fire, if the map set one.
    pub(crate) noise: Option<String>,
    /// `message`: the text shown to the player who fires it, if the map set one.
    pub(crate) message: Option<String>,
    /// Whether the touch is set. A trigger with a wait of -1 or less clears it on fire.
    pub(crate) touchable: bool,
    pub(crate) think: MultiThink,
}

/// A trigger_hurt's fields: its damage, its damage type, and the timing of its hurts. Each trigger
/// keeps its own, as the edict fields do.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct HurtTrigger {
    /// pev->dmg: damage per second, from the `damage` key.
    pub(crate) damage: f32,
    /// m_bitsDamageInflict, from the `damagetype` key.
    pub(crate) damage_type: i32,
    /// Whether the trigger has a targetname, so a Use toggles it (SetUse).
    pub(crate) toggle_use: bool,
}

/// The rules the current map installed.  Map entities can be spawned after ServerActivate,
/// when `new_rules` is already empty, so they must not use that construction slot as a rules
/// query.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum RulesMode {
    #[default]
    Multiplayer,
    Training,
}

impl RulesMode {
    pub(crate) fn is_multiplayer(self) -> bool {
        self == Self::Multiplayer
    }
}

/// A multisource's inputs.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct MultiSource {
    /// The entities that target this multisource, found by Register.
    pub(crate) entities: Vec<EntRef>,
    /// Whether each of those entities is on (m_rgTriggered), in the same order.
    pub(crate) triggered: Vec<bool>,
    /// `globalstate`, if the map set one (m_globalstate).
    pub(crate) globalstate: Option<String>,
}

/// The game's tables of map entities. A class with one entity per map is a
/// plain field; a class with many is a table in map order.
#[derive(Default)]
pub struct GameState {
    /// The InstallGameRules chain, lent here while an entity spawns.
    /// The mutex only makes the state Sync.
    pub(crate) install_rules_chain:
        std::sync::Mutex<gs_hooks::combat::install_game_rules::Chain<()>>,
    /// g_bItemCreatedByBuying: the item being given was bought.
    pub(crate) item_bought: bool,
    /// The handles of the game's cvars, once GameDLLInit registered them.
    pub(crate) cvars: Option<crate::multiplay::Cvars>,
    /// The rules that worldspawn made, until ServerActivate takes them.
    pub(crate) new_rules: Option<Box<crate::multiplay::Rules>>,
    /// The rules of the map currently being spawned or played.
    pub(crate) rules_mode: RulesMode,
    /// A copy of the user message ids, for the code that has the state but no `Actors`.
    pub(crate) message_ids: crate::player::Ids,
    /// The sentences.txt names and groups CWorld initialises once.
    pub(crate) sentences: crate::sentences::SentenceTable,
    pub bots: crate::bots::BotManager,
    /// Who hears whom, and who has muted whom.
    pub(crate) voice: crate::voice::Voice,
    /// Per entity number, the edict serial + 1 of the entity that last spawned there.
    pub(crate) spawned: Vec<u32>,
    /// The class of each kept entity, by entity number. A freed entity clears its row.
    kinds: Vec<Option<Kind>>,
    /// The `worldspawn` keys: the map's wads and title.
    pub world: WorldInfo,
    /// The env_message CWorld made for chaptertitle. It alone gets SUB_CallUseToggle as a think.
    chapter_messages: BTreeSet<u16>,
    /// The `info_player_start` and `info_player_deathmatch` spawn points, in map order.
    pub spawn_points: Vec<SpawnPoint>,
    /// The `info_spawn_point` entities in map order.
    pub(crate) random_spawns: Vec<SpawnPoint>,
    /// Those of them that the mesh gave and no player has taken: their yaw is not set yet.
    pub(crate) unturned_spawns: Vec<u16>,
    /// g_pLastSpawn: the last info_spawn_point used.
    pub(crate) last_random_spawn: Option<u16>,
    /// `g_pLastCTSpawn` and `g_pLastTerroristSpawn`, as edicts: the spot each team last spawned at.
    /// CWorld::Precache clears them, which a new map's game state does by starting empty.
    pub last_ct_spawn: Option<u16>,
    pub last_t_spawn: Option<u16>,
    /// `gpGlobals->coop`: what the `coop` cvar was at the last map start at which it was not 0.
    /// SV_SpawnServer never puts it back to 0, so it stays for the next maps.
    pub(crate) coop: i32,
    /// The game folder is czero: AreRunningCZero.
    pub(crate) czero: bool,
    /// `gpGlobals->deathmatch`, copied by SV_SpawnServer only when the `coop` cvar is zero.
    /// Like the engine global it survives map changes.
    pub(crate) map_start_deathmatch: bool,
    /// Classnames the factory does not handle, with how many entities had each.
    pub unknown: BTreeMap<String, u32>,
    /// The mapcycle ChangeLevel walks, and the file it was read from. The statics.
    /// `Game::for_next_map` hands them on.
    pub map_cycle: crate::mapcycle::Loaded,
    /// `lastTime` of CheckTimeLimit and `lastFrags` of CheckFragLimit: what mp_timeleft and
    /// mp_fragsleft were last set from.
    pub(crate) last_time: i32,
    pub(crate) last_frags: i32,
    /// `theDebugOutputTypes`, which `mp_debug` changes.
    pub(crate) debug_flags: u32,
    /// `gmsgLogo`: the id of the Logo message while the logo is on, else 0.
    pub(crate) logo_id: u8,
    /// The item and ammo tables of WeaponsPrecache. Empty until a map precaches its weapons.
    pub(crate) registry: crate::weapons::Registry,
    /// The weapon edicts' rows, by entity number (CBasePlayerItem's fields, weapons/base.rs).
    pub(crate) weapons: crate::weapons::Weapons,
    /// The zones (func_buyzone and the other triggers that act on a player), by
    /// entity number.
    pub(crate) zones: BTreeMap<u16, crate::brush::Zone>,
    /// The buy and bomb settings of the map, from its info_map_parameters. Read at
    /// the round start.
    pub(crate) map_info: Option<MapInfo>,
    /// The lights (light, light_spot, light_environment) by entity number, for Use.
    pub(crate) lights: BTreeMap<u16, Light>,
    /// The animating sprites (env_sprite, env_glow, cycler_sprite) by entity number.
    pub(crate) sprites: BTreeMap<u16, crate::sprite::Sprite>,
    /// Each trigger_changelevel's fields.
    pub(crate) changelevels: BTreeMap<u16, crate::changelevel::ChangeLevel>,
    /// CBaseDelay's `delay` and `killtarget` keys, by entity number.
    pub(crate) delays: BTreeMap<u16, DelayFields>,
    /// The DelayedUse entities waiting to fire, by entity number.
    pub(crate) pending: BTreeMap<u16, PendingUse>,
    /// The trigger_auto entities, by entity number.
    pub(crate) auto_triggers: BTreeMap<u16, AutoTrigger>,
    /// `gGlobalState`: the global names whose state map entities can read and change.
    /// `Game::for_next_map` keeps it for a `changelevel`.
    pub(crate) global_state: GlobalStateTable,
    /// The env_global entities, by entity number.
    pub(crate) env_globals: BTreeMap<u16, crate::env_global::EnvGlobal>,
    /// The trigger_relay entities and their trigger type, by entity number.
    pub(crate) relays: BTreeMap<u16, UseType>,
    /// The multi_manager entities, clones included, by entity number.
    pub(crate) multi_managers: BTreeMap<u16, MultiManager>,
    /// The multisource entities, by entity number.
    pub(crate) multisources: BTreeMap<u16, MultiSource>,
    /// The trigger_multiple entities, by entity number.
    pub(crate) multi_triggers: BTreeMap<u16, MultiTrigger>,
    /// The trigger_hurt entities, by entity number.
    pub(crate) hurt_triggers: BTreeMap<u16, HurtTrigger>,
    /// m_cTriggersLeft of each trigger_counter, by entity number (trigger.rs).
    pub(crate) counters: BTreeMap<u16, i32>,
    /// m_iszNewTarget of each trigger_changetarget, by entity number (trigger_misc.rs).
    pub(crate) change_targets: BTreeMap<u16, String>,
    /// The player_weaponstrip edicts whose keys keep or name something.
    pub(crate) strips: BTreeMap<u16, crate::player_ents::Strip>,
    /// m_iszLandmarkName of each trigger_teleport that has one, by entity number (trigger_misc.rs).
    pub(crate) teleport_landmarks: BTreeMap<u16, String>,
    /// m_frictionFraction of each func_friction, by entity number (trigger_misc.rs).
    pub(crate) frictions: BTreeMap<u16, f32>,
    /// m_fDensity of each env_fog, by entity number (trigger_misc.rs).
    pub(crate) fogs: BTreeMap<u16, f32>,
    /// The ambient_generic entities, by entity number (ambient.rs).
    pub(crate) ambients: BTreeMap<u16, crate::ambient::Ambient>,
    /// The env_sound entities, by entity number (ambient.rs).
    pub(crate) env_sounds: BTreeMap<u16, crate::ambient::EnvSound>,
    /// The room type each client is under, by client slot: the m_pentSndLast,
    /// m_flSndRoomtype and m_flSndRange of CBasePlayer (ambient.rs). Sized at server activate.
    pub(crate) client_rooms: Vec<crate::ambient::ClientRoom>,
    /// The user message id of HudTextPro, for UTIL_ShowMessage (set at server activate).
    pub(crate) hud_text_pro: u8,
    /// The user message ids of ScreenShake and ScreenFade, for UTIL_ScreenShake and
    /// UTIL_ScreenFade (set at server activate).
    pub(crate) screen_shake: u8,
    pub(crate) screen_fade: u8,
    /// Name buffers that firing borrows (fire.rs). A pool, so nested fires reuse them.
    pub(crate) names: Vec<String>,
    /// The CBaseToggle state of the moving brushes, by entity number (toggle.rs).
    pub(crate) toggles: BTreeMap<u16, crate::toggle::Toggle>,
    /// The door fields of each func_door, func_water, and func_door_rotating.
    pub(crate) doors: BTreeMap<u16, crate::doors::Door>,
    /// The button fields of each func_button and func_rot_button.
    pub(crate) buttons: BTreeMap<u16, crate::buttons::Button>,
    pub(crate) momentary_doors: BTreeMap<u16, crate::doors::MomentaryDoor>,
    pub(crate) momentary_buttons: BTreeMap<u16, crate::buttons::MomentaryRotButton>,
    /// The hostages, by entity, and `g_iHostageNumber`, the count of the hostages made.
    pub(crate) hostages: BTreeMap<u16, crate::hostage::Hostage>,
    /// CHostageManager::m_chatter, populated by its ServerActivate.
    pub(crate) hostage_chatter: crate::hostage::chatter::SimpleChatter,
    pub(crate) hostage_number: i32,
    /// `which` of CHostage::Precache: the next model of an improved hostage. A map keeps it.
    pub(crate) next_hostage_model: usize,
    /// The static queue of CLocalNav, the hostages' path requests (localnav.rs).
    pub(crate) nav_queue: crate::localnav::NavQueue,
    /// The spin fields of each func_rotating (movers.rs).
    pub(crate) rotating: BTreeMap<u16, crate::movers::Rotating>,
    /// The swing fields of each func_pendulum that has a distance (movers.rs).
    pub(crate) pendulums: BTreeMap<u16, crate::movers::Pendulum>,
    /// The damage a weapon's shot queues for each victim until ApplyMultiDamage (multidamage.rs).
    pub(crate) multi_damage: crate::combat::multidamage::MultiDamage,
    /// The path_track nodes, by entity number (pathtrack.rs).
    pub(crate) paths: BTreeMap<u16, crate::pathtrack::PathTrack>,
    pub(crate) trains: BTreeMap<u16, crate::tracktrain::TrackTrain>,
    /// The fields of each func_vehicle (vehicle.rs).
    pub(crate) vehicles: BTreeMap<u16, crate::vehicle::Vehicle>,
    /// The fields of each func_plat, func_platrot, func_trackchange and func_trackautochange (plats.rs).
    pub(crate) plats: BTreeMap<u16, crate::plats::Plat>,
    /// The platform of each CPlatTrigger, by the trigger's entity (plats.rs).
    pub(crate) plat_triggers: BTreeMap<u16, u16>,
    /// The fields of each func_train (functrain.rs).
    pub(crate) func_trains: BTreeMap<u16, crate::functrain::FuncTrain>,
    /// The fields of each path_corner (functrain.rs).
    pub(crate) corners: BTreeMap<u16, crate::functrain::Corner>,
    /// The fields of each trigger_camera (trigger_misc.rs).
    pub(crate) cameras: BTreeMap<u16, crate::trigger_misc::TriggerCamera>,
    /// The fields of each func_guntarget (functrain.rs).
    pub(crate) gun_targets: BTreeMap<u16, crate::functrain::GunTarget>,
    /// The func_breakable entities, by entity number.
    pub(crate) breakables: BTreeMap<u16, Breakable>,
    /// The func_pushable entities, by entity number (pushable.rs).
    pub(crate) pushables: BTreeMap<u16, Pushable>,
    /// The env_explosion entities, by entity number.
    pub(crate) explosions: BTreeMap<u16, EnvExplosion>,
    /// The env_spark entities, by entity number (spark.rs).
    pub(crate) sparks: BTreeMap<u16, crate::spark::EnvSpark>,
    /// The cycler entities, by entity number (cycler.rs).
    pub(crate) cyclers: BTreeMap<u16, crate::cycler::GenericCycler>,
    /// The gibs thrown by the shooters, by entity number (gib.rs).
    pub(crate) gibs: BTreeMap<u16, crate::gib::Gib>,
    /// The thrown grenades, by entity number (grenade.rs).
    pub(crate) grenades: BTreeMap<u16, crate::grenade::Grenade>,
    /// The weapon_shield rows, by entity number (shield.rs).
    pub(crate) shields: BTreeMap<u16, crate::shield::ShieldItem>,
    /// The weaponboxes, by entity number (weaponbox.rs).
    pub(crate) weaponboxes: BTreeMap<u16, crate::weaponbox::WeaponBox>,
    /// The armoury_entity fields, by entity number (armoury.rs).
    pub(crate) armouries: BTreeMap<u16, crate::armoury::Armoury>,
    /// What an item_airbox has besides its armoury row, by entity number (airbox.rs).
    pub(crate) airboxes: BTreeMap<u16, crate::airbox::Airbox>,
    /// The gib shooters, by entity number (shooter.rs).
    pub(crate) shooters: BTreeMap<u16, crate::shooter::Shooter>,
    /// The env_beam entities, by entity number (beam.rs).
    pub(crate) lightnings: BTreeMap<u16, crate::beam::Lightning>,
    /// The maprules game_* entities, by entity number (maprules.rs).
    pub(crate) map_rules: BTreeMap<u16, crate::maprules::Rule>,
    /// The command lists of point_clientcommand and point_servercommand (point_command.rs).
    pub(crate) point_commands: BTreeMap<u16, crate::point_command::PointCommand>,
    /// The env_laser entities, by entity number (laser.rs).
    pub(crate) lasers: BTreeMap<u16, crate::laser::Laser>,
    /// The fields of the small effect classes, by entity number (effects.rs).
    pub(crate) fx: BTreeMap<u16, crate::effects::Fx>,
    /// The CItem fields, by entity number (items.rs).
    pub(crate) items: BTreeMap<u16, crate::items::Item>,
    /// The CBasePlayerAmmo fields, by entity number (ammo_entity.rs).
    pub(crate) ammo: BTreeMap<u16, crate::ammo_entity::AmmoItem>,
    /// The func_healthcharger and func_recharge fields, by entity number (chargers.rs).
    pub(crate) chargers: BTreeMap<u16, crate::chargers::Charger>,
    /// The m_state of each item_airtank, 1 for full, by entity number (airtank.rs).
    pub(crate) airtanks: BTreeMap<u16, i32>,
    /// The func_tank fields, by entity number (tank.rs).
    pub(crate) tanks: BTreeMap<u16, crate::tank::Tank>,
    /// The func_tankcontrols fields, by entity number (tank.rs).
    pub(crate) tank_controls: BTreeMap<u16, crate::tank::TankControls>,
    /// The trigger_setorigin fields, by entity number (trigger_setorigin.rs).
    pub(crate) set_origins: BTreeMap<u16, crate::trigger_setorigin::TriggerSetOrigin>,
    /// CTriggerSetOriginManager's creation-ordered handles. It is empty on maps without the
    /// entity, and changing a map entity adds or removes only one handle.
    pub(crate) set_origin_manager: Vec<EntRef>,
    /// The fields of the speaker, mortar, player_loadsaved, training zone and wreckage
    /// classes, by entity number (small_ents.rs).
    pub(crate) small_ents: BTreeMap<u16, crate::small_ents::SmallEnt>,
    /// The entities whose next think is SUB_Remove in place of their own (fire.rs remove_later).
    pub(crate) removing: BTreeSet<u16>,
    /// CDeadHEV corpses fading because `violence_hgibs` is off. Their next think is
    /// CBaseEntity::SUB_FadeOut until it becomes SUB_Remove.
    pub(crate) dead_hev_fades: BTreeSet<u16>,
    /// g_iTargetRecursionLevel: how deep an entity is in firing its own name.
    pub(crate) target_recursion: u32,
    /// RenderGroup_t of each env_render: by its number, the look that each of its targets had
    /// before the first use (trigger.rs env_render_use).
    pub(crate) looks: BTreeMap<u16, BTreeMap<u16, crate::trigger::Look>>,
    /// CTalkMonster::g_talkWaitTime: a static of the process, never reset, that the speakers read
    /// and set.
    pub(crate) talk_wait_time: f32,
    /// g_vecAttackDir: the direction the last breakable was hit from.
    pub(crate) attack_dir: [f32; 3],
    /// g_sModelIndexFireball and g_sModelIndexSmoke, precached by the tail of WeaponsPrecache.
    pub(crate) fireball_model: u16,
    pub(crate) smoke_model: u16,
    /// s_iBeamSprite, the sprite that the hostage debug beams use.
    pub(crate) hostage_beam_sprite: u16,
    /// g_iShadowSprite, the shadow sprite the joining player's InitHUD names.
    pub(crate) shadow_model: u16,
    /// m_usResetDecals, the decal reset event ClientPrecache precaches, read by the CleanUpMap of a
    /// round restart.
    pub(crate) decal_reset: u16,
    /// gDecals[i].index for each decal of decal.rs, filled by each worldspawn.
    pub(crate) decals: crate::decal::DecalIndices,
    /// The radio sprite a radio message attaches to the speaker, g_sModelIndexRadio from the tail
    /// of WeaponsPrecache.
    pub(crate) radio_model: u16,
    /// The rest of the g_sModelIndex* sprites of the WeaponsPrecache tail.
    pub(crate) wexplosion_model: u16,
    pub(crate) bubbles_model: u16,
    pub(crate) blood_spray_model: u16,
    pub(crate) blood_drop_model: u16,
    pub(crate) smoke_puff_model: u16,
    pub(crate) fireball2_model: u16,
    pub(crate) fireball3_model: u16,
    pub(crate) fireball4_model: u16,
    pub(crate) ct_ghost_model: u16,
    pub(crate) t_ghost_model: u16,
    pub(crate) c4_glow_model: u16,
    pub(crate) laser_model: u16,
    pub(crate) laser_dot_model: u16,
    /// The model index and events of each weapon's Precache, by WeaponId (weapons/precache.rs).
    pub(crate) weapon_precache:
        [crate::weapons::precache::WeaponPrecache; crate::weapons::MAX_WEAPONS],
    /// The texture types of sound/materials.txt, filled by the first worldspawn (fTextureTypeInit).
    /// None until then; a missing file gives an empty table.
    pub(crate) texture_types: Option<crate::combat::texture::TextureTypes>,
}

/// A missing entity is not a brush model. Callers add their own handling for it.
pub(crate) fn is_bsp_model(eng: &dyn EngineApi, ent: u16) -> bool {
    eng.ent(ent)
        .is_some_and(|v| v.solid == SOLID_BSP || v.movetype == MOVETYPE_PUSHSTEP)
}

impl GameState {
    /// The map rules that entities created now must observe.
    pub(crate) fn is_multiplayer(&self) -> bool {
        self.rules_mode.is_multiplayer()
    }
    /// The class the factory gave edict `ent`. None for a freed or unhandled entity.
    pub fn kind(&self, ent: u16) -> Option<Kind> {
        self.kinds.get(usize::from(ent)).copied().flatten()
    }

    /// CHalfLifeMultiplay's `m_bCTCantBuy` and `m_bTCantBuy` as the `buying` value of the map's
    /// info_map_parameters. 0 without one: both teams buy.
    pub(crate) fn map_buying(&self) -> i32 {
        self.map_info.as_ref().map_or(0, |info| info.buying)
    }

    /// The entities the game keeps, in index order.
    pub(crate) fn kept(&self) -> Vec<u16> {
        // One allocation, however many entities the level has.
        let mut kept = Vec::with_capacity(self.kinds.len());
        let held = self.kinds.iter().enumerate();
        kept.extend(
            held.filter(|(_, kind)| kind.is_some())
                .map(|(i, _)| i as u16),
        );
        kept
    }

    /// The edicts past the world that have a game object (CBaseEntity::Instance is not null):
    /// the players, then the other entities.
    pub(crate) fn with_game_data<'a>(
        &'a self,
        players: &'a BTreeMap<u16, crate::player::Player>,
    ) -> impl Iterator<Item = u16> + 'a {
        let others = self.kinds.iter().enumerate().skip(1);
        players.keys().copied().chain(
            others
                .filter(|(_, kind)| kind.is_some())
                .map(|(i, _)| i as u16),
        )
    }

    pub(crate) fn set_kind(&mut self, ent: u16, kind: Kind) {
        let i = usize::from(ent);
        if self.kinds.len() <= i {
            self.kinds.resize(i + 1, None);
        }
        self.kinds[i] = Some(kind);
    }

    pub(crate) fn clear_kind(&mut self, ent: u16) {
        if let Some(row) = self.kinds.get_mut(usize::from(ent)) {
            *row = None;
        }
    }

    /// Takes the info_spawn_point entities that the load of the mesh made.
    pub(crate) fn take_random_spawns(&mut self) {
        for spot in std::mem::take(&mut self.bots.map.spawns) {
            self.set_kind(spot.ent, Kind::InfoSpawnPoint);
            self.unturned_spawns.push(spot.ent);
            self.random_spawns.push(spot);
        }
    }

    /// Drops every row of a removed entity, so a reused edict starts with none.
    pub(crate) fn forget(&mut self, ent: u16) {
        if matches!(
            self.kind(ent),
            Some(Kind::InfoPlayerStart | Kind::InfoPlayerDeathmatch | Kind::InfoSpawnPoint)
        ) {
            let spots = self.spawn_points.iter_mut().chain(&mut self.random_spawns);
            for spot in spots.filter(|s| s.ent == ent) {
                spot.removed = true;
            }
        }
        self.clear_kind(ent);
        self.chapter_messages.remove(&ent);
        self.weapons.clear(ent);
        self.lights.remove(&ent);
        self.sprites.remove(&ent);
        self.zones.remove(&ent);
        self.delays.remove(&ent);
        self.changelevels.remove(&ent);
        self.pending.remove(&ent);
        self.auto_triggers.remove(&ent);
        self.env_globals.remove(&ent);
        self.relays.remove(&ent);
        self.multi_managers.remove(&ent);
        self.multisources.remove(&ent);
        self.multi_triggers.remove(&ent);
        self.hurt_triggers.remove(&ent);
        self.counters.remove(&ent);
        self.change_targets.remove(&ent);
        self.strips.remove(&ent);
        self.teleport_landmarks.remove(&ent);
        self.frictions.remove(&ent);
        self.fogs.remove(&ent);
        self.ambients.remove(&ent);
        self.env_sounds.remove(&ent);
        self.breakables.remove(&ent);
        self.pushables.remove(&ent);
        self.trains.remove(&ent);
        self.vehicles.remove(&ent);
        self.toggles.remove(&ent);
        self.buttons.remove(&ent);
        self.momentary_doors.remove(&ent);
        self.momentary_buttons.remove(&ent);
        self.hostages.remove(&ent);
        self.rotating.remove(&ent);
        self.pendulums.remove(&ent);
        self.doors.remove(&ent);
        self.explosions.remove(&ent);
        self.sparks.remove(&ent);
        self.cyclers.remove(&ent);
        self.gibs.remove(&ent);
        self.grenades.remove(&ent);
        self.weaponboxes.remove(&ent);
        self.shields.remove(&ent);
        self.armouries.remove(&ent);
        self.airboxes.remove(&ent);
        self.shooters.remove(&ent);
        self.lightnings.remove(&ent);
        self.lasers.remove(&ent);
        self.fx.remove(&ent);
        self.paths.remove(&ent);
        self.map_rules.remove(&ent);
        self.point_commands.remove(&ent);
        self.plats.remove(&ent);
        self.plat_triggers.remove(&ent);
        self.func_trains.remove(&ent);
        self.corners.remove(&ent);
        self.cameras.remove(&ent);
        self.gun_targets.remove(&ent);
        self.items.remove(&ent);
        self.ammo.remove(&ent);
        self.chargers.remove(&ent);
        self.airtanks.remove(&ent);
        self.tanks.remove(&ent);
        self.tank_controls.remove(&ent);
        self.set_origins.remove(&ent);
        self.set_origin_manager.retain(|handle| handle.id != ent);
        self.small_ents.remove(&ent);
        self.removing.remove(&ent);
        self.dead_hev_fades.remove(&ent);
        self.looks.remove(&ent);
    }

    /// Returns a name buffer taken from `names`.
    pub(crate) fn give_name(&mut self, name: String) {
        self.names.push(name);
    }

    /// Marks CWorld's generated chapter-title message, whose think is SUB_CallUseToggle.
    pub(crate) fn mark_chapter_message(&mut self, ent: u16) {
        self.chapter_messages.insert(ent);
    }

    /// Whether this env_message is the one CWorld generated for its chapter title.
    pub(crate) fn is_chapter_message(&self, ent: u16) -> bool {
        self.chapter_messages.contains(&ent)
    }

    /// Counts one entity whose classname the factory does not handle.
    pub(crate) fn count_unknown(&mut self, classname: &str) {
        // The name is allocated once per classname, not once per entity.
        match self.unknown.get_mut(classname) {
            Some(n) => *n += 1,
            None => {
                self.unknown.insert(classname.to_string(), 1);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gs_engine::spawn::{EngineHooks, LoadApi, Server};

    use crate::Game;

    /// A stale reference reads as gone once its slot is reused, and a live one
    /// keeps reading as its edict. The slots and the 0.5 s reuse rule are the
    /// real ED_Alloc rules of `spawn::Sv`, as in gs-engine's own slot test.
    #[test]
    fn a_stale_ref_reads_as_gone_after_its_slot_is_reused() {
        let mut server = Server::new(Game::default());
        server.sv.time = 5.0;
        server.sv.max_clients = 2;
        server.sv.edicts = gs_engine::edict::EdictTable::new(2, 16);
        let hooks = EngineHooks::default();
        let mut eng = LoadApi {
            random: &mut gs_engine::random::EngineRandom::from_idum(-1),
            sv: &mut server.sv,
            hooks: &hooks,
            cvars: &mut server.cvars,
            console: &mut gs_engine::cmd::Console::new(),
        };
        let a = eng.create_entity().expect("a slot");
        let b = eng.create_entity().expect("a slot");
        assert_eq!((a, b), (3, 4));
        let ref_a = EntRef::new(&eng, a).expect("a live slot has a reference");
        let ref_b = EntRef::new(&eng, b).expect("a live slot has a reference");
        assert_eq!(ref_a.get(&eng), Some(3));

        eng.remove_entity(a);
        assert_eq!(ref_a.get(&eng), None, "a removed entity reads as gone");
        assert_eq!(EntRef::new(&eng, a), None, "a free slot has no reference");

        // Freed at 5.0, past the first 2 s: the slot waits 0.5 s before reuse.
        eng.sv.time = 5.6;
        assert_eq!(eng.create_entity(), Some(a));
        assert_eq!(
            ref_a.get(&eng),
            None,
            "the reused slot does not answer the old ref"
        );
        let ref_new = EntRef::new(&eng, a).expect("the new entity has a reference");
        assert_eq!(ref_new.get(&eng), Some(a));
        assert_ne!(ref_new, ref_a);
        assert_eq!(
            ref_b.get(&eng),
            Some(b),
            "an untouched slot keeps its reference"
        );
    }
}
