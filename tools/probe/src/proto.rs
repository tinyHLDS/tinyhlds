//! Server-to-client message decoding for protocol 48 (GoldSrc, cstrike).
//!
//! The probe reads only what it needs to follow the session: it frames every
//! svc message it knows, decodes the delta streams (entities, clientdata,
//! usercmds) through gs-proto, and stops with a `DecodeError` on anything
//! else.

use std::collections::{BTreeMap, HashMap};

use gs_proto::bits::{BitReader, BitWriter, SizeBuf, PAD, SIZEBUF_ALLOW_OVERFLOW};
use gs_proto::delta::{self, layout, lst, Delta, Field, DT_BYTE, DT_INTEGER, DT_SHORT};
use gs_proto::munge::com_unmunge;

use crate::transcript::{hex, BaselineRecord, EntityRecord, Event, ResourceRecord};

/// Errors from the byte or bit readers and the delta parser.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodeError(pub String);

type R<T> = Result<T, DecodeError>;

fn err<T>(msg: impl Into<String>) -> R<T> {
    Err(DecodeError(msg.into()))
}

/// Byte reader over one (already unmunged) message.
pub struct Rd<'a> {
    pub d: &'a [u8],
    pub pos: usize,
}

impl<'a> Rd<'a> {
    pub fn new(d: &'a [u8], pos: usize) -> Self {
        Self { d, pos }
    }

    pub fn u8(&mut self) -> R<u8> {
        let b = *self
            .d
            .get(self.pos)
            .ok_or_else(|| DecodeError("read past end".into()))?;
        self.pos += 1;
        Ok(b)
    }

    pub fn u16(&mut self) -> R<u16> {
        Ok(u16::from(self.u8()?) | (u16::from(self.u8()?) << 8))
    }

    pub fn i32(&mut self) -> R<i32> {
        let mut v = 0u32;
        for i in 0..4 {
            v |= u32::from(self.u8()?) << (8 * i);
        }
        Ok(v as i32)
    }

    pub fn f32(&mut self) -> R<f32> {
        Ok(f32::from_bits(self.i32()? as u32))
    }

    pub fn string(&mut self) -> R<String> {
        let start = self.pos;
        while self.u8()? != 0 {}
        Ok(String::from_utf8_lossy(&self.d[start..self.pos - 1]).into_owned())
    }

    pub fn skip(&mut self, n: usize) -> R<()> {
        if self.pos + n > self.d.len() {
            return err("skip past end");
        }
        self.pos += n;
        Ok(())
    }

    /// The next `n` bytes, consumed.
    pub fn bytes(&mut self, n: usize) -> R<&'a [u8]> {
        let raw = self
            .d
            .get(self.pos..self.pos + n)
            .ok_or_else(|| DecodeError("bytes past end".into()))?;
        self.pos += n;
        Ok(raw)
    }

    /// Runs `f` as a bit-stream section starting at the current byte, then
    /// moves past the bytes it used (MSG_StartBitReading / MSG_EndBitReading).
    pub fn bits<T>(&mut self, f: impl FnOnce(&mut BitReader<'_>) -> R<T>) -> R<T> {
        let mut data = self.d.to_vec();
        data.resize(self.d.len() + PAD, 0);
        let sb = SizeBuf::new(data, self.d.len(), self.d.len(), 0);
        let mut br = BitReader::start(&sb, self.pos);
        let out = f(&mut br)?;
        let end = br.end();
        if end.badread {
            return err("bit read past end");
        }
        self.pos = end.readcount;
        Ok(out)
    }
}

/// Reads one bit inside a bit section.
fn bit(br: &mut BitReader<'_>) -> bool {
    br.read_one_bit() != 0
}

/// Errs once a read ran past the message end. From then on every read
/// returns 1, so a loop waiting for an end marker would never stop.
fn past_end(br: &BitReader<'_>) -> R<()> {
    if br.bad_read() {
        return err("bit read past end");
    }
    Ok(())
}

/// Reads a "more follows" bit, stopping at the message end.
fn more(br: &mut BitReader<'_>) -> R<bool> {
    let b = bit(br);
    past_end(br)?;
    Ok(b)
}

/// The delta tables the probe decodes with, read from the game's delta.lst.
pub struct Tables {
    pub entity: Delta,
    pub player: Delta,
    pub custom: Delta,
    pub clientdata: Delta,
    pub weapon: Delta,
    pub usercmd: Delta,
    pub event: Delta,
}

impl Tables {
    pub fn load(lst_text: &str) -> Result<Self, String> {
        let get =
            |name: &str| lst::load(lst_text, name).map_err(|e| format!("delta.lst {name}: {e:?}"));
        Ok(Self {
            entity: get("entity_state_t")?,
            player: get("entity_state_player_t")?,
            custom: get("custom_entity_state_t")?,
            clientdata: get("clientdata_t")?,
            weapon: get("weapon_data_t")?,
            usercmd: get("usercmd_t")?,
            event: get("event_t")?,
        })
    }

    /// Byte size of the struct image a table decodes into.
    pub fn extent(name: &str) -> R<usize> {
        match layout::find(name) {
            Some(t) => Ok(t.extent),
            None => err(format!("no layout for {name}")),
        }
    }
}

/// Decoder state carried across messages.
pub struct Ctx {
    pub tables: Tables,
    /// Entity baselines, keyed by entity number: (custom flag, image).
    pub baselines: HashMap<u16, (bool, Vec<u8>)>,
    /// Instanced baselines from svc_spawnbaseline. Non-zero means the
    /// packet-entity header carries an instance index, which the probe does not use.
    pub instance_count: u32,
    /// The server's player slot count from svc_serverinfo. Entities
    /// 1..=max_clients use the player delta table.
    pub max_clients: u8,
    /// From serverinfo: the key of the consistency blocks in the resource list.
    pub spawncount: i32,
    /// Whether each svc event carries the bytes of its message.
    pub keep_raw: bool,
    /// Frames by the low byte of the server sequence that carried them (the
    /// byte the delta fields on the wire name).
    pub frames: HashMap<u8, Frame>,
    /// Last decoded frame; the next packet starts from its state.
    pub last_frame: Option<u8>,
    /// Last frame that carried packet entities, the delta reference the probe offers with clc_delta
    /// (the client's `cl.validsequence`, set in Xash3D CL_ParsePacketEntities). None until the
    /// first one, so the server's first entity packet is a full one.
    pub valid_frame: Option<u8>,
    /// Message-usertype table: user message id to (name, size). Size 255 is variable length.
    pub usermsgs: BTreeMap<u8, (String, u8)>,
    /// Current frame being built by a packet-entities message.
    pub cur: Frame,
    pub origin_offset: Option<usize>,
    /// Offsets of `health`, `deadflag`, `flags` and `maxspeed` in the clientdata image.
    pub health_offset: Option<usize>,
    pub deadflag_offset: Option<usize>,
    pub flags_offset: Option<usize>,
    pub maxspeed_offset: Option<usize>,
    /// Offsets of the movement fields the replay reads, in the clientdata image.
    pub velocity_offset: Option<usize>,
    pub view_ofs_offset: Option<usize>,
    pub in_duck_offset: Option<usize>,
    pub duck_time_offset: Option<usize>,
    pub waterlevel_offset: Option<usize>,
    pub waterjumptime_offset: Option<usize>,
    pub swim_time_offset: Option<usize>,
    pub spawned: bool,
    /// Whether this client is an HLTV proxy.
    pub proxy: bool,
    /// Resources from svc_resourcelist, indexed as the server numbers them.
    pub resources: Vec<Resource>,
    /// Resource indices the server wants verified (None: no check requested).
    pub consistency: Option<Vec<u16>>,
}

