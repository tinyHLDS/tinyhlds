//! The engine functions that a plugin calls on the running server, through
//! [`EngineApi`](gs_hooks::surface::EngineApi).

use gs_proto::text::Text as _;
use std::net::{Ipv4Addr, SocketAddrV4};
use std::sync::Arc;

use gs_hooks::actions::{Action, Reply, MAX_QUEUED};
use gs_hooks::surface::{CvarRef, EngineApi as _, EventArgs, MsgDest, ServerBlock};
use gs_proto::bits::BitError;
use gs_proto::delta::{self, Delta};
use gs_proto::info::{info_set_value_for_star_key, info_value_for_key};

use super::{
    delta_named, net, precached, send_user_reg, sendres_burst, sizebuf_bytes, GameDll, GameView,
    SignonApi, SignonInfo, SignonServer, BURST_MAX, MAX_INFO_STRING, SVC_SETPAUSE,
};
use crate::connectionless::Challenges;
use crate::cvars::{Cvar, MAX_LOCALINFO};
use crate::events::EventRecord;
use crate::ipfilter::{self, SharedFilters};
use crate::movevars::Movevars;
use crate::multicast::{self, Audience, Call, Reach};
use crate::net::{Outgoing, MAX_LOOPBACK_MESSAGE};
use crate::precache::MAX_QPATH;
use crate::resources::{self, ResType, Resource, RESOURCE_MAX_COUNT, RES_CHECKFILE};
use crate::sound::{build_sound_msg, Sound};
use crate::svcmd::KickRequest;

/// The room left in the resource list: its entries, and the bits of the `sendres` message,
/// which must stay inside `BURST_MAX`.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct ResourceRoom {
    count: usize,
    bits: usize,
}

impl ResourceRoom {
    pub(super) fn of(info: &SignonInfo) -> ResourceRoom {
        ResourceRoom {
            count: info.data.resources.len(),
            bits: sendres_burst(info, true).map_or(BURST_MAX, |b| b.len()) * 8,
        }
    }

    /// Counts `resource` in, when the list and the message still hold it.
    fn take(&mut self, resource: &Resource) -> Result<(), String> {
        // The count has 12 bits ("Too many resources").
        if self.count >= RESOURCE_MAX_COUNT - 1 {
            return Err("add_resource: too many resources".to_string());
        }
        // Type, name and NUL, index, size, flags, the absent reserved block, and the
        // entry of the consistency list.
        let name = resource.name.raw().len().min(MAX_QPATH - 1);
        let check = if resource.flags & RES_CHECKFILE != 0 {
            12
        } else {
            0
        };
        let bits = self.bits + 4 + 8 * (name + 1) + 12 + 24 + 3 + 1 + check;
        // The bit writer works in whole words.
        if bits > (BURST_MAX - 8) * 8 {
            return Err("add_resource: the resource list is full".to_string());
        }
        (self.count, self.bits) = (self.count + 1, bits);
        Ok(())
    }
}

/// The most questions about clients' cvars that are open; the oldest goes first.
const MAX_QUERIES: usize = 256;
/// The most typed commands that wait for the queue point.
const MAX_TYPED: usize = 64;
const SVC_SENDCVARVALUE2: u8 = 58;

/// A call that changes what only the server holds. It runs after the queued actions.
#[derive(Clone, Debug)]
pub(crate) enum Request {
    Packet(Outgoing),
    Drop(usize, String),
    Pause(bool),
    Movevars,
    AddResource(Resource),
    RemoveCommand(String),
}

/// What the plugin calls read or ask of the server. It is in `MsgQueues`, which every view of
/// the engine reaches.
#[derive(Clone, Debug, Default)]
pub(crate) struct PluginShare {
    /// The game's values that plugins read and write by name.
    pub(crate) data: gs_hooks::gamedata::Snapshot,
    /// The delta tables of the server, in the order they were read.
    pub(crate) deltas: Arc<[Delta]>,
    realtime: f64,
    frametime: f64,
    filters: SharedFilters,
    challenges: Challenges,
    consistency_files: Arc<[String]>,
    /// The names of the console's commands, in name order, and the console's count of
    /// changes when they were read.
    commands: Vec<String>,
    commands_generation: u32,
    /// What the resource list of the map still takes.
    pub(super) room: ResourceRoom,
    requests: Vec<Request>,
    /// The questions about a client's cvar with no answer yet: the slot and the number.
    queries: Vec<(usize, i32)>,
    last_query: i32,
    /// The answers that no plugin call has taken.
    pub(super) answers: Vec<(i32, String)>,
    /// The commands to run as if a client typed them: the client and the line.
    pub(super) typed: Vec<(u16, String)>,
}

