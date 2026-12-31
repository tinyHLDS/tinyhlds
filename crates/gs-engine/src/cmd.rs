//! The console: the command buffer, the tokenizer, the command table, the built-in
//! commands `exec`, `echo`, `alias` and `wait`, and the cvar fallback.
//!
//! Layout: `buf` is the pending command text, consumed from the front. `commands`
//! is sorted by name, ASCII case folded, as Cmd_InsertCommand keeps it. `aliases`
//! has the newest first, as Cmd_Alias_f prepends them. Output goes to `Env::out`,
//! which is what Con_Printf writes; the caller decides where it ends up.
//!
//! Tokens are bytes, not strings: a command line can come from the network.

use crate::cvars::{Cvar, Cvars};
use crate::fs::GameFs;
use crate::hashpak;
use crate::ipfilter;
use crate::log::Level;
use crate::rcon;
use crate::server_log::{self, ConsoleOutput};
use crate::spawn::{Chains, EngineHooks};
use crate::svcmd::{self, Stop, SvView};
use crate::userban;
use gs_hooks::surface::{CvarRef, EngineApi};
use gs_hooks::{net, NetState};
use gs_proto::info::{info_set_value_for_key, MAX_INFO_STRING};
use gs_proto::strtools::{com_lines, com_parse};
use gs_proto::text::Text as _;
use std::cmp::Ordering;

pub const MAX_CMD_BUFFER: usize = 16384;

/// A pending `Cbuf_AddText` call, or the `Cbuf_Execute` that follows one batch of calls. Calls stay
/// separate because Cbuf admits or refuses each one against the bytes already in the real buffer.
#[derive(Clone, Debug)]
pub(crate) enum ServerCommand {
    Text(Vec<u8>),
    Execute,
}

/// Text that game code has queued while the running console is borrowed.  Only the text since
/// the last SERVER_EXECUTE counts against Cbuf's capacity: that call drains its own batch.
#[derive(Clone, Debug, Default)]
pub struct ServerCommands {
    commands: Vec<ServerCommand>,
    /// The bytes already in Cbuf when the next deferred PF_localcmd_I call arrives.
    batch_bytes: usize,
    /// A server without ConsoleRun has no Cbuf to drain, so its retained command queue is
    /// bounded across SERVER_EXECUTE batches.
    discard: bool,
    /// Text retained across execute boundaries, used only to bound a server without a console.
    queued_bytes: usize,
}

impl ServerCommands {
    #[cfg(test)]
    pub(crate) fn from_text(text: Vec<u8>) -> Self {
        let queued_bytes = text.len();
        ServerCommands {
            batch_bytes: text.len(),
            commands: vec![ServerCommand::Text(text)],
            discard: false,
            queued_bytes,
        }
    }

    /// Records one Cbuf_AddText. The running Console checks its own pending bytes when it
    /// receives each call; this limit keeps a borrowed-console batch bounded meanwhile.
    pub(crate) fn add(&mut self, text: &[u8]) -> bool {
        if self.discard
            && (self.queued_bytes.saturating_add(text.len()) >= MAX_CMD_BUFFER
                || self.commands.len() >= 256)
        {
            return true;
        }
        if self.batch_bytes.saturating_add(text.len()) >= MAX_CMD_BUFFER {
            return false;
        }
        self.batch_bytes += text.len();
        self.queued_bytes += text.len();
        self.commands.push(ServerCommand::Text(text.to_vec()));
        true
    }

    pub(crate) fn execute(&mut self) {
        if self.discard && self.commands.len() >= 256 {
            return;
        }
        self.commands.push(ServerCommand::Execute);
        self.batch_bytes = 0;
    }

    /// The actual Cbuf length after a console run.  The next deferred PF_localcmd_I call must
    /// make the same admission decision that Cbuf_AddText would make against a `wait` tail.
    pub(crate) fn set_buffer_bytes(&mut self, bytes: usize) {
        self.batch_bytes = self
            .commands
            .iter()
            .fold(bytes, |bytes, command| match command {
                ServerCommand::Text(text) => bytes + text.len(),
                ServerCommand::Execute => 0,
            });
    }

    pub(crate) fn set_discard(&mut self, discard: bool) {
        self.discard = discard;
    }

    pub(crate) fn append(&mut self, other: Self) {
        for command in other.commands {
            match command {
                ServerCommand::Text(text) => {
                    self.batch_bytes += text.len();
                    self.queued_bytes += text.len();
                    self.commands.push(ServerCommand::Text(text));
                }
                ServerCommand::Execute => self.execute(),
            }
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.commands.is_empty()
    }

    pub(crate) fn take(&mut self) -> Vec<ServerCommand> {
        self.batch_bytes = 0;
        self.queued_bytes = 0;
        std::mem::take(&mut self.commands)
    }

    /// Takes one Cbuf batch, including the SERVER_EXECUTE that ends it. The next batch stays
    /// queued so it can observe changes (including a kick) from the preceding execute.
    pub(crate) fn take_through_execute(&mut self) -> Vec<ServerCommand> {
        let end = self
            .commands
            .iter()
            .position(|command| matches!(command, ServerCommand::Execute))
            .map_or(self.commands.len(), |at| at + 1);
        let rest = self.commands.split_off(end);
        let taken = std::mem::replace(&mut self.commands, rest);
        self.batch_bytes = self
            .commands
            .iter()
            .fold(0, |bytes, command| match command {
                ServerCommand::Text(text) => bytes + text.len(),
                ServerCommand::Execute => 0,
            });
        self.queued_bytes = self
            .commands
            .iter()
            .filter_map(|command| match command {
                ServerCommand::Text(text) => Some(text.len()),
                ServerCommand::Execute => None,
            })
            .sum();
        taken
    }

    pub(crate) fn has_execute(&self) -> bool {
        self.commands
            .iter()
            .any(|command| matches!(command, ServerCommand::Execute))
    }

    #[cfg(test)]
    pub(crate) fn clear(&mut self) {
        self.commands.clear();
        self.batch_bytes = 0;
        self.queued_bytes = 0;
    }

    #[cfg(test)]
    pub(crate) fn text(&self) -> Vec<u8> {
        self.commands
            .iter()
            .filter_map(|command| match command {
                ServerCommand::Text(text) => Some(text.as_slice()),
                ServerCommand::Execute => None,
            })
            .flatten()
            .copied()
            .collect()
    }
}

/// A destination for commands which a game callback queues while the Console itself is
/// borrowed. Tests and physics use the old byte sink; a running server retains each append and
/// SERVER_EXECUTE boundary in `ServerCommands`.
pub(crate) trait ServerCommandSink {
    fn add(&mut self, text: &[u8]) -> bool;
    fn execute(&mut self);
}

impl ServerCommandSink for ServerCommands {
    fn add(&mut self, text: &[u8]) -> bool {
        ServerCommands::add(self, text)
    }

    fn execute(&mut self) {
        ServerCommands::execute(self);
    }
}

impl ServerCommandSink for Vec<u8> {
    fn add(&mut self, text: &[u8]) -> bool {
        if self.len().saturating_add(text.len()) >= MAX_CMD_BUFFER {
            return false;
        }
        self.extend_from_slice(text);
        true
    }

    fn execute(&mut self) {}
}
pub const MAX_CMD_TOKENS: usize = 80;
pub const MAX_CMD_LINE: usize = 1024;
pub const MAX_ALIAS_NAME: usize = 32;
/// Cmd_TokenizeString refuses a token once its length + 1 reaches this.
const TOKEN_ARGLEN_LIMIT: usize = 516;

/// The names of the cstrike-only aliases that `alias` refuses.
const CSTRIKE_RESERVED_ALIASES: [&str; 5] = [
    "cl_autobuy",
    "cl_rebuy",
    "gl_ztrick",
    "gl_ztrick_old",
    "gl_d3dflip",
];

/// `Cmd_Exists` for the static dedicated command table. Cvar_RegisterVariable has no console in
/// reach, so it makes this check only for the names that Cvar_CmdInit and Host_InitCommands own,
/// and not for those of the game and of plugins.
pub(crate) fn builtin_command_exists(name: &str) -> bool {
    Console::new().has_command(name)
}

/// The `meta` command's host: the words after `meta` in, the text it prints out.
pub type MetaFn<'a> = &'a mut dyn FnMut(&[String]) -> String;

/// The game's console commands: the command's tokens in, with the cvars and the buffer that
/// takes the text the command queues (SERVER_COMMAND). False when the game has no such command.
pub type GameFn<'a> = &'a mut dyn FnMut(&mut Cvars, HostAsk<'_>, &mut ServerCommands) -> bool;

/// What a command asks of the running map.
pub enum HostAsk<'a> {
    /// A command the game registers.
    Command(&'a Args),
    /// The engine and its chains, for a command that reaches a hook.
    Engine(&'a mut dyn FnMut(Chains<'_>)),
}

/// Runs `f` with the engine of the running map. False where no map runs. The text that a
/// handler passes to SERVER_COMMAND here waits in `cvars` for `Console::take_hook_commands`.
pub(crate) fn with_engine(
    game: &mut Option<GameFn<'_>>,
    cvars: &mut Cvars,
    f: &mut dyn FnMut(Chains<'_>),
) -> bool {
    let Some(host) = game.as_mut() else {
        return false;
    };
    let mut queued = std::mem::take(&mut cvars.hook_cmds);
    let ran = host(cvars, HostAsk::Engine(f), &mut queued);
    cvars.hook_cmds = queued;
    ran
}

/// Whether the buffer must stop here: what the last line asked for is done by the caller.
fn held(env: &Env) -> bool {
    env.sv.as_deref().is_some_and(|sv| {
        sv.level_change.is_some() || sv.stop == Some(Stop::Map) || sv.stale || !sv.kicks.is_empty()
    })
}

/// What a command run can reach: the cvar list, the game files and the output.
pub struct Env<'a> {
    pub cvars: &'a mut Cvars,
    pub files: Option<&'a GameFs>,
    pub out: &'a mut String,
    /// The server, for the commands that read the players. None where there is no server.
    pub sv: Option<&'a mut SvView>,
    /// Runs a `meta` command, with its words after `meta`. None where there is no plugin host.
    pub meta: Option<MetaFn<'a>>,
    /// Runs a command the game registers. None where no game is loaded.
    pub game: Option<GameFn<'a>>,
    /// The engine's chains, for ValidateCommand and ExecuteServerStringCmd. `game` reaches
    /// the server's view for them.
    pub engine_hooks: Option<&'a EngineHooks>,
}

/// `src_command`: a line of the server itself.
pub(crate) const SRC_COMMAND: u8 = 1;

/// A console command on its way through the chains.
struct Hooked<'c, 'e, 'a> {
    console: &'c mut Console,
    env: &'e mut Env<'a>,
    hooks: &'a EngineHooks,
}

