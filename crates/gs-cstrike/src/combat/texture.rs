//! The texture types of sound/materials.txt: the parse of TEXTURETYPE_Init and TEXTURETYPE_Find, as
//! pure functions over the bytes of the file. The once-per-process flag fTextureTypeInit belongs to
//! the caller. TEXTURETYPE_PlaySound is here too.

use gs_hooks::surface::{EngineApi, TraceResult};
use gs_proto::text::Text as _;

use crate::combat::blood;
use crate::combat::bullets::Bullet;
use crate::consts::{ATTN_NORM, FL_CLIENT};
use crate::entity::GameState;

const MAX_TEXTURES: usize = 1024;
/// The C constant is 17, NUL included, so only the first 16 bytes of a name are
/// kept and compared.
const NAME_LEN: usize = 16;
/// The longest line memfgets returns: TEXTURETYPE_Init passes sizeof(buffer) - 1 = 511, and
/// memfgets reads one byte less.
const LINE_MAX: usize = 510;
/// The texture types, the byte TEXTURETYPE_Find returns.
pub(crate) const CHAR_TEX_CONCRETE: u8 = b'C';
pub(crate) const CHAR_TEX_METAL: u8 = b'M';
pub(crate) const CHAR_TEX_GRATE: u8 = b'G';
pub(crate) const CHAR_TEX_VENT: u8 = b'V';
pub(crate) const CHAR_TEX_TILE: u8 = b'T';
pub(crate) const CHAR_TEX_COMPUTER: u8 = b'P';
pub(crate) const CHAR_TEX_WOOD: u8 = b'W';
pub(crate) const CHAR_TEX_FLESH: u8 = b'F';
/// The rest of the list, as TEXTURETYPE_PlaySound reads it.
pub(crate) const CHAR_TEX_DIRT: u8 = b'D';
pub(crate) const CHAR_TEX_SLOSH: u8 = b'S';
pub(crate) const CHAR_TEX_SNOW: u8 = b'N';
pub(crate) const CHAR_TEX_GLASS: u8 = b'Y';

/// The table of TEXTURETYPE_Init: one name and one type per entry, in file order.
#[derive(Clone)]
pub(crate) struct TextureTypes {
    names: Vec<[u8; NAME_LEN]>,
    types: Vec<u8>,
}

/// Quirks kept: a line runs up to and including '\n' in at most 510 bytes, so a
/// longer line is cut and its rest is read as the next line. The line's type is
/// its first byte, upper-cased; a line must start with a letter, not '/'. The
/// name runs to the next white space and is cut to 16 bytes; a name with no
/// white space after it (a last line with no '\n') is skipped. The table stops
/// at 1024 entries.
pub(crate) fn parse(file: &[u8]) -> TextureTypes {
    let mut table = TextureTypes {
        names: Vec::new(),
        types: Vec::new(),
    };
    let mut pos = 0;
    while table.names.len() < MAX_TEXTURES {
        let Some(line) = memfgets(file, &mut pos) else {
            break;
        };
        if let Some((kind, name)) = entry(line) {
            table.types.push(kind);
            table.names.push(name);
        }
    }
    table
}

impl TextureTypes {
    /// The type of the first entry whose first 16 bytes match `name` ignoring
    /// case (Q_strnicmp with n = 16), else CHAR_TEX_CONCRETE. A name longer than
    /// 16 bytes matches on its first 16.
    pub(crate) fn find(&self, name: &str) -> u8 {
        let name = name.raw();
        self.names
            .iter()
            .position(|entry| same_name(&name, entry))
            .map_or(CHAR_TEX_CONCRETE, |i| self.types[i])
    }
}

/// Whether the rules play texture sounds. CHalfLifeMultiplay::PlayTextureSounds returns FALSE, and
/// CS runs CHalfLifeMultiplay, so the original plays none.
const PLAY_TEXTURE_SOUNDS: bool = false;

