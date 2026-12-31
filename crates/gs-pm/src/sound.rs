//! The movement's sounds: the texture types of sound/materials.txt, the texture
//! under the player, and the step, swim and water sounds, with the engine services
//! they call through `pmove` (RandomLong, PM_PlaySound, PM_TraceTexture).

use crate::exact::{x87, x87_is_negative};
use crate::{Chains, MoveVars, PlayerMove, World, MOVETYPE_FLY, PLAYER_MAXS, PLAYER_MINS};
use gs_bsp::CONTENTS_WATER;
use gs_hooks::surface::EngineApi;
pub use gs_hooks::surface::PmHost;

/// `MAX_TEXTURES`.
const MAX_TEXTURES: usize = 1024;
/// `MAX_TEXTURENAME_LENGHT`: a name keeps its first 16 chars.
const MAX_TEXTURENAME_LENGHT: usize = 17;

/// `CHAR_TEX_*`: the texture types the step sounds read.
pub const CHAR_TEX_CONCRETE: u8 = b'C';
pub const CHAR_TEX_METAL: u8 = b'M';
pub const CHAR_TEX_DIRT: u8 = b'D';
pub const CHAR_TEX_VENT: u8 = b'V';
pub const CHAR_TEX_GRATE: u8 = b'G';
pub const CHAR_TEX_TILE: u8 = b'T';
pub const CHAR_TEX_SLOSH: u8 = b'S';
pub const CHAR_TEX_SNOW: u8 = b'N';

/// `STEP_*`.
pub const STEP_CONCRETE: i32 = 0;
pub const STEP_METAL: i32 = 1;
pub const STEP_DIRT: i32 = 2;
pub const STEP_VENT: i32 = 3;
pub const STEP_GRATE: i32 = 4;
pub const STEP_TILE: i32 = 5;
pub const STEP_SLOSH: i32 = 6;
pub const STEP_WADE: i32 = 7;
pub const STEP_LADDER: i32 = 8;
pub const STEP_SNOW: i32 = 9;

/// `CHAN_BODY`.
pub const CHAN_BODY: i32 = 4;
/// `ATTN_NORM`.
pub const ATTN_NORM: f32 = 0.8;
/// `PITCH_NORM`.
pub const PITCH_NORM: i32 = 100;
/// `VOL_NORM`.
const VOL_NORM: f32 = 1.0;

/// The statics of pm_shared the sounds read: the texture table and `iSkipStep`, which every
/// player's wade steps share.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PmStatics {
    pub textures: TextureTypes,
    pub skip_step: i32,
    /// `pmove->waterlevel` and `pmove->watertype` as the last move left them. The engine's one
    /// pmove serves every player and SV_SetupPMove does not set them, so a move that ends before
    /// PM_CatagorizePosition, a stuck one, hands them on.
    pub water: (i32, i32),
    /// `pmove->onground` as the last move left it, for the same reason: SV_SetupPMove does not
    /// set it, so a stuck move hands the previous mover's ground on to SV_FinishPMove. The
    /// engine's `g_svmove` starts zeroed, on the world.
    pub onground: i32,
}

/// A host with no sounds: RandomLong returns its low bound, no texture is found,
/// and nothing is played. For the movement where the sounds do not matter.
#[derive(Clone, Debug, Default)]
pub struct Silent {
    pub statics: PmStatics,
}

impl PmHost for Silent {
    fn random_long(&mut self, low: i32, _high: i32) -> i32 {
        low
    }

    fn play_sound(&mut self, _: i32, _: &'static str, _: f32, _: f32, _: i32, _: i32) {}

    fn trace_texture(
        &self,
        _: i32,
        _: [f32; 3],
        _: [f32; 3],
    ) -> Option<std::borrow::Cow<'_, [u8]>> {
        None
    }

    fn texture_type(&mut self, name: &[u8]) -> u8 {
        self.statics.textures.find(name)
    }

