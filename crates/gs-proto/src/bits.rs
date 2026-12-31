//! Bit-level message buffers (protocol 48 bit stream).
//!
//! The writer and reader keep the original quirks on purpose so that the encoded bytes match the
//! engine exactly: see the notes on each method. Buffers are `SizeBuf`, the Rust form of the engine
//! `sizebuf_t`. Writes and reads use a 32-bit little-endian window, so the backing `Vec` must hold
//! at least `maxsize + PAD` bytes.

use crate::delta::d2i32;

/// Extra bytes every buffer must hold past `maxsize`; the 32-bit window reads
/// and writes can reach up to 4 bytes past the data in use.
pub const PAD: usize = 16;

/// Overflow is allowed: a write that does not fit clears the buffer instead of
/// aborting (engine `SIZEBUF_ALLOW_OVERFLOW`).
pub const SIZEBUF_ALLOW_OVERFLOW: u16 = 1;
/// Set once an overflow has happened (engine `SIZEBUF_OVERFLOWED`).
pub const SIZEBUF_OVERFLOWED: u16 = 2;

const BITTABLE: [u32; 33] = [
    0x00000001, 0x00000002, 0x00000004, 0x00000008, 0x00000010, 0x00000020, 0x00000040, 0x00000080,
    0x00000100, 0x00000200, 0x00000400, 0x00000800, 0x00001000, 0x00002000, 0x00004000, 0x00008000,
    0x00010000, 0x00020000, 0x00040000, 0x00080000, 0x00100000, 0x00200000, 0x00400000, 0x00800000,
    0x01000000, 0x02000000, 0x04000000, 0x08000000, 0x10000000, 0x20000000, 0x40000000, 0x80000000,
    0x00000000,
];

const ROWBITTABLE: [u32; 33] = [
    0x00000000, 0x00000001, 0x00000003, 0x00000007, 0x0000000F, 0x0000001F, 0x0000003F, 0x0000007F,
    0x000000FF, 0x000001FF, 0x000003FF, 0x000007FF, 0x00000FFF, 0x00001FFF, 0x00003FFF, 0x00007FFF,
    0x0000FFFF, 0x0001FFFF, 0x0003FFFF, 0x0007FFFF, 0x000FFFFF, 0x001FFFFF, 0x003FFFFF, 0x007FFFFF,
    0x00FFFFFF, 0x01FFFFFF, 0x03FFFFFF, 0x07FFFFFF, 0x0FFFFFFF, 0x1FFFFFFF, 0x3FFFFFFF, 0x7FFFFFFF,
    0xFFFFFFFF,
];

/// A checked `Sys_Error` condition from the engine's bit stream.
///
/// The original engine deliberately keeps writing for malformed MSG_WriteBits counts; only
/// MSG_ReadBits over 32 and MSG_WriteBitAngle over 22 stop the server.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BitError {
    ReadBits(i32),
    WriteBitAngle(i32),
    /// SZ_GetSpace rejected the final MSG_EndBitWriting reservation.
    GetSpace {
        length: i32,
        maxsize: usize,
        buffer_name: &'static str,
    },
}

impl BitError {
    /// The exact error text, including its trailing newline.
    pub fn message(self) -> String {
        match self {
            BitError::ReadBits(numbits) => format!("MSG_ReadBits: invalid numbits {numbits}\n"),
            BitError::WriteBitAngle(_) => {
                "MSG_WriteBitAngle: Can't write bit angle with more than 22 bits precision\n"
                    .to_owned()
            }
            BitError::GetSpace {
                length,
                maxsize: _,
                buffer_name,
            } if length < 0 => {
                format!("SZ_GetSpace: {length} negative length on {buffer_name}")
            }
            BitError::GetSpace {
                maxsize: 0,
                buffer_name,
                ..
            } => {
                format!("SZ_GetSpace: tried to write to an uninitialized sizebuf_t: {buffer_name}")
            }
            BitError::GetSpace {
                length,
                maxsize,
                buffer_name,
            } if usize::try_from(length).is_ok_and(|length| length > maxsize) => {
                format!("SZ_GetSpace: {length} is > full buffer size on {buffer_name}")
            }
            BitError::GetSpace { buffer_name, .. } => {
                format!("SZ_GetSpace: overflow without FSB_ALLOWOVERFLOW set on {buffer_name}")
            }
        }
    }
}

/// Rust form of the engine `sizebuf_t`. The default one has no memory, so nothing fits in it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SizeBuf {
    data: Vec<u8>,
    maxsize: usize,
    cursize: usize,
    flags: u16,
    buffer_name: &'static str,
}

impl SizeBuf {
    /// Wraps `data` as a buffer of `maxsize` bytes with `cursize` bytes in use.
    /// `data` must hold at least `maxsize + PAD` bytes; the bytes past the
    /// data in use are the engine's stale buffer contents and are kept.
    pub fn new(data: Vec<u8>, maxsize: usize, cursize: usize, flags: u16) -> Self {
        Self::named(data, maxsize, cursize, flags, "???")
    }