/// The sound of a bullet or a blow on the surface `tr` hit, from `src` to its end. Returns the
/// volume of the bar the sound is heard as, fvolbar. Nothing plays and 0.0 comes back while
/// the rules play no texture sounds (PLAY_TEXTURE_SOUNDS).
pub(crate) fn play_sound(
    state: &GameState,
    eng: &mut dyn EngineApi,
    tr: &TraceResult,
    src: [f32; 3],
    end: [f32; 3],
    bullet: Bullet,
) -> f32 {
    if !PLAY_TEXTURE_SOUNDS {
        return 0.0;
    }
    texture_sound(state, eng, tr, src, end, bullet)
}

/// The body of TEXTURETYPE_PlaySound, which play_sound gates.
fn texture_sound(
    state: &GameState,
    eng: &mut dyn EngineApi,
    tr: &TraceResult,
    src: [f32; 3],
    end: [f32; 3],
    bullet: Bullet,
) -> f32 {
    let hit = tr.hit;
    // A body (a player here) is flesh whatever it is made of.
    let is_body = eng.ent(hit).is_some_and(|v| v.flags & FL_CLIENT != 0);
    let chtex = if is_body {
        CHAR_TEX_FLESH
    } else {
        texture_type(state, eng, hit, src, end)
    };

    // The sound table of the switch: the volumes, the samples and the attenuation. Each sample is
    // "player/" unless its own folder is named.
    let (mut fvol, mut fvolbar, names, fattn): (f32, f32, &[&str], f32) = match chtex {
        CHAR_TEX_METAL => (
            0.9,
            0.3,
            &["player/pl_metal1.wav", "player/pl_metal2.wav"],
            ATTN_NORM,
        ),
        CHAR_TEX_DIRT => (
            0.9,
            0.1,
            &[
                "player/pl_dirt1.wav",
                "player/pl_dirt2.wav",
                "player/pl_dirt3.wav",
            ],
            ATTN_NORM,
        ),
        CHAR_TEX_VENT => (
            0.5,
            0.3,
            &["player/pl_duct1.wav", "player/pl_duct1.wav"],
            ATTN_NORM,
        ),
        CHAR_TEX_GRATE => (
            0.9,
            0.5,
            &["player/pl_grate1.wav", "player/pl_grate4.wav"],
            ATTN_NORM,
        ),
        CHAR_TEX_TILE => (
            0.8,
            0.2,
            &[
                "player/pl_tile1.wav",
                "player/pl_tile3.wav",
                "player/pl_tile2.wav",
                "player/pl_tile4.wav",
            ],
            ATTN_NORM,
        ),
        CHAR_TEX_SLOSH => (
            0.9,
            0.0,
            &[
                "player/pl_slosh1.wav",
                "player/pl_slosh3.wav",
                "player/pl_slosh2.wav",
                "player/pl_slosh4.wav",
            ],
            ATTN_NORM,
        ),
        CHAR_TEX_SNOW => (
            0.7,
            0.4,
            &[
                "player/pl_snow1.wav",
                "player/pl_snow2.wav",
                "player/pl_snow3.wav",
                "player/pl_snow4.wav",
            ],
            ATTN_NORM,
        ),
        CHAR_TEX_WOOD => (
            0.9,
            0.2,
            &["debris/wood1.wav", "debris/wood2.wav", "debris/wood3.wav"],
            ATTN_NORM,
        ),
        CHAR_TEX_GLASS | CHAR_TEX_COMPUTER => (
            0.8,
            0.2,
            &[
                "debris/glass1.wav",
                "debris/glass2.wav",
                "debris/glass3.wav",
            ],
            ATTN_NORM,
        ),
        CHAR_TEX_FLESH => {
            // The FLESH case of the switch: a crowbar makes no flesh sound.
            if bullet == Bullet::PlayerCrowbar {
                return 0.0;
            }
            (
                1.0,
                0.2,
                &["weapons/bullet_hit1.wav", "weapons/bullet_hit2.wav"],
                1.0,
            )
        }
        // The default, CHAR_TEX_CONCRETE.
        _ => (
            0.9,
            0.6,
            &["player/pl_step1.wav", "player/pl_step2.wav"],
            ATTN_NORM,
        ),
    };

    let breakable = eng
        .ent(hit)
        .is_some_and(|v| v.classname == "func_breakable");
    if breakable {
        fvol /= 1.5;
        fvolbar /= 2.0;
    } else if chtex == CHAR_TEX_COMPUTER {
        // A spark when the bullet hit something, then a buzz sample.
        if tr.fraction != 1.0 && eng.random_long(0, 1) != 0 {
            blood::sparks(eng, tr.end_pos);
        }
        let volume = eng.random_float(0.7, 1.0) as f32;
        let sample = match eng.random_long(0, 1) {
            0 => "buttons/spark5.wav",
            _ => "buttons/spark6.wav",
        };
        eng.emit_ambient_sound(0, tr.end_pos, sample, volume, ATTN_NORM, 0, 100);
    }

    // The C argument order is unspecified; the pitch is drawn before the sample here, as GCC on x86
    // evaluates the arguments of a call right to left.
    let pitch = 96 + eng.random_long(0, 0xf);
    let sample = names[eng.random_long(0, names.len() as i32 - 1) as usize];
    eng.emit_ambient_sound(0, tr.end_pos, sample, fvol, fattn, 0, pitch);
    fvolbar
}