    fn skip_step(&mut self) -> &mut i32 {
        &mut self.statics.skip_step
    }

    fn engine(&mut self) -> Option<&mut dyn EngineApi> {
        None
    }

    fn player(&self) -> u16 {
        0
    }
}

/// The texture names of sound/materials.txt with their types, sorted as
/// PM_SortTextures leaves them (`pm_grgszTextureName`, `pm_grgchTextureType`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TextureTypes {
    names: Vec<Vec<u8>>,
    types: Vec<u8>,
}

/// The next line of `file` from `*pos`, its '\n' kept, at most `buffer_size - 1` bytes.
fn memfgets<'a>(file: &'a [u8], pos: &mut usize, buffer_size: usize) -> Option<&'a [u8]> {
    let file_pos = *pos;
    if file_pos >= file.len() {
        return None;
    }
    let mut last = file.len();
    if file.len() - file_pos > buffer_size - 1 {
        last = file_pos + buffer_size - 1;
    }
    if file_pos >= last {
        return None;
    }
    let mut i = file_pos;
    let mut stop = false;
    while i < last && !stop {
        if file[i] == b'\n' {
            stop = true;
        }
        i += 1;
    }
    *pos = i;
    Some(&file[file_pos..i])
}

/// C `isspace` in the C locale.
fn is_space(c: u8) -> bool {
    matches!(c, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r')
}

/// `strncasecmp` over C strings: the bytes up to the first NUL, compared lowercased.
fn strnicmp(a: &[u8], b: &[u8], n: usize) -> i32 {
    for i in 0..n {
        let ca = a.get(i).copied().unwrap_or(0).to_ascii_lowercase();
        let cb = b.get(i).copied().unwrap_or(0).to_ascii_lowercase();
        if ca != cb {
            return i32::from(ca) - i32::from(cb);
        }
        if ca == 0 {
            return 0;
        }
    }
    0
}

impl TextureTypes {
    /// The table of a materials.txt `file`: each line is a type letter and a name,
    /// the name cut to 16 chars. A line that starts with '/' or a non-letter, or
    /// whose name is not followed by white space (the last line with no newline), is
    /// skipped. The table is then sorted.
    pub fn parse(file: &[u8]) -> Self {
        let mut t = Self::default();
        let mut pos = 0;
        // buffer[512], read with sizeof(buffer) - 1.
        while let Some(line) = memfgets(file, &mut pos, 511) {
            if t.names.len() >= MAX_TEXTURES {
                break;
            }
            // The buffer is a C string: it ends at the first NUL.
            let line = line.split(|&c| c == 0).next().unwrap_or(&[]);
            let at = |k: usize| line.get(k).copied().unwrap_or(0);
            let mut i = 0;
            while at(i) != 0 && is_space(at(i)) {
                i += 1;
            }
            if at(i) == 0 {
                continue;
            }
            // skip comment lines
            if at(i) == b'/' || !at(i).is_ascii_alphabetic() {
                continue;
            }
            let ty = at(i).to_ascii_uppercase();
            i += 1;
            while at(i) != 0 && is_space(at(i)) {
                i += 1;
            }
            if at(i) == 0 {
                continue;
            }
            let mut j = i;
            while at(j) != 0 && !is_space(at(j)) {
                j += 1;
            }
            if at(j) == 0 {
                continue;
            }
            let j = j.min(MAX_TEXTURENAME_LENGHT - 1 + i);
            t.names.push(line[i..j].to_vec());
            t.types.push(ty);
        }
        t.sort();
        t
    }

    /// The same exchange sort, so names equal but for case end in the same order.
    fn sort(&mut self) {
        let n = self.names.len();
        for i in 0..n {
            for j in i + 1..n {
                if strnicmp(&self.names[i], &self.names[j], usize::MAX) > 0 {
                    self.names.swap(i, j);
                    self.types.swap(i, j);
                }
            }
        }
    }

    /// The number of textures in the table.
    pub fn len(&self) -> usize {
        self.names.len()
    }

    /// Whether the table is empty (no materials.txt).
    pub fn is_empty(&self) -> bool {
        self.names.is_empty()
    }

    /// The binary search over the sorted names, case-blind on the first 16 chars;
    /// concrete when the name is not found.
    pub fn find(&self, name: &[u8]) -> u8 {
        let mut left: i32 = 0;
        let mut right: i32 = self.names.len() as i32 - 1;
        while left <= right {
            let pivot = (left + right) / 2;
            let val = strnicmp(
                name,
                &self.names[pivot as usize],
                MAX_TEXTURENAME_LENGHT - 1,
            );
            if val == 0 {
                return self.types[pivot as usize];
            } else if val > 0 {
                left = pivot + 1;
            } else {
                right = pivot - 1;
            }
        }
        CHAR_TEX_CONCRETE
    }
}

pub fn map_texture_type_step_type(ch: u8) -> i32 {
    match ch {
        CHAR_TEX_METAL => STEP_METAL,
        CHAR_TEX_DIRT => STEP_DIRT,
        CHAR_TEX_VENT => STEP_VENT,
        CHAR_TEX_GRATE => STEP_GRATE,
        CHAR_TEX_TILE => STEP_TILE,
        CHAR_TEX_SLOSH => STEP_SLOSH,
        CHAR_TEX_SNOW => STEP_SNOW,
        _ => STEP_CONCRETE,
    }
}

/// The texture 64 units under the origin on the ground physent, its prefix
/// stripped, cut to 16 chars, and its type. Concrete when none is found.
pub(crate) fn catagorize_texture_type<H: PmHost>(pm: &mut PlayerMove, host: &mut H) {
    let start = pm.origin;
    let mut end = pm.origin;
    end[2] -= 64.0;

    pm.chtexturetype = CHAR_TEX_CONCRETE;
    let Some(texture) = host.trace_texture(pm.onground, start, end) else {
        return;
    };
    let mut name = &texture[..];
    // strip leading '-0' or '+0~' or '{' or '!'
    if matches!(name.first(), Some(b'-' | b'+')) {
        name = name.get(2..).unwrap_or(&[]);
    }
    if matches!(name.first(), Some(b'{' | b'!' | b'~' | b' ')) {
        name = &name[1..];
    }
    let name = &name[..name.len().min(MAX_TEXTURENAME_LENGHT - 1)];
    let name = name.to_vec();
    pm.chtexturetype = host.texture_type(&name);
}

/// The samples of each step type, by `irand`: 0 and 1 the right foot, 2 and 3 the left, 4 the
/// tile's fifth.
fn step_samples(step: i32) -> &'static [&'static str] {
    match step {
        STEP_METAL => &[
            "player/pl_metal1.wav",
            "player/pl_metal3.wav",
            "player/pl_metal2.wav",
            "player/pl_metal4.wav",
        ],
        STEP_DIRT => &[
            "player/pl_dirt1.wav",
            "player/pl_dirt3.wav",
            "player/pl_dirt2.wav",
            "player/pl_dirt4.wav",
        ],
        STEP_VENT => &[
            "player/pl_duct1.wav",
            "player/pl_duct3.wav",
            "player/pl_duct2.wav",
            "player/pl_duct4.wav",
        ],
        STEP_GRATE => &[
            "player/pl_grate1.wav",
            "player/pl_grate3.wav",
            "player/pl_grate2.wav",
            "player/pl_grate4.wav",
        ],
        STEP_TILE => &[
            "player/pl_tile1.wav",
            "player/pl_tile3.wav",
            "player/pl_tile2.wav",
            "player/pl_tile4.wav",
            "player/pl_tile5.wav",
        ],
        STEP_SLOSH => &[
            "player/pl_slosh1.wav",
            "player/pl_slosh3.wav",
            "player/pl_slosh2.wav",
            "player/pl_slosh4.wav",
        ],
        STEP_WADE => &WADE,
        STEP_LADDER => &[
            "player/pl_ladder1.wav",
            "player/pl_ladder3.wav",
            "player/pl_ladder2.wav",
            "player/pl_ladder4.wav",
        ],
        STEP_SNOW => &[
            "player/pl_snow1.wav",
            "player/pl_snow3.wav",
            "player/pl_snow2.wav",
            "player/pl_snow4.wav",
        ],
        _ => &[
            "player/pl_step1.wav",
            "player/pl_step3.wav",
            "player/pl_step2.wav",
            "player/pl_step4.wav",
        ],
    }
}

