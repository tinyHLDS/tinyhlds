//! The game side of entity packet building: SetupVisibility, AddToFullPack and the three
//! `delta.lst` encoders (the original game). Only SetupVisibility writes game state (it moves an
//! observer onto its target); the rest does not, so `Game` can build packets for several hosts at
//! once. The engine owns the wire: it calls these and writes what they decide.

use std::array::from_fn;
use std::collections::BTreeMap;

use gs_hooks::surface::{
    Alias, Encoder, EngineApi, EntVars, EntityState, FieldEdits, FullPackHost, GameView, PvsStatus,
};
use gs_pm::{FL_DUCKING, PLAYER_MINS};

use crate::consts::{CONTENTS_EMPTY, CONTENTS_LADDER, MOVETYPE_NONE};
use crate::player::{Player, FL_SPECTATOR};
use crate::Game;

/// `EF_NODRAW`.
const EF_NODRAW: i32 = 1 << 7;
/// The effect bits the original game adds for the game and for plugins. No client is sent them.
const EF_FORCEVISIBILITY: i32 = 1 << 11;
const EF_OWNER_VISIBILITY: i32 = 1 << 12;
const EF_OWNER_NO_VISIBILITY: i32 = 1 << 13;
const EF_NOSLERP: i32 = 1 << 14;
const EF_FOLLOWKEEPRENDER: i32 = 1 << 15;
const EF_CUSTOM_BITS: i32 = EF_FORCEVISIBILITY
    | EF_OWNER_VISIBILITY
    | EF_OWNER_NO_VISIBILITY
    | EF_NOSLERP
    | EF_FOLLOWKEEPRENDER;

/// `PLAYER_PREVENT_CLIMB`: the bit of iuser3 for a player who may not climb.
const PLAYER_PREVENT_CLIMB: i32 = 1 << 5;

/// `FL_*`.
const FL_SKIPLOCALHOST: u32 = 1 << 8;
const FL_PROXY: u32 = 1 << 20;
const FL_CUSTOMENTITY: u32 = 1 << 29;

/// `MOVETYPE_FOLLOW`, `EFLAG_SLERP` and `ENTITY_*`.
const MOVETYPE_FOLLOW: i32 = 12;
const EFLAG_SLERP: u8 = 1;
const ENTITY_NORMAL: i32 = 1 << 0;
const ENTITY_BEAM: i32 = 1 << 1;

/// `BEAM_POINTS`, `BEAM_ENTPOINT`, `BEAM_ENTS`.
const BEAM_POINTS: i32 = 0;
const BEAM_ENTPOINT: i32 = 1;
const BEAM_ENTS: i32 = 2;

fn reset_player_pvs(pvs: &mut PvsStatus, host: &FullPackHost<'_>) {
    pvs.entered.fill(0.0);
    pvs.headnode = host.headnode;
    pvs.num_leafs = host.leafnums.len();
    pvs.leafnums.clear();
    pvs.leafnums.extend_from_slice(host.leafnums);
}

fn check_player_pvs_leaf_changed(pvs: &PvsStatus, host: &FullPackHost<'_>) -> bool {
    pvs.headnode != host.headnode
        || pvs.num_leafs != host.leafnums.len()
        || pvs.leafnums.as_slice() != host.leafnums
}

fn mark_entity_in_pvs(pvs: &mut PvsStatus, e: u16, time: f32, inpvs: bool) {
    pvs.entered[usize::from(e)] = if inpvs { time } else { 0.0 };
}

fn check_entity_recently_in_pvs(pvs: &PvsStatus, e: u16, currenttime: f32) -> bool {
    let entered = pvs.entered[usize::from(e)];
    entered != 0.0 && f64::from(entered) + 1.0 >= f64::from(currenttime)
}

