//! CRC-32 (reflected, polynomial 0xEDB88320) and the sequence-keyed block CRC
//! used for the packet checksum byte.

/// The standard reflected CRC-32 table, built at compile time. The original table is this same
/// table (entries 1 and 255 are checked by the tests).
const TABLE: [u32; 256] = build_table();

const fn build_table() -> [u32; 256] {
    let mut table = [0u32; 256];
    let mut n = 0;
    while n < 256 {
        let mut c = n as u32;
        let mut k = 0;
        while k < 8 {
            c = if c & 1 != 0 {
                0xEDB8_8320 ^ (c >> 1)
            } else {
                c >> 1
            };
            k += 1;
        }
        table[n] = c;
        n += 1;
    }
    table
}

/// The table as bytes, little-endian, for the sequence-keyed byte lookup.
const TABLE_BYTES: [u8; 1024] = build_table_bytes();

const fn build_table_bytes() -> [u8; 1024] {
    let mut out = [0u8; 1024];
    let mut n = 0;
    while n < 256 {
        let b = TABLE[n].to_le_bytes();
        out[n * 4] = b[0];
        out[n * 4 + 1] = b[1];
        out[n * 4 + 2] = b[2];
        out[n * 4 + 3] = b[3];
        n += 1;
    }
    out
}

pub fn crc32_init() -> u32 {
    u32::MAX
}

pub fn crc32_final(crc: u32) -> u32 {
    !crc
}

/// Feeds `buf` into a running CRC.
pub fn crc32_process_buffer(mut crc: u32, buf: &[u8]) -> u32 {
    for &b in buf {
        crc = TABLE[((crc & 0xFF) ^ u32::from(b)) as usize] ^ (crc >> 8);
    }
    crc
}

/// Returns one byte: the low
/// byte of the CRC over the first 60 bytes of `base` followed by 4 bytes of
/// the table at offset `sequence % 0x3FC`.
pub fn com_block_sequence_crc_byte(base: &[u8], length: usize, sequence: i32) -> u8 {
    assert!(sequence >= 0, "COM_BlockSequenceCRCByte: sequence < 0");
    let offset = (sequence as usize) % 0x3FC;
    let length = length.min(60);

    let mut chkb = [0u8; 64];
    chkb[..length].copy_from_slice(&base[..length]);
    chkb[length..length + 4].copy_from_slice(&TABLE_BYTES[offset..offset + 4]);

    let crc = crc32_process_buffer(crc32_init(), &chkb[..length + 4]);
    crc32_final(crc) as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_matches_original_entries() {
        // PulCRCTable[1] and pulCRCTable[255].
        assert_eq!(TABLE[1], 0x7707_3096);
        assert_eq!(TABLE[255], 0x2D02_EF8D);
    }

    #[test]
    fn check_value_of_123456789() {
        let crc = crc32_final(crc32_process_buffer(crc32_init(), b"123456789"));
        assert_eq!(crc, 0xCBF4_3926);
    }

    #[test]
    fn block_crc_uses_table_bytes_for_padding() {
        let base = [7u8; 10];
        let a = com_block_sequence_crc_byte(&base, 10, 0);
        let b = com_block_sequence_crc_byte(&base, 10, 1);
        assert_ne!(a, b);
    }
}
