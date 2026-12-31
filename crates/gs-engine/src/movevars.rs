//! The physics constants a client gets in `svc_newmovevars`.
//!
//! The values come from the cvar store (`from_cvars`).

use crate::cvars::Cvars;
use gs_hooks::surface::CvarRef;

/// `movevars_t`, without `entgravity`: it is always 1.0.
#[derive(Clone, Debug, PartialEq)]
pub struct Movevars {
    pub gravity: f32,
    pub stopspeed: f32,
    pub maxspeed: f32,
    pub spectatormaxspeed: f32,
    pub accelerate: f32,
    pub airaccelerate: f32,
    pub wateraccelerate: f32,
    pub friction: f32,
    pub edgefriction: f32,
    pub waterfriction: f32,
    pub bounce: f32,
    pub stepsize: f32,
    pub maxvelocity: f32,
    pub zmax: f32,
    pub wave_height: f32,
    pub footsteps: bool,
    pub rollangle: f32,
    pub rollspeed: f32,
    pub skycolor: [f32; 3],
    pub skyvec: [f32; 3],
    pub skyname: String,
}

impl Default for Movevars {
    fn default() -> Self {
        Self::defaults()
    }
}

impl Movevars {
    /// The movevars for the cvars in `c`. A cvar
    /// that is not registered reads as 0, as `cvar_t::value` would.
    pub fn from_cvars(c: &Cvars) -> Self {
        let f = |name: &str| c.float(CvarRef::Name(name));
        Self {
            gravity: f("sv_gravity"),
            stopspeed: f("sv_stopspeed"),
            maxspeed: f("sv_maxspeed"),
            spectatormaxspeed: f("sv_spectatormaxspeed"),
            accelerate: f("sv_accelerate"),
            airaccelerate: f("sv_airaccelerate"),
            wateraccelerate: f("sv_wateraccelerate"),
            friction: f("sv_friction"),
            edgefriction: f("edgefriction"),
            waterfriction: f("sv_waterfriction"),
            bounce: f("sv_bounce"),
            stepsize: f("sv_stepsize"),
            maxvelocity: f("sv_maxvelocity"),
            zmax: f("sv_zmax"),
            wave_height: f("sv_wateramp"),
            // qboolean footsteps = sv_footsteps.value: truncated to int.
            footsteps: f("mp_footsteps") as i32 != 0,
            rollangle: f("sv_rollangle"),
            rollspeed: f("sv_rollspeed"),
            skycolor: [f("sv_skycolor_r"), f("sv_skycolor_g"), f("sv_skycolor_b")],
            skyvec: [f("sv_skyvec_x"), f("sv_skyvec_y"), f("sv_skyvec_z")],
            skyname: c.string(CvarRef::Name("sv_skyname")).to_string(),
        }
    }

    /// The movevars for cvars at their reference defaults.
    pub fn defaults() -> Self {
        Self {
            gravity: 800.0,
            stopspeed: 100.0,
            maxspeed: 320.0,
            spectatormaxspeed: 500.0,
            accelerate: 10.0,
            airaccelerate: 10.0,
            wateraccelerate: 10.0,
            friction: 4.0,
            edgefriction: 2.0,
            waterfriction: 1.0,
            bounce: 1.0,
            stepsize: 18.0,
            maxvelocity: 2000.0,
            zmax: 4096.0,
            wave_height: 0.0,
            footsteps: true,
            rollangle: 0.0,
            rollspeed: 0.0,
            skycolor: [0.0; 3],
            skyvec: [0.0; 3],
            skyname: "desert".to_string(),
        }
    }

    /// Appends `svc_newmovevars` (svc 44) with its floats in little-endian order.
    pub fn write(&self, out: &mut Vec<u8>) {
        const SVC_NEWMOVEVARS: u8 = 44;
        out.push(SVC_NEWMOVEVARS);
        let floats = [
            self.gravity,
            self.stopspeed,
            self.maxspeed,
            self.spectatormaxspeed,
            self.accelerate,
            self.airaccelerate,
            self.wateraccelerate,
            self.friction,
            self.edgefriction,
            self.waterfriction,
            // entgravity, which SV_SetMoveVars always sets to 1.0.
            1.0,
            self.bounce,
            self.stepsize,
            self.maxvelocity,
            self.zmax,
            self.wave_height,
        ];
        for f in floats {
            out.extend_from_slice(&f.to_le_bytes());
        }
        out.push(u8::from(self.footsteps));
        for f in [self.rollangle, self.rollspeed]
            .into_iter()
            .chain(self.skycolor)
            .chain(self.skyvec)
        {
            out.extend_from_slice(&f.to_le_bytes());
        }
        // movevars_t::skyName has 32 bytes, and SV_SetMoveVars keeps the last one zero.
        let skyname = gs_proto::text::Text::raw(self.skyname.as_str());
        out.extend(skyname.iter().take(31));
        out.push(0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_sky_name_is_cut_to_its_field() {
        let movevars = Movevars {
            skyname: "s".repeat(40),
            ..Movevars::defaults()
        };
        let mut out = Vec::new();
        movevars.write(&mut out);
        assert!(out.ends_with(&[&[0; 4], "s".repeat(31).as_bytes(), &[0]].concat()));
    }

    #[test]
    fn a_sky_name_goes_out_with_the_bytes_that_are_not_utf8() {
        let movevars = Movevars {
            skyname: gs_proto::text::decode(b"sky\xcf\xff").into_owned(),
            ..Movevars::defaults()
        };
        let mut out = Vec::new();
        movevars.write(&mut out);
        assert!(out.ends_with(b"\0sky\xcf\xff\0"));
    }

    #[test]
    fn the_engine_cvars_at_their_defaults_give_the_default_movevars() {
        assert_eq!(Movevars::from_cvars(&Cvars::engine()), Movevars::defaults());
    }

    #[test]
    fn a_changed_cvar_changes_its_movevars_field() {
        let mut c = Cvars::engine();
        c.set_string(CvarRef::Name("sv_gravity"), "400");
        assert_eq!(Movevars::from_cvars(&c).gravity, 400.0);
    }

    #[test]
    fn writes_svc_newmovevars_with_the_floats_in_original_order() {
        let mut out = Vec::new();
        Movevars::defaults().write(&mut out);
        let float = |i: usize| f32::from_le_bytes(out[1 + i * 4..5 + i * 4].try_into().unwrap());
        assert_eq!(out[0], 44);
        assert_eq!(float(0), 800.0, "gravity");
        assert_eq!(float(10), 1.0, "entgravity");
        assert_eq!(float(11), 1.0, "bounce");
        assert_eq!(float(12), 18.0, "stepsize");
        assert_eq!(float(14), 4096.0, "zmax");
        let footsteps_at = 1 + 16 * 4;
        assert_eq!(out[footsteps_at], 1);
        assert_eq!(&out[footsteps_at + 1 + 8 * 4..], b"desert\0");
    }
}
