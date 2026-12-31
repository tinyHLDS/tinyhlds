//! Precache lists: models, sounds and events, indexed from 1, and generic files, indexed from 0.

use crate::decals::DecalList;
use crate::world::ModelRef;

/// `MAX_MODELS`: 9 index bits.
pub const MAX_MODELS: usize = 1 << 9;
/// `MAX_SOUNDS`: 9 index bits.
pub const MAX_SOUNDS: usize = 1 << 9;
/// The slots of `precachedGenericResourceNames` (`RESOURCE_MAX_COUNT`).
pub const MAX_GENERIC: usize = 1 << 12;
/// `MAX_QPATH`: the size of a generic file's or a resource's name, its NUL included.
pub(crate) const MAX_QPATH: usize = 64;
/// Light styles the protocol can address (`MAX_LIGHTSTYLES`).
pub const MAX_LIGHTSTYLES: usize = 1 << 6;
/// The pattern of style 0, the normal light (`LIGHTSTYLE_NORMAL`).
pub const LIGHTSTYLE_NORMAL: &str = "m";
/// `MAX_EVENTS`: event precache slots.
pub const MAX_EVENTS: usize = 256;
/// `RES_FATALIFMISSING`.
pub const RES_FATALIFMISSING: u8 = 1 << 0;

/// Why a precache call failed. The original stops the server with `Host_Error`, and `Display` is
/// the text that it gives there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PrecacheError {
    /// The list has no room left for `name`.
    Full {
        what: &'static str,
        name: String,
        max: usize,
    },
    /// Precache outside spawn: only lookups are allowed once active.
    NotLoading { what: &'static str, name: String },
    /// An empty name.
    BadName { what: &'static str, name: String },
    /// A sentence name passed as a sound.
    Sentence(String),
}

/// The `__func__` of the precache function of a list.
fn precache_function(what: &str) -> &'static str {
    match what {
        "model" => "PF_precache_model_I_internal",
        "sound" => "PF_precache_sound_I_internal",
        "generic" => "PF_precache_generic_I_internal",
        _ => "EV_Precache_internal",
    }
}

impl std::fmt::Display for PrecacheError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Full { what, name, max } => {
                let function = precache_function(what);
                let item = match *what {
                    "model" => "Model",
                    "sound" => "Sound",
                    "generic" => "Generic item",
                    _ => return write!(f, "{function}: '{name}' overflow"),
                };
                write!(
                    f,
                    "{function}: {item} '{name}' failed to precache because the item count is \
                     over the {max} limit.\nReduce the number of brush models and/or regular \
                     models in the map to correct this."
                )
            }
            Self::NotLoading { what, name } => write!(
                f,
                "{}: '{name}' Precache can only be done in spawn functions",
                precache_function(what)
            ),
            Self::BadName { what, name } => {
                write!(f, "{}: Bad string '{name}'", precache_function(what))
            }
            Self::Sentence(name) => write!(
                f,
                "PF_precache_sound_I_internal: '{name}' do not precache sentence names!"
            ),
        }
    }
}

/// One precache list. Slot 0 is the empty string, as `pr_strings` is in the original, but the
/// generic list has a file in it. A model list also keeps the collision-world entry of each slot
/// (`refs`), built as the slot is added, so the traces read it without building anything.
#[derive(Clone, Debug)]
pub struct PrecacheList {
    names: Vec<String>,
    flags: Vec<u8>,
    refs: Vec<ModelRef>,
    bounds: Vec<Option<([f32; 3], [f32; 3])>>,
    max: usize,
    what: &'static str,
}

impl PrecacheList {
    pub fn new(what: &'static str, max: usize) -> Self {
        let reserved = usize::from(what != "generic");
        Self {
            names: vec![String::new(); reserved],
            flags: vec![0; reserved],
            refs: if what == "model" {
                vec![ModelRef::Other]
            } else {
                Vec::new()
            },
            bounds: if what == "model" {
                vec![None]
            } else {
                Vec::new()
            },
            max,
            what,
        }
    }

    /// The collision-world entry of each model slot, from slot 0. Empty for a
    /// list that is not the model list.
    pub fn model_refs(&self) -> &[ModelRef] {
        &self.refs
    }