impl PluginShare {
    /// The lists that banid and addip fill.
    pub(super) fn filters(&self) -> &SharedFilters {
        &self.filters
    }

    pub(super) fn realtime(&self) -> f64 {
        self.realtime
    }

    pub(super) fn frametime(&self) -> f64 {
        self.frametime
    }

    /// Keeps the value a client of `slot` gave for question `id`. An answer to nothing that
    /// was asked is dropped.
    pub(super) fn answered(&mut self, slot: usize, id: i32, value: &str) {
        let Some(open) = self.queries.iter().position(|&q| q == (slot, id)) else {
            return;
        };
        self.queries.remove(open);
        if self.answers.len() < MAX_QUERIES {
            self.answers.push((id, value.to_string()));
        }
    }

    #[cfg(test)]
    pub(super) fn set_commands(&mut self, names: &[&str]) {
        self.commands = names.iter().map(|&n| n.to_owned()).collect();
    }
}

impl<G: GameDll + GameView> SignonServer<G> {
    /// What the calls of this tick read. Only a server with plugins pays for it.
    pub(super) fn share_with_plugins(&mut self, realtime: f64, frametime: f64) {
        let share = &mut self.msgs.plugin;
        (share.realtime, share.frametime) = (realtime, frametime);
        share.filters = Arc::clone(&self.ip_filters);
        share.challenges = self.challenges;
        share.consistency_files = Arc::clone(&self.info.data.consistency_files);
        if let Some(run) = &self.console {
            let generation = run.console.command_generation();
            if share.commands_generation != generation {
                share.commands = run.console.command_names();
                share.commands_generation = generation;
            }
        }
    }

    /// Carries out what the plugins' calls asked for.
    pub(super) fn run_plugin_requests(&mut self, out: &mut Vec<Outgoing>) -> Option<BitError> {
        let mut kicks = Vec::new();
        let mut added = Vec::new();
        for request in std::mem::take(&mut self.msgs.plugin.requests) {
            match request {
                Request::Drop(slot, reason) => kicks.push(KickRequest {
                    slot,
                    reason,
                    print: None,
                }),
                // SetServerPause of the engine API.
                Request::Pause(paused) => {
                    self.paused = paused;
                    for (slot, client) in self.clients.iter().enumerate() {
                        if client.is_some() {
                            (self.msgs).add_multicast(
                                slot,
                                true,
                                &[&[SVC_SETPAUSE, u8::from(paused)]],
                            );
                        }
                    }
                }
                Request::Packet(packet) => out.push(packet),
                Request::Movevars => {
                    self.info.data.movevars = Movevars::from_cvars(&self.cvars);
                }
                Request::AddResource(resource) => self.add_plugin_resource(resource, &mut added),
                Request::RemoveCommand(name) => {
                    if let Some(run) = &mut self.console {
                        run.console.remove_command(&name);
                        self.msgs.plugin.commands = run.console.command_names();
                    }
                }
            }
        }
        self.append_resources(added);
        self.drop_kicked(kicks, out)
    }

    /// SV_AddResource, through its chain.
    fn add_plugin_resource(&mut self, resource: Resource, out: &mut Vec<Resource>) {
        let name = resource.name.clone();
        net::add_resource::dispatch_split(
            self,
            resource.kind as i32,
            &name,
            resource.size,
            resource.flags,
            resource.index as u32,
            |_, kind, name, size, flags, index| {
                let mut added = [Resource {
                    kind: ResType::from_wire(kind).unwrap_or(resource.kind),
                    name: name.to_string(),
                    size,
                    flags,
                    index: index as usize,
                    ..resource
                }];
                resources::cut_names(&mut added);
                out.extend(added);
            },
        );
    }

