//! Delta encoding of entity, client and weapon state.
//!
//! A delta compares two images of a struct field by field, using the field
//! table parsed from delta.lst (see `lst`). Each field has an offset into the
//! image, a type and a bit width. The images are the i386 memory layout of the
//! engine's structs, so every field is read and written at its byte offset.
//!
//! Each function ports the original function named in its doc comment. Two x86 details are kept on
//! purpose: `d2i32` and `d2u32` reproduce the conversions gcc emits for double to integer on i386,
//! and the premultiply checks use the same bounds as the engine.
//!
//! The conditional encoder named in delta.lst (`Entity_Encode`, `Player_Encode`,
//! `Custom_Encode`) is recorded in `Delta::encoder` and is not looked up here.
//! The caller applies it through the `encode` hook of `write_delta_with`, which
//! runs where DELTA_MarkSendFields calls conditionalencode. The `header` hook
//! is the DELTA_WriteDelta callback, written before the byte count.

pub mod layout;
pub mod lst;

use crate::bits::{BitError, BitReader, BitWriter, SizeBuf};

/// Field type bits. `DT_SIGNED` is a modifier on the base type.
pub const DT_BYTE: u32 = 1 << 0;
pub const DT_SHORT: u32 = 1 << 1;
pub const DT_FLOAT: u32 = 1 << 2;
pub const DT_INTEGER: u32 = 1 << 3;
pub const DT_ANGLE: u32 = 1 << 4;
pub const DT_TIMEWINDOW_8: u32 = 1 << 5;
pub const DT_TIMEWINDOW_BIG: u32 = 1 << 6;
pub const DT_STRING: u32 = 1 << 7;
pub const DT_SIGNED: u32 = 1 << 31;

/// svc_deltadescription in the engine's svc_commands_e.
pub const SVC_DELTADESCRIPTION: u8 = 14;

/// Bytes of a `delta_description_t` image that the meta description reads:
/// fieldType, fieldName, fieldOffset, fieldSize, significant_bits, premultiply,
/// postmultiply. The flags and stats that follow are not sent.
pub const DESC_IMAGE: usize = 56;

/// One field of a delta table (the engine's `delta_description_t`).
#[derive(Debug, Clone, PartialEq)]
pub struct Field {
    /// Base type (one of the `DT_*` constants) with `DT_SIGNED` if signed.
    pub field_type: u32,
    /// Field name from delta.lst, cut to 31 bytes as the engine does.
    pub name: String,
    /// Byte offset of the field in the struct image.
    pub offset: usize,
    /// `fieldSize` from the parser. delta.lst fields always get 1.
    pub size: u16,
    pub significant_bits: i32,
    pub premultiply: f32,
    pub postmultiply: f32,
}

impl Field {
    /// The base type with the sign modifier removed.
    pub fn base(&self) -> u32 {
        self.field_type & !DT_SIGNED
    }

    pub fn is_signed(&self) -> bool {
        self.field_type & DT_SIGNED != 0
    }

    /// Bytes the field occupies in the image. Strings are the exception: they run to
    /// their NUL.
    pub fn width(&self) -> usize {
        match self.base() {
            DT_BYTE => 1,
            DT_SHORT => 2,
            _ => 4,
        }
    }
}

/// A delta table: the fields of one struct in delta.lst order.
#[derive(Debug, Clone, PartialEq)]
pub struct Delta {
    /// Table name, as in delta.lst (`clientdata_t`, `entity_state_t`, ...).
    pub name: String,
    /// Named conditional encoder from delta.lst, or empty for `none`.
    pub encoder: String,
    fields: Vec<Field>,
    /// Which fields each 32-bit word of the image holds, for `changed_fields`.
    lanes: Vec<Lane>,
    /// `lanes[first[w]..first[w + 1]]` are the lanes of word `w`.
    first: Vec<u8>,
    /// The string fields, which are not compared as bytes: the field index and its offset.
    strings: Vec<(u8, usize)>,
}

/// The bytes of one field inside one 32-bit word of the image.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Lane {
    mask: u32,
    /// The bit of the field in a field mask.
    field: u64,
}

impl Delta {
    /// Panics when there are more fields than a field mask has bits.
    pub fn new(name: String, encoder: String, fields: Vec<Field>) -> Self {
        assert!(
            fields.len() <= MASK_BITS,
            "delta table has {} fields, over {MASK_BITS}",
            fields.len()
        );
        let end = fields.iter().map(|f| f.offset + f.width()).max();
        let mut lanes = Vec::new();
        let mut first = vec![0];
        for start in (0..end.unwrap_or(0)).step_by(4) {
            for (i, f) in fields.iter().enumerate() {
                let own = f.offset..f.offset + f.width();
                let mask = (0..4)
                    .filter(|b| f.base() != DT_STRING && own.contains(&(start + b)))
                    .fold(0, |m, b| m | 0xFF << (8 * b));
                if mask != 0 && f.base() != 0 {
                    let field = 1 << i;
                    lanes.push(Lane { mask, field });
                }
            }
            first.push(lanes.len() as u8);
        }
        let strings = fields
            .iter()
            .enumerate()
            .filter(|(_, f)| f.base() == DT_STRING)
            .map(|(i, f)| (i as u8, f.offset))
            .collect();
        Delta {
            name,
            encoder,
            fields,
            lanes,
            first,
            strings,
        }
    }

