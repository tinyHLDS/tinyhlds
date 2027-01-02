//! `<game>/addons/th`: which plugins run, their files, and the `th` console command.

use crate::hub::Held;
use gs_proto::text::Text as _;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::sync::{Arc, Mutex};

use gs_engine::log::{Level, Sink};
use gs_engine::spawn::GameHooks;
use gs_hooks::surface::{CvarRef, EngineApi};
use gs_mod::{Ctx, Manager, PluginHost, PluginId};

use crate::access;
use crate::cfg::{self, Doc, Val};
use crate::life::{self, Setting};
use crate::logs::{Limits, Writer};
use crate::rights::{self, Rights};
use crate::vm::Runtime;
use crate::ScriptPlugin;
use crate::{cmds, settings};

/// The most plugin folders, TOML files and waiting requests.
const MAX_PLUGINS: usize = 128;
const MAX_FILES: usize = 512;
const MAX_REQUESTS: usize = 64;

/// The frames after a map start before the settings of `addons/th` apply, so that the
/// server's own config files have run.
const CONFIG_FRAMES: u8 = 2;

const TH_TOML: &str = "\
# Settings of the script system. Remove the `#` to change one.

[logs]
# The largest size of one log file in MiB, and the days a log file is kept.
# max_mb = 10
# days = 14

# The key of a player's `setinfo` that holds the password of admins.toml.
# password_key = \"_pw\"
";
const PLUGINS_TOML: &str = "\
# Every folder in scripting/ is a plugin and runs. A table here changes that for one.
# The order of the tables is the order of loading.

# [zombie]
# enabled = true
# maps = [\"zm_*\"]          # only on these maps
# main = \"zombie_plague.lua\" # the file that starts, when the folder has several
";
/// The commands a player gets at once and then each second.
const RATE_BURST: f64 = 20.0;
const RATE_PER_SECOND: f64 = 10.0;

const ADMINS_TOML: &str = "\
# Who has which rights. Read again by `th reload configs`.
# Rights: kick ban slay map cvar cvar_protected rcon chat vote menu slots immunity
# config, words of plugins, and all.
# A password is plain text, or sha256: and the 64 hex digits of its SHA-256.

# everyone = [\"vote\"]

# [groups.moderator]
# can = [\"kick\", \"chat\"]

# A steam_id entry counts only once Steam has approved the player: turn that connection on
# in steam.toml. Without it, use ip, or player_name with a password.
# [[admin]]
# name = \"Example\"
# steam_id = \"STEAM_0:1:12345\"   # or ip = \"10.0.0.0/8\", or player_name or tag with a password
# group = \"moderator\"
";
const COMMANDS_TOML: &str = "\
# The right each command needs, in place of the plugin's own. An empty text is everyone.

# kick = \"kick\"
# th_who = \"\"
";
const CVARS_TOML: &str = "\
# Server settings, applied at each map start after server.cfg.
# A file maps/<map>.toml can have a [cvars] table that wins over this one.

# mp_friendlyfire = 0
";

/// What a script or the console asks the manager to do at the next frame.
pub(crate) enum Request {
    Reload(String),
    ReloadConfigs,
    ReloadAll,
    Pause(String),
    Unpause(String),
    Load(String),
    Unload(String),
    /// `th` of a player, or one of the server console that reads the players.
    Client {
        player: u16,
        userid: i32,
        args: Vec<String>,
    },
}

#[derive(Default)]
struct Shared {
    /// The TOML files by their path in `addons/th`, each as it last read well.
    docs: BTreeMap<String, Doc>,
    map: String,
    loaded: BTreeSet<String>,
    /// The commands and the cvars of the loaded plugins, by plugin.
    commands: Vec<(&'static str, cmds::Info)>,
    cvars: Vec<(&'static str, settings::Record)>,
    requests: VecDeque<Request>,
}

/// What the manager and the scripts share.
pub(crate) struct Addon {
    root: PathBuf,
    /// The name of the game folder.
    pub(crate) game: String,
    log: Sink,
    /// None where nothing is written: the folder of a test.
    files: Option<Writer>,
    shared: Mutex<Shared>,
    access: Mutex<Access>,
    players: crate::players::Shared,
    /// The threads for files, stores and databases.
    pub(crate) hub: crate::hub::Hub,
    /// What the plugins see of each other.
    pub(crate) peers: crate::peers::Peers,
    pub(crate) geo: crate::geo::Geo,
    /// The texts of `addons/th/lang`.
    phrases: Mutex<Arc<crate::lang::Phrases>>,
    settings: AtomicU32,
}

/// Who may do what, and the players' command rates.
#[derive(Default)]
struct Access {
    rights: Rights,
    /// The key of a client's `setinfo` that holds its password.
    password_key: String,
    /// By userid: the commands left and when that was counted.
    rates: BTreeMap<i32, (f64, f64)>,
}

/// The [`Rights`] behind their lock.
pub(crate) struct RightsGuard<'a>(Held<'a, Access>);

impl std::ops::Deref for RightsGuard<'_> {
    type Target = Rights;

    fn deref(&self) -> &Rights {
        &self.0.rights
    }
}

impl std::ops::DerefMut for RightsGuard<'_> {
    fn deref_mut(&mut self) -> &mut Rights {
        &mut self.0.rights
    }
}

/// One plugin's part of [`Addon`].
pub(crate) struct PluginData {
    pub(crate) name: &'static str,
    pub(crate) dir: PathBuf,
    pub(crate) addon: Arc<Addon>,
}

/// Where a loading plugin leaves its state for the manager.
#[derive(Default)]
pub(crate) struct Out(Mutex<Option<Arc<Runtime>>>);

impl Out {
    pub(crate) fn set(&self, rt: Arc<Runtime>) {
        *self.0.lock().unwrap_or_else(|e| e.into_inner()) = Some(rt);
    }

    fn take(&self) -> Option<Arc<Runtime>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).take()
    }
}