    /// Wraps a named engine `sizebuf_t`. Its name is visible in SZ_GetSpace's Sys_Error.
    pub fn named(
        data: Vec<u8>,
        maxsize: usize,
        cursize: usize,
        flags: u16,
        buffer_name: &'static str,
    ) -> Self {
        assert!(
            data.len() >= maxsize + PAD,
            "buffer needs maxsize + PAD bytes"
        );
        assert!(cursize <= maxsize, "cursize past maxsize");
        Self {
            data,
            maxsize,
            cursize,
            flags,
            buffer_name,
        }
    }

    pub fn clear(&mut self) {
        self.cursize = 0;
        self.flags &= !SIZEBUF_OVERFLOWED;
    }

    /// The bytes in use, to change what is there.
    pub fn in_use_mut(&mut self) -> &mut [u8] {
        &mut self.data[..self.cursize]
    }

    /// The bytes in use (`cursize`).
    pub fn bytes(&self) -> &[u8] {
        &self.data[..self.cursize]
    }

    /// Gives back the Vec that `new` took.
    pub fn into_data(self) -> Vec<u8> {
        self.data
    }

    /// The whole backing store, including the stale bytes past `cursize`.
    pub fn raw(&self) -> &[u8] {
        &self.data
    }

    pub fn cursize(&self) -> usize {
        self.cursize
    }

    pub fn maxsize(&self) -> usize {
        self.maxsize
    }

    pub fn flags(&self) -> u16 {
        self.flags
    }

    /// It stores into SZ_GetSpace, so the byte is written even when the buffer overflows.
    pub fn write_byte(&mut self, b: u8) {
        self.write_fixed(&[b]);
    }

    /// Checked SZ_GetSpace plus MSG_WriteByte. Callers that can turn the Sys_Error into the
    /// server's fatal path use this instead of allowing a Rust bounds panic.
    pub fn try_write_byte(&mut self, b: u8) -> Result<(), BitError> {
        self.try_write_fixed(&[b])
    }

    /// Checked SZ_GetSpace plus a scalar MSG_Write* store, which is made even after an allowed
    /// overflow cleared the buffer.
    pub fn try_write_fixed(&mut self, bytes: &[u8]) -> Result<(), BitError> {
        self.try_reserve(bytes.len())?.copy_from_slice(bytes);
        Ok(())
    }

    /// SZ_GetSpace for a caller that fills the room itself. The bytes are the buffer's old
    /// ones. `length` must not be over `maxsize`.
    pub fn try_reserve(&mut self, length: usize) -> Result<&mut [u8], BitError> {
        let at = self.try_get_space(length)?;
        Ok(&mut self.data[at..at + length])
    }

    /// Writes the bytes up to the first
    /// NUL, then one NUL byte (`strlen + 1` bytes in the engine).
    /// As in SZ_Write, nothing is written once the buffer has overflowed.
    pub fn write_string(&mut self, s: &[u8]) {
        let body = s.iter().position(|&b| b == 0).unwrap_or(s.len());
        let at = self.get_space(body + 1);
        if !self.overflowed() {
            self.data[at..at + body].copy_from_slice(&s[..body]);
            self.data[at + body] = 0;
        }
    }

    /// Checked SZ_GetSpace plus MSG_WriteString.
    pub fn try_write_string(&mut self, s: &[u8]) -> Result<(), BitError> {
        let body = s.iter().position(|&b| b == 0).unwrap_or(s.len());
        let at = self.try_get_space(body + 1)?;
        if !self.overflowed() {
            self.data[at..at + body].copy_from_slice(&s[..body]);
            self.data[at + body] = 0;
        }
        Ok(())
    }

    /// Of the two developer-only overflow lines, the owner of the server frame prints "overflow
    /// on"; nothing prints "> full buffer size". Reserves `length` bytes and returns the offset of
    /// the first one. On overflow the buffer is cleared, `SIZEBUF_OVERFLOWED` is set, and the
    /// reservation starts at 0. Fixed-size protocol writers still panic without
    /// `SIZEBUF_ALLOW_OVERFLOW`; malformed delta bit fields use the checked `BitWriter::end` path
    /// below and report the engine Sys_Error.
    fn get_space(&mut self, length: usize) -> usize {
        if self
            .cursize
            .checked_add(length)
            .is_none_or(|end| end > self.maxsize)
        {
            assert!(
                self.flags & SIZEBUF_ALLOW_OVERFLOW != 0,
                "overflow without SIZEBUF_ALLOW_OVERFLOW"
            );
            self.flags &= !SIZEBUF_OVERFLOWED;
            self.cursize = 0;
            self.flags |= SIZEBUF_OVERFLOWED;
        }
        let offset = self.cursize;
        self.cursize += length;
        offset
    }

