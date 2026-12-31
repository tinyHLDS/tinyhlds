//! The path_track nodes that a func_tracktrain runs along.
//!
//! A node's links to the next, previous and alternate nodes are entity numbers on its row, where
//! the original keeps pointers. A link is not cleared when its node is freed, as an original
//! pointer is not. CPathCorner (path_corner) is in functrain.rs.

use gs_bsp::x87::F80;
use gs_hooks::surface::{AlertType, EngineApi, EntField};
use gs_proto::text::Text as _;

use crate::consts::SOLID_TRIGGER;
use crate::entity::GameState;
use crate::entvars::alloc_string;
use crate::factory::Keys;
use crate::kind::{should_toggle, Kind, UseType};
use crate::toggle::{length, length_f64};
use crate::trigger::last_value;

/// The spawnflags of a path_track.
pub(crate) const SF_PATH_DISABLED: i32 = 1 << 0;
pub(crate) const SF_PATH_ALTREVERSE: i32 = 1 << 2;
pub(crate) const SF_PATH_ALTERNATE: i32 = 1 << 15;
/// SF_PATH_FIREONCE and SF_PATH_DISABLE_TRAIN.
pub(crate) const SF_PATH_FIREONCE: i32 = 1 << 1;
pub(crate) const SF_PATH_DISABLE_TRAIN: i32 = 1 << 3;

/// The fields of a path_track that its class keeps (CPathTrack).
#[derive(Debug, Default, PartialEq)]
pub(crate) struct PathTrack {
    /// m_pnext: the node this one targets. None at the end of a path.
    pub(crate) next: Option<u16>,
    /// m_pprevious: the node that targets this one, set by that node's Link.
    pub(crate) previous: Option<u16>,
    /// m_paltpath: the alternate node named by `altpath`, once linked.
    pub(crate) alt: Option<u16>,
    /// m_altName: the `altpath` key. Empty when the node has none.
    pub(crate) alt_name: String,
}

fn spawnflags(eng: &dyn EngineApi, ent: u16) -> i32 {
    eng.ent(ent).map_or(0, |v| v.spawnflags)
}

fn pos(eng: &dyn EngineApi, ent: u16) -> [f32; 3] {
    eng.ent(ent).map_or([0.0; 3], |v| v.origin)
}

pub(crate) fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    std::array::from_fn(|i| a[i] - b[i])
}

pub(crate) fn add(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    std::array::from_fn(|i| a[i] + b[i])
}

pub(crate) fn scale(v: [f32; 3], k: f32) -> [f32; 3] {
    v.map(|c| c * k)
}

/// The node of the track from `ent` on whose origin is nearest `origin` on the
/// flat. None, with an error told, for a track of more than 9999 nodes with no loop back to
/// `ent`.
pub(crate) fn nearest(
    state: &GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    origin: [f32; 3],
) -> Option<u16> {
    let flat = |eng: &dyn EngineApi, node: u16| {
        let mut delta = sub(origin, eng.ent(node).map_or([0.0; 3], |v| v.origin));
        delta[2] = 0.0;
        length(delta)
    };
    let mut min_dist = flat(eng, ent);
    let mut nearest = ent;
    let mut path = get_next(state, eng, ent);
    let mut dead_count = 0;
    while let Some(p) = path.filter(|&p| p != ent) {
        dead_count += 1;
        if dead_count > 9999 {
            let name = eng.ent(ent).map_or("", |v| v.targetname.as_str());
            let text = format!("Bad sequence of path_tracks from {name}");
            eng.alert_message(AlertType::Error, &text.raw());
            return None;
        }
        let dist = flat(eng, p);
        if dist < min_dist {
            min_dist = dist;
            nearest = p;
        }
        path = get_next(state, eng, p);
    }
    Some(nearest)
}

/// The node `ent` is, when it is a path_track. None for no edict or another class.
pub(crate) fn instance(state: &GameState, ent: Option<u16>) -> Option<u16> {
    ent.filter(|e| state.paths.contains_key(e))
}

/// The alternate node when the alternate flag is set and the reverse flag is not.
pub(crate) fn get_next(state: &GameState, eng: &dyn EngineApi, ent: u16) -> Option<u16> {
    let p = state.paths.get(&ent)?;
    let flags = spawnflags(eng, ent);
    match p.alt {
        Some(alt) if flags & SF_PATH_ALTERNATE != 0 && flags & SF_PATH_ALTREVERSE == 0 => Some(alt),
        _ => p.next,
    }
}

