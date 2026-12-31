//! The byte image of an `entity_state_t` in the layout the delta writer reads.
//!
//! The image is the i386 memory layout, which the three entity delta tables (`entity_state_t`,
//! `entity_state_player_t` and `custom_entity_state_t`) share: each field sits at its
//! `Field::offset` and has its C width, not the delta type. `EntityState` has this layout itself,
//! so no image is built.

use gs_hooks::surface::EntityState;

use crate::spawn::{Baseline, EntityType};

/// `ENTITY_NORMAL` and `ENTITY_BEAM`, the `entityType` bits.
const ENTITY_NORMAL: i32 = 1 << 0;
const ENTITY_BEAM: i32 = 1 << 1;

/// The largest extent of the entity tables: entity_state_t and entity_state_player_t,
/// 280 bytes each (layout.rs). custom_entity_state_t is the first 104 of them.
pub const ENTITY_IMAGE_MAX: usize = 280;

/// The image of `s`: the struct itself, which has the C layout.
pub fn entity_image(s: &EntityState) -> &[u8] {
    &s.image()[..ENTITY_IMAGE_MAX]
}

/// The entity_state_t of a baseline, as the game DLL created it.
pub fn baseline_state(b: &Baseline) -> EntityState {
    let mut state = b.state;
    state.number = b.number as i32;
    state.entity_type = match b.entity_type {
        EntityType::Normal => ENTITY_NORMAL,
        EntityType::Beam => ENTITY_BEAM,
    };
    state
}

#[cfg(test)]
mod tests {
    use super::*;
    use gs_proto::delta::layout;

    /// The C bytes of the entity_state_t field a delta.lst name refers to.
    fn field_bytes(s: &EntityState, name: &str) -> Vec<u8> {
        match name {
            "animtime" => s.animtime.to_le_bytes().to_vec(),
            "frame" => s.frame.to_le_bytes().to_vec(),
            "framerate" => s.framerate.to_le_bytes().to_vec(),
            "scale" => s.scale.to_le_bytes().to_vec(),
            "friction" => s.friction.to_le_bytes().to_vec(),
            "gravity" => s.gravity.to_le_bytes().to_vec(),
            "impacttime" => s.impacttime.to_le_bytes().to_vec(),
            "starttime" => s.starttime.to_le_bytes().to_vec(),
            "origin[0]" => s.origin[0].to_le_bytes().to_vec(),
            "origin[1]" => s.origin[1].to_le_bytes().to_vec(),
            "origin[2]" => s.origin[2].to_le_bytes().to_vec(),
            "angles[0]" => s.angles[0].to_le_bytes().to_vec(),
            "angles[1]" => s.angles[1].to_le_bytes().to_vec(),
            "angles[2]" => s.angles[2].to_le_bytes().to_vec(),
            "mins[0]" => s.mins[0].to_le_bytes().to_vec(),
            "mins[1]" => s.mins[1].to_le_bytes().to_vec(),
            "mins[2]" => s.mins[2].to_le_bytes().to_vec(),
            "maxs[0]" => s.maxs[0].to_le_bytes().to_vec(),
            "maxs[1]" => s.maxs[1].to_le_bytes().to_vec(),
            "maxs[2]" => s.maxs[2].to_le_bytes().to_vec(),
            "startpos[0]" => s.startpos[0].to_le_bytes().to_vec(),
            "startpos[1]" => s.startpos[1].to_le_bytes().to_vec(),
            "startpos[2]" => s.startpos[2].to_le_bytes().to_vec(),
            "endpos[0]" => s.endpos[0].to_le_bytes().to_vec(),
            "endpos[1]" => s.endpos[1].to_le_bytes().to_vec(),
            "endpos[2]" => s.endpos[2].to_le_bytes().to_vec(),
            "basevelocity[0]" => s.basevelocity[0].to_le_bytes().to_vec(),
            "basevelocity[1]" => s.basevelocity[1].to_le_bytes().to_vec(),
            "basevelocity[2]" => s.basevelocity[2].to_le_bytes().to_vec(),
            "sequence" => s.sequence.to_le_bytes().to_vec(),
            "modelindex" => s.modelindex.to_le_bytes().to_vec(),
            "movetype" => s.movetype.to_le_bytes().to_vec(),
            "effects" => s.effects.to_le_bytes().to_vec(),
            "colormap" => s.colormap.to_le_bytes().to_vec(),
            "body" => s.body.to_le_bytes().to_vec(),
            "rendermode" => s.rendermode.to_le_bytes().to_vec(),
            "renderamt" => s.renderamt.to_le_bytes().to_vec(),
            "renderfx" => s.renderfx.to_le_bytes().to_vec(),
            "aiment" => s.aiment.to_le_bytes().to_vec(),
            "owner" => s.owner.to_le_bytes().to_vec(),
            "weaponmodel" => s.weaponmodel.to_le_bytes().to_vec(),
            "gaitsequence" => s.gaitsequence.to_le_bytes().to_vec(),
            "usehull" => s.usehull.to_le_bytes().to_vec(),
            "spectator" => i32::from(s.spectator).to_le_bytes().to_vec(),
            "iuser4" => s.iuser4.to_le_bytes().to_vec(),
            "skin" => s.skin.to_le_bytes().to_vec(),
            "solid" => s.solid.to_le_bytes().to_vec(),
            "eflags" => s.eflags.to_le_bytes().to_vec(),
            "rendercolor.r" => s.rendercolor[0].to_le_bytes().to_vec(),
            "rendercolor.g" => s.rendercolor[1].to_le_bytes().to_vec(),
            "rendercolor.b" => s.rendercolor[2].to_le_bytes().to_vec(),
            "controller[0]" => s.controller[0].to_le_bytes().to_vec(),
            "controller[1]" => s.controller[1].to_le_bytes().to_vec(),
            "controller[2]" => s.controller[2].to_le_bytes().to_vec(),
            "controller[3]" => s.controller[3].to_le_bytes().to_vec(),
            "blending[0]" => s.blending[0].to_le_bytes().to_vec(),
            "blending[1]" => s.blending[1].to_le_bytes().to_vec(),
            _ => panic!("no entity_state_t field named `{name}`"),
        }
    }

