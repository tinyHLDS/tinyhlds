//! Hitboxes: each box of the model as six planes through its bone. The planes and the clip nodes
//! are ported, bit for bit; the trace through them is the one of every hull (`gs_bsp::Hull`). `f64`
//! stands for a value that the x87 unit has not stored yet.

use gs_bsp::{Clipnode, Plane, Trace, CONTENTS_EMPTY, CONTENTS_SOLID};

use crate::bones::{BoneMatrix, Stance};
use crate::mdl::{Model, MAX_BONES};
use crate::{Pose, StudioError};

const PITCH: usize = 0;
/// The type of a plane on no axis, whose distance takes a full dot product.
const PLANE_ANY: u8 = 5;

/// A hitbox hull: its intersection group and its six planes (the max face and the min
/// face of each axis).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Hull {
    pub group: i32,
    pub planes: [Plane; 6],
}

/// The hitbox of the shield in the player models of CS, the last of 21.
const SHIELD_HITBOX: usize = 20;

/// The six clip nodes shared by every hitbox hull.
const CLIP_NODES: [Clipnode; 6] = init_studio_hull();

/// Plane `i` tests the face of the box on axis `i / 2`: node `i` sends the
/// outside to empty and the inside on to node `i + 1`; the last node sends
/// the inside to solid.
const fn init_studio_hull() -> [Clipnode; 6] {
    let mut nodes = [Clipnode {
        plane: 0,
        children: [0, 0],
    }; 6];
    let mut i = 0;
    while i < 6 {
        let side = i & 1;
        nodes[i].plane = i as u32;
        nodes[i].children[side] = CONTENTS_EMPTY;
        nodes[i].children[side ^ 1] = if i < 5 {
            (i + 1) as i32
        } else {
            CONTENTS_SOLID
        };
        i += 1;
    }
    nodes
}

/// How far outside one face both ends are of a segment that `Hull::misses`, and how far from
/// the middle of the map they may be: up to there a float is exact to 1/512.
const CLEAR: f32 = 0.25;
const FAR: f32 = 32768.0;

impl Hull {
    /// Traces the segment `start`..`end` through this hull. A point inside
    /// the box is `start_solid`; a segment that misses has fraction 1.
    pub fn trace(&self, start: [f32; 3], end: [f32; 3]) -> Trace {
        self.trace_near(start, end).unwrap_or(Trace {
            all_solid: false,
            start_solid: false,
            in_open: true,
            in_water: false,
            fraction: 1.0,
            end_pos: end,
            plane_normal: [0.0; 3],
            plane_dist: 0.0,
        })
    }

    /// `trace`, or None for a segment that stays clear of the box.
    pub fn trace_near(&self, start: [f32; 3], end: [f32; 3]) -> Option<Trace> {
        let hull = gs_bsp::Hull::new(&self.planes, &CLIP_NODES, 0);
        (!self.misses(start, end)).then(|| hull.trace(start, end))
    }

    /// Whether the segment is wholly outside one face, with room for what the full trace rounds.
    /// The full trace may cut it at the faces before that one, but every part ends up in the
    /// open, so the result is always the same: fraction 1 and nothing solid. Most rays miss
    /// most boxes.
    fn misses(&self, start: [f32; 3], end: [f32; 3]) -> bool {
        if !start.iter().chain(&end).all(|v| v.abs() < FAR) {
            return false;
        }
        let mut clear = false;
        for pair in self.planes.as_chunks::<2>().0 {
            let [n0, n1, n2] = pair[0].normal;
            let along = |p: [f32; 3]| p[0] * n0 + p[1] * n1 + p[2] * n2;
            let (a, b) = (along(start), along(end));
            clear |= (a - pair[0].dist > CLEAR) & (b - pair[0].dist > CLEAR);
            clear |= (pair[1].dist - a > CLEAR) & (pair[1].dist - b > CLEAR);
        }
        clear
    }
}

impl Model {
    /// Writes the hull of every hitbox for `pose` into `out`, which is cleared
    /// first and keeps its capacity, and returns the hull count. Each box is
    /// expanded by `size` on each side. The bones are posed with the pitch
    /// negated, as R_StudioHull does; the pose's own angles are not changed. `stance` is
    /// the one of the last call for this entity and model, or a new one.
    ///
    /// `skip_shield` is R_StudioHull's `bSkipShield == 1`, which the caller sets for a CS player
    /// without a shield (SV_StudioSkipsShield). Then the hitbox at index 20 (`SHIELD_HITBOX`) is
    /// not built, and neither is the last one, as the count is `numhitboxes - 1`. The hulls are in
    /// hitbox order with no gap at index 20. The C keeps each hull at its hitbox index, so for a
    /// model with 22 or more hitboxes its count includes a stale slot at index 20 that this port
    /// does not reproduce.
    pub fn hitboxes_into(
        &self,
        pose: &Pose,
        size: [f32; 3],
        skip_shield: bool,
        stance: &mut Stance,
        out: &mut Vec<Hull>,
    ) -> Result<usize, StudioError> {
        out.clear();
        let mut bone_pose = *pose;
        bone_pose.angles[PITCH] = -pose.angles[PITCH];
        let mut bones = [[[0.0; 4]; 3]; MAX_BONES];
        self.stance(&bone_pose, self.hit_bones, stance)?;
        self.place(&bone_pose, self.hit_bones, stance, &mut bones);
        let count = self.hitboxes.len();
        let count = if skip_shield {
            count.saturating_sub(1)
        } else {
            count
        };
        out.reserve(count);
        for (i, hb) in self.hitboxes[..count].iter().enumerate() {
            if skip_shield && i == SHIELD_HITBOX {
                continue;
            }
            let bt = &bones[hb.bone];
            let planes = std::array::from_fn(|i| {
                let j = i / 2;
                let normal = [bt[0][j], bt[1][j], bt[2][j]];
                let product = |k: usize| f64::from(normal[k]) * f64::from(size[k]);
                let extent = product(0).abs() + product(1).abs() + product(2).abs();
                // The distance of the max face is stored once before it grows.
                let dist = if i % 2 == 0 {
                    f64::from(hull_dist(bt, normal, hb.bbmax[j]) as f32) + extent
                } else {
                    hull_dist(bt, normal, hb.bbmin[j]) - extent
                };
                Plane {
                    normal,
                    dist: dist as f32,
                    kind: PLANE_ANY,
                }
            });
            out.push(Hull {
                group: hb.group,
                planes,
            });
        }
        Ok(out.len())
    }
}

/// How far along `normal`, a column of a bone transform, the plane is that is `dist` from
/// the bone.
fn hull_dist(bt: &BoneMatrix, normal: [f32; 3], dist: f32) -> f64 {
    let product = |k: usize| f64::from(normal[k]) * f64::from(bt[k][3]);
    product(2) + product(1) + product(0) + f64::from(dist)
}
