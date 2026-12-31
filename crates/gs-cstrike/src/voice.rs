//! Who hears whom (CVoiceGameMgr): the players that each client has muted, the rules of
//! `sv_alltalk`, and the masks that the client and the engine get every 0.3 s.

use gs_proto::text::Text as _;
use std::collections::BTreeMap;

use gs_hooks::surface::{AlertType, CvarRef, EngineApi, MsgDest};
use gs_hooks::CombatHooks;

use crate::entvars::atoi;
use crate::player::{Ids, Msg, Player, OBS_NONE};
use crate::{cmd_arg, Left};

/// `VOICE_MAX_PLAYERS`: the bits of one mask.
const MAX_PLAYERS: u16 = 32;
/// SPECTATOR and UNASSIGNED as `m_iTeam` has them.
const SPECTATOR: u8 = 3;
const UNASSIGNED: u8 = 0;

/// CVoiceGameMgr with its globals. Bit N of a mask, and row N of an array, is the client in
/// slot N (entity N + 1).
#[derive(Clone, Debug, Default)]
pub(crate) struct Voice {
    /// `g_PlayerModEnable`: the clients that use voice (`voice_modenable`). The bit stays when
    /// the client leaves, so the next one in the slot starts with it.
    mod_enable: u32,
    /// `g_bWantModEnable`: the clients that get ReqState until they send `VModEnable`.
    want_mod_enable: u32,
    /// `g_BanMasks`: whom each client has muted. They stay for the next one in the slot too.
    bans: [u32; MAX_PLAYERS as usize],
    /// `g_SentGameRulesMasks` and `g_SentBanMasks`: what the client has been told.
    sent: [(u32, u32); MAX_PLAYERS as usize],
    /// `m_UpdateInterval`: the seconds since the last update.
    since_update: f64,
}

/// The bit of the entity `ent` in a mask. 0 for an entity that is no client.
fn bit(ent: u16) -> u32 {
    let slot = u32::from(ent).wrapping_sub(1);
    1u32.checked_shl(slot).unwrap_or(0)
}

/// What `CanPlayerHearPlayer` asks of the senders, as one mask for each question.
#[derive(Default)]
struct Senders {
    exist: u32,
    alive: u32,
    /// By `m_iTeam`.
    teams: [u32; 4],
}

impl Senders {
    /// Whom the player `listener` of the team `team` hears by the rules.
    ///
    /// The mask of SetCanHearPlayer is not here: only a plugin clears a bit of it.
    fn heard_by(&self, listener: u16, team: u8, observes: bool, all_talk: i32) -> u32 {
        let team_mates = self.teams[usize::from(team)];
        // The dead hear everyone, the living only the living.
        let dead = self.alive & bit(listener) == 0;
        let by_life = if dead { self.exist } else { self.alive };
        match all_talk {
            1 => self.exist,
            2 => team_mates,
            3 if team == SPECTATOR || team == UNASSIGNED => self.exist,
            3 => team_mates,
            4 => by_life,
            5 if dead => self.exist,
            5 => team_mates & self.alive,
            _ if observes => team_mates,
            _ => team_mates & by_life,
        }
    }
}

impl Voice {
    /// The manager of the next map: its interval starts over, and the globals stay.
    pub(crate) fn for_next_map(&self) -> Voice {
        Voice {
            since_update: 0.0,
            ..self.clone()
        }
    }

    pub(crate) fn client_connected(&mut self, ent: u16) {
        self.want_mod_enable |= bit(ent);
        if let Some(sent) = self.sent.get_mut(usize::from(ent).wrapping_sub(1)) {
            *sent = (0, 0);
        }
    }

    /// Whether `receiver` has muted `sender`.
    pub(crate) fn has_blocked(&self, receiver: u16, sender: u16) -> bool {
        self.bans
            .get(usize::from(receiver).wrapping_sub(1))
            .is_some_and(|ban| ban & bit(sender) != 0)
    }

