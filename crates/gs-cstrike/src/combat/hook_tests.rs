//! The Combat hooks through a plugin: gs-mod's Registrar adds the handlers to the chains the
//! game owns (`Tables::hooks`), and the ports run through those chains. The shots are the
//! pistols' of tables.rs: a CT's glock18 at a T 500 units away, with no armor.

use gs_engine::log::stderr_sink;
use gs_engine::signon::FrameHost;
use gs_engine::spawn::GameHooks;
use gs_hooks::surface::EngineApi;
use gs_hooks::{Status, PRIORITY_DEFAULT};
use gs_mod::{HostConfig, Plugin, PluginHost, PluginId, PluginInfo, Registrar, Shared};

use super::multidamage;
use super::tables::{fire, stage, Pistol, Wear};
use super::trace_attack::{HITGROUP_CHEST, HITGROUP_HEAD};
use crate::actors::Tables;
use crate::consts::DMG_BULLET;
use crate::double::Double;

/// The CT who shoots (tables.rs).
const SHOOTER: u16 = 1;
/// The T who is shot (tables.rs).
const VICTIM: u16 = 7;

/// A Rust plugin with the three Combat hooks. `supersede` makes take_damage return false
/// before the call runs; `head` moves every trace_attack to HEAD; the killed handler records the
/// victim and the inflictor it sees.
struct Probe {
    supersede: bool,
    head: bool,
    killed: Shared<Vec<(u16, Option<u16>)>>,
}

impl Plugin<()> for Probe {
    fn info(&self) -> PluginInfo {
        PluginInfo {
            name: "probe",
            version: "1",
            author: "test",
        }
    }

    fn load(&mut self, reg: &mut Registrar<'_, ()>) -> Result<(), String> {
        let (supersede, head) = (self.supersede, self.head);
        reg.pre_take_damage(PRIORITY_DEFAULT, move |_eng, _a| {
            if supersede {
                Status::Supercede(false)
            } else {
                Status::Ignored
            }
        });
        reg.pre_trace_attack(PRIORITY_DEFAULT, move |_eng, a| {
            if head {
                a.hitgroup = HITGROUP_HEAD;
            }
            Status::Ignored
        });
        let killed = self.killed.clone();
        reg.post_killed(PRIORITY_DEFAULT, move |_eng, a, _ret| {
            killed.with(|v| v.push((a.victim, a.inflictor)));
            Status::Ignored
        });
        Ok(())
    }
}

/// Loads `probe` into `tables` and the engine, and returns the host, the plugin and the game's
/// hook table that `load` filled in.
fn load(
    probe: Probe,
    tables: &mut Tables,
    eng: &mut Double,
) -> (PluginHost<()>, PluginId, GameHooks<()>) {
    let mut host = PluginHost::<()>::new(HostConfig::default(), stderr_sink());
    let mut hooks = GameHooks::<()>::default();
    let id = host
        .load(Box::new(probe), &mut hooks, eng, Some(&mut tables.hooks))
        .expect("load");
    (host, id, hooks)
}

fn probe(supersede: bool, head: bool) -> Probe {
    Probe {
        supersede,
        head,
        killed: Shared::new(Vec::new()),
    }
}

/// A pre handler on take_damage that returns Supercede(false) stops tinyhlds: the victim keeps its
/// 100 health and nothing is sent or played. The original takes the 34 off with `pev->health -=
/// flTake` after the int.
#[test]
fn a_superseded_take_damage_leaves_the_victim_unhurt_and_silent() {
    let (mut game, mut eng, mut tables) = stage(Pistol::Glock18, Wear::None);
    let (_host, _id, _hooks) = load(probe(true, false), &mut tables, &mut eng);
    let hit = multidamage::take_damage(
        &mut game,
        &mut tables.actors(),
        &mut eng,
        VICTIM,
        SHOOTER,
        SHOOTER,
        34.0,
        DMG_BULLET,
    );
    assert!(!hit);
    assert_eq!(eng.ent(VICTIM).expect("the victim").health, 100.0);
    assert!(eng.sent.is_empty());
    assert!(eng.sounds.is_empty());
}

/// Falls, water and poison call CBasePlayer::TakeDamage itself, which is hooked like every
/// other damage.
#[test]
fn a_superseded_take_damage_also_stops_a_fall() {
    let (mut game, mut eng, mut tables) = stage(Pistol::Glock18, Wear::None);
    let (_host, _id, _hooks) = load(probe(true, false), &mut tables, &mut eng);
    assert!(!super::damage::player_take_damage(
        &mut game,
        &mut tables.actors(),
        &mut eng,
        VICTIM,
        0,
        0,
        34.0,
        crate::consts::DMG_FALL,
    ));
    assert_eq!(eng.ent(VICTIM).expect("the victim").health, 100.0);
}