/// The PVS origin for `client`, looking through `view`: the view's origin plus its eye offset,
/// lowered by the duck difference when the view is ducking. An observer (PFLAG_OBSERVER) with a
/// target in iuser2 and m_hObserverTarget looks through the target instead, whatever its mode, and
/// is moved onto the target's origin. None for a proxy, which sees everything. The PAS origin is
/// the same point and is not computed here.
///
/// A camera that was removed still is the view, as in the original: None would send the client
/// every entity of the map.
pub(crate) fn setup_visibility(
    players: &BTreeMap<u16, Player>,
    eng: &mut dyn EngineApi,
    mut view: u16,
    client: u16,
) -> Option<[f32; 3]> {
    let client_v = eng.ent(client)?;
    if client_v.flags & FL_PROXY != 0 {
        return None;
    }
    let iuser2 = client_v.iuser2;
    if let Some(player) = players.get(&client).filter(|_| iuser2 != 0) {
        if let Some(target) = player.observer_target.filter(|_| player.observer_locked) {
            if let Some(origin) = eng.ent(target).map(|v| v.origin) {
                view = target;
                eng.set_origin(client, origin);
            }
        }
    }
    let view = eng.ent_or_stale(view).or_else(|| eng.ent(client))?;
    // VEC_HULL_MIN - VEC_DUCK_HULL_MIN, for a ducking view
    let lower = if view.flags & (FL_DUCKING as u32) != 0 {
        sub(PLAYER_MINS[0], PLAYER_MINS[1])
    } else {
        [0.0; 3]
    };
    Some([0, 1, 2].map(|i| {
        let eye = f64::from(view.origin[i]) + f64::from(view.view_ofs[i]);
        (eye + f64::from(lower[i])) as f32
    }))
}

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    from_fn(|i| a[i] - b[i])
}

const ORIGIN: [&str; 3] = ["origin[0]", "origin[1]", "origin[2]"];
const ANGLES: [&str; 3] = ["angles[0]", "angles[1]", "angles[2]"];

