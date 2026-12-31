//! The original constants the map classes set on an edict. Values are from The original game
//! common/const.h, at the line in each comment.

/// SOLID_NOT.
pub(crate) const SOLID_NOT: u8 = 0;
/// FL_KILLME: the engine frees the edict at the end of its physics turn.
pub(crate) const FL_KILLME: u32 = 1 << 30;
/// GROUP_OP_AND: two groups meet when they share a bit.
pub(crate) const GROUP_OP_AND: i32 = 0;
/// MOVETYPE_FLY: no gravity, the ladder's hostage.
pub(crate) const MOVETYPE_FLY: u8 = 5;
/// MOVETYPE_NOCLIP.
pub(crate) const MOVETYPE_NOCLIP: u8 = 8;
/// SOLID_TRIGGER.
pub(crate) const SOLID_TRIGGER: u8 = 1;
/// SOLID_BSP.
pub(crate) const SOLID_BSP: u8 = 4;
/// SOLID_BBOX: touch on the edge, and block.
pub(crate) const SOLID_BBOX: u8 = 2;

/// SOLID_SLIDEBOX.
pub(crate) const SOLID_SLIDEBOX: u8 = 3;
/// MOVETYPE_NONE.
pub(crate) const MOVETYPE_NONE: u8 = 0;
/// MOVETYPE_PUSH, and MOVETYPE_PUSHSTEP.
pub(crate) const MOVETYPE_PUSH: u8 = 7;
pub(crate) const MOVETYPE_PUSHSTEP: u8 = 13;
/// MOVETYPE_BOUNCE.
pub(crate) const MOVETYPE_BOUNCE: u8 = 10;
/// MOVETYPE_STEP: the walking monsters, the hostage among them.
pub(crate) const MOVETYPE_STEP: u8 = 4;
/// MOVETYPE_TOSS: gravity and collisions, the fall of a dropped weapon.
pub(crate) const MOVETYPE_TOSS: u8 = 6;
/// MOVETYPE_FOLLOW: the edict tracks its aiment.
pub(crate) const MOVETYPE_FOLLOW: u8 = 12;
/// MOVETYPE_WALK, a player moving on the ground.
pub(crate) const MOVETYPE_WALK: u8 = 3;

/// FL_CLIENT: the edict is a player.
pub(crate) const FL_CLIENT: u32 = 1 << 3;
/// FL_SPECTATOR: the client is a spectator.
pub(crate) const FL_SPECTATOR: u32 = 1 << 26;
/// FL_GODMODE: `god` is on, and the player takes no damage.
pub(crate) const FL_GODMODE: u32 = 1 << 6;
/// FL_MONSTER: the edict is a monster.
pub(crate) const FL_MONSTER: u32 = 1 << 5;
/// FL_CONVEYOR: the base velocity of the brush is added to what stands on it.
pub(crate) const FL_CONVEYOR: u32 = 1 << 2;
/// FL_ONTRAIN: the player holds a train's controls, and its moves are zeroed.
pub(crate) const FL_ONTRAIN: u32 = 1 << 24;
/// FL_ONGROUND.
pub(crate) const FL_ONGROUND: u32 = 1 << 9;
/// FL_ALWAYSTHINK.
pub(crate) const FL_ALWAYSTHINK: u32 = 1 << 21;
/// FL_FLOAT: the floating force of water is applied to the entity.
pub(crate) const FL_FLOAT: u32 = 1 << 15;
/// FL_DUCKING: the player is fully crouched.
pub(crate) const FL_DUCKING: u32 = 1 << 14;
/// FL_WATERJUMP: the player is jumping out of the water.
pub(crate) const FL_WATERJUMP: u32 = 1 << 11;

/// FEV_RELIABLE, and FEV_GLOBAL.
pub(crate) const FEV_RELIABLE: i32 = 1 << 1;
pub(crate) const FEV_GLOBAL: i32 = 1 << 2;

/// FL_WORLDBRUSH.
pub(crate) const FL_WORLDBRUSH: u32 = 1 << 25;