/// The alternate node when both the alternate and reverse flags are set.
pub(crate) fn get_previous(state: &GameState, eng: &dyn EngineApi, ent: u16) -> Option<u16> {
    let p = state.paths.get(&ent)?;
    let flags = spawnflags(eng, ent);
    match p.alt {
        Some(alt) if flags & SF_PATH_ALTERNATE != 0 && flags & SF_PATH_ALTREVERSE != 0 => Some(alt),
        _ => p.previous,
    }
}

/// Node `ent` takes `prev` as its previous node, unless `prev` is its own alternate.
fn set_previous(state: &mut GameState, eng: &dyn EngineApi, ent: u16, prev: u16) {
    let prev_name = eng.ent(prev).map_or("", |v| v.targetname.as_str());
    let Some(p) = state.paths.get_mut(&ent) else {
        return;
    };
    if prev_name != p.alt_name {
        p.previous = Some(prev);
    }
}

/// Links `ent` to the node its `target` names and to its `altpath` node, and each
/// of those back to `ent` as the previous node.
pub(crate) fn link(state: &mut GameState, eng: &mut dyn EngineApi, ent: u16) {
    let target = eng.ent(ent).map(|v| v.target.clone()).unwrap_or_default();
    if !target.is_empty() {
        if let Some(found) = eng.find_entity_by_string(None, EntField::TargetName, &target) {
            let next = instance(state, Some(found));
            if let Some(p) = state.paths.get_mut(&ent) {
                p.next = next;
            }
            if let Some(n) = next {
                set_previous(state, eng, n, ent);
            }
        } else {
            let text = format!("Dead end link {target}\n");
            eng.alert_message(AlertType::Console, &text.raw());
        }
    }

    let alt_name = state
        .paths
        .get(&ent)
        .map(|p| p.alt_name.clone())
        .unwrap_or_default();
    if !alt_name.is_empty() {
        if let Some(found) = eng.find_entity_by_string(None, EntField::TargetName, &alt_name) {
            let alt = instance(state, Some(found));
            if let Some(p) = state.paths.get_mut(&ent) {
                p.alt = alt;
            }
            if let Some(a) = alt {
                set_previous(state, eng, a, ent);
            }
        }
    }
}

/// Links a node that has a targetname. The links need every node spawned, so this
/// runs in `activate_all`, after the spawns.
pub(crate) fn activate(state: &mut GameState, eng: &mut dyn EngineApi, ent: u16) {
    if eng.ent(ent).is_some_and(|v| !v.targetname.is_empty()) {
        link(state, eng, ent);
    }
}

/// The Activate of every path_track, in map order (the pass server_activate runs).
#[cfg(test)]
pub(crate) fn activate_all(state: &mut GameState, eng: &mut dyn EngineApi) {
    let nodes: Vec<u16> = state.paths.keys().copied().collect();
    for ent in nodes {
        activate(state, eng, ent);
    }
}

/// `ppath` when it exists and, if `test`, is not disabled. None otherwise.
pub(crate) fn valid_path(eng: &dyn EngineApi, ppath: Option<u16>, test: bool) -> Option<u16> {
    let p = ppath?;
    if test && spawnflags(eng, p) & SF_PATH_DISABLED != 0 {
        return None;
    }
    Some(p)
}

/// `to - from`, as it stays on the x87 stack.
pub(crate) fn unrounded(to: [f32; 3], from: [f32; 3]) -> [f64; 3] {
    std::array::from_fn(|i| f64::from(to[i]) - f64::from(from[i]))
}

/// DotProduct, not rounded.
pub(crate) fn dot(a: [f32; 3], b: [f32; 3]) -> f64 {
    let term = |i: usize| f64::from(a[i]) * f64::from(b[i]);
    term(0) + term(1) + term(2)
}

/// `from + dir * k`, each component rounded once.
pub(crate) fn along(from: [f32; 3], dir: [f64; 3], k: f64) -> [f32; 3] {
    std::array::from_fn(|i| (dir[i] * k + f64::from(from[i])) as f32)
}