impl Addon {
    fn shared(&self) -> Held<'_, Shared> {
        crate::hub::lock(&self.shared)
    }

    fn info(&self, text: &str) {
        self.line(Level::Info, &format!("tinyhlds: th: {text}"));
    }

    /// `addons/th`.
    pub(crate) fn root(&self) -> &Path {
        &self.root
    }

    pub(crate) fn host_log(&self) -> Sink {
        Arc::clone(&self.log)
    }

    /// At server stop: what is queued for the disk and the databases is finished.
    fn finish(&self) {
        for line in self.hub.stop(STOP_LIMIT) {
            self.error(&line);
        }
    }

    pub(crate) fn error(&self, text: &str) {
        self.line(Level::Error, &format!("tinyhlds: th: {text}"));
    }

    fn line(&self, level: Level, text: &str) {
        (self.log)(level, text);
        self.keep(level, text);
    }

    /// Writes a line of the server log into the day's file, and errors also to their own.
    fn keep(&self, level: Level, text: &str) {
        if let Some(files) = &self.files {
            files.line("", text);
            if level == Level::Error {
                files.line("errors", text);
            }
        }
    }

    /// `host`'s sink, which also keeps the lines in `logs/`.
    pub(crate) fn sink(self: &Arc<Self>, host: Sink) -> Sink {
        let addon = Arc::clone(self);
        Arc::new(move |level, text: &str| {
            host(level, text);
            addon.keep(level, text);
        })
    }

    pub(crate) fn log_line(&self, file: &str, text: &str) {
        if let Some(files) = &self.files {
            files.line(file, text);
        }
    }

    pub(crate) fn missing(&self, needs: &[String]) -> Vec<String> {
        let shared = self.shared();
        needs
            .iter()
            .filter(|n| !shared.loaded.contains(*n))
            .cloned()
            .collect()
    }

    pub(crate) fn players(&self) -> crate::players::Shared {
        self.players.clone()
    }

    pub(crate) fn shared_phrases(&self) -> Arc<crate::lang::Phrases> {
        self.phrases
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// The shared text `key` in the first of `codes` that has it.
    pub(crate) fn phrase(&self, codes: &[&str], key: &str) -> Option<String> {
        let phrases = self.shared_phrases();
        let found = codes.iter().find_map(|c| phrases.get(*c)?.get(key));
        found.cloned()
    }

    /// A number that changes each time the TOML files are read.
    pub(crate) fn settings_read(&self) -> u32 {
        self.settings.load(Relaxed)
    }

    pub(crate) fn doc(&self, path: &str) -> Option<Doc> {
        self.shared().docs.get(path).cloned()
    }

    fn access(&self) -> Held<'_, Access> {
        crate::hub::lock(&self.access)
    }

    pub(crate) fn rights(&self) -> RightsGuard<'_> {
        RightsGuard(self.access())
    }

    pub(crate) fn password_key(&self) -> String {
        self.access().password_key.clone()
    }

    /// Takes one command of the client with `userid`: 20 at once, then 10 a second.
    pub(crate) fn spend(&self, userid: i32, now: f64) -> bool {
        let mut access = self.access();
        if access.rates.len() >= MAX_PLUGINS {
            access.rates.retain(|_, (_, at)| now - *at < 2.0);
        }
        let (left, at) = access.rates.entry(userid).or_insert((RATE_BURST, now));
        *left = (*left + (now - *at).max(0.0) * RATE_PER_SECOND).min(RATE_BURST);
        *at = now;
        let has = *left >= 1.0;
        if has {
            *left -= 1.0;
        }
        has
    }

    /// The right the command `name` needs: what `commands.toml` says, else `declared`.
    pub(crate) fn command_right(&self, name: &str, declared: &str) -> String {
        let shared = self.shared();
        let set = shared
            .docs
            .get("configs/commands.toml")
            .and_then(|d| d.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)));
        match set.map(|(_, i)| &i.value) {
            Some(Val::Str(s)) => s.clone(),
            _ => declared.to_string(),
        }
    }

    pub(crate) fn commands(&self) -> Vec<(&'static str, cmds::Info)> {
        self.shared().commands.clone()
    }

    pub(crate) fn cvars(&self) -> Vec<(&'static str, settings::Record)> {
        self.shared().cvars.clone()
    }

    pub(crate) fn add_cvar(&self, plugin: &'static str, record: settings::Record) {
        self.shared().cvars.push((plugin, record));
    }

    /// The other plugin that has the command `name`.
    pub(crate) fn owner_of(&self, name: &str, but: &str) -> Option<&'static str> {
        let shared = self.shared();
        let found = shared
            .commands
            .iter()
            .find(|(p, c)| *p != but && c.name == name);
        found.map(|(p, _)| *p)
    }

    /// Reads `admins.toml`. A file that cannot be read or parsed gives nobody a right.
    fn read_admins(&self) {
        let path = self.root.join("configs").join("admins.toml");
        let parsed =
            cfg::read_text(&path).and_then(|text| rights::parse_admins(&text.unwrap_or_default()));
        let (entries, everyone) = match parsed {
            Ok((entries, everyone, bad)) => {
                for e in bad {
                    self.error(&format!("configs/admins.toml: {e}"));
                }
                (entries, everyone)
            }
            Err(e) => {
                self.error(&format!("configs/admins.toml: {e}; nobody has rights"));
                Default::default()
            }
        };
        let key = match self
            .doc("configs/th.toml")
            .and_then(|d| d.get("password_key").map(|i| i.value.clone()))
        {
            Some(Val::Str(key)) if !key.is_empty() => key,
            _ => "_pw".to_string(),
        };
        let mut access = self.access();
        access.password_key = key;
        access.rights.set_file(entries, everyone);
    }

    pub(crate) fn request(&self, request: Request) -> Result<(), String> {
        let mut shared = self.shared();
        if shared.requests.len() >= MAX_REQUESTS {
            return Err("too many requests wait".to_string());
        }
        shared.requests.push_back(request);
        Ok(())
    }

    /// The files of the current map, the weakest first: its prefix's and its own.
    fn map_files(&self) -> Vec<(String, Doc)> {
        let shared = self.shared();
        let map = shared.map.to_ascii_lowercase();
        let prefix = map
            .split_once('_')
            .map(|(p, _)| format!("configs/maps/prefix_{p}.toml"));
        prefix
            .into_iter()
            .chain([format!("configs/maps/{map}.toml")])
            .filter_map(|path| shared.docs.get(&path).map(|d| (path, d.clone())))
            .collect()
    }

    /// The values of a plugin's settings on the current map.
    pub(crate) fn values(&self, name: &str, settings: &[Setting], log: &Sink) -> Vec<Val> {
        let own = format!("configs/plugins/{name}.toml");
        let mut layers: Vec<(String, Doc)> = self.doc(&own).map(|d| (own, d)).into_iter().collect();
        for (path, doc) in self.map_files() {
            if let Some(Val::Table(t)) = doc.get(name).map(|i| &i.value) {
                layers.push((path, t.clone()));
            }
        }
        life::resolve(settings, &layers, &mut |text| {
            log(Level::Error, &format!("tinyhlds: th: {text}"));
        })
    }

    /// Writes `configs/plugins/<name>.toml` with the defaults, when there is none.
    pub(crate) fn write_defaults(&self, name: &str, text: impl FnOnce() -> String) {
        let path = format!("configs/plugins/{name}.toml");
        if let Some(files) = &self.files {
            if !self.shared().docs.contains_key(&path) {
                files.create(self.root.join(path), text());
            }
        }
    }

    /// Reads the TOML files again. A broken file keeps what it had.
    fn refresh(&self) {
        let mut phrases = crate::lang::Phrases::new();
        for e in crate::lang::read(&self.root.join("lang"), &mut phrases) {
            self.error(&e);
        }
        *self.phrases.lock().unwrap_or_else(|e| e.into_inner()) = Arc::new(phrases);
        let mut paths = Vec::new();
        let configs = self.root.join("configs");
        toml_files(&configs, "configs", &mut paths);
        toml_files(&configs.join("maps"), "configs/maps", &mut paths);
        toml_files(&configs.join("plugins"), "configs/plugins", &mut paths);
        for (name, path) in folders(&configs.join("plugins")) {
            toml_files(&path, &format!("configs/plugins/{name}"), &mut paths);
        }
        let mut docs = BTreeMap::new();
        for (rel, path) in paths {
            // Read by itself: a broken one keeps no last good values.
            if rel == "configs/admins.toml" {
                continue;
            }
            let read =
                cfg::read_text(&path).and_then(|text| text.map(|t| cfg::parse(&t)).transpose());
            match read {
                Ok(Some(doc)) => {
                    docs.insert(rel, doc);
                }
                Ok(None) => {}
                Err(mut e) => {
                    // The text of the error may show a line, and this file has passwords.
                    if rel == "configs/databases.toml" {
                        let line = e.split(':').next().unwrap_or_default();
                        e = format!("{line} is broken");
                    }
                    self.error(&format!("{rel}: {e}; the last good values stay"));
                    if let Some(old) = self.doc(&rel) {
                        docs.insert(rel, old);
                    }
                }
            }
        }
        docs.remove("configs/admins.toml");
        self.shared().docs = docs;
        self.settings.fetch_add(1, Relaxed);
        if let Err(e) = self.hub.web.changed(self.doc(crate::web::CONFIG)) {
            self.error(&e);
        }
        self.read_admins();
        if let Some(files) = &self.files {
            let mut limits = Limits::default();
            let logs = self.doc("configs/th.toml");
            if let Some(Val::Table(t)) = logs.as_ref().and_then(|d| d.get("logs")).map(|i| &i.value)
            {
                let number = |key: &str| match t.get(key).map(|i| &i.value) {
                    Some(Val::Int(n)) if *n > 0 => Some((*n).min(1024) as u64),
                    _ => None,
                };
                if let Some(mb) = number("max_mb") {
                    limits.max_bytes = mb << 20;
                }
                if let Some(days) = number("days") {
                    limits.max_days = days;
                }
            }
            files.limits(limits);
        }
    }
}