/// RES_CUSTOM: the record carries a 16-byte MD5.
const RES_CUSTOM: u8 = 1 << 2;

/// One svc_resourcelist record. `reserved` is the 32-byte force block for models.
#[derive(Clone, Debug)]
pub struct Resource {
    pub kind: u8,
    pub index: u16,
    pub name: String,
    pub flags: u8,
    pub size: u32,
    pub md5: Vec<u8>,
    pub reserved: Option<[u8; 32]>,
}

/// What one server packet held: its state and the svc numbers seen.
#[derive(Clone, Default)]
pub struct Frame {
    pub entities: BTreeMap<u16, (bool, Vec<u8>)>,
    pub clientdata: Vec<u8>,
    pub weapons: BTreeMap<u8, Vec<u8>>,
}

pub fn svc_name(svc: u8) -> &'static str {
    match svc {
        0 => "bad",
        1 => "nop",
        2 => "disconnect",
        3 => "event",
        4 => "version",
        5 => "setview",
        6 => "sound",
        7 => "time",
        8 => "print",
        9 => "stufftext",
        10 => "setangle",
        11 => "serverinfo",
        12 => "lightstyle",
        13 => "updateuserinfo",
        14 => "deltadescription",
        15 => "clientdata",
        16 => "stopsound",
        17 => "pings",
        21 => "event_reliable",
        22 => "spawnbaseline",
        23 => "temp_entity",
        25 => "signonnum",
        32 => "cdtrack",
        35 => "weaponanim",
        38 => "addangle",
        39 => "newusermsg",
        40 => "packetentities",
        41 => "deltapacketentities",
        42 => "choke",
        43 => "resourcelist",
        45 => "resourcerequest",
        47 => "crosshairangle",
        54 => "sendextrainfo",
        56 => "resourcelocation",
        57 => "sendcvarvalue",
        58 => "sendcvarvalue2",
        _ => "other",
    }
}

impl Ctx {
    /// Forgets everything the previous map sent: baselines, frames, resources and
    /// the spawn state. The server sends them again after a level change.
    pub fn reset_for_new_map(&mut self) {
        self.baselines.clear();
        self.frames.clear();
        self.last_frame = None;
        self.valid_frame = None;
        self.spawned = false;
        self.resources.clear();
        self.consistency = None;
    }

    pub fn new(tables: Tables) -> Self {
        let field = |name: &str| {
            tables
                .clientdata
                .fields()
                .iter()
                .find(|f| f.name == name)
                .map(|f| f.offset)
        };
        let origin_offset = field("origin[0]");
        let health_offset = field("health");
        let deadflag_offset = field("deadflag");
        let flags_offset = field("flags");
        let maxspeed_offset = field("maxspeed");
        let velocity_offset = field("velocity[0]");
        let view_ofs_offset = field("view_ofs[2]");
        let in_duck_offset = field("bInDuck");
        let duck_time_offset = field("flDuckTime");
        let waterlevel_offset = field("waterlevel");
        let waterjumptime_offset = field("waterjumptime");
        let swim_time_offset = field("flSwimTime");
        Self {
            tables,
            baselines: HashMap::new(),
            instance_count: 0,
            max_clients: 0,
            spawncount: 0,
            keep_raw: true,
            frames: HashMap::new(),
            last_frame: None,
            valid_frame: None,
            usermsgs: BTreeMap::new(),
            cur: Frame::default(),
            origin_offset,
            health_offset,
            deadflag_offset,
            flags_offset,
            maxspeed_offset,
            velocity_offset,
            view_ofs_offset,
            in_duck_offset,
            duck_time_offset,
            waterlevel_offset,
            waterjumptime_offset,
            swim_time_offset,
            spawned: false,
            proxy: false,
            resources: Vec::new(),
            consistency: None,
        }
    }

    /// Player check after SV_IsPlayerIndex.
    fn table_for(&self, custom: bool, num: u16) -> &Delta {
        if custom {
            &self.tables.custom
        } else if (1..=u16::from(self.max_clients)).contains(&num) {
            &self.tables.player
        } else {
            &self.tables.entity
        }
    }

    /// Decodes every svc message in `d` from `start`. Returns the events,
    /// or the first decode error with the events decoded before it.
    pub fn decode(&mut self, d: &[u8], start: usize) -> (Vec<Event>, Option<(u8, String)>) {
        let mut rd = Rd::new(d, start);
        let mut events = Vec::new();
        while rd.pos < d.len() {
            let svc = match rd.u8() {
                Ok(s) => s,
                Err(e) => return (events, Some((0, e.0))),
            };
            let (body, at) = (rd.pos, events.len());
            events.push(Event::Svc {
                svc,
                raw: String::new(),
                reliable: false,
            });
            match self.one(svc, &mut rd) {
                Ok(Some(ev)) => events.push(ev),
                Ok(None) => {}
                Err(e) => return (events, Some((svc, e.0))),
            }
            if self.keep_raw {
                if let Event::Svc { raw, .. } = &mut events[at] {
                    *raw = hex(&d[body..rd.pos]);
                }
            }
        }
        (events, None)
    }

