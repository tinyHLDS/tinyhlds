//! Potentially visible and audible sets: RLE decompression and the PAS table.

use crate::bsp::Bsp;
use crate::error::BspError;

/// A nonzero byte is copied; a zero byte is followed by a count of zero bytes to write. Bytes past
/// the end of the lump count as zero. The original reads on into the file there; no row of the test
/// maps or de_dust2 does so (rows are sized by `vis_leaves`), so this only changes the result for
/// malformed input.
fn decompress(src: &[u8], out: &mut [u8]) {
    let mut i = 0;
    let mut o = 0;
    while o < out.len() && i < src.len() {
        if src[i] != 0 {
            out[o] = src[i];
            o += 1;
            i += 1;
            continue;
        }
        let count = src.get(i + 1).map_or(0, |&c| usize::from(c));
        i += 2;
        let count = count.min(out.len() - o);
        out[o..o + count].fill(0);
        o += count;
    }
    out[o..].fill(0);
}

/// Decompresses the row of `leaf` (its own `vis_offset`, or all visible when it
/// has none), `(numleafs + 7) / 8` bytes with `numleafs` from `Bsp::vis_leaves`.
/// Used by the PAS build. A `vis_offset` past the VISIBILITY lump is an error.
pub(crate) fn decompress_leaf(bsp: &Bsp, leaf: usize) -> Result<Vec<u8>, BspError> {
    let mut out = vec![0u8; bsp.vis_leaves().div_ceil(8)];
    decompress_leaf_into(bsp, leaf, &mut out)?;
    Ok(out)
}

/// `decompress_leaf` into the caller's buffer, which holds the row. Does not allocate.
/// A leaf with no visibility data reads the all-visible row (`mod_novis`, which
/// Mod_Init fills with 0xFF).
pub(crate) fn decompress_leaf_into(bsp: &Bsp, leaf: usize, out: &mut [u8]) -> Result<(), BspError> {
    match bsp.leaves.get(leaf).and_then(|l| l.vis_offset) {
        Some(ofs) => {
            let src = bsp.visdata.get(ofs..).ok_or(BspError::Vis {
                leaf,
                reason: "visofs past the VISIBILITY lump",
            })?;
            out.fill(0);
            decompress(src, out);
        }
        None => out.fill(0xFF),
    }
    Ok(())
}

/// The PVS and PAS matrices of CM_CalcPAS. Row `i` starts at `i * stride`; `stride` is the row size
/// rounded up to 4 bytes, as in the original's `gPVSRowBytes`. Bytes between `(numleafs + 7) / 8`
/// and `stride` are zero. Bit `b` of a row means leaf `b + 1`.
#[derive(Debug)]
pub(crate) struct Tables {
    pub stride: usize,
    pub pvs: Vec<u8>,
    pub pas: Vec<u8>,
}

/// Row `i` of the PAS is the leaf's PVS
/// OR-ed with the PVS of every leaf it can see. The table has `numleafs + 1`
/// rows, and CM_CalcPAS decompresses the PVS of leaf `numleafs` too, so that
/// leaf must exist in the leaf lump.
pub(crate) fn calc_pas(bsp: &Bsp) -> Result<Tables, BspError> {
    let n = bsp.vis_leaves();
    let rows = n.div_ceil(8);
    let count = n + 1;
    if count > bsp.leaves.len() {
        return Err(BspError::Ref {
            what: "leaf",
            index: n as i64,
            limit: bsp.leaves.len(),
        });
    }
    let stride = (rows + 3) & !3;

    let mut pvs = vec![0u8; count * stride];
    for leaf in 0..count {
        let row = decompress_leaf(bsp, leaf)?;
        pvs[leaf * stride..leaf * stride + rows].copy_from_slice(&row);
    }

    let mut pas = pvs.clone();
    for i in 0..count {
        for j in 0..stride {
            let bits = pvs[i * stride + j];
            if bits == 0 {
                continue;
            }
            for k in 0..8 {
                if bits & (1 << k) == 0 {
                    continue;
                }
                let index = j * 8 + k + 1;
                if index >= count {
                    continue;
                }
                for b in 0..stride {
                    pas[i * stride + b] |= pvs[index * stride + b];
                }
            }
        }
    }
    Ok(Tables { stride, pvs, pas })
}