/// The texture type of the surface `hit` gave for the segment `src`..`end`: TRACE_TEXTURE, then the
/// prefix strip, then TEXTURETYPE_Find. CONCRETE when there is no name.
fn texture_type(
    state: &GameState,
    eng: &mut dyn EngineApi,
    hit: u16,
    src: [f32; 3],
    end: [f32; 3],
) -> u8 {
    let Some(name) = eng.trace_texture(hit, src, end) else {
        return CHAR_TEX_CONCRETE;
    };
    type_of_name(state, &name)
}

/// The texture type byte of a surface's `name`: the prefix strip, then TEXTURETYPE_Find.
/// CONCRETE when the table is not read yet.
pub(crate) fn type_of_name(state: &GameState, name: &str) -> u8 {
    // The "-" and "+" prefixes are skipped by two bytes, then "{", "!", "~" and " " by one.
    let raw = name.raw();
    let mut name = &*raw;
    if matches!(name.first(), Some(b'-' | b'+')) {
        name = name.get(2..).unwrap_or(&[]);
    }
    if matches!(name.first(), Some(b'{' | b'!' | b'~' | b' ')) {
        name = &name[1..];
    }
    // The name is copied to a buffer of 17 bytes: 16 kept.
    let name = gs_proto::text::decode(&name[..name.len().min(NAME_LEN)]);
    state
        .texture_types
        .as_ref()
        .map_or(CHAR_TEX_CONCRETE, |types| types.find(&name))
}

/// The next line of `file` from `*pos`, up to and including '\n' and at most
/// LINE_MAX bytes. `None` at the end of the file.
fn memfgets<'a>(file: &'a [u8], pos: &mut usize) -> Option<&'a [u8]> {
    if *pos >= file.len() {
        return None;
    }
    let last = file.len().min(*pos + LINE_MAX);
    let mut end = *pos;
    while end < last {
        end += 1;
        if file[end - 1] == b'\n' {
            break;
        }
    }
    let line = &file[*pos..end];
    *pos = end;
    Some(line)
}

/// One line of the TEXTURETYPE_Init loop body. The C buffer is the line followed by a NUL, so `at`
/// reads past the line as NUL.
fn entry(line: &[u8]) -> Option<(u8, [u8; NAME_LEN])> {
    let at = |k: usize| line.get(k).copied().unwrap_or(0);

    let mut i = 0;
    while at(i) != 0 && is_space(at(i)) {
        i += 1;
    }
    if at(i) == 0 {
        return None;
    }
    if at(i) == b'/' || !at(i).is_ascii_alphabetic() {
        return None;
    }
    let kind = at(i).to_ascii_uppercase();
    i += 1;

    while at(i) != 0 && is_space(at(i)) {
        i += 1;
    }
    if at(i) == 0 {
        return None;
    }
    let start = i;
    let mut end = start;
    while at(end) != 0 && !is_space(at(end)) {
        end += 1;
    }
    if at(end) == 0 {
        return None;
    }
    let end = end.min(start + NAME_LEN);
    let mut name = [0u8; NAME_LEN];
    for (n, k) in (start..end).enumerate() {
        name[n] = at(k);
    }
    Some((kind, name))
}

