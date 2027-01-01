//! The cvar store: the engine's cvar list, read and written by name or by handle.
//!
//! A FCVAR_SERVER change is logged and its engine view broadcasts the matching notice.
//!
//! Layout: `vars` keeps the cvars in registration order, and a handle is the index
//! into it. `sorted` keeps the same handles ordered by name with `Q_stricmp`'s
//! ASCII case folding, so a lookup by name is a binary search that does not allocate.

use gs_hooks::actions::{CvarChange, CvarWatch};
use gs_hooks::surface::{fcvar, CvarHandle, CvarRef};
use gs_proto::info::{
    info_set_value_for_key, info_set_value_for_star_key, TransmittedFields, MAX_INFO_STRING,
};
use gs_proto::strtools::atof;
use gs_proto::text::Text as _;
use gs_proto::unicode;
use std::cmp::Ordering;

use crate::cmd::file_extension;
use crate::svcmd::cut_bytes;

/// `MAX_CVAR_VALUE`. `Cvar_DirectSet_internal`'s local C buffer has room for a trailing NUL,
/// leaving 1023 bytes of value text.
const MAX_CVAR_VALUE: usize = 1024;

/// One cvar. `value` is `atof(string)`, kept in step with `string`.
#[derive(Debug)]
pub struct Cvar {
    name: String,
    string: String,
    value: f32,
    flags: u32,
    /// The least and the most value a plugin allows, kept by every set.
    bounds: (Option<f32>, Option<f32>),
}

impl Cvar {
    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn string(&self) -> &str {
        &self.string
    }

    pub fn flags(&self) -> u32 {
        self.flags
    }

    /// `value`: atof of the string, read when the string was set.
    pub fn value(&self) -> f32 {
        self.value
    }
}

/// The most changes of listened cvars that wait, as while a map loads.
const MAX_CHANGES: usize = 1024;

/// The handles by name, in any letter case. The game asks for its cvars by name many times a
/// frame, and one hash is several times faster than a search of `sorted`.
#[derive(Debug, Default)]
struct Names {
    /// A handle, or `FREE`. A name is at the first free place from its hash on. The length is a
    /// power of two, and at least half of the places are free.
    places: Vec<u32>,
}

impl Names {
    const FREE: u32 = u32::MAX;

    /// The place of `name`: its own, or the free one where it belongs. None: there are no places.
    fn place(&self, vars: &[Cvar], name: &str) -> Option<usize> {
        let last = self.places.len().checked_sub(1)?;
        // FNV-1a, with the letters in lower case.
        let hash = name.bytes().fold(0x811c_9dc5_u32, |hash, b| {
            (hash ^ u32::from(b.to_ascii_lowercase())).wrapping_mul(0x0100_0193)
        });
        let mut at = (hash ^ (hash >> 15)) as usize & last;
        loop {
            let h = self.places[at];
            if h == Self::FREE || vars[h as usize].name.eq_ignore_ascii_case(name) {
                return Some(at);
            }
            at = (at + 1) & last;
        }
    }

    fn find(&self, vars: &[Cvar], name: &str) -> Option<usize> {
        let h = self.places[self.place(vars, name)?];
        (h != Self::FREE).then_some(h as usize)
    }

    /// Adds the last one of `vars`.
    fn add_last(&mut self, vars: &[Cvar]) {
        let mut from = vars.len().saturating_sub(1);
        if self.places.len() < 2 * vars.len() {
            self.places = vec![Self::FREE; (4 * vars.len()).next_power_of_two()];
            from = 0;
        }
        for (h, var) in vars.iter().enumerate().skip(from) {
            if let Some(at) = self.place(vars, &var.name) {
                self.places[at] = h as u32;
            }
        }
    }
}

/// The cvar list. See the module docs for the layout.
#[derive(Debug, Default)]
pub struct Cvars {
    vars: Vec<Cvar>,
    sorted: Vec<u32>,
    names: Names,
    /// FCVAR_USERINFO commands waiting for the sign-on side.
    server_commands: Vec<Vec<u8>>,
    /// FCVAR_SERVER notices waiting for the sign-on side.
    server_notices: Vec<String>,
    /// Counts the changes to FCVAR_SERVER cvars, so the sim thread can tell when the
    /// rules list the net thread answers A2S_RULES with has gone stale.
    server_gen: u64,
    /// Counts the changes to all cvars, for what follows a cvar live.
    change_gen: u64,
    /// The names plugins listen to, and the changes of them that wait for the queue point.
    watch: Option<std::sync::Arc<CvarWatch>>,
    /// The listeners to messages and log lines, kept here as the log is.
    pub(crate) taps: std::sync::Arc<gs_hooks::tap::Taps>,
    changes: Vec<CvarChange>,
    /// The server log, kept with the cvars so that everything that sets a cvar can log it. See
    /// `server_log`.
    pub(crate) log: crate::server_log::ServerLog,
    /// The SERVER_COMMAND text of the chain handlers that a console command reached. The
    /// console moves it to its buffer.
    pub(crate) hook_cmds: crate::cmd::ServerCommands,
    /// Info_Serverinfo, the serverinfo text clients get as `fullserverinfo`. It lives for the
    /// whole process, as the cvars do.
    pub(crate) serverinfo: Vec<u8>,
    /// The keys of the `localinfo` command, which only the console reads.
    pub(crate) localinfo: Vec<u8>,
    /// The userinfo keys that the other clients get, as the last map load read them.
    pub(crate) transmitted: TransmittedFields,
    /// The values that `sys_timescale` and `sv_cheats` changed to, which the players have not
    /// been told yet.
    pub(crate) untold: Vec<(CvarHandle, f32)>,
    /// The uploads that wait for the next map, kept here as the log is. See `hashpak`.
    pub(crate) hpak: crate::hashpak::HpakQueue,
    /// `EngineApi::is_high_rate`, from `+maxfps`.
    pub(crate) is_high_rate: bool,
}

/// `Q_stricmp` order: ASCII case folded, compared byte by byte, without allocating.
fn cmp_ci(a: &str, b: &str) -> Ordering {
    a.bytes()
        .map(|c| c.to_ascii_lowercase())
        .cmp(b.bytes().map(|c| c.to_ascii_lowercase()))
}

/// The name that takes the place of `file` in `mapcyclefile`: it must end in `.txt`, so that
/// no other file shows in the message of the day. None when the name may stay.
fn mapcycle_name(file: &str) -> Option<String> {
    let is_text = |name: &str| file_extension(&name.raw()) == b"txt";
    if is_text(file) {
        return None;
    }
    let name = cut_bytes(&format!("{file}.txt"), 260).to_string();
    Some(if is_text(&name) {
        name
    } else {
        "mapcycle.txt".into()
    })
}

/// The text it gives a float is `%d` when the value is whole to within 1e-6, otherwise `%f`.
pub fn format_float(value: f32) -> String {
    let v = f64::from(value);
    // The i386 build's float-to-int conversion returns INT_MIN for NaN and values outside its
    // signed range. Rust saturates instead, so carry the C result explicitly.
    let whole = if !value.is_finite() || !(i32::MIN as f32..2_147_483_648.0).contains(&value) {
        i32::MIN
    } else {
        value as i32
    };
    let text = if (v - f64::from(whole)).abs() >= 0.000_001 {
        format!("{v:.6}")
    } else {
        whole.to_string()
    };
    cut_bytes(&text, 30).into_owned()
}

