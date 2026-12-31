//! The FireBuckshots of a shotgun volley. Each pellet is one
//! trace, and the damage of the pellets that hit is queued in the multi-damage and applied
//! once at the end. FireBullets, with its tracer and its bullet types, is func_tank's (tank.rs).

use gs_hooks::surface::{EngineApi, MsgDest};

use crate::actors::Actors;
use crate::combat::multidamage;
use crate::combat::trace_attack::{self, Hit};
use crate::consts::{DMG_BULLET, DMG_NEVERGIB, SVC_TEMPENTITY};
use crate::decal::coord;
use crate::entity::GameState;
use crate::pathtrack::along;

/// TE_TRACER.
pub(crate) const TE_TRACER: u8 = 6;

/// One FireBuckshots call: the pellets, the origin, the cone and the distance.
pub(crate) struct Volley {
    pub(crate) pellets: i32,
    pub(crate) src: [f32; 3],
    pub(crate) cone: Cone,
    pub(crate) distance: f32,
}

/// `iTracerFreq != 0 && !(tracerCount++ % iTracerFreq)`.
pub(crate) fn tracer_due(freq: i32, count: &mut i32) -> bool {
    if freq == 0 {
        return false;
    }
    let due = count.wrapping_rem(freq) == 0;
    *count = count.wrapping_add(1);
    due
}

/// The TE_TRACER of one shot. A player's starts a little below and ahead of the shot.
fn tracer(eng: &mut dyn EngineApi, shooter: u16, is_player: bool, src: [f32; 3], end: [f32; 3]) {
    let from = if is_player && eng.ent(shooter).is_some() {
        let [forward, right, _] = crate::global_vectors();
        std::array::from_fn(|i| {
            let down = if i == 2 { -4.0 } else { 0.0 };
            (f64::from(src[i]) + down + f64::from(right[i]) * 2.0 + f64::from(forward[i]) * 16.0)
                as f32
        })
    } else {
        src
    };
    let mut body = vec![TE_TRACER];
    for c in from.iter().chain(end.iter()) {
        body.extend_from_slice(&coord(*c));
    }
    eng.message(MsgDest::Pas(from), SVC_TEMPENTITY, &body);
}

/// The spread of one pellet: the circular gaussian of CBaseEntity::FireBullets. Each try takes four
/// RANDOM_FLOAT(-0.5, 0.5) draws from the engine stream, and a try with x*x + y*y > 1 is thrown
/// away and drawn again. The first draw of a pair and x are stored in floats over the next call. y
/// and the sum of the squares stay on the x87 stack.
pub(crate) fn circular_spread(eng: &mut dyn EngineApi) -> (f32, f64) {
    let mut pair = || {
        let first = eng.random_float(-0.5, 0.5) as f32;
        f64::from(first) + eng.random_float(-0.5, 0.5)
    };
    loop {
        let x = pair() as f32;
        let y = pair();
        if f64::from(x) * f64::from(x) + y * y <= 1.0 {
            return (x, y);
        }
    }
}

/// The axes a shot spreads along: the direction it was aimed in, right and up of the shooter, and
/// vecSpread, the sine of the cone on right and on up.
pub(crate) struct Cone {
    pub(crate) dir: [f32; 3],
    pub(crate) right: [f32; 3],
    pub(crate) up: [f32; 3],
    pub(crate) spread: [f32; 2],
}

impl Cone {
    /// `vecDirShooting + x * vecSpread.x * vecRight + y * vecSpread.y * vecUp`, not rounded.
    pub(crate) fn aim(&self, (x, y): (f32, f64)) -> [f64; 3] {
        let sx = f64::from(x) * f64::from(self.spread[0]);
        let sy = y * f64::from(self.spread[1]);
        [0, 1, 2].map(|i| {
            sx * f64::from(self.right[i]) + f64::from(self.dir[i]) + sy * f64::from(self.up[i])
        })
    }
}

/// The vecDir and the vecEnd of CBaseEntity::FireBullets. vecDir is stored in floats, but vecEnd is
/// made from its y as it is on the x87 stack.
pub(crate) fn bullet_line(src: [f32; 3], aim: [f64; 3], distance: f32) -> ([f32; 3], [f32; 3]) {
    let dir = aim.map(|c| c as f32);
    let reach = [dir[0].into(), aim[1], dir[2].into()];
    (dir, along(src, reach, distance.into()))
}

/// The damage of a buckshot pellet that stopped at `fraction` of its trace: `int((1 -
/// tr.flFraction) * iDamage)`, as the TraceAttack argument. Both shotguns pass an iDamage of 20.
/// The product goes to int from the x87 stack, not rounded.
pub(crate) fn buckshot_damage(fraction: f32, damage: i32) -> f32 {
    let damage = (1.0 - f64::from(fraction)) * f64::from(damage);
    damage as i32 as f32
}

