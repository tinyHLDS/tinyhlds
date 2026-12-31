//! One speaker's conversion from one kind of voice to the other, with the codec states that
//! carry on from packet to packet.

use crate::codec::{
    OpusDecoder, OpusEncoder, SpeexDecoder, SpeexEncoder, FRAME, SPEEX_FRAME_BYTES,
};
use crate::{packet, Kind};

/// The most sound one packet gives, about two seconds. A packet of empty records could
/// name minutes.
const MAX_SAMPLES: usize = 16384;
/// The most bytes of a converted packet.
const MAX_OUT: usize = 4096;
/// The most lost records that are made up for.
const MAX_LOST: u16 = 10;

#[derive(Default)]
pub struct Converter {
    opus_decoder: Option<OpusDecoder>,
    opus_encoder: Option<OpusEncoder>,
    speex_decoder: Option<SpeexDecoder>,
    speex_encoder: Option<SpeexEncoder>,
    /// The kind and number of the last packet that came in.
    last: Option<(Kind, u64)>,
    /// The sequence number the next record of the speaker should have.
    expected: Option<u16>,
    /// The sequence number of the next record made here.
    sequence: u16,
    /// Sound that did not fill a Speex frame yet.
    left: Vec<i16>,
}

impl Converter {
    /// Converts the packet `data` of kind `from`, the `number`th packet of the speaker, to
    /// the other kind. Empty when it holds no sound that can be read.
    ///
    /// A number that does not follow the last one means that packets passed by without a
    /// conversion, because nobody needed it: the states start over, as what they hold is old.
    pub fn convert(&mut self, from: Kind, number: u64, data: &[u8]) -> Vec<u8> {
        if self.last != number.checked_sub(1).map(|n| (from, n)) {
            self.restart();
        }
        self.last = Some((from, number));
        match from {
            Kind::Speex => self.make_opus(data),
            Kind::Opus => self.make_speex(data),
        }
    }

    fn restart(&mut self) {
        if let Some(d) = &mut self.opus_decoder {
            d.reset();
        }
        if let Some(e) = &mut self.opus_encoder {
            e.reset();
        }
        if let Some(d) = &mut self.speex_decoder {
            d.reset();
        }
        if let Some(e) = &mut self.speex_encoder {
            e.reset();
        }
        self.expected = None;
        self.left.clear();
    }

    fn make_opus(&mut self, data: &[u8]) -> Vec<u8> {
        if self.speex_decoder.is_none() {
            self.speex_decoder = SpeexDecoder::new();
        }
        if self.opus_encoder.is_none() {
            self.opus_encoder = OpusEncoder::new();
        }
        let (Some(decoder), Some(encoder)) = (&mut self.speex_decoder, &mut self.opus_encoder)
        else {
            return Vec::new();
        };
        let mut records = Vec::new();
        let (frames, _) = data.as_chunks::<SPEEX_FRAME_BYTES>();
        for frame in frames.iter().take(MAX_SAMPLES / FRAME) {
            let Some(pcm) = decoder.decode(frame) else {
                continue;
            };
            let mut opus = [0; 400];
            let Some(len) = encoder.encode(&pcm, &mut opus) else {
                continue;
            };
            if records.len() + 4 + len > MAX_OUT {
                break;
            }
            records.extend_from_slice(&(len as u16).to_le_bytes());
            records.extend_from_slice(&self.sequence.to_le_bytes());
            records.extend_from_slice(&opus[..len]);
            self.sequence = self.sequence.wrapping_add(1);
        }
        if records.is_empty() {
            return records;
        }
        packet::build(&records)
    }

    /// The sound of the records of an Opus packet, and whether they end the talk.
    fn decode_records(&mut self, mut records: &[u8]) -> (Vec<i16>, bool) {
        let mut pcm = Vec::new();
        if self.opus_decoder.is_none() {
            self.opus_decoder = OpusDecoder::new();
        }
        let Some(decoder) = &mut self.opus_decoder else {
            return (pcm, false);
        };
        while pcm.len() < MAX_SAMPLES {
            let Some((size, rest)) = records.split_first_chunk::<2>() else {
                break;
            };
            let size = u16::from_le_bytes(*size);
            if size == packet::END {
                decoder.reset();
                self.expected = None;
                return (pcm, true);
            }
            let Some((sequence, rest)) = rest.split_first_chunk::<2>() else {
                break;
            };
            let sequence = u16::from_le_bytes(*sequence);
            let Some((opus, rest)) = rest.split_at_checked(usize::from(size)) else {
                break;
            };
            records = rest;
            match self.expected {
                // The speaker started over.
                Some(expected) if sequence < expected => decoder.reset(),
                Some(expected) => {
                    for _ in 0..(sequence - expected).min(MAX_LOST) {
                        decoder.conceal(&mut pcm);
                    }
                }
                None => {}
            }
            self.expected = Some(sequence.wrapping_add(1));
            if opus.is_empty() {
                // The speaker sent nothing for one frame.
                pcm.extend_from_slice(&[0; FRAME]);
            } else {
                decoder.decode(opus, &mut pcm);
            }
        }
        pcm.truncate(MAX_SAMPLES);
        (pcm, false)
    }

    fn make_speex(&mut self, data: &[u8]) -> Vec<u8> {
        let Some(records) = packet::payload(data) else {
            return Vec::new();
        };
        let (pcm, ended) = self.decode_records(records);
        if self.speex_encoder.is_none() {
            self.speex_encoder = SpeexEncoder::new();
        }
        let Some(encoder) = &mut self.speex_encoder else {
            return Vec::new();
        };
        self.left.extend_from_slice(&pcm);
        if ended {
            let whole = self.left.len().next_multiple_of(FRAME);
            self.left.resize(whole, 0);
        }
        let mut out = Vec::new();
        let (frames, rest) = self.left.as_chunks::<FRAME>();
        for frame in frames {
            if out.len() + SPEEX_FRAME_BYTES > MAX_OUT {
                break;
            }
            out.extend_from_slice(&encoder.encode(frame));
        }
        self.left = rest.to_vec();
        out
    }
}
