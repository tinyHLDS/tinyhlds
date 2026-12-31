//! The clc_fileconsistency reply to the server's consistency list. Without it
//! the server drops a spawn that follows a consistency list.

use std::fs;
use std::path::Path;

use gs_proto::bits::{BitWriter, SizeBuf, PAD, SIZEBUF_ALLOW_OVERFLOW};
use gs_proto::md5::md5;
use gs_proto::munge::com_munge;

use crate::proto::Resource;

/// clc_fileconsistency in the clc opcode table.
pub const CLC_FILECONSISTENCY: u8 = 7;
/// Index width of a consistency entry (MAX_MODEL_BITS).
const MAX_MODEL_BITS: i32 = 12;
/// Layout of rguc_reserved for a model: force type, then mins and maxs as
/// three floats each (CONSISTENCY_MINS_OFFSET, CONSISTENCY_MAXS_OFFSET).
const MINS_OFFSET: usize = 1;
const MAXS_OFFSET: usize = 13;

/// Builds the clc_fileconsistency message for the resources at `consistency`.
/// Each entry answers with the bounds the server stored in the resource's
/// reserved block, or with the first 32 bits of the file's MD5.
pub fn reply(
    resources: &[Resource],
    consistency: &[u16],
    spawncount: i32,
    game_dir: &Path,
) -> Result<Vec<u8>, String> {
    let mut buf = SizeBuf::new(vec![0u8; 16384 + PAD], 16384, 0, SIZEBUF_ALLOW_OVERFLOW);
    let mut w = BitWriter::start(&mut buf);
    for &idx in consistency {
        let res = resources
            .get(usize::from(idx))
            .ok_or_else(|| format!("consistency index {idx} is not a resource"))?;
        w.write_one_bit(1);
        w.write_bits(u32::from(idx), MAX_MODEL_BITS);
        match bounds_requirement(res, spawncount)? {
            Some((mins, maxs)) => {
                w.write_bit_data(&mins);
                w.write_bit_data(&maxs);
            }
            None => {
                let path = game_dir.join(&res.name);
                let data = fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
                let digest = md5(&data);
                w.write_bits(
                    u32::from_le_bytes([digest[0], digest[1], digest[2], digest[3]]),
                    32,
                );
            }
        }
    }
    w.write_one_bit(0);
    w.end();
    let len = buf.cursize();
    let mut body = buf.bytes().to_vec();
    com_munge(&mut body, spawncount);
    let mut out = vec![CLC_FILECONSISTENCY];
    out.extend_from_slice(&(len as u16).to_le_bytes());
    out.extend_from_slice(&body);
    Ok(out)
}

/// Mins and maxs, each as 12 raw bytes.
type Bounds = ([u8; 12], [u8; 12]);

/// The bounds the server wants for a model, as the 12 raw bytes of mins and
/// maxs. None when the resource carries no bounds (it is checked by hash).
fn bounds_requirement(res: &Resource, spawncount: i32) -> Result<Option<Bounds>, String> {
    let Some(reserved) = res.reserved else {
        return Ok(None);
    };
    if reserved.iter().all(|&b| b == 0) {
        return Ok(None);
    }
    // The server stores the requirement scrambled with its spawncount.
    let mut plain = reserved;
    gs_proto::munge::com_unmunge(&mut plain, spawncount);
    let force = plain[0];
    if force > 3 {
        return Err(format!("{}: unknown force type {force}", res.name));
    }
    let mut mins = [0u8; 12];
    let mut maxs = [0u8; 12];
    mins.copy_from_slice(&plain[MINS_OFFSET..MINS_OFFSET + 12]);
    maxs.copy_from_slice(&plain[MAXS_OFFSET..MAXS_OFFSET + 12]);
    Ok(Some((mins, maxs)))
}
