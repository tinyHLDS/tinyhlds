//! Test helper: the physent and moveent lists of a map, built from its brush entities the way the
//! engine builds them in SV_AddLinksToPM. The spawn rules are those of the game.

#![allow(dead_code)]

use gs_bsp::{Bsp, Entity};
use gs_pm::{Physent, Physents, SOLID_BSP, SOLID_NOT};

/// `CONTENTS_LADDER`, the skin of a func_ladder, which is a moveent.
const CONTENTS_LADDER: i32 = -16;
/// SF_DOOR_START_OPEN and SF_DOOR_PASSABLE.
const SF_DOOR_START_OPEN: i64 = 1;
const SF_DOOR_PASSABLE: i64 = 8;

/// The physents and moveents of `bsp`: the world, then the brush entities the
/// engine keeps as physents, in lump order. The moveents, such as func_ladder,
/// come from the same entities and are read by PM_Ladder.
pub fn map_physents(bsp: &Bsp) -> Physents<'_> {
    map_physents_with(bsp, |_, _| {})
}

/// `map_physents`, with `edit` run on each brush physent before it is added. It gets the physent
/// index (the world is 0) and the physent, so a test can set the runtime angles of one brush, as
/// the recording's pm_physent_trace does.
pub fn map_physents_with(bsp: &Bsp, edit: impl Fn(usize, &mut Physent)) -> Physents<'_> {
    let mut list = Physents::world(bsp).expect("the world has hulls 0, 1 and 3");
    let mut k = 0;
    for (kind, mut pe) in brush_entities(bsp) {
        match kind {
            Kind::Physent => {
                k += 1;
                edit(k, &mut pe);
                list.push(pe)
                    .expect("brush entity names an existing submodel");
            }
            Kind::Moveent => list
                .push_moveent(pe)
                .expect("brush entity names an existing submodel"),
        }
    }
    list
}

#[derive(PartialEq)]
enum Kind {
    Physent,
    Moveent,
}

fn brush_entities(bsp: &Bsp) -> impl Iterator<Item = (Kind, Physent)> + '_ {
    bsp.entities.iter().filter_map(brush_rule)
}

/// The kind and the spawn values of a brush entity, as its spawn leaves them.
/// None for point entities and for the classes the engine drops.
fn brush_rule(e: &Entity) -> Option<(Kind, Physent)> {
    let class = e.get("classname")?;
    let model = submodel(e)?;
    let origin = vec3(e.get("origin"));
    let mut angles = vec3(e.get("angles"));
    let (kind, solid, skin) = match class {
        // Angles zeroed, SOLID_BSP, skin 0.
        "func_wall" => {
            angles = [0.0; 3];
            (Kind::Physent, SOLID_BSP, 0)
        }
        // Angles zeroed, SOLID_NOT, skin 0.
        "func_illusionary" => {
            angles = [0.0; 3];
            (Kind::Physent, SOLID_NOT, 0)
        }
        // The skin key, and SetMovedir zeroes the angles.
        "func_door" | "func_water" => {
            let flags = int(e.get("spawnflags"));
            assert_eq!(
                flags & SF_DOOR_START_OPEN,
                0,
                "{class} with START_OPEN is not modelled"
            );
            angles = [0.0; 3];
            let skin = int(e.get("skin")) as i32;
            let solid = if skin != 0 || flags & SF_DOOR_PASSABLE != 0 {
                SOLID_NOT
            } else {
                SOLID_BSP
            };
            (Kind::Physent, solid, skin)
        }
        // SOLID_BSP, with the yaw zeroed.
        "func_breakable" => {
            angles[1] = 0.0;
            (Kind::Physent, SOLID_BSP, 0)
        }
        // Precache: SOLID_NOT, skin CONTENTS_LADDER. The angles are not zeroed.
        "func_ladder" => (Kind::Moveent, SOLID_NOT, CONTENTS_LADDER),
        // CBaseTrigger sets SOLID_TRIGGER, which the engine's solid filter drops.
        c if c.starts_with("trigger_") || c == "func_buyzone" || c == "func_bomb_target" => {
            return None;
        }
        other => panic!("no physent rule for classname {other}"),
    };
    Some((
        kind,
        Physent {
            model: Some(model),
            model_bsp: None,
            origin,
            angles,
            solid,
            skin,
            info: 0,
            mins: [0.0; 3],
            maxs: [0.0; 3],
            studio: false,
            player: false,
        },
    ))
}

/// The submodel index of a `*N` model key.
fn submodel(e: &Entity) -> Option<usize> {
    e.get("model")?.strip_prefix('*')?.parse().ok()
}

fn int(v: Option<&str>) -> i64 {
    v.and_then(|s| s.trim().parse().ok()).unwrap_or(0)
}

/// A `"x y z"` vector key, zero when absent.
fn vec3(v: Option<&str>) -> [f32; 3] {
    let mut out = [0.0f32; 3];
    if let Some(v) = v {
        for (o, part) in out.iter_mut().zip(v.split_whitespace()) {
            *o = part.parse().unwrap_or(0.0);
        }
    }
    out
}