    /// SZ_GetSpace for an engine caller that must report its Sys_Error through Rust rather than
    /// aborting the process. A buffer with SIZEBUF_ALLOW_OVERFLOW keeps SZ_GetSpace's clear and
    /// overflow flag instead; Sys_Error never returns to its caller otherwise.
    fn try_get_space(&mut self, length: usize) -> Result<usize, BitError> {
        if self.cursize.saturating_add(length) > self.maxsize {
            if self.flags & SIZEBUF_ALLOW_OVERFLOW == 0 {
                return Err(BitError::GetSpace {
                    length: i32::try_from(length).unwrap_or(i32::MAX),
                    maxsize: self.maxsize,
                    buffer_name: self.buffer_name,
                });
            }
            self.flags &= !SIZEBUF_OVERFLOWED;
            self.cursize = 0;
            self.flags |= SIZEBUF_OVERFLOWED;
        }
        let offset = self.cursize;
        self.cursize += length;
        Ok(offset)
    }

    pub fn overflowed(&self) -> bool {
        self.flags & SIZEBUF_OVERFLOWED != 0
    }

    /// Reserves room for `bytes` and fills it, unless the buffer has overflowed.
    pub fn write(&mut self, bytes: &[u8]) {
        let at = self.get_space(bytes.len());
        if !self.overflowed() {
            self.data[at..at + bytes.len()].copy_from_slice(bytes);
        }
    }

    /// The scalar MSG_Write* routines write through the pointer returned by
    /// `SZ_GetSpace`; unlike `SZ_Write`, their store is not skipped after an
    /// allowed overflow cleared the buffer.
    fn write_fixed(&mut self, bytes: &[u8]) {
        let at = self.get_space(bytes.len());
        self.data[at..at + bytes.len()].copy_from_slice(bytes);
    }

    /// Checked SZ_GetSpace plus SZ_Write.
    pub fn try_write(&mut self, bytes: &[u8]) -> Result<(), BitError> {
        let at = self.try_get_space(bytes.len())?;
        if !self.overflowed() {
            self.data[at..at + bytes.len()].copy_from_slice(bytes);
        }
        Ok(())
    }

    /// SZ_GetSpace for MSG_EndBitWriting. Unlike ordinary protocol writes, this reservation is
    /// allowed to have a malformed signed length from delta.lst and must report the Sys_Error
    /// rather than panicking.
    fn write_bit_tail(&mut self, prefix: &[u8], length: i32) -> Result<(), BitError> {
        if length < 0 {
            return Err(BitError::GetSpace {
                length,
                maxsize: self.maxsize,
                buffer_name: self.buffer_name,
            });
        }
        let length = length as usize;
        if self.cursize.saturating_add(length) > self.maxsize {
            if self.flags & SIZEBUF_ALLOW_OVERFLOW == 0 {
                return Err(BitError::GetSpace {
                    length: length as i32,
                    maxsize: self.maxsize,
                    buffer_name: self.buffer_name,
                });
            }
            self.flags &= !SIZEBUF_OVERFLOWED;
            self.cursize = 0;
            self.flags |= SIZEBUF_OVERFLOWED;
        }
        let at = self.cursize;
        self.cursize += length;
        if self.overflowed() {
            return Ok(());
        }
        let copied = prefix.len().min(length);
        self.data[at..at + copied].copy_from_slice(&prefix[..copied]);
        self.data[at + copied..at + length].fill(0);
        Ok(())
    }

    fn load(&self, at: usize) -> u32 {
        u32::from_le_bytes([
            self.data[at],
            self.data[at + 1],
            self.data[at + 2],
            self.data[at + 3],
        ])
    }
}

/// A [`BitWriter`] without its buffer, to keep between calls.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BitPending {
    pending: u64,
    cur: i32,
    error: Option<BitError>,
}

/// A [`BitReader`] without its buffer, to keep between calls.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BitCursor {
    cur: i32,
    nmsg: usize,
    in_byte: usize,
    bytes_read: usize,
    badread: bool,
    error: Option<BitError>,
}

impl BitCursor {
    /// `msg_badread` of the run.
    pub fn bad_read(&self) -> bool {
        self.badread
    }
}

/// Bit writer state: the engine's `bf_write_t` plus the buffer it writes into.
#[derive(Debug)]
pub struct BitWriter<'a> {
    buf: &'a mut SizeBuf,
    /// The low lane of the engine-fix `pendingData`. Its SSE high lane is always zero.
    pending: u64,
    /// `nCurOutputBit`: how many bits are pending.
    cur: i32,
    /// A checked failure for the engine caller.
    error: Option<BitError>,
}

impl<'a> BitWriter<'a> {
    /// Writing starts at the
    /// end of the data already in the buffer.
    pub fn start(buf: &'a mut SizeBuf) -> Self {
        Self {
            buf,
            pending: 0,
            cur: 0,
            error: None,
        }
    }

    /// The state without the buffer. [`BitWriter::resume`] goes on from it.
    pub fn suspend(self) -> BitPending {
        BitPending {
            pending: self.pending,
            cur: self.cur,
            error: self.error,
        }
    }

    pub fn resume(buf: &'a mut SizeBuf, state: BitPending) -> Self {
        let BitPending {
            pending,
            cur,
            error,
        } = state;
        Self {
            buf,
            pending,
            cur,
            error,
        }
    }

