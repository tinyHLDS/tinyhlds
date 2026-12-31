//! A message writer and a message reader that own their bytes: the engine's MSG_* and SZ_*
//! calls for plugins, on the same bit buffers and delta code as the server.

use crate::bits::SIZEBUF_ALLOW_OVERFLOW;
use crate::bits::{BitCursor, BitError, BitPending, BitReader, BitWriter, SizeBuf, PAD};
use crate::delta::{parse_delta, write_delta};
pub use crate::delta::{Delta, Field};
use crate::netchan::NetMessage;

/// The bytes of a usercmd_t, at the offsets of the delta layout table.
pub const USERCMD_EXTENT: usize = 56;
pub type UserCmdImage = [u8; USERCMD_EXTENT];

/// The smallest and largest `maxsize` of a writer, and the longest input of a reader.
pub const MIN_MESSAGE: usize = 16;
pub const MAX_MESSAGE: usize = 65536;

/// MSG_ReadString's and MSG_ReadStringLine's static buffers, less the NUL.
const MAX_STRING: usize = 8191;
const MAX_LINE: usize = 2047;

/// The game gives a whole message, so there is no write without one.
pub fn angle(f: f32) -> u8 {
    ((f64::from(f) % 360.0 * 256.0 / 360.0) as i64 & 0xff) as u8
}

/// One short: the angle in 65536ths of a turn.
pub fn hires_angle(f: f32) -> [u8; 2] {
    let v = (f64::from(f) % 360.0 * 65536.0 / 360.0) as i64;
    ((v & 0xFFFF) as u16).to_le_bytes()
}

/// MSG_WriteCoord: a short of `(int)(f * 8)`, little-endian.
pub fn coord(f: f32) -> [u8; 2] {
    ((f64::from(f) * 8.0) as i32 as i16).to_le_bytes()
}

/// On the view angles of a usercmd.
pub fn normalize_usercmd_angles(img: &mut UserCmdImage) {
    for at in [4, 8, 12] {
        let a = f32::from_le_bytes([img[at], img[at + 1], img[at + 2], img[at + 3]]);
        let a = if a > 180.0 {
            (f64::from(a) % 360.0 - 360.0) as f32
        } else if a < -180.0 {
            (f64::from(a) % 360.0 + 360.0) as f32
        } else {
            a
        };
        img[at..at + 4].copy_from_slice(&a.to_le_bytes());
    }
}

/// Why a writer or reader call was refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MsgError {
    /// The engine would stop with this Sys_Error.
    Engine(BitError),
    /// An argument that would read or write out of the buffer.
    Argument(&'static str),
}

impl std::fmt::Display for MsgError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            MsgError::Engine(e) => f.write_str(e.message().trim_end()),
            MsgError::Argument(why) => f.write_str(why),
        }
    }
}

impl From<BitError> for MsgError {
    fn from(e: BitError) -> Self {
        MsgError::Engine(e)
    }
}

type Done = Result<(), MsgError>;

const NOT_BIT_WRITING: MsgError = MsgError::Argument("bit writing has not started");
const NOT_BIT_READING: MsgError = MsgError::Argument("bit reading has not started");
const NUMBITS: MsgError = MsgError::Argument("a bit count of 1 to 32 is expected");

fn numbits(n: i32) -> Done {
    if (1..=32).contains(&n) {
        Ok(())
    } else {
        Err(NUMBITS)
    }
}

/// A `sizebuf_t` of its own, with the engine's bit writing state.
#[derive(Debug)]
pub struct MsgWriter {
    buf: SizeBuf,
    bits: Option<BitPending>,
}

impl MsgWriter {
    /// A buffer of `maxsize` bytes ([`MIN_MESSAGE`] to [`MAX_MESSAGE`]). With
    /// `allow_overflow` a write that does not fit empties it and sets the overflow flag;
    /// without it that write is an error.
    pub fn new(maxsize: usize, allow_overflow: bool) -> Result<Self, MsgError> {
        if !(MIN_MESSAGE..=MAX_MESSAGE).contains(&maxsize) {
            return Err(MsgError::Argument("a size of 16 to 65536 is expected"));
        }
        let flags = if allow_overflow {
            SIZEBUF_ALLOW_OVERFLOW
        } else {
            0
        };
        Ok(Self {
            buf: SizeBuf::named(vec![0; maxsize + PAD], maxsize, 0, flags, "plugin message"),
            bits: None,
        })
    }

    /// The bytes written (`data` to `cursize`).
    pub fn bytes(&self) -> &[u8] {
        self.buf.bytes()
    }

    pub fn overflowed(&self) -> bool {
        self.buf.overflowed()
    }