/// The wade samples, by RandomLong(0, 3) or the wade step's `irand`.
const WADE: [&str; 4] = [
    "player/pl_wade1.wav",
    "player/pl_wade2.wav",
    "player/pl_wade3.wav",
    "player/pl_wade4.wav",
];

/// PM_PlayStepSound inside its chain.
pub(crate) fn play_step_sound<H: PmHost>(
    hooks: Chains,
    pm: &mut PlayerMove,
    mv: &MoveVars,
    host: &mut H,
    step: i32,
    fvol: f32,
) {
    match hooks {
        Some(h) if !h.pm_play_step_sound.is_empty() => {
            let player = host.player();
            h.pm_play_step_sound.dispatch(
                &mut (),
                host,
                player,
                step,
                fvol,
                |_, host, _, step, fvol| {
                    play_step_sound_port(pm, mv, &mut crate::Chained(host), step, fvol)
                },
            );
        }
        _ => play_step_sound_port(pm, mv, host, step, fvol),
    }
}

/// The foot flips, then a random pick of two samples for that foot (the tile adds a one-in-five
/// fifth). The wade skips one step in four, on a counter all players share. With mp_footsteps 0 in
/// multiplayer, the pick is drawn but nothing plays. The server always runs the functions
/// (runfuncs).
fn play_step_sound_port<H: PmHost>(
    pm: &mut PlayerMove,
    mv: &MoveVars,
    host: &mut H,
    step: i32,
    fvol: f32,
) {
    pm.i_step_left = i32::from(pm.i_step_left == 0);

    let mut irand = host.random_long(0, 1) + pm.i_step_left * 2;

    // FIXME mp_footsteps needs to be a movevar
    if pm.multiplayer && !mv.footsteps {
        return;
    }

    if step == STEP_TILE && host.random_long(0, 4) == 0 {
        irand = 4;
    }
    if step == STEP_WADE {
        let skip = host.skip_step();
        if *skip == 0 {
            *skip += 1;
            return;
        }
        let was = *skip;
        *skip += 1;
        if was == 3 {
            *skip = 0;
        }
    }

    if let Some(&sample) = step_samples(step).get(irand as usize) {
        host.play_sound(CHAN_BODY, sample, fvol, ATTN_NORM, 0, PITCH_NORM);
    }
}