    /// Writes the bytes that are still pending. A message with no bits still gets one byte.
    /// At offsets 16..20 the native `bf_write_t` exposes its cursor; bytes after its pointer are
    /// process memory, so this safe port preserves their length but writes deterministic zeros.
    pub fn end(self) -> Option<BitError> {
        let mut bytes = [0; 20];
        bytes[..8].copy_from_slice(&self.pending.to_le_bytes());
        bytes[16..].copy_from_slice(&self.cur.to_le_bytes());
        // MSG_EndBitWriting uses signed division. A malformed negative count can
        // make its cursor nonsensical. The published SSE path's upper eight bytes are zero;
        // past the cursor it reads the native pointer and adjacent memory, which is Partial.
        let mut bytes_need = self.cur / 8;
        if self.cur % 8 != 0 || bytes_need == 0 {
            bytes_need = bytes_need.saturating_add(1);
        }
        self.error
            .or_else(|| self.buf.write_bit_tail(&bytes, bytes_need).err())
    }

    /// The pending original Sys_Error, if this bit run hit one.
    pub fn error(&self) -> Option<BitError> {
        self.error
    }

    pub fn write_one_bit(&mut self, value: i32) {
        self.write_bits(value as u32, 1);
    }

    /// Writes the low `numbits` bits
    /// of `data`, least significant bit first.
    /// Quirk: a value that does not fit in `numbits` bits is replaced by the
    /// all-ones mask, not truncated.
    #[inline]
    pub fn write_bits(&mut self, data: u32, numbits: i32) {
        if self.error.is_some() {
            return;
        }
        // The reference SSE shift has a 64-bit count. Counts outside it shift the
        // lane to zero; its low 32 bits then become the all-ones clamp mask.
        let shifted_one = if (0..64).contains(&numbits) {
            1u64 << numbits
        } else {
            0
        };
        let data = data.min((shifted_one as u32).wrapping_sub(1));
        // MSG_WBits_MaybeFlush: at most 31 bits stay, so 32 more always fit.
        if self.cur >= 32 {
            if let Err(error) = self
                .buf
                .write_bit_tail(&(self.pending as u32).to_le_bytes(), 4)
            {
                self.error = Some(error);
                return;
            }
            self.pending >>= 32;
            self.cur -= 32;
        }
        // `_mm_slli_epi64` produces zero for a count outside its 64-bit lane.
        self.pending |= u64::from(data).checked_shl(self.cur as u32).unwrap_or(0);
        self.cur = self.cur.wrapping_add(numbits);
    }

    /// Writes a sign bit and then
    /// `numbits - 1` bits of magnitude. Values out of range are clamped to the
    /// largest magnitude for `numbits` (the engine clamps, it does not wrap).
    pub fn write_sbits(&mut self, data: i32, numbits: i32) {
        let mut idata = data;

        if numbits < 32 {
            // x86 shifts the count modulo 32. This is observable for a malformed
            // delta.lst, and avoids making the engine panic on a map file.
            let shift = numbits.wrapping_sub(1) as u32 & 31;
            let mut maxnum = 1i32.wrapping_shl(shift).wrapping_sub(1);
            if data > maxnum {
                idata = maxnum;
            } else {
                maxnum = maxnum.wrapping_neg();
                if data < maxnum {
                    idata = maxnum;
                }
            }
        }

        let sigbits = i32::from(idata < 0);
        self.write_one_bit(sigbits);
        self.write_bits(idata.unsigned_abs(), numbits.wrapping_sub(1));
    }

    /// Writes the bytes up to
    /// the first NUL, then a NUL byte.
    pub fn write_bit_string(&mut self, s: &[u8]) {
        for &b in s.iter().take_while(|&&b| b != 0) {
            self.write_bits(u32::from(b), 8);
        }
        self.write_bits(0, 8);
    }

    pub fn write_bit_data(&mut self, data: &[u8]) {
        for &b in data {
            self.write_bits(u32::from(b), 8);
        }
    }

    /// More than 22 bits records the Sys_Error for the engine caller.
    pub fn write_bit_angle(&mut self, angle: f32, numbits: i32) {
        if numbits > 22 {
            self.error.get_or_insert(BitError::WriteBitAngle(numbits));
            return;
        }
        let shift = 1u32.wrapping_shl(numbits as u32 & 31);
        let mask = shift - 1;

        let d = d2i32(f64::from(shift) * (f64::from(angle) % 360.0)) / 360;
        let d = (d as u32) & mask;

        self.write_bits(d, numbits);
    }

    /// Quirk: the fraction is taken from `(int)f * 8`, not from the fractional
    /// part of `f`, so the fraction bits are always 0 for a whole-number `f`
    /// and the fractional part of `f` is dropped. Only the integer part is
    /// sent.
    pub fn write_bit_coord(&mut self, f: f32) {
        let signbit = i32::from(f <= -0.125);
        let intval = (f as i32).wrapping_abs();
        let fractval = ((f as i32).wrapping_mul(8)).wrapping_abs() & 7;

        self.write_one_bit(intval);
        self.write_one_bit(fractval);

        if intval != 0 || fractval != 0 {
            self.write_one_bit(signbit);
            if intval != 0 {
                self.write_bits(intval as u32, 12);
            }
            if fractval != 0 {
                self.write_bits(fractval as u32, 3);
            }
        }
    }