    pub fn fields(&self) -> &[Field] {
        &self.fields
    }

    /// The smallest image length that holds every field. A string field needs
    /// its NUL inside the image as well; that is checked where it is read.
    pub fn min_len(&self) -> usize {
        self.fields
            .iter()
            .map(|f| f.offset + f.width())
            .max()
            .unwrap_or(0)
    }
}

/// x86 `cvttsd2si` (32-bit): NaN and out-of-range values give `i32::MIN`.
/// gcc uses this for double to int, and for double to int8/uint8/int16/uint16.
pub fn d2i32(d: f64) -> i32 {
    if d > -2_147_483_649.0 && d < 2_147_483_648.0 {
        d as i32
    } else {
        i32::MIN
    }
}

/// gcc on i386 converts double to uint32 with a 64-bit truncation and keeps
/// the low word. Out-of-range values give the low word of `i64::MIN`, which is 0.
pub fn d2u32(d: f64) -> u32 {
    let v = if (-9_223_372_036_854_775_808.0..9_223_372_036_854_775_808.0).contains(&d) {
        d as i64
    } else {
        i64::MIN
    };
    v as u32
}

fn rd_u16(b: &[u8], o: usize) -> u16 {
    u16::from_le_bytes([b[o], b[o + 1]])
}

fn rd_u32(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]])
}

fn rd_f32(b: &[u8], o: usize) -> f32 {
    f32::from_bits(rd_u32(b, o))
}

/// The string at `o`, up to its NUL. A `delta.lst` may call a number at the end of a struct a
/// string. The original then reads on behind the struct, here it ends there.
fn cstr(b: &[u8], o: usize) -> &[u8] {
    let text = &b[o..];
    let end = text.iter().position(|&c| c == 0).unwrap_or(text.len());
    &text[..end]
}

/// Q_stricmp on the bytes of two strings, for the NUL-terminated cases.
fn str_eq_ci(a: &[u8], b: &[u8]) -> bool {
    a.eq_ignore_ascii_case(b)
}

/// The string test of DELTA_MarkSendFields and DELTA_TestDelta: equal when
/// both are empty, or both non-empty and equal ignoring ASCII case.
fn strings_match(from: &[u8], to: &[u8]) -> bool {
    let (a, b) = (cstr(from, 0), cstr(to, 0));
    (a.is_empty() && b.is_empty()) || (!a.is_empty() && !b.is_empty() && str_eq_ci(a, b))
}

/// Returns the number of bits a delta
/// needs; `from` and `to` are images of the table's struct.
pub fn test_delta(from: &[u8], to: &[u8], d: &Delta) -> i32 {
    let changed = changed_fields(from, to, d);
    if changed == 0 {
        return 0;
    }
    let highest = changed.ilog2() as i32;
    let bits: i32 = set_bits(changed)
        .map(|i| {
            let f = &d.fields[i];
            match f.base() {
                DT_STRING => cstr(to, f.offset).len() as i32 * 8 + 8,
                _ => f.significant_bits,
            }
        })
        .sum();
    bits + highest / 8 * 8 + 8
}

/// The numbers of the bits that are set, from the lowest one up.
fn set_bits(mut mask: u64) -> impl Iterator<Item = usize> {
    std::iter::from_fn(move || {
        let bit = mask.trailing_zeros() as usize;
        mask &= mask.wrapping_sub(1);
        (bit < MASK_BITS).then_some(bit)
    })
}

/// The fields that differ, bit `i` for field `i`. The engine stores this in `FDT_MARK`.
/// Every field but a string is compared as its raw bytes, a time window too, so the images
/// are compared eight bytes at a time and only a difference looks at the fields.
fn changed_fields(from: &[u8], to: &[u8], d: &Delta) -> u64 {
    let mut marks = 0;
    let mut differ = |word: usize, diff: u32| {
        let Some(&[start, end]) = d.first.get(word..word + 2) else {
            return;
        };
        for lane in &d.lanes[usize::from(start)..usize::from(end)] {
            if diff & lane.mask != 0 {
                marks |= lane.field;
            }
        }
    };
    let ((a, a_tail), (b, b_tail)) = (from.as_chunks(), to.as_chunks());
    for (i, (&a, &b)) in a.iter().zip(b).enumerate() {
        let diff = u64::from_le_bytes(a) ^ u64::from_le_bytes(b);
        if diff != 0 {
            differ(2 * i, diff as u32);
            differ(2 * i + 1, (diff >> 32) as u32);
        }
    }
    if a_tail != b_tail {
        let diff = word64(a_tail) ^ word64(b_tail);
        let i = from.len() / 8;
        differ(2 * i, diff as u32);
        differ(2 * i + 1, (diff >> 32) as u32);
    }
    for &(i, at) in &d.strings {
        if !strings_match(&from[at..], &to[at..]) {
            marks |= 1 << i;
        }
    }
    marks
}