    fn one(&mut self, svc: u8, rd: &mut Rd<'_>) -> R<Option<Event>> {
        Ok(Some(match svc {
            1 | 42 => return Ok(None),
            2 => Event::Other {
                svc,
                name: format!("disconnect: {}", rd.string()?),
            },
            5 => {
                rd.u16()?;
                return Ok(None);
            }
            7 => Event::Time { time: rd.f32()? },
            8 => Event::Print { text: rd.string()? },
            9 => Event::Stufftext { text: rd.string()? },
            10 | 38 => {
                // MSG_ReadHiresAngle: one short per angle, here the yaw (setangle sends three).
                let n = if svc == 10 { 3 } else { 1 };
                for _ in 0..n {
                    rd.u16()?;
                }
                return Ok(None);
            }
            11 => {
                let protocol = rd.i32()?;
                let spawncount = rd.i32()?;
                self.spawncount = spawncount;
                rd.i32()?; // mungebuffer
                rd.skip(16)?; // clientdll md5
                let maxclients = rd.u8()?;
                self.max_clients = maxclients;
                let playernum = rd.u8()?;
                rd.u8()?; // gametype
                let gamedir = rd.string()?;
                let _hostname = rd.string()?;
                let map = rd.string()?;
                let _mapcycle = rd.string()?;
                rd.u8()?;
                Event::Serverinfo {
                    protocol,
                    spawncount,
                    gamedir,
                    map,
                    maxclients,
                    playernum,
                }
            }
            12 => {
                rd.u8()?;
                rd.string()?;
                return Ok(None);
            }
            13 => {
                rd.u8()?; // slot
                rd.i32()?; // userid
                rd.string()?;
                rd.skip(16)?;
                return Ok(None);
            }
            14 => {
                self.deltadescription(rd)?;
                return Ok(None);
            }
            // SV_WriteClientdataToMessage stops after the svc byte for a proxy.
            15 if self.proxy => return Ok(None),
            15 => return self.clientdata(rd).map(Some),
            17 => {
                rd.bits(|br| {
                    while more(br)? {
                        br.read_bits(5);
                        br.read_bits(12);
                        br.read_bits(7);
                    }
                    Ok(())
                })?;
                return Ok(None);
            }
            22 => return self.spawnbaseline(rd).map(Some),
            25 => Event::Signonnum { value: rd.u8()? },
            32 => {
                rd.skip(2)?;
                return Ok(None);
            }
            35 => {
                rd.skip(2)?;
                return Ok(None);
            }
            39 => {
                let id = rd.u8()?;
                let size = rd.u8()?;
                let name = rd.string_fixed(16)?;
                self.usermsgs.insert(id, (name, size));
                return Ok(None);
            }
            // svc_roomtype: one short, the room type of the listener.
            37 => {
                rd.skip(2)?;
                Event::Other {
                    svc,
                    name: "roomtype".into(),
                }
            }
            6 => {
                Self::sound(rd)?;
                Event::Other {
                    svc,
                    name: "sound".into(),
                }
            }
            21 => {
                let index = self.event_reliable(rd)?;
                Event::Other {
                    svc,
                    name: format!("event_reliable {index}"),
                }
            }
            40 | 41 => return self.packetentities(rd, svc == 41).map(Some),
            43 => return self.resourcelist(rd).map(Some),
            44 => {
                // 16 floats, footsteps byte, 8 floats, then the sky name.
                rd.skip(16 * 4 + 1 + 8 * 4)?;
                rd.string()?;
                return Ok(None);
            }
            29 => {
                // svc_spawnstaticsound: three 16-bit coords, sound, volume, attenuation, entity,
                // pitch, flags.
                rd.skip(3 * 2 + 2 + 1 + 1 + 2 + 1 + 1)?;
                return Ok(None);
            }
            45 => {
                rd.i32()?;
                rd.i32()?;
                return Ok(None);
            }
            47 => {
                rd.skip(2)?;
                return Ok(None);
            }
            // svc_voiceinit and svc_sendextrainfo: a string and a byte.
            52 | 54 => {
                rd.string()?;
                rd.u8()?;
                return Ok(None);
            }
            56 | 57 => {
                rd.string()?;
                return Ok(None);
            }
            58 => {
                rd.i32()?;
                rd.string()?;
                return Ok(None);
            }
            3 => return event(rd, &self.tables.event, Tables::extent("event_t")?).map(|()| None),
            4 => return version(rd).map(|()| None),
            16 => return stopsound(rd).map(|()| None),
            18 => return particle(rd).map(|()| None),
            23 => return temp_entity(rd).map(|()| None),
            24 => return setpause(rd).map(|()| None),
            26 => return centerprint(rd).map(|()| None),
            30 => return intermission(rd).map(|()| None),
            31 => return finale(rd).map(|()| None),
            33 => return restore(rd).map(|()| None),
            34 => return cutscene(rd).map(|()| None),
            36 => return decalname(rd).map(|()| None),
            46 => return customization(rd).map(|()| None),
            48 => return soundfade(rd).map(|()| None),
            49 => return filetxferfailed(rd).map(|()| None),
            50 => return hltv(rd).map(|()| None),
            51 => return director(rd).map(|()| None),
            53 => return voicedata(rd).map(|()| None),
            55 => return timescale(rd).map(|()| None),
            59 => return exec(rd).map(|()| None),
            s if s >= 64 => {
                let Some((name, size)) = self.usermsgs.get(&s).cloned() else {
                    return err(format!("user message {s} before its newusermsg"));
                };
                let len = if size == 255 {
                    usize::from(rd.u8()?)
                } else {
                    usize::from(size)
                };
                let body = hex(rd.bytes(len)?);
                Event::Usermsg { svc: s, name, body }
            }
            s => {
                return err(format!(
                    "svc {s} ({}) is not decoded by the probe",
                    svc_name(s)
                ))
            }
        }))
    }

    /// svc_deltadescription: name, then per field a delta from a zeroed image
    /// against meta_delta. The probe parses it to keep the stream aligned and
    /// uses the operator's delta.lst for the tables themselves.
    fn deltadescription(&mut self, rd: &mut Rd<'_>) -> R<()> {
        let _table = rd.string()?;
        let meta = delta::meta_delta();
        rd.bits(|br| {
            let count = br.read_bits(16);
            for _ in 0..count {
                let mut img = [0u8; delta::DESC_IMAGE];
                let nulldesc = [0u8; delta::DESC_IMAGE];
                delta::parse_delta(&nulldesc, &mut img, &meta, 0.0, br)
                    .map_err(|e| DecodeError(format!("deltadescription: {e:?}")))?;
            }
            Ok(())
        })
    }