    /// A state whose every field a table names has its own value.
    fn distinct() -> EntityState {
        let mut n = 0;
        let mut i = || {
            n += 1;
            0x0101_0101 * n
        };
        macro_rules! f {
            () => {
                i() as f32 + 0.5
            };
        }
        macro_rules! v {
            () => {
                [f!(), f!(), f!()]
            };
        }
        macro_rules! b {
            () => {
                i() as u8
            };
        }
        EntityState {
            origin: v!(),
            angles: v!(),
            modelindex: i(),
            sequence: i(),
            frame: f!(),
            colormap: i(),
            skin: i() as i16,
            solid: i() as i16,
            effects: i(),
            scale: f!(),
            eflags: b!(),
            rendermode: i(),
            renderamt: i(),
            rendercolor: [b!(), b!(), b!()],
            renderfx: i(),
            movetype: i(),
            animtime: f!(),
            framerate: f!(),
            body: i(),
            controller: [b!(), b!(), b!(), b!()],
            blending: [b!(), b!(), 0, 0],
            mins: v!(),
            maxs: v!(),
            aiment: i(),
            owner: i(),
            friction: f!(),
            gravity: f!(),
            spectator: true,
            weaponmodel: i(),
            gaitsequence: i(),
            basevelocity: v!(),
            usehull: i(),
            startpos: v!(),
            endpos: v!(),
            impacttime: f!(),
            starttime: f!(),
            iuser4: i(),
            ..EntityState::default()
        }
    }

    /// Every field of the three entity tables sits at its original offset with its C width.
    #[test]
    fn every_layout_field_is_at_its_offset() {
        let s = distinct();
        let img = entity_image(&s);
        for name in [
            "entity_state_t",
            "entity_state_player_t",
            "custom_entity_state_t",
        ] {
            let table = layout::find(name).expect("layout");
            for &(field, at) in table.fields {
                let bytes = field_bytes(&s, field);
                assert_ne!(bytes, vec![0; bytes.len()], "{field} has a value");
                assert_eq!(img[at..at + bytes.len()], bytes, "{name} {field}");
                assert!(at + bytes.len() <= table.extent, "{name} {field}");
            }
        }
    }

    #[test]
    fn baseline_state_carries_the_baseline_fields() {
        let b = Baseline {
            number: 3,
            entity_type: EntityType::Beam,
            state: EntityState {
                modelindex: 7,
                origin: [1.0, 2.0, 3.0],
                angles: [4.0, 5.0, 6.0],
                movetype: 6,
                solid: 2,
                ..EntityState::default()
            },
            modelindex: 7,
            origin: [1.0, 2.0, 3.0],
            angles: [4.0, 5.0, 6.0],
            movetype: 6,
            solid: 2,
        };
        let s = baseline_state(&b);
        assert_eq!(s.number, 3);
        assert_eq!(s.entity_type, ENTITY_BEAM);
        assert_eq!((s.modelindex, s.movetype, s.solid), (7, 6, 2));
        assert_eq!(s.origin, [1.0, 2.0, 3.0]);
        assert_eq!(s.angles, [4.0, 5.0, 6.0]);
        assert_eq!(s.rendercolor, [0, 0, 0]);
    }
}