/// The C prefix a `const char *` gives Cvar_DirectSet_internal. Rust strings can carry a NUL,
/// but the C entry point cannot see text after it.
fn c_string(value: &str) -> &str {
    value.find('\0').map_or(value, |end| &value[..end])
}

/// Q_IsValidUChar32. Rust strings are valid UTF-8 already, but the original also refuses its two
/// classes of validly-encoded Unicode noncharacters.
fn unicode_validate(value: &str) -> bool {
    value.chars().all(is_valid_uchar32)
}

/// Q_IsValidUChar32.
fn is_valid_uchar32(c: char) -> bool {
    let code = c as u32;
    !(0xfdd0..=0xfdef).contains(&code) && code & 0xffff < 0xfffe
}

/// `FCVAR_PRINTABLEONLY`: valid Unicode is retained verbatim. An empty result becomes "empty". A
/// rejected scalar takes the original ASCII-only fallback.
fn printable_only(value: &str) -> String {
    let value = c_string(value);
    let value = if gs_proto::text::is_utf8(value) && unicode_validate(value) {
        // Q_UnicodeRepair drops the character that the buffer cut.
        gs_proto::text::cut_whole(value, MAX_CVAR_VALUE - 1).to_owned()
    } else {
        value
            .raw()
            .iter()
            .copied()
            .filter(|c| (0x20..=0x7e).contains(c))
            .map(char::from)
            .take(MAX_CVAR_VALUE - 1)
            .collect()
    };
    if value.is_empty() {
        "empty".to_string()
    } else {
        value
    }
}

/// `FCVAR_NOEXTRAWHITESPACE` (Q_StripUnprintableAndSpace): copies to the fixed buffer, removes
/// unprintable UTF-16 characters and U+2026, then trims white space and mean spaces from both ends.
fn strip_unprintable_and_space(value: &str) -> String {
    let value = c_string(value);
    let mut buffer = value.raw().into_owned();
    buffer.truncate(MAX_CVAR_VALUE - 1);
    unicode::strip_unprintable_name(&mut buffer);
    gs_proto::text::decode_vec(buffer)
}

impl Cvars {
    /// An empty list.
    pub fn new() -> Self {
        Self::default()
    }

    /// The serverinfo text.
    pub fn serverinfo(&self) -> &[u8] {
        &self.serverinfo
    }

    /// Puts the game folder in the serverinfo, as COM_SetupDirectories does at start.
    pub fn set_game_folder(&mut self, folder: &str) {
        let (info, folder) = (&mut self.serverinfo, folder.raw());
        let set = info_set_value_for_star_key(info, b"*gamedir", &folder, MAX_INFO_STRING);
        self.print_refused(set);
    }

    /// The console of the server gets the reason why an info string did not take a key.
    pub(crate) fn print_refused(&mut self, set: Result<(), &str>) {
        if let Err(line) = set {
            self.log.print(line);
        }
    }

    /// Reads `sv_tinyhlds_userinfo_transmitted_fields`, as the end of SV_ActivateServer does. A
    /// change counts from the next map.
    pub(crate) fn read_transmitted_fields(&mut self) {
        let cvar = self.string(CvarRef::Name("sv_tinyhlds_userinfo_transmitted_fields"));
        let (fields, refused) = TransmittedFields::new(&cvar.raw());
        self.transmitted = fields;
        for line in refused {
            self.log.print(&line);
        }
    }

    /// This covers only the serverinfo buffer branch, not a client's userinfo buffer.
    pub fn set_serverinfo(&mut self, key: &str, value: &str) {
        let (info, key, value) = (&mut self.serverinfo, key.raw(), value.raw());
        let set = info_set_value_for_key(info, &key, &value, MAX_INFO_STRING);
        self.print_refused(set);
    }

    /// The `serverinfo` command: the key goes in the serverinfo, and the cvar of that name
    /// takes the value with none of Cvar_Set's checks, log lines and hooks.
    pub(crate) fn set_serverinfo_cvar(&mut self, key: &[u8], value: &[u8]) {
        let set = info_set_value_for_key(&mut self.serverinfo, key, value, MAX_INFO_STRING);
        self.print_refused(set);
        let value = gs_proto::text::decode(value);
        if let Ok(pos) = self.search(&gs_proto::text::decode(key)) {
            let cvar = &mut self.vars[self.sorted[pos] as usize];
            cvar.value = atof(value.raw());
            cvar.string = value.into_owned();
            self.change_gen += 1;
            self.server_gen += 1;
        }
    }

    /// The value of a `serverinfo` key, empty without one.
    pub(crate) fn serverinfo_value(&self, key: &str) -> String {
        let value = gs_proto::info::info_value_for_key(&self.serverinfo, &key.raw());
        gs_proto::text::decode(value).into_owned()
    }

    /// The value of a `localinfo` key, empty without one.
    pub(crate) fn localinfo_value(&self, key: &str) -> String {
        let value = gs_proto::info::info_value_for_key(&self.localinfo, &key.raw());
        gs_proto::text::decode(value).into_owned()
    }

    /// The `localinfo` command.
    pub(crate) fn set_localinfo(&mut self, key: &[u8], value: &[u8]) {
        let set = info_set_value_for_key(&mut self.localinfo, key, value, MAX_LOCALINFO);
        self.print_refused(set);
    }

    /// A duplicate keeps its first cvar. A cvar
    /// whose name is already a console command is not linked, just as Cmd_Exists refuses it.
    pub fn register(&mut self, name: &str, default: &str, flags: u32) -> CvarHandle {
        match self.search(name) {
            Ok(pos) => {
                self.log.print(&format!(
                    "Can't register variable \"{name}\", already defined\n"
                ));
                CvarHandle(self.sorted[pos])
            }
            Err(pos) => {
                if crate::cmd::builtin_command_exists(name) {
                    self.log
                        .print(&format!("Cvar_RegisterVariable: \"{name}\" is a command\n"));
                    return CvarHandle(u32::MAX);
                }
                let handle = u32::try_from(self.vars.len()).unwrap_or(u32::MAX);
                self.vars.push(Cvar {
                    name: name.to_string(),
                    string: default.to_string(),
                    value: atof(default),
                    flags,
                    bounds: (None, None),
                });
                self.sorted.insert(pos, handle);
                self.names.add_last(&self.vars);
                CvarHandle(handle)
            }
        }
    }

    /// The least and the most value of `r`.
    pub fn bounds(&self, r: CvarRef<'_>) -> (Option<f32>, Option<f32>) {
        self.get(r).map_or((None, None), |c| c.bounds)
    }

    /// Holds `r` between `min` and `max`, its value of now too.
    pub fn set_bounds(&mut self, r: CvarRef<'_>, min: Option<f32>, max: Option<f32>) {
        let Some(i) = self.index_of(r) else {
            return;
        };
        self.vars[i].bounds = (min, max);
        if let Some(held) = held_number((min, max), &self.vars[i].string) {
            self.set_string(CvarRef::Handle(CvarHandle(i as u32)), &held);
        }
    }

    /// Gives `r` the `FCVAR_*` bits of `flags`.
    pub fn set_flags(&mut self, r: CvarRef<'_>, flags: u32) {
        if let Some(i) = self.index_of(r) {
            self.vars[i].flags = flags;
            self.change_gen += 1;
            self.server_gen += 1;
        }
    }

    /// The handle of the cvar called
    /// `name`, in any letter case.
    pub fn find(&self, name: &str) -> Option<CvarHandle> {
        self.names
            .find(&self.vars, name)
            .map(|i| CvarHandle(i as u32))
    }