impl NetState for Hooked<'_, '_, '_> {
    fn net_hooks(&self) -> &net::Hooks<()> {
        self.hooks
    }

    fn net_engine(&mut self, f: &mut dyn FnMut(&net::Hooks<()>, &mut dyn EngineApi)) {
        with_engine(&mut self.env.game, self.env.cvars, &mut |chains| {
            f(chains.hooks, chains.eng)
        });
        // Cbuf_AddText appends at once, so this goes in before what the command adds.
        self.console.take_hook_commands(self.env);
    }
}

/// A built-in command. Game and plugin commands are added as more variants of this
/// enum, so one table holds all of them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Builtin {
    Exec,
    Echo,
    Alias,
    /// `cmd`: Cmd_ForwardToServer.
    Cmd,
    Wait,
    /// `cmdlist`: Cmd_CmdList_f.
    Cmdlist,
    /// SWDS never calls DELTA_RegisterDescription, so g_deltaregistry is empty.
    DeltaStats,
    DeltaClear,
    Status,
    Kick,
    Users,
    Say,
    Maxplayers,
    Cvarlist,
    /// `map`: Host_Map_f.
    Map,
    /// `career`: Host_Career_f
    Career,
    /// `maps`: Host_Maps_f
    Maps,
    /// `motd`: Host_Motd_f
    Motd,
    /// `motd_write`: Host_Motd_Write_f
    MotdWrite,
    /// `stats`: Host_Stats_f
    Stats,
    /// `stat`: Host_Status_Formatted_f
    Stat,
    /// `version`: Host_Version_f
    Version,
    /// `tell`, which only the server console has: it goes to nobody. A client's goes to the game.
    Tell,
    /// `kill`: Host_Kill_f
    Kill,
    /// `ping`: Host_Ping_f
    Ping,
    /// `pause`: Host_TogglePause_f
    Pause,
    /// `setpause`, which does nothing on a dedicated server.
    Setpause,
    /// `unpause`, which does nothing on a dedicated server.
    Unpause,
    /// `god`: Host_God_f
    God,
    /// `notarget`: Host_Notarget_f
    Notarget,
    /// `noclip`: Host_Noclip_f
    Noclip,
    /// `setinfo`: Host_SetInfo_f
    Setinfo,
    /// `fullinfo`: Host_FullInfo_f
    Fullinfo,
    /// `load`: Host_Loadgame_f
    Load,
    /// `save`: Host_Savegame_f
    Save,
    /// `mcache`: Mod_Print.
    Mcache,
    /// `interp`: Host_Interp_f
    Interp,
    /// `setmaster`: Master_SetMaster_f
    Setmaster,
    /// `heartbeat`: Master_Heartbeat_f
    Heartbeat,
    /// `rescount`: Host_ResourcesCount_f
    Rescount,
    /// `reslist`: Host_ResourcesList_f
    Reslist,
    /// `writecfg`: Host_WriteCustomConfig
    Writecfg,
    /// `autosave`: Host_AutoSave_f
    Autosave,
    /// `soundfade`: Host_Soundfade_f
    Soundfade,
    /// `startdemos`: Host_Startdemos_f
    Startdemos,
    /// `demos`: Host_Demos_f
    Demos,
    /// `stopdemo`: Host_Stopdemo_f
    Stopdemo,
    /// `changelevel`: Host_Changelevel_f.
    Changelevel,
    /// `changelevel2`: Host_Changelevel2_f.
    Changelevel2,
    /// `restart` and `reload`: Host_Restart_f and Host_Reload_f.
    Restart,
    /// `quit` and `exit`: Host_Quit_f.
    Quit,
    /// `_restart`: Host_Quit_Restart_f.
    QuitRestart,
    /// `shutdownserver`: Host_KillServer_f.
    Shutdownserver,
    /// `serverinfo`: SV_Serverinfo_f.
    Serverinfo,
    /// `localinfo`: SV_Localinfo_f.
    Localinfo,
    /// `user`: SV_User_f.
    User,
    /// `reconnect`, which does nothing on a dedicated server: it has no client.
    Reconnect,
    /// `flush`, which empties the model cache. There is none here. In a dedicated server the
    /// absent local client has zero slots, so Cache_Flush takes its silent success path.
    Flush,
    /// `banid`: SV_BanId_f.
    Banid,
    /// `removeid`: SV_RemoveId_f.
    Removeid,
    /// `listid`: SV_ListId_f.
    Listid,
    /// `writeid`: SV_WriteId_f.
    Writeid,
    /// `addip`: SV_AddIP_f.
    Addip,
    /// `removeip`: SV_RemoveIP_f.
    Removeip,
    /// `listip`: SV_ListIP_f.
    Listip,
    /// `writeip`: SV_WriteIP_f.
    Writeip,
    /// `meta`: the native plugins. A tinyhlds command, not a port.
    Meta,
    /// `th`: script plugins. Added only where a manager runs.
    Th,
    /// `log`: SV_ServerLog_f.
    Log,
    /// `logaddress`: SV_SetLogAddress_f.
    Logaddress,
    /// `logaddress_add`: SV_AddLogAddress_f.
    LogaddressAdd,
    /// `logaddress_del`: SV_DelLogAddress_f.
    LogaddressDel,
    /// `hpklist`: HPAK_List_f.
    Hpklist,
    /// `hpkremove`: HPAK_Remove_f.
    Hpkremove,
    /// `hpkval`: HPAK_Validate_f.
    Hpkval,
    /// `hpkextract`: HPAK_Extract_f.
    Hpkextract,
    /// `stuffcmds`: Cmd_StuffCmds_f.
    Stuffcmds,
    /// `condebug`: Con_Debug_f.
    Condebug,
    /// `resetrcon`: SV_ResetRcon_f.
    Resetrcon,
    /// `rcon_adduser`: SV_RconAddUser_f.
    RconAdduser,
    /// `rcon_deluser`: SV_RconDelUser_f.
    RconDeluser,
    /// `rcon_users`: SV_RconUsers_f.
    RconUsers,
    /// A command of players, which the console has no server to send to.
    ForPlayers,
    /// `spawn`, `new`, `sendres` and `dlfile`, which the console has but cannot use.
    OfSignon,
}

/// The commands that change the server itself, and work without a map. A script that the game
/// runs while a map loads reaches no server, so they wait for the first frame.
const NEEDS_SERVER: [Builtin; 20] = [
    Builtin::Map,
    Builtin::Career,
    Builtin::Restart,
    Builtin::QuitRestart,
    Builtin::Shutdownserver,
    Builtin::Serverinfo,
    Builtin::Quit,
    Builtin::Maxplayers,
    Builtin::Addip,
    Builtin::Removeip,
    Builtin::Listip,
    Builtin::Writeip,
    Builtin::Banid,
    Builtin::Removeid,
    Builtin::Listid,
    Builtin::Writeid,
    Builtin::Resetrcon,
    Builtin::RconAdduser,
    Builtin::RconDeluser,
    Builtin::RconUsers,
];

/// The tokens of one command line. The buffers are reused between lines, so a
/// tokenize allocates nothing once they have grown to their size.
#[derive(Debug, Default)]
pub struct Args {
    line: Vec<u8>,
    tokens: Vec<u8>,
    spans: Vec<(usize, usize)>,
    scratch: Vec<u8>,
    rest: Option<usize>,
}

impl Args {
    /// The `#else` branch. The text ends at its first NUL, as a C string does.
    pub fn tokenize(&mut self, text: &[u8]) {
        let cut = text.iter().position(|&c| c == 0).unwrap_or(text.len());
        self.line.clear();
        self.line.extend_from_slice(&text[..cut]);
        self.tokens.clear();
        self.spans.clear();
        self.rest = None;
        scan(
            &self.line,
            &mut self.tokens,
            &mut self.spans,
            &mut self.scratch,
            &mut self.rest,
        );
    }

