//! Actions a plugin asks the server to do, as plain values.
//!
//! One table names every action, its arguments and their kinds, so native, C and Lua
//! plugins share one list and one argument check. The game says per action whether it
//! runs at once or is queued ([`Begin`]).

use crate::surface::EngineApi;

/// The longest text an argument may have, in bytes.
pub const MAX_TEXT: usize = 1024;
/// The most actions that wait for the queue point, and the most calls that the server holds
/// for it.
pub const MAX_QUEUED: usize = 4096;

/// The largest size of a number or of a vector component.
const MAX_NUMBER: f32 = 1.0e9;

/// The kind of one argument.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// The entity number of a player in a slot.
    Player,
    /// A live entity that is not the world.
    Ent,
    /// A live entity or the world (0).
    AnyEnt,
    Bool,
    Int,
    Num,
    Vec3,
    Text,
}

/// One argument as C and Lua pass it. A bool is an `Int` of 0 or 1.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Int(i32),
    Num(f32),
    Vec3([f32; 3]),
    Text(String),
}

/// What an action answers.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Reply {
    #[default]
    None,
    Int(i32),
    Text(String),
}

/// How the game takes an action.
#[derive(Debug)]
pub enum Begin {
    /// It ran, with this answer.
    Done(Reply),
    /// The game runs it at the queue's point of this tick; the answer is known already.
    Queue(Action, Reply),
}

/// The game's first step of an action: checks what it can, and runs it or queues it.
pub type BeginFn = fn(&mut dyn EngineApi, Action) -> Result<Begin, String>;

fn number(n: f32) -> Result<(), String> {
    if n.is_finite() && n.abs() <= MAX_NUMBER {
        Ok(())
    } else {
        Err(format!("{n} is not a usable number"))
    }
}

/// The entvars of a live entity `e`.
fn live(eng: &dyn EngineApi, e: u16) -> Result<(), String> {
    match eng.ent(e) {
        Some(_) => Ok(()),
        None => Err(format!("there is no entity {e}")),
    }
}

macro_rules! ty {
    (Player) => {
        u16
    };
    (Ent) => {
        u16
    };
    (AnyEnt) => {
        u16
    };
    (Bool) => {
        bool
    };
    (Int) => {
        i32
    };
    (Num) => {
        f32
    };
    (Vec3) => {
        [f32; 3]
    };
    (Text) => {
        String
    };
}

macro_rules! take {
    (Bool, $v:expr) => {
        match $v {
            Value::Int(n @ (0 | 1)) => Some(n == 1),
            _ => None,
        }
    };
    (Int, $v:expr) => {
        match $v {
            Value::Int(n) => Some(n),
            _ => None,
        }
    };
    (Num, $v:expr) => {
        match $v {
            Value::Num(n) => Some(n),
            Value::Int(n) => Some(n as f32),
            _ => None,
        }
    };
    (Vec3, $v:expr) => {
        match $v {
            Value::Vec3(n) => Some(n),
            _ => None,
        }
    };
    (Text, $v:expr) => {
        match $v {
            Value::Text(n) => Some(n),
            _ => None,
        }
    };
    ($entity:ident, $v:expr) => {
        match $v {
            Value::Int(n) => u16::try_from(n).ok(),
            _ => None,
        }
    };
}

macro_rules! check {
    (Player, $v:expr, $eng:expr) => {{
        let e = *$v;
        if e == 0 || e > $eng.max_clients() || $eng.ent(e).is_none_or(|v| v.classname != "player") {
            Err(format!("there is no player {e}"))
        } else {
            Ok(())
        }
    }};
    (Ent, $v:expr, $eng:expr) => {
        if *$v == 0 {
            Err("the world cannot be changed".to_string())
        } else {
            live($eng, *$v)
        }
    };
    (AnyEnt, $v:expr, $eng:expr) => {
        live($eng, *$v)
    };
    (Bool, $v:expr, $eng:expr) => {
        Ok::<(), String>(())
    };
    (Int, $v:expr, $eng:expr) => {
        Ok::<(), String>(())
    };
    (Num, $v:expr, $eng:expr) => {
        number(*$v)
    };
    (Vec3, $v:expr, $eng:expr) => {
        $v.iter().try_for_each(|&n| number(n))
    };
    (Text, $v:expr, $eng:expr) => {
        if $v.len() > MAX_TEXT || $v.contains('\0') {
            Err(format!(
                "a text of at most {MAX_TEXT} bytes with no NUL is expected"
            ))
        } else {
            Ok(())
        }
    };
}

