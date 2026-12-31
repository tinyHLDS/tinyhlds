//! Safe wrappers of the two vendored codecs, at the 8000 Hz mono that the game records.

use std::ffi::{c_char, c_int, c_void};
use std::ptr::NonNull;

/// The sample rate of all sound here.
pub const SAMPLE_RATE: i32 = 8000;
/// The samples of one frame, 20 ms, of both codecs.
pub const FRAME: usize = 160;
/// The bytes of one Speex frame at the quality the game asks for (narrowband quality 8).
pub const SPEEX_FRAME_BYTES: usize = 38;
/// The longest frame an Opus packet can hold, 120 ms.
const OPUS_LONGEST: usize = 960;

/// `SpeexBits`.
#[repr(C)]
struct SpeexBits {
    chars: *mut c_char,
    nb_bits: c_int,
    char_ptr: c_int,
    bit_ptr: c_int,
    owner: c_int,
    overflow: c_int,
    buf_size: c_int,
    reserved1: c_int,
    reserved2: *mut c_void,
}

const SPEEX_SET_ENH: c_int = 0;
const SPEEX_SET_QUALITY: c_int = 4;
const SPEEX_SET_SAMPLING_RATE: c_int = 24;
const SPEEX_RESET_STATE: c_int = 26;

extern "C" {
    fn speex_lib_get_mode(mode: c_int) -> *const c_void;
    fn speex_bits_init(bits: *mut SpeexBits);
    fn speex_bits_reset(bits: *mut SpeexBits);
    fn speex_bits_destroy(bits: *mut SpeexBits);
    fn speex_bits_write(bits: *mut SpeexBits, out: *mut c_char, max: c_int) -> c_int;
    fn speex_bits_read_from(bits: *mut SpeexBits, bytes: *const c_char, len: c_int);
    fn speex_encoder_init(mode: *const c_void) -> *mut c_void;
    fn speex_encoder_destroy(state: *mut c_void);
    fn speex_encoder_ctl(state: *mut c_void, request: c_int, value: *mut c_void) -> c_int;
    fn speex_encode(state: *mut c_void, samples: *mut f32, bits: *mut SpeexBits) -> c_int;
    fn speex_decoder_init(mode: *const c_void) -> *mut c_void;
    fn speex_decoder_destroy(state: *mut c_void);
    fn speex_decoder_ctl(state: *mut c_void, request: c_int, value: *mut c_void) -> c_int;
    fn speex_decode(state: *mut c_void, bits: *mut SpeexBits, out: *mut f32) -> c_int;

    fn opus_encoder_create(
        rate: i32,
        channels: c_int,
        application: c_int,
        error: *mut c_int,
    ) -> *mut c_void;
    fn opus_encoder_destroy(state: *mut c_void);
    fn opus_encoder_ctl(state: *mut c_void, request: c_int, ...) -> c_int;
    fn opus_encode(
        state: *mut c_void,
        pcm: *const i16,
        frame_size: c_int,
        data: *mut u8,
        max_bytes: i32,
    ) -> i32;
    fn opus_decoder_create(rate: i32, channels: c_int, error: *mut c_int) -> *mut c_void;
    fn opus_decoder_destroy(state: *mut c_void);
    fn opus_decoder_ctl(state: *mut c_void, request: c_int, ...) -> c_int;
    fn opus_decode(
        state: *mut c_void,
        data: *const u8,
        len: i32,
        pcm: *mut i16,
        frame_size: c_int,
        decode_fec: c_int,
    ) -> c_int;
}

/// A libspeex state with its bit buffer.
struct Speex {
    state: NonNull<c_void>,
    bits: Box<SpeexBits>,
}

impl Speex {
    fn new(init: unsafe extern "C" fn(*const c_void) -> *mut c_void) -> Option<Self> {
        let mut bits = Box::new(SpeexBits {
            chars: std::ptr::null_mut(),
            nb_bits: 0,
            char_ptr: 0,
            bit_ptr: 0,
            owner: 0,
            overflow: 0,
            buf_size: 0,
            reserved1: 0,
            reserved2: std::ptr::null_mut(),
        });
        // SAFETY: the mode 0 is narrowband, a table of the library that lives for ever.
        let state = NonNull::new(unsafe { init(speex_lib_get_mode(0)) })?;
        // SAFETY: `bits` is a SpeexBits of the layout of the header, which init fills.
        unsafe { speex_bits_init(&mut *bits) };
        Some(Self { state, bits })
    }
}