    /// The cvar `r` names, or None for an unknown name or a handle past the list.
    pub fn get(&self, r: CvarRef<'_>) -> Option<&Cvar> {
        self.index_of(r).map(|i| &self.vars[i])
    }

    /// The value of `r` as a float. An unknown cvar reads 0, as `Cvar_VariableValue` does. After a
    /// game writes `cvar_t::value` directly, the original engine reparses its string but this reads
    /// the written value.
    pub fn float(&self, r: CvarRef<'_>) -> f32 {
        self.get(r).map_or(0.0, |c| c.value)
    }

    /// The string of `r`. An unknown cvar reads "", as `Cvar_VariableString` does.
    pub fn string(&self, r: CvarRef<'_>) -> &str {
        self.get(r).map_or("", |c| c.string.as_str())
    }

    /// The later plugin hook chain is absent, but its inner direct-set call is below.
    /// Returns whether the
    /// value changed, which is the `changed` test there. An unknown cvar is a no-op and gives
    /// None after Cvar_Set's developer-only diagnostic.
    #[inline]
    pub fn set_string(&mut self, r: CvarRef<'_>, value: &str) -> Option<bool> {
        let Some(i) = self.index_of(r) else {
            if let CvarRef::Name(name) = r {
                self.con_dprintf(&format!("Cvar_Set: variable \"{name}\" not found\n"));
            }
            return None;
        };
        // Cvar_DirectSet_internal receives `const char *`, so no path can observe a suffix after
        // its first NUL.
        let value = c_string(value);
        let held = held_number(self.vars[i].bounds, value);
        let value = held.as_deref().unwrap_or(value);
        let handle = CvarHandle(i as u32);
        let watched = (self.watch.as_ref()).is_some_and(|w| w.watches(&self.vars[i].name));
        let old = watched.then(|| self.vars[i].string.clone());
        let (flags, changed, number) = {
            let cvar = &mut self.vars[i];
            let flags = cvar.flags;
            let (changed, number) =
                if flags & (fcvar::PRINTABLEONLY | fcvar::NOEXTRAWHITESPACE) == 0 {
                    // Cvar strings are owned by the Rust store, so unlike the C heap pointer their
                    // backing allocation cannot escape. Reuse it on the common plain-value path.
                    let changed = cvar.string != value;
                    cvar.value = atof(value);
                    cvar.string.clear();
                    cvar.string.push_str(value);
                    (changed, cvar.value)
                } else {
                    let mut cleaned = if flags & fcvar::PRINTABLEONLY != 0 {
                        printable_only(value)
                    } else {
                        value.to_string()
                    };
                    if flags & fcvar::NOEXTRAWHITESPACE != 0 {
                        cleaned = strip_unprintable_and_space(&cleaned);
                    }
                    let changed = cvar.string != cleaned;
                    cvar.value = atof(&cleaned);
                    cvar.string.clear();
                    cvar.string.push_str(&cleaned);
                    (changed, cvar.value)
                };
            (flags, changed, number)
        };
        self.change_gen += u64::from(changed);
        if self.vars[i].name.eq_ignore_ascii_case("sv_rcon_condebug") {
            self.log.set_packet_condebug(number > 0.0);
        }
        if flags & (fcvar::USERINFO | fcvar::SERVER) != 0 {
            // The dedicated server tells clients a FCVAR_USERINFO value even when its string did
            // not change.
            if flags & fcvar::USERINFO != 0 {
                let name = self.vars[i].name.clone();
                let set = info_set_value_for_key(
                    &mut self.serverinfo,
                    &name.raw(),
                    &self.vars[i].string.raw(),
                    MAX_INFO_STRING,
                );
                self.print_refused(set);
                self.server_commands
                    .push([b"fullserverinfo \"".as_slice(), &self.serverinfo, b"\"\n"].concat());
            }
            if changed && flags & fcvar::SERVER != 0 {
                self.server_gen += 1;
                // The engine view broadcasts the accompanying print.
                if flags & fcvar::UNLOGGED == 0 {
                    let name = self.vars[i].name.clone();
                    let shown = if flags & fcvar::PROTECTED != 0 {
                        "***PROTECTED***".to_owned()
                    } else {
                        self.vars[i].string.clone()
                    };
                    let line = format!("Server cvar \"{name}\" = \"{shown}\"\n");
                    self.log_line(&line.raw());
                    let notice = format!("\"{name}\" changed to \"{shown}\"\n");
                    self.con_dprintf(&cut_bytes(&notice, 1022));
                    self.server_notices.push(notice);
                }
            }
        }
        // Cvar_FireListeners comes after the hooks, so a set that a hook makes is noted first.
        let noted = old.filter(|_| changed).map(|old| CvarChange {
            name: self.vars[i].name.clone(),
            old,
            new: self.vars[i].string.clone(),
        });
        if changed && matches!(handle, SYS_TIMESCALE | SV_CHEATS) {
            self.untold.push((handle, number));
        }
        if changed && handle == MAPCYCLEFILE {
            if let Some(name) = mapcycle_name(&self.vars[i].string) {
                self.set_string(r, &name);
            }
        }
        if let Some(change) = noted {
            if self.changes.len() < MAX_CHANGES {
                self.changes.push(change);
            }
        }
        Some(changed)
    }

    /// Formats `value` and sets it as a string.
    pub fn set_float(&mut self, r: CvarRef<'_>, value: f32) -> Option<bool> {
        self.set_string(r, &format_float(value))
    }

    /// Sets the float of a cvar and nothing else, as a DLL does that writes `cvar_t::value`.
    pub fn write_value(&mut self, r: CvarRef<'_>, value: f32) {
        if let Some(i) = self.index_of(r) {
            self.vars[i].value = value;
        }
    }

    /// The cvars in `Q_stricmp` order. Cvar_RegisterVariable links each new cvar into cvar_vars in
    /// this order, so `SVC_RuleInfo`, `cvarlist` and Log_PrintServerVars all walk them so.
    pub fn sorted(&self) -> impl Iterator<Item = &Cvar> {
        self.sorted.iter().map(|&h| &self.vars[h as usize])
    }

    /// Takes the FCVAR_USERINFO fullserverinfo commands Cvar_DirectSet_internal queued.
    pub(crate) fn take_server_commands(&mut self) -> Vec<Vec<u8>> {
        std::mem::take(&mut self.server_commands)
    }

    /// Takes the FCVAR_SERVER change notices Cvar_DirectSet_internal queued.
    pub(crate) fn take_server_notices(&mut self) -> Vec<String> {
        std::mem::take(&mut self.server_notices)
    }

    /// Sets whose changes are noted.
    pub(crate) fn set_watch(&mut self, watch: Option<std::sync::Arc<CvarWatch>>) {
        self.watch = watch;
    }

    /// The noted changes, oldest first.
    pub(crate) fn take_changes(&mut self) -> Vec<CvarChange> {
        std::mem::take(&mut self.changes)
    }

    /// Changes to FCVAR_SERVER cvars so far. Equal numbers mean the same rules list.
    pub fn server_gen(&self) -> u64 {
        self.server_gen
    }

    /// Changes to any cvar so far, as `server_gen` counts those of FCVAR_SERVER cvars.
    pub fn change_gen(&self) -> u64 {
        self.change_gen
    }