    /// Bounds loaded with each model slot. Brush model bounds stay in the BSP.
    pub fn model_bounds(&self, index: usize) -> Option<([f32; 3], [f32; 3])> {
        self.bounds.get(index).copied().flatten()
    }

    /// Name at `index`, or `None` past the end.
    pub fn name(&self, index: usize) -> Option<&str> {
        self.names.get(index).map(String::as_str)
    }

    /// Resource flags at `index`.
    pub fn flags(&self, index: usize) -> u8 {
        self.flags.get(index).copied().unwrap_or(0)
    }

    /// Number of slots in use, including an empty slot 0.
    pub fn len(&self) -> usize {
        self.names.len()
    }

    pub fn is_empty(&self) -> bool {
        self.names.is_empty()
    }

    /// The cache-order model names `Mod_Print` walks for the dedicated `mcache` command.
    pub fn names(&self) -> &[String] {
        &self.names
    }

    /// Adds `name` without the lookup: used for the world model and submodels.
    pub fn push_raw(&mut self, name: String, flags: u8) -> Result<usize, PrecacheError> {
        if self.names.len() >= self.max {
            return Err(PrecacheError::Full {
                what: self.what,
                name,
                max: self.max,
            });
        }
        let index = self.names.len();
        if self.what == "model" {
            self.refs.push(ModelRef::for_slot(index, &name));
            self.bounds.push(None);
        }
        self.names.push(name);
        self.flags.push(flags);
        Ok(index)
    }

    /// Adds `name` while loading, or returns the slot it already has (see `find`).
    pub fn precache(&mut self, name: &str, flags: u8) -> Result<usize, PrecacheError> {
        if let Some(i) = self.find(name) {
            return Ok(i);
        }
        self.push_raw(name.to_string(), flags)
    }

    pub(crate) fn set_model_bounds(&mut self, index: usize, bounds: Option<([f32; 3], [f32; 3])>) {
        if let Some(slot) = self.bounds.get_mut(index) {
            *slot = bounds;
        }
    }

    /// The type discovered by loading the bytes of a model slot.
    pub(crate) fn set_model_ref(&mut self, index: usize, model: ModelRef) {
        if let Some(slot) = self.refs.get_mut(index) {
            *slot = model;
        }
    }

    /// Index of `name`. Case counts for models only.
    pub fn find(&self, name: &str) -> Option<usize> {
        // Model names keep their case, as the key map of the engine fixes does.
        let same: fn(&str, &str) -> bool = match self.what {
            "model" => |a, b| a == b,
            _ => |a, b| a.eq_ignore_ascii_case(b),
        };
        self.names
            .iter()
            .position(|n| !n.is_empty() && same(n, name))
    }
}

/// Models are precached with a `!` prefix to mean "optional" (no fatal flag).
/// Returns the optional marker and the bare name.
pub(crate) fn split_optional(name: &str) -> (bool, &str) {
    match name.strip_prefix('!') {
        Some(rest) => (true, rest),
        None => (false, name),
    }
}

/// `char` is signed, so a name that starts with a byte over 127 counts as empty too.
fn is_empty_string(name: &str) -> bool {
    name.bytes().next().is_none_or(|b| (b as i8) < b' ' as i8)
}

/// The slot only: `Sv` loads the file of a new one.
pub fn precache_model(
    list: &mut PrecacheList,
    loading: bool,
    name: &str,
) -> Result<u32, PrecacheError> {
    if is_empty_string(name) {
        return Err(PrecacheError::BadName {
            what: list.what,
            name: name.to_string(),
        });
    }
    let (optional, bare) = split_optional(name);
    if bare.is_empty() {
        // The empty name of slot 0.
        return Ok(0);
    }
    if !loading {
        return list
            .find(bare)
            .map(|i| i as u32)
            .ok_or_else(|| PrecacheError::NotLoading {
                what: list.what,
                name: bare.to_string(),
            });
    }
    let flags = if optional { 0 } else { RES_FATALIFMISSING };
    let index = list.precache(bare, flags)?;
    Ok(index as u32)
}

