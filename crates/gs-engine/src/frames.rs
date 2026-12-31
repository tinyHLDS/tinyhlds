//! Model frame counts (ModelFrames).
//!
//! The engine keeps the counts with the loaded models; this port keeps a plain list by model
//! index, filled as the models are precached.

use gs_studio::body_variations;

/// The `numframes` of a version 2 sprite header (`dsprite_t`, offset 28), or `None`
/// when the file is not an IDSP version 2 sprite.
pub fn sprite_frames(file: &[u8]) -> Option<i32> {
    if file.get(0..4)? != b"IDSP" {
        return None;
    }
    let version = i32::from_le_bytes(file.get(4..8)?.try_into().ok()?);
    if version != 2 {
        return None;
    }
    Some(i32::from_le_bytes(file.get(28..32)?.try_into().ok()?))
}

/// The frame count of one model file: a sprite's `numframes`, or a studio model's body
/// variations. Anything else, a brush model included, is 1. A count below 1 is 1.
pub fn frame_count(file: &[u8]) -> i32 {
    sprite_frames(file)
        .or_else(|| body_variations(file))
        .unwrap_or(1)
        .max(1)
}

/// Reads the counts kept with the precache list.
/// Index 0, a negative index and an index past the list read 1.
pub fn model_frames(frames: &[i32], model_index: i32) -> i32 {
    if model_index <= 0 {
        return 1;
    }
    usize::try_from(model_index)
        .ok()
        .and_then(|i| frames.get(i))
        .copied()
        .unwrap_or(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sprite(numframes: i32) -> Vec<u8> {
        let mut f = vec![0u8; 36];
        f[0..4].copy_from_slice(b"IDSP");
        f[4..8].copy_from_slice(&2i32.to_le_bytes());
        f[28..32].copy_from_slice(&numframes.to_le_bytes());
        f
    }

    /// R_StudioBodyVariations multiplies in an int.
    #[test]
    fn a_product_of_bodies_past_an_int_wraps() {
        let mut file = [0u8; 244 + 2 * 76];
        file[..4].copy_from_slice(b"IDST");
        let parts = [(4, 10), (204, 2), (208, 244), (308, 65537), (384, 65537)];
        for (at, v) in parts {
            file[at..at + 4].copy_from_slice(&i32::to_le_bytes(v));
        }
        assert_eq!(frame_count(&file), 131_073);
    }

    #[test]
    fn a_sprite_counts_its_header_frames() {
        assert_eq!(frame_count(&sprite(7)), 7);
    }

    #[test]
    fn a_sprite_with_no_frames_counts_one() {
        assert_eq!(frame_count(&sprite(0)), 1);
    }

    #[test]
    fn a_sprite_of_another_version_is_not_counted() {
        let mut f = sprite(7);
        f[4..8].copy_from_slice(&1i32.to_le_bytes());
        assert_eq!(sprite_frames(&f), None);
        assert_eq!(frame_count(&f), 1);
    }

    #[test]
    fn a_brush_model_counts_one() {
        // A BSP starts with its version, 30, not an IDSP or IDST magic.
        let mut bsp = vec![0u8; 64];
        bsp[0..4].copy_from_slice(&30i32.to_le_bytes());
        assert_eq!(frame_count(&bsp), 1);
    }

    #[test]
    fn the_list_lookup_reads_one_for_index_zero_negative_and_past_the_end() {
        let frames = [1, 7, 3];
        assert_eq!(model_frames(&frames, 1), 7);
        assert_eq!(model_frames(&frames, 2), 3);
        assert_eq!(model_frames(&frames, 0), 1);
        assert_eq!(model_frames(&frames, -4), 1);
        assert_eq!(model_frames(&frames, 3), 1);
        assert_eq!(model_frames(&[], 1), 1);
    }
}