    /// Puts the plugins' resources at the end of the list. A hook of the chain may have
    /// changed one since the call was accepted, so the room is taken again.
    fn append_resources(&mut self, added: Vec<Resource>) {
        if added.is_empty() {
            return;
        }
        let mut room = ResourceRoom::of(&self.info);
        let old = self.info.data.resources.iter().cloned();
        let fits = added.into_iter().filter(|resource| {
            let taken = room.take(resource);
            if let Err(why) = &taken {
                self.cvars.log_mut().print(&format!("{why}\n"));
            }
            taken.is_ok()
        });
        self.info.data.resources = old.chain(fits).collect();
        self.msgs.plugin.room = room;
    }
}

impl SignonApi<'_> {
    /// The packet leaves after the queued actions of the tick. Native plugins only.
    pub(super) fn plugin_send_packet(
        &mut self,
        to: SocketAddrV4,
        data: &[u8],
    ) -> Result<(), String> {
        // NET_MAX_MESSAGE, the largest packet the engine takes.
        if data.is_empty() || data.len() > MAX_LOOPBACK_MESSAGE {
            return Err(format!(
                "send_packet: 1 to {MAX_LOOPBACK_MESSAGE} bytes, not {}",
                data.len()
            ));
        }
        let packet = Outgoing {
            to,
            data: data.to_vec(),
        };
        self.request("send_packet", Request::Packet(packet))
    }

    pub(super) fn plugin_reject_connection(
        &mut self,
        to: SocketAddrV4,
        text: &str,
    ) -> Result<(), String> {
        // The text of the original ends at its first NUL.
        let text = text.split('\0').next().unwrap_or_default();
        self.plugin_send_packet(to, &crate::connect::reject(text))
    }

    pub(super) fn plugin_get_challenge(&self, ip: Ipv4Addr) -> i32 {
        self.msgs.plugin.challenges.get(ip)
    }

    pub(super) fn plugin_usercmd_delta(&self) -> Option<&Delta> {
        delta_named(&self.msgs.plugin.deltas, "usercmd_t")
    }

    /// SV_SendUserReg, SV_WriteDeltaDescriptionsToClient and SV_WriteMovevarsToClient into a
    /// buffer of the plugin, by the code of the connect sequence.
    pub(super) fn plugin_server_block(&self, block: ServerBlock) -> Option<Vec<u8>> {
        let mut out = Vec::new();
        match block {
            // The engine API sends the list of the new ones only.
            ServerBlock::UserReg => send_user_reg(&mut out, &self.msgs.untold_new_users()),
            ServerBlock::DeltaDescriptions => {
                if self.msgs.plugin.deltas.is_empty() {
                    return None;
                }
                // The original list has the description that was read last at its head.
                let refs: Vec<&Delta> = self.msgs.plugin.deltas.iter().rev().collect();
                out = sizebuf_bytes(BURST_MAX, |sb| delta::write_svc_deltadescription(sb, &refs));
            }
            ServerBlock::Movevars => Movevars::from_cvars(self.cvars).write(&mut out),
        }
        Some(out)
    }
}

/// The place of an entry after `after` in `names`, which are in name order without case.
fn next_name<'a>(mut names: impl Iterator<Item = &'a str>, after: &str) -> String {
    let found = if after.is_empty() {
        names.next()
    } else {
        (names.find(|n| n.eq_ignore_ascii_case(after))).and_then(|_| names.next())
    };
    found.unwrap_or_default().to_owned()
}

fn info_size(buffer: &str) -> usize {
    if buffer == "localinfo" {
        MAX_LOCALINFO
    } else {
        // MAX_CLIENT_INFO_STRING is MAX_INFO_STRING.
        MAX_INFO_STRING
    }
}