/// The `.toml` files of `dir`, with their paths in `addons/th`.
fn toml_files(dir: &Path, rel: &str, out: &mut Vec<(String, PathBuf)>) {
    let mut found: Vec<_> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            let ours = name.ends_with(".toml") && e.path().is_file();
            ours.then(|| (format!("{rel}/{name}"), e.path()))
        })
        .collect();
    found.sort();
    found.truncate(MAX_FILES.saturating_sub(out.len()));
    out.extend(found);
}

fn plugin_name(name: &str) -> bool {
    (1..=32).contains(&name.len())
        && !["all", "configs"].contains(&name)
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// The folders of `dir` whose names a plugin can have, by name.
fn folders(dir: &Path) -> Vec<(String, PathBuf)> {
    let mut found: Vec<_> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            (plugin_name(&name) && e.path().is_dir()).then(|| (name, e.path()))
        })
        .collect();
    found.sort();
    found.truncate(MAX_PLUGINS);
    found
}

/// What `plugins.toml` says of one plugin.
struct Entry {
    enabled: bool,
    maps: Vec<String>,
    main: Option<String>,
}

/// `plugin.toml`: what a plugin needs, would like and offers.
#[derive(Default)]
struct Links {
    needs: Vec<String>,
    wants: Vec<String>,
    provides: Vec<String>,
}

struct Loaded {
    name: String,
    id: PluginId,
    rt: Arc<Runtime>,
}

/// The plugins of `<game>/addons/th`, as the server's plugin manager.
pub struct Addons {
    addon: Arc<Addon>,
    loaded: Vec<Loaded>,
    /// Turned off and on by `th unload` and `th load`, whatever the files say.
    off: BTreeSet<String>,
    forced: BTreeSet<String>,
    /// Why a plugin did not load, for `th plugins`.
    failed: BTreeMap<String, String>,
    running: bool,
    /// Whether the hooks of [`access`] are in.
    hooked: bool,
    /// Frames until the configs of the map apply.
    wait: Option<u8>,
}

impl Addons {
    /// The addon folder of the game folder `game`, or None when it has none. With
    /// `create`, as the server program has it, missing folders and default files are
    /// made first and the logs are written. A file that is there is never changed.
    pub fn open(game: &Path, create: bool, log: Sink) -> Option<Addons> {
        let root = game.join("addons").join("th");
        if create {
            if let Err(e) = make_folders(&root) {
                log(
                    Level::Error,
                    &format!("tinyhlds: th: cannot make {}: {e}", root.display()),
                );
            }
        }
        if !root.is_dir() {
            return None;
        }
        let game = game
            .canonicalize()
            .ok()
            .and_then(|p| {
                p.file_name()
                    .map(|n| gs_proto::text::of_os(&n).into_owned())
            })
            .unwrap_or_default();
        let addon = Arc::new(Addon {
            files: create.then(|| Writer::start(root.join("logs"))),
            root,
            game,
            log,
            shared: Mutex::default(),
            access: Mutex::default(),
            players: Default::default(),
            hub: Default::default(),
            peers: Default::default(),
            geo: Default::default(),
            phrases: Default::default(),
            settings: Default::default(),
        });
        addon.geo.start(&addon.root.join("data"));
        Some(Addons {
            addon,
            loaded: Vec::new(),
            off: BTreeSet::new(),
            forced: BTreeSet::new(),
            failed: BTreeMap::new(),
            running: false,
            hooked: false,
            wait: None,
        })
    }