/// EF_NOINTERP.
pub(crate) const EF_NOINTERP: i32 = 1 << 5;
/// SF_NORESPAWN: a weapon the game gave out, which never respawns.
pub(crate) const SF_NORESPAWN: i32 = 1 << 30;
/// EF_DIMLIGHT: the flashlight's glow on the entity's effects.
pub(crate) const EF_DIMLIGHT: i32 = 8;
/// EF_NODRAW.
pub(crate) const EF_NODRAW: i32 = 1 << 7;

/// kRenderNormal (the first render mode).
pub(crate) const RENDER_NORMAL: i32 = 0;
/// kRenderTransTexture.
pub(crate) const RENDER_TRANS_TEXTURE: i32 = 2;
/// kRenderTransAdd.
pub(crate) const RENDER_TRANS_ADD: i32 = 5;
/// kRenderFxNone.
pub(crate) const RENDER_FX_NONE: i32 = 0;

/// CONTENTS_LADDER: the skin of a func_ladder.
pub(crate) const CONTENTS_LADDER: i32 = -16;
/// CONTENTS_EMPTY: the skin of a rotating brush that is not solid.
pub(crate) const CONTENTS_EMPTY: i32 = -1;
/// CONTENTS_WATER, CONTENTS_SLIME, and CONTENTS_LAVA.
pub(crate) const CONTENTS_WATER: i32 = -3;
pub(crate) const CONTENTS_SLIME: i32 = -4;
pub(crate) const CONTENTS_LAVA: i32 = -5;
/// FL_INWATER: the player is in water (WaterMove sets and clears it).
pub(crate) const FL_INWATER: u32 = 1 << 4;
/// CHAN_BODY.
pub(crate) const CHAN_BODY: i32 = 4;
/// AIRTIME: a lung full of air lasts this many seconds.
pub(crate) const AIRTIME: i32 = 12;
/// The time-based damage types (ITBD_*). Each one is the bit `DMG_PARALYZE << ITBD_*` of
/// `m_bitsDamageType`.
pub(crate) const ITBD_PARALYZE: usize = 0;
pub(crate) const ITBD_NERVE_GAS: usize = 1;
pub(crate) const ITBD_POISON: usize = 2;
pub(crate) const ITBD_RADIATION: usize = 3;
pub(crate) const ITBD_DROWN_RECOVER: usize = 4;
pub(crate) const ITBD_ACID: usize = 5;
pub(crate) const ITBD_SLOW_BURN: usize = 6;
pub(crate) const ITBD_SLOW_FREEZE: usize = 7;
pub(crate) const ITBD_END: usize = 8;
/// The durations of the time-based damage, in 2 s intervals.
pub(crate) const PARALYZE_DURATION: u8 = 2;
pub(crate) const NERVEGAS_DURATION: u8 = 2;
pub(crate) const POISON_DURATION: u8 = 5;
pub(crate) const RADIATION_DURATION: u8 = 2;
pub(crate) const ACID_DURATION: u8 = 2;
pub(crate) const SLOWBURN_DURATION: u8 = 2;
pub(crate) const SLOWFREEZE_DURATION: u8 = 2;
/// POISON_DAMAGE: the damage each poison tick does.
pub(crate) const POISON_DAMAGE: f32 = 2.0;

/// DAMAGE_NO and DAMAGE_YES: an entity's takedamage.
pub(crate) const DAMAGE_NO: u8 = 0;
pub(crate) const DAMAGE_YES: u8 = 1;
/// DAMAGE_AIM: a player takes damage, and aims at it.
pub(crate) const DAMAGE_AIM: u8 = 2;
/// HITGROUP_SHIELD_ENABLED and HITGROUP_SHIELD_DISABLED: the gamestate of a player's shield.
pub(crate) const HITGROUP_SHIELD_ENABLED: i32 = 0;
pub(crate) const HITGROUP_SHIELD_DISABLED: i32 = 1;
/// DEAD_DEAD: a deadflag of a dead entity lying still.
pub(crate) const DEAD_DYING: u8 = 1;
pub(crate) const DEAD_DEAD: u8 = 2;