    /// The tokens as text, for the game and the plugins.
    pub fn words(&self) -> Vec<std::borrow::Cow<'_, str>> {
        (0..self.argc())
            .map(|i| gs_proto::text::decode(self.argv(i)))
            .collect()
    }

    pub fn argc(&self) -> usize {
        self.spans.len()
    }

    /// The token, or an empty one past the last.
    pub fn argv(&self, i: usize) -> &[u8] {
        self.spans.get(i).map_or(&[], |&(a, b)| &self.tokens[a..b])
    }

    /// The line from the first argument on, unparsed. Empty with no arguments, where the original
    /// has a null pointer.
    pub fn args(&self) -> &[u8] {
        self.rest.map_or(&[], |r| &self.line[r..])
    }
}

/// The token loop of Cmd_TokenizeString. Reads `line` and appends to `tokens` and `spans`.
fn scan(
    line: &[u8],
    tokens: &mut Vec<u8>,
    spans: &mut Vec<(usize, usize)>,
    scratch: &mut Vec<u8>,
    rest: &mut Option<usize>,
) {
    let mut i = 0;
    loop {
        while i < line.len() && line[i] <= b' ' && line[i] != b'\n' {
            i += 1;
        }
        if i >= line.len() || line[i] == b'\n' {
            return;
        }
        if spans.len() == 1 {
            *rest = Some(i);
        }
        let Some(next) = com_parse(line, i, &mut false, scratch) else {
            return;
        };
        i = next;
        if scratch.len() + 1 >= TOKEN_ARGLEN_LIMIT {
            return;
        }
        let start = tokens.len();
        tokens.extend_from_slice(scratch);
        spans.push((start, tokens.len()));
        if spans.len() >= MAX_CMD_TOKENS {
            return;
        }
    }
}

/// The text after the last dot in the file name, which is the part after the last path
/// separator.
pub(crate) fn file_extension(name: &[u8]) -> &[u8] {
    let start = name
        .iter()
        .rposition(|&c| c == b'/' || c == b'\\')
        .map_or(0, |p| p + 1);
    let base = &name[start..];
    base.iter()
        .rposition(|&c| c == b'.')
        .map_or(&[], |p| &base[p + 1..])
}

fn contains(hay: &[u8], needle: &[u8]) -> bool {
    hay.windows(needle.len()).any(|w| w == needle)
}

fn lossy(b: &[u8]) -> String {
    gs_proto::text::decode(b).into_owned()
}

/// `Q_stricmp` order on bytes: ASCII case folded.
fn cmp_ci(a: &[u8], b: &[u8]) -> Ordering {
    a.iter()
        .map(|c| c.to_ascii_lowercase())
        .cmp(b.iter().map(|c| c.to_ascii_lowercase()))
}

struct Alias {
    name: Vec<u8>,
    value: Vec<u8>,
}

/// The command buffer and the command table. One per server.
pub struct Console {
    buf: Vec<u8>,
    commands: Vec<(String, Builtin)>,
    /// The names of the commands that the game added. `Env::game` runs them.
    game_commands: Vec<String>,
    /// Counts the changes of the two command lists.
    generation: u32,
    aliases: Vec<Alias>,
    args: Args,
    wait: bool,
    /// The lines of `NEEDS_SERVER` commands that ran where no server was in reach.
    postponed: Vec<u8>,
    /// The `+` commands of the command line, one per line.
    command_line: Vec<u8>,
    /// `r_dointerp`: the client half is absent on a dedicated server, but `interp` still
    /// toggles this command-global and tells the console what it did.
    interpolation: bool,
    /// `g_pcls.userinfo`, retained while the dedicated console has no local client.
    userinfo: Vec<u8>,
    /// The stdout-shaped result of the most recent local Console::execute.
    output: Vec<ConsoleOutput>,
}

impl Default for Console {
    fn default() -> Self {
        Self::new()
    }
}

impl Console {
    /// The buffer starts empty; `MAX_CMD_BUFFER` is its size.
    ///
    /// This table registers
    /// `cvarlist` below.
    ///
    /// `layout::TABLES` holds its seven delta definitions.
    /// This is the `SWDS` command table; the
    /// local-client-only registrations are deliberately absent.
    pub fn new() -> Self {
        let mut c = Console {
            buf: Vec::new(),
            commands: Vec::new(),
            game_commands: Vec::new(),
            generation: 0,
            aliases: Vec::new(),
            args: Args::default(),
            wait: false,
            postponed: Vec::new(),
            command_line: Vec::new(),
            interpolation: true,
            userinfo: Vec::new(),
            output: Vec::new(),
        };
        c.add_command("exec", Builtin::Exec);
        c.add_command("echo", Builtin::Echo);
        c.add_command("alias", Builtin::Alias);
        c.add_command("cmd", Builtin::Cmd);
        c.add_command("wait", Builtin::Wait);
        c.add_command("cmdlist", Builtin::Cmdlist);
        c.add_command("delta_stats", Builtin::DeltaStats);
        c.add_command("delta_clear", Builtin::DeltaClear);
        for name in ["status", "server", "serverstatus"] {
            c.add_command(name, Builtin::Status);
        }
        c.add_command("kick", Builtin::Kick);
        c.add_command("users", Builtin::Users);
        c.add_command("say", Builtin::Say);
        c.add_command("say_team", Builtin::Say);
        c.add_command("maxplayers", Builtin::Maxplayers);
        c.add_command("cvarlist", Builtin::Cvarlist);
        c.add_command("map", Builtin::Map);
        c.add_command("career", Builtin::Career);
        c.add_command("maps", Builtin::Maps);
        c.add_command("motd", Builtin::Motd);
        c.add_command("motd_write", Builtin::MotdWrite);
        c.add_command("stats", Builtin::Stats);
        c.add_command("stat", Builtin::Stat);
        c.add_command("version", Builtin::Version);
        c.add_command("tell", Builtin::Tell);
        c.add_command("kill", Builtin::Kill);
        c.add_command("ping", Builtin::Ping);
        c.add_command("pause", Builtin::Pause);
        c.add_command("setpause", Builtin::Setpause);
        c.add_command("unpause", Builtin::Unpause);
        c.add_command("god", Builtin::God);
        c.add_command("notarget", Builtin::Notarget);
        c.add_command("noclip", Builtin::Noclip);
        c.add_command("setinfo", Builtin::Setinfo);
        c.add_command("fullinfo", Builtin::Fullinfo);
        c.add_command("load", Builtin::Load);
        c.add_command("save", Builtin::Save);
        c.add_command("mcache", Builtin::Mcache);
        c.add_command("interp", Builtin::Interp);
        c.add_command("setmaster", Builtin::Setmaster);
        c.add_command("heartbeat", Builtin::Heartbeat);
        c.add_command("rescount", Builtin::Rescount);
        c.add_command("reslist", Builtin::Reslist);
        c.add_command("writecfg", Builtin::Writecfg);
        c.add_command("autosave", Builtin::Autosave);
        c.add_command("soundfade", Builtin::Soundfade);
        c.add_command("startdemos", Builtin::Startdemos);
        c.add_command("demos", Builtin::Demos);
        c.add_command("stopdemo", Builtin::Stopdemo);
        c.add_command("changelevel", Builtin::Changelevel);
        c.add_command("changelevel2", Builtin::Changelevel2);
        c.add_command("restart", Builtin::Restart);
        c.add_command("reload", Builtin::Restart);
        c.add_command("_restart", Builtin::QuitRestart);
        c.add_command("shutdownserver", Builtin::Shutdownserver);
        c.add_command("reconnect", Builtin::Reconnect);
        c.add_command("serverinfo", Builtin::Serverinfo);
        c.add_command("localinfo", Builtin::Localinfo);
        c.add_command("user", Builtin::User);
        c.add_command("quit", Builtin::Quit);
        c.add_command("exit", Builtin::Quit);
        c.add_command("banid", Builtin::Banid);
        c.add_command("removeid", Builtin::Removeid);
        c.add_command("listid", Builtin::Listid);
        c.add_command("writeid", Builtin::Writeid);
        c.add_command("addip", Builtin::Addip);
        c.add_command("removeip", Builtin::Removeip);
        c.add_command("listip", Builtin::Listip);
        c.add_command("writeip", Builtin::Writeip);
        c.add_command("meta", Builtin::Meta);
        c.add_command("log", Builtin::Log);
        c.add_command("logaddress", Builtin::Logaddress);
        c.add_command("logaddress_add", Builtin::LogaddressAdd);
        c.add_command("logaddress_del", Builtin::LogaddressDel);
        c.add_command("hpklist", Builtin::Hpklist);
        c.add_command("hpkremove", Builtin::Hpkremove);
        c.add_command("hpkval", Builtin::Hpkval);
        c.add_command("hpkextract", Builtin::Hpkextract);
        c.add_command("flush", Builtin::Flush);
        c.add_command("stuffcmds", Builtin::Stuffcmds);
        c.add_command("condebug", Builtin::Condebug);
        c.add_command("resetrcon", Builtin::Resetrcon);
        c.add_command("rcon_adduser", Builtin::RconAdduser);
        c.add_command("rcon_deluser", Builtin::RconDeluser);
        c.add_command("rcon_users", Builtin::RconUsers);
        for name in ["showinfo", "dropclient", "sendents", "fullupdate"] {
            c.add_command(name, Builtin::ForPlayers);
        }
        for name in ["dlfile", "spawn", "new", "sendres"] {
            c.add_command(name, Builtin::OfSignon);
        }
        c
    }

    /// Adds the `th` command, on a server that runs script plugins.
    pub fn add_th_command(&mut self) {
        self.add_command("th", Builtin::Th);
    }