    pub fn write_bit_vec3(&mut self, fa: [f32; 3]) {
        let xflag = i32::from(fa[0] <= -0.125 || fa[0] >= 0.125);
        let yflag = i32::from(fa[1] <= -0.125 || fa[1] >= 0.125);
        let zflag = i32::from(fa[2] <= -0.125 || fa[2] >= 0.125);

        self.write_one_bit(xflag);
        self.write_one_bit(yflag);
        self.write_one_bit(zflag);

        if xflag != 0 {
            self.write_bit_coord(fa[0]);
        }
        if yflag != 0 {
            self.write_bit_coord(fa[1]);
        }
        if zflag != 0 {
            self.write_bit_coord(fa[2]);
        }
    }
}

/// Reader state at the end of a bit-read run (MSG_EndBitReading).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReadEnd {
    /// Byte offset just past the bits read; the engine's `msg_readcount`.
    pub readcount: usize,
    /// True if any read ran past the end of the data.
    pub badread: bool,
}

/// Bit reader state: the engine's `bf_read_t` plus the global `msg_badread`.
#[derive(Debug)]
pub struct BitReader<'a> {
    buf: &'a SizeBuf,
    cur: i32,
    nmsg: usize,
    in_byte: usize,
    bytes_read: usize,
    badread: bool,
    /// A checked MSG_ReadBits failure for the engine caller.
    error: Option<BitError>,
}

impl<'a> BitReader<'a> {
    /// `readcount` is the
    /// engine's `msg_readcount` (the byte offset to start at).
    pub fn start(buf: &'a SizeBuf, readcount: usize) -> Self {
        // A malformed caller must not turn the original global cursor into a Rust out-of-bounds
        // window. Normal protocol input takes the exact branch below; an invalid start is already a
        // A bad read.
        let in_byte = readcount.min(buf.cursize);
        Self {
            buf,
            cur: 0,
            nmsg: in_byte.saturating_add(1),
            in_byte,
            bytes_read: 0,
            badread: readcount.saturating_add(1) > buf.cursize,
            error: None,
        }
    }

    /// The state without the buffer. [`BitReader::resume`] goes on from it.
    pub fn suspend(&self) -> BitCursor {
        BitCursor {
            cur: self.cur,
            nmsg: self.nmsg,
            in_byte: self.in_byte,
            bytes_read: self.bytes_read,
            badread: self.badread,
            error: self.error,
        }
    }

    /// `buf` must hold the same bytes as the one `state` came from.
    pub fn resume(buf: &'a SizeBuf, state: BitCursor) -> Self {
        let BitCursor {
            cur,
            nmsg,
            in_byte,
            bytes_read,
            badread,
            error,
        } = state;
        Self {
            buf,
            cur,
            nmsg,
            in_byte,
            bytes_read,
            badread,
            error,
        }
    }

    pub fn end(self) -> ReadEnd {
        ReadEnd {
            readcount: self.nmsg,
            badread: self.badread || self.nmsg > self.buf.cursize,
        }
    }

    /// The engine's `msg_badread`: set once a read ran past the message end.
    /// Every later read returns 1, so a loop that waits for an end marker
    /// must check this to stop.
    pub fn bad_read(&self) -> bool {
        self.badread
    }

    /// The pending original Sys_Error, if a read requested more than 32 bits.
    pub fn error(&self) -> Option<BitError> {
        self.error
    }

    /// the bit position in the stream
    /// (`nCurInputBit + 8 * nBytesRead`).
    pub fn current_bit(&self) -> i32 {
        self.cur + 8 * self.bytes_read as i32
    }

    /// Returns 0 or 1. After a bad
    /// read every call returns 1.
    pub fn read_one_bit(&mut self) -> i32 {
        if self.badread {
            return 1;
        }
        if self.cur >= 8 {
            self.nmsg += 1;
            self.cur = 0;
            self.bytes_read = self.bytes_read.wrapping_add(1);
            self.in_byte = self.in_byte.wrapping_add(1);
        }
        if self.nmsg <= self.buf.cursize {
            let value = (u32::from(self.buf.data[self.in_byte]) & BITTABLE[self.cur as usize]) != 0;
            self.cur += 1;
            i32::from(value)
        } else {
            self.badread = true;
            1
        }
    }