/// The bounds that `Mod_LoadModel` stores for a non-brush model, from its header. The frame count
/// of a sprite is in [`crate::frames`]; a Quake model counts as one frame (ModelFrameCount). The
/// other fields are for the renderer. A corrupt file stops the original; here the map goes on,
/// which is a difference on purpose.
pub(crate) fn model_bounds(bytes: &[u8]) -> Option<([f32; 3], [f32; 3])> {
    // Mod_LoadModel picks the loader by the file's id.
    if bytes.get(0..4) == Some(b"IDSP") && bytes.get(4..8)? == 2i32.to_le_bytes() {
        // Mod_LoadSpriteModel: dsprite_t width and height.
        let width = i32::from_le_bytes(bytes.get(20..24)?.try_into().ok()?);
        let height = i32::from_le_bytes(bytes.get(24..28)?.try_into().ok()?);
        return Some((
            [
                -(width / 2) as f32,
                -(width / 2) as f32,
                -(height / 2) as f32,
            ],
            [(width / 2) as f32, (width / 2) as f32, (height / 2) as f32],
        ));
    }
    if bytes.get(0..4) == Some(b"IDPO") {
        // Mod_LoadAliasModel.
        return Some(([-16.0; 3], [16.0; 3]));
    }
    // Mod_LoadStudioModel_internal never sets mod->mins/maxs.
    None
}

pub fn precache_sound(
    list: &mut PrecacheList,
    loading: bool,
    name: &str,
) -> Result<u32, PrecacheError> {
    if is_empty_string(name) {
        return Err(PrecacheError::BadName {
            what: list.what,
            name: name.to_string(),
        });
    }
    if name.starts_with('!') {
        return Err(PrecacheError::Sentence(name.to_string()));
    }
    if !loading {
        return list
            .find(name)
            .map(|i| i as u32)
            .ok_or_else(|| PrecacheError::NotLoading {
                what: list.what,
                name: name.to_string(),
            });
    }
    list.precache(name, 0).map(|i| i as u32)
}