    /// Adds `name` to the table in its sorted place.
    ///
    /// Its lines about a name in use never come: `new` alone calls this, with names that are
    /// neither twice in the table nor cvars.
    pub fn add_command(&mut self, name: &str, cmd: Builtin) {
        let pos = self
            .commands
            .iter()
            .position(|(n, _)| cmp_ci(&n.raw(), &name.raw()) == Ordering::Greater)
            .unwrap_or(self.commands.len());
        self.commands.insert(pos, (name.to_string(), cmd));
        self.generation = self.generation.wrapping_add(1);
    }

    /// Any command of the name goes.
    pub(crate) fn remove_command(&mut self, name: &str) {
        self.commands.retain(|(n, _)| !n.eq_ignore_ascii_case(name));
        self.game_commands.retain(|n| !n.eq_ignore_ascii_case(name));
        self.generation = self.generation.wrapping_add(1);
    }

    pub(crate) fn command_generation(&self) -> u32 {
        self.generation
    }

    #[cfg(test)]
    fn command_count(&self) -> usize {
        self.commands.len() + self.game_commands.len()
    }

    /// The names of the commands, in name order.
    pub(crate) fn command_names(&self) -> Vec<String> {
        self.names().map(str::to_owned).collect()
    }

    /// Returns the line for the console when the name is in use. The original game adds its
    /// commands once per process and this one at every map, so a name that the game added is no
    /// news.
    pub fn add_game_command(&mut self, cvars: &Cvars, name: &str) -> Option<String> {
        if (self.game_commands.iter()).any(|n| n.eq_ignore_ascii_case(name)) {
            return None;
        }
        let used = if cvars.find(name).is_some() {
            "already defined as a var"
        } else if self.exists(name) {
            "already defined"
        } else {
            self.game_commands.push(name.to_string());
            self.generation = self.generation.wrapping_add(1);
            return None;
        };
        Some(format!("Cmd_AddMallocCommand: \"{name}\" {used}\n"))
    }

    fn is_game_command(&self, name: &[u8]) -> bool {
        // lossy: the names of the game are ASCII, and the typed name is compared as bytes.
        (self.game_commands.iter()).any(|n| n.as_bytes().eq_ignore_ascii_case(name))
    }

    fn exists(&self, name: &str) -> bool {
        self.names().any(|n| n.eq_ignore_ascii_case(name))
    }

    /// The names of the commands of the engine and of the game, in the order of the list that
    /// Cmd_InsertCommand sorts.
    fn names(&self) -> impl Iterator<Item = &str> {
        let engine = self.commands.iter().map(|(name, _)| name.as_str());
        let mut names: Vec<&str> = engine
            .chain(self.game_commands.iter().map(String::as_str))
            .collect();
        names.sort_by(|a, b| cmp_ci(&a.raw(), &b.raw()));
        names.into_iter()
    }

    /// The commands, then the cvars, that start with `text` in any case. Nothing does with an
    /// empty one.
    pub fn matches(&self, cvars: &Cvars, text: &[u8]) -> Vec<String> {
        self.names()
            .chain(cvars.sorted().map(Cvar::name))
            .filter(|name| {
                let name = name.raw();
                let start = name.get(..text.len());
                !text.is_empty() && start.is_some_and(|s| s.eq_ignore_ascii_case(text))
            })
            .map(str::to_owned)
            .collect()
    }

    /// Gives `stuffcmds` the `+` commands of the command line, one per line.
    pub fn set_command_line(&mut self, lines: &str) {
        self.command_line = lines.raw().to_vec();
    }

    /// The bytes waiting in the buffer.
    pub fn pending(&self) -> &[u8] {
        &self.buf
    }

    /// Whether `execute` has something to run.
    pub fn has_work(&self) -> bool {
        !self.buf.is_empty() || !self.postponed.is_empty()
    }

    /// Appends at the end.
    pub fn add_text(&mut self, env: &mut Env, text: &[u8]) {
        if !self.queue(text) {
            env.out.push_str("Cbuf_AddText: overflow\n");
        }
    }

    /// `add_text` for a caller with no `Env`. False when the text does not fit, and the
    /// buffer is then unchanged.
    pub fn queue(&mut self, text: &[u8]) -> bool {
        let text = cut_at_nul(text);
        let fits = self.buf.len() + text.len() < MAX_CMD_BUFFER;
        if fits {
            self.buf.extend_from_slice(text);
        }
        fits
    }

    /// `insert_text` for a caller with no `Env`. False when the text does not fit.
    pub fn queue_front(&mut self, text: &[u8]) -> bool {
        let text = cut_at_nul(text);
        let fits = self.buf.len() + text.len() < MAX_CMD_BUFFER;
        if fits {
            self.buf.splice(0..0, text.iter().copied());
        }
        fits
    }

    /// Puts the text before everything still waiting, so a command's own text runs next.
    pub fn insert_text(&mut self, env: &mut Env, text: &[u8]) {
        let text = cut_at_nul(text);
        if self.buf.len() + text.len() >= MAX_CMD_BUFFER {
            env.out.push_str("Cbuf_InsertText: overflow\n");
            return;
        }
        self.buf.splice(0..0, text.iter().copied());
    }

    /// The text goes in front, with a newline before and after it.
    pub fn insert_text_lines(&mut self, env: &mut Env, text: &[u8]) {
        let text = cut_at_nul(text);
        if self.buf.len() + text.len() + 2 >= MAX_CMD_BUFFER {
            env.out.push_str("Cbuf_InsertTextLines: overflow\n");
            return;
        }
        let mut lines = Vec::with_capacity(text.len() + 2);
        lines.push(b'\n');
        lines.extend_from_slice(text);
        lines.push(b'\n');
        self.buf.splice(0..0, lines);
    }

    /// Runs lines from the front of the buffer until it is empty, or until a `wait` ends the frame.
    /// A `map` or `changelevel` also ends the run: the original spawns the new map inside the
    /// command and runs the rest of the buffer on it, and here the change waits for the top of the
    /// next tick, so the rest waits with it. A kick and a command of the game end it too: the
    /// caller drops the client, takes a new look at the players and calls again.
    ///
    /// The game runs the buffer while a map loads (SERVER_EXECUTE), where there is no server to
    /// take a `map` or a `quit`. Those lines wait for the next run that has one.
    pub fn execute(&mut self, env: &mut Env) {
        if !env.cvars.log_mut().redirecting() {
            self.output.clear();
            if !env.out.is_empty() {
                self.push_output(ConsoleOutput::new(Level::Info, env.out.clone()));
            }
        }
        if env.sv.is_some() && !self.postponed.is_empty() {
            self.buf.splice(0..0, self.postponed.drain(..));
        }
        while !self.buf.is_empty() {
            let line = self.take_line();
            if !line.is_empty() {
                self.execute_string(env, &line);
            }
            if self.wait {
                self.wait = false;
                break;
            }
            if held(env) {
                break;
            }
        }
    }

    /// Takes the next line off the front of the buffer. A line ends at a newline or at a `;`
    /// outside quotes, and in a line that starts with `//` at a newline only. A line longer than
    /// MAX_CMD_LINE - 1 is cut there, and the rest of it is dropped.
    fn take_line(&mut self) -> Vec<u8> {
        let commented = self.buf.starts_with(b"//");
        let mut quoted = false;
        let mut end = self.buf.len();
        for (i, &c) in self.buf.iter().enumerate() {
            quoted ^= c == b'"';
            if c == b'\n' || (c == b';' && !quoted && !commented) {
                end = i;
                break;
            }
        }
        let line = self.buf[..end.min(MAX_CMD_LINE - 1)].to_vec();
        self.buf.drain(..self.buf.len().min(end + 1));
        line
    }

    /// For a line of the server itself (`src_command`); the lines of the players go another way.
    ///
    /// The Con_Printf and Con_DPrintf text a local command makes share its Local stdout capture;
    /// rcon opens the outer RD_PACKET redirect before it calls this method.
    pub fn execute_string(&mut self, env: &mut Env, line: &[u8]) {
        let nested = env.cvars.log_mut().begin_redirect(env.out);
        self.execute_tokens(env, line);
        env.cvars.log_mut().end_redirect(env.out, nested);
        if !nested {
            for output in env.cvars.log_mut().take_ended_local() {
                self.push_output(output);
            }
        }
    }

    /// The level-preserving output of the last local Console::execute.
    pub fn take_output(&mut self) -> Vec<ConsoleOutput> {
        std::mem::take(&mut self.output)
    }

    fn push_output(&mut self, output: ConsoleOutput) {
        if let Some(last) = self
            .output
            .last_mut()
            .filter(|last| last.level == output.level)
        {
            last.text.push_str(&output.text);
        } else {
            self.output.push(output);
        }
    }

    /// Cmd_Argc of the last line that ran.
    pub(crate) fn last_argc(&self) -> usize {
        self.args.argc()
    }

    /// Whether `name` is a command in the table, in any letter case.
    pub fn has_command(&self, name: &str) -> bool {
        self.find_builtin(&name.raw()).is_some()
    }

    /// The table first, then aliases and cvars, then the `sv_echo_unknown_cmd` line when the
    /// name remains unknown.
    fn execute_tokens(&mut self, env: &mut Env, line: &[u8]) {
        let mut args = std::mem::take(&mut self.args);
        args.tokenize(line);
        if args.argc() > 0 {
            match env.engine_hooks.filter(|hooks| {
                !hooks.validate_command.is_empty() || !hooks.execute_server_string_cmd.is_empty()
            }) {
                None => self.run_tokens(env, &args),
                Some(hooks) => {
                    let mut state = Hooked {
                        console: self,
                        env,
                        hooks,
                    };
                    let name = args.argv(0);
                    let valid = net::validate_command::dispatch_split(
                        &mut state,
                        name,
                        SRC_COMMAND,
                        0,
                        |_, _, _, _| true,
                    );
                    if valid {
                        net::execute_server_string_cmd::dispatch_split(
                            &mut state,
                            name,
                            SRC_COMMAND,
                            0,
                            |state, _, _, _| state.console.run_tokens(state.env, &args),
                        );
                    }
                }
            }
        }
        self.take_hook_commands(env);
        self.args = args;
    }