/// The wade sound of a swim stroke or a water crossing: one of four, VOL_NORM.
pub(crate) fn play_wade<H: PmHost>(host: &mut H) {
    let sample = WADE[host.random_long(0, 3) as usize & 3];
    host.play_sound(CHAN_BODY, sample, VOL_NORM, ATTN_NORM, 0, PITCH_NORM);
}

/// A wade sound when the player entered or left the water this move.
pub(crate) fn play_water_sounds<H: PmHost>(pm: &PlayerMove, host: &mut H) {
    if (pm.oldwaterlevel != 0) == (pm.waterlevel != 0) {
        return;
    }
    play_wade(host);
}

/// PM_UpdateStepSound inside its chain.
pub(crate) fn update_step_sound<W: World, H: PmHost>(
    hooks: Chains,
    pm: &mut PlayerMove,
    mv: &MoveVars,
    world: &W,
    host: &mut H,
) {
    match hooks {
        Some(h) if !h.pm_update_step_sound.is_empty() => {
            let player = host.player();
            h.pm_update_step_sound
                .dispatch(&mut (), host, player, |_, host, _| {
                    update_step_sound_port(hooks, pm, mv, world, &mut crate::Chained(host))
                });
        }
        _ => update_step_sound_port(hooks, pm, mv, world, host),
    }
}