    /// The name and value pairs of A2S_RULES: each FCVAR_SERVER cvar, as
    /// CSteam3Server::NotifyOfLevelChange gives them to Steam. A protected cvar sends "1" when its
    /// value is set and not "none", and "0" otherwise. Steam sorts the names with the letters in
    /// upper case, so `_` comes after them.
    pub fn server_rules(&self) -> Vec<(String, String)> {
        let mut rules: Vec<_> = self
            .sorted()
            .filter(|c| c.flags & fcvar::SERVER != 0)
            .map(|c| {
                let value = if c.flags & fcvar::PROTECTED == 0 {
                    c.string.clone()
                } else if !c.string.is_empty() && !c.string.eq_ignore_ascii_case("none") {
                    "1".to_string()
                } else {
                    "0".to_string()
                };
                (c.name.clone(), value)
            })
            .collect();
        rules.sort_by_cached_key(|(name, _)| name.to_ascii_uppercase());
        rules
    }

    fn search(&self, name: &str) -> Result<usize, usize> {
        self.sorted
            .binary_search_by(|&h| cmp_ci(&self.vars[h as usize].name, name))
    }

    fn index_of(&self, r: CvarRef<'_>) -> Option<usize> {
        match r {
            CvarRef::Name(name) => self.names.find(&self.vars, name),
            CvarRef::Handle(CvarHandle(h)) => {
                let i = h as usize;
                (i < self.vars.len()).then_some(i)
            }
        }
    }
}

pub(crate) const MAX_LOCALINFO: usize = 4096;

/// The engine's own cvars: name, default and flags, in the original's registration order, with the
/// log cvars of Host_InitLocal and SV_Init.
const ENGINE_CVARS: &[(&str, &str, u32)] = &[
    // Registered by Host_InitLocal before SV_Init.
    ("mp_logfile", "1", fcvar::SERVER),
    ("mp_logecho", "1", 0),
    ("sv_log_onefile", "0", 0),
    ("sv_log_singleplayer", "0", 0),
    ("sv_logsecret", "0", 0),
    ("developer", "0", 0),
    // Host_InitLocal.
    ("pausable", "1", fcvar::SERVER),
    // The map loader inhibits SF_NOTINDEATHMATCH entities when nonzero.
    ("deathmatch", "0", fcvar::SERVER),
    ("sv_maxvelocity", "2000", 0),
    ("sv_gravity", "800", fcvar::SERVER),
    ("sv_bounce", "1", fcvar::SERVER),
    ("sv_stepsize", "18", fcvar::SERVER),
    ("sv_friction", "4", fcvar::SERVER),
    ("sv_stopspeed", "100", fcvar::SERVER),
    ("edgefriction", "2", fcvar::SERVER),
    ("sv_maxspeed", "320", fcvar::SERVER),
    ("sv_accelerate", "10", fcvar::SERVER),
    ("mp_footsteps", "1", fcvar::SERVER),
    ("sv_rollspeed", "0.0", 0),
    ("sv_rollangle", "0.0", 0),
    ("sv_lan", "0", 0),
    ("sv_lan_rate", "20000.0", 0),
    ("sv_aim", "1", fcvar::SERVER | fcvar::ARCHIVE),
    ("sv_allow_autoaim", "1", fcvar::SERVER | fcvar::ARCHIVE),
    ("sv_skycolor_r", "0", 0),
    ("sv_skycolor_g", "0", 0),
    ("sv_skycolor_b", "0", 0),
    ("sv_skyvec_x", "0", 0),
    ("sv_skyvec_y", "0", 0),
    ("sv_skyvec_z", "0", 0),
    ("sv_spectatormaxspeed", "500", 0),
    ("sv_airaccelerate", "10", fcvar::SERVER),
    ("sv_wateraccelerate", "10", fcvar::SERVER),
    ("sv_waterfriction", "1", fcvar::SERVER),
    // The client trace mode (1 for the studio hitboxes, 0 for boxes).
    ("sv_clienttrace", "1", fcvar::SERVER),
    // Registered by the dedicated server: EMIT_SOUND_SUIT's volume.
    ("suitvolume", "0.25", fcvar::ARCHIVE),
    // Registered by the dedicated server: the studio hull cache.
    ("r_cachestudio", "1", 0),
    ("sv_zmax", "4096", fcvar::SPONLY),
    ("sv_wateramp", "0", 0),
    ("sv_skyname", "desert", 0),
    // The map cycle file the next map is read from.
    ("mapcyclefile", "mapcycle.txt", 0),
    ("sv_maxupdaterate", "30.0", 0),
    ("sv_minupdaterate", "10.0", 0),
    // The lag compensation cvars read by SV_SetupMove.
    ("sv_unlag", "1", 0),
    ("sv_maxunlag", "0.5", 0),
    ("sv_unlagpush", "0.0", 0),
    ("sv_unlagsamples", "1", 0),
    // Not in the original: poses players as the clients draw them.
    ("sv_drawn_hitboxes", "1", 0),
    // Read by SV_ShouldSendConsistencyList and the game DLL.
    ("mp_consistency", "1", fcvar::SERVER),
    ("max_queries_sec", "3.0", fcvar::SERVER | fcvar::PROTECTED),
    (
        "max_queries_sec_global",
        "30",
        fcvar::SERVER | fcvar::PROTECTED,
    ),
    ("max_queries_window", "60", fcvar::SERVER | fcvar::PROTECTED),
    ("sv_logblocks", "0", fcvar::SERVER),
    ("sv_logrelay", "0", 0),
    ("sv_logbans", "0", 0),
    ("logsdir", "logs", 0),
    ("hostname", "Half-Life", 0),
    ("sv_visiblemaxplayers", "-1", 0),
    ("rcon_password", "", 0),
    ("sv_rcon_minfailures", "5", 0),
    ("sv_rcon_maxfailures", "10", 0),
    ("sv_rcon_minfailuretime", "30", 0),
    ("sv_rcon_banpenalty", "0", 0),
    ("sv_rcon_condebug", "1", 0),
    ("sv_filterban", "1", 0),
    // The cvar_t names are sv_allowdownload, sv_send_resources, sv_allow_dlfile, all with no flags.
    ("sv_allowdownload", "1", 0),
    ("sv_send_resources", "1", 0),
    ("sv_allow_dlfile", "1", 0),
    // Read by every trace.
    ("sv_force_ent_intersection", "0", 0),
    ("sv_tinyhlds_hull_centering", "0", 0),
    ("sv_filetransfercompression", "1", 0),
    ("sv_filetransfermaxsize", "10485760", 0),
    // Registered for `cvarlist`, rcon and config files. Nothing in tinyhlds reads these yet,
    // except where another module names one.
    ("console", "1.0", fcvar::ARCHIVE),
    ("host_speeds", "0", 0),
    ("host_profile", "0", 0),
    ("host_limitlocal", "0", 0),
    ("skill", "1", 0),
    ("coop", "0", fcvar::SERVER),
    ("sys_ticrate", "100.0", 0),
    ("sys_timescale", "1.0", 0),
    ("fps_max", "100.0", fcvar::ARCHIVE),
    ("host_killtime", "0.0", 0),
    ("sv_stats", "1", 0),
    ("fps_override", "0", 0),
    ("host_framerate", "0", 0),
    ("voice_recordtofile", "0", 0),
    ("voice_inputfromfile", "0", 0),
    ("HostMap", "C1A0", 0),
    ("net_log", "0", 0),
    ("net_showpackets", "0", 0),
    ("net_showdrop", "0", 0),
    ("net_drawslider", "0", 0),
    ("net_chokeloop", "0", 0),
    ("sv_net_incoming_decompression", "1", 0),
    ("sv_net_incoming_decompression_max_ratio", "80.0", 0),
    ("sv_net_incoming_decompression_max_size", "65536", 0),
    ("sv_net_incoming_decompression_min_failures", "4", 0),
    ("sv_net_incoming_decompression_max_failures", "10", 0),
    ("sv_net_incoming_decompression_min_failuretime", "0.1", 0),
    ("sv_net_incoming_decompression_punish", "-1", 0),
    // NET_Init. The order is Cvar_RegisterVariable order, not the order of the static cvar_t
    // definitions above.
    ("net_address", "", 0),
    ("ip", "localhost", 0),
    ("ip_hostport", "0", 0),
    ("hostport", "0", 0),
    ("port", "27015", 0),
    ("ip_clientport", "0", 0),
    ("clientport", "27005", 0),
    ("clockwindow", "0.5", 0),
    ("multicastport", "27025", 0),
    ("fakelag", "0.0", 0),
    ("fakeloss", "0.0", 0),
    ("net_graph", "0", fcvar::ARCHIVE),
    ("net_graphwidth", "150", 0),
    ("net_scale", "5", fcvar::ARCHIVE),
    ("net_graphpos", "1", fcvar::ARCHIVE),
    ("sv_tinyhlds_movecmdrate_max_avg", "1800", 0),
    ("sv_tinyhlds_movecmdrate_max_burst", "5500", 0),
    ("sv_tinyhlds_stringcmdrate_max_avg", "250", 0),
    ("sv_tinyhlds_stringcmdrate_max_burst", "500", 0),
    ("sv_tinyhlds_movecmdrate_avg_punish", "5", 0),
    ("sv_tinyhlds_movecmdrate_burst_punish", "5", 0),
    ("sv_tinyhlds_stringcmdrate_avg_punish", "5", 0),
    ("sv_tinyhlds_stringcmdrate_burst_punish", "5", 0),
    ("sv_tinyhlds_dlfile_bucket_size", "0", 0),
    ("sv_tinyhlds_dlfile_refillrate", "50", 0),
    ("sv_tinyhlds_dlfile_punish", "-1", 0),
    ("sv_tinyhlds_movecmd_max_ticks", "24", 0),
    ("sv_tinyhlds_movecmd_max_null_streak", "0", 0),
    ("sv_tinyhlds_movecmd_clamp_interp", "1", 0),
    ("sv_tinyhlds_movecmdtime_samples", "120", 0),
    ("sv_tinyhlds_movecmdtime_max_error", "300", 0),
    ("sv_tinyhlds_movecmdtime_max_scale", "3.0", 0),
    ("sv_tinyhlds_movecmdtime_min_scale", "0.5", 0),
    ("sv_tinyhlds_movecmdtime_punish", "-1", 0),
    ("sv_tinyhlds_movecmdtime_max_warnings", "-1", 0),
    ("motdfile", "motd.txt", 0),
    ("servercfgfile", "server.cfg", 0),
    ("lservercfgfile", "listenserver.cfg", 0),
    ("bannedcfgfile", "banned.cfg", 0),
    ("sv_enableoldqueries", "0", 0),
    ("sv_instancedbaseline", "1", 0),
    ("sv_contact", "", fcvar::SERVER),
    ("sv_minrate", "0", fcvar::SERVER),
    ("sv_maxrate", "0", fcvar::SERVER),
    ("violence_hblood", "1", 0),
    ("violence_ablood", "1", 0),
    ("violence_hgibs", "1", 0),
    ("violence_agibs", "1", 0),
    ("sv_newunit", "0", 0),
    ("sv_timeout", "60", 0),
    ("sv_reconnect_timeout", "30", 0),
    ("sv_failuretime", "0.5", 0),
    ("sv_cheats", "0", fcvar::SERVER),
    ("sv_password", "", fcvar::SERVER | fcvar::PROTECTED),
    ("sv_proxies", "1", fcvar::SERVER),
    ("sv_outofdatetime", "1800", 0),
    ("mapchangecfgfile", "", 0),
    ("sv_send_logos", "1", 0),
    ("sv_allowupload", "1", fcvar::SERVER),
    ("sv_uploadmax", "0.5", fcvar::SERVER),
    ("hpk_maxsize", "4", fcvar::ARCHIVE),
    ("sv_downloadurl", "", fcvar::PROTECTED),
    ("sv_version", "", fcvar::SERVER),
    ("sv_tags", "", 0),
    ("sv_echo_unknown_cmd", "0", 0),
    ("sv_auto_precache_sounds_in_models", "0", 0),
    ("sv_delayed_spray_upload", "0", 0),
    ("sv_tinyhlds_force_dlmax", "0", 0),
    ("listipcfgfile", "listip.cfg", 0),
    ("syserror_logfile", "sys_error.log", 0),
    ("sv_tinyhlds_userinfo_transmitted_fields", "", 0),
    (
        "sv_tinyhlds_attachedentities_playeranimationspeed_fix",
        "0",
        0,
    ),
    ("sv_tinyhlds_local_gametime", "0", 0),
    ("sv_tinyhlds_send_mapcycle", "0", 0),
    ("sv_tinyhlds_maxclients_from_single_ip", "5", 0),
    ("sv_use_entity_file", "0", 0),
    ("sv_usercmd_custom_random_seed", "0", 0),
    ("sv_tinyhlds_allow_large_sprays", "1", 0),
    ("sv_voiceenable", "1", fcvar::SERVER | fcvar::ARCHIVE),
];