    /// Appends what chain handlers passed to SERVER_COMMAND while a command ran.
    fn take_hook_commands(&mut self, env: &mut Env) {
        for command in env.cvars.hook_cmds.take() {
            // SERVER_EXECUTE is not valid inside a Cbuf command, as in `run_game`.
            if let ServerCommand::Text(text) = command {
                self.add_text(env, &text);
            }
        }
    }

    /// The `_internal` part: what the first word names.
    fn run_tokens(&mut self, env: &mut Env, args: &Args) {
        let name = args.argv(0);
        if let Some(cmd) = self.find_builtin(name) {
            self.run(env, cmd, args);
        } else if self.run_game(env, args) {
        } else if env.sv.is_none() && env.game.is_none() && self.is_game_command(name) {
            // PF_localexec_I inside the game's own call, such as GameDLLInit: the game cannot be
            // asked here, so the line waits for the next run that can.
            self.postponed.extend_from_slice(&args.line);
            self.postponed.push(b'\n');
        } else if let Some(value) = self
            .aliases
            .iter()
            .find(|a| a.name.eq_ignore_ascii_case(name))
            .map(|a| a.value.clone())
        {
            self.insert_text(env, &value);
        } else if !cvar_command(env, args)
            && env
                .cvars
                .string(CvarRef::Name("sv_echo_unknown_cmd"))
                .starts_with('1')
        {
            let name = gs_proto::text::decode(name);
            env.out.push_str(&format!("unknown command \"{name}\"\n"));
        }
    }

    /// Runs a command of the game, and queues the text it passes to SERVER_COMMAND.
    fn run_game(&mut self, env: &mut Env, args: &Args) -> bool {
        let Some(game) = env.game.as_mut() else {
            return false;
        };
        let mut queued = ServerCommands::default();
        let known = game(env.cvars, HostAsk::Command(args), &mut queued);
        if let Some(sv) = env.sv.as_deref_mut() {
            sv.stale |= known;
        }
        for command in queued.take() {
            match command {
                ServerCommand::Text(text) => self.add_text(env, &text),
                // SERVER_EXECUTE is not valid inside a Cbuf command, but when a game command
                // reaches it, the just-added text is still the next Cbuf text.
                ServerCommand::Execute => {}
            }
        }
        known
    }

    fn find_builtin(&self, name: &[u8]) -> Option<Builtin> {
        self.commands
            .iter()
            .find(|(n, _)| n.raw().eq_ignore_ascii_case(name))
            .map(|&(_, cmd)| cmd)
    }

    fn run(&mut self, env: &mut Env, cmd: Builtin, args: &Args) {
        if env.sv.is_none() && NEEDS_SERVER.contains(&cmd) {
            self.postponed.extend_from_slice(&args.line);
            self.postponed.push(b'\n');
            return;
        }
        match cmd {
            Builtin::Exec => self.exec(env, args),
            Builtin::Echo => echo(env, args),
            Builtin::Alias => self.alias(env, args),
            Builtin::Wait => self.wait = true,
            Builtin::Status => svcmd::status(env, args),
            Builtin::Kick => svcmd::kick(env, args),
            Builtin::Users => svcmd::users(env),
            Builtin::Say => svcmd::say(env, args),
            Builtin::Maxplayers => svcmd::maxplayers(env, args),
            Builtin::Cvarlist => svcmd::cvarlist(env, args),
            Builtin::Map => svcmd::map_level(env, args),
            Builtin::Career => svcmd::career(env, args),
            Builtin::Maps => svcmd::maps(env, args),
            Builtin::Motd => svcmd::motd(env),
            Builtin::MotdWrite => svcmd::motd_write(env, args),
            Builtin::Stats => svcmd::stats(env),
            Builtin::Stat => svcmd::stat(env, args),
            Builtin::Version => svcmd::version(env),
            // These handlers forward to the absent local client on a dedicated server.
            Builtin::Tell
            | Builtin::Kill
            | Builtin::Ping
            | Builtin::Pause
            | Builtin::God
            | Builtin::Notarget
            | Builtin::Noclip => svcmd::not_connected(env, args),
            // Host_Pause_f and Host_Unpause_f return first: only a local client has the level name
            // that they ask for.
            Builtin::Setpause | Builtin::Unpause | Builtin::Demos | Builtin::Stopdemo => {}
            Builtin::Setinfo => self.setinfo(env, args),
            Builtin::Fullinfo => self.fullinfo(env, args),
            Builtin::Cmd if args.argv(1).eq_ignore_ascii_case(b"dlfile") => {}
            Builtin::Cmd => svcmd::not_connected(env, args),
            Builtin::Cmdlist => self.cmdlist(env, args),
            Builtin::DeltaStats => env.out.push_str("Delta Stats\n"),
            Builtin::DeltaClear => env.out.push_str("Clearing delta stats\n"),
            Builtin::Flush => {}
            Builtin::Load => svcmd::load(self, env, args),
            Builtin::Save => svcmd::save(env),
            Builtin::Mcache => svcmd::mcache(env),
            Builtin::Heartbeat => {}
            Builtin::Autosave => svcmd::autosave(env),
            Builtin::Interp => self.interp(env),
            Builtin::Setmaster => svcmd::setmaster(env, args),
            Builtin::Rescount => svcmd::rescount(env),
            Builtin::Reslist => svcmd::reslist(env, args),
            Builtin::Writecfg => svcmd::writecfg(env, args),
            Builtin::Soundfade => svcmd::soundfade(env, args),
            Builtin::Startdemos => svcmd::startdemos(env),
            Builtin::Changelevel => svcmd::changelevel(env, args),
            Builtin::Changelevel2 => svcmd::changelevel2(env, args),
            Builtin::Restart => svcmd::restart(env, args),
            Builtin::Quit => svcmd::quit(env, args),
            Builtin::QuitRestart => svcmd::stop(env, Stop::Restart),
            Builtin::Shutdownserver => svcmd::stop(env, Stop::Map),
            Builtin::Serverinfo => svcmd::serverinfo(env, args),
            Builtin::Localinfo => svcmd::localinfo(env, args),
            Builtin::User => svcmd::user(env, args),
            Builtin::Reconnect => {}
            Builtin::Banid => userban::banid(env, args),
            Builtin::Removeid => userban::removeid(env, args),
            Builtin::Listid => userban::listid(env, args),
            Builtin::Writeid => userban::writeid(env, args),
            Builtin::Addip => ipfilter::addip(env, args),
            Builtin::Removeip => ipfilter::removeip(env, args),
            Builtin::Listip => ipfilter::listip(env, args),
            Builtin::Writeip => ipfilter::writeip(env, args),
            Builtin::Meta => meta(env, args),
            Builtin::Th => th(env, args),
            Builtin::Log => server_log::log_command(env, args),
            Builtin::Logaddress => server_log::logaddress(env, args),
            Builtin::LogaddressAdd => server_log::logaddress_add(env, args),
            Builtin::LogaddressDel => server_log::logaddress_del(env, args),
            Builtin::Hpklist => hashpak::hpklist(env, args),
            Builtin::Hpkremove => hashpak::hpkremove(env, args),
            Builtin::Hpkval => hashpak::hpkval(env, args),
            Builtin::Hpkextract => hashpak::hpkextract(env, args),
            Builtin::Stuffcmds => self.stuffcmds(env, args),
            Builtin::Condebug => server_log::condebug(env),
            Builtin::Resetrcon => rcon::reset(env, args),
            Builtin::RconAdduser => rcon::add_user(env, args),
            Builtin::RconDeluser => rcon::del_user(env, args),
            Builtin::RconUsers => rcon::users(env, args),
            Builtin::ForPlayers => svcmd::not_connected(env, args),
            Builtin::OfSignon => svcmd::of_signon(env, args),
        }
    }

    fn setinfo(&mut self, env: &mut Env, args: &Args) {
        match args.argc() {
            1 => svcmd::info_print(env.out, &self.userinfo),
            3 => {
                if let Err(error) = info_set_value_for_key(
                    &mut self.userinfo,
                    args.argv(1),
                    args.argv(2),
                    MAX_INFO_STRING,
                ) {
                    env.out.push_str(error);
                }
            }
            _ => env.out.push_str("usage: setinfo [ <key> <value> ]\n"),
        }
    }

    fn fullinfo(&mut self, env: &mut Env, args: &Args) {
        if args.argc() != 2 {
            env.out.push_str("fullinfo <complete info string>\n");
            return;
        }
        // `copy[MAX_INFO_STRING]` is Q_strlcpy'd before the original parses it.
        let argument = args.argv(1);
        let mut info = &argument[..argument.len().min(MAX_INFO_STRING - 1)];
        if !info.starts_with(b"\\") {
            return;
        }
        info = &info[1..];
        let Some(key_end) = info.iter().position(|&byte| byte == b'\\') else {
            env.out.push_str("MISSING VALUE\n");
            return;
        };
        let key = &info[..key_end];
        let value = &info[key_end + 1..];
        let value_end = value
            .iter()
            .position(|&byte| byte == b'\\')
            .unwrap_or(value.len());
        if let Err(error) = info_set_value_for_key(
            &mut self.userinfo,
            key,
            &value[..value_end],
            MAX_INFO_STRING,
        ) {
            env.out.push_str(error);
        }
        svcmd::not_connected(env, args);
    }