pub struct SpeexEncoder(Speex);

impl SpeexEncoder {
    pub fn new() -> Option<Self> {
        let speex = Speex::new(speex_encoder_init)?;
        let mut encoder = Self(speex);
        encoder.set(SPEEX_SET_QUALITY, 8);
        encoder.set(SPEEX_SET_SAMPLING_RATE, SAMPLE_RATE);
        Some(encoder)
    }

    fn set(&mut self, request: c_int, value: c_int) {
        let mut value = value;
        // SAFETY: a live encoder state, and both requests read one int.
        unsafe { speex_encoder_ctl(self.0.state.as_ptr(), request, (&raw mut value).cast()) };
    }

    pub fn reset(&mut self) {
        self.set(SPEEX_RESET_STATE, 0);
    }

    pub fn encode(&mut self, pcm: &[i16; FRAME]) -> [u8; SPEEX_FRAME_BYTES] {
        let mut samples = pcm.map(f32::from);
        let mut out = [0; SPEEX_FRAME_BYTES];
        let bits: *mut SpeexBits = &mut *self.0.bits;
        // SAFETY: a narrowband encoder reads 160 floats, and the write is bounded by the
        // length of `out`.
        unsafe {
            speex_bits_reset(bits);
            speex_encode(self.0.state.as_ptr(), samples.as_mut_ptr(), bits);
            speex_bits_write(bits, out.as_mut_ptr().cast(), out.len() as c_int);
        }
        out
    }
}

impl Drop for SpeexEncoder {
    fn drop(&mut self) {
        // SAFETY: the state and the bits are live, and freed only here.
        unsafe {
            speex_encoder_destroy(self.0.state.as_ptr());
            speex_bits_destroy(&mut *self.0.bits);
        }
    }
}

pub struct SpeexDecoder(Speex);

impl SpeexDecoder {
    pub fn new() -> Option<Self> {
        let speex = Speex::new(speex_decoder_init)?;
        let mut decoder = Self(speex);
        decoder.set(SPEEX_SET_ENH, 1);
        decoder.set(SPEEX_SET_SAMPLING_RATE, SAMPLE_RATE);
        Some(decoder)
    }

    fn set(&mut self, request: c_int, value: c_int) {
        let mut value = value;
        // SAFETY: a live decoder state, and these requests read one int.
        unsafe { speex_decoder_ctl(self.0.state.as_ptr(), request, (&raw mut value).cast()) };
    }

    pub fn reset(&mut self) {
        self.set(SPEEX_RESET_STATE, 0);
    }

    /// The sound of one frame, or none when the bytes are no frame.
    pub fn decode(&mut self, frame: &[u8; SPEEX_FRAME_BYTES]) -> Option<[i16; FRAME]> {
        let mut samples = [0.0f32; FRAME];
        let bits: *mut SpeexBits = &mut *self.0.bits;
        // SAFETY: the library copies the 38 bytes into its own buffer, and a narrowband
        // decoder writes 160 floats.
        let ret = unsafe {
            speex_bits_read_from(bits, frame.as_ptr().cast(), frame.len() as c_int);
            speex_decode(self.0.state.as_ptr(), bits, samples.as_mut_ptr())
        };
        // A saturating cast: a loud sample does not wrap around.
        (ret == 0).then(|| samples.map(|s| s as i16))
    }
}

impl Drop for SpeexDecoder {
    fn drop(&mut self) {
        // SAFETY: the state and the bits are live, and freed only here.
        unsafe {
            speex_decoder_destroy(self.0.state.as_ptr());
            speex_bits_destroy(&mut *self.0.bits);
        }
    }
}

