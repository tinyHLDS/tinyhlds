//! The spawn checksum. The client sends `spawn <spawncount> <value>`; the
//! engine compares the value with the CRC of the map it loaded every 5 s
//! (SV_CheckMapDifferences) and drops clients that differ.

use std::path::Path;

use gs_proto::crc::{crc32_init, crc32_process_buffer};
use gs_proto::munge::com_munge2;

/// Lumps in a BSP30 header (HEADER_LUMPS).
const HEADER_LUMPS: usize = 15;
/// Size of the BSP header: the version, then (offset, length) per lump.
const HEADER_SIZE: usize = 4 + HEADER_LUMPS * 8;
const BSP_VERSION: i32 = 30;
/// The entities lump is skipped; `bshift` skips lump 1 instead.
const ENTITIES_LUMP: usize = 0;
const BSHIFT_LUMP: usize = 1;

/// The raw CRC-32 of every lump of the BSP at `path` except the entities
/// lump, in lump order, starting from CRC32_Init and without the final xor.
pub fn map_crc(path: &Path, gamedir: &str) -> Result<u32, String> {
    let data = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    bsp_crc(&data, gamedir).map_err(|e| format!("{}: {e}", path.display()))
}

fn bsp_crc(data: &[u8], gamedir: &str) -> Result<u32, String> {
    if data.len() < HEADER_SIZE {
        return Err("BSP header is truncated".into());
    }
    let version = i32::from_le_bytes([data[0], data[1], data[2], data[3]]);
    if version != BSP_VERSION {
        return Err(format!("BSP version {version}, expected {BSP_VERSION}"));
    }
    let skip = if gamedir.eq_ignore_ascii_case("bshift") {
        BSHIFT_LUMP
    } else {
        ENTITIES_LUMP
    };
    let mut crc = crc32_init();
    for lump in 0..HEADER_LUMPS {
        if lump == skip {
            continue;
        }
        let at = 4 + lump * 8;
        let field = |i: usize| {
            let b = &data[at + i * 4..at + i * 4 + 4];
            i32::from_le_bytes([b[0], b[1], b[2], b[3]])
        };
        let (ofs, len) = (field(0), field(1));
        let range = usize::try_from(ofs)
            .ok()
            .zip(usize::try_from(len).ok())
            .and_then(|(o, l)| o.checked_add(l).map(|end| o..end));
        let body = range
            .and_then(|r| data.get(r))
            .ok_or_else(|| format!("lump {lump} lies outside the file"))?;
        crc = crc32_process_buffer(crc, body);
    }
    Ok(crc)
}

/// The client half of the check in SV_Spawn_f: the CRC is munged with COM_Munge2 over its
/// little-endian bytes, keyed by `(-1 - spawncount) & 0xFF`. The printed value is the signed
/// result.
pub fn spawn_value(map_crc: u32, spawncount: i32) -> i32 {
    let mut bytes = map_crc.to_le_bytes();
    com_munge2(&mut bytes, (-1 - spawncount) & 0xFF);
    i32::from_le_bytes(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use gs_proto::munge::com_unmunge2;

    /// A BSP30 file whose lumps hold the given bodies, in order.
    fn bsp(bodies: &[&[u8]]) -> Vec<u8> {
        let mut header = 30i32.to_le_bytes().to_vec();
        let mut payload = Vec::new();
        let base = HEADER_SIZE;
        for i in 0..HEADER_LUMPS {
            let body = bodies.get(i).copied().unwrap_or(&[]);
            header.extend_from_slice(&((base + payload.len()) as i32).to_le_bytes());
            header.extend_from_slice(&(body.len() as i32).to_le_bytes());
            payload.extend_from_slice(body);
        }
        header.extend_from_slice(&payload);
        header
    }

    #[test]
    fn crc_skips_entities_and_matches_the_check_vector() {
        // zlib's CRC-32 of "123456789" is 0xCBF43926; the raw form has no final xor.
        let file = bsp(&[b"ignored entities", b"", b"12345", b"6789"]);
        assert_eq!(bsp_crc(&file, "cstrike"), Ok(!0xCBF4_3926));
    }

    #[test]
    fn bshift_skips_lump_one_instead() {
        let file = bsp(&[b"", b"ignored", b"12345", b"6789"]);
        assert_eq!(bsp_crc(&file, "bshift"), Ok(!0xCBF4_3926));
        assert!(bsp_crc(&file, "cstrike").unwrap() != !0xCBF4_3926);
    }

    #[test]
    fn bad_bsp_is_an_error() {
        let mut file = bsp(&[b"", b"", b"abc"]);
        file[0] = 29;
        assert!(bsp_crc(&file, "cstrike").is_err());
        assert!(bsp_crc(&file[..10], "cstrike").is_err());
        let mut short = bsp(&[b"", b"", b"abc"]);
        short.truncate(HEADER_SIZE + 1);
        assert!(bsp_crc(&short, "cstrike").is_err());
    }

    #[test]
    fn spawn_value_round_trips_through_the_server_unmunge() {
        for spawncount in [1, 2, 77] {
            let value = spawn_value(0x1234_5678, spawncount);
            let mut bytes = value.to_le_bytes();
            com_unmunge2(&mut bytes, (-1 - spawncount) & 0xFF);
            assert_eq!(u32::from_le_bytes(bytes), 0x1234_5678);
        }
    }

    /// The original server's de_dust2.bsp, checked against the value the Xash client sent for
    /// spawncount 1. Skipped unless TINYHLDS_DE_DUST2 names the file.
    #[test]
    fn de_dust2_matches_the_xash_capture() {
        let Ok(path) = std::env::var("TINYHLDS_DE_DUST2") else {
            eprintln!("skipped: TINYHLDS_DE_DUST2 is not set");
            return;
        };
        let crc = map_crc(Path::new(&path), "cstrike").expect("read de_dust2");
        assert_eq!(crc, 0x451b_6da9);
        assert_eq!(spawn_value(crc, 1), 1_466_762_209);
    }
}