    /// `vban MASK` and `VModEnable 0|1`, which a client sends. True for a command of these. Only
    /// the first mask of `vban` counts, with 32 players at most.
    pub(crate) fn client_command(
        &mut self,
        eng: &mut dyn EngineApi,
        ent: u16,
        name: &str,
        line: &str,
    ) -> bool {
        let slot = i32::from(ent) - 1;
        let is_client = (1..=eng.max_clients().min(MAX_PLAYERS)).contains(&ent);
        let Some(ban) = self.bans.get_mut(slot as usize).filter(|_| is_client) else {
            debug(eng, || format!("cmd {name} from invalid client ({slot})\n"));
            return true;
        };
        let Some(arg) = cmd_arg(line, 1) else {
            return false;
        };
        if name.eq_ignore_ascii_case("vban") {
            *ban = scan_hex(&arg);
            debug(eng, || format!("vban (0x{ban:x}) from {slot}\n"));
            for i in (2..).take_while(|&i| cmd_arg(line, i).is_some()) {
                debug(eng, || format!("invalid index ({i})\n"));
            }
            return true;
        }
        if name.eq_ignore_ascii_case("VModEnable") {
            let on = atoi(&arg) != 0;
            debug(eng, || format!("VModEnable ({})\n", i32::from(on)));
            self.want_mod_enable &= !bit(ent);
            self.mod_enable &= !bit(ent);
            if on {
                self.mod_enable |= bit(ent);
            }
            return true;
        }
        false
    }

    /// Runs every frame. `left` has the players whose clients left: the original keeps them, as
    /// senders and as receivers, until the next client of the slot is in the game.
    pub(crate) fn update(
        &mut self,
        eng: &mut dyn EngineApi,
        ids: &Ids,
        players: &BTreeMap<u16, Player>,
        left: &BTreeMap<u16, Left>,
        hooks: &CombatHooks,
    ) {
        // The x87 compares the sum before it is stored as a double. The sum of these few floats
        // is exact in a double, so nothing is lost here either.
        self.since_update += f64::from(eng.frametime());
        if self.since_update >= f64::from(0.3f32) {
            self.update_masks(eng, ids, players, left, hooks);
        }
    }

    /// Tells each client and the engine whom the client hears.
    fn update_masks(
        &mut self,
        eng: &mut dyn EngineApi,
        ids: &Ids,
        players: &BTreeMap<u16, Player>,
        left: &BTreeMap<u16, Left>,
        hooks: &CombatHooks,
    ) {
        self.since_update = 0.0;
        let max = eng.max_clients().min(MAX_PLAYERS);
        // Each player's team and whether he observes.
        let mut listeners = [None; MAX_PLAYERS as usize];
        let mut senders = Senders::default();
        let there = players.iter().map(|(&ent, p)| (ent, p.team_index()));
        for (ent, team) in there.chain(left.iter().map(|(&ent, l)| (ent, l.team_index))) {
            if !(1..=max).contains(&ent) {
                continue;
            }
            let (alive, observes) = eng.ent(ent).map_or((false, false), |v| {
                (v.deadflag == 0 && v.health > 0.0, v.iuser1 != OBS_NONE)
            });
            listeners[usize::from(ent) - 1] = Some((team, observes));
            senders.exist |= bit(ent);
            senders.teams[usize::from(team)] |= bit(ent);
            if alive {
                senders.alive |= bit(ent);
            }
        }
        let all_talk = eng.cvar_get_float(CvarRef::Name("sv_alltalk")) as i32;
        for (ent, (listener, sent)) in (1..=max).zip(listeners.iter().zip(&mut self.sent)) {
            let &Some((team, observes)) = listener else {
                continue;
            };
            if self.want_mod_enable & bit(ent) != 0 {
                eng.message(MsgDest::One(ent), ids.get(Msg::ReqState), &[]);
            }
            let rules = if self.mod_enable & bit(ent) != 0 {
                let mask = senders.heard_by(ent, team, observes, all_talk);
                can_hear(eng, hooks, ent, max, senders.exist, mask)
            } else {
                0
            };
            let ban = self.bans[usize::from(ent) - 1];
            if *sent != (rules, ban) {
                *sent = (rules, ban);
                let mut body = [0; 8];
                body[..4].copy_from_slice(&rules.to_le_bytes());
                body[4..].copy_from_slice(&ban.to_le_bytes());
                eng.message(MsgDest::One(ent), ids.get(Msg::VoiceMask), &body);
            }
            for sender in 1..=max {
                eng.set_client_listening(ent, sender, rules & !ban & bit(sender) != 0);
            }
        }
    }
}