    /// svc_clientdata: optional delta sequence, the clientdata delta, weapons, end bit.
    fn clientdata(&mut self, rd: &mut Rd<'_>) -> R<Event> {
        let clen = Tables::extent("clientdata_t")?;
        let wlen = Tables::extent("weapon_data_t")?;
        // One bit section: the delta flag and sequence, the clientdata delta,
        // the weapon loop and the terminating zero bit (SV_WriteClientdataToMessage).
        let (delta_seq, to, weapons) = rd.bits(|br| {
            let delta_seq: Option<u8> = if bit(br) {
                Some(br.read_bits(8) as u8)
            } else {
                None
            };
            let from_frame = delta_seq.and_then(|s| self.frames.get(&s).cloned());
            let from = from_frame
                .as_ref()
                .map(|f| f.clientdata.clone())
                .filter(|v| v.len() == clen)
                .unwrap_or_else(|| vec![0; clen]);
            let mut to = from.clone();
            let mut weapons: BTreeMap<u8, Vec<u8>> = from_frame
                .as_ref()
                .map(|f| f.weapons.clone())
                .unwrap_or_default();
            delta::parse_delta(&from, &mut to, &self.tables.clientdata, 0.0, br)
                .map_err(|e| DecodeError(format!("clientdata: {e:?}")))?;
            while more(br)? {
                let idx = br.read_bits(6) as u8;
                let wfrom = weapons.get(&idx).cloned().unwrap_or_else(|| vec![0; wlen]);
                let mut wto = wfrom.clone();
                delta::parse_delta(&wfrom, &mut wto, &self.tables.weapon, 0.0, br)
                    .map_err(|e| DecodeError(format!("weapon {idx}: {e:?}")))?;
                weapons.insert(idx, wto);
            }
            Ok((delta_seq, to, weapons))
        })?;
        let origin = self
            .origin_offset
            .map(|o| read_vec3(&to, o))
            .unwrap_or([0.0; 3]);
        let health = self.health_offset.map_or(0.0, |o| read_f32(&to, o));
        let int_at = |o: Option<usize>| {
            o.map_or(0, |o| {
                i32::from_le_bytes([to[o], to[o + 1], to[o + 2], to[o + 3]])
            })
        };
        let deadflag = int_at(self.deadflag_offset);
        let flags = int_at(self.flags_offset);
        let maxspeed = self.maxspeed_offset.map_or(0.0, |o| read_f32(&to, o));
        let velocity = self.velocity_offset.map_or([0.0; 3], |o| read_vec3(&to, o));
        let view_ofs_z = self.view_ofs_offset.map_or(0.0, |o| read_f32(&to, o));
        let event = Event::Clientdata {
            origin,
            health,
            deadflag,
            flags,
            maxspeed,
            delta_sequence: delta_seq.map_or(-1, i32::from),
            velocity,
            view_ofs_z,
            in_duck: int_at(self.in_duck_offset),
            duck_time: int_at(self.duck_time_offset),
            waterlevel: int_at(self.waterlevel_offset),
            waterjumptime: int_at(self.waterjumptime_offset),
            swim_time: int_at(self.swim_time_offset),
        };
        self.cur.clientdata = to;
        self.cur.weapons = weapons;
        Ok(event)
    }

    /// svc_spawnbaseline: entity baselines until a 0xFFFF terminator, then instanced baselines.
    fn spawnbaseline(&mut self, rd: &mut Rd<'_>) -> R<Event> {
        let elen = Tables::extent("entity_state_t")?;
        let zero = vec![0u8; elen];
        let mut out: Vec<(u16, bool, Vec<u8>)> = Vec::new();
        let mut records: Vec<BaselineRecord> = Vec::new();
        let mut instances = Vec::new();
        let section = &rd.d[rd.pos..];
        rd.bits(|br| {
            loop {
                past_end(br)?;
                if br.peek_bits(16) == 0xFFFF {
                    br.read_bits(16);
                    break;
                }
                let num = br.read_bits(11) as u16;
                let kind = br.read_bits(2);
                let custom = kind & 1 == 0;
                let table = self.table_for(custom, num);
                let mut img = vec![0u8; elen];
                let start = br.current_bit() as usize;
                delta::parse_delta(&zero, &mut img, table, 0.0, br)
                    .map_err(|e| DecodeError(format!("baseline {num}: {e:?}")))?;
                let state = sent_fields(section, start, table, &img);
                records.push(baseline_record(num, custom, table, &img, state));
                out.push((num, custom, img));
            }
            let n = br.read_bits(6);
            for _ in 0..n {
                let mut img = vec![0u8; elen];
                let start = br.current_bit() as usize;
                let table = &self.tables.entity;
                delta::parse_delta(&zero, &mut img, table, 0.0, br)
                    .map_err(|e| DecodeError(format!("instance baseline: {e:?}")))?;
                instances.push(sent_fields(section, start, table, &img));
            }
            Ok(())
        })?;
        self.instance_count = instances.len() as u32;
        for (n, c, img) in out {
            self.baselines.insert(n, (c, img));
        }
        Ok(Event::Spawnbaseline {
            entities: records,
            instanced: instances.len() as u32,
            instances,
        })
    }

    /// svc_sound: a 9-bit field mask, optional volume, attenuation and pitch
    /// bytes, then channel (3 bits), entity (MAX_EDICT_BITS = 11), sound index
    /// (8 bits, or 16 with SND_FL_LARGE_INDEX) and the origin as bit coords.
    fn sound(rd: &mut Rd<'_>) -> R<()> {
        const SND_FL_VOLUME: u32 = 1 << 0;
        const SND_FL_ATTENUATION: u32 = 1 << 1;
        const SND_FL_LARGE_INDEX: u32 = 1 << 2;
        const SND_FL_PITCH: u32 = 1 << 3;
        rd.bits(|br| {
            let mask = br.read_bits(9);
            if mask & SND_FL_VOLUME != 0 {
                br.read_bits(8);
            }
            if mask & SND_FL_ATTENUATION != 0 {
                br.read_bits(8);
            }
            // channel (3), entity (MAX_EDICT_BITS), sound index (8)
            br.read_bits(3 + 11 + 8);
            if mask & SND_FL_LARGE_INDEX != 0 {
                br.read_bits(8);
            }
            let mut origin = [0.0f32; 3];
            br.read_bit_vec3(&mut origin);
            if mask & SND_FL_PITCH != 0 {
                br.read_bits(8);
            }
            Ok(())
        })
    }

    /// svc_event_reliable: a 10-bit event index, the event_t delta against a
    /// zeroed image, then a delay bit and a 16-bit delay when the bit is set.
    fn event_reliable(&mut self, rd: &mut Rd<'_>) -> R<u16> {
        let elen = Tables::extent("event_t")?;
        let zero = vec![0u8; elen];
        rd.bits(|br| {
            let index = br.read_bits(10) as u16;
            let mut img = vec![0u8; elen];
            delta::parse_delta(&zero, &mut img, &self.tables.event, 0.0, br)
                .map_err(|e| DecodeError(format!("event {index}: {e:?}")))?;
            if bit(br) {
                br.read_bits(16);
            }
            Ok(index)
        })
    }