/// The cvars with a hook in the engine.
pub(crate) const SV_CHEATS: CvarHandle = engine_cvar("sv_cheats");
const MAPCYCLEFILE: CvarHandle = engine_cvar("mapcyclefile");
pub(crate) const SYS_TIMESCALE: CvarHandle = engine_cvar("sys_timescale");
/// The `g_psv.time` at which the server quits, by itself.
pub(crate) const HOST_KILLTIME: CvarHandle = engine_cvar("host_killtime");

/// The handle `name` has in a list made by `Cvars::engine`, found while compiling, for a
/// cvar that is read too often to look it up by name. An unknown name does not compile.
pub(crate) const fn engine_cvar(name: &str) -> CvarHandle {
    let name = name.as_bytes(); // lossy: a const fn, on a name of the program
    let mut i = 0;
    loop {
        let row = ENGINE_CVARS[i].0.as_bytes(); // lossy: a const fn, on a name of the program
        let mut at = 0;
        while at < name.len() && at < row.len() && row[at] == name[at] {
            at += 1;
        }
        if at == name.len() && at == row.len() {
            return CvarHandle(i as u32);
        }
        i += 1;
    }
}

impl Cvars {
    /// The list with the engine's own cvars registered at their original defaults.
    pub fn engine() -> Self {
        let mut c = Self::new();
        for &(name, default, flags) in ENGINE_CVARS {
            c.register(name, default, flags);
        }
        c
    }
}

/// The text of the bound that `value` is past, or None for a value inside the bounds.
fn held_number(bounds: (Option<f32>, Option<f32>), value: &str) -> Option<String> {
    if bounds == (None, None) {
        return None;
    }
    let number = atof(value);
    let low = bounds.0.filter(|&min| number < min);
    let high = bounds.1.filter(|&max| number > max);
    low.or(high).map(|bound| bound.to_string())
}

#[cfg(test)]
mod tests {
    /// A second row of one name is not registered, so every handle that `engine_cvar` finds
    /// after it names the next cvar.
    #[test]
    fn each_engine_cvar_has_one_row() {
        for (i, row) in super::ENGINE_CVARS.iter().enumerate() {
            let first = super::ENGINE_CVARS.iter().position(|r| r.0 == row.0);
            assert_eq!(first, Some(i), "{}", row.0);
        }
    }