/// Fewer than eight bytes as a little-endian number, the missing ones zero.
fn word64(bytes: &[u8]) -> u64 {
    let mut all = [0; 8];
    all[..bytes.len()].copy_from_slice(bytes);
    u64::from_le_bytes(all)
}

/// DELTA_MAX_FIELDS in the original engine: a table holds at most this many fields.
pub const DELTA_MAX_FIELDS: usize = 56;

/// The field mask is 64 bits wide, so a table can never mark more fields than this.
const MASK_BITS: usize = 64;

/// true when at least one field differs
/// between `from` and `to`, the test the engine runs before a weapon slot's delta.
pub fn check_delta(from: &[u8], to: &[u8], d: &Delta) -> bool {
    changed_fields(from, to, d) != 0
}

/// The clock that a timewindow field is written against: the time now, and what is taken from
/// the field first (DELTA_SetTimeBaseOverride). A plain `f64` is `g_psv.time` and no offset.
#[derive(Clone, Copy, Debug)]
pub struct TimeBase {
    pub now: f64,
    pub offset: f64,
}

impl From<f64> for TimeBase {
    fn from(now: f64) -> Self {
        TimeBase { now, offset: 0.0 }
    }
}

/// Writes a delta with no encoder and no header. Returns the number of marked
/// fields, as the engine does. The `time` argument is `g_psv.time` for the
/// timewindow fields. See `write_delta_with` for the hooks.
pub fn write_delta(
    from: &[u8],
    to: &[u8],
    force: bool,
    d: &Delta,
    time: impl Into<TimeBase>,
    w: &mut BitWriter<'_>,
) -> i32 {
    let marks = changed_fields(from, to, d);
    write_marked(marks, to, force, d, time, w, &mut |_| {});
    marks.count_ones() as i32
}

/// The field masks of a record, bit `i` for field `i`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Marks {
    /// The fields marked before the conditional encoder ran (DELTA_GetOriginalMask).
    pub original: u64,
    /// The fields the record has (DELTA_GetMaskU64).
    pub used: u64,
}