    /// svc_resourcelist: a count and per-resource records, plus the consistency bits.
    fn resourcelist(&mut self, rd: &mut Rd<'_>) -> R<Event> {
        let (resources, consistency) = rd.bits(|br| {
            let n = br.read_bits(12);
            let mut resources = Vec::with_capacity(n as usize);
            for _ in 0..n {
                let kind = br.read_bits(4) as u8; // resource type
                let mut name = Vec::new();
                loop {
                    past_end(br)?;
                    let c = br.read_bits(8) as u8;
                    if c == 0 {
                        break;
                    }
                    name.push(c);
                }
                let index = br.read_bits(12) as u16;
                let size = br.read_bits(24);
                let flags = br.read_bits(3) as u8;
                let mut md5 = Vec::new();
                // RES_CUSTOM (1 << 2) carries a 16-byte MD5 before the reserved block.
                if flags & RES_CUSTOM != 0 {
                    for _ in 0..16 {
                        md5.push(br.read_bits(8) as u8); // MD5, not checked here
                    }
                }
                let reserved = if bit(br) {
                    let mut r = [0u8; 32];
                    for b in r.iter_mut() {
                        *b = br.read_bits(8) as u8;
                    }
                    Some(r)
                } else {
                    None
                };
                resources.push(Resource {
                    kind,
                    index,
                    name: String::from_utf8_lossy(&name).into_owned(),
                    flags,
                    size,
                    md5,
                    reserved,
                });
            }
            // SV_SendConsistencyList: a presence bit, then per checked
            // resource a flag bit (1 = 5-bit delta, 0 = 10-bit index).
            let mut consistency = None;
            if bit(br) {
                let mut list = Vec::new();
                let mut last = 0u16;
                while more(br)? {
                    let idx = if bit(br) {
                        last + br.read_bits(5) as u16
                    } else {
                        br.read_bits(10) as u16
                    };
                    list.push(idx);
                    last = idx;
                }
                consistency = Some(list);
            }
            Ok((resources, consistency))
        })?;
        let records = resources
            .iter()
            .map(|r| ResourceRecord {
                kind: r.kind,
                index: r.index,
                name: r.name.clone(),
                flags: r.flags,
                size: r.size,
                md5: hex(&r.md5),
                reserved: r.reserved.map_or_else(String::new, |mut block| {
                    com_unmunge(&mut block, self.spawncount);
                    hex(&block)
                }),
            })
            .collect();
        let event = Event::Resourcelist {
            resources: records,
            consistency: consistency.clone(),
        };
        self.resources = resources;
        self.consistency = consistency;
        Ok(event)
    }

    /// svc_packetentities (full) or svc_deltapacketentities.
    fn packetentities(&mut self, rd: &mut Rd<'_>, delta_msg: bool) -> R<Event> {
        let count = rd.u16()?;
        let old_entities = if delta_msg {
            let seq = rd.u8()?;
            match self.frames.get(&seq) {
                Some(f) => f.entities.clone(),
                None => return err(format!("delta packet against unknown frame {seq}")),
            }
        } else {
            BTreeMap::new()
        };
        let mut records = Vec::new();
        let mut next: BTreeMap<u16, (bool, Vec<u8>)> = BTreeMap::new();
        let mut numbase: i32 = 0;
        let instanced = self.instance_count > 0;
        let elen = Tables::extent("entity_state_t")?;
        let mut touched: Vec<u16> = Vec::new();
        rd.bits(|br| {
            loop {
                past_end(br)?;
                if br.peek_bits(16) == 0 {
                    br.read_bits(16);
                    break;
                }
                let mut remove = false;
                let num: i32;
                if delta_msg {
                    remove = bit(br);
                    if !bit(br) {
                        num = numbase + br.read_bits(6) as i32;
                    } else {
                        num = br.read_bits(11) as i32;
                    }
                } else if bit(br) {
                    num = numbase + 1;
                } else if !bit(br) {
                    num = numbase + br.read_bits(6) as i32;
                } else {
                    num = br.read_bits(11) as i32;
                }
                numbase = num;
                let num = u16::try_from(num)
                    .map_err(|_| DecodeError("entity number out of range".into()))?;
                touched.push(num);
                if remove {
                    records.push(EntityRecord {
                        num,
                        removed: true,
                        custom: false,
                        origin: None,
                        state: BTreeMap::new(),
                    });
                    continue;
                }
                let custom = bit(br);
                if instanced && bit(br) {
                    br.read_bits(6);
                }
                if !delta_msg && !instanced && bit(br) {
                    br.read_bits(6);
                }
                let (from, is_custom_base) = match old_entities.get(&num) {
                    Some((c, img)) => (img.clone(), *c),
                    None => match self.baselines.get(&num) {
                        Some((c, img)) => (img.clone(), *c),
                        None => (vec![0u8; elen], custom),
                    },
                };
                let _ = is_custom_base;
                let table = self.table_for(custom, num).clone();
                let mut img = from.clone();
                delta::parse_delta(&from, &mut img, &table, 0.0, br)
                    .map_err(|e| DecodeError(format!("entity {num}: {e:?}")))?;
                // The origin the entity now has, read from its image (entity_state_t origin[0]).
                let origin = table
                    .fields()
                    .iter()
                    .find(|f| f.name == "origin[0]")
                    .map(|f| read_vec3(&img, f.offset));
                let state = table
                    .fields()
                    .iter()
                    .map(|f| (f.name.clone(), image_field(&table, &img, &f.name)))
                    .filter(|(_, v)| *v != 0.0)
                    .collect();
                next.insert(num, (custom, img));
                records.push(EntityRecord {
                    num,
                    removed: false,
                    custom,
                    origin,
                    state,
                });
            }
            Ok(())
        })?;
        // Entities the old frame had and this packet did not mention are unchanged.
        if delta_msg {
            for (n, v) in &old_entities {
                if !touched.contains(n) {
                    next.insert(*n, v.clone());
                }
            }
        }
        self.cur.entities = next;
        Ok(Event::PacketEntities {
            delta: delta_msg,
            count,
            entities: records,
        })
    }
}

impl<'a> Rd<'a> {
    /// A NUL-padded string in a fixed field.
    pub fn string_fixed(&mut self, n: usize) -> R<String> {
        let raw = self
            .d
            .get(self.pos..self.pos + n)
            .ok_or_else(|| DecodeError("fixed string past end".into()))?;
        self.pos += n;
        let end = raw.iter().position(|&b| b == 0).unwrap_or(n);
        Ok(String::from_utf8_lossy(&raw[..end]).into_owned())
    }
}

/// Every field of a struct image that is not zero, by name.
pub fn image_fields(table: &Delta, img: &[u8]) -> BTreeMap<String, f64> {
    table
        .fields()
        .iter()
        .map(|f| (f.name.to_string(), image_field(table, img, &f.name)))
        .filter(|(_, v)| *v != 0.0)
        .collect()
}