    use super::*;
    use std::sync::{Arc, Mutex};

    #[test]
    fn engine_cvars_have_their_original_defaults_and_flags() {
        let c = Cvars::engine();
        assert_eq!(c.string(CvarRef::Name("SV_GRAVITY")), "800");
        assert_eq!(
            c.get(CvarRef::Name("sv_gravity")).map(Cvar::flags),
            Some(fcvar::SERVER)
        );
        assert_eq!(c.string(CvarRef::Name("sv_zmax")), "4096");
        let protected = fcvar::SERVER | fcvar::PROTECTED;
        assert_eq!(
            c.get(CvarRef::Name("max_queries_sec")).map(Cvar::flags),
            Some(protected)
        );
        assert_eq!(c.string(CvarRef::Name("mp_footsteps")), "1");
    }

    #[test]
    fn linux_cvarlist_registers_fake_lag_but_not_windows_ipx_ports() {
        let c = Cvars::engine();
        assert_eq!(c.string(CvarRef::Name("fakelag")), "0.0");
        assert_eq!(c.string(CvarRef::Name("fakeloss")), "0.0");
        assert_eq!(c.find("ipx_hostport"), None);
        assert_eq!(c.find("ipx_clientport"), None);
    }

    #[test]
    fn net_init_registers_its_linux_cvars_in_source_order() {
        let c = Cvars::engine();
        let is_net_init = |name: &str| {
            matches!(
                name,
                "net_address"
                    | "ip"
                    | "ip_hostport"
                    | "hostport"
                    | "port"
                    | "ip_clientport"
                    | "clientport"
                    | "clockwindow"
                    | "multicastport"
                    | "fakelag"
                    | "fakeloss"
                    | "net_graph"
                    | "net_graphwidth"
                    | "net_scale"
                    | "net_graphpos"
            )
        };
        let got: Vec<(&str, &str, u32)> = c
            .vars
            .iter()
            .filter(|var| is_net_init(var.name()))
            .map(|var| (var.name(), var.string(), var.flags()))
            .collect();
        assert_eq!(
            got,
            [
                ("net_address", "", 0),
                ("ip", "localhost", 0),
                ("ip_hostport", "0", 0),
                ("hostport", "0", 0),
                ("port", "27015", 0),
                ("ip_clientport", "0", 0),
                ("clientport", "27005", 0),
                ("clockwindow", "0.5", 0),
                ("multicastport", "27025", 0),
                ("fakelag", "0.0", 0),
                ("fakeloss", "0.0", 0),
                ("net_graph", "0", fcvar::ARCHIVE),
                ("net_graphwidth", "150", 0),
                ("net_scale", "5", fcvar::ARCHIVE),
                ("net_graphpos", "1", fcvar::ARCHIVE),
            ]
        );
    }

    #[test]
    fn atof_reads_the_longest_numeric_prefix() {
        assert_eq!(atof("0"), 0.0);
        assert_eq!(atof("1.5"), 1.5);
        assert_eq!(atof("abc"), 0.0);
        assert_eq!(atof(" 3"), 3.0);
        assert_eq!(atof("1e3"), 1000.0);
        assert_eq!(atof("1e"), 1.0);
        assert_eq!(atof("-2.5x"), -2.5);
        assert_eq!(atof("."), 0.0);
    }

    /// Cvar_DirectSet reads the text with Q_atof, the atof of glibc.
    #[test]
    fn a_hex_cvar_has_its_value() {
        let mut c = Cvars::engine();
        c.set_string(CvarRef::Name("sv_gravity"), "0x320");
        assert_eq!(c.float(CvarRef::Name("sv_gravity")), 800.0);
    }

    #[test]
    fn float_text_is_whole_or_six_decimals() {
        assert_eq!(format_float(400.0), "400");
        assert_eq!(format_float(1.5), "1.500000");
        assert_eq!(format_float(0.0), "0");
        assert_eq!(format_float(f32::NAN), "-2147483648");
        assert_eq!(format_float(1e30), "100000001504746621987668885504");
        assert_eq!(format_float(-1e25), "-9999999562023526247432192.000");
    }

    #[test]
    fn names_are_case_insensitive_and_a_duplicate_keeps_the_first() {
        let mut c = Cvars::new();
        let h = c.register("sv_gravity", "800", fcvar::SERVER);
        assert_eq!(c.register("SV_GRAVITY", "1", 0), h);
        assert_eq!(c.float(CvarRef::Name("Sv_Gravity")), 800.0);
        assert_eq!(c.find("sv_GRAVITY"), Some(h));
        assert_eq!(
            c.get(CvarRef::Name("sv_gravity")).map(Cvar::flags),
            Some(fcvar::SERVER)
        );
        assert_eq!(c.find("sv_missing"), None);
    }

    /// Cvar_RegisterVariable: both refusal messages go to the console, and neither rejected
    /// registration reaches the cvar list.
    #[test]
    fn registration_refusals_keep_the_existing_cvar_and_command_tables() {
        let mut c = Cvars::new();
        let mut out = String::new();
        let nested = c.log_mut().begin_redirect(&mut out);
        let first = c.register("duplicate", "first", 0);
        assert_eq!(c.register("DUPLICATE", "second", fcvar::SERVER), first);
        let command = c.register("echo", "not a cvar", 0);
        c.log_mut().end_redirect(&mut out, nested);
        assert_eq!(
            out,
            "Can't register variable \"DUPLICATE\", already defined\n\
             Cvar_RegisterVariable: \"echo\" is a command\n"
        );
        assert_eq!(c.string(CvarRef::Handle(first)), "first");
        assert_eq!(c.find("echo"), None);
        assert!(c.get(CvarRef::Handle(command)).is_none());
    }

    /// Cvar_DirectSet_internal receives a C string, so direct game-API assignment stops at NUL just
    /// as the console command path does.
    #[test]
    fn a_direct_cvar_set_stops_at_its_first_nul() {
        let mut c = Cvars::new();
        let value = c.register("plain", "old", 0);
        assert_eq!(
            c.set_string(CvarRef::Handle(value), "first\0second"),
            Some(true)
        );
        assert_eq!(c.string(CvarRef::Handle(value)), "first");
        assert_eq!(c.float(CvarRef::Handle(value)), 0.0);
    }

    #[test]
    fn set_round_trips_by_name_and_by_handle() {
        let mut c = Cvars::new();
        let h = c.register("sv_friction", "4", 0);
        assert_eq!(c.set_float(CvarRef::Name("SV_FRICTION"), 2.5), Some(true));
        assert_eq!(c.string(CvarRef::Handle(h)), "2.500000");
        assert_eq!(c.float(CvarRef::Handle(h)), 2.5);
        assert_eq!(c.set_string(CvarRef::Handle(h), "7"), Some(true));
        assert_eq!(c.set_string(CvarRef::Handle(h), "7"), Some(false));
        assert_eq!(c.float(CvarRef::Name("sv_friction")), 7.0);
        assert_eq!(c.set_string(CvarRef::Name("sv_nope"), "1"), None);
        assert_eq!(c.float(CvarRef::Name("sv_nope")), 0.0);
        assert_eq!(c.string(CvarRef::Name("sv_nope")), "");
    }