    /// Reads `numbits` bits, least
    /// significant first, as one 32-bit window.
    /// After a bad read it returns 1.
    pub fn read_bits(&mut self, numbits: i32) -> u32 {
        if numbits > 32 {
            self.error.get_or_insert(BitError::ReadBits(numbits));
            return 1;
        }
        // Negative counts take the original's second read branch, rather than indexing before
        // ROWBITTABLE. Their exact x86 result has no reference fixture, so make that hostile client
        // input a normal bad read rather than indexing outside Rust memory.
        if numbits < 0 {
            self.badread = true;
            return 1;
        }
        if self.badread {
            return 1;
        }
        if self.cur >= 8 {
            self.nmsg += 1;
            self.bytes_read = self.bytes_read.wrapping_add(1);
            self.in_byte = self.in_byte.wrapping_add(1);
            self.cur = 0;
        }

        let total = (self.cur + numbits) as u32;
        let bits = total & 7;
        let mut result;

        if total <= 32 {
            let cur = self.cur as u32;
            result = (self.buf.load(self.in_byte) >> cur) & ROWBITTABLE[numbits as usize];

            let mut bytes = (total >> 3) as usize;
            if bits != 0 {
                self.cur = bits as i32;
            } else {
                // Reading no bits at the start of a byte steps back to the end of the last one.
                self.cur = 8;
                bytes = bytes.wrapping_sub(1);
            }
            self.in_byte = self.in_byte.wrapping_add(bytes);
            self.nmsg = self.nmsg.wrapping_add(bytes);
            self.bytes_read = self.bytes_read.wrapping_add(bytes);
        } else {
            let cur = self.cur as u32;
            result = ((self.buf.load(self.in_byte + 4) & ROWBITTABLE[bits as usize]) << (32 - cur))
                | (self.buf.load(self.in_byte) >> cur);
            self.cur = bits as i32;
            self.in_byte += 4;
            self.nmsg += 4;
            self.bytes_read += 4;
        }

        if self.nmsg > self.buf.cursize {
            result = 1;
            self.badread = true;
        }
        result
    }

    /// Reads like `read_bits` but
    /// restores the position afterwards. The engine does not restore
    /// `msg_badread` either, and neither does this port.
    pub fn peek_bits(&mut self, numbits: i32) -> u32 {
        let saved = (self.cur, self.nmsg, self.in_byte, self.bytes_read);
        let r = self.read_bits(numbits);
        (self.cur, self.nmsg, self.in_byte, self.bytes_read) = saved;
        r
    }

    pub fn read_sbits(&mut self, numbits: i32) -> i32 {
        let sign = self.read_one_bit();
        let mut result = self.read_bits(numbits.wrapping_sub(1)) as i32;
        if sign != 0 {
            result = result.wrapping_neg();
        }
        result
    }

    /// Reads bytes until a zero
    /// byte. Quirk: the engine loops forever on a bad read (every read returns
    /// 1, which never terminates). Tinyhlds stops at the bad read and returns
    /// what it has, so it cannot hang. Callers should check `ReadEnd::badread`.
    pub fn read_bit_string(&mut self) -> Vec<u8> {
        let mut out = Vec::new();
        loop {
            let c = self.read_bits(8) as u8;
            if self.badread || c == 0 {
                break;
            }
            out.push(c);
        }
        out
    }

    /// Returns `len` bytes.
    pub fn read_bit_data(&mut self, len: usize) -> Vec<u8> {
        (0..len).map(|_| self.read_bits(8) as u8).collect()
    }

    pub fn read_bit_angle(&mut self, numbits: i32) -> f32 {
        let shift = 1i32.wrapping_shl(numbits as u32 & 31);
        let v = f64::from(self.read_bits(numbits)) * (360.0 / f64::from(shift));
        v as f32
    }

    pub fn read_bit_coord(&mut self) -> f32 {
        let mut value = 0f32;

        let mut intval = self.read_one_bit();
        let mut fractval = self.read_one_bit();

        if intval != 0 || fractval != 0 {
            let signbit = self.read_one_bit();

            if intval != 0 {
                intval = self.read_bits(12) as i32;
            }
            if fractval != 0 {
                fractval = self.read_bits(3) as i32;
            }

            value = (f64::from(fractval) / 8.0 + f64::from(intval)) as f32;

            if signbit != 0 {
                value = -value;
            }
        }

        value
    }