impl SignonApi<'_> {
    /// [`EngineApi::engine_call`](gs_hooks::surface::EngineApi::engine_call). The values passed
    /// the checks of the game's first step.
    pub(super) fn plugin_call(&mut self, call: &Action) -> Result<Reply, String> {
        let int = |n: i32| Ok(Reply::Int(n));
        match call {
            Action::DropClient { slot, reason } => {
                let slot = self.client_slot(*slot)?;
                self.request(call.name(), Request::Drop(slot, reason.clone()))?;
            }
            Action::UpdateUserInfo { slot } => {
                let slot = self.client_slot(*slot)?;
                let info = &mut self.infos[slot];
                (info.sendinfo, info.sendinfo_time) = (true, 0.0);
            }
            Action::FilterUser { id } => {
                let lan = crate::userban::lan(self.cvars);
                let banned = self.cvars.float(CvarRef::Name("sv_filterban"));
                let share = &self.msgs.plugin;
                let mut filters = ipfilter::lock(&share.filters);
                let users = &mut filters.users;
                let hit = crate::userban::filtered(self.hooks, users, id, lan, share.realtime);
                return int(if hit {
                    banned as i32
                } else {
                    i32::from(banned == 0.0)
                });
            }
            // The original also sends a refusal to the address; a plugin sends nothing to it.
            Action::CheckChallenge { address, challenge } => {
                let ip = address.split(':').next().unwrap_or_default();
                let ip: Ipv4Addr = ip.parse().map_err(|_| "not an address".to_string())?;
                return int(i32::from(
                    self.msgs.plugin.challenges.matches(ip, *challenge),
                ));
            }
            Action::SetMovevars {} => self.request(call.name(), Request::Movevars)?,
            Action::SetPause { paused } => {
                self.request(call.name(), Request::Pause(*paused))?;
            }
            // No Steam server, so never secure.
            Action::Secure {} => return int(0),
            Action::BuildNumber {} => return int(crate::buildnum::build_number() as i32),
            // com_clientfallback is only ever cleared.
            Action::ClientFallback {} => return Ok(Reply::Text(String::new())),
            Action::SoundIndex { sample } => {
                return int(precached(&self.precache.sounds)(sample).into());
            }
            Action::ConsistencyFile { filename } => {
                let files = &self.msgs.plugin.consistency_files;
                let listed = files.iter().any(|f| f.eq_ignore_ascii_case(filename));
                return int(i32::from(listed));
            }
            Action::AddResource {
                kind,
                name,
                size,
                flags,
                index,
            } => {
                let resource = Resource {
                    kind: ResType::from_wire(*kind).ok_or("no such resource kind")?,
                    name: name.clone(),
                    size: *size,
                    flags: *flags as u8,
                    index: *index as usize,
                    md5: [0; 16],
                    reserved: [0; 32],
                };
                if self.msgs.plugin.requests.len() < MAX_QUEUED {
                    self.msgs.plugin.room.take(&resource)?;
                }
                self.request(call.name(), Request::AddResource(resource))?;
            }
            Action::StartSound {
                one,
                ent,
                channel,
                sample,
                volume,
                attenuation,
                flags,
                pitch,
            } => self.start_sound(
                *one,
                &Sound {
                    ent: usize::from(*ent),
                    channel: *channel,
                    sample,
                    volume: *volume,
                    attenuation: *attenuation,
                    flags: *flags as u32,
                    pitch: *pitch,
                    origin: [0.0; 3],
                },
            ),
            Action::EmitSound2 { .. } => return int(i32::from(self.emit_sound2(call))),
            Action::PlayReliableEvent {
                player,
                entity,
                event,
                delay,
                origin,
                angles,
                fparam1,
                fparam2,
                iparam1,
                iparam2,
                bparam1,
                bparam2,
            } => {
                let slot = usize::from(*player) - 1;
                if !self.infos[slot].fake {
                    let record = EventRecord {
                        entindex: i32::from(*entity),
                        ducking: 0,
                        args: EventArgs {
                            origin: *origin,
                            angles: *angles,
                            fparam1: *fparam1,
                            fparam2: *fparam2,
                            iparam1: *iparam1,
                            iparam2: *iparam2,
                            bparam1: i32::from(*bparam1),
                            bparam2: i32::from(*bparam2),
                        },
                    };
                    self.play_reliable_event(slot, *event as u16, &record, *delay);
                }
            }
            Action::PlaybackEvent {
                flags,
                invoker,
                event,
                delay,
                origin,
                angles,
                fparam1,
                fparam2,
                iparam1,
                iparam2,
                bparam1,
                bparam2,
            } => {
                let args = EventArgs {
                    origin: *origin,
                    angles: *angles,
                    fparam1: *fparam1,
                    fparam2: *fparam2,
                    iparam1: *iparam1,
                    iparam2: *iparam2,
                    bparam1: i32::from(*bparam1),
                    bparam2: i32::from(*bparam2),
                };
                let by = Some(*invoker).filter(|&e| e != 0);
                self.playback_event(*flags, by, *event as u16, *delay, args);
            }
            Action::StripUnprintable { text } => {
                let mut text = text.clone().raw().into_owned();
                gs_proto::unicode::strip_unprintable(&mut text);
                return Ok(Reply::Text(gs_proto::text::decode(&text).into_owned()));
            }
            Action::RemoveCommand { name } => {
                self.request(call.name(), Request::RemoveCommand(name.clone()))?;
            }
            Action::CommandMatches { prefix } => {
                let names = self.msgs.plugin.commands.iter().map(String::as_str);
                let found: Vec<&str> = names
                    .chain(self.cvars.sorted().map(Cvar::name))
                    .filter(|name| {
                        let name = name.raw();
                        let start = name.get(..prefix.len());
                        !prefix.is_empty()
                            && start.is_some_and(|s| s.eq_ignore_ascii_case(&prefix.raw()))
                    })
                    .collect();
                return Ok(Reply::Text(found.join("\n")));
            }
            Action::NextCommand { after } => {
                let names = self.msgs.plugin.commands.iter().map(String::as_str);
                return Ok(Reply::Text(next_name(names, after)));
            }
            Action::NextCvar { after } => {
                let names = self.cvars.sorted().map(Cvar::name);
                return Ok(Reply::Text(next_name(names, after)));
            }
            Action::SetInfoValue {
                buffer,
                player,
                key,
                value,
            } => {
                let size = info_size(buffer);
                let mut client = None;
                let info = match buffer.as_str() {
                    "serverinfo" => &mut self.cvars.serverinfo,
                    "localinfo" => &mut self.cvars.localinfo,
                    _ => {
                        let slot = self.client_slot((*player).into())?;
                        client = Some(slot);
                        &mut self.infos[slot].ident.userinfo
                    }
                };
                let changed = info_value_for_key(info, &key.raw()) != value.raw();
                let set = info_set_value_for_star_key(info, &key.raw(), &value.raw(), size);
                let done = set.is_ok();
                self.cvars.print_refused(set);
                // The other clients learn a client's new value, as with SetClientKeyValue.
                if let Some(slot) = client.filter(|_| done && changed) {
                    let info = &mut self.infos[slot];
                    (info.sendinfo, info.sendinfo_time) = (true, 0.0);
                }
                return int(i32::from(done));
            }
            Action::InfoBufferSize { buffer } => return int(info_size(buffer) as i32),
            Action::InfoBuffer { buffer, player } => {
                let info = match buffer.as_str() {
                    "serverinfo" => &self.cvars.serverinfo,
                    "localinfo" => &self.cvars.localinfo,
                    _ => {
                        let slot = self.client_slot((*player).into())?;
                        &self.infos[slot].ident.userinfo
                    }
                };
                return Ok(Reply::Text(gs_proto::text::decode(info).into_owned()));
            }
            _ => return Err(format!("{} is no call on the engine", call.name())),
        }
        Ok(Reply::None)
    }

    /// Sends svc_sendcvarvalue2 to the client in edict `ent`.
    pub(super) fn ask_cvar(&mut self, ent: u16, name: &str) -> Option<i32> {
        let slot = self.client_slot(i32::from(ent)).ok()?;
        if self.infos[slot].fake || name.is_empty() || name.raw().len() > 254 || name.contains('\0')
        {
            return None;
        }
        let share = &mut self.msgs.plugin;
        share.last_query = share.last_query.wrapping_add(1).max(1);
        let id = share.last_query;
        if share.queries.len() >= MAX_QUERIES {
            share.queries.remove(0);
        }
        share.queries.push((slot, id));
        let mut body = id.to_le_bytes().to_vec();
        body.extend_from_slice(&name.raw());
        body.push(0);
        self.message(MsgDest::One(ent), SVC_SENDCVARVALUE2, &body);
        Some(id)
    }

    /// Asks the client for his game version, as question `id`.
    pub(super) fn ask_game_version(&mut self, ent: u16, id: i32) {
        let mut body = id.to_le_bytes().to_vec();
        body.extend_from_slice(b"sv_version\0");
        self.message(MsgDest::One(ent), SVC_SENDCVARVALUE2, &body);
    }

    pub(super) fn queue_command(&mut self, ent: u16, line: &str) -> bool {
        let room = self.msgs.plugin.typed.len() < MAX_TYPED;
        let there = self.client_slot(i32::from(ent)).is_ok();
        if room && there {
            self.msgs.plugin.typed.push((ent, line.to_string()));
        }
        room && there
    }

    /// Holds `request` for the queue point, up to [`MAX_QUEUED`] of them.
    fn request(&mut self, name: &str, request: Request) -> Result<(), String> {
        let requests = &mut self.msgs.plugin.requests;
        if requests.len() >= MAX_QUEUED {
            return Err(format!("{name}: too many calls are waiting"));
        }
        requests.push(request);
        Ok(())
    }

    /// The slot of the client number `n`, from 1, connected or not yet.
    fn client_slot(&self, n: i32) -> Result<usize, String> {
        let slot = usize::try_from(n).ok().and_then(|n| n.checked_sub(1));
        slot.filter(|&s| {
            self.infos
                .get(s)
                .is_some_and(|i| i.fake || i.address.is_some() && !i.ident.name.is_empty())
        })
        .ok_or_else(|| format!("there is no client {n}"))
    }

    /// SV_EmitSound2_internal of the engine API.
    fn emit_sound2(&mut self, call: &Action) -> bool {
        const NOPAS: i32 = 1;
        const INVOKER: i32 = 2;
        const USE_ORIGIN: i32 = 4;
        const CHAN_STATIC: i32 = 6;
        const SND_FL_STOP: i32 = 1 << 5;
        let &Action::EmitSound2 {
            ent,
            receiver,
            channel,
            ref sample,
            volume,
            attenuation,
            flags,
            pitch,
            emit_flags,
            origin: given,
        } = call
        else {
            return false;
        };
        let pas = channel != CHAN_STATIC && flags & SND_FL_STOP == 0 && emit_flags & NOPAS == 0;
        let ent = usize::from(ent);
        let origin = match self.edicts.edicts.get(ent) {
            Some(e) if ent != 0 && emit_flags & USE_ORIGIN == 0 => {
                std::array::from_fn(|i| (e.v.maxs[i] + e.v.mins[i]) * 0.5 + e.v.origin[i])
            }
            _ => given,
        };
        let to = match usize::try_from(receiver - 1) {
            Ok(slot) => {
                let fake = self.infos[slot].fake;
                if fake || self.client_slot(receiver).is_err() {
                    return false;
                }
                Some(slot)
            }
            Err(_) => None,
        };
        let sound = Sound {
            ent,
            channel,
            sample,
            volume: (volume * 255.0) as i32,
            attenuation,
            flags: flags as u32,
            pitch,
            origin,
        };
        let Some(bytes) = build_sound_msg(&sound, precached(&self.precache.sounds)) else {
            return false;
        };
        let aud = Audience {
            edicts: self.edicts,
            active: self.active,
            world: self.world,
        };
        let call = Call {
            source: Some(ent),
            origin,
            reach: if pas { Reach::Pas } else { Reach::All },
            one: emit_flags & INVOKER != 0,
            reliable: !pas,
        };
        match to {
            None => multicast::multicast(self.msgs, &aud, call, &[&bytes]),
            // The sound of the receiver itself passes no PAS test and is reliable.
            Some(slot) if !pas || slot + 1 == ent => {
                self.msgs.add_multicast(slot, true, &[&bytes]);
            }
            Some(slot) => {
                // SV_ValidClientMulticast alone: no group filter.
                let mut only = vec![false; aud.active.len()];
                only[slot] = true;
                let test = Call {
                    source: None,
                    one: false,
                    ..call
                };
                let (groupop, proxies) = (self.msgs.groupop, self.msgs.proxies);
                let mut heard = false;
                multicast::visit_reach(&aud, &only, groupop, proxies, &test, |_, ok| heard = ok);
                if !heard {
                    return false;
                }
                self.msgs.add_multicast(slot, false, &[&bytes]);
            }
        }
        true
    }
}