/// The name against a stored entry: the first 16 bytes, ignoring ASCII case,
/// and stopping where either string ends (Q_strnicmp, n = 16).
fn same_name(name: &[u8], entry: &[u8; NAME_LEN]) -> bool {
    for (k, stored) in entry.iter().enumerate() {
        let a = name.get(k).copied().unwrap_or(0).to_ascii_lowercase();
        let b = stored.to_ascii_lowercase();
        if a != b {
            return false;
        }
        if a == 0 {
            break;
        }
    }
    true
}

/// isspace in the C locale.
fn is_space(c: u8) -> bool {
    matches!(c, b' ' | b'\t' | b'\n' | 0x0B | 0x0C | b'\r')
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A materials file with a comment, blank and blank-with-spaces lines, a
    /// lower-case type, a name longer than 16 bytes, a CRLF line, a line that
    /// starts with a digit, and a last line with no '\n' and no space after its name.
    const MATERIALS: &[u8] = b"// sound/materials.txt\n\n   \n\
w  wood_plank\n\
M\tmetal_grate_long_name_here\n\
 t  tile\r\n\
1 digit line\n\
d dirt  \n\
W  last_line_no_newline";

    fn names(table: &TextureTypes) -> Vec<String> {
        table
            .names
            .iter()
            .map(|n| {
                let end = n.iter().position(|&c| c == 0).unwrap_or(NAME_LEN);
                String::from_utf8_lossy(&n[..end]).into_owned()
            })
            .collect()
    }

    /// The original TEXTURETYPE_Init and memfgets: comments, blanks, digits and a last line with no
    /// name end are skipped, types are upper-cased, CRLF ends a name, and a name is cut to 16
    /// bytes.
    #[test]
    fn parse_keeps_the_entries_of_the_c_loop() {
        let table = parse(MATERIALS);
        assert_eq!(table.types, b"WMTD");
        assert_eq!(
            names(&table),
            ["wood_plank", "metal_grate_long", "tile", "dirt"]
        );
    }

    /// The original TEXTURETYPE_Find: a case-insensitive match on the first 16 bytes, and
    /// CHAR_TEX_CONCRETE when nothing matches.
    #[test]
    fn find_matches_by_prefix_ignoring_case() {
        let table = parse(MATERIALS);
        assert_eq!(table.find("WOOD_PLANK"), b'W');
        assert_eq!(table.find("Metal_Grate_Long_suffix"), b'M');
        assert_eq!(table.find("metal_grate_lon"), b'C');
        assert_eq!(table.find("tile"), b'T');
        assert_eq!(table.find("dirt"), b'D');
        assert_eq!(table.find("last_line_no_newline"), b'C');
        assert_eq!(table.find("unknown"), b'C');
        assert_eq!(table.find(""), b'C');
    }

    /// The original TEXTURETYPE_Init: the table stops at MAX_TEXTURES.
    #[test]
    fn parse_stops_at_max_textures() {
        let file: Vec<u8> = (0..1100)
            .flat_map(|i| format!("c  t{i}\n").into_bytes())
            .collect();
        assert_eq!(parse(&file).types.len(), MAX_TEXTURES);
    }

    use crate::double::{Double, TraceBlock};

    const SRC: [f32; 3] = [0.0; 3];
    const END: [f32; 3] = [1000.0, 0.0, 0.0];

    /// The materials of a map with a metal door, a glass pane and a computer screen.
    fn materials() -> GameState {
        let mut state = GameState::default();
        state.texture_types = Some(parse(b"M metal_door\nY glass_pane\nP desk_screen\n"));
        state
    }

    /// A segment from SRC to END that entity 5 stops halfway, with the texture `texture` on its
    /// surface and the classname `classname`. The trace is the one the engine gives.
    fn struck(eng: &mut Double, texture: &str, classname: &str) -> TraceResult {
        eng.trace_blocks = vec![TraceBlock {
            end: None,
            hit: 5,
            fraction: 0.5,
            hitgroup: 0,
            normal: [-1.0, 0.0, 0.0],
            texture: Some(texture.to_string()),
        }];
        eng.ent_mut(5).expect("the surface").classname = classname.to_string();
        eng.trace_line(SRC, END, 0, None)
    }

    /// The original TEXTURETYPE_PlaySound and the METAL case: the "-0" prefix is skipped, the metal
    /// door is metal, the bar volume is 0.3, and the sound is a metal step at volume 0.9 with a
    /// pitch of 96 to 111.
    #[test]
    fn a_metal_wall_rings_and_returns_its_bar_volume() {
        let state = materials();
        let mut eng = Double::new(16);
        let tr = struck(&mut eng, "-0metal_door", "func_wall");
        let bar = texture_sound(&state, &mut eng, &tr, SRC, END, Bullet::PlayerCrowbar);
        assert_eq!(bar, 0.3);
        let sound = eng.ambient_sounds.last().expect("the texture sound");
        assert!(["player/pl_metal1.wav", "player/pl_metal2.wav"].contains(&sound.2.as_str()));
        assert_eq!((sound.3, sound.4), (0.9, ATTN_NORM));
        assert!((96..=111).contains(&sound.6));
    }

    /// The original TEXTURETYPE_PlaySound: a func_breakable's volumes are cut, the sound to 1/1.5
    /// and the bar to 1/2. Glass is the GLASS case.
    #[test]
    fn a_breakable_glass_pane_is_quieter() {
        let state = materials();
        let mut eng = Double::new(16);
        let tr = struck(&mut eng, "glass_pane", "func_breakable");
        let bar = texture_sound(&state, &mut eng, &tr, SRC, END, Bullet::Player9mm);
        assert!((bar - 0.1).abs() < 1e-6);
        let sound = eng.ambient_sounds.last().expect("the texture sound");
        assert!(sound.2.starts_with("debris/glass"));
        assert!((sound.3 - 0.8 / 1.5).abs() < 1e-6);
    }

    /// The original TEXTURETYPE_PlaySound: a computer screen gives a buzz after its spark (the
    /// spark is random, so only the last sound is checked), and its bar is the glass bar of 0.2.
    #[test]
    fn a_computer_screen_buzzes_last() {
        let state = materials();
        let mut eng = Double::new(16);
        let tr = struck(&mut eng, "desk_screen", "func_wall");
        let bar = texture_sound(&state, &mut eng, &tr, SRC, END, Bullet::Player9mm);
        assert_eq!(bar, 0.2);
        let sound = eng.ambient_sounds.last().expect("the texture sound");
        assert!(sound.2.starts_with("debris/glass"));
    }

    /// The original TEXTURETYPE_PlaySound and the FLESH case: a player is flesh, its bar is 0.2,
    /// and its sound is a bullet hit at volume 1.0 and attenuation 1.0. A crowbar makes no flesh
    /// sound and returns 0.0.
    #[test]
    fn a_player_is_flesh_and_a_crowbar_is_silent_on_it() {
        let state = materials();
        let mut eng = Double::new(16);
        let tr = struck(&mut eng, "metal_door", "player");
        eng.ent_mut(5).expect("the player").flags = FL_CLIENT;
        let bar = texture_sound(&state, &mut eng, &tr, SRC, END, Bullet::Player9mm);
        assert_eq!(bar, 0.2);
        let sound = eng.ambient_sounds.last().expect("the flesh sound");
        assert!(sound.2.starts_with("weapons/bullet_hit"));
        assert_eq!((sound.3, sound.4), (1.0, 1.0));

        let before = eng.ambient_sounds.len();
        assert_eq!(
            texture_sound(&state, &mut eng, &tr, SRC, END, Bullet::PlayerCrowbar),
            0.0
        );
        assert_eq!(eng.ambient_sounds.len(), before);
    }

    /// The original TEXTURETYPE_PlaySound: CS's rules play no texture sounds
    /// (CHalfLifeMultiplay::PlayTextureSounds), so the call returns 0.0 and plays nothing.
    #[test]
    fn the_rules_of_cs_play_no_texture_sound() {
        let state = materials();
        let mut eng = Double::new(16);
        let tr = struck(&mut eng, "metal_door", "func_wall");
        assert_eq!(
            play_sound(&state, &mut eng, &tr, SRC, END, Bullet::Player9mm),
            0.0
        );
        assert!(eng.ambient_sounds.is_empty());
    }
}