/// A line for the console while `voice_serverdebug` is on.
///
/// CanPlayerHearPlayer under its chain, for each sender there is. `mask` holds the answers of
/// the rules.
fn can_hear(
    eng: &mut dyn EngineApi,
    hooks: &CombatHooks,
    listener: u16,
    max: u16,
    exist: u32,
    mask: u32,
) -> u32 {
    if hooks.can_player_hear_player.is_empty() {
        return mask;
    }
    let mut heard = 0;
    for sender in (1..=max).filter(|&sender| exist & bit(sender) != 0) {
        let hears = hooks.can_player_hear_player.dispatch(
            &mut (),
            eng,
            listener,
            sender,
            |_, _, _, sender| mask & bit(sender) != 0,
        );
        if hears {
            heard |= bit(sender);
        }
    }
    heard
}

fn debug(eng: &mut dyn EngineApi, text: impl FnOnce() -> String) {
    if eng.cvar_get_float(CvarRef::Name("voice_serverdebug")) == 0.0 {
        return;
    }
    let text = format!("CVoiceGameMgr::ClientCommand: {}", text());
    eng.alert_message(AlertType::Console, &text.raw());
}

/// `sscanf("%x")` into a uint32 that is 0: a sign and `0x` may come first, and a number that does
/// not fit gives all bits.
fn scan_hex(text: &str) -> u32 {
    let text = text.trim_start_matches([' ', '\t', '\n', '\x0b', '\x0c', '\r']);
    let (negative, text) = match text.raw().first() {
        Some(b'-') => (true, &text[1..]),
        Some(b'+') => (false, &text[1..]),
        _ => (false, text),
    };
    let digits = (text.strip_prefix("0x").or_else(|| text.strip_prefix("0X"))).unwrap_or(text);
    let mut value = 0u32;
    for digit in digits.chars().map_while(|c| c.to_digit(16)) {
        if value >> 28 != 0 {
            return u32::MAX;
        }
        value = value << 4 | digit;
    }
    if negative {
        value.wrapping_neg()
    } else {
        value
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::double::Double;
    use crate::Game;
    use gs_hooks::surface::GameDll;

    const T: &str = "1";
    const CT: &str = "2";

    /// A running game whose clients in the slots 1.. have the given teams ("" has none), all of
    /// them connected with voice on.
    fn game(teams: &[&str]) -> (Game, Double) {
        let mut eng = Double::new(16);
        let mut game = Game::default();
        for (ent, class) in [(12, "info_player_start"), (13, "info_player_deathmatch")] {
            eng.ent_mut(ent).unwrap().classname = class.to_string();
            game.key_value(&mut eng, ent, "classname", class);
            game.key_value(&mut eng, ent, "origin", "64 64 64");
            game.spawn(&mut eng, ent);
        }
        game.game_init(&mut eng);
        game.server_activate(&mut eng, 8);
        eng.cvar_set_float(CvarRef::Name("mp_limitteams"), 0.0);
        eng.cvar_set_float(CvarRef::Name("mp_autoteambalance"), 0.0);
        for (ent, team) in (1..).zip(teams) {
            enter(&mut game, &mut eng, ent);
            if !team.is_empty() {
                game.player_pre_think(&mut eng, ent);
                game.player_pre_think(&mut eng, ent);
                assert!(game.client_command(&mut eng, ent, &format!("jointeam {team}")));
                assert!(game.client_command(&mut eng, ent, "joinclass 1"));
                // Joins by hand, so that the test says who lives.
                set_alive(&mut eng, ent, true);
            }
            assert!(game.client_command(&mut eng, ent, "VModEnable 1"));
        }
        eng.sent.clear();
        (game, eng)
    }

    fn enter(game: &mut Game, eng: &mut Double, ent: u16) {
        assert!(game.client_connect(eng, ent, "a"));
        game.client_put_in_server(eng, ent);
    }

    fn set_alive(eng: &mut Double, ent: u16, alive: bool) {
        let v = eng.ent_mut(ent).unwrap();
        (v.deadflag, v.health, v.iuser1) = if alive { (0, 100.0, 0) } else { (2, 0.0, 0) };
    }

    /// One frame of `seconds`, after which the ReqState and VoiceMask messages are returned as
    /// (client, rules mask, ban mask), with None for ReqState.
    fn frame(game: &mut Game, eng: &mut Double, seconds: f32) -> Vec<(u16, Option<(u32, u32)>)> {
        eng.sent.clear();
        eng.frametime = seconds;
        game.start_frame(eng);
        let (mask, request) = (
            eng.reg_user_msg("VoiceMask", 8),
            eng.reg_user_msg("ReqState", 0),
        );
        let mut out = Vec::new();
        for (dest, kind, body) in &eng.sent {
            let &MsgDest::One(to) = dest else { continue };
            if *kind == request {
                assert!(body.is_empty());
                out.push((to, None));
            } else if *kind == mask {
                let long = |at: usize| u32::from_le_bytes(body[at..at + 4].try_into().unwrap());
                assert_eq!(body.len(), 8);
                out.push((to, Some((long(0), long(4)))));
            }
        }
        out
    }

    /// Whom the client `ent` hears by the engine's masks.
    fn hears(eng: &Double, ent: u16) -> Vec<u16> {
        (1..=8)
            .filter(|&sender| eng.listening.get(&(ent, sender)) == Some(&true))
            .collect()
    }

    /// Who hears whom at each value of sv_alltalk. 1 and 2 are living and dead terrorists, 3 and
    /// 4 the same for the CTs, 5 has no team.
    #[test]
    fn sv_alltalk_and_life_decide_who_is_heard() {
        let all = vec![1, 2, 3, 4, 5];
        let cases: [(f32, [Vec<u16>; 5]); 7] = [
            (0.0, [vec![1], vec![1, 2], vec![3], vec![3, 4], vec![5]]),
            (1.0, std::array::from_fn(|_| all.clone())),
            (1.9, std::array::from_fn(|_| all.clone())),
            (
                2.0,
                [vec![1, 2], vec![1, 2], vec![3, 4], vec![3, 4], vec![5]],
            ),
            (
                3.0,
                [vec![1, 2], vec![1, 2], vec![3, 4], vec![3, 4], all.clone()],
            ),
            (
                4.0,
                [
                    vec![1, 3],
                    all.clone(),
                    vec![1, 3],
                    all.clone(),
                    all.clone(),
                ],
            ),
            (
                5.0,
                [vec![1], all.clone(), vec![3], all.clone(), all.clone()],
            ),
        ];
        for (all_talk, want) in cases {
            let (mut game, mut eng) = game(&[T, T, CT, CT, ""]);
            set_alive(&mut eng, 2, false);
            set_alive(&mut eng, 4, false);
            set_alive(&mut eng, 5, false);
            eng.cvar_set_float(CvarRef::Name("sv_alltalk"), all_talk);
            frame(&mut game, &mut eng, 1.0);
            let got: [Vec<u16>; 5] = std::array::from_fn(|i| hears(&eng, i as u16 + 1));
            assert_eq!(got, want, "sv_alltalk {all_talk}");
        }
    }

    /// With everyone alive, sv_alltalk 5 keeps the teams apart.
    #[test]
    fn sv_alltalk_5_keeps_living_teams_apart() {
        let (mut game, mut eng) = game(&[T, T, CT]);
        eng.cvar_set_float(CvarRef::Name("sv_alltalk"), 5.0);
        frame(&mut game, &mut eng, 1.0);
        assert_eq!((hears(&eng, 1), hears(&eng, 3)), (vec![1, 2], vec![3]));
    }

    /// A living player that observes hears the dead of his team too.
    #[test]
    fn an_observer_hears_his_whole_team() {
        let (mut game, mut eng) = game(&[T, T, CT]);
        set_alive(&mut eng, 2, false);
        eng.ent_mut(1).unwrap().iuser1 = 1;
        frame(&mut game, &mut eng, 1.0);
        assert_eq!(hears(&eng, 1), [1, 2]);
    }

    /// The masks go out once 0.3 s have passed, and then only when they changed.
    #[test]
    fn the_masks_are_updated_every_three_tenths_of_a_second() {
        let (mut game, mut eng) = game(&[T]);
        // 30 times 0.01f is below 0.3f.
        for _ in 0..30 {
            assert_eq!(frame(&mut game, &mut eng, 0.01), []);
        }
        assert_eq!(frame(&mut game, &mut eng, 0.01), [(1, Some((1, 0)))]);
        for _ in 0..40 {
            assert_eq!(frame(&mut game, &mut eng, 0.01), []);
        }
        assert!(game.client_command(&mut eng, 1, "VBAN 0x6 ff"));
        assert_eq!(frame(&mut game, &mut eng, 1.0), [(1, Some((1, 6)))]);
    }

    /// A client is asked for its voice state until it answers, and hears nobody before that.
    #[test]
    fn a_new_client_is_asked_until_it_says_that_it_uses_voice() {
        let (mut game, mut eng) = game(&[T]);
        enter(&mut game, &mut eng, 2);
        assert_eq!(
            frame(&mut game, &mut eng, 1.0),
            [(1, Some((1, 0))), (2, None)]
        );
        assert_eq!(frame(&mut game, &mut eng, 1.0), [(2, None)]);
        assert!(hears(&eng, 2).is_empty());
        // Without a value it says nothing.
        game.client_command(&mut eng, 2, "VModEnable");
        assert_eq!(frame(&mut game, &mut eng, 1.0), [(2, None)]);
        assert!(game.client_command(&mut eng, 2, "vmodenable 1"));
        assert_eq!(frame(&mut game, &mut eng, 1.0), [(2, Some((2, 0)))]);
        assert!(game.client_command(&mut eng, 2, "VModEnable 0"));
        assert_eq!(frame(&mut game, &mut eng, 1.0), [(2, Some((0, 0)))]);
    }

    /// `vban` mutes voice and chat.
    #[test]
    fn a_muted_player_is_neither_heard_nor_read() {
        let (mut game, mut eng) = game(&[T, T]);
        // The chat mute counts in a deathmatch map.
        game.state.map_start_deathmatch = true;
        assert!(game.client_command(&mut eng, 1, "vban 2"));
        frame(&mut game, &mut eng, 1.0);
        assert_eq!((hears(&eng, 1), hears(&eng, 2)), (vec![1], vec![1, 2]));
        eng.sent.clear();
        eng.now = 1.0;
        assert!(game.client_command(&mut eng, 2, "say hi"));
        assert!(game.client_command(&mut eng, 1, "say ho"));
        let say = eng.reg_user_msg("SayText", -1);
        let to: Vec<_> = (eng.sent.iter())
            .filter(|m| m.1 == say)
            .map(|m| m.0)
            .collect();
        assert_eq!(
            to,
            [MsgDest::One(2), MsgDest::One(2), MsgDest::One(1)],
            "1 does not read 2"
        );
    }

    /// Who left is still heard and still hears, until the next client is in the game. The next
    /// client has his mutes and is asked anew.
    #[test]
    fn the_next_client_of_a_slot_gets_what_the_last_one_left() {
        let (mut game, mut eng) = game(&[T, T]);
        assert!(game.client_command(&mut eng, 2, "vban 1"));
        assert_eq!(
            frame(&mut game, &mut eng, 1.0),
            [(1, Some((3, 0))), (2, Some((3, 1)))]
        );
        game.client_disconnect(&mut eng, 2);
        // He is dead now, so the living one no longer hears him.
        assert_eq!(frame(&mut game, &mut eng, 1.0), [(1, Some((1, 0)))]);
        eng.cvar_set_float(CvarRef::Name("sv_alltalk"), 1.0);
        assert_eq!(frame(&mut game, &mut eng, 1.0), [(1, Some((3, 0)))]);
        assert!(game.client_connect(&mut eng, 2, "b"));
        // This goes to the one who left: the engine drops it.
        assert_eq!(
            frame(&mut game, &mut eng, 1.0),
            [(2, None), (2, Some((3, 1)))]
        );
        game.client_put_in_server(&mut eng, 2);
        assert_eq!(frame(&mut game, &mut eng, 1.0), [(2, None)]);
        assert!(game.client_command(&mut eng, 2, "VModEnable 1"));
        assert!(game.client_command(&mut eng, 2, "vban 0"));
        assert_eq!(frame(&mut game, &mut eng, 1.0), [(2, Some((3, 0)))]);
    }

    /// A level change keeps the mutes, and the players are gone until they are in the new map.
    #[test]
    fn a_level_change_keeps_the_mutes() {
        let (mut old, mut eng) = game(&[T, T]);
        assert!(old.client_command(&mut eng, 1, "vban 2"));
        frame(&mut old, &mut eng, 1.0);
        let mut game = old.for_next_map(true);
        game.server_activate(&mut eng, 8);
        assert_eq!(frame(&mut game, &mut eng, 1.0), []);
        enter(&mut game, &mut eng, 1);
        assert_eq!(
            frame(&mut game, &mut eng, 1.0),
            [(1, None), (1, Some((1, 2)))]
        );
    }

    #[test]
    fn voice_serverdebug_prints_the_commands() {
        let (mut game, mut eng) = game(&[T]);
        eng.alerts.clear();
        assert!(game.client_command(&mut eng, 1, "vban 1"));
        assert_eq!(eng.alerts.len(), 0);
        eng.cvar_set_float(CvarRef::Name("voice_serverdebug"), 1.0);
        assert!(game.client_command(&mut eng, 1, "vban 0xF0 2 3"));
        assert!(game.client_command(&mut eng, 1, "VModEnable 7"));
        let lines: Vec<String> = (eng.alerts.iter()).map(|(_, text)| text.clone()).collect();
        let head = "CVoiceGameMgr::ClientCommand: ";
        assert_eq!(
            lines,
            [
                format!("{head}vban (0xf0) from 0\n"),
                format!("{head}invalid index (2)\n"),
                format!("{head}invalid index (3)\n"),
                format!("{head}VModEnable (1)\n"),
            ]
        );
    }

    /// What sscanf reads from a client's text.
    #[test]
    fn a_mask_is_read_as_sscanf_reads_hex() {
        for (text, want) in [
            ("", 0),
            ("zz", 0),
            ("0x", 0),
            (" 1f", 0x1F),
            ("0XFFFFFFFF", u32::MAX),
            ("100000000", u32::MAX),
            ("-1", u32::MAX),
            ("12g4", 0x12),
            ("\u{e9}1", 0),
        ] {
            assert_eq!(scan_hex(text), want, "{text:?}");
        }
    }

    /// What one call of `update_masks` costs with 32 players, and one frame without it.
    #[test]
    #[ignore = "perf: run in release"]
    fn bench_32_players() {
        let mut eng = Double::new(48);
        let mut game = Game::default();
        game.game_init(&mut eng);
        game.server_activate(&mut eng, 32);
        for ent in 1..=32 {
            enter(&mut game, &mut eng, ent);
            game.client_command(&mut eng, ent, "VModEnable 1");
            set_alive(&mut eng, ent, ent % 3 != 0);
        }
        for (name, seconds) in [("update", 1.0), ("frame between", 0.0)] {
            eng.frametime = seconds;
            let start = std::time::Instant::now();
            for _ in 0..100_000 {
                (game.state.voice).update(
                    &mut eng,
                    &game.ids,
                    &game.players,
                    &game.left,
                    &Default::default(),
                );
            }
            println!("{name}: {:?}", start.elapsed() / 100_000);
        }
    }
}