/// The named field of a struct image, read as the engine laid it out: the
/// integer types as integers, the rest (float, angle, time window) as floats.
/// Fields the table does not have read as zero.
fn image_field(table: &Delta, img: &[u8], name: &str) -> f64 {
    let Some(f) = table.fields().iter().find(|f| f.name == name) else {
        return 0.0;
    };
    let at = f.offset;
    let bytes = |n: usize| img.get(at..at + n);
    let signed = f.is_signed();
    match f.base() {
        DT_BYTE => bytes(1).map_or(0.0, |b| {
            if signed {
                f64::from(b[0] as i8)
            } else {
                f64::from(b[0])
            }
        }),
        DT_SHORT => bytes(2).map_or(0.0, |b| {
            let v = [b[0], b[1]];
            if signed {
                f64::from(i16::from_le_bytes(v))
            } else {
                f64::from(u16::from_le_bytes(v))
            }
        }),
        DT_INTEGER => bytes(4).map_or(0.0, |b| {
            let v = [b[0], b[1], b[2], b[3]];
            if signed {
                f64::from(i32::from_le_bytes(v))
            } else {
                f64::from(u32::from_le_bytes(v))
            }
        }),
        _ => bytes(4).map_or(0.0, |b| {
            f64::from(f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
        }),
    }
}

/// One baseline as the transcript records it.
fn baseline_record(
    num: u16,
    custom: bool,
    table: &Delta,
    img: &[u8],
    state: BTreeMap<String, f64>,
) -> BaselineRecord {
    let f = |name: &str| image_field(table, img, name) as f32;
    BaselineRecord {
        num,
        custom,
        modelindex: image_field(table, img, "modelindex") as u16,
        origin: [f("origin[0]"), f("origin[1]"), f("origin[2]")],
        angles: [f("angles[0]"), f("angles[1]"), f("angles[2]")],
        movetype: image_field(table, img, "movetype") as i32,
        solid: image_field(table, img, "solid") as i32,
        state,
    }
}

/// The fields that the delta at the bit `start` of `section` carried, with their values in `img`:
/// three bits with the number of mask bytes, then the mask (DELTA_ParseDelta).
fn sent_fields(section: &[u8], start: usize, table: &Delta, img: &[u8]) -> BTreeMap<String, f64> {
    let bit = |i: usize| section.get(i / 8).map_or(0, |b| b >> (i % 8) & 1);
    let bytes = (0..3).fold(0, |n, i| n | usize::from(bit(start + i)) << i);
    (table.fields().iter().enumerate())
        .filter(|(i, _)| *i < bytes * 8 && bit(start + 3 + i) != 0)
        .map(|(_, f)| (f.name.to_string(), image_field(table, img, &f.name)))
        .collect()
}

fn read_f32(img: &[u8], off: usize) -> f32 {
    f32::from_le_bytes([img[off], img[off + 1], img[off + 2], img[off + 3]])
}

fn read_vec3(img: &[u8], off: usize) -> [f32; 3] {
    [
        read_f32(img, off),
        read_f32(img, off + 4),
        read_f32(img, off + 8),
    ]
}

/// The struct image of one usercmd. `fields` maps a usercmd field name to its value;
/// a name that delta.lst does not have is left out.
pub fn usercmd_image<'a>(
    table: &Delta,
    extent: usize,
    fields: impl IntoIterator<Item = (&'a str, f64)>,
) -> Vec<u8> {
    let mut to = vec![0u8; extent];
    for (name, v) in fields {
        if let Some(f) = table.fields().iter().find(|f| f.name == name) {
            write_field(&mut to, f, v);
        }
    }
    to
}

/// Encodes the usercmd `to` as its own byte-aligned bit section against `from`.
pub fn write_usercmd(table: &Delta, from: &[u8], to: &[u8]) -> Vec<u8> {
    let mut out = SizeBuf::new(vec![0u8; 1024 + PAD], 1024, 0, SIZEBUF_ALLOW_OVERFLOW);
    let mut w = BitWriter::start(&mut out);
    delta::write_delta(from, to, true, table, 0.0, &mut w);
    w.end();
    out.bytes().to_vec()
}

fn write_field(img: &mut [u8], f: &Field, v: f64) {
    // delta.lst fields all carry size 1, so the image width comes from the type.
    let off = f.offset;
    match f.base() {
        DT_BYTE => img[off] = v as i64 as u8,
        DT_SHORT => img[off..off + 2].copy_from_slice(&(v as i64 as i16).to_le_bytes()),
        DT_INTEGER => img[off..off + 4].copy_from_slice(&(v as i64 as i32).to_le_bytes()),
        _ => img[off..off + 4].copy_from_slice(&(v as f32).to_le_bytes()),
    }
}

/// Bytes after the type byte for each temp entity type (TE_MAX = 128).
/// -1 marks a dynamic length, -2 an invalid type.
const TE_LENGTH: [i8; 128] = [
    24, 20, 6, 11, 6, 10, 12, 17, 16, 6, 6, 6, 8, -1, 9, 19, //
    -2, 10, 16, 24, 24, 24, 10, 11, 16, 19, -2, 12, 16, -1, 19, 17, //
    -2, -2, -2, -2, -2, -2, -2, -2, -2, -2, -2, -2, -2, -2, -2, -2, //
    -2, -2, -2, -2, -2, -2, -2, -2, -2, -2, -2, -2, -2, -2, -2, -2, //
    -2, -2, -2, -2, -2, -2, -2, -2, -2, -2, -2, -2, -2, -2, -2, -2, //
    -2, -2, -2, -2, -2, -2, -2, -2, -2, -2, -2, -2, -2, -2, -2, -2, //
    -2, -2, -2, 2, 10, 14, 12, 14, 9, 5, 17, 13, 24, 9, 17, 7, //
    10, 19, 19, 12, 7, 7, 9, 16, 18, 6, 10, 13, 7, 1, 18, 15, //
];

fn version(rd: &mut Rd<'_>) -> R<()> {
    rd.i32()?;
    Ok(())
}

/// A bit section: a 5-bit count, then per event a 10-bit index, an optional 11-bit argument, an
/// optional event_t delta (World::ParseEvent, against a zeroed image) and an optional 16-bit delay.
fn event(rd: &mut Rd<'_>, table: &Delta, elen: usize) -> R<()> {
    let zero = vec![0u8; elen];
    rd.bits(|br| {
        let count = br.read_bits(5);
        for _ in 0..count {
            br.read_bits(10);
            if bit(br) {
                br.read_bits(11);
            }
            if bit(br) {
                let mut img = vec![0u8; elen];
                delta::parse_delta(&zero, &mut img, table, 0.0, br)
                    .map_err(|e| DecodeError(format!("svc_event: {e:?}")))?;
            }
            if bit(br) {
                br.read_bits(16);
            }
        }
        Ok(())
    })
}

fn stopsound(rd: &mut Rd<'_>) -> R<()> {
    rd.u16()?;
    Ok(())
}

fn particle(rd: &mut Rd<'_>) -> R<()> {
    rd.skip(11)
}

fn temp_entity(rd: &mut Rd<'_>) -> R<()> {
    const TE_BSPDECAL: u8 = 13;
    const TE_TEXTMESSAGE: u8 = 29;
    let ty = rd.u8()?;
    let Some(&len) = TE_LENGTH.get(usize::from(ty)) else {
        return err(format!("svc_temp_entity: type {ty} >= TE_MAX"));
    };
    match len {
        -2 => return err(format!("svc_temp_entity: invalid type {ty}")),
        -1 if ty == TE_BSPDECAL => {
            rd.skip(8)?;
            if rd.u16()? != 0 {
                rd.skip(2)?;
            }
        }
        -1 if ty == TE_TEXTMESSAGE => {
            rd.skip(5)?;
            if rd.u8()? == 2 {
                rd.skip(2)?;
            }
            rd.skip(14)?;
            rd.string()?;
        }
        -1 => return err(format!("svc_temp_entity: type {ty} has no dynamic length")),
        n => rd.skip(usize::try_from(n).unwrap_or(0))?,
    }
    Ok(())
}

fn setpause(rd: &mut Rd<'_>) -> R<()> {
    rd.u8()?;
    Ok(())
}

fn centerprint(rd: &mut Rd<'_>) -> R<()> {
    rd.string()?;
    Ok(())
}

fn intermission(_rd: &mut Rd<'_>) -> R<()> {
    Ok(())
}

fn finale(rd: &mut Rd<'_>) -> R<()> {
    rd.string()?;
    Ok(())
}

fn restore(rd: &mut Rd<'_>) -> R<()> {
    rd.string()?;
    let maps = rd.u8()?;
    for _ in 0..maps {
        rd.string()?;
    }
    Ok(())
}

fn cutscene(rd: &mut Rd<'_>) -> R<()> {
    rd.string()?;
    Ok(())
}

fn decalname(rd: &mut Rd<'_>) -> R<()> {
    rd.u8()?;
    rd.string()?;
    Ok(())
}

fn customization(rd: &mut Rd<'_>) -> R<()> {
    rd.u8()?; // player index
    rd.u8()?; // resource type
    rd.string()?;
    rd.u16()?; // resource index
    rd.i32()?; // download size
    let flags = rd.u8()?;
    if flags & RES_CUSTOM != 0 {
        rd.skip(16)?; // MD5
    }
    Ok(())
}

fn soundfade(rd: &mut Rd<'_>) -> R<()> {
    rd.skip(4)
}

fn filetxferfailed(rd: &mut Rd<'_>) -> R<()> {
    rd.string()?;
    Ok(())
}

fn hltv(rd: &mut Rd<'_>) -> R<()> {
    const HLTV_ACTIVE: u8 = 0;
    const HLTV_STATUS: u8 = 1;
    const HLTV_LISTEN: u8 = 2;
    match rd.u8()? {
        HLTV_ACTIVE | HLTV_LISTEN => {}
        // Status without a proxy skips its ten bytes.
        HLTV_STATUS => rd.skip(10)?,
        cmd => return err(format!("svc_hltv: unknown director command {cmd}")),
    }
    Ok(())
}

fn director(rd: &mut Rd<'_>) -> R<()> {
    let len = usize::from(rd.u8()?);
    rd.skip(len)
}

fn voicedata(rd: &mut Rd<'_>) -> R<()> {
    rd.u8()?; // sender index
    let len = usize::from(rd.u16()?);
    rd.skip(len)
}

fn timescale(rd: &mut Rd<'_>) -> R<()> {
    rd.f32()?;
    Ok(())
}

fn exec(rd: &mut Rd<'_>) -> R<()> {
    if rd.u8()? != 0 {
        rd.u8()?; // class script id
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The read position after `f` decodes `d` from byte 0.
    fn pos_after(d: &[u8], f: impl FnOnce(&mut Rd<'_>) -> R<()>) -> usize {
        let mut rd = Rd::new(d, 0);
        f(&mut rd).expect("decodes");
        rd.pos
    }

    /// Bytes written by the engine-style bit writer in `f`.
    fn bit_section(f: impl FnOnce(&mut BitWriter<'_>)) -> Vec<u8> {
        let mut out = SizeBuf::new(vec![0u8; 64 + PAD], 64, 0, SIZEBUF_ALLOW_OVERFLOW);
        let mut w = BitWriter::start(&mut out);
        f(&mut w);
        w.end();
        out.bytes().to_vec()
    }

    fn empty_delta() -> Delta {
        Delta::new(String::new(), String::new(), Vec::new())
    }

    fn textmessage(effect: u8) -> Vec<u8> {
        let mut m = vec![29];
        m.extend([0u8; 5]);
        m.push(effect);
        if effect == 2 {
            m.extend([0u8; 2]);
        }
        m.extend([0u8; 14]);
        m.extend(b"hi\0");
        m
    }

    #[test]
    fn temp_entity_reads_fixed_and_dynamic_lengths() {
        // TE_BEAMPOINTS (type 0): 24 bytes after the type.
        let mut beam = vec![0u8; 25];
        assert_eq!(pos_after(&beam, temp_entity), 25);
        beam.push(0xAA);
        assert_eq!(pos_after(&beam, temp_entity), 25);
        // TE_BSPDECAL (13): 8 bytes and a word; a nonzero word adds 2 bytes.
        let decal = [13, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        assert_eq!(pos_after(&decal, temp_entity), 11);
        let decal_ent = [13, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0];
        assert_eq!(pos_after(&decal_ent, temp_entity), 13);
        // TE_TEXTMESSAGE (29): the string length depends on the effect byte.
        for effect in [0, 2] {
            let m = textmessage(effect);
            assert_eq!(pos_after(&m, temp_entity), m.len());
        }
    }

    #[test]
    fn version_reads_four_bytes() {
        assert_eq!(pos_after(&[48, 0, 0, 0, 9], version), 4);
    }

    /// A decoder for an 8-slot server, the original server's setting.
    fn ctx_8_slots() -> Ctx {
        let lst = include_str!("../../../testdata/delta.lst");
        let mut ctx = Ctx::new(Tables::load(lst).expect("delta.lst loads"));
        ctx.max_clients = 8;
        ctx
    }

    /// Writes one svc_spawnbaseline entry for a normal entity: number,
    /// type bits, then the delta from zero with `modelindex` set.
    fn baseline_entry(ctx: &Ctx, w: &mut BitWriter<'_>, num: u32, modelindex: f64) {
        let table = &ctx.tables.entity;
        let extent = Tables::extent("entity_state_t").expect("extent");
        let mut to = vec![0u8; extent];
        let f = table
            .fields()
            .iter()
            .find(|f| f.name == "modelindex")
            .expect("field");
        write_field(&mut to, f, modelindex);
        w.write_bits(num, 11);
        w.write_bits(1, 2); // ENTITY_NORMAL
        delta::write_delta(&vec![0u8; extent], &to, true, table, 0.0, w);
    }

    #[test]
    fn spawnbaseline_uses_entity_table_past_max_clients() {
        let mut ctx = ctx_8_slots();
        let d = bit_section(|w| {
            baseline_entry(&ctx, w, 9, 5.0);
            w.write_bits(0xFFFF, 16);
            w.write_bits(0, 6); // no instanced baselines
        });
        let mut rd = Rd::new(&d, 0);
        let Event::Spawnbaseline { entities, .. } = ctx.spawnbaseline(&mut rd).expect("decodes")
        else {
            panic!("not a baseline event");
        };
        assert_eq!(entities.len(), 1);
        assert_eq!((entities[0].num, entities[0].modelindex), (9, 5));
        assert_eq!(rd.pos, d.len());
    }

    #[test]
    fn spawnbaseline_without_end_marker_errs() {
        let mut ctx = ctx_8_slots();
        let d = bit_section(|w| baseline_entry(&ctx, w, 9, 5.0));
        assert!(ctx.spawnbaseline(&mut Rd::new(&d, 0)).is_err());
    }

    #[test]
    fn event_walks_the_bit_section() {
        let d = bit_section(|w| {
            w.write_bits(2, 5);
            // Event 1: index, 11-bit argument, empty delta, 16-bit delay.
            w.write_bits(7, 10);
            w.write_one_bit(1);
            w.write_bits(5, 11);
            w.write_one_bit(1);
            w.write_bits(0, 3);
            w.write_one_bit(1);
            w.write_bits(9, 16);
            // Event 2: index only.
            w.write_bits(3, 10);
            w.write_one_bit(0);
            w.write_one_bit(0);
            w.write_one_bit(0);
        });
        assert_eq!(pos_after(&d, |rd| event(rd, &empty_delta(), 0)), d.len());
    }

    /// The original writes 14 bytes after the command byte. A stop has pitch 0, so a reader that
    /// ends early takes the pitch for svc_bad.
    #[test]
    fn spawnstaticsound_reads_the_pitch_and_flags() {
        let mut ctx = ctx_8_slots();
        let mut d = vec![29, 1, 0, 2, 0, 3, 0, 7, 0, 255, 51, 9, 0, 0, 32];
        d.push(1); // svc_nop
        let (_, error) = ctx.decode(&d, 0);
        assert_eq!(error, None);
    }

    #[test]
    fn stopsound_reads_a_short() {
        assert_eq!(pos_after(&[1, 0], stopsound), 2);
    }

    #[test]
    fn particle_skips_eleven_bytes() {
        assert_eq!(pos_after(&[0u8; 11], particle), 11);
    }

    #[test]
    fn setpause_reads_a_byte() {
        assert_eq!(pos_after(&[1], setpause), 1);
    }

    #[test]
    fn centerprint_reads_a_string() {
        assert_eq!(pos_after(b"hello\0", centerprint), 6);
    }

    #[test]
    fn intermission_reads_nothing() {
        assert_eq!(pos_after(&[0xAA], intermission), 0);
    }

    #[test]
    fn finale_reads_a_string() {
        assert_eq!(pos_after(b"end\0", finale), 4);
    }

    #[test]
    fn restore_reads_the_map_list() {
        // "a", two maps "b" and "cc".
        assert_eq!(pos_after(b"a\0\x02b\0cc\0", restore), 8);
    }

    #[test]
    fn usermsg_keeps_its_fixed_size_body_as_hex() {
        let mut ctx = ctx_8_slots();
        ctx.usermsgs.insert(64, ("Geiger".into(), 2));
        let (events, err) = ctx.decode(&[64, 0xab, 0x0f], 0);
        assert!(err.is_none(), "{err:?}");
        assert!(events.contains(&Event::Usermsg {
            svc: 64,
            name: "Geiger".into(),
            body: "ab0f".into(),
        }));
    }

    #[test]
    fn usermsg_with_size_255_reads_its_length_byte_first() {
        let mut ctx = ctx_8_slots();
        ctx.usermsgs.insert(70, ("HudText".into(), 255));
        let (events, err) = ctx.decode(&[70, 2, 0x01, 0x80], 0);
        assert!(err.is_none(), "{err:?}");
        assert!(events.contains(&Event::Usermsg {
            svc: 70,
            name: "HudText".into(),
            body: "0180".into(),
        }));
    }

    #[test]
    fn cutscene_reads_a_string() {
        assert_eq!(pos_after(b"end\0", cutscene), 4);
    }

    #[test]
    fn decalname_reads_index_and_name() {
        assert_eq!(pos_after(b"\x07x\0", decalname), 3);
    }

    #[test]
    fn customization_reads_md5_only_when_custom() {
        let mut plain = vec![1, 2];
        plain.extend(b"a.wav\0");
        plain.extend([0, 0, 0, 0, 0, 0]);
        plain.push(0);
        assert_eq!(pos_after(&plain, customization), 15);
        let mut custom = plain.clone();
        *custom.last_mut().unwrap() = RES_CUSTOM;
        custom.extend([0u8; 16]);
        assert_eq!(pos_after(&custom, customization), 31);
    }

    #[test]
    fn soundfade_reads_four_bytes() {
        assert_eq!(pos_after(&[1, 2, 3, 4, 5], soundfade), 4);
    }

    #[test]
    fn filetxferfailed_reads_a_string() {
        assert_eq!(pos_after(b"x.mdl\0", filetxferfailed), 6);
    }

    #[test]
    fn hltv_reads_by_command() {
        assert_eq!(pos_after(&[0], hltv), 1);
        assert_eq!(pos_after(&[2], hltv), 1);
        let mut status = vec![1];
        status.extend([0u8; 10]);
        assert_eq!(pos_after(&status, hltv), 11);
    }

    #[test]
    fn director_skips_its_length_prefix() {
        assert_eq!(pos_after(&[3, 1, 2, 3], director), 4);
        assert_eq!(pos_after(&[0], director), 1);
    }

    #[test]
    fn voicedata_skips_its_payload() {
        assert_eq!(pos_after(&[1, 2, 0, 9, 9], voicedata), 5);
    }

    #[test]
    fn timescale_reads_a_float() {
        assert_eq!(pos_after(&[0, 0, 128, 63], timescale), 4);
    }

    #[test]
    fn exec_reads_the_optional_script_id() {
        assert_eq!(pos_after(&[0], exec), 1);
        assert_eq!(pos_after(&[1, 7], exec), 2);
    }
}