/// A pre handler on trace_attack that sets the hitgroup to HEAD makes a chest shot do head damage.
/// The glock18 at 500 units is 18 in the chest and 72 in the head (head x4; the table in
/// tables.rs), so the victim keeps 28 of its 100.
#[test]
fn a_pre_trace_attack_can_move_a_chest_shot_to_the_head() {
    let (mut game, mut eng, mut tables) = stage(Pistol::Glock18, Wear::None);
    let (_host, _id, _hooks) = load(probe(false, true), &mut tables, &mut eng);
    fire(
        Pistol::Glock18,
        500.0,
        HITGROUP_CHEST,
        &mut game,
        &mut eng,
        &mut tables,
    );
    assert_eq!(eng.ent(VICTIM).expect("the victim").health, 28.0);
}

/// A post handler on killed sees the victim and the inflictor. The glock18's chest shot at 500
/// units (18, tables.rs) kills a T with 10 health; the bullet's inflictor and attacker are the
/// shooter, so the handler sees `Some(SHOOTER)`.
#[test]
fn a_post_killed_sees_the_victim_and_the_inflictor() {
    let (mut game, mut eng, mut tables) = stage(Pistol::Glock18, Wear::None);
    eng.ent_mut(VICTIM).expect("the victim").health = 10.0;
    let p = probe(false, false);
    let killed = p.killed.clone();
    let (_host, _id, _hooks) = load(p, &mut tables, &mut eng);
    fire(
        Pistol::Glock18,
        500.0,
        HITGROUP_CHEST,
        &mut game,
        &mut eng,
        &mut tables,
    );
    killed.with(|v| assert_eq!(*v, [(VICTIM, Some(SHOOTER))]));
}

/// A suicide (CBasePlayer::Kill) runs Killed with no inflictor, so the post killed handler sees the
/// victim once with None.
#[test]
fn a_suicide_runs_the_killed_hook_once_with_no_inflictor() {
    let (mut game, mut eng, mut tables) = stage(Pistol::Glock18, Wear::None);
    tables.players.get_mut(&VICTIM).expect("the victim").joining = crate::player::Joining::Joined;
    let p = probe(false, false);
    let killed = p.killed.clone();
    let (_host, _id, _hooks) = load(p, &mut tables, &mut eng);
    assert!(super::killed::kill(
        &mut game,
        &mut tables.actors(),
        &mut eng,
        VICTIM
    ));
    killed.with(|v| assert_eq!(*v, [(VICTIM, None)]));
}

/// Unloading the plugin removes all three handlers from the game's chains, and the next shot does
/// the original damage: the glock18's 18 in the chest at 500 units, so the victim has 82.
#[test]
fn unloading_removes_the_three_hooks_and_the_next_shot_is_the_original() {
    let (mut game, mut eng, mut tables) = stage(Pistol::Glock18, Wear::None);
    let (mut host, id, mut hooks) = load(probe(true, true), &mut tables, &mut eng);
    assert!(host.unload(id, &mut hooks, Some(&mut tables.hooks)));
    assert!(tables.hooks.trace_attack.is_empty());
    assert!(tables.hooks.take_damage.is_empty());
    assert!(tables.hooks.killed.is_empty());
    fire(
        Pistol::Glock18,
        500.0,
        HITGROUP_CHEST,
        &mut game,
        &mut eng,
        &mut tables,
    );
    assert_eq!(eng.ent(VICTIM).expect("the victim").health, 82.0);
}

/// The console's `meta unload` has no Combat chains; the server settles them right after.
#[test]
fn a_meta_unload_takes_the_combat_handlers_out_of_the_chains() {
    let (_game, mut eng, mut tables) = stage(Pistol::Glock18, Wear::None);
    let (mut host, _id, mut hooks) = load(probe(true, true), &mut tables, &mut eng);
    let words = ["unload".to_string(), "0".to_string()];
    FrameHost::meta(&mut host, &words, &mut hooks);
    FrameHost::<()>::settle_combat(&mut host, &mut tables.hooks);
    assert!(tables.hooks.trace_attack.is_empty());
    assert!(tables.hooks.take_damage.is_empty());
    assert!(tables.hooks.killed.is_empty());
}
