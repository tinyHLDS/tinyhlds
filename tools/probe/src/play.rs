//! A play file: what one client sent in a real session, for `probe replay`.

use std::collections::BTreeMap;

use serde::Deserialize;

/// One usercmd by the field names of `usercmd_t` in delta.lst. A field that is left out is 0.
pub type Usercmd = BTreeMap<String, f64>;

/// A whole recorded session, read from a JSON file.
#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct PlayFile {
    /// The info string of the connect packet. With `*hltv` it is the userinfo of a proxy.
    pub userinfo: String,
    pub steps: Vec<Step>,
}

/// What the client sent at `t`, in milliseconds after it entered the game.
#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(untagged)]
pub enum Step {
    /// A console command. It travels with the next packet.
    Command { t: u64, cmd: String },
    /// One packet, with the usercmds that are new in it. Without any it carries no move.
    Packet {
        t: u64,
        moves: Vec<Usercmd>,
        /// How many of the commands sent before are sent again in front of the new ones.
        #[serde(default)]
        backup: usize,
        /// Sequence numbers that the server never saw before this packet: the frames a client
        /// held back (it numbers those too), and the packets that were lost.
        #[serde(default)]
        gap: u32,
    },
}

impl PlayFile {
    pub fn parse(text: &str) -> Result<Self, String> {
        serde_json::from_str(text).map_err(|e| format!("play file: {e}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_step_is_a_command_or_a_packet() {
        let file = PlayFile::parse(
            r#"{"userinfo": "\\name\\a", "steps": [
                {"t": 0, "cmd": "jointeam 1"},
                {"t": 16, "moves": [{"msec": 16, "viewangles[1]": 90}], "backup": 2}
            ]}"#,
        )
        .unwrap();
        assert!(matches!(&file.steps[0], Step::Command { t: 0, cmd } if cmd == "jointeam 1"));
        let Step::Packet {
            moves, backup, gap, ..
        } = &file.steps[1]
        else {
            panic!("{:?}", file.steps[1]);
        };
        assert_eq!((moves[0]["viewangles[1]"], *backup, *gap), (90.0, 2, 0));
        assert!(PlayFile::parse(r#"{"userinfo": "", "steps": [{"t": 0, "say": "x"}]}"#).is_err());
    }
}
