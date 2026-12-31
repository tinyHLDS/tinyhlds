//! The class of a kept map entity. Game code matches on it instead of holding
//! an entity: CBaseEntity virtuals become free functions over `Kind`.

/// A map class the game keeps. Entities of a class the game does not handle
/// have no `Kind`: they are freed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Worldspawn,
    InfoPlayerStart,
    InfoPlayerDeathmatch,
    InfoSpawnPoint,
    FuncWall,
    FuncWallToggle,
    FuncMonsterClip,
    FuncIllusionary,
    FuncLadder,
    FuncBuyzone,
    FuncBombTarget,
    FuncHostageRescue,
    FuncVipSafetyzone,
    /// func_escapezone, the escape zone of an escape map.
    FuncEscapezone,
    InfoTarget,
    InfoHostageRescue,
    InfoVipStart,
    /// info_bomb_target, a bomb target without a zone (CPointEntity).
    InfoBombTarget,
    InfoMapParameters,
    /// point_clientcommand: sends map text to a player console.
    PointClientCommand,
    /// point_servercommand: queues map text for the server console.
    PointServerCommand,
    /// An infodecal. `targeted` is set when it has a targetname: it then sprays
    /// when used, not at the first think.
    InfoDecal {
        targeted: bool,
    },
    /// `light` and `light_spot`, which are one class.
    Light,
    LightEnvironment,
    EnvSprite,
    EnvGlow,
    /// env_global: changes a named global state when used.
    EnvGlobal,
    CyclerSprite,
    /// trigger_auto: fires its targets when the level starts.
    AutoTrigger,
    /// trigger_relay: fires its targets when used.
    TriggerRelay,
    /// trigger_autosave: saves once after a player touch in training.
    TriggerAutosave,
    /// trigger_endsection: ends its section after a client touch or Use. `touch` is false with
    /// SF_ENDSECTION_USEONLY. `named`: a key made `pev->message` a string, if only an empty one.
    TriggerEndSection {
        touch: bool,
        named: bool,
    },
    /// trigger_random and its two obsolete classes: fires one of its targets at random.
    TriggerRandom,
    /// multi_manager: fires named targets at set times.
    MultiManager,
    /// multisource: fires when all its inputs are on.
    MultiSource,
    /// env_render: copies render fields to its targets when used.
    EnvRender,
    /// trigger_multiple: fires its targets when touched.
    TriggerMultiple,
    /// trigger_hurt: hurts what touches it, and fires its target.
    TriggerHurt,
    /// trigger_counter: fires its targets on its count-th Use. Its fields are a trigger_multiple
    /// row and a `counters` row.
    TriggerCounter,
    /// trigger_push: pushes what touches it along its movedir.
    TriggerPush,
    /// trigger_teleport: moves a client or monster to its target.
    TriggerTeleport,
    /// trigger_gravity: gives a player its gravity.
    TriggerGravity,
    /// trigger_changetarget: sets the target of its target when used.
    TriggerChangeTarget,
    /// trigger_cdaudio: plays a CD track to the player who touches it.
    TriggerCdAudio,
    /// target_cdaudio: plays a CD track when used or when player 1 is near.
    TargetCdAudio,
    /// trigger_camera: a view that follows a target when used.
    TriggerCamera,
    /// func_friction: sets the friction of what touches it.
    FuncFriction,
    /// trigger_monsterjump: tosses a monster that touches it. `toggled` is set when it has a
    /// targetname: its Use is ToggleUse then.
    TriggerMonsterJump {
        toggled: bool,
    },
    /// trigger_changelevel: a trigger whose touch and use do nothing in deathmatch
    /// (ChangeLevelNow).
    TriggerChangeLevel,
    /// trigger_transition: a not solid volume with no model.
    TriggerTransition,
    /// fireanddie: spawned from the map it never thinks, as its Spawn does not call Precache.
    FireAndDie,
    /// trigger: a CBaseTrigger, whose Spawn is CBaseEntity's empty one.
    Trigger,
    /// env_fog: the fog the first one sends a player at InitHUD.
    EnvFog,
    /// info_landmark: a CPointEntity, not solid.
    InfoLandmark,
    /// info_teleport_destination: a CPointEntity, not solid.
    InfoTeleportDestination,
    /// env_rain and env_snow: a CWeather, a trigger the client draws. It has no think and no use.
    Weather,
    /// ambient_generic: a looping or one-shot sound, started and stopped by Use.
    AmbientGeneric,
    /// env_sound: sets the room type of the players near it.
    EnvSound,
    /// env_spark: sparks at random times, or on and off with Use.
    EnvSpark,
    /// env_debris is linked to CEnvSpark too.
    EnvDebris,
    /// cycler: a model that plays its sequence, toggled by Use.
    GenericCycler,
    /// cycler_wreckage, an animated smoking model.
    CyclerWreckage,
    /// cycler_weapon, a weapon of any model.
    CyclerWeapon,
    /// speaker: announcements from a sentence group.
    Speaker,
    /// func_mortar_field: a brush that drops mortars when used.
    FuncMortarField,
    /// monster_mortar: one shell of a mortar field.
    MonsterMortar,
    /// player_loadsaved: a fade, a message and a reload.
    PlayerLoadSaved,
    /// func_grencatch: a zone that waits for a grenade.
    FuncGrenCatch,
    /// func_weaponcheck: a zone that checks a player's weapons.
    FuncWeaponCheck,
    /// gibshooter: throws human gibs along its movedir.
    GibShooter,
    /// env_shooter: throws gibs of the model the map names.
    EnvShooter,
    /// env_beam, a CLightning: a beam between two entities, drawn at random as a strike, or hurting
    /// what it touches.
    EnvBeam,
    /// gib: a piece thrown by a shooter, which fades out and is removed.
    Gib,
    /// weapon_shield: the tactical shield on the ground, which a player takes.
    WeaponShield,
    /// weaponbox: the box a dropped weapon or a dead player's items lie in.
    WeaponBox,
    /// armoury_entity: a weapon or an item on the floor that a player takes. An item_airbox is one
    /// that also has an airbox row.
    Armoury,
    /// grenade, the HE grenade the weapon throws: it bounces, tumbles and explodes.
    Grenade,
    /// func_breakable: breaks when it is used or takes damage.
    Breakable,
    /// func_pushable: a box a player or a thing pushes along the floor. It is a breakable when its
    /// spawnflags say so.
    FuncPushable,
    /// env_explosion: an explosion when it is used.
    EnvExplosion,
    /// func_door: a door that moves between two points.
    FuncDoor,
    /// func_water: a func_door that is silent.
    FuncWater,
    /// func_door_rotating: a door that turns between two angles.
    FuncDoorRotating,
    /// func_button: a button that slides in when touched or used.
    FuncButton,
    /// func_rot_button: a button that turns when touched or used.
    FuncRotButton,
    MomentaryDoor,
    MomentaryRotButton,
    ButtonTarget,
    /// func_rotating: a brush that spins, and a fan's sound.
    FuncRotating,
    /// func_pendulum: a brush that swings about its centre.
    FuncPendulum,
    /// func_conveyor: a wall that moves what stands on it.
    FuncConveyor,
    /// func_tracktrain: a brush that runs along a track of path_track nodes.
    FuncTrackTrain,
    /// path_track: a node of a track that a func_tracktrain runs along.
    PathTrack,
    /// game_score: adds points to its activator's frags.
    GameScore,
    /// game_end: ends the game.
    GameEnd,
    /// game_text: a HUD text to its activator or to everyone.
    GameText,
    /// game_team_master: a master that gates on the activator's team.
    GameTeamMaster,
    /// game_team_set: sets or clears the team of its target masters.
    GameTeamSet,
    /// game_zone_player: counts the players in and out of its brush.
    GameZonePlayer,
    /// game_player_hurt: hurts or heals its activator.
    GamePlayerHurt,
    /// game_counter: counts its Uses and fires at its limit.
    GameCounter,
    /// game_counter_set: sets its target counters' value.
    GameCounterSet,
    /// game_player_equip: gives its items to its activator, and to a spawning player.
    GamePlayerEquip,
    /// game_player_team: changes its activator's team.
    GamePlayerTeam,
    /// func_plat: a lift that rises when a player steps on it.
    FuncPlat,
    /// func_platrot: a func_plat that turns as it moves.
    FuncPlatRot,
    /// The trigger a func_plat spawns above itself (CPlatTrigger). No map row.
    PlatTrigger,
    /// func_train: a brush that moves along a chain of path_corners.
    FuncTrain,
    /// path_corner: a stop of a func_train or func_guntarget.
    PathCorner,
    /// func_trackchange: a platform that carries a func_tracktrain between tracks.
    FuncTrackChange,
    /// func_trackautochange: a func_trackchange the train itself triggers.
    FuncTrackAuto,
    /// func_guntarget: a target that moves along path_corners until shot.
    FuncGunTarget,
    /// func_traincontrols: the box a player stands in to drive a train.
    FuncTrainControls,
    /// func_tank, func_tanklaser, func_tankrocket and func_tankmortar: a turret.
    FuncTank,
    /// func_tankcontrols: the brush a player uses to steer a func_tank.
    FuncTankControls,
    /// trigger_setorigin: moves targets once or follows a named copy pointer from EndFrame.
    TriggerSetOrigin,
    /// func_vehicle: a brush car a player drives from its controls.
    FuncVehicle,
    /// func_vehiclecontrols: the box a player stands in to drive a vehicle.
    FuncVehicleControls,
    /// The entity CBaseDelay::SUB_UseTargets creates for a fire with a delay. It is not a map
    /// class: it has no factory row.
    DelayedUse,
    /// A weapon edict: a CBasePlayerItem and its CBasePlayerWeapon. Its row is in
    /// `weapons::Weapons` (weapons/base.rs), and its spawn is the weapon_* factory rows.
    Weapon,
    /// hostage_entity: a hostage a CT leads to a rescue zone, or a Terrorist shoots. Its state is
    /// in `GameState::hostages`.
    Hostage,
    /// The spray can a spray (impulse 201) throws: CSprayCan. It has no factory row;
    /// player/impulse.rs spawns it.
    SprayCan,
    /// The blood of impulse 202: CBloodSplat. Like the spray can.
    BloodSplat,
    /// beam (CBeam): a bare beam, or one a class made (CBeam::BeamCreate).
    Beam,
    /// bodyque (CCorpse): a class with nothing to do.
    BodyQue,
    /// env_bubbles (CBubbling). Its row is `Fx::Bubbles` in `GameState::fx`.
    EnvBubbles,
    /// env_laser (CLaser). Its row is in `GameState::lasers`.
    EnvLaser,
    /// env_bombglow (CBombGlow). Its row is `Fx::BombGlow`.
    EnvBombGlow,
    /// test_effect (CTestEffect). Its row is `Fx::TestEffect`.
    TestEffect,
    /// env_blood (CBlood).
    EnvBlood,
    /// env_shake (CShake).
    EnvShake,
    /// env_fade (CFade).
    EnvFade,
    /// env_message (CMessage).
    EnvMessage,
    /// env_funnel (CEnvFunnel). Its row is `Fx::Funnel`.
    EnvFunnel,
    /// env_beverage (CEnvBeverage).
    EnvBeverage,
    /// item_sodacan (CItemSoda). Its row is `Fx::Soda`.
    ItemSodacan,
    /// info_intermission (CInfoIntermission).
    InfoIntermission,
    /// spark_shower (CShower).
    SparkShower,
    /// A CItem of items.rs: item_suit, item_battery, item_antidote, item_security,
    /// item_longjump, item_kevlar, item_assaultsuit or item_healthkit. Its row is in
    /// `GameState::items`.
    Item,
    /// A CBasePlayerAmmo, one of the ammo_* classes (ammo_entity.rs). Its row is in
    /// `GameState::ammo`.
    Ammo,
    /// func_healthcharger (CWallHealth). Its row is in `GameState::chargers`.
    FuncHealthCharger,
    /// func_recharge (CRecharge). Its row is in `GameState::chargers`.
    FuncRecharge,
    /// item_airtank (CAirtank). Its state is in `GameState::airtanks`.
    ItemAirtank,
    /// player_weaponstrip (CStripWeapons).
    PlayerWeaponStrip,
    /// monster_hevsuit_dead (CDeadHEV): its one think removes it.
    MonsterHevSuitDead,
}

/// USE_TYPE, the argument of a Use function. The values are the engine's enum order: USE_OFF 0,
/// USE_ON 1, USE_SET 2, USE_TOGGLE 3.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum UseType {
    Off,
    On,
    /// USE_SET with the Use's value: the player's use key (PlayerUse, value 1 on a press and 0 on a
    /// release), the hostage's use (CHostage::Use), and the train controls (forward and -1 back).
    Set(f32),
    Toggle,
}

/// `current` is the entity's state as its Use reads it. An On or Off that asks for the state it has is ignored.
pub(crate) fn should_toggle(use_type: UseType, current: bool) -> bool {
    match use_type {
        UseType::Toggle | UseType::Set(_) => true,
        UseType::On => !current,
        UseType::Off => current,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn should_toggle_ignores_an_on_or_off_that_is_already_the_state() {
        assert!(should_toggle(UseType::Toggle, true));
        assert!(should_toggle(UseType::Set(0.0), false));
        assert!(!should_toggle(UseType::On, true));
        assert!(should_toggle(UseType::On, false));
        assert!(!should_toggle(UseType::Off, false));
        assert!(should_toggle(UseType::Off, true));
    }
}