/// When the step timer has run out: a player slower than 150 waits 400 msec; one on a
/// ladder or the ground plays the step of what it stands in or on, and waits by it.
fn update_step_sound_port<W: World, H: PmHost>(
    hooks: Chains,
    pm: &mut PlayerMove,
    mv: &MoveVars,
    world: &W,
    host: &mut H,
) {
    if pm.fl_time_step_sound > 0 {
        return;
    }
    if pm.flags & crate::FL_FROZEN != 0 {
        return;
    }

    // A NaN speed is not `<= 150`.
    if !x87_is_negative!(w(150.0) - length(pm.velocity)) && !pm.velocity.iter().any(|v| v.is_nan())
    {
        pm.fl_time_step_sound = 400;
        return;
    }

    let f_ladder = pm.movetype == MOVETYPE_FLY;
    let onground = pm.onground != -1;
    if !(f_ladder || onground) {
        return;
    }

    catagorize_texture_type(pm, host);

    let height = PLAYER_MAXS[pm.usehull][2] - PLAYER_MINS[pm.usehull][2];
    let mut knee = pm.origin;
    let mut feet = pm.origin;
    knee[2] = x87!(w(pm.origin[2]) - w(0.3) * height);
    feet[2] = x87!(w(pm.origin[2]) - w(0.5) * height);

    let step;
    let mut fvol: f32;
    if f_ladder {
        step = STEP_LADDER;
        fvol = 0.35;
        pm.fl_time_step_sound = 350;
    } else if world.point_contents(knee).0 == CONTENTS_WATER {
        step = STEP_WADE;
        fvol = 0.65;
        pm.fl_time_step_sound = 600;
    } else if world.point_contents(feet).0 == CONTENTS_WATER {
        step = STEP_SLOSH;
        fvol = 0.5;
        pm.fl_time_step_sound = 300;
    } else {
        step = map_texture_type_step_type(pm.chtexturetype);
        fvol = match pm.chtexturetype {
            CHAR_TEX_DIRT => 0.55,
            CHAR_TEX_VENT => 0.7,
            _ => 0.5,
        };
        pm.fl_time_step_sound = 300;
    }

    if pm.flags & crate::FL_DUCKING != 0 || f_ladder {
        // slower step time if ducking
        pm.fl_time_step_sound += 100;
        // 35% volume if ducking
        if pm.flags & crate::FL_DUCKING != 0 && f64::from(pm.fl_duck_time) < 950.0 {
            fvol = (f64::from(fvol) * 0.35) as f32;
        }
    }

    play_step_sound(hooks, pm, mv, host, step, fvol);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The original (PM_InitTextureTypes): comments, blank lines and a name with no white space
    /// after it (the last line) are skipped, the type is upper-cased, and the name keeps 16 chars.
    /// PM_FindTextureType is case-blind and compares 16 chars; an unknown name is concrete.
    #[test]
    fn materials_parse_and_lookup_follow_the_original() {
        let file =
            b"// comment\n\n m  Floor_Metal1\nv vent0\n1bad x\nG abcdefghijklmnopqrstu\nT last";
        let t = TextureTypes::parse(file);
        assert_eq!(t.len(), 3);
        assert_eq!(t.find(b"FLOOR_METAL1"), CHAR_TEX_METAL);
        assert_eq!(t.find(b"vent0"), CHAR_TEX_VENT);
        assert_eq!(t.find(b"abcdefghijklmnopXYZ"), CHAR_TEX_GRATE);
        assert_eq!(t.find(b"last"), CHAR_TEX_CONCRETE);
        assert_eq!(t.find(b"unknown"), CHAR_TEX_CONCRETE);
    }
}