    /// Components whose flag
    /// is clear are left as they were in `fa`.
    pub fn read_bit_vec3(&mut self, fa: &mut [f32; 3]) {
        let xflag = self.read_one_bit();
        let yflag = self.read_one_bit();
        let zflag = self.read_one_bit();

        if xflag != 0 {
            fa[0] = self.read_bit_coord();
        }
        if yflag != 0 {
            fa[1] = self.read_bit_coord();
        }
        if zflag != 0 {
            fa[2] = self.read_bit_coord();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// MSG_ReadBits with no bits: at the start, inside a byte, and after the last byte, where it is
    /// no bad read.
    #[test]
    fn no_bits_are_read_and_written_anywhere() {
        let mut sb = SizeBuf::new(vec![0; 2 + PAD], 2, 0, 0);
        let mut w = BitWriter::start(&mut sb);
        for (data, bits) in [(7, 0), (5, 3), (7, 0), (0x155, 13), (7, 0)] {
            w.write_bits(data, bits);
        }
        w.end();
        assert_eq!(sb.cursize(), 2);
        let mut r = BitReader::start(&sb, 0);
        let mut at = Vec::new();
        for (data, bits) in [(0, 0), (5, 3), (0, 0), (0x155, 13), (0, 0), (0, 0)] {
            assert_eq!(r.read_bits(bits), data);
            at.push(r.current_bit());
        }
        assert_eq!(at, [0, 3, 3, 16, 16, 16]);
        let end = r.end();
        assert_eq!((end.readcount, end.badread), (2, false));
    }

    // Test: MSG.BitsWritingReading
    #[test]
    fn numbers_of_any_width_come_back() {
        let (ff1, ff2, ff3) = ((1 << 31) - 1, (1 << 9) - 1, 0xFFFF_FFFF);
        let (a, b, c) = (5, 0xEFEF, 0x7AAE_AEAE);
        for numbers in [
            &[(ff1, 31), (ff2, 9)][..],
            &[(ff2, 9), (ff1, 31)],
            &[(ff2, 9), (ff3, 32), (ff1, 31)],
            &[(c, 31)],
            &[(a, 7), (b, 16), (c, 31)],
            &[(a, 7), (b, 16), (c, 31), (a, 7), (b, 16), (c, 31)],
        ] {
            let mut sb = buf(1024);
            let mut w = BitWriter::start(&mut sb);
            for &(number, bits) in numbers {
                w.write_bits(number, bits);
            }
            w.end();
            let mut r = BitReader::start(&sb, 0);
            for &(number, bits) in numbers {
                assert_eq!(r.read_bits(bits), number, "{bits} of {numbers:?}");
            }
        }
    }

    fn buf(maxsize: usize) -> SizeBuf {
        SizeBuf::new(vec![0u8; maxsize + PAD], maxsize, 0, SIZEBUF_ALLOW_OVERFLOW)
    }

    /// SZ_Write and MSG_WriteString leave out what is longer than the whole buffer.
    #[test]
    fn a_write_longer_than_the_buffer_only_marks_the_overflow() {
        for text in [false, true] {
            let mut sb = SizeBuf::new(vec![0; 8 + PAD], 8, 0, SIZEBUF_ALLOW_OVERFLOW);
            if text {
                sb.write_string(&[b'a'; 100]);
            } else {
                sb.write(&[7; 100]);
            }
            assert!(sb.overflowed());
            assert_eq!(sb.raw(), [0; 8 + PAD]);
        }
    }

    #[test]
    fn write_then_read_bits_round_trips() {
        let mut sb = buf(16);
        let mut w = BitWriter::start(&mut sb);
        w.write_bits(0x5, 3);
        w.write_bits(0x1ff, 9);
        w.write_bits(0xdead_beef, 32);
        w.end();
        let mut r = BitReader::start(&sb, 0);
        assert_eq!(r.read_bits(3), 0x5);
        assert_eq!(r.read_bits(9), 0x1ff);
        assert_eq!(r.read_bits(32), 0xdead_beef);
        assert!(!r.end().badread);
    }

    #[test]
    fn empty_message_is_one_zero_byte() {
        let mut sb = buf(8);
        let w = BitWriter::start(&mut sb);
        w.end();
        assert_eq!(sb.bytes(), &[0u8]);
    }

    #[test]
    fn write_bits_clamps_oversized_value_to_all_ones() {
        let mut sb = buf(8);
        let mut w = BitWriter::start(&mut sb);
        w.write_bits(0x1ff, 4);
        w.end();
        assert_eq!(sb.bytes(), &[0x0f]);
    }

    /// The engine-fix SSE lane is one 64-bit lane; its high 64 bits stay zero after a flush. This
    /// is the three-write sequence from the review probe.
    #[test]
    fn the_sse_pending_lane_drops_bits_past_its_low_64_bits() {
        let mut sb = buf(16);
        let mut w = BitWriter::start(&mut sb);
        for (data, bits) in [(u32::MAX, 30), (u32::MAX, 40), (u32::MAX, 32)] {
            w.write_bits(data, bits);
        }
        w.end();
        assert_eq!(
            sb.bytes(),
            &[0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x3f, 0xc0, 0xff, 0xff, 0xff, 0x00]
        );
    }

    /// MSG_EndBitWriting copies `bytesNeed` bytes, even after its two SSE lanes. The next four
    /// bytes in `bf_write_t` are its cursor.
    #[test]
    fn ending_past_the_sse_lanes_keeps_the_cursor_tail() {
        let mut sb = buf(64);
        let mut w = BitWriter::start(&mut sb);
        for _ in 0..3 {
            w.write_bits(5, 100);
        }
        w.end();

        assert_eq!(sb.cursize(), 38, "two 32-bit flushes plus 30 tail bytes");
        assert_eq!(
            &sb.bytes()[24..28],
            &236i32.to_le_bytes(),
            "the bf_write_t cursor follows the 16-byte pending lane"
        );
        assert_eq!(
            &sb.bytes()[28..],
            &[0; 10],
            "native pointer bytes are Partial"
        );
    }

    #[test]
    fn a_bit_string_keeps_its_high_bytes() {
        let mut sb = buf(8);
        let mut w = BitWriter::start(&mut sb);
        w.write_bit_string(&[b'a', 0x80, b'b']);
        w.end();
        let mut r = BitReader::start(&sb, 0);
        assert_eq!(r.read_bit_string(), vec![b'a', 0x80, b'b']);
    }

    #[test]
    fn read_past_end_sets_badread_and_returns_ones() {
        let sb = SizeBuf::new(vec![0u8; 8 + PAD], 8, 1, 0);
        let mut r = BitReader::start(&sb, 0);
        assert_eq!(r.read_bits(8), 0);
        assert_eq!(r.read_bits(8), 1);
        let end = r.end();
        assert!(end.badread);
    }

    #[test]
    fn ending_a_malformed_delta_field_returns_sz_getspace_errors() {
        let error = {
            let mut sb = SizeBuf::named(vec![0u8; 1 + PAD], 1, 0, 0, "Reliable Event");
            let mut w = BitWriter::start(&mut sb);
            w.write_bits(0xff, 32);
            w.end()
        };
        assert_eq!(
            error,
            Some(BitError::GetSpace {
                length: 4,
                maxsize: 1,
                buffer_name: "Reliable Event",
            })
        );
        assert_eq!(
            error.unwrap().message(),
            "SZ_GetSpace: 4 is > full buffer size on Reliable Event"
        );

        let error = {
            let mut sb = SizeBuf::named(vec![0u8; 4 + PAD], 4, 3, 0, "Spawning");
            let mut w = BitWriter::start(&mut sb);
            w.write_bits(0xff, 9);
            w.end()
        };
        assert_eq!(
            error.unwrap().message(),
            "SZ_GetSpace: overflow without FSB_ALLOWOVERFLOW set on Spawning"
        );

        let error = {
            let mut sb = SizeBuf::named(vec![0u8; 4 + PAD], 4, 1, 0, "Spawning");
            let mut w = BitWriter::start(&mut sb);
            w.write_bits(0, 32);
            w.write_one_bit(0);
            w.end()
        };
        assert_eq!(
            error.unwrap().message(),
            "SZ_GetSpace: overflow without FSB_ALLOWOVERFLOW set on Spawning"
        );

        let error = {
            let mut sb = SizeBuf::named(vec![0u8; 4 + PAD], 4, 0, 0, "Server Signon Buffer");
            let mut w = BitWriter::start(&mut sb);
            w.write_bits(0, -100);
            w.end()
        };
        assert_eq!(
            error.unwrap().message(),
            "SZ_GetSpace: -11 negative length on Server Signon Buffer"
        );

        let error = {
            let mut sb = SizeBuf::named(vec![0u8; PAD], 0, 0, 0, "Uninitialized");
            sb.try_write_byte(0).unwrap_err()
        };
        assert_eq!(
            error.message(),
            "SZ_GetSpace: tried to write to an uninitialized sizebuf_t: Uninitialized"
        );
    }

    #[test]
    fn overflow_with_flag_clears_and_marks() {
        let mut sb = SizeBuf::new(vec![0u8; 2 + PAD], 2, 0, SIZEBUF_ALLOW_OVERFLOW);
        let mut w = BitWriter::start(&mut sb);
        w.write_bits(0xffff_ffff, 32);
        w.write_bits(0xffff_ffff, 32);
        w.end();
        assert_ne!(sb.flags() & SIZEBUF_OVERFLOWED, 0);
    }

    /// `(int)` of a number that is none gives the smallest int.
    #[test]
    fn an_angle_that_is_no_number_is_written_as_the_original_does() {
        for angle in [f32::NAN, f32::INFINITY] {
            let mut sb = buf(8);
            let mut w = BitWriter::start(&mut sb);
            w.write_bit_angle(angle, 16);
            w.end();
            // -2147483648 / 360 = -5965232, its low 16 bits.
            assert_eq!(sb.bytes(), (-5_965_232i32 as u16).to_le_bytes());
        }
    }

    /// `MSG_ReadBitAngle` shifts an `int`; i386 masks its count to five bits, rather than using a
    /// 64-bit divisor.
    #[test]
    fn bit_angle_uses_the_i386_int_shift_for_31_and_32_bits() {
        let sb = SizeBuf::new(vec![0xff; 4 + PAD], 4, 4, 0);
        let mut r = BitReader::start(&sb, 0);
        assert_eq!(r.read_bit_angle(31), -360.0);

        let mut r = BitReader::start(&sb, 0);
        let expected = (f64::from(u32::MAX) * 360.0) as f32;
        assert_eq!(r.read_bit_angle(32), expected);
    }

    #[test]
    fn coord_fraction_quirk_drops_fraction() {
        let mut sb = buf(8);
        let mut w = BitWriter::start(&mut sb);
        w.write_bit_coord(1.5);
        w.end();
        let mut r = BitReader::start(&sb, 0);
        assert_eq!(r.read_bit_coord(), 1.0);
    }
}