    /// The commands of the engine, of the game and those that plugins add by name.
    fn cmdlist(&self, env: &mut Env, args: &Args) {
        if args.argv(1).eq_ignore_ascii_case(b"?") {
            env.out.push_str("CmdList           : List all commands\nCmdList [Partial] : List commands starting with 'Partial'\nCmdList log [Partial] : Logs commands to file \"cmdlist.txt\" in the gamedir.\n");
            return;
        }
        let (log_name, partial) = if args.argv(1).eq_ignore_ascii_case(b"log") {
            let Some(files) = env.files else {
                return;
            };
            let Some(log_name) = (0..100)
                .map(|index| format!("cmdlist{index:02}.txt"))
                .find(|name| files.resolve(name).is_none())
            else {
                env.out.push_str(
                    "Can't cmdlist! Too many existing cmdlist output files in the gamedir!\n",
                );
                return;
            };
            // FS_Open("wt") happens before the original prints even its header. Reserve/truncate
            // the game-relative file here so an open error has no preceding command-list output.
            if files.write_game(&log_name, &[]).is_err() {
                let _ = std::fmt::Write::write_fmt(
                    env.out,
                    format_args!("Couldn't open \"{log_name}\" for writing!\n"),
                );
                return;
            }
            (Some(log_name), args.argv(2))
        } else {
            (None, args.argv(1))
        };
        let mut names = String::new();
        for name in self.names() {
            if partial.is_empty()
                || name
                    .raw()
                    .get(..partial.len())
                    .is_some_and(|prefix| prefix.eq_ignore_ascii_case(partial))
            {
                names.push_str(name);
                names.push('\n');
            }
        }
        let count = names.lines().count();
        env.out.push_str("Command List\n--------------\n");
        env.out.push_str(&names);
        if partial.is_empty() {
            let _ = std::fmt::Write::write_fmt(
                env.out,
                format_args!("--------------\n{count:>3} Total Commands\nCmdList ? for syntax\n"),
            );
        } else {
            let partial = gs_proto::text::decode(partial);
            let _ = std::fmt::Write::write_fmt(
                env.out,
                format_args!(
                    "--------------\n{count:>3} Commands for [{partial}]\nCmdList ? for syntax\n"
                ),
            );
        }
        if let Some(log_name) = log_name {
            if let Some(files) = env.files {
                if files.write_game(&log_name, &names.raw()).is_ok() {
                    let _ = std::fmt::Write::write_fmt(
                        env.out,
                        format_args!("cmdlist logged to {log_name}\n"),
                    );
                } else {
                    let _ = std::fmt::Write::write_fmt(
                        env.out,
                        format_args!("Couldn't open \"{log_name}\" for writing!\n"),
                    );
                }
            }
        }
    }

    fn interp(&mut self, env: &mut Env) {
        self.interpolation = !self.interpolation;
        env.out.push_str(if self.interpolation {
            "Frame Interpolation ON\n"
        } else {
            "Frame Interpolation OFF\n"
        });
    }

    fn stuffcmds(&mut self, env: &mut Env, args: &Args) {
        if args.argc() != 1 {
            env.out
                .push_str("stuffcmds : execute command line parameters\n");
            return;
        }
        let lines = std::mem::take(&mut self.command_line);
        self.insert_text(env, &lines);
        self.command_line = lines;
    }

    fn exec(&mut self, env: &mut Env, args: &Args) {
        if args.argc() != 2 {
            env.out
                .push_str("exec <filename> : execute a script file\n");
            return;
        }
        let name_b = args.argv(1);
        if name_b.is_empty() {
            return;
        }
        let name = lossy(name_b);
        if name_b.iter().any(|&c| matches!(c, b'\\' | b':' | b'~'))
            || contains(name_b, b"..")
            || name_b[0] == b'/'
        {
            env.out.push_str(&format!("exec {name}: invalid path.\n"));
            return;
        }
        let ext = file_extension(name_b);
        if !ext.eq_ignore_ascii_case(b"cfg") && !ext.eq_ignore_ascii_case(b"rc") {
            env.out
                .push_str(&format!("exec {name}: not a .cfg or .rc file\n"));
            return;
        }
        let data = env.files.and_then(|f| f.read_script(&name).ok());
        let Some(data) = data else {
            let quiet = [
                "autoexec.cfg",
                "userconfig.cfg",
                "hw/opengl.cfg",
                "joystick.cfg",
                "game.cfg",
            ];
            if !quiet.iter().any(|q| contains(name_b, &q.raw())) {
                env.out.push_str(&format!("couldn't exec {name}\n"));
            }
            return;
        };
        let data = data.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&data);
        env.cvars.con_dprintf(&format!("execing {name}\n"));
        if self.buf.len() + data.len() + 2 < MAX_CMD_BUFFER {
            self.insert_text_lines(env, data);
            return;
        }
        // The file does not fit in the buffer. Feed it one line at a time, running
        // what is queued before each line.
        let mut lines = com_lines(data);
        while let Some(line) = lines.next() {
            self.execute(env);
            if held(env) {
                // A `map` or a kick among those is done later than in the original, so the rest of
                // the file waits behind it, whole and in its order. In front of it, the lines would
                // come out in reverse and in front of the new map.
                for line in std::iter::once(line).chain(lines) {
                    if !line.is_empty() {
                        self.buf.push(b'\n');
                        self.buf.extend_from_slice(line);
                    }
                }
                self.buf.push(b'\n');
                return;
            }
            if !line.is_empty() {
                self.insert_text_lines(env, line);
            }
        }
    }

    /// The value is the rest of the line, each argument followed by a space, and a newline; no `$1`
    /// substitution. The game is always Counter-Strike, which SetCStrikeFlags finds out in the
    /// original.
    fn alias(&mut self, env: &mut Env, args: &Args) {
        if args.argc() == 1 {
            env.out.push_str("Current alias commands:\n");
            for a in &self.aliases {
                env.out.push_str(&lossy(&a.name));
                env.out.push_str(" : ");
                env.out.push_str(&lossy(&a.value));
            }
            return;
        }
        let s = args.argv(1);
        if s.len() >= MAX_ALIAS_NAME {
            env.out.push_str("Alias name is too long\n");
            return;
        }
        if env.cvars.find(&lossy(s)).is_some() {
            env.out.push_str("Alias name is invalid\n");
            return;
        }
        if CSTRIKE_RESERVED_ALIASES
            .iter()
            .any(|n| s.eq_ignore_ascii_case(&n.raw()))
        {
            env.out.push_str("Alias name is invalid\n");
            return;
        }
        let mut value = Vec::new();
        for i in 2..args.argc() {
            let arg = args.argv(i);
            // Q_strncat with room for the space and the newline. The room is taken
            // as zero once the value is full, where C would wrap it.
            let room = (MAX_CMD_LINE - 2).saturating_sub(value.len());
            value.extend_from_slice(&arg[..arg.len().min(room)]);
            value.push(b' ');
        }
        value.push(b'\n');
        if let Some(a) = self
            .aliases
            .iter_mut()
            .find(|a| a.name.eq_ignore_ascii_case(s))
        {
            if a.value != value {
                a.value = value;
            }
            return;
        }
        let name = s[..s.len().min(MAX_ALIAS_NAME - 1)].to_vec();
        self.aliases.insert(0, Alias { name, value });
    }
}

/// Each argument and a space, then a newline.
fn echo(env: &mut Env, args: &Args) {
    for i in 1..args.argc() {
        env.out.push_str(&lossy(args.argv(i)));
        env.out.push(' ');
    }
    env.out.push('\n');
}

/// It calls COM_Parse twice: a quoted argv[0], leading or trailing whitespace, and the
/// punctuation tokens all follow the shared tokenizer rules.
fn cvar_multiple_tokens(name: &[u8]) -> Option<Vec<u8>> {
    let mut quoted = false;
    let mut token = Vec::new();
    let after_first = com_parse(name, 0, &mut quoted, &mut token)?;
    if token.is_empty() {
        return None;
    }
    let first = token.clone();
    com_parse(name, after_first, &mut quoted, &mut token)?;
    (!token.is_empty()).then_some(first)
}

/// The dedicated-server port omits its multiplayer check. Returns whether the name was a cvar.
fn cvar_command(env: &mut Env, args: &Args) -> bool {
    let multiple = cvar_multiple_tokens(args.argv(0));
    let lookup = multiple
        .as_ref()
        .map_or_else(|| lossy(args.argv(0)), |first| lossy(first));
    let Some(handle) = env.cvars.find(&lookup) else {
        return false;
    };
    let (canonical, value) = match env.cvars.get(CvarRef::Handle(handle)) {
        Some(c) => (c.name().to_string(), c.string().to_string()),
        None => return false,
    };
    if multiple.is_some() || args.argc() == 1 {
        env.out
            .push_str(&format!("\"{canonical}\" is \"{value}\"\n"));
    } else {
        set_cvar(
            &mut env.game,
            env.cvars,
            CvarRef::Handle(handle),
            &lossy(args.argv(1)),
        );
    }
    true
}

