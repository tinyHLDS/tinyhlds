//! Split packets. The server sends a datagram longer than MAX_ROUTEABLE_PACKET (1400 bytes) as
//! pieces, each `int -2`, `int sequence`, one byte `(number << 4) | count`, then up to SPLIT_SIZE
//! payload bytes (NET_SendLong). A client joins the pieces back into the netchan packet before the
//! netchan reads it, as NET_GetPacket does. Without the join the header word `0xfffffffe` is read
//! as a netchan sequence, so the client's incoming sequence jumps to 2^30 and it rejects every
//! later packet.

/// NET_HEADER_FLAG_SPLITPACKET: the first long of every piece.
pub const SPLIT_FLAG: [u8; 4] = (-2i32).to_le_bytes();
/// SPLITPACKET: netID, sequenceNumber and packetID, packed.
const SPLIT_HEADER_LEN: usize = 9;
/// SPLIT_SIZE: the payload that fits in one piece.
const SPLIT_SIZE: usize = 1400 - SPLIT_HEADER_LEN;
/// NET_WS_MAX_FRAGMENTS: the most pieces a packet may have.
const MAX_PIECES: usize = 5;
/// MAX_UDP_PACKET: the largest joined packet.
const MAX_UDP_PACKET: usize = 4010;

/// Pieces of the split packet being joined.
pub struct SplitAssembler {
    /// Sequence of the packet being joined, or -1 when none is.
    current_seq: i32,
    /// Pieces still missing.
    split_count: i32,
    /// Size of the joined packet, known once the last piece arrives.
    total_size: usize,
    /// Sequence of the last piece stored at each slot. Zero until one arrives.
    flags: [i32; MAX_PIECES],
    buffer: Vec<u8>,
}

impl Default for SplitAssembler {
    fn default() -> Self {
        Self {
            current_seq: -1,
            split_count: 0,
            total_size: 0,
            flags: [0; MAX_PIECES],
            buffer: vec![0; MAX_UDP_PACKET],
        }
    }
}

impl SplitAssembler {
    /// Takes one split piece, the whole datagram including its header. Returns the joined packet
    /// once every piece of one sequence is in, and `None` while pieces are missing or when the
    /// piece is malformed. This follows the `#else` (the original) branch of the engine fixes: the
    /// flags and sizes are not reset on a new sequence, and a malformed piece does not clear the
    /// sequence.
    pub fn get_long(&mut self, data: &[u8]) -> Option<Vec<u8>> {
        if data.len() < SPLIT_HEADER_LEN {
            return None;
        }
        let seq = i32::from_le_bytes([data[4], data[5], data[6], data[7]]);
        let packet_id = data[8];
        let count = usize::from(packet_id & 0xf);
        let number = usize::from(packet_id >> 4);
        if number >= MAX_PIECES || count > MAX_PIECES {
            return None;
        }
        if self.current_seq == -1 || seq != self.current_seq {
            self.current_seq = seq;
            self.split_count = count as i32;
        }

        let payload = &data[SPLIT_HEADER_LEN..];
        // A piece we already hold is ignored and does not count again.
        if self.flags[number] != seq {
            if count.checked_sub(1) == Some(number) {
                self.total_size = payload.len() + SPLIT_SIZE * (count - 1);
            }
            self.split_count -= 1;
            self.flags[number] = seq;
            let at = SPLIT_SIZE * number;
            if at + payload.len() > MAX_UDP_PACKET {
                return None;
            }
            self.buffer[at..at + payload.len()].copy_from_slice(payload);
        }

        if self.split_count > 0 {
            return None;
        }
        if self.flags[..count].iter().any(|&f| f != self.current_seq) {
            return None;
        }
        self.current_seq = -1;
        if self.total_size <= MAX_UDP_PACKET {
            Some(self.buffer[..self.total_size].to_vec())
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{SplitAssembler, SPLIT_SIZE};

    /// The pieces NET_SendLong writes for `msg` under sequence `seq`.
    fn pieces(seq: i32, msg: &[u8]) -> Vec<Vec<u8>> {
        let count = msg.len().div_ceil(SPLIT_SIZE);
        msg.chunks(SPLIT_SIZE)
            .enumerate()
            .map(|(n, chunk)| {
                let mut p = (-2i32).to_le_bytes().to_vec();
                p.extend_from_slice(&seq.to_le_bytes());
                p.push(((n as u8) << 4) | count as u8);
                p.extend_from_slice(chunk);
                p
            })
            .collect()
    }

    fn message(len: usize) -> Vec<u8> {
        (0..len).map(|i| (i * 7 + 3) as u8).collect()
    }

    #[test]
    fn pieces_in_order_join_to_the_message() {
        let msg = message(SPLIT_SIZE * 2 + 10);
        let mut asm = SplitAssembler::default();
        let parts = pieces(5, &msg);
        assert_eq!(asm.get_long(&parts[0]), None);
        assert_eq!(asm.get_long(&parts[1]), None);
        assert_eq!(asm.get_long(&parts[2]), Some(msg));
    }

    #[test]
    fn pieces_out_of_order_join_to_the_message() {
        let msg = message(SPLIT_SIZE * 2 + 1);
        let mut asm = SplitAssembler::default();
        let parts = pieces(9, &msg);
        assert_eq!(asm.get_long(&parts[2]), None);
        assert_eq!(asm.get_long(&parts[0]), None);
        assert_eq!(asm.get_long(&parts[1]), Some(msg));
    }

    #[test]
    fn duplicate_piece_does_not_finish_the_message_early() {
        let msg = message(SPLIT_SIZE + 5);
        let mut asm = SplitAssembler::default();
        let parts = pieces(4, &msg);
        assert_eq!(asm.get_long(&parts[0]), None);
        assert_eq!(asm.get_long(&parts[0]), None);
        assert_eq!(asm.get_long(&parts[1]), Some(msg));
    }

    #[test]
    fn a_new_sequence_restarts_an_unfinished_message() {
        let old = message(SPLIT_SIZE + 5);
        let new = message(SPLIT_SIZE + 9);
        let mut asm = SplitAssembler::default();
        assert_eq!(asm.get_long(&pieces(2, &old)[0]), None);
        let parts = pieces(3, &new);
        assert_eq!(asm.get_long(&parts[0]), None);
        assert_eq!(asm.get_long(&parts[1]), Some(new));
    }

    #[test]
    fn malformed_pieces_are_refused() {
        let mut asm = SplitAssembler::default();
        assert_eq!(asm.get_long(&[0xfe, 0xff, 0xff, 0xff, 1, 0, 0]), None);
        // Piece number 5 is past NET_WS_MAX_FRAGMENTS.
        let mut bad = (-2i32).to_le_bytes().to_vec();
        bad.extend_from_slice(&7i32.to_le_bytes());
        bad.push(0x51);
        bad.extend_from_slice(&[0; 4]);
        assert_eq!(asm.get_long(&bad), None);
    }
}
