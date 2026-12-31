//! The plugin trait and the identity the host gives each loaded plugin.

use gs_hooks::surface::EngineApi;

use crate::registrar::Registrar;

/// The host's number for a loaded plugin. Numbers are not reused while the host
/// lives, so a stale id never names a different plugin.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PluginId(pub(crate) u16);

impl PluginId {
    pub fn get(self) -> u16 {
        self.0
    }
}

/// What `meta list` shows for a plugin.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PluginInfo {
    pub name: &'static str,
    pub version: &'static str,
    pub author: &'static str,
}

/// A native plugin. `G` is the game the host runs; a plugin that does not read
/// game state can be generic over it.
pub trait Plugin<G: 'static>: Send + 'static {
    fn info(&self) -> PluginInfo;
    /// Registers every hook, command and cvar the plugin needs. An error unloads
    /// whatever `load` registered and refuses the plugin.
    fn load(&mut self, reg: &mut Registrar<'_, G>) -> Result<(), String>;
    /// The map is active (after ServerActivate).
    fn map_start(&mut self, _eng: &mut dyn EngineApi) {}
    /// The map ends.
    fn map_end(&mut self, _eng: &mut dyn EngineApi) {}
    /// The host is unloading the plugin. Its handlers are already removed.
    fn unload(&mut self) {}
}