/// Vector::Normalize of a vector that stays on the x87 stack.
pub(crate) fn direction(v: [f64; 3]) -> [f64; 3] {
    let len = length_f64(v);
    if len == 0.0 {
        return [0.0, 0.0, 1.0];
    }
    v.map(|c| c * (1.0 / len))
}

/// Vector::Normalize stored to a Vector: each component is rounded once, and a zero vector becomes
/// (0, 0, 1).
pub(crate) fn unit(v: [f64; 3]) -> [f32; 3] {
    direction(v).map(|c| c as f32)
}

/// `velocity + way.Normalize() * force`, each component rounded once. This takes the 80 bits of the
/// x87: a push along an axis can end halfway between two floats, where the last bit of the
/// direction decides, and a double has another last bit.
pub(crate) fn pushed(velocity: [f32; 3], way: [f64; 3], force: f32) -> [f32; 3] {
    let way = way.map(F80::from);
    let len = (way[0] * way[0] + way[1] * way[1] + way[2] * way[2]).sqrt();
    let dir = if len == 0.0 {
        [0.0, 0.0, 1.0].map(F80::from)
    } else {
        let scale = F80::from(1.0) / len;
        way.map(|c| c * scale)
    };
    std::array::from_fn(|i| (dir[i] * force + velocity[i]).to_f32())
}

/// Moves `origin` `dist` past `pend`, along the direction from `pstart` to `pend`.
fn project(
    eng: &dyn EngineApi,
    pstart: Option<u16>,
    pend: Option<u16>,
    origin: &mut [f32; 3],
    dist: f32,
) {
    let (Some(start), Some(end)) = (pstart, pend) else {
        return;
    };
    let dir = direction(unrounded(pos(eng, end), pos(eng, start)));
    *origin = along(pos(eng, end), dir, f64::from(dist));
}

/// Walks `dist` along the track from node `ent`, starting at `origin`, and leaves
/// the point it reaches in `origin`. A negative `dist` walks backwards. Returns the
/// node the point is on, or None at a dead end (or a disabled node when `mv`).
/// The track is assumed enabled at `ent`. The distance left and each direction stay
/// unrounded, as the x87 keeps them.
pub(crate) fn look_ahead(
    state: &GameState,
    eng: &dyn EngineApi,
    ent: u16,
    origin: &mut [f32; 3],
    dist: f32,
    mv: bool,
) -> Option<u16> {
    let original = f64::from(dist);
    let mut dist = original;
    let mut cur = ent;
    let mut current_pos = *origin;

    if dist < 0.0 {
        dist = -dist;
        while dist > 0.0 {
            let dir = unrounded(pos(eng, cur), current_pos);
            let len = length_f64(dir);
            if len == 0.0 {
                let Some(prev) = valid_path(eng, get_previous(state, eng, cur), mv) else {
                    if !mv {
                        let next = get_next(state, eng, cur);
                        project(eng, next, Some(cur), origin, dist as f32);
                    }
                    return None;
                };
                cur = prev;
            } else if len > dist {
                *origin = along(current_pos, dir, dist / len);
                return Some(cur);
            } else {
                dist -= len;
                current_pos = pos(eng, cur);
                *origin = current_pos;
                let prev = valid_path(eng, get_previous(state, eng, cur), mv)?;
                cur = prev;
            }
        }
        *origin = current_pos;
        return Some(cur);
    }

    while dist > 0.0 {
        let Some(next) = valid_path(eng, get_next(state, eng, cur), mv) else {
            if !mv {
                let prev = get_previous(state, eng, cur);
                project(eng, prev, Some(cur), origin, dist as f32);
            }
            return None;
        };
        let dir = unrounded(pos(eng, next), current_pos);
        let len = length_f64(dir);
        // Up against a dead end.
        if len == 0.0 && valid_path(eng, get_next(state, eng, next), mv).is_none() {
            return (dist != original).then_some(cur);
        }
        if len > dist {
            *origin = along(current_pos, dir, dist / len);
            return Some(cur);
        }
        dist -= len;
        current_pos = pos(eng, next);
        cur = next;
        *origin = current_pos;
    }
    *origin = current_pos;
    Some(cur)
}