    /// SZ_Clear.
    pub fn clear(&mut self) {
        self.buf.clear();
    }

    fn fits(&self, len: usize) -> Done {
        if len > self.buf.maxsize() {
            return Err(MsgError::Argument("the write is over the whole buffer"));
        }
        Ok(())
    }

    fn fixed(&mut self, bytes: &[u8]) -> Done {
        Ok(self.buf.try_write_fixed(bytes)?)
    }

    /// SZ_GetSpace: `len` bytes of room, zeroed.
    pub fn space(&mut self, len: usize) -> Result<&mut [u8], MsgError> {
        self.fits(len)?;
        let room = self.buf.try_reserve(len)?;
        room.fill(0);
        Ok(room)
    }

    /// SZ_Write, and MSG_WriteBuf.
    pub fn write(&mut self, bytes: &[u8]) -> Done {
        self.fits(bytes.len())?;
        Ok(self.buf.try_write(bytes)?)
    }

    /// Appends the string and its NUL, over the NUL at the end if there is one.
    pub fn print(&mut self, text: &[u8]) -> Done {
        let body = text.iter().position(|&b| b == 0).unwrap_or(text.len());
        self.fits(body + 1)?;
        let joins = self.buf.bytes().last() == Some(&0);
        self.buf.try_reserve(body + 1 - usize::from(joins))?;
        if !self.buf.overflowed() {
            let at = self.buf.cursize() - (body + 1);
            let end = &mut self.buf.in_use_mut()[at..];
            end[..body].copy_from_slice(&text[..body]);
            end[body] = 0;
        }
        Ok(())
    }

    /// MSG_WriteByte, and MSG_WriteChar.
    pub fn byte(&mut self, c: i32) -> Done {
        self.fixed(&[c as u8])
    }

    pub fn short(&mut self, c: i32) -> Done {
        self.fixed(&(c as i16).to_le_bytes())
    }

    pub fn long(&mut self, c: i32) -> Done {
        self.fixed(&c.to_le_bytes())
    }

    /// MSG_WriteFloat, which goes through SZ_Write.
    pub fn float(&mut self, f: f32) -> Done {
        self.write(&f.to_le_bytes())
    }

    /// MSG_WriteString: up to the first NUL, then one NUL.
    pub fn string(&mut self, s: &[u8]) -> Done {
        let body = s.iter().position(|&b| b == 0).unwrap_or(s.len());
        self.fits(body + 1)?;
        Ok(self.buf.try_write_string(s)?)
    }

    pub fn angle(&mut self, f: f32) -> Done {
        self.byte(angle(f).into())
    }

    pub fn hires_angle(&mut self, f: f32) -> Done {
        self.fixed(&hires_angle(f))
    }

    pub fn coord(&mut self, f: f32) -> Done {
        self.fixed(&coord(f))
    }

    /// MSG_WriteVec3Coord: a bit run of its own.
    pub fn vec3_coord(&mut self, v: [f32; 3]) -> Done {
        self.start_bits();
        self.bit_vec3_coord(v)?;
        self.end_bits()
    }

    /// MSG_WriteUsercmd: `to` as a delta of `from`, by the server's usercmd_t table.
    pub fn usercmd(&mut self, d: &Delta, to: &UserCmdImage, from: &UserCmdImage) -> Done {
        if d.min_len() > USERCMD_EXTENT {
            return Err(MsgError::Argument("the table is not a usercmd table"));
        }
        self.start_bits();
        self.with_bits(|w| {
            write_delta(from, to, true, d, 0.0, w);
        })?;
        self.end_bits()
    }

    /// MSG_StartBitWriting. Bits that were pending are lost, as in the engine.
    pub fn start_bits(&mut self) {
        self.bits = Some(BitPending::default());
    }

    /// MSG_IsBitWriting.
    pub fn is_bit_writing(&self) -> bool {
        self.bits.is_some()
    }

    /// MSG_EndBitWriting.
    pub fn end_bits(&mut self) -> Done {
        let state = self.bits.take().ok_or(NOT_BIT_WRITING)?;
        match BitWriter::resume(&mut self.buf, state).end() {
            Some(e) => Err(e.into()),
            None => Ok(()),
        }
    }

