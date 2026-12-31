//! The scripted session: what the probe sends and when.

use serde::Deserialize;

/// Values the probe puts in its userinfo string.
#[derive(Debug, Clone, Deserialize, PartialEq)]
pub struct UserInfo {
    pub name: String,
    pub cl_updaterate: u32,
    /// Usercmds per second. Also sets the idle usercmd's msec.
    #[serde(default = "default_cmdrate")]
    pub cl_cmdrate: u32,
    pub cl_lc: u8,
    pub cl_lw: u8,
    /// Bytes per second that the server may send.
    #[serde(default = "default_rate")]
    pub rate: u32,
}

impl UserInfo {
    /// The info string of the connect packet.
    pub fn info(&self) -> String {
        format!(
            "\\name\\{}\\cl_updaterate\\{}\\cl_lc\\{}\\cl_lw\\{}\\rate\\{}\\cl_cmdrate\\{}\\model\\gordon\\topcolor\\0\\bottomcolor\\0",
            self.name, self.cl_updaterate, self.cl_lc, self.cl_lw, self.rate, self.cl_cmdrate
        )
    }
}

fn default_cmdrate() -> u32 {
    60
}

pub fn default_rate() -> u32 {
    25000
}

/// One block of usercmds that holds a constant input.
#[derive(Debug, Clone, Deserialize, PartialEq)]
pub struct Move {
    /// Number of usercmds in this block.
    pub cmds: u32,
    /// Milliseconds per usercmd (the engine's `msec`).
    pub msec: u8,
    pub forward: f32,
    pub side: f32,
    /// View yaw in degrees.
    pub yaw: f32,
    /// View pitch in degrees, positive looks down (`viewangles[0]`); zero unless a
    /// script aims.
    #[serde(default)]
    pub pitch: f32,
    /// Vertical move (`upmove`); zero unless a script needs it.
    #[serde(default)]
    pub up: f32,
    /// `usercmd_t.buttons`: IN_ATTACK is 1, IN_JUMP is 2, IN_DUCK is 4, IN_FORWARD 8,
    /// IN_BACK 16, IN_ATTACK2 is 2048.
    #[serde(default)]
    pub buttons: u16,
    /// `usercmd_t.impulse`: 201 sprays the logo.
    #[serde(default)]
    pub impulse: u8,
}

/// A chat line sent with `say` once the client has spawned.
#[derive(Debug, Clone, Deserialize, PartialEq)]
pub struct Say {
    /// Index into the usercmd sequence, counted from the first move.
    pub after_cmd: u32,
    pub text: String,
}

/// An axis-aligned box the walk must end inside.
#[derive(Debug, Clone, Deserialize, PartialEq)]
pub struct Area {
    pub min: [f32; 3],
    pub max: [f32; 3],
}

/// An rcon command the probe sends once, after the scripted usercmd `after_cmd`
/// is sent. The probe gets a challenge first, as rcon_compare.py does.
#[derive(Debug, Clone, Deserialize, PartialEq)]
pub struct Rcon {
    pub after_cmd: u32,
    pub password: String,
    pub command: String,
}

/// A whole scripted session, read from a RON file.
#[derive(Debug, Clone, Deserialize, PartialEq)]
pub struct Script {
    pub userinfo: UserInfo,
    /// Send each scripted usercmd only after the server acknowledged the one
    /// before it. Every clientdata sample is then the state after exactly one
    /// command, so two servers can be compared command by command.
    #[serde(default)]
    pub lockstep: bool,
    pub jointeam: Option<u8>,
    pub joinclass: Option<u8>,
    pub moves: Vec<Move>,
    #[serde(default)]
    pub say: Vec<Say>,
    /// Expected end point of the walk, for the live check.
    pub end_area: Option<Area>,
    /// An rcon command to send mid-walk. The run then waits for the server's
    /// "reconnect" and a second sign-on before it finishes.
    #[serde(default)]
    pub rcon: Option<Rcon>,
    /// Wall-clock seconds the walk may run before the probe stops it (60 when unset).
    #[serde(default)]
    pub deadline_secs: Option<u64>,
    /// The logo that the player brings. Without one the probe sends no list of its files.
    #[serde(default)]
    pub logo: Option<Logo>,
    /// `--weather`: the line loses packets. The client then repeats its last usercmds, stays a
    /// while after the walk, and notes the state at the end.
    #[serde(skip)]
    pub weather: bool,
}

/// A logo that the probe draws itself.
#[derive(Debug, Clone, Copy, Default, Deserialize, PartialEq)]
pub struct Logo {
    /// The first colour: another number is another file.
    pub colour: u8,
    /// Upload it once more with `joinclass`, when the server has not asked for it.
    #[serde(default)]
    pub again: bool,
}

impl Logo {
    /// A WAD3 file with one picture of 64x64 and its three smaller copies.
    pub fn file(self) -> Vec<u8> {
        const SIDE: u32 = 64;
        let pixels = SIDE * SIDE;
        let mut lump = b"LOGO".to_vec();
        lump.resize(16, 0);
        for n in [
            SIDE,
            SIDE,
            40,
            40 + pixels,
            40 + pixels * 5 / 4,
            40 + pixels * 21 / 16,
        ] {
            lump.extend(n.to_le_bytes());
        }
        let pictures = pixels * 85 / 64;
        lump.extend((0..pictures).map(|i| (i / 8) as u8 ^ self.colour));
        lump.extend(256u16.to_le_bytes());
        lump.extend((0..768 + 2).map(|i| i as u8));
        let size = (lump.len() as u32).to_le_bytes();
        let table = (12 + lump.len() as u32).to_le_bytes();
        let mut file = [&b"WAD3\x01\0\0\0"[..], &table, &lump].concat();
        file.extend([&12u32.to_le_bytes()[..], &size, &size, b"\x43\0\0\0LOGO"].concat());
        file.resize(file.len() + 12, 0);
        file
    }
}

impl Script {
    pub fn parse(text: &str) -> Result<Self, String> {
        ron::from_str(text).map_err(|e| format!("script: {e}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_move_takes_pitch_and_attack_and_defaults_both_to_zero() {
        let s = Script::parse(
            r#"(
                userinfo: (name: "a", cl_updaterate: 60, cl_lc: 0, cl_lw: 1),
                jointeam: Some(1),
                joinclass: Some(1),
                moves: [
                    (cmds: 1, msec: 10, forward: 0.0, side: 0.0, yaw: -90.0, pitch: 24.1, buttons: 1),
                    (cmds: 25, msec: 10, forward: 0.0, side: 0.0, yaw: -90.0),
                ],
            )"#,
        )
        .unwrap();
        assert_eq!(s.moves[0].pitch, 24.1);
        assert_eq!(s.moves[0].buttons, 1);
        assert_eq!(s.moves[1].pitch, 0.0);
        assert_eq!(s.moves[1].buttons, 0);
    }
}