/// DMG_BLAST, DMG_CLUB, DMG_POISON.
pub(crate) const DMG_BLAST: i32 = 1 << 6;
pub(crate) const DMG_CLUB: i32 = 1 << 7;
/// DMG_SONIC.
pub(crate) const DMG_SONIC: i32 = 1 << 9;
pub(crate) const DMG_POISON: i32 = 1 << 17;
/// DMG_TIMEBASED: the mask of the time-based damage bits.
pub(crate) const DMG_TIMEBASED: i32 = !0x3FFF;
/// DMG_SHOWNHUD: the damage bits that have HUD art.
pub(crate) const DMG_SHOWNHUD: i32 = DMG_POISON
    | (1 << 20) // DMG_ACID
    | (1 << 4) // DMG_FREEZE
    | (1 << 22) // DMG_SLOWFREEZE
    | (1 << 14) // DMG_DROWN
    | (1 << 3) // DMG_BURN
    | (1 << 21) // DMG_SLOWBURN
    | (1 << 16) // DMG_NERVEGAS
    | (1 << 18) // DMG_RADIATION
    | (1 << 8); // DMG_SHOCK

/// CHAN_AUTO.
pub(crate) const CHAN_AUTO: i32 = 0;
/// CHAN_WEAPON, and CHAN_VOICE.
pub(crate) const CHAN_WEAPON: i32 = 1;
pub(crate) const CHAN_VOICE: i32 = 2;
/// CHAN_ITEM, and CHAN_STATIC.
pub(crate) const CHAN_ITEM: i32 = 3;
pub(crate) const CHAN_STATIC: i32 = 6;
/// VOL_NORM.
pub(crate) const VOL_NORM: f32 = 1.0;
/// SND_STOP: an emit_sound with this flag stops the channel's sound.
pub(crate) const SND_STOP: i32 = 1 << 5;
/// SND_CHANGE_VOL and SND_CHANGE_PITCH: an emit_sound with these flags changes the volume or pitch
/// of the channel's sound.
pub(crate) const SND_CHANGE_VOL: i32 = 1 << 6;
pub(crate) const SND_CHANGE_PITCH: i32 = 1 << 7;
/// DEAD_NO: the deadflag of a living entity.
pub(crate) const DEAD_NO: u8 = 0;
/// DMG_CRUSH.
pub(crate) const DMG_CRUSH: i32 = 1 << 0;
/// DMG_BULLET, DMG_SLASH, DMG_NEVERGIB, DMG_MORTAR.
pub(crate) const DMG_BULLET: i32 = 1 << 1;
pub(crate) const DMG_SLASH: i32 = 1 << 2;
pub(crate) const DMG_NEVERGIB: i32 = 1 << 12;
pub(crate) const DMG_MORTAR: i32 = 1 << 23;
/// DMG_FALL, DMG_DROWN, DMG_ALWAYSGIB and DMG_EXPLOSION.
pub(crate) const DMG_FALL: i32 = 1 << 5;
pub(crate) const DMG_DROWN: i32 = 1 << 14;
/// DMG_GENERIC, DMG_BURN, DMG_PARALYZE, DMG_DROWNRECOVER and DMG_ACID. The time-based bits are
/// `DMG_PARALYZE << ITBD_*`.
pub(crate) const DMG_GENERIC: i32 = 0;
pub(crate) const DMG_BURN: i32 = 1 << 3;
pub(crate) const DMG_PARALYZE: i32 = 1 << 15;
pub(crate) const DMG_DROWNRECOVER: i32 = 1 << 19;
pub(crate) const DMG_ACID: i32 = 1 << 20;
pub(crate) const DMG_ALWAYSGIB: i32 = 1 << 13;
pub(crate) const DMG_EXPLOSION: i32 = 1 << 24;
/// ATTN_NONE, ATTN_IDLE, ATTN_STATIC.
pub(crate) const ATTN_NONE: f32 = 0.0;
pub(crate) const ATTN_IDLE: f32 = 2.0;
pub(crate) const ATTN_STATIC: f32 = 1.25;
/// ATTN_NORM, and PITCH_NORM.
pub(crate) const ATTN_NORM: f32 = 0.8;
pub(crate) const PITCH_NORM: i32 = 100;