/// The shooter is the attacker (pevAttacker defaults to pev). Each pellet traces to `src + dir *
/// distance` ignoring the shooter. A pellet that hit something (fraction != 1) is applied through
/// TraceAttack with DMG_BULLET. The multi-damage queue is applied once after all pellets. The
/// tracer is not on this path: both shotguns, the only callers, pass an iTracerFreq of 0.
pub(crate) fn fire_buckshots(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    shooter: u16,
    volley: &Volley,
) {
    let hooks = actors.hooks;
    let [s0, s1] = volley.cone.spread;
    hooks.fire_buckshots.dispatch(
        &mut (),
        eng,
        shooter,
        volley.pellets.max(0) as u32,
        volley.src,
        volley.cone.dir,
        [s0, s1, 0.0],
        volley.distance,
        0,
        BUCKSHOT_DAMAGE,
        shooter,
        |_, eng, shooter, shots, src, dir, spread, distance, tracer_freq, damage, attacker| {
            let edited = Volley {
                // The original loop has no limit: this one keeps a frame finite.
                pellets: shots.min(MAX_SHOTS) as i32,
                src,
                cone: Cone {
                    dir,
                    spread: [spread[0], spread[1]],
                    ..volley.cone
                },
                distance,
            };
            fire_buckshots_port(
                state,
                actors,
                eng,
                shooter,
                &edited,
                tracer_freq,
                damage,
                attacker,
            );
        },
    );
}

/// The iDamage of the two shotguns.
const BUCKSHOT_DAMAGE: i32 = 20;

/// The most shots one FireBullets or FireBuckshots call makes after a handler's edit.
pub(crate) const MAX_SHOTS: u32 = 256;

#[allow(clippy::too_many_arguments)]
fn fire_buckshots_port(
    state: &mut GameState,
    actors: &mut Actors<'_>,
    eng: &mut dyn EngineApi,
    shooter: u16,
    volley: &Volley,
    tracer_freq: i32,
    damage: i32,
    attacker: u16,
) {
    let hooks = actors.hooks;
    multidamage::clear(state, eng, hooks);
    state.multi_damage.bits = DMG_BULLET | DMG_NEVERGIB;
    let mut tracers = 0_i32;
    for _ in 0..volley.pellets {
        let aim = volley.cone.aim(circular_spread(eng));
        let (dir, end) = bullet_line(volley.src, aim, volley.distance);
        let tr = eng.trace_line(volley.src, end, 0, Some(shooter));
        if tracer_due(tracer_freq, &mut tracers) {
            tracer(
                eng,
                shooter,
                actors.players.contains_key(&shooter),
                volley.src,
                tr.end_pos,
            );
        }
        if tr.fraction != 1.0 {
            let damage = buckshot_damage(tr.fraction, damage);
            trace_attack::trace_attack(
                state,
                actors,
                eng,
                tr.hit,
                &Hit {
                    attacker,
                    damage,
                    dir,
                    tr: &tr,
                    bits: DMG_BULLET,
                },
            );
        }
        crate::tank::bubble_trail(
            state,
            eng,
            volley.src,
            tr.end_pos,
            (f64::from(volley.distance) * f64::from(tr.fraction) / 64.0) as i32,
        );
    }
    multidamage::apply(state, actors, eng, shooter, attacker);
}

#[cfg(test)]
mod tests {
    use super::buckshot_damage;

    /// The buckshot damage of a pellet that stopped at `distance` units of a volley of `reach`
    /// units: int((1 - distance / reach) * 20). The m3 reaches 3000 units and the xm1014 3048. The
    /// hit group multiplies this afterwards: head x4, chest x1, stomach x1.25, arm x1, leg x0.75.
    /// The head of a pellet at 500 units is therefore 16 x 4 = 64.
    #[test]
    fn a_pellet_does_int_of_one_minus_its_fraction_times_20() {
        let table = [
            (100.0f32, 19.0f32),
            (500.0, 16.0),
            (1000.0, 13.0),
            (2000.0, 6.0),
        ];
        for (distance, want) in table {
            assert_eq!(
                buckshot_damage(distance / 3000.0, 20),
                want,
                "m3 at {distance}"
            );
            assert_eq!(
                buckshot_damage(distance / 3048.0, 20),
                want,
                "xm1014 at {distance}"
            );
        }
    }

    /// A float just over 0.2 leaves a little less than 16 points: rounding the product to a float
    /// would give the whole 16.
    #[test]
    fn a_pellet_a_hair_past_a_whole_point_loses_it() {
        assert_eq!(buckshot_damage(0.2, 20), 15.0);
        assert_eq!(buckshot_damage(0.5, 20), 10.0);
    }
}