fn unset_origin(edits: &mut FieldEdits, table: fn(&'static str) -> Alias) {
    for name in ORIGIN {
        edits.unset(table(name));
    }
}

fn set_origin(edits: &mut FieldEdits, table: fn(&'static str) -> Alias) {
    for name in ORIGIN {
        edits.set(table(name));
    }
}

fn unset_angles(edits: &mut FieldEdits, table: fn(&'static str) -> Alias) {
    for name in ANGLES {
        edits.unset(table(name));
    }
}

/// `(t->number - 1) == ENGINE_CURRENT_PLAYER()`.
fn is_local_player(to: &EntityState, current_player: u16) -> bool {
    to.number - 1 == i32::from(current_player)
}

fn entity_encode(
    current_player: u16,
    from: &EntityState,
    to: &EntityState,
    edits: &mut FieldEdits,
) {
    // The local player's origin goes in clientdata_t with more resolution.
    if is_local_player(to, current_player) {
        unset_origin(edits, Alias::Entity);
    }
    if to.impacttime != 0.0 && to.starttime != 0.0 {
        unset_origin(edits, Alias::Entity);
        unset_angles(edits, Alias::Entity);
    }
    if to.movetype == MOVETYPE_FOLLOW && to.aiment != 0 {
        unset_origin(edits, Alias::Entity);
    } else if to.aiment != from.aiment {
        set_origin(edits, Alias::Entity);
    }
}

/// Quirk, kept on purpose: Player_Encode edits the `entity_field_alias` table, not
/// `player_field_alias`, which Player_FieldInit fills. Its origin edits are therefore
/// `Alias::Entity`.
fn player_encode(
    current_player: u16,
    from: &EntityState,
    to: &EntityState,
    edits: &mut FieldEdits,
) {
    if is_local_player(to, current_player) {
        unset_origin(edits, Alias::Entity);
    }
    if to.movetype == MOVETYPE_FOLLOW && to.aiment != 0 {
        unset_origin(edits, Alias::Entity);
    } else if to.aiment != from.aiment {
        set_origin(edits, Alias::Entity);
    }
}

fn custom_encode(from: &EntityState, to: &EntityState, edits: &mut FieldEdits) {
    let beam_type = to.rendermode & 0x0F;
    if beam_type != BEAM_POINTS {
        if beam_type != BEAM_ENTPOINT {
            unset_origin(edits, Alias::Custom);
        }
        unset_angles(edits, Alias::Custom);
    }
    if beam_type != BEAM_ENTS && beam_type != BEAM_ENTPOINT {
        edits.unset(Alias::Custom("skin"));
        edits.unset(Alias::Custom("sequence"));
    }
    // Compared after truncation to whole seconds, as upstream does.
    if from.animtime as i32 == to.animtime as i32 {
        edits.unset(Alias::Custom("animtime"));
    }
}

impl GameView for Game {
    fn reset_global_state(&mut self) {
        self.restore_global_state(std::iter::empty());
    }

    fn copy_plugin_data(&self, eng: &dyn EngineApi, out: &mut gs_hooks::gamedata::Snapshot) {
        crate::multiplay::data::copy(self, eng, out);
    }

    fn combat_hooks(&mut self) -> Option<&mut gs_hooks::CombatHooks> {
        Some(self.combat_hooks_mut())
    }

    #[allow(clippy::too_many_arguments)]
    fn add_to_full_pack(
        &self,
        state: &mut EntityState,
        e: u16,
        ent: &EntVars,
        host: &FullPackHost<'_>,
        player: bool,
        pvs: &mut PvsStatus,
        visible: &dyn Fn() -> bool,
    ) -> bool {
        // Upstream also tests `!STRING(ent->v.model)`, but STRING is the string
        // base plus an offset and is never null, so only the index decides.
        // Tested first because most edicts have no model; the order of these tests has no effect.
        if ent.modelindex == 0 {
            return false;
        }

        let is_host = e == host.index;
        if !is_host {
            if ent.only_to != 0 && ent.only_to >> host.index.min(63) & 1 == 0 {
                return false;
            }
            if ent.effects & EF_NODRAW != 0 {
                return false;
            }
            // The owner does not see it, or nobody but the owner does.
            let hidden = if ent.owner == Some(host.index) {
                EF_OWNER_NO_VISIBILITY
            } else {
                EF_OWNER_VISIBILITY
            };
            if ent.effects & hidden != 0 {
                return false;
            }
        }

        if (ent.flags & FL_SPECTATOR) == FL_SPECTATOR && !is_host {
            return false;
        }

        if check_player_pvs_leaf_changed(pvs, host) {
            reset_player_pvs(pvs, host);
        }

        // Only a host's PVS test calls `visible`, and only when the entity was
        // not seen within the last second.
        if ent.effects & EF_FORCEVISIBILITY == 0
            && !is_host
            && !check_entity_recently_in_pvs(pvs, e, host.time)
        {
            if !visible() {
                mark_entity_in_pvs(pvs, e, 0.0, false);
                return false;
            }
            mark_entity_in_pvs(pvs, e, host.time, true);
        }

        if (ent.flags & FL_SKIPLOCALHOST) == FL_SKIPLOCALHOST
            && (host.hostflags & 1) != 0
            && ent.owner == Some(host.index)
        {
            return false;
        }

        // UTIL_SetGroupTrace(host groupinfo, GROUP_OP_AND) sets g_groupop to
        // AND, so only the AND test applies here.
        if host.vars.groupinfo != 0
            && ent.groupinfo != 0
            && (ent.groupinfo & host.vars.groupinfo) == 0
        {
            return false;
        }

        self.full_pack_state(state, e, ent, host, player);
        true
    }

    /// The part of AddToFullPack after its tests: what is sent for the entity.
    fn full_pack_state(
        &self,
        state: &mut EntityState,
        e: u16,
        ent: &EntVars,
        host: &FullPackHost<'_>,
        player: bool,
    ) {
        *state = EntityState::default();
        state.number = i32::from(e);
        state.entity_type = if (ent.flags & FL_CUSTOMENTITY) != 0 {
            ENTITY_BEAM
        } else {
            ENTITY_NORMAL
        };

        // int(1000.0 * animtime) / 1000.0, in double as upstream computes it.
        state.animtime = (f64::from((1000.0 * f64::from(ent.animtime)) as i32) / 1000.0) as f32;

        state.origin = ent.origin;
        state.angles = ent.angles;
        state.mins = ent.mins;
        state.maxs = ent.maxs;
        state.startpos = ent.startpos;
        state.endpos = ent.endpos;

        state.impacttime = ent.impacttime;
        state.starttime = ent.starttime;
        state.modelindex = i32::from(ent.modelindex);
        state.frame = ent.frame;
        // A ladder is no ladder for a player who may not climb.
        state.effects = ent.effects & !EF_CUSTOM_BITS;
        let no_climb = host.vars.iuser3 & PLAYER_PREVENT_CLIMB != 0;
        state.skin = if ent.skin == CONTENTS_LADDER && no_climb {
            CONTENTS_EMPTY as i16
        } else {
            ent.skin as i16
        };

        // Studio interpolation for a non-player entity that is not moving.
        if !player
            && ent.effects & EF_NOSLERP == 0
            && ent.animtime != 0.0
            && ent.velocity == [0.0; 3]
        {
            state.eflags |= EFLAG_SLERP;
        }

        state.scale = ent.scale;
        state.solid = i16::from(ent.solid);
        state.colormap = ent.colormap;
        state.movetype = i32::from(ent.movetype);
        state.sequence = ent.sequence;
        state.framerate = ent.framerate;
        state.body = ent.body;
        state.controller = ent.controller;
        state.blending[..2].copy_from_slice(&ent.blending);

        state.rendermode = ent.rendermode;
        state.renderamt = ent.renderamt as i32;
        state.renderfx = ent.renderfx;
        // byte(float): x86 truncates to int, then keeps the low byte.
        state.rendercolor = ent.rendercolor.map(|c| c as i32 as u8);

        state.aiment = 0;
        if let Some(aiment) = ent.aiment {
            // It keeps its own render values, and no longer follows on the client.
            if ent.effects & EF_FOLLOWKEEPRENDER != 0 {
                state.movetype = i32::from(MOVETYPE_NONE);
            } else {
                state.aiment = i32::from(aiment);
            }
        }

        // A player owner is sent as its index, any other owner as 0.
        state.owner = 0;
        if let Some(owner) = ent.owner {
            let owner = i32::from(owner);
            if (1..=i32::from(host.max_clients)).contains(&owner) {
                state.owner = owner;
            }
        }

        if player {
            state.basevelocity = ent.basevelocity;
            // The engine resolves the model name; EntVars holds the index.
            state.weaponmodel = ent.weaponmodel;
            state.gaitsequence = ent.gaitsequence;
            state.spectator = (ent.flags & FL_SPECTATOR) != 0;
            state.friction = ent.friction;
            state.gravity = ent.gravity;
            state.usehull = i32::from((ent.flags & (FL_DUCKING as u32)) != 0);
            state.health = ent.health as i32;
        } else {
            state.playerclass = ent.playerclass;
        }

        state.iuser4 = ent.iuser4;
    }

    fn encode(
        &self,
        encoder: Encoder,
        current_player: u16,
        from: &EntityState,
        to: &EntityState,
        edits: &mut FieldEdits,
    ) {
        match encoder {
            Encoder::Entity => entity_encode(current_player, from, to, edits),
            Encoder::Player => player_encode(current_player, from, to, edits),
            Encoder::Custom => custom_encode(from, to, edits),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;
    use gs_hooks::surface::{EngineApi, FieldEdit, GameDll};

    use crate::double::Double;

    const FL_CLIENT_FLAG: u32 = 1 << 3;

    /// A visible model entity at the origin.
    fn model(origin: [f32; 3]) -> EntVars {
        EntVars {
            model: "models/x.mdl".to_string(),
            modelindex: 3,
            origin,
            ..EntVars::default()
        }
    }

    /// The host is edict 1 with two leaves, on a server with 8 client slots.
    fn host_vars() -> EntVars {
        EntVars {
            flags: FL_CLIENT_FLAG,
            ..EntVars::default()
        }
    }

    fn full_host<'a>(vars: &'a EntVars, leafnums: &'a [i16], time: f32) -> FullPackHost<'a> {
        FullPackHost {
            index: 1,
            vars,
            headnode: 0,
            leafnums,
            hostflags: 0,
            time,
            max_clients: 8,
        }
    }

    /// Runs AddToFullPack for entity `e` seen by host 1, with a `visible`
    /// that counts its calls and answers `answer`.
    fn pack(
        ent: &EntVars,
        e: u16,
        pvs: &mut PvsStatus,
        host: &FullPackHost<'_>,
        player: bool,
        answer: bool,
        calls: &Cell<u32>,
    ) -> (bool, EntityState) {
        let mut state = EntityState::default();
        let visible = || {
            calls.set(calls.get() + 1);
            answer
        };
        let sent =
            Game::default().add_to_full_pack(&mut state, e, ent, host, player, pvs, &visible);
        (sent, state)
    }

    #[test]
    fn nodraw_hides_an_entity_from_everyone_but_its_own_host() {
        let host_v = host_vars();
        let host = full_host(&host_v, &[], 10.0);
        let calls = Cell::new(0);
        let mut pvs = PvsStatus::new(16);
        let ent = EntVars {
            effects: EF_NODRAW,
            ..model([0.0; 3])
        };
        assert!(!pack(&ent, 5, &mut pvs, &host, false, true, &calls).0);
        assert_eq!(calls.get(), 0, "NODRAW is decided before visibility");
        assert!(
            pack(&ent, 1, &mut pvs, &host, false, true, &calls).0,
            "the host sees itself"
        );
    }

    /// What host 1 is sent of `ent` as entity 5 that is not a player, None for nothing.
    /// `answer` is the answer of the visibility test.
    fn sent_to_host(host_v: &EntVars, ent: &EntVars, answer: bool) -> Option<EntityState> {
        let host = full_host(host_v, &[], 10.0);
        let mut pvs = PvsStatus::new(16);
        let (sent, state) = pack(ent, 5, &mut pvs, &host, false, answer, &Cell::new(0));
        sent.then_some(state)
    }

    /// The effect bits 11 to 15 are for the server only.
    #[test]
    fn no_client_is_sent_the_custom_effect_bits() {
        let ent = EntVars {
            effects: 0xF800 | 8,
            owner: Some(1),
            ..model([0.0; 3])
        };
        assert!(sent_to_host(&host_vars(), &ent, true).is_none());
        let ent = EntVars {
            effects: (0xF800 | 8) & !(1 << 13),
            ..ent
        };
        let state = sent_to_host(&host_vars(), &ent, true).expect("its owner sees it");
        assert_eq!(state.effects, 8);
    }

    #[test]
    fn an_owner_bit_hides_an_entity_from_its_owner_or_from_all_others() {
        let seen = |effects: i32, owner: Option<u16>| {
            let ent = EntVars {
                effects,
                owner,
                ..model([0.0; 3])
            };
            sent_to_host(&host_vars(), &ent, true).is_some()
        };
        let (only_owner, not_owner) = (1 << 12, 1 << 13);
        assert!(seen(only_owner, Some(1)));
        assert!(!seen(only_owner, Some(2)));
        assert!(!seen(only_owner, None));
        assert!(!seen(not_owner, Some(1)));
        assert!(seen(not_owner, Some(2)));
        assert!(seen(not_owner, None));
    }

    #[test]
    fn an_entity_for_some_players_reaches_only_them() {
        let seen = |only_to: u64| {
            let ent = EntVars {
                only_to,
                ..model([0.0; 3])
            };
            sent_to_host(&host_vars(), &ent, true).is_some()
        };
        assert!(seen(0));
        assert!(seen(1 << 1 | 1 << 5));
        assert!(!seen(1 << 2));
        // Bit 0 alone: nobody.
        assert!(!seen(1));
    }

    #[test]
    fn a_forced_entity_is_sent_out_of_the_pvs() {
        let ent = EntVars {
            effects: 1 << 11,
            ..model([0.0; 3])
        };
        assert!(sent_to_host(&host_vars(), &ent, false).is_some());
    }

    #[test]
    fn a_ladder_is_empty_for_a_player_who_may_not_climb() {
        let ladder = EntVars {
            skin: -16,
            ..model([0.0; 3])
        };
        let skin = |iuser3: i32, ent: &EntVars| {
            let host_v = EntVars {
                iuser3,
                ..host_vars()
            };
            sent_to_host(&host_v, ent, true).expect("sent").skin
        };
        assert_eq!(skin(0, &ladder), -16);
        assert_eq!(skin(1 << 5, &ladder), -1);
        let water = EntVars {
            skin: -3,
            ..ladder.clone()
        };
        assert_eq!(skin(1 << 5, &water), -3);
    }

    #[test]
    fn a_no_slerp_entity_is_sent_without_the_interpolation_flag() {
        let eflags = |effects: i32| {
            let ent = EntVars {
                effects,
                animtime: 9.0,
                ..model([0.0; 3])
            };
            let state = sent_to_host(&host_vars(), &ent, true).expect("sent");
            state.eflags
        };
        assert_eq!(eflags(0), EFLAG_SLERP);
        assert_eq!(eflags(1 << 14), 0);
    }

    #[test]
    fn a_follower_that_keeps_its_render_values_is_sent_without_its_aiment() {
        let follow = |effects: i32| {
            let ent = EntVars {
                effects,
                movetype: MOVETYPE_FOLLOW as _,
                aiment: Some(2),
                ..model([0.0; 3])
            };
            let state = sent_to_host(&host_vars(), &ent, true).expect("sent");
            (state.movetype, state.aiment)
        };
        assert_eq!(follow(0), (MOVETYPE_FOLLOW, 2));
        assert_eq!(follow(1 << 15), (0, 0));
    }

    #[test]
    fn an_entity_with_no_model_is_hidden() {
        let host_v = host_vars();
        let host = full_host(&host_v, &[], 10.0);
        let calls = Cell::new(0);
        let mut pvs = PvsStatus::new(16);
        let no_index = EntVars {
            modelindex: 0,
            ..model([0.0; 3])
        };
        assert!(!pack(&no_index, 5, &mut pvs, &host, false, true, &calls).0);
        assert_eq!(calls.get(), 0);
    }

    #[test]
    fn an_entity_out_of_the_pvs_is_hidden_after_one_visibility_check() {
        let host_v = host_vars();
        let host = full_host(&host_v, &[], 10.0);
        let calls = Cell::new(0);
        let mut pvs = PvsStatus::new(16);
        let ent = model([1.0, 2.0, 3.0]);
        let (sent, _) = pack(&ent, 5, &mut pvs, &host, false, false, &calls);
        assert!(!sent);
        assert_eq!(calls.get(), 1);
    }

    #[test]
    fn an_entity_seen_within_a_second_stays_visible_without_the_check() {
        let host_v = host_vars();
        let calls = Cell::new(0);
        let mut pvs = PvsStatus::new(16);
        let ent = model([1.0, 2.0, 3.0]);

        let host_a = full_host(&host_v, &[], 10.0);
        assert!(pack(&ent, 5, &mut pvs, &host_a, false, true, &calls).0);
        assert_eq!(calls.get(), 1);

        // Half a second later the cache answers, and visible() is not asked.
        let host_b = full_host(&host_v, &[], 10.5);
        assert!(pack(&ent, 5, &mut pvs, &host_b, false, false, &calls).0);
        assert_eq!(calls.get(), 1);

        // After the window the check runs again, and it now says hidden.
        let host_c = full_host(&host_v, &[], 11.5);
        assert!(!pack(&ent, 5, &mut pvs, &host_c, false, false, &calls).0);
        assert_eq!(calls.get(), 2);
    }

    #[test]
    fn a_host_leaf_change_resets_the_pvs_cache() {
        let host_v = host_vars();
        let calls = Cell::new(0);
        let mut pvs = PvsStatus::new(16);
        let ent = model([1.0, 2.0, 3.0]);

        let leaves_a = [4_i16, 5];
        let host_a = full_host(&host_v, &leaves_a, 10.0);
        assert!(pack(&ent, 5, &mut pvs, &host_a, false, true, &calls).0);

        // The host moved to other leaves, so the cache is cleared: the entity
        // is checked again, and this time it is hidden.
        let leaves_b = [6_i16];
        let host_b = full_host(&host_v, &leaves_b, 10.5);
        assert!(!pack(&ent, 5, &mut pvs, &host_b, false, false, &calls).0);
        assert_eq!(calls.get(), 2);
    }

    #[test]
    fn the_player_branch_fills_hull_health_and_basevelocity() {
        let host_v = host_vars();
        let host = full_host(&host_v, &[], 10.0);
        let calls = Cell::new(0);
        let mut pvs = PvsStatus::new(16);
        let ent = EntVars {
            flags: FL_CLIENT_FLAG | (FL_DUCKING as u32),
            health: 75.9,
            basevelocity: [1.0, 2.0, 3.0],
            playerclass: 7,
            ..model([0.0; 3])
        };
        let (sent, state) = pack(&ent, 2, &mut pvs, &host, true, true, &calls);
        assert!(sent);
        assert_eq!(state.usehull, 1);
        assert_eq!(state.health, 75);
        assert_eq!(state.basevelocity, [1.0, 2.0, 3.0]);
        assert_eq!(state.playerclass, 0, "a player is not sent a playerclass");
    }

    #[test]
    fn a_non_player_entity_is_sent_its_playerclass() {
        let host_v = host_vars();
        let host = full_host(&host_v, &[], 10.0);
        let calls = Cell::new(0);
        let mut pvs = PvsStatus::new(16);
        let ent = EntVars {
            playerclass: 7,
            basevelocity: [1.0, 2.0, 3.0],
            ..model([0.0; 3])
        };
        let (sent, state) = pack(&ent, 2, &mut pvs, &host, false, true, &calls);
        assert!(sent);
        assert_eq!(state.playerclass, 7);
        assert_eq!(
            state.basevelocity, [0.0; 3],
            "only a player carries basevelocity"
        );
    }

    #[test]
    fn an_owner_outside_the_client_slots_is_sent_as_zero() {
        let host_v = host_vars();
        let host = full_host(&host_v, &[], 10.0);
        let calls = Cell::new(0);
        let mut pvs = PvsStatus::new(16);
        let owned = |owner| EntVars {
            owner,
            ..model([0.0; 3])
        };
        let (_, state) = pack(&owned(Some(9)), 5, &mut pvs, &host, false, true, &calls);
        assert_eq!(state.owner, 0, "9 is past max_clients 8");
        let (_, state) = pack(&owned(Some(0)), 5, &mut pvs, &host, false, true, &calls);
        assert_eq!(state.owner, 0, "the world is not a client");
        let (_, state) = pack(&owned(Some(2)), 5, &mut pvs, &host, false, true, &calls);
        assert_eq!(state.owner, 2);
    }

    #[test]
    fn entity_encode_unsets_origin_for_the_local_player() {
        let from = EntityState::default();
        let to = EntityState {
            number: 1,
            ..EntityState::default()
        };
        let mut edits = FieldEdits::new();
        Game::default().encode(Encoder::Entity, 0, &from, &to, &mut edits);
        let want: Vec<FieldEdit> = ORIGIN
            .iter()
            .map(|&n| FieldEdit::Unset(Alias::Entity(n)))
            .collect();
        assert_eq!(edits.as_slice(), want.as_slice());
    }

    #[test]
    fn entity_encode_unsets_origin_and_angles_when_impact_and_start_are_set() {
        let from = EntityState::default();
        let to = EntityState {
            number: 2,
            impacttime: 1.0,
            starttime: 0.5,
            ..EntityState::default()
        };
        let mut edits = FieldEdits::new();
        Game::default().encode(Encoder::Entity, 0, &from, &to, &mut edits);
        assert!(edits
            .as_slice()
            .contains(&FieldEdit::Unset(Alias::Entity("origin[2]"))));
        assert!(edits
            .as_slice()
            .contains(&FieldEdit::Unset(Alias::Entity("angles[0]"))));
        assert_eq!(edits.as_slice().len(), 6);

        // Not the local player and no impact: nothing is unset.
        let quiet = EntityState {
            number: 2,
            ..EntityState::default()
        };
        edits.clear();
        Game::default().encode(Encoder::Entity, 0, &from, &quiet, &mut edits);
        assert!(edits.as_slice().is_empty());
    }

    #[test]
    fn custom_encode_drops_animtime_when_it_truncates_to_the_same_second() {
        let from = EntityState {
            animtime: 1.2,
            ..EntityState::default()
        };
        let same = EntityState {
            animtime: 1.9,
            ..EntityState::default()
        };
        let next = EntityState {
            animtime: 2.1,
            ..EntityState::default()
        };
        let mut edits = FieldEdits::new();
        Game::default().encode(Encoder::Custom, 0, &from, &same, &mut edits);
        assert!(edits
            .as_slice()
            .contains(&FieldEdit::Unset(Alias::Custom("animtime"))));

        edits.clear();
        Game::default().encode(Encoder::Custom, 0, &from, &next, &mut edits);
        assert!(!edits
            .as_slice()
            .contains(&FieldEdit::Unset(Alias::Custom("animtime"))));
    }

    #[test]
    fn player_encode_emits_entity_aliases() {
        let from = EntityState::default();
        let to = EntityState {
            number: 2,
            movetype: MOVETYPE_FOLLOW,
            aiment: 4,
            ..EntityState::default()
        };
        let mut edits = FieldEdits::new();
        Game::default().encode(Encoder::Player, 0, &from, &to, &mut edits);
        assert_eq!(edits.as_slice().len(), 3);
        assert!(edits
            .as_slice()
            .iter()
            .all(|edit| matches!(edit, FieldEdit::Unset(Alias::Entity(_)))));
    }

    #[test]
    fn setup_visibility_lowers_a_ducking_view_by_the_duck_difference() {
        let mut game = Game::default();
        let mut eng = Double::new(4);
        *eng.ent_mut(1).expect("view edict") = EntVars {
            origin: [1.0, 2.0, 3.0],
            view_ofs: [0.0, 0.0, 17.0],
            ..EntVars::default()
        };
        *eng.ent_mut(2).expect("client edict") = EntVars {
            flags: FL_CLIENT_FLAG,
            ..EntVars::default()
        };
        assert_eq!(
            game.setup_visibility(&mut eng, 1, 2),
            Some([1.0, 2.0, 20.0])
        );
        *eng.ent_mut(1).expect("view edict") = EntVars {
            flags: FL_DUCKING as u32,
            origin: [1.0, 2.0, 3.0],
            view_ofs: [0.0, 0.0, 17.0],
            ..EntVars::default()
        };
        assert_eq!(
            game.setup_visibility(&mut eng, 1, 2),
            Some([1.0, 2.0, 2.0]),
            "the duck offset is VEC_HULL_MIN - VEC_DUCK_HULL_MIN, which is -18 on z"
        );
    }

    /// SetupVisibility: an observer in the death camera (PFLAG_OBSERVER) chasing a target in iuser2
    /// sees what the target sees, the target's eyes lowered when it ducks, and is moved onto the
    /// target so the client is drawn from there. Without PFLAG_OBSERVER it keeps its own view.
    #[test]
    fn setup_visibility_takes_a_chasing_observers_view_from_its_target() {
        let mut game = Game::default();
        let mut eng = Double::new(4);
        *eng.ent_mut(1).expect("observer edict") = EntVars {
            flags: FL_CLIENT_FLAG,
            origin: [-50.0, 0.0, 0.0],
            view_ofs: [0.0, 0.0, 12.0],
            iuser1: crate::player::OBS_CHASE_FREE,
            iuser2: 2,
            ..EntVars::default()
        };
        *eng.ent_mut(2).expect("target edict") = EntVars {
            flags: FL_CLIENT_FLAG | FL_DUCKING as u32,
            origin: [300.0, 40.0, 8.0],
            view_ofs: [0.0, 0.0, 12.0],
            ..EntVars::default()
        };
        game.players.insert(
            1,
            crate::player::Player {
                observer_target: Some(2),
                observer_locked: true,
                ..crate::player::Player::default()
            },
        );
        assert_eq!(
            game.setup_visibility(&mut eng, 1, 1),
            Some([300.0, 40.0, 2.0]),
            "the target's eyes, 18 lower for its duck"
        );
        assert_eq!(eng.ent(1).expect("observer").origin, [300.0, 40.0, 8.0]);

        eng.ent_mut(1).expect("observer").origin = [-50.0, 0.0, 0.0];
        game.players.get_mut(&1).expect("observer").observer_locked = false;
        assert_eq!(
            game.setup_visibility(&mut eng, 1, 1),
            Some([-50.0, 0.0, 12.0])
        );
        assert_eq!(eng.ent(1).expect("observer").origin, [-50.0, 0.0, 0.0]);
    }

    /// None would send the client every entity of the map.
    #[test]
    fn a_client_whose_camera_was_removed_still_has_a_view() {
        let mut game = Game::default();
        let mut eng = Double::new(40);
        let camera = eng.create_entity().expect("a free edict");
        eng.ent_mut(camera).expect("camera").view_ofs = [0.0, 0.0, 5.0];
        eng.remove_entity(camera);
        assert_eq!(
            game.setup_visibility(&mut eng, camera, 1),
            Some([0.0, 0.0, 5.0])
        );
        let no_edict = 4000;
        assert_eq!(game.setup_visibility(&mut eng, no_edict, 1), Some([0.0; 3]));
    }

    #[test]
    fn setup_visibility_is_none_for_a_proxy_client() {
        let mut game = Game::default();
        let mut eng = Double::new(4);
        *eng.ent_mut(2).expect("client edict") = EntVars {
            flags: FL_PROXY,
            ..EntVars::default()
        };
        assert_eq!(game.setup_visibility(&mut eng, 1, 2), None);
    }
}