/// SVC_TEMPENTITY: the message kind of every temporary entity. Its destinations are MSG_PVS and
/// MSG_PAS.
pub(crate) const SVC_TEMPENTITY: u8 = 23;
/// SVC_INTERMISSION: the message that starts the intermission, with no body.
pub(crate) const SVC_INTERMISSION: u8 = 30;
/// `TE_KILLPLAYERATTACHMENTS`: removes a dying player's attachments.
pub(crate) const TE_KILLPLAYERATTACHMENTS: u8 = 125;
/// SVC_ROOMTYPE: the room type of the player's sound room, as a short.
pub(crate) const SVC_ROOMTYPE: u8 = 37;
/// SVC_WEAPONANIM: the weapon's animation, as a sequence byte and the body byte.
pub(crate) const SVC_WEAPONANIM: u8 = 35;
/// TE_EXPLOSION, TE_SMOKE and TE_BREAKMODEL.
pub(crate) const TE_EXPLOSION: u8 = 3;
pub(crate) const TE_SMOKE: u8 = 5;
pub(crate) const TE_BREAKMODEL: u8 = 108;
/// TE_STREAK_SPLASH, TE_BLOODSTREAM, TE_ARMOR_RICOCHET and TE_BLOODSPRITE.
pub(crate) const TE_STREAK_SPLASH: u8 = 25;
pub(crate) const TE_BLOODSTREAM: u8 = 101;
pub(crate) const TE_ARMOR_RICOCHET: u8 = 111;
pub(crate) const TE_BLOODSPRITE: u8 = 115;
/// TE_PLAYERATTACHMENT: the radio icon over a player who spoke.
pub(crate) const TE_PLAYERATTACHMENT: u8 = 124;

/// IN_JUMP and IN_DUCK: the usercmd buttons PreThink's Jump and Duck read.
pub(crate) const IN_JUMP: i32 = 1 << 1;
pub(crate) const IN_DUCK: i32 = 1 << 2;
/// IN_SCORE: the scoreboard key, which a dead player's respawn wait ignores.
pub(crate) const IN_SCORE: i32 = 1 << 15;
/// IN_FORWARD and IN_USE: the usercmd buttons a pushable reads.
pub(crate) const IN_FORWARD: i32 = 1 << 3;
/// IN_BACK: the back key, which steps a held train's speed down.
pub(crate) const IN_BACK: i32 = 1 << 4;
pub(crate) const IN_USE: i32 = 1 << 5;
/// IN_MOVELEFT and IN_MOVERIGHT: the strafe keys, which steer a vehicle.
pub(crate) const IN_MOVELEFT: i32 = 1 << 9;
pub(crate) const IN_MOVERIGHT: i32 = 1 << 10;
/// IN_ATTACK and IN_ATTACK2: two of the buttons that end an intermission.
pub(crate) const IN_ATTACK: i32 = 1 << 0;
pub(crate) const IN_ATTACK2: i32 = 1 << 11;
/// IN_RELOAD.
pub(crate) const IN_RELOAD: i32 = 1 << 13;

/// VEC_DUCK_HULL_MIN and VEC_DUCK_HULL_MAX: the ducked player hull.
pub(crate) const VEC_DUCK_HULL_MIN: [f32; 3] = [-16.0, -16.0, -18.0];
pub(crate) const VEC_DUCK_HULL_MAX: [f32; 3] = [16.0, 16.0, 32.0];

/// IGNORE_MONSTERS, the trace flag: `ignore_monsters` is 1, `dont_ignore_monsters` 0.
pub(crate) const IGNORE_MONSTERS: i32 = 1;