macro_rules! actions {
    ($($(#[$doc:meta])* $variant:ident $name:literal ($($arg:ident : $kind:ident),*);)*) => {
        /// One action with its arguments.
        #[derive(Clone, Debug, PartialEq)]
        pub enum Action {
            $($(#[$doc])* $variant { $($arg: ty!($kind)),* },)*
        }

        /// The name and the arguments of every action.
        pub const ACTIONS: &[(&str, &[(&str, Kind)])] =
            &[$(($name, &[$((stringify!($arg), Kind::$kind)),*]),)*];

        impl Action {
            pub fn name(&self) -> &'static str {
                match self {
                    $(Action::$variant { .. } => $name,)*
                }
            }

            /// The action `name` with `args`, in the order of [`ACTIONS`].
            #[allow(unused_mut, unused_variables)]
            pub fn from_values(name: &str, args: Vec<Value>) -> Result<Action, String> {
                let count = args.len();
                let mut args = args.into_iter();
                $(if name == $name {
                    let want: &[&str] = &[$(stringify!($arg)),*];
                    if count != want.len() {
                        return Err(format!("{name}: {} arguments are expected", want.len()));
                    }
                    return Ok(Action::$variant {
                        $($arg: args
                            .next()
                            .and_then(|v| take!($kind, v))
                            .ok_or_else(|| format!("{name}: bad {}", stringify!($arg)))?,)*
                    });
                })*
                Err(format!("there is no action {name}"))
            }

            /// Checks every argument by its kind: entities exist, numbers are finite.
            #[allow(unused_variables)]
            pub fn check(&self, eng: &dyn EngineApi) -> Result<(), String> {
                match self {
                    $(Action::$variant { $($arg),* } => {
                        $(check!($kind, $arg, eng)
                            .map_err(|e: String| format!("{}: {}: {e}", $name, stringify!($arg)))?;)*
                        Ok(())
                    })*
                }
            }
        }
    };
}

actions! {
    SetHealth "set_health" (ent: Ent, health: Num);
    /// A value of a hostage ("follow", "next_use"), an armoury item ("item", "count") or
    /// the planted bomb ("explode_time", "defuser"). "follow" and "defuser" take a player, 0
    /// for none.
    SetThing "set_thing" (ent: Ent, field: Text, value: Num);
    /// The queued write of a player, weapon or rules value
    /// ([`gamedata`](crate::gamedata)): `bits` is the int, or the bits of the number. The
    /// game checks it again and drops it when `ent` is no longer `identity`.
    SetData "set_data" (ent: AnyEnt, identity: Int, field: Int, bits: Int);
    ChatAll "chat_all" (text: Text);
    GiveItem "give_item" (player: Player, item: Text);
    Kill "kill" (player: Player);
    /// The entity is made at once and answered; it spawns at the queue's point.
    CreateEntity "create_entity" (classname: Text);
    SpawnEntity "spawn_entity" (ent: Ent);
    RemoveEntity "remove_entity" (ent: Ent);
    /// The next entity after `start` whose field (classname, targetname or target) is
    /// `value`; 0 when there is none.
    FindEntity "find_entity" (start: AnyEnt, field: Text, value: Text);
    CmdArgc "cmd_argc" (line: Text);
    CmdArgv "cmd_argv" (line: Text, index: Int);
    RadiusDamage "radius_damage" (origin: Vec3, inflictor: AnyEnt, attacker: AnyEnt, damage: Num, bits: Int);
    ClearMultiDamage "clear_multi_damage" ();
    AddMultiDamage "add_multi_damage" (inflictor: AnyEnt, victim: Ent, damage: Num, bits: Int);
    ApplyMultiDamage "apply_multi_damage" (inflictor: AnyEnt, attacker: AnyEnt);
    PlantBomb "plant_bomb" (owner: Player, origin: Vec3, angles: Vec3);
    SpawnHeadGib "spawn_head_gib" (victim: Ent);
    SpawnRandomGibs "spawn_random_gibs" (victim: Ent, count: Int);
    RestartOther "restart_other" (classname: Text);
    ResetEntities "reset_entities" ();
    RemoveOther "remove_other" (classname: Text);
    /// A decal (a number of) on what the line from `start` to `end` hits.
    Decal "decal" (start: Vec3, end: Vec3, decal: Int);
    CreateWeaponBox "create_weapon_box" (player: Player, item: Ent, model: Text, origin: Vec3, angles: Vec3, velocity: Vec3, life: Num, pack_ammo: Bool);
    StripWeapons "strip_weapons" (player: Player, remove_suit: Bool);
    /// The ammo of the given name ("556Nato") the player carries.
    SetAmmo "set_ammo" (player: Player, ammo: Text, count: Int);
    /// Only a weapon with a clip.
    SetClip "set_clip" (player: Player, weapon: Text, count: Int);
    SetMoney "set_money" (player: Player, amount: Int);
    GiveMoney "give_money" (player: Player, amount: Int);
    SetArmor "set_armor" (player: Player, armor: Int, helmet: Bool);
    /// "ct", "t" or "spectator".
    SetTeam "set_team" (player: Player, team: Text);
    /// Only a dead player.
    Respawn "respawn" (player: Player);
    Damage "damage" (victim: Ent, inflictor: AnyEnt, attacker: AnyEnt, damage: Num, bits: Int);
    /// The model of a player's looks, by name ("leet"), until it next spawns.
    SetPlayerModel "set_player_model" (player: Player, model: Text);
    SetModel "set_model" (ent: Ent, model: Text);
    SetOrigin "set_origin" (ent: Ent, origin: Vec3);
    SetVelocity "set_velocity" (ent: Ent, velocity: Vec3);
    SetAngles "set_angles" (ent: Ent, angles: Vec3);
    Freeze "freeze" (player: Player, frozen: Bool);
    /// "ct", "t" or "draw".
    EndRound "end_round" (winner: Text);
    /// The game starts the next round `delay` seconds from now.
    RestartRound "restart_round" (delay: Num);
    /// The seconds left on the round timer.
    SetRoundTime "set_round_time" (seconds: Int);
    /// A chat line or center print of more than 187 bytes is cut at a character boundary,
    /// also that of `chat_all`.
    ChatOne "chat" (player: Player, text: Text);
    ChatTeam "chat_team" (team: Text, text: Text);
    CenterPrint "center_print" (player: Player, text: Text);
    /// x and y from 0 to 1, -1 for the centre; a colour of 0 to 255 each.
    HudText "hud_text" (player: Player, channel: Int, x: Num, y: Num, color: Vec3, hold: Num, text: Text);
    ShowMenu "show_menu" (player: Player, keys: Int, seconds: Int, text: Text);
    PlaySound "play_sound" (ent: Ent, sample: Text);
    /// A thrown weapon_hegrenade, weapon_flashbang or weapon_smokegrenade.
    SpawnGrenade "spawn_grenade" (weapon: Text, owner: Player, origin: Vec3, velocity: Vec3, time: Num);
    // Calls on the engine itself ([`EngineApi::engine_call`]). `slot` is the number of a
    // client, connected or not yet, from 1.
    DropClient "drop_client" (slot: Int, reason: Text);
    /// A player without a person, in the team "ct" or "t". The number is answered at once;
    /// it joins at the queue's point. It stands still until [`Action::MoveBot`].
    CreateBot "create_bot" (name: Text, team: Text);
    /// The command that a player of [`Action::CreateBot`] repeats each frame from now on.
    MoveBot "move_bot" (player: Player, pitch: Num, yaw: Num, forward: Num, side: Num, up: Num, buttons: Int);
    UpdateUserInfo "update_user_info" (slot: Int);
    /// Whether the ban list filters the id ("STEAM_0:1:2").
    FilterUser "filter_user" (id: Text);
    /// Whether `challenge` is the one of the address ("a.b.c.d", with or without a port).
    CheckChallenge "check_challenge" (address: Text, challenge: Int);
    SetMovevars "set_movevars" ();
    SetPause "set_pause" (paused: Bool);
    Secure "secure" ();
    BuildNumber "build_number" ();
    ClientFallback "client_fallback" ();
    SoundIndex "sound_index" (sample: Text);
    ConsistencyFile "consistency_file" (filename: Text);
    /// `kind` is a number of `resourcetype_t`.
    AddResource "add_resource" (kind: Int, name: Text, size: Int, flags: Int, index: Int);
    StartSound "start_sound" (one: Bool, ent: AnyEnt, channel: Int, sample: Text, volume: Int, attenuation: Num, flags: Int, pitch: Int);
    /// `receiver` is a slot, or 0 for all who can hear it.
    EmitSound2 "emit_sound2" (ent: AnyEnt, receiver: Int, channel: Int, sample: Text, volume: Num, attenuation: Num, flags: Int, pitch: Int, emit_flags: Int, origin: Vec3);
    PlayReliableEvent "play_reliable_event" (player: Player, entity: AnyEnt, event: Int, delay: Num, origin: Vec3, angles: Vec3, fparam1: Num, fparam2: Num, iparam1: Int, iparam2: Int, bparam1: Bool, bparam2: Bool);
    StripUnprintable "strip_unprintable" (text: Text);
    RemoveCommand "remove_command" (name: Text);
    /// The commands and cvars that start with `prefix`, one to a line.
    CommandMatches "command_matches" (prefix: Text);
    /// The command after `after` in name order, the first for an empty one, "" at the end.
    NextCommand "next_command" (after: Text);
    NextCvar "next_cvar" (after: Text);
    /// `buffer` is "serverinfo", "localinfo" or "userinfo" (of `player`).
    SetInfoValue "set_info_value" (buffer: Text, player: AnyEnt, key: Text, value: Text);
    InfoBufferSize "info_buffer_size" (buffer: Text);
    /// The whole of an info buffer: "serverinfo", "localinfo" or "userinfo" (of `player`).
    InfoBuffer "info_buffer" (buffer: Text, player: AnyEnt);
    /// A map setting of an object, as the map would give it. Set before the object spawns,
    /// it counts at its spawn.
    SetKey "set_key" (ent: AnyEnt, key: Text, value: Text);
    /// Gives an object another class name. Searches and hooks by class see the new one;
    /// the object goes on behaving as before. Not for players and the world.
    SetClass "set_class" (ent: Ent, class: Text);
    SetSize "set_size" (ent: Ent, mins: Vec3, maxs: Vec3);
    /// The object thinks, touches `other` or is used now, at the queue's point.
    CallThink "call_think" (ent: Ent);
    CallTouch "call_touch" (ent: Ent, other: AnyEnt);
    CallUse "call_use" (ent: Ent, activator: AnyEnt);
    /// One number of a weapon class as this map has it: "clip", "max_ammo" (-1 for a
    /// weapon without), "slot" (1 to 5), "position", "flags" or "weight".
    ItemInfo "item_info" (class: Text, field: Text);
    /// Changes one of them until the map changes, and tells the clients.
    SetItemInfo "set_item_info" (class: Text, field: Text, value: Int);
    /// Tells one client that the weapons of a class take their icons and crosshairs from
    /// `sprites/<list>.txt`. An empty `list` gives it back the class's own.
    SetWeaponHud "set_weapon_hud" (player: Player, class: Text, list: Text);
    /// Runs an event of the object's own, through the hooks or without them: "think",
    /// "touch", "use" (`other` is what touches or uses), and for the weapon a player
    /// holds "primary_attack", "secondary_attack", "reload", "idle", "deploy", "holster",
    /// "retire", "play_empty_sound" and "reset_empty_sound". The object is also asked
    /// "is_alive", "is_player", "is_bot", "is_net_client", "is_bsp_model", "classify", "center" or "eye_position", with `hooks`
    /// true: the post handler of the question gets the answer.
    CallClass "call_class" (ent: Ent, event: Text, other: AnyEnt, hooks: Bool);
    /// An event of on_precache for the players that `flags` choose.
    PlaybackEvent "playback_event" (flags: Int, invoker: AnyEnt, event: Int, delay: Num, origin: Vec3, angles: Vec3, fparam1: Num, fparam2: Num, iparam1: Int, iparam2: Int, bparam1: Bool, bparam2: Bool);
}

/// A change of a listened cvar, as the engine noted it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CvarChange {
    pub name: String,
    pub old: String,
    pub new: String,
}

/// The cvar names that plugins listen to, shared by the plugin host, which sets them, and the
/// engine's cvars, which note the changes of these names only. A name matches by its exact spelling
/// (Cvar_FireListeners).
#[derive(Debug, Default)]
pub struct CvarWatch {
    /// How many names there are, so that a change costs one load without a listener.
    len: std::sync::atomic::AtomicUsize,
    names: std::sync::Mutex<Vec<String>>,
}

impl CvarWatch {
    pub fn set(&self, names: Vec<String>) {
        let mut mine = self.names.lock().unwrap_or_else(|e| e.into_inner());
        self.len
            .store(names.len(), std::sync::atomic::Ordering::Relaxed);
        *mine = names;
    }

    pub fn watches(&self, name: &str) -> bool {
        self.len.load(std::sync::atomic::Ordering::Relaxed) != 0
            && (self.names.lock().unwrap_or_else(|e| e.into_inner()))
                .iter()
                .any(|n| n == name)
    }
}