/// when there are marked fields or `force` is set, it writes the 3-bit byte
/// count, the field mask bytes, and then the marked fields in table order.
///
/// `force_mask` is DELTA_WriteDeltaForceMask's: fields that are marked even when they are
/// the same in both images.
///
/// `encode` is the conditional encoder, applied by the caller. It gets the
/// field mask where DELTA_MarkSendFields calls conditionalencode, and may set or clear bits.
/// `header` is the DELTA_WriteDelta callback. It runs only when the engine's
/// would: when a field is marked or `force` is set, right before the byte
/// count, so its bits come first in the stream.
#[allow(clippy::too_many_arguments)]
pub fn write_delta_with(
    from: &[u8],
    to: &[u8],
    force: bool,
    force_mask: u64,
    d: &Delta,
    time: impl Into<TimeBase>,
    w: &mut BitWriter<'_>,
    encode: &mut dyn FnMut(&mut u64),
    header: &mut dyn FnMut(&mut BitWriter<'_>),
) -> Marks {
    // A mask or an encoder may come from a longer table (a custom delta.lst). As in the original,
    // marks past the last field count for nothing.
    let fields = !u64::MAX.checked_shl(d.fields.len() as u32).unwrap_or(0);
    let original = (changed_fields(from, to, d) | force_mask) & fields;
    let mut used = original;
    encode(&mut used);
    used &= fields;
    write_marked(used, to, force, d, time, w, header);
    Marks { original, used }
}

/// The part of _DELTA_WriteDelta after the marks.
fn write_marked(
    marks: u64,
    to: &[u8],
    force: bool,
    d: &Delta,
    time: impl Into<TimeBase>,
    w: &mut BitWriter<'_>,
    header: &mut dyn FnMut(&mut BitWriter<'_>),
) {
    if marks == 0 && !force {
        return;
    }
    // With no marks the byte count is 0, as upstream.
    let bytecount = marks
        .checked_ilog2()
        .map_or(0, |last| last as usize / 8 + 1);
    header(w);
    w.write_bits(bytecount as u32, 3);
    for &byte in &marks.to_le_bytes()[..bytecount] {
        w.write_bits(u32::from(byte), 8);
    }
    let time = time.into();
    for i in set_bits(marks) {
        write_field(to, &d.fields[i], time, w);
    }
}

/// The body of DELTA_WriteMarkedFields for one field.
fn write_field(to: &[u8], f: &Field, time: TimeBase, w: &mut BitWriter<'_>) {
    let o = f.offset;
    let sig = f.significant_bits;
    let pm = f64::from(f.premultiply);
    // The encoder multiplies only outside the 0.9999..1.0001 band.
    // The limits are doubles: 0.9999 and 1.0001 in delta.lst are outside.
    let encode_mul = pm < 0.9999 || pm > 1.0001;
    match f.base() {
        DT_BYTE => {
            if f.is_signed() {
                let v = (d2i32(f64::from(to[o] as i8) * pm)) as i8;
                w.write_sbits(i32::from(v), sig);
            } else {
                let v = (d2i32(f64::from(to[o]) * pm)) as u8;
                w.write_bits(u32::from(v), sig);
            }
        }
        DT_SHORT => {
            if f.is_signed() {
                let v = (d2i32(f64::from(rd_u16(to, o) as i16) * pm)) as i16;
                w.write_sbits(i32::from(v), sig);
            } else {
                let v = (d2i32(f64::from(rd_u16(to, o)) * pm)) as u16;
                w.write_bits(u32::from(v), sig);
            }
        }
        DT_FLOAT => {
            let val = f64::from(rd_f32(to, o)) * pm;
            if f.is_signed() {
                w.write_sbits(d2i32(val), sig);
            } else {
                w.write_bits(d2u32(val), sig);
            }
        }
        DT_INTEGER => {
            if f.is_signed() {
                let mut v = rd_u32(to, o) as i32;
                if encode_mul {
                    v = d2i32(f64::from(v) * pm);
                }
                w.write_sbits(v, sig);
            } else {
                let mut v = rd_u32(to, o);
                if encode_mul {
                    v = d2u32(f64::from(v) * pm);
                }
                w.write_bits(v, sig);
            }
        }
        DT_ANGLE => w.write_bit_angle(rd_f32(to, o), sig),
        DT_TIMEWINDOW_8 => {
            let f2 = f64::from(rd_f32(to, o)) - time.offset;
            let tw = d2i32(time.now * 100.0).wrapping_sub(d2i32(f2 * 100.0));
            w.write_sbits(tw, 8);
        }
        DT_TIMEWINDOW_BIG => {
            let f2 = f64::from(rd_f32(to, o)) - time.offset;
            let tw = d2i32(time.now * pm).wrapping_sub(d2i32(f2 * pm));
            w.write_sbits(tw, sig);
        }
        DT_STRING => w.write_bit_string(cstr(to, o)),
        _ => {}
    }
}

/// Error from reading a delta stream or an image it does not fit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeltaError {
    /// A string in the stream or the image ran past the image.
    Overrun,
    /// MSG_ReadBits rejected a width above 32 with its Sys_Error.
    Bits(BitError),
}

/// Applies the stream to `to`, copying
/// unsent fields from `from`. Returns the number of bits consumed, as the
/// engine does (`MSG_CurrentBit() - startbit`). `mtime0` is `g_pcl.mtime[0]`
/// for the timewindow fields.
///
/// Unlike the engine, a string that runs past the image is an error, not an
/// overrun of the buffer.
pub fn parse_delta(
    from: &[u8],
    to: &mut [u8],
    d: &Delta,
    mtime0: f64,
    r: &mut BitReader<'_>,
) -> Result<i32, DeltaError> {
    let start = r.current_bit();
    let mut mask = [0u8; 8];
    let nbytes = r.read_bits(3) as usize;
    for m in mask.iter_mut().take(nbytes) {
        *m = r.read_bits(8) as u8;
    }
    let words = [
        u32::from_le_bytes([mask[0], mask[1], mask[2], mask[3]]),
        u32::from_le_bytes([mask[4], mask[5], mask[6], mask[7]]),
    ];

    for (i, f) in d.fields.iter().enumerate() {
        let sent = words[usize::from(i > 31)] & (1u32 << (i & 0x1F)) != 0;
        if !sent {
            copy_unsent(from, to, f)?;
            continue;
        }
        parse_field(to, f, mtime0, r)?;
        if let Some(error) = r.error() {
            return Err(DeltaError::Bits(error));
        }
    }
    Ok(r.current_bit() - start)
}

/// Copies an unsent field from the old image, as DELTA_ParseDelta does.
fn copy_unsent(from: &[u8], to: &mut [u8], f: &Field) -> Result<(), DeltaError> {
    let o = f.offset;
    match f.base() {
        DT_BYTE => to[o] = from[o],
        DT_SHORT => to[o..o + 2].copy_from_slice(&from[o..o + 2]),
        DT_FLOAT | DT_INTEGER | DT_ANGLE | DT_TIMEWINDOW_8 | DT_TIMEWINDOW_BIG => {
            to[o..o + 4].copy_from_slice(&from[o..o + 4]);
        }
        DT_STRING => {
            let s = cstr_checked(from, o)?;
            if s.len() + 1 > to.len() - o {
                return Err(DeltaError::Overrun);
            }
            to[o..o + s.len()].copy_from_slice(s);
            to[o + s.len()] = 0;
        }
        _ => {}
    }
    Ok(())
}

fn cstr_checked(b: &[u8], o: usize) -> Result<&[u8], DeltaError> {
    let rest = b.get(o..).ok_or(DeltaError::Overrun)?;
    let end = rest
        .iter()
        .position(|&c| c == 0)
        .ok_or(DeltaError::Overrun)?;
    Ok(&rest[..end])
}

/// The adjustment both decoders apply: divide by premultiply outside the
/// 0.9999..1.0001 band, then multiply by postmultiply outside it.
fn unscale(d2: f64, f: &Field) -> f64 {
    let mut d2 = d2;
    if f.premultiply <= 0.9999 || f.premultiply >= 1.0001 {
        d2 /= f64::from(f.premultiply);
    }
    if f.postmultiply <= 0.9999 || f.postmultiply >= 1.0001 {
        d2 *= f64::from(f.postmultiply);
    }
    d2
}

/// The read side of DELTA_ParseDelta for one sent field.
fn parse_field(
    to: &mut [u8],
    f: &Field,
    mtime0: f64,
    r: &mut BitReader<'_>,
) -> Result<(), DeltaError> {
    let o = f.offset;
    let sig = f.significant_bits;
    let signed = f.is_signed();
    match f.base() {
        DT_BYTE => {
            let d2 = if signed {
                f64::from(r.read_sbits(sig))
            } else {
                f64::from(r.read_bits(sig))
            };
            let d2 = unscale(d2, f);
            to[o] = if signed {
                (d2i32(d2) as i8) as u8
            } else {
                d2i32(d2) as u8
            };
        }
        DT_SHORT => {
            let d2 = if signed {
                f64::from(r.read_sbits(sig))
            } else {
                f64::from(r.read_bits(sig))
            };
            let d2 = unscale(d2, f);
            let v = if signed {
                (d2i32(d2) as i16) as u16
            } else {
                d2i32(d2) as u16
            };
            to[o..o + 2].copy_from_slice(&v.to_le_bytes());
        }
        DT_FLOAT => {
            let d2 = if signed {
                f64::from(r.read_sbits(sig))
            } else {
                f64::from(r.read_bits(sig))
            };
            let d2 = unscale(d2, f);
            to[o..o + 4].copy_from_slice(&(d2 as f32).to_bits().to_le_bytes());
        }
        DT_INTEGER => {
            let d2 = if signed {
                f64::from(r.read_sbits(sig))
            } else {
                f64::from(r.read_bits(sig))
            };
            let d2 = unscale(d2, f);
            let v = if signed { d2i32(d2) as u32 } else { d2u32(d2) };
            to[o..o + 4].copy_from_slice(&v.to_le_bytes());
        }
        DT_ANGLE => {
            let a = r.read_bit_angle(sig);
            to[o..o + 4].copy_from_slice(&a.to_bits().to_le_bytes());
        }
        DT_TIMEWINDOW_8 => {
            let addt = f64::from(r.read_sbits(8));
            let t = ((mtime0 * 100.0 - addt) / 100.0) as f32;
            to[o..o + 4].copy_from_slice(&t.to_bits().to_le_bytes());
        }
        DT_TIMEWINDOW_BIG => {
            let addt = f64::from(r.read_sbits(sig));
            let pm = f64::from(f.premultiply);
            let t = if f.premultiply <= 0.9999 || f.premultiply >= 1.0001 {
                ((mtime0 * pm - addt) / pm) as f32
            } else {
                (mtime0 - addt) as f32
            };
            to[o..o + 4].copy_from_slice(&t.to_bits().to_le_bytes());
        }
        DT_STRING => {
            let mut k = o;
            loop {
                if k >= to.len() {
                    return Err(DeltaError::Overrun);
                }
                let c = r.read_bits(8) as u8;
                to[k] = c;
                if c == 0 {
                    break;
                }
                k += 1;
            }
        }
        _ => {}
    }
    Ok(())
}

/// The meta description that frames each svc_deltadescription field. It is `g_MetaDescription`.
pub fn meta_delta() -> Delta {
    let fld = |name: &str, base: u32, offset: usize, bits: i32, premult: f32| Field {
        field_type: base,
        name: name.to_string(),
        offset,
        size: 1,
        significant_bits: bits,
        premultiply: premult,
        postmultiply: 1.0,
    };
    Delta::new(
        String::new(),
        String::new(),
        vec![
            fld("fieldType", DT_INTEGER, 0, 32, 1.0),
            fld("fieldName", DT_STRING, 4, 1, 1.0),
            fld("fieldOffset", DT_INTEGER, 36, 16, 1.0),
            fld("fieldSize", DT_INTEGER, 40, 8, 1.0),
            fld("significant_bits", DT_INTEGER, 44, 8, 1.0),
            fld("premultiply", DT_FLOAT, 48, 32, 4000.0),
            fld("postmultiply", DT_FLOAT, 52, 32, 4000.0),
        ],
    )
}

/// The `delta_description_t` image of one field, as SV_WriteDeltaDescriptionsToClient
/// lays it out on i386.
pub fn description_image(f: &Field) -> [u8; DESC_IMAGE] {
    let mut img = [0u8; DESC_IMAGE];
    img[0..4].copy_from_slice(&f.field_type.to_le_bytes());
    // lossy: a field name of the program
    let name = f.name.as_bytes();
    let n = name.len().min(31);
    img[4..4 + n].copy_from_slice(&name[..n]);
    img[36..40].copy_from_slice(&(f.offset as i32).to_le_bytes());
    img[40..42].copy_from_slice(&f.size.to_le_bytes());
    img[44..48].copy_from_slice(&f.significant_bits.to_le_bytes());
    img[48..52].copy_from_slice(&f.premultiply.to_bits().to_le_bytes());
    img[52..56].copy_from_slice(&f.postmultiply.to_bits().to_le_bytes());
    img
}

/// for each table,
/// the svc byte, the table name, and then every field description as a
/// forced delta of the meta description against a zeroed image. `tables` is
/// walked in the order given.
pub fn write_svc_deltadescription(out: &mut SizeBuf, tables: &[&Delta]) {
    let meta = meta_delta();
    let nulldesc = [0u8; DESC_IMAGE];
    for t in tables {
        out.write_byte(SVC_DELTADESCRIPTION);
        // lossy: a field name of the program
        out.write_string(t.name.as_bytes());
        let mut w = BitWriter::start(out);
        w.write_bits(t.fields.len() as u32, 16);
        for f in &t.fields {
            let img = description_image(f);
            write_delta(&nulldesc, &img, true, &meta, 0.0, &mut w);
        }
        w.end();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `delta_test_struct_t`: the name, offset and type of each field.
    const FIELDS: [(&str, usize, u32); 21] = [
        ("b_00", 0x00, DT_BYTE),
        ("b_01", 0x01, DT_BYTE),
        ("s_02", 0x02, DT_SHORT),
        ("i_04", 0x04, DT_INTEGER),
        ("f_08", 0x08, DT_FLOAT),
        ("w8_0C", 0x0C, DT_TIMEWINDOW_8),
        ("b_10", 0x10, DT_BYTE),
        ("b_11", 0x11, DT_BYTE),
        ("s_12", 0x12, DT_SHORT),
        ("i_14", 0x14, DT_INTEGER),
        ("f_18", 0x18, DT_FLOAT),
        ("w8_1C", 0x1C, DT_TIMEWINDOW_8),
        ("wb_20", 0x20, DT_TIMEWINDOW_BIG),
        ("s_24", 0x24, DT_STRING),
        ("b_4D", 0x4D, DT_BYTE),
        ("i_4E", 0x4E, DT_INTEGER),
        ("b_52", 0x52, DT_BYTE),
        ("s_53", 0x53, DT_STRING),
        ("b_5C", 0x5C, DT_BYTE),
        ("i_5D", 0x5D, DT_INTEGER),
        ("b_61", 0x61, DT_BYTE),
    ];

    fn test_table() -> Delta {
        let fields = FIELDS.map(|(name, offset, field_type)| {
            let (size, significant_bits) = match name {
                "s_24" => (41, 0),
                "s_53" => (9, 0),
                _ => match field_type {
                    DT_BYTE => (1, 8),
                    DT_SHORT => (2, 16),
                    _ => (4, 32),
                },
            };
            Field {
                field_type,
                name: name.into(),
                offset,
                size,
                significant_bits,
                premultiply: 1.0,
                postmultiply: 1.0,
            }
        });
        Delta::new("delta_test_struct_t".into(), String::new(), fields.into())
    }

    /// The struct as _FillTestDelta leaves it, then `edits`: an offset and the bytes there.
    fn filled(val: u8, edits: &[(usize, &[u8])]) -> Vec<u8> {
        let mut image = vec![val; 0x62];
        (image[0x24 + 40], image[0x53 + 8]) = (0, 0);
        for window in [0x0C, 0x1C, 0x20] {
            image[window..window + 4].copy_from_slice(&f32::from(val).to_le_bytes());
        }
        for &(offset, bytes) in edits {
            image[offset..offset + bytes.len()].copy_from_slice(bytes);
        }
        image
    }

    /// _MarkAndEnsureCorrectResults: whether anything is sent, the marks and the byte count.
    fn check_marks(action: &str, from: &[u8], to: &[u8], want: u64) {
        let table = test_table();
        assert_eq!(check_delta(from, to, &table), want != 0, "{action}");
        assert_eq!(changed_fields(from, to, &table), want, "{action}");
        let mut sb = SizeBuf::new(vec![0; 512], 256, 0, 0);
        let mut w = BitWriter::start(&mut sb);
        write_delta(from, to, true, &table, 0.0, &mut w);
        w.end();
        let count = (u64::BITS - want.leading_zeros()).div_ceil(8);
        assert_eq!(BitReader::start(&sb, 0).read_bits(3), count, "{action}");
    }

    /// The mask of the fields that `names` lists with spaces between them.
    fn mask(names: &str) -> u64 {
        let bit = |name| 1 << FIELDS.iter().position(|f| f.0 == name).expect("field");
        names
            .split_whitespace()
            .map(bit)
            .fold(0, |all, one: u64| all | one)
    }

    // Test: Delta.MarkFieldsTest_Simple_Primitives
    #[test]
    fn a_changed_number_marks_its_field() {
        check_marks(
            "SimpleUnchangedAll1",
            &filled(0x71, &[]),
            &filled(0x71, &[]),
            0,
        );
        let all = (1 << FIELDS.len()) - 1;
        check_marks(
            "SimpleUnchangedAll2",
            &filled(0x71, &[]),
            &filled(0x72, &[]),
            all,
        );
        for (field, offset, width) in [
            ("b_01", 0x01, 1),
            ("b_11", 0x11, 1),
            ("s_02", 0x02, 2),
            ("s_12", 0x12, 2),
            ("i_04", 0x04, 4),
            ("i_14", 0x14, 4),
            ("f_08", 0x08, 4),
            ("f_18", 0x18, 4),
        ] {
            let to = filled(0x71, &[(offset, &[0; 4][..width])]);
            check_marks(field, &filled(0x71, &[]), &to, mask(field));
        }
    }

    /// The numbers at 0x4E and 0x5D do not start at a multiple of four, and the bytes before and
    /// after them are fields of their own.
    // Test: Delta.MarkFieldsTest_InterBlock
    #[test]
    fn a_number_across_two_words_is_told_from_its_neighbours() {
        for (number, guards, at) in [("i_4E", "b_4D b_52", 0x4E), ("i_5D", "b_5C b_61", 0x5D)] {
            let zero = &[0; 4][..];
            let sides = [(at - 1, &zero[..1]), (at + 4, &zero[..1])];
            let both = format!("{guards} {number}");
            for (action, edits, fields) in [
                ("guards", &sides[..], guards),
                ("guards_and_val", &[sides[0], sides[1], (at, zero)], &both),
                ("val", &[(at, zero)], number),
                ("val_0b", &[(at, &zero[..1])], number),
                ("val_1b", &[(at + 1, &zero[..1])], number),
                ("val_2b", &[(at + 2, &zero[..1])], number),
                ("val_3b", &[(at + 3, &zero[..1])], number),
            ] {
                check_marks(
                    action,
                    &filled(0x71, &[]),
                    &filled(0x71, edits),
                    mask(fields),
                );
            }
        }
    }

    // Test: Delta.MarkFieldsTest_Strings
    #[test]
    fn strings_differ_by_their_text_without_case() {
        for (action, from, to, fields) in [
            ("Str_empty", &b""[..], &b"\0"[..], "s_24"),
            ("Str_empty2", b"\0", b"", "s_24"),
            ("Str_both_empty_with_garbage", b"\0d", b"\0e", ""),
            ("Str_case_check", b"C", b"", ""),
        ] {
            let (from, to) = (filled(b'c', &[(0x24, from)]), filled(b'c', &[(0x24, to)]));
            check_marks(action, &from, &to, mask(fields));
        }
    }

    // Test: Delta.MarkFieldsTest_TimeWindow
    #[test]
    fn any_change_of_a_time_is_sent() {
        for (action, to, from) in [
            ("TimeWindow_Below_Precision", 0.001f32, 0.0011f32),
            ("TimeWindow_Above_Precision1", 0.1, 0.11),
            ("TimeWindow_Above_Precision2", 0.1, 0.12),
        ] {
            let from = filled(b'c', &[(0x1C, &from.to_le_bytes())]);
            let to = filled(b'c', &[(0x1C, &to.to_le_bytes())]);
            check_marks(action, &from, &to, mask("w8_1C"));
        }
    }

    /// The last 16 bits of each sum are the mask: a count and a byte.
    // Test: Delta.TestDelta_Test
    #[test]
    fn the_size_of_a_delta_is_its_mask_and_its_fields() {
        let (one, two, four) = (1f32.to_le_bytes(), 2f32.to_le_bytes(), 4f32.to_le_bytes());
        for (edits, want) in [
            (&[][..], 0),
            (
                &[(0x01, &[1][..]), (0x12, &[1, 0]), (0x08, &one)],
                8 + 16 + 32 + 16,
            ),
            (
                &[(0x18, &two), (0x20, &two), (0x24, b"TestDelta_Test\0")],
                32 + 32 + 14 * 8 + 8 + 16,
            ),
            (
                &[
                    (0x4D, &[4]),
                    (0x14, &[4, 0, 0, 0]),
                    (0x0C, &four),
                    (0x12, &[4, 0]),
                ],
                8 + 32 + 32 + 16 + 16,
            ),
        ] {
            let (from, to) = (filled(0xCC, &[]), filled(0xCC, edits));
            assert_eq!(test_delta(&from, &to, &test_table()), want, "{edits:?}");
        }
    }

    /// A table of one number at offset 0.
    fn one_number(field_type: u32, premultiply: f32) -> Delta {
        let field = Field {
            field_type,
            name: "number".into(),
            offset: 0,
            size: 4,
            significant_bits: 16,
            premultiply,
            postmultiply: 1.0,
        };
        Delta::new("one".into(), String::new(), vec![field])
    }

    /// The 16 bits that stand in the stream for `image`, after the count and the mask.
    fn sent_number(table: &Delta, image: i32) -> u32 {
        let mut sb = SizeBuf::new(vec![0; 64], 32, 0, 0);
        let mut w = BitWriter::start(&mut sb);
        let image = image.to_le_bytes();
        write_delta(&[0; 4], &image, true, table, 0.0, &mut w);
        w.end();
        let mut r = BitReader::start(&sb, 0);
        assert_eq!((r.read_bits(3), r.read_bits(8)), (1, 1));
        r.read_bits(16)
    }

    #[test]
    fn a_number_is_multiplied_and_cut_to_its_own_width_before_it_is_sent() {
        // MSG_WriteSBits sends the sign first: the lowest bit, then the 15 bits of the size.
        let negative = |size: u32| size << 1 | 1;
        for (field_type, image, premultiply, want) in [
            (DT_BYTE, 100, 2.0, 200),
            (DT_BYTE, 200, 2.0, 400 - 256),
            (DT_BYTE | DT_SIGNED, -30, 4.0, negative(120)),
            (DT_BYTE | DT_SIGNED, 100, 2.0, negative(56)),
            (DT_SHORT, 300, 8.0, 2400),
            (DT_SHORT, 60_000, 2.0, 120_000 - 65_536),
            (DT_SHORT | DT_SIGNED, -300, 8.0, negative(2400)),
            (DT_INTEGER, 300, 8.0, 2400),
            (DT_INTEGER | DT_SIGNED, -300, 8.0, negative(2400)),
            (DT_INTEGER, 10_000, 1.0, 10_000),
            (DT_INTEGER, 10_000, 0.9999, 9998),
            (DT_INTEGER | DT_SIGNED, -10_000, 1.0001, negative(10_001)),
        ] {
            let table = one_number(field_type, premultiply);
            assert_eq!(
                sent_number(&table, image),
                want,
                "{field_type:#x} {image} * {premultiply}"
            );
        }
    }

    // Where the limits count as outside
    #[test]
    fn a_received_number_is_divided_then_multiplied() {
        for (premultiply, postmultiply, want) in [
            (1.0, 1.0, 20_000),
            (0.9999, 1.0, 20_002),
            (1.0001, 1.0, 19_997),
            (1.0, 0.9999, 19_997),
            (1.0, 1.0001, 20_002),
            (8.0, 2.0, 5000),
        ] {
            let mut sb = SizeBuf::new(vec![0; 64], 32, 0, 0);
            let mut w = BitWriter::start(&mut sb);
            let plain = one_number(DT_INTEGER, 1.0);
            let image = 20_000_i32.to_le_bytes();
            write_delta(&[0; 4], &image, true, &plain, 0.0, &mut w);
            w.end();
            let mut table = one_number(DT_INTEGER, premultiply);
            table.fields[0].postmultiply = postmultiply;
            let mut to = [0; 4];
            let read = parse_delta(&[0; 4], &mut to, &table, 0.0, &mut BitReader::start(&sb, 0));
            assert_eq!(read, Ok(3 + 8 + 16));
            let at = format!("/ {premultiply} * {postmultiply}");
            assert_eq!(i32::from_le_bytes(to), want, "{at}");
        }
    }

    #[test]
    fn an_unsent_string_is_copied_and_the_bits_are_counted_from_the_start() {
        let table = test_table();
        let from = filled(0x71, &[(0x24, b"old name\0")]);
        let sent = filled(0x71, &[(0x24, b"old name\0"), (0, &[0x55])]);
        let mut sb = SizeBuf::new(vec![0; 512], 256, 0, 0);
        let mut w = BitWriter::start(&mut sb);
        w.write_bits(0, 5);
        write_delta(&from, &sent, false, &table, 0.0, &mut w);
        w.end();
        let mut r = BitReader::start(&sb, 0);
        r.read_bits(5);
        let mut to = vec![0xEE; from.len()];
        // Three bits of the count, one byte of the mask, one of the field.
        assert_eq!(parse_delta(&from, &mut to, &table, 0.0, &mut r), Ok(19));
        assert_eq!(to[0], 0x55);
        assert_eq!(&to[0x24..0x2E], b"old name\0\xEE");
        // The zero must fit too: one byte less is an error here, not a write past the image.
        let field = table.fields().iter().find(|f| f.name == "s_24");
        let mut short = vec![0; 0x24 + 8];
        assert_eq!(
            copy_unsent(&from, &mut short, field.expect("field")),
            Err(DeltaError::Overrun)
        );
    }
}