    /// SV_BroadcastPrintf: after Log_Printf, the changed line is a developer-only Con_DPrintf. With
    /// logging echoed to the console it follows the server-cvar log line.
    #[test]
    fn server_cvar_changes_echo_to_developer_console_after_the_log_line() {
        use crate::cmd::{Console, Env};
        use crate::server_log::{LocalTime, LogSetup};

        let lines = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&lines);
        let mut c = Cvars::engine();
        c.log_mut().setup(LogSetup {
            game_dir: std::path::PathBuf::new(),
            game: "cstrike".into(),
            version: "1.0.1.4".into(),
            max_clients: 8,
            con: Arc::new(move |_, line: &str| sink.lock().unwrap().push(line.to_owned())),
        });
        c.log_mut().set_clock(Arc::new(|| LocalTime {
            year: 2026,
            mon: 3,
            mday: 7,
            hour: 9,
            min: 5,
            sec: 2,
        }));
        let mut out = String::new();
        let mut env = Env {
            cvars: &mut c,
            files: None,
            out: &mut out,
            sv: None,
            meta: None,
            game: None,
            engine_hooks: None,
        };
        let mut console = Console::new();
        console.add_text(&mut env, b"mp_logfile 0\nlog on\ndeveloper 1\n");
        console.execute(&mut env);
        lines.lock().unwrap().clear();

        c.set_string(CvarRef::Name("sv_gravity"), "700");
        assert_eq!(
            lines.lock().unwrap().as_slice(),
            [
                "L 03/07/2026 - 09:05:02: Server cvar \"sv_gravity\" = \"700\"",
                "\"sv_gravity\" changed to \"700\"",
            ]
        );

        lines.lock().unwrap().clear();
        c.set_string(CvarRef::Name("developer"), "0");
        c.set_string(CvarRef::Name("sv_gravity"), "650");
        assert_eq!(
            lines.lock().unwrap().as_slice(),
            ["L 03/07/2026 - 09:05:02: Server cvar \"sv_gravity\" = \"650\""]
        );

        lines.lock().unwrap().clear();
        c.set_string(CvarRef::Name("developer"), "1");
        let value = "7".repeat(1100);
        let mut notice = format!(r#""sv_gravity" changed to "{value}""#);
        notice.push('\n');
        c.set_string(CvarRef::Name("sv_gravity"), &value);
        let lines = lines.lock().unwrap();
        assert_eq!(
            lines.len(),
            2,
            "the log line and the developer echo are the only console lines"
        );
        assert_eq!(lines[1].len(), 1022);
        assert_eq!(lines[1], cut_bytes(&notice, 1022));
    }

    #[test]
    fn printable_only_keeps_valid_utf8_and_makes_an_empty_value_empty() {
        let mut c = Cvars::new();
        let h = c.register("sv_name", "x", fcvar::PRINTABLEONLY);
        c.set_string(CvarRef::Handle(h), "a\u{1}b\u{7f}c");
        assert_eq!(c.string(CvarRef::Handle(h)), "a\u{1}b\u{7f}c");
        c.set_string(CvarRef::Handle(h), "");
        assert_eq!(c.string(CvarRef::Handle(h)), "empty");
    }

    /// Cvar_DirectSet_internal: a valid UTF-8 value is kept (including non-ASCII bytes), but the
    /// fixed `MAX_CVAR_VALUE` buffer holds at most 1023 bytes.
    #[test]
    fn printable_cvars_keep_valid_utf8_and_stop_at_the_c_buffer_limit() {
        let mut c = Cvars::new();
        let h = c.register("name", "x", fcvar::PRINTABLEONLY);
        c.set_string(CvarRef::Handle(h), " \u{e9}\u{7f} ");
        assert_eq!(c.string(CvarRef::Handle(h)), " \u{e9}\u{7f} ");
        c.set_string(CvarRef::Handle(h), &"\u{e9}".repeat(600));
        assert_eq!(c.string(CvarRef::Handle(h)), "\u{e9}".repeat(511));
    }

    /// Q_UnicodeValidate: Unicode noncharacters make the printable path fall back to its ASCII-only
    /// copy, while valid Cyrillic remains intact.
    #[test]
    fn printable_cvars_reject_unicode_noncharacters() {
        let mut c = Cvars::new();
        let h = c.register("name", "x", fcvar::PRINTABLEONLY);
        c.set_string(CvarRef::Handle(h), "Ж\u{fffe}a");
        assert_eq!(c.string(CvarRef::Handle(h)), "a");
        c.set_string(CvarRef::Handle(h), "Жa");
        assert_eq!(c.string(CvarRef::Handle(h)), "Жa");
    }

    #[test]
    fn no_extra_whitespace_strips_both_ends() {
        let mut c = Cvars::new();
        let h = c.register("sv_tag", "", fcvar::NOEXTRAWHITESPACE);
        c.set_string(CvarRef::Handle(h), "  a b \t");
        assert_eq!(c.string(CvarRef::Handle(h)), "a b");
    }

    /// Cvar_DirectSet_internal: Q_strncpy leaves a partial final UTF-8 character in szNew, and
    /// Q_StripUnprintableAndSpace writes its replacement when it also strips whitespace or an
    /// unprintable UTF-16 unit.
    #[test]
    fn no_extra_whitespace_replaces_a_cut_partial_character_when_it_strips() {
        let mut c = Cvars::new();
        let h = c.register("sv_tag", "", fcvar::NOEXTRAWHITESPACE);
        c.set_string(CvarRef::Handle(h), &format!("  {}", "é".repeat(600)));
        assert_eq!(
            c.string(CvarRef::Handle(h)),
            format!("{}?", "é".repeat(510))
        );
        c.set_string(CvarRef::Handle(h), &"\t€".repeat(400));
        assert_eq!(c.string(CvarRef::Handle(h)), "?");
        c.set_string(
            CvarRef::Handle(h),
            &format!(" {}{}é", "a".repeat(1000), " ".repeat(21)),
        );
        assert_eq!(
            c.string(CvarRef::Handle(h)),
            format!("{}{}?", "a".repeat(1000), " ".repeat(21))
        );
        c.set_string(
            CvarRef::Handle(h),
            &format!(
                "\u{200b}{}{}{}",
                "a".repeat(1000),
                "\u{3000}".repeat(7),
                "é".repeat(2)
            ),
        );
        assert_eq!(
            c.string(CvarRef::Handle(h)),
            format!("{}{}?", "a".repeat(1000), "\u{3000}".repeat(6))
        );
        c.set_string(
            CvarRef::Handle(h),
            &format!("{}{}é", "a".repeat(1000), " ".repeat(22)),
        );
        // The raw trailing 0xC3 stays: nothing is stripped, so nothing is written back.
        assert_eq!(
            c.string(CvarRef::Handle(h)),
            format!(
                "{}{}{}",
                "a".repeat(1000),
                " ".repeat(22),
                gs_proto::text::decode(b"\xc3")
            )
        );
        c.set_string(CvarRef::Handle(h), " \u{fdd0}a");
        assert_eq!(c.string(CvarRef::Handle(h)), "?a");
        c.set_string(CvarRef::Handle(h), "\u{fdd0}a");
        assert_eq!(c.string(CvarRef::Handle(h)), "\u{fdd0}a");
        c.set_string(CvarRef::Handle(h), " \u{1fffe}");
        assert_eq!(c.string(CvarRef::Handle(h)), "?");
        c.set_string(CvarRef::Handle(h), " x\u{fffe}");
        assert_eq!(c.string(CvarRef::Handle(h)), "x?");
    }