/// A file that is already in `sounds` or `models` gets no slot.
pub fn precache_generic(
    list: &mut PrecacheList,
    sounds: &PrecacheList,
    models: &PrecacheList,
    loading: bool,
    name: &str,
) -> Result<u32, PrecacheError> {
    if is_empty_string(name) {
        return Err(PrecacheError::BadName {
            what: list.what,
            name: name.to_string(),
        });
    }
    let name = gs_proto::text::cut(name, MAX_QPATH - 1).replace('\\', "/");
    let sound = name
        .split_at_checked("sound/".len())
        .filter(|(dir, _)| dir.eq_ignore_ascii_case("sound/"))
        .and_then(|(_, sound)| sounds.find(sound));
    if sound.is_some() || models.find(&name).is_some() {
        return Ok(0);
    }
    if !loading {
        return list
            .find(&name)
            .map(|i| i as u32)
            .ok_or(PrecacheError::NotLoading {
                what: list.what,
                name,
            });
    }
    list.precache(&name, RES_FATALIFMISSING).map(|i| i as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Mod_LoadAliasModel gives every Quake model the same box, and ModelFrameCount answers 1 for
    /// it, whatever its header says.
    #[test]
    fn a_quake_model_has_a_fixed_box_and_one_frame() {
        // mdl_t: ident, version 6, then fields that must not matter here.
        let mut file = b"IDPO\x06\0\0\0".to_vec();
        file.resize(84, 9);
        assert_eq!(model_bounds(&file), Some(([-16.0; 3], [16.0; 3])));
        assert_eq!(crate::frames::frame_count(&file), 1);
    }

    /// Every model slot gets its collision-world entry as it is precached, so the
    /// table the traces read is always the precache list, slot for slot.
    #[test]
    fn the_model_table_has_an_entry_for_every_slot() {
        let mut m = PrecacheList::new("model", MAX_MODELS);
        precache_model(&mut m, true, "maps/a.bsp").unwrap();
        m.push_raw("*2".into(), 0).unwrap();
        precache_model(&mut m, true, "models/Gun.mdl").unwrap();
        precache_model(&mut m, true, "sprites/x.spr").unwrap();
        assert_eq!(
            m.model_refs(),
            &[
                ModelRef::Other,
                ModelRef::Brush(0),
                ModelRef::Brush(2),
                ModelRef::Studio,
                ModelRef::Other,
            ]
        );
        let sounds = PrecacheList::new("sound", MAX_SOUNDS);
        assert!(sounds.model_refs().is_empty());
    }

    #[test]
    fn a_name_gets_one_slot_while_loading() {
        let mut m = PrecacheList::new("model", MAX_MODELS);
        assert_eq!(precache_model(&mut m, true, "maps/a.bsp"), Ok(1));
        assert_eq!(precache_model(&mut m, true, "models/Gun.mdl"), Ok(2));
        assert_eq!(precache_model(&mut m, true, "models/Gun.mdl"), Ok(2));
        assert_eq!(precache_model(&mut m, true, "models/gun.mdl"), Ok(3));
        assert_eq!(m.flags(1), RES_FATALIFMISSING);
        assert_eq!(m.flags(2), RES_FATALIFMISSING);
    }

    #[test]
    fn optional_models_have_no_fatal_flag() {
        let mut m = PrecacheList::new("model", MAX_MODELS);
        assert_eq!(precache_model(&mut m, true, "!models/x.mdl"), Ok(1));
        assert_eq!(m.name(1), Some("models/x.mdl"));
        assert_eq!(m.flags(1), 0);
    }

    #[test]
    fn after_spawn_only_lookups_succeed() {
        let mut m = PrecacheList::new("model", MAX_MODELS);
        precache_model(&mut m, true, "maps/a.bsp").unwrap();
        assert_eq!(precache_model(&mut m, false, "maps/a.bsp"), Ok(1));
        assert!(matches!(
            precache_model(&mut m, false, "maps/b.bsp"),
            Err(PrecacheError::NotLoading { .. })
        ));
    }

    #[test]
    fn sounds_reject_sentence_names_and_empty_names() {
        let mut s = PrecacheList::new("sound", MAX_SOUNDS);
        assert!(precache_sound(&mut s, true, "!HEV_A0").is_err());
        assert!(precache_sound(&mut s, true, "").is_err());
        assert_eq!(precache_sound(&mut s, true, "weapons/a.wav"), Ok(1));
    }

    #[test]
    fn a_full_list_is_an_error() {
        let mut s = PrecacheList::new("sound", 3);
        precache_sound(&mut s, true, "a.wav").unwrap();
        precache_sound(&mut s, true, "b.wav").unwrap();
        assert!(matches!(
            precache_sound(&mut s, true, "c.wav"),
            Err(PrecacheError::Full { max: 3, .. })
        ));
    }

    #[test]
    fn a_generic_model_name_with_another_case_is_listed() {
        let mut models = PrecacheList::new("model", MAX_MODELS);
        precache_model(&mut models, true, "models/Gun.mdl").unwrap();
        let sounds = PrecacheList::new("sound", MAX_SOUNDS);
        let mut generic = PrecacheList::new("generic", MAX_GENERIC);
        assert_eq!(
            precache_generic(&mut generic, &sounds, &models, true, "MODELS/GUN.MDL"),
            Ok(0)
        );
        assert_eq!(generic.name(0), Some("MODELS/GUN.MDL"));
    }
}

/// The event script is listed as an `EventScript` resource, sized from its file.
pub fn precache_event(
    list: &mut PrecacheList,
    loading: bool,
    name: &str,
) -> Result<u32, PrecacheError> {
    if is_empty_string(name) {
        return Err(PrecacheError::BadName {
            what: list.what,
            name: name.to_string(),
        });
    }
    if !loading {
        return list
            .find(name)
            .map(|i| i as u32)
            .ok_or_else(|| PrecacheError::NotLoading {
                what: list.what,
                name: name.to_string(),
            });
    }
    list.precache(name, RES_FATALIFMISSING).map(|i| i as u32)
}

/// The precache lists the map load fills, and what the load derives from them.
/// The sign-on state keeps them after the load, so `EngineApi` precache calls,
/// model lookups and decal and frame queries still work.
#[derive(Clone, Debug)]
pub struct Precache {
    pub models: PrecacheList,
    pub sounds: PrecacheList,
    pub generic: PrecacheList,
    pub events: PrecacheList,
    /// The decal list, filled from decals.wad at activate (`sv_decalnames`).
    pub decals: DecalList,
    /// The light style patterns by style, `MAX_LIGHTSTYLES` slots (`g_psv.lightstyles`).
    /// Style 0 is `LIGHTSTYLE_NORMAL`; the rest start empty.
    pub lightstyles: Vec<String>,
    /// `ModelFrameCount` of each model slot, by model index. An index past the end reads 1.
    pub model_frames: Vec<i32>,
}

impl Default for Precache {
    fn default() -> Self {
        Precache {
            models: PrecacheList::new("model", MAX_MODELS),
            sounds: PrecacheList::new("sound", MAX_SOUNDS),
            generic: PrecacheList::new("generic", MAX_GENERIC),
            events: PrecacheList::new("event", MAX_EVENTS),
            decals: DecalList::default(),
            lightstyles: default_lightstyles(),
            model_frames: Vec::new(),
        }
    }
}

/// Stores a light style's pattern, at most 63 bytes of it (MAX_LIGHTSTYLE_SIZE is 64).
/// Returns false for an index out of range.
pub(crate) fn store_lightstyle(styles: &mut [String], style: u8, pattern: &str) -> bool {
    let Some(slot) = styles.get_mut(usize::from(style)) else {
        return false;
    };
    slot.clear();
    slot.push_str(&gs_proto::text::cut(pattern, 63));
    true
}

/// The light style patterns at server start: `MAX_LIGHTSTYLES` slots, style 0 normal.
pub fn default_lightstyles() -> Vec<String> {
    let mut styles = vec![String::new(); MAX_LIGHTSTYLES];
    styles[0] = LIGHTSTYLE_NORMAL.to_string();
    styles
}

#[cfg(test)]
mod event_tests {
    use super::*;

    #[test]
    fn events_precache_once_and_only_while_loading() {
        let mut e = PrecacheList::new("event", MAX_EVENTS);
        assert_eq!(precache_event(&mut e, true, "events/a.sc"), Ok(1));
        assert_eq!(precache_event(&mut e, true, "EVENTS/A.sc"), Ok(1));
        assert_eq!(e.flags(1), RES_FATALIFMISSING);
        assert_eq!(precache_event(&mut e, false, "events/a.sc"), Ok(1));
        assert!(matches!(
            precache_event(&mut e, false, "events/b.sc"),
            Err(PrecacheError::NotLoading { .. })
        ));
        assert!(precache_event(&mut e, true, "").is_err());
    }

    #[test]
    fn errors_read_as_the_host_error_of_the_function() {
        let mut s = PrecacheList::new("sound", 1);
        let text = |e: PrecacheError| e.to_string();
        assert_eq!(
            precache_sound(&mut s, true, "a.wav").map_err(text),
            Err(
                "PF_precache_sound_I_internal: Sound 'a.wav' failed to precache because the \
                 item count is over the 1 limit.\nReduce the number of brush models and/or \
                 regular models in the map to correct this."
                    .to_string()
            )
        );
        assert_eq!(
            precache_sound(&mut s, true, "!HEV_A0").map_err(text),
            Err("PF_precache_sound_I_internal: '!HEV_A0' do not precache sentence names!".into())
        );
        let mut m = PrecacheList::new("model", MAX_MODELS);
        assert_eq!(
            precache_model(&mut m, false, "a.mdl").map_err(text),
            Err(
                "PF_precache_model_I_internal: 'a.mdl' Precache can only be done in spawn \
                 functions"
                    .to_string()
            )
        );
        let mut e = PrecacheList::new("event", 1);
        assert_eq!(
            precache_event(&mut e, true, "events/a.sc").map_err(text),
            Err("EV_Precache_internal: 'events/a.sc' overflow".to_string())
        );
        assert_eq!(
            precache_event(&mut e, true, "").map_err(text),
            Err("EV_Precache_internal: Bad string ''".to_string())
        );
    }
}