    fn with_bits(&mut self, f: impl FnOnce(&mut BitWriter<'_>)) -> Done {
        let state = self.bits.ok_or(NOT_BIT_WRITING)?;
        let mut w = BitWriter::resume(&mut self.buf, state);
        f(&mut w);
        let error = w.error();
        self.bits = Some(w.suspend());
        error.map_or(Ok(()), |e| Err(e.into()))
    }

    pub fn one_bit(&mut self, value: i32) -> Done {
        self.with_bits(|w| w.write_one_bit(value))
    }

    pub fn bits(&mut self, data: u32, n: i32) -> Done {
        numbits(n)?;
        self.with_bits(|w| w.write_bits(data, n))
    }

    pub fn sbits(&mut self, data: i32, n: i32) -> Done {
        numbits(n)?;
        self.with_bits(|w| w.write_sbits(data, n))
    }

    pub fn bit_string(&mut self, s: &[u8]) -> Done {
        self.fits(s.len())?;
        self.with_bits(|w| w.write_bit_string(s))
    }

    pub fn bit_data(&mut self, data: &[u8]) -> Done {
        self.fits(data.len())?;
        self.with_bits(|w| w.write_bit_data(data))
    }

    pub fn bit_angle(&mut self, angle: f32, n: i32) -> Done {
        if n > 22 {
            return Err(BitError::WriteBitAngle(n).into());
        }
        numbits(n)?;
        self.with_bits(|w| w.write_bit_angle(angle, n))
    }

    pub fn bit_coord(&mut self, f: f32) -> Done {
        self.with_bits(|w| w.write_bit_coord(f))
    }

    pub fn bit_vec3_coord(&mut self, v: [f32; 3]) -> Done {
        self.with_bits(|w| w.write_bit_vec3(v))
    }
}

/// A received message of its own: `net_message`, `msg_readcount`, `msg_badread` and the engine's
/// bit reading state. A read past the end answers what the original answers and sets
/// [`MsgReader::bad_read`].
#[derive(Debug, Default)]
pub struct MsgReader {
    msg: NetMessage,
    bits: Option<BitCursor>,
}

impl MsgReader {
    pub fn new(data: Vec<u8>) -> Result<Self, MsgError> {
        if data.len() > MAX_MESSAGE {
            return Err(MsgError::Argument(
                "a message of at most 65536 bytes is expected",
            ));
        }
        Ok(Self {
            msg: NetMessage::new(data),
            bits: None,
        })
    }

    /// MSG_BeginReading.
    pub fn begin(&mut self) {
        self.msg.readcount = 0;
        self.msg.badread = false;
        self.bits = None;
    }

    /// MSG_GetReadCount.
    pub fn read_count(&self) -> usize {
        self.msg.readcount
    }

    /// `msg_badread`, also of the bit run that is open.
    pub fn bad_read(&self) -> bool {
        self.msg.badread || self.bits.is_some_and(|b| b.bad_read())
    }

    /// MSG_ReadByte: -1 past the end.
    pub fn byte(&mut self) -> i32 {
        self.msg.read_byte().map_or(-1, i32::from)
    }

    /// The same as [`MsgReader::byte`]: the data is unsigned.
    pub fn char(&mut self) -> i32 {
        self.byte()
    }

    /// MSG_ReadShort: -1 past the end.
    pub fn short(&mut self) -> i32 {
        self.msg.read_short().map_or(-1, i32::from)
    }

    /// MSG_ReadLong: -1 past the end.
    pub fn long(&mut self) -> i32 {
        self.msg.read_long().map_or(-1, |n| n as i32)
    }

    /// -1 past the end.
    pub fn float(&mut self) -> f32 {
        self.msg
            .read_buf(4)
            .and_then(|b| b.try_into().ok())
            .map_or(-1.0, f32::from_le_bytes)
    }

    /// MSG_ReadBuf: None past the end, and nothing is read.
    pub fn buf(&mut self, len: usize) -> Option<&[u8]> {
        self.msg.read_buf(len)
    }

    /// MSG_ReadString.
    pub fn string(&mut self) -> &[u8] {
        let text = self.msg.read_string();
        &text[..text.len().min(MAX_STRING)]
    }

    /// MSG_ReadStringLine: up to a NUL or a newline, which is read too.
    pub fn string_line(&mut self) -> Vec<u8> {
        let mut out = Vec::new();
        while let Some(c) = self.msg.read_byte() {
            if c == 0 || c == b'\n' || out.len() >= MAX_LINE {
                break;
            }
            out.push(c);
        }
        out
    }

    pub fn angle(&mut self) -> f32 {
        match self.byte() {
            -1 => 0.0,
            c => (f64::from(c) * (360.0 / 256.0)) as f32,
        }
    }

    /// The original reads a short to test for -1 and then reads the angle from the next one.
    pub fn hires_angle(&mut self) -> f32 {
        match self.short() {
            -1 => 0.0,
            _ => (f64::from(self.short()) * (360.0 / 65536.0)) as f32,
        }
    }

