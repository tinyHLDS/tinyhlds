//! Bit buffers, munge, CRC, MD5, the readers of text and info strings (protocol 48 wire helpers).
//!
//! The tests compare the bit, munge, CRC and MD5 code byte for byte with recorded results.

pub mod bits;
pub mod crc;
pub mod delta;
pub mod info;
pub mod md5;
pub mod msg;
pub mod munge;
pub mod netchan;
pub mod strtools;
pub mod text;
pub mod unicode;
pub mod winname;