    fn folders(&self) -> Vec<(String, PathBuf)> {
        folders(&self.addon.root.join("scripting"))
    }

    /// `plugins.toml`, in the order of the file.
    fn entries(&self) -> Vec<(String, Entry)> {
        let doc = self.addon.doc("configs/plugins.toml").unwrap_or_default();
        cfg::in_order(&doc)
            .into_iter()
            .map(|(name, item)| {
                let mut entry = Entry {
                    enabled: true,
                    maps: Vec::new(),
                    main: None,
                };
                let mut bad = !matches!(item.value, Val::Table(_));
                if let Val::Table(t) = &item.value {
                    for (key, value) in t {
                        match (key.as_str(), &value.value) {
                            ("enabled", Val::Bool(b)) => entry.enabled = *b,
                            ("main", Val::Str(s)) => entry.main = Some(s.clone()),
                            // Read again when a connection is opened.
                            ("network", Val::Bool(_)) => {}
                            ("network", Val::List(l))
                                if l.iter().all(|v| matches!(v, Val::Str(_))) => {}
                            ("maps", Val::List(l)) => {
                                for v in l {
                                    match v {
                                        Val::Str(s) => entry.maps.push(s.clone()),
                                        _ => bad = true,
                                    }
                                }
                            }
                            _ => bad = true,
                        }
                    }
                }
                if bad {
                    self.addon.error(&format!(
                        "configs/plugins.toml:{}: [{name}] takes enabled, maps, main and network; \
                         {name} is off",
                        item.line
                    ));
                    entry.enabled = false;
                }
                (name.clone(), entry)
            })
            .collect()
    }

    /// The plugins that should run on `map`, in the order of loading.
    fn wanted(&self, map: &str) -> Vec<String> {
        let folders: BTreeSet<String> = self.folders().into_iter().map(|(n, _)| n).collect();
        let entries = self.entries();
        let mut out = Vec::new();
        for (name, entry) in &entries {
            let here = entry.maps.is_empty() || entry.maps.iter().any(|p| cfg::matches(p, map));
            if folders.contains(name) && entry.enabled && here {
                out.push(name.clone());
            }
        }
        out.extend(
            folders
                .iter()
                .filter(|n| !entries.iter().any(|(e, _)| e == *n) || self.forced.contains(*n))
                .filter(|n| !out.contains(n))
                .cloned()
                .collect::<Vec<_>>(),
        );
        out.retain(|n| !self.off.contains(n));
        out
    }

    /// The entry file of the plugin `name`, and its plugin.
    fn build(&self, name: &str) -> Result<(ScriptPlugin, Arc<Out>), String> {
        let dir = self.addon.root.join("scripting").join(name);
        let mut files: Vec<String> = std::fs::read_dir(&dir)
            .map_err(|_| format!("there is no folder scripting/{name}"))?
            .flatten()
            .filter(|e| e.path().is_file())
            .filter_map(|e| e.file_name().into_string().ok())
            // `<library>.d.lua` describes a library for editors and is no script.
            .filter(|f| f.ends_with(".lua") && !f.ends_with(".d.lua"))
            .collect();
        files.sort();
        let main = self
            .entries()
            .into_iter()
            .find(|(n, _)| n == name)
            .and_then(|(_, e)| e.main);
        let own = format!("{name}.lua");
        let file = match main {
            Some(main) if files.contains(&main) => main,
            Some(main) => return Err(format!("there is no file {main} in scripting/{name}")),
            None if files.len() == 1 => files.remove(0),
            None if files.contains(&own) => own,
            None => {
                return Err(format!(
                    "which file starts? Name one {own}, or set main under [{name}] in \
                     configs/plugins.toml"
                ))
            }
        };
        let path = dir.join(&file);
        let size = path.metadata().map_err(|e| e.to_string())?.len();
        if size > life::MAX_SOURCE {
            return Err(format!("{file} is too large"));
        }
        let source = std::fs::read(&path).map_err(|e| format!("{file}: {e}"))?;
        let data = Arc::new(PluginData {
            name: crate::intern(name),
            dir,
            addon: Arc::clone(&self.addon),
        });
        let out = Arc::new(Out::default());
        Ok((
            ScriptPlugin::managed(data, Arc::clone(&out), &file, source),
            out,
        ))
    }

    fn find(&self, name: &str) -> Option<usize> {
        self.loaded.iter().position(|l| l.name == name)
    }

    fn mark_loaded(&self) {
        let mut commands = Vec::new();
        let mut cvars = Vec::new();
        for l in &self.loaded {
            let name = crate::intern(&l.name);
            commands.extend(l.rt.command_infos().into_iter().map(|c| (name, c)));
            cvars.extend(l.rt.cvar_records().into_iter().map(|c| (name, c)));
        }
        let list = self.loaded.iter().map(|l| crate::peers::Peer {
            name: crate::intern(&l.name),
            rt: Arc::downgrade(&l.rt),
        });
        self.addon.peers.set(list.collect());
        *crate::hub::lock(&self.addon.peers.failed) = self.failed.clone();
        let mut shared = self.addon.shared();
        shared.loaded = self.loaded.iter().map(|l| l.name.clone()).collect();
        (shared.commands, shared.cvars) = (commands, cvars);
    }