    pub fn coord(&mut self) -> f32 {
        (f64::from(self.short()) * (1.0 / 8.0)) as f32
    }

    /// MSG_ReadVec3Coord: inside a bit run or as a run of its own. A component that was not
    /// sent stays as it is in `v`.
    pub fn vec3_coord(&mut self, v: &mut [f32; 3]) -> Done {
        if self.bits.is_some() {
            return self.bit_vec3_coord(v);
        }
        self.start_bits();
        self.bit_vec3_coord(v)?;
        self.end_bits()
    }

    /// MSG_ReadUsercmd: the usercmd that follows, on top of `from`.
    pub fn usercmd(&mut self, d: &Delta, from: &UserCmdImage) -> Result<UserCmdImage, MsgError> {
        if d.min_len() > USERCMD_EXTENT {
            return Err(MsgError::Argument("the table is not a usercmd table"));
        }
        let mut to = [0; USERCMD_EXTENT];
        self.start_bits();
        let read = self.with_bits(|r| parse_delta(from, &mut to, d, 0.0, r).is_ok());
        self.end_bits()?;
        if !read? {
            self.msg.badread = true;
        }
        normalize_usercmd_angles(&mut to);
        Ok(to)
    }

    fn with_buf<T>(&mut self, f: impl FnOnce(&SizeBuf) -> T) -> T {
        let len = self.msg.data.len();
        self.msg.data.resize(len + PAD, 0);
        let buf = SizeBuf::new(std::mem::take(&mut self.msg.data), len, len, 0);
        let out = f(&buf);
        self.msg.data = buf.into_data();
        self.msg.data.truncate(len);
        out
    }

    /// MSG_StartBitReading, at the read position.
    pub fn start_bits(&mut self) {
        let at = self.msg.readcount;
        self.bits = Some(self.with_buf(|buf| BitReader::start(buf, at).suspend()));
    }

    /// MSG_IsBitReading.
    pub fn is_bit_reading(&self) -> bool {
        self.bits.is_some()
    }

    /// MSG_EndBitReading.
    pub fn end_bits(&mut self) -> Done {
        let state = self.bits.take().ok_or(NOT_BIT_READING)?;
        let end = self.with_buf(|buf| BitReader::resume(buf, state).end());
        self.msg.readcount = end.readcount;
        self.msg.badread |= end.badread;
        Ok(())
    }

    fn with_bits<T>(&mut self, f: impl FnOnce(&mut BitReader<'_>) -> T) -> Result<T, MsgError> {
        let state = self.bits.ok_or(NOT_BIT_READING)?;
        let (out, state, error) = self.with_buf(|buf| {
            let mut r = BitReader::resume(buf, state);
            let out = f(&mut r);
            (out, r.suspend(), r.error())
        });
        self.bits = Some(state);
        error.map_or(Ok(out), |e| Err(e.into()))
    }

    /// MSG_CurrentBit.
    pub fn current_bit(&mut self) -> Result<i32, MsgError> {
        self.with_bits(|r| r.current_bit())
    }

    pub fn one_bit(&mut self) -> Result<i32, MsgError> {
        self.with_bits(|r| r.read_one_bit())
    }

    pub fn bits(&mut self, n: i32) -> Result<u32, MsgError> {
        numbits(n)?;
        self.with_bits(|r| r.read_bits(n))
    }

    pub fn peek_bits(&mut self, n: i32) -> Result<u32, MsgError> {
        numbits(n)?;
        self.with_bits(|r| r.peek_bits(n))
    }

    pub fn sbits(&mut self, n: i32) -> Result<i32, MsgError> {
        numbits(n)?;
        self.with_bits(|r| r.read_sbits(n))
    }

    pub fn bit_string(&mut self) -> Result<Vec<u8>, MsgError> {
        self.with_bits(|r| r.read_bit_string())
    }

    pub fn bit_data(&mut self, len: usize) -> Result<Vec<u8>, MsgError> {
        if len > MAX_MESSAGE {
            return Err(MsgError::Argument("a length of at most 65536 is expected"));
        }
        self.with_bits(|r| r.read_bit_data(len))
    }

    pub fn bit_angle(&mut self, n: i32) -> Result<f32, MsgError> {
        numbits(n)?;
        self.with_bits(|r| r.read_bit_angle(n))
    }

    pub fn bit_coord(&mut self) -> Result<f32, MsgError> {
        self.with_bits(|r| r.read_bit_coord())
    }

    pub fn bit_vec3_coord(&mut self, v: &mut [f32; 3]) -> Done {
        self.with_bits(|r| r.read_bit_vec3(v))
    }
}

#[cfg(test)]
mod tests;
