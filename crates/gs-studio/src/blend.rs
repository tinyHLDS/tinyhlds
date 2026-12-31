//! The player's pitch blend: which blend of a sequence a pitch selects, and the
//! pitch left over for the rest of the pose.

use crate::SeqDesc;

/// Returns the blend value that `pitch` selects in `seq` (0..=255 when the pitch is in the
/// range of the sequence), and the pitch that remains (0 inside the range). The C takes the
/// pitch by pointer and overwrites it; here the new pitch is returned.
pub fn player_blend(seq: &SeqDesc, pitch: f32) -> (i32, f32) {
    let pitch = f64::from(pitch);
    let start = f64::from(seq.blendstart[0]);
    let end = f64::from(seq.blendend[0]);
    let blend = f64::from(to_int(pitch * 3.0));
    if blend < start {
        return (0, (pitch - start / 3.0) as f32);
    }
    if blend <= end {
        let diff = end - start;
        if diff >= 0.1 {
            return (to_int((blend - start) * 255.0 / diff), 0.0);
        }
        return (127, 0.0);
    }
    (255, (pitch - end / 3.0) as f32)
}

/// The x87 conversion to an int: toward zero, and `i32::MIN` for a NaN or a value that
/// does not fit.
fn to_int(v: f64) -> i32 {
    if v > -2_147_483_649.0 && v < 2_147_483_648.0 {
        v as i32
    } else {
        i32::MIN
    }
}