    /// Loads `name`, beside `old` for a reload. The error carries what it needs and
    /// found missing.
    fn load<G: 'static>(
        &mut self,
        host: &mut PluginHost<G>,
        ctx: &mut Ctx<'_, G>,
        name: &str,
        old: Option<PluginId>,
    ) -> Result<Loaded, (String, Vec<String>)> {
        let lacking: Vec<String> = self
            .links(name)
            .needs
            .into_iter()
            .filter(|need| {
                self.find(need).is_none() && self.addon.peers.provider(need, name).is_none()
            })
            .collect();
        if !lacking.is_empty() {
            let e = format!("needs {}, which is not loaded", lacking.join(", "));
            return Err((e, lacking));
        }
        let (plugin, out) = self.build(name).map_err(|e| (e, Vec::new()))?;
        // The new version adds its own admins while it loads; a failed load keeps the old ones.
        let kept = self.addon.rights().take(name);
        let id = host.load_beside(
            Box::new(plugin),
            old,
            ctx.hooks,
            ctx.eng,
            ctx.combat.as_deref_mut(),
        );
        let rt = out.take();
        if id.is_err() {
            self.addon.rights().restore(name, kept);
        }
        match (id, rt) {
            (Ok(id), Some(rt)) => {
                if ctx.eng.cvar_get_float(CvarRef::Name("developer")) != 0.0 {
                    self.check_descriptions(name, &rt);
                }
                Ok(Loaded {
                    name: name.to_string(),
                    id,
                    rt,
                })
            }
            (Ok(id), None) => {
                host.unload(id, ctx.hooks, ctx.combat.as_deref_mut());
                Err(("it has no state".to_string(), Vec::new()))
            }
            (Err(e), rt) => Err((e, rt.map(|r| r.missing()).unwrap_or_default())),
        }
    }

    /// One warning for each library whose `<library>.d.lua` names other functions than
    /// the plugin provides. A function counts when a line starts `function <library>.name(`.
    fn check_descriptions(&self, name: &str, rt: &Runtime) {
        let dir = self.addon.root.join("scripting").join(name);
        for (lib, functions) in &rt.host().provided {
            // The name becomes part of a path.
            if !lib.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
                continue;
            }
            let file = format!("{lib}.d.lua");
            let Ok(Some(text)) = cfg::read_text(&dir.join(&file)) else {
                continue;
            };
            let head = format!("function {lib}.");
            let described: BTreeSet<&str> = text
                .lines()
                .filter_map(|l| l.strip_prefix(&head)?.split_once('('))
                .map(|(function, _)| function.trim())
                .collect();
            let lacking: Vec<&str> = functions
                .keys()
                .map(String::as_str)
                .filter(|f| !described.contains(f))
                .collect();
            let extra: Vec<&str> = described
                .iter()
                .copied()
                .filter(|f| !functions.contains_key(*f))
                .collect();
            if !lacking.is_empty() || !extra.is_empty() {
                self.addon.info(&format!(
                    "warning: scripting/{name}/{file} differs from the library: not described: [{}], \
                     not provided: [{}]",
                    lacking.join(", "),
                    extra.join(", ")
                ));
            }
        }
    }

    /// The `plugin.toml` of a plugin's folder.
    fn links(&self, name: &str) -> Links {
        let path = self
            .addon
            .root
            .join("scripting")
            .join(name)
            .join("plugin.toml");
        let read = cfg::read_text(&path).and_then(|text| match text {
            Some(text) => cfg::parse(&text).map(Some),
            None => Ok(None),
        });
        let mut links = Links::default();
        let doc = match read {
            Ok(Some(doc)) => doc,
            Ok(None) => return links,
            Err(e) => {
                self.addon
                    .error(&format!("scripting/{name}/plugin.toml: {e}"));
                return links;
            }
        };
        for (key, item) in &doc {
            let into = match key.as_str() {
                "needs" => &mut links.needs,
                "wants" => &mut links.wants,
                "provides" => &mut links.provides,
                _ => continue,
            };
            if let Val::List(list) = &item.value {
                into.extend(list.iter().filter_map(|v| match v {
                    Val::Str(s) => Some(s.clone()),
                    _ => None,
                }));
            }
        }
        links
    }

    /// `names` with what each needs or wants before it, as their `plugin.toml` say. Those
    /// that need each other in a circle are left out, and the circle is named.
    fn in_order(&mut self, names: Vec<String>) -> Vec<String> {
        let links: BTreeMap<String, Links> =
            names.iter().map(|n| (n.clone(), self.links(n))).collect();
        let by = |wanted: &str| {
            names
                .iter()
                .find(|n| *n == wanted || links[*n].provides.iter().any(|p| p == wanted))
        };
        fn visit<'a>(
            name: &'a String,
            links: &BTreeMap<String, Links>,
            by: &dyn Fn(&str) -> Option<&'a String>,
            path: &mut Vec<&'a String>,
            out: &mut Vec<String>,
            circles: &mut Vec<Vec<String>>,
        ) {
            if out.contains(name) || circles.iter().any(|c| c.contains(name)) {
                return;
            }
            path.push(name);
            let own = &links[name];
            for (wanted, needed) in own
                .needs
                .iter()
                .map(|n| (n, true))
                .chain(own.wants.iter().map(|w| (w, false)))
            {
                let Some(next) = by(wanted).filter(|n| *n != name) else {
                    continue;
                };
                match path.iter().position(|p| *p == next) {
                    Some(at) if needed => {
                        let mut circle: Vec<String> =
                            path[at..].iter().map(|s| (*s).clone()).collect();
                        circle.push(next.clone());
                        circles.push(circle);
                    }
                    Some(_) => {}
                    None => visit(next, links, by, path, out, circles),
                }
            }
            path.pop();
            if !circles.iter().any(|c| c.contains(name)) {
                out.push(name.clone());
            }
        }
        let (mut out, mut circles) = (Vec::new(), Vec::new());
        for name in &names {
            visit(name, &links, &by, &mut Vec::new(), &mut out, &mut circles);
        }
        for circle in circles {
            let e = format!("they need each other in a circle: {}", circle.join(" -> "));
            self.addon.error(&format!("{} not loaded: {e}", circle[0]));
            for name in circle {
                out.retain(|n| *n != name);
                self.failed.insert(name, e.clone());
            }
        }
        out
    }

    /// Loads each of `names` that is not loaded, the needed ones first.
    fn load_all<G: 'static>(
        &mut self,
        host: &mut PluginHost<G>,
        ctx: &mut Ctx<'_, G>,
        mut names: Vec<String>,
    ) -> Vec<String> {
        names.retain(|n| self.find(n).is_none());
        let mut names = self.in_order(names);
        let mut new = Vec::new();
        loop {
            let mut waiting = Vec::new();
            let mut progress = false;
            for name in &names {
                match self.load(host, ctx, name, None) {
                    Ok(loaded) => {
                        progress = true;
                        self.failed.remove(name);
                        self.loaded.push(loaded);
                        self.mark_loaded();
                        new.push(name.clone());
                        self.addon.info(&format!("{name} is loaded"));
                    }
                    Err((_, missing)) if !missing.is_empty() => {
                        waiting.push((name.clone(), missing));
                    }
                    Err((e, _)) => {
                        self.addon.error(&format!("{name} is not loaded: {e}"));
                        self.failed.insert(name.clone(), e);
                    }
                }
            }
            if !progress {
                for (name, missing) in waiting {
                    let e = format!("needs {}, which is not loaded", missing.join(", "));
                    self.addon.error(&format!("{name} is not loaded: it {e}"));
                    self.failed.insert(name, e);
                }
                self.mark_loaded();
                return new;
            }
            names = waiting.into_iter().map(|(n, _)| n).collect();
        }
    }

    fn unload<G: 'static>(&mut self, host: &mut PluginHost<G>, ctx: &mut Ctx<'_, G>, at: usize) {
        let old = self.loaded.remove(at);
        old.rt.event(ctx.eng, life::END, &[]);
        old.rt.close_network();
        host.unload(old.id, ctx.hooks, ctx.combat.as_deref_mut());
        drop(self.addon.rights().take(&old.name));
        self.mark_loaded();
        self.addon.info(&format!("{} is unloaded", old.name));
    }

    /// Hands the answers of the threads to the plugins that asked.
    fn deliver<G: 'static>(&self, host: &PluginHost<G>, eng: &mut dyn EngineApi) {
        let paused = |l: &Loaded| host.is_paused(l.id) != Some(false);
        // A paused plugin hears its answers when it runs again.
        let asleep: Vec<u64> = (self.loaded.iter())
            .filter(|l| paused(l))
            .map(|l| l.rt.serial())
            .collect();
        let mut later = Vec::new();
        for mut answer in self.addon.hub.take(&asleep) {
            match self.loaded.iter().find(|l| l.rt.serial() == answer.serial) {
                // Paused by an answer before this one.
                Some(l) if paused(l) => later.push(answer),
                Some(l) => {
                    let push = std::mem::replace(&mut answer.push, Box::new(|_| 0));
                    match answer.socket {
                        Some(socket) => l.rt.socket_said(eng, socket, push),
                        None => l.rt.answer(eng, answer.rf, push),
                    }
                }
                // A socket of a plugin that is gone is closed: nothing to say.
                None if answer.socket.is_some() => {}
                None => self.addon.info(&format!(
                    "the answer of {} is dropped: the plugin that asked is gone",
                    answer.what
                )),
            }
        }
        self.addon.hub.keep(later);
    }

    /// Unloads the plugins whose needs are gone.
    fn drop_orphans<G: 'static>(&mut self, host: &mut PluginHost<G>, ctx: &mut Ctx<'_, G>) {
        while let Some(at) = self
            .loaded
            .iter()
            .position(|l| !self.addon.missing(&l.rt.declared().needs).is_empty())
        {
            self.unload(host, ctx, at);
        }
    }

    /// Makes the loaded plugins the ones `map` wants.
    fn sync<G: 'static>(&mut self, host: &mut PluginHost<G>, ctx: &mut Ctx<'_, G>, map: &str) {
        let wanted = self.wanted(map);
        for at in (0..self.loaded.len()).rev() {
            if !wanted.contains(&self.loaded[at].name) {
                self.unload(host, ctx, at);
            }
        }
        self.drop_orphans(host, ctx);
        self.failed.clear();
        let kept: Vec<Arc<Runtime>> = self.loaded.iter().map(|l| Arc::clone(&l.rt)).collect();
        self.load_all(host, ctx, wanted);
        for rt in kept {
            changed(&rt, ctx.eng);
        }
    }

    /// Loads the new version of `name`, and only then removes the old one.
    fn reload<G: 'static>(&mut self, host: &mut PluginHost<G>, ctx: &mut Ctx<'_, G>, name: &str) {
        let Some(at) = self.find(name) else {
            self.load_all(host, ctx, vec![name.to_string()]);
            self.start_new(host, ctx.eng, &[name.to_string()]);
            return;
        };
        let old = self.loaded[at].id;
        match self.load(host, ctx, name, Some(old)) {
            Ok(new) => {
                let paused = host.is_paused(old) == Some(true);
                self.loaded[at].rt.event(ctx.eng, life::END, &[]);
                self.loaded[at].rt.close_network();
                host.unload(old, ctx.hooks, ctx.combat.as_deref_mut());
                if paused {
                    host.pause(new.id);
                }
                self.loaded[at] = new;
                self.mark_loaded();
                self.addon.info(&format!("{name} is reloaded"));
                self.start_new(host, ctx.eng, &[name.to_string()]);
            }
            Err((e, _)) => self
                .addon
                .error(&format!("reload of {name} failed, the old one stays: {e}")),
        }
    }

    /// Tells plugins loaded into a running map that the configs are there and the map
    /// started.
    fn start_new<G: 'static>(
        &mut self,
        host: &mut PluginHost<G>,
        eng: &mut dyn EngineApi,
        names: &[String],
    ) {
        if !self.running || self.wait.is_some() {
            return;
        }
        let new: Vec<_> = self
            .loaded
            .iter()
            .filter(|l| names.contains(&l.name) && host.is_paused(l.id) == Some(false))
            .map(|l| Arc::clone(&l.rt))
            .collect();
        for rt in new {
            rt.event(eng, life::CONFIGS, &[]);
            rt.started(eng);
        }
    }

    /// Calls `f` for each plugin that takes events now. A handler may have paused its own
    /// plugin, so each is asked just before its call.
    fn each_awake<G: 'static>(&self, host: &PluginHost<G>, mut f: impl FnMut(&Arc<Runtime>)) {
        for l in &self.loaded {
            if host.is_paused(l.id) == Some(false) {
                f(&l.rt);
            }
        }
    }

    /// Sets the server settings of `cvars.toml`, then of the map's files.
    fn apply_cvars(&self, eng: &mut dyn EngineApi) {
        let own = "configs/cvars.toml".to_string();
        let mut layers: Vec<(String, Doc)> =
            self.addon.doc(&own).map(|d| (own, d)).into_iter().collect();
        for (path, doc) in self.addon.map_files() {
            if let Some(Val::Table(t)) = doc.get("cvars").map(|i| &i.value) {
                layers.push((path, t.clone()));
            }
        }
        for (file, doc) in layers {
            for (name, item) in cfg::in_order(&doc) {
                let value = match &item.value {
                    Val::Bool(b) => u8::from(*b).to_string(),
                    Val::Int(i) => i.to_string(),
                    Val::Num(n) => n.to_string(),
                    Val::Str(s) if !s.chars().any(char::is_control) => s.clone(),
                    _ => {
                        self.addon.error(&format!(
                            "{file}:{}: {name} is not a setting's value",
                            item.line
                        ));
                        continue;
                    }
                };
                let word = name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_');
                if !word {
                    self.addon
                        .error(&format!("{file}:{}: {name} is no cvar name", item.line));
                    continue;
                }
                eng.cvar_set_string(CvarRef::Name(name), &value);
            }
        }
    }

    fn handle<G: 'static>(
        &mut self,
        host: &mut PluginHost<G>,
        ctx: &mut Ctx<'_, G>,
        request: Request,
    ) {
        let map = self.addon.shared().map.clone();
        match request {
            Request::Reload(name) => {
                self.addon.refresh();
                self.reload(host, ctx, &name);
            }
            Request::ReloadAll => {
                self.addon.refresh();
                let names: Vec<_> = self.loaded.iter().map(|l| l.name.clone()).collect();
                for name in &names {
                    self.reload(host, ctx, name);
                }
                let new = self.load_all(host, ctx, self.wanted(&map));
                self.start_new(host, ctx.eng, &new);
            }
            Request::ReloadConfigs => {
                self.addon.refresh();
                self.addon.geo.start(&self.addon.root.join("data"));
                self.apply_cvars(ctx.eng);
                self.each_awake(host, |rt| changed(rt, ctx.eng));
                self.addon.info("the configs are read again");
            }
            Request::Pause(name) => match self.find(&name) {
                Some(at) if host.is_paused(self.loaded[at].id) == Some(false) => {
                    self.loaded[at].rt.event(ctx.eng, life::PAUSE, &[]);
                    host.pause(self.loaded[at].id);
                    self.addon.info(&format!("{name} is paused"));
                }
                _ => self.addon.error(&format!("{name} is not running")),
            },
            Request::Unpause(name) => match self.find(&name) {
                Some(at) if host.is_paused(self.loaded[at].id) == Some(true) => {
                    host.resume(self.loaded[at].id);
                    self.loaded[at].rt.event(ctx.eng, life::UNPAUSE, &[]);
                    self.addon.info(&format!("{name} runs again"));
                }
                _ => self.addon.error(&format!("{name} is not paused")),
            },
            Request::Load(name) => {
                self.off.remove(&name);
                self.forced.insert(name.clone());
                self.addon.refresh();
                let new = self.load_all(host, ctx, vec![name]);
                self.start_new(host, ctx.eng, &new);
            }
            Request::Client {
                player,
                userid,
                args,
            } => {
                // The player of the request may have left since.
                if player == 0 || ctx.eng.player_userid(player) == userid {
                    let said = self.client_th(host, ctx.eng, player, &args);
                    for line in said.lines() {
                        cmds::reply(ctx.eng, player, line);
                    }
                }
            }
            Request::Unload(name) => {
                self.forced.remove(&name);
                self.off.insert(name.clone());
                match self.find(&name) {
                    Some(at) => {
                        self.unload(host, ctx, at);
                        self.drop_orphans(host, ctx);
                    }
                    None => self.addon.error(&format!("{name} is not loaded")),
                }
            }
        }
    }

    /// `th` of a player, or a verb of the server console that reads the players.
    fn client_th<G: 'static>(
        &mut self,
        host: &mut PluginHost<G>,
        eng: &mut dyn EngineApi,
        player: u16,
        args: &[String],
    ) -> String {
        let word = |i: usize| args.get(i).map(String::as_str);
        let verb = word(0).unwrap_or("help");
        let right = access::verb_right(&self.addon, verb);
        if !cmds::allowed(&self.addon, eng, player, &right) {
            return "You have no access to that command.\n".to_string();
        }
        match (verb, word(1)) {
            ("help", page) => access::help(&self.addon, Some(eng), player, page),
            ("who", _) => access::who(&self.addon, eng),
            ("cvars", Some(plugin)) => access::cvars(&self.addon, eng, plugin),
            _ => self.verbs(host, args),
        }
    }

    /// The verbs of `th` that need no engine.
    fn verbs<G: 'static>(&mut self, host: &PluginHost<G>, args: &[String]) -> String {
        let word = |i: usize| args.get(i).map(String::as_str);
        let known = |name: &str| {
            plugin_name(name) && self.folders().iter().any(|(n, _)| n == name)
                || self.find(name).is_some()
        };
        let (request, said) = match (word(0), word(1)) {
            (Some("plugins"), None) => return self.list(host),
            (Some("admins"), None) => return access::admins(&self.addon),
            (Some("help") | None, None) => {
                return format!("{HELP}{}", access::help(&self.addon, None, 0, None))
            }
            (Some("help"), page) => return access::help(&self.addon, None, 0, page),
            (Some("who"), None) | (Some("cvars"), Some(_)) => {
                let request = Request::Client {
                    player: 0,
                    userid: 0,
                    args: args.to_vec(),
                };
                return self.addon.request(request).err().unwrap_or_default();
            }
            (Some("reload"), Some("configs")) => {
                (Request::ReloadConfigs, "reading the configs".to_string())
            }
            (Some("reload"), Some("all")) => (Request::ReloadAll, "reloading all".to_string()),
            (Some(verb), Some(name)) => {
                let (request, doing): (fn(String) -> Request, &str) = match verb {
                    "reload" => (Request::Reload, "reloading"),
                    "pause" => (Request::Pause, "pausing"),
                    "unpause" => (Request::Unpause, "unpausing"),
                    "load" => (Request::Load, "loading"),
                    "unload" => (Request::Unload, "unloading"),
                    _ => return HELP.to_string(),
                };
                if !known(name) {
                    return "there is no plugin of this name; see th plugins\n".to_string();
                }
                (request(name.to_string()), format!("{doing} {name}"))
            }
            _ => return HELP.to_string(),
        };
        match self.addon.request(request) {
            Ok(()) => format!("{said}\n"),
            Err(e) => format!("{e}\n"),
        }
    }

    fn list<G: 'static>(&self, host: &PluginHost<G>) -> String {
        let mut out = String::from("name version author state time\n");
        let dash = |s: &str| {
            if s.is_empty() {
                "-".to_string()
            } else {
                s.to_string()
            }
        };
        for l in &self.loaded {
            let info = l.rt.declared();
            let state = if l.rt.failed().is_some() {
                "failed"
            } else if host.is_paused(l.id) == Some(true) {
                "paused"
            } else {
                "running"
            };
            let title = match info.title.as_str() {
                "" => String::new(),
                t => format!(" ({t})"),
            };
            let _ = writeln!(
                out,
                "{}{title} {} {} {state} {:.1} ms",
                l.name,
                dash(&info.version),
                dash(&info.author),
                host.used_ns(l.id).unwrap_or(0) as f64 / 1e6
            );
        }
        for (name, _) in self.folders() {
            if self.find(&name).is_none() {
                let why = self.failed.get(&name).map_or("off", String::as_str);
                let _ = writeln!(out, "{name} - - not loaded: {why}");
            }
        }
        out
    }
}