/// `altpath` is read here. The node's pev->message, fired when a train passes it, and
/// pev->netname, fired when a train stops at it as a dead end, are the entvars the map keys set.
pub(crate) fn path_track_spawn(
    state: &mut GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    keys: &Keys,
) -> bool {
    state.set_kind(ent, Kind::PathTrack);
    state.paths.insert(
        ent,
        PathTrack {
            alt_name: alloc_string(last_value(keys, "altpath").unwrap_or("")),
            ..PathTrack::default()
        },
    );
    if let Some(v) = eng.ent_mut(ent) {
        v.solid = SOLID_TRIGGER;
    }
    eng.set_size(ent, [-8.0; 3], [8.0; 3]);
    true
}

/// A node with an alternate toggles between its two paths (SF_PATH_ALTERNATE). One without toggles
/// between enabled and disabled (SF_PATH_DISABLED). Either flag set is the off state: On clears it
/// and Off sets it.
pub(crate) fn path_track_use(
    state: &GameState,
    eng: &mut dyn EngineApi,
    ent: u16,
    use_type: UseType,
) {
    let Some(has_alt) = state.paths.get(&ent).map(|p| p.alt.is_some()) else {
        return;
    };
    let bit = if has_alt {
        SF_PATH_ALTERNATE
    } else {
        SF_PATH_DISABLED
    };
    let on = spawnflags(eng, ent) & bit == 0;
    if should_toggle(use_type, on) {
        if let Some(v) = eng.ent_mut(ent) {
            v.spawnflags ^= bit;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::double::Double;

    fn engine() -> Double {
        let mut eng = Double::new(16);
        eng.set_time(10.0);
        eng
    }

    /// A path_track named `name` at `origin` that targets `target`, with `altpath`
    /// (none when empty), spawned with `flags`.
    fn node(
        state: &mut GameState,
        eng: &mut Double,
        name: &str,
        origin: [f32; 3],
        target: &str,
        altpath: &str,
        flags: i32,
    ) -> u16 {
        let e = eng.create_entity().expect("a slot");
        let v = eng.ent_mut(e).expect("the slot exists");
        v.origin = origin;
        v.targetname = name.to_string();
        v.target = target.to_string();
        v.spawnflags = flags;
        let keys: Vec<(String, String)> = if altpath.is_empty() {
            Vec::new()
        } else {
            vec![("altpath".to_string(), altpath.to_string())]
        };
        assert!(path_track_spawn(state, eng, e, &keys));
        e
    }

    fn near(a: [f32; 3], b: [f32; 3]) -> bool {
        a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-3)
    }

    /// The three-node track a -> b -> c on the x axis, and an alternate node d at
    /// (100, 50) that b's altpath names. d targets nothing, so c's previous is b.
    fn track(state: &mut GameState, eng: &mut Double) -> [u16; 4] {
        let a = node(state, eng, "a", [0.0; 3], "b", "", 0);
        let b = node(state, eng, "b", [100.0, 0.0, 0.0], "c", "d", 0);
        let c = node(state, eng, "c", [200.0, 0.0, 0.0], "", "", 0);
        let d = node(state, eng, "d", [100.0, 50.0, 0.0], "", "", 0);
        activate_all(state, eng);
        [a, b, c, d]
    }

    #[test]
    fn link_resolves_the_target_and_the_altpath_both_ways() {
        let mut state = GameState::default();
        let mut eng = engine();
        let [a, b, c, d] = track(&mut state, &mut eng);

        assert_eq!(state.paths[&a].next, Some(b));
        assert_eq!(state.paths[&b].previous, Some(a));
        assert_eq!(state.paths[&b].alt, Some(d));
        assert_eq!(state.paths[&d].previous, Some(b));
        assert_eq!(state.paths[&d].next, None);
        assert_eq!(state.paths[&c].next, None);
    }

    #[test]
    fn a_node_does_not_become_the_previous_of_its_own_alternate() {
        let mut state = GameState::default();
        let mut eng = engine();
        let b = node(&mut state, &mut eng, "b", [0.0; 3], "", "d", 0);
        let d = node(&mut state, &mut eng, "d", [0.0; 3], "", "b", 0);
        activate_all(&mut state, &mut eng);

        // d is b's alternate, so b does not become d's previous, and the reverse.
        assert_eq!(state.paths[&d].previous, None);
        assert_eq!(state.paths[&b].alt, Some(d));
        assert_eq!(state.paths[&d].alt, Some(b));
    }

    #[test]
    fn use_toggles_the_alternate_flag_of_a_node_with_an_altpath() {
        let mut state = GameState::default();
        let mut eng = engine();
        let [_, b, c, d] = track(&mut state, &mut eng);

        assert_eq!(get_next(&state, &eng, b), Some(c));
        path_track_use(&state, &mut eng, b, UseType::Toggle);
        assert_eq!(
            eng.ent(b).unwrap().spawnflags & SF_PATH_ALTERNATE,
            SF_PATH_ALTERNATE
        );
        assert_eq!(get_next(&state, &eng, b), Some(d));

        // The state CPathTrack::Use passes is !SF_PATH_ALTERNATE, so a set flag is the off state:
        // Off does nothing, and On clears it.
        path_track_use(&state, &mut eng, b, UseType::Off);
        assert_eq!(
            eng.ent(b).unwrap().spawnflags & SF_PATH_ALTERNATE,
            SF_PATH_ALTERNATE
        );
        path_track_use(&state, &mut eng, b, UseType::On);
        assert_eq!(eng.ent(b).unwrap().spawnflags & SF_PATH_ALTERNATE, 0);
        assert_eq!(get_next(&state, &eng, b), Some(c));
    }

    #[test]
    fn use_toggles_the_disabled_flag_of_a_node_without_an_altpath() {
        let mut state = GameState::default();
        let mut eng = engine();
        let [a, b, _, _] = track(&mut state, &mut eng);

        // a has no altpath, so Use toggles SF_PATH_DISABLED, and a disabled node
        // is not a valid next step while the train is looking ahead.
        path_track_use(&state, &mut eng, a, UseType::Toggle);
        assert_eq!(
            eng.ent(a).unwrap().spawnflags & SF_PATH_DISABLED,
            SF_PATH_DISABLED
        );
        assert_eq!(valid_path(&eng, Some(b), true), Some(b));
        assert_eq!(valid_path(&eng, Some(a), true), None);
        assert_eq!(valid_path(&eng, Some(a), false), Some(a));
        path_track_use(&state, &mut eng, a, UseType::Toggle);
        assert_eq!(eng.ent(a).unwrap().spawnflags & SF_PATH_DISABLED, 0);
    }

    #[test]
    fn look_ahead_walks_the_distance_along_a_three_node_track() {
        let mut state = GameState::default();
        let mut eng = engine();
        let [a, b, c, _] = track(&mut state, &mut eng);
        let mut origin = [0.0; 3];

        // 150 along from a is past b, on the way to c.
        let at = look_ahead(&state, &eng, a, &mut origin, 150.0, false);
        assert_eq!(at, Some(b));
        assert!(near(origin, [150.0, 0.0, 0.0]));

        // 250 runs off the end: the point is projected past c, and there is no node.
        let mut origin = [0.0; 3];
        let at = look_ahead(&state, &eng, a, &mut origin, 250.0, false);
        assert_eq!(at, None);
        assert!(near(origin, [250.0, 0.0, 0.0]));

        // With move set, the walk stops at c instead of projecting.
        let mut origin = [0.0; 3];
        let at = look_ahead(&state, &eng, a, &mut origin, 250.0, true);
        assert_eq!(at, None);
        assert!(near(origin, [200.0, 0.0, 0.0]));

        // Backwards from c, 150 comes to 50 on the way back to a.
        let mut origin = [200.0, 0.0, 0.0];
        let at = look_ahead(&state, &eng, c, &mut origin, -150.0, false);
        assert_eq!(at, Some(a));
        assert!(near(origin, [50.0, 0.0, 0.0]));
    }

    /// LookAhead keeps its leg lengths in double: the fraction of a leg and the distance left after
    /// one are rounded once. In float steps the first point is at x 0x403336d4 and the second at z
    /// 0x42a8568e.
    #[test]
    fn look_ahead_rounds_its_distances_once_from_double() {
        let mut state = GameState::default();
        let mut eng = engine();
        let a = node(&mut state, &mut eng, "a", [0.0; 3], "b", "", 0);
        node(&mut state, &mut eng, "b", [3.0, 32.0, 0.0], "", "", 0);
        let c = node(&mut state, &mut eng, "c", [0.0; 3], "d", "", 0);
        node(&mut state, &mut eng, "d", [3.0, 5.0, 0.0], "e", "", 0);
        node(&mut state, &mut eng, "e", [3.0, 5.0, 100.0], "", "", 0);
        activate_all(&mut state, &mut eng);

        let mut at = [0.0; 3];
        look_ahead(&state, &eng, a, &mut at, 30.0, false);
        assert_eq!(at.map(f32::to_bits), [0x4033_36d3, 0x41ee_f3c4, 0]);

        let mut at = [0.0; 3];
        look_ahead(&state, &eng, c, &mut at, 90.0, false);
        assert_eq!(at[2].to_bits(), 0x42a8_568d);

        // The same legs walked backwards.
        let far = node(
            &mut state,
            &mut eng,
            "far",
            [3.0, 5.0, 100.0],
            "near",
            "",
            0,
        );
        let near = node(&mut state, &mut eng, "near", [3.0, 5.0, 0.0], "", "", 0);
        activate(&mut state, &mut eng, far);
        let mut at = [0.0; 3];
        look_ahead(&state, &eng, near, &mut at, -90.0, false);
        assert_eq!(at[2].to_bits(), 0x42a8_568d);
        let b = get_next(&state, &eng, a).expect("b");
        let mut at = [0.0; 3];
        look_ahead(&state, &eng, b, &mut at, -30.0, false);
        assert_eq!(at.map(f32::to_bits), [0x4033_36d3, 0x41ee_f3c4, 0]);
    }

    /// The last node sits on the one before it, so there is no way on: a walk that got there stops
    /// at the node before, and one that starts there gets no node.
    #[test]
    fn look_ahead_stops_before_a_last_node_with_no_length() {
        let mut state = GameState::default();
        let mut eng = engine();
        let a = node(&mut state, &mut eng, "a", [0.0; 3], "b", "", 0);
        let b = node(&mut state, &mut eng, "b", [50.0, 0.0, 0.0], "c", "", 0);
        node(&mut state, &mut eng, "c", [50.0, 0.0, 0.0], "", "", 0);
        activate_all(&mut state, &mut eng);

        let mut at = [0.0; 3];
        assert_eq!(look_ahead(&state, &eng, a, &mut at, 90.0, false), Some(b));
        assert_eq!(at, [50.0, 0.0, 0.0]);
        assert_eq!(look_ahead(&state, &eng, b, &mut at, 90.0, false), None);
        assert_eq!(at, [50.0, 0.0, 0.0]);
    }

    /// `unit` rounds each component once. With a length and a reciprocal in floats all three are
    /// one step lower.
    #[test]
    fn a_unit_vector_is_rounded_once() {
        let way = unrounded([105.75, -283.25, 219.5], [-88.65, 77.88, 77.54]);
        assert_eq!(
            unit(way).map(f32::to_bits),
            [0x3ee5_5625, 0xbf55_03e1, 0x3ea7_78e7]
        );
        assert_eq!(unit([0.0; 3]), [0.0, 0.0, 1.0]);
    }

    /// Pins the ALERT of CPathTrack::Link: only a `target` that no entity has is told, an `altpath`
    /// is not.
    #[test]
    fn link_tells_a_target_that_is_not_there() {
        let mut state = GameState::default();
        let mut eng = engine();
        node(&mut state, &mut eng, "a", [0.0; 3], "gone", "lost", 0);
        activate_all(&mut state, &mut eng);
        assert_eq!(
            eng.alerts,
            [(AlertType::Console, "Dead end link gone\n".to_string())]
        );
    }

    /// Pins the end of CPathTrack::Nearest: a loop that never comes back to the first node is given
    /// up after 9999 nodes, with an error.
    #[test]
    fn nearest_tells_a_track_that_never_comes_back() {
        let mut state = GameState::default();
        let mut eng = engine();
        let a = node(&mut state, &mut eng, "a", [0.0; 3], "b", "", 0);
        node(&mut state, &mut eng, "b", [100.0, 0.0, 0.0], "c", "", 0);
        node(&mut state, &mut eng, "c", [200.0, 0.0, 0.0], "b", "", 0);
        activate_all(&mut state, &mut eng);
        assert_eq!(nearest(&state, &mut eng, a, [0.0; 3]), None);
        assert_eq!(
            eng.alerts,
            [(
                AlertType::Error,
                "Bad sequence of path_tracks from a".to_string()
            )]
        );
    }
}
