//! The typed transcript the probe writes: one event per decoded server message.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// A session transcript, written as JSON by `probe join --out`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Transcript {
    pub server: String,
    pub events: Vec<Event>,
    /// The map file CRC, before the spawncount munge the `spawn` command carries.
    #[serde(default)]
    pub map_crc: Option<u32>,
}

/// One entity record in a packet-entities message.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct EntityRecord {
    pub num: u16,
    pub removed: bool,
    pub custom: bool,
    /// Origin decoded from the entity delta, when the delta carried it.
    pub origin: Option<[f32; 3]>,
    /// The entity's full state after this record, by delta.lst field name.
    /// Zero fields are left out.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub state: BTreeMap<String, f64>,
}

/// One svc_resourcelist record: a file the client must have, and its precache index.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ResourceRecord {
    /// resourcetype_t: 0 sound, 1 skin, 2 model, 3 decal, 4 generic, 5 event script.
    pub kind: u8,
    /// The index the server numbers this file with in its precache list.
    pub index: u16,
    pub name: String,
    /// Flags as sent (RES_FATALIFMISSING is 1).
    pub flags: u8,
    /// The file size as sent, 24 bits: a size of -1 is 0xff_ffff.
    #[serde(default)]
    pub size: u32,
    /// The MD5 of a RES_CUSTOM resource as hex, empty without one.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub md5: String,
    /// The consistency block (check type, mins, maxs) as hex, empty without one. The
    /// wire carries it munged with the spawn count; this is the block without it.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub reserved: String,
}

/// One svc_spawnbaseline record: the state a client starts an entity from.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct BaselineRecord {
    pub num: u16,
    /// Sent with the custom entity table (FL_CUSTOMENTITY entities).
    pub custom: bool,
    pub modelindex: u16,
    pub origin: [f32; 3],
    pub angles: [f32; 3],
    pub movetype: i32,
    pub solid: i32,
    /// Every field that the delta carried, by delta.lst field name, also one sent as zero.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub state: BTreeMap<String, f64>,
}

/// A decoded server event. Serialized with a `kind` tag.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Event {
    /// S2C_CONNECTION answered the connect packet.
    Connected {
        userid: u32,
    },
    Serverinfo {
        protocol: i32,
        spawncount: i32,
        gamedir: String,
        map: String,
        maxclients: u8,
        playernum: u8,
    },
    Signonnum {
        value: u8,
    },
    /// The server's game time, from svc_time. Volatile.
    Time {
        time: f32,
    },
    Print {
        text: String,
    },
    Stufftext {
        text: String,
    },
    /// svc_clientdata, decoded through the clientdata delta.
    Clientdata {
        origin: [f32; 3],
        health: f32,
        /// DEAD_NO (0) while the player lives.
        deadflag: i32,
        /// Player flags (FL_FROZEN is 64, FL_ONGROUND is 512).
        flags: i32,
        /// Player maxspeed: 1 during the CS freeze period, the weapon speed after it.
        maxspeed: f32,
        delta_sequence: i32,
        /// Player velocity, as the wire carries it (1/8 unit per second).
        velocity: [f32; 3],
        /// view_ofs[2], the eye height over the origin (1/4 unit on the wire).
        view_ofs_z: f32,
        /// bInDuck: the duck is in progress.
        in_duck: i32,
        /// flDuckTime, msec.
        duck_time: i32,
        waterlevel: i32,
        waterjumptime: i32,
        swim_time: i32,
    },
    /// The server acknowledged every scripted usercmd up to and including
    /// `cmd` (0-based, script order). The server runs a usercmd when it
    /// receives it, so the clientdata before this event is the state after
    /// that command. This is how runs of two servers line up by command.
    CmdAck {
        cmd: u32,
    },
    /// A scripted usercmd as sent: its inputs, in script order. The clientdata before it is the
    /// state the command starts from. `packet` is the outgoing netchan sequence of the packet that
    /// carried it; the server seeds the command with that sequence (`incoming_sequence - cmdnum`),
    /// so a shot can be matched to the server's seed by it.
    Usercmd {
        cmd: u32,
        packet: u32,
        msec: u8,
        viewangles: [f32; 3],
        forward: f32,
        side: f32,
        up: f32,
        buttons: u16,
    },
    /// svc_packetentities or svc_deltapacketentities.
    PacketEntities {
        delta: bool,
        count: u16,
        entities: Vec<EntityRecord>,
    },
    /// svc_resourcelist: every file the client needs, in server order, and the
    /// consistency list the client must check (None when the server sends none).
    Resourcelist {
        resources: Vec<ResourceRecord>,
        consistency: Option<Vec<u16>>,
    },
    /// svc_spawnbaseline: the baselines in entity order, then the instanced ones.
    Spawnbaseline {
        entities: Vec<BaselineRecord>,
        instanced: u32,
        /// `BaselineRecord::state` of each instanced baseline.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        instances: Vec<BTreeMap<String, f64>>,
    },
    /// Every server message, in stream order, before its own event (if any).
    /// Lets the transcript order be compared svc by svc.
    Svc {
        svc: u8,
        /// The bytes of the message after its svc byte, as hex. `probe diff` skips it,
        /// since it compares the decoded fields with a tolerance; `probe compare` reads it.
        #[serde(default, skip_serializing_if = "String::is_empty")]
        raw: String,
        /// Whether the message came in the reliable part of its packet: the part before
        /// svc_time, with which SV_SendClientDatagram starts the unreliable part.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        reliable: bool,
    },
    /// A message the probe frames but does not interpret further.
    Other {
        svc: u8,
        name: String,
    },
    /// A user message (svc >= 64): its registered name, and its payload bytes as
    /// lowercase hex, so a byte difference shows in `probe diff`.
    Usermsg {
        svc: u8,
        name: String,
        body: String,
    },
    /// Something the probe did not decode; the session stops after this.
    DecodeError {
        svc: u8,
        message: String,
    },
    /// The end of a replay, a moment after its last packet: whether the server still
    /// answered, and the last svc_clientdata by field name, zero fields left out. `weapons`
    /// is its weapon_data_t by weapon id.
    End {
        connected: bool,
        clientdata: BTreeMap<String, f64>,
        weapons: BTreeMap<String, BTreeMap<String, f64>>,
    },
    /// Ping and loss from svc_pings. Volatile.
    Ping {
        value: u32,
    },
}

/// `bytes` as lowercase hex.
pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

impl Transcript {
    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).expect("transcript serializes")
    }
}