/// Cvar_Set from a console command. The server's view sets it when the Cvar_DirectSet chain
/// has a handler.
pub(crate) fn set_cvar(
    game: &mut Option<GameFn<'_>>,
    cvars: &mut Cvars,
    var: CvarRef<'_>,
    value: &str,
) {
    let mut set = false;
    with_engine(game, cvars, &mut |chains| {
        if !chains.hooks.cvar_direct_set.is_empty() {
            chains.eng.cvar_set_string(var, value);
            set = true;
        }
    });
    if !set {
        cvars.set_string(var, value);
    }
}

pub(crate) fn cut_at_nul(text: &[u8]) -> &[u8] {
    &text[..text.iter().position(|&c| c == 0).unwrap_or(text.len())]
}

/// `th`: the script plugin manager, which the host runs as `meta th`.
fn th(env: &mut Env, args: &Args) {
    let mut words = vec!["th".to_string()];
    words.extend((1..args.argc()).map(|i| gs_proto::text::decode(args.argv(i)).into_owned()));
    match env.meta.as_mut() {
        Some(run) => env.out.push_str(&run(&words)),
        None => env.out.push_str("no plugins loaded\n"),
    }
}

/// `meta`: the plugin commands. The host runs them, so they go through `Env::meta`. `meta` alone and
/// `meta info` start with the release.
fn meta(env: &mut Env, args: &Args) {
    let mut words: Vec<String> = (1..args.argc())
        .map(|i| gs_proto::text::decode(args.argv(i)).into_owned())
        .collect();
    let info = words.first().is_some_and(|w| w == "info");
    if info || words.is_empty() {
        env.out.push_str(&format!("tinyhlds {}\n", crate::VERSION));
    }
    if info {
        words = vec!["list".to_string()];
    }
    match env.meta.as_mut() {
        Some(run) => env.out.push_str(&run(&words)),
        None => env.out.push_str("no plugins loaded\n"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(console: &mut Console, cvars: &mut Cvars, text: &str) -> String {
        let mut out = String::new();
        let mut env = Env {
            cvars,
            files: None,
            out: &mut out,
            sv: None,
            meta: None,
            game: None,
            engine_hooks: None,
        };
        console.add_text(&mut env, text.as_bytes());
        console.execute(&mut env);
        out
    }

    fn tokens(text: &str) -> Vec<String> {
        let mut a = Args::default();
        a.tokenize(text.as_bytes());
        (0..a.argc()).map(|i| lossy(a.argv(i))).collect()
    }

    /// A dedicated server has no client slots of its own, so the line about sv_cheats never comes.
    #[test]
    fn a_removed_command_is_gone() {
        let (mut c, cvars) = (Console::new(), Cvars::engine());
        c.add_game_command(&cvars, "mp_extra");
        let had = c.command_count();
        for name in ["MP_EXTRA", "Say"] {
            c.remove_command(name);
        }
        assert_eq!(c.command_count(), had - 2);
        let names = c.command_names();
        assert!(!names.iter().any(|n| n == "say" || n == "mp_extra"));
    }

    #[test]
    fn flush_is_a_command_and_prints_nothing() {
        let (mut console, mut cvars) = (Console::new(), Cvars::engine());
        let text = "alias flush \"echo an alias\"\nflush\n";
        assert_eq!(run(&mut console, &mut cvars, text), "");
    }

    #[test]
    fn a_tab_finds_the_commands_before_the_cvars_in_any_case() {
        let (console, cvars) = (Console::new(), Cvars::engine());
        let matches = |text: &str| console.matches(&cvars, text.as_bytes());
        assert_eq!(
            matches("LOGA"),
            ["logaddress", "logaddress_add", "logaddress_del"]
        );
        assert_eq!(matches("maxp"), ["maxplayers"]);
        assert_eq!(matches("sv_gravity"), ["sv_gravity"]);
        assert_eq!(matches("user"), ["user", "users"]);
        assert!(matches("").is_empty());
        assert!(matches("no such name").is_empty());
    }

    /// Cmd_InsertCommand sorts the commands of the game in with the others.
    #[test]
    fn a_command_of_the_game_joins_the_tab_matches_and_cmdlist() {
        let (mut console, mut cvars) = (Console::new(), Cvars::engine());
        for name in ["swapteams", "endround", "Endround", "logaddress_b"] {
            assert_eq!(console.add_game_command(&cvars, name), None);
        }
        assert_eq!(console.matches(&cvars, b"ENDR"), ["endround"]);
        assert_eq!(
            console.matches(&cvars, b"logaddress"),
            [
                "logaddress",
                "logaddress_add",
                "logaddress_b",
                "logaddress_del"
            ]
        );
        assert_eq!(
            run(&mut console, &mut cvars, "cmdlist swap\n"),
            "Command List\n--------------\nswapteams\n--------------\n  1 Commands for [swap]\n\
             CmdList ? for syntax\n"
        );
        assert!(!console.has_command("endround"), "the engine cannot run it");
    }

    /// Cmd_AddMallocCommand refuses a name in use and says so.
    #[test]
    fn a_command_of_the_game_takes_no_name_in_use() {
        let (mut console, cvars) = (Console::new(), Cvars::engine());
        let mut add = |name: &str| console.add_game_command(&cvars, name);
        assert_eq!(
            add("SV_Gravity").as_deref(),
            Some("Cmd_AddMallocCommand: \"SV_Gravity\" already defined as a var\n")
        );
        assert_eq!(
            add("Kick").as_deref(),
            Some("Cmd_AddMallocCommand: \"Kick\" already defined\n")
        );
        assert_eq!(console.matches(&cvars, b"kick"), ["kick"]);
    }

    /// So the lines of Cmd_AddCommand have no reason to come.
    #[test]
    fn no_built_in_command_is_there_twice_or_named_like_a_cvar() {
        let (console, cvars) = (Console::new(), Cvars::engine());
        let names: Vec<&str> = console.names().collect();
        assert!(names.windows(2).all(|n| !n[0].eq_ignore_ascii_case(n[1])));
        assert!(names.iter().all(|name| cvars.find(name).is_none()));
    }

    // Test: Download.SpacedPathTokenizing
    #[test]
    fn a_word_ends_at_a_space_and_the_rest_of_the_line_stays_whole() {
        let mut args = Args::default();
        args.tokenize(b"dlfile models/my models/model.mdl");
        assert_eq!(args.argv(1), b"models/my");
        assert_eq!(args.args(), b"models/my models/model.mdl");
    }

    #[test]
    fn quotes_group_words_and_single_characters_are_tokens() {
        assert_eq!(tokens(r#"say "a b" c"#), ["say", "a b", "c"]);
        assert_eq!(
            tokens("f(x,y){z}"),
            ["f", "(", "x", ",", "y", ")", "{", "z", "}"]
        );
        assert_eq!(tokens("a 'b"), ["a", "'", "b"]);
        assert_eq!(tokens("say \u{e9}t\u{e9}"), ["say", "\u{e9}t\u{e9}"]);
    }

    #[test]
    fn a_double_slash_comment_ends_the_line() {
        assert_eq!(tokens("a b // c d"), ["a", "b"]);
        // Only a `//` at the start of a token is a comment: COM_Parse's word loop does
        // not stop at a slash.
        assert_eq!(tokens("a//b"), ["a//b"]);
    }

    #[test]
    fn the_token_cap_is_eighty() {
        let text: String = (0..100).map(|i| format!("t{i} ")).collect();
        let got = tokens(&text);
        assert_eq!(got.len(), MAX_CMD_TOKENS);
        assert_eq!(got.last().map(String::as_str), Some("t79"));
    }

    #[test]
    fn a_token_of_515_bytes_stops_tokenizing_and_514_is_kept() {
        // Cmd_TokenizeString: arglen = strlen + 1 >= 516 returns.
        let ok = "x".repeat(514);
        assert_eq!(tokens(&format!("a {ok} b")).len(), 3);
        let big = "x".repeat(515);
        assert_eq!(tokens(&format!("a {big} b")), ["a"]);
    }

    #[test]
    fn args_is_the_rest_of_the_line_from_the_first_argument() {
        let mut a = Args::default();
        a.tokenize(b"say  \"hi there\" now");
        assert_eq!(a.args(), b"\"hi there\" now");
        a.tokenize(b"lone");
        assert_eq!(a.args(), b"");
    }

    #[test]
    fn semicolons_split_lines_except_inside_quotes() {
        let mut c = Console::new();
        let mut cv = Cvars::engine();
        let out = run(&mut c, &mut cv, "echo a;echo \"b;c\"\necho d");
        assert_eq!(out, "a \nb;c \nd \n");
    }

    /// The engine fixes: a line keeps its first 1023 bytes, and the rest of it goes.
    #[test]
    fn a_long_line_is_cut_at_1023_and_the_rest_of_it_is_dropped() {
        let text = format!("echo a{}echo b\necho c", " ".repeat(1100));
        let mut c = Console::new();
        let mut cv = Cvars::engine();
        assert_eq!(run(&mut c, &mut cv, &text), "a \nc \n");
        // The 1023rd byte still counts, the 1024th does not.
        let text = format!("echo {}xy", " ".repeat(1016));
        assert_eq!(text.len(), 1023);
        assert_eq!(run(&mut c, &mut cv, &text), "xy \n");
        assert_eq!(run(&mut c, &mut cv, &format!("{text}z")), "xy \n");
    }

    /// The engine fixes: no `;` breaks a line that starts with `//`.
    #[test]
    fn a_semicolon_in_a_comment_line_starts_no_command() {
        let mut c = Console::new();
        let mut cv = Cvars::engine();
        let text = "// off: echo a; echo b\necho c // d; echo e\n";
        // The rule looks at the first two bytes only, so the second comment still breaks.
        assert_eq!(run(&mut c, &mut cv, text), "c \ne \n");
        assert_eq!(run(&mut c, &mut cv, " // a; echo b\n"), "b \n");
        assert_eq!(
            run(&mut c, &mut cv, "echo a;// b; echo c\necho d"),
            "a \nd \n"
        );
    }

    #[test]
    fn wait_ends_the_frame_and_the_rest_runs_next_time() {
        let mut c = Console::new();
        let mut cv = Cvars::engine();
        assert_eq!(run(&mut c, &mut cv, "echo a;wait;echo b"), "a \n");
        assert_eq!(run(&mut c, &mut cv, ""), "b \n");
    }

    /// The game runs the buffer while a map loads, where no server is in reach.
    #[test]
    fn a_map_and_a_quit_without_a_server_wait_for_one() {
        let mut c = Console::new();
        let mut cv = Cvars::engine();
        let lines = "echo a;maxplayers 5;quit;echo b";
        assert_eq!(run(&mut c, &mut cv, lines), "a \nb \n");
        assert!(c.has_work());
        let mut sv = SvView::default();
        let mut env = Env {
            cvars: &mut cv,
            files: None,
            out: &mut String::new(),
            sv: Some(&mut sv),
            meta: None,
            game: None,
            engine_hooks: None,
        };
        c.execute(&mut env);
        assert!(!c.has_work());
        assert_eq!((sv.max_clients, sv.stop), (5, Some(Stop::Quit)));
    }

    /// `game.cfg` runs while the map loads. An rcon user or a ban in it must not get lost.
    #[test]
    fn the_address_lists_take_what_a_script_adds_during_a_load() {
        let mut c = Console::new();
        let mut cv = Cvars::engine();
        let lines = "rcon_adduser 10.0.0.1;addip 0 10.0.0.2";
        assert_eq!(run(&mut c, &mut cv, lines), "");
        let mut out = String::new();
        let mut sv = SvView::default();
        let mut env = Env {
            cvars: &mut cv,
            files: None,
            out: &mut out,
            sv: Some(&mut sv),
            meta: None,
            game: None,
            engine_hooks: None,
        };
        c.execute(&mut env);
        c.execute_string(&mut env, b"rcon_users");
        c.execute_string(&mut env, b"listip");
        assert_eq!(
            out,
            "Ban: \"10.0.0.2\" was added to the IP ban list permanently\n\
             Rcon user IP list:\n 10.  0.  0.  1\nIP filter list:\n 10.  0.  0.  2 : permanent\n"
        );
    }

    #[test]
    fn insert_text_runs_before_the_rest_of_the_buffer() {
        let mut c = Console::new();
        let mut cv = Cvars::engine();
        let mut out = String::new();
        let mut env = Env {
            cvars: &mut cv,
            files: None,
            out: &mut out,
            sv: None,
            meta: None,
            game: None,
            engine_hooks: None,
        };
        c.add_text(&mut env, b"echo one;echo three");
        c.insert_text(&mut env, b"echo two;");
        c.execute(&mut env);
        assert_eq!(out, "two \none \nthree \n");
    }

    #[test]
    fn add_text_refuses_past_the_buffer_and_says_so() {
        let mut c = Console::new();
        let mut cv = Cvars::engine();
        let mut out = String::new();
        let mut env = Env {
            cvars: &mut cv,
            files: None,
            out: &mut out,
            sv: None,
            meta: None,
            game: None,
            engine_hooks: None,
        };
        c.add_text(&mut env, "x".repeat(MAX_CMD_BUFFER - 1).as_bytes());
        c.add_text(&mut env, b"x");
        assert_eq!(out, "Cbuf_AddText: overflow\n");
    }

    #[test]
    fn echo_prints_each_argument_with_a_space() {
        let mut c = Console::new();
        let mut cv = Cvars::engine();
        assert_eq!(run(&mut c, &mut cv, "echo hi"), "hi \n");
        assert_eq!(run(&mut c, &mut cv, "ECHO a \"b c\""), "a b c \n");
    }

    #[test]
    fn an_alias_holds_the_rest_of_its_line_and_runs_it() {
        let mut c = Console::new();
        let mut cv = Cvars::engine();
        assert_eq!(run(&mut c, &mut cv, "alias hi echo hello"), "");
        assert_eq!(run(&mut c, &mut cv, "hi"), "hello \n");
        assert_eq!(
            run(&mut c, &mut cv, "alias"),
            "Current alias commands:\nhi : echo hello \n"
        );
    }

    #[test]
    fn an_alias_name_must_be_short_and_not_a_cvar() {
        let mut c = Console::new();
        let mut cv = Cvars::engine();
        let long = "a".repeat(MAX_ALIAS_NAME);
        assert_eq!(
            run(&mut c, &mut cv, &format!("alias {long} echo x")),
            "Alias name is too long\n"
        );
        assert_eq!(
            run(&mut c, &mut cv, "alias sv_gravity echo x"),
            "Alias name is invalid\n"
        );
        assert_eq!(
            run(&mut c, &mut cv, "alias CL_REBUY echo x"),
            "Alias name is invalid\n"
        );
    }

    #[test]
    fn a_name_that_is_a_command_is_not_shadowed_by_an_alias() {
        let mut c = Console::new();
        let mut cv = Cvars::engine();
        run(&mut c, &mut cv, "alias echo wait");
        assert_eq!(run(&mut c, &mut cv, "echo ok"), "ok \n");
    }

    #[test]
    fn a_cvar_name_prints_its_value_and_sets_it_with_an_argument() {
        let mut c = Console::new();
        let mut cv = Cvars::engine();
        assert_eq!(
            run(&mut c, &mut cv, "sv_gravity"),
            "\"sv_gravity\" is \"800\"\n"
        );
        assert_eq!(run(&mut c, &mut cv, "SV_GRAVITY 100"), "");
        assert_eq!(
            run(&mut c, &mut cv, "sv_gravity"),
            "\"sv_gravity\" is \"100\"\n"
        );
    }

    /// Cvar_IsMultipleTokens/Cvar_Command: an argv[0] which came from a quoted multi-word command
    /// only queries its first cvar token; it does not consume argv[1].
    #[test]
    fn a_quoted_multi_token_cvar_name_queries_its_first_token() {
        let mut c = Console::new();
        let mut cv = Cvars::new();
        cv.register("first", "old", 0);
        assert_eq!(
            run(&mut c, &mut cv, "\"first second\" changed"),
            "\"first\" is \"old\"\n"
        );
        assert_eq!(cv.string(CvarRef::Name("first")), "old");
    }

    /// Cvar_IsMultipleTokens, parses argv[0] with COM_Parse rather than splitting only ASCII
    /// whitespace. Leading or trailing quoted whitespace remains part of the failed cvar lookup,
    /// and punctuation creates a second token.
    #[test]
    fn cvar_command_uses_com_parse_for_argv_zero() {
        let mut c = Console::new();
        let mut cv = Cvars::engine();
        cv.set_string(CvarRef::Name("sv_echo_unknown_cmd"), "1");
        assert_eq!(
            run(&mut c, &mut cv, "\" sv_gravity\" 100"),
            "unknown command \" sv_gravity\"\n"
        );
        assert_eq!(cv.string(CvarRef::Name("sv_gravity")), "800");
        assert_eq!(
            run(&mut c, &mut cv, "\"sv_gravity \" 100"),
            "unknown command \"sv_gravity \"\n"
        );
        assert_eq!(cv.string(CvarRef::Name("sv_gravity")), "800");
        cv.register("a", "old", 0);
        assert_eq!(
            run(&mut c, &mut cv, "\"a,b\" changed"),
            "\"a\" is \"old\"\n"
        );
        assert_eq!(cv.string(CvarRef::Name("a")), "old");
    }

    /// Cmd_TokenizeString: a C command line ends at its first NUL before Cvar_Command reads its
    /// value.
    #[test]
    fn a_cvar_command_stops_at_its_first_nul() {
        let mut c = Console::new();
        let mut cv = Cvars::new();
        cv.register("plain", "old", 0);
        assert_eq!(run(&mut c, &mut cv, "plain first\0second"), "");
        assert_eq!(cv.string(CvarRef::Name("plain")), "first");
    }

    #[test]
    fn an_unknown_name_prints_nothing() {
        // The `#else` branch of Cmd_ExecuteString_internal prints nothing for a name
        // that is no command, alias or cvar on a server that is not connected.
        let mut c = Console::new();
        let mut cv = Cvars::engine();
        assert_eq!(run(&mut c, &mut cv, "no_such_thing 1"), "");
    }

    #[test]
    fn file_extensions_are_taken_after_the_last_dot_of_the_name() {
        assert_eq!(file_extension(b"cfg/server.cfg"), b"cfg");
        assert_eq!(file_extension(b"a.b.cfg"), b"cfg");
        assert_eq!(file_extension(b"a.cfg."), b"");
        assert_eq!(file_extension(b"dir.x/file"), b"");
        assert_eq!(file_extension(b"noext"), b"");
    }

    #[test]
    fn a_long_quoted_word_is_cut_at_the_token_limit() {
        let mut a = Args::default();
        let long = format!("\"{}\" x", "q".repeat(600));
        a.tokenize(long.as_bytes());
        assert_eq!(a.argc(), 0);
    }
}