    /// Cvar_DirectSet_internal validates the complete input before copying its 1023-byte buffer. A
    /// noncharacter beyond that cut takes the ASCII fallback.
    #[test]
    fn printable_only_validates_before_its_cvar_buffer_cut() {
        let mut c = Cvars::new();
        let h = c.register("sv_name", "x", fcvar::PRINTABLEONLY);
        c.set_string(CvarRef::Handle(h), &format!("{}\u{fffe}", "Ж".repeat(600)));
        assert_eq!(c.string(CvarRef::Handle(h)), "empty");
        c.set_string(CvarRef::Handle(h), &format!("{}\u{fdd0}", "a".repeat(1030)));
        assert_eq!(c.string(CvarRef::Handle(h)), "a".repeat(1023));
    }

    /// Q_StripUnprintableAndSpace: unprintable bytes go away and whitespace at the ends is trimmed,
    /// without dropping printable Unicode in the middle.
    #[test]
    fn no_extra_whitespace_preserves_printable_unicode() {
        let mut c = Cvars::new();
        let h = c.register("sv_tag", "", fcvar::NOEXTRAWHITESPACE);
        c.set_string(CvarRef::Handle(h), "\t \u{3b1}\u{3b2} \u{3b3}\u{2026}\n");
        assert_eq!(c.string(CvarRef::Handle(h)), "\u{3b1}\u{3b2} \u{3b3}");
    }

    /// Q_StripUnprintableAndSpace: its UTF-16 print table drops non-BMP scalars and unprintable BMP
    /// entries before it removes mean spaces at either end.
    #[test]
    fn no_extra_whitespace_uses_the_reference_utf16_print_table() {
        let mut c = Cvars::new();
        let h = c.register("sv_tag", "", fcvar::NOEXTRAWHITESPACE);
        c.set_string(
            CvarRef::Handle(h),
            "a😀b\u{301}\u{200b}\u{fffd}\u{200e}\u{e000}\u{1680}\u{205f}",
        );
        assert_eq!(c.string(CvarRef::Handle(h)), "ab");
        c.set_string(CvarRef::Handle(h), "\u{a0}x\u{3000}");
        assert_eq!(c.string(CvarRef::Handle(h)), "x");
    }

    /// Plain cvars retain their whole engine-provided string, while each fixed-buffer path stops
    /// before byte 1024. Console, config and rcon strings already ended at their first NUL in
    /// Cmd_TokenizeString before they reach this store.
    #[test]
    fn cvar_text_has_an_unbounded_plain_path_and_a_bounded_clean_path() {
        let mut c = Cvars::new();
        let plain = c.register("plain", "", 0);
        let bounded = c.register("bounded", "", fcvar::NOEXTRAWHITESPACE);
        c.set_string(CvarRef::Handle(plain), &"x".repeat(1050));
        c.set_string(CvarRef::Handle(bounded), &"x".repeat(1050));
        assert_eq!(c.string(CvarRef::Handle(plain)), "x".repeat(1050));
        assert_eq!(c.string(CvarRef::Handle(bounded)), "x".repeat(1023));
    }

    /// Cvar_DirectSet_internal: FCVAR_USERINFO changes the dedicated server's info and queues
    /// fullserverinfo even when the cvar's text was unchanged.
    #[test]
    fn userinfo_cvars_update_and_announce_the_server_info_every_time() {
        let mut c = Cvars::new();
        let h = c.register("info_key", "old", fcvar::USERINFO);
        assert_eq!(c.set_string(CvarRef::Handle(h), "new"), Some(true));
        assert_eq!(c.serverinfo(), b"\\info_key\\new");
        assert_eq!(
            c.take_server_commands(),
            vec![b"fullserverinfo \"\\info_key\\new\"\n".to_vec()]
        );
        assert_eq!(c.set_string(CvarRef::Handle(h), "new"), Some(false));
        assert_eq!(
            c.take_server_commands(),
            vec![b"fullserverinfo \"\\info_key\\new\"\n".to_vec()]
        );
    }

    #[test]
    fn a_name_in_any_case_finds_its_cvar_among_many() {
        let mut c = Cvars::new();
        assert_eq!(c.find("sv_0"), None);
        let made: Vec<_> = (0..500)
            .map(|i| c.register(&format!("sv_{i}"), "", 0))
            .collect();
        for (i, &handle) in made.iter().enumerate() {
            assert_eq!(c.find(&format!("SV_{i}")), Some(handle));
        }
        assert_eq!(c.find("sv_500"), None);
        assert_eq!(c.find(""), None);
        assert_eq!(c.register("Sv_7", "", 0), made[7]);
    }

    #[test]
    fn sorted_lists_cvars_in_name_order() {
        let mut c = Cvars::new();
        c.register("sv_b", "", 0);
        c.register("Sv_a", "", 0);
        c.register("sv_c", "", 0);
        let names: Vec<&str> = c.sorted().map(Cvar::name).collect();
        assert_eq!(names, ["Sv_a", "sv_b", "sv_c"]);
    }

    #[test]
    fn server_rules_list_server_cvars_in_name_order_with_protected_as_flag() {
        let mut c = Cvars::new();
        c.register("sv_zeta", "9", fcvar::SERVER);
        c.register("sv_plain", "5", 0);
        c.register("Sv_alpha", "1", fcvar::SERVER);
        c.register("sv_pass", "", fcvar::SERVER | fcvar::PROTECTED);
        c.register("sv_key", "abc", fcvar::SERVER | fcvar::PROTECTED);
        c.register("sv_none", "none", fcvar::SERVER | fcvar::PROTECTED);
        c.register("sv_no_x", "2", fcvar::SERVER);
        // Sorted by name in upper case, where "_" follows "N".
        let expect = vec![
            ("Sv_alpha".to_string(), "1".to_string()),
            ("sv_key".to_string(), "1".to_string()),
            ("sv_none".to_string(), "0".to_string()),
            ("sv_no_x".to_string(), "2".to_string()),
            ("sv_pass".to_string(), "0".to_string()),
            ("sv_zeta".to_string(), "9".to_string()),
        ];
        assert_eq!(c.server_rules(), expect);
    }

    #[test]
    fn server_gen_counts_only_changed_server_cvars() {
        let mut c = Cvars::new();
        let s = c.register("sv_s", "1", fcvar::SERVER);
        let p = c.register("sv_p", "1", 0);
        assert_eq!(c.server_gen(), 0);
        c.set_float(CvarRef::Handle(p), 2.0);
        assert_eq!(c.server_gen(), 0);
        c.set_float(CvarRef::Handle(s), 1.0);
        assert_eq!(c.server_gen(), 0);
        c.set_float(CvarRef::Handle(s), 2.0);
        assert_eq!(c.server_gen(), 1);
    }

    #[test]
    fn a_handle_past_the_list_reads_nothing() {
        let c = Cvars::new();
        assert_eq!(c.float(CvarRef::Handle(CvarHandle(0))), 0.0);
        assert!(c.get(CvarRef::Handle(CvarHandle(3))).is_none());
    }

    /// mapcyclefile_hook_callback
    #[test]
    fn the_map_cycle_is_always_a_txt_file() {
        let mut cvars = Cvars::engine();
        let name = CvarRef::Name("mapcyclefile");
        let long = "x".repeat(257);
        for (value, want) in [
            ("server.cfg", "server.cfg.txt"),
            ("", ".txt"),
            ("foo.TXT", "foo.TXT.txt"),
            ("a.b.txt", "a.b.txt"),
            ("dir.txt/file", "dir.txt/file.txt"),
            (&long, "mapcycle.txt"),
        ] {
            cvars.set_string(name, value);
            assert_eq!(cvars.string(name), want, "{value}");
        }
    }
}