const OPUS_APPLICATION_VOIP: c_int = 2048;
const OPUS_SET_BITRATE: c_int = 4002;
const OPUS_SET_DTX: c_int = 4016;
const OPUS_SET_SIGNAL: c_int = 4024;
const OPUS_RESET_STATE: c_int = 4028;
const OPUS_SIGNAL_VOICE: c_int = 3001;

pub struct OpusEncoder(NonNull<c_void>);

impl OpusEncoder {
    pub fn new() -> Option<Self> {
        let mut error = 0;
        // SAFETY: a legal rate, channel count and application; `error` is writable.
        let state =
            unsafe { opus_encoder_create(SAMPLE_RATE, 1, OPUS_APPLICATION_VOIP, &mut error) };
        let state = NonNull::new(state)?;
        // SAFETY: a live encoder, and each of these requests takes one int.
        unsafe {
            opus_encoder_ctl(state.as_ptr(), OPUS_SET_BITRATE, 32000 as c_int);
            opus_encoder_ctl(state.as_ptr(), OPUS_SET_SIGNAL, OPUS_SIGNAL_VOICE);
            opus_encoder_ctl(state.as_ptr(), OPUS_SET_DTX, 1 as c_int);
        }
        Some(Self(state))
    }

    pub fn reset(&mut self) {
        // SAFETY: a live encoder, and the request takes no argument.
        unsafe { opus_encoder_ctl(self.0.as_ptr(), OPUS_RESET_STATE) };
    }

    /// Encodes one frame into `out` and gives the length, or none when it does not fit.
    pub fn encode(&mut self, pcm: &[i16; FRAME], out: &mut [u8]) -> Option<usize> {
        let max = i32::try_from(out.len()).unwrap_or(i32::MAX);
        // SAFETY: a live encoder reads FRAME samples and writes at most `max` bytes.
        let len = unsafe {
            opus_encode(
                self.0.as_ptr(),
                pcm.as_ptr(),
                FRAME as c_int,
                out.as_mut_ptr(),
                max,
            )
        };
        usize::try_from(len).ok().filter(|&n| n > 0)
    }
}

impl Drop for OpusEncoder {
    fn drop(&mut self) {
        // SAFETY: live, and freed only here.
        unsafe { opus_encoder_destroy(self.0.as_ptr()) };
    }
}

pub struct OpusDecoder(NonNull<c_void>);

impl OpusDecoder {
    pub fn new() -> Option<Self> {
        let mut error = 0;
        // SAFETY: a legal rate and channel count; `error` is writable.
        let state = unsafe { opus_decoder_create(SAMPLE_RATE, 1, &mut error) };
        NonNull::new(state).map(Self)
    }

    pub fn reset(&mut self) {
        // SAFETY: a live decoder, and the request takes no argument.
        unsafe { opus_decoder_ctl(self.0.as_ptr(), OPUS_RESET_STATE) };
    }

    /// Appends the sound of `data` to `out`. A broken packet adds nothing.
    pub fn decode(&mut self, data: &[u8], out: &mut Vec<i16>) {
        let Ok(len) = i32::try_from(data.len()) else {
            return;
        };
        self.run(data.as_ptr(), len, OPUS_LONGEST, out);
    }

    /// Appends one frame made up for a packet that was lost.
    pub fn conceal(&mut self, out: &mut Vec<i16>) {
        self.run(std::ptr::null(), 0, FRAME, out);
    }

    fn run(&mut self, data: *const u8, len: i32, room: usize, out: &mut Vec<i16>) {
        let mut pcm = [0i16; OPUS_LONGEST];
        // SAFETY: a live decoder reads `len` bytes of `data` (none when it is null) and
        // writes at most `room` <= OPUS_LONGEST samples.
        let got = unsafe {
            opus_decode(
                self.0.as_ptr(),
                data,
                len,
                pcm.as_mut_ptr(),
                room as c_int,
                0,
            )
        };
        if let Ok(got) = usize::try_from(got) {
            out.extend_from_slice(&pcm[..got.min(room)]);
        }
    }
}

impl Drop for OpusDecoder {
    fn drop(&mut self) {
        // SAFETY: live, and freed only here.
        unsafe { opus_decoder_destroy(self.0.as_ptr()) };
    }
}