/// Works the settings of a plugin out again and tells it what changed.
fn changed(rt: &Runtime, eng: &mut dyn EngineApi) {
    for (key, new, old) in rt.refresh_config() {
        rt.event(eng, life::CHANGED, &[&Val::Str(key), &new, &old]);
    }
}

/// Makes the folders of `addons/th` and the default files that are not there.
fn make_folders(root: &Path) -> std::io::Result<()> {
    for dir in [
        "scripting",
        "configs/plugins",
        "configs/maps",
        "data",
        "logs",
    ] {
        std::fs::create_dir_all(root.join(dir))?;
    }
    for (file, text) in [
        ("th.toml", TH_TOML),
        ("plugins.toml", PLUGINS_TOML),
        ("cvars.toml", CVARS_TOML),
        ("admins.toml", ADMINS_TOML),
        ("commands.toml", COMMANDS_TOML),
        ("databases.toml", DATABASES_TOML),
        // Read by the engine, not by the script plugins.
        (
            "voice.toml",
            include_str!("../../../plugins/th/configs/voice.toml"),
        ),
        (
            "steam.toml",
            include_str!("../../../plugins/th/configs/steam.toml"),
        ),
        (
            "identity.toml",
            include_str!("../../../plugins/th/configs/identity.toml"),
        ),
        (
            "filecheck.toml",
            include_str!("../../../plugins/th/configs/filecheck.toml"),
        ),
        (
            "resources.toml",
            include_str!("../../../plugins/th/configs/resources.toml"),
        ),
        // The pages of `hl.web`.
        (
            "web.toml",
            include_str!("../../../plugins/th/configs/web.toml"),
        ),
    ] {
        let path = root.join("configs").join(file);
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)
        {
            Ok(mut f) => std::io::Write::write_all(&mut f, &text.raw())?,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

impl Drop for Addons {
    fn drop(&mut self) {
        self.addon.finish();
    }
}

/// The longest the server waits at its stop for queued writes.
const STOP_LIMIT: std::time::Duration = std::time::Duration::from_secs(10);

const DATABASES_TOML: &str = "\
# The databases scripts open with hl.database(name). Keep this file to yourself.
#
# [stats]
# type = \"sqlite\"
# file = \"stats.db\"            # in addons/th/data
#
# [bans]
# type = \"mysql\"
# host = \"127.0.0.1\"
# port = 3306
# user = \"th\"
# password = \"\"
# database = \"th\"
# connect_timeout = 5            # seconds
# query_timeout = 10
";

const HELP: &str = "\
th help [page]             the commands
th admins                  who has rights
th who                     the players and their rights
th cvars <name>            the settings of a plugin
th plugins                 the plugins and their state
th reload <name|all>       loads a plugin again
th reload configs          reads the config files again
th pause|unpause <name>    stops or continues a plugin
th load|unload <name>      adds or removes a plugin
";

impl<G: 'static> Manager<G> for Addons {
    fn before_map(&mut self, host: &mut PluginHost<G>, map: &str, mut ctx: Ctx<'_, G>) {
        self.addon.shared().map = map.to_string();
        self.addon.refresh();
        if !std::mem::replace(&mut self.hooked, true) {
            access::install(&self.addon, ctx.hooks);
        }
        self.sync(host, &mut ctx, map);
    }

    fn frame(&mut self, host: &mut PluginHost<G>, mut ctx: Ctx<'_, G>) {
        if let Some(left) = self.wait {
            self.wait = left.checked_sub(1);
            if self.wait.is_none() {
                self.apply_cvars(ctx.eng);
                self.each_awake(host, |rt| rt.event(ctx.eng, life::CONFIGS, &[]));
                self.each_awake(host, |rt| rt.started(ctx.eng));
            }
        }
        self.deliver(host, ctx.eng);
        let answers = ctx.eng.take_cvar_answers();
        self.each_awake(host, |rt| rt.answers(ctx.eng, &answers));
        // Only those that wait now: what they ask for runs in the next frame.
        let requests = std::mem::take(&mut self.addon.shared().requests);
        for request in requests {
            self.handle(host, &mut ctx, request);
        }
    }

    fn map_start(&mut self, _host: &mut PluginHost<G>, eng: &mut dyn EngineApi) {
        self.addon.shared().map = eng.map_name().to_string();
        for l in &self.loaded {
            l.rt.name_server_commands(eng);
        }
        self.running = true;
        self.wait = Some(CONFIG_FRAMES);
    }

    fn map_end(&mut self, host: &mut PluginHost<G>, eng: &mut dyn EngineApi) {
        if !std::mem::take(&mut self.running) {
            return;
        }
        self.wait = None;
        self.each_awake(host, |rt| rt.event(eng, life::MAP_END, &[]));
        // Those of a paused plugin too.
        self.addon.hub.web.close_all();
    }

    fn shutdown(&mut self, _host: &mut PluginHost<G>, eng: &mut dyn EngineApi) {
        for l in &self.loaded {
            l.rt.event(eng, life::END, &[]);
        }
        let stats = crate::players::lock(&self.addon.players()).stats.clone();
        crate::stats_hooks::save(&stats, eng, true);
        self.addon.finish();
    }

    fn command(
        &mut self,
        host: &mut PluginHost<G>,
        args: &[String],
        _hooks: &mut GameHooks<G>,
    ) -> String {
        self.verbs(host, args)
    }
}
