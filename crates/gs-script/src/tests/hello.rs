//! `/hello`: answers the player with a chat line that counts the player's uses.
//!
//! The count of each player is a `SideTable`, so an edict that is freed and reused
//! starts again at zero. The table is cleared at each map start.

use gs_hooks::surface::{EngineApi, MsgDest};
use gs_hooks::Status;
use gs_mod::{Plugin, PluginInfo, Registrar, Shared, SideTable};

/// SayText is registered with a variable size, as the engine's chat code does. A
/// different size would fail the lookup and return id 0.
const SAY_TEXT_SIZE: i8 = -1;

#[derive(Default)]
struct State {
    /// The SayText id, read at each map start, when the engine has registered it.
    say_text: u8,
    uses: SideTable<u32>,
}

/// The `/hello` plugin.
pub struct Hello {
    state: Shared<State>,
}

impl Hello {
    pub fn new() -> Self {
        Hello {
            state: Shared::new(State::default()),
        }
    }
}

impl Default for Hello {
    fn default() -> Self {
        Self::new()
    }
}

/// The bytes of [`say_body`] before the text.
pub const SAY_HEAD: usize = 18;

/// The body of a SayText line: the sender, the format "%s1" by its name, then the
/// text and a newline.
fn say_body(ent: u16, text: &str) -> Vec<u8> {
    let mut body = vec![ent as u8];
    body.extend_from_slice(b"#Spec_PlayerItem\0");
    body.extend_from_slice(text.as_bytes());
    body.extend_from_slice(b"\n\0");
    body
}

impl<G: 'static> Plugin<G> for Hello {
    fn info(&self) -> PluginInfo {
        PluginInfo {
            name: "example-hello",
            version: env!("CARGO_PKG_VERSION"),
            author: "tinyhlds",
        }
    }

    fn load(&mut self, reg: &mut Registrar<'_, G>) -> Result<(), String> {
        let state = self.state.clone();
        reg.client_command("hello", move |eng, ent, _args| {
            state.with(|s| {
                let uses = s.uses.get(eng, ent).copied().unwrap_or(0) + 1;
                s.uses.insert(eng, ent, uses);
                let text = format!("hello, that is your {uses} use of /hello this map");
                eng.message(MsgDest::One(ent), s.say_text, &say_body(0, &text));
            });
            Status::Supercede(true)
        });
        Ok(())
    }

    fn map_start(&mut self, eng: &mut dyn EngineApi) {
        self.state.with(|s| {
            s.say_text = eng.reg_user_msg("SayText", SAY_TEXT_SIZE);
            s.uses = SideTable::new();
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gs_engine::spawn::GameHooks;
    use gs_mod::testutil::MockEngine;
    use gs_mod::{HostConfig, PluginHost};

    fn say(hooks: &GameHooks<()>, eng: &mut MockEngine, ent: u16, cmd: &str) -> bool {
        hooks
            .client_command
            .dispatch(&mut (), eng, ent, cmd, |_g, _eng, _ent, _cmd| false)
    }

    fn texts(eng: &MockEngine) -> Vec<String> {
        eng.messages
            .iter()
            .map(|(_, _, body)| {
                String::from_utf8_lossy(&body[SAY_HEAD..body.len() - 2]).into_owned()
            })
            .collect()
    }

    #[test]
    fn hello_answers_each_player_with_their_own_count_and_resets_per_map() {
        let mut host = PluginHost::<()>::new(HostConfig::default(), gs_engine::log::stderr_sink());
        let mut hooks = GameHooks::<()>::default();
        // Players 3 and 4 are in the game; an edict without a serial is free.
        let mut eng = MockEngine {
            serials: vec![None, None, None, Some(1), Some(1)],
            ..MockEngine::default()
        };
        let id = host
            .load(Box::new(Hello::new()), &mut hooks, &mut eng, None)
            .expect("load");
        host.map_start(&mut eng);
        assert_eq!(eng.user_msgs, vec![("SayText".to_string(), 64)]);

        assert!(say(&hooks, &mut eng, 3, "say /hello"));
        assert!(say(&hooks, &mut eng, 3, "say /hello"));
        assert!(say(&hooks, &mut eng, 4, "hello"));
        assert!(!say(&hooks, &mut eng, 4, "say hello there"));

        let recipients: Vec<MsgDest> = eng.messages.iter().map(|(d, _, _)| *d).collect();
        assert_eq!(
            recipients,
            vec![MsgDest::One(3), MsgDest::One(3), MsgDest::One(4)]
        );
        assert!(eng.messages.iter().all(|(_, kind, _)| *kind == 64));
        assert_eq!(
            texts(&eng),
            vec![
                "hello, that is your 1 use of /hello this map",
                "hello, that is your 2 use of /hello this map",
                "hello, that is your 1 use of /hello this map",
            ]
        );

        // A new map: the counts start again.
        host.map_start(&mut eng);
        assert!(say(&hooks, &mut eng, 3, "say /hello"));
        assert!(texts(&eng).last().is_some_and(|t| t.contains("your 1 use")));

        assert!(host.unload(id, &mut hooks, None));
        assert!(hooks.client_command.is_empty());
    }
}
